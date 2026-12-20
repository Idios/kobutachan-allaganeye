<!--
変更規模に応じた 2 段階テンプレート (`docs/l2-workflow.md` §PR body 規約):

※ 規模集計では、テストファイル・生成物・台帳 (`mutation-baseline.json` / `mutator.accepted.json` / `screenshot-manifest.json` / codegen 型)・計画/アーカイブ/監査文書 (`docs/superpowers/**` / `docs/archive/**` / `docs/audits/**`) および削除行は数えません（実質対象ファイル数・実質追加行数）。

【Fast-Track (小規模変更)】
実質追加行数が 150 行未満で、外部入力境界・metadata スキーマ・CLI オプションの追加・変更を含まず、
かつ俯瞰レビュー起動条件に該当しない PR（50 行未満の軽微 doc 修正を含む）は、
本テンプレート全文の代わりに以下の定型 10〜15 行で提出できます:
（免除される記録: `destructive write boundary audit` と `俯瞰レビュー` は Fast-Track 適用条件上「非該当」が確定しているため省略可。必須の記録: `計画・波及収束`、`収束ゲート:`、`- Refs #...`、`CHANGELOG entry:`、および対象 path 変更時のみ `実機検証` / `GUI E2E`）

## 概要 (Fast-Track)
- 期待値・現状: <何をなぜ直すか 1-2 文>
- 修正内容: <変更点の箇条書き>
- Refs #123
- 計画・波及収束: <軽量変更メモ> / 波及 <N> 件 (未処理 0 件)
- 収束ゲート: 再現条件=<...> / 副作用=<...> / docs 同期=<...> / ID トリアージ=<...>
- CHANGELOG entry: `## [Unreleased]` 追記済み または `不要 (内部専用 — <理由>)`
- 実機検証: 該当なし (または `bash scripts/wsl-gui-e2e.sh --workflow` / Windows 実機確認結果)

#### Self-Test Report (machine-verified)
- [x] `<実行した自動チェックコマンド>`

【Standard (通常変更)】
上記以外の変更は以下のテンプレートを使用してください（実質対象ファイル数 > 30 または実質追加行数 > 1,000 に達する場合は Pre-flight Step 2 で Phase 分割を検討し、ユーザー承認済みの大規模変更は `Self-Test Report` の `check_scope.py` 行に `--allow-large (理由: ...)` を明記すること）。
-->

## 期待値 (あるべき姿)

<!-- 2-4 文。マージ後に動作やコードがどうあるべきか + なぜ目指すか。 -->

## 現状 (修正前)

<!-- 2-4 文。PR 作成時点でどうなっているか + 期待値とのギャップ。 -->

## 修正内容 (現状 → 期待値)

<!-- bullet list。関連 issue は `Refs #123` で記載 (`Closes / Fixes / Resolves` 禁止 = Iron Law 4)。 -->

## 受け入れ条件

<!--
Iron Law 1: 元 issue の `## 受け入れ条件` をコピーし、対応 diff / test を明示する。
heading 名は `pr-checklist.yml` の regex と完全一致させるため変更不可。
-->

- [ ] (条件 1) — 対応 diff: `<file>` / 対応 test: `<test_*>`
- [ ] (条件 2) — 対応 diff: ... / 対応 test: ...

### Iron Law 6: PR 作成前検証

#### ベース同期確認 (Pre-flight Step 1、`docs/l2-workflow.md` §「PR 作成 Pre-flight」)

- PR 作成時の base HEAD: `<sha>` (`git rev-parse origin/<base>` 出力)
- PR head の base 取り込み: 取り込み不要 (base 進行なし) / merge 済み / rebase 済み (直近マージ PR との変更ファイル交差確認済み)

#### Self-Test Report (machine-verified — 全件 `[x]` で validate-checklist 通過)

<!--
変更ファイル path に応じて該当する job を `[x]`、非該当は `[x]` + `N/A: <理由>` を付記。
俯瞰レビュー (#945 / #1234) の起動条件:
  (a) doc-only PR (CHANGELOG.md を除く全変更ファイルが docs/** / *.md かつ doc 変更行数 50 行以上)
  (b) docs/superpowers/specs/** または docs/superpowers/plans/** への新規ファイル追加を含む (行数不問)
  (c) CHANGELOG.md を除く変更ファイルのうち doc ファイル数が過半かつ doc 変更行数 50 行以上
  (d) CHANGELOG.md を除く doc 変更行数が 50 行以上かつ全変更行数の 50% 以上
-->

- [ ] `python3 scripts/check_scope.py --base origin/<base>` <!-- Pre-flight Step 2: 横断変更は --allow-multi-scope (理由: ...)、大規模変更は --allow-large (理由: ...) を追記 -->
- [ ] `ruff check .` (python-core 変更時)
- [ ] `ruff format --check .` (python-core 変更時)
- [ ] `ty check --python "$(dirname "$(git rev-parse --git-common-dir)")/.venv"` (リポジトリ直下の `.venv` 自動検出環境では `ty check` 単独可、python-core 変更時)
- [ ] `pytest` + `python3 scripts/check_test_migration_ledger.py` (python-core / `tests/` 変更時、slow 除外。非該当は `[x]` + `N/A: <理由>`)
- [ ] `cd gui && npm run lint` (gui-frontend 変更時)
- [ ] `cd gui && npm run typecheck` (gui-frontend 変更時)
- [ ] `cd gui && npm test` (gui-frontend 変更時)
- [ ] `cd gui && npm run build` (gui-frontend 変更時)
- [ ] `cargo nextest run -p allaganeye-core -p allaganeye-cli` / `cargo nextest run --lib --no-default-features -p allaganeye-gui` (gui-rust / `crates/` 変更時)
- [ ] `cd gui && npm run test:mutation:status` (gui mutation — WSL2 Node 24+ で差分の計測と台帳更新を済ませて `FRESH` にする。台帳更新は PR 最終コミット前に 1 回だけ、修正中は `--reporter` で差分確認のみ。CI job `mutation-baseline` と同じ判定)
- [ ] `python3 scripts/check_screenshot_freshness.py` (README スクショ — GUI source 変更時。再撮影は PR 最終コミット前に 1 回だけ行い `--update` で digest を書き戻す)
- [ ] `Invoke-Pester -Path scripts/tests/` (installer-pester 変更時)
- [ ] CLI オプションの追加・変更・削除時: `docs/ui-interaction-spec.md` §「CLI オプションと GUI 到達性の対応表」を更新 (該当なしは `[x]` + `N/A: CLI オプションの追加・変更・削除なし`)
- [ ] 俯瞰レビュー (#945): <起動条件該当時は「実施 (手段/モデル: ... / finding N 件 / 消化 M 件 / 残 K 件)」、非該当時は「非実施 (理由: ...)」>

#### 実機検証・補足記録 (machine-unverifiable — plain bullet で書く)

- 該当なし (gpu_detector.py / audio/ / video/detector.py / gui/ 変更なし) または `bash scripts/wsl-gui-e2e.sh --workflow` / Windows 実機確認結果
- 計画・波及収束: `<計画文書パス または 軽量変更メモ>` / 波及 `<N>` 件 (未処理 0 件)
- 収束ゲート: `再現条件=<...> / 副作用=<...> / docs 同期=<...> / ID トリアージ=<...>`
- CHANGELOG entry: `## [Unreleased]` 追記済み または `不要 (内部専用 — <理由>)`

## 関連

- Refs #
- Base branch: `develop-x.y.z` <!-- 現行の開発 branch に置換 -->
