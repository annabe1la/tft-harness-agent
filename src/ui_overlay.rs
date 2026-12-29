//! Window 2: 极简两段式穿透悬浮窗 HUD 视图层（归属 `tft-ui-agent` 维护）
#![allow(unused_imports)]
use crate::app::{
    BgMessage, MONITOR_CHOICES, OVERLAY_WIDTH, PIVOT_MODE_CHOICES, QUICK_QUESTION_PILLS,
    SCOUT_DURATION_CHOICES, TftHarnessApp, cost_border_color, draw_champ_avatar,
    draw_unit_build_tile,
};
use crate::combat_sim::{CombatSimulator, SurvivalUrgencyTier};
use crate::config::{AI_HOTKEY_PRESETS, BLITZ_RANK_PRESETS, normalize_proxy_url};
use crate::economy::{ChaseStatus, ContestedAction, CurrentTurnXpActionKind, StreakScenario};
use crate::kb::{BASE_ITEM_COMPONENTS, KnowledgeBase, OpggMetaDeck};
use crate::llm::LlmClient;
use crate::meta_advisor::{AugmentPickVerdict, CompCommitmentPhase, PrimaryGoalKind, QualityGateState};
use crate::quest_solver::QuestActionKind;
use crate::unit_compare::UnitCompareEngine;
use crate::vision::VisionPipeline;
use cpui::{Bitmap, Color, Gradient, IconName, Sizing, Style, Ui};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::thread;


impl TftHarnessApp {
    // ======================= Window 2: Pi 极简两段式悬浮窗 (零报警噪音 · 单卡4行指令 · Alt+Q即发即退焦点对话) =======================
    #[cfg(test)]
    pub fn render_overlay_for_test(&mut self, ui: &mut Ui<'_>) {
        self.render_overlay(ui);
    }

