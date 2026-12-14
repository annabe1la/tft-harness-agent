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
    #[serde(default)]
    pub last_opgg_synced_epoch: u64,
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
            synced_season_id: new_kb.season_id.clone(),
            cn_patch_version: new_kb.version.clone(),
            stat_diffs_detected: stat_diffs.clone(),
            trait_diffs_detected: trait_diffs.clone(),
            opgg_decks_synced: new_kb.opgg_decks.len(),
            opgg_sample_size: opgg_sample,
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
            cur_kb.opgg_decks = filtered;
            format!(
                "OP.GG 实时同步成功 · 当前版本【{}】共更新 {} 套高分阵容 (对局样本 {:.1} 万场)",
                cur_kb.season_id,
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
            synced_season_id: cur_kb.season_id.clone(),
            cn_patch_version: cur_kb.version.clone(),
            stat_diffs_detected: prev_rep.stat_diffs_detected,
            trait_diffs_detected: prev_rep.trait_diffs_detected,
            opgg_decks_synced: cur_kb.opgg_decks.len(),
            opgg_sample_size: sample,
            status_summary: summary,
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());

        Ok((cur_kb, report))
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

        if let Ok((opgg_kb, opgg_rep)) =
            Self::sync_opgg_decks_realtime(base_dir, &kb.season_id, proxy_url)
        {
            kb = opgg_kb;
            rep.last_opgg_synced_epoch = opgg_rep.last_opgg_synced_epoch;
            rep.opgg_decks_synced = opgg_rep.opgg_decks_synced;
            rep.opgg_sample_size = opgg_rep.opgg_sample_size;
            rep.status_summary = format!(
                "版本就绪 [{} · 补丁 {}] · 弈子 {} / 羁绊 {} · OP.GG {} 套 ({:.1}万场)",
                kb.season_id,
                kb.version,
                kb.champions.len(),
                kb.traits.len(),
                rep.opgg_decks_synced,
                (rep.opgg_sample_size as f64) / 10000.0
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
