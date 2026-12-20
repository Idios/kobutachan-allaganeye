"""KO / ASSIST 検出のパイプライン統合 (#1141).

`detect --indicators` / `split --indicators` が

* 境界とイベントを **1 回の atomic write** で書く
* 検出に失敗しても境界の結果を失わず `warnings[]` に記録する
* `--progress-format json` に `phase: "indicators"` を出す
* `split --from-metadata` で `indicator_layout` / `events` を落とさない

を pin する。走査そのもの (実フレーム) は `test_indicators*.py` が見る。
"""

from __future__ import annotations

import json
from pathlib import Path
from unittest.mock import patch
from typing import Any

import pytest
from typer.testing import CliRunner

from allaganeye.cli import app as cli_app
from allaganeye.commands.detect import run_detect
from allaganeye.commands.split_matches import run_split, run_split_from_metadata
from allaganeye.config import SplitConfig
from allaganeye.detection.indicator_stage import IndicatorRun, StageNotice
from allaganeye.exceptions import DetectionError
from allaganeye.highlights.selection import highlight_payloads, sanitize_highlights
from allaganeye.video.detector import MatchBoundary
from allaganeye.video.probe import ProbeResult

PROBE_RESULT: ProbeResult = {
    "duration": 1800.0,
    "width": 1920,
    "height": 1080,
    "fps": 30.0,
    "fps_num": 30,
    "fps_den": 1,
    "codec": "h264",
    "audio_codec": "aac",
}

BOUNDARIES: list[MatchBoundary] = [
    {"start": 0.0, "end": 600.0, "type": "fl_match"},
    {"start": 610.0, "end": 1200.0, "type": "fl_match"},
]

LAYOUT = {
    "anchor_x": 0.32,
    "anchor_y": 0.57,
    "scale": 1.0,
    "support": 6,
    "confidence": 0.95,
    "source": "anchor",
}

EVENTS = [
    {
        "signal_id": "ko_indicator",
        "timestamp": 100.0,
        "end": 101.0,
        "score": 0.91,
        "evidence": {"samples": 3},
        "match_index": 1,
    },
    {
        "signal_id": "assist_indicator",
        "timestamp": 200.0,
        "end": 201.0,
        "score": 0.88,
        "evidence": {"samples": 4},
        "match_index": 1,
    },
]

MODULE_DETECT = "allaganeye.commands.detect"
MODULE_SPLIT = "allaganeye.commands.split_matches"
MODULE_STAGE = "allaganeye.detection.indicator_stage"

runner = CliRunner()


def _run(events: list[dict[str, object]] | None = None) -> IndicatorRun:
    return IndicatorRun(
        layout=dict(LAYOUT), events=[dict(e) for e in (events or EVENTS)]
    )


def _fake_stage(result: IndicatorRun | None = None, *, notices: bool = True):
    """`detect_indicator_events` の差し替え。実フレームを読まずに結線だけ見る。"""
    run = result if result is not None else _run()

    def fake(
        source: Path,
        payload: dict[str, object],
        *,
        notice=None,
        progress=None,
        **_kwargs,
    ):
        if notices:
            if notice is not None:
                notice(StageNotice(kind="calibrating"))
                notice(
                    StageNotice(
                        kind="progress", processed_s=900.0, total_s=1800.0, eta_s=12.0
                    )
                )
            if progress is not None:
                progress("reused indicator_layout from metadata.json")
        return run

    return fake


@pytest.fixture(autouse=True)
def _mock_audio_scan():
    with patch(f"{MODULE_SPLIT}._run_audio_scan", return_value=None) as m:
        yield m


def _read(tmp_path: Path) -> dict[str, Any]:
    return json.loads((tmp_path / "metadata.json").read_text(encoding="utf-8"))


# --- detect -----------------------------------------------------------------


