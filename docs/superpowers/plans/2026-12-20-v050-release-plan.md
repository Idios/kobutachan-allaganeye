# v0.5.0 リリース開発計画（Rust コア・CLI 一本化 + L5 OBS 統合 + OSS 刷新）

> **For agentic workers:** REQUIRED SUB-SKILL: Use `impact-converge` and `executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. When implementation or testing reveals ripples, return to this plan's Ripple Log and update the task ledger before editing affected files.

**Goal:** `v0.5.0` までに、製品 Python 層および PyInstaller を廃止してコア処理と CLI を Rust へ一本化し（`#1277`）、その Rust コア上に L5 OBS プラグイン統合（`#1107`、別配布・録画並行・自動 E2E・導入ドキュメント付き）を構築し、ハイライト拡張（`#1228`）・外部レビュー繰り越し（`#1230`）・OSS 刷新・Python Oracle 無退行テスト移行・ドキュメント保守を完了して出荷する。

**Architecture:** `develop-0.5.0`（基準 commit: `35dbd6b`）上で開発基盤とテスト/Oracle ハーネスを先行整備し、移行期間中は `allaganeye/` を仕様凍結した Oracle（正解参照実装）として保持しながら `crates/allaganeye-core`・`crates/allaganeye-cli` へ段階的に移植する。Rust 一本化と製品 Python 廃止（PR 3-8）を完了させた後に、L5 OBS プラグインおよび `#1230`・`#1228` を単一実装で仕上げる。

**Tech Stack:** Rust (`rustc 1.100.1` / `cargo`), Tauri `2.13.1`, React `19.3.1`, TypeScript `7.1.2`, Vite `8.4.4`, Zustand `5.1.0`, Zod `4.6.7`, Oxlint `1.98.0` / Oxfmt `0.83.0`, `@mizchi/mutator 0.5.9`, `tauri-specta =2.0.0-rc.30`, `cargo-mutants 27.1.0`, `proptest 1.12.0`, `assert_cmd 2.2.2`, `insta 1.49.0`, `cargo-nextest 0.9.154`, `rumdl v0.4.2`, Astral `ty 1.5.0`, Ruff `0.17.8`, FFmpeg `9.1` vs `8.1.x`（段階実機評価）, OBS Studio `33.0.3` 相当。

**Base Commit:** `35dbd6b726820298174401973aa6c90a465b31a2` (`origin/develop-0.5.0`, `v0.4.1` 同期済み)

## Global Constraints

- **Iron Law 1（受け入れ条件全件検証）**: 各 PR・issue クローズ時に受け入れ条件と対応 diff / test を一件ずつ突合する。
- **Iron Law 2（3 件以上の bulk 操作事前確認）**: 3 件以上の issue 作成・編集・ラベル変更・クローズ等は、サンプル 1 件提示と 3 択（「全件 OK / 個別調整 / やめる」）で事前承認を得る（P0-2 と P0-3 の新規起票合計 4 件および既存 issue 操作を含む）。
- **Iron Law 3（無記録な変更拡大禁止）**: 直接の波及は本計画書の Ripple Log へ記録してから修正し、無関係な改善は別 issue へ分ける。
- **Iron Law 4（自動クローズキーワード禁止）**: PR 本文・コミットメッセージでは `Refs #N` のみを使い、`Closes` / `Fixes` / `Resolves` を書かない。
- **Iron Law 5（曖昧点の独断禁止）**: 方針が割れる判断点（Cargo Workspace 配置・`pyproject.toml` 残置形・`Portable ZIP 哲学` の扱い等）は推奨付きの多肢選択で確認する。
- **Iron Law 6（検証後 PR 作成）**: 変更 path に応じた自動チェック・Pre-flight Step 1〜4・実機検証（WSL2 GUI E2E / Windows 実動画・実 OBS）を実施してから PR を作成する。`gui/src/**` や `mutator.config.ts` を変更する各 PR は、マージ直前の最終コミット前に 1 回だけ mutation 台帳更新とスクショ再撮影を完了させる（`gui-artifact-finalize-once`）。
- **PR 規模基準（Stage 1）**: テスト・生成物・台帳・計画/アーカイブ/監査文書および削除行を除いた実質対象ファイル数 `<= 30`、実質追加行数 `<= 1,000` を各 PR の目安とし、超過時は sub-PR 分割または `--allow-large` の承認理由を記録する（横断変更は `--allow-multi-scope`）。
- **二拠点分担（WSL2 + Windows）**: 日常実装・unit test・GUI E2E・mutation testing は WSL2、実動画 GT・GPU・OBS 実機・Portable ZIP ビルド / Pester は Windows で実施する（`docs/l2-workflow.md` §二拠点並列開発）。
- **ブランチ保護 ruleset 変更順序**: `required-status-checks` の必須ジョブを変更するときは、先に workflow 側を更新して対象ブランチへ反映し、その後に ruleset を更新する。
- **OBS 録画フレームドロップ 0 最優先**: 録画並行処理では OBS のレンダースレッドとエンコーダ帯域を保護し、満杯時即 drop および外部プロセス隔離（または案 3b の録画終了直後切り抜き）で録画破綻を防ぐ。
- **一次レジストリ実測必須**: 依存バージョン調査では Web 検索要約だけで確定せず、公式 API / レジストリ（`gh api`・`npm view`・`crates.io` API・`pypi.org` JSON・公式ページ）で実測確認する。`PR 0-4`・`PR 2-0a` 着手直前に最新安定版と互換性を再確認する。
- **日本語文章ルール**: 利用者行為は能動態・自動処理は受動態で書き、箇条書き・表セル・見出し以外で体言止めを使わず、`AGENTS.md` §文章の書き方の禁止語・抽象語を避ける。

## Review Focus

- **OpenCV 12 演算・HSV `S/V` 丸め・`Sobel`・`INTER_AREA`・`BORDER_REFLECT` の数値差**: `detector.py` は `hsv[:, :, 1]`（S）と `hsv[:, :, 2]`（V）のみを読み（H チャンネルは未使用）、`BGR2GRAY` / `RGB2GRAY` 輝度係数と `Sobel(CV_64F, ksize=3)` を使う。`indicators.py` は `INTER_AREA` と `BORDER_REFLECT` を使う。PR 1-1 PoC・Layer 1・Layer 3 で数値差と実動画精度を固定する。
- **製品 Python 廃止時の ruleset・CI・コード生成・ガード破損**: `ci.yml` の `python` ジョブ名を先に消すと全 PR がマージ不能になり、`security-audit.yml`・`release-build.yml`・`check_declarations.py`・`check_feature_announcement.py`・`scripts/codegen/generate.py` も Python 前提で壊れる。PR 2-3 で Workspace 配置を確定し、PR 3-8 で §6.1 の全対象を同時更新する。
- **OBS 録画との GPU / NVENC 競合・録画中ファイルロック**: 録画中に MP4 の `moov` 未確定や NVENC 上限競合が起きると録画ドロップまたは切り抜き失敗を招く。PR 4-1 で案 3 / 案 2 を実測比較し、安全側フォールバック案 3b を同一設計へ組み込む。
- **FFmpeg 9.1 の NVIDIA ドライバ要件（610+）と baseline 変動**: 旧ドライバ環境で NVENC が動作しなくなるため、PR 3-7b で Windows 実機の G1〜G7 再現性と `libx264` フォールバックを比較し、採用版を確定する。
- **`lib.rs` 分割と `tauri-specta` 導入による doc-drift / 除外リスト破損**: `doc-tauri-commands-drift` と `check_doc_code_refs.py` C3 は `lib.rs` 単一ファイルに固定されており、`check_phase_split_thresholds` は `check_scope.py` と `check-pr-checklist.js` の除外配列一致を強制する。PR 2-1 と PR 2-1b で関連ガードを同一 PR で更新する。

## Ripple Log (波及・追加修正ログ)

