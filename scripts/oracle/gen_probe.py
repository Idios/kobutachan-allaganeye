"""Layer 1 Golden Fixture generator for PR 3-1c1 (ffmpeg_path, probe_state, probe)."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.exceptions import InputFileError, VideoProcessingError
from allaganeye.ffmpeg_path import _error_message
from allaganeye.video.probe import (
    _parse_frame_rate,
    _parse_frame_rate_rational,
    probe_video,
)
from allaganeye.video.probe_state import PresenceState, ProbeFailurePolicy


def _make_ffprobe_json(
    *,
    r_frame_rate: str = "30/1",
    avg_frame_rate: str = "30/1",
    duration: Any = "600.0",
    width: Any = 1920,
    height: Any = 1080,
    codec_name: str | None = "h264",
    audio_codec: str | None = "aac",
    include_video: bool = True,
    include_audio: bool = True,
) -> str:
    streams: list[dict[str, Any]] = []
    if include_video:
        vs: dict[str, Any] = {
            "codec_type": "video",
            "width": width,
            "height": height,
            "r_frame_rate": r_frame_rate,
            "avg_frame_rate": avg_frame_rate,
        }
        if codec_name is not None:
            vs["codec_name"] = codec_name
        streams.append(vs)
    if include_audio:
        aus: dict[str, Any] = {"codec_type": "audio"}
        if audio_codec is not None:
            aus["codec_name"] = audio_codec
        streams.append(aus)
    fmt: dict[str, Any] = {} if duration is None else {"duration": duration}
    return json.dumps({"streams": streams, "format": fmt})


def _probe_case(name: str, stdout: str) -> dict[str, Any]:
    fake = subprocess.CompletedProcess(
        args=["ffprobe"], returncode=0, stdout=stdout, stderr=""
    )
    with patch("allaganeye.video.probe.subprocess.run", return_value=fake):
        try:
            res = probe_video(Path("/videos/sample.mp4"))
            return {
                "name": name,
                "stdout": stdout,
                "ok": True,
                "exit_code": 0,
                "result": dict(res),
            }
        except (InputFileError, VideoProcessingError) as exc:
            return {
                "name": name,
                "stdout": stdout,
                "ok": False,
                "exit_code": exc.exit_code,
            }


def generate_probe_3_1c1() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-1c1."""
    err_msgs: dict[str, str] = {}
    for key, plat in (("windows", "win32"), ("macos", "darwin"), ("linux", "linux")):
        with patch("allaganeye.ffmpeg_path.sys.platform", plat):
            err_msgs[key] = _error_message(
                "ffmpeg",
            )

    rates = [
        "30/1",
        "60000/1001",
        "24/1",
        "0/0",
        "0/1",
        "invalid",
        "",
        "30",
        "abc/def",
        "-30/1",
        "30/1/2",
    ]
    rate_cases = [
        {
            "rate": r,
            "fps": _parse_frame_rate(r),
            "rational": list(_parse_frame_rate_rational(r)),
        }
        for r in rates
    ]

    ffprobe_specs = [
        ("normal_mp4", _make_ffprobe_json()),
        (
            "ntsc_fractional",
            _make_ffprobe_json(r_frame_rate="60000/1001", avg_frame_rate="60000/1001"),
        ),
        (
            "fallback_avg_fps",
            _make_ffprobe_json(r_frame_rate="0/0", avg_frame_rate="29/1"),
        ),
        (
            "both_fps_invalid",
            _make_ffprobe_json(r_frame_rate="0/0", avg_frame_rate="invalid"),
        ),
        ("no_audio", _make_ffprobe_json(include_audio=False)),
        ("missing_codecs", _make_ffprobe_json(codec_name=None, audio_codec=None)),
        ("no_video", _make_ffprobe_json(include_video=False)),
        ("empty_streams", _make_ffprobe_json(include_video=False, include_audio=False)),
        ("invalid_json", "{not-json"),
        ("missing_duration", _make_ffprobe_json(duration=None)),
        ("duration_zero", _make_ffprobe_json(duration="0")),
        ("duration_negative", _make_ffprobe_json(duration="-5.0")),
        ("duration_non_numeric", _make_ffprobe_json(duration="N/A")),
        ("width_zero", _make_ffprobe_json(width=0)),
        ("height_zero", _make_ffprobe_json(height=0)),
        ("width_non_numeric", _make_ffprobe_json(width="bad")),
        ("height_non_numeric", _make_ffprobe_json(height="bad")),
    ]
    return {
        "schema_version": 1,
        "domain": "probe_3_1c1",
        "ffmpeg_path": {"error_messages": err_msgs},
        "probe_state": {
            "presence_states": [s.value for s in PresenceState],
            "failure_policies": [p.value for p in ProbeFailurePolicy],
        },
        "probe": {
            "frame_rate_cases": rate_cases,
            "ffprobe_json_cases": [_probe_case(n, s) for n, s in ffprobe_specs],
        },
    }
