#!/usr/bin/env python3
"""Multi-scope and Phase-split diff detector based on path-to-scope mapping (M7, Refs #1236).

Relocated from the retired `.claude/hooks/preuse.py` so any agent, shell, or CI
workflow can validate staged paths, a git diff range, or explicit file paths
against `docs/issue-policy.md` §path↔scope 対応表 and pre-PR Phase split size
thresholds (`effective_files <= 30` and `effective_added_lines <= 1000`).

Usage:
    python scripts/check_scope.py                                        # check staged paths & size
    python scripts/check_scope.py --base origin/develop-0.4.0            # check diff vs base
    python scripts/check_scope.py --base origin/develop-0.4.0 --allow-multi-scope
    python scripts/check_scope.py path/a path/b                          # check explicit paths

Exit codes:
    0 -- empty or clean (within scope / size limits)
    1 -- multi-scope (>= 2 distinct scopes without --allow-multi-scope),
         unknown scope path, or Phase split threshold exceeded (without --allow-large)
    2 -- structural error (e.g. git diff failed or invalid arguments)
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
    (re.compile(r"^crates/"), "l1-cli"),
    (re.compile(r"^Cargo\.toml$"), "l1-cli"),
    (re.compile(r"^Cargo\.lock$"), "l1-cli"),
    (re.compile(r"^tests/"), "l1-cli"),
    (re.compile(r"^schemas/"), "l1-cli"),
    (re.compile(r"^gui/src/"), "l2a-gui"),
    (re.compile(r"^gui/src-tauri/"), "l2a-gui"),
    (re.compile(r"^gui/scripts/"), "l2a-gui"),
    # gui/ 直下 catch-all (package.json / vite.config.ts / index.html / tsconfig*.json /
    # .oxlintrc.json / .oxfmtrc.json / README.md / .gitignore / package-lock.json 等)
    (re.compile(r"^gui/[^/]+$"), "l2a-gui"),
    (re.compile(r"^scripts/"), "l2b-installer"),
    (re.compile(r"^\.github/workflows/"), "l2-ci"),
    (re.compile(r"^\.github/scripts/"), "l2-ci"),
    (re.compile(r"^\.github/dependabot\.yml$"), "l2-ci"),
    (re.compile(r"^\.github/ISSUE_TEMPLATE/"), "l2-workflow"),
    (re.compile(r"^\.github/pull_request_template\.md$"), "l2-workflow"),
    (re.compile(r"^\.agents/"), "l2-workflow"),
    (re.compile(r"^\.vscode/"), "l2-workflow"),
    (re.compile(r"^docs/"), "l2-docs"),
    (re.compile(r"^image/"), "l2-docs"),
    (re.compile(r"^assets/"), "l2-docs"),
    (re.compile(r"^_includes/"), "l2-docs"),
    (re.compile(r"^_layouts/"), "l2-docs"),
    (re.compile(r"^_config\.yml$"), "l2-docs"),
    (re.compile(r"^404\.md$"), "l2-docs"),
    (re.compile(r"^AGENTS\.md$"), "l2-docs"),
    (re.compile(r"^README\.md$"), "l2-docs"),
    (re.compile(r"^CHANGELOG\.md$"), "l2-docs"),
    (re.compile(r"^LICENSE$"), "l2-docs"),
    (re.compile(r"^pyproject\.toml$"), "l1-cli"),
    (re.compile(r"^constraints\.txt$"), "l1-cli"),
    (re.compile(r"^\.rumdl\.toml$"), "l2-ci"),
    (re.compile(r"^\.gitignore$"), "l2-workflow"),
    (re.compile(r"^\.gitattributes$"), "l2-workflow"),
]
"""(path regex, scope label) — docs/issue-policy.md §path↔scope 対応表 と同期。"""

_SIZE_EXCLUDED_PATTERNS: tuple[re.Pattern[str], ...] = (
    # Tests
    re.compile(r"^tests/"),
    re.compile(r"^gui/src/.*\.(?:test|spec)\.[^/]+$"),
    re.compile(r"^gui/src/test-setup\.ts$"),
    re.compile(r"^gui/src-tauri/tests/"),
    re.compile(r"^crates/[^/]+/tests/"),
    re.compile(r"^scripts/tests/"),
    re.compile(r"^\.github/scripts/.*\.test\.[^/]+$"),
    # Generated / baseline ledgers
    re.compile(r"^gui/mutation-baseline\.json$"),
    re.compile(r"^gui/mutator\.accepted\.json$"),
    re.compile(r"^image/screenshot-manifest\.json$"),
    re.compile(r"^allaganeye/metadata_types\.py$"),
    re.compile(r"^gui/src/types/metadata\.generated\.ts$"),
    re.compile(r"^gui/src/types/tauri-bindings\.generated\.ts$"),
    re.compile(r"^Cargo\.lock$"),
    # Planning / archive / audit records
    re.compile(r"^docs/superpowers/"),
    re.compile(r"^docs/archive/"),
    re.compile(r"^docs/audits/"),
)
"""Paths excluded from effective file count and effective added line count (SSoT synced with check-pr-checklist.js)."""


def _normalize_path(path: str) -> str:
    normalized = path.replace("\\", "/")
    while normalized.startswith("./"):
        normalized = normalized[2:]
    return normalized


def classify_path(path: str) -> str | None:
    """Return scope label for ``path`` or ``None`` if not in mapping."""
    normalized = _normalize_path(path)
    for pattern, scope in _PATH_SCOPE_MAP:
        if pattern.match(normalized):
            return scope
    return None


def is_excluded_from_size_count(path: str) -> bool:
    """Return True if ``path`` is excluded from effective file / effective added line counts."""
    normalized = _normalize_path(path)
    return any(pattern.match(normalized) for pattern in _SIZE_EXCLUDED_PATTERNS)


MAX_PHASE_FILES = 30
MAX_PHASE_LINES = 1000


def _parse_numstat_z(
    stdout: str, *, deleted_paths: set[str] | None = None
) -> tuple[list[str], int, int]:
    """Parse ``git diff -z --numstat`` into ``(scope_paths, effective_files, effective_added_lines)``.

    - For rename/copy entries (``added\\tdeleted\\t\\0old_path\\0new_path\\0``), both
      ``old_path`` and ``new_path`` are included in ``scope_paths`` so cross-scope
      moves are detected, while ``effective_files`` counts ``new_path`` once (unless excluded).
    - Excluded paths (tests, generated ledgers, superpowers/archive/audits) and pure file
      deletions (in ``deleted_paths``) do not increment ``effective_files`` or ``effective_added_lines``.
    - Deleted lines never increment ``effective_added_lines``.
    """
    deleted_norm = (
        {_normalize_path(p) for p in deleted_paths}
        if deleted_paths is not None
        else set()
    )
    tokens = stdout.split("\0")
    scope_paths: list[str] = []
    effective_files = 0
    effective_added_lines = 0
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
        added_s, _deleted_s, path_part = parts
        added_lines = int(added_s) if added_s.isdigit() else 0
        if path_part == "":
            old_p = tokens[idx + 1] if idx + 1 < len(tokens) else ""
            new_p = tokens[idx + 2] if idx + 2 < len(tokens) else ""
            if old_p:
                scope_paths.append(old_p)
            if new_p and new_p != old_p:
                scope_paths.append(new_p)
            target_p = new_p or old_p
            if (
                target_p
                and _normalize_path(target_p) not in deleted_norm
                and not is_excluded_from_size_count(target_p)
            ):
                effective_files += 1
                effective_added_lines += added_lines
            idx += 3
        else:
            scope_paths.append(path_part)
            if _normalize_path(
                path_part
            ) not in deleted_norm and not is_excluded_from_size_count(path_part):
                effective_files += 1
                effective_added_lines += added_lines
            idx += 1
    return scope_paths, effective_files, effective_added_lines


def _get_deleted_paths(
    repo_root: Path, git_diff_args: list[str]
) -> tuple[set[str], str | None]:
    """Run ``git diff -z --name-only --diff-filter=D`` to identify purely deleted files."""
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "-c",
                "diff.renames=true",
                "diff",
                "-z",
                "--name-only",
                "--diff-filter=D",
                *git_diff_args,
            ],
            cwd=str(repo_root),
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=10,
        )
    except (subprocess.TimeoutExpired, FileNotFoundError, OSError) as exc:
        return set(), str(exc)
    if result.returncode != 0:
        msg = result.stderr.strip() or f"exit {result.returncode}"
        return set(), msg
    return {p for p in result.stdout.split("\0") if p}, None


def get_staged_stats(
    repo_root: Path,
) -> tuple[list[str], int, int, str | None]:
    """Run ``git diff -z --staged --numstat`` and return ``(scope_paths, effective_files, effective_added_lines, error)``."""
    deleted_paths, del_err = _get_deleted_paths(repo_root, ["--staged", "--"])
    if del_err is not None and del_err:
        return [], 0, 0, f"git diff --staged failed: {del_err}"
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "-c",
                "diff.renames=true",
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
    scope_paths, effective_files, effective_added_lines = _parse_numstat_z(
        result.stdout, deleted_paths=deleted_paths
    )
    return scope_paths, effective_files, effective_added_lines, None


def get_staged_paths(repo_root: Path) -> tuple[list[str], str | None]:
    """Run ``git diff --staged`` and return ``(paths, error)``."""
    paths, _, _, err = get_staged_stats(repo_root)
    return paths, err


def get_diff_stats(
    repo_root: Path, base: str
) -> tuple[list[str], int, int, str | None]:
    """Run ``git diff -z --numstat <base>...HEAD`` and return ``(scope_paths, effective_files, effective_added_lines, error)``."""
    if not base or base.startswith("-"):
        return (
            [],
            0,
            0,
            f"invalid --base ref: {base!r} (must not be empty or start with '-')",
        )
    deleted_paths, del_err = _get_deleted_paths(repo_root, [f"{base}...HEAD", "--"])
    if del_err is not None and del_err:
        return [], 0, 0, f"git diff {base}...HEAD failed: {del_err}"
    try:
        result = subprocess.run(
            [
                "git",
                "-c",
                "core.quotepath=false",
                "-c",
                "diff.renames=true",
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
    scope_paths, effective_files, effective_added_lines = _parse_numstat_z(
        result.stdout, deleted_paths=deleted_paths
    )
    return scope_paths, effective_files, effective_added_lines, None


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
    """Check whether effective diff size exceeds pre-PR Phase split thresholds."""
    reasons: list[str] = []
    if file_count > max_files:
        reasons.append(f"effective files {file_count} > {max_files}")
    if line_count > max_lines:
        reasons.append(f"effective added lines {line_count} > {max_lines}")
    if not reasons:
        return False, ""
    return True, (
        f"Phase split threshold exceeded ({', '.join(reasons)}).\n"
        "PR 作成前に Phase 分割を検討してください (`docs/refactor-pattern.md` / Iron Law 3)。\n"
        "ユーザー承認済みの大規模変更である場合は `--allow-large` を指定し、PR 本文に承認理由を記録してください。"
    )


def check_scope_creep(
    paths: list[str], *, allow_multi_scope: bool = False
) -> tuple[bool, str]:
    """Heuristic multi-scope detection.

    Returns ``(flagged, reason)``.

    - any unknown path -> ALWAYS flagged (even when ``allow_multi_scope=True``)
    - distinct scope count >= 2 (and not ``allow_multi_scope``) -> flagged
    - empty, single-scope, or multi-scope with ``allow_multi_scope=True`` -> clean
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
    if unknown:
        return True, (
            f"unknown scope path(s) detected: {unknown[:5]}.\n"
            "docs/issue-policy.md §path↔scope 対応表 未登録の path です。"
            "意図的なら対応表・scripts/check_scope.py の同期更新を検討してください。"
        )
    if len(scopes) >= 2 and not allow_multi_scope:
        return True, (
            f"multi-scope change detected (scopes: {sorted(scopes)}).\n"
            f"paths (first 5): {paths[:5]}.\n"
            "Iron Law 3 (scope-guard) チェック: 計画文書へ記録済みの直接の波及拡大 (impact-converge 準拠) "
            "またはユーザー承認済みの横断変更なら `--allow-multi-scope` を指定し Self-Test Report に理由を記録、"
            "無関係なスコープ外混入なら revert または別 issue 分離してください。\n"
            "参照: docs/issue-policy.md §path↔scope 対応表"
        )
    return False, ""


