use crate::auto_sync::{AutoSyncEngine, AutoSyncReport};
use crate::combat_sim::{BoardPowerScore, CombatMatchupReport, CombatSimulator};
use crate::config::{
    AppConfig, CaptureConfig, normalize_ai_trigger_hotkey, normalize_blitz_rank,
};
use crate::economy::{
    EconomyEngine, RealtimeEconTimelineReport, StreakScenario, ThreeStarReport,
};
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::{KnowledgeBase, OpggMetaDeck, OpggUnitBuild};
use crate::matchmaking::{MatchmakingTracker, NextOpponentPrediction};
use crate::meta_advisor::{DynamicMetaReport, MetaAdvisor};
use crate::pi_agent::{
    MatchContext, PiAgentTrigger, PiToolContext, PiTurnDecision, ingest_user_chat_into_board,
    run_pi_agent_loop, synthesize_local_pi_decision,
};
use crate::quest_solver::SpecialQuestInsight;
use crate::self_learner::SelfLearner;
use crate::sentinel::TacticalSentinel;
use crate::state::{BaseStrategyIntent, BoardState, ScoutLedger};
use crate::unit_compare::{RecommendedItemProfile, UnitCompareEngine};
use crate::video_replay::{VideoReplayHarness, VideoReplayReport};
use crate::vision::{
    CapturedFrameInfo, DetectedSpriteCrop, MainVisionExtract, ScoutVisionExtract, VisionPipeline,
    WindowCandidate,
};
use cpui::{
    App, AppControl, Appearance, Bitmap, Color, Locale, Options, Style, Theme, Ui, Waker, Window,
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

pub(crate) const OVERLAY_WIDTH: f32 = 448.0;

pub(crate) const MONITOR_CHOICES: [(usize, &str); 3] = [
    (0, "主显示器 #0 (默认游戏主屏)"),
    (1, "副显示器 #1"),
    (2, "显示器 #2"),
];

pub(crate) const PIVOT_MODE_CHOICES: [(usize, &str); 2] = [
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

pub(crate) const SCOUT_DURATION_CHOICES: [(u64, &str); 3] = [
    (4, "4 秒连拍窗"),
    (5, "5 秒连拍窗 (推荐)"),
    (8, "8 秒连拍窗"),
];

pub(crate) const QUICK_QUESTION_PILLS: [&str; 3] = [
    "这把想冲高费阵容，8人口用什么稳血过渡？",
    "当前该留什么卖什么吃利息，几级开搜停手？",
    "搜牌不顺或同行太多，手头装备能转哪套？",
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
        frame_720p: Option<image::DynamicImage>,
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
        decision: Box<PiTurnDecision>,
    },
    AiStreamFinished {
        gen_id: u64,
        result: Result<String, String>,
        fallback_reply: String,
        decision: Option<Box<PiTurnDecision>>,
        user_prompt: String,
        chat_question: Option<String>,
    },
    VideoReplayFinished(Result<VideoReplayReport, String>),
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

pub(crate) fn cost_border_color(cost: u8) -> Color {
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

pub(crate) fn build_season_select_options(base_dir: &Path) -> Vec<(String, String)> {
    KnowledgeBase::list_seasons(base_dir)
        .into_iter()
        .map(|s| {
            let lbl = s.display_label();
            (s.season_id, lbl)
        })
        .collect()
}

pub(crate) fn draw_champ_avatar(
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

pub(crate) fn draw_unit_build_tile(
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

    /// Pi 极简 Agent 整局单一持久上下文、当前 4 行核心决策与全自动防抖触发状态
    pub pi_session: MatchContext,
    pub pi_decision: PiTurnDecision,
    pub last_auto_agent_stage: String,
    pub pending_stage_confirm: Option<(String, u8)>,
    pub last_auto_augment_sig: String,
    pub last_round_combat_snap: Option<(String, i32, BoardPowerScore, BoardPowerScore)>,
    pub restore_overlay_click_through_pending: bool,
    pub replay_input_path: String,
    pub last_replay_summary: String,
    pub latest_captured_frame: Option<image::DynamicImage>,
    pub sprite_calib_path: String,
    pub sprite_calib_candidates: Vec<(DetectedSpriteCrop, Option<Bitmap>)>,
    pub selected_sprite_crop_idx: usize,
    pub sprite_calib_hero_filter: String,

    /// 声明式 Season Addon（赛季定制插件）工作台状态：切赛季自动清空隔离
    pub addon_panel_open: bool,
    pub selected_addon_id: String,
    pub addon_disabled_ids: Vec<String>,
    pub addon_target_level: usize,
    pub addon_min_traits: usize,
    pub addon_owned_units: Vec<String>,
    pub addon_locked_pillars: Vec<String>,
    pub addon_emblem_traits: Vec<String>,
    pub addon_picker_cost_filter: u8,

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

    pub(crate) tx: Sender<BgMessage>,
    rx: Receiver<BgMessage>,
    pub(crate) waker: Option<Waker>,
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
        // 默认启动即开启后台静默监控（进局自动感知回合推进与海克斯，无需每次手动点击开启）
        let capture_running = Arc::new(AtomicBool::new(true));
        let shared_capture_cfg = Arc::new(Mutex::new(cfg.capture.clone()));
        let shared_season_id = Arc::new(Mutex::new(cfg.active_season_id.clone()));
        let detected_windows = VisionPipeline::list_capturable_windows();
        let (tx, rx) = channel();

        let (cmp_unit_a, cmp_traits_a, cmp_unit_b, cmp_traits_b) =
            Self::pick_default_compare_pair(&kb);
        let init_hk = cfg.ai_trigger_hotkey.clone();
        let pi_session = MatchContext::new(&kb.season_id);
        let init_addon_id = kb
            .season_addons
            .first()
            .map(|a| a.id.clone())
            .unwrap_or_default();
        let init_addon_lv = kb
            .season_addons
            .first()
            .map(|a| a.params.default_level.clamp(4, 10))
            .unwrap_or(9);
        let init_addon_min_tr = kb
            .season_addons
            .first()
            .map(|a| a.params.min_non_unique_traits.clamp(1, 14))
            .unwrap_or(9);
        let init_pi_decision = {
            let pw = learner.power_weights();
            let ctx = PiToolContext {
                kb: &kb,
                board: &board,
                ledger: &ledger,
                matchmaking: &tracker,
                meta_report: &meta_report,
                power_weights: &pw,
            };
            synthesize_local_pi_decision(&ctx, &PiAgentTrigger::ManualRefresh, &[])
        };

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
            pi_session,
            pi_decision: init_pi_decision,
            last_auto_agent_stage: String::new(),
            pending_stage_confirm: None,
            last_auto_augment_sig: String::new(),
            last_round_combat_snap: None,
            restore_overlay_click_through_pending: false,
            replay_input_path: String::new(),
            last_replay_summary: String::new(),
            latest_captured_frame: None,
            sprite_calib_path: String::new(),
            sprite_calib_candidates: Vec::new(),
            selected_sprite_crop_idx: 0,
            sprite_calib_hero_filter: String::new(),
            addon_panel_open: false,
            selected_addon_id: init_addon_id,
            addon_disabled_ids: Vec::new(),
            addon_target_level: init_addon_lv,
            addon_min_traits: init_addon_min_tr,
            addon_owned_units: Vec::new(),
            addon_locked_pillars: Vec::new(),
            addon_emblem_traits: Vec::new(),
            addon_picker_cost_filter: 0,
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
            last_capture_source_info: "🟢 后台静默捕获已就绪 · 进入国服 TFT 对局后将自动识别每回合与海克斯".into(),
            last_capture_ocr_summary: format!(
                "已默认开启后台监控（每回合推进与选强化自动更新4行决策；按 Alt+Q 随时对话，按 [{init_hk}] 主动重算）"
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
                "Pi 极简参谋已就绪 · 局内每回合与选海克斯全自动推演，按 Alt+Q 对话或 [{init_hk}] 主动刷新"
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

    pub(crate) fn ensure_valid_compare_pair(&mut self) {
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

    pub(crate) fn select_compare_unit(&mut self, slot: usize, champ_name: String) {
        let def_tr = Self::default_traits_for_unit(&self.kb, &champ_name);
        if slot == 0 {
            self.cmp_unit_a = champ_name;
            self.cmp_traits_a = def_tr;
        } else {
            self.cmp_unit_b = champ_name;
            self.cmp_traits_b = def_tr;
        }
    }

    pub(crate) fn spawn_fetch_single_champ_opgg_build(&mut self, champ_name: String) {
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
    pub(crate) fn switch_active_season(&mut self, new_season_id: String) {
        self.cfg.active_season_id = new_season_id.clone();
        if let Ok(mut guard) = self.shared_season_id.lock() {
            *guard = new_season_id.clone();
        }
        let _ = self.cfg.save(&self.base_dir);
        self.kb = KnowledgeBase::load_season(&self.base_dir, &new_season_id);
        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &self.kb);
        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &self.kb);
        self.learner = SelfLearner::load_for_season(&self.base_dir, &self.kb.season_id);
        self.pi_session.reset_for_new_match(&self.base_dir, &self.kb.season_id);
        self.last_auto_agent_stage.clear();
        self.pending_stage_confirm = None;
        self.last_auto_augment_sig.clear();
        self.last_round_combat_snap = None;
        self.online_item_cache.clear();
        self.dynamic_roster_search.clear();
        self.reset_addon_state_for_season();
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

    pub(crate) fn reset_addon_state_for_season(&mut self) {
        self.addon_panel_open = false;
        self.addon_disabled_ids.clear();
        self.addon_owned_units.clear();
        self.addon_locked_pillars.clear();
        self.addon_emblem_traits.clear();
        self.addon_picker_cost_filter = 0;
        if let Some(first) = self.kb.season_addons.first() {
            self.selected_addon_id = first.id.clone();
            self.addon_target_level = first.params.default_level.clamp(4, 10);
            self.addon_min_traits = first.params.min_non_unique_traits.clamp(1, 14);
        } else {
            self.selected_addon_id.clear();
            self.addon_target_level = 9;
            self.addon_min_traits = 9;
        }
    }

    pub(crate) fn select_or_toggle_addon(&mut self, addon_id: &str) {
        if self.addon_panel_open && self.selected_addon_id == addon_id {
            self.addon_panel_open = false;
            return;
        }
        self.selected_addon_id = addon_id.to_string();
        self.addon_panel_open = true;
        if let Some(manifest) = self.kb.season_addons.iter().find(|a| a.id == addon_id) {
            if manifest.params.default_level > 0 {
                self.addon_target_level = manifest.params.default_level.clamp(4, 10);
            }
            if manifest.params.min_non_unique_traits > 0 {
                self.addon_min_traits = manifest.params.min_non_unique_traits.clamp(1, 14);
            }
        }
    }

    pub(crate) fn toggle_addon_enabled(&mut self, addon_id: &str) {
        if let Some(pos) = self.addon_disabled_ids.iter().position(|id| id == addon_id) {
            self.addon_disabled_ids.remove(pos);
        } else {
            self.addon_disabled_ids.push(addon_id.to_string());
            if self.selected_addon_id == addon_id {
                self.addon_panel_open = false;
            }
        }
    }

    pub(crate) fn import_board_into_addon(&mut self) {
        let mut owned: Vec<String> = Vec::new();
        let mut push_unique = |name: &str| {
            if self.kb.get_champion(name).is_some() && !owned.iter().any(|x| x == name) {
                owned.push(name.to_string());
            }
        };
        for u in &self.board.ally_units {
            push_unique(&u.name);
        }
        for b in &self.board.bench_units {
            push_unique(b);
        }
        for (name, cnt) in &self.board.tracked_purchased_units {
            if *cnt > 0 {
                push_unique(name);
            }
        }
        self.addon_owned_units = owned;
        // 仅保留当前赛季合法的锁定主力
        self.addon_locked_pillars
            .retain(|p| self.addon_owned_units.iter().any(|o| o == p));
        // 若当前抓屏识别到 1~2 个高费带装核心，自动保留为锁定支柱
        if self.addon_locked_pillars.is_empty() {
            for u in &self.board.ally_units {
                if (!u.items.is_empty() || u.star >= 2)
                    && self.addon_locked_pillars.len() < 3
                    && !self.addon_locked_pillars.iter().any(|p| p == &u.name)
                {
                    self.addon_locked_pillars.push(u.name.clone());
                }
            }
        }
        self.status_banner = format!(
            "已从当前盘面导入 {} 名已有弈子（其中锁定核心 {} 名）到本季 Addon 工作台",
            self.addon_owned_units.len(),
            self.addon_locked_pillars.len()
        );
    }

    /// 棋子三态循环：未选 -> 已有(绿框) -> 锁死不下场核心(金框) -> 取消
    pub(crate) fn cycle_addon_unit_state(&mut self, champ_name: &str) {
        let in_owned = self.addon_owned_units.iter().any(|x| x == champ_name);
        let in_locked = self.addon_locked_pillars.iter().any(|x| x == champ_name);
        if !in_owned {
            self.addon_owned_units.push(champ_name.to_string());
        } else if !in_locked {
            self.addon_locked_pillars.push(champ_name.to_string());
        } else {
            self.addon_owned_units.retain(|x| x != champ_name);
            self.addon_locked_pillars.retain(|x| x != champ_name);
        }
    }

    pub(crate) fn toggle_addon_emblem(&mut self, trait_name: &str) {
        if let Some(pos) = self.addon_emblem_traits.iter().position(|t| t == trait_name) {
            self.addon_emblem_traits.remove(pos);
        } else {
            self.addon_emblem_traits.push(trait_name.to_string());
        }
    }

    pub(crate) fn lock_addon_target_champion(&mut self, champ_name: &str) {
        let trimmed = champ_name.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.board.active_special_quest == trimmed {
            self.board.active_special_quest.clear();
            self.status_banner = format!("已取消本局特殊解锁目标【{trimmed}】");
        } else {
            self.board.active_special_quest = trimmed.to_string();
            self.status_banner = format!(
                "🎯 已锁定本局解锁目标【{trimmed}】，悬浮窗 4 行指令与商店留牌提醒已同步联动！"
            );
        }
        self.recompute_local(None);
    }

    /// 独立按钮 1：重新同步【当前选中大版本】的官方棋子、羁绊、装备、符文与缺失头像贴图
    pub(crate) fn spawn_sync_season_champions(&mut self) {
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
    pub(crate) fn spawn_sync_opgg_realtime(&mut self) {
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
    pub(crate) fn spawn_sync_blitz_realtime(&mut self) {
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
    pub(crate) fn spawn_sync_dual_decks_realtime(&mut self) {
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
    pub(crate) fn spawn_refresh_official_catalog(&mut self) {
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
    pub(crate) fn spawn_season_sync(&mut self, is_manual: bool) {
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

    pub(crate) fn sync_shared_capture_cfg(&mut self) {
        if let Ok(mut guard) = self.shared_capture_cfg.lock() {
            *guard = self.cfg.capture.clone();
        }
        let _ = self.cfg.save(&self.base_dir);
    }

    /// 显式开启【游戏内容捕获 (默认锁定国服 TFT 窗口)】或【屏幕捕获】
    pub(crate) fn start_capture_mode(&mut self, source_type: &str) {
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

    pub(crate) fn stop_capture(&mut self) {
        self.capture_running.store(false, Ordering::Relaxed);
        self.last_capture_source_info = "⚪ 实时捕获已暂停 · 点击上方按钮可随时重新开启".into();
        self.status_banner = "已停止后台实时捕获。".into();
    }

    /// 立即或延时 N 秒抓拍一帧送入预览诊断台（便于单屏玩家切回游戏窗口实测捕获画面与 OCR 数字）
    pub(crate) fn spawn_single_capture_probe(&mut self, delay_secs: u64) {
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
                        let frame_720p = Some(VisionPipeline::normalize_to_720p(&image));
                        let ext =
                            VisionPipeline::extract_main_board(&base_dir, &kb, &image, &mut snap_board);
                        let _ = tx.send(BgMessage::RealtimeFrameSampled {
                            board: snap_board,
                            extract: ext,
                            source_label,
                            capture_ms,
                            is_black: is_black_frame,
                            preview_rgba: preview,
                            frame_720p,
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
                            let frame_720p = Some(VisionPipeline::normalize_to_720p(&image));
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
                                frame_720p,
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
    pub(crate) fn set_ai_trigger_hotkey(&mut self, raw_preset: &str) {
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

    /// 玩家按下触发快捷键（或点击“刷新”快捷按钮）时主动发起最新盘面抓拍与 Pi Agent 推演
    pub(crate) fn trigger_key_ai_quick(&mut self) {
        self.sentinel.active_alert = None;
        self.spawn_pi_agent_turn(PiAgentTrigger::ManualRefresh, true);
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
        self.econ_timeline = det.econ_timeline;
        if let Some(lock_notice) =
            MetaAdvisor::apply_auto_commitment(&mut self.board, &self.meta_report)
        {
            self.status_banner = lock_notice;
        }
        if self.econ_scenario != StreakScenario::CurrentMomentum {
            self.refresh_econ_timeline();
        }
        self.refresh_local_pi_decision_snapshot();
    }

    fn refresh_local_pi_decision_snapshot(&mut self) {
        let pw = self.learner.power_weights();
        let ctx = PiToolContext {
            kb: &self.kb,
            board: &self.board,
            ledger: &self.ledger,
            matchmaking: &self.tracker,
            meta_report: &self.meta_report,
            power_weights: &pw,
        };
        let trigger = if !self.board.pending_augment_choices.is_empty() {
            PiAgentTrigger::AugmentPopup(self.board.pending_augment_choices.clone())
        } else {
            PiAgentTrigger::ManualRefresh
        };
        let fresh = synthesize_local_pi_decision(&ctx, &trigger, &[]);
        if !self.ai_streaming {
            // 若阶段推进或弹出/关闭了海克斯选择，立即更新 4 行主决策底座；同回合内实时同步最新战力比与容错波数
            if self.pi_decision.stage != self.board.stage
                || self.pi_decision.is_augment_choice != fresh.is_augment_choice
                || self.pi_decision.line_direction.is_empty()
            {
                self.pi_decision = fresh;
            } else {
                self.pi_decision.ally_power = fresh.ally_power;
                self.pi_decision.ref_enemy_power = fresh.ref_enemy_power;
                self.pi_decision.power_ratio = fresh.power_ratio;
                self.pi_decision.tolerance_lives = fresh.tolerance_lives;
                self.pi_decision.line_sell = fresh.line_sell;
            }
        }
    }

    pub(crate) fn refresh_econ_timeline(&mut self) {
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
    pub(crate) fn apply_deck_as_locked_mainline(&mut self, dk: &OpggMetaDeck) {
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
    pub(crate) fn lock_recommended_deck(&mut self, deck_idx: usize) {
        if let Some(dk) = self
            .meta_report
            .top_recommendations
            .get(deck_idx)
            .map(|r| r.deck.clone())
        {
            self.apply_deck_as_locked_mainline(&dk);
        }
    }

    pub(crate) fn spawn_ask_ai(&mut self, capture_screen: bool, custom_question: Option<String>) {
        self.spawn_stream_ai(capture_screen, custom_question, None);
    }

    pub(crate) fn spawn_stream_ai(
        &mut self,
        capture_fresh_frame: bool,
        custom_question: Option<String>,
        _auto_trigger_reason: Option<String>,
    ) {
        let trigger = match custom_question
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(q) => PiAgentTrigger::UserChat(q),
            None => PiAgentTrigger::ManualRefresh,
        };
        self.spawn_pi_agent_turn(trigger, capture_fresh_frame);
    }

    /// 启动后台对局视频 (.mp4) / 连续截图帧目录离线回放测试与战力评分自校准学习
    pub(crate) fn spawn_video_replay_learning(&mut self) {
        let path_str = self.replay_input_path.trim().to_string();
        if path_str.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.status_banner = format!("🎬 正在回放分析「{path_str}」并在线校准当前赛季战力评分权重...");
        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let season_id = self.kb.season_id.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let mut learner = SelfLearner::load_for_season(&base_dir, &season_id);
            let res = VideoReplayHarness::run_from_path(
                &base_dir,
                &kb,
                &mut learner,
                &PathBuf::from(&path_str),
                0.5,
            );
            let _ = tx.send(BgMessage::VideoReplayFinished(res));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// Pi 极简 Agent 核心异步执行器（统一处理：1.每新回合自动推演 2.海克斯三选一实时抢占 3.悬浮窗自然语言对话 4.手动刷新）
    fn spawn_pi_agent_turn(&mut self, trigger: PiAgentTrigger, capture_fresh_frame: bool) {
        let gen_id = self.ai_gen_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.ai_active_gen_id = gen_id;
        self.ai_streaming = true;
        self.ai_error_text = None;
        self.overlay_visible = true;
        self.overlay_collapsed = false;

        let mut chat_notes = Vec::new();
        let chat_question = match &trigger {
            PiAgentTrigger::UserChat(q) => {
                chat_notes = ingest_user_chat_into_board(&self.kb, &mut self.board, q);
                self.ai_header_label = format!("💬 对话问策：{q}");
                self.has_active_playbook = true;
                self.recompute_local(Some(q));
                Some(q.clone())
            }
            PiAgentTrigger::AugmentPopup(choices) => {
                self.board.pending_augment_choices = choices.clone();
                self.ai_header_label = format!("✨ 强化三选一 ({})", self.board.stage);
                self.has_active_playbook = true;
                self.recompute_local(None);
                None
            }
            PiAgentTrigger::NewRound(st) => {
                self.ai_header_label = format!("🔄 回合 {st} 战术决策");
                self.has_active_playbook = true;
                self.recompute_local(None);
                None
            }
            PiAgentTrigger::ManualRefresh => {
                self.ai_header_label = if self.in_game_detected {
                    format!("⚡ 阶段 {} 实时决策", self.board.stage)
                } else {
                    "⚡ 正在抓拍识别 TFT 局内画面...".to_string()
                };
                if self.in_game_detected {
                    self.has_active_playbook = true;
                    self.recompute_local(None);
                }
                None
            }
        };

        // 0ms 先计算本地零硬编码首帧决策，杜绝任何等待白屏
        {
            let pw = self.learner.power_weights();
            let ctx = PiToolContext {
                kb: &self.kb,
                board: &self.board,
                ledger: &self.ledger,
                matchmaking: &self.tracker,
                meta_report: &self.meta_report,
                power_weights: &pw,
            };
            self.pi_decision = synthesize_local_pi_decision(&ctx, &trigger, &chat_notes);
            self.ai_stream_text = self.pi_decision.raw_text.clone();
        }

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cfg = self.cfg.clone();
        let mut board = self.board.clone();
        let mut ledger = self.ledger.clone();
        let mut tracker = self.tracker.clone();
        let offsets = self.learner.store.deck_weight_offsets.clone();
        let power_weights = self.learner.power_weights();
        let dry_spent_prev = self.sentinel.is_dry_roll_state(&self.board);
        let already_in_game = self.in_game_detected;
        let history_msgs = self.pi_session.to_openai_history_messages();
        let cached_frame_720p = self.latest_captured_frame.clone();
        let gen_seq_ref = self.ai_gen_seq.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let chat_q_clone = chat_question.clone();
            let run_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut b64 = if cfg.llm.vision_enabled {
                    cached_frame_720p
                        .as_ref()
                        .and_then(VisionPipeline::encode_jpeg_base64)
                } else {
                    None
                };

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
                                if !ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty() {
                                    tracker.upsert_opponent_observation(
                                        &kb,
                                        ext.current_fought_opponent.as_deref(),
                                        &board.stage,
                                        &ext.pvp_enemy_units,
                                        &ext.pvp_enemy_counts,
                                        true,
                                    );
                                }
                                tracker.refresh_power_scores(&kb, &power_weights);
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
                                    chat_question.as_deref(),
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
                            } else if chat_question.is_none() && !already_in_game {
                                let fallback = "尚未检测到《云顶之弈》局内画面，进入对局后将每回合自动推送决策。".to_string();
                                let _ = tx.send(BgMessage::AiStreamFinished {
                                    gen_id,
                                    result: Err(fallback.clone()),
                                    fallback_reply: fallback,
                                    decision: None,
                                    user_prompt: String::new(),
                                    chat_question,
                                });
                                if let Some(w) = &waker {
                                    w.wake();
                                }
                                return;
                            }
                        }
                        Err(e) if chat_question.is_none() && !already_in_game => {
                            let clean_e = e.trim_start_matches("WindowNotFound:").to_string();
                            let _ = tx.send(BgMessage::AiStreamFinished {
                                gen_id,
                                result: Err(clean_e.clone()),
                                fallback_reply: clean_e,
                                decision: None,
                                user_prompt: String::new(),
                                chat_question,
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
                    chat_question.as_deref(),
                );
                let tool_ctx = PiToolContext {
                    kb: &kb,
                    board: &board,
                    ledger: &ledger,
                    matchmaking: &tracker,
                    meta_report: &bundle.meta_report,
                    power_weights: &power_weights,
                };
                let local_dec = synthesize_local_pi_decision(&tool_ctx, &trigger, &chat_notes);
                let local_fallback = local_dec.raw_text.clone();
                let img_arg = if cfg.llm.vision_enabled {
                    b64.as_deref()
                } else {
                    None
                };

                let loop_res = run_pi_agent_loop(
                    &cfg.llm,
                    &cfg.proxy_url,
                    &tool_ctx,
                    &trigger,
                    &chat_notes,
                    &history_msgs,
                    img_arg,
                    || gen_seq_ref.load(Ordering::Relaxed) != gen_id,
                    |partial_dec| {
                        let _ = tx.send(BgMessage::AiStreamDelta {
                            gen_id,
                            text: partial_dec.raw_text.clone(),
                            decision: Box::new(partial_dec.clone()),
                        });
                        if let Some(w) = &waker {
                            w.wake();
                        }
                    },
                );

                if gen_seq_ref.load(Ordering::Relaxed) == gen_id {
                    match loop_res {
                        Ok((final_dec, usr_p)) => {
                            let _ = tx.send(BgMessage::AiStreamFinished {
                                gen_id,
                                result: Ok(final_dec.raw_text.clone()),
                                fallback_reply: local_fallback,
                                decision: Some(Box::new(final_dec)),
                                user_prompt: usr_p,
                                chat_question,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(BgMessage::AiStreamFinished {
                                gen_id,
                                result: Err(e),
                                fallback_reply: local_fallback,
                                decision: Some(Box::new(local_dec)),
                                user_prompt: String::new(),
                                chat_question,
                            });
                        }
                    }
                    if let Some(w) = &waker {
                        w.wake();
                    }
                }
            }));

            if run_res.is_err() {
                let _ = tx.send(BgMessage::AiStreamFinished {
                    gen_id,
                    result: Err("后台推演异常已自动恢复".into()),
                    fallback_reply: "已使用本地零硬编码引擎决策。".into(),
                    decision: None,
                    user_prompt: String::new(),
                    chat_question: chat_q_clone,
                });
                if let Some(w) = waker {
                    w.wake();
                }
            }
        });
    }

    /// 双模无风险巡视时间窗（对齐国服按 1 / 2 键上下切换查看对手棋盘）
    pub(crate) fn toggle_scout_time_window(&mut self) {
        if let Some(cancel) = self.scout_window_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
            self.scout_remaining_ms = 0;
            self.status_banner = format!(
                "已提前封存本次巡视快照（累计已归档 {} 家对手阵容与战力评分）",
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
            "巡视时间窗已开启 ({duration_secs}s)：请在游戏内按 1 / 2 键上下快速查看对手棋盘，自动评定对手战力分与卡池..."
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

    pub(crate) fn open_floating_question_box(&mut self) {
        self.overlay_visible = true;
        self.overlay_collapsed = false;
        if !self.question_box_open {
            self.lock_state_before_question = self.overlay_locked;
            self.overlay_locked = false;
            self.question_box_open = true;
        } else {
            self.question_box_open = false;
            self.overlay_locked = self.lock_state_before_question;
            self.restore_overlay_click_through_pending = true;
        }
    }

    /// 回车发送瞬间：立即收起输入框、恢复穿透并标记归还焦点给游戏窗口（绝不吞局内 D / F 键！）
    pub(crate) fn submit_question_and_restore_lock(&mut self, q: String) {
        self.question_box_open = false;
        self.overlay_locked = self.lock_state_before_question;
        self.restore_overlay_click_through_pending = true;
        self.user_question_draft.clear();
        self.spawn_pi_agent_turn(PiAgentTrigger::UserChat(q), true);
    }

    /// 对局结束（TFT 窗口退出关闭或检出结算画面）或手动重置时：沉淀本局经验并 100% 清空 HUD 提示面板与会话记忆！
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

        // 立即中止任何旧局在途流式响应并彻底清空 HUD 面板与会话上下文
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
        self.pi_session.reset_for_new_match(&self.base_dir, &self.kb.season_id);
        self.last_auto_agent_stage.clear();
        self.pending_stage_confirm = None;
        self.last_auto_augment_sig.clear();
        self.last_round_combat_snap = None;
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
        self.refresh_local_pi_decision_snapshot();
        self.last_capture_ocr_summary = "✨ 上局已结束并清空 HUD 面板 · 等待下一局对局启动".into();
        self.status_banner = match evo_note {
            Some(msg) => format!("{reason} · 自进化归档: {msg}"),
            None => reason.to_string(),
        };
    }

    pub(crate) fn handle_new_match_reset(&mut self) {
        self.auto_clear_hud_on_game_over("已清空 HUD 提示面板与本局会话记忆，进入新对局待命态。");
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
        } else if self.restore_overlay_click_through_pending && self.overlay_visible {
            self.restore_overlay_click_through_pending = false;
            // 回车发送对话后立即应用非聚焦 + 穿透窗口配置，将键盘焦点归还给游戏客户端，绝不吞 D/F 键
            app.open_window(
                Self::overlay_window(),
                Self::overlay_options(self.overlay_locked && !self.question_box_open),
            );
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
                    frame_720p,
                } => {
                    self.missing_window_streak = 0;
                    if let Some(f720) = frame_720p {
                        self.latest_captured_frame = Some(f720);
                    }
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
                    if !ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty() {
                        self.tracker.upsert_opponent_observation(
                            &self.kb,
                            ext.current_fought_opponent.as_deref(),
                            &self.board.stage,
                            &ext.pvp_enemy_units,
                            &ext.pvp_enemy_counts,
                            true,
                        );
                        self.tracker
                            .refresh_power_scores(&self.kb, &self.learner.power_weights());
                        self.ledger
                            .sync_from_alive_opponents(self.tracker.aggregated_alive_enemy_counts());
                    }

                    // 实机跨回合真实掉血胜负 -> 自动在线校准当前赛季战力评分权重
                    if prev_stage != self.board.stage
                        && self.board.stage != "1-1"
                        && let Some((snap_st, snap_hp, snap_ally_p, snap_enemy_p)) =
                            self.last_round_combat_snap.take()
                        && !EconomyEngine::is_pve_stage(&snap_st)
                        && self.board.hp <= snap_hp
                    {
                        let hp_delta = self.board.hp - snap_hp;
                        let _ = self.learner.calibrate_from_combat_outcome(
                            &self.base_dir,
                            &snap_ally_p,
                            &snap_enemy_p,
                            hp_delta >= 0,
                            hp_delta,
                        );
                        self.tracker
                            .refresh_power_scores(&self.kb, &self.learner.power_weights());
                    }
                    if self.board.stage != "1-1" {
                        let pw_now = self.learner.power_weights();
                        let ally_p_now =
                            CombatSimulator::score_ally_board(&self.kb, &self.board, &pw_now);
                        if (!ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty())
                            && self.last_round_combat_snap.is_none()
                        {
                            let enemy_p_now = CombatSimulator::score_units_or_counts(
                                &self.kb,
                                &ext.pvp_enemy_units,
                                &ext.pvp_enemy_counts,
                                &pw_now,
                            );
                            self.last_round_combat_snap = Some((
                                self.board.stage.clone(),
                                self.board.hp,
                                ally_p_now,
                                enemy_p_now,
                            ));
                        }
                    }

                    // 0ms 本地物理实时刷新 HUD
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

                    // Pi 极简 Agent 全自动双事件触发器（防抖防重，零噪音）：
                    // 1) 检出新海克斯强化三选一弹窗 -> 最高优先级立即抢占推演帮选！
                    if !ext.detected_augment_choices.is_empty() {
                        let aug_sig = format!(
                            "{}:{}",
                            self.board.stage,
                            ext.detected_augment_choices.join("|")
                        );
                        if aug_sig != self.last_auto_augment_sig {
                            self.last_auto_augment_sig = aug_sig;
                            self.spawn_pi_agent_turn(
                                PiAgentTrigger::AugmentPopup(ext.detected_augment_choices.clone()),
                                false,
                            );
                        }
                    } else if self.board.stage != "1-1"
                        && self.board.stage != self.last_auto_agent_stage
                    {
                        // 2) 新回合阶段双帧稳定确认推进 -> 自动触发本回合 4 行战术推演！
                        match &mut self.pending_stage_confirm {
                            Some((cand_st, cnt)) if cand_st == &self.board.stage => {
                                *cnt += 1;
                                if *cnt >= 2 {
                                    let confirmed_st = self.board.stage.clone();
                                    self.last_auto_agent_stage = confirmed_st.clone();
                                    self.pending_stage_confirm = None;
                                    self.spawn_pi_agent_turn(
                                        PiAgentTrigger::NewRound(confirmed_st),
                                        false,
                                    );
                                }
                            }
                            _ => {
                                self.pending_stage_confirm = Some((self.board.stage.clone(), 1));
                            }
                        }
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
                    for (dyn_k, dyn_v) in &self.board.match_dynamic_traits {
                        updated_board
                            .match_dynamic_traits
                            .entry(dyn_k.clone())
                            .or_insert_with(|| dyn_v.clone());
                    }
                    self.board = updated_board;
                    self.tracker.update_from_vision(
                        &ext.sidebar_players,
                        ext.current_fought_opponent.as_deref(),
                    );
                    if !ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty() {
                        self.tracker.upsert_opponent_observation(
                            &self.kb,
                            ext.current_fought_opponent.as_deref(),
                            &self.board.stage,
                            &ext.pvp_enemy_units,
                            &ext.pvp_enemy_counts,
                            true,
                        );
                    }
                    self.tracker
                        .refresh_power_scores(&self.kb, &self.learner.power_weights());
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
                        // 用抓屏刚获取的真实阶段号刷新标题与本地底座，彻底解决首次 Alt+1 显示旧 1-1 的时序问题
                        if !self.ai_header_label.starts_with("💬") {
                            self.ai_header_label = format!("⚡ 阶段 {} 实时决策", self.board.stage);
                        }
                        let pw = self.learner.power_weights();
                        let ctx = PiToolContext {
                            kb: &self.kb,
                            board: &self.board,
                            ledger: &self.ledger,
                            matchmaking: &self.tracker,
                            meta_report: &self.meta_report,
                            power_weights: &pw,
                        };
                        self.pi_decision =
                            synthesize_local_pi_decision(&ctx, &PiAgentTrigger::ManualRefresh, &[]);
                    }
                }
                BgMessage::AiStreamDelta {
                    gen_id,
                    text,
                    decision,
                } => {
                    if gen_id == self.ai_active_gen_id {
                        self.ai_stream_text = text;
                        self.pi_decision = *decision;
                    }
                }
                BgMessage::AiStreamFinished {
                    gen_id,
                    result,
                    fallback_reply,
                    decision,
                    user_prompt,
                    chat_question,
                } => {
                    if gen_id == self.ai_active_gen_id {
                        self.ai_streaming = false;
                        if let Some(dec) = decision {
                            self.pi_decision = *dec;
                        }
                        match result {
                            Ok(final_txt) => {
                                self.ai_stream_text = final_txt.clone();
                                self.ai_error_text = None;
                                if !user_prompt.is_empty() {
                                    let short_reply = self.pi_decision.chat_reply.clone();
                                    self.pi_session.append_turn(
                                        &self.base_dir,
                                        &self.board.stage,
                                        &user_prompt,
                                        &final_txt,
                                        chat_question.as_deref(),
                                        short_reply.as_deref(),
                                    );
                                }
                                self.status_banner =
                                    format!("✅ 决策已更新 (阶段 {})", self.board.stage);
                            }
                            Err(err) => {
                                if self.ai_stream_text.is_empty() {
                                    self.ai_stream_text = fallback_reply;
                                }
                                self.ai_error_text = Some(err.clone());
                                if let Some(q) = chat_question.as_deref() {
                                    let short_reply = self.pi_decision.chat_reply.clone();
                                    self.pi_session.append_turn(
                                        &self.base_dir,
                                        &self.board.stage,
                                        q,
                                        &self.pi_decision.raw_text,
                                        Some(q),
                                        short_reply.as_deref(),
                                    );
                                }
                                self.status_banner = format!("⚠️ {err}");
                            }
                        }
                    }
                }
                BgMessage::VideoReplayFinished(res) => {
                    self.busy = false;
                    self.learner = SelfLearner::load_for_season(&self.base_dir, &self.kb.season_id);
                    match res {
                        Ok(rep) => {
                            self.last_replay_summary = rep.summary_line.clone();
                            self.status_banner = rep.summary_line;
                        }
                        Err(e) => {
                            self.last_replay_summary = format!("回放失败：{e}");
                            self.status_banner = format!("⚠️ 视频/帧序列回放失败: {e}");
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
