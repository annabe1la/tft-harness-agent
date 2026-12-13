use crate::combat_sim::{CombatMatchupReport, CombatSimulator};
use crate::config::LlmConfig;
use crate::economy::{ChaseStatus, ContestedAction, EconomyEngine, ThreeStarReport};
use crate::kb::KnowledgeBase;
use crate::llm::LlmClient;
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

    #[allow(clippy::too_many_arguments)]
    pub fn run_full_analysis(
        base_dir: &Path,
        kb: &KnowledgeBase,
        llm_cfg: &LlmConfig,
        proxy_url: &str,
        board: &BoardState,
        ledger: &ScoutLedger,
        tracker: &MatchmakingTracker,
        learned_offsets: &BTreeMap<String, f32>,
        dry_roll_gold_spent: Option<i32>,
        user_question: Option<&str>,
        image_b64: Option<&str>,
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
        let pre_guardrails = Self::build_pre_guardrails(board, three_star.as_ref(), &quests, &meta_report, &next_opponent);

        let mut used_llm = false;
        let raw_val = if LlmClient::is_configured(llm_cfg) {
            let (sys_p, usr_p) = Self::build_prompts(
                base_dir,
                kb,
                board,
                ledger,
                three_star.as_ref(),
                &matchup,
                &quests,
                &meta_report,
                &next_opponent,
                &pre_guardrails,
                clean_q,
            );
            let img = if llm_cfg.vision_enabled { image_b64 } else { None };
            match LlmClient::chat_json(llm_cfg, proxy_url, &sys_p, &usr_p, img) {
                Ok(v) => {
                    used_llm = true;
                    v
                }
                Err(err) => Self::build_deterministic_output(&meta_report, clean_q, Some(&err)),
            }
        } else {
            Self::build_deterministic_output(&meta_report, clean_q, None)
        };

        let source = if used_llm {
            format!("多回合战术剧本引擎 + LLM ({})", llm_cfg.model)
        } else {
            "本地多回合动态剧本 + 霉运止损物理引擎".to_string()
        };

        let mut advice = Self::verify_and_sanitize(&raw_val, board, three_star.as_ref(), &matchup, &meta_report, source);
        advice.asked_question = clean_q.map(|s| s.to_string());

        FullAnalysisBundle {
            advice,
            three_star,
            matchup,
            quests,
            meta_report,
            next_opponent,
        }
    }

    pub fn build_pre_guardrails(
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        quests: &[SpecialQuestInsight],
        meta_report: &DynamicMetaReport,
        next_opp: &NextOpponentPrediction,
    ) -> Vec<String> {
        let mut rules = vec![
            "【多回合剧本原则】必须输出管用未来 3~5 个回合的分步时间轴计划与 If-Then 应变分支（含运气差 D 不到 Key 牌时的装备兼容平替止损路线），不要只谈当前一屏商店。".into(),
        ];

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
            } else if rep.cost == 7 && !rep.is_unlocked {
                rules.push(format!(
                    "【7费未解锁护栏】【{}】未完成局内解锁任务，当前商店刷新率为绝对 0%，严禁建议花钱刷新搜它！",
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

    #[allow(clippy::too_many_arguments)]
    fn build_prompts(
        base_dir: &Path,
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        meta_report: &DynamicMetaReport,
        next_opp: &NextOpponentPrediction,
        guardrails: &[String],
        user_question: Option<&str>,
    ) -> (String, String) {
        let harness_dir = base_dir.join("harness");
        let sys_tpl = fs::read_to_string(harness_dir.join("prompts").join("system.md")).unwrap_or_default();
        let meta_md = fs::read_to_string(harness_dir.join("meta_principles.md")).unwrap_or_default();
        let system_prompt = format!("{sys_tpl}\n\n{meta_md}");

        let mut involved_champs: Vec<String> = board.shop_cards.clone();
        for u in board.ally_units.iter().chain(board.enemy_units.iter()) {
            involved_champs.push(u.name.clone());
        }
        for hu in &meta_report.priority_hold_units {
            involved_champs.push(hu.name.clone());
        }
        if let Some(r) = report {
            involved_champs.push(r.target_name.clone());
        }
        let trait_names: Vec<String> = board.active_traits.keys().cloned().collect();
        let kb_facts = kb.build_fact_context(&involved_champs, &trait_names);
        let skills_md = Self::load_matching_skills(&harness_dir, &trait_names);

        let q_block = match user_question {
            Some(q) => format!("【玩家当前主动提出的核心疑惑（请优先正面解答！）】\n>>> {q}\n\n"),
            None => String::new(),
        };

        let user_prompt = format!(
            "{q_block}【硬护栏约束】\n{}\n\n【本地引擎预推演的多回合剧本与非酋止损平替方案】\n{}\n\n【全厅对手排除池与行为习惯侧写】\n{}\n\n【第一性原理战斗物理账单】\n{}\n\n【特殊棱彩任务求解】\n{}\n\n【追三星五费/七费数学报告】\n{}\n\n【当前盘面与存活同行记牌快照】\n盘面: {}\n同行记牌: {}\n\n{}\n\n【本赛季版本同步与本机自学习经验】\n{}",
            guardrails.join("\n"),
            serde_json::to_string_pretty(meta_report).unwrap_or_default(),
            serde_json::to_string_pretty(next_opp).unwrap_or_default(),
            serde_json::to_string_pretty(matchup).unwrap_or_default(),
            serde_json::to_string_pretty(quests).unwrap_or_default(),
            serde_json::to_string_pretty(&report).unwrap_or_else(|_| "无".into()),
            serde_json::to_string(board).unwrap_or_default(),
            serde_json::to_string(ledger).unwrap_or_default(),
            kb_facts,
            skills_md
        );
        (system_prompt, user_prompt)
    }

    fn load_matching_skills(harness_dir: &Path, active_traits: &[String]) -> String {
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
            let blocked = !rep.is_mathematically_possible || (rep.cost == 7 && !rep.is_unlocked);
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
