"""Layer 1 Golden Fixture generator for PR 3-4c (`export::pool`)."""

from __future__ import annotations

import math
from pathlib import Path
from typing import Any
from unittest.mock import patch

from allaganeye.export import pool as pool_module
from allaganeye.export.pool import (
    ExportMatch,
    _format_filename,
    _format_start_for_filename,
    _identity_key,
    _WIN32_RESERVED_NAMES,
)


def _fold_posix(rel_parts: list[str], is_windows: bool) -> list[str]:
    base = Path("/sandbox")
    p = base.joinpath(*rel_parts)
    with patch.object(pool_module, "_IS_WINDOWS", is_windows):
        folded = _identity_key(p)
    # Return components below anchor/root (independent of OS separator)
    return list(folded.parts[1:])


def generate_export_pool_3_4c() -> dict[str, Any]:
    start_inputs: list[tuple[str, float]] = [
        ("zero", 0.0),
        ("five", 5.0),
        ("sixty_five", 65.0),
        ("fifteen_m", 915.5),
        ("just_under_hour", 3599.0),
        ("one_hour", 3600.0),
        ("over_hour", 5021.5),
        ("ten_hours", 36061.9),
        ("negative", -10.0),
        ("nan", math.nan),
        ("pos_inf", math.inf),
        ("neg_inf", -math.inf),
    ]
    start_cases = [
        {
            "label": label,
            "seconds": None if not math.isfinite(val) else val,
            "kind": "nan"
            if math.isnan(val)
            else (
                "pos_inf"
                if val == math.inf
                else ("neg_inf" if val == -math.inf else "finite")
            ),
            "formatted": _format_start_for_filename(val),
        }
        for label, val in start_inputs
    ]

    sample_match = ExportMatch(index=7, start=5021.5, end=5100.0, type_label="match")
    filename_cases = [
        {
            "index": sample_match.index,
            "start": sample_match.start,
            "type_label": sample_match.type_label,
            "pattern": pat,
            "rendered": _format_filename(sample_match, pat),
        }
        for pat in [
            "{idx:03}.mp4",
            "{idx}_{type}_{start}.mp4",
            "{idx:03}_{idx}_{type}.mkv",
            "sub/{type}/{idx:03}_{start}.mp4",
        ]
    ]

    fold_inputs = [
        ["clip.mp4."],
        ["clip.mp4 "],
        ["clip.mp4. . "],
        ["clip.mp4"],
        ["..."],
        [". "],
        ["sub.", "a.mp4"],
        ["sub ", "a.mp4"],
        ["sub. ", "inner.", "clip.mp4."],
    ]
    identity_fold_cases = [
        {
            "parts": parts,
            "windows": _fold_posix(parts, True),
            "posix": _fold_posix(parts, False),
        }
        for parts in fold_inputs
    ]

    reserved_probe = [
        "CON",
        "PRN",
        "AUX",
        "NUL",
        "COM1",
        "COM5",
        "COM9",
        "LPT1",
        "LPT9",
        "COM0",
        "COM10",
        "LPT0",
        "LPT10",
        "NUL.MP4",
        "ORDINARY",
    ]
    reserved_cases = [
        {"name": name, "reserved": name in _WIN32_RESERVED_NAMES}
        for name in reserved_probe
    ]

    return {
        "schema_version": 1,
        "domain": "export_pool_3_4c",
        "format_start_for_filename": start_cases,
        "format_filename": filename_cases,
        "identity_key": identity_fold_cases,
        "win32_reserved_names": reserved_cases,
    }
