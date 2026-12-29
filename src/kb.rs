use crate::state::BaseStrategyIntent;
use crate::unit_compare::UnitCompareEngine;
use image::GenericImageView;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentUpdateAction {
    Set(BaseStrategyIntent),
    Clear,
    NoChange,
}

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

fn default_deck_source() -> String {
    "OP.GG".to_string()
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
    /// 数据来源标签："OP.GG+Blitz" (双源同核认证) | "OP.GG" | "Blitz" | "动态推演"
    #[serde(default = "default_deck_source")]
    pub source: String,
    /// Blitz 选秀与野怪开局刚需基础散件优先级（如 ["反曲之弓", "拳套", "暴风大剑"]）
    #[serde(default)]
    pub carousel_priority: Vec<String>,
    /// Blitz 阵容绑定的专属/核心海克斯强化中文名（如英雄强化或羁绊之冕）
    #[serde(default)]
    pub anchor_augments: Vec<String>,
    /// 运营与搜牌节奏标签（如 "6级慢D追三", "3-2拉6搜~59G", "速8运营"）
    #[serde(default)]
    pub playstyle_tags: Vec<String>,
    /// Blitz 大数据真实关键人口升级阶段映射（如 {"6": "3-2", "8": "4-2"}）
    #[serde(default)]
    pub key_level_stages: BTreeMap<String, String>,
    /// Blitz 实战统计定阵条件与吃鸡胜负手提示
    #[serde(default)]
    pub play_condition_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AugmentData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub desc: String,
}

/// 零硬编码海克斯强化实战战术分类（由 `augments.json` 名称与描述语义自动推导）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AugmentTacticalCategory {
    HeroSpecific(String), // 英雄专属强化（直接绑定专属赌狗主C）
    TraitEmblem(String),  // 羁绊纹章 / 之徽 / 之冕 / 羁绊天梯
    FastLevelXp,          // 经验加速 / 速8速9运营类（如升级咯、清晰头脑、耐心学习）
    RerollTempo,          // 免费刷新 / 低费赌狗节奏类（如DD街区、棱彩门票、羽量级）
    PureEconomy,          // 纯经济复利 / 爆金币类（如对冲基金、利滚利、高级贷款、存心失利）
    ItemArtifact,         // 装备 / 神器 / 光明圣物 / 百宝袋类
    CombatPower,          // 即时通用团队或C位战力类（如珠光莲花、飞升、狩猎律动、穿透治疗）
}

