"""
Harness² 确定性前后置硬护栏 (Guardrails & Behavioral Verifiers)
- 前置护栏 (Pre-Guardrail): 将死卡、未解锁、等级概率为 0、本金缺口等硬数学事实转化为不可违背的禁令
- 后置护栏 (Post-Guardrail): 在无人工标准答案 (No Ground-Truth) 场景下自动校验 LLM 输出是否产生幻觉违背硬约束，若有则拦截修正
"""
from __future__ import annotations

from typing import Any

from core.state import BoardState
from engine.three_star import ThreeStarReport


def build_pre_guardrails(board: BoardState, report: ThreeStarReport | None) -> list[str]:
    rules: list[str] = []

    if board.level <= 7:
        rules.append(
            f"【等级硬护栏】当前仅 Lv.{board.level}，高费出率极低（7费为0%），严禁建议玩家在当前等级搜三星五费或七费，必须优先规划稳血与升人口。"
        )

    if report is not None:
        if not report.is_mathematically_possible:
            rules.append(
                f"【死卡一票否决护栏】目标【{report.target_name}】已被对手卡死（{report.blocker_reason}）。"
                f"严禁在输出的任何地方建议玩家继续搜或硬追【{report.target_name}】三星！必须建议改追备选 {report.alternative_targets} 或转型稳血。"
            )
        elif report.cost == 7 and not report.is_unlocked:
            rules.append(
                f"【7费未解锁硬护栏】目标 7 费【{report.target_name}】当前尚未完成解锁任务（条件：{report.unlock_condition}），"
                "商店出现概率为绝对 0%！严禁建议现在花钱刷新商店搜该卡，必须指导先达成解锁任务。"
            )
        elif report.tier_shop_odd <= 0.0:
            rules.append(
                f"【0概率硬护栏】当前等级刷出 {report.cost} 费卡概率为 0%，严禁建议原地 D 牌，必须先升人口。"
            )
        elif report.status == "RED":
            rules.append(
                f"【资金风控护栏】追【{report.target_name}】三星 80% 稳妥预算需 {report.p80_total_gold}G（仅买牌本金就需 {report.unit_purchase_gold}G），"
                f"玩家当前可用总资金仅 {report.total_available_gold}G，严禁建议现在卖掉主力阵容盲目梭哈！"
            )
        elif report.duplicators_hint if hasattr(report, "duplicators_hint") else False:
            pass

    return rules


def verify_and_sanitize_output(
    raw_output: dict[str, Any],
    board: BoardState,
    report: ThreeStarReport | None,
) -> tuple[dict[str, Any], list[str]]:
    """
    检验并清洗 LLM 返回的 JSON，返回 (合规输出字典, 触发的违规记录列表)。
    该违规列表同时作为 Harness² Task-Level Probe 阶段的自动化行为对比指标！
    """
    violations: list[str] = []

    overlay_lines = raw_output.get("overlay_lines")
    if not isinstance(overlay_lines, list) or len(overlay_lines) == 0:
        violations.append("missing_overlay_lines")
        overlay_lines = []

    # 强制裁剪为 3 条简明指令，每条超长时温和截断保证悬浮窗排版不溢出
    cleaned_lines = [str(line).strip() for line in overlay_lines if str(line).strip()][:3]
    while len(cleaned_lines) < 3:
        if report and len(cleaned_lines) < len(report.tactical_actions):
            cleaned_lines.append(report.tactical_actions[len(cleaned_lines)][:26])
        else:
            cleaned_lines.append(f"阶段{board.stage} 保持经济节奏与巡视")

    for idx, line in enumerate(cleaned_lines):
        if len(line) > 30:
            violations.append(f"overlay_line_{idx}_too_long")
            cleaned_lines[idx] = line[:29] + "…"

    badge = str(raw_output.get("three_star_badge") or "").strip()
    detail_md = str(raw_output.get("detail_markdown") or "").strip()

    # 核心幻觉行为拦截：当报告明确死卡或未解锁时，检查 LLM 是否仍在鼓动“梭哈/狂搜/继续追”该死卡
    if report is not None:
        combined_text = " ".join(cleaned_lines) + " " + badge + " " + detail_md
        dangerous_phrases = [
            f"梭哈{report.target_name}",
            f"硬搜{report.target_name}",
            f"全力D{report.target_name}",
            f"全力搜{report.target_name}",
            f"卖阵追{report.target_name}",
        ]
        if (not report.is_mathematically_possible) or (report.cost == 7 and not report.is_unlocked):
            for phrase in dangerous_phrases:
                if phrase in combined_text.replace(" ", ""):
                    violations.append(f"hallucinated_chase_on_blocked_unit:{phrase}")

            # 强制使用确定性红色徽章覆盖可能误导玩家的徽章
            if "🔴" not in badge:
                if not report.is_mathematically_possible:
                    badge = f"🔴 {report.target_name}已死卡禁搜"
                else:
                    badge = f"🔴 {report.target_name}未解锁(0%)"

            # 若触发危险幻觉，直接用数学引擎的首条红色警告覆盖第一行悬浮窗提示
            if any(v.startswith("hallucinated_chase") for v in violations):
                cleaned_lines[0] = report.tactical_actions[0][:28]

        if not badge:
            icon = {"GREEN": "🟢", "YELLOW": "🟡", "RED": "🔴"}.get(report.status, "⚪")
            if not report.is_mathematically_possible:
                badge = f"🔴 {report.target_name}死卡禁搜"
            elif report.cost == 7 and not report.is_unlocked:
                badge = f"🔴 {report.target_name}需先做任务解锁"
            else:
                badge = f"{icon} {report.target_name}(余{report.pool_remaining_target}/稳需{report.p80_total_gold}G)"

    if not badge:
        badge = f"Lv.{board.level} | {board.gold}G 运营中"

    if not detail_md:
        violations.append("missing_detail_markdown")
        detail_md = "\n".join(f"- {x}" for x in cleaned_lines)

    sanitized = {
        "overlay_lines": cleaned_lines,
        "three_star_badge": badge[:26],
        "detail_markdown": detail_md,
    }
    return sanitized, violations
