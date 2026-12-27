# TFT Harness² 多 Agent 协同开发总控契约 (`AGENTS.md`)

本仓库采用 **「1 主控协调员 (Coordinator) + 3 正交领域专业 Subagents」** 架构进行迭代开发。所有参与本仓库的 Agent 必须无条件遵守以下全局准则与物理文件边界。

---

## 一、全局核心准则

1. **语言强制规范**：所有思考过程（Thought）、实施方案（Implementation Plan）、任务清单（Task List）与回复均须使用**中文**。
2. **工程哲学**：
   - **简洁至上（KISS）**：崇尚极简与高可维护性，拒绝过度工程化与无谓的防御性包装。
   - **第一性原理 & 事实为本**：一切推导基于代码事实与数学/物理规律；严禁硬编码特定赛季词条或固定掉血常数。
   - **纯视觉只读安全红线**：严禁任何进程内存读取（零 `OpenProcess`）与任何模拟键鼠操作。
3. **结构化开发流**：着手编码前须完成调研并厘清疑点，严格遵循「构思方案 → 提请审核 → 分解为具体任务」。

---

## 二、三专业 Agent 职责与独占文件所有权（零合并冲突路由表）

内置团队插件位于 `.agents/plugins/tft-dev-team/`。当需求涉及单一或多个领域时，主控协调 Agent 通过 `invoke_subagent` 按以下**互不重叠的物理文件边界**派发（多领域任务可并行派发）：

| 专业 Agent 名称 | 核心职责领域 | 独占可写文件白名单 | 关键领域铁律 |
| :--- | :--- | :--- | :--- |
| **`tft-ui-agent`** | `CPUI` 无框双窗口、极简穿透悬浮窗 HUD、主控 5 大 Tab、Win32 高分屏 `Per-Monitor DPI V2`、WGC 抓屏、`1280×720` 血条/装备切片与点选录模台 | `src/ui_overlay.rs`<br>`src/ui_tabs.rs`<br>`src/vision.rs`<br>`assets/` | 视图层零策略硬编码；所有 `.icon_only()` 按钮必带 `.tooltip(...)`；悬浮窗绝不吞游戏 `D/F` 焦点；Win32 API 必查 `windows 0.62` 签名 |
| **`tft-strategy-agent`** | 经济/经验曲线、兰彻斯特战力换怪与跨阶段逐轮掉血、整局单一 `MatchContext` 定阵防横跳、海克斯选择、卡池博弈、Pi 工具循环 | `src/pi_agent.rs`<br>`src/meta_advisor.rs`<br>`src/combat_sim.rs`<br>`src/economy.rs`<br>`src/matchmaking.rs`<br>`src/quest_solver.rs`<br>`src/unit_compare.rs`<br>`src/self_learner.rs`<br>`src/sentinel.rs`<br>`src/llm.rs` | 100% 跨赛季零硬编码；未购入商店随机路人牌绝不改写主阵容；LLM 请求彻底省略 `temperature` 字段并默认传 `720p` 截图 |
| **`tft-sync-kb-agent`** | 腾讯官方多版本接口（棋子/羁绊/装备/海克斯/英雄解锁任务/棱彩任务）、OP.GG + Blitz 融合与 BIS 统计、多赛季隔离、离线 `sprites/` 造型生成 | `src/auto_sync.rs`<br>`src/kb.rs`<br>`scripts/gen_season_sprites.py`<br>`data/seasons/` | 多赛季目录严格隔离；`*_ingame.png` 真实画面切片优先级高于离线预置底座；国服直连与海外独立代理严格分流 |

---

## 三、公共契约层（由主控 Coordinator 统筹把关）

以下文件为三方共享的数据契约与总装入口，默认由**主控协调 Agent**统一修改与验收（子 Agent 只读引用）：
- `src/state.rs`：`BoardState`、`UnitInstance`、`BaseStrategyIntent`、`ScoutLedger` 全局盘面状态黑板。
- `src/config.rs` / `src/harness.rs` / `src/app.rs` / `src/main.rs`：应用配置、分析聚合包与后台线程协调总线。
- `src/tests.rs` / `.github/workflows/build-windows.yml`：全量集成回归测试与 Windows 云端打包流水线。

### 跨领域协同标准工序
1. **按需注册与派发**：当会话尚未挂载上述 3 个 Subagents 时，主控协调 Agent 首轮读取 `.agents/plugins/tft-dev-team/agents/*.md` 并通过 `define_subagent`（`EnableWriteTools: true`）完成注册，随后使用 `invoke_subagent` 派单。
2. **契约先行**：若新需求需要跨模块传递新数据（如策略层算出新指标供悬浮窗展示），主控先在 `src/state.rs` 或 `PiTurnDecision` 定义好字段。
3. **并行施工**：主控同时调用 `tft-ui-agent`、`tft-strategy-agent`、`tft-sync-kb-agent` 在各自独占文件内无冲突并行编码。
4. **总装门禁**：合入后统一执行 `cargo check --tests && cargo check --release && cargo test`，必须达成 **0 warnings、全量单测 100% 通过**；未经用户确认不得擅自 `git push`。
