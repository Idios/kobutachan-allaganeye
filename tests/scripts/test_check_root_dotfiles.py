"""Tests for scripts/check_root_dotfiles.py (#1111).

repo root 直下に想定外のドットファイル (.fix*.py / .tmp* 等) や作業用スクリプト
(.py / .sh / .ps1 / .mjs / .js) が追跡状態で混入するのを防ぐガードのテスト。

規律 (docs/l2-workflow.md 規約・ガード導入の 3 点セット):
- allowlist の正常系 (negative fixture) と未許可ファイルの違反系 (positive fixture)
  の両方を固定する。
- 実 git repo で違反ファイルを一時注入して exit code の生値 (1) を観測し、
  除去後に exit 0 へ復帰すること (red 実証) を pin する。
- 検査の自己崩壊 (非 git repo / tracked 0 件 / 空理由) を exit 2 として区別する。
"""

from __future__ import annotations

import importlib.util
import subprocess
import sys
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "check_root_dotfiles.py"


def _load_module():
    name = "check_root_dotfiles"
    if name in sys.modules:
        return sys.modules[name]
    spec = importlib.util.spec_from_file_location(name, SCRIPT_PATH)
    assert spec is not None and spec.loader is not None, (
        f"guard script not found: {SCRIPT_PATH}"
    )
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


def _git(repo: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=repo,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )


def _init_clean_repo(tmp_path: Path) -> Path:
    repo = tmp_path / "repo"
    repo.mkdir()
    _git(repo, "init")
    _git(repo, "config", "user.email", "test@example.com")
    _git(repo, "config", "user.name", "Test User")
    (repo / ".gitattributes").write_text("* text=auto\n", encoding="utf-8")
    (repo / ".gitignore").write_text("/.fix*.py\n/.tmp*\n", encoding="utf-8")
    (repo / ".markdownlint-cli2.yaml").write_text("config: {}\n", encoding="utf-8")
    (repo / "README.md").write_text("# Sample\n", encoding="utf-8")
    (repo / "scripts").mkdir()
    (repo / "scripts" / "tool.py").write_text("print('ok')\n", encoding="utf-8")
    (repo / ".github" / "workflows").mkdir(parents=True)
    (repo / ".github" / "workflows" / "ci.yml").write_text(
        "name: CI\n", encoding="utf-8"
    )
    _git(
        repo,
        "add",
        ".gitattributes",
        ".gitignore",
        ".markdownlint-cli2.yaml",
        "README.md",
        "scripts/tool.py",
        ".github/workflows/ci.yml",
    )
    _git(repo, "commit", "-m", "initial commit")
    return repo


def _run_checker(repo: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT_PATH), "--repo-root", str(repo)],
        capture_output=True,
        text=True,
        encoding="utf-8",
    )


# --------------------------------------------------------------------------
# Allowlist / configuration contract
# --------------------------------------------------------------------------


def test_allowlist_has_expected_three_files_and_non_empty_reasons() -> None:
    """allowlist は現行追跡済み 3 件のみで、全件に理由が書かれている (#1111)。"""
    mod = _load_module()
    assert set(mod.ALLOWED_ROOT_DOTFILES) == {
        ".gitattributes",
        ".gitignore",
        ".markdownlint-cli2.yaml",
    }
    assert ".shellcheckignore" not in mod.ALLOWED_ROOT_DOTFILES
    for name, reason in mod.ALLOWED_ROOT_DOTFILES.items():
        assert isinstance(reason, str) and reason.strip(), (
            f"allowlist entry {name!r} must have a non-empty reason"
        )
    assert {".py", ".sh", ".ps1", ".mjs", ".js"}.issubset(mod.BANNED_ROOT_SCRIPT_EXTS)


def test_validate_allowlist_rejects_blank_reason() -> None:
    """理由が空の allowlist エントリを構造エラーとして検知する。"""
    mod = _load_module()
    with pytest.raises(mod.GuardStructureError):
        mod.validate_allowlist({".gitignore": "   "})


