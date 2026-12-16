use crate::combat_sim::{CombatSimulator, SurvivalUrgencyTier};
use crate::kb::KnowledgeBase;
use crate::matchmaking::MatchmakingTracker;
use crate::state::BoardState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotTriggerKind {
    AugmentSelection,        // 2-1 / 3-2 / 4-2 海克斯强化三选一决策点
    HighRollKeyCard,         // 商店提前白嫖高费核心 Key 牌
    DryRollBailout,          // 花费重金仍未 D 到核心牌（非酋霉运止损变阵点）
    LowHpSurvivalLine,       // 血量跌破动态容错生死线或单轮惨败血入
    OpponentThreeStarDenial, // 对手高危囤牌冲三星四费/五费/七费，需紧急卡他牌
    PvELootCompDirection,    // 野怪法球爆出越级核心奖励棋子或转职纹章，触发定阵罗盘重排
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PivotAlert {
    pub kind: PivotTriggerKind,
    pub title: String,
    pub detail: String,
    pub stage_tag: String,
}

/// 后台 0-Token 静默观察哨：平时不打扰玩家执行多回合剧本，仅在嗅探到颠覆性战术转折点时亮灯提醒（或按配置触发重排）
#[derive(Debug, Clone, Default)]
pub struct TacticalSentinel {
    pub peak_gold_since_last_plan: i32,
    pub hp_at_last_plan: i32,
    pub active_alert: Option<PivotAlert>,
    fired_keys: BTreeSet<String>,
}

impl TacticalSentinel {
    pub fn reset_on_new_match(&mut self) {
        self.peak_gold_since_last_plan = 0;
        self.hp_at_last_plan = 100;
        self.active_alert = None;
        self.fired_keys.clear();
    }

    /// 当玩家刚刚主动问完 AI 生成了新剧本后，重置当前剧本基准线并清除旧提醒
    pub fn mark_plan_refreshed(&mut self, board: &BoardState) {
        self.peak_gold_since_last_plan = board.gold;
        self.hp_at_last_plan = board.hp;
        self.active_alert = None;
    }

    /// 判断当前是否处于“花大钱搜牌却没搜出二星主C”的非酋霉运状态
    pub fn is_dry_roll_state(&self, board: &BoardState) -> Option<i32> {
        let gold_spent = self.peak_gold_since_last_plan - board.gold;
        let carry_still_weak = board.ally_units.is_empty()
            || board
                .ally_units
                .iter()
                .any(|u| (u.is_designated_carry || !u.items.is_empty()) && u.star < 2);
        if board.level >= 6 && gold_spent >= 24 && board.gold <= 26 && carry_still_weak {
            Some(gold_spent)
        } else {
            None
        }
    }

    /// 每次静默抓帧或状态更新时运行（纯本地毫秒级判定，0 Token）
    pub fn evaluate_triggers(
        &mut self,
        kb: &KnowledgeBase,
        board: &BoardState,
        tracker: &MatchmakingTracker,
        detected_augments: &[String],
    ) -> Option<PivotAlert> {
        if board.gold > self.peak_gold_since_last_plan {
            self.peak_gold_since_last_plan = board.gold;
        }
        if self.hp_at_last_plan == 0 {
            self.hp_at_last_plan = board.hp;
        }

        // 1. 对手偷追三星 4费(>=6张) / 5费/7费(>=5张) 高危卡牌预警（最高紧急度）
        let pred = tracker.predict_next_opponents();
        if let Some(denial) = pred.denial_hold_alerts.first() {
            let key = format!("denial:{denial}");
            if self.fired_keys.insert(key) {
                let is_four_cost = pred
                    .denial_targets
                    .first()
                    .is_some_and(|dt| dt.cost == 4);
                let alert = PivotAlert {
                    kind: PivotTriggerKind::OpponentThreeStarDenial,
                    title: if is_four_cost {
                        "🚨 高危卡牌警报 · 对手正冲三星四费".into()
                    } else {
                        "🚨 高危卡牌警报 · 对手正冲三星传说卡".into()
                    },
                    detail: denial.clone(),
                    stage_tag: board.stage.clone(),
                };
                self.active_alert = Some(alert.clone());
                return Some(alert);
            }
        }

        // 2. 海克斯强化符文决策期（画面检出强化卡 或 刚进入 2-1 / 3-2 / 4-2）
        let is_aug_stage = matches!(board.stage.as_str(), "2-1" | "3-2" | "4-2");
        if !detected_augments.is_empty() || is_aug_stage {
            let key = format!("aug:{}", board.stage);
            if self.fired_keys.insert(key) {
                let aug_desc = if detected_augments.is_empty() {
                    format!("进入阶段 {} 海克斯强化节点", board.stage)
                } else {
                    format!("检出符文【{}】", detected_augments.join(" / "))
                };
                let alert = PivotAlert {
                    kind: PivotTriggerKind::AugmentSelection,
                    title: "战术转折点 · 海克斯强化期".into(),
                    detail: format!("{aug_desc}：海克斯将决定后续路线，选定后按 Alt+1 重排多回合剧本"),
                    stage_tag: board.stage.clone(),
                };
                self.active_alert = Some(alert.clone());
                return Some(alert);
            }
        }

        // 3. 运气不好 D 不到 Key 牌 —— 霉运止损变阵警报
        if let Some(spent) = self.is_dry_roll_state(board) {
            let key = format!("dryroll:{}", board.stage);
            if self.fired_keys.insert(key) {
                let alert = PivotAlert {
                    kind: PivotTriggerKind::DryRollBailout,
                    title: "搜牌止损警报 · D不到核心牌切勿上头搜干".into(),
                    detail: format!(
                        "本轮已花 {spent}G(仅余 {}G) 但核心主C仍未二星！严禁继续赌气搜光速八，按 Alt+1 获取装备兼容平替止损方案",
                        board.gold
                    ),
                    stage_tag: board.stage.clone(),
                };
                self.active_alert = Some(alert.clone());
                return Some(alert);
            }
        }

        // 4. 天胡高费 Key 牌提前降临
        for sname in &board.shop_cards {
            if let Some(ch) = kb.get_champion(sname)
                && ((board.level <= 6 && ch.cost >= 4)
                    || (board.level == 7 && ch.cost >= 5)
                    || ch.cost > 5
                    || kb.season_rules.seven_cost_unlocks.contains_key(&ch.name))
            {
                let key = format!("highroll:{}:{}", board.level, ch.name);
                if self.fired_keys.insert(key) {
                    let alert = PivotAlert {
                        kind: PivotTriggerKind::HighRollKeyCard,
                        title: format!("天胡 Key 牌降临 · Lv.{} 刷出 {}费【{}】", board.level, ch.cost, ch.name),
                        detail: format!(
                            "提前白嫖核心大 C【{}】({}/{}羁绊)，原定过渡路线可大幅提上限，按 Alt+1 查看变阵剧本",
                            ch.name,
                            ch.traits.first().cloned().unwrap_or_default(),
                            ch.traits.get(1).cloned().unwrap_or_default()
                        ),
                        stage_tag: board.stage.clone(),
                    };
                    self.active_alert = Some(alert.clone());
                    return Some(alert);
                }
            }
        }

        // 5. 动态容错与惨败血入紧急警报（结合阶段基础扣血 + 敌方剩余存活棋子数推算的真实容错波数）
        let survival = CombatSimulator::evaluate_survival_tolerance(kb, board, None);
        let hp_drop = self.hp_at_last_plan - board.hp;
        let heavy_single_hit = survival
            .last_measured_loss
            .is_some_and(|(loss_hp, surv)| loss_hp >= 13 || surv >= 7);
        if survival.tier.is_emergency_or_worse() || heavy_single_hit || hp_drop >= 18 {
            let tier_tag = match survival.tier {
                SurvivalUrgencyTier::LastStandAllIn => "allin",
                SurvivalUrgencyTier::Emergency => "emerg",
                _ => "bleed",
            };
            let key = format!("survival:{tier_tag}:{}:{}", board.stage.chars().next().unwrap_or('4'), board.hp / 10);
            if self.fired_keys.insert(key) {
                let title = if survival.tier == SurvivalUrgencyTier::LastStandAllIn {
                    format!(
                        "🔥 绝境生死模式 · 仅{}HP (满入-{}HP即直接出局！)",
                        board.hp, survival.max_wipeout_dmg
                    )
                } else if survival.tier == SurvivalUrgencyTier::Emergency {
                    format!(
                        "🚨 紧急锁血模式 · 仅余~{:.1}波容错 (现{}HP)",
                        survival.expected_tolerance_lives, board.hp
                    )
                } else {
                    format!(
                        "🟡 惨败失血警报 · 现{}HP (容错缩至~{:.1}波)",
                        board.hp, survival.expected_tolerance_lives
                    )
                };
                let detail = survival.emergency_directive.unwrap_or_else(|| {
                    format!(
                        "{} · 原定慢存 50G 计划风险极高，请立即破息提质量换怪减伤！",
                        survival.formula_breakdown
                    )
                });
                let alert = PivotAlert {
                    kind: PivotTriggerKind::LowHpSurvivalLine,
                    title,
                    detail,
                    stage_tag: board.stage.clone(),
                };
                self.active_alert = Some(alert.clone());
                return Some(alert);
            }
        }

        // 6. 野怪爆出转职纹章或前期越级 3/4 费奖励棋子 —— 实时定阵信号提醒
        for it in board.all_available_items() {
            if let Some(em_tr) = kb.emblem_trait_of_item(&it) {
                let key = format!("pve_emblem:{it}");
                if self.fired_keys.insert(key) {
                    let alert = PivotAlert {
                        kind: PivotTriggerKind::PvELootCompDirection,
                        title: format!("🎁 爆出转职纹章【{it}】· 定阵罗盘已置顶【{em_tr}】"),
                        detail: format!(
                            "检出专属纹章【{it}】，实时定阵罗盘已自动锚定【{em_tr}】高阶主线，查看 HUD 了解直合神装与留牌清单"
                        ),
                        stage_tag: board.stage.clone(),
                    };
                    self.active_alert = Some(alert.clone());
                    return Some(alert);
                }
            }
        }
        if board.stage.as_str() <= "2-7" {
            for orb_u in &board.orb_reward_units {
                if let Some(ch) = kb.get_champion(orb_u)
                    && ch.cost >= 3
                {
                    let key = format!("pve_orb_unit:{}", ch.name);
                    if self.fired_keys.insert(key) {
                        let alert = PivotAlert {
                            kind: PivotTriggerKind::PvELootCompDirection,
                            title: format!("🎁 野怪越级爆卡 · {}费【{}】", ch.cost, ch.name),
                            detail: format!(
                                "野怪掉落 {}费核心【{}】({})，实时定阵罗盘已结合手头散件刷新本局主推路线",
                                ch.cost,
                                ch.name,
                                ch.traits.join("/")
                            ),
                            stage_tag: board.stage.clone(),
                        };
                        self.active_alert = Some(alert.clone());
                        return Some(alert);
                    }
                }
            }
        }

        None
    }
}
