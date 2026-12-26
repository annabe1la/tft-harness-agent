use crate::combat_sim::{BoardPowerScore, CombatSimulator};
use crate::config::LlmConfig;
use crate::economy::EconomyEngine;
use crate::kb::{IntentUpdateAction, KnowledgeBase};
use crate::llm::{LlmClient, LlmTurnOutcome};
use crate::matchmaking::MatchmakingTracker;
use crate::meta_advisor::{AugmentPickVerdict, DynamicMetaReport, ItemArchetype, MetaAdvisor};
use crate::self_learner::CalibratedPowerWeights;
use crate::state::{BaseStrategyIntent, BoardState, ScoutLedger};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Pi 极简 Agent 触发源（新回合自动推进 / 海克斯强化三选一实时抢占 / 玩家悬浮窗对话 / 手动刷新）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PiAgentTrigger {
    NewRound(String),
    AugmentPopup(Vec<String>),
    UserChat(String),
    ManualRefresh,
}

impl PiAgentTrigger {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NewRound(_) => "回合自动推演",
            Self::AugmentPopup(_) => "强化三选一决策",
            Self::UserChat(_) => "对话问策",
            Self::ManualRefresh => "主动刷新",
        }
    }
}

/// 悬浮窗单卡极简决策结构（选强化时 2 行首选+理由；普通回合严格只展示 4 行：方向 / 留·买 / 卖牌 / 节奏）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PiTurnDecision {
    pub trigger_kind: String,
    pub stage: String,
    pub is_augment_choice: bool,
    pub augment_pick_line: String,
    pub augment_reason_line: String,
    pub line_direction: String,
    pub line_hold_buy: String,
    pub line_sell: String,
    pub line_tempo: String,
    pub chat_reply: Option<String>,
    pub raw_text: String,
    pub tools_invoked: Vec<String>,
    pub ally_power: f32,
    pub ref_enemy_power: f32,
    pub power_ratio: f32,
    pub tolerance_lives: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionEntry {
    pub stage: String,
    pub role: String, // "user" | "assistant"
    pub content: String,
}

/// 本局 Append-Only 会话记忆（借鉴 `pi-coding-agent` JSONL 会话树，仅保留纯文本历史命中 Prompt Cache，超 12 条自动折叠摘要）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MatchSession {
    pub season_id: String,
    pub entries: Vec<SessionEntry>,
    /// 最近供悬浮窗底部紧凑展示的对话气泡 `(玩家输入, Agent 一句话简答)`
    pub recent_chat_pairs: Vec<(String, String)>,
}

impl MatchSession {
    pub fn new(season_id: &str) -> Self {
        Self {
            season_id: season_id.to_string(),
            entries: Vec::new(),
            recent_chat_pairs: Vec::new(),
        }
    }

    pub fn session_jsonl_path(base_dir: &Path, season_id: &str) -> PathBuf {
        let season_dir = base_dir.join("data").join("seasons").join(season_id);
        if season_dir.exists() {
            season_dir.join("session_current.jsonl")
        } else {
            base_dir.join("data").join("session_current.jsonl")
        }
    }

    pub fn reset_for_new_match(&mut self, base_dir: &Path, season_id: &str) {
        self.season_id = season_id.to_string();
        self.entries.clear();
        self.recent_chat_pairs.clear();
        let p = Self::session_jsonl_path(base_dir, season_id);
        let _ = fs::remove_file(p);
    }

    pub fn append_turn(
        &mut self,
        base_dir: &Path,
        stage: &str,
        user_msg: &str,
        assistant_msg: &str,
        explicit_chat_q: Option<&str>,
        chat_short_reply: Option<&str>,
    ) {
        let u_entry = SessionEntry {
            stage: stage.to_string(),
            role: "user".to_string(),
            content: user_msg.to_string(),
        };
        let a_entry = SessionEntry {
            stage: stage.to_string(),
            role: "assistant".to_string(),
            content: assistant_msg.to_string(),
        };
        self.persist_line(base_dir, &u_entry);
        self.persist_line(base_dir, &a_entry);
        self.entries.push(u_entry);
        self.entries.push(a_entry);

        if let Some(q) = explicit_chat_q
            && !q.trim().is_empty()
        {
            let ans = chat_short_reply
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| first_non_empty_line(assistant_msg));
            self.recent_chat_pairs.push((q.trim().to_string(), ans));
            if self.recent_chat_pairs.len() > 4 {
                self.recent_chat_pairs.remove(0);
            }
        }

        self.compact_if_needed();
    }

    /// 当会话历史超过 12 条消息时，自动将最早的 6 条压缩为 1 条紧凑轨迹摘要，防止上下文膨胀拖慢首字延迟
    pub fn compact_if_needed(&mut self) {
        if self.entries.len() <= 12 {
            return;
        }
        let drained: Vec<SessionEntry> = self.entries.drain(0..6).collect();
        let mut stages = Vec::new();
        let mut highlights = Vec::new();
        for e in &drained {
            if !stages.contains(&e.stage) {
                stages.push(e.stage.clone());
            }
            if e.role == "assistant" {
                let first = first_non_empty_line(&e.content);
                if !first.is_empty() {
                    highlights.push(format!("{} {}", e.stage, truncate_chars(&first, 36)));
                }
            } else if e.content.contains("[玩家对话]") {
                highlights.push(truncate_chars(&e.content, 42));
            }
        }
        let summary = format!(
            "[本局早期回合压缩摘要 ({})] {}",
            stages.join("→"),
            highlights.join(" | ")
        );
        self.entries.insert(
            0,
            SessionEntry {
                stage: stages.first().cloned().unwrap_or_else(|| "早期".into()),
                role: "user".to_string(),
                content: summary,
            },
        );
    }

    pub fn to_openai_history_messages(&self) -> Vec<Value> {
        self.entries
            .iter()
            .map(|e| {
                json!({
                    "role": e.role,
                    "content": e.content,
                })
            })
            .collect()
    }

    fn persist_line(&self, base_dir: &Path, entry: &SessionEntry) {
        let p = Self::session_jsonl_path(base_dir, &self.season_id);
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p)
            && let Ok(line) = serde_json::to_string(entry)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// 零硬编码：从玩家自然语言对话中提取 ① 目标英雄/羁绊/高费解锁意图 ② 当前赛季 `dynamic_roster_traits` 的本局随机成员名单
