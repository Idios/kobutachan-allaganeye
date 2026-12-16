"""Single-match ffmpeg launcher + libx264 fallback retry (#761).

Ported from gui/src-tauri/src/lib.rs (pre-#761 run_ffmpeg_export_attempt
+ export_match fallback logic, see #591/#761). See spec section 4.3.
"""

from __future__ import annotations

import errno as _errno
import queue as _queue
import os
import re
import secrets
import stat
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from collections.abc import Callable

from allaganeye.export.encoder import H264Encoder
from allaganeye.export.paths import display_os_error, os_path as _os_path
from allaganeye.export.schema import ExportError, ExportResult
from allaganeye.ffmpeg_path import find_ffmpeg


# P2-40: cap the stderr reader queue so a noisy/runaway ffmpeg can't grow it
# without bound (memory). Round 1 FIX 2: under a flood the queue evicts the
# OLDEST line (ring), so the recent tail -- where a fatal ffmpeg error appears --
# survives, which is what matters for the error message.
_STDERR_QUEUE_MAX = 4096


_DECODE_HWACCEL_ARGS: dict[H264Encoder, tuple[str, ...]] = {
    # #791: encoder->decode hwaccel mapping.
    # NVENC: NVDEC -> NVENC zero-copy (CUDA memory) on RTX 5090 / driver
    # verified by Idios (#791 Iron Law 6 trigger).
    # QSV / AMF: intentionally empty in this PR. Per Codex adversarial-review
    # (#791) and Idios decision: Intel/AMD decode hwaccel will be wired in
    # #762 (multi-vendor encoder pool) where real-machine validation on
    # Intel iGPU / AMD dGPU is part of the acceptance criteria. Keys kept
    # explicit so a future H264Encoder member doesn't silently miss the
    # mapping via KeyError.
    H264Encoder.NVENC: ("-hwaccel", "cuda", "-hwaccel_output_format", "cuda"),
    H264Encoder.QSV: (),  # wired in #762
    H264Encoder.AMF: (),  # wired in #762
    H264Encoder.LIBX264: (),  # CPU path, no GPU->CPU memcpy
}


# #899: video_filter 有り (minimap crop 等) 用の decode-only hwaccel。
# -hwaccel_output_format cuda を付けない = NVDEC decode 後に auto-download し
# CPU crop filter に渡せる。GPU decode + CPU crop + NVENC encode。
_DECODE_HWACCEL_ARGS_FILTERED: dict[H264Encoder, tuple[str, ...]] = {
    H264Encoder.NVENC: ("-hwaccel", "cuda"),  # decode-only, auto-download
    H264Encoder.QSV: (),  # #762 保留 (software decode 継続)
    H264Encoder.AMF: (),  # #762 保留
    H264Encoder.LIBX264: (),
}


# #899: NVENC の失敗 pattern を 2 段に分割 (値は #791 の 14 個と同一)。
# encode-init: NVENC encoder が使えない -> libx264 直行 (tier3)。
_NVENC_ENCODE_STAGE_PATTERNS: tuple[str, ...] = (
    "no nvenc capable devices found",
    "cannot load cuda driver",
    "openencodesessionex failed",
)
# decode-stage: NVDEC decode が失敗 (`-hwaccel cuda`) -> software decode + NVENC (tier2)。
_NVENC_DECODE_STAGE_PATTERNS: tuple[str, ...] = (
    # (1) CUDA dynamic-library load / device init (earliest):
    "could not dynamically load cuda",
    "cannot load libcuda",
    # (2) CUDA device creation / decoder device setup:
    "device creation failed",
    "device setup failed for decoder",
    "no device available for decoder",
    "failed to create cuda context",
    "cannot init cuda",
    # (3) Decoder creation / frame transfer (latest):
    "cuvidcreatedecoder",  # cuvidCreateDecoder failed
    "hwaccel transfer data failed",
    "cuvid: failed",
    "could not allocate hardware frames",
)


