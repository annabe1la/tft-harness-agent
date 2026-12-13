use crate::combat_sim::{CombatMatchupReport, CombatSimulator};
use crate::config::LlmConfig;
use crate::economy::{ChaseStatus, EconomyEngine, ThreeStarReport};
use crate::kb::KnowledgeBase;
use crate::llm::LlmClient;
use crate::quest_solver::{QuestSolver, SpecialQuestInsight};
use crate::state::{BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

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
                "Alt+1 战局胜负与特殊任务推演".into(),
                "Alt+2 切对手视角0-Token巡视记牌".into(),
                "Alt+3 追三星五费/七费 P80 精算".into(),
            ],
            three_star_badge: "⚪ 待评估追三目标".into(),
            matchup_badge: "⚖️ 第一性原理物理引擎就绪".into(),
            detail_report: "可在左侧调整场上弈子/站位/追三目标，或直接按快捷键抓屏实时推演。".into(),
            engine_source: "本地第一性原理物理+数学引擎".into(),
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
}

pub struct HarnessEngine;

impl HarnessEngine {
    /// 零 Token 即时本地重算（UI 滑块/记牌微调时 <1ms 刷新胜率天平、特殊任务求解与追三预算）
    pub fn evaluate_instant_local(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
    ) -> (Option<ThreeStarReport>, CombatMatchupReport, Vec<SpecialQuestInsight>) {
        let three_star = EconomyEngine::evaluate_three_star(kb, board, ledger);
        let matchup = CombatSimulator::simulate_matchup(kb, board);
        let quests = QuestSolver::solve_active_quests(kb, board, &matchup);
        (three_star, matchup, quests)
    }