def test_detect_without_indicators_writes_no_event_fields(tmp_path):
    """`--no-indicators` では events / indicator_layout を書かない。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", side_effect=AssertionError),
    ):
        run_detect(Path("input.mp4"), config, quiet=True, indicators=False)

    payload = _read(tmp_path)
    assert "events" not in payload
    assert "highlights" not in payload
    assert "indicator_layout" not in payload
    # #1141: 明示スキップを「未実行 (キー欠落)」と区別できるようにする。
    assert payload["indicator_status"] == "skipped"


def test_detect_indicators_writes_layout_and_events_in_one_write(tmp_path):
    """境界とイベントが同じ payload / 同じ 1 回の write に載る (受け入れ条件 2)。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    writes: list[dict[str, Any]] = []
    real_write = __import__(
        "allaganeye.detection.metadata_writer", fromlist=["write_metadata_atomic"]
    ).write_metadata_atomic

    def spy(path: Path, payload: dict[str, Any]) -> None:
        writes.append(dict(payload))
        real_write(path, payload)

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
        patch(f"{MODULE_DETECT}.write_metadata_atomic", side_effect=spy),
    ):
        run_detect(Path("input.mp4"), config, quiet=True, indicators=True)

    assert len(writes) == 1, "metadata.json は 1 回だけ書く (atomic write 1 回)"
    assert writes[0]["events"] == EVENTS
    assert writes[0]["highlights"] == highlight_payloads(EVENTS)
    assert writes[0]["indicator_layout"] == LAYOUT
    assert writes[0]["indicator_status"] == "detected"
    assert len(writes[0]["matches"]) == len(BOUNDARIES)
    assert _read(tmp_path)["events"] == EVENTS


def test_detect_indicators_failure_keeps_boundaries_and_records_warning(tmp_path):
    """検出に失敗しても境界は残し、warnings[] に記録する (受け入れ条件 3)。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(
            f"{MODULE_STAGE}.detect_indicator_events",
            side_effect=DetectionError("calibration failed"),
        ),
    ):
        run_detect(Path("input.mp4"), config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    assert len(payload["matches"]) == len(BOUNDARIES)
    assert "events" not in payload
    assert payload["indicator_status"] == "failed"
    codes = [warning["code"] for warning in payload["warnings"]]
    assert codes == ["indicators_failed"]
    assert payload["warnings"][0]["severity"] == "warn"


def test_detect_indicators_emits_json_phase(capsys, tmp_path):
    """`--progress-format json` に `phase: "indicators"` と eta_s を出す。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(
            Path("input.mp4"),
            config,
            quiet=True,
            progress_format="json",
            indicators=True,
        )

    lines = [
        json.loads(line)
        for line in capsys.readouterr().out.splitlines()
        if line.strip().startswith("{")
    ]
    indicator_lines = [line for line in lines if line.get("phase") == "indicators"]
    assert indicator_lines, "phase=indicators の行が出ていない"
    assert indicator_lines[0]["completed"] == 0
    assert indicator_lines[0]["total"] == int(PROBE_RESULT["duration"])
    progress_lines = [line for line in indicator_lines if line.get("eta_s")]
    assert progress_lines[0]["completed"] == 900
    assert progress_lines[0]["eta_s"] == 12.0


@pytest.mark.parametrize(("use_gpu", "expected"), [(True, True), (False, False)])
def test_detect_indicators_passes_explicit_gpu_only(tmp_path, use_gpu, expected):
    """GPU は明示指定 (--gpu) のときだけステージへ渡す (opt-in)。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0, use_gpu=use_gpu)
    seen: dict[str, object] = {}

    def fake(source, payload, **kwargs):
        seen.update(kwargs)
        return _run()

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(
            f"{MODULE_DETECT}._resolve_gpu_mode_with_probe",
            return_value=(use_gpu, "nvidia" if use_gpu else None, ["nvidia"]),
        ),
        patch("allaganeye.system_info.probe_gpu_vendors", return_value=["nvidia"]),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=fake),
    ):
        run_detect(Path("input.mp4"), config, quiet=True, indicators=True)

    assert seen["gpu"] is expected


# --- split ------------------------------------------------------------------


@pytest.fixture
def split_mocks():
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_SPLIT}.detect_match_boundaries", return_value=BOUNDARIES),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[Path("match_001.mp4"), Path("match_002.mp4")],
        ),
    ):
        yield


def test_split_indicators_writes_events(tmp_path, split_mocks):
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()):
        run_split(Path("input.mp4"), config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    assert payload["events"] == EVENTS
    assert payload["highlights"] == highlight_payloads(EVENTS)
    assert payload["indicator_layout"] == LAYOUT
    assert payload["indicator_status"] == "detected"


def test_split_without_indicators_writes_no_event_fields(tmp_path, split_mocks):
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    run_split(Path("input.mp4"), config, quiet=True, indicators=False)

    payload = _read(tmp_path)
    assert "events" not in payload
    assert "highlights" not in payload
    assert "indicator_layout" not in payload
    assert payload["indicator_status"] == "skipped"


def test_split_indicators_reuses_on_cache_hit(tmp_path, split_mocks):
    """split でも cache hit なら既存 metadata の結果を再利用する (#1141)。"""
    # 検知キャッシュは動画の fingerprint (mtime / size) を見るので実ファイルが要る。
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()):
        run_split(video, config, quiet=True, indicators=True)
    assert _read(tmp_path)["events"] == EVENTS
    assert _read(tmp_path)["highlights"] == highlight_payloads(EVENTS)

    with (
        patch(
            f"{MODULE_STAGE}.detect_indicator_events",
            side_effect=AssertionError("cache hit なのに再走査した"),
        ),
    ):
        run_split(video, config, quiet=True, indicators=True)

    assert _read(tmp_path)["events"] == EVENTS


