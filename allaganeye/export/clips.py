"""L4 イベントから切り抜きクリップを計画する (#135 / #1050 Phase A)。

L4 (`allaganeye indicators`) が metadata.json に書いた `events[]` を、試合区間で
クランプした「前後マージン付きの切り抜き区間」へ変換する。ここは **純関数だけ**で
ffmpeg を呼ばない (実行は `allaganeye.export.pool.export_matches` を再利用する)。

仕様 (Idios 判断 2026-11-16):

- 既定は **イベント 1 件 = 1 クリップ**ではなく、**近接イベントを束ねて 1 クリップ**に
  する。束ね幅は ``max(gap, pre + post)`` 秒 (既定 ``max(0, 20) = 20``) で、
  **前後マージンを付けた区間が重なるイベントは自動でまとまる**。``--gap`` は、
  それより広くまとめたいときだけ効く (既定 0、#1229 R4 / D-B(a))
- 前後マージンは `--pre` / `--post` (既定 10 秒ずつ)
- 切り出し元は**元録画**で、範囲は試合区間 `matches[i]` にクランプする
- **イベント単位の範囲上書き** (`events[].clip_start` / `clip_end`、#1139) があれば、
  その区間を `--pre` / `--post` の代わりに使う。上書き区間は**近接束ねの対象外**
  (ユーザーが明示した範囲を隣のイベントと合成しない)
- どの試合にも属さないイベント (`match_index: null`) は**対象外**（クランプ先が無い）。
  件数は `ClipPlan.outside_events` で返し、呼び出し側が warning として出す
- 既知でない `signal_id` も切り抜く（前方互換）。表示・ファイル名の種別は
  `signal_id` から作る
"""

from __future__ import annotations

from dataclasses import dataclass
import math
import re
from typing import Any
from collections.abc import Iterable, Mapping

DEFAULT_PRE_SECONDS = 10.0
"""イベント開始の何秒前から切り抜くか (#135 / #1050 の既定)。"""

DEFAULT_POST_SECONDS = 10.0
"""イベント終端の何秒後まで切り抜くか。"""

DEFAULT_GAP_SECONDS = 0.0
"""``max(gap, pre + post)`` のうち gap 側の既定値。前後マージンで足りないぶんを
広くまとめたいときだけ上げる (#1229 R4 / D-B(a))。"""

_SIGNAL_SHORT_LABELS: dict[str, str] = {
    "ko_indicator": "ko",
    "assist_indicator": "assist",
}

_UNSAFE_LABEL_RE = re.compile(r"[^a-z0-9_]+")
_MAX_LABEL_LEN = 32


@dataclass(frozen=True)
class Clip:
    """1 本の切り抜き区間 (元録画の絶対秒)。

    `index` は 1 始まりで、`--name-pattern` の `{idx}` に入る。
    """

    index: int
    match_index: int
    start: float
    end: float
    signal_ids: tuple[str, ...]
    event_indexes: tuple[int, ...] = ()
    """このクリップに含まれるイベントの **1 始まりの並び順** (元 `events[]` の位置)。"""
    score: float | None = None
    """L6 のハイライトスコア (このクリップに含まれるハイライトの最大値)。

    `allaganeye clips --rank` でだけ入る。`None` は未ランキング。
    """
    rank: int | None = None
    """スコア降順の 1 始まり順位。`--rank` でだけ入る。"""

    @property
    def duration(self) -> float:
        return self.end - self.start

    @property
    def type_label(self) -> str:
        """`--name-pattern` の `{type}` に入れる種別ラベル。"""
        return clip_type_label(self.signal_ids)


@dataclass(frozen=True)
class ClipPlan:
    """計画結果。`clips` は元録画の時刻順（試合 index 昇順 -> 開始昇順）。"""

    clips: tuple[Clip, ...]
    outside_events: int
    """試合区間を持たないため対象外にしたイベント数。"""
    merged_events: int
    """他のイベントと束ねた結果、単独クリップにならなかったイベント数。"""


