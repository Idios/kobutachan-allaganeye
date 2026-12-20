"""Tests for tests/cli_harness.py (`ALLAGANEYE_CLI_BIN=python|rust`)."""

from __future__ import annotations

import os
import sys
from pathlib import Path

import pytest

from tests.cli_harness import (
    CLI_BIN_ENV,
    RUST_CLI_PATH_ENV,
    build_cli_cmd,
    get_cli_mode,
    resolve_rust_cli_binary,
)


def _exe_name() -> str:
    return "allaganeye.exe" if os.name == "nt" else "allaganeye"


def test_default_mode_is_python() -> None:
    assert get_cli_mode(env={}) == "python"
    assert build_cli_cmd("--version", env={}) == [
        sys.executable,
        "-m",
        "allaganeye",
        "--version",
    ]


def test_invalid_cli_bin_env_raises_value_error() -> None:
    with pytest.raises(ValueError, match=CLI_BIN_ENV):
        get_cli_mode(env={CLI_BIN_ENV: "wasm"})


def test_rust_mode_prefers_explicit_path(tmp_path: Path) -> None:
    explicit = tmp_path / "custom-allaganeye"
    explicit.write_text("", encoding="utf-8")
    env = {CLI_BIN_ENV: "rust", RUST_CLI_PATH_ENV: str(explicit)}
    assert resolve_rust_cli_binary(repo_root=tmp_path, env=env) == explicit
    assert build_cli_cmd("detect", "in.mp4", repo_root=tmp_path, env=env) == [
        str(explicit),
        "detect",
        "in.mp4",
    ]


def test_rust_mode_prefers_release_over_debug(tmp_path: Path) -> None:
    exe = _exe_name()
    debug_bin = tmp_path / "target" / "debug" / exe
    release_bin = tmp_path / "target" / "release" / exe
    debug_bin.parent.mkdir(parents=True)
    debug_bin.write_text("", encoding="utf-8")
    env = {CLI_BIN_ENV: "rust"}
    assert resolve_rust_cli_binary(repo_root=tmp_path, env=env) == debug_bin

    release_bin.parent.mkdir(parents=True)
    release_bin.write_text("", encoding="utf-8")
    assert resolve_rust_cli_binary(repo_root=tmp_path, env=env) == release_bin


def test_rust_mode_fails_closed_when_binary_missing(tmp_path: Path) -> None:
    with pytest.raises(FileNotFoundError, match="cargo build -p allaganeye-cli"):
        build_cli_cmd("--version", repo_root=tmp_path, env={CLI_BIN_ENV: "rust"})

    with pytest.raises(FileNotFoundError, match=RUST_CLI_PATH_ENV):
        build_cli_cmd(
            "--version",
            repo_root=tmp_path,
            env={CLI_BIN_ENV: "rust", RUST_CLI_PATH_ENV: str(tmp_path / "nope")},
        )
