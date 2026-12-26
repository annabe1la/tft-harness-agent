use crate::combat_sim::{CombatSimulator, SurvivalToleranceReport, SurvivalUrgencyTier};
use crate::kb::{BenchXpConstraint, KnowledgeBase, OpggMetaDeck};
use crate::state::{BoardState, ScoutLedger};
use crate::unit_compare::UnitCompareEngine;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChaseStatus {
    Green,  // 资金覆盖 P80 稳妥梭哈线且未死卡
    Yellow, // 数学可追，建议慢 D / 垫牌压缩 / 先拉人口
    Red,    // 死卡一票否决 / 7费未解锁 / 资金严重不足严禁卖阵
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreeStarReport {
    pub target_name: String,
    pub cost: u8,
    pub pool_size: i32,
    pub status: ChaseStatus,
    pub is_mathematically_possible: bool,
    pub is_unlocked: bool,
    pub blocker_reason: Option<String>,
    pub unlock_condition: Option<String>,
    pub copies_needed_total: i32,
    pub copies_needed_from_shop: i32,
    pub pool_remaining_target: i32,
    pub pool_remaining_tier_total: i32,
    pub tier_shop_odd: f64,
    pub unit_purchase_gold: i32,
    pub expected_rerolls: f64,
    pub expected_reroll_gold: f64,
    pub p50_total_gold: i32,
    pub p80_total_gold: i32,
    pub compression_saving_4_cards: f64,
    pub total_available_gold: i32,
    pub level_vs_roll_advice: String,
    pub alternative_targets: Vec<String>,
    pub tactical_actions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContestedAction {
    PreemptRollNow,    // 有同行竞争核心卡：打破 50G 利息提前下探至 20~30G 抢搜锁卡
    PivotAway,         // 同行已遥遥领先抽浅卡池：停止硬撞，保留通用装备动态跳车
    LowCostPeakWindow, // 1/2/3费低费核心正处概率峰值等级：禁升人口，提前启动追三
    SafePace,          // 卡池充裕无紧迫同行：正常卡利息慢 D 或存钱上人口
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContestedPoolAlert {
    pub unit_name: String,
    pub cost: u8,
    pub self_copies: i32,
    pub enemy_copies: i32,
    pub pool_size: i32,
    pub pool_remaining: i32,
    pub optimal_level: u8,
    pub late_roll_extra_cost_gold: f64,
    pub action: ContestedAction,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PveInterestDecision {
    pub stage: String,
    pub current_gold: i32,
    pub next_interest_tier: i32,
    pub gold_gap: i32,
    pub headline: String,
    pub sell_units: Vec<String>,
    pub locked_keep_units: Vec<String>,
    pub detail_advice: String,
}

/// 连胜 / 连败推演情景选择（支持实况延续与保连胜/控连败/一胜一负断连对比）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StreakScenario {
    #[default]
    CurrentMomentum,     // 0: 按当前真实连胜/连败态势延续推演
    PreserveWinStreak,   // 1: 🔥 全程保连胜剧本（每场PVP获胜先领+1G胜场金再结整十利息）
    PreserveLossStreak,  // 2: ❄️ 精致控连败剧本（每场PVP控败吃满连败阶梯与连败海克斯）
    PingPongAlternating, // 3: ⚖️ 一胜一负断连剧本（展示断连经济惩罚对比）
}

impl StreakScenario {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CurrentMomentum => "📡 按当前实况延续",
            Self::PreserveWinStreak => "🔥 保连胜剧本",
            Self::PreserveLossStreak => "❄️ 控连败剧本",
            Self::PingPongAlternating => "⚖️ 一胜一负(断连对比)",
        }
    }
}

/// 当前对局汇总生效的全部动态经济与经验修正因子（零硬编码聚合自海克斯、奇遇、金鳞龙神器、打钱/产经验弈子与羁绊）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActiveEconomyFactors {
    pub max_interest: i32,
    pub interest_cap_gold: i32,
    pub disable_interest: bool,
    pub recommended_gold_floor: i32,
    pub per_round_aug_gold: i32,
    pub per_loss_aug_gold: i32,
    pub per_stage_start_gold: i32,
    pub free_rerolls_per_round: i32,
    pub over_50_reroll_cap_gold: Option<i32>,
    pub capital_gains_pct_3_3: Option<i32>,
    pub birthday_present_rebate: bool,
    pub expected_extra_gold_per_round: f32,
    pub max_extra_gold_per_round: i32,
    pub expected_extra_xp_per_round: f32,
    pub win_only_xp: i32,
    pub active_tags: Vec<String>,
}

/// 逐回合双资产（人口等级 + 持有经济）推演行
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StageEconProjectionRow {
    pub stage: String,
    pub is_pve: bool,
    pub passes_carousel: bool,
    pub streak_at_turn: i32,
    pub natural_level: u8,
    pub natural_cur_xp: i32,
    pub natural_req_xp: i32,
    pub natural_gold: i32,
    pub natural_gold_band: (i32, i32),
    /// 核心表达 1（纯蓄息自然态）：`Lv.人口 + 持有经济G`
    pub natural_badge: String,
    pub level_up_target: u8,
    pub gold_after_level_up: i32,
    /// 核心表达 2（该回合直接拉关键目标人口后）：`Lv.目标人口 + 剩余可搜牌经济G`
    pub level_up_badge: String,
    pub can_stabilize_roll: bool,
    /// 从本回合迈向下一回合的完整收入拆解（基础工资+胜场金+整十利息+连胜/败赏金+海克斯/打钱/野怪期望）
    pub next_income_breakdown: String,
}

/// 本回合经验键 (F) 唯一精确执行动作类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CurrentTurnXpActionKind {
    #[default]
    HoldForInterestOrReroll, // 🛑 禁按 F：爬 50G 复利坡 / 卡低费黄金刷新率
    HoldForAutoLevel,        // 🛑 禁按 F：下回合初自然涨 XP 免费自动升级，省 4G
    PreLevelPump,            // 🔵 无损利息垫 F：用不掉本轮及下轮利息档的余钱提前按 F
    LevelUpNow,              // 🟢 立即按 F 拉升人口：当场升级启动锁血 / 凑羁绊天梯 / 解锁 7 费
    EmergencySurvivalRoll,   // 🚨/🔥 紧急生存模式：解除利息锁破息大搜或 0G ALL-IN 生死战
}

/// 本回合 F 键即时精确指令（0 心算照做）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CurrentTurnXpDirective {
    pub kind: CurrentTurnXpActionKind,
    pub headline: String,
    pub press_f_count: i32,
    pub spend_gold: i32,
    pub after_action_badge: String,
    pub reason_detail: String,
}

/// 后续三级上人口里程碑规划卡（明确哪回合升几级、按几下 F 花几 G、升完剩几 G 及备选回合对比）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LevelUpMilestone {
    pub step_tag: String,
    pub target_level: u8,
    pub recommended_stage: String,
    pub xp_deficit_at_stage: i32,
    pub press_f_count: i32,
    pub spend_gold: i32,
    pub after_level_gold: i32,
    pub after_level_badge: String,
    pub window_comparison_note: String,
    pub post_level_tactic: String,
}

/// 《羁绊天梯》逐阶兑奖 & 7 费【史密奇】Lv.9 多羁绊解锁专项联动规划
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraitLadderOrUnlockPlan {
    pub mode_title: String,
    pub current_non_unique_count: usize,
    pub current_non_unique_list: Vec<String>,
    pub target_level: u8,
    pub target_trait_count: usize,
    pub recommended_trigger_stage: String,
    /// 升级途中需在商店顺手买下放备战席的 1~3 费拼图工具卡（解决 Lv.9 一费仅 5% 刷不到的痛点）
    pub pre_hold_low_cost_units: Vec<String>,
    pub pre_hold_detail_badges: Vec<String>,
    pub flash_roster_summary: String,
    pub execution_steps: Vec<String>,
}

/// 全自动上人口全景规划总报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AutoLevelPlanReport {
    pub pace_archetype_label: String,
    pub auto_sensing_summary: String,
    /// 核心发力搜牌等级（如 1费赌狗5级 / 2费赌狗6级 / 3费核7级 / 4费主C 8级 / 九五 9级）
    pub roll_start_level: u8,
    /// 一句话直答「几级开搜 & 哪阶段升上去剩多少钱开搜」
    pub roll_start_headline: String,
    pub current_turn: CurrentTurnXpDirective,
    pub milestones: Vec<LevelUpMilestone>,
    pub special_trait_unlock_plan: Option<TraitLadderOrUnlockPlan>,
    pub hud_level_plan_line: String,
}

/// 实时全源经济与人口耦合时间轴总报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RealtimeEconTimelineReport {
    pub current_snapshot_badge: String,
    pub streak_badge: String,
    /// 基于当前场面真实战力的预期 PVP 胜率 (0~100) 与胜负经济走势摘要
    pub board_win_prob_pct: f32,
    pub board_outcome_forecast: String,
    pub streak_tactical_alert: Option<String>,
    pub hud_compact_chain: String,
    pub ping_pong_loss_by_4_2: i32,
    pub factors: ActiveEconomyFactors,
    pub rows: Vec<StageEconProjectionRow>,
    pub auto_level_plan: AutoLevelPlanReport,
    pub survival: SurvivalToleranceReport,
}

/// 整十利息阶梯 & 未来多回合经济曲线递推报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EconomicCurveReport {
    pub current_gold: i32,
    /// 当前整十利息档 (+0 ~ +5G/回合)
    pub current_interest: i32,
    /// 不跌破当前整十利息档的可自由动用余钱（>=50G 时为 G-50，<50G 时为 G%10）
    pub free_modulo_gold: i32,
    /// 距离迈上下一档整十利息还差多少金币（>=50G 时为 0）
    pub gap_to_next_tier: i32,
    /// 不主动搜牌/买经验时，未来 1 / 2 / 3 回合的预计存款轨迹
    pub projected_gold_1_3: [i32; 3],
    /// 当前立刻拉升下一级所需真实金币，以及拉完后手头剩余金币
    pub level_up_cost_now: i32,
    pub gold_left_if_level_now: i32,
    /// 当前阶段利息与买牌/按 F 纪律摘要
    pub discipline_headline: String,
    pub shop_buy_interest_note: String,
}

/// 关键阶段 Key 牌 2★/3★ 锁血数学期望 & 装备合成实战物理协同报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StabilizationCheckpoint {
    /// 推荐启动锁血的目标阶段窗口（如 "4-2 (拉 Lv.8 启动锁血)" 或 "3-2 (Lv.6 搜二星锁血后慢D三星)"）
    pub launch_window: String,
    pub target_level: u8,
    /// 锁血核心 Key 牌清单（如 ["亚索 → 2★", "艾克 → 2★"]）
    pub key_targets: Vec<String>,
    /// 目标等级下每按 1 次 D (2G刷5格) 至少刷出 1 张主 C 的真实命中率 (%)
    pub primary_carry_roll_hit_pct: f32,
    /// 把锁血核心搜到目标星级所需的数学期望金币 (刷新费+买牌本金) 与 P80 稳妥预算
    pub expected_stabilize_gold: i32,
    pub p80_stabilize_gold: i32,
    /// 按当前经济曲线到达启动回合、扣除拉级费后预计可用的净搜牌预算
    pub projected_roll_budget: i32,
    /// 经济曲线 vs 锁血期望裁决结论
    pub budget_verdict: String,
    /// 配合核心装备合成打出的实战物理化学反应（量化前排抗伤 EHP/TTC 与后排破甲爆发 DPS）
    pub item_synergy_effect: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveXpDynamics {
    pub max_level: u8,
    pub passive_xp_per_round: i32,
    pub buy_gold_cost: i32,
    pub buy_xp_gain: i32,
    pub stage_start_bonus_xp: i32,
    pub bench_constraint: BenchXpConstraint,
    pub active_sources: Vec<String>,
}

impl EffectiveXpDynamics {
    /// 将距离下一级所需的剩余 XP 换算为当前真实购买经验汇率下的金币花费
    pub fn gold_to_buy_xp(&self, xp_needed: i32) -> i32 {
        if xp_needed <= 0 {
            return 0;
        }
        let gain = self.buy_xp_gain.max(1);
        let clicks = (xp_needed + gain - 1) / gain;
        clicks * self.buy_gold_cost.max(1)
    }

    /// 等待 rounds_wait 个回合（跨越 stage_crossings 个大阶段）自然增长后，升下一级还需补多少金币
    pub fn net_gold_after_rounds(&self, xp_needed: i32, rounds_wait: i32, stage_crossings: i32) -> i32 {
        let free_xp = rounds_wait.max(0) * self.passive_xp_per_round
            + stage_crossings.max(0) * self.stage_start_bonus_xp;
        self.gold_to_buy_xp((xp_needed - free_xp).max(0))
    }

    /// 动态禁按 F 线：剩余升级经验 <= 下回合自然增长量时，下回合开局即可免费自动升级，非生死局严禁买经验
    pub fn forbid_buy_xp_now(&self, xp_gap: i32) -> bool {
        xp_gap > 0 && xp_gap <= self.passive_xp_per_round
    }

    /// 无损利息预升级判定：当前整十尾数余钱够按 1 次 F，且按完后缺口刚好 <= 下回合自然增长量（不掉利息提前白嫖下一轮高等级商店）
    pub fn can_pre_level_without_interest_loss(&self, gold: i32, xp_gap: i32) -> bool {
        let cost = self.buy_gold_cost.max(1);
        let after_one_click = xp_gap - self.buy_xp_gain.max(1);
        gold >= 10
            && (gold % 10) >= cost
            && xp_gap > self.passive_xp_per_round
            && after_one_click >= 0
            && after_one_click <= self.passive_xp_per_round
    }

    pub fn is_accelerated(&self) -> bool {
        self.passive_xp_per_round > 2 || self.buy_xp_gain > self.buy_gold_cost || self.stage_start_bonus_xp > 0
    }
}

pub struct EconomyEngine;

impl EconomyEngine {
    /// 合成当前赛季 xp_rules + 局内奇遇（如风女奇遇）+ 自动语义提取的海克斯修饰符（如《升级咯！》《上进心》《清晰头脑》）
    pub fn resolve_xp_dynamics(kb: &KnowledgeBase, board: &BoardState) -> EffectiveXpDynamics {
        let rules = &kb.season_rules.xp_rules;
        let mut passive = rules.base_passive_xp_per_round.max(1);
        let mut buy_gold = rules.base_buy_gold.max(1);
        let mut buy_xp = rules.base_buy_xp.max(1);
        let mut stage_bonus = 0;
        let mut bench_constraint = BenchXpConstraint::None;
        let mut sources = Vec::new();

        for enc in &rules.season_encounters {
            let hit = board.active_xp_encounters.iter().any(|active| {
                let a = active.trim();
                !a.is_empty()
                    && (a.eq_ignore_ascii_case(&enc.id)
                        || enc.name.contains(a)
                        || a.contains(&enc.name))
            });
            if hit && enc.extra_passive_xp_per_round > 0 {
                passive += enc.extra_passive_xp_per_round;
                sources.push(format!("{}(+{}XP/回合)", enc.name, enc.extra_passive_xp_per_round));
            }
        }

        for m in kb.match_augment_xp_modifiers(&board.active_augments) {
            let mut tags = Vec::new();
            if m.extra_buy_xp > 0 {
                buy_xp += m.extra_buy_xp;
                tags.push(format!("买经验+{}XP", m.extra_buy_xp));
            }
            if m.buy_gold_discount > 0 {
                buy_gold = (buy_gold - m.buy_gold_discount).max(1);
                tags.push(format!("买经验-{}G", m.buy_gold_discount));
            }
            let p_gain = m.passive_xp_win.min(m.passive_xp_loss).max(0);
            if p_gain > 0 {
                passive += p_gain;
                if m.passive_xp_loss > m.passive_xp_win {
                    tags.push(format!("回合+{}/{}XP", m.passive_xp_win, m.passive_xp_loss));
                } else {
                    tags.push(format!("回合+{p_gain}XP"));
                }
            }
            if m.stage_start_bonus_xp > 0 {
                stage_bonus += m.stage_start_bonus_xp;
                tags.push(format!("阶段初+{}XP", m.stage_start_bonus_xp));
            }
            if m.bench_constraint != BenchXpConstraint::None {
                bench_constraint = m.bench_constraint;
            }
            if !tags.is_empty() {
                sources.push(format!("{}({})", m.augment_name, tags.join("/")));
            }
        }

        // 若未显式匹配到买经验海克斯，但屏幕帧间差分已自动实测出特殊买经验汇率（如 -4G/+6XP 或 -3G/+4XP），全自动采用！
        if buy_gold == rules.base_buy_gold
            && buy_xp == rules.base_buy_xp
            && let Some((inf_g, inf_x)) = board.inferred_buy_xp_rate
            && (inf_g != buy_gold || inf_x != buy_xp)
        {
            buy_gold = inf_g.max(1);
            buy_xp = inf_x.max(1);
            sources.push(format!("屏幕实测汇率({buy_gold}G={buy_xp}XP)"));
        }

        EffectiveXpDynamics {
            max_level: kb.max_level(),
            passive_xp_per_round: passive,
            buy_gold_cost: buy_gold,
            buy_xp_gain: buy_xp,
            stage_start_bonus_xp: stage_bonus,
            bench_constraint,
            active_sources: sources,
        }
    }

    /// 零硬编码：从当前赛季 shop_odds 动态推导各费级核心卡的最优搜牌等级
    pub fn optimal_roll_level(kb: &KnowledgeBase, cost: u8) -> u8 {
        let max_lvl = kb.max_level();
        if cost <= 3 {
            // 低费追三需在能蓄满利息的可运营等级（1费从Lv.4起，2/3费从Lv.5起）取刷新概率峰值等级
            let start_lvl = if cost == 1 { 4 } else { 5 };
            let mut best_lvl = start_lvl;
            let mut best_odd = -1.0f64;
            for lvl in start_lvl..=max_lvl {
                let odd = kb.get_shop_odd(lvl, cost);
                if odd > best_odd + 1e-6 {
                    best_odd = odd;
                    best_lvl = lvl;
                }
            }
            best_lvl
        } else {
            // 4费及以上：取首次达到主力实战成型出率阈值（4费>=20%，5费>=10%）的等级，否则取最大出率等级
            let target_threshold = if cost == 4 { 0.20 } else if cost == 5 { 0.10 } else { 0.05 };
            let mut peak_lvl = max_lvl;
            let mut peak_odd = -1.0f64;
            for lvl in 5..=max_lvl {
                let odd = kb.get_shop_odd(lvl, cost);
                if odd >= target_threshold {
                    return lvl;
                }
                if odd > peak_odd + 1e-6 {
                    peak_odd = odd;
                    peak_lvl = lvl;
                }
            }
            peak_lvl
        }
    }

