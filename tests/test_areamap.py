"""Tests for allaganeye/video/areamap.py (Task D1, Refs #481)."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import numpy as np
import pytest


# ---------------------------------------------------------------------------
# Helper
# ---------------------------------------------------------------------------


def _det_seq(results):
    """Return a DetectFn that yields from *results* one call at a time."""
    it = iter(results)
    return lambda frames: next(it)


# ---------------------------------------------------------------------------
# Step 1 (TDD): consensus unit tests -- cv2 NOT needed (DI probe/detect)
# ---------------------------------------------------------------------------


def test_consensus_majority_and_confidence():
    from allaganeye.video.areamap import resolve_match_regions

    fake_probe = lambda v, t: b"\x00" * (1920 * 1080 * 3)  # noqa: E731
    box = (0.01, 0.02, 0.28, 0.35, 0.9)
    off = (0.50, 0.50, 0.20, 0.20, 0.5)  # IoU=0 の外れ window
    results, warns = resolve_match_regions(
        Path("v.mkv"),
        [(1, 100.0, 1100.0)],
        probe=fake_probe,
        detect=_det_seq([box, box, off]),
    )
    assert len(results) == 1
    r = results[0]
    assert r.match_index == 1 and r.region.source == "auto"
    assert r.scattered is True and abs(r.region.confidence - 2 / 3) < 1e-6
    assert warns  # 移動疑い warning


def test_all_windows_miss_drops_match():
    from allaganeye.video.areamap import resolve_match_regions

    results, warns = resolve_match_regions(
        Path("v.mkv"),
        [(1, 100.0, 1100.0)],
        probe=lambda v, t: b"\x00" * (1920 * 1080 * 3),
        detect=lambda frames: None,
    )
    assert results == [] and any("1" in w for w in warns)


def test_short_match_uses_midpoint_samples():
    from allaganeye.video.areamap import resolve_match_regions

    # end-start < 2*edge_margin でも sample が生成される (中央寄せ)
    seen: list[float] = []

    def probe(v, t):
        seen.append(t)
        return b"\x00" * (1920 * 1080 * 3)

    resolve_match_regions(
        Path("v.mkv"),
        [(1, 0.0, 90.0)],
        probe=probe,
        detect=lambda f: (0.0, 0.0, 0.3, 0.3, 0.9),
    )
    assert all(0.0 <= t <= 90.0 for t in seen) and seen


def test_consensus_no_majority_cluster():
    """windows=3 で valid=2（1 window は None）、残り 2 window が IoU<0.8 の 1-1 split。

    多数派閾値 ceil(3/2)=2 に届かず、その match は results に含まれず warning が出る。
    """
    from allaganeye.video.areamap import resolve_match_regions

    fake_probe = lambda v, t: b"\x00" * (1920 * 1080 * 3)  # noqa: E731
    box1 = (0.01, 0.02, 0.28, 0.35, 0.9)
    box2 = (0.50, 0.50, 0.20, 0.20, 0.5)  # IoU(box1, box2) = 0 (非重複)
    results, warns = resolve_match_regions(
        Path("v.mkv"),
        [(1, 100.0, 1100.0)],
        windows=3,
        probe=fake_probe,
        detect=_det_seq([box1, None, box2]),  # [valid, invalid, valid]
    )
    # valid_count = 2, best_cluster の max は 1 (box1 単独 or box2 単独)
    # majority_thresh = ceil(3/2) = 2 > 1 -> no majority -> match は skip
    assert len(results) == 0
    assert any("no majority cluster" in w for w in warns)


# ---------------------------------------------------------------------------
# Step 5: detect_areamap_seed unit tests (cv2 required)
# ---------------------------------------------------------------------------


cv2 = pytest.importorskip(
    "cv2", reason="cv2 not installed -- skipping detect_areamap_seed unit tests"
)


def _make_frames_with_overlay(
    n: int = 5,
    box_xywh: tuple[float, float, float, float] = (0.05, 0.06, 0.25, 0.25),
    seed: int = 42,
) -> list[np.ndarray]:
    """Synthesize *n* 1920x1080 RGB frames: dynamic background + static bright rect.

    Background uses alternating dark/bright stripes per-frame to guarantee
    temporal std >> A_STD_THRESH (12.0) so the static mask captures only the
    overlay region.  The overlay itself has a checkerboard for edge density.
    """
    frames = []
    bx, by, bw, bh = box_xywh
    px = int(bx * 1920)
    py = int(by * 1080)
    pw = int(bw * 1920)
    ph = int(bh * 1080)
    # Background colors that alternate strongly across frames to ensure high temporal std
    bg_colors = [
        (20, 30, 40),
        (200, 190, 180),
        (25, 35, 45),
        (195, 185, 175),
        (15, 25, 35),
    ]
    for fi in range(n):
        r, g, b = bg_colors[fi % len(bg_colors)]
        bg = np.empty((1080, 1920, 3), dtype=np.uint8)
        bg[:, :, 0] = r
        bg[:, :, 1] = g
        bg[:, :, 2] = b
        # static bright structured overlay (simulate minimap window with texture)
        overlay = np.full((ph, pw, 3), 200, dtype=np.uint8)
        # add internal texture (checkerboard) for edge density
        for iy in range(0, ph, 8):
            for ix in range(0, pw, 8):
                if (iy // 8 + ix // 8) % 2 == 0:
                    overlay[iy : iy + 8, ix : ix + 8] = 240
                else:
                    overlay[iy : iy + 8, ix : ix + 8] = 160
        bg[py : py + ph, px : px + pw] = overlay
        frames.append(bg)
    return frames


from allaganeye.video.areamap import _iou_xywh  # noqa: E402


def test_detect_areamap_seed_synthetic_iou():
    """Static bright rect overlay on random bg: detected bbox should have IoU >= 0.8."""
    from allaganeye.video.areamap import detect_areamap_seed

    box_xywh = (0.05, 0.06, 0.25, 0.25)
    frames = _make_frames_with_overlay(n=5, box_xywh=box_xywh)
    result = detect_areamap_seed(frames)
    assert result is not None, "detect_areamap_seed returned None on synthetic frames"
    rx, ry, rw, rh, score = result
    iou = _iou_xywh((rx, ry, rw, rh), box_xywh)
    assert iou >= 0.8, f"IoU={iou:.3f} < 0.8"
    assert score > 0.0


def test_detect_areamap_seed_whole_frame_guard():
    """When the static region covers the whole frame, detect_areamap_seed returns None."""
    from allaganeye.video.areamap import detect_areamap_seed

    # All frames identical (fully static) -> static mask = whole frame blob -> guard fires
    frame = np.full((1080, 1920, 3), 128, dtype=np.uint8)
    # add edge texture to satisfy edge density check (but whole-frame guard fires first)
    for i in range(0, 1920, 8):
        frame[:, i] = 200
    frames = [frame.copy() for _ in range(5)]
    result = detect_areamap_seed(frames)
    # whole-frame blob: the guard A_MAX_DIM_FRAC=0.95 should cause None
    assert result is None, f"whole-frame guard failed: got {result}"


def test_detect_areamap_seed_too_few_frames():
    """Fewer than 3 frames -> None."""
    from allaganeye.video.areamap import detect_areamap_seed

    frames = _make_frames_with_overlay(n=2)
    result = detect_areamap_seed(frames)
    assert result is None


# ---------------------------------------------------------------------------
# GT coverage guard (#997): runs in the default (non-slow) CI suite.
#
# tests/test_areamap_slow.py is entirely `slow`, so a guard placed there never
# runs in CI.  These tests import its declarations (module object only -- no
# test function is re-exported here, so nothing slow is collected twice) and
# check that every pinned GT case is either asserted by a per-case slow test
# or excluded with a recorded reason.
# ---------------------------------------------------------------------------


def _slow_module():
    import tests.test_areamap_slow as slow

    return slow


def test_areamap_gt_coverage_is_complete():
    """Every pinned GT case is asserted by a slow per-case test or excluded with a reason."""
    slow = _slow_module()
    asserted = slow._asserted_gt_cases(vars(slow))
    problems = slow._gt_coverage_problems(
        slow._load_gt(),
        expected=slow._EXPECTED_GT_CASES,
        asserted=asserted,
        excluded=slow._EXCLUDED_GT_CASES,
    )
    assert problems == []


def test_areamap_gt_asserted_cases_are_derived_from_parametrize():
    """The asserted set is read from the per-case tests' parametrize marks, not a copy.

    Compared against the role declarations (not a third literal list), so adding
    a case only touches the declarations (#997 review F3).
    """
    slow = _slow_module()
    asserted = slow._asserted_gt_cases(vars(slow))
    assert asserted == set(slow._POSITIVE_GT_CASES) | set(slow._NEGATIVE_GT_CASES)
    assert ("obs-20260209-mkv", 1106.0) in slow._EXCLUDED_GT_CASES


@pytest.mark.parametrize(
    "mark",
    [
        pytest.mark.skip(reason="x"),
        pytest.mark.skipif(True, reason="x"),
        pytest.mark.xfail(reason="x"),
    ],
)
def test_areamap_gt_asserted_cases_drop_skipped_or_xfail_params(mark):
    """A case parametrized with skip / skipif / xfail is not counted as asserted (#997 review F1)."""
    slow = _slow_module()

    @pytest.mark.parametrize(
        "video_id, t", [("vid-a", 1.0), pytest.param("vid-b", 2.0, marks=mark)]
    )
    def test_gt(video_id, t):  # pragma: no cover - never called
        pass

    assert slow._asserted_gt_cases({"test_gt": test_gt}) == {("vid-a", 1.0)}


def test_areamap_gt_asserted_cases_ignore_non_gt_parametrize():
    """Only parametrize marks over exactly (video_id, t) count as GT assertions."""
    slow = _slow_module()

    @pytest.mark.parametrize("video_id, t", [("vid-a", 1.0), pytest.param("vid-b", 2)])
    def test_gt(video_id, t):  # pragma: no cover - never called
        pass

    @pytest.mark.parametrize("t", [5.0])
    def test_other(t):  # pragma: no cover - never called
        pass

    @pytest.mark.parametrize(("video_id", "t"), [("vid-c", 3.0)])
    def helper_not_a_test(video_id, t):  # pragma: no cover - never called
        pass

    namespace = {
        "test_gt": test_gt,
        "test_other": test_other,
        "helper_not_a_test": helper_not_a_test,
    }
    assert slow._asserted_gt_cases(namespace) == {("vid-a", 1.0), ("vid-b", 2.0)}


def _toy_gt() -> dict[str, Any]:
    return {
        "videos": [
            {"id": "a", "cases": [{"t": 1.0}, {"t": 2.0}]},
            {"id": "b", "cases": [{"t": 3.0}]},
        ]
    }


_TOY_EXPECTED = {"a": (1.0, 2.0), "b": (3.0,)}


def test_gt_coverage_problems_accepts_complete_coverage():
    slow = _slow_module()
    problems = slow._gt_coverage_problems(
        _toy_gt(),
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0)},
        excluded={("b", 3.0): "no bbox to assert on"},
    )
    assert problems == []


