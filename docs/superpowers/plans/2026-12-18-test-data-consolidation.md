# テスト動画の `test-data/` 集約 (2026-12-18)

## 目的

テスト・GT・スクリプト・ドキュメントが参照する実動画は E:/F: に散在して管理できなかった。使用する 39 本をリポジトリ直下の `test-data/` に ASCII 名で平坦にコピーし（加えて #1248 の再生成クリップ 1 本、計 40 本）、`.gitignore` で追跡対象外にする。参照パスは相対パス `test-data/...` に統一する。

## 影響確認

- コード: 本番ロジック変更なし（docstring のみ `allaganeye/video/indicators.py` / `allaganeye/video/refs/__init__.py` / `allaganeye/tools/regen_audio_refs.py` の 3 ファイル）
- テスト: `tests/` の slow / GT テスト 17 ファイル、`tests/generate_baselines.py`、`tests/scripts/test_check_feature_announcement.py`（repo 複製の ignore）、GT fixture JSON 18 ファイル、v0.3.0 baseline metadata/split 12 ファイル
- スクリプト: `scripts/generate-v030-baselines.py`, `scripts/regen_audio_refs.py`, `scripts/highlights_gt_sheets.py`, `scripts/v3-normalize-source-path.py`
- ドキュメント: `AGENTS.md`, `docs/testing-guide.md`, `docs/developer-setup.md`, `docs/l2-e2e-checklist.md`, `docs/l2-workflow.md`, `docs/design/feasibility.md`, `docs/reference-videos.md`, `docs/benchmarks.md`, `docs/v030-baseline-audit.md`, `tests/baselines/v0.3.0/README.md`
- 機械ガード: `test_detector_fps_kwarg_guard.py`（env var 名の literal を残す）、`test_ascii_guard.py`、`check_agent_migration_sweep.py`（対象は旧用語のみ）、`check_markdownlint`（docs 変更）
- CI: `mutation-baseline` は `gui/` のみ対象で無関係。Python テストは fast lane で `test-data/` 不在時に skip する
- 対象外: `docs/superpowers/**`（履歴）、`.agents/**/eval/**`（eval 記録）、`.claude/settings.local.json`（未追跡のローカル設定）。`tests/baselines/source-videos.sha256.json` は既存エントリの原本パスを保持し、#1248 の再生成クリップ 1 件のみ追加した

## 変更台帳

| ID | 対象 | 変更内容 | 検証 |
| --- | --- | --- | --- |
| TD-1 | `test-data/` (39 ファイル, gitignore) | E:/F: からコピー、ASCII 名へ改名 | 39 ファイル存在・サイズ一致・合計 ~617 GB（再生成 1 本を加えた最終は 40 本 / 622 GB） |
| TD-2 | `.gitignore` | `test-data/` を追記 | `git check-ignore test-data/obs-20260116.mkv` |
| TD-3 | `tests/sample_paths.py`, `tests/conftest.py` | `test-data/` を既定ルートにする共有 helper | pytest fast lane が skip で pass |
| TD-4 | `tests/test_*.py`, `tests/generate_baselines.py` | 動画名・既定値を `obs-*` / `vtuber-*` / `masked-*` / `audio-*` に改名 | `ruff` / `pyright` / `pytest` |
| TD-5 | `tests/fixtures/indicators_gt/*.json`, `tests/baselines/v0.3.0/**` (GT, metadata, split) | `source_file` / `video` / `source` を新名へ | pytest の fast meta テスト + slow availability |
| TD-6 | `scripts/*.py`, `allaganeye/tools/regen_audio_refs.py` | 例・既定値を `test-data/...` へ | `ruff` / 単体テスト |
| TD-7 | `AGENTS.md`, `docs/*.md`, `tests/baselines/v0.3.0/README.md` | 参照パス更新 + WSL2 エージェント向け注意 | `bash scripts/check-markdownlint.sh` |
| TD-8 | 本計画書 | 波及ログ記録 | 未処理波及 0 件 |
| TD-9 | `test-data/masked-20260529-m001.mp4`, `tests/baselines/v0.3.0/areamap-gt.json`, `tests/baselines/source-videos.sha256.json`, `docs/testing-guide.md` | #1248 の再生成クリップ配置・GT パス更新・台帳追加・F:/E: コピー | `pytest -m "slow_detect and not baseline_regen" tests/test_areamap_slow.py` 9 passed / SHA-256 一致 |

## 改名マップ

