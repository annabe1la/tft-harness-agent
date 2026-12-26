use crate::auto_sync::{AutoSyncEngine, AutoSyncReport};
use crate::combat_sim::{CombatMatchupReport, SurvivalUrgencyTier};
use crate::config::{
    AI_HOTKEY_PRESETS, AppConfig, BLITZ_RANK_PRESETS, CaptureConfig, normalize_ai_trigger_hotkey,
    normalize_blitz_rank, normalize_proxy_url,
};
use crate::economy::{
    CurrentTurnXpActionKind, EconomyEngine, RealtimeEconTimelineReport, StreakScenario,
    ThreeStarReport,
};
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::{
    BASE_ITEM_COMPONENTS, IntentUpdateAction, KnowledgeBase, OpggMetaDeck, OpggUnitBuild,
};
use crate::llm::LlmClient;
use crate::matchmaking::{MatchmakingTracker, NextOpponentPrediction};
use crate::meta_advisor::{
    AugmentPickVerdict, CompCommitmentPhase, DynamicMetaReport, MetaAdvisor, QualityGateState,
};
use crate::quest_solver::SpecialQuestInsight;
use crate::self_learner::SelfLearner;
use crate::sentinel::{PivotTriggerKind, TacticalSentinel};
use crate::state::{BaseStrategyIntent, BoardState, ScoutLedger};
use crate::unit_compare::{RecommendedItemProfile, UnitCompareEngine};
use crate::vision::{
    CapturedFrameInfo, MainVisionExtract, ScoutVisionExtract, VisionPipeline, WindowCandidate,
};
use cpui::{
    App, AppControl, Appearance, Bitmap, Color, Gradient, IconName, Locale, Options, Rect, Sizing,
    Style, Theme, Ui, Waker, Window,
};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const OVERLAY_WIDTH: f32 = 512.0;

const MONITOR_CHOICES: [(usize, &str); 3] = [
    (0, "主显示器 #0 (默认游戏主屏)"),
    (1, "副显示器 #1"),
    (2, "显示器 #2"),
];

const PIVOT_MODE_CHOICES: [(usize, &str); 2] = [
    (
        0,
        "实时监控盘面 + 在 HUD 点亮金色转折提醒横幅（0 Token，按键才调 AI · 推荐）",
    ),
    (2, "仅实时监控盘面，隐藏转折事件提醒横幅（0 Token）"),
];

pub fn parse_ai_trigger_hotkey(preset: &str) -> HotKey {
    match normalize_ai_trigger_hotkey(preset) {
        "F8" => HotKey::new(None, Code::F8),
        "F9" => HotKey::new(None, Code::F9),
        "Alt+`" => HotKey::new(Some(Modifiers::ALT), Code::Backquote),
        _ => HotKey::new(Some(Modifiers::ALT), Code::Digit1),
    }
}

const SCOUT_DURATION_CHOICES: [(u64, &str); 3] = [
    (4, "4 秒连拍窗"),
    (5, "5 秒连拍窗 (推荐)"),
    (8, "8 秒连拍窗"),
];

const QUICK_QUESTION_PILLS: [&str; 4] = [
    "这把我想玩真实伤害阵容，全自动上人口与锁血怎么规划？",
    "遇到羁绊天梯或想解锁7费史密奇，升级节奏与提前留牌怎么走？",
    "按当前实时经济，哪回合升8级D哪些Key牌到二星能锁血？",
    "运气不好D不到Key牌或海克斯不对怎么灵活变阵？",
];

/// 海克斯深空暗黑电竞设计系统
pub fn hextech_dark_theme() -> Theme {
    Theme {
        background: Color::hex(0x060a12),
        foreground: Color::hex(0xf8fafc),
        surface: Color::hex(0x0d1524),
        muted: Color::hex(0x162238),
        muted_foreground: Color::hex(0x94a3b8),
        border: Color::hex(0x1e2f4a),
        border_strong: Color::hex(0x385785),
        accent: Color::hex(0x0ea5e9),
        accent_hover: Color::hex(0x38bdf8),
        accent_active: Color::hex(0x0284c7),
        accent_foreground: Color::hex(0xffffff),
        secondary: Color::hex(0x192740),
        secondary_foreground: Color::hex(0xe2e8f0),
        danger: Color::hex(0xef4444),
        danger_hover: Color::hex(0xf87171),
        danger_active: Color::hex(0xdc2626),
        danger_foreground: Color::hex(0xffffff),
        success: Color::hex(0x22c55e),
        success_foreground: Color::hex(0x052e16),
        warning: Color::hex(0xf59e0b),
        warning_foreground: Color::hex(0x451a03),
        ring: Color::hex(0x38bdf8).alpha(0.42),
        shadow: Color::hex(0x000000).alpha(0.48),
        radius_sm: 10.0,
        radius: 14.0,
        radius_lg: 20.0,
        ..Theme::dark()
    }
}

