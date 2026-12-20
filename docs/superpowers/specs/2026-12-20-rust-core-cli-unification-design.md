# Python 層の Rust 化（コア・CLI 一本化）設計仕様書

> **状態**: 承認ゲート 1 レビュー待ち（PR 1-1 マージをもって承認）
> **対象 issue**: `#1277`（親トラッキング: `#1279`、関連: `#865`）
> **前提計画**: [`docs/superpowers/plans/2026-12-20-v050-release-plan.md`](../plans/2026-12-20-v050-release-plan.md)
> **基準 commit**: `cb7f167`（`develop-0.5.0`、Phase 0 / Phase 1B 完了時点）
> **作成日**: 2026-12-20

## 1. 背景と確定判断（Gate 1 要旨）

現行の Allagan Eye は、製品 Python パッケージ（`allaganeye/`、60 `.py` 22,564 行 + 3 `.npz`）と Tauri Rust バックエンド（`gui/src-tauri/`）および React フロントエンドで構成されている。GUI から各処理を実行するときは、Tauri command が Python CLI（配布版では PyInstaller `--onedir`）をサブプロセス起動する。本設計は、製品 Python 層および PyInstaller を廃止し、検知・切り抜き・書き出しコアとネイティブ CLI を Rust へ一本化するための 6 論点・PoC 実測結果・移行台帳・Workspace 構成・切り戻し条件を定義する。

2026-12-20 の事前確認で Idios が以下を確定した。

| 論点 | 確定方針 |
| --- | --- |
| Cargo Workspace 配置（PR 2-3） | **案 A: ルート統合 Workspace**（リポジトリ直下 `Cargo.toml` + 単一 `Cargo.lock` で `gui/src-tauri`・`crates/allaganeye-core`・`crates/allaganeye-cli`・将来の OBS プラグインクレートを統合管理する） |
| `#865` 音声モジュールと `--no-audio` CLI | **案 B: 廃止と同時に `--no-audio` CLI オプションも削除する**（`v0.5.0` の破壊的変更として明記する） |
| 承認ゲート 1 の進め方 | 本仕様書・移行台帳・割当ドキュメント同期を PR 1-1 で提出し、独立モデル俯瞰レビューと PR マージをもって承認ゲート 1 を通過する |

---

## 2. 論点 1: 既存テスト資産と実動画 GT ベースラインの移行戦略

### 2.1 pytest 資産の実測と 4 分類台帳

`develop-0.5.0`（`cb7f167`）の `tests/` 配下を AST import 単位で全件調査し、機械可読な移行台帳 [2026-12-20-pytest-migration-ledger.json](2026-12-20-pytest-migration-ledger.json) を作成した。計画書 `2026-12-20-v050-release-plan.md` 初版の概算（`§2.1`・`§5.1`・`§5.2`・`§8` の 105 ファイル・`22,548` 行・`2,862` 関数・`29 / 15 / 51 / 10`）は本仕様書および移行台帳（`22,564` 行・全 107 テストファイル・AST 集計 **2,870 関数**・補助 21 ファイル・`36 / 13 / 46 / 12`）で上書きする。Phase 0 で追加されたガードテスト（`test_markdownlint_config.py` / `test_ty_config.py`）や `test_metadata_types.py`・`test_detection_cache.py` も厳密分類に反映済みである。

| 区分 | `test_*.py` 数 | 補助 `.py` 数 | `allaganeye` 分離要 | 処置と担当 PR |
| --- | ---: | ---: | ---: | --- |
| `keep-repo-guard` | 36 | 18 | テスト 7 / 補助 7 | Python のまま維持し、CI `python` ジョブで継続実行する（`tests/scripts/` 22・`tests/hooks/` 2・ルートガード/維持ツール 12） |
| `keep-blackbox-gt` | 13 | — | テスト 11 | ハーネスを維持し、`ALLAGANEYE_CLI_BIN=rust` で Rust バイナリを検証する（`G1〜G7` 対象を含む、PR 3-2〜3-6） |
| `port-to-rust` | 46 | — | — | テストケース単位で Rust `#[test]` / `proptest` / `assert_cmd` / `insta` へ移植する（PR 3-1〜3-6） |
| `retire-with-reason` | 12 | 3 | — | 1 ファイルずつ廃止理由と代替保証先を台帳へ記録し、PR 3-8 で計画廃止する（音声 5 本、Python AST/subprocess/codegen/旧 cache 7 本、補助 3 本） |
| **合計** | **107** | **21** | **テスト 18 / 補助 7** | **未分類 0 件・理由なし削除 0 件・残存 `allaganeye` import 0 件を PR 3-8 ゲートで強制する** |

