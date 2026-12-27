use crate::combat_sim::{BoardPowerScore, CombatSimulator};
use crate::economy::EconomyEngine;
use crate::kb::KnowledgeBase;
use crate::matchmaking::MatchmakingTracker;
use crate::self_learner::{CalibratedPowerWeights, SelfLearner};
use crate::state::BoardState;
use crate::vision::VisionPipeline;
use image::DynamicImage;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// 对局视频 / 连续截图序列回放测试与战力自校准报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoReplayReport {
    pub source_path: String,
    pub total_frames_scanned: usize,
    pub valid_hud_frames: usize,
    /// 按时间顺序识别出的完整阶段推进轨迹（如 `["2-1", "2-2", "2-3", ...]`）
    pub stages_trajectory: Vec<String>,
    /// 回放中检出的海克斯强化三选一节点记录 `(阶段, 候选列表)`
    pub detected_augments_log: Vec<(String, Vec<String>)>,
    /// 回放中成功建档并打出客观战力分的对手数
    pub opponents_scored: usize,
    /// 提取并用于梯度校准的真实 PVP 战斗胜负样本数
    pub combat_samples_calibrated: usize,
    /// 本次回放内战前战力分高低预测胜负的命中率 (%)
    pub replay_pred_accuracy_pct: f32,
    pub weights_before: CalibratedPowerWeights,
    pub weights_after: CalibratedPowerWeights,
    pub summary_line: String,
}

pub struct VideoReplayHarness;

impl VideoReplayHarness {
    /// 统一回放入口：自动识别输入路径是【对局录像视频 (.mp4/.mkv/.mov/.avi/.webm)】还是【连续截图帧目录 / 单张截图】
    pub fn run_from_path(
        base_dir: &Path,
        kb: &KnowledgeBase,
        learner: &mut SelfLearner,
        input_path: &Path,
        sample_fps: f32,
    ) -> Result<VideoReplayReport, String> {
        if !input_path.exists() {
            return Err(format!("回放路径不存在: {}", input_path.display()));
        }

        if input_path.is_dir() {
            let frames = Self::collect_sorted_image_files(input_path)?;
            if frames.is_empty() {
                return Err(format!(
                    "目录 {} 中未找到任何图片帧 (.png/.jpg/.jpeg/.bmp/.webp)",
                    input_path.display()
                ));
            }
            let mut rep = Self::replay_frame_files(base_dir, kb, learner, &frames)?;
            rep.source_path = input_path.display().to_string();
            return Ok(rep);
        }

        let ext = input_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp") {
            let mut rep =
                Self::replay_frame_files(base_dir, kb, learner, &[input_path.to_path_buf()])?;
            rep.source_path = input_path.display().to_string();
            return Ok(rep);
        }