#[derive(Debug)]
pub enum BgMessage {
    HotkeyTriggered(HotkeyAction),
    RealtimeFrameSampled {
        board: BoardState,
        extract: MainVisionExtract,
        source_label: String,
        capture_ms: u128,
        is_black: bool,
        preview_rgba: Option<(u32, u32, Vec<u8>)>,
    },
    CaptureWindowMissing(String),
    AiStreamVisionSynced {
        gen_id: u64,
        board: BoardState,
        extract: MainVisionExtract,
        bundle: Box<FullAnalysisBundle>,
        preview_rgba: Option<(u32, u32, Vec<u8>)>,
    },
    AiStreamDelta {
        gen_id: u64,
        text: String,
    },
    AiStreamFinished {
        gen_id: u64,
        result: Result<String, String>,
        fallback_reply: String,
    },
    ScoutFrameSampled {
        board: BoardState,
        extract: ScoutVisionExtract,
        remaining_ms: u64,
    },
    ScoutWindowFinished,
    SeasonSynced {
        kb: KnowledgeBase,
        report: AutoSyncReport,
        is_manual: bool,
        clear_chess_sync_flag: bool,
    },
    CatalogRefreshed {
        options: Vec<(String, String)>,
        notice: String,
    },
    SingleChampBuildFetched {
        champ_name: String,
        profile: RecommendedItemProfile,
    },
    StatusNotice(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    AskAiQuick,
    OpenQuestionBox,
    ToggleScoutWindow,
    AskThreeStarFocus,
    ResetMatch,
    ToggleOverlay,
    ToggleOverlayLock,
}

fn cost_border_color(cost: u8) -> Color {
    match cost {
        1 => Color::hex(0x94a3b8),
        2 => Color::hex(0x22c55e),
        3 => Color::hex(0x38bdf8),
        4 => Color::hex(0xc084fc),
        5 => Color::hex(0xf59e0b),
        7 => Color::hex(0xf472b6),
        _ => Color::hex(0x64748b),
    }
}

const EMBEDDED_APP_ICON_PNG: &[u8] = include_bytes!("../assets/app_icon_128.png");

pub fn load_embedded_app_icon() -> Option<Bitmap> {
    decode_bitmap_bytes(EMBEDDED_APP_ICON_PNG)
}

fn decode_bitmap_bytes(bytes: &[u8]) -> Option<Bitmap> {
    if let Ok(bmp) = Bitmap::from_png(bytes) {
        return Some(bmp);
    }
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    Bitmap::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

fn load_champion_bitmaps(base_dir: &Path, kb: &KnowledgeBase) -> BTreeMap<String, Bitmap> {
    let icon_dir = base_dir.join("data").join("icons").join("champions");
    let mut map = BTreeMap::new();
    for ch in &kb.champions {
        if !ch.icon_file.is_empty() {
            let p = icon_dir.join(&ch.icon_file);
            if let Ok(bytes) = fs::read(&p)
                && let Some(bmp) = decode_bitmap_bytes(&bytes)
            {
                map.insert(ch.name.clone(), bmp);
            }
        }
    }
    map
}

fn load_item_bitmaps(base_dir: &Path, kb: &KnowledgeBase) -> BTreeMap<String, Bitmap> {
    let item_dir = base_dir.join("data").join("icons").join("items");
    let mut map = BTreeMap::new();
    for it in &kb.items {
        if let Some(fname) = it.image_url.rsplit('/').next()
            && !fname.is_empty()
        {
            let p = item_dir.join(fname);
            if let Ok(bytes) = fs::read(&p)
                && let Some(bmp) = decode_bitmap_bytes(&bytes)
            {
                map.insert(it.name.clone(), bmp);
            }
        }
    }
    map
}

fn build_season_select_options(base_dir: &Path) -> Vec<(String, String)> {
    KnowledgeBase::list_seasons(base_dir)
        .into_iter()
        .map(|s| {
            let lbl = s.display_label();
            (s.season_id, lbl)
        })
        .collect()
}

fn draw_champ_avatar(
    ui: &mut Ui<'_>,
    champ_bitmaps: &BTreeMap<String, Bitmap>,
    kb: &KnowledgeBase,
    name: &str,
    px_size: u32,
) {
    let (cost, tip) = if let Some(ch) = kb.get_champion(name) {
        (
            ch.cost,
            format!("{} ({}费 · {})", ch.name, ch.cost, ch.traits.join(" / ")),
        )
    } else {
        (1, name.to_string())
    };
    let border_col = cost_border_color(cost);
    ui.container(
        Style::default()
            .p(2)
            .bg(Color::hex(0x090f1d))
            .border(2, border_col)
            .rounded(12),
    )
    .children(|ui| {
        if let Some(bmp) = champ_bitmaps.get(name) {
            ui.image(bmp).size(px_size, px_size).alt(name).tooltip(tip);
        } else {
            ui.avatar(name).size(px_size).tooltip(tip);
        }
    });
}

fn draw_unit_build_tile(
    ui: &mut Ui<'_>,
    champ_bitmaps: &BTreeMap<String, Bitmap>,
    item_bitmaps: &BTreeMap<String, Bitmap>,
    kb: &KnowledgeBase,
    unit: &OpggUnitBuild,
) {
    let cost = kb.get_champion(&unit.name).map(|c| c.cost).unwrap_or(1);
    let c_col = cost_border_color(cost);
    let is_featured = unit.is_core || !unit.items.is_empty();

    let tile_bg = if is_featured {
        Color::hex(0x132036)
    } else {
        Color::hex(0x0c1424)
    };
    let tile_border = if is_featured {
        c_col.alpha(0.65)
    } else {
        Color::hex(0x1e2f4a)
    };

    ui.container(
        Style::column()
            .w(88)
            .px(6)
            .py(7)
            .gap(5)
            .items_center()
            .bg(tile_bg)
            .border(1, tile_border)
            .rounded(14),
    )
    .children(|ui| {
        ui.container(Style::stack()).children(|ui| {
            draw_champ_avatar(ui, champ_bitmaps, kb, &unit.name, 44);

            if unit.tier >= 3 || unit.is_core {
                let badge_bg = if unit.tier >= 3 {
                    Color::hex(0xf59e0b)
                } else {
                    Color::hex(0x0284c7)
                };
                let badge_txt = if unit.tier >= 3 { "3★" } else { "主C" };
                ui.container(
                    Style::row()
                        .absolute()
                        .top(-4)
                        .right(-6)
                        .px(5)
                        .py(1)
                        .bg(badge_bg)
                        .rounded(99),
                )
                .children(|ui| {
                    ui.text(badge_txt)
                        .text_size(10.0)
                        .font_bold()
                        .text_color(Color::hex(0xffffff));
                });
            }
        });

        ui.text(&unit.name)
            .text_size(12.0)
            .font_medium()
            .text_color(if is_featured {
                Color::hex(0xf8fafc)
            } else {
                Color::hex(0xcbd5e1)
            });

        if !unit.items.is_empty() {
            ui.row().gap(3).items_center().justify_center().children(|ui| {
                for it_name in unit.items.iter().take(3) {
                    if let Some(ibmp) = item_bitmaps.get(it_name) {
                        ui.container(
                            Style::default()
                                .p(1)
                                .bg(Color::hex(0x070b14))
                                .border(1, Color::hex(0xf59e0b).alpha(0.65))
                                .rounded(7),
                        )
                        .children(|ui| {
                            ui.image(ibmp).size(18, 18).alt(it_name).tooltip(it_name);
                        });
                    } else {
                        let short: String = it_name.chars().take(2).collect();
                        ui.container(
                            Style::row()
                                .px(3)
                                .py(1)
                                .bg(Color::hex(0x1e293b))
                                .border(1, Color::hex(0x475569))
                                .rounded(4),
                        )
                        .children(|ui| {
                            ui.text(short).text_size(10.0).tooltip(it_name);
                        });
                    }
                }
            });
        } else {
            ui.container(Style::row().h(20).items_center()).children(|ui| {
                ui.text(format_args!("{cost}费"))
                    .text_size(11.0)
                    .text_color(c_col.alpha(0.85));
            });
        }
    });
}

pub struct TftHarnessApp {
    pub base_dir: PathBuf,
    pub app_icon: Option<Bitmap>,
    pub cfg: AppConfig,
    pub season_options: Vec<(String, String)>,
    pub kb: KnowledgeBase,
    pub champ_bitmaps: BTreeMap<String, Bitmap>,
    pub item_bitmaps: BTreeMap<String, Bitmap>,
    pub learner: SelfLearner,
    pub sentinel: TacticalSentinel,
    pub auto_sync_report: AutoSyncReport,
    pub board: BoardState,
    pub ledger: ScoutLedger,
    pub tracker: MatchmakingTracker,
    pub advice: TacticalAdvice,
    pub three_star: Option<ThreeStarReport>,
    pub matchup: CombatMatchupReport,
    pub quests: Vec<SpecialQuestInsight>,
    pub meta_report: DynamicMetaReport,
    pub next_opponent: NextOpponentPrediction,
    pub econ_timeline: RealtimeEconTimelineReport,
    pub econ_scenario: StreakScenario,
    pub econ_sandbox_expanded: bool,

    pub active_tab: usize,
    pub gallery_source_filter: usize,
    pub deck_search_query: String,
    pub unit_search_query: String,
    pub unit_cost_filter: u8,
    pub compare_target_slot: usize,
    pub compare_equip_bis: bool,
    pub cmp_unit_a: String,
    pub cmp_star_a: u8,
    pub cmp_traits_a: BTreeMap<String, u8>,
    pub cmp_unit_b: String,
    pub cmp_star_b: u8,
    pub cmp_traits_b: BTreeMap<String, u8>,
    pub online_item_cache: BTreeMap<String, RecommendedItemProfile>,
    pub dynamic_roster_search: String,
    pub user_question_draft: String,
    pub main_question_draft: String,
    pub question_box_open: bool,
    pub lock_state_before_question: bool,

    /// 显式实时捕获控制 & 画面诊断预览状态
    pub capture_running: Arc<AtomicBool>,
    pub shared_capture_cfg: Arc<Mutex<CaptureConfig>>,
    pub shared_season_id: Arc<Mutex<String>>,
    pub detected_windows: Vec<WindowCandidate>,
    pub capture_preview_bmp: Option<Bitmap>,
    pub last_capture_source_info: String,
    pub last_capture_ocr_summary: String,
    pub missing_window_streak: u32,

    /// OpenAI SSE 秒级逐字流式参谋通道（严格仅由快捷键或手动提交触发，原子序号可随时抢占，绝不死锁）
    pub ai_gen_seq: Arc<AtomicU64>,
    pub ai_active_gen_id: u64,
    pub ai_streaming: bool,
    pub ai_header_label: String,
    pub ai_stream_text: String,
    pub ai_error_text: Option<String>,
    pub ask_hotkey_id: Arc<AtomicU32>,
    pub registered_ask_hotkey: Option<HotKey>,

    /// Alt+2 主动巡视时间窗运行控制
    pub scout_window_cancel: Option<Arc<AtomicBool>>,
    pub scout_remaining_ms: u64,
    pub scout_captured_count: usize,

    pub status_banner: String,
    pub busy: bool,
    pub needs_season_chess_sync: bool,
    pub startup_synced: bool,
    pub sentinel_started: bool,
    pub sentinel_enabled_flag: Arc<AtomicBool>,
    pub overlay_opened_once: bool,
    pub overlay_visible: bool,
    pub overlay_collapsed: bool,
    pub overlay_locked: bool,
    pub overlay_initial_placed: bool,
    pub has_active_playbook: bool,
    pub in_game_detected: bool,
    pub quit_requested: bool,

    tx: Sender<BgMessage>,
    rx: Receiver<BgMessage>,
    waker: Option<Waker>,
    _hotkey_mgr: Option<GlobalHotKeyManager>,
}

impl TftHarnessApp {
    pub fn new(base_dir: PathBuf) -> Self {
        KnowledgeBase::ensure_season_vault(&base_dir);
        let mut cfg = AppConfig::load(&base_dir);
        let season_options = build_season_select_options(&base_dir);
        if !season_options.iter().any(|(id, _)| id == &cfg.active_season_id)
            && let Some((first_id, _)) = season_options.first()
        {
            cfg.active_season_id = first_id.clone();
        }

        let app_icon = load_embedded_app_icon();
        let kb = KnowledgeBase::load_season(&base_dir, &cfg.active_season_id);
        let needs_season_chess_sync = kb.champions.is_empty();
        let champ_bitmaps = load_champion_bitmaps(&base_dir, &kb);
        let item_bitmaps = load_item_bitmaps(&base_dir, &kb);
        let learner = SelfLearner::load_for_season(&base_dir, &kb.season_id);
        let mut sentinel = TacticalSentinel::default();
        let board = BoardState::default();
        sentinel.mark_plan_refreshed(&board);

        let tracker = MatchmakingTracker::default();
        let ledger = ScoutLedger::default();
        let (three_star, matchup, quests, next_opponent, meta_report) =
            HarnessEngine::evaluate_instant_local(
                &kb,
                &board,
                &ledger,
                &tracker,
                &learner.store.deck_weight_offsets,
                None,
                None,
            );
        let econ_scenario = StreakScenario::CurrentMomentum;
        let econ_timeline = EconomyEngine::evaluate_realtime_economy_timeline(
            &kb,
            &board,
            econ_scenario,
            meta_report.stabilization.expected_stabilize_gold,
        );
        let advice = TacticalAdvice::default();

        let sentinel_enabled_flag = Arc::new(AtomicBool::new(cfg.pivot_trigger_mode != 2));
        let capture_running = Arc::new(AtomicBool::new(false));
        let shared_capture_cfg = Arc::new(Mutex::new(cfg.capture.clone()));
        let shared_season_id = Arc::new(Mutex::new(cfg.active_season_id.clone()));
        let detected_windows = VisionPipeline::list_capturable_windows();
        let (tx, rx) = channel();

        let (cmp_unit_a, cmp_traits_a, cmp_unit_b, cmp_traits_b) =
            Self::pick_default_compare_pair(&kb);
        let init_hk = cfg.ai_trigger_hotkey.clone();

        Self {
            base_dir,
            app_icon,
            cfg,
            season_options,
            kb,
            champ_bitmaps,
            item_bitmaps,
            learner,
            sentinel,
            auto_sync_report: AutoSyncReport::default(),
            board,
            ledger,
            tracker,
            advice,
            three_star,
            matchup,
            quests,
            meta_report,
            next_opponent,
            econ_timeline,
            econ_scenario,
            econ_sandbox_expanded: false,
            active_tab: 0,
            gallery_source_filter: 0,
            deck_search_query: String::new(),
            unit_search_query: String::new(),
            unit_cost_filter: 0,
            compare_target_slot: 0,
            compare_equip_bis: true,
            cmp_unit_a,
            cmp_star_a: 2,
            cmp_traits_a,
            cmp_unit_b,
            cmp_star_b: 2,
            cmp_traits_b,
            online_item_cache: BTreeMap::new(),
            dynamic_roster_search: String::new(),
            user_question_draft: String::new(),
            main_question_draft: String::new(),
            question_box_open: false,
            lock_state_before_question: false,
            capture_running,
            shared_capture_cfg,
            shared_season_id,
            detected_windows,
            capture_preview_bmp: None,
            last_capture_source_info: "尚未开启捕获 · 请点击【🎮 开启游戏内容捕获 (TFT)】或【🖥️ 开启屏幕捕获】".into(),
            last_capture_ocr_summary: format!(
                "等待开启捕获（开启后后台 0-Token 实时监控盘面与必买提醒，按 [{init_hk}] 或 Alt+Q 才触发 AI 调用）"
            ),
            missing_window_streak: 0,
            ai_gen_seq: Arc::new(AtomicU64::new(0)),
            ai_active_gen_id: 0,
            ai_streaming: false,
            ai_header_label: String::new(),
            ai_stream_text: String::new(),
            ai_error_text: None,
            ask_hotkey_id: Arc::new(AtomicU32::new(0)),
            registered_ask_hotkey: None,
            scout_window_cancel: None,
            scout_remaining_ms: 0,
            scout_captured_count: 0,
            status_banner: format!(
                "实机待命就绪 · 开启捕获后后台 0-Token 实时监控游戏情况，按 [{init_hk}] 或 Alt+Q 按需触发 AI 流式参谋"
            ),
            busy: false,
            needs_season_chess_sync,
            startup_synced: false,
            sentinel_started: false,
            sentinel_enabled_flag,
            overlay_opened_once: false,
            overlay_visible: true,
            overlay_collapsed: false,
            overlay_locked: false,
            overlay_initial_placed: false,
            has_active_playbook: false,
            in_game_detected: false,
            quit_requested: false,
            tx,
            rx,
            waker: None,
            _hotkey_mgr: None,
        }
    }

    pub fn overlay_window() -> Window {
        Window::named("overlay")
    }

    fn default_traits_for_unit(kb: &KnowledgeBase, champ_name: &str) -> BTreeMap<String, u8> {
        let mut map = BTreeMap::new();
        if let Some(ch) = kb.get_champion(champ_name) {
            for tr in &ch.traits {
                let spec = UnitCompareEngine::parse_trait_spec(kb, tr);
                // 默认预选中等/首档激活层数，打开即可直观看到带羁绊强度对比
                let def_tier = spec
                    .tiers
                    .get(2)
                    .or_else(|| spec.tiers.get(1))
                    .copied()
                    .unwrap_or(0);
                map.insert(tr.clone(), def_tier);
            }
        }
        map
    }

    fn pick_default_compare_pair(
        kb: &KnowledgeBase,
    ) -> (String, BTreeMap<String, u8>, String, BTreeMap<String, u8>) {
        let mut four_costs: Vec<String> = kb
            .champions
            .iter()
            .filter(|c| c.cost == 4)
            .map(|c| c.name.clone())
            .collect();
        if four_costs.len() < 2 {
            four_costs = kb.champions.iter().map(|c| c.name.clone()).collect();
        }
        let a = four_costs.first().cloned().unwrap_or_default();
        let b = four_costs
            .get(1)
            .or_else(|| four_costs.first())
            .cloned()
            .unwrap_or_default();
        let ta = Self::default_traits_for_unit(kb, &a);
        let tb = Self::default_traits_for_unit(kb, &b);
        (a, ta, b, tb)
    }

    fn ensure_valid_compare_pair(&mut self) {
        if self.kb.get_champion(&self.cmp_unit_a).is_none()
            || self.kb.get_champion(&self.cmp_unit_b).is_none()
        {
            let (a, ta, b, tb) = Self::pick_default_compare_pair(&self.kb);
            if self.kb.get_champion(&self.cmp_unit_a).is_none() {
                self.cmp_unit_a = a;
                self.cmp_traits_a = ta;
            }
            if self.kb.get_champion(&self.cmp_unit_b).is_none() {
                self.cmp_unit_b = b;
                self.cmp_traits_b = tb;
            }
        }
    }

    fn select_compare_unit(&mut self, slot: usize, champ_name: String) {
        let def_tr = Self::default_traits_for_unit(&self.kb, &champ_name);
        if slot == 0 {
            self.cmp_unit_a = champ_name;
            self.cmp_traits_a = def_tr;
        } else {
            self.cmp_unit_b = champ_name;
            self.cmp_traits_b = def_tr;
        }
    }

    fn spawn_fetch_single_champ_opgg_build(&mut self, champ_name: String) {
        if self.busy {
            return;
        }
        self.busy = true;
        let kb = self.kb.clone();
        let proxy = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = format!("正在向 OP.GG 实时查询【{champ_name}】百万场排位最优神装榜...");

        thread::spawn(move || {
            match UnitCompareEngine::fetch_opgg_champion_builds_realtime(&kb, &champ_name, &proxy) {
                Ok(profile) => {
                    let _ = tx.send(BgMessage::SingleChampBuildFetched {
                        champ_name,
                        profile,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(e));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    pub fn overlay_options(locked: bool) -> Options {
        let dark = hextech_dark_theme();
        let mut opts = Options::new("TFT Harness Playbook HUD")
            .size(OVERLAY_WIDTH, 420)
            .min_size(OVERLAY_WIDTH, 56)
            .max_size(OVERLAY_WIDTH, 920)
            .resizable(false)
            .always_on_top(true)
            .decorations(false)
            .transparent(true)
            .click_through(locked)
            .focused(false)
            .skip_taskbar(true)
            .appearance(Appearance::Dark)
            .locale(Locale::zh_cn())
            .themes(dark, dark);
        if let Some(icon) = load_embedded_app_icon() {
            opts = opts.icon(icon);
        }
        opts
    }

    /// 毫秒级热切换大版本 / 赛季独立档案，并点亮【同步版本棋子】提醒
    fn switch_active_season(&mut self, new_season_id: String) {
        self.cfg.active_season_id = new_season_id.clone();
        if let Ok(mut guard) = self.shared_season_id.lock() {
            *guard = new_season_id.clone();
        }
        let _ = self.cfg.save(&self.base_dir);
        self.kb = KnowledgeBase::load_season(&self.base_dir, &new_season_id);
        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &self.kb);
        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &self.kb);
        self.learner = SelfLearner::load_for_season(&self.base_dir, &self.kb.season_id);
        self.online_item_cache.clear();
        self.dynamic_roster_search.clear();
        self.board.clear_match_ephemeral_state();
        self.ensure_valid_compare_pair();
        self.needs_season_chess_sync = true;
        self.recompute_local(None);
        if self.kb.champions.is_empty() {
            self.status_banner = format!(
                "已切换至大版本【{} · {}】（本地尚未下载该版本棋子），请点击高亮的【同步版本棋子】按钮拉取弈子与头像！",
                self.kb.season_id, self.kb.season_rules.season_name
            );
        } else {
            self.status_banner = format!(
                "已切换大版本至【{} · {}】(补丁 {} · {}弈子 / {}羁绊) · 点击【同步版本棋子】可随时重新拉取该版本最新热补丁棋子",
                self.kb.season_id,
                self.kb.season_rules.season_name,
                self.kb.version,
                self.kb.champions.len(),
                self.kb.traits.len()
            );
        }
    }

    /// 独立按钮 1：重新同步【当前选中大版本】的官方棋子、羁绊、装备、符文与缺失头像贴图
    fn spawn_sync_season_champions(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let base_dir = self.base_dir.clone();
        let target_sid = self.cfg.active_season_id.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = format!(
            "正在同步大版本【{target_sid}】官方棋子库、特质/职业羁绊及缺失头像贴图..."
        );

        thread::spawn(move || {
            match AutoSyncEngine::sync_season_champions_only(&base_dir, &target_sid) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual: true,
                        clear_chess_sync_flag: true,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(format!(
                        "同步版本【{target_sid}】棋子失败: {e}"
                    )));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 独立按钮 2：实时从 OP.GG MCP 接口拉取最新排位高分段推荐阵容
    fn spawn_sync_opgg_realtime(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let base_dir = self.base_dir.clone();
        let cur_season = self.cfg.active_season_id.clone();
        let proxy_url = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = "正在实时连接 OP.GG 拉取最新高分段推荐阵容、神装与阵容码...".into();

        thread::spawn(move || {
            match AutoSyncEngine::sync_opgg_decks_realtime(&base_dir, &cur_season, &proxy_url) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual: true,
                        clear_chess_sync_flag: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(e));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 独立按钮 2B：实时从 Blitz.gg 统计接口拉取全量阵容（默认 PLATINUM+）并与 OP.GG 智能融合
    fn spawn_sync_blitz_realtime(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let base_dir = self.base_dir.clone();
        let cur_season = self.cfg.active_season_id.clone();
        let blitz_rank = self.cfg.blitz_rank_filter.clone();
        let proxy_url = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = format!(
            "正在实时连接 Blitz.gg ({}) 拉取全量聚类阵容、选秀散件序与专属海克斯...",
            normalize_blitz_rank(&blitz_rank)
        );

        thread::spawn(move || {
            match AutoSyncEngine::sync_blitz_decks_realtime(
                &base_dir,
                &cur_season,
                &blitz_rank,
                &proxy_url,
            ) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual: true,
                        clear_chess_sync_flag: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(e));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 独立按钮 2C：一键同步 OP.GG + Blitz.gg 双擎最新阵容并完成同核交叉认证
    fn spawn_sync_dual_decks_realtime(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let base_dir = self.base_dir.clone();
        let cur_season = self.cfg.active_season_id.clone();
        let blitz_rank = self.cfg.blitz_rank_filter.clone();
        let proxy_url = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = format!(
            "正在实时连接 OP.GG + Blitz.gg ({}) 执行双擎阵容同步与同核交叉认证...",
            normalize_blitz_rank(&blitz_rank)
        );

        thread::spawn(move || {
            match AutoSyncEngine::sync_all_meta_decks_realtime(
                &base_dir,
                &cur_season,
                &blitz_rank,
                &proxy_url,
            ) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual: true,
                        clear_chess_sync_flag: false,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(e));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 独立按钮 3：在线刷新国服官方最新在架/返场/恭喜发财大版本总表
    fn spawn_refresh_official_catalog(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        let base_dir = self.base_dir.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.status_banner = "正在刷新腾讯国服官方在架/返场大版本目录...".into();

        thread::spawn(move || {
            match KnowledgeBase::refresh_official_catalog(&base_dir) {
                Ok(list) => {
                    let opts = build_season_select_options(&base_dir);
                    let names: Vec<String> = list
                        .iter()
                        .take(5)
                        .map(|e| format!("{}({})", e.season_id, e.season_name))
                        .collect();
                    let _ = tx.send(BgMessage::CatalogRefreshed {
                        options: opts,
                        notice: format!(
                            "已刷新国服官方大版本列表（共 {} 个可选版本：{} ...）",
                            list.len(),
                            names.join(" / ")
                        ),
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgMessage::StatusNotice(format!(
                        "刷新官方大版本目录失败: {e}"
                    )));
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 启动后台静默全同步（棋子 + OP.GG）
    fn spawn_season_sync(&mut self, is_manual: bool) {
        if is_manual {
            if self.busy {
                return;
            }
            self.busy = true;
            self.status_banner =
                "正在全量同步当前版本国服棋子库、羁绊变动与 OP.GG 实时阵容...".into();
        }
        let base_dir = self.base_dir.clone();
        let cur_season = self.cfg.active_season_id.clone();
        let proxy_url = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let _ = KnowledgeBase::refresh_official_catalog(&base_dir);
            match AutoSyncEngine::run_season_sync(&base_dir, &cur_season, &proxy_url) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual,
                        clear_chess_sync_flag: true,
                    });
                }
                Err(e) => {
                    if is_manual {
                        let _ = tx.send(BgMessage::StatusNotice(format!("全量同步失败: {e}")));
                    }
                }
            }
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn sync_shared_capture_cfg(&mut self) {
        if let Ok(mut guard) = self.shared_capture_cfg.lock() {
            *guard = self.cfg.capture.clone();
        }
        let _ = self.cfg.save(&self.base_dir);
    }

    /// 显式开启【游戏内容捕获 (默认锁定国服 TFT 窗口)】或【屏幕捕获】
    fn start_capture_mode(&mut self, source_type: &str) {
        self.cfg.capture.source_type = source_type.to_string();
        if source_type == "window" && self.cfg.capture.window_keyword.trim().is_empty() {
            self.cfg.capture.window_keyword = "TFT".to_string();
        }
        self.sync_shared_capture_cfg();
        self.missing_window_streak = 0;
        self.capture_running.store(true, Ordering::Relaxed);
        self.overlay_visible = true;
        self.status_banner = if source_type == "window" {
            format!(
                "🟢 已开启【游戏内容实时监控】（目标窗口: {} · 0 Token 常驻）· 按 [{}] 一键呼叫 AI 参谋，局末自动清屏",
                self.cfg.capture.window_keyword, self.cfg.ai_trigger_hotkey
            )
        } else {
            format!(
                "🟢 已开启【屏幕实时监控】（显示器 #{} · 0 Token 常驻）· 按 [{}] 一键呼叫 AI 参谋，局末自动清屏",
                self.cfg.capture.monitor_index, self.cfg.ai_trigger_hotkey
            )
        };
        self.spawn_single_capture_probe(0);
    }

    fn stop_capture(&mut self) {
        self.capture_running.store(false, Ordering::Relaxed);
        self.last_capture_source_info = "⚪ 实时捕获已暂停 · 点击上方按钮可随时重新开启".into();
        self.status_banner = "已停止后台实时捕获。".into();
    }

    /// 立即或延时 N 秒抓拍一帧送入预览诊断台（便于单屏玩家切回游戏窗口实测捕获画面与 OCR 数字）
    fn spawn_single_capture_probe(&mut self, delay_secs: u64) {
        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cap_cfg = self.cfg.capture.clone();
        let mut snap_board = self.board.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        if delay_secs > 0 {
            self.status_banner = format!(
                "⏱️ {delay_secs} 秒延时抓拍倒计时中：请立即切回《云顶之弈》(TFT) 窗口保持在画面中..."
            );
        }

        thread::spawn(move || {
            if delay_secs > 0 {
                thread::sleep(Duration::from_secs(delay_secs));
            }
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                match VisionPipeline::capture_by_config(&cap_cfg) {
                    Ok(CapturedFrameInfo {
                        image,
                        source_label,
                        capture_ms,
                        is_black_frame,
                    }) => {
                        let preview = Some(VisionPipeline::make_preview_rgba(&image, 320));
                        let ext =
                            VisionPipeline::extract_main_board(&base_dir, &kb, &image, &mut snap_board);
                        let _ = tx.send(BgMessage::RealtimeFrameSampled {
                            board: snap_board,
                            extract: ext,
                            source_label,
                            capture_ms,
                            is_black: is_black_frame,
                            preview_rgba: preview,
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(BgMessage::CaptureWindowMissing(e));
                    }
                }
            }));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 后台 1.5 秒高频实时协调环（开启捕获后自动抓取 TFT 窗口/屏幕、同步盘面、顺手记 1/2 切看的对手、嗅探局末清屏）
    fn start_passive_sentinel_loop(&mut self, waker: Waker) {
        let base_dir = self.base_dir.clone();
        let capture_running = self.capture_running.clone();
        let shared_cap = self.shared_capture_cfg.clone();
        let shared_sid = self.shared_season_id.clone();
        let tx = self.tx.clone();

        thread::spawn(move || {
            let mut cur_sid = shared_sid
                .lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| "2026.S19".into());
            let mut kb = KnowledgeBase::load_season(&base_dir, &cur_sid);
            let mut rolling_board = BoardState::default();

            loop {
                if !capture_running.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(450));
                    continue;
                }
                thread::sleep(Duration::from_millis(1500));
                if !capture_running.load(Ordering::Relaxed) {
                    continue;
                }

                if let Ok(latest_sid) = shared_sid.lock()
                    && *latest_sid != cur_sid
                {
                    cur_sid = latest_sid.clone();
                    kb = KnowledgeBase::load_season(&base_dir, &cur_sid);
                }

                let cap_cfg = shared_cap
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();

                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match VisionPipeline::capture_by_config(&cap_cfg) {
                        Ok(CapturedFrameInfo {
                            image,
                            source_label,
                            capture_ms,
                            is_black_frame,
                        }) => {
                            let preview = Some(VisionPipeline::make_preview_rgba(&image, 320));
                            let ext = VisionPipeline::extract_main_board(
                                &base_dir,
                                &kb,
                                &image,
                                &mut rolling_board,
                            );
                            if ext.is_game_over_screen {
                                rolling_board = BoardState::default();
                            }
                            let _ = tx.send(BgMessage::RealtimeFrameSampled {
                                board: rolling_board.clone(),
                                extract: ext,
                                source_label,
                                capture_ms,
                                is_black: is_black_frame,
                                preview_rgba: preview,
                            });
                            waker.wake();
                        }
                        Err(e) => {
                            let _ = tx.send(BgMessage::CaptureWindowMissing(e));
                            waker.wake();
                        }
                    }
                }));
            }
        });
    }

    fn init_hotkeys(&mut self, waker: Waker) {
        let Ok(mgr) = GlobalHotKeyManager::new() else {
            return;
        };
        let hk_ask = parse_ai_trigger_hotkey(&self.cfg.ai_trigger_hotkey);
        let hk_qbox = HotKey::new(Some(Modifiers::ALT), Code::KeyQ);
        let hk_scout = HotKey::new(Some(Modifiers::ALT), Code::Digit2);
        let hk_three = HotKey::new(Some(Modifiers::ALT), Code::Digit3);
        let hk_reset = HotKey::new(Some(Modifiers::ALT), Code::Digit0);
        let hk_toggle = HotKey::new(Some(Modifiers::ALT), Code::KeyH);
        let hk_lock = HotKey::new(Some(Modifiers::ALT), Code::KeyL);

        for hk in [hk_ask, hk_qbox, hk_scout, hk_three, hk_reset, hk_toggle, hk_lock] {
            let _ = mgr.register(hk);
        }

        self.registered_ask_hotkey = Some(hk_ask);
        self.ask_hotkey_id.store(hk_ask.id(), Ordering::Relaxed);
        let ask_id_shared = self.ask_hotkey_id.clone();
        let id_q = hk_qbox.id();
        let id_s = hk_scout.id();
        let id_t = hk_three.id();
        let id_r = hk_reset.id();
        let id_h = hk_toggle.id();
        let id_l = hk_lock.id();

        let tx = self.tx.clone();
        thread::spawn(move || {
            let receiver = GlobalHotKeyEvent::receiver();
            loop {
                if let Ok(ev) = receiver.recv_timeout(Duration::from_millis(220))
                    && ev.state == HotKeyState::Pressed
                {
                    let act = if ev.id == ask_id_shared.load(Ordering::Relaxed) {
                        Some(HotkeyAction::AskAiQuick)
                    } else if ev.id == id_q {
                        Some(HotkeyAction::OpenQuestionBox)
                    } else if ev.id == id_s {
                        Some(HotkeyAction::ToggleScoutWindow)
                    } else if ev.id == id_t {
                        Some(HotkeyAction::AskThreeStarFocus)
                    } else if ev.id == id_r {
                        Some(HotkeyAction::ResetMatch)
                    } else if ev.id == id_h {
                        Some(HotkeyAction::ToggleOverlay)
                    } else if ev.id == id_l {
                        Some(HotkeyAction::ToggleOverlayLock)
                    } else {
                        None
                    };
                    if let Some(a) = act {
                        let _ = tx.send(BgMessage::HotkeyTriggered(a));
                        waker.wake();
                    }
                }
            }
        });
        self._hotkey_mgr = Some(mgr);
    }

    /// 毫秒级热切换【一键呼叫 AI 参谋】全局快捷键（无需重启客户端立即生效）
    fn set_ai_trigger_hotkey(&mut self, raw_preset: &str) {
        let normalized = normalize_ai_trigger_hotkey(raw_preset).to_string();
        if self.cfg.ai_trigger_hotkey == normalized {
            return;
        }
        let new_hk = parse_ai_trigger_hotkey(&normalized);
        if let Some(mgr) = &self._hotkey_mgr {
            if let Some(old_hk) = self.registered_ask_hotkey.take() {
                let _ = mgr.unregister(old_hk);
            }
            let _ = mgr.register(new_hk);
        }
        self.registered_ask_hotkey = Some(new_hk);
        self.ask_hotkey_id.store(new_hk.id(), Ordering::Relaxed);
        self.cfg.ai_trigger_hotkey = normalized.clone();
        let _ = self.cfg.save(&self.base_dir);
        self.status_banner = format!(
            "⚡ 已将【一键呼叫 AI 参谋】触发快捷键切换为 [{normalized}]（已热生效并保存）"
        );
    }

    /// 玩家按下触发快捷键（或点击“问AI”快捷按钮）时主动发起 AI 流式参谋（自动融合后台实时盘面与现存转折警报）
    fn trigger_key_ai_quick(&mut self) {
        let context = if let Some(alert) = self.sentinel.active_alert.take() {
            format!("按键触发 [{}] · 针对转折事件：{}", self.cfg.ai_trigger_hotkey, alert.title)
        } else {
            format!(
                "按键触发 [{}] · 阶段 {} 实时战术参谋",
                self.cfg.ai_trigger_hotkey, self.board.stage
            )
        };
        self.spawn_stream_ai(true, None, Some(context));
    }

    pub(crate) fn recompute_local(&mut self, question: Option<&str>) {
        let dry_spent = self.sentinel.is_dry_roll_state(&self.board);
        let det = HarnessEngine::build_instant_bundle(
            &self.kb,
            &self.board,
            &self.ledger,
            &self.tracker,
            &self.learner.store.deck_weight_offsets,
            dry_spent,
            question,
        );
        self.three_star = det.three_star;
        self.matchup = det.matchup;
        self.quests = det.quests;
        self.meta_report = det.meta_report;
        self.next_opponent = det.next_opponent;
        self.advice = det.advice;
        if let Some(lock_notice) =
            MetaAdvisor::apply_auto_commitment(&mut self.board, &self.meta_report)
        {
            self.status_banner = lock_notice;
        }
        self.refresh_econ_timeline();
    }

    fn refresh_econ_timeline(&mut self) {
        let carry_hint: Option<(String, u8)> = self
            .meta_report
            .priority_hold_units
            .iter()
            .find(|u| u.role_tag.contains("主C"))
            .map(|u| (u.name.clone(), u.cost));
        self.econ_timeline = EconomyEngine::evaluate_realtime_economy_timeline_for_comp(
            &self.kb,
            &self.board,
            self.econ_scenario,
            self.meta_report.stabilization.expected_stabilize_gold,
            carry_hint.as_ref().map(|(n, c)| (n.as_str(), *c)),
        );
    }

    /// 将指定参考阵容直接拍板锁定为本局主线策略（供定阵罗盘与 Tab 3 阵容画廊共用）
    fn apply_deck_as_locked_mainline(&mut self, dk: &OpggMetaDeck) {
        let mut t_counts: BTreeMap<String, usize> = BTreeMap::new();
        for fu in &dk.final_units {
            if let Some(ch) = self.kb.get_champion(&fu.name) {
                for t in &ch.traits {
                    *t_counts.entry(t.clone()).or_insert(0) += 1;
                }
            }
        }
        let anchor_trait = t_counts
            .into_iter()
            .filter(|(_, c)| *c >= 3)
            .max_by_key(|(_, c)| *c)
            .map(|(t, _)| t);
        let anchor_carry = dk
            .final_units
            .iter()
            .filter(|u| u.is_core || !u.items.is_empty())
            .max_by_key(|u| self.kb.get_champion(&u.name).map(|c| c.cost).unwrap_or(1))
            .map(|u| u.name.clone());
        let deck_name = dk.name_cn.clone();
        let src_tag = dk.source.clone();
        self.board.base_intent = BaseStrategyIntent {
            target_trait: anchor_trait,
            target_carry: anchor_carry,
            source_note: format!("玩家拍板锁定[{src_tag}]"),
            user_explicit: true,
            auto_committed_lock: true,
            committed_deck_id: Some(dk.id.clone()),
        };
        self.recompute_local(None);
        self.status_banner = format!(
            "🔒 已锁定本局主线阵容：【{deck_name}】({src_tag}) · 上人口规划、留牌清单与锁血期望已同步对齐"
        );
    }

    /// 玩家在实时定阵罗盘中一键点选锁定某套推荐路线为主线
    fn lock_recommended_deck(&mut self, deck_idx: usize) {
        if let Some(dk) = self
            .meta_report
            .top_recommendations
            .get(deck_idx)
            .map(|r| r.deck.clone())
        {
            self.apply_deck_as_locked_mainline(&dk);
        }
    }

    fn spawn_ask_ai(&mut self, capture_screen: bool, custom_question: Option<String>) {
        self.spawn_stream_ai(capture_screen, custom_question, None);
    }

    /// 秒级 SSE 逐字流式 AI 参谋（同时服务【后台每回合/事件自动触发】与【用户随时主动提问】，原子序号随时抢占，永不死锁！）
    fn spawn_stream_ai(
        &mut self,
        capture_fresh_frame: bool,
        custom_question: Option<String>,
        auto_trigger_reason: Option<String>,
    ) {
        let clean_q = custom_question
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let gen_id = self.ai_gen_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.ai_active_gen_id = gen_id;
        self.ai_streaming = true;
        self.ai_stream_text.clear();
        self.ai_error_text = None;
        self.overlay_visible = true;
        self.overlay_collapsed = false;

        if let Some(q) = &clean_q {
            match self.kb.parse_user_strategy_intent(q) {
                IntentUpdateAction::Set(intent) => {
                    self.board.base_intent = intent;
                }
                IntentUpdateAction::Clear => {
                    self.board.base_intent.clear();
                }
                IntentUpdateAction::NoChange => {}
            }
            if (q.contains("羁绊天梯") || q.contains("羁绊追踪"))
                && !self.board.active_augments.iter().any(|a| a.contains("羁绊天梯"))
            {
                self.board.active_augments.push("羁绊天梯".to_string());
            }
            for u7 in self.kb.season_rules.seven_cost_unlocks.keys() {
                if q.contains(u7) && !self.board.active_special_quest.contains(u7) {
                    self.board.active_special_quest = u7.clone();
                }
            }
            self.ai_header_label = format!("🙋 你的提问：{q}");
            self.has_active_playbook = true;
            self.recompute_local(Some(q));
            self.status_banner = format!("⚡ 正在流式连接 AI 解答「{q}」...");
        } else {
            let reason = auto_trigger_reason
                .clone()
                .unwrap_or_else(|| format!("阶段 {} 实时战术推演", self.board.stage));
            self.ai_header_label = format!("🔄 {reason}");
            if self.in_game_detected {
                self.has_active_playbook = true;
                self.recompute_local(None);
            }
            self.status_banner = format!("⚡ {reason} · 正在流式刷新 HUD...");
        }

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cfg = self.cfg.clone();
        let mut board = self.board.clone();
        let mut ledger = self.ledger.clone();
        let mut tracker = self.tracker.clone();
        let offsets = self.learner.store.deck_weight_offsets.clone();
        let dry_spent_prev = self.sentinel.is_dry_roll_state(&self.board);
        let already_in_game = self.in_game_detected;
        let gen_seq_ref = self.ai_gen_seq.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let run_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut b64 = None;

                if capture_fresh_frame {
                    match VisionPipeline::capture_by_config(&cfg.capture) {
                        Ok(CapturedFrameInfo {
                            image,
                            is_black_frame,
                            ..
                        }) if !is_black_frame => {
                            let preview = Some(VisionPipeline::make_preview_rgba(&image, 320));
                            let ext =
                                VisionPipeline::extract_main_board(&base_dir, &kb, &image, &mut board);
                            if ext.is_valid_in_game_hud {
                                tracker.update_from_vision(
                                    &ext.sidebar_players,
                                    ext.current_fought_opponent.as_deref(),
                                );
                                if !ext.pvp_enemy_units.is_empty() {
                                    tracker.upsert_opponent_observation(
                                        &kb,
                                        ext.current_fought_opponent.as_deref(),
                                        &board.stage,
                                        &ext.pvp_enemy_units,
                                        &ext.pvp_enemy_counts,
                                        true,
                                    );
                                }
                                ledger.sync_from_alive_opponents(
                                    tracker.aggregated_alive_enemy_counts(),
                                );
                                if cfg.llm.vision_enabled {
                                    b64 = VisionPipeline::encode_jpeg_base64(&image);
                                }
                                let instant_bundle = HarnessEngine::build_instant_bundle(
                                    &kb,
                                    &board,
                                    &ledger,
                                    &tracker,
                                    &offsets,
                                    dry_spent_prev,
                                    clean_q.as_deref(),
                                );
                                let _ = tx.send(BgMessage::AiStreamVisionSynced {
                                    gen_id,
                                    board: board.clone(),
                                    extract: ext,
                                    bundle: Box::new(instant_bundle),
                                    preview_rgba: preview,
                                });
                                if let Some(w) = &waker {
                                    w.wake();
                                }
                            } else if clean_q.is_none() && !already_in_game {
                                let fallback = "当前画面未检出《云顶之弈》局内阶段或商店 HUD，请进入对局并点击【🎮 开启游戏内容捕获 (TFT)】。".to_string();
                                let _ = tx.send(BgMessage::AiStreamFinished {
                                    gen_id,
                                    result: Err(fallback.clone()),
                                    fallback_reply: fallback,
                                });
                                if let Some(w) = &waker {
                                    w.wake();
                                }
                                return;
                            }
                        }
                        Err(e) if clean_q.is_none() && !already_in_game => {
                            let clean_e = e.trim_start_matches("WindowNotFound:").to_string();
                            let _ = tx.send(BgMessage::AiStreamFinished {
                                gen_id,
                                result: Err(clean_e.clone()),
                                fallback_reply: format!(
                                    "{clean_e}（进入国服 TFT 窗口对局后点击【🎮 开启游戏内容捕获】即可自动实时运行）"
                                ),
                            });
                            if let Some(w) = &waker {
                                w.wake();
                            }
                            return;
                        }
                        _ => {}
                    }
                }

                let bundle = HarnessEngine::build_instant_bundle(
                    &kb,
                    &board,
                    &ledger,
                    &tracker,
                    &offsets,
                    dry_spent_prev,
                    clean_q.as_deref(),
                );
                let local_fallback =
                    HarnessEngine::format_instant_local_reply(&board, &bundle, clean_q.as_deref());

                if !LlmClient::is_configured(&cfg.llm) {
                    let msg = format!(
                        "{local_fallback}\n（💡 提示：尚未填写 API Key，以上由本地物理引擎 0ms 生成；在 Tab 6 填入 Key 后可启用大模型流式深度解答）"
                    );
                    let _ = tx.send(BgMessage::AiStreamFinished {
                        gen_id,
                        result: Ok(msg),
                        fallback_reply: local_fallback,
                    });
                    if let Some(w) = &waker {
                        w.wake();
                    }
                    return;
                }

                let reason_str = auto_trigger_reason
                    .as_deref()
                    .unwrap_or("当前回合实时战术推演");
                let (sys_p, usr_p) = HarnessEngine::build_realtime_stream_prompts(
                    &base_dir,
                    &kb,
                    &board,
                    &bundle,
                    reason_str,
                    clean_q.as_deref(),
                );
                let img_arg = if cfg.llm.vision_enabled {
                    b64.as_deref()
                } else {
                    None
                };

                let stream_res = LlmClient::chat_stream(
                    &cfg.llm,
                    &cfg.proxy_url,
                    &sys_p,
                    &usr_p,
                    img_arg,
                    || gen_seq_ref.load(Ordering::Relaxed) != gen_id,
                    |partial| {
                        let _ = tx.send(BgMessage::AiStreamDelta {
                            gen_id,
                            text: partial.to_string(),
                        });
                        if let Some(w) = &waker {
                            w.wake();
                        }
                    },
                );

                if gen_seq_ref.load(Ordering::Relaxed) == gen_id {
                    let _ = tx.send(BgMessage::AiStreamFinished {
                        gen_id,
                        result: stream_res,
                        fallback_reply: local_fallback,
                    });
                    if let Some(w) = &waker {
                        w.wake();
                    }
                }
            }));

            if run_res.is_err() {
                let _ = tx.send(BgMessage::AiStreamFinished {
                    gen_id,
                    result: Err("后台流式推演异常已自动拦截恢复".into()),
                    fallback_reply: "已自动回退至下方本地物理引擎建议。".into(),
                });
                if let Some(w) = waker {
                    w.wake();
                }
            }
        });
    }

    /// 双模无风险巡视时间窗（对齐国服按 1 / 2 键上下切换查看对手棋盘）
    fn toggle_scout_time_window(&mut self) {
        if let Some(cancel) = self.scout_window_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
            self.scout_remaining_ms = 0;
            self.status_banner = format!(
                "已提前封存本次巡视快照（累计已归档 {} 家对手阵容与行为特征）",
                self.tracker.opponents.iter().filter(|o| !o.threat_tag.is_empty()).count()
            );
            return;
        }

        let duration_secs = self.cfg.scout_window_seconds.clamp(3, 12);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.scout_window_cancel = Some(cancel_flag.clone());
        self.scout_remaining_ms = duration_secs * 1000;
        self.scout_captured_count = 0;
        self.overlay_collapsed = false;
        self.status_banner = format!(
            "巡视时间窗已开启 ({duration_secs}s)：若开有 WeGame 全场面板将一图秒扫，否则请在游戏内按 1 / 2 键上下快速查看对手棋盘..."
        );

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cap_cfg = self.cfg.capture.clone();
        let board_seed = self.board.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let start = Instant::now();
            let total_dur = Duration::from_secs(duration_secs);

            while !cancel_flag.load(Ordering::Relaxed) {
                let elapsed = start.elapsed();
                if elapsed >= total_dur {
                    break;
                }
                let rem_ms = (total_dur - elapsed).as_millis() as u64;

                if let Ok(frame) = VisionPipeline::capture_by_config(&cap_cfg)
                    && !frame.is_black_frame
                {
                    let mut b = board_seed.clone();
                    let ext = VisionPipeline::extract_opponent_scout(&base_dir, &kb, &frame.image, &mut b);
                    let found_wegame_all = !ext.wegame_batch_opponents.is_empty();
                    let _ = tx.send(BgMessage::ScoutFrameSampled {
                        board: b,
                        extract: ext,
                        remaining_ms: rem_ms,
                    });
                    if let Some(w) = &waker {
                        w.wake();
                    }
                    if found_wegame_all {
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(320));
            }

            let _ = tx.send(BgMessage::ScoutWindowFinished);
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn open_floating_question_box(&mut self) {
        self.overlay_visible = true;
        self.overlay_collapsed = false;
        if !self.question_box_open {
            self.lock_state_before_question = self.overlay_locked;
            self.overlay_locked = false;
            self.question_box_open = true;
        } else {
            self.question_box_open = false;
            self.overlay_locked = self.lock_state_before_question;
        }
    }

    fn submit_question_and_restore_lock(&mut self, q: String) {
        self.question_box_open = false;
        self.overlay_locked = self.lock_state_before_question;
        self.user_question_draft.clear();
        self.spawn_stream_ai(true, Some(q), None);
    }

    /// 对局结束（TFT 窗口退出关闭或检出结算画面）或手动重置时：沉淀本局经验并 100% 清空 HUD 提示面板！
    fn auto_clear_hud_on_game_over(&mut self, reason: &str) {
        let aggro_peers = self
            .tracker
            .opponents
            .iter()
            .filter(|o| o.behavior_tags.iter().any(|t| t.contains("激进")))
            .count();
        if aggro_peers >= 2 {
            self.learner.record_opponent_behavior_lesson(format!(
                "对手行为生态复盘：当前分段常见多家在 4-1 激进提前抢 4 费卡池({aggro_peers}家)，热门主C需在 4-1 错峰抢搜或准备平替C止损"
            ));
        }
        let evo_note = self.learner.finalize_match_and_evolve(&self.base_dir);

        // 立即中止任何旧局在途流式响应并彻底清空 HUD 面板
        self.ai_gen_seq.fetch_add(1, Ordering::SeqCst);
        self.ai_streaming = false;
        self.ai_header_label.clear();
        self.ai_stream_text.clear();
        self.ai_error_text = None;
        self.missing_window_streak = 0;

        self.board = BoardState::default();
        self.ledger.reset();
        self.tracker.reset_for_new_match();
        self.sentinel.reset_on_new_match();
        self.has_active_playbook = false;
        self.in_game_detected = false;
        self.advice = TacticalAdvice::default();
        self.three_star = None;
        self.quests.clear();
        self.next_opponent = self.tracker.predict_next_opponents();
        self.econ_scenario = StreakScenario::CurrentMomentum;
        self.econ_timeline = EconomyEngine::evaluate_realtime_economy_timeline(
            &self.kb,
            &self.board,
            self.econ_scenario,
            self.meta_report.stabilization.expected_stabilize_gold,
        );
        self.last_capture_ocr_summary = "✨ 上局已结束并清空 HUD 面板 · 等待下一局对局启动".into();
        self.status_banner = match evo_note {
            Some(msg) => format!("{reason} · 自进化归档: {msg}"),
            None => reason.to_string(),
        };
    }

    fn handle_new_match_reset(&mut self) {
        self.auto_clear_hud_on_game_over("已清空 HUD 提示面板与旧局记牌，进入新对局待命态。");
    }

    // ======================= Window 2: 多回合战术剧本 & 按需解惑悬浮窗 (全流式防挤压 + 高 DPI 工作区自适应) =======================
    #[cfg(test)]
    pub fn render_overlay_for_test(&mut self, ui: &mut Ui<'_>) {
        self.render_overlay(ui);
    }

    fn render_overlay(&mut self, ui: &mut Ui<'_>) {
        let monitor_work_area = ui.window_monitor().map(|m| m.work_area);
        if !self.overlay_initial_placed
            && let Some(area) = monitor_work_area
        {
            let tx = (area.right() - OVERLAY_WIDTH - 16.0).max(10.0);
            let ty = (area.y + 14.0).max(10.0);
            self.overlay_initial_placed = true;
            ui.set_window_position(tx, ty);
        }
        let monitor_max_h = monitor_work_area
            .map(|a| (a.h - 28.0).clamp(320.0, 880.0))
            .unwrap_or(820.0);

        let effective_lock = self.overlay_locked && !self.question_box_open;
        ui.set_click_through(effective_lock);

        let outer_bg = Color::hex(0x070c17).alpha(0.95);
        let section_bg = Color::hex(0x0d1627).alpha(0.93);
        let is_emergency_mode = (self.in_game_detected || self.has_active_playbook)
            && self.matchup.survival.tier.is_emergency_or_worse();
        let has_pivot_alert = self.sentinel.active_alert.is_some() || is_emergency_mode;
        let border_col = if is_emergency_mode {
            Color::hex(0xef4444)
        } else if self.sentinel.active_alert.is_some() {
            Color::hex(0xf59e0b)
        } else if effective_lock {
            Color::hex(0x38bdf8).alpha(0.52)
        } else {
            Color::hex(0xfbbf24).alpha(0.85)
        };

        let green_col = Color::hex(0x22c55e);
        let green_light = Color::hex(0x4ade80);
        let amber_col = Color::hex(0xf59e0b);
        let amber_light = Color::hex(0xfbbf24);
        let red_col = Color::hex(0xf87171);
        let cyan_col = Color::hex(0x38bdf8);
        let purple_col = Color::hex(0xc084fc);
        let muted_col = Color::hex(0x94a3b8);

        let mut clicked_ctrl = false;
        let mut trigger_quick_ask = false;
        let mut trigger_clear_hud = false;
        let mut trigger_clear_intent = false;
        let mut trigger_lock_top1 = false;
        let mut dismiss_alert = false;
        let mut chosen_question: Option<String> = None;

        let (_, card_resp) = ui
            .container(
                Style::column()
                    .w_fill()
                    .p(12)
                    .gap(7)
                    .bg(outer_bg)
                    .bg_gradient(Gradient::linear(
                        180.0,
                        Color::hex(0x111d33).alpha(0.96),
                        Color::hex(0x070b14).alpha(0.96),
                    ))
                    .border(if has_pivot_alert { 2 } else { 1 }, border_col)
                    .rounded(18),
            )
            .children_with_response(|ui| {
                // ------------------ 顶栏首行：仅放固定品牌短标 + 右侧窗口控制键 (绝不与动态胶囊混排挤压) ------------------
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(6)
                    .drag_window()
                    .children(|ui| {
                    if let Some(icon) = &self.app_icon {
                        ui.image(icon)
                            .size(20, 20)
                            .alt("TFT Harness²")
                            .tooltip("TFT Harness² · 海克斯多回合战术参谋");
                    }
                    ui.text("TFT Harness²")
                        .text_size(12.2)
                        .font_bold()
                        .text_color(Color::hex(0xf1f5f9))
                        .truncate();

                    let mode_col = if effective_lock { cyan_col } else { amber_light };
                    ui.container(
                        Style::row()
                            .px(7)
                            .py(2)
                            .gap(4)
                            .items_center()
                            .bg(mode_col.alpha(0.15))
                            .border(1, mode_col.alpha(0.42))
                            .rounded(99),
                    )
                    .children(|ui| {
                        ui.icon(if effective_lock {
                            IconName::Lock
                        } else {
                            IconName::Move
                        })
                        .size(11)
                        .text_color(mode_col);
                        ui.text(if effective_lock {
                            "穿透中 (Alt+L解锁)"
                        } else {
                            "可拖动"
                        })
                        .text_size(10.5)
                        .font_medium()
                        .text_color(mode_col)
                        .truncate();
                    });

                    ui.spacer();

                    if !effective_lock {
                        if ui
                            .button("问AI")
                            .icon(IconName::MessageCircle)
                            .outline()
                            .small()
                            .tooltip("展开快捷提问框或点选高频问题胶囊 (Alt+Q)")
                            .clicked()
                        {
                            clicked_ctrl = true;
                            self.question_box_open = !self.question_box_open;
                        }
                        if (self.has_active_playbook || !self.ai_stream_text.is_empty())
                            && ui
                                .button("清空")
                                .icon(IconName::RotateCcw)
                                .ghost()
                                .small()
                                .tooltip("清空当前 HUD 提示面板（对局结束时也会自动清空）")
                                .clicked()
                        {
                            clicked_ctrl = true;
                            trigger_clear_hud = true;
                        }
                        if ui
                            .button(if self.overlay_collapsed { "展开" } else { "折叠" })
                            .icon(if self.overlay_collapsed {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronUp
                            })
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("平时无疑惑时可折叠为迷你状态条")
                            .clicked()
                        {
                            clicked_ctrl = true;
                            self.overlay_collapsed = !self.overlay_collapsed;
                        }
                        if ui
                            .button("穿透")
                            .icon(IconName::Lock)
                            .outline()
                            .small()
                            .tooltip("锁定为 100% 鼠标穿透 (Alt+L)")
                            .clicked()
                        {
                            clicked_ctrl = true;
                            self.question_box_open = false;
                            self.overlay_locked = true;
                        }
                        if ui
                            .button("隐藏")
                            .icon(IconName::Close)
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip("隐藏悬浮窗 (按 Alt+H 可随时重新唤出)")
                            .clicked()
                        {
                            clicked_ctrl = true;
                            self.overlay_visible = false;
                        }
                    }
                });

                // ------------------ 顶栏次行：ui.flow() 流式自动折行盘面胶囊条 (再多胶囊也绝不挤成竖排叠字) ------------------
                ui.flow().w_fill().items_center().gap(5).children(|ui| {
                    if !self.in_game_detected && !self.has_active_playbook {
                        ui.container(Style::row().px(8).py(2).bg(Color::hex(0x192740)).rounded(99))
                            .children(|ui| {
                                ui.text(format_args!("{} · 未进局待命", self.kb.season_id))
                                    .text_size(10.8)
                                    .font_medium()
                                    .text_color(Color::hex(0xe2e8f0))
                                    .truncate();
                            });
                    } else {
                        let surv_tier = self.matchup.survival.tier;
                        let hp_fg = match surv_tier {
                            SurvivalUrgencyTier::LastStandAllIn | SurvivalUrgencyTier::Emergency => {
                                red_col
                            }
                            SurvivalUrgencyTier::Caution => amber_light,
                            SurvivalUrgencyTier::Healthy => green_light,
                        };
                        for (txt, fg, bg) in [
                            (
                                format!("{} · {}", self.kb.season_id, self.board.stage),
                                Color::hex(0xe2e8f0),
                                Color::hex(0x192740),
                            ),
                            (format!("Lv.{}", self.board.level), cyan_col, cyan_col.alpha(0.14)),
                            (format!("{}G", self.board.gold), amber_light, amber_col.alpha(0.15)),
                            (
                                format!(
                                    "{}HP(~{:.1}波)",
                                    self.board.hp, self.matchup.survival.expected_tolerance_lives
                                ),
                                hp_fg,
                                hp_fg.alpha(0.16),
                            ),
                        ] {
                            ui.container(Style::row().px(8).py(2).bg(bg).rounded(99))
                                .children(|ui| {
                                    ui.text(txt)
                                        .text_size(10.8)
                                        .font_medium()
                                        .text_color(fg)
                                        .truncate();
                                });
                        }
                        if self.board.streak_count != 0
                            || self.econ_timeline.streak_badge.contains("连")
                        {
                            let is_win_s = self.board.streak_count > 0
                                || self.econ_timeline.streak_badge.contains("连胜");
                            let s_col = if is_win_s { amber_light } else { cyan_col };
                            ui.container(
                                Style::row()
                                    .px(8)
                                    .py(2)
                                    .bg(s_col.alpha(0.16))
                                    .border(1, s_col.alpha(0.45))
                                    .rounded(99),
                            )
                            .children(|ui| {
                                ui.text(&self.econ_timeline.streak_badge)
                                    .text_size(10.8)
                                    .font_bold()
                                    .text_color(s_col)
                                    .truncate();
                            });
                        }
                    }
                    let xp_dyn_hud = EconomyEngine::resolve_xp_dynamics(&self.kb, &self.board);
                    if xp_dyn_hud.is_accelerated() {
                        ui.container(
                            Style::row()
                                .px(7)
                                .py(2)
                                .bg(purple_col.alpha(0.18))
                                .border(1, purple_col.alpha(0.45))
                                .rounded(99),
                        )
                        .children(|ui| {
                            ui.text(format_args!(
                                "⚡+{}XP/轮·{}G={}XP",
                                xp_dyn_hud.passive_xp_per_round,
                                xp_dyn_hud.buy_gold_cost,
                                xp_dyn_hud.buy_xp_gain
                            ))
                            .text_size(10.5)
                            .font_bold()
                            .text_color(purple_col)
                            .truncate();
                        });
                    }
                });

                if self.overlay_collapsed {
                    ui.text(format_args!(
                        "当前状态: {} · 按 {} 问AI / Alt+Q 打字提问 / Alt+2 巡视窗",
                        if self.has_active_playbook {
                            self.advice.primary_goal_badge.as_str()
                        } else {
                            "待进局"
                        },
                        self.cfg.ai_trigger_hotkey
                    ))
                    .w_fill()
                    .line_height(17)
                    .text_size(11.3)
                    .muted();
                    return;
                }

                // ------------------ 主体滚动自适应区：在 125%/150% 高 DPI 矮屏下自动封顶支持滚轮，常规高度自然贴合 ------------------
                let max_body_h = (monitor_max_h - 86.0).max(210.0);
                ui.scroll().w_fill().max_h(max_body_h).children(|ui| {
                    ui.column().w_fill().gap(7).children(|ui| {
                        // 动态横幅 A：5 秒自主巡视时间窗倒计时条
                        if self.scout_window_cancel.is_some() {
                            let rem_sec = (self.scout_remaining_ms as f32) / 1000.0;
                            let total_sec = (self.cfg.scout_window_seconds.max(1)) as f32;
                            let prog = (rem_sec / total_sec).clamp(0.05, 1.0);

                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(9)
                                    .gap(5)
                                    .bg(green_col.alpha(0.16))
                                    .border(1, green_col)
                                    .rounded(9),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.spinner().size(13);
                                    ui.text(format_args!(
                                        "巡视时间窗开启中 ({rem_sec:.1}s) · 已采集 {} 帧 | 局内按 1/2 查看对手",
                                        self.scout_captured_count
                                    ))
                                    .w_fill()
                                    .text_size(11.4)
                                    .font_bold()
                                    .text_color(green_light);
                                });
                                let bw = OVERLAY_WIDTH - 48.0;
                                ui.canvas(bw, 5).paint(move |p| {
                                    let (w, h) = p.size();
                                    p.rounded(Rect::new(0.0, 0.0, w, h), 2.5, Color::hex(0x0b1726));
                                    p.rounded(Rect::new(0.0, 0.0, w * prog, h), 2.5, green_light);
                                });
                            });
                        }

                        // 动态横幅 B：后台静默哨兵捕获到的战术突变提醒条 (标题与正文独立满宽，绝不与按钮互挤)
                        if let Some(alert) = &self.sentinel.active_alert {
                            let a_col = match alert.kind {
                                PivotTriggerKind::DryRollBailout
                                | PivotTriggerKind::LowHpSurvivalLine
                                | PivotTriggerKind::OpponentThreeStarDenial => red_col,
                                _ => amber_light,
                            };
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(9)
                                    .gap(4)
                                    .bg(a_col.alpha(0.15))
                                    .border(1, a_col)
                                    .rounded(9),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::Zap).size(14).text_color(a_col);
                                    ui.text("战术转折提醒")
                                        .text_size(11.2)
                                        .font_bold()
                                        .text_color(a_col);
                                    ui.spacer();
                                    if !effective_lock {
                                        if ui
                                            .button(format!("问AI ({})", self.cfg.ai_trigger_hotkey))
                                            .primary()
                                            .small()
                                            .clicked()
                                        {
                                            clicked_ctrl = true;
                                            trigger_quick_ask = true;
                                        }
                                        if ui.button("忽略").ghost().small().clicked() {
                                            clicked_ctrl = true;
                                            dismiss_alert = true;
                                        }
                                    } else {
                                        ui.badge(format_args!("按 {} 问AI", self.cfg.ai_trigger_hotkey))
                                            .warning();
                                    }
                                });
                                ui.text(&alert.title)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.8)
                                    .font_bold()
                                    .text_color(a_col);
                                ui.text(&alert.detail)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.3);
                            });
                        }

                        // 动态横幅 B2：野怪回合 0-Token 留牌/卖牌吃息精算条
                        let hold_whitelist: Vec<String> = self
                            .meta_report
                            .priority_hold_units
                            .iter()
                            .map(|u| u.name.clone())
                            .collect();
                        let denial_locks: Vec<String> = self
                            .next_opponent
                            .denial_targets
                            .iter()
                            .map(|d| d.unit_name.clone())
                            .collect();
                        if let Some(pve_plan) = EconomyEngine::evaluate_pve_interest(
                            &self.kb,
                            &self.board,
                            &hold_whitelist,
                            &denial_locks,
                        ) {
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(9)
                                    .gap(4)
                                    .bg(Color::hex(0x06281e).alpha(0.88))
                                    .border(1, green_light.alpha(0.75))
                                    .rounded(9),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.text("野怪回合利息精算")
                                        .text_size(11.2)
                                        .font_bold()
                                        .text_color(green_light);
                                    ui.spacer();
                                    ui.badge("0 Token 本地精算").success();
                                });
                                ui.text(&pve_plan.headline)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.8)
                                    .font_bold()
                                    .text_color(green_light);
                                ui.text(&pve_plan.detail_advice)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.2)
                                    .text_color(Color::hex(0xd1fae5));
                            });
                        }

                        // 计算当前商店立即可抓的目标牌（主线留牌 + 卡对手追三目标）
                        let shop_must_buys: Vec<String> = self
                            .board
                            .shop_cards
                            .iter()
                            .filter(|s| {
                                self.meta_report
                                    .priority_hold_units
                                    .iter()
                                    .any(|h| &h.name == *s)
                                    || self
                                        .next_opponent
                                        .denial_targets
                                        .iter()
                                        .any(|d| &d.unit_name == *s)
                            })
                            .cloned()
                            .collect();

                        // 动态横幅 C：Alt+Q 悬浮提问框 + 4 枚救命困惑胶囊
                        if self.question_box_open {
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(7)
                                    .bg(Color::hex(0x10203a))
                                    .border(1, cyan_col)
                                    .rounded(10),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::Sparkle).size(14).text_color(cyan_col);
                                    ui.text("输入当前困惑或点选胶囊（回车发送）：")
                                        .w_fill()
                                        .text_size(11.4)
                                        .font_bold()
                                        .text_color(cyan_col);
                                });

                                ui.flow().w_fill().gap(5).children(|ui| {
                                    for pill_q in QUICK_QUESTION_PILLS {
                                        if ui.button(pill_q).outline().small().clicked() {
                                            clicked_ctrl = true;
                                            chosen_question = Some(pill_q.to_string());
                                        }
                                    }
                                });

                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.container(Style::row().w(Sizing::FILL)).children(|ui| {
                                        let submitted = ui
                                            .text_input(&mut self.user_question_draft)
                                            .autofocus()
                                            .placeholder("如：两家同行抢主C该硬D还是转？回车发送")
                                            .submitted();
                                        if submitted && !self.user_question_draft.trim().is_empty() {
                                            chosen_question =
                                                Some(self.user_question_draft.trim().to_string());
                                        }
                                    });
                                    if ui.button("发送").primary().small().clicked()
                                        && !self.user_question_draft.trim().is_empty()
                                    {
                                        clicked_ctrl = true;
                                        chosen_question =
                                            Some(self.user_question_draft.trim().to_string());
                                    }
                                });
                            });
                        }

                        // ================== 动态置顶：✨ 海克斯强化三选一智能推荐 (仅在 2-1/3-2/4-2 检出选强化界面时弹出，选完自动隐藏) ==================
                        if self.meta_report.augment_advisor.is_active {
                            let aug_rep = &self.meta_report.augment_advisor;
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(6)
                                    .bg(Color::hex(0x16112d).alpha(0.96))
                                    .border(2, purple_col)
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::Sparkle).size(15).text_color(purple_col);
                                    ui.text(format_args!(
                                        "海克斯三选一参谋 · {}",
                                        aug_rep.stage
                                    ))
                                    .text_size(11.6)
                                    .font_bold()
                                    .text_color(purple_col);
                                    ui.badge("自动识别推荐").primary();
                                });

                                ui.text(&aug_rep.headline)
                                    .w_fill()
                                    .line_height(18)
                                    .text_size(12.2)
                                    .font_bold()
                                    .text_color(green_light);

                                for opt in &aug_rep.options {
                                    let (v_tag, v_col, v_bg) = match opt.verdict {
                                        AugmentPickVerdict::TopPick => (
                                            "★ 首选",
                                            green_light,
                                            Color::hex(0x063826).alpha(0.85),
                                        ),
                                        AugmentPickVerdict::ViableFlex => (
                                            "次选",
                                            cyan_col,
                                            Color::hex(0x0c1b30).alpha(0.85),
                                        ),
                                        AugmentPickVerdict::AvoidTrap => (
                                            "避坑",
                                            red_col,
                                            Color::hex(0x2a1019).alpha(0.85),
                                        ),
                                    };
                                    ui.container(
                                        Style::column()
                                            .w_fill()
                                            .px(8)
                                            .py(5)
                                            .gap(2)
                                            .bg(v_bg)
                                            .border(1, v_col.alpha(0.45))
                                            .rounded(8),
                                    )
                                    .children(|ui| {
                                        ui.text(format_args!(
                                            "{v_tag} 【{}】 ({} · {})",
                                            opt.name, opt.slot_label, opt.category_badge
                                        ))
                                        .w_fill()
                                        .line_height(17)
                                        .text_size(11.4)
                                        .font_bold()
                                        .text_color(v_col);
                                        ui.text(&opt.reason)
                                            .w_fill()
                                            .line_height(16)
                                            .text_size(10.8)
                                            .text_color(Color::hex(0xe2e8f0));
                                    });
                                }
                            });
                        }

                        // 尚未进入对局且未发起提问时：展示干净纯粹的实机待命舱
                        if !self.has_active_playbook
                            && !self.in_game_detected
                            && !self.meta_report.augment_advisor.is_active
                            && !self.ai_streaming
                            && self.ai_stream_text.is_empty()
                            && self.ai_error_text.is_none()
                        {
                            let is_cap_on = self.capture_running.load(Ordering::Relaxed);
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(11)
                                    .gap(6)
                                    .bg(section_bg)
                                    .border(1, Color::hex(0x1f314d))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.text(if is_cap_on {
                                    "🟢 实时捕获运行中 · 等待进入 TFT 对局画面"
                                } else {
                                    "⚪ 待命就绪 · 请在主窗口点击【开启游戏捕获】或【开启屏幕捕获】"
                                })
                                .w_fill()
                                .line_height(18)
                                .text_size(12.0)
                                .font_bold()
                                .text_color(if is_cap_on { green_light } else { cyan_col });

                                ui.text(format_args!(
                                    "• 局内 100% 自动感知来牌爆装、奇遇经验法则、海克斯推荐与锁血停手线；\n• 按 [{}] 一键呼叫 AI 流式参谋（或按 Alt+Q 打字提问/指定想玩的路线）；\n• 局内按 1 / 2 键查看对手自动记牌；对局结束自动清空本面板。",
                                    self.cfg.ai_trigger_hotkey
                                ))
                                .w_fill()
                                .line_height(17)
                                .text_size(11.2)
                                .text_color(Color::hex(0xcbd5e1));
                            });
                            return;
                        }

                        // ================== 按需展示：实时 AI 流式问答直答舱 ==================
                        if self.ai_streaming
                            || !self.ai_stream_text.is_empty()
                            || self.ai_error_text.is_some()
                        {
                            let stream_border = if self.ai_error_text.is_some() {
                                amber_col
                            } else if self.ai_streaming {
                                cyan_col
                            } else {
                                Color::hex(0x38bdf8).alpha(0.55)
                            };
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(5)
                                    .bg(Color::hex(0x0b192e).alpha(0.95))
                                    .border(1, stream_border)
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    if self.ai_streaming {
                                        ui.spinner().size(13);
                                    } else {
                                        ui.icon(IconName::Sparkle).size(14).text_color(cyan_col);
                                    }
                                    ui.text(if self.ai_header_label.is_empty() {
                                        "实时 AI 战术参谋"
                                    } else {
                                        self.ai_header_label.as_str()
                                    })
                                    .w_fill()
                                    .truncate()
                                    .text_size(11.6)
                                    .font_bold()
                                    .text_color(cyan_col);
                                    if self.ai_streaming {
                                        ui.badge("流式生成中").primary();
                                    }
                                });

                                if !self.ai_stream_text.is_empty() {
                                    ui.text(&self.ai_stream_text)
                                        .w_fill()
                                        .line_height(18)
                                        .text_size(12.0)
                                        .text_color(Color::hex(0xf8fafc));
                                } else if self.ai_streaming {
                                    ui.text("正在结合当前盘面与对手卡池连接大模型流式推演...")
                                        .w_fill()
                                        .line_height(17)
                                        .text_size(11.4)
                                        .text_color(muted_col);
                                }

                                if let Some(err_msg) = &self.ai_error_text {
                                    ui.text(format_args!("⚠️ 接口提示：{err_msg}"))
                                        .w_fill()
                                        .line_height(17)
                                        .text_size(11.2)
                                        .text_color(amber_light);
                                }
                            });
                        }

                        // ================== 卡片 1：🧭 玩什么阵容 & 本轮拿牌合装 ==================
                        {
                            let cd = &self.meta_report.comp_direction;
                            let phase_col = match cd.phase {
                                CompCommitmentPhase::LockedMainline => green_light,
                                CompCommitmentPhase::GoldenDecisionWindow => amber_light,
                                CompCommitmentPhase::EarlyFlexScouting => cyan_col,
                            };
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(5)
                                    .bg(Color::hex(0x0c192d).alpha(0.95))
                                    .border(1, phase_col.alpha(0.5))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::Compass).size(14).text_color(phase_col);
                                    ui.text("1. 玩什么阵容 & 拿牌合装")
                                        .text_size(11.6)
                                        .font_bold()
                                        .text_color(phase_col);
                                    ui.container(
                                        Style::row()
                                            .px(7)
                                            .py(1)
                                            .bg(phase_col.alpha(0.16))
                                            .border(1, phase_col.alpha(0.45))
                                            .rounded(99),
                                    )
                                    .children(|ui| {
                                        ui.text(&cd.phase_badge)
                                            .text_size(10.3)
                                            .font_bold()
                                            .text_color(phase_col)
                                            .truncate();
                                    });
                                    ui.spacer();
                                    if !effective_lock {
                                        if self.board.base_intent.is_active() {
                                            if ui
                                                .button("解锁摇摆")
                                                .ghost()
                                                .small()
                                                .tooltip("解除当前锁定的路线，恢复按来牌与爆装动态重排")
                                                .clicked()
                                            {
                                                clicked_ctrl = true;
                                                trigger_clear_intent = true;
                                            }
                                        } else if !self.meta_report.top_recommendations.is_empty()
                                            && ui
                                                .button("拍板锁阵")
                                                .outline()
                                                .small()
                                                .tooltip("提前拍板锁死当前 Top1 推荐阵容")
                                                .clicked()
                                        {
                                            clicked_ctrl = true;
                                            trigger_lock_top1 = true;
                                        }
                                    }
                                });

                                ui.text(&cd.headline)
                                    .w_fill()
                                    .line_height(18)
                                    .text_size(12.1)
                                    .font_bold()
                                    .text_color(Color::hex(0xf0f9ff));

                                if let Some(top1) = self.meta_report.top_recommendations.first()
                                    && !top1.why_this_deck.is_empty()
                                {
                                    ui.text(format_args!("依据：{}", top1.why_this_deck))
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(10.9)
                                        .text_color(Color::hex(0xcbd5e1));
                                }

                                // 商店有目标牌时绿框高亮秒抓提示
                                if !shop_must_buys.is_empty() {
                                    ui.container(
                                        Style::row()
                                            .w_fill()
                                            .px(8)
                                            .py(5)
                                            .gap(6)
                                            .items_center()
                                            .bg(Color::hex(0x063826).alpha(0.95))
                                            .border(1, green_light)
                                            .rounded(8),
                                    )
                                    .children(|ui| {
                                        ui.icon(IconName::ShoppingBag)
                                            .size(14)
                                            .text_color(green_light);
                                        ui.text(format_args!(
                                            "当前商店立即拿：【{}】",
                                            shop_must_buys.join(" / ")
                                        ))
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(11.6)
                                        .font_bold()
                                        .text_color(Color::hex(0xecfdf5));
                                    });
                                } else if !cd.turn_shop_verdict.is_empty() {
                                    ui.text(&cd.turn_shop_verdict)
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(10.9)
                                        .text_color(Color::hex(0xbae6fd));
                                }

                                // 紧凑核心留牌头像与推荐装备速览（刷店对照）
                                if !self.meta_report.priority_hold_units.is_empty() {
                                    ui.flow().w_fill().gap(5).children(|ui| {
                                        for hu in self.meta_report.priority_hold_units.iter().take(6) {
                                            let is_salvage = hu.role_tag.contains("平替");
                                            let b_col = if is_salvage {
                                                amber_col.alpha(0.7)
                                            } else {
                                                cost_border_color(hu.cost).alpha(0.55)
                                            };
                                            ui.container(
                                                Style::row()
                                                    .px(5)
                                                    .py(3)
                                                    .gap(4)
                                                    .items_center()
                                                    .bg(Color::hex(0x09101d))
                                                    .border(1, b_col)
                                                    .rounded(7),
                                            )
                                            .children(|ui| {
                                                draw_champ_avatar(
                                                    ui,
                                                    &self.champ_bitmaps,
                                                    &self.kb,
                                                    &hu.name,
                                                    20,
                                                );
                                                ui.text(&hu.name)
                                                    .text_size(10.7)
                                                    .font_medium()
                                                    .text_color(if is_salvage {
                                                        amber_light
                                                    } else {
                                                        Color::hex(0xf1f5f9)
                                                    })
                                                    .truncate();
                                                for it in hu.recommended_items.iter().take(2) {
                                                    if let Some(ibmp) = self.item_bitmaps.get(it) {
                                                        ui.image(ibmp).size(13, 13).alt(it).tooltip(it);
                                                    }
                                                }
                                            });
                                        }
                                    });
                                }

                                // 散件席与立即合装 / 锻造器选装指令
                                if let Some(anvil_msg) = &cd.anvil_pick_advice {
                                    ui.text(anvil_msg)
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(11.1)
                                        .font_bold()
                                        .text_color(amber_light);
                                } else if let Some(craft_msg) = &cd.immediate_craft_instruction {
                                    ui.text(craft_msg)
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(11.0)
                                        .font_medium()
                                        .text_color(green_light);
                                } else if !self.board.item_bench.is_empty() {
                                    ui.flow().w_fill().items_center().gap(4).children(|ui| {
                                        ui.text("🎒 散件席：")
                                            .text_size(10.6)
                                            .text_color(muted_col);
                                        for it in self.board.item_bench.iter().take(10) {
                                            if let Some(ibmp) = self.item_bitmaps.get(it) {
                                                ui.image(ibmp).size(14, 14).alt(it).tooltip(it);
                                            } else {
                                                ui.text(it).text_size(10.4).text_color(amber_light);
                                            }
                                        }
                                    });
                                }
                            });
                        }

                        // ================== 卡片 2：📈 几级开搜 & 升级时刻表 (场面胜负 × 经济 × 奇遇全自动推演) ==================
                        {
                            let et = &self.econ_timeline;
                            let alp = &et.auto_level_plan;
                            let f_col = match alp.current_turn.kind {
                                CurrentTurnXpActionKind::EmergencySurvivalRoll => red_col,
                                CurrentTurnXpActionKind::LevelUpNow => green_light,
                                CurrentTurnXpActionKind::PreLevelPump => cyan_col,
                                CurrentTurnXpActionKind::HoldForAutoLevel => amber_light,
                                CurrentTurnXpActionKind::HoldForInterestOrReroll => {
                                    Color::hex(0xfde68a)
                                }
                            };
                            let outcome_col = if et.board_win_prob_pct >= 62.0 {
                                green_light
                            } else if et.board_win_prob_pct <= 38.0 {
                                cyan_col
                            } else {
                                amber_light
                            };

                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(5)
                                    .bg(section_bg)
                                    .border(1, Color::hex(0x213654))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::ArrowUpRight).size(14).text_color(cyan_col);
                                    ui.text("2. 几级开搜 & 升级时刻表")
                                        .text_size(11.6)
                                        .font_bold()
                                        .text_color(cyan_col);
                                    ui.container(
                                        Style::row()
                                            .px(7)
                                            .py(1)
                                            .bg(outcome_col.alpha(0.15))
                                            .border(1, outcome_col.alpha(0.42))
                                            .rounded(99),
                                    )
                                    .children(|ui| {
                                        ui.text(&et.board_outcome_forecast)
                                            .text_size(10.2)
                                            .font_bold()
                                            .text_color(outcome_col)
                                            .truncate();
                                    });
                                });

                                // 核心第 1 行：几级开始搜牌 & 预计哪个阶段升上去剩多少钱
                                ui.text(&alp.roll_start_headline)
                                    .w_fill()
                                    .line_height(18)
                                    .text_size(12.0)
                                    .font_bold()
                                    .text_color(Color::hex(0xf8fafc));

                                // 核心第 2 行：本回合 F 键与存钱吃息精确指令
                                ui.text(&alp.current_turn.headline)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.3)
                                    .font_bold()
                                    .text_color(f_col);

                                // 核心第 3 行：三级升级时间链
                                if !alp.milestones.is_empty() {
                                    ui.text(format_args!("🗺️ 路线：{}", alp.hud_level_plan_line))
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(10.9)
                                        .font_medium()
                                        .text_color(green_light);
                                }

                                // 自动感知到的特殊经验奇遇/海克斯/打钱因子或连胜败临界提示
                                if !et.factors.active_tags.is_empty() {
                                    ui.text(format_args!(
                                        "自动生效：{}",
                                        et.factors.active_tags.join(" · ")
                                    ))
                                    .w_fill()
                                    .line_height(16)
                                    .text_size(10.5)
                                    .text_color(purple_col);
                                }
                                if let Some(sp) = &alp.special_trait_unlock_plan {
                                    ui.text(format_args!(
                                        "{} · 顺手留: [{}]",
                                        sp.mode_title,
                                        if sp.pre_hold_detail_badges.is_empty() {
                                            "拼图已齐".to_string()
                                        } else {
                                            sp.pre_hold_detail_badges.join(" / ")
                                        }
                                    ))
                                    .w_fill()
                                    .line_height(16)
                                    .text_size(10.7)
                                    .font_bold()
                                    .text_color(purple_col);
                                } else if let Some(s_alert) = &et.streak_tactical_alert {
                                    ui.text(s_alert)
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(10.7)
                                        .text_color(amber_light);
                                }
                            });
                        }

                        // ================== 卡片 3：🛡️ 锁血质量标尺 (继续搜牌 vs 立即停手存钱上人口) ==================
                        {
                            let qg = &self.meta_report.quality_gate;
                            let (qg_col, qg_icon) = match qg.state {
                                QualityGateState::StopRollingGoNextLevel => {
                                    (green_light, IconName::Check)
                                }
                                QualityGateState::KeepRollingNow => (red_col, IconName::Zap),
                                QualityGateState::SlowRollOnInterest => {
                                    (amber_light, IconName::Refresh)
                                }
                                QualityGateState::HoldPaceUntilRollLevel => {
                                    (cyan_col, IconName::Clock)
                                }
                            };

                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(5)
                                    .bg(section_bg)
                                    .bg_gradient(Gradient::linear(
                                        90.0,
                                        qg_col.alpha(0.14),
                                        section_bg,
                                    ))
                                    .border(1, qg_col.alpha(0.52))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(qg_icon).size(14).text_color(qg_col);
                                    ui.text("3. 锁血质量标尺")
                                        .text_size(11.6)
                                        .font_bold()
                                        .text_color(qg_col);
                                    if !qg.status_badge.is_empty() {
                                        ui.container(
                                            Style::row()
                                                .px(8)
                                                .py(1)
                                                .bg(qg_col.alpha(0.18))
                                                .border(1, qg_col.alpha(0.5))
                                                .rounded(99),
                                        )
                                        .children(|ui| {
                                            ui.text(&qg.status_badge)
                                                .text_size(10.5)
                                                .font_bold()
                                                .text_color(qg_col)
                                                .truncate();
                                        });
                                    }
                                });

                                ui.text(&qg.headline)
                                    .w_fill()
                                    .line_height(18)
                                    .text_size(11.8)
                                    .font_bold()
                                    .text_color(Color::hex(0xf8fafc));

                                // 可视化锁血质量清单胶囊条 ([✓] / [✗])
                                if !qg.checklist.is_empty() {
                                    ui.flow().w_fill().gap(5).children(|ui| {
                                        for item in &qg.checklist {
                                            let c_col = if item.met { green_light } else { red_col };
                                            let mark = if item.met { "✓" } else { "✗" };
                                            ui.container(
                                                Style::row()
                                                    .px(7)
                                                    .py(2)
                                                    .bg(c_col.alpha(0.14))
                                                    .border(1, c_col.alpha(0.45))
                                                    .rounded(6),
                                            )
                                            .children(|ui| {
                                                ui.text(format_args!("{mark} {}", item.label))
                                                    .text_size(10.4)
                                                    .font_bold()
                                                    .text_color(c_col)
                                                    .truncate();
                                            });
                                        }
                                    });
                                }

                                ui.text(&qg.action_verdict)
                                    .w_fill()
                                    .line_height(17)
                                    .text_size(11.2)
                                    .text_color(Color::hex(0xe2e8f0));

                                // 若触发了 D 不到牌非酋霉运止损或后期追三星高费可行提示，附在标尺底部
                                if self.meta_report.bailout_plan.is_urgent {
                                    ui.text(format_args!(
                                        "🔄 止损变阵：{}",
                                        self.meta_report.bailout_plan.advice
                                    ))
                                    .w_fill()
                                    .line_height(16)
                                    .text_size(10.9)
                                    .font_medium()
                                    .text_color(amber_light);
                                } else if !self.advice.three_star_badge.is_empty() {
                                    ui.text(format_args!("⭐ {}", self.advice.three_star_badge))
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(10.8)
                                        .text_color(amber_light);
                                }
                            });
                        }

                        // ================== 卡片 4：🎯 紧凑态势底栏 (血量容错 · 下轮对手预测 · 防切/卡牌) ==================
                        {
                            let surv = &self.econ_timeline.survival;
                            let surv_col = match surv.tier {
                                SurvivalUrgencyTier::LastStandAllIn
                                | SurvivalUrgencyTier::Emergency => red_col,
                                SurvivalUrgencyTier::Caution => amber_light,
                                SurvivalUrgencyTier::Healthy => green_light,
                            };

                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(9)
                                    .gap(4)
                                    .bg(section_bg)
                                    .border(1, Color::hex(0x1f314d))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                                    ui.icon(IconName::Locate).size(14).text_color(cyan_col);
                                    ui.text("4. 容错 & 下轮对手态势")
                                        .text_size(11.4)
                                        .font_bold();
                                    ui.spacer();
                                    ui.text(&surv.badge_short)
                                        .text_size(10.8)
                                        .font_bold()
                                        .text_color(surv_col)
                                        .truncate();
                                });

                                ui.text(&self.next_opponent.hud_headline)
                                    .w_fill()
                                    .line_height(16)
                                    .text_size(11.1)
                                    .text_color(cyan_col);

                                if !self.next_opponent.candidates.is_empty() {
                                    ui.flow().w_fill().gap(5).children(|ui| {
                                        for cand in self.next_opponent.candidates.iter().take(3) {
                                            let b_str = if cand.behavior_tags.is_empty() {
                                                cand.threat_tag.clone()
                                            } else {
                                                cand.behavior_tags.join("/")
                                            };
                                            ui.container(
                                                Style::row()
                                                    .px(7)
                                                    .py(2)
                                                    .gap(4)
                                                    .items_center()
                                                    .bg(Color::hex(0x121e33))
                                                    .border(
                                                        1,
                                                        if cand.has_diver {
                                                            amber_col.alpha(0.7)
                                                        } else {
                                                            Color::hex(0x263a5c)
                                                        },
                                                    )
                                                    .rounded(6),
                                            )
                                            .children(|ui| {
                                                ui.text(format_args!("{}({}HP)", cand.name, cand.hp))
                                                    .text_size(10.6)
                                                    .font_medium()
                                                    .truncate();
                                                if !b_str.is_empty() {
                                                    ui.text(format_args!("· {b_str}"))
                                                        .text_size(10.2)
                                                        .text_color(amber_light)
                                                        .truncate();
                                                }
                                            });
                                        }
                                    });
                                }

                                if !self.next_opponent.behavior_counter_headline.is_empty() {
                                    ui.text(&self.next_opponent.behavior_counter_headline)
                                        .w_fill()
                                        .line_height(16)
                                        .text_size(11.0)
                                        .text_color(green_light);
                                }
                            });
                        }

                        ui.text(format_args!(
                            "全自动监控(0 Token) · 按 {} 一键问AI · Alt+Q 提问 · 1/2 看对手记牌 · 局末自动清屏",
                            self.cfg.ai_trigger_hotkey
                        ))
                        .w_fill()
                        .line_height(16)
                        .text_size(10.3)
                        .text_color(Color::hex(0x64748b));
                    });
                });
            });

        if !effective_lock && card_resp.pressed() && !clicked_ctrl && !self.question_box_open {
            ui.drag_window();
        }
        if trigger_clear_hud {
            self.handle_new_match_reset();
        }
        if trigger_clear_intent {
            self.board.base_intent.clear();
            self.recompute_local(None);
            self.status_banner = "已解除固定路线锁定，恢复随海克斯、来牌与野怪爆装自由动态定阵。".into();
        }
        if trigger_lock_top1 {
            self.lock_recommended_deck(0);
        }
        if dismiss_alert {
            self.sentinel.active_alert = None;
        }
        if trigger_quick_ask {
            self.trigger_key_ai_quick();
        }
        if let Some(q) = chosen_question {
            self.submit_question_and_restore_lock(q);
        }
        if !self.overlay_visible {
            ui.hide_window();
        }

        let desired_h = (card_resp.rect().h + 8.0).ceil().clamp(64.0, monitor_max_h);
        let (_, cur_h) = ui.window_size();
        if (cur_h - desired_h).abs() > 2.5 {
            ui.set_window_size(OVERLAY_WIDTH, desired_h);
        }
    }

    // ======================= Window 1: 海克斯深空无框一体式 6-Tab 主控客户端 =======================
    fn render_main(&mut self, ui: &mut Ui<'_>) {
        let is_max = ui.window_maximized();
        let outer_style = if is_max {
            Style::column().fill().bg(Color::hex(0x060a12))
        } else {
            Style::column()
                .fill()
                .bg(Color::hex(0x060a12))
                .border(1, Color::hex(0x243b5e))
        };

        ui.container(outer_style).children(|ui| {
            // ------------------ 第一层：纯粹系统级无框标题拖拽栏 (42px 固定高 · 右上角窗口三键永不溢出 · 原生 Win11 贴靠) ------------------
            ui.container(
                Style::row()
                    .w_fill()
                    .min_h(42)
                    .pl(14)
                    .pr(6)
                    .py(5)
                    .gap(10)
                    .items_center()
                    .bg(Color::hex(0x0b1424))
                    .bg_gradient(Gradient::linear(
                        90.0,
                        Color::hex(0x0f1f3a),
                        Color::hex(0x09111f),
                    )),
            )
            .drag_window()
            .children(|ui| {
                if let Some(icon) = &self.app_icon {
                    ui.image(icon)
                        .size(26, 26)
                        .alt("TFT Harness²")
                        .tooltip("TFT Harness² · 按住空白处拖动窗口，双击最大化/还原");
                } else {
                    ui.icon(IconName::Zap)
                        .size(18)
                        .text_color(Color::hex(0x38bdf8));
                }

                ui.text("TFT Harness² — 云顶之弈实时动态决策参谋")
                    .text_size(13.5)
                    .font_bold()
                    .truncate();

                ui.badge(format_args!(
                    "{} · 补丁 {}",
                    self.kb.season_id, self.kb.version
                ))
                .primary();

                // 宽敞纯粹的窗口拖拽与双击最大化留白区
                ui.spacer();

                // 右上角钉死不动的现代窗口控制三键 (充足点击热区 + Win11 maximize_button 贴靠支持 + 一键双窗全退)
                ui.row().items_center().gap(4).children(|ui| {
                    if ui
                        .button("最小化")
                        .icon(IconName::Minus)
                        .icon_only()
                        .ghost()
                        .small()
                        .w(36)
                        .tooltip("最小化窗口")
                        .clicked()
                    {
                        ui.minimize_window();
                    }

                    if ui
                        .button(if is_max { "向下还原" } else { "最大化" })
                        .icon(if is_max {
                            IconName::WindowRestore
                        } else {
                            IconName::WindowMaximize
                        })
                        .icon_only()
                        .ghost()
                        .small()
                        .w(36)
                        .maximize_button()
                        .tooltip(if is_max { "向下还原" } else { "最大化窗口 (悬停支持 Windows 分屏贴靠)" })
                        .clicked()
                    {
                        ui.set_window_maximized(!is_max);
                    }

                    if ui
                        .button("关闭")
                        .icon(IconName::Close)
                        .icon_only()
                        .danger()
                        .small()
                        .w(40)
                        .tooltip("关闭并退出 TFT Harness²")
                        .clicked()
                    {
                        self.quit_requested = true;
                        self.stop_capture();
                        ui.close_window();
                    }
                });
            });

            ui.container(Style::row().w_fill().h(1).bg(Color::hex(0x1f3352)))
                .children(|_| {});

            // ------------------ 主体内容工作区 ------------------
            ui.container(Style::column().fill().px(16).pt(10).pb(14).gap(12))
                .children(|ui| {
                    // 第二层：流式自适应快捷捕获工具栏 & 状态反馈舱 (任意分辨率/高 DPI 自动平滑折行，绝不挤偏布局)
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(14)
                            .py(10)
                            .gap(8)
                            .bg(Color::hex(0x0d1628))
                            .border(1, Color::hex(0x1f3352))
                            .rounded(14),
                    )
                    .children(|ui| {
                        ui.flow().w_fill().items_center().gap(8).children(|ui| {
                            ui.badge(format_args!(
                                "{} · 弈子 {} / 羁绊 {} / 融合阵容 {}",
                                self.kb.season_rules.season_name,
                                self.kb.champions.len(),
                                self.kb.traits.len(),
                                self.kb.opgg_decks.len()
                            ));

                            if (self.kb.champions.is_empty() || self.needs_season_chess_sync)
                                && self.active_tab != 4
                                && ui
                                    .button("前往同步版本棋子")
                                    .icon(IconName::Sync)
                                    .outline()
                                    .small()
                                    .clicked()
                            {
                                self.active_tab = 4;
                            }

                            let cap_on = self.capture_running.load(Ordering::Relaxed);
                            let is_win_mode = self.cfg.capture.source_type != "screen";
                            if cap_on {
                                if ui
                                    .button(if is_win_mode {
                                        "🟢 游戏捕获中 (点击停止)"
                                    } else {
                                        "🟢 屏幕捕获中 (点击停止)"
                                    })
                                    .icon(IconName::Monitor)
                                    .primary()
                                    .small()
                                    .clicked()
                                {
                                    self.stop_capture();
                                }
                            } else {
                                if ui
                                    .button("🎮 开启游戏捕获 (TFT)")
                                    .icon(IconName::Monitor)
                                    .primary()
                                    .small()
                                    .tooltip("使用 Windows D3D11 WGC 硬件捕获国服 TFT 窗口内容，后台每回合自动推演")
                                    .clicked()
                                {
                                    self.start_capture_mode("window");
                                }
                                if ui
                                    .button("🖥️ 开启屏幕捕获")
                                    .icon(IconName::Monitor)
                                    .outline()
                                    .small()
                                    .tooltip("直接捕获指定显示器的全屏画面")
                                    .clicked()
                                {
                                    self.start_capture_mode("screen");
                                }
                            }

                            if ui
                                .button(format!("AI问策 ({})", self.cfg.ai_trigger_hotkey))
                                .icon(IconName::Sparkle)
                                .outline()
                                .small()
                                .tooltip("仅在按下触发快捷键或点击此按钮时才调用远端大模型 API")
                                .clicked()
                            {
                                self.trigger_key_ai_quick();
                            }

                            let scout_running = self.scout_window_cancel.is_some();
                            if ui
                                .button(if scout_running {
                                    "结束巡视窗 (Alt+2)"
                                } else {
                                    "5s巡视窗 (Alt+2)"
                                })
                                .icon(IconName::Eye)
                                .outline()
                                .small()
                                .clicked()
                            {
                                self.toggle_scout_time_window();
                            }

                            if ui
                                .button(if self.overlay_locked {
                                    "解锁悬浮窗 (Alt+L)"
                                } else {
                                    "锁定穿透 (Alt+L)"
                                })
                                .icon(if self.overlay_locked {
                                    IconName::Unlock
                                } else {
                                    IconName::Lock
                                })
                                .outline()
                                .small()
                                .clicked()
                            {
                                self.overlay_locked = !self.overlay_locked;
                            }
                        });

                        // 状态反馈条
                        ui.container(
                            Style::row()
                                .w_fill()
                                .px(10)
                                .py(5)
                                .gap(8)
                                .items_center()
                                .bg(Color::hex(0x080e1a))
                                .border(1, Color::hex(0x1a2942))
                                .rounded(8),
                        )
                        .children(|ui| {
                            if self.busy || self.ai_streaming || self.scout_window_cancel.is_some() {
                                ui.spinner().size(14);
                            } else {
                                ui.icon(IconName::Info)
                                    .size(14)
                                    .text_color(Color::hex(0x38bdf8));
                            }
                            ui.text(&self.status_banner).w_fill().text_sm();
                        });
                    });

                    // 满宽 6-Tab 紧凑导航栏（适配 960px 窄窗与 125%/150% Windows DPI 缩放不挤字）
                    ui.segmented(&mut self.active_tab).w_fill().children(|g| {
                        g.item(0, "1. 实时监控").icon(IconName::Keyboard);
                        g.item(1, "2. 实时经济").icon(IconName::Layers);
                        g.item(2, "3. 双擎阵容").icon(IconName::Sparkle);
                        g.item(3, "4. 棋子对比").icon(IconName::Compare);
                        g.item(4, "5. 版本同步").icon(IconName::Sync);
                        g.item(5, "6. 设置与代理").icon(IconName::Settings);
                    });

                    ui.scroll().fill().children(|ui| match self.active_tab {
                        0 => self.render_tab_guide_and_opponents(ui),
                        1 => self.render_tab_realtime_economy(ui),
                        2 => self.render_tab_opgg_gallery(ui),
                        3 => self.render_tab_unit_compare(ui),
                        4 => self.render_tab_sync_center(ui),
                        _ => self.render_tab_settings_cockpit(ui),
                    });
                });
        });
    }


    // ----------------------- Tab 1: 实时捕获/AI问答总控台 + 来牌爆装实时定阵罗盘 + 键帽说明 + 对手行为自动侧写 -----------------------
    fn render_tab_guide_and_opponents(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(16).pb(24).children(|ui| {
            // 模块零：显式双模捕获开关 & 实时抓屏缩略图自检 & AI 直通流式问答总控台
            self.render_realtime_capture_and_ai_dock(ui);

            // 模块零点五：🧭 这把玩什么 · 每回合来牌 & 野怪爆卡/爆装实时定阵推荐看板 (含 3-2 自动硬锁与散件微调胶囊)
            self.render_live_comp_direction_panel(ui);

            // 模块一：2×3 立体键帽速查网格
            ui.column().w_fill().gap(10).children(|ui| {
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Keyboard)
                        .size(18)
                        .text_color(Color::hex(0x38bdf8));
                    ui.heading("0-Token 后台实时盘面监控 & 快捷键按需触发 AI 参谋");
                    ui.badge("实时监控常驻 0 Token · 仅按键时调用 AI · 局内按 1 / 2 看对手自动记牌")
                        .success();
                });

                let cur_ai_hk = self.cfg.ai_trigger_hotkey.clone();
                let mut picked_hk: Option<&'static str> = None;
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("⚡ 一键触发 AI 参谋快捷键 (点击即刻热切换):")
                        .text_size(12.5)
                        .font_medium();
                    for preset in AI_HOTKEY_PRESETS {
                        let is_cur = cur_ai_hk.eq_ignore_ascii_case(preset);
                        let btn = if is_cur {
                            ui.button(format!("✓ {preset}")).primary().small()
                        } else {
                            ui.button(preset).outline().small()
                        };
                        if btn.clicked() {
                            picked_hk = Some(preset);
                        }
                    }
                });
                if let Some(p) = picked_hk {
                    self.set_ai_trigger_hotkey(p);
                }

                let cur_ai_hk_badge = self.cfg.ai_trigger_hotkey.clone();
                let hotkey_rows: [[(IconName, Color, &str, &str, &str); 2]; 3] = [
                    [
                        (
                            IconName::Sparkle,
                            Color::hex(0x38bdf8),
                            cur_ai_hk_badge.as_str(),
                            "一键按键触发 AI 流式战术参谋",
                            "平时后台每 1.5s 实时监控盘面（0 Token 消耗）；仅当你按下此触发键时，才携带实时盘面、全厅对手记牌与当前转折警报瞬间调用 AI 流式秒回！",
                        ),
                        (
                            IconName::MessageCircle,
                            Color::hex(0xfbbf24),
                            "Alt+Q",
                            "唤出悬浮提问框打字问 AI (秒级流式回复)",
                            "自动聚焦右上角悬浮提问框：输入任何具体纠结回车发送（或点选止损胶囊），0.8 秒内首字逐字流式返回 HUD 问答舱。",
                        ),
                    ],
                    [
                        (
                            IconName::Eye,
                            Color::hex(0x4ade80),
                            "Alt+2",
                            "巡视对手连拍窗 (配合游戏内 1 / 2 键上下查看对手)",
                            "国服局内按键盘 1（往下）和 2（往上）查看其他玩家棋盘：平时开启捕获切过去看即自动顺手记牌；按 Alt+2 开启 5 秒高频连拍窗可快速连按 1/2 扫完满场 7 家（0 Token）！",
                        ),
                        (
                            IconName::Lock,
                            Color::hex(0xc084fc),
                            "Alt+L",
                            "悬浮窗【鼠标穿透锁定 / 解锁自由拖动】",
                            "解锁时可自由拖动位置或直接在 HUD 提问；按 Alt+L 锁定后开启 100% 鼠标穿透，绝不挡游戏窗口内点击。",
                        ),
                    ],
                    [
                        (
                            IconName::FloatingWindow,
                            Color::hex(0x94a3b8),
                            "Alt+H",
                            "随时显示 / 隐藏右上角 HUD 悬浮窗",
                            "一键显隐右上角实时战术 HUD 悬浮窗（另有 Alt+3 可专项呼叫 AI 评估追三星五费/七费路线）。",
                        ),
                        (
                            IconName::RotateCcw,
                            Color::hex(0xf87171),
                            "Alt+0",
                            "手动清空重置 HUD (对局结束时会自动清空)",
                            "当 TFT 游戏窗口关闭或出现结算界面时系统会自动清空 HUD；若中途想手动清屏重置也可按 Alt+0。",
                        ),
                    ],
                ];

                for pair in hotkey_rows {
                    ui.row().w_fill().gap(12).items_stretch().children(|ui| {
                        for (icon, accent, key_combo, title, desc) in pair {
                            ui.container(
                                Style::column()
                                    .w(Sizing::FILL)
                                    .p(14)
                                    .gap(8)
                                    .bg(Color::hex(0x0d1524))
                                    .border(1, Color::hex(0x1e2f4a))
                                    .rounded(12),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(10).children(|ui| {
                                    ui.container(
                                        Style::row()
                                            .w(30)
                                            .h(30)
                                            .center()
                                            .bg(accent.alpha(0.15))
                                            .border(1, accent.alpha(0.4))
                                            .rounded(8),
                                    )
                                    .children(|ui| {
                                        ui.icon(icon).size(16).text_color(accent);
                                    });
                                    ui.text(title).font_bold();
                                    ui.spacer();
                                    if let Some((m, k)) = key_combo.split_once('+') {
                                        ui.row().items_center().gap(4).children(|ui| {
                                            ui.kbd(m);
                                            ui.text("+").text_sm().muted();
                                            ui.kbd(k);
                                        });
                                    } else {
                                        ui.kbd(key_combo);
                                    }
                                });
                                ui.text(desc).w_fill().text_sm().muted();
                            });
                        }
                    });
                }
            });

            // 模块一点五：当前版本经验法则叠加器 & 每局随机名单羁绊（如【合奏】）无公式现场拼阵控制台
            self.render_dynamic_season_mechanics_card(ui);

            // 模块二：本局自动记录的对手阵容 & 行为习惯侧写看板（不开主动巡视也会在 PVP 战斗中自动积累！）
            ui.container(
                Style::column()
                    .w_fill()
                    .p(16)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Users)
                        .size(18)
                        .text_color(Color::hex(0x4ade80));
                    ui.heading("本局全厅对手阵容 & 行为习惯自动侧写档案");
                    ui.badge("PVP 交战自动被动记录 + Alt+2 巡视增强");
                    ui.spacer();
                    if ui
                        .button("抓取对局画面生成剧本")
                        .icon(IconName::Refresh)
                        .outline()
                        .small()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_ask_ai(true, None);
                    }
                });

                if self.tracker.opponents.is_empty() {
                    ui.text("等待进入对局：每回合 PVP 战斗开始后，后台静默观察哨会自动记录交手对手的阵容、固定/换边站位习惯与高费囤牌意图。")
                        .text_sm()
                        .muted();
                } else {
                    ui.column().w_fill().gap(6).children(|ui| {
                        for opp in &self.tracker.opponents {
                            let is_elim = opp.hp <= 0;
                            let row_bg = if is_elim {
                                Color::hex(0x090e18).alpha(0.6)
                            } else {
                                Color::hex(0x111c30)
                            };
                            ui.container(
                                Style::row()
                                    .w_fill()
                                    .px(12)
                                    .py(8)
                                    .gap(10)
                                    .items_center()
                                    .bg(row_bg)
                                    .border(1, Color::hex(0x1e2f4a))
                                    .rounded(8),
                            )
                            .children(|ui| {
                                ui.text(format_args!(
                                    "{} ({})",
                                    opp.name,
                                    if is_elim {
                                        "已淘汰·卡牌已回流".to_string()
                                    } else {
                                        format!("{}HP", opp.hp)
                                    }
                                ))
                                .font_bold()
                                .text_color(if is_elim {
                                    Color::hex(0x64748b)
                                } else {
                                    Color::hex(0xf8fafc)
                                });

                                if !opp.threat_tag.is_empty() {
                                    ui.badge(&opp.threat_tag);
                                }
                                for btag in &opp.behavior_tags {
                                    if btag.contains("高危") {
                                        ui.badge(btag).danger();
                                    } else if btag.contains("死蹲") || btag.contains("抢池") {
                                        ui.badge(btag).warning();
                                    } else {
                                        ui.badge(btag).primary();
                                    }
                                }

                                ui.spacer();

                                if !opp.counter_strategy.is_empty() && !is_elim {
                                    ui.text(&opp.counter_strategy)
                                        .text_size(12.0)
                                        .text_color(Color::hex(0x4ade80));
                                }
                            });
                        }
                    });
                }
            });
        });
    }

    /// 主面板「🧭 这把玩什么 · 实时来牌 & 野怪爆卡/爆装定阵推荐看板」（含 Top 3 动态评分对比、3-2 收敛状态机与散件微调胶囊）
    fn render_live_comp_direction_panel(&mut self, ui: &mut Ui<'_>) {
        let mut lock_idx: Option<usize> = None;
        let mut unlock_intent = false;
        let mut add_comp: Option<String> = None;
        let mut remove_bench_idx: Option<usize> = None;
        let mut clear_bench = false;

        let cd = self.meta_report.comp_direction.clone();
        let top_recs = self.meta_report.top_recommendations.clone();
        let has_lock = self.board.base_intent.is_active();
        let locked_id = self.board.base_intent.committed_deck_id.clone();

        let phase_col = match cd.phase {
            CompCommitmentPhase::LockedMainline => Color::hex(0x4ade80),
            CompCommitmentPhase::GoldenDecisionWindow => Color::hex(0xfbbf24),
            CompCommitmentPhase::EarlyFlexScouting => Color::hex(0x38bdf8),
        };

        ui.container(
            Style::column()
                .w_fill()
                .p(16)
                .gap(12)
                .bg(Color::hex(0x0d1524))
                .border(1, phase_col.alpha(0.55))
                .rounded(18),
        )
        .children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Compass).size(19).text_color(phase_col);
                ui.heading("这把玩什么 · 实时来牌 & 野怪爆装定阵罗盘");
                ui.badge(&cd.phase_badge).primary();
                ui.spacer();
                if has_lock
                    && ui
                        .button("解除路线锁定 (重新自由定阵)")
                        .icon(IconName::RotateCcw)
                        .outline()
                        .small()
                        .clicked()
                {
                    unlock_intent = true;
                }
            });

            ui.text(format_args!(
                "{}  |  {}",
                cd.headline, cd.turn_shop_verdict
            ))
            .w_fill()
            .text_size(12.8)
            .font_medium()
            .text_color(Color::hex(0xe0f2fe));

            if let Some(ref anvil_tip) = cd.anvil_pick_advice {
                ui.text(anvil_tip)
                    .w_fill()
                    .text_size(12.5)
                    .font_bold()
                    .text_color(Color::hex(0xfbbf24));
            } else if let Some(ref craft_tip) = cd.immediate_craft_instruction {
                ui.text(craft_tip)
                    .w_fill()
                    .text_size(12.4)
                    .font_bold()
                    .text_color(Color::hex(0x4ade80));
            }

            if !self.board.orb_reward_units.is_empty() {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    ui.text("🎁 已捕获野怪奖励棋子 / 在场单卡：")
                        .text_size(12.0)
                        .font_medium()
                        .text_color(Color::hex(0xfde68a));
                    for orb_u in &self.board.orb_reward_units {
                        draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, orb_u, 22);
                        ui.text(orb_u).text_size(11.8).font_bold();
                    }
                });
            }

            // Top 3 实时定阵候选横向对比卡
            if !top_recs.is_empty() {
                ui.row().w_fill().gap(10).items_stretch().children(|ui| {
                    for (idx, rec) in top_recs.iter().take(3).enumerate() {
                        let is_locked_this = locked_id.as_deref() == Some(rec.deck.id.as_str())
                            || (idx == 0 && has_lock && locked_id.is_none());
                        let accent = if idx == 0 {
                            Color::hex(0x4ade80)
                        } else if idx == 1 {
                            Color::hex(0x38bdf8)
                        } else {
                            Color::hex(0x94a3b8)
                        };
                        let rank_tag = match (idx, cd.phase) {
                            (0, CompCommitmentPhase::LockedMainline) => "🔒 本局拍板主线",
                            (0, _) => "🥇 Top 1 本局主推",
                            (1, CompCommitmentPhase::LockedMainline) => "🛟 同装系止损备选",
                            (1, _) => "🥈 Top 2 摇摆备选",
                            _ => "🥉 Top 3 弹性备选",
                        };

                        ui.container(
                            Style::column()
                                .w(Sizing::FILL)
                                .p(12)
                                .gap(7)
                                .bg(Color::hex(0x09111f))
                                .border(if idx == 0 { 2 } else { 1 }, accent.alpha(if idx == 0 { 0.72 } else { 0.35 }))
                                .rounded(12),
                        )
                        .children(|ui| {
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text(rank_tag)
                                    .text_size(11.2)
                                    .font_bold()
                                    .text_color(accent);
                                if !rec.deck.source.is_empty() && rec.deck.source != "动态推演" {
                                    ui.badge(&rec.deck.source);
                                }
                                ui.spacer();
                                ui.badge(format_args!("契合 {}%", rec.match_percent));
                            });

                            ui.text(&rec.deck.name_cn)
                                .w_fill()
                                .text_size(13.2)
                                .font_bold()
                                .text_color(Color::hex(0xf8fafc));

                            // 核心英雄头像与神装小图标行
                            ui.flow().w_fill().gap(6).items_center().children(|ui| {
                                for fu in rec
                                    .deck
                                    .final_units
                                    .iter()
                                    .filter(|u| u.is_core || !u.items.is_empty())
                                    .take(4)
                                {
                                    ui.row().items_center().gap(2).children(|ui| {
                                        draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, &fu.name, 26);
                                        for it in fu.items.iter().take(2) {
                                            let canon = self.kb.canonicalize_item_name(it);
                                            if let Some(ibmp) = self.item_bitmaps.get(&canon).or_else(|| self.item_bitmaps.get(it)) {
                                                ui.image(ibmp).size(13, 13).alt(&canon).tooltip(&canon);
                                            }
                                        }
                                    });
                                }
                            });

                            ui.text(&rec.why_this_deck)
                                .w_fill()
                                .text_size(11.4)
                                .text_color(Color::hex(0xcbd5e1));

                            ui.spacer();

                            ui.row().w_fill().items_center().children(|ui| {
                                if is_locked_this {
                                    ui.badge("✓ 当前已锁定").success();
                                } else if ui
                                    .button(if idx == 0 { "拍板锁为主线" } else { "切换锁为此阵" })
                                    .outline()
                                    .small()
                                    .clicked()
                                {
                                    lock_idx = Some(idx);
                                }
                            });
                        });
                    }
                });
            }

            // 装备席实时视觉识别胶囊 & 10 大基础散件 1 秒点选校准条
            ui.container(
                Style::column()
                    .w_fill()
                    .p(10)
                    .gap(8)
                    .bg(Color::hex(0x080f1c))
                    .border(1, Color::hex(0x1b2c47))
                    .rounded(10),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    ui.text("🎒 当前装备席 (自动视觉识别 · 点击已识别图标可移除，点击下方基础散件可手动补录/无游戏模拟定阵)：")
                        .text_size(11.5)
                        .text_color(Color::hex(0x94a3b8));
                    ui.spacer();
                    if !self.board.item_bench.is_empty()
                        && ui.button("清空装备席").ghost().small().clicked()
                    {
                        clear_bench = true;
                    }
                });

                if !self.board.item_bench.is_empty() {
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        for (b_idx, it) in self.board.item_bench.iter().enumerate() {
                            ui.container(
                                Style::row()
                                    .px(7)
                                    .py(3)
                                    .gap(4)
                                    .items_center()
                                    .bg(Color::hex(0x13223a))
                                    .border(1, Color::hex(0x38bdf8).alpha(0.5))
                                    .rounded(7),
                            )
                            .children(|ui| {
                                if let Some(ibmp) = self.item_bitmaps.get(it) {
                                    ui.image(ibmp).size(16, 16).alt(it).tooltip(it);
                                }
                                if ui
                                    .button(format!("{it} ×"))
                                    .ghost()
                                    .small()
                                    .tooltip("点击从装备席移除此件")
                                    .clicked()
                                {
                                    remove_bench_idx = Some(b_idx);
                                }
                            });
                        }
                    });
                }

                ui.flow().w_fill().gap(6).items_center().children(|ui| {
                    ui.text("+ 快捷点选爆装：")
                        .text_size(11.2)
                        .text_color(Color::hex(0x64748b));
                    for comp in BASE_ITEM_COMPONENTS {
                        ui.row().items_center().gap(2).children(|ui| {
                            if let Some(ibmp) = self.item_bitmaps.get(comp) {
                                ui.image(ibmp).size(16, 16).alt(comp).tooltip(comp);
                            }
                            if ui.button(comp).outline().small().clicked() {
                                add_comp = Some(comp.to_string());
                            }
                        });
                    }
                });
            });
        });

        if unlock_intent {
            self.board.base_intent.clear();
            self.recompute_local(None);
            self.status_banner = "已解除路线锁定，恢复随每回合来牌与野怪爆装动态定阵。".into();
        } else if let Some(idx) = lock_idx {
            self.lock_recommended_deck(idx);
        } else if clear_bench {
            self.board.item_bench.clear();
            self.recompute_local(None);
        } else if let Some(r_idx) = remove_bench_idx {
            if r_idx < self.board.item_bench.len() {
                self.board.item_bench.remove(r_idx);
                self.recompute_local(None);
            }
        } else if let Some(comp) = add_comp {
            self.board.item_bench.push(comp);
            self.recompute_local(None);
        }
    }

    fn render_realtime_capture_and_ai_dock(&mut self, ui: &mut Ui<'_>) {
        let cap_on = self.capture_running.load(Ordering::Relaxed);
        let is_win_mode = self.cfg.capture.source_type != "screen";

        let mut action_start_mode: Option<&'static str> = None;
        let mut action_stop = false;
        let mut action_probe_delay: Option<u64> = None;
        let mut action_refresh_wins = false;
        let mut action_pick_win_title: Option<String> = None;
        let mut action_clear_hud = false;
        let mut action_ask_question: Option<String> = None;
        let mut action_set_ai_hk: Option<&'static str> = None;
        let mut action_quick_key_ai = false;
        let cur_ai_hk = self.cfg.ai_trigger_hotkey.clone();

        ui.container(
            Style::column()
                .w_fill()
                .p(16)
                .gap(14)
                .bg(Color::hex(0x0d1524))
                .border(
                    1,
                    if cap_on {
                        Color::hex(0x22c55e).alpha(0.65)
                    } else {
                        Color::hex(0x28436b)
                    },
                )
                .rounded(18),
        )
        .children(|ui| {
            ui.flow().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Monitor)
                    .size(19)
                    .text_color(if cap_on {
                        Color::hex(0x4ade80)
                    } else {
                        Color::hex(0x38bdf8)
                    });
                ui.heading("实时画面监控总控台 (0 Token 常驻) & 按键流式 AI 问答舱");
                if cap_on {
                    ui.badge(if is_win_mode {
                        "🟢 游戏窗口实时监控中 (0 Token · 按键触发 AI)"
                    } else {
                        "🟢 屏幕实时监控中 (0 Token · 按键触发 AI)"
                    })
                    .success();
                } else {
                    ui.badge("⚪ 实时监控待开启").warning();
                }
                ui.spacer();
                if ui
                    .button("清空 HUD 面板")
                    .icon(IconName::RotateCcw)
                    .ghost()
                    .small()
                    .tooltip("立即清空右上角 HUD 面板（游戏结束退出或出现结算界面时也会自动清空）")
                    .clicked()
                {
                    action_clear_hud = true;
                }
            });

            // 上半部：左侧实时抓屏缩略图预览 + 右侧显式双捕获开关与窗口选择器
            ui.row().w_fill().gap(14).items_center().children(|ui| {
                ui.container(
                    Style::column()
                        .w(248)
                        .h(140)
                        .center()
                        .bg(Color::hex(0x070c16))
                        .border(1, Color::hex(0x22385c))
                        .rounded(14),
                )
                .children(|ui| {
                    if let Some(bmp) = &self.capture_preview_bmp {
                        ui.image(bmp)
                            .size(240, 134)
                            .alt("实时捕获预览")
                            .tooltip("最近一帧抓取到的真实画面缩略图");
                    } else {
                        ui.icon(IconName::Monitor)
                            .size(24)
                            .text_color(Color::hex(0x475569));
                        ui.text("实时画面预览区")
                            .text_size(12.0)
                            .text_color(Color::hex(0x64748b));
                        ui.text("点击右侧按钮开启捕获")
                            .text_size(11.0)
                            .text_color(Color::hex(0x475569));
                    }
                });

                ui.column().w(Sizing::FILL).gap(8).children(|ui| {
                    ui.flow().w_fill().items_center().gap(8).children(|ui| {
                        let win_lbl = format!(
                            "🎮 开启游戏内容捕获 ({})",
                            if self.cfg.capture.window_keyword.trim().is_empty() {
                                "TFT"
                            } else {
                                self.cfg.capture.window_keyword.trim()
                            }
                        );
                        let win_btn = if cap_on && is_win_mode {
                            ui.button(format!("🟢 正在捕获游戏窗口 ({})", self.cfg.capture.window_keyword))
                                .icon(IconName::Check)
                                .primary()
                        } else {
                            ui.button(win_lbl).icon(IconName::Monitor).primary()
                        };
                        if win_btn
                            .tooltip("使用 Windows D3D11 WGC 硬件直接捕获国服 TFT 窗口内容，窗口模式移动位置也不受影响")
                            .clicked()
                        {
                            action_start_mode = Some("window");
                        }

                        let scr_btn = if cap_on && !is_win_mode {
                            ui.button(format!(
                                "🟢 正在捕获屏幕 #{}",
                                self.cfg.capture.monitor_index
                            ))
                            .icon(IconName::Check)
                            .primary()
                        } else {
                            ui.button("🖥️ 开启屏幕捕获")
                                .icon(IconName::Monitor)
                                .outline()
                        };
                        if scr_btn
                            .tooltip("捕获目标显示器的完整屏幕画面")
                            .clicked()
                        {
                            action_start_mode = Some("screen");
                        }

                        if cap_on
                            && ui
                                .button("⏹ 停止捕获")
                                .icon(IconName::Close)
                                .danger()
                                .clicked()
                        {
                            action_stop = true;
                        }

                        if ui
                            .button("⏱️ 3秒延时抓拍自测")
                            .outline()
                            .small()
                            .tooltip("点击后切回游戏窗口，3 秒后抓拍一帧验证画面与 OCR 数字")
                            .clicked()
                        {
                            action_probe_delay = Some(3);
                        }

                        if ui
                            .button("🔄 扫描运行窗口")
                            .ghost()
                            .small()
                            .tooltip("重新枚举当前桌面打开的大窗口，一键点击锁定")
                            .clicked()
                        {
                            action_refresh_wins = true;
                        }
                    });

                    if !self.detected_windows.is_empty() {
                        ui.flow().w_fill().items_center().gap(6).children(|ui| {
                            ui.text("一键锁定运行窗口:").text_size(11.5).muted();
                            for w in self.detected_windows.iter().take(5) {
                                let name = if !w.title.is_empty() {
                                    w.title.clone()
                                } else {
                                    w.app_name.clone()
                                };
                                let short: String = name.chars().take(18).collect();
                                let is_sel = self
                                    .cfg
                                    .capture
                                    .window_keyword
                                    .eq_ignore_ascii_case(&name);
                                let lbl = format!("{short} ({}×{})", w.width, w.height);
                                let b = if is_sel {
                                    ui.button(lbl).primary().small()
                                } else {
                                    ui.button(lbl).outline().small()
                                };
                                if b.clicked() {
                                    action_pick_win_title = Some(name);
                                }
                            }
                        });
                    }

                    ui.text(&self.last_capture_source_info)
                        .w_fill()
                        .text_size(12.0)
                        .font_medium()
                        .text_color(if cap_on {
                            Color::hex(0x4ade80)
                        } else {
                            Color::hex(0x94a3b8)
                        });
                    ui.text(format_args!("识别回显：{}", self.last_capture_ocr_summary))
                        .w_fill()
                        .text_size(11.5)
                        .text_color(Color::hex(0xcbd5e1));

                    ui.flow().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("⚡ AI 触发快捷键:").text_size(11.5).muted();
                        for preset in AI_HOTKEY_PRESETS {
                            let is_cur = cur_ai_hk.eq_ignore_ascii_case(preset);
                            let b = if is_cur {
                                ui.button(format!("✓ {preset}")).primary().small()
                            } else {
                                ui.button(preset).outline().small()
                            };
                            if b.clicked() {
                                action_set_ai_hk = Some(preset);
                            }
                        }
                        if ui
                            .button(format!("立即呼叫 AI ({cur_ai_hk})"))
                            .icon(IconName::Sparkle)
                            .outline()
                            .small()
                            .clicked()
                        {
                            action_quick_key_ai = true;
                        }
                    });
                });
            });

            ui.container(Style::row().w_fill().h(1).bg(Color::hex(0x1e2f4a)))
                .children(|_| {});

            // 下半部：直通 AI 实时流式提问框 & 流式回复实时镜像展示
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                let submitted = ui
                    .text_input(&mut self.main_question_draft)
                    .icon(IconName::MessageCircle)
                    .clearable()
                    .placeholder("随时向 AI 发起询问（如：现在该D牌还是拉8？D不到主C转什么？）回车即刻流式秒回")
                    .submitted();
                if submitted && !self.main_question_draft.trim().is_empty() {
                    action_ask_question = Some(self.main_question_draft.trim().to_string());
                }
                if ui
                    .button("发送询问")
                    .icon(IconName::Sparkle)
                    .primary()
                    .clicked()
                    && !self.main_question_draft.trim().is_empty()
                {
                    action_ask_question = Some(self.main_question_draft.trim().to_string());
                }
            });

            ui.flow().w_fill().gap(6).children(|ui| {
                for pill_q in QUICK_QUESTION_PILLS {
                    if ui.button(pill_q).outline().small().clicked() {
                        action_ask_question = Some(pill_q.to_string());
                    }
                }
            });

            if self.ai_streaming
                || !self.ai_stream_text.is_empty()
                || self.ai_error_text.is_some()
            {
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(12)
                        .gap(6)
                        .bg(Color::hex(0x091324))
                        .border(1, Color::hex(0x38bdf8).alpha(0.5))
                        .rounded(14),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        if self.ai_streaming {
                            ui.spinner().size(14);
                        } else {
                            ui.icon(IconName::Sparkle)
                                .size(15)
                                .text_color(Color::hex(0x38bdf8));
                        }
                        ui.text(if self.ai_header_label.is_empty() {
                            "💬 AI 实时战术参谋回复"
                        } else {
                            self.ai_header_label.as_str()
                        })
                        .font_bold()
                        .text_color(Color::hex(0x38bdf8));
                        if self.ai_streaming {
                            ui.badge("逐字流式输出中...").primary();
                        }
                    });
                    if !self.ai_stream_text.is_empty() {
                        ui.text(&self.ai_stream_text)
                            .w_fill()
                            .text_size(13.0)
                            .text_color(Color::hex(0xf8fafc));
                    }
                    if let Some(err) = &self.ai_error_text {
                        ui.text(format_args!("⚠️ 接口诊断：{err}"))
                            .w_fill()
                            .text_size(12.0)
                            .text_color(Color::hex(0xfbbf24));
                    }
                });
            }
        });

        if let Some(win_title) = action_pick_win_title {
            self.cfg.capture.window_keyword = win_title;
            self.start_capture_mode("window");
        } else if let Some(mode) = action_start_mode {
            self.start_capture_mode(mode);
        }
        if action_stop {
            self.stop_capture();
        }
        if let Some(delay) = action_probe_delay {
            self.spawn_single_capture_probe(delay);
        }
        if action_refresh_wins {
            self.detected_windows = VisionPipeline::list_capturable_windows();
            self.status_banner = format!(
                "已刷新桌面运行窗口列表（共检出 {} 个可用窗口）",
                self.detected_windows.len()
            );
        }
        if action_clear_hud {
            self.handle_new_match_reset();
        }
        if let Some(hk_preset) = action_set_ai_hk {
            self.set_ai_trigger_hotkey(hk_preset);
        }
        if action_quick_key_ai {
            self.trigger_key_ai_quick();
        }
        if let Some(q) = action_ask_question {
            self.main_question_draft.clear();
            self.spawn_stream_ai(true, Some(q), None);
        }
    }

    fn render_dynamic_season_mechanics_card(&mut self, ui: &mut Ui<'_>) {
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(&self.kb, &self.board);
        let mut toggle_roster_unit: Option<(String, String)> = None;
        let mut clear_roster_trait: Option<String> = None;
        let mut adjust_proc: Option<(String, i32)> = None;

        ui.container(
            Style::column()
                .w_fill()
                .p(16)
                .gap(14)
                .bg(Color::hex(0x0d1524))
                .border(1, Color::hex(0x22385c))
                .rounded(18),
        )
        .children(|ui| {
            // 1. 当前激活版本的全自动动态经验法则、奇遇与已选海克斯实时感知条（零手动勾选！）
            ui.flow().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Zap)
                    .size(18)
                    .text_color(Color::hex(0xc084fc));
                ui.heading("经验法则 · 局内奇遇 & 海克斯强化 (全自动实时感知)");
                ui.badge(format_args!(
                    "自然 +{} XP/轮 · 买经验 {}G = {} XP · 上限 Lv.{}",
                    xp_dyn.passive_xp_per_round,
                    xp_dyn.buy_gold_cost,
                    xp_dyn.buy_xp_gain,
                    xp_dyn.max_level
                ))
                .primary();
                if xp_dyn.is_accelerated() {
                    ui.badge("经验加速已自动激活").success();
                } else {
                    ui.badge("屏幕差值与OCR自动触发");
                }
            });

            ui.flow().w_fill().items_center().gap(6).children(|ui| {
                if self.board.active_xp_encounters.is_empty()
                    && self.board.active_augments.is_empty()
                    && self.econ_timeline.factors.active_tags.is_empty()
                {
                    ui.text("当前状态：进入对局后将由画面跨回合经验/金币差值与三选一弹窗自动识别奇遇和强化，无需手动点选（离线模拟可在下方经济时间轴抽屉展开）。")
                        .w_fill()
                        .line_height(18)
                        .text_sm()
                        .muted();
                } else {
                    for enc in &self.kb.season_rules.xp_rules.season_encounters {
                        if self
                            .board
                            .active_xp_encounters
                            .iter()
                            .any(|x| x == &enc.id || x == &enc.name)
                        {
                            ui.badge(format_args!(
                                "🌪️ 已感知奇遇：{} (+{}XP/轮)",
                                enc.name, enc.extra_passive_xp_per_round
                            ))
                            .success();
                        }
                    }
                    for aug in &self.board.active_augments {
                        ui.badge(format_args!("✨ 已选强化：{aug}")).primary();
                    }
                    for f_tag in &self.econ_timeline.factors.active_tags {
                        ui.badge(f_tag);
                    }
                }
            });

            // 2. 当前版本声明的每局随机名单羁绊（如 S19【合奏】：切换到无此机制的赛季自动隐藏！）
            let dyn_traits: Vec<(String, crate::kb::DynamicRosterTraitRule)> = self
                .kb
                .season_rules
                .dynamic_roster_traits
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();

            for (tname, rule) in dyn_traits {
                ui.container(Style::row().w_fill().h(1).bg(Color::hex(0x1e2f4a)))
                    .children(|_| {});
                let selected_members = self
                    .board
                    .match_dynamic_traits
                    .get(&tname)
                    .cloned()
                    .unwrap_or_default();
                let cur_procs = self
                    .board
                    .dynamic_trait_proc_counts
                    .get(&tname)
                    .copied()
                    .unwrap_or(0);

                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Sparkle)
                        .size(17)
                        .text_color(Color::hex(0xf472b6));
                    ui.text(format_args!(
                        "🎵 本局随机名单羁绊【{tname}】无公式现场拼阵 (已选 {}/{})",
                        selected_members.len(),
                        rule.random_units_per_game
                    ))
                    .font_bold();
                    if !rule.unlocks_champion.is_empty() {
                        ui.badge(format_args!(
                            "Lv.{} + {}层解锁【{}】",
                            rule.unlock_min_level, rule.unlock_proc_target, rule.unlocks_champion
                        ));
                    }
                    ui.spacer();
                    if rule.unlock_proc_target > 0 {
                        if ui.button("-1层").ghost().small().clicked() {
                            adjust_proc = Some((tname.clone(), -1));
                        }
                        ui.badge(format_args!("已叠 {cur_procs}/{} 层", rule.unlock_proc_target))
                            .primary();
                        if ui
                            .button(format_args!(
                                "+{}层(掉复制体)",
                                rule.procs_per_copy_drop.max(1)
                            ))
                            .outline()
                            .small()
                            .clicked()
                        {
                            adjust_proc =
                                Some((tname.clone(), rule.procs_per_copy_drop.max(1) as i32));
                        }
                    }
                    if !selected_members.is_empty()
                        && ui.button("清空本局名单").ghost().small().clicked()
                    {
                        clear_roster_trait = Some(tname.clone());
                    }
                });

                if !selected_members.is_empty() {
                    ui.flow().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("本局已标成员(点击移除):").text_sm().muted();
                        for m in &selected_members {
                            let mut remove_clicked = false;
                            ui.container(
                                Style::row()
                                    .px(8)
                                    .py(3)
                                    .gap(5)
                                    .items_center()
                                    .bg(Color::hex(0x172640))
                                    .border(1, Color::hex(0xf472b6).alpha(0.65))
                                    .rounded(10),
                            )
                            .children(|ui| {
                                draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, m, 22);
                                if ui.button(format_args!("{m} ×")).ghost().small().clicked() {
                                    remove_clicked = true;
                                }
                            });
                            if remove_clicked {
                                toggle_roster_unit = Some((tname.clone(), m.clone()));
                            }
                        }
                    });
                }

                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.container(Style::row().w(300)).children(|ui| {
                        ui.text_input(&mut self.dynamic_roster_search)
                            .icon(IconName::Search)
                            .clearable()
                            .placeholder("搜索点选本局随机成员 (如: 伊泽瑞尔 / 阿木木 / 3费)");
                    });
                    ui.text("点选本局刷出的随机成员，引擎即刻算出最大羁绊重叠过渡阵与最佳高频叠层带装人")
                        .text_sm()
                        .muted();
                });

                let q = self.dynamic_roster_search.trim().to_lowercase();
                let candidates: Vec<String> = self
                    .kb
                    .champions
                    .iter()
                    .filter(|c| {
                        c.cost <= 5
                            && !rule.fixed_members.contains(&c.name)
                            && !selected_members.contains(&c.name)
                            && (q.is_empty()
                                || c.name.to_lowercase().contains(&q)
                                || c.en_name.to_lowercase().contains(&q)
                                || format!("{}费", c.cost) == q
                                || c.traits.iter().any(|tr| tr.to_lowercase().contains(&q)))
                    })
                    .take(if q.is_empty() { 12 } else { 18 })
                    .map(|c| c.name.clone())
                    .collect();

                if !candidates.is_empty() {
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for cname in candidates {
                            let cost = self.kb.get_champion(&cname).map(|c| c.cost).unwrap_or(1);
                            if ui
                                .button(format_args!("+ {cname}({cost}费)"))
                                .outline()
                                .small()
                                .clicked()
                            {
                                toggle_roster_unit = Some((tname.clone(), cname));
                            }
                        }
                    });
                }

                if let Some(plan) = self.kb.solve_dynamic_roster_plan(&tname, &selected_members) {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(12)
                            .gap(8)
                            .bg(Color::hex(0x09111f))
                            .border(1, Color::hex(0xf472b6).alpha(0.45))
                            .rounded(14),
                    )
                    .children(|ui| {
                        ui.flow().w_fill().items_center().gap(8).children(|ui| {
                            ui.text(format_args!("✅ 本局最优 ({}) {tname} 过渡核:", plan.best_core_units.len()))
                                .text_sm()
                                .font_bold()
                                .text_color(Color::hex(0xf472b6));
                            for cu in &plan.best_core_units {
                                draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, cu, 26);
                                ui.text(cu).text_sm().font_bold();
                            }
                            if !plan.bridge_units.is_empty() {
                                ui.text("➕ 最佳桥梁外援:")
                                    .text_sm()
                                    .font_bold()
                                    .text_color(Color::hex(0x38bdf8));
                                for (bu, btrs) in &plan.bridge_units {
                                    draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, bu, 26);
                                    ui.text(format_args!("{bu}(+{})", btrs.join("/"))).text_sm();
                                }
                            }
                            if !plan.activated_synergies.is_empty() {
                                ui.badge(format_args!(
                                    "闭合 {}",
                                    plan.activated_synergies.join(" · ")
                                ))
                                .success();
                            }
                        });

                        let back_d = plan.best_backline_driver.as_deref().unwrap_or("后排高攻速卡");
                        let front_d = plan.best_frontline_driver.as_deref().unwrap_or("前排主坦卡");
                        ui.text(format_args!(
                            "⚡ 最佳高频叠层带装人：后排【{back_d}】(优先羊刀/红霸符/纳什) + 前排【{front_d}】(优先日炎/离子/反甲) —— 每 {} 次伤害交互叠 1 层，PVP 每 {} 层白嫖复制体！",
                            rule.hits_per_proc.max(1),
                            rule.procs_per_copy_drop.max(1)
                        ))
                        .w_fill()
                        .text_sm()
                        .text_color(Color::hex(0xfde68a));
                    });
                }
            }
        });

        let mut changed = false;
        if let Some((tname, uname)) = toggle_roster_unit {
            let entry = self.board.match_dynamic_traits.entry(tname).or_default();
            if let Some(pos) = entry.iter().position(|x| x == &uname) {
                entry.remove(pos);
            } else {
                entry.push(uname);
            }
            changed = true;
        }
        if let Some(tname) = clear_roster_trait {
            self.board.match_dynamic_traits.remove(&tname);
            self.board.dynamic_trait_proc_counts.remove(&tname);
            changed = true;
        }
        if let Some((tname, delta)) = adjust_proc {
            let cur = self.board.dynamic_trait_proc_counts.entry(tname).or_insert(0);
            *cur = (*cur as i32 + delta).clamp(0, 99) as u32;
            changed = true;
        }
        if changed {
            self.recompute_local(None);
        }
    }

    // ----------------------- Tab 2: 💰 全自动屏幕经济感知 & 清晰上人口全景规划系统 -----------------------
    fn render_tab_realtime_economy(&mut self, ui: &mut Ui<'_>) {
        let green_col = Color::hex(0x22c55e);
        let green_light = Color::hex(0x4ade80);
        let amber_col = Color::hex(0xf59e0b);
        let amber_light = Color::hex(0xfbbf24);
        let cyan_col = Color::hex(0x38bdf8);
        let purple_col = Color::hex(0xc084fc);
        let red_col = Color::hex(0xf87171);
        let muted_col = Color::hex(0x94a3b8);

        let mut toggle_sandbox_drawer = false;
        let mut new_scenario: Option<StreakScenario> = None;
        let mut set_streak_exact: Option<i32> = None;
        let mut streak_delta: i32 = 0;
        let mut set_stage_manual: Option<&'static str> = None;
        let mut level_delta: i32 = 0;
        let mut gold_delta: i32 = 0;
        let mut hp_delta: i32 = 0;
        let mut xp_rem_delta: i32 = 0;
        let mut toggle_aug: Option<String> = None;
        let mut toggle_enc: Option<String> = None;
        let mut toggle_item: Option<String> = None;
        let mut toggle_unit: Option<String> = None;
        let mut toggle_special_smeech = false;
        let mut clear_all_modifiers = false;

        let streak_rules_str: Vec<String> = self
            .kb
            .season_rules
            .econ_rules
            .streak_brackets
            .iter()
            .map(|b| {
                if b.max_streak >= 50 {
                    format!("{}+连:+{}G", b.min_streak, b.bonus_gold)
                } else if b.min_streak == b.max_streak {
                    format!("{}连:+{}G", b.min_streak, b.bonus_gold)
                } else {
                    format!("{}~{}连:+{}G", b.min_streak, b.max_streak, b.bonus_gold)
                }
            })
            .collect();

        ui.column().w_fill().gap(14).pb(28).children(|ui| {
            let ec = &self.meta_report.econ_curve;
            let et = &self.econ_timeline;
            let alp = &et.auto_level_plan;

            // ==================== 置顶第一大舱：🎯 全自动上人口全景规划路线图 & 本回合 F 键精确指令 ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(16)
                    .gap(12)
                    .bg(Color::hex(0x0d1628))
                    .bg_gradient(Gradient::linear(
                        115.0,
                        Color::hex(0x112548),
                        Color::hex(0x0a1220),
                    ))
                    .border(1, Color::hex(0x2e5388))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.icon(IconName::ArrowUpRight).size(20).text_color(green_light);
                    ui.heading("全自动上人口全景规划 & 本回合 F 键精确指令");
                    ui.badge(&alp.pace_archetype_label).primary();
                    ui.spacer();
                    ui.badge(if self.capture_running.load(Ordering::Relaxed) {
                        "🟢 1.5s 屏幕实时自动感知中 (零手动)"
                    } else {
                        "⚪ 待开启屏幕捕获 (开启后全自动闭环计算)"
                    })
                    .success();
                });

                // 自动感知参数 & 真实扣血容错一行式只读状态条
                let surv_col = match et.survival.tier {
                    SurvivalUrgencyTier::LastStandAllIn | SurvivalUrgencyTier::Emergency => red_col,
                    SurvivalUrgencyTier::Caution => amber_light,
                    SurvivalUrgencyTier::Healthy => green_light,
                };
                ui.container(
                    Style::column()
                        .w_fill()
                        .px(12)
                        .py(8)
                        .gap(5)
                        .bg(Color::hex(0x080f1d))
                        .border(1, surv_col.alpha(0.45))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(format_args!("❤️ 生命 {}HP · {}", self.board.hp, et.survival.badge_short))
                            .text_size(12.2)
                            .font_bold()
                            .text_color(surv_col);
                        ui.text(format_args!("| {}", et.survival.formula_breakdown))
                            .text_size(11.4)
                            .text_color(Color::hex(0xe2e8f0));
                        ui.spacer();
                        ui.badge(format_args!(
                            "允许搜牌底线: ≥{}G",
                            et.survival.allowed_roll_gold_floor
                        ))
                        .warning();
                    });
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(&alp.auto_sensing_summary)
                            .text_size(11.4)
                            .text_color(Color::hex(0x94a3b8));
                        ui.spacer();
                        for tag in et.factors.active_tags.iter().take(4) {
                            ui.badge(tag).success();
                        }
                    });
                });

                // 【核心焦点横幅】本回合经验键 (F) 唯一精确操作指令（紧急生存模式自动切换高危红灯）
                let (dir_border, dir_bg, dir_fg) = match alp.current_turn.kind {
                    CurrentTurnXpActionKind::EmergencySurvivalRoll => {
                        (red_col, Color::hex(0x360b14), Color::hex(0xfecaca))
                    }
                    CurrentTurnXpActionKind::LevelUpNow => {
                        (green_light, Color::hex(0x062e20), green_light)
                    }
                    CurrentTurnXpActionKind::PreLevelPump => {
                        (cyan_col, Color::hex(0x0a2540), cyan_col)
                    }
                    CurrentTurnXpActionKind::HoldForAutoLevel => {
                        (amber_light, Color::hex(0x2e1f06), amber_light)
                    }
                    CurrentTurnXpActionKind::HoldForInterestOrReroll => {
                        (Color::hex(0x475569), Color::hex(0x111a2c), Color::hex(0xf1f5f9))
                    }
                };
                ui.container(
                    Style::column()
                        .w_fill()
                        .px(14)
                        .py(11)
                        .gap(4)
                        .bg(dir_bg)
                        .border(1, dir_border)
                        .rounded(14),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.icon(IconName::Zap).size(17).text_color(dir_fg);
                        ui.text(&alp.current_turn.headline)
                            .text_size(15.0)
                            .font_bold()
                            .text_color(dir_fg);
                        ui.spacer();
                        ui.badge(&alp.current_turn.after_action_badge).primary();
                    });
                    ui.text(&alp.current_turn.reason_detail)
                        .w_fill()
                        .text_size(12.0)
                        .text_color(Color::hex(0xe2e8f0));
                });

                // 【后续三级上人口里程碑横向路线卡片】
                if !alp.milestones.is_empty() {
                    ui.row().w_fill().gap(10).children(|ui| {
                        for (m_idx, m) in alp.milestones.iter().enumerate() {
                            let m_accent = match m_idx {
                                0 => cyan_col,
                                1 => green_light,
                                _ => amber_light,
                            };
                            ui.container(
                                Style::column()
                                    .w(Sizing::Grow(1.0))
                                    .p(13)
                                    .gap(6)
                                    .bg(Color::hex(0x08101e))
                                    .border(1, m_accent.alpha(0.55))
                                    .rounded(14),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.text(&m.step_tag)
                                        .text_size(11.5)
                                        .font_bold()
                                        .text_color(m_accent);
                                    ui.spacer();
                                    ui.badge(format_args!("推荐回合 {}", m.recommended_stage))
                                        .primary();
                                });

                                ui.row().w_fill().items_center().gap(8).children(|ui| {
                                    ui.text(format_args!(
                                        "{} 升 Lv.{}",
                                        m.recommended_stage, m.target_level
                                    ))
                                    .text_size(17.5)
                                    .font_bold()
                                    .text_color(Color::hex(0xf8fafc));
                                    ui.text("➔").text_size(14.0).text_color(muted_col);
                                    ui.text(&m.after_level_badge)
                                        .text_size(16.0)
                                        .font_bold()
                                        .text_color(green_light);
                                });

                                ui.text(if m.press_f_count == 0 {
                                    "届时自然涨满经验免费自动跨级（按 0 下 F · 花 0G）".to_string()
                                } else {
                                    format!(
                                        "届时自然还差 {} XP ➔ 按 {} 下 F（花 {}G）",
                                        m.xp_deficit_at_stage, m.press_f_count, m.spend_gold
                                    )
                                })
                                .w_fill()
                                .text_size(11.8)
                                .font_medium()
                                .text_color(amber_light);

                                ui.text(&m.window_comparison_note)
                                    .w_fill()
                                    .text_size(11.2)
                                    .text_color(muted_col);

                                ui.separator();

                                ui.text(format_args!("▶ 升后战术：{}", m.post_level_tactic))
                                    .w_fill()
                                    .text_size(11.6)
                                    .text_color(Color::hex(0xe2e8f0));
                            });
                        }
                    });
                }
            });

            // ==================== 条件自动激活专舱：🧬《羁绊天梯》PVP 兑奖 & 👑 7费【史密奇】多羁绊解锁规划 ====================
            if let Some(sp) = &alp.special_trait_unlock_plan {
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(16)
                        .gap(10)
                        .bg(Color::hex(0x131029))
                        .border(1, purple_col.alpha(0.75))
                        .rounded(18),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.icon(IconName::Sparkle).size(19).text_color(purple_col);
                        ui.text(&sp.mode_title)
                            .text_size(14.5)
                            .font_bold()
                            .text_color(Color::hex(0xf3e8ff));
                        ui.spacer();
                        ui.badge(format_args!(
                            "当前非单人羁绊: {} 个 ➔ 目标 Lv.{} 冲 {}+ 个",
                            sp.current_non_unique_count, sp.target_level, sp.target_trait_count
                        ))
                        .warning();
                    });

                    if !sp.pre_hold_low_cost_units.is_empty() {
                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                            ui.text("🛒 升级途中必留低费三羁绊工具卡 (已自动接入 HUD 商店绿框提醒):")
                                .text_size(12.0)
                                .font_bold()
                                .text_color(green_light);
                            for (u_idx, uname) in sp.pre_hold_low_cost_units.iter().enumerate() {
                                let detail = sp
                                    .pre_hold_detail_badges
                                    .get(u_idx)
                                    .cloned()
                                    .unwrap_or_else(|| uname.clone());
                                ui.container(
                                    Style::row()
                                        .px(8)
                                        .py(4)
                                        .gap(6)
                                        .items_center()
                                        .bg(Color::hex(0x091324))
                                        .border(1, green_col.alpha(0.65))
                                        .rounded(9),
                                )
                                .children(|ui| {
                                    draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, uname, 22);
                                    ui.text(detail)
                                        .text_size(11.5)
                                        .font_medium()
                                        .text_color(Color::hex(0xecfdf5));
                                });
                            }
                        });
                    }

                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(4)
                            .bg(Color::hex(0x0a0d1c))
                            .border(1, Color::hex(0x312e81))
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.text(&sp.flash_roster_summary)
                            .w_fill()
                            .text_size(11.8)
                            .font_bold()
                            .text_color(cyan_col);
                        for step_line in &sp.execution_steps {
                            ui.text(step_line)
                                .w_fill()
                                .text_size(11.6)
                                .text_color(Color::hex(0xe2e8f0));
                        }
                    });
                });
            }

            // ==================== 第二大舱：📡 实时资产总览 (Lv.人口+持有经济G) & 逐回合双态推演总表 ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(16)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x22385c))
                    .rounded(18),
            )
            .children(|ui| {
                // 紧凑只读四大资产胶囊条
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.icon(IconName::Clock).size(18).text_color(cyan_col);
                    ui.text(format_args!(
                        "实时资产：{} · {}",
                        et.current_snapshot_badge, et.streak_badge
                    ))
                    .text_size(14.0)
                    .font_bold()
                    .text_color(Color::hex(0xf8fafc));

                    ui.badge(if et.factors.disable_interest {
                        format!("禁息(+{}G/轮)", et.factors.per_round_aug_gold)
                    } else {
                        format!(
                            "利息 +{}G/{}G上限 · 无损余钱 {}G",
                            ec.current_interest, et.factors.max_interest, ec.free_modulo_gold
                        )
                    })
                    .success();

                    if et.ping_pong_loss_by_4_2 > 0 && self.board.stage.as_str() < "4-2" {
                        ui.badge(format_args!(
                            "一胜一负到4-2比保连少拿~{}G",
                            et.ping_pong_loss_by_4_2
                        ))
                        .warning();
                    }

                    ui.spacer();
                    ui.text(format_args!(
                        "连胜败规则: {} · PVP赢先+{}G跨档结息 · 野怪保连照发",
                        streak_rules_str.join("/"),
                        self.kb.season_rules.econ_rules.pvp_win_coin
                    ))
                    .text_size(11.0)
                    .text_color(muted_col);
                });

                if let Some(alert_txt) = &et.streak_tactical_alert {
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(12)
                            .py(7)
                            .gap(8)
                            .items_center()
                            .bg(amber_col.alpha(0.14))
                            .border(1, amber_light)
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.icon(IconName::Zap).size(14).text_color(amber_light);
                        ui.text(alert_txt)
                            .w_fill()
                            .text_size(11.8)
                            .font_bold()
                            .text_color(Color::hex(0xfef3c7));
                    });
                }

                // 表头
                ui.container(
                    Style::row()
                        .w_fill()
                        .px(12)
                        .py(8)
                        .gap(10)
                        .items_center()
                        .bg(Color::hex(0x13223b))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.container(Style::row().w(108)).children(|ui| {
                        ui.text("回合阶段").text_size(11.8).font_bold().text_color(muted_col);
                    });
                    ui.container(Style::row().w(96)).children(|ui| {
                        ui.text("连胜/败层数").text_size(11.8).font_bold().text_color(muted_col);
                    });
                    ui.container(Style::row().w(240)).children(|ui| {
                        ui.text("纯蓄息自然态 (人口等级 + 持有经济)")
                            .text_size(11.8)
                            .font_bold()
                            .text_color(cyan_col);
                    });
                    ui.container(Style::row().w(225)).children(|ui| {
                        ui.text("该回合拉关键人口启动态")
                            .text_size(11.8)
                            .font_bold()
                            .text_color(green_light);
                    });
                    ui.container(Style::row().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.text("本轮战后 → 迈向下一轮完整收入拆解")
                            .text_size(11.8)
                            .font_bold()
                            .text_color(amber_light);
                    });
                });

                // 逐回合数据行（把命中自动上人口里程碑的回合直接打上醒目标签！）
                for (idx, row) in et.rows.iter().enumerate() {
                    let is_now = idx == 0;
                    let hit_milestone = alp
                        .milestones
                        .iter()
                        .find(|m| m.recommended_stage == row.stage);
                    let row_bg = if is_now {
                        Color::hex(0x112544)
                    } else if hit_milestone.is_some() {
                        Color::hex(0x082a22)
                    } else if idx % 2 == 0 {
                        Color::hex(0x09111f)
                    } else {
                        Color::hex(0x0c1628)
                    };
                    let row_border = if is_now {
                        cyan_col.alpha(0.65)
                    } else if hit_milestone.is_some() {
                        green_light.alpha(0.65)
                    } else {
                        Color::hex(0x182740)
                    };

                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(12)
                            .py(8)
                            .gap(10)
                            .items_center()
                            .bg(row_bg)
                            .border(1, row_border)
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.container(Style::row().w(108).items_center().gap(4))
                            .children(|ui| {
                                ui.text(&row.stage)
                                    .text_size(12.8)
                                    .font_bold()
                                    .text_color(if is_now {
                                        cyan_col
                                    } else if hit_milestone.is_some() {
                                        green_light
                                    } else {
                                        Color::hex(0xf8fafc)
                                    });
                                if is_now {
                                    ui.badge("当前").primary();
                                } else if let Some(ms) = hit_milestone {
                                    ui.badge(format_args!("🎯升Lv.{}", ms.target_level)).success();
                                } else if row.is_pve {
                                    ui.badge("🐉野怪").success();
                                } else if row.passes_carousel {
                                    ui.badge("🎠选秀后").warning();
                                }
                            });

                        ui.container(Style::row().w(96).items_center()).children(|ui| {
                            let s_bonus = self
                                .kb
                                .season_rules
                                .econ_rules
                                .streak_bonus_for(row.streak_at_turn);
                            let (s_txt, s_col) = if row.streak_at_turn > 0 {
                                (
                                    format!("🔥{}连(+{}G)", row.streak_at_turn, s_bonus),
                                    amber_light,
                                )
                            } else if row.streak_at_turn < 0 {
                                (
                                    format!("❄️{}败(+{}G)", row.streak_at_turn.abs(), s_bonus),
                                    cyan_col,
                                )
                            } else {
                                ("⚖️ 0 无连".to_string(), muted_col)
                            };
                            ui.text(s_txt).text_size(11.6).font_medium().text_color(s_col);
                        });

                        ui.container(Style::column().w(240).gap(2)).children(|ui| {
                            ui.text(&row.natural_badge)
                                .text_size(12.5)
                                .font_bold()
                                .text_color(Color::hex(0xf8fafc));
                            if row.natural_gold_band.0 != row.natural_gold_band.1 {
                                ui.text(format_args!(
                                    "波动区间: [保守 {}G ~ 上限 {}G]",
                                    row.natural_gold_band.0, row.natural_gold_band.1
                                ))
                                .text_size(10.6)
                                .text_color(muted_col);
                            }
                        });

                        ui.container(Style::row().w(225).items_center()).children(|ui| {
                            let l_col = if row.gold_after_level_up < 0 {
                                Color::hex(0x64748b)
                            } else if row.can_stabilize_roll {
                                green_light
                            } else {
                                amber_light
                            };
                            ui.text(&row.level_up_badge)
                                .text_size(12.0)
                                .font_bold()
                                .text_color(l_col);
                        });

                        ui.container(Style::row().w(Sizing::Grow(1.0)).items_center())
                            .children(|ui| {
                                ui.text(&row.next_income_breakdown)
                                    .w_fill()
                                    .text_size(11.3)
                                    .text_color(Color::hex(0xcbd5e1));
                            });
                    });
                }
            });

            // ==================== 底部默认折叠的局外离线沙盘模拟抽屉（局内全自动运行，零手动打扰） ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .px(14)
                    .py(10)
                    .gap(10)
                    .bg(Color::hex(0x0a101d))
                    .border(1, Color::hex(0x1a2942))
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Wrench).size(14).text_color(muted_col);
                    ui.text("局内开启捕获后所有经济、经验汇率、连胜与海克斯均由屏幕实时自动感知，无需手动设置。")
                        .text_size(11.5)
                        .text_color(muted_col);
                    ui.spacer();
                    if ui
                        .button(if self.econ_sandbox_expanded {
                            "收起离线沙盘推演 ▲"
                        } else {
                            "🛠️ 局外离线沙盘模拟 (可选) ▼"
                        })
                        .ghost()
                        .small()
                        .clicked()
                    {
                        toggle_sandbox_drawer = true;
                    }
                });

                if self.econ_sandbox_expanded {
                    ui.separator();
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("沙盘阶段/盘面模拟:").text_size(11.3).text_color(muted_col);
                        for st_preset in ["2-1", "2-5", "2-6", "3-2", "3-5", "4-1", "4-2", "5-1"] {
                            let btn = if self.board.stage == st_preset {
                                ui.button(st_preset).primary().small()
                            } else {
                                ui.button(st_preset).ghost().small()
                            };
                            if btn.clicked() {
                                set_stage_manual = Some(st_preset);
                            }
                        }
                        if ui.button("Lv-").outline().small().clicked() {
                            level_delta = -1;
                        }
                        if ui.button("Lv+").outline().small().clicked() {
                            level_delta = 1;
                        }
                        if ui.button("差XP-4").ghost().small().clicked() {
                            xp_rem_delta = -4;
                        }
                        for (lbl, dg) in [("-10G", -10), ("+10G", 10)] {
                            if ui.button(lbl).outline().small().clicked() {
                                gold_delta = dg;
                            }
                        }
                        for (hlbl, dh) in [("HP-15", -15), ("HP+15", 15)] {
                            if ui.button(hlbl).outline().small().clicked() {
                                hp_delta = dh;
                            }
                        }
                        if ui.button("❄️5败").outline().small().clicked() {
                            set_streak_exact = Some(-5);
                        }
                        if ui.button("-1败").ghost().small().clicked() {
                            streak_delta = -1;
                        }
                        if ui.button("+1胜").ghost().small().clicked() {
                            streak_delta = 1;
                        }
                        if ui.button("🔥5胜").outline().small().clicked() {
                            set_streak_exact = Some(5);
                        }
                    });

                    ui.flow().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("沙盘情景与特殊路线测试:")
                            .text_size(11.3)
                            .text_color(muted_col);
                        for sc in [
                            StreakScenario::CurrentMomentum,
                            StreakScenario::PreserveWinStreak,
                            StreakScenario::PreserveLossStreak,
                            StreakScenario::PingPongAlternating,
                        ] {
                            let btn = if self.econ_scenario == sc {
                                ui.button(sc.label()).primary().small()
                            } else {
                                ui.button(sc.label()).outline().small()
                            };
                            if btn.clicked() {
                                new_scenario = Some(sc);
                            }
                        }
                        for quick_aug in ["羁绊天梯", "对冲基金", "升级咯！", "花到上头", "存心失利"] {
                            let active = self.board.active_augments.iter().any(|a| a == quick_aug);
                            let btn = if active {
                                ui.button(format!("✓ {quick_aug}")).primary().small()
                            } else {
                                ui.button(quick_aug).outline().small()
                            };
                            if btn.clicked() {
                                toggle_aug = Some(quick_aug.to_string());
                            }
                        }
                        let smeech_on = self.board.active_special_quest.contains("史密奇")
                            || self.board.base_intent.target_carry.as_deref() == Some("史密奇");
                        if (if smeech_on {
                            ui.button("✓ 👑解锁史密奇规划").primary().small()
                        } else {
                            ui.button("👑测试解锁史密奇").outline().small()
                        })
                        .clicked()
                        {
                            toggle_special_smeech = true;
                        }
                        for enc in &self.kb.season_rules.xp_rules.season_encounters {
                            let active = self.board.active_xp_encounters.contains(&enc.id);
                            if (if active {
                                ui.button(format!("✓ 🌪️{}", enc.name)).primary().small()
                            } else {
                                ui.button(format!("🌪️{}", enc.name)).outline().small()
                            })
                            .clicked()
                            {
                                toggle_enc = Some(enc.id.clone());
                            }
                        }
                        if ui.button("投机者之刃").outline().small().clicked() {
                            toggle_item = Some("投机者之刃".to_string());
                        }
                        if ui.button("巴德").outline().small().clicked() {
                            toggle_unit = Some("巴德".to_string());
                        }
                        if ui.button("重置沙盘").ghost().small().clicked() {
                            clear_all_modifiers = true;
                        }
                    });
                }
            });
        });

        if toggle_sandbox_drawer {
            self.econ_sandbox_expanded = !self.econ_sandbox_expanded;
        }
        let mut need_recompute = false;
        if let Some(sc) = new_scenario {
            self.econ_scenario = sc;
            need_recompute = true;
        }
        if let Some(exact_s) = set_streak_exact {
            self.board.streak_count = exact_s;
            need_recompute = true;
        }
        if streak_delta != 0 {
            self.board.streak_count = (self.board.streak_count + streak_delta).clamp(-15, 15);
            need_recompute = true;
        }
        if let Some(st_m) = set_stage_manual {
            self.board.stage = st_m.to_string();
            need_recompute = true;
        }
        if level_delta != 0 {
            let max_l = self.kb.season_rules.xp_rules.max_level;
            self.board.level = (self.board.level as i32 + level_delta).clamp(2, max_l as i32) as u8;
            if self.board.level < max_l {
                self.board.xp_to_next_level_gold =
                    self.kb.level_xp_threshold(self.board.level + 1);
            } else {
                self.board.xp_to_next_level_gold = 0;
            }
            need_recompute = true;
        }
        if xp_rem_delta != 0 {
            let max_l = self.kb.season_rules.xp_rules.max_level;
            let req = if self.board.level < max_l {
                self.kb.level_xp_threshold(self.board.level + 1)
            } else {
                0
            };
            self.board.xp_to_next_level_gold =
                (self.board.xp_to_next_level_gold + xp_rem_delta).clamp(0, req);
            need_recompute = true;
        }
        if gold_delta != 0 {
            self.board.gold = (self.board.gold + gold_delta).clamp(0, 250);
            need_recompute = true;
        }
        if hp_delta != 0 {
            self.board.hp = (self.board.hp + hp_delta).clamp(1, 100);
            self.board.record_current_stage_hp();
            need_recompute = true;
        }
        if let Some(aug) = toggle_aug {
            if let Some(pos) = self.board.active_augments.iter().position(|x| x == &aug) {
                self.board.active_augments.remove(pos);
            } else {
                self.board.active_augments.push(aug);
            }
            need_recompute = true;
        }
        if toggle_special_smeech {
            if self.board.active_special_quest.contains("史密奇") {
                self.board.active_special_quest.clear();
            } else {
                self.board.active_special_quest = "史密奇".to_string();
            }
            need_recompute = true;
        }
        if let Some(enc_id) = toggle_enc {
            if let Some(pos) = self
                .board
                .active_xp_encounters
                .iter()
                .position(|x| x == &enc_id)
            {
                self.board.active_xp_encounters.remove(pos);
            } else {
                self.board.active_xp_encounters.push(enc_id);
            }
            need_recompute = true;
        }
        if let Some(it) = toggle_item {
            if let Some(pos) = self.board.active_econ_items.iter().position(|x| x == &it) {
                self.board.active_econ_items.remove(pos);
            } else {
                self.board.active_econ_items.push(it);
            }
            need_recompute = true;
        }
        if let Some(un) = toggle_unit {
            if let Some(pos) = self.board.active_econ_units.iter().position(|x| x == &un) {
                self.board.active_econ_units.remove(pos);
            } else {
                self.board.active_econ_units.push(un);
            }
            need_recompute = true;
        }
        if clear_all_modifiers {
            self.board.clear_match_ephemeral_state();
            self.econ_scenario = StreakScenario::CurrentMomentum;
            need_recompute = true;
        }
        if need_recompute {
            self.recompute_local(None);
        }
    }

    // ----------------------- Tab 3: OP.GG + Blitz 双擎推荐阵容馆 ([融合 / OP.GG / Blitz] 三态筛选) -----------------------
    fn render_tab_opgg_gallery(&mut self, ui: &mut Ui<'_>) {
        let mut jump_to_sync_tab = false;
        let mut trigger_sync_blitz_now = false;
        let mut deck_to_lock: Option<OpggMetaDeck> = None;

        let merged_cnt = self.kb.opgg_decks.len();
        let opgg_cnt = self.kb.opgg_raw_decks.len();
        let blitz_cnt = self.kb.blitz_raw_decks.len();
        let dual_auth_cnt = self
            .kb
            .opgg_decks
            .iter()
            .filter(|d| d.source == "OP.GG+Blitz")
            .count();

        let active_list: Vec<OpggMetaDeck> = match self.gallery_source_filter {
            1 => self.kb.opgg_raw_decks.clone(),
            2 => self.kb.blitz_raw_decks.clone(),
            _ => self.kb.opgg_decks.clone(),
        };
        let locked_id = self.board.base_intent.committed_deck_id.clone();

        ui.column().w_fill().gap(14).pb(24).children(|ui| {
            ui.container(
                Style::column()
                    .w_fill()
                    .p(14)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().gap(14).items_center().children(|ui| {
                    ui.icon(IconName::Lightbulb)
                        .size(20)
                        .text_color(Color::hex(0xfbbf24));
                    ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                        ui.row().items_center().gap(8).children(|ui| {
                            ui.text("OP.GG + Blitz 双擎百万场阵容库（公式仅作参考，实战结合来牌爆装动态摇摆）")
                                .font_bold();
                            ui.badge(format_args!("融合池 {} 套", merged_cnt)).primary();
                            if dual_auth_cnt > 0 {
                                ui.badge(format_args!("🔥 双源同核认证 {} 套", dual_auth_cnt))
                                    .success();
                            }
                        });
                        ui.text("OP.GG 提供头部精选阵容与阵容码，Blitz (PLATINUM+ 全量样本) 补齐 45+ 套细分赌狗阵、英雄专属强化阵、选秀散件顺位与慢 D 节奏。")
                            .w_fill()
                            .text_sm()
                            .muted();
                    });

                    ui.container(Style::row().w(270)).children(|ui| {
                        ui.text_input(&mut self.deck_search_query)
                            .icon(IconName::Search)
                            .clearable()
                            .placeholder("搜弈子/羁绊/慢D/专属 (如: 艾希 / 慢D)");
                    });
                });

                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.segmented(&mut self.gallery_source_filter)
                        .children(|g| {
                            g.item(0, format!("🔥 双擎智能融合 ({merged_cnt})"));
                            g.item(1, format!("🟦 OP.GG 精选 ({opgg_cnt})"));
                            g.item(2, format!("⚡ Blitz 全量 ({blitz_cnt})"));
                        });
                    ui.spacer();
                    if blitz_cnt == 0
                        && ui
                            .button("⚡ 立即拉取 Blitz 全量阵容")
                            .icon(IconName::Sync)
                            .primary()
                            .small()
                            .disabled(self.busy)
                            .clicked()
                    {
                        trigger_sync_blitz_now = true;
                    }
                });
            });

            let query = self.deck_search_query.trim().to_lowercase();
            let mut shown_count = 0usize;

            for (idx, dk) in active_list.iter().enumerate() {
                if !query.is_empty() {
                    let hit_name = dk.name_cn.to_lowercase().contains(&query)
                        || dk.op_tier.to_lowercase().contains(&query)
                        || dk.source.to_lowercase().contains(&query);
                    let hit_unit = dk
                        .final_units
                        .iter()
                        .any(|u| u.name.to_lowercase().contains(&query));
                    let hit_tag = dk
                        .playstyle_tags
                        .iter()
                        .chain(dk.anchor_augments.iter())
                        .any(|t| t.to_lowercase().contains(&query));
                    if !hit_name && !hit_unit && !hit_tag {
                        continue;
                    }
                }
                shown_count += 1;

                let is_op = dk.op_tier.eq_ignore_ascii_case("OP");
                let is_dual = dk.source == "OP.GG+Blitz";
                let tier_grad = if is_op {
                    Gradient::linear(135.0, Color::hex(0xf59e0b), Color::hex(0xd97706))
                } else {
                    Gradient::linear(135.0, Color::hex(0x0ea5e9), Color::hex(0x2563eb))
                };
                let card_border = if is_dual {
                    Color::hex(0x38bdf8).alpha(0.55)
                } else if is_op {
                    Color::hex(0xf59e0b).alpha(0.42)
                } else {
                    Color::hex(0x1e2f4a)
                };

                ui.key(("dual_deck_card", self.gallery_source_filter * 1000 + idx), |ui| {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(16)
                            .gap(11)
                            .bg(Color::hex(0x0d1524))
                            .border(1, card_border)
                            .rounded(18),
                    )
                    .children(|ui| {
                        ui.flow().w_fill().items_center().gap(8).children(|ui| {
                            ui.container(
                                Style::row()
                                    .min_w(42)
                                    .px(9)
                                    .py(4)
                                    .center()
                                    .bg(Color::hex(0xf59e0b))
                                    .bg_gradient(tier_grad)
                                    .rounded(7),
                            )
                            .children(|ui| {
                                ui.text(&dk.op_tier)
                                    .text_sm()
                                    .font_bold()
                                    .text_color(Color::hex(0xffffff));
                            });

                            ui.text(format_args!("#{} {}", idx + 1, dk.name_cn))
                                .text_size(15.5)
                                .font_bold();

                            if dk.source == "OP.GG+Blitz" {
                                ui.badge("🔥 OP.GG+Blitz 双源认证").warning();
                            } else if dk.source == "Blitz" {
                                ui.badge("⚡ Blitz").primary();
                            } else {
                                ui.badge("🟦 OP.GG");
                            }

                            ui.badge(format_args!("均排 {:.2}", dk.avg_placement)).primary();
                            ui.badge(format_args!("大成 {:.2}", dk.full_cap_avg_placement))
                                .success();
                            ui.badge(format_args!("吃鸡 {:.1}%", dk.win_rate_pct));
                            ui.badge(format_args!("前四 {:.1}%", dk.top4_rate_pct));

                            for ptag in dk.playstyle_tags.iter().take(2) {
                                ui.badge(ptag);
                            }

                            ui.spacer();

                            let is_locked = locked_id.as_deref() == Some(dk.id.as_str());
                            if is_locked {
                                ui.badge("✓ 本局已锁主线").success();
                            } else if ui
                                .button("拍板设为本局主线")
                                .outline()
                                .small()
                                .clicked()
                            {
                                deck_to_lock = Some(dk.clone());
                            }

                            if !dk.team_code.is_empty()
                                && ui
                                    .button("复制阵容码")
                                    .icon(IconName::Copy)
                                    .primary()
                                    .small()
                                    .clicked()
                            {
                                ui.copy_text(&dk.team_code);
                                self.status_banner = format!(
                                    "已复制【{}】官方阵容规划码，可在云顶客户端阵容规划器直接粘贴！",
                                    dk.name_cn
                                );
                            }
                        });

                        // Blitz 独门战术情报栏（选秀/野怪刚需散件优先级 + 专属海克斯 + 吃分胜负手）
                        if !dk.carousel_priority.is_empty()
                            || !dk.anchor_augments.is_empty()
                            || !dk.play_condition_hint.is_empty()
                        {
                            ui.flow().w_fill().items_center().gap(10).children(|ui| {
                                if !dk.carousel_priority.is_empty() {
                                    ui.row().items_center().gap(4).children(|ui| {
                                        ui.text("🎠 开局/选秀刚需散件：")
                                            .text_size(11.5)
                                            .text_color(Color::hex(0x94a3b8));
                                        for (pi, comp) in dk.carousel_priority.iter().take(3).enumerate() {
                                            if pi > 0 {
                                                ui.text(">").text_size(11.0).muted();
                                            }
                                            if let Some(ibmp) = self.item_bitmaps.get(comp) {
                                                ui.image(ibmp).size(16, 16).alt(comp).tooltip(comp);
                                            }
                                            ui.text(comp)
                                                .text_size(11.5)
                                                .font_medium()
                                                .text_color(Color::hex(0xfde68a));
                                        }
                                    });
                                }
                                if !dk.anchor_augments.is_empty() {
                                    ui.text(format_args!(
                                        "✨ 核心符文：{}",
                                        dk.anchor_augments.join(" / ")
                                    ))
                                    .text_size(11.5)
                                    .font_medium()
                                    .text_color(Color::hex(0xc084fc));
                                }
                                if !dk.play_condition_hint.is_empty() {
                                    ui.text(format_args!("🎯 {}", dk.play_condition_hint))
                                        .text_size(11.5)
                                        .font_medium()
                                        .text_color(Color::hex(0x4ade80));
                                }
                            });
                        }

                        ui.flow().w_fill().gap(10).children(|ui| {
                            for u in &dk.final_units {
                                draw_unit_build_tile(
                                    ui,
                                    &self.champ_bitmaps,
                                    &self.item_bitmaps,
                                    &self.kb,
                                    u,
                                );
                            }
                        });

                        if !dk.early_units.is_empty() || !dk.middle_units.is_empty() {
                            ui.container(
                                Style::row()
                                    .w_fill()
                                    .px(12)
                                    .py(8)
                                    .gap(10)
                                    .items_center()
                                    .bg(Color::hex(0x090f1c))
                                    .border(1, Color::hex(0x17253b))
                                    .rounded(9),
                            )
                            .children(|ui| {
                                if !dk.early_units.is_empty() {
                                    ui.badge("Lv.5 前期过渡");
                                    for eu in &dk.early_units {
                                        draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, eu, 24);
                                    }
                                }
                                if !dk.early_units.is_empty() && !dk.middle_units.is_empty() {
                                    ui.container(Style::default().w(1).h(20).bg(Color::hex(0x233554)));
                                }
                                if !dk.middle_units.is_empty() {
                                    ui.badge("Lv.7 中期锁血");
                                    for mu in &dk.middle_units {
                                        draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, mu, 24);
                                    }
                                }
                            });
                        }
                    });
                });
            }

            if shown_count == 0 {
                ui.empty("当前筛选条件下暂无匹配的参考阵容")
                    .icon(IconName::Search)
                    .description("可切换上方 [双擎融合 / OP.GG / Blitz] 标签，或前往「5. 版本与数据同步」一键拉取最新双源排位阵容。");
                ui.row().center().children(|ui| {
                    if ui
                        .button("前往「5. 版本与数据同步」专舱")
                        .icon(IconName::Sync)
                        .primary()
                        .clicked()
                    {
                        jump_to_sync_tab = true;
                    }
                });
            }
        });

        if let Some(dk) = deck_to_lock {
            self.apply_deck_as_locked_mainline(&dk);
        }
        if trigger_sync_blitz_now {
            self.spawn_sync_blitz_realtime();
        }
        if jump_to_sync_tab {
            self.active_tab = 4;
        }
    }

    // ----------------------- Tab 4: 棋子数值检索、真彩推荐神装 & 多羁绊强度对比实验台 -----------------------
    fn render_tab_unit_compare(&mut self, ui: &mut Ui<'_>) {
        if self.kb.champions.is_empty() {
            let mut go_sync = false;
            ui.column().w_fill().p(24).gap(12).items_center().children(|ui| {
                ui.empty("当前选中的大版本尚未同步本地棋子库")
                    .icon(IconName::Download)
                    .description("请先前往「5. 版本与数据同步」一键同步当前大版本的弈子三维、羁绊与头像贴图。");
                if ui
                    .button("前往「5. 版本与数据同步」同步棋子")
                    .icon(IconName::Sync)
                    .primary()
                    .clicked()
                {
                    go_sync = true;
                }
            });
            if go_sync {
                self.active_tab = 4;
            }
            return;
        }

        self.ensure_valid_compare_pair();

        let mut picked_for_a: Option<String> = None;
        let mut picked_for_b: Option<String> = None;
        let mut fetch_opgg_for: Option<String> = None;
        let mut swap_ab = false;

        ui.column().w_fill().gap(14).pb(28).children(|ui| {
            // ==================== 上半区：棋子极速搜索、费用过滤 & 一键选入 A/B 图鉴舱 ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(14)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.container(Style::row().w(240)).children(|ui| {
                        ui.text_input(&mut self.unit_search_query)
                            .icon(IconName::Search)
                            .clearable()
                            .placeholder("搜棋子 / 羁绊 / 定位 (如: 烬 / 法师 / 坦克)");
                    });

                    // 费用快捷筛选胶囊 (0=全部, 1, 2, 3, 4, 5, 7)
                    for (cost_val, lbl) in [
                        (0u8, "全部"),
                        (1, "1费"),
                        (2, "2费"),
                        (3, "3费"),
                        (4, "4费"),
                        (5, "5费"),
                        (7, "7费"),
                    ] {
                        if cost_val == 7 && !self.kb.champions.iter().any(|c| c.cost >= 7) {
                            continue;
                        }
                        let active = self.unit_cost_filter == cost_val;
                        let btn = if active {
                            ui.button(lbl).primary().small()
                        } else {
                            ui.button(lbl).outline().small()
                        };
                        if btn.clicked() {
                            self.unit_cost_filter = cost_val;
                        }
                    }

                    ui.spacer();

                    ui.text("点击头像选入:").text_sm().muted();
                    let slot_a_btn = if self.compare_target_slot == 0 {
                        ui.button("左侧 · 棋子A").primary().small()
                    } else {
                        ui.button("左侧 · 棋子A").outline().small()
                    };
                    if slot_a_btn.clicked() {
                        self.compare_target_slot = 0;
                    }
                    let slot_b_btn = if self.compare_target_slot == 1 {
                        ui.button("右侧 · 棋子B").primary().small()
                    } else {
                        ui.button("右侧 · 棋子B").outline().small()
                    };
                    if slot_b_btn.clicked() {
                        self.compare_target_slot = 1;
                    }

                    if ui
                        .button("互换 A/B")
                        .icon(IconName::Refresh)
                        .ghost()
                        .small()
                        .clicked()
                    {
                        swap_ab = true;
                    }
                });

                // 匹配棋子横向流式图鉴（默认无搜索无筛选时展示不超过 28 张或全部可滚动流式网格，加搜索/按费用筛选秒定位）
                let q = self.unit_search_query.trim().to_lowercase();
                let filtered: Vec<_> = self
                    .kb
                    .champions
                    .iter()
                    .filter(|c| {
                        if self.unit_cost_filter > 0 && c.cost != self.unit_cost_filter {
                            return false;
                        }
                        if q.is_empty() {
                            return true;
                        }
                        c.name.to_lowercase().contains(&q)
                            || c.role.to_lowercase().contains(&q)
                            || c.traits.iter().any(|t| t.to_lowercase().contains(&q))
                    })
                    .collect();

                let max_display = if q.is_empty() && self.unit_cost_filter == 0 {
                    24usize
                } else {
                    filtered.len()
                };

                ui.flow().w_fill().gap(8).children(|ui| {
                    for (idx, ch) in filtered.iter().take(max_display).enumerate() {
                        let is_a = ch.name == self.cmp_unit_a;
                        let is_b = ch.name == self.cmp_unit_b;
                        let c_col = cost_border_color(ch.cost);
                        let card_border = if is_a {
                            Color::hex(0x38bdf8)
                        } else if is_b {
                            Color::hex(0xf59e0b)
                        } else {
                            c_col.alpha(0.45)
                        };
                        let card_bg = if is_a {
                            Color::hex(0x102642)
                        } else if is_b {
                            Color::hex(0x2b1f0e)
                        } else {
                            Color::hex(0x09101d)
                        };

                        ui.key(("cmp_gallery", idx), |ui| {
                            let (_, tile_resp) = ui
                                .container(
                                    Style::column()
                                        .w(88)
                                        .p(6)
                                        .gap(4)
                                        .items_center()
                                        .bg(card_bg)
                                        .border(if is_a || is_b { 2 } else { 1 }, card_border)
                                        .rounded(9),
                                )
                                .children_with_response(|ui| {
                                    ui.container(Style::stack()).children(|ui| {
                                        draw_champ_avatar(
                                            ui,
                                            &self.champ_bitmaps,
                                            &self.kb,
                                            &ch.name,
                                            38,
                                        );
                                        if is_a || is_b {
                                            let tag = if is_a && is_b {
                                                "A/B"
                                            } else if is_a {
                                                "A"
                                            } else {
                                                "B"
                                            };
                                            let tag_bg = if is_a {
                                                Color::hex(0x0284c7)
                                            } else {
                                                Color::hex(0xd97706)
                                            };
                                            ui.container(
                                                Style::row()
                                                    .absolute()
                                                    .top(-4)
                                                    .right(-6)
                                                    .px(4)
                                                    .py(1)
                                                    .bg(tag_bg)
                                                    .rounded(4),
                                            )
                                            .children(|ui| {
                                                ui.text(tag)
                                                    .text_size(9.5)
                                                    .font_bold()
                                                    .text_color(Color::hex(0xffffff));
                                            });
                                        }
                                    });

                                    ui.text(&ch.name).text_size(11.5).font_bold();
                                    ui.text(format_args!(
                                        "{}费·{}",
                                        ch.cost,
                                        ch.traits.first().map(|s| s.as_str()).unwrap_or("")
                                    ))
                                    .text_size(10.0)
                                    .text_color(c_col);

                                    ui.row().gap(3).children(|ui| {
                                        if ui.button("A").ghost().small().clicked() {
                                            picked_for_a = Some(ch.name.clone());
                                        }
                                        if ui.button("B").ghost().small().clicked() {
                                            picked_for_b = Some(ch.name.clone());
                                        }
                                    });
                                });

                            if tile_resp.clicked() && picked_for_a.is_none() && picked_for_b.is_none()
                            {
                                if self.compare_target_slot == 0 {
                                    picked_for_a = Some(ch.name.clone());
                                } else {
                                    picked_for_b = Some(ch.name.clone());
                                }
                            }
                        });
                    }
                });

                if filtered.len() > max_display {
                    ui.text(format_args!(
                        "当前共 {} 名弈子（已展示前 {} 名，点击上方【1费~7费】或输入名字/羁绊即可筛选查看全部弈子）",
                        filtered.len(),
                        max_display
                    ))
                    .text_size(11.0)
                    .muted();
                }
            });

            // ==================== 控制条：是否穿戴各自推荐 3 神装参与强度推演 ====================
            ui.container(
                Style::row()
                    .w_fill()
                    .px(14)
                    .py(10)
                    .items_center()
                    .bg(Color::hex(0x0b1322))
                    .border(1, Color::hex(0x1c2d48))
                    .rounded(10),
            )
            .children(|ui| {
                ui.switch(
                    &mut self.compare_equip_bis,
                    "穿戴各自【推荐核心 3 神装】参与强度与 1v1 击穿推演（关闭则对比裸装纯面板 + 所选羁绊层数强度）",
                );
            });

            // 预计算双方推荐装备与实时强度快照
            let prof_a = self
                .online_item_cache
                .get(&self.cmp_unit_a)
                .cloned()
                .unwrap_or_else(|| UnitCompareEngine::recommend_items_local(&self.kb, &self.cmp_unit_a));
            let prof_b = self
                .online_item_cache
                .get(&self.cmp_unit_b)
                .cloned()
                .unwrap_or_else(|| UnitCompareEngine::recommend_items_local(&self.kb, &self.cmp_unit_b));

            let items_a: Vec<String> = if self.compare_equip_bis {
                prof_a.core_items.clone()
            } else {
                Vec::new()
            };
            let items_b: Vec<String> = if self.compare_equip_bis {
                prof_b.core_items.clone()
            } else {
                Vec::new()
            };

            let snap_a_opt = UnitCompareEngine::evaluate_unit(
                &self.kb,
                &self.cmp_unit_a,
                self.cmp_star_a,
                &self.cmp_traits_a,
                &items_a,
            );
            let snap_b_opt = UnitCompareEngine::evaluate_unit(
                &self.kb,
                &self.cmp_unit_b,
                self.cmp_star_b,
                &self.cmp_traits_b,
                &items_b,
            );

            // ==================== 中段：左右双栏棋子详情、推荐神装 & 羁绊层数配置舱 ====================
            let mut new_star_a = self.cmp_star_a;
            let mut new_star_b = self.cmp_star_b;
            let mut trait_updates_a: Vec<(String, u8)> = Vec::new();
            let mut trait_updates_b: Vec<(String, u8)> = Vec::new();

            ui.row().w_fill().gap(14).items_start().children(|ui| {
                if let Some(snap_a) = &snap_a_opt {
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        Self::render_single_unit_compare_card(
                            ui,
                            "棋子 A (左侧蓝方)",
                            Color::hex(0x38bdf8),
                            &self.kb,
                            &self.champ_bitmaps,
                            &self.item_bitmaps,
                            snap_a,
                            &prof_a,
                            &self.cmp_traits_a,
                            self.compare_equip_bis,
                            self.busy,
                            &mut new_star_a,
                            &mut trait_updates_a,
                            &mut fetch_opgg_for,
                        );
                    });
                }

                if let Some(snap_b) = &snap_b_opt {
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        Self::render_single_unit_compare_card(
                            ui,
                            "棋子 B (右侧金方)",
                            Color::hex(0xf59e0b),
                            &self.kb,
                            &self.champ_bitmaps,
                            &self.item_bitmaps,
                            snap_b,
                            &prof_b,
                            &self.cmp_traits_b,
                            self.compare_equip_bis,
                            self.busy,
                            &mut new_star_b,
                            &mut trait_updates_b,
                            &mut fetch_opgg_for,
                        );
                    });
                }
            });

            self.cmp_star_a = new_star_a;
            self.cmp_star_b = new_star_b;
            for (k, v) in trait_updates_a {
                self.cmp_traits_a.insert(k, v);
            }
            for (k, v) in trait_updates_b {
                self.cmp_traits_b.insert(k, v);
            }

            // ==================== 底部：第一性原理五维横向双色对比条 & 1v1 击穿结论舱 ====================
            if let (Some(sa), Some(sb)) = (&snap_a_opt, &snap_b_opt) {
                let rep = UnitCompareEngine::compare_units(sa, sb);
                let col_a = Color::hex(0x38bdf8);
                let col_b = Color::hex(0xf59e0b);

                ui.container(
                    Style::column()
                        .w_fill()
                        .p(18)
                        .gap(12)
                        .bg(Color::hex(0x0d1524))
                        .border(1, Color::hex(0x28436b))
                        .rounded(18),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.icon(IconName::Sparkle).size(20).text_color(Color::hex(0x4ade80));
                        ui.heading(&rep.duel_winner_headline);
                        ui.spacer();
                        ui.badge(format_args!(
                            "1v1 击穿耗时: {}→{} {:.1}s  |  {}→{} {:.1}s",
                            sa.name,
                            sb.name,
                            rep.ttk_a_kills_b_sec,
                            sb.name,
                            sa.name,
                            rep.ttk_b_kills_a_sec
                        ))
                        .primary();
                    });

                    ui.text(&rep.tactical_takeaway)
                        .w_fill()
                        .text_sm()
                        .text_color(Color::hex(0xe2e8f0));

                    ui.separator();

                    // 五大核心实战指标双色对冲可视化条
                    let cast_speed_a = 10.0 / sa.first_cast_sec.max(0.5);
                    let cast_speed_b = 10.0 / sb.first_cast_sec.max(0.5);

                    let metrics: [(&str, f32, f32, String, String, bool); 5] = [
                        (
                            "① 最终最大生命值 (HP)",
                            sa.final_hp,
                            sb.final_hp,
                            format!("{:.0}", sa.final_hp),
                            format!("{:.0}", sb.final_hp),
                            false,
                        ),
                        (
                            "② 综合有效坦度 (EHP · 含双抗/减伤/护盾)",
                            sa.avg_ehp,
                            sb.avg_ehp,
                            format!("{:.0}", sa.avg_ehp),
                            format!("{:.0}", sb.avg_ehp),
                            false,
                        ),
                        (
                            "③ 持续循环秒伤 (DPS · 普攻+技能折算)",
                            sa.cycle_dps,
                            sb.cycle_dps,
                            format!("{:.0}/s", sa.cycle_dps),
                            format!("{:.0}/s", sb.cycle_dps),
                            false,
                        ),
                        (
                            "④ 首发技能启动速度 (耗时越短越快)",
                            cast_speed_a,
                            cast_speed_b,
                            format!("{:.1}s 启动", sa.first_cast_sec),
                            format!("{:.1}s 启动", sb.first_cast_sec),
                            true,
                        ),
                        (
                            "⑤ 第一性原理综合战力指数 (坦度×输出)",
                            sa.combat_power,
                            sb.combat_power,
                            format!("{:.0}", sa.combat_power),
                            format!("{:.0}", sb.combat_power),
                            false,
                        ),
                    ];

                    for (title, va, vb, txt_a, txt_b, is_speed) in metrics {
                        let sum = (va + vb).max(1.0);
                        let ratio_a = (va / sum).clamp(0.06, 0.94);
                        let lead_txt = if (va - vb).abs() < 0.01 * vb.max(1.0) {
                            "基本持平".to_string()
                        } else if va > vb {
                            let pct = if is_speed {
                                ((sb.first_cast_sec - sa.first_cast_sec)
                                    / sb.first_cast_sec.max(0.1))
                                    * 100.0
                            } else {
                                ((va - vb) / vb.max(1.0)) * 100.0
                            };
                            format!("{} 领先 +{pct:.1}%", sa.name)
                        } else {
                            let pct = if is_speed {
                                ((sa.first_cast_sec - sb.first_cast_sec)
                                    / sa.first_cast_sec.max(0.1))
                                    * 100.0
                            } else {
                                ((vb - va) / va.max(1.0)) * 100.0
                            };
                            format!("{} 领先 +{pct:.1}%", sb.name)
                        };

                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.row().w_fill().items_center().children(|ui| {
                                ui.text(format_args!("{}★{} · {}", sa.star, sa.name, txt_a))
                                    .text_size(12.0)
                                    .font_bold()
                                    .text_color(col_a);
                                ui.spacer();
                                ui.text(format_args!("{title}  ({lead_txt})"))
                                    .text_size(12.0)
                                    .font_medium();
                                ui.spacer();
                                ui.text(format_args!("{} · {}★{}", txt_b, sb.star, sb.name))
                                    .text_size(12.0)
                                    .font_bold()
                                    .text_color(col_b);
                            });

                            ui.row().w_fill().h(10).gap(4).children(|ui| {
                                ui.container(
                                    Style::default()
                                        .w(Sizing::Grow(ratio_a))
                                        .h(10)
                                        .bg(col_a)
                                        .rounded(5),
                                );
                                ui.container(
                                    Style::default()
                                        .w(Sizing::Grow((1.0 - ratio_a).max(0.06)))
                                        .h(10)
                                        .bg(col_b)
                                        .rounded(5),
                                );
                            });
                        });
                    }
                });
            }
        });

        if swap_ab {
            std::mem::swap(&mut self.cmp_unit_a, &mut self.cmp_unit_b);
            std::mem::swap(&mut self.cmp_star_a, &mut self.cmp_star_b);
            std::mem::swap(&mut self.cmp_traits_a, &mut self.cmp_traits_b);
        }
        if let Some(na) = picked_for_a {
            self.select_compare_unit(0, na);
        }
        if let Some(nb) = picked_for_b {
            self.select_compare_unit(1, nb);
        }
        if let Some(ch_name) = fetch_opgg_for {
            self.spawn_fetch_single_champ_opgg_build(ch_name);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_single_unit_compare_card(
        ui: &mut Ui<'_>,
        slot_title: &str,
        theme_col: Color,
        kb: &KnowledgeBase,
        champ_bitmaps: &BTreeMap<String, Bitmap>,
        item_bitmaps: &BTreeMap<String, Bitmap>,
        snap: &crate::unit_compare::UnitSimSnapshot,
        rec_items: &RecommendedItemProfile,
        cur_traits: &BTreeMap<String, u8>,
        equip_enabled: bool,
        busy: bool,
        star_out: &mut u8,
        trait_updates: &mut Vec<(String, u8)>,
        fetch_opgg_for: &mut Option<String>,
    ) {
        let champ_opt = kb.get_champion(&snap.name);

        ui.container(
            Style::column()
                .w_fill()
                .p(16)
                .gap(12)
                .bg(Color::hex(0x0d1524))
                .border(1, theme_col.alpha(0.55))
                .rounded(18),
        )
        .children(|ui| {
            // 1. 头部：槽位名 + 头像 + 费用/定位 + 1★/2★/3★ 星级切换
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                draw_champ_avatar(ui, champ_bitmaps, kb, &snap.name, 48);
                ui.column().gap(2).children(|ui| {
                    ui.row().items_center().gap(6).children(|ui| {
                        ui.text(slot_title)
                            .text_size(11.0)
                            .font_bold()
                            .text_color(theme_col);
                        ui.badge(format_args!("{}费", snap.cost));
                        ui.badge(&snap.role);
                        ui.badge(format_args!("射程 {}", snap.range));
                    });
                    ui.text(format_args!("{}★ {}", snap.star, snap.name))
                        .text_size(17.0)
                        .font_bold();
                });

                ui.spacer();

                for s in [1u8, 2, 3] {
                    let lbl = format!("{s}★");
                    let btn = if *star_out == s {
                        ui.button(lbl).primary().small()
                    } else {
                        ui.button(lbl).outline().small()
                    };
                    if btn.clicked() {
                        *star_out = s;
                    }
                }
            });

            // 2. 推荐装备区（核心三件套真彩图标 + 备选替代装 + 单卡 OP.GG 在线查询按钮）
            ui.container(
                Style::column()
                    .w_fill()
                    .p(10)
                    .gap(7)
                    .bg(Color::hex(0x08101d))
                    .border(1, Color::hex(0x1a2b46))
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    ui.text("推荐核心神装").text_size(12.0).font_bold();
                    ui.badge(&rec_items.source_badge).primary();
                    ui.spacer();
                    if ui
                        .button("查OP.GG单卡榜")
                        .icon(IconName::Sync)
                        .ghost()
                        .small()
                        .disabled(busy)
                        .tooltip("实时向 OP.GG 查询该英雄百万场排位最高胜率三件套")
                        .clicked()
                    {
                        *fetch_opgg_for = Some(snap.name.clone());
                    }
                });

                ui.flow().w_fill().gap(6).children(|ui| {
                    for it_name in &rec_items.core_items {
                        Self::draw_item_pill(ui, kb, item_bitmaps, it_name, true, equip_enabled);
                    }
                });

                if !rec_items.alt_items.is_empty() {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("备选平替:").text_size(11.0).muted();
                        for alt_name in &rec_items.alt_items {
                            Self::draw_item_pill(ui, kb, item_bitmaps, alt_name, false, false);
                        }
                    });
                }
            });

            // 3. 羁绊层数点选调节器（自由选择该棋子在几羁绊下参与对比！）
            ui.container(
                Style::column()
                    .w_fill()
                    .p(10)
                    .gap(8)
                    .bg(Color::hex(0x08101d))
                    .border(1, Color::hex(0x1a2b46))
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    ui.text("激活羁绊层数调节 (点选档位实时重算强度)")
                        .text_size(12.0)
                        .font_bold();
                });

                if let Some(ch) = champ_opt {
                    for tname in &ch.traits {
                        let spec = UnitCompareEngine::parse_trait_spec(kb, tname);
                        let sel_tier = cur_traits.get(tname).copied().unwrap_or(0);

                        ui.column().w_fill().gap(3).children(|ui| {
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text(format_args!("【{tname}】"))
                                    .text_size(12.5)
                                    .font_bold()
                                    .text_color(theme_col)
                                    .tooltip(&spec.clean_overview);

                                ui.spacer();

                                for &tier_n in &spec.tiers {
                                    let lbl = if tier_n == 0 {
                                        "0 未开".to_string()
                                    } else {
                                        format!("{tier_n}羁绊")
                                    };
                                    let btn = if sel_tier == tier_n {
                                        ui.button(lbl).primary().small()
                                    } else {
                                        ui.button(lbl).outline().small()
                                    };
                                    if btn.clicked() {
                                        trait_updates.push((tname.clone(), tier_n));
                                    }
                                }
                            });

                            if sel_tier > 0
                                && let Some(snip) = spec.tier_snippets.get(&sel_tier)
                            {
                                let bonus_tag = spec
                                    .tier_bonuses
                                    .get(&sel_tier)
                                    .map(|b| b.summary_tags())
                                    .unwrap_or_default();
                                ui.text(format_args!("  ↳ ({sel_tier}) {snip}  [折算: {bonus_tag}]"))
                                    .w_fill()
                                    .text_size(11.0)
                                    .text_color(Color::hex(0x93c5fd));
                            }
                        });
                    }
                }
            });

            // 4. 原始三维 & 叠加羁绊(+神装)后最终面板表 + 技能详情
            ui.container(
                Style::column()
                    .w_fill()
                    .p(10)
                    .gap(5)
                    .bg(Color::hex(0x08101d))
                    .border(1, Color::hex(0x1a2b46))
                    .rounded(14),
            )
            .children(|ui| {
                if let Some(ch) = champ_opt {
                    ui.text(format_args!(
                        "原始 1★/2★/3★ 血量: {:.0} / {:.0} / {:.0}   |   原始攻击: {:.0} / {:.0} / {:.0}",
                        ch.hp_by_star[0],
                        ch.hp_by_star[1],
                        ch.hp_by_star[2],
                        ch.ad_by_star[0],
                        ch.ad_by_star[1],
                        ch.ad_by_star[2],
                    ))
                    .w_fill()
                    .text_size(11.0)
                    .muted();
                }

                ui.text(format_args!(
                    "当前增益汇总: {}{}",
                    snap.active_trait_summary,
                    if equip_enabled { " + 推荐3神装" } else { "" }
                ))
                .w_fill()
                .text_size(11.5)
                .text_color(theme_col);

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.column().w(Sizing::Grow(1.0)).gap(3).children(|ui| {
                        ui.text(format_args!(
                            "• 最终生命: {:.0} (+护盾/续航 {:.0})",
                            snap.final_hp, snap.final_shield
                        ))
                        .text_size(12.0);
                        ui.text(format_args!(
                            "• 最终双抗: 护甲 {:.0} / 魔抗 {:.0} (减伤 {:.0}%)",
                            snap.final_armor, snap.final_mr, snap.damage_reduction_pct
                        ))
                        .text_size(12.0);
                        ui.text(format_args!(
                            "• 有效肉度: 物理 {:.0} / 魔法 {:.0}",
                            snap.phys_ehp, snap.magic_ehp
                        ))
                        .text_size(12.0)
                        .font_medium()
                        .text_color(Color::hex(0x4ade80));
                    });

                    ui.column().w(Sizing::Grow(1.0)).gap(3).children(|ui| {
                        ui.text(format_args!(
                            "• 攻击 / 法强: AD {:.0} / AP {:.0} (增伤 +{:.0}%)",
                            snap.final_ad, snap.final_ap, snap.damage_amp_pct
                        ))
                        .text_size(12.0);
                        ui.text(format_args!(
                            "• 攻速 / 蓝条: {:.2}/s | {:.0}/{:.0} ({:.1}s首放 / {:.1}s循环)",
                            snap.final_as,
                            snap.start_mana,
                            snap.max_mana,
                            snap.first_cast_sec,
                            snap.spell_cycle_sec
                        ))
                        .text_size(12.0);
                        ui.text(format_args!(
                            "• 综合秒伤: {:.0}/s (普攻 {:.0}/s + 单次技能 ~{:.0})",
                            snap.cycle_dps, snap.auto_attack_dps, snap.skill_cast_damage
                        ))
                        .text_size(12.0)
                        .font_medium()
                        .text_color(Color::hex(0xfbbf24));
                    });
                });

                ui.separator();

                ui.text(format_args!(
                    "技能【{}】({}): {}",
                    if snap.skill_name.is_empty() { "专属技能" } else { &snap.skill_name },
                    if snap.damage_type == "magic" {
                        "魔法伤害"
                    } else if snap.damage_type == "mixed" {
                        "混合伤害"
                    } else {
                        "物理伤害"
                    },
                    snap.clean_skill_desc
                ))
                .w_fill()
                .text_size(11.5)
                .muted();
            });
        });
    }


    fn draw_item_pill(
        ui: &mut Ui<'_>,
        kb: &KnowledgeBase,
        item_bitmaps: &BTreeMap<String, Bitmap>,
        item_name: &str,
        is_core: bool,
        active_equipped: bool,
    ) {
        let tip = UnitCompareEngine::format_item_tooltip(kb, item_name);
        let border_col = if is_core && active_equipped {
            Color::hex(0xf59e0b).alpha(0.8)
        } else {
            Color::hex(0x283d5e)
        };
        let bg_col = if is_core {
            Color::hex(0x111d33)
        } else {
            Color::hex(0x0b1322)
        };
        let icon_sz = if is_core { 22 } else { 17 };

        ui.container(
            Style::row()
                .px(7)
                .py(4)
                .gap(5)
                .items_center()
                .bg(bg_col)
                .border(1, border_col)
                .rounded(11),
        )
        .children(|ui| {
            if let Some(ibmp) = item_bitmaps.get(item_name) {
                ui.image(ibmp)
                    .size(icon_sz, icon_sz)
                    .alt(item_name)
                    .tooltip(tip.clone());
            }
            ui.text(item_name)
                .text_size(if is_core { 11.5 } else { 10.5 })
                .font_medium()
                .tooltip(tip);
        });
    }

    // ----------------------- Tab 4: 版本切换与数据同步中心 (独立专舱) -----------------------
    fn render_tab_sync_center(&mut self, ui: &mut Ui<'_>) {
        let mut season_to_switch: Option<String> = None;

        let now_ep = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let chess_sync_time = if self.auto_sync_report.last_synced_epoch > 0 {
            let ago = now_ep.saturating_sub(self.auto_sync_report.last_synced_epoch);
            if ago < 60 {
                format!("{ago} 秒前")
            } else if ago < 3600 {
                format!("{} 分钟前", ago / 60)
            } else {
                format!("{} 小时前", ago / 3600)
            }
        } else {
            "使用本地预存档案".to_string()
        };
        let opgg_sync_time = if self.auto_sync_report.last_opgg_synced_epoch > 0 {
            let ago = now_ep.saturating_sub(self.auto_sync_report.last_opgg_synced_epoch);
            if ago < 60 {
                format!("{ago} 秒前")
            } else if ago < 3600 {
                format!("{} 分钟前", ago / 60)
            } else {
                format!("{} 小时前", ago / 3600)
            }
        } else {
            "尚未手动实时拉取 (当前为预存缓存)".to_string()
        };
        let total_sample = self
            .kb
            .opgg_decks
            .first()
            .map(|d| d.total_matches)
            .unwrap_or(self.auto_sync_report.opgg_sample_size);

        ui.column().w_fill().gap(16).pb(24).children(|ui| {
            // ==================== 舱 1：大版本切换 & 当前版本棋子/羁绊/头像独立同步 ====================
            let highlight_chess_card = self.needs_season_chess_sync || self.kb.champions.is_empty();
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(14)
                    .bg(Color::hex(0x0d1524))
                    .border(
                        if highlight_chess_card { 2 } else { 1 },
                        if highlight_chess_card {
                            Color::hex(0xf59e0b).alpha(0.85)
                        } else {
                            Color::hex(0x1e2f4a)
                        },
                    )
                    .rounded(18),
            )
            .children(|ui| {
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Layers)
                        .size(20)
                        .text_color(Color::hex(0xc084fc));
                    ui.heading("大版本（多赛季 / 返场 / 恭喜发财）切换 & 版本棋子库同步");
                    ui.badge(format_args!(
                        "当前激活: {} · {}",
                        self.kb.season_id, self.kb.season_rules.season_name
                    ))
                    .primary();
                    ui.badge(format_args!("补丁 {}", self.kb.version));
                    ui.badge(format_args!("上次同步: {chess_sync_time}"));
                });

                ui.text("切换不同大版本（如排位主赛季、恭喜发财、返场回归赛季或季中归档快照）后，点击下方【同步当前版本棋子、羁绊与头像库】将严格锁定你所选的大版本拉取其专属 5 大国服接口（强制直连免代理），自动补齐缺失头像并重建视觉感知哈希。")
                    .w_fill()
                    .text_sm()
                    .muted();

                // 当前大版本本地知识库资产统计胶囊条
                ui.flow().w_fill().gap(8).children(|ui| {
                    for (lbl, val) in [
                        ("本地弈子数", format!("{} 名", self.kb.champions.len())),
                        ("特质/职业羁绊", format!("{} 项", self.kb.traits.len())),
                        ("装备与转职纹章", format!("{} 件", self.kb.items.len())),
                        (
                            "海克斯强化符文",
                            format!(
                                "{} 枚 (自动提取经验类 {} 枚)",
                                self.kb.augments.len(),
                                self.kb.xp_modifiers.len()
                            ),
                        ),
                        (
                            "版本动态机制规则",
                            format!(
                                "随机羁绊 {} / 棱彩任务 {} / 解锁池 {}",
                                self.kb.season_rules.dynamic_roster_traits.len(),
                                self.kb.season_rules.prismatic_quests.len(),
                                self.kb.season_rules.seven_cost_unlocks.len()
                            ),
                        ),
                        (
                            "已缓存高清贴图",
                            format!(
                                "头像 {} / 装备 {}",
                                self.champ_bitmaps.len(),
                                self.item_bitmaps.len()
                            ),
                        ),
                    ] {
                        ui.container(
                            Style::row()
                                .px(10)
                                .py(6)
                                .gap(6)
                                .items_center()
                                .bg(Color::hex(0x09101d))
                                .border(1, Color::hex(0x1a2a44))
                                .rounded(8),
                        )
                        .children(|ui| {
                            ui.text(lbl).text_sm().muted();
                            ui.text(val)
                                .text_sm()
                                .font_bold()
                                .text_color(Color::hex(0x38bdf8));
                        });
                    }
                });

                if highlight_chess_card {
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(12)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .bg(Color::hex(0xf59e0b).alpha(0.14))
                            .border(1, Color::hex(0xf59e0b).alpha(0.65))
                            .rounded(8),
                    )
                    .children(|ui| {
                        ui.icon(IconName::Info)
                            .size(16)
                            .text_color(Color::hex(0xfbbf24));
                        ui.text(if self.kb.champions.is_empty() {
                            "当前选中的大版本在本地尚未下载棋子数据，请立即点击下方【同步当前版本棋子、羁绊与头像库】！"
                        } else {
                            "你已切换了大版本，建议点击下方【同步当前版本棋子、羁绊与头像库】以校验并拉取该版本最新热补丁棋子与头像。"
                        })
                        .w_fill()
                        .text_sm()
                        .text_color(Color::hex(0xfde68a));
                    });
                }

                ui.flow().w_fill().items_center().gap(10).children(|ui| {
                    if !self.season_options.is_empty() {
                        let mut cur_sid = self.cfg.active_season_id.clone();
                        if ui.select(&mut cur_sid, &self.season_options).w(350).changed() {
                            season_to_switch = Some(cur_sid);
                        }
                    }

                    if ui
                        .button(if self.kb.champions.is_empty() {
                            "立即同步该版本棋子、羁绊与头像库"
                        } else {
                            "同步当前版本棋子、羁绊与头像库"
                        })
                        .icon(IconName::Download)
                        .primary()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_sync_season_champions();
                    }

                    if ui
                        .button("刷新国服官方大版本目录")
                        .icon(IconName::Globe)
                        .outline()
                        .disabled(self.busy)
                        .tooltip("在线拉取腾讯官方 versionconfig.json 最新在架/返场/恭喜发财大版本列表")
                        .clicked()
                    {
                        self.spawn_refresh_official_catalog();
                    }

                    if ui
                        .button("归档当前版本快照")
                        .icon(IconName::Archive)
                        .outline()
                        .tooltip("在季中大型羁绊重做前将当前版本复制保存为独立历史快照")
                        .clicked()
                    {
                        match KnowledgeBase::archive_season_snapshot(
                            &self.base_dir,
                            &self.kb.season_id,
                        ) {
                            Ok(new_id) => {
                                self.season_options = build_season_select_options(&self.base_dir);
                                self.status_banner = format!(
                                    "已将当前赛季与羁绊库归档为独立版本快照【{new_id}】，随时可在下拉框切回！"
                                );
                            }
                            Err(e) => {
                                self.status_banner = format!("归档快照失败: {e}");
                            }
                        }
                    }
                });
            });

            // ==================== 舱 2：OP.GG + Blitz.gg 双擎推荐阵容实时同步 ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(14)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                let dual_cnt = self
                    .kb
                    .opgg_decks
                    .iter()
                    .filter(|d| d.source == "OP.GG+Blitz")
                    .count();
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Sparkle)
                        .size(20)
                        .text_color(Color::hex(0x38bdf8));
                    ui.heading("OP.GG + Blitz.gg 双擎推荐阵容实时同步");
                    ui.badge(format_args!(
                        "双擎融合 {} 套 (OP.GG {} + Blitz {} · 同核双认证 {dual_cnt})",
                        self.kb.opgg_decks.len(),
                        self.kb.opgg_raw_decks.len(),
                        self.kb.blitz_raw_decks.len()
                    ))
                    .primary();
                    if total_sample > 0 {
                        ui.badge(format_args!(
                            "样本 {:.1} 万场+",
                            (total_sample as f64) / 10000.0
                        ))
                        .success();
                    }
                    ui.badge(format_args!("同步状态: {opgg_sync_time}"));
                });

                let route_tip = match normalize_proxy_url(&self.cfg.proxy_url) {
                    Some(norm) => format!(
                        "当前网络通道：通过「6. API Key 与设置」中的独立代理 ({norm}) 实时拉取 OP.GG 与 Blitz 统计接口（不影响国服游戏直连）。"
                    ),
                    None => "当前网络通道：直连请求 OP.GG 与 Blitz 统计接口（若个别接口直连较慢，可在「6. API Key 与设置」配置本地独立代理）。".to_string(),
                };
                ui.text(route_tip).w_fill().text_sm().muted();

                let cur_blitz_rk = normalize_blitz_rank(&self.cfg.blitz_rank_filter).to_string();
                let mut picked_blitz_rk: Option<&'static str> = None;
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("Blitz 统计分段口径 (默认铂金+样本最全)：")
                        .text_size(12.5);
                    for (code, desc) in BLITZ_RANK_PRESETS {
                        let is_cur = cur_blitz_rk == code;
                        let btn = if is_cur {
                            ui.button(format!("✓ {desc}")).primary().small()
                        } else {
                            ui.button(desc).outline().small()
                        };
                        if btn.clicked() {
                            picked_blitz_rk = Some(code);
                        }
                    }
                });
                if let Some(new_rk) = picked_blitz_rk {
                    self.cfg.blitz_rank_filter = new_rk.to_string();
                    let _ = self.cfg.save(&self.base_dir);
                }

                ui.flow().w_fill().items_center().gap(10).children(|ui| {
                    if ui
                        .button("🔥 一键实时同步 OP.GG + Blitz 双擎阵容")
                        .icon(IconName::Sync)
                        .primary()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_sync_dual_decks_realtime();
                    }

                    if ui
                        .button("⚡ 单独同步 Blitz 最新阵容")
                        .icon(IconName::Refresh)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_sync_blitz_realtime();
                    }

                    if ui
                        .button("🟦 单独同步 OP.GG 最新阵容")
                        .icon(IconName::Refresh)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_sync_opgg_realtime();
                    }

                    if ui
                        .button("一键全量同步 (版本棋子 + 双擎阵容)")
                        .icon(IconName::Download)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_season_sync(true);
                    }

                    if !self.kb.opgg_decks.is_empty()
                        && ui
                            .button("查看双擎推荐阵容馆 →")
                            .icon(IconName::Sparkle)
                            .ghost()
                            .clicked()
                    {
                        self.active_tab = 2;
                    }
                });
            });

            // ==================== 舱 3：最新同步捕获的热补丁变动看板 (Diff) ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Compass)
                        .size(19)
                        .text_color(Color::hex(0x4ade80));
                    ui.heading("版本热补丁变动监控看板 (弈子三维 & 季中羁绊自动 Diff)");
                });

                if self.auto_sync_report.trait_diffs_detected.is_empty()
                    && self.auto_sync_report.stat_diffs_detected.is_empty()
                {
                    ui.text("最近一次同步未检测到弈子三维或羁绊文本暗改（当前本地知识库已与官方线上版本完全一致）。")
                        .w_fill()
                        .text_sm()
                        .muted();
                } else {
                    if !self.auto_sync_report.trait_diffs_detected.is_empty() {
                        ui.text("最新捕获的赛季/季中羁绊变动：")
                            .text_sm()
                            .font_bold()
                            .text_color(Color::hex(0xc084fc));
                        for td in self.auto_sync_report.trait_diffs_detected.iter().take(8) {
                            ui.text(format_args!("  • {td}")).w_fill().text_sm();
                        }
                    }
                    if !self.auto_sync_report.stat_diffs_detected.is_empty() {
                        ui.text("最新捕获的弈子面板数值与建档记录：")
                            .text_sm()
                            .font_bold()
                            .text_color(Color::hex(0x38bdf8));
                        for sd in self.auto_sync_report.stat_diffs_detected.iter().take(10) {
                            ui.text(format_args!("  • {sd}")).w_fill().text_sm();
                        }
                    }
                }
            });
        });

        if let Some(sid) = season_to_switch {
            self.switch_active_season(sid);
        }
    }

    // ----------------------- Tab 4: 触发策略、独立代理与 API Key 配置舱 (纯粹设置页) -----------------------
    fn render_tab_settings_cockpit(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(16).pb(24).children(|ui| {
            // 舱 1：按需触发与巡视时间窗策略舱
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(12)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Timer)
                        .size(19)
                        .text_color(Color::hex(0x4ade80));
                    ui.heading("AI 触发快捷键自定义 & 0-Token 实时监控策略");
                });

                let cur_hk_setting = self.cfg.ai_trigger_hotkey.clone();
                let mut picked_hk_setting: Option<&'static str> = None;
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("一键触发 AI 流式参谋快捷键 (后台绝不自动消耗 Token，仅按键时触发):")
                        .text_size(12.5);
                    for preset in AI_HOTKEY_PRESETS {
                        let is_cur = cur_hk_setting.eq_ignore_ascii_case(preset);
                        let b = if is_cur {
                            ui.button(format!("✓ {preset}")).primary().small()
                        } else {
                            ui.button(preset).outline().small()
                        };
                        if b.clicked() {
                            picked_hk_setting = Some(preset);
                        }
                    }
                });
                if let Some(p) = picked_hk_setting {
                    self.set_ai_trigger_hotkey(p);
                }

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.6))).children(|ui| {
                        ui.field("当后台实时监控嗅探到【海克斯 / 天胡Key牌 / D牌受阻 / 残血 / 对手追三】时：")
                            .children(|ui| {
                                if ui
                                    .select(&mut self.cfg.pivot_trigger_mode, &PIVOT_MODE_CHOICES)
                                    .changed()
                                {
                                    self.sentinel_enabled_flag
                                        .store(self.cfg.pivot_trigger_mode != 2, Ordering::Relaxed);
                                    let _ = self.cfg.save(&self.base_dir);
                                }
                            });
                    });
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.field("Alt+2 主动连拍巡视时间窗时长：").children(|ui| {
                            ui.select(&mut self.cfg.scout_window_seconds, &SCOUT_DURATION_CHOICES);
                        });
                    });
                });
            });

            // 舱 3：Agent 独立网络代理分流舱
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(12)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Globe)
                        .size(19)
                        .text_color(Color::hex(0x38bdf8));
                    ui.heading("Agent 独立网络代理分流舱 (国服游戏保持直连 0 延迟)");
                    if let Some(norm) = normalize_proxy_url(&self.cfg.proxy_url) {
                        ui.badge(format_args!("独立代理已启用: {norm}")).primary();
                    } else {
                        ui.badge("全直连模式");
                    }
                });

                ui.flow().w_fill().gap(8).children(|ui| {
                    for (label, preset_val) in [
                        ("国内直连 (无代理)", ""),
                        ("Clash 默认 (HTTP 7890)", "http://127.0.0.1:7890"),
                        ("v2rayN (HTTP 10809)", "http://127.0.0.1:10809"),
                        ("v2rayN (SOCKS5 10808)", "socks5://127.0.0.1:10808"),
                    ] {
                        let is_cur = self.cfg.proxy_url.trim() == preset_val;
                        let btn = if is_cur {
                            ui.button(label).icon(IconName::Check).primary().small()
                        } else {
                            ui.button(label).outline().small()
                        };
                        if btn.clicked() {
                            self.cfg.proxy_url = preset_val.to_string();
                            let _ = self.cfg.save(&self.base_dir);
                        }
                    }
                });

                ui.field("独立代理地址 (支持 http://, https://, socks5://)").children(|ui| {
                    if ui
                        .text_input(&mut self.cfg.proxy_url)
                        .icon(IconName::Link)
                        .clearable()
                        .placeholder("例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808")
                        .changed()
                    {
                        let _ = self.cfg.save(&self.base_dir);
                    }
                });
            });

            // 舱 4：大模型 API Key 与抓屏保存测试台
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(12)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(18),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Key)
                        .size(19)
                        .text_color(Color::hex(0xfbbf24));
                    ui.heading("大模型 API Key 与抓屏设置");
                    if LlmClient::is_configured(&self.cfg.llm) {
                        ui.badge(format_args!("已配置: {}", self.cfg.llm.model))
                            .success();
                    } else {
                        ui.badge("未填 Key 时由本地多回合数学剧本引擎驱动");
                    }
                });

                ui.flow().w_fill().gap(8).children(|ui| {
                    for (label, b_url, mdl) in [
                        ("OpenAI 预设 (需代理)", "https://api.openai.com/v1", "gpt-4o-mini"),
                        (
                            "Gemini 兼容预设 (需代理)",
                            "https://generativelanguage.googleapis.com/v1beta/openai",
                            "gemini-2.5-flash",
                        ),
                        (
                            "DeepSeek 预设 (国内直连免代理)",
                            "https://api.deepseek.com/v1",
                            "deepseek-chat",
                        ),
                    ] {
                        let is_active = self.cfg.llm.base_url.trim() == b_url;
                        let btn = if is_active {
                            ui.button(label).icon(IconName::Check).primary().small()
                        } else {
                            ui.button(label).outline().small()
                        };
                        if btn.clicked() {
                            self.cfg.llm.base_url = b_url.into();
                            self.cfg.llm.model = mdl.into();
                            let _ = self.cfg.save(&self.base_dir);
                        }
                    }
                });

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.4))).children(|ui| {
                        ui.field("API Base URL").children(|ui| {
                            if ui
                                .text_input(&mut self.cfg.llm.base_url)
                                .icon(IconName::Globe)
                                .clearable()
                                .changed()
                            {
                                let _ = self.cfg.save(&self.base_dir);
                            }
                        });
                    });
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.field("模型名称 (Model · 支持 gpt-4o-mini / gpt-4o / gpt-5 / o3 / deepseek-chat)")
                            .children(|ui| {
                                if ui
                                    .text_input(&mut self.cfg.llm.model)
                                    .icon(IconName::Cpu)
                                    .clearable()
                                    .changed()
                                {
                                    let _ = self.cfg.save(&self.base_dir);
                                }
                            });
                    });
                });

                ui.field("API Key (输入即自动保存 · 点击右侧眼睛图标可显隐明文)").children(|ui| {
                    if ui
                        .text_input(&mut self.cfg.llm.api_key)
                        .icon(IconName::Key)
                        .password()
                        .revealable()
                        .clearable()
                        .placeholder("sk-...")
                        .changed()
                    {
                        let _ = self.cfg.save(&self.base_dir);
                    }
                });

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.4))).children(|ui| {
                        ui.field("游戏窗口标题关键字 (国服默认 TFT)").children(|ui| {
                            if ui
                                .text_input(&mut self.cfg.capture.window_keyword)
                                .icon(IconName::Monitor)
                                .clearable()
                                .placeholder("TFT")
                                .changed()
                            {
                                self.sync_shared_capture_cfg();
                            }
                        });
                    });
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.field("屏幕捕获目标显示器").children(|ui| {
                            if ui
                                .select(&mut self.cfg.capture.monitor_index, &MONITOR_CHOICES)
                                .changed()
                            {
                                self.sync_shared_capture_cfg();
                            }
                        });
                    });
                });

                ui.switch(
                    &mut self.cfg.llm.vision_enabled,
                    "多模态视觉增强：问 AI 时附带压缩截图识别场上散件与站位细节",
                );

                ui.separator();

                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    if ui
                        .button("保存全部配置 (config.json)")
                        .icon(IconName::Save)
                        .primary()
                        .clicked()
                    {
                        match self.cfg.save(&self.base_dir) {
                            Ok(_) => {
                                self.status_banner = "全部配置已保存至本地 config.json！".into()
                            }
                            Err(e) => self.status_banner = format!("保存失败: {e}"),
                        }
                    }

                    if ui
                        .button("测试独立代理通道")
                        .icon(IconName::Wifi)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.busy = true;
                        let proxy = self.cfg.proxy_url.clone();
                        let tx = self.tx.clone();
                        let waker = self.waker.clone();
                        self.status_banner = "正在测试独立代理通道连通性...".into();
                        thread::spawn(move || {
                            let msg = match LlmClient::test_proxy_channel(&proxy) {
                                Ok((info, ms)) => format!("独立代理测试通过 ({ms}ms) · {info}"),
                                Err(e) => format!("独立代理连接失败: {e}"),
                            };
                            let _ = tx.send(BgMessage::StatusNotice(msg));
                            if let Some(w) = waker {
                                w.wake();
                            }
                        });
                    }

                    if ui
                        .button("测试代理 + API Key")
                        .icon(IconName::Zap)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.busy = true;
                        let llm_cfg = self.cfg.llm.clone();
                        let proxy = self.cfg.proxy_url.clone();
                        let tx = self.tx.clone();
                        let waker = self.waker.clone();
                        self.status_banner = "正在验证大模型 API Key 连通性...".into();
                        thread::spawn(move || {
                            let msg = match LlmClient::test_connection(&llm_cfg, &proxy) {
                                Ok((rep, ms)) => format!("大模型 API 连通成功 ({ms}ms) · {rep}"),
                                Err(e) => format!("大模型 API 连接失败: {e}"),
                            };
                            let _ = tx.send(BgMessage::StatusNotice(msg));
                            if let Some(w) = waker {
                                w.wake();
                            }
                        });
                    }
                });
            });
        });
    }

}