def test_split_from_metadata_preserves_events_and_layout(tmp_path):
    """`detect --indicators` の結果を `--from-metadata` が落とさない。"""
    source = tmp_path / "input.mp4"
    source.write_bytes(b"")
    metadata_path = tmp_path / "metadata.json"
    metadata_path.write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(source),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_layout": LAYOUT,
                "indicator_status": "skipped",
                "events": EVENTS,
            }
        ),
        encoding="utf-8",
    )
    config = SplitConfig(output_dir=tmp_path / "out", min_match_duration=60.0)
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[tmp_path / "out" / "match_001.mp4"],
        ),
    ):
        run_split_from_metadata(metadata_path, config, quiet=True)

    fresh = json.loads((tmp_path / "out" / "metadata.json").read_text("utf-8"))
    assert fresh["events"] == EVENTS
    assert fresh["highlights"] == highlight_payloads(EVENTS)
    assert fresh["indicator_layout"] == LAYOUT
    # #1141: 本ランは走査しないので、ステージの結果は元 metadata が SSoT。
    assert fresh["indicator_status"] == "skipped"


def test_split_from_metadata_recomputes_highlights_when_events_are_filtered(
    tmp_path,
):
    """Codex review P2: events から不正要素が落ちたら旧 position の scores を使わない。"""
    source = tmp_path / "input.mp4"
    source.write_bytes(b"")
    metadata_path = tmp_path / "metadata.json"
    metadata_path.write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(source),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_layout": LAYOUT,
                "indicator_status": "detected",
                "events": [{"signal_id": ""}, *EVENTS],
                "highlights": [
                    {
                        "index": 1,
                        "match_index": 1,
                        "start": 100.0,
                        "end": 101.0,
                        "score": 0.123,
                        "event_positions": [2],
                        "signal_ids": ["ko_indicator"],
                    }
                ],
            }
        ),
        encoding="utf-8",
    )
    config = SplitConfig(output_dir=tmp_path / "out", min_match_duration=60.0)
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[tmp_path / "out" / "match_001.mp4"],
        ),
    ):
        run_split_from_metadata(metadata_path, config, quiet=True)

    fresh = json.loads((tmp_path / "out" / "metadata.json").read_text("utf-8"))
    assert fresh["events"] == EVENTS
    assert fresh["highlights"] == highlight_payloads(EVENTS)


def test_split_from_metadata_preserves_valid_highlights(tmp_path):
    """妥当な highlights[] は `--from-metadata` で再計算せず preserve する。"""
    source = tmp_path / "input.mp4"
    source.write_bytes(b"")
    metadata_path = tmp_path / "metadata.json"
    highlights = [
        {
            "index": 1,
            "match_index": 1,
            "start": 100.0,
            "end": 101.0,
            "score": 0.123,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        },
        {
            "index": 2,
            "match_index": 1,
            "start": 200.0,
            "end": 201.0,
            "score": 0.456,
            "event_positions": [2],
            "signal_ids": ["assist_indicator"],
        },
    ]
    metadata_path.write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(source),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_layout": LAYOUT,
                "indicator_status": "detected",
                "events": EVENTS,
                "highlights": highlights,
            }
        ),
        encoding="utf-8",
    )
    config = SplitConfig(output_dir=tmp_path / "out", min_match_duration=60.0)
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[tmp_path / "out" / "match_001.mp4"],
        ),
    ):
        run_split_from_metadata(metadata_path, config, quiet=True)

    fresh = json.loads((tmp_path / "out" / "metadata.json").read_text("utf-8"))
    assert fresh["highlights"] == highlights


