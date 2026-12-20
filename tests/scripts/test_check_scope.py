"""Tests for scripts/check_scope.py (M7 path-to-scope detection, Refs #1236)."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "check_scope.py"

_spec = importlib.util.spec_from_file_location("check_scope", SCRIPT_PATH)
assert _spec is not None and _spec.loader is not None
check_scope = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check_scope)


# ---------------------------------------------------------------
# classify_path
# ---------------------------------------------------------------


def test_classify_path_known_scopes() -> None:
    assert check_scope.classify_path("allaganeye/cli.py") == "l1-cli"
    assert check_scope.classify_path("allaganeye/video/detector.py") == "l1-cli"
    assert check_scope.classify_path("crates/allaganeye-core/src/lib.rs") == "l1-cli"
    assert check_scope.classify_path("crates/allaganeye-cli/src/main.rs") == "l1-cli"
    assert check_scope.classify_path("Cargo.toml") == "l1-cli"
    assert check_scope.classify_path("Cargo.lock") == "l1-cli"
    assert check_scope.classify_path("tests/test_cli.py") == "l1-cli"
    assert check_scope.classify_path("gui/src/App.tsx") == "l2a-gui"
    assert check_scope.classify_path("gui/src-tauri/src/lib.rs") == "l2a-gui"
    assert check_scope.classify_path("gui/scripts/generate-ts.mjs") == "l2a-gui"
    # gui/ direct-child catch-all
    assert check_scope.classify_path("gui/package.json") == "l2a-gui"
    assert check_scope.classify_path("gui/vite.config.ts") == "l2a-gui"
    assert check_scope.classify_path("gui/index.html") == "l2a-gui"
    assert check_scope.classify_path("gui/tsconfig.json") == "l2a-gui"
    assert check_scope.classify_path("gui/.oxlintrc.json") == "l2a-gui"
    assert check_scope.classify_path("gui/.oxfmtrc.json") == "l2a-gui"
    assert check_scope.classify_path("gui/.gitignore") == "l2a-gui"
    assert check_scope.classify_path("gui/package-lock.json") == "l2a-gui"
    assert check_scope.classify_path("gui/README.md") == "l2a-gui"
    assert (
        check_scope.classify_path("scripts/build-portable-zip.ps1") == "l2b-installer"
    )
    assert check_scope.classify_path(".github/workflows/ci.yml") == "l2-ci"
    assert (
        check_scope.classify_path(".github/ISSUE_TEMPLATE/bug_report.yml")
        == "l2-workflow"
    )
    assert (
        check_scope.classify_path(".agents/skills/review-pr/SKILL.md") == "l2-workflow"
    )
    assert check_scope.classify_path("docs/refactor-pattern.md") == "l2-docs"
    assert check_scope.classify_path("docs/l2-workflow.md") == "l2-docs"
    assert check_scope.classify_path("AGENTS.md") == "l2-docs"
    assert check_scope.classify_path("README.md") == "l2-docs"
    assert check_scope.classify_path("pyproject.toml") == "l1-cli"
    assert check_scope.classify_path(".rumdl.toml") == "l2-ci"
    assert check_scope.classify_path(".gitignore") == "l2-workflow"
    # Windows backslash separator and leading ./ are normalized
    assert check_scope.classify_path(r"allaganeye\video\detector.py") == "l1-cli"
    assert check_scope.classify_path("./allaganeye/cli.py") == "l1-cli"
    assert check_scope.classify_path(r".\allaganeye\cli.py") == "l1-cli"


def test_classify_path_unknown() -> None:
    assert check_scope.classify_path("unrecognized-dir/file.txt") is None
    assert check_scope.classify_path("benchmarks/x.json") is None
    assert check_scope.classify_path("random.txt") is None
    # Retired directory / config are no longer mapped
    assert check_scope.classify_path(".claude/hooks/stop.sh") is None
    assert check_scope.classify_path(".markdownlint-cli2.yaml") is None


# ---------------------------------------------------------------
# check_scope_creep
# ---------------------------------------------------------------


def test_check_scope_creep_single_scope_allow() -> None:
    """Single-scope change (allaganeye/ + tests/) is clean."""
    paths = [
        "allaganeye/cli.py",
        "allaganeye/video/detector.py",
        "tests/test_cli.py",
    ]
    flagged, _ = check_scope.check_scope_creep(paths)
    assert flagged is False


def test_check_scope_creep_multi_scope_flag() -> None:
    """Multi-scope change (l1-cli + l2a-gui) is flagged."""
    paths = ["allaganeye/cli.py", "gui/src/App.tsx"]
    flagged, reason = check_scope.check_scope_creep(paths)
    assert flagged is True
    assert "multi-scope" in reason
    assert "l1-cli" in reason
    assert "l2a-gui" in reason
    assert "Iron Law 3" in reason


def test_check_scope_creep_three_scopes_flag() -> None:
    """3+ scope cross-cutting change is flagged."""
    paths = [
        "allaganeye/cli.py",
        "gui/src/App.tsx",
        ".github/workflows/ci.yml",
    ]
    flagged, reason = check_scope.check_scope_creep(paths)
    assert flagged is True
    assert "multi-scope" in reason


def test_check_scope_creep_unknown_path_flag() -> None:
    """Unknown path is flagged."""
    paths = ["allaganeye/cli.py", "weird/new/dir.txt"]
    flagged, reason = check_scope.check_scope_creep(paths)
    assert flagged is True
    assert "unknown" in reason
    assert "weird/new/dir.txt" in reason


def test_check_scope_creep_empty_paths_allow() -> None:
    """Empty paths is clean."""
    flagged, _ = check_scope.check_scope_creep([])
    assert flagged is False


def test_check_scope_creep_docs_only_single_scope() -> None:
    """docs/ + AGENTS.md (both l2-docs) is single scope, clean."""
    paths = ["docs/refactor-pattern.md", "AGENTS.md", "docs/l2-workflow.md"]
    flagged, _ = check_scope.check_scope_creep(paths)
    assert flagged is False


# ---------------------------------------------------------------
# CLI exit codes (0 / 1 / 2)
# ---------------------------------------------------------------


def test_cli_explicit_paths_single_scope_exits_0() -> None:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "docs/a.md", "AGENTS.md"],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert proc.returncode == 0
    assert "l2-docs" in proc.stdout


def test_cli_explicit_paths_multi_scope_exits_1() -> None:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "allaganeye/cli.py", "gui/src/App.tsx"],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert proc.returncode == 1
    assert "multi-scope" in proc.stderr


def test_cli_staged_and_base_in_git_repo(tmp_path: Path) -> None:
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "README.md").write_text("init\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    # Single-scope staged change -> exit 0
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "a.md").write_text("a\n", encoding="utf-8")
    subprocess.run(["git", "add", "docs/a.md"], cwd=tmp_path, check=True)
    rc0 = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--repo-root", str(tmp_path)],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert rc0.returncode == 0

    # Add second scope to staging -> exit 1
    (tmp_path / "scripts").mkdir()
    (tmp_path / "scripts" / "x.py").write_text("x = 1\n", encoding="utf-8")
    subprocess.run(["git", "add", "scripts/x.py"], cwd=tmp_path, check=True)
    rc1 = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--repo-root", str(tmp_path)],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert rc1.returncode == 1
    assert "multi-scope" in rc1.stderr

    # Invalid --base ref -> exit 2
    rc2 = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "nonexistent-ref",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert rc2.returncode == 2

    # Leading-dash --base (option injection) -> exit 2
    rc_dash = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base=--cached",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert rc_dash.returncode == 2
    assert "invalid --base ref" in rc_dash.stderr

    # Conflicting --base + positional paths -> exit 2 (argparse error)
    rc_conflict = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--base",
            "main",
            "docs/a.md",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert rc_conflict.returncode == 2


def test_cli_non_ascii_staged_and_diff_paths(tmp_path: Path) -> None:
    """Non-ASCII filenames must not be misclassified due to git core.quotepath."""
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    # Explicitly force default core.quotepath=true to reproduce octal quoting
    subprocess.run(
        ["git", "config", "core.quotepath", "true"], cwd=tmp_path, check=True
    )
    (tmp_path / "README.md").write_text("init\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "日本語.md").write_text("# test\n", encoding="utf-8")
    subprocess.run(["git", "add", "docs/日本語.md"], cwd=tmp_path, check=True)

    staged = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--repo-root", str(tmp_path)],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert staged.returncode == 0, staged.stderr
    assert "l2-docs" in staged.stdout

    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "add jp doc",
        ],
        cwd=tmp_path,
        check=True,
    )
    diff_rc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert diff_rc.returncode == 0, diff_rc.stderr
    assert "l2-docs" in diff_rc.stdout


# ---------------------------------------------------------------
# Phase split size gate (> 30 files or > 1,000 lines)
# ---------------------------------------------------------------


def test_check_change_size_thresholds() -> None:
    flagged, _ = check_scope.check_change_size(file_count=30, line_count=1000)
    assert flagged is False

    flagged_files, reason_files = check_scope.check_change_size(
        file_count=31, line_count=200
    )
    assert flagged_files is True
    assert "31" in reason_files
    assert "Phase" in reason_files

    flagged_lines, reason_lines = check_scope.check_change_size(
        file_count=5, line_count=1001
    )
    assert flagged_lines is True
    assert "1001" in reason_lines
    assert "Phase" in reason_lines


def test_cli_base_flags_oversized_diff_and_honors_allow_large(tmp_path: Path) -> None:
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "init.md").write_text("init\n", encoding="utf-8")
    subprocess.run(["git", "add", "docs/init.md"], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    # Single-scope (docs/), 1 file, 1005 added lines -> exceeds 1,000-line Phase split threshold
    big_body = "".join(f"line {i}\n" for i in range(1005))
    (tmp_path / "docs" / "big.md").write_text(big_body, encoding="utf-8")
    subprocess.run(["git", "add", "docs/big.md"], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "big doc",
        ],
        cwd=tmp_path,
        check=True,
    )

    flagged_proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert flagged_proc.returncode == 1
    assert "1005" in flagged_proc.stderr
    assert "Phase" in flagged_proc.stderr

    allowed_proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
            "--allow-large",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert allowed_proc.returncode == 0, allowed_proc.stderr


def test_cli_multi_scope_and_oversized_reports_both(tmp_path: Path) -> None:
    """F5: multi-scope diff exceeding 1,000 lines must report BOTH multi-scope and Phase split."""
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "README.md").write_text("init\n", encoding="utf-8")
    subprocess.run(["git", "add", "README.md"], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    (tmp_path / "allaganeye").mkdir()
    (tmp_path / "docs").mkdir()
    (tmp_path / "allaganeye" / "mod.py").write_text(
        "".join(f"x_{i} = {i}\n" for i in range(600)), encoding="utf-8"
    )
    (tmp_path / "docs" / "guide.md").write_text(
        "".join(f"line {i}\n" for i in range(500)), encoding="utf-8"
    )
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "large cross-scope",
        ],
        cwd=tmp_path,
        check=True,
    )

    proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert proc.returncode == 1
    assert "multi-scope" in proc.stderr
    assert "Phase split threshold exceeded" in proc.stderr


def test_cli_rename_across_scopes_and_binary_diff(tmp_path: Path) -> None:
    """F6: cross-scope git mv must include old_path scope; binary diff must not crash."""
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "scripts").mkdir()
    (tmp_path / "docs").mkdir()
    (tmp_path / "scripts" / "tool.py").write_text(
        "print('hello world')\n" * 20, encoding="utf-8"
    )
    (tmp_path / "docs" / "bin.dat").write_bytes(b"\x00\x01\x02\x03")
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    subprocess.run(
        ["git", "mv", "scripts/tool.py", "docs/tool.md"], cwd=tmp_path, check=True
    )
    (tmp_path / "docs" / "bin.dat").write_bytes(b"\x00\x05\x06\x07\x08")
    subprocess.run(["git", "add", "docs/bin.dat"], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "cross-scope rename + binary",
        ],
        cwd=tmp_path,
        check=True,
    )

    proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert proc.returncode == 1
    assert "multi-scope" in proc.stderr
    assert "l2b-installer" in proc.stderr
    assert "l2-docs" in proc.stderr


def test_cli_invalid_thresholds_and_staged_size_gate(tmp_path: Path) -> None:
    """F7: <=0 thresholds exit 2; staged mode also enforces Phase split size gate."""
    bad = subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--max-files", "0", "docs/a.md"],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert bad.returncode == 2

    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "docs").mkdir()
    (tmp_path / "docs" / "a.md").write_text("a\n", encoding="utf-8")
    subprocess.run(["git", "add", "docs/a.md"], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    (tmp_path / "docs" / "a.md").write_text("line\n" * 20, encoding="utf-8")
    subprocess.run(["git", "add", "docs/a.md"], cwd=tmp_path, check=True)

    staged_flagged = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--max-lines",
            "10",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert staged_flagged.returncode == 1
    assert "Phase split threshold exceeded" in staged_flagged.stderr


# ---------------------------------------------------------------
# PR #1250 review fixes: full tracked path coverage, --allow-multi-scope,
# and effective size counting (tests / generated / superpowers / deletions excluded)
# ---------------------------------------------------------------


def test_all_tracked_repo_files_have_known_scope() -> None:
    """Every tracked file in git ls-files must map to a known scope (no unknown gap)."""
    proc = subprocess.run(
        ["git", "-c", "core.quotepath=false", "ls-files"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    unmapped = [
        line
        for line in proc.stdout.splitlines()
        if line.strip() and check_scope.classify_path(line.strip()) is None
    ]
    assert unmapped == [], f"Tracked repo files missing scope mapping: {unmapped}"


def test_is_excluded_from_size_count() -> None:
    # Excluded: tests, generated/ledgers, plans/archives/audits
    assert check_scope.is_excluded_from_size_count("tests/test_cli.py") is True
    assert check_scope.is_excluded_from_size_count("gui/src/utils/path.test.ts") is True
    assert (
        check_scope.is_excluded_from_size_count("gui/src/screens/Clips.spec.tsx")
        is True
    )
    assert check_scope.is_excluded_from_size_count("gui/src/test-setup.ts") is True
    assert (
        check_scope.is_excluded_from_size_count("gui/src-tauri/tests/smoke.rs") is True
    )
    assert (
        check_scope.is_excluded_from_size_count(
            "crates/allaganeye-cli/tests/cli_smoke.rs"
        )
        is True
    )
    assert (
        check_scope.is_excluded_from_size_count("scripts/tests/Zip.Tests.ps1") is True
    )
    assert (
        check_scope.is_excluded_from_size_count(
            ".github/scripts/check-pr-checklist.test.js"
        )
        is True
    )
    assert check_scope.is_excluded_from_size_count("gui/mutation-baseline.json") is True
    assert check_scope.is_excluded_from_size_count("gui/mutator.accepted.json") is True
    assert (
        check_scope.is_excluded_from_size_count("image/screenshot-manifest.json")
        is True
    )
    assert (
        check_scope.is_excluded_from_size_count("allaganeye/metadata_types.py") is True
    )
    assert (
        check_scope.is_excluded_from_size_count("gui/src/types/metadata.generated.ts")
        is True
    )
    assert (
        check_scope.is_excluded_from_size_count(
            "gui/src/types/tauri-bindings.generated.ts"
        )
        is True
    )
    assert check_scope.is_excluded_from_size_count("Cargo.lock") is True
    assert (
        check_scope.is_excluded_from_size_count("docs/superpowers/plans/2026-12-18.md")
        is True
    )
    assert check_scope.is_excluded_from_size_count("docs/archive/old.md") is True
    assert check_scope.is_excluded_from_size_count("docs/audits/2026.md") is True

    # Included: product code, CI scripts, living docs, skills
    assert check_scope.is_excluded_from_size_count("allaganeye/cli.py") is False
    assert check_scope.is_excluded_from_size_count("gui/src/App.tsx") is False
    assert (
        check_scope.is_excluded_from_size_count(".github/scripts/check-pr-checklist.js")
        is False
    )
    assert check_scope.is_excluded_from_size_count("docs/l2-workflow.md") is False
    assert check_scope.is_excluded_from_size_count("AGENTS.md") is False
    assert (
        check_scope.is_excluded_from_size_count(".agents/skills/review-pr/SKILL.md")
        is False
    )


def test_effective_size_excludes_deletions_tests_ledgers_and_superpowers(
    tmp_path: Path,
) -> None:
    """Large deletions, tests, mutation-baseline, and superpowers plans do not trip 1,000-line cap."""
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=tmp_path, check=True)
    (tmp_path / "allaganeye").mkdir()
    (tmp_path / "tests").mkdir()
    (tmp_path / "gui").mkdir()
    (tmp_path / "docs" / "superpowers" / "plans").mkdir(parents=True)
    # 1,500 lines in product file that will be deleted
    (tmp_path / "allaganeye" / "legacy.py").write_text(
        "old = 1\n" * 1500, encoding="utf-8"
    )
    (tmp_path / "allaganeye" / "core.py").write_text("x = 1\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
        cwd=tmp_path,
        check=True,
    )

    # Delete 1,500 product lines, add 80 product lines, add 900 test lines,
    # add 800 mutation-baseline lines, add 400 plan lines -> effective: 1 file, 80 added lines!
    subprocess.run(
        ["git", "rm", "-q", "allaganeye/legacy.py"], cwd=tmp_path, check=True
    )
    (tmp_path / "allaganeye" / "core.py").write_text("x = 2\n" * 80, encoding="utf-8")
    (tmp_path / "tests" / "test_core.py").write_text(
        "assert True\n" * 900, encoding="utf-8"
    )
    (tmp_path / "gui" / "mutation-baseline.json").write_text(
        "{}\n" * 800, encoding="utf-8"
    )
    (tmp_path / "docs" / "superpowers" / "plans" / "plan.md").write_text(
        "# plan\n" * 400, encoding="utf-8"
    )
    subprocess.run(["git", "add", "."], cwd=tmp_path, check=True)
    subprocess.run(
        [
            "git",
            "-c",
            "user.email=t@t.invalid",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "refactor with big deletion and tests",
        ],
        cwd=tmp_path,
        check=True,
    )

    # Cross-scope (l1-cli + l2a-gui + l2-docs), so --allow-multi-scope passes and size is well below 30 / 1,000
    proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--base",
            "HEAD~1",
            "--allow-multi-scope",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert proc.returncode == 0, proc.stderr
    assert "multi-scope allowed" in proc.stdout
    assert "effective_files=1" in proc.stdout
    assert "effective_added_lines=80" in proc.stdout

    # Unknown path MUST still fail even when --allow-multi-scope is passed
    (tmp_path / "mystery_dir").mkdir()
    (tmp_path / "mystery_dir" / "foo.txt").write_text("hi\n", encoding="utf-8")
    subprocess.run(["git", "add", "mystery_dir/foo.txt"], cwd=tmp_path, check=True)
    unknown_proc = subprocess.run(
        [
            sys.executable,
            str(SCRIPT_PATH),
            "--repo-root",
            str(tmp_path),
            "--allow-multi-scope",
        ],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert unknown_proc.returncode == 1
    assert "unknown scope path" in unknown_proc.stderr
