"""L7 のスコア駆動選択 (#135)。

`allaganeye/highlights/selection.py` の純関数だけを検証する (ffmpeg なし)。
"""

from __future__ import annotations

from typing import Any

import pytest

from allaganeye.export.clips import Clip, ClipPlan
from allaganeye.highlights.scoring import Highlight
from allaganeye.highlights.selection import (
    highlight_payloads,
    highlights_from_events,
    load_highlights,
    rank_clips,
    sanitize_highlights,
)


def _events() -> list[dict[str, Any]]:
    return [
        {
            "signal_id": "ko_indicator",
            "timestamp": 200.0,
            "end": 201.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 700.0,
            "end": 701.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 2,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 703.0,
            "end": 704.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 2,
        },
    ]


def _clip(
    index: int,
    match_index: int,
    start: float,
    end: float,
    positions: tuple[int, ...],
) -> Clip:
    return Clip(
        index=index,
        match_index=match_index,
        start=start,
        end=end,
        signal_ids=("ko_indicator",),
        event_indexes=positions,
    )


def _highlight(
    index: int,
    match_index: int | None,
    start: float,
    end: float,
    score: float,
    positions: tuple[int, ...],
) -> Highlight:
    return Highlight(
        index=index,
        match_index=match_index,
        start=start,
        end=end,
        score=score,
        event_positions=positions,
        signal_ids=("ko_indicator",),
    )


def test_highlights_from_events_groups_and_ranks() -> None:
    highlights = highlights_from_events(_events())
    assert len(highlights) == 2
    # 700/703 の 2 連 KO が単独 KO より高い -> index 1 が先頭。
    assert highlights[0].event_positions == (2, 3)
    assert highlights[1].event_positions == (1,)
    assert highlights[0].score > highlights[1].score

    payloads = highlight_payloads(_events())
    assert payloads[0]["index"] == 1
    assert payloads[0]["event_positions"] == [2, 3]
    assert payloads[0]["match_index"] == 2


def test_highlights_from_events_ignores_non_mapping_entries() -> None:
    events: list[Any] = [None, *_events()[:1], "bogus"]
    highlights = highlights_from_events(events)
    assert len(highlights) == 1
    assert highlights[0].event_positions == (2,)


def test_sanitize_highlights_normalizes_and_drops_bad_entries() -> None:
    events = _events()
    raw = [
        {
            "index": 1,
            "match_index": 1.0,
            "start": 200,
            "end": 201.5,
            "score": 0.5,
            "event_positions": [1.0],
            "signal_ids": ["ko_indicator"],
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
            "start": 1,
            "end": 2,
            "score": 1.5,
            "event_positions": [1],
            "signal_ids": ["ko"],
        },
        {
            "index": 4,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [99],
            "signal_ids": ["ko"],
        },
        {
            "index": 5,
            "match_index": 1,
            "start": 1,
            "end": 2,
            "score": 0.5,
            "event_positions": [],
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
        {
            "index": 8,
            "match_index": 1,
            "start": float("nan"),
            "end": 2,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko"],
        },
    ]

    kept = sanitize_highlights(raw, events)
    # 1 番目 (整数値の float / 整数 position / match_index null 許容) だけ残る。
    assert len(kept) == 1
    assert kept[0]["index"] == 1
    assert kept[0]["match_index"] == 1
    assert kept[0]["event_positions"] == [1]
    assert kept[0]["start"] == 200.0


def test_sanitize_highlights_accepts_null_match_index() -> None:
    entry = {
        "index": 1,
        "match_index": None,
        "start": 10,
        "end": 12,
        "score": 0.4,
        "event_positions": [1],
        "signal_ids": ["ko_indicator"],
    }
    assert sanitize_highlights([entry], _events()) == [entry]


def test_load_highlights_absent_or_invalid_is_none() -> None:
    assert load_highlights({}) is None
    assert load_highlights({"highlights": [{"index": 0}]}) is None

    loaded = load_highlights(
        {
            "highlights": [
                {
                    "index": 1,
                    "match_index": 2,
                    "start": 700,
                    "end": 704.5,
                    "score": 0.6,
                    "event_positions": [2, 3],
                    "signal_ids": ["ko_indicator"],
                }
            ]
        },
        _events(),
    )
    assert loaded is not None
    assert loaded[0].event_positions == (2, 3)


def test_rank_clips_orders_and_renumbers() -> None:
    plan = ClipPlan(
        clips=(
            _clip(1, 1, 190.0, 214.5, (1,)),
            _clip(2, 2, 690.0, 711.5, (2, 3)),
        ),
        outside_events=0,
        merged_events=2,
    )
    highlights = (
        _highlight(1, 2, 700.0, 704.5, 0.9, (2, 3)),
        _highlight(2, 1, 200.0, 201.5, 0.3, (1,)),
    )

    ranked = rank_clips(plan, highlights)
    assert [
        (clip.index, clip.start, clip.rank, clip.score) for clip in ranked.clips
    ] == [
        (1, 690.0, 1, 0.9),
        (2, 190.0, 2, 0.3),
    ]
    # 残したクリップ内で数え直す。
    assert ranked.merged_events == 1
    assert ranked.outside_events == 0


def test_rank_clips_top_keeps_only_the_first_n() -> None:
    plan = ClipPlan(
        clips=(
            _clip(1, 1, 190.0, 214.5, (1,)),
            _clip(2, 2, 690.0, 711.5, (2, 3)),
        ),
        outside_events=1,
        merged_events=0,
    )
    highlights = (
        _highlight(1, 2, 700.0, 704.5, 0.9, (2, 3)),
        _highlight(2, 1, 200.0, 201.5, 0.3, (1,)),
    )

    ranked = rank_clips(plan, highlights, top=1)
    assert [(clip.index, clip.start) for clip in ranked.clips] == [(1, 690.0)]
    assert ranked.outside_events == 1


def test_rank_clips_without_highlights_is_chronological() -> None:
    plan = ClipPlan(
        clips=(
            _clip(1, 2, 690.0, 711.5, (2, 3)),
            _clip(2, 1, 190.0, 214.5, (1,)),
        ),
        outside_events=0,
        merged_events=0,
    )
    ranked = rank_clips(plan, ())
    assert [(clip.index, clip.start) for clip in ranked.clips] == [
        (1, 190.0),
        (2, 690.0),
    ]
    assert [clip.score for clip in ranked.clips] == [0.0, 0.0]


def test_rank_clips_rejects_top_zero() -> None:
    plan = ClipPlan(clips=(), outside_events=0, merged_events=0)
    with pytest.raises(ValueError):
        rank_clips(plan, (), top=0)
