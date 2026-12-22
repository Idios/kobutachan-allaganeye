"""Layer 1 Golden Fixture generator for PR 3-3d (`video::masked` & Layer 2 validation)."""

from __future__ import annotations

from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.video import detector
from allaganeye.video.capture_region import ScorebarLocalization
from allaganeye.video.detector import DetectionStats, MatchBoundary


def _run_validate(
    segments: list[MatchBoundary],
    *,
    duration_hint: float,
    present_ranges: list[tuple[float, float]],
    unknown_ranges: list[tuple[float, float]] | None = None,
    on_all_drop: str = "keep",
) -> dict[str, Any]:
    anchor = ScorebarLocalization(
        x_left=580, x_right=1340, y_top=0, y_bottom=44, confidence=0.9
    )
    unk = unknown_ranges or []

    def fake_probe_with_ts(_vp: Path, t: float) -> bytes | None:
        if any(lo <= t <= hi for lo, hi in unk):
            return None
        if any(lo <= t <= hi for lo, hi in present_ranges):
            return b"P"
        return b"A"

    def fake_loc_marker(
        raw: bytes | None,
        _anch: ScorebarLocalization,
        *,
        height: int,
        width: int,
    ) -> ScorebarLocalization | None:
        if raw == b"P":
            return anchor
        return None

    stats: DetectionStats = {}
    with (
        patch.object(
            detector, "_probe_frame_rgb_hires", side_effect=fake_probe_with_ts
        ),
        patch.object(
            detector, "localize_from_rgb_bytes_at_anchor", side_effect=fake_loc_marker
        ),
    ):
        out = detector._validate_match_segments(
            Path("v.mkv"),
            segments,
            anchor,
            workers=1,
            stats=stats,
            duration_hint=duration_hint,
            on_all_drop=on_all_drop,
        )
    return {"segments": out, "stats": stats}


def generate_masked_3_3d() -> dict[str, Any]:
    # 1. Timestamp planning for masked region (with and without brightness hint)
    duration = 1000.0
    even_only = [
        round(duration * (i + 1) / (detector._MASKED_REGION_SAMPLES + 1), 12)
        for i in range(detector._MASKED_REGION_SAMPLES)
    ]
    hint = {float(i * 10): float((i * 17) % 100) for i in range(60)}
    dark_ts = sorted(hint, key=lambda t: hint[t])[: detector._MASKED_REGION_DARK]
    even_ts = [
        duration * (i + 1) / (detector._MASKED_REGION_EVEN + 1)
        for i in range(detector._MASKED_REGION_EVEN)
    ]
    with_hint = [round(t, 12) for t in sorted(set(dark_ts) | set(even_ts))]

    # 2. Layer 2 validation: mixed keep/drop, edge preservation, zero-gap chain merge, all-UNKNOWN keep, on_all_drop
    mixed = _run_validate(
        [
            {
                "start": 0.0,
                "end": 400.0,
                "type": "unknown",
            },  # edge present -> keep "unknown"
            {"start": 500.0, "end": 900.0, "type": "unknown"},  # lobby absent -> drop
            {
                "start": 1000.0,
                "end": 1400.0,
                "type": "unknown",
            },  # interior present -> "fl_match"
            {
                "start": 1400.0,
                "end": 1800.0,
                "type": "unknown",
            },  # zero-gap present -> merged with 1000..1400
            {
                "start": 1800.0,
                "end": 2200.0,
                "type": "unknown",
            },  # all-UNKNOWN -> kept conservatively, NOT merged
        ],
        duration_hint=2500.0,
        present_ranges=[(0.0, 400.0), (1000.0, 1800.0)],
        unknown_ranges=[(1800.0, 2200.0)],
    )
    all_drop_keep = _run_validate(
        [{"start": 100.0, "end": 500.0, "type": "unknown"}],
        duration_hint=1000.0,
        present_ranges=[],
        on_all_drop="keep",
    )
    all_drop_empty = _run_validate(
        [{"start": 100.0, "end": 500.0, "type": "unknown"}],
        duration_hint=1000.0,
        present_ranges=[],
        on_all_drop="empty",
    )

    return {
        "schema_version": 1,
        "domain": "masked_3_3d",
        "masked_timestamps": {
            "even_only": even_only,
            "with_hint": with_hint,
        },
        "validate": {
            "mixed": mixed,
            "all_drop_keep": all_drop_keep,
            "all_drop_empty": all_drop_empty,
        },
    }