_GPU_ENCODER_FAILURE_PATTERNS: dict[H264Encoder, tuple[str, ...]] = {
    # Patterns mirror gui/src-tauri/src/lib.rs:1738+ (#591). Memory:
    # feedback_ffmpeg_qsv_stderr_pattern.md notes ffmpeg 8.1 QSV uses
    # "Error creating a MFX session" (not pre-8.1 "Error initializing").
    # #899: NVENC entry is the union of encode-init (3) + decode-stage (11)
    # subsets -- value is identical to the pre-#899 14-pattern tuple.
    H264Encoder.NVENC: _NVENC_ENCODE_STAGE_PATTERNS + _NVENC_DECODE_STAGE_PATTERNS,
    H264Encoder.QSV: (
        "error creating a mfx session",  # 8.1+
        "error initializing an internal mfx session",  # pre-8.1
        "no device available for encoder",
    ),
    H264Encoder.AMF: (
        "dll amfrt64.dll failed to open",
        "amf failed",
        "no opencl-supported device",
    ),
}


def is_gpu_encoder_failure(stderr_text: str, encoder: H264Encoder) -> bool:
    """True iff stderr indicates the GPU encoder failed to initialise."""
    if encoder == H264Encoder.LIBX264:
        return False
    text = stderr_text.lower()
    patterns = _GPU_ENCODER_FAILURE_PATTERNS.get(encoder, ())
    return any(p in text for p in patterns)


def _nvenc_decode_stage_failure(stderr_text: str) -> bool:
    """True iff stderr is NVDEC decode-stage (`-hwaccel cuda`) failure.

    #899: filter 有り NVENC の tier1 (NVDEC+NVENC) 失敗を、decode 段
    (-> tier2 software decode + NVENC) か encode 段 (-> tier3 libx264) かに
    振り分けるために使う。
    """
    text = stderr_text.lower()
    return any(p in text for p in _NVENC_DECODE_STAGE_PATTERNS)


@dataclass(frozen=True)
class _AttemptOutcome:
    returncode: int
    stderr_tail: str


# #1132: 残骸掃除は「実行中の別 process のものではない」ことを年齢で確かめる。
_STALE_PARTIAL_MIN_AGE_SECONDS = 3600


def _partial_suffix(output: Path) -> str:
    return f".part{output.suffix}" if output.suffix else ".part"


def _cleanup_stale_partials(output: Path, *, source: Path | None = None) -> None:
    """出力先ディレクトリの**自分の命名規則の**古い残骸を消す (#1132 / #1229 review 1-4b, R2, codex P1)。

    GUI の [中断] は Python の後始末を待たずにプロセスを死なせるため、前回の一時ファイルが残る。
    消すのは**ツール固有の接頭辞を持つ自分たちの temp だけ** (判断点 4 (a)):
    **``.allaganeye-part.<stem>.<12 hex>.part<suffix>``**。無関係な file
    (例: ``.my holiday video.0a1b2c3d4e5f.part.mp4``) は絶対に消さない。

    #1229 R2: 対象を **同じ最終名に限らない** (別名で再実行すると古い名前の残骸が
    永久に残るため)。``_STALE_PARTIAL_MIN_AGE_SECONDS`` より古いものに限ることで、
    実行中の別 process の temp (新しい) は消さない。

    ae-eval7 runner7-01 / Codex 再レビュー: 入力動画 (``source``) と最終出力
    (``output``) 自身が命名規則に一致して古い場合も消してはいけない。パスの
    表記 (UNC ループバック等の別名) に左右されないよう、解決後の文字列ではなく
    ファイルの実体 ``(st_dev, st_ino)`` で比較して保護する。stat できない候補は
    消さない側に倒す。
    """
    suffix = _partial_suffix(output)
    name_re = re.compile(rf"^\.allaganeye-part\..+\.[0-9a-f]{{12}}{re.escape(suffix)}$")
    try:
        candidates = list(_os_path(output.parent).iterdir())
    except OSError:
        return

    def _file_identity(path: Path) -> tuple[int, int] | None:
        try:
            st = os.stat(_os_path(path))
        except OSError:
            return None
        if st.st_ino == 0:
            return None
        return (st.st_dev, st.st_ino)

    protected = {
        identity
        for path in (output, source)
        if path is not None and (identity := _file_identity(path)) is not None
    }
    now = time.time()
    for candidate in candidates:
        if not name_re.match(candidate.name):
            continue
        try:
            fs_candidate = _os_path(candidate)
            identity = _file_identity(candidate)
            if identity is None or identity in protected:
                continue
            if now - os.stat(fs_candidate).st_mtime < _STALE_PARTIAL_MIN_AGE_SECONDS:
                continue
            fs_candidate.unlink()
        except OSError:
            continue


