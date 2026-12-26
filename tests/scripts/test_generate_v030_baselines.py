"""Tests for scripts/generate-v030-baselines.py (#779 split.json schema)."""

from __future__ import annotations
from typing import Any

import importlib.util
import json
import re
from pathlib import Path

import pytest

# Import the module under test (scripts/generate-v030-baselines.py -- hyphenated
# name requires importlib.util.spec_from_file_location)
SCRIPTS_DIR = Path(__file__).resolve().parents[2] / "scripts"
_spec = importlib.util.spec_from_file_location(
    "generate_v030_baselines", SCRIPTS_DIR / "generate-v030-baselines.py"
)
assert _spec is not None and _spec.loader is not None
gen = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(gen)


def _valid_payload() -> dict[str, Any]:
    return {
        "schema_version": "1",
        "label": "obs-20260116",
        "source_file": "obs-20260116.mkv",
        "source_size_bytes": 39721920176,
        "source_dir_label": "20260116",
        "generated_at": "2026-05-18T12:00:00Z",
        "splits": [
            {
                "index": 1,
                "output_file": "match_001.mp4",
                "size_bytes": 12345678,
                "sha256": "a" * 64,
            },
            {
                "index": 2,
                "output_file": "match_002.mp4",
                "size_bytes": 22222222,
                "sha256": "b" * 64,
            },
        ],
    }


def test_valid_payload_passes() -> None:
    """A fully valid payload must not raise."""
    gen.validate_split_baseline(_valid_payload())


@pytest.mark.parametrize(
    "missing_field",
    [
        "schema_version",
        "label",
        "source_file",
        "source_size_bytes",
        "source_dir_label",
        "generated_at",
        "splits",
    ],
)
def test_missing_required_top_level_field_raises(missing_field: str) -> None:
    """Each required top-level field is enforced."""
    payload = _valid_payload()
    del payload[missing_field]
    with pytest.raises(ValueError, match=missing_field):
        gen.validate_split_baseline(payload)


def test_unknown_schema_version_raises() -> None:
    """Reject future schema versions so consumers fail loudly on upgrade."""
    payload = _valid_payload()
    payload["schema_version"] = "2"
    with pytest.raises(ValueError, match="schema_version"):
        gen.validate_split_baseline(payload)


@pytest.mark.parametrize(
    "label",
    ["obs-1234567", "obs-202601167", "20260116", "obs_20260116", ""],
)
def test_invalid_label_pattern_raises(label: str) -> None:
    """Label must match ``obs-<YYYYMMDD>`` exactly."""
    payload = _valid_payload()
    payload["label"] = label
    with pytest.raises(ValueError, match="label"):
        gen.validate_split_baseline(payload)


def test_non_positive_source_size_raises() -> None:
    payload = _valid_payload()
    payload["source_size_bytes"] = 0
    with pytest.raises(ValueError, match="source_size_bytes"):
        gen.validate_split_baseline(payload)


def test_empty_splits_raises() -> None:
    """A baseline with zero splits has no signal -- reject."""
    payload = _valid_payload()
    payload["splits"] = []
    with pytest.raises(ValueError, match="splits"):
        gen.validate_split_baseline(payload)


@pytest.mark.parametrize(
    "missing_field",
    ["index", "output_file", "size_bytes", "sha256"],
)
def test_missing_required_split_field_raises(missing_field: str) -> None:
    payload = _valid_payload()
    del payload["splits"][0][missing_field]
    with pytest.raises(ValueError, match=missing_field):
        gen.validate_split_baseline(payload)


@pytest.mark.parametrize(
    "bad_sha256",
    [
        "a" * 63,  # too short
        "a" * 65,  # too long
        "g" * 64,  # non-hex
        "A" * 64,  # uppercase rejected (we normalise to lowercase)
        "",
    ],
)
def test_invalid_sha256_raises(bad_sha256: str) -> None:
    payload = _valid_payload()
    payload["splits"][0]["sha256"] = bad_sha256
    with pytest.raises(ValueError, match="sha256"):
        gen.validate_split_baseline(payload)


@pytest.mark.parametrize(
    "bad_output_file",
    [
        "match_1.mp4",  # not zero-padded to 3 digits
        "match_0001.mp4",  # too many digits
        "match_001.mkv",  # wrong extension
        "20260116_1.mp4",  # legacy naming
        "match_001",  # missing extension
        "match_abc.mp4",  # non-numeric
    ],
)
def test_invalid_output_file_pattern_raises(bad_output_file: str) -> None:
    """output_file must match ``match_NNN.mp4`` (placeholder names from detect)."""
    payload = _valid_payload()
    payload["splits"][0]["output_file"] = bad_output_file
    with pytest.raises(ValueError, match="output_file"):
        gen.validate_split_baseline(payload)


def test_non_positive_split_size_raises() -> None:
    payload = _valid_payload()
    payload["splits"][0]["size_bytes"] = 0
    with pytest.raises(ValueError, match="size_bytes"):
        gen.validate_split_baseline(payload)


