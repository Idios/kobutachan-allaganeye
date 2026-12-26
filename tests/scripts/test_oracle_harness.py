"""Tests for scripts/oracle/ (Layer 1 & Layer 2 Oracle harness)."""

from __future__ import annotations

import json
import sys
from pathlib import Path

from collections.abc import Callable
from typing import Any

import pytest

from scripts.oracle import common, diff_cli, generate_golden


def _make_stub_py(path: Path, body: str) -> list[str]:
    path.write_text(body, encoding="utf-8")
    return [sys.executable, str(path)]


def test_oracle_tolerances_match_spec() -> None:
    assert common.ORACLE_TOLERANCES["exact"] == 0.0
    assert common.ORACLE_TOLERANCES["areamap_iou"] == 1.0
    assert common.ORACLE_TOLERANCES["capture_region_diff"] == 1e-6
    assert common.ORACLE_TOLERANCES["mean_sat"] == 1e-4
    assert common.ORACLE_TOLERANCES["edge_density"] == 0.05
    assert common.ORACLE_TOLERANCES["canny_edge_density"] == 0.005
    assert common.ORACLE_TOLERANCES["tm_ccoeff_normed"] == 1e-4
    assert common.ORACLE_TOLERANCES["masked_ncc"] == 0.005


def test_normalize_and_compare_metadata() -> None:
    py_meta = {
        "source": r"E:\videos\obs-01.mkv",
        "detected_at": "2026-12-20T00:00:00Z",
        "system_info": {"gpu": "NVIDIA"},
        "detection_params": {"sample_interval": 2.0, "no_audio": False},
        "matches": [{"index": 1, "post_match": False}],
    }
    rs_meta = {
        "source": "/videos/obs-01.mkv",
        "detected_at": "2026-12-20T99:99:99Z",
        "system_info": {"gpu": "AMD"},
        "detection_params": {"sample_interval": 2.0},
        "matches": [{"index": 1, "post_match": False}],
    }
    assert common.compare_metadata(py_meta, rs_meta) == []

    bad_bool = {**rs_meta, "matches": [{"index": 1, "post_match": 0}]}
    problems = common.compare_metadata(py_meta, bad_bool)
    assert any("type mismatch" in p for p in problems)

    bad_key = {**rs_meta, "extra": 1}
    assert any("key mismatch" in p for p in common.compare_metadata(py_meta, bad_key))

    bad_val = {**rs_meta, "matches": [{"index": 2, "post_match": False}]}
    assert any("value mismatch" in p for p in common.compare_metadata(py_meta, bad_val))


def test_jsonl_wire_comparison() -> None:
    py_events = common.parse_jsonl_wire(
        '{"type":"progress","stage":"export","elapsed_sec":1.2,"index":1}\n'
    )
    rs_events = common.parse_jsonl_wire(
        '{"type":"progress","stage":"export","elapsed_sec":9.8,"index":1}\n'
    )
    assert common.compare_jsonl_wire(py_events, rs_events) == []

    bad_stage = [{"type": "progress", "stage": "fallback", "index": 1}]
    assert any("stage" in p for p in common.compare_jsonl_wire(py_events, bad_stage))

    bad_type = [{"type": "progress", "stage": "export", "index": "1"}]
    assert any(
        "type mismatch" in p for p in common.compare_jsonl_wire(py_events, bad_type)
    )

    assert any("count mismatch" in p for p in common.compare_jsonl_wire(py_events, []))


def test_compare_float_and_output_files(tmp_path: Path) -> None:
    assert common.compare_float("mean_sat", 0.50005, 0.5) is None
    assert common.compare_float("mean_sat", 0.501, 0.5) is not None
    assert common.compare_float("mean_sat", float("nan"), 0.5) is not None

    py_dir = tmp_path / "py"
    rs_dir = tmp_path / "rs"
    (py_dir / "clips").mkdir(parents=True)
    (rs_dir / "clips").mkdir(parents=True)
    (py_dir / "clips" / "a.mp4").write_bytes(b"1")
    (rs_dir / "clips" / "a.mp4").write_bytes(b"1")
    assert common.compare_output_files(py_dir, rs_dir) == []
    (rs_dir / "clips" / "b.mp4").write_bytes(b"2")
    assert any(
        "output file mismatch" in p for p in common.compare_output_files(py_dir, rs_dir)
    )


def test_resolve_cli_command_fail_closed(tmp_path: Path) -> None:
    py_cmd = common.resolve_cli_command("python", repo_root=tmp_path)
    assert py_cmd[1:] == ["-m", "allaganeye"]

    with pytest.raises(FileNotFoundError):
        common.resolve_cli_command("rust", repo_root=tmp_path, env={})

    custom = tmp_path / "custom-allaganeye"
    custom.write_text("", encoding="utf-8")
    rs_cmd = common.resolve_cli_command(
        "rust", repo_root=tmp_path, env={"ALLAGANEYE_RUST_CLI_PATH": str(custom)}
    )
    assert rs_cmd == [str(custom)]


def test_excluded_no_audio_option() -> None:
    assert diff_cli.is_excluded_args(["detect", "--no-audio", "a.mp4"]) is True
    assert diff_cli.is_excluded_args(["detect", "--no-audio=true"]) is True
    assert diff_cli.is_excluded_args(["detect", "a.mp4"]) is False


@pytest.mark.parametrize("code", [0, 2, 6, 7, 130])
def test_diff_scenario_matching_exit_codes(tmp_path: Path, code: int) -> None:
    stub = _make_stub_py(
        tmp_path / f"stub_{code}.py",
        f"import sys\nsys.stdout.write('ok\\n')\nsys.exit({code})\n",
    )
    report = diff_cli.run_diff_scenario(
        diff_cli.DiffScenario(args=("--version",), check_stdout_exact=True),
        python_cmd=stub,
        rust_cmd=stub,
        cwd=tmp_path,
    )
    assert report.ok, report.mismatches


