use crate::auto_sync::AutoSyncEngine;
use crate::combat_sim::CombatSimulator;
use crate::config::{AppConfig, build_direct_client, build_proxied_client, normalize_proxy_url};
use crate::economy::{ChaseStatus, ContestedAction, EconomyEngine};
use crate::harness::HarnessEngine;
use crate::kb::{KnowledgeBase, OpggMetaDeck, OpggUnitBuild, TraitData};
use crate::matchmaking::MatchmakingTracker;
use crate::meta_advisor::{CompCommitmentPhase, MetaAdvisor, PrimaryGoalKind};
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

#[test]
fn test_embedded_icon_composer_bitmap_loads() {
    let bmp = crate::app::load_embedded_app_icon()
        .expect("编译期内嵌的 Icon Composer 128x128 标志应可被 CPUI Bitmap 正常解码");
    assert_eq!(bmp.size(), (128, 128));
    assert!(project_dir().join("assets/TFTHarness.icon/icon.json").exists());
    assert!(project_dir().join("assets/app_icon.ico").exists());
}

#[test]
fn test_multi_season_endpoint_routing_and_switch_isolation() {
    let base = project_dir();
    let ep_s19 = KnowledgeBase::resolve_endpoint_for_season(&base, "2026.S19");
    assert!(ep_s19.url_chess.ends_with("/chess.js"));

    let ep_s18_fortune = KnowledgeBase::resolve_endpoint_for_season(&base, "s18m18");
    assert_eq!(ep_s18_fortune.season_id, "s18m18");
    assert!(
        ep_s18_fortune.url_chess.contains("chess-1230.js"),
        "切换到恭喜发财/返场大版本应精准路由到对应版本的官方 chess 数据源"
    );

    let seasons = KnowledgeBase::list_seasons(&base);
    assert!(seasons.iter().any(|s| s.season_id == "2026.S19"));
    assert!(seasons.iter().any(|s| s.season_id == "s18m18"));
}

#[test]
fn test_unit_compare_recommended_items_and_trait_tier_scaling() {
    use crate::unit_compare::UnitCompareEngine;

    let kb = KnowledgeBase::load(&project_dir());
    assert!(!kb.champions.is_empty());

    // 1. 验证全库 100% 弈子均可生成有效的 3 件核心推荐装备且均存在于本地 items 库
    for ch in &kb.champions {
        let prof = UnitCompareEngine::recommend_items_local(&kb, &ch.name);
        assert_eq!(
            prof.core_items.len(),
            3,
            "弈子 {} 应稳定输出 3 件推荐核心神装",
            ch.name
        );
        for it in &prof.core_items {
            assert!(
                kb.get_item(it).is_some(),
                "推荐装备 {} 应存在于本地 items.json",
                it
            );
        }
    }

    // 2. 验证羁绊档位动态解析与内部标签清洗（如 法师 [0, 2, 4, 6] / 护卫 [0, 2, 4, 6]）
    let mage_spec = UnitCompareEngine::parse_trait_spec(&kb, "法师");
    assert!(mage_spec.tiers.contains(&2) && mage_spec.tiers.contains(&6));
    assert!(!mage_spec.clean_overview.contains("%i:"));

    // 3. 验证同一弈子在 0羁绊裸装 -> 高羁绊 -> 高羁绊+3件推荐神装 下的第一性原理单调增益
    let zoe_zero =
        UnitCompareEngine::evaluate_unit(&kb, "佐伊", 2, &BTreeMap::new(), &[]).unwrap();
    let mut high_traits = BTreeMap::new();
    high_traits.insert("法师".into(), 6);
    let zoe_six_mage =
        UnitCompareEngine::evaluate_unit(&kb, "佐伊", 2, &high_traits, &[]).unwrap();
    assert!(
        zoe_six_mage.cycle_dps > zoe_zero.cycle_dps * 1.25,
        "激活 6 法师后佐伊技能与综合秒伤应显著高于 0 羁绊"
    );

    let zoe_bis = UnitCompareEngine::recommend_items_local(&kb, "佐伊");
    let zoe_full = UnitCompareEngine::evaluate_unit(
        &kb,
        "佐伊",
        2,
        &high_traits,
        &zoe_bis.core_items,
    )
    .unwrap();
    assert!(
        zoe_full.cycle_dps > zoe_six_mage.cycle_dps * 1.35,
        "穿戴 3 件推荐核心神装后综合秒伤应进一步跃升"
    );

    // 4. 验证双棋子横向对抗 TTK 与对比报告生成
    let kennen = UnitCompareEngine::evaluate_unit(&kb, "凯南", 2, &BTreeMap::new(), &[]).unwrap();
    let cmp = UnitCompareEngine::compare_units(&zoe_full, &kennen);
    assert!(cmp.ttk_a_kills_b_sec < cmp.ttk_b_kills_a_sec);
    assert!(!cmp.duel_winner_headline.is_empty());
}

#[test]
fn test_zero_ocr_bench_hoard_four_cost_denial_and_pve_interest_knapsack() {
    use crate::vision::{ROI_BENCH_SLOTS, VisionPipeline};
    use image::{DynamicImage, Rgba, RgbaImage};

    let kb = KnowledgeBase::load(&project_dir());

    // 1. 验证 0-OCR 备战席银星 UI 扫描 + 同皮肤颜色直方图自相似囤牌聚类
    let (w, h) = (640u32, 360u32);
    let mut canvas = RgbaImage::from_pixel(w, h, Rgba([14, 20, 32, 255]));
    let paint_bench_slot =
        |img: &mut RgbaImage, slot_idx: usize, is_two_star_silver: bool, body_rgb: [u8; 3]| {
            let r = ROI_BENCH_SLOTS[slot_idx];
            let x1 = (r.0 * w as f32) as u32;
            let y1 = (r.1 * h as f32) as u32;
            let x2 = (r.2 * w as f32) as u32;
            let y2 = (r.3 * h as f32) as u32;
            let head_end = y1 + (y2 - y1) * 28 / 100;
            let star_col = if is_two_star_silver {
                Rgba([225, 228, 235, 255]) // 银白 ★★
            } else {
                Rgba([188, 128, 65, 255]) // 古铜 ★
            };
            for y in y1..head_end {
                for x in (x1 + 4)..(x2.saturating_sub(4)) {
                    img.put_pixel(x, y, star_col);
                }
            }
            for y in head_end..y2 {
                for x in (x1 + 3)..(x2.saturating_sub(3)) {
                    img.put_pixel(x, y, Rgba([body_rgb[0], body_rgb[1], body_rgb[2], 255]));
                }
            }
        };

    // 槽位 0: 1 只银星二星 (3张, 暗金紫皮肤) + 槽位 1: 1 只铜星一星 (1张, 同款暗金紫皮肤) + 槽位 5: 异色绿皮杂牌 (1张)
    paint_bench_slot(&mut canvas, 0, true, [165, 70, 210]);
    paint_bench_slot(&mut canvas, 1, false, [162, 74, 206]);
    paint_bench_slot(&mut canvas, 5, false, [30, 195, 65]);

    let dyn_img = DynamicImage::ImageRgba8(canvas);
    let hoard_cnt = VisionPipeline::detect_bench_hoarding_zero_ocr(&dyn_img);
    assert_eq!(
        hoard_cnt, 4,
        "0-OCR 应准确聚类出同皮肤 2★(3张)+1★(1张)=4张备战席囤牌，并排除异色杂牌"
    );

    // 2. 验证对手追三星四费 (10张池, 持有 6 张烬) 触发高危卡牌警报、精确计算需扣 2 张锁死，且商店现牌高亮拦截！
    let mut tracker = MatchmakingTracker::default();
    tracker.update_from_vision(&[("赌烬哥".into(), 68), ("路人乙".into(), 52)], None);

    let mut jhin_counts = BTreeMap::new();
    jhin_counts.insert("烬".into(), 6);
    let jhin_units = vec![UnitInstance::new("烬", 2, BoardCellZone::BackRight)];
    tracker.upsert_opponent_observation(&kb, Some("赌烬哥"), "4-6", &jhin_units, &jhin_counts, true);

    let pred = tracker.predict_next_opponents();
    assert_eq!(pred.denial_targets.len(), 1);
    assert_eq!(pred.denial_targets[0].unit_name, "烬");
    assert_eq!(pred.denial_targets[0].cost, 4);
    assert_eq!(
        pred.denial_targets[0].copies_you_must_hold, 2,
        "10张池的四费卡在无其他家拿牌时需扣 2 张方可物理卡死在 8 张"
    );

    let mut board = BoardState::default();
    board.stage = "4-6".into();
    board.level = 8;
    board.gold = 32;
    board.hp = 66;
    board.shop_cards = vec!["烬".into()];

    let mut sentinel = TacticalSentinel::default();
    let alert = sentinel
        .evaluate_triggers(&kb, &board, &tracker, &[])
        .expect("对手 6 张四费应立即触发三星四费高危卡牌警报");
    assert_eq!(alert.kind, PivotTriggerKind::OpponentThreeStarDenial);
    assert!(alert.title.contains("三星四费"));

    let ledger = ScoutLedger::default();
    let (_, _, _, _, meta_rep) = HarnessEngine::evaluate_instant_local(
        &kb,
        &board,
        &ledger,
        &tracker,
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        meta_rep.priority_hold_units.first().map(|u| u.name.as_str()),
        Some("烬"),
        "对手追三星四费的目标应被置顶插入持续必留清单"
    );
    assert!(
        meta_rep
            .if_then_branches
            .first()
            .is_some_and(|b| b.contains("商店紧急拦截") && b.contains("烬")),
        "当商店刷出对手追三星四费目标时应首行提醒买下扣住"
    );

    // 3. 验证野怪回合 (3-7) 0-Token 留牌/卖牌吃息 0-1 背包精算 & 防卖牌资敌保护！
    board.stage = "3-7".into();
    board.gold = 27; // 差 3G 上 30G 利息档
    let mut my_carry = UnitInstance::new("厄斐琉斯", 1, BoardCellZone::BackLeft);
    my_carry.is_designated_carry = true;
    board.ally_units = vec![my_carry];
    // 备战席有：1费凯南(杂牌1G) + 2费俄洛伊(杂牌2G) + 4费烬(卡对手3★拦截牌4G) + 4费厄斐琉斯(我方主C听牌对子4G)
    board.bench_units = vec![
        "凯南".into(),
        "俄洛伊".into(),
        "烬".into(),
        "厄斐琉斯".into(),
    ];

    let pve_decision = EconomyEngine::evaluate_pve_interest(
        &kb,
        &board,
        &["厄斐琉斯".into()],
        &["烬".into()],
    )
    .expect("3-7 野怪回合应输出 0-Token 理财决策");
    assert_eq!(pve_decision.next_interest_tier, 30);
    assert_eq!(pve_decision.sell_units.len(), 2);
    assert!(pve_decision.sell_units.iter().any(|s| s.starts_with("凯南")));
    assert!(pve_decision.sell_units.iter().any(|s| s.starts_with("俄洛伊")));
    assert!(
        !pve_decision.sell_units.iter().any(|s| s.starts_with("烬")),
        "绝不可为了凑利息卖掉正在卡对手三星四费的拦截牌"
    );
    assert!(
        !pve_decision
            .sell_units
            .iter()
            .any(|s| s.starts_with("厄斐琉斯")),
        "绝不可卖掉我方主C听牌对子"
    );

    // 验证卖杂牌不够整十时的“等野怪法球爆钱”防呆提示，以及进 4-1 PVP 回合后自动静默隐藏
    board.gold = 22; // 差 8G 到 30G，可卖杂牌凯南+瑟提仅值 3G
    let wait_orb = EconomyEngine::evaluate_pve_interest(
        &kb,
        &board,
        &["厄斐琉斯".into()],
        &["烬".into()],
    )
    .unwrap();
    assert!(wait_orb.sell_units.is_empty());
    assert!(wait_orb.headline.contains("等野怪爆球"));

    board.stage = "4-1".into();
    assert!(EconomyEngine::evaluate_pve_interest(&kb, &board, &[], &[]).is_none());
}

#[test]
fn test_version_driven_xp_modifiers_janna_encounter_and_dehardcoding() {
    use crate::kb::BenchXpConstraint;

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");
    let kb_revival = KnowledgeBase::load_season(&project_dir(), "Revival.Standard");

    // 1. 零硬编码海克斯自动编译校验
    let lvl_up = kb
        .xp_modifiers
        .get("升级咯！")
        .expect("应从 augments.json 自动提取《升级咯！》");
    assert_eq!(lvl_up.extra_buy_xp, 2);

    let hustle = kb
        .xp_modifiers
        .get("上进心")
        .expect("应从 augments.json 自动提取《上进心》");
    assert_eq!(hustle.buy_gold_discount, 1);

    let clear_mind = kb
        .xp_modifiers
        .get("清晰头脑")
        .expect("应从 augments.json 自动提取《清晰头脑》");
    assert_eq!(clear_mind.passive_xp_win, 3);
    assert_eq!(clear_mind.bench_constraint, BenchXpConstraint::EmptyBench);

    let cluttered = kb
        .xp_modifiers
        .get("纷乱头脑")
        .expect("应从 augments.json 自动提取《纷乱头脑》");
    assert_eq!(cluttered.passive_xp_win, 3);
    assert_eq!(cluttered.bench_constraint, BenchXpConstraint::FullBench);

    let patient = kb
        .xp_modifiers
        .get("耐心学习")
        .expect("应从 augments.json 自动提取《耐心学习》");
    assert_eq!((patient.passive_xp_win, patient.passive_xp_loss), (2, 3));

    assert!(
        !kb.xp_modifiers.contains_key("银汤匙") && !kb.xp_modifiers.contains_key("知识下载"),
        "一次性给经验的符文绝不应误判为每回合持续经验斜率"
    );

    // 2. 叠加【风女奇遇】(+2XP/回合) + 【升级咯！】(4G=6XP) 物理求解校验
    let mut board = BoardState::default();
    board.stage = "3-5".into();
    board.level = 7;
    board.gold = 34; // 尾数 4G 够按一次 F 且不破 30G 利息档
    board.xp_to_next_level_gold = 36;
    board.active_xp_encounters = vec!["janna_tailwind".into()];
    board.active_augments = vec!["升级咯".into()]; // 测试省略感叹号的容错匹配

    let dyn_xp = EconomyEngine::resolve_xp_dynamics(&kb, &board);
    assert_eq!(dyn_xp.passive_xp_per_round, 4);
    assert_eq!(dyn_xp.buy_gold_cost, 4);
    assert_eq!(dyn_xp.buy_xp_gain, 6);
    assert_eq!(dyn_xp.gold_to_buy_xp(36), 24, "36XP 在 4G=6XP 汇率下仅需 24G");
    assert_eq!(
        dyn_xp.net_gold_after_rounds(36, 3, 0),
        16,
        "等3轮风女奇遇免费涨12XP余24XP，配升级咯仅需按4次F花16G"
    );
    assert!(dyn_xp.forbid_buy_xp_now(4), "风女奇遇下差 4XP 下轮即可免费自动升级，应禁按 F");
    assert!(
        dyn_xp.can_pre_level_without_interest_loss(34, 9),
        "34G 差 9XP 时花 4G 按一次 F(+6XP) 余 3XP <= 4XP，下轮免费升且保住 30G 利息"
    );

    // 3. 跨大版本规则独立隔离 & 去硬编码最优搜牌等级与词干映射校验
    assert_eq!(kb.level_xp_threshold(8), 48);
    assert_eq!(kb_revival.level_xp_threshold(8), 56);
    assert!(kb_revival.season_rules.xp_rules.season_encounters.is_empty());
    assert!(kb_revival.season_rules.dynamic_roster_traits.is_empty());

    assert_eq!(EconomyEngine::optimal_roll_level(&kb, 1), 4);
    assert_eq!(EconomyEngine::optimal_roll_level(&kb, 2), 6);
    assert_eq!(EconomyEngine::optimal_roll_level(&kb, 3), 7);
    assert_eq!(EconomyEngine::optimal_roll_level(&kb, 4), 8);
    assert_eq!(EconomyEngine::optimal_roll_level(&kb, 5), 9);
    assert_eq!(kb.translate_en_champion("da_akali_truedamage19"), "阿卡丽");
}