- `keep-repo-guard` で `status: "needs-decouple"` の 7 ファイル（直接 import: `test_metadata_schema.py`, `test_gt_boundary_probe.py`, `test_vtuber_region_experiment.py` / `scripts/` 経由の間接 import: `test_check_declarations.py`, `test_check_feature_announcement.py`, `test_vtuber_region_spike.py`, `test_audit_prepare.py`）および補助 7 ファイル（`export_match_helpers.py`, `generate_baselines.py`, `poc_vtuber_timeline/{contact_sheet,dense_window,gt_boundary_probe,pipeline_source,scan_timeline}.py`）は、PR 3-8 までに `allaganeye` 依存を切り離すか廃止へ分類変更する。
- `keep-blackbox-gt` の 11 ファイル（直接 import 10 本 + `scripts/validate-fps-retirement.py` 参照の `test_v030_baseline_regression.py`）は、各移行 PR で Rust CLI 呼び出しへ切り替えて `allaganeye` import を除去する。
- `tests/test_dependabot_config.py` / `tests/test_dependency_pins.py` / `tests/test_marker_conventions.py` は PR 2-3 および PR 3-8 の構成変更に合わせて同時更新する。

### 2.2 4 層無退行ゲート

| 層 | 仕組みと成果物 | 合格条件 |
| --- | --- | --- |
| Layer 1: ドメイン黄金フィクスチャ | `scripts/oracle/generate_*.py` で Python Oracle から `tests/fixtures/oracle/` を生成する（OpenCV 12 演算・検知・export・highlights） | 整数・分類・境界区間・exit code は完全一致とし、浮動小数点中間値は §3.2 の許容誤差以内であること |
| Layer 2: CLI Differential Oracle | `scripts/oracle/diff_cli.py` で全 8 サブコマンドと `--version`・異常系（exit `0〜7, 130`、CAS 衝突、排他、integrity 欠損）を Python CLI と Rust CLI で並走比較する | 終了コード・決定論的 `metadata.json` 項目・JSON Lines wire の種別/順序/型・生成ファイル集合が一致すること（§7 の `--no-audio` のみ対照除外） |
| Layer 3: Windows 実動画 GT Oracle | `keep-blackbox-gt` 13 ファイルに `ALLAGANEYE_CLI_BIN=python|rust` 切替を追加し、Windows 実動画で対照実行する | `G1〜G7`（OBS 5 本・masked 2 本・areamap 9 件 SKIP 0・VTuber 67 試合・KO/ASSIST・L6 スコア・clips 実書き出し）が `collect > 0` で全通過すること |
| Layer 4: 移行台帳ゲート | PR 2-3 で新設する `scripts/check_test_migration_ledger.py` が台帳 JSON と実ファイル集合・`status`・`allaganeye` import 残存を照合する | `port-to-rust` と `keep-blackbox-gt` の完了、未分類・理由なし削除 0 件、および `keep-*` の `allaganeye` import 残存 0 件でなければ PR 3-8 へ進めない |

### 2.3 Rust テスト堅牢化スタック

PR 2-3 で `proptest 1.12.0`・`assert_cmd 2.2.2`・`predicates 3.1.4`・`insta 1.49.0`・`cargo-mutants 27.1.0`・`cargo-nextest 0.9.154` を導入する。区間マージ・クリップ分割・時刻変換・Windows 長パス正規化・`metadata.json` ラウンドトリップ・scorebar 座標計算を `proptest` で検証し、差分 mutation testing は `--in-diff` + baseline 運用で行う。

---

## 3. 論点 2: 移行期間中の二重実装整合と Oracle 許容誤差

### 3.1 仕様凍結と更新順序

Phase 1 から PR 3-7 までの間、製品 Python パッケージ `allaganeye/` の仕様変更を凍結し、正解参照実装（Oracle）として保持する。新機能（`#1107` OBS 統合・`#1228` ダイジェスト/プリセット・`#1230` 中断後始末）は PR 3-8 の Python 廃止後に単一実装で着手する。移行途中で重大なバグ修正が必要になった場合は、先に Python Oracle へ修正とテストを追加してから Rust 側へ反映し、Layer 1〜3 を再実行する。

### 3.2 Oracle 許容誤差（PoC v2 実測基準）

| 出力・指標 | 許容誤差 | 根拠 |
| --- | --- | --- |
| 終了コード（`0..=7, 130`）・分類結果（`scorebar` / `ko` / `assist` / `other`）・`span`・`localize_scorebar` 整数座標・`indicators-calib` 最上位 `(scale, x, y)` | **完全一致（誤差 0）** | PoC v2 で全件 100.0% 一致を実測した |
| `areamap` bbox IoU（Python vs Rust）・`capture_region` variance bbox | **IoU = 1.0 / diff <= `1e-6`** | PoC v2 で G2 6/6 IoU `1.000000`・G3 diff `0.0` を実測した |
| `mean_sat`（HSV 彩度平均） | `<= 1e-4` | PoC v2 実測最大差 `7.47e-6` |
| `edge_density`（emblem Sobel 勾配密度） | `<= 0.05` | `RGB2GRAY` の 1-LSB 丸め差に由来（PoC v2 最大差 `0.0391`、AVX2 係数整合後はさらに縮小見込み） |
| `Canny` エッジ密度 | `<= 0.005` | PoC v2 実測最大差 `0.00210` |
| `TM_CCOEFF_NORMED` 実ピークスコア | `<= 1e-4` | PoC v2 実測最大差 `2.84e-6`（低分散平坦領域は OpenCV 同様のゼロ化ガードで扱う） |
| `masked NCC` スコア（`ko` / `assist`） | `<= 0.005` | PoC v2 実測最大差 `ko 0.00147` / `assist 0.00223`（判定閾値との間隙に対し十分小さい） |
| `metadata.json` の決定論的項目・JSON Lines wire | **キー・型・順序完全一致** | `detected_at` 等の時刻依存項目のみ正規化して比較する |

