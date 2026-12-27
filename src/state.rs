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

/// 前期确立、中期支持随海克斯/卡池弹性摇摆的【基本策略基调】
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseStrategyIntent {
    /// 目标主线羁绊名（如 "真实伤害"、"五杀乐队"、"护卫"）
    pub target_trait: Option<String>,
    /// 目标核心主 C 弈子名（如 "亚索"、"赛娜"、"阿卡丽"）
    pub target_carry: Option<String>,
    /// 基调确立来源（如 "玩家指定路线" / "3-2 自动拍板定阵" / "开局来牌爆装动态主推"）
    pub source_note: String,
    /// 是否由玩家明确口头/手动锁定
    pub user_explicit: bool,
    /// 是否已在 3-2 黄金节点（或 2-1 专属羁绊海克斯/转职纹章）完成自动拍板硬锁，防止 3-3+ 随普通刷牌乱跳
    #[serde(default)]
    pub auto_committed_lock: bool,
    /// 拍板锁定的目标阵容 ID（用于区分同羁绊不同主 C 路线）
    #[serde(default)]
    pub committed_deck_id: Option<String>,
}

impl BaseStrategyIntent {
    pub fn is_active(&self) -> bool {
        self.target_trait.as_ref().is_some_and(|s| !s.is_empty())
            || self.target_carry.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub fn summary_label(&self) -> String {
        match (&self.target_trait, &self.target_carry) {
            (Some(tr), Some(ca)) if !tr.is_empty() && !ca.is_empty() => format!("{tr} · {ca}"),
            (Some(tr), _) if !tr.is_empty() => tr.clone(),
            (_, Some(ca)) if !ca.is_empty() => format!("{ca} 主C体系"),
            _ => "未锁定固定路线（按来牌动态定调）".to_string(),
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// 玩家当前盘面全维快照
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardState {
    pub stage: String,
    pub level: u8,
    pub gold: i32,
    pub hp: i32,
    /// 距离升下一级还差的剩余经验值点数（如 12/36 时为 24 XP）
    pub xp_to_next_level_gold: i32,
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
    /// 本局持久化的基本策略基调（前期定阵容、中期可随海克斯弹性切换，绝不被 1.5s 抓屏冲掉）
    #[serde(default)]
    pub base_intent: BaseStrategyIntent,
    /// 本局各阶段真实生命值历史轨迹 `[(stage, hp)]`（用于精准判定连胜/连败斜率与容错波数）
    #[serde(default)]
    pub hp_history: Vec<(String, i32)>,
    /// 通过商店前后帧消费差追踪到的本局已购入卡牌计数
    #[serde(default)]
    pub tracked_purchased_units: BTreeMap<String, i32>,
    /// 当前连胜 / 连败计数：正数 `+k` 为 k 连胜，负数 `-k` 为 k 连败，`0` 为起始无连胜败
    #[serde(default)]
    pub streak_count: i32,
    /// 本局场上携带的金鳞龙 / 生财神器 / 产经验专属装备名称列表（如《投机者之刃》《大亨之铠》《金币收集者》《巴德的旅者号角》《异兽绘卷》）
    #[serde(default)]
    pub active_econ_items: Vec<String>,
    /// 本局在场持续打钱 / 产经验的特殊弈子名称列表（如 巴德 / 奇亚娜 / 俄洛伊 / 崔斯特）
    #[serde(default)]
    pub active_econ_units: Vec<String>,
    /// 跨回合帧间实测观测到的额外超额产钱速率补偿（G/回合）
    #[serde(default)]
    pub measured_extra_gold_per_round: f32,
    /// 同回合按 F 帧间差分自动反推的买经验汇率 `(每次花费G, 每次获得XP)`（如 `(4, 6)` 为《升级咯！》，`(3, 4)` 为《上进心》）
    #[serde(default)]
    pub inferred_buy_xp_rate: Option<(i32, i32)>,
    /// 跨回合帧间实测观测到的每回合额外被动涨经验速率（超出基础 +2XP 的部分，如风女奇遇/巴德/清晰头脑等自动感知）
    #[serde(default)]
    pub measured_extra_xp_per_round: f32,
    /// 跨回合高存款结算自动反推的本局真实最大利息上限（如实测突破 50G 封顶自动锁定 7 或 10）
    #[serde(default)]
    pub inferred_max_interest: Option<i32>,
    /// 跨回合结算自动反推本局是否处于禁利息固定补给状态（如《花到上头》）
    #[serde(default)]
    pub inferred_disable_interest: bool,
    /// 海克斯三选一界面暂存的候选词条（用于在选定弹窗关闭后的首帧根据金币/经验/羁绊跳变自动归档已选海克斯）
    #[serde(default)]
    pub pending_augment_choices: Vec<String>,
    /// 左侧装备席库存（野怪法球/选秀掉落的基础散件、未穿戴成装、金铲铲/金锅锅与转职纹章，支持同名多件计数）
    #[serde(default)]
    pub item_bench: Vec<String>,
    /// 野怪/海克斯弹出的装备锻造器三选一/四选一候选装备列表
    #[serde(default)]
    pub pending_anvil_items: Vec<String>,
    /// 非经商店扣费购买、由野怪法球或开局赠送并通过全量羁绊交集/战斗统计头像捕获的奖励棋子名单
    #[serde(default)]
    pub orb_reward_units: Vec<String>,
    /// 左侧羁绊栏全量观测到的羁绊计数（包含已激活与 1/2、1/3 未激活行，专用于野怪单张奖励卡反推）
    #[serde(default)]
    pub all_observed_traits: BTreeMap<String, u8>,
    /// 整局单一 MatchContext 当前稳态锚定的主推阵容 ID（迟滞防抖锁，防止前期因微弱分差或商店刷新反复横跳）
    #[serde(default)]
    pub active_recommended_deck_id: Option<String>,
}

impl BoardState {
    /// 统一聚合我方场上单位星级折算张数 + 备战席散牌 + 野怪法球奖励棋子 + 商店购牌追踪 + 记牌账本中的全费级持有张数
    pub fn owned_unit_copies(&self) -> BTreeMap<String, i32> {
        let mut counts: BTreeMap<String, i32> = BTreeMap::new();
        for u in &self.ally_units {
            *counts.entry(u.name.clone()).or_insert(0) += u.copies_equivalent();
        }
        for b in &self.bench_units {
            *counts.entry(b.clone()).or_insert(0) += 1;
        }
        for orb_u in &self.orb_reward_units {
            let entry = counts.entry(orb_u.clone()).or_insert(0);
            *entry = (*entry).max(1);
        }
        for (k, &v) in &self.tracked_purchased_units {
            let entry = counts.entry(k.clone()).or_insert(0);
            *entry = (*entry).max(v);
        }
        for (k, &v) in &self.self_high_cost_counts {
            let entry = counts.entry(k.clone()).or_insert(0);
            *entry = (*entry).max(v);
        }
        counts
    }

    /// 汇总我方当前全量可用装备池（左侧装备席散件/成装/纹章 + 场上棋子已穿戴成装/散件）
    pub fn all_available_items(&self) -> Vec<String> {
        let mut all = self.item_bench.clone();
        for u in &self.ally_units {
            for it in &u.items {
                if !it.trim().is_empty() {
                    all.push(it.clone());
                }
            }
        }
        all
    }

    /// 记录当前自身阶段与生命值（无外部借用冲突）
    pub fn record_current_stage_hp(&mut self) {
        let st = self.stage.clone();
        let hp = self.hp;
        self.record_stage_hp(&st, hp);
    }

    /// 记录当前阶段的真实生命值并维护最近 10 个阶段节点，用于推算连胜/连败与掉血烈度
    pub fn record_stage_hp(&mut self, stage: &str, hp: i32) {
        if stage.is_empty() || stage == "1-1" || !(1..=100).contains(&hp) {
            return;
        }
        if let Some(last) = self.hp_history.last_mut()
            && last.0 == stage
        {
            last.1 = hp;
            return;
        }
        self.hp_history.push((stage.to_string(), hp));
        if self.hp_history.len() > 10 {
            self.hp_history.remove(0);
        }
    }

    /// 计算最近 2~3 个记录节点的累计掉血量与预估连胜/连败态势（>0 表示近期掉血量，0 表示近期满血连胜）
    pub fn recent_hp_drop(&self) -> i32 {
        if self.hp_history.len() < 2 {
            return (100 - self.hp).max(0).min(12);
        }
        let lookback_idx = self.hp_history.len().saturating_sub(3);
        let past_hp = self.hp_history[lookback_idx].1;
        (past_hp - self.hp).max(0)
    }

    /// 提取最近一次真实单轮 PVP 掉血记录 `(发生掉血的阶段, 掉血点数)`，用于精准反推被对手剩余几只棋子入血
    pub fn last_single_round_hp_loss(&self) -> Option<(String, i32)> {
        if self.hp_history.len() < 2 {
            return None;
        }
        let n = self.hp_history.len();
        let (prev_st, prev_hp) = &self.hp_history[n - 2];
        let (_cur_st, cur_hp) = &self.hp_history[n - 1];
        if prev_hp > cur_hp {
            Some((prev_st.clone(), prev_hp - cur_hp))
        } else {
            None
        }
    }

    /// 新对局开始或切换赛季时一键清空本局临时感知与策略缓存
    pub fn clear_match_ephemeral_state(&mut self) {
        self.active_xp_encounters.clear();
        self.match_dynamic_traits.clear();
        self.dynamic_trait_proc_counts.clear();
        self.unlocked_7_costs.clear();
        self.active_augments.clear();
        self.base_intent.clear();
        self.hp_history.clear();
        self.tracked_purchased_units.clear();
        self.active_traits.clear();
        self.streak_count = 0;
        self.active_econ_items.clear();
        self.active_econ_units.clear();
        self.measured_extra_gold_per_round = 0.0;
        self.inferred_buy_xp_rate = None;
        self.measured_extra_xp_per_round = 0.0;
        self.inferred_max_interest = None;
        self.inferred_disable_interest = false;
        self.pending_augment_choices.clear();
        self.item_bench.clear();
        self.pending_anvil_items.clear();
        self.orb_reward_units.clear();
        self.all_observed_traits.clear();
        self.active_recommended_deck_id = None;
        self.ally_units.clear();
        self.bench_units.clear();
        self.shop_cards.clear();
        self.active_special_quest.clear();
        self.target_three_star.clear();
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
            base_intent: BaseStrategyIntent::default(),
            hp_history: Vec::new(),
            tracked_purchased_units: BTreeMap::new(),
            streak_count: 0,
            active_econ_items: Vec::new(),
            active_econ_units: Vec::new(),
            measured_extra_gold_per_round: 0.0,
            inferred_buy_xp_rate: None,
            measured_extra_xp_per_round: 0.0,
            inferred_max_interest: None,
            inferred_disable_interest: false,
            pending_augment_choices: Vec::new(),
            item_bench: Vec::new(),
            pending_anvil_items: Vec::new(),
            orb_reward_units: Vec::new(),
            all_observed_traits: BTreeMap::new(),
            active_recommended_deck_id: None,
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
