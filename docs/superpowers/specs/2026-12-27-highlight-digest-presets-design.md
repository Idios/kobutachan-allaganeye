# L7: ハイライトのダイジェスト結合・出力プリセット設計

- **日付**: 2026-12-27
- **状態**: Design（Idios 判断 A1〜A4 確定済み、PR 5-2a 承認待ち）
- **対象**: `v0.5.0` #1228（PR 5-2）
- **前提**:
  - [`2026-12-12-l7-scored-highlight-selection-design.md`](2026-12-12-l7-scored-highlight-selection-design.md)（`clips --rank` / `--top` / `--window`）
  - [#1228 Phase 1B コメント](https://github.com/Idios/kobutachan-allaganeye/issues/1228#issuecomment-7880787527)（MoviePy 不採用・FFmpeg 一本化）
- **関連 issue**: #1228（本設計の対象）/ #1279（`v0.5.0` リリース親）/ #135（L7 基盤）

## 1. 決定事項一覧（A1〜A4）

| # | 論点 | 決定内容 |
| --- | --- | --- |
| A1 | 出力プリセット | 横長 5 種（`copy` / `h264` / `youtube` / `x` / `discord`）に加えて、縦長 9:16（`shorts`: 上下ぼかし背景レターボックス）を含む計 6 種を提供する |
| A2 | ダイジェスト結合順 | 既定は時系列順（`chronological`: 元録画の発生順）とし、`--digest-order score` でスコア降順に切り替えられる |
| A3 | CLI 表面と個別クリップ | 既存の `allaganeye clips` に `--digest`（既定はダイジェスト 1 本のみ出力し、`--keep-clips` で個別クリップも残す）・`--digest-name`・`--digest-order`・`--preset` を追加する（新サブコマンドは作らない） |
| A4 | GUI（`ClipsScreen`） | 既存の「形式」欄を「出力プリセット」へ統合して矛盾設定を防ぎ、一括操作行に「ダイジェスト並び順」切替と「ダイジェスト 1 本にまとめる」ボタンを追加する |

## 2. 出力プリセット仕様

新設する出力プリセット定義モジュール（予定配置: `crates/allaganeye-core/src/export/preset.rs`）で、6 種のプリセットを enum と純関数で一元管理する。

### 2.1 プリセット定義表

| `--preset` | GUI 表示名 | コーデック種別 | 解像度・fps 規則 | 映像フィルタ・音声・コンテナ |
| --- | --- | --- | --- | --- |
| `copy` | 無劣化 (copy) | `copy` | 元動画のまま | `-c copy`（再エンコードなし）。Stage 2 のみ `-movflags +faststart` |
| `h264` | 高画質 H.264（元解像度） | `h264` | 元動画のまま | 既存の `H264Encoder::quality_args()`、`-c:a copy`。Stage 2 のみ `-movflags +faststart` |
| `youtube` | YouTube（1080p 60fps） | `h264` | 最大 1920x1080（アスペクト比維持・拡大なし、`force_divisible_by=2`）、上限 60fps | `format=yuv420p`、`aac -b:a 192k -ar 48000 -ac 2`、最終公開出力に `-movflags +faststart` |
| `x` | X / SNS（720p 60fps） | `h264` | 最大 1280x720（アスペクト比維持・拡大なし、`force_divisible_by=2`）、上限 60fps | `format=yuv420p`、`aac -b:a 128k -ar 48000 -ac 2`、最終公開出力に `-movflags +faststart` |
| `discord` | Discord 軽量（720p 30fps） | `h264` | 最大 1280x720（アスペクト比維持・拡大なし、`force_divisible_by=2`）、上限 30fps | `format=yuv420p`、`aac -b:a 96k -ar 48000 -ac 2`、最終公開出力に `-movflags +faststart` |
| `shorts` | YouTube Shorts（縦長 9:16） | `h264` | 1080x1920 固定（上下ぼかし背景レターボックス）、上限 60fps | 下記フィルタグラフ、`format=yuv420p`、`aac -b:a 192k -ar 48000 -ac 2`、最終公開出力に `-movflags +faststart` |

- `youtube` / `x` / `discord` のスケールフィルタには `scale='min(<maxW>,iw)':'min(<maxH>,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[,fps=<cap>],format=yuv420p` を使う。
- `shorts` は CPU での `gblur` 計算負荷を抑えるため、背景ブランチを 270x480 へ縮小してぼかしてから 1080x1920 へ戻す（WSL2 FFmpeg 6.1.1 で動作確認済み）。

```text
split[bg][fg];
[bg]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=sigma=6,scale=1080:1920,setsar=1[b];
[fg]scale=1080:1920:force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[f];
[b][f]overlay=(W-w)/2:(H-h)/2[,fps=60],format=yuv420p
```

- `discord` プリセットは無料枠 10 MB へ収めやすい目安（約 30 秒）を GUI 注記で案内する。2-pass による厳密なファイルサイズ強制は非ゴールとする。

### 2.2 エンコーダ別引数表（`(preset, encoder)`）

| `--preset` | `libx264` | `h264_nvenc` | `h264_qsv` | `h264_amf` |
| --- | --- | --- | --- | --- |
| `h264` | `-crf 18 -preset medium` | `-rc vbr -cq 19 -preset p5` | `-global_quality 20 -look_ahead 1 -preset medium` | `-quality quality -rc cqp -qp_i 19 -qp_p 21` |
| `youtube` | `-crf 18 -preset medium -maxrate 15M -bufsize 30M` | `-rc vbr -cq 19 -preset p5 -b:v 0 -maxrate 15M -bufsize 30M` | `-global_quality 20 -look_ahead 1 -preset medium -bitrate_limit 1 -maxrate 15M -bufsize 30M` | `-quality quality -rc vbr_peak -b:v 12M -maxrate 15M -bufsize 30M` |
| `x` | `-crf 21 -preset medium -maxrate 5M -bufsize 10M` | `-rc vbr -cq 22 -preset p5 -b:v 0 -maxrate 5M -bufsize 10M` | `-global_quality 23 -look_ahead 1 -preset medium -bitrate_limit 1 -maxrate 5M -bufsize 10M` | `-quality quality -rc vbr_peak -b:v 4M -maxrate 5M -bufsize 10M` |
| `discord` | `-crf 25 -preset medium -maxrate 2500k -bufsize 5000k` | `-rc vbr -cq 26 -preset p5 -b:v 0 -maxrate 2500k -bufsize 5000k` | `-global_quality 26 -look_ahead 1 -preset medium -bitrate_limit 1 -maxrate 2500k -bufsize 5000k` | `-quality quality -rc vbr_peak -b:v 2M -maxrate 2500k -bufsize 5000k` |
| `shorts` | `-crf 19 -preset medium -maxrate 12M -bufsize 24M` | `-rc vbr -cq 20 -preset p5 -b:v 0 -maxrate 12M -bufsize 24M` | `-global_quality 21 -look_ahead 1 -preset medium -bitrate_limit 1 -maxrate 12M -bufsize 24M` | `-quality quality -rc vbr_peak -b:v 10M -maxrate 12M -bufsize 24M` |

- `h264_qsv` の `-global_quality`（ICQ モード）と `-bitrate_limit 1` + `-maxrate` / `-bufsize` の組み合わせによるビットレート上限動作は、PR 5-2b の単体検証および Phase 6 の `M11` で確認する（上限が効かない場合は VBR モードへ切り替える）。
- `--keep-clips` が無効な場合の Stage 1 一時セグメントでは `-movflags +faststart` を省略し、削除前の不要な `moov` 再配置を避ける。`+faststart` は最終公開ファイル（個別クリップまたは Stage 2 結合出力）にのみ付与する。

### 2.3 FPS 上限・音声・フォールバック規則

- **FPS 上限規則**: `metadata.source_fps` が正の有限値かつ `<= cap_fps` の場合、および `source_fps` 不明かつ `cap_fps == 60` の場合は `fps=` フィルタを省いてフレーム重複を防ぐ。`source_fps > cap_fps` の場合、または `source_fps` 不明かつ `cap_fps == 30` の場合は `fps=<cap_fps>` を付与する。
- **音声なし動画**: 入力に音声ストリームが存在しない場合、`-c:a aac -b:a ... -ar 48000 -ac 2` はエラーにならず無視され、映像のみが出力される（WSL2 FFmpeg 6.1.1 で確認済み）。
- **エンコーダフォールバックとの整合**: 映像フィルタが付与されるプリセット（`youtube` / `x` / `discord` / `shorts`）では、既存の `decode_hwaccel_args(encoder, filtered = true)`（NVENC では `-hwaccel cuda` 単独）をそのまま使用し、失敗時はソフトウェアデコード、`libx264` の順へ 3-tier フォールバックする。
- **BtbN LGPL 環境の注意**: 配布版の LGPL FFmpeg では `libx264` が利用できないため、ハードウェアエンコーダ初期化失敗時は既存仕様と同じエラー種別で通知される。

## 3. 2 段ダイジェスト結合アーキテクチャ

ダイジェスト結合処理は新設モジュール（予定配置: `crates/allaganeye-core/src/export/digest.rs`）に実装し、Stage 1 と Stage 2 の 2 段階で実行する。

```mermaid
flowchart LR
    Plan["ClipPlan (発生順 / スコア順)"] --> S1["Stage 1: 専用内部セグメント経路 (並列エンコード・単一エンコーダ保証)"]
    S1 -->|"全件成功・同一 encoder_used"| List["一時 concat リスト作成 (.allaganeye-part.digest-list.*.part.txt)"]
    List --> S2["Stage 2: ffmpeg -f concat -safe 0 -c copy -movflags +faststart"]
    S2 --> Replace["publish_output (fs::rename) で最終 digest へ公開"]
    S2 --> Cleanup["一時ファイル即時削除 (Drop 保証)"]
    S1 -->|"1 件でも失敗 / 中断 / エンコーダ混在"| Cleanup
```

### 3.1 単一 FFmpeg `filter_complex` を採用しない理由

4〜7 時間の長尺録画に対して複数の `-i` 入力を同時に開くと、NVDEC 同時デコード枠の枯渇やメモリ増大が起きる。2 段構成にすると、既存の並列プール、NVENC スロット制限、3-tier フォールバック、進捗配信、および #1230 で導入した一時ファイル即時削除機構をそのまま共有できる。

### 3.2 Stage 1: セグメント生成と単一エンコーダ不変条件

- **既存 `pool.rs` との境界**: 既存の `export_matches_with_hooks` はユーザー向け preflight（`render_and_sandbox`）で `is_reserved_partial_filename` を exit 5 で拒否し、無条件で `ProgressEvent::result` を送信し、`run_export_attempt_with_partial` へ渡したパスを二重に `.allaganeye-part.` で包む。そのため `--keep-clips` 無効時の Stage 1 では、以下の専用内部経路を `pool.rs` / `ffmpeg_runner.rs` へ追加する。
  - 呼び出し元（`digest.rs`）が生成した `.allaganeye-part.seg<NNN>.<12hex>.part.mp4` を直接書き出し先として受け入れ、二重ラップと `publish_output` リネームを行わない。
  - ユーザー向け `--name-pattern` 検査の予約名拒否を内部一時パスに限り適用しない（`resolve_output_paths` の層 1 拒否自体は緩和しない）。
  - 起動直前に `{"type":"partial","match_index":N,"path":"..."}` を 1 回だけ送信し、`result` 行は送信しない（削除される一時パスが GUI の `output_paths` へ混入するのを防ぐ）。
- **失敗時の早期停止**: Stage 1 で 1 件目のクリップが失敗したら共有 `cancel_flag` を立て、廃棄予定の残余セグメントのエンコードを停止してから Stage 2 を実行せずに一時ファイルをすべて削除し、exit 1（中断要求由来は exit 130）を返す。
- **単一エンコーダ不変条件**: 複数スロット並列実行時（例: RTX 5090 の 3 スロット）に一部ワーカーだけ `libx264` へフォールバックすると、SPS / PPS・profile・B フレーム遅延・VUI メタデータがセグメント間で食い違い、Stage 2 の `concat -c copy` 後に再生破綻や停止が起きる。そのため Stage 1 完了時点で全セグメントの `encoder_used` を照合し、混在を検知した場合は残りのセグメントを同一フォールバックエンコーダ（`libx264`）で再エンコードして揃える。`libx264` が利用不能な環境では Stage 2 を実行せず、エラーを返して一時ファイルを削除する。
- **並び替え規則（`--digest-order`）**:
  - `--digest-order` は Stage 2 の結合順のみを変え、`--rank` / `--top` 併用時の `clip.index` や `--keep-clips` のファイル番号は振り直さない。
  - `chronological`（既定）: `match_index` 昇順 → `start` 昇順 → `end` 昇順。
  - `score`: `--rank` / `--top` 指定時はスコア順の計画順を保ち、未指定時は `plan_clips` の近接束ね結果を保ったまま `selection.rs` と同じキー（`-score` → `match_index` → `start` → `end` → `index`）で並べる。
- **`copy` プリセット時の注記**: キーフレーム境界が異なる複数区間を結合する場合、結合境界に最大約 2 秒のタイムスタンプ飛びやずれが生じる可能性があるため、厳密な結合を求める場合は `h264` 以上の再エンコードプリセットを選ぶよう CLI ヘルプ・GUI 注記で案内する。

### 3.3 Stage 2: concat demuxer 無劣化結合

- 出力フォルダ内に concat リスト `.allaganeye-part.digest-list.<12hex>.part.txt` を UTF-8（BOM なし）で書き出す。
- 各 `file` 行には同フォルダ基準の相対ファイル名だけを記し、パス区切りを `/` へ正規化し、`'` を `'\''` へエスケープする。`--keep-clips` 時の個別クリップ名や出力パスに `\r` / `\n` が含まれる場合は、リスト作成前（Stage 1 開始前）に exit 5 で拒否する。
- 一時リストのファイル名が `.` で始まるため FFmpeg の `-safe 1` では拒否される。相対パスのみ記載したうえで `-safe 0` を指定する。
- Windows 長パス対策として、Stage 2 の `Command` は `current_dir(output_dir)` を設定して `-i <list_filename>` と `<partial_digest_filename>` を相対名で渡す（`\\?\` 接頭辞による FFmpeg concat パーサ失敗を回避する）。
- 起動する FFmpeg 引数は `ffmpeg -hide_banner -loglevel info -progress pipe:2 -y -f concat -safe 0 -i <list_filename> -c copy -movflags +faststart <partial_digest_filename>` とする。
- `<partial_digest_filename>` は `.allaganeye-part.<stem>.<12hex>.part.mp4` とし、成功時のみ `publish_output`（`fs::rename`）で最終名へ置き換える。
- Stage 2 の `-progress pipe:2` 出力は `parse_ffmpeg_progress_line` が返す `"encoding" | "done"` をそのまま出さず、全セグメントの合計尺を分母として `"stage": "concat"`（0%〜100%）へ変換して送信する。
- **クリーンアップと送信順序**: 成功時は `result` 行を送信する**前に** RAII `Drop` ガードまたは明示処理で一時 concat リスト・一時セグメントを削除する（`clear_tracked_partial` 契約との整合）。`--keep-clips` 有効時の公開済み個別クリップは削除しない。
- **1 時間超残骸の自動掃除**: 既存の `cleanup_stale_partials_at` は対象出力の拡張子（`.part.mp4`）のみを掃除し、`.part.txt` を対象外にする。そのため `digest.rs` 側で `.part.txt` 用の掃除呼び出しを明示的に実行するか、`cleanup_stale_partials_at` を `.part.txt` 対応へ拡張する。

## 4. CLI 仕様・排他規則・Wire Protocol

### 4.1 新設オプション（`allaganeye clips`）

| オプション | 既定値 | 説明 |
| --- | --- | --- |
| `--preset NAME` | （未指定） | 出力プリセット（`copy` / `h264` / `youtube` / `x` / `discord` / `shorts`）。未指定時は既存 `--codec` の既定値（`copy`）に従う |
| `--digest` | `false` | 計画されたクリップを 1 本のダイジェスト MP4 へ結合する |
| `--digest-name FILE` | `digest.mp4` | ダイジェスト出力ファイル名。トークン `{date}`（UTC `YYYY-MM-DD`）/ `{preset}`（`--preset` 未指定時は採用した `--codec` 名）を展開でき、未知トークンはそのまま残す（`--digest` 必須） |
| `--digest-order ORDER` | `chronological` | 結合順（`chronological` / `score`）。`--digest` 必須 |
| `--keep-clips` | `false` | `--digest` 実行時も個別クリップを削除せず残す（`--digest` 必須） |

### 4.2 整合・排他規則（fail-closed exit 5）

すべての検査はディレクトリ作成および FFmpeg 起動より前に実行し、既存の `--codec` / `--progress-format` と同じく `clap` の `ValueEnum` ではなく `Option<String>` / `String` + 手動 `config_validation`（exit 5 + `--json` 時の `{"type":"error","message":"..."}`）で検証する。

- `ClipsArgs.codec` を `Option<String>` へ変更し、`--codec` と `--preset` の双方が未指定の場合のみ既定値 `"copy"` を採用する。
- `--codec` 未指定かつ `--preset` 指定時は、プリセットに対応するコーデック（`copy` → `copy`、他 5 種 → `h264`）を採用する。
- 明示的な `--codec copy` と非 `copy` の `--preset` の併用、および明示的な `--codec h264` と `--preset copy` の併用は exit 5 で拒否する。
- `--digest` を付けずに `--digest-name` / `--digest-order` / `--keep-clips` を指定した場合は exit 5 で拒否する。
- 未知の `--preset` / `--digest-order` 値は exit 5 で拒否する。
- `--digest` と `--event-index` は併用できる（複数の `--event-index` を指定した場面だけを結合できる）。計画結果が 0 件の場合は空ファイルを作らず注記を出して exit 0 で終了する。
- `--digest-name` は既存の `resolve_output_paths` と同じ層 1 サンドボックス規則（出力ディレクトリ外への脱出、元動画上書き、Windows 不正名、`.`/`..` 以外のドット・空白のみの要素、末尾ドット・空白、予約デバイス名、`.allaganeye-part.*` 予約名、`\r` / `\n` 制御文字、および `--keep-clips` 時の個別クリップ出力名との衝突）を検査し、違反は exit 5 で拒否する。
- `--overwrite` が未指定で、ダイジェスト出力先（または `--keep-clips` 時の個別クリップ出力先）が既に存在する場合は、Stage 1 開始前に exit 5 で拒否する。エラー文言は既存 `cli_exit_error` と `ALREADY_EXISTS_MARKER` の契約に合わせ、厳密に `"<N> clip output(s) already exist (e.g. <path>); pass --overwrite to replace"` の形式で出力する。
- `--overwrite` が指定されている場合も、Stage 1 開始前に `assert_output_replaceable(&digest_path)` を実行し、読み取り専用・ディレクトリ・ロック済みファイルを早期検出する（層 2 / 層 3 の元動画・個別クリップとの OS file identity 衝突検査もダイジェスト出力先へ適用する）。

### 4.3 `--json` Wire Protocol と人間向け出力

- **一時ファイル通知**: Stage 1 の一時セグメント（`--keep-clips` なし時）、Stage 2 の一時 concat リスト、および `<partial_digest>` は、作成・起動直前に `{"type":"partial","match_index":N,"path":"..."}` を送信する（Stage 2 の一時ファイルは `match_index: 0`）。すべてのファイル名が `is_reserved_partial_filename` に一致するため、キャンセルされると `process_tracker` により即時削除される。
- **Stage 1 出力**: 既存の `progress`（`match_index: 1..=N`, `stage: "encoding" | "done"`）・`fallback`・`error` を送信する。`--keep-clips` が無効のときは、一時セグメントに対して `result` 行を送信しない。
- **Stage 2 出力**:
  - 進捗: `{"type":"progress","match_index":0,"percent":P,"stage":"concat"}`（0.0〜100.0）
  - 成功時: `{"type":"result","match_index":0,"output_path":"<digest>","duration_ms":N,"encoder_used":"concat_copy"}`
  - 失敗時: `{"type":"error","match_index":0,"error_kind":"...","error_message":"...","error_hint":null|"..."}`
- **最終行 `summary` と終了コード**:
  - `--keep-clips` なし: 全成功で `success: 1, failure: 0`（exit 0）。Stage 1 または Stage 2 失敗で `success: 0, failure: 1`（exit 1、中断時 exit 130）。
  - `--keep-clips` あり: Stage 1 で個別クリップ N 本が成功し Stage 2 が失敗した場合は、`success: N, failure: 1`（exit 1、中断時 exit 130）を返す。全成功時は `success: N + 1, failure: 0`（exit 0）とする。
- **人間向け出力（非 `--json`）**: Stage 2 の完了・失敗行は `match_index: 0` を `[OK] digest <duration> -> <path> (<preset>)` / `[FAIL] digest -> <path>: <reason>` として整形し、`[OK] clip 000` のような誤表示を避ける。

## 5. Tauri / GUI（`ClipsScreen`）設計

### 5.1 Tauri コマンド・エラー変換拡張

`gui/src-tauri/src/cli_runner/clips.rs` の `StartClipsRequest`（`tauri-specta` 生成対象）へ以下の任意フィールドを追加し、`build_clips_argv` で非 `None` / `true` の項目のみ CLI 引数へ渡す。

- `preset: Option<String>`（`--preset`）
- `digest: Option<bool>`（`--digest`）
- `digest_order: Option<String>`（`--digest-order`）
- `digest_name: Option<String>`（`--digest-name`）
- `keep_clips: Option<bool>`（`--keep-clips`）

`gui/src-tauri/src/cli_runner/mod.rs` の `name_pattern_error` は `"--digest-name"` 由来のサンドボックスエラーも日本語の `validation.path_invalid` へ変換する。`gui/src-tauri/src/process_tracker.rs` の `TrackedPartials`（`HashMap<u32, HashSet<TrackedPartial>>`）は、Stage 2 の `match_index: 0` に一時リストと `<partial_digest>` の 2 件が同時に登録されても `drain_tracked_partials` → `cleanup_tracked_partials` 経由で双方を削除する。

### 5.2 `ClipsScreen` UI 変更

- 既存の「形式」`<select>` を「出力プリセット」`<select>`（6 択、既定 `copy`）へ統合する。`ExportScreen` と共有している `CODEC_HELP` は変更せず、`ClipsScreen` 専用の `PRESET_HELP` を新設する。`preset` を送るときは `codec` を省略する。
- プリセットに応じた注記を切り替えて表示する。
  - `copy`: 既存のキーフレーム丸め・結合境界ズレに関する注記。
  - `discord`: 無料枠 10 MB の目安（約 30 秒）に関する注記。
  - `shorts`: 縦長 9:16（上下ぼかし背景レターボックス）で出力する旨の注記。
- 既存の `bulkRow` を `{hasHighlights && (...)}` の外へ出し、以下を配置する。
  - 「ダイジェスト並び順」`<select>`（`発生順` / `スコア順`、既定 `発生順`、`hasHighlights` 時のみ表示し、既存の「並び順」`clips-sort` とラベル・HelpTip で明確に区別する）。
  - **`[⬦ ダイジェスト 1 本にまとめる]`** ボタン（`topCount` 入力時は上位 N 件、空欄時は対象全件を結合する。`highlights[]` が無い録画でも `candidates.length > 0` なら結合できる。`topError !== null` または `visibleCandidates.length === 0` のときは無効化し、不正な `topText` のまま全件結合されるのを防ぐ）。
  - 「個別クリップも残す」チェックボックス（`--keep-clips`、既定オフ）。
- 各行の `[⬦ 切り抜く]` ボタンは選択中のプリセットを `preset` として渡し、`digest` は付けない。
- 実行中の進捗表示では `progress.stage === 'concat'`（`match_index === 0`）を「ダイジェスト結合中…」として表示する。
- `formatClipFailureLine`（`gui/src/utils/clipsHelpers.ts`）で `matchIndex === 0` を「ダイジェスト」ラベルへ変換し、`クリップ 0:` の表示を防ぐ。
- `LastAction` に `'digest'` variant（`preset` / `digestOrder` / `keepClips` / `top` / `params`）を追加し、既存ファイル衝突（exit 5）時は `[上書きして切り抜く]` で同じ要求を再実行できる。
- `clips-cancelled` の中断案内文に `.allaganeye-part.*.part.txt`（一時リスト）も残骸掃除対象として追記する。

## 6. 破壊的書き込み境界監査

| 外部入力境界 | リスク | 防御策 |
| --- | --- | --- |
| `--digest-name` / `StartClipsRequest.digestName` | パストラバーサル、元動画上書き、Windows 不正名、個別クリップとの衝突、予約一時ファイル名偽装、`\r`/`\n` 注入 | `resolve_output_paths` と同一の層 1 サンドボックス検証（exit 5）に加え、`assert_output_replaceable`・`\r`/`\n` 拒否・層 2 の hardlink / OS file identity ガード・層 3 の post-write identity 確認を適用する |
| CLI stdout `WireEvent::Partial.path` | 任意ファイル削除、シンボリックリンク経由削除、TOCTOU | 既存の `register_tracked_partial` / `resolve_strictly_inside` / `is_reserved_partial_filename` / `symlink_metadata().is_file()` 毎試行再検査で許可ディレクトリ配下の一時ファイルのみ削除する |
| concat リスト記載のファイル名 | 単一引用符注入、制御文字注入、Windows 長パス / `\\?\` パーサ失敗 | 出力ディレクトリ基準の相対ファイル名のみ記載し、区切りを `/` へ正規化して `'` を `'\''` へエスケープする。Stage 2 は `current_dir(output_dir)` + 相対 `-i` で起動する |
| 一時セグメント・リスト残置 | ディスク圧迫、失敗時の破損ファイル公開 | `Drop` ガードによる即時削除、キャンセル時の `process_tracker` 即時削除、次回書き出し時の 1 時間超残骸自動掃除（`.part.mp4` および `.part.txt`）の 3 段で後始末する。最終出力は `publish_output` 成功時のみ公開する |

## 7. サブ PR 分割・検証・受け入れ条件

### 7.1 サブ PR 分割

| PR | 対象範囲 | 主な検証 |
| --- | --- | --- |
| PR 5-2a（本 PR） | 本設計 spec、`docs/superpowers/plans/2026-12-20-v050-release-plan.md`、`docs/spec-index.md` | markdownlint、doc 参照ガード、俯瞰レビュー |
| PR 5-2b | Rust コア（プリセット定義・2 段ダイジェスト結合・Stage 1 内部一時パス・単一エンコーダ再エンコード / 失敗・`.part.txt` 掃除）・CLI（`cli.rs` `codec: Option<String>` / `commands/clips.rs`）・単体 / FFmpeg 統合テスト・`docs/cli-spec.md` / `docs/output-spec.md` 同期 | `cargo clippy`、`cargo nextest`（全 6 プリセット合成 MP4 の `ffprobe` 検証・排他 exit 5・長パス・`\r`/`\n`・`'` 入り名前・単一エンコーダ混在ガード・中断掃除・音声なし動画）、`check-declarations.mjs` |
| PR 5-2c | Tauri `start_clips` / `name_pattern_error` 拡張・`tauri-bindings.generated.ts`・GUI `ClipsScreen` / `clipsStore` / `clipsHelpers` / `PRESET_HELP`・`docs/ui-interaction-spec.md`（CLI オプションと GUI 到達性の対応表含む）・`docs/tauri-commands.md`・`docs/a11y-policy.md`・`docs/l2-e2e-checklist.md`・`scripts/e2e/gui-smoke.mjs` 拡張・mutation 台帳 `FRESH`・`image/08-clips.png` 再撮影 | `npm run lint` / `typecheck` / `test` / `build` / `test:mutation`、`cargo nextest --lib --no-default-features -p allaganeye-gui`、`scripts/wsl-gui-e2e.sh --workflow` |

### 7.2 受け入れ条件（#1228 完了条件）

- [ ] 全 6 プリセット（`copy` / `h264` / `youtube` / `x` / `discord` / `shorts`）のエンコーダ別引数生成と合成動画エンコード結果（解像度・fps 上限・`yuv420p`・音声あり/なし・最終公開出力の `+faststart`）がテストで固定されている。
- [ ] `clips --digest` が 2 段構成で 1 本の MP4 を生成し、既定で一時セグメント・リストを残さない（`--keep-clips` 時は個別クリップを残し、`.part.txt` の 1 時間超残骸も自動掃除される）。
- [ ] `--digest-order chronological|score` の結合順が一致し、`clip.index` を振り直さない。Stage 1 失敗・中断時に Stage 2 を実行せず一時ファイルが残らない。
- [ ] Stage 1 でエンコーダ混在が起きた場合に `concat -c copy` を実行せず、同一エンコーダへ揃えるかエラーで停止する。
- [ ] `--codec` と `--preset` の矛盾、`--digest` なしの付随フラグ、不正な `--digest-name`（`\r`/`\n`・脱出・予約名・衝突）、既存ファイル衝突（`clip output(s) already exist` 形式）および `--overwrite` 時のロック済みファイルがいずれも Stage 1 開始前に exit 5（ロック済みは exit 1）で拒否される。
- [ ] GUI `ClipsScreen` でプリセット 6 択・並び順切替・`topError` 時無効化・ダイジェスト結合・上書き再実行が動作し、`scripts/wsl-gui-e2e.sh --workflow` で実バイナリの結合出力と `ffprobe` が通過する。
- [ ] Phase 6 の `M11`（Windows 実機 RTX 5090）で、ダイジェスト結合および各プリセット（特に `shorts` / `discord` / `youtube` / `x`、および QSV 利用可能環境でのビットレート上限）の再生時にデコードエラー・無音・黒画面・顕著な音ズレ（AAC priming 累積含む）・尺の不一致がないことが確認される。

## 8. 非ゴール（次期以降）

- クロスフェードや暗転などのトランジション挿入
- スコアやテロップの映像焼き込み
- 2-pass エンコードによる厳密なファイルサイズ上限強制
- 中央クロップ版の縦長 9:16 プリセット
- `export`（試合丸ごと書き出し）へのプリセット横展開
- ユーザー定義のカスタム JSON プリセット編集
