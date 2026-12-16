"""Parallel match-export orchestrator (#761).

Starts N workers via ThreadPoolExecutor; each worker pulls matches from a
shared queue and launches one ffmpeg via run_export_attempt. cancel_event
propagates to workers and kills in-flight ffmpeg processes. See spec section 4.4.
"""

from __future__ import annotations

import math
import os
import re
import threading
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from datetime import datetime, UTC
from pathlib import Path
from queue import Empty, Queue

from allaganeye.exceptions import ConfigValidationError
from allaganeye.export.encoder import EncoderSlot, H264Encoder
from allaganeye.export.ffmpeg_runner import run_export_attempt
from allaganeye.export.paths import os_path, resolve_for_check
from allaganeye.export.schema import (
    ExportError,
    ExportResult,
    ExportSummary,
    ProgressEvent,
)


@dataclass(frozen=True)
class ExportMatch:
    """Single match to export. Mirrors metadata.json matches[] entry."""

    index: int
    start: float
    end: float
    type_label: str  # "match" / "non_fl" / etc. -- used by name_pattern
    video_filter: str | None = (
        None  # #481: optional ffmpeg -vf filter string (minimap crop etc.)
    )


def _format_filename(m: ExportMatch, pattern: str) -> str:
    """Render the output filename per ``pattern``.

    Tokens: ``{idx}`` / ``{idx:03}`` / ``{type}`` / ``{start}`` / ``{date}``.
    Mirrors gui/src/utils/filename.ts ``formatMatchFilename`` (#932).
    """
    start_disp = _format_start_for_filename(m.start)
    today = datetime.now(UTC).strftime("%Y-%m-%d")
    out = pattern
    out = out.replace("{idx:03}", f"{m.index:03d}")
    out = out.replace("{idx}", str(m.index))
    out = out.replace("{type}", m.type_label)
    out = out.replace("{start}", start_disp)
    out = out.replace("{date}", today)
    return out


def _format_start_for_filename(seconds: float) -> str:
    """H-MM-SS / MM-SS form (`:` is invalid in Windows filenames).

    Mirrors gui/src/utils/filename.ts ``formatStartForFilename`` so the GUI
    preview and the CLI's actual output agree past the 1-hour mark
    (audit P2-20). Non-finite / negative inputs clamp to 0.
    """
    if not math.isfinite(seconds) or seconds < 0:
        seconds = 0.0
    total = int(seconds)
    h = total // 3600
    m = (total % 3600) // 60
    s = total % 60
    if h > 0:
        return f"{h}-{m:02d}-{s:02d}"
    return f"{m:02d}-{s:02d}"


_IS_WINDOWS = os.name == "nt"
"""Platform switch for the Windows-specific name rules below.

A module constant rather than an inline ``os.name`` test so those rules can be
exercised on every platform: CI runs pytest on ubuntu only, which would
otherwise make every Windows-gated test in this module a silent no-op there.
"""


_WIN32_RESERVED_NAMES = frozenset(
    {"CON", "PRN", "AUX", "NUL"}
    | {f"COM{i}" for i in range(1, 10)}
    | {f"LPT{i}" for i in range(1, 10)}
)
"""Win32 reserved device names (#937 (a)).

``NUL`` / ``CON`` / ``PRN`` / ``AUX`` / ``COM1-9`` / ``LPT1-9`` are reserved
by the Win32 namespace: device-name parsing routes the name to the device
instead of a directory entry, so writing to it is not a file operation -- it
can "succeed" with no output file at all (the ``#937`` observation behind this
guard) or fail outright depending on which API opens it (CPython's own
``open()`` was measured to create a real zero-byte file on one build, which is
why this is a *name* validation, not a behavioural premise). Either way the
name is not a usable file name, so it is blocked up front next to the ``:``
ADS rule rather than folded into the identity key.

Only the bare name (after Win32's trailing-dot/space trim) is reserved:
``NUL.mp4`` measured as an ordinary file on Windows (#937), so an extension
keeps the name legal.
"""


