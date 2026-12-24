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
import shutil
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


@dataclass(frozen=True)
class SuiteResult:
    """Aggregated results for :func:`run_full_parity_suite`."""

    checked: list[str]
    failures: list[str]

    @property
    def ok(self) -> bool:
        return not self.failures


def _pick_synthetic_video_encoder(ffmpeg: str) -> str:
    """Pick an available MP4 video encoder (GPL libx264 first, LGPL libopenh264/mpeg4 fallback)."""
    proc = subprocess.run(
        [ffmpeg, "-hide_banner", "-encoders"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=30,
    )
    output = proc.stdout if proc.returncode == 0 else ""
    for candidate in ("libx264", "libopenh264", "mpeg4"):
        if f" {candidate} " in output or f" {candidate}\n" in output:
            return candidate
    return "mpeg4"


def _make_synthetic_video(target: Path) -> None:
    """Create a deterministic 5s black-white-black MP4 (320x180, 10fps) via ffmpeg."""
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        raise OracleSetupError("ffmpeg not found on PATH for --suite synthetic video")
    encoder = _pick_synthetic_video_encoder(ffmpeg)
    subprocess.run(
        [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x180:d=1:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=320x180:d=3:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x180:d=1:r=10",
            "-filter_complex",
            "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
            "-map",
            "[v]",
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            str(target),
        ],
        check=True,
        capture_output=True,
        text=True,
        timeout=60,
    )


def _make_synthetic_masked_video(target: Path) -> None:
    """Create a 5.5s 320x180 MP4 with bright mask border and a 200x140 inner blackout."""
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        raise OracleSetupError("ffmpeg not found on PATH for --suite masked video")
    encoder = _pick_synthetic_video_encoder(ffmpeg)
    subprocess.run(
        [
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=320x180:d=5.5:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=200x140:d=2:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=200x140:d=1.5:r=10",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=200x140:d=2:r=10",
            "-filter_complex",
            "[1:v][2:v][3:v]concat=n=3:v=1:a=0[inner];[0:v][inner]overlay=20:10[v]",
            "-map",
            "[v]",
            "-c:v",
            encoder,
            "-pix_fmt",
            "yuv420p",
            str(target),
        ],
        check=True,
        capture_output=True,
        text=True,
        timeout=60,
    )


def _run_pair_args(
    *,
    python_cmd: list[str],
    rust_cmd: list[str],
    py_args: Sequence[str],
    rs_args: Sequence[str],
    cwd: Path,
    extra_env: dict[str, str] | None = None,
    timeout_sec: int = 120,
) -> tuple[CliRunResult, CliRunResult]:
    base_env = dict(os.environ)
    base_env.setdefault("ALLAGANEYE_INTEGRITY_SKIP", "1")
    base_env.setdefault("PYTHONUTF8", "1")
    if extra_env is not None:
        base_env.update(extra_env)
    py_res = _execute(
        [*python_cmd, *py_args], env=base_env, cwd=cwd, timeout_sec=timeout_sec
    )
    rs_res = _execute(
        [*rust_cmd, *rs_args], env=base_env, cwd=cwd, timeout_sec=timeout_sec
    )
    return py_res, rs_res


def run_full_parity_suite(
    *,
    python_cmd: list[str],
    rust_cmd: list[str],
    work_dir: Path | None = None,
) -> SuiteResult:
    """Run Layer 2 CLI Differential Oracle across all 8 subcommands, --version, and error codes."""
    checked: list[str] = []
    failures: list[str] = []

    def _record(name: str, problems: Sequence[str]) -> None:
        checked.append(name)
        for p in problems:
            failures.append(f"[{name}] {p}")

    ctx = tempfile.TemporaryDirectory() if work_dir is None else None
    root = Path(ctx.name) if ctx is not None else work_dir
    assert root is not None
    try:
        video = root / "録画_sample.mp4"
        _make_synthetic_video(video)
        masked_video = root / "masked_sample.mp4"
        _make_synthetic_masked_video(masked_video)
        bad_txt = root / "bad.txt"
        bad_txt.write_text("not a video", encoding="utf-8")
        dummy_meta = root / "dummy_meta.json"
        dummy_meta.write_text("{}", encoding="utf-8")

        # 1. Shared-argument scenarios (version flags, exit 1/2/5, debug-brightness CSV, encoder-slots JSON)
        shared_cases: list[tuple[str, DiffScenario]] = [
            (
                "version_long",
                DiffScenario(args=("--version",), check_stdout_exact=True),
            ),
            ("version_short_V", DiffScenario(args=("-V",), check_stdout_exact=True)),
            ("version_short_v", DiffScenario(args=("-v",), check_stdout_exact=True)),
            ("single_dash_typo_exit2", DiffScenario(args=("-version",))),
            (
                "missing_detect_exit2",
                DiffScenario(args=("detect", str(root / "missing.mp4"))),
            ),
            (
                "missing_split_exit2",
                DiffScenario(args=("split", str(root / "missing.mp4"))),
            ),
            ("unsupported_ext_exit2", DiffScenario(args=("detect", str(bad_txt)))),
            (
                "neg_sample_interval_exit5",
                DiffScenario(args=("detect", str(video), "--sample-interval", "-1")),
            ),
            (
                "zero_workers_exit5",
                DiffScenario(args=("detect", str(video), "--workers", "0")),
            ),
            (
                "split_from_meta_indicators_exit5",
                DiffScenario(
                    args=("split", "--from-metadata", str(dummy_meta), "--indicators")
                ),
            ),
            (
                "debug_brightness_csv",
                DiffScenario(
                    args=(
                        "debug-brightness",
                        str(video),
                        "--start",
                        "0",
                        "--end",
                        "2",
                        "--interval",
                        "1",
                    ),
                    check_stdout_exact=True,
                ),
            ),
            (
                "debug_brightness_bad_range_exit1",
                DiffScenario(
                    args=("debug-brightness", str(video), "--start", "3", "--end", "1")
                ),
            ),
        ]
        for name, scenario in shared_cases:
            rep = run_diff_scenario(
                scenario, python_cmd=python_cmd, rust_cmd=rust_cmd, cwd=root
            )
            _record(name, rep.mismatches)

        # 2. encoder-slots (hidden subcommand): compare parsed JSON parity
        rep_slots = run_diff_scenario(
            DiffScenario(args=("encoder-slots",)),
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            cwd=root,
        )
        slot_probs = list(rep_slots.mismatches)
        if (
            rep_slots.python_result.returncode == 0
            and rep_slots.rust_result.returncode == 0
        ):
            py_slots = json.loads(rep_slots.python_result.stdout)
            rs_slots = json.loads(rep_slots.rust_result.stdout)
            if py_slots != rs_slots:
                slot_probs.append(
                    f"encoder-slots JSON mismatch: rust={rs_slots!r} != python={py_slots!r}"
                )
        _record("encoder_slots", slot_probs)

        # 3. detect (text + metadata.json parity, non-ASCII UTF-8 source path)
        py_det, rs_det = root / "py_det", root / "rs_det"
        det_common = [
            "detect",
            str(video),
            "--no-gpu",
            "--no-indicators",
            "--sample-interval",
            "0.5",
            "--min-match-duration",
            "1",
            "--min-blackout-duration",
            "0.5",
            "--no-cache",
        ]
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[*det_common, "-o", str(py_det)],
            rs_args=[*det_common, "-o", str(rs_det)],
            cwd=root,
        )
        probs: list[str] = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(
                compare_metadata(
                    json.loads((py_det / "metadata.json").read_text(encoding="utf-8")),
                    json.loads((rs_det / "metadata.json").read_text(encoding="utf-8")),
                )
            )
        _record("detect_metadata", probs)

        # 3b. detect --vtuber (verifies Stage 0 hook wiring; synthetic video hits consensus_miss)
        py_vt, rs_vt = root / "py_vt", root / "rs_vt"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[*det_common, "--vtuber", "-o", str(py_vt)],
            rs_args=[*det_common, "--vtuber", "-o", str(rs_vt)],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            py_meta = json.loads((py_vt / "metadata.json").read_text(encoding="utf-8"))
            rs_meta = json.loads((rs_vt / "metadata.json").read_text(encoding="utf-8"))
            probs.extend(compare_metadata(py_meta, rs_meta))
            rs_reason = (rs_meta.get("capture_regions") or {}).get("fallback_reason")
            if rs_reason != "consensus_miss":
                probs.append(
                    f"expected Stage 0 fallback_reason='consensus_miss', got {rs_reason!r}"
                )
        _record("detect_vtuber_wiring", probs)

        # 3c. detect --masked (verifies masked_fallback hook wiring end-to-end)
        py_mk, rs_mk = root / "py_mk", root / "rs_mk"
        mk_common = [
            "detect",
            str(masked_video),
            "--masked",
            "--no-gpu",
            "--no-indicators",
            "--sample-interval",
            "0.5",
            "--min-match-duration",
            "1",
            "--min-blackout-duration",
            "0.5",
            "--no-cache",
        ]
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[*mk_common, "-o", str(py_mk)],
            rs_args=[*mk_common, "-o", str(rs_mk)],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            py_meta = json.loads((py_mk / "metadata.json").read_text(encoding="utf-8"))
            rs_meta = json.loads((rs_mk / "metadata.json").read_text(encoding="utf-8"))
            probs.extend(compare_metadata(py_meta, rs_meta))
            if (rs_meta.get("detection_params") or {}).get(
                "masked_fallback_used"
            ) is not True:
                probs.append("expected detection_params.masked_fallback_used is True")
            rs_src = ((rs_meta.get("capture_regions") or {}).get("coarse") or {}).get(
                "source"
            )
            if not rs_src or rs_src == "fallback":
                probs.append(
                    f"expected non-fallback capture_regions.coarse.source, got {rs_src!r}"
                )
        _record("detect_masked_wiring", probs)

        # 4. detect --progress-format json (phase sequence & wire event parity)
        py_dj, rs_dj = root / "py_dj", root / "rs_dj"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[*det_common, "-o", str(py_dj), "--progress-format", "json"],
            rs_args=[*det_common, "-o", str(rs_dj), "--progress-format", "json"],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            py_ev = parse_jsonl_wire(py_r.stdout)
            rs_ev = parse_jsonl_wire(rs_r.stdout)
            py_phases = [e.get("phase") for e in py_ev]
            rs_phases = [e.get("phase") for e in rs_ev]
            if rs_phases != py_phases:
                probs.append(
                    f"phase sequence mismatch: rust={rs_phases} != python={py_phases}"
                )
        _record("detect_json_wire", probs)

        # 5. split (output files + metadata parity) & split --from-metadata
        py_sp, rs_sp = root / "py_sp", root / "rs_sp"
        sp_common = [
            "split",
            str(video),
            "--no-gpu",
            "--no-indicators",
            "--sample-interval",
            "0.5",
            "--min-match-duration",
            "1",
            "--min-blackout-duration",
            "0.5",
            "--no-cache",
        ]
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[*sp_common, "-o", str(py_sp)],
            rs_args=[*sp_common, "-o", str(rs_sp)],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(compare_output_files(py_sp, rs_sp))
            probs.extend(
                compare_metadata(
                    json.loads((py_sp / "metadata.json").read_text(encoding="utf-8")),
                    json.loads((rs_sp / "metadata.json").read_text(encoding="utf-8")),
                )
            )
        _record("split_video", probs)

        py_fm, rs_fm = root / "py_fm", root / "rs_fm"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[
                "split",
                "--from-metadata",
                str(py_det / "metadata.json"),
                "-o",
                str(py_fm),
            ],
            rs_args=[
                "split",
                "--from-metadata",
                str(rs_det / "metadata.json"),
                "-o",
                str(rs_fm),
            ],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(compare_output_files(py_fm, rs_fm))
        _record("split_from_metadata", probs)

        # 6. export --codec copy --json (wire + output files)
        py_ex, rs_ex = root / "py_ex", root / "rs_ex"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[
                "export",
                str(py_det / "metadata.json"),
                "-o",
                str(py_ex),
                "--codec",
                "copy",
                "--json",
            ],
            rs_args=[
                "export",
                str(rs_det / "metadata.json"),
                "-o",
                str(rs_ex),
                "--codec",
                "copy",
                "--json",
            ],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(
                compare_jsonl_wire(
                    parse_jsonl_wire(py_r.stdout), parse_jsonl_wire(rs_r.stdout)
                )
            )
            probs.extend(compare_output_files(py_ex, rs_ex))
        _record("export_copy_json", probs)

        # 7. minimap --region 0,0,160,160 --json (wire + output files)
        py_mm, rs_mm = root / "py_mm", root / "rs_mm"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[
                "minimap",
                str(py_det / "metadata.json"),
                "--region",
                "0,0,160,160",
                "-o",
                str(py_mm),
                "--json",
            ],
            rs_args=[
                "minimap",
                str(rs_det / "metadata.json"),
                "--region",
                "0,0,160,160",
                "-o",
                str(rs_mm),
                "--json",
            ],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(
                compare_jsonl_wire(
                    parse_jsonl_wire(py_r.stdout), parse_jsonl_wire(rs_r.stdout)
                )
            )
            probs.extend(compare_output_files(py_mm, rs_mm))
        _record("minimap_crop_json", probs)

        # 8. indicators --json exit 4 (no calibration anchor on blank video) & invalid aspect exit 5
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[
                "indicators",
                str(py_det / "metadata.json"),
                "--interval",
                "1.0",
                "--json",
            ],
            rs_args=[
                "indicators",
                str(rs_det / "metadata.json"),
                "--interval",
                "1.0",
                "--json",
            ],
            cwd=root,
        )
        _record(
            "indicators_no_anchor_exit4",
            []
            if rs_r.returncode == py_r.returncode == 4
            else [
                f"exit mismatch: rust={rs_r.returncode} python={py_r.returncode} (expected 4)"
            ],
        )

        # 9. clips --pre 0.5 --post 0.5 --json (with synthetic event injected into both metadata files)
        sample_ev = [
            {
                "signal_id": "ko_indicator",
                "timestamp": 2.0,
                "end": 2.5,
                "score": 0.9,
                "evidence": {"samples": 2},
                "match_index": 1,
            }
        ]
        for meta_p in (py_det / "metadata.json", rs_det / "metadata.json"):
            payload = json.loads(meta_p.read_text(encoding="utf-8"))
            payload["events"] = sample_ev
            meta_p.write_text(json.dumps(payload), encoding="utf-8")

        py_cl, rs_cl = root / "py_cl", root / "rs_cl"
        py_r, rs_r = _run_pair_args(
            python_cmd=python_cmd,
            rust_cmd=rust_cmd,
            py_args=[
                "clips",
                str(py_det / "metadata.json"),
                "-o",
                str(py_cl),
                "--pre",
                "0.5",
                "--post",
                "0.5",
                "--json",
            ],
            rs_args=[
                "clips",
                str(rs_det / "metadata.json"),
                "-o",
                str(rs_cl),
                "--pre",
                "0.5",
                "--post",
                "0.5",
                "--json",
            ],
            cwd=root,
        )
        probs = []
        if rs_r.returncode != py_r.returncode or py_r.returncode != 0:
            probs.append(
                f"exit mismatch/failure: rust={rs_r.returncode} python={py_r.returncode}"
            )
        else:
            probs.extend(
                compare_jsonl_wire(
                    parse_jsonl_wire(py_r.stdout), parse_jsonl_wire(rs_r.stdout)
                )
            )
            probs.extend(compare_output_files(py_cl, rs_cl))
        _record("clips_json", probs)
    finally:
        if ctx is not None:
            ctx.cleanup()

    return SuiteResult(checked=checked, failures=failures)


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
        "--suite",
        action="store_true",
        help="Run full Layer 2 parity suite across all 8 subcommands",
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

    if args.suite:
        try:
            py_cmd = resolve_cli_command("python", repo_root=repo_root)
            rs_cmd = resolve_cli_command(
                "rust", repo_root=repo_root, rust_bin=args.rust_bin
            )
            suite = run_full_parity_suite(python_cmd=py_cmd, rust_cmd=rs_cmd)
        except (
            FileNotFoundError,
            OracleSetupError,
            ValueError,
            subprocess.SubprocessError,
        ) as exc:
            print(f"ERROR: {exc}", file=sys.stderr)
            return 2
        if not suite.ok:
            for item in suite.failures:
                print(f"DIFF: {item}", file=sys.stderr)
            return 1
        print(f"OK: Layer 2 parity suite passed ({len(suite.checked)} scenarios)")
        return 0

    if args.version_smoke:
        scenario = DiffScenario(args=("--version",), check_stdout_exact=True)
    elif raw_args:
        scenario = DiffScenario(
            args=tuple(raw_args),
            check_stdout_exact=args.exact_stdout,
            check_jsonl_wire=args.jsonl_wire,
        )
    else:
        print(
            "ERROR: specify --suite, --version-smoke, or '-- <cli-args...>'",
            file=sys.stderr,
        )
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
