"""Layer 1 Golden Fixture generator for PR 3-2a1 (image_ops, capture_region contracts)."""

from __future__ import annotations

from typing import Any

import cv2
import numpy as np

from allaganeye.video.capture_region import (
    FULL_FRAME,
    CaptureRegion,
    RegionTimeline,
    ScorebarLocalization,
    band_region_from_localization,
    iou,
    region_mean,
    top_edge_error_px,
)


def generate_image_capture_3_2a1() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2a1."""
    rng = np.random.default_rng(20260320)
    rgb = rng.integers(0, 256, size=(6, 8, 3), dtype=np.uint8)
    edge_pixels = np.array(
        [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [128, 128, 128],
            [10, 200, 50],
            [1, 2, 3],
        ],
        dtype=np.uint8,
    )
    rgb[0, :8] = edge_pixels
    bgr = cv2.cvtColor(rgb, cv2.COLOR_RGB2BGR)
    gray = cv2.cvtColor(bgr, cv2.COLOR_BGR2GRAY)
    hsv = cv2.cvtColor(bgr, cv2.COLOR_BGR2HSV)
    sobel_x = cv2.Sobel(gray, cv2.CV_64F, 1, 0, ksize=3)
    sobel_y = cv2.Sobel(gray, cv2.CV_64F, 0, 1, ksize=3)

    grad_h, grad_w = 18, 32
    grad = (
        ((np.arange(grad_h * grad_w) * 7) % 256)
        .astype(np.uint8)
        .reshape(grad_h, grad_w)
    )
    region_cases = [
        ("full", FULL_FRAME),
        ("inset", CaptureRegion(0.1, 0.2, 0.5, 0.4, 0.9, "tierA")),
        ("half_tie", CaptureRegion(0.125, 0.25, 0.25, 0.5, 0.8, "band")),
        ("tiny", CaptureRegion(0.99, 0.99, 0.001, 0.001, 0.5, "tierB")),
    ]
    clamp_inputs = [
        CaptureRegion(-0.2, 1.3, 1.5, -0.5, 0.7, "tierA"),
        CaptureRegion(0.8, 0.7, 0.5, 0.5, 1.0, "band"),
    ]
    loc = ScorebarLocalization(600, 1320, 2, 44, 0.95)
    band = band_region_from_localization(loc, probe_w=1920, probe_h=1080)
    timeline = RegionTimeline(
        coarse=band,
        segments=[((10.0, 20.0), CaptureRegion(0.2, 0.1, 0.6, 0.8, 0.88, "tierB"))],
        fallback_reason="consensus_miss",
    )
    reg_a = CaptureRegion(0.1, 0.2, 0.4, 0.5)
    reg_b = CaptureRegion(0.3, 0.3, 0.4, 0.5)

    return {
        "schema_version": 1,
        "domain": "image_capture_3_2a1",
        "image_ops": {
            "h": 6,
            "w": 8,
            "rgb": rgb.reshape(-1).tolist(),
            "gray": gray.reshape(-1).tolist(),
            "hsv_s": hsv[:, :, 1].reshape(-1).tolist(),
            "hsv_v": hsv[:, :, 2].reshape(-1).tolist(),
            "sobel_x": sobel_x.reshape(-1).tolist(),
            "sobel_y": sobel_y.reshape(-1).tolist(),
        },
        "capture_region": {
            "grad_h": grad_h,
            "grad_w": grad_w,
            "grad": grad.reshape(-1).tolist(),
            "region_means": [
                {
                    "name": name,
                    "region": reg.to_dict(),
                    "is_full": reg.is_full_frame(),
                    "expected": region_mean(grad, reg),
                }
                for name, reg in region_cases
            ],
            "clamped": [
                {"input": reg.to_dict(), "expected": reg.clamp().to_dict()}
                for reg in clamp_inputs
            ],
            "band_from_loc": {
                "loc": {
                    "x_left": loc.x_left,
                    "x_right": loc.x_right,
                    "y_top": loc.y_top,
                    "y_bottom": loc.y_bottom,
                    "confidence": loc.confidence,
                },
                "expected": band.to_dict(),
            },
            "iou": iou(reg_a, reg_b),
            "top_edge_error_px": top_edge_error_px(
                reg_a, CaptureRegion(0.3, 0.35, 0.4, 0.5), 1080
            ),
            "timeline": timeline.to_dict(),
        },
    }
