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

    // 4. 验证 OpenAI o1/o3/o4/gpt-5 推理模型 temperature 兼容过滤与 SSE 流式帧解析
    assert!(LlmClient::supports_custom_temperature("gpt-4o-mini"));
    assert!(LlmClient::supports_custom_temperature("gpt-4.1-mini"));
    assert!(!LlmClient::supports_custom_temperature("o3-mini"));
    assert!(!LlmClient::supports_custom_temperature("o4-mini"));
    assert!(!LlmClient::supports_custom_temperature("gpt-5"));
    assert!(!LlmClient::supports_custom_temperature("gpt-5-mini"));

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
    assert!(sys_p.contains("130 字以内"));
    assert!(usr_p.contains("现在该搜牌还是拉9人口？"));
}
