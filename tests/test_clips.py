"""切り抜きクリップ計画の単体テスト (#135 / #1050 Phase A)。

`allaganeye/export/clips.py` は ffmpeg を呼ばない純関数なので、束ね・クランプ・
既定値の仕様をここで固定する。
"""

from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from allaganeye.export.clips import (
    DEFAULT_GAP_SECONDS,
    DEFAULT_POST_SECONDS,
    DEFAULT_PRE_SECONDS,
    _ClipUnit,
    _split_overlaps,
    clip_type_label,
    filter_clips,
    plan_clips,
    plan_highlight_clips,
)
from allaganeye.highlights.scoring import Highlight
from allaganeye.highlights.selection import (
    highlights_from_events,
    load_highlights,
    rank_clips,
)

MATCHES = [
    {"index": 1, "start_time": 100.0, "end_time": 400.0},
    {"index": 2, "start_time": 500.0, "end_time": 800.0},
]


def _event(
    timestamp: float,
    *,
    end: float | None = None,
    signal_id: str = "ko_indicator",
    match_index: int | None = 1,
) -> dict[str, object]:
    return {
        "signal_id": signal_id,
        "timestamp": timestamp,
        "end": timestamp + 1.5 if end is None else end,
        "score": 0.9,
        "evidence": {"samples": 15},
        "match_index": match_index,
    }


def test_defaults_come_from_the_issue() -> None:
    assert (DEFAULT_PRE_SECONDS, DEFAULT_POST_SECONDS) == (10.0, 10.0)
    # D-B(a): gap は「前後マージンで足りないぶんを足す」ための値なので既定 0。
    # 既定の束ね幅は max(gap, pre + post) = 20 秒のまま変わらない。
    assert DEFAULT_GAP_SECONDS == 0.0


def test_single_event_uses_pre_and_post_margins() -> None:
    plan = plan_clips([_event(200.0)], MATCHES)
    assert len(plan.clips) == 1
    clip = plan.clips[0]
    assert clip.start == pytest.approx(190.0)
    assert clip.end == pytest.approx(211.5)
    assert clip.match_index == 1
    assert clip.signal_ids == ("ko_indicator",)
    assert clip.type_label == "ko"
    assert clip.index == 1


def test_nearby_events_merge_into_one_clip() -> None:
    """`--gap` 以内に始まるイベントは 1 本に束ねる（Q2 B）。"""
    events = [_event(200.0), _event(204.0, signal_id="assist_indicator")]
    plan = plan_clips(events, MATCHES)
    assert len(plan.clips) == 1
    clip = plan.clips[0]
    assert clip.start == pytest.approx(190.0)
    assert clip.end == pytest.approx(215.5)  # 204 + 1.5 + post
    assert clip.signal_ids == ("assist_indicator", "ko_indicator")
    assert clip.type_label == "assist_ko"
    assert plan.merged_events == 1


def test_gap_boundary_is_inclusive() -> None:
    """`timestamp - クリップ終端 == gap` は束ねる（<= 判定）。"""
    events = [_event(200.0, end=200.5), _event(205.5)]
    plan = plan_clips(events, MATCHES, gap=5.0)
    assert len(plan.clips) == 1


def test_events_outside_the_margin_stay_separate() -> None:
    """#1229 review 1-1: 前後マージンを付けた区間が重ならなければ別クリップ。"""
    events = [_event(200.0, end=200.5), _event(230.0)]
    plan = plan_clips(events, MATCHES, gap=5.0)
    assert len(plan.clips) == 2
    assert plan.merged_events == 0
    # 区間は重ならない (重複クリップを作らない)。
    assert plan.clips[0].end < plan.clips[1].start


def test_margin_overlap_merges_even_with_a_small_gap() -> None:
    """#1229 review 1-1: gap を超えていても、margin 込みの区間が重なるなら束ねる。

    既定 (pre=post=10) では、イベント間隔が gap (5s) を超えても 20s 未満なら
    `[start-pre, end+post]` が重なる。分けると同じ見せ場が 2 本になり、
    `--rank --top N` の枠を食う。
    """
    events = [_event(200.0, end=200.5), _event(218.0)]
    plan = plan_clips(events, MATCHES, gap=5.0)
    assert len(plan.clips) == 1
    assert plan.merged_events == 1


def test_clip_windows_never_overlap() -> None:
    """#1229 review 1-1: 計画されたクリップ区間どうしは重ならない。"""
    events = [_event(200.0), _event(230.0), _event(260.0), _event(290.0)]
    plan = plan_clips(events, MATCHES)
    assert len(plan.clips) == 4
    for left, right in zip(plan.clips[:-1], plan.clips[1:], strict=True):
        assert left.end <= right.start


def test_gap_is_configurable() -> None:
    events = [_event(200.0, end=200.5), _event(230.0)]
    assert len(plan_clips(events, MATCHES, gap=5.0).clips) == 2
    assert len(plan_clips(events, MATCHES, gap=40.0).clips) == 1


def test_chained_events_stay_in_one_clip() -> None:
    """畳むたびに終端が伸びるので、間接的な連鎖も 1 本になる。"""
    events = [_event(200.0, end=200.5), _event(205.0), _event(209.0), _event(213.0)]
    plan = plan_clips(events, MATCHES, gap=5.0)
    assert len(plan.clips) == 1
    assert plan.merged_events == 3


def test_events_in_different_matches_never_merge() -> None:
    events = [_event(399.0), _event(500.5, match_index=2)]
    plan = plan_clips(events, MATCHES, gap=600.0)
    assert [clip.match_index for clip in plan.clips] == [1, 2]


def test_range_is_clamped_to_the_match_interval() -> None:
    events = [_event(101.0), _event(399.0)]
    plan = plan_clips(events, MATCHES, pre=10.0, post=10.0, gap=1000.0)
    clip = plan.clips[0]
    assert clip.start == pytest.approx(100.0)
    assert clip.end == pytest.approx(400.0)


