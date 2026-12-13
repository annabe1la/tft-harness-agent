"""
Harness² 执行组装器 (Runner)
- 动态路由并按需加载相关 Modular Skills (避免全量塞入导致 Context 膨胀)
- 协同确定性 ThreeStarEngine、KnowledgeBase、Pre/Post Guardrails 与统一 OpenAI 兼容 LLM 客户端
- 当未配置 API Key 或网络超时时，无缝降级为本地毫秒级确定性战术输出
"""
from __future__ import annotations

import json
import re
from datetime import datetime
from pathlib import Path
from typing import Any

from core.config import ConfigManager, get_config
from core.llm_client import OpenAICompatibleClient
from core.state import BoardState, ScoutLedger
from engine.three_star import ThreeStarEngine, ThreeStarInput, ThreeStarReport
from harness.guardrails import build_pre_guardrails, verify_and_sanitize_output
from kb.store import KnowledgeBase, get_kb

HARNESS_DIR = Path(__file__).resolve().parent


class HarnessRunner:
    def __init__(
        self,
        kb: KnowledgeBase | None = None,
        cfg: ConfigManager | None = None,
        harness_dir: Path = HARNESS_DIR,
    ) -> None:
        self.kb = kb or get_kb()
        self.cfg = cfg or get_config()
        self.harness_dir = harness_dir
        self.three_star_engine = ThreeStarEngine(self.kb)

    def select_target_champion(self, board: BoardState, ledger: ScoutLedger) -> str | None:
        """确定当前追三星五费/七费的首要评估目标"""
        if board.target_three_star and self.kb.get_champion(board.target_three_star):
            return board.target_three_star

        # 否则从我方当前已持有最多的 5费/7费弈子中自动挑选
        if board.self_high_cost_counts:
            best = max(board.self_high_cost_counts.items(), key=lambda kv: (kv[1], self._cost_of(kv[0])))
            if best[1] > 0:
                return best[0]

        # 若后期等级 >= 8 且商店中刷出了 5费/7费卡，自动挑选商店里对手未卡的最高费卡评估
        if board.level >= 8 and board.shop_cards:
            high_in_shop = [c for c in board.shop_cards if self._cost_of(c) >= 5]
            if high_in_shop:
                high_in_shop.sort(key=lambda n: (-self._cost_of(n), ledger.get_enemy_count(n)))
                return high_in_shop[0]

        return None

    def _cost_of(self, name: str) -> int:
        ch = self.kb.get_champion(name)
        return int(ch["cost"]) if ch else 0

    def compute_three_star_report(
        self,
        board: BoardState,
        ledger: ScoutLedger,
        explicit_target: str | None = None,
    ) -> ThreeStarReport | None:
        target = explicit_target or self.select_target_champion(board, ledger)
        if not target:
            return None

        cost = self._cost_of(target) or 5
        same_tier_names = {c["name"] for c in self.kb.get_champions_by_cost(cost)}
        self_copies = int(board.self_high_cost_counts.get(target, 0))
        enemy_copies = ledger.get_enemy_count(target)

        self_other_same_cost = sum(
            cnt for k, cnt in board.self_high_cost_counts.items() if k in same_tier_names and k != target
        )
        enemy_other_same_cost = ledger.sum_other_taken(same_tier_names, exclude_name=target)

        inp = ThreeStarInput(
            target_name=target,
            player_level=board.level,
            current_gold=board.gold,
            sellable_board_gold=board.sellable_board_gold,
            self_copies=self_copies,
            enemy_copies=enemy_copies,
            duplicators=board.duplicators,
            other_same_cost_taken=self_other_same_cost + enemy_other_same_cost,
            bench_compressed_copies=board.bench_compressed_copies,
            unlocked_7_costs=list(board.unlocked_7_costs),
            player_hp=board.hp,
            enemy_ledger_by_champ=dict(ledger.enemy_counts),
        )
        return self.three_star_engine.evaluate(inp)

    def load_relevant_skills(self, board: BoardState, report: ThreeStarReport | None, mode: str) -> str:
        """按盘面特征动态路由加载 Top 相关 Modular Skills，保持 Prompt 精炼"""
        active_tags: set[str] = {"always"}
        active_tags.update(board.active_traits)
        if mode == "three_star" or board.level >= 9 or report is not None:
            active_tags.update({"three_star", "high_cost"})
        if (report and report.cost == 7) or board.unlocked_7_costs or board.level >= 8:
            active_tags.add("seven_cost")

        skills_dir = self.harness_dir / "skills"
        matched_blocks: list[tuple[int, str]] = []
        for md_file in sorted(skills_dir.glob("*.md")):
            raw = md_file.read_text(encoding="utf-8")
            tags = self._extract_frontmatter_tags(raw)
            overlap = len(active_tags & set(tags))
            if overlap > 0 or "always" in tags:
                body = re.sub(r"^---.*?---\s*", "", raw, flags=re.DOTALL).strip()
                title_m = re.search(r'title:\s*"([^"]+)"', raw)
                title = title_m.group(1) if title_m else md_file.stem
                matched_blocks.append((overlap, f"#### [Skill: {title}]\n{body}"))

        matched_blocks.sort(key=lambda x: -x[0])
        return "\n\n".join(block for _, block in matched_blocks[:4])

    @staticmethod
    def _extract_frontmatter_tags(md_text: str) -> list[str]:
        m = re.search(r"^---\s*(.*?)\s*---", md_text, flags=re.DOTALL)
        if not m:
            return []
        tag_m = re.search(r"tags:\s*(\[.*?\])", m.group(1))
        if not tag_m:
            return []
        try:
            return [str(x) for x in json.loads(tag_m.group(1))]
        except Exception:
            return []

    def build_prompts(
        self,
        board: BoardState,
        ledger: ScoutLedger,
        report: ThreeStarReport | None,
        history_digest: list[str],
        mode: str = "general",
        override_system_prompt: str | None = None,
        extra_skill_markdown: str | None = None,
    ) -> tuple[str, str]:
        meta_principles = (self.harness_dir / "meta_principles.md").read_text(encoding="utf-8").strip()
        sys_template = override_system_prompt or (self.harness_dir / "prompts" / "system.md").read_text(encoding="utf-8").strip()
        system_prompt = f"{sys_template}\n\n{meta_principles}"

        involved_champs = list(dict.fromkeys(
            board.shop_cards
            + list(board.self_high_cost_counts.keys())
            + ([report.target_name] if report else [])
            + (report.alternative_targets[:2] if report else [])
        ))
        kb_snippet = self.kb.build_context_snippet(
            champion_names=involved_champs,
            active_traits=board.active_traits,
            augment_names=board.augment_choices,
        )
        skills_text = self.load_relevant_skills(board, report, mode=mode)
        if extra_skill_markdown:
            skills_text = f"{skills_text}\n\n#### [Candidate Skill Patch]\n{extra_skill_markdown}"

        guardrails = build_pre_guardrails(board, report)
        guardrail_block = "\n".join(guardrails) if guardrails else "无特殊红色阻断，按最优期望收益决策。"

        report_block = (
            json.dumps(report.to_dict(), ensure_ascii=False, indent=2)
            if report
            else "当前尚未选定具体 5费/7费追三目标。"
        )
        history_block = "\n".join(history_digest[-5:]) if history_digest else "本局首次分析。"

        user_prompt = (
            f"【触发模式】{'追三星五费/七费专项精算' if mode == 'three_star' else '主视角全局实时决策'}\n\n"
            f"【硬护栏约束 (必须100%遵守)】\n{guardrail_block}\n\n"
            f"【当前玩家盘面 JSON】\n{json.dumps(board.to_dict(), ensure_ascii=False, indent=2)}\n\n"
            f"【全厅对手高费巡视记牌账本】\n{json.dumps(ledger.to_dict(), ensure_ascii=False, indent=2)}\n\n"
            f"【本地确定性追三数学引擎报告】\n{report_block}\n\n"
            f"【本局近期轨迹记忆】\n{history_block}\n\n"
            f"{kb_snippet}\n\n"
            f"【挂载的 Harness² 策略技能卡】\n{skills_text}\n"
        )
        return system_prompt, user_prompt

    async def analyze(
        self,
        board: BoardState,
        ledger: ScoutLedger,
        history_digest: list[str] | None = None,
        mode: str = "general",
        explicit_target: str | None = None,
        frame_jpeg_b64: str | None = None,
    ) -> dict[str, Any]:
        report = self.compute_three_star_report(board, ledger, explicit_target=explicit_target)
        sys_prompt, usr_prompt = self.build_prompts(
            board=board,
            ledger=ledger,
            report=report,
            history_digest=history_digest or [],
            mode=mode,
        )

        llm_cfg = self.cfg.load().get("llm", {})
        client = OpenAICompatibleClient(
            base_url=llm_cfg.get("base_url", "https://api.openai.com/v1"),
            api_key=llm_cfg.get("api_key", ""),
            model=llm_cfg.get("model", "gpt-4o-mini"),
            timeout_seconds=float(llm_cfg.get("timeout_seconds", 25)),
            temperature=float(llm_cfg.get("temperature", 0.2)),
        )

        used_llm = False
        llm_error: str | None = None
        if client.is_configured:
            try:
                img_payload = frame_jpeg_b64 if llm_cfg.get("vision_enabled") else None
                raw_res = await client.chat_json(
                    system_prompt=sys_prompt,
                    user_prompt=usr_prompt,
                    image_jpeg_b64=img_payload,
                )
                used_llm = True
            except Exception as exc:
                llm_error = str(exc)
                raw_res = self._deterministic_fallback(board, ledger, report, llm_error=llm_error)
        else:
            raw_res = self._deterministic_fallback(board, ledger, report, llm_error=None)

        sanitized, violations = verify_and_sanitize_output(raw_res, board, report)
        sanitized["updated_at"] = datetime.now().strftime("%H:%M:%S")
        sanitized["engine_source"] = f"LLM ({client.model})" if used_llm else "本地确定性引擎 (未配API Key/离线兜底)"
        sanitized["guardrail_violations_intercepted"] = violations
        return {
            "advice": sanitized,
            "three_star_report": report.to_dict() if report else None,
        }

    def _deterministic_fallback(
        self,
        board: BoardState,
        ledger: ScoutLedger,
        report: ThreeStarReport | None,
        llm_error: str | None = None,
    ) -> dict[str, Any]:
        """当尚未填入 API Key 或 API 异常时，纯靠本地数学引擎与规则生成高可靠即时建议"""
        lines: list[str] = []
        md_parts: list[str] = []

        if llm_error:
            md_parts.append(f"> **提示**：AI 接口调用异常（`{llm_error}`），已自动无缝切换至本地确定性引擎输出。\n")
        else:
            md_parts.append("> **提示**：当前尚未配置大模型 API Key，以下建议由 **本地确定性追三数学引擎 + 规则护栏** 零延迟生成。可在右侧【设置中心】填入任意 OpenAI 兼容 API Key 解锁深度阵容博弈推理。\n")

        # 经济与等级基础判断
        if board.hp <= 24:
            lines.append(f"血量危急({board.hp}HP)禁贪利息速提质量")
        elif board.gold >= 50 and board.level < 9:
            lines.append(f"卡50利息吃满复利速拉Lv.{board.level + 1}")
        else:
            lines.append(f"阶段{board.stage} Lv.{board.level} 稳住{min(50, (board.gold // 10) * 10)}G利息底线")

        # 商店与羁绊提示
        high_shop = [c for c in board.shop_cards if self._cost_of(c) >= 5]
        if high_shop:
            lines.append(f"商店高费关注:{'/'.join(high_shop[:2])}")
        elif board.augment_choices:
            lines.append(f"符文期优选经济/高费成牌海克斯")
        else:
            lines.append("按Alt+2扫对手盘面更新高费记牌")

        if report is not None:
            lines.append(report.tactical_actions[0][:26])
            icon = {"GREEN": "🟢", "YELLOW": "🟡", "RED": "🔴"}.get(report.status, "⚪")
            if not report.is_mathematically_possible:
                badge = f"🔴 {report.target_name}死卡禁搜"
            elif report.cost == 7 and not report.is_unlocked:
                badge = f"🔴 {report.target_name}未解锁(0%)"
            else:
                badge = f"{icon} {report.target_name}(余{report.pool_remaining_target}/稳{report.p80_total_gold}G)"

            md_parts.append(f"### 追三星【{report.target_name}】（{report.cost}费）确定性精算")
            md_parts.append(
                f"- **可行性状态**：`{report.status}` | 公共池剩余 **{report.pool_remaining_target}/{report.pool_size}** 张 | "
                f"还需商店购买 **{report.copies_needed_from_shop}** 张（手握复制器 {board.duplicators} 个）"
            )
            if report.blocker_reason:
                md_parts.append(f"- **硬护栏阻断原因**：**{report.blocker_reason}**")
            else:
                md_parts.append(
                    f"- **资金核算**：纯买牌本金 **{report.unit_purchase_gold}G** + 期望刷新费 **{report.expected_reroll_gold}G** "
                    f"（50%中位总需 **{report.p50_total_gold}G** / 80%稳妥梭哈线 **{report.p80_total_gold}G**，当前总可用 **{report.total_available_gold}G**）"
                )
            md_parts.append("\n### 本回合执行要点\n" + "\n".join(f"1. {act}" for act in report.tactical_actions))
        else:
            lines.append("上9/10后选定5费或7费追三目标")
            badge = f"Lv.{board.level} | {board.gold}G 运营中"
            md_parts.append(
                f"### 局势快评（阶段 {board.stage} | Lv.{board.level} | {board.gold}G | {board.hp}HP）\n"
                f"- **当前商店**：`{', '.join(board.shop_cards) if board.shop_cards else '未检测到'}`\n"
                f"- **激活羁绊**：`{', '.join(board.active_traits) if board.active_traits else '未检测到'}`\n"
                f"- **巡视进度**：已记录对手高费快照 `{ledger.scout_snapshots}` 次"
            )

        return {
            "overlay_lines": lines[:3],
            "three_star_badge": badge,
            "detail_markdown": "\n\n".join(md_parts),
        }