---

## 4. 論点 3: 純 Rust 画像処理 PoC 実測結果と `indicators.npz` 埋め込み形式

### 4.1 PoC v2 概要（独立ブランチ `poc/rust-image-ops` / `e5c8f6a`）

本体（`develop-0.5.0`）には取り込まず、独立ローカルブランチ `poc/rust-image-ops` 上にスタンドアロンクレート `poc-image-ops`（依存は `serde =1.0.230` と `serde_json =1.0.157` のみ、リリースバイナリ **865,112 bytes ≒ 845 KB**）を作成し、Windows 側サンプル動画（`/mnt/e/projects/kobutachan-tools/kobutachan-allaganeye/test-data`、読み取り専用）に対して Python `cv2` と対照実測した。

- 検証結果: **PoC 4 領域（`PoC-1`〜`PoC-4`）すべてで精度・速度ともに合格**したため、Phase 3 の Rust 化本実装へ進む技術的障害はない（リリース受け入れゲート `G1〜G7` との番号衝突を避けるため、以下では PoC 検証領域を `PoC-1`〜`PoC-4` と表記する）。

### 4.2 OpenCV 12 演算単体対照

| 演算（PoC 実測対象） | max_abs_diff | mean_abs_diff | 完全一致率 | Python (ms) | Rust (ms) | 備考 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `cvtColor` HSV `S/V`（全 32,896 `(min, max)` 組） | `0` | `0` | 100.00% | 0.16 | 0.27 | OpenCV `sdiv_table` 固定小数点式と完全一致 |
| `cvtColor` `COLOR_RGB2GRAY`（`areamap.py`）/ `COLOR_BGR2GRAY`（`detector.py`、1920x1080） | `1` | `0.000266` | 99.97% | 2.90 | 5.75 | 係数 `4899/9617/1868` は 99.99%（303 px 差）、AVX2 係数 `9798/19235/3735 >> 15` は PR 3-2 で検証する |
| `Sobel`（`CV_64F`, `ksize=3`, 1920x1080） | `0` | `0` | 100.00% | 10.67 | 48.16 | `BORDER_REFLECT_101` で完全一致 |
| `morphologyEx`（CLOSE+OPEN 9x9, 1920x1080） | `0` | `0` | 100.00% | 1.00 | 22.75 | 二値 O(1) スライディングカウント（81.3ms から 3.6 倍高速化） |
| `connectedComponentsWithStats`（8 連結, 31 成分） | `0` | `0` | 100.00% | 2.32 | 17.57 | bbox/area 集合完全一致 |
| `Canny`（50, 150, 540x430） | `255`（画素） / `0.000698`（エッジ密度差） | `0.259` | 99.90% | 0.40 | 3.34 | 2 値 0/255 出力のため不一致 0.10% の画素差は `255`（L1 勾配 + `tg22x`/`tg67x` 再現） |
| `blur`(11x11) + `addWeighted`（1920x1080） | `6.10e-5` | `4.75e-6` | 100.00% | 7.03 | 39.20 | `1e-4` 以内 100.00% |
| `resize` `INTER_AREA` `u8`（43x200→41x190 / 45x211） | `1` | `0.0012` / `0.127` | 99.88% / 87.32% | 0.07 / 0.03 | 0.16 / 0.16 | 1-LSB 丸め差のみ、判定影響なし |
| `resize` `INTER_AREA` `f32`（20x42→16x34 / 30x63） | `0` | `0` | 100.00% | 0.01 / 0.02 | 0.09 / 0.08 | 縮小・拡大ともに完全一致 |
| `dilate`（3x3, ko glyph core） | `0` | `0` | 100.00% | 0.04 | 0.07 | 完全一致 |
| `filter2D` / `TM_CCORR`（43x200 vs 18x81 mask） | `0` | `0` | 100.00% | 0.66 | 0.42 | 単位重み高速パスで OpenCV 比 1.57 倍高速 |
| `matchTemplate` `TM_CCOEFF_NORMED` + `minMaxLoc` | `0.281` | `7.14e-5` | 96.99% | 23.78 | 124.59 | 最上位座標 `(618, 614)` 一致、`0.281` は低分散平坦領域の閾値差のみ |

### 4.3 実動画 4 領域（`PoC-1`〜`PoC-4`）対照

