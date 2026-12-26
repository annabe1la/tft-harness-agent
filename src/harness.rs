use crate::combat_sim::{CombatMatchupReport, CombatSimulator};
use crate::economy::{
    ChaseStatus, ContestedAction, EconomyEngine, RealtimeEconTimelineReport, StreakScenario,
    ThreeStarReport,
};
use crate::kb::KnowledgeBase;
use crate::matchmaking::{MatchmakingTracker, NextOpponentPrediction};
use crate::meta_advisor::{DynamicMetaReport, MetaAdvisor, TurnMilestone};
use crate::quest_solver::{QuestSolver, SpecialQuestInsight};
use crate::state::{BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TacticalAdvice {
    /// 询问触发时的阶段与玩家问题记录
    pub asked_question: Option<String>,
    /// 板块 1：核心解惑与战略定调
    pub primary_goal_badge: String,
    pub primary_goal_detail: String,
    /// 板块 2：未来 3~5 回合分步时间轴剧本
    pub timeline_steps: Vec<TurnMilestone>,
    /// 板块 3 附加：If-Then 动态应变与非酋止损分支
    pub if_then_branches: Vec<String>,
    /// 战力与追三状态徽章
    pub winrate_headline: String,
    pub three_star_badge: String,
    pub engine_source: String,
    pub guardrail_violations: Vec<String>,
}

impl Default for TacticalAdvice {
    fn default() -> Self {
        Self {
            asked_question: None,
            primary_goal_badge: "按需问策待命".into(),
            primary_goal_detail: "平时零打扰静默记录交战对手；当你对路线/海克斯/D不到牌有疑惑时，按 Alt+1 快问或 Alt+Q 带问题问 AI 生成多回合剧本".into(),
            timeline_steps: Vec::new(),
            if_then_branches: Vec::new(),
            winrate_headline: "第一性原理物理引擎就绪".into(),
            three_star_badge: String::new(),
            engine_source: "多回合动态剧本 + 对手行为学习引擎".into(),
            guardrail_violations: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FullAnalysisBundle {
    pub advice: TacticalAdvice,
    pub three_star: Option<ThreeStarReport>,
    pub matchup: CombatMatchupReport,
    pub quests: Vec<SpecialQuestInsight>,
    pub meta_report: DynamicMetaReport,
    pub next_opponent: NextOpponentPrediction,
    pub econ_timeline: RealtimeEconTimelineReport,
}

pub struct HarnessEngine;

impl HarnessEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_instant_local(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        tracker: &MatchmakingTracker,
        learned_offsets: &BTreeMap<String, f32>,
        dry_roll_gold_spent: Option<i32>,
        user_question: Option<&str>,
    ) -> (
        Option<ThreeStarReport>,
        CombatMatchupReport,
        Vec<SpecialQuestInsight>,
        NextOpponentPrediction,
        DynamicMetaReport,
    ) {
        let three_star = EconomyEngine::evaluate_three_star(kb, board, ledger);
        let matchup = CombatSimulator::simulate_matchup(kb, board);
        let quests = QuestSolver::solve_active_quests(kb, board, &matchup);
        let next_opponent = tracker.predict_next_opponents();
        let meta_report = MetaAdvisor::evaluate_dynamic(
            kb,
            board,
            ledger,
            learned_offsets,
            three_star.as_ref(),
            &matchup,
            &quests,
            &next_opponent,
            dry_roll_gold_spent,
            user_question,
        );
        (three_star, matchup, quests, next_opponent, meta_report)
    }

    /// 0ms 本地即时战术数据包：在发起流式 AI 请求的同时，先把本地物理引擎算出的留牌、胜率与多回合时间轴立刻渲染上屏！
    #[allow(clippy::too_many_arguments)]
    pub fn build_instant_bundle(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        tracker: &MatchmakingTracker,
        learned_offsets: &BTreeMap<String, f32>,
        dry_roll_gold_spent: Option<i32>,
        user_question: Option<&str>,
    ) -> FullAnalysisBundle {
        let clean_q = user_question.map(str::trim).filter(|s| !s.is_empty());
        let (three_star, matchup, quests, next_opponent, meta_report) = Self::evaluate_instant_local(
            kb,
            board,
            ledger,
            tracker,
            learned_offsets,
            dry_roll_gold_spent,
            clean_q,
        );
        let raw_val = Self::build_deterministic_output(&meta_report, clean_q, None);
        let mut advice = Self::verify_and_sanitize(
            &raw_val,
            board,
            three_star.as_ref(),
            &matchup,
            &meta_report,
            "本地第一性原理物理引擎 (0ms 实时)".into(),
        );
        advice.asked_question = clean_q.map(|s| s.to_string());
        let carry_hint_pair: Option<(String, u8)> = meta_report
            .priority_hold_units
            .iter()
            .find(|u| u.role_tag.contains("主C"))
            .map(|u| (u.name.clone(), u.cost));
        let econ_timeline = EconomyEngine::evaluate_realtime_economy_timeline_for_comp(
            kb,
            board,
            StreakScenario::CurrentMomentum,
            meta_report.stabilization.expected_stabilize_gold,
            carry_hint_pair.as_ref().map(|(n, c)| (n.as_str(), *c)),
        );
        FullAnalysisBundle {
            advice,
            three_star,
            matchup,
            quests,
            meta_report,
            next_opponent,
            econ_timeline,
        }
    }

    /// 生成供 SSE 流式实时助手使用的超低延迟提示词（兼容基准测试）
    #[allow(dead_code)]
    pub fn build_realtime_stream_prompts(
        base_dir: &Path,
        kb: &KnowledgeBase,
        board: &BoardState,
        bundle: &FullAnalysisBundle,
        trigger_reason: &str,
        user_question: Option<&str>,
    ) -> (String, String) {
        let harness_dir = base_dir.join("harness");
        let meta_md = fs::read_to_string(harness_dir.join("meta_principles.md")).unwrap_or_default();
        let guardrails = Self::build_pre_guardrails(
            board,
            bundle.three_star.as_ref(),
            &bundle.matchup,
            &bundle.quests,
            &bundle.meta_report,
            &bundle.next_opponent,
        );

        let sys_prompt = format!(
            "你是顶尖《云顶之弈》国服第一性原理战略参谋（当前版本：{} · {}）。\n\
             请直接输出干脆利落的纯中文战术指令（严禁输出 JSON 代码块或废话寒暄，总字数控制在 160 字以内）：\n\
             1. 【绝对尊重玩家主线但保持海克斯弹性】：若玩家已指定想玩的路线/羁绊（见下方【当前基本策略基调】），严禁推荐与该体系无关的废卡！仅在 3-2/4-2 海克斯明显更契合其他兼容路线或同行卡死时提示弹性变阵选择。\n\
             2. 【精准经济曲线与数学期望锁血】：结合整十利息断点（10~50G）、无损余钱与下方算好的【锁血数学期望节点】，明确指出本轮买哪张卡/是否破利息、具体在哪个阶段升几级花多少期望金币把哪几张 Key 牌 D 到 2★/3★ 锁血，以及配合装备合成能打出什么实战效果（若附带截图，请直接读取图中棋盘星级与左侧装备栏散件给出具体合装指令！）。\n\
             3. 【后期富裕经济上限】：后期若经济富裕且无同行卡死，主动评估留牌或卖非核心卡抽三星 4费/5费/7费。\n\
             必须严格遵守以下数学硬护栏结论：\n{meta_md}",
            kb.season_id, kb.season_rules.season_name
        );

        let holds: Vec<String> = bundle
            .meta_report
            .priority_hold_units
            .iter()
            .map(|u| format!("{}({})", u.name, u.role_tag))
            .collect();

        let q_header = match user_question.map(str::trim).filter(|s| !s.is_empty()) {
            Some(q) => format!("【玩家主动提问（请第 1 行直接正面回答！）】：{q}\n"),
            None => format!("【按键触发实时参谋】：{trigger_reason}\n"),
        };

        let mut involved_champs: Vec<String> = board.shop_cards.clone();
        for u in &board.ally_units {
            involved_champs.push(u.name.clone());
        }
        for orb_u in &board.orb_reward_units {
            involved_champs.push(orb_u.clone());
        }
        for hu in bundle.meta_report.priority_hold_units.iter().take(6) {
            involved_champs.push(hu.name.clone());
        }
        let mut trait_names: Vec<String> = board.active_traits.keys().cloned().collect();
        if let Some(t_intent) = &board.base_intent.target_trait
            && !trait_names.contains(t_intent)
        {
            trait_names.push(t_intent.clone());
        }
        let kb_facts = kb.build_fact_context(&involved_champs, &trait_names);
        let skills_md = Self::load_matching_skills(&harness_dir, &kb.season_id, &trait_names);

        let ec = &bundle.meta_report.econ_curve;
        let st = &bundle.meta_report.stabilization;
        let et = &bundle.econ_timeline;
        let streak_alert_str = et
            .streak_tactical_alert
            .as_deref()
            .unwrap_or("无紧迫断连/卡息风险");
        let alp = &et.auto_level_plan;
        let special_unlock_str = if let Some(sp) = &alp.special_trait_unlock_plan {
            format!(
                "\n【多羁绊天梯/7费解锁专项规划】{} | {} | 步骤: {}\n",
                sp.mode_title,
                sp.flash_roster_summary,
                sp.execution_steps.join(" ; ")
            )
        } else {
            String::new()
        };
        let three_star_line = if let Some(ts) = &bundle.three_star {
            format!(
                "目标【三星{}费 {}】池余{}/{} | 现+可卖共{}G vs P80稳妥{}G ({})",
                ts.cost,
                ts.target_name,
                ts.pool_remaining_target,
                ts.pool_size,
                ts.total_available_gold,
                ts.p80_total_gold,
                ts.tactical_actions.first().cloned().unwrap_or_default()
            )
        } else {
            "当前阶段以二星锁血与经济运营为主".to_string()
        };

        let cd = &bundle.meta_report.comp_direction;
        let top_comp_evidence: Vec<String> = bundle
            .meta_report
            .top_recommendations
            .iter()
            .take(3)
            .enumerate()
            .map(|(i, r)| {
                let extra = if !r.deck.play_condition_hint.is_empty() {
                    format!(" · {}", r.deck.play_condition_hint)
                } else {
                    String::new()
                };
                format!(
                    "Top{}[{}]: {}({}% | {}{extra})",
                    i + 1,
                    r.deck.source,
                    r.deck.name_cn,
                    r.match_percent,
                    r.why_this_deck
                )
            })
            .collect();
        let craft_hint_line = cd
            .anvil_pick_advice
            .as_deref()
            .or(cd.immediate_craft_instruction.as_deref())
            .unwrap_or("暂无可立即两两直合的主C神装散件");

        let usr_prompt = format!(
            "{q_header}\
             【当前基本策略基调】{} {}\n\
             【🧭 这把玩什么 · 实时来牌&野怪爆装定阵罗盘】阶段姿态: {} | {} | Top3证据: {}\n\
             【🎒 野怪爆装 & 奖励棋子库存】装备席: {:?} | 野怪爆卡/在场奖励卡: {:?} | 合装/锻造指令: {}\n\
             【实时盘面 & 真实扣血容错】阶段 {} | {} | 直升需{}G | 连胜败: {} (+{}G/{}G息上限) | 生命 {}HP ({} · {})\n\
             【全自动上人口全景规划】节奏: {} | 本轮F键指令: {} | 三级路线: {}\n\
             【全源经济节点链 (Lv.人口+持有经济G)】{} | 连胜败铁律: {} | 活跃修正源: {:?}{special_unlock_str}\
             【左侧已激活羁绊】{:?} | 已选强化: {:?}\n\
             【当前商店】{:?} ({} | {})\n\
             【锁血数学期望 & 装备效果】节点: {} | 目标: {:?} | 期望耗资 {}G (P80 {}G，单D命中 {:.1}%) vs 预计净搜牌金 {}G | 效果: {}\n\
             【局势评估】{} | 推荐主线留牌: [{}]\n\
             【后期追三星4/5/7费评估】{three_star_line}\n\
             【下轮候选对手】{} | {}\n\
             【硬护栏约束】\n{}\n\
             {kb_facts}\n\
             {skills_md}",
            bundle.meta_report.active_strategy_label,
            bundle.meta_report.augment_flex_tip.as_deref().unwrap_or(""),
            cd.phase_badge,
            cd.headline,
            top_comp_evidence.join(" ; "),
            board.item_bench,
            board.orb_reward_units,
            craft_hint_line,
            board.stage,
            et.current_snapshot_badge,
            ec.level_up_cost_now,
            et.streak_badge,
            ec.current_interest,
            et.factors.max_interest,
            board.hp,
            bundle.matchup.survival.badge_short,
            bundle.matchup.survival.formula_breakdown,
            alp.pace_archetype_label,
            alp.current_turn.headline,
            alp.hud_level_plan_line,
            et.hud_compact_chain,
            streak_alert_str,
            et.factors.active_tags,
            board.active_traits,
            board.active_augments,
            board.shop_cards,
            cd.turn_shop_verdict,
            ec.shop_buy_interest_note,
            st.launch_window,
            st.key_targets,
            st.expected_stabilize_gold,
            st.p80_stabilize_gold,
            st.primary_carry_roll_hit_pct,
            st.projected_roll_budget,
            st.item_synergy_effect,
            bundle.matchup.verdict,
            holds.join(", "),
            bundle.next_opponent.hud_headline,
            bundle.next_opponent.behavior_counter_headline,
            guardrails.join("\n")
        );

        (sys_prompt, usr_prompt)
    }

    /// 当用户尚未填写 API Key 时，为实时参谋回复舱生成清晰的本地确定性 3 行即时解答
    #[allow(dead_code)]
    pub fn format_instant_local_reply(
        board: &BoardState,
        bundle: &FullAnalysisBundle,
        user_question: Option<&str>,
    ) -> String {
        let shop_hits: Vec<String> = board
            .shop_cards
            .iter()
            .filter(|s| {
                bundle
                    .meta_report
                    .priority_hold_units
                    .iter()
                    .any(|h| &h.name == *s)
            })
            .cloned()
            .collect();
        let shop_line = if !shop_hits.is_empty() {
            format!("立即买下商店中的【{}】！", shop_hits.join(" / "))
        } else {
            String::new()
        };
        let step1 = bundle
            .meta_report
            .timeline_playbook
            .first()
            .map(|s| format!("{}: {}", s.stage_window, s.action_plan))
            .unwrap_or_default();
        let cd = &bundle.meta_report.comp_direction;
        let craft_part = cd
            .anvil_pick_advice
            .as_ref()
            .or(cd.immediate_craft_instruction.as_ref())
            .map(|s| format!(" | {s}"))
            .unwrap_or_default();
        if let Some(q) = user_question.map(str::trim).filter(|s| !s.is_empty()) {
            format!(
                "▶ 定阵方向：{} ({}){craft_part}\n▶ 针对「{q}」：{shop_line}{}\n▶ 节奏节点：{step1}",
                cd.headline,
                cd.phase_badge,
                bundle.meta_report.primary_goal.action_text,
            )
        } else {
            format!(
                "▶ 这把推荐玩：{} ({}){craft_part}\n▶ 本轮动作：{shop_line}{}\n▶ 后续节奏：{step1}",
                cd.headline,
                cd.phase_badge,
                bundle.meta_report.primary_goal.action_text,
            )
        }
    }

    #[allow(dead_code)]
    pub fn build_pre_guardrails(
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        meta_report: &DynamicMetaReport,
        next_opp: &NextOpponentPrediction,
    ) -> Vec<String> {
        let mut rules = vec![
            "【多回合剧本原则】必须输出管用未来 3~5 个回合的分步时间轴计划与 If-Then 应变分支（含运气差 D 不到 Key 牌时的装备兼容平替止损路线），不要只谈当前一屏商店。".into(),
        ];

        if let Some(em_dir) = &matchup.survival.emergency_directive {
            rules.insert(
                0,
                format!(
                    "【🚨生死容错最高硬护栏】{em_dir}（严禁在当前容错状态下建议玩家卡 50G 利息慢 D 或留散件等选秀！）"
                ),
            );
        }

        if meta_report.bailout_plan.is_urgent {
            rules.push(format!(
                "【非酋止损硬指令】玩家当前搜牌受阻，必须优先采纳装备兼容止损建议：{}",
                meta_report.bailout_plan.advice
            ));
        }

        for denial in &next_opp.denial_hold_alerts {
            rules.push(format!("【对手行为卡牌指令】{denial}"));
        }

        if let Some(alert) = &meta_report.pool_alert {
            match alert.action {
                ContestedAction::PreemptRollNow | ContestedAction::LowCostPeakWindow | ContestedAction::PivotAway => {
                    rules.push(format!("【动态卡池博弈硬指令】{}", alert.advice));
                }
                ContestedAction::SafePace => {}
            }
        }

        if board.level <= 7 {
            rules.push(format!("【等级护栏】当前仅 Lv.{}，严禁建议搜三星五费或七费。", board.level));
        }
        if let Some(rep) = report {
            if !rep.is_mathematically_possible {
                rules.push(format!(
                    "【死卡一票否决】目标【{}】已被对手卡死（{}），严禁在任何句子中建议继续搜该卡三星！必须建议改追 {:?} 或保血。",
                    rep.target_name,
                    rep.blocker_reason.as_deref().unwrap_or(""),
                    rep.alternative_targets
                ));
            } else if !rep.is_unlocked {
                rules.push(format!(
                    "【特殊高费未解锁护栏】【{}】未完成局内解锁任务，当前商店刷新率为绝对 0%，严禁建议花钱刷新搜它！",
                    rep.target_name
                ));
            } else if rep.status == ChaseStatus::Red {
                rules.push(format!(
                    "【资金风控护栏】追【{}】三星 80% 稳妥线需 {}G（买牌本金 {}G），当前可用仅 {}G，严禁建议卖掉主力阵容硬赌！",
                    rep.target_name, rep.p80_total_gold, rep.unit_purchase_gold, rep.total_available_gold
                ));
            }
        }
        for q in quests {
            if let Some(risk) = &q.blocker_or_risk {
                rules.push(format!("【特殊机制优先护栏】{} -> {}", q.quest_title, risk));
            }
        }
        rules
    }

    #[allow(dead_code)]
    fn load_matching_skills(harness_dir: &Path, active_season_id: &str, active_traits: &[String]) -> String {
        let skills_dir = harness_dir.join("skills");
        let Ok(entries) = fs::read_dir(skills_dir) else {
            return String::new();
        };
        let mut blocks = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "md")
                && let Ok(txt) = fs::read_to_string(&p)
            {
                // 若技能卡声明了 season: "xxx"，仅在当前激活大版本匹配时才加载（防止切赛季串入旧攻略）
                if let Some(season_line) = txt.lines().take(8).find(|l| l.trim_start().starts_with("season:")) {
                    let declared = season_line
                        .split_once(':')
                        .map(|(_, v)| v.trim().trim_matches('"').trim_matches('\''))
                        .unwrap_or("");
                    if !declared.is_empty() && !active_season_id.starts_with(declared) {
                        continue;
                    }
                }
                let hit = txt.contains("\"always\"")
                    || txt.contains("\"three_star\"")
                    || active_traits.iter().any(|t| txt.contains(t));
                if hit {
                    blocks.push(txt);
                }
            }
        }
        blocks.truncate(5);
        blocks.join("\n\n")
    }

    fn build_deterministic_output(
        meta_report: &DynamicMetaReport,
        user_question: Option<&str>,
        llm_err: Option<&str>,
    ) -> Value {
        let mut goal_detail = if let Some(q) = user_question {
            format!("针对「{q}」：{}", meta_report.primary_goal.action_text)
        } else {
            meta_report.primary_goal.action_text.clone()
        };
        if let Some(err) = llm_err {
            goal_detail = format!("{goal_detail} (AI接口回退本地剧本引擎: {err})");
        }

        serde_json::json!({
            "primary_goal_badge": meta_report.primary_goal.badge,
            "primary_goal_detail": goal_detail,
            "timeline_steps": meta_report.timeline_playbook,
            "if_then_branches": meta_report.if_then_branches,
            "three_star_badge": ""
        })
    }

    pub fn verify_and_sanitize(
        raw: &Value,
        _board: &BoardState,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        meta_report: &DynamicMetaReport,
        engine_source: String,
    ) -> TacticalAdvice {
        let mut violations = Vec::new();

        let mut goal_badge = raw
            .get("primary_goal_badge")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if goal_badge.is_empty() {
            goal_badge = meta_report.primary_goal.badge.clone();
        }

        let mut goal_detail = raw
            .get("primary_goal_detail")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if goal_detail.is_empty() {
            goal_detail = meta_report.primary_goal.action_text.clone();
        }

        let mut timeline_steps: Vec<TurnMilestone> = raw
            .get("timeline_steps")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .filter(|v: &Vec<TurnMilestone>| !v.is_empty())
            .unwrap_or_else(|| meta_report.timeline_playbook.clone());
        timeline_steps.truncate(4);

        let mut if_then_branches: Vec<String> = raw
            .get("if_then_branches")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| meta_report.if_then_branches.clone());
        if_then_branches.truncate(3);

        let mut badge = raw
            .get("three_star_badge")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        // 后置硬护栏校验：拦截任何违背 9 张卡池生死线或 7 费未解锁规则的模型幻觉
        if let Some(rep) = report {
            let timeline_flat: String = timeline_steps
                .iter()
                .map(|s| format!("{}{}", s.stage_window, s.action_plan))
                .collect();
            let combined = format!("{goal_badge} {goal_detail} {timeline_flat} {badge}").replace(' ', "");
            let blocked = !rep.is_mathematically_possible || !rep.is_unlocked;
            if blocked {
                for bad in [
                    format!("梭哈{}", rep.target_name),
                    format!("硬搜{}", rep.target_name),
                    format!("卖阵追{}", rep.target_name),
                    format!("全力搜{}", rep.target_name),
                ] {
                    if combined.contains(&bad) {
                        violations.push(format!("intercepted_hallucination:{bad}"));
                    }
                }
                badge = if !rep.is_mathematically_possible {
                    format!(
                        "【{}】已死卡禁追3★ (池余 {}/{})",
                        rep.target_name, rep.pool_remaining_target, rep.pool_size
                    )
                } else {
                    format!("【{}】未完成解锁任务 (出率 0%)", rep.target_name)
                };
                if !violations.is_empty()
                    && let Some(first_safe) = rep.tactical_actions.first()
                {
                    goal_badge = "死卡阻断保护".into();
                    goal_detail = first_safe.clone();
                    timeline_steps = meta_report.timeline_playbook.clone();
                }
            } else if badge.is_empty() {
                badge = format!(
                    "追3★【{}】池余 {}/{} · P80稳妥线 {}G (可用 {}G)",
                    rep.target_name,
                    rep.pool_remaining_target,
                    rep.pool_size,
                    rep.p80_total_gold,
                    rep.total_available_gold
                );
            }
        } else if let Some(alert) = &meta_report.pool_alert
            && badge.is_empty()
        {
            badge = format!(
                "卡池追踪【{}】({}费): 我方{}张 / 同行{}张 · 池余 {}/{}",
                alert.unit_name, alert.cost, alert.self_copies, alert.enemy_copies, alert.pool_remaining, alert.pool_size
            );
        }

        let winrate_headline = format!(
            "当前场面推演胜率 {:.0}% · 我方前排扛 {:.1}s vs 敌崩溃 {:.1}s",
            matchup.win_probability_pct, matchup.ally_frontline_ttc_sec, matchup.enemy_frontline_ttc_sec
        );

        TacticalAdvice {
            asked_question: None,
            primary_goal_badge: goal_badge,
            primary_goal_detail: goal_detail,
            timeline_steps,
            if_then_branches,
            winrate_headline,
            three_star_badge: badge,
            engine_source,
            guardrail_violations: violations,
        }
    }
}
