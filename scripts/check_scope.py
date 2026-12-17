#!/usr/bin/env python3
"""Multi-scope commit / diff detector based on path-to-scope mapping (M7, Refs #1236).

Relocated from the retired `.claude/hooks/preuse.py` so any agent, shell, or CI
workflow can validate staged paths, a git diff range, or explicit file paths
against `docs/issue-policy.md` §path↔scope 対応表.

Usage:
    python scripts/check_scope.py                       # check staged paths
    python scripts/check_scope.py --base origin/develop-0.4.0  # check diff vs base
    python scripts/check_scope.py path/a path/b         # check explicit paths

Exit codes:
    0 -- empty or single scope (clean)
    1 -- multi-scope (>= 2 distinct scopes) or unknown scope path detected
    2 -- structural error (e.g. git diff failed)
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

# ---------------------------------------------------------------
# M7: path↔scope multi-scope detection (Refs spec L-α、F6 #732 教訓)
# ---------------------------------------------------------------
# docs/issue-policy.md §path↔scope 対応表 と同期。新規 top-level dir を追加
# したらここも更新する。

_PATH_SCOPE_MAP: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"^allaganeye/"), "l1-cli"),
    (re.compile(r"^tests/"), "l1-cli"),
    (re.compile(r"^gui/src/"), "l2a-gui"),
    (re.compile(r"^gui/src-tauri/"), "l2a-gui"),
    (re.compile(r"^gui/scripts/"), "l2a-gui"),
    # gui/ 直下 catch-all (package.json / vite.config.ts / index.html / tsconfig*.json /
    # eslint.config.js / .prettierrc.json / README.md / .gitignore / package-lock.json 等)
    (re.compile(r"^gui/[^/]+$"), "l2a-gui"),
    (re.compile(r"^scripts/"), "l2b-installer"),
    (re.compile(r"^\.github/workflows/"), "l2-ci"),
    (re.compile(r"^\.github/ISSUE_TEMPLATE/"), "l2-workflow"),
    (re.compile(r"^\.agents/"), "l2-workflow"),
    (re.compile(r"^docs/"), "l2-docs"),
    (re.compile(r"^AGENTS\.md$"), "l2-docs"),
    (re.compile(r"^README\.md$"), "l2-docs"),
    (re.compile(r"^pyproject\.toml$"), "l1-cli"),
    (re.compile(r"^\.markdownlint-cli2\.yaml$"), "l2-ci"),
    (re.compile(r"^\.gitignore$"), "l2-workflow"),
]
"""(path regex, scope label) — docs/issue-policy.md §path↔scope 対応表 と同期。"""


def classify_path(path: str) -> str | None:
    """Return scope label for ``path`` or ``None`` if not in mapping."""
    normalized = path.replace("\\", "/")
    while normalized.startswith("./"):
        normalized = normalized[2:]
    for pattern, scope in _PATH_SCOPE_MAP:
        if pattern.match(normalized):
            return scope
    return None


def get_staged_paths(repo_root: Path) -> tuple[list[str], str | None]:
    """Run ``git diff --staged --name-only`` and return ``(paths, error)``."""
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "diff",
                "-z",
                "--staged",
                "--name-only",
            ],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=10,
        )
    except (subprocess.TimeoutExpired, FileNotFoundError, OSError) as exc:
        return [], f"git diff --staged failed: {exc}"
    if result.returncode != 0:
        msg = result.stderr.strip() or f"exit {result.returncode}"
        return [], f"git diff --staged failed: {msg}"
    return [p for p in result.stdout.split("\0") if p], None


def get_diff_paths(repo_root: Path, base: str) -> tuple[list[str], str | None]:
    """Run ``git diff --name-only <base>...HEAD`` and return ``(paths, error)``."""
    if not base or base.startswith("-"):
        return [], f"invalid --base ref: {base!r} (must not be empty or start with '-')"
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "diff",
                "-z",
                "--name-only",
                f"{base}...HEAD",
                "--",
            ],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=10,
        )
    except (subprocess.TimeoutExpired, FileNotFoundError, OSError) as exc:
        return [], f"git diff {base}...HEAD failed: {exc}"
    if result.returncode != 0:
        msg = result.stderr.strip() or f"exit {result.returncode}"
        return [], f"git diff {base}...HEAD failed: {msg}"
    return [p for p in result.stdout.split("\0") if p], None


def check_scope_creep(paths: list[str]) -> tuple[bool, str]:
    """Heuristic multi-scope detection.

    Returns ``(flagged, reason)``.

    - distinct scope count >= 2 -> flagged (multi-scope change, potential creep)
    - any unknown path -> flagged (table maintenance gap or new scope)
    - empty or single-scope -> clean (``False, ""``)
    """
    if not paths:
        return False, ""
    scopes: set[str] = set()
    unknown: list[str] = []
    for p in paths:
        s = classify_path(p)
        if s is None:
            unknown.append(p)
        else:
            scopes.add(s)
    if len(scopes) >= 2:
        return True, (
            f"multi-scope change detected (scopes: {sorted(scopes)}).\n"
            f"paths (first 5): {paths[:5]}.\n"
            "Iron Law 3 (scope-guard) チェック: 計画文書へ記録済みの直接の波及拡大 (impact-converge 準拠) "
            "またはユーザー承認済みの横断変更なら進行、無関係なスコープ外混入なら revert または別 issue 分離してください。\n"
            "参照: docs/issue-policy.md §path↔scope 対応表"
        )
    if unknown:
        return True, (
            f"unknown scope path(s) detected: {unknown[:5]}.\n"
            "docs/issue-policy.md §path↔scope 対応表 未登録の path です。"
            "意図的なら対応表・scripts/check_scope.py の同期更新を検討してください。"
        )
    return False, ""


# Backward-compatible aliases (migrated from .claude/hooks/preuse.py)
_classify_path = classify_path
_check_scope_creep = check_scope_creep


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check staged, diff, or explicit paths for multi-scope / unknown scope changes."
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path.cwd(),
        help="git repository root for staged/--base inspection (default: cwd)",
    )
    parser.add_argument(
        "--base",
        default=None,
        help="git base ref to diff against HEAD (`git diff --name-only <base>...HEAD`)",
    )
    parser.add_argument(
        "paths",
        nargs="*",
        help="explicit repo-relative paths to check (skips git invocation)",
    )
    args = parser.parse_args(argv)

    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8")  # type: ignore[union-attr]

    if args.paths and args.base is not None:
        parser.error("--base cannot be combined with explicit positional paths")

    if args.paths:
        paths = list(args.paths)
    elif args.base is not None:
        paths, err = get_diff_paths(args.repo_root.resolve(), args.base)
        if err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2
    else:
        paths, err = get_staged_paths(args.repo_root.resolve())
        if err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2

    flagged, reason = check_scope_creep(paths)
    if flagged:
        print(reason, file=sys.stderr)
        return 1
    if not paths:
        print("OK: no paths to check")
    else:
        scope = classify_path(paths[0])
        print(f"OK: single scope ({scope}, {len(paths)} path(s))")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
