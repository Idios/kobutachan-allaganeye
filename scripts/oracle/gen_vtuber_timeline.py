"""Layer 1 Golden Fixture generator for PR 3-3c1 (pure `video::vtuber_timeline` V2-V3)."""

from __future__ import annotations

from typing import Any

from allaganeye.video.capture_region import ScorebarLocalization
from allaganeye.video.vtuber_timeline import (
    GapProbe,
    TimelineProbe,
    _band_slice,
    _blackout_runs,
    _boundary_blackout_runs,
    _evidence_flags,
    _has_peek_boundary_blackout,
    _snap_end,
    _snap_start,
    _snap_window_needs_extension,
    _tolerant_runs,
    adjudicate_gap,
    segment_timeline,
    snap_segment_edges,
)


def _gp(
    t: float, present: bool, mad: float | None = 3.0, b: float | None = 100.0
) -> GapProbe:
    return GapProbe(t=t, present=present, band_mad=mad, band_b=b)


def generate_vtuber_timeline_3_3c1() -> dict[str, Any]:
    # 1. _band_slice interior and clamped
    a_mid = ScorebarLocalization(
        x_left=600, x_right=1300, y_top=20, y_bottom=65, confidence=0.8
    )
    a_edge = ScorebarLocalization(
        x_left=0, x_right=1919, y_top=3, y_bottom=1075, confidence=0.7
    )
    band_slices = {
        "mid": list(_band_slice(a_mid)),
        "edge": list(_band_slice(a_edge)),
    }

    # 2. segment_timeline: two matches (sparse Onsal bridge + short lobby rejected + UNKNOWN ignored)
    tl_probes: list[TimelineProbe] = []
    for i in range(60):
        t = float(i * 10)
        if 2 <= i <= 22:
            # Sparse Onsal hits every 4th probe -> bridged by window=9, quorum=2
            present = (i % 4) == 2
            mad: float | None = 2.5 if present else 2.0
        elif 26 <= i <= 29:
            # Short lobby burst (30s < 120s) + frozen hit
            present = True
            mad = 0.5 if i == 27 else 2.0
        elif 35 <= i <= 52:
            present = i != 42
            mad = None if i == 42 else 3.0
        else:
            present = False
            mad = 1.0
        tl_probes.append(TimelineProbe(t=t, present=present, band_mad=mad))
    segs = segment_timeline(tl_probes, min_match_duration=120.0)

    # 3. _boundary_blackout_runs & _snap_window_needs_extension
    # Short 2-probe flicker surrounded by evidence (filtered), long 5-probe run surrounded by evidence (kept),
    # and UNKNOWN splitting two 2-probe blackout runs.
    bbr_probes = [
        _gp(0.0, True, 3.0, 100.0),
        _gp(1.0, False, 0.5, 5.0),
        _gp(2.0, False, 0.5, 5.0),
        _gp(5.0, True, 3.0, 100.0),  # before=1s<=5, after=3s<=10 -> flicker rejected
        _gp(20.0, True, 3.0, 100.0),
        _gp(21.0, False, 0.5, 5.0),
        _gp(22.0, False, 0.5, 5.0),
        _gp(23.0, False, 0.5, 5.0),
        _gp(24.0, False, 0.5, 5.0),
        _gp(25.0, False, 0.5, 5.0),  # 5 probes > 4 -> bypasses guard -> kept
        _gp(26.0, True, 3.0, 100.0),
        _gp(40.0, False, 0.5, 5.0),
        _gp(41.0, False, None, None),  # UNKNOWN splits run
        _gp(42.0, False, 0.5, 5.0),
        _gp(50.0, True, 3.0, 100.0),
    ]
    bbr_raw = [list(r) for r in _blackout_runs(bbr_probes, 30.0)]
    bbr_ev = _evidence_flags(bbr_probes)
    bbr_filtered = [list(r) for r in _boundary_blackout_runs(bbr_probes)]
    ext_trunc = list(_snap_window_needs_extension(bbr_probes))

    # 4. _tolerant_runs
    tol_flags = [True] + [False] * 10 + [True] + [False] * 11 + [True, False, True]
    tol_out = [list(r) for r in _tolerant_runs(tol_flags, tol=10)]

    # 5. _snap_end (normal + Bug C rescue + sparse non-rescue)
    se_normal = [_gp(float(t), t <= 105) for t in range(90, 160)]
    # Bug C: lo=200, hi=260 (mid=230, rescue_threshold=140); leading ends at 120 (<140),
    # later run at 185..187 has 3 real evidences -> rescued to 187.0
    se_rescue = [
        _gp(float(t), (110 <= t <= 120) or (185 <= t <= 187)) for t in range(110, 260)
    ]
    # Sparse follow-up: 2 real evidences spanning 12 probes -> NOT rescued (remains 120.0)
    se_sparse = [
        _gp(float(t), (110 <= t <= 120) or (t in (185, 195))) for t in range(110, 260)
    ]

    # 6. _snap_start (P1 in-range blackout, P2 ext_hi blackout, P3 trailing evidence)
    ss_p1 = [
        _gp(float(t), t >= 180, 3.0, 5.0 if t in (150, 151, 170, 171) else 100.0)
        for t in range(100, 210)
    ]
    ss_p2 = [
        _gp(float(t), t >= 205, 3.0, 5.0 if t in (192, 193, 200, 201) else 100.0)
        for t in range(100, 220)
    ]
    ss_p3 = [_gp(float(t), t >= 165, 3.0, 100.0) for t in range(100, 200)]

    # 7. snap_segment_edges (normal + ext_hi + crossing fallback)
    sse_probes = [
        _gp(float(t), (t <= 105) or (t >= 185), 3.0, 5.0 if t in (175, 176) else 100.0)
        for t in range(90, 200)
    ]
    sse_cross = [_gp(float(t), True, 3.0, 100.0) for t in range(100, 110)]

    # 8. _has_peek_boundary_blackout & adjudicate_gap
    peek_1 = [
        _gp(float(t), False, 3.0, 5.0 if t == 10 else 100.0) for t in range(0, 30)
    ]
    peek_2 = [
        _gp(float(t), False, 3.0, 5.0 if t in (10, 11) else 100.0) for t in range(0, 30)
    ]
    peek_flicker = [
        _gp(float(t), t not in (10, 11), 3.0, 5.0 if t in (10, 11) else 100.0)
        for t in range(0, 30)
    ]

    adj_merge = [
        _gp(float(t), t % 5 == 0, 3.0, 100.0) for t in range(0, 20)
    ]  # rate 0.20 >= 0.15
    adj_low_rate = [
        _gp(float(t), t == 0, 3.0, 100.0) for t in range(0, 20)
    ]  # rate 0.05 < 0.15
    adj_frozen = [
        _gp(float(t), True, 0.5 if 5 <= t < 15 else 3.0, 100.0) for t in range(0, 20)
    ]
    adj_flicker_merge = [
        _gp(float(t), t not in (10, 11), 3.0, 5.0 if t in (10, 11) else 100.0)
        for t in range(0, 20)
    ]
    adj_boundary_blackout = [
        _gp(float(t), False, 3.0, 5.0 if t == 10 else 100.0) for t in range(0, 20)
    ]
    adj_unknown = [_gp(float(t), False, None, None) for t in range(0, 5)]

    return {
        "schema_version": 1,
        "domain": "vtuber_timeline_3_3c1",
        "band_slices": band_slices,
        "segment_timeline": segs,
        "blackout_runs": bbr_raw,
        "evidence_flags": bbr_ev,
        "boundary_blackout_runs": bbr_filtered,
        "snap_window_ext": ext_trunc,
        "tolerant_runs": tol_out,
        "snap_end": {
            "normal": _snap_end(se_normal, 100.0, 160.0),
            "rescue": _snap_end(se_rescue, 200.0, 260.0),
            "sparse": _snap_end(se_sparse, 200.0, 260.0),
        },
        "snap_start": {
            "p1": _snap_start(ss_p1, 100.0, 180.0),
            "p2": _snap_start(ss_p2, 100.0, 180.0, ext_hi=215.0),
            "p3": _snap_start(ss_p3, 100.0, 180.0),
        },
        "snap_segment_edges": {
            "normal": list(snap_segment_edges(100.0, 180.0, sse_probes, ext_hi=200.0)),
            "cross": list(snap_segment_edges(105.0, 105.0, sse_cross)),
        },
        "peek": {
            "one_probe": _has_peek_boundary_blackout(peek_1),
            "two_probe": _has_peek_boundary_blackout(peek_2),
            "flicker": _has_peek_boundary_blackout(peek_flicker),
        },
        "adjudicate_gap": {
            "merge": adjudicate_gap(adj_merge),
            "low_rate": adjudicate_gap(adj_low_rate),
            "frozen": adjudicate_gap(adj_frozen),
            "flicker_merge": adjudicate_gap(adj_flicker_merge),
            "boundary_blackout": adjudicate_gap(adj_boundary_blackout),
            "all_unknown": adjudicate_gap(adj_unknown),
        },
    }