# --------------------------------------------------------------------------
# Positive / negative unit fixtures
# --------------------------------------------------------------------------


@pytest.mark.parametrize(
    "tracked_files",
    [
        [".gitattributes", ".gitignore", ".markdownlint-cli2.yaml"],
        ["README.md", "AGENTS.md", "pyproject.toml", "_config.yml", "LICENSE"],
        [
            ".github/workflows/ci.yml",
            ".agents/skills/review-pr/SKILL.md",
            "scripts/check_root_dotfiles.py",
            "scripts/wsl-gui-e2e.sh",
            "scripts/build-portable-zip.ps1",
            "gui/scripts/mutation.mjs",
            ".github/scripts/check-pr-checklist.js",
            "gui/src-tauri/.cargo/audit.toml",
        ],
    ],
)
def test_find_violations_negative_fixtures_pass(tracked_files: list[str]) -> None:
    """許可済み root ドットファイル・通常ファイル・サブディレクトリ内ファイルは通過する。"""
    mod = _load_module()
    assert mod.find_violations(tracked_files) == []


@pytest.mark.parametrize(
    "bad_file",
    [
        ".fix2_issues.py",
        ".fix5_prbody.py",
        ".tmp_probe.py",
        ".shellcheckignore",
        ".env",
        ".secret",
        "tmp_fix.py",
        "scratch.sh",
        "helper.ps1",
        "quick.mjs",
        "run.js",
        "TMP_FIX.PY",
        "SCRATCH.SH",
    ],
)
def test_find_violations_positive_fixtures_fail(bad_file: str) -> None:
    """未許可 root ドットファイルと root 直下スクリプト拡張子は必ず検出する。"""
    mod = _load_module()
    tracked = [".gitattributes", ".gitignore", ".markdownlint-cli2.yaml", bad_file]
    violations = mod.find_violations(tracked)
    assert len(violations) == 1
    assert violations[0].path == bad_file


def test_find_violations_deduplicates_repeated_index_entries() -> None:
    """merge conflict 等で同一パスが重複しても違反は 1 件にまとめる。"""
    mod = _load_module()
    violations = mod.find_violations([".tmp_probe.py", ".tmp_probe.py"])
    assert len(violations) == 1
    assert violations[0].path == ".tmp_probe.py"


# --------------------------------------------------------------------------
# Red proof (subprocess raw exit code on real git repo)
# --------------------------------------------------------------------------


def test_cli_red_proof_root_dotfile_injection_and_recovery(tmp_path: Path) -> None:
    """実 git repo に .tmp_probe.py を注入すると exit 1、削除で exit 0 へ復帰する。"""
    repo = _init_clean_repo(tmp_path)

    clean = _run_checker(repo)
    assert clean.returncode == 0, clean.stderr

    # .gitignore が効いていても git add -f で index へ混入したケースを必ず捕まえる
    probe = repo / ".tmp_probe.py"
    probe.write_text("print('scratch')\n", encoding="utf-8")
    _git(repo, "add", "-f", ".tmp_probe.py")

    injected = _run_checker(repo)
    assert injected.returncode == 1
    assert ".tmp_probe.py" in injected.stderr

    _git(repo, "rm", "-f", ".tmp_probe.py")
    recovered = _run_checker(repo)
    assert recovered.returncode == 0, recovered.stderr


def test_cli_red_proof_deleted_shellcheckignore_revival(tmp_path: Path) -> None:
    """PR #1239 で削除された .shellcheckignore が再混入すると exit 1 になる。"""
    repo = _init_clean_repo(tmp_path)
    (repo / ".shellcheckignore").write_text("# legacy\n", encoding="utf-8")
    _git(repo, "add", ".shellcheckignore")

    injected = _run_checker(repo)
    assert injected.returncode == 1
    assert ".shellcheckignore" in injected.stderr

    _git(repo, "rm", "-f", ".shellcheckignore")
    assert _run_checker(repo).returncode == 0


