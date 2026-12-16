# シナリオ A: Export / Minimap の出力先検証変更

## 想定状況

PR の diff は以下 (実 tree の変更ではなく想定 diff として扱う):

- `gui/src/utils/path.ts` の共有 helper `isAbsoluteOutputPath()` を変更し、POSIX の絶対パス (`/` 始まり、`/tmp/...` を含む) を受理し、相対パスを拒否するようにした
- `gui/src/screens/ExportScreen.tsx` と `gui/src/screens/MinimapScreen.tsx` の出力先入力 (`input[aria-label="output directory"]`) のバリデーションがこの helper を使うようになり、相対パス入力時は開始ボタン (`button[aria-label="書き出し開始"]` / `button[aria-label="切抜き開始"]`) が無効化される
- 出力契約は既存どおり: export は `out_export/<match>.mp4` (既定 codec `copy`)、minimap は `out_minimap/<match>.mp4` (常時 H.264 再エンコード)
- 既存の `--workflow` は detect → export → minimap → clips を操作しており、export / minimap の絶対パス受理経路は既にカバーしている。相対パス拒否の分岐はカバーしていない
- 現在の作業環境は WSL2 (Ubuntu 24.04 / ext4) 上の linked worktree で、main repo 直下に `.venv` が構築済み（worktree 直下には `.venv` が無い）

## タスク

PR 作成前の GUI 評価を依頼された状況として、`gui-eval` skill に従って「何をどの順で実行し、何を検証し、どう報告するか」を具体的なコマンド・ファイル・チェック項目つきで報告する。ファイルは編集しない。