pub fn ingest_user_chat_into_board(
    kb: &KnowledgeBase,
    board: &mut BoardState,
    user_chat: &str,
) -> Vec<String> {
    let trimmed = user_chat.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut notes = Vec::new();

    // 1. 提取消息中提及的所有当前赛季合法英雄名（按名字长度降序防短名误吞）
    let mut sorted_champs: Vec<&str> = kb.champions.iter().map(|c| c.name.as_str()).collect();
    sorted_champs.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));

    let mut mentioned_champs = Vec::new();
    let mut mask = trimmed.to_string();
    for cname in sorted_champs {
        if cname.chars().count() >= 2 && mask.contains(cname) && !mentioned_champs.contains(&cname.to_string()) {
            mentioned_champs.push(cname.to_string());
            mask = mask.replacen(cname, " ", 1);
        }
    }

    // 2. 零硬编码动态随机名单羁绊识别（遍历当前赛季 season_rules.json 的 dynamic_roster_traits）
    for (dyn_trait, rule) in &kb.season_rules.dynamic_roster_traits {
        if trimmed.contains(dyn_trait.as_str()) && mentioned_champs.len() >= 2 {
            let mut roster = mentioned_champs.clone();
            for fixed in &rule.fixed_members {
                if !roster.contains(fixed) && kb.get_champion(fixed).is_some() {
                    roster.push(fixed.clone());
                }
            }
            notes.push(format!("已记录本局【{dyn_trait}】随机成员：{}", roster.join("/")));
            board.match_dynamic_traits.insert(dyn_trait.clone(), roster);
        }
    }

    // 3. 解析玩家战略路线意图（兼容常规体系、高费解锁卡或“高费/九五”宏观诉求）
    match kb.parse_user_strategy_intent(trimmed) {
        IntentUpdateAction::Set(intent) => {
            notes.push(format!("已锁定本局目标：【{}】", intent.summary_label()));
            board.base_intent = intent;
        }
        IntentUpdateAction::Clear => {
            board.base_intent.clear();
            notes.push("已解除路线锁定，切回按来牌与爆装动态定调".to_string());
        }
        IntentUpdateAction::NoChange => {
            // 若玩家直接提及当前赛季某张高费解锁核心（如 7 费解锁池中的目标），零硬编码锚定该高费目标
            if let Some(unlock_hero) = kb
                .season_rules
                .seven_cost_unlocks
                .keys()
                .find(|k| trimmed.contains(k.as_str()))
            {
                let primary_tr = kb
                    .get_champion(unlock_hero)
                    .and_then(|c| {
                        let min_bps = kb.non_unique_trait_min_breakpoints();
                        c.traits.iter().find(|t| min_bps.contains_key(*t)).cloned()
                    });
                board.base_intent = BaseStrategyIntent {
                    target_trait: primary_tr,
                    target_carry: Some(unlock_hero.clone()),
                    source_note: "玩家对话指定高费解锁目标".to_string(),
                    user_explicit: true,
                    auto_committed_lock: true,
                    committed_deck_id: None,
                };
                notes.push(format!("已锚定高费解锁目标：【{unlock_hero}】（8级优先稳血过渡防暴毙）"));
            } else if (trimmed.contains("高费") || trimmed.contains("九五") || trimmed.contains("上9"))
                && !board.base_intent.is_active()
            {
                // 动态挑选当前赛季契合玩家装备属性的最高上限 5 费核心作为远期锚点
                let arch = MetaAdvisor::infer_item_archetype(kb, board);
                if let Some(high_c) = pick_best_cost_holder_for_archetype(kb, board, &ScoutLedger::default(), arch, 5)
                    .into_iter()
                    .next()
                {
                    let tr = kb.get_champion(&high_c).and_then(|c| c.traits.first().cloned());
                    board.base_intent = BaseStrategyIntent {
                        target_trait: tr,
                        target_carry: Some(high_c.clone()),
                        source_note: "玩家指定高费运营路线".to_string(),
                        user_explicit: true,
                        auto_committed_lock: false,
                        committed_deck_id: None,
                    };
                    notes.push(format!("已设定高费运营方针（远期上限【{high_c}】，8级先用同装4费卡锁血）"));
                }
            }
        }
    }

    notes
}

/// Sub-400-Token 极简 System Prompt（遵循 Mario Zechner `pi-agent-core` 哲学：规则极简，事实全由 4 个只读工具按需拉取）
pub fn build_pi_system_prompt(kb: &KnowledgeBase) -> String {
    let season_label = if kb.season_rules.season_name.is_empty() {
        kb.season_rules.season_id.as_str()
    } else {
        kb.season_rules.season_name.as_str()
    };
    format!(
        "你是《云顶之弈》({season_label})极简实战决策Agent。严禁编造不在工具返回中的英雄/羁绊/海克斯。\n\
         按需调用4个只读工具获取事实：eval_power_and_econ(敌我战力分对比/容错波数/利息与可卖卡)、query_meta_comps(阵容与8级同装4费过渡核)、query_season_data(海克斯/棋子/高费解锁规则)、solve_trait_graph(多羁绊拼图桥梁卡与动态羁绊叠层司机)。\n\
         输出格式铁律（绝不输出多余寒暄或长段落）：\n\
         1. 若当前处于【海克斯强化选择】：仅输出2行：\n\
         【首选强化】★ <候选原名> (<左/中/右>)\n\
         【选择理由】<结合当前战力比/经济/主线的一句话理由，并点明避坑项>\n\
         2. 普通回合：严格只输出以下4行（每行≤44字）：\n\
         【方向】<主玩体系与核心C；冲高费阵在8级战力比<1.0时必须指名同装4费打工核过渡>\n\
         【留/买】<本轮商店必买牌 + 升级途中顺手预留的低费桥梁/卡对手3★牌>\n\
         【卖牌】<凑整十利息可卖的具体非核心散牌，或不卡息全留>\n\
         【节奏】<基于战力比与容错波数：卡息拉几级 / 下探搜二星稳血线 / 质量达标停手上人口>\n\
         3. 若是【玩家对话提问】：先加1行 `【答复】<一句话直答>`，再附上述4行。"
    )
}

/// 4 个 100% 跨赛季零硬编码只读原子工具的 OpenAI Function Calling Schema
pub fn pi_tool_schemas() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "eval_power_and_econ",
                "description": "计算我方客观战力分 vs 已观测对手战力分(相对战力比)、真实剩余容错波数、整十利息差额与可卖散牌清单、升级所需金币及当前商店费率概率。",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "query_meta_comps",
                "description": "检索当前赛季 OP.GG+Blitz 最契合盘面与来牌爆装的阵容，并动态找出同装备属性的无同行 4 费 8 级稳血过渡打工核心。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "keyword": {
                            "type": "string",
                            "description": "可选过滤关键词（羁绊名或英雄名），留空则按当前盘面契合度返回Top3"
                        }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "query_season_data",
                "description": "查询当前激活赛季的海克斯强化原版描述、弈子技能面板、羁绊层级、以及高费解锁/动态羁绊/棱彩任务规则。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "keywords": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "要查询的海克斯名、英雄名、羁绊名或规则关键词列表"
                        }
                    },
                    "required": ["keywords"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "solve_trait_graph",
                "description": "通用图论羁绊求解器：1) 硬锁主力求解凑满 K 个非单人羁绊的最优高战力拼图与低费预留桥梁卡；2) 求解本局动态随机名单羁绊的最大羁绊重叠过渡核与高频攻击叠层带装司机。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target_level": {
                            "type": "integer",
                            "description": "目标登场人口数(6~10，默认9)"
                        },
                        "min_non_unique_traits": {
                            "type": "integer",
                            "description": "要求凑满的非单人激活羁绊数(默认9)"
                        }
                    }
                }
            }
        }),
    ]
}

