"""Tests for single-attempt ffmpeg runner + libx264 fallback (#761).

Ported from gui/src-tauri/src/lib.rs tests (pre-#761 run_ffmpeg_export_attempt /
is_gpu_encoder_failure coverage, see #591/#761). Heavy mocking around subprocess.Popen.
"""

from __future__ import annotations

import errno
import os
import stat
import subprocess
import sys
import threading
import time
from pathlib import Path
from unittest.mock import MagicMock, patch

import pytest

import allaganeye.export.ffmpeg_runner as _fr
from allaganeye.export.encoder import H264Encoder
from allaganeye.export.ffmpeg_runner import (
    _AttemptOutcome,
    _build_ffmpeg_args,
    is_gpu_encoder_failure,
    run_export_attempt,
)
from allaganeye.export.schema import ExportError


# The @patch("...ffmpeg_runner.subprocess.Popen") decorators replace the shared
# `subprocess` module attribute for the whole test. A test that needs a REAL
# child process must spawn it through this snapshot taken at import time
# (before any patching happens).
_REAL_POPEN = subprocess.Popen


@pytest.fixture(autouse=True)
def _stub_find_ffmpeg(monkeypatch: pytest.MonkeyPatch) -> None:
    """単体テストは Popen を mock するので、ffmpeg バイナリの有無に依存させない。

    Windows CI (python-windows-path-sandbox) には ffmpeg が入っておらず、
    実ロック / 読み取り専用の事前検査テストまで巻き添えで落ちる (2026-12-15)。
    """
    monkeypatch.setattr(_fr, "find_ffmpeg", lambda: "ffmpeg")


# --- is_gpu_encoder_failure ---


def test_nvenc_no_capable_devices():
    text = "[h264_nvenc @ 0xfff] No NVENC capable devices found"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_init_failed():
    text = "Cannot load CUDA driver"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_qsv_mfx_session_creation_failure():
    """Memory: feedback_ffmpeg_qsv_stderr_pattern.md notes 8.1 uses 'Error creating'."""
    text = "[h264_qsv @ 0xfff] Error creating a MFX session: -3 (unsupported)"
    assert is_gpu_encoder_failure(text, H264Encoder.QSV)


def test_amf_dll_failure():
    text = "DLL amfrt64.dll failed to open"
    assert is_gpu_encoder_failure(text, H264Encoder.AMF)


def test_libx264_never_triggers_fallback():
    """libx264 itself is the fallback target -- fallback predicate is False."""
    text = "anything"
    assert not is_gpu_encoder_failure(text, H264Encoder.LIBX264)


def test_unrelated_error_not_classified_as_gpu_init():
    text = "Conversion failed!"
    assert not is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_decode_failure_cuvidcreatedecoder():
    """#791: NVDEC decode stage failures (introduced by -hwaccel cuda) trigger libx264 retry."""
    text = "[h264_cuvid @ 0x...] cuvidCreateDecoder failed: invalid argument"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_decode_failure_cuda_context():
    text = "Failed to create CUDA context (1)"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_decode_failure_hwaccel_transfer():
    text = "hwaccel transfer data failed"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_cuda_dynamic_load_failure():
    """#791 Codex Round 2: CUDA dynamic library load failure (Linux variant)."""
    text = "Could not dynamically load CUDA"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_device_creation_failure():
    """#791 Codex Round 2: CUDA device creation (cuInit / cuDeviceGet) failure."""
    text = "Device creation failed: out of memory"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_device_setup_failure():
    """#791 Codex Round 2: decoder device setup failure (between device init and decoder creation)."""
    text = "Device setup failed for decoder on input stream #0:0"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


def test_nvenc_nvdec_no_device_available():
    """#791 Codex Round 2: no CUDA device available for the decoder."""
    text = "No device available for decoder: device type cuda needed"
    assert is_gpu_encoder_failure(text, H264Encoder.NVENC)


# --- run_export_attempt: success path ---


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_nvenc_success(mock_popen: MagicMock, tmp_path: Path):
    proc = MagicMock()
    proc.stderr = MagicMock()
    proc.stderr.readline = MagicMock(
        side_effect=[
            b"frame=  100 fps=30 q=23.0 size=    256kB time=00:00:01.00 bitrate=2097.2kbits/s speed=1x    \n",
            b"out_time_ms=1000000\n",
            b"progress=continue\n",
            b"out_time_ms=2000000\n",
            b"progress=end\n",
            b"",  # EOF
        ]
    )
    proc.wait = MagicMock(return_value=0)
    proc.returncode = 0
    mock_popen.side_effect = _popen_writing(proc)

    progress_calls: list[tuple[float, str]] = []

    def cb(percent: float, stage: str):
        progress_calls.append((percent, stage))

    result = run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=cb,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert result.encoder_used == H264Encoder.NVENC.value
    assert result.fallback_from is None
    assert any(stage == "encoding" for _, stage in progress_calls)


# --- run_export_attempt: libx264 fallback ---


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_nvenc_init_fail_falls_back_to_libx264(
    mock_popen: MagicMock, tmp_path: Path
):
    """1st attempt (NVENC) returns non-zero with init-fail stderr -> 2nd attempt libx264."""
    proc_nvenc = MagicMock()
    proc_nvenc.stderr = MagicMock()
    proc_nvenc.stderr.readline = MagicMock(
        side_effect=[
            b"[h264_nvenc @ 0xfff] No NVENC capable devices found\n",
            b"",
        ]
    )
    proc_nvenc.wait = MagicMock(return_value=1)
    proc_nvenc.returncode = 1

    proc_libx264 = MagicMock()
    proc_libx264.stderr = MagicMock()
    proc_libx264.stderr.readline = MagicMock(
        side_effect=[
            b"out_time_ms=1000000\n",
            b"progress=end\n",
            b"",
        ]
    )
    proc_libx264.wait = MagicMock(return_value=0)
    proc_libx264.returncode = 0

    mock_popen.side_effect = _popen_sequence(proc_nvenc, proc_libx264)

    fallback_calls: list[tuple[H264Encoder, H264Encoder, str]] = []
    result = run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=lambda p, s: None,
        fallback_cb=lambda f, t, m: fallback_calls.append((f, t, m)),
        cancel_event=threading.Event(),
    )
    assert result.encoder_used == H264Encoder.LIBX264.value
    assert result.fallback_from == H264Encoder.NVENC.value
    assert len(fallback_calls) == 1
    assert fallback_calls[0][0] == H264Encoder.NVENC
    assert fallback_calls[0][1] == H264Encoder.LIBX264


