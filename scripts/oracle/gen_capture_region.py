"""Layer 1 Golden Fixture generator for PR 3-3a (`video::capture_region`).

Generates deterministic golden outputs from Python `allaganeye/video/capture_region.py`
for S1 variance, S3 blackout-overlap, maximal_ones_rectangle, detect_mask_free_region,
position-independent/at-anchor scorebar localization, and dominant-cluster consensus.
"""

from __future__ import annotations

from typing import Any

import cv2
import numpy as np

from allaganeye.video.capture_region import (
    ScorebarLocalization,
    _emblem_and_margin,
    _maximal_ones_rectangle,
    _scorebar_saturated_runs,
    consensus_scorebar_localization,
    detect_mask_free_region,
    detect_region_blackout_overlap,
    detect_region_variance,
    detect_scorebar_band_region,
    localize_scorebar,
    localize_scorebar_at_anchor,
)
from allaganeye.video.detector import (
    _EMBLEM_RELATIVE_POSITIONS,
    _SCOREBAR_V2_PROBE_HEIGHT,
    _SCOREBAR_V2_PROBE_WIDTH,
)
from allaganeye.video.probe_state import PresenceState


def _loc_dict(loc: ScorebarLocalization | None) -> dict[str, Any] | None:
    if loc is None:
        return None
    return {
        "x_left": loc.x_left,
        "x_right": loc.x_right,
        "y_top": loc.y_top,
        "y_bottom": loc.y_bottom,
        "confidence": round(loc.confidence, 12),
    }


def _synth_hires_scorebar(
    y_top: int,
    x_left: int,
    x_right: int,
    *,
    stripe_rgb: tuple[int, int, int] = (200, 30, 30),
) -> np.ndarray:
    w, h = _SCOREBAR_V2_PROBE_WIDTH, _SCOREBAR_V2_PROBE_HEIGHT
    frame = np.full((h, w, 3), 40, dtype=np.uint8)
    _draw_bar(frame, y_top, x_left, x_right, (50, 50, 200), stripe_rgb)
    return frame