def test_gt_coverage_problems_red_when_pinned_case_is_not_asserted():
    """Red proof (#997): pin a case, add no test and no exclusion -> the guard fails."""
    slow = _slow_module()
    gt = _toy_gt()
    gt["videos"][1]["cases"].append({"t": 4.0})
    problems = slow._gt_coverage_problems(
        gt,
        expected={"a": (1.0, 2.0), "b": (3.0, 4.0)},
        asserted={("a", 1.0), ("a", 2.0), ("b", 3.0)},
        excluded={},
    )
    assert len(problems) == 1
    assert "neither asserted nor excluded" in problems[0]
    assert "('b', 4.0)" in problems[0]


def test_gt_coverage_problems_red_when_manifest_drifts_from_pin():
    slow = _slow_module()
    gt = _toy_gt()
    gt["videos"][0]["cases"].append({"t": 9.0})
    problems = slow._gt_coverage_problems(
        gt,
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0), ("b", 3.0)},
        excluded={},
    )
    assert any("manifest" in p and "('a', 9.0)" in p for p in problems)


def test_gt_coverage_problems_red_when_manifest_duplicates_a_case():
    """A duplicated timestamp within one video is shape drift, not a no-op (#997 review F2)."""
    slow = _slow_module()
    gt = _toy_gt()
    gt["videos"][1]["cases"].append({"t": 3.0})
    problems = slow._gt_coverage_problems(
        gt,
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0), ("b", 3.0)},
        excluded={},
    )
    assert any("manifest" in p and "('b', 3.0)" in p for p in problems)


