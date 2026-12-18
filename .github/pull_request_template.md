<!--
変更規模に応じた 2 段階テンプレート (`docs/l2-workflow.md` §PR body 規約):

【Fast-Track (軽量変更)】
変更行数が 100 行未満（追加＋削除 < 100 行）、外部入力境界・metadata スキーマ・CLI オプションの変更を含まず、
かつ俯瞰レビュー起動条件に該当しない PR は、本テンプレート全文の代わりに以下の定型 10〜12 行程度で提出できます:

## 概要 (Fast-Track)
- 期待値・現状: <何をなぜ直すか 1-2 文>
- 修正内容: <変更点の箇条書き>
- Refs #123
- 計画・波及収束: <軽量変更メモ> / 波及 <N> 件 (未処理 0 件)
- CHANGELOG entry: `## [Unreleased]` 追記済み または `不要 (内部専用 — <理由>)`

#### Self-Test Report (machine-verified)
- [x] `<実行した自動チェックコマンド>`

【Standard (通常変更)】
上記以外の変更は以下のテンプレートを使用してください（変更ファイル > 30 または変更行数 > 1,000 に達する場合は PR 作成前に Phase 分割を検討し、`python3 scripts/check_scope.py --base origin/<base>` で確認すること）。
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

#### ベース同期確認 (Pre-flight、`docs/l2-workflow.md` §「PR 作成 Pre-flight」)

- PR 作成時の base HEAD: `<sha>` (`git rev-parse origin/<base>` 出力)
- PR head の base 取り込み: 取り込み不要 (base 進行なし) / merge 済み / rebase 済み (直近マージ PR との変更ファイル交差確認済み)

#### Self-Test Report (machine-verified — 全件 `[x]` で validate-checklist 通過)

<!--
変更ファイル path に応じて該当する job を `[x]`、非該当は `[x]` + `N/A: <理由>` を付記。
俯瞰レビュー (#945 / #1234) の起動条件:
  (a) doc-only PR (CHANGELOG.md を除く全変更ファイルが docs/** / *.md)
  (b) docs/superpowers/specs/** または docs/superpowers/plans/** への新規ファイル追加を含む
  (c) CHANGELOG.md を除く変更ファイルのうち doc ファイル数が過半
  (d) CHANGELOG.md を除く doc 変更行数が 50 行以上かつ全変更行数の 50% 以上
-->

- [ ] `ruff check .` (python-core 変更時)
- [ ] `ruff format --check .` (python-core 変更時)
- [ ] `pyright --pythonpath .venv/bin/python` (python-core 変更時)
- [ ] `pytest` (python-core 変更時、slow 除外)
- [ ] `cd gui && npm run lint` (gui-frontend 変更時)
- [ ] `cd gui && npm run typecheck` (gui-frontend 変更時)
- [ ] `cd gui && npm test` (gui-frontend 変更時)
- [ ] `cd gui && npm run build` (gui-frontend 変更時)
- [ ] `cargo check --manifest-path gui/src-tauri/Cargo.toml` (gui-rust 変更時)
- [ ] `cd gui && npm run test:mutation:status` (gui mutation — 最終コミット前に台帳更新して FRESH 確認)
- [ ] `Invoke-Pester -Path scripts/tests/` (installer-pester 変更時)
- [ ] 俯瞰レビュー (#945): <起動条件該当時は「実施 (手段/モデル: ... / finding N 件 / 消化 M 件 / 残 K 件)」、非該当時は「非実施 (理由: ...)」>

#### 実機検証・補足記録 (machine-unverifiable — plain bullet で書く)

- 該当なし (gpu_detector.py / audio/ / video/detector.py / gui/ 変更なし) または `bash scripts/wsl-gui-e2e.sh --workflow` / Windows 実機確認結果
- 計画・波及収束: `<計画文書パス または 軽量変更メモ>` / 波及 `<N>` 件 (未処理 0 件)
- CHANGELOG entry: `## [Unreleased]` 追記済み または `不要 (内部専用 — <理由>)`

## 関連

- Refs #
- Base branch: `develop-0.4.0`
