use crate::auto_sync::{AutoSyncEngine, AutoSyncReport};
use crate::combat_sim::CombatMatchupReport;
use crate::config::AppConfig;
use crate::economy::ThreeStarReport;
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::KnowledgeBase;
use crate::llm::LlmClient;
use crate::meta_advisor::{DualBrainMetaReport, StrategyPhase};
use crate::quest_solver::SpecialQuestInsight;
use crate::self_learner::SelfLearner;
use crate::state::{BoardCellZone, BoardState, ScoutLedger, UnitInstance};
use crate::vision::VisionPipeline;
use cpui::{App, AppControl, Appearance, Bitmap, Color, Locale, Options, Style, Theme, Ui, Waker, Window};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

const OVERLAY_WIDTH: f32 = 460.0;

#[derive(Debug)]
pub enum BgMessage {
    HotkeyTriggered(HotkeyAction),
    AnalysisCompleted(Box<FullAnalysisBundle>, Option<BoardState>, String),
    ScoutCompleted(BoardState, BTreeMap<String, i32>),
    StatusNotice(String),
    SilentAutoSynced(KnowledgeBase, AutoSyncReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    AnalyzeGeneral,
    ScoutOpponent,
    ThreeStarFocus,
    ResetMatch,
    ToggleOverlay,
    ToggleOverlayLock,
}

const QUEST_MODES: [(usize, &str); 6] = [
    (0, "五杀乐队 (7五杀+Lv10+光明使者单场5杀)"),
    (1, "真实伤害 (5真伤+严格胜负序列控场)"),
    (2, "心之钢 (7心之钢+四维伤害/治疗木桶)"),
    (3, "K/DA (场上K/DA总星级达 21 星)"),
    (4, "史密奇7费解锁 (Lv9凑满9非独占羁绊)"),
    (5, "无特殊任务 (常规双擎胜负推演)"),
];

const STAGES_QUICK: [(usize, &str); 6] = [
    (0, "2-1 (前期定方向 - OP.GG罗盘主导)"),
    (1, "3-2 (中期过渡期 - OP.GG罗盘主导)"),
    (2, "4-2 (八级启动期 - OP.GG罗盘主导)"),
    (3, "4-5 (锁血转型期 - 第一性原理接管)"),
    (4, "5-5 (九五决胜期 - 第一性原理接管)"),
    (5, "6-2 (大后期追三 - 第一性原理接管)"),
];

const ZONES: [(usize, &str); 6] = [
    (0, "左前排(A1-B3)"),
    (1, "中前排(A4)"),
    (2, "右前排(A5-B7)"),
    (3, "左底角(D1)"),
    (4, "后排中(D4)"),
    (5, "右底角(D7)"),
];

fn idx_to_zone(i: usize) -> BoardCellZone {
    match i {
        0 => BoardCellZone::FrontLeft,
        1 => BoardCellZone::FrontCenter,
        2 => BoardCellZone::FrontRight,
        3 => BoardCellZone::BackLeft,
        4 => BoardCellZone::BackCenter,
        _ => BoardCellZone::BackRight,
    }
}

fn zone_to_idx(z: BoardCellZone) -> usize {
    match z {
        BoardCellZone::FrontLeft => 0,
        BoardCellZone::FrontCenter => 1,
        BoardCellZone::FrontRight => 2,
        BoardCellZone::BackLeft => 3,
        BoardCellZone::BackCenter => 4,
        BoardCellZone::BackRight => 5,
    }
}

/// 还原《云顶之弈》游戏内纯正卡牌费用边框颜色
fn cost_border_color(cost: u8) -> Color {
    match cost {
        1 => Color::hex(0x94a3b8), // 1费 银灰
        2 => Color::hex(0x22c55e), // 2费 翠绿
        3 => Color::hex(0x38bdf8), // 3费 湛蓝
        4 => Color::hex(0xc084fc), // 4费 史诗紫
        5 => Color::hex(0xf59e0b), // 5费 传说金
        7 => Color::hex(0xf472b6), // 7费 棱彩粉金
        _ => Color::hex(0x64748b),
    }
}

/// 一次性将本地预存的 93 名弈子 PNG 头像解码至内存 Bitmap 缓存（渲染时 0 磁盘 I/O）
fn load_champion_bitmaps(base_dir: &Path, kb: &KnowledgeBase) -> BTreeMap<String, Bitmap> {
    let icon_dir = base_dir.join("data").join("icons").join("champions");
    let mut map = BTreeMap::new();
    for ch in &kb.champions {
        if !ch.icon_file.is_empty() {
            let p = icon_dir.join(&ch.icon_file);
            if let Ok(bytes) = fs::read(&p)
                && let Ok(bmp) = Bitmap::from_png(&bytes)
            {
                map.insert(ch.name.clone(), bmp);
            }
        }
    }
    map
}

/// 统一绘制带品级费用边框的棋子高清头像（若无图则自动优雅回退为首字圆形徽章）
fn draw_champ_icon(
    ui: &mut Ui<'_>,
    bitmaps: &BTreeMap<String, Bitmap>,
    kb: &KnowledgeBase,
    name: &str,
    px_size: u32,
) {
    let cost = kb.get_champion(name).map(|c| c.cost).unwrap_or(1);
    let border_col = cost_border_color(cost);
    ui.container(
        Style::default()
            .p(2)
            .bg(Color::hex(0x0f172a))
            .border(2, border_col)
            .rounded(6),
    )
    .children(|ui| {
        if let Some(bmp) = bitmaps.get(name) {
            ui.image(bmp).size(px_size, px_size).alt(name);
        } else {
            ui.avatar(name).size(px_size);
        }
    });
}

pub struct TftHarnessApp {
    pub base_dir: PathBuf,
    pub cfg: AppConfig,
    pub kb: KnowledgeBase,
    pub champ_bitmaps: BTreeMap<String, Bitmap>,
    pub learner: SelfLearner,
    pub auto_sync_report: AutoSyncReport,
    pub board: BoardState,
    pub ledger: ScoutLedger,
    pub advice: TacticalAdvice,
    pub three_star: Option<ThreeStarReport>,
    pub matchup: CombatMatchupReport,
    pub quests: Vec<SpecialQuestInsight>,
    pub meta_report: DualBrainMetaReport,

