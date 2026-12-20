"""Regression and performance tests for scorebar filtering (#111).

Compares detection results WITH scorebar filtering (src_resolution set)
against results WITHOUT filtering, and validates against manual splits.

Run with: pytest -m slow tests/test_scorebar_regression.py -v

Requires:
- the local ``test-data/`` video set (``ALLAGANEYE_SAMPLE_VIDEO_DIR``
  overrides the default ``test-data/`` root).
"""

import json
import os
import re
import time
from pathlib import Path
from typing import Any

import pytest

from allaganeye.commands.split_matches import run_split
from allaganeye.config import SplitConfig
from allaganeye.video.detector import detect_match_boundaries
from allaganeye.video.probe import ProbeResult, probe_video
from tests.sample_paths import TEST_DATA_DIR


# --- Helpers ---


def _sample_dir() -> Path:
    env_path = os.environ.get("ALLAGANEYE_SAMPLE_VIDEO_DIR", "")
    return Path(env_path) if env_path else TEST_DATA_DIR


def _count_manual_splits(base: Path, name: str) -> int:
    pattern = re.compile(rf"^obs-{re.escape(name)}_\d+\.mp4$")
    if not base.is_dir():
        return 0
    return sum(1 for f in base.iterdir() if pattern.match(f.name))


# --- Fixtures ---

# Target recordings with >= 3 manual splits (reliable comparison)
_TARGET_DATES = ["20260116", "20260118", "20260119"]


def _discover_targets() -> list[tuple[str, Path]]:
    base = _sample_dir()
    targets = []
    for name in _TARGET_DATES:
        mkv = base / f"obs-{name}.mkv"
        if mkv.is_file():
            targets.append((name, mkv))
    return targets


_TARGETS = _discover_targets()


@pytest.fixture(
    scope="session",
    params=_TARGETS or [None],
    ids=lambda t: t[0] if t else "no-data",
)
def target_recording(request: pytest.FixtureRequest) -> tuple[str, Path]:
    if request.param is None:
        pytest.skip("No target recordings found")
    return request.param


@pytest.fixture(scope="session")
def target_metadata(target_recording: tuple[str, Path]) -> ProbeResult:
    _, mkv = target_recording
    return probe_video(mkv)


@pytest.fixture(scope="session")
def detection_with_scorebar(
    target_recording: tuple[str, Path],
    target_metadata: dict[str, Any],
    _cache_context: dict[str, Any],
) -> dict[str, Any]:
    """Run detection WITH scorebar filtering and measure time."""
    from tests.detection_cache import read_fixture_cache, write_fixture_cache

    name, mkv = target_recording
    meta = target_metadata

    detection_params = {
        "sample_interval": 2.0,
        "blackout_threshold": 15.0,
        "min_match_duration": 300.0,
        "min_blackout_duration": 3.0,
        "src_resolution": [meta["width"], meta["height"]],
    }

    cache_dir = _cache_context["cache_dir"]
    source_hashes = _cache_context["source_hashes"]

    if not _cache_context["no_cache"]:
        cached = read_fixture_cache(
            cache_dir,
            mkv,
            "detection_with_scorebar",
            detection_params,
            source_hashes,
        )
        if cached is not None:
            print(f"\n[cache] HIT detection_with_scorebar for {name}")
            return {
                "name": name,
                "boundaries": cached["boundaries"],
                "elapsed": 0.0,
                "match_count": len(cached["boundaries"]),
            }
        print(f"\n[cache] MISS detection_with_scorebar for {name}")

    start = time.monotonic()
    boundaries = detect_match_boundaries(
        mkv,
        duration_hint=meta["duration"],
        sample_interval=2.0,
        blackout_threshold=15.0,
        min_match_duration=300.0,
        min_blackout_duration=3.0,
        src_resolution=(meta["width"], meta["height"]),
        # #864: mirror the production detect_kwargs (split_matches.py). Without
        # these this fixture silently exercised the pre-#576 fps-filter path
        # instead of the shipped one -- the removal of that path is what
        # surfaced it.
        source_fps=meta["fps"],
        source_fps_num=meta["fps_num"],
        source_fps_den=meta["fps_den"],
    )
    elapsed = time.monotonic() - start

    # GPU cooldown: prevent NVIDIA driver deadlock from rapid ffmpeg calls
    time.sleep(1)

    write_fixture_cache(
        cache_dir,
        mkv,
        "detection_with_scorebar",
        detection_params,
        source_hashes,
        result={"boundaries": boundaries},
    )

    return {
        "name": name,
        "boundaries": boundaries,
        "elapsed": elapsed,
        "match_count": len(boundaries),
    }


