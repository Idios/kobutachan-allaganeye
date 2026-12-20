"""``allaganeye clips`` Typer command (#135 / #1050 Phase A)。

`allaganeye indicators` が metadata.json に書いた `events[]` を、**前後マージン付きの
切り抜きクリップ**へ変換して元録画から書き出す。切り出しは ``export`` と同じ
`export_matches` (並列 / encoder fallback / path sandbox) を再利用する。

決定事項 (Idios 判断 2026-11-16):

- 既定は ``--codec copy`` (無劣化・キーフレーム丸め)。``--codec h264`` で再エンコード
- 束ね幅は ``max(gap, pre + post)`` 秒 (既定 ``max(0, 20) = 20``)。前後マージンを
  付けた区間が重なるイベントは自動で 1 本になる。``--gap`` は、それより広く
  まとめたいときだけ使う (既定 0、#1229 R4)
- ``--rank`` は **1 ハイライト = 1 クリップ**で計画する。前後秒数を短くしても同じ
  見せ場が上位 N を 2 本食わない (#1229 R3)。手動範囲があるハイライトはその範囲の
  包絡（最初の開始から最後の終了）に置き換え、包絡の外にある同じハイライトの
  イベントは書かない（件数と時刻を警告する、ae-eval4 N5）。同じ試合で重なる
  クリップは、守る区間（イベント区間 / 手動範囲）の順に並べ、他のクリップに
  丸ごと包含されるクリップを除いた隣り合う組を対象に、双方の守る区間を保てる
  境界（重なる部分の中点を守る区間の端で挟んだ秒数）で、分割前後の和集合が
  変わらないときだけ分割する（和集合が減る厳密な包含・守る区間の重なり・
  隣り合わない組は分けずに重なったまま残し、端が揃う包含・同一区間は分ける。
  0 幅の守る区間は境界を 1 センチ秒ずらすか分けない。ae-eval4 N1 / ae-eval5 M3 /
  ae-eval6 X1 / ae-eval7 clip-plan7-01 / ADV-04）。``--top`` では選んだ N 本の中だけで重なりを分ける
  （ae-eval4 N4）。
  ``--rank`` は ``--gap`` を使わない。``--rank`` は ``--window`` と併用でき、
  ``--event-index`` は ``--top`` と併用可（``--window`` とは組み合わせられない）
- 前後マージンは `--pre` / `--post` (既定 10 秒ずつ)
- 範囲は試合区間にクランプする
"""

from __future__ import annotations

import math
import signal
import sys
import threading
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Annotated, Any

import typer

from allaganeye.detection.format import format_hms
from allaganeye.detection.metadata_writer import read_metadata, resolve_source_path
from allaganeye.exceptions import (
    AllaganEyeError,
    ConfigValidationError,
    InputFileError,
    MetadataConflictError,
)
from allaganeye.export.clips import (
    DEFAULT_GAP_SECONDS,
    DEFAULT_POST_SECONDS,
    DEFAULT_PRE_SECONDS,
    Clip,
    ClipPlan,
    _finite_seconds,
    _match_index,
    filter_clips,
    plan_clips,
    plan_highlight_clips,
)
from allaganeye.export.encoder import enumerate_h264_encoders
from allaganeye.export.paths import (
    display_os_error,
    os_path as _os_path,
    path_error_note,
)
from allaganeye.export.pool import ExportMatch, export_matches, resolve_output_paths
from allaganeye.export.schema import ExportSummary, ProgressEvent
from allaganeye.export.wire import WireWriter
from allaganeye.highlights.selection import (
    highlights_from_events,
    load_highlights,
    rank_clips,
)

DEFAULT_NAME_PATTERN = "clip_{idx:03}_{type}_{start}.mp4"
"""既定のファイル名。`{idx}` はクリップ番号 (1 始まり)。"""

CLIP_CODECS = ("copy", "h264")
"""`--codec` の受理値。"""


def _require_non_negative(name: str, value: float) -> float:
    if not math.isfinite(value) or value < 0:
        raise ConfigValidationError(
            f"{name} must be a finite number >= 0, got {value!r}"
        )
    return float(value)


def _mtime_ms(path: Path) -> int | None:
    """mtime を ms で返す (取れなければ None)。GUI の `loadedMtimeMs` と同じ基準。"""
    try:
        return path.stat().st_mtime_ns // 1_000_000
    except OSError:
        return None


