"""Layer 1 Oracle generator for PR 3-5d1 (`indicators::layout` + `image_ops` + bundled templates)."""

from __future__ import annotations

import hashlib
from typing import Any

import cv2
import numpy as np

from allaganeye.video.indicators import (
    IndicatorEvent,
    IndicatorLayout,
    band_crop_rect,
    event_to_payload,
    group_detections,
    layout_from_bar_region,
    layout_to_payload,
)
from allaganeye.video.refs import load_templates


def generate_indicators_layout_ops_3_5d1() -> dict[str, Any]:
    """Capture golden outputs from `indicators` layout/events + OpenCV ops."""
    tpls = load_templates()
    templates_meta = {
        k: {
            "height": int(arr.shape[0]),
            "sha256": hashlib.sha256(arr.tobytes()).hexdigest(),
            "width": int(arr.shape[1]),
        }
        for k, arr in tpls.items()
    }

    band_cases = []
    for scale, x, y, fw, fh in [
        (1.0, 618.0, 614.0, 1920, 1080),
        (0.8, 621.0, 289.0, 1920, 1080),
        (2.0, 1236.0, 1228.0, 3840, 2160),
    ]:
        lay = IndicatorLayout(scale=scale, x=x, y=y, support=5, confidence=0.88)
        b = lay.text_band()
        band_cases.append(
            {
                "band": {"x0": b.x0, "x1": b.x1, "y0": b.y0, "y1": b.y1},
                "crop": list(band_crop_rect(lay, frame_width=fw, frame_height=fh)),
                "frame": [fw, fh],
                "layout": {"scale": scale, "x": x, "y": y},
                "payload": layout_to_payload(lay, frame_width=fw, frame_height=fh),
            }
        )

    bar_cases = []
    for rx, ry, rw, rh in [
        (626.0, 618.0, 153.0, 13.0),
        (621.0 + 8.0 * 0.8, 289.0 + 4.0 * 0.8, 153.0 * 0.8, 13.0 * 0.8),
    ]:
        lay = layout_from_bar_region(rx, ry, rw, rh)
        bar_cases.append(
            {
                "expected": {
                    "scale": lay.scale,
                    "source": lay.source,
                    "x": lay.x,
                    "y": lay.y,
                },
                "region": [rx, ry, rw, rh],
            }
        )

    event_payloads = [
        event_to_payload(IndicatorEvent("ko", 493.4, 494.9, 0.93, 15), match_index=1),
        event_to_payload(
            IndicatorEvent("assist", 1.2345, 2.3456, 0.12345, 3), match_index=None
        ),
    ]

    det_input = [
        (0.0, None, 0.2),
        (0.1, "assist", 0.9),
        (0.2, "assist", 0.95),
        (0.3, "assist", 0.8),
        (0.4, None, 0.3),
        (0.6, "ko", 0.7),
        (1.0, "ko", 0.72),
        (1.1, "ko", 0.81),
        (1.2, "assist", 0.88),
        (1.3, "assist", 0.91),
    ]
    grouped = [
        {
            "end": e.end,
            "kind": e.kind,
            "samples": e.samples,
            "score": e.score,
            "start": e.start,
        }
        for e in group_detections(det_input, max_gap=0.25, min_samples=2)
    ]

    # OpenCV image_ops golden references (small deterministic arrays + bundled anchor)
    anchor = tpls["anchor"]
    blur_in = anchor[:8, :12].astype(np.float32)
    blur_out = cv2.blur(blur_in, (5, 5)).flatten().tolist()
    resize_cases = []
    for s in (0.5, 0.8, 1.0, 1.4):
        dw, dh = max(8, round(anchor.shape[1] * s)), max(8, round(anchor.shape[0] * s))
        resize_cases.append(
            {
                "dst": [dw, dh],
                "f32": [
                    round(float(v), 5)
                    for v in cv2.resize(
                        anchor.astype(np.float32),
                        (dw, dh),
                        interpolation=cv2.INTER_AREA,
                    ).flatten()
                ],
                "scale": s,
                "u8": cv2.resize(anchor, (dw, dh), interpolation=cv2.INTER_AREA)
                .flatten()
                .tolist(),
            }
        )
    rng = np.random.default_rng(42)
    img = rng.integers(0, 200, size=(32, 40), dtype=np.uint8).astype(np.float32)
    tpl = anchor[:10, :14].astype(np.float32)
    img[7:17, 11:25] = tpl
    ccorr = cv2.matchTemplate(img, tpl, cv2.TM_CCORR)
    ccoeff = cv2.matchTemplate(img, tpl, cv2.TM_CCOEFF_NORMED)

    return {
        "band_cases": band_cases,
        "bar_cases": bar_cases,
        "event_payloads": event_payloads,
        "grouped_events": grouped,
        "image_ops": {
            "blur_5x5": [round(float(v), 5) for v in blur_out],
            "ccoeff_max": round(float(np.max(ccoeff)), 5),
            "ccoeff_peak": [
                int(i) for i in np.unravel_index(int(np.argmax(ccoeff)), ccoeff.shape)
            ],
            "ccorr_peak": [
                int(i) for i in np.unravel_index(int(np.argmax(ccorr)), ccorr.shape)
            ],
            "ccorr_val_at_peak": round(float(np.max(ccorr)), 2),
            "img_u8": img.astype(np.uint8).flatten().tolist(),
            "resize_cases": resize_cases,
        },
        "templates": templates_meta,
    }
