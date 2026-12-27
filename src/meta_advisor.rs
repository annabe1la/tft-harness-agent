use crate::combat_sim::{CombatMatchupReport, SurvivalUrgencyTier};
use crate::economy::{
    ChaseStatus, ContestedAction, ContestedPoolAlert, EconomicCurveReport, EconomyEngine,
    StabilizationCheckpoint, ThreeStarReport,
};
use crate::kb::{
    AugmentTacticalCategory, BenchXpConstraint, IntentUpdateAction, KnowledgeBase, OpggMetaDeck,
};
use crate::matchmaking::NextOpponentPrediction;
use crate::quest_solver::{QuestActionKind, SpecialQuestInsight};
use crate::state::{BaseStrategyIntent, BoardState, ScoutLedger};
use crate::unit_compare::UnitCompareEngine;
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

/// 三阶段定阵收敛阶段状态机（1~2阶段灵活看牌摇摆 ➔ 2-7爆装收窄 ➔ 最晚 3-2 自动拍板硬锁防乱跳）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CompCommitmentPhase {
    #[default]
    EarlyFlexScouting,    // 1-2 ~ 2-6：灵活看牌与野怪爆装摇摆期（优先合多路线共用打工神装）
    GoldenDecisionWindow, // 2-7 ~ 3-1：2-7 石头人爆装后收窄准主线，等待 3-2 选海克斯拍板
    LockedMainline,       // 3-2+（或玩家手动锁定 / 2-1 专属纹章提前锁死）：稳态执行主线，不随普通刷牌乱跳
}

/// 现有散件可立即两两合成核心神装的配方指令
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CraftableBisAction {
    pub comp_a: String,
    pub comp_b: String,
    pub crafted_item: String,
    pub target_holder: String,
    pub is_shared_flex: bool,
}

/// 「🧭 这把玩什么」实时来牌 & 野怪爆卡/爆装定阵罗盘报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveCompDirectionReport {
    pub phase: CompCommitmentPhase,
    pub phase_badge: String,
    pub headline: String,
    /// 当前手头散件最优立即合装指令（1~2 阶段优先推荐 Top1/Top2 共用神装，定阵后直合主 C 三神装）
    pub immediate_craft_instruction: Option<String>,
    /// 当弹出装备锻造器三选一 / 四选一时，结合当前 Top1 主推路线给出的精确选装指令
    pub anvil_pick_advice: Option<String>,
    /// 本回合商店 5 张牌的拿牌结论（抓哪些主线牌 / 摇摆过渡牌 / 存钱吃息）
    pub turn_shop_verdict: String,
    /// 当到达 3-2 黄金节点（或提前获得专属纹章/海克斯）满足自动拍板硬锁时，返回需回写持久化的锁定意图
    pub auto_commit_intent: Option<BaseStrategyIntent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedDeckRecommendation {
    pub deck: OpggMetaDeck,
    pub fit_score: f32,
    pub matched_units: Vec<String>,
    pub core_build_summary: String,
    pub learned_weight_offset: f32,
    #[serde(default)]
    pub match_percent: u8,
    #[serde(default)]
    pub shop_buy_now: Vec<String>,
    #[serde(default)]
    pub reward_or_pair_hits: Vec<String>,
    #[serde(default)]
    pub craftable_bis: Vec<CraftableBisAction>,
    #[serde(default)]
    pub matched_existing_items: Vec<String>,
    #[serde(default)]
    pub why_this_deck: String,
}

