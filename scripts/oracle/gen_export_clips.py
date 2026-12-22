"""Layer 1 Golden Fixture generator for PR 3-5a (`export::clips`)."""

from __future__ import annotations

from types import SimpleNamespace
from typing import Any

from allaganeye.export.clips import (
    ClipPlan,
    clip_type_label,
    filter_clips,
    plan_clips,
    plan_highlight_clips,
)


def _ev(
    ts: float,
    *,
    end: float | None = None,
    sig: str = "ko_indicator",
    mi: int | float | None = 1,
    cs: float | None = None,
    ce: float | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "signal_id": sig,
        "timestamp": ts,
        "end": ts + 1.5 if end is None else end,
        "match_index": mi,
    }
    if cs is not None:
        out["clip_start"] = cs
    if ce is not None:
        out["clip_end"] = ce
    return out


def _plan_dict(plan: ClipPlan) -> dict[str, Any]:
    return {
        "outside_events": plan.outside_events,
        "merged_events": plan.merged_events,
        "clips": [
            {
                "index": c.index,
                "match_index": c.match_index,
                "start": c.start,
                "end": c.end,
                "signal_ids": list(c.signal_ids),
                "event_indexes": list(c.event_indexes),
                "type_label": c.type_label,
                "excluded_events": [[p, t] for p, t in c.excluded_events],
            }
            for c in plan.clips
        ],
    }


def generate_export_clips_3_5a() -> dict[str, Any]:
    matches = [
        {"index": 1, "start_time": 100.0, "end_time": 400.0},
        {"index": 2, "start_time": 500.0, "end_time": 800.0},
    ]

    label_cases = [
        {"signal_ids": list(s), "label": clip_type_label(s)}
        for s in [
            ("ko_indicator",),
            ("assist_indicator",),
            ("assist_indicator", "ko_indicator"),
            (),
            ("Booster!!",),
            ("kill_feed/v2",),
            ("___!!!___",),
            ("a" * 40,),
        ]
    ]

    plan_events = [
        _ev(50.0, mi=None),
        _ev(200.0),
        _ev(204.0, sig="assist_indicator"),
        _ev(218.0),
        _ev(260.0, cs=255.0, ce=268.0),
        _ev(700.0, mi=2),
        _ev(702.0, mi=2, cs=900.0, ce=950.0),  # out-of-match manual -> auto fallback
    ]
    normal_plan = plan_clips(plan_events, matches, pre=10.0, post=10.0, gap=0.0)
    filtered_plan = filter_clips(normal_plan, [2, 6])

    hl_matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    hl_events = [
        _ev(79.2, end=86.5),
        _ev(108.1, end=109.6, sig="assist_indicator", cs=108.1, ce=109.6),
        _ev(118.6, end=120.0),
        _ev(200.0, end=201.5, cs=190.0, ce=200.0),
        _ev(206.4, end=207.9),
    ]
    hl_refs = [
        {"event_positions": [1], "score": 0.4},
        {"event_positions": [2], "score": 0.3},
        {"event_positions": [3], "score": 0.25},
        {"event_positions": [4, 5], "score": 0.9},
    ]
    hl_objs = [SimpleNamespace(**h) for h in hl_refs]
    hl_all = plan_highlight_clips(hl_events, hl_matches, hl_objs, pre=0.0, post=45.0)
    hl_top2 = plan_highlight_clips(
        hl_events, hl_matches, hl_objs, pre=0.0, post=45.0, top=2
    )

    return {
        "schema_version": 1,
        "domain": "export_clips_3_5a",
        "clip_type_label": label_cases,
        "normal_plan": {
            "matches": matches,
            "events": plan_events,
            "pre": 10.0,
            "post": 10.0,
            "gap": 0.0,
            "expected": _plan_dict(normal_plan),
            "filtered_indexes": [2, 6],
            "expected_filtered": _plan_dict(filtered_plan),
        },
        "highlight_plan": {
            "matches": hl_matches,
            "events": hl_events,
            "highlights": hl_refs,
            "pre": 0.0,
            "post": 45.0,
            "expected_all": _plan_dict(hl_all),
            "expected_top2": _plan_dict(hl_top2),
        },
    }
