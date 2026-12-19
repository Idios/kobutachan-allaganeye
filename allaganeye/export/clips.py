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
    excluded_events: tuple[tuple[int, float], ...] = ()
    """同じハイライトのイベントのうち、手動範囲の外にあって書かれない
    イベントの `(1 始まり位置, 時刻)` (ae-eval4 N5)。"""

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
        merged_events=sum(
            max(0, len(clip.event_indexes) - len(clip.excluded_events) - 1)
            for clip in kept
        ),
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


def _match_index(value: object) -> int | None:
    """整数値の match_index を int に正規化する (`1.0` も受ける、scoring と同じ)。"""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = float(value)
    except (OverflowError, ValueError):
        return None
    if not math.isfinite(number) or not number.is_integer():
        return None
    return int(number)


def _match_spans(
    matches: Iterable[object],
) -> dict[int, tuple[float, float]]:
    spans: dict[int, tuple[float, float]] = {}
    for match in matches:
        if not isinstance(match, Mapping):
            continue
        index = _match_index(match.get("index"))
        if index is None:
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
        match_index = _match_index(event.get("match_index"))
        if timestamp is None or end is None:
            # NaN / inf / 桁あふれを ffmpeg の -ss / -to に渡さない。
            outside += 1
            continue
        if not isinstance(signal_id, str) or not signal_id:
            outside += 1
            continue
        if match_index is None:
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
            # そのまま試合区間へクランプするだけ。ただし試合区間と交わらない
            # 手動範囲は無効 (自動範囲に戻す、ae-eval5 clip-plan-04 / N17)。
            span_start, span_end = spans[match_index]
            if max(0.0, span_start, clip_start) < min(span_end, clip_end):
                explicit.append(
                    (match_index, clip_start, clip_end, signal_id, position)
                )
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


@dataclass
class _ClipUnit:
    """rank 計画の 1 クリップ候補 (分割前)。

    ``core_start`` / ``core_end`` は**守る区間** (イベント区間の包絡、または
    手動範囲の包絡)。重なり分割はこの区間を削らないときだけ行う。
    """

    match_index: int
    start: float
    end: float
    signal_ids: tuple[str, ...]
    positions: tuple[int, ...]
    core_start: float
    core_end: float
    excluded_events: tuple[tuple[int, float], ...] = ()


def _clamp_core(
    core_start: float, core_end: float, start: float, end: float
) -> tuple[float, float]:
    cs = min(max(core_start, start), end)
    ce = min(max(core_end, cs), end)
    return cs, ce


def _overlap_boundary(
    a_start: float,
    a_end: float,
    a_core_start: float,
    a_core_end: float,
    b_start: float,
    b_end: float,
    b_core_start: float,
) -> float | None:
    """重なり [b_start, min(a_end, b_end)] を分ける境界 (2 桁の秒)。

    区間は 2 桁に丸め済みなので整数のセンチ秒で中点を求め、CLI と GUI で
    同じ境界になる。両方のクリップが守る区間 (イベント区間 / 手動範囲) を
    保てる境界が重なりの中に存在するときだけ返す。存在しない (区間が重なる /
    厳密な包含) ときは None を返し、呼び出し側は分割しない (ae-eval4 N1)。

    ADV-04: 左クリップの守る区間が 0 幅 (同じ時刻の 0 幅イベント) のとき、
    境界をその時刻にすると左クリップがイベント時刻ちょうどで終わり、表示の
    映像を含まない。下限を 1 センチ秒後ろにずらし、取れなければ分割しない。
    """
    a_start_c = round(a_start * 100)
    b_end_c = round(b_end * 100)
    overlap_start_c = round(b_start * 100)
    overlap_end_c = round(min(a_end, b_end) * 100)
    mid_c = (overlap_start_c + overlap_end_c) // 2
    core_end_c = round(a_core_end * 100)
    if round(a_core_start * 100) == core_end_c:
        core_end_c += 1
    valid_low = max(overlap_start_c, a_start_c + 1, core_end_c)
    valid_high = min(overlap_end_c, b_end_c - 1, round(b_core_start * 100))
    if valid_low > valid_high:
        return None
    return min(max(mid_c, valid_low), valid_high) / 100.0


