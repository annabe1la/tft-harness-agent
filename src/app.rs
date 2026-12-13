use crate::auto_sync::{AutoSyncEngine, AutoSyncReport};
use crate::combat_sim::CombatMatchupReport;
use crate::config::{AppConfig, normalize_proxy_url};
use crate::economy::ThreeStarReport;
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::{KnowledgeBase, OpggUnitBuild};
use crate::llm::LlmClient;
use crate::matchmaking::{MatchmakingTracker, NextOpponentPrediction};
use crate::meta_advisor::{DynamicMetaReport, PrimaryGoalKind};
use crate::quest_solver::SpecialQuestInsight;
use crate::self_learner::SelfLearner;
use crate::sentinel::{PivotAlert, PivotTriggerKind, TacticalSentinel};
use crate::state::{BoardState, ScoutLedger};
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
    pub user_question_draft: String,
    pub question_box_open: bool,
    pub lock_state_before_question: bool,

    /// Alt+2 主动巡视时间窗运行控制
    pub scout_window_cancel: Option<Arc<AtomicBool>>,
    pub scout_remaining_ms: u64,
    pub scout_captured_count: usize,

    pub status_banner: String,
    pub busy: bool,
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

        let kb = KnowledgeBase::load_season(&base_dir, &cfg.active_season_id);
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

        Self {
            base_dir,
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
            user_question_draft: String::new(),
            question_box_open: false,
            lock_state_before_question: false,
            scout_window_cancel: None,
            scout_remaining_ms: 0,
            scout_captured_count: 0,
            status_banner: "实机待命就绪 · 进入云顶对局后按 Alt+1 生成多回合剧本，或按 Alt+Q 提问 / Alt+2 开巡视窗".into(),
            busy: false,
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

    pub fn overlay_options(locked: bool) -> Options {
        let dark = hextech_dark_theme();
        Options::new("TFT Harness Playbook HUD")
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
            .themes(dark, dark)
    }

    /// 毫秒级热切换大版本 / 赛季独立档案（弈子、羁绊、概率规则、自学习权重同步切换）
    fn switch_active_season(&mut self, new_season_id: String) {
        self.cfg.active_season_id = new_season_id.clone();
        let _ = self.cfg.save(&self.base_dir);
        self.kb = KnowledgeBase::load_season(&self.base_dir, &new_season_id);
        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &self.kb);
        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &self.kb);
        self.learner = SelfLearner::load_for_season(&self.base_dir, &self.kb.season_id);
        if self.has_active_playbook {
            self.recompute_local(None);
        }
        self.status_banner = format!(
            "已切换大版本档案至【{} · {}】(补丁 {} · {}弈子 / {}羁绊)",
            self.kb.season_id,
            self.kb.season_rules.season_name,
            self.kb.version,
            self.kb.champions.len(),
            self.kb.traits.len()
        );
    }

    /// 触发国服全量小版本 & 羁绊变动同步（支持启动静默检查与用户点击【主动同步小版本】按钮）
    fn spawn_season_sync(&mut self, is_manual: bool) {
        if is_manual {
            if self.busy {
                return;
            }
            self.busy = true;
            self.status_banner =
                "正在主动同步国服最新小版本（弈子三维 + 特质/职业羁绊 + 装备 + 符文 + OP.GG 阵容）...".into();
        }
        let base_dir = self.base_dir.clone();
        let cur_season = self.cfg.active_season_id.clone();
        let proxy_url = self.cfg.proxy_url.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            match AutoSyncEngine::run_season_sync(&base_dir, &cur_season, &proxy_url) {
                Ok((new_kb, rep)) => {
                    let _ = tx.send(BgMessage::SeasonSynced {
                        kb: new_kb,
                        report: rep,
                        is_manual,
                    });
                }
                Err(e) => {
                    if is_manual {
                        let _ = tx.send(BgMessage::StatusNotice(format!("主动同步小版本失败: {e}")));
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
                // ------------------ 顶栏：盘面胶囊 + 折叠/提问/穿透控制 ------------------
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    if effective_lock {
                        ui.icon(IconName::Lock).size(14).text_color(cyan_col);
                    } else {
                        ui.icon(IconName::Move).size(14).text_color(amber_light);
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

    // ======================= Window 1: 海克斯深空 3-Tab 主控面板 =======================
    fn render_main(&mut self, ui: &mut Ui<'_>) {
        let mut switched_season: Option<String> = None;

        ui.column().fill().p(18).gap(14).children(|ui| {
            // ------------------ 顶部海克斯渐变控制舱 (含大版本切换 + 主动同步小版本) ------------------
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
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.container(
                        Style::row()
                            .w(38)
                            .h(38)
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

                    ui.column().gap(2).children(|ui| {
                        ui.heading("TFT Harness² — 按需多回合战术剧本参谋");
                        ui.text(format_args!(
                            "大版本: {} · 补丁 {} · 本地头像 {} / 装备贴图 {}",
                            self.kb.season_rules.season_name,
                            self.kb.version,
                            self.champ_bitmaps.len(),
                            self.item_bitmaps.len()
                        ))
                        .text_sm()
                        .muted();
                    });

                    ui.spacer();

                    // 【新增】顶栏大版本 / 多赛季热切换下拉框
                    if !self.season_options.is_empty() {
                        let mut cur_sid = self.cfg.active_season_id.clone();
                        if ui.select(&mut cur_sid, &self.season_options).w(245).changed() {
                            switched_season = Some(cur_sid);
                        }
                    }

                    // 【新增】主动同步最新小版本 & 季中羁绊变动按钮
                    if ui
                        .button("主动同步小版本")
                        .icon(IconName::Sync)
                        .outline()
                        .small()
                        .disabled(self.busy)
                        .tooltip("立即拉取国服最新热补丁弈子数值、羁绊增删改与 OP.GG 阵容")
                        .clicked()
                    {
                        self.spawn_season_sync(true);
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

            // 满宽 3-Tab 导航栏
            ui.segmented(&mut self.active_tab)
                .large()
                .w_fill()
                .children(|g| {
                    g.item(0, "1. 快捷键、使用说明与对手行为档案")
                        .icon(IconName::Keyboard);
                    g.item(1, "2. OP.GG 推荐阵容 (仅作参考)").icon(IconName::Sparkle);
                    g.item(2, "3. API Key、独立代理与多版本设置")
                        .icon(IconName::Settings);
                });

            ui.scroll().fill().children(|ui| match self.active_tab {
                0 => self.render_tab_guide_and_opponents(ui),
                1 => self.render_tab_opgg_gallery(ui),
                _ => self.render_tab_settings_cockpit(ui),
            });
        });

        if let Some(new_sid) = switched_season {
            self.switch_active_season(new_sid);
        }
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

    // ----------------------- Tab 2: OP.GG 推荐阵容馆 (仅作参考) -----------------------
    fn render_tab_opgg_gallery(&mut self, ui: &mut Ui<'_>) {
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
                    ui.text("公式棋谱仅作构筑大方向与主 C 神装参考！")
                        .font_bold();
                    ui.text("实战若遇到运气差 D 不到主 C、提前白嫖其他高费 Key 牌或同行撞车，请按 Alt+1 / Alt+Q 让右上角悬浮窗为你生成动态变阵与止损剧本。")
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
                ui.empty("未找到匹配的参考阵容")
                    .icon(IconName::Search)
                    .description("当前赛季档案暂无匹配阵容（若刚切到新赛季，可点击顶栏【主动同步小版本】在线拉取）。");
            }
        });
    }

    // ----------------------- Tab 3: 多版本管理、触发策略、独立代理与 API Key 配置舱 -----------------------
    fn render_tab_settings_cockpit(&mut self, ui: &mut Ui<'_>) {
        let mut season_to_switch: Option<String> = None;

        ui.column().w_fill().gap(16).pb(24).children(|ui| {
            // 舱 1：大版本（多赛季 / 季中羁绊改版）档案切换与主动小版本热同步舱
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
                    ui.icon(IconName::Layers)
                        .size(19)
                        .text_color(Color::hex(0xc084fc));
                    ui.heading("大版本（多赛季 / 季中羁绊改版）切换 & 小版本主动同步");
                    ui.badge(format_args!(
                        "当前激活: {} (补丁 {} · {}羁绊 / {}符文)",
                        self.kb.season_id,
                        self.kb.version,
                        self.kb.traits.len(),
                        self.kb.augments.len()
                    ))
                    .primary();
                });

                ui.text("支持在不同赛季、限时返场赛季及季中羁绊大改版快照间一键切换。遇到季中大型羁绊重做前，可先点击【归档当前版本快照】保留旧版档案，再点击【主动同步最新小版本 & 羁绊变动】拉取新版。")
                    .w_fill()
                    .text_sm()
                    .muted();

                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    if !self.season_options.is_empty() {
                        let mut cur_sid = self.cfg.active_season_id.clone();
                        if ui.select(&mut cur_sid, &self.season_options).w(340).changed() {
                            season_to_switch = Some(cur_sid);
                        }
                    }

                    if ui
                        .button("主动同步最新小版本 & 羁绊变动")
                        .icon(IconName::Sync)
                        .primary()
                        .disabled(self.busy)
                        .clicked()
                    {
                        self.spawn_season_sync(true);
                    }

                    if ui
                        .button("归档保存当前版本快照")
                        .icon(IconName::Archive)
                        .outline()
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

                if !self.auto_sync_report.trait_diffs_detected.is_empty() {
                    ui.text("最新捕获的季中羁绊变动 Diff：").text_sm().font_bold();
                    for td in self.auto_sync_report.trait_diffs_detected.iter().take(5) {
                        ui.text(format_args!("  • {td}")).w_fill().text_sm();
                    }
                }
                if !self.auto_sync_report.stat_diffs_detected.is_empty() {
                    ui.text("最新捕获的弈子数值热补丁 Diff：").text_sm().font_bold();
                    for sd in self.auto_sync_report.stat_diffs_detected.iter().take(5) {
                        ui.text(format_args!("  • {sd}")).w_fill().text_sm();
                    }
                }
            });

            // 舱 2：按需触发与巡视时间窗策略舱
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

        if let Some(sid) = season_to_switch {
            self.switch_active_season(sid);
        }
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
                } => {
                    self.busy = false;
                    self.season_options = build_season_select_options(&self.base_dir);
                    if is_manual || new_kb.season_id == self.cfg.active_season_id {
                        self.cfg.active_season_id = new_kb.season_id.clone();
                        let _ = self.cfg.save(&self.base_dir);
                        self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &new_kb);
                        self.item_bitmaps = load_item_bitmaps(&self.base_dir, &new_kb);
                        self.kb = new_kb;
                        if self.has_active_playbook {
                            self.recompute_local(None);
                        }
                    }
                    self.status_banner = report.status_summary.clone();
                    self.auto_sync_report = report;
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
