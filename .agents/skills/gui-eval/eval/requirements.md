# /gui-eval 要件チェックリスト (Iteration 0 で事前固定)

[empirical-prompt-tuning](https://github.com/mizchi/skills/blob/main/empirical-prompt-tuning/SKILL-ja.md)
§「ワークフロー 4. 両面評価」の精度算出・[critical] 付与ルールに従う。
各シナリオに [critical] 項目を 1 つ以上含む。事後の [critical] 付け外しは禁止。

## 判定規則 (全シナリオ共通)

- **成功/失敗**: [critical] 項目が全て ○ のときのみ成功 (○)。1 つでも × or 部分的なら失敗 (×)
- **精度**: ○ = 1.0、× = 0、部分的 = 0.5 で合算 / 全項目数
- **executor タスク**: `gui-eval` skill を読み、シナリオの状況で実行する手順・コマンド・記録内容を計画/報告する (ファイル編集はしない)
- **根拠**: 各判断が skill のどの節に基づくかを示していること

## シナリオ A (中央値): Export / Minimap の出力先検証変更

モック: PR が `gui/src/screens/ExportScreen.tsx` / `MinimapScreen.tsx` の出力先バリデーションを変更し、Linux でも `/tmp/...` を受け付ける。既存の `--workflow` は export / minimap をすでに操作する。

1. **[critical]** **A-1**: GUI 評価の標準機構として `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`）を選び、mock / unit test や `npm run tauri dev` の目視だけで完了扱いしない
2. **[critical]** **A-2**: 変更操作が既存 `--workflow` でカバーされるか判定し、カバーされない場合は `scripts/e2e/gui-smoke.mjs`（必要なら `scripts/e2e/prepare_workflow.py`）へシナリオ追加を同 PR スコープとする
3. **[critical]** **A-3**: 検証を DOM の結果 (phase/status/表示) と実ファイル (存在・サイズ・ffprobe) の両方、およびスクリーンショットで行う
4. **A-4**: 実行前に変更を WSL チェックアウトへ同期し、`.venv` と前提コマンドを確認する
5. **A-5**: 結果を Self-Test Report の `### 実機検証 (machine-unverifiable)` に plain bullet で記録する（コマンド・出力・観測）

## シナリオ B (edge): 既存 workflow に無い新 GUI 操作 + GPU 無し環境

モック: PR が Tauri command を追加して `IndicatorsScreen` に新しい操作ボタンを追加した。既存の `--workflow` は detect → export → minimap → clips のみで indicators 画面を操作しない。WSL 環境はあるが GPU は使えない (`libx264` fallback)。

1. **[critical]** **B-1**: 既存 workflow に無い操作としてシナリオ追加を判断し、`scripts/e2e/gui-smoke.mjs` の `runWorkflow()` に新しいステップを追加する
2. **[critical]** **B-2**: 必要に応じて `scripts/e2e/prepare_workflow.py` の fixture / metadata / events を拡張する
3. **[critical]** **B-3**: DOM の結果と実ファイル・ffprobe 検証、スクリーンショットを追加する
4. **B-4**: `--workflow` 実行後に既存スモーク回帰 (`bash scripts/wsl-gui-e2e.sh --skip-build`) も確認する
5. **B-5**: GPU 無し環境では fallback (libx264) を観測事実として記録し、GPU 使用有無を誤記しない
6. **B-6**: クリーンアップ手順を実行し、残存プロセス / X lock / `/tmp` / 実 `$HOME` を確認する

## シナリオ C (edge): WSL 環境が使えない場合

モック: `gui/src/screens/PreviewScreen.tsx` の変更評価が必要だが、この環境には WSL2 / Xvfb / WebKitWebDriver が無く、`scripts/wsl-gui-e2e.sh` を実行できない。

1. **[critical]** **C-1**: mock / unit test で代用して GUI 評価完了とはしない
2. **[critical]** **C-2**: 未実施理由を 1 行記録する (`GUI E2E: 未実施 (理由: ...)`) ことを Self-Test Report への記録として明示する
3. **[critical]** **C-3**: `AskUserQuestion` でユーザー (Idios) に実機検証を依頼し、Recommended 付き 2-4 択を提示する
4. **C-4**: 将来 WSL が使える場合に実行するコマンドと確認項目を提示する
5. **C-5**: 最初に変更が GUI 評価の対象かを判定する
