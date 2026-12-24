#!/usr/bin/env python3
"""Prepare the synthetic fixture for the headless GUI workflow E2E.

The workflow test (`scripts/e2e/gui-smoke.mjs` with `AE_E2E_WORKFLOW=1`)
drives detect -> export -> minimap crop -> clip cut through the real GUI and
CLI.  Two things make that practical without a long real recording:

* A short synthetic H.264 video.
* A pre-seeded detection cache (`.detection_cache.json`) with one match and a
  bootstrap `metadata.json` carrying a valid `indicator_layout` / `events[]`
  with two KO events. The GUI's `start_detect` then hits the cache, and
  `reuse_indicators` keeps the KO events without scanning frames (the synthetic
  video has no scorebar or indicator glyphs, so a real scan would produce
  neither).

The cache key is computed with the same helpers the CLI uses
(`_CACHE_VERSION`, `_auto_sample_interval`, `SplitConfig` defaults), so a
cache-format bump fails loudly here instead of silently re-scanning.
"""

from __future__ import annotations

import argparse
import json
import subprocess
from pathlib import Path
from typing import TypedDict

# Synced with crates/allaganeye-core/src/config.rs (DETECTION_CACHE_VERSION = 5)
# and crates/allaganeye-core/src/pipeline/cache.rs (MASKED_ALGO_VERSION / VTUBER_ALGO_VERSION).
_CACHE_VERSION = 5
_MASKED_ALGO_VERSION = 3
_VTUBER_ALGO_VERSION = 7
_DEFAULT_SAMPLE_INTERVAL = 1.0
_DEFAULT_BLACKOUT_THRESHOLD = 15.0


def _auto_sample_interval(duration: float, sample_interval: float) -> float:
    """Mirror crates/allaganeye-core/src/pipeline/helpers.rs::auto_sample_interval."""
    if sample_interval != _DEFAULT_SAMPLE_INTERVAL:
        return sample_interval
    if duration >= 14400.0:
        return 3.0
    if duration >= 7200.0:
        return 2.0
    return sample_interval


DEFAULT_DURATION = 60.0
DEFAULT_WIDTH = 320
DEFAULT_HEIGHT = 180
DEFAULT_FPS = 10

# #1255 / #1256 -- GUI workflow が実際に指定する非既定値。
# gui-smoke.mjs の詳細設定ステップと同じ値を seed し、cache hit のまま
# detection_params へ届くことを検証する。
WORKFLOW_MIN_BLACKOUT_DURATION = 0.5
WORKFLOW_MIN_MATCH_DURATION = 60.0

# Valid shape for `$defs/IndicatorLayout` / zod `IndicatorLayoutSchema`.
# Copied from a real detected metadata.json; only the shape matters for reuse.
INDICATOR_LAYOUT = {
    "anchor_x": 0.321875,
    "anchor_y": 0.5685185185185185,
    "confidence": 0.9263204832871756,
    "scale": 1,
    "source": "anchor",
    "support": 6,
}


class ProbeInfo(TypedDict):
    duration: float
    width: int
    height: int
    fps: float
    codec: str


def _generate_video(video: Path, duration: float) -> None:
    video.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        "ffmpeg",
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        f"testsrc2=size={DEFAULT_WIDTH}x{DEFAULT_HEIGHT}:rate={DEFAULT_FPS}:duration={duration}",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-g",
        str(DEFAULT_FPS),
        "-movflags",
        "+faststart",
        str(video),
    ]
    try:
        subprocess.run(cmd, check=True)
    except (OSError, subprocess.CalledProcessError) as exc:
        raise SystemExit(
            f"failed to generate workflow video with ffmpeg: {exc}"
        ) from exc