| Date | Origin | Discovered Ripple | Ledger Update / Action | Status |
| --- | --- | --- | --- | --- |
| 2026-12-20 | Pre-flight | `docs/declaration-catalog.md` の 5 行と `scripts/check_feature_announcement.py` が `allaganeye/*.py` / `typer` に依存している | §6.1・PR 3-6・PR 3-8 へ改修計画を組み込み済み | `open` |
| 2026-12-20 | Pre-flight | `ci.yml` の `doc-tauri-commands-drift` が `lib.rs` 単一ファイル走査のため分割で壊れる | §6.1・PR 2-1 へ全 `.rs` 走査化を組み込み済み | `open` |
| 2026-12-20 | Pre-flight | `crates/` や OBS プラグイン用ディレクトリ追加時に `scripts/check_scope.py` と `docs/issue-policy.md` の未更新で `unknown path` exit 1 が発生する | PR 2-3・PR 4-2 へ同時更新を組み込み済み | `open` |
| 2026-12-20 | 俯瞰レビュー (`F1`–`F3`) | `G1〜G9`/`M1〜M9` の既存番号衝突と未定義、Cargo Workspace / `release-build.yml` / `security-audit.yml` / `dependabot.yml` / `metadata-schema` / `pyproject.toml` / `check_declarations.py` 内部依存の記載漏れ、ベースライン実測誤記（30 Tauri command / 8 CLI subcommand / 12 OpenCV 演算 / HSV S・V / 22,548 行 / 2,862 関数 / 72 非テスト TS ファイル）が判明した | §2.1・§4.2・§5.1・§6.1・§8（PR 2-3 / 3-6 / 3-8）・§9（v0.5.0 ゲート定義表 `G8–G12` / `M8–M11`）へ反映済み | `done` |
| 2026-12-20 | 俯瞰レビュー (`F4`–`F9`) | Phase 6 の mutation 1 回化記述と毎 PR `mutation-baseline` の矛盾、`check-pr-checklist.js` 同期漏れ、`PR 0-4`/`2-0b`/`2-1`/`3-7b`/`4-4` の周辺更新漏れ、新規ガード 3 点セット・台帳登録漏れ、`AGENTS.md`（400/400）・`l2-workflow.md`（748/750）の行数余白ゼロ、大規模 PR の境界監査・分割方針、`triage 入力 4 系統`・`release` Step 0a-2 / 0c-2・`Portable ZIP 哲学` 整合、`tauri-specta` RC とメジャー更新束ねリスクが判明した | Global Constraints・§2.2・§4.2–4.3・§6.1–6.2・§7・§8・§9 へ反映済み | `done` |
| 2026-12-20 | 俯瞰レビュー (`F10`–`F14`) | `D3` の `#951` 記載漏れ、`constraints.txt`（`black`/`isort`）と `real_audio_scan` マーカー整理漏れ、`actions/checkout` タグ形式明記、`indicators.npz` 記述精密化、重複説明の圧縮が判明した | `D3`・§2.1・§4.1・§6.2・§8 へ反映済み | `done` |
| 2026-12-20 | PR 1-1 実測・俯瞰レビュー | `cb7f167` 時点で `allaganeye/` `.py` 行数 `22,564`、`tests/` `107` テストファイル（AST `2,870` 関数、`36/13/46/12`）+ 補助 `21` ファイルへ更新され、`keep-*` 側の `allaganeye` import 分離対象が判明した | PR 1-1 spec（`2026-12-20-rust-core-cli-unification-design.md`）および `2026-12-20-pytest-migration-ledger.json` を最新集計として参照する | `done` |
| 2026-12-20 | PR 2-0a 実測 | Rust 側（`libc 0.2.192`・`windows`/`windows-core` `0.62.2` 単一統一・`tower-http 0.7.1` 両立 / `reqwest 0.13.2` 経由 `0.6.8` 推移残存・`#1170` 既知 10 件すべてが `osv-scanner` および CI `cargo-audit` 2-pass 上で解消）に加え、`Release/build` の `tauri build` が Rust/npm マイナー版一致を強制し、さらに `package.{json,lock}` 変更が `mutation.mjs` の `config.hash` を `STALE` にするため、Idios 承認のもと PR 2-0a2（npm 安定版 + `@mizchi/mutator 0.5.9`）を PR `#1298` へ統合して全量 mutation を 1 回で実施した。`jsdom 31.3.0` は CSS シリアライズ丸め（`0.048`→`0.047`）で `FrameStrip.test.tsx:166` のみ失敗したため `29.0.2` へ据え置いた（`jest-axe 11.0.0`・`@testing-library/jest-dom 8.0.0`・`vitest 5.1.2` で `axe` タイムアウト解消・28s→9.23s） | `gui/src-tauri/.cargo/audit.toml`・`gui/src-tauri/osv-scanner.toml` を ignore 0 件へ更新し、`security-audit.yml`・`docs/ci-security-audit.md`・`gui/package.{json,lock}`・`gui/mutation-baseline.json`（`@mizchi/mutator 0.5.9` `mode=full`: 10,406 mutants / `score: 84.2%` / `Survived 926`）を同期した（PR `#1298` マージ後に `#1170` を `close-issue` で扱う） | `done` |
| 2026-12-20 | PR 2-0b 実測 | `oxlint 1.98.0`（114ms、`#643` 6 パターン red test 6 error 検出）・`oxfmt 0.83.0`（`src-tauri/` 除外後 190 ファイル中 106 ファイル差分、`gui/src/**` 一括整形は `mutation.mjs` pre-gate を誘発するため未実施・CI 非組込）・`typescript 7.1.2`（0.472s、`mutator-typecheck` 単体 OK）により npm 依存を `-107` パッケージ削減し `overrides` を撤去した（`npm audit` / `osv-scanner` ともに 0 件）。React Compiler は `oxc-transform-react 0.163.0` が実験版かつ peer range 外、Babel 版も `mutator` カバレッジ欠落（`HelpTip.tsx` 単体 `NoCoverage 78` 件）・ビルド 7.3 倍低下（342ms→2.51s）・+33.37 kB のため見送り（defer）に決定した | 設定・関連 doc・`check_scope.py` コメント・テストを同期し、React Compiler は不採用として `vite.config.ts` を維持した。全量 mutation（`@mizchi/mutator 0.5.9` + `TS 7.1.2`）は 30m25s（`1811.5s`、TS 6 比 -35% 短縮）で完了し、`10,406` mutant・`Killed 5358 / Survived 926 / NoCoverage 84 / CompileError 3891 / score: 84.2%` で TS 6 と完全一致した（`gui/mutation-baseline.json` `FRESH`） | `done` |
| 2026-12-20 | PR 2-1 着手前調査 | `gui/src-tauri/src/lib.rs` は 9,365 行（本番 5,390 行 + 単体テスト 3,975 行）であり、`cli_runner` 単一ファイルは約 4,700 行になる。また `gui/src-tauri/src/process_util/mod.rs` の 8 件の `include_str!("../lib.rs")` と `other_tauri_modules_have_no_production_command_spawns` が `lib.rs` 単一ファイル前提になっている | Idios 承認のもと PR 2-1 を 2 PR（`PR 2-1-1`: PR `#1300` マージ済み、`PR 2-1-2`: `lib.rs` を 165 行へ縮小し 7 モジュール / 12 ファイル構成へ分割、`--allow-large` 承認）へ分割して実施した | `done` |
| 2026-12-20 | PR 2-1b 実測 | `tauri-specta =2.0.0-rc.30` は Tauri 2.13 の command metadata を `collect_commands!` で直接参照するため `#[specta::specta]` 属性が不要であり、生成された `gui/src/types/tauri-bindings.generated.ts` は `tsc 7.1.2` をエラー 0 件・`@ts-nocheck` なしで通過した。また `specta` の既定 `f64` 表現は JSON の NaN/Infinity 序列化に合わせて `number | null` になり、`gui/src/types/tauri-bindings.generated.ts` は `check_scope.py`・`check-pr-checklist.js`・`docs/l2-workflow.md`（748/750 行維持）・`gui/mutator.config.ts`・`gui/.oxlintrc.json`・`gui/.oxfmtrc.json`・`image/screenshot-manifest.json`（`source_exclude` + `NON_RENDERING_SOURCES`）・`docs/declaration-catalog.md`・`ci.yml`・`check_tauri_commands_drift.py`（3 者突合）への同時登録が必要だった | 23 構造体へ `#[derive(specta::Type)]` を付与し、`lib.rs` で debug（30 件）/ release（29 件）builder を配線して TS bindings・3 者 drift 検査・CI 鮮度検査・除外リスト・スクショ manifest・関連 doc を同期した（PR `#1302` マージ済み） | `done` |
| 2026-12-20 | PR `#1302` 完了後（Idios 指示） | 既存 `gui/src/` に未処理 mutation サバイバー 1,010 件（`Survived 926` + `NoCoverage 84`、47 ファイル）が残存しており、`v0.5.0` 開発中の解消が必要と確定した | `#1303` を起票し、Phase 5 末尾（`PR 5-3`）および Phase 6 出荷前条件へ追加済み | `done` |
| 2026-12-20 | PR 2-2 実測 | 肥大 4 画面（`ClipsScreen` 1,353→1,106 / `MinimapScreen` 1,190→1,090 / `ExportScreen` 1,151→973 / `DetectingScreen` 1,027→729）から純粋計算・整形ロジックを `gui/src/utils/` の 3 モジュール（`clipsHelpers.ts` 278 行・`batchProgress.ts` 267 行・`detectProgress.ts` 233 行、単体テスト 3 本追加）へ抽出した。`MinimapScreen` → `ExportScreen` の画面間 import（`deriveDefaultOutDir`）も解消し、各画面の既存テスト互換のため re-export を維持した | 画面・新設 utils・テスト・スクショ digest（描画変更なしのため `sources_sha256` のみ再 baseline）を同期した | `done` |
| 2026-12-20 | PR 2-3a 実装 | ルート統合 Cargo Workspace（案 A: `gui/src-tauri`・`crates/allaganeye-core`・`crates/allaganeye-cli`、単一 `Cargo.lock`・`[workspace.package]`・`proptest 1.12.0` / `assert_cmd 2.2.2` / `predicates 3.1.4` / `insta 1.49.0`・`cargo-nextest 0.9.154`）を構築し、規模・version・dependabot・security-audit（fail-closed lockfile 解決）・CI・Release・build/E2E/cleanup スクリプトと関連 doc を同期した | `PR 2-3a` で Workspace と Rust テスト基盤・ガード同期を先行し、Oracle ハーネス・移行台帳ガード・GT 切替は `PR 2-3b` へ分割する（`origin/main` の日次 `security-audit.yml` は `v0.5.0` マージまで旧 `gui/src-tauri/Cargo.lock` 参照を維持） | `done` |
| 2026-12-20 | PR 2-3b 実装 | Layer 4 移行台帳ゲート（`scripts/check_test_migration_ledger.py` + CI `python` + `declaration-catalog.md` 40/40 + pin test）、Layer 1/2 Oracle ハーネス（`scripts/oracle/{common,diff_cli,generate_golden}.py` + `tests/fixtures/oracle/README.md`）、`G1〜G7` バイナリ切替ハーネス（`tests/cli_harness.py`）、`testing-guide.md`・`review-pr/SKILL.md`・`pull_request_template.md` を整備し、移行台帳 JSON を実ファイル集合（111 テスト / 22 補助）へ同期した | `PR 2-3`（`2-3a` / `2-3b`）で Phase 2 を完了し、次は Phase 3（`PR 3-1` 共通基盤 Rust 移植）へ進む | `done` |
| 2026-12-20 | PR 3-1a 実装 | 共通基盤 1/3 として `error`（exit 1..7, 130・UTF-8 安全 `truncate_stderr_tail`・`verbose_detail`）・`config`（`DETECTION_CACHE_VERSION=5`・`no_audio` 除外・`NaN`/`Inf` 拒否）・`export::paths`（Windows `\\?\` / UNC / UTF-16 長さ判定 / 非 UTF-8 `OsString` 保持 / POSIX errno 123 誤分類修正）・`integrity`（`gui/src-tauri/src/integrity.rs` から昇格 + re-export shim + `check_cli`）を `crates/allaganeye-core` へ実装し、`proptest` / 統合テスト群を追加して `cargo-mutants` で検証した | `--allow-large` なしで実質追加行数 1,000 行以内に収めるため、`foundation_3_1a` の Layer 1 黄金フィクスチャと生成器（`gen_foundation.py` 等 5 ファイル）は `PR 3-1a2` へ分離した（ローカル検証済み）。`Cargo.lock` は外部依存の追加・版更新なし。移行台帳は対象 4 ファイル（`test_config.py` / `test_exceptions.py` / `test_integrity.py` / `test_path_schema_contracts.py`）を `PR 3-1a2` 完了まで `in-progress` に設定した。次は `PR 3-1a2`（黄金フィクスチャ）および `PR 3-1b`（detection infrastructure） | `done` |
| 2026-12-20 | PR 3-1b 実装 | 共通基盤 2/3 として `detection::{format,migrations,warnings,progress,metadata_writer}` を `crates/allaganeye-core` へ実装し、退避していた `foundation_3_1a` と新設 `detection_3_1b` の Layer 1 黄金フィクスチャ・生成器（`gen_foundation.py` / `gen_detection.py`）を `--allow-large` なしで同梱した（`integrity::iso8601_now` を `pub(crate)` で共有し、時刻整形の重複を排除） | `gen_detection.py` 初回実行で一時ディレクトリパスの混入による drift を `--check` が検知したため、決定的な `error_contains` / `include_payload=False` へ修正した。移行台帳は 5 ファイル（`test_config.py` / `test_integrity.py` / `test_migrations.py` / `test_warnings.py` / `test_progress_emitter.py`）を `ported` へ昇格した。次は `PR 3-1c`（`ffmpeg_path` / `video::{probe_state,probe}` / `system_info`） | `done` |
| 2026-12-21 | PR 3-1c1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-1c` を `PR 3-1c1`（`ffmpeg_path`・`video::{probe_state,probe}`）と `PR 3-1c2`（`system_info`）へ分割し、`PR 3-1c1` と Layer 1 黄金フィクスチャ `probe_3_1c1.json`・生成器 `gen_probe.py`・`proptest` / サブプロセス timeout テストを実装した | 移行台帳は 3 ファイル（`test_ffmpeg_path.py` / `test_probe_state.py` / `test_probe.py`）を `ported` へ昇格した。`system_info.rs` は退避済みで、次は `PR 3-1c2` | `done` |
| 2026-12-21 | PR 3-1c2 実装 | `PR 3-1` の最終 4/4 として `system_info`（`df -kP` の `%` 列基準パース・`/proc/meminfo` の `kB` 必須化・Windows ドライブ文字の `[A-Za-z]:` 厳密検証・注入 runner による `wmic` → PowerShell `#860` fallback テスト）と Layer 1 黄金フィクスチャ `sysinfo_3_1c2.json`・生成器 `gen_sysinfo.py`・`proptest` テストを実装した | 移行台帳は 2 ファイル（`test_gpu_probe.py` / `test_system_info.py`）を `ported` へ昇格した（単独の `PR 3-1` 対象 10 ファイル完了。`test_exceptions.py` と `test_path_schema_contracts.py` は後続 PR へ継続）。次は `PR 3-2`（検知・分割コア） | `done` |
| 2026-12-21 | PR 3-2a1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2a` を `3-2a1`（純粋画像演算・`CaptureRegion` 契約型）と `3-2a2`（純粋 scorebar 評価、scratch 退避済み）へ分割した。OpenCV `cv2.cvtColor(..., BGR2GRAY/RGB2GRAY)` との突合で `(9798*R + 19235*G + 3735*B + 16384) >> 15` が 40,000/40,000 完全一致（`max_diff = 0`）することを実測確認し、Layer 1 黄金フィクスチャ `image_capture_3_2a1.json`・生成器 `gen_image_capture.py`・`proptest` テストを実装した | 移行台帳の `tests/test_capture_region.py` を `in-progress` へ更新した（`test_scorebar_v2.py` は `PR 3-2a2` で更新予定）。次は `PR 3-2a2`（`scorebar_eval`）→ `PR 3-2b`〜`3-2e` | `done` |
| 2026-12-21 | PR 3-2a2 実装 | 退避していた `scorebar_eval.rs`（V1/V2 判定・水平範囲検出・emblem 指標・多数決・static MAD）を `crates/allaganeye-core` へ実装し、専用生成器 `gen_scorebar_eval.py`・Layer 1 黄金フィクスチャ `scorebar_eval_3_2a2.json`・境界/異常系/`proptest` テストを追加した | 移行台帳の `tests/test_scorebar_v2.py` を `in-progress` へ更新した（`hires` probe と context I/O は `PR 3-2c` で完了予定）。次は `PR 3-2b`（`FrameSource` trait・`detector_alg`・`OnlineMatchDetector`・`splitter`） | `done` |
| 2026-12-21 | PR 3-2b1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2b` を依存順の `3-2b1`（`detector_alg`・`OnlineMatchDetector`）と `3-2b2`（`probe` byte 抽出・`frame_source`・`splitter`、scratch 退避済み）へ分割した。`MatchBoundary`・`DetectionStats`・CPython `Fraction.limit_denominator(10000)` 相当の `resolve_fps_rational`・VFR 検知付き `sample_chunk_frames`・領域統合/遷移拡張/パディング/セグメント抽出・`OnlineMatchDetector`・Layer 1 黄金フィクスチャ `detector_alg_3_2b1.json`・生成器 `gen_detector_alg.py`・`proptest` を実装した | 移行台帳の `tests/test_detector.py` を `in-progress` へ更新した（`test_splitter.py` は `PR 3-2b2` で `ported` へ昇格予定）。次は `PR 3-2b2` | `done` |
| 2026-12-22 | PR 3-2b2 実装 | 退避していた `probe.rs` raw-bytes runner（`BinaryCommandOutcome` / `run_command_bytes_with_timeout`）・`frame_source.rs`（`FrameSource` trait / `FfmpegFrameSource` / `SyntheticFrameSource`）・`splitter.rs`（`SplitOptions` / `split_timeout_secs` / `build_ffmpeg_split_args` / `ffmpeg_split_with_bin` / `split_video_with_bin` / `split_video`）を実装し、空 `boundaries` での `find_ffmpeg` 呼び出し省略・500 文字固定の `split_stderr_tail`・`height == 0` 先行ガードを反映した。Layer 1 黄金フィクスチャ `splitter_3_2b2.json`・生成器 `gen_splitter.py`・`tests/test_splitter.py` 全 12 件相当の移植テスト・`proptest`・`cargo-mutants` 検証を追加した | 移行台帳の `tests/test_splitter.py` を `ported` へ昇格した。次は `PR 3-2c`（`gpu_detector`・`scorebar` I/O） | `done` |
| 2026-12-22 | PR 3-2c1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2c` を `3-2c1`（`gpu_detector`）と `3-2c2`（`scorebar` I/O）へ分割し、`gpu_detector.rs`（vendor/decoder テーブル・`select_gpu_vendor`・`classify_gpu_usage`・`plan_gpu_chunks`・`build_gpu_chunk_args`・deadlock 回避 watchdog 付き `decode_chunk_*`・`scan_gpu_*`）・Layer 1 黄金フィクスチャ `gpu_detector_3_2c1.json`・生成器 `gen_gpu_detector.py`・`tests/test_gpu_detector.py` の 48/49 件相当移植テスト・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_gpu_detector.py` を `in-progress` へ更新した（残 1 件の `detect_match_boundaries` GPU→CPU fallback は `PR 3-2d` で完了予定）。次は `PR 3-2c2`（`scorebar` I/O） | `done` |
| 2026-12-22 | PR 3-2c2 実装 | `scorebar.rs`（`resolve_workers*`・`ScorebarMethod`・`ScorebarLocalizer`・`probe_scorebar_context` 並列プローブ/V2→V1 遅延 fallback・`classify_blackout` OBS/localize・再プローブ `#524`・static screen override `#201`・`filter_blackouts_with_scorebar`・`merge_boundary_pairs`）・Layer 1 黄金フィクスチャ `scorebar_3_2c2.json`・生成器 `gen_scorebar.py`・移植テスト・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_scorebar.py`（10 件の `TestAudioPromotion` は `#865` 音声廃止により対象外）と `tests/test_scorebar_v2.py`（`cv2` ImportError 2 件は純 Rust で N/A）を `ported` へ昇格した。次は `PR 3-2d`（`detector.rs` 全体パイプライン） | `done` |
| 2026-12-22 | PR 3-2d1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2d` を `3-2d1`（CPU chunk scan・Pass 2 `refine_blackout_regions`・`flag_post_match_trailing`）と `3-2d2`（`detect_match_boundaries*` オーケストレーション・`PR 3-3` 拡張 hook・合成 MP4 E2E、scratch 退避済み）へ分割した。`detector.rs`・Layer 1 黄金フィクスチャ `detector_3_2d1.json`・生成器 `gen_detector.py`・移植テスト・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_gpu_detector.py`（残 1 件は `PR 3-2d2` で完了予定）および `tests/test_detector.py`（`PR 3-3` で完了予定）は `in-progress` を維持する。次は `PR 3-2d2` | `done` |
| 2026-12-22 | PR 3-2d2 実装 | `detector.rs` に `detect_match_boundaries*`・`DetectOptions`・`DetectCallbacks`・`DetectHooks`（`PR 3-3` 拡張 hook、`VtuberTimelineHook` の進捗コールバック引数を含む）を追加し、`TestGpuFallbackIntegration::test_fallback_to_cpu`・コールバック転送/ヒステリシス/borderline/VTuber 縮退/masked 分岐の単体テスト・合成 FFmpeg MP4 E2E テストを実装した | 移行台帳の `tests/test_gpu_detector.py`（49/49 件）を `ported` へ昇格した。`tests/test_detector.py` は `PR 3-3` 完了まで `in-progress` を維持する。次は `PR 3-2e`（`pipeline::split_matches`） | `done` |
| 2026-12-22 | PR 3-2e1a 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2e` を `3-2e1a`（`pipeline::helpers`・`system_info::disk_free_bytes`・Layer 1 黄金フィクスチャ `split_helpers_3_2e1a.json`・生成器 `gen_split_helpers.py`）、`3-2e1b`（`pipeline::metadata`、scratch 退避済み・CPython 10 進丸め修正反映済み）、`3-2e2`（`pipeline::{cache, split_matches}`）へ分割した | 移行台帳の `tests/test_split_matches.py` を `in-progress` へ更新した。次は `PR 3-2e1b` | `done` |
| 2026-12-22 | PR 3-2e1b 実装 | `pipeline::metadata`（CPython の 10 進丸めと一致する `round_decimals`・`build_brightness_samples`・`sanitize_brightness_samples`・`sanitize_capture_regions`・`build_system_info*`・symlink 非解決の `lexical_abspath*` / `relpath_posix` / `output_file_field*`・`build_metadata_payload`）および Layer 1 黄金フィクスチャ `split_metadata_3_2e1b.json`・生成器 `gen_split_metadata.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_split_matches.py` は `PR 3-2e2` 完了まで `in-progress` を維持する。次は `PR 3-2e2`（`pipeline::{cache, split_matches}`） | `done` |
| 2026-12-22 | PR 3-2e2a 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-2e2` を `3-2e2a`（`pipeline::{cache, display}`・Layer 1 黄金フィクスチャ `split_cache_display_3_2e2a.json`・生成器 `gen_split_cache_display.py`）と `3-2e2b`（`pipeline::split_matches`）へ分割した。`.detection_cache.json` の v5 分離・単一 read 検証・`masked_algo=3`/`vtuber_algo=7` 互換・結果/ギャップ/cache-hit/統計/環境ヘッダ整形を実装した | 移行台帳の `tests/test_split_matches.py` は `PR 3-2e2b` 完了まで `in-progress` を維持する。次は `PR 3-2e2b` | `done` |
| 2026-12-22 | PR 3-2e2b 実装 | `PR 3-2` 最終 PR として `pipeline::split_matches`（`run_split`・`run_split_from_metadata`・`run_detection_with_hooks` / `run_detection_with_emitter`・`split_and_write_metadata_with_hooks`・`SplitOutput`・`SplitHooks`・補助パース関数）および統合テスト・合成 MP4 E2E・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_split_matches.py`（308 件）を `ported` へ昇格した。`PR 3-2` の標準 OBS 分割パイプライン移植が完了し、次は `PR 3-3`（配信レイアウト・`areamap`・`presence`・`vtuber_timeline`・masked fallback・`minimap`、`tests/test_detector.py` 完了予定） | `done` |
| 2026-12-22 | PR 3-3a 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-3` を依存順に分割し、1 本目として `image_ops::connected_components_8` と `video::capture_region`（S1 時間分散・S3 暗転重複・最大全 1 矩形・マスク除去 ROI・位置独立/アンカー制約スコアバー局在化・`default_scorebar_localizer`・優位クラスタ consensus）および Layer 1 黄金フィクスチャ `capture_region_3_3a.json`・生成器 `gen_capture_region.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_capture_region.py`（64 件、`cv2` ImportError 1 件は純 Rust で N/A）を `ported` へ昇格した。次は `PR 3-3b`（`areamap`・`presence` と morphology/Canny 演算） | `done` |
| 2026-12-22 | PR 3-3b1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-3b` を `3-3b1`（`image_ops` の矩形 morphology・OpenCV 互換 3x3 L1 `canny_edges_u8` と `video::areamap`）と `3-3b2`（`video::presence` + オフライン GT ハーネス、scratch 退避済み・Oracle 通過確認済み）へ分割した。`areamap_3_3b1.json`・生成器 `gen_areamap.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_areamap.py`（27 件）を `ported` へ昇格した。次は `PR 3-3b2`（`video::presence`） | `done` |
| 2026-12-22 | PR 3-3b2 実装 | 退避していた `video::presence`（`PresenceMatch`・`ScanPresenceOutput`・`segment_presence`・`refine_boundary`・`grid_timestamps`・`probe_present_sample_raising`・`localize_present_at*`・並列ワーカー隔離/全 UNKNOWN fail-loud 付き `scan_presence_with`・`detect_matches_by_presence*`）およびオフライン GT ハーネス（`PresenceHarnessOptions`・`GroundTruth*`・`ComparisonResult`・`load_ground_truth`・`compare_segments`）を実装し、`presence_3_3b2.json`・生成器 `gen_presence.py`・移植テスト・`proptest`・`cargo-mutants` 検証を追加した | 移行台帳の `tests/test_presence.py`（31 件）および `tests/test_presence_harness.py`（7 件）を `ported` へ昇格した。次は `PR 3-3c`（`video::vtuber_timeline` V0–V4） | `done` |
| 2026-12-22 | PR 3-3c1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-3c` を `3-3c1`（`video::vtuber_timeline` の純粋アルゴリズム V2–V3: `band_slice`・`band_frame_stats`・`segment_timeline`・`blackout_runs`・`evidence_flags`・`boundary_blackout_runs`・`snap_window_needs_extension`・`tolerant_runs`・`snap_end`・`snap_start`・`snap_segment_edges`・`has_peek_boundary_blackout`・`adjudicate_gap`）と `3-3c2`（V0/V1/V3/V4 I/O およびオーケストレーション）へ分割した。`vtuber_timeline_3_3c1.json`・生成器 `gen_vtuber_timeline.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_vtuber_timeline.py`（157 件）を `in-progress` へ更新した（`PR 3-3c2` で `ported` へ昇格予定）。次は `PR 3-3c2` | `done` |
| 2026-12-22 | PR 3-3c2 実装 | `video::vtuber_timeline` に V0 アンカー consensus（`resolve_vtuber_anchor*`）・V1 並列スキャン（`probe_pair_with`・`timeline_timestamps`・`scan_timeline*`）・V3 密プローブと 2 パス精製/端スナップ（`probe_gap*`・`snap_outer_edges_with`・`refine_segments*`）・V0–V4 オーケストレーション（`clear_pre_v4_stats`・`VtuberTimelineDeps`・`detect_matches_timeline*`）および統合テスト・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_vtuber_timeline.py`（157 件）を `ported` へ昇格した。次は `PR 3-3d`（`_validate_match_segments`・Stage 0 / masked fallback・`detector.rs` 既定 hook 配線・`tests/test_detector.py` 完了） | `done` |
| 2026-12-22 | PR 3-3d 実装 | `PR 3-3` 最終 PR として `video::masked`（Stage 0 帯領域解決 `resolve_detect_region*`・masked 領域解決 `plan_masked_region_timestamps` / `resolve_masked_region*`・スコアバーアンカー解決 `resolve_scorebar_anchor*`・Layer 2 検証＋ゼロギャップ結合 `validate_match_segments*`・`detect_masked_fallback*`）を実装し、`video::detector::detect_match_boundaries` へ全 4 種の既定 hook（VTuber timeline・Stage 0・masked fallback・純 Rust localizer）を配線した。`masked_3_3d.json`・生成器 `gen_masked.py`・`proptest`・`cargo-mutants` 検証を追加した | 移行台帳の `tests/test_detector.py`（225 件）を `ported` へ昇格し、`PR 3-2` および `PR 3-3` の全 `port-to-rust` 対象が完了した。次は `PR 3-4`（並列 `export`・エンコーダ） | `done` |
| 2026-12-22 | PR 3-4a 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-4` を `3-4a`（`export::{nvenc_probe, encoder, schema, wire}`）・`3-4b`（`export::ffmpeg_runner`）・`3-4c`（`export::pool`）へ分割し、1 本目の 4 モジュールと Layer 1 黄金フィクスチャ `export_core_3_4a.json`・生成器 `gen_export_core.py`・`WireWriter` 並列原子書込テスト・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_export_nvenc_probe.py`（19 件）・`tests/test_export_encoder.py`（18 件）・`tests/test_export_schema.py`（12 件）を `ported` へ昇格した。次は `PR 3-4b`（`export::ffmpeg_runner`） | `done` |
| 2026-12-22 | PR 3-4b1 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-4b` を `3-4b1`（`export::ffmpeg_runner` の失敗分類 20 パターン・`-hwaccel cuda` zero-copy/decode-only/ソフトウェア切替 `build_ffmpeg_args`・UTF-16 255 単位検証と 64 文字 stem 切詰・`O_CREAT\|O_EXCL` `.allaganeye-part.*` 排他予約・OS ファイル実体保護付き残骸掃除・Windows `CreateFileW(DELETE)` 置換前検査・`\\?\` 除外 `publish_output`・`parse_ffmpeg_progress_line`）と `3-4b2`（4096 行リング stderr ポンプ・100ms キャンセル応答・`run_single_attempt`・3 段 NVENC フォールバック梯子、scratch 退避済み）へ分割した。Layer 1 黄金フィクスチャ `export_ffmpeg_runner_3_4b.json`・生成器 `gen_export_ffmpeg_runner.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_export_ffmpeg_runner.py`（67 件）を `in-progress` へ更新した（`PR 3-4b2` で `ported` へ昇格予定）。次は `PR 3-4b2` | `done` |
| 2026-12-22 | PR 3-4b2 実装 | `export::ffmpeg_runner` に 4096 行リングバッファ付き `pump_attempt_io`（100ms キャンセル応答・`stop_reading` によるリーダースレッド停止・2048 文字末尾保持）・`run_single_attempt`（Windows `CREATE_NO_WINDOW`・10 秒待機上限）・3 段 NVENC フォールバック梯子（`run_export_attempt_with` / `run_export_attempt`）および統合/実プロセス/`cargo-mutants` 検証を追加した | 移行台帳の `tests/test_export_ffmpeg_runner.py`（67 件）を `ported` へ昇格した。次は `PR 3-4c`（`export::pool`） | `done` |
| 2026-12-22 | PR 3-4c 実装 | `PR 3-4` 最終 PR として `export::pool`（`H-MM-SS`/`MM-SS` 時刻整形・`--name-pattern` サンドボックス・Win32 予約デバイス名 / NTFS ADS `:` / 末尾ドット・空白拒否 / 大文字小文字と末尾折畳み重複検知 / `.allaganeye-part.*` 予約名拒否・OS ファイル実体による事前ソースハードリンク保護と事後重複検知・`std::thread::scope` 並列ワーカープール）および Layer 1 黄金フィクスチャ `export_pool_3_4c.json`・生成器 `gen_export_pool.py`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_export_pool.py`（31 件）を `ported` へ昇格し、`PR 3-4` の全 `port-to-rust` 対象が完了した。次は `PR 3-5`（ハイライト・`indicators`・`clips`） | `done` |
| 2026-12-22 | PR 3-5a 実装 | 実質追加行数 1,000 行以内に収めるため `PR 3-5` を依存順の `3-5a`（`export::clips`）・`3-5b`（`highlights::{scoring, selection}`）・`3-5c`（`video::frames` + `video::indicators` コア）・`3-5d`（`video::indicators` スキャン/オーケストレーション）へ分割し、1 本目の `export::clips`（`clip_type_label`・`filter_clips`・`plan_clips`・`split_overlaps`・`plan_highlight_clips`、CPython 偶数丸め共有）と Layer 1 黄金フィクスチャ `export_clips_3_5a.json`・既存 GUI 共有パリティフィクスチャ 2 種（`clip_normal_plan_parity.json` / `clip_rounding_parity.json`）突合・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_clips.py`（74 件）を `in-progress` へ更新した（`rank_clips` 連携 4 件および `clip_plan_parity.json` 全件突合を完了させる `PR 3-5b` で `ported` へ昇格予定）。次は `PR 3-5b`（`highlights::{scoring, selection}`） | `done` |
| 2026-12-22 | PR 3-5b 実装 | `highlights::{scoring, selection}`（L6 ストリーク連鎖・試合区画分離・`1e308` オーバーフロー耐性正規化・CPython 3 桁偶数丸め・L7 `highlights[]` サニタイザ・`load_highlights`・`rank_clips`）と Layer 1 黄金フィクスチャ `highlights_3_5b.json`・既存 GUI/CLI 共有 `clip_plan_parity.json` 全シナリオ突合・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_clips.py`（74 件）・`tests/test_highlight_scoring.py`（31 件）・`tests/test_highlight_selection.py`（9 件）の 3 ファイル（計 114 関数）を `ported` へ昇格した。次は `PR 3-5c`（`video::frames` + `video::indicators` コア） | `done` |
| 2026-12-22 | PR 3-5c 実装 | 実質追加行数 1,000 行以内を保つため `video::indicators` 系を `3-5c`（`video::frames` + `video::indicator_scan`）・`3-5d1`（`video::indicators::layout` + `image_ops` OpenCV 互換 + 同梱テンプレート）・`3-5d2`（`video::indicators::matcher` + キャリブレーション/走査）へ細分し、`video::frames`（`HwaccelSpec`・`resolve_hwaccel`・`build_frame_command` の `-hwaccel`/`-ss`/`-i`/`-t`/`format=gray,crop` 順序・`GrayFrameStream` の厳格な EOF / 途中切断 / 早期 drop kill）および `video::indicator_scan`（グリッド整合 `plan_chunks`・`merge_detections`・失敗時兄弟即停止付き並列 `scan_detections`）と Layer 1 黄金フィクスチャ `indicators_frames_scan_3_5c.json`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_indicators_frames.py`（18 件）・`tests/test_indicator_scan.py`（16 件）の 2 ファイル（計 34 関数）を `ported` へ昇格した。次は `PR 3-5d1`（`video::indicators::layout` + `image_ops` 拡張） | `done` |
| 2026-12-22 | PR 3-5d1 実装 | `video::indicators::layout`（`Rect`・`IndicatorLayout::text_band`・`layout_from_bar_region`・`band_crop_rect`・`layout_to_payload` / `layout_from_payload`・`validate_layout_for_frame`・`event_to_payload`・`group_detections`）・同梱テンプレート生データ `assets/indicators.bin`（`bundled_templates`）・`video::image_ops` 拡張（`box_blur_f32`・`resize_area_u8` / `resize_area_f32`・radix-2 2D FFT 付き `match_template_ccorr_f32` / `match_template_ccoeff_normed_f32`）および Layer 1 黄金フィクスチャ `indicators_layout_ops_3_5d1.json`・`proptest`・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_indicators_events.py`（12 件）を `ported`、`tests/test_indicators.py`（51 件）を `in-progress` へ更新した。次は最終段 `PR 3-5d2`（`video::indicators::matcher` + キャリブレーション・走査）で `PR 3-5` を完了する | `done` |
| 2026-12-23 | PR 3-5d2 実装 | `PR 3-5` 最終段として `video::indicators::matcher`（`high_pass`・`glyph_core` / `glyph_mask`・明度プリフィルタ・疎マスク SIMD 行ループによる masked NCC `match_text` / `classify_text` / `detect_indicator_patch` / `detect_indicator`・フレーム単位 2D FFT / 積分画像再利用による多スケール `peak_candidates` / 並列 `calibrate_layout` / `resolve_layout` / `scan_indicators`）および Layer 1 黄金フィクスチャ `indicators_vision_3_5d2.json`・`tests/test_indicators.py` 残り全件の Rust 移植・`cargo-mutants` 検証を実装した | 移行台帳の `tests/test_indicators.py`（51 件）を `ported` へ昇格し、`PR 3-5` の全 `port-to-rust` 対象が完了した。次は `PR 3-6`（`crates/allaganeye-cli`）へ進む | `done` |
| 2026-12-23 | PR 3-6a 実装 | 実質追加行数 1,000 行以内を保つため `PR 3-6` を `3-6a`（`clap 4.6.10` CLI 基盤 + `--version` integrity exit 7 + `-version` タイポヒント + `encoder-slots` + `debug-brightness`）・`3-6b`（`export` + wire）・`3-6c`（`minimap` + `clips`）・`3-6d`（`indicators` + pipeline stage）・`3-6e`（`detect` + `split` + Layer 2 CLI Diff Oracle）の 5 段へ分割し、第 1 段の CLI 基盤（`--no-audio` 除外、`#865` 案 B）・`encoder-slots`・`debug-brightness` を実装した | 移行台帳の `tests/test_encoder_slots_cli.py`（3 件）・`tests/test_debug_brightness.py`（19 件）を `ported`、`tests/test_cli.py`（115 件）を `in-progress` へ更新した。次は `PR 3-6b`（`export` + wire protocol） | `done` |
| 2026-12-23 | PR 3-6b 実装 | `commands::export`（`metadata_path` / `--stdin` UTF-8 読み込み、`resolve_source_path`、`post_match` 無条件除外 + 明示 `--include` 警告、`--include`/`--exclude`/`type_override=skip`/`edited` 反映、`skipped` 計上、`copy` 1 スロット化 / `--concurrency` 上限、`resolve_output_paths` 事前サンドボックス & 衝突検知、`--json` NDJSON wire / テキスト進捗 / エラー時 summary 非送出、キャンセル exit 130）および実 ffmpeg エンドツーエンド wire protocol テストを実装した | 移行台帳の `tests/test_export_cli.py`（40 件）・`tests/test_export_wire_protocol.py`（1 件）を `ported` へ昇格した。次は `PR 3-6c`（`minimap` + `clips`） | `done` |
| 2026-12-24 | PR 3-6c1 実装 | 実質追加行数 1,000 行以内を保つため `PR 3-6c` を `3-6c1`（`commands::minimap`）・`3-6c2`（`commands::clips`）へ分割し、`commands::minimap`（提案モード plain-text / `--json` / `region: null` / exit 4、`--region X,Y,W,H` 検証・mod-2・clamp、`resolve_output_paths` 事前サンドボックス & 衝突検知、`minimap_regions` マージと不正エントリ保全、`--expected-mtime` CAS exit 6、R2-2 write-back 先行後 mkdir、`export_matches` 連携と exit 0/1/130）を実装した。あわせて `ProgressEvent::to_json_line()` 末尾改行と `writeln_tolerant` の二重改行を `minimap.rs` / `export.rs` 双方で修正した | 移行台帳の `tests/test_minimap_command.py`（30 件）を `ported` へ昇格した。次は `PR 3-6c2`（`commands::clips`） | `done` |
| 2026-12-24 | PR 3-6c2 実装 | `commands::clips`（`load_clip_plan`・`--pre`/`--post`/`--gap`/`--rank`/`--top`/`--window`/`--event-index` 複数指定・`--expected-mtime` 読み取り前後 CAS exit 6・`event_missing_reason` 6 分類診断・`os_path` 既存上書き保護 `--overwrite`・`resolve_output_paths` 事前サンドボックス・`--json` NDJSON / 人間向け進捗の `score=`/`rank=`/`(copy)` 表示・キャンセル exit 130 / 失敗 exit 1）を実装し、`ClipsArgs` 既定値と `allow_hyphen_values` を揃えた | 移行台帳の `tests/test_clips_cli.py`（53 件）を `ported` へ昇格した。次は `PR 3-6d`（`indicators` + `indicator_stage`） | `done` |
| 2026-12-24 | PR 3-6d1 実装 | 実質追加行数 1,000 行以内を保つため `PR 3-6d` を `3-6d1`（`commands::indicator_stage`）・`3-6d2`（`commands::indicators`）へ分割し、`commands::indicator_stage`（`calibration_timestamps`・`resolve_indicator_layout`・`detect_indicator_events` の GPU→CPU フォールバックと ETA 通知・preserve sanitizer 3 種・`reuse_indicators` の events 優先昇格・`attach_indicators` の `indicators_failed` 記録）を実装した | 移行台帳の `tests/test_pipeline_indicators.py`（28 件）を `in-progress` へ更新した（`detect`/`split` 配線完了時の `PR 3-6e` で `ported` へ昇格予定）。次は `PR 3-6d2`（`commands::indicators`） | `done` |
| 2026-12-24 | PR 3-6d2 実装 | `commands::indicators`（`--interval` 有限・下限検証、`--region` / `--recalibrate` 排他と `source="user"`、`-o` および `metadata.json.tmp` のエイリアス保護、`--expected-mtime` 2 段 CAS と `StagingGuard` によるアトミックレポート公開、`#1139` `clip_start`/`clip_end` 引き継ぎ、`--json` 進捗/完了出力・人間向けサマリー、`IndicatorsArgs` 配線）および同梱テンプレート実検出を含む CLI テストを実装した | 移行台帳の `tests/test_indicators_cli.py`（41 件）を `ported` へ昇格した。次は `PR 3-6e`（`detect` + `split` + Layer 2 CLI Diff Oracle） | `done` |
| 2026-12-24 | PR 3-6e1 実装 | 実質追加行数 1,000 行以内を保つため `PR 3-6e` を `3-6e1`（`commands::detect` + `commands::split` 全 8 サブコマンド配線完了）・`3-6e2`（Layer 2 CLI Diff Oracle + 最終台帳収束）へ分割し、`commands::detect`（`--progress-format json` の `indicators`→`writing_metadata` 順・1 回 atomic write・`detection_completed_at` 走査時間込み・`post_match` / `capture_regions` / `brightness_samples` / `system_info`・`reuse_indicators`）および `commands::split`（`before_write` / `preserve_indicators` 配線）を実装した | 移行台帳の `tests/test_detect.py`（31 件）・`tests/test_split_from_metadata.py`（26 件）・`tests/test_pipeline_indicators.py`（28 件）・`tests/test_exceptions.py`（10 件）を `ported` へ昇格した。次は `PR 3-6e2`（Layer 2 CLI Diff Oracle + `test_cli.py` / `test_path_schema_contracts.py` 完了） | `done` |
| 2026-12-24 | PR 3-6e2 実装 | Layer 2 CLI Differential Oracle (`scripts/oracle/diff_cli.py --suite`, 21 シナリオ・全 8 サブコマンド + `--version` + 日本語 UTF-8 パス `録画_sample.mp4` + JSONL wire + `metadata.json` + 出力ファイル対照)、`allaganeye --list-commands` 隠し実行時レジストリ出力と `scripts/check_feature_announcement.py --source rust` 切替準備、および `metadata.schema.json` 散文契約 9 件・CLI 契約ピンテスト（`path_schema_and_cli_contracts.rs`）を実装した | 移行台帳の `tests/test_cli.py`（115 件）・`tests/test_path_schema_contracts.py`（52 件）を `ported` へ昇格し、`port-to-rust` 未消化残件 0 件（全 46 ファイル完了）を達成した。次は `PR 3-7`（Tauri GUI の Rust CLI バイナリ切替 + WSL2 GUI E2E） | `done` |
| 2026-12-24 | PR 3-7 実装 | `gui/src-tauri/src/cli_runner/mod.rs` の CLI 解決順をネイティブ Rust `allaganeye(.exe)` 優先（`ALLAGANEYE_BIN` → 同階層バイナリ → `resource_dir` → workspace `target/{release,debug}` → Python フォールバック）へ切り替え、`cli_runner/detect.rs` の `DetectParams.no_audio` と `--no-audio` 送出を削除して `tauri-bindings.generated.ts` を再生成した。あわせて `scripts/check_doc_code_refs.py` の `_RESOLVER_FAMILY`、`scripts/wsl-gui-e2e.sh`（`allaganeye-cli` ビルド・ステージング）、`scripts/e2e/prepare_workflow.py`（Rust `DETECTION_CACHE_VERSION = 5` 同期・`allaganeye` import 除去）を更新し、WSL2 ヘッドレス GUI E2E（`--workflow` + スモーク）を全通過させた | §8 の `PR 3-7` を完了候補とし、Windows 実機確認をユーザーへ依頼する。次は `PR 3-7b`（FFmpeg 9.1 vs 8.1.x 評価）または `PR 3-8`（製品 Python 廃止） | `done` |
| 2026-12-25 | Windows 実機検証（PR 3-7 / 3-7b） | Windows 実機テストで 3 件の波及修正と FFmpeg 方針を検出した: (1) `crates/allaganeye-core/src/video/indicators/matcher.rs::PreparedTemplate::ncc_map` の `f32` 累積桁落ちにより一様高輝度領域で `score > 1.0`（最大 3.096）と大量偽陽性が発生し GUI の Zod `score <= 1` 検証で停止、(2) `gui/src/screens/DetectingScreen.{tsx,module.css}` の `.errorScreen` に `min-height: 0` が無く長文エラーで見出しが見切れる + `metadata.json` 読込エラー時にも試合 0 件向け案内が出る、(3) `scripts/oracle/diff_cli.py` が `-c:v libx264` 固定のため BtbN LGPL 版で setup 失敗、(4) FFmpeg 比較の結果 `n9.1` は NVIDIA ドライバ要件 610+・H.264 書き出し +16.5% 低下のため **`n8.1.3`（`autobuild-2026-11-30-12-45`）採用**が妥当 | 先行修正 PR（#1352）で (1) `ncc_map` `f64` 化＋回帰テスト、(2) `DetectingErrorView` の `min-height: 0` / スクロール・`metadata_load` 時案内抑止、(3) `diff_cli.py` の LGPL エンコーダ自動選択を修正し、Windows 再検証後に `PR 3-7b`（`n8.1.3` 同期）へ進む | `closed (#1352)` |
| 2026-12-25 | PR #1352 数値型・桁あふれ全数監査 | `crates/` 全 65 ファイルおよび `gui/src-tauri/src/` 全ファイルの数値型・キャスト・累積演算を全数監査し、4 件の追加リスクを検出した: (1) `image_ops.rs::match_template_ccorr_f32` の直接ループ（`ops <= 4_000_000`）が `f32` 累積（FFT 側は `f64`）、(2) `areamap.rs::temporal_stack` と `capture_region.rs::detect_region_variance` の平均・分散累積が `f32`、(3) `indicator_stage.rs` / `export/clips.rs` / `highlights/scoring.rs` / `highlights/selection.rs` の 4 箇所で `f <= (i64::MAX as f64)` により IEEE-754 で `2^63` へ丸め上がる値が `i64::MAX` へ飽和受理される境界バグ、(4) `image_ops.rs` の `resize_area_f64_core` / `match_template_ccorr_f32` / `match_template_ccoeff_normed_f32` の `h * w` が未検査乗算 | PR #1352 へ 4 件すべての修正（`f64` 累積化・`< (i64::MAX as f64)` 厳密境界・`checked_mul` ガード）と回帰テストを追記する | `closed (#1352)` |
| 2026-12-25 | Windows 実機再検証（`8a2449b`、PR #1352 後） | Task 1（`cargo test` 343/343・BtbN LGPL `n8.1.3` `diff_cli.py --suite` 21/21）・Task 2（`G4–G6` 30/30・51/51 完全一致）・Task 3（GUI 実動画 + WSL2 ヘッドレス E2E + `V1–V4`）・`G1`（13/13）は全通過し、`n8.1-11` vs `n8.1.3` の G2/G3 出力も差分ゼロだった一方、`G2`（masked 0/2）・`G3`（vtuber 0/6）が失敗した。原因は `split_matches.rs::invoke_capturing()` が `detect_match_boundaries_with_hooks()` を直接呼び出し、本番 CLI が `DetectHooks::default()`（全フック `None`）を渡すため PR 3-3 の 4 フック（`vtuber_timeline` / `stage0_region_resolver` / `masked_fallback` / `scorebar_localizer`）が未実行だった点。あわせて監査で `commands/split.rs` の `before_write_cb` が `(1920, 1080)` 固定かつ `codec = None` で `DetectStageOptions` を構築していた点も確認した | 修正 PR（`fix/wire-default-detect-hooks` / #1353）で `detect_matches_timeline_with_source` と `detect_match_boundaries_with_defaults` を追加し、`invoke_capturing` から既定本番フックを適用するとともに、`BeforeWriteHook` へ `&ProbeResult` を渡して `split.rs` に実解像度・コーデックを伝播する。決定論的結合テストおよび `cargo mutants --in-diff` 通過後に Windows で `G2`/`G3` を再検証する | `closed (#1353)` |
| 2026-12-25 | PR #1353 要因・影響範囲の深掘り監査 | フック結線全数監査および Python/Rust クレート分割境界の見直しにより、3 件の追加改善点と自動検出ギャップを確認した: (1) `BeforeWriteHook` が `&mut dyn SplitOutput` を受け取らず、`split.rs` が `on_notice`/`on_diag` を空実装かつ `indicator_lines` を `Metadata:`/`Total:` 出力後に遅延表示し `detection_completed_at` を二重更新していた、(2) `detect.rs` が `indicators` の JSONL/text 進捗を走査完了まで `Vec` に溜め込んでおり（GUI 97–99% 進捗停止要因）、`create_dir_all(&config.output_dir)` に `os_path` が抜けていた、(3) `run_detection_with_emitter` / `run_split_cli_with_hooks` の `detect_override: None` テストおよび `diff_cli.py --suite` の `--vtuber` / `--masked` シナリオが欠如していた。さらに `allaganeye/**/*.py` の AST 全数検査（暗黙参照クロージャ全 73 件）で、`split.rs::preserve_indicators_from_metadata` が非スコア対象イベント等で `highlights` が空になるときも `"highlights": []` を書き込む 1 件の差異（Python `split_matches.py:742` は省略）を検出した | PR #1353 へ (1) `SplitOutput: Send`・`BeforeWriteHook` への `&mut dyn SplitOutput` 追加・`split.rs` の逐次出力/verbose 表示整理/二重更新削除、(2) `detect.rs` の `Mutex` 逐次配信・`os_path` 適用、(3) Rust 結合テスト拡充および `diff_cli.py --suite` への `detect_vtuber_wiring` / `detect_masked_wiring` 追加、(4) `split.rs` の空 `highlights` 省略修正と回帰テストを反映し、全検証・差分ミューテーションテスト後に push する | `closed (#1353)` |
| 2026-12-25 | Windows 実機再検証（PR #1353 後）+ PR 3-7b 方針確定 | `G3` 6/6・OBS 1/1・`G2 masked-20260527`・`n8.1.3` 差分ゼロ対照・`indicators` JSONL 逐次配信（32 件）は通過した一方、`masked-20260529` は `test_masked_baseline_regression.py` が `--no-indicators` 未指定だったため境界検知 91m16s（21/21 完全一致）後の非比較対象 CPU `indicators` 走査中に `timeout=7200` を超過した。ユーザー判断で (1) 境界回帰テスト 3 本（OBS / masked / VTuber）への `--no-indicators` 付与と Rust `matcher.rs` 高速化（`PreparedTextTemplates` キャッシュ・行単位 L1 `u32`/`u64` 整数累積・qualified-only 行スキップ）、(2) BtbN LGPL `n8.1.3`（`autobuild-2026-11-30-12-45`）採用、(3) `scripts/generate-v030-baselines.py` への `--split-only` 追加と Windows での `obs-*.split.json` 5 本再生成を確定した | `PR 3-7b`（`chore/ffmpeg-n813-and-indicators-perf` / #1356）で実装・Windows 実機検証（Pester 55/55、`obs-*.split.json` 5 本再生成・`test_split_bit_exact` 5/5、`masked-20260529` 5,591.13s PASS、`indicators` GPU `-39.7%〜-42.1%` / CPU `-35.2%〜-37.7%`・Python 比 `0.79x〜0.91x`・`max_score_diff=0.0`）を完了した | `done (#1356)` |
| 2026-12-26 | PR 3-8 分割確定（Idios 承認） | `PR 3-8` を 5 本（`3-8a` Portable ZIP ネイティブ Rust 化 → `3-8b` `no_audio` 任意化・GUI 整理 → `3-8c` ガード/GT テストの Rust 切替 → `3-8d` Living doc・Pages の Rust 記述更新 → `3-8e` `allaganeye/`・PyInstaller・旧 PoC/Oracle 生成器削除と `requirements-dev.txt`・`check_python_retirement_sweep.py`・`--strict-retirement` 有効化）へ分割し、`PR 3-8a` として `scripts/build-portable-zip.ps1`・`scripts/measure-portable-zip-baseline.ps1`・`scripts/tests/build-portable-zip.Tests.ps1`・`.github/workflows/release-build.yml` を PyInstaller からネイティブ `allaganeye.exe` 同梱へ切り替える（`allaganeye/` および `scripts/installer/*` は `security-audit.yml` 整合のため `PR 3-8e` まで保持）。 | `PR 3-8a` で Portable ZIP・Pester・`release-build.yml` をネイティブ Rust 化し、Windows CI (`build-windows` `pwsh`/`powershell` + `installer-pester` + `feature-announcement`) で実証する。 | `done (#1358)` |
| 2026-12-26 | PR 3-8 完全 Python 不使用化方針確定（Idios 承認） | `v0.5.0` 内でリポジトリおよび CI 側の完全 Python 不使用化までやり切る方針が確定した。移行先ランタイムは案 A（恒久スクリプト 16 本・新設 `.py` 0 本ガード 1 本・関連テスト約 30 本・`wsl-gui-e2e.sh` / `format-cleanup-log.sh` を Node.js 22 `.mjs` 標準ライブラリ + `node:test` へ移植、`G1〜G7` 実動画/GT テストを `crates/` の Rust 統合テストへ移植、ruleset `21073894` は `python` → `repo-guards` の 2 段階切替）を採用する。改訂順序は `PR 3-8b`（`no_audio` 任意化・`AUDIO_FROZEN`/`fanfare.npz` 整理、**`#1359` 完了**）→ `PR 3-8c`（CLI `--list-options` + `G1〜G7` Rust 移植 + `resolve_python_fallback` 撤去）→ `PR 3-8d`（2〜3 PR でスクリプト・テスト・shell 移植 + `repo-guards` CI 追加）→ `PR 3-8e`（living docs・`AGENTS.md`・skills・GitHub Pages 更新）→ `PR 3-8f`（ruleset 切替・全 251 `.py` / `pyproject.toml` / `constraints.txt` / `setup-python` / `setup-uv` / `pip-audit` / Dependabot `pip` 撤去 + `.py` 0 本ガード有効化）。 | `PR 3-8b` は `#1359` でマージ済み。次は `PR 3-8c`（`3-8c1` / `3-8c2`）へ進む。 | `in-progress` |
| 2026-12-26 | PR 3-8c 分割・実装 | `PR 3-8c` を 2 本へ分割した。`PR 3-8c1`（`#1360` マージ済み）では CLI `--list-options`、Tauri `resolve_python_fallback` → `resolve_path_fallback` + `PYTHONIOENCODING` 撤去、`check_doc_code_refs.py` `_RESOLVER_FAMILY`・`docs/{gui-development,wsl-gui-test,system-architecture}.md` 同期、および `G5`/`G1`/`G1-masked`/`#330`/`G3`/`G6` Rust 統合テストと `test_masked_baseline_meta` / `test_split_baseline_compare` 高速ガード移植を完了した。旧 Python 専用 slow テスト（`test_integration.py` / `test_scorebar_regression.py` / `test_l3_phase2_parity.py` / `test_vtuber_region_e2e.py`）は `G1` OBS 5 本 bit-exact と `G3` VTuber GT 6 本・67 試合で厳密に包含される。 | `PR 3-8c1` は `#1360` でマージ済み。 | `done (#1360)` |
| 2026-12-26 | PR 3-8c2 実装 | `PR 3-8c2`（`#1361` マージ済み）として `crates/allaganeye-core/tests/gate_g2_areamap.rs`（`#997`/`#992` 高速ガード 5 件 + `#[ignore]` 実動画 9 件）および `crates/allaganeye-core/tests/gate_g4_indicators_gt.rs`（高速 GT 形式・Kuhn・区間マージ単体 4 件 + `#[ignore]` 実動画 8 件）を追加し、`G1〜G6` 全ゲートの Rust 統合テスト化を完了した。 | `PR 3-8c` は `#1360`・`#1361` で完了した。 | `done (#1361)` |
| 2026-12-26 | PR 3-8d1 実装 | 実質追加行数 1,000 行以内を保つため、`PR 3-8d` を 4 バッチへ分割した（`3-8d1`: version / release-notes / changelog / root-dotfiles、`3-8d2`: agent-sweep / scope / screenshot-freshness / tauri-drift、`3-8d3`: doc-code-refs / declarations / feature-announcement / python-retirement-sweep、`3-8d4`: E2E・baseline ユーティリティ + shell 2 本 + 残余 policy/hook テスト + `repo-guards` CI ジョブ）。`PR 3-8d1`（`#1362` マージ済み）では `scripts/{check-version-consistency,extract-release-notes,check-changelog-style,check-root-dotfiles}.mjs` と `scripts/tests/*.test.mjs` 4 本を追加した。 | `PR 3-8d1` は `#1362` でマージ済み（`CI/installer-pester` 含む 20/20 緑）。 | `done (#1362)` |
| 2026-12-26 | PR 3-8d2 実装 | `PR 3-8d2`（`#1363` マージ済み）として `scripts/{check-agent-migration-sweep,check-scope,check-screenshot-freshness,check-tauri-commands-drift}.mjs` と `scripts/tests/*.test.mjs` 4 本を追加した（既存 `.py`・CI・`allaganeye/`・`gui/`・`crates/` は変更なし）。 | `PR 3-8d2` は `#1363` でマージ済み（20/20 緑）。 | `done (#1363)` |
| 2026-12-26 | PR 3-8d3a 実装 | `PR 3-8d3a`（`#1364` マージ済み）として `scripts/{check-doc-code-refs,check-feature-announcement,check-python-retirement-sweep}.mjs` と `scripts/tests/*.test.mjs` 3 本を追加した（既存 `.py`・CI・`docs/declaration-catalog.md`・`allaganeye/`・`gui/`・`crates/` は変更なし）。 | `PR 3-8d3a` は `#1364` でマージ済み（20/20 緑）。 | `done (#1364)` |
| 2026-12-26 | PR 3-8d3b 実装 | `PR 3-8d3b`（`#1365` マージ済み）として非 E2E 恒久スクリプト 5 本（`scripts/{check-declarations,compare-baseline,audit-compare,v3-normalize-source-path,generate-v030-baselines}.mjs`）と `scripts/tests/*.test.mjs` 5 本を追加した（既存 `.py`・CI・`docs/declaration-catalog.md`・`allaganeye/`・`gui/`・`crates/` は変更なし）。 | `PR 3-8d3b` は `#1365` でマージ済み（20/20 緑）。 | `done (#1365)` |
| 2026-12-26 | PR 3-8d4a 実装 | `PR 3-8d4` を `3-8d4a`（`scripts/e2e/prepare-workflow.mjs` 移植、`scripts/{wsl-gui-e2e,wsl-gui-cleanup,format-cleanup-log}.sh`・`scripts/e2e/gui-smoke.mjs`・`tests/scripts/test_wsl_gui_cleanup.sh` の非 Python 化、`scripts/tests/{prepare-workflow,format-cleanup-log}.test.mjs` 追加、WSL2 GUI E2E `--workflow` 検証）と `3-8d4b`（残余 policy/hook テスト移植・`repo-guards` CI ジョブ追加・軽量ジョブ `setup-node` 切替）へ分割した。 | `PR 3-8d4a` は `#1366` でマージ済み。 | `done (#1366)` |
| 2026-12-26 | PR 3-8d4b 実装 | 残余 policy/hook テストの Node.js 移植と `repo-guards` / `repo-guards-windows` CI ジョブ追加、軽量ジョブの `setup-node` 切替を完了した。 | `PR 3-8d4b` は `#1367` でマージ済み。 | `done (#1367)` |
| 2026-12-26 | PR 3-8e1 実装 | `CI/feature-announcement` を Node 22 + Rust CLI ビルドへ切り替え、`AGENTS.md`・`docs/l2-workflow.md`・全 7 skill・主要運用 doc 4 本（`developer-setup` / `testing-guide` / `ci-security-audit` / `release-process`）・PR テンプレート・`check-pr-checklist.js` の Python 参照撤去を完了した（`living-doc: 311 -> 68`, `total: 604 -> 357`）。 | `PR 3-8e1` は `#1368` でマージ済み。 | `done (#1368)` |
| 2026-12-26 | PR 3-8e2 実装 | `scripts/check-python-retirement-sweep.mjs` の部分一致誤検知（`ty check` が `integrity check` / `dirty checkout` に一致）を単語境界正規表現へ修正し、不変の過去実測/監査記録 2 本（`docs/design/feasibility.md`, `docs/v030-baseline-audit.md`）を `EXCLUDED_GLOBS` へ追加。共存ロック 3 ファイル（計 4 件）を除く残余 living docs と `docs/detection-map.md`・`_config.yml`・`.github/ISSUE_TEMPLATE/bug_report.yml` を更新した（`living-doc: 68 -> 4`, `total: 357 -> 293`）。 | `PR 3-8e2` は `#1369` でマージ済み。 | `done (#1369)` |
| 2026-12-26 | PR 3-8f1〜3-8f2 / `#1372` 完了 | 最終 Python 撤去 (`PR 3-8f`) を `3-8f1`（非ロック 17 living docs の `.py` パス参照を Rust / `.mjs` へ移設、`image/screenshot-manifest.json` コメント更新）と `3-8f2`（全 258 Python ファイル + `scripts/codegen/README.md` 削除、`ci.yml`/`security-audit.yml`/`release*.yml`/`dependabot.yml` 切替、共存ロック 3 ファイル解除、`check-python-retirement-sweep.mjs` strict 化、ruleset `21073894` `python` → `repo-guards` 切替）へ分割して完了し、後続整理 PR（`#1372`）で `.gitattributes`・sweep 正規表現・`check-scope.mjs`/`docs/issue-policy.md` の旧 Python 規則削除を完了した。`gui/scripts/generate-ts.mjs` バナー更新（および `gui/src/types/metadata.generated.ts` 再生成）は Phase 5 GUI 作業（`#1230` / `#1228` / `#1303`）へ引き継ぐ。 | `PR 3-8f1`（`#1370`）・`PR 3-8f2`（`#1371`）・後続整理（`#1372`）はマージ済み。 | `done (#1372)` |
| 2026-12-27 | PR 4-1 Windows OBS 33.0.3 PoC 実測 | `poc/l5-obs-plugin`（`ea139a1`）を Windows 11 (`10.0.26300`) + RTX 5090 (`621.47`) + Portable OBS Studio `33.0.3` で全 10 実行実測した。完結型 ZIP は `68.68 MB`（DLL `0.72 MB` + CLI `3.19 MB` + FFmpeg `n8.1.3`）、全件 `pluginLoadedNonLegacy: true` / `obs_frames_dropped: 0` / `ch_drop: 0` / callback p50 `12–18 µs`。案 2（追記追従）は MKV で `decode_ok=0`・Hybrid MP4 で検出 1/2 のため不採用。案 3（録画中 `-c copy`）は MKV で 21.00s 全長成功したが Hybrid MP4 で末尾約 6.3s 欠落したため MKV 専用切替とし Hybrid MP4/MP4 は案 3b へ自動フォールバックする。案 3b（既定）は `PR 4-2` で Pass 1 ライブサンプル注入を追加し、実験 4 で判明した連続録画 299 ms 隙間の即時起動は 3 秒デバウンス＋ステージ境界保留＋`BELOW_NORMAL_PRIORITY_CLASS` で保護する。Inno Setup `.exe`（`%ProgramData%` 例外・残骸ゼロ削除）と Portable `.zip` の併配、OBS 33.x 専用、Qt6 ネイティブ常駐ドック + Vendor Request、Windows 主体 Tier 3 を確定した。 | `docs/superpowers/specs/2026-12-27-l5-obs-integration-design.md` および `release-process.md` / `design-overview.md` / `spec-index.md` / `AGENTS.md` を同期し、`PR 4-1`（`#1373`）マージで承認ゲート 2 を通過した（`ISCC.exe` 検証は `PR 4-4` Windows CI + `M8` で実施）。 | `done (#1373)` |
| 2026-12-27 | PR 4-2 分割（規模管理） | 各 PR の実質追加行数を 1,000 行以内に収めテスト境界を明確にするため、`PR 4-2` を依存順の 6 sub-PR へ分割する: `PR 4-2a`（`detect --live-samples` 内部オプション + `live_samples.rs` + 単体/CLI 結合テスト + `docs/cli-spec.md` 注記）、`PR 4-2b1`（`crates/allaganeye-obs-core` Workspace 追加 + `config` / `detector` / `host` + `integrity` ログ先分離 + CI/version-check 同期）、`PR 4-2b2`（`session.rs` + 連続録画 3 段保護/Tier 2 テスト）、`PR 4-2b3`（`ffi.rs` + `include/allaganeye_obs.h` + FFI テスト）、`PR 4-2c1`（`obs-plugin/` 非 C++ 足場 `data/manifest.json`・`third_party/obs-websocket-api.h`・`scripts/Setup-Obs33Deps.ps1` + `obs-plugin` scope/guard/version-check 同期）、`PR 4-2c2`（`obs-plugin/CMakeLists.txt` + C++20 Qt6 常駐ドック `src/{plugin-main.cpp,dock-widget.hpp,dock-widget.cpp}` + Vendor `allaganeye`）。 | `PR 4-2a`（`#1374`）・`PR 4-2b1`（`#1375`）・`PR 4-2b2`（`#1376`）・`PR 4-2b3`（`#1377`）・`PR 4-2c1`（`#1378`）・`PR 4-2c2`（`#1379`）マージ済み。CI `gui-rust-linux` で検出した既存 `5ms` スリープ flake（3 箇所）も `#1379` で修正済み。 | `done (#1374–#1379)` |
| 2026-12-27 | PR 4-3 実装 | Tier 3 Portable OBS `33.0.3` 自動 E2E ハーネス `scripts/obs-e2e.mjs`（Node.js 22 組込み `WebSocket` のみ・ゼロ Python・全 7 シナリオ・spec §3.5 リトライ/起動設定反映）・`scripts/tests/obs-e2e.test.mjs`・`docs/obs-e2e-test.md` を追加し、`.github/workflows/ci.yml` に `obs-plugin-windows`（CMake MSVC `/W4` ビルド + `windows-latest` `--probe-startup` 実測）を追加した。あわせて `wsl-gui-docs-drift.test.mjs` の波及で `docs/gui-development.md` の CI ジョブ表（17 → 18 ジョブ）を同期した。`CI/obs-plugin-windows` 初回実行で Rust `std::sync`（futex / `Condvar`）が参照する `__imp_WaitOnAddress`・`__imp_WakeByAddressSingle`・`__imp_WakeByAddressAll` のリンク失敗を検出したため、`obs-plugin/CMakeLists.txt` の `if(MSVC)` リンクライブラリへ `synchronization` を追加し、`scripts/tests/obs-plugin-scaffold.test.mjs` へ pin テストを追加した。再実行（run `52061560390` / job `160975551892`）で DLL ビルド・リンクは成功したが、`--probe-startup` は 40 秒経過後に `obs-websocket` 接続タイムアウト（`exitInfo=null`）で exit 1 となったため、CI から `--probe-startup`（および未使用の `actions/setup-node@v7`）を削除して MSVC `/W4` ビルド検証のみ残し、実 OBS 起動・全 7 シナリオ検証は spec §6.2 どおり Windows ローカル必須ゲート `G12` に固定した。さらに、別セッションの OBS 起動中に単一起動ダイアログで止まらず実行できるよう、`scripts/obs-e2e.mjs` に `buildObsLaunchArgs()`（`--multi` 追加）と単体テスト、`docs/obs-e2e-test.md` の二重起動・競合注意点を追記した。 | `PR 4-3`（`#1380`）マージ済み。 | `done (#1380)` |
| 2026-12-27 | PR 4-4 分割（規模管理） | 実質対象ファイル数と実質追加行数を 1,000 行以内に保つため、`PR 4-4` を 2 sub-PR へ分割する: `PR 4-4a`（`obs-plugin/installer/allaganeye-obs.iss`・`scripts/build-obs-plugin.ps1`・`scripts/tests/build-obs-plugin.Tests.ps1`・`scripts/check-version-consistency.mjs` `.iss` パーサ / `docs/versioning.md`・`.github/workflows/release{,-build,-publish}.yml`）および `PR 4-4b`（公開 `docs/obs-plugin-guide.md` と `README.md`・`docs/quickstart.md`・`docs/index.md`・`docs/system-architecture.md`・`docs/release-process.md`・`docs/l2-e2e-checklist.md`・`docs/spec-index.md`・`docs/design-overview.md`・`AGENTS.md` の 3 層文書同期）。`PR 4-4b` の独立俯瞰レビュー（指摘 7 件: P1=0 / P2=3 / P3=4）で `resolve_effective_mode` 通知条件・`derive_output_dir` 空欄パス・`release-process.md` `workflow_dispatch`/手動ビルド前提・ドック UI ラベル・`add_chapters`/Pass 1 条件・`log_root` 算出元・文章体裁を修正済み（`system-architecture.md` §2.5 の既存履歴行のみ維持）。 | `PR 4-4a`（`#1381`）および `PR 4-4b`（`#1382`）マージ済み。 | `done (#1381–#1382)` |
| 2026-12-27 | PR 5-1 分割（`#1230`、Idios 承認） | 規模管理（30 ファイル / 1,000 行以内）と層別検証のため、`PR 5-1` を 2 sub-PR へ分割する: `PR 5-1a`（`#1383` マージ済み、`crates/` + `gui/src-tauri/` — AC-1 中断時 `.allaganeye-part.*` 即時削除・`partial` wire イベント・Windows 共有違反保護テスト、AC-3 `ExportProgress.hint` と `format_wire_error` 日本語化基盤、`os-docs-01`、`runner-06 (ae-eval4 & ae-eval6)`、`clip-plan-06`、`differential-03`/`adversarial-08` `split_overlaps` 最適化、`differential-11` Rust 側自ユニット core 検査）および `PR 5-1b`（`#1384` マージ済み、`gui/src/` + WSL E2E + docs + `CHANGELOG.md` `#1106` `2-10` + `#1230` 棚卸しコメント — AC-2 ハイライトあり時 `--rank` 統一と `ClipRangeView` 代表 1 件集約、`N18`/`gui-flows-05`、失敗一覧の行対応、`differential-02`/`04`/`11`、`N17`、`gui-flows-06`、`runner-06` GUI 鏡）。`gui-clips#4` と `compat-scale#8,#9` は原本喪失・Rust 一本化後のため棚卸し記録のみとする。 | `PR 5-1a`（`#1383`）・`PR 5-1b`（`#1384`）マージ済み。`close-issue` で `#1230` をクローズ（`docs-checks-08` → `#1280`、`clipWindow.test.ts` 任意乱数拡張 → `#1281` へ移管）。 | `done (#1383–#1384)` |
| 2026-12-27 | PR 5-2 設計確定（`#1228`、Idios 承認 A1〜A4） | プラットフォーム別プリセット（`--preset`）を廃止し、既存の `--codec copy\|h264` を主軸に `--resolution` 4 択（`original` / `1080p` / `720p` / `1080x1920` 縦長 9:16 上下ぼかし）と `--fps` 3 択（`original` / `60` / `30`）を追加する設計へ改訂した（画質・音声は既存の `H264Encoder::quality_args()` と `-c:a copy` を維持し、ビットレート・画質上書きオプションは設けない）。結合順既定 `chronological`（`--digest-order chronological\|score`）、既存 `allaganeye clips` への `--digest`（既定は結合 1 本のみ、`--keep-clips` で個別保持）・`--digest-name` 追加、GUI `ClipsScreen` の `h264` 時のみ有効な解像度/fps 選択とダイジェスト操作行追加を確定し、2 段構成（Stage 1 並列セグメント生成 → Stage 2 concat demuxer 無劣化結合）のまま `5-2a`（設計 spec）/ `5-2b`（Rust コア・CLI）/ `5-2c`（Tauri・GUI・E2E）の 3 sub-PR へ分割する。 | `PR 5-2a`（`#1385`）マージ済み。 | `done (#1385)` |
| 2026-12-27 | PR 5-2b 分割（規模管理） | `rustfmt` 適用後の実質追加行数を 1,000 行以内に収めるため、`PR 5-2b` を `PR 5-2b1`（`#1386`、純粋 `l1-cli` コア基盤: `video_options.rs`・`digest.rs` Part 1・`ffmpeg_runner.rs` 直接書き出し/`current_dir` ヘルパ・`pool.rs` 公開・単体/FFmpeg テスト）と `PR 5-2b2`（2 段オーケストレータ・Stage 1 内部スコープ停止監視・CLI 配線・`docs/cli-spec.md`/`docs/output-spec.md`・E2E/CLI テスト）の 2 sub-PR へ分割する。 | `PR 5-2b1`（`#1386`）マージ済み、`PR 5-2b2`（`#1387`）マージ済み。 | `done (#1386, #1387)` |
| 2026-12-27 | PR 5-2c（`#1228` Tauri / GUI / E2E / doc 同期） | `StartClipsRequest` への 6 項目追加、`name_pattern_error` の `--digest-name`・予約名・同一ファイル識別・concat リスト検証エラー対応、`ClipsScreen` の解像度 4 択・fps 上限 3 択・ダイジェスト結合操作行・`stage: "concat"` / `match_index: 0` 表示、WSL GUI E2E シナリオ追加（`h264_nvenc` `1080x1920` + 上書き再実行）、`docs/{ui-interaction-spec,tauri-commands,a11y-policy,l2-e2e-checklist}.md` 同期、mutation 台帳 `FRESH`（変更コード 100.0%）、`image/08-clips.png` 更新を完了。 | `feat/issue-1228-digest-gui` で PR 作成・レビュー待ち（`M11` 実動画目視確認は Phase 6）。 | `in-progress` |

