use crate::config::build_proxied_client;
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
    pub synced_season_id: String,
    pub cn_patch_version: String,
    pub stat_diffs_detected: Vec<String>,
    #[serde(default)]
    pub trait_diffs_detected: Vec<String>,
    pub opgg_decks_synced: usize,
    pub opgg_sample_size: u64,
    pub status_summary: String,
}

pub struct AutoSyncEngine;

impl AutoSyncEngine {
    /// 支持启动后台静默运行，也支持点击【主动同步小版本】按钮随时全量拉取弈子、羁绊与 OP.GG 最新补丁
    pub fn run_season_sync(
        base_dir: &Path,
        current_season_id: &str,
        proxy_url: &str,
    ) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let old_kb = KnowledgeBase::load_season(base_dir, current_season_id);
        let old_champs = old_kb.champions.clone();
        let old_traits = old_kb.traits.clone();

        // 1. 全量同步国服官方 5 大接口（弈子三维 + 特质/职业羁绊 + 装备 + 海克斯符文）
        let (target_season, gtimg_note) = match KnowledgeBase::sync_online_gtimg_full(base_dir) {
            Ok((sid, note)) => (sid, note),
            Err(e) => (
                current_season_id.to_string(),
                format!("离线使用本地预存档案 ({e})"),
            ),
        };

        let mut mid_kb = KnowledgeBase::load_season(base_dir, &target_season);
        let season_static_dir = KnowledgeBase::season_dir(base_dir, &mid_kb.season_id).join("static");
        let _ = fs::create_dir_all(&season_static_dir);

        // 2. 自动对比新旧版本英雄数值 Diff 与 季中羁绊增删改 Diff！
        let mut stat_diffs = if old_kb.season_id == mid_kb.season_id {
            Self::diff_champion_stats(&old_champs, &mid_kb.champions)
        } else {
            vec![format!("★ 已侦测并自动建档全新赛季版本【{}】", mid_kb.season_id)]
        };
        let mut trait_diffs = if old_kb.season_id == mid_kb.season_id {
            Self::diff_traits(&old_traits, &mid_kb.traits)
        } else {
            Vec::new()
        };

        let diff_file = season_static_dir.join("auto_patch_diff.json");
        if stat_diffs.is_empty()
            && trait_diffs.is_empty()
            && let Ok(prev_txt) = fs::read_to_string(&diff_file)
            && let Ok(prev_rep) = serde_json::from_str::<AutoSyncReport>(&prev_txt)
        {
            stat_diffs = prev_rep.stat_diffs_detected;
            trait_diffs = prev_rep.trait_diffs_detected;
        }

        // 3. 从 OP.GG MCP 接口拉取实时高分段阵容（支持走独立代理）
        let (opgg_count, opgg_matches) = match Self::fetch_opgg_meta_decks(&mid_kb, proxy_url) {
            Ok(decks) if !decks.is_empty() => {
                let sample = decks.first().map(|d| d.total_matches).unwrap_or(0);
                let cnt = decks.len();
                let pretty = serde_json::to_string_pretty(&decks).unwrap_or_default();
                let _ = fs::write(season_static_dir.join("opgg_meta.json"), &pretty);
                let _ = fs::write(base_dir.join("data").join("static").join("opgg_meta.json"), &pretty);
                mid_kb.opgg_decks = decks;
                (cnt, sample)
            }
            _ => {
                let sample = mid_kb.opgg_decks.first().map(|d| d.total_matches).unwrap_or(0);
                (mid_kb.opgg_decks.len(), sample)
            }
        };

        // 4. 自动编译更新 Harness² 环境感知策略卡
        Self::write_auto_meta_skill(
            base_dir,
            &mid_kb.season_id,
            &mid_kb.version,
            &stat_diffs,
            &trait_diffs,
            &mid_kb.opgg_decks,
        );

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let report = AutoSyncReport {
            last_synced_epoch: now,
            synced_season_id: mid_kb.season_id.clone(),
            cn_patch_version: mid_kb.version.clone(),
            stat_diffs_detected: stat_diffs.clone(),
            trait_diffs_detected: trait_diffs.clone(),
            opgg_decks_synced: opgg_count,
            opgg_sample_size: opgg_matches,
            status_summary: format!(
                "版本就绪 [{} · 补丁 {}] · 弈子改动 {} 项 · 羁绊变动 {} 项 · OP.GG {} 套 ({:.1}万场) · {}",
                mid_kb.season_id,
                mid_kb.version,
                stat_diffs.len(),
                trait_diffs.len(),
                opgg_count,
                (opgg_matches as f64) / 10000.0,
                gtimg_note
            ),
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());

        Ok((mid_kb, report))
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

        let outer: Value = client
            .post("https://mcp-api.op.gg/mcp")
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .send()
            .map_err(|e| format!("请求 OP.GG MCP 失败: {e}"))?
            .json()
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
            });
        }
        Ok(decks)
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