def test_events_outside_every_match_are_skipped_and_counted() -> None:
    events = [
        _event(200.0),
        _event(50.0, match_index=None),
        _event(60.0, match_index=9),
    ]
    plan = plan_clips(events, MATCHES)
    assert len(plan.clips) == 1
    assert plan.outside_events == 2


def test_malformed_events_are_skipped() -> None:
    events: list[dict[str, object]] = [
        {"signal_id": "ko_indicator", "timestamp": "x", "end": 1.0, "match_index": 1},
        {"signal_id": "", "timestamp": 1.0, "end": 2.0, "match_index": 1},
        {"timestamp": 1.0, "end": 2.0, "match_index": 1},
        _event(200.0),
    ]
    plan = plan_clips(events, MATCHES)
    assert len(plan.clips) == 1
    assert plan.outside_events == 3


def test_clip_indexes_are_one_based_and_ordered() -> None:
    events = [_event(700.0, match_index=2), _event(200.0), _event(600.0, match_index=2)]
    plan = plan_clips(events, MATCHES)
    assert [clip.index for clip in plan.clips] == [1, 2, 3]
    assert [clip.match_index for clip in plan.clips] == [1, 2, 2]
    assert plan.clips[1].start < plan.clips[2].start


def test_unknown_signal_id_is_still_clipped() -> None:
    """未知 signal_id も落とさない（前方互換）。ラベルはファイル名安全に整形する。"""
    plan = plan_clips([_event(200.0, signal_id="kill_feed/v2")], MATCHES)
    assert len(plan.clips) == 1
    assert plan.clips[0].type_label == "kill_feed_v2"


def test_no_events_yields_an_empty_plan() -> None:
    plan = plan_clips([], MATCHES)
    assert plan.clips == ()
    assert plan.outside_events == 0
    assert plan.merged_events == 0


def test_matches_without_valid_spans_are_ignored() -> None:
    matches = [
        {"index": 1, "start_time": 10.0, "end_time": 5.0},
        {"index": 2},
        {"start_time": 1.0, "end_time": 2.0},
    ]
    plan = plan_clips([_event(200.0)], matches)
    assert plan.clips == ()
    assert plan.outside_events == 1


@pytest.mark.parametrize(
    ("signal_ids", "expected"),
    [
        (("ko_indicator",), "ko"),
        (("assist_indicator",), "assist"),
        (("assist_indicator", "ko_indicator"), "assist_ko"),
        ((), "clip"),
        (("Booster!!",), "booster"),
    ],
)
def test_clip_type_label(signal_ids: tuple[str, ...], expected: str) -> None:
    assert clip_type_label(signal_ids) == expected


def test_clip_start_never_goes_negative() -> None:
    """壊れた metadata (match start < 0) でも負の -ss を作らない。"""
    matches = [{"index": 1, "start_time": -30.0, "end_time": 100.0}]
    plan = plan_clips([_event(0.5, match_index=1)], matches, pre=10.0)
    assert plan.clips[0].start == 0.0


def test_non_finite_event_timestamps_are_skipped() -> None:
    """NaN / inf を ffmpeg の -ss / -to に渡さない (Codex review 2026-11-16)。"""
    events = [
        _event(float("nan")),
        {**_event(200.0), "end": float("inf")},
        _event(250.0),
    ]
    plan = plan_clips(events, MATCHES)
    assert [clip.start for clip in plan.clips] == [240.0]
    assert plan.outside_events == 2


def test_non_finite_match_spans_are_ignored() -> None:
    matches = [{"index": 1, "start_time": 100.0, "end_time": float("nan")}]
    plan = plan_clips([_event(200.0)], matches)
    assert plan.clips == ()
    assert plan.outside_events == 1


def test_non_object_members_are_skipped() -> None:
    """壊れた metadata (`[null]` / 文字列) で AttributeError を投げない。"""
    plan = plan_clips([None, "junk", _event(200.0)], [None, *MATCHES])
    assert len(plan.clips) == 1
    assert plan.outside_events == 2


def test_oversized_integer_timestamps_are_skipped() -> None:
    """JSON の 401 桁整数は float() が OverflowError を投げる (Codex review 2026-11-16)。"""
    huge = 10**400
    events = [
        {**_event(200.0), "timestamp": huge},
        {**_event(200.0), "end": huge},
        _event(250.0),
    ]
    plan = plan_clips(events, MATCHES)
    assert [clip.start for clip in plan.clips] == [240.0]
    assert plan.outside_events == 2


def test_oversized_integer_match_bounds_are_ignored() -> None:
    matches = [{"index": 1, "start_time": 0, "end_time": 10**400}]
    plan = plan_clips([_event(200.0)], matches)
    assert plan.clips == ()
    assert plan.outside_events == 1


# ---------------------------------------------------------------------------
# 選択した 1 件だけ (#1131 Q2 C / --event-index)
# ---------------------------------------------------------------------------


def test_clip_records_one_based_event_indexes() -> None:
    plan = plan_clips(
        [_event(200.0), _event(203.0, signal_id="assist_indicator")], MATCHES
    )
    assert plan.clips[0].event_indexes == (1, 2)
    assert plan.clips[0].signal_ids == ("assist_indicator", "ko_indicator")


def test_event_indexes_keep_original_positions() -> None:
    """試合外 / 壊れたイベントを挟んでも位置は元の `events[]` の並び。"""
    events = [_event(50.0, match_index=None), _event(200.0), None]  # type: ignore[list-item]
    plan = plan_clips(events, MATCHES)
    assert plan.clips[0].event_indexes == (2,)