def _guard_read_mtime(
    metadata_path: Path,
    expected_mtime: int | None,
    before: int | None,
    after: int | None,
) -> None:
    """GUI が見ていた metadata.json を読んでいることを read の**前後**で確かめる。

    `clips` は読み取り専用だが、`--event-index` は `events[]` の**並び位置**なので、
    GUI がロードした後で別プロセスが `events[]` を書き換えると、別のイベントを
    切り抜き（--overwrite 併用時は無関係のクリップを溃し）得る。read の前後で
    同じ mtime であることまで見れば、計画に使った payload が照合した時点の内容と
    一致することが保証できる。

    `expected_mtime` 未指定 (CLI 単体) では何もしない。
    """
    if expected_mtime is None:
        return
    if before != expected_mtime or after != expected_mtime:
        raise MetadataConflictError(
            f"metadata.json changed on disk (expected mtime {expected_mtime}, "
            f"got {before} -> {after}); reload the metadata before cutting clips"
        )


def load_clip_plan(
    metadata_path: Path,
    *,
    pre: float,
    post: float,
    gap: float,
    event_indexes: Sequence[int] | None = None,
    expected_mtime: int | None = None,
    rank: bool = False,
    top: int | None = None,
    window: float | None = None,
) -> tuple[dict[str, Any], ClipPlan]:
    """metadata.json を読み、クリップ計画まで作る (ffmpeg は起動しない)。

    ``rank`` / ``top`` / ``window`` は #135 のスコア駆動選択。``top`` と
    ``window`` は ``rank`` を含意する。``event_indexes`` (手動 1 件) は
    ``--rank``（および ``--top``）と併用すると「そのイベントを含むハイライト単位の
    クリップ」を rank の番号を保って 1 本だけ計画する (``--window`` とは排他、exit 5)。
    """
    _require_non_negative("--pre", pre)
    _require_non_negative("--post", post)
    _require_non_negative("--gap", gap)
    if top is not None and top < 1:
        raise ConfigValidationError(f"--top must be >= 1, got {top}")
    if window is not None:
        _require_non_negative("--window", window)
    if event_indexes is not None and event_indexes and window is not None:
        raise ConfigValidationError("--event-index cannot be combined with --window")
    if top is not None or window is not None:
        rank = True
    for index in event_indexes or ():
        if index < 1:
            raise ConfigValidationError(
                f"--event-index must be >= 1 (1-based position in events[]), got {index}"
            )

    before = _mtime_ms(metadata_path)
    payload = read_metadata(metadata_path)
    after = _mtime_ms(metadata_path)
    _guard_read_mtime(metadata_path, expected_mtime, before, after)
    events = payload.get("events")
    if not isinstance(events, list) or not events:
        raise InputFileError(
            f"{metadata_path} has no events; run "
            f"`allaganeye indicators {metadata_path}` first "
            "(L4 events are required to plan clips)"
        )
    matches = payload.get("matches")
    if matches is None:
        matches = []
    if not isinstance(matches, list):
        # 手編集された metadata。ここで弾かないと planner で TypeError になり
        # 入力エラー (exit 2) ではなく汎用失敗 (exit 1) に落ちる。
        raise InputFileError(
            f"{metadata_path}: 'matches' must be a list, got {type(matches).__name__}"
        )
    if rank:
        # #135: `--window` 指定時は events から再計算する。未指定なら
        # metadata の highlights[] を使い、無い / 壊れている場合だけ既定窓で
        # 計算する (旧 metadata との互換)。
        highlights = (
            highlights_from_events(events, window_seconds=window)
            if window is not None
            else load_highlights(payload, events)
        )
        if highlights is None:
            highlights = highlights_from_events(events)
        # #1229 R3 (D-A(a)): rank は「1 ハイライト = 1 クリップ」で計画し、
        # 前後秒数を短くしても同じ見せ場が上位 N を 2 本食わないようにする。
        # ae-eval4 N4 (判断点 2 (a)): --top は分割前に上位 N 本を選び、選んだ
        # N 本の中だけで重なりを分ける。--top + --event-index は同じ N の計画から
        # 1 本だけ書き出す (rank 番号のファイル名を保つ)。
        plan = plan_highlight_clips(
            events, matches, highlights, pre=pre, post=post, top=top
        )
        plan = rank_clips(plan, highlights)
        if event_indexes is not None and event_indexes:
            plan = filter_clips(plan, event_indexes)
    else:
        plan = plan_clips(events, matches, pre=pre, post=post, gap=gap)
        if event_indexes is not None and event_indexes:
            # GUI の「選択した 1 件だけ切り抜く」(#1131 Q2 C)。索引は `events[]` の
            # 1 始まり位置で、束ねられた仲間も含めて 1 本まるごと切り抜く。
            plan = filter_clips(plan, event_indexes)
    return payload, plan


