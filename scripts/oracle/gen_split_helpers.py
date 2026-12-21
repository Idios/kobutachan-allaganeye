"""Layer 1 Golden Fixture generator for PR 3-2e1a (split_matches pure helpers)."""

from __future__ import annotations

from collections.abc import Sequence
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.commands.split_matches import (
    _auto_sample_interval,
    _estimate_output_size,
    _find_gaps,
    _format_bytes,
    _format_eta,
    _format_region_token,
    _partition_post_match,
    _probe_ffmpeg_version,
    _resolve_gpu_mode_with_probe,
)
from allaganeye.exceptions import ConfigValidationError
from allaganeye.video.detector import MatchBoundary


def _b(
    start: float, end: float, typ: str = "unknown", pm: bool = False
) -> MatchBoundary:
    entry: MatchBoundary = {"start": start, "end": end, "type": typ}
    if pm:
        entry["post_match"] = True
    return entry


def _fake_ffmpeg_stdout(first_line: str) -> str:
    class _Res:
        stdout = first_line + "\n" if first_line else ""

    with patch("subprocess.run", return_value=_Res()):
        return _probe_ffmpeg_version()


def _resolve_gpu_case(
    use_gpu: bool | None,
    vendor: str | None,
    codec: str | None,
    available: Sequence[str],
) -> dict[str, Any]:
    with patch(
        "allaganeye.system_info.probe_gpu_vendors", return_value=list(available)
    ):
        try:
            u, v, av = _resolve_gpu_mode_with_probe(
                use_gpu, vendor, codec, show=False, verbose=False
            )
            return {"ok": True, "use_gpu": u, "vendor": v, "available": av}
        except ConfigValidationError:
            return {"ok": False, "error_kind": "ConfigValidation"}


def _estimate_case(size: int, bounds: Sequence[MatchBoundary], duration: float) -> int:
    class _Stat:
        st_size = size

    with patch.object(Path, "stat", return_value=_Stat()):
        return _estimate_output_size(Path("/oracle_work/v.mp4"), list(bounds), duration)


def generate_split_helpers_3_2e1a() -> dict[str, Any]:
    """Generate deterministic golden cases for PR 3-2e1a."""
    b_mixed = [
        _b(0.0, 400.0, "fl_match"),
        _b(500.0, 900.0),
        _b(1200.0, 1600.0, pm=True),
    ]
    b_gap = [_b(0.0, 400.0), _b(699.0, 900.0), _b(1200.0, 1500.0), _b(2000.5, 2400.0)]
    valid_region = {
        "x": 0.1,
        "y": 0.0,
        "w": 0.76,
        "h": 0.042,
        "confidence": 0.9,
        "source": "band",
    }
    region_cases: list[Any] = [
        None,
        "garbage",
        {"segments": []},
        {
            "coarse": {**valid_region, "source": "fallback"},
            "segments": [],
            "fallback_reason": None,
        },
        {"coarse": valid_region, "segments": [], "fallback_reason": None},
        {
            "coarse": {**valid_region, "source": "fallback"},
            "segments": [],
            "fallback_reason": "no_anchor",
        },
        {
            "coarse": {**valid_region, "x": "oops"},
            "segments": [],
            "fallback_reason": None,
        },
        {
            "coarse": {**valid_region, "x": True},
            "segments": [],
            "fallback_reason": None,
        },
        {
            "coarse": {**valid_region, "source": "\x1b[31mevil\x1b[0m"},
            "segments": [],
            "fallback_reason": "\x1b]0;pwn\x07",
        },
        {
            "coarse": {**valid_region, "source": "s" * 50},
            "segments": [],
            "fallback_reason": "r" * 40,
        },
    ]
    ffmpeg_lines = [
        "ffmpeg version 8.1-full_build-www.gyan.dev Copyright (c) 2000-2026",
        "ffmpeg version n7.1 Copyright (c) 2000-2026",
        "ffmpeg version v6.1.2-extra Copyright",
        "ffmpeg version 4.4.2-0ubuntu0.22.04.1 Copyright",
        "ffmpeg version git-2023-01-01-abcdef Copyright",
        "not ffmpeg output",
        "",
    ]
    return {
        "schema_version": 1,
        "domain": "split_helpers_3_2e1a",
        "auto_sample_interval": [
            {"duration": d, "configured": c, "expected": _auto_sample_interval(d, c)}
            for d, c in [
                (3599, 1.0),
                (3600, 1.0),
                (3601, 1.0),
                (7200, 1.0),
                (7201, 1.0),
                (10000, 0.5),
                (10000, 2.0),
            ]
        ],
        "find_gaps": {
            "boundaries": b_gap,
            "min_gap": 300.0,
            "expected": _find_gaps(b_gap, 2500.0, min_gap=300.0),
        },
        "partition_post_match": {
            "input": b_mixed,
            "active": _partition_post_match(b_mixed)[0],
            "post_match": _partition_post_match(b_mixed)[1],
        },
        "format_eta": [
            {"seconds": s, "expected": _format_eta(s)}
            for s in [0, 45.9, 60, 200, 3599, 3600, 3660, 7325]
        ],
        "format_bytes": [
            {"n": n, "expected": _format_bytes(n)}
            for n in [
                0,
                512,
                1024,
                1_048_575,
                1_048_576,
                1_073_741_823,
                1_073_741_824,
                48_533_130_444,
            ]
        ],
        "estimate_output_size": [
            {
                "size": 1_000_000,
                "boundaries": [_b(0, 500)],
                "duration": 1000.0,
                "expected": _estimate_case(1_000_000, [_b(0, 500)], 1000.0),
            },
            {
                "size": 1_000_000,
                "boundaries": [_b(0, 300), _b(500, 700)],
                "duration": 1000.0,
                "expected": _estimate_case(
                    1_000_000, [_b(0, 300), _b(500, 700)], 1000.0
                ),
            },
            {
                "size": 1_000_000,
                "boundaries": [_b(0, 500)],
                "duration": 0.0,
                "expected": _estimate_case(1_000_000, [_b(0, 500)], 0.0),
            },
        ],
        "format_region_token": [
            {"input": c, "expected": _format_region_token(c)} for c in region_cases
        ],
        "parse_ffmpeg_version": [
            {"line": ln, "expected": _fake_ffmpeg_stdout(ln)} for ln in ffmpeg_lines
        ],
        "resolve_gpu_mode": [
            {
                "use_gpu": u,
                "vendor": v,
                "codec": c,
                "available": list(av),
                "expected": _resolve_gpu_case(u, v, c, av),
            }
            for u, v, c, av in [
                (True, None, "av1", ["nvidia"]),
                (False, None, "h264", ["nvidia"]),
                (None, None, "h264", ["nvidia"]),
                (None, None, "HEVC", ["nvidia"]),
                (None, None, "av1", ["nvidia"]),
                (None, None, "vp9", ["nvidia"]),
                (None, None, "mpeg2video", ["nvidia"]),
                (None, None, None, ["nvidia"]),
                (None, None, "av1", ["intel", "amd", "nvidia"]),
                (None, None, "av1", ["intel", "amd"]),
                (None, None, "av1", ["intel"]),
                (None, None, "av1", []),
                (None, "amd", "av1", ["nvidia", "amd"]),
                (None, "nvidia", "av1", ["amd"]),
                (None, "bogus", "av1", ["nvidia"]),
            ]
        ],
    }
