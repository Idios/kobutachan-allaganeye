"""Layer 1 Golden Fixture generator for PR 3-2b2 (frame_source, splitter)."""

from __future__ import annotations

import subprocess
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.exceptions import VideoProcessingError
from allaganeye.video.detector import (
    _decode_gray_raw,
    _probe_frame_rgb,
    _probe_frame_rgb_hires,
)
from allaganeye.video.splitter import _ffmpeg_split


def _capture_split(start: float, end: float) -> dict[str, Any]:
    fake = subprocess.CompletedProcess(
        args=["ffmpeg"], returncode=0, stdout="", stderr=""
    )
    with (
        patch("allaganeye.video.splitter.find_ffmpeg", return_value="ffmpeg"),
        patch(
            "allaganeye.video.splitter.subprocess.run", return_value=fake
        ) as mock_run,
    ):
        _ffmpeg_split(
            Path("input.mp4"), start=start, end=end, output=Path("match_001.mp4")
        )
    assert mock_run.call_args is not None
    cmd = mock_run.call_args.args[0]
    return {
        "start": start,
        "end": end,
        "args": cmd[1:],
        "timeout": mock_run.call_args.kwargs["timeout"],
    }


def _capture_probe(kind: str, timestamp: float) -> dict[str, Any]:
    fake = subprocess.CompletedProcess(
        args=["ffmpeg"], returncode=1, stdout=b"", stderr=b""
    )
    with (
        patch("allaganeye.video.detector.find_ffmpeg", return_value="ffmpeg"),
        patch(
            "allaganeye.video.detector.subprocess.run", return_value=fake
        ) as mock_run,
    ):
        if kind == "gray":
            _decode_gray_raw(Path("sample.mp4"), timestamp)
        elif kind == "rgb_lowres":
            _probe_frame_rgb(Path("sample.mp4"), timestamp, 180)
        else:
            _probe_frame_rgb_hires(Path("sample.mp4"), timestamp)
    assert mock_run.call_args is not None
    cmd = mock_run.call_args.args[0]
    return {
        "kind": kind,
        "timestamp": timestamp,
        "args": cmd[1:],
        "timeout": mock_run.call_args.kwargs["timeout"],
    }


def _capture_split_error(
    *, side_effect: Exception | None = None, stderr: str = ""
) -> str:
    run_kwargs: dict[str, Any]
    if side_effect is not None:
        run_kwargs = {"side_effect": side_effect}
    else:
        run_kwargs = {
            "return_value": subprocess.CompletedProcess(
                args=["ffmpeg"], returncode=1, stdout="", stderr=stderr
            )
        }
    with (
        patch("allaganeye.video.splitter.find_ffmpeg", return_value="ffmpeg"),
        patch("allaganeye.video.splitter.subprocess.run", **run_kwargs),
    ):
        try:
            _ffmpeg_split(
                Path("input.mp4"), start=0.0, end=10.0, output=Path("match_001.mp4")
            )
        except VideoProcessingError as exc:
            return str(exc)
    raise AssertionError("expected VideoProcessingError")


def generate_splitter_3_2b2() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2b2."""
    split_pairs = [
        (0.0, 10.0),
        (0.0, 30.0),
        (0.0, 30.4),
        (0.0, 30.5),
        (120.5, 1380.2),
        (600.0, 1200.0),
        (10.0, 0.0),
    ]
    probe_specs = [
        (kind, ts)
        for kind in ("gray", "rgb_lowres", "rgb_hires")
        for ts in (0.0, 12.5, 600.25)
    ]
    return {
        "schema_version": 1,
        "domain": "splitter_3_2b2",
        "split_cases": [_capture_split(s, e) for s, e in split_pairs],
        "probe_arg_cases": [_capture_probe(k, ts) for k, ts in probe_specs],
        "error_messages": {
            "not_found": _capture_split_error(side_effect=FileNotFoundError()),
            "timed_out": _capture_split_error(
                side_effect=subprocess.TimeoutExpired(cmd="ffmpeg", timeout=120)
            ),
            "nonzero_ascii_tail": _capture_split_error(stderr="A" * 100 + "B" * 500),
            "nonzero_utf8_tail": _capture_split_error(stderr="あ" * 100 + "い" * 500),
        },
    }
