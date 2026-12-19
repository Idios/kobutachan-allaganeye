# v0.4.0 残存 Issue 完了計画（PR #1229・#1237〜#1240 マージ後 → v0.4.0 リリース）

- **日付**: 2026-12-16（2026-12-17 `origin/develop-0.4.0` 最新化反映）
- **状態**: **承認済み**（Idios が 2026-12-16 に D1〜D11、2026-12-17 に D12〜D14 を承認）
- **基準 commit**: `80500b1`（`origin/develop-0.4.0`、PR `#1229` および `#1236` の PR `#1237`〜`#1240` マージ後）
- **対象**: open かつ非 `deferred` の全 **16 件**（個別 15 件 + トラッキング `#1227`）＋ リリース前セキュリティ / Dependabot / 収束検証
- **前提 plan**:
  - [`2026-12-12-v040-completion-plan.md`](./2026-12-12-v040-completion-plan.md)（PR `#1229` により Wave 1–3 の主要機能・バグ修正は完了・クローズ済み）
  - [`2026-12-16-wsl2-windows-parallel-dev-plan.md`](./2026-12-16-wsl2-windows-parallel-dev-plan.md)（PR `#1237`〜`#1240` により WSL2+Windows 二拠点並列開発・`.claude/` 廃止・`impact-converge` 導入・俯瞰レビューのモデル非依存化が先行完了）

---

## 0. 確定した判断事項（Idios 承認済み）

| ID | 対象 | 確定内容 |
| --- | --- | --- |
| D1 | 全体スコープ | 非 `deferred` の残存 15 件をすべて 0.4.0 開発完了（タグ打ち前）の Phase に組み込み、最後に `#1227` のリリース工程で `v0.4.0` を出荷する |
| D2 | `#742` | 現行 11 spawn site は Job Object tree-kill (`#756`) / Unix pgid / `explorer.exe .raw_arg` / binary stdout / stdin EOF に依存するため移行中止・close。未使用の `tauri-plugin-shell` 依存と `shell:allow-execute` / `shell:allow-spawn` 権限を削除し、監査 doc（7→11 箇所）と `apply_no_window` テスト（7→10 箇所）の抜け漏れも同時に直す |
| D3 | `#32` | `python-windows-path-sandbox` に未実行のまま残る Windows 専用 non-slow テスト 2 件（`test_ffmpeg_path.py` / `tests/hooks/test_scaffold.py`。`test_export_cli.py` / `test_minimap_command.py` は PR `#1237` で追加済み）を追加して 34/34 (100%) 化し（node 数は R-43 で実測）、現行 CI 範囲（Windows/Linux CI + WSL2 E2E、macOS・Windows フル FFmpeg は対象外）を `docs/testing-guide.md` に整合させて完了・close |
| D4 | `#1170` | 直接 pin の `tokio 1.52.1` (`RUSTSEC-2026-0386`) を `>=1.53.3` へ bump して ignore を 11→10 件へ削減。`audit.toml` の `proc-macro-error` 経路誤記と関連 doc を修正したうえで、残り 10 件の upstream 追跡として `#1170` を `deferred` へ移す |
| D5 | `#1234` | 起動条件 = `(a) 全ファイルが doc` OR `(b) specs/plans 新規追加` OR `(c) doc ファイル過半または doc 変更行数 >= 50 かつ全変更行数の 50% 以上`（`CHANGELOG.md` は比率・行数計算から除外）。PR `#1239` の先行対応（`.claude/` 廃止・`docs/overview-review-guide.md` 新設・`validateOverviewReviewRow` 化・`release` Step 0a-2 非依存化）を引き継ぎ、起動条件拡張と残存する `Zed+DeepSeek` 固定表現の掃き出しを完了させる |
| D6 | `#1235` | 「元 issue」定義を 1 箇所（`enforce-acceptance-criteria`）へ統一（`closingIssuesReferences` ∪ PR 本文の行頭/箇条書き `Refs #N` 複数対応、bare `#N`・散文中 `Refs` は除外、`Closes/Fixes/Resolves` は Iron Law 4 違反検知専用、finding は `FN` 形式）。`acceptance_criteria_status` を全 skill で統一（`○ / × / partial / n-a`）。PR `#1240` の `impact-converge` (`R-W1`–`R-W4`)・`計画・波及` 契約を保全しつつ重複・冗長手順を SSoT 参照へスリム化し、`test_skill_record_verification.py` を必須構造契約 pin へ同期 |
| D7 | `#1111` | repo root 直下の追跡済みドットファイル allowlist（現行 **3 件**: `.gitattributes`, `.gitignore`, `.markdownlint-cli2.yaml`。`.shellcheckignore` は PR `#1239` で削除済み）＋ root 直下の未許可スクリプト拡張子（`*.py` / `*.sh` / `*.ps1` / `*.mjs` / `*.js`）を CI で検出・禁止。`docs/l2-workflow.md` に `git add -A` / `git commit -a` 禁止を明記し、`.gitignore` に `.fix*.py` / `.tmp*` を追加 |
| D8 | `#1096` | `scripts/check_doc_code_refs.py` に `--superpowers`（検査）と `--fix`（一意候補の自動修正）を追加（CI は `docs/*.md` のまま維持）。`80500b1` 実測の壊れ相対リンク **190 件**（25 ファイル）のうち、実在 159 件＋移動済み 3 件＋`:209` 除去 2 件（計 **164 件**）をリンク修正し、PR `#1239` 削除対象 6 件＋旧 `.claude/skills/`・`CLAUDE.md`・ローカル絶対パス・未作成ファイル 20 件（計 **26 件**）をインラインコード表記へ変換して壊れリンク **0 件** にする |
| D9 | `#1204` / `#1203` | (1) rebase 等で内容一致祖先が無い場合も `merge-base(HEAD, DEFAULT_SINCE)` が有効ならその分岐点を `--since` ゲート基準に使う。(2) 既測定の台帳/marker があるのに基準を解決できない場合は fail-closed（exit 2、`MUTATION_ALLOW_UNGATED=1` のみ解除）、本当の初回のみ許可＋理由を `--plan` / stderr / 台帳メタへ記録。(3) `DEFAULT_SINCE` は現行 `origin/develop-*` を動的解決（または 1 箇所集約）＋ `docs/release-process.md` に切替手順を明記 |
| D10 | `#1199` / `#1137` / `#1138` / `#1145` | `#1199` は GUI 変更タスク完了後に WSL2 上で mutator の生成位置（key 突合）から `where` 全件と `reason` 内行番号を現行化。`#1137` は 4 画面全設定項目（PR `#1229` 新設の `並び順` / `上位 N 件` 含む、`束ね (秒)` の native `title` 撤去）＋ `HelpTip` 右端フリップ/クランプ対応。`#1138` は棚卸し・採否決定・doc 集約・再発防止チェックまで実施し、公開決定分は個別 issue 化（0.4.1/0.5.0）。`#1145` は新画面標準（Group B hover 付き `.backButton` / `70ch` `.purpose` / flex column `.errorMessage`）へ見た目を統一 |
| D11 | Dependabot / セキュリティ | `develop-0.4.0` 上で `cargo audit` / `npm audit` / `pip-audit` を実測し未解消脆弱性を全解消。未更新の Dependabot PR（`actions/cache v6`, `actions/setup-python v7`, `datamodel-code-generator 0.101.0`）は動作影響を確認して取り込み判断し、既解消済み（`prettier`, `typescript-eslint` 等）は `main` マージで自動解消 |
| D12 | `#1234` 互換/sweep (2026-12-17) | 現行 open PR に `Fable 俯瞰レビュー` 行を持つものは 0 件のため、`check-pr-checklist.js` の旧 Fable 互換 regex と `check-pr-checklist.test.js` の残置コメントを撤去する。`scripts/check_agent_migration_sweep.py` の `Zed + DeepSeek` 固定文言をモデル非固定へ改め、retired 済みの `Claude Fable` 等のホワイトリストも見直す（履歴・eval 除外は維持） |
| D13 | `release/SKILL.md` (2026-12-17) | `.agents/skills/release/SKILL.md` Step 3-6 のリリース PR テンプレートに欠落している `#### Self-Test Report` 節（`validate-checklist` fail-closed で落ちる穴）を Phase 1（`#1234` または `#1235`）で先行修正する |
| D14 | Phase 3 スクショ撮影拠点 (2026-12-17) | `#1145` / `#1137` に伴う README スクショ 8 枚は **WSL2 拠点で 8 枚すべて一括再撮影**し、Noto CJK フォントへの統一とフォント差異を PR 本文・`image/screenshot-manifest.json` に明記する（`scripts/capture-readme-screens.mjs` のルールに準拠） |

---

## 1. 全体 Phase 構成・二拠点分担・依存関係

手戻り（同一ファイルの重複編集、行番号再ドリフト、44 分かかる full mutation 計測の複数回実行）をゼロにし、[`docs/l2-workflow.md`](../../l2-workflow.md) §二拠点並列開発（WSL2 + Windows）に沿う形で以下の **5 Phase** で実行する。

```mermaid
graph TD
  P1[Phase 1 [WSL2]: レビュー基盤・プロセス整備<br/>#1234 → #1235 → #1111] --> P2[Phase 2 [WSL2 + Win CI]: 品質ゲート・テスト・Rust 基盤<br/>#1204+#1203 / #742 / #1170 / #997 / #32]
  P2 --> P3[Phase 3 [WSL2]: GUI 設定整理・骨格共通化・UX・mutant<br/>#1138 → #1145 → #1137 → #1197]
  P3 --> P4[Phase 4 [WSL2]: 台帳・リンク完全収束<br/>#1199 + #1203 mutator.config.ts / #1096]
  P4 --> P5[Phase 5 [WSL2 + Windows]: v0.4.0 最終検証・リリース出荷<br/>#1227 セキュリティ / ゲート G4-G7・M4-M7 / 版 bump / タグ]
```

### Phase 順序・二拠点分担の設計根拠

1. **Phase 1（WSL2）を最初にする理由**: Phase 2 以降の全 PR が、新しい俯瞰レビュー起動条件 (`#1234`)・統一されたレビュー skill (`#1235`)・作業用 script 混入 CI ガード (`#1111`) のもとで検証される。`#1234` を `#1235` より先に片付けることで `review-pr/SKILL.md`・`AGENTS.md`・`docs/l2-workflow.md`・`release/SKILL.md` の編集衝突を防ぐ。
2. **Phase 2（WSL2 + Windows CI）で mutation ゲート (`#1204` / `#1203`) を先に直す理由**: Phase 3 の GUI 大規模編集（`#1145` / `#1137` / `#1197`）を、rebase 耐性と fail-closed を備えた mutation ゲートの上で検証できる。ただし `gui/mutator.config.ts` のコメント修正（`#1203` 項目 4）は `config.hash` を変えて full 計測（~44 分）を引き起こすため、**Phase 4 の `#1199` とまとめて WSL2（Node 24+）で 1 回だけ full 計測**する。
3. **Phase 3（WSL2 完結）内の順序 (`#1138` → `#1145` → `#1137` → `#1197`) の理由**:
   - `#1138` の CLI 到達性結論（特に `clips --gap` 等の扱い）が `#1137` のヘルプ文言の前提になる。
   - `#1145` で画面骨格 CSS / `<ScreenHeader>` を共通化してから `#1137` で 4 画面へ `HelpTip` を展開すると、レイアウト調整とスクリーンショット 8 枚一括再撮影（WSL2 実施、D14）の手戻りが最小化される。
   - mutation testing は `docs/testing-guide.md` の新方針に従い **WSL2 (Node 24+ ext4) に一元化**する。
4. **Phase 4（WSL2）を Phase 3 の後にする理由**:
   - `#1199`（`mutator.accepted.json` の `where` / `reason` 行番号現行化）は GUI ソース変更がすべて終わった後に実行しないと、直後の編集で再びドリフトする。
   - `#1096`（`docs/superpowers/**` リンク切れゼロ化）を Phase 4 に置くことで、Phase 1–3 で新規追加された plan / spec も含めて最終的に 0 件へ収束できる。