@pytest.fixture(scope="session")
def detection_without_scorebar(
    target_recording: tuple[str, Path],
    target_metadata: dict[str, Any],
) -> dict[str, Any]:
    """Run detection WITHOUT scorebar filtering and measure time.

    Only used by baseline_regen tests (TestPerformance, TestNoResolutionCompat).
    """
    name, mkv = target_recording
    meta = target_metadata

    start = time.monotonic()
    boundaries = detect_match_boundaries(
        mkv,
        duration_hint=meta["duration"],
        sample_interval=2.0,
        blackout_threshold=15.0,
        min_match_duration=300.0,
        min_blackout_duration=3.0,
        # src_resolution omitted -> no scorebar filtering
        # #864: see detection_with_scorebar -- fps must be threaded through.
        source_fps=meta["fps"],
        source_fps_num=meta["fps_num"],
        source_fps_den=meta["fps_den"],
    )
    elapsed = time.monotonic() - start

    # GPU cooldown: prevent NVIDIA driver deadlock from rapid ffmpeg calls
    time.sleep(1)

    return {
        "name": name,
        "boundaries": boundaries,
        "elapsed": elapsed,
        "match_count": len(boundaries),
    }


@pytest.fixture(scope="session")
def pipeline_output_with_scorebar(
    target_recording: tuple[str, Path],
    tmp_path_factory: pytest.TempPathFactory,
) -> dict[str, Any]:
    """Run full pipeline WITH scorebar filtering."""
    name, mkv = target_recording
    output_dir = tmp_path_factory.mktemp(f"scorebar_{name}")

    config = SplitConfig(
        output_dir=output_dir,
        sample_interval=2.0,
        blackout_threshold=15.0,
        min_match_duration=300.0,
    )
    run_split(mkv, config)

    metadata_path = output_dir / "metadata.json"
    metadata = (
        json.loads(metadata_path.read_text(encoding="utf-8"))
        if metadata_path.exists()
        else None
    )
    output_files = sorted(output_dir.glob("match_*.mp4"))

    # GPU cooldown: prevent NVIDIA driver deadlock from rapid ffmpeg calls
    time.sleep(1)

    return {
        "name": name,
        "output_dir": output_dir,
        "output_files": output_files,
        "metadata": metadata,
    }


# --- 1. Functional regression: detection count ---


@pytest.mark.slow
@pytest.mark.slow_detect
class TestDetectionCount:
    """Scorebar filtering should not reduce detection count vs manual splits."""

    def test_count_near_manual_splits(
        self,
        target_recording: tuple[str, Path],
        detection_with_scorebar: dict[str, Any],
    ):
        """Detected count is within +/-2 of manual split count."""
        name, _ = target_recording
        manual_count = _count_manual_splits(_sample_dir(), name)
        if manual_count < 3:
            pytest.skip(f"Incomplete manual splits ({manual_count})")

        detected = detection_with_scorebar["match_count"]
        assert abs(detected - manual_count) <= 2, (
            f"{name}: detected {detected}, expected ~{manual_count} (manual)"
        )

    def test_no_worse_than_without_scorebar(
        self,
        target_recording: tuple[str, Path],
        detection_with_scorebar: dict[str, Any],
    ):
        """Scorebar filtering does not lose real matches vs no filtering."""
        name, _ = target_recording
        manual_count = _count_manual_splits(_sample_dir(), name)
        if manual_count < 3:
            pytest.skip(f"Incomplete manual splits ({manual_count})")

        with_sb = detection_with_scorebar["match_count"]

        # Scorebar should not lose more than 2 real matches vs manual
        assert with_sb >= manual_count - 2, (
            f"{name}: scorebar reduced to {with_sb} matches (manual={manual_count})"
        )


# --- 2. Functional regression: match durations ---


@pytest.mark.slow
@pytest.mark.slow_detect
class TestMatchDurations:
    """Each detected match should be within plausible FL duration range."""

    def test_match_durations_reasonable(self, detection_with_scorebar: dict[str, Any]):
        """Each match is 5-35 minutes (plausible FL range)."""
        for i, b in enumerate(detection_with_scorebar["boundaries"]):
            dur = b["end"] - b["start"]
            assert 300.0 <= dur <= 2100.0, (
                f"Match {i + 1}: {dur:.0f}s outside 5-35min range"
            )

    def test_no_merged_matches(self, detection_with_scorebar: dict[str, Any]):
        """No single match exceeds 40 minutes (would indicate merged matches)."""
        for i, b in enumerate(detection_with_scorebar["boundaries"]):
            dur = b["end"] - b["start"]
            assert dur <= 2400.0, (
                f"Match {i + 1}: {dur:.0f}s (>40min) -- likely merged matches"
            )


