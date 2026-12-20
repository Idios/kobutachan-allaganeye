"""Tests for scripts/check_declarations.py (#1079 Phase 1).

`docs/declaration-catalog.md` は「同じ事実が 2 spot 以上にある」ことを宣言する
台帳である。本ファイルが固定するのは次の 2 点:

- **整合性**: 台帳の各セル (SSoT / 複製 spot / gate) が実 tree で解決すること。
  `active` と宣言した gate が未実装なら red にする (未実装のまま「守られている」
  ように見える状態を塞ぐ)。
- **集合**: 台帳の行を消しても `check_declarations.py` は 0 を返す (行の削除は
  drift ではなく「未登録クラス」である)。したがって id 集合そのものを本 test が
  pin する。片方だけでは「台帳の腐り」と「クラスの消失」を区別できない。

規律は `test_check_agent_migration_sweep.py` / `test_check_doc_code_refs.py` と
同じで、**違反を注入して exit code の生値を観測する**。正常系だけを見て
「ガードがある」と判断しない。
"""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "check_declarations.py"
CATALOG_PATH = REPO_ROOT / "docs" / "declaration-catalog.md"

_spec = importlib.util.spec_from_file_location("check_declarations", SCRIPT_PATH)
assert _spec is not None and _spec.loader is not None
cd = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(cd)

# 台帳の id 集合。行の追加・削除・rename は必ずここも更新する。
# planned -> active への移行では id は変わらないため、本 pin は維持される。
EXPECTED_IDS = {
    "exit-codes",
    "cli-options",
    "tauri-commands",
    "bulk-threshold",
    "required-checks",
    "line-refs",
    "path-refs",
    "metadata-schema",
    "indicator-events",
    "indicator-status",
    "version-locations",
    "error-hints",
    "shipped-commands",
    "model-routing",
    "gui-screens",
    "detection-modules",
    "codex-invocation",
    "sweep-classes",
    "sweep-exclusions",
    "prose-not-restatement",
    "zed-hook-fallbacks",
    "rust-audit-ignores",
    "layer-model",
    "mutation-gate-scope",
    "gui-eval",
    "pages-site",
    "convergence-gate",
    "dual-env-workflow",
    "change-convergence-workflow",
    "overview-review-launch-condition",
    "source-issue-extraction",
    "root-dotfiles-guard",
    "win-test-ci-scope",
    "fast-track-pr-criteria",
    "phase-split-thresholds",
    "review-triage-policy",
    "gui-artifact-finalize-once",
    "mutation-accept-reason-no-line-refs",
    "cli-gui-parity",
    "test-migration-ledger",
}


def _row(**overrides: str) -> str:
    row = {
        "id": "sample",
        "事実": "sample fact",
        "SSoT": "allaganeye/exceptions.py",
        "複製 spot": "docs/cli-spec.md",
        "mode": "checked",
        "gate": "ci:python",
        "status": "active",
    }
    row.update(overrides)
    cells = [row[column].replace("|", "/") for column in cd.COLUMNS]
    return "| " + " | ".join(cells) + " |"


def _catalog(tmp_path: Path, rows: list[str], *, header: bool = True) -> Path:
    lines: list[str] = []
    if header:
        lines.append("| " + " | ".join(cd.COLUMNS) + " |")
        lines.append("| " + " | ".join(["---"] * len(cd.COLUMNS)) + " |")
    lines.extend(rows)
    path = tmp_path / "catalog.md"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def _problems(tmp_path: Path, rows: list[str]) -> list[str]:
    parsed = cd.parse_catalog(_catalog(tmp_path, rows))
    return cd.check(REPO_ROOT, parsed, REPO_ROOT)


# --------------------------------------------------------------------------
# 集合 pin (行の削除検出)
# --------------------------------------------------------------------------


def test_catalog_ids_are_pinned() -> None:
    """台帳の id 集合が EXPECTED_IDS と一致する。

    行を消しても check_declarations.py は 0 を返すため、消失は本 test だけが検出する。
    """
    rows = cd.parse_catalog(CATALOG_PATH)
    assert {row["id"] for row in rows} == EXPECTED_IDS


def test_real_catalog_is_consistent() -> None:
    """実台帳と実 tree が一致する (正常系)。"""
    rows = cd.parse_catalog(CATALOG_PATH)
    assert cd.check(REPO_ROOT, rows, REPO_ROOT) == []