# --- run_export_attempt: cancel ---


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_cancel_event_kills_ffmpeg(
    mock_popen: MagicMock, tmp_path: Path
):
    """cancel_event が set されたら ffmpeg を kill して ExportError(kind='cancelled') raise."""
    proc = MagicMock()
    proc.stderr = MagicMock()
    # Finite side_effect ending in b"" -- a real ffmpeg's stderr reaches EOF
    # after kill(). A constant return_value (never b"") would make the reader
    # thread's `iter(readline, b"")` spin forever and fill the queue (suite OOM);
    # see test_reader_thread_stops_after_attempt_with_continuous_stderr.
    proc.stderr.readline = MagicMock(side_effect=[b"out_time_ms=1000000\n", b""])
    proc.wait = MagicMock(return_value=-9)  # SIGKILL
    proc.returncode = -9
    mock_popen.return_value = proc

    cancel = threading.Event()
    cancel.set()  # cancel 即時

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=tmp_path / "out.mp4",
            codec="h264",
            encoder=H264Encoder.LIBX264,  # fallback 経路を回避
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=cancel,
        )
    assert exc_info.value.kind == "cancelled"
    proc.kill.assert_called()


# --- _run_single_attempt: cancel responsiveness on no-output stall (P2-40) ---


def test_run_single_attempt_responds_to_cancel_when_no_output():
    """P2-40: cancel must respond on a bounded cadence even when ffmpeg emits
    nothing to stderr.

    The old implementation blocked directly on ``proc.stderr.readline()`` and
    only re-checked ``cancel_event`` after a line returned, so a stalled ffmpeg
    (no output) ignored cancel until the next line or EOF. The reader-thread +
    queue rearchitecture polls cancel every ~100ms via ``queue.get(timeout=...)``.

    RED design (pytest-timeout is NOT installed, so the fake readline must not
    block forever): ``readline`` blocks for a *bounded* 4s then returns b"" (EOF),
    while ``cancel_event`` is set at ~0.3s.
      - NEW code: the main loop sees cancel at ~0.3s -> ``proc.kill()`` -> returns
        promptly (elapsed < 2.0, kill called).
      - OLD code: first iteration checks cancel (not set yet) -> blocks in
        ``readline`` for the full 4s (never re-checks cancel) -> gets b"" -> breaks
        WITHOUT calling kill (elapsed ~4s, kill NOT called).
    Assertions ``elapsed < 2.0`` + ``proc.kill.assert_called()`` therefore FAIL on
    OLD and PASS on NEW, without ever hanging.
    """
    from allaganeye.export.ffmpeg_runner import _run_single_attempt

    readline_released = threading.Event()

    class BlockingStderr:
        def readline(self) -> bytes:
            # Bounded block: returns EOF after 4s so the OLD code terminates
            # (slowly, wrong behavior) rather than hanging forever.
            readline_released.wait(timeout=4.0)
            return b""

    proc = MagicMock()
    proc.stderr = BlockingStderr()
    proc.kill = MagicMock()
    proc.wait = MagicMock(return_value=-9)

    cancel_event = threading.Event()
    timer = threading.Timer(0.3, cancel_event.set)
    timer.start()

    start = time.monotonic()
    with patch("allaganeye.export.ffmpeg_runner.subprocess.Popen", return_value=proc):
        _run_single_attempt(
            ["ffmpeg"],
            duration_s=100.0,
            progress_cb=lambda *a: None,
            cancel_event=cancel_event,
        )
    elapsed = time.monotonic() - start

    timer.cancel()
    readline_released.set()  # release the (daemon) reader thread for cleanup

    assert elapsed < 2.0, f"cancel should be bounded, took {elapsed:.1f}s"
    proc.kill.assert_called()


# --- _run_single_attempt: reader thread must not outlive the attempt (P2-40 OOM) ---


def test_reader_thread_stops_after_attempt_with_continuous_stderr():
    """Regression: a stderr that never returns b"" (a stalled or continuously
    chatty producer) must not leave the daemon reader thread spinning and
    filling the queue after the attempt finishes -- that leaked unbounded memory
    and OOM-crashed the whole test suite. A stop flag ends the pump.

    Cleanup releases the fake reader unconditionally so that, even if the fix
    regresses, this test only fails (thread still alive) instead of OOM-ing the
    rest of the suite.
    """
    from allaganeye.export.ffmpeg_runner import _run_single_attempt

    keep_emitting = threading.Event()
    keep_emitting.set()

    def fake_readline() -> bytes:
        # Emit forever until cleanup clears the flag, then EOF (b"").
        return b"noise\n" if keep_emitting.is_set() else b""

    proc = MagicMock()
    proc.stderr = MagicMock()
    proc.stderr.readline = MagicMock(side_effect=fake_readline)
    proc.kill = MagicMock()
    proc.wait = MagicMock(return_value=-9)

    cancel = threading.Event()
    cancel.set()  # finish the attempt immediately

    try:
        with patch(
            "allaganeye.export.ffmpeg_runner.subprocess.Popen", return_value=proc
        ):
            _run_single_attempt(
                ["ffmpeg"],
                duration_s=10.0,
                progress_cb=lambda p, s: None,
                cancel_event=cancel,
            )
        # With the stop flag, the reader winds down even though readline never
        # returned b"" during the attempt. Poll briefly for it to exit.
        deadline = time.monotonic() + 2.0
        alive = True
        while time.monotonic() < deadline:
            alive = any(
                t.name == "ffmpeg-stderr" and t.is_alive()
                for t in threading.enumerate()
            )
            if not alive:
                break
            time.sleep(0.02)
        assert not alive, "reader thread leaked after attempt (P2-40 OOM regression)"
    finally:
        keep_emitting.clear()  # release the fake reader so a regression can't OOM
        time.sleep(0.05)


# --- run_export_attempt: libx264 retry also fails ---


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_both_attempts_fail(mock_popen: MagicMock, tmp_path: Path):
    proc_nvenc = MagicMock()
    proc_nvenc.stderr = MagicMock()
    proc_nvenc.stderr.readline = MagicMock(
        side_effect=[
            b"[h264_nvenc @ 0xfff] No NVENC capable devices found\n",
            b"",
        ]
    )
    proc_nvenc.wait = MagicMock(return_value=1)
    proc_nvenc.returncode = 1

    proc_libx264 = MagicMock()
    proc_libx264.stderr = MagicMock()
    proc_libx264.stderr.readline = MagicMock(
        side_effect=[
            b"Error opening codec\n",
            b"",
        ]
    )
    proc_libx264.wait = MagicMock(return_value=1)
    proc_libx264.returncode = 1

    mock_popen.side_effect = _popen_sequence(proc_nvenc, proc_libx264)

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=tmp_path / "out.mp4",
            codec="h264",
            encoder=H264Encoder.NVENC,
            progress_cb=lambda p, s: None,
            fallback_cb=lambda f, t, m: None,
            cancel_event=threading.Event(),
        )
    assert exc_info.value.kind == "ffmpeg.exit_failed"


# --- _build_ffmpeg_args: decode hwaccel (#791) ---


