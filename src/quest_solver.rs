use crate::combat_sim::CombatMatchupReport;
use crate::economy::EconomyEngine;
use crate::kb::KnowledgeBase;
use crate::state::BoardState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum QuestActionKind {
    #[default]
    GeneralProgress,
    ForceLossControl,
    KillFunnelItems,
    TraitUnlockPuzzle,
    DynamicRosterStack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpecialQuestInsight {
    pub quest_title: String,
    pub readiness_badge: String,
    pub blocker_or_risk: Option<String>,
    pub solver_recommendations: Vec<String>,
    #[serde(default)]
    pub action_kind: QuestActionKind,
    #[serde(default)]
    pub short_badge: String,
}

pub struct QuestSolver;

impl QuestSolver {
    /// 零硬编码：完全由当前激活赛季 season_rules.json 中的 prismatic_quests / seven_cost_unlocks / dynamic_roster_traits 驱动求解
    pub fn solve_active_quests(
        kb: &KnowledgeBase,
        board: &BoardState,
        matchup: &CombatMatchupReport,
    ) -> Vec<SpecialQuestInsight> {
        let mut insights = Vec::new();

        // 统计包含本局动态随机名单羁绊在内的真实场上羁绊人数
        let mut effective_traits = board.active_traits.clone();
        let mut derived_counts: BTreeMap<String, u8> = BTreeMap::new();
        for u in &board.ally_units {
            for t in kb.effective_traits_of(&u.name, &board.match_dynamic_traits) {
                *derived_counts.entry(t).or_default() += 1;
            }
        }
        for (t, cnt) in derived_counts {
            let entry = effective_traits.entry(t).or_insert(0);
            *entry = (*entry).max(cnt);
        }

        // 1. 通用棱彩羁绊任务求解（按 mechanic_type 驱动，切换赛季自动适配或静默）
        for (trait_name, rule) in &kb.season_rules.prismatic_quests {
            let cur_cnt = effective_traits.get(trait_name).copied().unwrap_or(0);
            let quest_query = board.active_special_quest.trim();
            let triggered = (!quest_query.is_empty()
                && (board.active_special_quest.contains(trait_name) || trait_name.contains(quest_query)))
                || board.active_augments.iter().any(|a| a.contains(trait_name))
                || (rule.req_trait_count > 0 && cur_cnt >= rule.req_trait_count);

            if !triggered {
                continue;
            }

            match rule.mechanic_type.as_str() {
                "single_unit_pentakill" => {
                    let mut recs = Vec::new();
                    let mut risk = None;
                    let mut kind = QuestActionKind::GeneralProgress;

                    if cur_cnt < rule.req_trait_count || board.level < rule.req_level {
                        risk = Some(format!(
                            "前置条件尚未齐备：当前【{trait_name}】({cur_cnt}/{})、等级 (Lv.{}/{})，必须齐备后达成单人 {} 杀才计入棱彩进化！",
                            rule.req_trait_count, board.level, rule.req_level, rule.target_value
                        ));
                        recs.push(format!(
                            "优先保血存钱拉升至 Lv.{} 并凑齐 {} 【{trait_name}】（当前差 {} 级、{} 名成员）。",
                            rule.req_level,
                            rule.req_trait_count,
                            rule.req_level.saturating_sub(board.level),
                            rule.req_trait_count.saturating_sub(cur_cnt)
                        ));
                    }

                    let total_ally_dps =
                        (matchup.ally_stats.raw_phys_dps + matchup.ally_stats.raw_magic_dps).max(1.0);
                    let carry_share = matchup.ally_stats.primary_carry_dps / total_ally_dps;
                    let sec_dps = matchup.ally_stats.secondary_carry_dps;

                    if let Some(sec_name) = &matchup.ally_stats.secondary_carry_name
                        && sec_dps > matchup.ally_stats.primary_carry_dps * 0.42
                    {
                        kind = QuestActionKind::KillFunnelItems;
                        let msg = format!(
                            "抢人头高危预警：副C【{sec_name}】秒伤({sec_dps:.0}/s)高达主C【{}】({:.0}/s)的 {:.0}%（主C伤害占比仅 {:.0}%），极易分流击杀导致无法达成单人 {} 杀！",
                            matchup.ally_stats.primary_carry_name,
                            matchup.ally_stats.primary_carry_dps,
                            (sec_dps / matchup.ally_stats.primary_carry_dps.max(1.0)) * 100.0,
                            carry_share * 100.0,
                            rule.target_value
                        );
                        if risk.is_none() {
                            risk = Some(msg);
                        } else {
                            recs.push(msg);
                        }
                        recs.push(format!(
                            "🔧 人头漏斗化操作：若正面胜率已够({:.0}%)，立即用装备拆卸器卸下副C【{sec_name}】的爆发/收割装，只留前排减抗/重伤压低全屏血线喂给【{}】一人收割 {} 杀！",
                            matchup.win_probability_pct,
                            matchup.ally_stats.primary_carry_name,
                            rule.target_value
                        ));
                    } else {
                        recs.push(format!(
                            "✅ 伤害漏斗集中度良好：主C【{}】输出占比 {:.0}%，不易被队友抢断连杀链。",
                            matchup.ally_stats.primary_carry_name,
                            carry_share * 100.0
                        ));
                    }

                    recs.push(format!(
                        "站位喂杀技巧：将【{}】对准敌方前排薄弱/低星挂件或召唤物侧，开局先斩 1 人滚起技能收割雪球！",
                        matchup.ally_stats.primary_carry_name
                    ));

                    insights.push(SpecialQuestInsight {
                        quest_title: format!(
                            "【棱彩任务：{trait_name}】单核单场 {} 杀漏斗求解",
                            rule.target_value
                        ),
                        readiness_badge: if risk.is_none() && matchup.win_probability_pct >= 55.0 {
                            format!("🟢 本回合高概率冲【{trait_name}】棱彩")
                        } else {
                            "🟡 需执行人头漏斗化/补前置".into()
                        },
                        blocker_or_risk: risk,
                        solver_recommendations: recs,
                        action_kind: kind,
                        short_badge: format!("调整装备 · {trait_name}人头漏斗"),
                    });
                }

                "strict_win_loss_sequence" => {
                    let mut recs = Vec::new();
                    let mut risk = None;
                    let mut kind = QuestActionKind::GeneralProgress;

                    if board.quest_require_loss_this_turn {
                        kind = QuestActionKind::ForceLossControl;
                        if matchup.win_probability_pct > 30.0 {
                            risk = Some(format!(
                                "🔴 误赢重置警报！当前【{trait_name}】序列步要求【必败】，但推演我方胜率高达 {:.0}%，正常开打极可能误赢弱旅导致任务序列清零重置！",
                                matchup.win_probability_pct
                            ));
                            recs.push(format!(
                                "精致控败操作：立刻将主C【{}】放到底角，用 3 名不带输出装的肉盾在周围三格彻底卡死走位（或暂拆输出装），确保稳定小输不断序列！",
                                matchup.ally_stats.primary_carry_name
                            ));
                        } else {
                            recs.push(
                                "✅ 控败安全：当前推演我方处于战力下风，保持现状即可稳定达成【败场步】且少掉血。"
                                    .into(),
                            );
                        }
                    } else if matchup.win_probability_pct < 62.0 {
                        risk = Some(format!(
                            "🟡 断胜重置风险：当前序列步要求【必胜】，但推演胜率仅 {:.0}%！",
                            matchup.win_probability_pct
                        ));
                        recs.push(
                            "本回合严禁贪利息！立刻 D 牌补二星前排质量或合出穿透/重伤装，确保稳吃胜场不断序列。"
                                .into(),
                        );
                    } else {
                        recs.push(format!(
                            "🟢 必胜步稳健：当前推演胜率 {:.0}%，注意防对手临场换边切主C即可。",
                            matchup.win_probability_pct
                        ));
                    }

                    insights.push(SpecialQuestInsight {
                        quest_title: format!("【棱彩任务：{trait_name}】严格胜负序列控场求解"),
                        readiness_badge: if risk.is_some() {
                            "🔴 序列重置高危需控场".into()
                        } else {
                            "🟢 胜负序列安全".into()
                        },
                        blocker_or_risk: risk,
                        solver_recommendations: recs,
                        action_kind: kind,
                        short_badge: format!("调整站位 · {trait_name}控败步"),
                    });
                }

                "multi_bucket_milestone" => {
                    let phys = matchup.ally_stats.raw_phys_dps;
                    let mag = matchup.ally_stats.raw_magic_dps;
                    let mut recs = Vec::new();

                    // 从当前赛季知识库动态检索属于该羁绊的法系与近战续航弈子（零英雄名硬编码）
                    let magic_holders: Vec<String> = kb
                        .champions
                        .iter()
                        .filter(|c| {
                            c.traits.contains(trait_name)
                                && (c.damage_type == "magic" || c.damage_type == "mixed")
                        })
                        .rev()
                        .take(3)
                        .map(|c| c.name.clone())
                        .collect();
                    let frontline_holders: Vec<String> = kb
                        .champions
                        .iter()
                        .filter(|c| c.traits.contains(trait_name) && c.range <= 2)
                        .rev()
                        .take(3)
                        .map(|c| c.name.clone())
                        .collect();

                    let bottleneck = if mag < phys * 0.45 {
                        Some("木桶短板预警：当前阵容魔法输出占比过低，极易卡在魔法伤害里程碑进度条！")
                    } else {
                        None
                    };
                    if bottleneck.is_some() {
                        let mag_names = if magic_holders.is_empty() {
                            format!("{trait_name}法系副C")
                        } else {
                            magic_holders.join(" / ")
                        };
                        recs.push(format!(
                            "定向补法伤短板：立即给【{mag_names}】分配法爆/青龙刀/离子火花补齐魔法伤害进度。"
                        ));
                    }
                    let front_names = if frontline_holders.is_empty() {
                        format!("{trait_name}前排")
                    } else {
                        frontline_holders.join(" / ")
                    };
                    recs.push(format!(
                        "治疗与减免核查 ({})：务必确保【{front_names}】配有汲取剑、正义之手、科技枪或狂徒救赎同步推进治疗桶！",
                        rule.condition
                    ));

                    insights.push(SpecialQuestInsight {
                        quest_title: format!("【棱彩任务：{trait_name}】多维里程碑木桶补短板"),
                        readiness_badge: if bottleneck.is_some() {
                            "🟡 魔法/治疗短板偏慢".into()
                        } else {
                            "🟢 多维均衡推进".into()
                        },
                        blocker_or_risk: bottleneck.map(String::from),
                        solver_recommendations: recs,
                        action_kind: QuestActionKind::GeneralProgress,
                        short_badge: format!("补短板装 · {trait_name}棱彩"),
                    });
                }

                "total_star_sum" => {
                    let target_stars = rule.target_value.max(1) as u8;
                    let star_sum: u8 = board
                        .ally_units
                        .iter()
                        .filter(|u| {
                            kb.effective_traits_of(&u.name, &board.match_dynamic_traits)
                                .contains(trait_name)
                        })
                        .map(|u| u.star)
                        .sum();
                    insights.push(SpecialQuestInsight {
                        quest_title: format!(
                            "【棱彩任务：{trait_name}】{target_stars} 星总和凑星求解"
                        ),
                        readiness_badge: format!(
                            "当前场上【{trait_name}】星级和: {star_sum}/{target_stars} 星"
                        ),
                        blocker_or_risk: (star_sum < target_stars)
                            .then(|| format!("距离 {target_stars} 星棱彩还差 {} 颗星", target_stars - star_sum)),
                        solver_recommendations: vec![format!(
                            "优先追 1~2 费【{trait_name}】弈子三星垫高基数；人口富余时可在场上同时挂两张同名二星【{trait_name}】卡临时凑满 {target_stars} 星触发进化！"
                        )],
                        action_kind: QuestActionKind::GeneralProgress,
                        short_badge: format!("凑星进化 · {trait_name}"),
                    });
                }

                _ => {
                    insights.push(SpecialQuestInsight {
                        quest_title: format!("【棱彩任务：{trait_name}】机制达成指引"),
                        readiness_badge: format!("条件: {}", rule.condition),
                        blocker_or_risk: None,
                        solver_recommendations: vec![rule.first_principles_strategy.clone()],
                        action_kind: QuestActionKind::GeneralProgress,
                        short_badge: format!("棱彩任务 · {trait_name}"),
                    });
                }
            }
        }

        // 2. 通用多羁绊精确拼图高费解锁求解（如【史密奇】Lv.9 + 9 非单人羁绊，由 season_rules 动态驱动）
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

        for (champ_name, rule) in &kb.season_rules.seven_cost_unlocks {
            if rule.non_unique_traits_required == 0 {
                continue;
            }
            let wants_unlock = board.target_three_star == *champ_name
                || (!board.active_special_quest.trim().is_empty()
                    && board.active_special_quest.contains(champ_name))
                || board.base_intent.target_carry.as_deref() == Some(champ_name.as_str())
                || board
                    .base_intent
                    .target_trait
                    .as_deref()
                    .is_some_and(|t| rule.traits.iter().any(|rt| rt == t));
            if wants_unlock && !board.unlocked_7_costs.contains(champ_name) {
                let (holder_4c, bis_7, ranged_4c, tank_4c) = kb
                    .recommend_lv8_stabilization_trio_for_7cost(champ_name)
                    .unwrap_or_else(|| {
                        (
                            "永恩".into(),
                            vec!["饮血剑".into(), "斯特拉克的挑战护手".into(), "泰坦的坚决".into()],
                            "烬".into(),
                            "锤石".into(),
                        )
                    });
                let mut locked_pillars: Vec<String> = board
                    .ally_units
                    .iter()
                    .filter(|u| {
                        let c = kb.get_champion(&u.name).map(|x| x.cost).unwrap_or(1);
                        (u.star >= 2 && c >= 3) || u.items.len() >= 2 || u.is_designated_carry
                    })
                    .map(|u| u.name.clone())
                    .collect();
                for seed in [&tank_4c, &ranged_4c, &holder_4c] {
                    if locked_pillars.len() < 3 && !locked_pillars.contains(seed) {
                        locked_pillars.push(seed.clone());
                    }
                }

                let puzzle = kb.solve_combat_weighted_trait_puzzle(
                    &locked_pillars,
                    &owned_names,
                    &board.active_traits,
                    &board.match_dynamic_traits,
                    (rule.min_level as usize).max(9),
                    rule.non_unique_traits_required as usize,
                );
                let filler_str = puzzle
                    .missing_low_cost_fillers
                    .iter()
                    .filter(|(_, c, _)| *c <= 3)
                    .take(4)
                    .map(|(n, c, tr)| format!("【{n}】({c}费·{})", tr.join("/")))
                    .collect::<Vec<_>>()
                    .join("、");
                let roster_str = puzzle
                    .solved_roster
                    .iter()
                    .map(|(n, c)| format!("{n}({c}G)"))
                    .collect::<Vec<_>>()
                    .join(" + ");

                let critical_low_hp = board.level < rule.min_level && board.hp <= 26;
                let weak_lv8_board = board.level < rule.min_level
                    && (board.hp < 55 || matchup.win_probability_pct < 52.0);

                let risk_msg = if critical_low_hp {
                    Some(format!(
                        "🔴 残血禁冲 Lv.{} 硬护栏：当前仅 {}HP（容错不足 2 波）！强冲 Lv.{} 摆拼图且次轮仅 1★【{champ_name}】(1300HP)必遭暴毙，严禁建议存钱冲 9！必须在 Lv.8 搜光金币追齐【2★{tank_4c} + 2★{ranged_4c} + 2★{holder_4c}】保命！",
                        rule.min_level, board.hp, rule.min_level
                    ))
                } else if weak_lv8_board {
                    Some(format!(
                        "🟠 8人口防战力崩盘护栏：当前 {}HP / 推演胜率 {:.0}%，且 Lv.{} 未达标前【{champ_name}】刷新率为 0%！严禁一星烂阵贪利息硬冲 9，必须先在 Lv.8 搜出【2★{tank_4c} + 2★{ranged_4c}】并用【{holder_4c}】穿[{}]打工锁血后再上 9！",
                        board.hp,
                        matchup.win_probability_pct,
                        rule.min_level,
                        bis_7.join("+")
                    ))
                } else if board.level < rule.min_level {
                    Some(format!(
                        "当前 Lv.{} 商店【{champ_name}】刷新率为绝对 0%（需升至 Lv.{} 且凑齐 {} 非单人羁绊），严禁在 Lv.8 干搜【{champ_name}】！",
                        board.level, rule.min_level, rule.non_unique_traits_required
                    ))
                } else {
                    None
                };

                insights.push(SpecialQuestInsight {
                    quest_title: format!(
                        "【高战力防崩盘解锁：{champ_name}】Lv.8 双核+{holder_4c}打工 ➔ Lv.{} 保主坦主C凑 {} 羁绊",
                        rule.min_level, rule.non_unique_traits_required
                    ),
                    readiness_badge: if critical_low_hp {
                        format!("🔴 {}HP 残血禁冲9 · 留8级保命", board.hp)
                    } else if weak_lv8_board {
                        "🟠 需先在 Lv.8 搜 2★双核锁血".into()
                    } else {
                        format!(
                            "🟢 血量稳健 · 当前 {}/{} 非单人羁绊",
                            puzzle.current_active_non_unique.len(),
                            rule.non_unique_traits_required
                        )
                    },
                    blocker_or_risk: risk_msg,
                    solver_recommendations: vec![
                        format!(
                            "① 8人口锁血配置：用【{holder_4c}】穿【{}】打工，配【2★{tank_4c} + 2★{ranged_4c}】稳住4阶段战力（顺手留桥梁挂件：{}）",
                            bis_7.join("+"),
                            if filler_str.is_empty() {
                                "已齐备".to_string()
                            } else {
                                filler_str
                            }
                        ),
                        format!(
                            "② Lv.{} 高战力保双核解锁盘（锁死场上 2★主力不下场，激活 {} 个非单人羁绊 [{}]）：{}（若 4-7 野怪钱够可无伤拉 9 零掉血解锁！）",
                            rule.min_level,
                            puzzle.solved_active_traits.len(),
                            puzzle.solved_active_traits.join("/"),
                            roster_str
                        ),
                        format!(
                            "③ 9人口 1★【{champ_name}】真空期防秒杀：首刷买下 1★【{champ_name}】换上【{holder_4c}】战士装后，务必置于 2★【{tank_4c}】侧后方第二排防开局集火，靠 2★【{ranged_4c}】托底清场，D到 2★【{champ_name}】再顶第一排！"
                        ),
                    ],
                    action_kind: QuestActionKind::TraitUnlockPuzzle,
                    short_badge: if critical_low_hp {
                        "残血禁冲9 · 8级搜二星".into()
                    } else {
                        format!("双核锁血 · 解锁{champ_name}")
                    },
                });
            }
        }

        // 2.5 《羁绊天梯》PVP 逐阶非单人羁绊兑奖专项求解
        let has_trait_ladder = board
            .active_augments
            .iter()
            .any(|a| a.contains("羁绊天梯") || a.contains("羁绊追踪"))
            || board.active_special_quest.contains("羁绊天梯");
        if has_trait_ladder {
            let solve_slots = (board.level.max(7)) as usize;
            let puzzle = kb.solve_non_unique_trait_puzzle(
                &owned_names,
                &board.active_traits,
                &board.match_dynamic_traits,
                solve_slots,
            );
            let cur_cnt = puzzle.current_active_non_unique.len();
            let is_pve_now = EconomyEngine::is_pve_stage(&board.stage);
            let filler_str = puzzle
                .missing_low_cost_fillers
                .iter()
                .take(4)
                .map(|(n, c, tr)| format!("【{n}】({c}费·{})", tr.join("/")))
                .collect::<Vec<_>>()
                .join("、");
            let roster_str = puzzle
                .solved_roster
                .iter()
                .map(|(n, c)| format!("{n}({c}G)"))
                .collect::<Vec<_>>()
                .join(" + ");
            insights.push(SpecialQuestInsight {
                quest_title: format!(
                    "【海克斯专项：羁绊天梯】PVP 逐阶非单人羁绊快闪兑奖 (当前 {cur_cnt} ➔ Lv.{solve_slots} 可冲 {} 羁绊)",
                    puzzle.solved_active_traits.len()
                ),
                readiness_badge: if is_pve_now {
                    "🛑 当前为野怪回合(不计入天梯)".into()
                } else {
                    format!("🧬 当前 {cur_cnt} 非单人羁绊 · 可快闪冲 {}", puzzle.solved_active_traits.len())
                },
                blocker_or_risk: is_pve_now.then(|| {
                    format!(
                        "当前 {} 为野怪回合！《羁绊天梯》仅在玩家对战 (PVP) 回合结算，本轮严禁拆主阵或卖利息凑羁绊，留到下轮 PVP 再摆！",
                        board.stage
                    )
                }),
                solver_recommendations: vec![
                    format!(
                        "顺手留低费三羁绊工具卡：{}；在刚升人口的 PVP 回合摆上 1 场领完纹章大奖，次轮立即换回二星主力锁血！",
                        if filler_str.is_empty() {
                            "手头拼图已齐备".to_string()
                        } else {
                            filler_str
                        }
                    ),
                    format!(
                        "Lv.{solve_slots} 快闪满羁绊摆法（点亮 {} 非单人羁绊 [{}]）：{}",
                        puzzle.solved_active_traits.len(),
                        puzzle.solved_active_traits.join("/"),
                        roster_str
                    ),
                    "纹章联动上限：天梯奖励的多枚随机纹章在 Lv.9 可大幅降低 9 非单人羁绊门槛，顺势解锁 7 费【史密奇】！".into(),
                ],
                action_kind: QuestActionKind::TraitUnlockPuzzle,
                short_badge: "PVP快闪兑奖 · 羁绊天梯".into(),
            });
        }

        // 3. 每局动态随机名单羁绊求解（如本赛季【合奏】：本局随机成员无公式最优拼阵 + 灵光一闪高频叠层 + 娑娜解锁联动）
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        for (trait_name, rule) in &kb.season_rules.dynamic_roster_traits {
            let roster_opt = board
                .match_dynamic_traits
                .get(trait_name)
                .filter(|v| !v.is_empty());
            let wants_unlock_champ = !rule.unlocks_champion.is_empty()
                && (board.target_three_star == rule.unlocks_champion
                    || board.active_special_quest.contains(&rule.unlocks_champion));
            let triggered = roster_opt.is_some()
                || wants_unlock_champ
                || (!board.active_special_quest.trim().is_empty()
                    && board.active_special_quest.contains(trait_name));

            if !triggered {
                continue;
            }

            let proc_cnt = board
                .dynamic_trait_proc_counts
                .get(trait_name)
                .copied()
                .unwrap_or(0);
            let mut recs = Vec::new();
            let mut risk = None;

            if let Some(members) = roster_opt
                && let Some(plan) = kb.solve_dynamic_roster_plan(trait_name, members)
            {
                let bridge_txt = if plan.bridge_units.is_empty() {
                    "按来牌自由搭前排".to_string()
                } else {
                    plan.bridge_units
                        .iter()
                        .map(|(n, trs)| format!("【{n}】(+{})", trs.join("/")))
                        .collect::<Vec<_>>()
                        .join(" + ")
                };
                let syn_txt = if plan.activated_synergies.is_empty() {
                    "激活主羁绊过渡".to_string()
                } else {
                    format!("同步闭合 {}", plan.activated_synergies.join(" / "))
                };
                recs.push(format!(
                    "🎵 本局无公式最优过渡核：优先上【{}】激活 ({}) {trait_name}，外挂桥梁卡 {bridge_txt}（{syn_txt}）！",
                    plan.best_core_units.join(" + "),
                    plan.best_core_units.len()
                ));

                let mut drivers = Vec::new();
                if let Some(back) = &plan.best_backline_driver {
                    drivers.push(format!("后排高频【{back}】(喂羊刀/红霸符/纳什)"));
                }
                if let Some(front) = &plan.best_frontline_driver
                    && plan.best_backline_driver.as_ref() != Some(front)
                {
                    drivers.push(format!("前排挨打【{front}】(喂日炎/离子/反甲)"));
                }
                if !drivers.is_empty() && rule.hits_per_proc > 0 {
                    recs.push(format!(
                        "⚡ 高频叠层带装人：{} —— 每 {} 次伤害交互触发 1 次叠层，PVP 每 {} 次直接白嫖 1 张【{trait_name}】复制体追星或换钱！",
                        drivers.join(" + "),
                        rule.hits_per_proc,
                        rule.procs_per_copy_drop.max(1)
                    ));
                }
            } else {
                risk = Some(format!(
                    "尚未标记本局随机抽取的 {} 名【{trait_name}】成员：请在主面板顶栏点选本局随机【{trait_name}】棋子以现场生成最优拼阵！",
                    rule.random_units_per_game
                ));
                recs.push(rule.item_synergy_hint.clone());
            }

            if !rule.unlocks_champion.is_empty() && rule.unlock_proc_target > 0 {
                let xp_note = if xp_dyn.is_accelerated() {
                    format!(
                        "（🚀本局经验加速 [{}] 生效，冲 Lv.{} 成本大幅降低，强烈推荐走速 {} 解锁【{}】封顶！）",
                        xp_dyn.active_sources.join("+"),
                        rule.unlock_min_level,
                        rule.unlock_min_level,
                        rule.unlocks_champion
                    )
                } else {
                    String::new()
                };
                recs.push(format!(
                    "👑 终极核心【{}】解锁追踪：需达 Lv.{} (当前 Lv.{}) + PVP 累计触发 {} 次叠层 (当前记录 {}/{}) {xp_note}",
                    rule.unlocks_champion,
                    rule.unlock_min_level,
                    board.level,
                    rule.unlock_proc_target,
                    proc_cnt,
                    rule.unlock_proc_target
                ));
            }

            let cur_active = effective_traits.get(trait_name).copied().unwrap_or(0);
            insights.push(SpecialQuestInsight {
                quest_title: format!(
                    "【本局动态随机羁绊：{trait_name}】无公式拼阵 & 高频叠层求解"
                ),
                readiness_badge: if roster_opt.is_some() {
                    format!("🎵 场上已激活 {cur_active} {trait_name} · 已录本局名单")
                } else {
                    format!("🎵 待勾选本局随机 {trait_name} 名单")
                },
                blocker_or_risk: risk,
                solver_recommendations: recs,
                action_kind: QuestActionKind::DynamicRosterStack,
                short_badge: format!("本局随机{trait_name}构筑"),
            });
        }

        insights
    }
}