def _render_and_sandbox(
    m: ExportMatch,
    pattern: str,
    *,
    output_dir: Path,
    source_video: Path,
) -> tuple[str, Path, Path]:
    """Shared body of the two public resolvers.

    Returns ``(rendered, candidate, resolved)``:

    * ``rendered``  -- the pattern with its tokens substituted (for messages)
    * ``candidate`` -- ``output_dir / rendered``, i.e. what ffmpeg is handed
    * ``resolved``  -- the normalised absolute path, i.e. the file's *identity*

    ``resolved`` is returned rather than recomputed by the caller on purpose.
    A second ``candidate.resolve()`` would sit outside this function's
    ``try``/``except``, so an OSError there would escape as an exit-1 traceback
    instead of the mapped exit 5; it would also open a fresh TOCTOU window in
    which a symlink could change between the two calls. Resolve once.
    """
    rendered = _format_filename(m, pattern)
    candidate = output_dir / rendered
    try:
        # ae-eval6 X2: 書き込み (os_path) と同じ変換で解決してから比べる。
        # 素の resolve() は 260 文字超でジャンクションをたどらない。
        root = resolve_for_check(output_dir)
        resolved = resolve_for_check(candidate)
        source = resolve_for_check(source_video)
    except (OSError, ValueError) as e:  # invalid chars / NUL byte / bad drive
        raise ConfigValidationError(
            f"--name-pattern produced an unusable output path {rendered!r}: {e}"
        ) from e

    if resolved == root or not resolved.is_relative_to(root):
        where = (
            f"the output directory itself ({root})"
            if resolved == root
            else f"{resolved} (outside {root})"
        )
        raise ConfigValidationError(
            f"--name-pattern must stay inside the output directory: {rendered!r} "
            f"resolves to {where}. Remove '..' segments and "
            "absolute/drive-relative paths (note: the {type} token is taken "
            "verbatim from metadata.json)"
        )
    if resolved == source:
        raise ConfigValidationError(
            f"--name-pattern would overwrite the source video: {rendered!r} "
            f"resolves to {resolved}. Choose a different --output-dir or pattern"
        )
    # ``a.mp4::$DATA`` is NTFS alternate-data-stream syntax: it writes ``a.mp4``
    # while staying a distinct string *and* a distinct resolved path, so it
    # slips past both the duplicate check and _identity_key. Rather than fold
    # yet another piece of Win32 syntax into the key, constrain the name: ':'
    # cannot occur in a Windows file or directory name at all, and its only
    # other meaning -- the drive separator -- lives in the anchor, which the
    # containment check above already covers. (Checked after containment so an
    # escaping pattern still reports the more specific escape message.)
    if _IS_WINDOWS and any(":" in part for part in resolved.parts[1:]):
        raise ConfigValidationError(
            f"--name-pattern produced an invalid Windows filename {rendered!r}: "
            "':' cannot appear in a file or directory name. Windows reads it as "
            "an NTFS alternate data stream and writes the file named before the "
            "':', so two matches can silently land on one file (note: the "
            "{type} token is taken verbatim from metadata.json)"
        )
    # #937 (a): reserved device names. ``NUL``/``CON``/``PRN``/``AUX``/
    # ``COM1-9``/``LPT1-9`` never create a file -- the write opens the device
    # and "succeeds" with zero output. Same shape as the ``:`` rule above:
    # any component below the anchor that, after Win32's trailing-dot/space
    # trim, is exactly a reserved name is rejected up front (cheap, certain).
    # An extension keeps the component legal (``NUL.mp4`` is an ordinary file).
    # ae-eval7 Codex P2: 一時ファイルの命名規則 (`.allaganeye-part.<name>.<12 hex>.part<suffix>`)
    # を最終名に使うと、同じ命名規則の古い完成品を次回の掃除が消してしまう。
    # 名前空間を予約名として拒否する (未リリースの #1132 で導入した規則)。
    final_part = rendered.replace("\\", "/").rsplit("/", 1)[-1]
    if re.match(r"^\.allaganeye-part\..+\.[0-9a-f]{12}\.part(?:\..*)?$", final_part):
        raise ConfigValidationError(
            f"--name-pattern produced a reserved temporary-file name {rendered!r}: "
            "names matching .allaganeye-part.<name>.<12 hex>.part<suffix> are "
            "reserved for in-progress exports. Choose another --name-pattern"
        )
    if _IS_WINDOWS:
        for part in rendered.replace("\\", "/").split("/"):
            if not part or not part.strip(". "):
                continue
            if part.endswith(".") or part.endswith(" "):
                raise ConfigValidationError(
                    f"--name-pattern produced an invalid Windows filename "
                    f"{rendered!r}: component {part!r} ends with a dot or space, "
                    "which Windows strips on open. Remove the trailing dot/space "
                    "from --name-pattern so the same name is used on every path "
                    "length"
                )
        for part in resolved.parts[1:]:
            if part.rstrip(". ").upper() in _WIN32_RESERVED_NAMES:
                raise ConfigValidationError(
                    f"--name-pattern produced an invalid Windows filename "
                    f"{rendered!r}: {part!r} is a reserved device name (NUL / CON / "
                    "PRN / AUX / COM1-9 / LPT1-9). Windows writes to the device "
                    "instead of creating a file, so the export would report success "
                    "with no output (note: the {type} token is taken verbatim from "
                    "metadata.json)"
                )
    return rendered, candidate, resolved