def test_build_args_nvenc_inserts_hwaccel_cuda_before_input(tmp_path: Path):
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
    )
    # -hwaccel cuda -hwaccel_output_format cuda が連続で含まれる
    idx_hwaccel = args.index("-hwaccel")
    assert args[idx_hwaccel : idx_hwaccel + 4] == [
        "-hwaccel",
        "cuda",
        "-hwaccel_output_format",
        "cuda",
    ]
    # -i より前に置かれている (ffmpeg input flag 規則)
    idx_i = args.index("-i")
    assert idx_hwaccel < idx_i


def test_build_args_qsv_has_no_hwaccel_deferred_to_762(tmp_path: Path):
    """QSV decode hwaccel は #762 で wire 予定。現状は no-op (Codex adversarial-review #791 + Idios 判断)."""
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.QSV,
    )
    assert "-hwaccel" not in args
    assert "-hwaccel_output_format" not in args
    # QSV encoder 本体は使われる
    assert "h264_qsv" in args


def test_build_args_amf_has_no_hwaccel_deferred_to_762(tmp_path: Path):
    """AMF decode hwaccel は #762 で wire 予定。現状は no-op (Codex adversarial-review #791 + Idios 判断)."""
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.AMF,
    )
    assert "-hwaccel" not in args
    assert "-hwaccel_output_format" not in args
    # AMF encoder 本体は使われる
    assert "h264_amf" in args


def test_build_args_libx264_has_no_hwaccel(tmp_path: Path):
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.LIBX264,
    )
    # GPU->CPU memcpy 回避: libx264 path には decode hwaccel を付けない
    assert "-hwaccel" not in args
    assert "-hwaccel_output_format" not in args
    # libx264 自体は使われる
    assert "libx264" in args


def test_build_args_copy_codec_has_no_hwaccel_even_with_nvenc_encoder(
    tmp_path: Path,
):
    """codec='copy' は decode/encode しないため、encoder が NVENC でも hwaccel 不要."""
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="copy",
        encoder=H264Encoder.NVENC,
    )
    assert "-hwaccel" not in args
    assert "-hwaccel_output_format" not in args
    # -c copy が指定されている
    idx_c = args.index("-c")
    assert args[idx_c + 1] == "copy"


def test_build_args_hwaccel_positioned_before_ss_to_i(tmp_path: Path):
    """ffmpeg の -hwaccel は input flag であり -ss/-to/-i より前に置く必要がある."""
    args = _build_ffmpeg_args(
        ffmpeg="ffmpeg",
        video=tmp_path / "in.mp4",
        start=1.5,
        end=12.5,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
    )
    idx_hwaccel = args.index("-hwaccel")
    idx_ss = args.index("-ss")
    idx_to = args.index("-to")
    idx_i = args.index("-i")
    assert idx_hwaccel < idx_ss
    assert idx_hwaccel < idx_to
    assert idx_hwaccel < idx_i


# --- run_export_attempt: Popen argv integration tests (#791) ---


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_nvenc_argv_includes_hwaccel_cuda(
    mock_popen: MagicMock, tmp_path: Path
):
    """run_export_attempt -> Popen に渡る argv に -hwaccel cuda が含まれる."""
    proc = MagicMock()
    proc.stderr = MagicMock()
    proc.stderr.readline = MagicMock(
        side_effect=[
            b"out_time_ms=1000000\n",
            b"progress=end\n",
            b"",
        ]
    )
    proc.wait = MagicMock(return_value=0)
    proc.returncode = 0
    mock_popen.side_effect = _popen_writing(proc)

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    # Popen の 1st positional arg (argv list) を取得
    first_call_args = mock_popen.call_args_list[0]
    argv = first_call_args.args[0]
    assert "-hwaccel" in argv
    idx = argv.index("-hwaccel")
    assert argv[idx : idx + 4] == [
        "-hwaccel",
        "cuda",
        "-hwaccel_output_format",
        "cuda",
    ]


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_libx264_fallback_argv_lacks_hwaccel(
    mock_popen: MagicMock, tmp_path: Path
):
    """NVENC init fail -> libx264 retry の 2nd Popen call argv に -hwaccel なし.

    libx264 path で -hwaccel を付けると GPU->CPU memcpy が逆コストになるため、
    fallback retry では確実に decode hwaccel を外すことを担保する.
    """
    proc_nvenc = MagicMock()
    proc_nvenc.stderr = MagicMock()
    proc_nvenc.stderr.readline = MagicMock(
        side_effect=[
            b"[h264_nvenc @ 0xfff] No NVENC capable devices found\n",
            b"",
        ]
    )
    proc_nvenc.wait = MagicMock(return_value=1)
    proc_nvenc.returncode = 1

    proc_libx264 = MagicMock()
    proc_libx264.stderr = MagicMock()
    proc_libx264.stderr.readline = MagicMock(
        side_effect=[
            b"out_time_ms=1000000\n",
            b"progress=end\n",
            b"",
        ]
    )
    proc_libx264.wait = MagicMock(return_value=0)
    proc_libx264.returncode = 0

    mock_popen.side_effect = _popen_sequence(proc_nvenc, proc_libx264)

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=lambda p, s: None,
        fallback_cb=lambda f, t, m: None,
        cancel_event=threading.Event(),
    )
    # 1st call (NVENC) は hwaccel あり、2nd call (libx264 retry) は hwaccel なし
    first_argv = mock_popen.call_args_list[0].args[0]
    second_argv = mock_popen.call_args_list[1].args[0]
    assert "-hwaccel" in first_argv
    assert "-hwaccel" not in second_argv
    assert "libx264" in second_argv


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_run_export_attempt_nvdec_decode_failure_triggers_libx264_retry(
    mock_popen: MagicMock, tmp_path: Path
):
    """#791 Codex Finding 2: NVDEC decode-stage failure (not encoder init) -> libx264 retry.

    With -hwaccel cuda routed through NVDEC, ffmpeg can fail at decode setup
    (cuvidCreateDecoder, CUDA context creation, etc.) before reaching the
    encoder. is_gpu_encoder_failure must detect these stderr patterns so
    run_export_attempt rebuilds argv without -hwaccel cuda and retries with
    libx264.

    Note: real-machine fallback behavior (actual ffmpeg argv hand-off) is
    verified via Iron Law 6 trigger (Idios RTX 5090) per spec section 5.1,
    not in this mocked test.
    """
    proc_nvenc = MagicMock()
    proc_nvenc.stderr = MagicMock()
    proc_nvenc.stderr.readline = MagicMock(
        side_effect=[
            b"[h264_cuvid @ 0xfff] cuvidCreateDecoder failed: invalid argument\n",
            b"",
        ]
    )
    proc_nvenc.wait = MagicMock(return_value=1)
    proc_nvenc.returncode = 1

    proc_libx264 = MagicMock()
    proc_libx264.stderr = MagicMock()
    proc_libx264.stderr.readline = MagicMock(
        side_effect=[
            b"out_time_ms=1000000\n",
            b"progress=end\n",
            b"",
        ]
    )
    proc_libx264.wait = MagicMock(return_value=0)
    proc_libx264.returncode = 0

    mock_popen.side_effect = _popen_sequence(proc_nvenc, proc_libx264)

    fallback_calls: list[tuple[H264Encoder, H264Encoder, str]] = []
    result = run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=tmp_path / "out.mp4",
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=lambda p, s: None,
        fallback_cb=lambda f, t, m: fallback_calls.append((f, t, m)),
        cancel_event=threading.Event(),
    )
    assert result.encoder_used == H264Encoder.LIBX264.value
    assert result.fallback_from == H264Encoder.NVENC.value
    assert len(fallback_calls) == 1
    # libx264 retry argv lacks -hwaccel
    second_argv = mock_popen.call_args_list[1].args[0]
    assert "-hwaccel" not in second_argv