def test_split_from_metadata_drops_unknown_indicator_status(tmp_path):
    """schema の enum に無い `indicator_status` は新 metadata に持ち込まない。

    GUI の zod は root の enum 違反で metadata.json 全体を拒否するため、壊れた
    1 フィールドで境界結果まで読めなくなるのを避ける (indicator_layout /
    events と同じ preserve sanitizer 方針)。
    """
    source = tmp_path / "input.mp4"
    source.write_bytes(b"")
    metadata_path = tmp_path / "metadata.json"
    metadata_path.write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(source),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_status": "bogus",
            }
        ),
        encoding="utf-8",
    )
    config = SplitConfig(output_dir=tmp_path / "out", min_match_duration=60.0)
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[tmp_path / "out" / "match_001.mp4"],
        ),
    ):
        run_split_from_metadata(metadata_path, config, quiet=True)

    fresh = json.loads((tmp_path / "out" / "metadata.json").read_text("utf-8"))
    assert "indicator_status" not in fresh


# --- CLI --------------------------------------------------------------------


def test_cli_rejects_indicators_with_from_metadata(tmp_path):
    meta = tmp_path / "metadata.json"
    meta.write_text("{}", encoding="utf-8")
    result = runner.invoke(
        cli_app,
        ["split", "--from-metadata", str(meta), "--indicators"],
    )
    assert result.exit_code == 5
    assert "--indicators is not compatible with --from-metadata" in result.output


def test_cli_detect_defaults_to_indicators_on(tmp_path):
    """`detect` の既定は ON (`CLI_DEFAULT_INDICATORS`)。SSoT は stage の定数。"""
    from allaganeye.detection.indicator_stage import CLI_DEFAULT_INDICATORS

    assert CLI_DEFAULT_INDICATORS is True
    video = tmp_path / "input.mp4"
    video.write_bytes(b"")
    with patch(f"{MODULE_DETECT}.run_detect") as run:
        result = runner.invoke(
            cli_app, ["detect", str(video), "-o", str(tmp_path / "out")]
        )
    assert result.exit_code == 0, result.output
    assert run.call_args.kwargs["indicators"] is True


def test_cli_no_indicators_flag_turns_the_stage_off(tmp_path):
    video = tmp_path / "input.mp4"
    video.write_bytes(b"")
    with patch(f"{MODULE_DETECT}.run_detect") as run:
        result = runner.invoke(
            cli_app,
            ["detect", str(video), "-o", str(tmp_path / "out"), "--no-indicators"],
        )
    assert result.exit_code == 0, result.output
    assert run.call_args.kwargs["indicators"] is False


def test_cli_split_defaults_to_indicators_on(tmp_path):
    video = tmp_path / "input.mp4"
    video.write_bytes(b"")
    with patch(f"{MODULE_SPLIT}.run_split") as run:
        result = runner.invoke(
            cli_app, ["split", str(video), "-o", str(tmp_path / "out")]
        )
    assert result.exit_code == 0, result.output
    assert run.call_args.kwargs["indicators"] is True


def test_cli_accepts_both_indicator_flags(tmp_path):
    """`--indicators` / `--no-indicators` の両形が CLI で受理される (既定 OFF)。

    `--help` の描画は端末幅 (CI は 80 桁) で折り返されて assertion が壊れやすいので、
    実際に argv を渡して「未定義オプションではない」ことを確かめる。ファイル不在の
    exit 2 まで進めば、フラグ自体は受理されている。
    """
    missing = tmp_path / "missing.mp4"
    for flag in ("--indicators", "--no-indicators"):
        result = runner.invoke(cli_app, ["detect", str(missing), flag])
        assert "No such option" not in result.output, flag
        assert result.exit_code == 2, (flag, result.output)
        assert "File not found" in result.output, flag


# --- Codex adversarial-review (2026-11-18) の P2 3 件の regression pin --------


def test_detect_emits_writing_metadata_after_the_indicator_stage(capsys, tmp_path):
    """`writing_metadata` は走査の**後**に出す (codex P2 #1)。

    先に出すと GUI の進捗が 99% で頭打ちになり、indicators 帯 (97-99%) の
    更新が捨てられる (bar は単調増加)。
    """
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(
            Path("input.mp4"),
            config,
            quiet=True,
            progress_format="json",
            indicators=True,
        )

    phases = [
        json.loads(line)["phase"]
        for line in capsys.readouterr().out.splitlines()
        if line.strip().startswith("{")
    ]
    assert "indicators" in phases and "writing_metadata" in phases
    assert phases.index("writing_metadata") > max(
        index for index, phase in enumerate(phases) if phase == "indicators"
    )


