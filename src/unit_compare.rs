use crate::config::build_proxied_client;
use crate::kb::{ChampionData, ItemData, KnowledgeBase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecommendedItemProfile {
    pub core_items: Vec<String>,
    pub alt_items: Vec<String>,
    pub source_badge: String,
}

#[derive(Debug, Clone, Default)]
pub struct TraitBonusVector {
    pub hp_pct: f32,
    pub hp_flat: f32,
    pub shield_flat: f32,
    pub armor: f32,
    pub mr: f32,
    pub damage_reduction_pct: f32,
    pub omnivamp_pct: f32,
    pub ad_pct: f32,
    pub ap_flat: f32,
    pub as_pct: f32,
    pub damage_amp_pct: f32,
    pub crit_rate_pct: f32,
    pub crit_dmg_pct: f32,
    pub mana_regen: f32,
    pub mana_cost_reduce_pct: f32,
}

impl TraitBonusVector {
    pub fn add_assign(&mut self, rhs: &Self) {
        self.hp_pct += rhs.hp_pct;
        self.hp_flat += rhs.hp_flat;
        self.shield_flat += rhs.shield_flat;
        self.armor += rhs.armor;
        self.mr += rhs.mr;
        self.damage_reduction_pct = (self.damage_reduction_pct + rhs.damage_reduction_pct).min(68.0);
        self.omnivamp_pct += rhs.omnivamp_pct;
        self.ad_pct += rhs.ad_pct;
        self.ap_flat += rhs.ap_flat;
        self.as_pct += rhs.as_pct;
        self.damage_amp_pct += rhs.damage_amp_pct;
        self.crit_rate_pct += rhs.crit_rate_pct;
        self.crit_dmg_pct += rhs.crit_dmg_pct;
        self.mana_regen += rhs.mana_regen;
        self.mana_cost_reduce_pct = (self.mana_cost_reduce_pct + rhs.mana_cost_reduce_pct).min(45.0);
    }

    pub fn summary_tags(&self) -> String {
        let mut parts = Vec::new();
        if self.hp_pct > 0.1 {
            parts.push(format!("+{:.0}%生命", self.hp_pct));
        }
        if self.hp_flat > 1.0 {
            parts.push(format!("+{:.0}生命", self.hp_flat));
        }
        if self.shield_flat > 1.0 {
            parts.push(format!("+{:.0}护盾", self.shield_flat));
        }
        if self.armor > 0.5 || self.mr > 0.5 {
            if (self.armor - self.mr).abs() < 1.0 {
                parts.push(format!("+{:.0}双抗", self.armor));
            } else {
                parts.push(format!("+{:.0}护甲/+{:.0}魔抗", self.armor, self.mr));
            }
        }
        if self.damage_reduction_pct > 0.1 {
            parts.push(format!("+{:.0}%减伤", self.damage_reduction_pct));
        }
        if self.ad_pct > 0.1 {
            parts.push(format!("+{:.0}%攻击", self.ad_pct));
        }
        if self.ap_flat > 0.1 {
            parts.push(format!("+{:.0}法强", self.ap_flat));
        }
        if self.as_pct > 0.1 {
            parts.push(format!("+{:.0}%攻速", self.as_pct));
        }
        if self.damage_amp_pct > 0.1 {
            parts.push(format!("+{:.0}%增伤", self.damage_amp_pct));
        }
        if self.crit_rate_pct > 0.1 {
            parts.push(format!("+{:.0}%暴击", self.crit_rate_pct));
        }
        if self.omnivamp_pct > 0.1 {
            parts.push(format!("+{:.0}%全能吸血", self.omnivamp_pct));
        }
        if self.mana_regen > 0.1 {
            parts.push(format!("+{:.1}回蓝/s", self.mana_regen));
        }
        if parts.is_empty() {
            "无属性加成".into()
        } else {
            parts.join(" · ")
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedTraitSpec {
    pub clean_overview: String,
    pub tiers: Vec<u8>,
    pub tier_snippets: BTreeMap<u8, String>,
    pub tier_bonuses: BTreeMap<u8, TraitBonusVector>,
}

#[derive(Debug, Clone)]
pub struct UnitSimSnapshot {
    pub name: String,
    pub cost: u8,
    pub star: u8,
    pub role: String,
    pub damage_type: String,
    pub range: u8,
    pub start_mana: f32,
    pub max_mana: f32,
    pub skill_name: String,
    pub clean_skill_desc: String,

    pub final_hp: f32,
    pub final_shield: f32,
    pub final_ad: f32,
    pub final_ap: f32,
    pub final_as: f32,
    pub final_armor: f32,
    pub final_mr: f32,
    pub damage_amp_pct: f32,
    pub damage_reduction_pct: f32,
    pub has_sunder: bool,
    pub has_shred: bool,

    pub phys_ehp: f32,
    pub magic_ehp: f32,
    pub avg_ehp: f32,
    pub auto_attack_dps: f32,
    pub skill_cast_damage: f32,
    pub first_cast_sec: f32,
    pub spell_cycle_sec: f32,
    pub cycle_dps: f32,
    pub combat_power: f32,

    pub active_trait_summary: String,
}

#[derive(Debug, Clone)]
pub struct UnitComparisonReport {
    pub ttk_a_kills_b_sec: f32,
    pub ttk_b_kills_a_sec: f32,
    pub duel_winner_headline: String,
    pub tactical_takeaway: String,
}

pub struct UnitCompareEngine;

impl UnitCompareEngine {
    /// 将腾讯官方描述中的 %i:scale...% 内部占位符与重复的 (2)(2) 标记清洗为清爽易读的中文
    pub fn humanize_official_text(raw: &str) -> String {
        let mut s = raw.to_string();
        for (tok, cn) in [
            ("%%i:scaleHealth%", "%最大生命值"),
            ("%i:scaleHealth%", "生命值"),
            ("%%i:scaleDA%", "%伤害增幅"),
            ("%i:scaleDA%", "伤害增幅"),
            ("%%i:scaleAD%", "%攻击力"),
            ("%i:scaleAD%", "攻击力"),
            ("%%i:scaleAP%", "%法术强度"),
            ("%i:scaleAP%", "法术强度"),
            ("%%i:scaleAS%", "%攻击速度"),
            ("%i:scaleAS%", "攻击速度"),
            ("%i:scaleArmor%%i:scaleMR%", "护甲与魔抗"),
            ("%i:scaleArmor%", "护甲"),
            ("%i:scaleMR%", "魔抗"),
            ("%%i:scaleDR%", "%伤害减免"),
            ("%i:scaleDR%", "伤害减免"),
            ("%%i:scaleSV%", "%全能吸血"),
            ("%i:scaleSV%", "全能吸血"),
            ("%%i:scaleCrit%", "%暴击率"),
            ("%i:scaleCrit%", "暴击率"),
            ("%%i:scaleCritMult%", "%暴击伤害"),
            ("%i:scaleCritMult%", "暴击伤害"),
            ("%i:scaleManaRegen%", "法力回复"),
            ("%i:scaleRange%", "攻击距离"),
            ("%i:star%", "总星级"),
            ("%i:goldCoins%", "金币"),
        ] {
            s = s.replace(tok, cn);
        }
        for n in 1..=25 {
            let dup = format!("({n})({n})");
            let single = format!("({n})");
            if s.contains(&dup) {
                s = s.replace(&dup, &single);
            }
        }
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// 离线双层推荐装备引擎（100% 弈子全覆盖，且确保所有推荐装备均存在于当前赛季 items.json 拥有高清贴图）
    pub fn recommend_items_local(kb: &KnowledgeBase, champ_name: &str) -> RecommendedItemProfile {
        let Some(champ) = kb.get_champion(champ_name) else {
            return RecommendedItemProfile::default();
        };

        // 第一层：从当前版本 OP.GG 高分段阵容库中按阵容强度加权聚合该弈子的真实穿戴装备
        let mut freq: BTreeMap<String, f32> = BTreeMap::new();
        let mut deck_hits = 0usize;
        for dk in &kb.opgg_decks {
            for u in &dk.final_units {
                if u.name == champ_name && !u.items.is_empty() {
                    deck_hits += 1;
                    let weight = (5.2 - dk.avg_placement).clamp(0.5, 2.5);
                    for it in &u.items {
                        // 过滤转职纹章，优先推荐通用可合成神装
                        if !it.contains("纹章") && !it.contains("冕") || it == "冕卫" {
                            *freq.entry(it.clone()).or_default() += weight;
                        }
                    }
                }
            }
        }

        let mut ranked: Vec<(String, f32)> = freq.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        if ranked.len() >= 3 {
            let core: Vec<String> = ranked.iter().take(3).map(|(k, _)| k.clone()).collect();
            let mut alt: Vec<String> = ranked.iter().skip(3).take(3).map(|(k, _)| k.clone()).collect();
            let fallback = Self::derive_first_principles_items(kb, champ);
            for fb in fallback.core_items.into_iter().chain(fallback.alt_items) {
                if alt.len() >= 2 {
                    break;
                }
                if !core.contains(&fb) && !alt.contains(&fb) {
                    alt.push(fb);
                }
            }
            return RecommendedItemProfile {
                core_items: core,
                alt_items: alt,
                source_badge: format!("OP.GG 高胜率阵容神装 ({deck_hits}套主流构筑选用)"),
            };
        }

        // 第二层：基于棋子定位 (role) + 蓝条长度 (max_mana) + 伤害类型 (damage_type) 的第一性原理推导
        Self::derive_first_principles_items(kb, champ)
    }

    fn resolve_existing_item_name(kb: &KnowledgeBase, candidates: &[&str]) -> Option<String> {
        for cand in candidates {
            if kb.get_item(cand).is_some() {
                return Some((*cand).to_string());
            }
        }
        // 模糊包含兜底（兼容不同赛季装备译名微调，如 饮血剑 vs 汲取剑）
        for cand in candidates {
            if let Some(found) = kb
                .items
                .iter()
                .find(|it| !it.name.contains("光明") && it.name.contains(cand))
            {
                return Some(found.name.clone());
            }
        }
        None
    }

    fn derive_first_principles_items(kb: &KnowledgeBase, champ: &ChampionData) -> RecommendedItemProfile {
        let role = champ.role.as_str();
        let (pulse_sec, converts_ad_as) = Self::detect_special_caster_physics(kb, champ);
        if pulse_sec.is_some() && converts_ad_as {
            let groups: Vec<&[&str]> = vec![
                &["朔极之矛", "蓝霸符"],
                &["大天使之杖", "灭世者的死亡之帽"],
                &["鬼索的狂暴之刃", "纳什之牙"],
                &["珠光护手", "海克斯科技枪刃"],
                &["适应性头盔", "莫雷洛秘典"],
            ];
            let mut picked = Vec::new();
            for g in groups {
                if let Some(name) = Self::resolve_existing_item_name(kb, g)
                    && !picked.contains(&name)
                {
                    picked.push(name);
                }
            }
            return RecommendedItemProfile {
                core_items: picked.iter().take(3).cloned().collect(),
                alt_items: picked.into_iter().skip(3).take(2).collect(),
                source_badge: "机制适配神装 (脉冲施法 · 攻速/攻击全转法强)".into(),
            };
        }
        let is_magic = champ.damage_type == "magic" || role.contains("魔法") || role.contains("法");
        let is_tank = role.contains("坦克");
        let is_fighter_or_assassin =
            role.contains("战士") || role.contains("刺客") || (champ.range <= 2 && !is_tank);

        let groups: Vec<&[&str]> = if is_tank && is_magic {
            vec![
                &["狂徒铠甲"],
                &["石像鬼石板甲", "冕卫"],
                &["离子火花", "冕卫", "振奋盔甲"],
                &["日炎斗篷", "巨龙之爪"],
                &["棘刺背心", "适应性头盔"],
            ]
        } else if is_tank {
            vec![
                &["狂徒铠甲"],
                &["棘刺背心", "石像鬼石板甲"],
                &["薄暮法袍", "巨龙之爪"],
                &["日炎斗篷", "振奋盔甲"],
                &["石像鬼石板甲", "救赎"],
            ]
        } else if is_fighter_or_assassin && is_magic {
            vec![
                &["饮血剑", "汲取剑", "正义之手"],
                &["泰坦的坚决", "冕卫"],
                &["珠光护手", "大天使之杖"],
                &["正义之手", "夜之锋刃"],
                &["离子火花", "海克斯科技枪刃"],
            ]
        } else if is_fighter_or_assassin {
            vec![
                &["饮血剑", "汲取剑"],
                &["泰坦的坚决"],
                &["斯特拉克的挑战护手", "夜之锋刃"],
                &["无尽之刃", "正义之手"],
                &["最后的轻语", "水银"],
            ]
        } else if is_magic {
            if champ.max_mana <= 65.0 {
                vec![
                    &["蓝霸符", "朔极之矛"],
                    &["珠光护手"],
                    &["纳什之牙", "巨杀", "巨人捕手"],
                    &["莫雷洛秘典", "虚空之杖"],
                    &["海克斯科技枪刃", "大天使之杖"],
                ]
            } else {
                vec![
                    &["朔极之矛"],
                    &["珠光护手"],
                    &["纳什之牙", "大天使之杖"],
                    &["虚空之杖", "莫雷洛秘典"],
                    &["海克斯科技枪刃", "鬼索的狂暴之刃"],
                ]
            }
        } else if champ.attack_speed >= 0.75 || champ.max_mana >= 75.0 {
            vec![
                &["鬼索的狂暴之刃"],
                &["无尽之刃"],
                &["最后的轻语"],
                &["死亡之刃", "巨人捕手"],
                &["海克斯科技枪刃", "朔极之矛"],
            ]
        } else {
            vec![
                &["无尽之刃"],
                &["最后的轻语"],
                &["朔极之矛", "死亡之刃"],
                &["死亡之刃", "巨人捕手"],
                &["鬼索的狂暴之刃", "夜之锋刃"],
            ]
        };

        let mut picked = Vec::new();
        for g in groups {
            if let Some(name) = Self::resolve_existing_item_name(kb, g)
                && !picked.contains(&name)
            {
                picked.push(name);
            }
        }

        let core_items: Vec<String> = picked.iter().take(3).cloned().collect();
        let alt_items: Vec<String> = picked.into_iter().skip(3).take(2).collect();
        let role_lbl = if champ.role.is_empty() {
            if is_magic { "法系输出" } else { "物理核心" }
        } else {
            &champ.role
        };

        RecommendedItemProfile {
            core_items,
            alt_items,
            source_badge: format!(
                "机制适配神装 ({role_lbl} · 蓝条 {:.0}/{:.0})",
                champ.start_mana, champ.max_mana
            ),
        }
    }

    /// 按需实时向 OP.GG MCP 查询指定弈子的百万场排位 Top 出装榜
    pub fn fetch_opgg_champion_builds_realtime(
        kb: &KnowledgeBase,
        champ_name: &str,
        proxy_url: &str,
    ) -> Result<RecommendedItemProfile, String> {
        let champ = kb
            .get_champion(champ_name)
            .ok_or_else(|| format!("未在当前版本找到弈子 {champ_name}"))?;
        if champ.en_name.trim().is_empty() {
            return Err(format!("弈子【{champ_name}】缺少英文 ID，无法查询 OP.GG 单卡接口"));
        }

        let client = build_proxied_client(proxy_url, 12)?;
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "tft_get_champion_item_build",
                "arguments": {
                    "champion_id": champ.en_name,
                    "client_app": "TFTHarnessAgent/0.6"
                }
            }
        });

        let raw_body = client
            .post("https://mcp-api.op.gg/mcp")
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .send()
            .map_err(|e| format!("查询 OP.GG 单卡出装失败: {e}"))?
            .text()
            .map_err(|e| e.to_string())?;

        let json_slice = if raw_body.trim_start().starts_with('{') {
            raw_body.trim()
        } else {
            raw_body
                .lines()
                .find_map(|line| line.trim().strip_prefix("data:").map(str::trim))
                .unwrap_or(raw_body.trim())
        };

        let outer: Value = serde_json::from_str(json_slice).map_err(|e| e.to_string())?;
        let inner_txt = outer
            .get("result")
            .and_then(|r| r.get("content"))
            .and_then(|c| c.get(0))
            .and_then(|c0| c0.get("text"))
            .and_then(|t| t.as_str())
            .ok_or_else(|| "OP.GG 未返回该弈子出装数据（可能非当季排位弈子）".to_string())?;

        let inner: Value = serde_json::from_str(inner_txt).map_err(|e| e.to_string())?;
        let arr = inner
            .get("data")
            .and_then(|d| d.as_array())
            .filter(|a| !a.is_empty())
            .ok_or_else(|| format!("OP.GG 暂无【{champ_name}】的排位出装统计"))?;

        // 优先挑选不含转职纹章/神器的常规可合成 Top 1 三件套
        let best_entry = arr
            .iter()
            .find(|e| {
                e.get("itemNames")
                    .and_then(|ia| ia.as_array())
                    .is_some_and(|ia| {
                        ia.iter().all(|x| {
                            let s = x.as_str().unwrap_or("");
                            !s.contains("Emblem") && !s.contains("Artifact")
                        })
                    })
            })
            .unwrap_or(&arr[0]);

        let core_items: Vec<String> = best_entry
            .get("itemNames")
            .and_then(|ia| ia.as_array())
            .map(|ia| {
                ia.iter()
                    .filter_map(|x| x.as_str())
                    .map(|ek| kb.translate_en_item(ek))
                    .collect()
            })
            .unwrap_or_default();

        let avg_place = best_entry
            .get("avgPlacement")
            .and_then(|v| v.as_f64())
            .unwrap_or(4.0);
        let top4 = best_entry
            .get("top4Rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.55)
            * 100.0;
        let matches = best_entry
            .get("itemCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        let mut alt_items = Vec::new();
        for entry in arr.iter().skip(1).take(5) {
            if let Some(ia) = entry.get("itemNames").and_then(|x| x.as_array()) {
                for x in ia {
                    if let Some(ek) = x.as_str() {
                        if ek.contains("Emblem") {
                            continue;
                        }
                        let cn = kb.translate_en_item(ek);
                        if !core_items.contains(&cn) && !alt_items.contains(&cn) {
                            alt_items.push(cn);
                        }
                    }
                }
            }
            if alt_items.len() >= 3 {
                break;
            }
        }

        Ok(RecommendedItemProfile {
            core_items,
            alt_items,
            source_badge: format!(
                "OP.GG 实时单卡榜 (均排 {avg_place:.2} · 前四 {top4:.1}% · {matches}场)"
            ),
        })
    }

    /// 零硬编码：从弈子技能与专属羁绊文本中自动识别“无法普攻固定周期脉冲施法”及“额外攻击/攻速转化为法强”物理特性（如娑娜）
    pub fn detect_special_caster_physics(kb: &KnowledgeBase, champ: &ChampionData) -> (Option<f32>, bool) {
        let mut combined = champ.skill_desc.clone();
        for t in &champ.traits {
            if let Some(td) = kb.get_trait(t) {
                combined.push(' ');
                combined.push_str(&td.desc);
            }
        }
        let pulse_interval = if combined.contains("无法攻击") {
            let mut found = 3.0f32;
            if let Some(idx) = combined.find("每") {
                let tail = &combined[idx + "每".len()..];
                let num_s: String = tail
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(sec) = num_s.parse::<f32>()
                    && (0.5..=12.0).contains(&sec)
                {
                    found = sec;
                }
            }
            Some(found)
        } else {
            None
        };
        let converts_ad_as_to_ap = combined.contains("攻击力和攻击速度转化为法术")
            || combined.contains("物理加成和攻击速度转化为法术");
        (pulse_interval, converts_ad_as_to_ap)
    }

    /// 给定当前版本某羁绊的激活人数 count，动态解析并返回已激活最高档位的真实属性增益向量
    pub fn resolve_active_trait_bonus(kb: &KnowledgeBase, trait_name: &str, count: u8) -> TraitBonusVector {
        if count == 0 {
            return TraitBonusVector::default();
        }
        let spec = Self::parse_trait_spec(kb, trait_name);
        let best_tier = spec
            .tiers
            .iter()
            .copied()
            .filter(|&t| t > 0 && t <= count)
            .max()
            .unwrap_or(0);
        spec.tier_bonuses
            .get(&best_tier)
            .cloned()
            .unwrap_or_default()
    }

    /// 动态解析某条羁绊在当前版本中的所有激活档位 (如 [0, 2, 4, 6]) 与各档位真实属性加成
    pub fn parse_trait_spec(kb: &KnowledgeBase, trait_name: &str) -> ParsedTraitSpec {
        let raw_desc = kb
            .get_trait(trait_name)
            .map(|t| t.desc.as_str())
            .unwrap_or("");
        let clean = Self::humanize_official_text(raw_desc);

        // 扫描所有形如 "(2)" / "(4)" 的档位标记及其字节偏移
        let mut markers: Vec<(u8, usize, usize)> = Vec::new();
        let bytes = clean.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'(' {
                let start = i;
                i += 1;
                let num_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i > num_start
                    && i < bytes.len()
                    && bytes[i] == b')'
                    && let Ok(tier) = clean[num_start..i].parse::<u8>()
                    && (1..=25).contains(&tier)
                {
                    markers.push((tier, start, i + 1));
                }
            }
            i += 1;
        }

        let mut tiers = vec![0u8];
        let mut tier_snippets = BTreeMap::new();
        let mut tier_bonuses = BTreeMap::new();
        tier_snippets.insert(0, "未激活该羁绊".into());
        tier_bonuses.insert(0, TraitBonusVector::default());

        let overview = if let Some((_, first_pos, _)) = markers.first() {
            clean[..*first_pos].trim().to_string()
        } else {
            clean.clone()
        };

        if markers.is_empty() {
            tiers.extend([2, 4, 6]);
            for (idx, t) in [2u8, 4, 6].into_iter().enumerate() {
                let mut bv = TraitBonusVector::default();
                bv.damage_amp_pct = (idx as f32 + 1.0) * 8.0;
                bv.hp_pct = (idx as f32 + 1.0) * 6.0;
                tier_snippets.insert(t, format!("({t}) 通用羁绊层级增益"));
                tier_bonuses.insert(t, bv);
            }
        } else {
            for idx in 0..markers.len() {
                let (tier, _, content_start) = markers[idx];
                let content_end = markers
                    .get(idx + 1)
                    .map(|(_, next_start, _)| *next_start)
                    .unwrap_or(clean.len());
                let seg = clean[content_start..content_end].trim().to_string();
                if !tiers.contains(&tier) {
                    tiers.push(tier);
                }
                if !seg.is_empty() {
                    tier_snippets.entry(tier).or_insert_with(|| seg.clone());
                }
                let parsed = Self::extract_bonus_from_segment(&overview, &seg, tier);
                tier_bonuses.insert(tier, parsed);
            }
            tiers.sort_unstable();
        }

        // 确保单层级唯一羁绊（如 5费/7费专属 1 羁绊）与递增档位至少保留继承或合理机制权重
        let non_zero: Vec<u8> = tiers.iter().copied().filter(|&t| t > 0).collect();
        for (rank_idx, &t) in non_zero.iter().enumerate() {
            if let Some(bv) = tier_bonuses.get_mut(&t) {
                let sum_check = bv.hp_pct
                    + bv.hp_flat
                    + bv.shield_flat
                    + bv.armor
                    + bv.mr
                    + bv.damage_reduction_pct
                    + bv.ad_pct
                    + bv.ap_flat
                    + bv.as_pct
                    + bv.damage_amp_pct
                    + bv.crit_rate_pct
                    + bv.mana_regen
                    + bv.omnivamp_pct;
                if sum_check < 0.5 {
                    // 纯机制型羁绊（如召唤、击飞、变形、经济产出或重复施法）：按层级给予温和的等效实战折算
                    let step = (rank_idx + 1) as f32;
                    bv.damage_amp_pct = 6.0 * step;
                    bv.hp_pct = 5.0 * step;
                }
            }
        }

        ParsedTraitSpec {
            clean_overview: if overview.is_empty() { clean } else { overview },
            tiers,
            tier_snippets,
            tier_bonuses,
        }
    }

    fn extract_bonus_from_segment(overview: &str, seg: &str, tier: u8) -> TraitBonusVector {
        let mut bv = TraitBonusVector::default();
        let combined = if seg.is_empty() { overview } else { seg };

        // 扫描所有形如 "数字[%]" 及其紧随其后的属性关键词
        let chars: Vec<char> = combined.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i].is_ascii_digit() {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let num_str: String = chars[start..i].iter().collect();
                let Ok(val) = num_str.parse::<f32>() else {
                    continue;
                };
                if val <= 0.0 || val > 5000.0 {
                    continue;
                }
                let is_pct = i < chars.len() && chars[i] == '%';
                if is_pct {
                    i += 1;
                }
                let lookahead: String = chars[i..(i + 16).min(chars.len())].iter().collect();
                let lookbehind: String = chars[start.saturating_sub(6)..start].iter().collect();

                if lookahead.contains("护甲与魔抗") || lookahead.contains("护甲和魔") {
                    bv.armor = bv.armor.max(val);
                    bv.mr = bv.mr.max(val);
                } else if lookahead.starts_with("护甲") || lookahead.starts_with(" 护甲") {
                    bv.armor = bv.armor.max(val);
                } else if lookahead.starts_with("魔抗") || lookahead.starts_with("魔法抗性") {
                    bv.mr = bv.mr.max(val);
                } else if lookahead.contains("法术强度") || lookahead.contains("法术加成") {
                    bv.ap_flat = bv.ap_flat.max(val);
                } else if lookahead.contains("攻击力") || lookahead.contains("物理加成") {
                    if lookbehind.contains("每级") {
                        bv.ad_pct = bv.ad_pct.max(val * 8.0);
                        bv.ap_flat = bv.ap_flat.max(val * 8.0);
                    } else {
                        bv.ad_pct = bv.ad_pct.max(val);
                    }
                } else if lookahead.contains("攻击速度") {
                    if lookbehind.contains("每层") {
                        bv.as_pct = bv.as_pct.max(val * 3.5);
                    } else {
                        bv.as_pct = bv.as_pct.max(val);
                    }
                } else if lookahead.contains("伤害增幅")
                    || lookahead.contains("额外真实伤害")
                    || lookahead.contains("效果")
                    || lookahead.contains("效能")
                {
                    if val <= 150.0 {
                        bv.damage_amp_pct = bv.damage_amp_pct.max(val);
                    }
                } else if lookahead.contains("前一次伤害") || lookbehind.contains("弹射") {
                    if val <= 100.0 {
                        bv.damage_amp_pct += val;
                    }
                } else if lookahead.contains("伤害减免") {
                    if val <= 70.0 {
                        bv.damage_reduction_pct = bv.damage_reduction_pct.max(val);
                    }
                } else if lookahead.contains("全能吸血") {
                    bv.omnivamp_pct = bv.omnivamp_pct.max(val);
                } else if lookahead.contains("暴击率") || lookahead.contains("暴击几率") {
                    bv.crit_rate_pct = bv.crit_rate_pct.max(val);
                } else if lookahead.contains("暴击伤害") {
                    bv.crit_dmg_pct = bv.crit_dmg_pct.max(val);
                } else if lookahead.contains("法力回复") {
                    bv.mana_regen = bv.mana_regen.max(val);
                } else if lookahead.contains("护盾") {
                    if is_pct {
                        bv.hp_pct = bv.hp_pct.max(val);
                    } else {
                        bv.shield_flat = bv.shield_flat.max(val);
                    }
                } else if lookahead.contains("最大生命值") || lookahead.contains("生命值") {
                    if !lookahead.contains("敌") {
                        if is_pct {
                            bv.hp_pct = bv.hp_pct.max(val);
                        } else if val >= 50.0 {
                            bv.hp_flat = bv.hp_flat.max(val);
                        }
                    }
                } else if lookbehind.contains("法力值降低") && is_pct {
                    bv.mana_cost_reduce_pct = bv.mana_cost_reduce_pct.max(val);
                }
            } else {
                i += 1;
            }
        }

        // 爵士乐等多羁绊联动每羁绊系数折算（按常规 4 个激活羁绊折算）
        if overview.contains("每拥有1个处于激活状态的羁绊") && tier >= 2 {
            bv.hp_pct *= 4.0;
            bv.damage_amp_pct *= 4.0;
        }
        bv
    }

    /// 从技能描述中提取 1★/2★/3★ 斜杠数值 (如 "造成470/705/1200魔法伤害" 或 "获得280/330/400护盾")
    fn estimate_skill_numbers(champ: &ChampionData, star: u8) -> (f32, f32) {
        let star_idx = (star.clamp(1, 3) - 1) as usize;
        let desc = &champ.skill_desc;
        let chars: Vec<char> = desc.chars().collect();
        let mut best_dmg = 0.0f32;
        let mut best_shield = 0.0f32;

        let mut i = 0usize;
        while i < chars.len() {
            if chars[i].is_ascii_digit() {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '/')
                {
                    i += 1;
                }
                let token: String = chars[start..i].iter().collect();
                if token.contains('/') {
                    let parts: Vec<f32> = token
                        .split('/')
                        .filter_map(|p| p.parse::<f32>().ok())
                        .collect();
                    if parts.len() >= 3 {
                        let v = parts[star_idx.min(parts.len() - 1)];
                        let after: String = chars[i..(i + 12).min(chars.len())].iter().collect();
                        let before: String =
                            chars[start.saturating_sub(10)..start].iter().collect();
                        if after.contains("护盾")
                            || after.contains("生命值")
                            || after.contains("治疗")
                            || before.contains("治疗")
                            || before.contains("获得") && after.contains("生命")
                        {
                            if v >= 40.0 && v <= 8000.0 {
                                best_shield = best_shield.max(v);
                            }
                        } else if after.contains("伤害") || before.contains("造成") {
                            if v >= 30.0 && v <= 30000.0 {
                                // 若描述带有多段/AOE关键词，做适度命中折算
                                let aoe_mult = if desc.contains("所有敌人") || desc.contains("邻格") {
                                    1.8
                                } else {
                                    1.0
                                };
                                best_dmg = best_dmg.max(v * aoe_mult);
                            }
                        }
                    }
                }
            } else {
                i += 1;
            }
        }

        // 若技能文本未包含直接的 A/B/C 斜杠数值（如动态面板百分比技能），使用费用×星级标准曲线兜底
        if best_dmg < 10.0 {
            let star_mult = match star {
                1 => 1.0,
                2 => 1.55,
                _ => {
                    if champ.cost >= 4 {
                        6.5
                    } else {
                        2.45
                    }
                }
            };
            let base_by_cost = 140.0 + (champ.cost as f32) * 85.0;
            let role_factor = if champ.role.contains("坦克") { 0.65 } else { 1.15 };
            best_dmg = base_by_cost * star_mult * role_factor;
        }
        if best_shield < 1.0 && champ.role.contains("坦克") {
            best_shield = champ.hp_by_star[star_idx] * 0.18;
        }

        (best_dmg, best_shield)
    }

    /// 第一性原理推演：给定弈子、星级 (1~3)、各羁绊激活层数与可选装备列表，计算完整实战面板与五维强度
    pub fn evaluate_unit(
        kb: &KnowledgeBase,
        champ_name: &str,
        star: u8,
        trait_selections: &BTreeMap<String, u8>,
        equipped_items: &[String],
    ) -> Option<UnitSimSnapshot> {
        let champ = kb.get_champion(champ_name)?;
        let star_clamped = star.clamp(1, 3);
        let star_idx = (star_clamped - 1) as usize;

        let base_hp = champ.hp_by_star[star_idx];
        let base_ad = champ.ad_by_star[star_idx];
        let base_armor = champ.armor;
        let base_mr = champ.mr;
        let base_as = champ.attack_speed.max(0.4);

        // 1. 汇总当前选定的所有激活羁绊增益
        let mut total_bonus = TraitBonusVector::default();
        let mut active_labels = Vec::new();
        for tname in &champ.traits {
            let sel_tier = trait_selections.get(tname).copied().unwrap_or(0);
            if sel_tier > 0 {
                let spec = Self::parse_trait_spec(kb, tname);
                if let Some(bv) = spec.tier_bonuses.get(&sel_tier) {
                    total_bonus.add_assign(bv);
                }
                active_labels.push(format!("{sel_tier}{tname}"));
            }
        }

        // 2. 叠加推荐成装乘区（当用户开启“穿戴各自推荐 3 神装对比”时生效）
        let mut mana_per_atk = 10.0f32;
        let mut can_skill_crit = false;
        let mut has_sunder = false;
        let mut has_shred = false;

        for it in equipped_items {
            if it.contains("轻语") || it.contains("薄暮") {
                has_sunder = true;
                if it.contains("轻语") {
                    total_bonus.ad_pct += 15.0;
                    total_bonus.as_pct += 20.0;
                    total_bonus.crit_rate_pct += 20.0;
                } else {
                    total_bonus.hp_flat += 150.0;
                    total_bonus.armor += 20.0;
                    total_bonus.mr += 20.0;
                }
            }
            if it.contains("离子") || it.contains("虚空之杖") || it.contains("电刀") {
                has_shred = true;
                if it.contains("离子") {
                    total_bonus.hp_flat += 150.0;
                    total_bonus.mr += 25.0;
                    total_bonus.ap_flat += 15.0;
                } else {
                    total_bonus.ap_flat += 35.0;
                    total_bonus.as_pct += 15.0;
                }
            }
            if it.contains("无尽") || it.contains("珠光") || it.contains("法爆") {
                can_skill_crit = true;
                total_bonus.crit_rate_pct += 35.0;
                total_bonus.crit_dmg_pct += 10.0;
                if it.contains("无尽") {
                    total_bonus.ad_pct += 35.0;
                } else {
                    total_bonus.ap_flat += 35.0;
                }
            }
            if it.contains("死亡之刃") {
                total_bonus.ad_pct += 55.0;
                total_bonus.damage_amp_pct += 8.0;
            }
            if it.contains("巨人捕手") || it.contains("巨杀") || it.contains("破防") || it.contains("连枷") {
                total_bonus.ad_pct += 20.0;
                total_bonus.ap_flat += 20.0;
                total_bonus.as_pct += 15.0;
                total_bonus.damage_amp_pct += 18.0;
            }
            if it.contains("狂暴之刃") || it.contains("羊刀") {
                // 按 10 秒战斗平均叠层折算攻速
                total_bonus.as_pct += 48.0;
                total_bonus.ap_flat += 10.0;
            }
            if it.contains("纳什") {
                total_bonus.as_pct += 38.0;
                total_bonus.ap_flat += 25.0;
                mana_per_atk += 2.5;
            }
            if it.contains("朔极") || it.contains("青龙刀") {
                mana_per_atk += 5.0;
                total_bonus.ad_pct += 15.0;
                total_bonus.ap_flat += 15.0;
            }
            if it.contains("蓝霸符") {
                total_bonus.mana_cost_reduce_pct = (total_bonus.mana_cost_reduce_pct + 12.0).min(45.0);
                total_bonus.ap_flat += 20.0;
                total_bonus.ad_pct += 15.0;
                total_bonus.damage_amp_pct += 8.0;
            }
            if it.contains("大天使") || it.contains("帽子") || it.contains("灭世者") {
                total_bonus.ap_flat += 60.0;
                total_bonus.damage_amp_pct += 10.0;
            }
            if it.contains("莫雷洛") || it.contains("鬼书") || it.contains("红霸符") {
                total_bonus.hp_flat += 150.0;
                total_bonus.ap_flat += 25.0;
                total_bonus.as_pct += 15.0;
                total_bonus.damage_amp_pct += 10.0;
            }
            if it.contains("饮血") || it.contains("汲取") || it.contains("科技枪") || it.contains("正义") {
                total_bonus.omnivamp_pct += 20.0;
                total_bonus.ad_pct += 20.0;
                total_bonus.ap_flat += 20.0;
                if it.contains("饮血") || it.contains("汲取") {
                    total_bonus.shield_flat += base_hp * 0.25;
                }
            }
            if it.contains("泰坦") {
                total_bonus.ad_pct += 35.0;
                total_bonus.ap_flat += 35.0;
                total_bonus.armor += 20.0;
                total_bonus.mr += 20.0;
            }
            if it.contains("斯特拉克") || it.contains("挑战护手") || it.contains("夜之锋刃") {
                total_bonus.hp_flat += 200.0;
                total_bonus.ad_pct += 30.0;
                total_bonus.shield_flat += base_hp * 0.35;
            }
            if it.contains("狂徒") {
                total_bonus.hp_flat += 500.0;
                total_bonus.hp_pct += 15.0;
            }
            if it.contains("棘刺") || it.contains("反甲") {
                total_bonus.armor += 65.0;
                total_bonus.hp_pct += 6.0;
                total_bonus.damage_reduction_pct = (total_bonus.damage_reduction_pct + 5.0).min(68.0);
            }
            if it.contains("巨龙") || it.contains("龙牙") || it.contains("振奋") {
                total_bonus.mr += 60.0;
                total_bonus.hp_pct += 12.0;
                total_bonus.damage_reduction_pct = (total_bonus.damage_reduction_pct + 6.0).min(68.0);
            }
            if it.contains("石像鬼") || it.contains("板甲") {
                // 按平均被 2.5 名敌人集火折算
                total_bonus.armor += 55.0;
                total_bonus.mr += 55.0;
                total_bonus.hp_flat += 100.0;
            }
            if it.contains("冕卫") || it.contains("适应性头盔") || it.contains("日炎") {
                total_bonus.hp_flat += 200.0;
                total_bonus.armor += 35.0;
                total_bonus.mr += 35.0;
                if it.contains("冕卫") {
                    total_bonus.shield_flat += base_hp * 0.28;
                    total_bonus.ap_flat += 35.0;
                }
            }
        }

        let (pulse_interval, converts_ad_as_to_ap) = Self::detect_special_caster_physics(kb, champ);
        if converts_ad_as_to_ap {
            let converted_ap = (total_bonus.ad_pct + total_bonus.as_pct) * 0.85;
            total_bonus.ap_flat += converted_ap;
            total_bonus.ad_pct = 0.0;
            total_bonus.as_pct = 0.0;
        }

        let final_hp = (base_hp + total_bonus.hp_flat) * (1.0 + total_bonus.hp_pct / 100.0);
        let final_ad = base_ad * (1.0 + total_bonus.ad_pct / 100.0);
        let final_ap = 100.0 + total_bonus.ap_flat;
        let final_as = (base_as * (1.0 + total_bonus.as_pct / 100.0)).clamp(0.4, 5.0);
        let final_armor = (base_armor + total_bonus.armor).max(0.0);
        let final_mr = (base_mr + total_bonus.mr).max(0.0);

        let (raw_skill_dmg, raw_skill_shield) = Self::estimate_skill_numbers(champ, star_clamped);
        let ap_ratio = final_ap / 100.0;
        let ad_ratio = final_ad / base_ad.max(1.0);

        let is_magic = champ.damage_type == "magic" || champ.role.contains("魔法");
        let scaled_skill_dmg = if is_magic {
            raw_skill_dmg * ap_ratio
        } else if champ.damage_type == "mixed" {
            raw_skill_dmg * (ap_ratio * 0.5 + ad_ratio * 0.5)
        } else {
            raw_skill_dmg * (ad_ratio * 0.75 + ap_ratio * 0.25)
        };
        let final_shield = total_bonus.shield_flat + raw_skill_shield * ap_ratio;

        // 有效肉度 (EHP)：计入护盾、全能吸血等效续航、双抗与减伤
        let dr_factor = 1.0 / (1.0 - (total_bonus.damage_reduction_pct / 100.0).clamp(0.0, 0.70));
        let sustain_buffer = final_hp * (total_bonus.omnivamp_pct / 100.0) * 0.85;
        let effective_pool = (final_hp + final_shield + sustain_buffer) * dr_factor;
        let phys_ehp = effective_pool * (1.0 + final_armor / 100.0);
        let magic_ehp = effective_pool * (1.0 + final_mr / 100.0);
        let avg_ehp = (phys_ehp + magic_ehp) * 0.5;

        // 暴击期望乘区 (基础 25% 暴击率, 140% 暴击伤害)
        let crit_rate = ((25.0 + total_bonus.crit_rate_pct) / 100.0).clamp(0.0, 1.0);
        let extra_crit_to_dmg = ((25.0 + total_bonus.crit_rate_pct - 100.0).max(0.0)) * 0.5;
        let crit_extra_mult = (0.40 + (total_bonus.crit_dmg_pct + extra_crit_to_dmg) / 100.0).max(0.2);
        let aa_crit_mult = 1.0 + crit_rate * crit_extra_mult;
        let skill_crit_mult = if can_skill_crit || total_bonus.crit_dmg_pct > 1.0 {
            aa_crit_mult
        } else {
            1.0
        };

        let da_mult = 1.0 + total_bonus.damage_amp_pct / 100.0;
        let auto_attack_dps = if pulse_interval.is_some() {
            0.0
        } else {
            final_ad * final_as * aa_crit_mult * da_mult
        };

        let effective_max_mana =
            (champ.max_mana * (1.0 - total_bonus.mana_cost_reduce_pct / 100.0)).max(15.0);
        let (first_cast_sec, spell_cycle_sec) = if let Some(p_sec) = pulse_interval {
            // 脉冲施法者（如娑娜）：每 p_sec 秒触发一次被动伤害+护盾脉冲并累积主动大招
            let mana_speedup = (1.0 + (mana_per_atk - 10.0).max(0.0) * 0.04 + total_bonus.mana_regen * 0.03).clamp(1.0, 1.8);
            let eff_pulse = (p_sec / mana_speedup).clamp(1.2, 10.0);
            (eff_pulse, eff_pulse)
        } else {
            let mana_per_sec = (mana_per_atk * final_as + total_bonus.mana_regen).max(2.5);
            let first_mana_gap = (effective_max_mana - champ.start_mana).max(0.0);
            let f_sec = if champ.max_mana <= 5.0 {
                1.5
            } else {
                (first_mana_gap / mana_per_sec + 0.5).clamp(0.8, 22.0)
            };
            let c_sec = if champ.max_mana <= 5.0 {
                3.0
            } else {
                (effective_max_mana / mana_per_sec + 0.7).clamp(1.6, 24.0)
            };
            (f_sec, c_sec)
        };

        let skill_cast_damage = scaled_skill_dmg * skill_crit_mult * da_mult;
        let skill_dps = skill_cast_damage / spell_cycle_sec;
        let cycle_dps = auto_attack_dps + skill_dps;
        let combat_power = (avg_ehp * cycle_dps).sqrt();

        let active_trait_summary = if active_labels.is_empty() {
            "0 羁绊 (纯裸面板)".into()
        } else {
            format!("{} ({})", active_labels.join(" + "), total_bonus.summary_tags())
        };

        Some(UnitSimSnapshot {
            name: champ.name.clone(),
            cost: champ.cost,
            star: star_clamped,
            role: if champ.role.is_empty() {
                "全能弈子".into()
            } else {
                champ.role.clone()
            },
            damage_type: champ.damage_type.clone(),
            range: champ.range,
            start_mana: champ.start_mana,
            max_mana: champ.max_mana,
            skill_name: champ.skill_name.clone(),
            clean_skill_desc: Self::humanize_official_text(&champ.skill_desc),
            final_hp,
            final_shield,
            final_ad,
            final_ap,
            final_as,
            final_armor,
            final_mr,
            damage_amp_pct: total_bonus.damage_amp_pct,
            damage_reduction_pct: total_bonus.damage_reduction_pct,
            has_sunder,
            has_shred,
            phys_ehp,
            magic_ehp,
            avg_ehp,
            auto_attack_dps,
            skill_cast_damage,
            first_cast_sec,
            spell_cycle_sec,
            cycle_dps,
            combat_power,
            active_trait_summary,
        })
    }

    /// 双棋子第一性原理对抗与强度对比报告（计入各自伤害属性针对对方护甲/魔抗及 30% 破甲减抗的真实 TTK）
    pub fn compare_units(a: &UnitSimSnapshot, b: &UnitSimSnapshot) -> UnitComparisonReport {
        let calc_ttk = |attacker: &UnitSimSnapshot, defender: &UnitSimSnapshot| -> f32 {
            let def_dr_mult =
                1.0 / (1.0 - (defender.damage_reduction_pct / 100.0).clamp(0.0, 0.70));
            let def_hp_pool = (defender.final_hp + defender.final_shield) * def_dr_mult;

            let eff_armor = if attacker.has_sunder {
                defender.final_armor * 0.70
            } else {
                defender.final_armor
            };
            let eff_mr = if attacker.has_shred {
                defender.final_mr * 0.70
            } else {
                defender.final_mr
            };

            // 普攻走物理抗性，技能按棋子伤害类型走对应抗性
            let aa_mitigated = attacker.auto_attack_dps / (1.0 + eff_armor / 100.0);
            let skill_raw_dps = (attacker.cycle_dps - attacker.auto_attack_dps).max(0.0);
            let skill_mitigated = if attacker.damage_type == "magic" {
                skill_raw_dps / (1.0 + eff_mr / 100.0)
            } else if attacker.damage_type == "mixed" {
                skill_raw_dps / (1.0 + (eff_armor + eff_mr) * 0.5 / 100.0)
            } else {
                skill_raw_dps / (1.0 + eff_armor / 100.0)
            };

            let real_dps = (aa_mitigated + skill_mitigated).max(12.0);
            (def_hp_pool / real_dps).clamp(0.8, 99.0)
        };

        let ttk_a_kills_b = calc_ttk(a, b);
        let ttk_b_kills_a = calc_ttk(b, a);

        let cp_diff_pct = ((a.combat_power - b.combat_power) / b.combat_power.max(1.0)) * 100.0;
        let dps_diff_pct = ((a.cycle_dps - b.cycle_dps) / b.cycle_dps.max(1.0)) * 100.0;
        let ehp_diff_pct = ((a.avg_ehp - b.avg_ehp) / b.avg_ehp.max(1.0)) * 100.0;

        let duel_winner_headline = if (ttk_a_kills_b - ttk_b_kills_a).abs() < 0.45 {
            format!(
                "⚖️ 强度旗鼓相当：{}★{} 击穿对方需 {:.1}s vs {}★{} 需 {:.1}s（综合战力差 {:+.1}%）",
                a.star, a.name, ttk_a_kills_b, b.star, b.name, ttk_b_kills_a, cp_diff_pct
            )
        } else if ttk_a_kills_b < ttk_b_kills_a {
            format!(
                "🏆 左侧【{}★{}】占优：预计 {:.1}s 击穿右侧（比对方快 {:.1}s · 综合战力领先 +{:.1}%）",
                a.star,
                a.name,
                ttk_a_kills_b,
                ttk_b_kills_a - ttk_a_kills_b,
                cp_diff_pct.abs()
            )
        } else {
            format!(
                "🏆 右侧【{}★{}】占优：预计 {:.1}s 击穿左侧（比对方快 {:.1}s · 综合战力领先 +{:.1}%）",
                b.star,
                b.name,
                ttk_b_kills_a,
                ttk_a_kills_b - ttk_b_kills_a,
                cp_diff_pct.abs()
            )
        };

        let tactical_takeaway = format!(
            "在当前所选羁绊下：【{}★{}】输出 {:.0}/s、有效肉度 {:.0}；对比【{}★{}】输出差值 {:+.1}%、坦度差值 {:+.1}%。{}",
            a.star,
            a.name,
            a.cycle_dps,
            a.avg_ehp,
            b.star,
            b.name,
            dps_diff_pct,
            ehp_diff_pct,
            if dps_diff_pct > 18.0 && ehp_diff_pct < -15.0 {
                "左侧明显属于更高爆发的后排主 C 模板，需配强力前排保护；右侧容错与站桩生存更稳。"
            } else if dps_diff_pct < -18.0 && ehp_diff_pct > 15.0 {
                "左侧坦度与抗击打能力显著占优，适合顶前排吃伤害；右侧则是纯粹的高输出核心。"
            } else if cp_diff_pct >= 12.0 {
                "当前羁绊层级下左侧面板与乘区全面压制右侧，实战可直接优先上场带装备打工/主C！"
            } else if cp_diff_pct <= -12.0 {
                "当前羁绊层级下右侧数值明显反超左侧，建议果断换上右侧弈子继承装备提升战力！"
            } else {
                "两者在该羁绊配置下整体战力接近，实战可根据已合出的装备契合度与同行卡池数量灵活择优。"
            }
        );

        UnitComparisonReport {
            ttk_a_kills_b_sec: (ttk_a_kills_b * 10.0).round() / 10.0,
            ttk_b_kills_a_sec: (ttk_b_kills_a * 10.0).round() / 10.0,
            duel_winner_headline,
            tactical_takeaway,
        }
    }

    pub fn format_item_tooltip(kb: &KnowledgeBase, item_name: &str) -> String {
        if let Some(it) = kb.get_item(item_name) {
            let clean_eff = Self::humanize_official_text(&it.effect);
            if clean_eff.is_empty() {
                item_name.to_string()
            } else {
                format!("【{}】\n{}", it.name, clean_eff)
            }
        } else {
            item_name.to_string()
        }
    }
}

#[allow(dead_code)]
pub fn find_item_data<'a>(kb: &'a KnowledgeBase, name: &str) -> Option<&'a ItemData> {
    kb.get_item(name)
}