| PoC 領域 | 検証サンプル | 精度結果 | 速度（Python vs Rust） |
| --- | --- | --- | --- |
| `PoC-1`: Scorebar V2 (`detector.py`) | 20 フレーム（`obs-20260116_1.mp4`, `obs-20260209.mkv`） | 判定一致 **20/20 (100.0%)**、span 一致 **20/20**、`mean_sat` 最大差 `7.47e-6`、`edge_density` 最大差 `0.0391` | 平均 `0.91 ms` vs **`0.50 ms`**（1.82 倍高速） |
| `PoC-2`: Areamap (`areamap.py`) | `areamap-gt.json` 検証可能 6 ケース（残り 3 ケースは Phase 3 `G2` 9/9 SKIP 0 で検証） | 全 **6/6 で IoU (py vs rs) = `1.000000`**（GT IoU も完全一致、`edge_density` 最大差 `0.00210`） | `146–1,444 ms` vs **`86–153 ms`**（1.7–10.4 倍高速） |
| `PoC-3`: Capture Region (`capture_region.py`) | `vtuber-gyawa.mp4`, `obs-20260116_1.mp4` | `variance` bbox/conf 差 **`0.0`**、`localize_scorebar` **4/4 完全一致**（conf 差 `<= 1.05e-7`） | `variance`: `0.78–0.83 ms` vs `1.04–1.29 ms`（0.64–0.75 倍） / `localize`: `26.5–32.1 ms` vs **`22.3–23.9 ms`**（高速） |
| `PoC-4a`: Indicators 較正（31 スケール） | 1920x1080・6 フレーム（3 動画各 2 枚） | 最上位 `(scale, x, y)` **6/6 完全一致**、最大スコア差 `2.84e-6` | 平均 `549.72 ms` vs **`514.77 ms`**（1.07 倍高速） |
| `PoC-4b`: Indicators masked NCC | GT 全 87 イベント + 負例 13（計 100 パッチ） | 判定一致 **100/100 (100.0%)**、`ko` 最大差 `0.00147`、`assist` 最大差 `0.00223` | 単スレッド `23.57 ms` vs `25.98 ms` / 8 スレッド **`3.67 ms/patch`**（6.4 倍高速） |

> 注記: `PoC-2` の `masked-a29-m001` t=200.0 では Python・Rust ともに GT IoU が `0.0` で一致しており、これはアルゴリズム自体の既知挙動をそのまま再現した結果である。リリース受け入れゲート `G1`（OBS 5 本）・`G2`（areamap 9/9 SKIP 0）・`G3`（VTuber 67 試合）は Phase 3 の Layer 3 で全件実行する。

### 4.4 `indicators.npz` 埋め込みバイナリ形式（`AEIN0001`）

`allaganeye/video/refs/indicators.npz` の 3 配列（`anchor` 20x42 / `ko` 18x81 / `assist` 15x154、すべて `uint8`、raw payload 4,608 B）を、以下のリトルエンディアン固定バイナリ（総サイズ **4,652 B** = payload 4,608 B + header 44 B）へ変換し、`include_bytes!` で `crates/allaganeye-core` へ埋め込む。

- 先頭: magic `b"AEIN0001"`（8 B）+ エントリ数 `u32`（4 B、値 3）
- 各エントリ: `name_len: u16` + UTF-8 名 + `height: u16` + `width: u16` + 行優先 `uint8` payload（`height * width` B）

PoC で次元・バイト数・min・max・sum の全一致を確認した。PR 3-5 では、元 `.npz` の SHA-256 と埋め込みバイナリのデコード結果の SHA-256 を突合するテストを追加する。

### 4.5 Phase 3 本実装時の性能・精度改善メモ

- 本実装では `rustfft` / `realfft`（SIMD）と `rayon` の採用可否を PR 3-5 で判断し、`indicators-calib` を PoC v2 の 515 ms からさらに短縮する。
- `RGB2GRAY` の AVX2 固定小数点係数および `matchTemplate` の低分散平坦領域ガードは、PR 3-2 / PR 3-5 で Golden Fixture と突合して固定する。

---

## 5. 論点 4: 全 60 Python モジュール + 3 `.npz` + 全 8 CLI サブコマンドの移行マッピングと L5 先行分離

### 5.1 `allaganeye/` 全 63 ファイル移行表

#### パッケージ基盤・CLI・設定（PR 3-1 / PR 3-6 / PR 3-8）

| 現行ファイル | 移行先（予定クレート/モジュール） | 担当 PR |
| --- | --- | --- |
| `allaganeye/__init__.py` | `crates/allaganeye-core` ルート (`CARGO_PKG_VERSION`) | PR 3-1 |
| `allaganeye/__main__.py` | `crates/allaganeye-cli/src/main.rs` | PR 3-6 |
| `allaganeye/cli.py` | `crates/allaganeye-cli` (`clap 4.6.10`) | PR 3-6 |
| `allaganeye/config.py` | `crates/allaganeye-core::config` | PR 3-1 |
| `allaganeye/exceptions.py` | `crates/allaganeye-core::error`（exit `0..=7, 130` 写像） | PR 3-1 |
| `allaganeye/ffmpeg_path.py` | `crates/allaganeye-core::ffmpeg_path` | PR 3-1 |
| `allaganeye/integrity.py` | 既存 `gui/src-tauri/src/integrity.rs` を `crates/allaganeye-core::integrity` へ昇格し単一化 | PR 3-1 |
| `allaganeye/metadata_types.py` | **廃止**（`schemas/metadata.schema.json` + `schemars` / `Zod 4` / `tauri-specta` 契約へ置換） | PR 3-8 |
| `allaganeye/system_info.py` | `crates/allaganeye-core::system_info`（`wmic` + PowerShell `Get-CimInstance` fallback 含む） | PR 3-1 |

#### コマンド層（PR 3-6）

