use image::GenericImageView;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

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

/// 腾讯国服官方多版本数据源端点（解析自 versionconfig.json）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialVersionEndpoint {
    pub season_id: String,
    pub raw_id: String,
    pub season_name: String,
    pub patch_hint: String,
    pub url_chess: String,
    pub url_race: String,
    pub url_job: String,
    pub url_equip: String,
    pub url_hex: String,
}

/// 大版本 / 多赛季独立档案元信息（供顶栏与设置页下拉热切换）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonProfileInfo {
    pub season_id: String,
    pub season_name: String,
    pub patch_version: String,
    pub champ_count: usize,
    pub trait_count: usize,
}

impl SeasonProfileInfo {
    pub fn display_label(&self) -> String {
        if self.champ_count == 0 {
            format!(
                "{} · {} (补丁 {} · 待同步棋子)",
                self.season_id, self.season_name, self.patch_version
            )
        } else {
            format!(
                "{} · {} (补丁 {} · {}弈子/{}羁绊)",
                self.season_id, self.season_name, self.patch_version, self.champ_count, self.trait_count
            )
        }
    }
}

#[derive(Debug, Clone)]
pub struct KnowledgeBase {
    pub season_id: String,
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
    item_by_name: BTreeMap<String, ItemData>,
    en_to_cn_champ: BTreeMap<String, String>,
    en_to_cn_item: BTreeMap<String, String>,
}

impl KnowledgeBase {
    pub fn seasons_root(base_dir: &Path) -> PathBuf {
        base_dir.join("data").join("seasons")
    }

    pub fn season_dir(base_dir: &Path, season_id: &str) -> PathBuf {
        Self::seasons_root(base_dir).join(season_id)
    }

    /// 初始化本地多赛季独立档案仓（确保主赛季 2026.S19 与返场/标准 1-5 费赛季档案均就绪）
    pub fn ensure_season_vault(base_dir: &Path) {
        let data_dir = base_dir.join("data");
        let root_static = data_dir.join("static");
        if !root_static.exists() {
            return;
        }

        // 1. 确保当前正式赛季 2026.S19 独立档案已建立
        let s19_dir = Self::season_dir(base_dir, "2026.S19");
        let s19_static = s19_dir.join("static");
        if !s19_static.join("champions.json").exists() {
            let _ = fs::create_dir_all(&s19_static);
            let _ = fs::copy(data_dir.join("season_rules.json"), s19_dir.join("season_rules.json"));
            for fname in [
                "meta.json",
                "champions.json",
                "traits.json",
                "items.json",
                "augments.json",
                "opgg_meta.json",
                "icon_signatures.json",
            ] {
                let src = root_static.join(fname);
                if src.exists() {
                    let _ = fs::copy(src, s19_static.join(fname));
                }
            }
        }

        // 2. 预置「返场怀旧 / 常规 1~5费标准赛季」独立规则模板（应对国服限时返场赛季切换）
        let rev_dir = Self::season_dir(base_dir, "Revival.Standard");
        let rev_static = rev_dir.join("static");
        if !rev_dir.join("season_rules.json").exists() {
            let _ = fs::create_dir_all(&rev_static);
            let standard_rules = serde_json::json!({
                "season_id": "Revival.Standard",
                "season_name": "返场怀旧 / 标准1-5费赛季模式",
                "pool_sizes": { "1": 30, "2": 25, "3": 18, "4": 10, "5": 9 },
                "active_unique_champions_default": { "5": 8 },
                "copies_for_three_star": 9,
                "reroll_cost": 2,
                "shop_slots": 5,
                "shop_odds": {
                    "2":  {"1": 1.00, "2": 0.00, "3": 0.00, "4": 0.00, "5": 0.00},
                    "3":  {"1": 0.75, "2": 0.25, "3": 0.00, "4": 0.00, "5": 0.00},
                    "4":  {"1": 0.55, "2": 0.30, "3": 0.15, "4": 0.00, "5": 0.00},
                    "5":  {"1": 0.45, "2": 0.33, "3": 0.20, "4": 0.02, "5": 0.00},
                    "6":  {"1": 0.30, "2": 0.40, "3": 0.25, "4": 0.05, "5": 0.00},
                    "7":  {"1": 0.19, "2": 0.30, "3": 0.40, "4": 0.10, "5": 0.01},
                    "8":  {"1": 0.18, "2": 0.25, "3": 0.32, "4": 0.22, "5": 0.03},
                    "9":  {"1": 0.15, "2": 0.20, "3": 0.25, "4": 0.30, "5": 0.10},
                    "10": {"1": 0.05, "2": 0.10, "3": 0.20, "4": 0.40, "5": 0.25}
                },
                "seven_cost_unlocks": {},
                "prismatic_quests": {}
            });
            let _ = fs::write(
                rev_dir.join("season_rules.json"),
                serde_json::to_string_pretty(&standard_rules).unwrap_or_default(),
            );
            // 复制基础静态库并过滤掉 7 费特殊弈子作为 1~5 费纯净返场模板
            if let Ok(raw_c) = fs::read_to_string(root_static.join("champions.json"))
                && let Ok(mut cs) = serde_json::from_str::<Vec<ChampionData>>(&raw_c)
            {
                cs.retain(|c| c.cost <= 5);
                let _ = fs::write(
                    rev_static.join("champions.json"),
                    serde_json::to_string_pretty(&cs).unwrap_or_default(),
                );
            }
            for fname in ["traits.json", "items.json", "augments.json", "icon_signatures.json"] {
                let src = root_static.join(fname);
                if src.exists() {
                    let _ = fs::copy(src, rev_static.join(fname));
                }
            }
            let rev_meta = serde_json::json!({
                "season": "Revival.Standard",
                "version": "1-5费通用",
                "source": "local_revival_profile"
            });
            let _ = fs::write(
                rev_static.join("meta.json"),
                serde_json::to_string_pretty(&rev_meta).unwrap_or_default(),
            );
        }
    }

