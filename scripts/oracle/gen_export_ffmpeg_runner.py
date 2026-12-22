"""Layer 1 Golden Fixture generator for PR 3-4b (`export::ffmpeg_runner`)."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from allaganeye.export.encoder import H264Encoder
from allaganeye.export.ffmpeg_runner import (
    _build_ffmpeg_args,
    _name_units,
    _nvenc_decode_stage_failure,
    _partial_suffix,
    is_gpu_encoder_failure,
)

_ARG_SPECS: list[
    tuple[str, str, float, float, str, str, H264Encoder, str | None, bool]
] = [
    (
        "nvenc_unfiltered",
        "in.mkv",
        1.5,
        12.5,
        "out.mp4",
        "h264",
        H264Encoder.NVENC,
        None,
        False,
    ),
    (
        "nvenc_filtered",
        "in.mkv",
        1.0,
        2.0,
        "out.mp4",
        "h264",
        H264Encoder.NVENC,
        "crop=534:392:24:22",
        False,
    ),
    (
        "nvenc_filtered_sw_decode",
        "in.mkv",
        10.0,
        20.0,
        "out.mp4",
        "h264",
        H264Encoder.NVENC,
        "crop=100:100:0:0",
        True,
    ),
    (
        "nvenc_unfiltered_sw_decode",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "h264",
        H264Encoder.NVENC,
        None,
        True,
    ),
    (
        "qsv_unfiltered",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "h264",
        H264Encoder.QSV,
        None,
        False,
    ),
    (
        "qsv_filtered",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "h264",
        H264Encoder.QSV,
        "crop=100:100:0:0",
        False,
    ),
    (
        "amf_unfiltered",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "h264",
        H264Encoder.AMF,
        None,
        False,
    ),
    (
        "libx264_unfiltered",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "h264",
        H264Encoder.LIBX264,
        None,
        False,
    ),
    (
        "libx264_filtered",
        "in.mkv",
        10.0,
        20.0,
        "out.mp4",
        "h264",
        H264Encoder.LIBX264,
        "crop=100:100:0:0",
        False,
    ),
    (
        "copy_with_nvenc_encoder",
        "in.mp4",
        0.0,
        10.0,
        "out.mp4",
        "copy",
        H264Encoder.NVENC,
        None,
        False,
    ),
    (
        "copy_with_libx264",
        "in.mp4",
        3.125,
        99.875,
        "out.mp4",
        "copy",
        H264Encoder.LIBX264,
        None,
        False,
    ),
]


def generate_export_ffmpeg_runner_3_4b() -> dict[str, Any]:
    stderr_samples = [
        "[h264_nvenc @ 0xfff] No NVENC capable devices found",
        "Cannot load CUDA driver",
        "OpenEncodeSessionEx failed: unsupported device",
        "Could not dynamically load CUDA",
        "Cannot load libcuda.so.1",
        "Device creation failed: out of memory",
        "Device setup failed for decoder on input stream #0:0",
        "No device available for decoder: device type cuda needed",
        "Failed to create CUDA context (1)",
        "Cannot init CUDA",
        "[h264_cuvid @ 0x1] cuvidCreateDecoder failed: invalid argument",
        "hwaccel transfer data failed",
        "cuvid: failed to decode frame",
        "Could not allocate hardware frames",
        "[h264_qsv @ 0xfff] Error creating a MFX session: -3 (unsupported)",
        "Error initializing an internal MFX session",
        "No device available for encoder",
        "DLL amfrt64.dll failed to open",
        "AMF failed to initialise",
        "No OpenCL-supported device",
        "Conversion failed!",
        "",
    ]

    build_args_cases = [
        {
            "name": name,
            "video": video,
            "start": start,
            "end": end,
            "output": output,
            "codec": codec,
            "encoder": enc.value,
            "video_filter": vf,
            "force_software_decode": sw_decode,
            "args": _build_ffmpeg_args(
                ffmpeg="ffmpeg",
                video=Path(video),
                start=start,
                end=end,
                output=Path(output),
                codec=codec,
                encoder=enc,
                video_filter=vf,
                force_software_decode=sw_decode,
            ),
        }
        for name, video, start, end, output, codec, enc, vf, sw_decode in _ARG_SPECS
    ]

    return {
        "schema_version": 1,
        "domain": "export_ffmpeg_runner_3_4b",
        "is_gpu_encoder_failure": [
            {
                "stderr": text,
                "encoder": enc.value,
                "matched": is_gpu_encoder_failure(text, enc),
            }
            for text in stderr_samples
            for enc in H264Encoder
        ],
        "is_nvenc_decode_stage_failure": [
            {"stderr": text, "matched": _nvenc_decode_stage_failure(text)}
            for text in stderr_samples
        ],
        "partial_suffix": [
            {"path": p, "suffix": _partial_suffix(Path(p))}
            for p in ["out.mp4", "out", ".hidden", "a.b.mkv", "out.", "clip.ts"]
        ],
        "name_utf16_units": [
            {"name": n, "units": _name_units(n)}
            for n in [
                "",
                "out.mp4",
                "a" * 255,
                "a" * 256 + ".mp4",
                "試合01.mp4",
                chr(0x1F600) * 128 + ".mp4",
                chr(0x1F600) * 125 + "a.mp4",
            ]
        ],
        "build_ffmpeg_args": build_args_cases,
    }
