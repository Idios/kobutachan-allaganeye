"""Binary-switching harness for blackbox GT tests (`ALLAGANEYE_CLI_BIN=python|rust`).

Pure stdlib -- never imports ``allaganeye``. When ``ALLAGANEYE_CLI_BIN=rust`` is set,
missing Rust binaries fail closed with ``FileNotFoundError`` instead of falling back
to Python.
"""

from __future__ import annotations

import os
import sys
from collections.abc import Mapping
from pathlib import Path
from typing import Literal

CLI_BIN_ENV = "ALLAGANEYE_CLI_BIN"
RUST_CLI_PATH_ENV = "ALLAGANEYE_RUST_CLI_PATH"
_REPO_ROOT = Path(__file__).resolve().parents[1]


def get_cli_mode(env: Mapping[str, str] | None = None) -> Literal["python", "rust"]:
    """Return the selected CLI backend (``python`` by default)."""
    environ = os.environ if env is None else env
    raw = environ.get(CLI_BIN_ENV, "python").strip().lower()
    if raw == "" or raw == "python":
        return "python"
    if raw == "rust":
        return "rust"
    raise ValueError(f"invalid {CLI_BIN_ENV}={raw!r} (expected 'python' or 'rust')")


def resolve_rust_cli_binary(
    repo_root: Path | None = None,
    env: Mapping[str, str] | None = None,
) -> Path:
    """Resolve the built Rust ``allaganeye`` binary or fail closed."""
    environ = os.environ if env is None else env
    root = _REPO_ROOT if repo_root is None else repo_root
    override = environ.get(RUST_CLI_PATH_ENV, "").strip()
    if override:
        candidate = Path(override)
        if candidate.is_file():
            return candidate
        raise FileNotFoundError(
            f"{RUST_CLI_PATH_ENV}={override!r} does not exist. "
            "Run 'cargo build -p allaganeye-cli' or update the path."
        )

    exe = "allaganeye.exe" if os.name == "nt" else "allaganeye"
    candidates = [
        root / "target" / "release" / exe,
        root / "target" / "debug" / exe,
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate

    searched = ", ".join(str(c) for c in candidates)
    raise FileNotFoundError(
        f"Rust CLI binary not found (searched: {searched}). "
        "Run 'cargo build -p allaganeye-cli' or set ALLAGANEYE_RUST_CLI_PATH."
    )


def build_cli_cmd(
    *args: str,
    repo_root: Path | None = None,
    env: Mapping[str, str] | None = None,
) -> list[str]:
    """Build the subprocess command list for invoking ``allaganeye``."""
    mode = get_cli_mode(env=env)
    if mode == "python":
        return [sys.executable, "-m", "allaganeye", *args]
    binary = resolve_rust_cli_binary(repo_root=repo_root, env=env)
    return [str(binary), *args]
