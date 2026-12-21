"""Layer 1 Golden Fixture generator for PR 3-2c2 (scorebar I/O & classification)."""

from __future__ import annotations

from collections.abc import Sequence
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.video.capture_region import ScorebarLocalization
from allaganeye.video.detector import DetectionStats, _SAMPLE_WIDTH, _resolve_workers
from allaganeye.video.probe_state import PresenceState
from allaganeye.video.scorebar import classify_blackout, filter_blackouts_with_scorebar


def _rgb(val: int, height: int = 180) -> bytes:
    return bytes([val]) * (_SAMPLE_WIDTH * height * 3)


def _frames(n: int, *, static: bool) -> list[bytes | None]:
    return [_rgb(50 if static else (i * 10) % 256) for i in range(n)]


def _cap_obs(
    name: str,
    region: tuple[float, float],
    duration: float,
    replies: Sequence[tuple[Sequence[bool | None], bool]],
) -> dict[str, Any]:
    batches: list[list[float]] = []
    idx = 0

    def _ctx(_vp: Path, ts: list[float], _h: int, _w: int | None, **_kw: Any):
        nonlocal idx
        batches.append(list(ts))
        scores, static = replies[idx]
        idx += 1
        return (list(scores), _frames(len(ts), static=static), [None] * len(ts))

    with patch("allaganeye.video.scorebar._probe_scorebar_context", side_effect=_ctx):
        label = classify_blackout(Path("v.mp4"), region, duration, 180, workers=1)
    return {
        "name": name,
        "region": list(region),
        "duration": duration,
        "replies": [{"scores": s, "static": st} for s, st in replies],
        "probed_timestamp_batches": batches,
        "classification": label,
    }


def _cap_loc(
    name: str, region: tuple[float, float], duration: float, replies: list[list[str]]
) -> dict[str, Any]:
    batches: list[list[float]] = []
    idx = 0

    def _ctx(_vp: Path, ts: list[float], _h: int, _w: int | None, **_kw: Any):
        nonlocal idx
        batches.append(list(ts))
        states: list[PresenceState | None] = [PresenceState(s) for s in replies[idx]]
        idx += 1
        return ([None] * len(ts), _frames(len(ts), static=False), states)

    with patch("allaganeye.video.scorebar._probe_scorebar_context", side_effect=_ctx):
        label = classify_blackout(
            Path("v.mp4"), region, duration, 180, workers=1, localize=True
        )
    return {
        "name": name,
        "region": list(region),
        "duration": duration,
        "replies": replies,
        "probed_timestamp_batches": batches,
        "classification": label,
    }


def _cap_filter(
    name: str,
    regions: list[tuple[float, float]],
    duration: float,
    labels: list[str],
    *,
    localize: bool = False,
    anchored: bool = False,
    merge_probes: list[list[Any]] | None = None,
) -> dict[str, Any]:
    anchor = ScorebarLocalization(600, 1300, 0, 45, 1.0) if anchored else None
    probes = merge_probes or []
    batches: list[list[float]] = []
    idx = 0

    def _ctx(_vp: Path, ts: list[float], _h: int, _w: int | None, **_kw: Any):
        nonlocal idx
        batches.append(list(ts))
        vals = probes[idx]
        idx += 1
        if localize:
            st: list[PresenceState | None] = [PresenceState(v) for v in vals]
            return ([None] * len(ts), [None] * len(ts), st)
        return (list(vals), [None] * len(ts), [None] * len(ts))

    stats: DetectionStats = {}
    with (
        patch("allaganeye.video.scorebar.classify_blackout", side_effect=list(labels)),
        patch("allaganeye.video.scorebar._probe_scorebar_context", side_effect=_ctx),
    ):
        out_r, out_c = filter_blackouts_with_scorebar(
            Path("v.mp4"),
            regions,
            duration,
            180,
            workers=1,
            localize=localize,
            anchor=anchor,
            stats=stats,
        )
    return {
        "name": name,
        "regions": [list(r) for r in regions],
        "duration": duration,
        "localize": localize,
        "anchored": anchored,
        "classify_labels": labels,
        "merge_probes": probes,
        "merge_probe_points": batches,
        "out_regions": [list(r) for r in out_r],
        "out_classifications": out_c,
        "stats": stats,
    }