def test_every_row_declares_a_mode_and_gate() -> None:
    """全行が 4 モードのいずれかと、モードに整合する gate を持つ。"""
    for row in cd.parse_catalog(CATALOG_PATH):
        assert row["mode"] in cd.MODES, row["id"]
        if row["mode"] == "prose-only":
            assert row["gate"] == "none", row["id"]
        else:
            assert row["gate"] != "none", row["id"]
        assert cd.STATUS_RE.match(row["status"]), row["id"]


# --------------------------------------------------------------------------
# 整合性の red 実証 (注入)
# --------------------------------------------------------------------------


def test_missing_ssot_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(SSoT="allaganeye/does_not_exist.py")])
    assert any("SSoT path missing" in p for p in problems)


def test_missing_mirror_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(**{"複製 spot": "docs/no_such_doc.md"})])
    assert any("mirror missing" in p for p in problems)


def test_unknown_ci_job_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(gate="ci:no-such-job")])
    assert any("job not found" in p for p in problems)


def test_missing_ci_step_is_reported(tmp_path: Path) -> None:
    """ci:<job>:<step> の step 名が workflow に無ければ red。

    metadata-schema は python / gui-frontend の 2 つの codegen step で守られており、
    step 名が rename されると守りが静かに消える。
    """
    problems = _problems(tmp_path, [_row(gate="ci:python:No such step name")])
    assert any("step not found" in p for p in problems)


def test_ci_step_is_scoped_to_its_job(tmp_path: Path) -> None:
    """step 名の探索は宣言された job の中に限定する。

    workflow 全体を探すと、別 job に同名 step があるだけで誤って通る。
    metadata-schema の ts 側 step は gui-frontend にあるため、
    `ci:python:` に付けると red にならなければならない (Codex review [P2])。
    """
    problems = _problems(
        tmp_path,
        [_row(gate="ci:python:Verify generated metadata.generated.ts is up to date")],
    )
    assert any("step not found in job python" in p for p in problems)


def test_ci_step_in_its_own_job_passes(tmp_path: Path) -> None:
    """正しい job に付けた step は通る (上の test の対照)。"""
    problems = _problems(
        tmp_path,
        [
            _row(
                gate="ci:gui-frontend:Verify generated metadata.generated.ts is up to date"
            )
        ],
    )
    assert problems == []


def test_duplicate_id_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(id="dup"), _row(id="dup")])
    assert any("duplicate id" in p for p in problems)


def test_non_kebab_id_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(id="Not_Kebab")])
    assert any("not kebab-case" in p for p in problems)


def test_prose_only_with_gate_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(mode="prose-only", gate="ci:python")])
    assert any("prose-only must use gate none" in p for p in problems)


def test_non_prose_without_gate_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(mode="checked", gate="none")])
    assert any("must declare a gate" in p for p in problems)


def test_active_gate_without_function_is_reported(tmp_path: Path) -> None:
    """active と宣言した script gate の関数が無ければ red。

    これが無いと「planned のつもりで active と書いた」行が無検査で通る。
    """
    problems = _problems(
        tmp_path,
        [
            _row(
                gate="script:scripts/check_declarations.py::not_implemented_gate",
                status="active",
            )
        ],
    )
    assert any("active gate function not implemented" in p for p in problems)


def test_planned_gate_without_function_is_allowed(tmp_path: Path) -> None:
    """planned は未実装 gate を許す (Phase 2/3 で active 化する)。"""
    problems = _problems(
        tmp_path,
        [
            _row(
                gate="script:scripts/check_declarations.py::not_implemented_gate",
                status="planned:2",
            )
        ],
    )
    assert problems == []


def test_unknown_mode_is_reported(tmp_path: Path) -> None:
    problems = _problems(tmp_path, [_row(mode="mystery")])
    assert any("unknown mode" in p for p in problems)


def test_multi_gate_is_checked_per_edge(tmp_path: Path) -> None:
    """`+` で連ねた gate は 1 本ずつ検証する (metadata-schema が 2 本持つ)。"""
    problems = _problems(tmp_path, [_row(gate="ci:python + ci:no-such-job")])
    assert any("job not found" in p for p in problems)


# --------------------------------------------------------------------------
# 構造エラー (exit 2)
# --------------------------------------------------------------------------


def test_missing_header_is_structure_error(tmp_path: Path) -> None:
    with pytest.raises(cd.StructureError):
        cd.parse_catalog(_catalog(tmp_path, [_row()], header=False))


def test_zero_rows_is_structure_error(tmp_path: Path) -> None:
    with pytest.raises(cd.StructureError):
        cd.parse_catalog(_catalog(tmp_path, []))


def test_wrong_cell_count_is_structure_error(tmp_path: Path) -> None:
    with pytest.raises(cd.StructureError):
        cd.parse_catalog(_catalog(tmp_path, ["| a | b | c |"]))


