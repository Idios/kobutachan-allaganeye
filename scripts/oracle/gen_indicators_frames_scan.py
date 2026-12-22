"""Layer 1 Oracle generator for PR 3-5c (`video::frames` + `video::indicator_scan`)."""

from __future__ import annotations

from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.video import frames as py_frames
from allaganeye.video.frames import HwaccelSpec, build_frame_command, resolve_hwaccel
from allaganeye.video.indicator_scan import (
    MAX_SCAN_WORKERS,
    MIN_CHUNK_SECONDS,
    merge_detections,
    plan_chunks,
)


def _serialize_hwaccel(spec: HwaccelSpec | None) -> dict[str, Any] | None:
    if spec is None:
        return None
    return {
        "args": list(spec.args),
        "filter_prefix": spec.filter_prefix,
        "vendor": spec.vendor,
    }


def generate_indicators_frames_scan_3_5c() -> dict[str, Any]:
    """Capture golden outputs from `allaganeye.video.{frames, indicator_scan}`."""
    hwaccel_cases: list[dict[str, Any]] = []
    for name, vendors, codec in [
        ("nvidia_h264", ["nvidia"], "h264"),
        ("nvidia_hevc", ["nvidia"], "hevc"),
        ("nvidia_vp9_excluded", ["nvidia"], "vp9"),
        ("amd_h264", ["amd"], "h264"),
        ("intel_vp9", ["intel"], "vp9"),
        ("priority_nvidia_over_amd", ["amd", "nvidia"], "h264"),
        ("priority_amd_over_intel", ["intel", "amd"], "h264"),
        ("no_gpu", [], "h264"),
        ("unknown_codec", ["nvidia"], "theora"),
        ("none_codec", ["nvidia"], None),
        ("empty_codec", ["nvidia"], ""),
    ]:
        with patch.object(py_frames, "probe_gpu_vendors", return_value=list(vendors)):
            spec = resolve_hwaccel(codec)
        hwaccel_cases.append(
            {
                "codec": codec,
                "expected": _serialize_hwaccel(spec),
                "name": name,
                "vendors": vendors,
            }
        )

    command_cases: list[dict[str, Any]] = []
    with patch.object(py_frames, "find_ffmpeg", return_value="ffmpeg"):
        specs = [
            ("basic_10fps", "in.mp4", 10.0, 0.0, None, None, None),
            ("seek_and_duration", "in.mp4", 10.0, 493.2, 5.0, None, None),
            ("fractional_fps", "in.mp4", 2.5, 1.25, 3.75, None, None),
            (
                "crop_after_gray",
                "in.mp4",
                10.0,
                0.0,
                None,
                (640, 620, 340, 140),
                None,
            ),
            (
                "nvidia_hwaccel_no_crop",
                "in.mp4",
                10.0,
                5.0,
                None,
                None,
                HwaccelSpec(
                    vendor="nvidia",
                    args=("-hwaccel", "cuda", "-c:v", "h264_cuvid"),
                ),
            ),
            (
                "amd_hwdownload_and_crop",
                "in.mp4",
                10.0,
                12.5,
                20.0,
                (10, 20, 30, 40),
                HwaccelSpec(
                    vendor="amd",
                    args=("-hwaccel", "d3d11va", "-hwaccel_output_format", "d3d11"),
                    filter_prefix="hwdownload,format=nv12,",
                ),
            ),
        ]
        for name, video, fps, start, duration, crop, hw in specs:
            argv = build_frame_command(
                Path(video),
                fps=fps,
                start=start,
                duration=duration,
                crop=crop,
                hwaccel=hw,
            )
            command_cases.append(
                {
                    "crop": list(crop) if crop is not None else None,
                    "duration": duration,
                    "expected": argv,
                    "fps": fps,
                    "hwaccel": _serialize_hwaccel(hw),
                    "name": name,
                    "start": start,
                    "video": video,
                }
            )

    plan_cases: list[dict[str, Any]] = []
    for name, total, interval, workers, min_chunk in [
        ("standard_100s_4w", 100.0, 0.1, 4, MIN_CHUNK_SECONDS),
        ("short_3s_8w", 3.0, 0.1, 8, MIN_CHUNK_SECONDS),
        ("non_multiple_100_03s", 100.03, 0.1, 4, MIN_CHUNK_SECONDS),
        ("empty_zero", 0.0, 0.1, 4, MIN_CHUNK_SECONDS),
        ("negative_total", -5.0, 0.1, 4, MIN_CHUNK_SECONDS),
        ("long_10000s_3w", 10000.0, 0.1, 3, MIN_CHUNK_SECONDS),
        ("exact_min_chunk_20s", 20.0, 0.1, 4, MIN_CHUNK_SECONDS),
        ("min_chunk_zero_forces_split", 1.0, 0.1, 4, 0.0),
        ("workers_zero_clamps_to_1", 100.0, 0.1, 0, MIN_CHUNK_SECONDS),
        ("single_sample", 0.05, 0.1, 4, MIN_CHUNK_SECONDS),
    ]:
        chunks = plan_chunks(
            total=total,
            interval=interval,
            workers=workers,
            min_chunk_seconds=min_chunk,
        )
        plan_cases.append(
            {
                "expected": [
                    {"duration": c.duration, "start": c.start} for c in chunks
                ],
                "interval": interval,
                "min_chunk_seconds": min_chunk,
                "name": name,
                "total": total,
                "workers": workers,
            }
        )

    merge_cases: list[dict[str, Any]] = []
    for name, parts in [
        (
            "out_of_order_chunks",
            [
                [(0.2, None, 0.0)],
                [(0.0, "ko", 0.9), (0.1, None, 0.0)],
            ],
        ),
        (
            "duplicate_boundary_keeps_first",
            [
                [(0.1000001, "ko", 0.9)],
                [(0.1000004, "assist", 0.5), (0.2, None, 0.0)],
            ],
        ),
        ("empty_parts", [[], []]),
    ]:
        merged = merge_detections(parts)
        merge_cases.append(
            {
                "expected": [
                    {"kind": k, "score": s, "timestamp": t} for t, k, s in merged
                ],
                "name": name,
                "parts": [
                    [{"kind": k, "score": s, "timestamp": t} for t, k, s in part]
                    for part in parts
                ],
            }
        )

    return {
        "command_cases": command_cases,
        "constants": {
            "MAX_SCAN_WORKERS": MAX_SCAN_WORKERS,
            "MIN_CHUNK_SECONDS": MIN_CHUNK_SECONDS,
        },
        "hwaccel_cases": hwaccel_cases,
        "merge_cases": merge_cases,
        "plan_cases": plan_cases,
    }
