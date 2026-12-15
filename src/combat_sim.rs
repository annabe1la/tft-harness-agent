use crate::kb::KnowledgeBase;
use crate::state::{BoardCellZone, BoardState, UnitInstance};
use crate::unit_compare::{TraitBonusVector, UnitCompareEngine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
}

pub struct CombatSimulator;

impl CombatSimulator {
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

        CombatMatchupReport {
            ally_stats: ally,
            enemy_stats: enemy,
            ally_effective_dps: ally_eff_dps.round(),
            enemy_effective_dps: enemy_eff_dps.round(),
            ally_frontline_ttc_sec: (ally_ttc * 10.0).round() / 10.0,
            enemy_frontline_ttc_sec: (enemy_ttc * 10.0).round() / 10.0,
            win_probability_pct: (win_pct * 10.0).round() / 10.0,
            verdict,
            physics_reasons,
            positioning_adjustments,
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

    /// 零幻觉阶段基准局势评估：当尚未切到具体单个对手棋盘快照时，基于【真实阶段标准人口/战力线 + 左侧激活羁绊深度 + 近期掉血动量 + 剩余生命容错波数】推演真实场面强弱！
    fn evaluate_stage_benchmark_situation(
        kb: &KnowledgeBase,
        board: &BoardState,
        ally_traits: &BTreeMap<String, u8>,
        ally_ehp: f32,
        ally_dps: f32,
    ) -> (f32, String) {
        let major = board.stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2);
        let minor = board.stage.chars().nth(2).and_then(|c| c.to_digit(10)).unwrap_or(1);

        // 1. 当前阶段全厅平均基准人口、平均单波入血量与期望激活羁绊数
        let (expected_lvl, avg_loss_per_defeat, expected_synergies, bench_power) = match (major, minor) {
            (1, _) => (3.0f32, 3.0f32, 1.0f32, 1200.0f32),
            (2, 1..=3) => (4.0, 5.0, 2.0, 2200.0),
            (2, _) => (5.0, 6.0, 2.5, 3200.0),
            (3, 1..=3) => (6.0, 8.5, 3.2, 5200.0),
            (3, _) => (6.6, 10.0, 3.8, 6800.0),
            (4, 1..=3) => (7.8, 13.5, 4.5, 11500.0),
            (4, _) => (8.0, 15.0, 5.0, 13800.0),
            (5, _) => (8.7, 17.5, 5.5, 18500.0),
            _ => (9.3, 21.0, 6.0, 24000.0),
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

        // 近期真实掉血动量校准（最真实的实战反馈）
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
        let lives_left = ((board.hp.max(1) as f32) / avg_loss_per_defeat).ceil() as i32;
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
                "🟢 场面质量占优 (阶段胜算 ~{win_pct:.0}% | {trait_summary} | 容错 ~{lives_left} 波)：可安心吃满整十利息按节奏拉级"
            )
        } else if win_pct >= 45.0 {
            format!(
                "🟡 场面处于阶段均势线 (阶段胜算 ~{win_pct:.0}% | {trait_summary} | 容错 ~{lives_left} 波)：保利息过渡至锁血回合启动"
            )
        } else {
            format!(
                "🔴 场面低于 {} 阶段战力线 (胜算 ~{win_pct:.0}% | 近期掉血{}HP | 仅剩 ~{lives_left} 波容错)：需在锁血节点及时提二星止血！",
                board.stage, recent_drop
            )
        };

        (win_pct, verdict)
    }
}