| 現行ファイル | 移行先（予定クレート/モジュール） | 担当 PR |
| --- | --- | --- |
| `allaganeye/commands/__init__.py` | **廃止**（モジュール宣言不要） | PR 3-8 |
| `allaganeye/commands/clips.py` | `crates/allaganeye-cli::commands::clips` | PR 3-6 |
| `allaganeye/commands/debug_brightness.py` | `crates/allaganeye-cli::commands::debug_brightness` | PR 3-6 |
| `allaganeye/commands/detect.py` | `crates/allaganeye-cli::commands::detect` | PR 3-6 |
| `allaganeye/commands/encoder_slots.py` | `crates/allaganeye-cli::commands::encoder_slots`（隠しコマンド維持） | PR 3-6 |
| `allaganeye/commands/export.py` | `crates/allaganeye-cli::commands::export` | PR 3-6 |
| `allaganeye/commands/indicators.py` | `crates/allaganeye-cli::commands::indicators` | PR 3-6 |
| `allaganeye/commands/minimap.py` | `crates/allaganeye-cli::commands::minimap` | PR 3-6 |
| `allaganeye/commands/split_matches.py` | `crates/allaganeye-core::pipeline::split_matches` + `crates/allaganeye-cli::commands::split` | PR 3-2 / PR 3-6 |

#### 検知補助・`detection/`（PR 3-1 / PR 3-5）

| 現行ファイル | 移行先（予定クレート/モジュール） | 担当 PR |
| --- | --- | --- |
| `allaganeye/detection/__init__.py` | `crates/allaganeye-core::detection` | PR 3-1 |
| `allaganeye/detection/format.py` | `crates/allaganeye-core::detection::format` | PR 3-1 |
| `allaganeye/detection/indicator_stage.py` | `crates/allaganeye-core::pipeline::indicator_stage` | PR 3-5 |
| `allaganeye/detection/metadata_writer.py` | `crates/allaganeye-core::detection::metadata_writer`（CAS 衝突 exit 6 + atomic write） | PR 3-1 |
| `allaganeye/detection/migrations.py` | `crates/allaganeye-core::detection::migrations`（pre-0.5.0 互換） | PR 3-1 |
| `allaganeye/detection/progress_emitter.py` | `crates/allaganeye-core::detection::progress` | PR 3-1 |
| `allaganeye/detection/warnings.py` | `crates/allaganeye-core::detection::warnings` | PR 3-1 |

#### 書き出し・切り抜き・ハイライト（PR 3-1 / PR 3-4 / PR 3-5）

| 現行ファイル | 移行先（予定クレート/モジュール） | 担当 PR |
| --- | --- | --- |
| `allaganeye/export/__init__.py` | `crates/allaganeye-core::export` | PR 3-4 |
| `allaganeye/export/clips.py` | `crates/allaganeye-core::export::clips` | PR 3-5 |
| `allaganeye/export/encoder.py` | `crates/allaganeye-core::export::encoder` | PR 3-4 |
| `allaganeye/export/ffmpeg_runner.py` | `crates/allaganeye-core::export::ffmpeg_runner`（3-tier フォールバック維持） | PR 3-4 |
| `allaganeye/export/nvenc_probe.py` | `crates/allaganeye-core::export::nvenc_probe` | PR 3-4 |
| `allaganeye/export/paths.py` | `crates/allaganeye-core::export::paths`（`\\?\` 長パス・CP932/UTF-8 境界） | PR 3-1 |
| `allaganeye/export/pool.py` | `crates/allaganeye-core::export::pool` | PR 3-4 |
| `allaganeye/export/schema.py` | `crates/allaganeye-core::export::schema` | PR 3-4 |
| `allaganeye/export/wire.py` | `crates/allaganeye-core::export::wire`（JSON Lines） | PR 3-4 |
| `allaganeye/highlights/__init__.py` | `crates/allaganeye-core::highlights` | PR 3-5 |
| `allaganeye/highlights/scoring.py` | `crates/allaganeye-core::highlights::scoring` | PR 3-5 |
| `allaganeye/highlights/selection.py` | `crates/allaganeye-core::highlights::selection` | PR 3-5 |

#### 映像処理・画像演算・テンプレート資産（PR 3-1〜3-5）

| 現行ファイル | 移行先（予定クレート/モジュール） | 担当 PR |
| --- | --- | --- |
| `allaganeye/video/__init__.py` | `crates/allaganeye-core::video` | PR 3-1 |
| `allaganeye/video/areamap.py` | `crates/allaganeye-core::video::areamap` | PR 3-3 |
| `allaganeye/video/capture_region.py` | `crates/allaganeye-core::video::capture_region` | PR 3-3 |
| `allaganeye/video/detector.py` | `crates/allaganeye-core::video::detector` | PR 3-2 |
| `allaganeye/video/frames.py` | `crates/allaganeye-core::video::frames`（`FrameSource` 実装） | PR 3-5 |
| `allaganeye/video/gpu_detector.py` | `crates/allaganeye-core::video::gpu_detector` | PR 3-2 |
| `allaganeye/video/indicator_scan.py` | `crates/allaganeye-core::video::indicator_scan` | PR 3-5 |
| `allaganeye/video/indicators.py` | `crates/allaganeye-core::video::indicators` | PR 3-5 |
| `allaganeye/video/presence.py` | `crates/allaganeye-core::video::presence` | PR 3-3 |
| `allaganeye/video/probe.py` | `crates/allaganeye-core::video::probe` | PR 3-1 |
| `allaganeye/video/probe_state.py` | `crates/allaganeye-core::video::probe_state` | PR 3-1 |
| `allaganeye/video/refs/__init__.py` | `crates/allaganeye-core::video::refs`（`include_bytes!` デコーダ） | PR 3-5 |
| `allaganeye/video/refs/indicators.npz` | `crates/allaganeye-core/assets/indicators.bin`（`AEIN0001`, 4,652 B） | PR 3-5 |
| `allaganeye/video/scorebar.py` | `crates/allaganeye-core::video::scorebar` | PR 3-2 |
| `allaganeye/video/splitter.py` | `crates/allaganeye-core::video::splitter` | PR 3-2 |
| `allaganeye/video/vtuber_timeline.py` | `crates/allaganeye-core::video::vtuber_timeline` | PR 3-3 |

#### 廃止対象: 音声モジュール・参照生成ツール（PR 3-8、#865 案 B）

| 現行ファイル | 処置 | 担当 PR |
| --- | --- | --- |
| `allaganeye/audio/__init__.py` | **廃止**（`#865` 廃止合意） | PR 3-8 |
| `allaganeye/audio/extract.py` | **廃止** | PR 3-8 |
| `allaganeye/audio/features.py` | **廃止**（`scipy` 唯一の依存元） | PR 3-8 |
| `allaganeye/audio/matcher.py` | **廃止** | PR 3-8 |
| `allaganeye/audio/refs/__init__.py` | **廃止** | PR 3-8 |
| `allaganeye/audio/refs/fanfare.npz` | **廃止**（`release-build.yml` の integrity victim 参照も更新） | PR 3-8 |
| `allaganeye/audio/refs/war_room.npz` | **廃止** | PR 3-8 |
| `allaganeye/audio/scan.py` | **廃止** | PR 3-8 |
| `allaganeye/tools/__init__.py` | **廃止** | PR 3-8 |
| `allaganeye/tools/regen_audio_refs.py` | **廃止**（`scripts/regen_audio_refs.py` と同時廃止） | PR 3-8 |

