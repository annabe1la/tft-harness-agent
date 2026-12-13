use crate::auto_sync::AutoSyncEngine;
use crate::combat_sim::CombatSimulator;
use crate::config::{build_direct_client, build_proxied_client, normalize_proxy_url};
use crate::economy::{ChaseStatus, ContestedAction, EconomyEngine};
use crate::harness::HarnessEngine;
use crate::kb::{KnowledgeBase, TraitData};
use crate::matchmaking::MatchmakingTracker;
use crate::meta_advisor::{MetaAdvisor, PrimaryGoalKind};
use crate::quest_solver::QuestSolver;
use crate::self_learner::SelfLearner;
use crate::sentinel::{PivotTriggerKind, TacticalSentinel};
use crate::state::{BoardCellZone, BoardState, ScoutLedger, UnitInstance};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

fn project_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_proxy_isolation_and_multi_season_vault_with_trait_diff() {
    // 0. 铁证校验生产默认初始态 100% 零 Mock 假数据残留
    let clean_board = BoardState::default();
    let clean_tracker = MatchmakingTracker::default();
    let clean_ledger = ScoutLedger::default();
    assert!(clean_board.ally_units.is_empty() && clean_board.enemy_units.is_empty());
    assert!(clean_board.shop_cards.is_empty() && clean_board.self_high_cost_counts.is_empty());
    assert!(clean_board.target_three_star.is_empty() && clean_board.active_special_quest.is_empty());
    assert!(clean_tracker.opponents.is_empty() && clean_tracker.recent_fought_names.is_empty());
    assert!(clean_ledger.enemy_counts.is_empty());

    assert_eq!(normalize_proxy_url(""), None);
    assert_eq!(
        normalize_proxy_url("127.0.0.1:7890"),
        Some("http://127.0.0.1:7890".to_string())
    );
    assert!(build_proxied_client("http://127.0.0.1:7890", 10).is_ok());
    assert!(build_proxied_client("socks5://127.0.0.1:10808", 10).is_ok());
    assert!(build_direct_client(15).is_ok());

    // 1. 验证多赛季/大版本独立档案仓枚举与热切换（正式 S19 vs 返场 1-5费标准赛季）
    let seasons = KnowledgeBase::list_seasons(&project_dir());
    assert!(seasons.len() >= 2, "本地多赛季档案仓应至少包含 S19 与标准返场赛季");

    let kb_s19 = KnowledgeBase::load_season(&project_dir(), "2026.S19");
    assert_eq!(kb_s19.get_champions_by_cost(7).len(), 4);

    let kb_revival = KnowledgeBase::load_season(&project_dir(), "Revival.Standard");
    assert_eq!(
        kb_revival.get_champions_by_cost(7).len(),
        0,
        "标准1-5费返场赛季档案应独立隔离7费特殊卡规则"
    );

    // 2. 验证季中羁绊增删改自动 Diff
    let old_traits = vec![
        TraitData {
            id: "1".into(),
            name: "五杀乐队".into(),
            kind: "race".into(),
            desc: "(3)15%免伤 (7)35%增伤".into(),
        },
        TraitData {
            id: "2".into(),
            name: "旧版废弃羁绊".into(),
            kind: "job".into(),
            desc: "旧效果".into(),
        },
    ];
    let new_traits = vec![
        TraitData {
            id: "1".into(),
            name: "五杀乐队".into(),
            kind: "race".into(),
            desc: "(3)18%免伤 (7)45%增伤".into(),
        },
        TraitData {
            id: "3".into(),
            name: "季中全新羁绊".into(),
            kind: "race".into(),
            desc: "召唤乐团巨龙".into(),
        },
    ];
    let t_diffs = AutoSyncEngine::diff_traits(&old_traits, &new_traits);
    assert_eq!(t_diffs.len(), 3);
    assert!(t_diffs.iter().any(|d| d.contains("羁绊机制/数值调整【五杀乐队】")));
    assert!(t_diffs.iter().any(|d| d.contains("新增羁绊【季中全新羁绊】")));
    assert!(t_diffs.iter().any(|d| d.contains("移除旧羁绊【旧版废弃羁绊】")));
}