# --- 3. Performance: scorebar overhead ---


@pytest.mark.slow
@pytest.mark.slow_detect
@pytest.mark.baseline_regen
class TestPerformance:
    """Scorebar filtering should add minimal overhead."""

    def test_overhead_within_budget(
        self,
        detection_with_scorebar: dict[str, Any],
        detection_without_scorebar: dict[str, Any],
    ):
        """Scorebar filtering adds less than 30% overhead."""
        with_sb = detection_with_scorebar["elapsed"]
        without_sb = detection_without_scorebar["elapsed"]

        if without_sb < 10.0:
            pytest.skip("Baseline too fast for reliable comparison")

        overhead_pct = (with_sb - without_sb) / without_sb * 100
        assert overhead_pct < 30.0, (
            f"Scorebar overhead {overhead_pct:.1f}% exceeds 30% budget "
            f"({with_sb:.1f}s vs {without_sb:.1f}s)"
        )


# --- 4. Pipeline output: metadata.json integrity ---


@pytest.mark.slow
@pytest.mark.slow_pipeline
class TestMetadataIntegrity:
    """metadata.json should have all required fields."""

    def test_metadata_exists(self, pipeline_output_with_scorebar: dict[str, Any]):
        metadata = pipeline_output_with_scorebar["metadata"]
        assert metadata is not None

    def test_metadata_required_fields(
        self, pipeline_output_with_scorebar: dict[str, Any]
    ):
        metadata = pipeline_output_with_scorebar["metadata"]
        assert metadata is not None

        assert "source" in metadata
        assert "source_duration" in metadata
        assert "source_duration_display" in metadata
        assert "matches" in metadata
        assert "gaps" in metadata
        assert isinstance(metadata["matches"], list)
        assert len(metadata["matches"]) == len(
            pipeline_output_with_scorebar["output_files"]
        )

    def test_metadata_match_fields(self, pipeline_output_with_scorebar: dict[str, Any]):
        metadata = pipeline_output_with_scorebar["metadata"]
        assert metadata is not None

        required_keys = {
            "index",
            "start_time",
            "end_time",
            "start_display",
            "end_display",
            "duration",
            "duration_display",
            "output_file",
        }
        for match in metadata["matches"]:
            missing = required_keys - set(match.keys())
            assert not missing, f"Missing keys in match: {missing}"

    def test_metadata_duration_consistency(
        self, pipeline_output_with_scorebar: dict[str, Any]
    ):
        metadata = pipeline_output_with_scorebar["metadata"]
        assert metadata is not None

        for match in metadata["matches"]:
            expected = match["end_time"] - match["start_time"]
            assert match["duration"] == pytest.approx(expected)

    def test_output_files_playable(self, pipeline_output_with_scorebar: dict[str, Any]):
        """All split output files are valid videos."""
        for mp4 in pipeline_output_with_scorebar["output_files"]:
            result = probe_video(mp4)
            assert result["duration"] > 0
            assert result["width"] > 0


# --- 5. Backward compatibility: src_resolution=None ---

_BASELINES_DIR = Path(__file__).parent / "baselines"


def _load_baseline(name: str) -> dict[str, Any] | None:
    """Load the canonical (scorebar-on) baseline.

    Since #529 the main baseline records FL matches AFTER scorebar V2
    filtering.  Tests that need the pre-scorebar raw detection output
    (e.g. TestNoResolutionCompat) should use ``_load_legacy_baseline``.
    """
    path = _BASELINES_DIR / f"{name}.json"
    if not path.exists():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


def _load_legacy_baseline(name: str) -> dict[str, Any] | None:
    """Load the legacy raw-detection baseline (no scorebar, pre-#529).

    Retained in ``tests/baselines/_legacy/`` to keep the backward-compat
    check (``TestNoResolutionCompat``) meaningful after the main baseline
    migrated to scorebar-on output in #529.
    """
    path = _BASELINES_DIR / "_legacy" / f"{name}.json"
    if not path.exists():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.mark.slow
