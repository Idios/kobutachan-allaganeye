"""Layer 1 Golden Fixture generator for PR 3-1a foundation modules."""

from __future__ import annotations

import json
import tempfile
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.config import SUPPORTED_EXTENSIONS, SplitConfig
from allaganeye.exceptions import (
    STDERR_TAIL_BYTES,
    AllaganEyeError,
    ConfigValidationError,
    DetectionError,
    InputFileError,
    IntegrityError,
    MetadataConflictError,
    VideoProcessingError,
)
from allaganeye.export.paths import _utf16_units, path_error_note, strip_extended_prefix
from allaganeye.integrity import check as integrity_check


class _SyntheticOsError(OSError):
    def __init__(self, e: int | None = None, w: int | None = None) -> None:
        super().__init__("synthetic")
        self.errno = e
        self.winerror = w


def _eval_cfg(name: str, overrides: dict[str, Any]) -> dict[str, Any]:
    try:
        SplitConfig(**overrides)
        return {"name": name, "overrides": overrides, "valid": True, "exit_code": 0}
    except ConfigValidationError as exc:
        return {
            "name": name,
            "overrides": overrides,
            "valid": False,
            "exit_code": exc.exit_code,
            "error_message": str(exc),
        }


def _eval_integrity(
    root: Path,
    name: str,
    raw: bytes,
    files: dict[str, bytes],
    needle: str | None = None,
) -> dict[str, Any]:
    d = root / name
    d.mkdir()
    for rel, content in files.items():
        (d / rel).write_bytes(content)
    m = d / "integrity-manifest.json"
    m.write_bytes(raw)
    try:
        integrity_check(m, install_dir=d)
        return {"name": name, "ok": True, "exit_code": 0}
    except IntegrityError as exc:
        if needle is not None:
            return {
                "name": name,
                "ok": False,
                "exit_code": exc.exit_code,
                "error_contains": needle,
            }
        return {"name": name, "ok": False, "exit_code": exc.exit_code, **exc.context}


def _enc(files: list[dict[str, Any]] | None) -> bytes:
    body: dict[str, Any] = {"version": 1}
    if files is not None:
        body["files"] = files
    return json.dumps(body).encode("utf-8")


def generate_foundation_3_1a() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-1a."""
    errs = (
        ("general", AllaganEyeError),
        ("input_file", InputFileError),
        ("video_processing", VideoProcessingError),
        ("detection", DetectionError),
        ("config_validation", ConfigValidationError),
        ("metadata_conflict", MetadataConflictError),
        ("integrity", IntegrityError),
    )
    vs = [
        ("empty", "boom", {}),
        (
            "single_line",
            "ffmpeg failed",
            {"command": "ffmpeg -i x.mp4", "return_code": "1"},
        ),
        ("multi_line", "x", {"stderr_tail": "line1\nline2\nline3"}),
    ]
    cfg = SplitConfig()
    keys = "output_dir sample_interval blackout_threshold min_match_duration min_blackout_duration dry_run use_gpu gpu_vendor workers no_cache vtuber masked keep_trailing".split()
    defaults = {
        k: str(v) if isinstance((v := getattr(cfg, k)), Path) else v for k in keys
    }
    cfgs = [
        ("defaults", {}),
        ("threshold_0", {"blackout_threshold": 0.0}),
        ("threshold_255", {"blackout_threshold": 255.0}),
        ("blackout_dur_0", {"min_blackout_duration": 0.0}),
        ("workers_4", {"workers": 4}),
        ("vendor_nvidia", {"gpu_vendor": "nvidia"}),
        ("sample_interval_0", {"sample_interval": 0.0}),
        ("sample_interval_neg", {"sample_interval": -1.0}),
        ("threshold_neg", {"blackout_threshold": -1.0}),
        ("threshold_256", {"blackout_threshold": 256.0}),
        ("match_dur_0", {"min_match_duration": 0.0}),
        ("match_dur_neg", {"min_match_duration": -100.0}),
        ("blackout_dur_neg", {"min_blackout_duration": -1.0}),
        ("workers_0", {"workers": 0}),
        ("workers_neg", {"workers": -1}),
        ("vendor_bad", {"gpu_vendor": "bogus"}),
    ]
    notes = [
        ("errno_36", "/videos/x", 36, None),
        ("winerror_206", r"C:\x", None, 206),
        ("winerror_123_short_posix_eval", r"C:\short", None, 123),
        ("errno_13_other", "/videos/x", 13, None),
    ]
    with patch("allaganeye.export.paths.os.name", "posix"):
        note_cases = [
            {
                "name": n,
                "path": p,
                "errno": e,
                "winerror": w,
                "expected": path_error_note(Path(p), _SyntheticOsError(e, w)),
            }
            for n, p, e, w in notes
        ]
    i_rows = [
        (
            "happy_path",
            _enc([{"path": "a.bin", "size": 100}]),
            {"a.bin": b"x" * 100},
            None,
        ),
        (
            "within_tolerance",
            _enc([{"path": "b.bin", "size": 100, "tolerance_bytes": 10}]),
            {"b.bin": b"x" * 105},
            None,
        ),
        ("missing_file", _enc([{"path": "absent.bin", "size": 10}]), {}, None),
        (
            "size_mismatch",
            _enc([{"path": "tiny.bin", "size": 100, "tolerance_bytes": 0}]),
            {"tiny.bin": b"x" * 50},
            None,
        ),
        ("missing_files_key", _enc(None), {}, "files"),
        ("bom_rejected", b"\xef\xbb\xbf" + _enc([]), {}, "invalid JSON"),
    ]
    with tempfile.TemporaryDirectory() as tmp:
        ic = [_eval_integrity(Path(tmp), *r) for r in i_rows]
    strips = [
        r"\\?\C:\videos\match.mp4",
        r"\\?\UNC\server\share\videos\match.mp4",
        r"C:\plain\match.mp4",
        "/videos/plain/match.mp4",
    ]
    return {
        "schema_version": 1,
        "domain": "foundation_3_1a",
        "errors": {
            "stderr_tail_bytes": STDERR_TAIL_BYTES,
            "exit_codes": {n: c.exit_code for n, c in errs},
            "verbose_cases": [
                {
                    "name": n,
                    "message": m,
                    "context": c,
                    "expected": VideoProcessingError(m, context=c).verbose_detail(),
                }
                for n, m, c in vs
            ],
        },
        "config": {
            "supported_extensions": sorted(SUPPORTED_EXTENSIONS),
            "defaults": defaults,
            "cases": [_eval_cfg(n, o) for n, o in cfgs],
        },
        "paths": {
            "strip_extended_prefix_cases": [
                {"input": s, "expected": str(strip_extended_prefix(Path(s)))}
                for s in strips
            ],
            "utf16_units_cases": [
                {"input": s, "expected": _utf16_units(s)}
                for s in ("abc", "日本語パス", "a🎮b🎬c")
            ],
            "path_error_note_cases": note_cases,
        },
        "integrity": {"cases": ic},
    }
