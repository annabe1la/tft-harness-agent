use crate::combat_sim::CombatMatchupReport;
use crate::economy::{ChaseStatus, ContestedAction, ContestedPoolAlert, EconomyEngine, ThreeStarReport};
use crate::kb::{BenchXpConstraint, KnowledgeBase, OpggMetaDeck};
use crate::matchmaking::NextOpponentPrediction;
use crate::quest_solver::{QuestActionKind, SpecialQuestInsight};
use crate::state::{BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 当前阶段宏观战略姿态分类
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrimaryGoalKind {
    RollSearch,        // 启动搜牌 / 提前抢卡池 / 低费峰值追三
    LevelUp,           // 存钱拉人口（多回合运营）
    BailoutPivot,      // 运气差 D 不到 Key 牌 -> 装备兼容及时止损变阵！
    AdjustItems,       // 优先合穿透装 / 任务人头漏斗拆装
    AdjustPositioning, // 针对对手行为习惯对角换位 / 控败沉底
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrimaryGoalDecision {
    pub kind: PrimaryGoalKind,
    pub badge: String,
    pub action_text: String,
}

/// 跨回合时间轴剧本中的单个阶段节点（一次问策管用 3~5 个回合）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnMilestone {
    pub stage_window: String, // 例如 "当前 ~ 3-7 (存钱蓄力)" / "4-1 ~ 4-2 (启动锁血)" / "4-5 ~ 5-2 (上九封顶)"
    pub action_plan: String,
}

/// 跨回合持续留牌清单（带目标主 C 核心三件套图标映射，刷新商店也不失效）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PriorityHoldUnit {
    pub name: String,
    pub cost: u8,
    pub role_tag: String, // "核心主C" / "前排主坦" / "关键羁绊" / "止损平替"
    pub recommended_items: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemArchetype {
    PhysicalCarry,
    MagicCaster,
    MeleeBruiser,
    FlexibleTankOrAny,
}

impl ItemArchetype {
    pub fn label(&self) -> &'static str {
        match self {
            Self::PhysicalCarry => "物理攻速/暴击装",
            Self::MagicCaster => "法系回蓝/法爆装",
            Self::MeleeBruiser => "近战吸血/战士装",
            Self::FlexibleTankOrAny => "通用前排/灵活装",
        }
    }
}

