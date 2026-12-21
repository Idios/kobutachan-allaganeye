"""Layer 1 Golden Fixture generator for PR 3-2b1 (pure detector algorithms)."""

from __future__ import annotations

import io
from typing import Any

import numpy as np

from allaganeye.exceptions import VideoProcessingError
from allaganeye.video.capture_region import FULL_FRAME, CaptureRegion
from allaganeye.video.detector import (
    _FRAME_SIZE,
    _TRANSITION_THRESHOLD,
    DetectionStats,
    _borderline_pseudo_regions,
    _expand_regions_with_transitions,
    _filter_and_extract_segments,
    _generate_timestamps,
    _group_blackout_regions,
    _infer_segment_type,
    _merge_regions,
    _padded_end,
    _padded_start,
    _resolve_fps_rational,
    _sample_chunk_frames,
)


def _sample_case(
    name: str,
    fills: list[int],
    timestamps: list[float],
    fps_num: int,
    fps_den: int,
    expected_frames: int,
    is_tail: bool,
    region: CaptureRegion,
) -> dict[str, Any]:
    buf = b"".join(np.full(_FRAME_SIZE, v, dtype=np.uint8).tobytes() for v in fills)
    base: dict[str, Any] = {
        "name": name,
        "fills": fills,
        "timestamps": timestamps,
        "fps_num": fps_num,
        "fps_den": fps_den,
        "expected_frames": expected_frames,
        "is_tail": is_tail,
        "region": region.to_dict(),
    }
    try:
        res = _sample_chunk_frames(
            io.BytesIO(buf),
            0.0,
            timestamps,
            fps_num,
            fps_den,
            expected_frames,
            is_tail,
            region=region,
        )
        base["ok"] = [[t, b] for t, b in sorted(res.items())]
        base["error_contains"] = None
    except VideoProcessingError as exc:
        base["ok"] = None
        base["error_contains"] = str(exc)[:30]
    return base