    /// 零和共享卡池：全费级（1~7费）同行抢牌期望亏损 ΔE[RollCost] 与低费峰值提前启动判定
    pub fn evaluate_dynamic_pool_pressure(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
    ) -> Option<ContestedPoolAlert> {
        let owned = board.owned_unit_copies();

        // 根据我方实际已购买的棋子动态选出当前最核心的未满星追牌目标
        let mut best_focus: Option<(i32, String, u8, i32, i32)> = None; // (priority, name, cost, self_cnt, goal_cnt)

        // 1. 优先检查场上指定主 C 与参战棋子
        for u in &board.ally_units {
            let Some(ch) = kb.get_champion(&u.name) else {
                continue;
            };
            let s_cnt = owned.get(&u.name).copied().unwrap_or(u.copies_equivalent());
            if s_cnt >= 9 {
                continue;
            }
            let goal = if ch.cost <= 3 && (s_cnt >= 4 || u.is_designated_carry) {
                9 // 低费主 C 或已胡 4 张以上：追三星
            } else if ch.cost >= 4 && s_cnt < 3 {
                3 // 高费主力尚未二星：抢二星锁血
            } else if ch.cost >= 4 && s_cnt >= 5 {
                9 // 高费已持 5 张以上：冲三星
            } else {
                continue;
            };
            let enemy_cnt = ledger.get_count(&u.name);
            let mut prio = s_cnt * 10 + (enemy_cnt * 8);
            if u.is_designated_carry || !u.items.is_empty() {
                prio += 40;
            }
            if best_focus.as_ref().is_none_or(|b| prio > b.0) {
                best_focus = Some((prio, u.name.clone(), ch.cost, s_cnt, goal));
            }
        }

        // 2. 检查备战席/已购持牌中已自然胡多张（>=4张）的低费或高费潜质牌
        for (name, &s_cnt) in &owned {
            if s_cnt < 4 || s_cnt >= 9 {
                continue;
            }
            let Some(ch) = kb.get_champion(name) else {
                continue;
            };
            let prio = s_cnt * 11 + ledger.get_count(name) * 8;
            if best_focus.as_ref().is_none_or(|b| prio > b.0) {
                best_focus = Some((prio, name.clone(), ch.cost, s_cnt, 9));
            }
        }

        let (_, unit_name, cost, self_copies, goal_copies) = best_focus?;
        let pool_size = kb.get_pool_size(cost);
        let enemy_copies = ledger.get_count(&unit_name);
        let pool_rem = (pool_size - self_copies - enemy_copies).max(0);
        let need = (goal_copies - self_copies - board.duplicators).max(0);
        let opt_lvl = Self::optimal_roll_level(kb, cost);
        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        let real_lvl_up_gold = xp_dyn.gold_to_buy_xp(board.xp_to_next_level_gold);

        if need == 0 {
            return None;
        }

        let eval_lvl = board.level.max(opt_lvl.saturating_sub(1));
        let tier_odd = kb.get_shop_odd(eval_lvl, cost).max(0.03);
        let unique_cnt = kb.get_active_unique_default(cost) as i32;
        let tier_rem = (unique_cnt * pool_size - self_copies - enemy_copies).max(pool_rem + 1);
        let shop_slots = kb.season_rules.shop_slots;
        let reroll_cost = kb.season_rules.reroll_cost as f64;

        let rolls_now = Self::calc_expected_rolls(tier_odd, shop_slots, pool_rem.max(1), tier_rem, need);
        // 模拟同行若先抢走 3 张（低费/中费）或 2 张（高费）后的刷新代价激增
        let peer_steal = if cost <= 3 { 4 } else { 2 }.min((pool_rem - 1).max(0));
        let rolls_later = Self::calc_expected_rolls(
            tier_odd,
            shop_slots,
            (pool_rem - peer_steal).max(1),
            (tier_rem - peer_steal).max(1),
            need,
        );
        let delta_gold = ((rolls_later - rolls_now) * reroll_cost).max(0.0);

        // 判定 1：同行已经抽浅/卡死卡池且大幅领先我方 -> 建议装备兼容动态跳车，拒绝硬撞双输
        if enemy_copies > 0 && (pool_rem < need || (enemy_copies >= self_copies + 3 && pool_rem <= need + 2)) {
            return Some(ContestedPoolAlert {
                unit_name: unit_name.clone(),
                cost,
                self_copies,
                enemy_copies,
                pool_size,
                pool_remaining: pool_rem,
                optimal_level: opt_lvl,
                late_roll_extra_cost_gold: delta_gold,
                action: ContestedAction::PivotAway,
                advice: format!(
                    "⚠️ 同行撞车严重：对手已拿 {enemy_copies} 张【{unit_name}】(池仅余 {pool_rem}/{pool_size}，你还差 {need} 张)！切勿赌气硬搜，建议保留通用装备平滑跳车无同行高费主C"
                ),
            });
        }

        // 判定 2：存在同行竞争且现在抢先搜牌可规避显著卡池枯竭惩罚 -> 打破 50G 利息提前下探抢卡！
        let contested_threshold = if cost <= 2 { 3 } else if cost == 3 { 2 } else { 1 };
        if enemy_copies >= contested_threshold
            && board.gold >= 20
            && (delta_gold >= 5.0 || pool_rem <= need + 4)
        {
            let floor_gold = if board.hp <= 40 || need <= 2 { 10 } else { 20 };
            let advice = if board.level + 1 == opt_lvl && cost >= 3 && board.gold >= real_lvl_up_gold + 24 {
                format!(
                    "⚡ 同行抢池预警：对手也在拿【{unit_name}】(已占 {enemy_copies} 张，池余 {pool_rem}/{pool_size})！建议提前拉 Lv.{opt_lvl} 并下探至 {floor_gold}~30G 抢先抽卡池(晚搜预计多花 {delta_gold:.0}G)"
                )
            } else {
                format!(
                    "⚡ 同行抢池预警：对手已拿 {enemy_copies} 张【{unit_name}】(池余 {pool_rem}/{pool_size})！别死卡 50G 利息，立即提前下探至 {floor_gold}~30G 抢搜锁卡(晚搜预计多亏 {delta_gold:.0}G)"
                )
            };
            return Some(ContestedPoolAlert {
                unit_name,
                cost,
                self_copies,
                enemy_copies,
                pool_size,
                pool_remaining: pool_rem,
                optimal_level: opt_lvl,
                late_roll_extra_cost_gold: delta_gold,
                action: ContestedAction::PreemptRollNow,
                advice,
            });
        }

        // 判定 3：1/2/3 费低费阵容正处最佳刷新概率峰值窗口 -> 禁升人口，提前启动追三！（若遇高被动经验局额外发挤出窗口预警）
        if cost <= 3 && (board.level == opt_lvl || (cost == 1 && board.level == opt_lvl + 1)) {
            let cur_odd_pct = kb.get_shop_odd(board.level, cost) * 100.0;
            let next_odd_pct = kb.get_shop_odd((board.level + 1).min(xp_dyn.max_level), cost) * 100.0;
            let squeeze_warn = if xp_dyn.passive_xp_per_round > 2 {
                format!(
                    " ⚠️注意本局每回合自动+{}XP会加速把你挤出Lv.{}峰值窗，务必趁早大搜提速！",
                    xp_dyn.passive_xp_per_round, board.level
                )
            } else {
                String::new()
            };
            let pace_tip = if cost == 1 && board.level == opt_lvl {
                format!(
                    "🔥 1费峰值提前启动：当前 Lv.{} 刷 1 费高达 {cur_odd_pct:.0}%(升级即跌)，严禁买经验！提前下探大搜冲三星【{unit_name}】(还差 {need} 张){squeeze_warn}",
                    board.level
                )
            } else if board.hp <= 45 || need <= 2 {
                format!(
                    "🔥 低费启动锁血：当前 Lv.{} 正处 {cost} 费峰值概率({cur_odd_pct:.0}%，升级反降至{next_odd_pct:.0}%)，立即下探至 20G 搜出三星【{unit_name}】{squeeze_warn}",
                    board.level
                )
            } else {
                format!(
                    "🔥 低费峰值窗口：当前 Lv.{} 为 {cost} 费最高概率({cur_odd_pct:.0}%，升级反降)，暂停拉人口，卡 30~50G 利息在此等级搜三星【{unit_name}】(已{self_copies}/9){squeeze_warn}",
                    board.level
                )
            };
            return Some(ContestedPoolAlert {
                unit_name,
                cost,
                self_copies,
                enemy_copies,
                pool_size,
                pool_remaining: pool_rem,
                optimal_level: opt_lvl,
                late_roll_extra_cost_gold: delta_gold,
                action: ContestedAction::LowCostPeakWindow,
                advice: pace_tip,
            });
        }

        Some(ContestedPoolAlert {
            unit_name,
            cost,
            self_copies,
            enemy_copies,
            pool_size,
            pool_remaining: pool_rem,
            optimal_level: opt_lvl,
            late_roll_extra_cost_gold: delta_gold,
            action: ContestedAction::SafePace,
            advice: "当前核心卡池余量健康，无紧迫同行抢牌压力。".into(),
        })
    }

    /// 第一性原理：评估当前总搜牌预算下“先升人口再搜”与“当前等级直接搜”的数学期望交叉点
    pub fn evaluate_level_up_crossover(
        kb: &KnowledgeBase,
        level: u8,
        xp_cost_gold: i32,
        total_budget: i32,
        target_cost: u8,
    ) -> String {
        let max_lvl = kb.max_level();
        if level >= max_lvl {
            return format!("已达 Lv.{max_lvl} 最高刷新率档位，无需再投经验费。");
        }
        let p1 = kb.get_shop_odd(level, target_cost);
        let p2 = kb.get_shop_odd(level + 1, target_cost);
        if p2 <= p1 || xp_cost_gold <= 0 {
            return format!("当前 Lv.{level} 直搜即可。");
        }
        // B_crossover = (p2 / (p2 - p1)) * C_xp
        let crossover_budget = ((p2 / (p2 - p1)) * (xp_cost_gold as f64)).round() as i32;
        if p1 <= 0.0 {
            format!("当前 Lv.{level} 出率为 0%，必须先花 {xp_cost_gold}G 升人口！")
        } else if total_budget > crossover_budget {
            format!(
                "先升 Lv.{} 更优：升级费 {xp_cost_gold}G，你的预算({total_budget}G) > 期望交叉线({crossover_budget}G)，升级后出率 {:.0}%→{:.0}%！",
                level + 1,
                p1 * 100.0,
                p2 * 100.0
            )
        } else {
            format!(
                "留在 Lv.{level} 搜更优：升级需 {xp_cost_gold}G，当前预算({total_budget}G) < 期望交叉线({crossover_budget}G)，强拉人口会导致没钱买牌！"
            )
        }
    }

    /// 追三星五费 / 三星七费确定性数学与蒙特卡洛 P80 引擎
    pub fn evaluate_three_star(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
    ) -> Option<ThreeStarReport> {
        let target_name = Self::pick_target_name(kb, board, ledger)?;
        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        let max_tier_cost = kb
            .season_rules
            .pool_sizes
            .keys()
            .filter_map(|k| k.parse::<u8>().ok())
            .max()
            .unwrap_or(5);
        let has_unlock_gate = kb.season_rules.seven_cost_unlocks.contains_key(&target_name);
        let cost = kb
            .get_champion(&target_name)
            .map(|c| c.cost)
            .unwrap_or(if has_unlock_gate { max_tier_cost } else { 5 });
        let pool_size = kb.get_pool_size(cost);
        let target_goal = kb.season_rules.copies_for_three_star;
        let reroll_cost = kb.season_rules.reroll_cost;
        let shop_slots = kb.season_rules.shop_slots;

        let owned_all = board.owned_unit_copies();
        let self_copies = owned_all.get(&target_name).copied().unwrap_or(0);
        let enemy_copies = ledger.get_count(&target_name);
        let effective_sellable = if board.sellable_board_gold > 0 {
            board.sellable_board_gold
        } else {
            Self::estimate_auto_sellable_non_target_gold(kb, board, &target_name)
        };
        let total_available_gold = board.gold + effective_sellable;

        let copies_needed_total = (target_goal - self_copies).max(0);
        let copies_needed_from_shop = (copies_needed_total - board.duplicators).max(0);
        let unit_purchase_gold = copies_needed_from_shop * (cost as i32);
        let pool_remaining_target = (pool_size - self_copies - enemy_copies).max(0);

        let same_tier_champs = kb.get_champions_by_cost(cost);
        let same_tier_names: Vec<String> = same_tier_champs.iter().map(|c| c.name.clone()).collect();

        // 推荐对手 0 持有的未死卡同费备选
        let mut alternatives: Vec<String> = same_tier_names
            .iter()
            .filter(|n| **n != target_name && ledger.get_count(n) == 0)
            .cloned()
            .collect();
        if has_unlock_gate {
            alternatives.sort_by_key(|n| usize::from(!board.unlocked_7_costs.contains(n)));
        }
        alternatives.truncate(3);

        let unlock_rule = kb.season_rules.seven_cost_unlocks.get(&target_name);
        let unlock_condition = unlock_rule.map(|u| u.condition.clone());
        let is_unlocked = if has_unlock_gate {
            self_copies > 0 || board.unlocked_7_costs.contains(&target_name)
        } else {
            true
        };

        let real_xp_gold = xp_dyn.gold_to_buy_xp(board.xp_to_next_level_gold);
        let level_vs_roll = Self::evaluate_level_up_crossover(
            kb,
            board.level,
            real_xp_gold,
            total_available_gold - unit_purchase_gold,
            cost,
        );
        let tier_odd = kb.get_shop_odd(board.level, cost);

        // 1. 已达成或复制器足够直接捏出三星
        if copies_needed_from_shop == 0 {
            return Some(ThreeStarReport {
                target_name: target_name.clone(),
                cost,
                pool_size,
                status: ChaseStatus::Green,
                is_mathematically_possible: true,
                is_unlocked: true,
                blocker_reason: None,
                unlock_condition,
                copies_needed_total,
                copies_needed_from_shop: 0,
                pool_remaining_target,
                pool_remaining_tier_total: pool_remaining_target,
                tier_shop_odd: tier_odd,
                unit_purchase_gold: 0,
                expected_rerolls: 0.0,
                expected_reroll_gold: 0.0,
                p50_total_gold: 0,
                p80_total_gold: 0,
                compression_saving_4_cards: 0.0,
                total_available_gold,
                level_vs_roll_advice: level_vs_roll,
                alternative_targets: alternatives,
                tactical_actions: vec![format!(
                    "🟢 直接成牌：已有 {self_copies} 张【{target_name}】+ {} 个复制器，可直接拍出三星！",
                    board.duplicators
                )],
            });
        }

        // 2. 硬护栏一：共享卡池 9 张生死线一票否决
        let max_reachable = pool_size - enemy_copies + board.duplicators;
        if max_reachable < target_goal {
            let missing_dups = target_goal - max_reachable;
            let alt_hint = if alternatives.is_empty() {
                "建议放弃追三，转二星高费阵容稳血保吃鸡".to_string()
            } else {
                format!("建议立即改追对手 0 持有的【{}】", alternatives.join(" / "))
            };
            let blocker = format!(
                "死卡阻断：公共池共 {pool_size} 张，同行已拿 {enemy_copies} 张，你仅有 {} 个复制器（最多凑 {max_reachable} 张，差 {missing_dups} 个复制器）！",
                board.duplicators
            );
            return Some(ThreeStarReport {
                target_name: target_name.clone(),
                cost,
                pool_size,
                status: ChaseStatus::Red,
                is_mathematically_possible: false,
                is_unlocked,
                blocker_reason: Some(blocker),
                unlock_condition,
                copies_needed_total,
                copies_needed_from_shop,
                pool_remaining_target,
                pool_remaining_tier_total: 0,
                tier_shop_odd: tier_odd,
                unit_purchase_gold,
                expected_rerolls: 999.0,
                expected_reroll_gold: 1998.0,
                p50_total_gold: 9999,
                p80_total_gold: 9999,
                compression_saving_4_cards: 0.0,
                total_available_gold,
                level_vs_roll_advice: level_vs_roll,
                alternative_targets: alternatives,
                tactical_actions: vec![
                    format!("🔴 严禁卖阵硬搜【{target_name}】！数学成牌概率为 0%。"),
                    format!("除非拿到 {missing_dups} 个大妮蔻，或卡牌同行先出局回流卡池。"),
                    alt_hint,
                ],
            });
        }

        // 3. 硬护栏二：需局内任务解锁的特殊高费弈子尚未解锁阻断
        if has_unlock_gate && !is_unlocked {
            let cond = unlock_condition.clone().unwrap_or_else(|| "完成局内专属任务".into());
            let min_lvl = unlock_rule.map(|u| u.min_level).unwrap_or(8);
            let blocker = format!("{cost}费未解锁阻断：【{target_name}】尚未完成解锁任务，当前商店出率为绝对 0%！");
            return Some(ThreeStarReport {
                target_name: target_name.clone(),
                cost,
                pool_size,
                status: ChaseStatus::Red,
                is_mathematically_possible: true,
                is_unlocked: false,
                blocker_reason: Some(blocker),
                unlock_condition: Some(cond.clone()),
                copies_needed_total,
                copies_needed_from_shop,
                pool_remaining_target,
                pool_remaining_tier_total: pool_remaining_target,
                tier_shop_odd: 0.0,
                unit_purchase_gold,
                expected_rerolls: 999.0,
                expected_reroll_gold: 1998.0,
                p50_total_gold: 9999,
                p80_total_gold: 9999,
                compression_saving_4_cards: 0.0,
                total_available_gold,
                level_vs_roll_advice: level_vs_roll,
                alternative_targets: alternatives,
                tactical_actions: vec![
                    format!("🔴 切勿现在 D 牌！先做任务(Lv.{min_lvl}+): {cond}"),
                    "解锁后下次刷新必出首张；切勿顺手解锁其他无关7费卡以免稀释专属池！".to_string(),
                    format!("提前预留 {unit_purchase_gold}G 纯买牌本金 + 刷新费。"),
                ],
            });
        }

        // 4. 硬护栏三：当前等级刷新率为 0%
        if tier_odd <= 0.0 {
            let blocker = format!("等级阻断：当前 Lv.{} 刷出 {cost} 费卡概率为 0%，必须先升人口！", board.level);
            return Some(ThreeStarReport {
                target_name,
                cost,
                pool_size,
                status: ChaseStatus::Red,
                is_mathematically_possible: true,
                is_unlocked,
                blocker_reason: Some(blocker),
                unlock_condition,
                copies_needed_total,
                copies_needed_from_shop,
                pool_remaining_target,
                pool_remaining_tier_total: pool_remaining_target,
                tier_shop_odd: 0.0,
                unit_purchase_gold,
                expected_rerolls: 999.0,
                expected_reroll_gold: 1998.0,
                p50_total_gold: 9999,
                p80_total_gold: 9999,
                compression_saving_4_cards: 0.0,
                total_available_gold,
                level_vs_roll_advice: level_vs_roll,
                alternative_targets: alternatives,
                tactical_actions: vec!["🔴 当前等级概率为 0%，请立即存钱拉升至 Lv.9 / Lv.10 再搜。".into()],
            });
        }

        // 5. 计算我方有效个人高费总池分母
        let unique_count = if has_unlock_gate {
            let mut set: Vec<&str> = board.unlocked_7_costs.iter().map(|s| s.as_str()).collect();
            if !set.contains(&target_name.as_str()) {
                set.push(target_name.as_str());
            }
            set.len().max(1)
        } else {
            kb.get_active_unique_default(cost)
        };

        let gross_tier_pool = (unique_count as i32) * pool_size;
        let self_other: i32 = board
            .self_high_cost_counts
            .iter()
            .filter(|(k, _)| same_tier_names.contains(*k) && *k != &target_name)
            .map(|(_, &v)| v)
            .sum();
        let enemy_other = ledger.sum_other_taken(&same_tier_names, &target_name);
        let taken_all = self_copies + enemy_copies + self_other + enemy_other + board.bench_compressed_copies;
        let pool_remaining_tier = (gross_tier_pool - taken_all).max(pool_remaining_target);

        // 6. 分段无放回期望刷新次数与垫牌收益
        let exp_rolls = Self::calc_expected_rolls(
            tier_odd,
            shop_slots,
            pool_remaining_target,
            pool_remaining_tier,
            copies_needed_from_shop,
        );
        let exp_reroll_gold = exp_rolls * (reroll_cost as f64);

        let compressed_rem = (pool_remaining_tier - 4).max(pool_remaining_target);
        let exp_rolls_comp = Self::calc_expected_rolls(
            tier_odd,
            shop_slots,
            pool_remaining_target,
            compressed_rem,
            copies_needed_from_shop,
        );
        let compression_saving = ((exp_rolls - exp_rolls_comp) * (reroll_cost as f64)).max(0.0);

        // 7. 蒙特卡洛 1000 次抽卡模拟计算长尾风控 P50 / P80
        let (p50_gold, p80_gold) = Self::monte_carlo_p50_p80(
            tier_odd,
            shop_slots,
            reroll_cost,
            unit_purchase_gold,
            pool_remaining_target,
            pool_remaining_tier,
            copies_needed_from_shop,
            1000,
        );

        let status = if total_available_gold >= p80_gold {
            ChaseStatus::Green
        } else if (total_available_gold as f64) >= (p50_gold as f64) * 0.75
            || (board.level < xp_dyn.max_level && board.hp >= 30)
        {
            ChaseStatus::Yellow
        } else {
            ChaseStatus::Red
        };

        let mut actions = Vec::new();
        match status {
            ChaseStatus::Green => {
                if board.gold >= p80_gold {
                    actions.push(format!(
                        "🟢 现金直冲三星{}费：当前存款 {}G 已直接覆盖 P80 稳妥线({p80_gold}G，含买牌本金{unit_purchase_gold}G)，无需卖主力即可D出三星【{target_name}】！",
                        cost, board.gold
                    ));
                } else {
                    actions.push(format!(
                        "🟢 决胜卖卡抽三星{}费窗口：当前现金 {}G + 卖非核心卡可套现 {}G = {total_available_gold}G ≥ P80 稳妥线({p80_gold}G，池余{pool_remaining_target}/{pool_size})！决赛回合可果断卖非核心挂件一波D穿三星【{target_name}】终结比赛！",
                        cost, board.gold, effective_sellable
                    ));
                }
            }
            ChaseStatus::Yellow => {
                actions.push(format!(
                    "🟡 富裕经济蓄牌期（追三星{cost}费【{target_name}】）：已有 {self_copies}/9 张，还差 {copies_needed_from_shop} 张（期望 {p50_gold}G / 稳妥 {p80_gold}G，现金+可卖卡共 {total_available_gold}G）。先卡 50G 利息白嫖囤牌，暂勿提前卖主力阵！"
                ));
                actions.push(level_vs_roll.clone());
            }
            ChaseStatus::Red => {
                actions.push(format!(
                    "🔴 资金尚不足以卖卡追三星{cost}费：稳妥追三星【{target_name}】需 {p80_gold}G（仅买牌本金就需 {unit_purchase_gold}G，当前含卖卡共 {total_available_gold}G），严禁盲目卖主力阵！"
                ));
            }
        }
        if board.duplicators > 0 {
            actions.push(format!(
                "捏死 {} 个大妮蔻，刷到只差最后 {} 张再拍以避开长尾刷新费！",
                board.duplicators, board.duplicators
            ));
        } else if compression_saving >= 3.0 {
            actions.push(format!(
                "备战席顺手扣住 4 张其他 {cost} 费卡垫牌，预计可省 {compression_saving:.0}G！"
            ));
        }

        Some(ThreeStarReport {
            target_name,
            cost,
            pool_size,
            status,
            is_mathematically_possible: true,
            is_unlocked,
            blocker_reason: None,
            unlock_condition,
            copies_needed_total,
            copies_needed_from_shop,
            pool_remaining_target,
            pool_remaining_tier_total: pool_remaining_tier,
            tier_shop_odd: tier_odd,
            unit_purchase_gold,
            expected_rerolls: (exp_rolls * 10.0).round() / 10.0,
            expected_reroll_gold: (exp_reroll_gold * 10.0).round() / 10.0,
            p50_total_gold: p50_gold,
            p80_total_gold: p80_gold,
            compression_saving_4_cards: (compression_saving * 10.0).round() / 10.0,
            total_available_gold,
            level_vs_roll_advice: level_vs_roll,
            alternative_targets: alternatives,
            tactical_actions: actions,
        })
    }

