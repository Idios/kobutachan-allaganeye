"""`allaganeye clips` の CLI テスト (#135 / #1050 Phase A)。

ffmpeg は起動せず、`export_matches` をスタブして「計画 -> 書き出し呼び出し」の
契約（出力先・範囲・codec・name pattern sandbox・exit code）だけを固定する。
実際のエンコードは `export` 側のテストと slow 検証が担う。
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import pytest
import typer
from typer.testing import CliRunner

from allaganeye.commands import clips as clips_cmd
from allaganeye.export.schema import ExportSummary, ProgressEvent

runner = CliRunner()

SOURCE_NAME = "recording.mp4"


@pytest.fixture
def app() -> typer.Typer:
    a = typer.Typer()

    @a.callback()
    def _() -> None:
        pass

    clips_cmd.register(a)
    return a


def _metadata(tmp_path: Path, events: list[dict[str, Any]] | None = None) -> Path:
    source = tmp_path / SOURCE_NAME
    source.write_bytes(b"not a real video")
    payload = {
        "schema_version": "1",
        "source": str(source),
        "source_duration": 900.0,
        "source_duration_display": "15:00",
        "detected_at": "2026-11-16T00:00:00Z",
        "detection_params": {"sample_interval": 2.0},
        "matches": [
            {"index": 1, "start_time": 100.0, "end_time": 400.0},
            {"index": 2, "start_time": 500.0, "end_time": 800.0},
        ],
        "gaps": [],
        "events": events
        if events is not None
        else [
            {
                "signal_id": "ko_indicator",
                "timestamp": 200.0,
                "end": 201.5,
                "score": 0.9,
                "evidence": {"samples": 15},
                "match_index": 1,
            },
            {
                "signal_id": "assist_indicator",
                "timestamp": 203.0,
                "end": 204.5,
                "score": 0.8,
                "evidence": {"samples": 15},
                "match_index": 1,
            },
            {
                "signal_id": "ko_indicator",
                "timestamp": 700.0,
                "end": 701.5,
                "score": 0.95,
                "evidence": {"samples": 15},
                "match_index": 2,
            },
        ],
    }
    path = tmp_path / "metadata.json"
    path.write_text(json.dumps(payload), encoding="utf-8")
    return path


class _Call:
    def __init__(self) -> None:
        self.matches: list[Any] = []
        self.output_dir: Path | None = None
        self.codec: str | None = None
        self.name_pattern: str | None = None
        self.slots: list[Any] = []
        self.source_video: Path | None = None


@pytest.fixture
def export_stub(monkeypatch: pytest.MonkeyPatch) -> _Call:
    call = _Call()

    def fake_export_matches(
        matches: list[Any],
        slots: list[Any],
        *,
        source_video: Path,
        output_dir: Path,
        codec: str,
        name_pattern: str,
        progress_cb: Any,
        cancel_event: Any,
    ) -> ExportSummary:
        call.matches = list(matches)
        call.slots = list(slots)
        call.output_dir = output_dir
        call.codec = codec
        call.name_pattern = name_pattern
        call.source_video = source_video
        for match in matches:
            progress_cb(
                ProgressEvent.result(
                    match.index,
                    output_dir / f"clip_{match.index:03d}.mp4",
                    12,
                    "copy" if codec == "copy" else "libx264",
                )
            )
        return ExportSummary(success=len(matches))

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    return call


def test_clips_copy_reports_copy_not_the_encoder(
    app: typer.Typer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """#1229 review (docs#4): copy 経路の完了行に encoder 名を出さない。"""

    def fake_export_matches(
        matches: list[Any],
        slots: list[Any],
        *,
        source_video: Path,
        output_dir: Path,
        codec: str,
        name_pattern: str,
        progress_cb: Any,
        cancel_event: Any,
    ) -> ExportSummary:
        for match in matches:
            progress_cb(
                ProgressEvent.result(
                    match.index,
                    output_dir / f"clip_{match.index:03d}.mp4",
                    12,
                    # real runner は slot の encoder を返す (copy でも NVENC slot)。
                    "h264_nvenc",
                )
            )
        return ExportSummary(success=len(matches))

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--codec", "copy"])
    assert result.exit_code == 0, result.output
    assert "(copy)" in result.output
    assert "h264_nvenc" not in result.output


