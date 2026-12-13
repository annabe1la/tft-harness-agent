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
    pub active_traits: BTreeMap<String, u8>, // 羁绊名 -> 激活人数
    pub active_augments: Vec<String>,
    pub unlocked_7_costs: Vec<String>,
    pub target_three_star: String,
    pub self_high_cost_counts: BTreeMap<String, i32>,
    /// 我方当前棋盘参战单位列表（用于第一性原理 EHP / TTC / 站位推演）
    pub ally_units: Vec<UnitInstance>,
    /// 当前巡视锁定的主要对手棋盘参战单位列表
    pub enemy_units: Vec<UnitInstance>,
    /// 当前正在追踪的特殊棱彩/解锁任务（如 "五杀乐队" / "真实伤害:需控败" / "真实伤害:需必胜" / "心之钢" / "K/DA"）
    pub active_special_quest: String,
    pub quest_require_loss_this_turn: bool,
}

impl Default for BoardState {
    fn default() -> Self {
        let mut self_hc = BTreeMap::new();
        self_hc.insert("洛".to_string(), 6);

        let mut traits = BTreeMap::new();
        traits.insert("幻翎BOYS".to_string(), 1);
        traits.insert("编舞师".to_string(), 2);
        traits.insert("五杀乐队".to_string(), 7);

        let mut morde = UnitInstance::new("莫德凯撒", 2, BoardCellZone::FrontLeft);
        morde.items = vec!["汲取剑".into(), "泰坦的坚决".into(), "珠光护手".into()];
        morde.is_designated_carry = true;

        let mut rakan = UnitInstance::new("洛", 2, BoardCellZone::FrontRight);
        rakan.items = vec!["离子火花".into(), "狂徒铠甲".into()];

        let mut gwen = UnitInstance::new("格温", 2, BoardCellZone::BackLeft);
        gwen.items = vec!["蓝霸符".into(), "纳什之牙".into()];

        let mut enemy_front = UnitInstance::new("蒙多医生", 2, BoardCellZone::FrontLeft);
        enemy_front.items = vec!["棘刺背心".into(), "巨龙之爪".into()];
        let mut enemy_carry = UnitInstance::new("厄斐琉斯", 2, BoardCellZone::BackRight);
        enemy_carry.items = vec!["鬼索的狂暴之刃".into(), "无尽之刃".into()];

        Self {
            stage: "5-5".to_string(),
            level: 9,
            gold: 76,
            hp: 58,
            xp_to_next_level_gold: 36,
            sellable_board_gold: 32,
            duplicators: 1,
            bench_compressed_copies: 0,
            shop_cards: vec!["洛".into(), "莫德凯撒".into(), "李青".into(), "格温".into(), "阿卡丽".into()],
            active_traits: traits,
            active_augments: vec!["棱彩巡演：五杀乐队".into()],
            unlocked_7_costs: vec!["洛".into()],
            target_three_star: "洛".to_string(),
            self_high_cost_counts: self_hc,
            ally_units: vec![morde, rakan, gwen],
            enemy_units: vec![enemy_front, enemy_carry],
            active_special_quest: "五杀乐队".to_string(),
            quest_require_loss_this_turn: false,
        }
    }
}

/// 全厅对手高费巡视记牌账本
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

    pub fn set_count(&mut self, name: &str, count: i32) {
        let c = count.clamp(0, 9);
        if c == 0 {
            self.enemy_counts.remove(name);
        } else {
            self.enemy_counts.insert(name.to_string(), c);
        }
    }

    pub fn get_count(&self, name: &str) -> i32 {
        *self.enemy_counts.get(name).unwrap_or(&0)
    }

    pub fn record_snapshot(&mut self, detected: &BTreeMap<String, i32>) {
        for (k, &v) in detected {
            if v > 0 {
                let cur = self.get_count(k);
                self.enemy_counts.insert(k.clone(), cur.max(v).min(9));
            }
        }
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
