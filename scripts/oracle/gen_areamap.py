"""Layer 1 Golden Fixture generator for PR 3-3b1 (`image_ops` morph/Canny and `video::areamap`)."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import cv2
import numpy as np

from allaganeye.video.areamap import (
    _iou_xywh,
    _seed_score,
    detect_areamap_seed,
    resolve_match_regions,
)


def _make_areamap_frames(
    box_xywh: tuple[float, float, float, float],
    *,
    h: int = 180,
    w: int = 320,
    n: int = 5,
    extra_ui_box: tuple[float, float, float, float] | None = None,
) -> list[np.ndarray]:
    bx, by, bw, bh = box_xywh
    px, py, pw, ph = int(bx * w), int(by * h), int(bw * w), int(bh * h)
    bg_colors = [
        (20, 30, 40),
        (200, 190, 180),
        (25, 35, 45),
        (195, 185, 175),
        (15, 25, 35),
    ]
    frames: list[np.ndarray] = []
    for fi in range(n):
        r, g, b = bg_colors[fi % len(bg_colors)]
        img = np.empty((h, w, 3), dtype=np.uint8)
        img[:, :, 0] = r
        img[:, :, 1] = g
        img[:, :, 2] = b
        overlay = np.full((ph, pw, 3), 130, dtype=np.uint8)
        for iy in range(0, ph, 6):
            for ix in range(0, pw, 6):
                val = 155 if (iy // 6 + ix // 6) % 2 == 0 else 105
                overlay[iy : iy + 6, ix : ix + 6] = val
        img[py : py + ph, px : px + pw] = overlay
        if extra_ui_box is not None:
            ux, uy, uw, uh = extra_ui_box
            upx, upy, upw, uph = int(ux * w), int(uy * h), int(uw * w), int(uh * h)
            ui = np.zeros((uph, upw, 3), dtype=np.uint8)
            for iy in range(0, uph, 4):
                for ix in range(0, upw, 4):
                    ui[iy : iy + 4, ix : ix + 4] = (
                        240 if (iy // 4 + ix // 4) % 2 == 0 else 10
                    )
            img[upy : upy + uph, upx : upx + upw] = ui
        frames.append(img)
    return frames


def generate_areamap_3_3b1() -> dict[str, Any]:
    mh, mw = 24, 32
    mask = np.zeros((mh, mw), dtype=np.uint8)
    mask[4:18, 6:22] = 1
    mask[10:12, 12:14] = 0
    mask[1:3, 1:3] = 1
    kernel = np.ones((9, 9), np.uint8)
    closed = cv2.morphologyEx(mask, cv2.MORPH_CLOSE, kernel)
    opened = cv2.morphologyEx(closed, cv2.MORPH_OPEN, kernel)

    gray = np.zeros((24, 32), dtype=np.uint8)
    for y in range(24):
        for x in range(32):
            if 6 <= x <= 24 and 4 <= y <= 18:
                gray[y, x] = 200 if ((x + y) % 5 != 0) else 40
            else:
                gray[y, x] = (x * 3 + y * 5) % 60
    canny = cv2.Canny(gray, 50, 150)

    seed_scores = [
        {"mean": m, "std": s, "score": round(_seed_score(m, s), 12)}
        for m, s in [
            (130.0, 35.0),
            (80.0, 35.0),
            (200.0, 35.0),
            (130.0, 65.0),
            (50.0, 80.0),
        ]
    ]
    single_overlay = _make_areamap_frames((0.05, 0.06, 0.25, 0.25))
    two_overlays = _make_areamap_frames(
        (0.05, 0.06, 0.25, 0.25), extra_ui_box=(0.60, 0.45, 0.30, 0.35)
    )
    det_single = detect_areamap_seed(single_overlay)
    det_two = detect_areamap_seed(two_overlays)

    box = (0.01, 0.02, 0.28, 0.35, 0.9)
    off = (0.50, 0.50, 0.20, 0.20, 0.5)
    seq = iter([box, box, off])
    res_maj, warns_maj = resolve_match_regions(
        Path("v.mkv"),
        [(1, 100.0, 1100.0)],
        probe=lambda _v, _t: b"\x00" * (1920 * 1080 * 3),
        detect=lambda _frames: next(seq),
    )

    return {
        "schema_version": 1,
        "domain": "areamap_3_3b1",
        "image_ops": {
            "morph_closed_ones": int(closed.sum()),
            "morph_opened_ones": int(opened.sum()),
            "morph_opened_rows": opened.tolist(),
            "canny_edge_count": int((canny > 0).sum()),
            "canny_rows": canny.tolist(),
        },
        "areamap": {
            "seed_scores": seed_scores,
            "iou_partial": round(
                _iou_xywh((0.0, 0.0, 0.4, 0.4), (0.2, 0.2, 0.4, 0.4)), 12
            ),
            "det_single": [round(v, 12) for v in det_single]
            if det_single is not None
            else None,
            "det_two": [round(v, 12) for v in det_two] if det_two is not None else None,
            "consensus_maj": {
                "region": res_maj[0].region.to_dict(),
                "scattered": res_maj[0].scattered,
                "warnings": warns_maj,
            },
        },
    }