def test_non_positive_index_raises() -> None:
    payload = _valid_payload()
    payload["splits"][0]["index"] = 0
    with pytest.raises(ValueError, match="index"):
        gen.validate_split_baseline(payload)


def test_index_must_be_sequential_starting_from_1() -> None:
    """splits[i].index must be 1, 2, 3, ... (mirrors ``allaganeye detect`` output)."""
    payload = _valid_payload()
    payload["splits"][0]["index"] = 1
    payload["splits"][1]["index"] = 3  # gap, not 2
    with pytest.raises(ValueError, match="index"):
        gen.validate_split_baseline(payload)


def test_load_and_validate_reads_json_file(tmp_path: Path) -> None:
    """``load_and_validate`` is the convenience reader used by the smoke test."""
    payload = _valid_payload()
    p = tmp_path / "obs-20260116.split.json"
    p.write_text(json.dumps(payload), encoding="utf-8")

    loaded = gen.load_and_validate(p)
    assert loaded == payload


def test_load_and_validate_propagates_validation_error(tmp_path: Path) -> None:
    payload = _valid_payload()
    payload["splits"][0]["sha256"] = "not-hex"
    p = tmp_path / "obs-20260116.split.json"
    p.write_text(json.dumps(payload), encoding="utf-8")
    with pytest.raises(ValueError, match="sha256"):
        gen.load_and_validate(p)


# ---------------------------------------------------------------------------
# Committed fixture sanity (codex F2): the v0.3.0 baseline files checked in
# alongside the generator must themselves stay self-consistent. Synthetic
# unit tests above can stay green while a malformed / stale fixture is
# committed -- these tests parametrize over the real files so the suite
# catches drift at PR time, not when the Pillar 3 regression fires.

_BASELINES_DIR = Path(__file__).resolve().parents[2] / "tests" / "baselines" / "v0.3.0"


def _committed_labels() -> list[str]:
    """All obs-* labels for which both metadata.json and split.json are checked in."""
    return sorted(
        p.stem.removesuffix(".split") for p in _BASELINES_DIR.glob("obs-*.split.json")
    )


@pytest.mark.parametrize("label", _committed_labels())
def test_committed_split_baseline_validates(label: str) -> None:
    """Every committed ``obs-*.split.json`` must satisfy the schema."""
    gen.load_and_validate(_BASELINES_DIR / f"{label}.split.json")


@pytest.mark.parametrize("label", _committed_labels())
def test_committed_split_count_matches_metadata(label: str) -> None:
    """Splits must enumerate every *split-eligible* match in the paired metadata.

    ``post_match: true`` entries (#805 段階2 Phase 1) are metadata-only:
    they are excluded from default split so they never produce an MP4.
    The invariant is therefore ``splits == non-post_match matches``, and
    post_match entries must not carry ``output_file`` (positive assertion
    below -- a filter-only check would silently pass a future regen where
    a post_match entry wrongly gained an MP4).
    """
    metadata = json.loads(
        (_BASELINES_DIR / f"{label}.metadata.json").read_text(encoding="utf-8")
    )
    split = json.loads(
        (_BASELINES_DIR / f"{label}.split.json").read_text(encoding="utf-8")
    )
    split_eligible = [m for m in metadata["matches"] if not m.get("post_match", False)]
    assert len(split["splits"]) == len(split_eligible), (
        f"{label}: split count {len(split['splits'])} != "
        f"split-eligible matches {len(split_eligible)}"
    )
    for match in metadata["matches"]:
        if match.get("post_match", False):
            assert "output_file" not in match, (
                f"{label}: post_match entry must not have output_file: {match!r}"
            )


@pytest.mark.parametrize("label", _committed_labels())
def test_committed_metadata_source_is_portable_relative_path(label: str) -> None:
    """Committed ``source`` must be a relative posix-style path.

    Codex F1 (#779): the absolute Windows path that ``detect`` writes
    bakes machine-local filesystem details into a regression fixture and
    breaks ``allaganeye split --from-metadata <committed.metadata.json>``
    on any other environment. The generator now normalises ``source`` to
    the ``source_relpath`` from ``_BASELINES`` before commit.
    """
    metadata = json.loads(
        (_BASELINES_DIR / f"{label}.metadata.json").read_text(encoding="utf-8")
    )
    src = metadata["source"]
    assert isinstance(src, str) and src, f"{label}: empty source"
    assert "\\" not in src, f"{label}: source has backslash (Windows path): {src!r}"
    assert not re.match(r"^[A-Za-z]:[/\\]", src), (
        f"{label}: source has Windows drive letter: {src!r}"
    )
    assert not src.startswith("/"), f"{label}: source is absolute posix path: {src!r}"


