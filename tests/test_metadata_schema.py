"""JSON Schema validity tests via `jsonschema` (#612).

Mirrors gui/src/types/__tests__/schema-validity.test.ts so the Python
CI job catches the same drift without needing a Node runtime.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from jsonschema import Draft202012Validator

REPO_ROOT = Path(__file__).resolve().parent.parent
SCHEMA_PATH = REPO_ROOT / "schemas" / "metadata.schema.json"


def _load_schema() -> dict[str, Any]:
    return json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))


def _valid_sample() -> dict[str, Any]:
    return {
        "schema_version": "1",
        "source": "C:/videos/sample.mkv",
        "source_duration": 7200,
        "source_duration_display": "02:00:00",
        "source_fps": 60,
        "detected_at": "2026-04-28T00:00:00Z",
        "detection_started_at": "2026-04-28T00:00:00Z",
        "detection_completed_at": "2026-04-28T00:01:30Z",
        "detection_params": {
            "sample_interval": 2.0,
            "blackout_threshold": 15,
            "min_match_duration": 300,
            "min_blackout_duration": 1.5,
            "use_gpu": None,
            "workers": None,
            # optional provenance fields (#821): writer は常に出力、読み込みは
            # 欠落許容 (pre-#821 metadata)。masked = request flag、
            # masked_fallback_used = resolved path (auto-fallback 含む)。
            "vtuber": False,
            "masked": False,
            "masked_fallback_used": False,
        },
        "matches": [
            {
                "index": 1,
                "start_time": 60,
                "end_time": 1200,
                "start_display": "01:00",
                "end_display": "20:00",
                "duration": 1140,
                "duration_display": "19m00s",
                "type": "fl_match",
                "output_file": "match_001.mp4",
            }
        ],
        "gaps": [],
        "warnings": [],
        "system_info": {
            "gpu_vendors_available": ["nvidia"],
            "gpu_vendor_used": "nvidia",
            "vendor_preference": ["nvidia", "amd", "intel"],
        },
    }


def test_schema_is_valid_draft_2020_12():
    """The schema itself must conform to the draft-2020-12 meta-schema."""
    schema = _load_schema()
    Draft202012Validator.check_schema(schema)


def test_valid_sample_passes():
    schema = _load_schema()
    Draft202012Validator(schema).validate(_valid_sample())


def test_missing_required_source_rejected():
    schema = _load_schema()
    broken = _valid_sample()
    del broken["source"]
    validator = Draft202012Validator(schema)
    assert not validator.is_valid(broken)


def test_invalid_match_type_rejected():
    schema = _load_schema()
    broken = _valid_sample()
    broken["matches"][0]["type"] = "bogus_type"
    validator = Draft202012Validator(schema)
    assert not validator.is_valid(broken)


def test_optional_fields_omitted_accepted():
    """pre-#515 / pre-#586 / pre-#591 metadata.json must still validate."""
    schema = _load_schema()
    minimal = _valid_sample()
    for key in (
        "schema_version",
        "source_fps",
        "warnings",
        "system_info",
        "detection_started_at",
        "detection_completed_at",
    ):
        del minimal[key]
    Draft202012Validator(schema).validate(minimal)


@pytest.mark.parametrize(
    "use_gpu_value",
    [True, False, 1, 0, None],
)
def test_use_gpu_accepts_number_boolean_null(use_gpu_value):
    """`use_gpu` must accept the union from docs/metadata-spec.md."""
    schema = _load_schema()
    sample = _valid_sample()
    sample["detection_params"]["use_gpu"] = use_gpu_value
    Draft202012Validator(schema).validate(sample)


def test_no_audio_optional_and_legacy_backward_compat():
    schema = _load_schema()
    validator = Draft202012Validator(schema)
    omitted = _valid_sample()
    assert "no_audio" not in omitted["detection_params"]
    validator.validate(omitted)
    for legacy_val in (False, True):
        sample = _valid_sample()
        sample["detection_params"]["no_audio"] = legacy_val
        validator.validate(sample)
    for bad_val in ("false", 0, None):
        broken = _valid_sample()
        broken["detection_params"]["no_audio"] = bad_val
        assert not validator.is_valid(broken)


def test_unknown_root_field_rejected():
    """Writer contract: extra top-level keys must be rejected."""
    schema = _load_schema()
    broken = _valid_sample()
    broken["unknown_root_field"] = "x"
    validator = Draft202012Validator(schema)
    assert not validator.is_valid(broken)


def test_unknown_match_field_rejected():
    """Writer contract: GUI-only edit fields (name / type_override / edited)
    must never reach metadata.json proper (#612). zod's `.passthrough()`
    keeps them in metadata.draft.json only."""
    schema = _load_schema()
    broken = _valid_sample()
    broken["matches"][0]["name"] = "GUI-only edit field"
    validator = Draft202012Validator(schema)
    assert not validator.is_valid(broken)