---

## 1. 確定した判断事項（D1〜D7）

| ID | 論点 | 確定内容 |
| --- | --- | --- |
| D1 | `0.5.0` の主テーマと順序 | `#1277`（Rust 化本実装: `lib.rs` 分割・コア/CLI 一本化・製品 Python/PyInstaller 廃止）を先行完遂し、続けて `#1107`（L5 OBS 統合）を実装して両方を `0.5.0` に含める |
| D2 | ハイライト拡張と繰り越し | 現役の `#1228`（ダイジェスト結合・解像度 / fps 出力オプション・MoviePy 不採用で FFmpeg 一本化）と `#1230`（PR #1229 外部レビュー繰り越し、`deferred` 解除対象）を `0.5.0` に含め、`#1162`・`#136`・`#137` は `deferred` を維持する |
| D3 | Phase 0 キックオフ整備 | 陳腐化 L3 旧案（`#480`/`#809`/`#866`/`#867`/`#753`）整理、`#1230` active 化、`#957`/`#951`/`#975` ラベル・状態整合、常設メンテナンス親 issue 3 本（`docs`/`gui`/`cli`）の起票、残余 `deferred` 26 件の鮮度一覧化を Iron Law 2 事前確認を経て実施する |
| D4 | OSS 最新化・代替採用 | §4 の一次実測値に基づき、Phase 0・Phase 2・Phase 3 で更新と代替移行を実施する（着手直前にレジストリを再確認する） |
| D5 | Python = Oracle テスト移行 | Phase 1〜PR 3-7 は `allaganeye/` を仕様凍結した Oracle として保持し、§5 の 4 層無退行ゲートと Rust テスト堅牢化クレート群で退行を遮断する |
| D6 | ドキュメント保守・機械ガード | §6 のガード改修・新設・Phase 別更新マトリクスを適用し、Stage 1 行数上限の超過前に退避・圧縮を先行させる |
| D7 | OBS 別配布・録画並行・E2E・文書 | §7 の別アセット配布・録画並行（案 3 / 案 2 / 案 3b）・Tier 1〜3 自動テスト・3 層導入ドキュメント設計を適用する |

