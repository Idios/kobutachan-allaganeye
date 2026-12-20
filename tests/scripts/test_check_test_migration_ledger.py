"""Tests for scripts/check_test_migration_ledger.py (Layer 4 gate)."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT = REPO_ROOT / "scripts" / "check_test_migration_ledger.py"


def _run_guard(
    repo_root: Path,
    *,
    ledger: Path | None = None,
    strict: bool = False,
) -> subprocess.CompletedProcess[str]:
    cmd = [sys.executable, str(SCRIPT), "--repo-root", str(repo_root)]
    if ledger is not None:
        cmd.extend(["--ledger", str(ledger)])
    if strict:
        cmd.append("--strict-retirement")
    return subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8")


def _write_ledger(path: Path, data: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2), encoding="utf-8")


def _make_synthetic_repo(
    tmp_path: Path,
    *,
    test_files: list[dict[str, Any]],
    helper_files: list[dict[str, Any]] | None = None,
    disk_files: dict[str, str] | None = None,
) -> Path:
    helpers = helper_files or []
    (tmp_path / "tests").mkdir(parents=True, exist_ok=True)
    for rel, content in (disk_files or {}).items():
        p = tmp_path / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    counts: dict[str, int] = {}
    for entry in test_files:
        cat = str(entry["category"])
        counts[cat] = counts.get(cat, 0) + 1
    helper_counts: dict[str, int] = {}
    for entry in helpers:
        cat = str(entry["category"])
        helper_counts[cat] = helper_counts.get(cat, 0) + 1
    ledger = tmp_path / "docs/superpowers/specs/2026-12-20-pytest-migration-ledger.json"
    _write_ledger(
        ledger,
        {
            "schema_version": 1,
            "total_test_files": len(test_files),
            "total_helper_files": len(helpers),
            "counts": counts,
            "helper_counts": helper_counts,
            "test_files": test_files,
            "helper_files": helpers,
        },
    )
    return ledger


def test_real_repo_ledger_passes() -> None:
    proc = _run_guard(REPO_ROOT)
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"


def test_synthetic_clean_repo_passes(tmp_path: Path) -> None:
    _make_synthetic_repo(
        tmp_path,
        test_files=[
            {
                "path": "tests/test_guard.py",
                "category": "keep-repo-guard",
                "status": "kept",
                "decouple_required": False,
            },
            {
                "path": "tests/test_core.py",
                "category": "port-to-rust",
                "status": "planned",
                "rust_target": "crates/allaganeye-core::core",
            },
        ],
        helper_files=[
            {
                "path": "tests/helper.py",
                "category": "keep-helper",
                "status": "kept",
                "decouple_required": False,
            }
        ],
        disk_files={
            "tests/test_guard.py": "def test_ok(): pass\n",
            "tests/test_core.py": "import allaganeye\n",
            "tests/helper.py": "X = 1\n",
        },
    )
    proc = _run_guard(tmp_path)
    assert proc.returncode == 0, proc.stderr


def test_unregistered_test_and_helper_fail(tmp_path: Path) -> None:
    _make_synthetic_repo(
        tmp_path,
        test_files=[],
        disk_files={
            "tests/test_new.py": "def test_new(): pass\n",
            "tests/new_helper.py": "Y = 2\n",
        },
    )
    proc = _run_guard(tmp_path)
    assert proc.returncode == 1
    assert "unregistered test file: tests/test_new.py" in proc.stderr
    assert "unregistered helper file: tests/new_helper.py" in proc.stderr


def test_reasonless_deletion_and_retired_still_on_disk_fail(tmp_path: Path) -> None:
    _make_synthetic_repo(
        tmp_path,
        test_files=[
            {
                "path": "tests/test_gone.py",
                "category": "port-to-rust",
                "status": "planned",
                "rust_target": "crates/allaganeye-core::gone",
            },
            {
                "path": "tests/test_still_here.py",
                "category": "retire-with-reason",
                "status": "retired",
                "retire_reason": "obsolete",
                "alternative_guarantee": "none needed",
            },
        ],
        disk_files={"tests/test_still_here.py": "def test_old(): pass\n"},
    )
    proc = _run_guard(tmp_path)
    assert proc.returncode == 1
    assert (
        "missing test file without completed status: tests/test_gone.py" in proc.stderr
    )
    assert (
        "retired test file still exists on disk: tests/test_still_here.py"
        in proc.stderr
    )


def test_missing_retire_reason_and_count_mismatch_fail(tmp_path: Path) -> None:
    ledger = _make_synthetic_repo(
        tmp_path,
        test_files=[
            {
                "path": "tests/test_audio.py",
                "category": "retire-with-reason",
                "status": "planned",
                "retire_reason": "",
                "alternative_guarantee": "",
            }
        ],
        disk_files={"tests/test_audio.py": "def test_a(): pass\n"},
    )
    raw = json.loads(ledger.read_text(encoding="utf-8"))
    raw["total_test_files"] = 99
    ledger.write_text(json.dumps(raw), encoding="utf-8")
    proc = _run_guard(tmp_path)
    assert proc.returncode == 1
    assert "missing retire_reason" in proc.stderr
    assert "missing alternative_guarantee" in proc.stderr
    assert "total_test_files mismatch" in proc.stderr


def test_strict_retirement_catches_incomplete_and_allaganeye_imports(
    tmp_path: Path,
) -> None:
    _make_synthetic_repo(
        tmp_path,
        test_files=[
            {
                "path": "tests/test_guard.py",
                "category": "keep-repo-guard",
                "status": "kept",
                "decouple_required": False,
            },
            {
                "path": "tests/test_gt.py",
                "category": "keep-blackbox-gt",
                "status": "planned",
                "decouple_required": True,
            },
            {
                "path": "tests/test_port.py",
                "category": "port-to-rust",
                "status": "planned",
                "rust_target": "crates/allaganeye-core::port",
            },
        ],
        disk_files={
            "tests/test_guard.py": "from allaganeye.config import Config\n",
            "tests/test_gt.py": "def test_gt(): pass\n",
            "tests/test_port.py": "def test_p(): pass\n",
        },
    )
    proc = _run_guard(tmp_path, strict=True)
    assert proc.returncode == 1
    assert "strict: kept test imports allaganeye: tests/test_guard.py" in proc.stderr
    assert "strict: keep-blackbox-gt not switched: tests/test_gt.py" in proc.stderr
    assert "strict: kept test still needs decouple: tests/test_gt.py" in proc.stderr
    assert "strict: port-to-rust not ported: tests/test_port.py" in proc.stderr


def test_strict_retirement_passes_when_complete(tmp_path: Path) -> None:
    _make_synthetic_repo(
        tmp_path,
        test_files=[
            {
                "path": "tests/test_guard.py",
                "category": "keep-repo-guard",
                "status": "kept",
                "decouple_required": False,
            },
            {
                "path": "tests/test_gt.py",
                "category": "keep-blackbox-gt",
                "status": "switched",
                "decouple_required": False,
            },
            {
                "path": "tests/test_port.py",
                "category": "port-to-rust",
                "status": "ported",
                "rust_target": "crates/allaganeye-core::port",
            },
            {
                "path": "tests/test_old.py",
                "category": "retire-with-reason",
                "status": "retired",
                "retire_reason": "retired",
                "alternative_guarantee": "rust tests",
            },
        ],
        disk_files={
            "tests/test_guard.py": "import pathlib\n",
            "tests/test_gt.py": "import subprocess\n",
        },
    )
    proc = _run_guard(tmp_path, strict=True)
    assert proc.returncode == 0, proc.stderr


def test_structural_errors_return_2(tmp_path: Path) -> None:
    missing = tmp_path / "missing.json"
    assert _run_guard(tmp_path, ledger=missing).returncode == 2

    bad_json = tmp_path / "bad.json"
    bad_json.write_text("{not json", encoding="utf-8")
    assert _run_guard(tmp_path, ledger=bad_json).returncode == 2

    missing_keys = tmp_path / "incomplete.json"
    missing_keys.write_text(json.dumps({"schema_version": 1}), encoding="utf-8")
    assert _run_guard(tmp_path, ledger=missing_keys).returncode == 2

    dup = tmp_path / "dup.json"
    (tmp_path / "tests").mkdir(exist_ok=True)
    _write_ledger(
        dup,
        {
            "schema_version": 1,
            "total_test_files": 2,
            "total_helper_files": 0,
            "counts": {"keep-repo-guard": 2},
            "helper_counts": {},
            "test_files": [
                {
                    "path": "tests/test_a.py",
                    "category": "keep-repo-guard",
                    "status": "kept",
                },
                {
                    "path": "tests/test_a.py",
                    "category": "keep-repo-guard",
                    "status": "kept",
                },
            ],
            "helper_files": [],
        },
    )
    assert _run_guard(tmp_path, ledger=dup).returncode == 2