def _draw_bar(
    frame: np.ndarray,
    y_top: int,
    x_left: int,
    x_right: int,
    bar_rgb: tuple[int, int, int],
    stripe_rgb: tuple[int, int, int],
) -> None:
    frame[y_top : y_top + 45, x_left : x_right + 1] = bar_rgb
    bar_w = x_right - x_left
    for _name, cx_rel, hw_rel, ey1, ey2 in _EMBLEM_RELATIVE_POSITIONS:
        cx = int(x_left + cx_rel * bar_w)
        hw = max(2, int(hw_rel * bar_w))
        reg = frame[y_top + ey1 : y_top + ey2, cx - hw : cx + hw]
        for col in range(reg.shape[1]):
            reg[:, col] = stripe_rgb if (col // 2) % 2 == 0 else (0, 0, 0)


def generate_capture_region_3_3a() -> dict[str, Any]:
    # 1. Variance & blackout-overlap & mask-free on compact 60x100 grayscale frames
    h, w = 60, 100
    f0 = np.full((h, w), 100, dtype=np.uint8)
    f1 = np.full((h, w), 100, dtype=np.uint8)
    f0[10:40, 20:70] = 200
    f1[10:40, 20:70] = 10
    inset_var = detect_region_variance([f0, f1]).to_dict()
    inset_ov = detect_region_blackout_overlap([f0, f1]).to_dict()

    full_bright = np.full((h, w), 180, dtype=np.uint8)
    full_dark = np.full((h, w), 5, dtype=np.uint8)
    full_var = detect_region_variance([full_bright, full_dark]).to_dict()
    full_ov = detect_region_blackout_overlap([full_bright, full_dark]).to_dict()

    # Masked frame: full game [0..60, 0..100] with bright static mask on right [0..60, 75..100]
    m0 = np.full((h, w), 160, dtype=np.uint8)
    m1 = np.full((h, w), 5, dtype=np.uint8)
    m0[:, 75:] = 220
    m1[:, 75:] = 220
    mask_free = detect_mask_free_region([m0, m1]).to_dict()

    # 2. maximal_ones_rectangle cases
    rect_cases = []
    grids = [
        ("empty", [[0, 0, 0], [0, 0, 0]]),
        ("block", [[0, 1, 1, 0], [0, 1, 1, 0], [0, 0, 0, 0]]),
        (
            "hole_splits_tall_vs_wide",
            [
                [1, 1, 1, 1, 1],
                [1, 1, 0, 1, 1],
                [1, 1, 1, 1, 1],
            ],
        ),
    ]
    for name, grid in grids:
        arr = np.array(grid, dtype=np.uint8)
        rect = _maximal_ones_rectangle(arr)
        rect_cases.append(
            {
                "name": name,
                "grid": grid,
                "expected": list(rect) if rect is not None else None,
            }
        )

    # 3. scorebar_saturated_runs + emblem_and_margin + localize_scorebar + at_anchor
    band = np.full((45, 1920, 3), 40, dtype=np.uint8)
    band[:, 0:301] = (50, 50, 200)
    band[:, 700:1301] = (50, 50, 200)
    sat_runs = [list(r) for r in _scorebar_saturated_runs(band, cv2)]

    emblem_frame = np.full((1080, 1920, 3), 40, dtype=np.uint8)
    reg = emblem_frame[2:40, 600:665]
    for col in range(reg.shape[1]):
        reg[:, col] = (200, 30, 30) if (col // 2) % 2 == 0 else (0, 0, 0)
    emblem_margin = _emblem_and_margin(emblem_frame, [("e", 600, 2, 665, 40)], cv2)

    centered = _synth_hires_scorebar(120, 500, 1400)
    off_center = _synth_hires_scorebar(180, 100, 820)
    two_bars = _synth_hires_scorebar(18, 614, 1305)
    _draw_bar(two_bars, 300, 614, 1305, (60, 60, 220), (255, 10, 10))
    anchor = ScorebarLocalization(
        x_left=614, x_right=1305, y_top=12, y_bottom=57, confidence=1.0
    )
    far_bar = _synth_hires_scorebar(500, 614, 1305)
    low_iou_bar = _synth_hires_scorebar(18, 100, 700)

    loc_cases = {
        "centered": _loc_dict(localize_scorebar(centered)),
        "off_center": _loc_dict(localize_scorebar(off_center)),
        "two_bars_full": _loc_dict(localize_scorebar(two_bars)),
        "two_bars_at_anchor": _loc_dict(localize_scorebar_at_anchor(two_bars, anchor)),
        "far_y_at_anchor": _loc_dict(localize_scorebar_at_anchor(far_bar, anchor)),
        "low_iou_at_anchor": _loc_dict(
            localize_scorebar_at_anchor(low_iou_bar, anchor)
        ),
    }

    # 4. consensus_scorebar_localization & detect_scorebar_band_region
    noise_samples: list[ScorebarLocalization | PresenceState | None] = [
        ScorebarLocalization(600, 1300, 12, 57, 0.9),
        ScorebarLocalization(610, 1310, 18, 63, 0.8),
        ScorebarLocalization(604, 1304, 15, 60, 0.85),
        ScorebarLocalization(200, 900, 540, 585, 0.95),
        PresenceState.UNKNOWN,
        None,
    ]
    idx = {"i": 0}

    def _next_noise(_t: float) -> ScorebarLocalization | PresenceState | None:
        v = noise_samples[idx["i"]]
        idx["i"] += 1
        return v

    cons_noise = consensus_scorebar_localization(
        duration=600.0,
        localize_fn=_next_noise,
        num_samples=len(noise_samples),
        min_hits=2,
    )
    idx["i"] = 0
    band_noise = detect_scorebar_band_region(
        duration=600.0,
        probe_w=1920,
        probe_h=1080,
        localize_fn=_next_noise,
        num_samples=len(noise_samples),
        min_hits=2,
    ).to_dict()

    tie_samples: list[ScorebarLocalization | None] = [
        ScorebarLocalization(500, 1200, 10, 55, 0.7),
        ScorebarLocalization(510, 1210, 20, 65, 0.9),
        ScorebarLocalization(400, 1100, 300, 345, 0.8),
        ScorebarLocalization(410, 1110, 310, 355, 0.8),
    ]
    t_idx = {"i": 0}

    def _next_tie(_t: float) -> ScorebarLocalization | None:
        v = tie_samples[t_idx["i"]]
        t_idx["i"] += 1
        return v

    cons_tie = consensus_scorebar_localization(
        duration=400.0, localize_fn=_next_tie, num_samples=4, min_hits=2
    )

    return {
        "schema_version": 1,
        "domain": "capture_region_3_3a",
        "grayscale_detectors": {
            "inset_variance": inset_var,
            "inset_overlap": inset_ov,
            "full_variance": full_var,
            "full_overlap": full_ov,
            "mask_free": mask_free,
        },
        "maximal_ones_rectangle": rect_cases,
        "scorebar_saturated_runs": sat_runs,
        "emblem_and_margin": round(emblem_margin, 12)
        if emblem_margin is not None
        else None,
        "localize": loc_cases,
        "consensus": {
            "noise_loc": _loc_dict(cons_noise),
            "noise_band": band_noise,
            "tie_loc": _loc_dict(cons_tie),
        },
    }