impl AugmentTacticalCategory {
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::HeroSpecific(_) => "英雄专属",
            Self::TraitEmblem(_) => "羁绊转职",
            Self::FastLevelXp => "经验速升",
            Self::RerollTempo => "D牌赌狗",
            Self::PureEconomy => "纯经济类",
            Self::ItemArtifact => "装备补强",
            Self::CombatPower => "即时战力",
        }
    }

    pub fn is_pure_econ_or_xp(&self) -> bool {
        matches!(self, Self::PureEconomy | Self::FastLevelXp)
    }

    pub fn is_combat_or_item(&self) -> bool {
        matches!(
            self,
            Self::CombatPower | Self::ItemArtifact | Self::HeroSpecific(_) | Self::TraitEmblem(_)
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IconSignature {
    pub name: String,
    pub cost: u8,
    pub icon_file: String,
    pub dhash: String,
    pub avg_rgb: [f32; 3],
}

/// 10 大跨赛季通用基础装备组件标准名
pub const BASE_ITEM_COMPONENTS: [&str; 10] = [
    "暴风大剑",
    "反曲之弓",
    "无用大棒",
    "女神之泪",
    "锁子甲",
    "负极斗篷",
    "巨人腰带",
    "拳套",
    "金铲铲",
    "金锅锅",
];

/// 本地离线装备图标指纹（用于左侧装备席与棋子头顶 2D 装备框的 0-Token 散件/成装/纹章视觉识别）
#[derive(Debug, Clone)]
pub struct ItemIconSignature {
    pub name: String,
    pub is_component: bool,
    pub is_emblem: bool,
    pub dhash: u64,
    pub avg_rgb: [f32; 3],
    /// 中心 76% 区域归一化 16x16 彩色 ZNCC 零均值单位范数向量（长度 16*16*3 = 768）
    pub zncc_rgb16: Vec<f32>,
}

pub const SPRITE_ZNCC_DIM: u32 = 32;

/// 按大版本隔离的静态棋子静止造型模板 (`data/seasons/<season_id>/sprites/*.png`)
/// `*_ingame*.png` 代表来自真实 720p 游戏画面/视频帧的切片，优先级高于离线预渲染底座
#[derive(Debug, Clone)]
pub struct SpriteTemplate {
    pub champ_name: String,
    pub is_ingame: bool,
    /// 前景像素索引 (`y * 32 + x`)
    pub fg_indices: Vec<u16>,
    /// 前景像素 R, G, B 联合去均值且 L2 单位归一化向量（长度 `fg_indices.len() * 3`）
    pub norm_rgb: Vec<f32>,
    pub avg_rgb: [f32; 3],
}

/// 腾讯国服官方英雄解锁任务（解析自 `urlHeroTaskData`，覆盖 1~7 费全部需任务解锁的英雄）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OfficialHeroTask {
    #[serde(alias = "Name", default)]
    pub name: String,
    #[serde(default)]
    pub apiname: String,
    #[serde(alias = "Cost", default)]
    pub cost: u8,
    #[serde(default)]
    pub desc: String,
    #[serde(rename = "requiredLevel", default)]
    pub required_level: Option<u8>,
}

/// 腾讯国服官方棱彩羁绊任务（解析自 `urlPrismaticTraitTaskData`）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OfficialPrismaticTask {
    #[serde(rename = "traitApiname", default)]
    pub trait_apiname: String,
    #[serde(rename = "augmentApinames", default)]
    pub augment_apinames: Vec<String>,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnlockRule {
    pub min_level: u8,
    #[serde(default)]
    pub non_unique_traits_required: u8,
    #[serde(default)]
    pub traits: Vec<String>,
    pub condition: String,
    #[serde(default)]
    pub first_shop_guaranteed: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreakBracketRule {
    pub min_streak: i32,
    pub max_streak: i32,
    pub bonus_gold: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonEconRules {
    #[serde(default = "default_five_i32")]
    pub base_max_interest: i32,
    #[serde(default = "default_one_i32")]
    pub pvp_win_coin: i32,
    #[serde(default = "default_true")]
    pub pve_preserves_and_pays_streak: bool,
    #[serde(default = "default_streak_brackets")]
    pub streak_brackets: Vec<StreakBracketRule>,
    #[serde(default = "default_pve_orb_gold")]
    pub pve_orb_expected_gold: BTreeMap<String, [i32; 3]>,
}

impl Default for SeasonEconRules {
    fn default() -> Self {
        Self {
            base_max_interest: 5,
            pvp_win_coin: 1,
            pve_preserves_and_pays_streak: true,
            streak_brackets: default_streak_brackets(),
            pve_orb_expected_gold: default_pve_orb_gold(),
        }
    }
}

impl SeasonEconRules {
    /// 根据连胜或连败的绝对层数返回本赛季规则下的回合结算赏金
    pub fn streak_bonus_for(&self, streak_abs: i32) -> i32 {
        let s = streak_abs.abs();
        for b in &self.streak_brackets {
            if s >= b.min_streak && s <= b.max_streak {
                return b.bonus_gold;
            }
        }
        0
    }

    /// 返回指定野怪回合的 [保守爆金, 数学期望爆金, 欧皇全金法球上限]
    pub fn pve_orb_gold_triple(&self, stage: &str) -> Option<[i32; 3]> {
        self.pve_orb_expected_gold.get(stage.trim()).copied()
    }
}

/// 版本化玩家失败扣血规则（零硬编码：由 season_rules.json 的 player_damage_rules 驱动，兼容现代 1/1/1 与怀旧 2/2/2/1... 公式）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonPlayerDamageRules {
    #[serde(default = "default_stage_base_damage")]
    pub stage_base_damage: BTreeMap<String, i32>,
    #[serde(default = "default_surviving_unit_weights")]
    pub surviving_unit_weights: Vec<i32>,
}

impl Default for SeasonPlayerDamageRules {
    fn default() -> Self {
        Self {
            stage_base_damage: default_stage_base_damage(),
            surviving_unit_weights: default_surviving_unit_weights(),
        }
    }
}

impl SeasonPlayerDamageRules {
    pub fn stage_major(stage: &str) -> u32 {
        stage
            .trim()
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .unwrap_or(2)
            .clamp(1, 9)
    }

    pub fn stage_base_for(&self, stage: &str) -> i32 {
        let major = Self::stage_major(stage);
        let key = major.min(8).to_string();
        self.stage_base_damage.get(&key).copied().unwrap_or(match major {
            1 => 0,
            2 => 2,
            3 => 5,
            4 => 7,
            5 => 9,
            6 => 11,
            7 => 17,
            _ => 150,
        })
    }

    pub fn unit_damage_for(&self, surviving_units: i32) -> i32 {
        if surviving_units <= 0 {
            return 0;
        }
        let n = surviving_units as usize;
        let mut dmg = 0;
        for i in 0..n {
            dmg += self.surviving_unit_weights.get(i).copied().unwrap_or(1);
        }
        dmg
    }

    /// 精确计算在指定阶段输给 `surviving_units` 只存活敌军时的总扣血量
    pub fn loss_damage(&self, stage: &str, surviving_units: i32) -> i32 {
        if surviving_units <= 0 {
            return 0;
        }
        self.stage_base_for(stage) + self.unit_damage_for(surviving_units)
    }

    /// 从屏幕实测单轮 PVP 掉血量反推敌方场上剩余存活棋子数
    pub fn invert_surviving_units(&self, stage: &str, hp_lost: i32) -> i32 {
        if hp_lost <= 0 {
            return 0;
        }
        let rem = (hp_lost - self.stage_base_for(stage)).max(1);
        let mut acc = 0;
        let mut units = 0;
        while acc < rem && units < 14 {
            acc += self
                .surviving_unit_weights
                .get(units as usize)
                .copied()
                .unwrap_or(1);
            units += 1;
        }
        units.max(1)
    }

    /// 推算指定回合大厅对手的标准登场人口数（随阶段与小回合平滑递增）
    pub fn expected_lobby_board_size(stage: &str) -> i32 {
        let s = stage.trim();
        let major = Self::stage_major(s);
        let minor = s
            .split_once('-')
            .and_then(|(_, r)| r.chars().next())
            .and_then(|c| c.to_digit(10))
            .unwrap_or(2);
        match (major, minor) {
            (1, _) => 3,
            (2, 1..=3) => 4,
            (2, _) => 5,
            (3, 1..=4) => 6,
            (3, _) => 7,
            (4, 1) => 7,
            (4, _) => 8,
            (5, 1) => 8,
            (5, _) => 9,
            (6, 1..=2) => 9,
            _ => 10,
        }
    }
}

fn default_stage_base_damage() -> BTreeMap<String, i32> {
    [
        ("1", 0),
        ("2", 2),
        ("3", 5),
        ("4", 7),
        ("5", 9),
        ("6", 11),
        ("7", 17),
        ("8", 150),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

fn default_surviving_unit_weights() -> Vec<i32> {
    vec![1; 12]
}

fn default_five_i32() -> i32 {
    5
}
fn default_one_i32() -> i32 {
    1
}
fn default_true() -> bool {
    true
}
fn default_streak_brackets() -> Vec<StreakBracketRule> {
    vec![
        StreakBracketRule { min_streak: 3, max_streak: 4, bonus_gold: 1 },
        StreakBracketRule { min_streak: 5, max_streak: 5, bonus_gold: 2 },
        StreakBracketRule { min_streak: 6, max_streak: 99, bonus_gold: 3 },
    ]
}
fn default_pve_orb_gold() -> BTreeMap<String, [i32; 3]> {
    [
        ("1-2", [1, 2, 4]),
        ("1-3", [1, 2, 5]),
        ("1-4", [2, 3, 6]),
        ("2-7", [2, 4, 10]),
        ("3-7", [3, 5, 12]),
        ("4-7", [4, 6, 15]),
        ("5-7", [4, 6, 16]),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

/// 从 augments.json 零硬编码自动编译的【持续型经济 / 利息上限 / 连胜败补偿海克斯修饰符】
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AugmentEconModifier {
    pub augment_name: String,
    pub override_max_interest: Option<i32>,
    pub extra_max_interest: i32,
    pub disable_interest: bool,
    pub per_round_gold: i32,
    pub per_loss_gold: i32,
    pub per_stage_start_gold: i32,
    pub free_rerolls_per_round: i32,
    pub over_50_reroll_cap_gold: Option<i32>,
    pub set_win_streak_to: Option<i32>,
    pub capital_gains_pct_at_3_3: Option<i32>,
    pub birthday_present_level_rebate: bool,
    pub short_tag: String,
}

/// 从 items.json / champions.json / traits.json 零硬编码自动编译的【金鳞龙生财神器 / 打钱弈子 / 产经验弈子与羁绊修饰符】
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourceEconModifier {
    pub kind: String, // "装备" / "弈子" / "羁绊"
    pub name: String,
    pub expected_gold_per_round: f32,
    pub max_gold_per_round: i32,
    pub expected_xp_per_round: f32,
    pub win_only_xp: i32,
    pub recommended_gold_floor: i32,
    pub short_tag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SeasonEncounterXpRule {
    pub id: String,
    pub name: String,
    pub extra_passive_xp_per_round: i32,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonXpRules {
    #[serde(default = "default_max_level")]
    pub max_level: u8,
    #[serde(default = "default_two")]
    pub base_passive_xp_per_round: i32,
    #[serde(default = "default_four")]
    pub base_buy_gold: i32,
    #[serde(default = "default_four")]
    pub base_buy_xp: i32,
    #[serde(default = "default_level_thresholds")]
    pub level_thresholds: BTreeMap<String, i32>,
    #[serde(default)]
    pub season_encounters: Vec<SeasonEncounterXpRule>,
}

impl Default for SeasonXpRules {
    fn default() -> Self {
        Self {
            max_level: default_max_level(),
            base_passive_xp_per_round: default_two(),
            base_buy_gold: default_four(),
            base_buy_xp: default_four(),
            level_thresholds: default_level_thresholds(),
            season_encounters: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DynamicRosterTraitRule {
    pub random_units_per_game: usize,
    #[serde(default)]
    pub fixed_members: Vec<String>,
    #[serde(default)]
    pub breakpoints: Vec<u8>,
    #[serde(default)]
    pub stack_mechanic: String,
    #[serde(default)]
    pub hits_per_proc: u32,
    #[serde(default)]
    pub procs_per_copy_drop: u32,
    #[serde(default)]
    pub unlocks_champion: String,
    #[serde(default)]
    pub unlock_proc_target: u32,
    #[serde(default)]
    pub unlock_min_level: u8,
    #[serde(default)]
    pub item_synergy_hint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BenchXpConstraint {
    #[default]
    None,
    EmptyBench,   // 回合结束备战席不能有任何弈子（如《清晰头脑》）
    FullBench,    // 回合结束备战席必须已满（如《纷乱头脑》）
    NoLooseItems, // 回合结束备战席不能有未穿戴散装（如《物尽其用》）
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct XpModifier {
    pub augment_name: String,
    pub extra_buy_xp: i32,
    pub buy_gold_discount: i32,
    pub passive_xp_win: i32,
    pub passive_xp_loss: i32,
    pub stage_start_bonus_xp: i32,
    pub bench_constraint: BenchXpConstraint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicRosterPlan {
    pub trait_name: String,
    pub roster_units: Vec<String>,
    pub best_core_units: Vec<String>,
    pub bridge_units: Vec<(String, Vec<String>)>,
    pub activated_synergies: Vec<String>,
    pub best_backline_driver: Option<String>,
    pub best_frontline_driver: Option<String>,
}

/// 多羁绊精确组合拼图求解报告（服务《羁绊天梯》逐阶兑奖 & 7 费【史密奇】Lv.9 九非单人羁绊解锁）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TraitPuzzlePlan {
    pub team_slots: usize,
    pub current_active_non_unique: Vec<String>,
    pub solved_roster: Vec<(String, u8)>,
    /// 需在 Lv.6~Lv.8 升级途中提前从商店顺手留下的低费拼图工具卡 `(卡名, 费级, 贡献的非单人羁绊)`
    pub missing_low_cost_fillers: Vec<(String, u8, Vec<String>)>,
    pub solved_active_traits: Vec<String>,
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
    pub econ_rules: SeasonEconRules,
    #[serde(default)]
    pub player_damage_rules: SeasonPlayerDamageRules,
    #[serde(default)]
    pub xp_rules: SeasonXpRules,
    #[serde(default)]
    pub shop_odds: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(default)]
    pub dynamic_roster_traits: BTreeMap<String, DynamicRosterTraitRule>,
    #[serde(default)]
    pub seven_cost_unlocks: BTreeMap<String, UnlockRule>,
    #[serde(default)]
    pub prismatic_quests: BTreeMap<String, PrismaticQuestRule>,
}

fn default_max_level() -> u8 {
    10
}
fn default_four() -> i32 {
    4
}
fn default_level_thresholds() -> BTreeMap<String, i32> {
    [
        ("3", 2),
        ("4", 6),
        ("5", 10),
        ("6", 20),
        ("7", 36),
        ("8", 48),
        ("9", 72),
        ("10", 84),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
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
    #[serde(default)]
    pub url_hero_task: String,
    #[serde(default)]
    pub url_prismatic_task: String,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SeasonAddonParams {
    #[serde(default)]
    pub default_level: usize,
    #[serde(default)]
    pub min_non_unique_traits: usize,
    #[serde(default)]
    pub show_lv8_stabilize_trio: bool,
    /// 动态随机名单羁绊名称（如 "合奏"），供 `dynamic_roster_unlock` 类 Addon 读取
    #[serde(default)]
    pub dynamic_trait_name: String,
    /// 目标触发次数（以 season_rules 与正式服实装为准，如娑娜 20 次【灵光一闪】）
    #[serde(default)]
    pub proc_target_count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SeasonAddonManifest {
    pub id: String,
    #[serde(default)]
    pub season_id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub target_champion: String,
    /// 通用内置求解器类型："multi_trait_puzzle" | "dynamic_roster_unlock"
    pub solver_kind: String,
    #[serde(default = "default_true")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub params: SeasonAddonParams,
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
    pub xp_modifiers: BTreeMap<String, XpModifier>,
    pub augment_econ_modifiers: BTreeMap<String, AugmentEconModifier>,
    pub item_econ_modifiers: BTreeMap<String, SourceEconModifier>,
    pub unit_econ_modifiers: BTreeMap<String, SourceEconModifier>,
    pub trait_econ_modifiers: BTreeMap<String, SourceEconModifier>,
    /// 双擎智能融合后的主阵容池（OP.GG+Blitz 双认证同核阵 + Blitz 独有细分/专属强化阵 + OP.GG 精选阵）
    pub opgg_decks: Vec<OpggMetaDeck>,
    /// 原始 OP.GG 独立阵容列表（供 Tab 3 单源筛选查看）
    pub opgg_raw_decks: Vec<OpggMetaDeck>,
    /// 原始 Blitz.gg 独立阵容列表（供 Tab 3 单源筛选查看）
    pub blitz_raw_decks: Vec<OpggMetaDeck>,
    pub icon_sigs: Vec<(IconSignature, u64)>,
    pub item_icon_sigs: Vec<ItemIconSignature>,
    pub sprite_templates: Vec<SpriteTemplate>,
    pub hero_tasks: Vec<OfficialHeroTask>,
    pub prismatic_tasks: Vec<OfficialPrismaticTask>,
    champ_by_name: BTreeMap<String, ChampionData>,
    trait_by_name: BTreeMap<String, TraitData>,
    item_by_name: BTreeMap<String, ItemData>,
    en_to_cn_champ: BTreeMap<String, String>,
    en_to_cn_item: BTreeMap<String, String>,
    pub season_addons: Vec<SeasonAddonManifest>,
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
                "blitz_meta.json",
                "icon_signatures.json",
            ] {
                let src = root_static.join(fname);
                if src.exists() {
                    let _ = fs::copy(src, s19_static.join(fname));
                }
            }
        } else if !s19_static.join("blitz_meta.json").exists()
            && root_static.join("blitz_meta.json").exists()
        {
            let _ = fs::copy(
                root_static.join("blitz_meta.json"),
                s19_static.join("blitz_meta.json"),
            );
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
                "xp_rules": {
                    "max_level": 10,
                    "base_passive_xp_per_round": 2,
                    "base_buy_gold": 4,
                    "base_buy_xp": 4,
                    "level_thresholds": {
                        "3": 2, "4": 6, "5": 10, "6": 20, "7": 36, "8": 56, "9": 80, "10": 84
                    },
                    "season_encounters": []
                },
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
                "dynamic_roster_traits": {},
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
                url_hero_task: "https://game.gtimg.cn/images/lol/act/img/tft/ChampionTask/ChampionTask_S19.js".into(),
                url_prismatic_task: "https://game.gtimg.cn/images/lol/act/img/tft/TraitTask/PrismaticTraitTask_S19.json".into(),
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
                url_hero_task: String::new(),
                url_prismatic_task: String::new(),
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
                url_hero_task: String::new(),
                url_prismatic_task: String::new(),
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
                url_hero_task: String::new(),
                url_prismatic_task: String::new(),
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
                url_hero_task: String::new(),
                url_prismatic_task: String::new(),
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
                url_hero_task: String::new(),
                url_prismatic_task: String::new(),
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
                url_hero_task: item
                    .get("urlHeroTaskData")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                url_prismatic_task: item
                    .get("urlPrismaticTraitTaskData")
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

    pub fn default_season_id(base_dir: &Path) -> String {
        Self::load_official_catalog(base_dir)
            .into_iter()
            .next()
            .map(|e| e.season_id)
            .unwrap_or_else(|| "2026.S19".to_string())
    }

    #[cfg(test)]
    pub fn load(base_dir: &Path) -> Self {
        let sid = Self::default_season_id(base_dir);
        Self::load_season(base_dir, &sid)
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
                Self::default_season_id(base_dir),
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

        let mut xp_modifiers = BTreeMap::new();
        let mut augment_econ_modifiers = BTreeMap::new();
        for aug in &augments {
            if let Some(m) = parse_augment_xp_modifier(&aug.name, &aug.desc) {
                xp_modifiers.insert(aug.name.clone(), m);
            }
            if let Some(em) = parse_augment_econ_modifier(&aug.name, &aug.desc) {
                augment_econ_modifiers.insert(aug.name.clone(), em);
            }
        }

        let mut item_econ_modifiers = BTreeMap::new();
        for it in &items {
            if let Some(im) = parse_item_econ_modifier(&it.name, &it.effect) {
                item_econ_modifiers.insert(it.name.clone(), im);
            }
        }

        let mut unit_econ_modifiers = BTreeMap::new();
        for ch in &champions {
            if let Some(um) = parse_unit_econ_modifier(&ch.name, &ch.skill_desc) {
                unit_econ_modifiers.insert(ch.name.clone(), um);
            }
        }

        let mut trait_econ_modifiers = BTreeMap::new();
        for tr in &traits {
            if let Some(tm) = parse_trait_econ_modifier(&tr.name, &tr.desc) {
                trait_econ_modifiers.insert(tr.name.clone(), tm);
            }
        }

        let mut opgg_raw_decks: Vec<OpggMetaDeck> = fs::read_to_string(static_dir.join("opgg_meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for d in &mut opgg_raw_decks {
            if d.source.trim().is_empty() {
                d.source = "OP.GG".to_string();
            }
        }
        let mut blitz_raw_decks: Vec<OpggMetaDeck> = fs::read_to_string(static_dir.join("blitz_meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for d in &mut blitz_raw_decks {
            d.source = "Blitz".to_string();
        }
        let opgg_decks = Self::merge_opgg_and_blitz_decks(&opgg_raw_decks, &blitz_raw_decks);

        let mut en_to_cn_champ = BTreeMap::new();
        for c in &champions {
            if !c.en_name.is_empty() {
                let low = c.en_name.to_lowercase();
                let norm = normalize_en_champ_token(&low);
                en_to_cn_champ.insert(low, c.name.clone());
                if norm.len() >= 3 {
                    en_to_cn_champ.entry(norm).or_insert_with(|| c.name.clone());
                }
                if let Some(camel_stem) = extract_primary_camel_stem(&c.en_name) {
                    en_to_cn_champ.entry(camel_stem).or_insert_with(|| c.name.clone());
                }
            }
            if !c.icon_file.is_empty()
                && let Some(stem) = c.icon_file.split('.').next()
            {
                let low_stem = stem.to_lowercase();
                let norm_stem = normalize_en_champ_token(&low_stem);
                en_to_cn_champ.entry(low_stem).or_insert_with(|| c.name.clone());
                if norm_stem.len() >= 3 {
                    en_to_cn_champ.entry(norm_stem).or_insert_with(|| c.name.clone());
                }
            }
        }

        let mut en_to_cn_item = BTreeMap::new();
        for it in &items {
            if let Some(fname) = it.image_url.rsplit('/').next()
                && let Some(stem) = fname.split('.').next()
                && !stem.is_empty()
            {
                let low = stem.to_lowercase();
                let alnum: String = low.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                en_to_cn_item.insert(low, it.name.clone());
                if !alnum.is_empty() {
                    en_to_cn_item.entry(alnum).or_insert_with(|| it.name.clone());
                }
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

        let item_icon_sigs = build_item_icon_signatures(base_dir, &items);

        let hero_tasks: Vec<OfficialHeroTask> = fs::read_to_string(static_dir.join("hero_tasks.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let prismatic_tasks: Vec<OfficialPrismaticTask> =
            fs::read_to_string(static_dir.join("prismatic_tasks.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();

        let champ_by_name: BTreeMap<String, ChampionData> =
            champions.iter().map(|c| (c.name.clone(), c.clone())).collect();
        let sprite_templates = load_season_sprite_templates(base_dir, &resolved_id, &champ_by_name);
        let season_addons = load_season_addons(base_dir, &resolved_id);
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
            xp_modifiers,
            augment_econ_modifiers,
            item_econ_modifiers,
            unit_econ_modifiers,
            trait_econ_modifiers,
            opgg_decks,
            opgg_raw_decks,
            blitz_raw_decks,
            icon_sigs,
            item_icon_sigs,
            sprite_templates,
            hero_tasks,
            prismatic_tasks,
            champ_by_name,
            trait_by_name,
            item_by_name,
            en_to_cn_champ,
            en_to_cn_item,
            season_addons,
        }
    }

    /// 过滤非英雄类的羁绊召唤物或场景道具（如海之歌沙锤 DA_OceanSong19_Maracas / 训练假人 / 炮台等）
    pub fn is_summon_or_prop_unit_key(en_key: &str) -> bool {
        let low = en_key.to_lowercase();
        [
            "_maracas",
            "dummy",
            "targetdummy",
            "golem",
            "turret",
            "tentacle",
            "voidspawn",
            "tibbers",
            "daisy",
            "hextechforge",
        ]
        .iter()
        .any(|kw| low.contains(kw))
    }

    pub fn translate_en_champion(&self, en_key: &str) -> String {
        if Self::is_summon_or_prop_unit_key(en_key) {
            return String::new();
        }
        let low = en_key.to_lowercase();
        if let Some(cn) = self.en_to_cn_champ.get(&low) {
            return cn.clone();
        }
        let norm = normalize_en_champ_token(&low);
        if let Some(cn) = self.en_to_cn_champ.get(&norm) {
            return cn.clone();
        }
        if let Some(camel_stem) = extract_primary_camel_stem(en_key)
            && let Some(cn) = self.en_to_cn_champ.get(&camel_stem)
        {
            return cn.clone();
        }
        // 通用皮肤后缀/赛季号剥离匹配（如 da_akali_truedamage19 -> 命中词干 akali，无需硬编码赛季皮肤名）
        let mut best: Option<(usize, &String)> = None;
        for (k, cn) in &self.en_to_cn_champ {
            if k.len() >= 4 && norm.contains(k.as_str()) && best.is_none_or(|(len, _)| k.len() > len) {
                best = Some((k.len(), cn));
            }
        }
        best.map(|(_, cn)| cn.clone()).unwrap_or_else(|| en_key.to_string())
    }

    pub fn translate_en_item(&self, en_key: &str) -> String {
        let low = en_key.trim().to_lowercase();
        if let Some(cn) = self.en_to_cn_item.get(&low) {
            return cn.clone();
        }
        let alnum: String = low.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        self.en_to_cn_item
            .get(&alnum)
            .cloned()
            .unwrap_or_else(|| en_key.to_string())
    }

    /// OP.GG + Blitz 双擎智能同核融合器：
    /// 1) 当两套阵容核心带装 C 位重合 >= 2（或主 C 相同且全队 Jaccard 重合度 >= 0.55）时，交叉认证合并为 `OP.GG+Blitz` 并补齐 Blitz 散件序/专属强化/慢D节奏；
    /// 2) Blitz 独有的 35~40 套细分赌狗阵、英雄专属强化阵与冷门转职阵作为 `Blitz` 完整并入候选池！
    pub fn merge_opgg_and_blitz_decks(
        opgg_list: &[OpggMetaDeck],
        blitz_list: &[OpggMetaDeck],
    ) -> Vec<OpggMetaDeck> {
        if blitz_list.is_empty() {
            let mut only_opgg = opgg_list.to_vec();
            for d in &mut only_opgg {
                if d.source.trim().is_empty() {
                    d.source = "OP.GG".to_string();
                }
            }
            return only_opgg;
        }
        if opgg_list.is_empty() {
            let mut only_blitz = blitz_list.to_vec();
            for d in &mut only_blitz {
                d.source = "Blitz".to_string();
            }
            return only_blitz;
        }

        let extract_sets = |dk: &OpggMetaDeck| -> (BTreeSet<String>, BTreeSet<String>) {
            let all: BTreeSet<String> = dk.final_units.iter().map(|u| u.name.clone()).collect();
            let cores: BTreeSet<String> = dk
                .final_units
                .iter()
                .filter(|u| u.is_core || !u.items.is_empty())
                .map(|u| u.name.clone())
                .collect();
            (all, cores)
        };

        let mut consumed_blitz: BTreeSet<usize> = BTreeSet::new();
        let mut merged: Vec<OpggMetaDeck> = Vec::with_capacity(opgg_list.len() + blitz_list.len());

        for odk in opgg_list {
            let (o_all, o_cores) = extract_sets(odk);
            let mut best_match: Option<(f32, usize)> = None;

            for (b_idx, bdk) in blitz_list.iter().enumerate() {
                if consumed_blitz.contains(&b_idx) {
                    continue;
                }
                // 若 Blitz 阵容带有明确的英雄专属强化锚点而 OP.GG 常规阵未标专属强化，且慢D星级不同，避免把英雄专属赌狗阵误吞进常规速8阵
                let blitz_is_hero_aug = bdk
                    .anchor_augments
                    .iter()
                    .any(|a| !a.is_empty())
                    && bdk.playstyle_tags.iter().any(|t| t.contains("慢D"));
                let opgg_has_3star_low = odk.final_units.iter().any(|u| u.tier >= 3);
                if blitz_is_hero_aug && !opgg_has_3star_low {
                    continue;
                }

                let (b_all, b_cores) = extract_sets(bdk);
                let union_cnt = o_all.union(&b_all).count().max(1);
                let inter_cnt = o_all.intersection(&b_all).count();
                let jaccard = inter_cnt as f32 / union_cnt as f32;
                let core_inter = o_cores.intersection(&b_cores).count();

                if (core_inter >= 2 && jaccard >= 0.45) || (core_inter >= 1 && jaccard >= 0.56) {
                    let sim = jaccard + (core_inter as f32) * 0.18;
                    if best_match.as_ref().is_none_or(|(bs, _)| sim > *bs) {
                        best_match = Some((sim, b_idx));
                    }
                }
            }

            let mut item = odk.clone();
            if let Some((_, b_idx)) = best_match {
                consumed_blitz.insert(b_idx);
                let bdk = &blitz_list[b_idx];
                item.source = "OP.GG+Blitz".to_string();
                let w_o = (item.total_matches.max(1000)) as f64;
                let w_b = (bdk.total_matches.max(1000)) as f64;
                let tot_w = w_o + w_b;
                item.avg_placement = (((item.avg_placement as f64 * w_o + bdk.avg_placement as f64 * w_b) / tot_w) * 100.0).round() as f32 / 100.0;
                item.win_rate_pct = (((item.win_rate_pct as f64 * w_o + bdk.win_rate_pct as f64 * w_b) / tot_w) * 10.0).round() as f32 / 10.0;
                item.top4_rate_pct = (((item.top4_rate_pct as f64 * w_o + bdk.top4_rate_pct as f64 * w_b) / tot_w) * 10.0).round() as f32 / 10.0;
                item.total_matches = item.total_matches.saturating_add(bdk.total_matches);
                if item.early_units.is_empty() && !bdk.early_units.is_empty() {
                    item.early_units = bdk.early_units.clone();
                }
                if !bdk.carousel_priority.is_empty() {
                    item.carousel_priority = bdk.carousel_priority.clone();
                }
                if !bdk.anchor_augments.is_empty() {
                    item.anchor_augments = bdk.anchor_augments.clone();
                }
                if !bdk.playstyle_tags.is_empty() {
                    item.playstyle_tags = bdk.playstyle_tags.clone();
                }
                if !bdk.key_level_stages.is_empty() {
                    item.key_level_stages = bdk.key_level_stages.clone();
                }
                if !bdk.play_condition_hint.is_empty() {
                    item.play_condition_hint = bdk.play_condition_hint.clone();
                }
                if bdk.op_tier == "OP" {
                    item.op_tier = "OP".to_string();
                }
            } else {
                item.source = "OP.GG".to_string();
            }
            merged.push(item);
        }

        for (b_idx, bdk) in blitz_list.iter().enumerate() {
            if !consumed_blitz.contains(&b_idx) {
                let mut item = bdk.clone();
                item.source = "Blitz".to_string();
                merged.push(item);
            }
        }

        let tier_rank = |t: &str| -> u8 {
            match t.to_uppercase().as_str() {
                "OP" | "S" => 0,
                "T1" | "A" => 1,
                "T2" | "B" => 2,
                _ => 3,
            }
        };
        merged.sort_by(|a, b| {
            tier_rank(&a.op_tier)
                .cmp(&tier_rank(&b.op_tier))
                .then_with(|| {
                    let a_dual = u8::from(a.source != "OP.GG+Blitz");
                    let b_dual = u8::from(b.source != "OP.GG+Blitz");
                    a_dual.cmp(&b_dual)
                })
                .then_with(|| a.avg_placement.total_cmp(&b.avg_placement))
        });
        merged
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

    pub fn max_level(&self) -> u8 {
        let odds_max = self
            .season_rules
            .shop_odds
            .keys()
            .filter_map(|k| k.parse::<u8>().ok())
            .max()
            .unwrap_or(10);
        self.season_rules.xp_rules.max_level.max(odds_max).max(9)
    }

    pub fn level_xp_threshold(&self, target_level: u8) -> i32 {
        self.season_rules
            .xp_rules
            .level_thresholds
            .get(&target_level.to_string())
            .copied()
            .unwrap_or(match target_level {
                3 => 2,
                4 => 6,
                5 => 10,
                6 => 20,
                7 => 36,
                8 => 48,
                9 => 72,
                _ => 84,
            })
    }

    pub fn match_augment_xp_modifiers(&self, active_augments: &[String]) -> Vec<XpModifier> {
        let mut matched = Vec::new();
        let mut seen = BTreeSet::new();
        for raw in active_augments {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(m) = self.xp_modifiers.get(trimmed) {
                if seen.insert(m.augment_name.clone()) {
                    matched.push(m.clone());
                }
                continue;
            }
            // 容忍末尾感叹号或罗马数字/加号省略的模糊匹配（如输入 "升级咯" 命中 "升级咯！"）
            let clean_q: String = trimmed.chars().filter(|c| !c.is_ascii_punctuation() && *c != '！').collect();
            if clean_q.chars().count() >= 2
                && let Some((_, m)) = self.xp_modifiers.iter().find(|(k, _)| {
                    let clean_k: String = k.chars().filter(|c| !c.is_ascii_punctuation() && *c != '！').collect();
                    clean_k == clean_q
                })
                && seen.insert(m.augment_name.clone())
            {
                matched.push(m.clone());
            }
        }
        matched
    }

    pub fn match_augment_econ_modifiers(&self, active_augments: &[String]) -> Vec<AugmentEconModifier> {
        let mut matched = Vec::new();
        let mut seen = BTreeSet::new();
        for raw in active_augments {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(m) = self.augment_econ_modifiers.get(trimmed) {
                if seen.insert(m.augment_name.clone()) {
                    matched.push(m.clone());
                }
                continue;
            }
            let clean_q: String = trimmed
                .chars()
                .filter(|c| !c.is_ascii_punctuation() && *c != '！')
                .collect();
            if clean_q.chars().count() >= 2
                && let Some((_, m)) = self.augment_econ_modifiers.iter().find(|(k, _)| {
                    let clean_k: String = k
                        .chars()
                        .filter(|c| !c.is_ascii_punctuation() && *c != '！')
                        .collect();
                    clean_k == clean_q
                })
                && seen.insert(m.augment_name.clone())
            {
                matched.push(m.clone());
            }
        }
        matched
    }

    /// 从 OCR 原始文本中鲁棒提取海克斯强化名称（按名称长度降序匹配防短名吞长名，并支持去标点模糊容错）
    pub fn match_augments_from_ocr_text(&self, raw_text: &str) -> Vec<String> {
        let trimmed = raw_text.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let compact_raw: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '·' && *c != '•')
            .collect();
        if compact_raw.is_empty() {
            return Vec::new();
        }

        // 按名字字符数降序排序，确保 "高级贷款+" / "投资策略 II" 优先于 "高级贷款" / "投资" 被完整命中
        let mut sorted_augs: Vec<&AugmentData> = self.augments.iter().collect();
        sorted_augs.sort_by(|a, b| b.name.chars().count().cmp(&a.name.chars().count()));

        let mut matched: Vec<String> = Vec::new();
        let mut masked = compact_raw.clone();
        for aug in &sorted_augs {
            let clean_name: String = aug.name.chars().filter(|c| !c.is_whitespace()).collect();
            if clean_name.chars().count() < 2 {
                continue;
            }
            if masked.contains(&clean_name) && !matched.contains(&aug.name) {
                matched.push(aug.name.clone());
                masked = masked.replacen(&clean_name, " ", 1);
                if matched.len() >= 3 {
                    return matched;
                }
            }
        }

        // 二次容错：忽略感叹号/罗马数字/加号或单字 OCR 漏识（针对单张卡片切片）
        let strip_punct = |s: &str| -> String {
            s.chars()
                .filter(|c| {
                    !c.is_whitespace()
                        && !c.is_ascii_punctuation()
                        && !matches!(*c, '！' | '：' | '，' | '。' | '【' | '】' | '（' | '）')
                })
                .collect()
        };
        let norm_raw = strip_punct(trimmed);
        if norm_raw.chars().count() >= 2 && matched.is_empty() {
            for aug in &sorted_augs {
                let norm_aug = strip_punct(&aug.name);
                let n_len = norm_aug.chars().count();
                if n_len >= 3 && norm_raw.contains(&norm_aug) && !matched.contains(&aug.name) {
                    matched.push(aug.name.clone());
                    break;
                }
            }
        }

        matched
    }

    /// 从屏幕奇遇公告文本中自动匹配当前版本配置的经验/特殊奇遇
    pub fn match_encounter_from_ocr_text(&self, raw_text: &str) -> Option<(String, String)> {
        let clean: String = raw_text.chars().filter(|c| !c.is_whitespace()).collect();
        if clean.chars().count() < 3 {
            return None;
        }
        for enc in &self.season_rules.xp_rules.season_encounters {
            let clean_name: String = enc.name.chars().filter(|c| !c.is_whitespace()).collect();
            if (!clean_name.is_empty() && clean.contains(&clean_name))
                || ((clean.contains("迦娜") || clean.contains("风女"))
                    && (clean.contains("经验") || clean.contains("顺风") || clean.contains("奇遇")))
            {
                return Some((enc.id.clone(), enc.name.clone()));
            }
        }
        None
    }

    /// 零硬编码解析任意海克斯强化的战术分类及物/法属性倾向：`返回 (分类, 原始数据, 偏法系, 偏物理)`
    pub fn classify_augment_semantics(
        &self,
        aug_name: &str,
    ) -> (AugmentTacticalCategory, Option<&AugmentData>, bool, bool) {
        let trimmed = aug_name.trim();
        let strip = |s: &str| -> String {
            s.chars()
                .filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation() && *c != '！')
                .collect()
        };
        let norm_q = strip(trimmed);
        let aug_opt = self
            .augments
            .iter()
            .find(|a| a.name == trimmed)
            .or_else(|| {
                self.augments
                    .iter()
                    .find(|a| !norm_q.is_empty() && strip(&a.name) == norm_q)
            });

        let desc = aug_opt.map(|a| a.desc.as_str()).unwrap_or("");
        let full_txt = format!("{trimmed} {desc}");

        let mentions_ap = full_txt.contains("法术强度") || full_txt.contains("法力值");
        let mentions_ad = full_txt.contains("攻击力") || full_txt.contains("护甲穿透");
        let is_magic_only = mentions_ap && !mentions_ad && !full_txt.contains("攻击速度");
        let is_phys_only = mentions_ad && !mentions_ap;

        // 1. 识别羁绊纹章 / 之徽 / 之冕 / 羁绊天梯
        if trimmed.contains("羁绊天梯") || trimmed.contains("羁绊追踪") || trimmed.contains("灵活摇摆") {
            return (
                AugmentTacticalCategory::TraitEmblem("多羁绊纹章".into()),
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }
        for tr in &self.traits {
            if !tr.name.is_empty()
                && (trimmed.contains(&format!("{}之徽", tr.name))
                    || trimmed.contains(&format!("{}之冕", tr.name))
                    || trimmed.contains(&format!("{}之魂", tr.name))
                    || desc.contains(&format!("【{}纹章】", tr.name)))
            {
                return (
                    AugmentTacticalCategory::TraitEmblem(tr.name.clone()),
                    aug_opt,
                    is_magic_only,
                    is_phys_only,
                );
            }
        }

        // 2. 识别英雄专属强化（描述中点名强化某个特定低/中费英雄，如 "你最强大的那个【贾克斯】" 或名称为 "<英雄>专属强化"）
        if let Some(hero_stem) = trimmed.strip_suffix("专属强化")
            && self.get_champion(hero_stem).is_some()
        {
            return (
                AugmentTacticalCategory::HeroSpecific(hero_stem.to_string()),
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }
        for ch in &self.champions {
            let bracketed = format!("【{}】", ch.name);
            if desc.contains(&bracketed)
                && (desc.contains("你最强大的")
                    || desc.contains("强化你的")
                    || (desc.contains("获得1个") && desc.contains("技能")))
            {
                return (
                    AugmentTacticalCategory::HeroSpecific(ch.name.clone()),
                    aug_opt,
                    is_magic_only,
                    is_phys_only,
                );
            }
        }

        // 3. 识别经验加速类
        if !self
            .match_augment_xp_modifiers(&[trimmed.to_string()])
            .is_empty()
            || desc.contains("经验值")
        {
            return (
                AugmentTacticalCategory::FastLevelXp,
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }

        // 4. 识别免费刷新 / 低费赌狗类
        let econ_mods = self.match_augment_econ_modifiers(&[trimmed.to_string()]);
        if econ_mods.iter().any(|m| m.free_rerolls_per_round > 0)
            || desc.contains("免费刷新")
            || desc.contains("商店刷新")
            || ((desc.contains("1费") || desc.contains("2费")) && !desc.contains("5费"))
        {
            return (
                AugmentTacticalCategory::RerollTempo,
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }

        // 5. 识别纯经济复利 / 爆金币类
        if !econ_mods.is_empty()
            || ((desc.contains("利息") || desc.contains("金币"))
                && !desc.contains("伤害")
                && !desc.contains("生命值")
                && !desc.contains("护盾")
                && !desc.contains("神器"))
        {
            return (
                AugmentTacticalCategory::PureEconomy,
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }

        // 6. 识别装备 / 神器 / 光明装补强类
        if desc.contains("基础装备")
            || desc.contains("成装")
            || desc.contains("光明武器")
            || desc.contains("神器")
            || desc.contains("锻造器")
            || desc.contains("窃贼手套")
        {
            return (
                AugmentTacticalCategory::ItemArtifact,
                aug_opt,
                is_magic_only,
                is_phys_only,
            );
        }

        // 7. 默认归为即时战力类
        (
            AugmentTacticalCategory::CombatPower,
            aug_opt,
            is_magic_only,
            is_phys_only,
        )
    }

    /// 合并弈子原生羁绊与本局动态随机名单羁绊（如【合奏】每局随机赋予的 5~6 名成员）
    pub fn effective_traits_of(
        &self,
        champ_name: &str,
        dynamic_rosters: &BTreeMap<String, Vec<String>>,
    ) -> Vec<String> {
        let mut trs = self
            .get_champion(champ_name)
            .map(|c| c.traits.clone())
            .unwrap_or_default();
        for (dyn_trait, members) in dynamic_rosters {
            if members.iter().any(|m| m == champ_name) && !trs.contains(dyn_trait) {
                trs.push(dyn_trait.clone());
            }
        }
        trs
    }

    /// 无公式动态随机羁绊（如【合奏】）本局最大羁绊重叠构筑 + 高频交互叠层带装人求解器
    pub fn solve_dynamic_roster_plan(
        &self,
        trait_name: &str,
        roster_units: &[String],
    ) -> Option<DynamicRosterPlan> {
        let rule = self.season_rules.dynamic_roster_traits.get(trait_name)?;
        let mut valid_units = Vec::new();
        for u in roster_units {
            if self.get_champion(u).is_some() && !valid_units.contains(u) {
                valid_units.push(u.clone());
            }
        }
        if valid_units.is_empty() {
            return None;
        }

        // 1. 评选最佳高频交互带装人（服务每 N 次伤害交互触发的【灵光一闪】）
        let mut best_back: Option<(f32, String)> = None;
        let mut best_front: Option<(f32, String)> = None;
        for uname in &valid_units {
            if let Some(ch) = self.get_champion(uname) {
                if ch.range >= 2 {
                    let multi_bonus = if ["次", "弹射", "持续", "每秒", "波"]
                        .iter()
                        .any(|k| ch.skill_desc.contains(k))
                    {
                        20.0
                    } else {
                        0.0
                    };
                    let score = ch.attack_speed * 100.0 + (100.0 - ch.max_mana.clamp(30.0, 120.0)) * 0.35 + multi_bonus;
                    if best_back.as_ref().is_none_or(|(b, _)| score > *b) {
                        best_back = Some((score, ch.name.clone()));
                    }
                } else {
                    let ehp = ch.hp_by_star[1] * (1.0 + (ch.armor + ch.mr) / 200.0);
                    if best_front.as_ref().is_none_or(|(b, _)| ehp > *b) {
                        best_front = Some((ehp, ch.name.clone()));
                    }
                }
            }
        }
        if best_front.is_none() {
            best_front = valid_units
                .iter()
                .filter_map(|n| self.get_champion(n))
                .max_by(|a, b| a.hp_by_star[1].total_cmp(&b.hp_by_star[1]))
                .map(|c| (c.hp_by_star[1], c.name.clone()));
        }

        // 2. 枚举首个激活档位（如 3 合奏）的所有子集，搜索与全库 1~4 费桥梁卡闭合羁绊最多的无公式过渡阵
        let target_k = rule
            .breakpoints
            .first()
            .copied()
            .unwrap_or(3)
            .max(1) as usize;
        let k = target_k.min(valid_units.len());

        let mut trait_holders: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.champions {
            for t in &c.traits {
                *trait_holders.entry(t.as_str()).or_default() += 1;
            }
        }

        let combos = generate_k_combinations(&valid_units, k);
        let mut best_combo: Option<(i32, Vec<String>, Vec<(String, Vec<String>)>, Vec<String>)> = None;

        for sub in combos {
            let mut sub_traits: BTreeMap<String, usize> = BTreeMap::new();
            let mut has_front = false;
            let mut has_back = false;
            let mut cost_penalty = 0i32;

            for uname in &sub {
                if let Some(ch) = self.get_champion(uname) {
                    has_front |= ch.range <= 1;
                    has_back |= ch.range >= 2;
                    if ch.cost >= 4 {
                        cost_penalty += (ch.cost as i32 - 3) * 8;
                    }
                    for t in &ch.traits {
                        if t != trait_name && trait_holders.get(t.as_str()).copied().unwrap_or(0) > 1 {
                            *sub_traits.entry(t.clone()).or_default() += 1;
                        }
                    }
                }
            }

            // 贪心挑选 2 张最佳外部 1~4 费桥梁卡，闭合 sub_traits 中已有的单缺口羁绊并补齐前后排
            let mut bridges = Vec::new();
            let mut chosen_set: BTreeSet<String> = sub.iter().cloned().collect();
            for _ in 0..2 {
                let mut best_cand: Option<(i32, String, Vec<String>, bool, bool)> = None;
                for c in &self.champions {
                    if c.cost > 4 || chosen_set.contains(&c.name) {
                        continue;
                    }
                    let shared: Vec<String> = c
                        .traits
                        .iter()
                        .filter(|t| *t != trait_name && sub_traits.contains_key(*t))
                        .cloned()
                        .collect();
                    if shared.is_empty() {
                        continue;
                    }
                    let mut sc = (shared.len() as i32) * 25 - (c.cost as i32) * 2;
                    if !has_front && c.range <= 1 {
                        sc += 18;
                    }
                    if !has_back && c.range >= 2 {
                        sc += 18;
                    }
                    if best_cand.as_ref().is_none_or(|(bs, _, _, _, _)| sc > *bs) {
                        best_cand = Some((sc, c.name.clone(), shared, c.range <= 1, c.range >= 2));
                    }
                }
                if let Some((_, cname, shared, is_f, is_b)) = best_cand {
                    has_front |= is_f;
                    has_back |= is_b;
                    for t in &shared {
                        *sub_traits.entry(t.clone()).or_default() += 1;
                    }
                    chosen_set.insert(cname.clone());
                    bridges.push((cname, shared));
                }
            }

            let active_synergies: Vec<String> = sub_traits
                .into_iter()
                .filter(|(_, cnt)| *cnt >= 2)
                .map(|(t, cnt)| format!("{t}({cnt})"))
                .collect();
            let total_score = (active_synergies.len() as i32) * 30
                + if has_front && has_back { 22 } else { 0 }
                - cost_penalty;

            if best_combo.as_ref().is_none_or(|(bs, _, _, _)| total_score > *bs) {
                best_combo = Some((total_score, sub, bridges, active_synergies));
            }
        }

        let (_, best_core_units, bridge_units, activated_synergies) = best_combo?;
        Some(DynamicRosterPlan {
            trait_name: trait_name.to_string(),
            roster_units: valid_units,
            best_core_units,
            bridge_units,
            activated_synergies,
            best_backline_driver: best_back.map(|(_, n)| n),
            best_frontline_driver: best_front.map(|(_, n)| n),
        })
    }

    pub fn get_shop_odd(&self, level: u8, cost: u8) -> f64 {
        let lvl = level.clamp(2, self.max_level()).to_string();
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
            let score = hamming + rgb_dist * 0.10;
            // 严苛汉明距离门禁 (<=10 bits)，杜绝将右侧玩家小小英雄头像误判为随机棋子头像！
            if hamming <= 10.0 && rgb_dist <= 48.0 && best.as_ref().is_none_or(|(b, _)| score < *b) {
                best = Some((score, sig.name.clone()));
            }
        }
        best.map(|(s, n)| (n, (1.0 - s / 26.0).clamp(0.1, 1.0)))
    }

    /// 零硬编码：从当前赛季 traits.json 自动提取所有【非单人/非唯一羁绊】及其最低激活人数门槛
    /// （严格剔除最高档仅为 (1) 的单人专属羁绊如说唱女王/乐风仙子/EMO/一只怪乐团，同时精准保留如心之钢(1/3/5/7)、R&B(1/2) 等多档位羁绊）
    pub fn non_unique_trait_min_breakpoints(&self) -> BTreeMap<String, u8> {
        let mut holder_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.champions {
            for tr in &c.traits {
                *holder_counts.entry(tr.as_str()).or_default() += 1;
            }
        }
        let mut map = BTreeMap::new();
        for t in &self.traits {
            let mut tiers = Vec::new();
            let bytes = t.desc.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'(' {
                    let mut j = i + 1;
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > i + 1
                        && j < bytes.len()
                        && bytes[j] == b')'
                        && let Ok(num_s) = std::str::from_utf8(&bytes[i + 1..j])
                        && let Ok(v) = num_s.parse::<u8>()
                        && (1..=12).contains(&v)
                    {
                        tiers.push(v);
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
            tiers.sort_unstable();
            tiers.dedup();
            if let (Some(&min_t), Some(&max_t)) = (tiers.first(), tiers.last()) {
                if max_t >= 2 {
                    map.insert(t.name.clone(), min_t);
                }
            } else if holder_counts.get(t.name.as_str()).copied().unwrap_or(0) >= 2 {
                map.insert(t.name.clone(), 2);
            }
        }
        map
    }

    /// 统计当前盘面真实已激活的【非单人羁绊】列表（融合左侧羁绊栏 OCR 纹章计数与场上弈子）
    pub fn count_active_non_unique_traits(
        &self,
        active_traits_ocr: &BTreeMap<String, u8>,
        ally_names: &[String],
        dynamic_rosters: &BTreeMap<String, Vec<String>>,
    ) -> Vec<String> {
        let min_bps = self.non_unique_trait_min_breakpoints();
        let mut counts: BTreeMap<String, u8> = active_traits_ocr.clone();
        let mut unit_counts: BTreeMap<String, u8> = BTreeMap::new();
        let mut seen_u = BTreeSet::new();
        for u in ally_names {
            if seen_u.insert(u.as_str()) {
                for tr in self.effective_traits_of(u, dynamic_rosters) {
                    *unit_counts.entry(tr).or_default() += 1;
                }
            }
        }
        for (tr, c) in unit_counts {
            let e = counts.entry(tr).or_insert(0);
            *e = (*e).max(c);
        }
        let mut active = Vec::new();
        for (tr, &min_req) in &min_bps {
            if counts.get(tr).copied().unwrap_or(0) >= min_req {
                active.push(tr.clone());
            }
        }
        active
    }

    /// 精确多羁绊拼图求解器（默认入口：在保证目标羁绊门槛的同时自动提纯场面战力）
    pub fn solve_non_unique_trait_puzzle(
        &self,
        owned_or_ally_names: &[String],
        active_traits_ocr: &BTreeMap<String, u8>,
        dynamic_rosters: &BTreeMap<String, Vec<String>>,
        team_slots: usize,
    ) -> TraitPuzzlePlan {
        let default_target = if team_slots >= 9 {
            9
        } else {
            team_slots.saturating_add(1)
        };
        self.solve_combat_weighted_trait_puzzle(
            &[],
            owned_or_ally_names,
            active_traits_ocr,
            dynamic_rosters,
            team_slots,
            default_target,
        )
    }

    /// 战力加权多羁绊拼图求解器（防 8/9 人口空心脆皮阵暴毙）：
    /// 1) 强制硬锁玩家场上已成型的带装/二星核心支柱 `locked_pillars` 绝不下场；
    /// 2) 第一阶段凑满 `>= target_min_traits` 个真实非单人羁绊；
    /// 3) 第二阶段在不跌破 `target_min_traits` 的前提下执行【战力提纯替换】，优先采用玩家已有强卡、OP.GG 体系内 3~4 费主坦/副C 淘汰 1 费白板脆皮！
    pub fn solve_combat_weighted_trait_puzzle(
        &self,
        locked_pillars: &[String],
        owned_or_ally_names: &[String],
        active_traits_ocr: &BTreeMap<String, u8>,
        dynamic_rosters: &BTreeMap<String, Vec<String>>,
        team_slots: usize,
        target_min_traits: usize,
    ) -> TraitPuzzlePlan {
        let slots = team_slots.clamp(4, 10);
        let min_bps = self.non_unique_trait_min_breakpoints();
        let current_active_non_unique =
            self.count_active_non_unique_traits(active_traits_ocr, owned_or_ally_names, dynamic_rosters);

        // 收集包含 7 费多羁绊卡的 OP.GG 高胜率原装骨架成员（用于战力提纯时优先贴合真实强阵底盘）
        let mut meta_backbone_set: BTreeSet<&str> = BTreeSet::new();
        for dk in &self.opgg_decks {
            if dk.final_units.iter().any(|u| {
                self.season_rules
                    .seven_cost_unlocks
                    .get(&u.name)
                    .is_some_and(|r| r.non_unique_traits_required >= 7)
            }) {
                for fu in &dk.final_units {
                    meta_backbone_set.insert(fu.name.as_str());
                }
            }
        }

        // 计算玩家当前手头纹章带来的额外基底羁绊点数（OCR 羁绊数 > 场上弈子提供的羁绊数）
        let mut ally_tr_cnt: BTreeMap<String, u8> = BTreeMap::new();
        let mut unique_owned: Vec<String> = Vec::new();
        for u in locked_pillars.iter().chain(owned_or_ally_names.iter()) {
            if !unique_owned.contains(u) && self.get_champion(u).is_some() {
                unique_owned.push(u.clone());
                for tr in self.effective_traits_of(u, dynamic_rosters) {
                    *ally_tr_cnt.entry(tr).or_default() += 1;
                }
            }
        }
        let mut emblem_bonus: BTreeMap<String, u8> = BTreeMap::new();
        for (tr, &ocr_v) in active_traits_ocr {
            if min_bps.contains_key(tr) {
                let unit_v = ally_tr_cnt.get(tr).copied().unwrap_or(0);
                if ocr_v > unit_v {
                    emblem_bonus.insert(tr.clone(), (ocr_v - unit_v).min(2));
                }
            }
        }

        let owned_set: BTreeSet<&str> = unique_owned.iter().map(|s| s.as_str()).collect();
        let pool: Vec<&ChampionData> = self
            .champions
            .iter()
            .filter(|c| c.cost <= 4 || owned_set.contains(c.name.as_str()))
            .collect();
        if pool.is_empty() {
            return TraitPuzzlePlan {
                team_slots: slots,
                current_active_non_unique,
                ..Default::default()
            };
        }

        let eval_active = |team: &[&ChampionData]| -> Vec<String> {
            let mut cnt = emblem_bonus.clone();
            for c in team {
                for tr in self.effective_traits_of(&c.name, dynamic_rosters) {
                    if min_bps.contains_key(&tr) {
                        *cnt.entry(tr).or_default() += 1;
                    }
                }
            }
            min_bps
                .iter()
                .filter_map(|(tr, &req)| (cnt.get(tr).copied().unwrap_or(0) >= req).then(|| tr.clone()))
                .collect()
        };

        let combat_val = |c: &ChampionData| -> i32 {
            let owned_pts = if owned_set.contains(c.name.as_str()) { 30 } else { 0 };
            let meta_pts = if meta_backbone_set.contains(c.name.as_str()) {
                22
            } else {
                0
            };
            let tank_or_4cost_pts = (c.cost as i32) * 5 + if c.range <= 1 && c.cost >= 3 { 4 } else { 0 };
            owned_pts + meta_pts + tank_or_4cost_pts
        };

        // 1. 硬锁场上带装/二星核心支柱（最多锁 slots-4 张，Lv.9 最多锁 5 张主力绝不下场！）
        let max_hard_locks = slots.saturating_sub(4).max(1);
        let mut team: Vec<&ChampionData> = Vec::new();
        for p in locked_pillars {
            if team.len() >= max_hard_locks {
                break;
            }
            if let Some(ch) = self.get_champion(p)
                && (ch.cost <= 5 || owned_set.contains(ch.name.as_str()))
                && !team.iter().any(|x| x.name == ch.name)
            {
                team.push(ch);
            }
        }
        // 若未显式传入足够支柱，从玩家已有高费多羁绊主力中补足最多 3 张种子锚点
        if team.len() < 3.min(max_hard_locks) {
            let mut anchor_cands: Vec<&ChampionData> = unique_owned
                .iter()
                .filter_map(|n| self.get_champion(n))
                .filter(|c| !team.iter().any(|x| x.name == c.name))
                .collect();
            anchor_cands.sort_by_key(|c| {
                let nu = self
                    .effective_traits_of(&c.name, dynamic_rosters)
                    .into_iter()
                    .filter(|t| min_bps.contains_key(t))
                    .count();
                std::cmp::Reverse((c.cost >= 4, nu, c.cost))
            });
            for ac in anchor_cands {
                if team.len() >= 3.min(max_hard_locks) {
                    break;
                }
                team.push(ac);
            }
        }
        let anchor_count = team.len();

        // 2. 贪心填充至 slots 人口
        while team.len() < slots {
            let mut best_c: Option<&ChampionData> = None;
            let mut best_score = f32::MIN;
            for &c in &pool {
                if team.iter().any(|x| x.name == c.name) {
                    continue;
                }
                let mut cand = team.clone();
                cand.push(c);
                let act_cnt = eval_active(&cand).len() as f32;

                let mut cnt = emblem_bonus.clone();
                for x in &cand {
                    for tr in self.effective_traits_of(&x.name, dynamic_rosters) {
                        if min_bps.contains_key(&tr) {
                            *cnt.entry(tr).or_default() += 1;
                        }
                    }
                }
                let partial: f32 = cnt
                    .iter()
                    .map(|(tr, &v)| {
                        let req = min_bps.get(tr).copied().unwrap_or(2);
                        if v < req && req == 2 {
                            0.36
                        } else if v < req && req == 3 && v == 2 {
                            0.28
                        } else {
                            0.0
                        }
                    })
                    .sum();
                let c_bonus = (combat_val(c) as f32) * 0.004;
                let sc = act_cnt + partial + c_bonus;
                if sc > best_score {
                    best_score = sc;
                    best_c = Some(c);
                }
            }
            if let Some(chosen) = best_c {
                team.push(chosen);
            } else {
                break;
            }
        }

        // 3. 第一阶段局部 1-swap：先把非单人羁绊数推上 >= target_min_traits
        for _ in 0..4 {
            let mut improved = false;
            let cur_act = eval_active(&team).len();
            if cur_act >= target_min_traits + 1 {
                break;
            }
            for i in anchor_count..team.len() {
                for &c in &pool {
                    if team.iter().any(|x| x.name == c.name) {
                        continue;
                    }
                    let mut cand = team.clone();
                    cand[i] = c;
                    if eval_active(&cand).len() > cur_act {
                        team = cand;
                        improved = true;
                        break;
                    }
                }
                if improved {
                    break;
                }
            }
            if !improved {
                break;
            }
        }

        // 4. 第二阶段【战力提纯 1-swap】：在不跌破 target_min_traits 的硬前提下，将低费临时白板升级为已有强卡或高费体系主坦/副C！
        let safe_floor = eval_active(&team).len().min(target_min_traits);
        for _ in 0..5 {
            let mut upgraded = false;
            for i in anchor_count..team.len() {
                let cur_cv = combat_val(team[i]);
                let mut best_rep: Option<(&ChampionData, i32)> = None;
                for &c in &pool {
                    if team.iter().any(|x| x.name == c.name) {
                        continue;
                    }
                    let cv = combat_val(c);
                    if cv <= cur_cv {
                        continue;
                    }
                    let mut cand = team.clone();
                    cand[i] = c;
                    if eval_active(&cand).len() >= safe_floor
                        && best_rep.as_ref().is_none_or(|(_, b_cv)| cv > *b_cv)
                    {
                        best_rep = Some((c, cv));
                    }
                }
                if let Some((rep_c, _)) = best_rep {
                    team[i] = rep_c;
                    upgraded = true;
                }
            }
            if !upgraded {
                break;
            }
        }

        let solved_active_traits = eval_active(&team);
        let solved_set: BTreeSet<&str> = solved_active_traits.iter().map(|s| s.as_str()).collect();
        let solved_roster: Vec<(String, u8)> =
            team.iter().map(|c| (c.name.clone(), c.cost)).collect();

        let mut missing_low_cost_fillers: Vec<(String, u8, Vec<String>)> = team
            .iter()
            .filter(|c| !owned_set.contains(c.name.as_str()))
            .map(|c| {
                let contrib: Vec<String> = self
                    .effective_traits_of(&c.name, dynamic_rosters)
                    .into_iter()
                    .filter(|t| solved_set.contains(t.as_str()))
                    .collect();
                (c.name.clone(), c.cost, contrib)
            })
            .collect();
        // 把 Lv.9 最难刷到的 1~3 费体系桥梁卡排在最前，供 Lv.6~Lv.8 升级途中顺手预留
        missing_low_cost_fillers.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.len().cmp(&a.2.len())));

        TraitPuzzlePlan {
            team_slots: slots,
            current_active_non_unique,
            solved_roster,
            missing_low_cost_fillers,
            solved_active_traits,
        }
    }

    /// 零硬编码：为需要高人口解锁的 7 费大核（如【史密奇】）自动推导 8 人口锁血三支柱：
    /// 返回 `(4费装备打工皇名称, 7费神装三件套, 8人口托底4费远程主C, 8人口托底4费主坦)`
    pub fn recommend_lv8_stabilization_trio_for_7cost(
        &self,
        target_7cost: &str,
    ) -> Option<(String, Vec<String>, String, String)> {
        let ch7 = self.get_champion(target_7cost)?;
        let min_bps = self.non_unique_trait_min_breakpoints();

        // 1. 从本地 OP.GG 高胜率阵容库动态提取该 7 费卡的神装、最佳搭档 4 费远程主 C 与 4 费主坦
        let mut bis_items = Vec::new();
        let mut ranged_carry = String::new();
        let mut main_tank = String::new();

        for dk in &self.opgg_decks {
            if let Some(u7_build) = dk.final_units.iter().find(|u| u.name == target_7cost) {
                if bis_items.is_empty() && !u7_build.items.is_empty() {
                    bis_items = u7_build.items.clone();
                }
                for fu in &dk.final_units {
                    if let Some(fc) = self.get_champion(&fu.name)
                        && fc.cost == 4
                    {
                        if fc.range >= 3 && (fu.is_core || !fu.items.is_empty()) && ranged_carry.is_empty() {
                            ranged_carry = fc.name.clone();
                        } else if fc.range <= 1 && (fu.is_core || !fu.items.is_empty()) && main_tank.is_empty() {
                            main_tank = fc.name.clone();
                        }
                    }
                }
                if !ranged_carry.is_empty() && !main_tank.is_empty() {
                    break;
                }
            }
        }
        if bis_items.is_empty() {
            bis_items = if ch7.range <= 2 && ch7.damage_type == "physical" {
                vec![
                    "饮血剑".to_string(),
                    "斯特拉克的挑战护手".to_string(),
                    "泰坦的坚决".to_string(),
                ]
            } else {
                vec![
                    "朔极之矛".to_string(),
                    "珠光护手".to_string(),
                    "纳什之牙".to_string(),
                ]
            };
        }
        if ranged_carry.is_empty()
            && let Some(rc) = self
                .champions
                .iter()
                .find(|c| c.cost == 4 && c.range >= 4)
        {
            ranged_carry = rc.name.clone();
        }
        if main_tank.is_empty()
            && let Some(mt) = self
                .champions
                .iter()
                .find(|c| c.cost == 4 && c.range <= 1 && c.role.contains("坦克"))
        {
            main_tank = mt.name.clone();
        }

        // 2. 自动检索最契合在 Lv.8 提前穿戴该 7 费神装锁血打工的 4 费同定位弈子（如史密奇 -> 同为 range=1 物理战士且共享【舞者】+白嫖1【心之钢】的【永恩】！）
        let is_melee_7 = ch7.range <= 2;
        let holder = self
            .champions
            .iter()
            .filter(|c| {
                c.cost == 4
                    && c.name != ranged_carry
                    && c.name != main_tank
                    && (c.range <= 2) == is_melee_7
                    && c.damage_type == ch7.damage_type
            })
            .max_by_key(|c| {
                let shared_trait = c.traits.iter().filter(|t| ch7.traits.contains(t)).count() as i32;
                let one_unit_trait_bonus = c
                    .traits
                    .iter()
                    .filter(|t| min_bps.get(*t) == Some(&1))
                    .count() as i32;
                let fighter_bonus = i32::from(c.role.contains("战士") || c.role.contains("专家"));
                (shared_trait * 10 + one_unit_trait_bonus * 6 + fighter_bonus * 4, c.hp_by_star[1] as i32)
            })
            .map(|c| c.name.clone())
            .unwrap_or_else(|| ranged_carry.clone());

        Some((holder, bis_items, ranged_carry, main_tank))
    }

    #[allow(dead_code)]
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
                    t.desc.chars().take(130).collect::<String>()
                ));
            }
        }
        out
    }

    /// 从玩家的自然语言提问或指令中提取【基本策略基调】（如“我想玩真实伤害阵容”、“这把赌赛娜”、“换阵容不玩了”）
    /// 严格规避“对面玩XXX怎么防 / 卡死对手的XXX”等针对敌方的描述，绝不误锁！
    pub fn parse_user_strategy_intent(&self, raw_text: &str) -> IntentUpdateAction {
        let txt = raw_text.trim();
        if txt.is_empty() {
            return IntentUpdateAction::NoChange;
        }

        let has_self_play_verb = [
            "我想玩", "想玩", "我玩", "这把玩", "这局玩", "走", "赌", "主玩", "定阵", "冲", "转玩", "解锁", "追",
        ]
        .iter()
        .any(|kw| txt.contains(kw));
        let is_enemy_context = ["对面", "对手", "敌方", "别人", "克制", "怎么防", "防住", "卡死"]
            .iter()
            .any(|kw| txt.contains(kw));
        if is_enemy_context && !has_self_play_verb {
            return IntentUpdateAction::NoChange;
        }

        let wants_clear = ["不玩了", "放弃原阵容", "解锁路线", "取消锁定", "重新定阵", "随便玩"]
            .iter()
            .any(|kw| txt.contains(kw));

        let upper_txt = txt.to_uppercase();

        // 1. 按名称长度降序匹配当前激活赛季的羁绊（支持口语简称如 "真伤" -> "真实伤害", "KDA" -> "K/DA", "五杀" -> "五杀乐队"）
        let mut matched_trait: Option<String> = None;
        let mut sorted_traits: Vec<&TraitData> = self.traits.iter().collect();
        sorted_traits.sort_by_key(|t| std::cmp::Reverse(t.name.chars().count()));
        for tr in &sorted_traits {
            let t_up = tr.name.to_uppercase();
            let t_alnum: String = t_up.chars().filter(|c| c.is_alphanumeric()).collect();
            if txt.contains(&tr.name)
                || (!t_alnum.is_empty() && t_alnum.len() >= 3 && upper_txt.contains(&t_alnum))
            {
                matched_trait = Some(tr.name.clone());
                break;
            }
        }
        if matched_trait.is_none() {
            for (alias, canonical_prefix) in [
                ("真伤", "真实伤害"),
                ("五杀", "五杀乐队"),
                ("海歌", "海之歌"),
                ("打击乐", "大触打击乐"),
                ("高能", "高能流行"),
                ("电子", "电子舞曲"),
            ] {
                if txt.contains(alias)
                    && let Some(tr) = self.traits.iter().find(|t| t.name.contains(canonical_prefix))
                {
                    matched_trait = Some(tr.name.clone());
                    break;
                }
            }
        }

        // 2. 按名称长度降序匹配当前激活赛季的弈子（识别玩家指定的主 C，如“想玩真实伤害亚索”、“赌赛娜”）
        let mut matched_carry: Option<String> = None;
        let mut sorted_champs: Vec<&ChampionData> = self.champions.iter().collect();
        sorted_champs.sort_by_key(|c| std::cmp::Reverse(c.name.chars().count()));
        for ch in &sorted_champs {
            if ch.name.chars().count() >= 2 && txt.contains(&ch.name) {
                matched_carry = Some(ch.name.clone());
                break;
            }
        }

        // 仅当包含明确“我想玩/走/赌”意图词，或直接输入了羁绊名+阵容/路线/怎么玩时才更新锁定基调
        let mentions_comp_word = ["阵容", "体系", "路线", "羁绊", "流派", "过渡", "运营", "主C", "主c"]
            .iter()
            .any(|kw| txt.contains(kw));

        if (has_self_play_verb || mentions_comp_word) && (matched_trait.is_some() || matched_carry.is_some()) {
            // 若玩家只提了主 C（如“这把赌赛娜”），自动补全该主 C 所属的首个多人核心大羁绊作为主线辅助
            if matched_trait.is_none()
                && let Some(cname) = &matched_carry
                && let Some(ch) = self.get_champion(cname)
            {
                matched_trait = ch
                    .traits
                    .iter()
                    .find(|t| {
                        self.champions
                            .iter()
                            .filter(|other| other.traits.contains(t))
                            .count()
                            >= 3
                    })
                    .cloned();
            }
            return IntentUpdateAction::Set(BaseStrategyIntent {
                target_trait: matched_trait,
                target_carry: matched_carry,
                source_note: "玩家主动定调".to_string(),
                user_explicit: true,
                auto_committed_lock: true,
                committed_deck_id: None,
            });
        }

        if wants_clear {
            return IntentUpdateAction::Clear;
        }

        IntentUpdateAction::NoChange
    }

    /// 第一性原理动态羁绊构筑生成器：
    /// 彻底摆脱 `opgg_meta.json` 仅收录 10 套热门阵容的盲区！针对当前赛季任意羁绊（如【真实伤害】）或指定主 C，
    /// 自动归集本家全员、通过羁绊二分图求解最优副羁绊闭环拼图卡、并挂载第一性原理三神装与前中期过渡路线！
    pub fn build_dynamic_trait_deck(
        &self,
        target_trait: Option<&str>,
        target_carry: Option<&str>,
    ) -> Option<OpggMetaDeck> {
        let anchor_trait = target_trait
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| {
                let cname = target_carry?;
                let ch = self.get_champion(cname)?;
                ch.traits
                    .iter()
                    .max_by_key(|t| {
                        self.champions
                            .iter()
                            .filter(|o| o.traits.contains(t))
                            .count()
                    })
                    .cloned()
            })?;

        if !self.trait_by_name.contains_key(&anchor_trait) {
            return None;
        }

        // 1. 归集该羁绊全部常规本家弈子（排除需特殊任务解锁的 7 费卡，除非被显式指定为主 C）
        let mut core_members: Vec<&ChampionData> = self
            .champions
            .iter()
            .filter(|c| {
                c.traits.iter().any(|t| t == &anchor_trait)
                    && (c.cost <= 5 || target_carry.is_some_and(|tc| tc == c.name))
            })
            .collect();
        if core_members.is_empty() {
            return None;
        }
        core_members.sort_by_key(|c| (c.cost, c.name.clone()));
        // 若某大羁绊本家超过 7 人，保留包含 target_carry 及高低费梯度完整的最多 7 名核心本家
        if core_members.len() > 7 {
            core_members.truncate(7);
        }

        let mut roster: Vec<&ChampionData> = core_members.clone();
        let mut roster_names: BTreeSet<String> = roster.iter().map(|c| c.name.clone()).collect();

        // 2. 二分图副羁绊闭环求解：从全库挑选能同时闭合最多未激活副羁绊断点（如 2护卫 / 3K/DA / 2舞者 / 2主宰）的补强卡，补满 8 人口标准成型阵！
        while roster.len() < 8 {
            let mut trait_counts: BTreeMap<String, u8> = BTreeMap::new();
            for ch in &roster {
                for t in &ch.traits {
                    *trait_counts.entry(t.clone()).or_insert(0) += 1;
                }
            }
            let has_enough_frontline = roster.iter().filter(|c| c.range <= 2).count() >= 3;

            let mut best_filler: Option<(i32, &ChampionData)> = None;
            for cand in &self.champions {
                if cand.cost > 5 || roster_names.contains(&cand.name) {
                    continue;
                }
                let mut breakpoints_closed = 0i32;
                let mut shared_links = 0i32;
                for t in &cand.traits {
                    let cur = trait_counts.get(t).copied().unwrap_or(0);
                    if cur > 0 {
                        shared_links += 1;
                        let spec = UnitCompareEngine::parse_trait_spec(self, t);
                        if spec.tiers.contains(&(cur + 1)) {
                            breakpoints_closed += 1;
                        }
                    }
                }
                if breakpoints_closed == 0 && shared_links == 0 {
                    continue;
                }
                let role_bonus = if !has_enough_frontline && cand.range <= 2 {
                    14
                } else {
                    0
                };
                let score = breakpoints_closed * 35 + shared_links * 12 + role_bonus + (cand.cost as i32) * 3;
                if best_filler.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    best_filler = Some((score, cand));
                }
            }

            if let Some((_, chosen)) = best_filler {
                roster_names.insert(chosen.name.clone());
                roster.push(chosen);
            } else {
                break;
            }
        }

        // 3. 选定主 C、副 C 与主坦，并为他们装配本地第一性原理三神装
        let primary_carry_name = target_carry
            .filter(|tc| roster_names.contains(*tc))
            .map(|s| s.to_string())
            .or_else(|| {
                // 优先选本家 4费/3费输出核心（成型稳血锚点），其次 5费大核
                core_members
                    .iter()
                    .rev()
                    .find(|c| c.cost == 4 && (c.range >= 3 || c.damage_type != "tank"))
                    .or_else(|| core_members.iter().rev().find(|c| c.cost >= 3))
                    .or_else(|| core_members.last())
                    .map(|c| c.name.clone())
            })?;

        let primary_tank_name = roster
            .iter()
            .filter(|c| c.name != primary_carry_name && c.range <= 2)
            .max_by_key(|c| {
                let is_native = i32::from(c.traits.iter().any(|t| t == &anchor_trait));
                let tank_stat = (c.hp_by_star[1] + (c.armor + c.mr) * 12.0) as i32;
                is_native * 600 + (c.cost.min(4) as i32) * 220 + tank_stat
            })
            .map(|c| c.name.clone());

        let secondary_carry_name = core_members
            .iter()
            .rev()
            .find(|c| {
                c.name != primary_carry_name
                    && primary_tank_name.as_deref() != Some(c.name.as_str())
                    && c.cost >= 3
            })
            .map(|c| c.name.clone());

        let early_units: Vec<String> = roster
            .iter()
            .filter(|c| c.cost <= 2)
            .take(4)
            .map(|c| c.name.clone())
            .collect();
        let mut middle_units: Vec<String> = roster
            .iter()
            .filter(|c| c.cost <= 3)
            .take(6)
            .map(|c| c.name.clone())
            .collect();
        if !middle_units.contains(&primary_carry_name)
            && self.get_champion(&primary_carry_name).is_some_and(|c| c.cost <= 4)
        {
            middle_units.push(primary_carry_name.clone());
        }

        let is_low_cost_reroll = self
            .get_champion(&primary_carry_name)
            .is_some_and(|c| c.cost <= 3 && target_carry.is_some_and(|tc| tc == c.name));

        let mut front_col = 2u8;
        let mut back_col = 1u8;
        let mut final_units = Vec::with_capacity(roster.len());
        for ch in &roster {
            let is_p_carry = ch.name == primary_carry_name;
            let is_p_tank = primary_tank_name.as_deref() == Some(ch.name.as_str());
            let is_s_carry = secondary_carry_name.as_deref() == Some(ch.name.as_str());
            let is_core = is_p_carry || is_p_tank || is_s_carry;
            let tier = if is_p_carry && is_low_cost_reroll { 3 } else { 2 };
            let items = if is_core {
                UnitCompareEngine::recommend_items_local(self, &ch.name).core_items
            } else {
                Vec::new()
            };
            let (row, col) = if ch.range <= 2 {
                let c = front_col.min(7);
                front_col = (front_col + 1).min(7);
                (1, c)
            } else {
                let c = back_col.min(7);
                back_col = (back_col + 2).min(7);
                (4, c)
            };
            final_units.push(OpggUnitBuild {
                name: ch.name.clone(),
                en_key: ch.en_name.clone(),
                tier,
                is_core,
                items,
                row,
                col,
            });
        }

        let deck_title = if let Some(sc) = &secondary_carry_name {
            format!("{anchor_trait} {primary_carry_name}·{sc}")
        } else {
            format!("{anchor_trait} {primary_carry_name}")
        };

        Some(OpggMetaDeck {
            id: format!("dynamic_fp_{anchor_trait}_{primary_carry_name}"),
            name_cn: deck_title,
            op_tier: "定制主线".to_string(),
            avg_placement: 3.15,
            full_cap_avg_placement: 2.35,
            win_rate_pct: 24.5,
            top4_rate_pct: 68.0,
            pick_rate_pct: 4.0,
            total_matches: 0,
            team_code: String::new(),
            early_units,
            middle_units,
            final_units,
            source: "动态推演".to_string(),
            carousel_priority: Vec::new(),
            anchor_augments: Vec::new(),
            playstyle_tags: Vec::new(),
            key_level_stages: BTreeMap::new(),
            play_condition_hint: String::new(),
        })
    }

    /// 解析画面左侧羁绊栏全量观测到的羁绊及场上人数（同时保留已激活行与 `1/2`、`1/3` 等未激活单卡羁绊行）
    pub fn match_all_observed_traits_from_ocr(&self, raw_ocr: &str) -> BTreeMap<String, u8> {
        let mut found = BTreeMap::new();
        let mut sorted_traits: Vec<&TraitData> = self.traits.iter().collect();
        sorted_traits.sort_by_key(|t| std::cmp::Reverse(t.name.chars().count()));

        for line in raw_ocr.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let up_line = trimmed.to_uppercase();
            for tr in &sorted_traits {
                let hit = trimmed.contains(&tr.name)
                    || (tr.name.len() >= 3 && up_line.contains(&tr.name.to_uppercase()));
                if hit {
                    let mut parsed_cnt: Option<u8> = None;
                    let mut num_buf = String::new();
                    for ch in trimmed.chars() {
                        if ch.is_ascii_digit() {
                            num_buf.push(ch);
                        } else if !num_buf.is_empty() {
                            if let Ok(v) = num_buf.parse::<u8>()
                                && (1..=10).contains(&v)
                            {
                                parsed_cnt = Some(v);
                                break;
                            }
                            num_buf.clear();
                        }
                    }
                    if parsed_cnt.is_none()
                        && let Ok(v) = num_buf.parse::<u8>()
                        && (1..=10).contains(&v)
                    {
                        parsed_cnt = Some(v);
                    }
                    let has_slash_unactivated = trimmed.contains("1/") || trimmed.contains("1 /");
                    let count = if has_slash_unactivated {
                        1
                    } else {
                        parsed_cnt.unwrap_or_else(|| {
                            let spec = UnitCompareEngine::parse_trait_spec(self, &tr.name);
                            spec.tiers.first().copied().unwrap_or(2).max(1)
                        })
                    };
                    let entry = found.entry(tr.name.clone()).or_insert(0);
                    *entry = (*entry).max(count);
                    break;
                }
            }
        }
        found
    }

    /// 解析画面左侧【真实激活羁绊栏】OCR 文本（如 "3 真实伤害\n2 护卫" 或 "真实伤害 3/5"），自动剔除 `1/3` 等未激活置灰行
    pub fn match_active_traits_from_ocr(&self, raw_ocr: &str) -> BTreeMap<String, u8> {
        let all = self.match_all_observed_traits_from_ocr(raw_ocr);
        let min_bps = self.non_unique_trait_min_breakpoints();
        all.into_iter()
            .filter(|(tr, cnt)| {
                if let Some(&min_req) = min_bps.get(tr) {
                    *cnt >= min_req
                } else {
                    *cnt >= 1
                }
            })
            .collect()
    }

    /// 多羁绊集合唯一交集反推算法：
    /// 当打野怪法球爆出的 2/3/4 费奖励棋子（或开局 1-1 免费初始棋子）未经商店购买直接摆上棋盘时，
    /// 结合左侧羁绊栏全量羁绊计数（含 `1/2`、`1/3` 未激活行）扣除已知持牌贡献，零硬编码反推出场上缺失的那张奖励棋子！
    pub fn infer_unpurchased_reward_units_from_traits(
        &self,
        all_observed_traits: &BTreeMap<String, u8>,
        known_unit_counts: &BTreeMap<String, i32>,
    ) -> Vec<String> {
        if all_observed_traits.is_empty() {
            return Vec::new();
        }
        let mut explained_traits: BTreeMap<String, u8> = BTreeMap::new();
        let mut known_distinct: BTreeSet<String> = BTreeSet::new();
        for (uname, &cnt) in known_unit_counts {
            if cnt > 0 && known_distinct.insert(uname.clone()) {
                if let Some(ch) = self.get_champion(uname) {
                    for t in &ch.traits {
                        *explained_traits.entry(t.clone()).or_insert(0) += 1;
                    }
                }
            }
        }

        let mut inferred = Vec::new();
        // 最多迭代消解 4 张未登记在场棋子，每轮仅接受多羁绊严格唯一最高命中解，彻底杜绝假阳性
        for _ in 0..4 {
            let deficit_traits: BTreeSet<String> = all_observed_traits
                .iter()
                .filter_map(|(tr, &obs)| {
                    let exp = explained_traits.get(tr).copied().unwrap_or(0);
                    if obs > exp { Some(tr.clone()) } else { None }
                })
                .collect();
            if deficit_traits.len() < 2 {
                break;
            }

            let mut candidates: Vec<(usize, usize, u8, &ChampionData)> = Vec::new();
            for ch in &self.champions {
                if ch.cost > 5 || known_distinct.contains(&ch.name) || ch.traits.len() < 2 {
                    continue;
                }
                let matched_cnt = ch.traits.iter().filter(|t| deficit_traits.contains(*t)).count();
                // 要求该弈子的全部自带羁绊均落在未解释缺口中（或至少命中 >= 3 个缺口羁绊）
                if matched_cnt == ch.traits.len() || matched_cnt >= 3 {
                    candidates.push((matched_cnt, ch.traits.len(), ch.cost, ch));
                }
            }
            if candidates.is_empty() {
                break;
            }
            // 优先选命中羁绊数最多（3羁绊优先于2羁绊）的候选
            candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(&a.2)));
            let top_hit = candidates[0].0;
            let tied_top_count = candidates.iter().filter(|c| c.0 == top_hit).count();
            // 仅当最高羁绊交集命中唯一无歧义时实锤采纳！
            if tied_top_count == 1 {
                let winner = candidates[0].3;
                known_distinct.insert(winner.name.clone());
                for t in &winner.traits {
                    *explained_traits.entry(t.clone()).or_insert(0) += 1;
                }
                inferred.push(winner.name.clone());
            } else {
                break;
            }
        }
        inferred
    }

    // ======================= 装备图标识别、散件合成矩阵与全赛季候选池 =======================

    pub fn is_base_component(name: &str) -> bool {
        BASE_ITEM_COMPONENTS.contains(&name.trim())
    }

    /// 将装备简称或跨赛季异名对齐到当前激活赛季 items.json 中的精确官方名称
    pub fn canonicalize_item_name(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if self.item_by_name.contains_key(trimmed) {
            return trimmed.to_string();
        }
        const ALIAS_GROUPS: &[(&[&str], &[&str])] = &[
            (&["羊刀", "狂暴之刃", "鬼索"], &["鬼索的狂暴之刃"]),
            (&["青龙刀", "朔极"], &["朔极之矛"]),
            (&["法爆", "珠光"], &["珠光护手"]),
            (&["无尽"], &["无尽之刃"]),
            (&["巨杀", "巨人捕手", "巨人杀手"], &["巨人杀手", "巨人捕手"]),
            (&["轻语"], &["最后的轻语"]),
            (&["饮血"], &["饮血剑"]),
            (&["泰坦"], &["泰坦的坚决"]),
            (&["血手", "挑战护手", "斯特拉克"], &["斯特拉克的挑战护手"]),
            (&["夜刃", "复活甲"], &["夜之锋刃"]),
            (&["杀人剑", "死剑", "死亡之刃"], &["死亡之刃"]),
            (&["飓风", "卢安娜的飓风", "海妖", "海妖之怒"], &["海妖之怒", "卢安娜的飓风"]),
            (&["红buff", "红霸符"], &["红霸符"]),
            (&["蓝buff", "蓝霸符"], &["蓝霸符"]),
            (&["大天使"], &["大天使之杖"]),
            (&["大帽", "帽子", "死亡之帽"], &["灭世者的死亡之帽"]),
            (&["科技枪", "枪刃"], &["海克斯科技枪刃"]),
            (&["鬼书", "莫雷洛"], &["莫雷洛秘典"]),
            (&["纳什"], &["纳什之牙"]),
            (&["电刀", "斯塔缇克电刀", "虚空杖", "虚空之杖"], &["虚空之杖", "斯塔缇克电刀"]),
            (&["头盔", "适应性头盔"], &["适应性头盔"]),
            (&["正义", "正义之手"], &["正义之手"]),
            (&["破防", "破防者", "链枷", "连枷", "强袭者的链枷"], &["强袭者的链枷", "破防者"]),
            (&["狂徒"], &["狂徒铠甲"]),
            (&["反甲", "棘刺"], &["棘刺背心"]),
            (&["龙牙", "龙爪"], &["巨龙之爪"]),
            (&["板甲", "石板甲"], &["石像鬼石板甲"]),
            (&["日炎"], &["日炎斗篷"]),
            (&["薄暮"], &["薄暮法袍"]),
            (&["离子"], &["离子火花"]),
            (&["救赎", "振奋", "振奋盔甲"], &["振奋盔甲", "救赎"]),
            (&["冰甲", "誓约", "圣盾使"], &["圣盾使的誓约"]),
            (&["坚定之心"], &["坚定之心"]),
            (&["冕卫"], &["冕卫"]),
            (&["水银"], &["水银"]),
            (&["偷偷", "窃贼", "拳套手套"], &["窃贼手套"]),
            (&["大剑"], &["暴风大剑"]),
            (&["反曲弓", "攻速弓"], &["反曲之弓"]),
            (&["大棒"], &["无用大棒"]),
            (&["眼泪", "水滴"], &["女神之泪"]),
            (&["护甲", "甲"], &["锁子甲"]),
            (&["魔抗", "斗篷"], &["负极斗篷"]),
            (&["腰带"], &["巨人腰带"]),
            (&["铲子"], &["金铲铲"]),
            (&["锅", "金锅"], &["金锅锅"]),
        ];
        for (aliases, targets) in ALIAS_GROUPS {
            if aliases.iter().any(|a| a.eq_ignore_ascii_case(trimmed)) {
                for &cand in *targets {
                    if self.item_by_name.contains_key(cand) {
                        return cand.to_string();
                    }
                }
                return targets[0].to_string();
            }
        }
        trimmed.to_string()
    }

    /// 跨赛季通用两两散件合成求解器（自动解析为当前激活赛季 items.json 中的精确装备名）
    pub fn craft_two_components(&self, comp_a: &str, comp_b: &str) -> Option<String> {
        let a = self.canonicalize_item_name(comp_a);
        let b = self.canonicalize_item_name(comp_b);
        let (x, y) = if a <= b { (a.as_str(), b.as_str()) } else { (b.as_str(), a.as_str()) };

        let candidates: &[&str] = match (x, y) {
            ("暴风大剑", "暴风大剑") => &["死亡之刃"],
            ("反曲之弓", "暴风大剑") => &["巨人杀手", "巨人捕手"],
            ("无用大棒", "暴风大剑") => &["海克斯科技枪刃"],
            ("女神之泪", "暴风大剑") => &["朔极之矛"],
            ("暴风大剑", "锁子甲") => &["夜之锋刃"],
            ("暴风大剑", "负极斗篷") => &["饮血剑"],
            ("巨人腰带", "暴风大剑") => &["斯特拉克的挑战护手"],
            ("拳套", "暴风大剑") => &["无尽之刃"],

            ("反曲之弓", "反曲之弓") => &["红霸符"],
            ("反曲之弓", "无用大棒") => &["鬼索的狂暴之刃"],
            ("反曲之弓", "女神之泪") => &["虚空之杖", "斯塔缇克电刀"],
            ("反曲之弓", "锁子甲") => &["泰坦的坚决"],
            ("反曲之弓", "负极斗篷") => &["海妖之怒", "卢安娜的飓风"],
            ("反曲之弓", "巨人腰带") => &["纳什之牙"],
            ("反曲之弓", "拳套") => &["最后的轻语"],

            ("无用大棒", "无用大棒") => &["灭世者的死亡之帽"],
            ("女神之泪", "无用大棒") => &["大天使之杖"],
            ("无用大棒", "锁子甲") => &["冕卫"],
            ("无用大棒", "负极斗篷") => &["离子火花"],
            ("巨人腰带", "无用大棒") => &["莫雷洛秘典"],
            ("拳套", "无用大棒") => &["珠光护手"],

            ("女神之泪", "女神之泪") => &["蓝霸符"],
            ("女神之泪", "锁子甲") => &["圣盾使的誓约"],
            ("女神之泪", "负极斗篷") => &["适应性头盔"],
            ("女神之泪", "巨人腰带") => &["振奋盔甲", "救赎"],
            ("女神之泪", "拳套") => &["正义之手"],

            ("锁子甲", "锁子甲") => &["棘刺背心"],
            ("负极斗篷", "锁子甲") => &["石像鬼石板甲"],
            ("巨人腰带", "锁子甲") => &["日炎斗篷"],
            ("拳套", "锁子甲") => &["坚定之心"],

            ("负极斗篷", "负极斗篷") => &["巨龙之爪"],
            ("巨人腰带", "负极斗篷") => &["薄暮法袍"],
            ("拳套", "负极斗篷") => &["水银"],

            ("巨人腰带", "巨人腰带") => &["狂徒铠甲"],
            ("巨人腰带", "拳套") => &["强袭者的链枷", "破防者"],

            ("拳套", "拳套") => &["窃贼手套"],

            ("金铲铲", "金铲铲") => &["金铲铲冠冕"],
            ("金锅锅", "金铲铲") => &["金锅铲冠冕"],
            ("金锅锅", "金锅锅") => &["金锅锅冠冕"],
            _ => return None,
        };

        for &cand in candidates {
            if self.item_by_name.contains_key(cand) {
                return Some(cand.to_string());
            }
        }
        Some(candidates[0].to_string())
    }

    /// 零硬编码：判断某件装备是否为当前激活赛季的转职纹章，并返回其对应的真实羁绊名
    pub fn emblem_trait_of_item(&self, item_name: &str) -> Option<String> {
        let trimmed = item_name.trim();
        if !trimmed.ends_with("纹章") && !trimmed.ends_with("转职") {
            return None;
        }
        let stem = trimmed
            .trim_end_matches("纹章")
            .trim_end_matches("转职")
            .trim();
        if stem.is_empty() {
            return None;
        }
        let norm_stem: String = stem.chars().filter(|c| *c != '/' && *c != ' ').collect();
        let mut sorted_traits: Vec<&TraitData> = self.traits.iter().collect();
        sorted_traits.sort_by_key(|t| std::cmp::Reverse(t.name.chars().count()));
        for tr in sorted_traits {
            let norm_tr: String = tr.name.chars().filter(|c| *c != '/' && *c != ' ').collect();
            if tr.name == stem || norm_tr.eq_ignore_ascii_case(&norm_stem) {
                return Some(tr.name.clone());
            }
        }
        None
    }

    /// 零硬编码：量化单件散件或成装对 `(物理AD核心, 法系AP核心, 前排坦克/战士)` 三类体系的消化亲和度 `(0.0 ~ 1.0)`
    pub fn item_archetype_affinity(&self, item_name: &str) -> (f32, f32, f32) {
        let canon = self.canonicalize_item_name(item_name);
        match canon.as_str() {
            "暴风大剑" => return (1.0, 0.30, 0.55),
            "反曲之弓" => return (1.0, 0.45, 0.45),
            "无用大棒" => return (0.35, 1.0, 0.35),
            "女神之泪" => return (0.40, 1.0, 0.40),
            "拳套" => return (0.90, 0.85, 0.45),
            "锁子甲" => return (0.35, 0.25, 1.0),
            "负极斗篷" => return (0.45, 0.30, 1.0),
            "巨人腰带" => return (0.35, 0.45, 1.0),
            "金铲铲" | "金锅锅" => return (0.85, 0.85, 0.85),
            _ => {}
        }
        if self.emblem_trait_of_item(&canon).is_some() {
            return (0.9, 0.9, 0.9);
        }
        let eff = self
            .item_by_name
            .get(&canon)
            .map(|it| it.effect.as_str())
            .unwrap_or("");
        let mut ad: f32 = 0.15;
        let mut ap: f32 = 0.15;
        let mut tank: f32 = 0.15;
        if eff.contains("物理加成") || eff.contains("攻击力") || canon.contains("无尽") || canon.contains("轻语") || canon.contains("死亡之刃") || canon.contains("海妖") {
            ad += 0.75;
        }
        if eff.contains("攻击速度") || canon.contains("狂暴之刃") || canon.contains("红霸符") || canon.contains("巨人杀手") {
            ad += 0.55;
            ap += 0.25;
        }
        if eff.contains("法术加成") || eff.contains("法强") || canon.contains("珠光") || canon.contains("大天使") || canon.contains("死亡之帽") || canon.contains("莫雷洛") || canon.contains("纳什") {
            ap += 0.75;
        }
        if eff.contains("法力") || canon.contains("蓝霸符") || canon.contains("朔极") || canon.contains("适应性头盔") {
            ap += 0.65;
            ad += 0.30;
        }
        if eff.contains("护甲") || eff.contains("魔抗") || eff.contains("魔法抗性") || eff.contains("最大生命值") || eff.contains("护盾值") || canon.contains("狂徒") || canon.contains("棘刺") || canon.contains("巨龙") || canon.contains("石板甲") || canon.contains("日炎") || canon.contains("薄暮") || canon.contains("振奋") {
            tank += 0.85;
        }
        if eff.contains("全能吸血") || canon.contains("饮血") || canon.contains("泰坦") || canon.contains("挑战护手") || canon.contains("夜之锋刃") || canon.contains("正义") {
            ad += 0.45;
            tank += 0.65;
        }
        (ad.min(1.2), ap.min(1.2), tank.min(1.2))
    }

    /// 针对左侧装备席单槽与棋子头顶 2D 装备框的 0-Token 离线图标匹配（融合 16x16 彩色 ZNCC + 64-bit dHash）
    pub fn match_item_icon_crop(&self, img: &image::DynamicImage) -> Option<(String, f32)> {
        if self.item_icon_sigs.is_empty() {
            return None;
        }
        let (query_hash, query_rgb, lum_contrast) = compute_center_item_dhash_rgb_and_contrast(img);
        // 过滤纯黑画面或无图标纹理的平坦空槽背景（同时完美保留暴风大剑等银灰高对比度金属散件！）
        let max_ch = query_rgb[0].max(query_rgb[1]).max(query_rgb[2]);
        if max_ch < 22.0 || lum_contrast < 24 {
            return None;
        }
        let query_zncc16 = compute_center_item_zncc16(img);

        let mut best: Option<(f32, String)> = None;
        for sig in &self.item_icon_sigs {
            let hamming = (query_hash ^ sig.dhash).count_ones() as f32;
            let rgb_dist = ((query_rgb[0] - sig.avg_rgb[0]).powi(2)
                + (query_rgb[1] - sig.avg_rgb[1]).powi(2)
                + (query_rgb[2] - sig.avg_rgb[2]).powi(2))
            .sqrt();
            let zncc = if let Some(ref qv) = query_zncc16 {
                qv.iter()
                    .zip(sig.zncc_rgb16.iter())
                    .map(|(a, b)| a * b)
                    .sum::<f32>()
            } else {
                0.0
            };

            let pass_dhash = hamming <= 10.0 && rgb_dist <= 44.0;
            let pass_zncc = zncc >= 0.64 && rgb_dist <= 52.0;
            if !pass_dhash && !pass_zncc {
                continue;
            }
            let dhash_conf = (1.0 - (hamming + rgb_dist * 0.11) / 26.0).clamp(0.0, 1.0);
            let zncc_conf = ((zncc - 0.35) / 0.65).clamp(0.0, 1.0);
            let mut conf = (dhash_conf * 0.45 + zncc_conf * 0.55).max(zncc_conf * 0.92).max(dhash_conf * 0.92);
            if sig.is_component || sig.is_emblem {
                conf = (conf + 0.015).min(1.0);
            }
            if best.as_ref().is_none_or(|(b, _)| conf > *b) {
                best = Some((conf, sig.name.clone()));
            }
        }
        best.map(|(conf, name)| (name, conf))
    }

    /// 静态棋子静止造型模板仓 (`data/seasons/<season_id>/sprites/*.png`) 前景遮罩彩色 ZNCC 匹配：
    /// - 自动屏蔽模板透明背景处的任意棋盘皮肤地板噪声；
    /// - 支持传入 `candidate_filter`（例如由左侧羁绊栏或已知费级收敛的候选子集）以提升消歧精度；
    /// - 玩家从视频/实机截图一键保存的 `*_ingame.png` 享有最高匹配优先级。
    pub fn match_sprite_crop(
        &self,
        crop: &image::DynamicImage,
        candidate_filter: Option<&BTreeSet<String>>,
    ) -> Option<(String, f32, bool)> {
        if self.sprite_templates.is_empty() {
            return None;
        }
        let (cw, ch) = crop.dimensions();
        if cw < 12 || ch < 12 {
            return None;
        }

        // 3 个微窗口容忍血条锚点 ±2~3px 偏移与比例微差
        let sub_windows: [(f32, f32, f32, f32); 3] = [
            (0.0, 0.0, 1.0, 1.0),
            (0.06, 0.04, 0.94, 0.96),
            (0.04, 0.09, 0.96, 1.0),
        ];
        let mut planes: Vec<[f32; (SPRITE_ZNCC_DIM * SPRITE_ZNCC_DIM * 3) as usize]> =
            Vec::with_capacity(3);
        for (fx0, fy0, fx1, fy1) in sub_windows {
            let x0 = ((cw as f32 * fx0) as u32).min(cw.saturating_sub(4));
            let y0 = ((ch as f32 * fy0) as u32).min(ch.saturating_sub(4));
            let x1 = ((cw as f32 * fx1) as u32).clamp(x0 + 4, cw);
            let y1 = ((ch as f32 * fy1) as u32).clamp(y0 + 4, ch);
            let sub = crop
                .crop_imm(x0, y0, x1 - x0, y1 - y0)
                .resize_exact(
                    SPRITE_ZNCC_DIM,
                    SPRITE_ZNCC_DIM,
                    image::imageops::FilterType::Triangle,
                )
                .to_rgba8();
            let mut arr = [0.0f32; (SPRITE_ZNCC_DIM * SPRITE_ZNCC_DIM * 3) as usize];
            for (idx, px) in sub.pixels().enumerate() {
                let base = idx * 3;
                arr[base] = px[0] as f32;
                arr[base + 1] = px[1] as f32;
                arr[base + 2] = px[2] as f32;
            }
            planes.push(arr);
        }

        let mut best: Option<(f32, String, bool)> = None;
        for tpl in &self.sprite_templates {
            if let Some(allowed) = candidate_filter
                && !allowed.is_empty()
                && !allowed.contains(&tpl.champ_name)
            {
                continue;
            }
            if tpl.fg_indices.len() < 32 {
                continue;
            }

            let n_vals = (tpl.fg_indices.len() * 3) as f32;
            let mut best_tpl_score = f32::MIN;

            for plane in &planes {
                let mut sum_q = 0.0f32;
                let mut sum_r = 0.0f32;
                let mut sum_g = 0.0f32;
                let mut sum_b = 0.0f32;
                for &pidx in &tpl.fg_indices {
                    let b = (pidx as usize) * 3;
                    let (rv, gv, bv) = (plane[b], plane[b + 1], plane[b + 2]);
                    sum_r += rv;
                    sum_g += gv;
                    sum_b += bv;
                    sum_q += rv + gv + bv;
                }
                let mean_q = sum_q / n_vals;
                let mut var_q = 0.0f32;
                let mut dot = 0.0f32;
                for (k, &pidx) in tpl.fg_indices.iter().enumerate() {
                    let pb = (pidx as usize) * 3;
                    let tb = k * 3;
                    let dr = plane[pb] - mean_q;
                    let dg = plane[pb + 1] - mean_q;
                    let db = plane[pb + 2] - mean_q;
                    var_q += dr * dr + dg * dg + db * db;
                    dot += dr * tpl.norm_rgb[tb]
                        + dg * tpl.norm_rgb[tb + 1]
                        + db * tpl.norm_rgb[tb + 2];
                }
                // 过滤方差过低的平坦空棋盘格
                if var_q < n_vals * 85.0 {
                    continue;
                }
                let zncc = dot / var_q.sqrt();
                let fg_cnt = tpl.fg_indices.len() as f32;
                let q_rgb = [sum_r / fg_cnt, sum_g / fg_cnt, sum_b / fg_cnt];
                let rgb_dist = ((q_rgb[0] - tpl.avg_rgb[0]).powi(2)
                    + (q_rgb[1] - tpl.avg_rgb[1]).powi(2)
                    + (q_rgb[2] - tpl.avg_rgb[2]).powi(2))
                .sqrt();
                let color_bonus = ((65.0 - rgb_dist) / 65.0).clamp(-0.22, 0.12);
                let ingame_bonus = if tpl.is_ingame { 0.06 } else { 0.0 };
                let combined = zncc + color_bonus * 0.35 + ingame_bonus;
                if combined > best_tpl_score {
                    best_tpl_score = combined;
                }
            }

            if best_tpl_score > -1.0
                && best.as_ref().is_none_or(|(bs, _, _)| best_tpl_score > *bs)
            {
                best = Some((best_tpl_score, tpl.champ_name.clone(), tpl.is_ingame));
            }
        }

        best.filter(|(sc, _, is_ig)| {
            let min_gate = if *is_ig {
                0.46
            } else if candidate_filter.is_some_and(|s| !s.is_empty() && s.len() <= 12) {
                0.34
            } else {
                0.44
            };
            *sc >= min_gate
        })
        .map(|(sc, name, is_ig)| (name, sc, is_ig))
    }

    /// 将玩家从视频帧或当前截图中点选的 `720p` 静止棋子切片一键保存为当前大版本最高优先级模板 `<英雄名>_ingame.png` 并热重载
    pub fn save_ingame_sprite_template(
        &mut self,
        base_dir: &Path,
        champ_name: &str,
        crop: &image::DynamicImage,
    ) -> Result<PathBuf, String> {
        let trimmed = champ_name.trim();
        if !self.champ_by_name.contains_key(trimmed) {
            return Err(format!("当前赛季不存在弈子【{trimmed}】"));
        }
        let sprites_dir = Self::season_dir(base_dir, &self.season_id).join("sprites");
        fs::create_dir_all(&sprites_dir).map_err(|e| format!("创建 sprites 目录失败: {e}"))?;
        let out_path = sprites_dir.join(format!("{trimmed}_ingame.png"));
        let normalized = crop.resize_exact(96, 96, image::imageops::FilterType::Lanczos3);
        normalized
            .save(&out_path)
            .map_err(|e| format!("保存真实切片模板失败: {e}"))?;
        self.reload_sprites(base_dir);
        Ok(out_path)
    }

    pub fn reload_sprites(&mut self, base_dir: &Path) {
        self.sprite_templates =
            load_season_sprite_templates(base_dir, &self.season_id, &self.champ_by_name);
    }

    /// 零硬编码反查任意标准合成装的两两基础散件配方（如 "鬼索的狂暴之刃" -> ("反曲之弓", "无用大棒")）
    pub fn reverse_item_recipe(&self, item_name: &str) -> Option<(String, String)> {
        let target = self.canonicalize_item_name(item_name);
        if target.is_empty() || Self::is_base_component(&target) {
            return None;
        }
        for i in 0..BASE_ITEM_COMPONENTS.len() {
            for j in i..BASE_ITEM_COMPONENTS.len() {
                let a = BASE_ITEM_COMPONENTS[i];
                let b = BASE_ITEM_COMPONENTS[j];
                if let Some(crafted) = self.craft_two_components(a, b)
                    && crafted == target
                {
                    return Some((a.to_string(), b.to_string()));
                }
            }
        }
        None
    }

    /// 面向 `lookup_items_and_bis` 结构化 Tool Call 的完整装备合成配方、属性效果与英雄 OP.GG+Blitz 最优三神装检索
    pub fn query_items_and_bis_json(
        &self,
        components: &[String],
        target_champion: &str,
        item_query: &str,
    ) -> Value {
        use serde_json::json;

        // 1. 枚举传入散件（或玩家库存散件）可两两合成的全部成装及官方效果
        let clean_comps: Vec<String> = components
            .iter()
            .map(|c| self.canonicalize_item_name(c))
            .filter(|c| Self::is_base_component(c))
            .collect();
        let mut craftable_pairs = Vec::new();
        let mut seen_crafted = BTreeSet::new();
        for i in 0..clean_comps.len() {
            for j in (i + 1)..clean_comps.len() {
                if let Some(crafted) = self.craft_two_components(&clean_comps[i], &clean_comps[j])
                    && seen_crafted.insert(crafted.clone())
                {
                    let eff = self
                        .get_item(&crafted)
                        .map(|it| it.effect.clone())
                        .unwrap_or_default();
                    craftable_pairs.push(json!({
                        "recipe": format!("{} + {}", clean_comps[i], clean_comps[j]),
                        "item": crafted,
                        "effect": eff,
                    }));
                }
            }
        }

        // 2. 查询指定英雄在当前赛季 OP.GG + Blitz 阵容库中的最优三神装 (BIS)、合成配方与替代装
        let mut champion_bis = Value::Null;
        let champ_q = target_champion.trim();
        if !champ_q.is_empty()
            && let Some(resolved_name) = self
                .get_champion(champ_q)
                .map(|c| c.name.clone())
                .or_else(|| self.match_champion_name(champ_q))
            && let Some(ch) = self.get_champion(&resolved_name)
        {
            let mut item_freq: BTreeMap<String, usize> = BTreeMap::new();
            let mut trios: Vec<Value> = Vec::new();
            for dk in &self.opgg_decks {
                if let Some(ub) = dk
                    .final_units
                    .iter()
                    .find(|u| u.name == resolved_name && !u.items.is_empty())
                {
                    let canon_list: Vec<String> = ub
                        .items
                        .iter()
                        .map(|x| self.canonicalize_item_name(x))
                        .filter(|x| !x.is_empty())
                        .collect();
                    for it in &canon_list {
                        *item_freq.entry(it.clone()).or_insert(0) += 1;
                    }
                    if trios.len() < 4 {
                        trios.push(json!({
                            "deck": dk.name_cn,
                            "source": dk.source,
                            "avg_placement": dk.avg_placement,
                            "bis_items": canon_list,
                        }));
                    }
                }
            }
            let mut ranked_items: Vec<(String, usize)> = item_freq.into_iter().collect();
            ranked_items.sort_by(|a, b| b.1.cmp(&a.1));
            let top_single_items: Vec<Value> = ranked_items
                .into_iter()
                .take(6)
                .map(|(iname, cnt)| {
                    let recipe = self
                        .reverse_item_recipe(&iname)
                        .map(|(a, b)| format!("{a}+{b}"))
                        .unwrap_or_else(|| "特殊/纹章/神器".into());
                    let eff = self
                        .get_item(&iname)
                        .map(|it| it.effect.clone())
                        .unwrap_or_default();
                    json!({
                        "item": iname,
                        "appear_decks": cnt,
                        "recipe": recipe,
                        "effect": eff,
                    })
                })
                .collect();

            let local_rec = UnitCompareEngine::recommend_items_local(self, &resolved_name);
            champion_bis = json!({
                "champion": ch.name,
                "cost": ch.cost,
                "role": ch.role,
                "damage_type": ch.damage_type,
                "opgg_blitz_bis_trios": trios,
                "top_meta_items": top_single_items,
                "first_principles_core": local_rec.core_items,
                "situational_alternatives": local_rec.alt_items,
            });
        }

        // 3. 查询指定装备/散件/神器/纹章的合成配方、完整效果与高频适配主 C
        let mut queried_items = Vec::new();
        let iq = item_query.trim();
        if !iq.is_empty() {
            let canon_q = self.canonicalize_item_name(iq);
            for it in &self.items {
                if it.name.contains(iq)
                    || it.name.contains(&canon_q)
                    || it.keywords.contains(iq)
                    || it.effect.contains(iq)
                {
                    if it.name.contains("棱彩任务") {
                        continue;
                    }
                    let recipe = self
                        .reverse_item_recipe(&it.name)
                        .map(|(a, b)| format!("{a} + {b}"));
                    let mut holders = Vec::new();
                    for dk in &self.opgg_decks {
                        for u in &dk.final_units {
                            if u.items
                                .iter()
                                .any(|x| self.canonicalize_item_name(x) == it.name)
                                && !holders.contains(&u.name)
                            {
                                holders.push(u.name.clone());
                            }
                        }
                    }
                    holders.truncate(5);
                    queried_items.push(json!({
                        "name": it.name,
                        "is_component": Self::is_base_component(&it.name),
                        "emblem_trait": self.emblem_trait_of_item(&it.name),
                        "recipe": recipe,
                        "effect": it.effect,
                        "best_meta_holders": holders,
                    }));
                    if queried_items.len() >= 8 {
                        break;
                    }
                }
            }
        }

        json!({
            "season": self.season_id,
            "input_components": clean_comps,
            "craftable_from_components": craftable_pairs,
            "champion_bis": champion_bis,
            "item_details": queried_items,
        })
    }

    /// 从装备锻造器选装弹窗或装备悬停文字 OCR 中精准提取当前赛季装备名称列表
    pub fn match_items_from_ocr(&self, raw_ocr: &str) -> Vec<String> {
        let cleaned = raw_ocr.replace(' ', "");
        if cleaned.is_empty() {
            return Vec::new();
        }
        let allow_radiant = cleaned.contains("光明") || cleaned.contains("棱彩");
        let mut sorted_items: Vec<&ItemData> = self
            .items
            .iter()
            .filter(|it| {
                !it.name.contains("棱彩任务")
                    && (allow_radiant || (!it.name.starts_with("光明版") && !it.name.starts_with("棱彩版")))
            })
            .collect();
        sorted_items.sort_by_key(|it| std::cmp::Reverse(it.name.chars().count()));

        let mut found = Vec::new();
        for line in raw_ocr.lines() {
            let l_clean = line.replace(' ', "");
            if l_clean.chars().count() < 2 {
                continue;
            }
            for it in &sorted_items {
                if it.name.chars().count() >= 2
                    && l_clean.contains(&it.name)
                    && !found.contains(&it.name)
                {
                    found.push(it.name.clone());
                    break;
                }
            }
        }
        found
    }

    /// 构建全赛季全覆盖候选阵容池：`opgg_decks` + 所有未被固定榜单覆盖的多层级主羁绊第一性原理动态标准构筑
    pub fn build_all_season_candidate_decks(&self) -> Vec<OpggMetaDeck> {
        let mut pool = self.opgg_decks.clone();
        for tr in &self.traits {
            let native_cnt = self
                .champions
                .iter()
                .filter(|c| c.cost <= 5 && c.traits.contains(&tr.name))
                .count();
            if native_cnt < 3 {
                continue;
            }
            let already_covered = pool.iter().any(|dk| {
                dk.name_cn.contains(&tr.name)
                    || dk
                        .final_units
                        .iter()
                        .filter(|u| {
                            self.get_champion(&u.name)
                                .is_some_and(|c| c.traits.contains(&tr.name))
                        })
                        .count()
                        >= 4
            });
            if !already_covered
                && let Some(dyn_deck) = self.build_dynamic_trait_deck(Some(&tr.name), None)
            {
                pool.push(dyn_deck);
            }
        }
        pool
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

        // 5. 同步该大版本专属的英雄解锁任务 (url_hero_task) 与棱彩羁绊任务 (url_prismatic_task)
        let mut synced_hero_tasks: Vec<OfficialHeroTask> = Vec::new();
        if !ep.url_hero_task.is_empty()
            && let Ok(resp) = client.get(&ep.url_hero_task).send()
            && let Ok(tasks) = resp.json::<Vec<OfficialHeroTask>>()
        {
            synced_hero_tasks = tasks;
        }
        let mut synced_prismatic_tasks: Vec<OfficialPrismaticTask> = Vec::new();
        if !ep.url_prismatic_task.is_empty()
            && let Ok(resp) = client.get(&ep.url_prismatic_task).send()
            && let Ok(ptasks) = resp.json::<Vec<OfficialPrismaticTask>>()
        {
            synced_prismatic_tasks = ptasks;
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
            if !synced_hero_tasks.is_empty() {
                let _ = fs::write(
                    dir.join("hero_tasks.json"),
                    serde_json::to_string_pretty(&synced_hero_tasks).unwrap_or_default(),
                );
            }
            if !synced_prismatic_tasks.is_empty() {
                let _ = fs::write(
                    dir.join("prismatic_tasks.json"),
                    serde_json::to_string_pretty(&synced_prismatic_tasks).unwrap_or_default(),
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

/// 裁取装备图标中心 76% 内核区域计算 dHash、平均 RGB 与亮度动态范围对比度（剥离局内装备架台框边缘噪声并精准过滤平坦空槽）
pub fn compute_center_item_dhash_rgb_and_contrast(
    img: &image::DynamicImage,
) -> (u64, [f32; 3], u8) {
    let (w, h) = img.dimensions();
    let center = if w >= 12 && h >= 12 {
        let mx = ((w as f32) * 0.12) as u32;
        let my = ((h as f32) * 0.12) as u32;
        let cw = w.saturating_sub(mx * 2).max(4);
        let ch = h.saturating_sub(my * 2).max(4);
        img.crop_imm(mx, my, cw, ch)
    } else {
        img.clone()
    };
    let (dhash, avg_rgb) = compute_dhash_and_rgb(&center);
    let small = center.grayscale().resize_exact(8, 8, image::imageops::FilterType::Triangle);
    let mut min_l = 255u8;
    let mut max_l = 0u8;
    for y in 0..8 {
        for x in 0..8 {
            let v = small.get_pixel(x, y)[0];
            min_l = min_l.min(v);
            max_l = max_l.max(v);
        }
    }
    (dhash, avg_rgb, max_l.saturating_sub(min_l))
}

pub fn compute_center_item_dhash_and_rgb(img: &image::DynamicImage) -> (u64, [f32; 3]) {
    let (h, rgb, _) = compute_center_item_dhash_rgb_and_contrast(img);
    (h, rgb)
}

/// 计算装备图标中心 76% 区域的 16x16 彩色零均值 L2 单位归一化向量（用于小尺寸棋子头顶装备框 ZNCC 匹配）
pub fn compute_center_item_zncc16(img: &image::DynamicImage) -> Option<Vec<f32>> {
    let (w, h) = img.dimensions();
    if w < 6 || h < 6 {
        return None;
    }
    let center = if w >= 12 && h >= 12 {
        let mx = ((w as f32) * 0.12) as u32;
        let my = ((h as f32) * 0.12) as u32;
        let cw = w.saturating_sub(mx * 2).max(4);
        let ch = h.saturating_sub(my * 2).max(4);
        img.crop_imm(mx, my, cw, ch)
    } else {
        img.clone()
    };
    let small = center
        .resize_exact(16, 16, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut vec = Vec::with_capacity(16 * 16 * 3);
    for px in small.pixels() {
        vec.push(px[0] as f32);
        vec.push(px[1] as f32);
        vec.push(px[2] as f32);
    }
    let mean = vec.iter().sum::<f32>() / (vec.len() as f32);
    let mut sq = 0.0f32;
    for v in &mut vec {
        *v -= mean;
        sq += (*v) * (*v);
    }
    if sq < 1200.0 {
        return None;
    }
    let inv = 1.0 / sq.sqrt();
    for v in &mut vec {
        *v *= inv;
    }
    Some(vec)
}

fn build_item_icon_signatures(base_dir: &Path, items: &[ItemData]) -> Vec<ItemIconSignature> {
    use std::sync::OnceLock;
    static GLOBAL_ITEM_HASH_CACHE: OnceLock<BTreeMap<String, (u64, [f32; 3], Vec<f32>)>> =
        OnceLock::new();

    let icons_dir = base_dir.join("data").join("icons").join("items");
    let hash_map = GLOBAL_ITEM_HASH_CACHE.get_or_init(|| {
        let mut m = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&icons_dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    && let Some(fname) = p.file_name().and_then(|n| n.to_str())
                {
                    let low = fname.to_lowercase();
                    if low.contains("radiant")
                        || low.contains("prismaticquestitem")
                        || (low.contains("consumable") && !low.contains("duplicator"))
                    {
                        continue;
                    }
                    if let Ok(im) = image::open(&p) {
                        let (dh, rgb) = compute_center_item_dhash_and_rgb(&im);
                        let zncc16 =
                            compute_center_item_zncc16(&im).unwrap_or_else(|| vec![0.0; 16 * 16 * 3]);
                        m.insert(fname.to_string(), (dh, rgb, zncc16));
                    }
                }
            }
        }
        m
    });

    let mut sigs = Vec::new();
    for it in items {
        if it.name.starts_with("光明版")
            || it.name.starts_with("棱彩版")
            || it.name.contains("棱彩任务")
        {
            continue;
        }
        let Some(fname) = it.image_url.rsplit('/').next() else {
            continue;
        };
        if let Some((dhash, avg_rgb, zncc_rgb16)) = hash_map.get(fname) {
            let is_component = BASE_ITEM_COMPONENTS.contains(&it.name.as_str());
            let is_emblem = it.name.ends_with("纹章") || it.name.ends_with("转职");
            sigs.push(ItemIconSignature {
                name: it.name.clone(),
                is_component,
                is_emblem,
                dhash: *dhash,
                avg_rgb: *avg_rgb,
                zncc_rgb16: zncc_rgb16.clone(),
            });
        }
    }
    sigs
}

/// 构建单张静态棋子模板的前景遮罩彩色 ZNCC 签名（透明底自动抠前景；矩形实机截图自动取中心椭圆躯干遮罩）
pub fn compile_sprite_template(
    champ_name: String,
    is_ingame: bool,
    im: &image::DynamicImage,
) -> Option<SpriteTemplate> {
    // 对离线预置的透明底底座先做紧包围盒等比居中归一化，消除大面积透明留白导致的模型缩小与偏位
    let normalized = if !is_ingame {
        let src = im.to_rgba8();
        let (sw, sh) = src.dimensions();
        let has_src_alpha = src.pixels().filter(|p| p[3] <= 32).count() >= 48;
        if has_src_alpha && sw > 0 && sh > 0 {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (sw, sh, 0u32, 0u32);
            let mut found = false;
            for (x, y, px) in src.enumerate_pixels() {
                if px[3] >= 48 {
                    found = true;
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
            if found {
                let bw = max_x - min_x + 1;
                let bh = max_y - min_y + 1;
                let need_crop =
                    (bw as f32) < (sw as f32) * 0.88 || (bh as f32) < (sh as f32) * 0.88;
                if need_crop {
                    let max_dim = bw.max(bh);
                    // 四边保留约 6% 安全边距（有效包围盒最大边占画布 ~88%）
                    let side = (((max_dim as f32) / 0.88).ceil() as u32).max(max_dim);
                    let mut canvas = image::RgbaImage::new(side, side);
                    let ox = (side - bw) / 2;
                    let oy = (side - bh) / 2;
                    for dy in 0..bh {
                        for dx in 0..bw {
                            canvas.put_pixel(
                                ox + dx,
                                oy + dy,
                                *src.get_pixel(min_x + dx, min_y + dy),
                            );
                        }
                    }
                    Some(image::DynamicImage::ImageRgba8(canvas))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let rgba = normalized
        .as_ref()
        .unwrap_or(im)
        .resize_exact(
            SPRITE_ZNCC_DIM,
            SPRITE_ZNCC_DIM,
            image::imageops::FilterType::Triangle,
        )
        .to_rgba8();
    let transparent_cnt = rgba.pixels().filter(|p| p[3] <= 32).count();
    let has_alpha_mask = transparent_cnt >= 48;

    let mut fg_indices = Vec::new();
    let mut raw_rgb = Vec::new();
    let (mut sum_r, mut sum_g, mut sum_b) = (0.0f32, 0.0f32, 0.0f32);

    for y in 0..SPRITE_ZNCC_DIM {
        for x in 0..SPRITE_ZNCC_DIM {
            let px = rgba.get_pixel(x, y);
            let is_fg = if has_alpha_mask {
                px[3] >= 48
            } else {
                let nx = (x as f32 + 0.5) / SPRITE_ZNCC_DIM as f32 - 0.5;
                let ny = (y as f32 + 0.5) / SPRITE_ZNCC_DIM as f32 - 0.5;
                (nx / 0.40).powi(2) + (ny / 0.44).powi(2) <= 1.0
            };
            if is_fg {
                fg_indices.push((y * SPRITE_ZNCC_DIM + x) as u16);
                let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
                raw_rgb.push(r);
                raw_rgb.push(g);
                raw_rgb.push(b);
                sum_r += r;
                sum_g += g;
                sum_b += b;
            }
        }
    }

    if fg_indices.len() < 32 {
        return None;
    }
    let mean = raw_rgb.iter().sum::<f32>() / (raw_rgb.len() as f32);
    let mut sq = 0.0f32;
    for v in &mut raw_rgb {
        *v -= mean;
        sq += (*v) * (*v);
    }
    if sq < 400.0 {
        return None;
    }
    let inv = 1.0 / sq.sqrt();
    for v in &mut raw_rgb {
        *v *= inv;
    }
    let n = fg_indices.len() as f32;
    Some(SpriteTemplate {
        champ_name,
        is_ingame,
        fg_indices,
        norm_rgb: raw_rgb,
        avg_rgb: [sum_r / n, sum_g / n, sum_b / n],
    })
}

fn load_season_addons(base_dir: &Path, season_id: &str) -> Vec<SeasonAddonManifest> {
    let dir = KnowledgeBase::season_dir(base_dir, season_id).join("addons");
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut out = Vec::new();
    for p in files {
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(mut manifest) = serde_json::from_str::<SeasonAddonManifest>(&raw) else {
            continue;
        };
        manifest.id = manifest.id.trim().to_string();
        manifest.solver_kind = manifest.solver_kind.trim().to_string();
        if manifest.id.is_empty() || manifest.solver_kind.is_empty() {
            continue;
        }
        if manifest.season_id.trim().is_empty() {
            manifest.season_id = season_id.to_string();
        }
        out.push(manifest);
    }
    out
}

fn load_season_sprite_templates(
    base_dir: &Path,
    season_id: &str,
    champ_by_name: &BTreeMap<String, ChampionData>,
) -> Vec<SpriteTemplate> {
    let mut dir = KnowledgeBase::season_dir(base_dir, season_id).join("sprites");
    if !dir.exists() {
        let fallback_s19 = KnowledgeBase::season_dir(base_dir, "2026.S19").join("sprites");
        if fallback_s19.exists() {
            dir = fallback_s19;
        } else {
            return Vec::new();
        }
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    files.sort();

    let mut out = Vec::with_capacity(files.len());
    for p in files {
        let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem = fname.trim_end_matches(".png").trim_end_matches(".PNG");
        let is_ingame = stem.contains("_ingame");
        let base_hero = stem.split('_').next().unwrap_or(stem).trim();
        if !champ_by_name.contains_key(base_hero) {
            continue;
        }
        if let Ok(im) = image::open(&p)
            && let Some(tpl) = compile_sprite_template(base_hero.to_string(), is_ingame, &im)
        {
            out.push(tpl);
        }
    }
    out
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

fn normalize_en_champ_token(raw: &str) -> String {
    let mut s = raw.trim().to_lowercase();
    if let Some(rest) = s.strip_prefix("tft") {
        let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_');
        if !trimmed.is_empty() {
            s = trimmed.to_string();
        }
    } else if let Some(rest) = s.strip_prefix("da_") {
        s = rest.to_string();
    }
    s = s.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    s.chars().filter(|c| c.is_ascii_alphabetic()).collect()
}

/// 从带皮肤/流派驼峰后缀的官方 ID（如 "DA_AkaliKDA19" / "DA_Akali_TrueDamage19" / "DA_Seraphine19_Indie"）中提取英雄主干英文词（"akali" / "seraphine"）
fn extract_primary_camel_stem(raw_case: &str) -> Option<String> {
    let body = raw_case.split('_').find(|seg| {
        let low = seg.to_ascii_lowercase();
        !low.is_empty()
            && low != "da"
            && !low.starts_with("tft")
            && seg.chars().any(|c| c.is_ascii_alphabetic())
    })?;
    let mut word = String::new();
    for ch in body.chars() {
        if !ch.is_ascii_alphabetic() {
            if !word.is_empty() {
                break;
            }
            continue;
        }
        if ch.is_ascii_uppercase() && word.len() >= 3 {
            break;
        }
        word.push(ch.to_ascii_lowercase());
    }
    (word.len() >= 4).then_some(word)
}

fn generate_k_combinations(items: &[String], k: usize) -> Vec<Vec<String>> {
    if k == 0 || items.is_empty() {
        return vec![Vec::new()];
    }
    if k >= items.len() {
        return vec![items.to_vec()];
    }
    let mut result = Vec::new();
    let mut buf = Vec::with_capacity(k);
    fn dfs(items: &[String], k: usize, idx: usize, buf: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        if buf.len() == k {
            out.push(buf.clone());
            return;
        }
        if idx >= items.len() || buf.len() + (items.len() - idx) < k {
            return;
        }
        buf.push(items[idx].clone());
        dfs(items, k, idx + 1, buf, out);
        buf.pop();
        dfs(items, k, idx + 1, buf, out);
    }
    dfs(items, k, 0, &mut buf, &mut result);
    result
}

fn extract_number_before_keyword(segment: &str, keyword: &str) -> Option<i32> {
    let pos = segment.find(keyword)?;
    let before = segment[..pos].trim_end();
    let num_str: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    num_str.parse::<i32>().ok().filter(|&v| v > 0 && v <= 15)
}

/// 零硬编码：从当前赛季官方 hex.js / augments.json 中文描述中自动提取经验动力学修饰符 XpModifier
pub fn parse_augment_xp_modifier(name: &str, desc: &str) -> Option<XpModifier> {
    if !desc.contains("经验") {
        return None;
    }
    let mut m = XpModifier {
        augment_name: name.to_string(),
        ..Default::default()
    };

    // 1. 购买经验时额外获得 N 经验（如《升级咯！》）
    for anchor in ["购买经验值时", "购买经验时"] {
        if let Some(idx) = desc.find(anchor) {
            let tail = &desc[idx + anchor.len()..];
            let clause = tail.split('。').next().unwrap_or(tail);
            if let Some(n) = extract_number_before_keyword(clause, "经验") {
                m.extra_buy_xp = n;
            }
        }
    }

    // 2. 购买经验费用减少 N（如《上进心》）
    for anchor in ["购买经验值的费用减少", "购买经验的费用减少"] {
        if let Some(idx) = desc.find(anchor) {
            let tail = &desc[idx + anchor.len()..].trim_start();
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<i32>()
                && n > 0
                && n <= 3
            {
                m.buy_gold_discount = n;
            }
        }
    }

    // 3. 备战席约束型每回合被动经验（如《清晰头脑》《纷乱头脑》《物尽其用》）
    if let Some(idx) = desc.find("备战席没有任何弈子") {
        let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
        if let Some(n) = extract_number_before_keyword(clause, "经验") {
            m.passive_xp_win = n;
            m.passive_xp_loss = n;
            m.bench_constraint = BenchXpConstraint::EmptyBench;
        }
    } else if let Some(idx) = desc.find("备战席已满") {
        let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
        if let Some(n) = extract_number_before_keyword(clause, "经验") {
            m.passive_xp_win = n;
            m.passive_xp_loss = n;
            m.bench_constraint = BenchXpConstraint::FullBench;
        }
    } else if let Some(idx) = desc.find("备战席没有任何装备") {
        let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
        if let Some(n) = extract_number_before_keyword(clause, "经验") {
            m.passive_xp_win = n;
            m.passive_xp_loss = n;
            m.bench_constraint = BenchXpConstraint::NoLooseItems;
        }
    } else if let (Some(w_idx), Some(l_idx)) = (desc.find("赢了"), desc.find("输了")) {
        // 4. 胜负差异被动经验（如《耐心学习》：赢+2 / 输+3）
        let w_clause = &desc[w_idx..l_idx.max(w_idx)];
        let l_clause = desc[l_idx..].split('。').next().unwrap_or(&desc[l_idx..]);
        if let Some(w) = extract_number_before_keyword(w_clause, "经验") {
            m.passive_xp_win = w;
        }
        if let Some(l) = extract_number_before_keyword(l_clause, "经验") {
            m.passive_xp_loss = l;
        }
    } else {
        // 5. 每个战斗回合固定被动经验（如《后期收益》）
        for anchor in ["每个玩家战斗回合", "每场玩家对战回合", "每回合开始时"] {
            if let Some(idx) = desc.find(anchor) {
                let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
                if let Some(n) = extract_number_before_keyword(clause, "经验") {
                    m.passive_xp_win = n;
                    m.passive_xp_loss = n;
                    break;
                }
            }
        }
    }

    // 6. 每阶段开始爆发经验（如《新纪元》《新纪元+》）
    if let Some(idx) = desc.find("每阶段开始时") {
        let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
        if let Some(n) = extract_number_before_keyword(clause, "经验") {
            m.stage_start_bonus_xp = n;
        }
    }

    if m.extra_buy_xp > 0
        || m.buy_gold_discount > 0
        || m.passive_xp_win > 0
        || m.passive_xp_loss > 0
        || m.stage_start_bonus_xp > 0
    {
        Some(m)
    } else {
        None
    }
}

fn extract_int_up_to(segment: &str, keyword: &str, max_val: i32) -> Option<i32> {
    let pos = segment.find(keyword)?;
    let before = segment[..pos].trim_end();
    let num_str: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    num_str.parse::<i32>().ok().filter(|&v| v > 0 && v <= max_val)
}

fn extract_int_after_anchor(desc: &str, anchor: &str, max_val: i32) -> Option<i32> {
    let idx = desc.find(anchor)?;
    let tail = desc[idx + anchor.len()..].trim_start_matches(|c: char| !c.is_ascii_digit());
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i32>().ok().filter(|&v| v > 0 && v <= max_val)
}

/// 零硬编码：从当前赛季 augments.json 自动提取持续经济 / 利息上限 / 连胜败补偿海克斯修饰符
pub fn parse_augment_econ_modifier(name: &str, desc: &str) -> Option<AugmentEconModifier> {
    if !desc.contains("金币") && !desc.contains("利息") && !desc.contains("刷新") {
        return None;
    }
    let mut m = AugmentEconModifier {
        augment_name: name.to_string(),
        ..Default::default()
    };
    let mut tags = Vec::new();

    // 1. 最大利息重设或增加（如《对冲基金》提升至10，《投资策略 II》增加2）
    if desc.contains("最大利息提升至")
        && let Some(cap) = extract_int_after_anchor(desc, "最大利息提升至", 20)
    {
        m.override_max_interest = Some(cap);
        tags.push(format!("利息上限{cap}G"));
    }
    if desc.contains("最大利息增加")
        && let Some(add) = extract_int_after_anchor(desc, "最大利息增加", 10)
    {
        m.extra_max_interest = add;
        tags.push(format!("利息上限+{add}G"));
    }

    // 2. 禁用利息转固定每回合补贴（如《花到上头》）
    if desc.contains("不再获得利息") {
        m.disable_interest = true;
        if let Some(idx) = desc.find("回合开始时") {
            let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
            if let Some(g) = extract_int_up_to(clause, "金币", 15) {
                m.per_round_gold = g;
            }
        }
        tags.push(format!("无利息·每轮+{}G", m.per_round_gold));
    }

    // 3. 超过 50G 每 10G 送免费刷新（如《投资+》《投资++》）
    if desc.contains("超过50金币后") && desc.contains("商店刷新") {
        let cap = extract_int_up_to(desc, "金币)", 120).unwrap_or(80);
        m.over_50_reroll_cap_gold = Some(cap);
        tags.push(format!("锁{cap}G白嫖刷新"));
    }

    // 4. 持续每回合固定掉金币（如《摇钱树》+7G/轮，《版税》+2G/轮）
    for anchor in ["每回合获得", "在剩余游戏时间内，每回合获得"] {
        if let Some(idx) = desc.find(anchor) {
            let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
            if let Some(g) = extract_int_up_to(clause, "金币", 20) {
                m.per_round_gold = m.per_round_gold.max(g);
                tags.push(format!("+{g}G/轮"));
            }
            for r_kw in ["次免费的商店刷新", "次免费商店刷新", "次商店刷新", "次刷新"] {
                if let Some(r) = extract_int_up_to(clause, r_kw, 5) {
                    m.free_rerolls_per_round = m.free_rerolls_per_round.max(r);
                    tags.push(format!("+{r}免刷/轮"));
                    break;
                }
            }
        }
    }

    // 5. 输掉战斗补偿（如《存心失利》输战斗+2G+1免费刷新）
    if let Some(idx) = desc.find("输掉战斗之后") {
        let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
        if let Some(g) = extract_int_up_to(clause, "金币", 10) {
            m.per_loss_gold = g;
            tags.push(format!("败场+{g}G"));
        }
        for r_kw in ["次免费的商店刷新", "次免费商店刷新", "次商店刷新", "免费的商店刷新"] {
            if let Some(r) = extract_int_up_to(clause, r_kw, 5) {
                m.free_rerolls_per_round = m.free_rerolls_per_round.max(r);
                tags.push(format!("+{r}免刷"));
                break;
            }
        }
    }

    // 6. 每个阶段开始爆发金币（如《贪财》+7G，《硬性承诺》+3G）
    for anchor in ["每个阶段开始时", "每阶段开始时"] {
        if let Some(idx) = desc.find(anchor) {
            let clause = desc[idx..].split('。').next().unwrap_or(&desc[idx..]);
            if let Some(g) = extract_int_up_to(clause, "金币", 25) {
                m.per_stage_start_gold = m.per_stage_start_gold.max(g);
                tags.push(format!("阶段初+{g}G"));
            }
        }
    }

    // 7. 连胜数直设（如《进攻宣告》连胜数设为+4）
    if desc.contains("连胜数设为")
        && let Some(st) = extract_int_after_anchor(desc, "连胜数设为", 10)
    {
        m.set_win_streak_to = Some(st);
        tags.push(format!("连胜设+{st}"));
    }

    // 8. 3-3 资本利得利息爆发返还（如《资本利得》100% / 《资本利得 II》125%）
    if desc.contains("3-3回合") && desc.contains("已储存金币") {
        let pct = extract_int_up_to(desc, "%已储存", 200).unwrap_or(100);
        m.capital_gains_pct_at_3_3 = Some(pct);
        tags.push(format!("3-3返{pct}%累计息"));
    }

    // 9. 每次升级送 2星英雄+金币（如《生日礼物》）
    if desc.contains("每次升级时获得") && desc.contains("2星弈子") {
        m.birthday_present_level_rebate = true;
        tags.push("升级送2★弈子+1G".to_string());
    }

    if !tags.is_empty() {
        m.short_tag = format!("{}({})", name, tags.join("·"));
        Some(m)
    } else {
        None
    }
}

/// 零硬编码：从当前赛季 items.json 自动提取金鳞龙/奥恩生财神器与产经验专属装备（如《投机者之刃》《金币收集者》《大亨之铠》《巴德的旅者号角》《异兽绘卷》）
pub fn parse_item_econ_modifier(name: &str, effect: &str) -> Option<SourceEconModifier> {
    if !effect.contains("金币") && !effect.contains("经验值") {
        return None;
    }
    let mut m = SourceEconModifier {
        kind: "装备".to_string(),
        name: name.to_string(),
        ..Default::default()
    };
    let mut tags = Vec::new();

    // 1. 普攻几率掉金币（如《投机者之刃》：30金币最大攻速，每次攻击 6% 掉 1 金币 -> 平均单场普攻 ~26次 ≈ +1.5G/轮）
    if effect.contains("每次攻击") && effect.contains("掉落") && effect.contains("金币") {
        let pct = extract_int_up_to(effect, "%几率掉落", 100).unwrap_or(6) as f32;
        let eg = (26.0 * (pct / 100.0)).clamp(0.6, 4.0);
        m.expected_gold_per_round += (eg * 10.0).round() / 10.0;
        m.max_gold_per_round += 4;
        if let Some(floor_g) = extract_int_up_to(effect, "金币时达到最大值", 100) {
            m.recommended_gold_floor = floor_g;
            tags.push(format!("锁{floor_g}G满攻速"));
        }
        tags.push(format!("+~{:.1}G/轮", m.expected_gold_per_round));
    }
    // 2. 处决几率掉金币（如《金币收集者》：处决 33% 掉 1 金币 -> 主C平均单场处决 ~4.5人 ≈ +1.5G/轮）
    else if effect.contains("处决") && effect.contains("掉落") && effect.contains("金币") {
        let pct = extract_int_up_to(effect, "%几率掉落", 100).unwrap_or(33) as f32;
        let eg = (4.5 * (pct / 100.0)).clamp(0.8, 4.0);
        m.expected_gold_per_round += (eg * 10.0).round() / 10.0;
        m.max_gold_per_round += 4;
        tags.push(format!("斩杀+~{:.1}G/轮", m.expected_gold_per_round));
    }
    // 3. 承受伤害叠满层掉金币（如《大亨之铠》：满层+1G且每11秒+1G ≈ +2.0G/轮）
    else if effect.contains("满层时") && effect.contains("金币") {
        m.expected_gold_per_round += 2.0;
        m.max_gold_per_round += 3;
        tags.push("挨打+~2.0G/轮".to_string());
    }
    // 4. 金铲铲/金锅铲冠冕低概率掉金币
    else if effect.contains("几率掉落1金币") {
        let pct = extract_int_up_to(effect, "%几率掉落", 100).unwrap_or(10) as f32;
        m.expected_gold_per_round += (pct / 100.0 * 10.0).round() / 10.0;
        m.max_gold_per_round += 1;
        tags.push(format!("+~{:.1}G/轮", m.expected_gold_per_round));
    }

    // 5. 召唤木灵/出售获取经验值（如《巴德的旅者号角》）
    if effect.contains("获取经验值") || effect.contains("生成经验值") {
        m.expected_xp_per_round += 2.5;
        tags.push("+~2.5XP/轮".to_string());
    }
    // 6. 赢得玩家对战获得固定经验（如《异兽绘卷》赢 PVP +4XP）
    if let Some(idx) = effect.find("赢得玩家对战时") {
        let clause = effect[idx..].split('。').next().unwrap_or(&effect[idx..]);
        if let Some(xp) = extract_int_up_to(clause, "经验值", 15) {
            m.win_only_xp = xp;
            tags.push(format!("赢PVP+{xp}XP"));
        }
    }

    if m.expected_gold_per_round > 0.0 || m.expected_xp_per_round > 0.0 || m.win_only_xp > 0 {
        m.short_tag = format!("{}({})", name, tags.join("·"));
        Some(m)
    } else {
        None
    }
}

/// 零硬编码：从当前赛季 champions.json 自动提取有几率打钱或产出经验值的弈子（如【奇亚娜】【巴德】【俄洛伊】【崔斯特】）
pub fn parse_unit_econ_modifier(name: &str, skill_desc: &str) -> Option<SourceEconModifier> {
    if !skill_desc.contains("金币") && !skill_desc.contains("经验值") {
        return None;
    }
    let mut m = SourceEconModifier {
        kind: "弈子".to_string(),
        name: name.to_string(),
        ..Default::default()
    };
    let mut tags = Vec::new();

    if skill_desc.contains("生成经验值") || skill_desc.contains("获得经验值") {
        m.expected_xp_per_round += 2.5;
        tags.push("技能产~2.5XP/轮".to_string());
    }
    if skill_desc.contains("金色：获得1金币") || skill_desc.contains("概率掉落1金币") {
        m.expected_gold_per_round += 0.9;
        m.max_gold_per_round += 2;
        tags.push("概率打钱~0.9G/轮".to_string());
    } else if skill_desc.contains("白金认证") && skill_desc.contains("掉落1金币") {
        m.expected_gold_per_round += 1.5;
        m.max_gold_per_round += 3;
        if let Some(fl) = extract_int_up_to(skill_desc, "金币。", 100) {
            m.recommended_gold_floor = fl;
        }
        tags.push("白金施法掉钱~1.5G/轮".to_string());
    } else if skill_desc.contains("抽一张牌") && skill_desc.contains("1金币") {
        m.expected_gold_per_round += 1.6;
        m.max_gold_per_round += 4;
        tags.push("刷店抽牌~1.6G/轮".to_string());
    }

    if m.expected_gold_per_round > 0.0 || m.expected_xp_per_round > 0.0 {
        m.short_tag = format!("{}({})", name, tags.join("·"));
        Some(m)
    } else {
        None
    }
}

/// 零硬编码：从当前赛季 traits.json 自动提取产钱、送卡或产经验羁绊（如【真实伤害】【说唱女王】【乐风仙子】【独立音乐人】）
pub fn parse_trait_econ_modifier(name: &str, desc: &str) -> Option<SourceEconModifier> {
    if !desc.contains("金币") && !desc.contains("经验值") && !desc.contains("随机弈子") {
        return None;
    }
    let mut m = SourceEconModifier {
        kind: "羁绊".to_string(),
        name: name.to_string(),
        ..Default::default()
    };
    let mut tags = Vec::new();

    if desc.contains("产出金币") {
        m.expected_gold_per_round += 1.5;
        m.max_gold_per_round += 3;
        tags.push("A面产~1.5G/轮".to_string());
    } else if desc.contains("提供一名随机弈子") || desc.contains("给予你一个随机弈子") {
        // 去重同源衍生描述（仅保留首阶独立音乐人提示）
        if name == "明日新星" || name == "超级巨星" {
            return None;
        }
        m.expected_gold_per_round += 1.5;
        m.max_gold_per_round += 3;
        tags.push("每轮送弈子≈1.5G".to_string());
    } else if desc.contains("每过4个回合") && desc.contains("兑换为奖励") {
        m.expected_gold_per_round += 1.2;
        m.max_gold_per_round += 6;
        tags.push("4轮闪耀兑奖".to_string());
    }

    if desc.contains("获得经验值") {
        m.expected_xp_per_round += 1.5;
        tags.push("战后+~1.5XP/轮".to_string());
    }

    if m.expected_gold_per_round > 0.0 || m.expected_xp_per_round > 0.0 {
        m.short_tag = format!("{}({})", name, tags.join("·"));
        Some(m)
    } else {
        None
    }
}