def test_filter_clips_keeps_only_the_selected_clip() -> None:
    events = [_event(200.0), _event(700.0, match_index=2)]
    plan = plan_clips(events, MATCHES)
    assert [c.index for c in plan.clips] == [1, 2]

    filtered = filter_clips(plan, [2])
    assert len(filtered.clips) == 1
    assert filtered.clips[0].match_index == 2
    # 番号は計画時のまま (振り直さない)。`--name-pattern` の `{idx}` が
    # 別のクリップを指さないようにするため (Codex review 2026-11-16)。
    assert filtered.clips[0].index == 2
    assert filtered.clips[0].event_indexes == (2,)


def test_filter_clips_never_maps_two_selections_to_one_name() -> None:
    """別のイベントを選んだのに同じ `{idx}` にならない (全件 -> 1 件再切り抜き)。"""
    events = [_event(200.0), _event(700.0, match_index=2)]
    plan = plan_clips(events, MATCHES)

    first = filter_clips(plan, [1]).clips[0]
    second = filter_clips(plan, [2]).clips[0]

    assert first.index != second.index
    assert first.index == plan.clips[0].index
    assert second.index == plan.clips[1].index


def test_filter_clips_selects_the_whole_merged_group() -> None:
    """束ねられた仲間のうち 1 件を選ぶと、そのクリップ全体（束ね結果）を返す。"""
    events = [_event(200.0), _event(203.0), _event(700.0, match_index=2)]
    plan = plan_clips(events, MATCHES)
    filtered = filter_clips(plan, [2])
    assert len(filtered.clips) == 1
    assert filtered.clips[0].event_indexes == (1, 2)


def test_filter_clips_with_unknown_index_is_empty() -> None:
    plan = plan_clips([_event(200.0)], MATCHES)
    assert filter_clips(plan, [99]).clips == ()


def test_filter_clips_with_no_selection_keeps_everything() -> None:
    plan = plan_clips([_event(200.0), _event(700.0, match_index=2)], MATCHES)
    assert len(filter_clips(plan, []).clips) == 2


# ---------------------------------------------------------------------------
# イベント単位の範囲上書き (#1139)
# ---------------------------------------------------------------------------


def test_explicit_clip_window_overrides_pre_post() -> None:
    event = {**_event(200.0), "clip_start": 193.0, "clip_end": 205.5}
    plan = plan_clips([event], MATCHES, pre=30, post=30)
    assert len(plan.clips) == 1
    assert (plan.clips[0].start, plan.clips[0].end) == (193.0, 205.5)
    assert plan.clips[0].event_indexes == (1,)


def test_explicit_clip_window_is_clamped_to_the_match() -> None:
    event = {**_event(110.0), "clip_start": 50.0, "clip_end": 120.0}
    plan = plan_clips([event], MATCHES)  # match 1 = 100..400
    assert (plan.clips[0].start, plan.clips[0].end) == (100.0, 120.0)


def test_explicit_clip_window_is_not_merged_with_neighbours() -> None:
    events = [
        {**_event(200.0), "clip_start": 190.0, "clip_end": 210.0},
        _event(201.0, signal_id="assist_indicator"),
    ]
    plan = plan_clips(events, MATCHES)
    windows = [(c.start, c.end, c.event_indexes) for c in plan.clips]
    # 上書き側は単独、もう片方は従来どおり pre/post 付き
    assert (190.0, 210.0, (1,)) in windows
    assert (191.0, 212.5, (2,)) in windows
    assert plan.merged_events == 0


def test_half_specified_clip_window_is_ignored() -> None:
    """`clip_start` だけ / `clip_end` だけは無効 (両方揃って初めて有効)。"""
    for key in ("clip_start", "clip_end"):
        event = {**_event(200.0), key: 190.0}
        plan = plan_clips([event], MATCHES)
        assert (plan.clips[0].start, plan.clips[0].end) == (190.0, 211.5)


def test_invalid_clip_window_is_ignored() -> None:
    """逆転 / 非有限 / 潰れた区間は無視して自動区間に戻す。"""
    for start, end in ((210.0, 200.0), (200.0, 200.0)):
        event = {**_event(200.0), "clip_start": start, "clip_end": end}
        plan = plan_clips([event], MATCHES)
        assert (plan.clips[0].start, plan.clips[0].end) == (190.0, 211.5)


def test_explicit_clip_keeps_plan_order_and_numbering() -> None:
    events = [
        {**_event(700.0, match_index=2), "clip_start": 690.0, "clip_end": 700.0},
        _event(200.0),
    ]
    plan = plan_clips(events, MATCHES)
    assert [c.index for c in plan.clips] == [1, 2]
    assert [c.match_index for c in plan.clips] == [1, 2]
    assert plan.clips[1].event_indexes == (1,)


def test_filter_clips_recounts_merged_events_within_the_selection() -> None:
    """1 本だけ残すと `merged_events` もその 1 本分だけになる (過大報告しない)。"""
    events = [
        _event(200.0),
        _event(203.0),
        _event(206.0),
        _event(700.0, match_index=2),
        _event(703.0, match_index=2),
    ]
    plan = plan_clips(events, MATCHES)
    assert plan.merged_events == 3

    assert filter_clips(plan, [4]).merged_events == 1
    assert filter_clips(plan, [1]).merged_events == 2
    assert filter_clips(plan, [99]).merged_events == 0
    # `outside_events` は選択と無関係なので保持する
    plan_with_outside = plan_clips([*events, _event(50.0, match_index=None)], MATCHES)
    assert filter_clips(plan_with_outside, [1]).outside_events == 1