@pytest.mark.parametrize("label", _committed_labels())
def test_committed_metadata_output_file_is_relative(label: str) -> None:
    """Committed ``matches[].output_file`` must be a bare ``match_NNN.mp4`` name.

    ``split --from-metadata -o <dir>`` rewrites ``output_file`` to an absolute
    path; the generator must capture detect's relative placeholders *before*
    running split so machine-local tmp paths never leak into the committed,
    environment-portable baseline (#797 round-4: the generator previously
    re-read metadata.json after split and baked in absolute tmp paths).
    """
    metadata = json.loads(
        (_BASELINES_DIR / f"{label}.metadata.json").read_text(encoding="utf-8")
    )
    for match in metadata["matches"]:
        if match.get("post_match", False):
            # post_match entries are metadata-only (#805 段階2 Phase 1): no MP4,
            # no output_file. The split-count test pins the no-output_file side.
            continue
        out = match["output_file"]
        assert isinstance(out, str) and out, f"{label}: empty output_file"
        assert "\\" not in out, f"{label}: output_file has backslash: {out!r}"
        assert "/" not in out, f"{label}: output_file has path separator: {out!r}"
        assert not re.match(r"^[A-Za-z]:", out), (
            f"{label}: output_file has Windows drive letter: {out!r}"
        )
        assert re.match(r"^match_\d{3}\.mp4$", out), (
            f"{label}: output_file not match_NNN.mp4: {out!r}"
        )


def test_committed_label_matches_generator_selection() -> None:
    """Committed labels must exactly match the ``_BASELINES`` selection.

    A committed baseline without a corresponding ``_BASELINES`` entry, or
    a selection entry without a committed pair, is a drift that the
    generator cannot reproduce.
    """
    committed = set(_committed_labels())
    selection = {b["label"] for b in gen._BASELINES}
    assert committed == selection, (
        f"committed={sorted(committed)} vs selection={sorted(selection)}"
    )


def test_split_only_preserves_metadata_and_uses_cli_bin(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    sample_dir = tmp_path / "samples"
    out_dir = tmp_path / "out"
    sample_dir.mkdir()
    out_dir.mkdir()
    video = sample_dir / "obs-20260209.mkv"
    video.write_bytes(b"source-video-bytes")
    fake_cli = tmp_path / "allaganeye"
    fake_cli.write_bytes(b"stub")

    original_meta = {
        "schema_version": "1",
        "source": "obs-20260209.mkv",
        "matches": [
            {
                "index": 1,
                "start_time": 0.0,
                "end_time": 10.0,
                "type": "fl_match",
                "output_file": "match_001.mp4",
            }
        ],
    }
    meta_text = json.dumps(original_meta, indent=2) + "\n"
    meta_path = out_dir / "obs-20260209.metadata.json"
    meta_path.write_text(meta_text, encoding="utf-8")

    calls: list[tuple[list[str], str | None]] = []

    def fake_run(cmd: list[str], *, check: bool = False) -> None:
        assert check is True
        idx = cmd.index("--from-metadata")
        tmp_meta = json.loads(Path(cmd[idx + 1]).read_text(encoding="utf-8"))
        out_idx = cmd.index("-o")
        tmp_out = Path(cmd[out_idx + 1])
        (tmp_out / "match_001.mp4").write_bytes(b"remuxed-mp4")
        calls.append((cmd, tmp_meta["source"]))

    monkeypatch.setattr(gen.subprocess, "run", fake_run)
    baseline = {
        "label": "obs-20260209",
        "source_relpath": "obs-20260209.mkv",
        "source_dir_label": "root",
    }
    gen._generate_one(
        baseline,
        sample_dir,
        out_dir,
        split_only=True,
        cli_bin=fake_cli,
    )

    assert len(calls) == 1
    cmd, tmp_source = calls[0]
    assert cmd[0] == str(fake_cli)
    assert cmd[1:3] == ["split", "--from-metadata"]
    assert tmp_source == str(video.resolve())
    assert meta_path.read_text(encoding="utf-8") == meta_text

    import hashlib

    split_data = gen.load_and_validate(out_dir / "obs-20260209.split.json")
    assert split_data["source_size_bytes"] == len(b"source-video-bytes")
    assert split_data["splits"][0]["size_bytes"] == len(b"remuxed-mp4")
    assert (
        split_data["splits"][0]["sha256"] == hashlib.sha256(b"remuxed-mp4").hexdigest()
    )


def test_split_only_raises_when_metadata_missing(tmp_path: Path) -> None:
    sample_dir = tmp_path / "samples"
    out_dir = tmp_path / "out"
    sample_dir.mkdir()
    out_dir.mkdir()
    (sample_dir / "obs-20260209.mkv").write_bytes(b"source")

    baseline = {
        "label": "obs-20260209",
        "source_relpath": "obs-20260209.mkv",
        "source_dir_label": "root",
    }
    with pytest.raises(FileNotFoundError, match="existing metadata baseline"):
        gen._generate_one(baseline, sample_dir, out_dir, split_only=True)


def test_main_rejects_missing_cli_bin(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    missing = tmp_path / "does-not-exist"
    rc = gen.main(["--cli-bin", str(missing)])
    assert rc == 2
    assert "--cli-bin is not a file" in capsys.readouterr().err