def generate_scorebar_3_2c2() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2c2."""
    worker_cases = []
    for cpu in (None, 4, 16, 64):
        for w in (None, 1, 4, 16, 64):
            with patch("allaganeye.video.detector.os.cpu_count", return_value=cpu):
                worker_cases.append(
                    {"workers": w, "cpu_count": cpu, "expected": _resolve_workers(w)}
                )

    t3, f3, n3 = [True, True, True], [False, False, False], [None, None, None]
    obs_specs = [
        ("short_in_match_dynamic", (100.0, 102.0), 200.0, [(t3, False), (t3, False)]),
        (
            "short_in_match_static_post_override",
            (100.0, 102.0),
            200.0,
            [(t3, False), (t3, True)],
        ),
        (
            "short_in_match_static_pre_override",
            (100.0, 102.0),
            200.0,
            [(t3, True), (t3, False)],
        ),
        (
            "long_in_match_static_not_overridden",
            (100.0, 103.5),
            200.0,
            [(t3, True), (t3, True)],
        ),
        ("match_boundary_start", (100.0, 105.0), 200.0, [(f3, False), (t3, False)]),
        (
            "match_boundary_end",
            (100.0, 105.0),
            200.0,
            [([True, True, False], False), (f3, False)],
        ),
        ("non_fl_with_reprobe", (100.0, 105.0), 200.0, [(f3, False)] * 4),
        (
            "reprobe_post_recovery",
            (100.0, 105.0),
            200.0,
            [(f3, False)] * 3 + [([True, True, False], False)],
        ),
        (
            "reprobe_pre_recovery",
            (100.0, 105.0),
            200.0,
            [(n3, False), (f3, False), ([True, False, True], False), (n3, False)],
        ),
        (
            "reprobe_unknown_to_non_fl",
            (100.0, 105.0),
            200.0,
            [(n3, False), (n3, False), (f3, False), (f3, False)],
        ),
        ("all_failed_unknown", (100.0, 105.0), 200.0, [(n3, False)] * 4),
        (
            "pre_failed_post_true_unknown",
            (100.0, 105.0),
            200.0,
            [(n3, False), (t3, False)],
        ),
        (
            "region_at_video_start_clamped",
            (1.0, 4.0),
            200.0,
            [([False, False], False), (f3, False), (f3, False)],
        ),
        (
            "region_at_video_end_clamped",
            (95.0, 99.0),
            100.0,
            [(f3, False), ([False], False), (f3, False)],
        ),
    ]
    p3, a3, u3 = ["present"] * 3, ["absent"] * 3, ["unknown"] * 3
    loc_specs = [
        ("loc_in_match", (100.0, 102.0), 200.0, [p3, ["present", "present", "absent"]]),
        (
            "loc_match_boundary_pre",
            (100.0, 105.0),
            200.0,
            [["present", "unknown", "unknown"], a3],
        ),
        (
            "loc_reprobe_rescue",
            (100.0, 105.0),
            200.0,
            [a3, a3, u3, ["present", "present", "absent"]],
        ),
        ("loc_all_unknown", (100.0, 105.0), 200.0, [u3] * 4),
        ("loc_non_fl", (100.0, 105.0), 200.0, [a3] * 4),
    ]
    filter_cases = [
        _cap_filter(
            "obs_mixed",
            [(10.0, 13.49), (20.0, 23.5), (30.0, 36.0), (40.0, 45.0), (50.0, 55.0)],
            200.0,
            ["in_match", "in_match", "in_match", "non_fl", "unknown"],
        ),
        _cap_filter(
            "anchored_localize_rules",
            [(10.0, 18.0), (30.0, 35.0), (50.0, 55.0)],
            200.0,
            ["in_match", "non_fl", "unknown"],
            localize=True,
            anchored=True,
        ),
        _cap_filter(
            "degraded_localize_rules",
            [(10.0, 12.0), (20.0, 28.0), (40.0, 45.0)],
            200.0,
            ["in_match", "in_match", "non_fl"],
            localize=True,
            anchored=False,
        ),
        _cap_filter(
            "merge_one_hour_gap",
            [(100.0, 105.0), (3705.0, 3710.0)],
            7200.0,
            ["match_boundary"] * 2,
            merge_probes=[[False] * 9],
        ),
        _cap_filter(
            "merge_two_hour_gap",
            [(100.0, 105.0), (7305.0, 7310.0)],
            14400.0,
            ["match_boundary"] * 2,
            merge_probes=[[False] * 9],
        ),
        _cap_filter(
            "no_merge_one_true",
            [(100.0, 105.0), (3705.0, 3710.0)],
            7200.0,
            ["match_boundary"] * 2,
            merge_probes=[[False] * 4 + [True] + [False] * 4],
        ),
        _cap_filter(
            "no_merge_one_none",
            [(100.0, 105.0), (3705.0, 3710.0)],
            7200.0,
            ["match_boundary"] * 2,
            merge_probes=[[False, False, None] + [False] * 6],
        ),
        _cap_filter(
            "three_consecutive_match_boundary",
            [(10.0, 15.0), (100.0, 105.0), (200.0, 205.0)],
            500.0,
            ["match_boundary"] * 3,
            merge_probes=[[False] * 9],
        ),
        _cap_filter(
            "localize_merge_all_absent",
            [(10.0, 15.0), (100.0, 105.0)],
            500.0,
            ["match_boundary"] * 2,
            localize=True,
            anchored=True,
            merge_probes=[["absent"] * 9],
        ),
        _cap_filter(
            "localize_no_merge_one_unknown",
            [(10.0, 15.0), (100.0, 105.0)],
            500.0,
            ["match_boundary"] * 2,
            localize=True,
            anchored=True,
            merge_probes=[["absent"] * 8 + ["unknown"]],
        ),
    ]
    return {
        "schema_version": 1,
        "domain": "scorebar_3_2c2",
        "resolve_workers_cases": worker_cases,
        "classify_obs_cases": [_cap_obs(*s) for s in obs_specs],
        "classify_localize_cases": [_cap_loc(*s) for s in loc_specs],
        "filter_and_merge_cases": filter_cases,
    }
