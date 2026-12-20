"""Layer 1 Golden Fixture generator for PR 3-1b detection infrastructure."""

from __future__ import annotations

import io
import json
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

from allaganeye.detection.format import (
    format_duration,
    format_hms,
    format_indicator_summary,
    format_timestamp,
)
from allaganeye.detection.metadata_writer import (
    read_metadata,
    resolve_source_path,
    write_metadata_atomic,
)
from allaganeye.detection.migrations import (
    CURRENT_SCHEMA_VERSION,
    apply_migrations,
    check_schema_version,
)
from allaganeye.detection.progress_emitter import ProgressEmitter, disabled_emitter
from allaganeye.detection.warnings import (
    WARNING_CODES,
    build_warnings,
    sanitize_warnings,
)
from allaganeye.exceptions import InputFileError


class _FakeClock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        return self.now


def _eval(
    name: str,
    payload: dict[str, Any],
    fn: Callable[[], Any],
    key: str | None = None,
    *,
    include_payload: bool = True,
) -> dict[str, Any]:
    base: dict[str, Any] = (
        {"name": name, "payload": payload} if include_payload else {"name": name}
    )
    try:
        res = fn()
        extra = {key: res} if key is not None else {}
        return {**base, "ok": True, "exit_code": 0, **extra}
    except InputFileError as exc:
        return {**base, "ok": False, "exit_code": exc.exit_code}


def _probe_read(name: str, path: Path, needle: str | None = None) -> dict[str, Any]:
    try:
        return {
            "name": name,
            "ok": True,
            "exit_code": 0,
            "keys": sorted(read_metadata(path).keys()),
        }
    except InputFileError as exc:
        assert needle is None or needle in str(exc)
        return {
            "name": name,
            "ok": False,
            "exit_code": exc.exit_code,
            "error_contains": needle,
        }


def generate_detection_3_1b() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-1b."""
    secs = [0.0, 59.9, 60.0, 754.2, 3599.0, 3600.0, 3723.8]
    ev = [
        {"signal_id": s}
        for s in ("ko_indicator", "assist_indicator", "ko_indicator", "unknown_sig")
    ]
    chk = [
        ("missing", {"source": "a.mkv"}),
        ("current", {"source": "a.mkv", "schema_version": "1"}),
        ("future_99", {"source": "a.mkv", "schema_version": "99"}),
        ("non_string_int", {"source": "a.mkv", "schema_version": 1}),
        ("non_string_bool", {"source": "a.mkv", "schema_version": True}),
    ]
    app = [
        ("current", {"source": "a.mkv", "schema_version": "1"}),
        ("missing", {"source": "a.mkv"}),
        ("non_string_int", {"source": "a.mkv", "schema_version": 42}),
        ("explicit_null", {"source": "a.mkv", "schema_version": None}),
        ("missing_path_0", {"source": "a.mkv", "schema_version": "0"}),
    ]
    san = [
        (
            "mixed_entries",
            [
                {"code": 123},
                {"code": ""},
                {"code": "x", "severity": "bad"},
                {"code": "y", "context": "oops"},
                {"code": "z", "message_en": 5},
                {
                    "code": "ok",
                    "severity": "warn",
                    "context": {"start": 1.0},
                    "message_en": "m",
                    "extra_drop": True,
                },
                42,
                "s",
                {"no_code": True},
            ],
        ),
        ("non_list_str", "oops"),
        ("non_list_null", None),
        ("non_list_obj", {"code": "x"}),
    ]
    clk, buf, off = _FakeClock(), io.StringIO(), io.StringIO()
    em = ProgressEmitter(enabled=True, stream=buf, clock=clk)
    clk.now = 1.5
    em.emit("scan", completed=10, total=100, eta_s=None)
    clk.now = 2.0
    em.emit_progress("refine", 1, 4, blackout_frames=0)
    ProgressEmitter(enabled=False, stream=off).emit("scan", completed=1, total=2)
    disabled_emitter().emit("noop")
    with tempfile.TemporaryDirectory() as tmp:
        r = Path(tmp)
        vid, vm = r / "clip.mp4", r / "valid.json"
        vid.write_bytes(b"v")
        write_metadata_atomic(
            vm, {"schema_version": "1", "source": "clip.mp4", "note": "日本語メモ"}
        )
        (r / "bad.json").write_text("{bad", encoding="utf-8")
        (r / "bom.json").write_bytes(b"\xef\xbb\xbf{}")
        (r / "arr.json").write_text("[1,2]", encoding="utf-8")
        (r / "fut.json").write_text('{"schema_version":"99"}', encoding="utf-8")
        reads = [
            _probe_read("missing", r / "absent.json", "not found"),
            _probe_read("invalid_json", r / "bad.json", "not valid JSON"),
            _probe_read("bom_rejected", r / "bom.json", "not valid JSON"),
            _probe_read("non_object", r / "arr.json", "root must be a JSON object"),
            _probe_read("future_version", r / "fut.json", "unsupported schema_version"),
            _probe_read("valid_with_note", vm),
        ]
        no_tmp = not list(r.glob("*.tmp"))
        res_specs = [
            ("missing_field", {}),
            ("empty_field", {"source": ""}),
            ("missing_file", {"source": "no_such.mp4"}),
            ("relative_ok", {"source": "clip.mp4"}),
            ("absolute_ok", {"source": str(vid)}),
        ]
        resolves = [
            _eval(
                n,
                p,
                lambda p=p: resolve_source_path(p, vm) == vid,
                "matched_video",
                include_payload=False,
            )
            for n, p in res_specs
        ]
    return {
        "schema_version": 1,
        "domain": "detection_3_1b",
        "format": {
            "timestamp_cases": [
                {"sec": s, "expected": format_timestamp(s)} for s in secs
            ],
            "duration_cases": [
                {"sec": s, "expected": format_duration(s)} for s in secs
            ],
            "hms_cases": [{"sec": s, "expected": format_hms(s)} for s in [-5.0, *secs]],
            "indicator_summary_cases": [
                {"events": e, "expected": format_indicator_summary(e)} for e in ([], ev)
            ],
        },
        "migrations": {
            "current_schema_version": CURRENT_SCHEMA_VERSION,
            "check_cases": [
                _eval(
                    n, p, lambda p=p: check_schema_version(p, source=Path("test.json"))
                )
                for n, p in chk
            ],
            "apply_cases": [
                _eval(n, p, lambda p=p: apply_migrations(p), "result") for n, p in app
            ],
        },
        "warnings": {
            "warning_codes": dict(WARNING_CODES),
            "default_warnings": build_warnings(),
            "sanitize_cases": [
                {"name": n, "input": x, "expected": sanitize_warnings(x)}
                for n, x in san
            ],
        },
        "progress": {
            "emit_sequence": [
                json.loads(ln) for ln in buf.getvalue().splitlines() if ln.strip()
            ],
            "disabled_empty": off.getvalue() == "",
        },
        "metadata_writer": {
            "read_cases": reads,
            "resolve_source_cases": resolves,
            "atomic_write_no_tmp_leftover": no_tmp,
        },
    }