impl App for TftHarnessApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if ui.window() == Self::overlay_window() {
            self.render_overlay(ui);
        } else {
            self.render_main(ui);
        }
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.quit_requested
            || (self.overlay_opened_once && !app.windows().contains(&Window::MAIN))
        {
            self.capture_running.store(false, Ordering::Relaxed);
            self.sentinel_enabled_flag.store(false, Ordering::Relaxed);
            app.close_window(Self::overlay_window());
            app.close_window(Window::MAIN);
            return;
        }

        if self.waker.is_none() {
            let w = app.waker();
            self.waker = Some(w.clone());
            self.init_hotkeys(w.clone());
            if !self.startup_synced {
                self.startup_synced = true;
                self.spawn_season_sync(false);
            }
            if !self.sentinel_started {
                self.sentinel_started = true;
                self.start_passive_sentinel_loop(w);
            }
        }

        if !self.overlay_opened_once && app.windows().contains(&Window::MAIN) {
            self.overlay_opened_once = true;
            app.open_window(
                Self::overlay_window(),
                Self::overlay_options(self.overlay_locked),
            );
        }

        let is_ov_vis = app.is_window_visible(Self::overlay_window());
        if self.overlay_visible && !is_ov_vis && self.overlay_opened_once {
            app.open_window(
                Self::overlay_window(),
                Self::overlay_options(self.overlay_locked),
            );
        } else if !self.overlay_visible && is_ov_vis {
            app.hide_window(Self::overlay_window());
        }

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BgMessage::HotkeyTriggered(act) => match act {
                    HotkeyAction::AskAiQuick => {
                        self.trigger_key_ai_quick();
                    }
                    HotkeyAction::OpenQuestionBox => {
                        self.open_floating_question_box();
                        app.open_window(Self::overlay_window(), Self::overlay_options(false));
                        if self.question_box_open {
                            app.focus_window(Self::overlay_window());
                        }
                    }
                    HotkeyAction::ToggleScoutWindow => {
                        self.toggle_scout_time_window();
                    }
                    HotkeyAction::AskThreeStarFocus => {
                        self.spawn_stream_ai(
                            true,
                            Some("结合当前同行卡池与经济富裕度，后期能否卖非核心卡抽三星4费/5费/7费，需要留多少本金？".into()),
                            None,
                        );
                    }
                    HotkeyAction::ResetMatch => {
                        self.handle_new_match_reset();
                    }
                    HotkeyAction::ToggleOverlay => {
                        self.overlay_visible = !self.overlay_visible;
                        if self.overlay_visible {
                            app.open_window(
                                Self::overlay_window(),
                                Self::overlay_options(self.overlay_locked),
                            );
                        } else {
                            app.hide_window(Self::overlay_window());
                        }
                    }
                    HotkeyAction::ToggleOverlayLock => {
                        self.question_box_open = false;
                        self.overlay_locked = !self.overlay_locked;
                        self.status_banner = if self.overlay_locked {
                            "悬浮窗已锁定为 100% 鼠标穿透（按 Alt+L 解锁移动，按 Alt+Q 可临时激活提问框）".into()
                        } else {
                            "悬浮窗已解锁：可自由拖动位置、折叠迷你条或点击提问".into()
                        };
                    }
                },
                BgMessage::CaptureWindowMissing(err_msg) => {
                    let clean = err_msg.trim_start_matches("WindowNotFound:").to_string();
                    self.missing_window_streak += 1;
                    self.last_capture_source_info = format!("🟡 {clean}");
                    // 若本局此前已处于进局活跃态，而游戏窗口 (TFT) 连续 3 次检测已关闭退出 -> 自动判定本局结束并清空 HUD！
                    if (self.in_game_detected || self.has_active_playbook)
                        && self.cfg.capture.source_type != "screen"
                        && self.missing_window_streak >= 3
                    {
                        self.auto_clear_hud_on_game_over(
                            "🏁 检测到 TFT 游戏窗口已关闭退出，本局结束已自动清空 HUD 提示面板",
                        );
                    } else if !self.in_game_detected {
                        self.status_banner = format!("等待游戏画面：{clean}");
                    }
                }
                BgMessage::RealtimeFrameSampled {
                    board: snap_board,
                    extract: ext,
                    source_label,
                    capture_ms,
                    is_black,
                    preview_rgba,
                } => {
                    self.missing_window_streak = 0;
                    if let Some((pw, ph, raw)) = preview_rgba
                        && let Some(bmp) = Bitmap::from_rgba(pw, ph, raw)
                    {
                        self.capture_preview_bmp = Some(bmp);
                    }
                    self.last_capture_source_info = if is_black {
                        format!("⚠️ {source_label} · 抓屏 {capture_ms}ms (警告: 画面偏黑，请确认窗口未最小化)")
                    } else {
                        format!(
                            "🟢 {source_label} · 抓屏 {capture_ms}ms / OCR {}ms",
                            ext.ocr_elapsed_ms
                        )
                    };
                    self.last_capture_ocr_summary = ext.summary_note.clone();

                    // 检测结算画面 -> 自动清空 HUD 提示面板
                    if ext.is_game_over_screen {
                        if self.in_game_detected || self.has_active_playbook {
                            self.auto_clear_hud_on_game_over(
                                "🏁 检测到对局结束结算画面，已自动清空 HUD 提示面板",
                            );
                        }
                        continue;
                    }

                    if !ext.is_valid_in_game_hud {
                        continue;
                    }

                    let prev_stage = self.board.stage.clone();
                    self.in_game_detected = true;

                    if !snap_board.stage.is_empty() {
                        let prev_major = prev_stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
                        let new_major = snap_board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
                        if prev_major >= 3 && (new_major == 1 || snap_board.stage == "2-1") {
                            self.board.clear_match_ephemeral_state();
                        }
                        self.board.stage = snap_board.stage;
                    }
                    self.board.level = snap_board.level;
                    self.board.gold = snap_board.gold;
                    self.board.hp = snap_board.hp;
                    self.board.xp_to_next_level_gold = snap_board.xp_to_next_level_gold;
                    if prev_stage != self.board.stage || snap_board.streak_count != 0 {
                        self.board.streak_count = snap_board.streak_count;
                    }
                    if snap_board.measured_extra_gold_per_round > 0.05 {
                        self.board.measured_extra_gold_per_round =
                            snap_board.measured_extra_gold_per_round;
                    }
                    if snap_board.measured_extra_xp_per_round > 0.05 {
                        self.board.measured_extra_xp_per_round =
                            snap_board.measured_extra_xp_per_round;
                    }
                    if let Some(rate) = snap_board.inferred_buy_xp_rate {
                        self.board.inferred_buy_xp_rate = Some(rate);
                    }
                    if let Some(max_int) = snap_board.inferred_max_interest {
                        self.board.inferred_max_interest = Some(max_int);
                    }
                    if snap_board.inferred_disable_interest {
                        self.board.inferred_disable_interest = true;
                    }
                    if !snap_board.pending_augment_choices.is_empty() {
                        self.board.pending_augment_choices = snap_board.pending_augment_choices;
                    }
                    for eu in snap_board.active_econ_units {
                        if !self.board.active_econ_units.contains(&eu) {
                            self.board.active_econ_units.push(eu);
                        }
                    }
                    for eit in snap_board.active_econ_items {
                        if !self.board.active_econ_items.contains(&eit) {
                            self.board.active_econ_items.push(eit);
                        }
                    }
                    for orb_u in snap_board.orb_reward_units {
                        if !self.board.orb_reward_units.contains(&orb_u) {
                            self.board.orb_reward_units.push(orb_u);
                        }
                    }
                    if !snap_board.all_observed_traits.is_empty() {
                        self.board.all_observed_traits = snap_board.all_observed_traits;
                    }
                    if !snap_board.item_bench.is_empty() {
                        self.board.item_bench = snap_board.item_bench;
                    }
                    self.board.pending_anvil_items = snap_board.pending_anvil_items;
                    for aug in snap_board.active_augments {
                        if !self.board.active_augments.contains(&aug) {
                            self.board.active_augments.push(aug);
                        }
                    }
                    self.board.record_current_stage_hp();
                    if !snap_board.active_traits.is_empty() {
                        self.board.active_traits = snap_board.active_traits;
                    }
                    for (u_bought, cnt_bought) in snap_board.tracked_purchased_units {
                        let entry = self.board.tracked_purchased_units.entry(u_bought).or_insert(0);
                        *entry = (*entry).max(cnt_bought);
                    }
                    for enc_id in snap_board.active_xp_encounters {
                        if !self.board.active_xp_encounters.contains(&enc_id) {
                            self.board.active_xp_encounters.push(enc_id);
                        }
                    }
                    for u7 in snap_board.unlocked_7_costs {
                        if !self.board.unlocked_7_costs.contains(&u7) {
                            self.board.unlocked_7_costs.push(u7);
                        }
                    }
                    if let Some(enc_name) = &ext.auto_detected_xp_encounter {
                        self.status_banner = format!(
                            "🌪️ 自动检出本局经验奇遇【{enc_name}】，已激活 +4 XP/回合动态升级精算！"
                        );
                    }
                    if !snap_board.shop_cards.is_empty() {
                        self.board.shop_cards = snap_board.shop_cards;
                    }
                    if !snap_board.bench_units.is_empty() {
                        self.board.bench_units = snap_board.bench_units;
                    }
                    if !snap_board.ally_units.is_empty() {
                        self.board.ally_units = snap_board.ally_units;
                    }

                    // 自动记录交战对手 及 玩家平时按 1 / 2 键上下查看的对手棋盘！
                    self.tracker.update_from_vision(
                        &ext.sidebar_players,
                        ext.current_fought_opponent.as_deref(),
                    );
                    if !ext.pvp_enemy_units.is_empty() {
                        self.tracker.upsert_opponent_observation(
                            &self.kb,
                            ext.current_fought_opponent.as_deref(),
                            &self.board.stage,
                            &ext.pvp_enemy_units,
                            &ext.pvp_enemy_counts,
                            true,
                        );
                        self.ledger
                            .sync_from_alive_opponents(self.tracker.aggregated_alive_enemy_counts());
                    }

                    // 0ms 本地物理实时刷新 HUD（无需按键，HUD 随游戏实时同步跳变！）
                    self.has_active_playbook = true;
                    self.recompute_local(None);

                    let top_id = self
                        .meta_report
                        .top_recommendations
                        .first()
                        .map(|r| r.deck.id.clone())
                        .unwrap_or_default();
                    let top_name = self
                        .meta_report
                        .top_recommendations
                        .first()
                        .map(|r| r.deck.name_cn.clone())
                        .unwrap_or_default();
                    let _ = self.learner.observe_turn(
                        &self.base_dir,
                        &self.board,
                        &self.matchup,
                        &top_id,
                        &top_name,
                    );

                    // 后台 0-Token 本地事件哨兵：仅点亮 HUD 醒目转折提醒横幅，绝不在后台自动调用远端 AI（AI 调用严格仅由玩家按键触发！）
                    if self.cfg.pivot_trigger_mode != 2
                        && let Some(alert) = self.sentinel.evaluate_triggers(
                            &self.kb,
                            &self.board,
                            &self.tracker,
                            &ext.detected_augment_choices,
                        )
                    {
                        self.status_banner = format!(
                            "⚡ 实时监控检出【{}】· 按 [{}] 或 Alt+Q 呼叫 AI 流式参谋（后台监控 0 Token）",
                            alert.title, self.cfg.ai_trigger_hotkey
                        );
                    }
                }
                BgMessage::AiStreamVisionSynced {
                    gen_id,
                    board: mut updated_board,
                    extract: ext,
                    bundle,
                    preview_rgba,
                } => {
                    if let Some((pw, ph, raw)) = preview_rgba
                        && let Some(bmp) = Bitmap::from_rgba(pw, ph, raw)
                    {
                        self.capture_preview_bmp = Some(bmp);
                    }
                    self.in_game_detected = true;
                    self.last_capture_ocr_summary = ext.summary_note.clone();
                    // 保留主线程最新的持久化基本策略基调、屏幕实测反推斜率与连胜状态
                    if self.board.base_intent.is_active() {
                        updated_board.base_intent = self.board.base_intent.clone();
                    }
                    if !self.board.active_special_quest.is_empty()
                        && updated_board.active_special_quest.is_empty()
                    {
                        updated_board.active_special_quest = self.board.active_special_quest.clone();
                    }
                    if updated_board.inferred_buy_xp_rate.is_none() {
                        updated_board.inferred_buy_xp_rate = self.board.inferred_buy_xp_rate;
                    }
                    if updated_board.inferred_max_interest.is_none() {
                        updated_board.inferred_max_interest = self.board.inferred_max_interest;
                    }
                    updated_board.inferred_disable_interest |= self.board.inferred_disable_interest;
                    updated_board.measured_extra_xp_per_round = updated_board
                        .measured_extra_xp_per_round
                        .max(self.board.measured_extra_xp_per_round);
                    updated_board.measured_extra_gold_per_round = updated_board
                        .measured_extra_gold_per_round
                        .max(self.board.measured_extra_gold_per_round);
                    if updated_board.streak_count == 0 && self.board.streak_count != 0 {
                        updated_board.streak_count = self.board.streak_count;
                    }
                    for it in &self.board.active_econ_items {
                        if !updated_board.active_econ_items.contains(it) {
                            updated_board.active_econ_items.push(it.clone());
                        }
                    }
                    for un in &self.board.active_econ_units {
                        if !updated_board.active_econ_units.contains(un) {
                            updated_board.active_econ_units.push(un.clone());
                        }
                    }
                    for aug in &self.board.active_augments {
                        if !updated_board.active_augments.contains(aug) {
                            updated_board.active_augments.push(aug.clone());
                        }
                    }
                    for enc in &self.board.active_xp_encounters {
                        if !updated_board.active_xp_encounters.contains(enc) {
                            updated_board.active_xp_encounters.push(enc.clone());
                        }
                    }
                    self.board = updated_board;
                    self.tracker.update_from_vision(
                        &ext.sidebar_players,
                        ext.current_fought_opponent.as_deref(),
                    );
                    if !ext.pvp_enemy_units.is_empty() {
                        self.tracker.upsert_opponent_observation(
                            &self.kb,
                            ext.current_fought_opponent.as_deref(),
                            &self.board.stage,
                            &ext.pvp_enemy_units,
                            &ext.pvp_enemy_counts,
                            true,
                        );
                    }
                    self.ledger
                        .sync_from_alive_opponents(self.tracker.aggregated_alive_enemy_counts());
                    if gen_id == self.ai_active_gen_id {
                        self.has_active_playbook = true;
                        self.sentinel.mark_plan_refreshed(&self.board);
                        self.advice = bundle.advice;
                        self.three_star = bundle.three_star;
                        self.matchup = bundle.matchup;
                        self.quests = bundle.quests;
                        self.meta_report = bundle.meta_report;
                        self.next_opponent = bundle.next_opponent;
                        self.refresh_econ_timeline();
                    }
                }
                BgMessage::AiStreamDelta { gen_id, text } => {
                    if gen_id == self.ai_active_gen_id {
                        self.ai_stream_text = text;
                    }
                }
                BgMessage::AiStreamFinished {
                    gen_id,
                    result,
                    fallback_reply,
                } => {
                    if gen_id == self.ai_active_gen_id {
                        self.ai_streaming = false;
                        match result {
                            Ok(final_txt) => {
                                self.ai_stream_text = final_txt;
                                self.ai_error_text = None;
                                self.status_banner =
                                    format!("✅ AI 实时流式参谋已更新 (阶段 {})", self.board.stage);
                            }
                            Err(err) => {
                                if self.ai_stream_text.is_empty() {
                                    self.ai_stream_text = fallback_reply;
                                }
                                self.ai_error_text = Some(err.clone());
                                self.status_banner = format!("⚠️ {err}");
                            }
                        }
                    }
                }
                BgMessage::ScoutFrameSampled {
                    board: scout_board,
                    extract,
                    remaining_ms,
                } => {
                    self.scout_remaining_ms = remaining_ms;
                    if !extract.wegame_batch_opponents.is_empty() {
                        let cnt = extract.wegame_batch_opponents.len();
                        for (oname, units, ucounts) in extract.wegame_batch_opponents {
                            self.tracker.bind_scouted_opponent(
                                &self.kb,
                                Some(&oname),
                                &self.board.stage,
                                &units,
                                &ucounts,
                            );
                        }
                        self.ledger
                            .sync_from_alive_opponents(self.tracker.aggregated_alive_enemy_counts());
                        self.scout_captured_count += cnt;
                        self.status_banner = format!(
                            "已从 WeGame 全场战况面板一图秒扫 {cnt} 家对手阵容与全费级卡池！"
                        );
                    } else if !extract.detected_counts.is_empty() {
                        self.board.enemy_units = scout_board.enemy_units.clone();
                        self.tracker.bind_scouted_opponent(
                            &self.kb,
                            extract.opponent_name.as_deref(),
                            &self.board.stage,
                            &scout_board.enemy_units,
                            &extract.detected_counts,
                        );
                        self.ledger
                            .sync_from_alive_opponents(self.tracker.aggregated_alive_enemy_counts());
                        self.scout_captured_count += 1;
                    }
                    self.next_opponent = self.tracker.predict_next_opponents();
                }
                BgMessage::ScoutWindowFinished => {
                    self.scout_window_cancel = None;
                    self.scout_remaining_ms = 0;
                    self.next_opponent = self.tracker.predict_next_opponents();
                    let recorded = self
                        .tracker
                        .opponents
                        .iter()
                        .filter(|o| o.hp > 0 && !o.threat_tag.is_empty())
                        .count();
                    self.status_banner = format!(
                        "巡视时间窗已自动封存停机 · 当前已归档 {recorded} 家存活对手阵容与站位/抢牌习惯"
                    );
                }
                BgMessage::SeasonSynced {
                    kb: new_kb,
                    report,
                    is_manual,
                    clear_chess_sync_flag,
                } => {
                    self.busy = false;
                    self.season_options = build_season_select_options(&self.base_dir);
                    if new_kb.season_id == self.cfg.active_season_id || is_manual {
                        if clear_chess_sync_flag && !new_kb.champions.is_empty() {
                            self.needs_season_chess_sync = false;
                        }
                        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &new_kb);
                        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &new_kb);
                        self.kb = new_kb;
                        self.ensure_valid_compare_pair();
                        if self.has_active_playbook {
                            self.recompute_local(None);
                        }
                    }
                    self.status_banner = report.status_summary.clone();
                    self.auto_sync_report = report;
                }
                BgMessage::CatalogRefreshed { options, notice } => {
                    self.busy = false;
                    self.season_options = options;
                    self.status_banner = notice;
                }
                BgMessage::SingleChampBuildFetched {
                    champ_name,
                    profile,
                } => {
                    self.busy = false;
                    self.status_banner = format!(
                        "已更新【{champ_name}】{}：{}",
                        profile.source_badge,
                        profile.core_items.join(" + ")
                    );
                    self.online_item_cache.insert(champ_name, profile);
                }
                BgMessage::StatusNotice(s) => {
                    self.busy = false;
                    self.status_banner = s;
                }
            }
        }

        if !app.windows().contains(&Window::MAIN) {
            app.quit();
        }
    }
}