def _union_cents(intervals: list[tuple[float, float]]) -> int:
    """区間の和集合の長さ (センチ秒の整数)。CLI と GUI で同じ判定にするため整数で数える。"""
    cents = sorted((round(a * 100), round(b * 100)) for a, b in intervals)
    total = 0
    current: tuple[int, int] | None = None
    for a, b in cents:
        if current is None or a > current[1]:
            if current is not None:
                total += current[1] - current[0]
            current = (a, b)
        elif b > current[1]:
            current = (current[0], b)
    if current is not None:
        total += current[1] - current[0]
    return total


def _contained_unit_indexes(group: list[_ClipUnit]) -> set[int]:
    """他のクリップに丸ごと包含されるクリップの位置を返す (ae-eval7 clip-plan7-01)。

    区間の順 (開始昇順) で走査し、それまでに見た最大終端が自分の終端以上なら
    包含されている。同じ区間どうし (端が揃う・完全一致) はどちらも包含しない
    (外側が内側を途中で終わらせない限り和集合が減らないため)。
    """
    order = sorted(range(len(group)), key=lambda i: (group[i].start, -group[i].end))
    contained: set[int] = set()
    best_start: float | None = None
    best_end = -math.inf
    for index in order:
        unit = group[index]
        if (
            best_start is not None
            and best_end >= unit.end
            and (best_start < unit.start or best_end > unit.end)
        ):
            contained.add(index)
        if best_start is None or unit.end > best_end:
            best_start = unit.start
            best_end = unit.end
    return contained


def _split_overlaps(units: list[_ClipUnit]) -> list[_ClipUnit]:
    """重なりを中点で分ける。ただし映像が失われない組に限る (ae-eval6 X1)。

    規則 (判断点 1 (a)):

    1. 同じ試合のクリップを**守る区間** (core) の順に並べ、その順で隣り合う
       組だけを対象にする。開始時刻順で並べ替えながら全組を検査すると、
       分割で後ろの開始が間のクリップを越えて順序が逆転し、かえって
       隣り合わない組が重なったまま残る (ae-eval6 X1)。
       他のクリップに丸ごと包含されるクリップ (短い手動範囲など) は隣接の
       判定から外し、その両隣を隣り合う組として調べる (ae-eval7 clip-plan7-01)。
    2. 双方の守る区間を保てる境界 (`_overlap_boundary`) があり、分割前後で
       和集合が変わらず、両方のクリップが正幅のときだけ採用する。和集合が
       減る (内側が外側の途中で終わる厳密な包含・守る区間の重なり) 組は
       分けずに重なったまま残す。守る区間が 0 幅の組は境界を 1 センチ秒
       ずらすか分割しない (ADV-04)。
    3. 収束するまで繰り返す。採用した分割は必ず幅の合計を減らすので停止する。

    映像は失われない。重なりが残るのは、和集合が減る包含・守る区間の重なり
    の場合に限る。
    """
    groups: dict[int, list[_ClipUnit]] = {}
    for unit in units:
        groups.setdefault(unit.match_index, []).append(unit)
    for group in groups.values():
        group.sort(key=lambda u: (u.core_start, u.core_end, u.start, u.end))
        changed = True
        while changed:
            changed = False
            contained = _contained_unit_indexes(group)
            active = [u for i, u in enumerate(group) if i not in contained]
            adjacent_pairs: list[tuple[_ClipUnit, _ClipUnit]] = [
                (group[i], group[i + 1]) for i in range(len(group) - 1)
            ]
            bridge_pairs: list[tuple[_ClipUnit, _ClipUnit]] = [
                (active[i], active[i + 1]) for i in range(len(active) - 1)
            ]
            ordered_pairs = adjacent_pairs + bridge_pairs
            seen_pairs: set[tuple[int, int]] = set()
            for a, b in ordered_pairs:
                key = (id(a), id(b))
                if key in seen_pairs:
                    continue
                seen_pairs.add(key)
                if a.end <= b.start:
                    continue
                boundary = _overlap_boundary(
                    a.start,
                    a.end,
                    a.core_start,
                    a.core_end,
                    b.start,
                    b.end,
                    b.core_start,
                )
                if boundary is None or (a.end == boundary and b.start == boundary):
                    continue
                before = _union_cents([(u.start, u.end) for u in group])
                old_a_end, old_b_start = a.end, b.start
                a.end = boundary
                b.start = boundary
                if (
                    not (a.end > a.start and b.end > b.start)
                    or _union_cents([(u.start, u.end) for u in group]) != before
                ):
                    a.end, b.start = old_a_end, old_b_start
                    continue
                changed = True
    out = list(units)
    out.sort(key=lambda item: (item.match_index, item.start, item.end))
    return out