def test_gt_coverage_problems_red_when_case_is_both_asserted_and_excluded():
    slow = _slow_module()
    problems = slow._gt_coverage_problems(
        _toy_gt(),
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0), ("b", 3.0)},
        excluded={("b", 3.0): "stale exclusion"},
    )
    assert any("both asserted and excluded" in p for p in problems)


def test_gt_coverage_problems_red_when_asserting_or_excluding_unpinned_case():
    slow = _slow_module()
    problems = slow._gt_coverage_problems(
        _toy_gt(),
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0), ("b", 3.0), ("c", 7.0)},
        excluded={("a", 5.0): "typo'd timestamp"},
    )
    assert any(
        "not pinned" in p and "('a', 5.0)" in p and "('c', 7.0)" in p for p in problems
    )


@pytest.mark.parametrize("reason", ["", "   "])
def test_gt_coverage_problems_red_when_exclusion_reason_is_empty(reason):
    slow = _slow_module()
    problems = slow._gt_coverage_problems(
        _toy_gt(),
        expected=_TOY_EXPECTED,
        asserted={("a", 1.0), ("a", 2.0)},
        excluded={("b", 3.0): reason},
    )
    assert any("empty reason" in p and "('b', 3.0)" in p for p in problems)


def test_areamap_gt_case_roles_match_manifest():
    """Positive cases carry visible=true + bbox; negative cases carry visible=false."""
    slow = _slow_module()
    assert slow._gt_role_problems(slow._load_gt()) == []


