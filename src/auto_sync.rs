use crate::config::{build_proxied_client, normalize_blitz_rank};
use crate::kb::{ChampionData, KnowledgeBase, OpggMetaDeck, OpggUnitBuild, TraitData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AutoSyncReport {
    pub last_synced_epoch: u64,
    #[serde(default)]
    pub last_opgg_synced_epoch: u64,
    #[serde(default)]
    pub last_blitz_synced_epoch: u64,
    pub synced_season_id: String,
    pub cn_patch_version: String,
    pub stat_diffs_detected: Vec<String>,
    #[serde(default)]
    pub trait_diffs_detected: Vec<String>,
    pub opgg_decks_synced: usize,
    pub opgg_sample_size: u64,
    #[serde(default)]
    pub blitz_decks_synced: usize,
    #[serde(default)]
    pub blitz_sample_size: u64,
    pub status_summary: String,
}

pub struct AutoSyncEngine;

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl AutoSyncEngine {
    /// 独立操作 1：仅针对用户当前选中的大版本（target_season_id）同步/刷新该版本的弈子、羁绊、装备、符文与缺失头像贴图
    pub fn sync_season_champions_only(
        base_dir: &Path,
        target_season_id: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let old_kb = KnowledgeBase::load_season(base_dir, target_season_id);
        let old_champs = old_kb.champions.clone();
        let old_traits = old_kb.traits.clone();

        let (locked_sid, gtimg_note) =
            KnowledgeBase::sync_season_champions_for(base_dir, target_season_id)?;

        let new_kb = KnowledgeBase::load_season(base_dir, &locked_sid);
        let season_static_dir = KnowledgeBase::season_dir(base_dir, &new_kb.season_id).join("static");
        let _ = fs::create_dir_all(&season_static_dir);
        let diff_file = season_static_dir.join("auto_patch_diff.json");

        let prev_rep: AutoSyncReport = fs::read_to_string(&diff_file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();

        let mut stat_diffs = if !old_champs.is_empty() && old_kb.season_id == new_kb.season_id {
            Self::diff_champion_stats(&old_champs, &new_kb.champions)
        } else {
            vec![format!(
                "★ 已完成大版本【{} · {}】全套 {} 名弈子与头像特征建档",
                new_kb.season_id,
                new_kb.season_rules.season_name,
                new_kb.champions.len()
            )]
        };
        let mut trait_diffs = if !old_traits.is_empty() && old_kb.season_id == new_kb.season_id {
            Self::diff_traits(&old_traits, &new_kb.traits)
        } else {
            Vec::new()
        };

        if stat_diffs.is_empty() && trait_diffs.is_empty() {
            stat_diffs = prev_rep.stat_diffs_detected;
            trait_diffs = prev_rep.trait_diffs_detected;
        }

        Self::write_auto_meta_skill(
            base_dir,
            &new_kb.season_id,
            &new_kb.version,
            &stat_diffs,
            &trait_diffs,
            &new_kb.opgg_decks,
        );

        let now = now_epoch_secs();
        let opgg_sample = new_kb
            .opgg_decks
            .first()
            .map(|d| d.total_matches)
            .unwrap_or(prev_rep.opgg_sample_size);

        let report = AutoSyncReport {
            last_synced_epoch: now,
            last_opgg_synced_epoch: prev_rep.last_opgg_synced_epoch,
            last_blitz_synced_epoch: prev_rep.last_blitz_synced_epoch,
            synced_season_id: new_kb.season_id.clone(),
            cn_patch_version: new_kb.version.clone(),
            stat_diffs_detected: stat_diffs.clone(),
            trait_diffs_detected: trait_diffs.clone(),
            opgg_decks_synced: new_kb.opgg_raw_decks.len(),
            opgg_sample_size: opgg_sample,
            blitz_decks_synced: new_kb.blitz_raw_decks.len(),
            blitz_sample_size: prev_rep.blitz_sample_size,
            status_summary: format!(
                "{gtimg_note} · 数值变动 {} 项 / 羁绊变动 {} 项",
                stat_diffs.len(),
                trait_diffs.len()
            ),
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());
        Ok((new_kb, report))
    }

    /// 独立操作 2：实时从 OP.GG MCP 接口拉取最新高分段推荐阵容（支持走独立代理，带跨大版本棋子匹配保护）
    pub fn sync_opgg_decks_realtime(
        base_dir: &Path,
        current_season_id: &str,
        proxy_url: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let mut cur_kb = KnowledgeBase::load_season(base_dir, current_season_id);
        // 用主赛季 S19 词典做英文英雄/装备翻译兜底，确保即使当前切在其他版本也能准确译出中文名以做匹配率检验
        let main_kb = if cur_kb.season_id == "2026.S19" || !cur_kb.champions.is_empty() {
            cur_kb.clone()
        } else {
            KnowledgeBase::load_season(base_dir, "2026.S19")
        };

        let decks = Self::fetch_opgg_meta_decks(&main_kb, proxy_url)?;
        if decks.is_empty() {
            return Err("OP.GG 实时接口返回了空的阵容列表".into());
        }

        let sample = decks.first().map(|d| d.total_matches).unwrap_or(0);
        let raw_count = decks.len();

        // 始终保鲜写入主排位赛季 2026.S19 的 opgg_meta.json
        let pretty_all = serde_json::to_string_pretty(&decks).unwrap_or_default();
        let s19_static = KnowledgeBase::season_dir(base_dir, "2026.S19").join("static");
        let _ = fs::create_dir_all(&s19_static);
        let _ = fs::write(s19_static.join("opgg_meta.json"), &pretty_all);
        let _ = fs::write(base_dir.join("data").join("static").join("opgg_meta.json"), &pretty_all);

        // 检验拉取到的 OP.GG 阵容与当前选中大版本棋子库的兼容度
        let (total_u, matched_u) = if cur_kb.champions.is_empty() {
            (0usize, 0usize)
        } else {
            let mut tot = 0usize;
            let mut hit = 0usize;
            for dk in &decks {
                for u in &dk.final_units {
                    tot += 1;
                    if cur_kb.get_champion(&u.name).is_some() {
                        hit += 1;
                    }
                }
            }
            (tot, hit)
        };

        let season_static_dir = KnowledgeBase::season_dir(base_dir, &cur_kb.season_id).join("static");
        let _ = fs::create_dir_all(&season_static_dir);
        let diff_file = season_static_dir.join("auto_patch_diff.json");
        let prev_rep: AutoSyncReport = fs::read_to_string(&diff_file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();

        let now = now_epoch_secs();
        let is_compatible = cur_kb.season_id == "2026.S19"
            || (total_u > 0 && (matched_u as f32 / total_u as f32) >= 0.45);

        let summary = if is_compatible {
            // 若当前版本在本地有轻微棋子过滤（如 Revival.Standard 过滤 7 费），仅保留所有核心棋子均存在于本版本的兼容阵容
            let filtered: Vec<OpggMetaDeck> = if cur_kb.season_id == "2026.S19" {
                decks
            } else {
                decks
                    .into_iter()
                    .filter(|dk| {
                        dk.final_units
                            .iter()
                            .filter(|u| u.is_core)
                            .all(|u| cur_kb.get_champion(&u.name).is_some())
                    })
                    .collect()
            };
            let _ = fs::write(
                season_static_dir.join("opgg_meta.json"),
                serde_json::to_string_pretty(&filtered).unwrap_or_default(),
            );
            cur_kb.opgg_raw_decks = filtered;
            cur_kb.opgg_decks = KnowledgeBase::merge_opgg_and_blitz_decks(
                &cur_kb.opgg_raw_decks,
                &cur_kb.blitz_raw_decks,
            );
            format!(
                "OP.GG 实时同步成功 · 当前版本【{}】OP.GG {} 套 / 双擎融合共 {} 套 (OP.GG 样本 {:.1} 万场)",
                cur_kb.season_id,
                cur_kb.opgg_raw_decks.len(),
                cur_kb.opgg_decks.len(),
                (sample as f64) / 10000.0
            )
        } else {
            format!(
                "OP.GG 实时接口连通成功（已刷新主排位赛季 S19 最新 {raw_count} 套阵容）；当前版本【{} · {}】为返场/历史版本，实战将按本版本真实棋子数值动态推演",
                cur_kb.season_id, cur_kb.season_rules.season_name
            )
        };

        Self::write_auto_meta_skill(
            base_dir,
            &cur_kb.season_id,
            &cur_kb.version,
            &prev_rep.stat_diffs_detected,
            &prev_rep.trait_diffs_detected,
            &cur_kb.opgg_decks,
        );

        let report = AutoSyncReport {
            last_synced_epoch: if prev_rep.last_synced_epoch > 0 {
                prev_rep.last_synced_epoch
            } else {
                now
            },
            last_opgg_synced_epoch: now,
            last_blitz_synced_epoch: prev_rep.last_blitz_synced_epoch,
            synced_season_id: cur_kb.season_id.clone(),
            cn_patch_version: cur_kb.version.clone(),
            stat_diffs_detected: prev_rep.stat_diffs_detected,
            trait_diffs_detected: prev_rep.trait_diffs_detected,
            opgg_decks_synced: cur_kb.opgg_raw_decks.len(),
            opgg_sample_size: sample,
            blitz_decks_synced: cur_kb.blitz_raw_decks.len(),
            blitz_sample_size: prev_rep.blitz_sample_size,
            status_summary: summary,
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());

        Ok((cur_kb, report))
    }

    /// 独立操作 2B：实时从 Blitz.gg 统计接口拉取全量聚类阵容（默认 PLATINUM+，涵盖 45~50 套细分/赌狗/英雄专属强化阵）并与 OP.GG 自动融合
    pub fn sync_blitz_decks_realtime(
        base_dir: &Path,
        current_season_id: &str,
        rank_filter: &str,
        proxy_url: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let norm_rank = normalize_blitz_rank(rank_filter);
        let mut cur_kb = KnowledgeBase::load_season(base_dir, current_season_id);
        let main_kb = if cur_kb.season_id == "2026.S19" || !cur_kb.champions.is_empty() {
            cur_kb.clone()
        } else {
            KnowledgeBase::load_season(base_dir, "2026.S19")
        };

        let (blitz_decks, blitz_patch) = Self::fetch_blitz_meta_decks(&main_kb, norm_rank, proxy_url)?;
        if blitz_decks.is_empty() {
            return Err("Blitz.gg 实时接口返回了空的阵容列表".into());
        }

        let blitz_total_games: u64 = blitz_decks.iter().map(|d| d.total_matches).sum();
        let raw_count = blitz_decks.len();

        let pretty_all = serde_json::to_string_pretty(&blitz_decks).unwrap_or_default();
        let s19_static = KnowledgeBase::season_dir(base_dir, "2026.S19").join("static");
        let _ = fs::create_dir_all(&s19_static);
        let _ = fs::write(s19_static.join("blitz_meta.json"), &pretty_all);
        let _ = fs::write(base_dir.join("data").join("static").join("blitz_meta.json"), &pretty_all);

        let (total_u, matched_u) = if cur_kb.champions.is_empty() {
            (0usize, 0usize)
        } else {
            let mut tot = 0usize;
            let mut hit = 0usize;
            for dk in &blitz_decks {
                for u in &dk.final_units {
                    tot += 1;
                    if cur_kb.get_champion(&u.name).is_some() {
                        hit += 1;
                    }
                }
            }
            (tot, hit)
        };

        let season_static_dir = KnowledgeBase::season_dir(base_dir, &cur_kb.season_id).join("static");
        let _ = fs::create_dir_all(&season_static_dir);
        let diff_file = season_static_dir.join("auto_patch_diff.json");
        let prev_rep: AutoSyncReport = fs::read_to_string(&diff_file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();

        let now = now_epoch_secs();
        let is_compatible = cur_kb.season_id == "2026.S19"
            || (total_u > 0 && (matched_u as f32 / total_u as f32) >= 0.45);

        let summary = if is_compatible {
            let filtered: Vec<OpggMetaDeck> = if cur_kb.season_id == "2026.S19" {
                blitz_decks
            } else {
                blitz_decks
                    .into_iter()
                    .filter(|dk| {
                        dk.final_units
                            .iter()
                            .filter(|u| u.is_core)
                            .all(|u| cur_kb.get_champion(&u.name).is_some())
                    })
                    .collect()
            };
            let _ = fs::write(
                season_static_dir.join("blitz_meta.json"),
                serde_json::to_string_pretty(&filtered).unwrap_or_default(),
            );
            cur_kb.blitz_raw_decks = filtered;
            cur_kb.opgg_decks = KnowledgeBase::merge_opgg_and_blitz_decks(
                &cur_kb.opgg_raw_decks,
                &cur_kb.blitz_raw_decks,
            );
            let dual_cnt = cur_kb
                .opgg_decks
                .iter()
                .filter(|d| d.source == "OP.GG+Blitz")
                .count();
            format!(
                "Blitz.gg ({norm_rank} · 补丁 {blitz_patch}) 同步成功 · Blitz {} 套 + OP.GG {} 套 ➔ 双擎融合 {} 套 (双源同核认证 {dual_cnt} 套)",
                cur_kb.blitz_raw_decks.len(),
                cur_kb.opgg_raw_decks.len(),
                cur_kb.opgg_decks.len()
            )
        } else {
            format!(
                "Blitz.gg 接口连通成功（已刷新主赛季 S19 最新 {raw_count} 套阵容）；当前版本【{}】为返场/历史版本，按本版本真实棋子动态推演",
                cur_kb.season_id
            )
        };

        Self::write_auto_meta_skill(
            base_dir,
            &cur_kb.season_id,
            &cur_kb.version,
            &prev_rep.stat_diffs_detected,
            &prev_rep.trait_diffs_detected,
            &cur_kb.opgg_decks,
        );

        let report = AutoSyncReport {
            last_synced_epoch: if prev_rep.last_synced_epoch > 0 {
                prev_rep.last_synced_epoch
            } else {
                now
            },
            last_opgg_synced_epoch: prev_rep.last_opgg_synced_epoch,
            last_blitz_synced_epoch: now,
            synced_season_id: cur_kb.season_id.clone(),
            cn_patch_version: cur_kb.version.clone(),
            stat_diffs_detected: prev_rep.stat_diffs_detected,
            trait_diffs_detected: prev_rep.trait_diffs_detected,
            opgg_decks_synced: cur_kb.opgg_raw_decks.len(),
            opgg_sample_size: prev_rep.opgg_sample_size,
            blitz_decks_synced: cur_kb.blitz_raw_decks.len(),
            blitz_sample_size: blitz_total_games,
            status_summary: summary,
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());

        Ok((cur_kb, report))
    }

    /// 独立操作 2C：一键同步 OP.GG + Blitz.gg 双擎阵容库并完成同核交叉融合
    pub fn sync_all_meta_decks_realtime(
        base_dir: &Path,
        current_season_id: &str,
        blitz_rank_filter: &str,
        proxy_url: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let opgg_res = Self::sync_opgg_decks_realtime(base_dir, current_season_id, proxy_url);
        let blitz_res =
            Self::sync_blitz_decks_realtime(base_dir, current_season_id, blitz_rank_filter, proxy_url);

        match (opgg_res, blitz_res) {
            (Ok(_), Ok((kb, mut rep))) => {
                let dual_cnt = kb
                    .opgg_decks
                    .iter()
                    .filter(|d| d.source == "OP.GG+Blitz")
                    .count();
                rep.status_summary = format!(
                    "🔥 OP.GG + Blitz({}) 双擎同步完成 · OP.GG {} 套 + Blitz {} 套 ➔ 智能融合 {} 套 (双源认证 {dual_cnt} 套)",
                    normalize_blitz_rank(blitz_rank_filter),
                    kb.opgg_raw_decks.len(),
                    kb.blitz_raw_decks.len(),
                    kb.opgg_decks.len()
                );
                Ok((kb, rep))
            }
            (Ok(only_opgg), Err(b_err)) => {
                let (kb, mut rep) = only_opgg;
                rep.status_summary = format!("{} (注: Blitz 接口暂未更新: {b_err})", rep.status_summary);
                Ok((kb, rep))
            }
            (Err(o_err), Ok(only_blitz)) => {
                let (kb, mut rep) = only_blitz;
                rep.status_summary = format!("{} (注: OP.GG 接口暂未更新: {o_err})", rep.status_summary);
                Ok((kb, rep))
            }
            (Err(o_err), Err(b_err)) => Err(format!("双源拉取均失败: OP.GG({o_err}) | Blitz({b_err})")),
        }
    }

    /// 组合全同步（供启动后台静默检查调用：先同步当前大版本棋子，再尝试同步 OP.GG 最新阵容）
    pub fn run_season_sync(
        base_dir: &Path,
        current_season_id: &str,
        proxy_url: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let (mut kb, mut rep) = match Self::sync_season_champions_only(base_dir, current_season_id) {
            Ok(pair) => pair,
            Err(e) => {
                let fallback_kb = KnowledgeBase::load_season(base_dir, current_season_id);
                let r = AutoSyncReport {
                    synced_season_id: fallback_kb.season_id.clone(),
                    cn_patch_version: fallback_kb.version.clone(),
                    opgg_decks_synced: fallback_kb.opgg_decks.len(),
                    status_summary: format!("离线使用本地预存档案 ({e})"),
                    ..Default::default()
                };
                (fallback_kb, r)
            }
        };

        if let Ok((merged_kb, merged_rep)) =
            Self::sync_all_meta_decks_realtime(base_dir, &kb.season_id, "PLATINUM+", proxy_url)
        {
            kb = merged_kb;
            rep.last_opgg_synced_epoch = merged_rep.last_opgg_synced_epoch;
            rep.last_blitz_synced_epoch = merged_rep.last_blitz_synced_epoch;
            rep.opgg_decks_synced = merged_rep.opgg_decks_synced;
            rep.opgg_sample_size = merged_rep.opgg_sample_size;
            rep.blitz_decks_synced = merged_rep.blitz_decks_synced;
            rep.blitz_sample_size = merged_rep.blitz_sample_size;
            rep.status_summary = format!(
                "版本就绪 [{} · 补丁 {}] · 弈子 {} / 羁绊 {} · OP.GG {} 套 + Blitz {} 套 ➔ 双擎融合 {} 套",
                kb.season_id,
                kb.version,
                kb.champions.len(),
                kb.traits.len(),
                rep.opgg_decks_synced,
                rep.blitz_decks_synced,
                kb.opgg_decks.len()
            );
        }

        Ok((kb, rep))
    }

    /// 自动逐字段对比新旧两版棋子面板（护甲、魔抗、2星HP、2星AD、攻速、蓝条）
    pub fn diff_champion_stats(old_list: &[ChampionData], new_list: &[ChampionData]) -> Vec<String> {
        let old_map: BTreeMap<&str, &ChampionData> = old_list.iter().map(|c| (c.name.as_str(), c)).collect();
        let mut diffs = Vec::new();

        for nc in new_list {
            let Some(oc) = old_map.get(nc.name.as_str()) else {
                diffs.push(format!("★ 新增弈子【{}】({}费 | {})", nc.name, nc.cost, nc.traits.join("/")));
                continue;
            };
            let mut changes = Vec::new();
            if (nc.hp_by_star[1] - oc.hp_by_star[1]).abs() >= 1.0 {
                let arrow = if nc.hp_by_star[1] > oc.hp_by_star[1] { "▲" } else { "▼" };
                changes.push(format!("{arrow}2星生命 {:.0}→{:.0}", oc.hp_by_star[1], nc.hp_by_star[1]));
            }
            if (nc.ad_by_star[1] - oc.ad_by_star[1]).abs() >= 0.5 {
                let arrow = if nc.ad_by_star[1] > oc.ad_by_star[1] { "▲" } else { "▼" };
                changes.push(format!("{arrow}2星攻击 {:.0}→{:.0}", oc.ad_by_star[1], nc.ad_by_star[1]));
            }
            if (nc.armor - oc.armor).abs() >= 1.0 {
                let arrow = if nc.armor > oc.armor { "▲" } else { "▼" };
                changes.push(format!("{arrow}护甲 {:.0}→{:.0}", oc.armor, nc.armor));
            }
            if (nc.mr - oc.mr).abs() >= 1.0 {
                let arrow = if nc.mr > oc.mr { "▲" } else { "▼" };
                changes.push(format!("{arrow}魔抗 {:.0}→{:.0}", oc.mr, nc.mr));
            }
            if (nc.attack_speed - oc.attack_speed).abs() >= 0.01 {
                let arrow = if nc.attack_speed > oc.attack_speed { "▲" } else { "▼" };
                changes.push(format!("{arrow}攻速 {:.2}→{:.2}", oc.attack_speed, nc.attack_speed));
            }
            if (nc.max_mana - oc.max_mana).abs() >= 1.0 {
                let arrow = if nc.max_mana < oc.max_mana { "▲" } else { "▼" };
                changes.push(format!("{arrow}最大法力 {:.0}→{:.0}", oc.max_mana, nc.max_mana));
            }
            if nc.traits != oc.traits {
                changes.push(format!("羁绊调整 {}→{}", oc.traits.join("/"), nc.traits.join("/")));
            }
            if !changes.is_empty() {
                diffs.push(format!("【{}】({}费): {}", nc.name, nc.cost, changes.join(", ")));
            }
        }
        diffs
    }

    /// 自动对比新旧两版羁绊库（捕捉季中羁绊新增、移除与层级数值重做）
    pub fn diff_traits(old_traits: &[TraitData], new_traits: &[TraitData]) -> Vec<String> {
        if old_traits.is_empty() || new_traits.is_empty() {
            return Vec::new();
        }
        let old_map: BTreeMap<&str, &TraitData> = old_traits.iter().map(|t| (t.name.as_str(), t)).collect();
        let new_map: BTreeMap<&str, &TraitData> = new_traits.iter().map(|t| (t.name.as_str(), t)).collect();
        let mut diffs = Vec::new();

        for nt in new_traits {
            match old_map.get(nt.name.as_str()) {
                None => diffs.push(format!(
                    "★ 新增羁绊【{}】: {}",
                    nt.name,
                    nt.desc.chars().take(60).collect::<String>()
                )),
                Some(ot) if ot.desc.trim() != nt.desc.trim() && !nt.desc.trim().is_empty() => {
                    diffs.push(format!(
                        "◆ 羁绊机制/数值调整【{}】: {}",
                        nt.name,
                        nt.desc.chars().take(75).collect::<String>()
                    ));
                }
                _ => {}
            }
        }
        for ot in old_traits {
            if !new_map.contains_key(ot.name.as_str()) {
                diffs.push(format!("✖ 移除旧羁绊【{}】", ot.name));
            }
        }
        diffs
    }

    pub fn fetch_opgg_meta_decks(kb: &KnowledgeBase, proxy_url: &str) -> Result<Vec<OpggMetaDeck>, String> {
        let client = build_proxied_client(proxy_url, 15)?;

        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "tft_list_meta_decks",
                "arguments": { "client_app": "TFTHarnessAgent/0.6" }
            }
        });

        let raw_body = client
            .post("https://mcp-api.op.gg/mcp")
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .send()
            .map_err(|e| {
                format!("请求 OP.GG 实时接口失败: {e}（若网络受阻，可在 Tab 3 配置独立代理后重试）")
            })?
            .text()
            .map_err(|e| format!("读取 OP.GG 响应体失败: {e}"))?;

        // 兼容直接返回 JSON 或 MCP Streamable HTTP 返回 SSE (data: {...})
        let json_slice = if raw_body.trim_start().starts_with('{') {
            raw_body.trim()
        } else {
            raw_body
                .lines()
                .find_map(|line| line.trim().strip_prefix("data:").map(str::trim))
                .unwrap_or(raw_body.trim())
        };

        let outer: Value = serde_json::from_str(json_slice)
            .map_err(|e| format!("解析 OP.GG 外层 JSON 失败: {e}"))?;

        let inner_txt = outer
            .get("result")
            .and_then(|r| r.get("content"))
            .and_then(|c| c.get(0))
            .and_then(|c0| c0.get("text"))
            .and_then(|t| t.as_str())
            .ok_or_else(|| "OP.GG 响应未包含 content[0].text".to_string())?;

        let inner: Value = serde_json::from_str(inner_txt).map_err(|e| e.to_string())?;
        let arr = inner
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| "OP.GG 响应缺少 data 数组".to_string())?;

        let mut decks = Vec::with_capacity(arr.len());
        for d in arr {
            let name_cn = d
                .get("name")
                .and_then(|n| n.get("zh_CN").or_else(|| n.get("en_US")))
                .and_then(|s| s.as_str())
                .unwrap_or("热门阵容")
                .to_string();

            let stat = d.get("stat").unwrap_or(&Value::Null);
            let op_tier = stat
                .get("opTier")
                .and_then(|s| s.as_str())
                .unwrap_or("T1")
                .to_string();
            let lbl = stat.get("label").or_else(|| stat.get("deck")).unwrap_or(&Value::Null);
            let dk = stat.get("deck").unwrap_or(lbl);

            let avg_placement = lbl.get("avgPlacement").and_then(|v| v.as_f64()).unwrap_or(4.0) as f32;
            let full_cap_avg = dk.get("avgPlacement").and_then(|v| v.as_f64()).unwrap_or(3.0) as f32;
            let win_rate_pct = (lbl.get("winRate").and_then(|v| v.as_f64()).unwrap_or(0.15) * 100.0) as f32;
            let top4_rate_pct = (lbl.get("top4Rate").and_then(|v| v.as_f64()).unwrap_or(0.55) * 100.0) as f32;
            let pick_rate_pct = (lbl.get("pickRate").and_then(|v| v.as_f64()).unwrap_or(0.03) * 100.0) as f32;
            let total_matches = lbl.get("totalCount").and_then(|v| v.as_u64()).unwrap_or(0);

            let mut final_units = Vec::new();
            if let Some(u_arr) = d.get("units").and_then(|u| u.as_array()) {
                for u in u_arr {
                    let en_key = u.get("key").and_then(|s| s.as_str()).unwrap_or("").to_string();
                    let name = kb.translate_en_champion(&en_key);
                    let items: Vec<String> = u
                        .get("items")
                        .and_then(|ia| ia.as_array())
                        .map(|ia| {
                            ia.iter()
                                .filter_map(|x| x.as_str())
                                .map(|ik| kb.translate_en_item(ik))
                                .collect()
                        })
                        .unwrap_or_default();
                    let cell = u.get("cell").unwrap_or(&Value::Null);
                    final_units.push(OpggUnitBuild {
                        name,
                        en_key,
                        tier: u.get("tier").and_then(|v| v.as_u64()).unwrap_or(2) as u8,
                        is_core: u.get("isCore").and_then(|v| v.as_bool()).unwrap_or(false),
                        items,
                        row: cell.get("y").and_then(|v| v.as_u64()).unwrap_or(1) as u8,
                        col: cell.get("x").and_then(|v| v.as_u64()).unwrap_or(1) as u8,
                    });
                }
            }

            let extract_stage_units = |stage_key: &str| -> Vec<String> {
                d.get(stage_key)
                    .and_then(|e| e.get("units"))
                    .and_then(|ua| ua.as_array())
                    .map(|ua| {
                        ua.iter()
                            .filter_map(|x| x.get("characterId").and_then(|s| s.as_str()))
                            .map(|ek| kb.translate_en_champion(ek))
                            .collect()
                    })
                    .unwrap_or_default()
            };

            decks.push(OpggMetaDeck {
                id: d.get("id").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                name_cn,
                op_tier,
                avg_placement: (avg_placement * 100.0).round() / 100.0,
                full_cap_avg_placement: (full_cap_avg * 100.0).round() / 100.0,
                win_rate_pct: (win_rate_pct * 10.0).round() / 10.0,
                top4_rate_pct: (top4_rate_pct * 10.0).round() / 10.0,
                pick_rate_pct: (pick_rate_pct * 100.0).round() / 100.0,
                total_matches,
                team_code: d.get("teamCode").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                early_units: extract_stage_units("early"),
                middle_units: extract_stage_units("middle"),
                final_units,
                source: "OP.GG".to_string(),
                carousel_priority: Vec::new(),
                anchor_augments: Vec::new(),
                playstyle_tags: Vec::new(),
                key_level_stages: BTreeMap::new(),
                play_condition_hint: String::new(),
            });
        }
        Ok(decks)
    }

    /// 从 Blitz.gg 实时统计接口 (`data.v2.iesdev.com` + `utils.iesdev.com` 简体中文词典) 拉取全量聚类阵容
    pub fn fetch_blitz_meta_decks(
        kb: &KnowledgeBase,
        rank_filter: &str,
        proxy_url: &str,
    ) -> Result<(Vec<OpggMetaDeck>, String), String> {
        let client = build_proxied_client(proxy_url, 16)?;

        // 1. 动态获取当前线上最新统计补丁号（如 "16.25"）
        let latest_patch = client
            .get("https://data.v2.iesdev.com/api/v1/query_objects/prod/tft/patch_info?patch_type=latest")
            .send()
            .ok()
            .and_then(|r| r.json::<Value>().ok())
            .and_then(|v| {
                v.get("data")
                    .and_then(|d| d.as_array())
                    .and_then(|a| a.first())
                    .and_then(|x| x.get("patch"))
                    .and_then(|p| p.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| kb.version.clone());

        // 2. 按选定排位分段拉取 analyzed_comps（若 MASTER+ 在补丁首日样本不足为空，自动回退 DIAMOND+ / PLATINUM+）
        let norm_rank = normalize_blitz_rank(rank_filter);
        let mut try_ranks = vec![norm_rank];
        if norm_rank == "MASTER+" {
            try_ranks.push("DIAMOND+");
            try_ranks.push("PLATINUM+");
        } else if norm_rank == "DIAMOND+" {
            try_ranks.push("PLATINUM+");
        }

        let mut comp_rows: Vec<Value> = Vec::new();
        let mut last_err = String::new();
        for rk in try_ranks {
            let rk_enc = rk.replace('+', "%2B");
            let url = format!(
                "https://data.v2.iesdev.com/api/v1/query_objects/prod/tft/analyzed_comps?region=WORLD&rank={rk_enc}&mode=RANKED&portal=ALL&patch={latest_patch}"
            );
            match client.get(&url).send() {
                Ok(resp) => match resp.json::<Value>() {
                    Ok(val) => {
                        if let Some(arr) = val.get("data").and_then(|d| d.as_array())
                            && !arr.is_empty()
                        {
                            comp_rows = arr.clone();
                            break;
                        }
                    }
                    Err(e) => last_err = format!("解析 Blitz JSON 失败: {e}"),
                },
                Err(e) => last_err = format!("请求 Blitz 接口失败: {e}"),
            }
        }

        if comp_rows.is_empty() {
            return Err(if last_err.is_empty() {
                format!("Blitz 接口未返回补丁 {latest_patch} 的阵容数据")
            } else {
                last_err
            });
        }

        // 3. 从首条数据动态提取赛季数字（如 DA_Swiftstriker19 -> 19），拉取官方 zh_cn 羁绊与海克斯中文映射
        let detected_set_num = comp_rows
            .first()
            .and_then(|r| {
                r.get("traits")
                    .and_then(|t| t.as_array())
                    .and_then(|a| a.first())
                    .and_then(|x| x.get("trait_api_name"))
                    .and_then(|s| s.as_str())
            })
            .and_then(extract_digits_token)
            .unwrap_or_else(|| "19".to_string());

        let mut trait_api_to_cn: BTreeMap<String, String> = BTreeMap::new();
        // 先用本地装备纹章文件名预填一层离线羁绊映射兜底（如 da_swiftstriker19_emblem.png -> 迅击鼓手）
        for it in &kb.items {
            if let Some(em_tr) = kb.emblem_trait_of_item(&it.name)
                && let Some(fname) = it.image_url.rsplit('/').next()
                && let Some(stem) = fname.strip_suffix("_emblem.png")
            {
                trait_api_to_cn.insert(stem.to_lowercase(), em_tr);
            }
        }
        let traits_dict_url = format!(
            "https://utils.iesdev.com/static/json/tftTest/set{detected_set_num}/zh_cn/traits"
        );
        if let Ok(resp) = client.get(&traits_dict_url).send()
            && let Ok(val) = resp.json::<Value>()
            && let Some(obj) = val.as_object()
        {
            for (k, v) in obj {
                if let Some(cn) = v.get("name").and_then(|n| n.as_str())
                    && !cn.trim().is_empty()
                {
                    trait_api_to_cn.insert(k.to_lowercase(), cn.trim().to_string());
                }
            }
        }

        let mut aug_api_to_cn: BTreeMap<String, String> = BTreeMap::new();
        let aug_dict_url = format!(
            "https://utils.iesdev.com/static/json/tftTest/set{detected_set_num}/zh_cn/augments"
        );
        if let Ok(resp) = client.get(&aug_dict_url).send()
            && let Ok(val) = resp.json::<Value>()
            && let Some(obj) = val.as_object()
        {
            for (_tier_k, tier_v) in obj {
                if let Some(t_obj) = tier_v.as_object() {
                    for (ak, av) in t_obj {
                        if let Some(cn) = av.get("name").and_then(|n| n.as_str())
                            && !cn.trim().is_empty()
                        {
                            aug_api_to_cn.insert(ak.to_lowercase(), cn.trim().to_string());
                        }
                    }
                }
            }
        }

        let mut decks = Vec::with_capacity(comp_rows.len());
        for row in &comp_rows {
            if let Some(dk) = Self::parse_single_blitz_comp_row(row, kb, &trait_api_to_cn, &aug_api_to_cn) {
                decks.push(dk);
            }
        }

        Ok((decks, latest_patch))
    }

    /// 将单条 Blitz `analyzed_comps` JSON 对象解析为统一的 `OpggMetaDeck`
    pub fn parse_single_blitz_comp_row(
        row: &Value,
        kb: &KnowledgeBase,
        trait_api_to_cn: &BTreeMap<String, String>,
        aug_api_to_cn: &BTreeMap<String, String>,
    ) -> Option<OpggMetaDeck> {
        let stats = row.get("stats").unwrap_or(&Value::Null);
        let avg_placement = stats.get("avg_placement").and_then(|v| v.as_f64()).unwrap_or(4.2) as f32;
        let nb_games = stats.get("nb_games").and_then(|v| v.as_u64()).unwrap_or(0);
        let win_rate_pct = (stats.get("top_1_percent").and_then(|v| v.as_f64()).unwrap_or(0.12) * 100.0) as f32;
        let top4_rate_pct = (stats.get("top_4_percent").and_then(|v| v.as_f64()).unwrap_or(0.52) * 100.0) as f32;
        let pick_rate_pct = (stats.get("pick_rate").and_then(|v| v.as_f64()).unwrap_or(0.01) * 100.0) as f32;
        let raw_tier = stats.get("tier").and_then(|v| v.as_i64()).unwrap_or(2);
        let op_tier = match raw_tier {
            1 => "OP",
            2 if avg_placement <= 3.95 => "OP",
            2 => "T1",
            3 => "T2",
            _ => "T3",
        }
        .to_string();

        // 1. 解析 4x7 棋盘站位坐标 (board_position: 0..27 -> row 1..4, col 1..7)
        let mut pos_map: BTreeMap<String, (u8, u8)> = BTreeMap::new();
        if let Some(p_arr) = row.get("units_positions").and_then(|v| v.as_array()) {
            for p in p_arr {
                if let (Some(u_api), Some(bpos)) = (
                    p.get("unit_api_name").and_then(|s| s.as_str()),
                    p.get("board_position").and_then(|v| v.as_u64()),
                ) {
                    let r = ((bpos / 7) + 1).clamp(1, 4) as u8;
                    let c = ((bpos % 7) + 1).clamp(1, 7) as u8;
                    pos_map.insert(u_api.to_string(), (r, c));
                }
            }
        }

        let carry_api_list: Vec<String> = row
            .get("carry_units")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        // 2. 解析最终成型弈子（自动剔除海之歌沙锤等非英雄道具召唤物）
        let mut final_units = Vec::new();
        let mut seen_unit_cn = std::collections::BTreeSet::new();
        if let Some(u_arr) = row.get("units").and_then(|v| v.as_array()) {
            for u in u_arr {
                let en_key = u.get("name").and_then(|s| s.as_str()).unwrap_or("");
                if en_key.is_empty() || KnowledgeBase::is_summon_or_prop_unit_key(en_key) {
                    continue;
                }
                let cn_name = kb.translate_en_champion(en_key);
                if cn_name.is_empty() || !seen_unit_cn.insert(cn_name.clone()) {
                    continue;
                }
                // 若本地知识库非空且该名字根本不是英雄（未知杂项道具），跳过
                if !kb.champions.is_empty() && kb.get_champion(&cn_name).is_none() {
                    continue;
                }
                let star = u
                    .get("star_level")
                    .and_then(|v| v.as_f64())
                    .map(|f| f.round() as u8)
                    .unwrap_or(2)
                    .clamp(1, 3);
                let items: Vec<String> = u
                    .get("items")
                    .and_then(|ia| ia.as_array())
                    .map(|ia| {
                        ia.iter()
                            .filter_map(|x| x.as_str())
                            .map(|ik| kb.translate_en_item(ik))
                            .filter(|s| !s.is_empty())
                            .take(3)
                            .collect()
                    })
                    .unwrap_or_default();
                let is_core = carry_api_list.iter().any(|c| c == en_key)
                    || !items.is_empty()
                    || u.get("core").and_then(|v| v.as_bool()).unwrap_or(false);
                let (r_pos, c_pos) = pos_map.get(en_key).copied().unwrap_or((1, 1));

                final_units.push(OpggUnitBuild {
                    name: cn_name,
                    en_key: en_key.to_string(),
                    tier: star,
                    is_core,
                    items,
                    row: r_pos,
                    col: c_pos,
                });
            }
        }
        if final_units.len() < 4 {
            return None;
        }

        // 3. 解析前期过渡打工阵容 (variations.early[0].units) 与中期核心
        let mut early_units = Vec::new();
        if let Some(early_arr) = row
            .get("variations")
            .and_then(|v| v.get("early"))
            .and_then(|e| e.as_array())
            .and_then(|a| a.first())
            .and_then(|e0| e0.get("units"))
            .and_then(|ua| ua.as_array())
        {
            for eu in early_arr {
                if let Some(ek) = eu.get("name").and_then(|s| s.as_str()) {
                    let cn = kb.translate_en_champion(ek);
                    if !cn.is_empty()
                        && (kb.champions.is_empty() || kb.get_champion(&cn).is_some())
                        && !early_units.contains(&cn)
                    {
                        early_units.push(cn);
                    }
                }
            }
        }
        if early_units.is_empty() {
            early_units = final_units
                .iter()
                .filter(|u| kb.get_champion(&u.name).is_some_and(|c| c.cost <= 2))
                .take(4)
                .map(|u| u.name.clone())
                .collect();
        }
        let middle_units: Vec<String> = final_units
            .iter()
            .filter(|u| kb.get_champion(&u.name).is_some_and(|c| c.cost <= 3))
            .take(6)
            .map(|u| u.name.clone())
            .collect();

        // 4. 解析选秀/野怪爆装散件优先级 (carousel_priority)
        let carousel_priority: Vec<String> = row
            .get("carousel_priority")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .map(|ik| kb.translate_en_item(ik))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        // 5. 解析核心/专属绑定海克斯强化 (anchor_augment & augments)
        let mut raw_aug_keys = Vec::new();
        if let Some(aa) = row.get("anchor_augment").and_then(|s| s.as_str())
            && !aa.is_empty()
        {
            raw_aug_keys.push(aa.to_string());
        }
        if let Some(a_arr) = row.get("augments").and_then(|v| v.as_array()) {
            for x in a_arr {
                if let Some(s) = x.as_str()
                    && !s.is_empty()
                    && !raw_aug_keys.iter().any(|e| e == s)
                {
                    raw_aug_keys.push(s.to_string());
                }
            }
        }
        let mut anchor_augments = Vec::new();
        for ak in raw_aug_keys {
            let low = ak.to_lowercase();
            if let Some(cn) = aug_api_to_cn.get(&low) {
                anchor_augments.push(cn.clone());
            } else if low.contains("heroaugment") {
                let stem = ak.trim_end_matches("_HeroAugment").trim_end_matches("HeroAugment");
                let hero_cn = kb.translate_en_champion(stem);
                if !hero_cn.is_empty() && kb.get_champion(&hero_cn).is_some() {
                    anchor_augments.push(format!("{hero_cn}专属强化"));
                }
            }
        }

        // 6. 解析慢 D / 升人口节奏标签 (tags & strategy)
        let mut playstyle_tags = Vec::new();
        if let Some(t_arr) = row.get("tags").and_then(|v| v.as_array()) {
            for tv in t_arr.iter().filter_map(|x| x.as_str()) {
                let cn_tag = match tv {
                    "roll_4" | "roll_5" => "5级慢D追三",
                    "roll_6" => "6级慢D追三",
                    "roll_7" => "7级慢D追三",
                    "roll_8" | "fast_8" => "速8搜四费",
                    "fast_9" => "速9九五上限",
                    _ => "",
                };
                if !cn_tag.is_empty() && !playstyle_tags.iter().any(|x| x == cn_tag) {
                    playstyle_tags.push(cn_tag.to_string());
                }
            }
        }
        let mut key_level_stages = BTreeMap::new();
        if let Some(strat) = row.get("strategy") {
            if let Some(ls_obj) = strat.get("level_stage").and_then(|v| v.as_object()) {
                for (lvl_k, st_v) in ls_obj {
                    if matches!(lvl_k.as_str(), "6" | "7" | "8" | "9")
                        && let Some(st_s) = st_v.as_str()
                    {
                        key_level_stages.insert(lvl_k.clone(), st_s.replace('.', "-"));
                    }
                }
            }
            if let Some(rg_obj) = strat.get("level_rolling_gold").and_then(|v| v.as_object()) {
                if let Some((peak_lvl, peak_g)) = rg_obj
                    .iter()
                    .filter_map(|(k, v)| Some((k, v.as_i64()?)))
                    .filter(|(_, g)| *g >= 28)
                    .max_by_key(|(_, g)| *g)
                {
                    let st_hint = key_level_stages
                        .get(peak_lvl)
                        .cloned()
                        .unwrap_or_else(|| format!("Lv.{peak_lvl}"));
                    playstyle_tags.push(format!("{st_hint}在{peak_lvl}级大搜(~{peak_g}G)"));
                }
            }
        }

        // 7. 解析吃鸡/吃分胜负手 (win_conditions / play_conditions)
        let cond_arr = row
            .get("play_conditions")
            .and_then(|v| v.as_array())
            .filter(|a| !a.is_empty())
            .or_else(|| row.get("win_conditions").and_then(|v| v.as_array()));
        let mut cond_parts = Vec::new();
        let mut full_cap_avg = (avg_placement - 0.55).max(1.85);
        if let Some(carr) = cond_arr {
            for (idx, c) in carr.iter().take(2).enumerate() {
                if idx == 0
                    && let Some(ca) = c.get("avg_placement").and_then(|v| v.as_f64())
                {
                    full_cap_avg = ca as f32;
                }
                let c_type = c.get("type").and_then(|s| s.as_str()).unwrap_or("");
                let raw_n = c.get("name").and_then(|s| s.as_str()).unwrap_or("");
                let imp = c
                    .get("avg_placement_improvement")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if c_type == "unit" {
                    let u_cn = kb.translate_en_champion(raw_n);
                    let star = c.get("unit_star_level").and_then(|v| v.as_u64()).unwrap_or(2);
                    if !u_cn.is_empty() {
                        if imp >= 0.25 {
                            cond_parts.push(format!("{star}★{u_cn}(均排+{imp:.2})"));
                        } else {
                            cond_parts.push(format!("{star}★{u_cn}"));
                        }
                    }
                } else if c_type == "trait" {
                    if let Some(t_cn) = trait_api_to_cn.get(&raw_n.to_lowercase()) {
                        cond_parts.push(format!("高阶{t_cn}"));
                    }
                }
            }
        }
        let play_condition_hint = if cond_parts.is_empty() {
            String::new()
        } else {
            format!("胜负手: {}", cond_parts.join(" + "))
        };

        // 8. 自动生成高辨识度国服中文阵容名
        let mut top_traits: Vec<(i64, f64, String)> = Vec::new();
        if let Some(tr_arr) = row.get("traits").and_then(|v| v.as_array()) {
            for tr in tr_arr {
                if let Some(t_api) = tr.get("trait_api_name").and_then(|s| s.as_str())
                    && let Some(t_cn) = trait_api_to_cn.get(&t_api.to_lowercase())
                {
                    let tier_w = tr.get("tier").and_then(|v| v.as_i64()).unwrap_or(1);
                    let pr_w = tr.get("pick_rate").and_then(|v| v.as_f64()).unwrap_or(0.5);
                    top_traits.push((tier_w, pr_w, t_cn.clone()));
                }
            }
        }
        top_traits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
        let trait_prefix: Vec<String> = top_traits.into_iter().take(2).map(|(_, _, n)| n).collect();

        let carry_cn_list: Vec<String> = carry_api_list
            .iter()
            .map(|ak| kb.translate_en_champion(ak))
            .filter(|s| !s.is_empty() && (kb.champions.is_empty() || kb.get_champion(s).is_some()))
            .take(2)
            .collect();
        let carry_part = if !carry_cn_list.is_empty() {
            carry_cn_list.join("·")
        } else {
            final_units
                .iter()
                .filter(|u| u.is_core)
                .take(2)
                .map(|u| u.name.clone())
                .collect::<Vec<_>>()
                .join("·")
        };
        let mut name_cn = if trait_prefix.is_empty() {
            carry_part
        } else if carry_part.is_empty() {
            trait_prefix.join("·")
        } else {
            format!("{} {}", trait_prefix.join("·"), carry_part)
        };
        if let Some(first_aug) = anchor_augments.first()
            && first_aug.contains("专属")
        {
            name_cn.push_str(&format!(" [{first_aug}]"));
        }

        let comp_id = row
            .get("comp_id")
            .or_else(|| row.get("slug"))
            .and_then(|s| s.as_str())
            .unwrap_or(&name_cn);

        Some(OpggMetaDeck {
            id: format!("blitz_{comp_id}"),
            name_cn,
            op_tier,
            avg_placement: (avg_placement * 100.0).round() / 100.0,
            full_cap_avg_placement: (full_cap_avg * 100.0).round() / 100.0,
            win_rate_pct: (win_rate_pct * 10.0).round() / 10.0,
            top4_rate_pct: (top4_rate_pct * 10.0).round() / 10.0,
            pick_rate_pct: (pick_rate_pct * 100.0).round() / 100.0,
            total_matches: nb_games,
            team_code: String::new(),
            early_units,
            middle_units,
            final_units,
            source: "Blitz".to_string(),
            carousel_priority,
            anchor_augments,
            playstyle_tags,
            key_level_stages,
            play_condition_hint,
        })
    }

    fn write_auto_meta_skill(
        base_dir: &Path,
        season_id: &str,
        version: &str,
        stat_diffs: &[String],
        trait_diffs: &[String],
        decks: &[OpggMetaDeck],
    ) {
        let skills_dir = base_dir.join("harness").join("skills");
        let _ = fs::create_dir_all(&skills_dir);

        let mut md = format!(
            "---\ntags: [\"always\"]\ntitle: \"版本环境同步 ({season_id} · 补丁 {version})\"\nversion: \"{version}\"\n---\n"
        );
        if !trait_diffs.is_empty() {
            md.push_str("### 最新检测到的赛季/季中羁绊变动\n");
            for td in trait_diffs.iter().take(10) {
                md.push_str(&format!("- {td}\n"));
            }
        }
        if !stat_diffs.is_empty() {
            md.push_str("### 最新检测到的弈子面板数值变动\n");
            for df in stat_diffs.iter().take(10) {
                md.push_str(&format!("- {df}\n"));
            }
        }
        if !decks.is_empty() {
            md.push_str("### OP.GG 当前版本百万场参考阵容底座 (仅作方向参考，切忌死套公式)\n");
            for dk in decks.iter().take(6) {
                let cores: Vec<String> = dk
                    .final_units
                    .iter()
                    .filter(|u| u.is_core || !u.items.is_empty())
                    .take(3)
                    .map(|u| {
                        if u.items.is_empty() {
                            u.name.clone()
                        } else {
                            format!("{}[{}]", u.name, u.items.join("/"))
                        }
                    })
                    .collect();
                md.push_str(&format!(
                    "- **[{}] {}** (均排 {:.2} | 大成 {:.2} | 吃鸡 {:.1}%): 核心 {}\n",
                    dk.op_tier,
                    dk.name_cn,
                    dk.avg_placement,
                    dk.full_cap_avg_placement,
                    dk.win_rate_pct,
                    cores.join(" + ")
                ));
            }
        }
        let _ = fs::write(skills_dir.join("auto_meta_patch.md"), md);
    }
}

fn extract_digits_token(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then_some(digits)
}