#[test]
fn test_dynamic_ensemble_roster_solver_sona_pulse_physics_and_not_in_game_gate() {
    use crate::unit_compare::UnitCompareEngine;
    use crate::vision::VisionPipeline;
    use image::{DynamicImage, Rgba, RgbaImage};

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");

    // 1. 验证本局【合奏】随机 6 名成员注入后，现场生成无公式最大羁绊重叠拼阵与高频叠层司机
    let sample_roster: Vec<String> = kb
        .champions
        .iter()
        .filter(|c| c.cost <= 3)
        .step_by(7)
        .take(6)
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(sample_roster.len(), 6);

    let plan = kb
        .solve_dynamic_roster_plan("合奏", &sample_roster)
        .expect("应现场算出本局专属 3 合奏无公式过渡核与外部桥梁卡");
    assert_eq!(plan.best_core_units.len(), 3);
    assert!(
        plan.best_backline_driver.is_some() || plan.best_frontline_driver.is_some(),
        "应评出高频伤害交互带装人"
    );

    let mut board = BoardState::default();
    board.stage = "3-2".into();
    board.level = 6;
    board.gold = 32;
    board.active_xp_encounters = vec!["janna_tailwind".into()];
    board
        .match_dynamic_traits
        .insert("合奏".into(), sample_roster.clone());
    board.dynamic_trait_proc_counts.insert("合奏".into(), 14);

    let matchup = CombatSimulator::simulate_matchup(&kb, &board);
    let quests = QuestSolver::solve_active_quests(&kb, &board, &matchup);
    assert!(
        quests
            .iter()
            .any(|q| q.quest_title.contains("合奏") && q.solver_recommendations.iter().any(|r| r.contains("娑娜"))),
        "QuestSolver 应输出本局合奏无公式拼阵与娑娜 20 层解锁联动指引"
    );

    // 2. 验证 7 费【娑娜】“无法攻击每3秒脉冲 + 额外攻击/攻速转法强”通用语义物理建模
    let sona_champ = kb.get_champion("娑娜").expect("S19 知识库应包含 7 费娑娜");
    let (pulse_opt, conv_ad_as) = UnitCompareEngine::detect_special_caster_physics(&kb, sona_champ);
    assert_eq!(pulse_opt, Some(3.0));
    assert!(conv_ad_as);

    let sona_naked = UnitCompareEngine::evaluate_unit(&kb, "娑娜", 2, &BTreeMap::new(), &[]).unwrap();
    assert_eq!(sona_naked.auto_attack_dps, 0.0, "娑娜无法普攻，普攻 DPS 应为 0");
    let sona_ad_as_items = UnitCompareEngine::evaluate_unit(
        &kb,
        "娑娜",
        2,
        &BTreeMap::new(),
        &["鬼索的狂暴之刃".into(), "死亡之刃".into()],
    )
    .unwrap();
    assert!(
        sona_ad_as_items.final_ap > sona_naked.final_ap + 70.0
            && sona_ad_as_items.cycle_dps > sona_naked.cycle_dps * 1.5,
        "娑娜穿戴攻速与攻击力装备时应全额转化为高额法术强度提升脉冲技能秒伤"
    );

    // 3. 验证未启动游戏/非局内桌面画面被 HUD 双重门禁 100% 阻断且绝不污染 BoardState
    let white_webpage = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1280, 720, Rgba([248, 249, 250, 255])));
    assert!(!VisionPipeline::verify_in_game_hud_geometry(&white_webpage));

    let mut clean_board = BoardState::default();
    let ext = VisionPipeline::extract_main_board(&project_dir(), &kb, &white_webpage, &mut clean_board);
    assert!(!ext.is_valid_in_game_hud);
    assert!(clean_board.ally_units.is_empty() && clean_board.shop_cards.is_empty());
}

#[test]
fn test_v08_tft_window_match_ocr_atlas_sse_stream_and_game_over_clear() {
    use crate::app::parse_ai_trigger_hotkey;
    use crate::config::{AppConfig, normalize_ai_trigger_hotkey};
    use crate::llm::{LlmClient, SseLineEvent};
    use crate::vision::{ATLAS_SLOT_COUNT, ATLAS_SLOT_STRIDE, VisionPipeline};
    use image::{DynamicImage, Rgba, RgbaImage};
    use std::collections::BTreeSet;

    // 1. 验证国服窗口模式默认配置为 "TFT" + 后台 0-Token 实时监控 (pivot_trigger_mode = 0) + 按键触发 AI ("Alt+1" / "F8" / "F9" / "Alt+`")
    let default_cfg = AppConfig::default();
    assert_eq!(default_cfg.capture.source_type, "window");
    assert_eq!(default_cfg.capture.window_keyword, "TFT");
    assert_eq!(default_cfg.pivot_trigger_mode, 0);
    assert_eq!(default_cfg.ai_trigger_hotkey, "Alt+1");

    assert_eq!(normalize_ai_trigger_hotkey("f8"), "F8");
    assert_eq!(normalize_ai_trigger_hotkey("F9"), "F9");
    assert_eq!(normalize_ai_trigger_hotkey("alt+`"), "Alt+`");
    assert_eq!(normalize_ai_trigger_hotkey("invalid_key"), "Alt+1");

    let hk_ids: BTreeSet<u32> = ["Alt+1", "F8", "F9", "Alt+`"]
        .into_iter()
        .map(|p| parse_ai_trigger_hotkey(p).id())
        .collect();
    assert_eq!(hk_ids.len(), 4, "4 组候选 AI 触发快捷键应各自映射为唯一全局热键 ID");

    // 2. 验证国服 "TFT" 窗口精准最高分命中，且绝对排除自身悬浮窗/浏览器/WeGame大厅
    assert_eq!(
        VisionPipeline::score_game_window_match("TFT", "League of Legends.exe", "TFT"),
        100
    );
    assert_eq!(
        VisionPipeline::score_game_window_match("League of Legends (TM) Client", "League of Legends.exe", "TFT"),
        95
    );
    assert_eq!(
        VisionPipeline::score_game_window_match("TFT Harness² — Playbook HUD", "tft-harness-agent.exe", "TFT"),
        0,
        "绝不可误抓本助手自身窗口"
    );
    assert_eq!(
        VisionPipeline::score_game_window_match("TFT OP.GG 攻略", "chrome.exe", "TFT"),
        0,
        "绝不可误抓标题含 TFT 的浏览器标签页"
    );
    assert_eq!(
        VisionPipeline::score_game_window_match("英雄联盟", "WeGame.exe", "TFT"),
        0,
        "绝不可误抓 WeGame 启动器大厅"
    );

    // 3. 验证黑屏帧检测、12槽位3x放大单次拼图 OCR 归位及游戏结束结算检测
    let black_rgba = RgbaImage::from_pixel(1280, 720, Rgba([0, 0, 0, 255]));
    assert!(VisionPipeline::is_rgba_black_frame(&black_rgba));

    let mut game_rgba = RgbaImage::from_pixel(1280, 720, Rgba([28, 36, 52, 255]));
    game_rgba.put_pixel(600, 340, Rgba([230, 195, 90, 255]));
    assert!(!VisionPipeline::is_rgba_black_frame(&game_rgba));

    let dyn_game = DynamicImage::ImageRgba8(game_rgba);
    let atlas = VisionPipeline::build_hud_ocr_atlas(&dyn_game);
    assert_eq!(
        atlas.dimensions(),
        (560, ATLAS_SLOT_STRIDE * ATLAS_SLOT_COUNT as u32)
    );

    let mock_ocr_lines = vec![
        (36.0, "3-2".to_string()),
        (96.0 + 40.0, "34".to_string()),
        (96.0 * 2.0 + 42.0, "6".to_string()),
        (96.0 * 3.0 + 38.0, "12/24".to_string()),
        (96.0 * 4.0 + 40.0, "86".to_string()),
        (96.0 * 6.0 + 44.0, "厄斐琉斯".to_string()),
        (96.0 * 11.0 + 48.0, "退出游戏".to_string()),
    ];
    let slots = VisionPipeline::assign_atlas_lines_to_slots(&mock_ocr_lines);
    assert_eq!(slots[0], "3-2");
    assert_eq!(slots[1], "34");
    assert_eq!(slots[2], "6");
    assert_eq!(slots[3], "12/24");
    assert_eq!(slots[4], "86");
    assert_eq!(slots[6], "厄斐琉斯");
    assert!(VisionPipeline::detect_game_over_text(&slots[11]));
    assert!(VisionPipeline::detect_game_over_text("恭喜获得 第1名 离开游戏"));
    assert!(!VisionPipeline::detect_game_over_text("阶段 4-2 商店刷新"));

    // 4. 验证跨全模型零 temperature 兼容请求构建、多模态 400 无损剥离与 SSE 流式帧解析
    for mdl in [
        "gpt-4o-mini",
        "gpt-4.1-mini",
        "o3-mini",
        "o4-mini",
        "gpt-5",
        "openai/gpt-5-mini",
        "deepseek-reasoner",
        "kimi-k2.5",
    ] {
        let p = LlmClient::build_chat_payload(
            mdl,
            &[serde_json::json!({"role": "user", "content": "hi"})],
            None,
            true,
        );
        assert!(
            p.get("temperature").is_none(),
            "模型 {mdl} 请求 JSON 必须省略非必要的 temperature 字段以杜绝 400 报错"
        );
    }
    let mut mm_msgs = vec![serde_json::json!({
        "role": "user",
        "content": [
            { "type": "text", "text": "盘面状态" },
            { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AAAA" } }
        ]
    })];
    assert!(LlmClient::is_vision_unsupported_error(
        "API 错误 (400 Bad Request): Invalid content type image_url"
    ));
    assert!(LlmClient::strip_vision_images_from_messages(&mut mm_msgs));
    assert_eq!(mm_msgs[0]["content"], "盘面状态");
    let schemas_txt = serde_json::to_string(&crate::pi_agent::pi_tool_schemas()).unwrap();
    assert!(!schemas_txt.contains("additionalProperties"));

    assert_eq!(
        LlmClient::parse_sse_data_line(r#"data: {"choices":[{"delta":{"content":"▶ 立刻买下厄斐琉斯"}}]}"#),
        SseLineEvent::Delta("▶ 立刻买下厄斐琉斯".into())
    );
    assert_eq!(
        LlmClient::parse_sse_data_line("data: [DONE]"),
        SseLineEvent::Done
    );
    assert_eq!(
        LlmClient::parse_sse_data_line(": keep-alive"),
        SseLineEvent::Ignore
    );

    // 5. 验证 0ms 本地即时战术包、商店现牌命中高亮与流式极速提示词生成
    let kb = KnowledgeBase::load(&project_dir());
    let mut board = BoardState::default();
    board.stage = "4-2".into();
    board.level = 8;
    board.gold = 42;
    board.hp = 74;
    let mut carry = UnitInstance::new("厄斐琉斯", 1, BoardCellZone::BackRight);
    carry.is_designated_carry = true;
    board.ally_units = vec![carry];
    board.shop_cards = vec!["厄斐琉斯".into()];

    let ledger = ScoutLedger::default();
    let tracker = MatchmakingTracker::default();
    let bundle = HarnessEngine::build_instant_bundle(
        &kb,
        &board,
        &ledger,
        &tracker,
        &BTreeMap::new(),
        None,
        Some("现在该搜牌还是拉9人口？"),
    );
    assert_eq!(
        bundle.advice.asked_question.as_deref(),
        Some("现在该搜牌还是拉9人口？")
    );
    let instant_reply = HarnessEngine::format_instant_local_reply(
        &board,
        &bundle,
        Some("现在该搜牌还是拉9人口？"),
    );
    assert!(instant_reply.contains("现在该搜牌还是拉9人口？"));

    let (sys_p, usr_p) = HarnessEngine::build_realtime_stream_prompts(
        &project_dir(),
        &kb,
        &board,
        &bundle,
        "玩家主动提问",
        Some("现在该搜牌还是拉9人口？"),
    );
    assert!(sys_p.contains("160 字以内"));
    assert!(usr_p.contains("现在该搜牌还是拉9人口？"));
}

#[test]
fn test_v09_true_damage_intent_econ_curve_stabilization_ev_3star_4cost_and_window_crop() {
    use crate::kb::IntentUpdateAction;
    use crate::vision::VisionPipeline;
    use image::{DynamicImage, Rgba, RgbaImage};

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");
    let ledger = ScoutLedger::default();
    let tracker = MatchmakingTracker::default();
    let offsets = BTreeMap::new();

    // 1. 验证玩家明确提出“想玩真实伤害阵容”后：准确提取持久化意图，即使 OP.GG 10 套榜未收录也现场动态构筑置顶，且绝不推无关废卡！
    assert_eq!(
        kb.parse_user_strategy_intent("对面玩护卫贾克斯怎么克制？"),
        IntentUpdateAction::NoChange,
        "讨论敌方阵容时绝不可误锁为己方想玩的路线"
    );

    let parsed_intent = match kb.parse_user_strategy_intent("这把我想玩真实伤害阵容，前期怎么留牌和锁血？") {
        IntentUpdateAction::Set(it) => it,
        other => panic!("应精准识别出玩家想玩【真实伤害】的战略意图，实际得到: {other:?}"),
    };
    assert_eq!(parsed_intent.target_trait.as_deref(), Some("真实伤害"));
    assert!(parsed_intent.user_explicit);

    let mut board = BoardState::default();
    board.stage = "2-5".into();
    board.level = 5;
    board.gold = 24;
    board.hp = 92;
    board.xp_to_next_level_gold = 12;
    board.shop_cards = vec!["艾克".into(), "贾克斯".into()];
    board.base_intent = parsed_intent;

    // 模拟 1.5s 后后台无提问刷新 (user_question = None)，验证持久化意图依然牢牢锁死【真实伤害】，绝不被冲回贾克斯/烬！
    let bundle_td = HarnessEngine::build_instant_bundle(
        &kb,
        &board,
        &ledger,
        &tracker,
        &offsets,
        None,
        None,
    );
    assert!(
        bundle_td
            .meta_report
            .top_recommendations
            .first()
            .is_some_and(|r| r.deck.name_cn.contains("真实伤害")),
        "置顶主线必须为玩家指定的【真实伤害】体系"
    );
    let hold_names: Vec<&str> = bundle_td
        .meta_report
        .priority_hold_units
        .iter()
        .map(|u| u.name.as_str())
        .collect();
    assert!(
        hold_names.contains(&"亚索") || hold_names.contains(&"艾克") || hold_names.contains(&"阿卡丽"),
        "推荐留牌必须包含真实伤害核心弈子，实际: {hold_names:?}"
    );
    assert!(
        !hold_names.contains(&"贾克斯") && !hold_names.contains(&"烬") && !hold_names.contains(&"艾希"),
        "锁定真实伤害主线期间，严禁推荐贾克斯/烬/艾希等无关体系卡！实际: {hold_names:?}"
    );

    // 2. 验证整十利息阶梯、无损余钱与锁血双核数学期望 × 装备合成物理效果
    // 当前 24G (+2G利息，无损余钱 4G)，商店命中主线卡【艾克(3G)】，买下剩 21G 不破 20G 利息档！
    let ec = &bundle_td.meta_report.econ_curve;
    assert_eq!(ec.current_interest, 2);
    assert_eq!(ec.free_modulo_gold, 4);
    assert_eq!(ec.gap_to_next_tier, 6);
    assert!(
        ec.shop_buy_interest_note.contains("无损利息拿牌") && ec.shop_buy_interest_note.contains("艾克"),
        "买3费艾克(24G->21G)不破20G利息线，且应忽略商店里的无关贾克斯！实际: {}",
        ec.shop_buy_interest_note
    );

    let st = &bundle_td.meta_report.stabilization;
    assert!(st.expected_stabilize_gold >= 15);
    assert!(st.primary_carry_roll_hit_pct > 2.0);
    assert!(
        st.item_synergy_effect.contains("DPS") && st.item_synergy_effect.contains("EHP"),
        "锁血报告应量化输出 Key 牌升星 × 核心装备合成的 DPS 与前排 EHP 物理协同效果: {}",
        st.item_synergy_effect
    );

    // 3. 验证中期 3-2 / 4-2 拿到其他羁绊海克斯时触发弹性变阵窗口提示
    board.stage = "3-2".into();
    board.active_augments = vec!["五杀乐队之徽".into()];
    let bundle_flex = HarnessEngine::build_instant_bundle(&kb, &board, &ledger, &tracker, &offsets, None, None);
    assert!(
        bundle_flex
            .meta_report
            .augment_flex_tip
            .as_deref()
            .is_some_and(|t| t.contains("五杀乐队")),
        "拿到其他大羁绊纹章海克斯时应主动提示弹性摇摆窗口"
    );

    // 4. 验证后期富裕经济下「卖非核心卡抽三星 4 费（10张池）」全覆盖评估
    let mut late_board = BoardState::default();
    late_board.stage = "5-5".into();
    late_board.level = 9;
    late_board.gold = 54;
    late_board.hp = 68;
    // 场上已有 2★ 亚索(3张) + 备战席 3 张亚索(共6张，还差3张) + 其他可卖 2★ 挂件可套现
    let mut yasuo_2 = UnitInstance::new("亚索", 2, BoardCellZone::FrontLeft);
    yasuo_2.is_designated_carry = true;
    late_board.ally_units = vec![
        yasuo_2,
        UnitInstance::new("锤石", 2, BoardCellZone::FrontRight),
        UnitInstance::new("烬", 2, BoardCellZone::BackRight),
        UnitInstance::new("加里奥", 2, BoardCellZone::FrontCenter),
    ];
    late_board.bench_units = vec!["亚索".into(), "亚索".into(), "亚索".into()];

    let ts_4cost = EconomyEngine::evaluate_three_star(&kb, &late_board, &ledger)
        .expect("后期富裕经济持有 6 张无同行 4 费亚索时应自动激活三星 4 费评估");
    assert_eq!(ts_4cost.target_name, "亚索");
    assert_eq!(ts_4cost.cost, 4);
    assert_eq!(ts_4cost.pool_size, 10);
    assert_eq!(ts_4cost.copies_needed_from_shop, 3);
    assert!(
        ts_4cost.total_available_gold > late_board.gold + 20,
        "应自动计入决胜回合卖非核心挂件可套现的金币总额"
    );

    // 5. 验证国服窗口模式自动剥离 Windows 标题栏、强容错阶段解析与真实阶段掉血劣势判断
    // 构造 1616x938 窗口截图 (内部 1600x900 客户区 + 左右各 8px 边框 + 顶部 30px 标题栏 + 底部 8px 边框)
    let raw_win = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1616, 938, Rgba([32, 42, 58, 255])));
    let stripped = VisionPipeline::strip_window_decorations(raw_win);
    assert_eq!(
        (stripped.width(), stripped.height()),
        (1600, 900),
        "应精准切除 Windows 窗口模式顶部标题栏与左右边框，还原 1600x900 纯净客户区"
    );

    assert_eq!(VisionPipeline::parse_stage_robust("阶段 3—2"), Some("3-2".into()));
    assert_eq!(VisionPipeline::parse_stage_robust("4-I"), Some("4-1".into()));
    assert_eq!(VisionPipeline::parse_stage_robust("Z·S"), Some("2-5".into()));
    assert_eq!(VisionPipeline::parse_stage_robust("5 1"), Some("5-1".into()));
    assert_eq!(VisionPipeline::parse_stage_robust("1-7"), None, "1阶段最多到1-4，1-7非法应拦截");
    assert!(!VisionPipeline::accept_stage_transition("4-2", "2-3"), "同局内单帧误读倒退回2-3应被时序状态机拦截");
    assert!(VisionPipeline::accept_stage_transition("4-2", "4-3"));
    assert!(VisionPipeline::accept_stage_transition("5-3", "2-1"), "新开一局回到2-1应放行");

    let ocr_traits = kb.match_active_traits_from_ocr("3 真实伤害\n2 护卫\n2 舞者");
    assert_eq!(ocr_traits.get("真实伤害"), Some(&3));
    assert_eq!(ocr_traits.get("护卫"), Some(&2));

    // 验证 4-2 仅 Lv.6 且近期连续掉血 24HP 时，局势评估精准报劣势失血预警 (<45%)，彻底告别假 65% 稳血
    let mut weak_board = BoardState::default();
    weak_board.stage = "4-2".into();
    weak_board.level = 6;
    weak_board.hp = 48;
    weak_board.record_stage_hp("3-5", 72);
    weak_board.record_stage_hp("4-1", 58);
    weak_board.record_stage_hp("4-2", 48);
    let weak_sim = CombatSimulator::simulate_matchup(&kb, &weak_board);
    assert!(
        weak_sim.win_probability_pct < 42.0 && weak_sim.verdict.contains("低于"),
        "人口落后且连续掉血时必须准确报出场面劣势预警，实际: {} ({}%)",
        weak_sim.verdict,
        weak_sim.win_probability_pct
    );
}