# --- run_export_attempt: partial file cleanup (P3 I-5) ---
# Protective tests ensure the unlink logic fires on exactly the right paths.
# Safety contract:
#   (1) successful 1st attempt -> output NOT deleted (it's the real result)
#   (2) GPU fail -> successful libx264 retry -> output NOT deleted
#   (3) final failure (both attempts fail) -> partial IS deleted
#   (4) cancel -> partial IS deleted


def _make_proc(returncode: int, stderr_lines: list[bytes]) -> MagicMock:
    """Build a fake subprocess.Popen return value."""
    proc = MagicMock()
    proc.stderr = MagicMock()
    proc.stderr.readline = MagicMock(side_effect=[*stderr_lines, b""])
    proc.wait = MagicMock(return_value=returncode)
    proc.returncode = returncode
    return proc


def _popen_writing(proc: MagicMock):
    """#1132: fake Popen that also writes the partial output ffmpeg would create."""

    def side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"partial")
        return proc

    return side


def _popen_sequence(*procs: MagicMock):
    """#1132: sequential fake Popen; each attempt writes the partial it would create."""
    iterator = iter(procs)

    def side(*args, **kwargs):  # type: ignore[no-untyped-def]
        proc = next(iterator)
        Path(args[0][-1]).write_bytes(b"partial")
        return proc

    return side


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_partial_cleanup_success_1st_attempt_output_kept(
    mock_popen: MagicMock, tmp_path: Path
):
    """I-5 safety (1): successful 1st attempt MUST publish the final output."""
    output = tmp_path / "out.mp4"

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"real output")
        return _make_proc(0, [b"out_time_ms=1000000\n", b"progress=end\n"])

    mock_popen.side_effect = popen_side

    result = run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="h264",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    partial = Path(mock_popen.call_args.args[0][-1])
    assert result.encoder_used == H264Encoder.LIBX264.value
    assert result.output_path == output
    assert output.read_bytes() == b"real output"
    assert not partial.exists(), "the temp file must be moved to the final name"
    # codex P1: ffmpeg へ渡すのは出力先と同じ dir の一意な予約 path。
    assert partial != output
    assert partial.parent == tmp_path
    assert partial.name.endswith(".part.mp4")


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_partial_cleanup_gpu_fail_retry_success_output_kept(
    mock_popen: MagicMock, tmp_path: Path
):
    """I-5 safety (2): GPU fail -> libx264 retry success -> output published."""
    output = tmp_path / "out.mp4"
    call_count = 0

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        nonlocal call_count
        call_count += 1
        if call_count == 1:
            # 1st attempt (NVENC): writes partial then fails
            Path(args[0][-1]).write_bytes(b"partial")
            return _make_proc(
                1, [b"[h264_nvenc @ 0xfff] No NVENC capable devices found\n"]
            )
        # 2nd attempt (libx264): rewrites and succeeds
        Path(args[0][-1]).write_bytes(b"real output")
        return _make_proc(0, [b"out_time_ms=1000000\n", b"progress=end\n"])

    mock_popen.side_effect = popen_side

    result = run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="h264",
        encoder=H264Encoder.NVENC,
        progress_cb=lambda p, s: None,
        fallback_cb=lambda f, t, m: None,
        cancel_event=threading.Event(),
    )
    first = mock_popen.call_args_list[0].args[0][-1]
    second = mock_popen.call_args_list[1].args[0][-1]
    assert first == second, "retry must reuse the reserved temp path"
    partial = Path(second)
    assert result.encoder_used == H264Encoder.LIBX264.value
    assert output.read_bytes() == b"real output"
    assert not partial.exists()


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_partial_cleanup_final_failure_output_deleted(
    mock_popen: MagicMock, tmp_path: Path
):
    """I-5 safety (3): both attempts fail -> neither final nor temp remains."""
    output = tmp_path / "out.mp4"
    call_count = 0

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        nonlocal call_count
        call_count += 1
        Path(args[0][-1]).write_bytes(b"partial")
        if call_count == 1:
            return _make_proc(
                1, [b"[h264_nvenc @ 0xfff] No NVENC capable devices found\n"]
            )
        return _make_proc(1, [b"Error opening codec\n"])

    mock_popen.side_effect = popen_side

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="h264",
            encoder=H264Encoder.NVENC,
            progress_cb=lambda p, s: None,
            fallback_cb=lambda f, t, m: None,
            cancel_event=threading.Event(),
        )
    assert exc_info.value.kind == "ffmpeg.exit_failed"
    assert not output.exists(), "final output MUST NOT exist"
    assert [p.name for p in tmp_path.iterdir()] == [], (
        "temp output MUST be deleted on final failure"
    )


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_partial_cleanup_cancel_output_deleted(mock_popen: MagicMock, tmp_path: Path):
    """I-5 safety (4): cancel -> neither final nor temp remains."""
    output = tmp_path / "out.mp4"
    cancel = threading.Event()
    cancel.set()  # cancel immediately

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"partial")
        return _make_proc(-9, [])

    mock_popen.side_effect = popen_side

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="h264",
            encoder=H264Encoder.LIBX264,
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=cancel,
        )
    assert exc_info.value.kind == "cancelled"
    assert not output.exists(), "final output MUST NOT exist"
    assert [p.name for p in tmp_path.iterdir()] == [], (
        "temp output MUST be deleted on cancel"
    )


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_preexisting_part_named_file_is_not_touched(
    mock_popen: MagicMock, tmp_path: Path
):
    """codex P1: a predictable `<stem>.part.mp4` must not be truncated."""
    output = tmp_path / "out.mp4"
    decoy = tmp_path / "out.part.mp4"
    decoy.write_bytes(b"keep me")

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="h264",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    partial = Path(mock_popen.call_args.args[0][-1])
    assert partial != decoy
    assert decoy.read_bytes() == b"keep me"
    assert output.read_bytes() == b"new"


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_success_replaces_a_preexisting_final_output(
    mock_popen: MagicMock, tmp_path: Path
):
    """#1132: --overwrite-style success replaces the final name atomically."""
    output = tmp_path / "out.mp4"
    output.write_bytes(b"old")

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="copy",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert output.read_bytes() == b"new"
    assert [p.name for p in tmp_path.iterdir()] == ["out.mp4"]


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_temp_creation_permission_error_fails_fast(
    mock_popen: MagicMock, tmp_path: Path
):
    """#1229 review 1-4a: 書き込み拒否を mkstemp の再試行で潰さない (即失敗)。"""
    output = tmp_path / "out.mp4"
    calls = {"n": 0}

    def deny_create(path, flags, mode=0o777):  # type: ignore[no-untyped-def]
        if flags & os.O_CREAT:
            calls["n"] += 1
            raise PermissionError(13, "Permission denied")
        return real_open(path, flags, mode)

    real_open = os.open
    with patch("allaganeye.export.ffmpeg_runner.os.open", side_effect=deny_create):
        with pytest.raises(ExportError) as exc_info:
            run_export_attempt(
                video=tmp_path / "in.mp4",
                start=0.0,
                end=10.0,
                output=output,
                codec="copy",
                encoder=H264Encoder.LIBX264,
                progress_cb=lambda p, s: None,
                fallback_cb=None,
                cancel_event=threading.Event(),
            )
    assert exc_info.value.kind == "output.temp_create_failed"
    assert calls["n"] == 1, "must not retry PermissionError"
    mock_popen.assert_not_called()
    assert not output.exists()


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_name_pattern_subfolder_is_created(mock_popen: MagicMock, tmp_path: Path):
    """#1229 review 1-4c: `sub/out.mp4` のような subfolder を書ける。"""
    output = tmp_path / "sub" / "out.mp4"

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="copy",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert output.read_bytes() == b"new"


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_stale_partial_for_the_same_output_is_removed(
    mock_popen: MagicMock, tmp_path: Path
):
    """#1229 review 1-4b + codex P1 + R2 (判断点 4 (a)): 固有接頭辞の古い残骸だけを消す。"""
    output = tmp_path / "out.mp4"
    stale = tmp_path / ".allaganeye-part.out.deadbeef1234.part.mp4"
    stale.write_bytes(b"orphan")
    old = time.time() - 7200
    os.utime(stale, (old, old))

    # 無関係な file (固有接頭辞が無い) と、直前の別 process が使っている temp は残す。
    decoy = tmp_path / ".out.backup.part.mp4"
    decoy.write_bytes(b"other")
    # ae-eval3 R2: 同じ形に見える利用者のファイル (接頭辞無し) も消さない。
    user_file = tmp_path / ".my holiday video.0a1b2c3d4e5f.part.mp4"
    user_file.write_bytes(b"keep")
    os.utime(user_file, (old, old))
    recent = tmp_path / ".allaganeye-part.out.cafebabe1234.part.mp4"
    recent.write_bytes(b"live")

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="copy",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert not stale.exists(), "stale temp for this output must be removed"
    assert decoy.read_bytes() == b"other", "unrelated files are untouched"
    assert user_file.read_bytes() == b"keep", (
        "user files without our prefix are untouched"
    )
    assert recent.read_bytes() == b"live", "live temp files are untouched"
    assert output.read_bytes() == b"new"


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_stale_partial_for_a_renamed_output_is_removed(
    mock_popen: MagicMock, tmp_path: Path
):
    """#1229 R2: 別名で再実行しても、前の名前の残骸を掃除する。"""
    output = tmp_path / "new-name.mp4"
    orphan = tmp_path / ".allaganeye-part.old-name.deadbeef1234.part.mp4"
    orphan.write_bytes(b"orphan")
    old = time.time() - 7200
    os.utime(orphan, (old, old))

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=tmp_path / "in.mp4",
        start=0.0,
        end=10.0,
        output=output,
        codec="copy",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert not orphan.exists(), "renamed-output temp is removed on the next run"


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_stale_partial_cleanup_preserves_source_video(
    mock_popen: MagicMock, tmp_path: Path
):
    """Codex 再レビュー: 入力動画が一時ファイル命名規則に一致し古くても消さない。"""
    source = tmp_path / ".allaganeye-part.recording.012345abcdef.part.mp4"
    source.write_bytes(b"SOURCE")
    old = time.time() - 7200
    os.utime(source, (old, old))
    output = tmp_path / "clip.mp4"
    orphan = tmp_path / ".allaganeye-part.clip.deadbeef1234.part.mp4"
    orphan.write_bytes(b"orphan")
    os.utime(orphan, (old, old))

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        assert source.read_bytes() == b"SOURCE", "source must exist when ffmpeg runs"
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side

    run_export_attempt(
        video=source,
        start=0.0,
        end=10.0,
        output=output,
        codec="copy",
        encoder=H264Encoder.LIBX264,
        progress_cb=lambda p, s: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
    )
    assert source.read_bytes() == b"SOURCE", "source video must not be deleted"
    assert not orphan.exists(), "stale temp of this tool is still removed"
    assert output.read_bytes() == b"new"