5. **Phase 5（WSL2 + Windows）の拠点分担**:
   - **WSL2**: セキュリティ監査（`cargo audit` / `npm audit` / `pip-audit`）、全 repo ガード・lint・unit test・WSL2 GUI E2E・G5 (`test_highlight_scoring_gt.py`)、Step 0a-2 俯瞰レビュー、Step 3 バージョンバンプ PR。
   - **Windows**: 実動画 slow ゲート **G4 / G6 / G7**（`E:\` 実録画。`/mnt/e` 経由の WSL2 実行は禁止）、Idios 実機確認 **M4–M7**（WebView2 / `explorer.exe` / NVENC / Portable ZIP 起動）、`scripts/build-portable-zip.ps1` による Portable ZIP ビルドおよび Pester 検証。

---

## 2. 変更台帳（`impact-converge` R-W1 準拠）

| ID | Phase | 優先度 | Issue | 実行拠点 | 主な対象ファイル | 変更内容サマリ | 主な検証方法 | 状態 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| T-01 | 1-1 | P1 | `#1234` | WSL2 | `.github/scripts/check-pr-checklist.js` & `.test.js`, `.github/pull_request_template.md`, `docs/overview-review-guide.md`, `scripts/check_agent_migration_sweep.py` & tests, `AGENTS.md`, `docs/l2-workflow.md`, `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py`, `.agents/skills/{review-pr,iterate-review,release,gui-eval}/SKILL.md`, 残存 `Zed`/`DeepSeek` doc 群 | `launchConditionApplies` 拡張（`CHANGELOG.md` 除外 + 過半 / >=50行 & >=50%）、旧 Fable 互換 regex・残置コメント撤去、sweep の `Zed+DeepSeek`/`Claude Fable` 見直し、残存 `Zed`/`DeepSeek` 固定散文掃き出し、`release/SKILL.md` Step 3-6 に `#### Self-Test Report`＋Pre-flight 宣言 2 行追加、`declaration-catalog.md` 登録 | `node --test .github/scripts/*.test.js`（PR `#1108` red 実証含む）, `pytest tests/scripts/...`, `python3 scripts/check_agent_migration_sweep.py`, `bash scripts/check-markdownlint.sh` | 完了 |
| T-02 | 1-2 | P1 | `#1235` | WSL2 | `.agents/skills/{enforce-acceptance-criteria,review-pr,iterate-review,close-issue,scope-guard,release}/SKILL.md`, `.agents/skills/review-pr/eval/reports/iter_1235_review_skills_redesign.md`, `docs/{l2-workflow,output-spec,markdownlint-guide,declaration-catalog}.md`, `tests/scripts/{test_skill_record_verification,test_check_declarations}.py` | 「元 issue」定義を `enforce-acceptance-criteria` へ一本化（CRLF・フェンス・コメント・複数 `Refs` 対応、bare `#N` 除外、`ACN`/`FN` 分離）、判定記号 4 値統一、`impact-converge` 契約保全下のスキル構造スリム化、外部参照同期、EPT 実施 | `pytest tests/scripts/...`, `node --test .github/scripts/*.test.js`, PR `#1108` 相当 CRLF 実測検証, EPT Iteration 0/1 | 完了 |
| T-03 | 1-3 | P1 | `#1111` | WSL2 | `scripts/check_root_dotfiles.py`（新設）, `tests/scripts/test_check_root_dotfiles.py`（新設）, `.gitignore`, `.github/workflows/ci.yml`, `docs/l2-workflow.md`, `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | root 追跡ドットファイル allowlist（**3 件**: `.gitattributes`, `.gitignore`, `.markdownlint-cli2.yaml`）＋ root 直下スクリプト拡張子禁止ガード新設、`git add -A` 禁止規約、`.gitignore` 汎用一時パターン追記 | `pytest tests/scripts/test_check_root_dotfiles.py tests/scripts/test_check_declarations.py`, `.tmp_probe.py` / `tmp_probe.py` red 実証 | 完了 |
| T-04 | 2-1 | P1/P2 | `#1204` + `#1203` | WSL2 | `gui/scripts/mutation.mjs`, `gui/mutator.config.ts`, `gui/mutation-baseline.json`, `tests/scripts/test_mutation_wrapper_base_fallback.py`, `docs/testing-guide.md`, `AGENTS.md`, `docs/release-process.md`, `docs/declaration-catalog.md` | rebase 時 `merge-base..HEAD` ゲートフォールバック、既測定時 fail-closed（`MUTATION_ALLOW_UNGATED=1` 解除）、構造化理由と台帳 `gate` メタ記録、`DEFAULT_SINCE` 動的解決・移行手順明記、未 pin 4 分岐テストと `#1203` 全 10 項目（`mutator.config.ts` コメント含む）完結＋WSL2 初回 full run で `FRESH` 認証 | `pytest tests/scripts/test_mutation_wrapper_base_fallback.py`, `cd gui && npm run test:mutation -- --plan`, `cd gui && npm run test:mutation && npm run test:mutation:status`, `bash scripts/check-markdownlint.sh` | 完了 |
| T-05 | 2-2 | P2 | `#742` | WSL2 (+ Win CI) | `gui/src-tauri/Cargo.toml` & `Cargo.lock`, `gui/src-tauri/src/lib.rs`, `gui/src-tauri/capabilities/default.json`, `gui/src-tauri/src/process_util/mod.rs`, `docs/process-tree-orphan-audit.md`, `tauri-plugin-shell` 参照 doc 群 | 移行中止の根拠明記＋未使用 `tauri-plugin-shell` 依存・初期化・`shell:allow-*` 権限撤去、`apply_no_window` 検査 7→10 箇所＋新規サイト検出化、`process-tree-orphan-audit.md` 7→11 箇所更新 | `cd gui/src-tauri && cargo test --lib --no-default-features`, `cargo audit`, WSL2 `gui-eval`（`wsl-gui-e2e.sh --workflow --keep-temp` + `--skip-build` + `wsl-gui-cleanup.sh --apply`） | 完了 |
| T-06 | 2-3 | P2 | `#1170` | WSL2 | `gui/src-tauri/Cargo.toml` & `Cargo.lock`, `gui/src-tauri/.cargo/audit.toml`, `gui/src-tauri/src/process_util/mod.rs`, `.github/workflows/security-audit.yml`, `docs/ci-security-audit.md`, `docs/declaration-catalog.md`, `#1170` | `tokio` を `=1.54.2` へ bump（`RUSTSEC-2026-0386` 解消: ignore 11→10 件）、`proc-macro-error`・`unic-*` 経路コメント訂正、関連 doc 同期、`#1170` を残 10 件へ更新し `deferred` 化 | `cargo audit --file gui/src-tauri/Cargo.lock`, `cd gui/src-tauri && cargo audit --deny warnings`, `cargo test --lib --no-default-features`, WSL2 `gui-eval` | 完了 |
| T-07 | 2-4 | P2 | `#997` | WSL2 | `tests/test_areamap_slow.py`, `tests/test_areamap.py`, `docs/testing-guide.md` | `_EXCLUDED_GT_CASES` 導入＋slow テストの parametrize 導出化、CI で常時走る non-slow 被覆強制ガードと red 実証テストを `tests/test_areamap.py` へ追加 | `pytest tests/test_areamap.py`（non-slow で CI 常時発火）, red 注入テスト pass | 完了 |
| T-08 | 2-5 | P3 | `#32` | WSL2 + Win CI | `.github/workflows/ci.yml`, `tests/test_ffmpeg_path.py` / `tests/hooks/test_scaffold.py`（必要時）, `docs/testing-guide.md`, `docs/gui-development.md` | `python-windows-path-sandbox` に残り未実行 Windows 専用テスト 2 件を追加（32/34 → 34/34 = 100%。node 数を実測で数えると Windows 専用 non-slow テストは 34 nodeid。R-43）、現行クロスプラットフォームテスト範囲を `docs/testing-guide.md` に整合させて close | CI `python-windows-path-sandbox` (`windows-latest`) が追加 2 nodeid を実行して PASS し、Windows 専用 non-slow テスト 34 nodeid を全件選択する（PR `#1249` 実測: 第 1 行 332 passed / 6 skipped / 4 deselected、第 2 行 4 passed。skip は POSIX 専用 4 件と `LongPathsEnabled=1` の runner で self-skip する `test_exists_still_reports_missing_files_behind_max_path`・`test_deep_repo_root_is_structural_not_green` の 2 件。R-44） | 完了 |
| T-09 | 3-1 | P2 | `#1138` | WSL2 | `docs/ui-interaction-spec.md`, `docs/gui-development.md`, `docs/tuning-guide.md`, `docs/l2-workflow.md`, `.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.test.js`（box 変更時）, `docs/declaration-catalog.md`（必要時） | 全 9 コマンド最新オプション棚卸し表・Idios 採否決定・SSoT 集約・PR テンプレート再発防止チェック（`17 box` pin 同期、R-46）・公開決定分の個別 issue 化 | `node --test .github/scripts/check-pr-checklist.test.js`, `python3 scripts/check_declarations.py`, `bash scripts/check-markdownlint.sh` | 完了 |
| T-10 | 3-2 | P2 | `#1145` | WSL2 | `gui/src/styles/screen-layout.module.css`（新設）, `gui/src/components/ScreenHeader.tsx` & `.test.tsx`（新設）, 6 画面 `.{tsx,module.css}`, `image/01-drop.png`〜`08-clips.png`, `image/screenshot-manifest.json`, `docs/ui-architecture.md` | 共通 CSS Module + `<ScreenHeader>` 集約、新画面標準（Group B hover `.backButton` / `70ch` `.purpose` / flex column `.errorMessage`）へ見た目統一、WSL2 で 8 枚一括再撮影（フォント差異明記） | `cd gui && npm run lint && npm run typecheck && npm test && npm run build && npm run test:mutation && npm run test:mutation:status`, `python3 scripts/check_screenshot_freshness.py`, WSL2 `gui-eval` | 完了（PR `#1260`） |
| T-11 | 3-3 | P2 | `#1137` | WSL2 | `gui/src/components/HelpTip.{tsx,module.css}` & tests, `gui/src/constants/helpText.ts`（新設）, `{Clips,Minimap,Indicators,Export}Screen.tsx` & `.test.tsx`, `image/*`, `docs/ui-interaction-spec.md`, `CHANGELOG.md` | `HelpTip` 水平右端フリップ実装、4 画面全設定項目展開（`Clips` 6 項目 [`束ね` native `title` 撤去]・`Minimap`・`Indicators` 共通文言・`Export`）、`ui-interaction-spec.md` 陳腐化（`4→5 項目`）修正、WSL2 で 8 枚一括再撮影 | `cd gui && npm run lint && npm run typecheck && npm test && npm run build && npm run test:mutation && npm run test:mutation:status`, `python3 scripts/check_screenshot_freshness.py`, `python3 scripts/check_changelog_style.py`, WSL2 `gui-eval` | 完了（PR `#1261`） |
| T-12 | 3-4 | P3 | `#1197` | WSL2 | `gui/src/utils/namePatternSandbox.test.ts`, `gui/mutation-baseline.json` | 残未検出 mutant 2 件（`1dsw1wuddok`, `y5est4lcnw`）をテスト追加で kill、`path.ts` の解消済み 2 件と合わせ 1 ファイル計測 `Survived: 0` 実証 | `cd gui && npx mutator --include src/utils/namePatternSandbox.ts --reporter agent`, `--include src/utils/path.ts --reporter agent`, `npm run test:mutation` & `test:mutation:status` | 完了 |
| T-13 | 4-1 | P2 | `#1199`（close 済）/ `#1203`（close 済） | WSL2 | `gui/mutator.accepted.json`, `gui/mutation-baseline.json`, 本計画書 | `#1199` は PR `#1253`（`reason` 行番号除去）・`#1259`（`listMutants` 照合で `where` 74 件現行化）・PR `#1260`/`#1261` の再同期で close 済み、`#1203` は PR `#1244`（`mutator.config.ts` コメント含む）で close 済み。4-1 実装で `where` 117 件（行 41・列 117）を `listMutants` 生成値へ再同期し `missing 0`・`whereDiff 0` を実測、`MUTATION_FULL=1` の最終 full 認証完走→ `gui/mutation-baseline.json` を `mode: full` で更新し `FRESH` 確認 | 機械照合（不一致 0・missing 0）, `pytest tests/scripts/test_mutator_accepted_reasons.py`, `cd gui && MUTATION_FULL=1 npm run test:mutation && npm run test:mutation:status` (`FRESH`), CI `mutation-baseline` 緑 | 完了 |
| T-14 | 4-2 | P2 | `#1096` | WSL2 | `scripts/check_doc_code_refs.py`, `tests/scripts/test_check_doc_code_refs.py`, `docs/superpowers/{specs,plans}/*.md`（25 ファイル）, `AGENTS.md`, `docs/testing-guide.md` | `--superpowers` / `--fix`（`--dry-run` 含む）実装、docstring `"168 本"` 更新、全 190 件の壊れリンクを 0 件へ収束（164 リンク修正 + 26 インラインコード化）、手順と除外記述同期 | `python3 scripts/check_doc_code_refs.py --superpowers` (0 件), `pytest tests/scripts/test_check_doc_code_refs.py` (red 実証含む), `bash scripts/check-markdownlint.sh` | won't-fix (2026-12-18 メンテ不要で close) |
| T-15 | 5 | P1 | `#1227` | WSL2 + Windows | バージョン 7 箇所、`CHANGELOG.md`、セキュリティ修正対象、`release/v0.4.0 → main` PR、`v0.4.0` タグ | セキュリティ/Dependabot 監査・全ガード収束・`release` skill 実行（Step 0a / 0a-2 / 0b-0c / 3 / 4 / 5）・自動ゲート G4–G7・Windows 実機 M4–M7・Portable ZIP 二段確認・タグ打ち・`#1227` close・`develop-0.5.0` 作成 | 全 CI ジョブ 21 件＋`security-audit`＋`release-build` 緑、G4–G7 (collect > 0)、M4–M7 実機、本番 ZIP 起動確認 | 進行中（Draft PR まで） |

---

## 3. Phase 別詳細計画（コード・テスト・ドキュメント影響範囲と仕様抜け漏れ対策）

> **全 PR 共通の収束規律**（[`AGENTS.md`](../../../AGENTS.md) §Iron Law 3 / §Iron Law 6 / §レビュー収束の定義、[`docs/l2-workflow.md`](../../l2-workflow.md) §変更収束ワークフロー）:
>
> - 各 PR 着手前に本計画書の変更台帳を確認し、実装・テスト・レビュー中に判明した直接の波及は**その場で無記録に直さず §4 波及・追加修正ログへ追記してから**修正・テストを反復し、未処理波及 0 件まで収束させる（`impact-converge` `R-W2` / `R-W3`）。
> - PR 作成前に `python3 scripts/check_scope.py --base origin/develop-0.4.0`（`scope-guard`）、path 別チェック（Python / GUI / Rust / mutation status / markdownlint / repo ガード）、Pre-flight Step 0–5（Codex adversarial-review 含む）を通過させる。
> - PR 本文の Self-Test Report / 収束ゲート欄に `計画・波及収束: docs/superpowers/plans/2026-12-16-v040-remaining-issues-plan.md / 波及 <N> 件 (未処理 0 件)` を 1 行記録する（`R-W4`）。
> - `gui/src/**` / `gui/src-tauri/**` を変更する PR は WSL2 上で `gui-eval` 手順（`env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp` → `env -u TMPDIR bash scripts/wsl-gui-e2e.sh --skip-build` → `env -u TMPDIR bash scripts/wsl-gui-cleanup.sh --apply`。常設リポジトリへ `--workspace` は禁止）を実施し、cleanup 結果を PR 本文に記録する。
> - 同じ事実を 2 spot 以上に書く場合は必ず [`docs/declaration-catalog.md`](../../declaration-catalog.md)（現在 29 ID）と `tests/scripts/test_check_declarations.py` を同時更新する。
> - PR マージ後の issue クローズは `close-issue` skill で受け入れ条件を base ブランチ上で実測再検証してから行う（`Closes` / `Fixes` / `Resolves` 禁止）。

---

### Phase 1: レビュー基盤・開発プロセス整備（WSL2）

#### 1-1. `#1234` レビューの起動条件と起動方法の見直し（Fable 固定前提の廃止）

**PR `#1239` で先行完了した項目（重複作業しない）**

- `.claude/` 全体（`.claude/agents/allaganeye-fable-consult.md` 含む）は削除済み、汎用観点 doc [`docs/overview-review-guide.md`](../../overview-review-guide.md) が新設済み。
- `.github/scripts/check-pr-checklist.js` の `validateOverviewReviewRow` 化、`.github/pull_request_template.md` の `俯瞰レビュー (#945)` 化および box 数同期（`25 total / 14 gated`）、`.agents/skills/release/SKILL.md` Step 0a-2 および `.agents/skills/review-pr/SKILL.md` のモデル非依存化、`AGENTS.md` §モデルルーティング刷新は完了済み。

**本タスクで実装する残件・抜け漏れ対策（D5 / D12 / D13）**

- **起動条件 (`launchConditionApplies(files)`) の拡張**:
  - `isDocPath(p)` は `docs/` 配下または `.md` 末尾。ただし **`CHANGELOG.md` は比率・行数計算の対象外**とする。
  - 起動条件 = 以下のいずれかを満たすとき `true`:
    1. `CHANGELOG.md` 除外後の対象ファイルが非空かつ全変更ファイルが doc
    2. `docs/superpowers/specs/` または `docs/superpowers/plans/` に `status === 'added'` のファイルがある
    3. `CHANGELOG.md` 除外後の doc ファイル数が全変更ファイル数の **過半**（`docCount * 2 > totalCount`）
    4. `CHANGELOG.md` 除外後の doc 変更行数（`additions + deletions`）が **50 行以上** かつ全変更行数の **50% 以上**
  - **検証すべきエッジケース**:
    - PR `#1108` 相当（docs 8 + test 1 行）→ **発火 (`true`)**（修正前 `false` の red 実証を記録）
    - code 1 ファイル 10 行 + doc 1 ファイル 80 行（ファイル数半々だが doc 行数 88% >= 50 行）→ **発火 (`true`)**
    - code 主体（code 3 ファイル 120 行 + doc 1 ファイル 10 行）→ **非発火 (`false`)**
    - code 1 ファイル 20 行 + `CHANGELOG.md` 60 行 → **非発火 (`false`)**
    - `CHANGELOG.md` 単体変更 → **非発火 (`false`)**
    - `pulls.listFiles` API 失敗 / 切り詰め時は従来どおり **fail-closed**
- **旧 Fable 互換と sweep ルールの整理（D12）**:
  - `.github/scripts/check-pr-checklist.js` の旧 `Fable 俯瞰レビュー` 互換 regex を撤去し、`check-pr-checklist.test.js` の取り残しコメント（`Fable 検査の`）と旧互換テストを整理する。
  - `scripts/check_agent_migration_sweep.py`（および `tests/scripts/test_check_agent_migration_sweep.py`）に残る `Zed + DeepSeek` 固定の stderr hint・コメントをモデル非固定へ改め、retired 済みの `Claude Fable` 等のホワイトリストを見直す（履歴・eval 除外は維持）。
- **残存する `Zed` / `DeepSeek` 固定表現の掃き出し**:
  - `.agents/skills/iterate-review/SKILL.md`（`DeepSeek の直接レビューで代替実行しました`）、`.agents/skills/review-pr/SKILL.md`、`AGENTS.md`（6 箇所）、`docs/l2-workflow.md`（`Zed` 10 / `DeepSeek` 14）、`docs/guard-integration.md`、`docs/bug-report-guide.md`、`docs/design-overview.md`、`docs/issue-policy.md`、`docs/knowledge/README.md`、`.agents/skills/gui-eval/SKILL.md` を全走査し、歴史記述を除いて現行のツール・モデル非固定運用へ統一する。
- **`release/SKILL.md` Step 3-6 テンプレートの穴修正（D13）**:
  - `.agents/skills/release/SKILL.md` のリリース PR 本文テンプレートに `#### Self-Test Report` 節（必須行＋`俯瞰レビュー`・`計画・波及収束` スロット）を追加し、CI `validate-checklist`（fail-closed）と完全整合させる。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (CI) | `.github/scripts/check-pr-checklist.js` | `launchConditionApplies` 拡張（`CHANGELOG.md` 除外 + 過半 / >=50行 & >=50%）、旧 `Fable` 互換 regex 撤去 |
| コード (ガード) | `scripts/check_agent_migration_sweep.py` | `Zed + DeepSeek` 固定文言のモデル非固定化、`Claude Fable` 等のホワイトリスト見直し |
| テンプレート | `.github/pull_request_template.md` | 俯瞰レビュー起動条件コメントを新ルールに同期（手段/モデル記入案内含む） |
| Skill | `.agents/skills/review-pr/SKILL.md`, `.agents/skills/iterate-review/SKILL.md`, `.agents/skills/gui-eval/SKILL.md` | 起動条件の記述同期、残存 `DeepSeek` / `Zed` 固定表記をモデル非固定へ置換 |
| Skill | `.agents/skills/release/SKILL.md` | Step 3-6 リリース PR 本文テンプレートに `#### Self-Test Report` 節を追加し `validate-checklist` 整合を確保（D13） |
| ドキュメント | `docs/overview-review-guide.md`, `AGENTS.md`, `docs/l2-workflow.md` | 起動条件（`#945` の旧 2 条件記述を新 4 条件へ更新）および残存 `Zed`/`DeepSeek` 固定表現を同期 |
| ドキュメント | `docs/declaration-catalog.md` | `sweep-classes` / `sweep-exclusions` / `zed-hook-fallbacks` / `model-routing` の記述整合を確認・更新 |
| ドキュメント | `docs/guard-integration.md`, `docs/bug-report-guide.md`, `docs/design-overview.md`, `docs/issue-policy.md`, `docs/knowledge/README.md` | 残存する `Zed` / `DeepSeek` 固定表現を現行運用へ整合 |
| テスト | `.github/scripts/check-pr-checklist.test.js` | PR `#1108` red 実証、過半 / 50行・50% / `CHANGELOG.md` 除外 / code 主体非発火 / fail-closed テスト追加、旧 Fable 互換コメント・テスト整理 |
| テスト | `tests/scripts/test_check_agent_migration_sweep.py`, `tests/scripts/test_check_declarations.py` | positive / negative fixture および declaration 一致テストを同期 |

