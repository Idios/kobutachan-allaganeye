# 開発プロセス軽量化および Rust 統合（Python 廃止）実行計画

- **日付**: 2026-12-18
- **状態**: **承認済み**（2026-12-18 に判断事項 D1〜D3 をすべて `(A)` で確定）
- **基準 commit**: `1db7bfe`（`origin/develop-0.4.0`）

---

## 0. 確定した判断事項

| ID | 論点 | 確定内容 |
| --- | --- | --- |
| D1 | `v0.4.0` リリースと Stage 1 の前後関係 | **(A)** Stage 1（worktree 規約撤去・`iterate-review` 廃止・規模別手続き・GUI 台帳更新の最終 1 回化・重複文書圧縮）を先に `develop-0.4.0` へ適用してから `v0.4.0` 残タスクを消化・出荷し、`develop-0.5.0` で Stage 2・Stage 3（`lib.rs` 分割・GUI ロジック抽出・Rust 統合）を実施する。 |
| D2 | 無期限凍結中の音声モジュール（`allaganeye/audio/` + `scipy`） | **(A)** `#865` で無期限凍結が決まっているため Rust へは移植せず廃止し、`--no-audio` フラグのみ CLI 後方互換の無動作フラグとして残す。 |
| D3 | リポジトリ検査スクリプト（`scripts/check_*.py`） | **(A)** Stage 3 ではまず配布物と製品パッケージ（`allaganeye/` と PyInstaller）を廃止し、外部依存を持たない CI 用標準ライブラリ Python スクリプトは最後に必要分だけ Node.js または Rust `xtask` へ移す。 |

---

## 1. 変更台帳（`impact-converge` 準拠）