def _identity_key(resolved: Path) -> Path:
    """Fold ``resolved`` onto the identity the OS uses when it opens the file.

    ``PurePath`` equality already models case-insensitivity on Windows, but it
    is a *string* model and stops there. Win32 additionally strips trailing
    dots and spaces from every path component before it opens anything, so
    ``clip.mp4`` and ``clip.mp4.`` compare unequal as paths while naming one
    file. Fold them here so the duplicate check upstream sees a single key.
    (Codex adversarial-review round 2; the premise is pinned by an actual
    two-writes-one-file probe in ``tests/test_export_pool.py``.)

    On POSIX this is a no-op: a trailing dot or space is a significant part of
    the name there, so ``clip.mp4.`` really is a second file and must stay
    legal. Rejecting it would be a regression, not a fix.

    #937 (c): macOS case-insensitive volumes (default APFS / HFS+) are *also*
    left alone. macOS is not a supported platform for this tool (Windows only,
    per AGENTS.md), and catching that case would need a per-volume
    case-sensitivity probe on Darwin plus a case-folding key -- a design that
    only pays off once macOS is on the supported list. Reached only on an
    unsupported platform, so it is recorded here rather than implemented.

    A component made *only* of dots/spaces is left alone -- stripping it would
    invent an empty component. This is safe against the obvious worry, that
    ``...`` or ``.. `` folds into a ``..`` traversal: measured on Windows,
    ``<out>/.../victim.mp4`` and ``<out>/.. /victim.mp4`` are both rejected by
    the containment check *and* fail to open (a trailing space on a directory
    component is not trimmed, so the component simply does not exist).

    Only the uniqueness key is folded, never the containment check. Folding
    can shorten a component but can never introduce a ``..``, so a path that
    resolves inside ``output_dir`` still folds to somewhere inside it; the
    only direction this could disagree is rejecting a name Win32 would have
    kept inside, which is the safe direction.

    Interior directory components are folded too, and measurement says that is
    a deliberate superset rather than an over-rejection (Codex round 3 read it
    as the latter). What was measured on Windows:

    * a trailing dot on a *directory* component IS trimmed -- ``sub./a.mp4``
      lands in ``sub/``, so not folding it would leave a real collision open,
      which is what "fold only the filename" would have caused
    * a trailing space on a directory component is NOT trimmed, so
      ``sub /a.mp4`` fails to open... but ``mkdir("sub ")`` creates ``sub``,
      i.e. a directory whose name ends in a space cannot exist in the first
      place. The folded-away spelling therefore never denotes a writable file,
      and folding it turns a confusing mid-export ffmpeg failure into an
      up-front exit 5

    Folding the whole component is also the conservative choice: if this
    reading of Win32 is ever wrong on some build or filesystem, the superset
    still catches the collision, whereas the narrower rule would miss it.
    """
    if not _IS_WINDOWS:
        return resolved
    parts = resolved.parts
    if not parts:  # pragma: no cover - a resolved path always has an anchor
        return resolved
    # parts[0] is the anchor (``C:\``); never touch it.
    return Path(parts[0], *(p.rstrip(". ") or p for p in parts[1:]))