def test_missing_catalog_is_structure_error(tmp_path: Path) -> None:
    with pytest.raises(cd.StructureError):
        cd.parse_catalog(tmp_path / "absent.md")


# --------------------------------------------------------------------------
# Phase 2 gates: exit codes / CLI options / line refs
# --------------------------------------------------------------------------


def test_exit_codes_documented_set_matches_code() -> None:
    """AGENTS.md の Exit Codes 表と実装が一致する。"""
    assert cd.check_exit_codes(REPO_ROOT) == []


def test_exit_codes_gate_detects_undocumented_code(tmp_path: Path) -> None:
    """実装にしか無い code と、表にしか無い code の両方を報告する。"""
    (tmp_path / "allaganeye").mkdir()
    (tmp_path / "allaganeye" / "cli.py").write_text(
        "raise typer.Exit(code=99)\n", encoding="utf-8"
    )
    (tmp_path / "AGENTS.md").write_text(
        "## Exit Codes\n\n| 0 | ok |\n| 1 | general |\n| 42 | ghost |\n",
        encoding="utf-8",
    )
    problems = cd.check_exit_codes(tmp_path)
    assert any("99" in p and "undocumented" in p for p in problems)
    assert any("42" in p and "never produced" in p for p in problems)


def test_exit_code_class_attributes_count_as_produced(tmp_path: Path) -> None:
    """`exit_code = N` (例外クラス) は produced に含める。"""
    (tmp_path / "allaganeye").mkdir()
    (tmp_path / "allaganeye" / "exceptions.py").write_text(
        "class E:\n    exit_code = 3\n", encoding="utf-8"
    )
    (tmp_path / "AGENTS.md").write_text(
        "## Exit Codes\n\n| 0 | ok |\n| 3 | ffmpeg |\n", encoding="utf-8"
    )
    assert cd.check_exit_codes(tmp_path) == []


def test_cli_options_documented_set_matches_runtime() -> None:
    """runtime registry の option 集合と docs/cli-spec.md が一致する。"""
    assert cd.check_cli_options(REPO_ROOT) == []


def test_cli_options_gate_reports_both_directions() -> None:
    problems = cd._compare_cli_options(
        {"--kept", "--undocumented"}, {"--kept", "--ghost"}
    )
    assert any("--undocumented" in p and "not documented" in p for p in problems)
    assert any("--ghost" in p and "not implemented" in p for p in problems)


def test_cli_options_are_compared_per_command() -> None:
    """共有 option が片方のコマンドから消えた drift を検出する。

    全体の和集合だけを見ると `--gpu` が `split` に残っている限り緑になる。
    Codex adversarial-review [P2]。
    """
    problems = cd._compare_cli_options_per_command(
        {"detect": {"--gpu", "--workers"}, "split": {"--gpu"}},
        {"detect": {"--workers"}, "split": {"--gpu"}},
    )
    assert any("detect" in p and "--gpu" in p for p in problems)


def test_cli_options_reports_command_set_drift() -> None:
    problems = cd._compare_cli_options_per_command(
        {"shown": set(), "hidden_in_doc": set()}, {"shown": set(), "ghost": set()}
    )
    assert any("hidden_in_doc" in p and "無い" in p for p in problems)
    assert any("ghost" in p and "実装に無い" in p for p in problems)


def test_line_refs_are_absent_from_living_docs() -> None:
    """living doc に行番号参照 (`path:NNN`) が無い (Phase 2 で 49 件を除去)。"""
    assert cd.check_line_refs(REPO_ROOT) == []


def test_line_refs_gate_detects_reference(tmp_path: Path) -> None:
    docs = tmp_path / "docs"
    docs.mkdir()
    (docs / "sample.md").write_text(
        "see `allaganeye/cli.py:12` for details\n", encoding="utf-8"
    )
    problems = cd.check_line_refs(tmp_path)
    assert any("sample.md" in p and "line reference" in p for p in problems)


def test_line_refs_allows_placeholder_and_history(tmp_path: Path) -> None:
    """`path/to/...` の記入例と、履歴記録 (`docs/superpowers/**`) は対象外。"""
    docs = tmp_path / "docs"
    (docs / "superpowers").mkdir(parents=True)
    (docs / "sample.md").write_text(
        "write `path/to/file.py:123` here\n", encoding="utf-8"
    )
    (docs / "superpowers" / "old.md").write_text(
        "`allaganeye/cli.py:12`\n", encoding="utf-8"
    )
    assert cd.check_line_refs(tmp_path) == []


