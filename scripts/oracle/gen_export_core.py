"""Layer 1 Golden Fixture generator for PR 3-4a (`export::{nvenc_probe, encoder, schema, wire}`)."""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.export.encoder import (
    H264Encoder,
    enumerate_h264_encoders,
    select_h264_encoder,
)
from allaganeye.export.nvenc_probe import probe_nvenc_engine_count
from allaganeye.export.schema import ExportError, ExportSummary, ProgressEvent


def _probe_with_env(models: list[str], env_val: str | None) -> int:
    env = dict(os.environ)
    if env_val is None:
        env.pop("ALLAGANEYE_EXPORT_CONCURRENCY", None)
    else:
        env["ALLAGANEYE_EXPORT_CONCURRENCY"] = env_val
    with patch.dict(os.environ, env, clear=True):
        return probe_nvenc_engine_count(models)


def _enum_with_env(
    vendors: list[str],
    preference: list[str],
    models: list[str],
    env_val: str | None,
) -> list[dict[str, Any]]:
    env = dict(os.environ)
    if env_val is None:
        env.pop("ALLAGANEYE_EXPORT_CONCURRENCY", None)
    else:
        env["ALLAGANEYE_EXPORT_CONCURRENCY"] = env_val
    with patch.dict(os.environ, env, clear=True):
        slots = enumerate_h264_encoders(vendors, preference, models)
    return [
        {
            "slot_index": s.slot_index,
            "encoder_kind": s.encoder_kind.value,
            "display_label": s.display_label,
        }
        for s in slots
    ]


def generate_export_core_3_4a() -> dict[str, Any]:
    nvenc_cases = [
        (["NVIDIA GeForce RTX 5090 (32GB VRAM)"], None),
        (["nvidia geforce rtx 5080"], None),
        (["NVIDIA GeForce RTX 5070"], None),
        (["NVIDIA GeForce RTX 5060"], None),
        (["NVIDIA GeForce RTX 4090"], None),
        (["NVIDIA GeForce RTX 4080"], None),
        (["NVIDIA GeForce RTX 4070"], None),
        (["NVIDIA GeForce RTX 4060"], None),
        (["NVIDIA GeForce GTX 1660"], None),
        ([], None),
        (["NVIDIA GeForce RTX 5090", "NVIDIA GeForce RTX 4060"], None),
        (["NVIDIA GeForce RTX 4090", "Future Unknown 9000"], None),
        (["NVIDIA GeForce RTX 5090"], "5"),
        (["NVIDIA GeForce RTX 5090"], "0"),
        (["NVIDIA GeForce RTX 5090"], "auto"),
    ]
    nvenc_out = [
        {"models": m, "env": e, "count": _probe_with_env(m, e)} for m, e in nvenc_cases
    ]

    encoder_meta = {
        enc.value: {
            "display_label": enc.display_label,
            "quality_args": list(enc.quality_args()),
        }
        for enc in H264Encoder
    }

    select_cases = [
        (["nvidia", "amd"], ["nvidia", "amd", "intel"]),
        (["amd"], ["nvidia", "amd", "intel"]),
        (["intel"], ["nvidia", "amd", "intel"]),
        ([], ["nvidia", "amd", "intel"]),
        (["nvidia"], []),
        (["mali"], ["mali", "nvidia"]),
    ]
    select_out = [
        {
            "vendors": v,
            "preference": p,
            "selected": select_h264_encoder(v, p).value,
        }
        for v, p in select_cases
    ]

    enum_out = {
        "nvenc_5090": _enum_with_env(
            ["nvidia"], ["nvidia", "amd", "intel"], ["NVIDIA GeForce RTX 5090"], None
        ),
        "nvenc_override_2": _enum_with_env(
            ["nvidia"], ["nvidia", "amd", "intel"], ["NVIDIA GeForce RTX 5090"], "2"
        ),
        "amf": _enum_with_env(
            ["amd"], ["nvidia", "amd", "intel"], ["AMD Radeon Graphics"], None
        ),
        "qsv": _enum_with_env(
            ["intel"], ["nvidia", "amd", "intel"], ["Intel UHD Graphics"], None
        ),
        "cpu": _enum_with_env([], ["nvidia", "amd", "intel"], [], None),
    }

    events = {
        "progress": json.loads(
            ProgressEvent.progress(0, 12.5, "encoding").to_json_line()
        ),
        "fallback": json.loads(
            ProgressEvent.fallback(
                2, "h264_nvenc", "libx264", "NVENC init failed"
            ).to_json_line()
        ),
        "error_with_hint": json.loads(
            ProgressEvent.error(
                3, ExportError("ffmpeg.exit_failed", "exit 1", "see stderr tail")
            ).to_json_line()
        ),
        "error_no_hint": json.loads(
            ProgressEvent.error(
                0, ExportError("cancelled", "user requested")
            ).to_json_line()
        ),
        "summary": json.loads(
            ProgressEvent.summary(
                ExportSummary(success=2, failure=1, skipped=0, cancelled=False)
            ).to_json_line()
        ),
        "proposal_some": json.loads(
            ProgressEvent.proposal(
                2, {"x": 10, "y": 20, "w": 300, "h": 400}, 0.87, False
            ).to_json_line()
        ),
        "proposal_none": json.loads(
            ProgressEvent.proposal(3, None, 0.0, False).to_json_line()
        ),
        "result_abs": json.loads(
            ProgressEvent.result(
                1, Path("/var/export/match_001.mp4"), 12345, "h264_nvenc"
            ).to_json_line()
        ),
    }

    return {
        "schema_version": 1,
        "domain": "export_core_3_4a",
        "nvenc_probe": nvenc_out,
        "encoder_meta": encoder_meta,
        "select_h264_encoder": select_out,
        "enumerate_h264_encoders": enum_out,
        "events": events,
    }