#[test]
fn test_passive_pvp_opponent_behavior_learning_and_elimination_pool_return() {
    let kb = KnowledgeBase::load(&project_dir());
    let mut tracker = MatchmakingTracker::default();
    tracker.reset_for_new_match();

    let eight_alive = vec![
        ("玩家1".into(), 88),
        ("玩家2".into(), 76),
        ("玩家3".into(), 65),
        ("玩家4".into(), 54),
        ("玩家5".into(), 90),
        ("玩家6".into(), 42),
        ("玩家7".into(), 30),
    ];
    tracker.update_from_vision(&eight_alive, None);

    // 模拟零主动巡视下，通过两次 PVP 战斗自动记录【玩家5】：主 C 连续死蹲右底角 + 偷囤 6 张李青冲三星！
    let enemy_units = vec![
        UnitInstance::new("李青", 2, BoardCellZone::FrontLeft),
        UnitInstance::new("厄斐琉斯", 2, BoardCellZone::BackRight),
    ];
    let counts = BTreeMap::from([("李青".into(), 6), ("厄斐琉斯".into(), 3)]);
    tracker.upsert_opponent_observation(&kb, Some("玩家5"), "4-5", &enemy_units, &counts, true);
    tracker.upsert_opponent_observation(&kb, Some("玩家5"), "5-2", &enemy_units, &counts, true);

    // 再和玩家1、2、3、4 交手，使最近 4 轮排除 1,2,3,4 -> 玩家5 重新进入下轮 3 人候选池
    for recent in ["玩家1", "玩家2", "玩家3", "玩家4"] {
        tracker.record_fought_opponent(recent);
    }

    let pred = tracker.predict_next_opponents();
    assert_eq!(pred.alive_total, 8);
    assert_eq!(pred.candidates.len(), 3);
    let p5 = pred.candidates.iter().find(|c| c.name == "玩家5").unwrap();
    assert!(
        p5.behavior_tags.iter().any(|t| t.contains("习惯死蹲右底角")),
        "连续观测同侧应自动学习固定站位习惯"
    );
    assert!(
        !pred.denial_hold_alerts.is_empty(),
        "对手囤6张5费卡应自动触发商店留牌卡死他的高危预警"
    );
    assert_eq!(tracker.aggregated_alive_enemy_counts().get("李青"), Some(&6));

    // 当【玩家5】阵亡淘汰 (HP=0) 时：不仅重置匹配池，其持有的 6 张李青也自动从存活同行池中释放回流！
    let after_p5_dead = vec![
        ("玩家1".into(), 88),
        ("玩家2".into(), 76),
        ("玩家3".into(), 65),
        ("玩家4".into(), 54),
        ("玩家5".into(), 0),
        ("玩家6".into(), 42),
        ("玩家7".into(), 30),
    ];
    tracker.update_from_vision(&after_p5_dead, None);
    assert_eq!(
        tracker.aggregated_alive_enemy_counts().get("李青"),
        None,
        "淘汰对手的卡牌应自动回流释放"
    );
}