def resolve_output_paths(
    matches: Sequence[ExportMatch],
    pattern: str,
    *,
    output_dir: Path,
    source_video: Path,
) -> list[Path]:
    """Resolve every match's output path and reject duplicate *identities*.

    Containment and uniqueness are two different invariants, and checking
    them on two different representations is what let a bug through:
    :func:`resolve_output_path` judged containment on the **resolved
    path**, while the callers' duplicate check keyed a dict on the **rendered
    string**. Two renderings can both stay inside ``output_dir`` and still
    denote the same file, so both passed both checks and both were written --
    the later one silently replacing the earlier, with the summary still
    reporting two successes.

    Concretely, on Windows:

    * ``Clip.mp4`` vs ``clip.mp4`` -- different strings, one file (NTFS is
      case-insensitive)
    * ``sub/../clip.mp4`` vs ``clip.mp4`` -- ``..`` is normalised away even
      when ``sub`` does not exist, so both open ``clip.mp4``

    Keying on the resolved ``Path`` catches both without any hand-written
    normalisation, because ``PurePath`` equality and hashing already follow
    the platform's own rules (case-insensitive on Windows, case-sensitive on
    POSIX -- where ``Clip.mp4`` really is a second file and must stay legal).
    :func:`_identity_key` then folds the one Win32 rule ``PurePath`` does not
    model, trailing dots and spaces (``clip.mp4`` vs ``clip.mp4.``).

    The rendered names -- not the resolved key -- are quoted in the error, so
    the message points at the ``--name-pattern`` / ``{type}`` values the user
    can actually change.

    Returns the ``output_dir / rendered`` paths in ``matches`` order (the
    unresolved form, exactly as :func:`resolve_output_path` returns).

    Raises:
        ConfigValidationError: any match escapes ``output_dir``, targets
            ``source_video``, or shares an output identity with an earlier
            match. Exit code 5.
    """
    out: list[Path] = []
    seen: dict[Path, str] = {}  # output identity -> first rendered name
    for m in matches:
        rendered, candidate, resolved = _render_and_sandbox(
            m, pattern, output_dir=output_dir, source_video=source_video
        )
        key = _identity_key(resolved)
        first = seen.get(key)
        if first is not None:
            if first == rendered:
                # Same string as well as same file: the long-standing
                # "pattern has no {idx}" case. Keep its original wording.
                raise ConfigValidationError(
                    "name pattern produces duplicate output filenames "
                    f"({rendered!r}); add {{idx}} or {{idx:03}} to the "
                    "--name-pattern"
                )
            raise ConfigValidationError(
                "name pattern maps two matches onto the same output file: "
                f"{first!r} and {rendered!r} both denote {key}; add "
                "{idx} or {idx:03} to the --name-pattern (two names can differ "
                "as text yet denote one file -- on Windows, letter case and a "
                "trailing dot or space are all ignored when the file is opened; "
                "a '..' segment is normalised away on every platform; the "
                "{type} token is taken verbatim from metadata.json)"
            )
        seen[key] = rendered
        out.append(candidate)
    return out


def resolve_output_path(
    m: ExportMatch,
    pattern: str,
    *,
    output_dir: Path,
    source_video: Path,
) -> Path:
    """Render ``pattern`` for ``m`` and sandbox the result to ``output_dir`` (B1).

    Single-match check. It validates ``m`` **in isolation**, so it cannot see
    that two matches collide -- use :func:`resolve_output_paths` for
    any code path that handles a whole match list.

    ``output_dir / rendered`` is not confined to ``output_dir``:
    ``Path.__truediv__`` happily accepts ``..`` segments, an absolute path, or
    (on Windows) a drive-relative path, all of which land outside ``-o``. That
    made ``--name-pattern "../victim.mp4"`` silently overwrite an unrelated
    file and exit 0.

    The predicate is the **resolved path**, never the pattern string: the
    ``{type}`` token is an unvalidated metadata.json value, so a pattern that
    contains no separator at all can still render one. (Same lesson as the
    project's "destructive predicates must use identity, not names" rule.)

    Rejects (``ConfigValidationError`` -> exit 5):

    1. the rendered path resolves outside ``output_dir`` (or *is*
       ``output_dir`` itself, which is not a writable file target)
    2. the rendered path resolves onto ``source_video`` -- exporting a match
       onto its own source truncates the input mid-read

    A rendered name that stays inside ``output_dir`` is returned unchanged
    (``output_dir / rendered``, not the resolved form) so accepted patterns
    behave exactly as before, symlinks included.

    This runs BOTH here (per match, inside :func:`export_matches`) and in the
    CLI preflight of ``export`` / ``minimap``. The preflight exists to fail
    early with a readable message before any ffmpeg / metadata write-back
    work; this copy is the last line of defence for callers that never go
    through the preflight (the GUI passes a free-text pattern straight to the
    Tauri command, and future in-process callers would too). Neither layer may
    be dropped on the grounds that "the other one checks".
    """
    _rendered, candidate, _resolved = _render_and_sandbox(
        m, pattern, output_dir=output_dir, source_video=source_video
    )
    return candidate