def test_highlight_clip_parity_fixture_matches_gui_mirror() -> None:
    """GUI (`gui/src/utils/clipWindow.ts`) と共有するフィクスチャの期待値を守る。

    期待値は `scripts/generate_clip_plan_parity.py` が本番経路
    (`load_highlights` / `highlights_from_events` -> `plan_highlight_clips(top=...)`
    -> `rank_clips`) から生成する。GUI の `planRankedHighlightClips` が同じ
    クリップを返すことを確かめる (ae-eval3 M2/M3、ae-eval5 differential-06)。
    """
    fixture_path = Path(__file__).parent / "fixtures" / "clip_plan_parity.json"
    data = json.loads(fixture_path.read_text(encoding="utf-8"))
    for scenario in data["scenarios"]:
        events = scenario["events"]
        matches = scenario["matches"]
        highlights = load_highlights({"highlights": scenario["highlights"]}, events)
        if highlights is None:
            highlights = highlights_from_events(events)
        for case in scenario["cases"]:
            plan = plan_highlight_clips(
                events,
                matches,
                highlights,
                pre=case["pre"],
                post=case["post"],
                top=case["top"],
            )
            ranked = rank_clips(plan, highlights)
            actual = [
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
            assert actual == case["expected"], f"{scenario['name']}/{case['name']}"


def test_normal_plan_parity_fixture_matches_gui_mirror() -> None:
    """通常計画 (`plan_clips`) の丸め・手動範囲・不正入力を GUI と共有する (N20)。"""
    fixture_path = Path(__file__).parent / "fixtures" / "clip_normal_plan_parity.json"
    data = json.loads(fixture_path.read_text(encoding="utf-8"))
    for scenario in data["scenarios"]:
        for case in scenario["cases"]:
            plan = plan_clips(
                scenario["events"],
                scenario["matches"],
                pre=case["pre"],
                post=case["post"],
                gap=case["gap"],
            )
            actual: list[dict[str, Any]] = []
            for clip in plan.clips:
                for position in clip.event_indexes:
                    actual.append(
                        {
                            "position": position,
                            "start": clip.start,
                            "end": clip.end,
                            "bundled": len(clip.event_indexes),
                        }
                    )
            actual.sort(key=lambda item: int(item["position"]))
            assert actual == case["expected"], f"{scenario['name']}/{case['name']}"


def test_rounding_parity_fixture_matches_gui_mirror() -> None:
    """Python の round(..., 2) (偶数丸め) の境界を GUI と共有する。

    Codex review (2026-12-15): `100.125` は Python で 100.12、JS の
    `toFixed(2)` では 100.13 になり、クリップの有無が食い違っていた。
    """
    fixture_path = Path(__file__).parent / "fixtures" / "clip_rounding_parity.json"
    data = json.loads(fixture_path.read_text(encoding="utf-8"))
    for case in data["cases"]:
        plan = plan_highlight_clips(
            data["events"],
            data["matches"],
            (),
            pre=case["pre"],
            post=case["post"],
        )
        ranked = rank_clips(plan, (), top=case["top"])
        actual = [
            {
                "match_index": clip.match_index,
                "start": clip.start,
                "end": clip.end,
                "event_indexes": list(clip.event_indexes),
                "signal_ids": list(clip.signal_ids),
                "score": clip.score,
                "rank": clip.rank,
            }
            for clip in ranked.clips
        ]
        assert actual == case["expected"], case["name"]


def test_rank_groups_a_highlight_even_with_short_margins() -> None:
    """#1229 R3 (D-A(a)): 短い前後秒数でも 1 つの見せ場は 1 本にまとめる。

    旧経路 (`plan_clips`) は pre/post 3 + gap 5 で 2 本に割るため、同じ
    スコアの断片が上位 N を 2 本食う。rank はハイライト単位で 1 本にする。
    """
    events = [_event(200.0), _event(210.0)]
    highlight = SimpleNamespace(event_positions=(1, 2))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=3.0, post=3.0)
    assert len(plan.clips) == 1
    clip = plan.clips[0]
    assert clip.event_indexes == (1, 2)
    assert clip.start == pytest.approx(197.0)  # 200 - 3
    assert clip.end == pytest.approx(214.5)  # 210 + 1.5 + 3

    # 再現条件: 旧経路では 2 本に割れる。
    legacy = plan_clips(events, MATCHES, pre=3.0, post=3.0, gap=5.0)
    assert len(legacy.clips) == 2


def test_rank_uses_manual_range_for_the_whole_highlight() -> None:
    """判断点 1 (a): 手動範囲で場面のクリップを置き換え、残りは含まれる扱い。"""
    explicit = {**_event(200.0), "clip_start": 195.0, "clip_end": 205.0}
    events = [explicit, _event(210.0)]
    highlight = SimpleNamespace(event_positions=(1, 2))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=10.0, post=10.0)
    assert len(plan.clips) == 1
    clip = plan.clips[0]
    assert clip.event_indexes == (1, 2)
    assert clip.start == pytest.approx(195.0)
    assert clip.end == pytest.approx(205.0)


def test_rank_splits_overlapping_clips_at_the_midpoint() -> None:
    """判断点 3 (b): 重なるクリップは重なり部分の中点で分ける。"""
    events = [_event(200.0), _event(215.0)]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert len(plan.clips) == 2
    first, second = plan.clips
    # clip1 = 190..211.5, clip2 = 205..226.5, overlap [205, 211.5] -> mid 208.25
    assert first.start == pytest.approx(190.0)
    assert second.end == pytest.approx(226.5)
    assert first.end == pytest.approx(208.25)
    assert second.start == pytest.approx(208.25)


def test_rank_keeps_nested_manual_ranges_without_losing_video() -> None:
    """ae-eval4 N1: 守る区間が重なる手動範囲は分けずに重なったまま残す。"""
    events = [
        {**_event(200.0), "clip_start": 120.0, "clip_end": 300.0},
        {**_event(210.0), "clip_start": 130.0, "clip_end": 280.0},
        {**_event(220.0), "clip_start": 131.0, "clip_end": 230.0},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
        SimpleNamespace(event_positions=(3,)),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in plan.clips] == [
        (120.0, 300.0),
        (130.0, 280.0),
        (131.0, 230.0),
    ]
    for clip in plan.clips:
        assert clip.start < clip.end