def test_unknown_detection_params_field_rejected():
    schema = _load_schema()
    broken = _valid_sample()
    broken["detection_params"]["future_param"] = 1
    validator = Draft202012Validator(schema)
    assert not validator.is_valid(broken)


def test_warning_context_accepts_arbitrary_keys():
    """`MetadataWarning.context` is intentionally permissive so emitters
    can attach diagnostic payloads without bumping the schema."""
    schema = _load_schema()
    sample = _valid_sample()
    sample["warnings"] = [
        {
            "code": "indicators_failed",
            "severity": "info",
            "context": {"reason": "template_missing", "frame": 12345},
        }
    ]
    Draft202012Validator(schema).validate(sample)


def _validate_match(match: dict[str, Any]) -> None:
    """Helper: validate a Match object against the $defs/Match sub-schema."""
    schema = _load_schema()
    match_schema = schema["$defs"]["Match"]
    # Inline $defs so the sub-schema validator can resolve them
    match_schema = dict(match_schema, **{"$defs": schema.get("$defs", {})})
    Draft202012Validator(match_schema).validate(match)


def test_match_post_match_flag_without_output_file_validates():
    # post_match segment は MP4 無し = output_file 欠落でも valid
    match = {
        "index": 2,
        "start_time": 100.0,
        "end_time": 500.0,
        "start_display": "1:40",
        "end_display": "8:20",
        "duration": 400.0,
        "duration_display": "6m40s",
        "type": "unknown",
        "post_match": True,
    }
    _validate_match(match)


def test_match_without_output_file_and_without_post_match_validates():
    # output_file が NotRequired になったので欠落しても schema 上 valid
    match = {
        "index": 1,
        "start_time": 0.0,
        "end_time": 600.0,
        "start_display": "0:00",
        "end_display": "10:00",
        "duration": 600.0,
        "duration_display": "10m0s",
        "type": "fl_match",
    }
    _validate_match(match)


def test_post_match_trailing_dropped_warning_validates():
    """A `post_match_trailing_dropped` warning must still validate (read compat).

    #805 段階2 stopped emitting this warning (the non-destructive ``post_match``
    flag replaces it), but the code stays registered and an older metadata.json
    may still carry it. Pins the backward-compat contract: the schema accepts
    the code (schema ``code`` is a free string) so a preserved entry of this
    exact wire shape (code / message_en / severity / context with start+end)
    validates.
    """
    from allaganeye.detection.warnings import WARNING_CODES

    schema = _load_schema()
    sample = _valid_sample()
    # Hand-built (the build_warnings emitter was removed in 段階2); mirrors the
    # canonical message in WARNING_CODES so the pinned shape stays in sync.
    entry = {
        "code": "post_match_trailing_dropped",
        "message_en": WARNING_CODES["post_match_trailing_dropped"],
        "severity": "warn",
        "context": {"start": 1000.0, "end": 1800.0},
    }
    sample["warnings"] = [entry]
    Draft202012Validator(schema).validate(sample)


def _capture_regions_sample() -> dict[str, Any]:
    return {
        "coarse": {
            "x": 0.0,
            "y": 0.0,
            "w": 1.0,
            "h": 1.0,
            "confidence": 1.0,
            "source": "fallback",
        },
        "segments": [],
        "fallback_reason": None,
    }


def test_capture_regions_valid_sample_passes():
    # #810: OBS 標準 run の形 (coarse=FULL_FRAME / segments 空 / 縮退なし)
    schema = _load_schema()
    sample = _valid_sample()
    sample["capture_regions"] = _capture_regions_sample()
    Draft202012Validator(schema).validate(sample)


def test_capture_regions_omitted_accepted():
    # pre-#810 metadata.json は field 欠落 = valid (後方互換)
    schema = _load_schema()
    sample = _valid_sample()
    assert "capture_regions" not in sample
    Draft202012Validator(schema).validate(sample)


def test_capture_regions_band_with_fallback_reason_passes():
    # --vtuber run: band ROI + 縮退 provenance の両形
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    regions["coarse"] = {
        "x": 0.1,
        "y": 0.0,
        "w": 0.76,
        "h": 0.042,
        "confidence": 0.9,
        "source": "band",
    }
    sample["capture_regions"] = regions
    Draft202012Validator(schema).validate(sample)
    # 縮退形: coarse=FULL_FRAME + fallback_reason 文字列
    regions2 = _capture_regions_sample()
    regions2["fallback_reason"] = "consensus_miss"
    sample["capture_regions"] = regions2
    Draft202012Validator(schema).validate(sample)