        // 视频文件：调用系统 ffmpeg 流式抽帧至临时目录后回放学习，并在结束后自动清理临时文件
        let fps = sample_fps.clamp(0.2, 4.0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let tmp_dir = std::env::temp_dir().join(format!("tft_harness_replay_{stamp}"));
        fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时抽帧目录失败: {e}"))?;

        let out_pattern = tmp_dir.join("frame_%05d.jpg");
        let status = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                &input_path.to_string_lossy(),
                "-vf",
                &format!("fps={fps:.2}"),
                "-q:v",
                "3",
                &out_pattern.to_string_lossy(),
            ])
            .status()
            .map_err(|e| {
                let _ = fs::remove_dir_all(&tmp_dir);
                format!(
                    "调用系统 ffmpeg 抽帧失败 ({e})：请确认已安装 ffmpeg 并加入 PATH，或直接传入连续截图文件夹路径"
                )
            })?;

        if !status.success() {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(format!("ffmpeg 抽帧返回非零状态码: {status}"));
        }

        let frames_res = Self::collect_sorted_image_files(&tmp_dir);
        let replay_res = match frames_res {
            Ok(files) if !files.is_empty() => {
                Self::replay_frame_files(base_dir, kb, learner, &files)
            }
            Ok(_) => Err("视频抽帧完成但未产出有效画面帧".to_string()),
            Err(e) => Err(e),
        };
        let _ = fs::remove_dir_all(&tmp_dir);

        let mut rep = replay_res?;
        rep.source_path = input_path.display().to_string();
        Ok(rep)
    }

    pub fn collect_sorted_image_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("读取目录失败: {e}"))?;
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "png" | "jpg" | "jpeg" | "bmp" | "webp"
                            )
                        })
            })
            .collect();
        files.sort();
        Ok(files)
    }

    pub fn replay_frame_files(
        base_dir: &Path,
        kb: &KnowledgeBase,
        learner: &mut SelfLearner,
        frame_paths: &[PathBuf],
    ) -> Result<VideoReplayReport, String> {
        let mut images = Vec::with_capacity(frame_paths.len());
        for p in frame_paths {
            if let Ok(im) = image::open(p) {
                images.push(im);
            }
        }
        if images.is_empty() {
            return Err("无法解码任何输入图像帧".into());
        }
        Ok(Self::replay_images_and_learn(base_dir, kb, learner, &images))
    }

    /// 100% 复用实机同源 `VisionPipeline` 逐帧回放图像序列：
    /// 检验阶段推进与海克斯识别轨迹，并从跨回合真实掉血胜负差中自动校准当前赛季战力评分权重
    pub fn replay_images_and_learn(
        base_dir: &Path,
        kb: &KnowledgeBase,
        learner: &mut SelfLearner,
        frames: &[DynamicImage],
    ) -> VideoReplayReport {
        let weights_before = learner.power_weights();
        let mut rolling_board = BoardState::default();
        let mut tracker = MatchmakingTracker::default();

        let mut valid_hud_frames = 0usize;
        let mut stages_trajectory: Vec<String> = Vec::new();
        let mut detected_augments_log: Vec<(String, Vec<String>)> = Vec::new();
        let mut last_aug_sig = String::new();

        // 记录当前小回合战前快照：(阶段, 战前HP, 我方战力拆解, 对手或基准战力拆解)
        let mut pending_round_snapshot: Option<(String, i32, BoardPowerScore, BoardPowerScore)> =
            None;
        let mut combat_samples = 0usize;
        let mut correct_preds = 0usize;

        for img in frames {
            let ext = VisionPipeline::extract_main_board(base_dir, kb, img, &mut rolling_board);
            if ext.is_game_over_screen {
                rolling_board = BoardState::default();
                tracker.reset_for_new_match();
                pending_round_snapshot = None;
                continue;
            }
            if !ext.is_valid_in_game_hud {
                continue;
            }
            valid_hud_frames += 1;
            rolling_board.record_current_stage_hp();

            tracker.update_from_vision(
                &ext.sidebar_players,
                ext.current_fought_opponent.as_deref(),
            );
            if !ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty() {
                tracker.upsert_opponent_observation(
                    kb,
                    ext.current_fought_opponent.as_deref(),
                    &rolling_board.stage,
                    &ext.pvp_enemy_units,
                    &ext.pvp_enemy_counts,
                    true,
                );
            }

            if !ext.detected_augment_choices.is_empty() {
                let sig = ext.detected_augment_choices.join("|");
                if sig != last_aug_sig {
                    last_aug_sig = sig;
                    detected_augments_log.push((
                        rolling_board.stage.clone(),
                        ext.detected_augment_choices.clone(),
                    ));
                }
            }

            let cur_stage = rolling_board.stage.clone();
            if !cur_stage.is_empty()
                && cur_stage != "1-1"
                && stages_trajectory.last() != Some(&cur_stage)
            {
                // 若上一回合为 PVP 战斗回合，根据进入新回合时的真实 ΔHP 判定上一场胜负并校准战力权重！
                if let Some((prev_st, prev_hp, prev_ally_p, prev_enemy_p)) =
                    pending_round_snapshot.take()
                    && !EconomyEngine::is_pve_stage(&prev_st)
                    && rolling_board.hp <= prev_hp
                {
                    let hp_delta = rolling_board.hp - prev_hp;
                    let actual_won = hp_delta >= 0;
                    let pred_win = learner.calibrate_from_combat_outcome(
                        base_dir,
                        &prev_ally_p,
                        &prev_enemy_p,
                        actual_won,
                        hp_delta,
                    );
                    combat_samples += 1;
                    if (pred_win >= 0.5) == actual_won {
                        correct_preds += 1;
                    }
                    tracker.refresh_power_scores(kb, &learner.power_weights());
                }
                stages_trajectory.push(cur_stage.clone());
            }

            // 刷新当前回合最新的敌我战力快照，等待下一回合结算扣血验证
            if !cur_stage.is_empty() && cur_stage != "1-1" {
                let cur_w = learner.power_weights();
                let ally_p = CombatSimulator::score_ally_board(kb, &rolling_board, &cur_w);
                let enemy_p = if !ext.pvp_enemy_units.is_empty() || !ext.pvp_enemy_counts.is_empty()
                {
                    CombatSimulator::score_units_or_counts(
                        kb,
                        &ext.pvp_enemy_units,
                        &ext.pvp_enemy_counts,
                        &cur_w,
                    )
                } else if let Some(fought_name) = &ext.current_fought_opponent
                    && let Some(opp) = tracker.opponents.iter().find(|o| &o.name == fought_name)
                    && (!opp.units.is_empty() || !opp.held_unit_counts.is_empty())
                {
                    CombatSimulator::score_units_or_counts(
                        kb,
                        &opp.units,
                        &opp.held_unit_counts,
                        &cur_w,
                    )
                } else {
                    let base_total = CombatSimulator::stage_baseline_power(
                        kb,
                        &cur_stage,
                        rolling_board.level,
                        &cur_w,
                    );
                    BoardPowerScore {
                        total_score: base_total,
                        normalized_cap_score: (base_total / 1.15).clamp(10.0, 100.0),
                        unit_power: base_total * 0.68,
                        item_power: base_total * 0.17,
                        trait_power: base_total * 0.15,
                        ehp_component: base_total * 0.34,
                        dps_component: base_total * 0.34,
                        two_star_ratio: 0.35,
                        three_star_ratio: 0.0,
                    }
                };
                let hp_anchor = pending_round_snapshot
                    .as_ref()
                    .filter(|(st, _, _, _)| st == &cur_stage)
                    .map(|(_, h, _, _)| *h)
                    .unwrap_or(rolling_board.hp);
                pending_round_snapshot = Some((cur_stage, hp_anchor, ally_p, enemy_p));
            }
        }

        let weights_after = learner.power_weights();
        let opponents_scored = tracker
            .opponents
            .iter()
            .filter(|o| o.power_score > 1.0)
            .count();
        let replay_acc = if combat_samples > 0 {
            ((correct_preds as f32 / combat_samples as f32) * 1000.0).round() / 10.0
        } else {
            weights_after.win_pred_accuracy
        };
        let stage_chain = if stages_trajectory.is_empty() {
            "未检出阶段推进".to_string()
        } else if stages_trajectory.len() <= 8 {
            stages_trajectory.join("→")
        } else {
            format!(
                "{}→…→{}(共{}阶段)",
                stages_trajectory[0],
                stages_trajectory.last().unwrap(),
                stages_trajectory.len()
            )
        };
        let summary_line = format!(
            "🎬 回放完成：扫描 {}/{} 有效帧 | 阶段轨迹 [{}] | 检出海克斯 {} 次 | 对手打分 {} 家 | 校准战斗 {} 场 (胜负预测命中 {:.1}%)",
            valid_hud_frames,
            frames.len(),
            stage_chain,
            detected_augments_log.len(),
            opponents_scored,
            combat_samples,
            replay_acc
        );

        VideoReplayReport {
            source_path: "in_memory_frames".to_string(),
            total_frames_scanned: frames.len(),
            valid_hud_frames,
            stages_trajectory,
            detected_augments_log,
            opponents_scored,
            combat_samples_calibrated: combat_samples,
            replay_pred_accuracy_pct: replay_acc,
            weights_before,
            weights_after,
            summary_line,
        }
    }
}
