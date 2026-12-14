use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 4x7 棋盘站位区域（脱离死板公式棋谱，用于几何集火与切后排向量推演）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BoardCellZone {
    #[default]
    FrontLeft,   // A1-B3 左前排抗伤区
    FrontCenter, // A4-B4 中路聚怪单顶区
    FrontRight,  // A5-B7 右前排抗伤区
    BackLeft,    // C1-D3 左底角输出区 (D1)
    BackCenter,  // C4-D4 后排居中保护区
    BackRight,   // C5-D7 右底角输出区 (D7)
}

impl BoardCellZone {
    pub fn label(&self) -> &'static str {
        match self {
            Self::FrontLeft => "左前排(A1-B3)",
            Self::FrontCenter => "中前排(A4)",
            Self::FrontRight => "右前排(A5-B7)",
            Self::BackLeft => "左底角(D1)",
            Self::BackCenter => "后排中(D4)",
            Self::BackRight => "右底角(D7)",
        }
    }

    pub fn is_frontline(&self) -> bool {
        matches!(self, Self::FrontLeft | Self::FrontCenter | Self::FrontRight)
    }

    pub fn side_index(&self) -> i32 {
        match self {
            Self::FrontLeft | Self::BackLeft => -1,
            Self::FrontCenter | Self::BackCenter => 0,
            Self::FrontRight | Self::BackRight => 1,
        }
    }
}

/// 场上单个参战弈子实例（带星级、关键装备标签、站位分区、是否为特殊任务指定C位）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitInstance {
    pub name: String,
    pub star: u8, // 1, 2, 3
    pub items: Vec<String>,
    pub zone: BoardCellZone,
    pub is_designated_carry: bool, // 如五杀乐队【光明使者】或心之钢本命
}

impl UnitInstance {
    pub fn new(name: impl Into<String>, star: u8, zone: BoardCellZone) -> Self {
        Self {
            name: name.into(),
            star: star.clamp(1, 3),
            items: Vec::new(),
            zone,
            is_designated_carry: false,
        }
    }

    pub fn copies_equivalent(&self) -> i32 {
        match self.star {
            1 => 1,
            2 => 3,
            _ => 9,
        }
    }
}

/// 玩家当前盘面全维快照
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardState {
    pub stage: String,
    pub level: u8,
    pub gold: i32,
    pub hp: i32,
    pub xp_to_next_level_gold: i32, // 距离升下一级还需花多少金币买经验
    pub sellable_board_gold: i32,
    pub duplicators: i32,
    pub bench_compressed_copies: i32,
    pub shop_cards: Vec<String>,
    #[serde(default)]
    pub bench_units: Vec<String>,
    pub active_traits: BTreeMap<String, u8>, // 羁绊名 -> 激活人数
    pub active_augments: Vec<String>,
    pub unlocked_7_costs: Vec<String>,
    pub target_three_star: String,
    pub self_high_cost_counts: BTreeMap<String, i32>,
    /// 我方当前棋盘参战单位列表（用于第一性原理 EHP / TTC / 站位推演）
    pub ally_units: Vec<UnitInstance>,
    /// 当前巡视锁定的主要对手棋盘参战单位列表
    pub enemy_units: Vec<UnitInstance>,
    /// 当前正在追踪的特殊棱彩/解锁任务
    pub active_special_quest: String,
    pub quest_require_loss_this_turn: bool,
    /// 当前对局激活的赛季全局经验奇遇 ID / 名称（如风女奇遇 janna_tailwind）
    #[serde(default)]
    pub active_xp_encounters: Vec<String>,
    /// 当前对局动态随机名单羁绊成员（如【合奏】 -> 本局随机抽取的 5~6 名弈子名称，新对局自动清空）
    #[serde(default)]
    pub match_dynamic_traits: BTreeMap<String, Vec<String>>,
    /// 当前对局累计触发的动态羁绊层数估算（如 PVP【灵光一闪】已触发次数，用于追踪复制体掉落与娑娜 20 层解锁）
    #[serde(default)]
    pub dynamic_trait_proc_counts: BTreeMap<String, u32>,
}

impl BoardState {
    /// 统一聚合我方场上单位星级折算张数 + 备战席散牌 + 记牌账本中的全费级持有张数
    pub fn owned_unit_copies(&self) -> BTreeMap<String, i32> {
        let mut counts: BTreeMap<String, i32> = BTreeMap::new();
        for u in &self.ally_units {
            *counts.entry(u.name.clone()).or_insert(0) += u.copies_equivalent();
        }
        for b in &self.bench_units {
            *counts.entry(b.clone()).or_insert(0) += 1;
        }
        for (k, &v) in &self.self_high_cost_counts {
            let entry = counts.entry(k.clone()).or_insert(0);
            *entry = (*entry).max(v);
        }
        counts
    }
}

impl Default for BoardState {
    fn default() -> Self {
        Self {
            stage: "1-1".to_string(),
            level: 2,
            gold: 0,
            hp: 100,
            xp_to_next_level_gold: 4,
            sellable_board_gold: 0,
            duplicators: 0,
            bench_compressed_copies: 0,
            shop_cards: Vec::new(),
            bench_units: Vec::new(),
            active_traits: BTreeMap::new(),
            active_augments: Vec::new(),
            unlocked_7_costs: Vec::new(),
            target_three_star: String::new(),
            self_high_cost_counts: BTreeMap::new(),
            ally_units: Vec::new(),
            enemy_units: Vec::new(),
            active_special_quest: String::new(),
            quest_require_loss_this_turn: false,
            active_xp_encounters: Vec::new(),
            match_dynamic_traits: BTreeMap::new(),
            dynamic_trait_proc_counts: BTreeMap::new(),
        }
    }
}

/// 全厅同行全费级（1~7费）巡视记牌账本（驱动低费/中费同行抢卡池博弈 + 高费 9 张生死线）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScoutLedger {
    pub enemy_counts: BTreeMap<String, i32>,
    pub scout_snapshots: u32,
}

impl ScoutLedger {
    pub fn reset(&mut self) {
        self.enemy_counts.clear();
        self.scout_snapshots = 0;
    }

    #[cfg(test)]
    pub fn set_count(&mut self, name: &str, count: i32) {
        self.set_count_capped(name, count, 30);
    }

    #[cfg(test)]
    pub fn set_count_capped(&mut self, name: &str, count: i32, max_pool: i32) {
        let c = count.clamp(0, max_pool.max(9));
        if c == 0 {
            self.enemy_counts.remove(name);
        } else {
            self.enemy_counts.insert(name.to_string(), c);
        }
    }

    pub fn get_count(&self, name: &str) -> i32 {
        *self.enemy_counts.get(name).unwrap_or(&0)
    }

    /// 由全厅存活对手独立持牌表同步重算（当某对手阵亡淘汰时，其持牌自动从共享账本中释放回流！）
    pub fn sync_from_alive_opponents(&mut self, aggregated_alive: BTreeMap<String, i32>) {
        self.enemy_counts = aggregated_alive;
        self.scout_snapshots += 1;
    }

    pub fn sum_other_taken(&self, valid_names: &[String], exclude: &str) -> i32 {
        valid_names
            .iter()
            .filter(|n| n.as_str() != exclude)
            .map(|n| self.get_count(n))
            .sum()
    }
}