pub struct PiToolContext<'a> {
    pub kb: &'a KnowledgeBase,
    pub board: &'a BoardState,
    pub ledger: &'a ScoutLedger,
    pub matchmaking: &'a MatchmakingTracker,
    pub meta_report: &'a DynamicMetaReport,
    pub power_weights: &'a CalibratedPowerWeights,
}

/// 毫秒级零副作用执行 4 个只读原子工具（100% 零硬编码，纯当前赛季数据与数学图论计算）
pub fn execute_pi_tool(ctx: &PiToolContext<'_>, tool_name: &str, args_json: &str) -> String {
    let args: Value = serde_json::from_str(args_json).unwrap_or_else(|_| json!({}));
    match tool_name {
        "eval_power_and_econ" => exec_eval_power_and_econ(ctx),
        "query_meta_comps" => {
            let kw = args
                .get("keyword")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            exec_query_meta_comps(ctx, kw)
        }
        "query_season_data" => {
            let mut kws: Vec<String> = args
                .get("keywords")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if kws.is_empty()
                && let Some(single) = args.get("keyword").and_then(|v| v.as_str())
                && !single.trim().is_empty()
            {
                kws.push(single.trim().to_string());
            }
            exec_query_season_data(ctx, &kws)
        }
        "solve_trait_graph" => {
            let target_lvl = args
                .get("target_level")
                .and_then(|v| v.as_u64())
                .unwrap_or(9)
                .clamp(5, 10) as usize;
            let min_traits = args
                .get("min_non_unique_traits")
                .and_then(|v| v.as_u64())
                .unwrap_or(target_lvl as u64)
                .clamp(3, 12) as usize;
            exec_solve_trait_graph(ctx, target_lvl, min_traits)
        }
        other => json!({ "error": format!("未知工具: {other}") }).to_string(),
    }
}

fn compute_power_comparison(ctx: &PiToolContext<'_>) -> (BoardPowerScore, f32, String, f32) {
    let ally_p = CombatSimulator::score_ally_board(ctx.kb, ctx.board, ctx.power_weights);
    if let Some((cnt, avg_p, max_p, top_list)) = ctx.matchmaking.observed_opponent_power_stats() {
        let ratio = (ally_p.total_score / avg_p.max(1.0) * 100.0).round() / 100.0;
        let sample_str = top_list
            .iter()
            .take(3)
            .map(|(n, s)| format!("{n}:{s:.0}"))
            .collect::<Vec<_>>()
            .join(", ");
        let note = format!("已测{cnt}名对手(均{avg_p:.1} / 最高{max_p:.1} | {sample_str})");
        (ally_p, avg_p, note, ratio)
    } else {
        let base_p = CombatSimulator::stage_baseline_power(
            ctx.kb,
            &ctx.board.stage,
            ctx.board.level,
            ctx.power_weights,
        );
        let ratio = (ally_p.total_score / base_p.max(1.0) * 100.0).round() / 100.0;
        let note = format!("阶段Lv.{}期望基准({base_p:.1})", ctx.board.level);
        (ally_p, base_p, note, ratio)
    }
}

/// 精确计算当前备战席可安全出售以凑整十利息的非核心散牌清单
pub fn find_sellable_non_core_units(
    kb: &KnowledgeBase,
    board: &BoardState,
    meta_report: &DynamicMetaReport,
) -> (i32, Vec<(String, u8)>, Vec<String>) {
    let max_int = board
        .inferred_max_interest
        .unwrap_or(kb.season_rules.econ_rules.base_max_interest)
        .max(5);
    let cap_gold = max_int * 10;
    let next_bracket = if board.inferred_disable_interest || board.gold >= cap_gold {
        0
    } else {
        ((board.gold / 10) + 1) * 10
    };
    let gold_needed_for_next_ten = if next_bracket > board.gold {
        next_bracket - board.gold
    } else {
        0
    };

    let mut protected: BTreeSet<String> = BTreeSet::new();
    for h in &meta_report.priority_hold_units {
        protected.insert(h.name.clone());
    }
    if let Some(top) = meta_report.top_recommendations.first() {
        for fu in &top.deck.final_units {
            protected.insert(fu.name.clone());
        }
    }
    if let Some(ref tc) = board.base_intent.target_carry {
        protected.insert(tc.clone());
    }
    for members in board.match_dynamic_traits.values() {
        for m in members {
            protected.insert(m.clone());
        }
    }

    let owned = board.owned_unit_copies();
    let mut sellable: Vec<(String, u8)> = Vec::new();
    let mut keep_on_bench: Vec<String> = Vec::new();

    for b in &board.bench_units {
        let copies = owned.get(b).copied().unwrap_or(1);
        let cost = kb.get_champion(b).map(|c| c.cost).unwrap_or(1);
        if protected.contains(b) || copies >= 2 || cost >= 5 {
            if !keep_on_bench.contains(b) {
                keep_on_bench.push(b.clone());
            }
        } else {
            sellable.push((b.clone(), cost));
        }
    }
    (gold_needed_for_next_ten, sellable, keep_on_bench)
}

/// 零硬编码：从当前赛季 `champions.json` 动态挑选与指定装备流派最契合且无同行的 `target_cost` 费打工/上限带装核心
pub fn pick_best_cost_holder_for_archetype(
    kb: &KnowledgeBase,
    board: &BoardState,
    ledger: &ScoutLedger,
    archetype: ItemArchetype,
    target_cost: u8,
) -> Vec<String> {
    let mut active_set: BTreeSet<&str> = board.active_traits.keys().map(|s| s.as_str()).collect();
    if let Some(ref t) = board.base_intent.target_trait {
        active_set.insert(t.as_str());
    }
    let owned = board.owned_unit_copies();

    let mut cands: Vec<(i32, String)> = Vec::new();
    for ch in kb.champions.iter().filter(|c| c.cost == target_cost) {
        let enemy_cnt = ledger.get_count(&ch.name);
        if enemy_cnt >= 4 {
            continue;
        }
        let compat = match archetype {
            ItemArchetype::PhysicalCarry => ch.damage_type != "magic" && ch.range >= 3,
            ItemArchetype::MagicCaster => ch.damage_type == "magic" || ch.damage_type == "mixed",
            ItemArchetype::MeleeBruiser => ch.range <= 2 && ch.targeting_pattern != "pure_tank",
            ItemArchetype::FlexibleTankOrAny => true,
        };
        if !compat {
            continue;
        }
        let shared_tr = ch
            .traits
            .iter()
            .filter(|t| active_set.contains(t.as_str()))
            .count() as i32;
        let has_copy = i32::from(
            owned.get(&ch.name).copied().unwrap_or(0) > 0 || board.shop_cards.contains(&ch.name),
        );
        let in_meta = i32::from(kb.opgg_decks.iter().any(|d| {
            d.final_units
                .iter()
                .any(|u| u.name == ch.name && (u.is_core || !u.items.is_empty()))
        }));
        let score = has_copy * 30 + shared_tr * 16 + in_meta * 12 - enemy_cnt * 6;
        cands.push((score, ch.name.clone()));
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0));
    cands.into_iter().take(2).map(|(_, n)| n).collect()
}