---

## 2. 現状ベースラインと open issue 全 38 件分類

### 2.1 コードベース実測（`develop-0.5.0` / `35dbd6b`）

| 対象 | 実測規模（計測範囲） | `v0.5.0` での扱い |
| --- | --- | --- |
| `allaganeye/`（製品 Python 層） | 63 ファイル（`.py` 60 本・22,548 行 + `.npz` 3 件）、CLI サブコマンド 8 本（公開 7: `split` / `detect` / `debug-brightness` / `export` / `minimap` / `indicators` / `clips`、隠し 1: `encoder-slots`。※`--version` はグローバルオプション） | Phase 1〜PR 3-7 は Oracle として凍結保持し、PR 3-8 で製品パッケージと PyInstaller を廃止する |
| `allaganeye/audio/` | 8 ファイル（`fanfare.npz` / `war_room.npz` 含む）。`scipy` 唯一の依存元（`#865` 期限なし凍結中） | Phase 1 の論点 6 で廃止合意を取得し、Rust 移植から外す |
| OpenCV (`cv2`) 利用箇所 | 4 ファイル（`detector.py` / `capture_region.py` / `areamap.py` / `indicators.py`）の 12 関数（`cvtColor` / `Sobel` / `morphologyEx` / `connectedComponentsWithStats` / `Canny` / `blur` / `addWeighted` / `resize` / `dilate` / `filter2D` / `matchTemplate` / `minMaxLoc`） | Phase 1 PoC で純 Rust 実装の数値精度と速度を Windows 実動画 GT で実測する |
| `allaganeye/video/refs/indicators.npz` | 3 配列（`anchor` 20x42 / `ko` 18x81 / `assist` 15x154、すべて `uint8`、raw payload 計 4,608 bytes / 非圧縮 `.npy` 合計 4,992 bytes） | 固定バイナリまたは `include_bytes!` 埋め込み資産として Rust クレートへ取り込む |
| `gui/src-tauri/src/` | 7 ファイル・11,653 行（`lib.rs` 単独 9,359 行、`#[tauri::command]` 属性 30 件・`generate_handler![]` 30 件・`docs/tauri-commands.md` 30 行、CLI spawn 7 箇所） | PR 2-1 で責務別モジュールへ分割し、PR 3-7 で Rust コア / CLI へ切り替える |
| `gui/src/`（非テスト `.ts`/`.tsx`） | 全体 72 ファイル・16,520 行（うち `screens/` 15 + `state/` 6 + `utils/` 11 + `lib/` 5 の計 37 ファイル・13,083 行、1,000 行超 4 画面: `ClipsScreen` / `MinimapScreen` / `ExportScreen` / `DetectingScreen`） | PR 2-2 で純粋ロジックを `gui/src/utils/` へ抽出し、Phase 5 で `#1230`・`#1228` を反映する |
| `tests/`（pytest 資産） | 105 ファイル・`def test_` / `async def test_` 2,862 箇所（parametrize 展開後は約 3,173 件実行）+ `tests/baselines/v0.3.0/` 実動画 GT 群 | 4 分類（29 / 15 / 51 / 10）の移行台帳で管理し、PR 3-8 までに未分類・理由なし削除 0 件にする |
| Stage 1 行数上限の残余 | `AGENTS.md` 400/400 行・`docs/l2-workflow.md` 748/750 行・`docs/ui-interaction-spec.md` 590/900 行 | `AGENTS.md` と `docs/l2-workflow.md` は追記余白が無いため、改訂前に詳細の専用 doc 移設・圧縮を先行させる |
| Portable ZIP（`v0.4.1` 実測） | 約 176.7 MB（PyInstaller `--onedir` + FFmpeg LGPLv3 shared + Tauri GUI） | PyInstaller を廃止し、ネイティブ `allaganeye.exe` + `allaganeye-gui.exe` + FFmpeg 構成へ刷新する |