# --------------------------------------------------------------------------
# Phase 3 gates: bulk threshold / required checks / path refs
# --------------------------------------------------------------------------


def test_bulk_threshold_matches_docs() -> None:
    assert cd.check_bulk_threshold(REPO_ROOT) == []


def test_bulk_threshold_gate_detects_drift(tmp_path: Path) -> None:
    docs = tmp_path / "docs"
    docs.mkdir()
    (tmp_path / "AGENTS.md").write_text(
        "- 9 件以上の issue 編集は確認必須\n", encoding="utf-8"
    )
    (docs / "l2-workflow.md").write_text("bulk 閾値 (3 件)\n", encoding="utf-8")
    problems = cd.check_bulk_threshold(tmp_path)
    assert any("9 件" in p and "3 件" in p for p in problems)


def test_bulk_threshold_gate_detects_second_occurrence_drift(tmp_path: Path) -> None:
    """2 箇所目の `bulk 閾値 (N 件)` が drift した場合も取り逃がさない。"""
    docs = tmp_path / "docs"
    docs.mkdir()
    (tmp_path / "AGENTS.md").write_text(
        "- 3 件以上の issue 編集は確認必須\n", encoding="utf-8"
    )
    (docs / "l2-workflow.md").write_text(
        "表: bulk 閾値 (3 件)\n本文: bulk 閾値 (5 件)\n", encoding="utf-8"
    )
    problems = cd.check_bulk_threshold(tmp_path)
    assert any("5 件" in p and "3 件" in p for p in problems)


def test_bulk_threshold_ignores_unrelated_counts(tmp_path: Path) -> None:
    """SSoT 値だけを変えても、無関係な「1 件」で green にならない (Codex [P2])。

    実 doc は「サンプル 1 件提示」等を含むため、全文検索だと閾値 3 -> 1 の
    変更を捕まえられない。宣言箇所を特定して比較することを固定する。
    """
    docs = tmp_path / "docs"
    docs.mkdir()
    (tmp_path / "AGENTS.md").write_text(
        "- 1 件以上の issue 編集は確認必須\n", encoding="utf-8"
    )
    (docs / "l2-workflow.md").write_text(
        (REPO_ROOT / "docs" / "l2-workflow.md").read_text(encoding="utf-8"),
        encoding="utf-8",
    )
    problems = cd.check_bulk_threshold(tmp_path)
    assert any("1 件" in p and "3 件" in p for p in problems)


def test_required_checks_exist_as_jobs() -> None:
    assert cd.check_required_checks(REPO_ROOT) == []


def test_required_checks_gate_detects_missing_job(tmp_path: Path) -> None:
    docs = tmp_path / "docs"
    workflows = tmp_path / ".github" / "workflows"
    docs.mkdir()
    workflows.mkdir(parents=True)
    (docs / "release-process.md").write_text(
        "## ブランチ保護と required status checks (#947)\n\n"
        "| check 名 | 定義元 | 役割 |\n| --- | --- | --- |\n"
        "| `python` | `.github/workflows/ci.yml` | x |\n"
        "| `ghost-job` | `.github/workflows/ci.yml` | x |\n",
        encoding="utf-8",
    )
    (workflows / "ci.yml").write_text(
        "jobs:\n  python:\n    runs-on: ubuntu\n", encoding="utf-8"
    )
    problems = cd.check_required_checks(tmp_path)
    assert any("ghost-job" in p for p in problems)


def test_path_refs_resolve() -> None:
    assert cd.check_path_refs(REPO_ROOT) == []


def test_path_refs_gate_detects_broken(tmp_path: Path) -> None:
    (tmp_path / "AGENTS.md").write_text(
        "see `docs/no_such_doc.md` for details\n", encoding="utf-8"
    )
    problems = cd.check_path_refs(tmp_path)
    assert any("no_such_doc" in p for p in problems)


def test_path_refs_skips_examples_and_unknown_roots(tmp_path: Path) -> None:
    (tmp_path / "AGENTS.md").write_text(
        "runtime `output/metadata.json` / example `path/to/file.py`\n",
        encoding="utf-8",
    )
    assert cd.check_path_refs(tmp_path) == []


# --------------------------------------------------------------------------
# main() の exit code
# --------------------------------------------------------------------------


def _run_main(monkeypatch: pytest.MonkeyPatch, catalog: Path) -> int:
    argv = [
        "check_declarations.py",
        "--repo-root",
        str(REPO_ROOT),
        "--catalog",
        str(catalog),
        "--gate-root",
        str(REPO_ROOT),
    ]
    monkeypatch.setattr(sys, "argv", argv)
    return cd.main()