def _name_units(name: str) -> int:
    """Windows のファイル名上限 (255) を数える単位。

    NTFS は UTF-16 の code unit 数で数えるため、絵文字のように surrogate pair
    を使う文字は 2 として数える (ae-eval5 adversarial-07)。
    """
    return len(name.encode("utf-16-le", errors="surrogatepass")) // 2


def _partial_output_path(output: Path, *, source: Path | None = None) -> Path:
    """ffmpeg が書き込む一時名を排他的に予約する (#1132 / codex P1 / #1229 review 1-4a, 1-4c)。

    最終名は成功時にだけ ``os.replace`` で作る。中断 (GUI の kill) では Python の
    cleanup が走らないが、最終名が存在しないので次回の clips / export を
    block しない。

    予測可能な ``<stem>.part<suffix>`` を固定で使うと、同名の既存 file を
    ``-y`` で truncate し、symlink / hardlink なら書込先を別 file へ逸らせる
    (AGENTS.md 'destructive write boundary' audit)。

    **tempfile.mkstemp は使わない**。Windows の CPython は mkstemp の内部で
    PermissionError を「名前の重複」とみなして再試行することがあり、書き込みを
    拒否するフォルダで折り返しが終わらない (実測で 15 秒以上
    戻らなかった)。``os.open(O_CREAT | O_EXCL)`` を 1 回だけ試し、
    PermissionError / FileNotFoundError はその場で ExportError にする。

    ``dir`` を出力先と同じにして同じ filesystem 上に置くので
    ``os.replace`` は atomic のまま。suffix は ffmpeg の format 推定に必要。
    長い出力名 (例: 230 文字の stem) でも一時名が NTFS の 255 文字上限を
    超えないよう、stem は先頭 64 文字に切る (Codex review 2026-12-15)。
    """
    if _name_units(output.name) > 255:
        raise ExportError(
            kind="output.temp_create_failed",
            message=(
                f"output file name is too long ({_name_units(output.name)} units; "
                "Windows allows at most 255 per file name)"
            ),
            hint="Shorten the output file name and retry.",
        )
    suffix = _partial_suffix(output)
    parent = output.parent
    parent_fs = _os_path(parent)
    try:
        parent_fs.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise ExportError(
            kind="output.temp_create_failed",
            message=(
                f"cannot create output directory {parent}: {display_os_error(exc)}"
            ),
            hint="Check that the output directory is writable.",
        ) from exc
    _cleanup_stale_partials(output, source=source)
    # NTFS の 1 component 255 文字を超えないよう stem を切る。短い名前は不変。
    temp_stem = output.stem[:64]
    for _ in range(8):
        candidate = (
            parent / f".allaganeye-part.{temp_stem}.{secrets.token_hex(6)}{suffix}"
        )
        try:
            fd = os.open(
                _os_path(candidate),
                os.O_CREAT | os.O_EXCL | os.O_WRONLY,
                0o600,
            )
        except FileExistsError:
            continue
        except OSError as exc:
            # PermissionError (書き込み拒否) / FileNotFoundError (親ディレクトリ無) など。
            raise ExportError(
                kind="output.temp_create_failed",
                message=(
                    f"cannot create a temporary file in {parent}: "
                    f"{display_os_error(exc)}"
                ),
                hint="Check that the output directory is writable.",
            ) from exc
        os.close(fd)
        return candidate
    raise ExportError(
        kind="output.temp_create_failed",
        message=f"cannot reserve a unique temp name in {parent}",
        hint="Remove stale .part files and retry.",
    )