/// 锁血质量标尺四态判定结果（直击玩家“不知道搜到什么程度算稳血可以停手上人口”的痛点）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum QualityGateState {
    #[default]
    HoldPaceUntilRollLevel, // 🔵 前中期蓄息过渡期：尚未到发力搜牌等级且血量安全，勿乱D浪费利息
    KeepRollingNow,         // 🔴 质量尚未稳血：已在发力级（或血量告急），核心未二星/三星，必须继续搜牌
    SlowRollOnInterest,     // 🟡 卡利息慢搜期：赌狗黄金等级卡50G慢D三星，或仅差单张副核卡30~50G慢补
    StopRollingGoNextLevel, // 🟢 已达锁血质量：立即停止按D，严禁空搜打崩经济，存钱安心上人口！
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QualityChecklistItem {
    pub label: String,
    pub met: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StabilizationQualityGate {
    pub state: QualityGateState,
    pub status_badge: String,
    pub headline: String,
    pub checklist: Vec<QualityChecklistItem>,
    pub action_verdict: String,
}

/// 海克斯强化三选一单卡裁决档位
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AugmentPickVerdict {
    #[default]
    TopPick,    // ★ 首选推荐
    ViableFlex, // 次选可拿
    AvoidTrap,  // ⚠️ 避坑不拿
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RankedAugmentOption {
    pub slot_label: String, // "左卡" / "中卡" / "右卡"
    pub name: String,
    pub category_badge: String,
    pub verdict: AugmentPickVerdict,
    pub score: f32,
    pub reason: String,
}

/// 2-1 / 3-2 / 4-2 海克斯强化三选一智能推荐报告（平时隐藏，识别到选强化时动态置顶弹出）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AugmentChoiceReport {
    pub is_active: bool,
    pub stage: String,
    pub headline: String,
    pub options: Vec<RankedAugmentOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicMetaReport {
    /// 当前生效的全周期基本策略基调标签（如 "真实伤害 · 亚索/阿卡丽 (玩家主动定调)"）
    pub active_strategy_label: String,
    /// 「🧭 这把玩什么」每回合来牌 × 野怪爆卡 × 爆装合成实时定阵罗盘与 3-2 收敛报告
    pub comp_direction: LiveCompDirectionReport,
    /// 「🛡️ 搜到什么程度停手上人口」锁血质量达标标尺与停手判定报告
    #[serde(default)]
    pub quality_gate: StabilizationQualityGate,
    /// 「✨ 海克斯三选一选哪个」实时强化选择辅助报告
    #[serde(default)]
    pub augment_advisor: AugmentChoiceReport,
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
    /// 解析当前局面的有效基本策略基调（综合 1.本次玩家提问指令 > 2.本局已手动或 3-2 拍板硬锁意图 > 3.场上已开 >=4 人高阶主羁绊）
    /// 注意：1-2 ~ 3-1 期间仅摆了 2~3 人临时打工羁绊时绝不提前死锁，交给来牌+野怪爆卡+爆装四维引擎公平定阵！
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
        // 仅当场上某个核心大羁绊已达到 >=4 人中高层级（真正走入该体系而非 2-1 两张 1 费打工仔）时才自然锚定
        let mut best_auto_trait: Option<(u8, String)> = None;
        for (tname, &cnt) in &board.active_traits {
            if cnt >= 4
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
                source_note: format!("场上已成型({cnt})大羁绊锚定"),
                user_explicit: false,
                auto_committed_lock: board.stage.as_str() >= "3-2",
                committed_deck_id: None,
            };
        }
        BaseStrategyIntent::default()
    }

    /// 将实时定阵罗盘产出的迟滞主推锚点及 3-2 黄金节点（或专属纹章/海克斯/场上核心二星）硬锁结果写回整局 `BoardState`
    pub fn apply_auto_commitment(board: &mut BoardState, report: &DynamicMetaReport) -> Option<String> {
        let has_real_anchor = !board.orb_reward_units.is_empty()
            || !board.ally_units.is_empty()
            || !board.bench_units.is_empty()
            || !board.tracked_purchased_units.is_empty()
            || !board.item_bench.is_empty()
            || !board.active_augments.is_empty()
            || !board.active_traits.is_empty();
        if has_real_anchor
            && let Some(top) = report.top_recommendations.first()
        {
            board.active_recommended_deck_id = Some(top.deck.id.clone());
        }

        if board.base_intent.user_explicit || board.base_intent.auto_committed_lock {
            return None;
        }
        if let Some(ref commit) = report.comp_direction.auto_commit_intent {
            board.base_intent = commit.clone();
            if let Some(ref cid) = commit.committed_deck_id {
                board.active_recommended_deck_id = Some(cid.clone());
            }
            return Some(format!(
                "🔒 已在 {} 拍板锁定本局主线：【{}】({})",
                board.stage,
                board.base_intent.summary_label(),
                board.base_intent.source_note
            ));
        }
        None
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

        // 1. 计算主线构筑与参考体系（全赛季候选池 × 来牌越级奖励卡 × 散件两两贪心合装 × 3-2 收敛状态机）
        let mut top_recommendations = Self::rank_reference_decks(
            kb,
            board,
            &owned_copies,
            ledger,
            learned_offsets,
            &effective_intent,
        );
        let comp_direction = Self::build_live_comp_direction_report(
            kb,
            board,
            &effective_intent,
            &mut top_recommendations,
        );

        let active_strategy_label = if effective_intent.is_active() {
            format!(
                "{} ({})",
                effective_intent.summary_label(),
                effective_intent.source_note
            )
        } else if let Some(ref commit) = comp_direction.auto_commit_intent {
            format!("{} ({})", commit.summary_label(), commit.source_note)
        } else if let Some(top) = top_recommendations.first() {
            format!("{} ({})", top.deck.name_cn, comp_direction.phase_badge)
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
        let item_archetype = Self::infer_item_archetype(kb, board);
        let quality_gate = Self::evaluate_stabilization_quality_gate(
            kb,
            board,
            &owned_copies,
            matchup,
            &stabilization,
            top_recommendations.first().map(|r| &r.deck),
        );
        let augment_advisor = Self::evaluate_augment_choice_advisor(
            kb,
            board,
            &effective_intent,
            item_archetype,
            &top_recommendations,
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
            comp_direction,
            quality_gate,
            augment_advisor,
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

    /// 识别玩家当前已合成装备与装备席散件的综合流派方向，用于 D 不到牌时寻找 100% 装备兼容的无同行平替主 C
    pub fn infer_item_archetype(kb: &KnowledgeBase, board: &BoardState) -> ItemArchetype {
        let mut ad_score = 0.0f32;
        let mut ap_score = 0.0f32;
        let mut bruiser_score = 0.0f32;

        for it in board.all_available_items() {
            let canon = kb.canonicalize_item_name(&it);
            if ["狂暴", "羊刀", "轻语", "无尽", "死亡之刃", "红霸符", "巨人捕手", "巨人杀手", "海妖"]
                .iter()
                .any(|k| canon.contains(k))
            {
                ad_score += 2.2;
            } else if ["蓝霸符", "朔极", "青龙刀", "珠光", "法爆", "纳什", "帽子", "大天使", "莫雷洛", "鬼书", "虚空之杖"]
                .iter()
                .any(|k| canon.contains(k))
            {
                ap_score += 2.2;
            } else if ["汲取剑", "饮血", "泰坦", "正义", "血手", "斯特拉克", "水银"]
                .iter()
                .any(|k| canon.contains(k))
            {
                bruiser_score += 2.2;
            } else if KnowledgeBase::is_base_component(&canon) {
                match canon.as_str() {
                    "暴风大剑" | "反曲之弓" => ad_score += 1.0,
                    "无用大棒" | "女神之泪" => ap_score += 1.0,
                    _ => {}
                }
            }
        }

        if ad_score < 0.5 && ap_score < 0.5 && bruiser_score < 0.5 {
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

        if bruiser_score >= ad_score && bruiser_score >= ap_score && bruiser_score >= 1.5 {
            ItemArchetype::MeleeBruiser
        } else if ap_score >= ad_score && ap_score > 0.0 {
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

    /// 评估单套候选阵容与玩家当前装备库存（基础散件两两贪心合成 + 已有成装 + 赛季转职纹章）的消化契合度
    fn evaluate_deck_item_synergy(
        kb: &KnowledgeBase,
        dk: &OpggMetaDeck,
        deck_trait_counts: &BTreeMap<String, u8>,
        avail_items: &[String],
    ) -> (f32, Vec<CraftableBisAction>, Vec<String>, bool) {
        if avail_items.is_empty() {
            return (0.0, Vec::new(), Vec::new(), false);
        }

        // 1. 提取该阵容主 C 与主坦/副 C 的标准神装目标池 (unit_name, is_primary_carry, canon_item)
        let primary_carry = dk
            .final_units
            .iter()
            .filter(|u| u.is_core || !u.items.is_empty())
            .max_by_key(|u| {
                let cost = kb.get_champion(&u.name).map(|c| c.cost).unwrap_or(1);
                let is_back = kb.get_champion(&u.name).map(|c| u.items.len() * 10 + usize::from(c.range >= 3) * 4).unwrap_or(0);
                (cost as usize) * 20 + is_back
            })
            .or_else(|| dk.final_units.last());

        let primary_carry_name = primary_carry.map(|u| u.name.clone()).unwrap_or_default();
        let primary_champ = kb.get_champion(&primary_carry_name);
        // 主 C 需求向量：(ad_need, ap_need, bruiser_tank_need)
        let carry_need = if let Some(ch) = primary_champ {
            if ch.range <= 2 && ch.damage_type != "magic" {
                (0.90f32, 0.20f32, 0.85f32) // 物理近战战士C（亚索/永恩/佛耶戈）
            } else if ch.damage_type == "magic" {
                (0.15, 1.0, 0.20) // 法系主C
            } else {
                (1.0, 0.20, 0.20) // 物理远程射手主C
            }
        } else {
            (0.6, 0.6, 0.5)
        };

        let mut bis_targets: Vec<(String, bool, String)> = Vec::new();
        for fu in &dk.final_units {
            if !fu.is_core && fu.items.is_empty() {
                continue;
            }
            let is_p = fu.name == primary_carry_name;
            let raw_list = if fu.items.is_empty() {
                UnitCompareEngine::recommend_items_local(kb, &fu.name).core_items
            } else {
                fu.items.clone()
            };
            for it in raw_list {
                let canon = kb.canonicalize_item_name(&it);
                if !canon.is_empty() {
                    bis_targets.push((fu.name.clone(), is_p, canon));
                }
            }
        }
        // 主 C 神装优先配对
        bis_targets.sort_by_key(|(_, is_p, _)| std::cmp::Reverse(*is_p));

        let mut loose_comps: Vec<String> = Vec::new();
        let mut full_items: Vec<String> = Vec::new();
        for raw in avail_items {
            let canon = kb.canonicalize_item_name(raw);
            if canon.is_empty() {
                continue;
            }
            if KnowledgeBase::is_base_component(&canon) {
                loose_comps.push(canon);
            } else {
                full_items.push(canon);
            }
        }

        let mut score = 0.0f32;
        let mut matched_existing = Vec::new();
        let mut has_matching_emblem = false;
        let mut satisfied_bis_indices: BTreeSet<usize> = BTreeSet::new();

        // 2. 评估已拥有的成装与转职纹章
        for fit in &full_items {
            if let Some(em_tr) = kb.emblem_trait_of_item(fit) {
                let tr_cnt = deck_trait_counts.get(&em_tr).copied().unwrap_or(0);
                if dk.name_cn.contains(&em_tr) || tr_cnt >= 3 {
                    score += 72.0;
                    has_matching_emblem = true;
                    matched_existing.push(fit.clone());
                } else if tr_cnt >= 2 {
                    score += 22.0;
                    matched_existing.push(fit.clone());
                } else {
                    score -= 10.0;
                }
                continue;
            }

            if let Some((idx, (_, is_p, _))) = bis_targets
                .iter()
                .enumerate()
                .find(|(idx, (_, _, t_it))| !satisfied_bis_indices.contains(idx) && t_it == fit)
            {
                satisfied_bis_indices.insert(idx);
                score += if *is_p { 25.0 } else { 15.0 };
                matched_existing.push(fit.clone());
            } else {
                let (ad_a, ap_a, tk_a) = kb.item_archetype_affinity(fit);
                let carry_align = ad_a * carry_need.0 + ap_a * carry_need.1;
                if tk_a >= 0.80 {
                    // 通用前排肉装任何阵容主坦都能穿
                    score += 9.5;
                    matched_existing.push(fit.clone());
                } else if carry_align >= 0.72 {
                    score += 11.0;
                    matched_existing.push(fit.clone());
                } else if (carry_need.0 >= 0.85 && ap_a >= 0.75 && ad_a <= 0.30)
                    || (carry_need.1 >= 0.85 && ad_a >= 0.75 && ap_a <= 0.30)
                {
                    // 已合成纯法装却看纯物理阵容（或已合纯物理杀人剑/轻语却看纯法阵容）：强力排斥扣分！
                    score -= 22.0;
                }
            }
        }

        // 3. 散件两两不放回贪心合成求解（优先拼出主 C 三神装，其次主坦/副 C 核心装）
        let mut used_comp_idx: BTreeSet<usize> = BTreeSet::new();
        let mut craft_actions: Vec<CraftableBisAction> = Vec::new();

        for pass_primary in [true, false] {
            for i in 0..loose_comps.len() {
                if used_comp_idx.contains(&i) {
                    continue;
                }
                for j in (i + 1)..loose_comps.len() {
                    if used_comp_idx.contains(&j) {
                        continue;
                    }
                    let Some(crafted) = kb.craft_two_components(&loose_comps[i], &loose_comps[j]) else {
                        continue;
                    };
                    if let Some((b_idx, (holder, is_p, _))) = bis_targets
                        .iter()
                        .enumerate()
                        .find(|(b_idx, (_, is_p, t_it))| {
                            *is_p == pass_primary
                                && !satisfied_bis_indices.contains(b_idx)
                                && t_it == &crafted
                        })
                    {
                        used_comp_idx.insert(i);
                        used_comp_idx.insert(j);
                        satisfied_bis_indices.insert(b_idx);
                        score += if *is_p { 26.5 } else { 15.0 };
                        craft_actions.push(CraftableBisAction {
                            comp_a: loose_comps[i].clone(),
                            comp_b: loose_comps[j].clone(),
                            crafted_item: crafted,
                            target_holder: holder.clone(),
                            is_shared_flex: false,
                        });
                        break;
                    }
                }
            }
        }

        // 4. 评估剩余未配对单散件（包含金铲铲/金锅锅潜在大羁绊上限 & 物理/法系单散件倾向）
        for (idx, comp) in loose_comps.iter().enumerate() {
            if used_comp_idx.contains(&idx) {
                continue;
            }
            if comp == "金铲铲" || comp == "金锅锅" {
                let has_season_emblem = deck_trait_counts.iter().any(|(tr, &cnt)| {
                    cnt >= 4
                        && kb
                            .items
                            .iter()
                            .any(|it| kb.emblem_trait_of_item(&it.name).as_deref() == Some(tr.as_str()))
                });
                if has_season_emblem {
                    score += 18.0;
                }
                continue;
            }
            let (ad_a, ap_a, tk_a) = kb.item_archetype_affinity(comp);
            // Blitz 选秀与野怪开局刚需散件顺位加权（命中第 1/2/3 顺位刚需散件额外提分）
            if let Some(pos) = dk.carousel_priority.iter().position(|p| p == comp) {
                score += match pos {
                    0 => 5.5,
                    1 => 4.0,
                    _ => 2.5,
                };
            }
            let carry_align = ad_a * carry_need.0 + ap_a * carry_need.1 + tk_a * (carry_need.2 * 0.5);
            if carry_align >= 0.75 {
                score += 6.5;
            } else if tk_a >= 0.85 {
                score += 3.5; // 单腰带/护甲/斗篷前排通用，微加分
            } else if (carry_need.0 >= 0.85 && ap_a >= 0.90 && ad_a <= 0.42)
                || (carry_need.1 >= 0.85 && ad_a >= 0.90 && ap_a <= 0.45)
            {
                score -= 7.5; // 单散件方向与主 C 完全冲突
            }
        }

        (score, craft_actions, matched_existing, has_matching_emblem)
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

        // 构建全赛季全覆盖候选池（OP.GG 榜单 + 所有未收录的 3+ 人主羁绊第一性原理构筑）
        let mut candidate_decks = kb.build_all_season_candidate_decks();
        if intent.is_active() {
            let pool_has_exact_intent = candidate_decks.iter().any(|dk| {
                if let Some(ref cid) = intent.committed_deck_id
                    && &dk.id == cid
                {
                    return true;
                }
                let trait_ok = intent.target_trait.as_ref().is_none_or(|tr| {
                    dk.name_cn.contains(tr)
                        || dk
                            .final_units
                            .iter()
                            .filter(|u| kb.get_champion(&u.name).is_some_and(|c| c.traits.contains(tr)))
                            .count()
                            >= 4
                });
                let carry_ok = intent.target_carry.as_ref().is_none_or(|ca| {
                    dk.final_units
                        .iter()
                        .any(|u| &u.name == ca && (u.is_core || !u.items.is_empty()))
                });
                trait_ok && carry_ok
            });
            if !pool_has_exact_intent
                && let Some(dyn_deck) = kb.build_dynamic_trait_deck(
                    intent.target_trait.as_deref(),
                    intent.target_carry.as_deref(),
                )
            {
                candidate_decks.push(dyn_deck);
            }
        }

        let avail_items = board.all_available_items();
        let is_early_or_mid = board.stage.as_str() <= "3-3";
        let is_very_early = board.stage.as_str() <= "2-4";

        let mut shop_multiset: BTreeMap<&str, i32> = BTreeMap::new();
        for s in &board.shop_cards {
            *shop_multiset.entry(s.as_str()).or_insert(0) += 1;
        }

        let mut ranked: Vec<RankedDeckRecommendation> = candidate_decks
            .iter()
            .map(|dk| {
                let mut matched = Vec::new();
                let mut shop_buy_now = Vec::new();
                let mut reward_or_pair_hits = Vec::new();
                let mut unit_score = 0.0f32;
                let mut contested_penalty = 0.0f32;
                let mut intent_trait_count = 0usize;
                let mut has_intent_carry = false;

                // 统计阵容羁绊分布
                let mut deck_trait_counts: BTreeMap<String, u8> = BTreeMap::new();
                for fu in &dk.final_units {
                    if let Some(ch) = kb.get_champion(&fu.name) {
                        for t in &ch.traits {
                            *deck_trait_counts.entry(t.clone()).or_insert(0) += 1;
                        }
                    }
                }

                // 维度 1：来牌、对子、二星、商店现牌与野怪越级奖励卡胡度
                for fu in &dk.final_units {
                    let owned_cnt = owned_copies.get(&fu.name).copied().unwrap_or(0);
                    let in_shop_cnt = shop_multiset.get(fu.name.as_str()).copied().unwrap_or(0);
                    let is_core = fu.is_core || !fu.items.is_empty();
                    let cost = kb.get_champion(&fu.name).map(|c| c.cost).unwrap_or(1);

                    if owned_cnt > 0 || in_shop_cnt > 0 {
                        matched.push(fu.name.clone());
                        if in_shop_cnt > 0 {
                            shop_buy_now.push(fu.name.clone());
                        }
                    }
                    if owned_cnt > 0 {
                        let base_w = if is_core { 15.0 } else { 7.0 };
                        let star_pair_bonus = if owned_cnt >= 3 {
                            18.0
                        } else if owned_cnt == 2 {
                            9.5
                        } else {
                            2.5
                        };
                        unit_score += base_w + star_pair_bonus;

                        let is_orb_reward = board.orb_reward_units.contains(&fu.name);
                        if is_orb_reward && cost >= 3 {
                            // 野怪法球越级爆出 3/4/5 费核心卡：极强开局定阵锚点！
                            let highroll_w = if is_very_early {
                                if cost >= 4 { 38.0 } else { 26.0 }
                            } else if is_early_or_mid && cost >= 4 {
                                28.0
                            } else {
                                12.0
                            };
                            unit_score += if is_core { highroll_w } else { highroll_w * 0.55 };
                            reward_or_pair_hits.push(format!("🎁{cost}费{}", fu.name));
                        } else if owned_cnt >= 3 {
                            reward_or_pair_hits.push(format!("{}2★", fu.name));
                        } else if owned_cnt == 2 {
                            reward_or_pair_hits.push(format!("{}对子", fu.name));
                        }
                    }

                    // 防横跳铁律：未购入的商店随机路人牌绝不参与改写主推阵容得分！
                    // 商店 5 张牌仅记录进 shop_buy_now 决定“买不买”；仅当玩家已持有该核心卡且商店可凑二星时给极微弱 +1.5 平局分
                    if in_shop_cnt > 0 && owned_cnt >= 2 && is_core {
                        unit_score += 1.5;
                    }

                    let enemy_held = ledger.get_count(&fu.name);
                    if enemy_held > 0 && is_core {
                        contested_penalty += (enemy_held as f32) * 5.5;
                    }
                    if let Some(t_tr) = &intent.target_trait
                        && kb.get_champion(&fu.name).is_some_and(|c| c.traits.contains(t_tr))
                    {
                        intent_trait_count += 1;
                    }
                    if let Some(t_ca) = &intent.target_carry
                        && &fu.name == t_ca
                        && is_core
                    {
                        has_intent_carry = true;
                    }
                }

                // 前中期已持有的过渡打工牌（early_units & middle_units）来牌与对子胡度（未购入的商店随机牌不计入定阵分！）
                if is_early_or_mid {
                    for eu in &dk.early_units {
                        let owned_cnt = owned_copies.get(eu).copied().unwrap_or(0);
                        let in_shop_cnt = shop_multiset.get(eu.as_str()).copied().unwrap_or(0);
                        if in_shop_cnt > 0 && board.stage.as_str() <= "2-6" && !shop_buy_now.contains(eu) {
                            shop_buy_now.push(eu.clone());
                        }
                        if owned_cnt > 0 && !matched.contains(eu) {
                            matched.push(eu.clone());
                            unit_score += 5.5 + (owned_cnt.min(3) as f32) * 3.5;
                            if owned_cnt >= 2 {
                                reward_or_pair_hits.push(format!(
                                    "{}{}",
                                    eu,
                                    if owned_cnt >= 3 { "2★" } else { "对子" }
                                ));
                            }
                        }
                    }
                }
                for mu in &dk.middle_units {
                    let owned_cnt = owned_copies.get(mu).copied().unwrap_or(0);
                    let in_shop_cnt = shop_multiset.get(mu.as_str()).copied().unwrap_or(0);
                    if in_shop_cnt > 0 && is_early_or_mid && !shop_buy_now.contains(mu) {
                        shop_buy_now.push(mu.clone());
                    }
                    if owned_cnt > 0 && !matched.contains(mu) {
                        matched.push(mu.clone());
                        unit_score += 5.0 + (owned_cnt.min(3) as f32) * 3.0;
                    }
                }

                // 维度 2：野怪爆装、散件两两贪心合装与赛季转职纹章契合分
                let (item_score, craftable_bis, matched_existing_items, _has_emblem) =
                    Self::evaluate_deck_item_synergy(kb, dk, &deck_trait_counts, &avail_items);

                // 维度 3：左侧真实已激活羁绊（严格区分 3+ 人主体系大羁绊 vs 2 人通用前排挂件） + 已选海克斯强化定向协同分
                let mut trait_aug_score = 0.0f32;
                let mut hit_anchor_aug: Option<String> = None;
                let board_has_major_trait = board.active_traits.values().any(|&c| c >= 3);
                let deck_primary_trait = deck_trait_counts
                    .iter()
                    .max_by_key(|(_, c)| *c)
                    .map(|(t, c)| (t.as_str(), *c));

                for (act_tr, &act_cnt) in &board.active_traits {
                    if let Some(&dk_cnt) = deck_trait_counts.get(act_tr)
                        && dk_cnt >= 2
                    {
                        let matched_tier = act_cnt.min(dk_cnt) as f32;
                        if act_cnt >= 3 && dk_cnt >= 3 {
                            // 玩家场上已开出 3+ 人核心主体系羁绊：顺势锚定，并奖励后续向高阶主羁绊纵向深化
                            let vertical_growth =
                                (dk_cnt.min(6).saturating_sub(act_cnt) as f32) * 6.0;
                            trait_aug_score += matched_tier * 19.5 + vertical_growth;
                        } else if dk_cnt >= 4 && act_cnt >= 2 {
                            // 大体系羁绊前期 2 人起步过渡
                            trait_aug_score += matched_tier * 8.0;
                        } else {
                            // 仅 2 人通用副羁绊挂件（如 2 护卫 / 2 格斗 / 2 秘术）
                            trait_aug_score += matched_tier * 5.5;
                        }
                    }
                }
                // 若玩家场上已经明确开出了某个 3+ 人主羁绊，而该候选阵容的第一大主羁绊在玩家场上为 0 人，扣减主轴偏离分
                if board_has_major_trait
                    && let Some((prim_tr, prim_cnt)) = deck_primary_trait
                    && prim_cnt >= 3
                    && board.active_traits.get(prim_tr).copied().unwrap_or(0) == 0
                {
                    trait_aug_score -= 14.0;
                }
                // 动态随机名单羁绊（零硬编码：由 board.match_dynamic_traits 驱动）成员重合加分
                for roster in board.match_dynamic_traits.values() {
                    let dyn_hits = dk
                        .final_units
                        .iter()
                        .filter(|u| roster.contains(&u.name))
                        .count();
                    if dyn_hits >= 2 {
                        trait_aug_score += (dyn_hits as f32) * 6.5;
                    }
                }
                let mut has_reroll_friendly_aug = false;
                for aug_name in &board.active_augments {
                    let aug_opt = kb.augments.iter().find(|a| &a.name == aug_name);
                    let aug_desc = aug_opt.map(|a| a.desc.as_str()).unwrap_or("");
                    if aug_name.contains("DD")
                        || aug_name.contains("刷新")
                        || aug_name.contains("棱彩门票")
                        || aug_name.contains("英雄福袋")
                        || aug_desc.contains("免费刷新")
                        || aug_desc.contains("1费")
                        || aug_desc.contains("2费")
                    {
                        has_reroll_friendly_aug = true;
                    }
                    // 优先检查是否精确命中 Blitz 阵容绑定的核心/英雄专属强化
                    for anc in &dk.anchor_augments {
                        let hero_stem = anc.trim_end_matches("专属强化");
                        let matched_anc = aug_name == anc
                            || (!hero_stem.is_empty()
                                && hero_stem != anc
                                && (aug_name.contains(hero_stem) || aug_desc.contains(hero_stem)));
                        if matched_anc {
                            trait_aug_score += 95.0;
                            hit_anchor_aug = Some(aug_name.clone());
                            break;
                        }
                    }
                    for (tr, &dk_cnt) in &deck_trait_counts {
                        if dk_cnt >= 3 && (aug_name.contains(tr) || aug_desc.contains(tr)) {
                            trait_aug_score += 75.0;
                            break;
                        }
                    }
                    if dk.final_units.iter().any(|u| {
                        (u.is_core || !u.items.is_empty())
                            && u.name.chars().count() >= 2
                            && (aug_name.contains(&u.name) || aug_desc.contains(&u.name))
                    }) {
                        trait_aug_score += 55.0;
                    }
                }
                // 海克斯三选一弹窗开启时：若某选项命中 Blitz 专属强化，提前提权推荐该套专属路线
                for pend_aug in &board.pending_augment_choices {
                    for anc in &dk.anchor_augments {
                        let hero_stem = anc.trim_end_matches("专属强化");
                        if pend_aug == anc
                            || (!hero_stem.is_empty() && hero_stem != anc && pend_aug.contains(hero_stem))
                        {
                            trait_aug_score += 46.0;
                            if hit_anchor_aug.is_none() {
                                hit_anchor_aug = Some(format!("可选:{pend_aug}"));
                            }
                            break;
                        }
                    }
                }
                // 防误导护栏 1：若该阵容强依赖英雄专属强化，但我方并未拿到且当前三选一也未弹出，全程降权防止无强化硬赌
                let requires_hero_aug = dk.anchor_augments.iter().any(|a| a.contains("专属强化"))
                    || dk.name_cn.contains("专属强化]");
                if requires_hero_aug && hit_anchor_aug.is_none() {
                    trait_aug_score -= 38.0;
                }

                // 防误导护栏 2：消除 OP.GG 1~3 费多三星赌狗阵吃鸡幸存者偏差（如 2.39/3.05 均名的 3~4 三星赌狗阵）霸榜
                let mid_low_three_stars: Vec<&str> = dk
                    .final_units
                    .iter()
                    .filter(|u| {
                        u.tier >= 3
                            && kb.get_champion(&u.name).is_some_and(|c| c.cost <= 3)
                    })
                    .map(|u| u.name.as_str())
                    .collect();
                let explicit_low_reroll = dk
                    .playstyle_tags
                    .iter()
                    .any(|t| t.contains("5级慢D") || t.contains("6级慢D") || t.contains("7级慢D"));
                let has_geared_high_cost_carry = dk.final_units.iter().any(|u| {
                    u.items.len() >= 2 && kb.get_champion(&u.name).is_some_and(|c| c.cost >= 4)
                });
                let is_multi_three_star_reroll = mid_low_three_stars.len() >= 2;
                let is_low_cost_reroll_deck = is_multi_three_star_reroll
                    || explicit_low_reroll
                    || (!has_geared_high_cost_carry
                        && dk.final_units.iter().any(|u| {
                            (u.is_core || u.items.len() >= 2)
                                && u.tier >= 3
                                && kb.get_champion(&u.name).is_some_and(|c| c.cost <= 2)
                        }));
                if is_low_cost_reroll_deck && hit_anchor_aug.is_none() && !has_reroll_friendly_aug {
                    let has_natural_low_copies = dk.final_units.iter().any(|u| {
                        (u.is_core || u.tier >= 3)
                            && kb.get_champion(&u.name).is_some_and(|c| c.cost <= 3)
                            && (owned_copies.get(&u.name).copied().unwrap_or(0)
                                + shop_multiset.get(u.name.as_str()).copied().unwrap_or(0))
                                >= 2
                    });
                    if !has_natural_low_copies {
                        trait_aug_score -= 26.0;
                    }
                }

                // 维度 4：玩家手动锁定 / 3-2 自动拍板硬锁锚定 / 整局 MatchContext 迟滞防抖保护 + 归一化静态榜单平局决胜分(0~6分)
                let mut intent_bonus = 0.0f32;
                if intent.committed_deck_id.as_ref().is_some_and(|cid| cid == &dk.id) {
                    intent_bonus += 240.0;
                } else {
                    if intent
                        .target_trait
                        .as_ref()
                        .is_some_and(|t| dk.name_cn.contains(t) || intent_trait_count >= 3)
                    {
                        intent_bonus += 185.0 + (intent_trait_count as f32) * 12.0;
                    }
                    if has_intent_carry {
                        intent_bonus += 150.0;
                    }
                }
                // 迟滞稳态锚定 (Hysteresis)：在尚未硬锁的前期阶段，对上一轮已确立的主推阵容给予 +18.0 分稳态保护，
                // 除非新爆出了另一套阵容的越级奖励卡/核心成装/专属海克斯产生显著分差，否则绝不反复横跳！
                if intent_bonus == 0.0
                    && board
                        .active_recommended_deck_id
                        .as_ref()
                        .is_some_and(|aid| aid == &dk.id)
                {
                    intent_bonus += 18.0;
                }

                let normalized_placement = if is_multi_three_star_reroll {
                    dk.avg_placement.max(3.80)
                } else if is_low_cost_reroll_deck {
                    dk.avg_placement.max(3.45)
                } else {
                    dk.avg_placement.max(3.15)
                };
                let dual_consensus_bonus = if dk.source == "OP.GG+Blitz" { 1.2 } else { 0.0 };
                let tier_bonus = if dk.op_tier == "OP" { 1.2 } else { 0.5 };
                let stat_score = (((4.6 - normalized_placement).clamp(0.0, 1.5) * 2.4)
                    + tier_bonus
                    + dual_consensus_bonus)
                    .min(6.0);
                let learned_adj = learned_offsets.get(&dk.id).copied().unwrap_or(0.0);

                let raw_physical_fit =
                    unit_score + item_score + trait_aug_score + stat_score - contested_penalty + learned_adj;
                let total_score = raw_physical_fit + intent_bonus;
                let match_percent = (42.0 + raw_physical_fit * 0.42).round().clamp(45.0, 99.0) as u8;

                // 生成简洁高信噪比的一句话证据链（附来源标识与 Blitz 节奏/刚需散件提示）
                let mut reasons = Vec::new();
                if dk.source == "OP.GG+Blitz" {
                    reasons.push("🔥双源认证".to_string());
                } else if dk.source == "Blitz" {
                    reasons.push("⚡Blitz".to_string());
                }
                if let Some(ref h_aug) = hit_anchor_aug {
                    reasons.push(format!("✨符文[{h_aug}]"));
                }
                if !reward_or_pair_hits.is_empty() {
                    reasons.push(format!(
                        "胡牌[{}]",
                        reward_or_pair_hits.iter().take(3).cloned().collect::<Vec<_>>().join("/")
                    ));
                } else if !matched.is_empty() {
                    reasons.push(format!(
                        "来牌[{}]",
                        matched.iter().take(3).cloned().collect::<Vec<_>>().join("/")
                    ));
                }
                if let Some(c0) = craftable_bis.first() {
                    reasons.push(format!(
                        "[+{}+{}]立合{}({})",
                        c0.comp_a, c0.comp_b, c0.crafted_item, c0.target_holder
                    ));
                } else if !matched_existing_items.is_empty() {
                    reasons.push(format!(
                        "契合装[{}]",
                        matched_existing_items.iter().take(2).cloned().collect::<Vec<_>>().join("+")
                    ));
                } else if !dk.carousel_priority.is_empty() {
                    let hit_prio: Vec<String> = avail_items
                        .iter()
                        .filter(|it| dk.carousel_priority.contains(it))
                        .take(2)
                        .cloned()
                        .collect();
                    if !hit_prio.is_empty() {
                        reasons.push(format!("刚需散件[{}]", hit_prio.join("+")));
                    }
                }
                if !shop_buy_now.is_empty() {
                    reasons.push(format!("店抓[{}]", shop_buy_now.join("/")));
                }
                if let Some(ptag) = dk.playstyle_tags.first() {
                    reasons.push(ptag.clone());
                }
                if reasons.len() <= 1 {
                    reasons.push(format!("版本均名 {:.2} · 同行稀少可摇摆", dk.avg_placement));
                }

                RankedDeckRecommendation {
                    deck: dk.clone(),
                    fit_score: (total_score * 10.0).round() / 10.0,
                    matched_units: matched,
                    core_build_summary: Self::summarize_deck_cores(dk),
                    learned_weight_offset: learned_adj,
                    match_percent,
                    shop_buy_now,
                    reward_or_pair_hits,
                    craftable_bis,
                    matched_existing_items,
                    why_this_deck: reasons.join(" | "),
                }
            })
            .collect();

        ranked.sort_by(|a, b| b.fit_score.total_cmp(&a.fit_score));
        ranked.truncate(3);
        ranked
    }

    /// 三阶段定阵收敛状态机：
    /// 1) 1-2 ~ 2-6：灵活看牌摇摆期（标注 Top1 与 Top2 共用打工神装，不提前锁死）；
    /// 2) 2-7 ~ 3-1：石头人爆装后黄金收窄期；
    /// 3) 最晚 3-2（或 2-1 专属纹章/专属羁绊海克斯）：自动拍板硬锁主线（`auto_commit_intent`），防止 3-3+ 随普通刷牌乱跳！
    fn build_live_comp_direction_report(
        kb: &KnowledgeBase,
        board: &BoardState,
        intent: &BaseStrategyIntent,
        top_recs: &mut [RankedDeckRecommendation],
    ) -> LiveCompDirectionReport {
        if top_recs.is_empty() {
            return LiveCompDirectionReport {
                phase: CompCommitmentPhase::EarlyFlexScouting,
                phase_badge: "待进局采样".into(),
                headline: "等待局内商店来牌与野怪爆装信号".into(),
                immediate_craft_instruction: None,
                anvil_pick_advice: None,
                turn_shop_verdict: "等待商店刷新".into(),
                auto_commit_intent: None,
            };
        }

        // 1. 标注 Top1 与 Top2 备选路线共用的高泛用合成神装（1~2 阶段优先合共用装，进退自如！）
        if top_recs.len() >= 2 {
            let top2_bis_set: BTreeSet<String> = top_recs[1]
                .deck
                .final_units
                .iter()
                .flat_map(|u| u.items.iter().map(|it| kb.canonicalize_item_name(it)))
                .chain(top_recs[1].craftable_bis.iter().map(|c| c.crafted_item.clone()))
                .collect();
            for act in &mut top_recs[0].craftable_bis {
                if top2_bis_set.contains(&act.crafted_item) {
                    act.is_shared_flex = true;
                }
            }
        }

        let top1 = &top_recs[0];
        let top2_name = top_recs.get(1).map(|r| r.deck.name_cn.clone());

        // 提取 Top1 的代表主羁绊与主 C（供 3-2 自动拍板硬锁使用）
        let mut t_counts: BTreeMap<String, usize> = BTreeMap::new();
        for fu in &top1.deck.final_units {
            if let Some(ch) = kb.get_champion(&fu.name) {
                for t in &ch.traits {
                    *t_counts.entry(t.clone()).or_insert(0) += 1;
                }
            }
        }
        let anchor_trait = t_counts
            .into_iter()
            .filter(|(_, c)| *c >= 3)
            .max_by_key(|(_, c)| *c)
            .map(|(t, _)| t);
        let anchor_carry = top1
            .deck
            .final_units
            .iter()
            .filter(|u| u.is_core || !u.items.is_empty())
            .max_by_key(|u| kb.get_champion(&u.name).map(|c| c.cost).unwrap_or(1))
            .map(|u| u.name.clone());

        // 检查是否拿到了直通 Top1 主羁绊的专属转职纹章或专属羁绊海克斯（允许 2-1 提前铁血锁阵）
        let avail_items = board.all_available_items();
        let has_top1_emblem = anchor_trait.as_ref().is_some_and(|tr| {
            avail_items
                .iter()
                .any(|it| kb.emblem_trait_of_item(it).as_deref() == Some(tr.as_str()))
        });
        let has_top1_trait_aug = anchor_trait
            .as_ref()
            .is_some_and(|tr| board.active_augments.iter().any(|aug| aug.contains(tr)))
            || top1.deck.anchor_augments.iter().any(|anc| {
                let hero_stem = anc.trim_end_matches("专属强化");
                board.active_augments.iter().any(|aug| {
                    aug == anc || (!hero_stem.is_empty() && hero_stem != anc && aug.contains(hero_stem))
                })
            });
        let has_any_board_signal = !board.shop_cards.is_empty()
            || !avail_items.is_empty()
            || !board.active_traits.is_empty()
            || !board.orb_reward_units.is_empty()
            || !board.tracked_purchased_units.is_empty()
            || !board.ally_units.is_empty();

        // 2. 判定三阶段定阵状态与 3-2 自动拍板硬锁
        let mut auto_commit_intent = None;
        let (phase, phase_badge) = if intent.user_explicit {
            (
                CompCommitmentPhase::LockedMainline,
                "🔒 玩家已锁主线".to_string(),
            )
        } else if intent.auto_committed_lock {
            (
                CompCommitmentPhase::LockedMainline,
                "🔒 3阶段已拍板定阵".to_string(),
            )
        } else if has_any_board_signal
            && ((board.stage.as_str() >= "3-2" && board.pending_augment_choices.is_empty())
                || (board.stage.as_str() >= "2-1" && (has_top1_emblem || has_top1_trait_aug)))
        {
            let lock_reason = if has_top1_emblem {
                format!("{} 专属转职纹章提前拍板定阵", board.stage)
            } else if has_top1_trait_aug {
                format!("{} 专属羁绊海克斯提前拍板定阵", board.stage)
            } else {
                format!("{} 黄金节点结合来牌与爆装拍板定阵", board.stage)
            };
            auto_commit_intent = Some(BaseStrategyIntent {
                target_trait: anchor_trait,
                target_carry: anchor_carry,
                source_note: lock_reason,
                user_explicit: false,
                auto_committed_lock: true,
                committed_deck_id: Some(top1.deck.id.clone()),
            });
            (
                CompCommitmentPhase::LockedMainline,
                format!("🔒 {} 已拍板定阵", board.stage),
            )
        } else if board.stage.as_str() >= "2-7" {
            (
                CompCommitmentPhase::GoldenDecisionWindow,
                "⚖️ 2-7~3-1 收窄准主线 (3-2拍板)".to_string(),
            )
        } else {
            (
                CompCommitmentPhase::EarlyFlexScouting,
                "🧭 1~2阶段 看牌爆装灵活摇摆".to_string(),
            )
        };

        // 3. 生成当前最优散件合装指令（前期摇摆优先合 Top1/Top2 共用装）
        let chosen_craft = if phase == CompCommitmentPhase::EarlyFlexScouting {
            top1.craftable_bis
                .iter()
                .find(|c| c.is_shared_flex)
                .or_else(|| top1.craftable_bis.first())
        } else {
            top1.craftable_bis.first()
        };
        let immediate_craft_instruction = chosen_craft.map(|c| {
            let flex_tag = if c.is_shared_flex && phase != CompCommitmentPhase::LockedMainline {
                " (双路线通用打工神装)"
            } else {
                ""
            };
            format!(
                "⚒️ 立合神装：【{} + {} ➔ {}】给【{}】或同系打工卡{}",
                c.comp_a, c.comp_b, c.crafted_item, c.target_holder, flex_tag
            )
        });

        // 4. 若当前画面弹出了装备锻造器选装面板，模拟每件候选加入装备席后对 Top1 的增量得分并给出必拿建议
        let anvil_pick_advice = if !board.pending_anvil_items.is_empty() {
            let mut d_traits = BTreeMap::new();
            for fu in &top1.deck.final_units {
                if let Some(ch) = kb.get_champion(&fu.name) {
                    for t in &ch.traits {
                        *d_traits.entry(t.clone()).or_insert(0) += 1;
                    }
                }
            }
            let (base_s, base_crafts, _, _) =
                Self::evaluate_deck_item_synergy(kb, &top1.deck, &d_traits, &avail_items);
            let mut best_pick: Option<(f32, String, Option<String>)> = None;
            for cand in &board.pending_anvil_items {
                let mut sim_items = avail_items.clone();
                sim_items.push(cand.clone());
                let (new_s, new_crafts, _, _) =
                    Self::evaluate_deck_item_synergy(kb, &top1.deck, &d_traits, &sim_items);
                let delta = new_s - base_s;
                let newly_crafted = if new_crafts.len() > base_crafts.len() {
                    new_crafts
                        .iter()
                        .find(|nc| !base_crafts.iter().any(|bc| bc.crafted_item == nc.crafted_item))
                        .map(|nc| format!("与现有散件直合【{}】给{}", nc.crafted_item, nc.target_holder))
                } else {
                    None
                };
                if best_pick.as_ref().is_none_or(|(bs, _, _)| delta > *bs) {
                    best_pick = Some((delta, cand.clone(), newly_crafted));
                }
            }
            best_pick.map(|(_, pick, craft_note)| {
                if let Some(cn) = craft_note {
                    format!("⚒️ 锻造器必选【{pick}】：{cn}（契合【{}】）", top1.deck.name_cn)
                } else {
                    format!("⚒️ 锻造器优先选【{pick}】：最契合主推【{}】主C/前排装路线", top1.deck.name_cn)
                }
            })
        } else {
            None
        };

        // 5. 本回合商店 5 张牌的即时抓牌结论
        let turn_shop_verdict = if !top1.shop_buy_now.is_empty() {
            let mut msg = format!("🛒 本轮必抓：[{}]（主线【{}】）", top1.shop_buy_now.join(" / "), top1.deck.name_cn);
            if phase != CompCommitmentPhase::LockedMainline
                && let Some(top2) = top_recs.get(1)
            {
                let flex_extra: Vec<String> = top2
                    .shop_buy_now
                    .iter()
                    .filter(|u| !top1.shop_buy_now.contains(u))
                    .cloned()
                    .collect();
                if !flex_extra.is_empty() && (board.gold % 10 >= 2 || board.stage.as_str() < "2-3") {
                    msg.push_str(&format!("；不卡息可顺留摇摆牌 [{}]", flex_extra.join("/")));
                }
            }
            msg
        } else if phase != CompCommitmentPhase::LockedMainline
            && let Some(top2) = top_recs.get(1)
            && !top2.shop_buy_now.is_empty()
        {
            format!(
                "🛒 主线本轮无牌，可暂抓备选【{}】过渡牌：[{}]（若卡整十利息可卖）",
                top2.deck.name_cn,
                top2.shop_buy_now.join(" / ")
            )
        } else if board.shop_cards.is_empty() {
            "🛒 等待回合备战商店刷新".to_string()
        } else {
            format!(
                "🛒 当前商店无【{}】体系牌，严禁乱买废卡，存钱保整十利息！",
                top1.deck.name_cn
            )
        };

        let headline = match (&top2_name, phase) {
            (Some(t2), CompCommitmentPhase::LockedMainline) => format!(
                "主玩【{}】({}%) · 同装系止损备选【{}】",
                top1.deck.name_cn, top1.match_percent, t2
            ),
            (Some(t2), _) => format!(
                "主推【{}】({}%) · 摇摆备选【{}】",
                top1.deck.name_cn, top1.match_percent, t2
            ),
            (None, _) => format!("主推【{}】(契合度 {}%)", top1.deck.name_cn, top1.match_percent),
        };

        LiveCompDirectionReport {
            phase,
            phase_badge,
            headline,
            immediate_craft_instruction,
            anvil_pick_advice,
            turn_shop_verdict,
            auto_commit_intent,
        }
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

    /// 评估当前场面距离「锁血停手线」的真实质量达标度：明确告诉玩家该继续搜牌还是立刻停手存钱上人口！
    pub fn evaluate_stabilization_quality_gate(
        kb: &KnowledgeBase,
        board: &BoardState,
        owned_copies: &BTreeMap<String, i32>,
        matchup: &CombatMatchupReport,
        stabilization: &StabilizationCheckpoint,
        top_deck: Option<&OpggMetaDeck>,
    ) -> StabilizationQualityGate {
        let cur_lvl = board.level.max(2);
        let stage_major = board
            .stage
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .unwrap_or(2);
        let win_pct = matchup.win_probability_pct;

        // 辅助查询某英雄当前真实已达成的最高星级（兼顾在场星级与刚从商店买满合成的张数，买满第3张/第9张当场秒响应！）
        let unit_effective_star = |uname: &str| -> u8 {
            let board_star = board
                .ally_units
                .iter()
                .filter(|u| u.name == uname)
                .map(|u| u.star)
                .max()
                .unwrap_or(0);
            let copies = owned_copies.get(uname).copied().unwrap_or(0);
            let copy_star = if copies >= 9 {
                3
            } else if copies >= 3 {
                2
            } else if copies >= 1 {
                1
            } else {
                0
            };
            board_star.max(copy_star)
        };

        // 1. 提取当前主推/已锁阵容的【主 C、目标星级、主坦、核心大羁绊、核心发力等级】
        let mut carry_name = String::new();
        let mut carry_cost: u8 = 4;
        let mut carry_req_star: u8 = 2;
        let mut tank_name = String::new();
        let mut core_trait_opt: Option<(String, u8)> = None;

        if let Some(dk) = top_deck {
            let explicit_reroll_tag = dk
                .playstyle_tags
                .iter()
                .any(|t| t.contains("5级慢D") || t.contains("6级慢D") || t.contains("7级慢D"));
            let has_geared_high_cost = dk.final_units.iter().any(|u| {
                u.items.len() >= 2 && kb.get_champion(&u.name).is_some_and(|c| c.cost >= 4)
            });

            // 1) 若玩家/定阵意图已明确锚定主 C 且该主 C 在阵容中，最高优尊重锚定主 C！
            let intent_carry_unit = board
                .base_intent
                .target_carry
                .as_ref()
                .and_then(|tc| dk.final_units.iter().find(|u| &u.name == tc));

            if let Some(cu) = intent_carry_unit
                .or_else(|| {
                    dk.final_units
                        .iter()
                        .filter(|u| u.is_core || !u.items.is_empty())
                        .max_by_key(|u| {
                            let cost = kb.get_champion(&u.name).map(|c| c.cost).unwrap_or(1);
                            let is_true_reroll_hero =
                                u.tier >= 3 && (explicit_reroll_tag || !has_geared_high_cost);
                            (is_true_reroll_hero, u.items.len() >= 2, cost, u.items.len())
                        })
                })
                .or_else(|| dk.final_units.first())
            {
                carry_name = cu.name.clone();
                carry_cost = kb.get_champion(&cu.name).map(|c| c.cost).unwrap_or(4);
                carry_req_star = if cu.tier >= 3
                    && carry_cost <= 3
                    && (explicit_reroll_tag || !has_geared_high_cost)
                {
                    3
                } else {
                    2
                };
            }

            // 识别阵容前排主坦（优先识别穿戴防装或高基础生命值的前排坦克，排除近战刺客副 C）
            if let Some(tu) = dk
                .final_units
                .iter()
                .filter(|u| {
                    u.name != carry_name
                        && kb
                            .get_champion(&u.name)
                            .is_some_and(|c| c.range <= 2 && c.targeting_pattern != "backline_dive")
                })
                .max_by_key(|u| {
                    let ch = kb.get_champion(&u.name);
                    let cost = ch.map(|c| c.cost).unwrap_or(1);
                    let tank_items = u
                        .items
                        .iter()
                        .filter(|it| {
                            ["狂徒", "反甲", "棘刺", "龙牙", "石像鬼", "板甲", "日炎", "救赎", "冕卫", "心之钢", "薄暮"]
                                .iter()
                                .any(|kw| it.contains(kw))
                        })
                        .count();
                    (tank_items, cost, ch.map(|c| c.hp_by_star[1] as i32).unwrap_or(1000))
                })
            {
                tank_name = tu.name.clone();
            }

            // 识别阵容人数最多的核心羁绊
            let mut tr_cnt: BTreeMap<String, u8> = BTreeMap::new();
            for u in &dk.final_units {
                if let Some(ch) = kb.get_champion(&u.name) {
                    for t in &ch.traits {
                        *tr_cnt.entry(t.clone()).or_insert(0) += 1;
                    }
                }
            }
            if let Some((best_t, cnt)) = tr_cnt.into_iter().max_by_key(|(_, c)| *c) {
                let spec = UnitCompareEngine::parse_trait_spec(kb, &best_t);
                let req_tier = spec
                    .tiers
                    .iter()
                    .copied()
                    .filter(|&x| x > 0 && x <= cnt)
                    .max()
                    .unwrap_or(2);
                if req_tier >= 2 {
                    core_trait_opt = Some((best_t, req_tier.min(if stage_major <= 3 { 4 } else { req_tier })));
                }
            }
        }

        if carry_name.is_empty() {
            if let Some(c_int) = &board.base_intent.target_carry {
                carry_name = c_int.clone();
                carry_cost = kb.get_champion(c_int).map(|c| c.cost).unwrap_or(4);
                carry_req_star = if carry_cost <= 3 { 3 } else { 2 };
            } else if !matchup.ally_stats.primary_carry_name.is_empty()
                && matchup.ally_stats.primary_carry_name != "未指定主C"
            {
                carry_name = matchup.ally_stats.primary_carry_name.clone();
                carry_cost = kb.get_champion(&carry_name).map(|c| c.cost).unwrap_or(4);
                carry_req_star = if carry_cost <= 2 { 3 } else { 2 };
            }
        }

        let is_reroll_comp = carry_req_star == 3 && carry_cost <= 3;
        let roll_level = if is_reroll_comp {
            EconomyEngine::optimal_roll_level(kb, carry_cost)
        } else {
            stabilization.target_level.max(8)
        };

        // 统计场上已有二星总人数与二星前排人数
        let mut two_star_total = 0usize;
        let mut two_star_front = 0usize;
        for u in &board.ally_units {
            if u.star >= 2 {
                two_star_total += 1;
                if u.zone.is_frontline()
                    || kb.get_champion(&u.name).is_some_and(|c| c.range <= 2)
                {
                    two_star_front += 1;
                }
            }
        }
        for (uname, &cp) in owned_copies {
            if cp >= 3 && !board.ally_units.iter().any(|u| &u.name == uname && u.star >= 2) {
                two_star_total += 1;
                if kb.get_champion(uname).is_some_and(|c| c.range <= 2) {
                    two_star_front += 1;
                }
            }
        }

        let carry_cur_star = if carry_name.is_empty() {
            0
        } else {
            unit_effective_star(&carry_name)
        };
        let tank_cur_star = if tank_name.is_empty() {
            0
        } else {
            unit_effective_star(&tank_name)
        };

        // 2. 构建可视化达标核查清单 (Checklist)
        let mut checklist = Vec::new();

        // 若尚处于前期/3阶段过渡且目标是 8 级四费运营阵（此时不要求 2★四费，核查过渡二星质量！）
        let in_early_mid_transit = !is_reroll_comp && cur_lvl < roll_level && stage_major <= 3;

        let carry_met = if in_early_mid_transit {
            let req_2s = if stage_major <= 2 { 1 } else { 2 };
            let ok = two_star_total >= req_2s || carry_cur_star >= 2;
            checklist.push(QualityChecklistItem {
                label: format!("过渡战力 ≥{req_2s}张2★(现{two_star_total}张)"),
                met: ok,
            });
            ok
        } else if !carry_name.is_empty() {
            let ok = carry_cur_star >= carry_req_star;
            checklist.push(QualityChecklistItem {
                label: format!(
                    "主C {carry_req_star}★{carry_name}(现{})",
                    if carry_cur_star == 0 {
                        "未拿".to_string()
                    } else {
                        format!("{carry_cur_star}★")
                    }
                ),
                met: ok,
            });
            ok
        } else {
            let ok = two_star_total >= 3;
            checklist.push(QualityChecklistItem {
                label: format!("核心主力 2★(现{two_star_total}张)"),
                met: ok,
            });
            ok
        };

        let front_met = if in_early_mid_transit {
            let ok = two_star_front >= 1 || matchup.ally_frontline_ttc_sec >= 8.5;
            checklist.push(QualityChecklistItem {
                label: format!("前排 2★打工坦(现{two_star_front}张)"),
                met: ok,
            });
            ok
        } else if !tank_name.is_empty() {
            let ok = tank_cur_star >= 2 || two_star_front >= 2;
            checklist.push(QualityChecklistItem {
                label: format!(
                    "前排 2★{tank_name}(现{})",
                    if tank_cur_star >= 2 {
                        "2★".to_string()
                    } else if two_star_front >= 2 {
                        format!("{two_star_front}张2★坦")
                    } else if tank_cur_star == 1 {
                        "1★".to_string()
                    } else {
                        "未成".to_string()
                    }
                ),
                met: ok,
            });
            ok
        } else {
            let ok = two_star_front >= 2;
            checklist.push(QualityChecklistItem {
                label: format!("前排 ≥2张2★坦(现{two_star_front}张)"),
                met: ok,
            });
            ok
        };

        let trait_met = if let Some((ref tr_n, req_c)) = core_trait_opt {
            let eff_req = if in_early_mid_transit { req_c.min(3) } else { req_c };
            let cur_c = board.active_traits.get(tr_n).copied().unwrap_or(0);
            let ok = cur_c >= eff_req || (in_early_mid_transit && !board.active_traits.is_empty());
            checklist.push(QualityChecklistItem {
                label: format!("羁绊 {eff_req}{tr_n}(现{cur_c})"),
                met: ok,
            });
            ok
        } else {
            true
        };

        let win_threshold = if stage_major <= 3 { 56.0 } else { 58.0 };
        let power_met = win_pct >= win_threshold;
        checklist.push(QualityChecklistItem {
            label: format!("场面胜率 {win_pct:.0}%≥{win_threshold:.0}%"),
            met: power_met,
        });

        // 3. 四态精准裁决：何时继续搜、何时慢D、何时立即停手存钱上人口！
        let is_emergency = matchup.survival.tier.is_emergency_or_worse();
        let next_lvl = (cur_lvl + 1).min(kb.max_level());

        if in_early_mid_transit && !is_emergency {
            if stage_major == 3 && !carry_met && !front_met && win_pct < 42.0 && board.hp < 68 {
                StabilizationQualityGate {
                    state: QualityGateState::SlowRollOnInterest,
                    status_badge: "中期过渡偏弱 · 小补2★止血".into(),
                    headline: format!(
                        "当前 Lv.{cur_lvl} 全场一星过脆（胜率仅 {win_pct:.0}%），建议小搜 6~10G 补出 2★打工前排即停手"
                    ),
                    checklist,
                    action_verdict: format!(
                        "止血后立刻恢复存 50G 利息，切勿在 Lv.{cur_lvl} 深D四费卡！主发力点仍在 Lv.{roll_level}。"
                    ),
                }
            } else {
                StabilizationQualityGate {
                    state: QualityGateState::HoldPaceUntilRollLevel,
                    status_badge: format!("蓄息过渡期 · 直奔 Lv.{roll_level} 再搜"),
                    headline: format!(
                        "当前 Lv.{cur_lvl} 未到本阵容发力级（目标 Lv.{roll_level} 开搜），靠自然白嫖与合装过渡"
                    ),
                    checklist,
                    action_verdict: format!(
                        "严禁在低等级乱按 D 消耗本金！保住整十利息按升级时刻表升至 Lv.{roll_level} 再启动大搜。"
                    ),
                }
            }
        } else if is_reroll_comp {
            if carry_met && front_met {
                StabilizationQualityGate {
                    state: QualityGateState::StopRollingGoNextLevel,
                    status_badge: "3★核心已成 · 立即停D上人口".into(),
                    headline: format!(
                        "🟢 3★【{carry_name}】已达成锁血（预估胜率 {win_pct:.0}%）！立即停止搜牌！"
                    ),
                    checklist,
                    action_verdict: format!(
                        "赌狗核心已毕业，继续留 Lv.{cur_lvl} 刷店收益极低；立刻存钱拉升 Lv.{next_lvl} 补高阶羁绊封顶！"
                    ),
                }
            } else if cur_lvl < roll_level && !is_emergency {
                StabilizationQualityGate {
                    state: QualityGateState::HoldPaceUntilRollLevel,
                    status_badge: format!("蓄满50G · 升 Lv.{roll_level} 慢D"),
                    headline: format!(
                        "先存满 50G 利息自然升至 Lv.{roll_level}（{carry_cost}费最高概率窗）再卡息慢 D 追 3★{carry_name}"
                    ),
                    checklist,
                    action_verdict: "前期仅顺手留体系牌，不主动花钱刷新商店。".into(),
                }
            } else if is_emergency || board.hp <= 34 {
                StabilizationQualityGate {
                    state: QualityGateState::KeepRollingNow,
                    status_badge: "血量告急 · 破息搜出3★救命".into(),
                    headline: format!(
                        "🔴 仅剩 {}HP 容错见底，且 3★【{carry_name}】尚未成型，必须破息大搜！",
                        board.hp
                    ),
                    checklist,
                    action_verdict: format!(
                        "解除 50G 利息锁，下探至 {}G 底线全力冲出 3★{carry_name} 锁血保命！",
                        matchup.survival.allowed_roll_gold_floor
                    ),
                }
            } else if carry_cur_star >= 2 && win_pct >= 52.0 {
                StabilizationQualityGate {
                    state: QualityGateState::SlowRollOnInterest,
                    status_badge: "2★已能稳血 · 卡50G慢D追3★".into(),
                    headline: format!(
                        "🟡 2★【{carry_name}】当前已能稳住血线（胜率 {win_pct:.0}%），卡 50G 利息慢 D 追三星"
                    ),
                    checklist,
                    action_verdict: format!(
                        "每回合仅用超出 50G 的利息慢搜【{carry_name}】，切勿破息梭哈（成 3★ 前禁按 F 升人口）！"
                    ),
                }
            } else {
                StabilizationQualityGate {
                    state: QualityGateState::KeepRollingNow,
                    status_badge: "尚未稳血 · 先搜出2★核心止血".into(),
                    headline: format!(
                        "🔴 当前【{carry_name}】仅 {carry_cur_star}★ 场面偏弱（胜率 {win_pct:.0}%），先下探至 30G 搜出全二星稳血"
                    ),
                    checklist,
                    action_verdict: format!(
                        "搜出 2★{carry_name} + 2★前排稳住血量后，再重新存回 50G 慢 D 追三星。"
                    ),
                }
            }
        } else {
            // 4费 / 5费标准运营阵（已抵达 Lv.8+ 核心启动级或处于紧急锁血态）
            if carry_met && front_met && (power_met || trait_met) {
                if cur_lvl >= kb.max_level() {
                    StabilizationQualityGate {
                        state: QualityGateState::StopRollingGoNextLevel,
                        status_badge: "主力已成型 · 满级追上限".into(),
                        headline: format!(
                            "🟢 双核质量已稳血（胜率 {win_pct:.0}%），已满级可补二星五费或盯无同行追三星四/五费"
                        ),
                        checklist,
                        action_verdict: "场面已成型，优先针对下轮对手微调底角站位与破甲集火侧。".into(),
                    }
                } else {
                    StabilizationQualityGate {
                        state: QualityGateState::StopRollingGoNextLevel,
                        status_badge: format!("已锁血达标 · 立即停D上 Lv.{next_lvl}"),
                        headline: format!(
                            "🟢 2★【{carry_name}】与二星前排已成型（胜率 {win_pct:.0}% 能赢大部分对手）！"
                        ),
                        checklist,
                        action_verdict: format!(
                            "🛑 立即停止按 D！切勿为了追全员二星把经济D崩，马上存回 50G 利息准备上 Lv.{next_lvl} 补五费上限！"
                        ),
                    }
                }
            } else if (carry_met || front_met) && win_pct >= 52.0 && !is_emergency && board.hp >= 52 {
                let missing = if !carry_met {
                    format!("2★{carry_name}")
                } else if !tank_name.is_empty() {
                    format!("2★{tank_name}")
                } else {
                    "二星前排".to_string()
                };
                StabilizationQualityGate {
                    state: QualityGateState::SlowRollOnInterest,
                    status_badge: "半锁血态 · 卡20~30G利息补齐双核".into(),
                    headline: format!(
                        "🟡 已出一半核心（血量 {}HP 尚稳），还差【{missing}】即可彻底锁血停手",
                        board.hp
                    ),
                    checklist,
                    action_verdict: format!(
                        "保留 20~30G 利息底仓每轮小搜补出【{missing}】，一旦二星立刻停手存钱上 Lv.{next_lvl}！"
                    ),
                }
            } else {
                let floor_g = if is_emergency || board.hp <= 35 {
                    0
                } else {
                    matchup.survival.allowed_roll_gold_floor.min(20)
                };
                let mut gaps = Vec::new();
                if !carry_met && !carry_name.is_empty() {
                    gaps.push(format!("2★{carry_name}"));
                }
                if !front_met {
                    if !tank_name.is_empty() {
                        gaps.push(format!("2★{tank_name}"));
                    } else {
                        gaps.push("2★前排主坦".to_string());
                    }
                }
                let gap_txt = if gaps.is_empty() {
                    "核心二星质量".to_string()
                } else {
                    gaps.join(" + ")
                };
                StabilizationQualityGate {
                    state: QualityGateState::KeepRollingNow,
                    status_badge: "质量未锁血 · 继续大搜提二星".into(),
                    headline: format!(
                        "🔴 场面尚未稳血（预估胜率 {win_pct:.0}%），当前急缺【{gap_txt}】！"
                    ),
                    checklist,
                    action_verdict: format!(
                        "别贪 50G 利息！在 Lv.{cur_lvl} 下探至 {floor_g}G 底线继续搜出【{gap_txt}】（单次按D主C命中率 {:.1}%），搜出后再停手存钱！",
                        stabilization.primary_carry_roll_hit_pct
                    ),
                }
            }
        }
    }

    /// 2-1 / 3-2 / 4-2 海克斯强化三选一实时辅助选择引擎
    /// 综合：① Blitz/OP.GG 阵容核心强化绑定 + ② 2-1定基调/3-2防纯经济暴毙/4-2拔上限铁律 + ③ 赌狗/速8节奏匹配 + ④ 物法装备防冲突
    pub fn evaluate_augment_choice_advisor(
        kb: &KnowledgeBase,
        board: &BoardState,
        effective_intent: &BaseStrategyIntent,
        item_archetype: ItemArchetype,
        top_recommendations: &[RankedDeckRecommendation],
    ) -> AugmentChoiceReport {
        let valid_choices: Vec<String> = board
            .pending_augment_choices
            .iter()
            .filter(|c| !c.trim().is_empty() && c.as_str() != "海克斯强化三选一")
            .take(3)
            .cloned()
            .collect();

        if valid_choices.is_empty() {
            return AugmentChoiceReport::default();
        }

        let cur_stage = if board.stage.trim().is_empty() || board.stage == "1-1" {
            "2-1".to_string()
        } else {
            board.stage.trim().to_string()
        };
        let is_2_1 = cur_stage.starts_with("2-");
        let is_3_2 = cur_stage.starts_with("3-");
        let is_4_2 = cur_stage.as_str() >= "4-1";

        // 统计本局此前已拿过的纯经济/经验强化个数（用于 3-2 / 4-2 严防“连拿三经济中期白给暴毙”）
        let prev_econ_count = board
            .active_augments
            .iter()
            .filter(|a| kb.classify_augment_semantics(a).0.is_pure_econ_or_xp())
            .count();
        let prev_combat_count = board
            .active_augments
            .iter()
            .filter(|a| kb.classify_augment_semantics(a).0.is_combat_or_item())
            .count();

        // 当前主推阵容核心费用与主羁绊集合
        let top1_opt = top_recommendations.first();
        let mut main_carry_cost: u8 = 4;
        let mut main_traits: BTreeSet<String> = BTreeSet::new();
        if let Some(t1) = top1_opt {
            if t1.deck.playstyle_tags.iter().any(|t| t.contains("5级慢D") || t.contains("6级慢D")) {
                main_carry_cost = 2;
            } else if t1.deck.playstyle_tags.iter().any(|t| t.contains("7级慢D")) {
                main_carry_cost = 3;
            }
            for fu in &t1.deck.final_units {
                if let Some(ch) = kb.get_champion(&fu.name) {
                    if fu.tier >= 3 && ch.cost <= 2 {
                        main_carry_cost = ch.cost;
                    }
                    for tr in &ch.traits {
                        main_traits.insert(tr.clone());
                    }
                }
            }
        }
        if let Some(tr_int) = &effective_intent.target_trait {
            main_traits.insert(tr_int.clone());
        }
        if let Some(c_int) = &effective_intent.target_carry
            && let Some(ch) = kb.get_champion(c_int)
        {
            main_carry_cost = ch.cost;
        }
        let is_low_cost_reroll = main_carry_cost <= 2;

        let slot_names = ["左卡", "中卡", "右卡"];
        let mut options: Vec<RankedAugmentOption> = Vec::with_capacity(valid_choices.len());

        for (idx, cand) in valid_choices.iter().enumerate() {
            let (cat, aug_opt, is_magic_only, is_phys_only) = kb.classify_augment_semantics(cand);
            let mut score = 50.0f32;
            let mut reasons: Vec<String> = Vec::new();
            let mut hard_trap = false;

            // 维度 1：双擎阵容大数据核心强化绑定 / 专属英雄 / 对口纹章
            let mut hit_deck_name: Option<String> = None;
            for rec in top_recommendations.iter().take(3) {
                if rec
                    .deck
                    .anchor_augments
                    .iter()
                    .any(|aa| aa == cand || aa.contains(cand) || cand.contains(aa))
                {
                    hit_deck_name = Some(rec.deck.name_cn.clone());
                    break;
                }
            }
            if let Some(dk_n) = hit_deck_name {
                score += 36.0;
                reasons.push(format!("契合高胜率阵容【{dk_n}】核心推荐强化"));
            }

            match &cat {
                AugmentTacticalCategory::HeroSpecific(hero) => {
                    let copies = board.owned_unit_copies().get(hero).copied().unwrap_or(0);
                    if is_2_1 || copies >= 2 || effective_intent.target_carry.as_deref() == Some(hero.as_str()) {
                        score += 28.0 + (copies as f32 * 4.0).min(12.0);
                        reasons.push(format!("拿了可直接围绕【{hero}】走专属赌三星强阵"));
                    } else if effective_intent.is_active() {
                        score -= 34.0;
                        hard_trap = true;
                        reasons.push(format!("与当前已定路线冲突（需重头赌【{hero}】）"));
                    }
                }
                AugmentTacticalCategory::TraitEmblem(tr) => {
                    if tr == "多羁绊纹章" {
                        score += if is_2_1 || is_3_2 { 22.0 } else { 10.0 };
                        reasons.push("多羁绊纹章上限极高，后期可直通九五/史密奇".into());
                    } else if main_traits.contains(tr) || board.active_traits.contains_key(tr) {
                        score += 30.0;
                        reasons.push(format!("完美契合当前主线【{tr}】开高阶大羁绊"));
                    } else if is_2_1 && !effective_intent.user_explicit {
                        score += 8.0;
                        reasons.push(format!("2-1 可围绕【{tr}】转职灵活定阵"));
                    } else {
                        score -= 28.0;
                        hard_trap = true;
                        reasons.push(format!("【{tr}】转职与当前阵容毫无交集"));
                    }
                }
                _ => {}
            }

            // 维度 2：2-1 定基调 / 3-2 补短板防纯经济暴毙 / 4-2 决战提上限铁律
            if is_2_1 {
                match cat {
                    AugmentTacticalCategory::PureEconomy | AugmentTacticalCategory::FastLevelXp => {
                        if !is_low_cost_reroll || matches!(cat, AugmentTacticalCategory::PureEconomy) {
                            score += 15.0;
                            reasons.push("2-1 经济/经验复利滚雪球收益最大化".into());
                        }
                    }
                    AugmentTacticalCategory::ItemArtifact | AugmentTacticalCategory::CombatPower => {
                        score += 14.0;
                        reasons.push("2-1 即战力/装备通用性强，易打连胜保血".into());
                    }
                    AugmentTacticalCategory::RerollTempo => {
                        if is_low_cost_reroll {
                            score += 24.0;
                            reasons.push("低费赌狗阵在 2-1 必拿免费刷新提速追三".into());
                        } else {
                            score += 6.0;
                        }
                    }
                    _ => {}
                }
            } else if is_3_2 {
                let need_combat_badly = prev_econ_count >= 1 || board.hp < 68 || board.streak_count <= -3;
                if need_combat_badly {
                    if cat.is_combat_or_item() {
                        score += 22.0;
                        reasons.push(if prev_econ_count >= 1 {
                            "2-1 已拿经济类，3-2 必补战力/装备稳住中期血线".into()
                        } else {
                            format!("当前仅 {}HP 急需补即战力止血锁血", board.hp)
                        });
                    } else if cat.is_pure_econ_or_xp() {
                        score -= 25.0;
                        hard_trap = true;
                        reasons.push("避坑：连拿纯经济会导致4阶段毫无战力被满入暴毙".into());
                    }
                } else if prev_combat_count >= 1 && board.hp >= 76 && cat.is_pure_econ_or_xp() && !is_low_cost_reroll {
                    score += 15.0;
                    reasons.push("血量健康且已有战力符文，3-2 补经济/经验可速冲 8/9 级".into());
                } else if cat.is_combat_or_item() {
                    score += 14.0;
                    reasons.push("3-2 扎实提升中期团战强度".into());
                }
            } else if is_4_2 {
                if cat.is_combat_or_item() {
                    score += 24.0;
                    reasons.push("4-2 决胜期必拿即战力/神装直接拔高主C团战上限".into());
                } else if matches!(cat, AugmentTacticalCategory::PureEconomy) {
                    score -= 24.0;
                    hard_trap = true;
                    reasons.push("4-2 拿纯经济已无回合滚利，严重亏决战战力".into());
                }
            }

            // 维度 3：阵容节奏匹配（赌狗禁拿速升经验类，速8运营优选升级类）
            if is_low_cost_reroll && matches!(cat, AugmentTacticalCategory::FastLevelXp) {
                score -= 30.0;
                hard_trap = true;
                reasons.push("避坑：低费赌三星需压等级卡概率，拿升级符文自毁刷卡率".into());
            } else if !is_low_cost_reroll && main_carry_cost >= 4 {
                if matches!(cat, AugmentTacticalCategory::FastLevelXp) && !is_4_2 {
                    score += 12.0;
                    reasons.push("完美加速速 8 / 速 9 找高费主 C 节奏".into());
                }
                if let Some(a) = aug_opt
                    && (a.desc.contains("1费") || a.desc.contains("2费"))
                    && !a.desc.contains("4费")
                {
                    score -= 22.0;
                    hard_trap = true;
                    reasons.push("仅加成低费卡，与高费运营主线不符".into());
                }
            }

            // 维度 4：物 / 法装备流派防冲突
            if matches!(item_archetype, ItemArchetype::PhysicalCarry | ItemArchetype::MeleeBruiser)
                && is_magic_only
            {
                score -= 24.0;
                hard_trap = true;
                reasons.push("属性冲突：当前装备偏物理/战士，纯法强收益极低".into());
            } else if matches!(item_archetype, ItemArchetype::MagicCaster) && is_phys_only {
                score -= 24.0;
                hard_trap = true;
                reasons.push("属性冲突：当前装备偏法系，纯攻击力/破甲无收益".into());
            }

            if reasons.is_empty() {
                reasons.push(format!("{}通用强化，可平稳过渡", cat.short_label()));
            }

            options.push(RankedAugmentOption {
                slot_label: slot_names.get(idx).copied().unwrap_or("候选").to_string(),
                name: cand.clone(),
                category_badge: cat.short_label().to_string(),
                verdict: if hard_trap || score < 38.0 {
                    AugmentPickVerdict::AvoidTrap
                } else {
                    AugmentPickVerdict::ViableFlex
                },
                score,
                reason: reasons.join("；"),
            });
        }

        options.sort_by(|a, b| b.score.total_cmp(&a.score));
        if let Some(first) = options.first_mut() {
            first.verdict = AugmentPickVerdict::TopPick;
        }

        let headline = if let Some(best) = options.first() {
            format!(
                "★ 首选【{}】({}·{})",
                best.name, best.slot_label, best.category_badge
            )
        } else {
            "海克斯强化三选一推荐".to_string()
        };

        AugmentChoiceReport {
            is_active: true,
            stage: cur_stage,
            headline,
            options,
        }
    }
}