# Backward-compatible aliases (migrated from .claude/hooks/preuse.py)
_classify_path = classify_path
_check_scope_creep = check_scope_creep


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check staged, diff, or explicit paths for multi-scope / unknown scope / Phase split thresholds."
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
        "--allow-multi-scope",
        action="store_true",
        help="allow planned cross-scope changes (unknown scope paths are still rejected)",
    )
    parser.add_argument(
        "--allow-large",
        action="store_true",
        help="allow user-approved changes exceeding Phase split thresholds (>30 effective files or >1000 effective added lines)",
    )
    parser.add_argument(
        "--max-files",
        type=int,
        default=MAX_PHASE_FILES,
        help=f"maximum effective files before Phase split warning (default: {MAX_PHASE_FILES})",
    )
    parser.add_argument(
        "--max-lines",
        type=int,
        default=MAX_PHASE_LINES,
        help=f"maximum effective added lines before Phase split warning (default: {MAX_PHASE_LINES})",
    )
    parser.add_argument(
        "paths",
        nargs="*",
        help="explicit repo-relative paths to check (skips git invocation)",
    )
    args = parser.parse_args(argv)

    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            reconfigure(encoding="utf-8")

    if args.paths and args.base is not None:
        parser.error("--base cannot be combined with explicit positional paths")
    if args.max_files < 1 or args.max_lines < 1:
        parser.error("--max-files and --max-lines must be >= 1")

    effective_files: int | None = None
    effective_added_lines: int | None = None
    if args.paths:
        paths = list(args.paths)
    elif args.base is not None:
        paths, effective_files, effective_added_lines, err = get_diff_stats(
            args.repo_root.resolve(), args.base
        )
        if err is not None and err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2
    else:
        paths, effective_files, effective_added_lines, err = get_staged_stats(
            args.repo_root.resolve()
        )
        if err is not None and err:
            print(f"ERROR: {err}", file=sys.stderr)
            return 2

    errors: list[str] = []
    flagged, reason = check_scope_creep(paths, allow_multi_scope=args.allow_multi_scope)
    if flagged:
        errors.append(reason)
    if (
        effective_files is not None
        and effective_added_lines is not None
        and not args.allow_large
    ):
        size_flagged, size_reason = check_change_size(
            effective_files,
            effective_added_lines,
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
        scopes = sorted({s for p in paths if (s := classify_path(p)) is not None})
        size_suffix = (
            f", effective_files={effective_files}, effective_added_lines={effective_added_lines}"
            if effective_files is not None and effective_added_lines is not None
            else f", {len(paths)} path(s)"
        )
        if len(scopes) >= 2:
            print(f"OK: multi-scope allowed (scopes={scopes}{size_suffix})")
        else:
            scope = scopes[0] if scopes else None
            print(f"OK: single scope ({scope}{size_suffix})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