---

#### 1-2. `#1235` LLM 性能向上を踏まえてレビュー系 skill の内容を見直す

**仕様の確定点・抜け漏れ対策（D6）**

- **「元 issue」抽出定義の SSoT 一本化**:
  - 置き場: `.agents/skills/enforce-acceptance-criteria/SKILL.md` を SSoT とし、`review-pr`・`iterate-review`・`close-issue`・`docs/l2-workflow.md` はそこを参照（複製しない）。
  - 厳密定義:
    1. GitHub API の `closingIssuesReferences`（存在する場合）
    2. PR 本文の各行のうち **行頭または箇条書き先頭**（`^([-*]\s+)?`）に `Refs` / `Ref` キーワードを置く行から `#(\d+)` を全件抽出（`Refs #123 #456` / `Refs #123, #456` 複数形式にも対応）。
    3. 本文中の bare `#N` や散文途中の `Refs #N` は **元 issue として拾わない**。
    4. `Closes` / `Fixes` / `Resolves` は元 issue 抽出ではなく **Iron Law 4 違反検出専用**。
    5. 元 issue が 0 件の PR（孤立 PR、例: PR `#1108`）の文言と扱いを `review-pr`・`enforce-acceptance-criteria`・`iterate-review` で完全一致させる。
    6. レビューコメント・対応表の finding 番号は `#1` ではなく **`F1`, `F2`（`FN` 形式）** を使い、無関係な GitHub issue へ参照記録を作る副作用を構造的に防ぐ。
- **`acceptance_criteria_status` 判定記号の統一**:
  - `review-pr`（4 値: `○ / × / partial / n-a`）・`iterate-review`（3 値: `○ / × / partial`）・`close-issue`（4 値日本語: `○ / × / 部分的 / 実測必要`）・`enforce-acceptance-criteria`（`✓`）の分裂を統一（`○ / × / partial / n-a` を共通記号とし、`close-issue` の実測必要状態は別列または明確な定義へ整理）。
- **PR `#1240` 新設契約を保全した構造スリム化**:
  - 対象: `review-pr` (996 行) / `iterate-review` (660 行) / `close-issue` (429 行) / `enforce-acceptance-criteria` (93 行)（`scope-guard` 122 行と `impact-converge` 125 行は PR `#1240` で刷新済みのため整合確認のみ）。
  - **`impact-converge` (`R-W1`–`R-W4`)・`review-pr` (`R-P1` `計画・波及`)・`iterate-review` (`R-I11` `計画・波及`) の契約と pin を絶対に壊さない**。
  - 収束ゲート（SSoT: `AGENTS.md`）、(A)/(B)/(C) トリアージと (B) 3 条件 AND（SSoT: `docs/l2-workflow.md`）、Codex 実行/非起動理由（SSoT: `docs/l2-workflow.md`）、`Closes/Fixes/Resolves` 検査、冗長な Red Flags の繰り返しを SSoT 参照へ整理する。
  - **EPT（empirical-prompt-tuning）必須**: 見直し方針・削減対象・変更前後の評価シナリオ（孤立 PR `#1108` 相当含む）の検証結果を PR 本文に記録する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| Skill | `.agents/skills/enforce-acceptance-criteria/SKILL.md` | 「元 issue」抽出定義 SSoT + `FN` 形式回避策 + 孤立 PR 文言 + 判定記号統一を確定 |
| Skill | `.agents/skills/review-pr/SKILL.md`, `.agents/skills/iterate-review/SKILL.md`, `.agents/skills/close-issue/SKILL.md` | 重複手順削減、元 issue 抽出を SSoT 参照へ統一、`acceptance_criteria_status` 統一（`R-P1` / `R-I11` の `計画・波及` 契約は保全） |
| Skill | `.agents/skills/scope-guard/SKILL.md`, `.agents/skills/impact-converge/SKILL.md` | 他 skill との参照整合のみ確認 |
| ドキュメント | `AGENTS.md` | §レビュー収束の定義の発火点記述をスリム化後の見出し・構造に同期 |
| ドキュメント | `docs/l2-workflow.md` | **陳腐化修正**: `close-issue` Step 2 の旧 `grep -oE '#[0-9]+'` 記述を新 SSoT 参照へ修正 |
| ドキュメント | `docs/declaration-catalog.md` | `convergence-gate` / `change-convergence-workflow` / `prose-not-restatement` / `codex-invocation` の参照先整合を確認・更新 |
| テスト | `tests/scripts/test_skill_record_verification.py` | 旧見出し・箇条書き prefix の硬直 pin を必須構造契約 pin へ同期（PR `#1240` の `IMPACT_CONVERGE` / `change-convergence-workflow` / 外部 5 スキル非同梱 pin は維持）。**新規テスト**: PR `#1108` 孤立 PR 判定一致、`Refs #10 #20` 複数抽出、bare `#1` 非抽出を検証 |
| テスト | `tests/scripts/test_skill_reword_rule_refs.py` | スリム化後も reword→削除ルールの参照契約が通ることを確認 |
| Eval | `.agents/skills/*/eval/**` | 契約変更に伴う期待値差分があれば更新 |

---

#### 1-3. `#1111` 作業用 script の commit 混入を検出器で防ぐ

**仕様の確定点・抜け漏れ対策（D7）**

- **検出器 `scripts/check_root_dotfiles.py`**（Python stdlib のみ、`--repo-root` 対応、UTF-8 reconfigure、exit `0 = OK / 1 = 違反 / 2 = 構造エラー`）:
  - `git ls-files` のうち repo root 直下（パスに `/` を含まない）ファイルを検査する:
    1. basename が `.` で始まるファイル: **allowlist 3 件**（`.gitattributes`, `.gitignore`, `.markdownlint-cli2.yaml`。`.shellcheckignore` は PR `#1239` で削除済みのため含めない）以外は exit 1。
    2. 拡張子が作業用スクリプト系（`.py`, `.sh`, `.ps1`, `.mjs`, `.js`）のファイル: repo root 直下に置くことを禁止し exit 1（正規スクリプトは `scripts/` 配下へ置く契約。`tests/scripts/poc_vtuber_timeline/` 等のサブディレクトリ追跡ファイルは対象外）。
  - allowlist 追加時は script docstring に理由記載必須とする規約を明記。
  - **3 点セット遵守**: ①発火点（`ci.yml` の step と `scripts/check_root_dotfiles.py`）、②非実施時の記録義務（CI gate のため非実施なし、allowlist 追加時のみ理由必須）、③red 実証（`.tmp_probe.py` と `tmp_probe.py` を仮 `git add` して exit 1 → 削除で exit 0）。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (ガード) | `scripts/check_root_dotfiles.py` | 新規作成（root dotfile allowlist 3 件 + root スクリプト拡張子禁止） |
| 設定 | `.gitignore` | `.fix*.py`, `.tmp*` 等の汎用一時ファイルパターン追加（現行追跡 11 root ファイルと競合しないことを確認） |
| CI | `.github/workflows/ci.yml` | `python` job に `python scripts/check_root_dotfiles.py` step を追加 |
| ドキュメント | `docs/l2-workflow.md` | §PR 作成規約に「`git add <path>` で明示追加、`git add -A` / `git commit -a` 禁止、一時スクリプトは repo 外 temp に置く」＋ 3 点セット記述を追加 |
| ドキュメント | `docs/declaration-catalog.md` | 2 spot 以上に規約・allowlist を書くため新規行を追加（29 → 30 ID） |
| テスト | `tests/scripts/test_check_root_dotfiles.py` | allowlist 3 件 PASS、削除済み `.shellcheckignore` 復活や未許可 dotfile (`.fix5_prbody.py`) FAIL、root 直下スクリプト (`tmp_fix.py`, `scratch.sh`) FAIL、サブディレクトリ正規ファイル PASS、red 実証テスト |
| テスト | `tests/scripts/test_check_declarations.py` | `EXPECTED_IDS` に新規 ID を追加 |

---

### Phase 2: 品質ゲート・テスト・Rust 基盤（WSL2 + Windows CI）

#### 2-1. `#1204` + `#1203`（`mutator.config.ts` コメント以外）mutation ゲートの rebase 穴修正と残存ドリフト解消

**仕様の確定点・抜け漏れ対策（D9）**

- **`#1204`（rebase 時のゲート抜け + fail-closed）**:
  - `gui/scripts/mutation.mjs` の `resolveGateBase`:
    1. 従来どおり `previous.head` が `HEAD` の祖先なら `previous.head` を使用。
    2. そうでなければ `findContentMatchingAncestor(previous)` を試行。
    3. **新設フォールバック**: (1)(2) で決まらない場合でも、`merge-base(HEAD, DEFAULT_SINCE)` が解決でき、かつ `base !== HEAD` であれば、**その分岐点を `--since <base> --fail-on-survived` のゲート基準に採用**する（rebase 後のブランチでも変更ソースの survivor で確実に exit 2 停止）。
    4. **fail-closed**: 台帳 (`mutation-baseline.json`) または marker (`.mutator/full-run.json`) が既に存在するにもかかわらずゲート基準を全く解決できない場合（例: `DEFAULT_SINCE` ref 未 fetch、`base === HEAD` で変更あり等）は、**ゲート無しで certify せず exit 2 で停止**し、原因と明示解除方法（`MUTATION_ALLOW_UNGATED=1`）を stderr に出力する。
    5. 台帳も marker も存在しない**本当の初回**（または `MUTATION_ALLOW_UNGATED=1` 明示時）のみゲート無し certify を許可し、`--plan`・stderr・`mutation-baseline.json`（`gate: { applied, base, skippedReason }` メタフィールド。`mutation.mjs --status` 互換維持）に記録する。
- **`#1203`（残存 9 項目のうち 8 項目を Phase 2 で解消、項目 4 の `mutator.config.ts` のみ Phase 4 へ合流）**:
  - 項目 1（未 pin 分岐 4 件）: `configChanged`、default モードでの marker 欠如/破損、`DEFAULT_SINCE` tip が `merge-base` より先行するケース、`base === headSha` ガードの 4 pin test を追加。
  - 項目 2（理由文と `--plan`）: `findContentMatchingAncestor` が失敗理由（`ref_missing` / `base_equals_head` / `content_mismatch`）を構造化して返し、`--plan` 出力と stderr の双方に明示。
  - 項目 3（`DEFAULT_SINCE` のリリース間移行）: `mutation.mjs` で現行の `origin/develop-*` を動的解決（＋ `MUTATION_BASE_REF` 上書き可）し、`docs/release-process.md` §レイヤー間の移行手順に次バージョン切替時の確認手順を追記。
  - 項目 4（コードコメント旧主張）: `gui/scripts/mutation.mjs`（`--reporter` が full でも台帳を書かないこと、陳腐化した `"125 件"` 記述）と `test_mutation_wrapper_base_fallback.py` docstring を修正。**`gui/mutator.config.ts` のコメント修正のみ full 計測を 1 回に集約するため Phase 4 (`#1199`) で同時実施**。
  - 項目 5（`AGENTS.md` のゲートなし certify 例）: 実挙動（fail-closed と本当の初回・`MUTATION_ALLOW_UNGATED=1`）へ同期。あわせて `AGENTS.md` の `mutator` skill `"無改変で置いたもの"` と `docs/testing-guide.md` の `--dir` 1 文改変記述の食い違いも解消。
  - 項目 6（`docs/testing-guide.md` の `"134 files"` / `"125 件"`）: テストを含む `sources.count` であること・最新実測値（または固定数値を避ける表現）へ更新。PR `#1238` で追記された WSL2 Node 24+ 一元化方針を維持する。
  - 項目 7（`docs/declaration-catalog.md` の `mutation-gate-scope` 備考）: `prose-not-restatement` に沿い過大記述を修正。
  - 項目 8: PR `#1205` で修正済みであることを確認・記録。
  - 項目 9（`docs/testing-guide.md` の squash 例外ポインタ）: §実行モードの切り替えへのポインタを追記。
  - 項目 10（`--reporter agent > ...` の PowerShell 5.1 BOM 注意）: `docs/testing-guide.md` と `mutation.mjs` の案内文に PowerShell 5.1 で UTF-8 (BOM 無し) 書き出しする代替例を追記。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード | `gui/scripts/mutation.mjs` | merge-base ゲートフォールバック、既測定時 fail-closed、`MUTATION_ALLOW_UNGATED=1`、構造化理由、`--plan`/台帳のゲート記録、`DEFAULT_SINCE` 解決、コメント・PowerShell 案内更新 |
| ドキュメント | `docs/testing-guide.md` | 項目 2/3/6/9/10 および fail-closed / `MUTATION_ALLOW_UNGATED=1` を同期（WSL2 Node 24+ 集約記述を維持） |
| ドキュメント | `AGENTS.md` | §Iron Law 6 の mutation 節と §開発ワークフローの `mutator` skill 注記を同期 |
| ドキュメント | `docs/release-process.md` | §レイヤー間の移行手順に次バージョン切替時の mutation base (`DEFAULT_SINCE`) 確認手順を追記 |
| ドキュメント | `docs/declaration-catalog.md` | `mutation-gate-scope` 備考の過大表現を修正 |
| テスト | `tests/scripts/test_mutation_wrapper_base_fallback.py` | 未 pin 4 分岐 + rebase フォールバック + ref 欠如 fail-closed + `MUTATION_ALLOW_UNGATED=1` + `--plan` 理由出力 + docstring 更新 |

---

#### 2-2. `#742` `tauri-plugin-shell` 移行中止・未使用プラグイン撤去・監査穴修正

**仕様の確定点・抜け漏れ対策（D2）**

- 現行 11 箇所の `tokio::process::Command` を維持する根拠（Job Object tree-kill `#756` / Unix pgid / `explorer.exe .raw_arg` / binary stdout / stdin EOF / `AppHandle` 非依存テスト / 動的 CLI 解決）を `#742` クローズコメントと関連 doc に明記する。
- 未使用の `tauri-plugin-shell` 依存・`.plugin(tauri_plugin_shell::init())`・`shell:default` / `shell:allow-execute` / `shell:allow-spawn` 権限を削除して攻撃面を縮小する。
- 実態調査で発覚した 2 件の抜け漏れを同時に修正する:
  1. `gui/src-tauri/src/process_util/mod.rs` の `lib_rs_applies_apply_no_window_at_all_spawn_sites` テストが 7 箇所しか検査しておらず、`start_minimap` / `detect_minimap_regions` / `start_indicators` が抜けていた → **全 10 箇所の `apply_no_window` サイト（＋ `open_folder_in_explorer` の意図的除外）を網羅**し、新しい `Command::new` が増えたらテストが自動で失敗する構造的チェックに強化する。
  2. `docs/process-tree-orphan-audit.md` が 7 箇所で陳腐化していた → **現行全 11 箇所**へ更新する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (Rust) | `gui/src-tauri/Cargo.toml`, `gui/src-tauri/Cargo.lock` | 未使用 `tauri-plugin-shell` 依存を削除 |
| コード (Rust) | `gui/src-tauri/src/lib.rs` | `.plugin(tauri_plugin_shell::init())` を削除 |
| 設定 (Tauri) | `gui/src-tauri/capabilities/default.json` | `shell:default`, `shell:allow-execute`, `shell:allow-spawn` を削除 |
| テスト (Rust) | `gui/src-tauri/src/process_util/mod.rs` | `lib_rs_applies_apply_no_window_at_all_spawn_sites` を全 10 サイト＋`open_folder_in_explorer` 除外＋新規 spawn site 検出に強化 |
| ドキュメント | `docs/process-tree-orphan-audit.md` | 7 箇所 → 全 11 spawn site へ更新 |
| ドキュメント | `docs/tauri-commands.md`, `docs/system-architecture.md`, `docs/gui-development.md` 等（grep 全走査） | `tauri-plugin-shell` / `shell:allow-*` への陳腐化参照を全撤去（`tokio::process::Command` 継続方針を明記） |
| 検証 | `cargo test --lib --no-default-features`, WSL2 `gui-eval`（`wsl-gui-e2e.sh` + `wsl-gui-cleanup.sh --apply`）, `security-audit.yml` (`cargo audit`) | ビルド・テスト・ヘッドレス E2E・依存監査すべて緑を確認 |

---

#### 2-3. `#1170` `tokio` bump (`RUSTSEC-2026-0386` 解消) ＋誤記修正＋`deferred` 化

**仕様の確定点・抜け漏れ対策（D4）**

