use crate::auto_sync::{AutoSyncEngine, AutoSyncReport};
use crate::combat_sim::CombatMatchupReport;
use crate::config::{AppConfig, normalize_proxy_url};
use crate::economy::{EconomyEngine, ThreeStarReport};
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::{KnowledgeBase, OpggUnitBuild};
use crate::llm::LlmClient;
use crate::matchmaking::{MatchmakingTracker, NextOpponentPrediction};
use crate::meta_advisor::{DynamicMetaReport, PrimaryGoalKind};
use crate::quest_solver::SpecialQuestInsight;
use crate::self_learner::SelfLearner;
use crate::sentinel::{PivotAlert, PivotTriggerKind, TacticalSentinel};
use crate::state::{BoardState, ScoutLedger};
use crate::unit_compare::{RecommendedItemProfile, UnitCompareEngine};
use crate::vision::{MainVisionExtract, ScoutVisionExtract, VisionPipeline};
use cpui::{
    App, AppControl, Appearance, Bitmap, BoxShadow, Color, Gradient, IconName, Locale, Options,
    Rect, Sizing, Style, Theme, Ui, Waker, Window,
};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const OVERLAY_WIDTH: f32 = 496.0;

const MONITOR_CHOICES: [(usize, &str); 3] = [
    (0, "主显示器 #0 (默认游戏主屏)"),
    (1, "副显示器 #1"),
    (2, "显示器 #2"),
];

const PIVOT_MODE_CHOICES: [(usize, &str); 3] = [
    (0, "仅亮金色提醒条提示按 Alt+1 (推荐 · 零额外Token)"),
    (1, "嗅探到海克斯/Key牌/D牌受阻时自动调 AI 重排剧本"),
    (2, "关闭后台 3 秒观察哨 (100% 纯手动按键触发)"),
];

const SCOUT_DURATION_CHOICES: [(u64, &str); 3] = [
    (4, "4 秒连拍窗"),
    (5, "5 秒连拍窗 (推荐)"),
    (8, "8 秒连拍窗"),
];

const QUICK_QUESTION_PILLS: [&str; 4] = [
    "运气不好D不到Key牌怎么止损变阵？",
    "接下来几回合该搜牌还是存钱上人口？",
    "结合当前来牌与海克斯能转哪套上限更高？",
    "这局有机会追三星五费/七费吗，怎么留钱？",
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
        radius_sm: 6.0,
        radius: 9.0,
        radius_lg: 14.0,
        ..Theme::dark()
    }
}

#[derive(Debug)]
pub enum BgMessage {
    HotkeyTriggered(HotkeyAction),
    AnalysisCompleted(Box<FullAnalysisBundle>, Option<(BoardState, MainVisionExtract)>),
    ScoutFrameSampled {
        board: BoardState,
        extract: ScoutVisionExtract,
        remaining_ms: u64,
    },
    ScoutWindowFinished,
    PassiveSentinelTick(BoardState, MainVisionExtract),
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
            .rounded(7),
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
            .rounded(10),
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
                        .px(4)
                        .py(1)
                        .bg(badge_bg)
                        .rounded(5),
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
                                .rounded(4),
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

    pub active_tab: usize,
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
    pub user_question_draft: String,
    pub question_box_open: bool,
    pub lock_state_before_question: bool,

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
        let advice = TacticalAdvice::default();

        let sentinel_enabled_flag = Arc::new(AtomicBool::new(cfg.pivot_trigger_mode != 2));
        let (tx, rx) = channel();