def test_diff_scenario_detects_exit_metadata_wire_and_files(tmp_path: Path) -> None:
    py_stub = _make_stub_py(
        tmp_path / "py.py",
        'import sys\nsys.stdout.write(\'{"type":"done","stage":"ok"}\\n\')\nsys.exit(0)\n',
    )
    rs_stub = _make_stub_py(
        tmp_path / "rs.py",
        'import sys\nsys.stdout.write(\'{"type":"done","stage":"err"}\\n\')\nsys.exit(4)\n',
    )
    py_out = tmp_path / "py_out"
    rs_out = tmp_path / "rs_out"
    py_out.mkdir()
    rs_out.mkdir()
    (py_out / "metadata.json").write_text(
        json.dumps({"matches": [1]}), encoding="utf-8"
    )
    (rs_out / "metadata.json").write_text(
        json.dumps({"matches": [2]}), encoding="utf-8"
    )
    (py_out / "match_001.mp4").write_bytes(b"a")

    report = diff_cli.run_diff_scenario(
        diff_cli.DiffScenario(
            args=("export",),
            check_jsonl_wire=True,
            check_metadata=True,
            check_output_files=True,
        ),
        python_cmd=py_stub,
        rust_cmd=rs_stub,
        cwd=tmp_path,
        py_out_dir=py_out,
        rs_out_dir=rs_out,
    )
    assert not report.ok
    joined = "\n".join(report.mismatches)
    assert "exit code mismatch" in joined
    assert "wire[0].stage" in joined
    assert "output file mismatch" in joined
    assert "value mismatch" in joined

    with pytest.raises(diff_cli.OracleSetupError):
        diff_cli.run_diff_scenario(
            diff_cli.DiffScenario(args=("detect", "--no-audio")),
            python_cmd=py_stub,
            rust_cmd=rs_stub,
            cwd=tmp_path,
        )


def test_generate_golden_write_and_check_drift(tmp_path: Path) -> None:
    reg: dict[str, Callable[[], dict[str, Any]]] = {"sample": lambda: {"b": 2, "a": 1}}
    assert (
        generate_golden.write_or_check_domain(
            "sample", output_dir=tmp_path, check=False, registry=reg
        )
        == 0
    )
    target = tmp_path / "sample.json"
    assert target.read_text(encoding="utf-8") == '{\n  "a": 1,\n  "b": 2\n}\n'
    assert (
        generate_golden.write_or_check_domain(
            "sample", output_dir=tmp_path, check=True, registry=reg
        )
        == 0
    )
    target.write_text('{"a": 99}\n', encoding="utf-8")
    assert (
        generate_golden.write_or_check_domain(
            "sample", output_dir=tmp_path, check=True, registry=reg
        )
        == 1
    )
    assert (
        generate_golden.write_or_check_domain(
            "missing", output_dir=tmp_path, check=True, registry=reg
        )
        == 2
    )


def test_real_oracle_fixtures_are_up_to_date() -> None:
    assert generate_golden.main(["--check"]) == 0


def test_compare_metadata_ignores_window_timestamps_and_key_order() -> None:
    py_meta = {
        "schema_version": "1",
        "source": r"E:\録画\sample.mp4",
        "detected_at": "2026-12-24T00:00:00Z",
        "detection_started_at": "2026-12-24T00:00:00Z",
        "detection_completed_at": "2026-12-24T00:00:05Z",
        "matches": [],
    }
    rs_meta = {
        "matches": [],
        "detection_completed_at": "2026-12-24T00:01:05Z",
        "detection_started_at": "2026-12-24T00:01:00Z",
        "detected_at": "2026-12-24T00:01:00Z",
        "source": "/videos/録画/sample.mp4",
        "schema_version": "1",
    }
    assert common.compare_metadata(py_meta, rs_meta) == []
    assert any(
        "key order mismatch" in p
        for p in common.compare_metadata(py_meta, rs_meta, check_key_order=True)
    )


def test_layer2_full_parity_suite_when_rust_binary_present() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    try:
        rs_cmd = common.resolve_cli_command("rust", repo_root=repo_root)
    except FileNotFoundError:
        pytest.skip("Rust CLI binary not built in this environment")
    py_cmd = common.resolve_cli_command("python", repo_root=repo_root)
    suite = diff_cli.run_full_parity_suite(python_cmd=py_cmd, rust_cmd=rs_cmd)
    assert len(suite.checked) >= 22
    assert "detect_vtuber_wiring" in suite.checked
    assert "detect_masked_wiring" in suite.checked
    assert suite.ok, "\n".join(suite.failures)


def test_pick_synthetic_video_encoder_falls_back_for_lgpl(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import subprocess

    for stdout, expected in [
        (" V..... libx264  H.264\n V..... mpeg4  MPEG-4\n", "libx264"),
        (" V..... libopenh264  OpenH264\n V..... mpeg4  MPEG-4\n", "libopenh264"),
        (" V..... mpeg4  MPEG-4\n", "mpeg4"),
        ("", "mpeg4"),
    ]:
        monkeypatch.setattr(
            diff_cli.subprocess,
            "run",
            lambda *_a, _out=stdout, **_kw: subprocess.CompletedProcess(
                args=[], returncode=0, stdout=_out, stderr=""
            ),
        )
        assert diff_cli._pick_synthetic_video_encoder("ffmpeg") == expected