- `gui/src-tauri/Cargo.toml` の `tokio = "=1.52.1"` を修正版（`>=1.53.3` の exact pin、ユーザー承認済み最新安定 `=1.54.2`）へ更新し、`Cargo.lock` を更新。
- `gui/src-tauri/.cargo/audit.toml` から `RUSTSEC-2026-0386` を削除（ignore 11 件 → **10 件**）。あわせて `cargo tree --target all` 実測に基づき、`RUSTSEC-2024-0370` (`proc-macro-error`: `tauri-utils 系` → `tauri -> gtk/glib -> glib-macros / gtk3-macros`)・`unic-*` 5 件（`selectors` → `tauri-utils -> urlpattern -> unic-ucd-ident`）・`rand`・`chrono` の経路コメントを訂正。
- `cargo audit` 2 pass（vulnerability 0 + `--deny warnings` exit 0）を確認し、`#1170` の表を 10 件へ更新して `deferred` ラベルを付与（残り 10 件はすべて Tauri 2.11.1 の upstream 待ち）。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (Rust) | `gui/src-tauri/Cargo.toml`, `gui/src-tauri/Cargo.lock`, `gui/src-tauri/src/process_util/mod.rs` | `tokio` を `=1.54.2` exact pin へ更新、doc URL (`1.52.1` → `1.54.2`) 同期 |
| 設定 | `gui/src-tauri/.cargo/audit.toml` | `RUSTSEC-2026-0386` 削除、`proc-macro-error`・`unic-*` 5 件・`rand`・`chrono` の経路コメント修正 |
| CI | `.github/workflows/security-audit.yml` | コメント `"既知の 11 件"` → `"既知の 10 件"` 同期 |
| ドキュメント | `docs/ci-security-audit.md` | ignore 件数 11 → 10・`paths` 漏れ（`.cargo/audit.toml`）・`tokio` 対応節を同期 |
| ドキュメント | `docs/declaration-catalog.md` | `rust-audit-ignores` 行の `"既知 advisory 11 件"` → `"既知 advisory 10 件"` 同期 |
| Issue | `#1170` | 残 10 件へ更新 + `deferred` ラベル付与（PR マージ後） |

---

#### 2-4. `#997` areamap GT の pin 済み case に assert する test 被覆を CI で強制

**仕様の確定点・抜け漏れ対策**

- 現状の抜け穴: `tests/test_areamap_slow.py` 全体が `pytestmark = [slow, slow_detect]` でマークされており、CI では 1 件も走らない。また各テスト関数が timestamp を個別にハードコードしているため、`_EXPECTED_GT_CASES` に case を足しても被覆漏れが検知されない。
- 設計:
  1. `tests/test_areamap_slow.py` に各 `(video_id, t)` の役割を単一の正として宣言（例: `_POSITIVE_GT_CASES`, `_NEGATIVE_GT_CASES`, `_EXCLUDED_GT_CASES: dict[tuple[str, float], str]` に `("obs-20260209-mkv", 1106.0): "city map window (out of match, bbox=null)"` を理由付き登録）し、slow の assert テストはこの宣言から直接 `@pytest.mark.parametrize` で導出する。
  2. **CI で常時走る non-slow テスト**（`tests/test_areamap.py`）に以下を検証するテストを追加:
     - `tests/baselines/v0.3.0/areamap-gt.json` の全 `(video_id, t)` == `_EXPECTED_GT_CASES`
     - `_EXPECTED_GT_CASES` == `(asserted_cases ∪ _EXCLUDED_GT_CASES.keys())` かつ `asserted_cases ∩ _EXCLUDED_GT_CASES == ∅`
     - `_EXCLUDED_GT_CASES` の全エントリに非空の理由文字列があること
  3. **red 実証テスト**: 検証ヘルパに対し「pin 済みだが assert にも excluded にも無い `(video_id, t)`」を渡すと失敗することを単体テストで pin する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| テスト | `tests/test_areamap_slow.py` | `_EXCLUDED_GT_CASES` 導入、slow assert テストの parametrize 導出化、被覆検証ヘルパ公開、docstring の「被覆を保証しない」記述を更新 |
| テスト | `tests/test_areamap.py` | CI で常時走る non-slow の GT 被覆強制テスト＋red 実証テスト追加 |
| ドキュメント | `docs/testing-guide.md` | areamap GT の説明箇所に「CI の non-slow テストで全 pin case の被覆または理由付き除外を強制」を同期 |

---

#### 2-5. `#32` Windows/Linux クロスプラットフォームテスト基盤の仕上げ

**仕様の確定点・抜け漏れ対策（D3、`80500b1` 差分反映）**

- PR `#1237` で `tests/test_export_cli.py::test_export_rejects_case_only_identity_collision` と `tests/test_minimap_command.py::test_minimap_rejects_case_only_identity_collision` が `python-windows-path-sandbox` へ追加された結果、全 repo の non-slow Windows 専用テスト **34 nodeid 中 32 nodeid** が Windows CI で実行されている（2026-12-18 の Linux 実測。計画書の `31/33` は parametrize 2 件を 1 件と数えた値。R-43）。
- 未実行のまま残っているのは以下の **2 件のみ**:
  1. `tests/test_ffmpeg_path.py::TestErrorMessage::test_windows_recommends_btbn_lgpl_and_keeps_winget_fallback`
  2. `tests/hooks/test_scaffold.py::test_resolver_derives_git_bash_from_git_exe`（`tests/hooks/` は現状 `ubuntu-latest` の `hook-test` のみ実行）
- 上記 2 件を `python-windows-path-sandbox` に追加して `windows-latest` CI で **34/34 (100%)** 実行させ、顕在化した Windows 固有不具合があれば同 PR で修正する。
- あわせて PR `#1238` で更新済みの `docs/testing-guide.md` / `docs/gui-development.md` の CI 表と整合させ（重複記述を避け、Windows フル FFmpeg CI と macOS CI が現行対象外であることを明記）、`#32` を完了・close する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| CI | `.github/workflows/ci.yml` | `python-windows-path-sandbox` に上記 2 テストを追加（ジョブコメントも更新） |
| テスト | `tests/test_ffmpeg_path.py`, `tests/hooks/test_scaffold.py`（必要時） | Windows ランナー実測で見つかった差異・失敗を修正 |
| ドキュメント | `docs/testing-guide.md`, `docs/gui-development.md` | `python-windows-path-sandbox` の対象表と対象外（macOS / Windows フル FFmpeg）を整合 |
| ドキュメント | `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | `win-test-ci-scope`（prose-only、SSoT = `docs/testing-guide.md`）行を追加し `EXPECTED_IDS` を同期（R-44） |

---

### Phase 3: GUI 設定整理・骨格共通化・UX 展開・未検出 mutant 解消（WSL2）

#### 3-1. `#1138` GUI 未対応 CLI オプションの棚卸しと採否決定

**仕様の確定点・抜け漏れ対策（D10）**

- 全 9 コマンド（root / `detect` / `split` / `export` / `minimap` / `indicators` / `clips` / `debug-brightness` / `encoder-slots`）の全オプションについて最新 HEAD (`80500b1`) の実態を 1 表に集約する。
- 実装着手時に、以下の未公開オプション群について Idios へ 1 表提示し、(a) GUI 公開（0.4.1/0.5.0 の個別 issue 起票） / (b) 非公開維持（理由付き） / (c) 削除検討 を最終確定する:
  - Rust 配線済み・GUI 未公開: `detect` (`--min-blackout-duration`, `--min-match-duration`, `--no-cache`, `--gpu-vendor`, `--no-audio`[frozen]), `indicators` (`-o`, `--interval`, `--recalibrate`, `--write/--no-write`), `clips` (`-o/--output-dir`, `--name-pattern`)
  - Rust/GUI 双方未対応: `detect` (`--sample-interval`, `--keep-trailing`), `export`/`clips` (`--concurrency`), `indicators` (`--gpu`), `clips` (`--window`)
  - CLI 専用: `split` 全体、`debug-brightness` 全体、`--verbose`/`--quiet`/`--dry-run`/`--from-metadata`/`--include`
- 再発防止: 新規 CLI オプション追加時に「GUI 到達性の採否を棚卸し表へ追記する」チェック項目を `docs/l2-workflow.md` と `.github/pull_request_template.md` に追加する。**注意**: PR `#1238` 以降、テンプレートの現行 checkbox 総数は **25 box（うち gate 対象 14 box）** であるため、checkbox を 1 件追加する場合は `.github/scripts/check-pr-checklist.test.js` と `docs/l2-workflow.md` の件数 pin を `25/14` 基準で同時更新する（2026-12-18 の R-46 で Stage 1 整理後の実測は **16 box（全 box gate 対象）** → 追加後 **17 box（全 box gate 対象）** へ再計測済み）。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| ドキュメント | `docs/ui-interaction-spec.md` | 新節「CLI オプションと GUI 到達性の対応表（公開 / 非公開と理由）」を SSoT として追加 |
| ドキュメント | `docs/gui-development.md`, `docs/tuning-guide.md` | 上記 SSoT 表へのポインタを追加（`tuning-guide.md` で CLI 専用パラメータを案内する箇所に GUI 到達可否を明記） |
| ドキュメント | `docs/l2-workflow.md`, `.github/pull_request_template.md` | 新規 CLI オプション追加時の GUI 到達性確認・表更新チェックを追加（box 数 pin 同期） |
| ドキュメント | `docs/declaration-catalog.md` | 必要に応じ `cli-gui-parity` 行を追加（`test_check_declarations.py` 同時更新） |
| テスト | `.github/scripts/check-pr-checklist.test.js` | PR テンプレートの checkbox 数変更時は `17 box` 基準から pin 更新（R-46 で再計測） |
| Issue | 新規 issue（公開決定分） | Idios 承認後、GUI 公開と決まった項目を個別 issue として起票（0.4.1 / 0.5.0）。2026-12-18 の作業では回答未取得のため推奨案を候補として起票した（`#1255` / `#1256`、R-47） |

---

#### 3-2. `#1145` GUI 画面骨格の CSS / header 共通化

**仕様の確定点・抜け漏れ対策（D10 / D14）**

- **新設共通モジュール**:
  - `gui/src/styles/screen-layout.module.css`（既存 `path-display.module.css` と同流儀）: 共通 10 クラス（`.screen`, `.header`, `.backButton`, `.headerFileName`, `.caption`, `.title`, `.purpose`, `.primaryButton`, `.secondaryButton`, `.errorMessage`）＋必要なレイアウト修飾子。
  - `gui/src/components/ScreenHeader.tsx`（＋ `ScreenHeader.test.tsx`）: 戻るボタン（ラベル・`onBack`・`disabled`・任意 `disabledReason` による `DisabledTooltip` ラップ対応）＋ ファイルパス表示（`splitPath` + `path-display.module.css`）＋ `caption` / `title`（または `PreviewScreen` 用カスタム `titleSlot`）＋ `purpose` を props で受け取る共通コンポーネント。
- **スタイル差異の統一（D10 確定）**:
  - `.backButton`: 新画面標準（Group B: `padding: 6px 12px; font-size: 11px; letter-spacing: 1px; color: var(--ae-gold-dim); border: 1px solid var(--ae-gold-dim); border-radius: 2px;` + `:hover` bright gold + `white-space: nowrap`）へ全 6 画面統一（`Export` の `:disabled` も包含）。
  - `.purpose`: `max-width: 70ch`（`ClipRangeView` の header 外配置・`max-width: none` は明示修飾子または専用クラスで保持）。
  - `.errorMessage`: `display: flex; flex-direction: column; gap: 4px;` + `rgba(var(--ae-danger-rgb), 0.1)` に統一（ハードコード `rgba(200, 112, 88, 0.1)` を撤去）。
  - `MinimapScreen.module.css` に残る `var(--ae-*, <hex>)` の冗長フォールバック値も他画面と同じ bare token へ揃える。
  - `.primaryButton` / `.secondaryButton` はフル幅アクション用とインライン操作用の 2 variant を明示する。
- **対象 6 画面**: `PreviewScreen`, `ClipRangeView`, `ExportScreen`, `MinimapScreen`, `IndicatorsScreen`, `ClipsScreen`。
- **スクリーンショット再撮影（D14）**: `scripts/capture-readme-screens.mjs` のルールに従い、**WSL2 拠点で 8 枚すべて一括再撮影**し、Noto CJK フォントへの統一とフォント差異を PR 本文・`image/screenshot-manifest.json` に明記する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (GUI) | `gui/src/styles/screen-layout.module.css`, `gui/src/components/ScreenHeader.tsx` | 新規作成 |
| コード (GUI) | `gui/src/screens/{PreviewScreen,ClipRangeView,ExportScreen,MinimapScreen,IndicatorsScreen,ClipsScreen}.{tsx,module.css}` | 共通 CSS Module・`<ScreenHeader>` へ置換し重複クラス・重複 JSX を削除 |
| テスト (GUI) | `gui/src/components/ScreenHeader.test.tsx` + 既存各画面テスト（jest-axe 含む） | `<ScreenHeader>` の全 props 分岐をテストし、WSL2 mutation 差分ゲート 0 survivor を確保 |
| スクショ | `image/01-drop.png`〜`08-clips.png`, `image/screenshot-manifest.json` | WSL2 で 8 枚一括再撮影＋manifest 更新（フォント差異を PR 本文・manifest へ明記、`check_screenshot_freshness.py` PASS） |
| ドキュメント | `docs/ui-architecture.md` | §コンポーネント階層・§CSS Modules 規約に `<ScreenHeader>` と `screen-layout.module.css` を追記 |
| ドキュメント | `docs/declaration-catalog.md` | `gui-screens` 備考に影響がないか確認（画面数 8 は不変） |
| 検証 | WSL2: `npm run lint` / `typecheck` / `test` / `build` / `test:mutation` / `test:mutation:status` / `gui-eval`（`wsl-gui-e2e.sh` + `wsl-gui-cleanup.sh --apply`） | 全通過確認 |

---

#### 3-3. `#1137` GUI 他画面の設定項目にも hover ヘルプを展開

**仕様の確定点・抜け漏れ対策（D10 / D14）**

- **`HelpTip` の右端フリップ/クランプ対応（エッジケース対策）**:
  - `HelpTip.tsx` の `computePlacement` に水平方向の位置判定（`align: 'start' | 'end'` — `window.innerWidth - rect.left < POPOVER_MAX_WIDTH_PX` かつ左側に余白があれば `right: 0; left: auto` にフリップ）を追加し、resize / scroll で再計算する。
- **共通文言定数**:
  - 領域 `X / Y / W / H` の説明文（元動画のピクセル座標・左上原点・letterbox 補正後・W/H は幅と高さ）等を `gui/src/constants/helpText.ts` へ切り出し、`MinimapScreen` と `IndicatorsScreen` で同一文言を使う。
- **展開対象の全設定項目（4 画面全項目）**:
  - `ClipsScreen`（6 項目）: `前 (秒)` / `後 (秒)` / `束ね (秒)`（**既存の非推奨 native `title` を撤去して `HelpTip` に置換**、`#1138` の結論と整合）/ `形式`（`ExportScreen` と表現統一）/ `並び順` / `上位 N 件`。
  - `MinimapScreen`（4 群）: `X / Y / W / H`（共通文言）/ `プレビュー試合選択` / `出力先` / `命名規則`。
  - `IndicatorsScreen`（1 群）: エラー時フォールバック手動領域の `X / Y / W / H`（`MinimapScreen` と同一共通文言＋戦意値ゲージ補足）。
  - `ExportScreen`（3 項目）: `出力先` / `命名規則` / `コーデック`。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (GUI) | `gui/src/components/HelpTip.tsx`, `gui/src/components/HelpTip.module.css` | 水平右端フリップ (`align: 'start' \| 'end'`) 実装 |
| コード (GUI) | `gui/src/constants/helpText.ts`（新設） | 領域 X/Y/W/H・出力先・命名規則・コーデック等の共通ヘルプ文言を集約 |
| コード (GUI) | `gui/src/screens/{ClipsScreen,MinimapScreen,IndicatorsScreen,ExportScreen}.tsx` | 各設定項目へ `HelpTip` 追加、`ClipsScreen` `gapText` の native `title` 撤去 |
| テスト (GUI) | `gui/src/components/HelpTip.test.tsx`, `HelpTip.mutations.test.tsx` | 水平右端フリップ・境界値・mutation kill テスト追加 |
| テスト (GUI) | `gui/src/screens/{ClipsScreen,MinimapScreen,IndicatorsScreen,ExportScreen}.test.tsx` | hover / Tab focus / Escape 閉じ / 共通文言一致 / jest-axe テスト追加 |
| スクショ | `image/*.png`, `image/screenshot-manifest.json` | WSL2 で 8 枚一括再撮影（D14、`screenshot-freshness` PASS） |
| ドキュメント | `docs/ui-interaction-spec.md` | **陳腐化修正**: §1.7・§2.1.10.7 の `"4 項目"` → `"5 項目"`（`#1141` 追加分）。あわせて §1.7 に水平フリップ仕様、§2.5 / §2.6.2 / §2.7.6 / §2.8.1 に各画面のヘルプ要件を追記 |
| ドキュメント | `CHANGELOG.md` | `[Unreleased]` に利用者向けヘルプ展開を規約どおり 3 部構成で追記 |
| 検証 | WSL2: `npm run lint` / `typecheck` / `test` / `build` / `test:mutation` / `gui-eval`（＋ Phase 5 M4 で Windows 実機 hover/Tab 確認） | 全通過確認 |

---

#### 3-4. `#1197` GUI の未検出 mutant 残り 2 件を解消

**仕様の確定点・抜け漏れ対策**

