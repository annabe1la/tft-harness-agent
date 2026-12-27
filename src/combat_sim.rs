use crate::kb::KnowledgeBase;
use crate::self_learner::CalibratedPowerWeights;
use crate::state::{BoardCellZone, BoardState, UnitInstance};
use crate::unit_compare::{TraitBonusVector, UnitCompareEngine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 零硬编码客观盘面战力评分拆解（得分越高代表盘面综合战斗力越强，同一把标尺衡量我方与任意对手）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardPowerScore {
    pub total_score: f32,
    /// 以当前版本知识库 T1 标准大成阵为 100.0 分基准的标准化成型度战力分
    #[serde(default)]
    pub normalized_cap_score: f32,
    pub unit_power: f32,
    pub item_power: f32,
    pub trait_power: f32,
    pub ehp_component: f32,
    pub dps_component: f32,
    pub two_star_ratio: f32,
    pub three_star_ratio: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidePhysicsStats {
    pub frontline_phys_ehp: f32,
    pub frontline_magic_ehp: f32,
    pub raw_phys_dps: f32,
    pub raw_magic_dps: f32,
    pub has_sunder: bool, // 物理破甲 (轻语/薄暮)
    pub has_shred: bool,  // 魔法减抗 (离子/电刀)
    pub has_burn: bool,   // 重伤减疗 (日炎/鬼书/红Buff)
    pub fastest_first_cast_sec: f32,
    pub primary_carry_name: String,
    pub primary_carry_dps: f32,
    pub primary_carry_zone: BoardCellZone,
    pub secondary_carry_name: Option<String>,
    pub secondary_carry_dps: f32,
    pub has_backline_diver: bool,
    pub diver_names: Vec<String>,
    pub weakest_front_side: i32, // -1 左, 0 中, 1 右
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurvivalUrgencyTier {
    #[default]
    Healthy,        // 🟢 血量健康 (容错充裕，正常卡 50G 满息运营)
    Caution,        // 🟡 警戒稳血 (容错 2.3~3.4 波或刚遭多怪血入，禁空城，可下探 30G 补质量换怪减伤)
    Emergency,      // 🟠 紧急锁血模式 (输 1 场即跌入满入斩杀线 / 容错 ≤2.2 波：打破 50G 利息下探 10~20G 大搜锁血，散件全合)
    LastStandAllIn, // 🔴 绝境生死线 (HP ≤ 单轮满入伤 D_max，一波满入即出局：非野怪回合立即花光至 0G ALL-IN 死战！)
}

impl SurvivalUrgencyTier {
    pub fn is_emergency_or_worse(&self) -> bool {
        matches!(self, Self::Emergency | Self::LastStandAllIn)
    }
}

/// 基于《云顶之弈》阶段基础伤害 + 敌方场上剩余存活棋子数的真实动态容错与紧急模式报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SurvivalToleranceReport {
    pub tier: SurvivalUrgencyTier,
    /// 当前是否处于野怪回合喘息窗（野怪不扣玩家血，可多吃最后一轮整十利息到下轮 PVP 开战前再梭哈）
    pub is_pve_breather: bool,
    pub eval_stage: String,
    pub stage_base_dmg: i32,
    pub est_enemy_board_size: i32,
    pub est_surviving_enemies: i32,
    /// 最近一轮屏幕实测掉血 `(实测单轮扣血HP, 反推敌方场上剩余存活棋子数)`
    pub last_measured_loss: Option<(i32, i32)>,
    /// 保底惜败扣血（仅输 1 只怪）
    pub min_close_loss_dmg: i32,
    /// 期望败场扣血（按当前场面 TTC 换怪能力与近期实测掉血推算）
    pub expected_loss_dmg: i32,
    /// 最坏满入扣血（遭遇满编强敌 0 换怪被剃光头）
    pub max_wipeout_dmg: i32,
    /// 真实期望容错波数（沿未来跨阶段 PVP 回合序列逐场按兰彻斯特剩余敌军累扣至 HP<=0 得出，绝非静态 HP/5 除法）
    pub expected_tolerance_lives: f32,
    /// 最坏满入可承受次数（沿未来跨阶段 PVP 回合按满编 0 换怪逐场累扣得出；0 代表本场被满入当场出局）
    pub worst_case_lives: i32,
    /// 若维持当前场面不提质量、连续战败预计出局的具体阶段节点（如 "4-3"）
    #[serde(default)]
    pub projected_elimination_stage: String,
    /// 未来连续 PVP 败场的逐轮扣血轨迹 `[(阶段, 预计该轮扣血, 扣后剩余HP)]`
    #[serde(default)]
    pub future_loss_trajectory: Vec<(String, i32, i32)>,
    /// 我方 vs 当前参考对手的知识库 100 分制标准化成型战力分
    #[serde(default)]
    pub ally_cap100_score: f32,
    #[serde(default)]
    pub enemy_cap100_score: f32,
    /// 当前容错状态下允许下探的搜牌/提质量金币底线（50 / 30 / 10 / 0）
    pub allowed_roll_gold_floor: i32,
    pub badge_short: String,
    pub formula_breakdown: String,
    pub emergency_directive: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CombatMatchupReport {
    pub ally_stats: SidePhysicsStats,
    pub enemy_stats: SidePhysicsStats,
    pub ally_effective_dps: f32,
    pub enemy_effective_dps: f32,
    pub ally_frontline_ttc_sec: f32,  // 我方前排预计可支撑秒数
    pub enemy_frontline_ttc_sec: f32, // 敌方前排预计被击穿秒数
    pub win_probability_pct: f32,     // 第一性原理推演我方胜率 (0~100)
    pub verdict: String,
    pub physics_reasons: Vec<String>,
    pub positioning_adjustments: Vec<String>,
    pub survival: SurvivalToleranceReport,
}

pub struct CombatSimulator;

impl CombatSimulator {
    /// 评估我方当前盘面的零硬编码客观战力评分（自动融合场上弈子/已持有卡牌、穿戴与库存装备、激活羁绊与动态羁绊）
    pub fn score_ally_board(
        kb: &KnowledgeBase,
        board: &BoardState,
        weights: &CalibratedPowerWeights,
    ) -> BoardPowerScore {
        let owned = board.owned_unit_copies();
        let mut merged_traits = board.active_traits.clone();
        for (dyn_tr, members) in &board.match_dynamic_traits {
            let hits = owned
                .keys()
                .filter(|u| members.contains(u))
                .count() as u8;
            if hits > 0 {
                let entry = merged_traits.entry(dyn_tr.clone()).or_insert(0);
                *entry = (*entry).max(hits);
            }
        }
        Self::score_board_power(
            kb,
            &board.ally_units,
            &merged_traits,
            &board.item_bench,
            Some(&owned),
            board.level.max(1),
            weights,
        )
    }

    /// 评估对手盘面（支持完整 `UnitInstance` 列表或巡视记牌计数回退）的客观战力评分
    pub fn score_units_or_counts(
        kb: &KnowledgeBase,
        units: &[UnitInstance],
        counts: &BTreeMap<String, i32>,
        weights: &CalibratedPowerWeights,
    ) -> BoardPowerScore {
        let est_lvl = if !units.is_empty() {
            units.len().clamp(1, 10) as u8
        } else {
            counts.values().filter(|&&c| c > 0).count().clamp(1, 10) as u8
        };
        let empty_traits = BTreeMap::new();
        Self::score_board_power(
            kb,
            units,
            &empty_traits,
            &[],
            if counts.is_empty() { None } else { Some(counts) },
            est_lvl,
            weights,
        )
    }

    /// 零硬编码客观战力打分核心（同一物理量纲衡量敌我，得分越高越强）：
    /// 总分 = 弈子攻防与星级分(`unit_power`) + 装备与散件协同分(`item_power`) + 真实激活羁绊阶位分(`trait_power`)
    pub fn score_board_power(
        kb: &KnowledgeBase,
        units: &[UnitInstance],
        active_traits: &BTreeMap<String, u8>,
        extra_items: &[String],
        fallback_counts: Option<&BTreeMap<String, i32>>,
        level_hint: u8,
        weights: &CalibratedPowerWeights,
    ) -> BoardPowerScore {
        let cap = level_hint.clamp(1, 10) as usize;
        let mut eff_units: Vec<UnitInstance> = if !units.is_empty() {
            units.to_vec()
        } else if let Some(counts) = fallback_counts {
            let mut synthesized: Vec<(u8, u8, UnitInstance)> = counts
                .iter()
                .filter(|(_, c)| **c > 0)
                .map(|(name, &cnt)| {
                    let star = if cnt >= 9 {
                        3
                    } else if cnt >= 3 {
                        2
                    } else {
                        1
                    };
                    let ch = kb.get_champion(name);
                    let cost = ch.map(|c| c.cost).unwrap_or(2);
                    let zone = if ch.is_some_and(|c| c.range <= 2) {
                        BoardCellZone::FrontCenter
                    } else {
                        BoardCellZone::BackCenter
                    };
                    (star, cost, UnitInstance::new(name.clone(), star, zone))
                })
                .collect();
            synthesized.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
            synthesized.into_iter().take(cap).map(|(_, _, u)| u).collect()
        } else {
            Vec::new()
        };

        // 若右侧开 8 人血量栏导致仅靠羁绊感知而未知全部单卡名，按当前等级商店概率期望费率的赛季代表卡补齐至在场人口上限
        if eff_units.len() < cap && (!active_traits.is_empty() || !eff_units.is_empty()) {
            let exp_cost = Self::expected_unit_cost_at_level(kb, level_hint).round().clamp(1.0, 5.0) as u8;
            if let Some(rep_ch) = kb
                .champions
                .iter()
                .find(|c| c.cost == exp_cost)
                .or_else(|| kb.champions.first())
            {
                while eff_units.len() < cap {
                    let zone = if eff_units.len() % 2 == 0 {
                        BoardCellZone::FrontCenter
                    } else {
                        BoardCellZone::BackCenter
                    };
                    eff_units.push(UnitInstance::new(rep_ch.name.clone(), 1, zone));
                }
            }
        }

        if eff_units.is_empty() && active_traits.is_empty() && extra_items.is_empty() {
            return BoardPowerScore::default();
        }

        let mut merged_traits = active_traits.clone();
        let mut derived: BTreeMap<String, u8> = BTreeMap::new();
        for u in &eff_units {
            if let Some(ch) = kb.get_champion(&u.name) {
                for t in &ch.traits {
                    *derived.entry(t.clone()).or_default() += 1;
                }
            }
        }
        for (t, cnt) in derived {
            let entry = merged_traits.entry(t).or_insert(0);
            *entry = (*entry).max(cnt);
        }

        let side = Self::compute_side_stats(kb, &eff_units, Some(&merged_traits));
        let unit_n = eff_units.len().max(1) as f32;
        let two_star_cnt = eff_units.iter().filter(|u| u.star == 2).count() as f32;
        let three_star_cnt = eff_units.iter().filter(|u| u.star >= 3).count() as f32;
        let two_star_ratio = two_star_cnt / unit_n;
        let three_star_ratio = three_star_cnt / unit_n;

        let star_cal = (1.0
            + two_star_ratio * (weights.two_star_mult - 1.0) * 0.65
            + three_star_ratio * (weights.three_star_mult - 1.0) * 1.15)
            .clamp(0.6, 1.8);

        let avg_ehp = if eff_units.is_empty() {
            0.0
        } else {
            (side.frontline_phys_ehp + side.frontline_magic_ehp) * 0.5
        };
        let eff_dps = if eff_units.is_empty() {
            0.0
        } else {
            let pen_p = if side.has_sunder { 1.25 } else { 1.0 };
            let pen_m = if side.has_shred { 1.25 } else { 1.0 };
            let burn_b = if side.has_burn { 1.10 } else { 1.0 };
            (side.raw_phys_dps * pen_p + side.raw_magic_dps * pen_m) * burn_b
        };

        let ehp_component = (avg_ehp / 360.0) * weights.ehp_weight * star_cal;
        let dps_component = (eff_dps / 24.0) * weights.dps_weight * star_cal;
        let unit_power = ehp_component + dps_component;

        // 装备贡献分（覆盖棋子已穿戴成装与左侧库存成装/散件）
        let mut raw_item_pts = 0.0f32;
        for it in eff_units
            .iter()
            .flat_map(|u| u.items.iter())
            .chain(extra_items.iter())
        {
            if it.trim().is_empty() {
                continue;
            }
            let canon = kb.canonicalize_item_name(it);
            if KnowledgeBase::is_base_component(&canon) {
                raw_item_pts += 1.5;
            } else if kb.emblem_trait_of_item(&canon).is_some() {
                raw_item_pts += 5.0;
            } else {
                raw_item_pts += 4.2;
            }
        }
        let item_power = raw_item_pts * weights.item_mult;

        // 真实激活羁绊贡献分（严格按赛季 traits.json 激活阈值与属性乘区动态计算）
        let mut raw_trait_pts = 0.0f32;
        for (tname, &cnt) in &merged_traits {
            let spec = UnitCompareEngine::parse_trait_spec(kb, tname);
            let min_req = spec.tiers.get(1).copied().unwrap_or(1).max(1);
            if cnt >= min_req {
                let tier_depth = spec
                    .tiers
                    .iter()
                    .skip(1)
                    .filter(|&&req| req > 0 && cnt >= req)
                    .count() as f32;
                let bv = UnitCompareEngine::resolve_active_trait_bonus(kb, tname, cnt);
                let stat_mag = (bv.damage_amp_pct * 0.08
                    + (bv.ad_pct + bv.ap_flat + bv.as_pct + bv.hp_pct) * 0.04
                    + (bv.armor + bv.mr) * 0.03)
                    .clamp(0.0, 7.5);
                raw_trait_pts += 2.6 + tier_depth * 2.1 + (cnt as f32) * 0.65 + stat_mag * 0.45;
            }
        }
        let trait_power = raw_trait_pts * weights.trait_tier_mult;

        let round1 = |v: f32| (v * 10.0).round() / 10.0;
        let total = round1((unit_power + item_power + trait_power).max(1.0));
        let cap_ref = Self::season_full_cap_raw_benchmark(kb, weights).max(35.0);
        let normalized_cap_score = round1((total / cap_ref) * 100.0);
        BoardPowerScore {
            total_score: total,
            normalized_cap_score,
            unit_power: round1(unit_power),
            item_power: round1(item_power),
            trait_power: round1(trait_power),
            ehp_component: round1(ehp_component),
            dps_component: round1(dps_component),
            two_star_ratio: (two_star_ratio * 100.0).round() / 100.0,
            three_star_ratio: (three_star_ratio * 100.0).round() / 100.0,
        }
    }

    /// 计算当前版本知识库标准成型阵（OP.GG+Blitz Top1 阵容全员成型带 BIS 神装）的原始物理总分作为 `100.0 分` 标尺
    pub fn season_full_cap_raw_benchmark(
        kb: &KnowledgeBase,
        weights: &CalibratedPowerWeights,
    ) -> f32 {
        if let Some(top_dk) = kb.opgg_decks.first()
            && !top_dk.final_units.is_empty()
        {
            let mut units = Vec::with_capacity(top_dk.final_units.len());
            let mut traits: BTreeMap<String, u8> = BTreeMap::new();
            for fu in &top_dk.final_units {
                let ch = kb.get_champion(&fu.name);
                let zone = if fu.row <= 2 || ch.is_some_and(|c| c.range <= 2) {
                    BoardCellZone::FrontCenter
                } else {
                    BoardCellZone::BackCenter
                };
                let mut u = UnitInstance::new(fu.name.clone(), fu.tier.clamp(1, 2), zone);
                u.items = fu.items.clone();
                if let Some(c) = ch {
                    for t in &c.traits {
                        *traits.entry(t.clone()).or_default() += 1;
                    }
                }
                units.push(u);
            }
            let side = Self::compute_side_stats(kb, &units, Some(&traits));
            let avg_ehp = (side.frontline_phys_ehp + side.frontline_magic_ehp) * 0.5;
            let pen_p = if side.has_sunder { 1.25 } else { 1.0 };
            let pen_m = if side.has_shred { 1.25 } else { 1.0 };
            let burn_b = if side.has_burn { 1.10 } else { 1.0 };
            let eff_dps = (side.raw_phys_dps * pen_p + side.raw_magic_dps * pen_m) * burn_b;
            let two_ratio = units.iter().filter(|u| u.star >= 2).count() as f32
                / (units.len().max(1) as f32);
            let star_cal =
                (1.0 + two_ratio * (weights.two_star_mult - 1.0) * 0.65).clamp(0.8, 1.6);
            let u_pow =
                ((avg_ehp / 360.0) * weights.ehp_weight + (eff_dps / 24.0) * weights.dps_weight)
                    * star_cal;
            let item_cnt: usize = units.iter().map(|u| u.items.len()).sum();
            let i_pow = (item_cnt.max(6) as f32) * 4.2 * weights.item_mult;
            let t_pow = 22.0 * weights.trait_tier_mult;
            return (u_pow + i_pow + t_pow).max(60.0);
        }
        115.0
    }

    /// 由赛季 `shop_odds` 与 `champions.json` 动态推导指定阶段/等级的全厅期望基准战力分（用于尚未看到任何对手时的客观参照线）
    pub fn stage_baseline_power(
        kb: &KnowledgeBase,
        stage: &str,
        level: u8,
        weights: &CalibratedPowerWeights,
    ) -> f32 {
        let major = stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        let std_lvl = crate::kb::SeasonPlayerDamageRules::expected_lobby_board_size(stage)
            .max(level as i32)
            .clamp(2, 10) as u8;
        let exp_cost = Self::expected_unit_cost_at_level(kb, std_lvl).round().clamp(1.0, 5.0) as u8;
        let two_star_slots = match major {
            1 => 0usize,
            2 => (std_lvl as usize) / 3,
            3 => (std_lvl as usize) / 2,
            4 => ((std_lvl as usize) * 2) / 3,
            _ => (std_lvl as usize).saturating_sub(1),
        };
        let mut bench_units = Vec::new();
        let front_ch = kb
            .champions
            .iter()
            .find(|c| c.cost == exp_cost && c.range <= 2)
            .or_else(|| kb.champions.first());
        let back_ch = kb
            .champions
            .iter()
            .find(|c| c.cost == exp_cost && c.range >= 3)
            .or(front_ch);
        for idx in 0..(std_lvl as usize) {
            let star = if idx < two_star_slots { 2 } else { 1 };
            if idx % 2 == 0 {
                if let Some(fc) = front_ch {
                    bench_units.push(UnitInstance::new(fc.name.clone(), star, BoardCellZone::FrontCenter));
                }
            } else if let Some(bc) = back_ch {
                bench_units.push(UnitInstance::new(bc.name.clone(), star, BoardCellZone::BackCenter));
            }
        }
        // 期望完整成装件数随大阶段自然增长
        let est_full_items = (major.saturating_sub(1) as usize) * 2;
        let mut dummy_items = Vec::new();
        if let Some(sample_full_item) = kb
            .items
            .iter()
            .find(|it| !KnowledgeBase::is_base_component(&it.name))
        {
            for _ in 0..est_full_items {
                dummy_items.push(sample_full_item.name.clone());
            }
        }
        let base_score = Self::score_board_power(
            kb,
            &bench_units,
            &BTreeMap::new(),
            &dummy_items,
            None,
            std_lvl,
            weights,
        );
        base_score.total_score.max(12.0)
    }

    fn expected_unit_cost_at_level(kb: &KnowledgeBase, level: u8) -> f32 {
        let key = level.clamp(2, 10).to_string();
        if let Some(odds) = kb.season_rules.shop_odds.get(&key) {
            let mut sum = 0.0f32;
            let mut w_total = 0.0f32;
            for (cost_str, &pct) in odds {
                if let Ok(c) = cost_str.parse::<u8>() {
                    let w = pct as f32;
                    sum += (c as f32) * w;
                    w_total += w;
                }
            }
            if w_total > 0.0 {
                return (sum / w_total).clamp(1.0, 5.0);
            }
        }
        ((level as f32) * 0.45).clamp(1.0, 4.5)
    }
    pub fn simulate_matchup(kb: &KnowledgeBase, board: &BoardState) -> CombatMatchupReport {
        let mut ally_traits = board.active_traits.clone();
        let mut derived_ally: BTreeMap<String, u8> = BTreeMap::new();
        for u in &board.ally_units {
            for t in kb.effective_traits_of(&u.name, &board.match_dynamic_traits) {
                *derived_ally.entry(t).or_default() += 1;
            }
        }
        for (t, cnt) in derived_ally {
            let entry = ally_traits.entry(t).or_insert(0);
            *entry = (*entry).max(cnt);
        }

        let mut enemy_traits: BTreeMap<String, u8> = BTreeMap::new();
        for u in &board.enemy_units {
            for t in kb.effective_traits_of(&u.name, &board.match_dynamic_traits) {
                *enemy_traits.entry(t).or_default() += 1;
            }
        }

        let ally = Self::compute_side_stats(kb, &board.ally_units, Some(&ally_traits));
        let enemy = Self::compute_side_stats(kb, &board.enemy_units, Some(&enemy_traits));

        // 穿透与抗性折算后的真实有效输出与前排崩溃时间 (Time-to-Collapse)
        let ally_pen_phys = if ally.has_sunder { 1.28 } else { 1.0 };
        let ally_pen_mag = if ally.has_shred { 1.28 } else { 1.0 };
        let enemy_pen_phys = if enemy.has_sunder { 1.28 } else { 1.0 };
        let enemy_pen_mag = if enemy.has_shred { 1.28 } else { 1.0 };

        let ally_burn_bonus = if ally.has_burn { 1.12 } else { 1.0 };
        let enemy_burn_bonus = if enemy.has_burn { 1.12 } else { 1.0 };

        let ally_eff_dps =
            (ally.raw_phys_dps * ally_pen_phys + ally.raw_magic_dps * ally_pen_mag) * ally_burn_bonus;
        let enemy_eff_dps =
            (enemy.raw_phys_dps * enemy_pen_phys + enemy.raw_magic_dps * enemy_pen_mag) * enemy_burn_bonus;

        // 按伤害构成加权敌我前排 EHP
        let ally_mag_ratio = (ally.raw_magic_dps / (ally.raw_phys_dps + ally.raw_magic_dps).max(1.0)).clamp(0.0, 1.0);
        let enemy_mag_ratio =
            (enemy.raw_magic_dps / (enemy.raw_phys_dps + enemy.raw_magic_dps).max(1.0)).clamp(0.0, 1.0);

        let enemy_weighted_ehp = enemy.frontline_magic_ehp * ally_mag_ratio
            + enemy.frontline_phys_ehp * (1.0 - ally_mag_ratio);
        let ally_weighted_ehp = ally.frontline_magic_ehp * enemy_mag_ratio
            + ally.frontline_phys_ehp * (1.0 - enemy_mag_ratio);

        let enemy_ttc = (enemy_weighted_ehp / ally_eff_dps.max(40.0)).clamp(2.0, 45.0);
        let ally_ttc = (ally_weighted_ehp / enemy_eff_dps.max(40.0)).clamp(2.0, 45.0);

        // 站位几何修正因子 (切后排威胁 & 同侧集火破点)
        let mut pos_bonus_pct: f32 = 0.0;
        let mut positioning_adjustments = Vec::new();
        let mut physics_reasons = Vec::new();

        // 1. 切后排威胁向量检测
        if enemy.has_backline_diver {
            let divers = enemy.diver_names.join("/");
            let target_escape = if ally.primary_carry_zone == BoardCellZone::BackLeft {
                "右底角(D7)或后排居中(D4)"
            } else {
                "左底角(D1)并用副坦贴身包夹"
            };
            pos_bonus_pct -= 9.0;
            positioning_adjustments.push(format!(
                "⚠️ 后排切入预警：敌方有【{divers}】具备绕过前排突脸能力！建议将主C【{}】从 {} 换至 {target_escape}，并在原底角放诱饵挂件吃第一波仇恨。",
                ally.primary_carry_name,
                ally.primary_carry_zone.label()
            ));
        }

        // 2. 同侧集火敌方薄弱前排侧检测
        let carry_side = ally.primary_carry_zone.side_index();
        if !board.enemy_units.is_empty() && carry_side != enemy.weakest_front_side && enemy.weakest_front_side != 0 {
            let rec_corner = if enemy.weakest_front_side < 0 {
                "左底角(D1)"
            } else {
                "右底角(D7)"
            };
            positioning_adjustments.push(format!(
                "🎯 集火效率优化：敌方前排薄弱口在{}，建议将【{}】与破甲挂件同步移至 {rec_corner} 同侧集火快速打开缺口形成多打少！",
                if enemy.weakest_front_side < 0 { "左侧" } else { "右侧" },
                ally.primary_carry_name
            ));
        } else if !board.enemy_units.is_empty() {
            pos_bonus_pct += 5.0;
            positioning_adjustments.push(format!(
                "✅ 当前集火站位合理：【{}】已对准敌方前排薄弱侧，保持破甲源与主C同侧站位。",
                ally.primary_carry_name
            ));
        }

        // 3. 破甲 / 减魔抗 / 重伤物理账单诊断
        if ally.raw_phys_dps > ally.raw_magic_dps * 1.3 && !ally.has_sunder && enemy.frontline_phys_ehp > 4500.0 {
            physics_reasons.push(
                "物理穿透缺失：我方以物理输出为主但无【轻语/薄暮法袍】，面对敌方高护甲前排实际伤害折损超 35%！".into(),
            );
        }
        if ally.raw_magic_dps > ally.raw_phys_dps * 1.3 && !ally.has_shred && enemy.frontline_magic_ehp > 4500.0 {
            physics_reasons.push(
                "法术减抗缺失：我方以魔法输出为主但无【离子火花/电刀】，击穿敌方魔抗前排耗时偏长！".into(),
            );
        }
        if !ally.has_burn {
            physics_reasons.push("重伤缺失提醒：我方暂无【日炎/鬼书/红Buff】，遇高回复坦克或汲取剑战士易被拖入加时反杀。".into());
        }

        physics_reasons.push(format!(
            "前排崩溃时间对比：我方前排预计可扛 {ally_ttc:.1} 秒 vs 敌方前排预计 {enemy_ttc:.1} 秒被击穿（首轮关键技能启动 {:.1}s）。",
            ally.fastest_first_cast_sec
        ));

        // 由 TTC 比值或【真实阶段战力基准线 + 激活羁绊深度 + 近期掉血动量】推演真实局势
        let (win_pct, verdict) = if board.enemy_units.is_empty() {
            Self::evaluate_stage_benchmark_situation(kb, board, &ally_traits, ally_weighted_ehp, ally_eff_dps)
        } else {
            let ttc_ratio = ally_ttc / enemy_ttc.max(0.5);
            let raw_win = (50.0 + (ttc_ratio.ln() * 34.0) + pos_bonus_pct).clamp(5.0, 96.0);
            let v = if raw_win >= 62.0 {
                format!(
                    "🟢 对抗推演占优 (预估胜率 {raw_win:.0}%)：我方击穿敌方前排快 {:.1} 秒",
                    (ally_ttc - enemy_ttc).abs()
                )
            } else if raw_win >= 42.0 {
                format!("🟡 势均力敌胜负看站位 (预估胜率 {raw_win:.0}%)：微调对位与集火可改写胜负")
            } else {
                format!(
                    "🔴 正面硬拼劣势 (预估胜率 {raw_win:.0}%)：我方前排将提前 {:.1} 秒崩溃，需靠对角换位或提质量破局",
                    (enemy_ttc - ally_ttc).abs()
                )
            };
            (raw_win, v)
        };

        let rounded_win = (win_pct * 10.0).round() / 10.0;
        let survival = Self::evaluate_survival_tolerance(kb, board, Some(rounded_win));
        if let Some(em_dir) = &survival.emergency_directive {
            physics_reasons.insert(0, em_dir.clone());
        }

        CombatMatchupReport {
            ally_stats: ally,
            enemy_stats: enemy,
            ally_effective_dps: ally_eff_dps.round(),
            enemy_effective_dps: enemy_eff_dps.round(),
            ally_frontline_ttc_sec: (ally_ttc * 10.0).round() / 10.0,
            enemy_frontline_ttc_sec: (enemy_ttc * 10.0).round() / 10.0,
            win_probability_pct: rounded_win,
            verdict,
            physics_reasons,
            positioning_adjustments,
            survival,
        }
    }

    /// 当阶段尚未识别或停留在初始 "1-1" 时，根据玩家真实等级与已损失血量反推合理所处阶段，彻底根绝“万年回退 2-1 固定掉 5 血”！
    pub fn resolve_effective_stage(board: &BoardState) -> String {
        let s = board.stage.trim();
        if !s.is_empty() && s != "1-1" {
            return s.to_string();
        }
        if let Some((last_st, _)) = board.hp_history.last()
            && !last_st.is_empty()
            && last_st != "1-1"
        {
            return last_st.clone();
        }
        if board.level >= 9 || board.hp <= 28 {
            "5-1".to_string()
        } else if board.level == 8 || board.hp <= 55 {
            "4-2".to_string()
        } else if board.level == 7 {
            "3-5".to_string()
        } else if board.level == 6 || board.hp <= 78 {
            "3-2".to_string()
        } else if board.level == 5 {
            "2-5".to_string()
        } else {
            "2-1".to_string()
        }
    }

    /// 生成从 `start_pvp_stage` 开始的未来连续真实 PVP 对战回合时间轴（自动跳过 X-4 选秀与 X-7 野怪轮）
    pub fn build_future_pvp_timeline(start_pvp_stage: &str, max_rounds: usize) -> Vec<String> {
        let major0 = crate::kb::SeasonPlayerDamageRules::stage_major(start_pvp_stage).max(2);
        let minor0 = start_pvp_stage
            .split_once('-')
            .and_then(|(_, r)| r.chars().next())
            .and_then(|c| c.to_digit(10))
            .unwrap_or(1)
            .clamp(1, 6);

        let mut seq = Vec::with_capacity(max_rounds);
        let mut maj = major0;
        let mut min = if minor0 == 4 { 5 } else { minor0 };
        while seq.len() < max_rounds && maj <= 8 {
            if matches!(min, 1 | 2 | 3 | 5 | 6) {
                seq.push(format!("{maj}-{min}"));
            }
            min += 1;
            if min == 4 {
                min = 5;
            } else if min >= 7 {
                maj += 1;
                min = 1;
            }
        }
        seq
    }

    /// 兰彻斯特平方律（Lanchester's Square Law）推算败北时敌方场上剩余存活棋子数：
    /// `k_surv = clamp(ceil(N_enemy * sqrt(1 - min(0.96, (S_ally / S_enemy)^2))), 1, N_enemy)`
    pub fn lanchester_surviving_enemies(
        ally_score: f32,
        enemy_score: f32,
        enemy_board_size: i32,
    ) -> i32 {
        let n = enemy_board_size.max(1);
        if enemy_score <= 0.1 {
            return (n + 1) / 2;
        }
        let ratio = (ally_score / enemy_score).clamp(0.05, 0.98);
        let rem_frac = (1.0 - (ratio * ratio).min(0.96)).max(0.04).sqrt();
        ((n as f32 * rem_frac).ceil() as i32).clamp(1, n)
    }

    /// 精确计算玩家失败扣血（兰彻斯特战力比剩余敌军 + 阶段基础伤）与跨阶段 PVP 时间轴逐轮累扣动态容错
    pub fn evaluate_survival_tolerance(
        kb: &KnowledgeBase,
        board: &BoardState,
        win_prob_hint: Option<f32>,
    ) -> SurvivalToleranceReport {
        use crate::economy::EconomyEngine;
        use crate::kb::SeasonPlayerDamageRules;

        let raw_stage = Self::resolve_effective_stage(board);
        let is_pve_breather = EconomyEngine::is_pve_stage(&raw_stage);
        // 若当前为 X-7 野怪回合，当轮不扣玩家血，生死容错时间轴从紧接的 (X+1)-1 PVP 回合起算！
        let eval_stage = if is_pve_breather && raw_stage.ends_with("-7") {
            let major = SeasonPlayerDamageRules::stage_major(&raw_stage);
            format!("{}-1", major + 1)
        } else if is_pve_breather {
            "2-1".to_string()
        } else {
            raw_stage.clone()
        };

        let dmg_rules = &kb.season_rules.player_damage_rules;
        let eval_major = SeasonPlayerDamageRules::stage_major(&eval_stage);
        let stage_base_dmg = dmg_rules.stage_base_for(&eval_stage);
        let lobby_std_size = SeasonPlayerDamageRules::expected_lobby_board_size(&eval_stage);
        let est_enemy_board_size = if !board.enemy_units.is_empty() {
            (board.enemy_units.len() as i32).max(lobby_std_size)
        } else {
            lobby_std_size
        };

        // 1. 计算基于版本知识库 100 分成型基准的敌我客观战力分 S_ally 与 S_enemy
        let default_weights = CalibratedPowerWeights::default();
        let cap_ref = Self::season_full_cap_raw_benchmark(kb, &default_weights).max(35.0);
        let ally_power = Self::score_ally_board(kb, board, &default_weights);
        let ally_raw = if ally_power.total_score > 1.5 {
            ally_power.total_score
        } else {
            // 若玩家刚进局尚未扫出具体单卡名，按当前人口与羁绊估算基础盘面分，并允许用 win_prob_hint 反推等效战力比
            let stage_base_raw =
                Self::stage_baseline_power(kb, &eval_stage, board.level, &default_weights);
            let wp_factor = win_prob_hint
                .map(|wp| ((wp - 50.0) / 36.0).exp().clamp(0.35, 1.45))
                .unwrap_or_else(|| {
                    let lvl_diff = board.level as i32 - lobby_std_size;
                    (1.0 + lvl_diff as f32 * 0.14).clamp(0.45, 1.35)
                });
            stage_base_raw * wp_factor
        };
        let enemy_now_raw = if !board.enemy_units.is_empty() {
            Self::score_units_or_counts(kb, &board.enemy_units, &BTreeMap::new(), &default_weights)
                .total_score
                .max(12.0)
        } else {
            Self::stage_baseline_power(
                kb,
                &eval_stage,
                est_enemy_board_size as u8,
                &default_weights,
            )
        };

        // 若外部显式传入了对抗 TTC 胜率提示，平滑对齐战力比使 TTC 站位克制效果同步反映到换怪数上
        let effective_ally_raw = if let Some(wp) = win_prob_hint {
            let implied_ratio = (0.32 + (wp / 100.0) * 0.90).clamp(0.25, 1.15);
            ally_raw * 0.65 + (enemy_now_raw * implied_ratio) * 0.35
        } else {
            ally_raw
        };

        let ally_cap100_score = ((effective_ally_raw / cap_ref) * 100.0 * 10.0).round() / 10.0;
        let enemy_cap100_score = ((enemy_now_raw / cap_ref) * 100.0 * 10.0).round() / 10.0;

        let mut est_surviving = Self::lanchester_surviving_enemies(
            effective_ally_raw,
            enemy_now_raw,
            est_enemy_board_size,
        );

        // 2. 融合屏幕 hp_history 最近一轮实测单败扣血，校准真实换怪存活率 bias
        let mut last_measured_loss: Option<(i32, i32)> = None;
        let mut measured_surv_ratio_bias: Option<f32> = None;
        if let Some((loss_st, loss_hp)) = board.last_single_round_hp_loss() {
            let surv_measured = dmg_rules.invert_surviving_units(&loss_st, loss_hp);
            last_measured_loss = Some((loss_hp, surv_measured));
            let prev_lobby_n = SeasonPlayerDamageRules::expected_lobby_board_size(&loss_st).max(1);
            let m_ratio = (surv_measured as f32 / prev_lobby_n as f32).clamp(0.15, 1.0);
            let loss_major = SeasonPlayerDamageRules::stage_major(&loss_st);
            if loss_major + 1 >= eval_major {
                measured_surv_ratio_bias = Some(m_ratio);
                let blended = ((est_surviving as f32) * 0.55
                    + (m_ratio * est_enemy_board_size as f32) * 0.45)
                    .round() as i32;
                est_surviving = blended.clamp(1, est_enemy_board_size);
            }
        }

        let min_close_loss_dmg = dmg_rules.loss_damage(&eval_stage, 1).max(1);
        let expected_loss_dmg = dmg_rules
            .loss_damage(&eval_stage, est_surviving)
            .max(min_close_loss_dmg);
        let max_wipeout_dmg = dmg_rules
            .loss_damage(&eval_stage, est_enemy_board_size)
            .max(expected_loss_dmg);

        // 3. 沿未来真实 PVP 回合时间轴（自动跨 2→3→4→5 阶段基础伤跳变与大厅人口成长，跳过选秀和野怪）逐场累扣至 HP <= 0！
        let hp = board.hp.clamp(1, 100);
        let timeline_stages = Self::build_future_pvp_timeline(&eval_stage, 18);

        let mut rem_hp = hp;
        let mut exact_lives = 0.0f32;
        let mut projected_elimination_stage = String::from("6-5+");
        let mut future_loss_trajectory = Vec::new();

        for (idx, st) in timeline_stages.iter().enumerate() {
            let st_n = if idx == 0 {
                est_enemy_board_size
            } else {
                SeasonPlayerDamageRules::expected_lobby_board_size(st)
                    .max(est_enemy_board_size.min(9))
            };
            let st_surv = if idx == 0 {
                est_surviving
            } else {
                let st_enemy_raw =
                    Self::stage_baseline_power(kb, st, st_n as u8, &default_weights).max(enemy_now_raw);
                let mut k =
                    Self::lanchester_surviving_enemies(effective_ally_raw, st_enemy_raw, st_n);
                if let Some(m_ratio) = measured_surv_ratio_bias {
                    k = (((k as f32) * 0.65 + (m_ratio * st_n as f32) * 0.35).round() as i32)
                        .clamp(1, st_n);
                }
                k
            };
            let st_dmg = dmg_rules.loss_damage(st, st_surv).max(1);
            let next_hp = rem_hp - st_dmg;
            if future_loss_trajectory.len() < 6 {
                future_loss_trajectory.push((st.clone(), st_dmg, next_hp.max(0)));
            }
            if rem_hp > st_dmg {
                exact_lives += 1.0;
                rem_hp = next_hp;
            } else {
                // 在当前回合 st 被斩杀出局：保留该轮致死前的残血比例 (0.1 ~ 1.0)，确保 1 击必死时 <= 1.0 波
                let frac = (rem_hp as f32 / st_dmg as f32).clamp(0.1, 1.0);
                exact_lives += frac;
                projected_elimination_stage = st.clone();
                rem_hp = 0;
                break;
            }
        }
        if rem_hp > 0 {
            let last_dmg = future_loss_trajectory
                .last()
                .map(|(_, d, _)| *d)
                .unwrap_or(15)
                .max(1);
            exact_lives += rem_hp as f32 / last_dmg as f32;
        }
        let expected_tolerance_lives = (exact_lives * 10.0).round() / 10.0;

        // 最坏满入可承受满编败场数（同样沿跨阶段真实满入线逐轮扣算）
        let mut worst_rem_hp = hp;
        let mut worst_case_lives = 0i32;
        for (idx, st) in timeline_stages.iter().enumerate() {
            let st_n = if idx == 0 {
                est_enemy_board_size
            } else {
                SeasonPlayerDamageRules::expected_lobby_board_size(st).max(est_enemy_board_size)
            };
            let wipe_dmg = dmg_rules.loss_damage(st, st_n).max(1);
            if worst_rem_hp > wipe_dmg {
                worst_case_lives += 1;
                worst_rem_hp -= wipe_dmg;
            } else {
                break;
            }
        }

        // 4. 四级动态容错状态机裁决（零固定血量硬编码，完全由跨阶段真实累扣波数与满入斩杀线驱动）
        let second_round_wipe = timeline_stages
            .get(1)
            .map(|st1| {
                dmg_rules.loss_damage(
                    st1,
                    SeasonPlayerDamageRules::expected_lobby_board_size(st1).max(est_enemy_board_size),
                )
            })
            .unwrap_or(max_wipeout_dmg);
        let heavy_recent_bleed =
            last_measured_loss.is_some_and(|(_, surv)| surv >= 6) && eval_major >= 3;
        let tier = if hp <= max_wipeout_dmg || expected_tolerance_lives <= 1.15 {
            SurvivalUrgencyTier::LastStandAllIn
        } else if hp <= expected_loss_dmg + second_round_wipe || expected_tolerance_lives <= 2.2 {
            SurvivalUrgencyTier::Emergency
        } else if expected_tolerance_lives <= 3.4 || heavy_recent_bleed {
            SurvivalUrgencyTier::Caution
        } else {
            SurvivalUrgencyTier::Healthy
        };

        let allowed_roll_gold_floor = if is_pve_breather {
            ((board.gold / 10) * 10).clamp(0, 50)
        } else {
            match tier {
                SurvivalUrgencyTier::Healthy => 50,
                SurvivalUrgencyTier::Caution => 30,
                SurvivalUrgencyTier::Emergency => 10,
                SurvivalUrgencyTier::LastStandAllIn => 0,
            }
        };

        let measured_note = if let Some((l_hp, l_surv)) = last_measured_loss {
            format!(" · 上败实测-{l_hp}HP(入{l_surv}只)")
        } else {
            String::new()
        };
        let formula_breakdown = format!(
            "{}战力{:.0}/{:.0} → 阶段{}基础{}+兰彻斯特敌存{}/{}只 = 本场败扣-{}HP(惜败-{}~满入-{}) · 连败预计{}出局{measured_note}",
            eval_stage,
            ally_cap100_score,
            enemy_cap100_score,
            eval_major,
            stage_base_dmg,
            est_surviving,
            est_enemy_board_size,
            expected_loss_dmg,
            min_close_loss_dmg,
            max_wipeout_dmg,
            projected_elimination_stage
        );

        let badge_short = match tier {
            SurvivalUrgencyTier::LastStandAllIn => {
                if is_pve_breather {
                    format!("🛡️野怪喘息·下轮0容错(满入-{max_wipeout_dmg}即死)")
                } else if hp <= min_close_loss_dmg {
                    format!("🔥绝境必死线·输1只-{min_close_loss_dmg}即死(ALL-IN 0G)")
                } else {
                    format!("🔥绝境生死线·满入-{max_wipeout_dmg}即死(ALL-IN 0G)")
                }
            }
            SurvivalUrgencyTier::Emergency => {
                format!(
                    "🚨紧急模式·余{expected_tolerance_lives:.1}场({projected_elimination_stage}危·败-{expected_loss_dmg}~-{max_wipeout_dmg})"
                )
            }
            SurvivalUrgencyTier::Caution => {
                format!(
                    "🟡警戒稳血·余{expected_tolerance_lives:.1}场({projected_elimination_stage}线·败-{expected_loss_dmg}~-{max_wipeout_dmg})"
                )
            }
            SurvivalUrgencyTier::Healthy => {
                format!(
                    "🟢可败~{expected_tolerance_lives:.1}场(本场败-{expected_loss_dmg}~-{max_wipeout_dmg})"
                )
            }
        };

        let emergency_directive = match tier {
            SurvivalUrgencyTier::LastStandAllIn => {
                if is_pve_breather {
                    Some(format!(
                        "🛡️【绝境野怪喘息窗 ({raw_stage})】：当前仅 {hp}HP，下轮 {eval_stage} 一旦被满入(-{max_wipeout_dmg}HP)即直接出局！因本轮野怪不掉玩家血，请暂保整十吃最后一轮利息+野怪法球，进 {eval_stage} 开战前必须花光至 0G 梭哈全部质量并合完所有散件！"
                    ))
                } else {
                    Some(format!(
                        "🔥【绝境生死模式 · 0容错 ALL-IN】：当前 {hp}HP ≤ 本阶段满入线(-{max_wipeout_dmg}HP = 基础{stage_base_dmg}+敌{est_enemy_board_size}只)，输一场惨败即在 {eval_stage} 当场出局！立即花光全部 {}G 至 0G 提星级/强拉人口、卖掉备战席非核心杂牌凑最后几刷、散件 100% 全合即战力装！",
                        board.gold
                    ))
                }
            }
            SurvivalUrgencyTier::Emergency => Some(format!(
                "🚨【紧急锁血模式 · 跨阶段仅余 ~{expected_tolerance_lives:.1} 场可败（不提质量预计 {projected_elimination_stage} 出局）】：当前 {hp}HP 面对 {eval_stage} 单败 -{expected_loss_dmg}~-{max_wipeout_dmg}HP！立即解除 50G 利息锁，允许破息下探至 10~20G 大搜二星主坦/主C稳血，散件即刻全合，多换 1 只怪即少扣 1 滴血！"
            )),
            SurvivalUrgencyTier::Caution if heavy_recent_bleed => Some(format!(
                "🟡【惨败止血预警】：上轮被敌方剩余 {} 只棋子血入！跨阶段仅余 ~{expected_tolerance_lives:.1} 场容错（连败预计 {projected_elimination_stage} 出局），严禁继续空城贪息，建议下探至 30G 补二星前排与破甲/日炎换怪减伤。",
                last_measured_loss.map(|(_, s)| s).unwrap_or(6)
            )),
            _ => None,
        };

        SurvivalToleranceReport {
            tier,
            is_pve_breather,
            eval_stage,
            stage_base_dmg,
            est_enemy_board_size,
            est_surviving_enemies: est_surviving,
            last_measured_loss,
            min_close_loss_dmg,
            expected_loss_dmg,
            max_wipeout_dmg,
            expected_tolerance_lives,
            worst_case_lives,
            projected_elimination_stage,
            future_loss_trajectory,
            ally_cap100_score,
            enemy_cap100_score,
            allowed_roll_gold_floor,
            badge_short,
            formula_breakdown,
            emergency_directive,
        }
    }

    fn compute_side_stats(
        kb: &KnowledgeBase,
        units: &[UnitInstance],
        traits_opt: Option<&BTreeMap<String, u8>>,
    ) -> SidePhysicsStats {
        let mut front_phys_ehp = 0.0f32;
        let mut front_mag_ehp = 0.0f32;
        let mut left_front_ehp = 0.0f32;
        let mut right_front_ehp = 0.0f32;
        let mut raw_phys_dps = 0.0f32;
        let mut raw_mag_dps = 0.0f32;
        let mut has_sunder = false;
        let mut has_shred = false;
        let mut has_burn = false;
        let mut fastest_cast = 18.0f32;
        let mut diver_names = Vec::new();
        let mut unit_dps_list: Vec<(String, f32, BoardCellZone, bool)> = Vec::new();

        // 零硬编码羁绊乘区：直接从当前激活赛季 traits.json 动态汇总各激活层级的真实伤害/攻防增益
        let mut team_bonus = TraitBonusVector::default();
        let trait_mult = if let Some(tr) = traits_opt {
            let mut active_synergies = 0usize;
            for (tname, &cnt) in tr {
                let bv = UnitCompareEngine::resolve_active_trait_bonus(kb, tname, cnt);
                if bv.damage_amp_pct > 0.0
                    || bv.ad_pct > 0.0
                    || bv.ap_flat > 0.0
                    || bv.as_pct > 0.0
                    || bv.hp_pct > 0.0
                    || bv.armor > 0.0
                {
                    active_synergies += 1;
                    team_bonus.add_assign(&bv);
                }
            }
            let offense_from_traits = (team_bonus.damage_amp_pct * 0.008
                + team_bonus.ad_pct * 0.004
                + team_bonus.ap_flat * 0.004
                + team_bonus.as_pct * 0.004)
                .clamp(0.0, 0.55);
            1.0 + (active_synergies as f32 * 0.025).min(0.20) + offense_from_traits
        } else {
            1.12
        };
        let team_hp_mult = 1.0 + (team_bonus.hp_pct * 0.005).clamp(0.0, 0.35);
        let team_resist_bonus = (team_bonus.armor + team_bonus.mr) * 0.25;

        for u in units {
            let star_idx = (u.star.clamp(1, 3) - 1) as usize;
            let ch_opt = kb.get_champion(&u.name);

            let mut hp = ch_opt.map(|c| c.hp_by_star[star_idx]).unwrap_or(1100.0 * u.star as f32) * team_hp_mult;
            let ad = ch_opt.map(|c| c.ad_by_star[star_idx]).unwrap_or(75.0 * u.star as f32);
            let mut armor = ch_opt.map(|c| c.armor).unwrap_or(45.0) + team_resist_bonus;
            let mut mr = ch_opt.map(|c| c.mr).unwrap_or(45.0) + team_resist_bonus;
            let base_as = ch_opt.map(|c| c.attack_speed).unwrap_or(0.75);
            let mut atk_spd = base_as;
            let start_mana = ch_opt.map(|c| c.start_mana).unwrap_or(0.0);
            let mut max_mana = ch_opt.map(|c| c.max_mana).unwrap_or(75.0);
            let range = ch_opt.map(|c| c.range).unwrap_or(1);
            let dmg_type = ch_opt.map(|c| c.damage_type.as_str()).unwrap_or("physical");
            let pattern = ch_opt.map(|c| c.targeting_pattern.as_str()).unwrap_or("front_focus");
            let (pulse_interval, converts_ad_as_to_ap) = ch_opt
                .map(|c| UnitCompareEngine::detect_special_caster_physics(kb, c))
                .unwrap_or((None, false));

            let mut item_dmg_mult = 1.0f32;
            let mut mana_per_atk = 10.0f32;
            let mut shield_and_sustain = 0.0f32;

            for it in &u.items {
                if it.contains("轻语") || it.contains("薄暮") {
                    has_sunder = true;
                }
                if it.contains("离子") || it.contains("电刃") || it.contains("电刀") {
                    has_shred = true;
                    mr += 25.0;
                }
                if it.contains("日炎") || it.contains("莫雷洛") || it.contains("鬼书") || it.contains("红霸符") {
                    has_burn = true;
                    hp += 250.0;
                }
                if it.contains("棘刺") || it.contains("反甲") {
                    armor += 65.0;
                }
                if it.contains("巨龙") || it.contains("龙牙") {
                    mr += 65.0;
                }
                if it.contains("狂徒") {
                    hp = (hp + 600.0) * 1.12;
                }
                if it.contains("石像鬼") || it.contains("板甲") {
                    armor += 45.0;
                    mr += 45.0;
                }
                if it.contains("朔极") || it.contains("青龙刀") {
                    mana_per_atk += 5.0;
                    item_dmg_mult += 0.15;
                }
                if it.contains("蓝霸符") {
                    max_mana = (max_mana - 10.0).max(20.0);
                    item_dmg_mult += 0.15;
                }
                if it.contains("狂暴之刃") || it.contains("羊刀") || it.contains("纳什") {
                    atk_spd *= 1.42;
                }
                if it.contains("无尽") || it.contains("珠光") || it.contains("法爆") || it.contains("死亡之刃") || it.contains("帽子") {
                    item_dmg_mult += 0.36;
                }
                if it.contains("汲取剑") || it.contains("饮血") || it.contains("泰坦") || it.contains("正义") || it.contains("科技枪") {
                    shield_and_sustain += hp * 0.25;
                    item_dmg_mult += 0.18;
                }
            }

            if converts_ad_as_to_ap && atk_spd > base_as {
                let extra_as_ratio = (atk_spd / base_as.max(0.4)) - 1.0;
                item_dmg_mult += extra_as_ratio * 0.75;
            }
            if pulse_interval.is_some() {
                // 脉冲护盾支援型核心（如娑娜）为全队前排提供额外持续护盾缓冲
                shield_and_sustain += hp * 0.35 * (u.star as f32);
            }

            let phys_ehp = hp * (1.0 + armor / 100.0) + shield_and_sustain;
            let mag_ehp = hp * (1.0 + mr / 100.0) + shield_and_sustain;

            if u.zone.is_frontline() || range <= 2 {
                front_phys_ehp += phys_ehp;
                front_mag_ehp += mag_ehp;
                if u.zone.side_index() < 0 {
                    left_front_ehp += (phys_ehp + mag_ehp) * 0.5;
                } else if u.zone.side_index() > 0 {
                    right_front_ehp += (phys_ehp + mag_ehp) * 0.5;
                }
            } else {
                // 后排在残局承担小部分承伤缓冲
                front_phys_ehp += phys_ehp * 0.25;
                front_mag_ehp += mag_ehp * 0.25;
            }

            let mana_gap = (max_mana - start_mana).max(0.0);
            let first_cast = if let Some(p_sec) = pulse_interval {
                p_sec
            } else if max_mana <= 10.0 {
                2.0
            } else {
                (mana_gap / (mana_per_atk * atk_spd).max(1.0)).clamp(1.0, 20.0)
            };
            fastest_cast = fastest_cast.min(first_cast);

            // 综合普攻与技能周期秒伤估算（支持娑娜类不普攻固定周期脉冲施法）
            let cost_factor = ch_opt.map(|c| 1.0 + (c.cost as f32) * 0.22).unwrap_or(1.5);
            let star_spell_mult = match u.star {
                1 => 1.0,
                2 => 1.65,
                _ => 9.5, // 三星高费质变倍率
            };
            let (auto_dps, spell_dps) = if let Some(p_sec) = pulse_interval {
                let speedup = (1.0 + (mana_per_atk - 10.0).max(0.0) * 0.05).clamp(1.0, 1.6);
                let eff_cycle = (p_sec / speedup).max(1.5);
                (0.0, (195.0 * cost_factor * star_spell_mult) / eff_cycle)
            } else {
                let spell_cycle = (max_mana / (mana_per_atk * atk_spd).max(1.0)).max(2.2);
                (ad * atk_spd, (145.0 * cost_factor * star_spell_mult) / spell_cycle)
            };
            let total_unit_dps = (auto_dps + spell_dps) * item_dmg_mult * trait_mult;

            match dmg_type {
                "magic" => {
                    raw_phys_dps += auto_dps * 0.35 * trait_mult;
                    raw_mag_dps += total_unit_dps * 0.88;
                }
                "mixed" | "true_mix" => {
                    raw_phys_dps += total_unit_dps * 0.52;
                    raw_mag_dps += total_unit_dps * 0.52;
                }
                _ => {
                    raw_phys_dps += total_unit_dps * 0.90;
                    raw_mag_dps += total_unit_dps * 0.10;
                }
            }

            if pattern == "backline_dive" {
                diver_names.push(u.name.clone());
            }
            unit_dps_list.push((u.name.clone(), total_unit_dps, u.zone, u.is_designated_carry));
        }

        // 若场上未配置任何单位，给一个基于基础默认值的安全兜底防止除零
        if units.is_empty() {
            front_phys_ehp = 3200.0;
            front_mag_ehp = 3200.0;
            raw_phys_dps = 220.0;
            raw_mag_dps = 180.0;
        }

        // 优先将标记为 designated_carry 的单位识别为主C，否则取秒伤最高者
        unit_dps_list.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| b.1.total_cmp(&a.1)));
        let (p_name, p_dps, p_zone, _) = unit_dps_list
            .first()
            .cloned()
            .unwrap_or_else(|| ("未指定主C".into(), 180.0, BoardCellZone::BackLeft, false));

        // 副 C 为除主 C 外秒伤最高者
        let mut rest: Vec<(String, f32)> = unit_dps_list.iter().skip(1).map(|x| (x.0.clone(), x.1)).collect();
        rest.sort_by(|a, b| b.1.total_cmp(&a.1));
        let (sec_name, sec_dps) = match rest.first() {
            Some((n, d)) => (Some(n.clone()), *d),
            None => (None, 0.0),
        };

        let weakest_front_side = if (left_front_ehp - right_front_ehp).abs() < 300.0 {
            0
        } else if left_front_ehp < right_front_ehp {
            -1
        } else {
            1
        };

        SidePhysicsStats {
            frontline_phys_ehp: front_phys_ehp.round(),
            frontline_magic_ehp: front_mag_ehp.round(),
            raw_phys_dps: raw_phys_dps.round(),
            raw_magic_dps: raw_mag_dps.round(),
            has_sunder,
            has_shred,
            has_burn,
            fastest_first_cast_sec: (fastest_cast * 10.0).round() / 10.0,
            primary_carry_name: p_name,
            primary_carry_dps: p_dps.round(),
            primary_carry_zone: p_zone,
            secondary_carry_name: sec_name,
            secondary_carry_dps: sec_dps.round(),
            has_backline_diver: !diver_names.is_empty(),
            diver_names,
            weakest_front_side,
        }
    }

    /// 零幻觉阶段基准局势评估：当尚未切到具体单个对手棋盘快照时，基于【真实阶段标准人口/战力线 + 左侧激活羁绊深度 + 近期掉血动量 + 跨阶段兰彻斯特真实容错】推演真实场面强弱！
    fn evaluate_stage_benchmark_situation(
        kb: &KnowledgeBase,
        board: &BoardState,
        ally_traits: &BTreeMap<String, u8>,
        ally_ehp: f32,
        ally_dps: f32,
    ) -> (f32, String) {
        let eff_stage = Self::resolve_effective_stage(board);
        let major = eff_stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        let expected_lvl =
            crate::kb::SeasonPlayerDamageRules::expected_lobby_board_size(&eff_stage) as f32;
        let expected_synergies = match major {
            1 => 1.0f32,
            2 => 2.2,
            3 => 3.5,
            4 => 4.6,
            5 => 5.5,
            _ => 6.0,
        };
        let bench_power = match major {
            1 => 1200.0f32,
            2 => 2700.0,
            3 => 6000.0,
            4 => 12800.0,
            5 => 18500.0,
            _ => 24000.0,
        };

        let mut score = 50.0f32;

        // 人口进度偏差
        let lvl_diff = (board.level as f32) - expected_lvl;
        score += (lvl_diff * 10.5).clamp(-22.0, 18.0);

        // 左侧真实激活羁绊成型度（仅计入真正达到该羁绊首档激活线以上的羁绊）
        let mut active_tier_weight = 0.0f32;
        for (tname, &cnt) in ally_traits {
            let spec = UnitCompareEngine::parse_trait_spec(kb, tname);
            let min_req = spec.tiers.get(1).copied().unwrap_or(1).max(1);
            if cnt >= min_req {
                active_tier_weight += 1.0 + ((cnt - min_req) as f32 * 0.35).min(1.4);
            }
        }
        if !ally_traits.is_empty() {
            score += ((active_tier_weight - expected_synergies) * 5.5).clamp(-15.0, 16.0);
        }

        // 若已知场上具体弈子物理战力，对比该阶段标准战力线
        if !board.ally_units.is_empty() {
            let my_power = ally_ehp + ally_dps * 12.0;
            let ratio = (my_power / bench_power.max(500.0)).clamp(0.35, 2.2);
            score += ratio.ln() * 18.0;
        }

        // 近期真实掉血动量校准
        let recent_drop = board.recent_hp_drop();
        if board.hp_history.len() >= 2 {
            if recent_drop == 0 {
                score += 13.0;
            } else if recent_drop >= 18 {
                score -= 16.0;
            } else if recent_drop >= 10 {
                score -= 7.0;
            }
        } else if major >= 4 && board.hp <= 42 {
            score -= 10.0;
        }

        let win_pct = score.clamp(16.0, 88.0);
        let surv = Self::evaluate_survival_tolerance(kb, board, Some(win_pct));
        let lives_left = surv.expected_tolerance_lives;
        let trait_summary = if ally_traits.is_empty() {
            format!("Lv.{}", board.level)
        } else {
            let top_tr: Vec<String> = ally_traits
                .iter()
                .take(3)
                .map(|(k, v)| format!("{v}{k}"))
                .collect();
            format!("Lv.{} · {}", board.level, top_tr.join("/"))
        };

        let verdict = if win_pct >= 62.0 {
            format!(
                "🟢 场面质量占优 (阶段胜算 ~{win_pct:.0}% | {trait_summary} | 可败 ~{lives_left:.1} 场)：可安心吃满整十利息按节奏拉级"
            )
        } else if win_pct >= 45.0 {
            format!(
                "🟡 场面处于阶段均势线 (阶段胜算 ~{win_pct:.0}% | {trait_summary} | 本场若败-{}HP·余~{lives_left:.1}场)：保利息过渡至锁血回合启动",
                surv.expected_loss_dmg
            )
        } else {
            format!(
                "🔴 场面低于 {} 战力线 (胜算 ~{win_pct:.0}% | 本场预计败扣-{}HP | 仅剩 ~{lives_left:.1} 场容错·预计{}危)：需在锁血节点及时提二星止血！",
                eff_stage, surv.expected_loss_dmg, surv.projected_elimination_stage
            )
        };

        (win_pct, verdict)
    }
}
