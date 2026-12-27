# Portable OBS Studio 33.0.3 自動 E2E テスト（Tier 3 / G12）

L5 OBS プラグイン（`obs-plugin/`）を、使い捨ての Portable OBS Studio `33.0.3` 上で自動検証する手順と合格条件を定める。実行主体は [`scripts/obs-e2e.mjs`](../scripts/obs-e2e.mjs)（Node.js 22 組込み `WebSocket` のみ使用、外部 npm 依存なし）である。

## 概要と Windows 主体の理由

OBS Studio 33.0 は Ubuntu 24.04 の公式サポート対象外であり、WSL2 の apt では 30.x 系しか取得できない。そのため Tier 3 の実 OBS 起動・録画・プラグインロード確認は Windows 拠点（Portable OBS `33.0.3`）で実行する。

## 前提セットアップ（Windows）

利用者が以下を順に実行して依存取得・ビルド・ステージングを完了させる。

```powershell
# 1. OBS Studio 33.0.3 / ソース / Qt6 依存を取得して import lib を生成
pwsh -File obs-plugin/scripts/Setup-Obs33Deps.ps1 -DepsRoot "$env:TEMP\allaganeye-obs-deps"

# 2. Rust CLI と OBS プラグインコア staticlib をビルド
cargo build --release -p allaganeye-cli -p allaganeye-obs-core

# 3. C++20 Qt6 シム DLL をビルド
cmake -S obs-plugin -B "$env:TEMP\allaganeye-obs-build" -A x64 `
  -DCMAKE_PREFIX_PATH="$env:TEMP\allaganeye-obs-deps\qt6" `
  -DOBS_SOURCE_DIR="$env:TEMP\allaganeye-obs-deps\obs-src\obs-studio-33.0.3-sources" `
  -DOBS_LIB_DIR="$env:TEMP\allaganeye-obs-deps\obs-libs" `
  -DOBS_CONFIG_INCLUDE_DIR="$env:TEMP\allaganeye-obs-deps\generated-include" `
  -DRUST_CORE_LIB="$PWD\target\release\allaganeye_obs_core.lib"
cmake --build "$env:TEMP\allaganeye-obs-build" --config Release

# 4. plugins\allaganeye-obs\ へステージング（allaganeye-obs.dll / data\manifest.json / allaganeye.exe / ffmpeg\）
```

`ffmpeg\` に同梱する BtbN LGPLv3 `n8.1.3` を配置すると、`scripts/obs-e2e.mjs` が合成動画生成と `ffprobe` 検証でその同梱バイナリを優先して使用する。

## 実行コマンドとオプション

```powershell
# 全 7 シナリオ（G12 スイート）を実行
node scripts/obs-e2e.mjs --suite --encoder nvenc

# 単一シナリオを実行
node scripts/obs-e2e.mjs --case option3b_hybrid --encoder nvenc