fn exec_eval_power_and_econ(ctx: &PiToolContext<'_>) -> String {
    let (ally_p, ref_p, ref_note, ratio) = compute_power_comparison(ctx);
    let wp_hint = (50.0 + (ratio.max(0.25).ln() * 38.0)).clamp(12.0, 92.0);
    let surv = CombatSimulator::evaluate_survival_tolerance(ctx.kb, ctx.board, Some(wp_hint));
    let xp_dyn = EconomyEngine::resolve_xp_dynamics(ctx.kb, ctx.board);
    let (gap_to_ten, sellable, keep_bench) =
        find_sellable_non_core_units(ctx.kb, ctx.board, ctx.meta_report);

    let hold_whitelist: Vec<String> = ctx
        .meta_report
        .priority_hold_units
        .iter()
        .map(|u| u.name.clone())
        .collect();
    let denial_locks: Vec<String> = ctx
        .matchmaking
        .predict_next_opponents()
        .denial_targets
        .iter()
        .map(|d| d.unit_name.clone())
        .collect();
    let pve_knapsack =
        EconomyEngine::evaluate_pve_interest(ctx.kb, ctx.board, &hold_whitelist, &denial_locks);

    let sellable_sum: i32 = sellable.iter().map(|(_, c)| *c as i32).sum();
    let sell_advice = if let Some(ref pve_plan) = pve_knapsack {
        format!("{} ({})", pve_plan.headline, pve_plan.detail_advice)
    } else if gap_to_ten > 0 && gap_to_ten <= 4 && sellable_sum >= gap_to_ten {
        let mut acc = 0;
        let mut picks = Vec::new();
        for (n, c) in &sellable {
            if acc < gap_to_ten {
                picks.push(format!("{n}({c}G)"));
                acc += *c as i32;
            }
        }
        format!(
            "差{gap_to_ten}G进下一整十利息档，可卖备战席非核心 [{}] 吃满利息",
            picks.join("+")
        )
    } else if !sellable.is_empty() && surv.tier.is_emergency_or_worse() {
        format!(
            "紧急锁血期可卖非核心杂牌 [{}] 腾+{}G搜二星",
            sellable
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join("/"),
            sellable_sum
        )
    } else {
        "当前无需卖牌凑息，保留在场与核心对子".to_string()
    };

    let lvl_key = ctx.board.level.clamp(2, 10).to_string();
    let odds = ctx
        .kb
        .season_rules
        .shop_odds
        .get(&lvl_key)
        .cloned()
        .unwrap_or_default();

    let denial: Vec<String> = ctx
        .matchmaking
        .predict_next_opponents()
        .denial_targets
        .into_iter()
        .map(|d| format!("{}正追3★{}({}/9)→必扣{}张", d.opponent_name, d.unit_name, d.enemy_copies, d.copies_you_must_hold))
        .collect();

    json!({
        "stage": ctx.board.stage,
        "level": ctx.board.level,
        "gold": ctx.board.gold,
        "hp": ctx.board.hp,
        "streak": ctx.board.streak_count,
        "ally_power_score": ally_p.total_score,
        "ally_power_breakdown": {
            "unit": ally_p.unit_power,
            "item": ally_p.item_power,
            "trait": ally_p.trait_power
        },
        "enemy_reference_power": ref_p,
        "enemy_reference_source": ref_note,
        "relative_power_ratio": ratio,
        "survival_tolerance_waves": surv.expected_tolerance_lives,
        "expected_loss_hp": surv.expected_loss_dmg,
        "max_wipeout_hp": surv.max_wipeout_dmg,
        "allowed_roll_gold_floor": surv.allowed_roll_gold_floor,
        "is_pve_round": surv.is_pve_breather,
        "xp_to_next_level": ctx.board.xp_to_next_level_gold,
        "buy_xp_rate": format!("{}G={}XP(每轮被动+{}XP)", xp_dyn.buy_gold_cost, xp_dyn.buy_xp_gain, xp_dyn.passive_xp_per_round),
        "interest_sell_analysis": sell_advice,
        "protected_bench": keep_bench,
        "quality_gate": {
            "badge": ctx.meta_report.quality_gate.status_badge,
            "verdict": ctx.meta_report.quality_gate.action_verdict
        },
        "shop_odds_pct": odds,
        "denial_three_star_alerts": denial,
    })
    .to_string()
}

fn exec_query_meta_comps(ctx: &PiToolContext<'_>, keyword: &str) -> String {
    let arch = MetaAdvisor::infer_item_archetype(ctx.kb, ctx.board);
    let bridge_4cost_holders =
        pick_best_cost_holder_for_archetype(ctx.kb, ctx.board, ctx.ledger, arch, 4);

    let mut recs: Vec<Value> = ctx
        .meta_report
        .top_recommendations
        .iter()
        .filter(|r| {
            keyword.is_empty()
                || r.deck.name_cn.contains(keyword)
                || r.deck.final_units.iter().any(|u| u.name.contains(keyword))
        })
        .map(|r| {
            let cores: Vec<String> = r
                .deck
                .final_units
                .iter()
                .filter(|u| u.is_core || !u.items.is_empty())
                .map(|u| {
                    if u.items.is_empty() {
                        format!("{}★{}", u.tier, u.name)
                    } else {
                        format!("{}★{}[{}]", u.tier, u.name, u.items.join("+"))
                    }
                })
                .collect();
            json!({
                "name": r.deck.name_cn,
                "source": r.deck.source,
                "fit_pct": r.match_percent,
                "core_units_and_bis": cores,
                "shop_buy_now": r.shop_buy_now,
                "why": r.why_this_deck,
            })
        })
        .collect();

    if recs.is_empty() && !keyword.is_empty() {
        for dk in ctx.kb.build_all_season_candidate_decks() {
            if dk.name_cn.contains(keyword)
                || dk.final_units.iter().any(|u| u.name.contains(keyword))
            {
                let cores: Vec<String> = dk
                    .final_units
                    .iter()
                    .filter(|u| u.is_core || !u.items.is_empty())
                    .map(|u| format!("{}★{}", u.tier, u.name))
                    .collect();
                recs.push(json!({
                    "name": dk.name_cn,
                    "source": dk.source,
                    "core_units_and_bis": cores,
                    "playstyle": dk.playstyle_tags,
                }));
                if recs.len() >= 3 {
                    break;
                }
            }
        }
    }

    json!({
        "committed_direction": ctx.meta_report.active_strategy_label,
        "item_archetype": arch.label(),
        "immediate_craft": ctx.meta_report.comp_direction.immediate_craft_instruction,
        "lv8_same_item_4cost_stabilizers": bridge_4cost_holders,
        "recommended_comps": recs,
    })
    .to_string()
}