### 2.2 open issue 全 38 件分類と `triage 入力 4 系統`（`#870`）

| 区分 | 件数 | 対象 issue | `v0.5.0` での処置 |
| --- | --- | --- | --- |
| `0.5.0` 主対象（設計・実装） | 4 | `#1277`（Rust 化）、`#1107`（L5 OBS 統合）、`#1228`（ダイジェスト結合・解像度 / fps 出力オプション・MoviePy 比較）、`#1230`（PR #1229 外部レビュー繰り越し、`deferred` 解除対象） | Phase 1〜5 で設計承認・実装・実機検証まで完了させる |
| Phase 0 整理・連動対象 | 8 | `#480`・`#809`・`#866`・`#867`・`#753`（L3 旧案）、`#957`（typer 0.26+）・`#951`（cv2 5.x）、`#975`（checker 乖離 8 形） | Phase 0 で Iron Law 2 確認を経て整理する。`#957`・`#951` は PR 3-8 完了時に手動 `close-issue` 候補となる |
| `deferred` 維持（`0.6.0` / 継続監視） | 26 | `#1162`・`#136`・`#137`・`#1170`・`#968`・`#953`・`#670`・`#921`・`#861`・`#63`・`#28`・`#479`・`#518`・`#125`・`#126`・`#128`〜`#134`・`#139`・`#140`・`#150`・`#152` | Phase 0 で鮮度一覧を親 issue へ記録し、Phase 6（`release` Step 0c）で L8（`0.6.0`）スコープと合わせて再評価する |

