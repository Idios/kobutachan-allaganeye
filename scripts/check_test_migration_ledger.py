#!/usr/bin/env python3
"""Validate pytest migration ledger consistency and retirement readiness (Layer 4).

Checks ``docs/superpowers/specs/2026-12-20-pytest-migration-ledger.json`` against
the actual ``tests/**/*.py`` tree.

Exit codes:
    0 -- ledger is consistent (and retirement-ready when ``--strict-retirement`` is set)
    1 -- drift or policy violation (unregistered file, reasonless deletion, count mismatch,
         or incomplete retirement under ``--strict-retirement``)
    2 -- structural error (missing/invalid JSON, missing required keys, duplicate paths)
"""

from __future__ import annotations

import argparse
import ast
import sys
import json
from collections import Counter
from pathlib import Path
from typing import Any

DEFAULT_LEDGER_REL = "docs/superpowers/specs/2026-12-20-pytest-migration-ledger.json"

REQUIRED_TOP_KEYS = (
    "schema_version",
    "total_test_files",
    "total_helper_files",
    "counts",
    "helper_counts",
    "test_files",
    "helper_files",
)

TEST_CATEGORIES = frozenset(
    {"keep-repo-guard", "keep-blackbox-gt", "port-to-rust", "retire-with-reason"}
)
TEST_STATUSES = frozenset(
    {
        "kept",
        "needs-decouple",
        "planned",
        "in-progress",
        "ported",
        "switched",
        "retired",
    }
)
HELPER_CATEGORIES = frozenset({"keep-helper", "retire-with-reason"})
HELPER_STATUSES = frozenset(
    {"kept", "needs-decouple", "planned", "in-progress", "retired"}
)
KEEP_CATEGORIES = frozenset({"keep-repo-guard", "keep-blackbox-gt", "keep-helper"})


class LedgerStructureError(Exception):
    """Raised when the ledger file or schema cannot be parsed (exit 2)."""


def is_test_filename(name: str) -> bool:
    """Return True if filename follows pytest discovery conventions."""
    return name.startswith("test_") or name.endswith("_test.py")


def _normalize_rel(path: str) -> str:
    return path.replace("\\", "/").lstrip("./")


def _non_empty_str(value: Any) -> bool:
    return isinstance(value, str) and bool(value.strip())