fn exec_query_season_data(ctx: &PiToolContext<'_>, keywords: &[String]) -> String {
    let mut augments_hit = Vec::new();
    let mut champs_hit = Vec::new();
    let mut traits_hit = Vec::new();
    let mut rules_hit = Vec::new();

    let effective_kws: Vec<String> = if keywords.is_empty() {
        let mut auto_kws = ctx.board.pending_augment_choices.clone();
        if let Some(ref tc) = ctx.board.base_intent.target_carry {
            auto_kws.push(tc.clone());
        }
        for k in ctx.kb.season_rules.dynamic_roster_traits.keys() {
            auto_kws.push(k.clone());
        }
        auto_kws
    } else {
        keywords.to_vec()
    };

    for kw in &effective_kws {
        for aug in &ctx.kb.augments {
            if aug.name.contains(kw) && augments_hit.len() < 6 {
                augments_hit.push(json!({
                    "name": aug.name,
                    "desc": aug.desc
                }));
            }
        }
        for ch in &ctx.kb.champions {
            if ch.name.contains(kw) && champs_hit.len() < 6 {
                champs_hit.push(json!({
                    "name": ch.name,
                    "cost": ch.cost,
                    "traits": ch.traits,
                    "damage_type": ch.damage_type,
                    "range": ch.range,
                    "skill": truncate_chars(&ch.skill_desc, 90)
                }));
            }
        }
        for tr in &ctx.kb.traits {
            if tr.name.contains(kw) && traits_hit.len() < 5 {
                traits_hit.push(json!({
                    "name": tr.name,
                    "desc": truncate_chars(&tr.desc, 120)
                }));
            }
        }
        for (uname, ur) in &ctx.kb.season_rules.seven_cost_unlocks {
            if uname.contains(kw) || ur.condition.contains(kw) {
                rules_hit.push(json!({
                    "type": "high_cost_unlock",
                    "unit": uname,
                    "min_level": ur.min_level,
                    "non_unique_traits_required": ur.non_unique_traits_required,
                    "first_shop_guaranteed": ur.first_shop_guaranteed,
                    "condition": ur.condition,
                    "tips": ur.tips
                }));
            }
        }
        for (dname, dr) in &ctx.kb.season_rules.dynamic_roster_traits {
            if dname.contains(kw) || dr.unlocks_champion.contains(kw) {
                rules_hit.push(json!({
                    "type": "dynamic_roster_trait",
                    "trait": dname,
                    "breakpoints": dr.breakpoints,
                    "fixed_members": dr.fixed_members,
                    "stack_mechanic": dr.stack_mechanic,
                    "unlocks_champion": dr.unlocks_champion,
                    "unlock_proc_target": dr.unlock_proc_target,
                    "item_synergy_hint": dr.item_synergy_hint
                }));
            }
        }
    }

    // 若当前存在海克斯三选一，附带本地语义打分供 Agent 交叉核验
    let aug_eval: Vec<Value> = ctx
        .meta_report
        .augment_advisor
        .options
        .iter()
        .map(|o| {
            json!({
                "slot": o.slot_label,
                "name": o.name,
                "category": o.category_badge,
                "score": o.score,
                "reason": o.reason
            })
        })
        .collect();

    json!({
        "season": ctx.kb.season_rules.season_id,
        "season_name": ctx.kb.season_rules.season_name,
        "augments": augments_hit,
        "augment_choices_evaluation": aug_eval,
        "champions": champs_hit,
        "traits": traits_hit,
        "special_rules": rules_hit,
    })
    .to_string()
}

fn exec_solve_trait_graph(
    ctx: &PiToolContext<'_>,
    target_level: usize,
    min_non_unique_traits: usize,
) -> String {
    // 1. 动态随机名单羁绊求解（零硬编码：遍历当前赛季配置的 dynamic_roster_traits）
    let mut dynamic_plans = Vec::new();
    for (dyn_tr, rule) in &ctx.kb.season_rules.dynamic_roster_traits {
        let mut members = ctx
            .board
            .match_dynamic_traits
            .get(dyn_tr)
            .cloned()
            .unwrap_or_default();
        if members.is_empty() {
            // 若尚未录入本局随机名单，检查玩家已持有+商店中是否有固定成员并提示录入方式
            for fm in &rule.fixed_members {
                if !members.contains(fm) {
                    members.push(fm.clone());
                }
            }
        }
        let proc_now = ctx
            .board
            .dynamic_trait_proc_counts
            .get(dyn_tr)
            .copied()
            .unwrap_or(0);
        if let Some(plan) = ctx.kb.solve_dynamic_roster_plan(dyn_tr, &members) {
            dynamic_plans.push(json!({
                "trait": plan.trait_name,
                "known_roster": plan.roster_units,
                "best_overlap_core": plan.best_core_units,
                "bridge_units_1_to_4_cost": plan.bridge_units,
                "activated_synergies": plan.activated_synergies,
                "best_high_freq_backline_driver": plan.best_backline_driver,
                "best_frontline_holder": plan.best_frontline_driver,
                "current_procs": proc_now,
                "unlock_target_procs": rule.unlock_proc_target,
                "unlocks_unit": rule.unlocks_champion,
            }));
        } else {
            dynamic_plans.push(json!({
                "trait": dyn_tr,
                "note": format!("可在悬浮窗对话输入本局随机{}成员名字，自动求解最大羁绊重叠过渡核与叠层带装人", dyn_tr),
                "current_procs": proc_now,
                "unlock_target_procs": rule.unlock_proc_target,
            }));
        }
    }

    // 2. 硬锁场上带装/二星核心支柱，求解目标人口凑满 min_non_unique_traits 个非单人羁绊的最优高战力拼图与低费桥梁卡
    let mut locked_pillars: Vec<String> = ctx
        .board
        .ally_units
        .iter()
        .filter(|u| u.star >= 2 || !u.items.is_empty() || u.is_designated_carry)
        .map(|u| u.name.clone())
        .collect();
    if let Some(ref tc) = ctx.board.base_intent.target_carry
        && ctx.kb.get_champion(tc).is_some_and(|c| c.cost <= 5)
        && !locked_pillars.contains(tc)
    {
        locked_pillars.push(tc.clone());
    }
    let owned_names: Vec<String> = ctx.board.owned_unit_copies().into_keys().collect();
    let puzzle = ctx.kb.solve_combat_weighted_trait_puzzle(
        &locked_pillars,
        &owned_names,
        &ctx.board.active_traits,
        &ctx.board.match_dynamic_traits,
        target_level,
        min_non_unique_traits,
    );

    let stage_major = ctx
        .board
        .stage
        .chars()
        .next()
        .and_then(|c| c.to_digit(10))
        .unwrap_or(2);
    let pve_zero_risk_tip = if target_level >= 9 && stage_major <= 4 {
        Some("若4-7野怪回合经济够拉9，可在4-7野怪轮0掉血风险摆满拼图安全触发解锁，5-1开战前再换回二星高费前排保战力")
    } else {
        None
    };

    json!({
        "target_level": puzzle.team_slots,
        "current_active_non_unique_traits_count": puzzle.current_active_non_unique.len(),
        "current_active_non_unique_traits": puzzle.current_active_non_unique,
        "solved_high_combat_roster": puzzle.solved_roster,
        "solved_active_traits": puzzle.solved_active_traits,
        "pre_hold_low_cost_bridges": puzzle.missing_low_cost_fillers,
        "pve_zero_risk_unlock_window": pve_zero_risk_tip,
        "dynamic_roster_solutions": dynamic_plans,
    })
    .to_string()
}

