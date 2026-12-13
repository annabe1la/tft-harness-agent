use crate::kb::KnowledgeBase;
use crate::state::{BoardState, ScoutLedger};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChaseStatus {
    Green,  // 资金覆盖 P80 稳妥梭哈线且未死卡
    Yellow, // 数学可追，建议慢 D / 垫牌压缩 / 先拉人口
    Red,    // 死卡一票否决 / 7费未解锁 / 资金严重不足严禁卖阵
}

impl ChaseStatus {
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Green => "🟢",
            Self::Yellow => "🟡",
            Self::Red => "🔴",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Green => "GREEN (可梭哈)",
            Self::Yellow => "YELLOW (慢D运营)",
            Self::Red => "RED (硬护栏阻断)",
        }
    }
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

pub struct EconomyEngine;

impl EconomyEngine {
    /// 第一性原理：评估当前总搜牌预算下“先升人口再搜”与“当前等级直接搜”的数学期望交叉点
    pub fn evaluate_level_up_crossover(
        kb: &KnowledgeBase,
        level: u8,
        xp_cost_gold: i32,
        total_budget: i32,
        target_cost: u8,
    ) -> String {
        if level >= 10 {
            return "已达 Lv.10 最高刷新率档位，无需再投经验费。".to_string();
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
        let cost = kb
            .get_champion(&target_name)
            .map(|c| c.cost)
            .unwrap_or(if ["纳什男爵", "洛", "史密奇", "娑娜"].contains(&target_name.as_str()) {
                7
            } else {
                5
            });
        let pool_size = kb.get_pool_size(cost);
        let target_goal = kb.season_rules.copies_for_three_star;
        let reroll_cost = kb.season_rules.reroll_cost;
        let shop_slots = kb.season_rules.shop_slots;

        let self_copies = *board.self_high_cost_counts.get(&target_name).unwrap_or(&0);
        let enemy_copies = ledger.get_count(&target_name);
        let total_available_gold = board.gold + board.sellable_board_gold;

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
        if cost == 7 {
            alternatives.sort_by_key(|n| usize::from(!board.unlocked_7_costs.contains(n)));
        }
        alternatives.truncate(3);

        let unlock_rule = if cost == 7 {
            kb.season_rules.seven_cost_unlocks.get(&target_name)
        } else {
            None
        };
        let unlock_condition = unlock_rule.map(|u| u.condition.clone());
        let is_unlocked = if cost == 7 {
            self_copies > 0 || board.unlocked_7_costs.contains(&target_name)
        } else {
            true
        };

        let level_vs_roll = Self::evaluate_level_up_crossover(
            kb,
            board.level,
            board.xp_to_next_level_gold,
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

        // 3. 硬护栏二：7 费特殊弈子尚未解锁阻断
        if cost == 7 && !is_unlocked {
            let cond = unlock_condition.clone().unwrap_or_else(|| "完成局内专属任务".into());
            let min_lvl = unlock_rule.map(|u| u.min_level).unwrap_or(8);
            let blocker = format!("7费未解锁阻断：【{target_name}】尚未完成解锁任务，当前商店出率为绝对 0%！");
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
        let unique_count = if cost == 7 {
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
        } else if (total_available_gold as f64) >= (p50_gold as f64) * 0.75 || (board.level < 10 && board.hp >= 30) {
            ChaseStatus::Yellow
        } else {
            ChaseStatus::Red
        };

        let mut actions = Vec::new();
        match status {
            ChaseStatus::Green => {
                actions.push(format!(
                    "🟢 梭哈窗口已到：可用 {total_available_gold}G >= 80%稳妥线({p80_gold}G，含本金{unit_purchase_gold}G)！"
                ));
                if board.sellable_board_gold > 0 && board.gold < p80_gold {
                    actions.push(format!("卖非核心挂件套现 {}G，全速D穿商店。", board.sellable_board_gold));
                }
            }
            ChaseStatus::Yellow => {
                actions.push(format!(
                    "🟡 暂缓卖阵：还需抽 {copies_needed_from_shop} 张(中位{p50_gold}G/稳妥{p80_gold}G，现可用{total_available_gold}G)。"
                ));
                actions.push(level_vs_roll.clone());
            }
            ChaseStatus::Red => {
                actions.push(format!(
                    "🔴 资金缺口大：稳妥追三需 {p80_gold}G(仅买牌本金就需{unit_purchase_gold}G)，严禁盲目卖主力阵！"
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

    fn pick_target_name(kb: &KnowledgeBase, board: &BoardState, ledger: &ScoutLedger) -> Option<String> {
        if !board.target_three_star.is_empty() && kb.get_champion(&board.target_three_star).is_some() {
            return Some(board.target_three_star.clone());
        }
        if let Some((best, cnt)) = board
            .self_high_cost_counts
            .iter()
            .max_by_key(|(n, cnt)| (**cnt, kb.get_champion(n).map(|c| c.cost).unwrap_or(0)))
            && *cnt > 0
        {
            return Some(best.clone());
        }
        board
            .shop_cards
            .iter()
            .filter(|n| kb.get_champion(n).map(|c| c.cost >= 5).unwrap_or(false))
            .min_by_key(|n| ledger.get_count(n))
            .cloned()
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
}