| ID | Stage | 対象ファイル群 | 変更内容サマリ | 主な検証方法 | 状態 |
| --- | --- | --- | --- | --- | --- |
| S1-1 | 1-1 | `.github/workflows/pr-checklist.yml`, `.github/workflows/check-pr-checklist-test.yml`, `.github/scripts/check-preflight-freshness.{js,test.js}`（削除）, `.github/scripts/check-pr-checklist.{js,test.js}`, `.github/pull_request_template.md`, `.agents/skills/{release,review-pr,gui-eval}/SKILL.md`, `scripts/check_scope.py`, `tests/scripts/test_check_scope.py`, `AGENTS.md`, `docs/{l2-workflow,release-process,wsl-gui-test,spec-index,declaration-catalog}.md` | VS Code（WSL2 + Windows 二拠点併用）での各拠点単一リポジトリ運用へ統一し linked worktree 規約・Pre-flight Step 0/4・`validate-preflight-freshness` ジョブ・`EXECUTOR` handoff を撤去。100 行未満かつ外部境界変更なしの Fast-Track PR 本文規約を導入。`check_scope.py` に Phase 分割基準（30 ファイル / 1,000 行）の事前サイズ検査を追加。`empirical-prompt-tuning` を必須ゲートから任意参照へ変更 | `pytest tests/scripts/`, `node --test .github/scripts/*.test.js`, `python scripts/check_declarations.py`, `python scripts/check_doc_code_refs.py`, `python scripts/check_agent_migration_sweep.py`, `bash scripts/check-markdownlint.sh` | done |
| S1-2 | 1-2 | `.agents/skills/iterate-review/**`（削除）, `.agents/skills/{review-pr,close-issue,enforce-acceptance-criteria,impact-converge,release}/SKILL.md`, `tests/scripts/{test_skill_record_verification,test_skill_reword_rule_refs,test_check_agent_migration_sweep}.py`, `scripts/check_agent_migration_sweep.py`, `AGENTS.md`, `docs/{l2-workflow,declaration-catalog,markdownlint-guide,spec-index}.md` | `iterate-review` スキルを廃止し、`impact-converge`（設計・実装時）＋単発 `review-pr`（PR レビュー時）へ一本化。`review-pr` の `(A)` 必須修正を「受け入れ条件未達・機能バグ・破壊的書込/セキュリティ・テスト欠落・CI 失敗」の 5 種に限定し、`(B)` の 3 条件 AND を廃止 | `pytest tests/scripts/`, `python scripts/check_declarations.py`, `python scripts/check_agent_migration_sweep.py`, `bash scripts/check-markdownlint.sh` | pending |
| S1-3 | 1-3 | `scripts/check_screenshot_freshness.py`, `tests/scripts/test_check_screenshot_freshness.py`, `image/screenshot-manifest.json`, `gui/mutator.accepted.json`, `AGENTS.md`, `docs/{l2-workflow,testing-guide,declaration-catalog}.md` | mutation 台帳更新とスクリーンショット再撮影を PR 最終コミット時の 1 回に限定。`check_screenshot_freshness.py` から非描画ロジック（`gui/src/utils/**` 等）を除外。`mutator.accepted.json` の `reason` から行番号記述を廃止（`#1199` 統合） | `pytest tests/scripts/test_check_screenshot_freshness.py`, `python scripts/check_screenshot_freshness.py`, `cd gui && npm run test:mutation:status`, `bash scripts/check-markdownlint.sh` | pending |
| S1-4 | 1-4 | `AGENTS.md`, `docs/l2-workflow.md`, `docs/ui-interaction-spec.md`, `docs/knowledge/*.md`, `docs/declaration-catalog.md` | 規約文書から歴史的経緯・旧事故事例コラムを分離・削除して圧縮。`ui-interaction-spec.md` を画面責務・利用者に見える状態遷移・不変条件のみへ縮退 | `python scripts/check_declarations.py`, `python scripts/check_doc_code_refs.py`, `bash scripts/check-markdownlint.sh` | pending |
| S2-1 | 2-1 (`0.5.0`) | `Cargo.toml`（workspace）, `crates/allaganeye-core/**`, `crates/allaganeye-cli/**`, `gui/src-tauri/src/**`, `scripts/check_scope.py`, `tests/scripts/test_check_scope.py`, `docs/issue-policy.md` | Cargo workspace（`allaganeye-core` / `allaganeye-cli` / `gui/src-tauri`）を構築し、`gui/src-tauri/src/lib.rs`（9,321 行）を機能別モジュールとテストへ分割。新設パス（`Cargo.toml` / `crates/**`）を `check_scope.py` と `issue-policy.md` へ登録 | `cargo test --workspace --no-default-features`, `pytest tests/scripts/test_check_scope.py`, `bash scripts/wsl-gui-e2e.sh --workflow` | pending |
| S2-2 | 2-2 (`0.5.0`) | `gui/src/screens/*.tsx`, `gui/src/utils/**`, `gui/src/state/**`, `gui/mutator.config.ts`, `gui/mutation-baseline.json` | 画面 `.tsx` から業務・検証ロジックを `utils/`・`state/` の純関数へ抽出し、純描画層になった `screens/` を mutation 計測対象から外す | `cd gui && npm run lint && npm run typecheck && npm test && npm run build && npm run test:mutation`, `bash scripts/wsl-gui-e2e.sh --workflow` | pending |
| S3-1 | 3-1 (`0.5.0`) | `crates/allaganeye-core/src/{metadata,paths,highlights,clips,encoder,export,splitter}.rs`, `gui/src-tauri/src/**`, `gui/src/utils/clipWindow.ts` | 非 CV コア層を `allaganeye-core`（Rust）へ移植し、GUI の `export` / `clips` / エンコーダ列挙 / 区間計算をインプロセス呼び出しへ切替 | `cargo test --workspace`, parity JSON 突合テスト, `bash scripts/wsl-gui-e2e.sh --workflow` | pending |
| S3-2 | 3-2 (`0.5.0`) | `crates/allaganeye-core/src/{probe,detector,gpu_detector,scorebar,capture_region,vtuber_timeline,areamap,indicators}.rs` | 画像・映像検知層を C++ OpenCV 非依存の純 Rust（`image` / `imageproc` / `ndarray` 等）へ移植（凍結中の `audio/` は廃止）。Windows 実動画 GT ハーネス（G1〜G7）で精度検証 | `cargo test --workspace`, `bash scripts/wsl-gui-e2e.sh --workflow`, Windows 実機 G1〜G7 | pending |
| S3-3 | 3-3 (`0.5.0`) | `crates/allaganeye-cli/**`, `scripts/build-portable-zip.ps1`, `scripts/wsl-gui-{e2e,cleanup}.sh`, `scripts/check_{declarations,feature_announcement,version_consistency}.py`, `scripts/codegen/generate.py`, `docs/declaration-catalog.md`, `.github/workflows/*.yml`, `allaganeye/**`（削除）, `pyproject.toml`（削除） | `clap` 製 `allaganeye.exe`（`--no-audio` 後方互換無動作フラグ・exit code 0〜7/130 維持）へ完全切替し、製品 Python パッケージ・PyInstaller を撤去。`wsl-gui-{e2e,cleanup}.sh` のチェックアウト判定と `declaration-catalog`・各チェッカの参照先を Rust SSoT へ切り替え、残置する標準ライブラリ検査スクリプト用の軽量テスト実行経路を維持 | `cargo test --workspace`（`--no-audio`・全サブコマンド CLI 互換テスト含む）, `Invoke-Pester`, `bash scripts/wsl-gui-e2e.sh --workflow`, Portable ZIP ビルド・起動スモークテスト | pending |

---

## 2. Stage 1-1 の詳細設計

1. **二拠点（WSL2 + Windows）の単一チェックアウト運用と worktree 機構の撤去**:
   - **VS Code + WSL2**（ext4 単一リポジトリ、例: `$HOME/projects/allaganeye`）と **VS Code + Windows**（NTFS 単一リポジトリ）を責務に応じて併用し、いずれの拠点でも linked worktree は作らずブランチを切り替えて開発する（各拠点の `.venv`・`gui/node_modules`・`gui/src-tauri/target`、および WSL2 の `gui/.mutator` を常設再利用する）。
   - Pre-flight から「並行 worktree PR 重複確認（旧 Step 0 / Step 4）」および PR テンプレートの宣言フィールド 2 行を削除する。
   - `.github/workflows/pr-checklist.yml` の `validate-preflight-freshness` ジョブ、`.github/scripts/check-preflight-freshness.js`、`.github/scripts/check-preflight-freshness.test.js` を削除する（`docs/release-process.md` の required status checks 8 件には含まれていないことを確認済み）。
   - `AGENTS.md`・`docs/l2-workflow.md`・`docs/spec-index.md` から `resume-plan handoff protocol (EXECUTOR)` を削除する。