    pub(crate) fn render_overlay(&mut self, ui: &mut Ui<'_>) {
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
            .map(|a| (a.h - 28.0).clamp(260.0, 760.0))
            .unwrap_or(680.0);

        let effective_lock = self.overlay_locked && !self.question_box_open;
        ui.set_click_through(effective_lock);

        let is_aug_active = self.pi_decision.is_augment_choice
            && (self.meta_report.augment_advisor.is_active
                || !self.board.pending_augment_choices.is_empty());

        let green_light = Color::hex(0x4ade80);
        let amber_col = Color::hex(0xf59e0b);
        let amber_light = Color::hex(0xfbbf24);
        let red_col = Color::hex(0xf87171);
        let cyan_col = Color::hex(0x38bdf8);
        let purple_col = Color::hex(0xc084fc);
        let muted_col = Color::hex(0x94a3b8);

        let border_col = if is_aug_active {
            purple_col
        } else if effective_lock {
            cyan_col.alpha(0.48)
        } else {
            amber_light.alpha(0.80)
        };

        let mut clicked_ctrl = false;
        let mut trigger_quick_refresh = false;
        let mut trigger_clear_hud = false;
        let mut trigger_clear_intent = false;
        let mut trigger_lock_top1 = false;
        let mut chosen_question: Option<String> = None;

        let (_, card_resp) = ui
            .container(
                Style::column()
                    .w_fill()
                    .p(11)
                    .gap(7)
                    .bg(Color::hex(0x070c17).alpha(0.95))
                    .bg_gradient(Gradient::linear(
                        180.0,
                        Color::hex(0x101c31).alpha(0.96),
                        Color::hex(0x070b14).alpha(0.96),
                    ))
                    .border(if is_aug_active { 2 } else { 1 }, border_col)
                    .rounded(16),
            )
            .children_with_response(|ui| {
                // ------------------ 1. 极简顶栏：品牌短标 + 窗口按钮 ------------------
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(5)
                    .drag_window()
                    .children(|ui| {
                        if let Some(icon) = &self.app_icon {
                            ui.image(icon).size(18, 18).alt("TFT Harness²");
                        }
                        ui.text("TFT Harness²")
                            .text_size(11.8)
                            .font_bold()
                            .text_color(Color::hex(0xf1f5f9))
                            .truncate();

                        let mode_col = if effective_lock { cyan_col } else { amber_light };
                        ui.container(
                            Style::row()
                                .px(6)
                                .py(1)
                                .gap(3)
                                .items_center()
                                .bg(mode_col.alpha(0.15))
                                .border(1, mode_col.alpha(0.4))
                                .rounded(99),
                        )
                        .children(|ui| {
                            ui.icon(if effective_lock {
                                IconName::Lock
                            } else {
                                IconName::Move
                            })
                            .size(10)
                            .text_color(mode_col);
                            ui.text(if effective_lock { "穿透(Alt+L)" } else { "可拖" })
                                .text_size(10.0)
                                .text_color(mode_col)
                                .truncate();
                        });

                        if self.ai_streaming {
                            ui.spinner().size(12);
                        }

                        ui.spacer();

                        if !effective_lock {
                            if ui
                                .button("对话")
                                .icon(IconName::MessageCircle)
                                .outline()
                                .small()
                                .tooltip("开启/收起对话输入框 (Alt+Q · 回车发送后自动归还游戏焦点)")
                                .clicked()
                            {
                                clicked_ctrl = true;
                                self.open_floating_question_box();
                            }
                            if !self.kb.season_addons.is_empty()
                                && ui
                                    .button("插件")
                                    .icon(IconName::Sparkle)
                                    .icon_only()
                                    .ghost()
                                    .small()
                                    .tooltip("打开本季 Addon 插件工作台")
                                    .clicked()
                            {
                                clicked_ctrl = true;
                                self.active_tab = 1;
                                if !self.addon_panel_open
                                    && let Some(target_id) = self
                                        .kb
                                        .season_addons
                                        .iter()
                                        .find(|a| {
                                            !self.addon_disabled_ids.iter().any(|d| d == &a.id)
                                        })
                                        .map(|a| a.id.clone())
                                {
                                    self.select_or_toggle_addon(&target_id);
                                }
                            }
                            if ui
                                .button("刷新")
                                .icon(IconName::Refresh)
                                .icon_only()
                                .ghost()
                                .small()
                                .tooltip("立即重抓画面并推演")
                                .clicked()
                            {
                                clicked_ctrl = true;
                                trigger_quick_refresh = true;
                            }
                            if (self.has_active_playbook || self.in_game_detected)
                                && ui
                                    .button("清空")
                                    .icon(IconName::RotateCcw)
                                    .icon_only()
                                    .ghost()
                                    .small()
                                    .tooltip("清空本局状态")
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
                                .tooltip("折叠或展开悬浮窗面板")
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
                                .tooltip("锁定鼠标穿透 (Alt+L)")
                                .clicked()
                            {
                                clicked_ctrl = true;
                                self.question_box_open = false;
                                self.overlay_locked = true;
                                self.restore_overlay_click_through_pending = true;
                            }
                            if ui
                                .button("隐藏")
                                .icon(IconName::Close)
                                .icon_only()
                                .ghost()
                                .small()
                                .tooltip("隐藏悬浮窗 (Alt+H 唤出)")
                                .clicked()
                            {
                                clicked_ctrl = true;
                                self.overlay_visible = false;
                            }
                        }
                    });

                // ------------------ 顶栏次行：阶段 · 等级 · 金币 · 血量 · 敌我战力分流式胶囊 ------------------
                ui.flow().w_fill().items_center().gap(5).children(|ui| {
                    if !self.in_game_detected && !self.has_active_playbook {
                        ui.container(Style::row().px(8).py(2).bg(Color::hex(0x192740)).rounded(99))
                            .children(|ui| {
                                ui.text(format_args!("{} · 待进局自动感知", self.kb.season_id))
                                    .text_size(10.6)
                                    .text_color(Color::hex(0xe2e8f0))
                                    .truncate();
                            });
                    } else {
                        let hp_fg = match self.matchup.survival.tier {
                            SurvivalUrgencyTier::LastStandAllIn | SurvivalUrgencyTier::Emergency => red_col,
                            SurvivalUrgencyTier::Caution => amber_light,
                            SurvivalUrgencyTier::Healthy => green_light,
                        };
                        let p_ratio = self.pi_decision.power_ratio;
                        let pwr_fg = if p_ratio >= 1.02 {
                            green_light
                        } else if p_ratio >= 0.86 {
                            amber_light
                        } else {
                            red_col
                        };
                        for (txt, fg, bg) in [
                            (self.board.stage.clone(), Color::hex(0xf8fafc), Color::hex(0x1e2f4a)),
                            (format!("Lv.{}", self.board.level), cyan_col, cyan_col.alpha(0.15)),
                            (format!("{}G", self.board.gold), amber_light, amber_col.alpha(0.15)),
                            (
                                format!(
                                    "{}HP(败-{}·{:.1}场)",
                                    self.board.hp,
                                    self.matchup.survival.expected_loss_dmg,
                                    self.pi_decision.tolerance_lives
                                ),
                                hp_fg,
                                hp_fg.alpha(0.15),
                            ),
                            (
                                format!(
                                    "⚔️{:.0}(vs{:.0})",
                                    self.pi_decision.ally_power, self.pi_decision.ref_enemy_power
                                ),
                                pwr_fg,
                                pwr_fg.alpha(0.15),
                            ),
                        ] {
                            ui.container(Style::row().px(7).py(2).bg(bg).rounded(99))
                                .children(|ui| {
                                    ui.text(txt)
                                        .text_size(10.6)
                                        .font_bold()
                                        .text_color(fg)
                                        .truncate();
                                });
                        }
                    }
                });

                if self.overlay_collapsed {
                    let mini_summary = if is_aug_active {
                        self.pi_decision.augment_pick_line.as_str()
                    } else if self.in_game_detected || self.has_active_playbook {
                        self.pi_decision.line_tempo.as_str()
                    } else {
                        "等待进入对局（每回合与选海克斯自动更新 · Alt+Q 对话）"
                    };
                    ui.text(mini_summary)
                        .w_fill()
                        .line_height(16)
                        .text_size(11.0)
                        .text_color(Color::hex(0xcbd5e1))
                        .truncate();
                    return;
                }

                // 若主动开了 Alt+2 巡视连拍窗，仅显示极细 1 行进度提示
                if self.scout_window_cancel.is_some() {
                    let rem_sec = (self.scout_remaining_ms as f32) / 1000.0;
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(8)
                            .py(4)
                            .gap(6)
                            .items_center()
                            .bg(Color::hex(0x063826).alpha(0.85))
                            .border(1, green_light.alpha(0.6))
                            .rounded(8),
                    )
                    .children(|ui| {
                        ui.spinner().size(11);
                        ui.text(format_args!(
                            "巡视采样 ({rem_sec:.1}s · 已扫{}帧) · 按 1/2 查看对手自动打分记牌",
                            self.scout_captured_count
                        ))
                        .w_fill()
                        .text_size(10.8)
                        .text_color(green_light)
                        .truncate();
                    });
                }

                // ------------------ 2. 单张核心决策卡（海克斯三选一 vs 普通回合极简 4 行） ------------------
                if !self.in_game_detected && !self.has_active_playbook && !is_aug_active {
                    let is_cap_on = self.capture_running.load(Ordering::Relaxed);
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(4)
                            .bg(Color::hex(0x0c1627))
                            .border(1, Color::hex(0x1e2f4a))
                            .rounded(12),
                    )
                    .children(|ui| {
                        ui.text(if is_cap_on {
                            "🟢 静默监控已开启 · 进局每回合自动推送 4 行指令"
                        } else {
                            "⚪ 监控已暂停 · 请在主窗口恢复捕获"
                        })
                        .w_fill()
                        .text_size(11.6)
                        .font_bold()
                        .text_color(if is_cap_on { green_light } else { amber_light });
                        ui.text("• 每回合提示【方向 / 留买 / 卖牌 / 节奏】，选强化自动帮选；\n• 按 Alt+Q 随时对话（回车发送即归还游戏焦点，不吞 D/F）。")
                            .w_fill()
                            .line_height(16)
                            .text_size(10.8)
                            .text_color(muted_col);
                    });
                } else if is_aug_active {
                    // 态 A：海克斯强化三选一置顶单卡
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(5)
                            .bg(Color::hex(0x16112d).alpha(0.96))
                            .border(1, purple_col.alpha(0.8))
                            .rounded(12),
                    )
                    .children(|ui| {
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.icon(IconName::Sparkle).size(14).text_color(purple_col);
                            ui.text(format_args!("海克斯强化选择 · {}", self.board.stage))
                                .text_size(11.2)
                                .font_bold()
                                .text_color(purple_col);
                        });
                        ui.text(&self.pi_decision.augment_pick_line)
                            .w_fill()
                            .line_height(18)
                            .text_size(12.4)
                            .font_bold()
                            .text_color(green_light);
                        ui.text(&self.pi_decision.augment_reason_line)
                            .w_fill()
                            .line_height(17)
                            .text_size(11.2)
                            .text_color(Color::hex(0xe2e8f0));
                    });
                } else {
                    // 态 B：普通回合极简 4 行实战指令卡（方向 / 留·买 / 卖牌 / 节奏）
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

                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(Color::hex(0x0c1729).alpha(0.95))
                            .border(1, Color::hex(0x213654))
                            .rounded(12),
                    )
                    .children(|ui| {
                        // 第 1 行：【方向】
                        ui.row().w_fill().items_start().gap(6).children(|ui| {
                            ui.text("方向")
                                .text_size(11.0)
                                .font_bold()
                                .text_color(cyan_col);
                            ui.text(&self.pi_decision.line_direction)
                                .w(Sizing::Grow(1.0))
                                .line_height(17)
                                .text_size(11.6)
                                .font_bold()
                                .text_color(Color::hex(0xf8fafc));
                            if !effective_lock {
                                if self.board.base_intent.is_active() {
                                    if ui.button("解锁").ghost().small().clicked() {
                                        clicked_ctrl = true;
                                        trigger_clear_intent = true;
                                    }
                                } else if !self.meta_report.top_recommendations.is_empty()
                                    && ui.button("锁阵").outline().small().clicked()
                                {
                                    clicked_ctrl = true;
                                    trigger_lock_top1 = true;
                                }
                            }
                        });

                        // 商店现牌立抓绿标（仅当商店 5 张牌里恰好刷出目标牌时高亮一行）
                        if !shop_must_buys.is_empty() {
                            ui.container(
                                Style::row()
                                    .w_fill()
                                    .px(8)
                                    .py(4)
                                    .gap(5)
                                    .items_center()
                                    .bg(Color::hex(0x063826).alpha(0.92))
                                    .border(1, green_light)
                                    .rounded(7),
                            )
                            .children(|ui| {
                                ui.icon(IconName::ShoppingBag)
                                    .size(13)
                                    .text_color(green_light);
                                ui.text(format_args!(
                                    "商店现牌立拿：【{}】",
                                    shop_must_buys.join(" / ")
                                ))
                                .w_fill()
                                .text_size(11.3)
                                .font_bold()
                                .text_color(Color::hex(0xecfdf5));
                            });
                        }

                        // 第 2 行：【留·买】
                        ui.row().w_fill().items_start().gap(6).children(|ui| {
                            ui.text("留买")
                                .text_size(11.0)
                                .font_bold()
                                .text_color(green_light);
                            ui.text(&self.pi_decision.line_hold_buy)
                                .w(Sizing::Grow(1.0))
                                .line_height(17)
                                .text_size(11.3)
                                .text_color(Color::hex(0xe2e8f0));
                        });

                        // 第 3 行：【卖牌】
                        ui.row().w_fill().items_start().gap(6).children(|ui| {
                            ui.text("卖牌")
                                .text_size(11.0)
                                .font_bold()
                                .text_color(amber_light);
                            ui.text(&self.pi_decision.line_sell)
                                .w(Sizing::Grow(1.0))
                                .line_height(17)
                                .text_size(11.3)
                                .text_color(Color::hex(0xfef3c7));
                        });

                        // 第 4 行：【节奏】
                        let tempo_col = if self.matchup.survival.tier.is_emergency_or_worse() {
                            red_col
                        } else {
                            purple_col
                        };
                        ui.row().w_fill().items_start().gap(6).children(|ui| {
                            ui.text("节奏")
                                .text_size(11.0)
                                .font_bold()
                                .text_color(tempo_col);
                            ui.text(&self.pi_decision.line_tempo)
                                .w(Sizing::Grow(1.0))
                                .line_height(17)
                                .text_size(11.4)
                                .font_medium()
                                .text_color(if self.matchup.survival.tier.is_emergency_or_worse() {
                                    red_col
                                } else {
                                    Color::hex(0xf1f5f9)
                                });
                        });
                    });
                }

                // ------------------ 3. 底部极简上下文对话区（最近对话微回显 + Alt+Q 回车即发即退焦点） ------------------
                if let Some((last_q, last_a)) = self.pi_session.recent_chat_pairs.last() {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(9)
                            .py(6)
                            .gap(3)
                            .bg(Color::hex(0x0a1322))
                            .border(1, Color::hex(0x1e3250))
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.text(format_args!("你：{last_q}"))
                            .w_fill()
                            .text_size(10.6)
                            .text_color(muted_col)
                            .truncate();
                        ui.text(format_args!("参谋：{last_a}"))
                            .w_fill()
                            .line_height(16)
                            .text_size(11.1)
                            .text_color(cyan_col);
                    });
                } else if let Some(ref reply) = self.pi_decision.chat_reply {
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(9)
                            .py(5)
                            .bg(Color::hex(0x0a1322))
                            .border(1, cyan_col.alpha(0.4))
                            .rounded(9),
                    )
                    .children(|ui| {
                        ui.text(format_args!("参谋：{reply}"))
                            .w_fill()
                            .line_height(16)
                            .text_size(11.1)
                            .text_color(cyan_col);
                    });
                }

                if self.question_box_open {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(8)
                            .gap(6)
                            .bg(Color::hex(0x10203a))
                            .border(1, cyan_col)
                            .rounded(10),
                    )
                    .children(|ui| {
                        ui.row().w_fill().items_center().gap(5).children(|ui| {
                            ui.container(Style::row().w(Sizing::FILL)).children(|ui| {
                                let submitted = ui
                                    .text_input(&mut self.user_question_draft)
                                    .autofocus()
                                    .placeholder("输入本局路线/动态羁绊成员/追问（回车即发并归还游戏焦点）")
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

                        ui.flow().w_fill().gap(4).children(|ui| {
                            for pill_q in QUICK_QUESTION_PILLS {
                                if ui.button(pill_q).outline().small().clicked() {
                                    clicked_ctrl = true;
                                    chosen_question = Some(pill_q.to_string());
                                }
                            }
                        });
                    });
                }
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
        if trigger_quick_refresh {
            self.trigger_key_ai_quick();
        }
        if let Some(q) = chosen_question {
            self.submit_question_and_restore_lock(q);
        }
        if !self.overlay_visible {
            ui.hide_window();
        }

        let desired_h = (card_resp.rect().h + 8.0).ceil().clamp(62.0, monitor_max_h);
        let (_, cur_h) = ui.window_size();
        if (cur_h - desired_h).abs() > 2.5 {
            ui.set_window_size(OVERLAY_WIDTH, desired_h);
        }
    }

}
