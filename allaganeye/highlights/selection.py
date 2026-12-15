"""L7: スコア駆動のハイライト選択 (#135)。

設計の正: `docs/superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md`

この module は **純関数だけ**で、metadata の読み書きや ffmpeg は行わない。

- `highlights_from_events` / `highlight_payloads`: `events[]` から L6 のハイライト列を作る
- `sanitize_highlights` / `load_highlights`: 手編集・旧 writer の `highlights[]` を検証する
- `rank_clips`: 計画済みのクリップをスコア降順に並べ替え、上位 N 件に絞る
"""

from __future__ import annotations

import math
from dataclasses import replace
from typing import Any
from collections.abc import Sequence

from allaganeye.export.clips import Clip, ClipPlan
from allaganeye.highlights.scoring import (
    DEFAULT_WINDOW_SECONDS,
    Highlight,
    score_events,
    scoring_events_from_metadata,
    to_highlights,
)

__all__ = [
    "highlight_payloads",
    "highlights_from_events",
    "load_highlights",
    "rank_clips",
    "sanitize_highlights",
]


def highlights_from_events(
    events: Sequence[Any],
    *,
    window_seconds: float = DEFAULT_WINDOW_SECONDS,
) -> tuple[Highlight, ...]:
    """`events[]` からスコア順のハイライト列を作る。

    `events[]` は metadata の wire 形 (dict の配列)。未知の `signal_id` は
    `scoring_events_from_metadata` が捨てる。
    """
    scoring_events = scoring_events_from_metadata(events)
    scored = score_events(scoring_events, window_seconds=window_seconds)
    return to_highlights(scored)


def highlight_payloads(
    events: Sequence[Any],
    *,
    window_seconds: float = DEFAULT_WINDOW_SECONDS,
) -> list[dict[str, Any]]:
    """`highlights[]` の wire 形を返す (metadata write-back 用)。"""
    return [
        highlight.to_payload()
        for highlight in highlights_from_events(events, window_seconds=window_seconds)
    ]


def _finite_number(
    value: object,
    *,
    minimum: float | None = None,
    maximum: float | None = None,
) -> float | None:
    """有限実数なら float を返す (bool / NaN / Infinity / 範囲外は None)。"""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = float(value)
    except (OverflowError, ValueError):
        return None
    if not math.isfinite(number):
        return None
    if minimum is not None and number < minimum:
        return None
    if maximum is not None and number > maximum:
        return None
    return number


def _int_at_least(value: object, minimum: int) -> int | None:
    """整数値の数値なら int を返す (`1.0` も受ける。bool / 非整数は None)。"""
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        number = value
    elif isinstance(value, float):
        if not math.isfinite(value) or not value.is_integer():
            return None
        number = int(value)
    else:
        return None
    return number if number >= minimum else None


def sanitize_highlights(
    value: object,
    events: Sequence[Any] | None = None,
) -> list[dict[str, Any]]:
    """`highlights[]` の preserve sanitizer (#135)。

    壊れた entry をそのまま write すると GUI の zod が metadata.json 全体を
    拒否するため、schema の required を満たす entry だけを既知フィールドへ
    正規化して返す。未知フィールドは落とす (NaN の混入経路を閉じるため)。

    `events` を渡したときは `event_positions` がその範囲内かを検査する
    (`split --from-metadata` の preserve 経路)。
    """
    if not isinstance(value, list):
        return []

    event_count = len(events) if isinstance(events, (list, tuple)) else None
    kept: list[dict[str, Any]] = []

    for entry in value:
        if not isinstance(entry, dict):
            continue
        index = _int_at_least(entry.get("index"), 1)
        if index is None:
            continue

        raw_match_index = entry.get("match_index")
        if raw_match_index is None:
            match_index: int | None = None
        else:
            match_index = _int_at_least(raw_match_index, 1)
            if match_index is None:
                continue

        start = _finite_number(entry.get("start"), minimum=0)
        end = _finite_number(entry.get("end"), minimum=0)
        score = _finite_number(entry.get("score"), minimum=0, maximum=1)
        if start is None or end is None or score is None or end < start:
            continue

        raw_positions = entry.get("event_positions")
        if not isinstance(raw_positions, list) or not raw_positions:
            continue
        positions: list[int] = []
        positions_ok = True
        for raw_position in raw_positions:
            position = _int_at_least(raw_position, 1)
            if position is None:
                positions_ok = False
                break
            positions.append(position)
        if not positions_ok:
            continue
        if len(set(positions)) != len(positions):
            continue
        if event_count is not None and any(p > event_count for p in positions):
            continue

        raw_signals = entry.get("signal_ids")
        if not isinstance(raw_signals, list):
            continue
        signals = [s for s in raw_signals if isinstance(s, str) and s]
        if len(signals) != len(raw_signals):
            continue

        kept.append(
            {
                "index": index,
                "match_index": match_index,
                "start": round(start, 2),
                "end": round(end, 2),
                "score": score,
                "event_positions": positions,
                "signal_ids": signals,
            }
        )

    return kept


def load_highlights(
    payload: dict[str, Any],
    events: Sequence[Any] | None = None,
) -> tuple[Highlight, ...] | None:
    """metadata の `highlights[]` を読む。無い / 全部壊れているなら None。"""
    raw = payload.get("highlights")
    if not isinstance(raw, list):
        return None
    sanitized = sanitize_highlights(raw, events)
    if not sanitized:
        return None
    return tuple(
        Highlight(
            index=entry["index"],
            match_index=entry["match_index"],
            start=entry["start"],
            end=entry["end"],
            score=entry["score"],
            event_positions=tuple(entry["event_positions"]),
            signal_ids=tuple(entry["signal_ids"]),
        )
        for entry in sanitized
    )


def rank_clips(
    plan: ClipPlan,
    highlights: Sequence[Highlight],
    *,
    top: int | None = None,
) -> ClipPlan:
    """クリップをスコア降順に並べ替え、1 から振り直す。

    クリップのスコアは、そのクリップに含まれるイベントを持つハイライトの
    **最大スコア**。ハイライトが 1 件も無い場合は全クリップ 0.0 として
    試合・開始時刻順 (実質は現行の発生順) に並ぶ。

    `top` を渡すと先頭 N 件だけ残す (N >= 1)。近接束ねで N 件未満になる
    ことがある。
    """
    if top is not None and top < 1:
        raise ValueError("top must be >= 1")

    best_by_position: dict[int, float] = {}
    for highlight in highlights:
        for position in highlight.event_positions:
            previous = best_by_position.get(position)
            if previous is None or highlight.score > previous:
                best_by_position[position] = highlight.score

    scored: list[tuple[Clip, float]] = []
    for clip in plan.clips:
        score = max(
            (best_by_position.get(position, 0.0) for position in clip.event_indexes),
            default=0.0,
        )
        scored.append((clip, score))

    scored.sort(
        key=lambda item: (
            -item[1],
            item[0].match_index,
            item[0].start,
            item[0].end,
            item[0].index,
        )
    )
    if top is not None:
        scored = scored[:top]

    clips = tuple(
        replace(clip, index=rank, rank=rank, score=score)
        for rank, (clip, score) in enumerate(scored, start=1)
    )
    return ClipPlan(
        clips=clips,
        outside_events=plan.outside_events,
        # ae-eval6 N5: 手動範囲の包絡から外れて書かれないイベントは
        # 「クリップを共有している」件数に含めない (plan_highlight_clips の
        # 集計と同じ定義)。
        merged_events=sum(
            max(0, len(clip.event_indexes) - len(clip.excluded_events) - 1)
            for clip in clips
        ),
    )
