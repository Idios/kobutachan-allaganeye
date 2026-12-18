# GUI 詳細設定に最小暗転時間 / 最小試合時間を追加 (#1255 / #1256)

## 目的

`docs/tuning-guide.md` の対処 `--min-blackout-duration`（試合の途中で分断されてしまう）と
`--min-match-duration`（短い試合が出力されない）を、CLI に落ちずに GUI の [詳細設定] から
設定できるようにする。Rust 側の `DetectParams` と `detect_command_args` は既に対応済みで、
GUI の store / 変換 / パネル / テスト / ドキュメントを揃える。

決定事項（Idios 確認済み 2026-12-18）:

1. #1255 と #1256 は 1 PR でまとめて対応する（`Refs #1255` / `Refs #1256`、Closes は付けない）
2. `minMatchDuration` の UI 下限は 1 秒（CLI が 0 以下を exit 5 で拒否するため）
3. 新しい HelpTip の文言は既存パネル項目と同じく `DetectionParamsPanel.tsx` 内の定数に置く

## 影響確認

- コード: `gui/src/state/appStateStore.ts`（`DetectionParams` / `DEFAULT_DETECTION_PARAMS`）、
  `gui/src/utils/detection.ts`（`toStartDetectParams` / `isDetectionParamsModified`）、
  `gui/src/screens/DetectionParamsPanel.tsx`。Rust は既存実装で変更なし
- テスト: `gui/src/screens/DetectionParamsPanel.test.tsx`（Tab 順・help トリガー・axe の既存 pin が影響）、
  `gui/src/utils/detection.test.ts`、`gui/src/state/appStateStore.test.ts`、
  `gui/src-tauri/src/lib.rs` の unit test
- ドキュメント: `docs/ui-interaction-spec.md` §4.1 の表 2 行 / §2.1.10 の項目数と HelpTip 件数 /
  §2.1.10.10・§2.1.10.11 の追加、`docs/tuning-guide.md` の 2 節の GUI 欄、
  `CHANGELOG.md` `## [Unreleased]` の Added
- 機械ガード: `docs/declaration-catalog.md` `cli-gui-parity` は宣言のみで gate なし。
  `scripts/check_declarations.py` / `scripts/check-markdownlint.sh` を実行する
- CI / GUI 評価: `gui/src` 変更のため GUI mutation testing（差分 2 pass）と
  `scripts/wsl-gui-e2e.sh` による GUI 評価が対象。`gui/src-tauri/src/lib.rs` 変更のため `cargo test --lib --no-default-features`

## 変更台帳

| ID | 対象 | 変更内容 | 検証 | 状態 |
| --- | --- | --- | --- | --- |
| P-1 | `gui/src/state/appStateStore.ts` | `DetectionParams` に `minBlackoutDuration`（既定 3.0）と `minMatchDuration`（既定 300.0）を追加し、`DEFAULT_DETECTION_PARAMS` を同期 | `appStateStore.test.ts` の既定値 / reset テスト | done |
| P-2 | `gui/src/utils/detection.ts` | `toStartDetectParams` が非既定値のときだけ 2 項目を送る。`isDetectionParamsModified` に 2 項目を追加 | `detection.test.ts` の omit / 送信 / modified テスト | done |
| P-3 | `gui/src/screens/DetectionParamsPanel.tsx` | 数値入力 2 つ（`aria-label` / `data-testid` 付き）と HelpTip 2 つを追加。`minBlackoutDuration` は下限 0・刻み 0.5、`minMatchDuration` は下限 1・刻み 1。空文字や下限未満は store を変更せず blur で現在値の表示に戻す。reset の `aria-label` 更新 | `DetectionParamsPanel.test.tsx` の入力 / 境界値 / help / Tab 順 / axe テスト | done |
| P-4 | `gui/src-tauri/src/lib.rs` | 実装変更なし。`--min-blackout-duration` / `--min-match-duration` の emit と既定時 omit、`camelCase` キーからのデシリアライズを unit test で pin | `cargo test --lib --no-default-features` | done |
| P-5 | GUI テスト 3 ファイル | P-1〜P-3 の境界値・既定値 omit・reset 同期を追加し、既存の Tab 順 / help トリガー / fixed key 集合の pin を更新 | `npm test` | done |
| P-6 | `docs/ui-interaction-spec.md` | §4.1 の 2 行を「公開」へ更新、§2.1.10 の件数・HelpTip 件数を 7 項目へ、§2.1.10.10 / §2.1.10.11 を追加 | 目視 + `bash scripts/check-markdownlint.sh` | done |
| P-7 | `docs/tuning-guide.md` | 2 節の GUI 欄を [詳細設定] の項目名を指す文言へ更新し、最小暗転時間の実効上限に合わせた対処文へ修正 | 横断 grep | done |
| P-8 | `CHANGELOG.md` | `## [Unreleased]` `### Added` に利用者向けの説明を追加 | 目視 + `scripts/check_changelog_style.py` | done |

