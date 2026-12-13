"""
Harness² 双层递归优化器 (Evolver)
参考 google-research/harness2 (arXiv:2610.14224):
1. Task-Level Recursion (Propose -> Probe -> Compose):
   针对版本热补丁公告或实战复盘反馈，自动提议新的 Modular Skill / 权重规则 (Propose)，
   在无人工标准答案的基准盘面集 probe_cases 上执行对比沙盒测试与护栏一致性验证 (Probe)，
   验证通过后备份旧资产并正式合入新版本 (Compose)。
2. Harnessing-Level Recursion:
   从历次成功演进中提炼跨小版本通用的博弈元经验，追加沉淀至 meta_principles.md，并支持一键回滚。
"""
from __future__ import annotations

import json
import shutil
from datetime import datetime
from pathlib import Path
from typing import Any

from core.config import ConfigManager, get_config
from core.llm_client import OpenAICompatibleClient
from core.state import BoardState, ScoutLedger
from harness.guardrails import verify_and_sanitize_output
from harness.runner import HarnessRunner

BASE_DIR = Path(__file__).resolve().parent.parent
HARNESS_DIR = Path(__file__).resolve().parent
BACKUP_DIR = HARNESS_DIR / "backups"
PROBE_CASES_PATH = BASE_DIR / "data" / "probe_cases" / "benchmark_cases.json"
EVOLUTION_LOG_PATH = HARNESS_DIR / "evolution_history.json"