def plan_highlight_clips(
    events: Iterable[object],
    matches: Iterable[object],
    highlights: Iterable[object] | None,
    *,
    pre: float = DEFAULT_PRE_SECONDS,
    post: float = DEFAULT_POST_SECONDS,
    top: int | None = None,
) -> ClipPlan:
    """``--rank`` 用のクリップ計画 (D-A(a) / #1229 R3、ae-eval4 N1/N4/N5)。

    1 ハイライト = 1 クリップにする。``plan_clips`` の ``max(gap, pre + post)``
    束ねを使わないので、前後秒数を短くしても **1 つの見せ場が複数クリップへ
    割れない** (上位 N 件が同じ見せ場の断片で埋まらない)。

    - **手動範囲 (判断点 1 (a))**: ハイライトに ``clip_start`` / ``clip_end`` の
      イベントが 1 件でもあれば、そのハイライトのクリップを手動範囲の**包絡**
      (最初の開始から最後の終了) に置き換える。包絡の外にある同じハイライトの
      イベントは書かず、``excluded_events`` で返す (ae-eval4 N5)。
    - **重なりの分割 (判断点 1 (a))**: 守る区間 (core) の順で隣り合う組だけを、
      双方の守る区間を保てる境界 (中点を守る区間で挟んだ秒数) で分ける。
      ただし分割前後で区間の和集合が変わらない (映像が失われない) ときだけ。
      包含されるクリップは隣接判定から外し、和集合が減る厳密な包含・守る
      区間の重なりは分けずに重なったまま残す (ae-eval4 N1 / ae-eval5 M3 /
      ae-eval6 X1 / ae-eval7 clip-plan7-01)。
    - **上位 N の選択 (判断点 2 (a))**: ``top`` があれば分割の前に上位 N 本を
      選び、選んだ N 本の中だけで重なりを分ける (ae-eval4 N4)。
    - どのハイライトにも属さないイベントは個別クリップにする (スコア 0)。
    """
    if top is not None and top < 1:
        raise ValueError("top must be >= 1")
    spans = _match_spans(matches)
    # position -> (match_index, start, end, signal_id, explicit, event_start, event_end)
    records: dict[int, tuple[int, float, float, str, bool, float, float]] = {}
    outside = 0
    for position, event in enumerate(events, start=1):
        if not isinstance(event, Mapping):
            outside += 1
            continue
        timestamp = _finite_seconds(event.get("timestamp"))
        raw_end = event.get("end")
        end = _finite_seconds(timestamp if raw_end is None else raw_end)
        signal_id = event.get("signal_id")
        match_index = _match_index(event.get("match_index"))
        if (
            timestamp is None
            or end is None
            or not isinstance(signal_id, str)
            or not signal_id
            or match_index is None
            or match_index not in spans
        ):
            outside += 1
            continue
        start_s = timestamp
        event_end = max(end, start_s)
        end_s = event_end
        explicit = False
        clip_start = _finite_seconds(event.get("clip_start"))
        clip_end = _finite_seconds(event.get("clip_end"))
        if clip_start is not None and clip_end is not None and clip_end > clip_start:
            # ae-eval4 N17: 手動範囲が試合区間と交わらないなら無効として扱う
            # (クランプで 0 幅になりクリップが作れず、同じ場面が個別クリップに
            # 割れるのを防ぐ)。
            span_start, span_end = spans[match_index]
            if max(0.0, span_start, clip_start) < min(span_end, clip_end):
                start_s, end_s = clip_start, clip_end
                explicit = True
        records[position] = (
            match_index,
            start_s,
            end_s,
            signal_id,
            explicit,
            timestamp,
            event_end,
        )

    def _unit(
        match_index: int,
        start_s: float,
        end_s: float,
        signal_ids: list[str],
        positions: list[int],
        *,
        explicit: bool,
    ) -> _ClipUnit | None:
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
        return _ClipUnit(
            match_index=match_index,
            start=start,
            end=end,
            signal_ids=tuple(sorted(set(signal_ids))),
            positions=tuple(sorted(int(p) for p in positions)),
            core_start=clamped_core_start,
            core_end=clamped_core_end,
        )

    units: list[_ClipUnit] = []
    covered: set[int] = set()
    for highlight in highlights or ():
        # ae-eval4 N21: 同じイベントが複数のハイライトに属する場合は、先に
        # 処理したハイライトが取得し、重複クリップを出さない (GUI の鏡と一致)。
        raw_positions = []
        seen_positions: set[int] = set()
        for p in getattr(highlight, "event_positions", ()):
            if (
                isinstance(p, int)
                and p in records
                and p not in covered
                and p not in seen_positions
            ):
                seen_positions.add(p)
                raw_positions.append(p)
        if not raw_positions:
            continue
        by_match: dict[int, list[int]] = {}
        for position in raw_positions:
            by_match.setdefault(records[position][0], []).append(position)
        for match_index, positions in by_match.items():
            explicit_positions = [p for p in positions if records[p][4]]
            if explicit_positions:
                # 判断点 1 (a): 手動範囲の包絡で場面のクリップを置き換える。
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
                if unit is not None:
                    unit.excluded_events = tuple(
                        sorted(
                            (p, records[p][5])
                            for p in positions
                            if records[p][5] < unit.start or records[p][6] > unit.end
                        )
                    )
                    excluded_set = {p for p, _ in unit.excluded_events}
                    unit.signal_ids = tuple(
                        sorted(
                            {records[p][3] for p in positions if p not in excluded_set}
                        )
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

    for (
        position,
        (match_index, start_s, end_s, signal_id, explicit, _event_start, _event_end),
    ) in records.items():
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

    units.sort(key=lambda item: (item.match_index, item.start, item.end))

    if top is not None:
        # スコアは highlights[] から位置ごとの最大を引く (rank_clips と同じ)。
        best_by_position: dict[int, float] = {}
        for highlight in highlights or ():
            for position in getattr(highlight, "event_positions", ()):
                if not isinstance(position, int):
                    continue
                score_value = getattr(highlight, "score", 0.0)
                previous = best_by_position.get(position)
                if previous is None or score_value > previous:
                    best_by_position[position] = score_value
        unit_scores = [
            max(
                (best_by_position.get(position, 0.0) for position in unit.positions),
                default=0.0,
            )
            for unit in units
        ]
        order = sorted(
            range(len(units)),
            key=lambda i: (
                -unit_scores[i],
                units[i].match_index,
                units[i].start,
                units[i].end,
                i,
            ),
        )
        chosen = sorted(order[:top])
        units = [units[i] for i in chosen]

    units = _split_overlaps(units)
    units.sort(key=lambda item: (item.match_index, item.start, item.end))
    plan = tuple(
        Clip(
            index=index,
            match_index=unit.match_index,
            start=unit.start,
            end=unit.end,
            signal_ids=unit.signal_ids,
            event_indexes=unit.positions,
            excluded_events=unit.excluded_events,
        )
        for index, unit in enumerate(units, start=1)
    )
    return ClipPlan(
        clips=plan,
        outside_events=outside,
        merged_events=sum(
            max(0, len(clip.event_indexes) - len(clip.excluded_events) - 1)
            for clip in plan
        ),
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
