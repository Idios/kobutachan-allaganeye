"""Layer 1 Golden Fixture generator for PR 3-5b (`highlights::{scoring, selection}`)."""

from __future__ import annotations

from typing import Any

from allaganeye.export.clips import plan_highlight_clips
from allaganeye.highlights.scoring import (
    DEFAULT_WINDOW_SECONDS,
    ScoringEvent,
    ScoringWeights,
    score_events,
    score_streak,
    group_streaks,
    to_highlights,
)
from allaganeye.highlights.selection import (
    highlight_payloads,
    highlights_from_events,
    rank_clips,
    sanitize_highlights,
)


def generate_highlights_3_5b() -> dict[str, Any]:
    raw_events: list[dict[str, Any]] = [
        {"signal_id": "ko_indicator", "timestamp": 10.0, "end": 11.5, "match_index": 1},
        {
            "signal_id": "assist_indicator",
            "timestamp": 14.0,
            "end": 15.5,
            "match_index": 1,
        },
        {"signal_id": "ko_indicator", "timestamp": 18.0, "end": 19.5, "match_index": 1},
        {
            "signal_id": "future_signal",
            "timestamp": 19.0,
            "end": 20.0,
            "match_index": 1,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 100.0,
            "end": 101.5,
            "match_index": 1.0,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 102.0,
            "end": 103.5,
            "match_index": 2.0,
        },
        {
            "signal_id": "assist_indicator",
            "timestamp": 300.0,
            "end": 301.0,
            "match_index": None,
        },
    ]

    payloads_default = highlight_payloads(
        raw_events, window_seconds=DEFAULT_WINDOW_SECONDS
    )
    payloads_tight = highlight_payloads(raw_events, window_seconds=3.0)

    # Extreme weight overflow-free normalization cases
    [one_ko] = group_streaks([ScoringEvent(kind="ko", start=1.0, end=2.5)])
    [two_ko] = group_streaks(
        [
            ScoringEvent(kind="ko", start=1.0, end=2.5),
            ScoringEvent(kind="ko", start=2.0, end=3.5),
        ]
    )
    extreme_w = ScoringWeights(ko=1e308, saturation=1e308)
    extreme_scores = {
        "one_ko_1e308": score_streak(one_ko, weights=extreme_w),
        "two_ko_1e308": score_streak(two_ko, weights=extreme_w),
        "one_ko_default": score_streak(one_ko),
        "one_ko_absent_assist_1e308": score_streak(
            one_ko, weights=ScoringWeights(assist=1e308)
        ),
    }

    # Sanitizer cases
    raw_hl_dirty: list[Any] = [
        {
            "index": 1,
            "match_index": 1.0,
            "start": 10,
            "end": 19.5,
            "score": 0.725,
            "event_positions": [1.0, 2, 3],
            "signal_ids": ["ko_indicator", "assist_indicator"],
            "extra_field": "dropped",
        },
        {
            "index": 2,
            "match_index": None,
            "start": 300,
            "end": 301,
            "score": 0.2,
            "event_positions": [7],
            "signal_ids": ["assist_indicator"],
        },
        {
            "index": 0,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko"],
        },
        {
            "index": 3,
            "match_index": 1,
            "start": 5,
            "end": 2,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko"],
        },
        {
            "index": 4,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 1.2,
            "event_positions": [1],
            "signal_ids": ["ko"],
        },
        {
            "index": 5,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [99],
            "signal_ids": ["ko"],
        },
        {
            "index": 6,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [1, 1],
            "signal_ids": ["ko"],
        },
        {
            "index": 7,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": [""],
        },
    ]
    sanitized = sanitize_highlights(raw_hl_dirty, raw_events)

    # Full pipeline: highlights_from_events -> plan_highlight_clips -> rank_clips
    matches = [
        {"index": 1, "start_time": 0.0, "end_time": 120.0},
        {"index": 2, "start_time": 100.0, "end_time": 200.0},
    ]
    hls = highlights_from_events(raw_events)
    plan = plan_highlight_clips(raw_events, matches, hls, pre=5.0, post=5.0)
    ranked_all = rank_clips(plan, hls)
    ranked_top2 = rank_clips(plan, hls, top=2)

    def _clips_wire(p: Any) -> list[dict[str, Any]]:
        return [
            {
                "index": c.index,
                "match_index": c.match_index,
                "start": c.start,
                "end": c.end,
                "event_indexes": list(c.event_indexes),
                "signal_ids": list(c.signal_ids),
                "score": c.score,
                "rank": c.rank,
            }
            for c in p.clips
        ]

    # Direct ScoringEvent ranking
    direct_hls = [
        h.to_payload()
        for h in to_highlights(
            score_events(
                [
                    ScoringEvent(kind="assist", start=10.0, end=11.5),
                    ScoringEvent(kind="ko", start=30.0, end=31.5),
                    ScoringEvent(kind="ko", start=41.0, end=42.5),
                ]
            )
        )
    ]

    return {
        "schema_version": 1,
        "domain": "highlights_3_5b",
        "events": raw_events,
        "matches": matches,
        "payloads_default": payloads_default,
        "payloads_tight": payloads_tight,
        "extreme_scores": extreme_scores,
        "raw_highlights_dirty": raw_hl_dirty,
        "sanitized_highlights": sanitized,
        "ranked_all": _clips_wire(ranked_all),
        "ranked_top2": _clips_wire(ranked_top2),
        "direct_highlights": direct_hls,
    }