**triage 入力 4 系統（`docs/l2-workflow.md`、Refs `#870`）の記録:**

- `triage 入力 (1) open issues`: 実施済み（全 38 件を本表へ分類済み）。
- `triage 入力 (2) 監査 spec の未起票表・棚卸し表`: 未実施（理由: 本計画は Phase 0 立ち上げ計画であり、PR 1-1 / `release` Step 0c 実施時に `docs/audits/` 棚卸し表と突合する）。
- `triage 入力 (3) 直近 close issue の後継実在確認`: 未実施（理由: `#1227` 完了記録のみ確認済み、全区間 `not_planned` マーカー探索は Phase 6 の `release` Step 0c-2 で実施する）。
- `triage 入力 (4) docs の先送り宣言`: 未実施（理由: PR 3-8 の `check_python_retirement_sweep.py` および Phase 6 棚卸し時に全件突合する）。

---

## 3. 全体依存関係

```mermaid
flowchart TD
    P0["Phase 0: キックオフ整備・バックログ整理・開発/CIツール刷新"]
    P1A["Phase 1A: #1277 設計spec + 純Rust画像処理PoC + テスト移行台帳"]
    P1B["Phase 1B: #1228 MoviePy比較決着 (FFmpeg一本化)"]
    G1{"承認ゲート 1: #1277 spec & PoC 承認"}
    P2A["Phase 2 前半: OSS基盤刷新 (Tauri 2.13.1 / npm更新 / Oxlint+Oxfmt / TS 7.1.2 / React Compiler)"]
    P2B["Phase 2 後半: lib.rs分割 / tauri-specta / GUI抽出 / Workspace + Oracle基盤"]
    P3["Phase 3: Rust移植 (PR 3-1〜3-7) + FFmpeg 9.1評価 (3-7b) + Python廃止 (3-8)"]
    P4A["Phase 4A: #1107 方式比較 + 録画並行PoC + 実OBS E2E実証"]
    G2{"承認ゲート 2: #1107 方式・MVP・E2E境界承認"}
    P4B["Phase 4B: L5 MVP + Tier 1〜3自動テスト + 別配布ZIP + 導入文書"]
    P5["Phase 5: #1230 繰り越し改善 + #1228 ダイジェスト / 解像度・fps オプション実装"]
    P6["Phase 6: v0.5.0 最終確認 + ゲート G8〜G12 / M8〜M11 + 出荷"]

    P0 --> P1A
    P0 --> P1B
    P0 --> P2A
    P1A --> G1
    P1B --> P5
    P2A --> P2B
    G1 -->|"承認"| P2B
    P2B --> P3
    P3 --> P4A
    P3 --> P5
    P4A --> G2
    G2 -->|"承認"| P4B
    P4B --> P6
    P5 --> P6
```

---

## 4. 一次実測済み OSS 最新化・代替採用一覧（2026-12-19 実測）

### 4.1 開発 / CI ツール・外部バイナリ

| OSS | 現行版 | 一次実測最新版 | 配置 PR / 処置 |
| --- | --- | --- | --- |
| `markdownlint-cli2` → `rvben/rumdl` | `0.22.1` | `rumdl v0.4.2`（`markdownlint-cli2 0.25.0`） | PR 0-4 で置換する（required check 名 `markdownlint` 維持、exact pin / バイナリ検証 URL を設定、既存 `.md` 差分確認付き） |
| `pyright` → Astral `ty` | `1.1.414` | `ty 1.5.0`（`pyright 1.1.414` が最新） | PR 0-4 で置換する（exact pin、Node 依存・wrapper 版ズレ・`--pythonpath` 問題を解消） |
| Astral `ruff` | `0.16.5` | `0.17.8` | PR 0-4 で `pyproject.toml` pin を更新する |
| `actions/checkout` | `v4`（`security-audit.yml` は `v5`） | `v7`（`v7.0.1`） | PR 0-4 で全ワークフローを既存規約（`setup-python@v7` 等の moving major tag）に合わせ `@v7` へ統一する |
| `FFmpeg` (`BtbN/FFmpeg-Builds`) | `8.1` (`autobuild-2026-04-30`) | `9.1`（`n9.1-7-gb19b76de55`） / `8.1.4`（`n8.1.3-1018-g945159fc5b` 相当、`autobuild-2026-11-30-12-45`） | PR 3-7b で Windows 実機比較し、NVENC ドライバ 610+ 要件と G1〜G7 再実行結果を踏まえて 9.1 採用か 8.1.x 最新版かを確定する |
| `obra/superpowers` | `v7.1.0` | `v7.1.0` | 現行が最新のため据え置く |

### 4.2 Rust / Tauri クレート・新規採用候補（`crates.io` API 実測）

| クレート | 現行版 | 一次実測最新安定版 | 配置 PR / 補足 |
| --- | --- | --- | --- |
| `tauri` / `tauri-build` | `2.11.1` / `2.6.1` | `2.13.1` / `2.8.1` | PR 2-0a（`#1170` の `RUSTSEC-2024-0429` 解消確認を含む） |
| `tauri-plugin-dialog` / `tauri-plugin-fs` | `2.7.1` / `2.5.1` | `2.9.0` / `2.8.0` | PR 2-0a |
| `serde` / `futures` / `uuid` / `libc` | `1.0.228` / `0.3.32` / `1.23.1` / `0.2.185` | `1.0.230` / `0.3.34` / `1.29.3` / `0.2.191` | PR 2-0a |
| `sha2` / `sysinfo` / `tower-http` | `0.10.9` / `0.39.1` / `0.6.8` | `0.11.3` / `0.40.5` / `0.7.1` | PR 2-0a（API 差分を確認して適用する） |
| `windows` / `windows-sys` | `windows 0.61.3`（`Cargo.lock` に `0.62.2` も混在） | `0.101.0` / `0.101.0` | PR 2-0a 着手時に `tauri 2.13.1`（`tao` → `windows-core`）と `sysinfo 0.40.5` が解決するメジャー版を実測し、二重依存を増やさない版へ統一する（`0.101.0` が非互換なら整合する最新系へ揃える） |
| `tokio` / `axum` / `serde_json` / `tempfile` | `1.54.2` / `0.8.9` / `1.0.157` / `3.27.0` | 同左（現行が最新） | 維持する |
| `tauri-specta` / `specta` | 未導入 | `=2.0.0-rc.30` / `=2.0.0-rc.29` | PR 2-1b（RC pre-release のため `tauri 2.13.1` または TS `7.1.2` と非互換が判明した場合は安定版 `ts-rs 12.0.1` へ切り替える） |
| `cargo-mutants` | 未導入 | `27.1.0` | PR 2-3（`--in-diff` + baseline 運用） |
| `proptest` / `assert_cmd` / `predicates` / `insta` / `cargo-nextest` | 未導入 | `1.12.0` / `2.2.2` / `3.1.4` / `1.49.0` / `0.9.154` | PR 2-3（Rust テスト堅牢化・高速並列実行） |
| `fast_image_resize` / `image` / `imageproc` / `clap` / `schemars` / `obws` / `libobs-wrapper` | 未導入 | `6.2.0` / `0.25.10` / `0.27.0` / `4.6.10` / `1.2.3` / `0.15.0` / 各最新 | Phase 1 PoC・Phase 3・Phase 4 で採用可否と版を固定する |

### 4.3 GUI npm パッケージ（`npm view` 実測）

| パッケージ | 現行版 | 一次実測最新版 | 配置 PR / 補足 |
| --- | --- | --- | --- |
| `@tauri-apps/api` / `cli` / `plugin-dialog` | `^2.11.0` / `^2.13.1` / `^2.7.2` | `2.13.0` / `2.13.1` / `2.9.0` | PR 2-0a（npm 側更新。Rust 側 Tauri `2.13.1` と揃える） |
| `react` / `react-dom` / `@types/react` / `@types/react-dom` | `19.2.5` / `19.2.5` / `19.2.14` / `19.2.3` | `19.3.1` / `19.3.1` / `19.3.4` / `19.3.0` | PR 2-0a（npm 側 PR へ分離可） |
| `zustand` / `zod` / `vitest` / `@vitejs/plugin-react` / `@mizchi/mutator` | `5.0.12` / `4.6.6` / `5.1.1` / `6.0.1` / `0.4.2` | `5.1.0` / `4.6.7` / `5.1.2` / `6.3.1` / `0.5.9` | PR 2-0a（`@mizchi/mutator 0.5.9` 初回は cold run 再計測・同 PR 最終コミット前台帳更新を実施する） |
| `ESLint` + `Prettier` → `oxlint` + `oxfmt` | `10.2.1` + `3.9.6` | `oxlint 1.98.0` + `oxfmt 0.83.0` | PR 2-0b（lint/format 切替を先行し、TS `7.1.2` / React Compiler 検証と sub-PR 分離可） |
| `typescript` | `6.0.3` | `7.1.2` | PR 2-0b（`Oxlint` 移行と合わせて型チェックを高速化する） |
| `@vitejs/plugin-react` React Compiler | 無効 | 有効化試験 | PR 2-0b（Vitest・mutator・WSL GUI E2E への影響を実測して採否を決める） |
| `jsdom` / `jest-axe` / `@testing-library/jest-dom` | `29.0.2` / `10.0.0` / `6.9.1` | `31.3.0` / `11.0.0` / `8.0.0` | PR 2-0a で破壊的変更と `jest-axe` 互換を確認し、非互換があれば据え置く |

### 4.4 再評価のうえ現行継続する OSS

- **Tauri 2 + React 19**: 既存 `gui/src/` 非テスト 72 ファイル（16,520 行）・Vitest テスト・a11y 資産と Portable ZIP 哲学を維持する。
- **`axum` + `tower-http` 局所 HTTP 動画サーバ**: 大容量録画のランダムシークと WebKitGTK（WSL2 E2E）Range 安定性の面で Tauri custom protocol より有利である。
- **FFmpeg subprocess 実行**: LGPLv3 差し替え性・クラッシュ隔離・3-tier フォールバックの保守性を維持する。
- **`jsdom`**: `happy-dom` は `axe-core` / `jest-axe` の `Node.prototype.isConnected` と衝突するため継続する。

---

## 5. Python = Oracle 無退行テスト移植・堅牢化・保守プロセス

### 5.1 Oracle 凍結と 4 層無退行ゲート

Phase 1〜PR 3-7 の移行期間中は製品 Python パッケージ `allaganeye/` の仕様変更を凍結し、正解参照実装（Oracle）として保持する。機能追加（`#1107`・`#1228`・`#1230`）は PR 3-8 完了後に着手する。

```mermaid
flowchart TB
    L4["Layer 4: pytest 105 ファイル移行台帳 + 機械ゲート (未分類・理由なし削除 = 0 件)"]
    L3["Layer 3: Windows 実動画 GT Oracle (G1〜G7 を ALLAGANEYE_CLI_BIN=python|rust で対照検証)"]
    L2["Layer 2: 全 8 サブコマンド CLI Differential Oracle (exit 0〜7, 130 / JSON / wire)"]
    L1["Layer 1: ドメイン黄金フィクスチャ (OpenCV 12演算 / 検知 / export / highlights)"]

    L1 --> L2 --> L3 --> L4
```

