use crate::combat_sim::CombatSimulator;
use crate::config::LlmConfig;
use crate::economy::{ChaseStatus, EconomyEngine};
use crate::harness::HarnessEngine;
use crate::kb::KnowledgeBase;
use crate::quest_solver::QuestSolver;
use crate::state::{BoardCellZone, BoardState, ScoutLedger, UnitInstance};
use std::path::PathBuf;

fn project_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_prestored_kb_3d_stats_and_icon_hashes() {
    let kb = KnowledgeBase::load(&project_dir());
    assert_eq!(kb.get_champions_by_cost(7).len(), 4);
    assert_eq!(kb.get_champions_by_cost(5).len(), 18);
    assert!(kb.icon_sigs.len() >= 90, "本地应已预存 90+ 弈子头像 dHash 指纹");

    // 验证三维数值完整性
    let rakan = kb.get_champion("洛").expect("应存在7费洛");
    assert!(rakan.hp_by_star[1] > rakan.hp_by_star[0]);
    assert!(rakan.armor >= 50.0);

    // 验证中文 OCR 近形字模糊纠错
    assert_eq!(kb.match_champion_name("纳什男雀").as_deref(), Some("纳什男爵"));
    assert_eq!(kb.match_champion_name("史密琦").as_deref(), Some("史密奇"));
}

#[test]
fn test_first_principles_combat_physics_and_positioning() {
    let kb = KnowledgeBase::load(&project_dir());
    let mut board = BoardState::default();

    // 构造我方纯物理阵容无破甲 vs 敌方高护甲反甲蒙多 + 切后排阿卡丽
    let mut aphelios = UnitInstance::new("厄斐琉斯", 2, BoardCellZone::BackLeft);
    aphelios.items = vec!["无尽之刃".into(), "鬼索的狂暴之刃".into()];
    aphelios.is_designated_carry = true;
    board.ally_units = vec![UnitInstance::new("蔚", 2, BoardCellZone::FrontLeft), aphelios];

    let mut mundo = UnitInstance::new("蒙多医生", 2, BoardCellZone::FrontRight);
    mundo.items = vec!["棘刺背心".into(), "狂徒铠甲".into()];
    let akali = UnitInstance::new("阿卡丽", 2, BoardCellZone::FrontLeft);
    board.enemy_units = vec![mundo, akali];

    let rep_no_sunder = CombatSimulator::simulate_matchup(&kb, &board);
    assert!(rep_no_sunder.enemy_stats.has_backline_diver);
    assert!(
        rep_no_sunder
            .positioning_adjustments
            .iter()
            .any(|p| p.contains("后排切入预警"))
    );

    // 给厄斐琉斯补上【最后的轻语】物理破甲后，我方有效秒伤与推演胜率必然显著提升！
    board.ally_units[1].items.push("最后的轻语".into());
    let rep_with_sunder = CombatSimulator::simulate_matchup(&kb, &board);
    assert!(rep_with_sunder.ally_effective_dps > rep_no_sunder.ally_effective_dps);
    assert!(rep_with_sunder.win_probability_pct > rep_no_sunder.win_probability_pct);
}

#[test]
fn test_pentakill_prismatic_quest_kill_funneling_and_true_damage_loss_control() {
    let kb = KnowledgeBase::load(&project_dir());
    let mut board = BoardState::default();
    board.level = 10;
    board.active_special_quest = "五杀乐队".into();

    // 莫德凯撒为光明使者，同时场上有一个神装二星格温疯狂抢人头
    let mut morde = UnitInstance::new("莫德凯撒", 2, BoardCellZone::FrontLeft);
    morde.items = vec!["汲取剑".into(), "泰坦的坚决".into()];
    morde.is_designated_carry = true;

    let mut gwen = UnitInstance::new("格温", 2, BoardCellZone::FrontRight);
    gwen.items = vec!["珠光护手".into(), "蓝霸符".into(), "纳什之牙".into()];
    board.ally_units = vec![morde, gwen];

    let matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let insights = QuestSolver::solve_active_quests(&kb, &board, &matchup);
    assert!(!insights.is_empty());
    let pk = &insights[0];
    assert!(
        pk.solver_recommendations
            .iter()
            .any(|r| r.contains("人头漏斗化")),
        "应推演出拆副C输出装防抢五杀人头的漏斗策略"
    );

    // 测试【真实伤害】严格胜负序列：当要求本回合必败控败，而我方战力碾压对手时，必须报误赢重置风险！
    board.active_special_quest = "真实伤害".into();
    board.active_augments.clear();
    board.quest_require_loss_this_turn = true;
    board.enemy_units = vec![UnitInstance::new("提莫", 1, BoardCellZone::BackRight)];
    let easy_matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let td_insights = QuestSolver::solve_active_quests(&kb, &board, &easy_matchup);
    assert!(
        td_insights[0]
            .blocker_or_risk
            .as_deref()
            .unwrap_or("")
            .contains("误赢重置警报")
    );
}

#[test]
fn test_three_star_dead_card_7cost_unlock_and_harness_evolution() {
    let dir = project_dir();
    let kb = KnowledgeBase::load(&dir);
    let mut board = BoardState::default();
    let mut ledger = ScoutLedger::default();

    // 1. 7费未解锁史密奇 -> 0% 概率红色硬阻断 + 63G 本金
    board.target_three_star = "史密奇".into();
    board.self_high_cost_counts.clear();
    board.unlocked_7_costs.clear();
    board.duplicators = 0;
    let rep_locked = EconomyEngine::evaluate_three_star(&kb, &board, &ledger).unwrap();
    assert!(!rep_locked.is_unlocked);
    assert_eq!(rep_locked.status, ChaseStatus::Red);
    assert_eq!(rep_locked.unit_purchase_gold, 63);

    // 2. 同行拿 1 张娑娜且无大妮蔻 -> 死卡一票否决 + 后置幻觉拦截
    board.target_three_star = "娑娜".into();
    board.unlocked_7_costs = vec!["娑娜".into()];
    board.self_high_cost_counts.insert("娑娜".into(), 6);
    ledger.set_count("娑娜", 1);
    let rep_dead = EconomyEngine::evaluate_three_star(&kb, &board, &ledger).unwrap();
    assert!(!rep_dead.is_mathematically_possible);

    let fake_llm = serde_json::json!({
        "overlay_lines": ["立刻卖阵梭哈娑娜冲三星", "稳吃鸡", "冲"],
        "three_star_badge": "🟢 梭哈娑娜",
        "detail_markdown": "全力搜娑娜"
    });
    let matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let sanitized = HarnessEngine::verify_and_sanitize(&fake_llm, &board, Some(&rep_dead), &matchup, "test".into());
    assert!(!sanitized.guardrail_violations.is_empty());
    assert!(sanitized.three_star_badge.contains("🔴"));

    // 3. Harness² Propose -> Probe -> Compose 与一键回滚
    let evo = HarnessEngine::evolve_from_patch_notes(
        &dir,
        &kb,
        &LlmConfig::default(),
        "热补丁复盘：五杀乐队冲棱彩时前排优先做薄暮法袍压血线，避免副C带斩杀装抢断五杀。",
    )
    .expect("进化应通过 Probe 验证");
    assert!(evo.contains("Compose 合入成功"));

    let rb = HarnessEngine::rollback_last(&dir).expect("回滚应成功");
    assert!(rb.contains("已成功回滚"));
}