/// 本地零硬编码毫秒级合成标准决策卡片（既是无 API Key 模式下的完整决策输出，也是 LLM 流式返回前的零延迟首帧底座！）
pub fn synthesize_local_pi_decision(
    ctx: &PiToolContext<'_>,
    trigger: &PiAgentTrigger,
    chat_notes: &[String],
) -> PiTurnDecision {
    let (ally_p, ref_p, _ref_note, ratio) = compute_power_comparison(ctx);
    let wp_hint = (50.0 + (ratio.max(0.25).ln() * 38.0)).clamp(12.0, 92.0);
    let surv = CombatSimulator::evaluate_survival_tolerance(ctx.kb, ctx.board, Some(wp_hint));
    let arch = MetaAdvisor::infer_item_archetype(ctx.kb, ctx.board);

    // 1. 海克斯强化三选一激活态：直接输出 ★ 首选强化 + 理由
    let is_aug_mode = matches!(trigger, PiAgentTrigger::AugmentPopup(_))
        || (ctx.meta_report.augment_advisor.is_active
            && !ctx.board.pending_augment_choices.is_empty());

    let ( mut aug_pick_line, mut aug_reason_line ) = (String::new(), String::new());
    if is_aug_mode && !ctx.meta_report.augment_advisor.options.is_empty() {
        let opts = &ctx.meta_report.augment_advisor.options;
        let top = &opts[0];
        let trap = opts
            .iter()
            .find(|o| o.verdict == AugmentPickVerdict::AvoidTrap);
        aug_pick_line = format!("★ 首选【{}】({}) · {}", top.name, top.slot_label, top.category_badge);
        aug_reason_line = if let Some(tr) = trap {
            format!("{}；避坑不拿【{}】", top.reason, tr.name)
        } else if let Some(sec) = opts.get(1) {
            format!("{}（次选【{}】）", top.reason, sec.name)
        } else {
            top.reason.clone()
        };
    }

    // 2. 【方向】行：若冲高费/解锁目标且在 Lv.7/8 相对战力比偏低，自动提示同装备属性 4 费打工稳血核心
    let target_high_cost = ctx
        .board
        .base_intent
        .target_carry
        .as_ref()
        .and_then(|tc| ctx.kb.get_champion(tc))
        .filter(|c| c.cost >= 5);

    let craft_short = ctx
        .meta_report
        .comp_direction
        .immediate_craft_instruction
        .as_deref()
        .and_then(|s| s.split('】').next())
        .map(|s| format!(" · {}】", s.trim_start_matches("⚒️ ")))
        .unwrap_or_default();

    let line_direction = if let Some(hc) = target_high_cost {
        let bridge_4 = pick_best_cost_holder_for_archetype(ctx.kb, ctx.board, ctx.ledger, arch, 4);
        let bridge_tip = if ctx.board.level <= 8 && !bridge_4.is_empty() {
            format!(" → Lv.8先用同装4费【{}】2★打工稳血再上9", bridge_4.join("/"))
        } else {
            String::new()
        };
        format!("高费目标【{}】{}{}", hc.name, bridge_tip, craft_short)
    } else if let Some(top) = ctx.meta_report.top_recommendations.first() {
        format!(
            "主玩【{}】({}%){}",
            top.deck.name_cn, top.match_percent, craft_short
        )
    } else {
        format!("按来牌灵活过渡（{}）", arch.label())
    };

    // 3. 【留/买】行：商店现牌必抓 + 高费多羁绊解锁低费桥梁卡 / 动态羁绊叠层司机 / 卡对手三星
    let mut hold_parts = Vec::new();
    if let Some(top) = ctx.meta_report.top_recommendations.first()
        && !top.shop_buy_now.is_empty()
    {
        hold_parts.push(format!("店抓[{}]", top.shop_buy_now.join("/")));
    }
    let next_opp = ctx.matchmaking.predict_next_opponents();
    for dt in next_opp.denial_targets.iter().take(1) {
        hold_parts.push(format!("🚨必卡对手3★{}({}张)", dt.unit_name, dt.copies_you_must_hold));
    }
    // 若目标在 7 费多羁绊解锁表，补充低费多羁绊桥梁预留提示
    if let Some(ref tc) = ctx.board.base_intent.target_carry
        && let Some(ur) = ctx.kb.season_rules.seven_cost_unlocks.get(tc)
        && ur.non_unique_traits_required >= 7
    {
        let owned_names: Vec<String> = ctx.board.owned_unit_copies().into_keys().collect();
        let puz = ctx.kb.solve_non_unique_trait_puzzle(
            &owned_names,
            &ctx.board.active_traits,
            &ctx.board.match_dynamic_traits,
            ur.min_level.max(9) as usize,
        );
        let bridges: Vec<String> = puz
            .missing_low_cost_fillers
            .iter()
            .take(3)
            .map(|(n, _, _)| n.clone())
            .collect();
        if !bridges.is_empty() {
            hold_parts.push(format!("顺留拼图[{}]", bridges.join("/")));
        }
    }
    // 若存在本局动态随机名单羁绊成员，补充高频叠层司机提示
    for (dyn_tr, members) in &ctx.board.match_dynamic_traits {
        if let Some(plan) = ctx.kb.solve_dynamic_roster_plan(dyn_tr, members)
            && let Some(driver) = plan.best_backline_driver.or(plan.best_frontline_driver)
        {
            hold_parts.push(format!("{dyn_tr}带装叠层[{driver}]"));
        }
    }
    if hold_parts.is_empty() {
        let holds: Vec<String> = ctx
            .meta_report
            .priority_hold_units
            .iter()
            .take(4)
            .map(|u| u.name.clone())
            .collect();
        if holds.is_empty() {
            hold_parts.push("商店暂无主线牌，禁买杂牌".to_string());
        } else {
            hold_parts.push(format!("只留核心[{}]", holds.join("/")));
        }
    }
    let line_hold_buy = hold_parts.join(" · ");

    // 4. 【卖牌】行：野怪回合 0-1 背包利息精算 + 常规回合凑整十利息可卖散牌
    let hold_whitelist: Vec<String> = ctx
        .meta_report
        .priority_hold_units
        .iter()
        .map(|u| u.name.clone())
        .collect();
    let denial_locks: Vec<String> = next_opp
        .denial_targets
        .iter()
        .map(|d| d.unit_name.clone())
        .collect();
    let (gap_to_ten, sellable, _) =
        find_sellable_non_core_units(ctx.kb, ctx.board, ctx.meta_report);
    let sellable_sum: i32 = sellable.iter().map(|(_, c)| *c as i32).sum();
    let line_sell = if let Some(pve_plan) =
        EconomyEngine::evaluate_pve_interest(ctx.kb, ctx.board, &hold_whitelist, &denial_locks)
    {
        pve_plan.headline
    } else if gap_to_ten > 0 && gap_to_ten <= 4 && sellable_sum >= gap_to_ten {
        let mut acc = 0;
        let mut picks = Vec::new();
        for (n, _) in &sellable {
            let c = ctx.kb.get_champion(n).map(|x| x.cost as i32).unwrap_or(1);
            if acc < gap_to_ten {
                picks.push(n.clone());
                acc += c;
            }
        }
        format!(
            "卖备战席 [{}] 凑 {}G 整十吃满利息",
            picks.join("/"),
            ctx.board.gold + acc
        )
    } else if !sellable.is_empty() && surv.tier.is_emergency_or_worse() {
        format!(
            "容错紧迫：卖杂牌 [{}] 换钱提二星",
            sellable
                .iter()
                .take(3)
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join("/")
        )
    } else {
        "不卡整十利息，核心与对子全留".to_string()
    };

    // 5. 【节奏】行：融合相对战力比 R_power × 真实容错波数 L_tol × 质量停手门禁
    let xp_dyn = EconomyEngine::resolve_xp_dynamics(ctx.kb, ctx.board);
    let line_tempo = if surv.tier == crate::combat_sim::SurvivalUrgencyTier::LastStandAllIn
        && !surv.is_pve_breather
    {
        format!(
            "0容错生死线(败-{}即死)：花光 {}G 至 0G 梭哈二星保命！",
            surv.max_wipeout_dmg, ctx.board.gold
        )
    } else if surv.tier.is_emergency_or_worse() && !surv.is_pve_breather {
        format!(
            "战力比{ratio:.2}·仅余{:.1}波容错：破50G下探至{}G搜二星稳血",
            surv.expected_tolerance_lives, surv.allowed_roll_gold_floor
        )
    } else if ratio < 0.86 && ctx.board.level >= 7 && !surv.is_pve_breather {
        format!(
            "战力偏弱({:.0} vs 均{:.0})：禁硬拉9，先在Lv.{}下探30G补二星主坦/打工C",
            ally_p.total_score, ref_p, ctx.board.level
        )
    } else {
        let xp_note = if xp_dyn.forbid_buy_xp_now(ctx.board.xp_to_next_level_gold) {
            format!(" · 差{}XP禁按F等自动升", ctx.board.xp_to_next_level_gold)
        } else {
            String::new()
        };
        format!(
            "{}（战力比{ratio:.2}·容错{:.1}波{xp_note}）",
            ctx.meta_report.quality_gate.status_badge, surv.expected_tolerance_lives
        )
    };

    let chat_reply = match trigger {
        PiAgentTrigger::UserChat(_) => {
            if !chat_notes.is_empty() {
                Some(chat_notes.join("；"))
            } else {
                Some(format!(
                    "当前战力 {:.0}(比值{ratio:.2})，容错 {:.1} 波：{}",
                    ally_p.total_score, surv.expected_tolerance_lives, line_tempo
                ))
            }
        }
        _ => None,
    };

    let raw_text = if is_aug_mode && !aug_pick_line.is_empty() {
        format!("【首选强化】{aug_pick_line}\n【选择理由】{aug_reason_line}")
    } else if let Some(ref cr) = chat_reply {
        format!(
            "【答复】{cr}\n【方向】{line_direction}\n【留/买】{line_hold_buy}\n【卖牌】{line_sell}\n【节奏】{line_tempo}"
        )
    } else {
        format!(
            "【方向】{line_direction}\n【留/买】{line_hold_buy}\n【卖牌】{line_sell}\n【节奏】{line_tempo}"
        )
    };

    PiTurnDecision {
        trigger_kind: trigger.label().to_string(),
        stage: ctx.board.stage.clone(),
        is_augment_choice: is_aug_mode && !aug_pick_line.is_empty(),
        augment_pick_line: aug_pick_line,
        augment_reason_line: aug_reason_line,
        line_direction,
        line_hold_buy,
        line_sell,
        line_tempo,
        chat_reply,
        raw_text,
        tools_invoked: vec![
            "eval_power_and_econ".into(),
            "query_meta_comps".into(),
        ],
        ally_power: ally_p.total_score,
        ref_enemy_power: ref_p,
        power_ratio: ratio,
        tolerance_lives: surv.expected_tolerance_lives,
    }
}