def test_detect_counts_the_indicator_scan_in_detection_completed_at(tmp_path):
    """走査の所要を `detection_completed_at` に含める (codex P2 #3)。"""
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    stamps = [
        "2026-11-18T00:00:00Z",  # detected_at
        "2026-11-18T00:00:01Z",  # payload 組み立て時
        "2026-11-18T00:05:00Z",  # 走査後 (これが書かれる)
    ]
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_DETECT}._iso_utc_now", side_effect=stamps),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(Path("input.mp4"), config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    assert payload["detection_started_at"] == stamps[0]
    assert payload["detection_completed_at"] == stamps[2]


def test_split_counts_the_indicator_scan_in_detection_completed_at(
    tmp_path, split_mocks
):
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    stamps = [
        "2026-11-18T00:00:00Z",  # detected_at
        "2026-11-18T00:00:01Z",  # payload 組み立て時
        "2026-11-18T00:05:00Z",  # 走査後 (これが書かれる)
    ]
    with (
        patch(f"{MODULE_SPLIT}._iso_utc_now", side_effect=stamps),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_split(Path("input.mp4"), config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    assert payload["detection_completed_at"] == stamps[2]


def test_split_from_metadata_drops_malformed_indicator_fields(tmp_path):
    """壊れた `events` / `indicator_layout` は新ファイルに持ち込まない (codex P2 #2)。

    1 フィールドの不正で GUI の zod が metadata.json 全体を拒否し、健全な
    境界結果まで読めなくなるため、preserve 時に sanitize する。
    """
    source = tmp_path / "input.mp4"
    source.write_bytes(b"")
    metadata_path = tmp_path / "metadata.json"
    metadata_path.write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(source),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_layout": {},
                "events": [{}, {"signal_id": "ko_indicator"}],
            }
        ),
        encoding="utf-8",
    )
    config = SplitConfig(output_dir=tmp_path / "out", min_match_duration=60.0)
    with (
        patch(f"{MODULE_SPLIT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_SPLIT}.split_video",
            return_value=[tmp_path / "out" / "match_001.mp4"],
        ),
    ):
        run_split_from_metadata(metadata_path, config, quiet=True)

    fresh = json.loads((tmp_path / "out" / "metadata.json").read_text("utf-8"))
    assert "indicator_layout" not in fresh
    assert "events" not in fresh
    assert len(fresh["matches"]) == 1


# --- schema 一致 (sanitizer は schema 妥当性と同値であること) ------------------


def test_preserve_sanitizers_agree_with_the_json_schema() -> None:
    """preserve sanitizer の受理判定が JSON Schema と一致する (codex P2 #4-#6)。

    緩すぎると GUI が metadata.json 全体を拒否し、厳しすぎると妥当なイベントを
    `--from-metadata` で silent に落とす。ケース表で両方向を pin する。
    """
    import json as _json
    from pathlib import Path as _Path

    from jsonschema import Draft202012Validator

    from allaganeye.commands.split_matches import (
        _sanitize_highlight_events,
        _sanitize_indicator_layout,
    )

    schema = _json.loads(
        _Path("schemas/metadata.schema.json").read_text(encoding="utf-8")
    )
    event_validator = Draft202012Validator(schema["$defs"]["HighlightEvent"])
    highlight_validator = Draft202012Validator(schema["$defs"]["Highlight"])
    layout_validator = Draft202012Validator(schema["$defs"]["IndicatorLayout"])

    event = {
        "signal_id": "ko_indicator",
        "timestamp": 1,
        "end": 2,
        "score": 0.9,
        "evidence": {},
        "match_index": 1,
    }
    layout = {
        "anchor_x": 0.3,
        "anchor_y": 0.5,
        "scale": 1,
        "support": 6,
        "confidence": 0.9,
        "source": "anchor",
    }
    event_cases = [
        event,
        {**event, "match_index": None},
        {**event, "match_index": 1.0},
        {k: v for k, v in event.items() if k != "match_index"},
        {**event, "clip_start": None},
        {**event, "clip_end": -1},
        {**event, "clip_start": 1.5, "clip_end": 3.5},
        {**event, "score": 1.5},
        {**event, "evidence": "x"},
        {},
    ]
    layout_cases = [
        layout,
        {**layout, "support": 6.0},
        {**layout, "anchor_x": 1.5},
        {**layout, "scale": 0},
        {**layout, "junk": 1},
        {},
    ]
    highlight = {
        "index": 1,
        "match_index": 1,
        "start": 1.0,
        "end": 2.0,
        "score": 0.5,
        "event_positions": [1],
        "signal_ids": ["ko_indicator"],
    }
    highlight_cases = [
        highlight,
        {**highlight, "match_index": None},
        {**highlight, "match_index": 1.0},
        {**highlight, "index": 0},
        {**highlight, "start": -1},
        {**highlight, "score": 1.5},
        {**highlight, "event_positions": []},
        {**highlight, "event_positions": [0]},
        {**highlight, "signal_ids": [""]},
        {k: v for k, v in highlight.items() if k != "index"},
        {},
    ]

    for case in event_cases:
        assert (_sanitize_highlight_events([case]) is not None) == (
            event_validator.is_valid(case)
        ), case
    for case in layout_cases:
        assert (_sanitize_indicator_layout(case) is not None) == (
            layout_validator.is_valid(case)
        ), case
    for case in highlight_cases:
        assert bool(sanitize_highlights([case])) == highlight_validator.is_valid(
            case
        ), case