def _clip_matches(clips: Sequence[Clip]) -> list[ExportMatch]:
    """クリップ計画を `export_matches` の入力へ写す。"""
    return [
        ExportMatch(
            index=clip.index,
            start=clip.start,
            end=clip.end,
            type_label=clip.type_label,
        )
        for clip in clips
    ]


def _string_list(value: object) -> list[str]:
    """metadata 由来の「文字列の配列」を安全に読む (壊れていれば空扱い)。

    `system_info` は GUI / 手編集で壊れうる。`list(1)` の TypeError や
    `None.lower()` の AttributeError をここで閉じ込める。
    """
    if not isinstance(value, list):
        return []
    return [item for item in value if isinstance(item, str)]


def _event_missing_reason(
    payload: Mapping[str, Any],
    index: int,
    *,
    rank: bool,
    top: int | None,
    pre: float = DEFAULT_PRE_SECONDS,
    post: float = DEFAULT_POST_SECONDS,
    gap: float = DEFAULT_GAP_SECONDS,
    window: float | None = None,
) -> str:
    """`--event-index` がクリップにならなかった理由を分類する (ae-eval5 clip-plan-03/05)。"""
    events = payload.get("events")
    count = len(events) if isinstance(events, list) else 0
    if not isinstance(events, list) or index < 1 or index > count:
        return f"--event-index ({index}) is out of range (events[] has {count} entries)"
    event = events[index - 1]
    if not isinstance(event, Mapping):
        return f"--event-index ({index}) does not point to a valid event"
    # ae-eval6 N19: planner と同じ受理規則を先に判定する。壊れたイベントは
    # --top を増やしても書かれることがないので、top N 外と案内しない。
    signal_id = event.get("signal_id")
    timestamp = _finite_seconds(event.get("timestamp"))
    raw_end = event.get("end")
    event_end = _finite_seconds(timestamp if raw_end is None else raw_end)
    if (
        not isinstance(signal_id, str)
        or not signal_id
        or timestamp is None
        or event_end is None
    ):
        return f"--event-index ({index}) does not point to a valid event"
    match_index = _match_index(event.get("match_index"))
    span: tuple[float, float] | None = None
    matches = payload.get("matches")
    if isinstance(matches, list) and match_index is not None:
        for match in matches:
            if not isinstance(match, Mapping) or match.get("index") != match_index:
                continue
            start = match.get("start_time")
            end = match.get("end_time")
            if (
                isinstance(start, (int, float))
                and not isinstance(start, bool)
                and isinstance(end, (int, float))
                and not isinstance(end, bool)
                and math.isfinite(float(start))
                and math.isfinite(float(end))
                and float(end) > float(start)
            ):
                span = (float(start), float(end))
                break
    if span is None:
        return f"--event-index ({index}) is outside any match interval"
    # 手動範囲が試合区間と交わらない場合は planner が無効として自動範囲に戻す
    # (N17)。したがってここでは理由にしない。
    # ae-eval7 clip-plan7-02: トップ無しで計画しても入らないイベント (0 幅に
    # なる手動範囲・試合端の外など) に「--top を増やせ」と案内しない。
    match_list = matches if isinstance(matches, list) else []
    if rank:
        highlights = (
            highlights_from_events(events, window_seconds=window)
            if window is not None
            else load_highlights(dict(payload), events)
        )
        if highlights is None:
            highlights = highlights_from_events(events)
        full_plan = plan_highlight_clips(
            events, match_list, highlights, pre=pre, post=post, top=None
        )
    else:
        full_plan = plan_clips(events, match_list, pre=pre, post=post, gap=gap)
    if not any(index in clip.event_indexes for clip in full_plan.clips):
        return (
            f"--event-index ({index}) has no positive-width clip inside its "
            "match interval"
        )
    if rank and top is not None:
        return (
            f"--event-index ({index}) is not among the top {top} clips "
            "(increase --top or remove it)"
        )
    return f"--event-index ({index}) did not match any planned clip"