上記の一覧で `.py` 60 本と `.npz` 3 件の計 63 ファイルを漏れなく網羅している。

### 5.2 全 8 CLI サブコマンド・`--version`・終了コード契約

`crates/allaganeye-cli` は公開 7 サブコマンド（`split` / `detect` / `debug-brightness` / `minimap` / `export` / `indicators` / `clips`）、隠し 1 サブコマンド（`encoder-slots`）、グローバルオプション `--version` を提供する。終了コード契約（`0`: 正常 / `1`: 一般 / `2`: 入力不正 / `3`: FFmpeg・ffprobe / `4`: 検知失敗 / `5`: 設定値不正 / `6`: CAS 衝突 / `7`: 同梱物欠損 / `130`: Ctrl+C キャンセル）を完全維持する。唯一の変更点は案 B に基づく `--no-audio` オプションの削除である。

### 5.3 L5 OBS 統合への先行分離構造

Phase 3 で `crates/allaganeye-core` を実装する時点から、以下の境界を設けて Phase 4（`#1107`）での二重実装を防ぐ。

- 入力アダプタ trait `FrameSource`: `FfmpegFrameSource`（動画ファイル入力）・将来の `ObsFrameSource`（OBS 生フレーム）・テスト用 `SyntheticFrameSource`。
- ステートフルオンライン検知器: `OnlineMatchDetector`・`OnlineIndicatorDetector`・`AreamapEstimator`・`HighlightScorer` を動画 I/O から分離する。
- 録画並行向け制御パラメータ: プロセス優先度引き下げ・NVENC 予約枠回避・`-c copy` 優先・確定済み時間区間切り抜きを `crates/allaganeye-core` のオプション構造体へ持たせる。

---

## 6. 論点 5: ロードマップ・バージョン割当と `Portable ZIP 哲学` の整合

- **リリース割当**: `docs/release-process.md` のバージョンマトリクスにおいて、`v0.5.0` を **「Rust コア・CLI 一本化（`#1277`）先行 + L5: OBS プラグイン統合（`#1107`）」** として定義する（`#1230`・`#1228` も同リリースに含める）。
- **本体 Portable ZIP**: PyInstaller を廃止し、ネイティブ `allaganeye.exe` + `allaganeye-gui.exe` + FFmpeg LGPLv3 shared 構成へ切り替える。起動経路（`allaganeye.bat` 引数なし = GUI、`allaganeye.bat <args>` = CLI、`allaganeye-gui.exe` 直接 = GUI）と「展開 = インストール、削除 = アンインストール」を維持する。
- **別配布 OBS プラグイン ZIP（`Portable ZIP 哲学` との整合）**: `docs/release-process.md` で Portable ZIP 哲学は評価軸であり合否条件ではないと定義済みである。通常版 OBS は `%ProgramData%\obs-studio\plugins\` への配置を必要とするため例外配置とするが、レジストリ・PATH・自動起動の変更は行わず、フォルダ削除でアンインストールできる性質は維持する。Portable 版 OBS は `<OBS>\plugins\` に展開できるため、完全ポータブル運用と両立する。

---

## 7. 論点 6: `#865` 音声モジュール廃止・`--no-audio` 削除と規約同期

