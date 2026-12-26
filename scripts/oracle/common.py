"""Shared comparison, normalization, and CLI resolution helpers for Oracle gates.

Tolerances follow PR 1-1 spec §3.2 (``docs/superpowers/specs/2026-12-20-rust-core-cli-unification-design.md``).
Pure stdlib — never imports ``allaganeye``.
"""

from __future__ import annotations

import json
import math
import os
import sys
from collections.abc import Mapping
from pathlib import Path
from typing import Any, Literal

# Spec §3.2 Oracle tolerances.
ORACLE_TOLERANCES: dict[str, float] = {
    "exact": 0.0,
    "areamap_iou": 1.0,
    "capture_region_diff": 1e-6,
    "mean_sat": 1e-4,
    "edge_density": 0.05,
    "canny_edge_density": 0.005,
    "tm_ccoeff_normed": 1e-4,
    "masked_ncc": 0.005,
}

DEFAULT_VOLATILE_METADATA_KEYS = frozenset(
    {
        "detected_at",
        "detection_started_at",
        "detection_completed_at",
        "created_at",
        "updated_at",
        "elapsed_sec",
        "duration_ms",
        "system_info",
        # #865 / PR 3-8b: frozen Python Oracle still emits detection_params.no_audio
        # while v0.5.0+ Rust CLI omits it.
        "no_audio",
    }
)
DEFAULT_PATH_METADATA_KEYS = frozenset({"source", "source_video"})
DEFAULT_VOLATILE_WIRE_KEYS = frozenset(
    {"elapsed_sec", "elapsed_s", "duration_ms", "eta_sec", "eta_s", "timestamp"}
)


def _rust_binary_name() -> str:
    return "allaganeye.exe" if os.name == "nt" else "allaganeye"


def resolve_cli_command(
    mode: Literal["python", "rust"],
    *,
    repo_root: Path,
    rust_bin: Path | None = None,
    python_exe: str | None = None,
    env: Mapping[str, str] | None = None,
) -> list[str]:
    """Resolve the CLI invocation prefix for ``python`` or ``rust`` (fail-closed)."""
    if mode == "python":
        return [python_exe or sys.executable, "-m", "allaganeye"]
    if mode != "rust":
        raise ValueError(
            f"unsupported CLI mode: {mode!r} (expected 'python' or 'rust')"
        )

    environ = os.environ if env is None else env
    candidates: list[Path] = []
    if rust_bin is not None:
        candidates.append(rust_bin)
    elif env_path := environ.get("ALLAGANEYE_RUST_CLI_PATH", "").strip():
        candidates.append(Path(env_path))
    else:
        exe = _rust_binary_name()
        candidates.extend(
            [
                repo_root / "target" / "release" / exe,
                repo_root / "target" / "debug" / exe,
            ]
        )

    for candidate in candidates:
        if candidate.is_file():
            return [str(candidate)]

    searched = ", ".join(str(c) for c in candidates)
    raise FileNotFoundError(
        f"Rust CLI binary not found (searched: {searched}). "
        "Run 'cargo build -p allaganeye-cli' or set ALLAGANEYE_RUST_CLI_PATH."
    )


def normalize_metadata(
    payload: Any,
    *,
    volatile_keys: frozenset[str] = DEFAULT_VOLATILE_METADATA_KEYS,
    path_keys: frozenset[str] = DEFAULT_PATH_METADATA_KEYS,
) -> Any:
    """Recursively strip volatile fields and normalize source paths to basenames."""
    if isinstance(payload, dict):
        out: dict[str, Any] = {}
        for key, value in payload.items():
            if key in volatile_keys:
                continue
            if key in path_keys and isinstance(value, str):
                out[key] = value.replace("\\", "/").rsplit("/", 1)[-1]
            else:
                out[key] = normalize_metadata(
                    value, volatile_keys=volatile_keys, path_keys=path_keys
                )
        return out
    if isinstance(payload, list):
        return [
            normalize_metadata(item, volatile_keys=volatile_keys, path_keys=path_keys)
            for item in payload
        ]
    return payload


