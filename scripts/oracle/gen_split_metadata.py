"""Layer 1 Golden Fixture generator for PR 3-2e1b (split_matches metadata & sanitizers)."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from allaganeye.commands.split_matches import (
    _build_metadata_payload,
    _output_file_field,
    _sanitize_brightness_samples,
    _sanitize_capture_regions,
    build_brightness_samples,
)
from allaganeye.config import SplitConfig
from allaganeye.metadata_types import CaptureRegions, SystemInfo
from allaganeye.video.detector import MatchBoundary


def _b(
    start: float, end: float, typ: str = "unknown", pm: bool = False
) -> MatchBoundary:
    entry: MatchBoundary = {"start": start, "end": end, "type": typ}
    if pm:
        entry["post_match"] = True
    return entry


def generate_split_metadata_3_2e1b() -> dict[str, Any]:
    """Generate deterministic golden cases for PR 3-2e1b."""
    valid_region = {
        "x": 0.1,
        "y": 0.0,
        "w": 0.76,
        "h": 0.042,
        "confidence": 0.9,
        "source": "band",
    }
    valid_cr: CaptureRegions = {
        "coarse": {
            "x": 0.1,
            "y": 0.0,
            "w": 0.76,
            "h": 0.042,
            "confidence": 0.9,
            "source": "band",
        },
        "segments": [
            {
                "time_range": [0.0, 100.0],
                "region": {
                    "x": 0.1,
                    "y": 0.0,
                    "w": 0.76,
                    "h": 0.042,
                    "confidence": 0.9,
                    "source": "band",
                },
            }
        ],
        "fallback_reason": "consensus_miss",
    }
    bs_large = {float(i * 10): float((i * 7) % 256) + 0.1236 for i in range(1200)}
    bs_sanitize_cases: list[Any] = [
        {"interval_s": 2.5, "values": [0, 127.5, 255.0]},
        {"interval_s": 2.5, "values": [1.0], "extra": 1},
        {"interval_s": 2.5},
        {"interval_s": 0.0, "values": [1.0]},
        {"interval_s": -1.0, "values": [1.0]},
        {"interval_s": True, "values": [1.0]},
        {"interval_s": 1.0, "values": [-0.1]},
        {"interval_s": 1.0, "values": [255.1]},
        {"interval_s": 1.0, "values": "nope"},
        "not-a-dict",
    ]
    cr_sanitize_cases: list[Any] = [
        valid_cr,
        {**valid_cr, "fallback_reason": None},
        {**valid_cr, "extra": 1},
        {"coarse": valid_region, "segments": []},
        {**valid_cr, "coarse": {**valid_region, "x": -0.01}},
        {**valid_cr, "coarse": {**valid_region, "w": 1.01}},
        {**valid_cr, "coarse": {**valid_region, "y": True}},
        {**valid_cr, "coarse": {**valid_region, "source": ""}},
        {**valid_cr, "segments": [{"time_range": [1.0], "region": valid_region}]},
        {**valid_cr, "segments": [{"time_range": [-1.0, 2.0], "region": valid_region}]},
        {
            **valid_cr,
            "segments": [{"time_range": [True, 2.0], "region": valid_region}],
        },
        {**valid_cr, "fallback_reason": 123},
    ]
    cfg_full = SplitConfig(
        output_dir=Path("/oracle_work/out"),
        sample_interval=1.5,
        blackout_threshold=20.0,
        min_match_duration=120.0,
        min_blackout_duration=4.0,
        no_audio=False,
        use_gpu=True,
        workers=8,
        vtuber=True,
        masked=False,
    )
    cfg_null = SplitConfig(
        output_dir=Path("/oracle_work/out"),
        min_match_duration=60.0,
        use_gpu=None,  # type: ignore[arg-type]
        workers=None,
    )
    sys_info: SystemInfo = {
        "gpu_vendors_available": ["nvidia", "intel"],
        "gpu_vendor_used": "nvidia",
        "vendor_preference": ["nvidia", "amd", "intel"],
        "gpu": ["RTX 4090 (24564 MiB)"],
    }
    bs_sample = build_brightness_samples(
        {0.0: 10.1234, 10.0: 20.5678, 20.0: 30.0}, target_samples=512
    )
    payload_full = _build_metadata_payload(
        video_path=Path("/oracle_work/input.mp4"),
        source_duration=1800.0,
        source_fps=60.0,
        detected_at="2026-12-22T00:00:00Z",
        detection_started_at="2026-12-22T00:00:00Z",
        detection_completed_at="2026-12-22T00:00:05Z",
        effective_interval=1.5,
        config=cfg_full,
        boundaries=[_b(0.0, 400.0, "fl_match"), _b(900.0, 1200.5, "other")],
        post_match_boundaries=[_b(1500.0, 1800.0, "unknown", pm=True)],
        output_files=[
            Path("/oracle_work/out/match_001.mp4"),
            Path("/oracle_work/out/match_002.mp4"),
        ],
        gaps=[{"start": 400.0, "end": 900.0, "duration": 500.0}],
        system_info=sys_info,
        brightness_samples=bs_sample,
        masked_fallback_used=True,
        warnings=[{"code": "indicators_failed", "severity": "warn"}],
        capture_regions=valid_cr,
    )
    payload_null = _build_metadata_payload(
        video_path=Path("/oracle_work/raw.mp4"),
        source_duration=600.0,
        source_fps=30.0,
        detected_at="2026-12-22T00:00:00Z",
        detection_started_at="2026-12-22T00:00:00Z",
        detection_completed_at="2026-12-22T00:00:01Z",
        effective_interval=1.0,
        config=cfg_null,
        boundaries=[_b(0.0, 600.0, "unknown")],
        output_files=[Path("match_001.mp4")],
        gaps=[],
        system_info=sys_info,
    )
    out_cases = [
        ("/oracle_work/out/match_001.mp4", "/oracle_work/out"),
        ("out/match_001.mp4", "out"),
        ("./out/match_001.mp4", "./out"),
        ("match_001.mp4", "out"),
        ("/oracle_work/elsewhere/match_001.mp4", "/oracle_work/out"),
    ]
    return {
        "schema_version": 1,
        "domain": "split_metadata_3_2e1b",
        "build_brightness_samples": [
            {
                "raw": [],
                "target": 512,
                "expected": build_brightness_samples({}, target_samples=512),
            },
            {
                "raw": [[0.0, 42.1235]],
                "target": 512,
                "expected": build_brightness_samples(
                    {0.0: 42.1235}, target_samples=512
                ),
            },
            {
                "raw": [[5.0, 99.9999]],
                "target": 512,
                "expected": build_brightness_samples(
                    {5.0: 99.9999}, target_samples=512
                ),
            },
            {
                "raw": [[t, v] for t, v in sorted(bs_large.items())],
                "target": 512,
                "expected": build_brightness_samples(bs_large, target_samples=512),
            },
            {
                "raw": [[t, v] for t, v in sorted(bs_large.items())[:25]],
                "target": 10,
                "expected": build_brightness_samples(
                    dict(sorted(bs_large.items())[:25]), target_samples=10
                ),
            },
        ],
        "sanitize_brightness_samples": [
            {"input": c, "valid": _sanitize_brightness_samples(c) is not None}
            for c in bs_sanitize_cases
        ],
        "sanitize_capture_regions": [
            {"input": c, "valid": _sanitize_capture_regions(c) is not None}
            for c in cr_sanitize_cases
        ],
        "output_file_field": [
            {
                "path": p,
                "output_dir": o,
                "expected": _output_file_field(Path(p), Path(o)),
            }
            for p, o in out_cases
        ],
        "metadata_payload_full": payload_full,
        "metadata_payload_null": payload_null,
    }