## 検証方法

```bash
cd gui && npm run lint && npm run typecheck && npm test && npm run build
cd gui/src-tauri && cargo test --lib --no-default-features && cargo check
bash scripts/check-markdownlint.sh
python3 scripts/check_declarations.py
```

GUI mutation testing は `docs/testing-guide.md` §「GUI mutation testing」に従い差分 2 pass を回す。
GUI E2E は `scripts/wsl-gui-e2e.sh --workflow` を実行し、既存シナリオに無い詳細設定の操作は
`scripts/e2e/gui-smoke.mjs` へ追加して実行する（R-5）。

## 波及ログ

| # | 発見時点 | 内容 | 対応 | 状態 |
| --- | --- | --- | --- | --- |
| R-1 | `npm run lint` | 入力途中の文字列を store に追従させる `useEffect` が `react-hooks/set-state-in-effect` で error。同 rule は effect 内の同期 setState を禁止する | effect を廃止し、reset ボタンの onClick で store と表示テキストを同時に戻す方式へ変更（他の外部更新経路は無い） | done |
| R-2 | `npm run test:mutation:status` | 判定は STALE（変更 6 ファイル）。`test:mutation -- --plan` は未 commit かつ `merge-base(HEAD, origin/develop-0.4.0) == HEAD` のため fail-closed で停止 | 未 commit のままでは差分 2 pass を回せない。commit 後に `npm run test:mutation` を実行する（PR 作成前の最終コミット前の手順どおり） | done |
| R-3 | GUI 評価 | `scripts/wsl-gui-e2e.sh --workflow` の既存シナリオに [詳細設定] の操作が無い | R-5 で解消（シナリオ追加 + `--workflow` 完走） | done |
| R-4 | 横断 grep | `docs/quickstart.md` の症状表、`docs/tuning-guide.md` のパラメータ表（範囲の旧表記 `0 以上` は CLI の `> 0` 制約と不一致）、`docs/system-architecture.md` の実装 issue 参照が未更新だった | 3 ファイルを同期（quickstart の 2 行に GUI 導線、tuning-guide の範囲を `0 より大きい値` に修正して GUI 欄を追加、system-architecture に #1255 / #1256 を追記） | done |
| R-5 | GUI E2E（gui-eval Step 1.2） | 既存 workflow に詳細設定パネルの操作が無かったため、`scripts/e2e/gui-smoke.mjs` の `runWorkflow()` に詳細設定 open → 2 入力へ値設定 → reset → 既定値確認のステップと `01b-detection-params.png` を追加した | `env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp` を完走（detect / export / minimap / clips すべて OK）、`wsl-gui-cleanup.sh --apply` で一時領域を削除 | done |
| R-6 | mutation 差分 2 pass | survivor 13 件（help 文言・reset ラベル・下限 0/1 の境界・空入力 blur）をテスト追加で全て kill。worktree に `.mutator` の full-run キャッシュが無く初回 full run（約 1 時間超）へ入ったため、常設リポジトリの有効な full-run キャッシュを再利用して差分 2 pass を完走した | `npm run test:mutation` → 変更コード 100% / 台帳更新、`npm run test:mutation:status` → `FRESH — 変更なし`（`gui/mutation-baseline.json` 更新） | done |
| R-7 | 俯瞰レビュー再確認 (F5 / F6 / F7) | `docs/tuning-guide.md` の対処本文（1.5 秒上限と矛盾する「上げる」指示）、HelpTip の冒頭文、`REFINED_MIN_BLACKOUT_CAP` と Python `_REFINED_MIN_BLACKOUT` のドリフト検知が未対応だった | tuning-guide の対処を実挙動（1.5 秒上限、既定維持）に合わせ、CHANGELOG の表現も修正。HelpTip 冒頭文を実効上限入りに変更し、GUI テストから `detector.py` の定数を読んで一致を pin | done |
| R-8 | 俯瞰レビュー最終確認 (F8) | 計画書の検証結果が最終 HEAD の件数（75 files / 1844 tests、`DetectionParamsPanel.test.tsx` 46 tests）とずれており、波及ログの R-7 が R-6 の上にあった | 件数を最終実測値へ更新し、波及ログの行順を R-1〜R-8 に揃えた | done |
| R-9 | PR conflict (base `e891874`) | `gui/mutation-baseline.json` が base 側（#1265 / #1264 の台帳更新）と conflict | base 側の台帳を採用して merge し、merge 後に `npm run test:mutation` の差分 2 pass を再実行して台帳を更新（commit `a92c139`）。`test:mutation:status` = FRESH、`npm test` = 75 files / 1867 tests passed | done |
| R-10 | 取りこぼし横断 grep (新 impact-converge Step 5 条件 4) | `docs/ui-interaction-spec.md` §4.1 の `--min-blackout-duration` 行の補足が「tuning-guide…の対処」のまま残り、実効上限 1.5 秒の記述と不一致 | 同表記を「実効上限は 1.5 秒（tuning-guide の該当節を参照）」へ修正し、`git grep --untracked` で旧表記 0 件を確認 | done |
| R-11 | 実動画・オプション使用の E2E 不足 | 初回 E2E は 4.5 / 60 を入れて reset 後に既定値で detect しており、追加オプションが CLI に届くこと・境界値/異常値入力を実バイナリで検証していなかった | `scripts/e2e/prepare_workflow.py` の cache を 0.5 / 60 で seed し、`gui-smoke.mjs` で reset・境界値 (0 / 1)・異常値 (負値 / 0 / 空文字の blur 復帰) を操作して 0.5 / 60 のまま detect し、metadata.detection_params の値を assert。合成動画 workflow と実録画 `obs-20260116_1.mp4` の 60 秒クリップ (`--fixture`) の両方で完走 | done |

