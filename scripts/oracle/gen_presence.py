"""Layer 1 Golden Fixture generator for PR 3-3b2 (`video::presence` & offline GT harness)."""

from __future__ import annotations

from typing import Any

from allaganeye.video.presence import (
    PresenceMatch,
    _grid_timestamps,
    refine_boundary,
    segment_presence,
)
from allaganeye.video.probe_state import PresenceSample, PresenceState
from tests.presence_harness import GroundTruthMatch, compare_segments


def generate_presence_3_3b2() -> dict[str, Any]:
    grids = {
        "exact": _grid_timestamps(20.0, 4.0),
        "non_div": _grid_timestamps(10.0, 3.0),
        "short": _grid_timestamps(0.5, 4.0),
        "zero": _grid_timestamps(0.0, 4.0),
    }

    raw_samples = [
        (0.0, PresenceState.ABSENT),
        (10.0, PresenceState.PRESENT),
        (60.0, PresenceState.PRESENT),
        (80.0, PresenceState.ABSENT),
        (100.0, PresenceState.PRESENT),
        (200.0, PresenceState.PRESENT),
        (210.0, PresenceState.UNKNOWN),
        (220.0, PresenceState.PRESENT),
        (240.0, PresenceState.ABSENT),
        (350.0, PresenceState.PRESENT),
        (370.0, PresenceState.PRESENT),
        (380.0, PresenceState.ABSENT),
        (450.0, PresenceState.PRESENT),
        (620.0, PresenceState.PRESENT),
    ]
    samples = [
        PresenceSample(time=t, state=st, confidence=1.0) for t, st in raw_samples
    ]
    seg_out = [
        {"start": m.start, "end": m.end}
        for m in segment_presence(samples, t_gap=30.0, t_min_match=120.0)
    ]

    ref_fwd = refine_boundary(100.0, 104.0, lambda t: t <= 102.3, tol=0.25)
    ref_bwd = refine_boundary(50.0, 46.0, lambda t: t >= 47.7, tol=0.25)

    cmp_res = compare_segments(
        [
            PresenceMatch(50.0, 1056.0),
            PresenceMatch(1257.0, 2176.0),
            PresenceMatch(4000.0, 4500.0),
        ],
        [
            GroundTruthMatch(49.0, 1054.0),
            GroundTruthMatch(1256.0, 2178.0),
            GroundTruthMatch(3000.0, 3500.0),
        ],
        tolerance=5.0,
    )

    return {
        "schema_version": 1,
        "domain": "presence_3_3b2",
        "grids": grids,
        "segment_presence": seg_out,
        "refine_fwd": round(ref_fwd, 12),
        "refine_bwd": round(ref_bwd, 12),
        "compare_segments": {
            "matched": cmp_res.matched,
            "missed": cmp_res.missed,
            "spurious": cmp_res.spurious,
            "max_boundary_error": round(cmp_res.max_boundary_error, 12),
        },
    }