    pub active_tab: usize,
    pub stage_quick_idx: usize,
    pub quest_mode_idx: usize,
    pub add_ally_name: String,
    pub add_ally_zone_idx: usize,
    pub add_enemy_name: String,
    pub add_enemy_zone_idx: usize,
    pub status_banner: String,
    pub busy: bool,
    pub startup_synced: bool,
    pub overlay_opened_once: bool,
    pub overlay_visible: bool,
    pub overlay_locked: bool,
    pub overlay_initial_placed: bool,

    tx: Sender<BgMessage>,
    rx: Receiver<BgMessage>,
    waker: Option<Waker>,
    _hotkey_mgr: Option<GlobalHotKeyManager>,
}

impl TftHarnessApp {
    pub fn new(base_dir: PathBuf) -> Self {
        let cfg = AppConfig::load(&base_dir);
        let kb = KnowledgeBase::load(&base_dir);
        let champ_bitmaps = load_champion_bitmaps(&base_dir, &kb);
        let learner = SelfLearner::load(&base_dir);
        let board = BoardState::default();
        let ledger = ScoutLedger::default();
        let bundle = HarnessEngine::run_full_analysis(
            &base_dir,
            &kb,
            &crate::config::LlmConfig::default(),
            &board,
            &ledger,
            &learner.store.deck_weight_offsets,
            None,
        );

        let (tx, rx) = channel();

        Self {
            base_dir,
            cfg,
            kb,
            champ_bitmaps,
            learner,
            auto_sync_report: AutoSyncReport::default(),
            board,
            ledger,
            advice: bundle.advice,
            three_star: bundle.three_star,
            matchup: bundle.matchup,
            quests: bundle.quests,
            meta_report: bundle.meta_report,
            active_tab: 0,
            stage_quick_idx: 4,
            quest_mode_idx: 0,
            add_ally_name: "卡尔萨斯".into(),
            add_ally_zone_idx: 5,
            add_enemy_name: "阿卡丽".into(),
            add_enemy_zone_idx: 2,
            status_banner: "正在后台静默检查国服最新热补丁数值 Diff 与 OP.GG 实时阵容梯度...".into(),
            busy: false,
            startup_synced: false,
            overlay_opened_once: false,
            overlay_visible: true,
            overlay_locked: false,
            overlay_initial_placed: false,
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
        let accent = Color::hex(0x38bdf8);
        Options::new("TFT Harness HUD")
            .size(OVERLAY_WIDTH, 290)
            .min_size(OVERLAY_WIDTH, 160)
            .max_size(OVERLAY_WIDTH, 760)
            .resizable(false)
            .always_on_top(true)
            .decorations(false)
            .transparent(true)
            .click_through(locked)
            .focused(false)
            .skip_taskbar(true)
            .appearance(Appearance::Dark)
            .locale(Locale::zh_cn())
            .themes(
                Theme::dark().with_accent(accent),
                Theme::dark().with_accent(accent),
            )
    }

    fn spawn_silent_startup_sync(&self, waker: Waker) {
        let base_dir = self.base_dir.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            if let Ok((new_kb, rep)) = AutoSyncEngine::run_silent_sync(&base_dir) {
                let _ = tx.send(BgMessage::SilentAutoSynced(new_kb, rep));
                waker.wake();
            }
        });
    }

