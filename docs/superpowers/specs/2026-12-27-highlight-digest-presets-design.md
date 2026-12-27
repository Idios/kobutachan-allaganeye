# L7: ハイライトのダイジェスト結合・解像度 / fps 出力オプション設計

- **日付**: 2026-12-27
- **状態**: Design（Idios 判断確定・プラットフォーム別プリセット廃止を反映済み、PR 5-2a 承認待ち）
- **対象**: `v0.5.0` #1228（PR 5-2）
- **前提**:
  - [`2026-12-12-l7-scored-highlight-selection-design.md`](2026-12-12-l7-scored-highlight-selection-design.md)（`clips --rank` / `--top` / `--window`）
  - [#1228 Phase 1B コメント](https://github.com/Idios/kobutachan-allaganeye/issues/1228#issuecomment-7880787527)（MoviePy 不採用・FFmpeg 一本化）
- **関連 issue**: #1228（本設計の対象）/ #1279（`v0.5.0` リリース親）/ #135（L7 基盤）
- **改訂メモ**: #1228 の当初案で挙げていた「出力プリセット」は、サービス側の制限変更で陳腐化しやすく、実際に解像度や fps がどう変わるかも見えにくいため、Idios の判断によりプラットフォーム別プリセット（`--preset`）を廃止し、既存の `--codec copy|h264` を主軸に `--resolution` と `--fps` を直接選ぶ設計へ改訂した。

## 1. 決定事項一覧（A1〜A4）

| # | 論点 | 決定内容 |
| --- | --- | --- |
| A1 | 出力オプション軸 | プラットフォーム別プリセットを廃止し、既存の `--codec copy|h264` を主軸に `h264` 用の `--resolution`（4 択）と `--fps`（3 択）を追加する。`--codec copy` と非 `original` の `--resolution` / `--fps` の併用は exit 5 で拒否し、GUI では `h264` 選択時のみ編集可能にする |
| A2 | 解像度 4 択・縦長 9:16 | `original`（元のまま・既定）/ `1080p`（最大 1920x1080・アスペクト比維持・拡大なし・`force_divisible_by=2`）/ `720p`（最大 1280x720・同左）/ `1080x1920`（縦長 9:16 固定・上下ぼかし背景レターボックス）を提供する。Windows ファイル名禁止文字 `:` を避けるため、ASCII トークン `1080x1920` を採用する |
| A3 | fps 上限・画質 / 音声 | `--fps`（上限: `original` 既定 / `60` / `30`）のみを追加し、`--max-bitrate` や `--quality` は追加しない。H.264 画質・ビットレートは既存の `H264Encoder::quality_args()`（`libx264` / `h264_nvenc` / `h264_qsv` / `h264_amf`）をそのまま維持し、音声も既存の `-c:a copy` を維持する |
| A4 | ダイジェスト結合順・CLI 表面・GUI | 結合順の既定は時系列順（`chronological`: 元録画の発生順）とし、`--digest-order score` でスコア降順に切り替えられる。既存の `allaganeye clips` に `--resolution` / `--fps` / `--digest`（既定は結合 1 本のみ出力し、`--keep-clips` で個別クリップも残す）/ `--digest-name` / `--digest-order` を追加する（新サブコマンドは作らない）。GUI `ClipsScreen` は既存の「形式」欄と `CODEC_HELP` を維持したまま、「解像度」「fps 上限」およびダイジェスト操作行を追加する |

## 2. 解像度・fps 出力オプション仕様

新設する映像オプション定義モジュール（予定配置: `crates/allaganeye-core/src/export/video_options.rs`）で、`VideoResolution` / `VideoFpsCap` / `ClipVideoOptions::build_video_filter(source_fps: Option<f64>) -> Option<String>` を enum と純関数として一元管理する。

### 2.1 解像度（`--resolution`）定義表

| `--resolution` | GUI 表示名 | 出力サイズ規則 |
| --- | --- | --- |
| `original` | 元のまま | 元解像度のまま（スケーリングしない、既定値） |
| `1080p` | 1080p（最大 1920×1080） | 最大 1920x1080。アスペクト比維持、拡大なし、`force_divisible_by=2` |
| `720p` | 720p（最大 1280×720） | 最大 1280x720。アスペクト比維持、拡大なし、`force_divisible_by=2` |
| `1080x1920` | 縦長 9:16（1080×1920・上下ぼかし） | 1080x1920 固定。上下ぼかし背景レターボックス（前景は拡大なし・アスペクト比維持・`force_divisible_by=2`） |

### 2.2 fps 上限（`--fps`）定義表と `source_fps` 判定規則

| `--fps` | GUI 表示名 | `fps=` フィルタ付与条件（`metadata.source_fps` 参照） |
| --- | --- | --- |
| `original` | 元のまま | `fps=` を付与しない（既定値） |
| `60` | 上限 60fps | `source_fps` が正の有限値かつ `> 60.0` の場合のみ `fps=60` を付与する。`<= 60.0` または欠落・不正値の場合はフレーム重複を防ぐため省略する（`docs/metadata-spec.md` の `DEFAULT_FPS=60` と整合） |
| `30` | 上限 30fps | `source_fps` が正の有限値かつ `<= 30.0` の場合は省略する。`> 30.0` または欠落・不正値の場合は `fps=30` を付与する |

### 2.3 `-vf` フィルタグラフ規則

- `resolution == original` かつ実効 `fps` 上限なし: `video_filter = None` を返す。既存の `clips --codec h264` と同じ NVDEC zero-copy（`-hwaccel cuda -hwaccel_output_format cuda`）がそのまま維持される。
- `resolution == original` かつ実効 `fps` 上限あり: `fps=<cap>,format=yuv420p` を指定する。
- `1080p` / `720p`: `[fps=<cap>,]scale='min(<maxW>,iw)':'min(<maxH>,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p` を指定する。
- `1080x1920`: CPU での `gblur` 計算負荷を抑えるため、背景ブランチを 270x480 へ縮小してぼかしてから 1080x1920 へ戻す（WSL2 FFmpeg 6.1.1 で動作確認済み）。

```text
[fps=<cap>,]split[bg][fg];
[bg]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=sigma=6,scale=1080:1920,setsar=1[b];
[fg]scale='min(1080,iw)':'min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[f];
[b][f]overlay=(W-w)/2:(H-h)/2,format=yuv420p
```

- `fps=<cap>,` を `scale` / `split` の**前段**に配置することで、60fps から 30fps への縦長変換時に余剰フレームを先に落とし、拡大・ぼかし処理の CPU 負荷を半減させる（WSL2 FFmpeg 6.1.1 で `fps=30,split...` 構文、および `640x360` 入力が `min(1080,iw):min(1920,ih)` で拡大されないことを確認済み）。
- `scale=...:force_original_aspect_ratio=decrease:...,setsar=1` は OBS 等の標準出力である正方画素（`SAR 1:1`）を前提とする（非正方 `SAR` 入力では `setsar=1` により DAR が変わるため、非正方 `SAR` 補正は対象外とする）。

### 2.4 エンコーダ・音声・コンテナ・フォールバック規則

- **映像エンコーダ引数**: 新たなベンダー別ビットレート表は持たず、全 4 エンコーダ（`libx264` / `h264_nvenc` / `h264_qsv` / `h264_amf`）で既存の `H264Encoder::quality_args()` と `build_ffmpeg_args` をそのまま再利用する。
- **音声**: 既存の `-c:a copy` をそのまま維持する。ダイジェストの各セグメントは同一の元録画から切り出されるため、音声ストリームのパラメータが全セグメント間で一致し、不要な再エンコードを伴わずに `concat -c copy` できる。音声なしの動画でもエラーにならず映像のみが出力される。
- **コンテナ（`+faststart`）**: Stage 2 の最終ダイジェスト出力のみ `-movflags +faststart` が付与される。Stage 1 の一時セグメントおよび `--keep-clips` で残る個別クリップ（既存 `clips --codec h264` と同じ挙動）では省略され、不要な `moov` 再配置が回避される。
- **エンコーダフォールバックとの整合**: `video_filter.is_some()` のときは、既存の `decode_hwaccel_args(encoder, true)`（NVENC では `-hwaccel cuda` 単独）が適用され、失敗時はソフトウェアデコード、`libx264` の順へ 3-tier フォールバックされる。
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

- **既存 `pool.rs` との境界**: 既存の `export_matches_with_hooks` はユーザー向け preflight（`render_and_sandbox`）で `is_reserved_partial_filename` を exit 5 で拒否し、無条件で `ProgressEvent::result` を送信し、`run_export_attempt_with_partial` へ渡したパスを二重に `.allaganeye-part.` で包む。そのため `--keep-clips` 無効時の Stage 1 では、以下の専用内部経路が `pool.rs` / `ffmpeg_runner.rs` へ追加される。
  - 呼び出し元（`digest.rs`）が `reserve_partial_output_path_with` と同じ排他予約契約（`create_new(true)`、Unix `0o600`、衝突リトライ、`os_path()`）で生成した `.allaganeye-part.seg<NNN>.<12hex>.part.mp4` を直接書き出し先として受け入れ、二重ラップと `publish_output` リネームは行われない。
  - ユーザー向け `--name-pattern` 検査の予約名拒否を内部一時パスに限り適用しない（`resolve_output_paths` の層 1 拒否自体は緩和されない）。
  - 起動直前に `{"type":"partial","match_index":N,"path":"..."}` が 1 回だけ送信され、`result` 行は送信されない（削除される一時パスが GUI の `output_paths` へ混入するのを防ぐ）。
- **失敗時の早期停止**: 既存の共有 `cancel_flag` を立てると `pool.rs` が `summary.cancelled = true` と判定し、`commands/clips.rs` が exit 130（GUI では中立の中断表示）へ変換してしまう。そのため Stage 1 では外部 SIGINT 用の `user_cancel_flag` とは別の内部停止フラグ（例: `internal_abort: AtomicBool`）が設けられる。1 件目の失敗時に `internal_abort` が立てられて残余セグメントのエンコードが停止され、Stage 2 は実行されず一時ファイルがすべて削除されたうえで、`user_cancel_flag` 由来のときのみ `summary.cancelled = true`（exit 130）、FFmpeg 失敗由来のときは `summary.cancelled = false`（exit 1）が返される。
- **単一エンコーダ不変条件**: 複数スロット並列実行時（例: RTX 5090 の 3 スロット）に一部ワーカーだけ `libx264` へフォールバックすると、SPS / PPS・profile・B フレーム遅延・VUI メタデータがセグメント間で食い違い、Stage 2 の `concat -c copy` 後に再生破綻や停止が起きる。そのため Stage 1 完了時点で全セグメントの `encoder_used` が照合され、混在が検知された場合は残りのセグメントが同一フォールバックエンコーダ（`libx264`）で再エンコードされて揃えられる。`libx264` が利用不能な環境では Stage 2 は実行されず、エラーが返されて一時ファイルが削除される。
  - **`--keep-clips` 時の公開・送信遅延**: 途中公開による個別クリップのエンコーダ混在・`result` 二重送信・React `key` 重複を防ぐため、`--keep-clips` 有効時も各セグメントは Stage 1 の単一エンコーダ照合・再エンコード完了後にのみ `publish_output` され、再エンコード対象へ `fallback` を 1 回送信したうえで、全個別クリップの `result` 行が 1 回ずつ送信される。
- **並び替え規則（`--digest-order`）**:
  - `--digest-order` は Stage 2 の結合順のみを変え、`--rank` / `--top` 併用時の `clip.index` や `--keep-clips` のファイル番号は振り直されない。
  - `chronological`（既定）: `match_index` 昇順 → `start` 昇順 → `end` 昇順。
  - `score`: `--rank` / `--top` 指定時はスコア順の計画順が保たれる。未指定時は `plan_clips` の近接束ね結果が保たれたまま、`commands/clips.rs` の `resolve_highlights`（`highlights[]` 欠落時は `highlights_from_events(events, DEFAULT_WINDOW_SECONDS)` へフォールバック）が呼ばれて、`selection.rs` と同じ `clip.event_indexes` 上の `max` 計算で得たスコアをキー（`-score` → `match_index` → `start` → `end` → `index`）に並べられる。
- **`--codec copy` 時の注記**: キーフレーム境界が異なる複数区間を結合する場合、結合境界に最大約 2 秒のタイムスタンプ飛びやずれが生じる可能性があるため、厳密な結合を求める場合は `h264` を選ぶよう CLI ヘルプ・GUI 注記で案内する。

### 3.3 Stage 2: concat demuxer 無劣化結合

- 出力フォルダ内に concat リスト `.allaganeye-part.digest-list.<12hex>.part.txt` が、`reserve_partial_output_path_with` と同じ排他予約契約（`create_new(true)`、Unix `0o600`、衝突リトライ、`os_path()`）で UTF-8（BOM なし）として書き出される。
- 各 `file` 行には POSIX 上でファイル名中の `:` が URL プロトコル接頭辞と誤認されるのを防ぐため、`file './<rel>'` の形式で出力フォルダ基準の相対ファイル名だけが記される。パス区切りは `/` へ正規化され、`'` は `'\''` へエスケープされる。`--keep-clips` 時の個別クリップ名や出力パスに `\r` / `\n` が含まれる場合は、リスト作成前（Stage 1 開始前）に exit 5 で拒否される。
- 一時リストのファイル名が `.` で始まるため FFmpeg の `-safe 1` では拒否される。相対パスのみが記載されたうえで `-safe 0` が指定される。
- Windows 長パス対策として、Stage 2 の `Command` は `current_dir(output_dir)` が設定されて `-i <list_filename>` と `<partial_digest_filename>` が相対名で渡される（`\\?\` 接頭辞による FFmpeg concat パーサ失敗が回避される）。既存の `run_single_attempt` は `current_dir` 引数を持たないため、PR 5-2b では `run_single_attempt` へ `current_dir` を追加するか、`Command::new(...).current_dir(output_dir)` を起動して `pump_attempt_io` を再利用する。
- 起動される FFmpeg 引数は `ffmpeg -hide_banner -loglevel info -progress pipe:2 -y -f concat -safe 0 -i <list_filename> -c copy -movflags +faststart <partial_digest_filename>` とする。
- `<partial_digest_filename>` は `.allaganeye-part.<stem>.<12hex>.part.mp4` とし、成功時のみ `publish_output`（`fs::rename`）で最終名へ置き換えられる（`--digest-name` はパス区切りと非 `.mp4` 拡張子を exit 5 で拒否するため、常に `output_dir` 直下の `.part.mp4` として処理される）。
- Stage 2 の `-progress pipe:2` 出力は `parse_ffmpeg_progress_line` が返す `"encoding" | "done"` がそのまま出されず、全セグメントの合計尺を分母として `"stage": "concat"`（0%〜100%）へ変換されて送信される。
- **クリーンアップと送信順序**: 成功時は `result` 行が送信される**前に** RAII `Drop` ガードまたは明示処理で一時 concat リスト・一時セグメントが削除される（`clear_tracked_partial` 契約との整合）。`--keep-clips` 有効時の公開済み個別クリップは削除されない。
- **1 時間超残骸の自動掃除**: 既存の `cleanup_stale_partials_at` は対象パスの拡張子から `partial_suffix(output)` でサフィックスを導くため、シグネチャ変更なしで `.allaganeye-part.digest-list.<12hex>.part.txt` 用の掃除呼び出し（`.txt` パス渡し）を追加するだけで 1 時間超の `.part.txt` 残骸も自動掃除される。

## 4. CLI 仕様・排他規則・Wire Protocol

### 4.1 新設オプション（`allaganeye clips`）

| オプション | 既定値 | 説明 |
| --- | --- | --- |
| `--resolution MODE` | `original` | 出力解像度（`original` / `1080p` / `720p` / `1080x1920`）。`original` 以外は `--codec h264` が必須 |
| `--fps CAP` | `original` | 出力 fps 上限（`original` / `60` / `30`）。`original` 以外は `--codec h264` が必須 |
| `--digest` | `false` | 計画されたクリップを 1 本のダイジェスト MP4 へ結合する |
| `--digest-name FILE` | `digest.mp4` | ダイジェスト出力ファイル名。トークン `{date}`（UTC `YYYY-MM-DD`）/ `{codec}`（`copy` または `h264`）/ `{resolution}`（`original` / `1080p` / `720p` / `1080x1920`）を展開でき、未知トークンはそのまま残す（`--digest` 必須） |
| `--digest-order ORDER` | `chronological` | 結合順（`chronological` / `score`）。`--digest` 必須 |
| `--keep-clips` | `false` | `--digest` 実行時も個別クリップを削除せず残す（`--digest` 必須） |

### 4.2 整合・排他規則（fail-closed exit 5）

すべての検査はディレクトリ作成および FFmpeg 起動より前に実行され、既存の `--codec` / `--progress-format` と同じく `clap` の `ValueEnum` ではなく `String` / `Option<String>` + 手動 `config_validation`（exit 5 + `--json` 時の `{"type":"error","message":"..."}`）で検証される。

- `ClipsArgs.codec` は既存の `String`（既定値 `"copy"`）のまま維持される。
- `--digest-name` および `--digest-order` は `clap` 上で `default_value` を持たない `Option<String>` とする（既定値を明示指定しつつ `--digest` を付けない呼び出しも exit 5 で拒否するため、既定値 `"digest.mp4"` / `"chronological"` は `--digest` 有効時のみ内部適用される）。
- `--codec copy` と非 `original` の `--resolution` または `--fps` の併用は exit 5 で拒否される。
- 未知の `--resolution` / `--fps` / `--digest-order` 値は exit 5 で拒否される。
- `--digest` を付けずに `--digest-name` / `--digest-order` / `--keep-clips` が指定された場合は exit 5 で拒否される。
- `--digest` と `--event-index` は併用できる（複数の `--event-index` を指定した場面だけを結合できる）。計画結果が 0 件の場合は空ファイルを作らず注記を出して exit 0 で終了する。
- `--digest-name` は既存の `resolve_output_paths` と同じ層 1 サンドボックス規則（出力ディレクトリ外への脱出、元動画上書き、`\0` バイト、Windows 不正名、`.`/`..` 以外のドット・空白のみの要素、末尾ドット・空白、予約デバイス名、`.allaganeye-part.*` 予約名）が適用されるのに加え、`digest.rs` 側の追加検査で `\r` / `\n` 制御文字、パス区切り（`/` および `\`）、非 `.mp4` 拡張子（大文字・小文字を区別しない）、および `--keep-clips` 時の個別クリップ出力名との衝突が Stage 1 開始前に exit 5 で拒否される（層 2 / 層 3 の元動画・個別クリップとの OS file identity 衝突検査もダイジェスト出力先へ適用される）。
- `--overwrite` が未指定で、ダイジェスト出力先（または `--keep-clips` 時の個別クリップ出力先）が既に存在する場合は、Stage 1 開始前に exit 5 で拒否される。エラー文言は `crates/allaganeye-cli/src/commands/clips.rs` の既存出力・`cli_exit_error`・`ALREADY_EXISTS_MARKER` 契約に合わせ、厳密に `"{} clip output(s) already exist (e.g. {}); pass --overwrite to replace them, or choose another --output-dir."` の形式で出力される。
- `--overwrite` が指定されている場合も、Stage 1 開始前に `assert_output_replaceable(&digest_path)` が実行され、読み取り専用・ディレクトリ・ロック済みファイルが早期検出される。`--json` 実行時の失敗は、GUI が `format_wire_error("output.locked", ...)` による日本語ヒントを出せるよう、`{"type":"error","match_index":0,"error_kind":"output.locked","error_message":"...","error_hint":null}` に続けて `{"type":"summary","success":0,"failure":1,"skipped":0,"cancelled":false}` が送信されて exit 1 で終了する。

### 4.3 `--json` Wire Protocol と人間向け出力

- **一時ファイル通知**: Stage 1 の一時セグメント（`--keep-clips` なし時）、Stage 2 の一時 concat リスト、および `<partial_digest>` は、作成・起動直前に `{"type":"partial","match_index":N,"path":"..."}` が送信される（Stage 2 の一時ファイルは `match_index: 0`）。すべてのファイル名が `is_reserved_partial_filename` に一致するため、キャンセルされると `process_tracker` により即時削除される。
- **Stage 1 出力**: 既存の `progress`（`match_index: 1..=N`, `stage: "encoding" | "done"`）・`fallback`・`error` が送信される。`--keep-clips` が無効のときは、一時セグメントに対して `result` 行は送信されない。
- **Stage 2 出力**:
  - 進捗: `{"type":"progress","match_index":0,"percent":P,"stage":"concat"}`（0.0〜100.0）
  - 成功時: `{"type":"result","match_index":0,"output_path":"<digest>","duration_ms":N,"encoder_used":"concat_copy"}`
  - 失敗時: `{"type":"error","match_index":0,"error_kind":"...","error_message":"...","error_hint":null|"..."}`
- **最終行 `summary` と終了コード**:
  - `--keep-clips` なし: 全成功で `success: 1, failure: 0`（exit 0）。Stage 1 または Stage 2 失敗で `success: 0, failure: 1`（exit 1、外部中断由来は exit 130）。
  - `--keep-clips` あり: Stage 1 で個別クリップ N 本が成功し Stage 2 が失敗した場合は、`success: N, failure: 1`（exit 1、外部中断由来は exit 130）が返される。全成功時は `success: N + 1, failure: 0`（exit 0）とされる。
- **人間向け出力（非 `--json`）**: Stage 2 の完了・失敗行は `match_index: 0` を `[OK] digest <duration> -> <path> (<codec>[, <resolution>][, <fps>fps])` / `[FAIL] digest -> <path>: <reason>` として整形され、`[OK] clip 000` のような誤表示が回避される。
  - `<duration>` は既存 `[OK] clip` の `clip.duration()` に合わせて全セグメントの合計メディア尺とする。
  - 括弧内は Stage 1 の `encoder_used`（`libx264` 等）ではなく `<codec>`（`copy` / `h264`）を表示し、`<resolution>` は `original` 時省略、`<fps>fps` は `source_fps` 判定で実際に `fps=` フィルタが適用された場合のみ表示する。
  - `ProgressEvent::error` には `output_path` フィールドが存在しないため、`[FAIL] digest -> <path>: <reason>` の `<path>` はフォーマッタクロージャが `digest_path` を捕捉して出力する。

## 5. Tauri / GUI（`ClipsScreen`）設計

### 5.1 Tauri コマンド・エラー変換拡張

`gui/src-tauri/src/cli_runner/clips.rs` の `StartClipsRequest`（`tauri-specta` 生成対象）へ以下の任意フィールドを追加し、`build_clips_argv` で非 `None` / `true` の項目のみ CLI 引数へ渡す。

- `resolution: Option<String>`（`--resolution`）
- `fps: Option<String>`（`--fps`）
- `digest: Option<bool>`（`--digest`）
- `digest_order: Option<String>`（`--digest-order`）
- `digest_name: Option<String>`（`--digest-name`）
- `keep_clips: Option<bool>`（`--keep-clips`）

`gui/src-tauri/src/cli_runner/mod.rs` の `name_pattern_error` は、`"--digest-name"` 由来のサンドボックスエラーに加え、現状未捕捉の予約一時ファイル名（`"reserved temporary-file name"`）および PR 5-2b で新設する `\r`/`\n` 制御文字・パス区切り・非 `.mp4` 拡張子・個別クリップとの衝突メッセージも日本語の `validation.path_invalid` へ変換する。`gui/src-tauri/src/process_tracker.rs` の `TrackedPartials`（`Arc<std::sync::Mutex<HashMap<u32, HashSet<TrackedPartial>>>>`）は、Stage 2 の `match_index: 0` に一時リストと `<partial_digest>` の 2 件が同時に登録されても `drain_tracked_partials` → `cleanup_tracked_partials` 経由で双方が削除される。

### 5.2 `ClipsScreen` UI 変更

- 既存の「形式」`<select>`（`copy` / `h264`）および `ExportScreen` と共有している `CODEC_HELP` はそのまま維持する。
- 「形式」の隣に「解像度」`<select>`（4 択、既定 `original`）と「fps 上限」`<select>`（3 択、既定 `original`）を追加し、それぞれ専用の `HelpTip` を備える。
  - `disabled={codec !== 'h264'}` とし、無効化中は表示値として `original` を示す（内部 state は保持して `copy` / `h264` 切替後に復元する）。
  - `codec === 'copy'` のとき、または値が `'original'` のときは `StartClipsRequest` から `resolution` / `fps` を省略する。
- `codec === 'h264'` のとき選択中の `resolution` / `fps` を、個別 `[⬦ 切り抜く]`、`[⬦ 上位 N 件を切り抜く]`、および `[⬦ ダイジェスト 1 本にまとめる]` の 3 操作すべてに適用する。
- 注記を条件に応じて表示する。
  - `codec === 'copy'`: 既存のキーフレーム丸めおよび結合境界ずれに関する注記。
  - `codec === 'h264' && resolution === '1080x1920'`: 縦長 9:16（上下ぼかし背景レターボックス）で出力される旨の注記。
- 既存の `[⬦ 上位 N 件を切り抜く]` 行は `{hasHighlights && ...}` 内に残し、ダイジェスト専用の操作行を `{hasHighlights && ...}` の外（`candidates.length > 0` 時表示）へ配置する。
  - 「ダイジェスト並び順」`<select>`（`発生順` / `スコア順`、既定 `発生順`、`hasHighlights` 時のみ表示し、既存の「並び順」`clips-sort` とラベル・`HelpTip` で区別する）。
  - **`[⬦ ダイジェスト 1 本にまとめる]`** ボタン（`topCount` 入力時は上位 N 件、空欄時は対象全件を結合する。`highlights[]` が無い録画でも `candidates.length > 0` なら結合できる。`cutOne` と同じく画面表示と CLI の計画単位を一致させるため、`hasHighlights === true` のときは `topCount === null` や `digestOrder === 'chronological'` でも必ず `rank: true` を送る（`#1230` A1 準拠）。`runDisabled || runningHere || topError !== null || visibleCandidates.length === 0` のときは無効化し、不正な `topText` のまま全件結合されるのを防ぐ）。
  - 「個別クリップも残す」チェックボックス（`--keep-clips`、既定オフ）。
- 実行中の進捗表示では `progress.stage === 'concat'` または `progress.match_index === 0` を「ダイジェスト結合中」/ `digest` として表示し、`clip 000` の誤表示を防ぐ。
- `formatClipFailureLine`（`gui/src/utils/clipsHelpers.ts`）で `matchIndex === 0` を「ダイジェスト」ラベルへ変換し、`クリップ 0:` の表示を防ぐ。
- `LastAction` の `params` に任意の `resolution` / `fps` を追加し、さらに `'digest'` variant（`rank` / `digestOrder` / `keepClips` / `top` / `params`）を追加して、既存ファイル衝突（exit 5）時に `[上書きして切り抜く]` で同じ要求を再実行できるようにする。あわせて `cutOne` / `cutTop` / `cutDigest` は `codec === 'copy'` または `'original'` 時に `LastAction.params` からも `resolution` / `fps` を省略し、`buildLabelsForAction` では `rank: true` のダイジェストが Stage 1 の失敗ラベルにランク付き表示を使い、`rank: false` のダイジェストは `position` を参照せず空のラベル Map を返す分岐を追加する。
- `clips-cancelled` の中断案内文に `.allaganeye-part.*.part.txt`（一時リスト）も残骸掃除対象として追記する。

## 6. 破壊的書き込み境界監査

| 外部入力境界 | リスク | 防御策 |
| --- | --- | --- |
| `--digest-name` / `StartClipsRequest.digestName` | パストラバーサル、元動画上書き、Windows 不正名、個別クリップとの衝突、予約一時ファイル名偽装、`\r`/`\n` 注入、サブディレクトリ / 非 `.mp4` 拡張子 | `resolve_output_paths` と同一の層 1 サンドボックス検証（exit 5）に加え、`digest.rs` での `\r`/`\n`・パス区切り・非 `.mp4`・衝突拒否、`assert_output_replaceable`（`--json` 時は `output.locked`）、層 2 の hardlink / OS file identity ガード・層 3 の post-write identity 確認が適用される |
| CLI stdout `WireEvent::Partial.path` | 任意ファイル削除、シンボリックリンク経由削除、TOCTOU | 既存の `register_tracked_partial` / `resolve_strictly_inside` / `is_reserved_partial_filename` / `symlink_metadata().is_file()` 毎試行再検査で許可ディレクトリ配下の一時ファイルのみ削除される |
| concat リスト記載のファイル名 | 単一引用符注入、制御文字注入、POSIX `:` プロトコル誤認、Windows 長パス / `\\?\` パーサ失敗 | 出力ディレクトリ基準の相対ファイル名が `file './<rel>'` 形式で記載され、区切りが `/` へ正規化されて `'` が `'\''` へエスケープされる。Stage 2 は `current_dir(output_dir)` + 相対 `-i` で起動される |
| 一時セグメント・リスト残置 | ディスク圧迫、失敗時の破損ファイル公開 | `Drop` ガードによる即時削除、キャンセル時の `process_tracker` 即時削除、次回書き出し時の 1 時間超残骸自動掃除（`.part.mp4` および `.part.txt`）の 3 段で後始末する。最終出力は `publish_output` 成功時のみ公開する |

## 7. サブ PR 分割・検証・受け入れ条件

### 7.1 サブ PR 分割

| PR | 対象範囲 | 主な検証 |
| --- | --- | --- |
| PR 5-2a（本 PR） | 本設計 spec、`docs/superpowers/plans/2026-12-20-v050-release-plan.md`、`docs/spec-index.md` | markdownlint、doc 参照ガード、俯瞰レビュー |
| PR 5-2b | Rust コア（`video_options.rs`・`digest.rs`・Stage 1 内部一時パス・単一エンコーダ再エンコード / 失敗・`.part.txt` 掃除）・CLI（`cli.rs` / `commands/clips.rs`）・単体 / FFmpeg 統合テスト・`docs/cli-spec.md` / `docs/output-spec.md` 同期 | `cargo clippy`、`cargo nextest`（解像度 4 択 × fps 3 択の合成 MP4 `ffprobe` 検証・`copy` 併用 exit 5・`--digest` 排他 exit 5・長パス・`\r`/`\n`・`'` 入り名前・単一エンコーダ混在ガード・中断掃除・音声なし動画・最終公開出力の `+faststart`）、`check-declarations.mjs` |
| PR 5-2c | Tauri `start_clips` / `name_pattern_error` 拡張・`tauri-bindings.generated.ts`・GUI `ClipsScreen` / `clipsStore` / `clipsHelpers`・解像度 / fps 用 `HelpTip`・`docs/ui-interaction-spec.md`（CLI オプションと GUI 到達性の対応表含む）・`docs/tauri-commands.md`・`docs/a11y-policy.md`・`docs/l2-e2e-checklist.md`・`scripts/e2e/gui-smoke.mjs` 拡張・mutation 台帳 `FRESH`・`image/08-clips.png` 再撮影 | `npm run lint` / `typecheck` / `test` / `build` / `test:mutation`、`cargo nextest --lib --no-default-features -p allaganeye-gui`、`scripts/wsl-gui-e2e.sh --workflow` |

### 7.2 受け入れ条件（#1228 完了条件）

- [ ] `--resolution` 4 択（`original` / `1080p` / `720p` / `1080x1920`）と `--fps` 3 択（`original` / `60` / `30`）の `-vf` フィルタ生成（`source_fps` 判定・`fps=` 前段配置・`setsar=1`・`yuv420p`）および合成動画エンコード結果（解像度・fps 上限・音声あり/なし・既存 `H264Encoder::quality_args()` と `-c:a copy` の再利用・最終公開出力の `+faststart`）がテストで固定されている。
- [ ] `clips --digest` が 2 段構成で 1 本の MP4 を生成し、既定で一時セグメント・リストを残さない（`--keep-clips` 時は個別クリップを残し、`.part.txt` の 1 時間超残骸も自動掃除される）。
- [ ] `--digest-order chronological|score` の結合順が一致し、`clip.index` を振り直さない。Stage 1 失敗・中断時に Stage 2 を実行せず一時ファイルが残らない。
- [ ] Stage 1 でエンコーダ混在が起きた場合に `concat -c copy` を実行せず、同一エンコーダへ揃えるかエラーで停止する。
- [ ] `--codec copy` と非 `original` の `--resolution` / `--fps` の併用、`--digest` なしの付随フラグ（`default_value` 明示含む）、不正な `--digest-name`（`\r`/`\n`・脱出・予約名・パス区切り・非 `.mp4`・衝突）、既存ファイル衝突（`clip output(s) already exist` 形式）および `--overwrite` 時のロック済みファイルがいずれも Stage 1 開始前に exit 5（ロック済みは `output.locked` の `WireEvent::Error` + exit 1）で拒否される。
- [ ] GUI `ClipsScreen` で `形式`（`copy` / `h264`）・`h264` 時のみ有効な `解像度` 4 択 / `fps 上限` 3 択・並び順切替・`topError` 時無効化・ダイジェスト結合・上書き再実行が動作し、`scripts/wsl-gui-e2e.sh --workflow` で実バイナリの結合出力と `ffprobe` が通過する。
- [ ] Phase 6 の `M11`（Windows 実機 RTX 5090）で、ダイジェスト結合および解像度 / fps の主要組み合わせ（`1080p` / `720p` / `1080x1920`、`30fps` / `60fps`）の再生時にデコードエラー・無音・黒画面・顕著な音ズレ・尺の不一致がないことが確認される。

## 8. 非ゴール（次期以降）

- プラットフォーム名プリセット（YouTube / X / Discord / Shorts 等）
- `--max-bitrate` / `--quality` 等のビットレート・画質上書きオプション
- 2-pass エンコードによる厳密なファイルサイズ上限強制
- クロスフェードや暗転などのトランジション挿入
- スコアやテロップの映像焼き込み
- 中央クロップ版の縦長 9:16 モード
- `export`（試合丸ごと書き出し）への解像度 / fps オプション横展開
- ユーザー定義のカスタム JSON プリセット編集