    /// 内置国服常见大版本端点兜底表（离线未拉取 versionconfig.json 时亦能自由切换多版本）
    pub fn builtin_official_endpoints() -> Vec<OfficialVersionEndpoint> {
        vec![
            OfficialVersionEndpoint {
                season_id: "2026.S19".into(),
                raw_id: "s19".into(),
                season_name: "棱彩音乐盛典".into(),
                patch_hint: "16.24".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/chess.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/race.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/job.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/equip.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/hex.js".into(),
            },
            OfficialVersionEndpoint {
                season_id: "s18m18".into(),
                raw_id: "s18m18".into(),
                season_name: "自然之力恭喜发财".into(),
                patch_hint: "16.21".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/chess-1230.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/race-1230.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/job-1230.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/equip-1230.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/hex-1230.js".into(),
            },
            OfficialVersionEndpoint {
                season_id: "s18".into(),
                raw_id: "s18".into(),
                season_name: "自然之力".into(),
                patch_hint: "16.17".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.23-2026.S18/chess.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.23-2026.S18/race.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.23-2026.S18/job.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.23-2026.S18/equip.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.23-2026.S18/hex.js".into(),
            },
            OfficialVersionEndpoint {
                season_id: "s16m17".into(),
                raw_id: "s16m17".into(),
                season_name: "Set16恭喜发财".into(),
                patch_hint: "16.14".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/chess-1210.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/race-1210.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/job-1210.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/equip-1210.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/hex-1210.js".into(),
            },
            OfficialVersionEndpoint {
                season_id: "s17m17".into(),
                raw_id: "s17m17".into(),
                season_name: "七周年时光机".into(),
                patch_hint: "16.12".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/chess-6120.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/race-6120.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/job-6120.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/equip-6120.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/hex-6120.js".into(),
            },
            OfficialVersionEndpoint {
                season_id: "s4.5m16".into(),
                raw_id: "s4.5m16".into(),
                season_name: "回归赛季：瑞兽闹新春".into(),
                patch_hint: "16.2".into(),
                url_chess: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.7-2026.S16-6110/chess-6110.js".into(),
                url_race: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.7-2026.S16-6110/race-6110.js".into(),
                url_job: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.7-2026.S16-6110/job-6110.js".into(),
                url_equip: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.7-2026.S16-6110/equip-6110.js".into(),
                url_hex: "https://game.gtimg.cn/images/lol/act/img/tft/js/16.7-2026.S16-6110/hex-6110.js".into(),
            },
        ]
    }