def _verify_written_identity(written: Sequence[Path]) -> None:
    """#937 (b): post-write duplicate-file detection for the alias cases a
    path-based preflight cannot see (hardlink pair / NTFS 8.3 short name).

    The preflight (:func:`resolve_output_paths`) runs before any output file
    exists, so it keys on the *resolved path* -- which is exactly why it misses
    two names that the OS maps onto one file only once both exist: a pre-placed
    hardlink pair whose names match two rendered names, or a ``LONGFI~1.MP4``
    short-name alias of a name an earlier match just created. Both write
    ``"succeeds"`` twice while only one file's content survives.

    This is deliberately **post-write**: the writes have already happened, so
    it cannot prevent the collision, but it turns "success summary" into an
    explicit failure the user can act on (which is strictly better than the
    silent loss the preflight's string checks were built to close). Reached
    only with a pre-arranged output directory or a crafted metadata.json, so
    this is a last line of defence, not a hot path.

    Missing files are skipped: a stub/mocked writer that reports success
    without creating output has no identity to compare (and a real ffmpeg
    failure leaves no usable file to alias either).

    Raises:
        ConfigValidationError: two *distinct* output paths share one
            ``(st_dev, st_ino)`` -- they are the same file.
    """
    by_identity: dict[tuple[int, int], Path] = {}
    for p in written:
        try:
            st = os.stat(os_path(p))
        except OSError:
            continue  # not on disk -> nothing to alias
        key = (st.st_dev, st.st_ino)
        first = by_identity.get(key)
        if first is not None and first != p:
            raise ConfigValidationError(
                "two exported matches landed on the same file: "
                f"{first} and {p} share one filesystem identity "
                f"(dev={st.st_dev}, ino={st.st_ino}); a pre-existing hardlink "
                "pair or an NTFS 8.3 short-name alias makes two names denote "
                "one file, which no path-string check can see before both "
                "names exist. Remove the alias from the output directory and "
                "re-run, then verify the earlier output's content (#937 (b))"
            )
        by_identity[key] = p