def _diff_values(
    actual: Any, expected: Any, path: str, *, check_key_order: bool = False
) -> list[str]:
    # Distinguish bool from int because isinstance(True, int) is True in Python.
    if type(actual) is not type(expected):
        return [
            f"{path}: type mismatch (rust={type(actual).__name__}:{actual!r} "
            f"!= python={type(expected).__name__}:{expected!r})"
        ]
    if isinstance(expected, dict):
        problems: list[str] = []
        exp_keys = list(expected.keys())
        act_keys = list(actual.keys())
        if set(exp_keys) != set(act_keys):
            missing = sorted(set(exp_keys) - set(act_keys))
            extra = sorted(set(act_keys) - set(exp_keys))
            problems.append(f"{path}: key mismatch (missing={missing}, extra={extra})")
            return problems
        if check_key_order and exp_keys != act_keys:
            problems.append(
                f"{path}: key order mismatch (rust={act_keys} != python={exp_keys})"
            )
        for key in exp_keys:
            problems.extend(
                _diff_values(
                    actual[key],
                    expected[key],
                    f"{path}.{key}",
                    check_key_order=check_key_order,
                )
            )
        return problems
    if isinstance(expected, list):
        if len(actual) != len(expected):
            return [
                f"{path}: list length mismatch (rust={len(actual)} != python={len(expected)})"
            ]
        problems = []
        for idx, (a_item, e_item) in enumerate(zip(actual, expected, strict=True)):
            problems.extend(
                _diff_values(
                    a_item, e_item, f"{path}[{idx}]", check_key_order=check_key_order
                )
            )
        return problems
    if actual != expected:
        return [f"{path}: value mismatch (rust={actual!r} != python={expected!r})"]
    return []


def compare_metadata(
    py_meta: dict[str, Any],
    rs_meta: dict[str, Any],
    *,
    check_key_order: bool = False,
) -> list[str]:
    """Compare normalized metadata payloads for key, type, and value parity."""
    norm_py = normalize_metadata(py_meta)
    norm_rs = normalize_metadata(rs_meta)
    return _diff_values(norm_rs, norm_py, "$", check_key_order=check_key_order)


def parse_jsonl_wire(text: str) -> list[dict[str, Any]]:
    """Parse stdout JSON Lines into a list of event objects."""
    events: list[dict[str, Any]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        stripped = line.strip()
        if not stripped:
            continue
        parsed = json.loads(stripped)
        if not isinstance(parsed, dict):
            raise ValueError(
                f"JSONL line {lineno} must be a JSON object, got {type(parsed).__name__}"
            )
        events.append(parsed)
    return events


def compare_jsonl_wire(
    py_events: list[dict[str, Any]],
    rs_events: list[dict[str, Any]],
    *,
    volatile_keys: frozenset[str] = DEFAULT_VOLATILE_WIRE_KEYS,
) -> list[str]:
    """Compare JSONL wire events for count, type/stage order, keys, and value types."""
    problems: list[str] = []
    if len(rs_events) != len(py_events):
        return [
            f"wire count mismatch: rust={len(rs_events)} != python={len(py_events)}"
        ]
    for idx, (py_ev, rs_ev) in enumerate(zip(py_events, rs_events, strict=True)):
        prefix = f"wire[{idx}]"
        for marker in ("type", "stage"):
            if py_ev.get(marker) != rs_ev.get(marker):
                problems.append(
                    f"{prefix}.{marker}: mismatch (rust={rs_ev.get(marker)!r} "
                    f"!= python={py_ev.get(marker)!r})"
                )
        py_keys = {k for k in py_ev if k not in volatile_keys}
        rs_keys = {k for k in rs_ev if k not in volatile_keys}
        if py_keys != rs_keys:
            problems.append(
                f"{prefix}: key mismatch (missing={sorted(py_keys - rs_keys)}, "
                f"extra={sorted(rs_keys - py_keys)})"
            )
            continue
        for key in sorted(py_keys):
            if type(rs_ev[key]) is not type(py_ev[key]):
                problems.append(
                    f"{prefix}.{key}: type mismatch "
                    f"(rust={type(rs_ev[key]).__name__} != python={type(py_ev[key]).__name__})"
                )
    return problems


def compare_float(
    metric: str,
    actual: float,
    expected: float,
    *,
    tolerance: float | None = None,
) -> str | None:
    """Return an error message if ``actual`` deviates from ``expected`` beyond tolerance."""
    if not math.isfinite(actual) or not math.isfinite(expected):
        return f"{metric}: non-finite value (actual={actual!r}, expected={expected!r})"
    tol = ORACLE_TOLERANCES.get(metric) if tolerance is None else tolerance
    if tol is None:
        raise KeyError(f"unknown oracle metric tolerance: {metric!r}")
    diff = abs(actual - expected)
    if diff > tol:
        return f"{metric}: diff {diff:.6g} exceeds tolerance {tol:.6g} (actual={actual!r}, expected={expected!r})"
    return None


def compare_output_files(py_dir: Path, rs_dir: Path) -> list[str]:
    """Compare relative file sets generated under ``py_dir`` and ``rs_dir``."""
    py_files = {
        p.relative_to(py_dir).as_posix() for p in py_dir.rglob("*") if p.is_file()
    }
    rs_files = {
        p.relative_to(rs_dir).as_posix() for p in rs_dir.rglob("*") if p.is_file()
    }
    problems: list[str] = []
    if py_files != rs_files:
        missing = sorted(py_files - rs_files)
        extra = sorted(rs_files - py_files)
        problems.append(f"output file mismatch (missing={missing}, extra={extra})")
    return problems