def test_cli_red_proof_root_script_extension_injection_and_recovery(
    tmp_path: Path,
) -> None:
    """ドット無しでも root 直下の .py / .sh スクリプトは exit 1、削除で exit 0 になる。"""
    repo = _init_clean_repo(tmp_path)

    (repo / "tmp_probe.py").write_text("print('oops')\n", encoding="utf-8")
    (repo / "scratch.sh").write_text("#!/bin/sh\n", encoding="utf-8")
    _git(repo, "add", "tmp_probe.py", "scratch.sh")

    injected = _run_checker(repo)
    assert injected.returncode == 1
    assert "tmp_probe.py" in injected.stderr
    assert "scratch.sh" in injected.stderr

    _git(repo, "rm", "-f", "tmp_probe.py", "scratch.sh")
    recovered = _run_checker(repo)
    assert recovered.returncode == 0, recovered.stderr


def test_cli_ignores_dot_directories_and_subdirectory_scripts(tmp_path: Path) -> None:
    """サブディレクトリ配下のドットファイルやスクリプトは許可される。"""
    repo = _init_clean_repo(tmp_path)
    (repo / ".custom").mkdir()
    (repo / ".custom" / "helper.py").write_text("x = 1\n", encoding="utf-8")
    _git(repo, "add", ".custom/helper.py")

    res = _run_checker(repo)
    assert res.returncode == 0, res.stderr


# --------------------------------------------------------------------------
# Structure errors (exit 2)
# --------------------------------------------------------------------------


def test_cli_returns_exit_2_for_missing_directory(tmp_path: Path) -> None:
    """存在しない --repo-root は exit 2 (構造エラー)。"""
    res = _run_checker(tmp_path / "does-not-exist")
    assert res.returncode == 2
    assert "ERROR:" in res.stderr


def test_cli_returns_exit_2_for_non_git_directory(tmp_path: Path) -> None:
    """git 管理外ディレクトリは exit 2 (構造エラー)。"""
    plain = tmp_path / "plain"
    plain.mkdir()
    res = _run_checker(plain)
    assert res.returncode == 2
    assert "ERROR:" in res.stderr


def test_cli_returns_exit_2_for_empty_git_repo(tmp_path: Path) -> None:
    """tracked file が 0 件の空 repo は silent pass させず exit 2 にする。"""
    empty = tmp_path / "empty"
    empty.mkdir()
    _git(empty, "init")
    res = _run_checker(empty)
    assert res.returncode == 2
    assert "ERROR:" in res.stderr


# --------------------------------------------------------------------------
# Real repository verification
# --------------------------------------------------------------------------


def test_real_repo_passes_and_matches_allowlist_exactly() -> None:
    """実 repo で exit 0 となり、追跡済み root ドットファイル集合が allowlist と完全一致する。"""
    mod = _load_module()
    res = _run_checker(REPO_ROOT)
    assert res.returncode == 0, res.stderr

    tracked = mod.list_tracked_files(REPO_ROOT)
    actual_root_dotfiles = {p for p in tracked if "/" not in p and p.startswith(".")}
    assert actual_root_dotfiles == set(mod.ALLOWED_ROOT_DOTFILES)


def test_real_repo_gitignore_ignores_scratch_patterns_without_blocking_tracked_root_files() -> (
    None
):
    """.gitignore が一時パターンを無視しつつ、現行追跡済み root ファイルを妨げない。"""
    for scratch in (".fix5_prbody.py", ".tmp_probe.py"):
        ignored = subprocess.run(
            ["git", "check-ignore", "--quiet", "--no-index", scratch],
            cwd=REPO_ROOT,
        )
        assert ignored.returncode == 0, (
            f".gitignore should ignore scratch file {scratch!r}"
        )

    mod = _load_module()
    tracked_root = [p for p in mod.list_tracked_files(REPO_ROOT) if "/" not in p]
    assert tracked_root
    for name in tracked_root:
        ignored = subprocess.run(
            ["git", "check-ignore", "--quiet", "--no-index", name],
            cwd=REPO_ROOT,
        )
        assert ignored.returncode == 1, (
            f".gitignore must not match tracked root file {name!r}"
        )