def test_preserve_sanitizers_reject_nested_non_finite_numbers() -> None:
    """`evidence` の入れ子の NaN / Infinity も落とす (#1141 codex review P2)。

    `read_metadata` (json.loads) は非標準 token を受理し、writer はそれを再 emit
    する。GUI の strict reader は metadata.json 全体を拒否するので、preserve 時に
    再帰的に検査する。JSON Schema の type check は NaN を number として通すため、
    この検査は schema 一致テストとは別に pin する。
    """
    from allaganeye.commands.split_matches import _sanitize_highlight_events

    event = {
        "signal_id": "ko_indicator",
        "timestamp": 1.0,
        "end": 2.0,
        "score": 0.9,
        "evidence": {"samples": 3},
        "match_index": 1,
    }
    assert _sanitize_highlight_events([event]) == [event]
    for bad in (float("nan"), float("inf"), float("-inf")):
        poisoned = {**event, "evidence": {"samples": bad}}
        assert _sanitize_highlight_events([poisoned]) is None
        nested = {**event, "evidence": {"nested": [{"x": bad}]}}
        assert _sanitize_highlight_events([nested]) is None
        unknown = {**event, "forward_compat": {"x": bad}}
        assert _sanitize_highlight_events([unknown]) is None


def test_detect_indicators_reuses_the_previous_result_on_cache_hit(tmp_path):
    """検知キャッシュが hit したら、既存 metadata の KO / ASSIST 結果を再利用する。

    境界検出をキャッシュから復元するのと同じ理由（同じ動画・同じ出力先で前回
    成功している）で、数分かかる走査も省く。走査器が呼ばれないことを pin する。
    """
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(video, config, quiet=True, indicators=True)
    assert _read(tmp_path)["events"] == EVENTS
    assert _read(tmp_path)["highlights"] == highlight_payloads(EVENTS)

    # 2 回目: cache hit。検知も走査も走らず、前回の結果を引き継ぐ。
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_DETECT}._run_detection",
            side_effect=AssertionError("cache hit なのに再検知した"),
        ),
        patch(
            f"{MODULE_STAGE}.detect_indicator_events",
            side_effect=AssertionError("cache hit なのに再走査した"),
        ),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    assert payload["events"] == EVENTS
    assert payload["indicator_layout"] == LAYOUT
    # 再利用した run も「走査済み」として記録する。
    assert payload["indicator_status"] == "detected"
    assert payload["warnings"] == []


def test_detect_indicators_recomputes_highlights_when_reused_events_are_filtered(
    tmp_path,
):
    """Codex review P2: reuse 時に events が絞られたら旧 position の scores を使わない。"""
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    payload = _read(tmp_path)
    payload["events"] = [{"signal_id": ""}, *EVENTS]
    payload["highlights"] = [
        {
            "index": 1,
            "match_index": 1,
            "start": 100.0,
            "end": 101.0,
            "score": 0.123,
            "event_positions": [2],
            "signal_ids": ["ko_indicator"],
        }
    ]
    (tmp_path / "metadata.json").write_text(json.dumps(payload), encoding="utf-8")

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_DETECT}._run_detection",
            side_effect=AssertionError("cache hit なのに再検知した"),
        ),
        patch(
            f"{MODULE_STAGE}.detect_indicator_events",
            side_effect=AssertionError("cache hit なのに再走査した"),
        ),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    fresh = _read(tmp_path)
    assert fresh["events"] == EVENTS
    assert fresh["highlights"] == highlight_payloads(EVENTS)