def _probe_video(video: Path) -> ProbeInfo:
    cmd = [
        "ffprobe",
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height,r_frame_rate,codec_name:format=duration",
        "-of",
        "json",
        str(video),
    ]
    try:
        raw = subprocess.run(cmd, check=True, capture_output=True, text=True).stdout
    except (OSError, subprocess.CalledProcessError) as exc:
        raise SystemExit(f"failed to probe workflow video: {exc}") from exc
    data = json.loads(raw)
    stream = data["streams"][0]
    fps_num, _, fps_den = str(stream["r_frame_rate"]).partition("/")
    fps = float(fps_num) / float(fps_den or 1)
    return {
        "duration": float(data["format"]["duration"]),
        "width": int(stream["width"]),
        "height": int(stream["height"]),
        "fps": fps,
        "codec": str(stream["codec_name"]),
    }


def _ko_events(duration: float) -> list[dict[str, object]]:
    # Two separated KO events (1/4 and 3/4 of the match) so the workflow can
    # exercise distinct highlight scenes and the top-N batch cut. The 1/2-span
    # separation exceeds the default bundle width max(gap, pre + post) = 20s
    # on the 60s synthetic fixture, and the default 10s margins stay inside the
    # single match.
    if duration >= 8.0:
        timestamps = [duration / 4.0, duration * 3.0 / 4.0]
    else:
        timestamps = [max(1.0, duration / 2.0)]
    return [
        {
            "signal_id": "ko_indicator",
            "timestamp": round(timestamp, 3),
            "end": round(min(duration, timestamp + 1.0), 3),
            "score": 0.95,
            "evidence": {"samples": 12},
            "match_index": 1,
        }
        for timestamp in timestamps
    ]


def prepare(video: Path, *, generate: bool, duration: float) -> Path:
    video = video.resolve()
    if not video.is_file():
        if not generate:
            raise SystemExit(f"video not found: {video}")
        _generate_video(video, duration)

    probe = _probe_video(video)
    output_dir = video.parent / f"{video.stem}_allaganeye"
    output_dir.mkdir(parents=True, exist_ok=True)

    stat = video.stat()
    effective_interval = _auto_sample_interval(
        float(probe["duration"]), _DEFAULT_SAMPLE_INTERVAL
    )
    cache = {
        "cache_version": _CACHE_VERSION,
        "source": str(video),
        "source_size": stat.st_size,
        "source_mtime": stat.st_mtime,
        "probe": probe,
        "params": {
            "sample_interval": effective_interval,
            "blackout_threshold": _DEFAULT_BLACKOUT_THRESHOLD,
            "min_match_duration": WORKFLOW_MIN_MATCH_DURATION,
            "min_blackout_duration": WORKFLOW_MIN_BLACKOUT_DURATION,
            "no_audio": False,
            "vtuber": False,
            "masked": False,
            "keep_trailing": False,
            "masked_algo": _MASKED_ALGO_VERSION,
            "vtuber_algo": _VTUBER_ALGO_VERSION,
        },
        "masked_fallback_used": False,
        "boundaries": [
            {
                "start": 0.0,
                "end": float(probe["duration"]),
                "type": "unknown",
            }
        ],
    }
    (output_dir / ".detection_cache.json").write_text(
        json.dumps(cache, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )

    # Bootstrap metadata for `reuse_indicators` (the CLI rewrites this file
    # with the full payload during the GUI detect step).
    metadata = {
        "schema_version": "1",
        "source": str(video),
        "indicator_layout": INDICATOR_LAYOUT,
        "indicator_status": "detected",
        "events": _ko_events(float(probe["duration"])),
    }
    (output_dir / "metadata.json").write_text(
        json.dumps(metadata, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print(
        f"[prepare-workflow] video={video} duration={probe['duration']:.1f}s "
        f"output_dir={output_dir}",
        flush=True,
    )
    return output_dir


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--video", required=True, type=Path)
    parser.add_argument(
        "--generate",
        action="store_true",
        help="generate the synthetic video with ffmpeg before preparing metadata",
    )
    parser.add_argument(
        "--duration",
        type=float,
        default=DEFAULT_DURATION,
        help=f"duration of the generated synthetic video (default: {DEFAULT_DURATION})",
    )
    args = parser.parse_args()
    if args.duration <= 0:
        parser.error("--duration must be positive")
    prepare(args.video, generate=args.generate, duration=args.duration)


if __name__ == "__main__":
    main()
