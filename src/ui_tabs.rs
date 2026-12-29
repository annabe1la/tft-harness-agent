//! Window 1: 海克斯深空无框主控窗口与 5 大功能 Tab 视图层（归属 `tft-ui-agent` 维护）
#![allow(unused_imports)]
use crate::app::{
    BgMessage, MONITOR_CHOICES, OVERLAY_WIDTH, PIVOT_MODE_CHOICES, QUICK_QUESTION_PILLS,
    SCOUT_DURATION_CHOICES, TftHarnessApp, build_season_select_options, cost_border_color,
    draw_champ_avatar, draw_unit_build_tile,
};
use crate::combat_sim::{CombatSimulator, SurvivalUrgencyTier};
use crate::config::{
    AI_HOTKEY_PRESETS, BLITZ_RANK_PRESETS, normalize_blitz_rank, normalize_proxy_url,
};
use crate::economy::{
    ChaseStatus, ContestedAction, CurrentTurnXpActionKind, EconomyEngine, StreakScenario,
};
use crate::kb::{BASE_ITEM_COMPONENTS, KnowledgeBase, OpggMetaDeck, SeasonAddonManifest};
use crate::llm::LlmClient;
use crate::meta_advisor::{AugmentPickVerdict, CompCommitmentPhase, PrimaryGoalKind, QualityGateState};
use crate::quest_solver::QuestActionKind;
use crate::unit_compare::{RecommendedItemProfile, UnitCompareEngine};
use crate::vision::VisionPipeline;
use cpui::{Bitmap, Color, Gradient, IconName, Sizing, Style, Ui};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::thread;