def test_stale_partial_cleanup_preserves_output_matching_pattern(tmp_path: Path):
    """Codex 再レビュー: 既存の最終出力自身も残骸として消さない。"""
    output = tmp_path / ".allaganeye-part.out.abcdef123456.part.mp4"
    output.write_bytes(b"previous")
    old = time.time() - 7200
    os.utime(output, (old, old))
    partial = _fr._partial_output_path(output)
    try:
        assert output.read_bytes() == b"previous"
    finally:
        partial.unlink(missing_ok=True)


def test_stale_partial_cleanup_preserves_source_through_unc_alias(
    tmp_path: Path,
) -> None:
    """ae-eval7 runner7-01: UNC ループバック名で渡した入力動画も実体で保護する。"""
    if os.name != "nt":
        pytest.skip("Windows loopback admin share")
    source = tmp_path / ".allaganeye-part.recording.012345abcdef.part.mp4"
    source.write_bytes(b"SOURCE")
    old = time.time() - 7200
    os.utime(source, (old, old))
    drive = tmp_path.drive
    unc_root = f"\\\\localhost\\{drive.rstrip(':')}$"
    rel = str(tmp_path)[len(drive) :]
    unc_source = Path(unc_root + rel) / source.name
    try:
        os.stat(unc_source)
    except OSError:
        pytest.skip("loopback admin share is not accessible")
    output = tmp_path / "clip.mp4"
    partial = _fr._partial_output_path(output, source=unc_source)
    try:
        assert source.read_bytes() == b"SOURCE"
    finally:
        partial.unlink(missing_ok=True)


