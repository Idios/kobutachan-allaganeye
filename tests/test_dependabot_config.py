"""Guard test: dependabot の PR を開発ブランチに出す (#1052-#1061 棚卸, 2026-10-30).

`main` は保護ブランチで、リリース時の `release/vX.Y.Z` から `main` へのマージで
しか更新されない (docs/release-process.md)。`target-branch` を書かないと
dependabot は既定ブランチ (`main`) に PR を出すため、bump が `develop-*` に
入らないまま main と develop でバージョンが割れ、次のリリースで古い値に戻る。
2026-10 の棚卸では 10 件すべてが `main` 向けだった。

## この gate が見ていない集合

- **どの `develop-*` を指すかは固定しない。** ブランチ名はリリースごとに変わる
  ため値を pin すると config と本テストの 2 箇所を毎回直すことになる。見るのは
  「`target-branch` があり、保護ブランチを指していない」ことまでである。
- **dependabot が実際にそのブランチへ PR を出すかは検査しない。** GitHub 側の
  解釈結果を CI から読む手段が無いため、config の静的検査に留める。
- **security updates (脆弱性起点の自動 PR) は本 config の対象外**で、repo 設定側の
  機能である。本テストは version updates の config だけを見る。
"""

from __future__ import annotations

import json
import pathlib
import re

import yaml

_REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
_CONFIG = _REPO_ROOT / ".github" / "dependabot.yml"
_WORKFLOW = _REPO_ROOT / ".github" / "workflows" / "security-audit.yml"
_PROTECTED = {"main", "master"}
_DEV_PREFIX = "develop-"
_SCHEDULE_JOBS = ("cargo-audit", "pip-audit", "npm-audit", "osv-scanner")
_TARGET_REF_RE = re.compile(
    r"github\.event_name\s*==\s*'schedule'\s*&&\s*'(\[[^\]]*\])'"
)


def _updates() -> list[dict[str, object]]:
    data = yaml.safe_load(_CONFIG.read_text(encoding="utf-8"))
    return data["updates"]


def test_updates_is_not_empty() -> None:
    """updates が空だと後段の検査が空振りして緑になる。"""
    assert _updates(), "dependabot.yml に updates が無い"


def test_every_ecosystem_targets_a_development_branch() -> None:
    """全 ecosystem に target-branch があり、保護ブランチを指していないこと。"""
    problems: list[str] = []
    for entry in _updates():
        ecosystem = entry.get("package-ecosystem", "<unknown>")
        target = entry.get("target-branch")
        if target is None:
            problems.append(
                f"{ecosystem}: target-branch が無い (既定ブランチ main に出る)"
            )
        elif str(target) in _PROTECTED:
            problems.append(
                f"{ecosystem}: target-branch が保護ブランチを指している: {target}"
            )
        elif not str(target).startswith(_DEV_PREFIX):
            problems.append(f"{ecosystem}: target-branch が develop-* でない: {target}")
    assert not problems, "\n".join(problems)


def test_cargo_ecosystem_is_configured() -> None:
    """gui/src-tauri の cargo ecosystem が dependabot.yml に登録されていること。"""
    cargo_entries = [
        entry
        for entry in _updates()
        if entry.get("package-ecosystem") == "cargo"
        and entry.get("directory") == "/gui/src-tauri"
    ]
    assert cargo_entries, "dependabot.yml に /gui/src-tauri の cargo ecosystem が無い"


def test_security_audit_schedule_tracks_dependabot_target_branch() -> None:
    """security-audit.yml の schedule matrix が main と全 target-branch を含むこと。"""
    dependabot_targets = {
        str(entry["target-branch"])
        for entry in _updates()
        if entry.get("target-branch") is not None
    }
    expected_refs = {"main", *dependabot_targets}
    workflow = yaml.safe_load(_WORKFLOW.read_text(encoding="utf-8"))
    jobs = workflow["jobs"]

    problems: list[str] = []
    for job_name in _SCHEDULE_JOBS:
        job = jobs.get(job_name)
        if not isinstance(job, dict):
            problems.append(f"{job_name}: job が security-audit.yml に無い")
            continue
        expr = str(job.get("strategy", {}).get("matrix", {}).get("target_ref", ""))
        match = _TARGET_REF_RE.search(expr)
        if not match:
            problems.append(
                f"{job_name}: strategy.matrix.target_ref の schedule 配列が読めない: {expr!r}"
            )
            continue
        refs = set(json.loads(match.group(1)))
        missing = sorted(expected_refs - refs)
        if missing:
            problems.append(f"{job_name}: schedule target_ref に不足がある: {missing}")
        checkout_steps = [
            step
            for step in job.get("steps", [])
            if str(step.get("uses", "")).startswith("actions/checkout@")
        ]
        if not checkout_steps or checkout_steps[0].get("with", {}).get("ref") != (
            "${{ matrix.target_ref }}"
        ):
            problems.append(
                f"{job_name}: Checkout step が ref: ${{{{ matrix.target_ref }}}} を指定していない"
            )
    assert not problems, "\n".join(problems)