impl TftHarnessApp {
    // ======================= Window 1: 海克斯深空无框一体式 6-Tab 主控客户端 =======================
    pub(crate) fn render_main(&mut self, ui: &mut Ui<'_>) {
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

    // ----------------------- 声明式 Season Addon 插件条与通用求解工作台 -----------------------
    fn render_season_addons_bar_and_drawer(&mut self, ui: &mut Ui<'_>) {
        if self.kb.season_addons.is_empty() {
            return;
        }

        let addons: Vec<SeasonAddonManifest> = self.kb.season_addons.clone();
        let enabled_count = addons
            .iter()
            .filter(|a| !self.addon_disabled_ids.iter().any(|d| d == &a.id))
            .count();

        let cyan_col = Color::hex(0x38bdf8);
        let green_light = Color::hex(0x4ade80);
        let purple_col = Color::hex(0xc084fc);
        let muted_col = Color::hex(0x94a3b8);

        let mut click_select_id: Option<String> = None;
        let mut click_toggle_enable_id: Option<String> = None;

        ui.container(
            Style::column()
                .w_fill()
                .px(12)
                .py(9)
                .gap(8)
                .bg(Color::hex(0x0c1526))
                .border(1, Color::hex(0x243b5e))
                .rounded(14),
        )
        .children(|ui| {
            ui.flow().w_fill().items_center().gap(6).children(|ui| {
                ui.icon(IconName::Sparkle).size(15).text_color(purple_col);
                ui.text("本季 Addon 插件")
                    .text_size(12.2)
                    .font_bold()
                    .text_color(Color::hex(0xf1f5f9));
                ui.badge(format_args!("{enabled_count}/{}", addons.len())).primary();

                for manifest in &addons {
                    let is_disabled = self.addon_disabled_ids.iter().any(|d| d == &manifest.id);
                    let is_active = self.addon_panel_open
                        && self.selected_addon_id == manifest.id
                        && !is_disabled;
                    let chip_border = if is_active {
                        cyan_col.alpha(0.9)
                    } else if is_disabled {
                        Color::hex(0x1f2a3d)
                    } else {
                        Color::hex(0x2a4063)
                    };
                    let chip_bg = if is_active {
                        Color::hex(0x112b4a)
                    } else if is_disabled {
                        Color::hex(0x090f1b)
                    } else {
                        Color::hex(0x0e192d)
                    };

                    ui.container(
                        Style::row()
                            .pl(4)
                            .pr(2)
                            .py(2)
                            .gap(2)
                            .items_center()
                            .bg(chip_bg)
                            .border(1, chip_border)
                            .rounded(99),
                    )
                    .children(|ui| {
                        let label = if is_disabled {
                            format!("{} (已停用)", manifest.title)
                        } else {
                            manifest.title.clone()
                        };
                        let chip_btn = if is_active {
                            ui.button(label).primary().small()
                        } else if is_disabled {
                            ui.button(label).ghost().small()
                        } else {
                            ui.button(label).outline().small()
                        };
                        if chip_btn
                            .tooltip(if is_disabled {
                                "此插件已停用，点击右侧开关重新启用"
                            } else if manifest.subtitle.is_empty() {
                                "点击展开或收起插件工作台"
                            } else {
                                manifest.subtitle.as_str()
                            })
                            .clicked()
                            && !is_disabled
                        {
                            click_select_id = Some(manifest.id.clone());
                        }

                        if ui
                            .button(if is_disabled { "启用" } else { "停用" })
                            .icon(if is_disabled {
                                IconName::Close
                            } else {
                                IconName::Check
                            })
                            .icon_only()
                            .ghost()
                            .small()
                            .tooltip(if is_disabled {
                                format!("启用【{}】插件", manifest.title)
                            } else {
                                format!("停用【{}】插件", manifest.title)
                            })
                            .clicked()
                        {
                            click_toggle_enable_id = Some(manifest.id.clone());
                        }
                    });
                }

                if enabled_count == 0 {
                    ui.text("当前所有插件已停用，点击芯片右侧开关即可启用")
                        .text_size(11.0)
                        .text_color(muted_col);
                } else if !self.addon_panel_open {
                    ui.text("点击插件芯片展开实时工作台")
                        .text_size(11.0)
                        .text_color(green_light.alpha(0.85));
                }
            });
        });

        if let Some(id) = click_toggle_enable_id {
            self.toggle_addon_enabled(&id);
        }
        if let Some(id) = click_select_id {
            self.select_or_toggle_addon(&id);
        }

        if !self.addon_panel_open {
            return;
        }
        let Some(active_manifest) = self
            .kb
            .season_addons
            .iter()
            .find(|a| {
                a.id == self.selected_addon_id
                    && !self.addon_disabled_ids.iter().any(|d| d == &a.id)
            })
            .cloned()
        else {
            return;
        };

        match active_manifest.solver_kind.as_str() {
            "multi_trait_puzzle" => self.render_addon_multi_trait_puzzle(ui, &active_manifest),
            "dynamic_roster_unlock" => {
                self.render_addon_dynamic_roster_unlock(ui, &active_manifest)
            }
            other => {
                ui.container(
                    Style::row()
                        .w_fill()
                        .p(12)
                        .gap(8)
                        .items_center()
                        .bg(Color::hex(0x0b1322))
                        .border(1, Color::hex(0x2a4063))
                        .rounded(12),
                )
                .children(|ui| {
                    ui.icon(IconName::Info).size(15).text_color(Color::hex(0xfbbf24));
                    ui.text(format_args!(
                        "【{}】使用了当前客户端暂不支持的求解器类型：{other}",
                        active_manifest.title
                    ))
                    .text_sm()
                    .text_color(muted_col);
                });
            }
        }
    }

    fn render_addon_multi_trait_puzzle(
        &mut self,
        ui: &mut Ui<'_>,
        manifest: &SeasonAddonManifest,
    ) {
        let cyan_col = Color::hex(0x38bdf8);
        let green_light = Color::hex(0x4ade80);
        let amber_light = Color::hex(0xfbbf24);
        let muted_col = Color::hex(0x94a3b8);

        let official_task = self
            .kb
            .hero_tasks
            .iter()
            .find(|t| !manifest.target_champion.is_empty() && t.name == manifest.target_champion)
            .cloned();

        let owned_set: BTreeSet<String> = self.addon_owned_units.iter().cloned().collect();
        let locked_set: BTreeSet<String> = self.addon_locked_pillars.iter().cloned().collect();
        let emblem_set: BTreeSet<String> = self.addon_emblem_traits.iter().cloned().collect();
        let min_bps = self.kb.non_unique_trait_min_breakpoints();

        // 构造带转职纹章偏移的等效 OCR 羁绊表（严格匹配求解器契约：emblem_bonus = ocr_v - unit_v）
        let mut simulated_ocr: BTreeMap<String, u8> = BTreeMap::new();
        if !self.addon_emblem_traits.is_empty() {
            let mut unit_tr_cnt: BTreeMap<String, u8> = BTreeMap::new();
            let mut unique_owned: BTreeSet<&str> = BTreeSet::new();
            for u in self
                .addon_locked_pillars
                .iter()
                .chain(self.addon_owned_units.iter())
            {
                if unique_owned.insert(u.as_str()) && self.kb.get_champion(u).is_some() {
                    for tr in self
                        .kb
                        .effective_traits_of(u, &self.board.match_dynamic_traits)
                    {
                        *unit_tr_cnt.entry(tr).or_default() += 1;
                    }
                }
            }
            for tr in &self.addon_emblem_traits {
                let base = unit_tr_cnt.get(tr).copied().unwrap_or(0);
                let cur = simulated_ocr.get(tr).copied().unwrap_or(base);
                simulated_ocr.insert(tr.clone(), cur.saturating_add(1));
            }
        }

        let plan = self.kb.solve_combat_weighted_trait_puzzle(
            &self.addon_locked_pillars,
            &self.addon_owned_units,
            &simulated_ocr,
            &self.board.match_dynamic_traits,
            self.addon_target_level,
            self.addon_min_traits,
        );

        let dynamic_links: Vec<(String, usize)> = self
            .board
            .match_dynamic_traits
            .iter()
            .filter(|(_, members)| !members.is_empty())
            .map(|(k, v)| (k.clone(), v.len()))
            .collect();

        let lv8_trio = if manifest.params.show_lv8_stabilize_trio
            && !manifest.target_champion.is_empty()
        {
            self.kb
                .recommend_lv8_stabilization_trio_for_7cost(&manifest.target_champion)
        } else {
            None
        };

        let cost_filter = self.addon_picker_cost_filter;
        let mut filtered_champs: Vec<(String, u8)> = self
            .kb
            .champions
            .iter()
            .filter(|c| cost_filter == 0 || c.cost == cost_filter)
            .map(|c| (c.name.clone(), c.cost))
            .collect();
        filtered_champs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        let is_target_locked = !manifest.target_champion.is_empty()
            && self.board.active_special_quest == manifest.target_champion;

        let mut set_level: Option<usize> = None;
        let mut min_trait_delta: i32 = 0;
        let mut do_import = false;
        let mut do_clear = false;
        let mut do_lock_target = false;
        let mut set_cost_filter: Option<u8> = None;
        let mut cycle_unit: Option<String> = None;
        let mut toggle_emblem: Option<String> = None;

        ui.container(
            Style::column()
                .w_fill()
                .p(14)
                .gap(10)
                .bg(Color::hex(0x0b1424))
                .border(1, cyan_col.alpha(0.5))
                .rounded(16),
        )
        .children(|ui| {
            // 顶栏：标题 + 目标人口切换(8/9/10) + 目标非单人羁绊(-/+)
            ui.flow().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Layers).size(17).text_color(cyan_col);
                ui.text(&manifest.title).text_size(14.0).font_bold();
                if let Some(ref task) = official_task
                    && let Some(req_lv) = task.required_level
                {
                    ui.badge(format_args!("官方要求 Lv.{req_lv}")).primary();
                }
                ui.spacer();

                ui.row().items_center().gap(4).children(|ui| {
                    ui.text("目标人口:").text_sm().muted();
                    for lv in [8usize, 9, 10] {
                        let btn = if self.addon_target_level == lv {
                            ui.button(format!("{lv}")).primary().small()
                        } else {
                            ui.button(format!("{lv}")).outline().small()
                        };
                        if btn.clicked() {
                            set_level = Some(lv);
                        }
                    }
                });

                ui.row().items_center().gap(4).children(|ui| {
                    ui.text("目标羁绊:").text_sm().muted();
                    if ui.button("-").outline().small().clicked() {
                        min_trait_delta = -1;
                    }
                    ui.badge(format_args!("≥ {} 羁绊", self.addon_min_traits));
                    if ui.button("+").outline().small().clicked() {
                        min_trait_delta = 1;
                    }
                });
            });

            // 官方任务描述或插件副标题
            let desc_line = official_task
                .as_ref()
                .map(|t| t.desc.as_str())
                .filter(|d| !d.trim().is_empty())
                .unwrap_or(manifest.subtitle.as_str());
            if !desc_line.is_empty() {
                ui.text(desc_line)
                    .w_fill()
                    .line_height(17)
                    .text_size(11.6)
                    .text_color(Color::hex(0xcbd5e1));
            }

            // 快捷操作栏
            ui.flow().w_fill().items_center().gap(6).children(|ui| {
                if ui
                    .button("导入当前盘面")
                    .icon(IconName::Download)
                    .outline()
                    .small()
                    .tooltip("导入当前抓屏/手动盘面中的场上、备战席及已购入弈子")
                    .clicked()
                {
                    do_import = true;
                }
                if ui
                    .button("清空选择")
                    .icon(IconName::RotateCcw)
                    .ghost()
                    .small()
                    .clicked()
                {
                    do_clear = true;
                }
                if !manifest.target_champion.is_empty() {
                    let lock_btn = if is_target_locked {
                        ui.button(format!("已锁定本局目标：{}", manifest.target_champion))
                            .icon(IconName::Lock)
                            .primary()
                            .small()
                    } else {
                        ui.button(format!("锁定本局目标：{}", manifest.target_champion))
                            .icon(IconName::Unlock)
                            .outline()
                            .small()
                    };
                    if lock_btn.clicked() {
                        do_lock_target = true;
                    }
                }
                ui.text("点选三态：暗框未选 → 绿框已有(✓) → 金框锁死(锁) → 取消")
                    .text_size(10.8)
                    .text_color(muted_col);
            });

            // 跨 Addon 动态羁绊联动提示条
            if !dynamic_links.is_empty() {
                let summary: Vec<String> = dynamic_links
                    .iter()
                    .map(|(n, c)| format!("【{n}】{c} 名成员"))
                    .collect();
                ui.container(
                    Style::row()
                        .w_fill()
                        .px(10)
                        .py(6)
                        .gap(6)
                        .items_center()
                        .bg(Color::hex(0x063826).alpha(0.7))
                        .border(1, green_light.alpha(0.55))
                        .rounded(9),
                )
                .children(|ui| {
                    ui.icon(IconName::Link).size(14).text_color(green_light);
                    ui.text(format_args!(
                        "已自动纳入本局 {} 参与拼图求解！",
                        summary.join("、")
                    ))
                    .w_fill()
                    .text_size(11.4)
                    .font_medium()
                    .text_color(Color::hex(0xd1fae5));
                });
            }

            // 费级快筛条
            ui.flow().w_fill().items_center().gap(5).children(|ui| {
                ui.text("费级筛选:").text_sm().muted();
                for (fv, lbl) in [
                    (0u8, "全部"),
                    (1, "1费"),
                    (2, "2费"),
                    (3, "3费"),
                    (4, "4费"),
                    (5, "5费"),
                    (7, "7费"),
                ] {
                    let btn = if cost_filter == fv {
                        ui.button(lbl).primary().small()
                    } else {
                        ui.button(lbl).outline().small()
                    };
                    if btn.clicked() {
                        set_cost_filter = Some(fv);
                    }
                }
                ui.badge(format_args!(
                    "已选 {} / 锁死 {}",
                    owned_set.len(),
                    locked_set.len()
                ));
            });

            // 棋子头像三态点选网格
            ui.flow().w_fill().gap(6).children(|ui| {
                for (idx, (cname, _cost)) in filtered_champs.iter().enumerate() {
                    let is_locked = locked_set.contains(cname);
                    let is_owned = owned_set.contains(cname);
                    let (b_col, bg_col, tag_txt, tag_col) = if is_locked {
                        (amber_light, Color::hex(0x2a1e07), "锁", amber_light)
                    } else if is_owned {
                        (green_light, Color::hex(0x092418), "✓", green_light)
                    } else {
                        (Color::hex(0x1f2e47), Color::hex(0x09101d), "", muted_col)
                    };

                    ui.key(("addon_puzzle_pick", idx), |ui| {
                        let (_, tile_resp) = ui
                            .container(
                                Style::column()
                                    .w(64)
                                    .p(4)
                                    .gap(2)
                                    .items_center()
                                    .bg(bg_col)
                                    .border(if is_locked || is_owned { 2 } else { 1 }, b_col)
                                    .rounded(9),
                            )
                            .children_with_response(|ui| {
                                ui.container(Style::stack()).children(|ui| {
                                    draw_champ_avatar(
                                        ui,
                                        &self.champ_bitmaps,
                                        &self.kb,
                                        cname,
                                        34,
                                    );
                                    if !tag_txt.is_empty() {
                                        ui.container(
                                            Style::row()
                                                .absolute()
                                                .top(-3)
                                                .right(-4)
                                                .px(3)
                                                .py(0)
                                                .bg(b_col)
                                                .rounded(4),
                                        )
                                        .children(|ui| {
                                            ui.text(tag_txt)
                                                .text_size(9.2)
                                                .font_bold()
                                                .text_color(Color::hex(0x060a12));
                                        });
                                    }
                                });
                                ui.text(cname)
                                    .text_size(10.0)
                                    .text_color(if is_locked || is_owned {
                                        tag_col
                                    } else {
                                        Color::hex(0xcbd5e1)
                                    })
                                    .truncate();
                            });
                        if tile_resp.clicked() {
                            cycle_unit = Some(cname.clone());
                        }
                    });
                }
            });

            // 转职纹章点选条（动态读取全部非单人羁绊）
            if !min_bps.is_empty() {
                ui.flow().w_fill().items_center().gap(5).children(|ui| {
                    ui.text("转职纹章(+1):").text_sm().muted();
                    for tr in min_bps.keys() {
                        let picked = emblem_set.contains(tr);
                        let btn = if picked {
                            ui.button(format!("✓ {tr}")).primary().small()
                        } else {
                            ui.button(tr).outline().small()
                        };
                        if btn.clicked() {
                            toggle_emblem = Some(tr.clone());
                        }
                    }
                });
            }

            // 实时求解结果区
            let solved_cnt = plan.solved_active_traits.len();
            let target_cnt = self.addon_min_traits;
            let achieved = solved_cnt >= target_cnt;

            ui.container(
                Style::column()
                    .w_fill()
                    .p(12)
                    .gap(8)
                    .bg(Color::hex(0x080f1c))
                    .border(
                        1,
                        if achieved {
                            green_light.alpha(0.65)
                        } else {
                            amber_light.alpha(0.6)
                        },
                    )
                    .rounded(12),
            )
            .children(|ui| {
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    if achieved {
                        ui.badge(format_args!(
                            "✅ 拼图激活 {solved_cnt} / {target_cnt} 个非单人羁绊 · 已达标！"
                        ))
                        .success();
                    } else {
                        let gap = target_cnt.saturating_sub(solved_cnt);
                        ui.badge(format_args!(
                            "拼图激活 {solved_cnt} / {target_cnt} 个非单人羁绊 · 还差 {gap} 个"
                        ));
                    }
                    ui.text(format_args!(
                        "目标人口 Lv.{} · 当前已激活 {} 个",
                        plan.team_slots,
                        plan.current_active_non_unique.len()
                    ))
                    .text_sm()
                    .muted();
                });

                // 推荐阵容头像卡
                if !plan.solved_roster.is_empty() {
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for (rname, rcost) in &plan.solved_roster {
                            let is_locked = locked_set.contains(rname);
                            let is_owned = owned_set.contains(rname);
                            let (badge_txt, badge_col, border_col) = if is_locked {
                                ("锁", amber_light, amber_light.alpha(0.85))
                            } else if is_owned {
                                ("已有 ✓", green_light, green_light.alpha(0.75))
                            } else {
                                ("需补 +", cyan_col, cyan_col.alpha(0.5))
                            };

                            ui.container(
                                Style::column()
                                    .w(76)
                                    .p(5)
                                    .gap(3)
                                    .items_center()
                                    .bg(Color::hex(0x0d1729))
                                    .border(1, border_col)
                                    .rounded(10),
                            )
                            .children(|ui| {
                                draw_champ_avatar(
                                    ui,
                                    &self.champ_bitmaps,
                                    &self.kb,
                                    rname,
                                    34,
                                );
                                ui.text(format_args!("{rname}({rcost})"))
                                    .text_size(10.0)
                                    .font_medium()
                                    .truncate();
                                ui.text(badge_txt)
                                    .text_size(9.8)
                                    .font_bold()
                                    .text_color(badge_col);
                            });
                        }
                    });
                }

                // 激活的非单人羁绊标签清单
                if !plan.solved_active_traits.is_empty() {
                    ui.flow().w_fill().items_center().gap(5).children(|ui| {
                        ui.text("激活羁绊:").text_sm().muted();
                        for tr in &plan.solved_active_traits {
                            ui.badge(tr).success();
                        }
                    });
                }

                // 8 人口锁血三支柱（由 manifest.params.show_lv8_stabilize_trio 控制）
                if let Some((holder, bis_items, ranged_carry, main_tank)) = lv8_trio {
                    ui.container(Style::row().w_fill().h(1).bg(Color::hex(0x1e2f4a)))
                        .children(|_| {});
                    ui.flow().w_fill().items_center().gap(8).children(|ui| {
                        ui.text("🛡 8人口锁血三支柱:")
                            .text_sm()
                            .font_bold()
                            .text_color(amber_light);

                        ui.row().items_center().gap(4).children(|ui| {
                            draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, &holder, 24);
                            ui.text(format_args!("打工:{holder}")).text_sm().font_bold();
                        });

                        if !bis_items.is_empty() {
                            ui.flow().items_center().gap(4).children(|ui| {
                                ui.text("神装:").text_sm().muted();
                                for it in &bis_items {
                                    ui.row().items_center().gap(2).children(|ui| {
                                        if let Some(ibmp) = self.item_bitmaps.get(it) {
                                            ui.image(ibmp).size(18, 18).alt(it).tooltip(it);
                                        }
                                        ui.text(it).text_size(11.0).text_color(Color::hex(0xfde68a));
                                    });
                                }
                            });
                        }

                        ui.row().items_center().gap(4).children(|ui| {
                            draw_champ_avatar(
                                ui,
                                &self.champ_bitmaps,
                                &self.kb,
                                &ranged_carry,
                                24,
                            );
                            ui.text(format_args!("主C:{ranged_carry}")).text_sm();
                        });

                        ui.row().items_center().gap(4).children(|ui| {
                            draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, &main_tank, 24);
                            ui.text(format_args!("主坦:{main_tank}")).text_sm();
                        });
                    });
                }
            });
        });

        if let Some(lv) = set_level {
            self.addon_target_level = lv.clamp(4, 10);
        }
        if min_trait_delta != 0 {
            self.addon_min_traits =
                (self.addon_min_traits as i32 + min_trait_delta).clamp(1, 14) as usize;
        }
        if do_import {
            self.import_board_into_addon();
        }
        if do_clear {
            self.addon_owned_units.clear();
            self.addon_locked_pillars.clear();
            self.addon_emblem_traits.clear();
        }
        if do_lock_target {
            self.lock_addon_target_champion(&manifest.target_champion);
        }
        if let Some(fv) = set_cost_filter {
            self.addon_picker_cost_filter = fv;
        }
        if let Some(unit) = cycle_unit {
            self.cycle_addon_unit_state(&unit);
        }
        if let Some(tr) = toggle_emblem {
            self.toggle_addon_emblem(&tr);
        }
    }

    fn render_addon_dynamic_roster_unlock(
        &mut self,
        ui: &mut Ui<'_>,
        manifest: &SeasonAddonManifest,
    ) {
        let pink_col = Color::hex(0xf472b6);
        let green_light = Color::hex(0x4ade80);
        let cyan_col = Color::hex(0x38bdf8);
        let amber_light = Color::hex(0xfbbf24);
        let muted_col = Color::hex(0x94a3b8);

        let dyn_trait = manifest.params.dynamic_trait_name.clone();
        if dyn_trait.is_empty() {
            ui.container(
                Style::row()
                    .w_fill()
                    .p(12)
                    .bg(Color::hex(0x0b1322))
                    .border(1, Color::hex(0x2a4063))
                    .rounded(12),
            )
            .children(|ui| {
                ui.text(format_args!(
                    "【{}】缺少 dynamic_trait_name 参数配置",
                    manifest.title
                ))
                .text_sm()
                .text_color(muted_col);
            });
            return;
        }

        let official_task = self
            .kb
            .hero_tasks
            .iter()
            .find(|t| !manifest.target_champion.is_empty() && t.name == manifest.target_champion)
            .cloned();

        let roster = self
            .board
            .match_dynamic_traits
            .get(&dyn_trait)
            .cloned()
            .unwrap_or_default();
        let roster_set: BTreeSet<String> = roster.iter().cloned().collect();
        let cur_procs = self
            .board
            .dynamic_trait_proc_counts
            .get(&dyn_trait)
            .copied()
            .unwrap_or(0);
        let rule_target_procs = self
            .kb
            .season_rules
            .dynamic_roster_traits
            .get(&dyn_trait)
            .map(|r| r.unlock_proc_target)
            .unwrap_or(0);
        let target_procs = rule_target_procs
            .max(manifest.params.proc_target_count.max(0) as u32)
            .max(1);
        let is_target_locked = !manifest.target_champion.is_empty()
            && self.board.active_special_quest == manifest.target_champion;

        let cost_filter = self.addon_picker_cost_filter;
        let mut filtered_champs: Vec<(String, u8)> = self
            .kb
            .champions
            .iter()
            .filter(|c| cost_filter == 0 || c.cost == cost_filter)
            .map(|c| (c.name.clone(), c.cost))
            .collect();
        filtered_champs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        let plan = self.kb.solve_dynamic_roster_plan(&dyn_trait, &roster);

        let mut proc_delta: Option<i32> = None;
        let mut proc_reset = false;
        let mut do_lock_target = false;
        let mut do_import_board = false;
        let mut do_clear_roster = false;
        let mut set_cost_filter: Option<u8> = None;
        let mut toggle_member: Option<String> = None;

        ui.container(
            Style::column()
                .w_fill()
                .p(14)
                .gap(10)
                .bg(Color::hex(0x0b1424))
                .border(1, pink_col.alpha(0.5))
                .rounded(16),
        )
        .children(|ui| {
            // 顶栏
            ui.flow().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Sparkle).size(17).text_color(pink_col);
                ui.text(&manifest.title).text_size(14.0).font_bold();
                ui.badge(format_args!("已选 {} 名【{dyn_trait}】成员", roster.len()));
                if let Some(ref task) = official_task
                    && let Some(req_lv) = task.required_level
                {
                    ui.badge(format_args!("官方要求 Lv.{req_lv}")).primary();
                }
                ui.spacer();
                if !manifest.target_champion.is_empty() {
                    let lock_btn = if is_target_locked {
                        ui.button(format!("已锁定本局目标：{}", manifest.target_champion))
                            .icon(IconName::Lock)
                            .primary()
                            .small()
                    } else {
                        ui.button(format!("锁定本局目标：{}", manifest.target_champion))
                            .icon(IconName::Unlock)
                            .outline()
                            .small()
                    };
                    if lock_btn.clicked() {
                        do_lock_target = true;
                    }
                }
            });

            // 优先展示与正式服/season_rules 实装值一致的说明（防止官方静态 JS 滞后导致 15/20 冲突）
            let desc_line = if !manifest.subtitle.trim().is_empty() {
                manifest.subtitle.as_str()
            } else {
                official_task
                    .as_ref()
                    .map(|t| t.desc.as_str())
                    .unwrap_or("")
            };
            if !desc_line.is_empty() {
                ui.text(desc_line)
                    .w_fill()
                    .line_height(17)
                    .text_size(11.6)
                    .text_color(Color::hex(0xcbd5e1));
            }

            // 触发进度条与快捷按钮
            let ratio = ((cur_procs as f32) / (target_procs as f32)).clamp(0.0, 1.0);
            let done = cur_procs >= target_procs;
            ui.container(
                Style::column()
                    .w_fill()
                    .p(10)
                    .gap(6)
                    .bg(Color::hex(0x09111f))
                    .border(
                        1,
                        if done {
                            green_light.alpha(0.65)
                        } else {
                            pink_col.alpha(0.4)
                        },
                    )
                    .rounded(11),
            )
            .children(|ui| {
                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                    ui.text(format_args!(
                        "灵光一闪 / 触发计数：{cur_procs} / {target_procs}"
                    ))
                    .text_sm()
                    .font_bold()
                    .text_color(if done { green_light } else { pink_col });
                    if done {
                        ui.badge("已达成").success();
                    }
                    ui.spacer();
                    if ui.button("-1").outline().small().clicked() {
                        proc_delta = Some(-1);
                    }
                    if ui.button("+1").primary().small().clicked() {
                        proc_delta = Some(1);
                    }
                    if ui.button("+3").outline().small().clicked() {
                        proc_delta = Some(3);
                    }
                    if ui.button("归零").ghost().small().clicked() {
                        proc_reset = true;
                    }
                });

                ui.container(
                    Style::row()
                        .w_fill()
                        .h(8)
                        .bg(Color::hex(0x162238))
                        .rounded(4),
                )
                .children(|ui| {
                    if ratio > 0.0 {
                        ui.container(
                            Style::row()
                                .w(Sizing::Grow(ratio))
                                .h(8)
                                .bg(if done { green_light } else { pink_col })
                                .rounded(4),
                        )
                        .children(|_| {});
                    }
                    if ratio < 1.0 {
                        ui.container(
                            Style::row()
                                .w(Sizing::Grow((1.0 - ratio).max(0.001)))
                                .h(8),
                        )
                        .children(|_| {});
                    }
                });
            });

            // 快捷操作与费级快筛
            ui.flow().w_fill().items_center().gap(6).children(|ui| {
                if ui
                    .button("一键导入场上棋子")
                    .icon(IconName::Download)
                    .outline()
                    .small()
                    .clicked()
                {
                    do_import_board = true;
                }
                if !roster.is_empty()
                    && ui
                        .button("清空名单")
                        .icon(IconName::RotateCcw)
                        .ghost()
                        .small()
                        .clicked()
                {
                    do_clear_roster = true;
                }
                ui.text("费级:").text_sm().muted();
                for (fv, lbl) in [
                    (0u8, "全部"),
                    (1, "1费"),
                    (2, "2费"),
                    (3, "3费"),
                    (4, "4费"),
                    (5, "5费"),
                    (7, "7费"),
                ] {
                    let btn = if cost_filter == fv {
                        ui.button(lbl).primary().small()
                    } else {
                        ui.button(lbl).outline().small()
                    };
                    if btn.clicked() {
                        set_cost_filter = Some(fv);
                    }
                }
            });

            // 已选成员快捷标签
            if !roster.is_empty() {
                ui.flow().w_fill().items_center().gap(5).children(|ui| {
                    ui.text("当前成员(点击移出):").text_sm().muted();
                    for m in &roster {
                        let mut remove_it = false;
                        ui.container(
                            Style::row()
                                .px(6)
                                .py(2)
                                .gap(4)
                                .items_center()
                                .bg(Color::hex(0x1f142b))
                                .border(1, pink_col.alpha(0.7))
                                .rounded(9),
                        )
                        .children(|ui| {
                            draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, m, 20);
                            if ui.button(format_args!("{m} ×")).ghost().small().clicked() {
                                remove_it = true;
                            }
                        });
                        if remove_it {
                            toggle_member = Some(m.clone());
                        }
                    }
                });
            }

            // 成员点选头像网格（与 match_dynamic_traits 实时互通）
            ui.flow().w_fill().gap(6).children(|ui| {
                for (idx, (cname, _cost)) in filtered_champs.iter().enumerate() {
                    let picked = roster_set.contains(cname);
                    let b_col = if picked {
                        pink_col
                    } else {
                        Color::hex(0x1f2e47)
                    };
                    let bg_col = if picked {
                        Color::hex(0x28132b)
                    } else {
                        Color::hex(0x09101d)
                    };

                    ui.key(("addon_dyn_pick", idx), |ui| {
                        let (_, tile_resp) = ui
                            .container(
                                Style::column()
                                    .w(64)
                                    .p(4)
                                    .gap(2)
                                    .items_center()
                                    .bg(bg_col)
                                    .border(if picked { 2 } else { 1 }, b_col)
                                    .rounded(9),
                            )
                            .children_with_response(|ui| {
                                ui.container(Style::stack()).children(|ui| {
                                    draw_champ_avatar(
                                        ui,
                                        &self.champ_bitmaps,
                                        &self.kb,
                                        cname,
                                        34,
                                    );
                                    if picked {
                                        ui.container(
                                            Style::row()
                                                .absolute()
                                                .top(-3)
                                                .right(-4)
                                                .px(3)
                                                .py(0)
                                                .bg(pink_col)
                                                .rounded(4),
                                        )
                                        .children(|ui| {
                                            ui.text("✓")
                                                .text_size(9.2)
                                                .font_bold()
                                                .text_color(Color::hex(0x060a12));
                                        });
                                    }
                                });
                                ui.text(cname)
                                    .text_size(10.0)
                                    .text_color(if picked {
                                        pink_col
                                    } else {
                                        Color::hex(0xcbd5e1)
                                    })
                                    .truncate();
                            });
                        if tile_resp.clicked() {
                            toggle_member = Some(cname.clone());
                        }
                    });
                }
            });

            // 实时求解结果区
            if let Some(p) = plan {
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(12)
                        .gap(8)
                        .bg(Color::hex(0x080f1c))
                        .border(1, pink_col.alpha(0.5))
                        .rounded(12),
                )
                .children(|ui| {
                    ui.flow().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(format_args!(
                            "无公式核心过渡阵（{} 人）:",
                            p.best_core_units.len()
                        ))
                        .text_sm()
                        .font_bold()
                        .text_color(pink_col);
                        for cu in &p.best_core_units {
                            ui.row().items_center().gap(4).children(|ui| {
                                draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, cu, 26);
                                ui.text(cu).text_sm().font_bold();
                            });
                        }
                    });

                    if !p.bridge_units.is_empty() {
                        ui.flow().w_fill().items_center().gap(8).children(|ui| {
                            ui.text("外部高重叠桥梁卡:")
                                .text_sm()
                                .font_bold()
                                .text_color(cyan_col);
                            for (bu, btrs) in &p.bridge_units {
                                ui.row().items_center().gap(4).children(|ui| {
                                    draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, bu, 26);
                                    ui.text(format_args!("{bu}(+{})", btrs.join("/"))).text_sm();
                                });
                            }
                        });
                    }

                    if !p.activated_synergies.is_empty() {
                        ui.flow().w_fill().items_center().gap(5).children(|ui| {
                            ui.text("闭合羁绊:").text_sm().muted();
                            for syn in &p.activated_synergies {
                                ui.badge(syn).success();
                            }
                        });
                    }

                    let back_d = p.best_backline_driver.as_deref().unwrap_or("高攻速后排");
                    let front_d = p.best_frontline_driver.as_deref().unwrap_or("前排主坦");
                    ui.flow().w_fill().items_center().gap(8).children(|ui| {
                        ui.text("⚡ 高频叠层带装司机:")
                            .text_sm()
                            .font_bold()
                            .text_color(amber_light);
                        if let Some(ref b) = p.best_backline_driver {
                            draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, b, 22);
                        }
                        ui.text(format_args!("后排：{back_d}")).text_sm();
                        if let Some(ref f) = p.best_frontline_driver {
                            draw_champ_avatar(ui, &self.champ_bitmaps, &self.kb, f, 22);
                        }
                        ui.text(format_args!("前排：{front_d}")).text_sm();
                    });
                });
            }
        });

        let mut recompute = false;
        if let Some(delta) = proc_delta {
            let entry = self
                .board
                .dynamic_trait_proc_counts
                .entry(dyn_trait.clone())
                .or_insert(0);
            *entry = (*entry as i32 + delta).clamp(0, 999) as u32;
            recompute = true;
        }
        if proc_reset {
            self.board.dynamic_trait_proc_counts.insert(dyn_trait.clone(), 0);
            recompute = true;
        }
        if do_lock_target {
            self.lock_addon_target_champion(&manifest.target_champion);
        }
        if do_import_board {
            let entry = self
                .board
                .match_dynamic_traits
                .entry(dyn_trait.clone())
                .or_default();
            for u in &self.board.ally_units {
                if self.kb.get_champion(&u.name).is_some() && !entry.iter().any(|x| x == &u.name) {
                    entry.push(u.name.clone());
                }
            }
            recompute = true;
        }
        if do_clear_roster {
            self.board.match_dynamic_traits.remove(&dyn_trait);
            recompute = true;
        }
        if let Some(fv) = set_cost_filter {
            self.addon_picker_cost_filter = fv;
        }
        if let Some(m) = toggle_member {
            let entry = self
                .board
                .match_dynamic_traits
                .entry(dyn_trait)
                .or_default();
            if let Some(pos) = entry.iter().position(|x| x == &m) {
                entry.remove(pos);
            } else {
                entry.push(m);
            }
            recompute = true;
        }
        if recompute {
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
            self.render_season_addons_bar_and_drawer(ui);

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

            // ==================== 舱 4：对局视频 / 帧序列离线回放测试与战力评分自校准 ====================
            let mut trigger_replay_now = false;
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
                let pw = self.learner.power_weights();
                ui.flow().w_fill().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::Play)
                        .size(19)
                        .text_color(Color::hex(0xc084fc));
                    ui.heading("对局视频 / 连续截图离线回放测试 & 战力自校准");
                    ui.badge(format_args!(
                        "已校准样本 {} 场 · 胜负预测命中 {:.1}%",
                        pw.samples_calibrated, pw.win_pred_accuracy
                    ))
                    .primary();
                });

                ui.text("输入本地对局录像 (.mp4/.mkv，需系统 PATH 有 ffmpeg) 或连续截图文件夹路径，复用 100% 同源视觉管道离线检验阶段/海克斯识别轨迹，并通过真实掉血胜负在线训练当前赛季客观战力权重。")
                    .w_fill()
                    .text_sm()
                    .muted();

                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.container(Style::row().w(Sizing::FILL)).children(|ui| {
                        let sub = ui
                            .text_input(&mut self.replay_input_path)
                            .icon(IconName::Folder)
                            .clearable()
                            .placeholder("例如 D:\\Videos\\tft_match_01.mp4 或 D:\\tft_frames_dir")
                            .submitted();
                        if sub && !self.replay_input_path.trim().is_empty() {
                            trigger_replay_now = true;
                        }
                    });
                    if ui
                        .button("运行回放测试与自学习")
                        .icon(IconName::Play)
                        .primary()
                        .disabled(self.busy || self.replay_input_path.trim().is_empty())
                        .clicked()
                    {
                        trigger_replay_now = true;
                    }
                });

                ui.text(format_args!(
                    "当前赛季校准权重：承伤×{:.2} | 输出×{:.2} | 二星×{:.2} | 三星×{:.2} | 装备×{:.2} | 羁绊×{:.2}",
                    pw.ehp_weight,
                    pw.dps_weight,
                    pw.two_star_mult,
                    pw.three_star_mult,
                    pw.item_mult,
                    pw.trait_tier_mult
                ))
                .w_fill()
                .text_size(12.0)
                .text_color(Color::hex(0x38bdf8));

                if !self.last_replay_summary.is_empty() {
                    ui.text(&self.last_replay_summary)
                        .w_fill()
                        .text_sm()
                        .text_color(Color::hex(0x4ade80));
                }
            });
            if trigger_replay_now {
                self.spawn_video_replay_learning();
            }

            // ==================== 舱 5：720p 静态棋子造型模板仓 & 截图/视频帧一键点选录模台 ====================
            self.render_sprite_calibration_card(ui);
        });

        if let Some(sid) = season_to_switch {
            self.switch_active_season(sid);
        }
    }

    /// 提取指定图像（当前 720p 抓屏帧 / 本地截图 / 本地对局视频抽帧）中所有带 2D 血条的棋盘与备战席棋子框供点选录模
    fn extract_sprite_candidates_from_source(&mut self, use_live_capture: bool) {
        let source_img: Option<image::DynamicImage> = if use_live_capture {
            self.latest_captured_frame.clone()
        } else {
            let raw_p = PathBuf::from(self.sprite_calib_path.trim());
            if !raw_p.exists() {
                self.status_banner = format!("⚠️ 未找到文件或目录：{}", raw_p.display());
                return;
            }
            let ext = raw_p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "mp4" | "mkv" | "mov" | "avi" | "webm") {
                let tmp_frame = self
                    .base_dir
                    .join("data")
                    .join("bin")
                    .join("calib_video_frame.png");
                if let Some(parent) = tmp_frame.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = std::process::Command::new("ffmpeg")
                    .args([
                        "-y",
                        "-ss",
                        "00:02:00",
                        "-i",
                        raw_p.to_str().unwrap_or(""),
                        "-frames:v",
                        "1",
                        tmp_frame.to_str().unwrap_or(""),
                    ])
                    .output();
                if !tmp_frame.exists() {
                    let _ = std::process::Command::new("ffmpeg")
                        .args([
                            "-y",
                            "-i",
                            raw_p.to_str().unwrap_or(""),
                            "-frames:v",
                            "1",
                            tmp_frame.to_str().unwrap_or(""),
                        ])
                        .output();
                }
                let loaded = image::open(&tmp_frame).ok();
                let _ = fs::remove_file(&tmp_frame);
                loaded
            } else {
                image::open(&raw_p).ok()
            }
        };

        let Some(img) = source_img else {
            self.status_banner = if use_live_capture {
                "⚠️ 当前尚无已抓取的局内画面，请先开启捕获或填入本地截图/视频路径".into()
            } else {
                "⚠️ 读取截图或抽帧失败（视频文件请确认系统已安装 ffmpeg）".into()
            };
            return;
        };

        let hits = VisionPipeline::scan_720p_board_and_bench_sprites(
            &self.kb,
            &img,
            &self.board.all_observed_traits,
        );
        self.sprite_calib_candidates = hits
            .into_iter()
            .map(|det| {
                let thumb = det
                    .crop_image
                    .resize_exact(64, 64, image::imageops::FilterType::Triangle)
                    .to_rgba8();
                let bmp = Bitmap::from_rgba(64, 64, thumb.into_raw());
                (det, bmp)
            })
            .collect();
        self.selected_sprite_crop_idx = 0;
        self.status_banner = format!(
            "📸 已在 1280×720 标准画布上检出 {} 个棋盘/备战席棋子切片，点选切片后点击下方英雄名即可永久保存真实造型模板",
            self.sprite_calib_candidates.len()
        );
    }

    fn render_sprite_calibration_card(&mut self, ui: &mut Ui<'_>) {
        let total_tpls = self.kb.sprite_templates.len();
        let ingame_tpls = self
            .kb
            .sprite_templates
            .iter()
            .filter(|t| t.is_ingame)
            .count();

        let mut act_extract_live = false;
        let mut act_extract_file = false;
        let mut pick_crop_idx: Option<usize> = None;
        let mut save_for_hero: Option<String> = None;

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
            ui.flow().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Image)
                    .size(19)
                    .text_color(Color::hex(0x4ade80));
                ui.heading("720p 静态棋子造型模板仓 & 截图/视频帧一键点选记录");
                ui.badge(format_args!(
                    "已加载 {} 张模板 (实机切片 {} 张)",
                    total_tpls, ingame_tpls
                ))
                .primary();
            });

            ui.text("大版本内棋子在棋盘与备战席的静止造型固定不变：内置全套俯视预置底座开箱即用，你也可从当前抓屏或本地截图/对局录像中提取棋子框，一键点选英雄名保存为最高优先级的真实画面模板 (*_ingame.png)。")
                .w_fill()
                .text_sm()
                .muted();

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui
                    .button("提取当前抓屏帧棋子框")
                    .icon(IconName::Camera)
                    .primary()
                    .disabled(self.latest_captured_frame.is_none())
                    .clicked()
                {
                    act_extract_live = true;
                }
                ui.container(Style::row().w(Sizing::FILL)).children(|ui| {
                    let sub = ui
                        .text_input(&mut self.sprite_calib_path)
                        .icon(IconName::Folder)
                        .clearable()
                        .placeholder("或输入本地对局截图 (.png/.jpg) / 录像 (.mp4) 路径")
                        .submitted();
                    if sub && !self.sprite_calib_path.trim().is_empty() {
                        act_extract_file = true;
                    }
                });
                if ui
                    .button("从文件提取")
                    .icon(IconName::Search)
                    .outline()
                    .disabled(self.sprite_calib_path.trim().is_empty())
                    .clicked()
                {
                    act_extract_file = true;
                }
            });

            if !self.sprite_calib_candidates.is_empty() {
                ui.flow().w_fill().gap(10).children(|ui| {
                    for (idx, (det, bmp_opt)) in self.sprite_calib_candidates.iter().enumerate() {
                        let is_sel = idx == self.selected_sprite_crop_idx;
                        let b_col = if is_sel {
                            Color::hex(0x4ade80)
                        } else {
                            Color::hex(0x1e2f4a)
                        };
                        let guess = det
                            .matched_name
                            .as_deref()
                            .unwrap_or("待点选认领");
                        let (_, tile_resp) = ui
                            .container(
                                Style::column()
                                    .w(112)
                                    .p(7)
                                    .gap(4)
                                    .items_center()
                                    .bg(if is_sel {
                                        Color::hex(0x13263a)
                                    } else {
                                        Color::hex(0x09101d)
                                    })
                                    .border(if is_sel { 2 } else { 1 }, b_col)
                                    .rounded(12),
                            )
                            .children_with_response(|ui| {
                                ui.text(format_args!("{} · {}★", det.slot_label, det.star))
                                    .text_size(10.5)
                                    .text_color(Color::hex(0x94a3b8))
                                    .truncate();
                                if let Some(bmp) = bmp_opt {
                                    ui.image(bmp).size(56, 56).alt(&det.slot_label);
                                }
                                ui.text(format_args!(
                                    "{}{}",
                                    guess,
                                    if det.is_ingame_tpl { "✓" } else { "" }
                                ))
                                .text_size(11.5)
                                .font_bold()
                                .text_color(if det.matched_name.is_some() {
                                    Color::hex(0x38bdf8)
                                } else {
                                    Color::hex(0xfbbf24)
                                })
                                .truncate();
                            });
                        if tile_resp.clicked() {
                            pick_crop_idx = Some(idx);
                        }
                    }
                });

                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text(format_args!(
                        "将选中切片 #{} 保存为当前赛季实机模板：",
                        self.selected_sprite_crop_idx + 1
                    ))
                    .text_size(12.0)
                    .font_bold();
                    ui.container(Style::row().w(240)).children(|ui| {
                        ui.text_input(&mut self.sprite_calib_hero_filter)
                            .icon(IconName::Search)
                            .clearable()
                            .placeholder("筛选英雄中文名...");
                    });
                });

                let q = self.sprite_calib_hero_filter.trim().to_string();
                ui.flow().w_fill().gap(6).children(|ui| {
                    for ch in self
                        .kb
                        .champions
                        .iter()
                        .filter(|c| q.is_empty() || c.name.contains(&q))
                        .take(36)
                    {
                        if ui
                            .button(format!("{}({}费)", ch.name, ch.cost))
                            .outline()
                            .small()
                            .clicked()
                        {
                            save_for_hero = Some(ch.name.clone());
                        }
                    }
                });
            }
        });

        if act_extract_live {
            self.extract_sprite_candidates_from_source(true);
        } else if act_extract_file {
            self.extract_sprite_candidates_from_source(false);
        }
        if let Some(idx) = pick_crop_idx {
            self.selected_sprite_crop_idx = idx;
        }
        if let Some(hero_name) = save_for_hero
            && let Some((det, _)) = self
                .sprite_calib_candidates
                .get(self.selected_sprite_crop_idx)
                .cloned()
        {
            match self
                .kb
                .save_ingame_sprite_template(&self.base_dir, &hero_name, &det.crop_image)
            {
                Ok(saved_p) => {
                    if let Some((slot_det, _)) = self
                        .sprite_calib_candidates
                        .get_mut(self.selected_sprite_crop_idx)
                    {
                        slot_det.matched_name = Some(hero_name.clone());
                        slot_det.is_ingame_tpl = true;
                        slot_det.confidence = 1.0;
                    }
                    self.status_banner = format!(
                        "✅ 已永久记录【{hero_name}】真实画面模板 -> {}（当前版本自动最高优先级生效）",
                        saved_p.file_name().and_then(|s| s.to_str()).unwrap_or("")
                    );
                }
                Err(e) => {
                    self.status_banner = format!("⚠️ 保存模板失败: {e}");
                }
            }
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