def _windows_replace_blocked(output: Path) -> OSError | None:
    """Windows で ``os.replace`` を妨げるハンドルがあるかを DELETE アクセスで判定する (#1229 R1)。

    ``os.replace`` は置き換え先を開いているハンドルが ``FILE_SHARE_DELETE`` を許して
    いないと失敗する。書き込みオープン (``O_WRONLY``) ではこの条件を検出できない
    (実測: 別プロセスの ``open(rb)`` / ``FileShare.ReadWrite`` / ffmpeg 再生中は
    いずれも O_WRONLY で開けてしまう)。``CreateFileW`` に DELETE アクセスを要求し、
    共有違反 (エラー 32) 等なら失敗とみなす。

    削除共有まで許すアプリはこの方法でも検出できないため、置換失敗時の案内
    (``output.rename_failed``) は残す。
    """
    import ctypes
    from ctypes import wintypes

    delete_access = 0x00010000
    share_read_write = 0x1 | 0x2
    open_existing = 3
    file_attribute_normal = 0x80

    # ``ctypes.WinDLL`` 等は Windows でのみ定義されるため、Linux の pyright が
    # 属性 unknown で落ちる。実行時は ``os.name == "nt"`` ガード内なので安全。
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)  # type: ignore[attr-defined]
    create = kernel32.CreateFileW
    create.argtypes = [
        wintypes.LPCWSTR,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.LPVOID,
        wintypes.DWORD,
        wintypes.DWORD,
        wintypes.HANDLE,
    ]
    create.restype = wintypes.HANDLE
    close = kernel32.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    close.restype = wintypes.BOOL

    handle = create(
        str(_os_path(output)),
        delete_access,
        share_read_write,
        None,
        open_existing,
        file_attribute_normal,
        None,
    )
    invalid = ctypes.c_void_p(-1).value
    if not handle or handle == invalid:
        err = ctypes.get_last_error()  # type: ignore[attr-defined]
        return OSError(err, ctypes.FormatError(err))  # type: ignore[attr-defined]
    close(handle)
    return None


def _assert_output_replaceable(output: Path) -> None:
    """既存の最終名を置き換えられるかを**エンコード前**に確かめる (#1229 review 1-4d / R1)。

    Windows では書き込みオープンではなく **DELETE アクセスで開けるか**で判定する
    (``_windows_replace_blocked``)。他 OS では ``os.replace`` はオープン中でも
    成功するため、書き込みオープンできることの確認で十分 (トランケートしないので
    中身は変わらない)。
    """
    fs_output = _os_path(output)
    try:
        exists = fs_output.exists()
    except OSError as exc:
        if exc.errno in (_errno.ENAMETOOLONG, _errno.EINVAL):
            # POSIX は 255 文字超の名前の stat で ENAMETOOLONG を返す。その名前の
            # 既存ファイルはあり得ないので、名前長の検証 (_partial_output_path) に
            # 理由付きで止めさせる。
            return
        raise
    if not exists:
        return
    if os.name == "nt":
        try:
            mode = fs_output.stat().st_mode
        except OSError as exc:
            raise ExportError(
                kind="output.locked",
                message=f"cannot replace {output.name}: {display_os_error(exc)}",
                hint="Check that the output file is accessible and retry.",
            ) from exc
        if fs_output.is_dir():
            raise ExportError(
                kind="output.locked",
                message=f"cannot replace {output.name}: target is a directory",
                hint="Choose a different output name or remove the directory.",
            )
        if not (mode & stat.S_IWRITE):
            # 読み取り専用属性は DELETE アクセスでは検出できない (ae-eval3 R1 回帰)。
            raise ExportError(
                kind="output.locked",
                message=f"cannot replace {output.name}: file is read-only",
                hint=(
                    "Clear the read-only attribute in the file properties and retry."
                ),
            )
        blocked = _windows_replace_blocked(fs_output)
        if blocked is not None:
            errno = getattr(blocked, "winerror", None) or blocked.errno
            if errno == 32:
                hint = (
                    "Close the file in other applications (or stop playback) and retry."
                )
            else:
                hint = (
                    "Check that the output file and folder permissions allow "
                    "replacing it, then retry."
                )
            raise ExportError(
                kind="output.locked",
                message=f"cannot replace {output.name}: {blocked}",
                hint=hint,
            )
        return
    try:
        fd = os.open(fs_output, os.O_WRONLY)
    except OSError as exc:
        raise ExportError(
            kind="output.locked",
            message=f"cannot replace {output.name}: {display_os_error(exc)}",
            hint="Check that the output file is accessible and retry.",
        ) from exc
    os.close(fd)


def _unlink_partial(partial: Path) -> None:
    try:
        _os_path(partial).unlink(missing_ok=True)
    except OSError:
        pass


