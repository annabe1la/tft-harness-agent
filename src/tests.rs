use crate::auto_sync::AutoSyncEngine;
use crate::combat_sim::CombatSimulator;
use crate::economy::{ChaseStatus, EconomyEngine};
use crate::harness::HarnessEngine;
use crate::kb::KnowledgeBase;
use crate::meta_advisor::{MetaAdvisor, StrategyPhase};
use crate::quest_solver::QuestSolver;
use crate::self_learner::SelfLearner;
use crate::state::{BoardCellZone, BoardState, ScoutLedger, UnitInstance};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

fn project_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_prestored_kb_opgg_decks_and_auto_stat_diff() {
    let kb = KnowledgeBase::load(&project_dir());
    assert_eq!(kb.get_champions_by_cost(7).len(), 4);
    assert_eq!(kb.get_champions_by_cost(5).len(), 18);
    assert!(!kb.opgg_decks.is_empty(), "本地应已预存 OP.GG 700万场统计阵容库");
    assert!(!kb.opgg_decks[0].team_code.is_empty(), "应包含游戏内一键导入 teamCode");

    // 测试零人工干预的新旧版本英雄数值自动 Diff
    let old_champs = kb.champions.clone();
    let mut new_champs = kb.champions.clone();
    if let Some(morde) = new_champs.iter_mut().find(|c| c.name == "莫德凯撒") {
        morde.armor += 12.0;
        morde.max_mana -= 10.0;
    }
    let diffs = AutoSyncEngine::diff_champion_stats(&old_champs, &new_champs);
    assert_eq!(diffs.len(), 1);
    assert!(diffs[0].contains("莫德凯撒") && diffs[0].contains("▲护甲") && diffs[0].contains("▲最大法力"));
}

#[test]
fn test_dual_brain_macro_opgg_vs_micro_first_principles_phase_switch() {
    let kb = KnowledgeBase::load(&project_dir());
    let ledger = ScoutLedger::default();
    let offsets = BTreeMap::new();

    // 阶段 2-1 前中期：应由 OP.GG 大数据罗盘主导
    let mut early_board = BoardState::default();
    early_board.stage = "2-1".into();
    early_board.level = 4;
    early_board.active_special_quest.clear();
    early_board.target_three_star.clear();
    early_board.self_high_cost_counts.clear();
    early_board.ally_units = vec![
        UnitInstance::new("卢锡安", 2, BoardCellZone::BackLeft),
        UnitInstance::new("内瑟斯", 2, BoardCellZone::FrontLeft),
    ];

    let early_rep = MetaAdvisor::evaluate(&kb, &early_board, &ledger, &offsets);
    assert_eq!(early_rep.phase, StrategyPhase::MacroOpggCompass);
    assert!(!early_rep.top_recommendations.is_empty());

    // 阶段 5-5 中后期/追三期：应自动切换为第一性原理物理引擎全面接管
    let late_board = BoardState::default();
    let late_rep = MetaAdvisor::evaluate(&kb, &late_board, &ledger, &offsets);
    assert_eq!(late_rep.phase, StrategyPhase::MicroFirstPrinciples);
}

#[test]
fn test_zero_touch_outcome_driven_self_learning() {
    let kb = KnowledgeBase::load(&project_dir());
    let tmp_dir = std::env::temp_dir().join("tft_harness_self_learn_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    let _ = fs::create_dir_all(tmp_dir.join("data").join("static"));
    let _ = fs::create_dir_all(tmp_dir.join("harness").join("skills"));

    let mut learner = SelfLearner::load(&tmp_dir);

    // 模拟 4-2 回合：我方无穿透装，推演胜率高达 75%（乐观存钱）
    let mut b1 = BoardState::default();
    b1.stage = "4-2".into();
    b1.hp = 72;
    b1.ally_units = vec![
        UnitInstance::new("莫德凯撒", 2, BoardCellZone::FrontLeft),
        UnitInstance::new("格温", 2, BoardCellZone::FrontRight),
    ];
    b1.enemy_units = vec![UnitInstance::new("提莫", 1, BoardCellZone::BackRight)];
    let m1 = CombatSimulator::simulate_matchup(&kb, &b1);
    assert!(m1.win_probability_pct >= 65.0);
    learner.observe_turn(&tmp_dir, &b1, &m1, "deck_test_1", "古典乐 烬");

    // 模拟 4-5 回合：实际惨遭血入，血量从 72 跌至 50 (ΔHP = -22 <= -14)！
    let mut b2 = b1.clone();
    b2.stage = "4-5".into();
    b2.hp = 50;
    learner.observe_turn(&tmp_dir, &b2, &m1, "deck_test_1", "古典乐 烬");
    assert!(!learner.pending_surprises.is_empty(), "应自动捕获高胜率掉大血的预测偏差");

    // 模拟开启新一局 (回到 2-1 且 100HP)，无需任何人工点击，自动结算进化并生成 auto_self_learned.md！
    let mut b_new = b1.clone();
    b_new.stage = "2-1".into();
    b_new.hp = 100;
    let evo_msg = learner.observe_turn(&tmp_dir, &b_new, &m1, "deck_test_1", "古典乐 烬");
    assert!(evo_msg.is_some(), "跨局应自动触发无感复盘进化");
    assert_eq!(learner.store.autonomous_evolutions_count, 1);
    assert!(
        *learner.store.deck_weight_offsets.get("deck_test_1").unwrap_or(&0.0) < 0.0,
        "锁血翻车路线应被自动降权"
    );
    assert!(tmp_dir.join("harness").join("skills").join("auto_self_learned.md").exists());
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_physics_pentakill_funnel_and_three_star_guardrails() {
    let kb = KnowledgeBase::load(&project_dir());
    let mut board = BoardState::default();
    board.level = 10;
    board.active_special_quest = "五杀乐队".into();

    let mut morde = UnitInstance::new("莫德凯撒", 2, BoardCellZone::FrontLeft);
    morde.items = vec!["汲取剑".into(), "泰坦的坚决".into()];
    morde.is_designated_carry = true;
    let mut gwen = UnitInstance::new("格温", 2, BoardCellZone::FrontRight);
    gwen.items = vec!["珠光护手".into(), "蓝霸符".into(), "纳什之牙".into()];
    board.ally_units = vec![morde, gwen];

    let matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let insights = QuestSolver::solve_active_quests(&kb, &board, &matchup);
    assert!(insights[0].solver_recommendations.iter().any(|r| r.contains("人头漏斗化")));

    // 死卡与后置幻觉护栏校验
    let mut ledger = ScoutLedger::default();
    board.target_three_star = "娑娜".into();
    board.unlocked_7_costs = vec!["娑娜".into()];
    board.self_high_cost_counts.insert("娑娜".into(), 6);
    board.duplicators = 0;
    ledger.set_count("娑娜", 1);

    let rep_dead = EconomyEngine::evaluate_three_star(&kb, &board, &ledger).unwrap();
    assert_eq!(rep_dead.status, ChaseStatus::Red);
    let fake_llm = serde_json::json!({
        "overlay_lines": ["立刻卖阵梭哈娑娜", "冲", "稳"],
        "three_star_badge": "🟢 冲娑娜",
        "detail_markdown": "硬搜娑娜"
    });
    let sanitized = HarnessEngine::verify_and_sanitize(&fake_llm, &board, Some(&rep_dead), &matchup, "test".into());
    assert!(!sanitized.guardrail_violations.is_empty());
}
