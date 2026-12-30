# Appearance-Based Area-Map (Minimap) Detector Redesign

## 目的

旧方式（5 フレーム輝度標準偏差 `std < 12.0`）は半透過マップ越しの背景変化で領域が欠け、配信オーバーレイにも反応して実動画 8 本中 5 本で提案に失敗していた。また 1920x1080 を 15 回逐次デコードするため 4K 動画で 1 試合あたり約 38 秒かかっていた。本変更では羊皮紙色相と 4 辺の暗ブロンズ枠線段差を用いた外観ベース検出へ置き換え、`480x270`・最大 4 並列デコードで高速化する。

## 影響範囲

| ファイル | 変更内容 |
| --- | --- |
| `crates/allaganeye-core/src/video/frame_source.rs` | `build_rgb_scaled_probe_args` / `FfmpegFrameSource::probe_rgb_scaled` を追加（既存 trait・メソッドは不変） |
| `crates/allaganeye-core/src/video/areamap.rs` | `detect_areamap_seed` を羊皮紙色相 + 4 辺暗ブロンズ枠線検出へ全面置換。`is_parchment_rgb` / `temporal_median_rgb` / `detect_areamap_in_rgb` を公開し、`resolve_match_regions` を `480x270` 4 並列デコード化。旧 `std < 12.0` 補助関数を削除 |
| `crates/allaganeye-core/tests/oracle_areamap_3_3b1.rs` | `image_ops`・`iou_xywh`・`resolve_match_regions_with` 検証を維持し、廃止済みの旧グレースケール `seed_score`/`det_single`/`det_two` 検証を削除 |
| `crates/allaganeye-core/tests/areamap_tests.rs` | 新方式の境界・共存・半透過フラッシュ・1920x1080 縮小・負例・`proptest` を追加 |
| `crates/allaganeye-core/tests/frame_source_splitter_tests.rs` | `build_rgb_scaled_probe_args` の引数・非有限/負タイムスタンプ clamp 検証を追加 |
| `tests/baselines/v0.3.0/areamap-gt.json` | `obs-20260209-mkv` `t=2354.0` を `visible: true`（都市マップ・非 FL）へ訂正。`masked-20260527` と VTuber 6 名の positive GT および実測負例 3 件を追加 |
| `crates/allaganeye-core/tests/gate_g2_areamap.rs` | 新 GT の被覆・role・availability ガードと `OBS 3/3`・`masked 3/3`・`VTuber 6/6`・負例 3 件の検証へ拡張 |
| `docs/testing-guide.md` / `docs/release-process.md` | `gate_g2_areamap.rs` の `#[ignore]` 件数記載を実測値 `19 件` へ更新 |

## 非対象（競合・不要変更の回避）

- `docs/superpowers/plans/2026-12-20-v050-release-plan.md`（PR #1401 で編集中）は変更しない
- `crates/allaganeye-core/src/video/image_ops.rs` の既存公開関数（`morph_*`, `canny_edges_u8`, `connected_components_8`）は維持する
- `gui/src/**`・`gui/src-tauri/**`・`crates/allaganeye-obs-core/**`・`crates/allaganeye-cli/src/commands/minimap.rs` は契約不変のため変更しない

## 検証方法

- WSL2: `cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo nextest run -p allaganeye-core -p allaganeye-cli` / `node --test scripts/tests/*.test.mjs` / `bash scripts/check-markdownlint.sh` / `node scripts/check-scope.mjs --base origin/develop-0.5.0`
- Windows 実動画（BtbN LGPL `n8.1.3`）: `cargo test --release -p allaganeye-core --test gate_g2_areamap -- --ignored --nocapture`、実動画 8 本（`obs-20260116_1..5`, `obs-20260118_1..2`, `masked-20260529-m001`）と 4K 6 試合録画の `allaganeye.exe minimap --json` 実測

## 波及ログ

| 日付 | 内容 | 対応 |
| --- | --- | --- |
| 2026-12-30 | 着手時の影響調査完了（呼び出し元は `minimap.rs` の `resolve_match_regions` のみ） | 計画通り実装・テストへ進行 |
| 2026-12-30 | レビュー修正後の Windows G2 再検証で `obs-20260116_1` が `2/3` に低下（`is_screen` 判定帯が 2px 外枠および上端リボン上に重なり `parch < 0.40` で除外） | 判定帯を枠内側（左右 `pad_x..2*pad_x`・上下 `pad_y..4*pad_y`）へずらし `SCREEN_EDGE_MIN_PARCHMENT = 0.35` に調整、4 辺 2px 枠＋上端リボンの回帰テストを追加 |
| 2026-12-30 | Windows 実動画検証（BtbN LGPL `n8.1.3`）: G2 19/19 PASS（36.22s）、実動画 8/8 PASS（3.08–6.48s）、4K 6 試合 6/6 PASS（75.80s、旧 ~228s 比 3.0 倍高速）。独立敵対的レビューで 9 件（P2×5 / P3×4）を摘出 | `MIN_DETECT_DIM` 一致・非対称 downscale の短辺拡大防止と `u128`/`saturating_mul` 化・`PARCHMENT_MAX_MIN` 75 引き上げ・非有限/逆転/負タイムスタンプ除外・`is_screen` 端羊皮紙確認・NMS 内側タイブレーク（left/top は右端・right/bottom は左端）・projection ±1px 加重プーリングと到達不能 `MAX_AREA_FRAC` 削除・worker panic/err 警告と timestamp 重複計算除去・`docs/release-process.md` 件数更新・`gate_g2_areamap` `probe_rgb_scaled` 切替を全件修正し再検証 |