def _publish_output(partial: Path, output: Path) -> None:
    """成功した一時ファイルを最終名へ原子的に移す (#1132)。"""
    try:
        os.replace(_os_path(partial), _os_path(output))
    except OSError as exc:
        _unlink_partial(partial)
        # OSError の文字列には `\\?\` 付きのファイル名が入るため、表示用は
        # 名前と OS の理由だけにする (ae-eval5 runner-02)。
        reason = exc.strerror or str(exc)
        raise ExportError(
            kind="output.rename_failed",
            message=f"cannot move {partial.name} to {output.name}: {reason}",
            hint="Check that the output directory is writable and the file is not in use.",
        ) from exc


def _run_single_attempt(
    args: list[str],
    duration_s: float,
    progress_cb: Callable[[float, str], None],
    cancel_event: threading.Event,
) -> _AttemptOutcome:
    """Launch one ffmpeg process and wait for completion.

    stderr is pumped by a daemon reader thread into a queue so the main loop
    can poll ``cancel_event`` on a bounded cadence even when ffmpeg produces no
    output (audit P2-40 -- the old direct ``readline()`` blocked indefinitely
    and ignored cancel until the next line arrived). ``out_time_ms`` lines are
    converted to a percent and passed to ``progress_cb``; the rest accumulate in
    a bounded stderr tail buffer.
    """
    proc = subprocess.Popen(
        args,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        bufsize=0,
    )
    assert proc.stderr is not None
    stderr = proc.stderr  # bind narrowed (non-None) handle for the reader closure
    # P2-40: a bounded queue + stop flag keep the stderr reader thread from
    # outliving the attempt or growing memory without bound. The pump exits on
    # stderr EOF or when stop_reading is set (finally below); the main loop
    # detects completion via reader.is_alive() + a drained queue, so a missing
    # sentinel can't hang it. Round 1 FIX 2: under a flood the queue drops the
    # OLDEST line (ring), so the recent tail -- where a fatal ffmpeg error
    # appears -- is retained for the error message. Same bounded-drain concern
    # as start_detect / #838.
    line_q: _queue.Queue[bytes] = _queue.Queue(maxsize=_STDERR_QUEUE_MAX)
    stop_reading = threading.Event()

    def _pump() -> None:
        while not stop_reading.is_set():
            line = stderr.readline()
            if not line:  # EOF
                break
            try:
                line_q.put_nowait(line)
            except _queue.Full:
                # Round 1 FIX 2: ring under flood -- drop the OLDEST queued line
                # so the most recent output (where a fatal ffmpeg error appears)
                # is retained. Dropping the NEW line instead would discard exactly
                # the error tail we need for the failure message.
                try:
                    line_q.get_nowait()
                except _queue.Empty:
                    pass
                try:
                    line_q.put_nowait(line)
                except _queue.Full:
                    pass

    reader = threading.Thread(target=_pump, name="ffmpeg-stderr", daemon=True)
    reader.start()

    stderr_tail_bytes: list[bytes] = []
    # Round 1 FIX 5: track the running byte total so the tail trim is O(1)
    # amortized instead of recomputing sum(len(b) ...) on every append/pop.
    stderr_tail_total = 0
    max_tail = 2048
    try:
        while True:
            if cancel_event.is_set():
                proc.kill()
                break
            try:
                line = line_q.get(timeout=0.1)  # bounded: re-check cancel every 100ms
            except _queue.Empty:
                # Reader finished (EOF or stopped) and the queue is drained.
                if not reader.is_alive() and line_q.empty():
                    break
                continue
            line_str = line.decode("utf-8", errors="replace").rstrip("\n")
            # Parse progress (ffmpeg -progress pipe:2 format)
            if line_str.startswith("out_time_ms="):
                raw = line_str.split("=", 1)[1]
                us = int(raw) if raw.strip().lstrip("-").isdigit() else 0
                seconds = us / 1_000_000.0
                percent = (seconds / duration_s * 100.0) if duration_s > 0 else 0.0
                percent = max(0.0, min(100.0, percent))
                progress_cb(percent, "encoding")
                continue
            if line_str.strip() == "progress=end":
                progress_cb(100.0, "done")
                continue
            # Accumulate remaining lines in stderr_tail buffer. Trim from the
            # front once it grows past max_tail*2, keeping ~max_tail trailing
            # bytes. The running total avoids an O(n) sum() on each iteration.
            stderr_tail_bytes.append(line)
            stderr_tail_total += len(line)
            if stderr_tail_total > max_tail * 2:
                while stderr_tail_total > max_tail:
                    stderr_tail_total -= len(stderr_tail_bytes.pop(0))
    finally:
        stop_reading.set()

    # Bounded wait: kill if the process doesn't exit promptly (cancel already
    # killed above; this guards a stalled-but-EOF process).
    try:
        returncode = proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        returncode = proc.wait()
    tail = b"".join(stderr_tail_bytes).decode("utf-8", errors="replace")
    return _AttemptOutcome(returncode=returncode, stderr_tail=tail[-max_tail:])