#[test]
fn test_realtime_economy_timeline_streaks_pvp_win_cross_tier_and_zero_hardcode_modifiers() {
    use crate::economy::StreakScenario;

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");
    let kb_revival = KnowledgeBase::load_season(&project_dir(), "Revival.Standard");

    // 1. 版本化连胜/连败阶梯校验（零硬编码由 season_rules.json 驱动）
    assert_eq!(kb.season_rules.econ_rules.streak_bonus_for(2), 0);
    assert_eq!(kb.season_rules.econ_rules.streak_bonus_for(3), 1);
    assert_eq!(kb.season_rules.econ_rules.streak_bonus_for(-5), 2);
    assert_eq!(kb.season_rules.econ_rules.streak_bonus_for(6), 3);

    assert_eq!(kb_revival.season_rules.econ_rules.streak_bonus_for(2), 1);
    assert_eq!(kb_revival.season_rules.econ_rules.streak_bonus_for(4), 2);
    assert_eq!(kb_revival.season_rules.econ_rules.streak_bonus_for(5), 3);

    // 2. 零硬编码全源经济/经验修饰符自动编译校验
    let hedge = kb
        .augment_econ_modifiers
        .get("对冲基金")
        .expect("应自动编译《对冲基金》10息上限");
    assert_eq!(hedge.override_max_interest, Some(10));

    let spend = kb
        .augment_econ_modifiers
        .get("花到上头")
        .expect("应自动编译《花到上头》禁息+每轮补给");
    assert!(spend.disable_interest);
    assert_eq!(spend.per_round_gold, 3);

    let calc_loss = kb
        .augment_econ_modifiers
        .get("存心失利")
        .expect("应自动编译《存心失利》输战斗+2G+1免费刷新");
    assert_eq!(calc_loss.per_loss_gold, 2);
    assert_eq!(calc_loss.free_rerolls_per_round, 1);

    let gambler = kb
        .item_econ_modifiers
        .get("投机者之刃")
        .expect("应自动编译金鳞龙神器《投机者之刃》锁30G底线与普攻掉钱");
    assert_eq!(gambler.recommended_gold_floor, 30);
    assert!(gambler.expected_gold_per_round > 1.0);
    assert!(kb.item_econ_modifiers.contains_key("金币收集者"));
    assert!(kb.item_econ_modifiers.contains_key("大亨之铠"));
    assert!(
        kb.item_econ_modifiers
            .get("巴德的旅者号角")
            .is_some_and(|m| m.expected_xp_per_round > 1.0)
    );
    assert!(
        kb.item_econ_modifiers
            .get("异兽绘卷")
            .is_some_and(|m| m.win_only_xp == 4)
    );

    assert!(kb.unit_econ_modifiers.contains_key("巴德"));
    assert!(kb.unit_econ_modifiers.contains_key("奇亚娜"));
    assert!(kb.unit_econ_modifiers.contains_key("俄洛伊"));
    assert!(kb.unit_econ_modifiers.contains_key("崔斯特"));
    assert!(kb.trait_econ_modifiers.contains_key("真实伤害"));

    // 3. PVP 赢球当场 +1G 先于整十利息结算（29G 赢球跨 30G 吃 3 息 vs 输球 29G 仅吃 2 息）
    let mut cross_board = BoardState::default();
    cross_board.stage = "3-1".into();
    cross_board.level = 6;
    cross_board.gold = 29;
    cross_board.xp_to_next_level_gold = 20;
    cross_board.streak_count = 0;

    let rep_win = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &cross_board,
        StreakScenario::PreserveWinStreak,
        30,
    );
    let rep_loss = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &cross_board,
        StreakScenario::PreserveLossStreak,
        30,
    );
    assert_eq!(
        rep_win.rows[1].stage, "3-2",
        "3-1 的下一战斗回合必须为 3-2"
    );
    assert_eq!(
        rep_win.rows[1].natural_gold, 38,
        "29G 赢下 PVP 先得+1G凑满30G吃+3G利息，加基础+5G，3-2 必须精准为 38G"
    );
    assert_eq!(
        rep_loss.rows[1].natural_gold, 36,
        "29G 输掉 PVP 无胜场金仅吃+2G利息，加基础+5G，3-2 必须精准为 36G"
    );
    assert!(
        rep_win
            .streak_tactical_alert
            .as_deref()
            .is_some_and(|a| a.contains("29G") || a.contains("30G")),
        "29G/39G/49G 临界位必须触发赢球跨整十利息档提醒"
    );
    assert!(
        rep_win.ping_pong_loss_by_4_2 >= 6,
        "一胜一负断连到 4-2 应计算出显著的断连经济损失: {}G",
        rep_win.ping_pong_loss_by_4_2
    );

    // 4. 野怪回合 (2-7) 冻结连胜/连败层数不断连且照常发放连败赏金 + 选秀 X-4 跳过校验
    let mut loss_board = BoardState::default();
    loss_board.stage = "2-6".into();
    loss_board.level = 4;
    loss_board.gold = 22;
    loss_board.xp_to_next_level_gold = 6;
    loss_board.streak_count = -4; // 当前 4 连败

    let rep_pve = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &loss_board,
        StreakScenario::PreserveLossStreak,
        32,
    );
    assert_eq!(rep_pve.rows[0].stage, "2-6");
    assert_eq!(rep_pve.rows[1].stage, "2-7");
    assert!(rep_pve.rows[1].is_pve);
    assert_eq!(
        rep_pve.rows[1].streak_at_turn, -5,
        "2-6 控败后进入 2-7 野怪时应推进为 5 连败"
    );
    assert_eq!(rep_pve.rows[2].stage, "3-1");
    assert_eq!(
        rep_pve.rows[2].streak_at_turn, -5,
        "2-7 野怪打完进 3-1 时必须冻结保持 5 连败层数不变！"
    );
    assert!(
        rep_pve.rows[1].next_income_breakdown.contains("连败+2G")
            || rep_pve.rows[1].next_income_breakdown.contains("5连"),
        "2-7 野怪回合必须照常发放 5 连败的 +2G 赏金: {}",
        rep_pve.rows[1].next_income_breakdown
    );
    let idx_3_3 = rep_pve
        .rows
        .iter()
        .position(|r| r.stage == "3-3")
        .expect("应包含 3-3");
    assert_eq!(
        rep_pve.rows[idx_3_3 + 1].stage, "3-5",
        "3-4 为选秀非独立发薪回合，3-3 后必须紧接 3-5"
    );
    assert!(rep_pve.rows[idx_3_3 + 1].passes_carousel);

    // 5. 全源复杂叠加（《对冲基金》10息 + 风女奇遇 + 巴德 + 投机者之刃）与 `Lv.人口 + 持有经济G` 双维坐标校验
    let mut rich_board = BoardState::default();
    rich_board.stage = "3-5".into();
    rich_board.level = 7;
    rich_board.gold = 68; // 突破 50G，在对冲基金下应吃 +6G 利息
    rich_board.xp_to_next_level_gold = 12;
    rich_board.streak_count = 5;
    rich_board.active_augments = vec!["对冲基金".into()];
    rich_board.active_xp_encounters = vec!["janna_tailwind".into()];
    rich_board.active_econ_items = vec!["投机者之刃".into(), "巴德的旅者号角".into()];
    rich_board.active_econ_units = vec!["巴德".into(), "奇亚娜".into()];

    let rep_rich = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &rich_board,
        StreakScenario::CurrentMomentum,
        35,
    );
    assert_eq!(rep_rich.factors.max_interest, 10);
    assert_eq!(rep_rich.factors.interest_cap_gold, 100);
    assert_eq!(rep_rich.factors.recommended_gold_floor, 30);
    assert!(rep_rich.current_snapshot_badge.contains("Lv.7") && rep_rich.current_snapshot_badge.contains("68G"));
    assert!(
        rep_rich.rows[2].natural_level >= 8 && rep_rich.rows[2].natural_gold >= 95,
        "风女奇遇+巴德免费经验应自动跨升 Lv.8，且对冲基金+5连胜+打钱神器应快速滚上 95G+，实际: {}",
        rep_rich.rows[2].natural_badge
    );
}

#[test]
fn test_auto_screen_delta_inference_level_plan_trait_ladder_and_smeech_unlock() {
    use crate::economy::{CurrentTurnXpActionKind, StreakScenario};
    use crate::kb::IntentUpdateAction;
    use crate::vision::VisionPipeline;

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");

    // 1. 验证屏幕跨帧差分全自动反推（零手动勾选：自动识别 4G=6XP 汇率、额外被动涨XP、三选一自动归档《羁绊天梯》）
    let mut auto_board = BoardState::default();
    auto_board.stage = "3-1".into();
    auto_board.level = 6;
    auto_board.gold = 28;
    auto_board.xp_to_next_level_gold = 14;
    let empty_tr = BTreeMap::new();

    // 模拟上一帧同在 3-1，金币 32G，差 20XP -> 本帧花 4G 涨了 6XP（自动感知《升级咯！》汇率）
    VisionPipeline::infer_screen_economy_deltas(
        &kb,
        &mut auto_board,
        "3-1",
        6,
        20,
        32,
        &empty_tr,
        &[],
    );
    assert_eq!(
        auto_board.inferred_buy_xp_rate,
        Some((4, 6)),
        "同回合 -4G/+6XP 应全自动锁定 4G=6XP 买经验汇率"
    );
    let dyn_xp = EconomyEngine::resolve_xp_dynamics(&kb, &auto_board);
    assert_eq!((dyn_xp.buy_gold_cost, dyn_xp.buy_xp_gain), (4, 6));

    // 模拟跨单回合推进 3-1 -> 3-2，未花钱买经验 (28G -> 36G)，差 XP 从 14 缩至 9（自然涨 5XP，超出基础 2XP 共 +3XP）
    // 同时模拟 3-2 弹出海克斯三选一候选含《羁绊天梯》
    auto_board.stage = "3-2".into();
    auto_board.gold = 36;
    auto_board.xp_to_next_level_gold = 9;
    let aug_choices = vec![
        "羁绊天梯".to_string(),
        "潘朵拉的装备".to_string(),
        "白银门票".to_string(),
    ];
    VisionPipeline::infer_screen_economy_deltas(
        &kb,
        &mut auto_board,
        "3-1",
        6,
        14,
        28,
        &empty_tr,
        &aug_choices,
    );
    assert!(
        auto_board.measured_extra_xp_per_round >= 2.8,
        "跨回合自然涨 5XP 应自动感知 +3XP/轮额外斜率"
    );
    assert_eq!(auto_board.pending_augment_choices.len(), 3);

    // 下一帧玩家选完《羁绊天梯》关闭弹窗，左侧羁绊栏多出 1 枚随机纹章计数
    auto_board.active_traits.insert("护卫".into(), 1);
    VisionPipeline::infer_screen_economy_deltas(
        &kb,
        &mut auto_board,
        "3-2",
        6,
        9,
        36,
        &empty_tr,
        &[],
    );
    assert!(
        auto_board.active_augments.contains(&"羁绊天梯".to_string()),
        "选定关闭三选一并获随机纹章后应全自动归档《羁绊天梯》"
    );

    // 2. 验证全自动上人口规划：3-3 超满息无损余钱垫 F -> 3-5 到点立即升 Lv.7 + 4-1 vs 4-2 跨回合余钱对比择优拉 Lv.8
    let mut pump_board = BoardState::default();
    pump_board.stage = "3-3".into();
    pump_board.level = 6;
    pump_board.gold = 56; // 3-3 超出 50G 满息封顶线 6G（目标 3-5 拉 7），应无损按 1 下 F 垫 4XP 剩 52G！
    pump_board.xp_to_next_level_gold = 16;
    let rep_pump = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &pump_board,
        StreakScenario::CurrentMomentum,
        30,
    );
    assert_eq!(
        rep_pump.auto_level_plan.current_turn.kind,
        CurrentTurnXpActionKind::PreLevelPump,
        "3-3 56G 超满息封顶且差 16XP 时应自动提示按 1 下 F 无损垫经验"
    );
    assert_eq!(rep_pump.auto_level_plan.current_turn.press_f_count, 1);

    pump_board.stage = "3-5".into();
    let rep_lv7_now = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &pump_board,
        StreakScenario::CurrentMomentum,
        30,
    );
    assert_eq!(
        rep_lv7_now.auto_level_plan.current_turn.kind,
        CurrentTurnXpActionKind::LevelUpNow,
        "抵达 3-5 拉 7 节点且资金充裕时应直接切换为本回合立即按 F 升 Lv.7"
    );

    let mut std_4cost = BoardState::default();
    std_4cost.stage = "3-6".into();
    std_4cost.level = 7;
    std_4cost.gold = 34; // 4-1 强拉 Lv.8 余钱不够 30G 锁血线，应自动推迟至 4-2 拉 Lv.8！
    std_4cost.xp_to_next_level_gold = 40;
    let rep_lv8 = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &std_4cost,
        StreakScenario::CurrentMomentum,
        30,
    );
    let m_lv8 = rep_lv8
        .auto_level_plan
        .milestones
        .iter()
        .find(|m| m.target_level == 8)
        .expect("应自动生成升 Lv.8 核心锁血里程碑");
    assert_eq!(
        m_lv8.recommended_stage, "4-2",
        "4-1 余钱不足锁血期望时应自动拍板 4-2 升 Lv.8"
    );
    assert!(
        m_lv8.window_comparison_note.contains("4-1") && m_lv8.after_level_gold >= 30,
        "里程碑应附带清晰的 4-1 vs 4-2 余钱对比说明: {}",
        m_lv8.window_comparison_note
    );

    // 3. 验证【史密奇 (Lv.9 + 9 非单人羁绊)】与《羁绊天梯》精确拼图及跨阶段低费工具卡预留联动
    let non_unique_bps = kb.non_unique_trait_min_breakpoints();
    assert!(
        !non_unique_bps.contains_key("说唱女王")
            && !non_unique_bps.contains_key("乐风仙子")
            && !non_unique_bps.contains_key("一只怪乐团")
            && !non_unique_bps.contains_key("EMO"),
        "单人独占唯一羁绊必须被严格剔除，绝不虚增非单人羁绊计数！"
    );
    assert_eq!(
        non_unique_bps.get("爵士乐"),
        Some(&2),
        "爵士乐为 2 人激活非单人羁绊"
    );

    let puzzle_9 = kb.solve_non_unique_trait_puzzle(
        &["厄运小姐".to_string(), "巴德".to_string()],
        &BTreeMap::new(),
        &BTreeMap::new(),
        9,
    );
    assert!(
        puzzle_9.solved_active_traits.len() >= 9,
        "Lv.9 无纹章拼图求解必须稳定凑出 >=9 个真实非单人羁绊以解锁史密奇，实际激活 {} 个: {:?}",
        puzzle_9.solved_active_traits.len(),
        puzzle_9.solved_active_traits
    );
    assert!(
        puzzle_9
            .missing_low_cost_fillers
            .first()
            .is_some_and(|(_, cost, _)| *cost <= 2),
        "应优先把 Lv.9 最难刷到的 1~2 费三羁绊工具卡排在最前供升级途中顺手预留"
    );

    // 玩家口头询问“想办法解锁史密奇” -> 自动锁定史密奇+爵士乐意图，自动生成速 9 解锁路线并将低费拼图推入留牌清单
    match kb.parse_user_strategy_intent("这把我想办法解锁史密奇怎么运营？") {
        IntentUpdateAction::Set(intent) => {
            assert_eq!(intent.target_carry.as_deref(), Some("史密奇"));
            assert_eq!(intent.target_trait.as_deref(), Some("爵士乐"));
        }
        other => panic!("应自动识别解锁史密奇意图，实际: {other:?}"),
    }

    let mut smeech_board = BoardState::default();
    smeech_board.stage = "3-7".into(); // 野怪回合同时测试《羁绊天梯》野怪防拆阵警告
    smeech_board.level = 7;
    smeech_board.gold = 42;
    smeech_board.xp_to_next_level_gold = 24;
    smeech_board.active_augments = vec!["羁绊天梯".into()];
    smeech_board.active_special_quest = "史密奇".into();

    let bundle_sm = HarnessEngine::build_instant_bundle(
        &kb,
        &smeech_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        Some("遇到羁绊天梯想解锁史密奇怎么规划？"),
    );
    let sp = bundle_sm
        .econ_timeline
        .auto_level_plan
        .special_trait_unlock_plan
        .as_ref()
        .expect("应自动生成史密奇+羁绊天梯专项解锁规划");
    assert!(sp.mode_title.contains("史密奇") && sp.target_level == 9);
    assert!(!sp.pre_hold_low_cost_units.is_empty());
    assert!(
        bundle_sm
            .meta_report
            .priority_hold_units
            .iter()
            .any(|u| u.role_tag.contains("拼图预留")),
        "升级途中必留的 1~2 费三羁绊拼图工具卡应自动接入 HUD 优先留牌与商店绿框提醒！"
    );
    assert!(
        bundle_sm
            .quests
            .iter()
            .any(|q| q.quest_title.contains("羁绊天梯")
                && q.blocker_or_risk
                    .as_deref()
                    .is_some_and(|r| r.contains("野怪回合"))),
        "3-7 野怪回合必须明确阻断提醒《羁绊天梯》仅在 PVP 回合生效！"
    );
}

