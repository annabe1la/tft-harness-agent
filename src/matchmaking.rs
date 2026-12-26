use crate::combat_sim::CombatSimulator;
use crate::kb::KnowledgeBase;
use crate::self_learner::CalibratedPowerWeights;
use crate::state::UnitInstance;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpponentProfile {
    pub name: String,
    pub hp: i32,
    pub threat_tag: String,
    pub has_diver: bool,
    pub units: Vec<UnitInstance>,
    /// 客观战力评分（看一眼该对手或 PVP 交战时自动打分，得分越高越强）
    #[serde(default)]
    pub power_score: f32,
    /// 该对手当前持有的 1~7 费卡牌统计（按玩家独立覆写，阵亡淘汰时自动从共享卡池扣除释放！）
    #[serde(default)]
    pub held_unit_counts: BTreeMap<String, i32>,
    #[serde(default)]
    pub observed_count: u32,
    #[serde(default)]
    pub last_seen_stage: String,
    /// -1 左底角, 1 右底角
    #[serde(default)]
    pub last_carry_side: Option<i32>,
    #[serde(default)]
    pub side_switch_count: u32,
    /// 自动归纳的对手行为特征标签（如 "习惯死蹲右角" / "高频换位抓人" / "激进提前抢池" / "高危!冲3★烬"）
    #[serde(default)]
    pub behavior_tags: Vec<String>,
    /// 针对该对手行为习惯生成的克制策略
    #[serde(default)]
    pub counter_strategy: String,
    /// (弈子名, 费用, 该对手已持有张数, 公共池总张数) —— 覆盖三星四费(10张池)与三星五费/七费(9张池)
    #[serde(default)]
    pub chasing_three_star: Option<(String, u8, i32, i32)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DenialTarget {
    pub unit_name: String,
    pub cost: u8,
    pub opponent_name: String,
    pub enemy_copies: i32,
    pub pool_size: i32,
    pub copies_you_must_hold: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateOpponent {
    pub name: String,
    pub hp: i32,
    pub prob_pct: u8,
    pub threat_tag: String,
    pub has_diver: bool,
    pub behavior_tags: Vec<String>,
    pub counter_strategy: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NextOpponentPrediction {
    pub alive_total: usize,
    pub excluded_recent: Vec<String>,
    pub pool_just_reset: bool,
    pub candidates: Vec<CandidateOpponent>,
    pub has_diver_in_pool: bool,
    pub hud_headline: String,
    pub hud_candidates_line: String,
    /// 针对下轮候选池对手行为习惯的综合克制指令（含对角抓懒人站位 / 卡死对手三星四费或高费预警）
    pub behavior_counter_headline: String,
    /// 全厅高危偷追三星四费(>=6张) / 五费七费(>=5张)预警文案列表
    pub denial_hold_alerts: Vec<String>,
    /// 结构化卡牌拦截清单（供悬浮窗必留头像、商店现牌高亮与野怪回合防卖牌资敌保护直接消费）
    #[serde(default)]
    pub denial_targets: Vec<DenialTarget>,
}

/// 基于官方匹配排除定律 E = max(0, N_alive - 4)、PVP 交战被动建档与对手行为策略学习的追踪器
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchmakingTracker {
    pub opponents: Vec<OpponentProfile>,
    pub recent_fought_names: Vec<String>,
    pub last_alive_total: usize,
    pub pool_just_reset: bool,
    pub last_scout_stage: String,
}

impl Default for MatchmakingTracker {
    fn default() -> Self {
        Self {
            opponents: Vec::new(),
            recent_fought_names: Vec::new(),
            last_alive_total: 8,
            pool_just_reset: false,
            last_scout_stage: String::new(),
        }
    }
}

impl MatchmakingTracker {
    pub fn reset_for_new_match(&mut self) {
        self.opponents.clear();
        self.recent_fought_names.clear();
        self.last_alive_total = 8;
        self.pool_just_reset = false;
        self.last_scout_stage.clear();
    }

    pub fn official_exclusion_window(alive_total: usize) -> usize {
        match alive_total {
            8 => 4,
            7 => 3,
            6 => 2,
            5 => 1,
            4 | 3 => 1,
            _ => 0,
        }
    }

    pub fn record_fought_opponent(&mut self, opp_name: &str) {
        let trimmed = opp_name.trim();
        if trimmed.is_empty() {
            return;
        }
        self.recent_fought_names.retain(|n| n != trimmed);
        self.recent_fought_names.push(trimmed.to_string());
        if self.recent_fought_names.len() > 7 {
            self.recent_fought_names.remove(0);
        }
        self.pool_just_reset = false;
    }

    /// 汇总当前所有【仍存活 (hp > 0)】对手持有的全费级卡牌总数（已淘汰玩家的牌自动释放回流公共池！）
    pub fn aggregated_alive_enemy_counts(&self) -> BTreeMap<String, i32> {
        let mut total = BTreeMap::new();
        for opp in self.opponents.iter().filter(|o| o.hp > 0) {
            for (unit, &cnt) in &opp.held_unit_counts {
                if cnt > 0 {
                    *total.entry(unit.clone()).or_insert(0) += cnt;
                }
            }
        }
        total
    }

    /// 同步右侧玩家血量栏与顶部当前交手横幅；任意玩家阵亡淘汰时自动清空交手排除池并回流其卡牌
    pub fn update_from_vision(&mut self, sidebar_entries: &[(String, i32)], current_fought: Option<&str>) {
        if !sidebar_entries.is_empty() {
            let prev_alive_opps = self.opponents.iter().filter(|o| o.hp > 0).count();

            for (name, hp) in sidebar_entries.iter().take(7) {
                if let Some(existing) = self.opponents.iter_mut().find(|o| o.name == *name) {
                    existing.hp = *hp;
                } else {
                    self.opponents.push(Self::empty_profile(name.clone(), *hp));
                }
            }

            let cur_alive_opps = self.opponents.iter().filter(|o| o.hp > 0).count();
            let cur_alive_total = (cur_alive_opps + 1).clamp(2, 8);

            if prev_alive_opps > 0 && cur_alive_opps < prev_alive_opps {
                self.recent_fought_names.clear();
                self.pool_just_reset = true;
            }
            self.last_alive_total = cur_alive_total;
        }

        if let Some(fought) = current_fought
            && !fought.trim().is_empty()
        {
            let clean = fought.trim();
            if !self.opponents.iter().any(|o| o.name == clean) && self.opponents.len() < 7 {
                self.opponents.push(Self::empty_profile(clean.to_string(), 55));
            }
            self.record_fought_opponent(clean);
        }
    }

    /// 核心情报汇入点：同时服务于 ① PVP 战斗阶段无巡视自动被动建档 与 ② Alt+2 主动连拍/WeGame面板巡视！
    /// 自动跨回合对比同一对手的站位换边习惯、搜牌激进度与高费囤牌追三意图。
    pub fn upsert_opponent_observation(
        &mut self,
        kb: &KnowledgeBase,
        opp_name: Option<&str>,
        stage: &str,
        enemy_units: &[UnitInstance],
        unit_counts: &BTreeMap<String, i32>,
        is_pvp_combat: bool,
    ) {
        if enemy_units.is_empty() && unit_counts.is_empty() {
            return;
        }

        if !stage.is_empty() {
            self.last_scout_stage = stage.to_string();
        }

        // 定位或创建目标对手档案
        let target_idx = if let Some(name) = opp_name.map(str::trim).filter(|s| !s.is_empty()) {
            if is_pvp_combat {
                self.record_fought_opponent(name);
            }
            if let Some(idx) = self.opponents.iter().position(|o| o.name == name) {
                idx
            } else {
                self.opponents.push(Self::empty_profile(name.to_string(), 60));
                self.opponents.len() - 1
            }
        } else {
            let excluded = self.compute_excluded_names();
            self.opponents
                .iter()
                .position(|o| o.hp > 0 && !excluded.contains(&o.name) && o.units.is_empty())
                .or_else(|| self.opponents.iter().position(|o| o.hp > 0))
                .unwrap_or_else(|| {
                    let fallback_name = format!("对手#{}", self.opponents.len() + 1);
                    self.opponents.push(Self::empty_profile(fallback_name, 60));
                    self.opponents.len() - 1
                })
        };

        // 分析阵容特征与主 C 站位侧偏
        let mut divers = Vec::new();
        let mut top_carry: Option<(u8, String, i32)> = None;
        let mut total_stars = 0u32;

        for u in enemy_units {
            total_stars += u.star as u32;
            if let Some(ch) = kb.get_champion(&u.name) {
                if ch.targeting_pattern == "backline_dive" && !divers.contains(&ch.name) {
                    divers.push(ch.name.clone());
                }
                // 后排核心输出或刺客在判断对手底角站位习惯时优先级高于纯前排肉盾
                let pos_weight = if !u.zone.is_frontline() || ch.range >= 3 || ch.targeting_pattern == "backline_dive" {
                    10
                } else {
                    0
                };
                let score = ch.cost * 2 + u.star + pos_weight;
                let side = u.zone.side_index();
                if top_carry.as_ref().is_none_or(|(s, _, _)| score > *s) {
                    top_carry = Some((score, ch.name.clone(), side));
                }
            }
        }

        let has_diver = !divers.is_empty();
        let threat_tag = if has_diver {
            format!("{}切后排", divers.join("/"))
        } else if let Some((_, ref carry, _)) = top_carry {
            format!("{carry}主C")
        } else if let Some((uname, _)) = unit_counts.iter().max_by_key(|(_, c)| *c) {
            format!("{uname}体系")
        } else {
            "已记录阵容".to_string()
        };

        // 检查是否正在高危囤牌追三星四费 (>= 6 张, 10张池) 或 三星五费/七费 (>= 5 张, 9张池)
        let mut hoarding_alert: Option<(String, u8, i32, i32)> = None;
        for (uname, &cnt) in unit_counts {
            if let Some(ch) = kb.get_champion(uname) {
                let is_high_danger = (ch.cost >= 5 && cnt >= 5) || (ch.cost == 4 && cnt >= 6);
                if is_high_danger {
                    let pool_sz = kb.get_pool_size(ch.cost);
                    if hoarding_alert
                        .as_ref()
                        .is_none_or(|(_, prev_cost, prev_cnt, _)| (ch.cost, cnt) > (*prev_cost, *prev_cnt))
                    {
                        hoarding_alert = Some((uname.clone(), ch.cost, cnt, pool_sz));
                    }
                }
            }
        }

        // 检查是否在前中期激进抢节奏大搜（阶段 <= 4-2 且多张核心已高星）
        let stage_major = stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(4);
        let is_aggressive_roller = (stage_major <= 3 && total_stars >= 11)
            || (stage.starts_with("4-") && stage <= "4-2" && unit_counts.values().any(|&c| c >= 6));

        let opp = &mut self.opponents[target_idx];
        opp.observed_count += 1;
        if !stage.is_empty() {
            opp.last_seen_stage = stage.to_string();
        }
        opp.threat_tag = threat_tag;
        opp.has_diver = has_diver;
        if !enemy_units.is_empty() {
            opp.units = enemy_units.to_vec();
        }
        if !unit_counts.is_empty() {
            opp.held_unit_counts = unit_counts.clone();
        }

        // 跨回合站位习惯学习：对比主 C 左右侧偏变化
        if let Some((_, _, cur_side)) = top_carry
            && cur_side != 0
        {
            if let Some(prev_side) = opp.last_carry_side
                && prev_side != cur_side
            {
                opp.side_switch_count += 1;
            }
            opp.last_carry_side = Some(cur_side);
        }

        // 汇总生成行为标签与针对性克制策略
        let mut b_tags = Vec::new();
        let mut counter_parts = Vec::new();

        if opp.observed_count >= 2 {
            if opp.side_switch_count == 0
                && let Some(side) = opp.last_carry_side
            {
                let side_str = if side < 0 { "左底角" } else { "右底角" };
                let opp_side_str = if side < 0 { "右侧" } else { "左侧" };
                b_tags.push(format!("习惯死蹲{side_str}"));
                counter_parts.push(format!("连续死蹲{side_str}不换位 → 可放心将控制对准{side_str}或主C藏{opp_side_str}"));
            } else if opp.side_switch_count >= 1 {
                b_tags.push("高频换位抓人".into());
                counter_parts.push("对手习惯灵巧换边抓对位 → 备战最后3秒再微调主C底角".into());
            }
        }

        if is_aggressive_roller {
            b_tags.push("激进提前抢池".into());
        }

        if let Some((h_name, h_cost, h_cnt, pool_sz)) = hoarding_alert {
            let need_hold = (pool_sz - 8).max(1);
            opp.chasing_three_star = Some((h_name.clone(), h_cost, h_cnt, pool_sz));
            b_tags.push(format!("高危!冲3★{h_name}({h_cnt}张)"));
            counter_parts.insert(
                0,
                format!(
                    "正冲三星{h_cost}费【{h_name}】(已{h_cnt}/9·池总{pool_sz}张) → 商店见到必扣 {need_hold} 张物理卡死(防妮蔻扣{}张)！",
                    need_hold + 1
                ),
            );
        } else {
            opp.chasing_three_star = None;
            if has_diver && counter_parts.is_empty() {
                counter_parts.push("含刺客突后排 → 主C切勿裸放底角，需留诱饵挂件吃仇恨".into());
            }
        }

        opp.behavior_tags = b_tags;
        opp.counter_strategy = counter_parts.join("；");

        // 自动对该对手盘面进行零硬编码客观战力打分
        let opp_power = CombatSimulator::score_units_or_counts(
            kb,
            &opp.units,
            &opp.held_unit_counts,
            &CalibratedPowerWeights::default(),
        );
        if opp_power.total_score > 1.0 {
            opp.power_score = opp_power.total_score;
        }
    }

    /// 使用校准后的最新赛季权重重算所有已观测存活对手的客观战力分
    pub fn refresh_power_scores(&mut self, kb: &KnowledgeBase, weights: &CalibratedPowerWeights) {
        for opp in &mut self.opponents {
            if !opp.units.is_empty() || !opp.held_unit_counts.is_empty() {
                let p = CombatSimulator::score_units_or_counts(kb, &opp.units, &opp.held_unit_counts, weights);
                if p.total_score > 1.0 {
                    opp.power_score = p.total_score;
                }
            }
        }
    }

    /// 汇总已观测到的存活对手战力统计 `(已测人数, 平均战力分, 最高战力分, 按战力降序的 (对手名, 战力分) 清单)`
    pub fn observed_opponent_power_stats(&self) -> Option<(usize, f32, f32, Vec<(String, f32)>)> {
        let mut list: Vec<(String, f32)> = self
            .opponents
            .iter()
            .filter(|o| o.hp > 0 && o.power_score > 1.0)
            .map(|o| (o.name.clone(), o.power_score))
            .collect();
        if list.is_empty() {
            return None;
        }
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let count = list.len();
        let sum: f32 = list.iter().map(|(_, s)| *s).sum();
        let avg = ((sum / count as f32) * 10.0).round() / 10.0;
        let max_s = list[0].1;
        Some((count, avg, max_s, list))
    }

    pub fn bind_scouted_opponent(
        &mut self,
        kb: &KnowledgeBase,
        opp_name: Option<&str>,
        stage: &str,
        enemy_units: &[UnitInstance],
        unit_counts: &BTreeMap<String, i32>,
    ) {
        self.upsert_opponent_observation(kb, opp_name, stage, enemy_units, unit_counts, false);
    }

    fn empty_profile(name: String, hp: i32) -> OpponentProfile {
        OpponentProfile {
            name,
            hp,
            threat_tag: String::new(),
            has_diver: false,
            units: Vec::new(),
            power_score: 0.0,
            held_unit_counts: BTreeMap::new(),
            observed_count: 0,
            last_seen_stage: String::new(),
            last_carry_side: None,
            side_switch_count: 0,
            behavior_tags: Vec::new(),
            counter_strategy: String::new(),
            chasing_three_star: None,
        }
    }

    fn compute_excluded_names(&self) -> Vec<String> {
        let alive_opps: Vec<&OpponentProfile> = self.opponents.iter().filter(|o| o.hp > 0).collect();
        if alive_opps.len() <= 1 || self.pool_just_reset {
            return Vec::new();
        }
        let alive_total = (alive_opps.len() + 1).clamp(2, 8);
        let max_exclude = Self::official_exclusion_window(alive_total).min(alive_opps.len().saturating_sub(1));

        let mut excluded = Vec::new();
        for recent in self.recent_fought_names.iter().rev() {
            if excluded.len() >= max_exclude {
                break;
            }
            if alive_opps.iter().any(|o| &o.name == recent) && !excluded.contains(recent) {
                excluded.push(recent.clone());
            }
        }
        excluded
    }

    pub fn predict_next_opponents(&self) -> NextOpponentPrediction {
        // 扫描全厅所有存活对手是否有冲三星四费 (10张池) 或 三星五费/七费 (9张池) 的高危卡牌需求
        let mut denial_hold_alerts = Vec::new();
        let mut denial_targets = Vec::new();
        let alive_opps: Vec<&OpponentProfile> = self.opponents.iter().filter(|o| o.hp > 0).collect();

        for o in &alive_opps {
            if let Some((uname, cost, enemy_cnt, pool_sz)) = &o.chasing_three_star {
                let other_held: i32 = alive_opps
                    .iter()
                    .filter(|other| other.name != o.name)
                    .map(|other| other.held_unit_counts.get(uname).copied().unwrap_or(0))
                    .sum();
                let lock_threshold = (pool_sz - 8).max(1);
                let you_must_hold = (lock_threshold - other_held).max(1);
                denial_targets.push(DenialTarget {
                    unit_name: uname.clone(),
                    cost: *cost,
                    opponent_name: o.name.clone(),
                    enemy_copies: *enemy_cnt,
                    pool_size: *pool_sz,
                    copies_you_must_hold: you_must_hold,
                });
                denial_hold_alerts.push(format!(
                    "{} 高危!冲三星{}费【{}】(已{}/9·池总{}张，他家已占{}张) → 你只需在商店顺手扣 {} 张即可物理锁死(防复制器扣{}张)！",
                    o.name,
                    cost,
                    uname,
                    enemy_cnt,
                    pool_sz,
                    other_held,
                    you_must_hold,
                    you_must_hold + 1
                ));
            } else {
                for tag in &o.behavior_tags {
                    if tag.starts_with("高危!冲3★") {
                        denial_hold_alerts.push(format!("{} {}: {}", o.name, tag, o.counter_strategy));
                    }
                }
            }
        }

        if alive_opps.is_empty() {
            return NextOpponentPrediction {
                alive_total: 8,
                excluded_recent: Vec::new(),
                pool_just_reset: false,
                candidates: Vec::new(),
                has_diver_in_pool: false,
                hud_headline: "PVP 交战后自动建档锁定下轮 3 人池 (亦可按 Alt+2 开巡视窗)".into(),
                hud_candidates_line: "无需强制巡视：每回合战斗将自动记录对手阵容、站位习惯与卡池余量".into(),
                behavior_counter_headline: String::new(),
                denial_hold_alerts,
                denial_targets,
            };
        }

        let alive_total = (alive_opps.len() + 1).clamp(2, 8);
        let excluded = self.compute_excluded_names();

        let raw_candidates: Vec<&OpponentProfile> = alive_opps
            .iter()
            .copied()
            .filter(|o| !excluded.contains(&o.name))
            .collect();

        let final_pool = if raw_candidates.is_empty() {
            alive_opps
        } else {
            raw_candidates
        };

        let prob = (100 / final_pool.len().max(1)) as u8;
        let candidates: Vec<CandidateOpponent> = final_pool
            .iter()
            .map(|o| CandidateOpponent {
                name: o.name.clone(),
                hp: o.hp,
                prob_pct: prob,
                threat_tag: o.threat_tag.clone(),
                has_diver: o.has_diver,
                behavior_tags: o.behavior_tags.clone(),
                counter_strategy: o.counter_strategy.clone(),
            })
            .collect();

        let has_diver_in_pool = candidates.iter().any(|c| c.has_diver);

        let hud_headline = if alive_total == 2 {
            format!("决赛 1v1 锁定唯一对手：{} (100% 必遇)", candidates[0].name)
        } else if self.pool_just_reset {
            format!(
                "玩家淘汰重置匹配池 · 存活 {alive_total} 人 (其余 {} 人皆可能遭遇)",
                candidates.len()
            )
        } else {
            format!(
                "存活 {alive_total} 人 (排除近 {} 轮) → 下轮 {} 人池 (各 ~{prob}%)",
                excluded.len(),
                candidates.len()
            )
        };

        let items_str: Vec<String> = candidates
            .iter()
            .take(4)
            .map(|c| {
                if c.threat_tag.is_empty() {
                    format!("{}({}HP)", c.name, c.hp)
                } else {
                    format!("{}({}HP·{})", c.name, c.hp, c.threat_tag)
                }
            })
            .collect();

        let hud_candidates_line = items_str.join("  /  ");

        let behavior_counter_headline = denial_hold_alerts
            .first()
            .cloned()
            .or_else(|| {
                candidates
                    .iter()
                    .find(|c| !c.counter_strategy.is_empty())
                    .map(|c| format!("针对【{}】: {}", c.name, c.counter_strategy))
            })
            .unwrap_or_default();

        NextOpponentPrediction {
            alive_total,
            excluded_recent: excluded,
            pool_just_reset: self.pool_just_reset,
            candidates,
            has_diver_in_pool,
            hud_headline,
            hud_candidates_line,
            behavior_counter_headline,
            denial_hold_alerts,
            denial_targets,
        }
    }
}