def test_capture_regions_segments_entry_passes():
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    regions["segments"] = [
        {
            "time_range": [60.0, 1200.0],
            "region": {
                "x": 0.1,
                "y": 0.05,
                "w": 0.8,
                "h": 0.7,
                "confidence": 0.8,
                "source": "tierB",
            },
        }
    ]
    sample["capture_regions"] = regions
    Draft202012Validator(schema).validate(sample)


def test_capture_regions_coordinate_out_of_range_rejected():
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    regions["coarse"]["x"] = 1.5
    sample["capture_regions"] = regions
    assert not Draft202012Validator(schema).is_valid(sample)


def test_capture_regions_empty_source_rejected():
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    regions["coarse"]["source"] = ""
    sample["capture_regions"] = regions
    assert not Draft202012Validator(schema).is_valid(sample)


def test_capture_regions_missing_fallback_reason_rejected():
    # writer 契約: fallback_reason は required nullable (常に明示 emit)
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    del regions["fallback_reason"]
    sample["capture_regions"] = regions
    assert not Draft202012Validator(schema).is_valid(sample)


def test_capture_regions_unknown_field_rejected():
    schema = _load_schema()
    sample = _valid_sample()
    regions = _capture_regions_sample()
    regions["future_field"] = 1
    sample["capture_regions"] = regions
    assert not Draft202012Validator(schema).is_valid(sample)


# ---- #481: minimap_regions ----

import jsonschema  # noqa: E402 (import at bottom to keep existing imports clean)

_VALID_REGION: dict[str, Any] = {
    "x": 0.01,
    "y": 0.02,
    "w": 0.28,
    "h": 0.35,
    "confidence": 1.0,
    "source": "manual",
}


def test_minimap_regions_valid():
    """minimap_regions field: valid two-entry array must pass."""
    schema = _load_schema()
    sample = _valid_sample()
    sample["minimap_regions"] = [
        {"match_index": 1, "region": _VALID_REGION},
        {
            "match_index": 3,
            "region": {
                "x": 0.0,
                "y": 0.0,
                "w": 0.3,
                "h": 0.4,
                "confidence": 1.0,
                "source": "manual",
            },
        },
    ]
    Draft202012Validator(schema).validate(sample)  # must not raise


def test_minimap_regions_omitted_accepted():
    """minimap_regions is optional; omitting it must still validate."""
    schema = _load_schema()
    sample = _valid_sample()
    assert "minimap_regions" not in sample
    Draft202012Validator(schema).validate(sample)


def test_minimap_regions_empty_array_accepted():
    """An empty minimap_regions array is valid."""
    schema = _load_schema()
    sample = _valid_sample()
    sample["minimap_regions"] = []
    Draft202012Validator(schema).validate(sample)


def test_minimap_regions_rejects_bad_entries():
    """minimap_regions: various malformed entries must be rejected."""
    schema = _load_schema()
    validator = Draft202012Validator(schema)
    bad_cases = [
        [{"match_index": 0, "region": _VALID_REGION}],  # index < 1
        [{"match_index": 1}],  # region 欠落
        [{"region": _VALID_REGION}],  # match_index 欠落
        [
            {"match_index": 1, "region": _VALID_REGION, "extra": 1}
        ],  # additionalProperties
    ]
    for bad in bad_cases:
        sample = _valid_sample()
        sample["minimap_regions"] = bad
        with pytest.raises(jsonschema.ValidationError):
            validator.validate(sample)


# ---------------------------------------------------------------------------
# indicator_layout (#1106 作業項目 5)
# ---------------------------------------------------------------------------


def _indicator_layout_sample() -> dict[str, Any]:
    return {
        "anchor_x": 618.0 / 1920,
        "anchor_y": 614.0 / 1080,
        "scale": 1.0,
        "support": 6,
        "confidence": 0.95,
        "source": "anchor",
    }


def test_indicator_layout_valid_sample_passes():
    schema = _load_schema()
    sample = _valid_sample()
    sample["indicator_layout"] = _indicator_layout_sample()
    Draft202012Validator(schema).validate(sample)


def test_indicator_layout_omitted_accepted():
    # 未実行の metadata.json は field 欠落 = valid (後方互換)
    schema = _load_schema()
    sample = _valid_sample()
    assert "indicator_layout" not in sample
    Draft202012Validator(schema).validate(sample)


def test_indicator_layout_accepts_unknown_source():
    # source は自由文字列 (未知値も読める = 前方互換)
    schema = _load_schema()
    sample = _valid_sample()
    layout = _indicator_layout_sample()
    layout["source"] = "user"
    sample["indicator_layout"] = layout
    Draft202012Validator(schema).validate(sample)


