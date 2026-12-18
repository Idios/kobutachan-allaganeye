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


MAX_PHASE_FILES = 30
MAX_PHASE_LINES = 1000


def _parse_numstat_z(stdout: str) -> tuple[list[str], int, int]:
    """Parse ``git diff -z --numstat`` into ``(scope_paths, file_count, total_lines)``.

    For rename/copy entries (``added\\tdeleted\\t\\0old_path\\0new_path\\0``), both
    ``old_path`` and ``new_path`` are included in ``scope_paths`` so cross-scope
    moves are detected, while ``file_count`` counts the entry as 1 changed file.
    """
    tokens = stdout.split("\0")
    scope_paths: list[str] = []
    file_count = 0
    total_lines = 0
    idx = 0
    while idx < len(tokens):
        entry = tokens[idx]
        if not entry:
            idx += 1
            continue
        parts = entry.split("\t", 2)
        if len(parts) != 3:
            idx += 1
            continue
        added_s, deleted_s, path_part = parts
        if added_s.isdigit():
            total_lines += int(added_s)
        if deleted_s.isdigit():
            total_lines += int(deleted_s)
        if path_part == "":
            old_p = tokens[idx + 1] if idx + 1 < len(tokens) else ""
            new_p = tokens[idx + 2] if idx + 2 < len(tokens) else ""
            if old_p:
                scope_paths.append(old_p)
            if new_p and new_p != old_p:
                scope_paths.append(new_p)
            if old_p or new_p:
                file_count += 1
            idx += 3
        else:
            scope_paths.append(path_part)
            file_count += 1
            idx += 1
    return scope_paths, file_count, total_lines


def get_staged_stats(
    repo_root: Path,
) -> tuple[list[str], int, int, str | None]:
    """Run ``git diff -z --staged --numstat`` and return ``(scope_paths, file_count, total_lines, error)``."""
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "diff",
                "-z",
                "--staged",
                "--numstat",
            ],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=10,
        )
    except (subprocess.TimeoutExpired, FileNotFoundError, OSError) as exc:
        return [], 0, 0, f"git diff --staged failed: {exc}"
    if result.returncode != 0:
        msg = result.stderr.strip() or f"exit {result.returncode}"
        return [], 0, 0, f"git diff --staged failed: {msg}"
    scope_paths, file_count, total_lines = _parse_numstat_z(result.stdout)
    return scope_paths, file_count, total_lines, None


def get_staged_paths(repo_root: Path) -> tuple[list[str], str | None]:
    """Run ``git diff --staged`` and return ``(paths, error)``."""
    paths, _, _, err = get_staged_stats(repo_root)
    return paths, err


def get_diff_stats(
    repo_root: Path, base: str
) -> tuple[list[str], int, int, str | None]:
    """Run ``git diff -z --numstat <base>...HEAD`` and return ``(scope_paths, file_count, total_lines, error)``."""
    if not base or base.startswith("-"):
        return (
            [],
            0,
            0,
            f"invalid --base ref: {base!r} (must not be empty or start with '-')",
        )
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "diff",
                "-z",
                "--numstat",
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
        return [], 0, 0, f"git diff {base}...HEAD failed: {exc}"
    if result.returncode != 0:
        msg = result.stderr.strip() or f"exit {result.returncode}"
        return [], 0, 0, f"git diff {base}...HEAD failed: {msg}"
    scope_paths, file_count, total_lines = _parse_numstat_z(result.stdout)
    return scope_paths, file_count, total_lines, None


def get_diff_paths(repo_root: Path, base: str) -> tuple[list[str], str | None]:
    """Run ``git diff --name-only <base>...HEAD`` and return ``(paths, error)``."""
    paths, _, _, err = get_diff_stats(repo_root, base)
    return paths, err


def check_change_size(
    file_count: int,
    line_count: int,
    max_files: int = MAX_PHASE_FILES,
    max_lines: int = MAX_PHASE_LINES,
) -> tuple[bool, str]:
    """Check whether diff size exceeds pre-PR Phase split thresholds."""
    reasons: list[str] = []
    if file_count > max_files:
        reasons.append(f"touched files {file_count} > {max_files}")
    if line_count > max_lines:
        reasons.append(f"changed lines {line_count} > {max_lines}")
    if not reasons:
        return False, ""
    return True, (
        f"Phase split threshold exceeded ({', '.join(reasons)}).\n"
        "PR 作成前に Phase 分割を検討してください (`docs/refactor-pattern.md` / Iron Law 3)。\n"
        "ユーザー承認済みの大規模変更である場合は `--allow-large` を指定してください。"
    )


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
        help="git base ref to diff against HEAD (`git diff --numstat <base>...HEAD`)",
    )
    parser.add_argument(
        "--allow-large",
        action="store_true",
        help="skip pre-PR Phase split threshold check (>30 files or >1000 changed lines)",
    )
    parser.add_argument(
        "--max-files",
        type=int,
        default=MAX_PHASE_FILES,
        help=f"maximum touched files before Phase split warning (default: {MAX_PHASE_FILES})",
    )
    parser.add_argument(
        "--max-lines",
        type=int,
        default=MAX_PHASE_LINES,
        help=f"maximum changed lines (add+del) before Phase split warning (default: {MAX_PHASE_LINES})",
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
    if args.max_files < 1 or args.max_lines < 1:
        parser.error("--max-files and --max-lines must be >= 1")

    file_count: int | None = None
    total_lines: int | None = None
    if args.paths:
        paths = list(args.paths)
    elif args.base is not None:
        paths, file_count, total_lines, err = get_diff_stats(
            args.repo_root.resolve(), args.base
        )
        if err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2
    else:
        paths, file_count, total_lines, err = get_staged_stats(args.repo_root.resolve())
        if err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2

    errors: list[str] = []
    flagged, reason = check_scope_creep(paths)
    if flagged:
        errors.append(reason)
    if file_count is not None and total_lines is not None and not args.allow_large:
        size_flagged, size_reason = check_change_size(
            file_count,
            total_lines,
            max_files=args.max_files,
            max_lines=args.max_lines,
        )
        if size_flagged:
            errors.append(size_reason)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    if not paths:
        print("OK: no paths to check")
    else:
        scope = classify_path(paths[0])
        shown_count = file_count if file_count is not None else len(paths)
        print(f"OK: single scope ({scope}, {shown_count} path(s))")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