2. **変更規模に応じた 2 段階の PR 手続きと Phase 分割の事前検査**:
   - **Fast-Track（軽量変更）**: 変更行数が 100 行未満（追加＋削除 < 100 行）、外部入力境界・`metadata` スキーマ・CLI オプションの変更を含まず、かつ俯瞰レビュー起動条件に該当しない PR は、PR 本文を「概要（期待値・現状・修正内容の要約、Refs）」と「`#### Self-Test Report`（実行したチェックのみ `- [x]`）」の 10〜15 行程度で提出できる。`check-pr-checklist.js` はこの最小構成をそのまま通過する。
   - **Standard（通常変更）**: 従来どおり `期待値` / `現状` / `修正内容` / `受け入れ条件` / `Self-Test Report` を記載する。
   - **Phase 分割の事前強制**: `scripts/check_scope.py --base <ref>` に変更規模検査（既定: 変更ファイル数 > 30 または追加＋削除行数 > 1,000 で警告し exit 1、`--allow-large` で明示解除可）を追加し、PR 作成前に巨大 PR（PR `#1229` 型）を機械的に検知する。
3. **`empirical-prompt-tuning` の任意化**:
   - `AGENTS.md` および `docs/l2-workflow.md` の `skill 改修ワークフロー` を必須ゲートから任意リファレンスへ変更し、Self-Test Report の `### empirical prompt tuning` 記載必須・ブロッカー扱いを廃止する。

---

## 3. 波及・追加修正ログ（`impact-converge` R-W2 準拠）

| ID | 発見段階 | 波及対象 | 処置内容 | 状態 |
| --- | --- | --- | --- | --- |
| RP-01 | S1-1 事前影響確認 | `.github/workflows/check-pr-checklist-test.yml`, `.github/scripts/check-pr-checklist.{js,test.js}` | `check-preflight-freshness.test.js` 削除に合わせて runner coverage 件数下限と旧参照コメントを更新し、`nullglob` 空振りガードと 138 件のテスト緑を確認した | done |
| RP-02 | S1-1 事前影響確認 | `tests/scripts/test_skill_record_verification.py`, `docs/declaration-catalog.md` | `test_skill_record_verification.py` が `AGENTS.md` と `docs/l2-workflow.md` の変更収束・収束ゲート必須語を pin しているため、S1-1 では当該必須条項を維持し、`iterate-review` 関連 pin の整理は S1-2 で一括実施する | done |
| RP-03 | S1-1 事前影響確認 | `.agents/skills/release/SKILL.md`, `docs/release-process.md`, `.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.test.js` | `release/SKILL.md` Step 3-6 のリリース PR テンプレートからも `Pre-flight 時点の同 issue/base open PR` 2 行を撤去し、`pull_request_template.md` から CI 非対象の儀式用チェックボックス 11 個を削って 14 個（全件ゲート対象）＋冒頭 Fast-Track 案内へ簡素化した | done |
| RP-04 | S1-1 独立レビュー (`F1`/`F2`/`F4`) | `.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.test.js`, `docs/{l2-workflow,release-process,wsl-gui-test}.md`, `.agents/skills/{release,review-pr,gui-eval}/SKILL.md` | Fast-Track 定型本文に行頭 `- Refs #123`（`#1235` 元 issue 抽出互換）と `- CHANGELOG entry:`（リリース Step 3-3 互換）を追加。削除節 `§関連ドキュメント / マトリクス更新`・Pre-flight 改番・linked worktree 残存表現の参照をすべて現行見出しと単一リポジトリ運用に同期した | done |
| RP-05 | S1-1 独立レビュー (`F3`) | `docs/superpowers/plans/2026-12-18-process-slimming-and-rust-migration-plan.md` | Stage 2-1 の `check_scope.py` / `issue-policy.md` パス登録、Stage 3-3 の `wsl-gui-{e2e,cleanup}.sh` チェックアウト判定・`declaration-catalog` / チェッカ群 SSoT 切替・`--no-audio` 後方互換検証を台帳に反映済み | done |
| RP-06 | S1-1 独立レビュー (`F5`/`F6`/`F7`) | `scripts/check_scope.py`, `tests/scripts/test_check_scope.py` | ① multi-scope 時も早期 return せず Phase 分割サイズ検査を同時評価して両方出力する ② `-z --numstat` の rename/copy で `old_path` もスコープ判定に含めつつファイル数は 1 件として数える ③ `--max-files` / `--max-lines` の `>= 1` バリデーション（exit 2）と staged モードでのサイズ検査を追加した | done |
