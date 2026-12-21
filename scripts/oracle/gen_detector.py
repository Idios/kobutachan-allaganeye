"""Layer 1 Golden Fixture generator for PR 3-2d (detector full pipeline)."""

from __future__ import annotations

import io
from collections.abc import Sequence
from pathlib import Path
from typing import Any
from unittest.mock import MagicMock, patch

from allaganeye.video.detector import (
    DetectionStats,
    MatchBoundary,
    _FRAME_SIZE,
    _decode_chunk_cpu,
    _flag_post_match_trailing,
    _refine_blackout_regions,
    _scan_cpu,
)


def _cap_cpu_cmd(spec: tuple[float, float, float, int, int]) -> dict[str, Any]:
    start, end, interval, fps_num, fps_den = spec
    grid = [start, start + interval]
    proc = MagicMock(stdout=io.BytesIO(bytes(_FRAME_SIZE * len(grid))), returncode=0)
    proc.wait.return_value = 0
    with (
        patch("allaganeye.video.detector.find_ffmpeg", return_value="ffmpeg"),
        patch("allaganeye.video.detector.subprocess.Popen") as mock_popen,
    ):
        mock_popen.return_value.__enter__.return_value = proc
        _decode_chunk_cpu(
            Path("test.mp4"),
            grid,
            start,
            end,
            interval,
            source_fps_num=fps_num,
            source_fps_den=fps_den,
        )
    assert mock_popen.call_args is not None and proc.wait.call_args is not None
    return {
        "chunk_start": start,
        "chunk_end": end,
        "sample_interval": interval,
        "fps_num": fps_num,
        "fps_den": fps_den,
        "args": mock_popen.call_args.args[0][1:],
        "deadline": proc.wait.call_args.kwargs["timeout"],
    }


def _cap_cpu_plan(duration: float, interval: float, cpu_count: int) -> dict[str, Any]:
    chunks: list[dict[str, Any]] = []

    def _fake_decode(
        _vp: Path, ts: list[float], cs: float, ce: float, _si: float, **kw: Any
    ) -> dict[float, float]:
        chunks.append(
            {
                "chunk_start": cs,
                "chunk_end": ce,
                "chunk_timestamps": list(ts),
                "is_tail": bool(kw["is_tail_chunk"]),
            }
        )
        return dict.fromkeys(ts, 100.0)

    with (
        patch("allaganeye.video.detector.os.cpu_count", return_value=cpu_count),
        patch("allaganeye.video.detector._decode_chunk_cpu", side_effect=_fake_decode),
    ):
        _scan_cpu(Path("test.mp4"), duration, interval, 15.0, workers=1)
    chunks.sort(key=lambda c: (c["chunk_start"], c["chunk_end"]))
    return {
        "duration": duration,
        "sample_interval": interval,
        "cpu_count": cpu_count,
        "chunks": chunks,
    }


def _cap_refine(
    name: str,
    regions: list[tuple[float, float]],
    duration: float,
    dark_windows: list[tuple[float, float]],
) -> dict[str, Any]:
    probed: list[float] = []

    def _fake_probe(_vp: Path, t: float, _region: Any = None) -> float:
        probed.append(t)
        return 5.0 if any(lo <= t <= hi for lo, hi in dark_windows) else 100.0

    with patch(
        "allaganeye.video.detector._probe_single_frame", side_effect=_fake_probe
    ):
        refined = _refine_blackout_regions(
            Path("test.mp4"), regions, 15.0, duration, workers=1
        )
    probed.sort()
    return {
        "name": name,
        "regions": [list(r) for r in regions],
        "duration": duration,
        "dark_windows": [list(w) for w in dark_windows],
        "probed_timestamps": probed,
        "refined_regions": [list(r) for r in refined],
    }