def export_matches(
    matches: list[ExportMatch],
    slots: list[EncoderSlot],
    *,
    source_video: Path,
    output_dir: Path,
    codec: str,
    name_pattern: str,
    progress_cb: Callable[[ProgressEvent], None],
    cancel_event: threading.Event | None = None,
) -> ExportSummary:
    """Run N workers (= len(slots)) in parallel and return an aggregated summary.

    cancel_event:
        When set, workers exit on the next queue.get_nowait(). In-flight
        ffmpeg processes are killed inside run_export_attempt
        (ExportError(kind='cancelled')).

    Codex review #3: summary.cancelled is determined solely by
    ``cancel_event.is_set()``. Do NOT AND with ``queue.qsize() > 0`` -- that
    would produce a false negative if cancel fires after all items are dequeued.
    """
    if not slots:
        raise ValueError("export_matches: slots is empty (need at least 1)")

    # B1: sandbox every rendered name BEFORE spawning a single ffmpeg. Doing it
    # here (and not only inside the worker) keeps the run all-or-nothing: with a
    # {type}-driven escape only some matches are out of bounds, and a
    # worker-only check would already have written the earlier ones.
    #
    # The batch form also rejects two matches that resolve onto the SAME file.
    # That check is inherently list-level, so the per-match re-validation in the
    # worker below cannot express it -- this is the only place it can live for
    # callers that skip the CLI preflight (GUI / in-process).
    resolve_output_paths(
        matches, name_pattern, output_dir=output_dir, source_video=source_video
    )

    cancel_event = cancel_event or threading.Event()

    # #937 (b): a pre-existing output that is a hardlink alias of the source
    # video passes the path-based overwrite check (different name, same file).
    # Truncating it would destroy the input mid-run, so the worker compares the
    # *real* identity before ffmpeg opens the file. Missing source (stubs /
    # tests) means nothing to protect -> no-op.
    try:
        source_stat = os.stat(os_path(source_video))
        _source_identity = (source_stat.st_dev, source_stat.st_ino)
    except OSError:
        _source_identity = None

    queue: Queue[ExportMatch] = Queue()
    for m in matches:
        queue.put(m)

    summary = ExportSummary()
    summary_lock = threading.Lock()
    cancelled_results: list[bool] = []  # any worker saw cancel
    written_outputs: list[Path] = []  # successfully written outputs (post-write check)

    def worker(slot: EncoderSlot) -> None:
        while not cancel_event.is_set():
            try:
                m = queue.get_nowait()
            except Empty:
                return

            def on_progress(percent: float, stage: str, _idx: int = m.index) -> None:
                progress_cb(ProgressEvent.progress(_idx, percent, stage))

            def on_fallback(
                src: H264Encoder, dst: H264Encoder, msg: str, _idx: int = m.index
            ) -> None:
                progress_cb(ProgressEvent.fallback(_idx, src.value, dst.value, msg))

            # B1: re-validate on the path that is actually handed to ffmpeg, so
            # no future edit can reintroduce an unchecked `output_dir / name`.
            output_path = resolve_output_path(
                m, name_pattern, output_dir=output_dir, source_video=source_video
            )
            # #937 (b): pre-write source-alias guard (see _source_identity above).
            # Raise ConfigValidationError (exit 5) out of the worker so the run
            # aborts instead of truncating the input through a hardlink alias.
            if _source_identity is not None:
                try:
                    out_stat = os.stat(os_path(output_path))
                except OSError:
                    out_stat = None
                if (
                    out_stat is not None
                    and (
                        out_stat.st_dev,
                        out_stat.st_ino,
                    )
                    == _source_identity
                ):
                    cancel_event.set()
                    raise ConfigValidationError(
                        f"--name-pattern output {output_path} is a hardlink alias "
                        f"of the source video {source_video}: writing it would "
                        "truncate the input. Remove the pre-existing hardlink from "
                        "the output directory (the path-based overwrite check "
                        "cannot see this -- #937 (b))"
                    )
            try:
                result = run_export_attempt(
                    video=source_video,
                    start=m.start,
                    end=m.end,
                    output=output_path,
                    codec=codec,
                    encoder=slot.encoder_kind,
                    progress_cb=on_progress,
                    fallback_cb=on_fallback,
                    cancel_event=cancel_event,
                    video_filter=m.video_filter,
                )
                # match_index is overwritten by the caller value in ExportResult
                result_with_idx = ExportResult(
                    match_index=m.index,
                    output_path=result.output_path,
                    duration_ms=result.duration_ms,
                    encoder_used=result.encoder_used,
                    fallback_from=result.fallback_from,
                )
                progress_cb(
                    ProgressEvent.result(
                        m.index,
                        result_with_idx.output_path,
                        result_with_idx.duration_ms,
                        result_with_idx.encoder_used,
                    )
                )
                with summary_lock:
                    summary.success += 1
                    written_outputs.append(output_path)
            except ExportError as e:
                progress_cb(ProgressEvent.error(m.index, e))
                with summary_lock:
                    summary.failure += 1
                if e.kind == "cancelled":
                    cancelled_results.append(True)

    with ThreadPoolExecutor(
        max_workers=len(slots), thread_name_prefix="export-worker"
    ) as ex:
        futures = [ex.submit(worker, slot) for slot in slots]
        for f in futures:
            f.result()  # propagate exceptions (workers catch internally, so normally None)

    # #937 (b): post-write duplicate-file detection. Runs only after every
    # worker finished, so it sees the final on-disk state (a pre-existing
    # hardlink pair or an 8.3 alias created by an earlier match in this run).
    # Raises ConfigValidationError (exit 5) instead of reporting a success
    # summary for a run in which one output silently clobbered another.
    _verify_written_identity(written_outputs)

    # Codex review #3: cancel check uses cancel_event.is_set() alone
    summary.cancelled = cancel_event.is_set() or bool(cancelled_results)
    return summary