def run_clip_plan(
    plan: ClipPlan,
    payload: Mapping[str, Any],
    *,
    metadata_path: Path,
    output_dir: Path | None,
    codec: str,
    name_pattern: str,
    concurrency: int | None,
    overwrite: bool,
    emit: Callable[[dict[str, Any]], None],
    progress: Callable[[str], None],
    cancel_event: threading.Event,
    event_indexes: Sequence[int] | None = None,
    rank: bool = False,
    top: int | None = None,
    pre: float = DEFAULT_PRE_SECONDS,
    post: float = DEFAULT_POST_SECONDS,
    gap: float = DEFAULT_GAP_SECONDS,
    window: float | None = None,
) -> ExportSummary:
    """計画済みのクリップを書き出す。`AllaganEyeError` は呼び出し側が exit code に写す。"""
    if codec not in CLIP_CODECS:
        raise ConfigValidationError(
            f"--codec must be one of {', '.join(CLIP_CODECS)}, got {codec!r}"
        )
    if concurrency is not None and concurrency < 1:
        raise ConfigValidationError(f"--concurrency must be >= 1, got {concurrency!r}")

    source = resolve_source_path(payload, metadata_path)
    if plan.outside_events:
        progress(
            f"warning: {plan.outside_events} event(s) fall outside every match "
            "and were skipped (a clip range cannot be clamped to a match)"
        )
    if plan.merged_events:
        progress(f"{plan.merged_events} event(s) share a clip with other events")
    for clip in plan.clips:
        if not clip.excluded_events:
            continue
        times = ", ".join(
            format_hms(timestamp) for _, timestamp in clip.excluded_events
        )
        progress(
            f"note: {len(clip.excluded_events)} event(s) in the same highlight "
            f"fall outside the manual range of clip {clip.index:03d} and are "
            f"not written ({times})"
        )
    if not plan.clips:
        if event_indexes is not None and event_indexes:
            for index in event_indexes:
                progress(
                    "no clips to write: "
                    + _event_missing_reason(
                        payload,
                        index,
                        rank=rank,
                        top=top,
                        pre=pre,
                        post=post,
                        gap=gap,
                        window=window,
                    )
                )
        else:
            progress("no clips to write (no events inside match intervals)")
        summary = ExportSummary()
        emit(ProgressEvent.summary(summary).payload)
        return summary
    for index in event_indexes or ():
        for clip in plan.clips:
            if index in clip.event_indexes and any(
                position == index for position, _ in clip.excluded_events
            ):
                progress(
                    f"note: --event-index ({index}) is outside the manual range of "
                    f"clip {clip.index:03d} and that event is not included in the clip"
                )

    target_dir = (
        output_dir if output_dir is not None else metadata_path.parent / "clips"
    )

    raw_sys_info = payload.get("system_info")
    sys_info = raw_sys_info if isinstance(raw_sys_info, Mapping) else {}
    slots = enumerate_h264_encoders(
        vendors=_string_list(sys_info.get("gpu_vendors_available")),
        preference=_string_list(sys_info.get("vendor_preference"))
        or ["nvidia", "amd", "intel"],
        gpu_models=_string_list(sys_info.get("gpu")),
    )
    if codec == "copy":
        # copy はエンコーダを使わない。並列にしても同じ入力の I/O を奪い合うだけ。
        slots = slots[:1]
    elif concurrency is not None:
        slots = slots[:concurrency]

    matches = _clip_matches(plan.clips)
    # ffmpeg を 1 本も起動する前に sandbox を検証する (export と同じ二段構え)。
    paths = resolve_output_paths(
        matches, name_pattern, output_dir=target_dir, source_video=source
    )
    # 既定では既存ファイルを置き換えない。書き出し側 (ffmpeg_runner) は長い
    # Windows パスを `\\?\` 付きで扱うので、既存確認とディレクトリ作成も同じ
    # 変換を通す (ae-eval5 M1)。
    existing = [path for path in paths if _os_path(path).exists()]
    if existing and not overwrite:
        raise ConfigValidationError(
            f"{len(existing)} clip output(s) already exist (e.g. {existing[0]}); "
            "pass --overwrite to replace them, or choose another --output-dir."
        )
    try:
        _os_path(target_dir).mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        # `-o` が既存ファイル / 祖先がファイル / 書込み不可などは CLI の入力エラーに
        # 写す。ここで OSError を漏らすと traceback + exit 1 になり、`--json` の
        # 呼び手 (GUI) には何も返らない。
        detail = (
            f"cannot create output directory {target_dir}: "
            f"{display_os_error(exc)}{path_error_note(target_dir, exc)}"
        )
        raise ConfigValidationError(detail) from exc

    summary = export_matches(
        matches=matches,
        slots=slots,
        source_video=source,
        output_dir=target_dir,
        codec=codec,
        name_pattern=name_pattern,
        progress_cb=lambda event: emit(event.payload),
        cancel_event=cancel_event,
    )
    emit(ProgressEvent.summary(summary).payload)
    return summary