def test_rank_split_preserves_events_when_margins_overlap() -> None:
    """Codex review (2026-12-15): マージンで重なっても各クリップは元のイベントを保つ。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    events = [_event(100.0, end=101.0), _event(140.0, end=141.0)]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
    ]

    plan = plan_highlight_clips(events, matches, highlights, pre=100.0, post=0.0)
    assert [(c.start, c.end, c.event_indexes) for c in plan.clips] == [
        (0.0, 101.0, (1,)),
        (101.0, 141.0, (2,)),
    ]
    assert plan.clips[0].start <= 100.0 and plan.clips[0].end >= 101.0
    assert plan.clips[1].start <= 140.0 and plan.clips[1].end >= 141.0


def test_rank_split_keeps_positive_width_at_overlap_boundaries() -> None:
    """Codex review (2026-12-15): 境界が端に重なっても 0 幅のクリップにしない。"""
    # 重なりの開始 = 左クリップの開始。左クリップのコアは [100, 100] の点だが、
    # 右クリップのコアは 100.02 にあるので 100.01 で分けられる。
    matches = [{"index": 1, "start_time": 100.0, "end_time": 400.0}]
    events = [
        {**_event(100.0), "end": 100.0},
        {**_event(100.02), "end": 100.02},
    ]
    plan = plan_highlight_clips(events, matches, None, pre=0.03, post=0.01)
    assert [(c.start, c.end) for c in plan.clips] == [
        (100.0, 100.01),
        (100.01, 100.03),
    ]

    # 守る区間が端点 105 で重なる (手動範囲 [90,105] とイベント点 105) ので、
    # 正幅を保てる分割境界が無く、分けずに重なったまま残す (N1)。
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    events = [
        {**_event(140.0, end=141.0), "clip_start": 90.0, "clip_end": 105.0},
        {**_event(105.0), "end": 105.0},
    ]
    plan = plan_highlight_clips(events, matches, None, pre=10.0, post=0.0)
    assert [(c.start, c.end) for c in plan.clips] == [
        (90.0, 105.0),
        (95.0, 105.0),
    ]


def test_rank_keeps_identical_centisecond_manual_ranges_separate() -> None:
    """ae-eval4 N1: 同じ 0.01 秒の手動範囲は分けも統合もせず両方残す。"""
    events = [
        {**_event(200.0), "clip_start": 100.001, "clip_end": 100.009},
        {**_event(210.0), "clip_start": 100.002, "clip_end": 100.008},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end, c.event_indexes) for c in plan.clips] == [
        (100.0, 100.01, (1,)),
        (100.0, 100.01, (2,)),
    ]


def test_rank_keeps_overlapping_centisecond_manual_ranges_unsplit() -> None:
    """ae-eval4 N1: 手動範囲同士が重なるなら正幅の分割をせず両方残す。"""
    events = [
        {**_event(200.0), "clip_start": 100.99, "clip_end": 101.01},
        {**_event(210.0), "clip_start": 101.0, "clip_end": 101.02},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in plan.clips] == [
        (100.99, 101.01),
        (101.0, 101.02),
    ]


def test_rank_keeps_same_start_manual_ranges_unsplit() -> None:
    """ae-eval4 N1: 包含する手動範囲も分けずに残す。"""
    events = [
        {**_event(200.0), "clip_start": 100.0, "clip_end": 100.01},
        {**_event(210.0), "clip_start": 100.0, "clip_end": 100.02},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in plan.clips] == [
        (100.0, 100.01),
        (100.0, 100.02),
    ]


def test_rank_keeps_three_overlapping_manual_ranges() -> None:
    """ae-eval4 N1: 3 重の重なりでも全部の手動範囲をそのまま残す。"""
    events = [
        {**_event(200.0), "clip_start": 100.0, "clip_end": 100.02},
        {**_event(210.0), "clip_start": 100.0, "clip_end": 100.02},
        {**_event(220.0), "clip_start": 100.0, "clip_end": 100.02},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
        SimpleNamespace(event_positions=(3,)),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end, c.event_indexes) for c in plan.clips] == [
        (100.0, 100.02, (1,)),
        (100.0, 100.02, (2,)),
        (100.0, 100.02, (3,)),
    ]


def test_rank_top_selects_before_splitting_overlaps() -> None:
    """ae-eval4 N4 (判断点 2 (a)): 選んだ N 本の中だけで重なりを分ける。"""
    events = [_event(200.0), _event(215.0)]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
    ]

    all_plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in all_plan.clips] == [
        (190.0, 208.25),
        (208.25, 226.5),
    ]
    top_plan = plan_highlight_clips(
        events, MATCHES, highlights, pre=10.0, post=10.0, top=1
    )
    assert [(c.start, c.end, c.event_indexes) for c in top_plan.clips] == [
        (190.0, 211.5, (1,)),
    ]


def test_rank_manual_range_reports_events_outside_the_envelope() -> None:
    """ae-eval4 N5 (判断点 3 (a)): 包絡の外のイベントは書かず、件数と時刻を返す。"""
    events = [
        {**_event(200.0), "clip_start": 190.0, "clip_end": 200.0},
        _event(201.0),
        _event(206.4),
    ]
    highlights = [SimpleNamespace(event_positions=(1, 2, 3))]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert len(plan.clips) == 1
    clip = plan.clips[0]
    assert (clip.start, clip.end) == (190.0, 200.0)
    assert clip.event_indexes == (1, 2, 3)
    assert clip.excluded_events == ((1, 200.0), (2, 201.0), (3, 206.4))


def test_rank_manual_range_envelope_preserves_contained_highlight() -> None:
    """ae-eval4 N1: 包含する手動範囲と自動クリップは分けずに両方の中心を保つ。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 1200.0}]
    events = [
        {**_event(834.7, end=836.2), "clip_start": 800.0, "clip_end": 900.0},
        _event(834.7, end=836.2),
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,)),
        SimpleNamespace(event_positions=(2,)),
    ]

    plan = plan_highlight_clips(events, matches, highlights, pre=10.0, post=10.0)
    assert len(plan.clips) == 2
    manual, automatic = plan.clips
    assert (manual.start, manual.end) == (800.0, 900.0)
    assert automatic.start <= 834.7 and automatic.end >= 836.2