def filter_clips(plan: ClipPlan, event_indexes: Iterable[int]) -> ClipPlan:
    """`event_indexes` (1 始まりの `events[]` 位置) を含むクリップだけ残す。

    GUI の「選択した 1 件だけ切り抜く」用 (#1131 Q2 C)。**クリップ番号は元の
    計画のまま保つ** (振り直さない)。`--name-pattern` の `{idx}` が番号を決める
    ので、振り直すと「全件切り抜き -> 2 番目だけ再切り抜き」が 1 番のファイル名を
    指し、`--overwrite` 併用時に**別のクリップを潰す**。番号を保てば、同じ
    イベントの再切り抜きは同じファイル名 (自分の前回出力) に当たるだけで済む。

    `merged_events` は **残したクリップの中だけ** で数え直す (全件時の値を
    そのまま出すと、1 本だけ切り抜いたのに「3 件を束ねた」と報告してしまう)。
    試合区間の外にあるイベント数 `outside_events` は選択と無関係なので保持する。
    """
    wanted = set(event_indexes)
    if not wanted:
        # 未指定 = 絞り込まない (CLI の `--event-index` 省略と同じ意味)。
        return plan
    kept = tuple(clip for clip in plan.clips if wanted.intersection(clip.event_indexes))
    return ClipPlan(
        clips=kept,
        outside_events=plan.outside_events,
        merged_events=sum(len(clip.event_indexes) - 1 for clip in kept),
    )


def clip_type_label(signal_ids: Iterable[str]) -> str:
    """`signal_ids` からファイル名用の種別ラベルを作る。

    単一信号は短縮名 (`ko` / `assist`)。未知の `signal_id` は小文字化して
    ファイル名に入れられる文字だけ残す。複数混在は短縮名を `_` で連結する。
    """
    labels: list[str] = []
    for signal_id in signal_ids:
        short = _SIGNAL_SHORT_LABELS.get(signal_id)
        if short is None:
            short = _UNSAFE_LABEL_RE.sub("_", signal_id.lower()).strip("_") or "unknown"
        if short not in labels:
            labels.append(short)
    if not labels:
        return "clip"
    label = "_".join(sorted(labels))
    return label[:_MAX_LABEL_LEN]