def _build_ffmpeg_args(
    ffmpeg: str,
    video: Path,
    start: float,
    end: float,
    output: Path,
    codec: str,
    encoder: H264Encoder,
    video_filter: str | None = None,
    *,
    force_software_decode: bool = False,
) -> list[str]:
    """Construct the ffmpeg argv list. Mirrors pre-#761 build_ffmpeg_args in gui/src-tauri/src/lib.rs (see #591/#761).

    #791: codec=="h264" のとき encoder に対応する decode hwaccel 引数を
    `-i` の前に挿入する。codec=="copy" / encoder==LIBX264 は除外。

    #481: video_filter 指定時は `-vf <filter>` を `-c:v` の直前に挿入する。

    #899: video_filter 有りの NVENC は zero-copy でなく `-hwaccel cuda` 単独
    (auto-download) で GPU decode + CPU crop。force_software_decode=True は
    decode hwaccel を挿入しない (3-tier ladder の tier2 = software decode + NVENC)。
    """
    args: list[str] = [
        ffmpeg,
        "-hide_banner",
        "-loglevel",
        "info",
        "-progress",
        "pipe:2",
        "-y",
    ]
    if codec != "copy" and not force_software_decode:
        if video_filter is None:
            args.extend(_DECODE_HWACCEL_ARGS[encoder])  # zero-copy (export、不変)
        else:
            args.extend(_DECODE_HWACCEL_ARGS_FILTERED[encoder])  # #899: decode-only
    args.extend(
        [
            "-ss",
            f"{start:.3f}",
            "-to",
            f"{end:.3f}",
            "-i",
            str(_os_path(video)),
        ]
    )
    if codec == "copy":
        args.extend(["-c", "copy"])
    else:
        if video_filter is not None:
            args.extend(["-vf", video_filter])
        args.extend(["-c:v", encoder.value])
        args.extend(list(encoder.quality_args()))
        args.extend(["-c:a", "copy"])
    args.append(str(_os_path(output)))
    return args