def test_stale_partial_cleanup_preserves_hardlink_to_source(tmp_path: Path) -> None:
    """ae-eval7 runner7-01: 入力動画へのハードリンク名も実体で保護する。"""
    source = tmp_path / "source.mp4"
    source.write_bytes(b"SOURCE")
    alias = tmp_path / ".allaganeye-part.alias.abcdef123456.part.mp4"
    try:
        os.link(source, alias)
    except OSError:
        pytest.skip("hardlink is not supported on this filesystem")
    old = time.time() - 7200
    os.utime(source, (old, old))
    output = tmp_path / "clip.mp4"
    partial = _fr._partial_output_path(output, source=source)
    try:
        assert alias.read_bytes() == b"SOURCE"
    finally:
        partial.unlink(missing_ok=True)


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
@pytest.mark.skipif(os.name != "nt", reason="Windows file-sharing semantics")
def test_locked_output_fails_before_ffmpeg(mock_popen: MagicMock, tmp_path: Path):
    """#1229 R1: 別プロセスが開いている実ファイルはエンコード前に output.locked で止まる。

    代理物 (出力先をディレクトリにする) ではなく、別プロセスが ``open(rb)`` で
    実際に保持したまま検査する。 Windows の ``os.replace`` は、開いている側が
    ``FILE_SHARE_DELETE`` を許していないと失敗するため、``O_WRONLY`` では
    検出できない (旧実装の欠陥)。
    """

    output = tmp_path / "out.mp4"
    output.write_bytes(b"prior")
    ready = tmp_path / "ready"
    holder = tmp_path / "holder.py"
    holder.write_text(
        "import sys, time\n"
        "f = open(sys.argv[1], 'rb')\n"
        "open(sys.argv[2], 'w').write('ready')\n"
        "time.sleep(60)\n",
        encoding="utf-8",
    )
    # 事前検査が壊れたら ffmpeg を起動せず即失敗させる (MagicMock のままだと
    # readline が終わらずハングする)。
    mock_popen.side_effect = AssertionError("ffmpeg must not run when output is locked")
    child = _REAL_POPEN([sys.executable, str(holder), str(output), str(ready)])
    try:
        deadline = time.time() + 20
        while not ready.exists() and time.time() < deadline:
            time.sleep(0.05)
        assert ready.exists(), "holder did not open the file"

        with pytest.raises(ExportError) as exc_info:
            run_export_attempt(
                video=tmp_path / "in.mp4",
                start=0.0,
                end=10.0,
                output=output,
                codec="copy",
                encoder=H264Encoder.LIBX264,
                progress_cb=lambda p, s: None,
                fallback_cb=None,
                cancel_event=threading.Event(),
            )
        assert exc_info.value.kind == "output.locked"
        mock_popen.assert_not_called()
        assert output.read_bytes() == b"prior"
    finally:
        child.kill()
        child.wait()


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_output_file_name_over_255_fails_before_ffmpeg(
    mock_popen: MagicMock, tmp_path: Path
):
    """ae-eval4 N7/N8: 255 文字超のファイル名はエンコード前に理由付きで止まる。"""
    mock_popen.side_effect = AssertionError(
        "ffmpeg must not run for an over-long file name"
    )
    output = tmp_path / ("a" * 256 + ".mp4")
    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="copy",
            encoder=H264Encoder.LIBX264,
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=threading.Event(),
        )
    assert exc_info.value.kind == "output.temp_create_failed"
    assert "too long" in exc_info.value.message
    assert "Shorten" in (exc_info.value.hint or "")
    mock_popen.assert_not_called()


def test_wide_characters_count_as_two_units_for_file_name_limit(
    tmp_path: Path,
):
    """ae-eval5 adversarial-07: surrogate pair は UTF-16 で 2 単位として数える。"""
    output = tmp_path / (chr(0x1F600) * 128 + ".mp4")
    with pytest.raises(ExportError) as exc_info:
        _fr._partial_output_path(output)
    assert exc_info.value.kind == "output.temp_create_failed"
    assert "260 units" in exc_info.value.message