def test_detect_indicators_runs_when_cache_hit_has_no_previous_result(tmp_path):
    """キャッシュ hit でも、既存 metadata に結果が無ければ走査する。"""
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)

    # 1 回目は indicators OFF（= metadata に events が無い状態を作る）。
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
    ):
        run_detect(video, config, quiet=True, indicators=False)
    assert "events" not in _read(tmp_path)
    assert _read(tmp_path)["indicator_status"] == "skipped"

    # 2 回目は cache hit だが、再利用できる結果が無いので走査する。
    stage_calls: list[str] = []
    fake = _fake_stage()

    def counting_stage(source, payload, **kwargs):
        stage_calls.append("called")
        return fake(source, payload, **kwargs)

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_DETECT}._run_detection",
            side_effect=AssertionError("cache hit なのに再検知した"),
        ),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=counting_stage),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    assert stage_calls == ["called"]
    assert _read(tmp_path)["events"] == EVENTS
    assert _read(tmp_path)["indicator_status"] == "detected"


@pytest.mark.parametrize("previous_status", ["skipped", "failed"])
def test_detect_indicators_promotes_a_reused_result_to_detected(
    tmp_path, previous_status
):
    """妥当な layout + events が残っていれば skipped / failed を detected に昇格する。

    events 優先 (2026-11-22 確定): `indicator_status` は events が**無い**ときの
    理由付けであり、妥当な events を持っていることが「走査済み」の根拠。
    """
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)
    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=_fake_stage()),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    # 前回の status を skipped / failed に書き換える (旧 writer / 失敗後の手編集を模す)。
    payload = _read(tmp_path)
    payload["indicator_status"] = previous_status
    (tmp_path / "metadata.json").write_text(json.dumps(payload), encoding="utf-8")

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(
            f"{MODULE_DETECT}._run_detection",
            side_effect=AssertionError("cache hit なのに再検知した"),
        ),
        patch(
            f"{MODULE_STAGE}.detect_indicator_events",
            side_effect=AssertionError("cache hit なのに再走査した"),
        ),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    written = _read(tmp_path)
    assert written["events"] == EVENTS
    assert written["indicator_layout"] == LAYOUT
    assert written["indicator_status"] == "detected"


def test_detect_indicators_does_not_reuse_a_different_source(tmp_path):
    """既存 metadata の source が別の動画なら再利用しない（走査する）。"""
    video = tmp_path / "input.mp4"
    video.write_bytes(b"x" * 16)
    other = tmp_path / "other.mp4"
    other.write_bytes(b"y" * 16)
    config = SplitConfig(output_dir=tmp_path, min_match_duration=60.0)

    (tmp_path / "metadata.json").write_text(
        json.dumps(
            {
                "schema_version": "1",
                "source": str(other),
                "source_duration": PROBE_RESULT["duration"],
                "source_fps": PROBE_RESULT["fps"],
                "detected_at": "2026-11-18T00:00:00Z",
                "matches": [
                    {
                        "index": 1,
                        "start_time": 0.0,
                        "end_time": 600.0,
                        "duration": 600.0,
                        "type": "fl_match",
                        "output_file": "match_001.mp4",
                    }
                ],
                "gaps": [],
                "warnings": [],
                "indicator_layout": LAYOUT,
                "events": EVENTS,
            }
        ),
        encoding="utf-8",
    )

    stage_calls: list[str] = []
    fake = _fake_stage()

    def counting_stage(source, payload, **kwargs):
        stage_calls.append("called")
        return fake(source, payload, **kwargs)

    with (
        patch(f"{MODULE_DETECT}.probe_video", return_value=PROBE_RESULT),
        patch(f"{MODULE_DETECT}._run_detection", return_value=BOUNDARIES),
        patch(f"{MODULE_STAGE}.detect_indicator_events", new=counting_stage),
    ):
        run_detect(video, config, quiet=True, indicators=True)

    assert stage_calls == ["called"]