| 層 | 仕組みと予定成果物 | 合格条件 |
| --- | --- | --- |
| Layer 1 | 既存の `scripts/generate_clip_plan_parity.py` と同方式で、`scripts/oracle/generate_*.py` からドメイン別フィクスチャ（`tests/fixtures/oracle/`）を生成する | 整数・分類・境界区間・exit code は完全一致とし、浮動小数点中間値のみ Phase 1 spec の許容誤差以内であること |
| Layer 2 | `scripts/oracle/diff_cli.py` で全 8 サブコマンド（公開 7 + 隠し `encoder-slots`）と `--version`・異常系（exit 2〜7, 130・CAS 衝突・排他・integrity 欠損）を Python CLI と Rust CLI で並走比較する | 終了コード・決定論的 `metadata.json` 項目・JSON Lines wire の種別/順序/型・生成ファイル集合が一致すること |
| Layer 3 | 既存 slow / GT テスト 15 ファイルに実行バイナリ切替（`ALLAGANEYE_CLI_BIN=python\|rust`）を追加し、Windows 実動画で対照実行する | v0.3.0 / v0.4.0 の `G1〜G7`（OBS 5 本・masked 2 本・areamap 9 件 SKIP 0・VTuber 67 試合・KO/ASSIST・L6 スコア・clips 実書き出し）が全通過すること |
| Layer 4 | pytest 105 ファイル移行台帳（PR 1-1 spec 付属）と機械検査 `scripts/check_test_migration_ledger.py`（3 点セット + `declaration-catalog.md` 登録付き）を PR 2-3 で導入する | `port-to-rust` 全件 pass・`keep-blackbox-gt` 全件 pass・未分類および理由なし削除 0 件でなければ PR 3-8 に進めない |

### 5.2 pytest 105 ファイルの 4 分類（実測）

| 分類 | ファイル数 | 主な対象 | 処置 |
| --- | --- | --- | --- |
| `keep-repo-guard` | 29 | `tests/scripts/` (22)・`tests/hooks/` (2)・`test_dependabot_config.py`・`test_ascii_guard.py`・`test_marker_conventions.py` 等（`PR 2-1`/`2-3`/`3-8` で `test_check_declarations.py` 等の pin test も更新する） | Python のまま維持し、CI `python` ジョブで継続実行する |
| `keep-blackbox-gt` | 15 | `test_v030_baseline_regression.py`・`test_masked_baseline_regression.py`・`test_areamap_slow.py`・`test_vtuber_gt_regression.py`・`test_indicators_gt.py`・`test_highlight_scoring_gt.py`・`test_clips_slow.py` 等 | ハーネスを維持し、呼び出し対象を Rust `allaganeye.exe` へ切り替えて継続運用する |
| `port-to-rust` | 51 | 基盤 12・検知/分割 17・export/CLI 11・ハイライト/clips 11 | テストケース単位で Rust `#[test]` へ移植し、Layer 1 / Layer 2 Oracle で検証する |
| `retire-with-reason` | 10 | `test_audio_*.py` (5、`#865` 廃止連動)・`test_subprocess_encoding*.py` (2)・`test_detector_fps_kwarg_guard.py`・`test_lazy_gpu_probe_guard.py`・`test_validate_fps_retirement.py` | 1 ファイルずつ廃止理由と代替保証先を台帳へ記録し、PR 3-8 で計画廃止する |

### 5.3 テスト堅牢化・継続保守

- **Property-based testing（`proptest 1.12.0`）**: 区間マージ・クリップ分割・時刻変換・Windows 長パス正規化・`metadata.json` ラウンドトリップ・scorebar 座標計算へ導入する。
- **CLI 契約・スナップショット固定（`assert_cmd 2.2.2` / `predicates 3.1.4` / `insta 1.49.0`）**: 全 8 サブコマンドと `--version` の exit code・エラーメッセージ・JSON Lines wire を固定する。
- **両輪の差分 mutation testing**: Rust コアは `cargo-mutants 27.1.0`（`--in-diff` + baseline）、GUI TS は `@mizchi/mutator 0.5.9`（各 PR で最終コミット前 1 回台帳更新）でテスト抜けを継続検知する。
- **高速実行と 0 件実行防止**: `cargo-nextest 0.9.154` と `collect > 0` ガードを運用し、黄金フィクスチャ（`tests/fixtures/oracle/`）を Python 廃止後も恒久資産として保持する。
- **GUI E2E 拡充**: `scripts/wsl-gui-e2e.sh --workflow` に Rust 切替後フロー・`#1230` 中断後始末・`#1228` ダイジェスト結合 / 解像度・fps オプションのシナリオを追加する。

---

## 6. ドキュメント更新・保守プロセス

### 6.1 既存機械ガード改修と新設ガード

| 対象ガード・台帳 | 破損理由 / 要件 | 改修タイミングと内容 |
| --- | --- | --- |
| `doc-tauri-commands-drift`（`.github/workflows/ci.yml`） | `gui/src-tauri/src/lib.rs` 単一ファイルのみ走査し、属性と `fn` の間にコメント/属性が挟まると壊れる | PR 2-1 で `gui/src-tauri/src/**/*.rs` 全走査＋頑健抽出へ改修し、PR 2-1b で `tauri-specta` 生成物との整合検査へ強化する |
| `scripts/check_doc_code_refs.py` | C3 が `gui/src-tauri/src/lib.rs` をハードコードし、`known_fns` も `lib.rs` のみから集めている | PR 2-1 で分割先全 `.rs` 走査と C2 リンク同期へ改修し、PR 3-7 / 3-8 で C3 検査を新構成へ更新する |
| `scripts/check_scope.py` + `.github/scripts/check-pr-checklist.js` + `docs/issue-policy.md` | `crates/`・ルート `Cargo.{toml,lock}`・`obs-plugin/` 等が未登録。`check_phase_split_thresholds` が Python/JS 除外配列の一致を強制する | PR 0-4（`.rumdl.toml` 等）・PR 2-1b（`tauri-specta` 生成物）・PR 2-3（`crates/`）・PR 3-8（`allaganeye/metadata_types.py` 廃止）・PR 4-2（OBS ディレクトリ）で 3 ファイルを同時更新する |
| `docs/declaration-catalog.md` / `scripts/check_declarations.py` | 5 行（`exit-codes` / `cli-options` / `metadata-schema` / `shipped-commands` / `detection-modules`）および内部の `_produced_exit_codes()`（`allaganeye/*.py` 走査）・`check_cli_options()`（`allaganeye.cli` import）が Python 依存 | PR 2-3 で `test-migration-ledger` 等の新行を登録し、PR 3-8 で上記 5 行と内部関数を `crates/` 参照へ移設する（ID 変更時のみ `tests/scripts/test_check_declarations.py` の `EXPECTED_IDS` を同期する） |
| `scripts/check_feature_announcement.py` | `typer.main.get_command(app)` を直接 import している | PR 3-6 / PR 3-8 で Rust CLI の構造化サブコマンド一覧出力を読む方式へ切り替える |
| `scripts/codegen/generate.py` & `metadata-schema` | `datamodel-code-generator`（`pyproject.toml`）・`black`/`isort`（`constraints.txt`）・`ci:python:Verify generated metadata_types.py`・`tests/test_metadata_types.py` が Python 型生成前提 | PR 3-8 で `--py` 廃止と `schemars` / `Zod 4` / `tauri-specta` 契約への置換方針を確定し、関連テスト・CI・`docs/l2-workflow.md` §schema 編集ワークフローを同時更新する |
| 新設: `scripts/check_test_migration_ledger.py`（PR 2-3）・`scripts/check_python_retirement_sweep.py`（PR 3-8） | 未移行削除と旧記述残存の防止。規約・ガード導入の 3 点セット（発火点・非実施時 1 行記録・red 実証 + pin test）と台帳登録が必須 | それぞれ CI ジョブ登録・非実施記録ルール・red 実証 pin test・`declaration-catalog.md` + `EXPECTED_IDS` 登録を同 PR で揃える |

### 6.2 Phase × ドキュメント・設定更新マトリクス

- **Phase 0（P0-1 / PR 0-4）**: 本計画書、`AGENTS.md`（超過前に詳細退避）・`docs/l2-workflow.md`（超過前に詳細退避）・`docs/developer-setup.md`・`docs/markdownlint-guide.md`・`docs/coding-conventions.md`・`docs/release-process.md`（`required-checks` の `python`/`markdownlint` 説明）・`docs/testing-guide.md`・`docs/gui-development.md`・`.github/pull_request_template.md`・`.agents/skills/{release,impact-converge,close-issue}/SKILL.md`・`scripts/check_root_dotfiles.py`（設定ファイル名変更時）
- **Phase 1（PR 1-1）**: `docs/superpowers/specs/YYYY-MM-DD-rust-core-cli-unification-design.md`・pytest 移行台帳（新規）、`docs/release-process.md`（`0.5.0` 割当・`Portable ZIP 哲学` の整合注記）・`AGENTS.md`・`docs/design-overview.md`・`docs/spec-index.md`
- **Phase 2（PR 2-0a〜2-3）**: `docs/ci-security-audit.md`・`docs/gui-development.md`・`docs/testing-guide.md`・`docs/axum-video-server.md`・`docs/tauri-commands.md`・`docs/l2-workflow.md`（`gui/eslint.config.js` 記述・§path 分類表・§実機検証 trigger 表）・`docs/release-process.md`（`gui-frontend` 説明）・`docs/issue-policy.md`・`docs/versioning.md`・`docs/declaration-catalog.md`・`.agents/skills/review-pr/SKILL.md`（§core 変更対象ファイル）
- **Phase 3（PR 3-7〜3-8）**: `docs/system-architecture.md`・`docs/developer-setup.md`（FFmpeg 更新手順）・`docs/testing-guide.md`（`win-test-ci-scope` 改訂）・`docs/cli-spec.md`・`docs/video-processing.md`・`AGENTS.md`・`README.md`・`docs/quickstart.md`・同梱 `README.txt`・GitHub Pages・`docs/l2-workflow.md`（WSL2 FFmpeg 前提・schema 編集手順）
- **Phase 4（PR 4-1〜4-4）**: `docs/superpowers/specs/YYYY-MM-DD-l5-obs-integration-design.md`（新規）、同梱 `README-obs-plugin.txt`（新規）、公開 `docs/obs-plugin-guide.md`（新規・実機スクショ付き）、`docs/obs-e2e-test.md`（新規）、`README.md`・`docs/quickstart.md`・`docs/system-architecture.md`・`docs/release-process.md`・`docs/l2-e2e-checklist.md`・`docs/spec-index.md`・`docs/versioning.md`・GitHub Pages
- **Phase 5（PR 5-1〜5-2）**: `docs/superpowers/specs/2026-12-27-highlight-digest-presets-design.md`（新規）、`docs/cli-spec.md`・`docs/output-spec.md`・`docs/ui-interaction-spec.md`・`docs/tauri-commands.md`・`docs/a11y-policy.md`・`docs/l2-e2e-checklist.md`
- **Phase 6（リリース）**: `CHANGELOG.md`・`docs/release-process.md`（§`v0.5.0 (L5) 固有項目` 恒久化）・`docs/spec-index.md`・常設メンテナンス親 issue (`docs`) 棚卸し・README スクショ確認

---

## 7. L5 OBS 統合・別配布・録画並行・自動 E2E・導入ドキュメント設計

> **更新注記（2026-12-27）**: `PR 4-1` PoC 実測後の確定設計（OBS 33.x 専用、完結型 ZIP + Inno Setup `.exe` 併配、Qt6 ネイティブ常駐ドック + Vendor Request、案 2 不採用・案 3b 既定・MKV 専用案 3、連続録画 3 段保護、Windows 主体 Tier 3）は [`docs/superpowers/specs/2026-12-27-l5-obs-integration-design.md`](../specs/2026-12-27-l5-obs-integration-design.md) が正である。以下は初期計画メモとして残す。

- **Phase 1 への先行反映**: `crates/allaganeye-core` の検知ロジックを入力アダプタ（`FfmpegFrameSource` / `ObsFrameSource` / `SyntheticFrameSource`）とステートフルオンライン検知器（`OnlineMatchDetector` / `OnlineIndicatorDetector` / `AreamapEstimator` / `HighlightScorer`）へ分離し、CLI へ録画並行向け負荷抑制（優先度引き下げ・NVENC 予約枠回避・`-c copy` 優先・確定済み時間区間指定切り抜き）を組み込める構造にする。
- **録画並行アーキテクチャ**: **案 3（ハイブリッド: OBS 内非ブロッキング生フレーム検知 + 外部 Allagan Eye 本体ワーカー隔離切り抜き）** を第一候補とし、PR 4-1 PoC で **案 2（薄型プラグイン + MKV/fMP4 追記追従ワーカー）** と録画フレームドロップ率・並行切り抜き遅延・配布サイズ・導入手間を Windows 実機 OBS で比較実測する。併用が難しい環境向けの安全側フォールバック **案 3b（録画中はリアルタイム検知と `metadata.json` 記録のみを行い、録画停止直後に検知待ちゼロで即切り抜き開始）** を切替モードとして統合する。
- **別配布パッケージング**: 同一 monorepo で管理し、同一 GitHub Release に本体 ZIP とは別の独立アセット `allaganeye-obs-plugin-v<version>-windows.zip`（および `PR 4-4` 確定の `-installer.exe`）を公開する。バージョンは `scripts/check-version-consistency.mjs` の `VERSION_LOCATIONS` と `docs/versioning.md` へ登録して同期する。
- **3 層自動テスト（Tier 1〜3）**:
  - Tier 1（WSL2 / CI 毎 PR）: OBS 非依存の設定・互換判定・状態機械・UI 単体テスト。
  - Tier 2（WSL2 / CI 毎 PR）: `ObsHost` trait モック + 実 `allaganeye.exe` + 合成 MP4 によるイベント連動・中断・異常系統合テスト（`cargo-mutants --in-diff` 対象）。
  - Tier 3（PR 4-1 でフィージビリティ実証）: 使い捨て Portable OBS + 合成 FF14 動画 Media Source + `obs-websocket` v5 実録画 + UI ドライバ（CEF Browser Dock + `--remote-debugging-port` + CDP/Playwright vs Qt + Vendor Request / 限定 UIA）を WSL2（`Xvfb` + `llvmpipe` + PulseAudio dummy）と Windows Portable OBS 双方で実測し、CI / ローカル必須ゲートの実行境界を確定する。
- **実 OBS PoC 反映の 3 層導入ドキュメント**: ①同梱 `README-obs-plugin.txt`、②公開 `docs/obs-plugin-guide.md`（実機スクショ付き導入・設定・録画並行/案 3b 操作・アンインストール・OBS ログ確認・トラブルシュート）と `README.md` / `docs/quickstart.md` / GitHub Pages 導線、③開発・検証文書（L5 spec・`docs/obs-e2e-test.md`・`docs/release-process.md`・`docs/l2-e2e-checklist.md`）。

---

## 8. Phase 別実行チェックリスト（PR 単位）

規模超過や横断変更が予想される PR には sub-PR 分割または `--allow-large` / `--allow-multi-scope` 確認予定を明記し、不可逆操作・文字コード境界に触れる PR には監査必須を添える。

### Phase 0: キックオフ整備・バックログ整理・開発 / CI ツール刷新（WSL2）

- [ ] **P0-1**: 本計画書を `docs/superpowers/plans/2026-12-20-v050-release-plan.md` へ保存し、俯瞰レビューと機械ガード通過後に `develop-0.5.0` 宛の PR を作成する。
- [ ] **P0-2**: `0.5.0` トラッキング親 issue（`[task] v0.5.0 リリース準備（Rust 一本化 + L5 OBS 統合）`、`P1-high, task`）を起票し、P0-1 PR と相互参照させる（Iron Law 2 確認対象: P0-3 新規 3 件と合わせて 4 件）。
- [ ] **P0-3**: Iron Law 2 事前確認を経てバックログ一括整理（L3 旧案 `#480`/`#809`/`#866`/`#867`/`#753`、常設メンテナンス親 issue 3 本 `docs`/`gui`/`cli`、`#1230` active 化、`#957`/`#951`/`#975` ラベル・状態整合、残余 `deferred` 26 件鮮度一覧記録）を実行する。
- [ ] **PR 0-4（`--allow-multi-scope` 予定）**: §4.1 の `rumdl v0.4.2`・`ty 1.5.0`・`ruff 0.17.8`・`actions/checkout@v7` を適用し、§6.2 の関連 doc・`check_root_dotfiles.py`・`check_scope.py`・`docs/issue-policy.md`・pin test を同期する（`AGENTS.md` / `docs/l2-workflow.md` の行数上限に注意）。

### Phase 1: `#1277` 設計・純 Rust 画像処理 PoC と `#1228` 早期決着（WSL2 + Windows）

- [ ] **PR 1-1（承認ゲート 1）**: 独立ブランチで OpenCV 12 演算（`detector.py` の `hsv[:, :, 1..2]` / `BGR2GRAY` / `Sobel(CV_64F, ksize=3)` を含む）と `indicators.npz`（raw payload 4,608 bytes）の純 Rust PoC を Windows 実動画（`G1〜G4`）で実測し、6 論点・オンライン検知器分離・**Cargo Workspace 配置選択**（A: ルート統合 Workspace vs B: `crates/Cargo.toml` 分離 Workspace）・**`pyproject.toml` 残置形**（guard 専用化）・pytest 105 ファイル移行台帳・Oracle 許容誤差・`Portable ZIP 哲学` の整合を設計 spec（`docs/superpowers/specs/`）へまとめて Idios 承認を得る。承認と同時に `docs/release-process.md`・`AGENTS.md`・`docs/design-overview.md` を同期する（PoC 未達時は L5 先行案へ再協議）。
- [ ] **Phase 1B**: `#1228` の MoviePy vs FFmpeg 比較（FFmpeg 一本化）を `#1228` へ記録する。