def test_rank_does_not_split_a_containing_clip() -> None:
    """ae-eval5 M3: 包含するクリップは分けず、外側の後ろマージンも残す。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    events = [
        _event(100.0, end=101.0),
        {**_event(112.0, end=113.0), "clip_start": 105.0, "clip_end": 108.0},
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
    ]
    plan = plan_highlight_clips(events, matches, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in plan.clips] == [
        (90.0, 111.0),
        (105.0, 108.0),
    ]


def test_rank_splits_around_a_contained_short_manual_range() -> None:
    """ae-eval7 clip-plan7-01: 包含された短い手動範囲を挟む自動クリップも分ける。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    events = [
        _event(79.2, end=86.5),
        {
            **_event(108.1, end=109.6, signal_id="assist_indicator"),
            "clip_start": 108.1,
            "clip_end": 109.6,
        },
        _event(118.6, end=120.0),
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.4),
        SimpleNamespace(event_positions=(2,), score=0.3),
        SimpleNamespace(event_positions=(3,), score=0.25),
    ]
    plan = plan_highlight_clips(events, matches, highlights, pre=0.0, post=45.0)
    assert [(c.start, c.end, c.event_indexes) for c in plan.clips] == [
        (79.2, 118.6, (1,)),
        (108.1, 109.6, (2,)),
        (118.6, 165.0, (3,)),
    ]


