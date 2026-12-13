use crate::combat_sim::CombatMatchupReport;
use crate::config::AppConfig;
use crate::economy::ThreeStarReport;
use crate::harness::{FullAnalysisBundle, HarnessEngine, TacticalAdvice};
use crate::kb::KnowledgeBase;
use crate::llm::LlmClient;
use crate::quest_solver::SpecialQuestInsight;
use crate::state::{BoardCellZone, BoardState, ScoutLedger, UnitInstance};
use crate::vision::VisionPipeline;
use cpui::{App, AppControl, Appearance, Color, Locale, Options, Style, Theme, Ui, Waker, Window};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub enum BgMessage {
    HotkeyTriggered(HotkeyAction),
    AnalysisCompleted(Box<FullAnalysisBundle>, Option<BoardState>, String),
    ScoutCompleted(BoardState, std::collections::BTreeMap<String, i32>),
    StatusNotice(String),
    KbSynced(KnowledgeBase, String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    AnalyzeGeneral,
    ScoutOpponent,
    ThreeStarFocus,
    ResetMatch,
    ToggleOverlay,
}

const QUEST_MODES: [(usize, &str); 6] = [
    (0, "五杀乐队 (7五杀+Lv10+光明使者单场5杀)"),
    (1, "真实伤害 (5真伤+严格胜负序列控场)"),
    (2, "心之钢 (7心之钢+四维伤害/治疗木桶)"),
    (3, "K/DA (场上K/DA总星级达 21 星)"),
    (4, "史密奇7费解锁 (Lv9凑满9非独占羁绊)"),
    (5, "无特殊任务 (常规第一性原理胜负推演)"),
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

pub struct TftHarnessApp {
    pub base_dir: PathBuf,
    pub cfg: AppConfig,
    pub kb: KnowledgeBase,
    pub board: BoardState,
    pub ledger: ScoutLedger,
    pub advice: TacticalAdvice,
    pub three_star: Option<ThreeStarReport>,
    pub matchup: CombatMatchupReport,
    pub quests: Vec<SpecialQuestInsight>,

    pub active_tab: usize,
    pub quest_mode_idx: usize,
    pub add_ally_name: String,
    pub add_ally_zone_idx: usize,
    pub add_enemy_name: String,
    pub add_enemy_zone_idx: usize,
    pub patch_notes_input: String,
    pub status_banner: String,
    pub busy: bool,
    pub overlay_opened_once: bool,
    pub overlay_visible: bool,

    tx: Sender<BgMessage>,
    rx: Receiver<BgMessage>,
    waker: Option<Waker>,
    _hotkey_mgr: Option<GlobalHotKeyManager>,
}

impl TftHarnessApp {
    pub fn new(base_dir: PathBuf) -> Self {
        let cfg = AppConfig::load(&base_dir);
        let kb = KnowledgeBase::load(&base_dir);
        let board = BoardState::default();
        let ledger = ScoutLedger::default();
        let (three_star, matchup, quests) = HarnessEngine::evaluate_instant_local(&kb, &board, &ledger);
        let bundle = HarnessEngine::run_full_analysis(&base_dir, &kb, &cfg.llm, &board, &ledger, None);

        let (tx, rx) = channel();

        Self {
            base_dir,
            cfg,
            kb,
            board,
            ledger,
            advice: bundle.advice,
            three_star,
            matchup,
            quests,
            active_tab: 0,
            quest_mode_idx: 0,
            add_ally_name: "卡尔萨斯".into(),
            add_ally_zone_idx: 5,
            add_enemy_name: "阿卡丽".into(),
            add_enemy_zone_idx: 2,
            patch_notes_input: String::new(),
            status_banner: "就绪：本地已预存 93 名弈子三维数值与 92 个头像哈希指纹（按 Alt+1/2/3 或点击顶部按钮推演）".into(),
            busy: false,
            overlay_opened_once: false,
            overlay_visible: true,
            tx,
            rx,
            waker: None,
            _hotkey_mgr: None,
        }
    }

    pub fn overlay_window() -> Window {
        Window::named("overlay")
    }

    pub fn overlay_options() -> Options {
        let accent = Color::hex(0x38bdf8);
        Options::new("TFT Harness HUD")
            .size(390, 195)
            .position(26, 52)
            .resizable(false)
            .always_on_top(true)
            .decorations(false)
            .transparent(true)
            .click_through(true)
            .focused(false)
            .skip_taskbar(true)
            .appearance(Appearance::Dark)
            .locale(Locale::zh_cn())
            .themes(
                Theme::dark().with_accent(accent),
                Theme::dark().with_accent(accent),
            )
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

        let _ = mgr.register(hk_analyze);
        let _ = mgr.register(hk_scout);
        let _ = mgr.register(hk_three);
        let _ = mgr.register(hk_reset);
        let _ = mgr.register(hk_toggle);

        let id_a = hk_analyze.id();
        let id_s = hk_scout.id();
        let id_t = hk_three.id();
        let id_r = hk_reset.id();
        let id_h = hk_toggle.id();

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
        let (ts, mu, qs) = HarnessEngine::evaluate_instant_local(&self.kb, &self.board, &self.ledger);
        let det = HarnessEngine::run_full_analysis(
            &self.base_dir,
            &self.kb,
            &crate::config::LlmConfig::default(), // 本地零延迟刷新不用调远端 API
            &self.board,
            &self.ledger,
            None,
        );
        self.three_star = ts;
        self.matchup = mu;
        self.quests = qs;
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
            "正在抓屏并执行第一性原理物理推演 + AI 决策...".into()
        } else {
            "正在基于当前盘面参数请求第一性原理推演...".into()
        };

        let base_dir = self.base_dir.clone();
        let kb = self.kb.clone();
        let cfg = self.cfg.clone();
        let mut board = self.board.clone();
        let ledger = self.ledger.clone();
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
            let bundle = HarnessEngine::run_full_analysis(&base_dir, &kb, &cfg.llm, &board, &ledger, b64.as_deref());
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
                Err(_) => std::collections::BTreeMap::new(),
            };
            let _ = tx.send(BgMessage::ScoutCompleted(board, detected));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    // ======================= Window 2: 屏幕右上角透明置顶 + 100% 鼠标穿透 HUD =======================
    fn render_overlay(&mut self, ui: &mut Ui<'_>) {
        let card_bg = Color::hex(0x0b101c).alpha(0.90);
        let border_col = Color::hex(0x38bdf8).alpha(0.60);
        let green_col = Color::hex(0x4ade80);
        let yellow_col = Color::hex(0xfacc15);
        let red_col = Color::hex(0xf87171);
        let cyan_col = Color::hex(0x7dd3fc);

        ui.container(
            Style::column()
                .w_fill()
                .p(12)
                .gap(6)
                .bg(card_bg)
                .border(1, border_col)
                .rounded(10),
        )
        .children(|ui| {
            ui.text(format_args!(
                "阶段 {} | Lv.{} | {}G | {}HP | 巡视{}次",
                self.board.stage, self.board.level, self.board.gold, self.board.hp, self.ledger.scout_snapshots
            ))
            .text_sm()
            .font_medium()
            .text_color(cyan_col);

            let win_col = if self.matchup.win_probability_pct >= 62.0 {
                green_col
            } else if self.matchup.win_probability_pct >= 42.0 {
                yellow_col
            } else {
                red_col
            };
            ui.text(&self.advice.matchup_badge)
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
            ui.text(&self.advice.three_star_badge)
                .text_sm()
                .font_medium()
                .text_color(badge_col);

            for (idx, line) in self.advice.overlay_lines.iter().take(3).enumerate() {
                ui.text(format_args!("{}. {}", idx + 1, line)).text_sm();
            }

            ui.text("Alt+1推演 | Alt+2记牌 | Alt+3追三 | Alt+H显隐")
                .text_sm()
                .muted();
        });
    }

    // ======================= Window 1: 纯 CPU 暗黑原生主控推演仪表盘 =======================
    fn render_main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().p(18).gap(12).children(|ui| {
            // 顶部标题与全局动作栏
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.heading("TFT Harness² 第一性原理战局与追三参谋");
                ui.text(format_args!(
                    "[{} | 补丁 {} | {}弈子+{}头像已预存]",
                    self.kb.season_rules.season_name,
                    self.kb.version,
                    self.kb.champions.len(),
                    self.kb.icon_sigs.len()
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
                if ui.button("显隐穿透HUD (Alt+H)").outline().small().clicked() {
                    self.overlay_visible = !self.overlay_visible;
                    if self.overlay_visible {
                        ui.open_window(Self::overlay_window(), Self::overlay_options());
                    } else {
                        ui.hide_window_named(Self::overlay_window());
                    }
                }
                if ui.button("新局重置 (Alt+0)").small().clicked() {
                    self.board = BoardState::default();
                    self.ledger.reset();
                    self.recompute_local();
                    self.status_banner = "已重置新对局记牌账本与盘面状态。".into();
                }
            });

            // 状态通知横幅
            ui.text(format_args!("状态: {} | 引擎: {}", self.status_banner, self.advice.engine_source))
                .text_sm()
                .muted();

            // 顶部分段切换栏
            ui.segmented(&mut self.active_tab).children(|g| {
                g.item(0, "1. 第一性原理战局 & 棱彩任务推演");
                g.item(1, "2. 三星五费/七费精算 & 记牌矩阵");
                g.item(2, "3. API Key 与抓屏设置");
                g.item(3, "4. 赛季资源热同步 & Harness²进化");
            });

            ui.scroll().fill().children(|ui| {
                match self.active_tab {
                    0 => self.render_tab_combat_and_quests(ui),
                    1 => self.render_tab_three_star_and_ledger(ui),
                    2 => self.render_tab_settings(ui),
                    _ => self.render_tab_kb_and_harness(ui),
                }
            });
        });
    }

    fn render_tab_combat_and_quests(&mut self, ui: &mut Ui<'_>) {
        let mut changed = false;
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            // 第一块：胜负物理天平大卡
            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading(&self.matchup.verdict);
                    ui.text(format_args!(
                        "我方前排有效肉度(物理/魔法): {:.0} / {:.0} | 有效秒伤: {:.0}/s | 预计可扛: {:.1}s  <==>  敌方前排有效肉度: {:.0} / {:.0} | 有效秒伤: {:.0}/s | 预计崩溃: {:.1}s",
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

            // 第二块：特殊羁绊与棱彩任务逆向求解控制卡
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
                            && ui.checkbox(&mut self.board.quest_require_loss_this_turn, "本回合序列要求【必败(控败步)】").changed()
                        {
                            changed = true;
                        }
                    });

                    if self.quests.is_empty() {
                        ui.text("当前未开启特殊棱彩任务，引擎以最大化单场正面胜率为目标。").text_sm().muted();
                    } else {
                        for q in &self.quests {
                            ui.text(format_args!("{}  —  {}", q.quest_title, q.readiness_badge)).font_medium();
                            if let Some(rk) = &q.blocker_or_risk {
                                ui.text(format_args!("⚠️ {rk}")).text_sm().text_color(Color::hex(0xfca5a5));
                            }
                            for rec in &q.solver_recommendations {
                                ui.text(format_args!("  → {rec}")).text_sm();
                            }
                        }
                    }
                });
            });

            // 第三块：敌我场上弈子、星级、站位分区实时沙盘推演编辑器
            ui.row().w_fill().gap(14).items_start().children(|ui| {
                // 我方阵容沙盘
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("我方参战棋盘沙盘 (改星级/站位/主C即刻重算胜率)");
                    let mut remove_idx = None;
                    for (idx, u) in self.board.ally_units.iter_mut().enumerate() {
                        ui.key(("ally", idx), |ui| {
                            ui.card().children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.text(format_args!("{} ({}★)", u.name, u.star)).font_medium();
                                    if ui.button(if u.is_designated_carry { "★主C/光明使者" } else { "设为主C" }).small().outline().clicked() {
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
                                    ui.spacer();
                                    if ui.button("删").small().ghost().clicked() {
                                        remove_idx = Some(idx);
                                    }
                                });
                                if !u.items.is_empty() {
                                    ui.text(format_args!("装备: {}", u.items.join(" / "))).text_sm().muted();
                                }
                            });
                        });
                    }
                    if let Some(i) = remove_idx {
                        self.board.ally_units.remove(i);
                        changed = true;
                    }
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.text_input(&mut self.add_ally_name).placeholder("输入英雄名(如 娑娜/李青)");
                        ui.select(&mut self.add_ally_zone_idx, &ZONES);
                        if ui.button("添加至我方").outline().small().clicked() {
                            if let Some(matched) = self.kb.match_champion_name(&self.add_ally_name) {
                                self.board.ally_units.push(UnitInstance::new(matched, 2, idx_to_zone(self.add_ally_zone_idx)));
                                changed = true;
                            }
                        }
                    });
                });

                // 敌方阵容沙盘
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("对手参战棋盘沙盘 (Alt+2可从伤害栏自动提取)");
                    let mut remove_e = None;
                    for (idx, u) in self.board.enemy_units.iter_mut().enumerate() {
                        ui.key(("enemy", idx), |ui| {
                            ui.card().children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.text(format_args!("{} ({}★)", u.name, u.star)).font_medium();
                                    if ui.button("+星").small().clicked() {
                                        u.star = if u.star >= 3 { 1 } else { u.star + 1 };
                                        changed = true;
                                    }
                                    let mut z_idx = zone_to_idx(u.zone);
                                    if ui.select(&mut z_idx, &ZONES).changed() {
                                        u.zone = idx_to_zone(z_idx);
                                        changed = true;
                                    }
                                    ui.spacer();
                                    if ui.button("删").small().ghost().clicked() {
                                        remove_e = Some(idx);
                                    }
                                });
                                if !u.items.is_empty() {
                                    ui.text(format_args!("装备: {}", u.items.join(" / "))).text_sm().muted();
                                }
                            });
                        });
                    }
                    if let Some(i) = remove_e {
                        self.board.enemy_units.remove(i);
                        changed = true;
                    }
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.text_input(&mut self.add_enemy_name).placeholder("输入对手英雄(如 阿卡丽/纳什男爵)");
                        ui.select(&mut self.add_enemy_zone_idx, &ZONES);
                        if ui.button("添加至敌方").outline().small().clicked() {
                            if let Some(matched) = self.kb.match_champion_name(&self.add_enemy_name) {
                                self.board.enemy_units.push(UnitInstance::new(matched, 2, idx_to_zone(self.add_enemy_zone_idx)));
                                changed = true;
                            }
                        }
                    });
                });
            });

            // 完整文字推演报告
            ui.card().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.heading("综合战术推演详情");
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
            // 经济与追三参数调节面板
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

                    // 四大 7 费解锁状态开关
                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        ui.text("本局已解锁7费(仅已解锁进入个人7费池):").text_sm().muted();
                        for seven_name in ["纳什男爵", "洛", "史密奇", "娑娜"] {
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
                        }
                    });

                    if let Some(rep) = &self.three_star {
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
                        ui.text(format_args!("升级 vs 搜牌期望交叉点: {}", rep.level_vs_roll_advice)).text_sm();
                        for act in &rep.tactical_actions {
                            ui.text(format_args!("  • {act}")).text_sm();
                        }
                    }
                });
            });

            // 7费与5费全厅记牌生死线矩阵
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
                                Style::column()
                                    .w(245)
                                    .p(10)
                                    .gap(6)
                                    .border(1, border)
                                    .rounded(8),
                            )
                            .children(|ui| {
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
                                    ui.text(format_args!("我方:{s_cnt}")).text_sm();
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
                                    ui.text(format_args!("同行:{e_cnt}")).text_sm();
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
                    }
                });
            }
        });

        if changed {
            self.recompute_local();
        }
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
                        ui.text_input(&mut self.cfg.llm.model).placeholder("gpt-4o-mini / gemini-2.5-flash / deepseek-chat");
                    });
                    ui.checkbox(&mut self.cfg.llm.vision_enabled, "抓屏分析时同时附带压缩截图给多模态 VLM 辅助观察棋盘站位");

                    ui.field("游戏窗口标题匹配关键字 (为空则直接抓取指定显示器)").children(|ui| {
                        ui.text_input(&mut self.cfg.capture.window_keyword).placeholder("League of Legends");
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

    fn render_tab_kb_and_harness(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().gap(14).pb(20).children(|ui| {
            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("全量预存本地知识库与随赛季一键热同步");
                    ui.text(format_args!(
                        "当前本地预存状态：赛季 {} | 官方补丁号 {} | 三维全量弈子 {} 名 | 本地 2D 头像指纹 {} 个 | 羁绊 {} 个 | 装备 {} 件 | 强化符文 {} 个",
                        self.kb.season_rules.season_name,
                        self.kb.version,
                        self.kb.champions.len(),
                        self.kb.icon_sigs.len(),
                        self.kb.traits.len(),
                        self.kb.items.len(),
                        self.kb.augments.len()
                    ))
                    .text_sm();
                    ui.text("所有棋子三维面板与 2D 头像均已持久化保存在 data/ 目录，离线断网亦可毫秒级完成识别与物理胜负模拟。遇到新赛季或数值热补丁可点击下方按钮增量更新：")
                        .text_sm()
                        .muted();

                    if ui.button("立即从英雄联盟国服官方源检查并增量同步最新数值与头像").primary().clicked() {
                        let base_dir = self.base_dir.clone();
                        let tx = self.tx.clone();
                        let waker = self.waker.clone();
                        self.status_banner = "正在连接国服官方 gtimg 接口增量同步最新三维数值与头像指纹...".into();
                        thread::spawn(move || {
                            match KnowledgeBase::sync_online_gtimg(&base_dir) {
                                Ok(summary) => {
                                    let new_kb = KnowledgeBase::load(&base_dir);
                                    let _ = tx.send(BgMessage::KbSynced(new_kb, summary));
                                }
                                Err(e) => {
                                    let _ = tx.send(BgMessage::StatusNotice(format!("❌ 同步失败: {e}")));
                                }
                            }
                            if let Some(w) = waker {
                                w.wake();
                            }
                        });
                    }
                });
            });

            ui.card().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.heading("Harness² 双层递归进化台 (Propose → Probe → Compose)");
                    ui.text("粘贴新小版本平衡性改动或实战复盘总结，系统将生成新 Modular Skill，并在本地死卡/未解锁基准盘面上通过 0 违规沙盒测试后自动备份合入（无需重编译 Rust）：")
                        .text_sm()
                        .muted();
                    ui.textarea(&mut self.patch_notes_input)
                        .placeholder("例如：16.24b 补丁：莫德凯撒基础护甲上调 10 点；五杀乐队棱彩任务期间建议优先给光明使者做水银/夜之锋刃防集火暴毙...");

                    ui.row().gap(10).children(|ui| {
                        if ui.button("执行 Propose → Probe → Compose 进化").primary().clicked() {
                            match HarnessEngine::evolve_from_patch_notes(
                                &self.base_dir,
                                &self.kb,
                                &self.cfg.llm,
                                &self.patch_notes_input,
                            ) {
                                Ok(msg) => {
                                    self.status_banner = msg;
                                    self.patch_notes_input.clear();
                                }
                                Err(e) => self.status_banner = format!("❌ 进化被拦截: {e}"),
                            }
                        }
                        if ui.button("一键回滚至上一版 Harness 快照").outline().clicked() {
                            match HarnessEngine::rollback_last(&self.base_dir) {
                                Ok(msg) => self.status_banner = msg,
                                Err(e) => self.status_banner = format!("提示: {e}"),
                            }
                        }
                    });
                });
            });
        });
    }
}