#[test]
fn test_smeech_lv8_lv9_combat_power_guard_yone_item_bearer_and_low_hp_abort() {
    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");

    // 1. 验证 8 人口锁血三支柱自动推导：物理近战战士打工皇【永恩】+ 托底【烬】+ 主坦【锤石】
    let (holder, bis, ranged_c, tank_c) = kb
        .recommend_lv8_stabilization_trio_for_7cost("史密奇")
        .expect("应从知识库自动推导出史密奇的 8 人口锁血三支柱");
    assert_eq!(
        holder, "永恩",
        "同为4费近战物理战士且共享【舞者】+白嫖1【心之钢】的永恩应被选为史密奇最佳打工载体"
    );
    assert!(bis.iter().any(|i| i.contains("饮血")) && bis.iter().any(|i| i.contains("泰坦")));
    assert_eq!(ranged_c, "烬");
    assert_eq!(tank_c, "锤石");

    // 2. 验证战力加权高强度 9 羁绊解锁盘：强制锁死主力双核与打工皇不下场，且高费主力卡>=5张拒绝全1费脆皮阵
    let locked = vec!["锤石".to_string(), "烬".to_string(), "永恩".to_string()];
    let weighted_puzzle = kb.solve_combat_weighted_trait_puzzle(
        &locked,
        &locked,
        &BTreeMap::new(),
        &BTreeMap::new(),
        9,
        9,
    );
    assert!(
        weighted_puzzle.solved_active_traits.len() >= 9,
        "保留双核与永恩不下场的前提下仍须稳定激活 >=9 非单人羁绊，实际: {:?}",
        weighted_puzzle.solved_active_traits
    );
    for p in &locked {
        assert!(
            weighted_puzzle.solved_roster.iter().any(|(n, _)| n == p),
            "硬锁主力支柱【{p}】绝不可在 Lv.9 解锁盘中被换下场！"
        );
    }
    let high_cost_count = weighted_puzzle
        .solved_roster
        .iter()
        .filter(|(_, c)| *c >= 3)
        .count();
    assert!(
        high_cost_count >= 5,
        "战力提纯后的 9 人口解锁盘应至少包含 5 张 >=3 费体系强卡以防解锁回合暴毙，实际: {:?}",
        weighted_puzzle.solved_roster
    );

    // 3. 验证 42HP 中低血量且缺 2★ 四费双核时：自动取消“小D 18G贪9”，强制切换为 Lv.8 深度锁血 + 1★史密奇第二排防秒杀护航
    let mut mid_hp_board = BoardState::default();
    mid_hp_board.stage = "3-6".into();
    mid_hp_board.level = 7;
    mid_hp_board.gold = 38;
    mid_hp_board.hp = 42;
    mid_hp_board.xp_to_next_level_gold = 36;
    mid_hp_board.active_special_quest = "史密奇".into();

    let bundle_mid = HarnessEngine::build_instant_bundle(
        &kb,
        &mid_hp_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    let alp_mid = &bundle_mid.econ_timeline.auto_level_plan;
    assert!(
        alp_mid.pace_archetype_label.contains("稳血优先"),
        "42HP 未锁血时必须切入稳血优先节奏而非盲目速 9: {}",
        alp_mid.pace_archetype_label
    );
    let lv8_ms = alp_mid
        .milestones
        .iter()
        .find(|m| m.target_level == 8)
        .expect("应包含 Lv.8 锁血站");
    assert!(
        lv8_ms.step_tag.contains("强制深度锁血") && lv8_ms.post_level_tactic.contains("永恩"),
        "Lv.8 里程碑必须要求深度搜二星双核并用永恩穿战士装打工: {} | {}",
        lv8_ms.step_tag,
        lv8_ms.post_level_tactic
    );
    assert!(
        bundle_mid
            .meta_report
            .priority_hold_units
            .iter()
            .any(|u| u.name == "永恩" && u.role_tag.contains("穿装打工")),
        "优先留牌清单应自动纳入永恩作为 8 级战士装打工锁血核"
    );
    let sp_mid = alp_mid.special_trait_unlock_plan.as_ref().unwrap();
    assert!(
        sp_mid
            .execution_steps
            .iter()
            .any(|s| s.contains("第二排") && s.contains("1300HP")),
        "必须明确给出 9 人口 1★ 史密奇真空期站主坦侧后第二排防秒杀护航指引"
    );

    // 4. 验证 22HP 危急残血（容错不足 2 波）时：一票否决硬冲 Lv.9，截断 Lv.9 里程碑并注入 AI 残血禁冲 9 硬护栏！
    let mut low_hp_board = BoardState::default();
    low_hp_board.stage = "4-3".into();
    low_hp_board.level = 8;
    low_hp_board.gold = 18;
    low_hp_board.hp = 22;
    low_hp_board.xp_to_next_level_gold = 68;
    low_hp_board.active_special_quest = "史密奇".into();

    let bundle_abort = HarnessEngine::build_instant_bundle(
        &kb,
        &low_hp_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    let alp_abort = &bundle_abort.econ_timeline.auto_level_plan;
    assert!(
        alp_abort.pace_archetype_label.contains("残血禁冲"),
        "22HP 残血且缺钱拉 9 时必须一票否决强冲 Lv.9: {}",
        alp_abort.pace_archetype_label
    );
    assert!(
        alp_abort.milestones.iter().all(|m| m.target_level < 9),
        "残血禁冲 9 状态下里程碑必须截断 Lv.9，绝不诱导玩家存钱送死"
    );
    assert!(
        bundle_abort
            .quests
            .iter()
            .any(|q| q
                .blocker_or_risk
                .as_deref()
                .is_some_and(|r| r.contains("残血禁冲"))),
        "QuestSolver 必须输出残血禁冲 9 硬护栏供大模型严格遵守"
    );
}

#[test]
fn test_player_damage_formula_dynamic_tolerance_lives_and_emergency_mode() {
    use crate::combat_sim::SurvivalUrgencyTier;
    use crate::economy::CurrentTurnXpActionKind;

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");
    let kb_revival = KnowledgeBase::load_season(&project_dir(), "Revival.Standard");

    // 1. 验证版本化玩家失败扣血公式（阶段基础伤 + 敌方剩余存活棋子数）与 ΔHP 反推
    let dmg_s19 = &kb.season_rules.player_damage_rules;
    assert_eq!(dmg_s19.loss_damage("2-5", 4), 2 + 4, "现代2阶段4只存活应扣6HP");
    assert_eq!(dmg_s19.loss_damage("4-2", 8), 7 + 8, "现代4阶段8人满入应扣15HP");
    assert_eq!(dmg_s19.loss_damage("5-2", 9), 9 + 9, "现代5阶段9人满入应扣18HP");
    assert_eq!(
        dmg_s19.invert_surviving_units("4-2", 15),
        8,
        "4-2 实测单轮掉 15HP 应精准反推被敌方 8 只存活棋子满入"
    );

    let dmg_rev = &kb_revival.season_rules.player_damage_rules;
    assert_eq!(
        dmg_rev.loss_damage("4-2", 5),
        5 + (2 + 2 + 2 + 1 + 1),
        "怀旧赛季4阶段5只存活应按 5 + 2/2/2/1/1 = 13HP 计算"
    );

    // 2. 验证同为 32HP 在不同阶段的巨大容错差异：2-5 的 32HP 安全运营 vs 5-2 的 32HP 自动触发紧急锁血破息模式！
    let mut stage2_32hp = BoardState::default();
    stage2_32hp.stage = "2-5".into();
    stage2_32hp.level = 5;
    stage2_32hp.gold = 24;
    stage2_32hp.hp = 32;
    let surv_2_5 = CombatSimulator::evaluate_survival_tolerance(&kb, &stage2_32hp, Some(52.0));
    assert_eq!(
        surv_2_5.tier,
        SurvivalUrgencyTier::Healthy,
        "2-5 剩 32HP 满入最多仅扣 7HP，容错 >4.5 波，绝不应误报紧急模式"
    );
    assert_eq!(surv_2_5.allowed_roll_gold_floor, 50);

    let mut stage5_32hp = BoardState::default();
    stage5_32hp.stage = "5-2".into();
    stage5_32hp.level = 8;
    stage5_32hp.gold = 44;
    stage5_32hp.hp = 32;
    stage5_32hp.xp_to_next_level_gold = 56;
    let bundle_5_2 = HarnessEngine::build_instant_bundle(
        &kb,
        &stage5_32hp,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        bundle_5_2.matchup.survival.tier,
        SurvivalUrgencyTier::Emergency,
        "5-2 剩 32HP 面对基础9+9只满入(-18HP)，输1场即进必死线，必须自动切入紧急锁血模式！"
    );
    assert_eq!(bundle_5_2.matchup.survival.allowed_roll_gold_floor, 10);
    assert_eq!(
        bundle_5_2.econ_timeline.auto_level_plan.current_turn.kind,
        CurrentTurnXpActionKind::EmergencySurvivalRoll,
        "紧急模式下本轮指令必须解除 50G 利息锁破息大搜"
    );

    // 3. 验证 4-5 仅剩 14HP (<= 4阶段满入线 15HP) 触发绝境 0 容错 ALL-IN 0G vs 4-7 野怪回合喘息窗特判！
    let mut allin_board = BoardState::default();
    allin_board.stage = "4-5".into();
    allin_board.level = 8;
    allin_board.gold = 36;
    allin_board.hp = 14;
    allin_board.xp_to_next_level_gold = 60;
    let bundle_allin = HarnessEngine::build_instant_bundle(
        &kb,
        &allin_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        bundle_allin.matchup.survival.tier,
        SurvivalUrgencyTier::LastStandAllIn
    );
    assert_eq!(bundle_allin.matchup.survival.worst_case_lives, 0);
    assert_eq!(bundle_allin.matchup.survival.allowed_roll_gold_floor, 0);
    assert!(
        bundle_allin
            .meta_report
            .primary_goal
            .badge
            .contains("ALL-IN"),
        "绝境 0 容错时 HUD 首要目标必须切为 ALL-IN 死战: {}",
        bundle_allin.meta_report.primary_goal.badge
    );

    // 同一 14HP 在 4-7 锋喙鸟野怪回合 -> 识别野怪不扣玩家血喘息窗，暂保 30G 吃最后一轮利息到 5-1 再 0G ALL-IN！
    allin_board.stage = "4-7".into();
    let surv_pve = CombatSimulator::evaluate_survival_tolerance(&kb, &allin_board, None);
    assert_eq!(surv_pve.tier, SurvivalUrgencyTier::LastStandAllIn);
    assert!(surv_pve.is_pve_breather);
    assert_eq!(
        surv_pve.allowed_roll_gold_floor, 30,
        "野怪回合不扣玩家血，应允许暂保当前 30G 整十档吃最后一轮利息"
    );

    // 4. 验证消除“输球掉血即报警”噪音：单轮从 88HP -> 70HP (-18HP) 或 54HP -> 39HP (仍有 ~3 波容错) 时绝不再乱弹报警，
    //    仅当真正跌入 ≤2.2 波容错生死线（如 4-3 仅余 22HP）时才标记紧急生存状态
    let mut normal_loss_board = BoardState::default();
    normal_loss_board.stage = "3-3".into();
    normal_loss_board.level = 6;
    normal_loss_board.gold = 40;
    normal_loss_board.hp = 70;
    normal_loss_board.record_stage_hp("3-2", 88);
    normal_loss_board.record_stage_hp("3-3", 70);
    let mut sentinel = TacticalSentinel::default();
    sentinel.hp_at_last_plan = 88;
    assert!(
        sentinel
            .evaluate_triggers(&kb, &normal_loss_board, &MatchmakingTracker::default(), &[])
            .is_none(),
        "普通输球掉 18 血但血量健康(70HP)时绝不允许弹出任何掉血警报！"
    );

    let mut critical_board = BoardState::default();
    critical_board.stage = "4-3".into();
    critical_board.level = 7;
    critical_board.gold = 50;
    critical_board.hp = 22;
    critical_board.record_stage_hp("4-2", 37);
    critical_board.record_stage_hp("4-3", 22);
    let alert = sentinel
        .evaluate_triggers(&kb, &critical_board, &MatchmakingTracker::default(), &[])
        .expect("跌入 ≤2.2 波容错紧急锁血线(22HP)时应标记紧急生存状态");
    assert_eq!(alert.kind, PivotTriggerKind::LowHpSurvivalLine);
}

#[test]
fn test_pve_loot_items_orb_reward_units_live_comp_direction_and_3_2_lock_convergence() {
    let dir = project_dir();
    let kb = KnowledgeBase::load(&dir);

    // 1. 离线装备图标指纹库 & 散件两两合成与转职纹章零硬编码验证
    assert!(
        kb.item_icon_sigs.len() >= 40,
        "本地装备离线图标指纹库应成功加载基础组件、成装与赛季纹章"
    );
    let sword_img = image::open(dir.join("data/icons/items/da_component_bfsword.png"))
        .expect("本地应存在暴风大剑官方图标");
    let (matched_sword, conf_sword) = kb
        .match_item_icon_crop(&sword_img)
        .expect("暴风大剑图标应 100% 命中离线指纹");
    assert_eq!(matched_sword, "暴风大剑");
    assert!(conf_sword >= 0.85);

    for (fname, expected_cn) in [
        ("da_component_recurvebow.png", "反曲之弓"),
        ("da_component_needlesslylargerod.png", "无用大棒"),
        ("da_component_tearofthegoddess.png", "女神之泪"),
        ("da_component_chainvest.png", "锁子甲"),
        ("da_component_negatroncloak.png", "负极斗篷"),
        ("da_component_giantsbelt.png", "巨人腰带"),
        ("da_component_sparringgloves.png", "拳套"),
        ("da_component_spatula.png", "金铲铲"),
        ("da_component_fryingpan.png", "金锅锅"),
        ("da_truedamage19_emblem.png", "真实伤害纹章"),
    ] {
        let im = image::open(dir.join("data/icons/items").join(fname)).unwrap();
        let (hit_name, _) = kb.match_item_icon_crop(&im).unwrap();
        assert_eq!(hit_name, expected_cn);
    }
    let flat_empty_slot = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        36,
        36,
        image::Rgba([45, 52, 64, 255]),
    ));
    assert!(
        kb.match_item_icon_crop(&flat_empty_slot).is_none(),
        "平坦空装备槽背景绝不能产生误报"
    );

    assert_eq!(
        kb.craft_two_components("暴风大剑", "负极斗篷").as_deref(),
        Some("饮血剑")
    );
    assert_eq!(
        kb.craft_two_components("反曲之弓", "无用大棒").as_deref(),
        Some("鬼索的狂暴之刃")
    );
    assert_eq!(
        kb.craft_two_components("无用大棒", "拳套").as_deref(),
        Some("珠光护手")
    );
    assert_eq!(
        kb.emblem_trait_of_item("真实伤害纹章").as_deref(),
        Some("真实伤害")
    );
    // 验证普通装备【离子火花】绝不会被误判为【离子火花纹章】
    assert_eq!(kb.emblem_trait_of_item("离子火花"), None);
    assert!(kb.emblem_trait_of_item("离子火花纹章").is_some());

    // 2. 左侧未激活 1/N 多羁绊唯一交集反推单张野怪奖励棋子验证
    // 动态从当前赛季找一张拥有 3 个羁绊且该 3 羁绊组合在全库唯一的 3~4 费弈子，零赛季硬编码！
    let unique_3trait_champ = kb
        .champions
        .iter()
        .find(|c| {
            (3..=4).contains(&c.cost)
                && c.traits.len() == 3
                && kb
                    .champions
                    .iter()
                    .filter(|other| other.cost <= 5 && c.traits.iter().all(|t| other.traits.contains(t)))
                    .count()
                    == 1
        })
        .expect("当前赛季应存在拥有唯一 3 羁绊交集的 3~4 费弈子");

    let simulated_left_ocr = unique_3trait_champ
        .traits
        .iter()
        .map(|t| format!("1/3 {t}"))
        .collect::<Vec<_>>()
        .join("\n");
    let active_only = kb.match_active_traits_from_ocr(&simulated_left_ocr);
    let all_obs = kb.match_all_observed_traits_from_ocr(&simulated_left_ocr);
    assert!(
        active_only.is_empty() || active_only.len() < all_obs.len(),
        "未激活的 1/3 行不应全部混入已激活羁绊"
    );
    assert_eq!(all_obs.len(), 3);
    let inferred_units =
        kb.infer_unpurchased_reward_units_from_traits(&all_obs, &BTreeMap::new());
    assert_eq!(
        inferred_units,
        vec![unique_3trait_champ.name.clone()],
        "单张野怪法球奖励棋子摆上场后，通过左侧 1/N 未激活羁绊唯一交集必须精准反推出该棋子"
    );

    // 3. 1~2 阶段灵活看牌爆装实时定阵推荐：法系爆装+法系卡 vs 物理/真伤爆装+奖励卡
    let ap_carry = kb
        .champions
        .iter()
        .find(|c| c.cost == 4 && c.damage_type == "magic" && c.range >= 3)
        .expect("应存在 4 费远程法系主 C");
    let mut ap_board = BoardState::default();
    ap_board.stage = "2-1".into();
    ap_board.level = 4;
    ap_board.gold = 12;
    ap_board.item_bench = vec![
        "女神之泪".into(),
        "无用大棒".into(),
        "女神之泪".into(),
        "拳套".into(),
    ];
    ap_board.orb_reward_units = vec![ap_carry.name.clone()];
    ap_board.shop_cards = ap_carry
        .traits
        .first()
        .map(|tr| {
            kb.champions
                .iter()
                .filter(|c| c.cost <= 2 && c.traits.contains(tr))
                .take(2)
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    ap_board.pending_anvil_items = vec!["锁子甲".into(), "无用大棒".into(), "暴风大剑".into()];

    let ap_bundle = HarnessEngine::build_instant_bundle(
        &kb,
        &ap_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        ap_bundle.meta_report.comp_direction.phase,
        CompCommitmentPhase::EarlyFlexScouting,
        "2-1 普通开局应保持灵活看牌摇摆期，不提前死锁"
    );
    let ap_top1 = ap_bundle
        .meta_report
        .top_recommendations
        .first()
        .expect("应产出 Top1 推荐阵容");
    assert!(
        !ap_top1.craftable_bis.is_empty()
            && ap_bundle
                .meta_report
                .comp_direction
                .immediate_craft_instruction
                .is_some(),
        "手握眼泪+大棒+眼泪+拳套时必须输出立合核心法装公式: {:?}",
        ap_bundle.meta_report.comp_direction.immediate_craft_instruction
    );
    assert!(
        ap_bundle.meta_report.comp_direction.anvil_pick_advice.is_some(),
        "弹出锻造器时必须结合 Top1 主推路线给出选装建议"
    );

    // 4. 全赛季动态候选池 + 3-2 黄金节点自动拍板硬锁（防 3-3+ 普通刷牌左右横跳）验证
    let mut td_board = BoardState::default();
    td_board.stage = "2-7".into();
    td_board.level = 5;
    td_board.gold = 34;
    td_board.item_bench = vec![
        "暴风大剑".into(),
        "负极斗篷".into(),
        "反曲之弓".into(),
        "锁子甲".into(),
    ];
    for td_u in ["亚索", "赛娜", "艾克"] {
        if kb.get_champion(td_u).is_some() {
            td_board.orb_reward_units.push(td_u.to_string());
        }
    }
    td_board.active_traits.insert("真实伤害".into(), 3);

    let bundle_2_7 = HarnessEngine::build_instant_bundle(
        &kb,
        &td_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        bundle_2_7.meta_report.comp_direction.phase,
        CompCommitmentPhase::GoldenDecisionWindow,
        "2-7 应处于黄金收窄期，等待 3-2 海克斯后拍板"
    );
    let top_2_7_id = bundle_2_7.meta_report.top_recommendations[0].deck.id.clone();
    assert!(
        bundle_2_7.meta_report.top_recommendations[0]
            .deck
            .name_cn
            .contains("真实伤害"),
        "爆出真实伤害核心对子+饮血泰坦散件时，即使不在固定 OP.GG 前列也必须由全赛季候选池推上 Top1: {}",
        bundle_2_7.meta_report.top_recommendations[0].deck.name_cn
    );

    // 推进至 3-2 -> 自动拍板硬锁主线！
    td_board.stage = "3-2".into();
    let bundle_3_2 = HarnessEngine::build_instant_bundle(
        &kb,
        &td_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        bundle_3_2.meta_report.comp_direction.phase,
        CompCommitmentPhase::LockedMainline
    );
    let lock_msg = MetaAdvisor::apply_auto_commitment(&mut td_board, &bundle_3_2.meta_report);
    assert!(lock_msg.is_some() && td_board.base_intent.auto_committed_lock);

    // 进入 3-5，哪怕普通商店刷出 5 张完全异系的卡牌，已拍板锁定的 Top1 主线绝不乱跳！
    td_board.stage = "3-5".into();
    td_board.shop_cards = kb
        .champions
        .iter()
        .filter(|c| c.cost <= 3 && !c.traits.iter().any(|t| t == "真实伤害"))
        .take(5)
        .map(|c| c.name.clone())
        .collect();
    let bundle_3_5 = HarnessEngine::build_instant_bundle(
        &kb,
        &td_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        bundle_3_5.meta_report.top_recommendations[0].deck.id,
        top_2_7_id,
        "3-2 自动拍板硬锁后，3-5 普通商店刷出异系卡绝不能把主线冲跳！"
    );
}

#[test]
fn test_blitz_stem_translation_dual_source_fusion_and_hero_augment_compass() {
    let dir = project_dir();
    let kb = KnowledgeBase::load(&dir);

    // 1. 默认 Blitz 分段口径必须为 PLATINUM+
    assert_eq!(AppConfig::default().blitz_rank_filter, "PLATINUM+");

    // 2. Blitz 与国服跨命名习惯纯字母词干 100% 对齐 & 召唤物道具剔除验证
    assert_eq!(kb.translate_en_champion("DA_Ahri19"), "阿狸");
    assert_eq!(kb.translate_en_champion("DA_19_Ahri"), "阿狸");
    assert_eq!(kb.translate_en_champion("DA_SeraphineIndie19"), "萨勒芬妮");
    assert_eq!(kb.translate_en_champion("DA_Akali_TrueDamage19"), "阿卡丽");
    assert_eq!(
        kb.translate_en_champion("DA_OceanSong19_Maracas"),
        "",
        "海之歌沙锤等非英雄道具必须被精准过滤"
    );
    assert_eq!(kb.translate_en_item("DA_Component_RecurveBow"), "反曲之弓");
    assert_eq!(kb.translate_en_item("DA_KrakensFury"), "海妖之怒");

    // 3. 解析真实 Blitz analyzed_comps 单行 JSON 结构
    let mut tr_map = BTreeMap::new();
    tr_map.insert("da_swiftstriker19".into(), "迅击鼓手".into());
    tr_map.insert("da_oceansong19".into(), "海之歌".into());
    let aug_map = BTreeMap::new();

    let sample_blitz_row = serde_json::json!({
        "comp_id": "c_renekton_reroll",
        "stats": {
            "avg_placement": 3.88,
            "nb_games": 1850,
            "pick_rate": 0.021,
            "tier": 1,
            "top_1_percent": 0.165,
            "top_4_percent": 0.612
        },
        "traits": [
            {"tier": 2, "pick_rate": 0.95, "trait_api_name": "DA_Swiftstriker19"},
            {"tier": 1, "pick_rate": 0.90, "trait_api_name": "DA_OceanSong19"}
        ],
        "carry_units": ["DA_Renekton19", "DA_Ashe19"],
        "augments": ["DA_Renekton19_HeroAugment"],
        "tags": ["roll_6"],
        "strategy": {
            "level_stage": {"6": "3.2", "7": "5.1"},
            "level_rolling_gold": {"6": 59, "7": 19}
        },
        "carousel_priority": [
            "DA_Component_RecurveBow",
            "DA_Component_SparringGloves",
            "DA_Component_BFSword"
        ],
        "play_conditions": [
            {
                "type": "unit",
                "name": "DA_Renekton19",
                "unit_star_level": 3,
                "avg_placement": 3.42,
                "avg_placement_improvement": 2.12
            }
        ],
        "variations": {
            "early": [{
                "units": [
                    {"name": "DA_Ashe19"},
                    {"name": "DA_Jax19"},
                    {"name": "DA_OceanSong19_Maracas"},
                    {"name": "DA_Renekton19"}
                ]
            }]
        },
        "units_positions": [
            {"board_position": 21, "unit_api_name": "DA_Ashe19"},
            {"board_position": 3, "unit_api_name": "DA_Renekton19"}
        ],
        "units": [
            {"name": "DA_OceanSong19_Maracas", "core": false, "items": [], "star_level": 1.0},
            {"name": "DA_Renekton19", "core": true, "items": ["DA_Bloodthirster", "DA_SteraksGage"], "star_level": 3.0},
            {"name": "DA_Ashe19", "core": true, "items": ["DA_GuinsoosRageblade", "DA_LastWhisper"], "star_level": 3.0},
            {"name": "DA_Jax19", "core": false, "items": [], "star_level": 2.0},
            {"name": "DA_Bard19", "core": false, "items": [], "star_level": 2.0},
            {"name": "DA_Galio19", "core": false, "items": [], "star_level": 2.0}
        ]
    });

    let parsed_hero_deck =
        AutoSyncEngine::parse_single_blitz_comp_row(&sample_blitz_row, &kb, &tr_map, &aug_map)
            .expect("Blitz 阵容行应成功解析");
    assert_eq!(parsed_hero_deck.source, "Blitz");
    assert!(
        !parsed_hero_deck
            .final_units
            .iter()
            .any(|u| u.en_key.contains("Maracas")),
        "最终阵容绝不能混入沙锤道具"
    );
    assert_eq!(
        parsed_hero_deck.carousel_priority,
        vec!["反曲之弓", "拳套", "暴风大剑"]
    );
    assert!(
        parsed_hero_deck
            .playstyle_tags
            .iter()
            .any(|t| t == "6级慢D追三")
    );
    assert!(
        parsed_hero_deck
            .play_condition_hint
            .contains("3★")
    );

    // 4. OP.GG + Blitz 同核融合 vs 独有专属强化保留验证
    let base_opgg = kb.opgg_raw_decks.first().cloned().unwrap_or_else(|| OpggMetaDeck {
        id: "opgg_jhin".into(),
        name_cn: "古典乐 烬".into(),
        op_tier: "OP".into(),
        avg_placement: 3.90,
        full_cap_avg_placement: 2.60,
        win_rate_pct: 18.0,
        top4_rate_pct: 60.0,
        pick_rate_pct: 5.0,
        total_matches: 10000,
        team_code: "02345".into(),
        early_units: vec![],
        middle_units: vec![],
        final_units: vec![
            OpggUnitBuild {
                name: "烬".into(),
                en_key: "DA_Jhin19".into(),
                tier: 2,
                is_core: true,
                items: vec!["无尽之刃".into()],
                row: 4,
                col: 1,
            },
            OpggUnitBuild {
                name: "锤石".into(),
                en_key: "DA_Thresh19".into(),
                tier: 2,
                is_core: true,
                items: vec!["狂徒铠甲".into()],
                row: 1,
                col: 4,
            },
        ],
        source: "OP.GG".into(),
        carousel_priority: vec![],
        anchor_augments: vec![],
        playstyle_tags: vec![],
        key_level_stages: BTreeMap::new(),
        play_condition_hint: String::new(),
    });

    let mut same_core_blitz = base_opgg.clone();
    same_core_blitz.id = "blitz_same_core".into();
    same_core_blitz.source = "Blitz".into();
    same_core_blitz.carousel_priority = vec!["暴风大剑".into(), "拳套".into()];
    same_core_blitz.play_condition_hint = "胜负手: 2★烬".into();

    let fused = KnowledgeBase::merge_opgg_and_blitz_decks(
        &[base_opgg.clone()],
        &[same_core_blitz, parsed_hero_deck.clone()],
    );
    assert_eq!(
        fused.len(),
        2,
        "同核阵容应合并为 1 套双源认证，独有英雄专属强化阵应独立保留为第 2 套"
    );
    assert!(
        fused.iter().any(|d| d.source == "OP.GG+Blitz" && !d.carousel_priority.is_empty()),
        "双源同核融合后必须标为 OP.GG+Blitz 并继承 Blitz 刚需散件优先级"
    );
    assert!(
        fused.iter().any(|d| d.source == "Blitz" && d.id == parsed_hero_deck.id),
        "Blitz 独有专属强化赌狗阵必须保留在融合池中"
    );

    // 5. 验证预置加载后双擎融合池已包含 Blitz 全量阵容，且 2-1 专属强化能精准驱动实时定阵提前锁阵
    if !kb.blitz_raw_decks.is_empty() {
        assert!(
            kb.opgg_decks.len() > kb.opgg_raw_decks.len(),
            "双擎融合池容量 ({}) 应显著大于单 OP.GG 列表 ({})",
            kb.opgg_decks.len(),
            kb.opgg_raw_decks.len()
        );
    }
    let mut custom_kb = kb.clone();
    custom_kb.opgg_decks = fused;
    let mut hero_board = BoardState::default();
    hero_board.stage = "2-1".into();
    hero_board.level = 4;
    hero_board.gold = 10;
    hero_board.item_bench = vec!["反曲之弓".into()];
    if let Some(anc) = parsed_hero_deck.anchor_augments.first() {
        hero_board.active_augments.push(anc.clone());
    }
    for u in parsed_hero_deck.final_units.iter().take(2) {
        hero_board.orb_reward_units.push(u.name.clone());
    }
    let hero_bundle = HarnessEngine::build_instant_bundle(
        &custom_kb,
        &hero_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        hero_bundle.meta_report.top_recommendations[0].deck.id,
        parsed_hero_deck.id,
        "2-1 拿到 Blitz 英雄专属强化与刚需散件时，实时定阵罗盘必须将该专属赌狗阵置顶为 Top1"
    );
    assert_eq!(
        hero_bundle.meta_report.comp_direction.phase,
        CompCommitmentPhase::LockedMainline,
        "2-1 选定专属英雄强化后应直接提前完成主线拍板硬锁"
    );
}

#[test]
fn test_high_dpi_narrow_window_close_hit_and_overlay_flow_layout() {
    use crate::app::TftHarnessApp;
    use crate::sentinel::{PivotAlert, PivotTriggerKind};
    use crate::state::{BoardCellZone, UnitInstance};
    use cpui::{App, Context, Offscreen, Theme, Ui};

    struct OverlayHarness(TftHarnessApp);
    impl App for OverlayHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.render_overlay_for_test(ui);
        }
    }

    let mut app = TftHarnessApp::new(project_dir());
    app.in_game_detected = true;
    app.has_active_playbook = true;
    app.overlay_locked = false;
    app.overlay_collapsed = false;
    app.board.stage = "3-2".into();
    app.board.level = 6;
    app.board.gold = 34;
    app.board.hp = 26;
    app.board.streak_count = -4;
    app.board.active_xp_encounters = vec!["janna_tailwind".into()];
    app.board.item_bench = vec![
        "暴风大剑".into(),
        "反曲之弓".into(),
        "无用大棒".into(),
        "女神之泪".into(),
        "锁子甲".into(),
        "负极斗篷".into(),
        "巨人腰带".into(),
        "拳套".into(),
        "金铲铲".into(),
        "暴风大剑".into(),
    ];
    app.board.orb_reward_units = vec!["亚索".into(), "赛娜".into(), "艾克".into()];
    app.board.ally_units.push(UnitInstance {
        name: "亚索".into(),
        star: 2,
        items: vec!["饮血剑".into(), "泰坦的坚决".into()],
        zone: BoardCellZone::FrontCenter,
        is_designated_carry: true,
    });
    app.board.shop_cards = vec![
        "亚索".into(),
        "阿卡丽".into(),
        "凯南".into(),
        "奇亚娜".into(),
        "赛娜".into(),
    ];
    app.recompute_local(None);
    assert!(
        !app.meta_report.comp_direction.headline.contains('⇄'),
        "定阵罗盘标题不应再包含易引起 Windows 回退字体行高异常的生僻符号 ⇄"
    );

    app.sentinel.active_alert = Some(PivotAlert {
        kind: PivotTriggerKind::OpponentThreeStarDenial,
        stage_tag: "3-2".into(),
        title: "高危追三告警：对手【暴躁河蟹】已持有 7 张四费【阿卡丽】接近三星绝杀阈值".into(),
        detail: "建议立即在商店顺手卡住 2 张【阿卡丽】阻断其追三概率，同时保持本方前排反甲站位对位切入点。".into(),
    });
    app.ai_stream_text =
        "【3-2 拍板与锁血多回合规划】当前饮血泰坦契合度拉满，建议立即D出全员二星锁血，4-1再拉7补齐羁绊闭环。".into();

    // 1. 最严苛的 960x620 @ 150% (1.5x) DPI 最窄主窗口下，遍历渲染全部 6 个 Tab 验证无溢出崩溃
    let mut main_target = Offscreen::new(960.0, 620.0, 1.5).expect("应创建 960x620@1.5x 离屏画布");
    let mut main_ctx = Context::new(Theme::dark());
    for tab_idx in 0..6 {
        app.active_tab = tab_idx;
        let out = main_ctx.frame(&mut main_target, &mut app);
        assert!(out.drawn || tab_idx > 0);
    }
    let main_snap = main_target.snapshot();
    assert_eq!((main_snap.width, main_snap.height), (1440, 930));

    // 2. 在 960px 最窄主窗口的右上角关闭按钮区域 (x = 960 - 18 = 942, y = 21) 模拟真实鼠标点击
    // 若顶栏发生任何横向溢出或被边缘抢夺，该坐标将无法命中关闭按钮！
    assert!(!app.quit_requested);
    main_ctx.input.pointer = Some((942.0, 21.0));
    main_ctx.input.pressed = true;
    main_ctx.input.down = true;
    main_ctx.frame(&mut main_target, &mut app);

    main_ctx.input.pointer = Some((942.0, 21.0));
    main_ctx.input.released = true;
    main_ctx.input.down = false;
    main_ctx.frame(&mut main_target, &mut app);

    assert!(
        app.quit_requested,
        "960px 最窄窗口 @ 150% DPI 下点击右上角边缘 (942, 21) 必须 100% 精准命中【关闭】按钮并置位 quit_requested"
    );

    // 3. 在 512x680 @ 150% DPI 矮屏高缩放悬浮窗下满载渲染全部动态胶囊、长阵容名、10散件与警报横幅
    let mut ov_target = Offscreen::new(512.0, 680.0, 1.5).expect("应创建 512x680@1.5x 悬浮窗离屏画布");
    let mut ov_ctx = Context::new(Theme::dark());
    let mut ov_harness = OverlayHarness(app);
    let ov_out = ov_ctx.frame(&mut ov_target, &mut ov_harness);
    assert!(ov_out.drawn);
    let ov_snap = ov_target.snapshot();
    assert_eq!((ov_snap.width, ov_snap.height), (768, 1020));
}