- 4 件中 2 件（`17gn17488zg` `path.ts:54`、`2frwk0urdwv` `path.ts:48`）は `#1194` で既に解消済み（kill 1 + accept 1）。
- 残る 2 件を `gui/src/utils/namePatternSandbox.test.ts` の新規テスト追加のみで kill する（既存テスト期待値は変更しない）:
  1. `1dsw1wuddok` (`root.drive !== candidate.drive -> false`): `outDir = 'C:/videos/out'` に対し `'D:/videos/out/victim.mp4'`（または `outDir = 'C:/'` に対し `'D:/victim.mp4'`）が escape と判定されるテストを追加。
  2. `y5est4lcnw` (`every -> some`): `outDir = 'C:/videos/out'` に対し `'../other/victim.mp4'` が escape と判定されるテストを追加。
- WSL2 (Node 24+) で `npx mutator --include src/utils/namePatternSandbox.ts --reporter agent` と `--include src/utils/path.ts --reporter agent` の両方で `Survived: 0` を確認し、台帳を更新して `npm run test:mutation:status` = `FRESH`。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| テスト (GUI) | `gui/src/utils/namePatternSandbox.test.ts` | 上記 2 件の境界テスト追加 |
| 台帳 | `gui/mutation-baseline.json` | 差分計測通過後に更新・commit |

---

### Phase 4: 台帳・ドキュメント完全収束（WSL2）

#### 4-1. `#1199` mutation 台帳 accept 行参照現行化 ＋ `#1203` 残り（`gui/mutator.config.ts` コメント）＋最終 full 認証

**現状（2026-12-18、`origin/develop-0.4.0` = `8c0536b` 実測）**

- `#1199` は PR `#1253`（`reason` から行番号を除去し `tests/scripts/test_mutator_accepted_reasons.py` を新設）と PR `#1259`（`@mizchi/mutator` の `listMutants` 照合で `where` 74 件を現行化）で close 済み。その後の Phase 3 変更は PR `#1260`（R-49: `where` 119 件再同期・obsolete 6 件削除）、PR `#1261`（R-52: obsolete `cg6h672hb9` 削除）、PR `#1262`（R-53: equivalent 8 件 accept 追加、全 126 entry）で追随済み。
- `#1203` は PR `#1244` で全 10 項目を close 済み。`gui/mutator.config.ts` 冒頭コメントは既に `.mutator/full-run.json` marker ベースへ修正済み（旧「snapshot ベース」記述なし）。
- `reason` 内の行番号参照は Stage 1-3 (`#1253`) で禁止規約＋常設 guard test になったため、手作業の行番号同期は行わず違反 0 件を維持する（`pytest tests/scripts/test_mutator_accepted_reasons.py`）。
- `gui/mutation-baseline.json` は `mode: incremental`（`head 4439ddb`）で、`fullRun` は 2026-12-18T04:55:44Z（`6105e4b` 時点 / 143 files / 10,012 mutants）のまま。最新ソースは 147 files のため、Phase 3 完了後の**最終 full 認証は未実施**。

**残作業の実行手順（1 PR、WSL2 単一チェックアウト）**

1. **同期と準備**: `git fetch origin` → `git switch develop-0.4.0` → `git merge --ff-only origin/develop-0.4.0` で base `8c0536b` を確認し、作業ブランチを切る。WSL2 ext4 側で `cd gui && npm ci`（`node_modules` 未導入時）。
2. **台帳の機械監査 (`where` / missing)**: `@mizchi/mutator` の `listMutants`（`npx mutator accept` と同じ生成元）から現行 mutant の `key -> path:line:col original -> replacement` を取得する（一時スクリプトはコミットしない）。`gui/mutator.accepted.json` 全 entry と突合し、`missing`（現行 mutant に無い key）は obsolete として削除、`where_diff` は生成値へ更新する。`reason` は変更しない。`pytest tests/scripts/test_mutator_accepted_reasons.py` で行番号違反 0 件を確認し、違反があれば関数名・条件式表記へ直す（行番号は書かない）。`accepted.json` を変更した場合は commit する。
3. **最終 full mutation 認証 (WSL2 Node 24+)**: ソース変更を commit して clean な状態にする（計測中は `gui/src/**` / config を編集しない）。`cd gui && npm run test:mutation -- --plan` で full モードになることを確認し、`cd gui && MUTATION_FULL=1 npm run test:mutation` を 1 回完走する（約 44–48 分。`--time-budget` / `--reporter` / `--include` / `--since` を付けない。中断すると cache が保存されないため再実行）。完走後 `gui/mutation-baseline.json` が `mode: full`・最新 `sources.count/hash`・最新 `fullRun`（`Pending` なし）で更新されるので、差分を確認して commit する。
4. **最終検証**: `cd gui && npm run test:mutation:status` = `FRESH`（`mode=full`）を確認し、`cd gui && npm run lint && npm run typecheck && npm test && npm run build`、`pytest tests/scripts/test_mutator_accepted_reasons.py`、`python3 scripts/check_scope.py --base origin/develop-0.4.0`、`bash scripts/check-markdownlint.sh` を通す。PR の CI `mutation-baseline`（`node gui/scripts/mutation.mjs --status`）が緑であることを確認する。
5. **計画書・記録の更新**: T-13 の状態と §4-1 の実行結果（照合件数、`fullRun` 集計、`head`、`FRESH`）を記録し、波及があれば §4.2 へ追記する。`#1199` / `#1203` は close 済みのため再操作しない。CHANGELOG 不要（内部台帳・検証のみで利用者向け挙動変更なし）。`gui/src/**` / `gui/src-tauri/**` 変更なしのため `gui-eval` は N/A だが、GUI checks は実施する。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| 台帳 (GUI) | `gui/mutator.accepted.json` | 最終 HEAD で必要な場合のみ: obsolete key 削除・`where` 現行化（`reason` は変更しない／行番号禁止） |
| 台帳 (GUI) | `gui/mutation-baseline.json` | `MUTATION_FULL=1` による最終 `fullRun` と最新 sources/config で更新（`mode: full`） |
| 計画書 | `docs/superpowers/plans/2026-12-16-v040-remaining-issues-plan.md` | T-13 / §4-1 の現状・残作業・結果を記録し R ログ追記 |
| 設定 (GUI) | `gui/mutator.config.ts` | 変更なし（`#1203` 項目 4 は PR `#1244` で完了済み。再編集すると `config.hash` が変わり full 計測の原因になるため触らない） |
| テスト/検証 | `npm run test:mutation` / `test:mutation:status`, `pytest tests/scripts/test_mutator_accepted_reasons.py`, GUI checks, CI `mutation-baseline` | 不一致 0 件・missing 0 件・`FRESH`・CI 緑の実証 |

**完了条件（4-1）**

- [x] 最終 HEAD で全 entry の `where` が現行 mutant と一致し `missing 0`（機械照合の実測を記録）
- [x] `reason` 行番号違反 0 件（`pytest tests/scripts/test_mutator_accepted_reasons.py`）
- [x] `gui/mutation-baseline.json` が `mode: full` かつ最新 `fullRun`（`Pending` なし）を持つ
- [x] `npm run test:mutation:status` = `FRESH`、CI `mutation-baseline` 緑
- [x] GUI checks と markdownlint が pass し、計画書 T-13 / 波及ログが更新済み
- [x] `#1199` / `#1203` は close 済みのため close-issue 再実行をしない

**実行結果（2026-12-18 実測）**

- 台帳照合: `listMutants` 全 10034 mutants に対し accepted 126 entry、`missing 0`・`whereDiff 0`。照合で判明した 117 件（行 41・列 117。PR `#1260` で列が 0 始まりになっていた分を含む）を生成値（1 始まり列）へ再同期し commit `3957206` に記録した。
- `reason` 規約: `pytest tests/scripts/test_mutator_accepted_reasons.py` = 1 passed（行番号違反 0）。
- 最終 full 認証: `MUTATION_FULL=1 npm run test:mutation` 完走。`gui/mutation-baseline.json` は `mode: full` / `head 3957206` / 147 files / `fullRun` mutants 10034 (Killed 5112 / Survived 980 / NoCoverage 128 / CompileError 3792 / Timeout 12 / RuntimeError 4 / Ignored 6) で更新され、`npm run test:mutation:status` = `FRESH`。
- GUI checks: `npm run lint` / `npm run typecheck` / `npm test`（75 files / 1840 tests passed）/ `npm run build` が pass。
- Repo ガード: `python3 scripts/check_scope.py --base origin/develop-0.4.0` = OK（effective_files=0 / effective_added_lines=0）、`bash scripts/check-markdownlint.sh` = 0 errors。

**リスク / 注意点**

- full run は約 44–48 分。WSL2 Node 24+ ext4 で中断せず 1 回完走させる（kill すると cache が保存されない）。
- `mutator.config.ts` / `vite.config.ts` / `package{,-lock}.json` / `tsconfig.json` / `../schemas/metadata.schema.json` は `CONFIG_FILES` で、変更すると `config.hash` が変わる。4-1 では触らない。
- 計測対象（`gui/src/**` / config / 入力 file）が dirty の間は wrapper が台帳を書かない。計測後の未コミット変更は `gui/mutation-baseline.json` 自身以外作らない。

---

#### 4-2. `#1096` `docs/superpowers/**` 配下のリンク切れローカル検査・修正＋全件ゼロ化

**仕様の確定点・抜け漏れ対策（D8、`80500b1` 再計測反映）**

- **ツール実装（既存 `scripts/check_doc_code_refs.py` 拡張）**:
  - `--superpowers` オプションを追加し、`docs/superpowers/**/*.md` 配下の相対リンク切れをローカルで検査できるようにする（CI の既定実行は現行どおり `docs/*.md` のまま維持）。
  - Windows `MAX_PATH` 対策として `_walk_matches` / `_glob` 相当の安全走査を使う。
  - `--fix`（＋ `--dry-run`）オプションを追加し、repo 内に実在する一意なファイル候補へ相対パスを自動修正、複数候補・非実在ターゲットは人手確認用レポートとして一覧出力する。
- **`80500b1` 実測の壊れリンク全 190 件（25 ファイル）の完全解消**:
  - リンク修正（計 **164 件**）: 実在ファイルへの相対パス誤り **159 件** ＋ 移動済み **3 件**（`process_util.rs` → `process_util/mod.rs`）＋ `:209` 行番号除去 **2 件**。
  - インラインコード表記化（計 **26 件**）: PR `#1239` で削除されたファイルへのリンク **6 件**（`.claude/hooks/session-start.sh` x4, `.claude/hooks/stop.sh` x1, `scripts/cleanup-worktrees.sh` x1）＋ 既存の廃止/ローカル/未作成ターゲット **20 件**（`.claude/skills/...` x6, `CLAUDE.md` x4, ローカル Windows パス `C:\Users\idios\...` x4, 未作成 `issueReportUrl.ts` x1・`2026-05-27-vtuber-pass1-region-wiring-design.md` x5）。
  - `docs/superpowers/plans/2026-12-16-wsl2-windows-parallel-dev-plan.md` および本計画書自身も壊れリンク **0 件** であることを確認済み（Phase 4 完了時にも再確認）。

**影響範囲（全箇所）**

| 種別 | 対象ファイル | 変更内容 |
| --- | --- | --- |
| コード (ガード) | `scripts/check_doc_code_refs.py` | `--superpowers` / `--fix` / `--dry-run` 追加、docstring の陳腐化 `"実測で 168 本"` を現行仕様へ更新 |
| ドキュメント | `docs/superpowers/specs/*.md`, `docs/superpowers/plans/*.md`（25 ファイル） | 壊れ相対リンク 190 件を 0 件へ修正（164 リンク修正 + 26 コード表記化） |
| ドキュメント | `AGENTS.md` | §検査対象外の `docs/superpowers/**` 記述に「用語 sweep は対象外だが、リンク切れは `check_doc_code_refs.py --superpowers` でローカル検査可能」を同期 |
| ドキュメント | `docs/testing-guide.md` | ローカル検査・修正コマンドの使用手順を追記 |
| テスト | `tests/scripts/test_check_doc_code_refs.py` | `--superpowers` の positive / negative fixture、`--fix` の一意解決 / 非実在レポート、red 実証（壊れリンクで exit 1 → 修正で exit 0）を追加 |

---

### Phase 5: v0.4.0 最終検証・セキュリティ監査・リリース出荷 (`#1227`、WSL2 + Windows)

#### 5-1. セキュリティ監査 & Dependabot 棚卸し（WSL2、D11）

1. `develop-0.4.0` HEAD 上で 3 監査を実測実行:
   - Rust: `cargo audit --file gui/src-tauri/Cargo.lock`（ignore 無し vulnerability 検査）＋ `cd gui/src-tauri && cargo audit --deny warnings`（10 件 ignore で exit 0）。Dependabot alert #76 (`rust/cookie`) が `develop-0.4.0` に残存していれば即修正。
   - Node: `cd gui && npm audit --audit-level=high`（＋ moderate 以上の残存確認）。
   - Python: `pip-audit`（`pyproject.toml` + `constraints.txt` + `scripts/installer/requirements-pyinstaller.txt`）。
2. Open 中の Dependabot PR 6 件（`main` 向け）を判定:
   - 既解消済み（`#1054` `prettier 3.9.6`, `#1057` `typescript-eslint 8.69.0`, `#1098` 該当分）は `v0.4.0` の `main` マージで自動解消を確認。
   - 未更新の 3 件（`#1165` `datamodel-code-generator 0.101.0`, `#1101` `actions/cache v6`, `#1099` `actions/setup-python v7`）は動作影響を確認したうえで取り込み可否を確定。

#### 5-2. 全件整合性・収束スイープ（WSL2）

リリースブランチを切る前に、以下の全チェックを最新 `develop-0.4.0` HEAD で一括実行し、警告・乖離が 0 になるまで収束させる:

```bash
# Python
ruff check .
ruff format --check .
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python"
pytest

# GUI / Rust
(cd gui && npm run lint && npm run typecheck && npm test && npm run build && npm run test:mutation:status)
(cd gui/src-tauri && cargo test --lib --no-default-features)

# Repo ガード全件（注: `#1096` はメンテ不要で close 済みのため `check_doc_code_refs.py --superpowers` は未実装・対象外）
python3 scripts/check_declarations.py
python3 scripts/check_doc_code_refs.py
python3 scripts/check_agent_migration_sweep.py
python3 scripts/check_feature_announcement.py
python3 scripts/check_screenshot_freshness.py
python3 scripts/check_changelog_style.py
python3 scripts/check_root_dotfiles.py
python3 scripts/check_scope.py --base origin/develop-0.4.0
bash scripts/check-markdownlint.sh

# GUI E2E (WSL2) + cleanup
env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp
env -u TMPDIR bash scripts/wsl-gui-e2e.sh --skip-build
env -u TMPDIR bash scripts/wsl-gui-cleanup.sh --apply
```

あわせて以下を人手確認する:

- `CHANGELOG.md` の `## [Unreleased]` が Phase 1–4 の全ユーザー向け変更（`#1137` 等）を漏れなく 3 部構成・禁止語ゼロで記載していること。
- `AGENTS.md` / `docs/design-overview.md` / `docs/release-process.md` / `README.md` / `docs/quickstart.md` / `scripts/installer/README.txt` に 0.4.0 機能記述の食い違いが無いこと。
- 非 `deferred` の open issue が `#1227` のみになっていること。

#### 5-3. `release` skill によるリリース出荷（WSL2 + Windows）

1. **Step 0a（WSL2）**: [`docs/release-process.md`](../../release-process.md) §共通項目 + §v0.4.0 固有項目（G4–G7 / M4–M7）確認。ruleset 8 件生存確認（`gh api 'repos/Idios/kobutachan-allaganeye/rulesets?includes_parents=true'`）。`constraints.txt` の CI / ZIP 双方一致確認。
2. **Step 0a-2（WSL2 / 独立セッション）**: [`docs/overview-review-guide.md`](../../overview-review-guide.md) に沿ったモデル非固定「俯瞰レビュー」で `CHANGELOG.md` `[Unreleased]` とゲート達成状況をレビューし記録。
3. **Step 0b / 0c（WSL2）**: 全 `deferred` issue（`#1230`、`#1170` 等約 37 件）を Iron Law 2 の bulk 確認規約でトリアージ。
4. **Step 3（WSL2）**: `develop-0.4.0` から `release/v0.4.0` を作成 → バージョン保持 7 箇所を `0.3.2 → 0.4.0` へ bump（`python3 scripts/check_version_consistency.py` exit 0）→ `CHANGELOG.md` を `## [0.4.0] - YYYY-MM-DD` へ改名（`check_changelog_style.py` exit 0）→ Phase 1 で修正済みの `Self-Test Report` 付きテンプレートで `release/v0.4.0 → main` PR 作成 → CI 全ジョブ・`security-audit`・`release-build` 緑確認。
5. **自動ゲート G4–G7 ＋ Idios 実機検証 M4–M7（G5 は WSL2、G4/G6/G7・M4–M7・ZIP は Windows）**:
   - **G4**（Windows）: `pytest -m slow tests/test_indicators_gt.py`（collect > 0）
   - **G5**（WSL2/Windows）: `pytest tests/test_highlight_scoring_gt.py`
   - **G6**（Windows）: `pytest -m slow tests/test_clips_slow.py`（collect > 0）
   - **G7**（Windows）: `pytest -m "slow_detect and not baseline_regen" tests/test_v030_baseline_regression.py tests/test_masked_baseline_regression.py tests/test_areamap_slow.py tests/test_vtuber_gt_regression.py`
   - **M4–M7**（Windows 実機 + リリース PR CI artifact ZIP）: [`docs/l2-e2e-checklist.md`](../../l2-e2e-checklist.md) T1.7–T1.9 ＋ `#1137` hover/Tab 確認 ＋ `#1145` 表示確認 ＋ `#742` CMD 窓非表示回帰なし確認 ＋ Portable ZIP 起動回帰 ＋ クリップ目視 ＋ pre-0.4.0 `metadata.json` 互換確認。