def test_main_exit_zero_for_real_catalog(monkeypatch: pytest.MonkeyPatch) -> None:
    assert _run_main(monkeypatch, CATALOG_PATH) == 0


def test_main_exit_one_for_drift(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    catalog = _catalog(tmp_path, [_row(SSoT="allaganeye/does_not_exist.py")])
    assert _run_main(monkeypatch, catalog) == 1


def test_main_exit_two_for_structure_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    catalog = _catalog(tmp_path, [], header=False)
    assert _run_main(monkeypatch, catalog) == 2


# --------------------------------------------------------------------------
# indicator-events gate: block scope (#127 / Codex review 2026-11-16)
# --------------------------------------------------------------------------


def _event_repo(tmp_path: Path, doc_text: str) -> Path:
    """`schemas/metadata.schema.json` と 1 枚の doc だけを持つ最小 repo。"""
    schema_dir = tmp_path / "schemas"
    schema_dir.mkdir()
    (schema_dir / "metadata.schema.json").write_text(
        json.dumps(
            {
                "$defs": {
                    "HighlightEvent": {
                        "properties": {"signal_id": {}, "source": {}},
                    }
                }
            }
        ),
        encoding="utf-8",
    )
    (tmp_path / "doc.md").write_text(doc_text, encoding="utf-8")
    return tmp_path


def test_indicator_events_scopes_to_the_event_block(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """イベント定義 block の外にある同名語で緑にならない。

    `source` は他の節に普通に現れる語なので、doc 全体の部分文字列一致だと
    「定義を更新していないのに緑」になる (Codex review 2026-11-16 P2)。
    """
    root = _event_repo(
        tmp_path,
        "# doc\n\n## events\n\n| `signal_id` | id |\n\n## other\n\n`source` は別文脈。\n",
    )
    monkeypatch.setattr(cd, "_INDICATOR_EVENT_DOCS", (("doc.md", "## events", "## "),))

    problems = cd.check_indicator_events(root)

    assert any("source" in problem for problem in problems), problems
    assert not any("signal_id" in problem for problem in problems), problems


def test_indicator_events_accepts_a_complete_block(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = _event_repo(
        tmp_path,
        "# doc\n\n## events\n\n| `signal_id` | `source` |\n\n## other\n",
    )
    monkeypatch.setattr(cd, "_INDICATOR_EVENT_DOCS", (("doc.md", "## events", "## "),))

    assert cd.check_indicator_events(root) == []


def test_indicator_events_reports_a_missing_block(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """節ごと消えたら「検査不能」として red にする (silent skip しない)。"""
    root = _event_repo(tmp_path, "# doc\n\n`signal_id` `source`\n")
    monkeypatch.setattr(cd, "_INDICATOR_EVENT_DOCS", (("doc.md", "## events", "## "),))

    problems = cd.check_indicator_events(root)

    assert any("block" in problem for problem in problems), problems


def test_phase_split_thresholds_gate_detects_drift(tmp_path: Path) -> None:
    """check_phase_split_thresholds turns red when MAX_PHASE_FILES/LINES or exclusion counts drift."""
    assert cd.check_phase_split_thresholds(REPO_ROOT) == []

    (tmp_path / "scripts").mkdir()
    (tmp_path / ".github" / "scripts").mkdir(parents=True)
    py_src = (REPO_ROOT / "scripts" / "check_scope.py").read_text(encoding="utf-8")
    js_src = (REPO_ROOT / ".github" / "scripts" / "check-pr-checklist.js").read_text(
        encoding="utf-8"
    )

    # Drift MAX_PHASE_LINES in JS -> must report mismatch
    (tmp_path / "scripts" / "check_scope.py").write_text(py_src, encoding="utf-8")
    (tmp_path / ".github" / "scripts" / "check-pr-checklist.js").write_text(
        js_src.replace("const MAX_PHASE_LINES = 1000;", "const MAX_PHASE_LINES = 800;"),
        encoding="utf-8",
    )
    problems = cd.check_phase_split_thresholds(tmp_path)
    assert any("MAX_PHASE_LINES" in p for p in problems), problems

    # Drift a single regex pattern while keeping count=14 -> must also report mismatch
    (tmp_path / ".github" / "scripts" / "check-pr-checklist.js").write_text(
        js_src.replace("/^tests\\//,", "/^other_tests\\//,"),
        encoding="utf-8",
    )
    pattern_problems = cd.check_phase_split_thresholds(tmp_path)
    assert any("規模除外パターン集合が不一致" in p for p in pattern_problems), (
        pattern_problems
    )
