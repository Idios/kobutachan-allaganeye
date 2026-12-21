"""Layer 1 Golden Fixture generator for PR 3-2a2 (pure scorebar evaluation)."""

from __future__ import annotations

from typing import Any

import cv2
import numpy as np

from allaganeye.video.capture_region import CaptureRegion
from allaganeye.video.detector import (
    _EMBLEM_POSITIONS,
    _EMBLEM_RELATIVE_POSITIONS,
    _SCOREBAR_V2_PROBE_HEIGHT,
    _SCOREBAR_V2_PROBE_WIDTH,
    _emblem_metrics,
    _find_scorebar_horizontal_range,
    _has_scorebar,
    _has_scorebar_v2,
    _scaled_height,
)
from allaganeye.video.probe_state import PresenceState
from allaganeye.video.scorebar import (
    _band_mad_min,
    _is_static_from_frames,
    _majority_presence,
    _majority_scorebar,
)

_BK = [0, 0, 0]
_RED = [220, 40, 40]


def _render_recipe(recipe: dict[str, Any]) -> np.ndarray:
    h, w = recipe["h"], recipe["w"]
    frame = np.empty((h, w, 3), dtype=np.uint8)
    frame[:, :] = recipe["bg"]
    for rect in recipe["rects"]:
        x1, y1, x2, y2 = rect["x1"], rect["y1"], rect["x2"], rect["y2"]
        kind = rect["kind"]
        if kind == "fill":
            frame[y1:y2, x1:x2] = rect["rgb"]
        elif kind == "checker":
            cell = rect["cell"]
            yy, xx = np.ogrid[y1:y2, x1:x2]
            mask = ((xx // cell) + (yy // cell)) % 2 == 0
            patch = np.empty((y2 - y1, x2 - x1, 3), dtype=np.uint8)
            patch[mask] = rect["a"]
            patch[~mask] = rect["b"]
            frame[y1:y2, x1:x2] = patch
        elif kind == "hgrad":
            dx = np.arange(x2 - x1, dtype=np.int32)[:, None]
            start = np.array(rect["start"], dtype=np.int32)
            step = np.array(rect["step"], dtype=np.int32)
            frame[y1:y2, x1:x2] = np.clip(start + dx * step, 0, 255).astype(np.uint8)[
                None, :, :
            ]
        else:
            raise ValueError(f"unknown rect kind: {kind}")
    return frame


def _recipe(h: int, w: int, bg: list[int], *rects: dict[str, Any]) -> dict[str, Any]:
    return {"h": h, "w": w, "bg": bg, "rects": list(rects)}


def _fill(x1: int, y1: int, x2: int, y2: int, rgb: list[int]) -> dict[str, Any]:
    return {"kind": "fill", "x1": x1, "y1": y1, "x2": x2, "y2": y2, "rgb": rgb}


def _checker(
    x1: int, y1: int, x2: int, y2: int, a: list[int], b: list[int], cell: int = 2
) -> dict[str, Any]:
    return {
        "kind": "checker",
        "x1": x1,
        "y1": y1,
        "x2": x2,
        "y2": y2,
        "a": a,
        "b": b,
        "cell": cell,
    }


def _v1_cases() -> list[dict[str, Any]]:
    hgrad = {
        "kind": "hgrad",
        "x1": 112,
        "y1": 0,
        "x2": 208,
        "y2": 7,
        "start": [30, 125, 30],
        "step": [1, -1, 1],
    }
    specs = [
        (
            "pass_3gc",
            _recipe(
                180,
                320,
                _BK,
                _fill(112, 0, 144, 7, [200, 30, 30]),
                _fill(144, 0, 176, 7, [30, 200, 30]),
                _fill(176, 0, 208, 7, [30, 30, 200]),
            ),
        ),
        ("too_dark", _recipe(180, 320, [10, 10, 10])),
        ("too_bright", _recipe(180, 320, [200, 200, 200])),
        ("flat_lobby", _recipe(180, 320, [80, 80, 80])),
        (
            "single_channel_a1_fail",
            _recipe(
                180,
                320,
                [60, 60, 60],
                _fill(112, 0, 144, 7, [120, 60, 60]),
                _fill(176, 0, 208, 7, [0, 60, 60]),
            ),
        ),
        ("smooth_gradient_a2_fail", _recipe(180, 320, _BK, hgrad)),
    ]
    cases: list[dict[str, Any]] = [
        {
            "name": "none_input",
            "height": 180,
            "recipe": None,
            "expected": _has_scorebar(None, 180),
        }
    ]
    for name, rec in specs:
        raw = _render_recipe(rec).tobytes()
        cases.append(
            {
                "name": name,
                "height": 180,
                "recipe": rec,
                "expected": _has_scorebar(raw, 180),
            }
        )
    return cases


def _v2_cases() -> list[dict[str, Any]]:
    abs_emblems = [
        _checker(x1, y1, x2, y2, [255, 20, 20], [20, 20, 20])
        for _, x1, y1, x2, y2 in _EMBLEM_POSITIONS
    ]
    xl, bw = 650, 620
    rel_emblems = [
        _checker(
            int(xl + cx * bw - hw * bw),
            y1,
            int(xl + cx * bw + hw * bw),
            y2,
            [255, 20, 20],
            [20, 20, 20],
        )
        for _, cx, hw, y1, y2 in _EMBLEM_RELATIVE_POSITIONS
    ]
    specs = [
        ("dark_empty", _recipe(1080, 1920, _BK)),
        ("absolute_emblems_pass", _recipe(1080, 1920, _BK, *abs_emblems)),
        ("absolute_missing_one", _recipe(1080, 1920, _BK, *abs_emblems[:2])),
        (
            "dynamic_dvr_rescue",
            _recipe(1080, 1920, _BK, _fill(xl, 0, xl + bw + 1, 45, _RED), *rel_emblems),
        ),
        ("off_center_right", _recipe(1080, 1920, _BK, _fill(1400, 0, 1920, 45, _RED))),
        ("narrow_center", _recipe(1080, 1920, _BK, _fill(760, 0, 1160, 45, _RED))),
        ("over_wide_center", _recipe(1080, 1920, _BK, _fill(60, 0, 1860, 45, _RED))),
        (
            "gap_bridged_center",
            _recipe(
                1080,
                1920,
                _BK,
                _fill(600, 0, 931, 45, _RED),
                _fill(991, 0, 1301, 45, _RED),
            ),
        ),
        (
            "gap_unbridged",
            _recipe(
                1080,
                1920,
                _BK,
                _fill(600, 0, 911, 45, _RED),
                _fill(1001, 0, 1301, 45, _RED),
            ),
        ),
    ]
    cases: list[dict[str, Any]] = [
        {
            "name": "none_input",
            "recipe": None,
            "span": None,
            "v2": _has_scorebar_v2(None),
        }
    ]
    for name, rec in specs:
        raw = _render_recipe(rec).tobytes()
        assert len(raw) == _SCOREBAR_V2_PROBE_WIDTH * _SCOREBAR_V2_PROBE_HEIGHT * 3
        span = _find_scorebar_horizontal_range(raw)
        cases.append(
            {
                "name": name,
                "recipe": rec,
                "span": list(span) if span is not None else None,
                "v2": _has_scorebar_v2(raw),
            }
        )
    return cases


def generate_scorebar_eval_3_2a2() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-2a2."""
    emblem_cases = []
    for name, rec in [
        (
            "bright_checker",
            _recipe(20, 20, _BK, _checker(0, 0, 20, 20, [255, 30, 30], [20, 20, 20])),
        ),
        (
            "few_bright_pixels",
            _recipe(20, 20, [10, 10, 10], _fill(0, 0, 5, 1, [255, 0, 0])),
        ),
    ]:
        ms, ed = _emblem_metrics(_render_recipe(rec), cv2)
        emblem_cases.append(
            {"name": name, "recipe": rec, "mean_sat": ms, "edge_density": ed}
        )

    maj_bool: list[list[bool | None]] = [
        [],
        [None, None],
        [True, False],
        [False, True, False],
        [True, True, False],
        [None, True, None, False],
        [None, False, None],
    ]
    maj_pres: list[list[PresenceState | None]] = [
        [],
        [None, PresenceState.UNKNOWN],
        [PresenceState.PRESENT, PresenceState.ABSENT],
        [
            PresenceState.PRESENT,
            PresenceState.ABSENT,
            PresenceState.ABSENT,
            PresenceState.UNKNOWN,
        ],
        [PresenceState.PRESENT, PresenceState.PRESENT, PresenceState.ABSENT, None],
    ]
    pool = [
        _render_recipe(_recipe(180, 320, [100, 100, 100])).tobytes(),
        _render_recipe(
            _recipe(180, 320, [100, 100, 100], _fill(112, 0, 208, 7, [102, 102, 102]))
        ).tobytes(),
    ]
    mad_specs = [
        ("static_identical", [0, 0], None),
        ("moving_roi", [0, 1], None),
        ("single_valid", [0, None], None),
        ("band_outside_diff", [0, 1], CaptureRegion(0.0, 0.5, 0.2, 0.2, 1.0, "band")),
        (
            "degenerate_band",
            [0, 1],
            CaptureRegion(0.0, 0.0, 0.0001, 0.0001, 1.0, "band"),
        ),
    ]
    dims = [
        (1920, 1080),
        (2560, 1440),
        (3440, 1440),
        (1920, 1200),
        (1280, 720),
        (3840, 2160),
        (1366, 768),
        (1000, 333),
    ]
    return {
        "schema_version": 1,
        "domain": "scorebar_eval_3_2a2",
        "scaled_height_cases": [
            {"w": sw, "h": sh, "expected": _scaled_height(sw, sh)} for sw, sh in dims
        ],
        "scorebar_v1_cases": _v1_cases(),
        "scorebar_v2_cases": _v2_cases(),
        "emblem_metrics_cases": emblem_cases,
        "majority_scorebar_cases": [
            {"input": x, "expected": _majority_scorebar(x)} for x in maj_bool
        ],
        "majority_presence_cases": [
            {
                "input": [s.value if s is not None else None for s in x],
                "expected": _majority_presence(x),
            }
            for x in maj_pres
        ],
        "band_mad_cases": [
            {
                "name": name,
                "frame_indices": idxs,
                "region": reg.to_dict() if reg is not None else None,
                "mad_min": _band_mad_min(
                    [pool[i] if i is not None else None for i in idxs], 180, reg
                ),
                "is_static": _is_static_from_frames(
                    [pool[i] if i is not None else None for i in idxs], 180, reg
                ),
            }
            for name, idxs, reg in mad_specs
        ],
    }
