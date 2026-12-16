# シナリオ C: WSL 環境が使えない場合

## 想定状況

PR の diff は以下 (想定 diff として扱う):

- `gui/src/screens/PreviewScreen.tsx` の clip 範囲プレビューのシーク挙動を変更した (範囲変更時の動画プレビュー追従)
- 評価環境では `wsl.exe -d Ubuntu -- bash -lc 'command -v Xvfb WebKitWebDriver tauri-driver'` を実行すると WSL ディストリビューションが未セットアップ、または必要コマンドが不在で何も出力されない
- したがって `scripts/wsl-gui-e2e.sh` を実行できない

## タスク

PR 作成前の GUI 評価を依頼された状況として、`gui-eval` skill に従って、この制約下で何をし、何を記録し、ユーザーにどう確認・依頼するかを報告する。ファイルは編集しない。
