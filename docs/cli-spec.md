# CLI コマンド仕様

> **スコープ**: 本 doc は CLI (`allaganeye` サブコマンド) の構文を扱う。GUI (`allaganeye-gui.exe`) と CLI の起動経路・全体像は [system-architecture.md](system-architecture.md) を参照。

CLI コマンド・引数・オプションの**構文**をまとめる。各オプション組み合わせごとの**出力側**の期待仕様は [`docs/output-spec.md`](output-spec.md) に分離して定義されており、新規 CLI オプション追加時はそちらのマトリクスも更新する (#405)。

## 前提条件

| 要件 | 説明 |
| --- | --- |
| ffmpeg / ffprobe 4.1+ | 以下の順序で自動検索: (1) PATH (`shutil.which`) (2) `ALLAGANEYE_FFMPEG` 環境変数で指定したディレクトリ (3) OS 別既知パス（Windows: winget `Gyan.FFmpeg`、macOS: Homebrew）。配布版・dev 環境ともに LGPLv3 版 (BtbN FFmpeg-Builds `win64-lgpl-shared`) の使用を推奨 (#508)。winget `Gyan.FFmpeg` は GPL 版で、後方互換 fallback として自動検索される |

## グローバルオプション

| オプション | 説明 |
| --- | --- |
| `--version`, `-V`, `-v` | バージョン表示 (#337、`-v` は #376 で追加)。**`-v` がバージョン表示になるのはトップレベルのみ**で、`allaganeye split <video> -v` のようにサブコマンド側に置いた `-v` は従来どおり verbose (両者は別の parser が処理する)。Portable ZIP では同梱物 integrity 検査を兼ね、欠損時 exit 7 (#668)。検査は `crates/allaganeye-cli/src/cli.rs` の `run_version_integrity_check` からのみ呼ばれるため、他のサブコマンド実行経路では exit 7 は発生しない |
| `--help` | ヘルプ表示 (短縮形なし) |

## split コマンド

試合単位で動画を分割する。`detect` との関係:

- **`allaganeye split <video>`**: 従来通り、検知 → 分割を一気通貫で実行 (後方互換)
- **`allaganeye split --from-metadata <metadata.json>`**: 既存の `metadata.json` を読み込んで分割のみ実行 (#463)
- **`allaganeye detect <video>`** (別コマンド、後述): 検知のみ実行し `metadata.json` を出力

GUI (L2a) は `detect` で観測し、ユーザー編集後に `split --from-metadata` を呼ぶ 2 段階フローを採用。

### 構文

```bash
allaganeye split <video_path> [OPTIONS]
allaganeye split --from-metadata <metadata.json> [OPTIONS]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `video_path` | 下記いずれか | 入力動画ファイルのパス（MP4/MKV/AVI/MOV）。`--from-metadata` と排他 |
| `--from-metadata` | 下記いずれか | `allaganeye detect` が出力した `metadata.json` のパス。指定時は検知をスキップし分割のみ実行 (#463)。`video_path` / `--dry-run` と排他 |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `-o`, `--output-dir` | `./output` | 出力ディレクトリ |
| `--sample-interval` | `1.0` | フレームサンプリング間隔（秒） |
| `--blackout-threshold` | `15.0` | 暗転検知の輝度閾値（0-255） |
| `--min-match-duration` | `300.0` | 最小試合時間（秒）。これより短いセグメントは無視 |
| `--min-blackout-duration` | `3.0` | 最小暗転時間（秒）。これより短い暗転は無視 |
| `--workers` | auto | 検知の並列ワーカー数。auto の解決値は実装の cap に従う (正: `crates/allaganeye-core/src/video/scorebar.rs` の `resolve_workers`) |
| `--gpu` | `false` | GPU アクセラレーション検知を強制（チャンク並列デコード）。利用不可時は CPU フォールバック。**`--no-gpu` と同時指定は排他エラー (exit 5) (#419)** |
| `--no-gpu` | `false` | GPU を無効化し CPU 検知を強制する。**`--gpu` と同時指定は排他エラー (exit 5) (#419)** |
| `--gpu-vendor` | `auto` | 使用する GPU vendor を明示指定 (#546 / #553 / #550 / #582)。値: `auto` / `nvidia` / `amd` / `intel`。**3 vendor すべて実装済み** (`nvidia`=cuvid #546 / `amd`=d3d11va+hwdownload #553 / `intel`=QSV+hwdownload #550 h264/hevc/av1 + #582 vp9)。probe に無い vendor を要求すると exit 5。default は probe 結果から `VENDOR_PREFERENCE` (nvidia > amd > intel) 順で選ぶ |
| `--no-cache` | `false` | キャッシュされた検知結果を無視して再検知する |
| `--vtuber` | `false` | VTuber 配信録画向けの timeline 検出を有効化する (#895)。`--vtuber` 指定時は暗転起点ではなく「試合中である」証拠 (scorebar presence AND 画面運動) の timeline から試合区間を抽出する (V0-V4)。OBS/masked path は非接触。縮退 4 trigger (V0 anchor 失敗 / UNKNOWN 過半 / V2 無結果 / V4 が全 segment を drop) で従来 band-crop blackout path へ fall back (floor 保証)。cache key は `vtuber_algo` (`VTUBER_ALGO_VERSION`) で管理し、アルゴリズム変更時に bump する (**値の正は実装 `crates/allaganeye-core/src/pipeline/cache.rs` 側。本 doc は値を複製しない**)。cache ヒット時 (`--vtuber` 影響 run のみ) verbose に `vtuber_algo=N` トークンを表示 |
| `--keep-trailing` | `false` | default は試合後 trailing を `post_match: true` フラグ化して metadata に保持し、default split (MP4) から除外する (#805 段階2 で不可逆削除を廃止)。本フラグ指定時は flagging を skip し、trailing を通常 match として MP4 分割・保持する (#797 probe 無効化)。段階2 で `post_match_trailing_dropped` warning は emit されなくなった (flag が代替) |
| `--masked` | `false` | チャット欄マスク画像が全画面に合成された録画向け。mask のない領域を自動検出して再検知する。暗転が一部見つかる場合でも本フラグ指定でこの経路を強制する。**`--vtuber` と同時指定は排他エラー (exit 5)** |
| `--indicators` | `true` | 境界検出の直後に KO / ASSIST インジケータを走査し、**同じ metadata.json に同じ 1 回の atomic write** で `indicator_layout` と `events[]` を書く (#1141)。**既定は ON**(`--no-indicators` で skip。L4 は 0.4.0 の新機能なので、ON でも既存の使い方は変わらない)。所要は 944 秒の録画で約 25 秒 / 2.8 時間で約 4.5 分 (`docs/testing-guide.md` §「KO / ASSIST 走査の実測」)。走査に失敗しても境界の結果は失わず、`warnings[]` に `indicators_failed` を記録して exit code は境界検出の成否で決まる。**`--from-metadata` と同時指定は exit 5** (検知をしない経路のため。`allaganeye indicators <metadata.json>` を使う)。**検知キャッシュが hit し、既存 `metadata.json` に妥当な `indicator_layout` / `events[]` があるときは走査を省いて再利用**する（`KO / ASSIST: 既存の検出結果を再利用しました (N 件)`）。再走査したいときは `--no-cache`（検知キャッシュを無視するので再利用もしない）。結果は `indicator_status` に `detected` / `skipped` / `failed` として残る ([metadata-spec.md](metadata-spec.md) §`indicator_status`) |
| `--dry-run` | `false` | 検知のみ実行し分割しない（検知結果はキャッシュに保存される） |
| `-v`, `--verbose` | `false` | 詳細出力（メタデータ詳細、gap 情報）。**`-q` と同時指定は排他エラー (exit 5) (#419)** |
| `-q`, `--quiet` | `false` | 進捗出力を抑制（出力ファイル一覧のみ）。**`-v` と同時指定は排他エラー (exit 5) (#419)** |

`--gpu` / `--no-gpu` のいずれも指定しない場合はコーデックから自動選択される (H.264/HEVC/AV1/VP9 → GPU、それ以外 → CPU) (#414)。ハードウェア要件は [`docs/video-processing.md`](video-processing.md) §「コーデック + vendor 自動選択（#334, #414, #546, #550）」を参照。

### 出力

- `output/match_001.mp4`, `match_002.mp4`, ...
- `output/metadata.json` — 分割結果（機械可読）
- `output/.detection_cache.json` — 検知結果キャッシュ（同一ソース・同一パラメータの再実行を高速化。`--no-cache` で無視）

### verbose (`-v`) 出力例

> **この出力例は `allaganeye 0.1.1` 実行時に採取した実ログ**であり、行の**書式**を示すもので値は当時のもの。特に `workers=auto (24)` の `24` は当時の worker 上限で、**現在の auto 解決値ではない** (現在の上限の正は `crates/allaganeye-core/src/video/scorebar.rs` の `resolve_workers`。同じ 16C/32T 環境でも現在は異なる値になる)。

```text
allaganeye 0.1.1 (ffmpeg 8.1, Python 3.12.10, Windows 11)
  CPU: AMD Ryzen 9 9950X3D (16C/32T)
  GPU: NVIDIA GeForce RTX 5090 (32GB VRAM)
  Memory: 61.6 GB
  Disk: 1359.5 / 3726.0 GB free on E:
Probing: recording.mkv
  Duration: 10228.7s, Resolution: 1920x1080, FPS: 60.00, Codec: h264
Detecting match boundaries (interval=3.0s, threshold=15.0, workers=auto (24), min_match=300.0s, min_blackout=3.0s, audio=frozen, vtuber=off, masked=off)
Detecting  #################################### 100%
Refining   #################################### 100%
Scorebar   #################################### 100%
Splitting  #################################### 100%
...
```

#### マルチ CPU / マルチ GPU 環境の出力例 (#435 / #436)

複数 CPU ソケットや iGPU + dGPU 構成の場合、`CPU:` / `GPU:` 行が以下の形式に切り替わる。シングル CPU + シングル GPU では上の単行表示が維持される。

```text
allaganeye 0.2.x (ffmpeg 8.1, Python 3.12.10, Windows 11)
  CPU: AMD Ryzen 9 9950X3D 16-Core Processor (16C/32T)
  GPU:
    - NVIDIA GeForce RTX 5090 (32GB VRAM)
    - AMD Radeon(TM) Graphics
  Memory: 61.6 GB
  Disk: 1359.5 / 3726.0 GB free on E:
```

- `CPU:` 同モデル N ソケット時: `AMD EPYC 7763 64-Core Processor x2 (128C/256T)` (`xN` 表記、コア数は全 CPU 合計)
- `CPU:` 異モデル混在時: `Intel Xeon Gold 6154 + AMD EPYC 7763 (92C/128T)` (` + ` 連結)
- `GPU:` 2 つ以上検出時: `GPU:` ヘッダ行 + `- <name>` の bullet 列挙 (4 スペース インデント、上の出力例参照)。NVIDIA は `(NGB VRAM)` が付与され、iGPU と dGPU が NVIDIA 名 ベースで重複排除される

ヘッダ各行の意味:

| 行 | 意味 | 取得失敗時 |
| --- | --- | --- |
| 1 行目 | allaganeye / ffmpeg / Python / OS のバージョン | ffmpeg は `(unknown)` にフォールバック |
| `CPU:` | CPU モデル + `(物理Core/論理Thread)` (#377)。マルチソケットは同モデル `xN` / 異モデル ` + ` 連結、コア数は全 CPU 合計 (#435) | `(unavailable)` / `(unknown CPU) (NT)` 等 |
| `GPU:` | GPU モデル (+ NVIDIA のみ VRAM) (#377)。2 つ以上検出時は `GPU:` ヘッダ + bullet 列挙の multi-line block (#436) | `(unavailable)` |
| `Memory:` | 物理メモリ総量 (#377) | `(unavailable)` |
| `Disk:` | 出力先ディスクの空き / 総量 (#377) | `(unavailable)` |

HW 情報は全て best-effort。取得失敗しても `(unavailable)` を返すのみで検知は継続する。`psutil` 等の重量依存は使わず、OS ネイティブツール (`wmic` / `nvidia-smi` / `/proc` / `sysctl`) を subprocess で呼び出す。

### verbose + キャッシュヒット時の出力 (#380)

`.detection_cache.json` がヒットすると Pass 1 / Pass 2 は実行されないため、検知フェーズの summary や progress bar は出力されない。代わりに verbose モードではキャッシュに記録された検知パラメータを表示し、troubleshoot に必要な context を保つ:

```text
allaganeye 0.1.1 (ffmpeg 8.1, Python 3.12.10, Windows 11)
  CPU: AMD Ryzen 9 9950X3D (16C/32T)
  GPU: NVIDIA GeForce RTX 5090 (32GB VRAM)
  Memory: 61.6 GB
  Disk: 1359.5 / 3726.0 GB free on E:
Probing: recording.mkv
  Duration: 10228.7s, Resolution: 1920x1080, FPS: 60.00, Codec: h264
Cache hit: detection params from .detection_cache.json
  sample_interval=3.0s, threshold=15.0, min_match=300.0s, min_blackout=3.0s, audio=frozen, vtuber=off, masked=off, keep_trailing=off, masked_fallback=off, region=full_frame
Detected 8 match(es) in recording.mkv (2:50:28) (cached)
  Match 1:   00:00 -   15:17  (15m17s)  [unknown]
  ...
Splitting  #################################### 100%
  Splitting: 8 matches, 0m05s
Total: 0m07s
```

`audio` 表示は cache-miss 側の Detecting summary と同じヘルパ (`_audio_status_str`) を経由するため、`AUDIO_FROZEN` 状態を反映する (#384)。masked fallback 採用 run (masked=on または masked_fallback=on) のみ、パラメータ行の `masked_fallback` の直後 (`region=` の前) に `masked_algo=N` トークンが挿入される (N は `_MASKED_ALGO_VERSION`、#822)。

#### キャッシュ再読み込み失敗時のフォールバック

`_load_cache_hit` 検証通過後でも race condition / 破損 / 権限変更等で helper 側の読み直しが失敗しうる。その場合はヘッダ (`Cache hit: detection params from ...`) を常に emit した上で、失敗理由を `(unavailable: ...)` 行で通知する。split 本体は妨げない (helper は raise しない):

| シナリオ | 出力 |
| --- | --- |
| JSON parse 失敗 (破損) | `(unavailable: cache file is not valid JSON)` |
| `params` キー欠落 / `params` が dict でない / 空 dict | `(unavailable: cache file has no params section)` |
| I/O エラー (削除・権限・ディスク障害) | `(unavailable: cache file unreadable - <ExceptionClassName>)` |
| 個別パラメータキーの欠落 (旧バージョンキャッシュ等) | 該当トークンのみ `?` にフォールバック (`threshold=?` 等)、他は表示 |

出力例 (JSON 破損ケース):

```text
Cache hit: detection params from .detection_cache.json
  (unavailable: cache file is not valid JSON)
Detected 8 match(es) in recording.mkv (2:50:28) (cached)
  ...
```

verbose モードの UX 目的 (= 情報取得) を優先する設計。silent return だと「verbose が効いていない」と誤認する恐れがあるため、ヘッダは常時 emit する (#380 review)。

### 検知フェーズの進捗バー (#368 / #393)

検知パイプラインは 3 フェーズに分かれ、それぞれ独立した進捗バーを 1 行ずつ表示する:

| バー | フェーズ | 進捗単位 |
| --- | --- | --- |
| `Detecting` | Pass 1 の全区間粗スキャン | 推定サンプル数 |
| `Refining` | Pass 2 の暗転候補精密計測 | プローブ件数 |
| `Scorebar` | 暗転の in_match / non_fl 分類 | 対象領域数 |
| `Splitting` | ffmpeg `-c copy` による無劣化分割 | 出力マッチ数 |

各バーは前のバーが 100% 到達 → 改行して確定 → 次のバーが新しい行で開始する。過去のバーが `\r` で上書きされたり、単位切替で 100% → 99% に逆戻りしたりすることはない。

### verbose stats の内訳行 (#386 / #387 / #388)

検知完了後、verbose は以下の順でパイプライン統計を出力する:

```text
  Pass 1 (CPU): 3410 samples, 31 blackout frames (0.9%), 5m50s
  Pass 2: 18 regions refined, 1m03s
  Scorebar: 15 match_boundary, 2 in_match, 1 non_fl, 0m12s
  Filter: 15 candidates -> 8 matches
    6 dropped (below min_match_duration)
    1 dropped (other)
  masked L2 validation: 1 segment(s) dropped (below quorum)
  masked L2 zero-gap merge: 1 pair(s) merged (flank flicker split)
  + 1 unknown match (録画途中試合)
  Splitting: 9 matches, 1m02s
```

上記の `masked L2` 行は **masked fallback 採用 run のみ表示**され、`Timeline (vtuber)` / `V3:` 行は **`--vtuber` 採用 run のみ表示**される (OBS 通常 run では出力されない)。

| 行 | 内容 |
| --- | --- |
| `Pass 1` | Pass 1 のサンプル数・暗転フレーム数・所要時間 |
| `Pass 2` | Pass 2 精密計測の region 数・所要時間 (#366) |
| `Scorebar` | Scorebar 分類 (match_boundary / in_match / non_fl / unknown) のカウントと所要時間 (#386) |
| `Filter` | Scorebar 通過後の候補数 → 最終 match 数。`below_min_match_duration` / `pre_match_leading` / `other` が 0 より大きい場合のみ内訳を追加出力 (#388)。masked fallback 採用 run では Filter 後に Layer 2 validation (drop/merge) が match 数をさらに変更する。録画途中で開始 / 終了する `unknown` 試合 (Detected には含まれるが Filter "kept" には含まれない) がある場合、内訳の直下に `+ N unknown match (録画途中試合)` 行を出力 (#433) |
| `masked L2 validation` | masked fallback 採用 run のみ。`_validate_match_segments` が 15-probe at-anchor quorum (>=2) 判定で除去した segment 数 (#822) |
| `masked L2 zero-gap merge` | masked fallback 採用 run のみ。flank flicker 由来の零ギャップ隣接 validated ペアをマージした件数 (#822) |
| `Timeline (vtuber)` | `--vtuber` 採用 run のみ。V1 scan のプローブ総数と V0 anchor confidence を表示。例: `Timeline (vtuber): 1450 probes, anchor conf 0.62` (#895) |
| `V3: ... gaps tested` | `--vtuber` 採用 run のみ。V3 gap 裁定の tested / merged / peek-overridden 件数と V4 dropped / low-confidence 件数を表示。例: `V3: 3 gaps tested, 1 merged, 0 peek-overridden; V4: 0 dropped, 0 low-confidence` (#895) |
| `Splitting` | 分割フェーズの match 数・所要時間 (#387) |

`Filter` セクションは候補数がゼロかつドロップがゼロの場合 (whole-video fallback により match が生成されたケース) は出力を省略する。`dropped (below min_match_duration)` は **セグメント長が `min_match_duration` に満たなかった数**、`dropped (other)` は短尺動画の whole-video 候補不適合等の残余カウント。`in_match` / `non_fl` はここに含まれず、上の Scorebar 行がそのカウントを担う (重複防止)。

### metadata.json

分割結果の機械可読な記録。外部ツールやスクリプトから参照可能。L4 (former L3, メタデータ化) のパイプラインはこのファイルを入力にする（`detect` / `split` / `indicators` が `indicator_layout` / `indicator_status` / `events` を書く）。**フィールド構造の正は `schemas/metadata.schema.json`** であり、互換性の扱いは `schema_version` と migration (`crates/allaganeye-core/src/detection/migrations.rs`) で定める（[metadata-spec.md](metadata-spec.md) 参照）。

**キーフレーム精度の注意点**: `split` は `ffmpeg -c copy` で再エンコードなしに分割する。このため各 match の `start_time` / `end_time` は元動画のキーフレーム位置に丸められ、検知された boundary とは最大でキーフレーム間隔 (OBS 録画で通常 2 秒) 程度ずれうる。従来 `note` フィールドに埋めていた文言はスキーマから取り除き、本仕様書の説明に移した (#463)。

**スキーマ契約の総論**は [`docs/metadata-spec.md`](metadata-spec.md) を参照。生成契約・書き込み方針・GUI 編集契約・`metadata.original.json` policy・手動編集シナリオ・将来拡張が集約されている。

**トップレベル:** (`schemas/metadata.schema.json` の全 16 field を掲載。フィールドごとの詳細契約は [`docs/metadata-spec.md`](metadata-spec.md) が正)

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `schema_version` | string | metadata スキーマの版数 (現行 `"1"`)。欠落は v1 として読む (#515) |
| `source` | string | 入力動画のファイルパス |
| `source_duration` | float | 入力動画の総再生時間（秒） |
| `source_duration_display` | string | 総再生時間の表示形式（MM:SS or H:MM:SS） |
| `source_fps` | float | 入力動画のフレームレート。存在する場合は必ず float (省略可能、pre-0.2.0 legacy metadata.json では欠落する場合があり、読み込み側は欠落時 DEFAULT_FPS=60 で補完する) |
| `detected_at` | string | 検知パイプライン開始直前のタイムスタンプ (`detection_started_at` と同値、後方互換のため維持、UTC ISO 8601 秒精度、`Z` 終端、例: `"2026-04-19T12:34:56Z"`)。`run_split` 開始直後に生成し、キャッシュヒット時も本ランの生成時刻を記録する |
| `detection_started_at` | string | 検知パイプライン開始直前のタイムスタンプ (#586)。`detected_at` と同値。新規書き込みは ✓ / 読み込み時は欠落許容 (legacy metadata.json)。`--from-metadata` 経路は元 metadata の値を pass-through |
| `detection_completed_at` | string | metadata.json 書き込み直前のタイムスタンプ (#586)。GUI CompleteScreen が `completed - started` で「所要」を表示。新規書き込みは ✓ / 読み込み時は欠落許容。`--from-metadata` 経路は元 metadata の値を pass-through |
| `detection_params` | object | 検知パラメータのスナップショット（下表） |
| `matches` | array | 検出された試合セグメント |
| `gaps` | array | 試合間の有意なギャップ（>=5分） |
| `warnings` | array | 検知時の警告エントリ (#518)。新規検知では常に空配列、`--from-metadata` 経路では元 metadata の値を preserve する (#805 段階1) |
| `system_info` | object | 検知実行環境の記録 (#591)。GPU vendor は export のエンコーダ選択に使われる |
| `brightness_samples` | object | GUI タイムライン描画用の輝度サンプル (#569) |
| `capture_regions` | object | 解決された検出 ROI とその縮退 provenance (#810) |
| `minimap_regions` | array | `minimap` コマンドが書き戻すエリアマップ切抜き領域 (#481) |
| `indicator_layout` | object | KO / ASSIST の探索領域（アンカー位置とスケール、#1106 / #1141）。意味は [metadata-spec.md](metadata-spec.md) を参照 |
| `indicator_status` | string enum | KO / ASSIST ステージの結果 (`detected` / `skipped` / `failed`、#1141)。`events[]` が無いときに「未実行 / 設定 OFF / 失敗」を区別する。欠落は旧 writer |
| `events` | array | L4 の KO / ASSIST イベント列 (#127)。形は §indicators コマンドを参照 |

**matches[]:**

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `index` | int | 1始まりの試合番号 |
| `start_time` | float | 開始時刻（秒） |
| `end_time` | float | 終了時刻（秒） |
| `start_display` | string | 開始時刻の表示形式 |
| `end_display` | string | 終了時刻の表示形式 |
| `duration` | float | 試合時間（秒） |
| `duration_display` | string | 試合時間の表示形式 |
| `type` | string | セグメントの種別（`"fl_match"` / `"unknown"`） |
| `output_file` | string | 出力 MP4 のファイル名（`metadata.json` と同じディレクトリからの相対、例: `match_001.mp4`）。区切りを含む場合も POSIX 区切り (`/`) で記録される。`-o` に何を渡しても値は変わらない ([#934](https://github.com/Idios/kobutachan-allaganeye/issues/934)。それ以前は `split -o <絶対パス>` が絶対パスを書いており、detect の書式と食い違っていた) |

**gaps[]:**

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `start_time` | float | ギャップ開始時刻（秒） |
| `end_time` | float | ギャップ終了時刻（秒） |
| `start_display` | string | ギャップ開始時刻の表示形式 |
| `end_display` | string | ギャップ終了時刻の表示形式 |
| `duration` | float | ギャップ時間（秒） |
| `duration_display` | string | ギャップ時間の表示形式 |

**detection_params:**

検知実行時の設定スナップショット。`.detection_cache.json` の `params` と重複するキーは同一値になる（互換性のため）。

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `sample_interval` | float | 実効サンプリング間隔（秒）。長時間動画では `_auto_sample_interval` によってユーザー指定値から自動調整された値。`.detection_cache.json` の `params.sample_interval` と同じ値 |
| `blackout_threshold` | float | 暗転検知の輝度閾値（0-255） |
| `min_match_duration` | float | 最小試合時間（秒） |
| `min_blackout_duration` | float | 最小暗転時間（秒） |
| `no_audio` | bool | 音声ベースの境界昇格 (Fanfare スキャン) を無効化したか |
| `use_gpu` | bool \| null | GPU 検知の指定値。`null` は CLI で `--gpu` を指定せずコーデック自動選択に任せたことを示す |
| `workers` | int \| null | 並列ワーカー数の指定値。`null` は auto (`_resolve_workers` が実装の cap で解決) を示す |
| `vtuber` | bool | VTuber timeline 検出 (`--vtuber`) を使用したか。`false` は OBS/masked path の bit-exact 動作を示す |
| `masked` | bool | masked-OBS fallback (`--masked`) を要求したか |
| `masked_fallback_used` | bool | masked fallback が実際に採用されたか (auto-trigger 含む、`masked` flag と乖離しうる) |

## detect コマンド

検知のみ実行し `metadata.json` を生成する (#463)。`split` コマンドから検知部分だけを分離したもので、GUI (L2a) が検知結果を編集する前段として使う想定。`split --from-metadata` と対で使い、検知と分割を分離運用できる。

### 構文

```bash
allaganeye detect <video_path> [OPTIONS]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `video_path` | Yes | 入力動画ファイルのパス（MP4/MKV/AVI/MOV） |

### オプション

`split` と概ね同じオプションセットだが、`--dry-run` は存在せず (detect 自体が "dry-run 相当" のため)、`--progress-format` は detect 固有 (GUI wrapper 用、#569)。

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `-o`, `--output-dir` | `./output` | 出力ディレクトリ (`metadata.json` の配置先) |
| `--sample-interval` | `1.0` | フレームサンプリング間隔（秒） |
| `--blackout-threshold` | `15.0` | 暗転検知の輝度閾値（0-255） |
| `--min-match-duration` | `300.0` | 最小試合時間（秒） |
| `--min-blackout-duration` | `3.0` | 最小暗転時間（秒） |
| `--workers` | auto | 検知の並列ワーカー数 |
| `--gpu` / `--no-gpu` | auto | GPU 強制 / CPU 強制 (排他) |
| `--gpu-vendor` | `auto` | 使用する GPU vendor を明示指定 (`auto` / `nvidia` / `amd` / `intel`)。split と同仕様 |
| `--no-cache` | `false` | キャッシュ無視で再検知 |
| `--vtuber` | `false` | VTuber 配信録画向け timeline 検出を有効化 (split と同仕様、#895) |
| `--keep-trailing` | `false` | post-match trailing の flagging を skip し通常 match として保持 (#805 段階2、default は flag して MP4 除外・metadata 保持) |
| `--masked` | `false` | チャット欄マスク録画向けの mask-free 領域自動検出 + 再検知。split と同仕様 |
| `--indicators` | `true` | KO / ASSIST の検出を同じ detect に内蔵し、境界と `indicator_layout` / `events[]` を **1 回の atomic write** で書く (#1141)。**既定は ON** (`--no-indicators` で skip)。失敗時は `warnings[]` に `indicators_failed` を記録し境界の結果は保持する。検知キャッシュ hit + 既存 metadata に結果があれば走査を省く。結果は `indicator_status` (`detected` / `skipped` / `failed`) に記録する |
| `-v`, `--verbose` | `false` | 詳細出力 |
| `-q`, `--quiet` | `false` | 進捗出力抑制 |
| `--progress-format` | `text` | 進捗の出力形式。`text` は click progress bar + typer ステータス行、`json` は stdout に 1 行 1 JSON (`phase` / `completed` / `total` / `elapsed_s`) を emit し人間可読出力を全抑制する (Tauri GUI wrapper 用、#569)。`--indicators` 指定時は `phase: "indicators"` の行が追加され、`completed` / `total` は**走査済み / 総尺の秒** (端数切り捨て)、`eta_s` は推定残り秒 (#1141)。`text` / `json` 以外は exit 5 |

> **内部オプション注記（`#1107` L5 OBS プラグイン用、非公開）**: `detect` は隠し引数 `--live-samples <PATH>` を受理する。標準経路（`--masked` / `--vtuber` 未指定）で `schema_version: 1` の JSON（`{"schema_version": 1, "samples": [[t_s, brightness], ...]}`、上限 16 MiB）が妥当な場合に Pass 1 粗スキャンだけを置き換え、Pass 2 精密計測・スコアバー判定・`post_match`・`brightness_samples` 出力は通常経路をそのまま実行する。ファイル欠損・破損・サイズ超過・スパース時、および `--masked` / `--vtuber` 併用時は通常の Pass 1 走査へ自動でフォールバックする。

### 出力

- `<output_dir>/metadata.json` のみ (MP4 ファイルは生成されない)
- `<output_dir>/.detection_cache.json` — `split` と共有する検知結果キャッシュ

`matches[].output_file` は `match_001.mp4`, `match_002.mp4`, ... のプレースホルダ名 (相対パス)。後続の `allaganeye split --from-metadata` がこの名前で実際の MP4 を生成する。

### Exit Codes

`split` と同じ (0 / 1 / 2 / 3 / 4 / 5)。

### 典型的な使用例

```bash
# 検知のみ (GUI と連携する場合の前段)
allaganeye detect recording.mkv -o output/

# GUI で metadata.json を編集後、分割のみ実行
allaganeye split --from-metadata output/metadata.json -o output/

# あるいは従来通りの一気通貫 (後方互換)
allaganeye split recording.mkv -o output/
```

## export コマンド

detect/split が生成した `metadata.json` をもとに、N 並列で試合 MP4 を書き出す (#761)。

### 構文

```bash
# 通常モード (metadata.json をディスクから読み込む)
allaganeye export <metadata_path> --output-dir DIR [--codec copy|h264]
                                  [--concurrency N] [--name-pattern PATTERN]
                                  [--quiet|--json] [--include I,J,K] [--exclude I,J,K]

# stdin モード (GUI subprocess が in-memory 編集済み metadata を渡す場合)
echo '<metadata-json>' | allaganeye export --stdin [...]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `metadata_path` | `--stdin` と排他 | detect/split が生成した `metadata.json` のパス |
| `--stdin` | `metadata_path` と排他 | stdin から metadata JSON を読み込む (GUI subprocess モード。未保存 in-memory 編集 + filePath が null の sample mode に対応) |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `-o DIR` / `--output-dir DIR` | (必須) | 出力先ディレクトリ (省略不可) |
| `--codec copy\|h264` | `copy` | `copy` (FFmpeg `-c copy`、無劣化分割) または `h264` (NVENC / QSV / AMF / libx264 で再エンコード) |
| `--concurrency N` | SKU テーブル値 | 自動決定された同時 export スロット数を **N 以下に絞る** (上限のみ。実装は `slots[:N]` で、**スロット数を増やすことはできない**。SKU テーブル未収録の NVIDIA GPU など自動決定値が 1 の環境では `--concurrency 2` を指定しても 1 スロットのまま警告なく実行される。増やす場合は下記 §env override の `ALLAGANEYE_EXPORT_CONCURRENCY` を使う)。自動決定値のデフォルト (`enumerate_h264_encoders` が返す値: RTX 5090 → 3、RTX 4090/4080/4070 → 2、RTX 4060 / 不明 NVIDIA → 1、QSV / AMF / libx264 → 1)。**`--codec copy` 時は本フラグより先にスロットが 1 に切り詰められるため無効** — 再エンコードしない `-c copy` を並列化してもディスク I/O を奪い合うだけでスループットが上がらないため (`crates/allaganeye-cli/src/commands/export.rs`) |
| `--name-pattern PATTERN` | `{idx:03}_{type}_{start}.mp4` | 出力ファイル名テンプレート。使用可能トークン: `{idx}` / `{idx:03}` / `{type}` / `{start}` (MM-SS 形式。1 時間以上の場合は H-MM-SS、例: `1-23-41`) / `{date}`。**以下のいずれかに該当すると 1 件も書き出さずに ffmpeg 起動前に exit 5**: (a) 展開・解決後のパスが `--output-dir` の外 / `--output-dir` 自身を指す (b) 元動画 (`source`) に解決する (c) 2 つ以上の match が同一ファイルに解決する (d) **Windows で**解決後パスのファイル名/ディレクトリ名の成分に `:` が含まれる (ドライブ文字の `:` は対象外。POSIX では `:` は正当なファイル名文字なので拒否しない)、または `--name-pattern` の展開結果の成分が末尾のドット / 空白で終わるか、`.` / `..` 以外のドットや空白だけの要素を含む (Windows が開くときに取り除き別名と衝突するため。ae-eval5 runner-05) (e) OS がパスとして解決できない (不正文字 / NUL / 存在しないドライブ等で `Path.resolve()` が `OSError` / `ValueError`)。(f) 展開結果のファイル名が一時ファイルの命名規則 `.allaganeye-part.<名前>.<12桁hex>.part<suffix>` に一致する（書き出し中の一時ファイル用の予約名）。(a)(b) の判定はパターン文字列ではなく解決後のパスで行うため、`..` / 絶対パス / ドライブ相対パスを含んでいても解決結果が `--output-dir` 内に収まるものは通る (#930)。(c) は `{idx}` / `{idx:03}` を含めれば回避でき、同一性は OS がファイルを開くときの規則に畳んで比較するので、文字列としては異なるのに同じファイルを指す名前 (Windows が無視する大文字小文字違い・末尾のドット/空白、および `..` を含むパス) も捕まる (#938)。(d) は NTFS 代替データストリーム指定と解釈され `:` より前のファイルに書き込まれるため。なお `{type}` は `metadata.json` の値をそのまま使う (GUI で編集可能) ため、CLI 引数だけでは防げない混入経路がある |
| `--include I,J,K` | (すべて対象) | metadata の `matches[].index` (**1 始まり**) と照合する match フィルタ (カンマ区切り)。`--exclude` との併用時は `include - exclude` が有効集合 |
| `--exclude I,J,K` | (なし) | metadata の `matches[].index` (**1 始まり**) と照合する除外フィルタ (カンマ区切り)。`type_override == "skip"` の match は本フラグに関係なく常に除外。`post_match: true` の match も無条件除外 (`--include` 指定でも MP4 化されない、#805 Phase 1 契約) |
| `--quiet` | `false` | 進捗出力を抑制 (success/error 行は stderr に出力される)。`--json` と排他 |
| `--json` | `false` | stdout に JSON Lines を emit する (GUI subprocess wire protocol)。`--quiet` と排他 |

### NVENC engine 数プローブ

`--codec h264` 指定時、**NVENC が primary encoder に選択された場合のみ** `enumerate_h264_encoders` が `metadata.json` の `system_info.gpu` (GPU モデル名リスト) を SKU テーブルで参照し、並列スロット数を決定する。

| GPU モデル | NVENC engine 数 | 出典 |
| --- | --- | --- |
| RTX 5090 | 3 | NVIDIA 公式 spec |
| RTX 5080 / 5070 / 4090 / 4080 / 4070 | 2 | NVIDIA 公式 spec |
| RTX 5060 / 4060 | 1 | NVIDIA 公式 spec |
| 不明 NVIDIA | 1 (保守的 default) | `_DEFAULT_NVENC_COUNT` |
| AMD AMF / Intel QSV / libx264 fallback | 1 | (NVENC probe は実行されない) |

#### SKU テーブルでカバーされない NVIDIA カードの挙動

以下のカードは SKU テーブルにないため `_DEFAULT_NVENC_COUNT = 1` にフォールバックする:

- **Consumer Pascal/Turing/Ampere** (GTX 10x0 / 16x0 / RTX 20x0 / 30x0): 全て NVENC engine = 1 のため **default=1 で正しい**。性能上の問題なし
- **Workstation Ampere** (RTX A4000 / A5000 / A6000 等): 実際は **NVENC engine = 2** だが default=1 で起動 → 性能を活かせない (under-utilization)。`ALLAGANEYE_EXPORT_CONCURRENCY=2` で env override すると 2 並列実行可能
- **Datacenter** (Tesla T4 / A100 / H100 / L4 等): T4 は 1 engine、A100 は 3、H100 は 3。default=1 で起動 → env override 推奨
- **Quadro Turing pro** (Quadro RTX 6000 / 8000): NVENC engine = 2、同上

#### NVENC engine 数の動的取得について

NVIDIA は **NVENC engine 数を直接公開する API を持たない** (`nvidia-smi` の session count は engine 数ではなく同時 session 上限のみ; NVML / NVENC SDK も同様)。そのため SKU テーブル + env override 方式を採用している (#761)。新しい GPU 世代がリリースされたら本テーブルを更新する。

#### env override

環境変数 `ALLAGANEYE_EXPORT_CONCURRENCY` を設定するとすべての SKU テーブル値を上書きする。用途:

- **Contention 回避**: OBS 等の他プロセスが NVENC engine を占有 → `(engine 数 - 使用中)` に設定して timeshare 低速化を回避
- **Under-utilization 解消**: SKU テーブル未カバーの workstation/datacenter カードで実際の engine 数に合わせる (例: A6000 なら `=2`、H100 なら `=3`)
- **保守的に動かす**: `=1` 指定でレガシー sequential 動作 (デバッグ時)

```bash
# RTX A6000 (NVENC 2 engine) で 2 並列実行
ALLAGANEYE_EXPORT_CONCURRENCY=2 allaganeye export <metadata.json> --codec h264

# H100 (NVENC 3 engine) で 3 並列
ALLAGANEYE_EXPORT_CONCURRENCY=3 allaganeye export <metadata.json> --codec h264

# OBS 録画中 (1 engine 占有) で RTX 5090 を 2 並列に下げる
ALLAGANEYE_EXPORT_CONCURRENCY=2 allaganeye export <metadata.json> --codec h264
```

**非 NVIDIA 環境への影響なし**: `probe_nvenc_engine_count` は NVENC が primary encoder に選ばれた時のみ呼ばれる。AMD / Intel / CPU のみのユーザーには SKU テーブルは参照されない (常に 1 slot)。

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 全 match 成功 (exclude された match を除く) |
| 1 | 1 件以上の match が失敗 (部分失敗または全失敗) または予期せぬ例外 |
| 2 | 入力エラー (metadata 読み込み失敗 / JSON 不正 / `source` フィールド欠落 / `--concurrency <= 0` 等の引数不正)。出力ディレクトリは不在でも自動作成されるため exit 2 にはならない |
| 3 | ffmpeg / IO エラー (VideoProcessingError 等の `AllaganEyeError` を exit code にマッピング) |
| 5 | 設定値不正 (ConfigValidationError 等の `AllaganEyeError` を exit code にマッピング)。`--name-pattern` の拒否条件 (`--name-pattern` の表 a〜f: `-o` の外 / `-o` 自身 / 元動画 / 2 match が同一ファイルに解決 / 解決不能パス / Windows の `:`・末尾のドットや空白・`.`/`..` 以外のドットや空白だけの要素 / 一時ファイルの予約名) もここ (#930 / #938)。出力フォルダを作成できない場合も **exit 5**（`--json` では `{"type":"error","message":"..."}` 行） |
| 130 | SIGINT (Ctrl+C) によるキャンセル |

書き出しは同じフォルダの一時ファイル `.allaganeye-part.<名前>.<12桁hex>.part<suffix>` へ行い、成功時だけ `os.replace` で最終名へ置き換える（失敗・中断で既存の完成品を壊さない）。GUI で中断した場合は、CLI が通知した一時ファイルを即座に削除する（使用中などで残った場合も削除してよい）。同じフォルダで次回書き出すと、1 時間より古い `.allaganeye-part.` 接頭辞の通常ファイルを自動掃除する（入力動画と書き出し先そのものは OS file identity で保護し、シンボリックリンク・ディレクトリ・未来 mtime は対象外、#1132 / #1230）。Windows の長いパス（`\\?\` 付き絶対パス）にも対応し、ファイル名 1 コンポーネントが 255 UTF-16 単位を超える場合はエンコード前に止める。

### Wire protocol (`--json` モード)

stdout の各行は JSON オブジェクト 1 件:

- `{"type":"partial","match_index":N,"path":"..."}` — `ffmpeg` 起動直前に通知する予約済み一時ファイル（`.allaganeye-part.*`）の絶対パス（POSIX `/` 区切り）。GUI が中断時の即時削除に使う
- `{"type":"progress","match_index":N,"percent":P,"stage":"encoding"|"done"}`
- `{"type":"fallback","match_index":N,"fallback_from":"h264_nvenc","fallback_to":"libx264","message":"..."}`
- `{"type":"result","match_index":N,"output_path":"...","duration_ms":N,"encoder_used":"h264_nvenc"|"libx264"|...}`
- `{"type":"error","match_index":N,"error_kind":"...","error_message":"...","error_hint":null|"..."}` — 1 match 失敗
- `{"type":"error","message":"..."}` — 計画段階の失敗（exit 2 / 5 の直前に 1 行だけ出す。`match_index` を持たない。`export` / `minimap` / `clips` の `--json` で共通、ae-eval6 runner-04）
- `{"type":"summary","success":N,"failure":N,"skipped":N,"cancelled":bool}` (常に最終行)

## minimap コマンド

> **用語**: 「minimap」はコマンド名・オプション名で使う通称。実体は**エリアマップ window**（フロントライン戦場全体図を示す半透過 overlay）であり、HUD 右上などに表示される円形ナビゲーションマップではない。

`metadata.json` を入力に、試合ごとのエリアマップ window 領域を検出・切り抜いた MP4 を出力する (#481)。

2 つの動作モードを持つ:

- **提案モード** (`--region` 未指定): 領域を自動検出して `--region X,Y,W,H` 形式で提案を表示する。エンコードは行わず常に exit 4 で終了する。提案は best-effort（出た提案は信頼できるが、出ないことがある）
- **crop モード** (`--region X,Y,W,H`): 指定座標で全対象試合を切り抜き H.264 MP4 を出力する。エンコード前に `minimap_regions` を `metadata.json` へ atomic write-back する。NVENC 選択時は `-vf crop` フィルタが GPU frame を CPU に渡すため zero-copy 不可となり、`-hwaccel cuda` 単独 (auto-download) で NVDEC decode + CPU crop + NVENC encode する (#899、`_DECODE_HWACCEL_ARGS_FILTERED`)。書き出しは一時ファイル `.allaganeye-part.<名前>.<12桁hex>.part<suffix>` へ行い成功時のみ `os.replace` で公開し、GUI で中断した場合は CLI が通知した一時ファイルを即座に削除する（使用中などで残った場合も削除してよい）。中断などで残った 1 時間より古い `.allaganeye-part.` 接頭辞の通常ファイルは同じフォルダの次回書き出しで自動掃除する（入力動画と書き出し先そのものは OS file identity で保護し、シンボリックリンク・ディレクトリ・未来 mtime は対象外、#1132 / #1230）

### 構文

```bash
# 提案モード (領域検出のみ、exit 4)
allaganeye minimap <metadata.json>

# crop モード (指定領域で切り抜き、H.264 encode)
allaganeye minimap <metadata.json> --region X,Y,W,H [-o DIR] [--include I,J,K]
                  [--exclude I,J,K] [--name-pattern PATTERN] [--quiet]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `metadata_path` | Yes | `allaganeye detect` / `allaganeye split` が生成した `metadata.json` のパス |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `--region X,Y,W,H` | (なし) | 切り抜き領域をピクセル座標で指定（左上原点）。省略時は提案モードになる |
| `-o DIR` / `--output-dir DIR` | `<metadata dir>/minimap/` | 出力 MP4 の書き出し先ディレクトリ |
| `--include I,J,K` | (全試合) | 対象 match index（`matches[].index`、**1 始まり**）をカンマ区切りで指定。`--exclude` との併用時は `include - exclude` が有効集合。`post_match` 試合は `--include` 指定時も常に除外 |
| `--exclude I,J,K` | (なし) | 除外する match index（`matches[].index`、**1 始まり**）をカンマ区切りで指定。提案モード・crop モードの双方に適用される。GUI (MinimapScreen) は非選択試合を本フラグで渡す (#893、argv の正は [system-architecture.md](system-architecture.md) §2.3) |
| `--name-pattern PATTERN` | `{idx:03}_{type}_{start}_minimap.mp4` | 出力ファイル名テンプレート。使用可能トークン: `{idx}` / `{idx:03}` / `{type}` / `{start}` (MM-SS 形式。1 時間以上の場合は H-MM-SS) / `{date}`。**拒否条件は export の同名オプションと同一 (a〜f)**（`-o` の外 / `-o` 自身 / 元動画 (`source`) / 2 つ以上の match が同一ファイルに解決 / 解決不能パス / Windows の `:`・末尾のドットや空白・`.`/`..` 以外のドットや空白だけの要素 / 一時ファイルの予約名 `.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）。**判定は metadata write-back / mkdir / ffmpeg のいずれよりも前**に行うため、拒否時は `metadata.json` も更新されない。`-o` 省略時の基準は `<metadata dir>/minimap/` (#930 / #938) |
| `--quiet` | `false` | 進捗出力を抑制する |
| `--json` | `false` | JSON Lines モードで stdout に出力（GUI subprocess 用）。`metadata_path` は stdin ではなく positional 引数として渡す。各行の形式は [output-spec.md §「minimap コマンド出力」](output-spec.md) を参照 |
| `--expected-mtime MS` | (なし) | crop モード書き込み前の CAS guard。`metadata.json` の現在 mtime (Unix ms) を指定する。実 mtime と不一致なら **exit 6** で即終了（外部変更検知）。GUI の ConflictModal 検知に対応 |

### 対象試合の決定順序 (提案モード / crop モード 共通)

フィルタはモード分岐より前に評価されるため、`--include` / `--exclude` は提案モードにも効く (`crates/allaganeye-cli/src/commands/minimap.rs` の `run_minimap`):

1. `post_match: true` の試合を**無条件除外**（`--include` より優先、#805 Phase 1 契約）
2. `--include` 指定時は指定 index のみに絞る
3. `--exclude` 指定 index を除外する（`--include` との併用時は `include - exclude`）
4. `type_override == "skip"` の試合を除外
5. `edited.start_time` / `edited.end_time` が存在する場合はそちらを採用（`metadata.json` GUI 編集値を尊重）

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 全 match の crop 成功 |
| 1 | 1 件以上の match が encode 失敗（部分失敗含む）または予期せぬ例外 |
| 2 | 入力エラー（`metadata.json` 読み込み失敗 / `source` フィールド欠落等） |
| 4 | 提案モード正常終了（常に exit 4。crop なし） |
| 5 | `--region` 値不正（非整数 / 負値 / `W` か `H` が 16 未満 / フレーム境界越え等 ConfigValidationError）。`--name-pattern` の拒否条件（`--name-pattern` の表 a〜f）も同じ ConfigValidationError で exit 5 になる（判定は `minimap_regions` の write-back より前に行うため、拒否時は `metadata.json` も更新されない、#930 / #938）。出力フォルダを作成できない場合も **exit 5**（`--json` では `{"type":"error","message":"..."}` 行、ae-eval6 runner-04） |
| 6 | metadata write-back の CAS 衝突（`--expected-mtime` と実 mtime の不一致）。GUI が ConflictModal を表示する |
| 130 | SIGINT (Ctrl+C) によるキャンセル |

## indicators コマンド

`metadata.json` を入力に、KO / ASSIST インジケータの発生区間を検出して出力する
(#1106 作業項目 9)。検出に使った探索領域 (`indicator_layout`) と検出したイベント列
(`events`) は既定で `metadata.json` に write-back し、次回以降のキャリブレーションを
省略する (#1106 作業項目 5) とともに、結果を録画ごとに残す (#127)。write-back のとき
`indicator_status: "detected"` も同じ write に入れる（GUI が「未実行 / 詳細設定 OFF /
失敗」と区別できるようにするため、[metadata-spec.md](metadata-spec.md) §`indicator_status`）。

- 入力は `metadata.json`（`export` / `minimap` と同じ系譜）。試合区間と解決済み
  レイアウトの両方が metadata に載っており、両方を使う
- キャリブレーションは**試合区間内のフレーム**で行う（戦意値ゲージは試合中しか出ない）。
  試合が 1 つも無い metadata では動画全体から等間隔に抜く。`--region` を指定したときは
  キャリブレーションを行わず、その矩形をそのまま使う（`indicator_layout.source` = `"user"`）
- 走査は既定 **0.1 秒刻み**。連続 KO の更新は 0.15-0.35 秒間隔なので、それより粗いと
  取りこぼす ([design note](superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md) 4-9)
- 走査範囲は**動画全体**。`matches` はキャリブレーションのサンプリングと、各イベントへの
  `match_index` 注記に使う（試合境界外の検出も落とさずに返す）
- `BOOSTED!`（ドローン撃破による戦意値上昇）など未知の表示は既定で無視する
- `events[]` の形は `{ signal_id, timestamp, end, score, evidence, match_index }`。
  `allaganeye clips` が使うユーザー指定の `clip_start` / `clip_end` はこのコマンドの
  出力には含まれないが、write-back のときは `signal_id` + `timestamp` 一致で既存値を
  引き継ぐ（#1139）

### 構文

```bash
allaganeye indicators <metadata.json> [-o events.json] [--json]
                      [--interval 0.1] [--recalibrate] [--no-write]
                      [--expected-mtime MS] [--region X,Y,W,H]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `metadata_path` | Yes | `allaganeye detect` / `allaganeye split` が生成した `metadata.json` のパス |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `-o PATH` / `--output PATH` | (なし) | 検出結果を JSON ドキュメントとして書き出す（[output-spec.md §「indicators コマンド出力」](output-spec.md)） |
| `--json` | `false` | stdout に JSON Lines を出す（進捗 + 最終 `complete` 行）。人間向け summary は出さない |
| `--interval SEC` | `0.1` | 走査間隔（秒）。下限 `0.05`（20 Hz を超える走査は情報を増やさない）を下回るか、有限値（`NaN` / `inf`）でなければ **exit 5** |
| `--recalibrate` | `false` | `metadata.json` の `indicator_layout` を無視して再解決する |
| `--write` / `--no-write` | `--write` | 解決した `indicator_layout` と検出した `events` を `metadata.json` に write-back する（`events` は全件置換） |
| `--expected-mtime MS` | (なし) | write-back 前の CAS guard。`metadata.json` の現在 mtime (Unix ms) と不一致なら **exit 6**（GUI ConflictModal 対応） |
| `--region X,Y,W,H` | (なし) | **自動キャリブレーションをスキップ**し、指定した矩形を**ゲージバーの外枠**として使う（px）。バー幅から `scale`、左上からアンカー位置を逆算する（`layout_from_bar_region`）。想定外 HUD で自動解決が失敗する場合の fallback。`--recalibrate` と併用不可（exit 5）。不正な値（4 要素でない / 数値でない / 小さすぎる / アスペクト比が大きく外れる）は exit 5。注意: `scale` は指定矩形から逆算するので、矩形が実際のバーとずれていると走査のスケール許容（±5%、#1147）を外れて**取り逃しうる**。取り逃しが疑われるときは矩形を測り直すか `--recalibrate` で自動解決させる |
| `--gpu` | (なし) | **デコードをハードウェア化**する（NVIDIA = NVDEC/cuvid、AMD = D3D11VA、Intel = QSV。vendor 選択は `detect --gpu` と同じ表）。GPU 不在 / 未対応 codec / デコード失敗のときは **CPU に自動フォールバック**する（`GPU decode failed (...); falling back to CPU`）。出力（イベント列）は CPU デコードと同一であることを実測済み |

### 出力

人間向け summary（stdout）:

```text
KO: 1 / ASSIST: 2 (3 intervals)
  00:08:13 - 00:08:14  KO     score=0.80  (match 1)
  00:03:26 - 00:03:27  ASSIST score=1.00  (match 1)
```

時刻は**元録画先頭からの絶対時刻**を `hh:mm:ss` で出す（1 秒未満は切り捨て、保存値は
0.01 秒精度のまま。#127）。未知の `signal_id` は生の id をそのまま出す。

`--json` モード（stdout、JSON Lines）:

```json
{"type": "progress", "phase": "calibrating"}
{"type": "progress", "phase": "scanning", "layout": {...}}
{"type": "progress", "phase": "scanning", "processed_s": 30.0, "total_s": 944.0, "eta_s": 41.2}
{"type": "complete", "metadata": "...", "layout": {...}, "recalibrated": true, "events": [...], "wrote_metadata": true}
```

`eta_s`（#1140）は**推定残り秒**で、走査開始からの実測時間と走査済み秒数から
CLI 側が算出する（GUI はこれを表示するだけで再計算しない）。最初の進捗行は
`processed_s` が小さいため値が暴れることがあるので、**消費側は 0 以下の値を
無視する**こと。

人間向け出力では同じ行に `ETA hh:mm:ss` を付ける（例: `scanned 30s / 944s [ETA 00:04:01]`。実際の行は 2 スペースのインデントで始まる）。

`complete` 行の `events[]` は `-o` と同じ形（`signal_id` / `timestamp` / `end` /
`score` / `evidence` / `match_index`）。フィールドの意味は
[output-spec.md §「indicators コマンド出力」](output-spec.md) を参照。

エラー時は `{"type": "error", "message": "..."}` を 1 行出してから exit code を返す。

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 正常終了（イベント 0 件でも 0） |
| 1 | 一般エラー（レポート `-o` の書込み失敗など） |
| 2 | 入力エラー（`metadata.json` 不在 / 不正 JSON / `source` 不在 / `indicator_layout` の値不正 / `indicator_layout` から導出した探索領域がフレーム外） |
| 3 | ffmpeg / ffprobe エラー（動画を開けない / ffmpeg を起動できない等） |
| 4 | 探索領域を解決できなかった（キャリブレーション失敗）。**「イベント 0 件」とは区別する** |
| 5 | オプション値不正・書込み前の拒否（`--interval` が下限未満・非有限値 / `--region` の形式不正・極端なアスペクト比 / `--region` と `--recalibrate` の併用 / `-o` や `metadata.json.tmp` が入力を潰す先を指す） |
| 6 | metadata write-back の CAS 衝突（`--expected-mtime` と実 mtime の不一致） |
| 130 | SIGINT (Ctrl+C) によるキャンセル |

## clips コマンド

`metadata.json` の L4 イベント（`events[]`、#127）から、**前後マージン付きの切り抜き
クリップ**を書き出す（#135 / #1050 Phase A）。`allaganeye indicators` の実行が前提。

- 既定は **`--codec copy`（無劣化）**。キーフレーム境界に丸められるため、指定した秒数は
  最大 ~2 秒ずれる（L1 の分割と同じ性質）。**秒数を厳密に守りたいときは `--codec h264`**
- 束ね幅は **`max(gap, pre + post)` 秒**（既定 `max(0, 20) = 20`）。前後マージンを付けた
  区間が重なるイベントは 1 本のクリップにまとまる。`--gap` は、それより広くまとめたい
  ときだけ使う（既定 0）
- **イベント単位の範囲上書き**（`events[].clip_start` / `clip_end`、#1139）があれば、
  その区間を `--pre` / `--post` の代わりに使う。上書き区間は束ねの対象外
  （ユーザーが明示した範囲を隣のイベントと合成しない）。試合区間と交わらない上書きは
  無効として自動範囲に戻す（ae-eval5 N17）。`--rank` での扱い（ハイライト単位の包絡・
  包絡外イベントの note）は下の `--rank` を参照。GUI のプレビューから書き込む
- 前後マージンは `--pre` / `--post`（既定 10 秒ずつ）。束ね判定は
  `max(gap, pre + post)` なので、マージンを短くすると束ね幅も狭まる
- 範囲は**試合区間 `matches[i]` にクランプ**する。どの試合にも入らないイベント
  （`match_index: null`）は対象外で、件数を warning に出す（イベント自体は metadata に残る）
- 切り出し元は `metadata.source`（元録画）。分割 MP4 の有無に依存しない
- 出力は `export` と同じ並列実行 / encoder fallback / path sandbox を共有する
- **既存ファイルは既定で置き換えない**（`--overwrite` で明示的に許可）。失敗した再実行が
  前回のクリップを壊さないようにするため。書き出しは同じフォルダの一時ファイル
  `.allaganeye-part.<名前>.<12桁hex>.part<suffix>` へ行い、成功時だけ `os.replace`
  で最終名へ置き換える（`--overwrite` でも既存の完成品を先に truncate しない）
- 中断 (GUI の強制終了など) で一時ファイルが残ることがある。完成品ではないので
  削除してよい。同じフォルダで次に書き出すと、**1 時間より古い**ツール固有の
  一時ファイル（同じ接頭辞）は自動で掃除される（入力動画と書き出し先そのものは
  命名規則に一致しても消さない）
- Windows の長いパス（`\\?\` 付き絶対パス）にも対応する。最終パスは 260 文字を超えても
  書き出せるが、**ファイル名 1 コンポーネントが 255 文字（UTF-16 単位）を超える**場合は
  エンコード前に止めて per-clip の失敗（exit 1）にする。既存出力の確認・ロック検査・
  置換も同じパス変換を通すため、長いパスでも確認なしに上書きしない（ae-eval5 M1 / N7 / N8）
- 書き出し先の作成に失敗した場合（同名ファイルがある・権限がない等）は **exit 5** で
  理由とパスを出す（`export` / `minimap` も同じ扱い）
- `--event-index N` で **1 本だけ切り抜ける**（繰り返し可）。索引は `events[]` の
  1 始まりの位置で、束ねられた仲間のどれを指定してもそのクリップ全体を書き出す
  （GUI の「選択した 1 件だけ切り抜く」がこの経路を使う・#1131）。**クリップ番号は
  計画時のまま保つ**（1 から振り直さない）ので、同じイベントの再切り抜きは同じ
  ファイル名（自分の前回出力）に当たり、別のイベントのクリップを潰さない

### 構文

```bash
allaganeye clips <metadata.json> [-o DIR] [--pre SEC] [--post SEC] [--gap SEC]
                 [--codec copy|h264] [--resolution MODE] [--fps CAP]
                 [--digest] [--digest-name FILE] [--digest-order ORDER] [--keep-clips]
                 [--name-pattern PATTERN] [--concurrency N]
                 [--event-index N ...] [--rank] [--top N] [--window SEC]
                 [--expected-mtime MS] [--overwrite] [--json] [--quiet]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `metadata_path` | Yes | `allaganeye indicators` で `events` が書き込まれた `metadata.json`（`events` が無ければ **exit 2**） |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `-o DIR` / `--output-dir DIR` | `<metadata.json の親>/clips` | クリップの出力先 |
| `--pre SEC` | `10` | イベント開始の何秒前から切り抜くか（0 以上の有限値。不正は **exit 5**） |
| `--post SEC` | `10` | イベント終端の何秒後まで切り抜くか（同上） |
| `--gap SEC` | `0` | `max(gap, pre + post)` 秒を束ね幅にする。既定 0 では「前後マージン込みで重なる」イベントだけが束ねられるので、広くまとめたいときだけ上げる（0 以上の有限値） |
| `--codec MODE` | `copy` | `copy` = 無劣化（キーフレーム丸め）/ `h264` = 再エンコード（NVENC・QSV・AMF・libx264 を自動選択し、失敗時は libx264 へ fallback）。`copy` / `h264` 以外は **exit 5** |
| `--resolution MODE` | `original` | `--codec h264` 時の出力解像度（`original` / `1080p` / `720p` / `1080x1920`）。`1080p`・`720p` は拡大なし・アスペクト比維持（`force_divisible_by=2`）、`1080x1920` は縦長 9:16（上下ぼかし背景・前景拡大なし）。正方画素（`SAR 1:1`）前提。`--codec copy` と非 `original` の併用、または未知の値は **exit 5** |
| `--fps CAP` | `original` | `--codec h264` 時の出力 fps 上限（`original` / `60` / `30`）。`metadata.source_fps` が上限以下の場合（`60` で欠落・不正値の場合を含む）はフレーム重複を防ぐため `fps=` フィルタを省略し、適用時は `scale` / `split` の前段に配置する。`--codec copy` と非 `original` の併用、または未知の値は **exit 5** |
| `--digest` | `false` | 計画されたクリップを 2 段構成（Stage 1 並列セグメント生成・単一エンコーダ保証 → Stage 2 `concat -safe 0 -c copy -movflags +faststart`）で 1 本の MP4 に結合する。既定では一時セグメントと concat リスト（`.allaganeye-part.*.part.txt`）は公開後、`result` 行送信前に削除される。`--event-index` と併用可。0 件時は空ファイルを作らず **exit 0** |
| `--digest-name FILE` | `digest.mp4` | ダイジェスト出力ファイル名（`--digest` 必須）。トークンは `{date}`（UTC `YYYY-MM-DD`）/ `{codec}` / `{resolution}`（単一パス置換、未知トークンはそのまま残る）。パス区切り・非 `.mp4` 拡張子・空白/ドットのみのステム・255 UTF-16 単位超・`\0`/`\r`/`\n`・脱出・元動画上書き・予約一時名・Windows 禁止文字/制御文字/予約デバイス名・`--keep-clips` 個別クリップとの衝突は **exit 5** |
| `--digest-order ORDER` | `chronological` | ダイジェスト内の結合順（`chronological` / `score`、`--digest` 必須）。`clip.index` は振り直さない。`--rank` / `--top` 未指定の `score` では `metadata.highlights[]`（無い場合は `events[]` から既定窓 ±10 秒で算出）から最大スコアを算出して並べる。未知の値は **exit 5** |
| `--keep-clips` | `false` | `--digest` 実行時も個別クリップを削除せず残す（`--digest` 必須）。Stage 1 の単一エンコーダ照合・再エンコード完了後に公開および `result` 送信が行われる（個別クリップは既存どおり `+faststart` なし） |
| `--name-pattern PATTERN` | `clip_{idx:03}_{type}_{start}.mp4` | 出力名。トークンは `{idx}` / `{idx:03}` / `{type}` / `{start}` / `{date}`。`output-dir` の外へ抜ける名前 / 元動画と同じファイル / 衝突 / 解決不能パス / Windows の `:`・末尾のドットや空白・`.`/`..` 以外のドットや空白だけの要素 / 一時ファイルの予約名 (`.allaganeye-part.<名前>.<12桁hex>.part<suffix>`) は **exit 5**（export の `--name-pattern` の表 a〜f と同一） |
| `--concurrency N` | (なし = 全スロット) | `--codec h264` の並列数（1 以上。`copy` は常に 1） |
| `--event-index N` | (なし = 全クリップ) | `events[]` の **1 始まりの位置**を指定し、そのイベントを含むクリップだけ書き出す（繰り返し指定可。GUI の「選択した 1 件だけ切り抜く」用）。`--rank` / `--top` と併用すると、そのイベントを含む**ハイライト単位のクリップ**を rank の番号を保って書き出す（`--window` とは併用不可、**exit 5**）。1 未満は **exit 5**。どのクリップにも含まれない索引だけを指定すると 0 件（**exit 0**）で、原因（`events[]` の範囲外 / 無効なイベント / 試合外 / 上位 N に含まれない / 計画に含まれない）を区別して表示する |
| `--rank` | `false` | **1 ハイライト = 1 クリップ**で計画し（前後秒数を短くしても同じ見せ場が上位 N を 2 本食わない）、L6 のハイライトスコア降順に並べ替えて 1 から振り直す。並べ替えだけでなく計画も変わり、**`--gap` は使わない**。手動範囲（`clip_start` / `clip_end`）のイベントがそのハイライトにあれば、クリップを手動範囲の**包絡**（最初の開始〜最後の終了。複数あれば間も含む 1 本）に置き換える。包絡の外にある同じハイライトのイベント（手動範囲を持つイベント自身のイベント区間を含む）は書かず、件数と時刻を note で知らせる。同じ試合で重なるクリップは、**守る区間（イベント区間 / 手動範囲）の順に並べ、他のクリップに丸ごと包含されるクリップを除いた隣り合う組**を対象に、双方の守る区間を保てる境界（重なる部分の中点を守る区間の端で挟んだ秒数）で、分割前後の区間の和集合が変わらない（映像が失われない）ときだけ分ける。和集合が減る厳密な包含（内側が外側の途中で終わる）と守る区間の重なりは分けずに重なったまま残し、端が揃う包含・同一区間は和集合が変わらないため分ける。守る区間が 0 幅の組は境界を 1 センチ秒ずらすか分けない（イベント時刻の映像を含めるため）。隣り合わない組は分けない（映像は失われない）。手動範囲がなく守る区間が離れていれば重なりは残らない。`metadata.highlights[]` があればそれを使い、無い / 壊れている場合は `events[]` から既定窓 ±10 秒で計算する。`--rank` は `--window` と併用可。`--event-index` は `--top` と併用可（`--window` とは排他、**exit 5**） |
| `--top N` | (なし) | `--rank` 後の先頭 N 件だけ書き出す（`--rank` を含意）。N は 1 以上。**重なりを分けるのは選んだ N 本の中だけ**で、選ばないクリップのせいで上位クリップの前後や手動範囲は削られない。書き出せるクリップが N 未満なら N 件未満になり、その旨を note で出す（使えるイベントが無いハイライトは飛ばす）。既知の制限（`clip-plan-07`）: スコアと分割前の開始時刻がともに同点の単位がある合成入力では、`--top N` で選ばれる集合が全件 `--rank` の上位 N と食い違う場合がある |
| `--window SEC` | `10` | `events[]` からスコアを再計算するストリーク窓（0 以上の有限値、`--rank` を含意）。省略時は `metadata.highlights[]`、無ければ既定 ±10 秒 |
| `--expected-mtime MS` | (なし = 照合しない) | metadata.json の mtime (ms) を指定し、**読み取りの前後**で一致することを検証する read-time CAS。不一致なら計画せず **exit 6**（CLI は読み取り専用だが、`--event-index` が `events[]` の並び位置なので、表示後に外部で並びが変わると別のイベントを切り抜き得るため。GUI が `loadedMtimeMs` を渡す） |
| `--overwrite` | `false` | 既存の出力を置き換える（**既定は拒否**、既存ファイルがあれば **exit 5**）。置き換えは一時ファイルに書いてから成功時の `os.replace` で行うため、途中で失敗・中断しても前回のクリップは壊れない。置き換え先が他のアプリで開かれている / 読み取り専用のときはエンコード前に **exit 1**（`output.locked`、`ffmpeg_runner` の共通エラー） |
| `--json` | `false` | stdout に JSON Lines を出す（`export` と同じ wire 形状、`match_index` = クリップ番号） |
| `--quiet` | `false` | 進捗を抑制する（`--json` とは排他） |

### 出力

人間向け（stdout / stderr）:

```text
warning: 2 event(s) fall outside every match and were skipped (a clip range cannot be clamped to a match)
3 event(s) share a clip with other events
note: 1 event(s) in the same highlight fall outside the manual range of clip 001 and are not written (00:03:26)
[OK] clip 001 00:03:10-00:03:34 assist_ko 24.5s -> C:\out\clips\clip_001_assist_ko_03-10.mp4 (copy)
```

`--rank` のときは `score=` / `rank=` が付く（`--rank` なしの出力は従来どおり）。

```text
[OK] clip 001 00:08:13-00:08:38 assist_ko 25.0s -> C:\out\clips\clip_001_assist_ko_08-13.mp4 (copy) score=0.812 rank=1
[OK] clip 002 00:12:40-00:13:02 ko 22.0s -> C:\out\clips\clip_002_ko_12-40.mp4 (copy) score=0.744 rank=2
```

**番号の安定性**: `--rank` はスコア順に 1 から振り直すため、前回と別の名前になりうる。
既存出力がある場合は `--overwrite` が必要（既定は拒否、exit 5）。`--event-index` は
番号を振り直さない（同じイベントの再切り抜きは同じ名前になる）。

`--json` モードは `export` と同じ行（`partial` / `progress` / `result` / `error` / `fallback` / `summary`）を出す。
`match_index` は**クリップ番号**（1 始まりの計画順。`--event-index` で絞り込んでも
番号は飛んでよいので振り直さない）。`--digest` 時の Stage 2（結合・一時 concat リスト・
ロック検査）は `match_index: 0` で通知され、進捗は `stage: "concat"`、成功時は
`encoder_used: "concat_copy"` が返される（`--keep-clips` 無効時は Stage 1 の一時セグメントに対して
`result` 行を送信しない）。人間向け出力では Stage 2 が `[OK] digest <duration> -> <path> (<codec>[, <resolution>][, <fps>fps])` /
`[FAIL] digest -> <path>: <reason>` と整形される（括弧内は `original` と未適用の `fps` を省略）。
計画段階の失敗は `{"type":"error","message":"..."}` を 1 行出してから exit code を返す
（`--overwrite` 時の既存ダイジェスト `output.locked` 失敗は `match_index: 0` の `error` 行（`{"type":"error",...}`）+ `summary` を出力して **exit 1** で終了する）。

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 正常終了（クリップ 0 件でも 0） |
| 1 | 1 本以上のクリップまたはダイジェストの書き出しに失敗（`--overwrite` 時の `output.locked` を含む） |
| 2 | 入力エラー（`metadata.json` 不在 / `source` 不在 / `events` が無い / `source` 動画が見つからない） |
| 3 | ffmpeg / ffprobe エラー（全クリップが失敗した場合は 1） |
| 5 | 設定値不正（`--pre` / `--post` / `--gap` が負値・非有限 / `--codec`・`--resolution`・`--fps`・`--digest-order` が未知 / `--codec copy` と非 `original` の `--resolution`・`--fps` 併用 / `--digest` なしの `--digest-name`・`--digest-order`・`--keep-clips` / `--concurrency` < 1 / `--event-index` < 1 / `--name-pattern`・`--digest-name` がサンドボックス違反・衝突・非 `.mp4`・制御文字を含む / 既存出力があり `--overwrite` 未指定 / 出力フォルダを作成できない） |
| 6 | `--expected-mtime` と実 mtime の不一致（読み取り中に外部変更された場合も含む） |
| 130 | SIGINT（Ctrl+C）によるキャンセル |

## debug-brightness コマンド

フレーム輝度を CSV 出力する。暗転検知の閾値チューニング用。

### 構文

```bash
allaganeye debug-brightness <video_path> [OPTIONS]
```

### 引数

| 引数 | 必須 | 説明 |
| --- | --- | --- |
| `video_path` | Yes | 入力動画ファイルのパス（MP4/MKV/AVI/MOV） |

### オプション

| オプション | デフォルト | 説明 |
| --- | --- | --- |
| `--start` | `0.0` | 開始時刻（秒） |
| `--end` | 動画全長 | 終了時刻（秒） |
| `--interval` | `1.0` | サンプリング間隔（秒） |
| `--workers` | auto | 並列ワーカー数。auto の解決値は実装の cap に従う (正: `_resolve_workers` docstring) |
| `--roi-mode` | なし | ROI 分析モード。`scorebar`: スコアバー ROI の輝度・色情報を追加出力。`scorebar-detail`: セクション別の詳細情報も出力 |

### 出力形式

CSV 形式で stdout に出力。パイプやリダイレクトで利用可能。

```text
timestamp,brightness
0.0,12.3
1.0,245.6
2.0,8.1
```

| フィールド | 型 | 説明 |
| --- | --- | --- |
| `timestamp` | float | タイムスタンプ（秒、小数点1桁） |
| `brightness` | float | フレームの平均輝度（0.0-255.0、小数点1桁） |

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 正常終了 |
| 1 | 一般エラー |
| 2 | 入力ファイル不正 |
| 3 | FFmpeg / ffprobe エラー |
| 5 | 設定値不正（パラメータの範囲外等）。`--interval <= 0` は ConfigValidationError (exit 5) で即終了 |

`debug-brightness` は試合境界の判定を行わないため **exit 4 (`ErrorKind::Detection`) は発生しない** (`ErrorKind::Detection` の返却は `detect` / `split` / `minimap` の各コマンド実装のみ)。**exit 7 (同梱物欠損) も `allaganeye --version` の integrity 検査専用** (`crates/allaganeye-cli/src/cli.rs` の `run_version_integrity_check`) であり、本コマンドの実行経路では発生しない (#668、§グローバルオプション参照)。

### エラー表示 (#428 / #405 matrix v2)

`split` コマンドのエラーは `-v` / `-q` によって出力量が変わる。すべてのエラーは stderr に出力される (stdout は壊れたデータを残さないよう空のまま)。

| モード | 出力形式 (AllaganEyeError 系) | 出力形式 (予期せぬ例外) |
| --- | --- | --- |
| `-v` (19a) | `Error: <msg>` + `verbose_detail()` コンテキスト (ffmpeg stderr_tail 等) + full traceback | full traceback (``__cause__`` / ``__context__`` 含む) |
| default (19b) | `Error: <msg>` + `(Run with -v / --verbose for full details)` 1 行 hint (実際は 2 スペースインデント) | `Unexpected error: <exc>` + 1 行 hint |
| `-q` (19c) | `Error: <msg>` のみ | `Unexpected error: <exc>` のみ |

`debug-brightness` には `-v` / `-q` がないため、エラーは上表の default 形式に準じるが、**存在しないオプションを誘導しないよう -v hint は出さない** (対応オプションがない場合は `show_hint=False`)。

verbose モードでは `crates/allaganeye-cli/src/error_report.rs` が `verbose_detail()` の詳細コンテキストを stderr に出力する。典型的な利用者には情報量が多いため default / `-q` では詳細を省略する設計である。

出力例 (ffprobe 失敗 = 動画として読めないファイルを渡した場合 + `-v`):

```text
Error: ffprobe failed
  command: ...\ffprobe.EXE -v quiet -print_format json -show_format -show_streams broken.mp4
  return_code: 1
  stderr_tail:
```

> `stderr_tail` がこの例で空なのは、`probe_video` が ffprobe を `-v quiet` で起動して
> いるため (`crates/allaganeye-core/src/video/probe.rs`)。`command` / `return_code` / `stderr_tail` の
> 3 key は `ErrorKind::VideoProcessing` の `context` に入れた分がそのまま `verbose_detail`
> で描画される (`crates/allaganeye-core/src/error.rs`)。ffmpeg 側の失敗はこの 3 key ではなく
> メッセージ本文に stderr を埋め込む形が多い (例: `ffmpeg split failed for <name>: <stderr>`、
> `crates/allaganeye-core/src/video/splitter.rs`)。

出力例 (同じエラー / default):

```text
Error: ffprobe failed
  (Run with -v / --verbose for full details)
```

出力例 (同じエラー / `-q`):

```text
Error: ffprobe failed
```

### clap の option-parse error (#440 / PR #632)

`split` / `debug-brightness` 等のサブコマンド実行より前で発生する clap の引数解析エラー (例: `allaganeye -version` のような single-dash long-option typo) は AllaganEyeError 系の `-v` / `-q` 切替制御の対象外。`crates/allaganeye-cli/src/error_report.rs` の `suggest_long_option_hint` と `crates/allaganeye-cli/src/cli.rs` の `execute_cli` で捕捉し、標準メッセージに続けて `Did you mean --<name>?` ヒントを stderr に出力する。

`suggest_long_option_hint` が argv を走査し、`-` 始まり (`--` でない) かつ長さ >= 2 の token を `--<name>` として既知の long option と照合する。マッチしないときは hint を出さず、無関係な typo に誤導しないようにする。

出力例 (`allaganeye -version`):

```text
Usage: allaganeye [OPTIONS] COMMAND [ARGS]...
Try 'allaganeye --help' for help.

Error: No such option: -e
Did you mean --version?
```

> `-version` のような single-dash long-option typo は clap により未知の short option として解析エラーになる。`suggest_long_option_hint` は失敗した option 文字ではなく argv の token を走査するため、`Did you mean --version?` のヒントが出力される。

- 出力先: stderr (clap の標準エラー出力 + `suggest_long_option_hint` の hint 行)
- 終了コード: 2 (clap の引数解析エラー)
- `-v` / `-q` の影響なし (clap 解析経路 / AllaganEyeError 経路と独立)
- `debug-brightness` の clap 解析エラーも本経路を通る。`-v` / `-q` を持たないサブコマンドだが、hint 自体はサブコマンド固有の `-v` 案内を含まない (既知 long option 集合に `--version` 等のグローバル option が含まれるのみ)