### 7.1 廃止対象と破壊的変更の範囲

- 廃止対象（PR 3-8）: `allaganeye/audio/`（8 ファイル）、`allaganeye/tools/regen_audio_refs.py`、`scripts/regen_audio_refs.py`、`scipy` 依存、`tests/test_audio_*.py`（5 本）、`tests/scripts/poc_vtuber_timeline/fanfare_scan.py`、`pyproject.toml` の `real_audio_scan` マーカー。
- `--no-audio` 削除および `fanfare.npz` / `AUDIO_FROZEN` 撤去に伴う波及更新先:
  - **PR 3-6**: `crates/allaganeye-cli` の `split` / `detect` から `--no-audio` を受理しない設計とする（未知オプションとして exit 2）。Layer 2 Differential Oracle から `--no-audio` ケースを明示除外する。
  - **PR 3-7**: `gui/src-tauri/src/lib.rs` の `no_audio` フィールドと `--no-audio` 引数送出（および関連 Rust テスト）を削除する。
  - **PR 3-8**: 以下の schema・GUI・テスト・スクリプト・ドキュメントを同時更新し、Phase 6 の `CHANGELOG.md`（`v0.5.0`）へ **Breaking Changes** として明記する。
    - スキーマ / GUI 型・fixture: `schemas/metadata.schema.json`、`gui/src/types/metadata.schema.ts`、`gui/src/types/metadata.schema.test.ts`、`gui/src/types/metadata.generated.ts`、`gui/src/data/sampleMetadata.ts`（および関連 GUI テスト約 16 ファイル）
    - `AUDIO_FROZEN` コメント / `fanfare.npz` 参照: `gui/src/state/appStateStore.ts`、`gui/src/utils/detection.ts`、`gui/src-tauri/src/integrity.rs`、`gui/src/lib/globalErrorListener.ts`、`gui/src/lib/globalErrorListener.test.ts`
    - スクリプト / Pester: `scripts/e2e/prepare_workflow.py`、`scripts/tests/build-portable-zip.Tests.ps1`
    - ドキュメント: `docs/cli-spec.md`、`docs/ui-interaction-spec.md`、`docs/metadata-spec.md`、`docs/output-spec.md`、`docs/system-architecture.md`、`docs/testing-guide.md`、`AGENTS.md`、`docs/design-overview.md`

### 7.2 後方互換と旧キャッシュ事故防止

- **移行期間の `no_audio` 出力契約（schema 整合）**: 現行の `schemas/metadata.schema.json` と `gui/src/types/metadata.schema.ts` は `no_audio` を **required `boolean`** として要求している。したがって、**PR 3-6 では Python Oracle・Zod・Layer 2 対照との整合を保つため新規 `metadata.json` に `detection_params.no_audio: false` を出力し、PR 3-8 で schema（任意項目化）・Zod・生成 TS・GUI fixture を同一 PR で更新したうえで新規出力からの省略（または `false` 廃止）へ切り替える**。読み込み時は pre-0.5.0 の `metadata.json` に `no_audio` が存在しても受理し、エラーにしない（M7 維持）。
- **`.detection_cache.json` の衝突防止**: PR 3-1 / PR 3-2 で Rust 実装のキャッシュバージョン定数を更新し、pre-0.5.0 の Python キャッシュをサイレント再利用しないようにする。

---

## 8. Cargo Workspace 配置（案 A）と `pyproject.toml` 残置形

### 8.1 ルート統合 Cargo Workspace（PR 2-3 で構築）

リポジトリ直下に `Cargo.toml`（`[workspace]`、`members = ["gui/src-tauri", "crates/allaganeye-core", "crates/allaganeye-cli"]`、`resolver = "2"`）と単一 `Cargo.lock` を置く。Phase 4（PR 4-2）で OBS プラグインクレートをメンバーへ追加する。

- **`cargo-audit` 2-pass 維持**: `repo root` に `.cargo/audit.toml` を置かない規約（vulnerability 検査への ignore 混入防止）を維持するため、Pass 1 はリポジトリ直下で `cargo audit --file Cargo.lock`、Pass 2 は `gui/src-tauri` で `cargo audit --file ../../Cargo.lock --deny warnings` を実行する（`gui/src-tauri/.cargo/audit.toml` を唯一の ignore 台帳として維持する）。
- **スキャナ・依存更新同期（PR 2-3）**: `osv-scanner` は `--lockfile=Cargo.lock --config=gui/src-tauri/osv-scanner.toml` へ、`.github/dependabot.yml` の `cargo` は `directory: "/"` へ更新する。あわせて `.github/workflows/security-audit.yml` の `pull_request.paths`（`Cargo.{toml,lock}` および `crates/*/Cargo.toml` 追加、`gui/src-tauri/.cargo/audit.toml` 維持）、`scripts/check_version_consistency.py`・`tests/scripts/test_check_version_consistency.py`（`Cargo.lock` 参照先）、`.github/workflows/ci.yml`・`.github/pull_request_template.md`・`.agents/skills/release/SKILL.md`・`docs/ci-security-audit.md` を同時更新する。
- **スコープガード同期（PR 2-3）**: `scripts/check_scope.py`・`.github/scripts/check-pr-checklist.js`・`docs/issue-policy.md` の 3 箇所を同時更新して `crates/` とルート `Cargo.{toml,lock}` を登録する。