- OBS: `2026-02-09 23-12-24.mkv`→`obs-20260209.mkv`, `20260116/2026-01-16 22-12-57.mkv`→`obs-20260116.mkv`, `20260118/2026-01-18 22-15-18.mkv`→`obs-20260118.mkv`, `20260119/2026-01-19 22-09-07.mkv`→`obs-20260119.mkv`, `20260127/2026-01-27 21-59-15.mkv`→`obs-20260127.mkv`
- 手動分割: `YYYYMMDD/YYYYMMDD_N.mp4`→`obs-YYYYMMDD_N.mp4` (20260116_1..7 / 20260118_1..6 / 20260119_1..9 / 20260127_1..3)
- VTuber: `20250527-29/.../2026-05-27 21-27-57.mkv`→`masked-20260527.mkv`, `.../2026-05-29 20-58-34.mkv`→`masked-20260529.mkv`, 配信者 VOD 5 本→`vtuber-{kyuma,shirurori,meteor,shinryu,shikke}.mp4`, gyawa→`vtuber-gyawa.mp4`
- 音声 primary: `2026-04-08 21-14-05.mkv`→`audio-20260408.mkv`
- 再生成: `masked-20260529-m001.mp4`（`masked-20260529.mkv` の match 1 を `split --from-metadata` で切り出し、areamap-gt の masked-a29-m001 用。#1248。t=200 / t=400 のフレームは GT bbox 一致、`source-videos.sha256.json` と F:/E: バックアップへ登録）

## 波及ログ

| # | 発見時点 | 波及内容 | 対応 |
| --- | --- | --- | --- |
| R-1 | `pytest` 実行 | `tests/scripts/test_check_feature_announcement.py` が `shutil.copytree(REPO_ROOT, ...)` で repo 全体を tmp に複製するため、gitignored の `test-data/`（数百 GB）までコピー対象になる | `ignore_patterns` に `test-data` を追加（コピー対象外） |
| R-2 | `tests/test_ascii_guard.py` | `tests/sample_paths.py` の docstring に `§` (U+00A7) が含まれ、テストコード非 ASCII 禁止ガードで fail | `§` を ASCII 表記へ修正 |
| R-3 | 参照改名の波及 | GT の `source_file` / `source`、`areamap-gt` の `${ENV}/...`、`tests/baselines/20260116.json` などの baseline fixture も旧名を持っていた | TD-5 に含めて改名（台帳 `source-videos.sha256.json` は原本対象のため除外） |
| R-4 | ドキュメント横断 grep | `docs/benchmarks.md` / `docs/v030-baseline-audit.md` / `docs/design/feasibility.md` / `docs/testing-guide.md` 実測表 / `allaganeye/video/refs/__init__.py` / `allaganeye/video/indicators.py` docstring に旧名が残存 | 新名へ更新 |
| R-5 | `test_areamap_gt_video_availability` | `masked-a29-m001` のクリップが E:/F: に無く、集約前から drift guard が red（#1248 と同一問題）。ユーザー指示で再生成して進める | `masked-20260529.mkv` から match 1 を再生成 → `test-data/masked-20260529-m001.mp4`（5,128,984,749 bytes / sha256 `a16a41a6…ffd`）、`areamap-gt.json` のパス更新、台帳 49 files / 683,855,820,747 bytes へ更新、F: と E: へコピー、t=200/400 フレーム確認済み、`pytest -m "slow_detect and not baseline_regen" tests/test_areamap_slow.py` = 9 passed（SKIP 0） |
| R-6 | クリップ生成コマンド | `split` は match 単位選択の CLI オプションを持たないため、metadata の `matches` を match 1 のみに絞ったコピーから `split --from-metadata` で `match_001.mp4` を生成 | 記録した生成手順: `python -m allaganeye detect test-data\masked-20260529.mkv -o <out> --no-cache`（allaganeye 0.3.2 / commit db7f5d48、committed baseline と同コマンド・境界 432.5-1247.5 秒）→ `python -m allaganeye split --from-metadata <match 1 のみの metadata> -o <clips>` |

## 検証結果 (実測)

| チェック | 結果 |
| --- | --- |
| コピー | `test-data/` 40 ファイル / 622,247,997,554 bytes（集約 39 本 + 再生成クリップ 1 本）、`.stage` なし |
| `.gitignore` | `git check-ignore -v test-data/obs-20260116.mkv` → `.gitignore:32:test-data/` |
| `ruff check .` | All checks passed |
| `ruff format --check .` | 473 files already formatted |
| `pyright --pythonpath .venv/Scripts/python.exe` | 0 errors, 0 warnings |
| `bash scripts/check-markdownlint.sh` | 0 errors |
| `pytest -q`（fast lane、base #1247/#1249 rebase 後） | 3317 passed, 6 skipped, 164 deselected |
| `pytest -m slow tests/test_clips_slow.py` | 2 passed（新パス `test-data/obs-20260116_1.mp4` で動作） |
| `pytest -m slow_probe` | 9 passed |
| `pytest -m "slow_detect and not baseline_regen" tests/test_areamap_slow.py` | 9 passed（SKIP 0。再生成クリップの GT 検証含む） |
| 横断 grep（living docs / tests / scripts） | 旧パス残存は「元の場所」対応表・原本バックアップ手順・`source-videos.sha256.json`（原本台帳）・`output-spec.md` の #930 事故事例引用・PoC の出力先既定 (`tests/scripts/poc_vtuber_timeline/pipeline_source.py`)・合成 unit test fixture のみ |