6. **Step 4–5（WSL2 + Windows）**: 当日 JST 日付へ `CHANGELOG.md` 見出し日付確定（PR 経由）→ `release/v0.4.0` HEAD で `security-audit.yml` と required status checks 8 件全緑を確認し `main` へマージ → annotated tag `git tag -a v0.4.0 -m "Release v0.4.0: L4+L6+L7 ハイライト機能"` push → `release-publish.yml` による GitHub Release・本番 ZIP 添付を Windows 実機で二段 smoke 確認 → `#1227` を `close-issue` skill で実測再検証のうえ手動 close → `main` から `develop-0.5.0` を作成（Phase 2 で追記した `DEFAULT_SINCE` 確認手順を実施）。

---

## 4. 波及・追加修正ログ（`impact-converge` R-W1 / R-W2 準拠）

計画策定時（`194eafd`）および `origin/develop-0.4.0` 最新化（`80500b1`、PR `#1237`〜`#1240` 取り込み）の二段階実態調査で発覚した抜け漏れ・陳腐化・波及をすべて記録する。実装中・レビュー中に新たな波及が判明した場合は本節へ追記してから修正する。

### 4.1 計画策定・最新化監査で回収済みの波及（未処理 0 件）

| ログ ID | 発覚元 | 波及・抜け漏れ・陳腐化の内容 | 反映先（変更台帳 ID / 処置） | 状態 |
| --- | --- | --- | --- | --- |
| R-01 | `80500b1` 同期 (`#1239`) | `.claude/` 全体が削除済み・`docs/overview-review-guide.md` 新設済み・`validateOverviewReviewRow` 化・`release/SKILL.md` Step 0a-2 非依存化・`docs/l2-workflow.md` `25/14` box 同期が先行完了 | T-01 (`#1234`) から先行完了済み作業を除外し、残件（`launchConditionApplies` 拡張・旧 Fable 互換撤去・`Zed`/`DeepSeek` 掃き出し）へ焦点を更新 | 計画反映済み |
| R-02 | `80500b1` 同期 (`#1234` 調査) | `.agents/skills/release/SKILL.md` Step 3-6 のリリース PR 本文テンプレートに `#### Self-Test Report` 節が無く、`validate-checklist` (fail-closed) で落ちる穴を発見 | T-01 (`#1234`) へ組み込み（D13） | 計画反映済み |
| R-03 | `80500b1` 同期 (`#1234` 調査) | `scripts/check_agent_migration_sweep.py` に `Zed + DeepSeek` 固定文言と retired 済み `Claude Fable` ホワイトリストが残存 | T-01 (`#1234`) へ組み込み（D12） | 計画反映済み |
| R-04 | `194eafd` / `80500b1` (`#1235` 調査) | `docs/l2-workflow.md` の `close-issue` Step 2 説明が旧 `grep -oE '#[0-9]+'` のまま、`acceptance_criteria_status` 記号が 3 skill 間で分裂、PR `#1240` が `impact-converge` (`R-W1`–`R-W4`) と `計画・波及` pin を追加 | T-02 (`#1235`) に旧 `grep` 修正・記号統一・PR `#1240` 契約保全を明記 | 計画反映済み |
| R-05 | `80500b1` 同期 (`#1239` / `#1111`) | `.shellcheckignore` が PR `#1239` で削除され、root 追跡ドットファイルが 4 件 → **3 件** へ変化 | T-03 (`#1111`) の allowlist を 3 件（`.gitattributes`, `.gitignore`, `.markdownlint-cli2.yaml`）へ修正 | 計画反映済み |
| R-06 | `194eafd` (`#1203` 調査) | `AGENTS.md` の `mutator` skill `"無改変で置いたもの"` が `docs/testing-guide.md` の `--dir` 1 文改変と矛盾 | T-04 (`#1203`) へ組み込み | 計画反映済み |
| R-07 | `194eafd` (`#742` 調査) | `docs/process-tree-orphan-audit.md` が 7 spawn site で陳腐化（現行 11 箇所）、`process_util/mod.rs` の `apply_no_window` 検査が 7/10 箇所（3 箇所漏れ） | T-05 (`#742`) へ組み込み | 計画反映済み |
| R-08 | `194eafd` (`#1170` 調査) | `gui/src-tauri/.cargo/audit.toml` の `proc-macro-error` 経路コメントが `tauri-utils 系` と誤記（実態 `tauri → gtk/glib`） | T-06 (`#1170`) へ組み込み | 計画反映済み |
| R-09 | `194eafd` (`#997` 調査) | `tests/test_areamap_slow.py` 全体が `slow` マークのため、同ファイル内にガードを置いても CI で実行されない | T-07 (`#997`) で non-slow ガードを `tests/test_areamap.py` へ配置 | 計画反映済み |
| R-10 | `80500b1` 同期 (`#1237` / `#32`) | PR `#1237` が `test_export_cli.py` / `test_minimap_command.py` の `win32` テスト 2 件を既に Windows CI へ追加済み（32/34。R-43 で node 数を実測）。残り未実行は `test_ffmpeg_path.py` / `tests/hooks/test_scaffold.py` の **2 件のみ** | T-08 (`#32`) の対象を残り 2 件へ更新し 34/34 (100%) 化 | 計画反映済み |
| R-11 | `80500b1` 同期 (`#1238` / `#1138`) | PR テンプレートの checkbox 総数が `24/13` → **`25/14`** へ更新済み | T-09 (`#1138`) の pin 更新基準を `25/14` へ修正 | 計画反映済み |
| R-12 | `80500b1` 同期 (`#1237` / `#1145` / `#1137`) | `scripts/capture-readme-screens.mjs` に Windows 推奨 / WSL2 時は 8 枚一括＋フォント差異明記のルール追加 | T-10 (`#1145`) / T-11 (`#1137`) に WSL2 8 枚一括再撮影＋差異明記を反映（D14） | 計画反映済み |
| R-13 | `194eafd` (`#1137` 調査) | `docs/ui-interaction-spec.md` §1.7 / §2.1.10.7 の `"4 項目"` 陳腐化、`ClipsScreen` `束ね (秒)` の native `title`、`並び順` / `上位 N 件` ヘルプ欠落、`HelpTip` 右端クリップ | T-11 (`#1137`) へ組み込み | 計画反映済み |
| R-14 | `194eafd` (`#1199` 調査) | `ExportScreen.tsx` の `setOpenFolderErrorHint(null);` 2 箇所（行 870 / 900）でテキスト行照合が誤一致する衝突あり | T-13 (`#1199`) で mutator 生成位置の key 突合方式を必須化 | 計画反映済み |
| R-15 | `80500b1` 同期 (`#1239` / `#1096`) | PR `#1239` のファイル削除（`.claude/hooks/*`, `scripts/cleanup-worktrees.sh`）により `docs/superpowers/**` の壊れ相対リンクが 186 件 → **190 件**（リンク修正 164 + コード表記化 26）へ増加。`check_doc_code_refs.py` docstring の `"168 本"` も陳腐化 | T-14 (`#1096`) の実測数と内訳を 190 件（164 + 26）へ更新 | 計画反映済み |
| R-16 | `80500b1` 同期 (`#1238` / `#1240`) | `impact-converge`（変更台帳・波及ログ・PR 1 行記録 `計画・波及収束:`）、`scripts/check_scope.py`、`dual-env-workflow`（WSL2/Windows 拠点分担・WSL2 mutation 集約・新 `gui-eval` コマンド）が標準プロセス化 | 本計画書 §1〜§4 全体へ組み込み（`docs/declaration-catalog.md` 29 ID 基準も同期） | 計画反映済み |

### 4.2 実装フェーズで追加された波及（実行時に追記）