def run_export_attempt(
    video: Path,
    start: float,
    end: float,
    output: Path,
    codec: str,
    encoder: H264Encoder,
    *,
    progress_cb: Callable[[float, str], None],
    fallback_cb: Callable[[H264Encoder, H264Encoder, str], None] | None,
    cancel_event: threading.Event,
    video_filter: str | None = None,
) -> ExportResult:
    """Launch ffmpeg for one match and wait; retries with libx264 if needed.

    - codec == "copy"  -> encoder is ignored; runs ffmpeg -c copy
    - codec == "h264" -> starts with encoder; retries libx264 on GPU init failure

    #481: video_filter 指定時は -vf <filter> を挿入する。
    codec=="copy" との併用は意味的矛盾のため ValueError を raise する。
    """
    if video_filter is not None and codec == "copy":
        raise ValueError(
            "video_filter cannot be used with codec='copy': "
            "stream-copy does not re-encode and therefore cannot apply a video filter."
        )
    ffmpeg = find_ffmpeg()
    duration = end - start
    started = time.monotonic()
    # #1229 review 1-4d: 置き換えられない最終名はエンコード前に失敗させる。
    _assert_output_replaceable(output)
    # #1132: ffmpeg は一時名に書く。最終名は成功時の os.replace だけが作るので、
    # kill で Python の cleanup が走らなくても「書きかけの最終名」は残らない。
    partial = _partial_output_path(output, source=video)

    # 1st attempt
    args = _build_ffmpeg_args(
        ffmpeg, video, start, end, partial, codec, encoder, video_filter
    )
    outcome = _run_single_attempt(args, duration, progress_cb, cancel_event)

    if cancel_event.is_set():
        # #1132: 一時ファイルだけを消す。最終名は成功時にしか作られない。
        _unlink_partial(partial)
        raise ExportError(kind="cancelled", message="export cancelled by user")

    if outcome.returncode == 0:
        _publish_output(partial, output)
        return ExportResult(
            match_index=-1,  # caller (pool.py) overwrites
            output_path=output,
            duration_ms=int((time.monotonic() - started) * 1000),
            encoder_used="copy" if codec == "copy" else encoder.value,
            fallback_from=None,
        )

    # #899 tier2: filter 有り NVENC の tier1 (NVDEC decode) が decode 段で失敗
    # した場合のみ software decode + NVENC で 1 回 retry する (encode は GPU 維持)。
    # tier2 は出力品質が変わらないため fallback_cb は呼ばない (silent decode retry)。
    # tier2 が失敗したら outcome を上書きして下の libx264 (tier3) ブロックへ流す。
    if (
        codec == "h264"
        and encoder == H264Encoder.NVENC
        and video_filter is not None
        and _nvenc_decode_stage_failure(outcome.stderr_tail)
    ):
        tier2_args = _build_ffmpeg_args(
            ffmpeg,
            video,
            start,
            end,
            partial,
            codec,
            encoder,
            video_filter,
            force_software_decode=True,
        )
        outcome = _run_single_attempt(tier2_args, duration, progress_cb, cancel_event)
        if cancel_event.is_set():
            _unlink_partial(partial)
            raise ExportError(kind="cancelled", message="export cancelled by user")
        if outcome.returncode == 0:
            _publish_output(partial, output)
            return ExportResult(
                match_index=-1,
                output_path=output,
                duration_ms=int((time.monotonic() - started) * 1000),
                encoder_used="copy" if codec == "copy" else encoder.value,
                fallback_from=None,
            )
        # tier2 も失敗 -> outcome は tier2 の失敗。下の libx264 ブロックが拾う。

    # GPU encoder init failure -> libx264 retry
    if (
        codec == "h264"
        and encoder != H264Encoder.LIBX264
        and is_gpu_encoder_failure(outcome.stderr_tail, encoder)
    ):
        if fallback_cb is not None:
            fallback_cb(
                encoder,
                H264Encoder.LIBX264,
                f"{encoder.display_label} init failed; retrying with libx264",
            )
        # NOTE: do NOT unlink here -- the retry uses -y to overwrite in place.
        retry_args = _build_ffmpeg_args(
            ffmpeg, video, start, end, partial, codec, H264Encoder.LIBX264, video_filter
        )
        retry_outcome = _run_single_attempt(
            retry_args, duration, progress_cb, cancel_event
        )

        if cancel_event.is_set():
            # #1132: 一時ファイルだけを消す。
            _unlink_partial(partial)
            raise ExportError(kind="cancelled", message="export cancelled by user")

        if retry_outcome.returncode == 0:
            _publish_output(partial, output)
            return ExportResult(
                match_index=-1,
                output_path=output,
                duration_ms=int((time.monotonic() - started) * 1000),
                encoder_used=H264Encoder.LIBX264.value,
                fallback_from=encoder.value,
            )
        # #1132: final failure -> remove the partial (final never existed).
        _unlink_partial(partial)
        raise ExportError(
            kind="ffmpeg.exit_failed",
            message=f"libx264 retry exited with {retry_outcome.returncode}: "
            + retry_outcome.stderr_tail.strip(),
            hint="Check ffmpeg/codec installation or verify the input video.",
        )

    # Other failures (libx264 1st attempt fail, codec=copy fail, etc.)
    # #1132: remove the partial; the final name was never created.
    _unlink_partial(partial)
    raise ExportError(
        kind="ffmpeg.exit_failed",
        message=f"ffmpeg ({encoder.value}) exited with {outcome.returncode}: "
        + outcome.stderr_tail.strip(),
        hint="Check ffmpeg/codec installation or verify the input video.",
    )