def test_rank_zero_width_events_at_same_time_are_not_split() -> None:
    """ae-eval7 ADV-04: 同じ時刻の 0 幅イベントを分けると表示映像が外れる。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 300.0}]
    events = [_event(100.0, end=100.0), _event(100.0, end=100.0)]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
    ]
    plan = plan_highlight_clips(events, matches, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end) for c in plan.clips] == [(90.0, 110.0), (90.0, 110.0)]


def test_rank_splits_non_adjacent_overlaps() -> None:
    """ae-eval5 clip-plan-01: 間に別クリップが挟まっても重なりを分ける。"""
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    events = [
        _event(200.0, end=201.0),
        {**_event(250.0, end=251.0), "clip_start": 195.0, "clip_end": 198.0},
        _event(215.0, end=216.5),
    ]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.8),
        SimpleNamespace(event_positions=(3,), score=0.7),
    ]
    plan = plan_highlight_clips(events, matches, highlights, pre=10.0, post=10.0)
    assert [(c.start, c.end, c.event_indexes) for c in plan.clips] == [
        (190.0, 208.0, (1,)),
        (195.0, 198.0, (2,)),
        (208.0, 226.5, (3,)),
    ]


def test_rank_clips_does_not_count_excluded_events_as_merged() -> None:
    """ae-eval6 N5: 手動範囲の包絡から外れて書かれないイベントは共有件数に入れない。"""
    events = [
        {
            **_event(195.0, end=196.0),
            "clip_start": 190.0,
            "clip_end": 200.0,
        },
        _event(206.4),
    ]
    highlights = [
        Highlight(
            index=1,
            match_index=1,
            start=195.0,
            end=206.4,
            score=0.9,
            event_positions=(1, 2),
            signal_ids=("ko_indicator",),
        )
    ]
    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert plan.clips[0].excluded_events == ((2, 206.4),)
    assert plan.merged_events == 0
    ranked = rank_clips(plan, highlights)
    assert ranked.merged_events == 0
    assert len(ranked.clips[0].excluded_events) == 1


def _merged_union_cents(intervals: list[tuple[float, float]]) -> list[tuple[int, int]]:
    cents = sorted((round(a * 100), round(b * 100)) for a, b in intervals)
    merged: list[tuple[int, int]] = []
    for a, b in cents:
        if merged and a <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], b))
        else:
            merged.append((a, b))
    return merged


def _windows_overlap(intervals: list[tuple[float, float]]) -> float:
    total = 0.0
    for i, (a_start, a_end) in enumerate(intervals):
        for b_start, b_end in intervals[i + 1 :]:
            overlap = min(a_end, b_end) - max(a_start, b_start)
            if overlap > 0:
                total += overlap
    return total


def test_rank_split_grid_without_manual_ranges_has_no_overlaps() -> None:
    """ae-eval6 X1: 手動範囲がなく守る区間が離れていれば重なりは残らない。

    旧実装は分割のたびに開始時刻順で並べ直し、隣り合わない組まで分割していた。
    その結果、前後 20 秒以上で順序が逆転して重なりが残った (run5 30/30 で 192 秒)。
    実装非依存の不変条件として、重なり 0・イベント区間の保持・和集合の保持を
    パラメータ格子で確かめる。
    """
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    timestamps = [120.0, 124.0, 135.0, 148.0, 155.0, 220.0, 260.0]
    events = [_event(ts) for ts in timestamps]
    for pre in (0.0, 5.0, 10.0, 15.0, 20.0, 30.0, 45.0, 60.0):
        for post in (0.0, 5.0, 10.0, 15.0, 20.0, 30.0, 45.0, 60.0):
            plan = plan_highlight_clips(events, matches, None, pre=pre, post=post)
            intervals = [(c.start, c.end) for c in plan.clips]
            assert _windows_overlap(intervals) == pytest.approx(0.0), (pre, post)
            expected_union = _merged_union_cents(
                [(max(0.0, ts - pre), min(600.0, ts + 1.5 + post)) for ts in timestamps]
            )
            assert _merged_union_cents(intervals) == expected_union, (pre, post)
            for event_pos, ts in enumerate(timestamps, start=1):
                owner = next(c for c in plan.clips if event_pos in c.event_indexes)
                assert owner.start <= ts and ts + 1.5 <= owner.end, (pre, post, ts)


def test_rank_split_x1_reproduction_pre30_post30() -> None:
    """ae-eval6 X1 の再現 (run5 --rank --pre 30 --post 30 相当)。

    旧実装では重なりが残った。新規則では重なり 0、全イベント保持。
    """
    matches = [{"index": 1, "start_time": 0.0, "end_time": 600.0}]
    timestamps = [120.0, 124.0, 135.0, 148.0, 155.0]
    events = [_event(ts) for ts in timestamps]
    plan = plan_highlight_clips(events, matches, None, pre=30.0, post=30.0)
    intervals = [(c.start, c.end) for c in plan.clips]
    assert _windows_overlap(intervals) == pytest.approx(0.0)
    for position, ts in enumerate(timestamps, start=1):
        owner = next(c for c in plan.clips if position in c.event_indexes)
        assert owner.start <= ts and ts + 1.5 <= owner.end


def test_split_overlaps_random_manual_ranges_keep_union_and_cores() -> None:
    """ae-eval6 X1: 包含・守る区間の重なりを含む乱数でも映像と守る区間を失わない。"""
    import random

    rnd = random.Random(1229)  # noqa: S311 - deterministic test fixture
    for _ in range(400):
        units: list[_ClipUnit] = []
        count = rnd.randint(2, 7)
        for i in range(count):
            start = round(rnd.uniform(0.0, 200.0), 2)
            end = round(start + rnd.uniform(1.0, 60.0), 2)
            core_start = round(rnd.uniform(start, end), 2)
            core_end = round(rnd.uniform(core_start, end), 2)
            units.append(
                _ClipUnit(
                    match_index=1,
                    start=start,
                    end=end,
                    signal_ids=("ko_indicator",),
                    positions=(i + 1,),
                    core_start=core_start,
                    core_end=core_end,
                )
            )
        before = _merged_union_cents([(u.start, u.end) for u in units])
        out = _split_overlaps(units)
        assert len(out) == len(units)
        assert _merged_union_cents([(u.start, u.end) for u in out]) == before
        for u in out:
            assert u.end > u.start
        for original in units:
            assert any(
                u.start <= original.core_start + 1e-9
                and original.core_end <= u.end + 1e-9
                for u in out
            )


def test_split_overlaps_preserves_union_and_cores() -> None:
    """ae-eval5 M3: 分割前の区間の和集合と守る区間を失わない (格子)."""
    spans = [0.0, 10.0, 10.5, 12.0, 20.0]
    for a_start in spans:
        for a_end in spans:
            if a_end <= a_start:
                continue
            for b_start in spans:
                for b_end in spans:
                    if b_end <= b_start:
                        continue
                    for c_start in spans:
                        for c_end in spans:
                            if c_end <= c_start:
                                continue
                            tuples = [
                                (a_start, a_end),
                                (b_start, b_end),
                                (c_start, c_end),
                            ]
                            units = [
                                _ClipUnit(
                                    match_index=1,
                                    start=s,
                                    end=e,
                                    signal_ids=("ko_indicator",),
                                    positions=(i + 1,),
                                    core_start=s + (e - s) * 0.25,
                                    core_end=e - (e - s) * 0.25,
                                )
                                for i, (s, e) in enumerate(tuples)
                            ]
                            out = _split_overlaps(units)
                            assert _merged_union_cents(tuples) == _merged_union_cents(
                                [(u.start, u.end) for u in out]
                            )
                            for u_orig in units:
                                cs = round(u_orig.core_start * 100) / 100
                                ce = round(u_orig.core_end * 100) / 100
                                assert any(
                                    u.start <= cs + 1e-9 and ce <= u.end + 1e-9
                                    for u in out
                                )


def test_integral_float_match_index_is_treated_as_int() -> None:
    """ae-eval5 differential-02: match_index 1.0 と matches.index 3.0 を試合として扱う。"""
    matches = [*MATCHES, {"index": 3.0, "start_time": 500.0, "end_time": 900.0}]
    events = [
        {**_event(200.0), "match_index": 1.0},
        {**_event(700.0), "match_index": 3},
    ]
    plan = plan_clips(events, matches, pre=10.0, post=10.0)
    assert [(clip.match_index, clip.event_indexes) for clip in plan.clips] == [
        (1, (1,)),
        (3, (2,)),
    ]
    ranked = plan_highlight_clips(events, matches, None, pre=10.0, post=10.0)
    assert [(clip.match_index, clip.event_indexes) for clip in ranked.clips] == [
        (1, (1,)),
        (3, (2,)),
    ]


def test_manual_range_outside_match_falls_back_to_automatic_range() -> None:
    """ae-eval5 clip-plan-04: 通常モードでも試合外の手動範囲は自動範囲に戻す。"""
    events = [
        {**_event(200.0), "clip_start": 800.0, "clip_end": 900.0},
        _event(210.0),
    ]
    plan = plan_clips(events, MATCHES, pre=10.0, post=10.0)
    assert len(plan.clips) == 1
    assert (plan.clips[0].start, plan.clips[0].end) == (190.0, 221.5)


def test_rank_ignores_manual_range_outside_match() -> None:
    """ae-eval4 N17: 試合区間と交わらない手動範囲は無効 (自動範囲に戻す)。"""
    events = [
        {**_event(200.0), "clip_start": 800.0, "clip_end": 900.0},
        _event(210.0),
    ]
    highlights = [SimpleNamespace(event_positions=(1, 2), score=0.9)]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert len(plan.clips) == 1
    assert (plan.clips[0].start, plan.clips[0].end) == (190.0, 221.5)


def test_rank_deduplicates_event_shared_by_two_highlights() -> None:
    """ae-eval4 N21: 同じイベントを持つ複数ハイライトでも重複クリップを出さない。"""
    events = [_event(200.0), _event(300.0)]
    highlights = [
        SimpleNamespace(event_positions=(1,), score=0.9),
        SimpleNamespace(event_positions=(2,), score=0.5),
        SimpleNamespace(event_positions=(1,), score=0.1),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    assert [clip.event_indexes for clip in plan.clips] == [(1,), (2,)]


def test_rank_top_with_manual_range_counts_distinct_scenes() -> None:
    """判断点 1 (a) + R3: 手動範囲があっても top N は同じ場面を重複させない。"""
    from allaganeye.highlights.scoring import Highlight
    from allaganeye.highlights.selection import rank_clips

    events = [
        {**_event(200.0), "clip_start": 195.0, "clip_end": 205.0},
        _event(205.0),
        _event(320.0),
        _event(360.0),
    ]
    highlights = [
        Highlight(
            index=1,
            match_index=1,
            start=195.0,
            end=205.0,
            score=0.9,
            event_positions=(1, 2),
            signal_ids=("ko_indicator",),
        ),
        Highlight(
            index=2,
            match_index=1,
            start=320.0,
            end=321.5,
            score=0.5,
            event_positions=(3,),
            signal_ids=("ko_indicator",),
        ),
        Highlight(
            index=3,
            match_index=1,
            start=360.0,
            end=361.5,
            score=0.2,
            event_positions=(4,),
            signal_ids=("ko_indicator",),
        ),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=10.0, post=10.0)
    ranked = rank_clips(plan, highlights, top=3)

    assert [c.event_indexes for c in ranked.clips] == [(1, 2), (3,), (4,)]


def test_rank_keeps_events_outside_highlights() -> None:
    """どのハイライトにも属さないイベントは独立クリップにする（スコア 0）。"""
    events = [_event(200.0), _event(210.0)]
    highlight = SimpleNamespace(event_positions=(1,))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=10.0, post=10.0)
    assert {c.event_indexes for c in plan.clips} == {(1,), (2,)}


def test_highlight_plan_skips_invalid_events_and_empty_highlights() -> None:
    """壊れた events / highlights では不正な位置を飛ばし、外れた件数を数える。"""
    events = [
        _event(200.0),
        {**_event(210.0), "match_index": None},
        {**_event(220.0), "signal_id": ""},
        "junk",
    ]
    # 位置 2 / 3 / 99 は有効なイベントに解決できないので、このハイライトは
    # クリップを作らない (位置 1 は未所属として個別クリップになる)。
    highlight = SimpleNamespace(event_positions=(2, 3, 99))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=10.0, post=10.0)
    assert [clip.event_indexes for clip in plan.clips] == [(1,)]
    assert plan.outside_events == 3


def test_highlight_plan_ignores_invalid_manual_range() -> None:
    """clip_end <= clip_start の壊れた手動範囲は無視して自動前後を使う。"""
    events = [{**_event(200.0), "clip_start": 205.0, "clip_end": 195.0}]
    highlight = SimpleNamespace(event_positions=(1,))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=10.0, post=10.0)
    assert len(plan.clips) == 1
    assert plan.clips[0].start == pytest.approx(190.0)
    assert plan.clips[0].end == pytest.approx(211.5)


def test_highlight_plan_without_highlights_keeps_individual_clips() -> None:
    events = [_event(200.0), _event(350.0)]

    plan = plan_highlight_clips(events, MATCHES, None, pre=10.0, post=10.0)
    assert [clip.event_indexes for clip in plan.clips] == [(1,), (2,)]


def test_highlight_plan_splits_a_highlight_across_matches() -> None:
    events = [_event(200.0, match_index=1), _event(600.0, match_index=2)]
    highlight = SimpleNamespace(event_positions=(1, 2))

    plan = plan_highlight_clips(events, MATCHES, [highlight], pre=10.0, post=10.0)
    assert [(clip.match_index, clip.event_indexes) for clip in plan.clips] == [
        (1, (1,)),
        (2, (2,)),
    ]


def test_rank_top_counts_distinct_scenes() -> None:
    """#1229 R3: `--top 2` は同じ見せ場の断片 2 本ではなく別の見せ場 2 本を選ぶ。"""
    from allaganeye.highlights.scoring import Highlight
    from allaganeye.highlights.selection import rank_clips

    events = [_event(200.0), _event(210.0), _event(320.0), _event(360.0)]
    highlights = [
        Highlight(
            index=1,
            match_index=1,
            start=200.0,
            end=211.5,
            score=0.9,
            event_positions=(1, 2),
            signal_ids=("ko_indicator",),
        ),
        Highlight(
            index=2,
            match_index=1,
            start=320.0,
            end=321.5,
            score=0.5,
            event_positions=(3,),
            signal_ids=("ko_indicator",),
        ),
        Highlight(
            index=3,
            match_index=1,
            start=360.0,
            end=361.5,
            score=0.2,
            event_positions=(4,),
            signal_ids=("ko_indicator",),
        ),
    ]

    plan = plan_highlight_clips(events, MATCHES, highlights, pre=3.0, post=3.0)
    ranked = rank_clips(plan, highlights, top=2)

    assert len(ranked.clips) == 2
    assert ranked.clips[0].event_indexes == (1, 2)
    assert ranked.clips[1].event_indexes == (3,)