    pub fn load_official_catalog(base_dir: &Path) -> Vec<OfficialVersionEndpoint> {
        let p = Self::seasons_root(base_dir).join("official_catalog.json");
        if let Ok(txt) = fs::read_to_string(p)
            && let Ok(list) = serde_json::from_str::<Vec<OfficialVersionEndpoint>>(&txt)
            && !list.is_empty()
        {
            return list;
        }
        Self::builtin_official_endpoints()
    }

    /// 在线拉取腾讯国服官方多版本目录总表 versionconfig.json（取最近 8 个在架/返场/恭喜发财大版本）
    pub fn refresh_official_catalog(base_dir: &Path) -> Result<Vec<OfficialVersionEndpoint>, String> {
        Self::ensure_season_vault(base_dir);
        let client = crate::config::build_direct_client(12)?;
        let arr: Vec<Value> = client
            .get("https://game.gtimg.cn/images/lol/tfth5lib/v1/versionconfig.json")
            .send()
            .map_err(|e| format!("请求国服多版本总表失败: {e}"))?
            .json()
            .map_err(|e| format!("解析国服多版本总表失败: {e}"))?;

        let mut list = Vec::new();
        for item in arr.into_iter().take(8) {
            let raw_id = item
                .get("idSeason")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let url_chess = item
                .get("urlChessData")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if raw_id.is_empty() || url_chess.is_empty() {
                continue;
            }
            let season_id = if raw_id.eq_ignore_ascii_case("s19") {
                "2026.S19".to_string()
            } else {
                raw_id.clone()
            };
            let season_name = item
                .get("stringName")
                .and_then(|v| v.as_str())
                .unwrap_or(&season_id)
                .trim()
                .to_string();
            let patch_hint = item
                .get("arrVersionLimit")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|x| x.as_str())
                .unwrap_or("latest")
                .trim()
                .to_string();

            list.push(OfficialVersionEndpoint {
                season_id,
                raw_id,
                season_name,
                patch_hint,
                url_chess,
                url_race: item
                    .get("urlRaceData")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                url_job: item
                    .get("urlJobData")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                url_equip: item
                    .get("urlEquipData")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                url_hex: item
                    .get("urlBuffData")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            });
        }