def generate_detector_alg_3_2b1() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2b1."""
    fps_cases = []
    for n, d, src in [
        (60, 1, None),
        (60000, 1001, 59.94),
        (0, 0, 29.97),
        (None, None, 29.97002997002997),
        (None, None, 59.94005994005994),
        (None, None, 23.976023976023978),
        (None, None, 60.0),
        (None, None, 119.88011988011988),
        (None, None, None),
    ]:
        try:
            rn, rd = _resolve_fps_rational(n, d, src)
            fps_cases.append({"n": n, "d": d, "src": src, "ok": [rn, rd], "err": False})
        except VideoProcessingError:
            fps_cases.append({"n": n, "d": d, "src": src, "ok": None, "err": True})

    ts_cases = []
    for dur, iv in [(10.0, 3.0), (0.0, 1.0), (6.0, 2.0), (5.0, 0.0)]:
        try:
            ts_cases.append(
                {
                    "dur": dur,
                    "iv": iv,
                    "ok": _generate_timestamps(dur, iv),
                    "err": False,
                }
            )
        except ValueError:
            ts_cases.append({"dur": dur, "iv": iv, "ok": None, "err": True})

    group_inputs = [
        ([], 1.0),
        ([5.0], 1.0),
        ([1.0, 2.0, 4.0, 10.0, 11.0], 1.0),
        ([0.0, 6.0, 12.1], 3.0),
    ]
    merge_inputs = [
        ([], 1.0),
        ([(10.0, 15.0), (1.0, 5.0), (6.0, 8.0), (30.0, 32.0)], 1.0),
        ([(0.0, 4.0), (10.0, 12.0), (16.0, 18.0)], 3.0),
    ]
    all_res = {0.0: 80.0, 2.0: 40.0, 4.0: 10.0, 6.0: 30.0, 8.0: 55.0, 10.0: 70.0}
    exp_in = [[(4.0, 4.0)], [(4.0, 4.0), (10.0, 10.0)]]
    expand_cases = [
        {
            "regions": [[a, b] for a, b in regs],
            "samples": [[t, b] for t, b in sorted(all_res.items())],
            "iv": 2.0,
            "thr": _TRANSITION_THRESHOLD,
            "expected": [
                [a, b]
                for a, b in _expand_regions_with_transitions(
                    regs, all_res, 2.0, _TRANSITION_THRESHOLD
                )
            ],
        }
        for regs in exp_in
    ]

    bl_normal = {1.0: 14.9, 5.0: 15.0, 10.0: 54.9, 15.0: 55.0}
    bl_cap = {float(i * 4): 30.0 for i in range(10)}
    borderline_cases = [
        {
            "name": "normal",
            "samples": [[t, b] for t, b in sorted(bl_normal.items())],
            "thr": 15.0,
            "dur": 20.0,
            "expected": [
                [a, b] for a, b in _borderline_pseudo_regions(bl_normal, 15.0, 20.0)
            ],
        },
        {
            "name": "span_cap",
            "samples": [[t, b] for t, b in sorted(bl_cap.items())],
            "thr": 15.0,
            "dur": 12.0,
            "expected": [
                [a, b] for a, b in _borderline_pseudo_regions(bl_cap, 15.0, 12.0)
            ],
        },
    ]

    classes = ["match_boundary", "in_match", "non_fl", "unknown"]
    infer_cases = [
        {"left": lc, "right": rc, "expected": _infer_segment_type(lc, rc)}
        for lc in classes
        for rc in classes
    ]

    filter_specs: list[
        tuple[str, list[tuple[float, float]], float, float, float, list[str] | None]
    ] = [
        ("empty_short", [], 100.0, 300.0, 3.0, None),
        ("empty_long", [], 500.0, 300.0, 3.0, None),
        ("all_short_blackouts", [(10.0, 12.0), (50.0, 51.5)], 500.0, 300.0, 3.0, None),
        (
            "two_blackouts_plain",
            [(400.0, 410.0), (800.0, 812.0)],
            1300.0,
            300.0,
            3.0,
            None,
        ),
        (
            "three_blackouts_classified",
            [(100.0, 108.0), (500.0, 510.0), (950.0, 954.0)],
            1400.0,
            300.0,
            3.0,
            ["match_boundary", "in_match", "non_fl"],
        ),
        ("starts_at_zero", [(0.0, 10.0), (450.0, 460.0)], 900.0, 300.0, 3.0, None),
    ]
    filter_cases = []
    for name, regs, dur, min_m, min_b, cls in filter_specs:
        st: DetectionStats = {}
        segs = _filter_and_extract_segments(
            regs, dur, min_m, min_b, classifications=cls, stats=st
        )
        filter_cases.append(
            {
                "name": name,
                "regions": [[a, b] for a, b in regs],
                "dur": dur,
                "min_match": min_m,
                "min_blackout": min_b,
                "cls": cls,
                "expected": segs,
                "stats": st,
            }
        )

    sample_cases = [
        _sample_case("full_ok", [10, 120], [0.0, 1.0], 60, 1, 2, False, FULL_FRAME),
        _sample_case(
            "inset_ok",
            [50, 200],
            [0.0, 1.0],
            60,
            1,
            2,
            False,
            CaptureRegion(0.1, 0.2, 0.5, 0.5, 1.0, "band"),
        ),
        _sample_case(
            "vfr_tail_ok", [10], [0.0, 1.0, 2.0, 3.0, 4.0], 1, 1, 5, True, FULL_FRAME
        ),
        _sample_case(
            "vfr_non_tail_err",
            [10],
            [0.0, 1.0, 2.0, 3.0, 4.0],
            1,
            1,
            5,
            False,
            FULL_FRAME,
        ),
    ]

    return {
        "schema_version": 1,
        "domain": "detector_alg_3_2b1",
        "fps_rational_cases": fps_cases,
        "generate_timestamps_cases": ts_cases,
        "group_regions_cases": [
            {
                "times": ts,
                "iv": iv,
                "expected": [[a, b] for a, b in _group_blackout_regions(ts, iv)],
            }
            for ts, iv in group_inputs
        ],
        "merge_regions_cases": [
            {
                "regions": [[a, b] for a, b in regs],
                "iv": iv,
                "expected": [[a, b] for a, b in _merge_regions(regs, iv)],
            }
            for regs, iv in merge_inputs
        ],
        "expand_transitions_cases": expand_cases,
        "borderline_cases": borderline_cases,
        "padding_cases": [
            {
                "region": [a, b],
                "padded_end": _padded_end((a, b)),
                "padded_start": _padded_start((a, b)),
            }
            for a, b in [(10.0, 14.0), (10.0, 20.0), (5.0, 5.0)]
        ],
        "infer_segment_type_cases": infer_cases,
        "filter_extract_cases": filter_cases,
        "sample_chunk_cases": sample_cases,
    }