trait UiHideNamedExt {
    fn hide_window_named(&mut self, win: Window);
}

impl UiHideNamedExt for Ui<'_> {
    fn hide_window_named(&mut self, _win: Window) {
        // 交由 App::update 统一处理跨窗口显隐请求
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
            self.init_hotkeys(w);
        }

        // 启动时自动打开右上角透明置顶 + 100% 鼠标穿透悬浮窗
        if !self.overlay_opened_once && app.windows().contains(&Window::MAIN) {
            self.overlay_opened_once = true;
            app.open_window(Self::overlay_window(), Self::overlay_options());
        }

        // 同步悬浮窗显隐状态
        let is_ov_vis = app.is_window_visible(Self::overlay_window());
        if self.overlay_visible && !is_ov_vis && self.overlay_opened_once {
            app.open_window(Self::overlay_window(), Self::overlay_options());
        } else if !self.overlay_visible && is_ov_vis {
            app.hide_window(Self::overlay_window());
        }

        // 处理后台线程与全局快捷键事件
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
                        self.board = BoardState::default();
                        self.ledger.reset();
                        self.recompute_local();
                        self.status_banner = "快捷键 Alt+0: 已重置新对局记牌账本！".into();
                    }
                    HotkeyAction::ToggleOverlay => {
                        self.overlay_visible = !self.overlay_visible;
                        if self.overlay_visible {
                            app.open_window(Self::overlay_window(), Self::overlay_options());
                        } else {
                            app.hide_window(Self::overlay_window());
                        }
                    }
                },
                BgMessage::AnalysisCompleted(bundle, updated_board, note) => {
                    self.busy = false;
                    if let Some(b) = updated_board {
                        self.board = b;
                    }
                    self.advice = bundle.advice;
                    self.three_star = bundle.three_star;
                    self.matchup = bundle.matchup;
                    self.quests = bundle.quests;
                    self.status_banner = if note.is_empty() {
                        "✅ 战局物理推演与追三精算已更新".into()
                    } else {
                        format!("✅ {note}")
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
                BgMessage::KbSynced(new_kb, summary) => {
                    self.busy = false;
                    self.kb = new_kb;
                    self.recompute_local();
                    self.status_banner = format!("✅ {summary}");
                }
            }
        }

        // 当主控窗口关闭时，连同悬浮窗一并干净退出进程
        if !app.windows().contains(&Window::MAIN) {
            app.quit();
        }
    }
}
