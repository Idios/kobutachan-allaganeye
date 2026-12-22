"""Layer 1 Oracle generator for PR 3-5d2 (`video::indicators::matcher` vision engine)."""

from __future__ import annotations

import base64
from typing import Any

import cv2
import numpy as np

from allaganeye.video.indicators import (
    _DEFAULT_SCALE_FACTORS,
    _SCAN_SCALE_FACTORS,
    _high_pass,
    _prefilter_threshold,
    calibrate_layout,
    classify_text,
    match_text,
)
from allaganeye.video.refs import load_templates


def _noise(h: int, w: int, seed: int, level: int = 60) -> np.ndarray:
    return np.random.default_rng(seed).integers(0, level, size=(h, w), dtype=np.uint8)


def _paste(frame: np.ndarray, patch: np.ndarray, x: int, y: int) -> None:
    h, w = patch.shape[:2]
    frame[y : y + h, x : x + w] = patch


def _scaled(patch: np.ndarray, scale: float) -> np.ndarray:
    return cv2.resize(
        patch,
        (max(8, round(patch.shape[1] * scale)), max(8, round(patch.shape[0] * scale))),
        interpolation=cv2.INTER_AREA,
    )


def generate_indicators_vision_3_5d2() -> dict[str, Any]:
    """Capture golden outputs from `indicators` masked-NCC matching and calibration."""
    tpls = load_templates()
    hp_in = tpls["anchor"][:12, :16]
    hp_out = _high_pass(hp_in)

    classify_cases: list[dict[str, Any]] = []
    # 1. ko in band
    p_ko = _noise(54, 252, seed=3)
    _paste(p_ko, tpls["ko"], 40, 12)
    # 2. assist in band
    p_as = _noise(54, 252, seed=4)
    _paste(p_as, tpls["assist"], 40, 12)
    # 3. dark empty band (prefilter skip)
    p_dark = _noise(54, 252, seed=7, level=30)
    # 4. unknown bright strokes (BOOSTED-like)
    p_unk = _noise(54, 252, seed=17)
    p_unk[14:24, 60:200] = 235
    p_unk[14:46, 100:112] = 235
    p_unk[14:46, 150:162] = 235
    # 5. dimmed vs noisy bright assist (brightness gate before location)
    p_gate = _noise(54, 252, seed=31)
    dimmed = (tpls["assist"].astype(np.float32) * 0.5).astype(np.uint8)
    _paste(p_gate, dimmed, 8, 4)
    rng = np.random.default_rng(31)
    noisy = np.clip(
        tpls["assist"].astype(np.int16)
        + rng.integers(-6, 7, size=tpls["assist"].shape),
        0,
        255,
    ).astype(np.uint8)
    _paste(p_gate, noisy, 60, 32)
    # 6. scaled 1.10 assist (scan rejects, default ladder accepts)
    p_far = _noise(54, 252, seed=41)
    _paste(p_far, _scaled(tpls["assist"], 1.10), 60, 32)

    for name, patch, factors in [
        ("ko_default", p_ko, _SCAN_SCALE_FACTORS),
        ("assist_default", p_as, _SCAN_SCALE_FACTORS),
        ("dark_prefilter_skip", p_dark, _SCAN_SCALE_FACTORS),
        ("unknown_strokes", p_unk, _SCAN_SCALE_FACTORS),
        ("gate_bright_over_dimmed", p_gate, (1.0,)),
        ("far_scale_scan_rejects", p_far, _SCAN_SCALE_FACTORS),
        ("far_scale_ladder_accepts", p_far, _DEFAULT_SCALE_FACTORS),
    ]:
        kind, score = classify_text(patch, scale_factors=factors)
        matches = match_text(patch, scale_factors=factors)
        classify_cases.append(
            {
                "expected_kind": kind,
                "expected_score": round(float(score), 4),
                "height": int(patch.shape[0]),
                "matches": {
                    k: {
                        "bright_fraction": round(float(m.bright_fraction), 4),
                        "scale_factor": float(m.scale_factor),
                        "score": round(float(m.score), 4),
                    }
                    for k, m in matches.items()
                },
                "name": name,
                "patch_b64": base64.b64encode(patch.tobytes()).decode("ascii"),
                "scale_factors": list(factors),
                "width": int(patch.shape[1]),
            }
        )

    # Compact calibration oracle (160x240 frames, subset of scales for small fixture size)
    cal_scales = (0.80, 0.90, 1.00, 1.10, 1.20)
    cal_frames: list[np.ndarray] = []
    for seed in range(3):
        fr = _noise(160, 240, seed=50 + seed)
        _paste(fr, tpls["anchor"], 90, 60)
        cal_frames.append(fr)
    cal_res = calibrate_layout(cal_frames, scales=cal_scales)
    assert cal_res is not None

    return {
        "calibration_case": {
            "expected": {
                "confidence": round(float(cal_res.confidence), 4),
                "scale": round(float(cal_res.scale), 4),
                "source": cal_res.source,
                "support": int(cal_res.support),
                "x": float(cal_res.x),
                "y": float(cal_res.y),
            },
            "frames_b64": [
                base64.b64encode(f.tobytes()).decode("ascii") for f in cal_frames
            ],
            "height": 160,
            "scales": list(cal_scales),
            "width": 240,
        },
        "classify_cases": classify_cases,
        "high_pass_anchor_12x16": [
            round(float(v), 4) for v in hp_out.flatten().tolist()
        ],
        "prefilter_threshold": round(float(_prefilter_threshold()), 6),
    }
