use crate::kb::{KnowledgeBase, OpggMetaDeck};
use crate::state::{BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrategyPhase {
    MacroOpggCompass,     // 2-1 ~ 4-3: OP.GG 700万场大数据罗盘定方向与过渡
    MicroFirstPrinciples, // 4-5+ / 棱彩任务 / 追三星5费7费: 第一性原理物理与数学接管
}

impl StrategyPhase {
    pub fn label(&self) -> &'static str {
        match self {
            Self::MacroOpggCompass => "【前中期·OP.GG大数据罗盘主导】锁定版本高胜率骨架与过渡",
            Self::MicroFirstPrinciples => "【中后期·第一性原理引擎接管】脱离死棋谱，算物理对抗/任务漏斗/追三P80",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedDeckRecommendation {
    pub deck: OpggMetaDeck,
    pub fit_score: f32,
    pub matched_units: Vec<String>,
    pub core_build_summary: String,
    pub learned_weight_offset: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DualBrainMetaReport {
    pub phase: StrategyPhase,
    pub top_recommendations: Vec<RankedDeckRecommendation>,
    pub compass_headline: String,
}

pub struct MetaAdvisor;

impl MetaAdvisor {
    pub fn determine_phase(board: &BoardState) -> StrategyPhase {
        let stage_major = board
            .stage
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .unwrap_or(4);

        let has_active_special = !board.active_special_quest.trim().is_empty();
        let chasing_high_three_star = board.level >= 9
            && (!board.target_three_star.is_empty()
                || board.self_high_cost_counts.values().any(|&cnt| cnt >= 4));

        if stage_major <= 3 || (board.stage.starts_with("4-") && board.stage.as_str() <= "4-3" && !has_active_special && !chasing_high_three_star) {
            StrategyPhase::MacroOpggCompass
        } else {
            StrategyPhase::MicroFirstPrinciples
        }
    }

    pub fn evaluate(
        kb: &KnowledgeBase,
        board: &BoardState,
        ledger: &ScoutLedger,
        learned_offsets: &BTreeMap<String, f32>,
    ) -> DualBrainMetaReport {
        let phase = Self::determine_phase(board);

        let mut owned_names = BTreeSet::new();
        for u in &board.ally_units {
            owned_names.insert(u.name.clone());
        }
        for s in &board.shop_cards {
            owned_names.insert(s.clone());
        }
        for (k, &cnt) in &board.self_high_cost_counts {
            if cnt > 0 {
                owned_names.insert(k.clone());
            }
        }

        let mut ranked: Vec<RankedDeckRecommendation> = kb
            .opgg_decks
            .iter()
            .map(|dk| {
                let mut matched = Vec::new();
                let mut overlap_score = 0.0f32;
                let mut contested_penalty = 0.0f32;

                for fu in &dk.final_units {
                    if owned_names.contains(&fu.name) {
                        matched.push(fu.name.clone());
                        overlap_score += if fu.is_core || !fu.items.is_empty() { 14.0 } else { 7.0 };
                    }
                    let enemy_held = ledger.get_count(&fu.name);
                    if enemy_held > 0 && (fu.is_core || !fu.items.is_empty()) {
                        contested_penalty += (enemy_held as f32) * 6.5;
                    }
                }
                for mu in &dk.middle_units {
                    if owned_names.contains(mu) && !matched.contains(mu) {
                        matched.push(mu.clone());
                        overlap_score += 4.0;
                    }
                }

                // 统计强度基准分：均排越低（如 3.68 < 4.5）分越高
                let tier_bonus = if dk.op_tier == "OP" { 10.0 } else { 4.0 };
                let stat_score = ((4.6 - dk.avg_placement).max(0.0) * 18.0) + tier_bonus;
                let learned_adj = learned_offsets.get(&dk.id).copied().unwrap_or(0.0);
                let total_score = overlap_score + stat_score - contested_penalty + learned_adj;

                let cores: Vec<String> = dk
                    .final_units
                    .iter()
                    .filter(|u| u.is_core || !u.items.is_empty())
                    .take(3)
                    .map(|u| {
                        if u.items.is_empty() {
                            format!("{}({}★)", u.name, u.tier)
                        } else {
                            format!("{}({}★: {})", u.name, u.tier, u.items.join("+"))
                        }
                    })
                    .collect();

                RankedDeckRecommendation {
                    deck: dk.clone(),
                    fit_score: (total_score * 10.0).round() / 10.0,
                    matched_units: matched,
                    core_build_summary: cores.join(" | "),
                    learned_weight_offset: learned_adj,
                }
            })
            .collect();

        ranked.sort_by(|a, b| b.fit_score.total_cmp(&a.fit_score));
        ranked.truncate(3);

        let compass_headline = if let Some(best) = ranked.first() {
            match phase {
                StrategyPhase::MacroOpggCompass => format!(
                    "OP.GG罗盘首推: [{}] {} (均排{:.2}/大成{:.2} | 契合牌: {})",
                    best.deck.op_tier,
                    best.deck.name_cn,
                    best.deck.avg_placement,
                    best.deck.full_cap_avg_placement,
                    if best.matched_units.is_empty() {
                        "可平滑转型".to_string()
                    } else {
                        best.matched_units.join("/")
                    }
                ),
                StrategyPhase::MicroFirstPrinciples => format!(
                    "残局物理引擎接管 (参考骨架: {} 大成均排{:.2} -> 现以临场对位/任务/追三为准)",
                    best.deck.name_cn, best.deck.full_cap_avg_placement
                ),
            }
        } else {
            "本地暂无 OP.GG 棋谱缓存，纯第一性原理引擎运行中".to_string()
        };

        DualBrainMetaReport {
            phase,
            top_recommendations: ranked,
            compass_headline,
        }
    }
}
