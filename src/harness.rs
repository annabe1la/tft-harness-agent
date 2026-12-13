use crate::combat_sim::{CombatMatchupReport, CombatSimulator};
use crate::config::LlmConfig;
use crate::economy::{ChaseStatus, EconomyEngine, ThreeStarReport};
use crate::kb::KnowledgeBase;
use crate::llm::LlmClient;
use crate::meta_advisor::{DualBrainMetaReport, MetaAdvisor, StrategyPhase};
use crate::quest_solver::{QuestSolver, SpecialQuestInsight};
use crate::state::{BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TacticalAdvice {
    pub overlay_lines: Vec<String>,
    pub three_star_badge: String,
    pub matchup_badge: String,
    pub detail_report: String,
    pub engine_source: String,
    pub guardrail_violations: Vec<String>,
}

impl Default for TacticalAdvice {
    fn default() -> Self {
        Self {
            overlay_lines: vec![
                "Alt+1 双擎推演(OPGG罗盘+物理模拟)".into(),
                "Alt+2 切对手视角0-Token巡视记牌".into(),
                "Alt+3 追三星五费/七费 P80 精算".into(),
            ],
            three_star_badge: "⚪ 待评估追三目标".into(),
            matchup_badge: "⚖️ 双擎(OP.GG+物理)已就绪".into(),
            detail_report: "后台已启动全自动版本数值 Diff 与 OP.GG 百万场环境同步；局内按 Alt+1 即可获取实时推演并自动从跨回合掉血偏差中学习进化。".into(),
            engine_source: "OP.GG大数据先验 + 第一性原理物理引擎".into(),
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
    pub meta_report: DualBrainMetaReport,
}

pub struct HarnessEngine;

impl HarnessEngine {
    pub fn evaluate_instant_local(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
    ) -> (
        Option<ThreeStarReport>,
        CombatMatchupReport,
        Vec<SpecialQuestInsight>,
        DualBrainMetaReport,
    ) {
        let three_star = EconomyEngine::evaluate_three_star(kb, board, ledger);
        let matchup = CombatSimulator::simulate_matchup(kb, board);
        let quests = QuestSolver::solve_active_quests(kb, board, &matchup);
        let meta_report = MetaAdvisor::evaluate(kb, board, ledger, learned_offsets);
        (three_star, matchup, quests, meta_report)
    }

    pub fn run_full_analysis(
        base_dir: &Path,
        kb: &KnowledgeBase,
        llm_cfg: &LlmConfig,
        board: &BoardState,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
        image_b64: Option<&str>,
    ) -> FullAnalysisBundle {
        let (three_star, matchup, quests, meta_report) =
            Self::evaluate_instant_local(kb, board, ledger, learned_offsets);
        let pre_guardrails = Self::build_pre_guardrails(board, three_star.as_ref(), &quests, &meta_report);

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
                &pre_guardrails,
            );
            let img = if llm_cfg.vision_enabled { image_b64 } else { None };
            match LlmClient::chat_json(llm_cfg, &sys_p, &usr_p, img) {
                Ok(v) => {
                    used_llm = true;
                    v
                }
                Err(err) => Self::build_deterministic_output(
                    board,
                    three_star.as_ref(),
                    &matchup,
                    &quests,
                    &meta_report,
                    Some(&err),
                ),
            }
        } else {
            Self::build_deterministic_output(board, three_star.as_ref(), &matchup, &quests, &meta_report, None)
        };

        let source = if used_llm {
            format!("双擎(OP.GG+物理) + LLM ({})", llm_cfg.model)
        } else {
            "双擎(OP.GG先验 + 第一性原理物理引擎)".to_string()
        };

        let advice = Self::verify_and_sanitize(&raw_val, board, three_star.as_ref(), &matchup, source);

        FullAnalysisBundle {
            advice,
            three_star,
            matchup,
            quests,
            meta_report,
        }
    }

    pub fn build_pre_guardrails(
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        quests: &[SpecialQuestInsight],
        meta_report: &DualBrainMetaReport,
    ) -> Vec<String> {
        let mut rules = Vec::new();
        match meta_report.phase {
            StrategyPhase::MacroOpggCompass => {
                rules.push(
                    "【阶段分权规则】当前处于前中期定阵期(<=4-3)：宏观定方向必须优先参考【OP.GG 百万场统计契合路线】的过渡体系与主C核心装，避免推荐低胜率陷阱阵容；当前回合站位与穿透参考物理账单。"
                        .into(),
                );
            }
            StrategyPhase::MicroFirstPrinciples => {
                rules.push(
                    "【阶段分权规则】当前处于中后期决胜/特殊任务/追三期：严禁死套固定8人口毕业棋谱！一切换位、拆装与搜牌决策必须以【第一性原理物理对抗(EHP/TTC/防切入)】、【特殊棱彩任务求解】与【P80追三数学报告】为最高准则。"
                        .into(),
                );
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
        meta_report: &DualBrainMetaReport,
        guardrails: &[String],
    ) -> (String, String) {
        let harness_dir = base_dir.join("harness");
        let sys_tpl = fs::read_to_string(harness_dir.join("prompts").join("system.md")).unwrap_or_default();
        let meta_md = fs::read_to_string(harness_dir.join("meta_principles.md")).unwrap_or_default();
        let system_prompt = format!("{sys_tpl}\n\n{meta_md}");

        let mut involved_champs: Vec<String> = board.shop_cards.clone();
        for u in board.ally_units.iter().chain(board.enemy_units.iter()) {
            involved_champs.push(u.name.clone());
        }
        if let Some(r) = report {
            involved_champs.push(r.target_name.clone());
        }
        let trait_names: Vec<String> = board.active_traits.keys().cloned().collect();
        let kb_facts = kb.build_fact_context(&involved_champs, &trait_names);
        let skills_md = Self::load_matching_skills(&harness_dir, &trait_names);

        let user_prompt = format!(
            "【硬护栏约束】\n{}\n\n【双擎阶段与 OP.GG 百万场大数据契合路线】\n{}\n\n【第一性原理战斗物理与 4x7 站位推演账单】\n{}\n\n【特殊羁绊与棱彩任务逆向求解】\n{}\n\n【经济与追三星五费/七费精算报告】\n{}\n\n【当前盘面与对手记牌快照】\n盘面: {}\n对手高费账本: {}\n\n{}\n\n【后台自动进化挂载的策略与对局自主学习经验】\n{}",
            guardrails.join("\n"),
            serde_json::to_string_pretty(meta_report).unwrap_or_default(),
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
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        meta_report: &DualBrainMetaReport,
        llm_err: Option<&str>,
    ) -> Value {
        let mut lines = Vec::new();

        // 按阶段分权生成悬浮窗首条核心指令
        if meta_report.phase == StrategyPhase::MacroOpggCompass
            && let Some(top) = meta_report.top_recommendations.first()
        {
            lines.push(
                format!(
                    "定阵:[{}]{}(均排{:.2})",
                    top.deck.op_tier, top.deck.name_cn, top.deck.avg_placement
                )
                .chars()
                .take(26)
                .collect(),
            );
        } else if let Some(q) = quests.first() {
            lines.push(
                q.solver_recommendations
                    .first()
                    .cloned()
                    .unwrap_or_else(|| q.readiness_badge.clone())
                    .chars()
                    .take(26)
                    .collect::<String>(),
            );
        } else if let Some(pos) = matchup.positioning_adjustments.first() {
            lines.push(pos.chars().take(26).collect());
        } else {
            lines.push(format!("阶段{} Lv.{} 预估胜率{:.0}%", board.stage, board.level, matchup.win_probability_pct));
        }

        // 第 2 行：站位微调或过渡留牌
        if meta_report.phase == StrategyPhase::MacroOpggCompass
            && let Some(top) = meta_report.top_recommendations.first()
        {
            let trans = if board.level <= 6 {
                &top.deck.early_units
            } else {
                &top.deck.middle_units
            };
            if !trans.is_empty() {
                lines.push(
                    format!("过渡留牌:{}", trans.iter().take(4).cloned().collect::<Vec<_>>().join("/"))
                        .chars()
                        .take(26)
                        .collect(),
                );
            }
        }
        if lines.len() < 2
            && let Some(pos) = matchup.positioning_adjustments.first()
        {
            lines.push(pos.chars().take(26).collect());
        }

        // 第 3 行：追三星五费/七费或巡视提醒
        if let Some(rep) = report
            && let Some(act) = rep.tactical_actions.first()
        {
            lines.push(act.chars().take(26).collect());
        } else {
            lines.push("按Alt+2扫对手更新对抗与高费记牌".into());
        }

        let mut detail = String::new();
        if let Some(e) = llm_err {
            detail.push_str(&format!("⚠️ AI 接口调用失败 ({e})，已由本地双擎直出推演：\n\n"));
        }

        detail.push_str(&format!(
            "【零、双擎协同相位：{}】\n• {}\n",
            meta_report.phase.label(),
            meta_report.compass_headline
        ));
        for (idx, rec) in meta_report.top_recommendations.iter().take(2).enumerate() {
            detail.push_str(&format!(
                "  {}. [{}] {} (契合分 {:.1} | 均排 {:.2} / 大成 {:.2} | 吃鸡 {:.1}%): 核心 {}\n",
                idx + 1,
                rec.deck.op_tier,
                rec.deck.name_cn,
                rec.fit_score,
                rec.deck.avg_placement,
                rec.deck.full_cap_avg_placement,
                rec.deck.win_rate_pct,
                rec.core_build_summary
            ));
        }

        detail.push_str(&format!("\n【一、战局胜负第一性原理推演】\n{}\n", matchup.verdict));
        for r in &matchup.physics_reasons {
            detail.push_str(&format!("  • {r}\n"));
        }
        for p in &matchup.positioning_adjustments {
            detail.push_str(&format!("  • {p}\n"));
        }

        if !quests.is_empty() {
            detail.push_str("\n【二、特殊羁绊与棱彩任务逆向求解】\n");
            for q in quests {
                detail.push_str(&format!("◆ {} -> {}\n", q.quest_title, q.readiness_badge));
                if let Some(rk) = &q.blocker_or_risk {
                    detail.push_str(&format!("  ⚠️ 风险/门槛: {rk}\n"));
                }
                for rec in &q.solver_recommendations {
                    detail.push_str(&format!("  • {rec}\n"));
                }
            }
        }

        if let Some(rep) = report {
            detail.push_str(&format!(
                "\n【三、追三星 [{}] ({}费) 确定性数学精算】\n状态: {} | 池余 {}/{} | 购卡本金 {}G | 中位P50 {}G | 稳妥P80 {}G (现可用 {}G)\n升级vs搜牌: {}\n",
                rep.target_name,
                rep.cost,
                rep.status.label(),
                rep.pool_remaining_target,
                rep.pool_size,
                rep.unit_purchase_gold,
                rep.p50_total_gold,
                rep.p80_total_gold,
                rep.total_available_gold,
                rep.level_vs_roll_advice
            ));
            for act in &rep.tactical_actions {
                detail.push_str(&format!("  • {act}\n"));
            }
        }

        serde_json::json!({
            "overlay_lines": lines,
            "three_star_badge": "",
            "detail_markdown": detail
        })
    }

    pub fn verify_and_sanitize(
        raw: &Value,
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        engine_source: String,
    ) -> TacticalAdvice {
        let mut violations = Vec::new();
        let mut lines: Vec<String> = raw
            .get("overlay_lines")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .map(|s| s.trim().chars().take(28).collect::<String>())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        while lines.len() < 3 {
            lines.push(format!("阶段{} 胜率推演 {:.0}%", board.stage, matchup.win_probability_pct));
        }
        lines.truncate(3);

        let mut badge = raw
            .get("three_star_badge")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let detail = raw
            .get("detail_markdown")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if let Some(rep) = report {
            let combined = format!("{} {} {}", lines.join(" "), badge, detail).replace(' ', "");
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
                    format!("🔴 {}已死卡禁搜", rep.target_name)
                } else {
                    format!("🔴 {}未解锁(0%)", rep.target_name)
                };
                if !violations.is_empty()
                    && let Some(first_safe) = rep.tactical_actions.first()
                {
                    lines[0] = first_safe.chars().take(28).collect();
                }
            } else if badge.is_empty() {
                badge = format!(
                    "{} {}(余{}/稳{}G)",
                    rep.status.icon(),
                    rep.target_name,
                    rep.pool_remaining_target,
                    rep.p80_total_gold
                );
            }
        }
        if badge.is_empty() {
            badge = format!("Lv.{} | {}G 运营中", board.level, board.gold);
        }

        let matchup_badge = format!(
            "推演胜率 {:.0}% | 我方扛{:.1}s vs 敌扛{:.1}s",
            matchup.win_probability_pct, matchup.ally_frontline_ttc_sec, matchup.enemy_frontline_ttc_sec
        );

        TacticalAdvice {
            overlay_lines: lines,
            three_star_badge: badge,
            matchup_badge,
            detail_report: if detail.is_empty() { matchup.verdict.clone() } else { detail },
            engine_source,
            guardrail_violations: violations,
        }
    }
}
