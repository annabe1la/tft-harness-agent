use crate::combat_sim::{CombatMatchupReport, CombatSimulator};
use crate::economy::{ChaseStatus, ContestedAction, EconomyEngine, ThreeStarReport};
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
        FullAnalysisBundle {
            advice,
            three_star,
            matchup,
            quests,
            meta_report,
            next_opponent,
        }
    }

    /// 生成供 SSE 流式实时助手使用的超低延迟提示词（首字 ~0.8s，3秒播完，不再因严格 JSON 解析失败而吞掉回复！）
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
            &bundle.quests,
            &bundle.meta_report,
            &bundle.next_opponent,
        );

        let sys_prompt = format!(
            "你是顶尖《云顶之弈》国服实时语音级战略参谋（当前版本：{} · {}）。\n\
             玩家备战时间仅 25 秒，请直接输出干脆利落的纯中文战术指令（严禁输出 JSON 代码块或多余寒暄，总字数控制在 130 字以内）：\n\
             - 若玩家提出了具体问题：第 1 行必须一针见血直接给出明确答案（买谁/D不D/升不升/转哪套）；第 2~3 行给出未来 2~3 回合的关键操作与止损点。\n\
             - 若是新回合/事件自动触发：分 3 行精炼输出：\n\
               ▶ 本轮动作：（商店买哪张 / 是否按F买经验或D牌 / 合什么装备）\n\
               ▶ 后续节奏：（未来2回合存钱拉级或启动节点）\n\
               ▶ 对位与风险：（针对下轮候选对手站位或卡牌提醒）\n\
             必须严格遵守以下数学硬护栏结论：\n{meta_md}",
            kb.season_id, kb.season_rules.season_name
        );

        let holds: Vec<String> = bundle
            .meta_report
            .priority_hold_units
            .iter()
            .map(|u| format!("{}({})", u.name, u.role_tag))
            .collect();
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

        let q_header = match user_question.map(str::trim).filter(|s| !s.is_empty()) {
            Some(q) => format!("【玩家主动提问（请第一句话直接正面回答！）】：{q}\n"),
            None => format!("【后台自动实时触发原因】：{trigger_reason}\n"),
        };

        let mut involved_champs: Vec<String> = board.shop_cards.clone();
        for u in &board.ally_units {
            involved_champs.push(u.name.clone());
        }
        for hu in bundle.meta_report.priority_hold_units.iter().take(5) {
            involved_champs.push(hu.name.clone());
        }
        let trait_names: Vec<String> = board.active_traits.keys().cloned().collect();
        let kb_facts = kb.build_fact_context(&involved_champs, &trait_names);
        let skills_md = Self::load_matching_skills(&harness_dir, &kb.season_id, &trait_names);

        let usr_prompt = format!(
            "{q_header}\
             【实时盘面】阶段 {} | Lv.{} (距升差{}XP) | 金币 {}G | 生命 {}HP\n\
             【当前商店】{:?} (命中必拿目标: {:?})\n\
             【我方阵容】{:?} | 备战席: {:?} | 已选强化: {:?}\n\
             【物理引擎结论】首要方向: {} — {} | 推演胜率 {:.0}% | 推荐留牌: [{}]\n\
             【下轮候选对手】{} | {}\n\
             【硬护栏约束】\n{}\n\
             {kb_facts}\n\
             {skills_md}",
            board.stage,
            board.level,
            board.xp_to_next_level_gold,
            board.gold,
            board.hp,
            board.shop_cards,
            shop_hits,
            board.ally_units.iter().map(|u| format!("{}({}★)", u.name, u.star)).collect::<Vec<_>>(),
            board.bench_units,
            board.active_augments,
            bundle.meta_report.primary_goal.badge,
            bundle.meta_report.primary_goal.action_text,
            bundle.matchup.win_probability_pct,
            holds.join(", "),
            bundle.next_opponent.hud_headline,
            bundle.next_opponent.behavior_counter_headline,
            guardrails.join("\n")
        );

        (sys_prompt, usr_prompt)
    }

    /// 当用户尚未填写 API Key 时，为实时参谋回复舱生成清晰的本地确定性 3 行即时解答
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
        if let Some(q) = user_question.map(str::trim).filter(|s| !s.is_empty()) {
            format!(
                "▶ 针对「{q}」：{shop_line}{}\n▶ 节奏节点：{step1}\n▶ 应变底线：{}",
                bundle.meta_report.primary_goal.action_text,
                bundle
                    .meta_report
                    .if_then_branches
                    .first()
                    .cloned()
                    .unwrap_or_default()
            )
        } else {
            format!(
                "▶ 本轮动作：{shop_line}{}\n▶ 后续节奏：{step1}\n▶ 对手预警：{}",
                bundle.meta_report.primary_goal.action_text,
                bundle.next_opponent.hud_headline
            )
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