def test_publish_output_message_omits_extended_prefix(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    """ae-eval5 runner-02: 利用者向けメッセージに `\\\\?\\` を出さない。"""
    partial = tmp_path / ".allaganeye-part.out.0123456789ab.part.mp4"
    output = tmp_path / "out.mp4"

    def _replace(src: object, dst: object) -> None:
        raise OSError(
            13,
            "Permission denied",
            "\\\\?\\E:\\very\\long\\out.mp4",
            None,
            "\\\\?\\E:\\very\\long\\out.mp4",
        )

    monkeypatch.setattr(_fr.os, "replace", _replace)
    with pytest.raises(ExportError) as exc_info:
        _fr._publish_output(partial, output)
    assert "\\\\?\\" not in exc_info.value.message
    assert "Permission denied" in exc_info.value.message


def test_assert_output_replaceable_treats_enametoolong_as_absent(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    """POSIX は 255 文字超の名前の stat で ENAMETOOLONG を投げる (CI python job 回帰)。

    存在し得ない名前なので事前検査は素通りし、_partial_output_path の名前長検証が
    理由付きで止める。
    """

    def _raise(self: Path, *args: object, **kwargs: object) -> bool:
        raise OSError(errno.ENAMETOOLONG, "File name too long")

    monkeypatch.setattr(Path, "exists", _raise)
    _fr._assert_output_replaceable(tmp_path / "out.mp4")


@pytest.mark.skipif(os.name != "nt", reason="Windows long paths")
@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_long_output_path_succeeds_with_extended_prefix(
    mock_popen: MagicMock, tmp_path: Path
):
    """ae-eval4 N7/N8: 260 文字を超える出力パスも書き出せる。"""
    root = tmp_path / ("d" * 50) / ("e" * 50) / ("f" * 50)
    _fr._os_path(root).mkdir(parents=True, exist_ok=True)
    output = root / ("o" * 60 + ".mp4")
    assert len(str(output)) > 260
    seen_output: list[str] = []

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        seen_output.append(args[0][-1])
        Path(args[0][-1]).write_bytes(b"new")
        return _make_proc(0, [b"progress=end\n"])

    mock_popen.side_effect = popen_side
    try:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="copy",
            encoder=H264Encoder.LIBX264,
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=threading.Event(),
        )
        assert _fr._os_path(output).read_bytes() == b"new"
        assert seen_output and seen_output[0].startswith("\\\\?\\")
    finally:
        import shutil

        shutil.rmtree(_fr._os_path(root), ignore_errors=True)


def test_partial_name_fits_ntfs_component_limit_for_long_stem(tmp_path: Path):
    """Codex review (2026-12-15): 長い出力名でも一時名が 255 文字を超えない。"""
    output = tmp_path / ("a" * 230 + ".mp4")
    partial = _fr._partial_output_path(output)
    try:
        assert len(partial.name) <= 255
        assert partial.name.startswith(".allaganeye-part.")
        assert partial.name.endswith(".part.mp4")
    finally:
        partial.unlink(missing_ok=True)


def test_unlocked_output_passes_precheck(tmp_path: Path):
    """ロックされていない既存ファイルは事前検査を通る (#1229 R1 の偽陽性防止)。"""
    output = tmp_path / "out.mp4"
    output.write_bytes(b"x")
    _fr._assert_output_replaceable(output)


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
@pytest.mark.skipif(os.name != "nt", reason="Windows read-only attribute")
def test_readonly_output_fails_before_ffmpeg(mock_popen: MagicMock, tmp_path: Path):
    """#1229 R1 回帰 (ae-eval3): 読み取り専用の既存出力はエンコード前に止まる。"""
    output = tmp_path / "out.mp4"
    output.write_bytes(b"prior")
    os.chmod(output, stat.S_IREAD)
    mock_popen.side_effect = AssertionError(
        "ffmpeg must not run when output is read-only"
    )
    try:
        with pytest.raises(ExportError) as exc_info:
            run_export_attempt(
                video=tmp_path / "in.mp4",
                start=0.0,
                end=10.0,
                output=output,
                codec="copy",
                encoder=H264Encoder.LIBX264,
                progress_cb=lambda p, s: None,
                fallback_cb=None,
                cancel_event=threading.Event(),
            )
        assert exc_info.value.kind == "output.locked"
        mock_popen.assert_not_called()
    finally:
        os.chmod(output, stat.S_IWRITE | stat.S_IREAD)


@pytest.mark.skipif(os.name == "nt", reason="POSIX O_WRONLY on a directory fails")
def test_posix_directory_output_fails_precheck(tmp_path: Path):
    """POSIX 分岐: ディレクトリは O_WRONLY で開けず output.locked になる。"""
    output = tmp_path / "out.mp4"
    output.mkdir()
    with pytest.raises(ExportError) as exc_info:
        _fr._assert_output_replaceable(output)
    assert exc_info.value.kind == "output.locked"


# --- run_export_attempt: ownership-safe cleanup (Finding 1) ---
# The I-5 cleanup must only remove files THIS attempt created. A pre-existing
# valid output (left by a prior run, or a path that already held content) must
# survive a failure/cancel where ffmpeg never rewrote it -- otherwise a transient
# failure silently destroys a good file the attempt did not own.


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_preexisting_output_preserved_on_failure(mock_popen: MagicMock, tmp_path: Path):
    """Finding 1: a PRE-EXISTING output is NOT deleted when the attempt fails
    without rewriting it (ownership-safe). The fake proc fails (returncode 1)
    and never touches the file, so output_pre_existed is True and the unlink
    must be skipped.
    """
    output = tmp_path / "out.mp4"
    output.write_bytes(b"good prior output")  # exists BEFORE the attempt

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        # Note: does NOT write output -- ffmpeg failed before truncating it.
        return _make_proc(1, [b"Error opening codec\n"])

    mock_popen.side_effect = popen_side

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="h264",
            encoder=H264Encoder.LIBX264,  # avoid the fallback path
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=threading.Event(),
        )
    assert exc_info.value.kind == "ffmpeg.exit_failed"
    assert output.exists(), "pre-existing output MUST NOT be deleted on failure"
    assert output.read_bytes() == b"good prior output", "bytes must be unchanged"


# --- _build_ffmpeg_args: video_filter (#481) ---


def test_build_args_default_unchanged_pin():
    """#481: video_filter を省略した argv は従来と完全一致 (bit-same pin).

    default 経路 (video_filter=None) の出力リストが変更前と同一であることを
    explicit assert で担保。-vf は不在、NVDEC hwaccel (-hwaccel cuda) は維持。
    """
    args_h264 = _build_ffmpeg_args(
        "ffmpeg", Path("in.mkv"), 1.0, 2.0, Path("out.mp4"), "h264", H264Encoder.NVENC
    )
    assert "-vf" not in args_h264
    assert "-hwaccel" in args_h264  # NVDEC zero-copy 維持


def test_build_args_video_filter_inserts_vf_and_uses_decode_only_hwaccel():
    """#481 + #899: video_filter 指定時は -vf を挿入し decode-only hwaccel を使う.

    #899 以前: video_filter 指定時は _DECODE_HWACCEL_ARGS を挿入しなかった。
    #899 以降: _DECODE_HWACCEL_ARGS_FILTERED を使い NVENC は -hwaccel cuda のみ
    (zero-copy の -hwaccel_output_format cuda は付けない)。GPU decode + CPU crop。
    """
    args = _build_ffmpeg_args(
        "ffmpeg",
        Path("in.mkv"),
        1.0,
        2.0,
        Path("out.mp4"),
        "h264",
        H264Encoder.NVENC,
        video_filter="crop=534:392:24:22",
    )
    # #899: decode-only hwaccel is now injected for filtered NVENC
    assert "-hwaccel" in args
    idx = args.index("-hwaccel")
    assert args[idx + 1] == "cuda"
    assert "-hwaccel_output_format" not in args
    i = args.index("-vf")
    assert args[i + 1] == "crop=534:392:24:22"
    assert args.index("-vf") < args.index("-c:v")


def test_run_export_attempt_rejects_filter_with_copy():
    """#481: codec=='copy' かつ video_filter 指定は ValueError (意味的矛盾)."""
    with pytest.raises(ValueError):
        run_export_attempt(
            Path("in.mkv"),
            0.0,
            1.0,
            Path("o.mp4"),
            "copy",
            H264Encoder.LIBX264,
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=threading.Event(),
            video_filter="crop=2:2:0:0",
        )


@patch("allaganeye.export.ffmpeg_runner.subprocess.Popen")
def test_preexisting_output_preserved_on_cancel(mock_popen: MagicMock, tmp_path: Path):
    """Finding 1: a PRE-EXISTING output is NOT deleted on cancel when the
    attempt did not rewrite it.
    """
    output = tmp_path / "out.mp4"
    output.write_bytes(b"good prior output")  # exists BEFORE the attempt
    cancel = threading.Event()
    cancel.set()  # cancel immediately

    def popen_side(*args, **kwargs):  # type: ignore[no-untyped-def]
        # Does NOT write output.
        return _make_proc(-9, [])

    mock_popen.side_effect = popen_side

    with pytest.raises(ExportError) as exc_info:
        run_export_attempt(
            video=tmp_path / "in.mp4",
            start=0.0,
            end=10.0,
            output=output,
            codec="h264",
            encoder=H264Encoder.LIBX264,
            progress_cb=lambda p, s: None,
            fallback_cb=None,
            cancel_event=cancel,
        )
    assert exc_info.value.kind == "cancelled"
    assert output.exists(), "pre-existing output MUST NOT be deleted on cancel"
    assert output.read_bytes() == b"good prior output", "bytes must be unchanged"


# --- _build_ffmpeg_args: filter-aware decode-only hwaccel (#899) ---