## 検証結果 (実測)

| チェック | 結果 |
| --- | --- |
| `cd gui && npm run lint` | 0 errors |
| `cd gui && npm run typecheck` | 0 errors |
| `cd gui && npm test` | 75 files / 1867 tests passed（`DetectionParamsPanel.test.tsx` 46 tests。base `e891874` 取り込み後の再計測） |
| `cd gui && npm run build` | 成功（chunk size 警告のみ） |
| `cd gui/src-tauri && cargo test --lib --no-default-features` | 309 passed / 0 failed |
| `bash scripts/check-markdownlint.sh` | 0 errors |
| `scripts/check_declarations.py` / `check_changelog_style.py` / `check_doc_code_refs.py` | すべて OK |
| GUI mutation testing | 差分 2 pass 完走、`npm run test:mutation:status` = FRESH — 変更なし（変更コード 100%、R-6） |
| GUI E2E (`wsl-gui-e2e.sh --workflow`) | OK（詳細設定の操作を追加、R-5）。`wsl-gui-cleanup.sh --apply` 実行済み |
| GUI E2E (オプション実使用 + 境界/異常値、R-11) | 合成動画: 境界 0 / 1 受理、負値 / 0 / 空文字の blur 復帰、reset で 3 / 300、0.5 / 60 で detect して metadata.detection_params = 0.5 / 60、export / minimap / clips も OK。実録画クリップ (`--fixture` `/mnt/e/.../test-data/obs-20260116_1.mp4` の 0-60s 抜粋): 同じ流れで detect 1 match / export h264 1920x1080 60.01s / minimap h264 160x90 / clips 成功 2 失敗 0 → OK。一時ファイルと /tmp クリップは削除済み |
| スクショ鮮度 (`check_screenshot_freshness.py`) | 描画変更なし（README 撮影画面に詳細設定パネルは非表示）のため画像は revert のまま `--update` で digest 再 baseline（R-6 とは別項目、PR 本文へ記録） |
| 取りこぼし横断 grep | `git grep --untracked -nE '<検索語>' -- . ':!docs/superpowers/**' ':!docs/archive/**' ':!docs/audits/**' ':!CHANGELOG.md'` を実行（検索語: `minBlackoutDuration` / `minMatchDuration` / `REFINED_MIN_BLACKOUT` / `min-blackout-duration` / `min-match-duration` / `最小暗転時間` / `最小試合時間` / 旧表記「公開決定」「追加予定」「0.4.1 で公開」）。未更新の残存 0 件（「非公開: 未対応」のヒットは他オプションの正当な記載のみ） |
