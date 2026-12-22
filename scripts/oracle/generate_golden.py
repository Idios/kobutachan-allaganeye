#!/usr/bin/env python3
"""Layer 1 Golden Fixture generator scaffold for Python-to-Rust migration.

Domain generators register into ``GENERATOR_REGISTRY`` during Phase 3 (`PR 3-1`〜`PR 3-5`).
Outputs canonical JSON (UTF-8, ``sort_keys=True``, LF, trailing newline) under
``tests/fixtures/oracle/<domain>.json``.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from scripts.oracle.gen_areamap import generate_areamap_3_3b1
from scripts.oracle.gen_capture_region import generate_capture_region_3_3a
from scripts.oracle.gen_detection import generate_detection_3_1b
from scripts.oracle.gen_detector import generate_detector_3_2d1
from scripts.oracle.gen_detector_alg import generate_detector_alg_3_2b1
from scripts.oracle.gen_export_clips import generate_export_clips_3_5a
from scripts.oracle.gen_export_core import generate_export_core_3_4a
from scripts.oracle.gen_export_ffmpeg_runner import generate_export_ffmpeg_runner_3_4b
from scripts.oracle.gen_export_pool import generate_export_pool_3_4c
from scripts.oracle.gen_foundation import generate_foundation_3_1a
from scripts.oracle.gen_gpu_detector import generate_gpu_detector_3_2c1
from scripts.oracle.gen_highlights import generate_highlights_3_5b
from scripts.oracle.gen_image_capture import generate_image_capture_3_2a1
from scripts.oracle.gen_indicators_frames_scan import (
    generate_indicators_frames_scan_3_5c,
)
from scripts.oracle.gen_indicators_layout_ops import (
    generate_indicators_layout_ops_3_5d1,
)
from scripts.oracle.gen_indicators_vision import generate_indicators_vision_3_5d2
from scripts.oracle.gen_masked import generate_masked_3_3d
from scripts.oracle.gen_presence import generate_presence_3_3b2
from scripts.oracle.gen_probe import generate_probe_3_1c1
from scripts.oracle.gen_scorebar import generate_scorebar_3_2c2
from scripts.oracle.gen_scorebar_eval import generate_scorebar_eval_3_2a2
from scripts.oracle.gen_split_cache_display import generate_split_cache_display_3_2e2a
from scripts.oracle.gen_split_helpers import generate_split_helpers_3_2e1a
from scripts.oracle.gen_split_metadata import generate_split_metadata_3_2e1b
from scripts.oracle.gen_splitter import generate_splitter_3_2b2
from scripts.oracle.gen_sysinfo import generate_sysinfo_3_1c2
from scripts.oracle.gen_vtuber_timeline import generate_vtuber_timeline_3_3c1

DEFAULT_FIXTURE_DIR = Path("tests/fixtures/oracle")

# Populated by PR 3-1〜PR 3-5 domain generators.
GENERATOR_REGISTRY: dict[str, Callable[[], dict[str, Any]]] = {
    "areamap_3_3b1": generate_areamap_3_3b1,
    "capture_region_3_3a": generate_capture_region_3_3a,
    "detection_3_1b": generate_detection_3_1b,
    "detector_3_2d1": generate_detector_3_2d1,
    "detector_alg_3_2b1": generate_detector_alg_3_2b1,
    "export_clips_3_5a": generate_export_clips_3_5a,
    "export_core_3_4a": generate_export_core_3_4a,
    "export_ffmpeg_runner_3_4b": generate_export_ffmpeg_runner_3_4b,
    "export_pool_3_4c": generate_export_pool_3_4c,
    "foundation_3_1a": generate_foundation_3_1a,
    "gpu_detector_3_2c1": generate_gpu_detector_3_2c1,
    "highlights_3_5b": generate_highlights_3_5b,
    "image_capture_3_2a1": generate_image_capture_3_2a1,
    "indicators_frames_scan_3_5c": generate_indicators_frames_scan_3_5c,
    "indicators_layout_ops_3_5d1": generate_indicators_layout_ops_3_5d1,
    "indicators_vision_3_5d2": generate_indicators_vision_3_5d2,
    "masked_3_3d": generate_masked_3_3d,
    "presence_3_3b2": generate_presence_3_3b2,
    "probe_3_1c1": generate_probe_3_1c1,
    "scorebar_3_2c2": generate_scorebar_3_2c2,
    "scorebar_eval_3_2a2": generate_scorebar_eval_3_2a2,
    "split_cache_display_3_2e2a": generate_split_cache_display_3_2e2a,
    "split_helpers_3_2e1a": generate_split_helpers_3_2e1a,
    "split_metadata_3_2e1b": generate_split_metadata_3_2e1b,
    "splitter_3_2b2": generate_splitter_3_2b2,
    "sysinfo_3_1c2": generate_sysinfo_3_1c2,
    "vtuber_timeline_3_3c1": generate_vtuber_timeline_3_3c1,
}


def render_canonical_json(payload: dict[str, Any]) -> str:
    """Serialize payload deterministically for cross-platform golden fixtures."""
    return json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n"


def write_or_check_domain(
    domain: str,
    *,
    output_dir: Path,
    check: bool = False,
    registry: dict[str, Callable[[], dict[str, Any]]] | None = None,
) -> int:
    """Generate or drift-check a single domain fixture. Returns exit code (0/1/2)."""
    reg = GENERATOR_REGISTRY if registry is None else registry
    generator = reg.get(domain)
    if generator is None:
        print(f"ERROR: unknown oracle domain: {domain!r}", file=sys.stderr)
        return 2

    target = output_dir / f"{domain}.json"
    rendered = render_canonical_json(generator())
    if check:
        if not target.is_file():
            print(f"DRIFT: missing fixture {target}", file=sys.stderr)
            return 1
        existing = target.read_text(encoding="utf-8")
        if existing != rendered:
            print(f"DRIFT: fixture out of date: {target}", file=sys.stderr)
            return 1
        print(f"OK: fixture up to date: {target}")
        return 0

    output_dir.mkdir(parents=True, exist_ok=True)
    target.write_text(rendered, encoding="utf-8", newline="\n")
    print(f"WROTE: {target}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--list", action="store_true", help="List registered oracle domains"
    )
    parser.add_argument(
        "--domain", type=str, default=None, help="Domain fixture to generate/check"
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=None,
        help="Fixture output directory (default: tests/fixtures/oracle)",
    )
    parser.add_argument(
        "--check", action="store_true", help="Fail with exit 1 on drift"
    )
    args = parser.parse_args(argv)

    if args.list:
        for name in sorted(GENERATOR_REGISTRY):
            print(name)
        return 0

    repo_root = Path(__file__).resolve().parents[2]
    output_dir = (
        args.output_dir.resolve()
        if args.output_dir is not None
        else repo_root / DEFAULT_FIXTURE_DIR
    )

    if args.domain is not None:
        return write_or_check_domain(
            args.domain, output_dir=output_dir, check=args.check
        )

    if not GENERATOR_REGISTRY:
        print("OK: no oracle domains registered yet (scaffold ready for PR 3-1)")
        return 0

    rc = 0
    for name in sorted(GENERATOR_REGISTRY):
        step_rc = write_or_check_domain(name, output_dir=output_dir, check=args.check)
        if step_rc != 0:
            rc = step_rc
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