def _args(**kw):  # type: ignore[no-untyped-def]
    """Helper: call _build_ffmpeg_args with minimal defaults."""
    return _build_ffmpeg_args(
        "ffmpeg",
        Path("in.mkv"),
        10.0,
        20.0,
        Path("out.mp4"),
        "h264",
        kw.pop("encoder", H264Encoder.NVENC),
        kw.pop("video_filter", None),
        **kw,
    )


def test_filtered_nvenc_uses_decode_only_hwaccel():
    """#899: NVENC + video_filter -> decode-only -hwaccel cuda (NO -hwaccel_output_format)."""
    args = _args(video_filter="crop=100:100:0:0")
    # decode-only: -hwaccel cuda BUT NOT -hwaccel_output_format cuda
    assert "-hwaccel" in args
    i = args.index("-hwaccel")
    assert args[i + 1] == "cuda"
    assert "-hwaccel_output_format" not in args
    # filter still applied, before -c:v
    assert "-vf" in args and "crop=100:100:0:0" in args
    assert args.index("-vf") < args.index("-c:v")
    # hwaccel is before -i
    assert args.index("-hwaccel") < args.index("-i")


def test_filtered_nvenc_force_software_decode_omits_hwaccel():
    """#899: force_software_decode=True suppresses decode hwaccel entirely."""
    args = _args(video_filter="crop=100:100:0:0", force_software_decode=True)
    assert "-hwaccel" not in args
    assert "-vf" in args  # filter still applied


def test_unfiltered_nvenc_zerocopy_unchanged():
    """#899 regression pin: unfiltered NVENC must still use full zero-copy NVDEC."""
    args = _args(video_filter=None)
    # export path: full zero-copy NVDEC (regression pin)
    assert "-hwaccel" in args and "cuda" in args
    assert "-hwaccel_output_format" in args
    assert args[args.index("-hwaccel_output_format") + 1] == "cuda"


def test_filtered_libx264_no_hwaccel():
    """#899: LIBX264 + video_filter -> no hwaccel (CPU path, unchanged)."""
    args = _args(encoder=H264Encoder.LIBX264, video_filter="crop=100:100:0:0")
    assert "-hwaccel" not in args


# --- _nvenc_decode_stage_failure (#899) ---


def test_nvenc_decode_stage_failure_true_for_nvdec_patterns():
    from allaganeye.export.ffmpeg_runner import _nvenc_decode_stage_failure

    assert _nvenc_decode_stage_failure("... cuvidCreateDecoder failed ...")
    assert _nvenc_decode_stage_failure("... hwaccel transfer data failed ...")
    assert _nvenc_decode_stage_failure("... Cannot load libcuda ...")


def test_nvenc_decode_stage_failure_false_for_encode_init():
    from allaganeye.export.ffmpeg_runner import _nvenc_decode_stage_failure

    assert not _nvenc_decode_stage_failure("... No NVENC capable devices found ...")
    assert not _nvenc_decode_stage_failure("... OpenEncodeSessionEx failed ...")


def test_is_gpu_encoder_failure_backward_compat():
    # 合成集合なので encode-init も decode-stage も True (既存契約不変)
    assert is_gpu_encoder_failure("No NVENC capable devices found", H264Encoder.NVENC)
    assert is_gpu_encoder_failure("cuvidCreateDecoder failed", H264Encoder.NVENC)


# --- run_export_attempt: 3-tier ladder for filtered NVENC (#899) ---


def _run(monkeypatch, tmp_path, outcomes):  # type: ignore[no-untyped-def]
    """outcomes: list of (returncode, stderr). Each attempt returns the next entry.
    captured records the argv list passed to each attempt.
    """
    captured: list[list[str]] = []
    it = iter(outcomes)

    def fake_attempt(
        args: list[str],
        duration_s: float,
        progress_cb,
        cancel_event,
    ) -> _AttemptOutcome:
        captured.append(list(args))
        rc, err = next(it)
        if rc == 0:
            Path(args[-1]).write_bytes(b"partial")
        return _AttemptOutcome(returncode=rc, stderr_tail=err)

    monkeypatch.setattr(_fr, "_run_single_attempt", fake_attempt)
    monkeypatch.setattr(_fr, "find_ffmpeg", lambda: "ffmpeg")
    res = run_export_attempt(
        tmp_path / "in.mkv",
        10.0,
        20.0,
        tmp_path / "out.mp4",
        "h264",
        H264Encoder.NVENC,
        progress_cb=lambda *a: None,
        fallback_cb=None,
        cancel_event=threading.Event(),
        video_filter="crop=100:100:0:0",
    )
    return res, captured


def test_tier1_decode_failure_retries_software_decode_nvenc(monkeypatch, tmp_path):
    """#899: tier1 (NVDEC) decode 失敗 -> tier2 (software decode + NVENC) 成功."""
    res, captured = _run(
        monkeypatch,
        tmp_path,
        [
            (1, "cuvidCreateDecoder failed"),  # tier1
            (0, ""),  # tier2
        ],
    )
    assert len(captured) == 2
    assert "-hwaccel" in captured[0]  # tier1 = NVDEC (-hwaccel cuda)
    assert "-hwaccel" not in captured[1]  # tier2 = software decode
    # tier2 still uses NVENC encoder
    assert "-c:v" in captured[1] and "h264_nvenc" in captured[1]
    assert res.encoder_used == "h264_nvenc"
    assert res.fallback_from is None


def test_tier1_encode_failure_skips_to_libx264(monkeypatch, tmp_path):
    """#899: tier1 encode-init 失敗 -> tier2 skip -> tier3 libx264 (2 attempts total)."""
    res, captured = _run(
        monkeypatch,
        tmp_path,
        [
            (1, "No NVENC capable devices found"),  # tier1 (encode-init)
            (0, ""),  # tier3 (libx264)
        ],
    )
    assert len(captured) == 2
    assert "h264_nvenc" not in captured[1] and "libx264" in captured[1]
    assert res.encoder_used == "libx264"
    assert res.fallback_from == "h264_nvenc"


def test_tier2_failure_falls_to_libx264(monkeypatch, tmp_path):
    """#899: tier1 decode 失敗 -> tier2 (software+NVENC) も失敗 -> tier3 libx264 (3 attempts)."""
    res, captured = _run(
        monkeypatch,
        tmp_path,
        [
            (1, "hwaccel transfer data failed"),  # tier1 decode fail
            (1, "No NVENC capable devices found"),  # tier2 encode fail
            (0, ""),  # tier3 libx264
        ],
    )
    assert len(captured) == 3
    assert "-hwaccel" in captured[0]
    assert "-hwaccel" not in captured[1] and "h264_nvenc" in captured[1]
    assert "libx264" in captured[2]
    assert res.encoder_used == "libx264"
    assert res.fallback_from == "h264_nvenc"