| ログ ID | 発覚元 | 波及・追加修正の内容 | 追加対象ファイル / 検証方法 | 状態 |
| --- | --- | --- | --- | --- |
| R-17 | T-01 Pre-flight / 俯瞰レビュー F1 | `origin/develop-0.4.0` に新着コミット `cb5d780`（`AGENTS.md` への `## 文章の書き方` 追加）があり、`AGENTS.md` 交差および MD022 / MD009 の markdownlint エラー 2 件を検出 | `AGENTS.md`（`cb5d780` 取り込み＋MD022/MD009 修正）、`bash scripts/check-markdownlint.sh` | 完了 |
| R-18 | T-01 俯瞰レビュー F2 | `手段/モデル: ...` / `<使用した手段・モデル>` 未記入のまま数値だけ埋めた行が `validateOverviewReviewRow` を素通りする false-green およびエラー文言の不統一 | `.github/scripts/check-pr-checklist.js` & `.test.js`（`OVERVIEW_PLACEHOLDER_RE` 拡張・エラー案内統一・pin test 追加） | 完了 |
| R-19 | T-01 俯瞰レビュー F3 | 条件 `(c)`（doc ファイル過半）がテスト内で条件 `(d)` にマスクされており、単独発火・50% 同数境界・`additions+deletions` fallback の pin test が不足 | `.github/scripts/check-pr-checklist.test.js`（`(c)` 単独発火・境界・fallback テスト追加） | 完了 |
| R-20 | T-01 俯瞰レビュー F4 | `.agents/skills/review-pr/SKILL.md` Step 6 `## 1 行記録` テンプレートに `手段/モデル:` が未反映 | `.agents/skills/review-pr/SKILL.md`（Step 6 同期） | 完了 |
| R-21 | T-01 俯瞰レビュー F5 | `.agents/skills/release/SKILL.md` Step 3-6 テンプレートに `check-preflight-freshness.js` が必須とする Pre-flight 宣言 2 行が欠落 | `.agents/skills/release/SKILL.md`（宣言 2 行追加）、`.github/scripts/check-pr-checklist.test.js`（`parseDeclaredPrSet` 検証追加） | 完了 |
| R-22 | T-01 俯瞰レビュー F6 | 俯瞰レビュー 4 条件の 5 箇所記述が `docs/declaration-catalog.md` に未登録、`model-routing` 備考が Zed のみ記載 | `docs/declaration-catalog.md`（`overview-review-launch-condition` 追加、`model-routing` 備考更新）、`tests/scripts/test_check_declarations.py`（`EXPECTED_IDS` 更新） | 完了 |
| R-23 | T-01 俯瞰レビュー F7 | `scripts/check_agent_migration_sweep.py` の旧コメント（`Zed skill name`）と stderr hint（`Fable 俯瞰レビュー` 置換案内不足）、`docs/knowledge/README.md` の `OpenCode` 欠落 | `scripts/check_agent_migration_sweep.py`、`tests/scripts/test_check_agent_migration_sweep.py`、`docs/knowledge/README.md` | 完了 |
| R-24 | T-02 EPT 1 U3 / 俯瞰 F1 | `enforce-acceptance-criteria` 抽出コマンドが GitHub API の CRLF (`\r\n`) でフェンス除去に失敗し、フェンス内 `<!--`・小文字 `refs`・4 空白インデント・未閉鎖/長閉じフェンス・行末補足 `#N` でも誤抽出・取りこぼしを起こす | `.agents/skills/enforce-acceptance-criteria/SKILL.md`、`tests/scripts/test_skill_record_verification.py`（全境界ケース pin） | 完了 |
| R-25 | T-02 EPT 1 U1・U2・U5 / EPT 2 #9 | 受け入れ条件表の列数不統一（6 列 vs 4 列）と `F1` ID 名前空間衝突（受け入れ条件と finding が同じ `F1`） | `.agents/skills/{enforce-acceptance-criteria,review-pr,iterate-review,close-issue}/SKILL.md`（受け入れ条件 = `ACN` / 束ね PR = `<issue>-ACN` / 孤立 PR = `—`、finding = `FN` へ分離、4 列統一） | 完了 |
| R-26 | T-02 EPT 2 #1・#10 / 俯瞰 F2 | `review-pr` と `iterate-review` で `## meta` の `Codex 出力読み取り: 成功` 書式が衝突、exit 0 空 stdout の `失敗` 判定本文・`Codex fallback notice` slot が欠落 | `.agents/skills/{review-pr,iterate-review}/SKILL.md` | 完了 |
| R-27 | T-02 俯瞰 F3 / EPT 1 U4・U6・U7 / EPT 2 #6・#7 | スリム化で抜けた安全・収束契約（`review-pr` Step 2.3 `CLEAN` regression・Step 2.4 孤立 PR・Step 5.2 非該当扱い・Step 7 ラベル・§G.2/G.2.1/G.3、`iterate-review` Step 2.1/2.3b/2.4/2.5/2.6）を復元 | `.agents/skills/{review-pr,iterate-review}/SKILL.md` | 完了 |
| R-28 | T-02 俯瞰 F4・F6 / EPT 2 #2–#5・#8 | `close-issue` の `13 件`→14 件・Step 1.2/2 抽出統一・`受け入れ条件 AC3`・Case B/C 参照修正、および外部 5 ファイル（`scope-guard`, `release`, `l2-workflow`, `output-spec`, `markdownlint-guide`）と内部 2 箇所の壊れた節参照を同期 | `.agents/skills/{close-issue,scope-guard,release,review-pr,iterate-review}/SKILL.md`、`docs/{l2-workflow,output-spec,markdownlint-guide}.md` | 完了 |
| R-29 | T-02 俯瞰 F5・F7 | `#1235` 見直し方針・EPT 評価レポート作成（`iter_1235_review_skills_redesign.md`）、および `test_skill_record_verification.py` の `close-issue` コードブロック検査・`部分的`/`✓` 不在検査強化 | `.agents/skills/review-pr/eval/reports/iter_1235_review_skills_redesign.md`、`tests/scripts/test_skill_record_verification.py` | 完了 |
| R-30 | T-02 EPT Iteration 1 | `docs/l2-workflow.md` 旧 `修正依頼コメント投稿` 参照、`iterate-review` `§typical fixes`、`close-issue` `Step 1.1`/Step 4 `ACN`、`review-pr` Step 6 孤立 PR・Codex 書式、`enforce-acceptance-criteria` 先頭タブ除外（`^ {0,3}`）を同期 | `docs/l2-workflow.md`、`.agents/skills/{enforce-acceptance-criteria,review-pr,iterate-review,close-issue}/SKILL.md`、`tests/scripts/test_skill_record_verification.py` | 完了 |
| R-31 | T-02 CI `python` / DeepSeek EPT Iteration 2 | `tests/test_ascii_guard.py` 違反 12 件（`test_skill_record_verification.py` の記号リテラル）を `chr(...)` 等へ修正、DeepSeek V4 Pro による EPT Iteration 2（Scenario 1・2 とも PASS、0 unclear）をレポートへ記録 | `tests/scripts/test_skill_record_verification.py`、`.agents/skills/review-pr/eval/reports/iter_1235_review_skills_redesign.md`、`pytest tests/test_ascii_guard.py` | 完了 |
| R-32 | T-03 実装・adversarial review | Python 3.12 `importlib` + `@dataclass` ロード時の `sys.modules` 事前登録、exit 2 テストでの `"ERROR:"` 診断検証追加、merge conflict 重複 index エントリの dedupe 追加 | `scripts/check_root_dotfiles.py`、`tests/scripts/test_check_root_dotfiles.py` | 完了 |
| R-33 | T-04 実装・実環境確認（ユーザー承認済） | ①WSL2 に `.mutator/` 未生成のため `gui/mutator.config.ts` コメント修正（`#1203` 項目 4）を Phase 4 から T-04 へ前倒し合流し full run を 1 回へ集約 ②`readMarker` が破損 JSON で `null` を返して「初回実行」と誤表示していた既存バグを `markerExists` 分離で修正 ③rebase 時は前進した develop に他 PR の変更があっても `merge-base..HEAD` を自動ゲートし、解決不能な既測定状態のみ fail-closed とする仕様を確定 | `gui/scripts/mutation.mjs`、`gui/mutator.config.ts`、`tests/scripts/test_mutation_wrapper_base_fallback.py`、`docs/testing-guide.md`、`AGENTS.md`、`docs/release-process.md`、`docs/declaration-catalog.md` | 完了 |
| R-34 | T-04 独立俯瞰・adversarial review (DeepSeek V4 Pro, P3 6 件) | F1 (`declaration-catalog.md` 事実列同期)・F2 (メンテナンスブランチ時の `MUTATION_BASE_REF` 注記)・F3 (`ref_missing` と `no_common_ancestor` の分離)・F4 (fallback のゲート範囲注記)・F5 (台帳 `gate.notice` 永続化)・F6 (`#1203` 項目 8 が PR `#1205` で解消済みかつ残存 0 件であることの明記) を全 6 件解消 | `gui/scripts/mutation.mjs`、`gui/mutation-baseline.json`、`tests/scripts/test_mutation_wrapper_base_fallback.py`、`docs/testing-guide.md`、`docs/declaration-catalog.md` | 完了 |
| R-35 | T-05 (`#742`) 着手前影響調査 | ①`docs/process-tree-orphan-audit.md` §5 の「Linux/macOS の同等対応は後回し」が実態（Unix `apply_process_group` 実装済み・全 6 tracked CLI サイト適用済み、macOS のみ対象外）と乖離 ②`process_util/mod.rs` の tracked サイト検査に `track_child(` 新規サイト自動検出と `ProcessJob::new()` 検査を追加して将来の Job/pgid 漏れも構造的に防止 ③`lib.rs` `open_folder_in_explorer` doc コメント（旧 7 サイト列挙）・`process_util/mod.rs` 冒頭 doc コメント・`docs/design/phase0-tauri-reference.md` 注記の同期が必要 | `docs/process-tree-orphan-audit.md`、`gui/src-tauri/src/process_util/mod.rs`、`gui/src-tauri/src/lib.rs`、`docs/gui-development.md`、`docs/system-architecture.md`、`docs/design/phase0-tauri-reference.md` | 完了 |
| R-36 | T-05 独立俯瞰・adversarial review (DeepSeek V4 Pro, P2 1 件・P3 4 件) | F1 (P2: `impl`/ネスト `mod`/任意位置の `Command::new(`・`track_child(` 取りこぼし → `#[cfg(test)]` 除去後の全 production 出現数突合＋インデント関数抽出＋`impl` 内 red テスト追加)・F2 (P3: `CARGO_MANIFEST_DIR/src` 再帰走査で `mod.rs` 自身および将来追加 `.rs` ファイルも網羅)・F3 (P3: `process_group,` 短縮構文固定を `process_group:` も許容するよう緩和)・F4 (P3: 散文 3 箇所の「全 11」重複を SSoT `process-tree-orphan-audit.md` ポインタへ集約) を解消（F5 は歴史的抜粋として注記済み） | `gui/src-tauri/src/process_util/mod.rs`、`gui/src-tauri/src/lib.rs`、`docs/gui-development.md`、`docs/system-architecture.md` | 完了 |
| R-37 | T-05 PR `#1245` CI `security-audit.yml` (`npm audit`) 失敗（ユーザー指示により本 PR で解消） | `gui/package.json` の `vite 8.3.5` が critical advisory `GHSA-p4f5-76q4-ffq7` に該当し `npm audit --audit-level=moderate` が exit 1 → `vite` を exact pin `8.4.4` へ更新し `gui/package-lock.json` を再生成して 0 vulnerabilities へ収束（D11 の一部を前倒し消化）。さらに `gui/package.json` は `mutation.mjs` の `CONFIG_FILES` 対象で `STALE` になるため、`cd gui && npm run test:mutation` を再計測して `gui/mutation-baseline.json` を `FRESH` 更新する | `gui/package.json`、`gui/package-lock.json`、`gui/mutation-baseline.json` / `npm audit --audit-level=moderate`, `npm run lint && typecheck && test && build && test:mutation && test:mutation:status`, WSL2 `gui-eval` | 完了 |
| R-38 | T-06 (`#1170`) 着手前実測（全 10 件 `cargo tree --target all`・crates.io 調査・ユーザー承認） | ①全 10 件の依存経路実測で、`proc-macro-error 1.0.4`（`tauri -> gtk/glib -> glib-macros / gtk3-macros`、Linux ビルドのみで Windows 非同梱）に加え、`unic-*` 5 件（`RUSTSEC-2025-0081/0075/0080/0100/0098`）も `selectors` ではなく `tauri-utils -> urlpattern -> unic-ucd-ident` 経由であることが判明 → `audit.toml` のヘッダ・各行コメントと `#1170` の表を実測経路へ訂正 ②`docs/ci-security-audit.md` 発火条件 `paths` 行に `gui/src-tauri/.cargo/audit.toml` の記載漏れがあるため同期 ③`gui/src-tauri/src/process_util/mod.rs` の `tokio 1.52.1` doc URL を `1.54.2` へ同期 ④pin 先バージョンは `1.53.4` と `1.54.2` の 2 択をユーザーへ確認し、`tokio = "=1.54.2"` で承認取得 | `gui/src-tauri/Cargo.toml` & `Cargo.lock`、`gui/src-tauri/.cargo/audit.toml`、`gui/src-tauri/src/process_util/mod.rs`、`.github/workflows/security-audit.yml`、`docs/ci-security-audit.md`、`docs/declaration-catalog.md`、`#1170` / `cargo test --lib --no-default-features`, WSL2 `gui-eval`, CI `security-audit.yml` (`cargo audit`) | 完了 |
| R-39 | T-07 (`#997`) 実装 | ①per-case テスト 4 関数（root 別に timestamp をリテラルで持つ）を `test_areamap_seed_locality` / `test_areamap_no_detection_when_invisible` の 2 関数へ統合し、役割宣言から `("video_id", "t")` で parametrize（assert 済み集合を mark から読み出すため）。slow の collect 件数は 9 件のまま（`docs/release-process.md` G2 と一致）②root 単位の `skipif` を `_require_gt_video` 内の root 判定へ移動 ③役割宣言と GT ラベル（`visible` / `bbox`）の矛盾を検出する `_gt_role_problems` を追加 ④`_EXPECTED_GT_CASES` コメントと drift guard のメッセージから「被覆を保証しない」記述を更新 | `tests/test_areamap_slow.py`、`tests/test_areamap.py`、`docs/testing-guide.md` / `pytest tests/test_areamap.py`、`pytest -m slow_detect --collect-only tests/test_areamap_slow.py`（9 件）、除外記録削除・positive 宣言削除の 2 通りの red 注入 | 完了 |
| R-40 | T-07 独立 adversarial review (DeepSeek V4 Pro, P2 1 件・P3 2 件) | F1 (P2: `pytest.param(..., marks=skip/skipif/xfail)` や関数単位の skip/xfail が assert 済みに数えられる false-green → 除外して「未 assert」として検出) / F2 (P3: 同一動画内の timestamp 重複が set 比較で消える → `Counter` の多重集合で比較) / F3 (P3: assert 済み集合のテストが case の literal を再列挙 → 役割宣言からの集合比較へ変更) を解消 | `tests/test_areamap_slow.py`、`tests/test_areamap.py` / 追加テスト 4 件の RED→GREEN、negative case へ skip を付ける red 注入 | 完了 |
| R-41 | PR `#1247` Round 1 `review-pr` (DeepSeek V4 Pro, P3 1 件) | F1: `_gt_role_problems` の `visible` 側分岐 (positive が `visible=false` / negative が `visible=true` / 宣言した case が manifest に無い) に red テストが無い → 4 件追加し、`visible` 判定を外す注入で positive / negative の両方が赤になることを確認 | `tests/test_areamap.py` / `pytest tests/test_areamap.py` | 完了 |
| R-42 | 引き継ぎ (eager-engine, `#1248`) | areamap GT の `masked-a29-m001` が参照するクリップ `${ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER}/_masked_a_out/29/clips/match_001.mp4` が E: 原本 / F: バックアップ / 台帳 `tests/baselines/source-videos.sha256.json` のいずれにも無く、`pytest -m "slow_detect and not baseline_regen" tests/test_areamap_slow.py` が 9 collected / 5 passed / 3 skipped / 1 failed になる (`test_areamap_gt_video_availability` が欠落を検出)。`_masked_a_out/` は台帳の保全対象外のため、欠落しても台帳照合では検出できない | **Windows 側の作業** (WSL2 では実施できない)。元動画 `E:/allaganeye-samples/20250527-29/20250527-29/2026-05-29 20-58-34.mkv` (約 161 GB) から再生成し、生成コマンドと allaganeye のバージョンを `#1248` へ記録する → `t=200.0` / `t=400.0` のフレームを目視してエリアマップ window が GT の bbox `[0.0, 0.171, 0.151, 0.429]` に収まることを確認する (収まらない場合は GT の `t` / bbox と `_EXPECTED_GT_CASES`・役割宣言を同じ変更で直す) → クリップを `tests/baselines/source-videos.sha256.json` へ SHA-256 + size で登録し F: へコピーする → `docs/testing-guide.md` の `_masked_a_out/` を保全対象外とする記述を GT が参照するファイルについて改める → Windows で `pytest -m "slow_detect and not baseline_regen" tests/test_areamap_slow.py` が 9 collected / SKIP ゼロ / 全 PASS になる。**Phase 5 (`#1227` リリース) の前に完了する** | 完了（PR `#1251`・`#1263`、2026-12-18 close 済） |
| R-43 | T-08 (`#32`) 着手時の Linux 実測 | `pytest --ignore=tests/hooks/ -rs` の skip 理由を数えると、Windows 専用理由の non-slow テストは 33 nodeid（`tests/test_path_schema_contracts.py` の parametrize 2 件を個別に数える）で、`tests/hooks/test_scaffold.py::test_resolver_derives_git_bash_from_git_exe` と合わせて **34 nodeid** になる。計画書の `31/33` は parametrize 2 件を 1 件と数えた値で、CI が実行するのは現状 32/34 である（#1237 追加分を除いた 30 nodeid + `test_export_cli` / `test_minimap_command` の 2 nodeid） | §2-5・T-08・D3・R-10 の数値を 34 nodeid 基準（32/34 → 34/34）へ修正し、`docs/testing-guide.md` の living doc には件数を書かない（件数は日付付きの実測記録として計画書にだけ置く）。`pytest --ignore=tests/hooks/ -rs` の skip 理由集計と `.github/workflows/ci.yml` の nodeid 一覧で確認 | 完了 |
| R-44 | PR (`#32`) 独立レビュー (opencode run + deepseek/deepseek-v4-pro, P2 2 件・P3 4 件) | F1 (P2: `tests/hooks/test_scaffold.py::test_resolver_derives_git_bash_from_git_exe` が `_resolve_bash()` の resolve 済みパスと `str(derived_bash)` の非 resolve パスを比較しており、`tmp_path` に 8.3 短縮名や junction があると初回 Windows CI が落ちうる) を `Path(...).resolve()` 同士の比較へ修正 ・ F2 (P2: 計画書 D3・R-10 が旧 `33/33`・`31/33` のまま) を 34 nodeid 基準へ統一 ・ F3 (P3: `export_cli` 除外の説明が「Windows 専用」の定義内に混在) を別 bullet へ分離 ・ F4 (P3: living doc に件数 `34 nodeid` を機械ガードなしでハードコード) を living doc から件数を外し、`.github/workflows/ci.yml` の pytest 行と `docs/testing-guide.md` の対象一覧を正とする形へ修正 ・ F5 (P3: T-08 の検証列「SKIP 0」が windows-latest の環境依存 self-skip で達成不能) を「追加 2 nodeid の PASS と 34 nodeid 全件選択。環境依存 self-skip の 2 件は対象外」へ修正 ・ F6 (P3: 対象範囲の事実が ci.yml / testing-guide / gui-development の 3 spot にあるが宣言カタログ未登録) を `win-test-ci-scope` (prose-only) 行 + `tests/scripts/test_check_declarations.py` `EXPECTED_IDS` へ登録 | `tests/hooks/test_scaffold.py`、`docs/testing-guide.md`、`docs/gui-development.md`、`docs/declaration-catalog.md`、`tests/scripts/test_check_declarations.py`、計画書 / `python scripts/check_declarations.py`, `pytest tests/scripts/test_check_declarations.py`, `bash scripts/check-markdownlint.sh`, CI `python-windows-path-sandbox` | 完了 |
| R-45 | `#32` close-issue 実測再検証 | PR `#1249` のマージ後 base (`1db7bfe`) で `## 必要な作業` 6 項目を逐条実測し (`docs/metadata-spec.md:363` / `tests/conftest.py:97-105` / `pyproject.toml:125` / `.github/workflows/ci.yml` の 2 job / PR `#1249` の CI run)、2026-12-18 に `#32` を close した。既存コメント「v0.4.0 の対象外（0.4.1 以降で消化）」を訂正コメントで上書きした。T-08 の状態欄が PR `#1249` 時点で未着手のままだったため完了へ更新 | 計画書 T-08 状態欄 / `#32` の close コメント | 完了 |
| R-46 | T-09 (`#1138`) 実装開始時の再同期 | ① 引き継ぎ後に他セッションの Stage 1 整理 (PR `#1250`〜`#1254`) が `develop-0.4.0` へ入り、PR テンプレートは `16 box（受け入れ条件 2 + Self-Test Report 14）`・全 box gate 対象へ変わっていた（R-11 の `25/14` は陳腐化）。新チェック項目「新規 CLI オプション追加時」を Self-Test Report へ足し、**17 box（受け入れ条件 2 + Self-Test Report 15）** へ更新して `.github/scripts/check-pr-checklist.test.js` の pin と `docs/l2-workflow.md` §Self-Test Report 規約を同期した ② (a) 公開決定分を `#1255`（`--min-blackout-duration`）と `#1256`（`--min-match-duration`）として起票した（0.4.1 向け、`P2-medium` / `l2a-gui` / `task`） ③ `docs/tuning-guide.md` の該当 3 節へ GUI 導線（未対応の現状と予定 issue）を追記した | `docs/ui-interaction-spec.md` §4、`docs/l2-workflow.md`、`.github/pull_request_template.md`、`.github/scripts/check-pr-checklist.test.js`、`docs/declaration-catalog.md`（`cli-gui-parity`）、`tests/scripts/test_check_declarations.py`、`docs/gui-development.md`、`docs/tuning-guide.md` / `node --test .github/scripts/check-pr-checklist.test.js`, `python3 scripts/check_declarations.py`, `bash scripts/check-markdownlint.sh`, `#1255`, `#1256` | 完了 |
| R-47 | T-09 (`#1138`) 採否決定の経緯 | 非公開オプションの採否を 4 択の `AskUserQuestion` で確認したが回答が得られなかったため、推奨案（(a) GUI 公開 = detect の `--min-blackout-duration` / `--min-match-duration` の 2 件のみ、他は (b) 非公開維持）を採用して実装した。全項目の採否と理由は `docs/ui-interaction-spec.md` §4 の表に残してあり、(a) の 2 行は「公開決定」と断定せず「(a) GUI 公開を推奨・Idios 確認待ち」と書く（F4 対応）。回答が得られた時点で表と issue (`#1255` / `#1256`) を更新できる | `docs/ui-interaction-spec.md` §4、`#1138` の PR 本文 | 完了（2026-12-18 に Idios が推奨案を確定。表は「(a) 2 件のみ公開」で確定済み） |
| R-48 | PR (`#1138`) 独立レビュー (opencode run + deepseek/deepseek-v4-pro, P2 1 件・P3 5 件) | F1 (P3: 「全 9 サブコマンド」は root を含むため用語が不正確) を「全 9 コマンド（サブコマンド 8 + root）」へ修正 ・ F2 (P3: split「全 20 オプション」/ debug-brightness「全 6 オプション」が位置引数 `VIDEO_PATH` を含んでいた) を「全 19 オプション + 位置引数」「全 5 オプション + 位置引数」へ修正 ・ F3 (P3: 更新義務の範囲が「追加・変更」「追加・変更・削除」「新規追加時」で揺れていた) を全 spot「追加・変更・削除」へ統一（PR テンプレート行と N/A 文言も含む） ・ F4 (P2: 表が (a) 2 件を「公開決定」と断定していたが Idios 回答は未取得) を「(a) GUI 公開を推奨・Idios 確認待ち」へ修正し、tuning-guide の「追加予定」も「0.4.1 向けの候補」へ訂正（その後 2026-12-18 に Idios が推奨案を確定したため「公開決定 — #1255 / #1256」と「0.4.1 で追加予定」へ戻した） ・ F5 (P3: 計画書 T-09 説明列と §3-1 に旧 `25/14` 件数が残存) を `17 box` 基準＋ Stage 1 後の再計測注記へ更新 ・ F6 (P3: `--no-cache` と indicators `--interval` を「自動」に分類していたが定義と合わない) を「非公開: 未対応」へ移し補足を書き直した | `docs/ui-interaction-spec.md` §4、`docs/tuning-guide.md`、`docs/l2-workflow.md`、`.github/pull_request_template.md`、`.github/scripts/check-pr-checklist.test.js`、計画書 / `node --test .github/scripts/*.test.js`, `bash scripts/check-markdownlint.sh`, `python3 scripts/check_declarations.py` | 完了 |
| R-49 | T-10 (`#1145`) 実装・mutation | ① 6 画面の重複骨格 CSS 597 行を `gui/src/styles/screen-layout.module.css` へ集約し `gui/src/components/ScreenHeader.tsx` を新設 ② mutation 差分で `` `${screenLayout.a} ${screenLayout.b}` `` の className テンプレートリテラルが 23 survivor を生んだため、修飾子を CSS Modules の `composes` に変え TSX を修飾子クラス 1 参照へ統一（変異点を除去）。残る survived は `IndicatorsScreen` の「クリップを切り抜く」条件分岐 3 件・header 戻るボタン 2 件・`ScreenHeader` の caption 有無 1 件で、テスト追加で kill ③ 見た目差分: Preview / Export の `.backButton` を Group B 標準へ、Minimap の `.purpose` 60ch→70ch、`.errorMessage` のハードコード色を danger token へ（Clips は gap 6→4px）、Minimap の token fallback 83 件を bare token 化 ④ WSL2 の Noto CJK で 8 枚一括再撮影し `image/screenshot-manifest.json` の `notes` にフォント差異を記載 ⑤ PR `#1259` (`#1199` の `where` 現行化) が先に develop へ入ったため rebase し、`mutator.accepted.json` の `where` 119 件を再同期・obsolete 6 件を削除、`npm run test:mutation` を再実行して `gui/mutation-baseline.json` を FRESH に更新 | `gui/src/styles/screen-layout.module.css`、`gui/src/components/ScreenHeader.tsx` & test、6 画面の `.tsx` / `.module.css`、`gui/mutator.accepted.json`、`gui/mutation-baseline.json`、`docs/ui-architecture.md`、`image/*` / `npm run lint && typecheck && test && build`、`npm run test:mutation`、`npm run test:mutation:status`、`wsl-gui-e2e.sh --workflow` | 実装済み（PR 作成中） |
| R-50 | T-11 (`#1137`) 実装・mutation・E2E | ① `HelpTip` の `computePlacement` に水平フリップ (`align: 'start' \| 'end'`、右の残りが 300px 未満かつ左に 300px 以上の余白で `popoverAlignEnd`、`data-align` を追加) を実装 ② `gui/src/constants/helpText.ts` に領域 X/Y/W/H・出力先・命名規則・形式の共通文言を集約し、4 画面 14 項目 (Clips 6 / Minimap 4 群 / Indicators 1 群 / Export 3) に `HelpTip` を展開、`ClipsScreen` の `束ね (秒)` native `title` を撤去 ③ `docs/ui-interaction-spec.md` §1.7 / §2.1.10.7 の「4 項目」を 5 項目へ直し 4 画面の help 要件と水平フリップ仕様を追記、`CHANGELOG.md` に利用者向け entry を追加 ④ mutation 差分 1 pass の survivor 12 + NoCoverage 3 を `helpText.test.ts` の完全文言 pin・Clips の文言完全一致テスト・`computePlacement` の null 経路 export + テストで kill し、`MinimapScreen` の `frameMatchIndex ?? ''` は `<select>` の仕様上 equivalent として accept、旧 `ufg2hi17to` (到達不能分岐) を削除 ⑤ WSL2 の Noto CJK で README スクショ 8 枚を一括再撮影し `image/screenshot-manifest.json` に #1137 再撮影を追記 ⑥ `scripts/e2e/gui-smoke.mjs` の workflow に実 Tauri バイナリでの HelpTip hover / Tab focus / Escape 確認を追加し WSL2 `wsl-gui-e2e.sh --workflow --keep-temp` → `--skip-build` → `wsl-gui-cleanup.sh --apply` を完走 | `gui/src/components/HelpTip.{tsx,module.css,test.tsx,mutations.test.tsx}`, `gui/src/constants/helpText.{ts,test.ts}`, `gui/src/screens/{Clips,Minimap,Indicators,Export}Screen.{tsx,module.css,test.tsx}`, `image/*`, `image/screenshot-manifest.json`, `docs/ui-interaction-spec.md`, `scripts/e2e/gui-smoke.mjs`, `gui/mutator.accepted.json`, `CHANGELOG.md` / `npm run lint && npm run typecheck && npm test && npm run build`, `npm run test:mutation`, `npm run test:mutation:status`, `python3 scripts/check_screenshot_freshness.py`, `python3 scripts/check_changelog_style.py`, WSL2 `wsl-gui-e2e.sh --workflow` | 実装済み（PR 作成前） |
| R-51 | T-11 (`#1137`) mutation 修正の収束確認（ドキュメント立ち戻り） | mutation の survivor / NoCoverage 修正 (R-50 ④) の後に該当仕様を読み直し、曖昧な点・抜け漏れを 3 点手当てした: ① 右端フリップが §1.7 では「右に最大幅が残っておらず左に余白があるとき」とだけ書かれており判定境界が曖昧だった → `window.innerWidth - rect.left < 300` かつ `rect.right >= 300` と明記し、左余白 300px 未満では反転しないことを追加 ② `MinimapScreen` の `frameMatchIndex ?? ''` は一致 option の無い `<select>` の value がブラウザに `''` へ戻される equivalent mutant だった → §2.6.8 に選択肢 0 件時の value は空文字になることを明記 ③ `computePlacement(null)` の既定配置は内部関数の防御であり UI 仕様の変更ではないため §1.7 への追記は見送り、`HelpTip.test.tsx` の null 経路テストで固定（`helpText.test.ts` の完全文言 pin も §1.7「数値はコード定数から組み立て doc に複製しない」に反しない） ④ 修正の波及記録が R-50 へ事後追記になっていたため、本行で収束確認の内容と参照先を補完 | `docs/ui-interaction-spec.md` (§1.7 配置 / §2.6.8)、`gui/src/components/HelpTip.test.tsx`、`gui/src/constants/helpText.test.ts` / `bash scripts/check-markdownlint.sh`, `python3 scripts/check_doc_code_refs.py`, `cd gui && npm run test:mutation:status` (`FRESH` 維持) | 完了 |
| R-52 | PR #1261 review Round 1 F1 | `ClipsScreen` の 6 設定項目を `HelpTip` 追加時に `<label>` から `<div>` へ変えたことで、ラベル文字クリックでの入力フォーカスが失われる退行をレビューで検出（`aria-label` により読み上げ名は維持されていたがクリック領域が縮小）。`<label htmlFor>` + `useId()` で各 input / select へ結び付け、HelpTip は label の兄弟に置いて復旧した。あわせて 行変更で mutant が生成されなくなった accept `cg6h672hb9` を `mutator.accepted.json` から削除し、WSL2 で README スクショ 8 枚を再撮影して `--update`（`04-preview.png` は撮影の非決定性による差分） | `gui/src/screens/ClipsScreen.tsx`, `gui/mutator.accepted.json`, `gui/mutation-baseline.json`, `image/*`, `image/screenshot-manifest.json` / `cd gui && npm run lint && npm run typecheck && npm test && npm run build && npm run test:mutation && npm run test:mutation:status`, `python3 scripts/check_screenshot_freshness.py` | 完了 |
| R-53 | T-12 (`#1197`) 1 ファイル計測 | 計画書は `namePatternSandbox.ts` の残未検出を 2 件（`1dsw1wuddok` / `y5est4lcnw`）前提としていたが、`--include src/utils/namePatternSandbox.ts --reporter agent` の実測で既存 2 件 kill 後に追加 48 件（Survived 41 + NoCoverage 9）が残ることが判明（合計 50 gaps）。受け入れ条件「gaps に Survived が残っていない」を満たすため、同じテストファイルへ新規ケースを追加して kill し、equivalent 8 件（drive letter 正規化 1・`?? ''` 到達不能 1・先頭 `/` 除去 3・空配列 `pop` 2・`rows.length === 0` 早期 return 1）は `where` の実測位置と同等性根拠付きで `mutator.accepted.json` へ accept する。既存テストの期待値は変更しない。`path.ts` は既に gaps 0 | `gui/src/utils/namePatternSandbox.test.ts`, `gui/mutator.accepted.json`, `gui/mutation-baseline.json` / `npx mutator --include src/utils/namePatternSandbox.ts --reporter agent`（gaps 0）, `npx mutator --include src/utils/path.ts --reporter agent`（gaps 0）, `npm run lint && npm run typecheck && npm test`, `npm run test:mutation` & `test:mutation:status` | 完了（`namePatternSandbox.ts` 1 ファイル計測 gaps 0 / Killed 173 / Ignored 8、`path.ts` gaps 0 / Killed 61 / Ignored 5、テスト 20→43 件、`npm run test:mutation` exit 0 で台帳 head `4439ddb` 更新、`test:mutation:status` FRESH） |
| R-54 | 4-1 計画化時の最新ベース再確認 (`8c0536b`) | `#1199` は PR `#1253`・`#1259`・PR `#1260`/`#1261` の再同期で close 済み、`#1203` は PR `#1244`（`gui/mutator.config.ts` コメント修正含む）で close 済み。`reason` 行番号同期は Stage 1-3 (`#1253`) で禁止規約＋guard test (`tests/scripts/test_mutator_accepted_reasons.py`) 化されたため手作業同期を廃止。`gui/mutation-baseline.json` は `mode: incremental`（`head 4439ddb`）で `fullRun` が `6105e4b` / 143 files 時点のままなので、Phase 3 完了後の残作業は最終 HEAD での `where`/missing 機械照合と `MUTATION_FULL=1` による最終 full 認証のみ | T-13 / §4-1 を更新 | 計画反映済み |
| R-55 | T-13 (`#1199` / `#1203` 残り) 実装・最終 full 認証 | 最終 HEAD での `listMutants` 機械照合で accepted 126 entry のうち 117 件が `where` 不一致（PR `#1260` の同期で列が 0 始まりになり、行 41 件も Phase 3 変更でドリフト）。生成値（1 始まり列）へ 117 件を再同期し `missing 0`・`whereDiff 0` を確認、`MUTATION_FULL=1 npm run test:mutation` を完走（10034 mutants / 147 files、`mode: full`）して `gui/mutation-baseline.json` を `head 3957206` で更新し `FRESH` を実測 | `gui/mutator.accepted.json`（commit `3957206`）, `gui/mutation-baseline.json` / `node .mutator/audit-where.mjs`（一時スクリプトは削除）, `pytest tests/scripts/test_mutator_accepted_reasons.py`, `MUTATION_FULL=1 npm run test:mutation`, `npm run test:mutation:status` (`FRESH`), `npm run lint && npm run typecheck && npm test && npm run build` | 完了 |
| R-56 | T-15 (`#1227`) Stage 1-A | バージョン更新 (`0.3.2 → 0.4.0`) だけで `gui/package.json`・`gui/package-lock.json` のハッシュが変わり `mutation-baseline` が `STALE` になる問題を解消するため、`gui/scripts/mutation.mjs` に `normalizeTrackedContent()` を導入し、SemVer `version` / `packages[""].version` のみを `<semver>` に正規化してハッシュ化＋WSL2 で初回 full 再認証を 1 回実施する | `gui/scripts/mutation.mjs`、`tests/scripts/test_mutation_wrapper_base_fallback.py`、`docs/testing-guide.md`、`gui/mutation-baseline.json` / `pytest tests/scripts/test_mutation_wrapper_base_fallback.py`（44 passed、TDD RED→GREEN）、`npm run test:mutation`（full 10105 mutants, 84.1%, 49m39s）& `npm run test:mutation:status` (`FRESH`) | 完了 |
| R-57 | T-15 (`#1227`) Stage 1-B (D11) | 未更新 Dependabot PR 3 件（`#1165` `datamodel-code-generator==0.101.0`、`#1101` `actions/cache@v6`、`#1099` `actions/setup-python@v7`）を v0.4.0 へ取り込む（`datamodel-code-generator` 更新に伴うコード生成差分・依存 pin・CI/型互換性検証を含む） | `constraints.txt`、`allaganeye/metadata_types.py`（差分 0 件を確認）、`.github/workflows/{ci,release-build,release-publish}.yml` / `pip install -e ".[dev]" -c constraints.txt --upgrade`（衝突なし）、`pytest tests/test_dependency_pins.py tests/test_metadata_types.py tests/test_metadata_schema.py`（134 + 12 passed）、`python3 scripts/codegen/generate.py --py`、`ruff`、`pyright`、`git grep` 0 件 | 完了 |
| R-58 | T-15 (`#1227`) Stage 1-C (5-2) | `CHANGELOG.md` の `#1132` 誤字修正（`置き換えるようにました` → `置き換えるようにしました`）、0.4.0 主要ドキュメント整合確認、および本計画書の台帳・コマンド状態同期 | `CHANGELOG.md`、本計画書（確認対象: `AGENTS.md`, `docs/{design-overview,release-process,quickstart}.md`, `README.md`, `scripts/build-portable-zip.ps1`） / `python3 scripts/check_changelog_style.py`、`bash scripts/check-markdownlint.sh` | 完了 |
| R-59 | T-15 (`#1227`) Stage 1 独立技術レビュー (deepseek-v4-pro, F2/F3) | ① `normalizeTrackedContent()` の `JSON.parse` → `JSON.stringify` で空白・整形差も正規化されることをコメントと `docs/testing-guide.md` に正確記載（F2） ② `tests/scripts/test_mutation_wrapper_base_fallback.py` の `_digest()`・`_write_state()` へ同正規化ルールと `CONFIG_FILES` 非対応の明記を追加（F3） | `gui/scripts/mutation.mjs`、`docs/testing-guide.md`、`tests/scripts/test_mutation_wrapper_base_fallback.py`、`gui/mutation-baseline.json` / `pytest tests/scripts/test_mutation_wrapper_base_fallback.py`（45 passed）、`cd gui && npm run test:mutation`（diff 2.5s）& `npm run test:mutation:status` (`FRESH`), `bash scripts/check-markdownlint.sh` | 完了 |
| R-60 | Windows 実機テスト報告（`b363b714`）＋横断監査（ユーザー承認済） | 報告 2 件はいずれも v0.3.0 期来の既存課題（v0.4.0 本番回帰なし）と特定。横断監査で見つかった兄弟 3 件を含め 5 項目を一括修正し、`develop-0.4.0` PR → `release/v0.4.0` サブ PR で Draft PR `#1268` に反映する: ①廃案 `tests/test_presence_validation.py` 削除・`allaganeye/video/presence.py` `_grid_timestamps` 半開区間 `[0, duration)` 化 & `detect_matches_by_presence` 末尾 `>= duration` 化（EOF `UNKNOWN` 回避）・`tests/test_presence.py` / `tests/presence_harness.py` 同期 ②supersede 済み `#809` の `tests/test_vtuber_ground_truth.py` 削除（`vtuber-primary-ground-truth.json` 保持）・`tests/test_l3_phase2_parity.py` の parity 比較を `#822` アンカー付きへ統一・`docs/testing-guide.md` 参照同期 ③`scripts/validate-fps-retirement.py` を本番同一 dual seek（`SEEK_LEAD_SECONDS = 5.0`、スクリプト側の安全策として `-nostdin` 追加、`emit_pts = input_seek + rel_pts`）& 定数タイムアウト `_CHUNK_TIMEOUT_S = 120.0` へ統一、`tests/test_v030_baseline_regression.py` の非 Windows skip を `("nvidia", "amd")` に拡大、`tests/test_validate_fps_retirement.py` 更新 ④`allaganeye/video/gpu_detector.py` で `with _proc_deadline_watchdog(proc, deadline) as watchdog:` の `watchdog.fired` を判定しタイムアウト警告・エラーを明示化（`tests/test_gpu_detector.py` 追加） | `allaganeye/video/presence.py`, `allaganeye/video/gpu_detector.py`, `scripts/validate-fps-retirement.py`, `tests/test_presence_validation.py` (削除), `tests/test_vtuber_ground_truth.py` (削除), `tests/test_presence.py`, `tests/presence_harness.py`, `tests/test_l3_phase2_parity.py`, `tests/test_v030_baseline_regression.py`, `tests/test_validate_fps_retirement.py`, `tests/test_gpu_detector.py`, `docs/testing-guide.md` / `ruff`, `pyright`, full `pytest`, `check_doc_code_refs.py`, `check_declarations.py`, `check_agent_migration_sweep.py`, `check_root_dotfiles.py`, `check-markdownlint.sh`, `npm run test:mutation:status`, `check_scope.py`, 独立レビュー | 完了 |
| R-61 | `b51ec72` 独立レビュー (`opencode / deepseek/deepseek-v4-pro`, F1–F5) | ① F1 (P3): `_parse_first_emitted_pts_time` の引数名・docstring と `TestParsePtsTime` を dual-seek 前提（`input_seek` 起点で `pts_time` が 0 始まり）へ更新 ② F2 (P3): `_probe_single_frame` の 30s timeout を加味し `4×(120+30)=600s` に余裕を持たせるため `test_vendor_golden_brightness` 外側 `timeout` を `720` 秒へ拡大しコメントとテスト式を同期 ③ F3 (P3): `gpu_detector.py` の `is_tail_chunk=True` + `watchdog.fired` 経路（`proc.returncode != 0` 分岐）でも watchdog 警告・エラーを返すよう統一＋tail テスト追加 ④ F4 (P2): `test_l3_phase2_parity.py` の `assert anchor is not None` を `pytest.skip` へ緩和 ⑤ F5 (P3): `R-60` の `-nostdin` 記述を「スクリプト側の安全策」へ訂正 | `scripts/validate-fps-retirement.py`, `tests/test_validate_fps_retirement.py`, `tests/test_v030_baseline_regression.py`, `allaganeye/video/gpu_detector.py`, `tests/test_gpu_detector.py`, `tests/test_l3_phase2_parity.py`, 本計画書 / `ruff`, `pyright`, targeted + full `pytest`, `check-markdownlint.sh` | 完了 |
