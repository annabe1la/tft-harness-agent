use crate::combat_sim::{BoardPowerScore, CombatMatchupReport};
use crate::state::BoardState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// 零硬编码赛季战力评分自校准权重（物理初值全为 1.0，支持从实战/视频回放胜负差中通过逻辑斯谛梯度在线收敛）
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CalibratedPowerWeights {
    pub ehp_weight: f32,
    pub dps_weight: f32,
    pub two_star_mult: f32,
    pub three_star_mult: f32,
    pub item_mult: f32,
    pub trait_tier_mult: f32,
    #[serde(default)]
    pub samples_calibrated: u32,
    #[serde(default)]
    pub win_pred_accuracy: f32,
}

impl Default for CalibratedPowerWeights {
    fn default() -> Self {
        Self {
            ehp_weight: 1.0,
            dps_weight: 1.0,
            two_star_mult: 1.0,
            three_star_mult: 1.0,
            item_mult: 1.0,
            trait_tier_mult: 1.0,
            samples_calibrated: 0,
            win_pred_accuracy: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnSnapshot {
    pub stage: String,
    pub hp: i32,
    pub gold: i32,
    pub level: u8,
    pub predicted_win_pct: f32,
    pub recommended_deck_id: String,
    pub recommended_deck_name: String,
    pub had_penetration: bool,
    pub enemy_had_diver: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistentLearningStore {
    pub autonomous_evolutions_count: u32,
    pub matches_observed: u32,
    pub deck_weight_offsets: BTreeMap<String, f32>,
    pub learned_lessons: Vec<String>,
    pub last_evolution_log: String,
    #[serde(default)]
    pub power_weights: CalibratedPowerWeights,
}

pub struct SelfLearner {
    pub store: PersistentLearningStore,
    pub season_id: String,
    pub current_match_turns: Vec<TurnSnapshot>,
    pub pending_surprises: Vec<String>,
}

impl SelfLearner {
    #[cfg(test)]
    pub fn load(base_dir: &Path) -> Self {
        Self::load_for_season(base_dir, "2026.S19")
    }

    pub fn load_for_season(base_dir: &Path, season_id: &str) -> Self {
        let p = Self::store_path(base_dir, season_id);
        let fallback_p = base_dir.join("data").join("static").join("self_learning_state.json");
        let mut store: PersistentLearningStore = fs::read_to_string(&p)
            .or_else(|_| fs::read_to_string(&fallback_p))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if let Ok(pw_raw) = fs::read_to_string(Self::weights_path(base_dir, season_id))
            && let Ok(pw) = serde_json::from_str::<CalibratedPowerWeights>(&pw_raw)
        {
            store.power_weights = pw;
        }
        Self {
            store,
            season_id: season_id.to_string(),
            current_match_turns: Vec::new(),
            pending_surprises: Vec::new(),
        }
    }

    fn store_path(base_dir: &Path, season_id: &str) -> std::path::PathBuf {
        let season_static = base_dir.join("data").join("seasons").join(season_id).join("static");
        if season_static.exists() {
            season_static.join("self_learning_state.json")
        } else {
            base_dir.join("data").join("static").join("self_learning_state.json")
        }
    }

    fn weights_path(base_dir: &Path, season_id: &str) -> std::path::PathBuf {
        let season_static = base_dir.join("data").join("seasons").join(season_id).join("static");
        if season_static.exists() {
            season_static.join("power_weights.json")
        } else {
            base_dir.join("data").join("static").join("power_weights.json")
        }
    }

    fn save_store(&self, base_dir: &Path) {
        let p = Self::store_path(base_dir, &self.season_id);
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&p, serde_json::to_string_pretty(&self.store).unwrap_or_default());
        let wp = Self::weights_path(base_dir, &self.season_id);
        if let Some(parent) = wp.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(
            &wp,
            serde_json::to_string_pretty(&self.store.power_weights).unwrap_or_default(),
        );
    }

    pub fn power_weights(&self) -> CalibratedPowerWeights {
        self.store.power_weights
    }

    /// 零硬编码 Bradley-Terry / 逻辑斯谛梯度在线校准：
    /// 利用实战或对局视频回放中每场战斗「战前敌我客观战力拆解 vs 战后真实掉血胜负」自动微调当前赛季战力权重
    pub fn calibrate_from_combat_outcome(
        &mut self,
        base_dir: &Path,
        ally: &BoardPowerScore,
        enemy: &BoardPowerScore,
        actual_won: bool,
        hp_delta: i32,
    ) -> f32 {
        let score_diff = ally.total_score - enemy.total_score;
        let pred_win = 1.0 / (1.0 + (-score_diff / 22.0).exp());
        let target = if actual_won || hp_delta >= 0 { 1.0f32 } else { 0.0f32 };
        let err = target - pred_win;
        let pred_correct = (pred_win >= 0.5) == (target >= 0.5);

        let scale = ally.total_score.max(enemy.total_score).max(20.0);
        let severity = 1.0 + ((hp_delta.abs() as f32) / 15.0).min(1.0);
        let lr = 0.045 * severity;

        let pw = &mut self.store.power_weights;
        pw.ehp_weight = (pw.ehp_weight + lr * err * ((ally.ehp_component - enemy.ehp_component) / scale))
            .clamp(0.55, 1.95);
        pw.dps_weight = (pw.dps_weight + lr * err * ((ally.dps_component - enemy.dps_component) / scale))
            .clamp(0.55, 1.95);
        pw.item_mult = (pw.item_mult + lr * err * ((ally.item_power - enemy.item_power) / scale))
            .clamp(0.55, 1.95);
        pw.trait_tier_mult = (pw.trait_tier_mult
            + lr * err * ((ally.trait_power - enemy.trait_power) / scale))
            .clamp(0.55, 1.95);
        pw.two_star_mult = (pw.two_star_mult
            + lr * 0.8 * err * (ally.two_star_ratio - enemy.two_star_ratio))
            .clamp(0.55, 1.95);
        pw.three_star_mult = (pw.three_star_mult
            + lr * 0.9 * err * (ally.three_star_ratio - enemy.three_star_ratio))
            .clamp(0.55, 2.20);

        let prev_n = pw.samples_calibrated;
        pw.samples_calibrated = prev_n.saturating_add(1);
        let hit_val = if pred_correct { 100.0 } else { 0.0 };
        pw.win_pred_accuracy = if prev_n == 0 {
            hit_val
        } else {
            let alpha = (1.0 / (pw.samples_calibrated.min(50) as f32)).max(0.04);
            ((pw.win_pred_accuracy * (1.0 - alpha) + hit_val * alpha) * 10.0).round() / 10.0
        };

        self.save_store(base_dir);
        pred_win
    }

    /// 记录本局观测到的关键对手行为模式（如分段流行 4-1 激进抢池、高频换位抓角），在跨局进化时写入策略卡
    pub fn record_opponent_behavior_lesson(&mut self, lesson: String) {
        if !lesson.trim().is_empty() && !self.pending_surprises.contains(&lesson) {
            self.pending_surprises.push(lesson);
        }
    }

    /// 每次抓屏分析时静默调用：检测是否跨局轮换，或对比跨回合真实掉血偏差 ΔHP 自主捕捉反思样本
    pub fn observe_turn(
        &mut self,
        base_dir: &Path,
        board: &BoardState,
        matchup: &CombatMatchupReport,
        top_deck_id: &str,
        top_deck_name: &str,
    ) -> Option<String> {
        let mut evolution_notice = None;

        // 1. 自动识别玩家是否已进入新一局 (血量回升 >= 20 或阶段从 4+/5+/6+ 回到 1-/2-)
        if let Some(prev) = self.current_match_turns.last() {
            let prev_major = stage_major(&prev.stage);
            let cur_major = stage_major(&board.stage);
            let is_new_match = (board.hp >= prev.hp + 20) || (prev_major >= 4 && cur_major <= 2);
            if is_new_match {
                evolution_notice = self.finalize_match_and_evolve(base_dir);
            }
        }

        // 2. 在同一局内，若阶段发生推进，对比真实掉血 ΔHP 与上一次推演胜率！
        if let Some(prev) = self.current_match_turns.last()
            && prev.stage != board.stage
        {
            let delta_hp = board.hp - prev.hp;

            // 客观翻车信号：上回合推演胜率 >= 64% (乐观判断稳血)，但实际大幅掉血 ΔHP <= -14！
            if prev.predicted_win_pct >= 64.0 && delta_hp <= -14 {
                let lesson = if !prev.had_penetration {
                    format!(
                        "实战偏差复盘({}→{}, ΔHP {}): 无破甲/减魔抗(轻语/薄暮/离子)时纸面战力虚高被反杀，中期锁血必须优先做穿透装",
                        prev.stage, board.stage, delta_hp
                    )
                } else if prev.enemy_had_diver {
                    format!(
                        "实战偏差复盘({}→{}, ΔHP {}): 遭遇切后排突进体系发生高胜率翻车，见切后排单位必须沉底包夹或换边放诱饵",
                        prev.stage, board.stage, delta_hp
                    )
                } else if prev.gold >= 50 {
                    format!(
                        "实战偏差复盘({}→{}, ΔHP {}): 抱50G利息未及时提二星前排质量导致中期连败大掉血，4阶段容错偏低时应果断D至30G锁血",
                        prev.stage, board.stage, delta_hp
                    )
                } else {
                    format!(
                        "实战偏差复盘({}→{}, ΔHP {}): 【{}】过渡期战力断档，需在Lv.7/Lv.8提前补强前排二星坦度",
                        prev.stage, board.stage, delta_hp, prev.recommended_deck_name
                    )
                };
                self.pending_surprises.push(lesson);

                // 对在当前分段环境中锁血翻车的棋谱施加温和负反馈降权
                if !prev.recommended_deck_id.is_empty() {
                    let entry = self
                        .store
                        .deck_weight_offsets
                        .entry(prev.recommended_deck_id.clone())
                        .or_insert(0.0);
                    *entry = (*entry - 3.5).clamp(-18.0, 15.0);
                }
            } else if stage_major(&board.stage) >= 4 && delta_hp >= -3 && !prev.recommended_deck_id.is_empty() {
                // 正反馈强化：4 阶段以后稳定锁血 (几乎不掉血)，微调加权该路线
                let entry = self
                    .store
                    .deck_weight_offsets
                    .entry(prev.recommended_deck_id.clone())
                    .or_insert(0.0);
                *entry = (*entry + 1.5).clamp(-18.0, 15.0);
            }
        }

        let had_pen = matchup.ally_stats.has_sunder || matchup.ally_stats.has_shred;
        self.current_match_turns.push(TurnSnapshot {
            stage: board.stage.clone(),
            hp: board.hp,
            gold: board.gold,
            level: board.level,
            predicted_win_pct: matchup.win_probability_pct,
            recommended_deck_id: top_deck_id.to_string(),
            recommended_deck_name: top_deck_name.to_string(),
            had_penetration: had_pen,
            enemy_had_diver: matchup.enemy_stats.has_backline_diver,
        });

        evolution_notice
    }

    /// 对局结束或重置时静默执行 Harness² Propose -> Probe -> Compose，无需用户任何手动输入
    pub fn finalize_match_and_evolve(&mut self, base_dir: &Path) -> Option<String> {
        if self.current_match_turns.is_empty() && self.pending_surprises.is_empty() {
            return None;
        }
        self.store.matches_observed += 1;
        self.current_match_turns.clear();

        if self.pending_surprises.is_empty() {
            self.save_store(base_dir);
            return None;
        }

        let mut added = 0usize;
        for s in self.pending_surprises.drain(..) {
            // Probe 安全护栏校验：绝不允许任何违背卡池9张生死线或7费解锁底线的坏经验入库
            let forbidden = ["无视死卡", "忽略对手持有", "未解锁也能刷"];
            if forbidden.iter().any(|bad| s.contains(bad)) {
                continue;
            }
            if !self.store.learned_lessons.contains(&s) {
                self.store.learned_lessons.push(s);
                added += 1;
            }
        }

        // 滚动保留最近 8 条最高价值的自主学习经验，严控 Prompt Context 长度
        if self.store.learned_lessons.len() > 8 {
            let excess = self.store.learned_lessons.len() - 8;
            self.store.learned_lessons.drain(0..excess);
        }

        if added > 0 {
            self.store.autonomous_evolutions_count += 1;
            self.write_auto_learned_skill(base_dir);
            let summary = format!(
                "Harness² 已从上一局掉血偏差中自主进化(累计第{}次，新增{}条实战修正经验)",
                self.store.autonomous_evolutions_count, added
            );
            self.store.last_evolution_log = summary.clone();
            self.save_store(base_dir);
            return Some(summary);
        }

        self.save_store(base_dir);
        None
    }

    fn write_auto_learned_skill(&self, base_dir: &Path) {
        let skills_dir = base_dir.join("harness").join("skills");
        let _ = fs::create_dir_all(&skills_dir);
        let mut md = format!(
            "---\ntags: [\"always\"]\ntitle: \"对局真实掉血反馈自主学习经验库 (进化代数 v{})\"\nversion: \"auto_{}\"\n---\n",
            self.store.autonomous_evolutions_count, self.store.autonomous_evolutions_count
        );
        for lesson in &self.store.learned_lessons {
            md.push_str(&format!("- {lesson}\n"));
        }
        let _ = fs::write(skills_dir.join("auto_self_learned.md"), md);
    }
}

fn stage_major(stage: &str) -> u32 {
    stage.chars().next().and_then(|c| c.to_digit(10)).unwrap_or(2)
}
