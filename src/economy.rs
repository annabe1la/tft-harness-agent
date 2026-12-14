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

pub struct EconomyEngine;

impl EconomyEngine {
    /// 各费级核心卡在商店刷新概率最高/最优的启动等级（脱离死公式，服务低费提前启动）
    pub fn optimal_roll_level(cost: u8) -> u8 {
        match cost {
            1 => 4, // Lv.4 刷 1 费高达 55%（升 5 降至 45%，升 6 骤降至 30%）
            2 => 6, // Lv.6 刷 2 费高达 40%（全等级峰值，升 7 反降至 30%）
            3 => 7, // Lv.7 刷 3 费高达 40%（全等级峰值，升 8 反降至 32%）
            4 => 8, // Lv.8 刷 4 费 24% 启动锁血（Lv.9 30%）
            5 => 9, // Lv.9 12% / Lv.10 25%
            _ => 10,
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
        let opt_lvl = Self::optimal_roll_level(cost);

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
            let advice = if board.level + 1 == opt_lvl && cost >= 3 && board.gold >= board.xp_to_next_level_gold + 24 {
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

        // 判定 3：1/2/3 费低费阵容正处最佳刷新概率峰值窗口 -> 禁升人口，提前启动追三！
        if cost <= 3 && (board.level == opt_lvl || (cost == 1 && board.level == 5)) {
            let cur_odd_pct = kb.get_shop_odd(board.level, cost) * 100.0;
            let next_odd_pct = kb.get_shop_odd((board.level + 1).min(10), cost) * 100.0;
            let pace_tip = if cost == 1 && board.level == 4 {
                format!(
                    "🔥 1费峰值提前启动：当前 Lv.4 刷 1 费高达 {cur_odd_pct:.0}%(升5即跌)，严禁买经验！提前下探大搜冲三星【{unit_name}】(还差 {need} 张)"
                )
            } else if board.hp <= 45 || need <= 2 {
                format!(
                    "🔥 低费启动锁血：当前 Lv.{} 正处 {cost} 费峰值概率({cur_odd_pct:.0}%，升级反降至{next_odd_pct:.0}%)，立即下探至 20G 搜出三星【{unit_name}】",
                    board.level
                )
            } else {
                format!(
                    "🔥 低费峰值窗口：当前 Lv.{} 为 {cost} 费最高概率({cur_odd_pct:.0}%，升级反降)，暂停拉人口，卡 30~50G 利息在此等级搜三星【{unit_name}】(已{self_copies}/9)",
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
                let is_in_playbook = playbook_holds.iter().any(|h| h == uname);
                let is_pair = copies_total == 2 || copies_total == 5 || copies_total >= 7;

                let (loss_score, hard_locked, reason) = if is_denial {
                    (99.0, true, "卡对手3★防资敌")
                } else if is_three_star_target {
                    (50.0, true, "本命追3★核心")
                } else if on_board_carry && is_pair {
                    (18.0, true, "主C听牌对子")
                } else if is_rare_high_cost && (is_in_playbook || cost >= 5) {
                    (12.0, true, "越级白嫖Key牌")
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
}