def _cap_trailing(
    name: str,
    segs: Sequence[MatchBoundary],
    duration: float,
    min_match: float,
    probe_map: Sequence[bool | None],
) -> dict[str, Any]:
    pts: list[float] = []
    idx = 0

    def _fake_hi(_vp: Path, t: float) -> bytes:
        pts.append(t)
        return b""

    def _fake_v2(_raw: bytes | None) -> bool | None:
        nonlocal idx
        val = probe_map[idx]
        idx += 1
        return val

    stats: DetectionStats = {}
    segs_copy: list[MatchBoundary] = [
        {"start": s["start"], "end": s["end"], "type": s["type"]} for s in segs
    ]
    with (
        patch("allaganeye.video.detector._probe_frame_rgb_hires", side_effect=_fake_hi),
        patch("allaganeye.video.detector._has_scorebar_v2", side_effect=_fake_v2),
    ):
        out = _flag_post_match_trailing(
            segs_copy, Path("test.mp4"), duration, stats, min_match_duration=min_match
        )
    return {
        "name": name,
        "segments": [dict(s) for s in segs],
        "duration": duration,
        "min_match_duration": min_match,
        "probe_replies": list(probe_map),
        "probe_points": pts,
        "out_segments": [dict(s) for s in out],
        "filter_drops": dict(stats.get("filter_drops", {})),
    }


def generate_detector_3_2d1() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2d1."""
    cmd_specs = [
        (0.0, 10.0, 1.0, 60, 1),
        (3.0, 13.0, 1.0, 60, 1),
        (10.0, 20.0, 1.0, 60, 1),
        (10.0, 200.0, 3.0, 60000, 1001),
        (12.0, 22.0, 2.5, 30, 1),
        (5.0, 160.0, 1.0, 24, 1),
    ]
    plan_specs = [
        (10.0, 1.0, 4),
        (10.0, 3.0, 8),
        (48.0, 3.0, 16),
        (60.0, 2.5, 8),
        (5.0, 3.0, 8),
        (100.0, 1.0, 64),
    ]
    refine_specs = [
        ("start_clamped", [(1.0, 3.0)], 20.0, [(0.5, 3.25)]),
        (
            "overlapping",
            [(10.0, 12.0), (15.0, 17.0)],
            30.0,
            [(10.0, 12.0), (15.0, 17.5)],
        ),
        ("fractional", [(10.3333, 12.6667)], 30.0, [(10.0, 12.75)]),
        ("end_clamped", [(96.0, 99.0)], 100.0, [(96.0, 99.5)]),
    ]
    s_fl: MatchBoundary = {"start": 0.0, "end": 600.0, "type": "fl_match"}
    s_unk_mid: MatchBoundary = {"start": 0.0, "end": 600.0, "type": "unknown"}
    s_unk_end: MatchBoundary = {"start": 605.0, "end": 1200.0, "type": "unknown"}
    trailing_cases = [
        _cap_trailing("sole_segment_kept", [s_unk_end], 1200.0, 300.0, []),
        _cap_trailing(
            "fl_match_last_kept",
            [s_unk_mid, {"start": 605.0, "end": 1200.0, "type": "fl_match"}],
            1200.0,
            300.0,
            [],
        ),
        _cap_trailing(
            "not_at_end_kept",
            [s_fl, {"start": 605.0, "end": 1198.0, "type": "unknown"}],
            1200.0,
            300.0,
            [],
        ),
        _cap_trailing(
            "all_false_flagged", [s_fl, s_unk_end], 1200.0, 300.0, [False] * 5
        ),
        _cap_trailing("hit_true_kept", [s_fl, s_unk_end], 1200.0, 300.0, [False, True]),
        _cap_trailing(
            "probe_none_kept", [s_fl, s_unk_end], 1200.0, 300.0, [False, None]
        ),
        _cap_trailing(
            "exact_min_window_backoff",
            [s_fl, {"start": 600.0, "end": 900.0, "type": "unknown"}],
            900.0,
            300.0,
            [False] * 5,
        ),
        _cap_trailing(
            "tiny_trailing_no_probe",
            [s_fl, {"start": 999.0, "end": 1000.0, "type": "unknown"}],
            1000.0,
            300.0,
            [],
        ),
    ]
    return {
        "schema_version": 1,
        "domain": "detector_3_2d1",
        "cpu_chunk_cmd_cases": [_cap_cpu_cmd(s) for s in cmd_specs],
        "cpu_chunk_plan_cases": [_cap_cpu_plan(d, iv, c) for d, iv, c in plan_specs],
        "refine_probe_cases": [_cap_refine(*s) for s in refine_specs],
        "trailing_flag_cases": trailing_cases,
    }