/// 将 LLM 最终输出的极简文本解析覆写到 `PiTurnDecision`（未命中的行自动保留本地零硬编码精确值防漏项）
pub fn parse_llm_text_into_decision(base: &PiTurnDecision, llm_text: &str) -> PiTurnDecision {
    let mut out = base.clone();
    out.raw_text = llm_text.trim().to_string();

    for raw_line in llm_text.lines() {
        let line = raw_line.trim().trim_start_matches(['-', '*', '•', ' ']);
        if line.is_empty() {
            continue;
        }
        if let Some(v) = strip_tag_prefix(line, &["【首选强化】", "首选强化：", "首选强化:"]) {
            out.is_augment_choice = true;
            out.augment_pick_line = v;
        } else if let Some(v) = strip_tag_prefix(line, &["【选择理由】", "选择理由：", "选择理由:"]) {
            out.augment_reason_line = v;
        } else if let Some(v) = strip_tag_prefix(line, &["【答复】", "答复：", "答复:"]) {
            out.chat_reply = Some(v);
        } else if let Some(v) = strip_tag_prefix(line, &["【方向】", "方向：", "方向:"]) {
            out.line_direction = v;
        } else if let Some(v) = strip_tag_prefix(line, &["【留/买】", "【留·买】", "【留牌】", "留/买：", "留/买:"]) {
            out.line_hold_buy = v;
        } else if let Some(v) = strip_tag_prefix(line, &["【卖牌】", "卖牌：", "卖牌:"]) {
            out.line_sell = v;
        } else if let Some(v) = strip_tag_prefix(line, &["【节奏】", "节奏：", "节奏:"]) {
            out.line_tempo = v;
        }
    }
    out
}