### Phase 2: OSS 基盤刷新・Rust 基盤再編・Oracle / テスト堅牢化基盤（WSL2 + CI）

- [ ] **PR 2-0a（必要に応じ Rust / npm の 2 PR に分割）**: §4.2–4.3 の `tauri 2.13.1` 系・`#1170` `audit.toml` 再計測・`windows` 整合整理・npm 安定版・`@mizchi/mutator 0.5.9`（同 PR 最終コミット前に台帳更新して `FRESH` 化）を適用する。
- [ ] **PR 2-0b（必要に応じ lint/format と TS 7 / React Compiler の 2 PR に分割）**: `oxlint 1.98.0` + `oxfmt 0.83.0`（WebView2 禁止ルール red テスト付き）、`typescript 7.1.2`、React Compiler 試験検証と §6.2 関連 doc 更新を実施する。
- [ ] **PR 2-1（複数 sub-PR 分割検討 / `--allow-large` 確認予定）**: `gui/src-tauri/src/lib.rs` を責務別モジュール（`metadata` / `recent` / `video_server` / `thumbnails` / `process_tracker` / `cli_runner` / `environment`）へ分割し、§6.1 の `doc-tauri-commands-drift`・`check_doc_code_refs.py` 同期を行う。
- [ ] **PR 2-1b**: `tauri-specta =2.0.0-rc.30`（`specta =2.0.0-rc.29`、非互換時は `ts-rs 12.0.1` へ切替）を導入し、CI `git diff --exit-code`・`check_scope.py`・`.github/scripts/check-pr-checklist.js`（+ test + `docs/l2-workflow.md`）・`mutator.config.ts`・`oxlint` ignore へ生成物を登録する。
- [ ] **PR 2-2**: GUI 肥大 4 画面から純粋計算・整形関数を `gui/src/utils/` へ抽出する（同 PR 最終コミット前に mutation 台帳とスクショ鮮度を更新）。
- [ ] **PR 2-3（sub-PR 分割予定 / `--allow-multi-scope`）**: PR 1-1 で承認した Cargo Workspace 配置を構築し、§6.1 の `check_scope.py`・`check-pr-checklist.js`・`docs/issue-policy.md`・`security-audit.yml`（ルート `.cargo/audit.toml` 禁止ルールとの整合）・`dependabot.yml`（`cargo` 追加）・`check_version_consistency.py`・`docs/versioning.md`・§6.2 の workflow 表を同期する。同時に `proptest`・`assert_cmd`・`predicates`・`insta`・`cargo-mutants`・`cargo-nextest` と `scripts/oracle/`・`scripts/check_test_migration_ledger.py`（3 点セット + 台帳登録）・`G1〜G7` バイナリ切替ハーネスを整備する。

### Phase 3: Python = Oracle 無退行 Rust 移植・FFmpeg 9.1 評価・製品 Python 廃止（WSL2 + Windows）

- [x] **PR 3-1（boundary audit 必須: 長パス・CAS・atomic write / CP932・UTF-8・`OsString`）**: 共通基盤移植 + Layer 1 Oracle + `proptest`（`#1308`〜`#1311` マージ済み）。
- [x] **PR 3-2（sub-PR 分割検討 / `--allow-large` 確認予定）**: 検知・分割コア移植 + Windows `G1` parity（`#1313`〜`#1327` マージ済み）。
- [x] **PR 3-3**: 配信レイアウト・minimap 移植 + Windows masked / `G2` / `G3` parity（`#1328`〜`#1333` マージ済み）。
- [x] **PR 3-4（boundary audit 必須: `.allaganeye-part.*` atomic write・encoding）**: 並列 export・エンコーダ移植 + Windows NVENC / libx264 spot check（`#1334`〜`#1337` マージ済み）。
- [x] **PR 3-5**: ハイライト・clips 移植 + Windows `G4` / `G5` / `G6` parity（`#1338`〜`#1342` マージ済み）。
- [x] **PR 3-6（encoding boundary audit 必須）**: `crates/allaganeye-cli`（`clap 4.6.10`、全 8 サブコマンド + `--version`・exit 0〜7, 130）完成 + Layer 2 CLI Differential Oracle 全通過 + `check_feature_announcement.py` 切替準備（`#1343`〜`#1350` マージ済み）。
- [x] **PR 3-7**: Tauri GUI を Rust 実装へ切替（WSL GUI E2E + Windows 実機確認、`#1351` マージ済み・修正 `#1352`/`#1353`）。
- [x] **PR 3-7b**: BtbN 最新 monthly の FFmpeg `9.1` と `8.1.x` を Windows 実機で比較検証（`G1〜G7` 再実行・Layer 1 影響確認・NVIDIA ドライバ 610+ フォールバック確認）し、3 ファイル 4 箇所の SHA256（`ci.yml` x2・`release-build.yml` x1・`build-portable-zip.ps1` x1）・`build-portable-zip.Tests.ps1`・`docs/developer-setup.md`・`docs/l2-workflow.md`（WSL2 前提）を同期して Pester を通す（`#1356` マージ済み）。
- [x] **PR 3-8a（`#1358`）**: Portable ZIP ビルド（`scripts/build-portable-zip.ps1`・`measure-portable-zip-baseline.ps1`・`build-portable-zip.Tests.ps1`・`release-build.yml`）を PyInstaller からネイティブ `allaganeye.exe` 同梱へ切り替えた。
- [x] **PR 3-8b（`#1359`）**: `detection_params.no_audio` を任意項目化し、Rust 新規出力からの省略と pre-0.5.0 後方互換、および `AUDIO_FROZEN`/`fanfare.npz` 参照整理を完了した。
- [x] **PR 3-8c〜3-8f（完全 Python 不使用化、`--allow-multi-scope` / destructive write audit + adversarial review 必須）**: 移行先ランタイム案 A（Node.js 22 `.mjs` + `node:test`、および `G1〜G7` の Rust 統合テスト化）に基づき、①`PR 3-8c`（`3-8c1` `#1360`・`3-8c2` `#1361`）、②`PR 3-8d`（`3-8d1` `#1362`・`3-8d2` `#1363`・`3-8d3a` `#1364`・`3-8d3b` `#1365`・`3-8d4a` `#1366`・`3-8d4b` `#1367`）、③`PR 3-8e`（`3-8e1` `#1368`・`3-8e2` `#1369`）、④`PR 3-8f`（`3-8f1` `#1370`・`3-8f2` `#1371` マージ済み、厳格 sweep 残存ゼロ達成）を完了した。あわせて GitHub Ruleset `21073894` の `python` → `repo-guards` 切替と `#957`/`#951` の `not planned` クローズ（`#865` は既クローズ）を完了し、後続整理 PR（`#1372`）で `.gitattributes` 旧 `metadata_types.py` 行（`F4`）・`check-python-retirement-sweep.mjs` の `python3.11`/`python.exe` 正規表現と `gui/**` 除外解除（`F6`）・`check-scope.mjs`/`docs/issue-policy.md` の旧 Python 規則削除を完了した。

### Phase 4: L5 OBS プラグイン統合（`#1107`）（Windows 実 OBS 主体 + WSL2）

- [x] **PR 4-1（承認ゲート 2、`#1373` マージ済み）**: Windows Portable OBS `33.0.3` PoC 実測（`poc/l5-obs-plugin` / `ea139a1`、全 10 実行）・A〜D 方式比較・案 3 vs 案 2 vs 案 3b 比較・Inno Setup `.exe` + Portable `.zip` 併配・`Portable ZIP 哲学` 例外規定・MVP 分割を [`docs/superpowers/specs/2026-12-27-l5-obs-integration-design.md`](../specs/2026-12-27-l5-obs-integration-design.md) へ記録し、Idios 承認を得た。
- [x] **PR 4-2（6 sub-PR 分割: `#1374`〜`#1379` マージ済み）**: L5 プラグイン本体 MVP（`crates/allaganeye-obs-core` + `obs-plugin/` C++20 Qt6 ネイティブ常駐ドック + Vendor `allaganeye` + `detect --live-samples` + 案 3b 既定 / MKV 専用案 3 + 連続録画 3 段保護 + `check_install_dir_with_paths`）と Tier 1・Tier 2 自動テストを実装した（`docs/issue-policy.md`・`scripts/check-scope.mjs`・`scripts/check-declarations.mjs` `KNOWN_ROOTS`・`ci.yml`・`scripts/check-version-consistency.mjs`・`docs/versioning.md`・`docs/cli-spec.md`・`docs/l2-workflow.md`・`review-pr/SKILL.md` を同時更新）。
- [x] **PR 4-3（`#1380` マージ済み）**: Tier 3 Windows Portable OBS `33.0.3` 自動 E2E ハーネス（`scripts/obs-e2e.mjs`、`masked` ケース・`--multi` 対応・`windows-latest` 起動可否確認込み）と `docs/obs-e2e-test.md` を整備した。
- [x] **PR 4-4（destructive write boundary audit 必須、`#1381`・`#1382` マージ済み）**: 別配布ビルド 2 アセット（`allaganeye-obs-plugin-v<version>-windows.zip`・`allaganeye-obs-plugin-v<version>-windows-installer.exe`、`scripts/build-obs-plugin.ps1`・`obs-plugin/installer/allaganeye-obs.iss`・`release-build.yml`・`release-publish.yml`・`release.yml`・Pester・Windows CI `ISCC.exe` 導入/削除検証・`integrity-manifest.json`・`scripts/check-version-consistency.mjs` `.iss` パーサ / `docs/versioning.md`）と 3 層導入ドキュメントを整備した。

### Phase 5: `#1230` 繰り越し改善 + `#1228` ダイジェスト結合・解像度 / fps 出力オプション（WSL2 + Windows）

- [x] **PR 5-1（`#1230` クローズ済み、`#1383`・`#1384` マージ済み）**: 中断時 `.allaganeye-part.*` 即時削除（Windows 共有違反保護テスト付き）、一括/個別切り抜き重複防止、失敗一覧の行対応と日本語理由/hint、旧評価残件棚卸しを実装・検証し、残件を `#1280`（`docs-checks-08`）・`#1281`（`clipWindow.test.ts` 任意乱数拡張）へ移管した。
- [ ] **PR 5-2（`#1228`、4 sub-PR 分割）**: `PR 5-2a`（`#1385` マージ済み）・`PR 5-2b1`（`#1386` マージ済み）・`PR 5-2b2`（`#1387` マージ済み）完了後、`PR 5-2c`（Tauri・GUI `ClipsScreen`・WSL GUI E2E・doc 同期・mutation 台帳とスクショ更新）を実装し、Phase 6 `M11` で Windows 実動画目視確認を実施する。
- [ ] **PR 5-3（`#1303`、領域別 sub-PR 分割予定）**: GUI 既存の未処理 mutation サバイバー（`8e9d44a` 時点で `Survived 926` + `NoCoverage 84`、47 ファイル）を `sampleMetadata.ts` 方針確定 → `utils・lib・state・hooks・types` → `components・App・main` → `screens` の領域別 sub-PR へ分割して解消し、未処理 `Survived` 0 件・`NoCoverage` 全件トリアージ済み・`gui/mutation-baseline.json` `FRESH` を達成する。

### Phase 6: `v0.5.0` 統合検証・リリース出荷（WSL2 + Windows、`release` skill 準拠）

- [ ] `gui/` の `npm run test:mutation:status` が `FRESH` であり、`#1303` 完了（未処理 `Survived` 0 件）および `node scripts/check-screenshot-freshness.mjs` exit 0 を満たすことを確認する（未確定差分がある場合のみ 1 回最終実行する）。
- [ ] §9 の自動ゲート（`G1〜G7` Rust 版再実行 + 新設 `G8〜G12`）を HEAD 固定状態で全通過させ（`collect > 0` / SKIP 0）、確定内容を `docs/release-process.md` §`v0.5.0 (L5) 固有項目` へ追記して恒久化する。
- [ ] §9 の手動検証（`M1〜M7` 相当回帰 + 新設 `M8〜M11`）を Windows 実機で確認する。
- [ ] `release` skill（minor = hop 数 1: `develop-0.5.0` → `release/v0.5.0` → `main`）を実行する: Step 0a → **Step 0a-2（独立モデル俯瞰レビュー・数値記録）** → Step 0b → **Step 0c-2（`deferred` 本文鮮度 + `not_planned` 残タスク探索）** → Step 0c（分類結果の記録先をリリース PR 本文または v0.5.0 準備 spec へ保存、L8 `0.6.0` 確定）→ Step 2〜3（`check-version-consistency.mjs --tag v0.5.0`・`check-changelog-style.mjs`）→ Step 4〜5（当日 JST 日付確定・`security-audit.yml` 全緑・Dependabot 0 件）→ `main` マージ → annotated tag `v0.5.0` push → `release-publish.yml` 完了・本番 ZIP 二段 smoke → 完了 issue の `close-issue` 手動クローズ → `develop-0.6.0` 初期化。

---

## 9. `v0.5.0 (L5) 固有項目` 受け入れゲート定義（`docs/release-process.md` 番号非衝突）

### 9.1 自動ゲート（既存 `G1–G7` Rust 版継続 + 新設 `G8–G12`）

| ID | 対象・検証内容 | 実行コマンド / 手段 | 合格条件 | 拠点 |
| --- | --- | --- | --- | --- |
| `G1–G7`（再実行） | 既存 v0.3.0 / v0.4.0 実動画回帰（OBS 5 本・masked 2 本・areamap 9 件・VTuber 67 試合・KO/ASSIST GT・L6 スコア・clips 実書き出し）を Rust `allaganeye.exe` で実行する | `cargo test -p allaganeye-core -p allaganeye-cli --test gate_* -- --ignored`（詳細は `docs/release-process.md` 既存節） | 全 PASS、`collect > 0`、SKIP 0（KO/ASSIST recall/precision >= 0.8） | Windows |
| `G8` | Rust ワークスペース全テスト・差分 mutation・repo-guards | `cargo nextest run --workspace` + `node --test scripts/tests/*.test.mjs` + `cargo mutants --in-diff` | exit 0、全件通過 | WSL2 / CI |
| `G9` | Python / PyInstaller 不在と配布整合（本体 ZIP・OBS 別配布 ZIP / インストーラ双方） | `build-portable-zip.ps1` + `build-obs-plugin.ps1` + Pester 全件 + integrity exit 7 E2E + `ISCC.exe` 導入/削除 | ZIP 内に製品 Python / PyInstaller が不在、Pester 全 pass、残骸ゼロ、integrity exit 7 成立 | Windows CI |
| `G10` | Python 製品残存掃討・doc-drift・機能告知検査 | `check-python-retirement-sweep.mjs` + `check-doc-code-refs.mjs` + `check-declarations.mjs` + `check-feature-announcement.mjs` | 全 exit 0 | WSL2 / CI |
| `G11` | ヘッドレス GUI E2E（Rust 切替後・`#1230`・`#1228` シナリオ込み） | `bash scripts/wsl-gui-e2e.sh --workflow` | exit 0、全ワークフロー成果物の `ffprobe` 検証通過 | WSL2 |
| `G12` | L5 OBS 連携 Tier 2（`ObsHost` モック + 実 `allaganeye.exe`）および Tier 3 実機 Portable OBS `33.0.3` E2E | `cargo test`（Tier 2）+ `node scripts/obs-e2e.mjs`（Tier 3） | exit 0、GUI/CLI と `metadata.json`・MP4 出力が一致 | WSL2 / Windows |

### 9.2 手動検証（既存 `M1–M7` 相当継続 + 新設 `M8–M11`、Windows 実機）

| ID | 検証内容 | 合格条件 |
| --- | --- | --- |
| `M1–M7`（再実行） | 本体 Portable ZIP 二段 smoke（CI artifact / Release 本番 ZIP、`allaganeye.bat` 引数なし GUI・`--version` CLI）・export 並列・minimap crop・Indicators/Clips 目視・pre-0.5.0 `metadata.json` 後方互換 | `docs/l2-e2e-checklist.md` 該当手順で全 PASS、映像/音声/尺に破綻なし |
| `M8` | 別配布 OBS プラグイン二段 smoke（通常版向け Inno Setup `.exe` の起動中ブロック・導入・OBS 33 ロード・アンインストール残骸ゼロ・`config.json` 選択削除、および Portable OBS 向け `.zip` 展開・削除） | 公開導入ガイドの手順どおりに導入・完全削除できる |
| `M9` | 実機 OBS Studio（バージョン明記）での通し検証（録画並行モードまたは案 3b で「録画 → 試合分割 / minimap / KO・ASSIST 切り抜き」） | 録画フレームドロップ 0（または PoC 合意閾値内）、GUI/CLI と設定・出力が同一 |
| `M10` | `#1230` 中断後始末実機確認（`copy` / `h264` NVENC 書き出し中の中断） | `.allaganeye-part.*` が即時削除され、完了済み MP4 が無傷 |
| `M11` | `#1228` ダイジェスト結合と解像度 / fps 主要組み合わせの実動画目視確認 | 再生・音声同期・解像度・fps・画質・尺に破綻なし |
