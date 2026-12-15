use crate::combat_sim::{CombatMatchupReport, SurvivalUrgencyTier};
use crate::economy::{
    ChaseStatus, ContestedAction, ContestedPoolAlert, EconomicCurveReport, EconomyEngine,
    StabilizationCheckpoint, ThreeStarReport,
};
use crate::kb::{BenchXpConstraint, IntentUpdateAction, KnowledgeBase, OpggMetaDeck};
use crate::matchmaking::NextOpponentPrediction;
use crate::quest_solver::{QuestActionKind, SpecialQuestInsight};
use crate::state::{BaseStrategyIntent, BoardState, ScoutLedger};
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
    /// 当前生效的全周期基本策略基调标签（如 "真实伤害 · 亚索/阿卡丽 (玩家主动定调)"）
    pub active_strategy_label: String,
    /// 3-2 / 4-2 海克斯与卡池弹性摇摆变阵提示（当海克斯或卡池出现更优路线时动态触发）
    pub augment_flex_tip: Option<String>,
    /// 整十利息阶梯 & 未来 3 回合经济曲线报告
    pub econ_curve: EconomicCurveReport,
    /// Key 牌 2★/3★ 锁血数学期望 & 配合装备合成的实战物理协同报告
    pub stabilization: StabilizationCheckpoint,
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
    /// 解析当前局面的有效基本策略基调（综合 1.本次玩家提问指令 > 2.本局持久化意图 > 3.场上真实激活的主羁绊自然定阵）
    pub fn resolve_effective_intent(
        kb: &KnowledgeBase,
        board: &BoardState,
        user_question: Option<&str>,
    ) -> BaseStrategyIntent {
        if let Some(q) = user_question {
            match kb.parse_user_strategy_intent(q) {
                IntentUpdateAction::Set(intent) => return intent,
                IntentUpdateAction::Clear => return BaseStrategyIntent::default(),
                IntentUpdateAction::NoChange => {}
            }
        }
        if board.base_intent.is_active() {
            return board.base_intent.clone();
        }
        // 前期自然定阵：若左侧羁绊栏已激活 >=2 人的核心特质（非单人独有羁绊），自动将其作为弹性基本路线
        let mut best_auto_trait: Option<(u8, String)> = None;
        for (tname, &cnt) in &board.active_traits {
            if cnt >= 2
                && kb
                    .champions
                    .iter()
                    .filter(|c| c.traits.contains(tname))
                    .count()
                    >= 4
                && best_auto_trait.as_ref().is_none_or(|(bc, _)| cnt > *bc)
            {
                best_auto_trait = Some((cnt, tname.clone()));
            }
        }
        if let Some((cnt, tr)) = best_auto_trait {
            return BaseStrategyIntent {
                target_trait: Some(tr),
                target_carry: None,
                source_note: format!("场上已激活({cnt})羁绊自动定调"),
                user_explicit: false,
            };
        }
        BaseStrategyIntent::default()
    }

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
        let effective_intent = Self::resolve_effective_intent(kb, board, user_question);

        // 1. 计算主线构筑与参考体系（若玩家指定或前期定了任意羁绊如【真实伤害】，即使不在 OP.GG 10套榜内也通过第一性原理现场构建置顶！）
        let top_recommendations = Self::rank_reference_decks(
            kb,
            board,
            &owned_copies,
            ledger,
            learned_offsets,
            &effective_intent,
        );

        let active_strategy_label = if effective_intent.is_active() {
            format!(
                "{} ({})",
                effective_intent.summary_label(),
                effective_intent.source_note
            )
        } else if let Some(top) = top_recommendations.first() {
            format!("{} (按来牌动态契合)", top.deck.name_cn)
        } else {
            "灵活连胜/连败蓄息待定阵".to_string()
        };

        // 2. 评估共享卡池同行抢牌压力与低费概率峰值窗口
        let pool_alert = EconomyEngine::evaluate_dynamic_pool_pressure(kb, board, ledger);

        // 3. 检测 3-2 / 4-2 海克斯强化弹性摇摆窗口 & 越级白嫖高费核心 Key 牌
        let augment_flex_tip = Self::evaluate_augment_flex_pivot(
            kb,
            board,
            ledger,
            &effective_intent,
            pool_alert.as_ref(),
        );
        let highroll_pivot_tip = if effective_intent.user_explicit {
            // 玩家已明确指定本局路线时，仅提示与主线羁绊契合的白嫖高费卡，绝不乱劝转无关体系
            Self::detect_highroll_key_card_filtered(kb, board, ledger, &effective_intent)
        } else {
            Self::detect_highroll_key_card(kb, board, ledger)
        };

        // 4. 计算「运气不好 D 不到 Key 牌」装备兼容平替止损方案（仅在真正 D 牌受阻或玩家主动询问止损/变阵时才升为紧急态！）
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

        // 5. 构建 100% 纯净的跨回合持续留牌头像与目标装备清单（绝不混入无关体系废卡！）
        let priority_hold_units = Self::build_priority_hold_list(
            kb,
            board,
            &owned_copies,
            three_star,
            &bailout_plan,
            &top_recommendations,
            next_opp,
        );

        // 6. 精确计算整十利息阶梯、未来 3 回合经济曲线、以及 Key 牌 2★/3★ 锁血数学期望 × 装备合成实战物理效果！
        let shop_hits: Vec<String> = board
            .shop_cards
            .iter()
            .filter(|s| priority_hold_units.iter().any(|h| &h.name == *s))
            .cloned()
            .collect();
        let econ_curve = EconomyEngine::evaluate_economic_curve(kb, board, &shop_hits);
        let stabilization = EconomyEngine::evaluate_stabilization_checkpoint(
            kb,
            board,
            ledger,
            &econ_curve,
            top_recommendations.first().map(|r| &r.deck),
        );

        // 7. 裁决核心解惑结论 / 首要战略方向
        let primary_goal = Self::decide_primary_goal(
            kb,
            board,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            highroll_pivot_tip.as_deref(),
            augment_flex_tip.as_deref(),
            &econ_curve,
            &stabilization,
            matchup,
            quests,
            next_opp,
        );

        // 8. 生成全周期 3 段时间轴剧本（前期定阵蓄息 → 中期期望锁血×装备效果 → 后期富裕卖卡抽三星4/5/7费）+ If-Then 动态应变分支
        let timeline_playbook = Self::build_multi_turn_timeline(
            kb,
            board,
            &effective_intent,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            &econ_curve,
            &stabilization,
            &top_recommendations,
        );
        let if_then_branches = Self::build_if_then_branches(
            kb,
            board,
            three_star,
            pool_alert.as_ref(),
            &bailout_plan,
            highroll_pivot_tip.as_deref(),
            augment_flex_tip.as_deref(),
            &econ_curve,
            matchup,
            next_opp,
        );

        DynamicMetaReport {
            active_strategy_label,
            augment_flex_tip,
            econ_curve,
            stabilization,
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

    /// 3-2 / 4-2 海克斯与卡池弹性摇摆评估器：
    /// 前期定下的基本策略并非死锁一局！当选到了新羁绊纹章/专属海克斯/强力拉人口经济海克斯，或原路线被同行严重抽干时，主动给出装备无缝平移的弹性变阵建议！
    fn evaluate_augment_flex_pivot(
        kb: &KnowledgeBase,
        board: &BoardState,
        _ledger: &ScoutLedger,
        intent: &BaseStrategyIntent,
        pool_alert: Option<&ContestedPoolAlert>,
    ) -> Option<String> {
        // 1. 检查已选海克斯中是否出现了与当前基本路线不同的其他大羁绊转职纹章 / 之冕 / 专属词条
        for aug_name in &board.active_augments {
            for tr in &kb.traits {
                if tr.name.chars().count() >= 2
                    && aug_name.contains(&tr.name)
                    && intent.target_trait.as_deref() != Some(tr.name.as_str())
                {
                    if let Some(alt_deck) = kb.build_dynamic_trait_deck(Some(&tr.name), None) {
                        let cores: Vec<String> = alt_deck
                            .final_units
                            .iter()
                            .filter(|u| u.is_core)
                            .map(|u| u.name.clone())
                            .collect();
                        return Some(format!(
                            "🔄 海克斯弹性变阵窗口：检测到你拥有【{aug_name}】！可从原基调平滑摇摆至高上限【{}】（核心：{}），复用现有通用装备吃满纹章/专属红利！",
                            alt_deck.name_cn,
                            cores.join("/")
                        ));
                    }
                }
            }
        }

        // 2. 若前期定了低费赌狗路线，但在 3-2 / 4-2 拿到了强力高人口经验海克斯（如《升级咯！》《上进心》《清晰头脑》），建议弹性切入高人口 4/5 费主C上限！
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        if xp_dyn.is_accelerated()
            && let Some(tc) = &intent.target_carry
            && let Some(ch) = kb.get_champion(tc)
            && ch.cost <= 2
        {
            return Some(format!(
                "🔄 经验海克斯弹性升维：当前本局拥有经验加速（+{}XP/轮, {}G={}XP），继续卡低级赌{}费【{tc}】会被快速挤出概率窗！建议不赌3★，直接借经验优势速拉 Lv.8/9 转同羁绊 4/5 费主 C 冲顶！",
                xp_dyn.passive_xp_per_round, xp_dyn.buy_gold_cost, xp_dyn.buy_xp_gain, ch.cost
            ));
        }

        // 3. 若前期定下的主 C 已被同行抽浅卡池
        if let Some(alert) = pool_alert
            && alert.action == ContestedAction::PivotAway
        {
            return Some(format!(
                "🔄 同行撞车弹性变阵：原定核心【{}】已被同行抢占 {} 张(池仅余 {})，建议不再死磕原路线，启用下方装备兼容平替 C 摇摆锁血！",
                alert.unit_name, alert.enemy_copies, alert.pool_remaining
            ));
        }

        None
    }

    fn detect_highroll_key_card_filtered(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        intent: &BaseStrategyIntent,
    ) -> Option<String> {
        let target_tr = intent.target_trait.as_deref()?;
        for cname in &board.shop_cards {
            let Some(ch) = kb.get_champion(cname) else {
                continue;
            };
            if !ch.traits.iter().any(|t| t == target_tr) {
                continue;
            }
            let enemy_held = ledger.get_count(cname);
            if ((board.level <= 6 && ch.cost >= 4) || (board.level == 7 && ch.cost >= 5) || ch.cost == 7)
                && enemy_held <= 2
            {
                return Some(format!(
                    "Lv.{} 提前白嫖到本家 {}费 Key 牌【{}】！立即拿下锁死【{target_tr}】高阶强度并加速存钱拉级！",
                    board.level, ch.cost, cname
                ));
            }
        }
        None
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

        // 2.6 若本局拥有《羁绊天梯》或瞄准多羁绊解锁 7 费（如【史密奇】Lv.9 + 9 非单人羁绊）：
        // 既要预留 8 人口防战力崩盘的【4费战士装打工皇(永恩) + 托底双核】，也要顺手预留低费多羁绊桥梁挂件！
        let has_ladder = board
            .active_augments
            .iter()
            .any(|a| a.contains("羁绊天梯") || a.contains("羁绊追踪"))
            || board.active_special_quest.contains("羁绊天梯");
        let target_multi_7_name = kb
            .season_rules
            .seven_cost_unlocks
            .iter()
            .find(|(cn, r)| {
                r.non_unique_traits_required >= 7
                    && !board.unlocked_7_costs.contains(*cn)
                    && (board.target_three_star == **cn
                        || board.active_special_quest.contains(*cn)
                        || board.base_intent.target_carry.as_deref() == Some(cn.as_str())
                        || board
                            .base_intent
                            .target_trait
                            .as_deref()
                            .is_some_and(|t| r.traits.iter().any(|rt| rt == t)))
            })
            .map(|(cn, _)| cn.clone());

        if let Some(ref u7_name) = target_multi_7_name
            && let Some((holder_4c, bis_7, ranged_4c, tank_4c)) =
                kb.recommend_lv8_stabilization_trio_for_7cost(u7_name)
        {
            if board.level <= 8 && seen.insert(holder_4c.clone()) {
                list.push(PriorityHoldUnit {
                    name: holder_4c,
                    cost: 4,
                    role_tag: format!("⚔️8级穿装打工(转{u7_name})"),
                    recommended_items: bis_7,
                });
            }
            if seen.insert(tank_4c.clone()) {
                list.push(PriorityHoldUnit {
                    name: tank_4c,
                    cost: 4,
                    role_tag: "🛡️8/9级锁血主坦".into(),
                    recommended_items: vec![
                        "石像鬼石板甲".into(),
                        "振奋盔甲".into(),
                        "狂徒铠甲".into(),
                    ],
                });
            }
            if seen.insert(ranged_4c.clone()) {
                list.push(PriorityHoldUnit {
                    name: ranged_4c,
                    cost: 4,
                    role_tag: "🎯8/9级托底主C".into(),
                    recommended_items: vec![
                        "无尽之刃".into(),
                        "最后的轻语".into(),
                        "死亡之刃".into(),
                    ],
                });
            }
        }

        if has_ladder || target_multi_7_name.is_some() {
            let owned_names: Vec<String> = owned_copies.keys().cloned().collect();
            let slots = if target_multi_7_name.is_some() {
                9
            } else {
                (board.level.max(7)) as usize
            };
            let locked_pillars: Vec<String> = board
                .ally_units
                .iter()
                .filter(|u| u.star >= 2 || u.items.len() >= 2)
                .map(|u| u.name.clone())
                .collect();
            let puzzle = kb.solve_combat_weighted_trait_puzzle(
                &locked_pillars,
                &owned_names,
                &board.active_traits,
                &board.match_dynamic_traits,
                slots,
                if target_multi_7_name.is_some() { 9 } else { 8 },
            );
            // 残血禁冲 9 时不再塞低费解锁挂件，全心留四费锁血牌！
            if !(target_multi_7_name.is_some() && board.level < 9 && board.hp <= 26) {
                for (fname, fcost, ftraits) in puzzle.missing_low_cost_fillers.into_iter().take(2) {
                    if fcost <= 3 && seen.insert(fname.clone()) {
                        list.push(PriorityHoldUnit {
                            name: fname,
                            cost: fcost,
                            role_tag: format!("🧬拼图预留({})", ftraits.join("/")),
                            recommended_items: Vec::new(),
                        });
                    }
                }
            }
        }

        // 3. 严格围绕当前选定主线体系（含玩家指定的任意羁绊动态构筑如【真实伤害】）提取核心 C 位、主坦与本家拼图卡（绝不混入无关废卡！）
        if let Some(best_ref) = top_refs.first() {
            for fu in &best_ref.deck.final_units {
                if (fu.is_core || !fu.items.is_empty()) && seen.insert(fu.name.clone()) {
                    let cost = kb.get_champion(&fu.name).map(|c| c.cost).unwrap_or(4);
                    let r_tag = if kb.get_champion(&fu.name).map(|c| c.range <= 2).unwrap_or(false)
                        && (!fu.is_core || fu.items.iter().any(|it| it.contains("甲") || it.contains("板") || it.contains("冕") || it.contains("离子") || it.contains("狂徒")))
                    {
                        "锁血主坦".into()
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
            // 前中期优先把该主线的低费本家过渡牌排在前面，后期优先高费闭环拼图
            let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(3);
            let mut support_units: Vec<&crate::kb::OpggUnitBuild> = best_ref
                .deck
                .final_units
                .iter()
                .filter(|fu| !seen.contains(&fu.name))
                .collect();
            support_units.sort_by_key(|fu| {
                let c = kb.get_champion(&fu.name).map(|x| x.cost as i32).unwrap_or(3);
                let is_intent_tr = i32::from(
                    board
                        .base_intent
                        .target_trait
                        .as_ref()
                        .is_some_and(|tr| kb.get_champion(&fu.name).is_some_and(|ch| ch.traits.contains(tr))),
                );
                // 本家羁绊卡永远最优先；前中期低费过渡优先，4阶段后高费上限优先
                (-is_intent_tr, if stage_major <= 3 { c } else { -c })
            });

            for fu in support_units {
                if list.len() >= 6 {
                    break;
                }
                if seen.insert(fu.name.clone()) {
                    let cost = kb.get_champion(&fu.name).map(|c| c.cost).unwrap_or(3);
                    let is_native = board
                        .base_intent
                        .target_trait
                        .as_ref()
                        .is_some_and(|tr| kb.get_champion(&fu.name).is_some_and(|ch| ch.traits.contains(tr)));
                    list.push(PriorityHoldUnit {
                        name: fu.name.clone(),
                        cost,
                        role_tag: if is_native { "本家必留".into() } else { "羁绊闭环".into() },
                        recommended_items: Vec::new(),
                    });
                }
            }
        }

        if !board.base_intent.user_explicit {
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
        }

        list.truncate(6);
        list
    }

    #[allow(clippy::too_many_arguments)]
    fn build_multi_turn_timeline(
        kb: &KnowledgeBase,
        board: &BoardState,
        intent: &BaseStrategyIntent,
        three_star: Option<&ThreeStarReport>,
        pool_alert: Option<&ContestedPoolAlert>,
        bailout: &BailoutPivotPlan,
        econ_curve: &EconomicCurveReport,
        stabilization: &StabilizationCheckpoint,
        top_refs: &[RankedDeckRecommendation],
    ) -> Vec<TurnMilestone> {
        let mut steps = Vec::with_capacity(3);
        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(3);
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        let max_lvl = xp_dyn.max_level;
        let xp_accel_tag = if xp_dyn.is_accelerated() {
            format!(
                " [经验加速:+{}XP/轮, {}G={}XP]",
                xp_dyn.passive_xp_per_round, xp_dyn.buy_gold_cost, xp_dyn.buy_xp_gain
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
                action_plan: format!(
                    "不再刷新商店，沿经济曲线连续攒息（预计未来3轮回升至 {}/{}/{}G），选秀补前排肉装与破甲/重伤",
                    econ_curve.projected_gold_1_3[0],
                    econ_curve.projected_gold_1_3[1],
                    econ_curve.projected_gold_1_3[2]
                ),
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
                    stage_window: format!("当前 {} (本局随机{tname}定阵蓄息)", board.stage),
                    action_plan: format!(
                        "脱离固定棋谱！用【{}】+ 桥梁【{}】开 {tname}，高频装给【{}】狂刷叠层白嫖复制体（{}）",
                        plan.best_core_units.join("/"),
                        if bridges.is_empty() { "前排坦位" } else { &bridges },
                        plan.best_backline_driver
                            .as_deref()
                            .or(plan.best_frontline_driver.as_deref())
                            .unwrap_or("高频合奏C"),
                        econ_curve.shop_buy_interest_note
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
                    stage_window: format!("冲顶 Lv.{unlock_lvl} (富裕经济追三星7费)"),
                    action_plan: if rule.unlocks_champion.is_empty() {
                        format!("拉升 Lv.{unlock_lvl} 补齐 5 {tname} 与二星高费传说卡封顶吃鸡")
                    } else {
                        format!(
                            "升至 Lv.{unlock_lvl} 且满 {} 层即解锁【{}】(首刷必出)！后期经济富裕时可卖过渡挂件冲三星7费终结比赛",
                            rule.unlock_proc_target, rule.unlocks_champion
                        )
                    },
                });
                return steps;
            }
        }

        // 提取主线名称与羁绊专属特殊运营机制提示（例如【真实伤害】A/B面攒闪耀值、【心之钢】控血收菜等）
        let ref_deck_opt = top_refs.first().map(|r| &r.deck);
        let ref_name = ref_deck_opt
            .map(|d| d.name_cn.as_str())
            .unwrap_or("主线核心阵容");
        let trait_special_hint = intent
            .target_trait
            .as_deref()
            .and_then(|tname| kb.traits.iter().find(|t| t.name == tname))
            .map(|td| {
                if td.desc.contains("A面") && td.desc.contains("B面") {
                    "（💡机制重点：A面全力保连胜、B面精致控败赚闪耀值，每4回合根据血量抉择兑奖或继续打榜！）"
                } else if td.desc.contains("热度") || td.desc.contains("热力") {
                    "（💡机制重点：早开高层级高能流行并提星刷参与击杀，速叠热度领阶段大奖！）"
                } else {
                    ""
                }
            })
            .unwrap_or("");

        // 情形 2：低费赌狗体系的多回合剧本（融合真实数学期望与装备物理效果）
        if let Some(alert) = pool_alert
            && alert.cost <= 3
            && matches!(alert.action, ContestedAction::LowCostPeakWindow | ContestedAction::PreemptRollNow)
        {
            let opt_lvl = EconomyEngine::optimal_roll_level(kb, alert.cost);
            let odd_pct = kb.get_shop_odd(opt_lvl, alert.cost) * 100.0;
            steps.push(TurnMilestone {
                stage_window: format!("1️⃣ 当前 ~ Lv.{opt_lvl} 峰值搜牌窗 ({odd_pct:.0}%出率)"),
                action_plan: format!(
                    "{}（搜满期望需 ~{}G，单D命中 {:.1}%）",
                    alert.advice,
                    stabilization.expected_stabilize_gold.max(12),
                    stabilization.primary_carry_roll_hit_pct
                ),
            });
            steps.push(TurnMilestone {
                stage_window: format!("2️⃣ 【{}】成型 × 装备锁血质变", alert.unit_name),
                action_plan: if !stabilization.item_synergy_effect.is_empty() {
                    format!("{}；三星达成后立刻停D回存 50G 利息！", stabilization.item_synergy_effect)
                } else {
                    "核心三星达成后立刻停D存钱，吃满 50G 利息追赶人口差".into()
                },
            });
            steps.push(TurnMilestone {
                stage_window: "3️⃣ 后期上人口 & 富裕经济追三星4/5费".into(),
                action_plan: "连拉 Lv.8/9 补齐高阶羁绊；若决赛圈经济极度富裕且同行未卡死，可留无同行4/5费冲三星上限".into(),
            });
            return steps;
        }

        // 情形 3：大后期（5阶段+ 或 Lv.9+）富裕经济冲三星 4费 / 5费 / 7费 决胜剧本
        if (stage_major >= 5 || board.level >= 9)
            && let Some(rep) = three_star
        {
            steps.push(TurnMilestone {
                stage_window: format!("1️⃣ 当前 {} (Lv.{} 富裕经济上限博弈)", board.stage, board.level),
                action_plan: rep
                    .tactical_actions
                    .first()
                    .cloned()
                    .unwrap_or_else(|| rep.level_vs_roll_advice.clone()),
            });
            steps.push(TurnMilestone {
                stage_window: format!("2️⃣ 垫牌压缩分母 (目标: 三星{}费【{}】)", rep.cost, rep.target_name),
                action_plan: format!(
                    "{}；顺手扣住商店同费其他牌垫池，大妮蔻捏到最后 {} 张再拍！",
                    rep.level_vs_roll_advice,
                    board.duplicators.max(1)
                ),
            });
            steps.push(TurnMilestone {
                stage_window: "3️⃣ 决胜回合卖卡梭哈窗口".into(),
                action_plan: format!(
                    "确认同行未卡死(当前池余{}/{})且【现金+卖非核心挂件】≥ P80稳妥线({}G)时，果断卖非核心卡一波D出三星【{}】一锤定音！",
                    rep.pool_remaining_target, rep.pool_size, rep.p80_total_gold, rep.target_name
                ),
            });
            return steps;
        }

        // 情形 4：全周期三段标准弹性剧本（1.前期定基调与利息曲线 → 2.中期数学期望锁血×装备效果 → 3.后期海克斯升维与富裕经济追三星4/5/7费）
        let early_skeleton = ref_deck_opt
            .map(|d| {
                if !d.early_units.is_empty() {
                    d.early_units.join("/")
                } else {
                    d.middle_units.iter().take(4).cloned().collect::<Vec<_>>().join("/")
                }
            })
            .unwrap_or_default();

        if stage_major <= 3 {
            steps.push(TurnMilestone {
                stage_window: format!("1️⃣ 前期定阵 & 利息曲线 (当前 {} ~ 3-6)", board.stage),
                action_plan: format!(
                    "主线围绕【{ref_name}】只留低费骨架【{}】并先合高泛用核心装{trait_special_hint}；{}（3-2/4-2视新海克斯可弹性微调）",
                    if early_skeleton.is_empty() { "本家1~3费过渡卡" } else { &early_skeleton },
                    econ_curve.discipline_headline
                ),
            });
            steps.push(TurnMilestone {
                stage_window: format!("2️⃣ 数学期望锁血节点：{}", stabilization.launch_window),
                action_plan: format!(
                    "{} ➔ 锁血质变：{}",
                    stabilization.budget_verdict, stabilization.item_synergy_effect
                ),
            });
            steps.push(TurnMilestone {
                stage_window: format!("3️⃣ 后期上限 & 富裕追三星4/5/7费 (5阶段+{xp_accel_tag})"),
                action_plan: format!(
                    "锁血后立刻停D回蓄50G上 Lv.9 补高费副C封顶【{ref_name}】；若大后期经济富裕，扫描0同行4费(10张池)/5费/已解锁7费，资金达P80线时可卖非核心卡抽三星终结比赛！"
                ),
            });
        } else {
            steps.push(TurnMilestone {
                stage_window: format!("1️⃣ 当前锁血期望校验 ({} · Lv.{})", board.stage, board.level),
                action_plan: format!(
                    "围绕【{ref_name}】{} {trait_special_hint}",
                    stabilization.budget_verdict,
                ),
            });
            steps.push(TurnMilestone {
                stage_window: "2️⃣ Key 牌升星 × 装备合成锁血效果".into(),
                action_plan: if !stabilization.item_synergy_effect.is_empty() {
                    stabilization.item_synergy_effect.clone()
                } else {
                    format!("补齐【{ref_name}】双核二星与破甲/重伤装稳住血线后立即停D回存利息")
                },
            });
            let late_chase_note = if let Some(rep) = three_star
                && rep.is_mathematically_possible
            {
                format!(
                    "二星锁血后存钱拉 Lv.9；同时重点关注零同行【{}】({}费，池余{}/{})，若后期经济富裕(现金+卖挂件≥{}G)可卖卡博三星上限！",
                    rep.target_name, rep.cost, rep.pool_remaining_target, rep.pool_size, rep.p80_total_gold
                )
            } else {
                "锁血后存利息拉 Lv.9 补二星5费封顶；决赛圈若经济富裕(≥50G+高额场上资产)，可盯住无同行4费/5费/7费卖挂件追三星终结比赛！".into()
            };
            steps.push(TurnMilestone {
                stage_window: format!("3️⃣ 决赛上限 & 卖卡追三星博弈{xp_accel_tag}"),
                action_plan: late_chase_note,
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
        augment_flex_tip: Option<&str>,
        econ_curve: &EconomicCurveReport,
        matchup: &CombatMatchupReport,
        next_opp: &NextOpponentPrediction,
    ) -> Vec<String> {
        let mut branches = Vec::new();
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);

        // 分支 00：若已进入紧急锁血或绝境生死模式，置顶输出【换怪减伤 + 散件零保留】保命物理铁律！
        if let Some(em_dir) = &matchup.survival.emergency_directive {
            branches.push(em_dir.clone());
            branches.push(format!(
                "【⚔️换怪减伤铁律】当前阶段基础扣血 {} 点固定，敌方每少活 1 只棋子你就少掉 1 滴血！站位务必将主C与破甲源集中在敌方前排薄弱侧秒杀脆皮，绝不留散件过夜！",
                matchup.survival.stage_base_dmg
            ));
        }

        // 分支 0：商店当场刷出了对手正在追三星四费/五费的目标牌 -> 首行立刻高亮拦截！
        for dt in &next_opp.denial_targets {
            if board.shop_cards.contains(&dt.unit_name) {
                branches.push(format!(
                    "【🛑商店紧急拦截】当前商店刷出了【{}】！请立即买下扣在备战席（需扣{}张），物理卡死【{}】的三星{}费！",
                    dt.unit_name, dt.copies_you_must_hold, dt.opponent_name, dt.cost
                ));
            }
        }

        // 分支 0.5：当前商店拿牌 vs 整十利息阶梯算账提示
        branches.push(format!("【💰利息与拿牌算账】{}", econ_curve.shop_buy_interest_note));

        // 分支 0.8：3-2 / 4-2 海克斯弹性变阵窗口提示
        if let Some(flex) = augment_flex_tip {
            branches.push(flex.to_string());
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

        // 分支 1：运气不好 D 不到 Key 牌的平替止损预案（永远保底备好 B 计划）
        branches.push(format!("【非酋D不到牌B计划】{}", bailout.advice));

        // 分支 2：天胡白嫖或对手卡牌预警
        if let Some(denial) = next_opp.denial_hold_alerts.first() {
            branches.push(format!("【🚨紧急卡牌防守】{denial}"));
        }
        if let Some(hr) = highroll_tip {
            branches.push(format!("【天胡提上限机会】{hr}"));
        }

        // 分支 3：掉血容错或同行/追三应变
        if board.hp > 38 {
            branches.push(
                "【掉血应急红线】若后续连败跌破 35HP，立即作废存钱计划，提前在当前最高概率等级搜出二星核心保命".into(),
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
                "【同行动态】当前同行已占 {} 张【{}】(池余{}/{})，若其先成三星请直接拉高人口转二星高费C",
                alert.enemy_copies, alert.unit_name, alert.pool_remaining, alert.pool_size
            ));
        }

        branches
    }

    fn summarize_deck_cores(dk: &OpggMetaDeck) -> String {
        dk.final_units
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
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn rank_reference_decks(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
        intent: &BaseStrategyIntent,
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
                let mut intent_trait_count = 0usize;
                let mut has_intent_carry = false;

                for fu in &dk.final_units {
                    let owned_cnt = owned_copies.get(&fu.name).copied().unwrap_or(0);
                    if owned_cnt > 0 || present_names.contains(&fu.name) {
                        matched.push(fu.name.clone());
                        let base_w = if fu.is_core || !fu.items.is_empty() { 14.0 } else { 6.5 };
                        let copy_bonus = (owned_cnt.min(6) as f32) * 2.5;
                        overlap_score += base_w + copy_bonus;
                    }
                    let enemy_held = ledger.get_count(&fu.name);
                    if enemy_held > 0 && (fu.is_core || !fu.items.is_empty()) {
                        contested_penalty += (enemy_held as f32) * 5.5;
                    }
                    if let Some(t_tr) = &intent.target_trait
                        && kb.get_champion(&fu.name).is_some_and(|c| c.traits.contains(t_tr))
                    {
                        intent_trait_count += 1;
                    }
                    if let Some(t_ca) = &intent.target_carry
                        && &fu.name == t_ca
                        && (fu.is_core || !fu.items.is_empty())
                    {
                        has_intent_carry = true;
                    }
                }
                for mu in &dk.middle_units {
                    if present_names.contains(mu) && !matched.contains(mu) {
                        matched.push(mu.clone());
                        overlap_score += 3.5;
                    }
                }

                // 左侧真实激活羁绊与该套阵容的羁绊重合度加分（取代旧的小小英雄假头像匹配！）
                let mut deck_trait_counts: BTreeMap<String, u8> = BTreeMap::new();
                for fu in &dk.final_units {
                    if let Some(ch) = kb.get_champion(&fu.name) {
                        for t in &ch.traits {
                            *deck_trait_counts.entry(t.clone()).or_insert(0) += 1;
                        }
                    }
                }
                for (act_tr, &act_cnt) in &board.active_traits {
                    if let Some(&dk_cnt) = deck_trait_counts.get(act_tr)
                        && dk_cnt >= 2
                    {
                        overlap_score += (act_cnt.min(dk_cnt) as f32) * 8.5;
                    }
                }

                // 玩家意图锚定奖励
                let mut intent_bonus = 0.0f32;
                if intent.target_trait.as_ref().is_some_and(|t| dk.name_cn.contains(t) || intent_trait_count >= 3) {
                    intent_bonus += 165.0 + (intent_trait_count as f32) * 12.0;
                }
                if has_intent_carry {
                    intent_bonus += 140.0;
                }

                let tier_bonus = if dk.op_tier == "OP" { 9.0 } else { 4.0 };
                let stat_score = ((4.6 - dk.avg_placement).max(0.0) * 16.0) + tier_bonus;
                let learned_adj = learned_offsets.get(&dk.id).copied().unwrap_or(0.0);
                let total_score = overlap_score + stat_score + intent_bonus - contested_penalty + learned_adj;

                RankedDeckRecommendation {
                    deck: dk.clone(),
                    fit_score: (total_score * 10.0).round() / 10.0,
                    matched_units: matched,
                    core_build_summary: Self::summarize_deck_cores(dk),
                    learned_weight_offset: learned_adj,
                }
            })
            .collect();

        // 若当前存在基本策略基调（如玩家明确说“想玩真实伤害阵容”或场上已开3真实伤害），而 OP.GG 固定榜中没有对应主羁绊/主C套路，
        // 立即注入第一性原理动态构筑并置顶为第 1 主线，100% 杜绝推荐无关阵容！
        if intent.is_active() {
            let opgg_has_exact_intent = ranked.iter().any(|r| {
                let trait_ok = intent.target_trait.as_ref().is_none_or(|tr| {
                    r.deck.name_cn.contains(tr)
                        || r.deck
                            .final_units
                            .iter()
                            .filter(|u| kb.get_champion(&u.name).is_some_and(|c| c.traits.contains(tr)))
                            .count()
                            >= 4
                });
                let carry_ok = intent.target_carry.as_ref().is_none_or(|ca| {
                    r.deck
                        .final_units
                        .iter()
                        .any(|u| &u.name == ca && (u.is_core || !u.items.is_empty()))
                });
                trait_ok && carry_ok
            });

            if !opgg_has_exact_intent
                && let Some(dyn_deck) = kb.build_dynamic_trait_deck(
                    intent.target_trait.as_deref(),
                    intent.target_carry.as_deref(),
                )
            {
                let matched: Vec<String> = dyn_deck
                    .final_units
                    .iter()
                    .filter(|u| present_names.contains(&u.name))
                    .map(|u| u.name.clone())
                    .collect();
                let summary = Self::summarize_deck_cores(&dyn_deck);
                ranked.push(RankedDeckRecommendation {
                    deck: dyn_deck,
                    fit_score: 999.0,
                    matched_units: matched,
                    core_build_summary: summary,
                    learned_weight_offset: 0.0,
                });
            }
        }

        ranked.sort_by(|a, b| b.fit_score.total_cmp(&a.fit_score));
        ranked.truncate(3);
        ranked
    }

    #[allow(clippy::too_many_arguments)]
    fn decide_primary_goal(
        kb: &KnowledgeBase,
        board: &BoardState,
        three_star: Option<&ThreeStarReport>,
        pool_alert: Option<&ContestedPoolAlert>,
        bailout: &BailoutPivotPlan,
        highroll_pivot_tip: Option<&str>,
        augment_flex_tip: Option<&str>,
        econ_curve: &EconomicCurveReport,
        stabilization: &StabilizationCheckpoint,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        next_opp: &NextOpponentPrediction,
    ) -> PrimaryGoalDecision {
        // 0. 绝境生死线 (0容错一波满入即死，且非野怪喘息回合) -> 最高生存优先级接管！
        if matchup.survival.tier == SurvivalUrgencyTier::LastStandAllIn
            && !matchup.survival.is_pve_breather
        {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: format!(
                    "🔥 绝境0容错 ALL-IN (防满入-{}HP出局)",
                    matchup.survival.max_wipeout_dmg
                ),
                action_text: format!(
                    "当前仅 {}HP ≤ 阶段满入线(-{}HP = 基础{}+敌{}只)！死人吃不到利息，立即花光全部 {}G 至 0G 搜齐二星【{}】、合光所有散件并同侧集火换怪保命！",
                    board.hp,
                    matchup.survival.max_wipeout_dmg,
                    matchup.survival.stage_base_dmg,
                    matchup.survival.est_enemy_board_size,
                    board.gold,
                    if stabilization.key_targets.is_empty() {
                        "场上主力".to_string()
                    } else {
                        stabilization.key_targets.join(" + ")
                    }
                ),
            };
        }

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

        // 3. 后期富裕经济追三星 4费 / 5费 / 7费 达到 Green 稳妥梭哈窗口
        if let Some(rep) = three_star
            && rep.is_mathematically_possible
            && rep.status == ChaseStatus::Green
            && rep.copies_needed_from_shop > 0
        {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: format!("追三星{}费窗口 · {}", rep.cost, rep.target_name),
                action_text: rep
                    .tactical_actions
                    .first()
                    .cloned()
                    .unwrap_or_else(|| format!("资金已覆盖 P80 稳妥线({}G)，可果断冲三星【{}】！", rep.p80_total_gold, rep.target_name)),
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

        // 5. 动态容错紧急锁血警报（完全由阶段基础伤害 + 敌方剩余存活棋子扣血推算的真实容错波数驱动，告别死板固定35HP阈值！）
        if matchup.survival.tier.is_emergency_or_worse() && !matchup.survival.is_pve_breather {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: format!(
                    "🚨 紧急锁血模式 · 余~{:.1}波容错",
                    matchup.survival.expected_tolerance_lives
                ),
                action_text: format!(
                    "当前 {}HP ({})，再输一场即跌入满入斩杀线！立即解除 50G 利息锁，破息下探至 {}G 大搜【{}】并合完散件锁血！",
                    board.hp,
                    matchup.survival.formula_breakdown,
                    matchup.survival.allowed_roll_gold_floor,
                    if stabilization.key_targets.is_empty() {
                        "场上主力二星".to_string()
                    } else {
                        stabilization.key_targets.join(" + ")
                    }
                ),
            };
        }

        // 6. 已到达当前主线的数学期望锁血启动阶段且净搜牌金已达标（如 4-2 Lv.8 净搜牌金 >= 期望线且双核尚未二星）
        let stage_major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        if stage_major >= 4
            && board.level >= stabilization.target_level
            && stabilization.expected_stabilize_gold > 0
            && board.gold >= stabilization.expected_stabilize_gold.min(24)
        {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::RollSearch,
                badge: format!("到达锁血节点 · D双核二星 (期望~{}G)", stabilization.expected_stabilize_gold),
                action_text: format!(
                    "当前 Lv.{} 金币 {}G 已满足锁血期望({}G，单D主C命中{:.1}%)：下探搜齐【{}】完成锁血！",
                    board.level,
                    board.gold,
                    stabilization.expected_stabilize_gold,
                    stabilization.primary_carry_roll_hit_pct,
                    stabilization.key_targets.join(" + ")
                ),
            };
        }

        // 7. 提前白嫖到本家/天胡高费 Key 牌 或 海克斯弹性摇摆提醒
        if let Some(pivot) = highroll_pivot_tip {
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::LevelUp,
                badge: "拿高费Key牌 · 存息拉级".into(),
                action_text: pivot.to_string(),
            };
        }

        // 8. 致命穿透 / 减抗装备短板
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

        // 9. 针对下轮对手固定站位习惯 / 刺客切后排调整站位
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

        // 10. 常规经济曲线蓄息拉人口节奏（彻底废除旧版把存款当搜牌预算的错误公式，改用整十利息曲线 + 锁血期望节点指引！）
        let xp_dyn = EconomyEngine::resolve_xp_dynamics(kb, board);
        if board.level < xp_dyn.max_level {
            let next_lvl = board.level + 1;
            let flex_prefix = if augment_flex_tip.is_some() {
                " [🔄有海克斯变阵可选]"
            } else {
                ""
            };
            let xp_tip = if xp_dyn.forbid_buy_xp_now(board.xp_to_next_level_gold) {
                format!(" [距升仅{}XP，禁按F等下轮免费升！]", board.xp_to_next_level_gold)
            } else if xp_dyn.can_pre_level_without_interest_loss(board.gold, board.xp_to_next_level_gold) {
                format!(" [余钱够花{}G无损利息按1次F预升级！]", xp_dyn.buy_gold_cost)
            } else {
                String::new()
            };
            return PrimaryGoalDecision {
                kind: PrimaryGoalKind::LevelUp,
                badge: format!(
                    "卡+{}G利息运营 · 蓄力拉 Lv.{next_lvl}{flex_prefix}",
                    econ_curve.current_interest
                ),
                action_text: format!(
                    "{}{xp_tip} | 目标锁血节点【{}】(双核期望~{}G)",
                    econ_curve.shop_buy_interest_note,
                    stabilization.launch_window,
                    stabilization.expected_stabilize_gold
                ),
            };
        }

        PrimaryGoalDecision {
            kind: PrimaryGoalKind::RollSearch,
            badge: format!("Lv.{} 封顶搜二星橙卡 / 富裕追三星4·5·7费", xp_dyn.max_level),
            action_text: if let Some(rep) = three_star
                && rep.is_mathematically_possible
            {
                format!(
                    "已达 Lv.{} 封顶({}G)：重点追无同行{}费【{}】(现+可卖共{}G vs P80稳妥{}G，池余{}/{})！",
                    xp_dyn.max_level,
                    board.gold,
                    rep.cost,
                    rep.target_name,
                    rep.total_available_gold,
                    rep.p80_total_gold,
                    rep.pool_remaining_target,
                    rep.pool_size
                )
            } else {
                format!(
                    "已达 Lv.{} 封顶人口(当前 {}G)：搜高费传说二星封顶，若经济富裕可盯无同行4/5/7费卖挂件冲三星！",
                    xp_dyn.max_level, board.gold
                )
            },
        }
    }
}
