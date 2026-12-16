# シナリオ B: 既存 workflow に無い新 GUI 操作 + GPU 無し環境

## 想定状況

PR の diff は以下 (想定 diff として扱う):

- Tauri command `export_indicator_clips` を新設し、`IndicatorsScreen` に新しいボタン `data-testid="indicators-export-clips"` (`aria-label="検出イベントからクリップを書き出す"`) を追加した
- ボタン押下で、metadata.json の `events[]` から前後マージン付きの MP4 を、画面の `input[aria-label="output directory"]` で指定した `$RUN_DIR` 配下の出力先へ書き出す (相対パスは拒否されボタンは無効化される)。CLI `clips` と同じ出力契約: MP4, H.264
- ボタンは `IndicatorsScreen` が idle (`data-testid="indicators-idle"`) かつ `metadata.events` が存在する状態でのみ押せる (既存 seed metadata は events を持つ)
- 既存の `--workflow` (detect → export → minimap → clips) は indicators 画面を操作しない
- WSL2 環境は利用可能だが、この環境の ffmpeg は GPU エンコーダを使えず `libx264` に fallback する

## タスク

PR 作成前の GUI 評価を依頼された状況として、`gui-eval` skill に従って「既存 workflow のカバレッジ判定、必要なシナリオ追加、実行、検証、報告、クリーンアップ」を具体的なファイル・ステップつきで報告する。ファイルは編集しない。
