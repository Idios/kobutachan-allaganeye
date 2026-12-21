"""Layer 1 Golden Fixture generator for PR 3-2c1 (gpu_detector)."""

from __future__ import annotations

import io
import logging
from pathlib import Path
from typing import Any
from unittest.mock import MagicMock, patch

from allaganeye.video.detector import _FRAME_SIZE
from allaganeye.video.gpu_detector import (
    _check_gpu_usage,
    _decode_chunk,
    _select_gpu_vendor,
    scan_gpu,
)


def _capture_decode_cmd(spec: tuple[Any, ...]) -> dict[str, Any]:
    vendor, codec, start, end, interval, fps_num, fps_den = spec
    grid = [start, start + interval]
    proc = MagicMock(
        stdout=io.BytesIO(bytes(_FRAME_SIZE * len(grid))),
        stderr=io.BytesIO(b""),
        returncode=0,
    )
    proc.wait.return_value = 0
    with (
        patch("allaganeye.video.gpu_detector.find_ffmpeg", return_value="ffmpeg"),
        patch("allaganeye.video.gpu_detector.subprocess.Popen") as mock_popen,
    ):
        mock_popen.return_value.__enter__.return_value = proc
        _decode_chunk(
            Path("test.mp4"),
            start,
            end,
            interval,
            codec=codec,
            chunk_timestamps=grid,
            vendor=vendor,
            source_fps_num=fps_num,
            source_fps_den=fps_den,
        )
    assert mock_popen.call_args is not None
    assert proc.wait.call_args is not None
    return {
        "vendor": vendor,
        "codec": codec,
        "chunk_start": start,
        "chunk_end": end,
        "sample_interval": interval,
        "fps_num": fps_num,
        "fps_den": fps_den,
        "args": mock_popen.call_args.args[0][1:],
        "deadline": proc.wait.call_args.kwargs["timeout"],
    }


def _capture_chunk_plan(
    duration: float, interval: float, cpu_count: int
) -> dict[str, Any]:
    chunks: list[dict[str, Any]] = []
    reported: list[int] = []

    def _fake_decode(
        _vp: Path,
        c_start: float,
        c_end: float,
        _si: float,
        _codec: str | None = None,
        chunk_timestamps: list[float] | None = None,
        _vendor: str | None = None,
        **kwargs: Any,
    ) -> tuple[dict[float, float], str]:
        chunks.append(
            {
                "chunk_start": c_start,
                "chunk_end": c_end,
                "chunk_timestamps": list(chunk_timestamps or []),
                "is_tail": bool(kwargs["is_tail_chunk"]),
            }
        )
        return ({}, "")

    with (
        patch("allaganeye.video.gpu_detector.os.cpu_count", return_value=cpu_count),
        patch("allaganeye.video.gpu_detector._decode_chunk", side_effect=_fake_decode),
    ):
        scan_gpu(
            Path("test.mp4"),
            duration,
            interval,
            15.0,
            chunk_dispatch_callback=reported.append,
        )
    chunks.sort(key=lambda c: (c["chunk_start"], c["chunk_end"]))
    return {
        "duration": duration,
        "sample_interval": interval,
        "cpu_count": cpu_count,
        "reported_num_chunks": reported[0],
        "chunks": chunks,
    }


def _capture_usage(
    stderr: str, codec: str | None, decoder: str | None
) -> dict[str, Any]:
    records: list[tuple[str, str]] = []

    class _MemHandler(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            records.append((record.levelname, record.getMessage()))

    log = logging.getLogger("allaganeye.video.gpu_detector")
    handler = _MemHandler()
    old_level = log.level
    old_propagate = log.propagate
    log.setLevel(logging.INFO)
    log.propagate = False
    log.addHandler(handler)
    try:
        _check_gpu_usage(stderr, codec, decoder)
    finally:
        log.removeHandler(handler)
        log.setLevel(old_level)
        log.propagate = old_propagate
    level, message = records[0]
    return {
        "stderr": stderr,
        "codec": codec,
        "expected_decoder": decoder,
        "level": level,
        "message": message,
    }


def generate_gpu_detector_3_2c1() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2c1."""
    vendor_cases = [
        (req, avail)
        for req, avail in [
            (None, ["nvidia", "amd"]),
            ("auto", ["nvidia", "amd"]),
            (None, ["amd", "intel"]),
            (None, ["intel"]),
            ("auto", ["intel"]),
            (None, []),
            ("", ["intel"]),
            ("nvidia", ["nvidia", "amd"]),
            ("nvidia", ["amd"]),
            ("intel", ["nvidia", "intel"]),
            ("intel", ["nvidia"]),
            ("amd", ["amd", "nvidia"]),
            ("amd", ["nvidia"]),
        ]
    ]
    cmd_specs = [
        (None, None, 0.0, 10.0, 1.0, 60, 1),
        (None, "av1", 0.0, 10.0, 1.0, 60, 1),
        (None, "vp9", 0.0, 10.0, 1.0, 60, 1),
        ("nvidia", "h264", 10.0, 200.0, 3.0, 60000, 1001),
        ("nvidia", "av1", 2.0, 10.0, 1.0, 60, 1),
        ("amd", "h264", 0.0, 10.0, 1.0, 60, 1),
        ("amd", "hevc", 5.0, 15.0, 1.0, 30, 1),
        ("amd", "av1", 12.0, 22.0, 2.5, 60, 1),
        ("amd", "vp9", 0.0, 10.0, 1.0, 60, 1),
        ("intel", "h264", 0.0, 10.0, 1.0, 60, 1),
        ("intel", "hevc", 0.0, 10.0, 1.0, 60, 1),
        ("intel", "vp9", 0.0, 10.0, 1.0, 60, 1),
        ("intel", "av1", 0.0, 10.0, 1.0, 60, 1),
        ("intel", "mpeg2video", 0.0, 10.0, 1.0, 60, 1),
        ("", "av1", 0.0, 10.0, 1.0, 60, 1),
        ("apple", "av1", 0.0, 10.0, 1.0, 60, 1),
    ]
    plan_specs = [
        (10.0, 1.0, 8),
        (10.0, 3.0, 8),
        (5.0, 3.0, 16),
        (48.0, 3.0, 16),
        (60.0, 2.5, 8),
        (1000.0, 3.0, 8),
        (10000.0, 1.0, 8),
        (3.0, 3.0, 4),
    ]
    usage_specs = [
        ("Using h264_cuvid decoder", "h264", "h264_cuvid"),
        ("ffmpeg -hwaccel d3d11va -c:v h264", "h264", None),
        ("ffmpeg -hwaccel QSV -c:v h264_qsv", "h264", "h264_qsv"),
        ("ffmpeg -hwaccel cuda -c:v av1", "av1", "av1_cuvid"),
        ("ffmpeg -hwaccel auto", "vp9", None),
        ("plain software decode log", "h264", None),
        ("plain software decode log", None, None),
    ]
    return {
        "schema_version": 1,
        "domain": "gpu_detector_3_2c1",
        "select_vendor_cases": [
            {
                "requested": req,
                "available": avail,
                "expected": _select_gpu_vendor(req, avail),
            }
            for req, avail in vendor_cases
        ],
        "decode_cmd_cases": [_capture_decode_cmd(s) for s in cmd_specs],
        "chunk_plan_cases": [
            _capture_chunk_plan(d, iv, cpu) for d, iv, cpu in plan_specs
        ],
        "gpu_usage_cases": [_capture_usage(se, c, dec) for se, c, dec in usage_specs],
    }
