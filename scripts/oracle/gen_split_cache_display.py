"""Layer 1 Golden Fixture generator for PR 3-2e2a (split_matches cache & display)."""

from __future__ import annotations

import contextlib
import io
import json
import tempfile
from pathlib import Path
from typing import Any

from allaganeye.commands.split_matches import (
    Gap,
    _capture_regions_from_cache_data,
    _display_cache_hit_params,
    _display_gaps,
    _display_results,
    _masked_fallback_from_cache_data,
    _print_detection_stats,
)
from allaganeye.config import SplitConfig
from allaganeye.video.detector import DetectionStats, MatchBoundary
from allaganeye.video.probe import ProbeResult


def _capture_stdout(fn: Any) -> list[str]:
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        fn()
    return buf.getvalue().splitlines()


def _capture_cache_params(raw_text: str, config: SplitConfig) -> list[str]:
    with tempfile.TemporaryDirectory() as td:
        cache_path = Path(td) / ".detection_cache.json"
        cache_path.write_text(raw_text, encoding="utf-8")
        return _capture_stdout(lambda: _display_cache_hit_params(cache_path, config))


def generate_split_cache_display_3_2e2a() -> dict[str, Any]:
    """Generate deterministic golden cases for PR 3-2e2a."""
    probe: ProbeResult = {
        "duration": 1800.5,
        "width": 1920,
        "height": 1080,
        "fps": 60.0,
        "fps_num": 60,
        "fps_den": 1,
        "codec": "h264",
        "audio_codec": "aac",
    }
    valid_band = {
        "coarse": {
            "x": 0.1,
            "y": 0.0,
            "w": 0.76,
            "h": 0.042,
            "confidence": 0.9,
            "source": "band",
        },
        "segments": [],
        "fallback_reason": None,
    }
    malformed_region = {
        "coarse": {
            "x": "oops",
            "y": 0.0,
            "w": 0.5,
            "h": 0.5,
            "confidence": 0.9,
            "source": "band",
        },
        "segments": [],
        "fallback_reason": None,
    }
    cr_cases: list[dict[str, Any]] = [
        {"capture_regions": valid_band, "params": {"vtuber": False}},
        {"capture_regions": malformed_region, "params": {"vtuber": False}},
        {"params": {"vtuber": False}, "masked_fallback_used": False},
        {"params": {"vtuber": True}, "masked_fallback_used": False},
        {"params": {"vtuber": False}, "masked_fallback_used": True},
        {
            "capture_regions": None,
            "params": {"vtuber": False},
            "masked_fallback_used": False,
        },
    ]
    b_all_fl: list[MatchBoundary] = [
        {"start": 0.0, "end": 600.0, "type": "fl_match"},
        {"start": 610.0, "end": 1200.0, "type": "fl_match"},
    ]
    b_mixed: list[MatchBoundary] = [
        {"start": 0.0, "end": 917.0, "type": "unknown"},
        {"start": 1129.0, "end": 2091.0, "type": "fl_match"},
    ]
    gaps: list[Gap] = [
        {"start": 400.0, "end": 800.0, "duration": 400.0},
        {"start": 1200.5, "end": 1700.5, "duration": 500.0},
    ]
    base_params: dict[str, Any] = {
        "sample_interval": 1.0,
        "blackout_threshold": 15.0,
        "min_match_duration": 300.0,
        "min_blackout_duration": 3.0,
        "no_audio": False,
        "vtuber": False,
        "masked": False,
        "keep_trailing": False,
        "masked_algo": 3,
        "vtuber_algo": 7,
    }
    cache_param_payloads: list[tuple[str, str]] = [
        ("obs", json.dumps({"params": base_params, "capture_regions": valid_band})),
        (
            "vtuber",
            json.dumps(
                {
                    "params": {**base_params, "vtuber": True},
                    "capture_regions": valid_band,
                }
            ),
        ),
        (
            "masked",
            json.dumps(
                {
                    "params": {**base_params, "masked": True, "keep_trailing": True},
                    "masked_fallback_used": False,
                }
            ),
        ),
        (
            "auto_fallback",
            json.dumps({"params": base_params, "masked_fallback_used": True}),
        ),
        (
            "broken_algos",
            json.dumps(
                {
                    "params": {
                        **base_params,
                        "vtuber": True,
                        "masked": True,
                        "masked_algo": "x",
                        "vtuber_algo": "x",
                    },
                    "capture_regions": malformed_region,
                }
            ),
        ),
        ("missing_params", json.dumps({})),
        ("empty_params", json.dumps({"params": {}})),
        ("non_dict_params", json.dumps({"params": []})),
        ("invalid_json", "{broken"),
    ]
    cfg = SplitConfig()
    stats_cases: list[tuple[str, DetectionStats]] = [
        ("empty", {}),
        (
            "obs_full",
            {
                "mode": "CPU",
                "pass1_samples": 100,
                "pass1_blackout_frames": 5,
                "pass1_elapsed_s": 12.0,
                "pass2_regions": 4,
                "pass2_elapsed_s": 3.0,
                "scorebar_match_boundary": 2,
                "scorebar_in_match": 1,
                "scorebar_non_fl": 1,
                "scorebar_elapsed_s": 4.0,
                "audio_promotions": 0,
                "filter_candidates": 3,
                "filter_drops": {"below_min_match_duration": 1, "other": 1},
                "filter_unknown": 1,
            },
        ),
        (
            "plural_and_promo",
            {
                "scorebar_match_boundary": 2,
                "scorebar_in_match": 0,
                "scorebar_non_fl": 0,
                "scorebar_unknown": 2,
                "audio_promotions": 1,
                "filter_candidates": 2,
                "filter_drops": {"below_min_match_duration": 0},
                "filter_unknown": 2,
            },
        ),
        (
            "whole_video_fallback",
            {"filter_candidates": 0, "filter_drops": {}},
        ),
        (
            "masked_and_vtuber",
            {
                "masked_segments_dropped": 2,
                "masked_l2_zero_gap_merges": 1,
                "vtuber_timeline_probes": 120,
                "vtuber_anchor_confidence": 0.875,
                "vtuber_gaps_tested": 6,
                "vtuber_gaps_merged": 2,
                "vtuber_merge_overridden": 1,
                "vtuber_v4_dropped": 3,
                "vtuber_low_confidence_segments": 1,
            },
        ),
    ]
    return {
        "schema_version": 1,
        "domain": "split_cache_display_3_2e2a",
        "masked_fallback_from_cache_data": [
            {"data": d, "expected": _masked_fallback_from_cache_data(d)}
            for d in [
                {},
                {"masked_fallback_used": False},
                {"masked_fallback_used": True},
            ]
        ],
        "capture_regions_from_cache_data": [
            {"data": d, "expected": _capture_regions_from_cache_data(d)}
            for d in cr_cases
        ],
        "format_results_lines": [
            {
                "boundaries": b_all_fl,
                "duration": probe["duration"],
                "name": "input.mp4",
                "cached": False,
                "lines": _capture_stdout(
                    lambda: _display_results(
                        b_all_fl, probe, Path("input.mp4"), False, cached=False
                    )
                ),
            },
            {
                "boundaries": b_mixed,
                "duration": 4000.0,
                "name": "obs.mkv",
                "cached": True,
                "lines": _capture_stdout(
                    lambda: _display_results(
                        b_mixed,
                        {**probe, "duration": 4000.0},
                        Path("obs.mkv"),
                        False,
                        cached=True,
                    )
                ),
            },
        ],
        "format_gaps_lines": {
            "gaps": gaps,
            "lines": _capture_stdout(lambda: _display_gaps(gaps)),
        },
        "format_cache_hit_params": [
            {"name": name, "raw": raw, "lines": _capture_cache_params(raw, cfg)}
            for name, raw in cache_param_payloads
        ],
        "format_detection_stats_lines": [
            {
                "name": name,
                "stats": st,
                "lines": _capture_stdout(lambda s=st: _print_detection_stats(s)),
            }
            for name, st in stats_cases
        ],
    }