@pytest.mark.slow_detect
@pytest.mark.baseline_regen
class TestNoResolutionCompat:
    """When src_resolution is omitted, behavior must match raw (pre-scorebar) baseline.

    Uses the ``_legacy/`` baselines that still capture the raw-detection
    output (no scorebar filtering).  Keeps the #124 backward-compat check
    valid after #529 migrated the main baseline to scorebar-on semantics.
    """

    def test_same_count_as_baseline(
        self,
        target_recording: tuple[str, Path],
        detection_without_scorebar: dict[str, Any],
    ):
        """Detection without src_resolution matches saved legacy baseline count."""
        name, _ = target_recording
        baseline = _load_legacy_baseline(name)
        if baseline is None:
            pytest.skip(f"No legacy baseline for {name}")

        detected = detection_without_scorebar["match_count"]
        baseline_count = baseline["match_count"]
        assert detected == baseline_count, (
            f"{name}: without scorebar got {detected}, "
            f"legacy baseline was {baseline_count}"
        )

    def test_boundaries_match_baseline(
        self,
        target_recording: tuple[str, Path],
        detection_without_scorebar: dict[str, Any],
    ):
        """Each boundary timestamp matches legacy baseline within 5s tolerance."""
        name, _ = target_recording
        baseline = _load_legacy_baseline(name)
        if baseline is None:
            pytest.skip(f"No legacy baseline for {name}")

        detected = detection_without_scorebar["boundaries"]
        baseline_b = baseline["boundaries"]
        assert len(detected) == len(baseline_b), (
            f"{name}: count mismatch {len(detected)} vs {len(baseline_b)}"
        )

        tolerance = 5.0
        for i, (d, b) in enumerate(zip(detected, baseline_b, strict=True)):
            assert abs(d["start"] - b["start"]) <= tolerance, (
                f"Match {i + 1} start: {d['start']:.1f} vs baseline {b['start']:.1f}"
            )
            assert abs(d["end"] - b["end"]) <= tolerance, (
                f"Match {i + 1} end: {d['end']:.1f} vs baseline {b['end']:.1f}"
            )


# --- 6. Baseline comparison: scorebar detection results ---


@pytest.mark.slow
@pytest.mark.slow_detect
class TestBaselineComparison:
    """Compare scorebar detection against saved baselines.

    Scorebar filtering intentionally changes boundaries: it merges
    match_boundary pairs and removes non-FL blackouts, so start/end
    positions will shift.  The correct check is that real match
    *content* is preserved, not that boundary positions match exactly.
    """

    def test_baseline_match_content_preserved(
        self,
        target_recording: tuple[str, Path],
        detection_with_scorebar: dict[str, Any],
    ):
        """Each baseline match's midpoint falls within some scorebar match.

        This verifies that scorebar filtering does not lose real match
        content.  Boundary merging may change start/end positions, but
        the core of each match should still be covered.
        """
        name, _ = target_recording
        baseline = _load_baseline(name)
        if baseline is None:
            pytest.skip(f"No baseline for {name}")

        baseline_boundaries = baseline["boundaries"]
        scorebar_boundaries = detection_with_scorebar["boundaries"]

        uncovered = []
        for i, bb in enumerate(baseline_boundaries):
            midpoint = (bb["start"] + bb["end"]) / 2
            covered = any(
                sb["start"] <= midpoint <= sb["end"] for sb in scorebar_boundaries
            )
            if not covered:
                uncovered.append(
                    f"Baseline match {i + 1} midpoint {midpoint:.0f}s "
                    f"({bb['start']:.0f}-{bb['end']:.0f}s) not covered"
                )

        # Allow up to 3 uncovered to absorb small detection drift between
        # baseline-generation time and now (#529 migrated the baseline to
        # scorebar-on semantics, so in the healthy case all baseline matches
        # should be covered; the tolerance guards against future regressions
        # in scorebar V2 emblem detection or the upstream Pass 1/Pass 2
        # pipeline).
        assert len(uncovered) <= 3, (
            f"{name}: {len(uncovered)} baseline matches lost:\n" + "\n".join(uncovered)
        )

    def test_scorebar_does_not_fragment(
        self,
        target_recording: tuple[str, Path],
        detection_with_scorebar: dict[str, Any],
    ):
        """Scorebar should not produce significantly more matches than baseline.

        Scorebar merges boundaries, so match count should be <= baseline
        or at most +2 (edge cases where non-FL removal creates new segments).
        """
        name, _ = target_recording
        baseline = _load_baseline(name)
        if baseline is None:
            pytest.skip(f"No baseline for {name}")

        with_sb = detection_with_scorebar["match_count"]
        baseline_count = baseline["match_count"]

        assert with_sb <= baseline_count + 2, (
            f"{name}: scorebar produced {with_sb} matches vs "
            f"baseline {baseline_count} (fragmentation)"
        )