def _finite_seconds(value: object) -> float | None:
    """秒として使える値を float で返す。使えなければ None。

    - `bool` は `int` の派生なので除外する
    - NaN / inf は ffmpeg の `-ss` / `-to` に渡せない
    - JSON の 401 桁整数などは `float()` が OverflowError を投げる
    """
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = float(value)
    except (OverflowError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _match_spans(
    matches: Iterable[object],
) -> dict[int, tuple[float, float]]:
    spans: dict[int, tuple[float, float]] = {}
    for match in matches:
        if not isinstance(match, Mapping):
            continue
        index = match.get("index")
        if not isinstance(index, int) or isinstance(index, bool):
            continue
        start = _finite_seconds(match.get("start_time"))
        end = _finite_seconds(match.get("end_time"))
        if start is None or end is None or end <= start:
            continue
        spans[index] = (start, end)
    return spans


def plan_clips(
    events: Iterable[object],
    matches: Iterable[object],
    *,
    pre: float = DEFAULT_PRE_SECONDS,
    post: float = DEFAULT_POST_SECONDS,
    gap: float = DEFAULT_GAP_SECONDS,
) -> ClipPlan:
    """イベント列を切り抜き区間へ変換する。

    束ねの判定は「そのクリップの現時点の終端から `max(gap, pre + post)` 秒以内に
    次のイベントが始まるか」で行う（イベントを畳むたびに終端が伸びるので、連鎖も
    1 本になる）。`pre + post` を含めるのは、前後マージンを付けた区間が重なる
    イベントを別クリップに分割しないため (#1229 review 1-1)。
    """
    spans = _match_spans(matches)
    ordered: list[tuple[int, float, float, str, int]] = []
    explicit: list[tuple[int, float, float, str, int]] = []
    outside = 0
    for position, event in enumerate(events, start=1):
        if not isinstance(event, Mapping):
            # metadata は手編集されうる。`[null]` で AttributeError を投げると
            # exit code が入力エラー (2) から外れるので、型で弾く。
            outside += 1
            continue
        timestamp = _finite_seconds(event.get("timestamp"))
        raw_end = event.get("end")
        end = _finite_seconds(timestamp if raw_end is None else raw_end)
        signal_id = event.get("signal_id")
        match_index = event.get("match_index")
        if timestamp is None or end is None:
            # NaN / inf / 桁あふれを ffmpeg の -ss / -to に渡さない。
            outside += 1
            continue
        if not isinstance(signal_id, str) or not signal_id:
            outside += 1
            continue
        if not isinstance(match_index, int) or isinstance(match_index, bool):
            outside += 1
            continue
        if match_index not in spans:
            outside += 1
            continue
        start_s = timestamp
        end_s = max(end, start_s)
        clip_start = _finite_seconds(event.get("clip_start"))
        clip_end = _finite_seconds(event.get("clip_end"))
        if clip_start is not None and clip_end is not None and clip_end > clip_start:
            # #1139: ユーザーが明示した区間。`--pre` / `--post` も束ねも適用せず、
            # そのまま試合区間へクランプするだけ。
            explicit.append((match_index, clip_start, clip_end, signal_id, position))
            continue
        ordered.append((match_index, start_s, end_s, signal_id, position))

    ordered.sort(key=lambda item: (item[0], item[1], item[2]))

    # #1229 review (1-1): 「イベント間隔が gap 以下」だけでなく、**前後マージンを
    # 付けた区間が重なる**場合も同じクリップにまとめる。gap (既定 5s) より
    # pre+post (既定 20s) が大きいので、gap だけで判定すると既定設定で
    # 隣り合うクリップが大きく重なり、--rank --top N の枠を同じ見せ場が
    # 2 本食ってしまう。
    merge_threshold = max(gap, pre + post)
    groups: list[dict[str, Any]] = []
    for match_index, start_s, end_s, signal_id, position in ordered:
        current = groups[-1] if groups else None
        if (
            current is not None
            and current["match_index"] == match_index
            and start_s - current["end"] <= merge_threshold
        ):
            current["end"] = max(current["end"], end_s)
            if signal_id not in current["signal_ids"]:
                current["signal_ids"].append(signal_id)
            current["events"] += 1
            current["positions"].append(position)
            continue
        groups.append(
            {
                "match_index": match_index,
                "start": start_s,
                "end": end_s,
                "signal_ids": [signal_id],
                "events": 1,
                "positions": [position],
            }
        )

    clips: list[tuple[int, float, float, tuple[str, ...], tuple[int, ...]]] = []
    for group in groups:
        span_start, span_end = spans[group["match_index"]]
        # 録画先頭より前は切り抜けない (壊れた metadata で match start が負でも
        # ffmpeg に負の -ss を渡さない)。
        start = round(max(0.0, span_start, group["start"] - pre), 2)
        end = round(min(span_end, group["end"] + post), 2)
        if end <= start:
            continue
        clips.append(
            (
                int(group["match_index"]),
                start,
                end,
                tuple(sorted(group["signal_ids"])),
                tuple(sorted(int(p) for p in group["positions"])),
            )
        )

    for match_index, start_s, end_s, signal_id, position in explicit:
        span_start, span_end = spans[match_index]
        start = round(max(0.0, span_start, start_s), 2)
        end = round(min(span_end, end_s), 2)
        if end <= start:
            continue
        clips.append((match_index, start, end, (signal_id,), (position,)))

    # 1 つのリストにまとめてから番号を振る (計画全体で match 昇順 -> 開始昇順)。
    clips.sort(key=lambda item: (item[0], item[1], item[2]))
    plan = tuple(
        Clip(
            index=index,
            match_index=match_index,
            start=start,
            end=end,
            signal_ids=signal_ids,
            event_indexes=event_indexes,
        )
        for index, (
            match_index,
            start,
            end,
            signal_ids,
            event_indexes,
        ) in enumerate(clips, start=1)
    )

    merged = sum(int(group["events"]) - 1 for group in groups)
    return ClipPlan(clips=plan, outside_events=outside, merged_events=merged)


_Unit = tuple[int, float, float, tuple[str, ...], tuple[int, ...], float, float]


def _clamp_core(
    core_start: float, core_end: float, start: float, end: float
) -> tuple[float, float]:
    cs = min(max(core_start, start), end)
    ce = min(max(core_end, cs), end)
    return cs, ce


def _overlap_boundary(
    a_start: float,
    a_end: float,
    a_core_end: float,
    b_start: float,
    b_end: float,
    b_core_start: float,
) -> float | None:
    """重なり [b_start, min(a_end, b_end)] を分ける境界 (2 桁の秒)。

    区間は 2 桁に丸め済みなので、整数のセンチ秒で中点を求めると CLI と GUI で
    同じ境界になる。前後のマージンで重なった場合は、それぞれのクリップが
    元のイベント区間 (コア) を失わない範囲に境界を収める (Codex review
    2026-12-15)。コア区間が重なって制約を満たせないときは、正幅のクリップを
    優先して重なりの中点に近いセンチ秒を使う。丸めで中点が端点に潰れた場合は
    隣のセンチ秒を試し、正幅の 2 本に分けられないときは None を返す。
    """
    a_start_c = round(a_start * 100)
    b_end_c = round(b_end * 100)
    overlap_start_c = round(b_start * 100)
    overlap_end_c = round(min(a_end, b_end) * 100)
    # overlap は 0.01 秒以上あるので mid_c / mid_c + 1 は重なりの中に収まる。
    mid_c = (overlap_start_c + overlap_end_c) // 2
    valid_low = max(overlap_start_c, a_start_c + 1, round(a_core_end * 100))
    valid_high = min(overlap_end_c, b_end_c - 1, round(b_core_start * 100))
    if valid_low <= valid_high:
        return min(max(mid_c, valid_low), valid_high) / 100.0
    for candidate_c in (mid_c, mid_c + 1):
        if a_start_c < candidate_c < b_end_c:
            return candidate_c / 100.0
    return None


def _split_overlaps(units: list[_Unit]) -> list[_Unit]:
    """同じ試合の中で重なるクリップを、重なり部分の中点で分ける。

    #1229 ae-eval3 (判断点 3 (b)): rank でも N 場面を保ったまま、同じ映像を
    2 回書かない。時間順の隣り合うペアの重なり [b.start, min(a.end, b.end)] を
    中点で分割し、a.end と b.start を同じ境界にする。

    入れ子の手動範囲 (例: [120,300] / [130,280] / [131,230]) でも順序が崩れない
    よう、右から左へ処理する。右のペアで縮んだ b.end を使って左のペアを分割する
    ので、全クリップが正幅・時間順・非重複のまま残る (Codex review 2026-12-15)。
    丸めにより正幅の 2 本に分けられない 0.01 秒の重なりは、同じ映像を 2 回
    書かないよう a にまとめ、右隣との重なりを再確認する (Codex review 2026-12-15)。
    """
    out = list(units)
    index = len(out) - 2
    while index >= 0:
        a = out[index]
        b = out[index + 1]
        if a[0] != b[0] or a[2] <= b[1]:
            index -= 1
            continue
        boundary = _overlap_boundary(a[1], a[2], a[6], b[1], b[2], b[5])
        if boundary is None:
            out[index] = (
                a[0],
                a[1],
                a[2],
                tuple(sorted(set(a[3]) | set(b[3]))),
                tuple(sorted(set(a[4]) | set(b[4]))),
                min(a[5], b[5]),
                max(a[6], b[6]),
            )
            del out[index + 1]
            if index + 1 >= len(out):
                index -= 1
            continue
        a_core_start, a_core_end = _clamp_core(a[5], a[6], a[1], boundary)
        b_core_start, b_core_end = _clamp_core(b[5], b[6], boundary, b[2])
        out[index] = (
            a[0],
            a[1],
            boundary,
            a[3],
            a[4],
            a_core_start,
            a_core_end,
        )
        out[index + 1] = (
            b[0],
            boundary,
            b[2],
            b[3],
            b[4],
            b_core_start,
            b_core_end,
        )
        index -= 1
    return out


def plan_highlight_clips(
    events: Iterable[object],
    matches: Iterable[object],
    highlights: Iterable[object] | None,
    *,
    pre: float = DEFAULT_PRE_SECONDS,
    post: float = DEFAULT_POST_SECONDS,
) -> ClipPlan:
    """``--rank`` 用のクリップ計画 (D-A(a) / #1229 R3、ae-eval3 の M1 と重なり対応込み)。

    1 ハイライト = 1 クリップにする。``plan_clips`` の ``max(gap, pre + post)``
    束ねを使わないので、前後秒数を短くしても **1 つの見せ場が複数クリップへ
    割れない** (上位 N 件が同じ見せ場の断片で埋まらない)。

    - **手動範囲 (判断点 1 (a))**: ハイライトに ``clip_start`` / ``clip_end`` の
      イベントが 1 件でもあれば、そのハイライトのクリップを手動範囲（複数なら
      和集合）に置き換え、残りのイベントはそのクリップに含まれる扱いにする。
    - **重なりの分割 (判断点 3 (b))**: 同じ試合で時間が重なるクリップは、重なり
      部分の中点で分ける（N 場面を保ちつつ同じ映像を 2 回書かない）。0.01 秒まで
      丸めて正幅の 2 本に分けられない重なりは 1 本にまとめる。
    - どのハイライトにも属さないイベントは個別クリップにする (スコア 0)。
    """
    spans = _match_spans(matches)
    # position -> (match_index, start, end, signal_id, explicit)
    records: dict[int, tuple[int, float, float, str, bool]] = {}
    outside = 0
    for position, event in enumerate(events, start=1):
        if not isinstance(event, Mapping):
            outside += 1
            continue
        timestamp = _finite_seconds(event.get("timestamp"))
        raw_end = event.get("end")
        end = _finite_seconds(timestamp if raw_end is None else raw_end)
        signal_id = event.get("signal_id")
        match_index = event.get("match_index")
        if (
            timestamp is None
            or end is None
            or not isinstance(signal_id, str)
            or not signal_id
            or not isinstance(match_index, int)
            or isinstance(match_index, bool)
            or match_index not in spans
        ):
            outside += 1
            continue
        start_s = timestamp
        end_s = max(end, start_s)
        explicit = False
        clip_start = _finite_seconds(event.get("clip_start"))
        clip_end = _finite_seconds(event.get("clip_end"))
        if clip_start is not None and clip_end is not None and clip_end > clip_start:
            start_s, end_s = clip_start, clip_end
            explicit = True
        records[position] = (match_index, start_s, end_s, signal_id, explicit)

    def _unit(
        match_index: int,
        start_s: float,
        end_s: float,
        signal_ids: list[str],
        positions: list[int],
        *,
        explicit: bool,
    ) -> _Unit | None:
        span_start, span_end = spans[match_index]
        core_start = round(max(0.0, span_start, start_s), 2)
        core_end = round(min(span_end, end_s), 2)
        if explicit:
            start = core_start
            end = core_end
        else:
            start = round(max(0.0, span_start, start_s - pre), 2)
            end = round(min(span_end, end_s + post), 2)
        if end <= start:
            return None
        clamped_core_start, clamped_core_end = _clamp_core(
            core_start, core_end, start, end
        )
        return (
            match_index,
            start,
            end,
            tuple(sorted(set(signal_ids))),
            tuple(sorted(int(p) for p in positions)),
            clamped_core_start,
            clamped_core_end,
        )

    units: list[_Unit] = []
    covered: set[int] = set()
    for highlight in highlights or ():
        raw_positions = [
            p
            for p in getattr(highlight, "event_positions", ())
            if isinstance(p, int) and p in records
        ]
        if not raw_positions:
            continue
        by_match: dict[int, list[int]] = {}
        for position in raw_positions:
            by_match.setdefault(records[position][0], []).append(position)
        for match_index, positions in by_match.items():
            explicit_positions = [p for p in positions if records[p][4]]
            if explicit_positions:
                # 判断点 1 (a): 手動範囲で場面のクリップを置き換え、残りは含まれる扱い。
                start_s = min(records[p][1] for p in explicit_positions)
                end_s = max(records[p][2] for p in explicit_positions)
                unit = _unit(
                    match_index,
                    start_s,
                    end_s,
                    [records[p][3] for p in positions],
                    positions,
                    explicit=True,
                )
            else:
                start_s = min(records[p][1] for p in positions)
                end_s = max(records[p][2] for p in positions)
                unit = _unit(
                    match_index,
                    start_s,
                    end_s,
                    [records[p][3] for p in positions],
                    positions,
                    explicit=False,
                )
            if unit is not None:
                units.append(unit)
                covered.update(positions)

    for position, (match_index, start_s, end_s, signal_id, explicit) in records.items():
        if position in covered:
            continue
        unit = _unit(
            match_index,
            start_s,
            end_s,
            [signal_id],
            [position],
            explicit=explicit,
        )
        if unit is not None:
            units.append(unit)

    units.sort(key=lambda item: (item[0], item[1], item[2]))
    units = _split_overlaps(units)
    plan = tuple(
        Clip(
            index=index,
            match_index=match_index,
            start=start,
            end=end,
            signal_ids=signal_ids,
            event_indexes=event_indexes,
        )
        for index, (
            match_index,
            start,
            end,
            signal_ids,
            event_indexes,
            _core_start,
            _core_end,
        ) in enumerate(units, start=1)
    )
    return ClipPlan(
        clips=plan,
        outside_events=outside,
        merged_events=sum(len(clip.event_indexes) - 1 for clip in plan),
    )


__all__ = [
    "DEFAULT_GAP_SECONDS",
    "DEFAULT_POST_SECONDS",
    "DEFAULT_PRE_SECONDS",
    "Clip",
    "ClipPlan",
    "clip_type_label",
    "filter_clips",
    "plan_clips",
    "plan_highlight_clips",
]
