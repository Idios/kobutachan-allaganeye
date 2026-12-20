"""Smoke test: verify fixtures load and tmp_repo is set up correctly (Refs #710)."""

import sys
from pathlib import Path
from typing import Any

import pytest


def test_tmp_repo_has_git_dir(tmp_repo: Path) -> None:
    assert (tmp_repo / ".git").is_dir()


def test_tmp_repo_has_scripts(tmp_repo: Path) -> None:
    assert (tmp_repo / "scripts" / "cleanup-claude-branches.sh").exists()
    assert (tmp_repo / "scripts" / "format-cleanup-log.sh").exists()


def test_schema_loads(cleanup_schema: dict[str, Any]) -> None:
    assert cleanup_schema["$id"].endswith("cleanup-output.schema.json")
    assert cleanup_schema["$schema"] == "https://json-schema.org/draft/2020-12/schema"


def test_make_claude_branch_and_run_hook(make_claude_branch, run_hook) -> None:
    """End-to-end sanity: build a branch, run cleanup-claude-branches.sh (dry-run),
    confirm it executes without error.
    """
    make_claude_branch("scaffold-test", merged=True, age_seconds=86400 * 2)
    result = run_hook("scripts/cleanup-claude-branches.sh")
    assert result.exit_code == 0


def test_format_cleanup_log_smoke(make_claude_branch, tmp_repo, bash_exe):
    """End-to-end: NDJSON from cleanup-claude-branches.sh -> format-cleanup-log.sh ->
    human-readable lines.
    """
    import subprocess

    make_claude_branch("fmt-smoke", merged=True, age_seconds=86400 * 2)
    cleanup = subprocess.run(
        [
            bash_exe,
            (tmp_repo / "scripts" / "cleanup-claude-branches.sh").as_posix(),
            "--apply",
        ],
        cwd=tmp_repo,
        capture_output=True,
        text=True,
        check=True,
    )
    fmt = subprocess.run(
        [bash_exe, (tmp_repo / "scripts" / "format-cleanup-log.sh").as_posix()],
        input=cleanup.stdout,
        cwd=tmp_repo,
        capture_output=True,
        text=True,
        check=True,
    )
    assert "[cleanup-claude-branches] deleted claude/fmt-smoke" in fmt.stdout
    assert "[cleanup-claude-branches] summary:" in fmt.stdout


def test_resolved_bash_is_not_wsl_launcher(bash_exe: str) -> None:
    """On Windows, PATH `bash` is often the WSL launcher (WindowsApps), which
    cannot execute scripts given by Windows path -- backslashes are stripped
    and it exits 127 (#875). The resolver must never select it.
    """
    assert "windowsapps" not in bash_exe.lower()


@pytest.mark.parametrize(
    "wsl_shim",
    [
        r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\bash.exe",
        r"C:\Windows\System32\bash.exe",  # legacy WSL location, no "windowsapps"
    ],
)
def test_resolver_rejects_wsl_only_environment(monkeypatch, wsl_shim: str) -> None:
    """Windows machine with no Git Bash and only a WSL launcher on PATH:
    the resolver returns None so bash_exe skips instead of failing (#875).
    PATH bash must never be trusted -- a WSL shim can live outside
    WindowsApps (legacy System32), so its path alone proves nothing.
    """
    from tests.hooks import conftest as hooks_conftest

    monkeypatch.setattr(hooks_conftest.sys, "platform", "win32")
    monkeypatch.setattr(
        hooks_conftest.shutil,
        "which",
        lambda cmd: wsl_shim if cmd == "bash" else None,
    )
    # No Git Bash anywhere on disk (covers the hardcoded Program Files probes).
    monkeypatch.setattr(hooks_conftest.Path, "is_file", lambda self: False)
    assert hooks_conftest._resolve_bash() is None


@pytest.mark.skipif(
    sys.platform != "win32", reason="Windows path semantics (backslash roots)"
)
def test_resolver_derives_git_bash_from_git_exe(monkeypatch, tmp_path) -> None:
    """git.exe's install root yields <root>/bin/bash.exe (#875). Uses a real
    fake tree so is_file() runs unpatched; git-derived candidates take
    precedence over the hardcoded Program Files probes.
    """
    from tests.hooks import conftest as hooks_conftest

    git_exe = tmp_path / "Git" / "cmd" / "git.exe"
    derived_bash = tmp_path / "Git" / "bin" / "bash.exe"
    git_exe.parent.mkdir(parents=True)
    derived_bash.parent.mkdir()
    git_exe.write_text("")
    derived_bash.write_text("")
    monkeypatch.setattr(
        hooks_conftest.shutil,
        "which",
        lambda cmd: str(git_exe) if cmd == "git" else None,
    )
    # `_resolve_bash()` returns a resolved path (`Path(git).resolve()` 起点) so the
    # expected value must be resolved too; otherwise a short name / junction in
    # `tmp_path` (8.3 names, symlinked temp dirs) makes the two strings differ.
    resolved = hooks_conftest._resolve_bash()
    assert resolved is not None
    assert Path(resolved).resolve() == derived_bash.resolve()