# 録画なしの起動・非レガシーロード・Vendor 入力検証のみを実行
node scripts/obs-e2e.mjs --probe-startup --encoder x264
```

| オプション | 既定値 | 説明 |
| --- | --- | --- |
| `--obs-dir` | `%TEMP%\allaganeye-obs-deps\obs-studio-33.0.3` | 使い捨て Portable OBS `33.0.3` ディレクトリ |
| `--plugins-dir` | `%TEMP%\allaganeye-obs-dist\plugins` | `allaganeye-obs\` を含む `OBS_PLUGINS_PATH` |
| `--work-dir` | `%TEMP%\allaganeye-obs-e2e` | 合成動画・録画・作業出力ディレクトリ |
| `--report-dir` | `<work-dir>\reports` | 各シナリオの JSON レポート出力先 |
| `--video` | 未指定（自動生成） | 入力動画パス（省略時は 1920x1080 / 30fps 合成 MP4 を生成） |
| `--case` | `option3b_hybrid` | 単一シナリオ名 |
| `--suite` | 無効 | 全 7 シナリオを順次実行（`--probe-startup` と併用不可） |
| `--probe-startup` | 無効 | 録画を行わず非レガシーロードと Vendor 検証を実行 |
| `--encoder` | `auto` | `auto` / `nvenc` / `x264`（`auto` は `nvenc` を選択） |
| `--ffmpeg` / `--ffprobe` | 同梱優先、`PATH` fallback | 合成動画生成・出力長検証に使うバイナリ |
| `--min-match-s` | `10` | 最小試合秒数 |
| `--min-blackout-s` | `1.5` | 最小暗転秒数 |
| `--record-sec` | シナリオ規定値 | 録画秒数の上書き |
| `--keep-work` | 無効 | 検証後も作業データを保持 |

起動直後の `GetVersion` エラーコード `207`（500ms 間隔・最大 60 回）と停止直後の `StartRecord` エラーコード `500`（200ms 間隔・最大 50 回）は自動で再試行される。

## `G12` シナリオと合格条件

全シナリオで OBS ログ上の非レガシーロード（`[allaganeye-obs] loaded` あり、かつ `legacy` 判定なし）が要求される。録画を伴うシナリオでは全セッションで `obs_frames_dropped == 0` が要求される。

| シナリオ名 | 録画形式 / mode / route | 主な合格条件 |
| --- | --- | --- |
| `option3b_hybrid` | `hybrid_mp4` / `option3b` / `standard` | `live.frames_dropped_channel == 0`、`live.matches >= 2`、ジョブ `completed`、`option3_cuts == 0`、同梱 CLI との `metadata.json` 境界差 1.5s 以内、出力 MP4 尺 `> 0` |
| `option3_mkv` | `mkv` / `option3` / `standard` | `live.frames_dropped_channel == 0`、`option3_cuts >= 2`、全件 `success == true`、各切り抜き MP4 尺 `>= 18s` |
| `option3_hybrid_fallback` | `hybrid_mp4` / `option3` / `standard` | `live.frames_dropped_channel == 0`、`mode_fallback_notice` 非空文字列、`option3_cuts == 0`、ジョブ `completed` |
| `continuous_mkv` | `mkv` / `option3b` / `standard`（連続 2 回） | 2 セッション以上、録画 2 中に Job #1 が `pending_deferred` で待機、2 ジョブとも `completed`、別々の `output_dir` へ分離 |
| `masked_route` | `mkv` / `option3b` / `masked` | `live.frames_received == 0`、生フレームフック非装着、ジョブ `completed` かつ `detect_route == "masked"` |
| `vtuber_route` | `mkv` / `option3b` / `vtuber` | `live.frames_received == 0`、生フレームフック非装着、ジョブ `completed` かつ `detect_route == "vtuber"` |
| `vendor_validation` | 録画なし | `get_state` / `get_metrics` が正常応答し、不正 `output_dir`（`..\escape` / `CON`）・未知キー・`clips_top: 999`・`.txt` 指定 `process_file` の全 5 件が `ok: false` と非空 `error` を返す |

## `windows-latest` CI 実測結果

CI ジョブ `obs-plugin-windows`（[`.github/workflows/ci.yml`](../.github/workflows/ci.yml)）でビルドと `--probe-startup` を実測した結果、以下の状態を確認した（run `52061560390` / job `160975551892`、2026-12-27）。

- **MSVC `/W4` CMake ビルド**: `allaganeye-obs.dll` のコンパイル・リンク（`synchronization` 追加後）・ステージングが成功した（自作ソースファイルの警告 0 件）。
- **`--probe-startup` 起動実測**: `port=51269` で OBS `33.0.3` が起動されたが、40 秒経過しても `obs-websocket` の接続確立に失敗し exit 1 で終了した（`Timed out connecting to obs-websocket at ws://127.0.0.1:51269: Error: Received network error or non-101 status code. (exitInfo=null)`）。

この結果に基づき、`windows-latest` の CI ジョブからは `--probe-startup` ステップ（および未使用となった `actions/setup-node@v7`）を削除し、MSVC `/W4` CMake DLL ビルド検証のみを維持している。実 OBS 起動・プラグインロード・全 7 シナリオの `G12` 検証は、設計 spec §6.2 に従い Windows ローカル必須ゲートで実行する。

## 分離保証

- `obs64.exe` は `--multi`・`--portable` と自動選択した localhost の空き WebSocket ポートで起動されるため、別セッションで OBS が起動中でも単一起動確認ダイアログで停止せず、`%AppData%\obs-studio` にも接触されない。
- すべての設定は `<obs-dir>\portable_mode.txt` と `<obs-dir>\config\obs-studio\` に閉じ込められる。
- `writeDisposableObsConfig` は `<obs-dir>\bin\64bit\obs64.exe` の存在を確認する前に `.sentinel` を削除しない。
- `spawn` / `spawnSync` はすべて argv 配列で呼び出され、`shell: true` は使われない。
- 終了時の後処理（`finally`）では、`cancel_all` 送信、WebSocket クローズ、本スクリプトが起動した子プロセス PID のみの終了（`obsProc.kill()`）、および `.sentinel` 削除が実行され、別セッションの OBS プロセスは終了されない。
- 別セッションの OBS が録画中または配信中の状態で実行すると、GPU（NVENC）・CPU・ディスク I/O の競合により `obs_frames_dropped == 0` の失敗や別セッション側のフレームドロップが発生しうる。正式な `G12` 受け入れ検証は、他の録画・配信が動いていない状態で実行する。
