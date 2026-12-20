#!/usr/bin/env python3
"""Layer 2 CLI Differential Oracle runner (Python CLI vs Rust CLI).

Compares exit codes, optional exact stdout, ``metadata.json``, JSONL wire events,
and output directory file sets. ``--no-audio`` invocations are explicitly excluded
per PR 1-1 spec §7.1.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from collections.abc import Sequence
from dataclasses import dataclass, field
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.oracle.common import (
    compare_jsonl_wire,
    compare_metadata,
    compare_output_files,
    parse_jsonl_wire,
    resolve_cli_command,
)


class OracleSetupError(Exception):
    """Raised when differential comparison cannot be executed (exit 2)."""


@dataclass(frozen=True)
class CliRunResult:
    returncode: int
    stdout: str
    stderr: str


@dataclass(frozen=True)
class DiffScenario:
    args: tuple[str, ...]
    check_stdout_exact: bool = False
    check_jsonl_wire: bool = False
    check_metadata: bool = False
    check_output_files: bool = False
    timeout_sec: int = 120


@dataclass(frozen=True)
class DiffReport:
    python_result: CliRunResult
    rust_result: CliRunResult
    mismatches: list[str] = field(default_factory=list)

    @property
    def ok(self) -> bool:
        return not self.mismatches


def is_excluded_args(args: Sequence[str]) -> bool:
    """Return True if args contain options removed by PR 1-1 spec §7.1 (``--no-audio``)."""
    return any(arg == "--no-audio" or arg.startswith("--no-audio=") for arg in args)


def _execute(
    cmd: list[str],
    *,
    env: dict[str, str],
    cwd: Path,
    timeout_sec: int,
) -> CliRunResult:
    proc = subprocess.run(
        cmd,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout_sec,
    )
    return CliRunResult(
        returncode=proc.returncode, stdout=proc.stdout, stderr=proc.stderr
    )


def run_diff_scenario(
    scenario: DiffScenario,
    *,
    python_cmd: list[str],
    rust_cmd: list[str],
    cwd: Path | None = None,
    py_out_dir: Path | None = None,
    rs_out_dir: Path | None = None,
    extra_env: dict[str, str] | None = None,
) -> DiffReport:
    """Run ``scenario`` on Python and Rust CLIs and report any parity mismatches."""
    if is_excluded_args(scenario.args):
        raise OracleSetupError("excluded CLI option '--no-audio' (PR 1-1 spec §7.1)")

    base_env = dict(os.environ)
    base_env.setdefault("ALLAGANEYE_INTEGRITY_SKIP", "1")
    base_env.setdefault("PYTHONUTF8", "1")
    if extra_env is not None:
        base_env.update(extra_env)

    work_dir = cwd if cwd is not None else Path.cwd()
    py_res = _execute(
        [*python_cmd, *scenario.args],
        env=base_env,
        cwd=work_dir,
        timeout_sec=scenario.timeout_sec,
    )
    rs_res = _execute(
        [*rust_cmd, *scenario.args],
        env=base_env,
        cwd=work_dir,
        timeout_sec=scenario.timeout_sec,
    )

    mismatches: list[str] = []
    if rs_res.returncode != py_res.returncode:
        mismatches.append(
            f"exit code mismatch: rust={rs_res.returncode} != python={py_res.returncode}"
        )
    if scenario.check_stdout_exact and rs_res.stdout != py_res.stdout:
        mismatches.append(
            f"stdout mismatch: rust={rs_res.stdout!r} != python={py_res.stdout!r}"
        )
    if scenario.check_jsonl_wire:
        try:
            py_events = parse_jsonl_wire(py_res.stdout)
            rs_events = parse_jsonl_wire(rs_res.stdout)
            mismatches.extend(compare_jsonl_wire(py_events, rs_events))
        except (ValueError, json.JSONDecodeError) as exc:
            mismatches.append(f"invalid JSONL wire output: {exc}")
    if scenario.check_output_files:
        if py_out_dir is None or rs_out_dir is None:
            raise OracleSetupError(
                "check_output_files requires both py_out_dir and rs_out_dir"
            )
        mismatches.extend(compare_output_files(py_out_dir, rs_out_dir))
    if scenario.check_metadata:
        if py_out_dir is None or rs_out_dir is None:
            raise OracleSetupError(
                "check_metadata requires both py_out_dir and rs_out_dir"
            )
        py_meta_path = py_out_dir / "metadata.json"
        rs_meta_path = rs_out_dir / "metadata.json"
        if not py_meta_path.is_file() or not rs_meta_path.is_file():
            mismatches.append(
                f"metadata.json missing (python={py_meta_path.is_file()}, rust={rs_meta_path.is_file()})"
            )
        else:
            py_meta = json.loads(py_meta_path.read_text(encoding="utf-8"))
            rs_meta = json.loads(rs_meta_path.read_text(encoding="utf-8"))
            mismatches.extend(compare_metadata(py_meta, rs_meta))

    return DiffReport(python_result=py_res, rust_result=rs_res, mismatches=mismatches)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--repo-root", type=Path, default=None, help="Repository root path"
    )
    parser.add_argument(
        "--rust-bin", type=Path, default=None, help="Path to Rust CLI binary"
    )
    parser.add_argument(
        "--version-smoke", action="store_true", help="Compare --version output"
    )
    parser.add_argument(
        "--jsonl-wire", action="store_true", help="Compare stdout as JSONL wire"
    )
    parser.add_argument(
        "--exact-stdout", action="store_true", help="Require exact stdout match"
    )
    parser.add_argument(
        "cli_args", nargs=argparse.REMAINDER, help="CLI args after '--'"
    )
    args = parser.parse_args(argv)

    repo_root = (
        args.repo_root.resolve()
        if args.repo_root is not None
        else Path(__file__).resolve().parents[2]
    )
    raw_args = list(args.cli_args)
    if raw_args and raw_args[0] == "--":
        raw_args = raw_args[1:]

    if args.version_smoke:
        scenario = DiffScenario(args=("--version",), check_stdout_exact=True)
    elif raw_args:
        scenario = DiffScenario(
            args=tuple(raw_args),
            check_stdout_exact=args.exact_stdout,
            check_jsonl_wire=args.jsonl_wire,
        )
    else:
        print("ERROR: specify --version-smoke or '-- <cli-args...>'", file=sys.stderr)
        return 2

    try:
        py_cmd = resolve_cli_command("python", repo_root=repo_root)
        rs_cmd = resolve_cli_command(
            "rust", repo_root=repo_root, rust_bin=args.rust_bin
        )
        with tempfile.TemporaryDirectory() as tmp:
            report = run_diff_scenario(
                scenario, python_cmd=py_cmd, rust_cmd=rs_cmd, cwd=Path(tmp)
            )
    except (FileNotFoundError, OracleSetupError, ValueError) as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    if not report.ok:
        for item in report.mismatches:
            print(f"DIFF: {item}", file=sys.stderr)
        return 1

    print(f"OK: parity matched for {' '.join(scenario.args)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