        if list.is_empty() {
            return Err("versionconfig.json 未返回有效赛季条目".into());
        }
        let _ = fs::create_dir_all(Self::seasons_root(base_dir));
        let _ = fs::write(
            Self::seasons_root(base_dir).join("official_catalog.json"),
            serde_json::to_string_pretty(&list).unwrap_or_default(),
        );
        Ok(list)
    }

    pub fn resolve_endpoint_for_season(base_dir: &Path, target_season_id: &str) -> OfficialVersionEndpoint {
        let catalog = Self::load_official_catalog(base_dir);
        if let Some(ep) = catalog.iter().find(|e| {
            e.season_id.eq_ignore_ascii_case(target_season_id)
                || e.raw_id.eq_ignore_ascii_case(target_season_id)
        }) {
            return ep.clone();
        }
        // 对于归档快照（如 s18m18_P16_21 或 2026.S19_P16_24），按前缀匹配原赛季端点
        if let Some((prefix, _)) = target_season_id.split_once("_P")
            && let Some(ep) = catalog.iter().find(|e| {
                e.season_id.eq_ignore_ascii_case(prefix) || e.raw_id.eq_ignore_ascii_case(prefix)
            })
        {
            let mut cloned = ep.clone();
            cloned.season_id = target_season_id.to_string();
            return cloned;
        }
        let mut fallback = Self::builtin_official_endpoints().remove(0);
        fallback.season_id = target_season_id.to_string();
        if target_season_id == "Revival.Standard" {
            fallback.season_name = "返场怀旧 / 标准1-5费赛季模式".into();
        }
        fallback
    }

    /// 枚举本地已归档 + 国服官方可切换的全部大版本列表
    pub fn list_seasons(base_dir: &Path) -> Vec<SeasonProfileInfo> {
        Self::ensure_season_vault(base_dir);
        let catalog = Self::load_official_catalog(base_dir);
        let root = Self::seasons_root(base_dir);
        let mut map: BTreeMap<String, SeasonProfileInfo> = BTreeMap::new();

        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let sid = entry.file_name().to_string_lossy().to_string();
                let rules: SeasonRules = fs::read_to_string(p.join("season_rules.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let meta_val: Value = fs::read_to_string(p.join("static").join("meta.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or(Value::Null);
                let patch = meta_val
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("latest")
                    .to_string();
                let champs: Vec<ChampionData> = fs::read_to_string(p.join("static").join("champions.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let trs: Vec<TraitData> = fs::read_to_string(p.join("static").join("traits.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();

                let sname = if !rules.season_name.is_empty() {
                    rules.season_name
                } else if let Some(ep) = catalog.iter().find(|e| e.season_id == sid) {
                    ep.season_name.clone()
                } else {
                    sid.clone()
                };
                map.insert(
                    sid.clone(),
                    SeasonProfileInfo {
                        season_id: sid,
                        season_name: sname,
                        patch_version: patch,
                        champ_count: champs.len(),
                        trait_count: trs.len(),
                    },
                );
            }
        }

        // 合并官方在架/返场大版本（尚未下载棋子库的显示为“待同步棋子”）
        let mut ordered = Vec::new();
        for ep in &catalog {
            if let Some(mut existing) = map.remove(&ep.season_id) {
                if existing.season_name == existing.season_id {
                    existing.season_name = ep.season_name.clone();
                }
                ordered.push(existing);
            } else {
                ordered.push(SeasonProfileInfo {
                    season_id: ep.season_id.clone(),
                    season_name: ep.season_name.clone(),
                    patch_version: ep.patch_hint.clone(),
                    champ_count: 0,
                    trait_count: 0,
                });
            }
        }
        // 追加本地其余归档快照与 Revival.Standard
        let mut rest: Vec<SeasonProfileInfo> = map.into_values().collect();
        rest.sort_by(|a, b| b.season_id.cmp(&a.season_id));
        ordered.extend(rest);
        ordered
    }

    /// 将当前赛季与羁绊状态一键归档为独立版本快照（应对季中大改版回溯或双版本并存）
    pub fn archive_season_snapshot(base_dir: &Path, from_season_id: &str) -> Result<String, String> {
        Self::ensure_season_vault(base_dir);
        let kb = Self::load_season(base_dir, from_season_id);
        let new_id = format!("{}_P{}", kb.season_id, kb.version.replace('.', "_"));
        let src_dir = Self::season_dir(base_dir, &kb.season_id);
        let dst_dir = Self::season_dir(base_dir, &new_id);
        let dst_static = dst_dir.join("static");
        fs::create_dir_all(&dst_static).map_err(|e| e.to_string())?;

        let mut rules = kb.season_rules.clone();
        rules.season_id = new_id.clone();
        rules.season_name = format!("{} [归档快照 {}]", kb.season_rules.season_name, kb.version);
        fs::write(
            dst_dir.join("season_rules.json"),
            serde_json::to_string_pretty(&rules).unwrap_or_default(),
        )
        .map_err(|e| e.to_string())?;

        if let Ok(entries) = fs::read_dir(src_dir.join("static")) {
            for e in entries.flatten() {
                if e.path().is_file() {
                    let _ = fs::copy(e.path(), dst_static.join(e.file_name()));
                }
            }
        }
        Ok(new_id)
    }

    #[cfg(test)]
    pub fn load(base_dir: &Path) -> Self {
        Self::load_season(base_dir, "2026.S19")
    }

    pub fn load_season(base_dir: &Path, season_id: &str) -> Self {
        Self::ensure_season_vault(base_dir);
        let candidate_dir = Self::season_dir(base_dir, season_id);
        let catalog = Self::load_official_catalog(base_dir);
        let matched_ep = catalog
            .iter()
            .find(|e| e.season_id == season_id || e.raw_id == season_id);

        let (rules_path, static_dir, resolved_id) = if candidate_dir.join("static").exists() {
            (
                candidate_dir.join("season_rules.json"),
                candidate_dir.join("static"),
                season_id.to_string(),
            )
        } else if let Some(ep) = matched_ep {
            // 用户切换到了一个尚未同步本地棋子的官方大版本：创建独立空仓并保留该大版本选中态，等待点击【同步版本棋子】！
            let s_dir = candidate_dir.join("static");
            let _ = fs::create_dir_all(&s_dir);
            (
                candidate_dir.join("season_rules.json"),
                s_dir,
                ep.season_id.clone(),
            )
        } else {
            let data_dir = base_dir.join("data");
            (
                data_dir.join("season_rules.json"),
                data_dir.join("static"),
                "2026.S19".to_string(),
            )
        };

        let mut season_rules: SeasonRules = fs::read_to_string(&rules_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if season_rules.season_id.is_empty() {
            season_rules.season_id = resolved_id.clone();
        }
        if season_rules.season_name.is_empty() {
            if let Some(ep) = matched_ep {
                season_rules.season_name = ep.season_name.clone();
            } else {
                season_rules.season_name = resolved_id.clone();
            }
        }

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
        let item_by_name = items.iter().map(|it| (it.name.clone(), it.clone())).collect();

        Self {
            season_id: resolved_id,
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
            item_by_name,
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

    pub fn get_trait(&self, name: &str) -> Option<&TraitData> {
        self.trait_by_name.get(name)
    }

    pub fn get_item(&self, name: &str) -> Option<&ItemData> {
        self.item_by_name.get(name)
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

    /// 中文 OCR 近形字编辑距离 + 子串纠错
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
        let mut names: Vec<&String> = self.champ_by_name.keys().collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
        for name in &names {
            if name.chars().count() >= 2 && cleaned.contains(name.as_str()) {
                return Some((*name).clone());
            }
        }
        let mut best: Option<(f32, String)> = None;
        for name in names {
            let sim = char_similarity(&cleaned, name);
            if sim >= 0.60 && best.as_ref().is_none_or(|(b, _)| sim > *b) {
                best = Some((sim, (*name).clone()));
            }
        }
        best.map(|(_, n)| n)
    }

    /// 2D 官方头像本地 64-bit dHash + RGB 色彩指纹毫秒匹配（离线 0 训练）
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
            let score = hamming + rgb_dist * 0.08;
            if hamming <= 18.0 && best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, sig.name.clone()));
            }
        }
        best.map(|(s, n)| (n, (1.0 - s / 32.0).clamp(0.1, 1.0)))
    }

    /// 羁绊二分图最短拼图求解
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
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().take(top_k).map(|(_, _, n, tr)| (n, tr)).collect()
    }

    pub fn build_fact_context(&self, champ_names: &[String], trait_names: &[String]) -> String {
        let mut out = format!(
            "【本地预存知识库】大版本: {} · {} (补丁 {})\n",
            self.season_id, self.season_rules.season_name, self.version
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
                    t.desc.chars().take(95).collect::<String>()
                ));
            }
        }
        out
    }

    /// 针对用户当前选中的指定大版本（target_season_id），精准同步该大版本专属的 5 大官方接口
    /// （弈子三维 + 特质/职业羁绊 + 装备 + 海克斯 + 缺失头像下载 + 视觉哈希签名重建），严格锁定写入当前大版本档案仓！
    pub fn sync_season_champions_for(
        base_dir: &Path,
        target_season_id: &str,
    ) -> Result<(String, String), String> {
        Self::ensure_season_vault(base_dir);
        let _ = Self::refresh_official_catalog(base_dir);
        let ep = Self::resolve_endpoint_for_season(base_dir, target_season_id);
        let client = crate::config::build_direct_client(22)?;

        let chess_json: Value = client
            .get(&ep.url_chess)
            .send()
            .map_err(|e| format!("请求大版本 [{}] 弈子库失败: {e}", ep.season_name))?
            .json()
            .map_err(|e| format!("解析大版本 [{}] chess JSON 失败: {e}", ep.season_name))?;

        let version = chess_json
            .get("version")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&ep.patch_hint)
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
        if target_season_id == "Revival.Standard" {
            champions.retain(|c| c.cost <= 5);
        }
        champions.sort_by(|a, b| a.cost.cmp(&b.cost).then_with(|| a.name.cmp(&b.name)));

        // 2. 同步该大版本专属的特质 (url_race) 与职业 (url_job) 羁绊库
        let mut synced_traits: Vec<TraitData> = Vec::new();
        for (kind, endpoint) in [("race", ep.url_race.as_str()), ("job", ep.url_job.as_str())] {
            if endpoint.is_empty() {
                continue;
            }
            if let Ok(resp) = client.get(endpoint).send()
                && let Ok(val) = resp.json::<Value>()
                && let Some(arr) = val.get("data").and_then(|d| d.as_array())
            {
                for tr in arr {
                    let tname = tr.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                    if tname.is_empty() {
                        continue;
                    }
                    let id = tr
                        .get("raceId")
                        .or_else(|| tr.get("jobId"))
                        .and_then(|v| v.as_str())
                        .unwrap_or(&tname)
                        .to_string();
                    let intro = strip_html_tags(tr.get("introduce").and_then(|v| v.as_str()).unwrap_or(""));
                    let mut level_parts = Vec::new();
                    if let Some(lv_obj) = tr.get("level").and_then(|l| l.as_object()) {
                        for (k, v) in lv_obj {
                            if let Some(s) = v.as_str() {
                                level_parts.push(format!("({k}){}", strip_html_tags(s)));
                            }
                        }
                    }
                    let full_desc = if level_parts.is_empty() {
                        intro
                    } else {
                        format!("{intro} {}", level_parts.join(" "))
                    };
                    if !synced_traits.iter().any(|x| x.name == tname) {
                        synced_traits.push(TraitData {
                            id,
                            name: tname,
                            kind: kind.to_string(),
                            desc: full_desc,
                        });
                    }
                }
            }
        }

        // 3. 同步该大版本专属的装备与转职纹章 (url_equip)
        let mut synced_items: Vec<ItemData> = Vec::new();
        if !ep.url_equip.is_empty()
            && let Ok(resp) = client.get(&ep.url_equip).send()
            && let Ok(val) = resp.json::<Value>()
            && let Some(arr) = val.get("data").and_then(|d| d.as_array())
        {
            for eq in arr {
                let iname = eq.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if iname.is_empty() {
                    continue;
                }
                synced_items.push(ItemData {
                    id: eq.get("equipId").and_then(|v| v.as_str()).unwrap_or(&iname).to_string(),
                    name: iname,
                    effect: strip_html_tags(eq.get("effect").and_then(|v| v.as_str()).unwrap_or("")),
                    keywords: eq.get("keywords").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    image_url: eq.get("imagePath").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                });
            }
        }

        // 4. 同步该大版本专属的海克斯强化符文 (url_hex，兼容 data 为 dict 或 list)
        let mut synced_augments: Vec<AugmentData> = Vec::new();
        if !ep.url_hex.is_empty()
            && let Ok(resp) = client.get(&ep.url_hex).send()
            && let Ok(val) = resp.json::<Value>()
            && let Some(d) = val.get("data")
        {
            let iter_vals: Vec<&Value> = if let Some(obj) = d.as_object() {
                obj.values().collect()
            } else if let Some(arr) = d.as_array() {
                arr.iter().collect()
            } else {
                Vec::new()
            };
            for hx in iter_vals {
                let hname = hx.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if !hname.is_empty() {
                    synced_augments.push(AugmentData {
                        id: hx.get("hexId").and_then(|v| v.as_str()).unwrap_or(&hname).to_string(),
                        name: hname,
                        desc: strip_html_tags(hx.get("description").and_then(|v| v.as_str()).unwrap_or("")),
                    });
                }
            }
        }

        // 严格锁定写入用户指定的当前大版本档案仓，绝不跳回其他版本！
        let locked_season = target_season_id.to_string();
        let target_season_dir = Self::season_dir(base_dir, &locked_season);
        let target_static = target_season_dir.join("static");
        fs::create_dir_all(&target_static).map_err(|e| e.to_string())?;
        if !target_season_dir.join("season_rules.json").exists() {
            let has_seven_cost = champions.iter().any(|c| c.cost >= 7);
            let base_rules_src = if has_seven_cost {
                base_dir.join("data").join("season_rules.json")
            } else {
                Self::season_dir(base_dir, "Revival.Standard").join("season_rules.json")
            };
            if let Ok(raw_r) = fs::read_to_string(base_rules_src)
                && let Ok(mut sr) = serde_json::from_str::<SeasonRules>(&raw_r)
            {
                sr.season_id = locked_season.clone();
                sr.season_name = ep.season_name.clone();
                if !has_seven_cost {
                    sr.seven_cost_unlocks.clear();
                    sr.prismatic_quests.clear();
                }
                let _ = fs::write(
                    target_season_dir.join("season_rules.json"),
                    serde_json::to_string_pretty(&sr).unwrap_or_default(),
                );
            }
        }

        let icon_dir = base_dir.join("data").join("icons").join("champions");
        let item_icon_dir = base_dir.join("data").join("icons").join("items");
        fs::create_dir_all(&icon_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&item_icon_dir).map_err(|e| e.to_string())?;

        // 增量下载缺失英雄头像与装备贴图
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

        for it in &synced_items {
            if let Some(fname) = it.image_url.rsplit('/').next()
                && !fname.is_empty()
            {
                let p = item_icon_dir.join(fname);
                if !p.exists()
                    && let Ok(resp) = client.get(&it.image_url).send()
                    && let Ok(bytes) = resp.bytes()
                {
                    let _ = fs::write(&p, &bytes);
                }
            }
        }

        // 仅写入当前目标赛季档案仓（仅当目标为主赛季 2026.S19 时才镜像到根 data/static）
        let mut write_dirs = vec![target_static];
        if locked_season == "2026.S19" {
            write_dirs.push(base_dir.join("data").join("static"));
        }
        for dir in &write_dirs {
            let _ = fs::create_dir_all(dir);
            let _ = fs::write(
                dir.join("champions.json"),
                serde_json::to_string_pretty(&champions).unwrap_or_default(),
            );
            let _ = fs::write(
                dir.join("icon_signatures.json"),
                serde_json::to_string_pretty(&sigs).unwrap_or_default(),
            );
            if !synced_traits.is_empty() {
                let _ = fs::write(
                    dir.join("traits.json"),
                    serde_json::to_string_pretty(&synced_traits).unwrap_or_default(),
                );
            }
            if !synced_items.is_empty() {
                let _ = fs::write(
                    dir.join("items.json"),
                    serde_json::to_string_pretty(&synced_items).unwrap_or_default(),
                );
            }
            if !synced_augments.is_empty() {
                let _ = fs::write(
                    dir.join("augments.json"),
                    serde_json::to_string_pretty(&synced_augments).unwrap_or_default(),
                );
            }
            let meta = serde_json::json!({
                "source": "gtimg_cn_official_rust",
                "version": version,
                "season": locked_season,
                "season_name": ep.season_name,
                "counts": {
                    "champions": champions.len(),
                    "traits": synced_traits.len(),
                    "items": synced_items.len(),
                    "augments": synced_augments.len(),
                    "newly_downloaded_icons": new_icons
                }
            });
            let _ = fs::write(
                dir.join("meta.json"),
                serde_json::to_string_pretty(&meta).unwrap_or_default(),
            );
        }

        Ok((
            locked_season.clone(),
            format!(
                "已同步【{} · {}】(补丁 {version}) · 弈子 {} (新下载头像 {}) · 羁绊 {} · 装备 {} · 符文 {}",
                locked_season,
                ep.season_name,
                champions.len(),
                new_icons,
                synced_traits.len(),
                synced_items.len(),
                synced_augments.len()
            ),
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
        .and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<f32>().ok())
                .or_else(|| v.as_f64().map(|f| f as f32))
        })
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