    fn estimate_auto_sellable_non_target_gold(
        kb: &KnowledgeBase,
        board: &BoardState,
        target_name: &str,
    ) -> i32 {
        let mut sum = 0i32;
        for u in &board.ally_units {
            if u.name == target_name {
                continue;
            }
            let c = kb.get_champion(&u.name).map(|ch| ch.cost as i32).unwrap_or(2);
            let sell_val = match u.star {
                1 => c,
                2 => (c * 3 - if c > 1 { 1 } else { 0 }).max(1),
                _ => (c * 9 - if c > 1 { 1 } else { 0 }).max(1),
            };
            sum += sell_val;
        }
        for b in &board.bench_units {
            if b == target_name {
                continue;
            }
            let c = kb.get_champion(b).map(|ch| ch.cost as i32).unwrap_or(1);
            sum += c;
        }
        // 若视觉尚未逐个枚举 3D 棋盘单卡，但在后期 Lv.8/9/10 已成型参战，按非核心挂件保守折算可套现底值
        if sum == 0 && board.level >= 8 {
            let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
            if stage_major >= 5 {
                sum = (board.level as i32 - 2) * 3;
            }
        }
        sum
    }

    fn pick_target_name(kb: &KnowledgeBase, board: &BoardState, ledger: &ScoutLedger) -> Option<String> {
        if !board.target_three_star.is_empty() && kb.get_champion(&board.target_three_star).is_some() {
            return Some(board.target_three_star.clone());
        }
        let owned = board.owned_unit_copies();
        // 1. 优先检查显式高费记牌或已持有多张 (>=3张) 的 4费 / 5费 / 7费卡
        let mut candidates: Vec<(i32, String)> = Vec::new();
        for (name, &cnt) in &owned {
            if cnt <= 0 {
                continue;
            }
            if let Some(ch) = kb.get_champion(name)
                && ch.cost >= 4
            {
                let pool = kb.get_pool_size(ch.cost);
                let enemy = ledger.get_count(name);
                let reachable = pool - enemy + board.duplicators >= kb.season_rules.copies_for_three_star;
                // 若在 self_high_cost_counts 中显式记录过，即使已死卡也需返回以触发死卡阻断警告！
                let explicit_high = board.self_high_cost_counts.get(name).copied().unwrap_or(0) > 0;
                if explicit_high || (cnt >= 3 && reachable) {
                    let score = cnt * 20 + (ch.cost as i32) * 5 - enemy * 12 + if explicit_high { 50 } else { 0 };
                    candidates.push((score, name.clone()));
                }
            }
        }
        if let Some((_, best)) = candidates.into_iter().max_by_key(|(sc, _)| *sc) {
            return Some(best);
        }

        // 2. 后期（阶段 5+ 或 Lv.8+ 且存款 >=45G 经济富裕时）：自动从商店与主线目标中探测零同行可追的三星 4费 / 5费 / 已解锁7费机会！
        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(1);
        let is_late_rich = (stage_major >= 5 && board.gold >= 35) || (board.level >= 8 && board.gold >= 48);

        let mut shop_pool: Vec<String> = board.shop_cards.clone();
        if is_late_rich
            && let Some(tc) = &board.base_intent.target_carry
            && !shop_pool.contains(tc)
        {
            shop_pool.push(tc.clone());
        }

        shop_pool
            .into_iter()
            .filter(|n| {
                kb.get_champion(n).is_some_and(|c| {
                    if is_late_rich {
                        c.cost >= 4 && (c.cost < 7 || board.unlocked_7_costs.contains(n))
                    } else {
                        c.cost >= 5
                    }
                })
            })
            .filter(|n| {
                let c = kb.get_champion(n).map(|x| x.cost).unwrap_or(5);
                let max_enemy = kb.get_pool_size(c) - kb.season_rules.copies_for_three_star + board.duplicators;
                ledger.get_count(n) <= max_enemy
            })
            .max_by_key(|n| {
                let c = kb.get_champion(n).map(|x| x.cost as i32).unwrap_or(4);
                let own = owned.get(n).copied().unwrap_or(0);
                let enemy = ledger.get_count(n);
                own * 15 + c * 4 - enemy * 10
            })
    }

    /// 第一性原理整十利息阶梯 & 未来 3 回合经济曲线推演（动态联动《对冲基金/投资+/花到上头/金鳞龙装备》与连胜连败阶梯）
    pub fn evaluate_economic_curve(
        kb: &KnowledgeBase,
        board: &BoardState,
        shop_recommended_units: &[String],
    ) -> EconomicCurveReport {
        let gold = board.gold.max(0);
        let factors = Self::resolve_active_econ_factors(kb, board);
        let cap_gold = factors.interest_cap_gold;
        let max_int = factors.max_interest;

        let current_interest = if factors.disable_interest {
            0
        } else {
            (gold / 10).clamp(0, max_int)
        };
        let free_modulo_gold = if factors.disable_interest {
            gold
        } else if gold >= cap_gold {
            gold - cap_gold
        } else {
            gold % 10
        };
        let gap_to_next_tier = if factors.disable_interest || gold >= cap_gold {
            0
        } else {
            ((gold / 10) + 1) * 10 - gold
        };

        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        let actual_xp_gap = if board.xp_to_next_level_gold > 0 {
            board.xp_to_next_level_gold
        } else if board.level < xp_dyn.max_level {
            kb.level_xp_threshold(board.level + 1)
        } else {
            0
        };
        let level_up_cost_now = if board.level >= xp_dyn.max_level {
            0
        } else {
            xp_dyn.gold_to_buy_xp(actual_xp_gap)
        };
        let gold_left_if_level_now = gold - level_up_cost_now;

        // 直接调用全源耦合逐回合递推器提取未来 1~3 回合的精确预计金币（含连胜/连败/PVP胜场跨档/海克斯/打钱神器/野怪爆球）
        let timeline = Self::evaluate_realtime_economy_timeline(
            kb,
            board,
            StreakScenario::CurrentMomentum,
            0,
        );
        let mut proj = [gold; 3];
        for i in 0..3 {
            if let Some(r) = timeline.rows.get(i + 1) {
                proj[i] = r.natural_gold;
            } else if let Some(last) = timeline.rows.last() {
                proj[i] = last.natural_gold + ((i + 1).saturating_sub(timeline.rows.len()) as i32) * 10;
            }
        }

        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);

        // 计算买下当前商店中命中的推荐体系卡对整十利息档位及金鳞龙底仓的真实影响
        let mut buy_cost = 0i32;
        let mut buy_names = Vec::new();
        for u in shop_recommended_units {
            let c = kb.get_champion(u).map(|ch| ch.cost as i32).unwrap_or(2);
            buy_cost += c;
            buy_names.push(format!("{u}({c}G)"));
        }

        let floor_tier = (gold.min(cap_gold) / 10) * 10;
        let shop_buy_interest_note = if buy_names.is_empty() {
            if factors.disable_interest {
                format!("当前 {gold}G (无利息海克斯生效 · 现金可随时转化为战力或经验)")
            } else if gold < cap_gold {
                let win_cross = if gold % 10 == 9 && !Self::is_pve_stage(&board.stage) {
                    format!(" [🔥当前尾数9G：本场PVP只要获胜+1G当场跨上{}G多吃+1息！]", floor_tier + 10)
                } else {
                    String::new()
                };
                format!(
                    "当前 {gold}G (+{current_interest}G/{max_int}G利息)：无损余钱 {free_modulo_gold}G，差 {gap_to_next_tier}G 进 {}G 档{win_cross}",
                    floor_tier + 10
                )
            } else {
                format!(
                    "当前 {gold}G (已满 +{max_int}G 封顶利息 · 底仓{cap_gold}G)：可无损支配 {free_modulo_gold}G 溢出金"
                )
            }
        } else {
            let after_buy = gold - buy_cost;
            let new_interest = if factors.disable_interest {
                0
            } else {
                (after_buy.max(0) / 10).clamp(0, max_int)
            };
            if after_buy < 0 {
                format!(
                    "商店命中【{}】(共需{buy_cost}G > 当前{gold}G)：金币不足，优先拿核心对子或锁商店",
                    buy_names.join("/")
                )
            } else if new_interest >= current_interest && after_buy >= factors.recommended_gold_floor.min(gold) {
                format!(
                    "🟢 无损利息拿牌：买下【{}】花 {buy_cost}G → 剩 {after_buy}G 仍稳吃 +{new_interest}G 整十利息，立刻全拿！",
                    buy_names.join("/")
                )
            } else if after_buy == floor_tier - 1 && board.streak_count > 0 && !Self::is_pve_stage(&board.stage) {
                format!(
                    "🔥 连胜跨档拿牌：买下【{}】剩 {after_buy}G (尾数9G)，若本轮继续赢下PVP获+1G胜场金仍可跨回 {floor_tier}G 不丢利息！",
                    buy_names.join("/")
                )
            } else {
                let lost = (current_interest - new_interest).max(1);
                if stage_major <= 3 && gold < cap_gold {
                    format!(
                        "⚖️ 利息权衡：全买【{}】花 {buy_cost}G 剩 {after_buy}G (跌破 {floor_tier}G 线少 {lost}G 利息，复利损~{:.1}G) → 主C/主坦必拿，普通高费挂件可缓拿或卖散卡补回 {floor_tier}G！",
                        buy_names.join("/"),
                        lost as f32 * 1.9
                    )
                } else {
                    format!(
                        "⚡ 质量优先拿牌：买下【{}】花 {buy_cost}G (剩 {after_buy}G，少 {lost}G 利息)，中后期核心提星锁血价值远超 1G 利息！",
                        buy_names.join("/")
                    )
                }
            }
        };

        let discipline_headline = if stage_major <= 3 && gold < cap_gold && board.hp > 45 && !factors.disable_interest {
            format!(
                "📈 爬坡蓄息期 (Lv.{} + {gold}G · +{current_interest}G利息)：严守 {floor_tier}G 线向 {cap_gold}G 满息爬坡（未来3轮预计 {}/{}/{}G）",
                board.level, proj[0], proj[1], proj[2]
            )
        } else if gold >= cap_gold && !factors.disable_interest {
            let floor_lock = factors.recommended_gold_floor.max(cap_gold);
            format!(
                "💰 满息运营区 (Lv.{} + {gold}G · +{max_int}G满息 · 锁底仓{floor_lock}G)：可支配溢出金 {}G（直升 Lv.{} 需 {level_up_cost_now}G）",
                board.level,
                (gold - floor_lock).max(0),
                (board.level + 1).min(xp_dyn.max_level)
            )
        } else if board.hp <= 36 {
            format!(
                "🚨 残血保命区 ({}HP · Lv.{} + {gold}G)：存活容错仅剩 1~2 波，放弃死卡利息，立即转化为场上二星战力！",
                board.hp, board.level
            )
        } else {
            format!(
                "⚖️ 实时资金池 (Lv.{} + {gold}G · +{current_interest}G利息)：无损余钱 {free_modulo_gold}G | 直升 Lv.{} 后状态为 Lv.{}+{}G",
                board.level,
                (board.level + 1).min(xp_dyn.max_level),
                (board.level + 1).min(xp_dyn.max_level),
                gold_left_if_level_now
            )
        };