    fn init_hotkeys(&mut self, waker: Waker) {
        let Ok(mgr) = GlobalHotKeyManager::new() else {
            return;
        };
        let hk_analyze = HotKey::new(Some(Modifiers::ALT), Code::Digit1);
        let hk_scout = HotKey::new(Some(Modifiers::ALT), Code::Digit2);
        let hk_three = HotKey::new(Some(Modifiers::ALT), Code::Digit3);
        let hk_reset = HotKey::new(Some(Modifiers::ALT), Code::Digit0);
        let hk_toggle = HotKey::new(Some(Modifiers::ALT), Code::KeyH);
        let hk_lock = HotKey::new(Some(Modifiers::ALT), Code::KeyL);

        let _ = mgr.register(hk_analyze);
        let _ = mgr.register(hk_scout);
        let _ = mgr.register(hk_three);
        let _ = mgr.register(hk_reset);
        let _ = mgr.register(hk_toggle);
        let _ = mgr.register(hk_lock);

        let id_a = hk_analyze.id();
        let id_s = hk_scout.id();
        let id_t = hk_three.id();
        let id_r = hk_reset.id();
        let id_h = hk_toggle.id();
        let id_l = hk_lock.id();

        let tx = self.tx.clone();
        thread::spawn(move || {
            let receiver = GlobalHotKeyEvent::receiver();
            loop {
                if let Ok(ev) = receiver.recv_timeout(Duration::from_millis(250))
                    && ev.state == HotKeyState::Pressed
                {
                    let act = if ev.id == id_a {
                        Some(HotkeyAction::AnalyzeGeneral)
                    } else if ev.id == id_s {
                        Some(HotkeyAction::ScoutOpponent)
                    } else if ev.id == id_t {
                        Some(HotkeyAction::ThreeStarFocus)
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

    fn recompute_local(&mut self) {
        let det = HarnessEngine::run_full_analysis(
            &self.base_dir,
            &self.kb,
            &crate::config::LlmConfig::default(),
            &self.board,
            &self.ledger,
            &self.learner.store.deck_weight_offsets,
            None,
        );
        self.three_star = det.three_star;
        self.matchup = det.matchup;
        self.quests = det.quests;
        self.meta_report = det.meta_report;
        if LlmClient::is_configured(&self.cfg.llm) {
            self.advice.three_star_badge = det.advice.three_star_badge;
            self.advice.matchup_badge = det.advice.matchup_badge;
        } else {
            self.advice = det.advice;
        }
    }

    fn spawn_analyze(&mut self, capture_screen: bool) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_banner = if capture_screen {
            "正在抓屏并执行 OP.GG先验 + 第一性原理物理推演...".into()
        } else {
            "正在基于当前盘面参数执行双擎推演...".into()
        };

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cfg = self.cfg.clone();
        let mut board = self.board.clone();
        let ledger = self.ledger.clone();
        let offsets = self.learner.store.deck_weight_offsets.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let mut note = String::new();
            let mut b64 = None;
            if capture_screen {
                match VisionPipeline::capture_frame(&cfg.capture) {
                    Ok(img) => {
                        note = VisionPipeline::extract_main_board(&base_dir, &kb, &img, &mut board);
                        if cfg.llm.vision_enabled {
                            b64 = VisionPipeline::encode_jpeg_base64(&img);
                        }
                    }
                    Err(e) => {
                        note = format!("抓屏提示: {e}（已按面板当前数值推演）");
                    }
                }
            }
            let bundle =
                HarnessEngine::run_full_analysis(&base_dir, &kb, &cfg.llm, &board, &ledger, &offsets, b64.as_deref());
            let _ = tx.send(BgMessage::AnalysisCompleted(
                Box::new(bundle),
                capture_screen.then_some(board),
                note,
            ));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn spawn_scout(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_banner = "正在抓取对手视角并执行 0-Token 本地头像哈希与高费记牌...".into();

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cap_cfg = self.cfg.capture.clone();
        let mut board = self.board.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();

        thread::spawn(move || {
            let detected = match VisionPipeline::capture_frame(&cap_cfg) {
                Ok(img) => VisionPipeline::extract_opponent_scout(&base_dir, &kb, &img, &mut board),
                Err(_) => BTreeMap::new(),
            };
            let _ = tx.send(BgMessage::ScoutCompleted(board, detected));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    fn handle_new_match_reset(&mut self) {
        let evo_note = self.learner.finalize_match_and_evolve(&self.base_dir);
        self.board = BoardState::default();
        self.ledger.reset();
        self.recompute_local();
        self.status_banner = match evo_note {
            Some(msg) => format!("新对局已就绪 | 🧠 {msg}"),
            None => "已重置新对局记牌账本与盘面状态。".into(),
        };
    }

    // ======================= Window 2: 可自由拖拽移动 / 一键关闭 / 一键锁定鼠标穿透 HUD =======================
    fn render_overlay(&mut self, ui: &mut Ui<'_>) {
        // 仅在首次打开时默认放置于右上角，之后完全保留用户自由拖拽的位置！
        if !self.overlay_initial_placed
            && let Some(mon) = ui.window_monitor()
        {
            let area = mon.work_area;
            let tx = (area.right() - OVERLAY_WIDTH - 18.0).max(12.0);
            let ty = (area.y + 16.0).max(12.0);
            self.overlay_initial_placed = true;
            ui.set_window_position(tx, ty);
        }

        // 实时同步当前锁定/鼠标穿透状态
        ui.set_click_through(self.overlay_locked);

        let card_bg = Color::hex(0x0b101c).alpha(0.92);
        let border_col = if self.overlay_locked {
            Color::hex(0x38bdf8).alpha(0.55)
        } else {
            Color::hex(0xf59e0b).alpha(0.85)
        };
        let green_col = Color::hex(0x4ade80);
        let yellow_col = Color::hex(0xfacc15);
        let red_col = Color::hex(0xf87171);
        let cyan_col = Color::hex(0x7dd3fc);

        let mut clicked_lock = false;
        let mut clicked_close = false;

        let (_, card_resp) = ui
            .container(
                Style::column()
                    .w_fill()
                    .p(14)
                    .gap(8)
                    .bg(card_bg)
                    .border(1, border_col)
                    .rounded(12),
            )
            .children_with_response(|ui| {
                // 顶部标题拖拽与控制栏（解锁模式下可直接按住拖动、点锁定穿透、点 ✕ 关闭）
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    let phase_short = match self.meta_report.phase {
                        StrategyPhase::MacroOpggCompass => "OP.GG罗盘",
                        StrategyPhase::MicroFirstPrinciples => "物理引擎",
                    };
                    let drag_hint = if self.overlay_locked { "🔒穿透中" } else { "✥按住可拖动" };
                    ui.text(format_args!(
                        "[{drag_hint}] {phase_short} | {} Lv.{} {}G {}HP",
                        self.board.stage, self.board.level, self.board.gold, self.board.hp
                    ))
                    .text_sm()
                    .font_medium()
                    .text_color(cyan_col);

                    ui.spacer();

                    if !self.overlay_locked {
                        if ui.button("🔒锁定穿透").outline().small().clicked() {
                            clicked_lock = true;
                        }
                        if ui.button("✕").ghost().small().clicked() {
                            clicked_close = true;
                        }
                    }
                });

                let win_col = if self.matchup.win_probability_pct >= 62.0 {
                    green_col
                } else if self.matchup.win_probability_pct >= 42.0 {
                    yellow_col
                } else {
                    red_col
                };
                ui.text(&self.advice.matchup_badge)
                    .w_fill()
                    .text_sm()
                    .font_medium()
                    .text_color(win_col);

                let badge_col = if self.advice.three_star_badge.contains('🟢') {
                    green_col
                } else if self.advice.three_star_badge.contains('🔴') {
                    red_col
                } else {
                    yellow_col
                };
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if let Some(rep) = &self.three_star {
                        draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &rep.target_name, 30);
                    }
                    ui.text(&self.advice.three_star_badge)
                        .w_fill()
                        .text_sm()
                        .font_medium()
                        .text_color(badge_col);
                });

                ui.separator();

                for (idx, line) in self.advice.overlay_lines.iter().take(3).enumerate() {
                    ui.text(format_args!("{}. {}", idx + 1, line))
                        .w_fill()
                        .text_sm();
                }

                if !self.board.shop_cards.is_empty() {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text("当前商店:").text_sm().muted();
                        for sname in self.board.shop_cards.iter().take(5) {
                            draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, sname, 22);
                        }
                    });
                }

                ui.text("Alt+1推演 | Alt+2记牌 | Alt+L锁定/解锁移动 | Alt+H关闭/显示")
                    .w_fill()
                    .text_sm()
                    .muted();
            });

        // 在解锁状态下：按住卡片任意非按钮空白区域即可直接拖动整个悬浮窗！
        if !self.overlay_locked && card_resp.pressed() && !clicked_lock && !clicked_close {
            ui.drag_window();
        }
        if clicked_lock {
            self.overlay_locked = true;
            ui.set_click_through(true);
        }
        if clicked_close {
            self.overlay_visible = false;
            ui.hide_window();
        }

        let desired_h = (card_resp.rect().h + 6.0).ceil().clamp(180.0, 740.0);
        let (_, cur_h) = ui.window_size();
        if (cur_h - desired_h).abs() > 2.5 {
            ui.set_window_size(OVERLAY_WIDTH, desired_h);
        }
    }

    // ======================= Window 1: 纯 CPU 暗黑原生图文主控推演仪表盘 =======================
    fn render_main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().p(18).gap(12).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.heading("TFT Harness² — OP.GG大数据 + 第一性原理自进化参谋");
                ui.text(format_args!(
                    "[{} | 补丁 {} | 头像已加载 {} 张 | 自进化v{}]",
                    self.kb.season_rules.season_name,
                    self.kb.version,
                    self.champ_bitmaps.len(),
                    self.learner.store.autonomous_evolutions_count
                ))
                .text_sm()
                .muted();
                ui.spacer();

                if ui.button("抓屏推演 (Alt+1)").primary().small().clicked() {
                    self.spawn_analyze(true);
                }
                if ui.button("当前参数推演").outline().small().clicked() {
                    self.spawn_analyze(false);
                }
                if ui.button("巡视记牌 (Alt+2)").outline().small().clicked() {
                    self.spawn_scout();
                }
                let lock_label = if self.overlay_locked {
                    "🔓解锁HUD移动 (Alt+L)"
                } else {
                    "🔒锁定HUD穿透 (Alt+L)"
                };
                if ui.button(lock_label).outline().small().clicked() {
                    self.overlay_locked = !self.overlay_locked;
                }
                if ui
                    .button(if self.overlay_visible { "关闭HUD (Alt+H)" } else { "打开HUD (Alt+H)" })
                    .outline()
                    .small()
                    .clicked()
                {
                    self.overlay_visible = !self.overlay_visible;
                    if self.overlay_visible {
                        ui.open_window(Self::overlay_window(), Self::overlay_options(self.overlay_locked));
                    }
                }
                if ui.button("新局结算重置 (Alt+0)").small().clicked() {
                    self.handle_new_match_reset();
                }
            });

            ui.text(format_args!("状态: {}", self.status_banner)).text_sm().muted();

            ui.segmented(&mut self.active_tab).children(|g| {
                g.item(0, "1. 双擎战局推演 (OP.GG图文罗盘 + 物理沙盘)");
                g.item(1, "2. 三星五费/七费精算 & 图文记牌矩阵");
                g.item(2, "3. OP.GG 实时图文全榜 & 自进化看板");
                g.item(3, "4. API Key 与抓屏设置");
            });

            ui.scroll().fill().children(|ui| match self.active_tab {
                0 => self.render_tab_dual_brain(ui),
                1 => self.render_tab_three_star_and_ledger(ui),
                2 => self.render_tab_opgg_and_autonomous_harness(ui),
                _ => self.render_tab_settings(ui),
            });
        });
    }

    fn render_tab_dual_brain(&mut self, ui: &mut Ui<'_>) {
        let mut changed = false;
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            // 零、当前商店 5 张卡牌图文直观预览 + 双擎相位与 OP.GG 宏观图文导航
            ui.card().children(|ui| {
                ui.column().w_fill().gap(10).children(|ui| {
                    ui.row().w_fill().items_center().gap(10).children(|ui| {
                        ui.heading(self.meta_report.phase.label());
                        ui.spacer();
                        if ui.select(&mut self.stage_quick_idx, &STAGES_QUICK).changed() {
                            self.board.stage = match self.stage_quick_idx {
                                0 => "2-1",
                                1 => "3-2",
                                2 => "4-2",
                                3 => "4-5",
                                4 => "5-5",
                                _ => "6-2",
                            }
                            .to_string();
                            changed = true;
                        }
                    });

                    // 当前商店 5 卡槽高清图片条
                    if !self.board.shop_cards.is_empty() {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text("当前商店卡槽:").text_sm().muted();
                            for sc in &self.board.shop_cards {
                                ui.row().items_center().gap(6).children(|ui| {
                                    draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, sc, 30);
                                    let cost = self.kb.get_champion(sc).map(|c| c.cost).unwrap_or(1);
                                    ui.text(format_args!("{sc}({cost}费)")).text_sm();
                                });
                            }
                        });
                        ui.separator();
                    }

                    // OP.GG 契合度 Top-2 强势路线（全员棋子头像 + 过渡头像 + 一键复制规划码）
                    for rec in self.meta_report.top_recommendations.iter().take(2) {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(10)
                                .gap(8)
                                .border(1, ui.theme().border)
                                .rounded(8),
                        )
                        .children(|ui| {
                            ui.row().w_fill().items_center().gap(8).children(|ui| {
                                ui.text(format_args!(
                                    "★ [{}] {} | 均排 {:.2} (满配大成 {:.2}) | 吃鸡 {:.1}% | 前四 {:.1}%",
                                    rec.deck.op_tier,
                                    rec.deck.name_cn,
                                    rec.deck.avg_placement,
                                    rec.deck.full_cap_avg_placement,
                                    rec.deck.win_rate_pct,
                                    rec.deck.top4_rate_pct
                                ))
                                .font_medium();
                                ui.spacer();
                                if !rec.deck.team_code.is_empty()
                                    && ui.button("复制阵容码进游戏").primary().small().clicked()
                                {
                                    ui.copy_text(&rec.deck.team_code);
                                    self.status_banner = format!(
                                        "✅ 已复制【{}】官方阵容规划码，可在云顶客户端阵容规划器直接粘贴高亮拿牌！",
                                        rec.deck.name_cn
                                    );
                                }
                            });

                            // 成型全员棋子图片流
                            ui.flow().w_fill().gap(10).children(|ui| {
                                for fu in &rec.deck.final_units {
                                    ui.row().items_center().gap(5).children(|ui| {
                                        draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &fu.name, 32);
                                        ui.column().gap(1).children(|ui| {
                                            ui.text(format_args!(
                                                "{}{}({}★)",
                                                if fu.is_core { "★" } else { "" },
                                                fu.name,
                                                fu.tier
                                            ))
                                            .text_sm()
                                            .font_medium();
                                            if !fu.items.is_empty() {
                                                ui.text(fu.items.join("/")).text_sm().muted();
                                            }
                                        });
                                    });
                                }
                            });

                            // 5级/7级过渡打工图片小图标条
                            if !rec.deck.early_units.is_empty() || !rec.deck.middle_units.is_empty() {
                                ui.row().w_fill().items_center().gap(8).children(|ui| {
                                    if !rec.deck.early_units.is_empty() {
                                        ui.text("Lv.5过渡:").text_sm().muted();
                                        for eu in &rec.deck.early_units {
                                            draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, eu, 22);
                                        }
                                    }
                                    if !rec.deck.middle_units.is_empty() {
                                        ui.text("  Lv.7锁血:").text_sm().muted();
                                        for mu in &rec.deck.middle_units {
                                            draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, mu, 22);
                                        }
                                    }
                                });
                            }
                        });
                    }
                });
            });

            // 一、第一性原理战斗物理天平大卡
            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading(&self.matchup.verdict);
                    ui.text(format_args!(
                        "我方前排有效肉度(物/魔): {:.0}/{:.0} | 秒伤: {:.0}/s | 可扛: {:.1}s  <==>  敌方有效肉度: {:.0}/{:.0} | 秒伤: {:.0}/s | 崩溃: {:.1}s",
                        self.matchup.ally_stats.frontline_phys_ehp,
                        self.matchup.ally_stats.frontline_magic_ehp,
                        self.matchup.ally_effective_dps,
                        self.matchup.ally_frontline_ttc_sec,
                        self.matchup.enemy_stats.frontline_phys_ehp,
                        self.matchup.enemy_stats.frontline_magic_ehp,
                        self.matchup.enemy_effective_dps,
                        self.matchup.enemy_frontline_ttc_sec
                    ))
                    .text_sm();

                    for reason in &self.matchup.physics_reasons {
                        ui.text(format_args!("• {reason}")).text_sm();
                    }
                    for pos in &self.matchup.positioning_adjustments {
                        ui.text(format_args!("{pos}")).text_sm().font_medium();
                    }
                });
            });

            // 二、特殊羁绊与棱彩任务逆向求解控制卡
            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.row().w_fill().items_center().gap(12).children(|ui| {
                        ui.heading("特殊羁绊与棱彩任务逆向求解器");
                        if ui.select(&mut self.quest_mode_idx, &QUEST_MODES).changed() {
                            self.board.active_special_quest = match self.quest_mode_idx {
                                0 => "五杀乐队".into(),
                                1 => "真实伤害".into(),
                                2 => "心之钢".into(),
                                3 => "K/DA".into(),
                                4 => "史密奇".into(),
                                _ => String::new(),
                            };
                            self.board.active_augments.clear();
                            changed = true;
                        }
                        if self.quest_mode_idx == 1
                            && ui
                                .checkbox(&mut self.board.quest_require_loss_this_turn, "本回合序列要求【必败(控败步)】")
                                .changed()
                        {
                            changed = true;
                        }
                    });

                    for q in &self.quests {
                        ui.text(format_args!("{}  —  {}", q.quest_title, q.readiness_badge))
                            .font_medium();
                        if let Some(rk) = &q.blocker_or_risk {
                            ui.text(format_args!("⚠️ {rk}"))
                                .text_sm()
                                .text_color(Color::hex(0xfca5a5));
                        }
                        for rec in &q.solver_recommendations {
                            ui.text(format_args!("  → {rec}")).text_sm();
                        }
                    }
                });
            });

            // 三、敌我参战阵容图文实时沙盘（每个弈子带高清头像 + 品级边框）
            ui.row().w_fill().gap(14).items_start().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("我方参战棋盘沙盘 (改星级/站位/主C即刻重算胜率)");
                    let mut remove_idx = None;
                    for (idx, u) in self.board.ally_units.iter_mut().enumerate() {
                        ui.key(("ally", idx), |ui| {
                            ui.card().children(|ui| {
                                ui.row().w_fill().items_center().gap(8).children(|ui| {
                                    draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &u.name, 38);
                                    ui.column().gap(2).children(|ui| {
                                        ui.text(format_args!("{} ({}★)", u.name, u.star)).font_medium();
                                        if !u.items.is_empty() {
                                            ui.text(format_args!("装备: {}", u.items.join(" / ")))
                                                .text_sm()
                                                .muted();
                                        }
                                    });
                                    ui.spacer();
                                    if ui
                                        .button(if u.is_designated_carry { "★主C" } else { "设主C" })
                                        .small()
                                        .outline()
                                        .clicked()
                                    {
                                        u.is_designated_carry = !u.is_designated_carry;
                                        changed = true;
                                    }
                                    if ui.button("+星").small().clicked() {
                                        u.star = if u.star >= 3 { 1 } else { u.star + 1 };
                                        changed = true;
                                    }
                                    let mut z_idx = zone_to_idx(u.zone);
                                    if ui.select(&mut z_idx, &ZONES).changed() {
                                        u.zone = idx_to_zone(z_idx);
                                        changed = true;
                                    }
                                    if ui.button("删").small().ghost().clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                            });
                        });
                    }
                    if let Some(i) = remove_idx {
                        self.board.ally_units.remove(i);
                        changed = true;
                    }
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.text_input(&mut self.add_ally_name).placeholder("输入英雄名(如 烬/娑娜)");
                        ui.select(&mut self.add_ally_zone_idx, &ZONES);
                        if ui.button("添加至我方").outline().small().clicked()
                            && let Some(matched) = self.kb.match_champion_name(&self.add_ally_name)
                        {
                            self.board
                                .ally_units
                                .push(UnitInstance::new(matched, 2, idx_to_zone(self.add_ally_zone_idx)));
                            changed = true;
                        }
                    });
                });

                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("对手参战棋盘沙盘 (Alt+2从伤害栏自动提取)");
                    let mut remove_e = None;
                    for (idx, u) in self.board.enemy_units.iter_mut().enumerate() {
                        ui.key(("enemy", idx), |ui| {
                            ui.card().children(|ui| {
                                ui.row().w_fill().items_center().gap(8).children(|ui| {
                                    draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &u.name, 38);
                                    ui.column().gap(2).children(|ui| {
                                        ui.text(format_args!("{} ({}★)", u.name, u.star)).font_medium();
                                        if !u.items.is_empty() {
                                            ui.text(format_args!("装备: {}", u.items.join(" / ")))
                                                .text_sm()
                                                .muted();
                                        }
                                    });
                                    ui.spacer();
                                    if ui.button("+星").small().clicked() {
                                        u.star = if u.star >= 3 { 1 } else { u.star + 1 };
                                        changed = true;
                                    }
                                    let mut z_idx = zone_to_idx(u.zone);
                                    if ui.select(&mut z_idx, &ZONES).changed() {
                                        u.zone = idx_to_zone(z_idx);
                                        changed = true;
                                    }
                                    if ui.button("删").small().ghost().clicked() {
                                        remove_e = Some(idx);
                                    }
                                });
                            });
                        });
                    }
                    if let Some(i) = remove_e {
                        self.board.enemy_units.remove(i);
                        changed = true;
                    }
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.text_input(&mut self.add_enemy_name).placeholder("输入对手英雄(如 阿卡丽)");
                        ui.select(&mut self.add_enemy_zone_idx, &ZONES);
                        if ui.button("添加至敌方").outline().small().clicked()
                            && let Some(matched) = self.kb.match_champion_name(&self.add_enemy_name)
                        {
                            self.board
                                .enemy_units
                                .push(UnitInstance::new(matched, 2, idx_to_zone(self.add_enemy_zone_idx)));
                            changed = true;
                        }
                    });
                });
            });

            ui.card().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.heading("双擎综合战术推演详情");
                    ui.text(&self.advice.detail_report).text_sm().selectable();
                });
            });
        });

        if changed {
            self.recompute_local();
        }
    }

    fn render_tab_three_star_and_ledger(&mut self, ui: &mut Ui<'_>) {
        let mut changed = false;
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            ui.card().children(|ui| {
                ui.column().w_fill().gap(10).children(|ui| {
                    ui.heading("经济参数、7费个人专属池解锁状态与追三 P80 预算台");
                    ui.row().w_fill().gap(14).items_center().children(|ui| {
                        ui.text(format_args!("等级 Lv.{}", self.board.level)).font_medium();
                        if ui.button("Lv -").small().clicked() && self.board.level > 2 {
                            self.board.level -= 1;
                            changed = true;
                        }
                        if ui.button("Lv +").small().clicked() && self.board.level < 10 {
                            self.board.level += 1;
                            changed = true;
                        }

                        ui.text(format_args!("金币: {}G", self.board.gold)).font_medium();
                        if ui.button("-10G").small().clicked() {
                            self.board.gold = (self.board.gold - 10).max(0);
                            changed = true;
                        }
                        if ui.button("+10G").small().clicked() {
                            self.board.gold += 10;
                            changed = true;
                        }

                        ui.text(format_args!("卖阵可套现: {}G", self.board.sellable_board_gold)).font_medium();
                        if ui.button("-10").small().clicked() {
                            self.board.sellable_board_gold = (self.board.sellable_board_gold - 10).max(0);
                            changed = true;
                        }
                        if ui.button("+10").small().clicked() {
                            self.board.sellable_board_gold += 10;
                            changed = true;
                        }

                        ui.text(format_args!("大妮蔻(复制器): {}", self.board.duplicators)).font_medium();
                        if ui.button("-").small().clicked() && self.board.duplicators > 0 {
                            self.board.duplicators -= 1;
                            changed = true;
                        }
                        if ui.button("+").small().clicked() && self.board.duplicators < 9 {
                            self.board.duplicators += 1;
                            changed = true;
                        }
                    });

                    // 四大 7 费解锁状态开关（带高清头像）
                    ui.row().w_fill().gap(12).items_center().children(|ui| {
                        ui.text("本局已解锁7费(仅已解锁进入个人7费池):").text_sm().muted();
                        for seven_name in ["纳什男爵", "洛", "史密奇", "娑娜"] {
                            ui.row().items_center().gap(6).children(|ui| {
                                draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, seven_name, 28);
                                let is_un = self.board.unlocked_7_costs.iter().any(|x| x == seven_name);
                                let label = if is_un {
                                    format!("🔓 {seven_name} (已解锁)")
                                } else {
                                    format!("🔒 {seven_name} (0%)")
                                };
                                let btn = if is_un {
                                    ui.button(label).primary().small()
                                } else {
                                    ui.button(label).outline().small()
                                };
                                if btn.clicked() {
                                    if is_un {
                                        self.board.unlocked_7_costs.retain(|x| x != seven_name);
                                    } else {
                                        self.board.unlocked_7_costs.push(seven_name.to_string());
                                    }
                                    changed = true;
                                }
                            });
                        }
                    });

                    if let Some(rep) = &self.three_star {
                        ui.separator();
                        ui.row().w_fill().items_center().gap(12).children(|ui| {
                            draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &rep.target_name, 48);
                            ui.column().gap(4).children(|ui| {
                                ui.text(format_args!(
                                    "{} 当前追三目标: 【{}】({}费) | 公共池剩余 {}/{} | 纯购卡本金 {}G | 50%中位 {}G | 80%稳妥梭哈线 {}G (总可用 {}G)",
                                    rep.status.icon(),
                                    rep.target_name,
                                    rep.cost,
                                    rep.pool_remaining_target,
                                    rep.pool_size,
                                    rep.unit_purchase_gold,
                                    rep.p50_total_gold,
                                    rep.p80_total_gold,
                                    rep.total_available_gold
                                ))
                                .font_medium();
                                ui.text(format_args!("升级 vs 搜牌期望交叉点: {}", rep.level_vs_roll_advice))
                                    .text_sm();
                            });
                        });
                        for act in &rep.tactical_actions {
                            ui.text(format_args!("  • {act}")).text_sm();
                        }
                    }
                });
            });

            // 全厅 7费 / 5费高清头像记牌生死线矩阵
            for (cost, title) in [
                (7u8, "★ 7 费特殊解锁池（每张公共池 9 张，购齐本金 63G — 点击名字设为追三目标）"),
                (5u8, "★ 5 费传说核心池（每张公共池 9 张，购齐本金 45G — 点击名字设为追三目标）"),
            ] {
                ui.heading(title);
                let champs = self.kb.get_champions_by_cost(cost);
                ui.flow().w_fill().gap(10).children(|ui| {
                    for ch in champs {
                        let s_cnt = *self.board.self_high_cost_counts.get(&ch.name).unwrap_or(&0);
                        let e_cnt = self.ledger.get_count(&ch.name);
                        let rem = (9 - s_cnt - e_cnt).max(0);
                        let is_dead = (9 - e_cnt + self.board.duplicators) < 9;
                        let is_target = self.board.target_three_star == ch.name;

                        ui.key(("card", cost, &ch.name), |ui| {
                            let border = if is_dead {
                                Color::hex(0xef4444)
                            } else if is_target {
                                Color::hex(0x38bdf8)
                            } else {
                                ui.theme().border
                            };
                            ui.container(
                                Style::row()
                                    .w(285)
                                    .p(10)
                                    .gap(10)
                                    .border(if is_target || is_dead { 2 } else { 1 }, border)
                                    .rounded(10),
                            )
                            .children(|ui| {
                                draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &ch.name, 44);

                                ui.column().w_fill().gap(6).children(|ui| {
                                    ui.row().w_fill().items_center().children(|ui| {
                                        let title_txt = if is_dead {
                                            format!("🔴 {} (死卡)", ch.name)
                                        } else if is_target {
                                            format!("🎯 {}", ch.name)
                                        } else {
                                            ch.name.clone()
                                        };
                                        if ui.button(title_txt).small().ghost().clicked() {
                                            self.board.target_three_star = ch.name.clone();
                                            changed = true;
                                        }
                                        ui.spacer();
                                        ui.text(format_args!("余 {rem}/9")).text_sm().muted();
                                    });

                                    ui.row().w_fill().items_center().gap(4).children(|ui| {
                                        ui.text(format_args!("我:{s_cnt}")).text_sm();
                                        if ui.button("-").small().clicked() && s_cnt > 0 {
                                            self.board.self_high_cost_counts.insert(ch.name.clone(), s_cnt - 1);
                                            changed = true;
                                        }
                                        if ui.button("+").small().clicked() && s_cnt < 9 {
                                            self.board.self_high_cost_counts.insert(ch.name.clone(), s_cnt + 1);
                                            if cost == 7 && !self.board.unlocked_7_costs.contains(&ch.name) {
                                                self.board.unlocked_7_costs.push(ch.name.clone());
                                            }
                                            changed = true;
                                        }
                                        ui.spacer();
                                        ui.text(format_args!("敌:{e_cnt}")).text_sm();
                                        if ui.button("-").small().clicked() && e_cnt > 0 {
                                            self.ledger.set_count(&ch.name, e_cnt - 1);
                                            changed = true;
                                        }
                                        if ui.button("+").small().clicked() && e_cnt < 9 {
                                            self.ledger.set_count(&ch.name, e_cnt + 1);
                                            changed = true;
                                        }
                                    });
                                });
                            });
                        });
                    }
                });
            }
        });

        if changed {
            self.recompute_local();
        }
    }

    fn render_tab_opgg_and_autonomous_harness(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("Harness² 零干预自主进化监控看板 (自动版本 Diff + 对局掉血 ΔHP 自主学习)");
                    ui.text(format_args!(
                        "本地知识库：赛季 {} (补丁 {}) | 已预存 {} 名三维弈子、{} 个头像指纹、{} 件装备、{} 个符文 | 累计观测对局 {} 场 | 自主进化 {} 代",
                        self.kb.season_rules.season_name,
                        self.kb.version,
                        self.kb.champions.len(),
                        self.kb.icon_sigs.len(),
                        self.kb.items.len(),
                        self.kb.augments.len(),
                        self.learner.store.matches_observed,
                        self.learner.store.autonomous_evolutions_count
                    ))
                    .text_sm();

                    if self.auto_sync_report.stat_diffs_detected.is_empty() {
                        ui.text("• 最新版本数值自动 Diff：当前本地三维面板与国服线上官方接口完全一致（下次小版本热补丁上线启动时将自动比对生成加强/削弱策略）。")
                            .text_sm()
                            .muted();
                    } else {
                        ui.text("• 后台自动捕获到的官方热补丁数值变动：").text_sm().font_medium();
                        for df in self.auto_sync_report.stat_diffs_detected.iter().take(8) {
                            ui.text(format_args!("   {df}")).text_sm();
                        }
                    }

                    if self.learner.store.learned_lessons.is_empty() {
                        ui.text("• 对局自主学习经验池：暂无翻车偏差记录（实战中若出现高预估胜率却大幅掉血 ΔHP <= -14，局终将自动归因并调优阵容权重）。")
                            .text_sm()
                            .muted();
                    } else {
                        ui.text("• 已从你的过往对局掉血偏差中自主学到的实战经验：").text_sm().font_medium();
                        for ls in &self.learner.store.learned_lessons {
                            ui.text(format_args!("   🧠 {ls}")).text_sm();
                        }
                    }
                });
            });

            // OP.GG 实时高分段强势阵容全榜（全员高清棋子图片卡片展示！）
            ui.heading("OP.GG 实时高分段强势阵容图文全榜 (启动时后台自动从 mcp-api.op.gg 刷新)");
            for (idx, dk) in self.kb.opgg_decks.iter().enumerate() {
                ui.key(("opgg", idx), |ui| {
                    ui.card().children(|ui| {
                        ui.column().w_fill().gap(10).children(|ui| {
                            ui.row().w_fill().items_center().gap(10).children(|ui| {
                                let learned_adj =
                                    self.learner.store.deck_weight_offsets.get(&dk.id).copied().unwrap_or(0.0);
                                let adj_txt = if learned_adj.abs() >= 0.1 {
                                    format!(" | 本机实战自适应修正 {:+.1}", learned_adj)
                                } else {
                                    String::new()
                                };
                                ui.text(format_args!(
                                    "#{} [{}] {} — 均排 {:.2} (满配大成 {:.2}) | 吃鸡率 {:.1}% | 前四率 {:.1}% | 登场率 {:.2}%{}",
                                    idx + 1,
                                    dk.op_tier,
                                    dk.name_cn,
                                    dk.avg_placement,
                                    dk.full_cap_avg_placement,
                                    dk.win_rate_pct,
                                    dk.top4_rate_pct,
                                    dk.pick_rate_pct,
                                    adj_txt
                                ))
                                .font_medium();
                                ui.spacer();
                                if !dk.team_code.is_empty()
                                    && ui.button("复制阵容规划码").primary().small().clicked()
                                {
                                    ui.copy_text(&dk.team_code);
                                    self.status_banner = format!("✅ 已复制【{}】阵容码: {}", dk.name_cn, dk.team_code);
                                }
                            });

                            // 成型构筑全员图文卡片流
                            ui.flow().w_fill().gap(12).children(|ui| {
                                for u in &dk.final_units {
                                    ui.row().items_center().gap(6).children(|ui| {
                                        draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, &u.name, 36);
                                        ui.column().gap(2).children(|ui| {
                                            ui.text(format_args!(
                                                "{}{}({}★)",
                                                if u.is_core { "★" } else { "" },
                                                u.name,
                                                u.tier
                                            ))
                                            .text_sm()
                                            .font_medium();
                                            if !u.items.is_empty() {
                                                ui.text(u.items.join("/")).text_sm().muted();
                                            }
                                        });
                                    });
                                }
                            });

                            // Lv.5 与 Lv.7 过渡棋子头像列
                            ui.row().w_fill().items_center().gap(8).children(|ui| {
                                ui.text("Lv.5前期过渡:").text_sm().muted();
                                for eu in &dk.early_units {
                                    draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, eu, 24);
                                    ui.text(eu).text_sm().muted();
                                }
                                ui.text("   |   Lv.7中期锁血:").text_sm().muted();
                                for mu in &dk.middle_units {
                                    draw_champ_icon(ui, &self.champ_bitmaps, &self.kb, mu, 24);
                                    ui.text(mu).text_sm().muted();
                                }
                            });
                        });
                    });
                });
            }
        });
    }

    fn render_tab_settings(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            ui.card().children(|ui| {
                ui.column().w_fill().gap(10).children(|ui| {
                    ui.heading("统一 OpenAI 兼容大模型 API Key 配置");
                    ui.row().gap(8).children(|ui| {
                        if ui.button("填入 OpenAI 预设").outline().small().clicked() {
                            self.cfg.llm.base_url = "https://api.openai.com/v1".into();
                            self.cfg.llm.model = "gpt-4o-mini".into();
                        }
                        if ui.button("填入 Gemini 兼容端点预设").outline().small().clicked() {
                            self.cfg.llm.base_url = "https://generativelanguage.googleapis.com/v1beta/openai".into();
                            self.cfg.llm.model = "gemini-2.5-flash".into();
                        }
                        if ui.button("填入 DeepSeek 预设").outline().small().clicked() {
                            self.cfg.llm.base_url = "https://api.deepseek.com/v1".into();
                            self.cfg.llm.model = "deepseek-chat".into();
                        }
                    });
                    ui.field("Base URL").children(|ui| {
                        ui.text_input(&mut self.cfg.llm.base_url).placeholder("https://api.openai.com/v1");
                    });
                    ui.field("API Key").children(|ui| {
                        ui.text_input(&mut self.cfg.llm.api_key).placeholder("sk-...");
                    });
                    ui.field("模型名称 (Model)").children(|ui| {
                        ui.text_input(&mut self.cfg.llm.model)
                            .placeholder("gpt-4o-mini / gemini-2.5-flash / deepseek-chat");
                    });
                    ui.checkbox(
                        &mut self.cfg.llm.vision_enabled,
                        "抓屏分析时同时附带压缩截图给多模态 VLM 辅助观察棋盘站位与装备图标",
                    );

                    ui.field("游戏窗口标题匹配关键字 (为空则直接抓取指定显示器)").children(|ui| {
                        ui.text_input(&mut self.cfg.capture.window_keyword)
                            .placeholder("League of Legends");
                    });

                    ui.row().gap(10).children(|ui| {
                        if ui.button("保存配置到本地 config.json").primary().clicked() {
                            match self.cfg.save(&self.base_dir) {
                                Ok(_) => self.status_banner = "✅ 配置已保存至 config.json！".into(),
                                Err(e) => self.status_banner = format!("❌ 保存失败: {e}"),
                            }
                        }
                        if ui.button("测试 API Key 连通性").outline().clicked() {
                            let llm_cfg = self.cfg.llm.clone();
                            let tx = self.tx.clone();
                            let waker = self.waker.clone();
                            self.status_banner = "正在测试大模型接口连通性...".into();
                            thread::spawn(move || {
                                let msg = match LlmClient::test_connection(&llm_cfg) {
                                    Ok((rep, ms)) => format!("✅ API 连通成功 ({ms}ms): {rep}"),
                                    Err(e) => format!("❌ API 连接失败: {e}"),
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
                self.spawn_silent_startup_sync(w);
            }
        }

        if !self.overlay_opened_once && app.windows().contains(&Window::MAIN) {
            self.overlay_opened_once = true;
            app.open_window(Self::overlay_window(), Self::overlay_options(self.overlay_locked));
        }

        let is_ov_vis = app.is_window_visible(Self::overlay_window());
        if self.overlay_visible && !is_ov_vis && self.overlay_opened_once {
            app.open_window(Self::overlay_window(), Self::overlay_options(self.overlay_locked));
        } else if !self.overlay_visible && is_ov_vis {
            app.hide_window(Self::overlay_window());
        }

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BgMessage::HotkeyTriggered(act) => match act {
                    HotkeyAction::AnalyzeGeneral | HotkeyAction::ThreeStarFocus => {
                        self.spawn_analyze(true);
                    }
                    HotkeyAction::ScoutOpponent => {
                        self.spawn_scout();
                    }
                    HotkeyAction::ResetMatch => {
                        self.handle_new_match_reset();
                    }
                    HotkeyAction::ToggleOverlay => {
                        self.overlay_visible = !self.overlay_visible;
                        if self.overlay_visible {
                            app.open_window(Self::overlay_window(), Self::overlay_options(self.overlay_locked));
                        } else {
                            app.hide_window(Self::overlay_window());
                        }
                    }
                    HotkeyAction::ToggleOverlayLock => {
                        self.overlay_locked = !self.overlay_locked;
                        self.status_banner = if self.overlay_locked {
                            "🔒 悬浮窗已锁定为 100% 鼠标穿透模式（按 Alt+L 可随时解锁拖动/关闭）".into()
                        } else {
                            "🔓 悬浮窗已解锁：现在可直接用鼠标按住悬浮窗自由拖动或点击右上角 ✕ 关闭！".into()
                        };
                    }
                },
                BgMessage::AnalysisCompleted(bundle, updated_board, note) => {
                    self.busy = false;
                    if let Some(b) = updated_board {
                        self.board = b;
                    }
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

                    self.advice = bundle.advice;
                    self.three_star = bundle.three_star;
                    self.matchup = bundle.matchup;
                    self.quests = bundle.quests;
                    self.meta_report = bundle.meta_report;
                    self.status_banner = match (evo_msg, note.is_empty()) {
                        (Some(em), _) => format!("✅ 推演已更新 | 🧠 {em}"),
                        (None, true) => "✅ 双擎战局推演与追三精算已更新".into(),
                        (None, false) => format!("✅ {note}"),
                    };
                }
                BgMessage::ScoutCompleted(updated_board, detected) => {
                    self.busy = false;
                    self.board = updated_board;
                    self.ledger.record_snapshot(&detected);
                    self.recompute_local();
                    self.status_banner = format!(
                        "✅ 0-Token 巡视完成(累计{}次)：检出高费 {:?}",
                        self.ledger.scout_snapshots, detected
                    );
                }
                BgMessage::StatusNotice(s) => {
                    self.busy = false;
                    self.status_banner = s;
                }
                BgMessage::SilentAutoSynced(new_kb, rep) => {
                    // 同步完成后热重载内存头像贴图缓存
                    self.champ_bitmaps = load_champion_bitmaps(&self.base_dir, &new_kb);
                    self.kb = new_kb;
                    self.status_banner = format!("✅ {}", rep.status_summary);
                    self.auto_sync_report = rep;
                    self.recompute_local();
                }
            }
        }

        if !app.windows().contains(&Window::MAIN) {
            app.quit();
        }
    }
}
