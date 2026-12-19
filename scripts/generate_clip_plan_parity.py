"""GUI と CLI のクリップ計画パリティフィクスチャを生成する。

- `tests/fixtures/clip_plan_parity.json`: rank 計画 (`load_highlights` /
  `highlights_from_events` → `plan_highlight_clips(top=...)` → `rank_clips`) の期待値
- `tests/fixtures/clip_normal_plan_parity.json`: 通常計画 (`plan_clips`) の期待値
  (丸め・手動範囲・不正入力を含む N20 / 設計監査の層間一致)

手書きの期待値が実装とずれるのを防ぐ (ae-eval5 differential-06)。
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from allaganeye.export.clips import plan_clips, plan_highlight_clips
from allaganeye.highlights.selection import (
    highlights_from_events,
    load_highlights,
    rank_clips,
)

FIXTURE_PATH = (
    Path(__file__).resolve().parent.parent
    / "tests"
    / "fixtures"
    / "clip_plan_parity.json"
)
NORMAL_FIXTURE_PATH = (
    Path(__file__).resolve().parent.parent
    / "tests"
    / "fixtures"
    / "clip_normal_plan_parity.json"
)


def _event(
    timestamp: float,
    end: float | None = None,
    *,
    signal_id: Any = "ko_indicator",
    match_index: Any = 1,
    **extra: Any,
) -> dict[str, Any]:
    return {
        "signal_id": signal_id,
        "timestamp": timestamp,
        "end": timestamp + 1.0 if end is None else end,
        "score": 0.9,
        "evidence": {"samples": 15},
        "match_index": match_index,
        **extra,
    }


def _highlight(
    index: int,
    score: float,
    event_positions: list[int],
    *,
    match_index: int | None = 1,
    signal_ids: list[str] | None = None,
) -> dict[str, Any]:
    return {
        "index": index,
        "match_index": match_index,
        "start": 0.0,
        "end": 1.0,
        "score": score,
        "event_positions": event_positions,
        "signal_ids": ["ko_indicator"] if signal_ids is None else signal_ids,
    }


def _scenarios() -> list[dict[str, Any]]:
    base_matches = [
        {"index": 1, "start_time": 100, "end_time": 400},
        {"index": 2, "start_time": 500, "end_time": 900},
    ]
    base_events = [
        _event(200, 201),
        _event(203, 204),
        _event(350, 351, signal_id="assist_indicator"),
        _event(
            345,
            346,
            signal_id="assist_indicator",
            clip_start=340,
            clip_end=346,
        ),
        _event(700, 701, match_index=2),
        _event(720, 721, signal_id="assist_indicator", match_index=2),
        _event(830, 831, match_index=2),
        _event(
            850,
            851,
            signal_id="assist_indicator",
            match_index=2,
            clip_start=840,
            clip_end=842,
        ),
        _event(800, 801, signal_id="unknown_signal", match_index=2),
        _event(950, 951, signal_id="assist_indicator", match_index=2),
        _event(
            735,
            736,
            signal_id="assist_indicator",
            match_index=2,
            clip_start=730,
            clip_end=734,
        ),
    ]
    base_highlights = [
        _highlight(1, 0.95, [1, 2]),
        _highlight(2, 0.9, [4]),
        _highlight(3, 0.8, [3]),
        _highlight(4, 0.7, [5, 6, 11]),
        _highlight(5, 0.6, [8]),
        _highlight(6, 0.65, [7]),
        _highlight(7, 0.5, [10]),
        _highlight(8, 0.1, [999]),
    ]
    base = {
        "name": "base",
        "matches": base_matches,
        "events": base_events,
        "highlights": base_highlights,
        "cases": [
            {"name": "default", "pre": 10, "post": 10, "top": None},
            {"name": "short_top3", "pre": 3, "post": 3, "top": 3},
            {"name": "top2_default", "pre": 10, "post": 10, "top": 2},
            {"name": "top10_short", "pre": 3, "post": 3, "top": 10},
        ],
    }

    containment = {
        "name": "containment",
        "matches": [{"index": 1, "start_time": 0, "end_time": 600}],
        "events": [
            _event(100, 101),
            _event(112, 113, clip_start=105, clip_end=108),
            _event(96, 97, clip_start=77.2, clip_end=82.6),
            _event(150, 151),
        ],
        "highlights": [
            _highlight(1, 0.9, [1]),
            _highlight(2, 0.5, [2]),
            _highlight(3, 0.8, [3]),
            _highlight(4, 0.4, [4]),
        ],
        "cases": [
            {"name": "containment_default", "pre": 10, "post": 10, "top": None},
            {"name": "containment_tail", "pre": 0, "post": 30, "top": 4},
        ],
    }

    non_adjacent = {
        "name": "non_adjacent",
        "matches": [{"index": 1, "start_time": 0, "end_time": 600}],
        "events": [
            _event(200, 201),
            _event(250, 251, clip_start=195, clip_end=198),
            _event(215, 216.5),
        ],
        "highlights": [
            _highlight(1, 0.9, [1]),
            _highlight(2, 0.8, [2]),
            _highlight(3, 0.7, [3]),
        ],
        "cases": [
            {"name": "non_adjacent_default", "pre": 10, "post": 10, "top": None},
            {"name": "non_adjacent_top2", "pre": 10, "post": 10, "top": 2},
        ],
    }

    excluded = {
        "name": "excluded",
        "matches": [{"index": 1, "start_time": 0, "end_time": 1200}],
        "events": [
            _event(842.7, 844.1, clip_start=832.7, clip_end=838.1),
            _event(834.7, 836.1, signal_id="assist_indicator"),
            _event(847.2, 848.3),
        ],
        "highlights": [
            _highlight(
                1, 0.9, [1, 2, 3], signal_ids=["assist_indicator", "ko_indicator"]
            ),
        ],
        "cases": [
            {"name": "excluded_default", "pre": 10, "post": 10, "top": None},
        ],
    }

    nested_manual = {
        "name": "nested_manual",
        "matches": [{"index": 1, "start_time": 0, "end_time": 600}],
        "events": [
            _event(200, 201, clip_start=120, clip_end=300),
            _event(210, 211, clip_start=130, clip_end=280),
            _event(220, 221, clip_start=131, clip_end=230),
        ],
        "highlights": [
            _highlight(1, 0.9, [1]),
            _highlight(2, 0.8, [2]),
            _highlight(3, 0.7, [3]),
        ],
        "cases": [
            {"name": "nested_default", "pre": 10, "post": 10, "top": None},
        ],
    }

    tie_top = {
        "name": "tie_top",
        "matches": [{"index": 1, "start_time": 0, "end_time": 944.066667}],
        "events": [
            _event(10, 10),
            _event(25, 25),
            _event(18, 18, clip_start=18, clip_end=19),
        ],
        "highlights": [
            _highlight(1, 0.5, [1]),
            _highlight(2, 0.5, [2]),
            _highlight(3, 0.5, [3]),
        ],
        "cases": [
            {"name": "tie_top3", "pre": 10, "post": 20, "top": 3},
            {"name": "tie_all", "pre": 10, "post": 20, "top": None},
        ],
    }

    fallback_share = {
        "name": "fallback_share",
        "matches": [{"index": 1, "start_time": 0, "end_time": 944.066667}],
        "events": [
            _event(100, 100),
            _event(104, 104),
            _event(108, 108, signal_id="assist_indicator"),
            _event(112, 112, signal_id="assist_indicator"),
            _event(116, 116, signal_id="assist_indicator"),
            _event(119, 119, signal_id="assist_indicator"),
            _event(122, 122, signal_id="assist_indicator"),
            _event(300, 300),
            _event(303, 303),
            _event(306, 306),
            _event(308.9, 308.9),
        ],
        # 全件不正: CLI は highlights_from_events にフォールバックする。
        "highlights": [
            {
                "index": 1,
                "match_index": 1,
                "start": 0.0,
                "end": 1.0,
                "score": 0.5,
                "event_positions": [99],
                "signal_ids": ["ko_indicator"],
            }
        ],
        "cases": [
            {"name": "fallback_top1", "pre": 10, "post": 10, "top": 1},
            {"name": "fallback_all", "pre": 10, "post": 10, "top": None},
        ],
    }

    invalid_subset = {
        "name": "invalid_subset",
        "matches": [{"index": 1, "start_time": 0, "end_time": 600}],
        "events": [
            _event(200, 201),
            _event(300, 301),
            _event(400, 401),
        ],
        "highlights": [
            {
                "index": 1,
                "match_index": 1,
                "start": 0.0,
                "end": 1.0,
                "score": 0.9,
                "event_positions": [1, 4],
                "signal_ids": ["ko_indicator"],
            },
            _highlight(2, 0.5, [2]),
        ],
        "cases": [
            {"name": "invalid_subset_top2", "pre": 10, "post": 10, "top": 2},
        ],
    }

    n17_normal = {
        "name": "manual_outside_match",
        "matches": [{"index": 1, "start_time": 100, "end_time": 400}],
        "events": [
            _event(200, 201, clip_start=1000, clip_end=1100),
            _event(210, 211),
        ],
        "highlights": [_highlight(1, 0.9, [1, 2])],
        "cases": [
            {"name": "manual_outside_match_rank", "pre": 10, "post": 10, "top": None},
        ],
    }

    malformed_events = {
        "name": "malformed_events",
        "matches": [{"index": 1, "start_time": 0, "end_time": 600}],
        "events": [
            _event(100, 101),
            {
                "signal_id": "ko_indicator",
                "timestamp": 200,
                "match_index": 1,
                "score": 0.9,
            },
            _event(300, 301, match_index=1.5),
            {**_event(400, 401), "signal_id": ""},
            {
                "signal_id": "ko_indicator",
                "timestamp": 250,
                "end": None,
                "match_index": 1,
                "score": 0.9,
            },
            _event(265, 266, signal_id=123),
        ],
        "highlights": [
            _highlight(1, 0.9, [1]),
            _highlight(2, 0.8, [2]),
            _highlight(3, 0.7, [3]),
            _highlight(4, 0.6, [4]),
            _highlight(5, 0.55, [5]),
            _highlight(6, 0.5, [6]),
            {
                # match_index キー欠損は Python / GUI とも null として受理する。
                "index": 7,
                "start": 0.0,
                "end": 1.0,
                "score": 0.45,
                "event_positions": [1],
                "signal_ids": ["ko_indicator"],
            },
        ],
        "cases": [
            {"name": "malformed_default", "pre": 10, "post": 10, "top": None},
        ],
    }

    sandwich = {
        "name": "sandwich",
        "matches": [{"index": 1, "start_time": 0.0, "end_time": 600.0}],
        "events": [
            _event(79.2, 86.5),
            _event(
                108.1,
                109.6,
                signal_id="assist_indicator",
                clip_start=108.1,
                clip_end=109.6,
            ),
            _event(118.6, 120.0),
        ],
        "highlights": [
            _highlight(1, 0.4, [1]),
            _highlight(2, 0.3, [2]),
            _highlight(3, 0.25, [3]),
        ],
        "cases": [
            {"name": "sandwich_0_45", "pre": 0, "post": 45, "top": None},
        ],
    }

    zero_width_equal = {
        "name": "zero_width_equal",
        "matches": [{"index": 1, "start_time": 0.0, "end_time": 300.0}],
        "events": [_event(100.0, 100.0), _event(100.0, 100.0)],
        "highlights": [_highlight(1, 0.9, [1]), _highlight(2, 0.5, [2])],
        "cases": [
            {"name": "zero_width_equal_default", "pre": 10, "post": 10, "top": None},
        ],
    }

    return [
        base,
        containment,
        non_adjacent,
        excluded,
        nested_manual,
        tie_top,
        fallback_share,
        invalid_subset,
        n17_normal,
        malformed_events,
        sandwich,
        zero_width_equal,
    ]


def _normal_scenarios() -> list[dict[str, Any]]:
    rounding = {
        "name": "rounding",
        "matches": [{"index": 1, "start_time": 0, "end_time": 1000}],
        "events": [
            _event(100.125, 100.126),
            _event(200.115, 200.125),
            _event(
                300.125,
                300.126,
                clip_start=300.125,
                clip_end=300.126,
            ),
            _event(400.004, 400.0139),
            _event(
                500.115,
                500.126,
                clip_start=500.115,
                clip_end=500.125,
            ),
        ],
        "cases": [
            {"name": "zero_margins", "pre": 0, "post": 0, "gap": 0},
            {"name": "half_centisecond", "pre": 0.005, "post": 0.005, "gap": 0},
            {"name": "default", "pre": 10, "post": 10, "gap": 0},
        ],
    }

    bundling = {
        "name": "bundling",
        "matches": [
            {"index": 1, "start_time": 100, "end_time": 400},
            {"index": 2, "start_time": 500, "end_time": 900},
        ],
        "events": [
            _event(200, 201),
            _event(222.004, 223),
            _event(350, 351, signal_id="assist_indicator"),
            _event(700, 701, match_index=2),
            _event(720, 721, match_index=2),
        ],
        "cases": [
            {"name": "overlap_margin", "pre": 10, "post": 10, "gap": 0},
            {"name": "gap_extended", "pre": 3, "post": 3, "gap": 30},
            {"name": "fractional", "pre": 0.3, "post": 0.3, "gap": 0.2},
        ],
    }

    manual_mixed = {
        "name": "manual_mixed",
        "matches": [{"index": 1, "start_time": 100, "end_time": 400}],
        "events": [
            _event(200, 201, clip_start=150.125, clip_end=160.135),
            _event(205, 206),
            _event(320, 321, clip_start=399.995, clip_end=420),
            _event(330, 331, clip_start=400, clip_end=410),
            _event(340, 341, clip_start=100.005, clip_end=100.015),
            _event(350, 351, clip_start=300, clip_end=300),
        ],
        "cases": [
            {"name": "default", "pre": 10, "post": 10, "gap": 5},
        ],
    }

    invalid_inputs = {
        "name": "invalid_inputs",
        "matches": [
            {"index": 1, "start_time": 0, "end_time": 600},
            {"index": 1.5, "start_time": 0, "end_time": 600},
            {"index": True, "start_time": 0, "end_time": 600},
            {"index": 2, "start_time": 600, "end_time": 600},
            {"index": 3.0, "start_time": 700, "end_time": 800},
        ],
        "events": [
            _event(100, 101),
            {
                "signal_id": "ko_indicator",
                "timestamp": 200,
                "match_index": 1,
                "score": 0.9,
            },
            _event(300, 301, match_index=1.5),
            {**_event(400, 401), "signal_id": ""},
            {**_event(450, 451), "timestamp": "bad"},
            {**_event(500, 501), "match_index": None},
            _event(200, 201, match_index=2),
            _event(750, 751, match_index=3),
            {**_event(250, 251), "end": None},
            {**_event(265, 266), "signal_id": 123},
            {**_event(280, 281), "timestamp": "200"},
        ],
        "cases": [
            {"name": "default", "pre": 10, "post": 10, "gap": 0},
        ],
    }

    return [rounding, bundling, manual_mixed, invalid_inputs]


def _expected_for(
    events: list[dict[str, Any]],
    matches: list[dict[str, Any]],
    highlights: list[dict[str, Any]] | None,
    *,
    pre: float,
    post: float,
    top: int | None,
) -> list[dict[str, Any]]:
    if highlights is None:
        resolved = None
    else:
        resolved = load_highlights({"highlights": highlights}, events)
    if resolved is None:
        resolved = highlights_from_events(events)
    plan = plan_highlight_clips(
        events,
        matches,
        resolved,
        pre=pre,
        post=post,
        top=top,
    )
    ranked = rank_clips(plan, resolved)
    return [
        {
            "match_index": clip.match_index,
            "start": clip.start,
            "end": clip.end,
            "event_indexes": list(clip.event_indexes),
            "signal_ids": list(clip.signal_ids),
            "score": clip.score,
            "rank": clip.rank,
            "excluded_events": [
                {"position": position, "timestamp": timestamp}
                for position, timestamp in clip.excluded_events
            ],
        }
        for clip in ranked.clips
    ]


def build_fixture() -> dict[str, Any]:
    scenarios = _scenarios()
    for scenario in scenarios:
        scenarios_cases = []
        for case in scenario["cases"]:
            scenarios_cases.append(
                {
                    **case,
                    "expected": _expected_for(
                        scenario["events"],
                        scenario["matches"],
                        scenario["highlights"],
                        pre=case["pre"],
                        post=case["post"],
                        top=case["top"],
                    ),
                }
            )
        scenario["cases"] = scenarios_cases
    return {"version": 2, "scenarios": scenarios}


def _expected_normal_for(
    events: list[dict[str, Any]],
    matches: list[dict[str, Any]],
    *,
    pre: float,
    post: float,
    gap: float,
) -> list[dict[str, Any]]:
    plan = plan_clips(events, matches, pre=pre, post=post, gap=gap)
    out: list[dict[str, Any]] = []
    for clip in plan.clips:
        for position in clip.event_indexes:
            out.append(
                {
                    "position": position,
                    "start": clip.start,
                    "end": clip.end,
                    "bundled": len(clip.event_indexes),
                }
            )
    out.sort(key=lambda item: item["position"])
    return out


def build_normal_fixture() -> dict[str, Any]:
    scenarios = _normal_scenarios()
    for scenario in scenarios:
        cases = []
        for case in scenario["cases"]:
            cases.append(
                {
                    **case,
                    "expected": _expected_normal_for(
                        scenario["events"],
                        scenario["matches"],
                        pre=case["pre"],
                        post=case["post"],
                        gap=case["gap"],
                    ),
                }
            )
        scenario["cases"] = cases
    return {"version": 1, "scenarios": scenarios}


def main() -> None:
    fixture = build_fixture()
    FIXTURE_PATH.write_text(
        json.dumps(fixture, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {FIXTURE_PATH}")
    normal = build_normal_fixture()
    NORMAL_FIXTURE_PATH.write_text(
        json.dumps(normal, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {NORMAL_FIXTURE_PATH}")


if __name__ == "__main__":
    main()
