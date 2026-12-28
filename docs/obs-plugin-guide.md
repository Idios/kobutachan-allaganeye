# OBS プラグイン導入ガイド（OBS Studio 33 以降向け）

Allagan Eye OBS プラグインを導入すると、OBS Studio を閉じずにフロントライン録画の試合分割・書き出し・ミニマップ提案・KO/ASSIST 切り抜きを自動実行できます。`allaganeye-obs.dll`・`allaganeye.exe`・FFmpeg LGPLv3 を同梱しているため、本体 Portable ZIP を別途展開せずに単体で動作します。

## 動作要件

- **OS**: Windows 10 / 11（x64）
- **OBS Studio**: **33.0 以降**（新プラグイン構造 `plugins\allaganeye-obs\` のみ対応。OBS 32 以前および旧 `bin\64bit` 配置は非対応）
- **既存の GUI / CLI**: 継続して利用できます。出力形式は共通の `metadata.json` です。

## 導入方法

OBS Studio の利用形態に合わせて、次から直接ダウンロードします（ミラー・過去版・リリースノートは [GitHub Releases](https://github.com/Idios/kobutachan-allaganeye/releases/latest) で確認できます）。

| OBS の利用形態 | 取得するファイル | 配置先 |
| --- | --- | --- |
| 通常版 OBS Studio | [allaganeye-obs-plugin-v0.5.0-windows-installer.exe](https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows-installer.exe) | `C:\ProgramData\obs-studio\plugins\allaganeye-obs\`（固定） |
| Portable 版 OBS Studio | [allaganeye-obs-plugin-v0.5.0-windows.zip](https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows.zip) | `<OBS フォルダ>\plugins\allaganeye-obs\` |

### 通常版 OBS Studio（インストーラ `.exe`）

1. OBS Studio を終了します。`obs64.exe` が起動しているあいだは、導入も削除も阻止されます。
2. ダウンロードした `allaganeye-obs-plugin-v<version>-windows-installer.exe` を実行します。
3. 未署名バイナリのため Microsoft Defender SmartScreen（「WindowsによってPCが保護されました」）が表示された場合は、「詳細情報」をクリックしてから「実行」を選びます。
4. UAC の確認画面を承認すると、`C:\ProgramData\obs-studio\plugins\allaganeye-obs\` へ配置されます。PATH・自動起動・ファイル関連付けは変更されません。

### Portable 版 OBS Studio（`.zip`）

1. ダウンロードした `allaganeye-obs-plugin-v<version>-windows.zip` を右クリックし、プロパティを開きます。
2. 下部「セキュリティ」の「許可する」にチェックを入れて「OK」を押してから展開します（Mark of the Web による警告を防げます）。
3. 展開した `allaganeye-obs` フォルダを `<OBS フォルダ>\plugins\allaganeye-obs\` へ配置します。レジストリへの書き込みは行われません。

## 常駐ドックの使い方と設定項目

OBS Studio を起動し、メニューの「ドック」→「Allagan Eye」を開きます。常駐ドックは次の 3 ブロックで構成されています。

1. **録画状態**: 待機中 / 録画中の状態と、自動で案 3b へ切り替えられたときの理由（`mode_fallback_notice`）が表示されます。
2. **最近の処理 / キュー**: 実行中・保留中・完了・失敗・中断済みのジョブの状態が表示され、進行中 / 保留中はプログレスバーと「中断」ボタン、それ以外は「フォルダを開く」ボタンが表示されます。
3. **過去の録画ファイル処理**: 「過去の録画ファイルを処理...」ボタンから、保存済みの `.mkv` / `.mp4` / `.mov` / `.avi` を手動でキューへ登録できます。

> **実機スクリーンショットについて**: ドック画面の実機スクリーンショットは、`v0.5.0` 出荷前実機検証（`M8` / `M9`）時に撮影して本ガイドへ添付します。

「設定」ボタンを押すと設定パネルが開閉します。設定値は `%AppData%\obs-studio\plugin_config\allaganeye-obs\config.json` に保存されます。

| ドック上の項目 | `config.json` キー | 既定値 | 説明 |
| --- | --- | --- | --- |
| 録画停止後に自動で処理する | `auto_process` | `true` | 有効にすると、録画停止後に後処理ジョブが自動登録されます |
| 出力形式 | `codec` | `copy` | `無劣化 copy（既定）`（`copy`）または `H.264 再エンコード`（`h264`） |
| 上位クリップも作成 | `auto_clips` / `clips_top` | `false` / `3` | 有効にすると KO / ASSIST 検出と `clips --rank --top <N>`（`1〜50`）が実行されます |
| ミニマップ自動提案も実行する | `auto_minimap` | `false` | 有効にするとミニマップ領域の提案が実行されます |
| 実行タイミング | `mode` | `option3b` | `録画停止直後に開始（推奨・案3b）`（`option3b`）または `録画並行切り抜き（MKV 専用・案3）`（`option3`） |
| 検知経路 | `detect_route` | `standard` | `標準（全画面）`（`standard`）/ `マスク録画`（`masked`）/ `配信レイアウト`（`vtuber`） |
| Hybrid MP4 に暫定チャプターを打刻する | `add_chapters` | `false` | 有効かつ Hybrid MP4 録画・`detect_route` が `standard` の場合のみ、ライブ検知した試合境界へ暫定チャプターが打刻されます（スコアバー V2 フィルタを通らないため最終 `metadata.json` とずれる場合があります） |
| 出力先 | `output_dir` | `""`（空欄） | 空欄なら `<録画フォルダ>\<録画名>_allaganeye\`、指定時は `<output_dir>\<録画名>_allaganeye\` へ保存されます |

上記に加えて、`config.json` および `obs-websocket` Vendor API（`allaganeye` の `set_config`）では最小試合時間 `min_match_duration_s`（既定 `300.0`、範囲 `1.0〜86400.0`）と最小暗転時間 `min_blackout_duration_s`（既定 `3.0`、範囲 `0.25〜60.0`）も指定できます。

## 実行モード・連続録画・配信者設定

### 案 3b（既定）と案 3（MKV 専用）

- **案 3b（`option3b`、既定）**: 録画中に低負荷の輝度サンプルが収集され、`detect_route` が `standard` かつ有効なライブサンプルが得られた場合に Pass 1 全編走査を省いて後処理が自動開始されます（サンプルファイル欠損・破損・過疎時は通常の Pass 1 全編走査へ自動で切り替わります）。
- **案 3（`option3`）**: 録画中に確定した試合区間が `-c copy` で並行して切り抜かれます。`detect_route` が `standard` かつコンテナが Hybrid MP4 / MP4 の場合は、未フラッシュ末尾の欠落を防ぐため自動で案 3b へ切り替えられ、ドック上に理由が表示されます。`detect_route` が `masked` または `vtuber` の場合は、常に案 3b として実行されます（切替理由の通知は表示されません）。

### 連続録画の保護

録画 1 の後処理中に利用者が次の録画を開始しても、録画フレームドロップを防ぐために次の 3 段保護が働きます。

1. 録画停止からジョブ起動まで **3 秒のデバウンス待機** が置かれます。
2. 各処理ステージ境界（`detect` → `export` → `minimap` → `clips`）で録画状態が再確認され、録画中であれば `pending_deferred` として保留されます。停止後は未完了ステージから再開されます。
3. 起動された `allaganeye.exe` は `BELOW_NORMAL_PRIORITY_CLASS`（Windows 低優先度）および `CREATE_NO_WINDOW` で実行されます。

セッションごとの出力は別々の `<録画名>_allaganeye\` フォルダへ分離され、保留ジョブは先入れ先出し（FIFO）順で 1 件ずつ処理されます。

### 配信者向け経路（`masked` / `vtuber`）

チャット欄マスク録画（`masked`）と配信レイアウト録画（`vtuber`）では録画全体から領域を推定するため、録画中の生フレームフックは装着されず、録画停止後に全編スキャンが実行されます。

## 既存 GUI / CLI との連携

生成される `<録画名>_allaganeye\metadata.json` は、既存の `allaganeye-gui.exe` および `allaganeye.exe` と同じ形式です。1 秒単位の境界微調整やミニマップ枠のドラッグ編集を行いたいときは、`metadata.json` をそのまま `allaganeye-gui.exe` で開いて作業できます。

## アンインストール

### 通常版 OBS Studio（インストーラ `.exe`）

1. OBS Studio を終了します（起動中はアンインストールが阻止されます）。
2. Windows の「設定」→「アプリ」から「Allagan Eye OBS Plugin」をアンインストールします。`C:\ProgramData\obs-studio\plugins\allaganeye-obs\` 配下の全ファイルが残骸なく削除されます。
3. アンインストール時の確認ダイアログで、`%AppData%\obs-studio\plugin_config\allaganeye-obs\config.json` を削除するか残すかを選べます。
   - サイレント削除（`/VERYSILENT` 等）の既定は **残置** です。明示的に `/DELETECONFIG=1` を指定したときのみ `config.json` と空になった設定フォルダが削除されます。
   - **別アカウントで UAC 昇格した場合の制約**: 標準ユーザーとは別の管理者アカウントで昇格してアンインストールした場合、Inno Setup が参照する `%AppData%`（`userappdata`）は昇格先アカウント側を指すため、元のユーザー側の `config.json` が削除対象にならないことがあります。その場合は元ユーザーで `%AppData%\obs-studio\plugin_config\allaganeye-obs\` を手動削除してください。

### Portable 版 OBS Studio（`.zip`）

OBS Studio を終了し、`<OBS フォルダ>\plugins\allaganeye-obs\` フォルダを削除します。

## 整合性チェック・ログ確認・トラブルシュート

プラグイン起動時には、同梱の `integrity-manifest.json` を使って構成ファイルの存在とサイズが検査されます。`integrity-manifest.json` は削除しないでください。検査に失敗した場合はドック上部に警告が表示され、`%AppData%\obs-studio\plugin_config\allaganeye-obs\logs\` にログが追記されます。

OBS 側のログはメニューの「ヘルプ」→「ログファイル」→「現在のログを表示」から確認できます。正常に読み込まれた場合は `[allaganeye-obs] loaded` が記録されます。

| 症状 | 主な原因 | 対処 |
| --- | --- | --- |
| 「ドック」に「Allagan Eye」が出ない | OBS 32 以前を使っている、または配置先が違う | OBS 33.0 以降へ更新し、配置先が `plugins\allaganeye-obs\allaganeye-obs.dll` と `plugins\allaganeye-obs\data\manifest.json` であることを確認する |
| 導入・削除が阻止される | `obs64.exe` が起動中（またはトレイに残留） | OBS Studio を完全に終了してから再実行する |
| 案 3 を選んだのに案 3b で動く | 録画形式が Hybrid MP4 / MP4、または検知経路が `standard` 以外 | MKV 録画かつ `detect_route` を `standard` にすると案 3 が有効になる |
| ドック上部に同梱物エラーが出る | 同梱ファイルの欠損またはサイズ不一致 | `%AppData%\obs-studio\plugin_config\allaganeye-obs\logs\` を確認し、プラグインを入れ直す |
| 試合が 0 件または境界がずれる | マスク録画 / 配信レイアウト / 暗転閾値の不一致 | 検知経路を `masked` / `vtuber` に切り替えるか、出力された `metadata.json` を `allaganeye-gui.exe` で調整する |

問題が解消しない場合は、OBS ログと上記プラグインログを添えて [バグ報告ガイド](bug-report-guide.md) に沿って Issue を起票してください。

## ライセンス

配布フォルダには次のライセンスと告知文書が同梱されています。

- `allaganeye-obs.dll`: GPLv2+（libobs・`obs-websocket-api.h`）および Qt6（LGPLv3 / GPLv3）。詳細は `LICENSE-OBS-PLUGIN.txt` を参照してください。
- `allaganeye.exe`: MIT License（`LICENSE`）。独立したサブプロセスとして起動されます。
- `ffmpeg\`: LGPLv3（`ffmpeg\LICENSE.txt`）。BtbN/FFmpeg-Builds の `win64-lgpl-shared` ビルドを無改変で同梱しています。

自動 E2E 検証の手順は [OBS プラグイン自動 E2E テスト](obs-e2e-test.md)、全体構成は [システムアーキテクチャ](system-architecture.md) を参照してください。