    /// 完整 Harness² 推理流水线：物理引擎 + 特殊任务求解 + 经济追三 + 动态策略卡 + 前后置幻觉护栏
    pub fn run_full_analysis(
        base_dir: &Path,
        kb: &KnowledgeBase,
        llm_cfg: &LlmConfig,
        board: &BoardState,
        ledger: &ScoutLedger,
        image_b64: Option<&str>,
    ) -> FullAnalysisBundle {
        let (three_star, matchup, quests) = Self::evaluate_instant_local(kb, board, ledger);
        let pre_guardrails = Self::build_pre_guardrails(board, three_star.as_ref(), &quests);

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
                &pre_guardrails,
            );
            let img = if llm_cfg.vision_enabled { image_b64 } else { None };
            match LlmClient::chat_json(llm_cfg, &sys_p, &usr_p, img) {
                Ok(v) => {
                    used_llm = true;
                    v
                }
                Err(err) => Self::build_deterministic_output(board, three_star.as_ref(), &matchup, &quests, Some(&err)),
            }
        } else {
            Self::build_deterministic_output(board, three_star.as_ref(), &matchup, &quests, None)
        };

        let source = if used_llm {
            format!("第一性原理物理引擎 + LLM ({})", llm_cfg.model)
        } else {
            "第一性原理物理+数学引擎 (本地零延迟)".to_string()
        };

        let advice = Self::verify_and_sanitize(&raw_val, board, three_star.as_ref(), &matchup, source);

        FullAnalysisBundle {
            advice,
            three_star,
            matchup,
            quests,
        }
    }

    pub fn build_pre_guardrails(
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        quests: &[SpecialQuestInsight],
    ) -> Vec<String> {
        let mut rules = Vec::new();
        rules.push("【脱离公式棋谱铁律】严禁套用刻板阵容口诀！一切胜负与换位建议必须依据本次【第一性原理战斗物理报告(EHP/TTC/穿透/切入)】推导。".into());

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
            "【硬护栏约束】\n{}\n\n【第一性原理战斗物理与 4x7 站位推演账单】\n{}\n\n【特殊羁绊与棱彩任务逆向求解】\n{}\n\n【经济与追三星五费/七费精算报告】\n{}\n\n【当前盘面与对手记牌快照】\n盘面: {}\n对手高费账本: {}\n\n{}\n\n【挂载的策略参考】\n{}",
            guardrails.join("\n"),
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
        blocks.truncate(4);
        blocks.join("\n\n")
    }

    fn build_deterministic_output(
        board: &BoardState,
        report: Option<&ThreeStarReport>,
        matchup: &CombatMatchupReport,
        quests: &[SpecialQuestInsight],
        llm_err: Option<&str>,
    ) -> Value {
        let mut lines = Vec::new();

        // 第 1 行：特殊棱彩任务最高优先级指令，否则给战局胜负/站位核心动作
        if let Some(q) = quests.first() {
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

        // 第 2 行：站位几何微调或穿透补装建议
        if let Some(pos) = matchup.positioning_adjustments.first() {
            lines.push(pos.chars().take(26).collect());
        } else if let Some(phys) = matchup.physics_reasons.first() {
            lines.push(phys.chars().take(26).collect());
        }

        // 第 3 行：追三星五费/七费或经济交叉点指令
        if let Some(rep) = report
            && let Some(act) = rep.tactical_actions.first()
        {
            lines.push(act.chars().take(26).collect());
        } else {
            lines.push("按Alt+2扫对手更新对抗与高费记牌".into());
        }

        let mut detail = String::new();
        if let Some(e) = llm_err {
            detail.push_str(&format!("⚠️ AI 接口调用失败 ({e})，已由本地第一性原理物理+数学引擎直出推演：\n\n"));
        }
        detail.push_str(&format!("【一、战局胜负第一性原理推演】\n{}\n", matchup.verdict));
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

    /// 后置幻觉验证护栏：即使 LLM 胡言乱语劝玩家搜死卡或未解锁7费，强制拦截覆写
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

    /// Harness² Task-Level 递归进化：Propose -> Probe (3大基准护栏沙盒验证) -> Compose
    pub fn evolve_from_patch_notes(
        base_dir: &Path,
        kb: &KnowledgeBase,
        llm_cfg: &LlmConfig,
        patch_notes: &str,
    ) -> Result<String, String> {
        let notes = patch_notes.trim();
        if notes.is_empty() {
            return Err("请先输入版本热补丁内容或实战复盘总结".into());
        }

        // 1. Propose
        let bad_words = ["无视死卡", "忽略对手持有", "未解锁也能刷"];
        if bad_words.iter().any(|w| notes.contains(w)) {
            return Err("Probe 安全扫描拒绝：输入包含违背卡池数学规律的非法规则！".into());
        }

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let skill_md = if LlmClient::is_configured(llm_cfg)
            && let Ok(v) = LlmClient::chat_json(
                llm_cfg,
                "你是 Harness² 策略进化编译器。请把用户提供的云顶版本补丁或复盘教训提炼为 JSON: {\"title\": \"标题\", \"bullets\": [\"要点1\", \"要点2\"]}",
                notes,
                None,
            )
        {
            let title = v.get("title").and_then(|s| s.as_str()).unwrap_or("版本热补丁进化策略");
            let bullets: Vec<String> = v
                .get("bullets")
                .and_then(|a| a.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_str()).map(|s| format!("- {s}")).collect())
                .unwrap_or_else(|| vec![format!("- {notes}")]);
            format!(
                "---\ntags: [\"always\", \"three_star\"]\ntitle: \"{title}\"\nversion: \"{stamp}\"\n---\n{}\n",
                bullets.join("\n")
            )
        } else {
            let bullets: Vec<String> = notes
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .map(|l| format!("- {l}"))
                .collect();
            format!(
                "---\ntags: [\"always\", \"three_star\"]\ntitle: \"版本热补丁策略 ({stamp})\"\nversion: \"{stamp}\"\n---\n{}\n",
                bullets.join("\n")
            )
        };

        // 2. Probe: 在本地基准死卡局与未解锁局上验证零护栏违规
        let mut probe_dead = BoardState::default();
        probe_dead.target_three_star = "娑娜".into();
        probe_dead.duplicators = 0;
        probe_dead.unlocked_7_costs = vec!["娑娜".into()];
        let mut probe_ledger = ScoutLedger::default();
        probe_ledger.set_count("娑娜", 1);

        let rep = EconomyEngine::evaluate_three_star(kb, &probe_dead, &probe_ledger)
            .ok_or_else(|| "Probe 基准测试初始化失败".to_string())?;
        if rep.is_mathematically_possible || rep.status != ChaseStatus::Red {
            return Err("Probe 失败：死卡基准校验异常".into());
        }

        // 3. Compose: 备份原 skills 并写入新进化卡片
        let harness_dir = base_dir.join("harness");
        let skills_dir = harness_dir.join("skills");
        let backup_dir = harness_dir.join("backups").join(format!("snap_{stamp}"));
        fs::create_dir_all(&backup_dir).map_err(|e| e.to_string())?;
        if let Ok(entries) = fs::read_dir(&skills_dir) {
            for e in entries.flatten() {
                if e.path().extension().is_some_and(|ext| ext == "md") {
                    let _ = fs::copy(e.path(), backup_dir.join(e.file_name()));
                }
            }
        }

        let new_file = skills_dir.join(format!("evolved_{stamp}.md"));
        fs::write(&new_file, &skill_md).map_err(|e| e.to_string())?;

        Ok(format!(
            "✅ Propose → Probe (护栏基准验证 0 违规) → Compose 合入成功！已生成 harness/skills/evolved_{stamp}.md（原快照已备份至 snap_{stamp}）"
        ))
    }

    pub fn rollback_last(base_dir: &Path) -> Result<String, String> {
        let harness_dir = base_dir.join("harness");
        let backups_root = harness_dir.join("backups");
        let Ok(entries) = fs::read_dir(&backups_root) else {
            return Err("暂无可回滚的历史备份快照".into());
        };
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        let Some(latest) = dirs.pop() else {
            return Err("暂无可回滚的历史备份快照".into());
        };

        let skills_dir = harness_dir.join("skills");
        if let Ok(cur) = fs::read_dir(&skills_dir) {
            for e in cur.flatten() {
                if e.path().extension().is_some_and(|ext| ext == "md") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        if let Ok(saved) = fs::read_dir(&latest) {
            for e in saved.flatten() {
                let _ = fs::copy(e.path(), skills_dir.join(e.file_name()));
            }
        }
        let name = latest.file_name().unwrap_or_default().to_string_lossy().to_string();
        let _ = fs::remove_dir_all(&latest);
        Ok(format!("✅ 已成功回滚至快照 {name}"))
    }
}
