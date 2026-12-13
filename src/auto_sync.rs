use crate::kb::{ChampionData, KnowledgeBase, OpggMetaDeck, OpggUnitBuild};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AutoSyncReport {
    pub last_synced_epoch: u64,
    pub cn_patch_version: String,
    pub stat_diffs_detected: Vec<String>,
    pub opgg_decks_synced: usize,
    pub opgg_sample_size: u64,
    pub status_summary: String,
}

pub struct AutoSyncEngine;

impl AutoSyncEngine {
    /// 启动时后台静默运行的全自动同步与新旧数值自动 Diff 闭环（零人工干预）
    pub fn run_silent_sync(base_dir: &Path) -> Result<(KnowledgeBase, AutoSyncReport), String> {
        let old_kb = KnowledgeBase::load(base_dir);
        let old_champs = old_kb.champions.clone();

        // 1. 静默同步国服官方 gtimg 最新棋子三维数值与新增头像
        let gtimg_note = KnowledgeBase::sync_online_gtimg(base_dir)
            .unwrap_or_else(|e| format!("离线使用本地预存国服库({e})"));

        let mut mid_kb = KnowledgeBase::load(base_dir);

        // 2. 自动计算新旧版本英雄三维数值 Diff（无需用户手动输入任何热补丁词条！）
        let mut diffs = Self::diff_champion_stats(&old_champs, &mid_kb.champions);
        let diff_file = base_dir.join("data").join("static").join("auto_patch_diff.json");
        if diffs.is_empty()
            && let Ok(prev_txt) = fs::read_to_string(&diff_file)
            && let Ok(prev_rep) = serde_json::from_str::<AutoSyncReport>(&prev_txt)
        {
            diffs = prev_rep.stat_diffs_detected;
        }

        // 3. 静默从 OP.GG 官方公开 MCP 接口拉取全球百万场实时 OP/T1 阵容与过渡码
        let (opgg_count, opgg_matches) = match Self::fetch_opgg_meta_decks(&mid_kb) {
            Ok(decks) if !decks.is_empty() => {
                let sample = decks.first().map(|d| d.total_matches).unwrap_or(0);
                let cnt = decks.len();
                let out_path = base_dir.join("data").join("static").join("opgg_meta.json");
                let _ = fs::write(&out_path, serde_json::to_string_pretty(&decks).unwrap_or_default());
                mid_kb.opgg_decks = decks;
                (cnt, sample)
            }
            _ => {
                let sample = mid_kb.opgg_decks.first().map(|d| d.total_matches).unwrap_or(0);
                (mid_kb.opgg_decks.len(), sample)
            }
        };

        // 4. 自动编译更新 Harness² 环境感知策略卡 harness/skills/auto_meta_patch.md
        Self::write_auto_meta_skill(base_dir, &mid_kb.version, &diffs, &mid_kb.opgg_decks);

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let report = AutoSyncReport {
            last_synced_epoch: now,
            cn_patch_version: mid_kb.version.clone(),
            stat_diffs_detected: diffs.clone(),
            opgg_decks_synced: opgg_count,
            opgg_sample_size: opgg_matches,
            status_summary: format!(
                "后台自动同步就绪 | 补丁 {} | OP.GG 实时阵容 {} 套 ({:.1}万场统计) | 自动捕获数值改动 {} 项 | {}",
                mid_kb.version,
                opgg_count,
                (opgg_matches as f64) / 10000.0,
                diffs.len(),
                gtimg_note
            ),
        };
        let _ = fs::write(&diff_file, serde_json::to_string_pretty(&report).unwrap_or_default());

        Ok((mid_kb, report))
    }

    /// 自动逐字段对比新旧两版棋子面板（护甲、魔抗、2星HP、2星AD、攻速、蓝条），100% 自动揪出热补丁暗改！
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
                // 最大法力值降低是加强(更快开大)
                let arrow = if nc.max_mana < oc.max_mana { "▲" } else { "▼" };
                changes.push(format!("{arrow}最大法力 {:.0}→{:.0}", oc.max_mana, nc.max_mana));
            }
            if !changes.is_empty() {
                diffs.push(format!("【{}】({}费): {}", nc.name, nc.cost, changes.join(", ")));
            }
        }
        diffs
    }

    pub fn fetch_opgg_meta_decks(kb: &KnowledgeBase) -> Result<Vec<OpggMetaDeck>, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("Mozilla/5.0")
            .build()
            .map_err(|e| e.to_string())?;

        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "tft_list_meta_decks",
                "arguments": { "client_app": "TFTHarnessAgent/0.3" }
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

    fn write_auto_meta_skill(base_dir: &Path, version: &str, diffs: &[String], decks: &[OpggMetaDeck]) {
        let skills_dir = base_dir.join("harness").join("skills");
        let _ = fs::create_dir_all(&skills_dir);

        let mut md = format!(
            "---\ntags: [\"always\"]\ntitle: \"后台全自动同步 OP.GG 环境梯度与补丁数值 Diff ({version})\"\nversion: \"{version}\"\n---\n"
        );
        if !diffs.is_empty() {
            md.push_str("### 最新自动检测到的官方数值变动\n");
            for df in diffs.iter().take(10) {
                md.push_str(&format!("- {df}\n"));
            }
        }
        if !decks.is_empty() {
            md.push_str("### OP.GG 当前版本百万场统计 Top 强势骨架 (前中期宏观导航锚点)\n");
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
                    "- **[{}] {}** (均排 {:.2} | 大成均排 {:.2} | 吃鸡 {:.1}%): 核心 {}\n",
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
