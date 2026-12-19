"""GUI 評価の標準機構ルールの発火点 pin。

GUI 評価を mock / unit test や `tauri dev` の目視だけで済ませず、WSL2 + Xvfb +
WebDriver の `scripts/wsl-gui-e2e.sh --workflow` (`docs/wsl-gui-test.md`) を使う
ルールの存在と参照を固定する。規約の適用可否は自然言語の判断なので機械化せず、
ここで断言できるのは「発火点 (参照行) と未実施記録義務が存在すること」まで。
"""

from __future__ import annotations

from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
AGENTS = REPO_ROOT / "AGENTS.md"
L2_WORKFLOW = REPO_ROOT / "docs" / "l2-workflow.md"
WSL_DOC = REPO_ROOT / "docs" / "wsl-gui-test.md"
SKILL = REPO_ROOT / ".agents" / "skills" / "gui-eval" / "SKILL.md"

# ルール本文の判定語。
RULE_MARKER = "GUI 評価は WSL headless GUI E2E"
# 発火点の判定語。参照行は 3 語すべてを同一行に含む必要がある。
FIRING_TOKENS = ("scripts/wsl-gui-e2e.sh", "--workflow", "docs/wsl-gui-test.md")
# 非実施時の 1 行記録義務 (規約・ガード導入の 3 点セットの 2)。
NON_EXECUTION_MARKERS = (
    "GUI E2E: 未実施",
    "### 実機検証 (machine-unverifiable)",
)


def firing_point_lines(text: str) -> list[str]:
    """発火点とみなせる行 (機構の script / --workflow / 手順 SSoT を同一行に含む)。"""
    return [line for line in text.splitlines() if all(t in line for t in FIRING_TOKENS)]


def test_agents_holds_the_rule_and_firing_point() -> None:
    """ルール本体と発火点が AGENTS.md に存在する。"""
    text = AGENTS.read_text(encoding="utf-8")
    assert RULE_MARKER in text, (
        f"`{RULE_MARKER}` が AGENTS.md に無い。Iron Law 6 の GUI 評価ルールが削除された可能性がある"
    )
    assert firing_point_lines(text), (
        "AGENTS.md に GUI E2E の発火点が無い。参照行は "
        f"{' と '.join(FIRING_TOKENS)} を同一行に含める必要がある"
    )


def test_l2_workflow_trigger_table_points_to_mechanism() -> None:
    """trigger 表が WSL headless GUI E2E を指す。"""
    text = L2_WORKFLOW.read_text(encoding="utf-8")
    assert firing_point_lines(text), (
        "docs/l2-workflow.md に GUI E2E の発火点が無い。参照行は "
        f"{' と '.join(FIRING_TOKENS)} を同一行に含める必要がある"
    )
    row_lines = [
        line
        for line in text.splitlines()
        if line.startswith("| `gui/") and "scripts/wsl-gui-e2e.sh" in line
    ]
    assert len(row_lines) >= 2, (
        "docs/l2-workflow.md の trigger 表 (gui/src-tauri, gui/src/screens) が "
        "scripts/wsl-gui-e2e.sh を指していない"
    )


def test_skill_reaches_the_mechanism_and_records_non_execution() -> None:
    """skill が機構へ到達し、未実施時の記録義務を持つ。"""
    assert SKILL.is_file(), f"{SKILL} が存在しない"
    text = SKILL.read_text(encoding="utf-8")
    assert firing_point_lines(text), (
        ".agents/skills/gui-eval/SKILL.md に発火点が無い。参照行は "
        f"{' と '.join(FIRING_TOKENS)} を同一行に含める必要がある"
    )
    for marker in NON_EXECUTION_MARKERS:
        assert marker in text, (
            f"gui-eval skill に未実施時の記録義務 `{marker}` が無い "
            "(規約・ガード導入の 3 点セットの 2)"
        )


def test_wsl_doc_points_to_rule_and_skill() -> None:
    """手順 SSoT からルールと skill へ到達できる。"""
    text = WSL_DOC.read_text(encoding="utf-8")
    assert "gui-eval" in text, "docs/wsl-gui-test.md が skill gui-eval を参照していない"
    assert "Iron Law 6" in text, (
        "docs/wsl-gui-test.md が AGENTS.md の Iron Law 6 を参照していない"
    )


def test_negative_fixtures_are_not_counted() -> None:
    """部分的な行・飾り行を発火点と誤認しない。"""
    assert firing_point_lines("scripts/wsl-gui-e2e.sh") == []
    assert firing_point_lines("--workflow と docs/wsl-gui-test.md") == []
    assert firing_point_lines("scripts/wsl-gui-e2e.sh --workflow") == []
    assert firing_point_lines("GUI 評価は WSL headless GUI E2E を使う。") == []


@pytest.mark.parametrize(
    "path", [AGENTS, L2_WORKFLOW, SKILL], ids=["AGENTS", "l2-workflow", "skill"]
)
def test_reference_removal_is_detected(path: Path) -> None:
    """red 実証: 発火点の行を落としたテキストは検出される (no-op でない)。"""
    text = path.read_text(encoding="utf-8")
    hits = firing_point_lines(text)
    assert hits, f"{path} に発火点が無い"
    kept = [line for line in text.splitlines() if line not in hits]
    assert firing_point_lines("\n".join(kept)) == [], (
        f"{path} の発火点を除去しても検出できない = pin が no-op"
    )


@pytest.mark.parametrize(
    "path", [AGENTS, L2_WORKFLOW, SKILL], ids=["AGENTS", "l2-workflow", "skill"]
)
def test_link_removal_within_the_line_is_detected(path: Path) -> None:
    """red 実証: 行は残したまま手順 SSoT への参照だけ消すと検出される。"""
    text = path.read_text(encoding="utf-8")
    hits = firing_point_lines(text)
    assert hits, f"{path} に発火点が無い"
    stripped = [line.replace("docs/wsl-gui-test.md", "手順書") for line in hits]
    assert firing_point_lines("\n".join(stripped)) == [], (
        f"{path}: 一覧だけ残して参照を消しても通ってしまう"
    )


def test_referenced_paths_exist() -> None:
    """発火点が参照する path が実在する。"""
    assert AGENTS.is_file()
    assert L2_WORKFLOW.is_file()
    assert WSL_DOC.is_file()
    assert SKILL.is_file()
    assert (REPO_ROOT / "scripts" / "wsl-gui-e2e.sh").is_file()
