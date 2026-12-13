use image::GenericImageView;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChampionData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub en_name: String,
    pub cost: u8,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default = "default_hp")]
    pub hp_by_star: [f32; 3],
    #[serde(default = "default_ad")]
    pub ad_by_star: [f32; 3],
    #[serde(default = "default_resist")]
    pub armor: f32,
    #[serde(default = "default_resist")]
    pub mr: f32,
    #[serde(default = "default_as")]
    pub attack_speed: f32,
    #[serde(default = "default_range")]
    pub range: u8,
    #[serde(default)]
    pub start_mana: f32,
    #[serde(default = "default_mana")]
    pub max_mana: f32,
    #[serde(default = "default_dmg_type")]
    pub damage_type: String,
    #[serde(default = "default_pattern")]
    pub targeting_pattern: String,
    #[serde(default)]
    pub skill_name: String,
    #[serde(default)]
    pub skill_desc: String,
    #[serde(default)]
    pub icon_file: String,
    #[serde(default)]
    pub avatar_url: String,
}

fn default_hp() -> [f32; 3] {
    [700.0, 1260.0, 2268.0]
}
fn default_ad() -> [f32; 3] {
    [50.0, 75.0, 112.0]
}
fn default_resist() -> f32 {
    40.0
}
fn default_as() -> f32 {
    0.75
}
fn default_range() -> u8 {
    1
}
fn default_mana() -> f32 {
    80.0
}
fn default_dmg_type() -> String {
    "physical".to_string()
}
fn default_pattern() -> String {
    "front_focus".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraitData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub effect: String,
    #[serde(default)]
    pub keywords: String,
    #[serde(default)]
    pub image_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpggUnitBuild {
    pub name: String,
    #[serde(default)]
    pub en_key: String,
    #[serde(default = "default_tier_two")]
    pub tier: u8,
    #[serde(default)]
    pub is_core: bool,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub row: u8,
    #[serde(default)]
    pub col: u8,
}

fn default_tier_two() -> u8 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpggMetaDeck {
    pub id: String,
    pub name_cn: String,
    pub op_tier: String,
    pub avg_placement: f32,
    #[serde(default)]
    pub full_cap_avg_placement: f32,
    pub win_rate_pct: f32,
    pub top4_rate_pct: f32,
    pub pick_rate_pct: f32,
    #[serde(default)]
    pub total_matches: u64,
    #[serde(default)]
    pub team_code: String,
    #[serde(default)]
    pub early_units: Vec<String>,
    #[serde(default)]
    pub middle_units: Vec<String>,
    #[serde(default)]
    pub final_units: Vec<OpggUnitBuild>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AugmentData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IconSignature {
    pub name: String,
    pub cost: u8,
    pub icon_file: String,
    pub dhash: String,
    pub avg_rgb: [f32; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnlockRule {
    pub min_level: u8,
    #[serde(default)]
    pub traits: Vec<String>,
    pub condition: String,
    #[serde(default)]
    pub tips: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PrismaticQuestRule {
    pub req_trait_count: u8,
    pub req_level: u8,
    pub mechanic_type: String,
    pub target_value: u32,
    pub condition: String,
    pub first_principles_strategy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SeasonRules {
    pub season_id: String,
    pub season_name: String,
    #[serde(default)]
    pub pool_sizes: BTreeMap<String, i32>,
    #[serde(default)]
    pub active_unique_champions_default: BTreeMap<String, usize>,
    #[serde(default = "default_nine")]
    pub copies_for_three_star: i32,
    #[serde(default = "default_two")]
    pub reroll_cost: i32,
    #[serde(default = "default_five")]
    pub shop_slots: usize,
    #[serde(default)]
    pub shop_odds: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(default)]
    pub seven_cost_unlocks: BTreeMap<String, UnlockRule>,
    #[serde(default)]
    pub prismatic_quests: BTreeMap<String, PrismaticQuestRule>,
}

fn default_nine() -> i32 {
    9
}
fn default_two() -> i32 {
    2
}
fn default_five() -> usize {
    5
}

#[derive(Debug, Clone)]
pub struct KnowledgeBase {
    pub version: String,
    pub season_rules: SeasonRules,
    pub champions: Vec<ChampionData>,
    pub traits: Vec<TraitData>,
    pub items: Vec<ItemData>,
    pub augments: Vec<AugmentData>,
    pub opgg_decks: Vec<OpggMetaDeck>,
    pub icon_sigs: Vec<(IconSignature, u64)>,
    champ_by_name: BTreeMap<String, ChampionData>,
    trait_by_name: BTreeMap<String, TraitData>,
    en_to_cn_champ: BTreeMap<String, String>,
    en_to_cn_item: BTreeMap<String, String>,
}

impl KnowledgeBase {
    pub fn load(base_dir: &Path) -> Self {
        let data_dir = base_dir.join("data");
        let static_dir = data_dir.join("static");

        let season_rules: SeasonRules = fs::read_to_string(data_dir.join("season_rules.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let meta_val: Value = fs::read_to_string(static_dir.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let version = meta_val
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("16.24")
            .to_string();

        let champions: Vec<ChampionData> = fs::read_to_string(static_dir.join("champions.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let traits: Vec<TraitData> = fs::read_to_string(static_dir.join("traits.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let items: Vec<ItemData> = fs::read_to_string(static_dir.join("items.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let augments: Vec<AugmentData> = fs::read_to_string(static_dir.join("augments.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let opgg_decks: Vec<OpggMetaDeck> = fs::read_to_string(static_dir.join("opgg_meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let mut en_to_cn_champ = BTreeMap::new();
        for c in &champions {
            if !c.en_name.is_empty() {
                en_to_cn_champ.insert(c.en_name.to_lowercase(), c.name.clone());
            }
        }
        en_to_cn_champ.insert("da_akali_truedamage19".into(), "阿卡丽".into());
        en_to_cn_champ.insert("da_akalikda19".into(), "阿卡丽".into());

        let mut en_to_cn_item = BTreeMap::new();
        for it in &items {
            if let Some(fname) = it.image_url.rsplit('/').next()
                && let Some(stem) = fname.split('.').next()
                && !stem.is_empty()
            {
                en_to_cn_item.insert(stem.to_lowercase(), it.name.clone());
            }
        }

        let raw_sigs: Vec<IconSignature> = fs::read_to_string(static_dir.join("icon_signatures.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let icon_sigs = raw_sigs
            .into_iter()
            .filter_map(|sig| u64::from_str_radix(&sig.dhash, 16).ok().map(|h| (sig, h)))
            .collect();

        let champ_by_name = champions.iter().map(|c| (c.name.clone(), c.clone())).collect();
        let trait_by_name = traits.iter().map(|t| (t.name.clone(), t.clone())).collect();

        Self {
            version,
            season_rules,
            champions,
            traits,
            items,
            augments,
            opgg_decks,
            icon_sigs,
            champ_by_name,
            trait_by_name,
            en_to_cn_champ,
            en_to_cn_item,
        }
    }

    pub fn translate_en_champion(&self, en_key: &str) -> String {
        self.en_to_cn_champ
            .get(&en_key.to_lowercase())
            .cloned()
            .unwrap_or_else(|| en_key.to_string())
    }

    pub fn translate_en_item(&self, en_key: &str) -> String {
        self.en_to_cn_item
            .get(&en_key.to_lowercase())
            .cloned()
            .unwrap_or_else(|| en_key.to_string())
    }

    pub fn get_champion(&self, name: &str) -> Option<&ChampionData> {
        self.champ_by_name.get(name)
    }

    pub fn get_champions_by_cost(&self, cost: u8) -> Vec<ChampionData> {
        self.champions.iter().filter(|c| c.cost == cost).cloned().collect()
    }

    pub fn get_pool_size(&self, cost: u8) -> i32 {
        self.season_rules
            .pool_sizes
            .get(&cost.to_string())
            .copied()
            .unwrap_or(if cost >= 5 { 9 } else { 10 })
    }

    pub fn get_shop_odd(&self, level: u8, cost: u8) -> f64 {
        let lvl = level.clamp(2, 10).to_string();
        self.season_rules
            .shop_odds
            .get(&lvl)
            .and_then(|m| m.get(&cost.to_string()))
            .copied()
            .unwrap_or(0.0)
    }

    pub fn get_active_unique_default(&self, cost: u8) -> usize {
        self.season_rules
            .active_unique_champions_default
            .get(&cost.to_string())
            .copied()
            .unwrap_or_else(|| self.champions.iter().filter(|c| c.cost == cost).count().max(1))
    }

    /// 中文 OCR 近形字编辑距离 + 子串纠错（例如 "纳什男雀" -> "纳什男爵"）
    pub fn match_champion_name(&self, raw_ocr: &str) -> Option<String> {
        let cleaned: String = raw_ocr
            .chars()
            .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c) || c.is_ascii_alphanumeric() || *c == '/')
            .collect();
        if cleaned.is_empty() {
            return None;
        }
        if self.champ_by_name.contains_key(&cleaned) {
            return Some(cleaned);
        }
        // 长名优先子串包含匹配
        let mut names: Vec<&String> = self.champ_by_name.keys().collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
        for name in &names {
            if name.chars().count() >= 2 && cleaned.contains(name.as_str()) {
                return Some((*name).clone());
            }
        }
        // 归一化字符级编辑距离相似度 >= 0.60
        let mut best: Option<(f32, String)> = None;
        for name in names {
            let sim = char_similarity(&cleaned, name);
            if sim >= 0.60 && best.as_ref().is_none_or(|(b, _)| sim > *b) {
                best = Some((sim, (*name).clone()));
            }
        }
        best.map(|(_, n)| n)
    }

    /// 右侧参战伤害统计栏 2D 头像本地 64-bit dHash + RGB 色彩指纹毫秒匹配（离线 0 训练）
    pub fn match_avatar_crop(&self, img: &image::DynamicImage) -> Option<(String, f32)> {
        if self.icon_sigs.is_empty() {
            return None;
        }
        let (query_hash, query_rgb) = compute_dhash_and_rgb(img);
        let mut best: Option<(f32, String)> = None;
        for (sig, target_hash) in &self.icon_sigs {
            let hamming = (query_hash ^ *target_hash).count_ones() as f32;
            let rgb_dist = ((query_rgb[0] - sig.avg_rgb[0]).powi(2)
                + (query_rgb[1] - sig.avg_rgb[1]).powi(2)
                + (query_rgb[2] - sig.avg_rgb[2]).powi(2))
            .sqrt();
            // 综合距离越小越匹配 (hamming <= 18 且色彩相近)
            let score = hamming + rgb_dist * 0.08;
            if hamming <= 18.0 && best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, sig.name.clone()));
            }
        }
        best.map(|(s, n)| (n, (1.0 - s / 32.0).clamp(0.1, 1.0)))
    }

    /// 羁绊二分图最短拼图求解：给定当前场上单位，推荐能立刻新开最多非独占羁绊的低费挂件（如解锁 7费【史密奇】）
    pub fn recommend_trait_puzzle_fillers(&self, current_unit_names: &[String], top_k: usize) -> Vec<(String, Vec<String>)> {
        let mut existing_traits = BTreeSet::new();
        let existing_units: BTreeSet<&str> = current_unit_names.iter().map(|s| s.as_str()).collect();
        for u in current_unit_names {
            if let Some(ch) = self.get_champion(u) {
                for t in &ch.traits {
                    existing_traits.insert(t.clone());
                }
            }
        }
        // 统计每个羁绊被多少个英雄共享，过滤掉只有 1 个英雄拥有的单人独占羁绊
        let mut trait_holder_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.champions {
            for t in &c.traits {
                *trait_holder_counts.entry(t.as_str()).or_default() += 1;
            }
        }

        let mut scored: Vec<(usize, u8, String, Vec<String>)> = Vec::new();
        for c in &self.champions {
            if c.cost > 4 || existing_units.contains(c.name.as_str()) {
                continue;
            }
            let new_non_unique: Vec<String> = c
                .traits
                .iter()
                .filter(|t| {
                    trait_holder_counts.get(t.as_str()).copied().unwrap_or(0) > 1
                        && !existing_traits.contains(*t)
                })
                .cloned()
                .collect();
            if !new_non_unique.is_empty() {
                scored.push((new_non_unique.len(), c.cost, c.name.clone(), new_non_unique));
            }
        }
        // 按新增非独占羁绊数降序、费用升序排列
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().take(top_k).map(|(_, _, n, tr)| (n, tr)).collect()
    }

    /// 生成供 LLM 推理的当前盘面相关弈子精确三维面板与羁绊事实摘要
    pub fn build_fact_context(&self, champ_names: &[String], trait_names: &[String]) -> String {
        let mut out = format!(
            "【本地预存知识库】赛季: {} (补丁 {})\n",
            self.season_rules.season_name, self.version
        );
        let mut seen = BTreeSet::new();
        for name in champ_names {
            if seen.insert(name.as_str())
                && let Some(c) = self.get_champion(name)
            {
                out.push_str(&format!(
                    "- {}({}费|{}|射程{}|蓝{:.0}/{:.0}|双抗{:.0}/{:.0}|2星HP {:.0}/AD {:.0}): {} - {}\n",
                    c.name,
                    c.cost,
                    c.traits.join("/"),
                    c.range,
                    c.start_mana,
                    c.max_mana,
                    c.armor,
                    c.mr,
                    c.hp_by_star[1],
                    c.ad_by_star[1],
                    c.skill_name,
                    c.skill_desc.chars().take(95).collect::<String>()
                ));
            }
        }
        for tname in trait_names {
            if let Some(t) = self.trait_by_name.get(tname) {
                out.push_str(&format!(
                    "- 羁绊【{}】: {}\n",
                    t.name,
                    t.desc.chars().take(90).collect::<String>()
                ));
            }
        }
        out
    }

    /// 纯 Rust 内置在线同步器：一键直连腾讯国服官方 gtimg 检查并增量更新三维数值与本地 PNG 头像库
    pub fn sync_online_gtimg(base_dir: &Path) -> Result<String, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("Mozilla/5.0")
            .build()
            .map_err(|e| e.to_string())?;

        let chess_json: Value = client
            .get("https://game.gtimg.cn/images/lol/act/img/tft/js/chess.js")
            .send()
            .map_err(|e| format!("请求国服官方接口失败: {e}"))?
            .json()
            .map_err(|e| format!("解析国服 JSON 失败: {e}"))?;

        let version = chess_json
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("latest")
            .to_string();
        let season = chess_json
            .get("season")
            .and_then(|v| v.as_str())
            .unwrap_or("2026.S19")
            .to_string();

        let raw_list = chess_json
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| "chess.js 缺少 data 数组".to_string())?;

        let mut merged: BTreeMap<(String, u8), ChampionData> = BTreeMap::new();
        for item in raw_list {
            let cost: u8 = item
                .get("price")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let name = item
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if cost == 0 || name.is_empty() {
                continue;
            }
            let races = item.get("races").and_then(|v| v.as_str()).unwrap_or("");
            let jobs = item.get("jobs").and_then(|v| v.as_str()).unwrap_or("");
            let mut traits: Vec<String> = races
                .split(',')
                .chain(jobs.split(','))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            traits.dedup();

            let role = item.get("chessRole").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let raw_desc = item
                .get("skillDetail")
                .or_else(|| item.get("skillIntroduce"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let skill_desc = strip_html_tags(raw_desc);
            let damage_type = if skill_desc.contains("物理伤害") && skill_desc.contains("魔法伤害") {
                "mixed"
            } else if role.contains("魔法") || skill_desc.contains("魔法伤害") {
                "magic"
            } else {
                "physical"
            }
            .to_string();
            let targeting_pattern = if role.contains("刺客")
                || ["冲向", "冲刺", "突进", "跃向", "切入", "最远", "后排"]
                    .iter()
                    .any(|k| skill_desc.contains(k))
            {
                "backline_dive"
            } else if ["所有敌人", "战场上", "2格内"].iter().any(|k| skill_desc.contains(k)) {
                "aoe_spread"
            } else {
                "front_focus"
            }
            .to_string();

            let icon_file = item.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let avatar_url = if icon_file.is_empty() {
                String::new()
            } else {
                format!("https://game.gtimg.cn/images/lol/act/img/tft/champions/{icon_file}")
            };

            let base_hp = parse_f32_field(item, "life", 700.0);
            let base_ad = parse_f32_field(item, "attack", 50.0);
            let hp_by_star = parse_slash_triple(item.get("lifeData").and_then(|v| v.as_str()), base_hp, 1.8);
            let ad_by_star = parse_slash_triple(item.get("attackData").and_then(|v| v.as_str()), base_ad, 1.5);

            let key = (name.clone(), cost);
            if let Some(existing) = merged.get_mut(&key) {
                for t in traits {
                    if !existing.traits.contains(&t) {
                        existing.traits.push(t);
                    }
                }
            } else {
                merged.insert(
                    key,
                    ChampionData {
                        id: item.get("chessId").and_then(|v| v.as_str()).unwrap_or(&name).to_string(),
                        name,
                        en_name: item.get("hero_EN_name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        cost,
                        traits,
                        role,
                        hp_by_star,
                        ad_by_star,
                        armor: parse_f32_field(item, "armor", 40.0),
                        mr: parse_f32_field(item, "spellBlock", 40.0),
                        attack_speed: parse_f32_field(item, "attackSpeed", 0.75),
                        range: parse_f32_field(item, "attackRange", 1.0) as u8,
                        start_mana: parse_f32_field(item, "startMagic", 0.0),
                        max_mana: parse_f32_field(item, "magic", 80.0),
                        damage_type,
                        targeting_pattern,
                        skill_name: item.get("skillName").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        skill_desc,
                        icon_file,
                        avatar_url,
                    },
                );
            }
        }

        let mut champions: Vec<ChampionData> = merged.into_values().collect();
        champions.sort_by(|a, b| a.cost.cmp(&b.cost).then_with(|| a.name.cmp(&b.name)));

        let static_dir = base_dir.join("data").join("static");
        let icon_dir = base_dir.join("data").join("icons").join("champions");
        fs::create_dir_all(&static_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&icon_dir).map_err(|e| e.to_string())?;

        // 增量下载缺失头像并更新本地视觉哈希指纹
        let mut sigs = Vec::new();
        let mut new_icons = 0usize;
        for ch in &champions {
            if ch.icon_file.is_empty() || ch.avatar_url.is_empty() {
                continue;
            }
            let icon_path = icon_dir.join(&ch.icon_file);
            if !icon_path.exists()
                && let Ok(resp) = client.get(&ch.avatar_url).send()
                && let Ok(bytes) = resp.bytes()
                && fs::write(&icon_path, &bytes).is_ok()
            {
                new_icons += 1;
            }
            if let Ok(im) = image::open(&icon_path) {
                let (h, rgb) = compute_dhash_and_rgb(&im);
                sigs.push(IconSignature {
                    name: ch.name.clone(),
                    cost: ch.cost,
                    icon_file: ch.icon_file.clone(),
                    dhash: format!("{h:016x}"),
                    avg_rgb: rgb,
                });
            }
        }

        fs::write(
            static_dir.join("champions.json"),
            serde_json::to_string_pretty(&champions).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            static_dir.join("icon_signatures.json"),
            serde_json::to_string_pretty(&sigs).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;

        let meta = serde_json::json!({
            "source": "gtimg_cn_official_rust",
            "version": version,
            "season": season,
            "counts": {
                "champions": champions.len(),
                "icon_signatures": sigs.len(),
                "newly_downloaded_icons": new_icons
            }
        });
        fs::write(
            static_dir.join("meta.json"),
            serde_json::to_string_pretty(&meta).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;

        Ok(format!(
            "同步完成: 赛季 {season} (补丁 {version}) | 弈子 {} 名 | 本地头像指纹 {} 个 (新增下载 {new_icons})",
            champions.len(),
            sigs.len()
        ))
    }
}

pub fn compute_dhash_and_rgb(img: &image::DynamicImage) -> (u64, [f32; 3]) {
    let gray = img.grayscale().resize_exact(9, 8, image::imageops::FilterType::Triangle);
    let mut bits: u64 = 0;
    for y in 0..8 {
        for x in 0..8 {
            let p1 = gray.get_pixel(x, y)[0];
            let p2 = gray.get_pixel(x + 1, y)[0];
            bits = (bits << 1) | u64::from(p1 > p2);
        }
    }
    let small = img.resize_exact(8, 8, image::imageops::FilterType::Triangle);
    let (mut r_sum, mut g_sum, mut b_sum) = (0.0f32, 0.0f32, 0.0f32);
    for y in 0..8 {
        for x in 0..8 {
            let px = small.get_pixel(x, y);
            r_sum += px[0] as f32;
            g_sum += px[1] as f32;
            b_sum += px[2] as f32;
        }
    }
    (bits, [r_sum / 64.0, g_sum / 64.0, b_sum / 64.0])
}

fn char_similarity(a: &str, b: &str) -> f32 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let max_len = ac.len().max(bc.len());
    if max_len == 0 {
        return 1.0;
    }
    let mut dp: Vec<usize> = (0..=bc.len()).collect();
    for (i, &ca) in ac.iter().enumerate() {
        let mut prev = dp[0];
        dp[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let temp = dp[j + 1];
            let cost = usize::from(ca != cb);
            dp[j + 1] = (dp[j + 1] + 1).min(dp[j] + 1).min(prev + cost);
            prev = temp;
        }
    }
    1.0 - (dp[bc.len()] as f32 / max_len as f32)
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut inside = false;
    for ch in input.chars() {
        if ch == '<' {
            inside = true;
            out.push(' ');
        } else if ch == '>' {
            inside = false;
        } else if !inside {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_f32_field(item: &Value, key: &str, default_val: f32) -> f32 {
    item.get(key)
        .and_then(|v| v.as_str().and_then(|s| s.parse::<f32>().ok()).or_else(|| v.as_f64().map(|f| f as f32)))
        .filter(|&v| v > 0.0 || key == "startMagic")
        .unwrap_or(default_val)
}

fn parse_slash_triple(raw: Option<&str>, base: f32, mult: f32) -> [f32; 3] {
    if let Some(s) = raw {
        let nums: Vec<f32> = s
            .split('/')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect();
        if nums.len() >= 3 && nums[1] > 0.0 {
            return [nums[0], nums[1], nums[2]];
        }
    }
    let b = if base > 0.0 { base } else { 600.0 };
    [b, (b * mult).round(), (b * mult * mult).round()]
}