def register(app: typer.Typer) -> None:
    """Wire the clips command onto ``app`` (called from cli.py)."""

    @app.command(name="clips")
    def clips(
        metadata_path: Annotated[
            Path,
            typer.Argument(
                exists=False,
                help="Path to metadata.json that already has L4 `events`.",
            ),
        ],
        output_dir: Annotated[
            Path | None,
            typer.Option(
                "--output-dir",
                "-o",
                help="Directory for the clip files (default: <metadata dir>/clips).",
            ),
        ] = None,
        pre: Annotated[
            float,
            typer.Option(
                "--pre",
                help=f"Seconds before the event (default {DEFAULT_PRE_SECONDS}).",
            ),
        ] = DEFAULT_PRE_SECONDS,
        post: Annotated[
            float,
            typer.Option(
                "--post",
                help=f"Seconds after the event (default {DEFAULT_POST_SECONDS}).",
            ),
        ] = DEFAULT_POST_SECONDS,
        gap: Annotated[
            float,
            typer.Option(
                "--gap",
                help=(
                    "Effective merge threshold is max(gap, pre + post): events "
                    "whose margined windows overlap already become one clip. "
                    "Raise this to merge even farther apart. Ignored with --rank."
                ),
            ),
        ] = DEFAULT_GAP_SECONDS,
        codec: Annotated[
            str,
            typer.Option(
                "--codec",
                help=(
                    "'copy' (lossless, keyframe-snapped) or 'h264' "
                    "(re-encode, frame-exact boundaries)."
                ),
            ),
        ] = "copy",
        name_pattern: Annotated[
            str,
            typer.Option(
                "--name-pattern",
                help="Tokens: {idx}, {idx:03}, {type}, {start}, {date}.",
            ),
        ] = DEFAULT_NAME_PATTERN,
        concurrency: Annotated[
            int | None,
            typer.Option(
                "--concurrency",
                help="Max parallel encoders for --codec h264 (default: all slots).",
            ),
        ] = None,
        event_indexes: Annotated[
            list[int] | None,
            typer.Option(
                "--event-index",
                help=(
                    "Cut only the clip that contains this 1-based events[] position "
                    "(repeatable). Omit to cut every clip. With --rank, cuts the "
                    "highlight-unit clip containing that event (keeps its rank number)."
                ),
            ),
        ] = None,
        rank: Annotated[
            bool,
            typer.Option(
                "--rank",
                help=(
                    "Plan one clip per L6 highlight (manual ranges replace the "
                    "highlight's clip with their envelope; overlapping clips "
                    "split at a midpoint only for neighboring clips in protected "
                    "range order, skipping clips contained in another clip, and "
                    "only when both keep their protected range and the union of "
                    "windows is unchanged), "
                    "order by highlight score (descending) and renumber from 1. "
                    "Changes the clip plan, not just the order; --gap is ignored. "
                    "Can be combined with --top and --window; --event-index can "
                    "be combined with --top (not with --window)."
                ),
            ),
        ] = False,
        top: Annotated[
            int | None,
            typer.Option(
                "--top",
                help=(
                    "Keep only the top N clips by highlight score (implies --rank). "
                    "Overlaps are split only among the selected N. N must be >= 1."
                ),
            ),
        ] = None,
        window: Annotated[
            float | None,
            typer.Option(
                "--window",
                help=(
                    "Recompute L6 scores from events[] with this streak window in "
                    "seconds (implies --rank). Omit to use metadata.highlights[] or "
                    "the default 10 s."
                ),
            ),
        ] = None,
        expected_mtime: Annotated[
            int | None,
            typer.Option(
                "--expected-mtime",
                help=(
                    "Refuse to plan (exit 6) when metadata.json's mtime differs from "
                    "this ms value. The GUI uses it so --event-index cannot resolve "
                    "an event that changed on disk after it was displayed."
                ),
            ),
        ] = None,
        overwrite: Annotated[
            bool,
            typer.Option(
                "--overwrite",
                help=(
                    "Replace clips that already exist at the rendered paths. "
                    "Without this, an existing output aborts the run (exit 5)."
                ),
            ),
        ] = False,
        json_output: Annotated[
            bool,
            typer.Option(
                "--json",
                help="Emit JSON Lines on stdout (same wire shape as `export`).",
            ),
        ] = False,
        quiet: Annotated[
            bool,
            typer.Option("--quiet", help="Suppress progress output."),
        ] = False,
    ) -> None:
        """Cut highlight clips around L4 events (KO / ASSIST)."""

        if json_output and quiet:
            raise typer.BadParameter("--json and --quiet are mutually exclusive")

        writer: WireWriter | None = None
        if json_output:
            reconfigure = getattr(sys.stdout, "reconfigure", None)
            if callable(reconfigure):
                reconfigure(encoding="utf-8")
            writer = WireWriter(stream=sys.stdout)

        by_index: dict[int, Clip] = {}

        def emit(payload: dict[str, Any]) -> None:
            if writer is not None:
                writer.emit(ProgressEvent(payload))

        def progress(message: str) -> None:
            if not json_output and not quiet:
                typer.echo(message, err=True)

        def human_progress(payload: dict[str, Any]) -> None:
            if quiet:
                return
            kind = payload.get("type")
            if kind == "result":
                clip = by_index.get(payload["match_index"])
                where = ""
                if clip is not None:
                    where = (
                        f"{format_hms(clip.start)}-{format_hms(clip.end)} "
                        f"{clip.type_label} {clip.duration:.1f}s "
                    )
                suffix = ""
                if (
                    clip is not None
                    and clip.rank is not None
                    and clip.score is not None
                ):
                    suffix = f" score={clip.score:.3f} rank={clip.rank}"
                typer.echo(
                    f"[OK] clip {payload['match_index']:03d} {where}"
                    f"-> {Path(str(payload['output_path']))} "
                    f"({codec if codec == 'copy' else payload['encoder_used']})"
                    f"{suffix}"
                )
            elif kind == "error":
                typer.echo(
                    f"[FAIL] clip {payload['match_index']:03d}: "
                    f"{payload['error_message']}",
                    err=True,
                )
            elif kind == "fallback":
                typer.echo(
                    f"[fallback] clip {payload['match_index']:03d}: "
                    f"{payload['fallback_from']} -> {payload['fallback_to']}",
                    err=True,
                )

        emitter = emit if json_output else human_progress

        cancel_event = threading.Event()
        original_handler = signal.getsignal(signal.SIGINT)
        signal.signal(signal.SIGINT, lambda signum, frame: cancel_event.set())
        summary: ExportSummary | None = None
        try:
            payload, plan = load_clip_plan(
                metadata_path,
                pre=pre,
                post=post,
                gap=gap,
                event_indexes=event_indexes,
                expected_mtime=expected_mtime,
                rank=rank,
                top=top,
                window=window,
            )
            if (
                top is not None
                and (event_indexes is None or not event_indexes)
                and len(plan.clips) < top
            ):
                progress(
                    f"note: --top {top} requested, but only {len(plan.clips)} "
                    "clip(s) are available (highlights without usable events are skipped)"
                )
            by_index.update({clip.index: clip for clip in plan.clips})
            summary = run_clip_plan(
                plan,
                payload,
                metadata_path=metadata_path,
                output_dir=output_dir,
                codec=codec,
                name_pattern=name_pattern,
                concurrency=concurrency,
                overwrite=overwrite,
                emit=emitter,
                progress=progress,
                cancel_event=cancel_event,
                event_indexes=event_indexes,
                rank=rank or top is not None or window is not None,
                top=top,
                pre=pre,
                post=post,
                gap=gap,
                window=window,
            )
        except AllaganEyeError as e:
            if writer is not None:
                writer.emit(ProgressEvent({"type": "error", "message": str(e)}))
            progress(f"Error: {e}")
            raise typer.Exit(code=e.exit_code) from None
        finally:
            signal.signal(signal.SIGINT, original_handler)

        if summary is None:  # pragma: no cover - AllaganEyeError path raises above
            raise typer.Exit(code=1)
        if summary.cancelled:
            raise typer.Exit(code=130)
        if summary.failure:
            raise typer.Exit(code=1)


__all__ = [
    "CLIP_CODECS",
    "DEFAULT_NAME_PATTERN",
    "load_clip_plan",
    "register",
    "run_clip_plan",
]