#[test]
fn test_sentinel_triggers_dry_roll_bailout_pivot_and_multi_turn_playbook() {
    let kb = KnowledgeBase::load(&project_dir());
    let offsets = BTreeMap::new();
    let mut tracker = MatchmakingTracker::default();
    tracker.reset_for_new_match();
    let next_opp = tracker.predict_next_opponents();
    let ledger = ScoutLedger::default();

    // 1. 验证后台静默观察哨：Lv.8 从 56G 大搜花掉 36G 仅余 20G，但主 C 厄斐琉斯仍卡在 1 星 -> 触发 DryRollBailout！
    let mut board = BoardState::default();
    board.stage = "4-2".into();
    board.level = 8;
    board.gold = 56;
    board.hp = 62;
    board.active_special_quest.clear();
    board.target_three_star.clear();
    board.self_high_cost_counts.clear();

    let mut carry = UnitInstance::new("厄斐琉斯", 1, BoardCellZone::BackRight);
    carry.is_designated_carry = true;
    carry.items = vec!["鬼索的狂暴之刃".into(), "最后的轻语".into()];
    board.ally_units = vec![carry];

    let mut sentinel = TacticalSentinel::default();
    sentinel.mark_plan_refreshed(&board);

    // 进入 4-3，花了 36G 搜牌没出二星厄斐琉斯，余 20G
    board.stage = "4-3".into();
    board.gold = 20;
    let alert = sentinel
        .evaluate_triggers(&kb, &board, &tracker, &[])
        .expect("花费重金未出二星主C应自动触发非酋搜牌止损警报");
    assert_eq!(alert.kind, PivotTriggerKind::DryRollBailout);

    // 2. 验证霉运止损变阵引擎：自动识别物理攻速装，推荐零同行且装备兼容的平替主 C，并生成 3 步跨回合止损剧本！
    let spent = sentinel.is_dry_roll_state(&board);
    assert_eq!(spent, Some(36));
    let matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let rep = MetaAdvisor::evaluate_dynamic(
        &kb,
        &board,
        &ledger,
        &offsets,
        None,
        &matchup,
        &[],
        &next_opp,
        spent,
        Some("运气不好D不到Key牌怎么止损变阵？"),
    );

    assert!(rep.bailout_plan.is_urgent);
    assert!(!rep.bailout_plan.salvage_carries.is_empty(), "应给出装备兼容的无同行平替主C");
    assert!(!rep.bailout_plan.salvage_carries.contains(&"厄斐琉斯".to_string()));
    assert_eq!(rep.primary_goal.kind, PrimaryGoalKind::BailoutPivot);
    assert_eq!(rep.timeline_playbook.len(), 3, "应一次性输出未来多回合分步剧本");

    // 3. 验证低费峰值提前启动与同行抢卡池依然完好
    let one_cost = kb.get_champions_by_cost(1)[0].name.clone();
    let mut low_board = board.clone();
    low_board.stage = "3-1".into();
    low_board.level = 4;
    low_board.gold = 44;
    let mut c1 = UnitInstance::new(&one_cost, 2, BoardCellZone::FrontLeft);
    c1.is_designated_carry = true;
    low_board.ally_units = vec![c1];
    low_board.bench_units = vec![one_cost.clone(), one_cost.clone()];
    let rep_low = MetaAdvisor::evaluate_dynamic(
        &kb,
        &low_board,
        &ledger,
        &offsets,
        None,
        &matchup,
        &[],
        &next_opp,
        None,
        None,
    );
    assert_eq!(
        rep_low.pool_alert.as_ref().unwrap().action,
        ContestedAction::LowCostPeakWindow
    );
}

#[test]
fn test_self_learning_pentakill_funnel_and_dead_card_hallucination_guardrail() {
    let kb = KnowledgeBase::load(&project_dir());

    let tmp_dir = std::env::temp_dir().join("tft_harness_v06_self_learn_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    let _ = fs::create_dir_all(tmp_dir.join("data").join("static"));
    let _ = fs::create_dir_all(tmp_dir.join("harness").join("skills"));
    let mut learner = SelfLearner::load(&tmp_dir);
    learner.record_opponent_behavior_lesson("测试对手4-1激进抢池行为经验".into());
    assert!(learner.finalize_match_and_evolve(&tmp_dir).is_some());
    let _ = fs::remove_dir_all(&tmp_dir);

    let mut board = BoardState::default();
    board.level = 10;
    board.gold = 60;
    board.active_traits.insert("五杀乐队".into(), 7);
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

    let mut ledger = ScoutLedger::default();
    board.target_three_star = "娑娜".into();
    board.unlocked_7_costs = vec!["娑娜".into()];
    board.self_high_cost_counts.insert("娑娜".into(), 6);
    board.duplicators = 0;
    ledger.set_count("娑娜", 1);

    let tracker = MatchmakingTracker::default();
    let (_, _, _, _, meta_rep) = HarnessEngine::evaluate_instant_local(
        &kb,
        &board,
        &ledger,
        &tracker,
        &BTreeMap::new(),
        None,
        None,
    );
    let rep_dead = EconomyEngine::evaluate_three_star(&kb, &board, &ledger).unwrap();
    assert_eq!(rep_dead.status, ChaseStatus::Red);

    let fake_llm = serde_json::json!({
        "primary_goal_badge": "梭哈娑娜",
        "primary_goal_detail": "立刻卖阵硬搜娑娜冲三星",
        "timeline_steps": [{ "stage_window": "当前", "action_plan": "全力搜娑娜" }],
        "if_then_branches": ["继续搜"],
        "three_star_badge": "冲娑娜"
    });
    let sanitized = HarnessEngine::verify_and_sanitize(
        &fake_llm,
        &board,
        Some(&rep_dead),
        &matchup,
        &meta_rep,
        "test".into(),
    );
    assert!(!sanitized.guardrail_violations.is_empty());
    assert!(sanitized.primary_goal_badge.contains("死卡阻断"));
}
