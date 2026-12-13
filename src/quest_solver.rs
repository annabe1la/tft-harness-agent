use crate::combat_sim::CombatMatchupReport;
use crate::kb::KnowledgeBase;
use crate::state::BoardState;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpecialQuestInsight {
    pub quest_title: String,
    pub readiness_badge: String,
    pub blocker_or_risk: Option<String>,
    pub solver_recommendations: Vec<String>,
}

pub struct QuestSolver;

impl QuestSolver {
    /// 逆向求解特殊羁绊棱彩任务（如五杀单人5杀、真伤严格胜负序列、心之钢四维木桶、K/DA 21星）与 7费解锁拼图
    pub fn solve_active_quests(
        kb: &KnowledgeBase,
        board: &BoardState,
        matchup: &CombatMatchupReport,
    ) -> Vec<SpecialQuestInsight> {
        let mut insights = Vec::new();

        // 1. 五杀乐队棱彩巡演任务：7五杀 + Lv.10 + 指定【光明使者】单场拿 5 次击杀
        let has_pentakill_quest = board.active_special_quest.contains("五杀")
            || board.active_augments.iter().any(|a| a.contains("五杀"));
        if has_pentakill_quest {
            let pk_count = board.active_traits.get("五杀乐队").copied().unwrap_or(0);
            let mut recs = Vec::new();
            let mut risk = None;

            if pk_count < 7 || board.level < 10 {
                risk = Some(format!(
                    "前置条件尚未齐备：当前五杀羁绊 ({pk_count}/7)、等级 (Lv.{}/10)，必须齐备后拿五杀才计入棱彩进化！",
                    board.level
                ));
                recs.push(format!(
                    "优先保血存钱拉升至 Lv.10 并凑齐 7 五杀乐队（当前差 {} 级、{} 名五杀成员）。",
                    10u8.saturating_sub(board.level),
                    7u8.saturating_sub(pk_count)
                ));
            }

            // 核心第一性原理：检测副 C 抢人头风险 (Kill-Steal Risk)！
            let total_ally_dps = (matchup.ally_stats.raw_phys_dps + matchup.ally_stats.raw_magic_dps).max(1.0);
            let carry_share = matchup.ally_stats.primary_carry_dps / total_ally_dps;
            let sec_dps = matchup.ally_stats.secondary_carry_dps;

            if let Some(sec_name) = &matchup.ally_stats.secondary_carry_name
                && sec_dps > matchup.ally_stats.primary_carry_dps * 0.42
            {
                let msg = format!(
                    "抢人头高危预警：副C【{sec_name}】秒伤({sec_dps:.0}/s)高达光明使者【{}】({:.0}/s)的 {:.0}%（光明使者伤害占比仅 {:.0}%），极易分流 2~4 个人头导致卡在 3~4 杀无法达成单人五杀！",
                    matchup.ally_stats.primary_carry_name,
                    matchup.ally_stats.primary_carry_dps,
                    (sec_dps / matchup.ally_stats.primary_carry_dps.max(1.0)) * 100.0,
                    carry_share * 100.0
                );
                if risk.is_none() {
                    risk = Some(msg.clone());
                } else {
                    recs.push(msg);
                }
                recs.push(format!(
                    "🔧 人头漏斗化操作：若正面胜率已够({:.0}%)，立即用装备拆卸器卸下副C【{sec_name}】的爆发/收割装，只留前排薄暮/离子/日炎压低全屏血线喂给【{}】一人收割 5 杀！",
                    matchup.win_probability_pct, matchup.ally_stats.primary_carry_name
                ));
            } else {
                recs.push(format!(
                    "✅ 伤害漏斗集中度良好：光明使者【{}】输出占比 {:.0}%，不易被队友抢断五杀链。",
                    matchup.ally_stats.primary_carry_name,
                    carry_share * 100.0
                ));
            }

            recs.push(format!(
                "站位喂杀技巧：将【{}】对准敌方前排薄弱/低星挂件或召唤物侧，开局先斩 1 人触发五杀残暴武器嘶吼与 <10% 斩杀滚雪球！",
                matchup.ally_stats.primary_carry_name
            ));

            insights.push(SpecialQuestInsight {
                quest_title: "【棱彩任务：五杀乐队】光明使者单场 5 杀求解".into(),
                readiness_badge: if risk.is_none() && matchup.win_probability_pct >= 55.0 {
                    "🟢 本回合高概率冲五杀棱彩".into()
                } else {
                    "🟡 需执行人头漏斗化/补前置".into()
                },
                blocker_or_risk: risk,
                solver_recommendations: recs,
            });
        }

        // 2. 真实伤害棱彩巡演任务：5真实伤害 + 严格指定胜/负序列（错一场重置！）
        let has_td_quest = board.active_special_quest.contains("真实伤害")
            || board.active_augments.iter().any(|a| a.contains("真实伤害"));
        if has_td_quest {
            let mut recs = Vec::new();
            let mut risk = None;
            if board.quest_require_loss_this_turn {
                if matchup.win_probability_pct > 30.0 {
                    risk = Some(format!(
                        "🔴 误赢重置警报！当前任务步要求【必败】，但推演我方胜率高达 {:.0}%，正常开打极可能误赢弱旅导致任务序列清零重置！",
                        matchup.win_probability_pct
                    ));
                    recs.push(format!(
                        "精致控败操作：立刻将主C【{}】放到底角，用 3 名不带输出装的肉盾在周围三格彻底卡死其走位（或临时下掉主C换白板卡），确保稳定小输不掉太多血！",
                        matchup.ally_stats.primary_carry_name
                    ));
                } else {
                    recs.push("✅ 控败安全：当前推演我方处于战力下风，保持现状即可稳定达成【败场步】且少掉血。".into());
                }
            } else if matchup.win_probability_pct < 62.0 {
                risk = Some(format!(
                    "🟡 断胜重置风险：当前任务步要求【必胜】，但推演胜率仅 {:.0}%！",
                    matchup.win_probability_pct
                ));
                recs.push("本回合严禁贪利息！立刻 D 牌补二星前排质量或合出破甲/重伤装，确保稳吃胜场不断序列。".into());
            } else {
                recs.push(format!("🟢 必胜步稳健：当前推演胜率 {:.0}%，注意防对手临场换边切主C即可。", matchup.win_probability_pct));
            }

            insights.push(SpecialQuestInsight {
                quest_title: "【棱彩任务：真实伤害】严格胜负序列控场求解".into(),
                readiness_badge: if risk.is_some() { "🔴 序列重置高危需控场".into() } else { "🟢 胜负序列安全".into() },
                blocker_or_risk: risk,
                solver_recommendations: recs,
            });
        }

        // 3. 心之钢棱彩巡演任务：四维伤害/减免/治疗木桶短板诊断
        let has_hs_quest = board.active_special_quest.contains("心之钢")
            || board.active_augments.iter().any(|a| a.contains("心之钢"));
        if has_hs_quest {
            let phys = matchup.ally_stats.raw_phys_dps;
            let mag = matchup.ally_stats.raw_magic_dps;
            let mut recs = Vec::new();
            let bottleneck = if mag < phys * 0.45 {
                Some("木桶短板预警：当前阵容魔法输出占比过低，极易卡在【100,000 魔法伤害】进度条！")
            } else {
                None
            };
            if bottleneck.is_some() {
                recs.push("定向补短板：立即给【拉露恩 / 伊泽瑞尔】分配法爆/青龙刀/电刀补齐魔法伤害进度。".into());
            }
            recs.push("治疗短板核查：心之钢需累计 32,000 治疗量，务必确保【永恩/厄斐琉斯/前排】配有汲取剑、正义之手、科技枪或狂徒救赎！".into());

            insights.push(SpecialQuestInsight {
                quest_title: "【棱彩任务：心之钢】四维木桶短板求解".into(),
                readiness_badge: if bottleneck.is_some() { "🟡 魔法/治疗短板偏慢".into() } else { "🟢 四维均衡推进".into() },
                blocker_or_risk: bottleneck.map(String::from),
                solver_recommendations: recs,
            });
        }

        // 4. K/DA 21星任务 & 7费【史密奇】9非独占羁绊二分图拼图求解
        if board.active_special_quest.contains("K/DA") || board.active_augments.iter().any(|a| a.contains("K/DA")) {
            let kda_stars: u8 = board
                .ally_units
                .iter()
                .filter(|u| {
                    kb.get_champion(&u.name)
                        .is_some_and(|c| c.traits.iter().any(|t| t == "K/DA"))
                })
                .map(|u| u.star)
                .sum();
            insights.push(SpecialQuestInsight {
                quest_title: "【棱彩任务：K/DA】21 星总和凑星求解".into(),
                readiness_badge: format!("当前场上 K/DA 星级和: {kda_stars}/21 星"),
                blocker_or_risk: (kda_stars < 21).then(|| format!("距离 21 星棱彩还差 {} 颗星", 21 - kda_stars)),
                solver_recommendations: vec![
                    "优先追 1~2 费 K/DA 弈子三星垫高基数；人口富余时可在场上同时挂两张同名二星 K/DA 卡临时凑满 21 星触发进化！".into(),
                ],
            });
        }

        if (board.target_three_star == "史密奇" || board.active_special_quest.contains("史密奇"))
            && !board.unlocked_7_costs.contains(&"史密奇".to_string())
        {
            let cur_names: Vec<String> = board.ally_units.iter().map(|u| u.name.clone()).collect();
            let fillers = kb.recommend_trait_puzzle_fillers(&cur_names, 3);
            let filler_str = fillers
                .into_iter()
                .map(|(n, tr)| format!("【{n}】(+{})", tr.join("/")))
                .collect::<Vec<_>>()
                .join("、");
            insights.push(SpecialQuestInsight {
                quest_title: "【7费解锁拼图：史密奇】Lv.9 凑 9 非独占羁绊最短路径".into(),
                readiness_badge: "🔒 待凑满 9 非独占羁绊解锁".into(),
                blocker_or_risk: (board.level < 9).then(|| format!("当前 Lv.{}，需先升至 Lv.9", board.level)),
                solver_recommendations: vec![
                    format!("二分图最优补羁绊挂件推荐：{filler_str}"),
                    "上 9 当回合临时挂上上述多羁绊卡打一场解锁拿保底首张史密奇，下一回合即可下掉挂件换回高战力九五！".into(),
                ],
            });
        }

        insights
    }
}