def test_gt_role_problems_red_when_positive_case_has_no_bbox():
    slow = _slow_module()
    gt = {
        "videos": [
            {
                "id": vid,
                "cases": [
                    {"t": t, "visible": True, "bbox": None}
                    for (v, t) in slow._POSITIVE_GT_CASES
                    if v == vid
                ]
                + [
                    {"t": t, "visible": False, "bbox": None}
                    for (v, t) in slow._NEGATIVE_GT_CASES
                    if v == vid
                ],
            }
            for vid in slow._EXPECTED_GT_CASES
        ]
    }
    problems = slow._gt_role_problems(gt)
    assert len(problems) == len(slow._POSITIVE_GT_CASES)


def _role_gt(slow, *, positive_visible=True, negative_visible=False, drop=()):
    return {
        "videos": [
            {
                "id": vid,
                "cases": [
                    {"t": t, "visible": positive_visible, "bbox": [0.0, 0.0, 0.1, 0.1]}
                    for (v, t) in slow._POSITIVE_GT_CASES
                    if v == vid and (v, t) not in drop
                ]
                + [
                    {"t": t, "visible": negative_visible, "bbox": None}
                    for (v, t) in slow._NEGATIVE_GT_CASES
                    if v == vid and (v, t) not in drop
                ],
            }
            for vid in slow._EXPECTED_GT_CASES
        ]
    }


def test_gt_role_problems_accepts_consistent_labels():
    slow = _slow_module()
    assert slow._gt_role_problems(_role_gt(slow)) == []


def test_gt_role_problems_red_when_positive_case_is_not_visible():
    slow = _slow_module()
    problems = slow._gt_role_problems(_role_gt(slow, positive_visible=False))
    assert len(problems) == len(slow._POSITIVE_GT_CASES)
    assert all(p.startswith("positive GT case") for p in problems)


def test_gt_role_problems_red_when_negative_case_is_visible():
    slow = _slow_module()
    problems = slow._gt_role_problems(_role_gt(slow, negative_visible=True))
    assert len(problems) == len(slow._NEGATIVE_GT_CASES)
    assert all(p.startswith("negative GT case") for p in problems)


def test_gt_role_problems_red_when_declared_case_is_missing_from_manifest():
    slow = _slow_module()
    pos, neg = slow._POSITIVE_GT_CASES[0], slow._NEGATIVE_GT_CASES[0]
    problems = slow._gt_role_problems(_role_gt(slow, drop=(pos, neg)))
    assert any(str(pos) in p and p.endswith(": None") for p in problems)
    assert any(str(neg) in p and p.endswith(": None") for p in problems)