def test_clips_writes_one_clip_per_merged_group(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output

    # 200 と 203 は gap 5 秒以内 -> 1 本、700 は別試合 -> 1 本
    assert [(m.start, m.end) for m in export_stub.matches] == [
        (190.0, 214.5),
        (690.0, 711.5),
    ]
    assert [m.type_label for m in export_stub.matches] == ["assist_ko", "ko"]
    assert export_stub.output_dir == metadata.parent / "clips"
    assert export_stub.codec == "copy"
    assert export_stub.name_pattern == clips_cmd.DEFAULT_NAME_PATTERN
    assert export_stub.source_video == tmp_path / SOURCE_NAME
    # copy は 1 スロットに絞る
    assert len(export_stub.slots) == 1
    assert "[OK] clip 001" in result.output
    assert "00:03:10-00:03:34" in result.output


def test_clips_respects_pre_post_and_gap(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(
        app,
        ["clips", str(metadata), "--pre", "2", "--post", "3", "--gap", "100"],
    )
    assert result.exit_code == 0, result.output
    # gap 100 で同一試合の 2 件が 1 本、前後は指定値
    first = export_stub.matches[0]
    assert (first.start, first.end) == (198.0, 207.5)


def test_clips_output_dir_override(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    out = tmp_path / "custom"
    result = runner.invoke(app, ["clips", str(metadata), "-o", str(out)])
    assert result.exit_code == 0, result.output
    assert export_stub.output_dir == out


def test_clips_codec_h264_keeps_all_slots(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(
        app, ["clips", str(metadata), "--codec", "h264", "--concurrency", "2"]
    )
    assert result.exit_code == 0, result.output
    assert export_stub.codec == "h264"
    assert len(export_stub.slots) >= 1


def test_clips_requires_events(app: typer.Typer, tmp_path: Path) -> None:
    metadata = _metadata(tmp_path, events=[])
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 2
    assert "has no events" in result.output


def test_clips_missing_metadata_exits_2(app: typer.Typer, tmp_path: Path) -> None:
    result = runner.invoke(app, ["clips", str(tmp_path / "nope.json")])
    assert result.exit_code == 2


@pytest.mark.parametrize(
    "flags",
    [["--pre", "-1"], ["--post", "nan"], ["--gap", "inf"]],
)
def test_clips_rejects_invalid_numbers(
    app: typer.Typer, tmp_path: Path, export_stub: _Call, flags: list[str]
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), *flags])
    assert result.exit_code == 5
    assert export_stub.matches == []


def test_clips_rejects_unknown_codec(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--codec", "av1"])
    assert result.exit_code == 5
    assert export_stub.matches == []


def test_clips_rejects_name_pattern_escape(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(
        app, ["clips", str(metadata), "--name-pattern", "../victim.mp4"]
    )
    assert result.exit_code == 5
    assert export_stub.matches == []


def test_clips_skips_events_outside_matches(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(
        tmp_path,
        events=[
            {
                "signal_id": "ko_indicator",
                "timestamp": 50.0,
                "end": 51.0,
                "score": 0.9,
                "evidence": {},
                "match_index": None,
            },
            {
                "signal_id": "ko_indicator",
                "timestamp": 200.0,
                "end": 201.0,
                "score": 0.9,
                "evidence": {},
                "match_index": 1,
            },
        ],
    )
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert "outside every match" in result.output
    assert len(export_stub.matches) == 1


def test_clips_reports_merged_events(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert "share a clip with other events" in result.output


def test_clips_no_clip_runs_summary_without_export(
    app: typer.Typer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    called = False

    def fake_export_matches(*args: Any, **kwargs: Any) -> ExportSummary:
        nonlocal called
        called = True
        return ExportSummary()

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    metadata = _metadata(
        tmp_path,
        events=[
            {
                "signal_id": "ko_indicator",
                "timestamp": 50.0,
                "end": 51.0,
                "score": 0.9,
                "evidence": {},
                "match_index": None,
            }
        ],
    )
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert "no clips to write" in result.output
    assert called is False


def test_clips_json_mode_emits_wire_lines(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--json"])
    assert result.exit_code == 0, result.output
    lines = [json.loads(line) for line in result.output.splitlines() if line.strip()]
    assert [line["type"] for line in lines] == ["result", "result", "summary"]
    assert lines[0]["match_index"] == 1
    assert lines[-1]["success"] == 2


def test_clips_failure_exits_1(
    app: typer.Typer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def fake_export_matches(*args: Any, **kwargs: Any) -> ExportSummary:
        return ExportSummary(success=1, failure=1)

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 1


def test_clips_cancel_exits_130(
    app: typer.Typer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def fake_export_matches(*args: Any, **kwargs: Any) -> ExportSummary:
        return ExportSummary(success=0, cancelled=True)

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 130


def test_clips_json_and_quiet_conflict(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--json", "--quiet"])
    assert result.exit_code == 2
    assert export_stub.matches == []


def test_clips_rejects_non_list_matches(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """`matches: 1` のような壊れた metadata は入力エラー (exit 2) にする。"""
    metadata = _metadata(tmp_path)
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["matches"] = 1
    metadata.write_text(json.dumps(payload), encoding="utf-8")
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 2
    assert "'matches' must be a list" in result.output
    assert export_stub.matches == []


def test_clips_ignores_non_mapping_system_info(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["system_info"] = "junk"
    metadata.write_text(json.dumps(payload), encoding="utf-8")
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert export_stub.matches


def test_clips_refuses_to_overwrite_existing_outputs(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """再実行で前回のクリップを黙って壊さない (Codex review 2026-11-16)。"""
    metadata = _metadata(tmp_path)
    out = tmp_path / "clips"
    out.mkdir()
    (out / "clip_001_assist_ko_03-10.mp4").write_bytes(b"previous run")

    result = runner.invoke(app, ["clips", str(metadata)])

    assert result.exit_code == 5
    assert "--overwrite" in result.output
    assert export_stub.matches == []
    # 既存ファイルはそのまま残る
    assert (out / "clip_001_assist_ko_03-10.mp4").read_bytes() == b"previous run"


def test_clips_overwrite_flag_allows_replacement(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    out = tmp_path / "clips"
    out.mkdir()
    (out / "clip_001_assist_ko_03-10.mp4").write_bytes(b"previous run")

    result = runner.invoke(app, ["clips", str(metadata), "--overwrite"])

    assert result.exit_code == 0, result.output
    assert export_stub.matches


def test_clips_existing_check_uses_extended_path_conversion(
    app: typer.Typer,
    tmp_path: Path,
    export_stub: _Call,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """ae-eval5 M1: 既存確認は書き出しと同じ `_os_path` 変換を通る。"""
    metadata = _metadata(tmp_path)
    out = tmp_path / "clips"
    out.mkdir()
    existing = out / "clip_001_assist_ko_03-10.mp4"
    existing.write_bytes(b"previous run")
    checked: list[Path] = []
    original = clips_cmd._os_path

    def spy(path: Path) -> Path:
        checked.append(path)
        return original(path)

    monkeypatch.setattr(clips_cmd, "_os_path", spy)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 5
    assert existing in checked
    assert existing.read_bytes() == b"previous run"
    assert export_stub.matches == []


def test_clips_creates_output_dir_through_extended_path_conversion(
    app: typer.Typer,
    tmp_path: Path,
    export_stub: _Call,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """ae-eval5 M1: 出力先の mkdir も `_os_path` 変換を通る。"""
    metadata = _metadata(tmp_path)
    out = tmp_path / "clips"
    created: list[Path] = []
    original = clips_cmd._os_path

    def spy(path: Path) -> Path:
        created.append(path)
        return original(path)

    monkeypatch.setattr(clips_cmd, "_os_path", spy)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert out in created
    assert out.is_dir()


@pytest.mark.skipif(os.name != "nt", reason="Windows long paths")
def test_clips_refuses_to_overwrite_at_long_path(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval5 M1 / ae-eval6 docs-checks-01: 最終パス 260 文字以上でも既存を置き換えない。

    出力フォルダ自体は短くし、`--name-pattern` のサブフォルダで最終パスだけを
    260〜280 文字にする。こうすると旧実装は mkdir で失敗せずに既存確認を素通りして
    exit 0 になるため、「修正前 fail / 修正後 pass」が成立する (以前は長い `-o` の
    mkdir 失敗で偶然 exit 5 になっていた)。
    """
    from allaganeye.export.paths import os_path

    metadata = _metadata(tmp_path)
    out = tmp_path / "clips"
    sub = Path("d" * 80) / ("e" * 80) / ("f" * 80)
    target = out / sub / "clip_001_assist_ko_03-10.mp4"
    assert len(str(target)) > 260
    assert len(str(out)) < 200
    os_path(out / sub).mkdir(parents=True, exist_ok=True)
    os_path(target).write_bytes(b"previous run")
    pattern = sub.as_posix() + "/clip_{idx:03}_assist_ko_03-10.mp4"
    try:
        result = runner.invoke(
            app,
            ["clips", str(metadata), "-o", str(out), "--name-pattern", pattern],
        )
        assert result.exit_code == 5, result.output
        assert "already exist" in result.output
        assert os_path(target).read_bytes() == b"previous run"
        assert export_stub.matches == []
    finally:
        import shutil

        shutil.rmtree(os_path(out), ignore_errors=True)


@pytest.mark.parametrize(
    "system_info",
    [
        {"gpu_vendors_available": 1},
        {"gpu": [None]},
        {"vendor_preference": "nvidia"},
    ],
)
def test_clips_tolerates_malformed_system_info(
    app: typer.Typer, tmp_path: Path, export_stub: _Call, system_info: dict[str, Any]
) -> None:
    """壊れた `system_info` でもクラッシュせず計画どおり書き出す (Codex review)。"""
    metadata = _metadata(tmp_path)
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["system_info"] = system_info
    metadata.write_text(json.dumps(payload), encoding="utf-8")
    result = runner.invoke(app, ["clips", str(metadata), "--codec", "copy"])
    assert result.exit_code == 0, result.output
    assert export_stub.matches


def test_clips_event_index_cuts_only_the_selected_clip(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """GUI の 1 件ずつ切り抜き (#1131 Q2 C)。索引は `events[]` の 1 始まり位置。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--event-index", "3"])
    assert result.exit_code == 0, result.output
    # 3 件目 (700 秒) だけ。クリップ番号は計画時の 2 番目のまま (振り直さない)。
    assert [(m.index, m.start, m.end) for m in export_stub.matches] == [
        (2, 690.0, 711.5)
    ]
    assert export_stub.matches[0].type_label == "ko"


def test_clips_event_index_selects_the_whole_merged_group(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """束ねられた仲間の 1 件を指定すると、そのクリップ全体を書き出す。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--event-index", "2"])
    assert result.exit_code == 0, result.output
    assert [(m.start, m.end) for m in export_stub.matches] == [(190.0, 214.5)]


@pytest.mark.parametrize("value", ["0", "-1"])
def test_clips_event_index_rejects_below_one(
    app: typer.Typer, tmp_path: Path, export_stub: _Call, value: str
) -> None:
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--event-index", value])
    assert result.exit_code == 5
    assert "--event-index" in result.output
    assert export_stub.matches == []


def test_clips_event_index_out_of_range_writes_nothing(
    app: typer.Typer, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """範囲外の索引は 0 件計画として summary だけ返す (exit 0)。"""
    called = False

    def fake_export_matches(*args: Any, **kwargs: Any) -> ExportSummary:
        nonlocal called
        called = True
        return ExportSummary()

    monkeypatch.setattr(clips_cmd, "export_matches", fake_export_matches)
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--event-index", "99"])
    assert result.exit_code == 0, result.output
    assert "no clips to write" in result.output
    assert called is False


def test_clips_event_index_is_repeatable(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """複数指定できる (CLI 単体では束ね選択も可能)。番号は計画時のまま。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(
        app,
        [
            "clips",
            str(metadata),
            "--event-index",
            "1",
            "--event-index",
            "3",
        ],
    )
    assert result.exit_code == 0, result.output
    assert [m.index for m in export_stub.matches] == [1, 2]


def test_clips_expected_mtime_matches_and_proceeds(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path)
    mtime = metadata.stat().st_mtime_ns // 1_000_000
    result = runner.invoke(
        app, ["clips", str(metadata), "--expected-mtime", str(mtime)]
    )
    assert result.exit_code == 0, result.output
    assert export_stub.matches


def test_clips_expected_mtime_mismatch_exits_6(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """GUI が見ていた metadata.json と違うなら計画しない (位置が古い)。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata), "--expected-mtime", "1"])
    assert result.exit_code == 6
    assert "changed on disk" in result.output
    assert export_stub.matches == []


def test_clips_without_expected_mtime_does_not_compare(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """CLI 単体 (--expected-mtime 無し) は従来どおり動く。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(app, ["clips", str(metadata)])
    assert result.exit_code == 0, result.output
    assert export_stub.matches


def test_clips_event_index_keeps_names_stable_across_single_cuts(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """1 件ずつ切り抜いても、別のイベントが同じ `{idx}` を使わない。

    振り直すと 2 回目の `--event-index 3` が `clip_001.mp4` を指し、
    `--overwrite` 併用時に先に切り抜いた 1 番を潰す (Codex review 2026-11-16)。
    """
    metadata = _metadata(tmp_path)
    runner.invoke(app, ["clips", str(metadata), "--event-index", "1"])
    first = [m.index for m in export_stub.matches]

    export_stub.matches = []
    runner.invoke(app, ["clips", str(metadata), "--event-index", "3"])
    second = [m.index for m in export_stub.matches]

    assert first == [1]
    assert second == [2]
    assert set(first).isdisjoint(second)


def test_clips_reports_output_dir_creation_failure(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """`-o` が既存ファイルを指すとき traceback ではなく exit 5 にする。"""
    metadata = _metadata(tmp_path)
    blocker = tmp_path / "not-a-dir"
    blocker.write_bytes(b"x")
    result = runner.invoke(app, ["clips", str(metadata), "-o", str(blocker)])
    assert result.exit_code == 5
    assert "cannot create output directory" in result.output
    assert export_stub.matches == []


# #135 -- score-driven selection (`--rank` / `--top` / `--window`)


def _ranked_events() -> list[dict[str, Any]]:
    """200 秒の単独 KO と、700/703 秒の 2 連 KO (後者の方が高スコア)。"""
    return [
        {
            "signal_id": "ko_indicator",
            "timestamp": 200.0,
            "end": 201.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 700.0,
            "end": 701.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 2,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 703.0,
            "end": 704.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 2,
        },
    ]


def test_clips_rank_orders_by_highlight_score(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(app, ["clips", str(metadata), "--rank"])
    assert result.exit_code == 0, result.output
    # 700/703 の 2 連 KO が単独 KO より高い -> 先に番号を振り直す。
    assert [(m.index, m.start) for m in export_stub.matches] == [(1, 690.0), (2, 190.0)]
    assert "score=" in result.output
    assert "rank=1" in result.output


def test_clips_top_keeps_only_the_highest_scored_clip(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(app, ["clips", str(metadata), "--top", "1"])
    assert result.exit_code == 0, result.output
    assert [(m.index, m.start) for m in export_stub.matches] == [(1, 690.0)]


def test_clips_top_counts_distinct_scenes(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """#1229 review 1-1: `--top N` は N クリップでなく N 場面を数える。

    200/208 は gap (5s) を超えるが margin (10+10) 込みで重なるので 1 本にまとまる。
    分けたままだと同じ見せ場が top の枠を 2 つ消費する (実測で発生)。
    """
    events = [
        {
            "signal_id": "ko_indicator",
            "timestamp": ts,
            "end": ts + 1.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
        }
        for ts in (200.0, 208.0, 300.0, 380.0)
    ]
    metadata = _metadata(tmp_path, events=events)
    result = runner.invoke(app, ["clips", str(metadata), "--rank", "--top", "2"])
    assert result.exit_code == 0, result.output
    assert [(m.index, m.start) for m in export_stub.matches] == [
        (1, 190.0),
        (2, 290.0),
    ]
    # 2 本の区間は重ならない (同じ映像を 2 回書かない)。
    assert export_stub.matches[0].end <= export_stub.matches[1].start


def test_clips_rank_uses_stored_highlights(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["highlights"] = [
        {
            "index": 1,
            "match_index": 1,
            "start": 200.0,
            "end": 201.5,
            "score": 0.99,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        },
        {
            "index": 2,
            "match_index": 2,
            "start": 700.0,
            "end": 704.5,
            "score": 0.10,
            "event_positions": [2, 3],
            "signal_ids": ["ko_indicator"],
        },
    ]
    metadata.write_text(json.dumps(payload), encoding="utf-8")

    result = runner.invoke(app, ["clips", str(metadata), "--rank"])
    assert result.exit_code == 0, result.output
    # 再計算せず、metadata の score (0.99 > 0.10) に従う。
    assert [(m.index, m.start) for m in export_stub.matches] == [(1, 190.0), (2, 690.0)]


def test_clips_window_recomputes_scores(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(
        app,
        [
            "clips",
            str(metadata),
            "--rank",
            "--window",
            "0",
            "--gap",
            "0",
            # #1229 review 1-1: 既定の pre/post (10/10) は margin 込みの区間が
            # 重なるイベントを束ねる。窓 0 の分離を見るため margin も 0 にする。
            "--pre",
            "0",
            "--post",
            "0",
        ],
    )
    assert result.exit_code == 0, result.output
    # 窓 0 では 700/703 が別ストリークになり、スコアは単独 KO と同じ 0.4。
    # 同点は match_index -> start の順で安定する。
    assert [(m.index, m.start) for m in export_stub.matches] == [
        (1, 200.0),
        (2, 700.0),
        (3, 703.0),
    ]


def test_clips_rank_rejects_event_index_with_window(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(
        app, ["clips", str(metadata), "--event-index", "1", "--window", "10"]
    )
    assert result.exit_code == 5
    assert export_stub.matches == []


def test_clips_top_reports_when_fewer_clips_than_requested(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval4 N28: --top が利用可能なクリップ数を上回る場合に note を出す。"""
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(app, ["clips", str(metadata), "--rank", "--top", "5"])
    assert result.exit_code == 0, result.output
    assert "--top 5 requested, but only 2 clip(s) are available" in result.output


def test_clips_event_index_out_of_range_explains_the_index(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval4 N19: 範囲外の --event-index は原因が分かる文言で 0 件終了する。"""
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(app, ["clips", str(metadata), "--event-index", "99"])
    assert result.exit_code == 0, result.output
    assert "--event-index (99) is out of range" in result.output


def test_clips_rank_top_event_index_explains_not_in_top(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval5 clip-plan-03: 上位 N に入らない理由を区別して案内する。"""
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(
        app,
        ["clips", str(metadata), "--rank", "--top", "1", "--event-index", "1"],
    )
    assert result.exit_code == 0, result.output
    assert "--event-index (1) is not among the top 1 clips" in result.output


def test_clips_rank_event_index_excluded_by_manual_range_notes_reason(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval5 clip-plan-05: 除外されたイベントを指定したら理由を出す。"""
    events = [
        {
            "signal_id": "ko_indicator",
            "timestamp": 200.0,
            "end": 201.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
            "clip_start": 190.0,
            "clip_end": 200.0,
        }
    ]
    metadata = _metadata(tmp_path, events=events)
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["highlights"] = [
        {
            "index": 1,
            "match_index": 1,
            "start": 190.0,
            "end": 200.0,
            "score": 0.9,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        }
    ]
    metadata.write_text(json.dumps(payload), encoding="utf-8")
    result = runner.invoke(
        app, ["clips", str(metadata), "--rank", "--event-index", "1"]
    )
    assert result.exit_code == 0, result.output
    assert "--event-index (1) is outside the manual range" in result.output
    assert "share a clip" not in result.output


def test_clips_manual_range_outside_match_is_not_misreported_as_top(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval6 N19: 試合外の手動範囲は自動範囲に戻るので理由は top N 外。"""
    events = _ranked_events()
    events[0]["clip_start"] = 800.0
    events[0]["clip_end"] = 900.0
    metadata = _metadata(tmp_path, events=events)
    result = runner.invoke(
        app,
        ["clips", str(metadata), "--rank", "--top", "1", "--event-index", "1"],
    )
    assert result.exit_code == 0, result.output
    assert "is not among the top 1 clips" in result.output
    assert "manual range outside" not in result.output


def test_clips_invalid_event_is_not_misreported_as_top(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval6 N19: 空 signal_id / 文字列 timestamp は無効イベントとして案内する。"""
    for override in ({"signal_id": ""}, {"timestamp": "200.0"}):
        events = _ranked_events()
        events[0].update(override)
        metadata = _metadata(tmp_path, events=events)
        result = runner.invoke(
            app,
            ["clips", str(metadata), "--rank", "--top", "1", "--event-index", "1"],
        )
        assert result.exit_code == 0, result.output
        assert "does not point to a valid event" in result.output
        assert "not among the top" not in result.output
        metadata.unlink()


@pytest.mark.skipif(os.name != "nt", reason="Windows invalid path characters")
def test_clips_output_dir_invalid_characters_is_not_reported_as_too_long(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval7 ADV-02 / runner7-03: 不正文字の -o に「長すぎる」と案内しない。"""
    metadata = _metadata(tmp_path)
    result = runner.invoke(
        app, ["clips", str(metadata), "-o", str(tmp_path / "a<b"), "--json"]
    )
    assert result.exit_code == 5, result.output
    assert "path is too long" not in result.output
    assert "invalid characters" in result.output


def test_clips_zero_width_event_is_not_misreported_as_top(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval7 clip-plan7-02: 0 幅で書かれないイベントに「--top を増やせ」と言わない。"""
    events = _ranked_events()
    events[0]["clip_start"] = 200.0
    events[0]["clip_end"] = 200.004
    metadata = _metadata(tmp_path, events=events)
    result = runner.invoke(
        app,
        ["clips", str(metadata), "--rank", "--top", "3", "--event-index", "1"],
    )
    assert result.exit_code == 0, result.output
    assert "no positive-width clip inside its match interval" in result.output
    assert "not among the top" not in result.output


def test_clips_rank_reports_events_excluded_by_manual_range(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval4 N5: 包絡の外のイベントは書かず、件数と時刻を note で知らせる。"""
    events = [
        {
            "signal_id": "ko_indicator",
            "timestamp": 200.0,
            "end": 201.5,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
            "clip_start": 190.0,
            "clip_end": 200.0,
        },
        {
            "signal_id": "ko_indicator",
            "timestamp": 206.4,
            "end": 207.9,
            "score": 0.9,
            "evidence": {"samples": 15},
            "match_index": 1,
        },
    ]
    metadata = _metadata(tmp_path, events=events)
    payload = json.loads(metadata.read_text(encoding="utf-8"))
    payload["highlights"] = [
        {
            "index": 1,
            "match_index": 1,
            "start": 190.0,
            "end": 200.0,
            "score": 0.9,
            "event_positions": [1, 2],
            "signal_ids": ["ko_indicator"],
        }
    ]
    metadata.write_text(json.dumps(payload), encoding="utf-8")
    result = runner.invoke(app, ["clips", str(metadata), "--rank"])
    assert result.exit_code == 0, result.output
    assert "fall outside the manual range" in result.output
    assert "00:03:26" in result.output


def test_clips_rank_allows_event_index_with_top(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """ae-eval4 N4 (判断点 2 (a)): --top と --event-index を併用できる。"""
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(
        app,
        [
            "clips",
            str(metadata),
            "--rank",
            "--top",
            "1",
            "--event-index",
            "2",
        ],
    )
    assert result.exit_code == 0, result.output
    assert len(export_stub.matches) == 1


def test_clips_rank_event_index_cuts_the_highlight_unit_clip(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    """判断点 2 (a): --rank --event-index はハイライト単位のクリップを rank 番号で切る。"""
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(
        app, ["clips", str(metadata), "--rank", "--event-index", "2"]
    )
    assert result.exit_code == 0, result.output
    assert len(export_stub.matches) == 1
    match = export_stub.matches[0]
    # 700/703 のハイライトが rank 1（最高スコア）。event-index 2 はその片方。
    assert match.index == 1
    assert match.start == pytest.approx(690.0)
    assert match.end == pytest.approx(714.5)


def test_clips_top_rejects_zero(
    app: typer.Typer, tmp_path: Path, export_stub: _Call
) -> None:
    metadata = _metadata(tmp_path, events=_ranked_events())
    result = runner.invoke(app, ["clips", str(metadata), "--top", "0"])
    assert result.exit_code == 5
    assert export_stub.matches == []