/// 运气不好 D 不到核心牌时的「沉没成本最小化 · 平替止损变阵方案」
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BailoutPivotPlan {
    pub is_urgent: bool,
    pub stuck_unit: String,
    pub item_archetype: String,
    pub salvage_carries: Vec<String>,
    pub salvage_deck_hint: Option<String>,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedDeckRecommendation {
    pub deck: OpggMetaDeck,
    pub fit_score: f32,
    pub matched_units: Vec<String>,
    pub core_build_summary: String,
    pub learned_weight_offset: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicMetaReport {
    pub primary_goal: PrimaryGoalDecision,
    /// 未来 3~5 回合分步时间轴剧本（无需每回合按键，抬头对照执行）
    pub timeline_playbook: Vec<TurnMilestone>,
    /// 跨回合见到必拿的持续留牌头像与目标装备清单
    pub priority_hold_units: Vec<PriorityHoldUnit>,
    /// If-Then 动态应变分支（含掉血救急、天胡提上限、D不到Key牌止损平替）
    pub if_then_branches: Vec<String>,
    /// 运气不好 D 不到 Key 牌时的平替止损方案
    pub bailout_plan: BailoutPivotPlan,
    pub pool_alert: Option<ContestedPoolAlert>,
    pub highroll_pivot_tip: Option<String>,
    pub top_recommendations: Vec<RankedDeckRecommendation>,
}

pub struct MetaAdvisor;

impl MetaAdvisor {
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_dynamic(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
        three_star: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        next_opp: &NextOpponentPrediction,
        dry_roll_gold_spent: Option<i32>,
        user_question: Option<&str>,
    ) -> DynamicMetaReport {
        let owned_copies = board.owned_unit_copies();

        // 1. 计算 OP.GG 参考体系契合度（仅作构筑底座，计入同行惩罚与本机自进化修正）
        let top_recommendations = Self::rank_reference_decks(kb, board, &owned_copies, ledger, learned_offsets);

        // 2. 评估共享卡池同行抢牌压力与低费概率峰值窗口
        let pool_alert = EconomyEngine::evaluate_dynamic_pool_pressure(kb, board, ledger);

        // 3. 检测是否提前白嫖高费核心 Key 牌
        let highroll_pivot_tip = Self::detect_highroll_key_card(kb, board, ledger);

        // 4. 计算「运气不好 D 不到 Key 牌」装备兼容平替止损方案（无论是否已陷入非酋，均提前备好 B 计划！）
        let user_asking_bailout = user_question.is_some_and(|q| {
            ["D不到", "d不到", "搜不到", "不来牌", "止损", "变阵", "转什么", "转型"]
                .iter()
                .any(|kw| q.contains(kw))
        });
        let bailout_plan = Self::solve_bailout_pivot(
            kb,
            board,
            &owned_copies,
            ledger,
            pool_alert.as_ref(),
            &top_recommendations,
            dry_roll_gold_spent,
            user_asking_bailout,
        );

        // 5. 构建跨回合持续留牌头像与目标装备清单（含置顶拦截对手三星四费/五费的必扣牌）
        let priority_hold_units = Self::build_priority_hold_list(
            kb,
            board,
            &owned_copies,
            three_star,
            &bailout_plan,
            &top_recommendations,
            next_opp,
        );

        // 6. 裁决核心解惑结论 / 首要战略方向
        let primary_goal = Self::decide_primary_goal(
            kb,
            board,
            &owned_copies,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            highroll_pivot_tip.as_deref(),
            matchup,
            quests,
            next_opp,
        );

        // 7. 生成未来 3~5 回合分步时间轴剧本 + If-Then 动态应变分支
        let timeline_playbook = Self::build_multi_turn_timeline(
            kb,
            board,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            &top_recommendations,
        );
        let if_then_branches = Self::build_if_then_branches(
            kb,
            board,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            highroll_pivot_tip.as_deref(),
            next_opp,
        );

        DynamicMetaReport {
            primary_goal,
            timeline_playbook,
            priority_hold_units,
            if_then_branches,
            bailout_plan,
            pool_alert,
            highroll_pivot_tip,
            top_recommendations,
        }
    }

    /// 识别玩家当前已合成装备的流派方向，用于 D 不到牌时寻找 100% 装备兼容的无同行平替主 C
    pub fn infer_item_archetype(kb: &KnowledgeBase, board: &BoardState) -> ItemArchetype {
        let mut ad_score = 0;
        let mut ap_score = 0;
        let mut bruiser_score = 0;

        for u in &board.ally_units {
            for it in &u.items {
                if ["狂暴", "羊刀", "轻语", "无尽", "死亡之刃", "红霸符", "巨人捕手"]
                    .iter()
                    .any(|k| it.contains(k))
                {
                    ad_score += 2;
                }
                if ["蓝霸符", "朔极", "青龙刀", "珠光", "法爆", "纳什", "帽子", "大天使", "莫雷洛", "鬼书"]
                    .iter()
                    .any(|k| it.contains(k))
                {
                    ap_score += 2;
                }
                if ["汲取剑", "饮血", "泰坦", "正义", "血手", "斯特拉克", "水银"]
                    .iter()
                    .any(|k| it.contains(k))
                {
                    bruiser_score += 2;
                }
            }
        }

        if ad_score == 0 && ap_score == 0 && bruiser_score == 0 {
            if let Some(carry) = board
                .ally_units
                .iter()
                .find(|u| u.is_designated_carry)
                .or_else(|| board.ally_units.first())
                && let Some(ch) = kb.get_champion(&carry.name)
            {
                if ch.range <= 2 {
                    return ItemArchetype::MeleeBruiser;
                } else if ch.damage_type == "magic" {
                    return ItemArchetype::MagicCaster;
                } else {
                    return ItemArchetype::PhysicalCarry;
                }
            }
            return ItemArchetype::FlexibleTankOrAny;
        }

        if bruiser_score >= ad_score && bruiser_score >= ap_score && bruiser_score > 0 {
            ItemArchetype::MeleeBruiser
        } else if ap_score >= ad_score && ap_score > 0 {
            ItemArchetype::MagicCaster
        } else {
            ItemArchetype::PhysicalCarry
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn solve_bailout_pivot(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        ledger: &ScoutLedger,
        pool_alert: Option<&ContestedPoolAlert>,
        top_refs: &[RankedDeckRecommendation],
        dry_roll_gold_spent: Option<i32>,
        user_asking_bailout: bool,
    ) -> BailoutPivotPlan {
        let archetype = Self::infer_item_archetype(kb, board);

        // 确定玩家原本想追但可能卡住的主 C
        let intended_carry = pool_alert
            .map(|a| a.unit_name.clone())
            .or_else(|| {
                board
                    .ally_units
                    .iter()
                    .find(|u| u.is_designated_carry || !u.items.is_empty())
                    .map(|u| u.name.clone())
            })
            .or_else(|| {
                top_refs
                    .first()
                    .and_then(|r| r.deck.final_units.iter().find(|u| u.is_core))
                    .map(|u| u.name.clone())
            })
            .unwrap_or_else(|| "原定核心".into());

        let pool_exhausted = pool_alert.is_some_and(|a| a.action == ContestedAction::PivotAway);
        let is_urgent = dry_roll_gold_spent.is_some() || pool_exhausted || user_asking_bailout;

        // 收集我方现有羁绊集合，优先挑能直接复用现有前排羁绊且 0 同行、装备 100% 兼容的平替 C 位！
        let mut active_tr = BTreeSet::new();
        for t in board.active_traits.keys() {
            active_tr.insert(t.clone());
        }
        for name in owned_copies.keys() {
            if let Some(ch) = kb.get_champion(name) {
                for t in &ch.traits {
                    active_tr.insert(t.clone());
                }
            }
        }

        let target_min_cost = if board.level <= 6 { 2 } else { 3 };
        let target_max_cost = if board.level <= 7 { 4 } else { 5 };

        let mut candidates: Vec<(i32, String)> = Vec::new();
        for ch in &kb.champions {
            if ch.name == intended_carry || ch.cost < target_min_cost || ch.cost > target_max_cost {
                continue;
            }
            let enemy_held = ledger.get_count(&ch.name);
            if enemy_held >= 3 {
                continue; // 避开同行也在抢的拥挤牌
            }

            let compat = match archetype {
                ItemArchetype::PhysicalCarry => ch.damage_type != "magic" && ch.range >= 3,
                ItemArchetype::MagicCaster => ch.damage_type == "magic" || ch.damage_type == "mixed",
                ItemArchetype::MeleeBruiser => ch.range <= 2,
                ItemArchetype::FlexibleTankOrAny => ch.cost >= 4 || ch.range >= 3,
            };
            if !compat {
                continue;
            }

            let shared_tr = ch.traits.iter().filter(|t| active_tr.contains(*t)).count() as i32;
            let in_shop_or_hand = i32::from(
                board.shop_cards.contains(&ch.name) || owned_copies.get(&ch.name).copied().unwrap_or(0) > 0,
            );
            let in_meta_core = i32::from(
                kb.opgg_decks
                    .iter()
                    .any(|dk| dk.final_units.iter().any(|u| u.name == ch.name && (u.is_core || !u.items.is_empty()))),
            );

            let score = in_shop_or_hand * 25 + in_meta_core * 18 + shared_tr * 10 + (ch.cost as i32) * 3 - enemy_held * 8;
            candidates.push((score, ch.name.clone()));
        }

        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        let salvage_carries: Vec<String> = candidates.into_iter().take(2).map(|(_, n)| n).collect();

        let salvage_deck_hint = salvage_carries.first().and_then(|sc| {
            kb.opgg_decks
                .iter()
                .find(|dk| dk.final_units.iter().any(|u| &u.name == sc && (u.is_core || !u.items.is_empty())))
                .map(|dk| dk.name_cn.clone())
        });

        let salvage_str = if salvage_carries.is_empty() {
            "商店任意无同行高费二星卡".to_string()
        } else {
            salvage_carries.join(" / ")
        };

        let deck_tail = salvage_deck_hint
            .as_ref()
            .map(|d| format!("（可平滑转入【{d}】吃分）"))
            .unwrap_or_default();

        let advice = if let Some(spent) = dry_roll_gold_spent {
            format!(
                "已花 {spent}G 仍未搜出【{intended_carry}】(余 {}G)，切勿上头把钱D干速八！立即将现有【{}】直接换给零同行的【{salvage_str}】打工锁血{deck_tail}",
                board.gold,
                archetype.label()
            )
        } else if pool_exhausted {
            format!(
                "【{intended_carry}】已被同行抽浅卡池！建议拒绝硬撞，直接把【{}】平移给零同行的【{salvage_str}】及时变阵止损{deck_tail}",
                archetype.label()
            )
        } else {
            format!(
                "若启动搜牌运气不好 D 不到【{intended_carry}】：切忌搜穿最后 20G，可直接用【{salvage_str}】无缝承接你的【{}】稳血保前四{deck_tail}",
                archetype.label()
            )
        };

        BailoutPivotPlan {
            is_urgent,
            stuck_unit: intended_carry,
            item_archetype: archetype.label().to_string(),
            salvage_carries,
            salvage_deck_hint,
            advice,
        }
    }

    fn detect_highroll_key_card(kb: &KnowledgeBase, board: &BoardState, ledger: &ScoutLedger) -> Option<String> {
        for cname in &board.shop_cards {
            let Some(ch) = kb.get_champion(cname) else {
                continue;
            };
            let enemy_held = ledger.get_count(cname);
            if ((board.level <= 6 && ch.cost >= 4) || (board.level == 7 && ch.cost >= 5) || ch.cost == 7)
                && enemy_held <= 2
            {
                let ref_deck = kb
                    .opgg_decks
                    .iter()
                    .find(|d| d.final_units.iter().any(|u| &u.name == cname && (u.is_core || !u.items.is_empty())))
                    .map(|d| d.name_cn.clone())
                    .unwrap_or_else(|| format!("{}高上限体系", ch.traits.join("/")));
                return Some(format!(
                    "Lv.{} 提前刷出 {}费 Key 牌【{}】(同行仅{}张)，可直接拿牌围绕【{}】重构多回合上限剧本！",
                    board.level, ch.cost, cname, enemy_held, ref_deck
                ));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn build_priority_hold_list(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        three_star: Option<&ThreeStarReport>,
        bailout: &BailoutPivotPlan,
        top_refs: &[RankedDeckRecommendation],
        next_opp: &NextOpponentPrediction,
    ) -> Vec<PriorityHoldUnit> {
        let mut list: Vec<PriorityHoldUnit> = Vec::new();
        let mut seen = BTreeSet::new();

        // 0. 最高防线：若有存活对手正在冲三星四费/五费/七费，置顶插入【🚨必卡对手3★】拦截牌头像！
        for dt in &next_opp.denial_targets {
            if seen.insert(dt.unit_name.clone()) {
                list.push(PriorityHoldUnit {
                    name: dt.unit_name.clone(),
                    cost: dt.cost,
                    role_tag: format!("🚨卡3★(扣{}张)", dt.copies_you_must_hold),
                    recommended_items: Vec::new(),
                });
            }
        }

        // 1. 若有活跃未死卡的三星高费目标，置顶
        if let Some(rep) = three_star
            && rep.is_mathematically_possible
            && seen.insert(rep.target_name.clone())
        {
            list.push(PriorityHoldUnit {
                name: rep.target_name.clone(),
                cost: rep.cost,
                role_tag: "追3★核心".into(),
                recommended_items: Vec::new(),
            });
        }

        // 2. 若当前正处于非酋霉运止损紧急态，把零同行平替主 C 排在最前
        if bailout.is_urgent {
            for sc in &bailout.salvage_carries {
                if seen.insert(sc.clone()) {
                    let cost = kb.get_champion(sc).map(|c| c.cost).unwrap_or(4);
                    list.push(PriorityHoldUnit {
                        name: sc.clone(),
                        cost,
                        role_tag: "止损平替C".into(),
                        recommended_items: Vec::new(),
                    });
                }
            }
        }

        // 2.5 若本局存在动态随机名单羁绊（如【合奏】每局随机抽取成员），优先置顶其无公式最优核心组合！
        for (tname, members) in &board.match_dynamic_traits {
            if let Some(plan) = kb.solve_dynamic_roster_plan(tname, members) {
                for cu in &plan.best_core_units {
                    if list.len() >= 6 {
                        break;
                    }
                    if seen.insert(cu.clone()) {
                        let cost = kb.get_champion(cu).map(|c| c.cost).unwrap_or(2);
                        let rec_items = if plan.best_backline_driver.as_ref() == Some(cu) {
                            vec!["鬼索的狂暴之刃".into(), "红霸符".into(), "纳什之牙".into()]
                        } else if plan.best_frontline_driver.as_ref() == Some(cu) {
                            vec!["日炎斗篷".into(), "离子火花".into(), "棘刺背心".into()]
                        } else {
                            Vec::new()
                        };
                        list.push(PriorityHoldUnit {
                            name: cu.clone(),
                            cost,
                            role_tag: format!("🎵本局{tname}核"),
                            recommended_items: rec_items,
                        });
                    }
                }
            }
        }

        // 3. 契合参考体系中的核心带装备 C 位与主坦 + 已购未满星主力
        if let Some(best_ref) = top_refs.first() {
            for fu in &best_ref.deck.final_units {
                if (fu.is_core || !fu.items.is_empty()) && seen.insert(fu.name.clone()) {
                    let cost = kb.get_champion(&fu.name).map(|c| c.cost).unwrap_or(4);
                    let r_tag = if kb.get_champion(&fu.name).map(|c| c.range <= 2).unwrap_or(false) && !fu.is_core {
                        "前排主坦".into()
                    } else {
                        "核心Key牌".into()
                    };
                    list.push(PriorityHoldUnit {
                        name: fu.name.clone(),
                        cost,
                        role_tag: r_tag,
                        recommended_items: fu.items.iter().take(3).cloned().collect(),
                    });
                }
            }
            for fu in &best_ref.deck.final_units {
                if list.len() >= 6 {
                    break;
                }
                if seen.insert(fu.name.clone()) {
                    let cost = kb.get_champion(&fu.name).map(|c| c.cost).unwrap_or(3);
                    list.push(PriorityHoldUnit {
                        name: fu.name.clone(),
                        cost,
                        role_tag: "羁绊拼图".into(),
                        recommended_items: Vec::new(),
                    });
                }
            }
        }

        for (uname, &cnt) in owned_copies {
            if list.len() >= 6 {
                break;
            }
            if cnt >= 3 && cnt < 9 && seen.insert(uname.clone()) {
                let cost = kb.get_champion(uname).map(|c| c.cost).unwrap_or(2);
                list.push(PriorityHoldUnit {
                    name: uname.clone(),
                    cost,
                    role_tag: "已购提星".into(),
                    recommended_items: Vec::new(),
                });
            }
        }

        // 顺手附上 1 名非紧急状态下的备选止损平替 C 位，方便玩家心里有底
        if !bailout.is_urgent
            && list.len() < 7
            && let Some(sc) = bailout.salvage_carries.first()
            && seen.insert(sc.clone())
        {
            let cost = kb.get_champion(sc).map(|c| c.cost).unwrap_or(4);
            list.push(PriorityHoldUnit {
                name: sc.clone(),
                cost,
                role_tag: "备选平替".into(),
                recommended_items: Vec::new(),
            });
        }

        let _ = board;
        list.truncate(6);
        list
    }

    fn build_multi_turn_timeline(
        kb: &KnowledgeBase,
        board: &BoardState,
        three_star: Option<&ThreeStarReport>,
        pool_alert: Option<&ContestedPoolAlert>,
        bailout: &BailoutPivotPlan,
        top_refs: &[RankedDeckRecommendation],
    ) -> Vec<TurnMilestone> {
        let mut steps = Vec::with_capacity(3);
        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(4);
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        let max_lvl = xp_dyn.max_level;
        let xp_accel_tag = if xp_dyn.is_accelerated() {
            format!(" [经验加速:{}+{}XP/轮, {}G={}XP]",
                if xp_dyn.active_sources.is_empty() { "标准".to_string() } else { xp_dyn.active_sources.join("+") },
                xp_dyn.passive_xp_per_round,
                xp_dyn.buy_gold_cost,
                xp_dyn.buy_xp_gain
            )
        } else {
            String::new()
        };

        // 情形 1：霉运止损紧急剧本
        if bailout.is_urgent {
            let salv = bailout.salvage_carries.join("/");
            steps.push(TurnMilestone {
                stage_window: format!("当前 {} (立即止损停搜)", board.stage),
                action_plan: format!(
                    "立刻停止硬搜【{}】！买下【{}】承接现有{}稳住血线，保住剩余金币底仓",
                    bailout.stuck_unit,
                    if salv.is_empty() { "现成二星4费" } else { &salv },
                    bailout.item_archetype
                ),
            });
            steps.push(TurnMilestone {
                stage_window: "未来 2~3 回合 (回血攒息)".into(),
                action_plan: "不再刷新商店，连续 2~3 回合纯吃利息回升至 30~50G，选秀优先补前排肉装与破甲/重伤".into(),
            });
            steps.push(TurnMilestone {
                stage_window: format!("后续拉 Lv.{} (吃分封顶)", (board.level + 1).min(max_lvl)),
                action_plan: "靠平替主C苟进前四决赛圈后拉高人口，用无同行高费传说二星替换低费挂件争前三".into(),
            });
            return steps;
        }

        // 情形 1.5：本局已激活每局随机名单羁绊（如【合奏】）的无公式定制运营剧本
        for (tname, members) in &board.match_dynamic_traits {
            if !members.is_empty()
                && let Some(plan) = kb.solve_dynamic_roster_plan(tname, members)
                && let Some(rule) = kb.season_rules.dynamic_roster_traits.get(tname)
            {
                let bridges = plan
                    .bridge_units
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join("/");
                steps.push(TurnMilestone {
                    stage_window: format!("当前 {} (本局随机{tname}过渡)", board.stage),
                    action_plan: format!(
                        "脱离固定棋谱！用【{}】+ 桥梁【{}】开 {tname}，高频装给【{}】狂刷叠层白嫖复制体",
                        plan.best_core_units.join("/"),
                        if bridges.is_empty() { "前排坦位" } else { &bridges },
                        plan.best_backline_driver
                            .as_deref()
                            .or(plan.best_frontline_driver.as_deref())
                            .unwrap_or("高频合奏C")
                    ),
                });
                steps.push(TurnMilestone {
                    stage_window: format!("中期蓄力 ~ 拉 Lv.8/9{xp_accel_tag}"),
                    action_plan: format!(
                        "靠每 {} 层掉落的复制体省钱提星稳血，严守 50G 利息快速拉人口并推进 PVP {} 层门槛",
                        rule.procs_per_copy_drop.max(1),
                        rule.unlock_proc_target
                    ),
                });
                let unlock_lvl = rule.unlock_min_level.max(9).min(max_lvl);
                steps.push(TurnMilestone {
                    stage_window: format!("冲顶 Lv.{unlock_lvl} (终极核心封顶)"),
                    action_plan: if rule.unlocks_champion.is_empty() {
                        format!("拉升 Lv.{unlock_lvl} 补齐 5 {tname} 与二星高费传说卡封顶吃鸡")
                    } else {
                        format!(
                            "升至 Lv.{unlock_lvl} 且满 {} 层即解锁【{}】(首次刷新保底必出)！留足本金冲二星/三星封顶",
                            rule.unlock_proc_target, rule.unlocks_champion
                        )
                    },
                });
                return steps;
            }
        }

        // 情形 2：低费赌狗体系的多回合剧本
        if let Some(alert) = pool_alert
            && alert.cost <= 3
            && matches!(alert.action, ContestedAction::LowCostPeakWindow | ContestedAction::PreemptRollNow)
        {
            let opt_lvl = EconomyEngine::optimal_roll_level(kb, alert.cost);
            let odd_pct = kb.get_shop_odd(opt_lvl, alert.cost) * 100.0;
            steps.push(TurnMilestone {
                stage_window: format!("当前 ~ Lv.{opt_lvl} 峰值期 ({odd_pct:.0}%出率)"),
                action_plan: alert.advice.clone(),
            });
            steps.push(TurnMilestone {
                stage_window: format!("【{}】成 3★ 当回合", alert.unit_name),
                action_plan: "核心三星达成后立刻停D存钱！一分钱不再刷低费池，吃满 50G 利息追赶人口差".into(),
            });
            steps.push(TurnMilestone {
                stage_window: "阶段 4-5 ~ 5-3 (补高费上限)".into(),
                action_plan: "连拉 Lv.8 / Lv.9 补齐高阶羁绊与二星 5 费橙卡副 C，防止大后期单核乏力".into(),
            });
            return steps;
        }

        // 情形 3：大后期追三星 5费/7费剧本
        if stage_major >= 5 || board.level >= 9 {
            if let Some(rep) = three_star {
                steps.push(TurnMilestone {
                    stage_window: format!("当前 {} (Lv.{})", board.stage, board.level),
                    action_plan: rep
                        .tactical_actions
                        .first()
                        .cloned()
                        .unwrap_or_else(|| rep.level_vs_roll_advice.clone()),
                });
                steps.push(TurnMilestone {
                    stage_window: "启动前准备 (卡池压缩)".into(),
                    action_plan: format!(
                        "{}；大妮蔻务必捏到只差最后 {} 张再拍！",
                        rep.level_vs_roll_advice,
                        board.duplicators.max(1)
                    ),
                });
                steps.push(TurnMilestone {
                    stage_window: "决胜梭哈回合 (阶段 6+)".into(),
                    action_plan: format!(
                        "确认同行未卡死(当前池余{}/{})且总资金达 P80({}G)时卖非核心挂件一波D穿；否则保二星全员对位吃鸡",
                        rep.pool_remaining_target, rep.pool_size, rep.p80_total_gold
                    ),
                });
                return steps;
            }
        }

        // 情形 4：标准前中期 -> 4阶段启动 -> 5阶段上九的跨阶段全局运营剧本
        let ref_name = top_refs
            .first()
            .map(|r| r.deck.name_cn.as_str())
            .unwrap_or("高契合四费主C体系");
        let has_peer_rush = pool_alert.is_some_and(|a| a.action == ContestedAction::PreemptRollNow);

        if stage_major <= 3 {
            let now_lvl_gold = xp_dyn.gold_to_buy_xp(board.xp_to_next_level_gold);
            let after_2_gold = xp_dyn.net_gold_after_rounds(board.xp_to_next_level_gold, 2, 0);
            let wait_xp_hint = if board.xp_to_next_level_gold > 0 && now_lvl_gold > after_2_gold {
                format!("（当前直升需{now_lvl_gold}G，等2轮自然增长后仅需{after_2_gold}G）")
            } else {
                String::new()
            };
            steps.push(TurnMilestone {
                stage_window: format!("当前 {} ~ 3-7 (过渡蓄力期)", board.stage),
                action_plan: format!(
                    "围绕【{ref_name}】留体系散牌，优先合通用前排装/破甲装保血，不刷商店速攒 50G 利息{wait_xp_hint}"
                ),
            });
            steps.push(TurnMilestone {
                stage_window: if has_peer_rush {
                    "4-1 (同行抢池 · 提前1回合启动!)".into()
                } else {
                    "4-1 ~ 4-2 (拉 Lv.8 核心启动窗)".into()
                },
                action_plan: if has_peer_rush {
                    "检测到同行竞争！4-1 提前拉 Lv.8 并打破50G下探至 20G 抢先搜出核心二星锁卡池".into()
                } else {
                    "升 Lv.8 大搜下探至 20~30G，找齐主力前排与主 C 二星稳血（若D不到主C立即启用下方平替止损C）".into()
                },
            });
            steps.push(TurnMilestone {
                stage_window: format!("4-5 ~ 5-2 (锁血回存上 Lv.9){xp_accel_tag}"),
                action_plan: if xp_dyn.is_accelerated() {
                    format!(
                        "本局经验加速生效（每轮+{}XP，{}G={}XP）：二星锁血后迅速提前拉 Lv.9/Lv.{max_lvl} 用高费传说卡碾压全场！",
                        xp_dyn.passive_xp_per_round, xp_dyn.buy_gold_cost, xp_dyn.buy_xp_gain
                    )
                } else {
                    "主力二星锁血后停搜回存 50G，在 5-2 前后拉 Lv.9 补高费传说卡封顶上限".into()
                },
            });
        } else {
            steps.push(TurnMilestone {
                stage_window: format!("当前 {} (Lv.{} 稳血定型)", board.stage, board.level),
                action_plan: if has_peer_rush {
                    pool_alert.unwrap().advice.clone()
                } else {
                    format!("补齐【{ref_name}】核心二星质量，确保前排与主C穿透装到位稳住血量")
                },
            });
            steps.push(TurnMilestone {
                stage_window: "4-6 ~ 5-2 (经济回蓄拉九)".into(),
                action_plan: "场面能赢过半数对手后立即停D，存利息拉升 Lv.9 解锁高费传说上限".into(),
            });
            steps.push(TurnMilestone {
                stage_window: "阶段 5-5+ (决赛对位与追三)".into(),
                action_plan: "紧盯下轮 3 人候选池的行为习惯针对换位，富余经济冲核心三星或卡死对手高费".into(),
            });
        }

        steps
    }

    #[allow(clippy::too_many_arguments)]
    fn build_if_then_branches(
        kb: &KnowledgeBase,
        board: &BoardState,
        three_star: Option<&ThreeStarReport>,
        pool_alert: Option<&ContestedPoolAlert>,
        bailout: &BailoutPivotPlan,
        highroll_tip: Option<&str>,
        next_opp: &NextOpponentPrediction,
    ) -> Vec<String> {
        let mut branches = Vec::new();
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);

        // 分支 0：商店当场刷出了对手正在追三星四费/五费的目标牌 -> 首行立刻高亮拦截！
        for dt in &next_opp.denial_targets {
            if board.shop_cards.contains(&dt.unit_name) {
                branches.push(format!(
                    "【🛑商店紧急拦截】当前商店刷出了【{}】！请立即买下扣在备战席（需扣{}张），物理卡死【{}】的三星{}费！",
                    dt.unit_name, dt.copies_you_must_hold, dt.opponent_name, dt.cost
                ));
            }
        }

        // 动态经验法则硬约束（禁买溢出经验 / 无损利息预升级 / 备战席经验海克斯纪律）
        if board.level < xp_dyn.max_level {
            if xp_dyn.forbid_buy_xp_now(board.xp_to_next_level_gold) {
                branches.push(format!(
                    "【🚫禁按F防亏钱】距升 Lv.{} 仅差 {}XP ≤ 下轮自动增长(+{}XP)，下回合开局免费自动升级，现在按 F 纯亏 {}G！",
                    board.level + 1,
                    board.xp_to_next_level_gold,
                    xp_dyn.passive_xp_per_round,
                    xp_dyn.buy_gold_cost
                ));
            } else if xp_dyn.can_pre_level_without_interest_loss(board.gold, board.xp_to_next_level_gold) {
                branches.push(format!(
                    "【✨无损利息预升级】当前 {}G 尾数够花 {}G 按 1 次 F(+{}XP)，不损整十利息且下轮开局自动升 Lv.{} 提前白嫖高费商店！",
                    board.gold,
                    xp_dyn.buy_gold_cost,
                    xp_dyn.buy_xp_gain,
                    board.level + 1
                ));
            }
            match xp_dyn.bench_constraint {
                BenchXpConstraint::EmptyBench => branches.push(
                    "【🧠空备战席+XP纪律】回合结束前务必卖掉或上场备战席全部弈子，稳拿海克斯额外经验！".into(),
                ),
                BenchXpConstraint::FullBench => branches.push(
                    "【🧠满备战席+XP纪律】回合结束前务必用低费牌塞满备战席 9 格，稳拿海克斯额外经验！".into(),
                ),
                BenchXpConstraint::NoLooseItems => branches.push(
                    "【🧠无散装+XP纪律】回合结束前务必将装备席散件合掉或穿给打工卡，稳拿海克斯额外经验！".into(),
                ),
                BenchXpConstraint::None => {}
            }
        }

        // 分支 1：运气不好 D 不到 Key 牌的平替止损预案（永远保底给出！）
        branches.push(format!("【非酋D不到牌预案】{}", bailout.advice));

        // 分支 2：天胡白嫖或对手卡牌预警
        if let Some(denial) = next_opp.denial_hold_alerts.first() {
            branches.push(format!("【🚨紧急卡牌防守】{denial}"));
        }
        if let Some(hr) = highroll_tip {
            branches.push(format!("【天胡变阵机会】{hr}"));
        }

        // 分支 3：掉血容错或同行/追三应变
        if board.hp > 38 {
            branches.push(
                "【掉血应急红线】若后续连败跌破 35HP，立即作废存钱拉级计划，当回合搜干保二星活命".into(),
            );
        } else if let Some(rep) = three_star
            && !rep.is_mathematically_possible
            && !rep.alternative_targets.is_empty()
        {
            branches.push(format!(
                "【死卡换标】{}已被卡死，切勿卖阵，改留零同行备选【{}】",
                rep.target_name,
                rep.alternative_targets.join("/")
            ));
        } else if let Some(alert) = pool_alert
            && alert.enemy_copies > 0
        {
            branches.push(format!(
                "【同行动态】当前同行已占 {} 张【{}】(池余{}/{})，若其先成三星请直接转高人口二星橙卡",
                alert.enemy_copies, alert.unit_name, alert.pool_remaining, alert.pool_size
            ));
        }

        branches
    }

    fn rank_reference_decks(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
    ) -> Vec<RankedDeckRecommendation> {
        let mut present_names: BTreeSet<String> = owned_copies.keys().cloned().collect();
        for s in &board.shop_cards {
            present_names.insert(s.clone());
        }

        let mut ranked: Vec<RankedDeckRecommendation> = kb
            .opgg_decks
            .iter()
            .map(|dk| {
                let mut matched = Vec::new();
                let mut overlap_score = 0.0f32;
                let mut contested_penalty = 0.0f32;

                for fu in &dk.final_units {
                    let owned_cnt = owned_copies.get(&fu.name).copied().unwrap_or(0);
                    if owned_cnt > 0 || present_names.contains(&fu.name) {
                        matched.push(fu.name.clone());
                        let base_w = if fu.is_core || !fu.items.is_empty() { 14.0 } else { 6.5 };
                        let copy_bonus = (owned_cnt.min(6) as f32) * 2.2;
                        overlap_score += base_w + copy_bonus;
                    }
                    let enemy_held = ledger.get_count(&fu.name);
                    if enemy_held > 0 && (fu.is_core || !fu.items.is_empty()) {
                        contested_penalty += (enemy_held as f32) * 5.5;
                    }
                }
                for mu in &dk.middle_units {
                    if present_names.contains(mu) && !matched.contains(mu) {
                        matched.push(mu.clone());
                        overlap_score += 3.5;
                    }
                }

                let tier_bonus = if dk.op_tier == "OP" { 9.0 } else { 4.0 };
                let stat_score = ((4.6 - dk.avg_placement).max(0.0) * 16.0) + tier_bonus;
                let learned_adj = learned_offsets.get(&dk.id).copied().unwrap_or(0.0);
                let total_score = overlap_score + stat_score - contested_penalty + learned_adj;

                let cores: Vec<String> = dk
                    .final_units
                    .iter()
                    .filter(|u| u.is_core || !u.items.is_empty())
                    .take(3)
                    .map(|u| {
                        if u.items.is_empty() {
                            format!("{}({}★)", u.name, u.tier)
                        } else {
                            format!("{}({}★:{})", u.name, u.tier, u.items.join("+"))
                        }
                    })
                    .collect();

                RankedDeckRecommendation {
                    deck: dk.clone(),
                    fit_score: (total_score * 10.0).round() / 10.0,
                    matched_units: matched,
                    core_build_summary: cores.join(" | "),
                    learned_weight_offset: learned_adj,
                }
            })
            .collect();

        ranked.sort_by(|a, b| b.fit_score.total_cmp(&a.fit_score));
        ranked.truncate(3);
        ranked
    }

    #[allow(clippy::too_many_arguments)]
    fn decide_primary_goal(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        three_star: Option<&ThreeStarReport>,
        pool_alert: Option<&ContestedPoolAlert>,
        bailout: &BailoutPivotPlan,
        highroll_pivot_tip: Option<&str>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        next_opp: &NextOpponentPrediction,
    ) -> PrimaryGoalDecision {
        // 1. 运气差 D 不到核心牌 / 卡池已被抽空 -> 最高优触发及时止损平替变阵！
        if bailout.is_urgent {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::BailoutPivot,
                badge: format!("及时止损变阵 · 平替【{}】", bailout.salvage_carries.join("/")),
                action_text: bailout.advice.clone(),
            };
        }

        // 2. 特殊棱彩/赛季机制硬性控场或人头漏斗（零硬编码，由 SpecialQuestInsight.action_kind 动态驱动）
        for q in quests {
            match q.action_kind {
                QuestActionKind::ForceLossControl => {
                    let act = q
                        .solver_recommendations
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "本轮序列要求【必败】！请将主C沉底围死或暂拆输出装防误赢".into());
                    return PrimaryGoalDecision {
                        kind: PrimaryGoalKind::AdjustPositioning,
                        badge: if q.short_badge.is_empty() {
                            "调整站位 · 严格控败步".into()
                        } else {
                            q.short_badge.clone()
                        },
                        action_text: act,
                    };
                }
                QuestActionKind::KillFunnelItems => {
                    if let Some(rec) = q.solver_recommendations.iter().find(|r| r.contains("人头漏斗化")) {
                        return PrimaryGoalDecision {
                            kind: PrimaryGoalKind::AdjustItems,
                            badge: if q.short_badge.is_empty() {
                                "调整装备 · 棱彩人头漏斗".into()
                            } else {
                                q.short_badge.clone()
                            },
                            action_text: rec.clone(),
                        };
                    }
                }
                _ => {}
            }
        }

        // 3. 追三星 5费/7费达到 Green 稳妥梭哈窗口
        if let Some(rep) = three_star
            && rep.is_mathematically_possible
            && rep.status == ChaseStatus::Green
            && rep.copies_needed_from_shop > 0
        {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: format!("梭哈搜牌 · 追三星{}", rep.target_name),
                action_text: rep
                    .tactical_actions
                    .first()
                    .cloned()
                    .unwrap_or_else(|| format!("资金已覆盖 P80 稳妥线({}G)，全速D出三星【{}】！", rep.p80_total_gold, rep.target_name)),
            };
        }

        // 4. 零和卡池：同行竞争提前下探抢卡池 / 低费赌狗概率峰值提前启动
        if let Some(alert) = pool_alert {
            match alert.action {
                ContestedAction::PreemptRollNow => {
                    return PrimaryGoalDecision {
                        kind: PrimaryGoalKind::RollSearch,
                        badge: format!("提前搜牌抢卡池 · {}", alert.unit_name),
                        action_text: alert.advice.clone(),
                    };
                }
                ContestedAction::LowCostPeakWindow => {
                    return PrimaryGoalDecision {
                        kind: PrimaryGoalKind::RollSearch,
                        badge: format!("低费峰值启动 · {}费{}", alert.cost, alert.unit_name),
                        action_text: alert.advice.clone(),
                    };
                }
                ContestedAction::PivotAway | ContestedAction::SafePace => {}
            }
        }

        // 5. 提前白嫖到高费 Key 牌灵活转阵
        if let Some(pivot) = highroll_pivot_tip {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::LevelUp,
                badge: "拿天胡Key牌 · 升级重构上限".into(),
                action_text: pivot.to_string(),
            };
        }

        // 6. 残血锁血警报
        let one_star_allies = board.ally_units.iter().filter(|u| u.star == 1).count();
        if board.hp <= 36 && (one_star_allies >= 1 || matchup.win_probability_pct < 48.0) && board.gold >= 14 {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: "残血紧急搜牌锁血".into(),
                action_text: format!(
                    "当前仅 {}HP 且预估胜率 {:.0}%(场上仍有{}张1星)，切勿贪50G利息，立即下探搜出主力二星锁血！",
                    board.hp, matchup.win_probability_pct, one_star_allies
                ),
            };
        }

        // 7. 致命穿透 / 减抗装备短板
        if let Some(pen_issue) = matchup
            .physics_reasons
            .iter()
            .find(|r| r.contains("穿透缺失") || r.contains("减抗缺失"))
        {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::AdjustItems,
                badge: "优先合成穿透/重伤装".into(),
                action_text: pen_issue.clone(),
            };
        }

        // 8. 针对下轮对手固定站位习惯 / 刺客切后排调整站位
        if matchup.enemy_stats.has_backline_diver || next_opp.has_diver_in_pool {
            let diver_msg = if !next_opp.behavior_counter_headline.is_empty() {
                next_opp.behavior_counter_headline.clone()
            } else {
                matchup
                    .positioning_adjustments
                    .first()
                    .cloned()
                    .unwrap_or_else(|| {
                        format!(
                            "下轮候选对手含刺客切后排威胁！请将主C【{}】换至安全侧并在原底角放诱饵挂件",
                            matchup.ally_stats.primary_carry_name
                        )
                    })
            };
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::AdjustPositioning,
                badge: "调整站位 · 防切与针对对手习惯".into(),
                action_text: diver_msg,
            };
        }

        // 9. 常规多回合存钱上人口节奏
        let highest_core_cost = owned_copies
            .keys()
            .filter_map(|n| kb.get_champion(n).map(|c| c.cost))
            .max()
            .unwrap_or(4);

        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        if board.level < xp_dyn.max_level {
            let next_lvl = board.level + 1;
            let interest = (board.gold / 10).clamp(0, 5);
            let real_lvl_cost = xp_dyn.gold_to_buy_xp(board.xp_to_next_level_gold.max(16));
            let crossover = EconomyEngine::evaluate_level_up_crossover(
                kb,
                board.level,
                real_lvl_cost,
                board.gold,
                highest_core_cost.max(4),
            );
            let xp_tip = if xp_dyn.forbid_buy_xp_now(board.xp_to_next_level_gold) {
                format!(" [距升仅{}XP，禁按F等下轮免费升！]", board.xp_to_next_level_gold)
            } else if xp_dyn.is_accelerated() {
                format!(" [本局+{}/轮, {}G={}XP]", xp_dyn.passive_xp_per_round, xp_dyn.buy_gold_cost, xp_dyn.buy_xp_gain)
            } else {
                String::new()
            };
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::LevelUp,
                badge: format!("多回合存钱运营 · 拉 Lv.{next_lvl}"),
                action_text: format!(
                    "场面可稳血(胜率{:.0}%，利息+{interest}G/轮){xp_tip}：按时间轴只留目标牌吃利息拉 Lv.{next_lvl} ({crossover})",
                    matchup.win_probability_pct
                ),
            };
        }

        PrimaryGoalDecision {
            kind: PrimaryGoalKind::RollSearch,
            badge: format!("Lv.{} 封顶搜传说二星/追三", xp_dyn.max_level),
            action_text: format!(
                "已达 Lv.{} 封顶人口(当前 {}G)：全力搜高费传说卡升星并针对下轮候选对手行为习惯微调站位",
                xp_dyn.max_level, board.gold
            ),
        }
    }
}