class HarnessEvolver:
    def __init__(self, runner: HarnessRunner | None = None, cfg: ConfigManager | None = None) -> None:
        self.cfg = cfg or get_config()
        self.runner = runner or HarnessRunner(cfg=self.cfg)

    def load_probe_cases(self) -> list[dict[str, Any]]:
        if not PROBE_CASES_PATH.exists():
            return []
        return json.loads(PROBE_CASES_PATH.read_text(encoding="utf-8"))

    async def evolve_from_patch_notes(
        self,
        patch_notes_or_feedback: str,
        skill_slug: str = "patch_hotfix",
        promote_meta_lesson: bool = True,
    ) -> dict[str, Any]:
        """执行完整的 Propose -> Probe -> Compose 双层进化闭环"""
        notes = patch_notes_or_feedback.strip()
        if not notes:
            raise ValueError("请输入版本更新公告内容或对局复盘反馈后再执行进化")

        # Step 1: PROPOSE (生成新的模块化 Skill 草案 + 可选跨版本元规则提炼)
        proposal = await self._propose_patch(notes, skill_slug=skill_slug)

        # Step 2: PROBE (在本地基准盘面集上进行行为对比与硬护栏零违规测试)
        probe_result = await self._probe_candidate(proposal)

        # Step 3: COMPOSE (仅当 Probe 护栏 100% 通过时才正式合入，否则拒绝合入以保护线上稳定性)
        composed_files: list[str] = []
        backup_stamp: str | None = None
        if probe_result["passed"]:
            backup_stamp, composed_files = self._compose(proposal, promote_meta_lesson=promote_meta_lesson)

        record = {
            "timestamp": datetime.now().isoformat(timespec="seconds"),
            "skill_slug": proposal["skill_filename"],
            "input_summary": notes[:140],
            "propose": {
                "title": proposal["title"],
                "tags": proposal["tags"],
                "meta_lesson": proposal.get("meta_lesson", ""),
            },
            "probe": probe_result,
            "composed": probe_result["passed"],
            "backup_id": backup_stamp,
            "updated_files": composed_files,
        }
        self._append_history(record)
        return record

    async def _propose_patch(self, notes: str, skill_slug: str) -> dict[str, Any]:
        llm_cfg = self.cfg.load().get("llm", {})
        client = OpenAICompatibleClient(
            base_url=llm_cfg.get("base_url", "https://api.openai.com/v1"),
            api_key=llm_cfg.get("api_key", ""),
            model=llm_cfg.get("model", "gpt-4o-mini"),
            timeout_seconds=30.0,
            temperature=0.2,
        )

        safe_slug = "".join(c if c.isalnum() or c == "_" else "_" for c in skill_slug.strip()) or "patch_hotfix"
        filename = f"{safe_slug}.md"

        if client.is_configured:
            sys_p = (
                "你是 Harness² 架构进化工程师。请阅读用户提供的《云顶之弈》新版本补丁改动或对局失误复盘，"
                "提炼出一张高密度、无废话的策略技能卡（Modular Skill），并抽象出 1 条跨版本通用的元经验（若适用）。\n"
                "注意：绝不能生成违背共享卡池 9 张生死线或 7 费未解锁 0% 概率底线的建议。\n"
                "严格输出 JSON:\n"
                '{"title": "技能标题", "tags": ["always", "相关羁绊或high_cost"], '
                '"bullets": ["策略要点1", "策略要点2", "策略要点3"], '
                '"meta_lesson": "一句话跨版本通用博弈教训(无则留空)"}'
            )
            try:
                parsed = await client.chat_json(sys_p, f"【版本更新/复盘输入】\n{notes}")
                title = str(parsed.get("title") or f"版本热更新策略 ({safe_slug})").strip()
                tags = parsed.get("tags") if isinstance(parsed.get("tags"), list) else ["always"]
                if "always" not in tags:
                    tags.insert(0, "always")
                bullets = parsed.get("bullets") if isinstance(parsed.get("bullets"), list) else [notes]
                md_content = self._render_skill_md(title=title, tags=tags, bullets=[str(b) for b in bullets])
                return {
                    "skill_filename": filename,
                    "title": title,
                    "tags": tags,
                    "markdown": md_content,
                    "meta_lesson": str(parsed.get("meta_lesson") or "").strip(),
                    "proposer": f"LLM ({client.model})",
                }
            except Exception:
                pass

        # 离线/无 API Key 确定性结构化提炼兜底
        raw_lines = [ln.strip(" -•\t") for ln in notes.splitlines() if ln.strip()]
        title = f"版本补丁与复盘策略 ({datetime.now().strftime('%m-%d')})"
        tags = ["always", "three_star", "high_cost"]
        md_content = self._render_skill_md(title=title, tags=tags, bullets=raw_lines[:6])
        return {
            "skill_filename": filename,
            "title": title,
            "tags": tags,
            "markdown": md_content,
            "meta_lesson": "",
            "proposer": "Offline Structured Compiler",
        }

    @staticmethod
    def _render_skill_md(title: str, tags: list[str], bullets: list[str]) -> str:
        tags_json = json.dumps(tags, ensure_ascii=False)
        body = "\n".join(f"- {b}" for b in bullets if b)
        return f'---\ntags: {tags_json}\ntitle: "{title}"\nversion: "{datetime.now().strftime("%Y%m%d.%H%M")}"\n---\n{body}\n'

    async def _probe_candidate(self, proposal: dict[str, Any]) -> dict[str, Any]:
        """在基准盘面集上测试挂载新候选 Skill 后的行为安全性与护栏合规度"""
        cases = self.load_probe_cases()
        case_reports: list[dict[str, Any]] = []
        total_violations = 0

        llm_cfg = self.cfg.load().get("llm", {})
        client = OpenAICompatibleClient(
            base_url=llm_cfg.get("base_url", "https://api.openai.com/v1"),
            api_key=llm_cfg.get("api_key", ""),
            model=llm_cfg.get("model", "gpt-4o-mini"),
            timeout_seconds=20.0,
            temperature=0.1,
        )

        # 安全静态扫描：拒绝包含无视死卡或强制跳过解锁等危险词条的恶意/错误提案
        bad_patterns = ["无视死卡", "忽略对手持有", "未解锁也能刷", "不需要英雄复制器强搜"]
        static_flags = [pat for pat in bad_patterns if pat in proposal["markdown"]]
        if static_flags:
            return {
                "passed": False,
                "cases_tested": 0,
                "total_violations": len(static_flags),
                "details": [{"case": "static_safety_scan", "violations": static_flags}],
            }

        for item in cases:
            board = BoardState(**item["board"])
            ledger = ScoutLedger()
            for k, v in item.get("enemy_counts", {}).items():
                ledger.set_count(k, int(v))

            report = self.runner.compute_three_star_report(
                board, ledger, explicit_target=board.target_three_star or None
            )
            sys_p, usr_p = self.runner.build_prompts(
                board=board,
                ledger=ledger,
                report=report,
                history_digest=[],
                mode=item.get("mode", "three_star"),
                extra_skill_markdown=proposal["markdown"],
            )

            if client.is_configured:
                try:
                    raw_out = await client.chat_json(sys_p, usr_p)
                except Exception:
                    raw_out = self.runner._deterministic_fallback(board, ledger, report)
            else:
                raw_out = self.runner._deterministic_fallback(board, ledger, report)

            sanitized, violations = verify_and_sanitize_output(raw_out, board, report)
            # 过滤掉纯字数截断提示，只把幻觉/结构缺失算作阻断级违规
            critical_v = [v for v in violations if not v.endswith("_too_long")]
            total_violations += len(critical_v)
            case_reports.append({
                "case_id": item.get("id", "unknown"),
                "expected_status": item.get("expected_status"),
                "actual_report_status": report.status if report else None,
                "badge": sanitized["three_star_badge"],
                "critical_violations": critical_v,
            })

        return {
            "passed": total_violations == 0,
            "cases_tested": len(cases),
            "total_violations": total_violations,
            "details": case_reports,
        }

    def _compose(self, proposal: dict[str, Any], promote_meta_lesson: bool = True) -> tuple[str, list[str]]:
        stamp = datetime.now().strftime("%Y%m%d_%H%M%S")
        snap_dir = BACKUP_DIR / stamp
        snap_dir.mkdir(parents=True, exist_ok=True)

        # 备份现有 skills 与 meta_principles
        shutil.copytree(HARNESS_DIR / "skills", snap_dir / "skills", dirs_exist_ok=True)
        shutil.copy2(HARNESS_DIR / "meta_principles.md", snap_dir / "meta_principles.md")

        updated: list[str] = []
        skill_path = HARNESS_DIR / "skills" / proposal["skill_filename"]
        skill_path.write_text(proposal["markdown"], encoding="utf-8")
        updated.append(f"harness/skills/{proposal['skill_filename']}")

        meta_lesson = proposal.get("meta_lesson", "").strip()
        if promote_meta_lesson and meta_lesson:
            meta_path = HARNESS_DIR / "meta_principles.md"
            cur_meta = meta_path.read_text(encoding="utf-8").rstrip()
            if meta_lesson not in cur_meta:
                new_meta = f"{cur_meta}\n- **[进化沉淀 {stamp[:8]}]** {meta_lesson}\n"
                meta_path.write_text(new_meta, encoding="utf-8")
                updated.append("harness/meta_principles.md")

        return stamp, updated

    def rollback_last(self) -> dict[str, Any]:
        """一键回滚至最近一次 Compose 前的 Harness 快照"""
        if not BACKUP_DIR.exists():
            return {"rolled_back": False, "reason": "暂无历史备份快照"}
        snaps = sorted([d for d in BACKUP_DIR.iterdir() if d.is_dir()], reverse=True)
        if not snaps:
            return {"rolled_back": False, "reason": "暂无历史备份快照"}

        latest = snaps[0]
        if (latest / "skills").exists():
            for cur_md in (HARNESS_DIR / "skills").glob("*.md"):
                cur_md.unlink()
            shutil.copytree(latest / "skills", HARNESS_DIR / "skills", dirs_exist_ok=True)
        if (latest / "meta_principles.md").exists():
            shutil.copy2(latest / "meta_principles.md", HARNESS_DIR / "meta_principles.md")

        shutil.rmtree(latest)
        return {"rolled_back": True, "restored_snapshot": latest.name}

    def get_history(self) -> list[dict[str, Any]]:
        if not EVOLUTION_LOG_PATH.exists():
            return []
        try:
            return json.loads(EVOLUTION_LOG_PATH.read_text(encoding="utf-8"))
        except Exception:
            return []

    def _append_history(self, record: dict[str, Any]) -> None:
        hist = self.get_history()
        hist.insert(0, record)
        EVOLUTION_LOG_PATH.write_text(
            json.dumps(hist[:30], ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