        EconomicCurveReport {
            current_gold: gold,
            current_interest,
            free_modulo_gold,
            gap_to_next_tier,
            projected_gold_1_3: proj,
            level_up_cost_now,
            gold_left_if_level_now,
            discipline_headline,
            shop_buy_interest_note,
        }
    }

    /// 关键阶段 Key 牌 2★/3★ 锁血数学期望 + 装备合成实战物理协同求解器
    pub fn evaluate_stabilization_checkpoint(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        econ_curve: &EconomicCurveReport,
        target_deck: Option<&OpggMetaDeck>,
    ) -> StabilizationCheckpoint {
        let Some(deck) = target_deck else {
            return StabilizationCheckpoint::default();
        };

        let owned = board.owned_unit_copies();
        let xp_dyn = Self::resolve_xp_dynamics(kb, board);

        // 1. 从目标阵容选出当前阶段最合理的锁血主 C 与前排主坦：
        // 在 Lv.8 及以下的中期锁血期，优先以 4费/3费核心主 C 为锁血锚点（严禁在 Lv.8 3%概率下诱导硬搜二星5费速八！）；升至 Lv.9+ 后自动切换至 5费大核二星封顶！
        let primary_carry_build = deck
            .final_units
            .iter()
            .filter(|u| u.is_core || !u.items.is_empty())
            .max_by_key(|u| {
                let ch_opt = kb.get_champion(&u.name);
                let u_cost = ch_opt.map(|c| c.cost).unwrap_or(4);
                let is_intent_carry = i32::from(board.base_intent.target_carry.as_deref() == Some(u.name.as_str()));
                let stage_cost_fit = if board.level >= 9 {
                    if u_cost >= 5 { 35 } else if u_cost == 4 { 22 } else { 10 }
                } else if u_cost == 4 {
                    36
                } else if u_cost == 3 {
                    26
                } else if u_cost <= 2 && u.tier >= 3 {
                    32
                } else {
                    8 // 5费在 Lv.8 以下仅作白嫖上限卡，不当作 Lv.8 硬搜二星锁血指标
                };
                let is_dps = ch_opt.map(|c| i32::from(c.range >= 3 || c.damage_type != "tank")).unwrap_or(0);
                is_intent_carry * 100 + stage_cost_fit + is_dps * 8 + (u.items.len() as i32) * 4
            })
            .or_else(|| deck.final_units.last());

        let Some(carry_b) = primary_carry_build else {
            return StabilizationCheckpoint::default();
        };
        let Some(carry_ch) = kb.get_champion(&carry_b.name) else {
            return StabilizationCheckpoint::default();
        };

        let tank_build = deck
            .final_units
            .iter()
            .filter(|u| u.name != carry_b.name)
            .filter(|u| kb.get_champion(&u.name).is_some_and(|c| c.range <= 2 && (board.level >= 9 || c.cost <= 4)))
            .max_by_key(|u| {
                let c = kb.get_champion(&u.name).map(|x| x.cost as i32).unwrap_or(2);
                i32::from(u.is_core || !u.items.is_empty()) * 25 + c * 4
            });

        // 2. 根据主 C 费级推导标准锁血启动阶段窗口、目标等级与锁血目标星级
        let is_reroll_three_star = carry_ch.cost <= 3 && (carry_b.tier >= 3 || board.base_intent.target_carry.as_deref() == Some(carry_b.name.as_str()));
        let opt_lvl = Self::optimal_roll_level(kb, carry_ch.cost.min(5));
        let target_level = board.level.max(opt_lvl);

        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        let stage_minor = board.stage.chars().nth(2).and_then(|c| c.to_digit(10)).unwrap_or(1);

        let (launch_window, rounds_until_launch, carry_goal_copies, carry_star_lbl) = match carry_ch.cost {
            1 => ("3-1 (Lv.4/5 峰值压级大搜 3★ 锁血)".to_string(), if stage_major < 3 { (7u32.saturating_sub(stage_minor)) as i32 } else { 0 }, 9, "3★"),
            2 => {
                if stage_major < 3 || (stage_major == 3 && stage_minor < 2) {
                    ("3-2 (拉 Lv.6 先D出2★锁血 → 卡50G慢D 3★)".to_string(), 2, 3, "2★(后续慢D 3★)")
                } else {
                    ("当前 ~ 4-1 (Lv.6 卡50G利息慢D追 3★ 锁血)".to_string(), 0, if is_reroll_three_star { 9 } else { 3 }, if is_reroll_three_star { "3★" } else { "2★" })
                }
            }
            3 => {
                if stage_major < 3 || (stage_major == 3 && stage_minor < 5) {
                    let wait = if stage_major == 2 { 5 } else { (5u32.saturating_sub(stage_minor)) as i32 };
                    ("3-5 ~ 4-1 (拉 Lv.7 40%峰值搜 2★ 稳血 → 追 3★)".to_string(), wait.clamp(1, 5), 3, "2★(稳血后追3★)")
                } else {
                    (format!("当前 (Lv.{} 40%三费峰值搜牌窗)", target_level), 0, if is_reroll_three_star && owned.get(&carry_b.name).copied().unwrap_or(0) >= 3 { 9 } else { 3 }, if is_reroll_three_star && owned.get(&carry_b.name).copied().unwrap_or(0) >= 3 { "3★" } else { "2★" })
                }
            }
            _ => {
                // 4费/5费运营主 C：标准锁血锚点是 4-1 / 4-2 拉 Lv.8 搜出 2★ 4费主C + 2★ 前排主坦！
                if stage_major <= 3 {
                    let wait = if stage_major <= 2 { 6 } else { (7u32.saturating_sub(stage_minor) + 1) as i32 };
                    ("4-1 ~ 4-2 (拉 Lv.8 · 24%四费出率大搜 2★ 锁血)".to_string(), wait.clamp(1, 6), 3, "2★")
                } else if board.level < 8 {
                    ("立即 ~ 下回合 (优先补齐 Lv.8 再大搜 2★ 锁血)".to_string(), 1, 3, "2★")
                } else {
                    (format!("当前 {} (Lv.{} 启动搜 2★ 锁血)", board.stage, board.level), 0, 3, "2★")
                }
            }
        };

        // 3. 超几何无放回期望计算：在 target_level 搜齐主 C + 主坦目标星级所需的期望金币与单次命中率
        let shop_slots = kb.season_rules.shop_slots;
        let reroll_cost = kb.season_rules.reroll_cost;

        let calc_unit_ev = |uname: &str, goal_copies: i32| -> (f32, f64, i32) {
            let Some(ch) = kb.get_champion(uname) else {
                return (0.0, 0.0, 0);
            };
            let eval_cost = ch.cost.min(5);
            let s_cnt = owned.get(uname).copied().unwrap_or(0);
            let need = (goal_copies - s_cnt).max(0);
            let pool_sz = kb.get_pool_size(eval_cost);
            let enemy_cnt = ledger.get_count(uname);
            let rem_t = (pool_sz - s_cnt - enemy_cnt).max(1);
            let unique_n = kb.get_active_unique_default(eval_cost) as i32;
            let rem_all = (unique_n * pool_sz - s_cnt - enemy_cnt).max(rem_t + 1);
            let odd = kb.get_shop_odd(target_level, eval_cost).max(0.01);
            let slot_p = odd * (rem_t as f64 / rem_all as f64);
            let roll_hit_pct = ((1.0 - (1.0 - slot_p).powi(shop_slots as i32)) * 100.0) as f32;
            if need == 0 {
                return (roll_hit_pct, 0.0, 0);
            }
            let exp_rolls = Self::calc_expected_rolls(odd, shop_slots, rem_t, rem_all, need);
            let buy_gold = need * (ch.cost as i32);
            (roll_hit_pct, exp_rolls, buy_gold)
        };

        let (carry_hit_pct, carry_rolls, carry_buy_g) = calc_unit_ev(&carry_b.name, carry_goal_copies);
        let mut key_targets = vec![format!(
            "{}({}费 → {}，现{}/{}张)",
            carry_b.name,
            carry_ch.cost,
            carry_star_lbl,
            owned.get(&carry_b.name).copied().unwrap_or(0),
            carry_goal_copies
        )];

        let (tank_rolls, tank_buy_g) = if let Some(tb) = tank_build {
            let t_cost = kb.get_champion(&tb.name).map(|c| c.cost).unwrap_or(3);
            let (_, tr, tbg) = calc_unit_ev(&tb.name, 3);
            key_targets.push(format!(
                "{}({}费主坦 → 2★，现{}/3张)",
                tb.name,
                t_cost,
                owned.get(&tb.name).copied().unwrap_or(0)
            ));
            (tr, tbg)
        } else {
            (0.0, 0)
        };

        // 同一轮刷新同时也在看主 C 与主坦，共享刷新池取 max(主C刷新, 主坦刷新) + 0.35 * min(两者) + 双方买牌本金！
        let combined_rolls = carry_rolls.max(tank_rolls) + 0.35 * carry_rolls.min(tank_rolls);
        let expected_stabilize_gold =
            ((combined_rolls * reroll_cost as f64).round() as i32 + carry_buy_g + tank_buy_g).max(0);
        let p80_stabilize_gold = ((expected_stabilize_gold as f32) * 1.38).round() as i32;

        // 4. 计算从当前状态按经济曲线走到启动节点、付完拉级费后手头的【预计净搜牌金】
        let mut total_xp_needed = 0i32;
        if board.level < target_level {
            let cur_gap = if board.xp_to_next_level_gold > 0 {
                board.xp_to_next_level_gold
            } else {
                kb.level_xp_threshold(board.level + 1)
            };
            total_xp_needed += cur_gap;
            for l in (board.level + 1)..target_level {
                total_xp_needed += kb.level_xp_threshold(l + 1);
            }
        }
        let xp_gold_at_launch = xp_dyn.net_gold_after_rounds(total_xp_needed, rounds_until_launch, 0);
        let est_gross_gold = if rounds_until_launch <= 0 {
            board.gold
        } else if rounds_until_launch == 1 {
            econ_curve.projected_gold_1_3[0]
        } else if rounds_until_launch == 2 {
            econ_curve.projected_gold_1_3[1]
        } else if rounds_until_launch == 3 {
            econ_curve.projected_gold_1_3[2]
        } else {
            econ_curve.projected_gold_1_3[2] + (rounds_until_launch - 3) * 10
        };
        let projected_roll_budget = est_gross_gold - xp_gold_at_launch;

        // 若玩家当前等级远低于主 C 最佳等级，额外算出“现在强行低级硬D”的恐怖期望损耗作对比劝阻
        let cur_lvl_odd = kb.get_shop_odd(board.level, carry_ch.cost.min(5));
        let budget_verdict = if expected_stabilize_gold == 0 {
            format!(
                "✅ 锁血双核【{}】已达成目标星级！立即停 D 回存 50G 利息，准备上高人口补上限或后期追三星高费。",
                key_targets.join(" + ")
            )
        } else if board.level < opt_lvl && carry_ch.cost >= 4 && cur_lvl_odd <= 0.10 {
            format!(
                "🚫 严禁现在低级硬D：当前 Lv.{} 刷{}费仅 {:.0}%！请沿利息曲线存钱至【{launch_window}】(届时预计总金 ~{est_gross_gold}G，扣拉级费 {xp_gold_at_launch}G 后净搜牌金 ~{projected_roll_budget}G vs 搜齐双核期望 {expected_stabilize_gold}G)。",
                board.level,
                carry_ch.cost,
                cur_lvl_odd * 100.0
            )
        } else if rounds_until_launch == 0 && projected_roll_budget < (expected_stabilize_gold * 3 / 5).max(12) && board.hp > 35 {
            format!(
                "⏳ 缓1轮启动防烂尾：现在强拉 Lv.{target_level} 扣 {xp_gold_at_launch}G 后仅剩 {}G < 锁血期望 {expected_stabilize_gold}G(P80需{p80_stabilize_gold}G)，强搜易卡1星！建议多吃 1~2 轮利息攒够搜牌金再一举D出二星锁血。",
                projected_roll_budget.max(0)
            )
        } else if projected_roll_budget >= expected_stabilize_gold {
            format!(
                "🟢 经济曲线充裕：在【{launch_window}】扣拉级费({xp_gold_at_launch}G)后预计可用搜牌金 {projected_roll_budget}G ≥ 锁血双核数学期望 {expected_stabilize_gold}G (单D命中主C率 {carry_hit_pct:.1}%，P80稳妥 {p80_stabilize_gold}G)，可准时大搜锁血！"
            )
        } else {
            format!(
                "⚖️ 经济曲线紧平衡：在【{launch_window}】预计净搜牌金 ~{}G（搜齐双核数学期望 {expected_stabilize_gold}G，单D命中率 {carry_hit_pct:.1}%），前期务必少买非体系废卡严守整十利息！",
                projected_roll_budget.max(0)
            )
        };

        // 5. 第一性原理物理推演：Key 牌升星 + 配合推荐装备合成能打出什么样的锁血效果！
        let carry_items = if !carry_b.items.is_empty() {
            carry_b.items.iter().take(3).cloned().collect::<Vec<_>>()
        } else {
            UnitCompareEngine::recommend_items_local(kb, &carry_b.name).core_items
        };
        let mut active_tr_sim = BTreeMap::new();
        for t in &carry_ch.traits {
            let spec = UnitCompareEngine::parse_trait_spec(kb, t);
            if let Some(&mid_tier) = spec.tiers.get(2).or_else(|| spec.tiers.get(1))
                && mid_tier > 0
            {
                active_tr_sim.insert(t.clone(), mid_tier);
            }
        }
        let target_star_num = if carry_goal_copies >= 9 { 3 } else { 2 };
        let c_1star = UnitCompareEngine::evaluate_unit(kb, &carry_b.name, 1, &BTreeMap::new(), &[]);
        let c_2star_bis =
            UnitCompareEngine::evaluate_unit(kb, &carry_b.name, target_star_num, &active_tr_sim, &carry_items);

        let carry_phys_str = if let (Some(base_m), Some(full_m)) = (c_1star, c_2star_bis) {
            let dps_mult = (full_m.cycle_dps / base_m.cycle_dps.max(1.0)).max(1.2);
            format!(
                "【{target_star_num}★{} + {}】周期爆发秒伤跃升至 {:.0} DPS (较1★裸装翻 {dps_mult:.1} 倍，首轮启动仅 {:.1}s)",
                carry_b.name,
                carry_items.join("/"),
                full_m.cycle_dps,
                full_m.first_cast_sec
            )
        } else {
            format!("【{target_star_num}★{} + {}】成型输出质变", carry_b.name, carry_items.join("/"))
        };

        let tank_phys_str = if let Some(tb) = tank_build {
            let t_items = if !tb.items.is_empty() {
                tb.items.iter().take(3).cloned().collect::<Vec<_>>()
            } else {
                UnitCompareEngine::recommend_items_local(kb, &tb.name).core_items
            };
            if let Some(tm) = UnitCompareEngine::evaluate_unit(kb, &tb.name, 2, &active_tr_sim, &t_items) {
                let avg_ehp = (tm.phys_ehp + tm.magic_ehp) * 0.5;
                let has_shred = t_items
                    .iter()
                    .chain(carry_items.iter())
                    .any(|it| it.contains("离子") || it.contains("轻语") || it.contains("薄暮"));
                let shred_note = if has_shred { " + 自带减抗破甲放大主C输出" } else { "" };
                format!(
                    "；配前排【2★{} + {}】等效抗伤达 {:.0} EHP{shred_note}，稳顶敌方火力完成锁血转连胜！",
                    tb.name,
                    t_items.join("/"),
                    avg_ehp
                )
            } else {
                String::new()
            }
        } else {
            "，形成前后排攻防闭环稳血转连胜！".to_string()
        };

        StabilizationCheckpoint {
            launch_window,
            target_level,
            key_targets,
            primary_carry_roll_hit_pct: carry_hit_pct,
            expected_stabilize_gold,
            p80_stabilize_gold,
            projected_roll_budget,
            budget_verdict,
            item_synergy_effect: format!("{carry_phys_str}{tank_phys_str}"),
        }
    }

    /// 判断是否为野怪回合（排除未进局默认初始态 1-1，仅在实际野怪回合激活 0-Token 理财条）
    pub fn is_pve_stage(stage: &str) -> bool {
        matches!(
            stage.trim(),
            "1-2" | "1-3" | "1-4" | "2-7" | "3-7" | "4-7" | "5-7" | "6-7"
        )
    }

    /// 野怪回合 0-Token 留牌 vs 卖牌凑整十利息 0-1 背包精算器（全程纯本地数学求解，不调大模型 API）：
    /// 综合考量 [跨整十档位复利终值] vs [单卡重抽期望损耗] + [防卖牌资敌保护(严禁卖卡对手三星4/5/7费的拦截牌)] + [等野怪法球爆钱防呆]
    pub fn evaluate_pve_interest(
        kb: &KnowledgeBase,
        board: &BoardState,
        playbook_holds: &[String],
        denial_lock_units: &[String],
    ) -> Option<PveInterestDecision> {
        let stage = board.stage.trim();
        if !Self::is_pve_stage(stage) {
            return None;
        }

        let gold = board.gold.max(0);
        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        if xp_dyn.bench_constraint == BenchXpConstraint::FullBench {
            return Some(PveInterestDecision {
                stage: stage.to_string(),
                current_gold: gold,
                next_interest_tier: (((gold / 10) + 1) * 10).min(50),
                gold_gap: ((((gold / 10) + 1) * 10).min(50) - gold).max(0),
                headline: format!("🧠 野怪理财 ({stage}) · 海克斯【满备战席+XP】生效中，严禁卖空备战席！"),
                sell_units: Vec::new(),
                locked_keep_units: vec!["满席9张保+3XP/回合".into()],
                detail_advice: "当前拥有满备战席经验海克斯（如《纷乱头脑》）：每回合 +3XP 价值 3G，远高于 1G 利息！请保持备战席 9 格全满（可用 1 费牌占格）。".into(),
            });
        }
        // 汇总本轮禁卖白名单展示摘要
        let owned = board.owned_unit_copies();

        if gold >= 50 {
            let mut keeps = Vec::new();
            for d in denial_lock_units {
                keeps.push(format!("{d}(卡对手3★)"));
            }
            for h in playbook_holds.iter().take(3) {
                if !keeps.iter().any(|k| k.starts_with(h)) {
                    keeps.push(h.clone());
                }
            }
            return Some(PveInterestDecision {
                stage: stage.to_string(),
                current_gold: gold,
                next_interest_tier: 50,
                gold_gap: 0,
                headline: format!("💰 野怪理财 ({stage}) · 已满 50G 封顶利息，严禁乱卖备战席"),
                sell_units: Vec::new(),
                locked_keep_units: keeps,
                detail_advice: "当前已稳吃 +5G 满额利息：请保留全部对子、体系过渡牌及卡对手三星四费/五费的拦截牌，还可用余钱白嫖商店体系卡。".into(),
            });
        }

        let next_tier = (((gold / 10) + 1) * 10).min(50);
        let gap = next_tier - gold;

        // 阶段复利终值系数：前期早进一档整十滚雪球复利价值 ~2.1G，3-7 中期 ~1.5G，4-7+ 后期 1.0G
        let stage_major = stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        let compound_interest_val: f32 = match stage_major {
            1 | 2 => 2.1,
            3 => 1.5,
            _ => 1.05,
        };

        // 若已知备战席具体卡牌列表，对每张备战席卡牌计算 (卖价 sell_gold, 重抽期望损耗 expected_loss, 是否绝对禁卖)
        if !board.bench_units.is_empty() {
            struct BenchItem {
                name: String,
                sell_val: i32,
                loss_score: f32,
                hard_locked: bool,
                reason: &'static str,
            }

            let mut items = Vec::with_capacity(board.bench_units.len());
            for uname in &board.bench_units {
                let cost = kb.get_champion(uname).map(|c| c.cost).unwrap_or(1) as i32;
                let copies_total = owned.get(uname).copied().unwrap_or(1);
                let tier_odd = kb.get_shop_odd(board.level.max(2), cost as u8);
                let on_board_carry = board
                    .ally_units
                    .iter()
                    .any(|u| &u.name == uname && (u.is_designated_carry || !u.items.is_empty()));

                let is_denial = denial_lock_units.iter().any(|d| d == uname);
                let is_three_star_target = !board.target_three_star.is_empty() && &board.target_three_star == uname;
                let is_rare_high_cost = cost >= 4 && tier_odd <= 0.12;
                let is_dynamic_roster = board
                    .match_dynamic_traits
                    .values()
                    .any(|members| members.iter().any(|m| m == uname));
                let is_in_playbook = playbook_holds.iter().any(|h| h == uname) || is_dynamic_roster;
                let is_pair = copies_total == 2 || copies_total == 5 || copies_total >= 7;

                let (loss_score, hard_locked, reason) = if is_denial {
                    (99.0, true, "卡对手3★防资敌")
                } else if is_three_star_target {
                    (50.0, true, "本命追3★核心")
                } else if on_board_carry && is_pair {
                    (18.0, true, "主C听牌对子")
                } else if is_rare_high_cost && (is_in_playbook || cost >= 5) {
                    (12.0, true, "越级白嫖Key牌")
                } else if is_dynamic_roster {
                    (3.5, false, "本局随机羁绊核")
                } else if is_in_playbook && is_pair {
                    (3.2, false, "体系听牌对子")
                } else if is_in_playbook {
                    (1.45, false, "体系挂件")
                } else if is_pair && stage_major >= 3 {
                    (1.65, false, "过渡对子")
                } else if is_pair {
                    // 1-4 / 2-7 前期普通非主C对子，若能换来跨档复利可割爱
                    (1.15, false, "前期散对")
                } else {
                    (0.15 + (cost as f32) * 0.06, false, "非体系散卡")
                };

                items.push(BenchItem {
                    name: uname.clone(),
                    sell_val: cost.max(1),
                    loss_score,
                    hard_locked,
                    reason,
                });
            }

            let mut locked_keep_units = Vec::new();
            for it in &items {
                if it.hard_locked || it.loss_score >= compound_interest_val {
                    let tag = format!("{}({})", it.name, it.reason);
                    if !locked_keep_units.contains(&tag) {
                        locked_keep_units.push(tag);
                    }
                }
            }

            // 筛选允许出售的候选牌（排除绝对禁卖牌），用子集枚举找【能跨过整十档位且净收益 > 0】的最优卖牌组合！
            let sellable_indices: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, it)| !it.hard_locked)
                .map(|(i, _)| i)
                .take(12)
                .collect();

            let max_sellable_gold: i32 = sellable_indices.iter().map(|&i| items[i].sell_val).sum();

            if max_sellable_gold < gap {
                // 即使把所有非禁卖牌全卖光也凑不够下一档整十！
                return Some(PveInterestDecision {
                    stage: stage.to_string(),
                    current_gold: gold,
                    next_interest_tier: next_tier,
                    gold_gap: gap,
                    headline: format!(
                        "⏳ 野怪理财 ({stage}) · 当前 {gold}G (差 {gap}G 到 {next_tier}G) → 先别卖牌，等野怪爆球！"
                    ),
                    sell_units: Vec::new(),
                    locked_keep_units,
                    detail_advice: format!(
                        "备战席可卖非核心牌总值仅 {max_sellable_gold}G，现在卖光也凑不够 {next_tier}G！请先一张不卖打完野怪，看蓝色/金色战利品法球是否掉落 ≥{}G 金币，掉够后再秒卖杂牌卡 {next_tier}G（严禁卖禁卖名单卡牌）。",
                        gap - max_sellable_gold
                    ),
                });
            }

            // 枚举子集寻找【跨越多档或跨下一档整十】中 (获得复利总价值 - 重抽期望总损耗) 最大的方案
            let n = sellable_indices.len();
            let mut best_net_gain = 0.0f32;
            let mut best_mask: usize = 0;
            let mut best_reached_tier = (gold / 10) * 10;

            for mask in 1..(1usize << n) {
                let mut sum_gold = 0i32;
                let mut sum_loss = 0.0f32;
                for (bit, &orig_idx) in sellable_indices.iter().enumerate() {
                    if (mask & (1 << bit)) != 0 {
                        sum_gold += items[orig_idx].sell_val;
                        sum_loss += items[orig_idx].loss_score;
                    }
                }
                let new_total = (gold + sum_gold).min(50);
                let tiers_gained = (new_total / 10) - (gold / 10);
                if tiers_gained <= 0 {
                    continue;
                }
                let gain = (tiers_gained as f32) * compound_interest_val;
                // 轻微偏好少卖多余的牌（保留溢出的 0.02 容错）
                let net = gain - sum_loss - (sum_gold as f32 * 0.01);
                if net > best_net_gain {
                    best_net_gain = net;
                    best_mask = mask;
                    best_reached_tier = (new_total / 10) * 10;
                }
            }

            if best_mask != 0 {
                let mut to_sell = Vec::new();
                let mut sell_sum = 0i32;
                for (bit, &orig_idx) in sellable_indices.iter().enumerate() {
                    if (best_mask & (1 << bit)) != 0 {
                        to_sell.push(format!("{}({}G)", items[orig_idx].name, items[orig_idx].sell_val));
                        sell_sum += items[orig_idx].sell_val;
                    }
                }
                let tiers_up = (best_reached_tier / 10) - (gold / 10);
                return Some(PveInterestDecision {
                    stage: stage.to_string(),
                    current_gold: gold,
                    next_interest_tier: best_reached_tier,
                    gold_gap: gap,
                    headline: format!(
                        "💰 野怪理财 ({stage}) · 卖 {} 张杂牌凑 {best_reached_tier}G (多吃 +{tiers_up}G 利息)",
                        to_sell.len()
                    ),
                    sell_units: to_sell.clone(),
                    locked_keep_units: locked_keep_units.clone(),
                    detail_advice: format!(
                        "当前 {gold}G → 若最后一只野怪法球未爆够金币，请卖掉【{}】(+{sell_sum}G) 精准卡上 {best_reached_tier}G 利息线！{}",
                        to_sell.join(" + "),
                        if locked_keep_units.is_empty() {
                            String::new()
                        } else {
                            format!("锁死【{}】切勿出售！", locked_keep_units.join(" / "))
                        }
                    ),
                });
            } else {
                // 虽然卖体系对子能凑够钱，但重抽期望亏损 > 1G 利息收益 -> 宁少吃 1 块利息也全留！
                return Some(PveInterestDecision {
                    stage: stage.to_string(),
                    current_gold: gold,
                    next_interest_tier: next_tier,
                    gold_gap: gap,
                    headline: format!(
                        "🛡️ 野怪理财 ({stage}) · 锁死核心留牌，切勿贪 1G 利息卖对子/拦截牌"
                    ),
                    sell_units: Vec::new(),
                    locked_keep_units: locked_keep_units.clone(),
                    detail_advice: format!(
                        "当前 {gold}G 距 {next_tier}G 差 {gap}G，但备战席均为高价值留牌【{}】（卖掉重抽期望亏损远大于 1G 利息），除非野怪法球直接爆出 ≥{gap}G 金币，否则建议全留保质量/防资敌！",
                        locked_keep_units.join(" / ")
                    ),
                });
            }
        }

        // 实机 3D 备战席未显式列出单卡名时的零幻觉防呆模式（基于精确金币余数 + 剧本禁卖白名单 + 等法球铁律）
        let mut must_keep = Vec::new();
        for d in denial_lock_units {
            must_keep.push(format!("{d}(🚨卡对手3★禁卖)"));
        }
        for h in playbook_holds.iter().take(4) {
            if !must_keep.iter().any(|x| x.starts_with(h)) {
                must_keep.push(h.clone());
            }
        }

        let (headline, detail) = if gap <= 3 {
            (
                format!(
                    "💰 野怪理财 ({stage}) · 当前 {gold}G 仅差 {gap}G 上 {next_tier}G (+1G利息黄金区)"
                ),
                format!(
                    "先打野怪看最后法球是否掉钱；若打完仍差 ≤{gap}G，果断卖掉备战席非体系散卡凑满 {next_tier}G（此阶段跨档复利价值 ~{compound_interest_val:.1}G）！{}",
                    if must_keep.is_empty() {
                        "场上主C听牌对子切勿拆卖。".to_string()
                    } else {
                        format!("严禁卖白名单【{}】！", must_keep.join(" / "))
                    }
                ),
            )
        } else {
            (
                format!(
                    "⏳ 野怪理财 ({stage}) · 当前 {gold}G 差 {gap}G 到 {next_tier}G → 等爆完法球再决定"
                ),
                format!(
                    "缺口较大({gap}G)：切勿开打前盲目卖空备战席对子！先留牌打死最后一只野怪，若蓝色/金色法球爆出金币使缺口缩至可由无用散卡补齐再秒卖卡 {next_tier}G，凑不够则全留保下阶段提星。{}",
                    if must_keep.is_empty() {
                        String::new()
                    } else {
                        format!("禁卖核心：【{}】。", must_keep.join(" / "))
                    }
                ),
            )
        };

        Some(PveInterestDecision {
            stage: stage.to_string(),
            current_gold: gold,
            next_interest_tier: next_tier,
            gold_gap: gap,
            headline,
            sell_units: Vec::new(),
            locked_keep_units: must_keep,
            detail_advice: detail,
        })
    }

    fn calc_expected_rolls(tier_odd: f64, shop_slots: usize, target_rem: i32, tier_rem: i32, need_m: i32) -> f64 {
        let mut total = 0.0;
        for i in 0..need_m {
            let cur_t = (target_rem - i).max(1) as f64;
            let cur_all = (tier_rem - i).max(target_rem - i).max(1) as f64;
            let q = tier_odd * (cur_t / cur_all);
            total += 1.0 / ((shop_slots as f64) * q);
        }
        total
    }

    #[allow(clippy::too_many_arguments)]
    fn monte_carlo_p50_p80(
        tier_odd: f64,
        shop_slots: usize,
        reroll_cost: i32,
        unit_purchase_gold: i32,
        target_rem: i32,
        tier_rem: i32,
        need_m: i32,
        trials: usize,
    ) -> (i32, i32) {
        let mut rng = StdRng::seed_from_u64(42);
        let mut costs = Vec::with_capacity(trials);
        for _ in 0..trials {
            let mut rem_t = target_rem;
            let mut rem_all = tier_rem;
            let mut got = 0;
            let mut rolls = 0;
            while got < need_m && rolls < 600 {
                rolls += 1;
                for _ in 0..shop_slots {
                    if got >= need_m {
                        break;
                    }
                    if rng.r#gen::<f64>() < tier_odd
                        && rem_all > 0
                        && rng.r#gen::<f64>() < (rem_t as f64 / rem_all as f64)
                    {
                        got += 1;
                        rem_t -= 1;
                        rem_all -= 1;
                    }
                }
            }
            costs.push(unit_purchase_gold + rolls * reroll_cost);
        }
        costs.sort_unstable();
        (costs[trials / 2], costs[(trials * 80) / 100])
    }

    /// 零硬编码汇总当前对局全部生效的动态经济与经验因子（海克斯 + 奇遇 + 金鳞龙生财神器 + 打钱/产经验弈子与羁绊 + 实测打钱速率）
    pub fn resolve_active_econ_factors(
        kb: &KnowledgeBase,
        board: &BoardState,
    ) -> ActiveEconomyFactors {
        let mut f = ActiveEconomyFactors {
            max_interest: kb.season_rules.econ_rules.base_max_interest.max(5),
            interest_cap_gold: kb.season_rules.econ_rules.base_max_interest.max(5) * 10,
            recommended_gold_floor: 0,
            ..Default::default()
        };

        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        for src in &xp_dyn.active_sources {
            f.active_tags.push(format!("⚡{src}"));
        }

        // 1. 聚合经济海克斯（如《对冲基金》《投资策略 II》《投资+/++》《花到上头》《摇钱树》《版税》《贪财》《存心失利》《资本利得》《生日礼物》）
        for am in kb.match_augment_econ_modifiers(&board.active_augments) {
            if let Some(ov) = am.override_max_interest {
                f.max_interest = f.max_interest.max(ov);
            }
            if am.extra_max_interest > 0 {
                f.max_interest += am.extra_max_interest;
            }
            if am.disable_interest {
                f.disable_interest = true;
            }
            f.per_round_aug_gold += am.per_round_gold;
            f.per_loss_aug_gold += am.per_loss_gold;
            f.per_stage_start_gold += am.per_stage_start_gold;
            f.free_rerolls_per_round += am.free_rerolls_per_round;
            if let Some(cap80) = am.over_50_reroll_cap_gold {
                f.over_50_reroll_cap_gold = Some(cap80);
                f.recommended_gold_floor = f.recommended_gold_floor.max(cap80);
            }
            if let Some(cg) = am.capital_gains_pct_at_3_3 {
                f.capital_gains_pct_3_3 = Some(cg);
            }
            if am.birthday_present_level_rebate {
                f.birthday_present_rebate = true;
            }
            if !am.short_tag.is_empty() {
                f.active_tags.push(format!("💠{}", am.short_tag));
            }
        }
        // 融合屏幕跨回合实测高息上限与禁息状态（无需手动点亮《对冲基金》/《花到上头》）
        if let Some(inf_cap) = board.inferred_max_interest
            && inf_cap > f.max_interest
        {
            f.max_interest = inf_cap;
            f.active_tags
                .push(format!("📡屏幕实测高息上限({inf_cap}G)"));
        }
        if board.inferred_disable_interest && !f.disable_interest {
            f.disable_interest = true;
            if f.per_round_aug_gold == 0 {
                f.per_round_aug_gold = 3;
            }
            f.active_tags.push("📡屏幕实测禁息补给(+3G/轮)".to_string());
        }
        f.interest_cap_gold = if f.disable_interest {
            0
        } else {
            f.max_interest * 10
        };

        // 2. 聚合金鳞龙 / 生财神器 / 产经验专属装备（合并 active_econ_items 与场上棋子已穿戴 items）
        let mut equipped_set = std::collections::BTreeSet::new();
        for it in &board.active_econ_items {
            equipped_set.insert(it.trim().to_string());
        }
        for u in &board.ally_units {
            for it in &u.items {
                equipped_set.insert(it.trim().to_string());
            }
        }
        for it_name in &equipped_set {
            if let Some(im) = kb.item_econ_modifiers.get(it_name) {
                f.expected_extra_gold_per_round += im.expected_gold_per_round;
                f.max_extra_gold_per_round += im.max_gold_per_round;
                f.expected_extra_xp_per_round += im.expected_xp_per_round;
                f.win_only_xp += im.win_only_xp;
                if im.recommended_gold_floor > 0 {
                    f.recommended_gold_floor = f.recommended_gold_floor.max(im.recommended_gold_floor);
                }
                f.active_tags.push(format!("🪙{}", im.short_tag));
            }
        }

        // 3. 聚合在场打钱 / 产经验弈子（如【巴德】【奇亚娜】【俄洛伊】【崔斯特】，避免与同名专属号角重复计双倍XP）
        let mut unit_set = std::collections::BTreeSet::new();
        for un in &board.active_econ_units {
            unit_set.insert(un.trim().to_string());
        }
        for u in &board.ally_units {
            unit_set.insert(u.name.clone());
        }
        for un_name in &unit_set {
            if let Some(um) = kb.unit_econ_modifiers.get(un_name) {
                let already_counted_horn = un_name == "巴德" && equipped_set.contains("巴德的旅者号角");
                f.expected_extra_gold_per_round += um.expected_gold_per_round;
                f.max_extra_gold_per_round += um.max_gold_per_round;
                if !already_counted_horn {
                    f.expected_extra_xp_per_round += um.expected_xp_per_round;
                }
                if um.recommended_gold_floor > 0 {
                    f.recommended_gold_floor = f.recommended_gold_floor.max(um.recommended_gold_floor);
                }
                if !already_counted_horn || um.expected_gold_per_round > 0.0 {
                    f.active_tags.push(format!("♟️{}", um.short_tag));
                }
            }
        }

        // 4. 聚合已激活的产钱 / 送卡 / 产经验羁绊（如【3真实伤害】【说唱女王】【乐风仙子】【独立音乐人】）
        for (tr_name, &cnt) in &board.active_traits {
            if let Some(tm) = kb.trait_econ_modifiers.get(tr_name) {
                let spec = UnitCompareEngine::parse_trait_spec(kb, tr_name);
                let min_req = spec.tiers.get(1).copied().unwrap_or(1).max(1);
                if cnt >= min_req {
                    f.expected_extra_gold_per_round += tm.expected_gold_per_round;
                    f.max_extra_gold_per_round += tm.max_gold_per_round;
                    f.expected_extra_xp_per_round += tm.expected_xp_per_round;
                    f.active_tags.push(format!("🔗{}", tm.short_tag));
                }
            }
        }

        // 5. 融合跨回合帧间实测超额打钱与额外被动经验补偿（零手动勾选全自动兜底）
        if board.measured_extra_gold_per_round > f.expected_extra_gold_per_round + 0.6 {
            let diff = board.measured_extra_gold_per_round - f.expected_extra_gold_per_round;
            f.expected_extra_gold_per_round = board.measured_extra_gold_per_round;
            f.max_extra_gold_per_round = f.max_extra_gold_per_round.max(diff.ceil() as i32 + 1);
            f.active_tags
                .push(format!("📡实测超额打钱(+{diff:.1}G/轮)"));
        }
        if board.measured_extra_xp_per_round > f.expected_extra_xp_per_round + 0.4 {
            let diff_xp = board.measured_extra_xp_per_round - f.expected_extra_xp_per_round;
            f.expected_extra_xp_per_round = board.measured_extra_xp_per_round;
            f.active_tags
                .push(format!("📡实测额外经验(+{diff_xp:.1}XP/轮)"));
        }

        f
    }

    /// 全源动态经济与人口等级耦合逐回合递推引擎（输出每一回合的 `Lv.人口 + 持有经济G` 自然态与拉级启动态 + 场面战力胜负×连胜/连败精算）
    pub fn evaluate_realtime_economy_timeline(
        kb: &KnowledgeBase,
        board: &BoardState,
        scenario: StreakScenario,
        expected_stabilize_gold: i32,
    ) -> RealtimeEconTimelineReport {
        Self::evaluate_realtime_economy_timeline_for_comp(
            kb,
            board,
            scenario,
            expected_stabilize_gold,
            None,
        )
    }

    pub fn evaluate_realtime_economy_timeline_for_comp(
        kb: &KnowledgeBase,
        board: &BoardState,
        scenario: StreakScenario,
        expected_stabilize_gold: i32,
        carry_hint: Option<(&str, u8)>,
    ) -> RealtimeEconTimelineReport {
        const ALL_COMBAT_STAGES: &[&str] = &[
            "1-2", "1-3", "1-4",
            "2-1", "2-2", "2-3", "2-5", "2-6", "2-7",
            "3-1", "3-2", "3-3", "3-5", "3-6", "3-7",
            "4-1", "4-2", "4-3", "4-5", "4-6", "4-7",
            "5-1", "5-2", "5-3", "5-5", "5-6", "5-7",
            "6-1", "6-2", "6-3",
        ];

        let matchup = CombatSimulator::simulate_matchup(kb, board);
        let board_win_prob_pct = matchup.win_probability_pct;
        let has_real_board_signal = !board.ally_units.is_empty()
            || !board.active_traits.is_empty()
            || !board.enemy_units.is_empty();

        let xp_dyn = Self::resolve_xp_dynamics(kb, board);
        let factors = Self::resolve_active_econ_factors(kb, board);
        let econ_rules = &kb.season_rules.econ_rules;
        let max_lvl = xp_dyn.max_level;

        let cur_stage = if board.stage == "1-1" || board.stage.trim().is_empty() {
            "2-1"
        } else {
            board.stage.trim()
        };
        let start_idx = ALL_COMBAT_STAGES
            .iter()
            .position(|&s| s >= cur_stage)
            .unwrap_or(3);

        let init_lvl = board.level.clamp(2, max_lvl);
        let init_req_xp = if init_lvl < max_lvl {
            kb.level_xp_threshold(init_lvl + 1)
        } else {
            0
        };
        let init_rem_xp = if init_lvl >= max_lvl {
            0
        } else if board.xp_to_next_level_gold > 0 {
            board.xp_to_next_level_gold.min(init_req_xp)
        } else {
            init_req_xp
        };
        let init_cur_xp = (init_req_xp - init_rem_xp).max(0);

        // 检查是否激活了《进攻宣告》等直设连胜数的海克斯
        let mut init_streak = board.streak_count;
        for am in kb.match_augment_econ_modifiers(&board.active_augments) {
            if let Some(st) = am.set_win_streak_to
                && init_streak.abs() < st
            {
                init_streak = st;
            }
        }

        let simulate_path = |sc: StreakScenario| -> Vec<StageEconProjectionRow> {
            let mut sim_lvl = init_lvl;
            let mut sim_cur_xp = init_cur_xp;
            let mut sim_gold = board.gold.max(0);
            let mut sim_min_delta = 0i32;
            let mut sim_max_delta = 0i32;
            let mut sim_streak = init_streak;
            let mut frac_gold_acc = 0.0f32;
            let mut frac_xp_acc = 0.0f32;
            let mut stored_interest_for_3_3 = (sim_gold / 10).clamp(0, 5) * 2;
            let mut rows = Vec::new();

            for (offset, &st) in ALL_COMBAT_STAGES[start_idx..].iter().take(15).enumerate() {
                let turn_entry_streak = sim_streak;
                let is_pve = Self::is_pve_stage(st);
                let passes_carousel = st.ends_with("-5");
                let req_xp = if sim_lvl < max_lvl {
                    kb.level_xp_threshold(sim_lvl + 1)
                } else {
                    0
                };
                let natural_badge = if sim_lvl < max_lvl {
                    format!("Lv.{sim_lvl} ({sim_cur_xp}/{req_xp}XP) + {sim_gold}G")
                } else {
                    format!("Lv.{sim_lvl} (MAX) + {sim_gold}G")
                };

                // 计算如果在本回合备战期直接拉到关键实战目标等级后的 `Lv.目标 + 剩余经济G`
                let stage_major = st.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
                let desired_milestone = match (stage_major, sim_lvl) {
                    (1 | 2, l) => (l + 1).clamp(4, 6),
                    (3, l) if st >= "3-5" => l.max(7),
                    (3, l) => l.max(6),
                    (4, l) => l.max(8),
                    (_, l) => (l + 1).clamp(9, max_lvl),
                }
                .min(max_lvl);

                let (level_up_target, gold_after_level_up, level_up_badge) = if sim_lvl >= desired_milestone {
                    (
                        sim_lvl,
                        sim_gold,
                        format!("Lv.{sim_lvl} + {sim_gold}G (已达标)"),
                    )
                } else {
                    let mut xp_to_buy = (req_xp - sim_cur_xp).max(0);
                    for l in (sim_lvl + 1)..desired_milestone {
                        xp_to_buy += kb.level_xp_threshold(l + 1);
                    }
                    let mut cost_g = xp_dyn.gold_to_buy_xp(xp_to_buy);
                    if factors.birthday_present_rebate {
                        for l in (sim_lvl + 1)..=desired_milestone {
                            let gift_tier = (l as i32 - 4).clamp(1, 5);
                            cost_g -= 1 + gift_tier * 2;
                        }
                    }
                    let rem_g = sim_gold - cost_g.max(0);
                    let badge = if rem_g >= 0 {
                        format!("Lv.{desired_milestone} + {rem_g}G (买XP花{}G)", cost_g.max(0))
                    } else {
                        format!("升Lv.{desired_milestone}还差{}G", -rem_g)
                    };
                    (desired_milestone, rem_g, badge)
                };

                let can_stabilize_roll = expected_stabilize_gold > 0
                    && level_up_target >= 6
                    && gold_after_level_up >= expected_stabilize_gold;

                // ============== 递推本回合战斗 + 回合结束利息 + 下一回合开局结算 ==============
                let mut breakdown_parts = Vec::new();
                let mut gold_during_combat = sim_gold;
                let mut extra_xp_this_turn = 0i32;

                if is_pve {
                    // 野怪回合铁律：冻结连胜/连败层数不变，战利品法球爆金
                    let [orb_min, orb_exp, orb_max] =
                        econ_rules.pve_orb_gold_triple(st).unwrap_or([2, 4, 10]);
                    gold_during_combat += orb_exp;
                    sim_min_delta += orb_min - orb_exp;
                    sim_max_delta += orb_max - orb_exp;
                    breakdown_parts.push(format!("野怪球~{orb_exp}G({orb_min}~{orb_max}G)"));
                } else {
                    // PVP 战斗胜负判定：在实况模式 (CurrentMomentum) 下直接由当前场面真实战力胜率驱动！
                    let won_pvp = match sc {
                        StreakScenario::PreserveWinStreak => true,
                        StreakScenario::PreserveLossStreak => false,
                        StreakScenario::PingPongAlternating => offset % 2 == 0,
                        StreakScenario::CurrentMomentum => {
                            if has_real_board_signal {
                                if board_win_prob_pct >= 62.0 {
                                    true
                                } else if board_win_prob_pct <= 38.0 {
                                    // 场面明显偏弱：2~3 阶段按连败补偿推演，进入 4 阶段大搜启动后转胜
                                    stage_major >= 4 && offset >= 2
                                } else if sim_streak >= 3 && board_win_prob_pct >= 48.0 {
                                    true
                                } else if sim_streak <= -2 && board_win_prob_pct <= 52.0 {
                                    stage_major >= 4
                                } else {
                                    offset % 2 == 0
                                }
                            } else if sim_streak > 0 {
                                true
                            } else if sim_streak < 0 {
                                // 连败态势默认推演控败至 3-7，4阶段启动转胜
                                stage_major >= 4
                            } else {
                                offset % 2 == 0
                            }
                        }
                    };

                    if won_pvp {
                        // 核心细节：PVP 获胜在战斗结束瞬间立刻获得 +1G 胜场金（先于整十利息结算，29G 赢球即跨 30G！）
                        gold_during_combat += econ_rules.pvp_win_coin;
                        sim_streak = if sim_streak > 0 { sim_streak + 1 } else { 1 };
                        breakdown_parts.push(format!("胜+{}G", econ_rules.pvp_win_coin));
                        if factors.win_only_xp > 0 {
                            extra_xp_this_turn += factors.win_only_xp;
                        }
                    } else {
                        sim_streak = if sim_streak < 0 { sim_streak - 1 } else { -1 };
                        if factors.per_loss_aug_gold > 0 {
                            gold_during_combat += factors.per_loss_aug_gold;
                            breakdown_parts.push(format!("败补+{}G", factors.per_loss_aug_gold));
                        }
                    }

                    // 打钱神器 / 打钱弈子 / 收菜羁绊期望收益
                    if factors.expected_extra_gold_per_round > 0.0 {
                        frac_gold_acc += factors.expected_extra_gold_per_round;
                        let whole_g = frac_gold_acc.floor() as i32;
                        frac_gold_acc -= whole_g as f32;
                        gold_during_combat += whole_g;
                        sim_min_delta -= whole_g;
                        sim_max_delta += (factors.max_extra_gold_per_round - whole_g).max(0);
                        breakdown_parts.push(format!("打钱~{:.1}G", factors.expected_extra_gold_per_round));
                    }
                }

                // 回合结束结算整十利息（基于含 PVP 胜场 +1G 后的实时存款！）
                let interest_earned = if factors.disable_interest || stage_major == 1 && st == "1-2" {
                    0
                } else {
                    (gold_during_combat / 10).clamp(0, factors.max_interest)
                };
                stored_interest_for_3_3 += interest_earned;
                if interest_earned > 0 {
                    breakdown_parts.push(format!("利息+{interest_earned}G"));
                }

                // 下一回合开局发放：基础工资 + 连胜/连败阶梯赏金（野怪回合若配置 pve_preserves_and_pays_streak 同样照发！）
                let next_stage = ALL_COMBAT_STAGES.get(start_idx + offset + 1).copied().unwrap_or("6-5");
                let next_major = next_stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(6);
                let passive_base = match next_stage {
                    "1-2" | "1-3" => 2,
                    "1-4" => 3,
                    _ => 5,
                };
                breakdown_parts.insert(0, format!("基础+{passive_base}G"));

                let pays_streak = !is_pve || (econ_rules.pve_preserves_and_pays_streak && stage_major >= 2);
                let streak_bonus = if pays_streak && stage_major >= 2 {
                    econ_rules.streak_bonus_for(sim_streak)
                } else {
                    0
                };
                if streak_bonus > 0 {
                    let s_lbl = if sim_streak > 0 {
                        format!("{}连胜+{streak_bonus}G", sim_streak)
                    } else {
                        format!("{}连败+{streak_bonus}G", sim_streak.abs())
                    };
                    breakdown_parts.push(s_lbl);
                }

                let mut next_aug_gold = factors.per_round_aug_gold;
                if next_stage.ends_with("-1") && next_major > stage_major && factors.per_stage_start_gold > 0 {
                    next_aug_gold += factors.per_stage_start_gold;
                }
                if next_stage == "3-3"
                    && let Some(cg_pct) = factors.capital_gains_pct_3_3
                {
                    let burst = stored_interest_for_3_3 * cg_pct / 100;
                    next_aug_gold += burst;
                    breakdown_parts.push(format!("3-3资本利得+{burst}G"));
                }
                if next_aug_gold > 0 {
                    breakdown_parts.push(format!("海克斯+{next_aug_gold}G"));
                }

                let next_gold = gold_during_combat + interest_earned + passive_base + streak_bonus + next_aug_gold;

                // 自然经验推进（基础被动XP + 风女奇遇 + 海克斯被动XP + 巴德/迦娜/3真伤产XP + 阶段初爆发XP）
                frac_xp_acc += factors.expected_extra_xp_per_round;
                let whole_extra_xp = frac_xp_acc.floor() as i32;
                frac_xp_acc -= whole_extra_xp as f32;
                let stage_cross_xp = if next_stage.ends_with("-1") && next_major > stage_major {
                    xp_dyn.stage_start_bonus_xp
                } else {
                    0
                };
                let total_xp_gain = xp_dyn.passive_xp_per_round + whole_extra_xp + extra_xp_this_turn + stage_cross_xp;

                let mut next_lvl = sim_lvl;
                let mut next_cur_xp = sim_cur_xp + total_xp_gain;
                while next_lvl < max_lvl {
                    let threshold = kb.level_xp_threshold(next_lvl + 1);
                    if next_cur_xp >= threshold {
                        next_cur_xp -= threshold;
                        next_lvl += 1;
                    } else {
                        break;
                    }
                }
                if next_lvl >= max_lvl {
                    next_cur_xp = 0;
                }

                let band_low = (sim_gold + sim_min_delta).max(0);
                let band_high = (sim_gold + sim_max_delta).max(sim_gold);

                rows.push(StageEconProjectionRow {
                    stage: st.to_string(),
                    is_pve,
                    passes_carousel,
                    streak_at_turn: turn_entry_streak,
                    natural_level: sim_lvl,
                    natural_cur_xp: sim_cur_xp,
                    natural_req_xp: req_xp,
                    natural_gold: sim_gold,
                    natural_gold_band: (band_low, band_high),
                    natural_badge,
                    level_up_target,
                    gold_after_level_up,
                    level_up_badge,
                    can_stabilize_roll,
                    next_income_breakdown: breakdown_parts.join(" "),
                });

                sim_gold = next_gold;
                sim_lvl = next_lvl;
                sim_cur_xp = next_cur_xp;
            }
            rows
        };

        let mut rows = simulate_path(scenario);
        // 修正每行记录进入该回合备战期时的真实前置连胜数
        if let Some(first) = rows.first_mut() {
            first.streak_at_turn = init_streak;
        }

        // 计算一胜一负断连到 4-2 相对于保连路线的经济亏损额
        let win_rows = simulate_path(StreakScenario::PreserveWinStreak);
        let ping_rows = simulate_path(StreakScenario::PingPongAlternating);
        let win_4_2 = win_rows
            .iter()
            .find(|r| r.stage == "4-2")
            .map(|r| r.natural_gold)
            .unwrap_or(0);
        let ping_4_2 = ping_rows
            .iter()
            .find(|r| r.stage == "4-2")
            .map(|r| r.natural_gold)
            .unwrap_or(0);
        let ping_pong_loss_by_4_2 = (win_4_2 - ping_4_2).max(0);

        let cur_bonus = econ_rules.streak_bonus_for(init_streak);
        let streak_badge = if init_streak > 0 {
            format!(
                "🔥 {}连胜 (回合+{}G · 赢PVP另+{}G)",
                init_streak, cur_bonus, econ_rules.pvp_win_coin
            )
        } else if init_streak < 0 {
            format!("❄️ {}连败 (回合+{}G补偿)", init_streak.abs(), cur_bonus)
        } else {
            "⚪ 0连 (尚未建立连胜/连败加成)".to_string()
        };

        // 生成连胜/连败与底仓关键战术警示
        let streak_tactical_alert = if (cur_stage == "2-5" || cur_stage == "2-6" || cur_stage == "3-6")
            && init_streak <= -3
        {
            let next_pve = if cur_stage.starts_with('2') { "2-7 石甲虫" } else { "3-7 暗影狼" };
            Some(format!(
                "❄️ 连败进野怪黄金铁律：当前已 {} 连败！务必控住站位别误赢弱旅，保住 {}+ 连败进【{next_pve}】野怪回合不掉血白领双份连败赏金（断连直接血亏 ~6G）！",
                init_streak.abs(),
                init_streak.abs() + 1
            ))
        } else if (cur_stage == "2-5" || cur_stage == "2-6" || cur_stage == "3-6") && init_streak >= 3 {
            let next_pve = if cur_stage.starts_with('2') { "2-7 石甲虫" } else { "3-7 暗影狼" };
            Some(format!(
                "🔥 保连胜进野怪窗口：当前已 {} 连胜！若本轮合装/无损提人口能稳赢，保高连胜进【{next_pve}】可额外白领一轮高额连胜赏金！",
                init_streak
            ))
        } else if !factors.disable_interest
            && board.gold < factors.interest_cap_gold
            && board.gold % 10 == 9
            && !Self::is_pve_stage(cur_stage)
        {
            let next_t = ((board.gold / 10) + 1) * 10;
            Some(format!(
                "💡 尾数 9G 跨档细节：当前 {}G，本场 PVP 只要获胜立刻到账 +1G 胜场金跨上 {next_t}G 线，当回合直接多吃 +1G 利息！",
                board.gold
            ))
        } else if factors.recommended_gold_floor > 0 && board.gold >= factors.recommended_gold_floor {
            Some(format!(
                "🪙 生财机制底仓锁金：当前生效机制要求存款不低于 {}G 以吃满攻速/名望/免费刷新收益！",
                factors.recommended_gold_floor
            ))
        } else if ping_pong_loss_by_4_2 >= 10 && cur_stage < "4-1" && init_streak.abs() <= 1 {
            Some(format!(
                "⚠️ 防一胜一负陷阱：一胜一负断连打到 4-2 预计比稳定连胜/精致连败少拿 ~{ping_pong_loss_by_4_2}G！前期请果断定调提质量争连胜或空城控连败。"
            ))
        } else {
            None
        };

        let current_snapshot_badge = rows
            .first()
            .map(|r| format!("{} · {}", r.stage, r.natural_badge))
            .unwrap_or_else(|| format!("Lv.{} + {}G", board.level, board.gold));

        // 挑选最具决策价值的 4 个里程碑节点压缩为 HUD 一行速查链（全部以 `Lv.人口+经济G` 呈现）
        let key_stages = ["2-5", "2-7", "3-2", "3-5", "4-1", "4-2", "5-1", "5-2", "6-1"];
        let mut chain_nodes = Vec::new();
        if let Some(r0) = rows.first() {
            chain_nodes.push(format!("现{}: Lv.{}+{}G", r0.stage, r0.natural_level, r0.natural_gold));
        }
        for r in rows.iter().skip(1) {
            if chain_nodes.len() >= 4 {
                break;
            }
            if key_stages.contains(&r.stage.as_str()) || r.can_stabilize_roll {
                if matches!(r.stage.as_str(), "3-2" | "3-5" | "4-1" | "4-2" | "5-1" | "5-2")
                    && r.level_up_target > r.natural_level
                    && r.gold_after_level_up >= 0
                {
                    let flag = if r.can_stabilize_roll { "🟢" } else { "" };
                    chain_nodes.push(format!(
                        "{}拉{}: Lv.{}+{}G{flag}",
                        r.stage, r.level_up_target, r.level_up_target, r.gold_after_level_up
                    ));
                } else {
                    chain_nodes.push(format!("{}: Lv.{}+{}G", r.stage, r.natural_level, r.natural_gold));
                }
            }
        }
        if chain_nodes.len() < 3 {
            for r in rows.iter().skip(1).take(3) {
                let item = format!("{}: Lv.{}+{}G", r.stage, r.natural_level, r.natural_gold);
                if !chain_nodes.contains(&item) {
                    chain_nodes.push(item);
                }
            }
        }
        let hud_compact_chain = chain_nodes.join(" ➔ ");
        let survival = matchup.survival;
        let board_outcome_forecast = if !has_real_board_signal {
            if init_streak >= 2 {
                format!("🔥 实测{}连胜势头 · 按保连胜经济推演", init_streak)
            } else if init_streak <= -2 {
                format!("❄️ 实测{}连败势头 · 按控连败至启动级推演", init_streak.abs())
            } else {
                "⚖️ 标准开局 · 按常规均衡经济推演".to_string()
            }
        } else if board_win_prob_pct >= 62.0 {
            format!("🟢 场面强势 (预估胜率 {board_win_prob_pct:.0}%) · 按连胜经济推演")
        } else if board_win_prob_pct <= 38.0 {
            format!("❄️ 场面偏弱 (预估胜率 {board_win_prob_pct:.0}%) · 按控连败补偿推演")
        } else {
            format!("⚖️ 场面均势摇摆 (预估胜率 {board_win_prob_pct:.0}%) · 按保守经济推演")
        };

        let auto_level_plan = Self::build_auto_level_plan_with_hint(
            kb,
            board,
            &xp_dyn,
            &factors,
            &rows,
            &survival,
            expected_stabilize_gold,
            carry_hint,
        );

        RealtimeEconTimelineReport {
            current_snapshot_badge,
            streak_badge,
            board_win_prob_pct,
            board_outcome_forecast,
            streak_tactical_alert,
            hud_compact_chain,
            ping_pong_loss_by_4_2,
            factors,
            rows,
            auto_level_plan,
            survival,
        }
    }

    /// 全自动求解本回合 F 键精确指令、后续三级上人口最优里程碑路线图及《羁绊天梯》/【史密奇】多羁绊解锁专项规划
    #[allow(clippy::too_many_arguments)]
    pub fn build_auto_level_plan_with_hint(
        kb: &KnowledgeBase,
        board: &BoardState,
        xp_dyn: &EffectiveXpDynamics,
        factors: &ActiveEconomyFactors,
        rows: &[StageEconProjectionRow],
        survival: &SurvivalToleranceReport,
        expected_stabilize_gold: i32,
        carry_hint: Option<(&str, u8)>,
    ) -> AutoLevelPlanReport {
        let max_lvl = xp_dyn.max_level;
        let cur_lvl = board.level.clamp(2, max_lvl);
        let cur_stage = if board.stage == "1-1" || board.stage.trim().is_empty() {
            "2-1"
        } else {
            board.stage.trim()
        };
        let cur_req_xp = if cur_lvl < max_lvl {
            kb.level_xp_threshold(cur_lvl + 1)
        } else {
            0
        };
        let cur_rem_xp = if cur_lvl >= max_lvl {
            0
        } else if board.xp_to_next_level_gold > 0 {
            board.xp_to_next_level_gold.min(cur_req_xp)
        } else {
            cur_req_xp
        };

        // 1. 自动识别是否处于《羁绊天梯》或 7 费多羁绊解锁（如【史密奇】Lv.9 + 9 非单人羁绊）路线
        let has_trait_ladder = board
            .active_augments
            .iter()
            .any(|a| a.contains("羁绊天梯") || a.contains("羁绊追踪"))
            || board.active_special_quest.contains("羁绊天梯");

        let mut unlock_7_target: Option<(String, u8, u8)> = None;
        for (cname, rule) in &kb.season_rules.seven_cost_unlocks {
            if rule.non_unique_traits_required >= 7 && !board.unlocked_7_costs.contains(cname) {
                let explicit_hit = board.target_three_star == *cname
                    || board.active_special_quest.contains(cname)
                    || board.base_intent.target_carry.as_deref() == Some(cname.as_str())
                    || board
                        .base_intent
                        .target_trait
                        .as_deref()
                        .is_some_and(|t| rule.traits.iter().any(|rt| rt == t))
                    || (has_trait_ladder && cur_lvl >= 7);
                if explicit_hit {
                    unlock_7_target = Some((
                        cname.clone(),
                        rule.min_level.max(8),
                        rule.non_unique_traits_required,
                    ));
                    break;
                }
            }
        }

        // 2. 自动推导当前主线主 C 费级（决定是低费卡概率慢D、3费Lv.7慢D、4费Lv.8锁血还是速冲Lv.9）
        let mut primary_carry_cost: u8 = 4;
        let mut primary_carry_name = String::new();
        if let Some(c_intent) = &board.base_intent.target_carry
            && let Some(ch) = kb.get_champion(c_intent)
        {
            primary_carry_cost = ch.cost;
            primary_carry_name = ch.name.clone();
        } else if let Some(tr_intent) = &board.base_intent.target_trait {
            if let Some(best_c) = kb
                .champions
                .iter()
                .filter(|c| c.cost <= 5 && c.traits.contains(tr_intent))
                .max_by_key(|c| (c.cost == 4, c.cost))
            {
                primary_carry_cost = best_c.cost;
                primary_carry_name = best_c.name.clone();
            }
        } else if let Some((hint_name, hint_cost)) = carry_hint {
            primary_carry_cost = hint_cost.clamp(1, 5);
            primary_carry_name = hint_name.to_string();
        } else if let Some(designated) = board
            .ally_units
            .iter()
            .find(|u| u.is_designated_carry || u.items.len() >= 2)
            && let Some(ch) = kb.get_champion(&designated.name)
        {
            primary_carry_cost = ch.cost;
            primary_carry_name = ch.name.clone();
        }

        // 2.5 针对 7 费高人口解锁路线（如【史密奇】Lv.9 + 9 非单人羁绊）执行 8/9 人口血量容错与场面战力门禁评估！
        let mut locked_board_pillars: Vec<String> = board
            .ally_units
            .iter()
            .filter(|u| {
                let c = kb.get_champion(&u.name).map(|x| x.cost).unwrap_or(1);
                (u.star >= 2 && c >= 3) || u.items.len() >= 2 || u.is_designated_carry
            })
            .map(|u| u.name.clone())
            .collect();
        locked_board_pillars.dedup();

        let two_star_high_cost_cnt = board
            .ally_units
            .iter()
            .filter(|u| u.star >= 2 && kb.get_champion(&u.name).map(|x| x.cost).unwrap_or(1) >= 4)
            .count();

        let (is_critical_abort_9, needs_deep_lv8_stabilize) =
            if let Some((_, req_l, _)) = &unlock_7_target {
                let cur_xp_in_lvl = (cur_req_xp - cur_rem_xp).max(0);
                let direct_cost_to_9 =
                    Self::cost_to_reach_target_level(kb, xp_dyn, cur_lvl, cur_xp_in_lvl, *req_l);
                let abort = cur_lvl < *req_l
                    && (survival.tier == SurvivalUrgencyTier::LastStandAllIn
                        || (survival.tier == SurvivalUrgencyTier::Emergency && cur_lvl >= 8)
                        || board.hp <= 26)
                    && board.gold < direct_cost_to_9 + 20;
                let need_deep_8 = !abort
                    && cur_lvl < *req_l
                    && (survival.tier != SurvivalUrgencyTier::Healthy
                        || board.hp < 55
                        || board.recent_hp_drop() >= 18
                        || (two_star_high_cost_cnt < 2 && cur_stage >= "4-1"));
                (abort, need_deep_8)
            } else {
                (false, false)
            };

        let is_fast9_econ = (unlock_7_target.is_some() && !is_critical_abort_9 && !needs_deep_lv8_stabilize)
            || xp_dyn.is_accelerated()
            || factors.max_interest >= 7
            || (board.streak_count >= 4 && board.gold >= 36);

        let pace_archetype_label = if let Some((ref u7_name, req_l, req_t)) = unlock_7_target {
            if is_critical_abort_9 {
                format!(
                    "🔴 残血禁冲Lv.{req_l}止损 (现{}HP容错不足2波 · 放弃强凑【{u7_name}】留Lv.8梭哈全二星保命)",
                    board.hp
                )
            } else if needs_deep_lv8_stabilize {
                format!(
                    "🟠 【{u7_name}】稳血优先节奏 (Lv.8先花~30G搜2★双核+战士装打工锁血 ➔ 5阶段安全上Lv.{req_l})"
                )
            } else {
                format!("🟢 顺风速冲 Lv.{req_l} 凑 {req_t} 非单人羁绊高战力解锁【{u7_name}】规划")
            }
        } else if has_trait_ladder {
            "🧬《羁绊天梯》PVP 逐阶快闪兑奖 + 纹章转九五规划".to_string()
        } else if primary_carry_cost <= 2 {
            let peak_l = Self::optimal_roll_level(kb, primary_carry_cost);
            format!(
                "🎲 {}费赌三星节奏 (卡 Lv.{peak_l} 概率峰值 50G 慢D成 3★ 后再补人口)",
                primary_carry_cost
            )
        } else if primary_carry_cost == 3 {
            "⚡ 3费主C节奏 (3-2升Lv.6 ➔ 3-5/4-1升Lv.7 卡50G慢D三星 ➔ 5-1升Lv.8)".to_string()
        } else if is_fast9_econ {
            "🚀 高经济/经验加速 Fast-8/9 节奏 (4-1/4-2升Lv.8稳血 ➔ 5-1/5-2直冲Lv.9封顶)".to_string()
        } else {
            "⚖️ 主流4费运营节奏 (2-5升Lv.5 ➔ 3-2升Lv.6 ➔ 3-5/4-1升Lv.7 ➔ 4-2升Lv.8大搜锁血)".to_string()
        };

        let total_xp_per_turn = xp_dyn.passive_xp_per_round as f32 + factors.expected_extra_xp_per_round;
        let total_extra_g = factors.per_round_aug_gold as f32 + factors.expected_extra_gold_per_round;
        let auto_sensing_summary = format!(
            "📡 屏幕实时自动感知：每轮自然 +{total_xp_per_turn:.1}XP · 买经验 {}G={}XP · 利息上限 {}G({}G满息) · 额外产金 +{total_extra_g:.1}G/轮",
            xp_dyn.buy_gold_cost,
            xp_dyn.buy_xp_gain,
            factors.max_interest,
            factors.interest_cap_gold
        );

        // 3. 构建《羁绊天梯》或【史密奇】战力加权多羁绊拼图、8人口打工核 & 9人口 1★ 真空期护航规划
        let special_trait_unlock_plan = if unlock_7_target.is_some() || has_trait_ladder {
            let mut owned_names: Vec<String> = board.ally_units.iter().map(|u| u.name.clone()).collect();
            for b in &board.bench_units {
                if !owned_names.contains(b) {
                    owned_names.push(b.clone());
                }
            }
            for k in board.tracked_purchased_units.keys() {
                if !owned_names.contains(k) {
                    owned_names.push(k.clone());
                }
            }

            if let Some((u7_name, req_lvl, req_traits)) = &unlock_7_target {
                let trio = kb.recommend_lv8_stabilization_trio_for_7cost(u7_name);
                let (holder_name, bis_items, ranged_4c, tank_4c) = trio.unwrap_or_else(|| {
                    (
                        "永恩".to_string(),
                        vec![
                            "饮血剑".to_string(),
                            "斯特拉克的挑战护手".to_string(),
                            "泰坦的坚决".to_string(),
                        ],
                        "烬".to_string(),
                        "锤石".to_string(),
                    )
                });

                // 硬锁场上已有带装/2★主力；若尚在过渡期则以 8 人口锁血三支柱作为高战力底盘种子，拒绝全 1 费空心脆皮阵！
                let mut effective_pillars = locked_board_pillars.clone();
                for seed in [&tank_4c, &ranged_4c, &holder_name] {
                    if effective_pillars.len() < 3 && !effective_pillars.contains(seed) {
                        effective_pillars.push(seed.clone());
                    }
                }

                let puzzle = kb.solve_combat_weighted_trait_puzzle(
                    &effective_pillars,
                    &owned_names,
                    &board.active_traits,
                    &board.match_dynamic_traits,
                    (*req_lvl as usize).max(9),
                    *req_traits as usize,
                );
                let pre_hold_units: Vec<String> = puzzle
                    .missing_low_cost_fillers
                    .iter()
                    .filter(|(_, cost, _)| *cost <= 3)
                    .take(4)
                    .map(|(n, _, _)| n.clone())
                    .collect();
                let pre_hold_badges: Vec<String> = puzzle
                    .missing_low_cost_fillers
                    .iter()
                    .filter(|(_, cost, _)| *cost <= 3)
                    .take(4)
                    .map(|(n, cost, trs)| format!("{n}({cost}费·{})", trs.join("/")))
                    .collect();
                let roster_str = puzzle
                    .solved_roster
                    .iter()
                    .map(|(n, c)| format!("{n}({c}G)"))
                    .collect::<Vec<_>>()
                    .join(" + ");

                // 优先探测 4-7 野怪回合能否无伤拉 9 解锁（0 掉血风险！），否则选取升后余钱充足的 5 阶段回合
                let reserve_needed = if needs_deep_lv8_stabilize { 42 } else { 14 };
                let trig_stage = rows
                    .iter()
                    .find(|r| {
                        r.stage.as_str() >= "4-7"
                            && Self::cost_to_reach_target_level(
                                kb,
                                xp_dyn,
                                r.natural_level,
                                r.natural_cur_xp,
                                *req_lvl,
                            ) <= r.natural_gold - reserve_needed
                    })
                    .map(|r| r.stage.clone())
                    .unwrap_or_else(|| {
                        if needs_deep_lv8_stabilize {
                            "5-3".to_string()
                        } else {
                            "5-1".to_string()
                        }
                    });

                let ladder_synergy_note = if has_trait_ladder {
                    "（💡 天梯纹章红利：每多 1 枚非重复激活纹章，Lv.9 解锁即可少占 1 个挂件位、多上 1 张二星高费强卡！）"
                } else {
                    ""
                };

                let mut steps = Vec::new();
                if is_critical_abort_9 {
                    steps.push(format!(
                        "🚨【残血一票否决硬冲 Lv.{req_lvl}】：当前仅 {}HP（不足 2 波容错）！强行存钱拉 9 摆拼图且次轮仅 1★【{u7_name}】极易当场暴毙出局；请立即放弃解锁执念，留在 Lv.8 搜光金币把【{tank_4c} + {ranged_4c} + {holder_name}】全部追到 2★ 保前四！",
                        board.hp
                    ));
                } else {
                    steps.push(format!(
                        "①【8人口防战力不足 · 双核托底+战士装打工】：4阶段严禁空留战士装或一星烂阵贪9！在 Lv.8 必须先用【{holder_name}】穿【{}】打工，搭配【2★{tank_4c}(主坦) + 2★{ranged_4c}(远程主C)】稳住场面战力（升级途顺手留 [{}] 放备战席）{ladder_synergy_note}",
                        bis_items.join("+"),
                        if pre_hold_badges.is_empty() {
                            "体系低费桥梁已齐".to_string()
                        } else {
                            pre_hold_badges.join("、")
                        }
                    ));
                    let pve_hint = if trig_stage == "4-7" {
                        "（✨ 4-7 锋喙鸟野怪回合拉 9 摆齐 9 羁绊可实现 0 掉血风险无伤解锁，5-1 首刷直拿史密奇！）"
                    } else {
                        "（保留场上 2★ 主坦与 2★ 远程主 C 绝不下场，边保正面战力边解锁，拒绝全摆 1 费脆皮白给！）"
                    };
                    steps.push(format!(
                        "②【预计 {trig_stage} 升 Lv.{req_lvl} 高战力不断崖解锁】{pve_hint} ➔ 次轮首刷保底必出 1★【{u7_name}】（预留 ≥7G 购买）。"
                    ));
                    steps.push(format!(
                        "③【9人口 1★{u7_name} 战力真空期护航】：刚拿到的 1★【{u7_name}】(仅1300HP近战)单核扛不住 5 阶段正面集火！将【{holder_name}】装备扒给它后，务必把 1★【{u7_name}】放在 2★【{tank_4c}】侧后方第二排切入，靠后排 2★【{ranged_4c}】压血线掩护其叠满泰坦并放满 15 节拍爆新纹章，D 出 2★【{u7_name}】(2340HP)后再顶前排主宰比赛！"
                    ));
                }

                Some(TraitLadderOrUnlockPlan {
                    mode_title: if is_critical_abort_9 {
                        format!("🚨 残血防暴毙拦截：暂停冲 Lv.{req_lvl}【{u7_name}】，优先 Lv.8 全二星保命")
                    } else {
                        format!(
                            "👑 7费【{u7_name}】8/9人口防崩盘高战力解锁规划（Lv.8 双核+{holder_name}打工 ➔ Lv.{req_lvl} 凑 {req_traits} 羁绊）"
                        )
                    },
                    current_non_unique_count: puzzle.current_active_non_unique.len(),
                    current_non_unique_list: puzzle.current_active_non_unique.clone(),
                    target_level: *req_lvl,
                    target_trait_count: (*req_traits as usize).max(puzzle.solved_active_traits.len()),
                    recommended_trigger_stage: trig_stage,
                    pre_hold_low_cost_units: if is_critical_abort_9 {
                        Vec::new()
                    } else {
                        pre_hold_units
                    },
                    pre_hold_detail_badges: pre_hold_badges,
                    flash_roster_summary: format!(
                        "Lv.{req_lvl} 高战力保双核解锁底盘（共激活 {} 个非单人羁绊 [{}]）：{}",
                        puzzle.solved_active_traits.len(),
                        puzzle.solved_active_traits.join("/"),
                        roster_str
                    ),
                    execution_steps: steps,
                })
            } else {
                // 纯《羁绊天梯》递进式 PVP 兑奖规划
                let cur_nu = kb.count_active_non_unique_traits(
                    &board.active_traits,
                    &owned_names,
                    &board.match_dynamic_traits,
                );
                let cur_cnt = cur_nu.len();
                let next_goal_traits = match cur_cnt {
                    0 | 1 => 2,
                    2 | 3 => 4,
                    4 | 5 => 6,
                    6 => 7,
                    7 => 8,
                    _ => (cur_cnt + 1).min(10),
                };
                let solve_lvl = if next_goal_traits <= 6 {
                    cur_lvl.max(6)
                } else if next_goal_traits <= 8 {
                    cur_lvl.max(7)
                } else {
                    cur_lvl.max(8)
                };
                let puzzle = kb.solve_non_unique_trait_puzzle(
                    &owned_names,
                    &board.active_traits,
                    &board.match_dynamic_traits,
                    solve_lvl as usize,
                );
                let pre_hold_units: Vec<String> = puzzle
                    .missing_low_cost_fillers
                    .iter()
                    .filter(|(_, cost, _)| *cost <= 3)
                    .take(4)
                    .map(|(n, _, _)| n.clone())
                    .collect();
                let pre_hold_badges: Vec<String> = puzzle
                    .missing_low_cost_fillers
                    .iter()
                    .take(5)
                    .map(|(n, cost, trs)| format!("{n}({cost}费·{})", trs.join("/")))
                    .collect();
                let trig_stage = rows
                    .iter()
                    .find(|r| !r.is_pve && r.natural_level.max(cur_lvl) + 1 >= solve_lvl)
                    .map(|r| r.stage.clone())
                    .unwrap_or_else(|| cur_stage.to_string());
                let roster_str = puzzle
                    .solved_roster
                    .iter()
                    .map(|(n, c)| format!("{n}({c}G)"))
                    .collect::<Vec<_>>()
                    .join(" + ");

                Some(TraitLadderOrUnlockPlan {
                    mode_title: format!(
                        "🧬《羁绊天梯》PVP 递进兑奖规划（当前已激活 {cur_cnt} 非单人羁绊 ➔ 下一阶冲 {}+ 羁绊）",
                        next_goal_traits.max(puzzle.solved_active_traits.len().min(next_goal_traits + 1))
                    ),
                    current_non_unique_count: cur_cnt,
                    current_non_unique_list: cur_nu,
                    target_level: solve_lvl,
                    target_trait_count: puzzle.solved_active_traits.len().max(next_goal_traits),
                    recommended_trigger_stage: trig_stage.clone(),
                    pre_hold_low_cost_units: pre_hold_units,
                    pre_hold_detail_badges: pre_hold_badges.clone(),
                    flash_roster_summary: format!(
                        "Lv.{solve_lvl} 快闪冲阶摆法（一举点亮 {} 个非单人羁绊 [{}]）：{}",
                        puzzle.solved_active_traits.len(),
                        puzzle.solved_active_traits.join("/"),
                        roster_str
                    ),
                    execution_steps: vec![
                        "①【PVP 回合硬性铁律】：《羁绊天梯》仅在【玩家对战 (PVP) 回合】生效！2-7 / 3-7 / 4-7 野怪回合千万别拆主阵摆拼图（野怪不结算天梯且浪费整十利息）！".to_string(),
                        format!(
                            "②【低成本三羁绊工具卡预留】：商店遇到 [{}] 顺手留在备战席，在刚升 Lv.{solve_lvl} 的 PVP 回合（推荐 {trig_stage}）摆上去打 1 场直接领高阶纹章/金币大奖，下回合立刻换回二星主力锁血！",
                            if pre_hold_badges.is_empty() {
                                "当前手头拼图已充足".to_string()
                            } else {
                                pre_hold_badges.join("、")
                            }
                        ),
                        "③【后期直通 7 费史密奇】：天梯产出的多枚随机纹章在 Lv.9 可轻松凑满 9+ 非单人羁绊顺势解锁 7 费【史密奇】与【爵士乐】九五封顶！".to_string(),
                    ],
                })
            }
        } else {
            None
        };

        // 4. 求解后续连续三级上人口里程碑（精确计入前序买经验带来的累计 XP 推进与合理搜牌留存！）
        let mut milestones = Vec::new();
        let mut cumulative_bought_xp = 0i32;
        let mut cumulative_spent_gold = 0i32;
        let mut last_chosen_idx = 0usize;
        let reroll_peak_lvl = if primary_carry_cost <= 3 && unlock_7_target.is_none() {
            Some(Self::optimal_roll_level(kb, primary_carry_cost))
        } else {
            None
        };

        for target_lvl in (cur_lvl + 1)..=max_lvl {
            if milestones.len() >= 3 || last_chosen_idx >= rows.len() {
                break;
            }
            // 残血防暴毙硬护栏：若当前已触发残血禁冲 9 止损（HP<=26 容错不足 2 波），在规划至 Lv.8 后直接截断，绝不诱导玩家存钱冲 Lv.9 送死！
            if is_critical_abort_9 && target_lvl >= 9 {
                break;
            }

            // 计算在某一行 row 处（叠加上前序里程碑已购买的经验与已花费的金币后）升到 target_lvl 需要补多少 XP、花多少 G、剩多少 G
            let eval_row_at = |r: &StageEconProjectionRow, extra_xp: i32, spent_g: i32| -> (i32, i32, i32) {
                let mut adj_lvl = r.natural_level;
                let mut adj_xp = r.natural_cur_xp + extra_xp;
                while adj_lvl < max_lvl {
                    let th = kb.level_xp_threshold(adj_lvl + 1);
                    if adj_xp >= th {
                        adj_xp -= th;
                        adj_lvl += 1;
                    } else {
                        break;
                    }
                }
                let xp_def = Self::xp_deficit_to_level(kb, adj_lvl, adj_xp, target_lvl);
                let press_f = if xp_def <= 0 {
                    0
                } else {
                    (xp_def + xp_dyn.buy_xp_gain - 1) / xp_dyn.buy_xp_gain
                };
                let cost_g = press_f * xp_dyn.buy_gold_cost;
                // 粗略扣减前序花钱导致的复利衰减折合（保守按 1.15 倍计，当前回合不放大）
                let eff_prev_drag = if r.stage == cur_stage {
                    spent_g
                } else {
                    ((spent_g as f32) * 1.15).round() as i32
                };
                let rem_g = r.natural_gold - eff_prev_drag - cost_g;
                (xp_def, press_f, rem_g)
            };

            // 按目标等级设定候选评估窗口与最低搜牌/留存余钱标准
            let min_reserve = match target_lvl {
                4 => 0,
                5 => if board.streak_count <= -2 { 20 } else { 4 },
                6 => if reroll_peak_lvl == Some(5) { 38 } else { 14 },
                7 => if reroll_peak_lvl == Some(6) {
                    42
                } else if primary_carry_cost == 3 {
                    28
                } else {
                    18
                },
                8 => if board.hp <= 36 {
                    18
                } else if unlock_7_target.is_some() && !needs_deep_lv8_stabilize {
                    20
                } else {
                    expected_stabilize_gold.clamp(26, 36)
                },
                9 => if unlock_7_target.is_some() { 14 } else { 22 },
                _ => 25,
            };

            let earliest_preferred = match target_lvl {
                4 => "2-1",
                5 => if board.streak_count <= -2 { "2-7" } else { "2-5" },
                6 => if reroll_peak_lvl == Some(5) { "4-1" } else { "3-1" },
                7 => if reroll_peak_lvl == Some(6) { "4-2" } else { "3-5" },
                8 => "4-1",
                9 => if needs_deep_lv8_stabilize { "5-1" } else { "4-7" },
                _ => "5-5",
            };

            let mut chosen_opt: Option<(usize, i32, i32, i32)> = None;
            let mut rejected_early_note: Option<String> = None;

            for (idx, r) in rows.iter().enumerate().skip(last_chosen_idx) {
                if r.stage.as_str() < earliest_preferred {
                    continue;
                }
                // 仅《羁绊天梯》要求必须在 PVP 回合登场结算而跳过野怪回合；【史密奇】在顺风时反而优先利用 4-7 野怪回合 0 掉血风险无伤解锁！
                if has_trait_ladder
                    && !unlock_7_target.as_ref().is_some_and(|(_, l, _)| *l == target_lvl)
                    && r.is_pve
                    && idx + 1 < rows.len()
                {
                    continue;
                }
                let (xp_def, pf, rem_g) = eval_row_at(r, cumulative_bought_xp, cumulative_spent_gold);
                if rem_g >= min_reserve {
                    chosen_opt = Some((idx, xp_def, pf, rem_g));
                    break;
                } else if rem_g >= 0 && rejected_early_note.is_none() && target_lvl >= 7 {
                    rejected_early_note = Some(format!(
                        "对比：若在 {} 强拉 Lv.{target_lvl} 仅余 {rem_g}G（低于所需搜牌/过渡线 {min_reserve}G）",
                        r.stage
                    ));
                }
            }

            // 若 15 轮窗口内未达理想余钱线，退而选取最后一个余额 >= 0 的可行回合
            if chosen_opt.is_none() {
                for (idx, r) in rows.iter().enumerate().skip(last_chosen_idx) {
                    let (xp_def, pf, rem_g) = eval_row_at(r, cumulative_bought_xp, cumulative_spent_gold);
                    if rem_g >= 0 {
                        chosen_opt = Some((idx, xp_def, pf, rem_g));
                        break;
                    }
                }
            }

            let Some((c_idx, xp_def, press_f, after_g)) = chosen_opt else {
                break;
            };
            let chosen_row = &rows[c_idx];
            let spend_g = press_f * xp_dyn.buy_gold_cost;

            // 若在下一回合比当前选中回合多等 1 轮，附带直观的跨轮余钱对比说明
            let comparison_note = if let Some(rej) = rejected_early_note {
                format!(
                    "{rej}；蓄至 {} 自然多涨经验与利息，升后可得 Lv.{target_lvl} + {after_g}G 🟢",
                    chosen_row.stage
                )
            } else if c_idx + 1 < rows.len() {
                let next_r = &rows[c_idx + 1];
                let (_, _, next_rem_g) =
                    eval_row_at(next_r, cumulative_bought_xp, cumulative_spent_gold);
                format!(
                    "{} 拉升余 {after_g}G 已达标（若再延 1 轮至 {} 拉升则为 Lv.{target_lvl} + {next_rem_g}G）",
                    chosen_row.stage, next_r.stage
                )
            } else {
                format!("按实时经济曲线测算，{} 为最佳拉升节点", chosen_row.stage)
            };

            let (step_tag, post_tactic) = if unlock_7_target
                .as_ref()
                .is_some_and(|(_, req_l, _)| *req_l == target_lvl)
            {
                let (u7, _, req_t) = unlock_7_target.as_ref().unwrap();
                let pve_tag = if chosen_row.is_pve {
                    "✨ 野怪0掉血无伤解锁 · "
                } else {
                    "👑 高战力保双核解锁 · "
                };
                (
                    format!("{pve_tag}升 Lv.{target_lvl}"),
                    format!(
                        "锁死场上 2★主坦+2★远程主C 不下场凑满 ≥{req_t} 非单人羁绊 ➔ 次轮留 ≥7G 拿保底 1★【{u7}】(扒战士装给它并站主坦侧后第二排防秒杀，D到2★再顶前排)！"
                    ),
                )
            } else if reroll_peak_lvl == Some(target_lvl) {
                let c_label = if primary_carry_name.is_empty() {
                    format!("{primary_carry_cost}费核心")
                } else {
                    primary_carry_name.clone()
                };
                (
                    format!("🎲 黄金搜三星驻留级 · 升 Lv.{target_lvl}"),
                    format!(
                        "抵达 {}费最高刷新率({:.0}%)！升后严禁再按 F，卡 {}G 满息慢 D【{c_label}】三星锁血",
                        primary_carry_cost,
                        kb.get_shop_odd(target_lvl, primary_carry_cost) * 100.0,
                        factors.interest_cap_gold.max(50)
                    ),
                )
            } else if target_lvl == 8 && primary_carry_cost >= 4 {
                if let Some((ref u7_n, _, _)) = unlock_7_target {
                    let (holder_n, bis_n, rc_n, mt_n) = kb
                        .recommend_lv8_stabilization_trio_for_7cost(u7_n)
                        .unwrap_or_else(|| {
                            (
                                "永恩".into(),
                                vec!["饮血剑".into(), "血手".into(), "泰坦".into()],
                                "烬".into(),
                                "锤石".into(),
                            )
                        });
                    if is_critical_abort_9 {
                        (
                            "🔴 残血保命终极站 · 升 Lv.8".to_string(),
                            format!(
                                "当前血量危急禁冲 9！搜光金币追齐【2★{mt_n} + 2★{rc_n} + 2★{holder_n}】全力锁血保名次！"
                            ),
                        )
                    } else if needs_deep_lv8_stabilize {
                        (
                            "🟠 强制深度锁血站 · 升 Lv.8".to_string(),
                            format!(
                                "防4阶段战力不足暴毙：先花 ~{}G 搜出【2★{mt_n} + 2★{rc_n}】并用【{holder_n}】穿[{}]打工锁住血线，再存回 50G 上 9！",
                                expected_stabilize_gold.max(28),
                                bis_n.join("+")
                            ),
                        )
                    } else {
                        (
                            "🟢 顺风稳血跳板级 · 升 Lv.8".to_string(),
                            format!(
                                "血量健康！小 D ~18G 补二星前排并用【{holder_n}】穿战士装稳住压制力即存回 50G，速冲 Lv.9 解锁【{u7_n}】！"
                            ),
                        )
                    }
                } else {
                    let c_label = if primary_carry_name.is_empty() {
                        "4费主C + 主坦".to_string()
                    } else {
                        format!("2★{primary_carry_name} + 二星前排")
                    };
                    (
                        "🎯 核心锁血启动级 · 升 Lv.8".to_string(),
                        format!(
                            "启动大搜（锁血数学期望 ~{}G）找出【{c_label}】成型锁血，锁住后存回 50G 上 9",
                            expected_stabilize_gold
                        ),
                    )
                }
            } else if target_lvl >= 9 {
                (
                    format!("🏆 大成封顶级 · 升 Lv.{target_lvl}"),
                    "补齐 5 费二星橙卡上限（若经济充裕且无同行死卡，可评估卖挂件追三星 4/5/7 费）".to_string(),
                )
            } else if has_trait_ladder && target_lvl >= 6 {
                (
                    format!("🧬 天梯冲阶过渡级 · 升 Lv.{target_lvl}"),
                    "在 PVP 回合顺手挂上备战席三羁绊拼图快闪领一档《羁绊天梯》纹章大奖，次轮换回强卡蓄 50G".to_string(),
                )
            } else {
                let idx_num = milestones.len() + 1;
                (
                    format!("第 {idx_num} 站过渡人口 · 升 Lv.{target_lvl}"),
                    format!(
                        "补羁绊提场面质量保血量，不搜牌继续蓄满 {}G 封顶利息",
                        factors.interest_cap_gold.max(50)
                    ),
                )
            };

            let ok_flag = if after_g >= min_reserve { " 🟢" } else { "" };
            milestones.push(LevelUpMilestone {
                step_tag,
                target_level: target_lvl,
                recommended_stage: chosen_row.stage.clone(),
                xp_deficit_at_stage: xp_def,
                press_f_count: press_f,
                spend_gold: spend_g,
                after_level_gold: after_g,
                after_level_badge: format!("Lv.{target_lvl} + {after_g}G{ok_flag}"),
                window_comparison_note: comparison_note,
                post_level_tactic: post_tactic,
            });

            cumulative_bought_xp += press_f * xp_dyn.buy_xp_gain;
            cumulative_spent_gold += spend_g;
            // 若在 Lv.8 属于核心大搜锁血站，把锁血搜牌开销也计入后续冲 Lv.9 的真实节奏评估！
            if target_lvl == 8 && primary_carry_cost >= 4 {
                let roll_budget_used = if unlock_7_target.is_some() && !needs_deep_lv8_stabilize {
                    14.min(after_g.max(0))
                } else {
                    expected_stabilize_gold.max(26).min(after_g.max(0))
                };
                cumulative_spent_gold += roll_budget_used;
            }
            last_chosen_idx = if chosen_row.stage == cur_stage {
                c_idx
            } else {
                (c_idx + 1).min(rows.len())
            };
        }

        // 5. 生成【本回合 F 键即时精确指令】（紧急生存模式最高优接管 > 自动升级防呆 > 黄金概率窗 > 无损余钱垫经验）
        let passive_this_turn =
            xp_dyn.passive_xp_per_round + factors.expected_extra_xp_per_round.floor() as i32;
        let direct_up_presses = if cur_rem_xp <= 0 {
            0
        } else {
            (cur_rem_xp + xp_dyn.buy_xp_gain - 1) / xp_dyn.buy_xp_gain
        };
        let direct_up_cost = direct_up_presses * xp_dyn.buy_gold_cost;

        let current_turn = if survival.tier == SurvivalUrgencyTier::LastStandAllIn {
            if survival.is_pve_breather {
                let hold_tier = ((board.gold / 10) * 10).clamp(0, factors.interest_cap_gold);
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::EmergencySurvivalRoll,
                    headline: format!(
                        "🛡️ 绝境野怪喘息窗（现{}HP ≤ 下轮满入-{}HP）：本轮野怪不掉血，暂保 {}G 吃息 ➔ 下轮开战前 0G ALL-IN！",
                        board.hp, survival.max_wipeout_dmg, hold_tier
                    ),
                    press_f_count: 0,
                    spend_gold: 0,
                    after_action_badge: format!("现 Lv.{cur_lvl} + {}G ➔ 下轮 0G 梭哈", board.gold),
                    reason_detail: format!(
                        "{}；利用本轮野怪吃最后一波整十利息与法球后，下轮 PVP 备战期必须花光每一分钱并合完所有散件！",
                        survival.formula_breakdown
                    ),
                }
            } else if cur_lvl < max_lvl
                && direct_up_presses > 0
                && direct_up_cost <= 16
                && board.gold >= direct_up_cost + 6
            {
                let rem_roll = board.gold - direct_up_cost;
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::EmergencySurvivalRoll,
                    headline: format!(
                        "🔥 绝境生死拉升+梭哈！立即按 {direct_up_presses} 下 F 升 Lv.{}，剩余 {rem_roll}G 全部搜光至 0G 死战！",
                        cur_lvl + 1
                    ),
                    press_f_count: direct_up_presses,
                    spend_gold: board.gold,
                    after_action_badge: format!("Lv.{} + 0G (ALL-IN)", cur_lvl + 1),
                    reason_detail: format!(
                        "当前 {}HP ≤ 满入斩杀线(-{}HP)，死人吃不到利息！升人口多上一怪并把剩余 {rem_roll}G 全搜二星、散件全合、集火换怪保命！",
                        board.hp, survival.max_wipeout_dmg
                    ),
                }
            } else {
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::EmergencySurvivalRoll,
                    headline: format!(
                        "🔥 绝境 0 容错 ALL-IN！禁点散经验，立即把全部 {}G 搜光至 0G 提星级保命（满入-{}HP即死）！",
                        board.gold, survival.max_wipeout_dmg
                    ),
                    press_f_count: 0,
                    spend_gold: board.gold,
                    after_action_badge: format!("Lv.{cur_lvl} + 0G (ALL-IN 死战)"),
                    reason_detail: format!(
                        "{}；本轮利息价值为 0！卖掉备战席无关散卡凑刷店次数，散件 100% 合出即战力装，同侧集火敌方薄弱前排多换怪！",
                        survival.formula_breakdown
                    ),
                }
            }
        } else if survival.tier == SurvivalUrgencyTier::Emergency && !survival.is_pve_breather {
            if cur_lvl < 8
                && direct_up_presses > 0
                && board.gold >= direct_up_cost + 16
            {
                let rem_roll = board.gold - direct_up_cost;
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::EmergencySurvivalRoll,
                    headline: format!(
                        "🚨 紧急模式破息拉升！按 {direct_up_presses} 下 F 升 Lv.{}，并破息下探用 {rem_roll}G 大搜锁血（余~{:.1}波容错）",
                        cur_lvl + 1,
                        survival.expected_tolerance_lives
                    ),
                    press_f_count: direct_up_presses,
                    spend_gold: direct_up_cost,
                    after_action_badge: format!("Lv.{} + {rem_roll}G ➔ 下探10G搜牌", cur_lvl + 1),
                    reason_detail: format!(
                        "{}；再输 1 场即跌入满入斩杀线！立即解除 50G 利息锁提前启动锁血，散件全部合完！",
                        survival.formula_breakdown
                    ),
                }
            } else {
                let roll_budget = (board.gold - survival.allowed_roll_gold_floor).max(0);
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::EmergencySurvivalRoll,
                    headline: format!(
                        "🚨 紧急锁血模式（余~{:.1}波容错）：解除 50G 利息锁！禁按 F，破息花 ~{roll_budget}G 下探至 {}G 大搜二星锁血！",
                        survival.expected_tolerance_lives, survival.allowed_roll_gold_floor
                    ),
                    press_f_count: 0,
                    spend_gold: roll_budget,
                    after_action_badge: format!(
                        "Lv.{cur_lvl} ➔ 下探 {}G 底线锁血",
                        survival.allowed_roll_gold_floor
                    ),
                    reason_detail: format!(
                        "{}；暂停一切慢速存 50G / 贪上 9 计划！优先搜出二星主坦+主C并合光散件，多换敌军减伤稳血！",
                        survival.formula_breakdown
                    ),
                }
            }
        } else if cur_lvl >= max_lvl {
            CurrentTurnXpDirective {
                kind: CurrentTurnXpActionKind::HoldForInterestOrReroll,
                headline: format!("🏆 已达满级 Lv.{cur_lvl} · 全部经济用于搜二星五费或追三星高费"),
                press_f_count: 0,
                spend_gold: 0,
                after_action_badge: format!("Lv.{cur_lvl} + {}G", board.gold),
                reason_detail: "人口已封顶，无需再买经验。".to_string(),
            }
        } else if let Some(m1) = milestones.first()
            && m1.recommended_stage == cur_stage
            && m1.press_f_count > 0
            && board.gold >= m1.spend_gold
        {
            CurrentTurnXpDirective {
                kind: CurrentTurnXpActionKind::LevelUpNow,
                headline: format!(
                    "🟢 本回合立即升 Lv.{}！按 {} 下 F（花 {}G）➔ {}",
                    m1.target_level, m1.press_f_count, m1.spend_gold, m1.after_level_badge
                ),
                press_f_count: m1.press_f_count,
                spend_gold: m1.spend_gold,
                after_action_badge: m1.after_level_badge.clone(),
                reason_detail: m1.post_level_tactic.clone(),
            }
        } else if cur_rem_xp > 0 && cur_rem_xp <= passive_this_turn {
            CurrentTurnXpDirective {
                kind: CurrentTurnXpActionKind::HoldForAutoLevel,
                headline: format!(
                    "🛑 本回合严禁按 F！仅差 {cur_rem_xp}XP，下回合初免费自动升 Lv.{}（白省 {}G）",
                    cur_lvl + 1,
                    xp_dyn.buy_gold_cost
                ),
                press_f_count: 0,
                spend_gold: 0,
                after_action_badge: format!("现 Lv.{cur_lvl} + {}G ➔ 下轮免费 Lv.{}", board.gold, cur_lvl + 1),
                reason_detail: format!(
                    "本局每轮自然涨 +{passive_this_turn}XP，现在按 F 会直接溢出浪费整整 {}G 本金与利息！",
                    xp_dyn.buy_gold_cost
                ),
            }
        } else if reroll_peak_lvl == Some(cur_lvl) {
            CurrentTurnXpDirective {
                kind: CurrentTurnXpActionKind::HoldForInterestOrReroll,
                headline: format!(
                    "🛑 赌三星黄金概率窗禁按 F！保持 Lv.{cur_lvl} 卡 {}G 满息慢 D {}费核心",
                    factors.interest_cap_gold.max(50),
                    primary_carry_cost
                ),
                press_f_count: 0,
                spend_gold: 0,
                after_action_badge: format!("Lv.{cur_lvl} + {}G (刷卡概率 {:.0}%)", board.gold, kb.get_shop_odd(cur_lvl, primary_carry_cost) * 100.0),
                reason_detail: "提前升人口会稀释低费核心刷新率；等核心成 3★ 后再一键补人口。".to_string(),
            }
        } else {
            // 精密检验能否用【既不掉本回合整十利息、也不耽误下回合跨更高整十利息档】的无损余钱提前按 F 垫经验！
            let cap_g = if factors.disable_interest {
                factors.recommended_gold_floor
            } else {
                factors.interest_cap_gold.max(factors.recommended_gold_floor)
            };
            let buy_c = xp_dyn.buy_gold_cost;
            let buy_x = xp_dyn.buy_xp_gain;
            let safe_xp_room = (cur_rem_xp - passive_this_turn).max(0);
            let max_f_no_overshoot = safe_xp_room / buy_x;

            let mut safe_pump_f = 0;
            if max_f_no_overshoot > 0 && board.gold >= buy_c {
                if board.gold >= cap_g + buy_c {
                    // 已超满息封顶线：超出封顶线的余钱全可无损垫 F！
                    safe_pump_f = ((board.gold - cap_g) / buy_c).min(max_f_no_overshoot);
                } else if !factors.disable_interest && board.gold % 10 >= buy_c && board.gold % 10 != 9 {
                    // 爬坡期 (<50G)：校验花掉 buy_c 后，下回合自然金币是否仍与不花时处于同一整十利息档！
                    let cur_int = (board.gold / 10).min(factors.max_interest);
                    let est_next_no_pump = board.gold + 5 + cur_int;
                    let est_next_with_pump = (board.gold - buy_c) + 5 + cur_int;
                    let next_int_same = (est_next_no_pump / 10).min(factors.max_interest)
                        == (est_next_with_pump / 10).min(factors.max_interest);
                    if next_int_same {
                        safe_pump_f = 1;
                    }
                }
            }

            if safe_pump_f > 0 {
                let spend = safe_pump_f * buy_c;
                let rem_g = board.gold - spend;
                let new_rem_xp = (cur_rem_xp - safe_pump_f * buy_x).max(0);
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::PreLevelPump,
                    headline: format!(
                        "🔵 本回合可用无损余钱按 {safe_pump_f} 下 F 垫经验（花 {spend}G 剩 {rem_g}G，0 利息损失！）"
                    ),
                    press_f_count: safe_pump_f,
                    spend_gold: spend,
                    after_action_badge: format!(
                        "Lv.{cur_lvl} (差{new_rem_xp}XP) + {rem_g}G"
                    ),
                    reason_detail: format!(
                        "花 {spend}G 既不掉本回合整十利息档，也不影响下回合跨档，提前将距 Lv.{} 的经验缺口压缩至 {new_rem_xp}XP。",
                        cur_lvl + 1
                    ),
                }
            } else {
                let next_m_txt = milestones
                    .first()
                    .map(|m| format!("蓄力至【{} 升 Lv.{}】", m.recommended_stage, m.target_level))
                    .unwrap_or_else(|| "纯蓄满息".to_string());
                let why = if !factors.disable_interest && board.gold < cap_g && board.gold % 10 == 9 {
                    format!(
                        "当前 {}G 尾数为 9：只要本场 PVP 获胜 +1G 即可当场跨上 {}G 档多吃 +1G 利息，切勿按 F 破档！",
                        board.gold,
                        ((board.gold / 10) + 1) * 10
                    )
                } else if !factors.disable_interest && board.gold < cap_g {
                    format!(
                        "当前处于爬 {}G 满息复利坡关键期：保留 {}G 下回合可更快跨入下一档整十利息，比提前零散按 F 多赚复利。",
                        cap_g, board.gold
                    )
                } else {
                    "保留金币等待目标启动回合一次性拉升搜牌。".to_string()
                };
                CurrentTurnXpDirective {
                    kind: CurrentTurnXpActionKind::HoldForInterestOrReroll,
                    headline: format!("🛑 本回合禁按 F 存钱吃息 · {next_m_txt}"),
                    press_f_count: 0,
                    spend_gold: 0,
                    after_action_badge: format!("Lv.{cur_lvl} + {}G", board.gold),
                    reason_detail: why,
                }
            }
        };

        let hud_level_plan_line = if milestones.is_empty() {
            current_turn.headline.clone()
        } else {
            milestones
                .iter()
                .map(|m| {
                    format!(
                        "{}升Lv.{}(按{}F➔Lv.{}+{}G)",
                        m.recommended_stage,
                        m.target_level,
                        m.press_f_count,
                        m.target_level,
                        m.after_level_gold
                    )
                })
                .collect::<Vec<_>>()
                .join(" ➔ ")
        };

        let roll_start_level = if let Some((_, req_l, _)) = unlock_7_target {
            if is_critical_abort_9 || needs_deep_lv8_stabilize {
                8
            } else {
                req_l
            }
        } else if let Some(pk) = reroll_peak_lvl {
            pk
        } else if primary_carry_cost >= 5 && is_fast9_econ {
            9
        } else {
            8
        };

        let carry_goal_str = if !primary_carry_name.is_empty() {
            if primary_carry_cost <= 3 {
                format!("追 3★{primary_carry_name}")
            } else {
                format!("搜 2★{primary_carry_name} 锁血")
            }
        } else if primary_carry_cost <= 3 {
            format!("慢D {primary_carry_cost}费三星")
        } else {
            "大搜 2★四费双核锁血".to_string()
        };

        let roll_start_headline = if cur_lvl >= roll_start_level {
            if primary_carry_cost <= 3 && cur_lvl == roll_start_level {
                format!(
                    "🎲 当前 Lv.{cur_lvl} 已达最佳搜牌级 · 卡 {}G 满息慢D ({carry_goal_str})",
                    factors.interest_cap_gold.max(50)
                )
            } else {
                let avail_g = (board.gold - survival.allowed_roll_gold_floor.min(20)).max(0);
                format!("🎯 当前 Lv.{cur_lvl} 已达发力搜牌级 · 可动用 ~{avail_g}G {carry_goal_str}")
            }
        } else if let Some(ms) = milestones.iter().find(|m| m.target_level == roll_start_level) {
            format!(
                "🎯 Lv.{roll_start_level} 启动搜牌 · 预计【{}】升 Lv.{roll_start_level} (剩 {}G {carry_goal_str})",
                ms.recommended_stage, ms.after_level_gold
            )
        } else {
            format!("🎯 目标 Lv.{roll_start_level} 启动搜牌 ({carry_goal_str})")
        };

        AutoLevelPlanReport {
            pace_archetype_label,
            auto_sensing_summary,
            roll_start_level,
            roll_start_headline,
            current_turn,
            milestones,
            special_trait_unlock_plan,
            hud_level_plan_line,
        }
    }

    pub fn xp_deficit_to_level(
        kb: &KnowledgeBase,
        cur_lvl: u8,
        cur_xp: i32,
        target_lvl: u8,
    ) -> i32 {
        if cur_lvl >= target_lvl {
            return 0;
        }
        let first_req = (kb.level_xp_threshold(cur_lvl + 1) - cur_xp).max(0);
        let mut total = first_req;
        for l in (cur_lvl + 1)..target_lvl {
            total += kb.level_xp_threshold(l + 1);
        }
        total
    }

    pub fn cost_to_reach_target_level(
        kb: &KnowledgeBase,
        xp_dyn: &EffectiveXpDynamics,
        cur_lvl: u8,
        cur_xp: i32,
        target_lvl: u8,
    ) -> i32 {
        let def = Self::xp_deficit_to_level(kb, cur_lvl, cur_xp, target_lvl);
        if def <= 0 {
            0
        } else {
            let presses = (def + xp_dyn.buy_xp_gain - 1) / xp_dyn.buy_xp_gain;
            presses * xp_dyn.buy_gold_cost
        }
    }
}
