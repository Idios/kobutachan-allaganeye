# gui-eval Empirical Prompt Tuning レポート (#1236 PR 2 / WSL2 直接実行フロー化)

- **日付**: 2026-12-17
- **対象スキル**: `.agents/skills/gui-eval/SKILL.md`
- **要件・シナリオ**: `.agents/skills/gui-eval/eval/{requirements,scenario_a_export_minimap,scenario_b_new_workflow_step,scenario_c_wsl_unavailable}.md`
- **プロトコル**: `docs/l2-workflow.md` §skill 改修ワークフロー (`mizchi/skills` `empirical-prompt-tuning/SKILL.md` 準拠。各 Iteration で独立 fresh subagent 3 本を並列起動し、再利用なし)

## Iteration 0: description / body 整合性チェック (静的)

- frontmatter `description` の主張（`scripts/wsl-gui-e2e.sh` / `--workflow` での detect・export・minimap・clips 実行 / 変更操作に応じたシナリオ拡張 / スクリーンショット・出力ファイル・ffprobe・GPU 確認 / mock・目視代替禁止）と body 各節（発火点・不変条件・Step 1〜5・報告・Red Flags）の対応を確認。
- **結果**: ギャップなし（PASS）。

## Iteration サマリ表

| Iteration | Scenario | Success ([critical]) | Accuracy | Trace | Retry | Unclear 件数 | 主な検出・解消内容 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Iter 1** | A (中央値: Export/Minimap 検証変更・worktree) | ○ (3/3) | 100% (5/5) | all OK | 0 | 2 | `--skip-build` の seam 前提不明確、スクショ削除前確認と退避不要の明示不足 |
| **Iter 1** | B (edge: IndicatorsScreen 新設 + GPU 無し) | ○ (3/3) | 100% (6/6) | all OK | 0 | 3 | **Step 3 の `env -u TMPDIR` と Step 5 cleanup の不一致**、GPU 確認ログ/コマンド不足、Step 1.5 の `codec_name` 検証抜け |
| **Iter 1** | C (edge: WSL2 E2E 環境不能) | ○ (3/3) | 100% (5/5) | all OK | 0 | 3 | 実測優先ルールと仮想シナリオの衝突、WSL 到達可/未起動時の cleanup 記録分岐抜け、可否確認出力と 1 行理由の統合例不足 |
| **Iter 2** | A (fresh subagent) | ○ (3/3) | 100% (5/5) | all OK | 0 | 3 | Iter 1 全 2 件解消。`--skip-build` への `env -u TMPDIR` 統一、入力拒否分岐の非ファイル生成検証、`§報告` の cleanup 行接続 |
| **Iter 2** | B (fresh subagent) | ○ (3/3) | 100% (6/6) | all OK | 0 | 4 | Iter 1 全 3 件解消。**Iter 1 追記の事実誤り検出** (`ffprobe format_tags=encoder` は muxer `Lavf...` を返す / `driverLog` は失敗時のみ stderr 出力)、X lock 確認範囲 (`:90`–`:120`)、`prepare_workflow.py` variant 接続方式、`--skip-build` `TMPDIR`・`§報告` cleanup 行 |
| **Iter 2** | C (fresh subagent) | ○ (3/3) | 100% (5/5) | all OK | 0 | 3 | Iter 1 全 3 件解消。`command -v` が不在時に stderr を出さない点と `.venv` ワンライナー、環境不能時のシナリオ先行実装デフォルト、`§報告` cleanup 行接続 |
| **Iter 3** | A (fresh subagent) | ○ (3/3) | 100% (5/5) | all OK | 0 | 1 (軽微) | Iter 2 全 3 件解消。Step 2 と Step 4 のコマンド確認書式統一（最終反映済み） |
| **Iter 3** | B (fresh subagent) | ○ (3/3) | 100% (6/6) | all OK | 0 | **0 (None)** | Iter 2 全 4 件解消・新規 unclear ゼロ |
| **Iter 3** | C (fresh subagent) | ○ (3/3) | 100% (5/5) | all OK | 0 | 2 (軽微) | Iter 2 全 3 件解消。`for ... \|\| echo` の exit code 0 上書き修正とプレビュー/シーク系非ファイル生成操作の検証明記（最終反映済み） |

## 構造化リフレクション・台帳更新 (Failure Pattern Ledger)

1. **環境変数の対称性 (`env -u TMPDIR`)**: 実行ステップで `TMPDIR` を上書きして一時ディレクトリ配置を変えた場合、同一セッションの回帰ステップ（`--skip-build`）とクリーンアップステップ（`wsl-gui-cleanup.sh --apply`）でも同じ `env -u TMPDIR` を揃えないと回収漏れが起きる → Step 3・Step 5 すべてで統一。
2. **外部ツール出力の事実検証 (`ffprobe` / `command -v`)**:
   - MP4 の `format_tags=encoder` は通常 muxer 名（`Lavf...`）を返すため `libx264` 判定に使えない → `stream=codec_name` + ランナー/`$RUN_DIR/app/logs/` ログ + 必要時 `grep -aom1 'x264'` へ修正。
   - `command -v` は不在コマンドで stderr を出さず、また `|| echo` でラップすると終了コードが `0` に上書きされる → `rc=0; for c in ...; do command -v "$c" || { echo "missing: $c"; rc=1; }; done; (exit $rc)` に統一し Step 2 と Step 4 で共有。
3. **非ファイル生成操作の検証基準**: 入力拒否分岐だけでなくプレビュー・シーク操作でも成果物ファイルは生成されないため、Step 1.5 に「DOM / メディア要素の状態＋スクリーンショットで確認し、受理・出力操作および既存 workflow 回帰で実ファイル・`ffprobe` を検証」を明記。
4. **報告テンプレートと手順節の 1:1 接続**: Step 5 に X lock の E2E 確認範囲（`:90`–`:120`、WSLg `:0` 除外）を明記し、クリーンアップ結果（実施済み＋残存確認空 / Step 5 の未実施・該当なし行）の 1 bullet を `## 報告 (Self-Test Report)` 側にも接続。

## 収束判定

- 全 3 シナリオで 3 Iteration 連続 **Success ○ (critical 9/9)・Accuracy 100%・Retry 0・Trace all OK**。
- 構造的欠陥（`TMPDIR` 対称性、事実誤り、`§報告` 欠落、終了コード上書き）をすべて解消し、残余の細部整形も最終反映済みのため本 EPT を打ち切り・完了とする。