        let (cmp_unit_a, cmp_traits_a, cmp_unit_b, cmp_traits_b) =
            Self::pick_default_compare_pair(&kb);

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
            active_tab: 0,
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
            user_question_draft: String::new(),
            question_box_open: false,
            lock_state_before_question: false,
            scout_window_cancel: None,
            scout_remaining_ms: 0,
            scout_captured_count: 0,
            status_banner: "实机待命就绪 · 进入云顶对局后按 Alt+1 生成多回合剧本，或按 Alt+Q 提问 / Alt+2 开巡视窗".into(),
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
        let _ = self.cfg.save(&self.base_dir);
        self.kb = KnowledgeBase::load_season(&self.base_dir, &new_season_id);
        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &self.kb);
        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &self.kb);
        self.learner = SelfLearner::load_for_season(&self.base_dir, &self.kb.season_id);
        self.online_item_cache.clear();
        self.ensure_valid_compare_pair();
        self.needs_season_chess_sync = true;
        if self.has_active_playbook {
            self.recompute_local(None);
        }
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

    /// 启动后台 3 秒轻量只读观察哨（仅在游戏窗口真实存在时静默采集 PVP 交战对手并嗅探战术转折点，0 Token）
    fn start_passive_sentinel_loop(&mut self, waker: Waker) {
        let base_dir = self.base_dir.clone();
        let enabled = self.sentinel_enabled_flag.clone();
        let cap_cfg = self.cfg.capture.clone();
        let season_id = self.cfg.active_season_id.clone();
        let tx = self.tx.clone();

        thread::spawn(move || {
            let kb = KnowledgeBase::load_season(&base_dir, &season_id);
            loop {
                thread::sleep(Duration::from_millis(3200));
                if !enabled.load(Ordering::Relaxed) {
                    continue;
                }
                if let Some(img) = VisionPipeline::capture_game_window_only(&cap_cfg) {
                    let mut snap_board = BoardState::default();
                    let ext = VisionPipeline::extract_main_board(&base_dir, &kb, &img, &mut snap_board);
                    let _ = tx.send(BgMessage::PassiveSentinelTick(snap_board, ext));
                    waker.wake();
                }
            }
        });
    }

    fn init_hotkeys(&mut self, waker: Waker) {
        let Ok(mgr) = GlobalHotKeyManager::new() else {
            return;
        };
        let hk_ask = HotKey::new(Some(Modifiers::ALT), Code::Digit1);
        let hk_qbox = HotKey::new(Some(Modifiers::ALT), Code::KeyQ);
        let hk_scout = HotKey::new(Some(Modifiers::ALT), Code::Digit2);
        let hk_three = HotKey::new(Some(Modifiers::ALT), Code::Digit3);
        let hk_reset = HotKey::new(Some(Modifiers::ALT), Code::Digit0);
        let hk_toggle = HotKey::new(Some(Modifiers::ALT), Code::KeyH);
        let hk_lock = HotKey::new(Some(Modifiers::ALT), Code::KeyL);

        for hk in [hk_ask, hk_qbox, hk_scout, hk_three, hk_reset, hk_toggle, hk_lock] {
            let _ = mgr.register(hk);
        }

        let id_a = hk_ask.id();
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
                    let act = if ev.id == id_a {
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

    fn recompute_local(&mut self, question: Option<&str>) {
        let dry_spent = self.sentinel.is_dry_roll_state(&self.board);
        let det = HarnessEngine::run_full_analysis(
            &self.base_dir,
            &self.kb,
            &crate::config::LlmConfig::default(),
            &self.cfg.proxy_url,
            &self.board,
            &self.ledger,
            &self.tracker,
            &self.learner.store.deck_weight_offsets,
            dry_spent,
            question,
            None,
        );
        self.three_star = det.three_star;
        self.matchup = det.matchup;
        self.quests = det.quests;
        self.meta_report = det.meta_report;
        self.next_opponent = det.next_opponent;
        self.advice = det.advice;
    }

    /// 主动发起 AI 问策（支持 Alt+1 无字快问 与 Alt+Q 附带具体疑惑提问，一次生成未来 3~5 回合剧本）
    fn spawn_ask_ai(&mut self, capture_screen: bool, custom_question: Option<String>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.overlay_collapsed = false;
        self.status_banner = match &custom_question {
            Some(q) => format!("正在针对你的疑惑「{q}」推演未来多回合剧本与止损预案..."),
            None => "正在抓取当前盘面并结合对手行为档案生成未来 3~5 回合战术剧本...".into(),
        };

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cfg = self.cfg.clone();
        let mut board = self.board.clone();
        let mut ledger = self.ledger.clone();
        let mut tracker = self.tracker.clone();
        let offsets = self.learner.store.deck_weight_offsets.clone();
        let dry_spent_prev = self.sentinel.is_dry_roll_state(&self.board);
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let mut extract_opt = None;
            let mut b64 = None;
            if capture_screen {
                match VisionPipeline::capture_frame(&cfg.capture) {
                    Ok(img) => {
                        let ext = VisionPipeline::extract_main_board(&base_dir, &kb, &img, &mut board);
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
                        ledger.sync_from_alive_opponents(tracker.aggregated_alive_enemy_counts());
                        if cfg.llm.vision_enabled {
                            b64 = VisionPipeline::encode_jpeg_base64(&img);
                        }
                        extract_opt = Some((board.clone(), ext));
                    }
                    Err(e) => {
                        let ext = MainVisionExtract {
                            summary_note: format!("抓屏提示: {e}（已基于当前盘面缓存生成剧本）"),
                            ..Default::default()
                        };
                        extract_opt = Some((board.clone(), ext));
                    }
                }
            }
            let bundle = HarnessEngine::run_full_analysis(
                &base_dir,
                &kb,
                &cfg.llm,
                &cfg.proxy_url,
                &board,
                &ledger,
                &tracker,
                &offsets,
                dry_spent_prev,
                custom_question.as_deref(),
                b64.as_deref(),
            );
            let _ = tx.send(BgMessage::AnalysisCompleted(Box::new(bundle), extract_opt));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// 方案 1 + 方案 2 双模无风险巡视：
    /// - 若巡视时间窗正在运行，再按一次立即提前结束并封存快照；
    /// - 若未运行，开启 N 秒倒计时窗口：第 1 帧优先检测是否有 WeGame 全场面板可一图秒扫 7 家，否则在时间窗内每 320ms 静默连拍你手动按 Q 切过的对手并按昵称去重归档！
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
            "巡视时间窗已开启 ({duration_secs}s)：若开有 WeGame 全场面板将一图秒扫，否则请按 Q/1 快速切看对手棋盘..."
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
            let mut _frames_captured = 0usize;

            while !cancel_flag.load(Ordering::Relaxed) {
                let elapsed = start.elapsed();
                if elapsed >= total_dur {
                    break;
                }
                let rem_ms = (total_dur - elapsed).as_millis() as u64;

                if let Ok(img) = VisionPipeline::capture_frame(&cap_cfg) {
                    let mut b = board_seed.clone();
                    let ext = VisionPipeline::extract_opponent_scout(&base_dir, &kb, &img, &mut b);
                    let found_wegame_all = !ext.wegame_batch_opponents.is_empty();
                    if found_wegame_all || !ext.detected_counts.is_empty() {
                        _frames_captured += 1;
                    }
                    let _ = tx.send(BgMessage::ScoutFrameSampled {
                        board: b,
                        extract: ext,
                        remaining_ms: rem_ms,
                    });
                    if let Some(w) = &waker {
                        w.wake();
                    }
                    // 若第 1 帧已通过 WeGame 全场面板一次性扫出多家对手，无需再苦等剩余倒计时！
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
        self.spawn_ask_ai(true, Some(q));
    }

    fn handle_new_match_reset(&mut self) {
        // 将本局观测到的典型对手行为特征一并送入跨局自进化经验池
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
        self.board = BoardState::default();
        self.ledger.reset();
        self.tracker.reset_for_new_match();
        self.sentinel.reset_on_new_match();
        self.has_active_playbook = false;
        self.advice = TacticalAdvice::default();
        self.three_star = None;
        self.next_opponent = self.tracker.predict_next_opponents();
        self.status_banner = match evo_note {
            Some(msg) => format!("新对局已重置待命 · 对手行为与掉血复盘进化: {msg}"),
            None => "已清空上一局数据，进入纯净新局待命态（进局后按 Alt+1 / Alt+Q 生成剧本）。".into(),
        };
    }

    // ======================= Window 2: 多回合战术剧本 & 按需解惑悬浮窗 =======================
    fn render_overlay(&mut self, ui: &mut Ui<'_>) {
        if !self.overlay_initial_placed
            && let Some(mon) = ui.window_monitor()
        {
            let area = mon.work_area;
            let tx = (area.right() - OVERLAY_WIDTH - 18.0).max(12.0);
            let ty = (area.y + 16.0).max(12.0);
            self.overlay_initial_placed = true;
            ui.set_window_position(tx, ty);
        }

        let effective_lock = self.overlay_locked && !self.question_box_open;
        ui.set_click_through(effective_lock);

        let outer_bg = Color::hex(0x070c17).alpha(0.94);
        let section_bg = Color::hex(0x0d1627).alpha(0.92);
        let has_pivot_alert = self.sentinel.active_alert.is_some();
        let border_col = if has_pivot_alert {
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
        let mut dismiss_alert = false;
        let mut chosen_question: Option<String> = None;

        let (_, card_resp) = ui
            .container(
                Style::column()
                    .w_fill()
                    .p(12)
                    .gap(8)
                    .bg(outer_bg)
                    .bg_gradient(Gradient::linear(
                        180.0,
                        Color::hex(0x111d33).alpha(0.95),
                        Color::hex(0x070b14).alpha(0.95),
                    ))
                    .border(if has_pivot_alert { 2 } else { 1 }, border_col)
                    .rounded(14),
            )
            .children_with_response(|ui| {
                // ------------------ 顶栏：品牌徽标 + 盘面胶囊 + 折叠/提问/穿透控制 ------------------
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    if let Some(icon) = &self.app_icon {
                        ui.image(icon)
                            .size(20, 20)
                            .alt("TFT Harness²")
                            .tooltip("TFT Harness² · 海克斯多回合战术参谋");
                    }
                    if effective_lock {
                        ui.icon(IconName::Lock).size(13).text_color(cyan_col);
                    } else {
                        ui.icon(IconName::Move).size(13).text_color(amber_light);
                    }

                    for (txt, fg, bg) in [
                        (
                            format!("{} · {}", self.kb.season_id, self.board.stage),
                            Color::hex(0xe2e8f0),
                            Color::hex(0x192740),
                        ),
                        (format!("Lv.{}", self.board.level), cyan_col, cyan_col.alpha(0.14)),
                        (format!("{}G", self.board.gold), amber_light, amber_col.alpha(0.15)),
                        (
                            format!("{}HP", self.board.hp),
                            if self.board.hp <= 35 { red_col } else { green_light },
                            if self.board.hp <= 35 {
                                red_col.alpha(0.16)
                            } else {
                                green_col.alpha(0.14)
                            },
                        ),
                    ] {
                        ui.container(Style::row().px(6).py(2).bg(bg).rounded(5))
                            .children(|ui| {
                                ui.text(txt).text_size(11.0).font_medium().text_color(fg);
                            });
                    }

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
                            .button("关闭")
                            .icon(IconName::Close)
                            .icon_only()
                            .ghost()
                            .small()
                            .clicked()
                        {
                            clicked_ctrl = true;
                            self.overlay_visible = false;
                        }
                    }
                });

                // ------------------ 动态横幅 A：5 秒自主巡视时间窗倒计时条 ------------------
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
                                "巡视时间窗开启中 ({rem_sec:.1}s) · 已采集 {} 帧 | 按 Q 切看对手，再按 Alt+2 结束",
                                self.scout_captured_count
                            ))
                            .text_size(11.5)
                            .font_bold()
                            .text_color(green_light);
                        });
                        let bw = OVERLAY_WIDTH - 46.0;
                        ui.canvas(bw, 5).paint(move |p| {
                            let (w, h) = p.size();
                            p.rounded(Rect::new(0.0, 0.0, w, h), 2.5, Color::hex(0x0b1726));
                            p.rounded(Rect::new(0.0, 0.0, w * prog, h), 2.5, green_light);
                        });
                    });
                }

                // ------------------ 动态横幅 B：后台静默哨兵捕获到的战术突变金色提醒条 ------------------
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
                            ui.text(&alert.title)
                                .text_size(12.0)
                                .font_bold()
                                .text_color(a_col);
                            ui.spacer();
                            if !effective_lock {
                                if ui.button("立即重排剧本").primary().small().clicked() {
                                    clicked_ctrl = true;
                                    trigger_quick_ask = true;
                                }
                                if ui.button("忽略").ghost().small().clicked() {
                                    clicked_ctrl = true;
                                    dismiss_alert = true;
                                }
                            }
                        });
                        ui.text(&alert.detail).w_fill().text_size(11.5);
                    });
                }

                // ------------------ 动态横幅 B2：野怪回合 (1-3/1-4/2-7/3-7/4-7) 0-Token 留牌/卖牌吃息精算条 ------------------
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
                            ui.text(&pve_plan.headline)
                                .text_size(12.0)
                                .font_bold()
                                .text_color(green_light);
                            ui.spacer();
                            ui.badge("0 Token 本地精算").success();
                        });
                        ui.text(&pve_plan.detail_advice)
                            .w_fill()
                            .text_size(11.2)
                            .text_color(Color::hex(0xd1fae5));
                    });
                }

                // ------------------ 动态横幅 C：Alt+Q 悬浮单行提问框 + 4 枚救命困惑胶囊 ------------------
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
                            ui.text("你当前有什么困惑？（点选胶囊或输入回车，AI 将生成未来多回合解法）")
                                .text_size(11.5)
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

                        ui.row().w_fill().gap(6).children(|ui| {
                            let submitted = ui
                                .text_input(&mut self.user_question_draft)
                                .autofocus()
                                .placeholder("输入具体纠结，如：两家同行抢铁男该硬D还是转？回车发送")
                                .submitted();
                            if submitted && !self.user_question_draft.trim().is_empty() {
                                chosen_question = Some(self.user_question_draft.trim().to_string());
                            }
                            if ui.button("发送").primary().small().clicked()
                                && !self.user_question_draft.trim().is_empty()
                            {
                                clicked_ctrl = true;
                                chosen_question = Some(self.user_question_draft.trim().to_string());
                            }
                        });
                    });
                }

                if self.overlay_collapsed {
                    ui.text(format_args!(
                        "当前状态: {} · 按 Alt+1 生成剧本 / Alt+Q 提问 / Alt+2 巡视窗",
                        if self.has_active_playbook {
                            self.advice.primary_goal_badge.as_str()
                        } else {
                            "待进局"
                        }
                    ))
                    .w_fill()
                    .text_size(11.5)
                    .muted();
                    return;
                }

                // 尚未在实机对局中触发首次问策时：展示干净纯粹的实机待命舱（零假数据干扰）
                if !self.has_active_playbook {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(12)
                            .gap(6)
                            .bg(section_bg)
                            .border(1, Color::hex(0x1f314d))
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.icon(IconName::Sparkle).size(15).text_color(cyan_col);
                            ui.text("实机待命就绪 (零预设数据)")
                                .text_size(12.5)
                                .font_bold()
                                .text_color(cyan_col);
                        });
                        ui.text("1. 进入云顶无边框对局后，可将本窗口拖到顺眼位置并按 Alt+L 锁定鼠标穿透；\n2. 有疑惑时按 Alt+1 快问（或按 Alt+Q 点选问题胶囊），即刻生成未来 3~5 回合行动剧本；\n3. 交战过程将自动记录对手行为，空闲时亦可按 Alt+2 开启 5 秒无风险巡视窗。")
                            .w_fill()
                            .text_size(11.5)
                            .text_color(Color::hex(0xcbd5e1));

                        if !self.tracker.opponents.is_empty() {
                            ui.text(format_args!(
                                "后台已静默记录 {} 家交战/巡视对手 · {}",
                                self.tracker.opponents.len(),
                                self.next_opponent.hud_headline
                            ))
                            .w_fill()
                            .text_size(11.0)
                            .text_color(green_light);
                        }
                    });
                    return;
                }

                // ================== 板块 ①：核心定阵 / 霉运止损解惑结论 ==================
                let (goal_col, goal_icon) = match self.meta_report.primary_goal.kind {
                    PrimaryGoalKind::BailoutPivot => (red_col, IconName::Refresh),
                    PrimaryGoalKind::RollSearch => (amber_light, IconName::Zap),
                    PrimaryGoalKind::LevelUp => (green_light, IconName::ArrowUpRight),
                    PrimaryGoalKind::AdjustItems => (purple_col, IconName::Wrench),
                    PrimaryGoalKind::AdjustPositioning => (cyan_col, IconName::Locate),
                };

                ui.container(
                    Style::column()
                        .w_fill()
                        .p(10)
                        .gap(5)
                        .bg(section_bg)
                        .bg_gradient(Gradient::linear(90.0, goal_col.alpha(0.17), section_bg))
                        .border(1, goal_col.alpha(0.48))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.icon(goal_icon).size(15).text_color(goal_col);
                        ui.text("核心战略结论")
                            .text_size(12.0)
                            .font_medium()
                            .text_color(muted_col);
                        ui.container(
                            Style::row()
                                .px(8)
                                .py(2)
                                .bg(goal_col.alpha(0.18))
                                .border(1, goal_col.alpha(0.5))
                                .rounded(999),
                        )
                        .children(|ui| {
                            ui.text(&self.advice.primary_goal_badge)
                                .text_size(11.5)
                                .font_bold()
                                .text_color(goal_col);
                        });
                    });

                    ui.text(&self.advice.primary_goal_detail)
                        .w_fill()
                        .text_size(12.5)
                        .text_color(Color::hex(0xf8fafc));

                    if !self.advice.three_star_badge.is_empty() {
                        let ts_col = if self.advice.three_star_badge.contains("死卡")
                            || self.advice.three_star_badge.contains("未完成")
                        {
                            red_col
                        } else {
                            amber_light
                        };
                        ui.row().w_fill().items_center().gap(6).pt(2).children(|ui| {
                            if let Some(rep) = &self.three_star {
                                draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, &rep.target_name, 20);
                            } else {
                                ui.icon(IconName::Layers).size(13).text_color(ts_col);
                            }
                            ui.text(&self.advice.three_star_badge)
                                .w_fill()
                                .text_size(11.5)
                                .font_medium()
                                .text_color(ts_col);
                        });
                    }
                });

                // ================== 板块 ②：未来 3~5 回合分步时间轴剧本 ==================
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(10)
                        .gap(6)
                        .bg(section_bg)
                        .border(1, Color::hex(0x1f314d))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::Clock).size(15).text_color(cyan_col);
                        ui.text("未来多回合行动剧本 (抬头对表执行，无需每回合触发)")
                            .text_size(12.0)
                            .font_bold();
                    });

                    for (idx, step) in self.advice.timeline_steps.iter().enumerate() {
                        let step_col = match idx {
                            0 => green_light,
                            1 => amber_light,
                            _ => cyan_col,
                        };
                        ui.container(
                            Style::column()
                                .w_fill()
                                .px(9)
                                .py(6)
                                .gap(3)
                                .bg(Color::hex(0x09101d))
                                .border(1, step_col.alpha(0.32))
                                .rounded(7),
                        )
                        .children(|ui| {
                            ui.text(&step.stage_window)
                                .text_size(11.5)
                                .font_bold()
                                .text_color(step_col);
                            ui.text(&step.action_plan)
                                .w_fill()
                                .text_size(12.0)
                                .text_color(Color::hex(0xe2e8f0));
                        });
                    }
                });

                // ================== 板块 ③：持续留牌清单 & 运气差 D 不到牌平替止损预案 ==================
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(10)
                        .gap(7)
                        .bg(section_bg)
                        .border(1, Color::hex(0x1f314d))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::ShoppingBag).size(15).text_color(green_light);
                        ui.text("跨回合持续留牌目标 & 非酋D不到牌止损预案")
                            .text_size(12.0)
                            .font_bold();
                    });

                    if !self.meta_report.priority_hold_units.is_empty() {
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for hu in &self.meta_report.priority_hold_units {
                                let is_salvage = hu.role_tag.contains("平替");
                                let b_col = if is_salvage {
                                    amber_col.alpha(0.75)
                                } else {
                                    cost_border_color(hu.cost).alpha(0.55)
                                };
                                ui.container(
                                    Style::row()
                                        .px(6)
                                        .py(4)
                                        .gap(6)
                                        .items_center()
                                        .bg(Color::hex(0x09101d))
                                        .border(1, b_col)
                                        .rounded(8),
                                )
                                .children(|ui| {
                                    draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, &hu.name, 26);
                                    ui.column().gap(2).children(|ui| {
                                        ui.text(format_args!("{} · {}", hu.name, hu.role_tag))
                                            .text_size(11.0)
                                            .font_medium()
                                            .text_color(if is_salvage {
                                                amber_light
                                            } else {
                                                Color::hex(0xf1f5f9)
                                            });
                                        if !hu.recommended_items.is_empty() {
                                            ui.row().gap(2).children(|ui| {
                                                for it in hu.recommended_items.iter().take(3) {
                                                    if let Some(ibmp) = self.item_bitmaps.get(it) {
                                                        ui.image(ibmp).size(14, 14).alt(it).tooltip(it);
                                                    }
                                                }
                                            });
                                        }
                                    });
                                });
                            }
                        });
                    }

                    for branch in self.advice.if_then_branches.iter().take(2) {
                        let is_bail = branch.contains("非酋") || branch.contains("止损");
                        ui.text(branch)
                            .w_fill()
                            .text_size(11.5)
                            .text_color(if is_bail {
                                amber_light
                            } else {
                                Color::hex(0xcbd5e1)
                            });
                    }
                });

                // ================== 板块 ④：下轮候选对手 & 对手行为克制策略 ==================
                let win_pct = self.matchup.win_probability_pct.clamp(5.0, 96.0);
                let win_col = if win_pct >= 62.0 {
                    green_light
                } else if win_pct >= 42.0 {
                    amber_light
                } else {
                    red_col
                };

                ui.container(
                    Style::column()
                        .w_fill()
                        .p(10)
                        .gap(5)
                        .bg(section_bg)
                        .border(1, Color::hex(0x1f314d))
                        .rounded(10),
                )
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::Compass).size(15).text_color(cyan_col);
                        ui.text("下轮对手 & 行为克制").text_size(12.0).font_bold();
                        ui.spacer();
                        ui.text(format_args!("当前战力胜率 {win_pct:.0}%"))
                            .text_size(11.5)
                            .font_bold()
                            .text_color(win_col);
                    });

                    ui.text(&self.next_opponent.hud_headline)
                        .w_fill()
                        .text_size(11.5)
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
                                        .py(3)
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
                                        .text_size(11.0)
                                        .font_medium();
                                    if !b_str.is_empty() {
                                        ui.text(format_args!("· {b_str}"))
                                            .text_size(10.5)
                                            .text_color(amber_light);
                                    }
                                });
                            }
                        });
                    }

                    if !self.next_opponent.behavior_counter_headline.is_empty() {
                        ui.text(&self.next_opponent.behavior_counter_headline)
                            .w_fill()
                            .text_size(11.5)
                            .text_color(green_light);
                    }
                });

                ui.text("Alt+1 快问多回合剧本 · Alt+Q 带困惑提问 · Alt+2 5s巡视窗 · Alt+L 穿透")
                    .w_fill()
                    .text_size(10.5)
                    .text_color(Color::hex(0x64748b));
            });

        if !effective_lock && card_resp.pressed() && !clicked_ctrl && !self.question_box_open {
            ui.drag_window();
        }
        if dismiss_alert {
            self.sentinel.active_alert = None;
        }
        if trigger_quick_ask {
            self.sentinel.active_alert = None;
            self.spawn_ask_ai(true, None);
        }
        if let Some(q) = chosen_question {
            self.submit_question_and_restore_lock(q);
        }
        if !self.overlay_visible {
            ui.hide_window();
        }

        let desired_h = (card_resp.rect().h + 8.0).ceil().clamp(58.0, 910.0);
        let (_, cur_h) = ui.window_size();
        if (cur_h - desired_h).abs() > 2.5 {
            ui.set_window_size(OVERLAY_WIDTH, desired_h);
        }
    }

    // ======================= Window 1: 海克斯深空 4-Tab 主控面板 =======================
    fn render_main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().p(18).gap(14).children(|ui| {
            // ------------------ 顶部海克斯渐变控制舱 (精简清爽：品牌区 + 对局快捷三键) ------------------
            ui.container(
                Style::column()
                    .w_fill()
                    .px(18)
                    .py(14)
                    .gap(10)
                    .bg(Color::hex(0x0d1729))
                    .bg_gradient(Gradient::linear(
                        110.0,
                        Color::hex(0x102342),
                        Color::hex(0x0b1322),
                    ))
                    .border(1, Color::hex(0x233859))
                    .rounded(14)
                    .box_shadow(BoxShadow::new(14, Color::hex(0x000000).alpha(0.35)).offset(0, 4)),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(12).children(|ui| {
                    if let Some(icon) = &self.app_icon {
                        ui.image(icon)
                            .size(44, 44)
                            .alt("TFT Harness²")
                            .tooltip("TFT Harness² · Apple Icon Composer Liquid Glass 定制徽标");
                    } else {
                        ui.container(
                            Style::row()
                                .w(40)
                                .h(40)
                                .center()
                                .bg(Color::hex(0x0ea5e9).alpha(0.18))
                                .border(1, Color::hex(0x38bdf8).alpha(0.6))
                                .rounded(10),
                        )
                        .children(|ui| {
                            ui.icon(IconName::Zap)
                                .size(20)
                                .text_color(Color::hex(0x38bdf8));
                        });
                    }

                    ui.column().gap(2).children(|ui| {
                        ui.row().items_center().gap(8).children(|ui| {
                            ui.heading("TFT Harness² — 按需多回合战术剧本参谋");
                            ui.badge(format_args!(
                                "{} · {}",
                                self.kb.season_id, self.kb.season_rules.season_name
                            ))
                            .primary();
                        });
                        ui.text(format_args!(
                            "补丁 {} · 本地弈子 {} / 羁绊 {} · 头像 {} / 装备贴图 {}",
                            self.kb.version,
                            self.kb.champions.len(),
                            self.kb.traits.len(),
                            self.champ_bitmaps.len(),
                            self.item_bitmaps.len()
                        ))
                        .text_sm()
                        .muted();
                    });

                    ui.spacer();

                    if (self.kb.champions.is_empty() || self.needs_season_chess_sync)
                        && self.active_tab != 3
                        && ui
                            .button("前往同步版本棋子")
                            .icon(IconName::Sync)
                            .outline()
                            .small()
                            .clicked()
                    {
                        self.active_tab = 3;
                    }

                    if ui
                        .button("AI问策 (Alt+1)")
                        .icon(IconName::Sparkle)
                        .primary()
                        .small()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_ask_ai(true, None);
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
                        .button(if self.overlay_locked { "解锁HUD" } else { "锁定穿透" })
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
                        .px(12)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .bg(Color::hex(0x080e1a).alpha(0.75))
                        .border(1, Color::hex(0x1a2942))
                        .rounded(8),
                )
                .children(|ui| {
                    if self.busy || self.scout_window_cancel.is_some() {
                        ui.spinner().size(14);
                    } else {
                        ui.icon(IconName::Info)
                            .size(14)
                            .text_color(Color::hex(0x38bdf8));
                    }
                    ui.text(&self.status_banner).w_fill().text_sm();
                });
            });

            // 满宽 5-Tab 导航栏（新增独立的棋子数值、推荐装备与多羁绊强度对比专舱）
            ui.segmented(&mut self.active_tab)
                .large()
                .w_fill()
                .children(|g| {
                    g.item(0, "1. 快捷键与对手档案")
                        .icon(IconName::Keyboard);
                    g.item(1, "2. OP.GG 推荐阵容")
                        .icon(IconName::Sparkle);
                    g.item(2, "3. 棋子数值与强度对比")
                        .icon(IconName::Compass);
                    g.item(3, "4. 版本与数据同步")
                        .icon(IconName::Sync);
                    g.item(4, "5. API Key 与代理设置")
                        .icon(IconName::Settings);
                });

            ui.scroll().fill().children(|ui| match self.active_tab {
                0 => self.render_tab_guide_and_opponents(ui),
                1 => self.render_tab_opgg_gallery(ui),
                2 => self.render_tab_unit_compare(ui),
                3 => self.render_tab_sync_center(ui),
                _ => self.render_tab_settings_cockpit(ui),
            });
        });
    }

    // ----------------------- Tab 1: 按需问策键帽说明 + 本局对手行为自动侧写档案表 -----------------------
    fn render_tab_guide_and_opponents(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(16).pb(24).children(|ui| {
            // 模块一：2×3 立体键帽速查网格
            ui.column().w_fill().gap(10).children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Keyboard)
                        .size(18)
                        .text_color(Color::hex(0x38bdf8));
                    ui.heading("按需问策 & 双模无风险巡视快捷键");
                    ui.badge("平时后台静默零打扰 · 一次问策管用 3~5 回合").success();
                });

                let hotkey_rows = [
                    [
                        (
                            IconName::Sparkle,
                            Color::hex(0x38bdf8),
                            "1",
                            "一键发起 AI 多回合剧本问策",
                            "在选完海克斯、野怪爆装或不知该D还是拉人口时按下：结合当前画面与后台已自动记录的对手行为，一次性生成未来 3~5 回合时间轴剧本与非酋止损预案。",
                        ),
                        (
                            IconName::MessageCircle,
                            Color::hex(0xfbbf24),
                            "Q",
                            "唤出悬浮快捷提问框 & 止损胶囊",
                            "有具体纠结（如点选【运气差D不到Key牌怎么止损变阵？】或打字提问）时按下：在悬浮窗直接点选/回车发问，回答完自动恢复鼠标穿透。",
                        ),
                    ],
                    [
                        (
                            IconName::Eye,
                            Color::hex(0x4ade80),
                            "2",
                            "双模无风险巡视 (WeGame一图扫 + 5s连拍窗)",
                            "完全可选、零模拟按键：开了 WeGame 全场面板时按一下一图秒扫 7 家；未开面板时开启 5 秒静默连拍窗，你自己按 Q 滚一圈自动去重记满各家站位习惯与卡池。",
                        ),
                        (
                            IconName::Lock,
                            Color::hex(0xc084fc),
                            "L",
                            "悬浮窗【鼠标穿透锁定 / 解锁自由拖动】",
                            "解锁时可按住拖到任意位置或点折叠收起为迷你条；按 Alt+L 锁定后开启 100% 鼠标穿透，绝不挡游戏内右键操作。",
                        ),
                    ],
                    [
                        (
                            IconName::FloatingWindow,
                            Color::hex(0x94a3b8),
                            "H",
                            "随时显示 / 隐藏右上角剧本悬浮窗",
                            "一键显隐右上角多回合战术剧本窗口。",
                        ),
                        (
                            IconName::RotateCcw,
                            Color::hex(0xf87171),
                            "0",
                            "新对局重置 & 沉淀对手行为学习策略",
                            "开新局前按下：清空旧局记牌与排除池，并将本局掉血偏差与对手抢牌生态经验写入当前赛季自进化库。",
                        ),
                    ],
                ];

                for pair in hotkey_rows {
                    ui.row().w_fill().gap(12).items_stretch().children(|ui| {
                        for (icon, accent, key_char, title, desc) in pair {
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
                                    ui.row().items_center().gap(4).children(|ui| {
                                        ui.kbd("Alt");
                                        ui.text("+").text_sm().muted();
                                        ui.kbd(key_char);
                                    });
                                });
                                ui.text(desc).w_fill().text_sm().muted();
                            });
                        }
                    });
                }
            });

            // 模块二：本局自动记录的对手阵容 & 行为习惯侧写看板（不开主动巡视也会在 PVP 战斗中自动积累！）
            ui.container(
                Style::column()
                    .w_fill()
                    .p(16)
                    .gap(10)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(12),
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
                        .button("基于当前采集画面生成剧本")
                        .icon(IconName::Refresh)
                        .outline()
                        .small()
                        .clicked()
                    {
                        self.has_active_playbook = true;
                        self.recompute_local(None);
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

    // ----------------------- Tab 2: OP.GG 推荐阵容馆 (纯粹浏览与搜索) -----------------------
    fn render_tab_opgg_gallery(&mut self, ui: &mut Ui<'_>) {
        let mut jump_to_sync_tab = false;
        let total_sample = self
            .kb
            .opgg_decks
            .first()
            .map(|d| d.total_matches)
            .unwrap_or(self.auto_sync_report.opgg_sample_size);

        ui.column().w_fill().gap(14).pb(24).children(|ui| {
            ui.container(
                Style::row()
                    .w_fill()
                    .p(14)
                    .gap(14)
                    .items_center()
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(12),
            )
            .children(|ui| {
                ui.icon(IconName::Lightbulb)
                    .size(20)
                    .text_color(Color::hex(0xfbbf24));
                ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                    ui.row().items_center().gap(8).children(|ui| {
                        ui.text("公式棋谱仅作构筑大方向与主 C 神装参考！").font_bold();
                        ui.badge(format_args!("共 {} 套阵容", self.kb.opgg_decks.len()))
                            .primary();
                        if total_sample > 0 {
                            ui.badge(format_args!(
                                "样本 {:.1} 万场",
                                (total_sample as f64) / 10000.0
                            ))
                            .success();
                        }
                    });
                    ui.text("实战若遇到运气差 D 不到主 C、提前白嫖高费 Key 牌或同行撞车，请按 Alt+1 / Alt+Q 动态推演；如需更新最新阵容请切至「4. 版本与数据同步」。")
                        .w_fill()
                        .text_sm()
                        .muted();
                });

                ui.container(Style::row().w(260)).children(|ui| {
                    ui.text_input(&mut self.deck_search_query)
                        .icon(IconName::Search)
                        .clearable()
                        .placeholder("搜索阵容或弈子 (如: 烬 / 洛 / OP)");
                });
            });

            let query = self.deck_search_query.trim().to_lowercase();
            let mut shown_count = 0usize;

            for (idx, dk) in self.kb.opgg_decks.iter().enumerate() {
                if !query.is_empty() {
                    let hit_name = dk.name_cn.to_lowercase().contains(&query)
                        || dk.op_tier.to_lowercase().contains(&query);
                    let hit_unit = dk
                        .final_units
                        .iter()
                        .any(|u| u.name.to_lowercase().contains(&query));
                    if !hit_name && !hit_unit {
                        continue;
                    }
                }
                shown_count += 1;

                let is_op = dk.op_tier.eq_ignore_ascii_case("OP");
                let tier_grad = if is_op {
                    Gradient::linear(135.0, Color::hex(0xf59e0b), Color::hex(0xd97706))
                } else {
                    Gradient::linear(135.0, Color::hex(0x0ea5e9), Color::hex(0x2563eb))
                };
                let card_border = if is_op {
                    Color::hex(0xf59e0b).alpha(0.42)
                } else {
                    Color::hex(0x1e2f4a)
                };

                ui.key(("opgg_card", idx), |ui| {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(16)
                            .gap(12)
                            .bg(Color::hex(0x0d1524))
                            .border(1, card_border)
                            .rounded(14),
                    )
                    .children(|ui| {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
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
                                .text_size(16.0)
                                .font_bold();

                            ui.badge(format_args!("均排 {:.2}", dk.avg_placement)).primary();
                            ui.badge(format_args!("大成 {:.2}", dk.full_cap_avg_placement))
                                .success();
                            ui.badge(format_args!("吃鸡 {:.1}%", dk.win_rate_pct));
                            ui.badge(format_args!("前四 {:.1}%", dk.top4_rate_pct));

                            ui.spacer();

                            if !dk.team_code.is_empty()
                                && ui
                                    .button("复制阵容码进游戏")
                                    .icon(IconName::Copy)
                                    .primary()
                                    .small()
                                    .clicked()
                            {
                                ui.copy_text(&dk.team_code);
                                self.status_banner = format!(
                                    "已复制【{}】官方阵容规划码，可在云顶客户端阵容规划器直接粘贴作为参考！",
                                    dk.name_cn
                                );
                            }
                        });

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
                ui.empty("当前暂无匹配的参考阵容")
                    .icon(IconName::Search)
                    .description("若刚切换到新的大版本或需要刷新最新排位阵容，请前往「4. 版本与数据同步」专舱操作。");
                ui.row().center().children(|ui| {
                    if ui
                        .button("前往「4. 版本与数据同步」专舱")
                        .icon(IconName::Sync)
                        .primary()
                        .clicked()
                    {
                        jump_to_sync_tab = true;
                    }
                });
            }
        });

        if jump_to_sync_tab {
            self.active_tab = 3;
        }
    }

    // ----------------------- Tab 3: 棋子数值检索、真彩推荐神装 & 多羁绊强度对比实验台 -----------------------
    fn render_tab_unit_compare(&mut self, ui: &mut Ui<'_>) {
        if self.kb.champions.is_empty() {
            let mut go_sync = false;
            ui.column().w_fill().p(24).gap(12).items_center().children(|ui| {
                ui.empty("当前选中的大版本尚未同步本地棋子库")
                    .icon(IconName::Download)
                    .description("请先前往「4. 版本与数据同步」一键同步当前大版本的弈子三维、羁绊与头像贴图。");
                if ui
                    .button("前往「4. 版本与数据同步」同步棋子")
                    .icon(IconName::Sync)
                    .primary()
                    .clicked()
                {
                    go_sync = true;
                }
            });
            if go_sync {
                self.active_tab = 3;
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
                    .rounded(14),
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
                        .rounded(14),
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
                .rounded(14),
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
                    .rounded(10),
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
                    .rounded(10),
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
                    .rounded(10),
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
                .rounded(7),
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
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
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
                        ("海克斯强化符文", format!("{} 枚", self.kb.augments.len())),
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

            // ==================== 舱 2：OP.GG 高分段推荐阵容独立实时同步 ====================
            ui.container(
                Style::column()
                    .w_fill()
                    .p(18)
                    .gap(14)
                    .bg(Color::hex(0x0d1524))
                    .border(1, Color::hex(0x1e2f4a))
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Sparkle)
                        .size(20)
                        .text_color(Color::hex(0x38bdf8));
                    ui.heading("OP.GG 排位高分段推荐阵容实时同步");
                    ui.badge(format_args!("当前 {} 套阵容", self.kb.opgg_decks.len()))
                        .primary();
                    if total_sample > 0 {
                        ui.badge(format_args!(
                            "统计样本 {:.1} 万场",
                            (total_sample as f64) / 10000.0
                        ))
                        .success();
                    }
                    ui.badge(format_args!("同步状态: {opgg_sync_time}"));
                });

                let route_tip = match normalize_proxy_url(&self.cfg.proxy_url) {
                    Some(norm) => format!(
                        "当前网络通道：将通过你在「5. API Key 与代理设置」配置的独立代理 ({norm}) 实时请求 OP.GG MCP 接口（不影响国服游戏直连）。"
                    ),
                    None => "当前网络通道：直连模式请求 OP.GG MCP 接口（若直连超时，可在「5. API Key 与代理设置」填入本地代理端口）。".to_string(),
                };
                ui.text(route_tip).w_fill().text_sm().muted();

                ui.flow().w_fill().items_center().gap(10).children(|ui| {
                    if ui
                        .button("立即实时同步 OP.GG 最新阵容")
                        .icon(IconName::Sync)
                        .primary()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_sync_opgg_realtime();
                    }

                    if ui
                        .button("一键全量同步 (当前版本棋子 + OP.GG 阵容)")
                        .icon(IconName::Refresh)
                        .outline()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_season_sync(true);
                    }

                    if !self.kb.opgg_decks.is_empty()
                        && ui
                            .button("查看已同步的 OP.GG 阵容馆 →")
                            .icon(IconName::Sparkle)
                            .ghost()
                            .clicked()
                    {
                        self.active_tab = 1;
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
                    .rounded(14),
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
                    .rounded(14),
            )
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Timer)
                        .size(19)
                        .text_color(Color::hex(0x4ade80));
                    ui.heading("战术突变触发方式 & 巡视时间窗时长");
                });

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.6))).children(|ui| {
                        ui.field("当后台嗅探到【海克斯 / 天胡Key牌 / D不到牌止损 / 残血】时：")
                            .children(|ui| {
                                if ui
                                    .select(&mut self.cfg.pivot_trigger_mode, &PIVOT_MODE_CHOICES)
                                    .changed()
                                {
                                    self.sentinel_enabled_flag
                                        .store(self.cfg.pivot_trigger_mode != 2, Ordering::Relaxed);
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
                    .rounded(14),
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

                ui.row().gap(8).children(|ui| {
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
                        }
                    }
                });

                ui.field("独立代理地址 (支持 http://, https://, socks5://)").children(|ui| {
                    ui.text_input(&mut self.cfg.proxy_url)
                        .icon(IconName::Link)
                        .clearable()
                        .placeholder("例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808");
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
                    .rounded(14),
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

                ui.row().gap(8).children(|ui| {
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
                        }
                    }
                });

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.4))).children(|ui| {
                        ui.field("API Base URL").children(|ui| {
                            ui.text_input(&mut self.cfg.llm.base_url)
                                .icon(IconName::Globe)
                                .clearable();
                        });
                    });
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.field("模型名称 (Model)").children(|ui| {
                            ui.text_input(&mut self.cfg.llm.model)
                                .icon(IconName::Cpu)
                                .clearable();
                        });
                    });
                });

                ui.field("API Key (点击右侧眼睛图标可显隐明文)").children(|ui| {
                    ui.text_input(&mut self.cfg.llm.api_key)
                        .icon(IconName::Key)
                        .password()
                        .revealable()
                        .clearable()
                        .placeholder("sk-...");
                });

                ui.row().w_fill().gap(12).children(|ui| {
                    ui.container(Style::column().w(Sizing::Grow(1.4))).children(|ui| {
                        ui.field("游戏窗口标题关键字").children(|ui| {
                            ui.text_input(&mut self.cfg.capture.window_keyword)
                                .icon(IconName::Monitor)
                                .clearable()
                                .placeholder("League of Legends");
                        });
                    });
                    ui.container(Style::column().w(Sizing::Grow(1.0))).children(|ui| {
                        ui.field("备用抓屏显示器").children(|ui| {
                            ui.select(&mut self.cfg.capture.monitor_index, &MONITOR_CHOICES);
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
                        self.spawn_ask_ai(true, None);
                    }
                    HotkeyAction::OpenQuestionBox => {
                        self.open_floating_question_box();
                        app.open_window(Self::overlay_window(), Self::overlay_options(false));
                    }
                    HotkeyAction::ToggleScoutWindow => {
                        self.toggle_scout_time_window();
                    }
                    HotkeyAction::AskThreeStarFocus => {
                        self.spawn_ask_ai(
                            true,
                            Some("结合当前同行卡池与经济，这把如何规划追三星五费/七费的多回合路线？".into()),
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
                BgMessage::AnalysisCompleted(bundle, vision_opt) => {
                    self.busy = false;
                    let mut note = String::new();
                    if let Some((updated_board, ext)) = vision_opt {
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
                        note = ext.summary_note;
                    }
                    self.sentinel.mark_plan_refreshed(&self.board);

                    let top_id = bundle
                        .meta_report
                        .top_recommendations
                        .first()
                        .map(|r| r.deck.id.clone())
                        .unwrap_or_default();
                    let top_name = bundle
                        .meta_report
                        .top_recommendations
                        .first()
                        .map(|r| r.deck.name_cn.clone())
                        .unwrap_or_default();

                    let evo_msg = self.learner.observe_turn(
                        &self.base_dir,
                        &self.board,
                        &bundle.matchup,
                        &top_id,
                        &top_name,
                    );

                    self.has_active_playbook = true;
                    self.advice = bundle.advice;
                    self.three_star = bundle.three_star;
                    self.matchup = bundle.matchup;
                    self.quests = bundle.quests;
                    self.meta_report = bundle.meta_report;
                    self.next_opponent = bundle.next_opponent;
                    self.status_banner = match (evo_msg, note.is_empty()) {
                        (Some(em), _) => format!("多回合剧本已生成 · 自进化捕获: {em}"),
                        (None, true) => "未来 3~5 回合时间轴剧本与非酋止损预案已更新".into(),
                        (None, false) => format!("剧本已更新 · {note}"),
                    };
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
                BgMessage::PassiveSentinelTick(snap_board, ext) => {
                    // 1. 平时静默更新盘面状态与 PVP 交战对手行为档案（绝不覆盖当前多回合剧本！）
                    if !snap_board.stage.is_empty() {
                        self.board.stage = snap_board.stage;
                    }
                    self.board.level = snap_board.level;
                    self.board.gold = snap_board.gold;
                    self.board.hp = snap_board.hp;
                    if !snap_board.shop_cards.is_empty() {
                        self.board.shop_cards = snap_board.shop_cards;
                    }
                    if !snap_board.bench_units.is_empty() {
                        self.board.bench_units = snap_board.bench_units;
                    }
                    if !snap_board.ally_units.is_empty() {
                        self.board.ally_units = snap_board.ally_units;
                    }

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
                    self.next_opponent = self.tracker.predict_next_opponents();

                    // 2. 嗅探是否出现颠覆性战术转折点（海克斯 / 天胡Key牌 / D不到牌止损 / 残血 / 对手冲三星高费）
                    if let Some( new_alert ) = self.sentinel.evaluate_triggers(
                        &self.kb,
                        &self.board,
                        &self.tracker,
                        &ext.detected_augment_choices,
                    ) {
                        let _: PivotAlert = new_alert;
                        if self.cfg.pivot_trigger_mode == 1 && !self.busy {
                            self.spawn_ask_ai(false, None);
                        }
                    }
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