def _load_ledger(ledger_path: Path) -> dict[str, Any]:
    if not ledger_path.is_file():
        raise LedgerStructureError(f"ledger not found: {ledger_path}")
    try:
        data = json.loads(ledger_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise LedgerStructureError(
            f"invalid ledger JSON ({ledger_path}): {exc}"
        ) from exc
    if not isinstance(data, dict):
        raise LedgerStructureError("ledger root must be a JSON object")
    missing = [k for k in REQUIRED_TOP_KEYS if k not in data]
    if missing:
        raise LedgerStructureError(f"missing required top-level keys: {missing}")
    if not isinstance(data["test_files"], list) or not isinstance(
        data["helper_files"], list
    ):
        raise LedgerStructureError("test_files and helper_files must be arrays")
    if not isinstance(data["counts"], dict) or not isinstance(
        data["helper_counts"], dict
    ):
        raise LedgerStructureError("counts and helper_counts must be objects")
    return data


def _find_allaganeye_imports(py_path: Path) -> list[str]:
    """Return sorted ``allaganeye`` import targets found via AST."""
    tree = ast.parse(py_path.read_text(encoding="utf-8"), filename=str(py_path))
    found: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "allaganeye" or alias.name.startswith("allaganeye."):
                    found.add(alias.name)
        elif isinstance(node, ast.ImportFrom) and node.module is not None:
            if node.module == "allaganeye" or node.module.startswith("allaganeye."):
                found.add(node.module)
    return sorted(found)


def _index_entries(
    entries: list[Any],
    *,
    kind: str,
    valid_categories: frozenset[str],
    valid_statuses: frozenset[str],
) -> tuple[dict[str, dict[str, Any]], Counter[str], list[str]]:
    by_path: dict[str, dict[str, Any]] = {}
    counts: Counter[str] = Counter()
    problems: list[str] = []
    for idx, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise LedgerStructureError(f"{kind}[{idx}] must be an object")
        raw_path = entry.get("path")
        if not _non_empty_str(raw_path):
            raise LedgerStructureError(f"{kind}[{idx}] missing non-empty path")
        rel = _normalize_rel(str(raw_path))
        if rel in by_path:
            raise LedgerStructureError(f"duplicate {kind} path in ledger: {rel}")
        by_path[rel] = entry

        category = entry.get("category")
        status = entry.get("status")
        if category not in valid_categories:
            problems.append(f"{rel}: invalid {kind} category {category!r}")
        else:
            counts[str(category)] += 1
        if status not in valid_statuses:
            problems.append(f"{rel}: invalid {kind} status {status!r}")
        if category == "retire-with-reason":
            if not _non_empty_str(entry.get("retire_reason")):
                problems.append(f"{rel}: retire-with-reason missing retire_reason")
            if not _non_empty_str(entry.get("alternative_guarantee")):
                problems.append(
                    f"{rel}: retire-with-reason missing alternative_guarantee"
                )
        if kind == "test_files" and category == "port-to-rust":
            if not _non_empty_str(entry.get("rust_target")):
                problems.append(f"{rel}: port-to-rust missing rust_target")
    return by_path, counts, problems


def _scan_actual_files(tests_dir: Path, repo_root: Path) -> tuple[set[str], set[str]]:
    if not tests_dir.is_dir():
        raise LedgerStructureError(f"tests directory not found: {tests_dir}")
    actual_tests: set[str] = set()
    actual_helpers: set[str] = set()
    for path in tests_dir.rglob("*.py"):
        if "__pycache__" in path.parts:
            continue
        rel = path.relative_to(repo_root).as_posix()
        if is_test_filename(path.name):
            actual_tests.add(rel)
        else:
            actual_helpers.add(rel)
    return actual_tests, actual_helpers


def validate_ledger(
    repo_root: Path,
    ledger_path: Path,
    *,
    strict_retirement: bool = False,
) -> list[str]:
    """Validate ledger JSON against ``repo_root/tests/**/*.py`` and return violations."""
    data = _load_ledger(ledger_path)
    test_map, test_counts, problems = _index_entries(
        data["test_files"],
        kind="test_files",
        valid_categories=TEST_CATEGORIES,
        valid_statuses=TEST_STATUSES,
    )
    helper_map, helper_counts, helper_problems = _index_entries(
        data["helper_files"],
        kind="helper_files",
        valid_categories=HELPER_CATEGORIES,
        valid_statuses=HELPER_STATUSES,
    )
    problems.extend(helper_problems)

    overlap = sorted(set(test_map) & set(helper_map))
    if overlap:
        raise LedgerStructureError(
            f"paths present in both test_files and helper_files: {overlap}"
        )

    if data["total_test_files"] != len(test_map):
        problems.append(
            f"total_test_files mismatch: declared={data['total_test_files']} actual={len(test_map)}"
        )
    if data["total_helper_files"] != len(helper_map):
        problems.append(
            "total_helper_files mismatch: "
            f"declared={data['total_helper_files']} actual={len(helper_map)}"
        )
    if dict(data["counts"]) != dict(test_counts):
        problems.append(
            f"counts mismatch: declared={data['counts']} actual={dict(test_counts)}"
        )
    if dict(data["helper_counts"]) != dict(helper_counts):
        problems.append(
            f"helper_counts mismatch: declared={data['helper_counts']} actual={dict(helper_counts)}"
        )

    actual_tests, actual_helpers = _scan_actual_files(repo_root / "tests", repo_root)

    for rel in sorted(actual_tests - set(test_map)):
        problems.append(f"unregistered test file: {rel}")
    for rel in sorted(actual_helpers - set(helper_map)):
        problems.append(f"unregistered helper file: {rel}")

    for rel, entry in sorted(test_map.items()):
        category = entry.get("category")
        status = entry.get("status")
        exists = rel in actual_tests
        if not exists and not (
            (category == "retire-with-reason" and status == "retired")
            or (category == "port-to-rust" and status == "ported")
        ):
            problems.append(
                f"missing test file without completed status: {rel} "
                f"(category={category}, status={status})"
            )
        if exists and status == "retired":
            problems.append(f"retired test file still exists on disk: {rel}")

    for rel, entry in sorted(helper_map.items()):
        category = entry.get("category")
        status = entry.get("status")
        exists = rel in actual_helpers
        if not exists and not (
            category == "retire-with-reason" and status == "retired"
        ):
            problems.append(
                f"missing helper file without retired status: {rel} "
                f"(category={category}, status={status})"
            )
        if exists and status == "retired":
            problems.append(f"retired helper file still exists on disk: {rel}")

    if strict_retirement:
        for rel, entry in sorted(test_map.items()):
            category = entry.get("category")
            status = entry.get("status")
            if category == "port-to-rust" and status != "ported":
                problems.append(
                    f"strict: port-to-rust not ported: {rel} (status={status})"
                )
            if category == "keep-blackbox-gt" and status != "switched":
                problems.append(
                    f"strict: keep-blackbox-gt not switched: {rel} (status={status})"
                )
            if category == "retire-with-reason" and status != "retired":
                problems.append(
                    f"strict: retire-with-reason not retired: {rel} (status={status})"
                )
            if category in KEEP_CATEGORIES and (
                status == "needs-decouple" or entry.get("decouple_required") is True
            ):
                problems.append(f"strict: kept test still needs decouple: {rel}")
            if category in KEEP_CATEGORIES and rel in actual_tests:
                imports = _find_allaganeye_imports(repo_root / rel)
                if imports:
                    problems.append(
                        f"strict: kept test imports allaganeye: {rel} ({imports})"
                    )

        for rel, entry in sorted(helper_map.items()):
            category = entry.get("category")
            status = entry.get("status")
            if category == "retire-with-reason" and status != "retired":
                problems.append(
                    f"strict: retire-with-reason helper not retired: {rel} (status={status})"
                )
            if category in KEEP_CATEGORIES and (
                status == "needs-decouple" or entry.get("decouple_required") is True
            ):
                problems.append(f"strict: kept helper still needs decouple: {rel}")
            if category in KEEP_CATEGORIES and rel in actual_helpers:
                imports = _find_allaganeye_imports(repo_root / rel)
                if imports:
                    problems.append(
                        f"strict: kept helper imports allaganeye: {rel} ({imports})"
                    )

    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repo-root", type=Path, default=None, help="Repository root path"
    )
    parser.add_argument(
        "--ledger", type=Path, default=None, help="Path to migration ledger JSON"
    )
    parser.add_argument(
        "--strict-retirement",
        action="store_true",
        help="Enforce PR 3-8 retirement readiness (all migrations complete, zero allaganeye imports)",
    )
    args = parser.parse_args(argv)

    repo_root = (
        args.repo_root.resolve()
        if args.repo_root is not None
        else Path(__file__).resolve().parents[1]
    )
    ledger_path = (
        args.ledger.resolve()
        if args.ledger is not None
        else repo_root / DEFAULT_LEDGER_REL
    )

    try:
        problems = validate_ledger(
            repo_root,
            ledger_path,
            strict_retirement=args.strict_retirement,
        )
    except LedgerStructureError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    if problems:
        for item in problems:
            print(f"FAIL: {item}", file=sys.stderr)
        print(f"FAIL: {len(problems)} migration ledger violation(s)", file=sys.stderr)
        return 1

    mode = "strict-retirement" if args.strict_retirement else "sync"
    print(f"OK: pytest migration ledger valid ({mode})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