### 8.2 PR 3-8 後の `pyproject.toml` 残置形（ガード専用化）

- **削除**: `[build-system]`・`[project.scripts]`・`[tool.setuptools.packages.find]`・`[tool.setuptools.package-data]`（`allaganeye.audio.refs` / `allaganeye.video.refs`）・製品 runtime 依存（`numpy` / `typer` / `click` / `scipy` / `opencv-python-headless`）・`datamodel-code-generator>=0.25`・`real_audio_scan` マーカー・`scripts/installer/requirements-pyinstaller.txt`・`constraints.txt` の `black` / `isort`。
- **残置**: `[project]` のメタ情報（`name` / `version` — `scripts/check_version_consistency.py` の検査対象として維持、`requires-python` / `optional-dependencies.dev`）・`[tool.ruff]`・`[tool.ty]`・`[tool.pytest.ini_options]`（`keep-repo-guard` 36 本と `keep-blackbox-gt` 13 本の実行用）。CI の `pip install` は `[build-system]` 削除に合わせて非編集インストールまたは dev 依存ファイル方式へ切替え、`tests/test_dependency_pins.py` の runtime 依存アサーションも PR 3-8 で同期する。
- **コード生成置換**: `scripts/codegen/generate.py --py` を廃止し、`schemas/metadata.schema.json` から `schemars` / `Zod 4` / `tauri-specta` で契約を検証する。

---

## 9. Phase 分割・切り戻し条件・受け入れ検証計画

### 9.1 実行順序と完了条件

| PR | 内容 | 主な検証ゲート |
| --- | --- | --- |
| PR 2-0a / 2-0b | Tauri 2.13.1・`#1170` 再計測・npm / `@mizchi/mutator 0.5.9`・`oxlint`/`oxfmt`・TS 7.1.2・React Compiler 試験 | GUI 5 点チェック・`security-audit.yml`・WSL GUI E2E |
| PR 2-1 / 2-1b / 2-2 | `lib.rs` 分割 + doc-drift 改修、`tauri-specta`（非互換時は `ts-rs`）、GUI 肥大 4 画面からの純粋関数抽出 | `doc-tauri-commands-drift`・`check_doc_code_refs.py`・GUI E2E・mutation `FRESH` |
| PR 2-3 | ルート統合 Workspace、Rust テスト基盤、Oracle ハーネス、`check_test_migration_ledger.py` 新設 | `cargo nextest`・pin test・guard 3 点セット |
| PR 3-1〜3-5 | 共通基盤 → 検知/分割 → 配信/minimap → 並列 export → highlights/clips（L5 分離構造込み） | Layer 1 Oracle + `proptest` + Windows 実動画 `G1〜G7` parity（`G7` = `G1–G3` 回帰含む） |
| PR 3-6 | `crates/allaganeye-cli` 全 8 サブコマンド + `--version`（`--no-audio` 除外）+ `check_feature_announcement.py` 切替 | Layer 2 Differential Oracle 全通過 + `assert_cmd` / `insta` |
| PR 3-7 | Tauri GUI を Rust バイナリへ切替（`no_audio` 引数送出削除含む） | WSL GUI E2E + Windows 実機確認 |
| PR 3-7b | FFmpeg `9.1` vs `8.1.x` Windows 実機比較と SHA256 4 箇所同期 | `G1〜G7` 再実行 + Pester |
| PR 3-8 | 製品 Python・PyInstaller・音声モジュール・`--no-audio` 廃止、CI/ruleset/doc/Portable ZIP 更新 | Layer 4 台帳未消化 0 件 + `check_python_retirement_sweep.py` + `G8〜G10` + Codex 監査 |

### 9.2 切り戻し条件

- **PR 3-1〜3-7**: `allaganeye/` が Oracle として無傷で残存しているため、いずれかの層で `G1〜G7` 未達や性能退行が解消できない場合は、該当 PR の revert または GUI 呼び出し先の Python CLI への差し戻しで即座に復旧できる。
- **PR 3-8（不可逆境界）**: Layer 4 台帳未消化 0 件・`G1〜G7` Rust 全通過・PR 3-7 の Windows 実機確認・ruleset 変更順序（workflow 先行反映 → ruleset 更新）が 1 つでも未達成の場合は PR 3-8 に進まない。

## 10. 関連

- 親トラッキング: `#1279`
- 設計元 issue: `#1277`
- 音声凍結方針: `#865`
- 移行台帳: [`2026-12-20-pytest-migration-ledger.json`](2026-12-20-pytest-migration-ledger.json)
- 公開 doc 同期先: [`docs/release-process.md`](../../release-process.md)・[`docs/design-overview.md`](../../design-overview.md)・[`docs/spec-index.md`](../../spec-index.md)・[`AGENTS.md`](../../../AGENTS.md)