@pytest.mark.parametrize(
    ("override", "description"),
    [
        ({"anchor_x": 1.5}, "anchor_x > 1"),
        ({"anchor_y": -0.1}, "anchor_y < 0"),
        ({"scale": 0.0}, "scale が 0"),
        ({"support": 0}, "support < 1"),
        ({"confidence": 1.5}, "confidence > 1"),
        ({"source": ""}, "source が空"),
        ({"extra": 1}, "additionalProperties"),
    ],
)
def test_indicator_layout_rejects_bad_values(
    override: dict[str, Any], description: str
):
    schema = _load_schema()
    sample = _valid_sample()
    layout = _indicator_layout_sample()
    layout.update(override)
    sample["indicator_layout"] = layout
    with pytest.raises(jsonschema.ValidationError):
        Draft202012Validator(schema).validate(sample)


@pytest.mark.parametrize("missing", ["anchor_x", "scale", "support", "source"])
def test_indicator_layout_requires_all_keys(missing: str):
    schema = _load_schema()
    sample = _valid_sample()
    layout = _indicator_layout_sample()
    del layout[missing]
    sample["indicator_layout"] = layout
    with pytest.raises(jsonschema.ValidationError):
        Draft202012Validator(schema).validate(sample)


# ---------------------------------------------------------------------------
# indicator_status (#1141)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("status", ["detected", "skipped", "failed"])
def test_indicator_status_accepts_known_values(status: str):
    schema = _load_schema()
    sample = _valid_sample()
    sample["indicator_status"] = status
    Draft202012Validator(schema).validate(sample)


def test_indicator_status_omitted_accepted():
    # 旧 writer の metadata.json は field 欠落 = valid (後方互換)。
    schema = _load_schema()
    sample = _valid_sample()
    assert "indicator_status" not in sample
    Draft202012Validator(schema).validate(sample)


@pytest.mark.parametrize("bad", ["", "DETECTED", "reused", None, 1])
def test_indicator_status_rejects_unknown_values(bad: object):
    schema = _load_schema()
    sample = _valid_sample()
    sample["indicator_status"] = bad
    with pytest.raises(jsonschema.ValidationError):
        Draft202012Validator(schema).validate(sample)


# ---------------------------------------------------------------------------
# highlights (#135)
# ---------------------------------------------------------------------------


def _highlight_sample() -> dict[str, Any]:
    return {
        "index": 1,
        "match_index": 1,
        "start": 493.4,
        "end": 518.2,
        "score": 0.812,
        "event_positions": [12, 13],
        "signal_ids": ["ko_indicator", "assist_indicator"],
    }


def test_highlights_valid_sample_passes():
    schema = _load_schema()
    sample = _valid_sample()
    sample["highlights"] = [_highlight_sample()]
    Draft202012Validator(schema).validate(sample)


def test_highlights_omitted_accepted():
    # pre-0.4.0 metadata.json / 未検出の run は field 欠落 = valid (後方互換)。
    schema = _load_schema()
    sample = _valid_sample()
    assert "highlights" not in sample
    Draft202012Validator(schema).validate(sample)


def test_highlights_accepts_null_match_index():
    schema = _load_schema()
    sample = _valid_sample()
    entry = _highlight_sample()
    entry["match_index"] = None
    sample["highlights"] = [entry]
    Draft202012Validator(schema).validate(sample)


@pytest.mark.parametrize(
    ("override", "description"),
    [
        ({"index": 0}, "index < 1"),
        ({"match_index": 0}, "match_index < 1"),
        ({"start": -1}, "start < 0"),
        ({"end": -1}, "end < 0"),
        ({"score": 1.5}, "score > 1"),
        ({"score": -0.1}, "score < 0"),
        ({"event_positions": []}, "event_positions empty"),
        ({"event_positions": [0]}, "event_positions < 1"),
        ({"signal_ids": [""]}, "empty signal id"),
    ],
)
def test_highlights_reject_bad_values(override: dict[str, Any], description: str):
    schema = _load_schema()
    sample = _valid_sample()
    entry = _highlight_sample()
    entry.update(override)
    sample["highlights"] = [entry]
    with pytest.raises(jsonschema.ValidationError):
        Draft202012Validator(schema).validate(sample)


@pytest.mark.parametrize(
    "missing",
    [
        "index",
        "match_index",
        "start",
        "end",
        "score",
        "event_positions",
        "signal_ids",
    ],
)
def test_highlights_require_all_keys(missing: str):
    schema = _load_schema()
    sample = _valid_sample()
    entry = _highlight_sample()
    del entry[missing]
    sample["highlights"] = [entry]
    with pytest.raises(jsonschema.ValidationError):
        Draft202012Validator(schema).validate(sample)