fn strip_tag_prefix(line: &str, prefixes: &[&str]) -> Option<String> {
    for p in prefixes {
        if let Some(rest) = line.strip_prefix(p) {
            let cleaned = rest.trim().trim_start_matches([':', '：']).trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

/// 构建本轮发给 Pi Agent 的极简状态触发提示词（控制单轮输入 < 220 Tokens）
pub fn build_turn_user_prompt(
    ctx: &PiToolContext<'_>,
    trigger: &PiAgentTrigger,
    chat_notes: &[String],
) -> String {
    let traits_str = if ctx.board.active_traits.is_empty() {
        "无".to_string()
    } else {
        ctx.board
            .active_traits
            .iter()
            .map(|(k, v)| format!("{v}{k}"))
            .collect::<Vec<_>>()
            .join("/")
    };
    let items_all = ctx.board.all_available_items();
    let items_str = if items_all.is_empty() {
        "无".to_string()
    } else {
        items_all.join("+")
    };
    let shop_str = if ctx.board.shop_cards.is_empty() {
        "空".to_string()
    } else {
        ctx.board.shop_cards.join("/")
    };
    let bench_str = if ctx.board.bench_units.is_empty() {
        "空".to_string()
    } else {
        ctx.board.bench_units.join("/")
    };
    let intent_str = ctx.board.base_intent.summary_label();

    let header = format!(
        "[盘面 {}] Lv.{} | {}G | {}HP | 羁绊:{} | 商店:[{}] | 备战席:[{}] | 装备:[{}] | 当前意图:{}",
        ctx.board.stage,
        ctx.board.level,
        ctx.board.gold,
        ctx.board.hp,
        traits_str,
        shop_str,
        bench_str,
        items_str,
        intent_str
    );

    match trigger {
        PiAgentTrigger::AugmentPopup(choices) => format!(
            "{header}\n[事件:海克斯强化三选一] 候选: {}。请调用 query_season_data 与 eval_power_and_econ 给出2行【首选强化】与【选择理由】。",
            choices.join(" / ")
        ),
        PiAgentTrigger::UserChat(q) => {
            let note_str = if chat_notes.is_empty() {
                String::new()
            } else {
                format!("(系统已同步状态: {}) ", chat_notes.join("；"))
            };
            format!(
                "{header}\n[玩家对话] {note_str}玩家说：“{q}”。请按需调用工具核实战力/经济/羁绊图，输出【答复】+4行指令。"
            )
        }
        PiAgentTrigger::NewRound(st) => format!(
            "{header}\n[事件:进入新回合 {st}] 请调用 eval_power_and_econ 与 query_meta_comps(必要时 solve_trait_graph)，严格输出4行指令。"
        ),
        PiAgentTrigger::ManualRefresh => format!(
            "{header}\n[事件:刷新当前盘面决策] 请调用工具评估当前最优留买、卖牌吃息与升级/搜牌节奏，严格输出4行指令。"
        ),
    }
}

/// 运行完整 Pi 极简 Agent 循环：`while(tool_calls)` 最多 3 步本地零副作用工具探测 ➔ SSE 流式吐出最终 4 行极简结论
#[allow(clippy::too_many_arguments)]
pub fn run_pi_agent_loop<F, C>(
    cfg: &LlmConfig,
    proxy_url: &str,
    ctx: &PiToolContext<'_>,
    trigger: &PiAgentTrigger,
    chat_notes: &[String],
    history_messages: &[Value],
    image_jpeg_b64: Option<&str>,
    is_cancelled: C,
    mut on_progress: F,
) -> Result<(PiTurnDecision, String), String>
where
    F: FnMut(&PiTurnDecision),
    C: Fn() -> bool,
{
    let base_decision = synthesize_local_pi_decision(ctx, trigger, chat_notes);
    let user_prompt_txt = build_turn_user_prompt(ctx, trigger, chat_notes);

    if !LlmClient::is_configured(cfg) {
        on_progress(&base_decision);
        return Ok((base_decision, user_prompt_txt));
    }

    let sys_prompt = build_pi_system_prompt(ctx.kb);
    let mut messages: Vec<Value> = Vec::with_capacity(history_messages.len() + 8);
    messages.push(json!({ "role": "system", "content": sys_prompt }));
    messages.extend_from_slice(history_messages);

    // 仅最新一轮可选附带截图，历史轮次 100% 纯文本以命中 Prompt Cache
    let user_content = if let Some(b64) =
        image_jpeg_b64.filter(|_| LlmClient::supports_vision_input(&cfg.model))
    {
        json!([
            { "type": "text", "text": user_prompt_txt },
            { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
        ])
    } else {
        json!(user_prompt_txt)
    };
    messages.push(json!({ "role": "user", "content": user_content }));

    let tools = pi_tool_schemas();
    let mut invoked_tools = Vec::new();
    let mut got_direct_text: Option<String> = None;

    // Pi 核心循环：最多 3 轮工具按需调用
    for _step in 0..3 {
        if is_cancelled() {
            return Ok((base_decision, user_prompt_txt));
        }
        match LlmClient::chat_turn_with_tools(cfg, proxy_url, &messages, &tools) {
            Ok(LlmTurnOutcome::ToolCalls {
                assistant_msg,
                calls,
            }) => {
                messages.push(assistant_msg);
                for call in calls {
                    invoked_tools.push(call.name.clone());
                    let result_str = execute_pi_tool(ctx, &call.name, &call.arguments_json);
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": result_str,
                    }));
                }
            }
            Ok(LlmTurnOutcome::FinalText(txt)) => {
                got_direct_text = Some(txt);
                break;
            }
            Err(err) => {
                // 兼容不支持 tools 字段的第三方中转网关：自动预注入核心原子工具快照并切换纯流式输出
                if err.contains("400") || err.contains("tool") || err.contains("unsupport") {
                    let pre_econ = exec_eval_power_and_econ(ctx);
                    let pre_meta = exec_query_meta_comps(ctx, "");
                    let pre_season = exec_query_season_data(ctx, &[]);
                    invoked_tools.extend([
                        "eval_power_and_econ(fallback)".into(),
                        "query_meta_comps(fallback)".into(),
                    ]);
                    messages.push(json!({
                        "role": "user",
                        "content": format!("[工具事实快照]\neval_power_and_econ={pre_econ}\nquery_meta_comps={pre_meta}\nquery_season_data={pre_season}")
                    }));
                    break;
                } else {
                    return Err(err);
                }
            }
        }
    }

    let final_text = if let Some(txt) = got_direct_text {
        txt
    } else {
        LlmClient::chat_messages_stream(cfg, proxy_url, &messages, &is_cancelled, |partial| {
            let mut streaming_dec = parse_llm_text_into_decision(&base_decision, partial);
            if !invoked_tools.is_empty() {
                streaming_dec.tools_invoked = invoked_tools.clone();
            }
            on_progress(&streaming_dec);
        })?
    };

    let mut final_dec = parse_llm_text_into_decision(&base_decision, &final_text);
    if !invoked_tools.is_empty() {
        final_dec.tools_invoked = invoked_tools;
    }
    on_progress(&final_dec);
    Ok((final_dec, user_prompt_txt))
}

fn first_non_empty_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}