#[test]
fn test_auto_encounter_under_card_purchase_winloss_econ_quality_gate_and_augment_advisor() {
    use crate::app::TftHarnessApp;
    use crate::economy::StreakScenario;
    use crate::meta_advisor::{AugmentPickVerdict, QualityGateState};
    use crate::state::{BoardCellZone, UnitInstance};
    use crate::vision::VisionPipeline;
    use cpui::{App, Context, Offscreen, Theme, Ui};

    struct OverlayHarness(TftHarnessApp);
    impl App for OverlayHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.render_overlay_for_test(ui);
        }
    }

    let kb = KnowledgeBase::load_season(&project_dir(), "2026.S19");

    // 1. 验证玩家在商店花钱买牌导致 gold < prev_gold 时，跨单回合 +4XP 仍能通过模 4 不变量 100% 自动点亮风女奇遇，且通用战力海克斯选完自动归档！
    assert_eq!(
        kb.match_augments_from_ocr_text("强化选择 高级贷款+ 飞升"),
        vec!["高级贷款+".to_string(), "飞升".to_string()],
        "海克斯长名称『高级贷款+』必须优先于短名称『高级贷款』被完整提取"
    );

    let mut auto_b = BoardState::default();
    auto_b.stage = "2-2".into();
    auto_b.level = 4;
    auto_b.gold = 9; // 上回合 12G，本轮花钱买了棋子导致金币反而下降 (9 < 12)！
    auto_b.xp_to_next_level_gold = 6; // 上回合差 10XP -> 本轮差 6XP，跨单回合涨了 4XP
    auto_b.pending_augment_choices = vec!["高级贷款+".into(), "飞升".into()];

    VisionPipeline::infer_screen_economy_deltas(
        &kb,
        &mut auto_b,
        "2-1",
        4,
        10,
        12,
        &BTreeMap::new(),
        &[], // 三选一弹窗已关闭，且金币未暴涨 -> 应自动筛除高级贷款+，归档战力强化《飞升》！
    );
    assert!(
        auto_b.active_xp_encounters.contains(&"janna_tailwind".to_string()),
        "即使买牌导致 gold < prev_gold，跨单回合涨 4XP 也必须自动识别出风女奇遇！"
    );
    assert!(
        auto_b.active_augments.contains(&"飞升".to_string()),
        "通用战力海克斯《飞升》选定关闭后必须被全自动归档，绝不漏记！"
    );

    // 2. 验证场面战力胜负直接决定经济曲线与升级余钱（同一 3-1 26G 0连开局：强势二星带装场面 vs 一星脆皮挨打场面）
    let mut strong_b = BoardState::default();
    strong_b.stage = "3-1".into();
    strong_b.level = 6;
    strong_b.gold = 26;
    strong_b.hp = 96;
    strong_b.hp_history = vec![("2-5".into(), 96), ("2-6".into(), 96)];
    strong_b.active_traits.insert("真实伤害".into(), 4);
    strong_b.active_traits.insert("护卫".into(), 2);
    strong_b.ally_units = vec![
        UnitInstance {
            name: "亚索".into(),
            star: 2,
            items: vec!["饮血剑".into(), "泰坦的坚决".into()],
            zone: BoardCellZone::FrontCenter,
            is_designated_carry: true,
        },
        UnitInstance {
            name: "艾克".into(),
            star: 2,
            items: vec!["日炎斗篷".into(), "狂徒铠甲".into()],
            zone: BoardCellZone::FrontLeft,
            is_designated_carry: false,
        },
        UnitInstance {
            name: "赛娜".into(),
            star: 2,
            items: vec!["最后的轻语".into()],
            zone: BoardCellZone::BackRight,
            is_designated_carry: false,
        },
    ];

    let mut weak_b = BoardState::default();
    weak_b.stage = "3-1".into();
    weak_b.level = 5;
    weak_b.gold = 26;
    weak_b.hp = 74;
    weak_b.hp_history = vec![("2-5".into(), 88), ("2-6".into(), 74)];
    weak_b.ally_units = vec![UnitInstance::new("凯南", 1, BoardCellZone::FrontCenter)];

    let econ_strong = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &strong_b,
        StreakScenario::CurrentMomentum,
        30,
    );
    let econ_weak = EconomyEngine::evaluate_realtime_economy_timeline(
        &kb,
        &weak_b,
        StreakScenario::CurrentMomentum,
        30,
    );
    assert!(
        econ_strong.board_win_prob_pct >= 62.0 && econ_weak.board_win_prob_pct <= 40.0,
        "场面战力评估必须拉开显著胜率差距: 强势={:.1}% vs 弱势={:.1}%",
        econ_strong.board_win_prob_pct,
        econ_weak.board_win_prob_pct
    );
    let strong_3_5_g = econ_strong
        .rows
        .iter()
        .find(|r| r.stage == "3-5")
        .map(|r| r.natural_gold)
        .unwrap_or(0);
    let weak_3_5_g = econ_weak
        .rows
        .iter()
        .find(|r| r.stage == "3-5")
        .map(|r| r.natural_gold)
        .unwrap_or(0);
    assert!(
        strong_3_5_g > weak_3_5_g,
        "0连开局下强势场面靠连胜+1G胜场金应在 3-5 积累更高存款: 强={strong_3_5_g}G vs 弱={weak_3_5_g}G"
    );

    // 3. 验证【锁血质量停手标尺】：4-2 Lv.8 1★主C时要求继续搜牌 -> 升为 2★主C+2★前排稳血后立刻切换为 🟢 停手存钱上 Lv.9！
    let mut roll_b = BoardState::default();
    roll_b.stage = "4-2".into();
    roll_b.level = 8;
    roll_b.gold = 28;
    roll_b.hp = 62;
    roll_b.base_intent.target_trait = Some("真实伤害".into());
    roll_b.base_intent.target_carry = Some("亚索".into());
    roll_b.base_intent.user_explicit = true;
    roll_b.ally_units = vec![
        UnitInstance {
            name: "亚索".into(),
            star: 1,
            items: vec!["饮血剑".into()],
            zone: BoardCellZone::FrontCenter,
            is_designated_carry: true,
        },
        UnitInstance::new("凯南", 1, BoardCellZone::FrontLeft),
    ];
    let unstabilized = HarnessEngine::build_instant_bundle(
        &kb,
        &roll_b,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        unstabilized.meta_report.quality_gate.state,
        QualityGateState::KeepRollingNow,
        "4-2 Lv.8 主C与前排仅 1★ 时，锁血标尺必须亮红灯提示继续搜牌！"
    );

    roll_b.active_traits.insert("真实伤害".into(), 6);
    roll_b.active_traits.insert("护卫".into(), 2);
    roll_b.hp_history = vec![("3-6".into(), 62), ("4-1".into(), 62)];
    roll_b.ally_units = vec![
        UnitInstance {
            name: "亚索".into(),
            star: 2,
            items: vec!["饮血剑".into(), "泰坦的坚决".into(), "斯特拉克的挑战护手".into()],
            zone: BoardCellZone::FrontCenter,
            is_designated_carry: true,
        },
        UnitInstance {
            name: "艾克".into(),
            star: 2,
            items: vec!["狂徒铠甲".into(), "日炎斗篷".into()],
            zone: BoardCellZone::FrontLeft,
            is_designated_carry: false,
        },
        UnitInstance {
            name: "锤石".into(),
            star: 2,
            items: vec!["石像鬼石板甲".into()],
            zone: BoardCellZone::FrontRight,
            is_designated_carry: false,
        },
        UnitInstance {
            name: "阿卡丽".into(),
            star: 2,
            items: vec!["正义之手".into()],
            zone: BoardCellZone::BackRight,
            is_designated_carry: false,
        },
    ];
    let stabilized = HarnessEngine::build_instant_bundle(
        &kb,
        &roll_b,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    assert_eq!(
        stabilized.meta_report.quality_gate.state,
        QualityGateState::StopRollingGoNextLevel,
        "2★主C+2★前排成型且胜率稳血后，标尺必须立即亮绿灯提示停止按D、存钱上 Lv.9！实际: {:?}",
        stabilized.meta_report.quality_gate
    );

    // 4. 验证【海克斯三选一参谋】：2-1 已拿纯经济《对冲基金》后，3-2 必须置顶战力《飞升》并将纯经济《高级贷款》标为避坑！
    let mut aug_b = roll_b.clone();
    aug_b.stage = "3-2".into();
    aug_b.level = 6;
    aug_b.hp = 58;
    aug_b.active_augments = vec!["对冲基金".into()];
    aug_b.pending_augment_choices = vec!["高级贷款".into(), "飞升".into()];
    let aug_bundle = HarnessEngine::build_instant_bundle(
        &kb,
        &aug_b,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    let adv = &aug_bundle.meta_report.augment_advisor;
    assert!(adv.is_active);
    assert_eq!(
        adv.options[0].name, "飞升",
        "2-1 已拿经济且 3-2 血量承压时，必须首选战力符文《飞升》"
    );
    assert_eq!(adv.options[0].verdict, AugmentPickVerdict::TopPick);
    assert!(
        adv.options
            .iter()
            .any(|o| o.name == "高级贷款" && o.verdict == AugmentPickVerdict::AvoidTrap),
        "3-2 连拿纯经济必须触发防暴毙避坑提示"
    );

    // 5. 验证新版四卡片 + 动态置顶海克斯三选一弹窗在 512x760 @ 150% DPI 下的完整离屏渲染
    let mut ui_app = TftHarnessApp::new(project_dir());
    ui_app.board = aug_b;
    ui_app.in_game_detected = true;
    ui_app.has_active_playbook = true;
    ui_app.recompute_local(None);
    let mut ov_target = Offscreen::new(512.0, 760.0, 1.5).expect("应创建悬浮窗离屏画布");
    let mut ov_ctx = Context::new(Theme::dark());
    let mut ov_h = OverlayHarness(ui_app);
    let out = ov_ctx.frame(&mut ov_target, &mut ov_h);
    assert!(out.drawn);
}

#[test]
fn test_pi_minimal_agent_zero_hardcoding_power_scorer_and_video_replay() {
    use crate::app::TftHarnessApp;
    use crate::combat_sim::CombatSimulator;
    use crate::pi_agent::{
        MatchSession, PiAgentTrigger, PiToolContext, execute_pi_tool,
        ingest_user_chat_into_board, parse_llm_text_into_decision, pi_tool_schemas,
        synthesize_local_pi_decision,
    };
    use crate::self_learner::{CalibratedPowerWeights, SelfLearner};
    use crate::state::{BoardCellZone, UnitInstance};
    use crate::video_replay::VideoReplayHarness;
    use crate::vision::{parse_stage_str, resolve_self_hp_from_sidebar};
    use cpui::{App, Context, Offscreen, Theme, Ui};
    use image::{DynamicImage, Rgba, RgbaImage};

    struct OverlayHarness(TftHarnessApp);
    impl App for OverlayHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.render_overlay_for_test(ui);
        }
    }

    let dir = project_dir();
    let kb = KnowledgeBase::load_season(&dir, "2026.S19");

    // 1. 阶段号 WinRT 中文 OCR 容错（汉字 '一' U+4E00、字母近似与空格）与右侧血量栏本人突出框定位验证
    assert_eq!(parse_stage_str("阶段 2一3"), Some("2-3".to_string()));
    assert_eq!(parse_stage_str("Z一3"), Some("2-3".to_string()));
    assert_eq!(parse_stage_str("3 - 2"), Some("3-2".to_string()));
    assert_eq!(parse_stage_str("4 1"), Some("4-1".to_string()));
    assert_eq!(parse_stage_str("一-4"), Some("1-4".to_string()));

    // 合成右侧 8 人血量栏：第 1 行 (y=18) 榜首 98HP 左侧暗色；第 4 行 (y=95) 玩家本人 74HP 向左突出金色亮框
    let mut sidebar_img = RgbaImage::from_pixel(100, 220, Rgba([16, 20, 30, 255]));
    for y in 86..104 {
        for x in 0..24 {
            sidebar_img.put_pixel(x, y, Rgba([245, 198, 72, 255]));
        }
    }
    let ocr_rows = vec![
        (18.0f32, "河蟹A 98".to_string()),
        (55.0f32, "河蟹B 86".to_string()),
        (95.0f32, "我方玩家 74".to_string()),
        (140.0f32, "河蟹D 60".to_string()),
    ];
    let self_hp =
        resolve_self_hp_from_sidebar(&sidebar_img, &ocr_rows, Some(98), 78, "3-1", "3-2");
    assert_eq!(
        self_hp,
        Some(74),
        "右侧血量栏必须精准提取向左突出高亮框的玩家自身血量(74)，绝不误读榜首(98)"
    );

    // 2. 验证消除 OP.GG 1 费多三星赌狗阵幸存者偏差(2.39均名)霸榜：
    // 2-3 场上摆了 3 真实伤害 + 2 护卫（0 张贾克斯/艾希，无赌狗强化），Top1 必须是真实伤害而非护卫贾克斯！
    let mut board_2_3 = BoardState::default();
    board_2_3.stage = "2-3".into();
    board_2_3.level = 5;
    board_2_3.gold = 18;
    board_2_3.hp = 94;
    board_2_3.active_traits.insert("真实伤害".into(), 3);
    board_2_3.active_traits.insert("护卫".into(), 2);
    let bundle_2_3 = HarnessEngine::build_instant_bundle(
        &kb,
        &board_2_3,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    let top1_name = &bundle_2_3.meta_report.top_recommendations[0].deck.name_cn;
    assert!(
        top1_name.contains("真实伤害"),
        "2-3 场上 3 真实伤害 + 2 护卫且 0 张贾克斯时，Top1 必须顺应真实主羁绊推荐真实伤害而非幸存者偏差赌狗阵！实际: {top1_name}"
    );

    // 3. 零硬编码客观战力评分器单调性 & 胜负样本在线梯度自校准验证
    let def_w = CalibratedPowerWeights::default();
    let sample_front = kb
        .champions
        .iter()
        .find(|c| c.cost == 4 && c.range <= 2)
        .unwrap()
        .name
        .clone();
    let sample_back = kb
        .champions
        .iter()
        .find(|c| c.cost == 4 && c.range >= 3)
        .unwrap()
        .name
        .clone();

    let u_weak = vec![
        UnitInstance::new(&sample_front, 1, BoardCellZone::FrontCenter),
        UnitInstance::new(&sample_back, 1, BoardCellZone::BackCenter),
    ];
    let u_mid = vec![
        UnitInstance::new(&sample_front, 2, BoardCellZone::FrontCenter),
        UnitInstance::new(&sample_back, 2, BoardCellZone::BackCenter),
    ];
    let mut u_strong = u_mid.clone();
    u_strong[0].items = vec!["狂徒铠甲".into(), "石像鬼石板甲".into()];
    u_strong[1].items = vec!["无尽之刃".into(), "最后的轻语".into()];

    let s_weak =
        CombatSimulator::score_board_power(&kb, &u_weak, &BTreeMap::new(), &[], None, 4, &def_w);
    let s_mid =
        CombatSimulator::score_board_power(&kb, &u_mid, &BTreeMap::new(), &[], None, 4, &def_w);
    let s_strong = CombatSimulator::score_board_power(
        &kb,
        &u_strong,
        &board_2_3.active_traits,
        &[],
        None,
        5,
        &def_w,
    );
    assert!(
        s_strong.total_score > s_mid.total_score && s_mid.total_score > s_weak.total_score,
        "客观战力评分必须严格满足单调性: 带装2★({:.1}) > 白板2★({:.1}) > 白板1★({:.1})",
        s_strong.total_score,
        s_mid.total_score,
        s_weak.total_score
    );

    // 验证右侧开 8 人血量栏导致 ally_units 为空时，score_ally_board 依然能从已购卡+羁绊+装备席算出准确战力
    let ally_fallback_p = CombatSimulator::score_ally_board(&kb, &board_2_3, &def_w);
    assert!(
        ally_fallback_p.total_score >= 15.0,
        "右侧开血量栏时我方战力分不能为 0: {:.1}",
        ally_fallback_p.total_score
    );

    // 临时沙盒校准权重持久化验证
    let tmp_learn_dir = std::env::temp_dir().join("tft_harness_pi_power_cal_test");
    let _ = fs::remove_dir_all(&tmp_learn_dir);
    fs::create_dir_all(tmp_learn_dir.join("data/seasons/2026.S19/static")).unwrap();
    let mut learner = SelfLearner::load_for_season(&tmp_learn_dir, "2026.S19");
    for _ in 0..4 {
        learner.calibrate_from_combat_outcome(&tmp_learn_dir, &s_strong, &s_weak, true, 0);
    }
    assert_eq!(learner.power_weights().samples_calibrated, 4);
    assert!(learner.power_weights().win_pred_accuracy >= 99.0);
    assert!(
        tmp_learn_dir
            .join("data/seasons/2026.S19/static/power_weights.json")
            .exists(),
        "在线梯度校准后必须持久化赛季 power_weights.json"
    );

    // 4. Pi 极简 Agent 4 个零硬编码工具 + 自然语言提取动态羁绊/高费解锁 + 8级同装4费过渡 + 卖散牌凑整十利息
    assert_eq!(pi_tool_schemas().len(), 4);

    let mut high_board = BoardState::default();
    high_board.stage = "4-1".into();
    high_board.level = 8;
    high_board.gold = 28; // 差 2G 凑 30G 整十利息
    high_board.hp = 64;
    high_board.item_bench = vec!["无尽之刃".into(), "最后的轻语".into()];
    // 放一张与目标体系无关的 2 费非核心散牌在备战席用于测试凑整十卖牌提示
    if let Some(filler_2c) = kb.champions.iter().find(|c| c.cost == 2) {
        high_board.bench_units.push(filler_2c.name.clone());
    }

    // 动态从当前赛季配置取首个动态随机羁绊名与高费解锁卡名（测试代码本身也保持跨赛季数据驱动！）
    if let Some((dyn_name, _)) = kb.season_rules.dynamic_roster_traits.iter().next() {
        let sample_members: Vec<String> = kb
            .champions
            .iter()
            .filter(|c| c.cost <= 3)
            .take(4)
            .map(|c| c.name.clone())
            .collect();
        let chat_msg = format!(
            "这把本局{}是 {}",
            dyn_name,
            sample_members.join(" ")
        );
        let notes = ingest_user_chat_into_board(&kb, &mut high_board, &chat_msg);
        assert!(!notes.is_empty());
        assert!(
            high_board
                .match_dynamic_traits
                .get(dyn_name)
                .is_some_and(|m| m.len() >= 4),
            "自然语言对话输入动态羁绊成员后必须自动写入 match_dynamic_traits"
        );
    }
    if let Some((unlock_hero, _)) = kb.season_rules.seven_cost_unlocks.iter().next() {
        let notes = ingest_user_chat_into_board(
            &kb,
            &mut high_board,
            &format!("我开局想解锁{unlock_hero}"),
        );
        assert!(!notes.is_empty());
        assert_eq!(
            high_board.base_intent.target_carry.as_deref(),
            Some(unlock_hero.as_str())
        );
    }

    let mut tracker = MatchmakingTracker::default();
    let mut opp_cnts = BTreeMap::new();
    opp_cnts.insert(sample_front.clone(), 3);
    opp_cnts.insert(sample_back.clone(), 3);
    tracker.upsert_opponent_observation(&kb, Some("强敌河蟹"), "4-1", &u_strong, &opp_cnts, true);
    assert!(
        tracker.observed_opponent_power_stats().is_some(),
        "看过对手后必须自动生成对手客观战力分排名统计"
    );

    let high_bundle = HarnessEngine::build_instant_bundle(
        &kb,
        &high_board,
        &ScoutLedger::default(),
        &tracker,
        &BTreeMap::new(),
        None,
        None,
    );
    let pw = learner.power_weights();
    let tool_ctx = PiToolContext {
        kb: &kb,
        board: &high_board,
        ledger: &ScoutLedger::default(),
        matchmaking: &tracker,
        meta_report: &high_bundle.meta_report,
        power_weights: &pw,
    };

    for (tname, targs) in [
        ("eval_power_and_econ", "{}"),
        ("query_meta_comps", "{}"),
        ("query_season_data", r#"{"keywords":[]}"#),
        ("solve_trait_graph", r#"{"target_level":9,"min_non_unique_traits":9}"#),
    ] {
        let out_json = execute_pi_tool(&tool_ctx, tname, targs);
        let parsed: serde_json::Value =
            serde_json::from_str(&out_json).expect("Pi 原子工具必须输出合法 JSON");
        assert!(parsed.get("error").is_none());
    }

    let dec = synthesize_local_pi_decision(&tool_ctx, &PiAgentTrigger::NewRound("4-1".into()), &[]);
    assert!(
        dec.line_direction.contains("4费") && dec.line_direction.contains("稳血"),
        "冲高费目标在 Lv.8 战力不足时，【方向】必须推荐同装备系 4 费打工核心过渡防暴毙: {}",
        dec.line_direction
    );
    assert!(
        dec.line_sell.contains("30G"),
        "28G 且备战席有 2 费非核心散牌时，【卖牌】必须精确提示卖散牌凑 30G 整十利息: {}",
        dec.line_sell
    );

    // 验证 LLM 输出 4 行格式解析器
    let parsed_dec = parse_llm_text_into_decision(
        &dec,
        "【答复】先用四费物理卡锁血\n【方向】8级用同装4费过渡\n【留/买】顺手留低费桥梁\n【卖牌】卖杂牌凑30G\n【节奏】下探30G搜二星稳血再上9",
    );
    assert_eq!(parsed_dec.chat_reply.as_deref(), Some("先用四费物理卡锁血"));
    assert_eq!(parsed_dec.line_tempo, "下探30G搜二星稳血再上9");

    // 5. 跨赛季零硬编码隔离校验：切换到怀旧赛季 Revival.Standard 时绝不出现 S19 专有动态羁绊名
    let rev_kb = KnowledgeBase::load_season(&dir, "Revival.Standard");
    let rev_board = BoardState::default();
    let rev_bundle = HarnessEngine::build_instant_bundle(
        &rev_kb,
        &rev_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    let rev_ctx = PiToolContext {
        kb: &rev_kb,
        board: &rev_board,
        ledger: &ScoutLedger::default(),
        matchmaking: &MatchmakingTracker::default(),
        meta_report: &rev_bundle.meta_report,
        power_weights: &def_w,
    };
    let rev_graph = execute_pi_tool(&rev_ctx, "solve_trait_graph", "{}");
    assert!(
        !rev_graph.contains("合奏") && !rev_graph.contains("史密奇"),
        "怀旧赛季下通用图论工具绝不能出现 S19 硬编码残留: {rev_graph}"
    );

    // 6. MatchSession 本局会话超 12 条自动折叠压缩验证
    let mut sess = MatchSession::new("2026.S19");
    for idx in 1..=8 {
        sess.append_turn(
            &tmp_learn_dir,
            &format!("2-{idx}"),
            &format!("[玩家对话] 回合 {idx} 状态"),
            "【方向】主玩过渡\n【节奏】卡50G拉人口",
            Some("现在怎么走"),
            Some("卡息拉级"),
        );
    }
    assert!(
        sess.entries.len() <= 12,
        "会话记录超过 12 条时必须自动折叠压缩早期历史防窗口膨胀，实际: {}",
        sess.entries.len()
    );
    assert!(sess.entries[0].content.contains("早期回合压缩摘要"));

    // 7. VideoReplayHarness 帧序列离线回放管道 & 极简悬浮窗 Alt+Q 即发即退焦点测试
    let blank_frames = vec![
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(1280, 720, Rgba([20, 28, 44, 255]))),
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(1280, 720, Rgba([24, 34, 52, 255]))),
    ];
    let replay_rep =
        VideoReplayHarness::replay_images_and_learn(&tmp_learn_dir, &kb, &mut learner, &blank_frames);
    assert_eq!(replay_rep.total_frames_scanned, 2);

    let mut app = TftHarnessApp::new(dir);
    assert!(
        app.capture_running
            .load(std::sync::atomic::Ordering::Relaxed),
        "应用启动后必须默认开启后台静默监控"
    );
    app.overlay_locked = true;
    app.open_floating_question_box();
    assert!(app.question_box_open && !app.overlay_locked);
    app.submit_question_and_restore_lock("当前该卖哪张卡吃利息？".into());
    assert!(
        !app.question_box_open
            && app.overlay_locked
            && app.restore_overlay_click_through_pending,
        "Alt+Q 对话提交瞬间必须自动收起输入框、恢复穿透锁并置位焦点归还标志，绝不吞游戏 D/F 键！"
    );

    let mut ov_target = Offscreen::new(448.0, 320.0, 1.5).expect("应创建极简瘦身悬浮窗离屏画布");
    let mut ov_ctx = Context::new(Theme::dark());
    let mut ov_h = OverlayHarness(app);
    assert!(ov_ctx.frame(&mut ov_target, &mut ov_h).drawn);

    let _ = fs::remove_dir_all(&tmp_learn_dir);
}

#[test]
fn test_720p_sprite_zncc_lanchester_damage_and_match_context_anti_flipflop() {
    use crate::combat_sim::CombatSimulator;
    use crate::llm::LlmClient;
    use crate::meta_advisor::MetaAdvisor;
    use crate::pi_agent::{PiAgentTrigger, PiToolContext, execute_pi_tool, pi_tool_schemas};
    use crate::self_learner::CalibratedPowerWeights;
    use crate::state::{BoardCellZone, UnitInstance};
    use crate::vision::{ROI_BENCH_SLOTS, VisionPipeline};
    use image::{DynamicImage, Rgba, RgbaImage};
    use serde_json::json;

    let dir = project_dir();
    let kb = KnowledgeBase::load_season(&dir, "2026.S19");
    assert!(
        kb.sprite_templates.len() >= 90,
        "2026.S19 应自动加载离线预置的全套 >=90 张静态俯视造型模板，实际: {}",
        kb.sprite_templates.len()
    );
    assert!(
        kb.hero_tasks.len() >= 30 && kb.prismatic_tasks.len() >= 5,
        "应成功加载腾讯官方 32 名英雄解锁任务与 5 大棱彩羁绊任务"
    );

    // ==================== 1. 验证 1280×720 静态模板仓 ZNCC 识别（含不同地板底色、备战席未上场野怪掉卡与 *_ingame.png 优先权） ====================
    let sprites_dir = dir.join("data/seasons/2026.S19/sprites");
    let smeech_png = image::open(sprites_dir.join("史密奇.png")).expect("应存在史密奇静态模板");
    let ahri_png = image::open(sprites_dir.join("阿狸.png")).expect("应存在阿狸静态模板");

    // 构造 1280×720 模拟游戏画布：不同区域铺设不同颜色的棋盘地板纹理，验证前景遮罩彩色 ZNCC 背景无关性
    let mut canvas = RgbaImage::from_fn(1280, 720, |x, y| {
        let r = (24 + ((x * 3 + y) % 28)) as u8;
        let g = (42 + ((x + y * 2) % 32)) as u8;
        let b = (58 + ((x * 2 + y * 3) % 26)) as u8;
        Rgba([r, g, b, 255])
    });

    let paste_rgba = |dst: &mut RgbaImage, src: &DynamicImage, x0: u32, y0: u32, tw: u32, th: u32| {
        let resized = src
            .resize_exact(tw, th, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        for sy in 0..th {
            for sx in 0..tw {
                let p = resized.get_pixel(sx, sy);
                if p[3] > 32 && x0 + sx < dst.width() && y0 + sy < dst.height() {
                    let a = p[3] as f32 / 255.0;
                    let bg = dst.get_pixel(x0 + sx, y0 + sy);
                    let nr = (p[0] as f32 * a + bg[0] as f32 * (1.0 - a)) as u8;
                    let ng = (p[1] as f32 * a + bg[1] as f32 * (1.0 - a)) as u8;
                    let nb = (p[2] as f32 * a + bg[2] as f32 * (1.0 - a)) as u8;
                    dst.put_pixel(x0 + sx, y0 + sy, Rgba([nr, ng, nb, 255]));
                }
            }
        }
    };

    // (a) 在备战席 #2 台位放置未上场的野怪掉落棋子【史密奇】（无左侧羁绊辅助），头顶绘制 2D 绿血条
    let b2 = ROI_BENCH_SLOTS[1];
    let bx1 = (b2.0 * 1280.0) as u32;
    let by1 = (b2.1 * 720.0) as u32;
    let b_cx = ((b2.0 + b2.2) * 0.5 * 1280.0) as u32;
    for y in (by1 + 8)..(by1 + 12) {
        for x in (b_cx - 20)..(b_cx + 20) {
            canvas.put_pixel(x, y, Rgba([45, 215, 95, 255]));
        }
    }
    paste_rgba(&mut canvas, &smeech_png, bx1 + 14, by1 + 15, 56, 58);

    // (b) 在我方后排 (cx=620, bar_y=410) 放置 2★【阿狸】（银星 + 绿血条 + 头顶穿戴蓝霸符图标）
    let ahri_cx = 620u32;
    let ahri_bar_y = 410u32;
    for y in (ahri_bar_y - 3)..(ahri_bar_y + 1) {
        for x in (ahri_cx - 24)..(ahri_cx - 14) {
            canvas.put_pixel(x, y, Rgba([228, 232, 238, 255])); // 2★ 银色徽章
        }
        for x in (ahri_cx - 13)..(ahri_cx + 24) {
            canvas.put_pixel(x, y, Rgba([48, 220, 102, 255])); // 友军 2D 绿血条
        }
    }
    if let Some(blue_buff_it) = kb.get_item("蓝霸符")
        && let Some(fname) = blue_buff_it.image_url.rsplit('/').next()
        && let Ok(bb_im) = image::open(dir.join("data/icons/items").join(fname))
    {
        paste_rgba(&mut canvas, &bb_im, ahri_cx - 8, ahri_bar_y - 23, 17, 17);
    }
    paste_rgba(&mut canvas, &ahri_png, ahri_cx - 30, ahri_bar_y + 3, 60, 64);

    let dyn_canvas = DynamicImage::ImageRgba8(canvas);
    let mut obs_traits = BTreeMap::new();
    obs_traits.insert("K/DA".to_string(), 3);
    obs_traits.insert("法师".to_string(), 2);

    let hits = VisionPipeline::scan_720p_board_and_bench_sprites(&kb, &dyn_canvas, &obs_traits);
    let bench_hit = hits
        .iter()
        .find(|h| h.is_bench)
        .expect("应精准检出备战席#2槽位的未上场棋子");
    assert_eq!(
        bench_hit.matched_name.as_deref(),
        Some("史密奇"),
        "备战席未上场野怪掉卡（不在左侧羁绊栏）应通过 720p 静态模板 ZNCC 直接识别为史密奇"
    );
    let board_hit = hits
        .iter()
        .find(|h| !h.is_bench && !h.is_enemy)
        .expect("应精准检出我方后排场上棋子");
    assert_eq!(board_hit.matched_name.as_deref(), Some("阿狸"));
    assert_eq!(board_hit.star, 2, "银色星级徽章应识别为 2★");
    assert!(
        board_hit.items.contains(&"蓝霸符".to_string()),
        "头顶 17x17 装备框应通过 16x16 彩色 ZNCC 识别出【蓝霸符】，实际: {:?}",
        board_hit.items
    );

    // 验证临时隔离目录下点选一键录模保存 `*_ingame.png` 并享有最高匹配优先级
    let tmp_calib_root = std::env::temp_dir().join("tft_sprite_calib_test");
    let _ = fs::remove_dir_all(&tmp_calib_root);
    let tmp_s19_static = tmp_calib_root.join("data/seasons/2026.S19/static");
    fs::create_dir_all(&tmp_s19_static).unwrap();
    fs::copy(
        dir.join("data/seasons/2026.S19/static/champions.json"),
        tmp_s19_static.join("champions.json"),
    )
    .unwrap();
    let mut tmp_kb = KnowledgeBase::load_season(&tmp_calib_root, "2026.S19");
    let saved_path = tmp_kb
        .save_ingame_sprite_template(&tmp_calib_root, "阿狸", &board_hit.crop_image)
        .expect("一键保存实机切片模板应成功");
    assert!(saved_path.ends_with("阿狸_ingame.png"));
    let (m_name, _m_sc, is_ig) = tmp_kb
        .match_sprite_crop(&board_hit.crop_image, None)
        .expect("实机切片应高分命中");
    assert_eq!(m_name, "阿狸");
    assert!(is_ig, "实机录制的 *_ingame.png 必须优先于预置底座生效");
    let _ = fs::remove_dir_all(&tmp_calib_root);

    // ==================== 2. 验证兰彻斯特战力差换怪 + 跨 2→3→4 阶段逐轮累扣真实掉血机制 ====================
    // (a) 当 stage 停在初始 "1-1" 但玩家实际已 Lv.8 / 44HP 时，绝不能回退 2-1 固定掉 5 血！
    let mut desync_board = BoardState::default();
    desync_board.stage = "1-1".into();
    desync_board.level = 8;
    desync_board.hp = 44;
    let surv_desync = CombatSimulator::evaluate_survival_tolerance(&kb, &desync_board, None);
    assert_eq!(surv_desync.eval_stage, "4-2");
    assert!(
        surv_desync.expected_loss_dmg >= 9,
        "Lv.8/44HP 处于 4 阶段基础伤 7，单败绝不可能是固定 5 血！实际: -{}HP",
        surv_desync.expected_loss_dmg
    );

    // (b) 4-2 弱势空城摆烂 vs 4-2 势均力敌惜败：兰彻斯特平方律必须显著拉开扣血差距
    let mut weak_4_2 = BoardState::default();
    weak_4_2.stage = "4-2".into();
    weak_4_2.level = 6;
    weak_4_2.hp = 50;
    weak_4_2.ally_units = vec![UnitInstance::new("莉莉娅", 1, BoardCellZone::FrontCenter)];
    let surv_weak = CombatSimulator::evaluate_survival_tolerance(&kb, &weak_4_2, Some(15.0));

    let mut close_4_2 = weak_4_2.clone();
    close_4_2.level = 8;
    close_4_2.ally_units = vec![
        UnitInstance::new("阿狸", 2, BoardCellZone::BackLeft),
        UnitInstance::new("蕾欧娜", 2, BoardCellZone::FrontCenter),
        UnitInstance::new("阿利斯塔", 2, BoardCellZone::FrontLeft),
        UnitInstance::new("卡莎", 2, BoardCellZone::BackRight),
    ];
    close_4_2.ally_units[0].items = vec!["蓝霸符".into(), "珠光护手".into(), "纳什之牙".into()];
    close_4_2.ally_units[1].items = vec!["狂徒铠甲".into(), "石像鬼石板甲".into()];
    let surv_close = CombatSimulator::evaluate_survival_tolerance(&kb, &close_4_2, Some(72.0));
    assert!(
        surv_weak.expected_loss_dmg >= 13 && surv_close.expected_loss_dmg <= 10,
        "4-2 极弱空城应近乎满入(-13~-15HP)，而高战力成型阵惜败应仅掉 -8~-10HP；实际 weak=-{} vs close=-{}",
        surv_weak.expected_loss_dmg,
        surv_close.expected_loss_dmg
    );

    // (c) 跨阶段加速扣血校验：2-6 剩余 32HP（2阶段单败约-5~-6HP，若按旧版 32/5=6.4波严重高估；跨入3阶段基础伤跳至5，真实最多只能败 3.x 场并在 3-5 前出局！）
    let mut cross_stage_board = BoardState::default();
    cross_stage_board.stage = "2-6".into();
    cross_stage_board.level = 4;
    cross_stage_board.hp = 32;
    let surv_cross = CombatSimulator::evaluate_survival_tolerance(&kb, &cross_stage_board, Some(28.0));
    assert!(
        surv_cross.expected_tolerance_lives <= 4.2,
        "2-6 32HP 跨入 3 阶段后扣血剧增，真实可败场数必须远小于旧静态除法 32/5=6.4，实际: {:.1} 场 (预计 {} 出局，轨迹 {:?})",
        surv_cross.expected_tolerance_lives,
        surv_cross.projected_elimination_stage,
        surv_cross.future_loss_trajectory
    );
    assert!(surv_cross.projected_elimination_stage.starts_with("3-"));

    // ==================== 3. 验证 gpt 6.3 astra 传图零 temperature + 四大知识库 Tool Calls + 整局 MatchContext 零横跳 ====================
    assert!(
        LlmClient::supports_vision_input("gpt 6.3 astra"),
        "gpt 6.3 astra 必须默认启用 1280×720 截图多模态传输！"
    );
    let schemas = pi_tool_schemas();
    let payload = LlmClient::build_chat_payload(
        "gpt 6.3 astra",
        &[json!({"role": "user", "content": "测试"})],
        Some(&schemas),
        false,
    );
    assert!(
        payload.get("temperature").is_none(),
        "请求体必须彻底省略 temperature 字段以防 400 报错"
    );

    // 验证整局 MatchContext 防横跳：玩家在 2-3 拥有野怪爆出的【亚索】+【暴风大剑+饮血剑】确立主线后，
    // 连续 4 次刷新出完全无关的五杀/KDA/离子火花商店路人牌，主推 Top1 阵容必须 100% 稳如泰山零横跳！
    let mut match_board = BoardState::default();
    match_board.stage = "2-3".into();
    match_board.level = 4;
    match_board.gold = 20;
    match_board.orb_reward_units = vec!["亚索".into(), "赛娜".into()];
    match_board.bench_units = vec!["亚索".into()];
    match_board.ally_units = vec![
        UnitInstance::new("赛娜", 2, BoardCellZone::BackLeft),
        UnitInstance::new("凯南", 2, BoardCellZone::FrontCenter),
        UnitInstance::new("奇亚娜", 1, BoardCellZone::FrontLeft),
    ];
    match_board.active_traits.insert("真实伤害".into(), 3);
    match_board.item_bench = vec!["暴风大剑".into(), "负极斗篷".into(), "拳套".into()];

    let bundle0 = HarnessEngine::build_instant_bundle(
        &kb,
        &match_board,
        &ScoutLedger::default(),
        &MatchmakingTracker::default(),
        &BTreeMap::new(),
        None,
        None,
    );
    MetaAdvisor::apply_auto_commitment(&mut match_board, &bundle0.meta_report);
    let initial_top1 = bundle0.meta_report.top_recommendations[0].deck.id.clone();

    for distracting_shop in [
        vec!["奥拉夫", "卡尔萨斯", "莫德凯撒", "约里克", "凯尔"],
        vec!["伊莉丝", "拉克丝", "金克丝", "阿萝拉", "芸阿娜"],
        vec!["莉莉娅", "阿狸", "卡莎", "妮蔻", "伊芙琳"],
        vec!["塔里克", "佐伊", "雷克顿", "辛德拉", "扎克"],
    ] {
        match_board.shop_cards = distracting_shop.into_iter().map(str::to_string).collect();
        let b_next = HarnessEngine::build_instant_bundle(
            &kb,
            &match_board,
            &ScoutLedger::default(),
            &MatchmakingTracker::default(),
            &BTreeMap::new(),
            None,
            None,
        );
        MetaAdvisor::apply_auto_commitment(&mut match_board, &b_next.meta_report);
        assert_eq!(
            b_next.meta_report.top_recommendations[0].deck.id,
            initial_top1,
            "商店刷出未购入的异系随机路人牌时，整局 MatchContext 主推阵容绝不允许反复横跳！"
        );
    }

    // 验证新增的完整装备库工具 lookup_items_and_bis 及全部 4 个知识库 Tool Calls
    let def_w = CalibratedPowerWeights::default();
    let t_ctx = PiToolContext {
        kb: &kb,
        board: &match_board,
        ledger: &ScoutLedger::default(),
        matchmaking: &MatchmakingTracker::default(),
        meta_report: &bundle0.meta_report,
        power_weights: &def_w,
    };
    let item_out = execute_pi_tool(
        &t_ctx,
        "lookup_items_and_bis",
        r#"{"champion":"亚索","item_query":"饮血剑"}"#,
    );
    let item_val: serde_json::Value = serde_json::from_str(&item_out).unwrap();
    assert!(
        item_val["craftable_from_components"]
            .as_array()
            .is_some_and(|a| a.len() >= 2),
        "应自动枚举装备席散件(大剑/斗篷/拳套)可合成的饮血剑、无尽之刃、水银: {item_out}"
    );
    assert_eq!(item_val["champion_bis"]["champion"], "亚索");
    assert!(
        !item_val["item_details"].as_array().unwrap().is_empty(),
        "应返回饮血剑的合成配方与属性效果"
    );

    let champ_task_out = execute_pi_tool(
        &t_ctx,
        "lookup_champions_and_traits",
        r#"{"keywords":["亚索","真实伤害"],"solve_puzzle_level":9}"#,
    );
    assert!(
        champ_task_out.contains("6独特星级总数的【真实伤害】或【舞者】")
            && champ_task_out.contains("official_prismatic_trait_task"),
        "lookup_champions_and_traits 必须精确返回腾讯官方亚索解锁条件与真实伤害棱彩任务: {champ_task_out}"
    );

    let sync_out = execute_pi_tool(&t_ctx, "sync_board_and_eval_survival", "{}");
    let sync_val: serde_json::Value = serde_json::from_str(&sync_out).unwrap();
    assert!(
        sync_val["ally_cap100_power_score"].as_f64().unwrap_or(0.0) > 0.0
            && sync_val["future_pvp_loss_trajectory"].is_array()
    );
    let _ = PiAgentTrigger::ManualRefresh;
}

#[test]
fn test_season_addons_isolation_smeech_sona_linkage_and_render() {
    use crate::app::TftHarnessApp;
    use cpui::{App, Context, Offscreen, Theme, Ui};

    struct MainHarness(TftHarnessApp);
    impl App for MainHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.render_main(ui);
        }
    }

    let dir = project_dir();
    let kb_s19 = KnowledgeBase::load_season(&dir, "2026.S19");
    assert_eq!(
        kb_s19.season_addons.len(),
        2,
        "2026.S19 应自动加载 2 个内置 Season Addon"
    );
    let smeech_addon = kb_s19
        .season_addons
        .iter()
        .find(|a| a.id == "smeech_unlocker")
        .expect("应包含史密奇解锁器 Addon");
    assert_eq!(smeech_addon.solver_kind, "multi_trait_puzzle");
    assert_eq!(smeech_addon.params.default_level, 9);
    assert_eq!(smeech_addon.params.min_non_unique_traits, 9);

    let sona_addon = kb_s19
        .season_addons
        .iter()
        .find(|a| a.id == "sona_collab_addon")
        .expect("应包含合奏·琴女解锁器 Addon");
    assert_eq!(sona_addon.solver_kind, "dynamic_roster_unlock");
    assert_eq!(sona_addon.params.dynamic_trait_name, "合奏");
    assert_eq!(sona_addon.params.proc_target_count, 20);
    let rule_procs = kb_s19
        .season_rules
        .dynamic_roster_traits
        .get("合奏")
        .expect("season_rules 应含合奏动态规则")
        .unlock_proc_target;
    assert_eq!(
        sona_addon.params.proc_target_count as u32, rule_procs,
        "琴女 Addon 触发目标次数应与 season_rules 正式服实装值 (20 次) 严格一致"
    );

    // 严格多赛季隔离：临时无 addons/ 目录的赛季绝不能 fallback 到 2026.S19
    let tmp_iso = std::env::temp_dir().join("tft_addon_isolation_test");
    let _ = fs::remove_dir_all(&tmp_iso);
    let tmp_static = tmp_iso.join("data/seasons/2099.EMPTY/static");
    fs::create_dir_all(&tmp_static).unwrap();
    let kb_empty = KnowledgeBase::load_season(&tmp_iso, "2099.EMPTY");
    assert!(
        kb_empty.season_addons.is_empty(),
        "无 addons/ 的赛季必须严格返回空列表，绝不串赛季污染"
    );
    let _ = fs::remove_dir_all(&tmp_iso);

    // 验证 TftHarnessApp 三态点选、导入盘面、双 Addon 共享【合奏】与离屏渲染 0 panic
    let mut app = TftHarnessApp::new(dir);
    app.kb = kb_s19;
    app.active_tab = 1; // 2. 实时经济 Tab
    app.cycle_addon_unit_state("永恩");
    assert!(app.addon_owned_units.contains(&"永恩".to_string()));
    assert!(!app.addon_locked_pillars.contains(&"永恩".to_string()));
    app.cycle_addon_unit_state("永恩");
    assert!(app.addon_locked_pillars.contains(&"永恩".to_string()));
    app.cycle_addon_unit_state("永恩");
    assert!(
        !app.addon_owned_units.contains(&"永恩".to_string())
            && !app.addon_locked_pillars.contains(&"永恩".to_string())
    );

    // 模拟在【合奏·琴女解锁器】点选本局 5 名随机成员 -> 【史密奇解锁器】自动纳入【合奏】
    let collab_roster = vec![
        "伊莉丝".to_string(),
        "妮蔻".to_string(),
        "阿木木".to_string(),
        "古拉加斯".to_string(),
        "卢锡安".to_string(),
    ];
    app.board
        .match_dynamic_traits
        .insert("合奏".to_string(), collab_roster.clone());
    app.board
        .dynamic_trait_proc_counts
        .insert("合奏".to_string(), 9);
    app.select_or_toggle_addon("smeech_unlocker");
    let puzzle = app.kb.solve_combat_weighted_trait_puzzle(
        &app.addon_locked_pillars,
        &app.addon_owned_units,
        &BTreeMap::new(),
        &app.board.match_dynamic_traits,
        9,
        9,
    );
    assert!(
        puzzle.solved_active_traits.len() >= 9,
        "史密奇解锁器在联动合奏成员下应凑满 >=9 个非单人羁绊，实际: {:?}",
        puzzle.solved_active_traits
    );
    app.lock_addon_target_champion("史密奇");
    assert_eq!(app.board.active_special_quest, "史密奇");

    let mut target = Offscreen::new(1120.0, 760.0, 1.5).expect("应创建离屏画布");
    let mut ctx = Context::new(Theme::dark());
    let mut mh = MainHarness(app);
    assert!(ctx.frame(&mut target, &mut mh).drawn, "史密奇解锁器工作台应正常渲染");
    mh.0.select_or_toggle_addon("sona_collab_addon");
    assert!(
        ctx.frame(&mut target, &mut mh).drawn,
        "合奏·琴女解锁器工作台应正常渲染"
    );
}

#[test]
#[ignore]
fn seed_live_blitz_platinum_snapshot() {
    let dir = project_dir();
    let (kb, rep) =
        AutoSyncEngine::sync_blitz_decks_realtime(&dir, "2026.S19", "PLATINUM+", "")
            .expect("实网拉取 Blitz PLATINUM+ 应成功");
    println!("Seeded Blitz snapshot: {} -> {}", kb.blitz_raw_decks.len(), rep.status_summary);
    let _ = fs::remove_file(dir.join("data/seasons/2026.S19/static/auto_patch_diff.json"));
}
