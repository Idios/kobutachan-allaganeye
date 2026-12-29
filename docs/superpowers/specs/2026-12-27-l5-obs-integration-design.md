# L5 OBS プラグイン統合 設計仕様書（OBS Studio 33 以降対応）

> **状態**: 承認ゲート 2 レビュー待ち（`PR 4-1` マージをもって承認）
> **対象 issue**: `#1107`（親トラッキング: `#1279`、先行基盤: `#1277` 完了済み）
> **前提計画**: [`docs/superpowers/plans/2026-12-20-v050-release-plan.md`](../plans/2026-12-20-v050-release-plan.md)
> **基準 commit**: `07cf0d5`（`origin/develop-0.5.0`、Phase 3 Python 撤去完了時点）
> **PoC 参照ブランチ**: `poc/l5-obs-plugin`（commit `ea139a1`）
> **作成日**: 2026-12-27

## 1. 確定した利用者体験・導入要件

Allagan Eye の L5 では、OBS Studio を離れずに録画の試合分割・書き出し・ハイライト作成まで完結できる追加経路を提供する。既存の Tauri GUI および CLI は置き換えずに継続して提供する。

2026-12-26 の合意事項により、以下の体験・配布要件を確定した。

| 項目 | 確定仕様 |
| --- | --- |
| 対象 OBS バージョン | **OBS Studio 33.x 以降専用**（新プラグイン構造 `plugins/allaganeye-obs/allaganeye-obs.dll` + `data/manifest.json` のみ。旧 `bin/64bit` レガシー配置および OBS 32 以前は非対応） |
| 配布物の構成 | **プラグイン完結型**（`allaganeye-obs.dll`・`data/`・`allaganeye.exe`・BtbN LGPLv3 `ffmpeg/`・各 `LICENSE`・`integrity-manifest.json` を同梱し、本体 Portable ZIP なしで単独動作させる） |
| 導入手段（通常版 OBS） | **Inno Setup インストーラ `.exe`** を提供する。配置先は `C:\ProgramData\obs-studio\plugins\allaganeye-obs\` に固定され、`obs64.exe` 起動中は導入・削除の双方を阻止する。Windows「設定 → アプリ」から配置フォルダ配下を残骸ゼロで削除できるようにする |
| 導入手段（Portable OBS） | **Portable 用 `.zip`** を提供する。展開結果の `allaganeye-obs\` フォルダを `<OBS>\plugins\` へ配置でき、削除は同フォルダの消去だけで完了する |
| OBS 内 UI | **Qt6 ネイティブ常駐ドック × 全自動ランチャー型**（3 ブロック: 録画状態・キュー/直近履歴・過去の録画ファイル処理、および折りたたみ設定パネル 5 項目） |
| 実行タイミング | 既定は**案 3b（録画中ライブ検知＋停止直後に自動実行）**とする。MKV 録画時のみ**案 3（録画中 `-c copy` 並行切り抜き）**へ切り替え可能とする。Hybrid MP4 / MP4 録画時に案 3 が選ばれている場合は、末尾欠落を防ぐため自動で案 3b へ切り替えられる |
| 連続録画・配信者設定 | 録画 1 の後処理中に利用者が録画 2 を開始してもセッションと出力フォルダを分離し、録画中のフレームドロップを 0 に保つ。検知経路は `standard` / `masked` / `vtuber` をドック設定で切り替えられる。ただし `masked` / `vtuber` は録画全体から領域を推定する仕様のため、録画中の生フレームフックは装着せず停止後に `allaganeye.exe detect --masked` / `--vtuber` を実行する |
| 既存 GUI / CLI の扱い | 継続提供する。出力形式（`metadata.json` と `<録画名>_allaganeye\`）を既存 GUI / CLI と揃え、細かい境界微調整は既存 GUI へそのまま引き継げる |

## 2. 方式比較表（候補 A〜D）と採用理由

`#1107` の受け入れ条件に基づき、4 方式を比較した結果を以下に示す。

| 候補 | 概要 | OBS 上の完結性 | 配布・導入・追従コスト | フレームドロップ 0 保護 | 採否 |
| --- | --- | --- | --- | --- | --- |
| **A. OBS ネイティブプラグイン（ハイブリッド）** | 薄い C++20 Qt6 シム DLL + Rust `staticlib` コア + 外部 `allaganeye.exe` ワーカー。`obs_add_raw_video_callback2` で生フレームを受け、`obs_frontend_add_dock_by_id` で常駐ドックを表示する | **高い**（手動 URL 登録や外部アプリ起動が不要で、OBS 起動と同時にドックが常駐する） | C++20 + Qt6 ビルドが必要。ただし対象を OBS 33.x 新構造に絞り、Inno Setup `.exe` と Portable `.zip` を併配すれば利用者の手動配置は不要になる | **高い**（容量制限付き非ブロッキングチャネル + 外部 `allaganeye.exe` の低優先度隔離） | **採用** |
| **B. OBS スクリプト（Lua / Python）** | OBS 28 以降の scripting API 上でスクリプトを読み込む | 低い（常駐ドック UI と安全なキュー管理を組めない） | Python は Phase 3 でリポジトリから完全撤去済み。Lua でのサブプロセス制御・進捗解析は保守が難しい | 中程度（メインスレッドやスクリプトスレッドの制約を受ける） | **不採用** |
| **C. `obs-websocket` v5 外部アプリ + カスタムブラウザドック** | 外部常駐プロセスが WebSocket 経由で録画を制御し、OBS にはカスタムブラウザドックを手動登録する | 低い（WebSocket 有効化・URL 登録・外部アプリ起動を利用者へ要求する） | C++/Qt6 ビルド不要だが、配布物が二重になりサポート窓口が増える | 中程度（生フレームフックを使えず、追記中ファイル追従か停止後全編スキャンに限られる） | **不採用** |
| **D. 既存 Tauri GUI の OBS 連携** | `allaganeye-gui.exe` から OBS を操作する | **不適合**（操作画面が OBS 外の別ウィンドウのままになる） | 実装コスト最小だが、L5 の要件を満たさない | 高い | **不採用** |

### 2.1 常駐ドック UI 実装方式と `obs-websocket` Vendor API

候補 A のドック UI は、**Qt6 ネイティブウィジェット＋`obs-websocket` v5 Vendor Request** を採用する。確定した UI が幅 300〜380 px のコンパクトな全自動ランチャー型であるため、CEF Browser Dock（Chromium レンダラと局所 HTTP サーバを追加起動する方式）と比較して次の利点が得られる。

- Chromium レンダラを追加起動しないため、録画中の GPU・メモリ競合が発生しない。
- OBS Studio 33 のテーマ・DPI 設定および標準ファイル選択ダイアログがそのまま動作する。
- 局所ポートの確保や `obs-browser` の非公開 C++ ABI への依存が発生しない。
- OBS 内蔵の `obs-websocket` v5 へ Vendor 名 `allaganeye` のリクエストを登録することで、Tier 3 自動 E2E から決定論的に状態取得・設定変更・実行制御を行える。

`obs-websocket` Vendor API の設計契約は以下のとおりとする。

- **提供リクエスト（`PR 4-2`）**: `get_state`・`set_config`・`process_file`・`cancel_all`・`get_metrics`（PoC の `get_poc_metrics` は本番名 `get_metrics` へ改名し、読み取り専用の統計のみを返す）。
- **外部入力検証とエラー応答**: `set_config` は許可済みキーと型・値域を検証し、`output_dir` は制御文字・NUL バイト・予約名・相対トラバーサルを拒否する。`process_file` は実在する通常ファイルかつ対応拡張子（`.mkv` / `.mp4` / `.mov` / `.avi`）のみを受理する。拒否時は `{"ok": false, "error": "..."}` を返す。
- **`obs-websocket` 無効時・認証有効時**: Vendor 登録が失敗してもプラグインと Qt6 ドックは通常どおり動作する。認証および有効化設定は OBS 利用者側の `obs-websocket` 設定に従う。

### 2.2 ライセンス境界・外部依存の版固定

リポジトリ本体および `allaganeye.exe` は MIT、FFmpeg は LGPLv3 である。一方、libobs・`obs-websocket-api.h` は GPLv2+、Qt6 は LGPLv3 / GPLv3 で提供されている。ネイティブプラグイン `allaganeye-obs.dll` を本体 Portable ZIP（`allaganeye-v<version>-windows.zip`）から分離した独立アセットとして配布し、処理本体 `allaganeye.exe` を別プロセスとして起動することでライセンス境界を維持する。

- 同梱フォルダ内には `LICENSE`（MIT）・`LICENSE-OBS-PLUGIN.txt`（GPLv2+ / Qt6 / `obs-websocket-api.h` 告知とソース取得案内）・`ffmpeg/LICENSE.txt`（LGPLv3）を揃える。
- OBS `33.0.3` バイナリ / ソース、Qt6 依存アーカイブ（`windows-deps-qt6-2026-10-23-x64.zip`）、および BtbN FFmpeg `n8.1.3` は、`AGENTS.md` §外部依存の版固定規約に従い immutable URL と SHA-256 をビルドスクリプトへ固定する。

## 3. 録画並行アーキテクチャ比較と実機 PoC 計測結果

### 3.1 PoC 実測環境・配布物サイズ

独立ブランチ `poc/l5-obs-plugin`（commit `ea139a1`）を用いて、Windows 実機上で使い捨て Portable OBS Studio `33.0.3` による計測を実施した。既存の通常版 OBS 環境および `%AppData%\obs-studio` には接触していない。

| 項目 | 実測環境 |
| --- | --- |
| OS | Microsoft Windows 11 Home（`10.0.26300` / Version 26H2） |
| OBS Studio | `33.0.3` Portable（`OBS-Studio-33.0.3-Windows-x64.zip`、`OBS_PLUGINS_PATH` 経由でロード） |
| GPU / ドライバ | NVIDIA GeForce RTX 5090 / Driver `621.47`（録画エンコーダ: `obs_nvenc_h264_tex`） |
| ビルドツール | `cmake 4.3.1-msvc1`（VS 18 BuildTools 同梱）/ MSVC `19.52.37032.0` / `node v25.8.2` / PowerShell 5.1 |
| `ISCC.exe`（Inno Setup 6） | 未導入のためローカルのインストーラ生成・削除検証は未実施（`PR 4-4` の Windows CI と `M8` で実施する） |

配布物サイズの実測値は以下のとおりである。

| 成果物 | バイト数 | MB | 備考 |
| --- | ---: | ---: | --- |
| `allaganeye-obs.dll` | 758,784 | 0.72 MB | C++20 Qt6 シム + Rust `staticlib` コア |
| `allaganeye.exe` | 3,342,848 | 3.19 MB | リポジトリ本体と同一のネイティブ Rust CLI |
| `ffmpeg/`（合計） | 168,486,883 | 160.68 MB | BtbN LGPLv3 shared `n8.1.3`（`ffmpeg.exe` / `ffprobe.exe` / DLL 群） |
| 完結型 Portable ZIP | 72,013,759 | 68.68 MB | `allaganeye-obs/` フォルダ 1 つを圧縮 |

### 3.2 実験 1〜5（全 10 実行）の実測値

| 実験 | レガシー判定なし | OBS ドロップ / 総フレーム | チャネル drop | コールバック遅延 `p50 / p95 / p99 / max` (µs) | `live_matches` | `stop_to_enqueue_ms` | `detect_ms` | `export_ms` | `total_ms` |
| --- | --- | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1a: Hybrid MP4 / 案 3b | `true` | `0 / 1978` | `0` | `12 / 23 / 34 / 65` | `2` | `0` | `14,914` | `92` | `15,011` |
| 1b: MKV / 案 3b | `true` | `0 / 1973` | `0` | `12 / 26 / 42 / 44` | `2` | `0` | `14,248` | `91` | `14,344` |
| 2a: Hybrid MP4 / 案 3 | `true` | `0 / 1975` | `0` | `13 / 27 / 32 / 33` | `2` | `0` | `14,203` | `93` | `14,301` |
| 2b: MKV / 案 3 | `true` | `0 / 1973` | `0` | `12 / 22 / 28 / 35` | `2` | `0` | `14,428` | `84` | `14,519` |
| 3a: Hybrid MP4 / 案 2 | `true` | `0 / 1974` | `0` | `0 / 0 / 0 / 0` | `0` | `141` | `14,319` | `93` | `14,419` |
| 3b: MKV / 案 2 | `true` | `0 / 1976` | `0` | `0 / 0 / 0 / 0` | `0` | `0` | `14,941` | `86` | `15,033` |
| 4: 連続録画 MKV S#1 | `true` | `0 / 1975` | `0` | `12 / 20 / 26 / 28` | `2` | `0` | `15,095` | `86` | `15,187` |
| 4: 連続録画 MKV S#2 | `true` | `0 / 455` | `0` | `18 / 59 / 59 / 71` | `0` | `0` | `4,697` | `77` | `4,780` |
| 5a: 実 FF14 60s / `standard` | `true` | `0 / 1794` | `0` | `13 / 32 / 34 / 38` | `0` | `0` | `23,003` | `177` | `23,187` |
| 5b: 実 FF14 60s / `vtuber` | `true` | `0 / 1794` | `0` | `0 / 0 / 0 / 0` | `0` | `0` | `83,212` | `174` | `83,392` |

- PoC の `callback_us` は直前フレームの処理時間を渡す実装のため 1 フレーム遅延している（約 1,975 フレームでの分布影響は軽微だが、`PR 4-2` では当フレーム計測へ修正する）。
- 実験 1a（Hybrid MP4）では、OBS ログに `[mp4 output: 'simple_file_output'] Adding chapter "Match 1" at 00:00:26.466` および `"Match 2" at 00:00:51.466` が記録され、チャプター打刻の動作が確認された。ただしライブ検知は輝度のみでスコアバー V2 フィルタを通らないため、試合中暗転等で暫定チャプターが `metadata.json` とずれる場合がある（既定は `add_chapters: false` とする）。
- 実験 5b（`--route vtuber`）では、生フレームコールバックが装着されず（`frames_received=0`）、録画停止後に `--vtuber` 付きで後処理が `completed` まで完走した。なお `masked` 経路は PoC では未実測であり、実装上 `vtuber` と同じく生フレームフック非装着・停止後フル `detect --masked` とする（`PR 4-3` / `G12` へ `masked` ケースを追加する）。
- Qt6 常駐ドックの目視確認では、通常状態（`462×527`）および設定展開状態（`541×965`）ともに日本語表示とレイアウトに見切れが発生しないことを確認した。

#### 実験 2（案 3 録画並行 `-c copy`）および実験 3（案 2 追記追従）の詳細

| 実験 | 項目 | 結果 | 詳細 |
| --- | --- | --- | --- |
| 2a: Hybrid MP4 / 案 3 | `option3_cuts`（2 件） | Cut #1・#2 とも終了 0 | `229,272 B (61 ms)` / `229,238 B (60 ms)`。ただし対象区間 21.0 秒に対し実出力は **`00:00:14.70`（532 frames）** となり、未フラッシュのフラグメント約 6.3 秒分が欠落した |
| 2b: MKV / 案 3 | `option3_cuts`（2 件） | Cut #1・#2 とも終了 0 | `302,814 B (62 ms)` / `302,780 B (60 ms)`。対象区間 21.0 秒に対し実出力は **`00:00:21.00`（691 frames、`-c copy` のキーフレーム整合を含む）** で全長が切り出された |
| 3a: Hybrid MP4 / 案 2 | `option2_tail` | `probe_ok=27` / `probe_err=4` / `decode_ok=25` / `decode_err=2` | 平均 `142.5 ms`（最大 `180 ms`）。2 試合中 1 試合のみ検出された（失敗時の stderr は空） |
| 3b: MKV / 案 2 | `option2_tail` | `probe_ok=28` / `probe_err=4` / `decode_ok=0` / `decode_err=0` | 平均 `49.6 ms`（最大 `56 ms`）。追記中の MKV は `duration` が取得できず `dur_s == 0.0` となるためデコード 0 回・検出 0 試合に終わった |

### 3.3 案 3 / 案 2 / 案 3b の採用判断と Pass 1 ライブサンプル注入契約

1. **案 2（MKV / Hybrid MP4 追記追従ワーカー）は不採用とする。** MKV では追記中に長さを読めず動作せず、Hybrid MP4 でも読み取り失敗と検出漏れが発生した。
2. **案 3（生フレームフック + 録画中 `-c copy` 並行切り抜き）は MKV 録画時（`detect_route == "standard"`）専用の切替オプションとして採用する。** MKV では約 60 ms・フレームドロップ `0 / 1973` で全長を切り出せる一方、Hybrid MP4 では末尾約 6.3 秒の欠落が実測されたため、コンテナが Hybrid MP4 または MP4 の場合は案 3 が選ばれていても自動で案 3b へ切り替えられ、ドック上に理由が表示される。
3. **案 3b（既定）では録画中検知完結（4 fps 輝度 + 1 fps 上端スコアバー V2）を実装し、`--live-samples` はフォールバック経路として保持する。** `PR 4-2` 初期実装では停止後に Pass 2 とスコアバー V2 を再シークしていたため、実機 4K AV1 18 分録画で停止後約 45 秒を要した（`2026-12-29 21-27-39.mkv`）。確定契約を以下とする。
   - **適用対象**: `detect_route == "standard"` に限定する。`masked` / `vtuber` ではチャット欄マスクや配信レイアウトが全体輝度を汚染するため、全編 `detect --masked` / `--vtuber` をそのまま実行する。
   - **録画中コールバック**: `320×180 Y800`（`VIDEO_RANGE_FULL`、4 fps）と `1920×1080 RGBA` 上端 45 行ストリップ（`VIDEO_RANGE_FULL`、1 fps）を非ブロッキングでワーカーへ渡し、試合中はドックに `● 録画中（フロントライン試合中）` を表示する。
   - **停止時の即書き出し**: 蓄積済みデータ（`finalize_live_boundaries` + `ffprobe` 1 回）が有効な場合は `metadata.json` を直接書き出してそのまま `export` へ進み、`auto_clips=true` 時は `clips` の前に `indicators` を実行する。データ欠損・過疎・0 暗転時は従来の `allaganeye detect --live-samples <path>` へ自動でフォールバックする。
   - **内部 CLI オプション**: `allaganeye detect --live-samples <path>`（隠し / 内部オプションとして追加し、`docs/cli-spec.md` と `scripts/check-declarations.mjs` の `cli-options` 監査へ整合させる）。入力 JSON は `{ "schema_version": 1, "samples": [[t_s, brightness], ...] }` の配列とし、録画終了後のジョブ完了・中断・失敗時に一時ファイルを削除する。
   - **閾値と色範囲の検証**: PoC 試作値（`blackout_threshold: 20.0` / `upper_margin: 15.0` / `min_blackout_duration_s: 1.5`）を本体既定（`15.0` / `2.0` / `3.0`、精密確定下限はオフライン同様 `REFINED_MIN_BLACKOUT = 1.5`、遷移輝度 `< 55.0` を継続扱い）へ揃え、OBS `VIDEO_FORMAT_Y800` + `VIDEO_RANGE_FULL` の平均輝度と FFmpeg `320×180` grayscale 輝度のパリティ誤差を実測検証する。

### 3.4 連続録画の保護設計（実験 4 実測知見の反映）

実験 4 では出力フォルダ分離（`2026-12-27 00-48-49_allaganeye\` と `2026-12-27 00-49-56_allaganeye\`）に成功し、録画 2 のフレームドロップも `0 / 455` であった。一方で、録画 1 停止から録画 2 開始までの隙間（299 ms）にディスパッチャが即座に Job #1 を `running:detecting` へ遷移させた。

`PR 4-2` では、録画 2 の開始と重なった場合の NVENC 競合やディスク負荷を抑えるため、以下の 3 段保護と状態遷移を組み込む。

1. 録画停止からジョブ起動までに **3 秒のデバウンス待機** を設け、連続録画の隙間での即時起動を抑止する。
2. 各処理ステージ境界（`detect` → `export` → `minimap` → `clips`）で `recording_active` を再確認し、録画中であれば次ステージへ進まず `pending_deferred` へ保留される。録画停止後は完了済みステージを飛ばし、未完了ステージから再開する（`detect` 済みの `metadata.json` があれば再検知しない）。
3. 起動した子プロセスすべてに `BELOW_NORMAL_PRIORITY_CLASS`（Windows）および `CREATE_NO_WINDOW` を付与する。

- **キュー順序とキャンセル境界**: 保留ジョブは **FIFO 順** で 1 件ずつ処理し、先頭ジョブの残りステージを完了させてから次ジョブを開始する。`cancel_flag` と子プロセスハンドルはグローバル単一ではなくジョブ単位（`JobHandle`）で管理し、OBS 終了時は実行中・保留中ジョブを中断して子プロセスを孤児化させずに終了する（案 3 の録画中切り抜きスレッドも停止時に合流待ちせず独立キャンセル可能とする）。

### 3.5 PoC 実行時に判明した技術制約と本実装への引き継ぎ事項

以下は `ea139a1` を Windows 実機へ持ち込んだ実行時に `%TEMP%` 側の検証パッチとして判明した制約であり、`ea139a1` 自体には未反映である。`PR 4-2` / `PR 4-3` の本実装へ取り込む。

- **MSVC `std::max` 型一致**: `std::max<long long>(1LL, std::llround(fps))` を明示する。
- **OBS 33.0.3 ソースアーカイブ構造**: `OBS-Studio-33.0.3-Sources.tar.gz` の展開先ディレクトリ名は `obs-studio-33.0.3-sources` である。`PR 4-2` の依存取得スクリプトでは展開先名をそのまま参照する。
- **Portable OBS 33.0.3 自動起動設定（`PR 4-3` E2E 用）**: 実機では `global.ini` / `user.ini` へ `FirstRun=true` と `LastVersion=33.0.3` を指定することで初回自動構成ウィザードを抑止でき、Simple Output では `RecQuality=Small`・`RecEncoder=nvenc`・`StreamEncoder=nvenc`（CPU 時は `x264`）で録画できた。前回異常終了時の Safe Mode 確認ダイアログ回避には `--disable-shutdown-check` または `.sentinel` 事前削除を併用する（`PR 4-3` で OBS 33 の `FirstRun` 挙動を再確認する）。
- **`obs-websocket` 起動直後・連続録画時のリトライ**: 起動直後の `GetVersion` エラーコード `207` には `500 ms` 間隔・最大 60 回のリトライ、停止直後の `StartRecord` エラーコード `500` には `GetRecordStatus` 確認付き `200 ms` 間隔・最大 50 回のリトライを `scripts/obs-e2e.mjs` に組み込む。

## 4. 既存 GUI / CLI との設定・出力同一性（SSoT）

`#1107` の受け入れ条件 2 に対し、唯一の参照元（SSoT）と責務境界を次のとおり定義する。

- **処理ロジック・出力契約の SSoT**: `crates/allaganeye-core`・`crates/allaganeye-cli`（`allaganeye.exe`）および `schemas/metadata.schema.json` を唯一の正とする。
- **オンライン検知部品の共有**: `PR 4-2` で追加する `crates/allaganeye-obs-core` は `crates/allaganeye-core` へ依存し、既存の `OnlineMatchDetector` 等を共有する。録画停止後の `metadata.json` 生成・`export`・`minimap`・`clips` はすべて同梱 `allaganeye.exe` をサブプロセス実行する。
- **出力先の統一**: `<録画名>_allaganeye\metadata.json`（`output_dir` 指定時は `<output_dir>\<録画名>_allaganeye\metadata.json`）とし、生成済み `metadata.json` はそのまま既存 GUI（`allaganeye-gui.exe`）へ読み込める。

### 4.1 `config.json` と `allaganeye.exe` CLI 引数の対応

OBS プラグイン固有の常駐設定は `obs_module_config_path("config.json")` へ JSON 保存し、実行時に以下の CLI 引数へ一意に変換する。

| JSON キー | 既定値 | 対応する CLI 引数 / 動作 |
| --- | --- | --- |
| `auto_process` | `true` | `true` のとき録画停止後にジョブを自動登録する |
| `mode` | `"option3b"` | `"option3b"`（既定） / `"option3"`（MKV かつ `standard` のみ有効、他は自動で `"option3b"`） |
| `detect_route` | `"standard"` | `"standard"`（引数なし）/ `"masked"`（`--masked`）/ `"vtuber"`（`--vtuber`） |
| `codec` | `"copy"` | `export --codec copy` または `export --codec h264` |
| `auto_clips` / `clips_top` | `false` / `3` | `true` のとき `detect` から `--no-indicators` を外し、続けて `clips --rank --top <N> --json` を実行する |
| `auto_minimap` | `false` | `true` のとき `minimap --json`（提案モード）を実行し、領域が提案された試合を座標別にまとめて `minimap --region X,Y,W,H --include <indexes> --json` で自動切り抜きおよび `minimap_regions` 書き戻しまで行う（提案なし・切り抜き失敗時はソフトスキップする） |
| `output_dir` | `""` | 空欄時は `<録画フォルダ>\<録画名>_allaganeye`、指定時は `<output_dir>\<録画名>_allaganeye`（`-o` 渡し） |
| `add_chapters` | `false` | `true` かつ Hybrid MP4 録画時のみ `obs_frontend_recording_add_chapter` で暫定チャプターを打刻する |

## 5. 導入・アンインストールと `Portable ZIP 哲学` の整合

主要 OBS プラグイン（Advanced Scene Switcher / Move Transition / DistroAV / obs-backgroundremoval）の配布実態と OBS Studio 33.0.3 の Plugin Manager（検索・導入タブは `ComingSoon` で無効）を調査した結果、`C:\ProgramData\obs-studio\plugins\` は隠しフォルダかつ標準権限では書き込みに UAC 昇格が必要なため、一般利用者に手動コピーをさせない設計とする。

| 配布形態 | ファイル名 | 配置先 | アンインストール |
| --- | --- | --- | --- |
| 通常版 OBS 向けインストーラ | `allaganeye-obs-plugin-v<version>-windows-installer.exe` | `C:\ProgramData\obs-studio\plugins\allaganeye-obs\`（固定） | Windows「設定 → アプリ」から削除する。`obs64.exe` 起動中は阻止し、`[UninstallDelete]` で配置フォルダ配下の全ファイル・フォルダを残骸ゼロで削除する |
| Portable 版 OBS 向け ZIP | `allaganeye-obs-plugin-v<version>-windows.zip` | 利用者が `<OBS>\plugins\allaganeye-obs\` へ展開する | `allaganeye-obs\` フォルダを削除するだけで完了する（レジストリ書き込みなし） |

### 5.1 `Portable ZIP 哲学` との整合・例外規定・整合性検査

- 本体 Portable ZIP（`allaganeye-v<version>-windows.zip`）と Portable OBS 向けプラグイン ZIP は、展開 = インストール / 削除 = アンインストール（レジストリ・PATH・自動起動・ファイル関連付け変更ゼロ）を維持する。
- [`docs/release-process.md`](../../release-process.md) §v0.3.0 以降のレイヤー固有ゲート枠組み が定めるとおり、Portable ZIP 哲学は評価軸であり合否条件ではない。通常版 OBS のプラグイン正規配置先（`%ProgramData%\obs-studio\plugins\`）を UAC 昇格・起動中ブロック・残骸ゼロ削除つきで導入および削除できるよう、**通常版 OBS 向け Inno Setup インストーラ `.exe` に限り**、`C:\ProgramData\obs-studio\plugins\allaganeye-obs\` 配置と Windows アンインストール一覧（`Uninstall` レジストリキー）の登録を例外として認める。**PATH・自動起動・ファイル関連付けの変更は引き続き禁止する。**
- **ユーザー設定の削除仕様（`PR 4-4` `.iss`）**: アンインストール時、`%AppData%\obs-studio\plugin_config\allaganeye-obs\config.json` を削除するか残置するかを対話ダイアログで選択できるようにする（削除選択時は空になった同フォルダも削除する）。サイレント削除時の既定は残置とし、明示フラグ `/DELETECONFIG=1` 指定時のみ削除する。なお別アカウントで UAC 昇格した場合は `{userappdata}` が昇格先アカウント側を指す制約をガイドへ明記する。サイレント実行中に `obs64.exe` が起動している場合は `MsgBox` で待機せず非ゼロ終了コードで即終了する。
- **`integrity-manifest.json` 契約**: プラグインフォルダ内にも `integrity-manifest.json` を配置し、対象ファイルは `allaganeye-obs.dll`・`data/manifest.json`・`allaganeye.exe`・`ffmpeg/`・ライセンス文書 3 点とする。プラグイン側は `std::env::current_exe()`（`obs64.exe` 側を指す）を使う `check_install_dir()` を呼ばず、`obs_get_module_binary_path` から得たプラグインディレクトリを `check_install_dir_with_paths()` へ渡す。`%ProgramData%` 配下は標準権限で書き込み不可のため、失敗ログの出力先は `obs_module_config_path("logs")` へ振り替え、ドック上部に警告が表示される。あわせて同梱 `allaganeye.exe --version` が同じ manifest を検証し、`allaganeye-obs.dll` 欠損時に exit 7 を返すか `PR 4-2` で確認する。
- 未署名バイナリの SmartScreen 解除手順は同梱 `README-obs-plugin.txt` と公開導入ガイド（`PR 4-4` 新設）へ明記する。

## 6. MVP スコープと Phase 分割（`PR 4-2`〜`PR 4-4`）

`#1107` の受け入れ条件 3 に対し、ディレクトリ構成・MVP 範囲・PR 分割を以下に定める。

### 6.1 リポジトリ配置とガード同期対象

- `crates/allaganeye-obs-core/`: ルート Workspace メンバーとして追加し、`allaganeye-core` へ依存させる。`ObsHost` trait・非ブロッキング `Y800` ライブ検知・セッション/ジョブ管理・連続録画 3 段保護・C-ABI FFI を配置する。
- `obs-plugin/`: C++20 Qt6 シム・CMake 定義・OBS 33 `data/manifest.json`・Inno Setup 定義・依存取得スクリプトを配置する。
- `PR 4-2` のディレクトリ新設と同時に更新するファイル: `scripts/check-scope.mjs`（新スコープラベル `obs-plugin` の追加）・`.github/scripts/check-pr-checklist.js`（およびテスト）・`docs/issue-policy.md`・`docs/l2-workflow.md`・`.agents/skills/review-pr/SKILL.md`・`scripts/check-declarations.mjs`（`KNOWN_ROOTS` へ `'obs-plugin'` 追加）・`.github/workflows/ci.yml`（`gui-rust` / `gui-rust-linux` へ `-p allaganeye-obs-core` 追加）・`scripts/check-version-consistency.mjs` と `scripts/tests/check-version-consistency.test.mjs` および `docs/versioning.md`（`Cargo.lock` の `allaganeye-obs-core` 登録）。

### 6.2 PR 分割と担当範囲

| PR | スコープ・主な成果物 | 検証・注意点 |
| --- | --- | --- |
| **`PR 4-2`** | L5 プラグイン MVP 本体と Tier 1・Tier 2 自動テスト。`allaganeye detect --live-samples`（案 3b 高速化・`docs/cli-spec.md` と `cli-options` 同期）、`crates/allaganeye-obs-core`（案 3b 既定 + MKV 専用案 3 + Hybrid MP4 自動フォールバック + 3 段連続録画保護 + ジョブ単位キャンセル + `get_metrics`）、`obs-plugin/`（Qt6 常駐ドック・Vendor `allaganeye`・`manifest.json`・`check_install_dir_with_paths` 連携・§3.5 の MSVC/tar 修正反映） | 規模に応じて sub-PR 分割または `--allow-multi-scope`、`encoding boundary audit` および **`destructive write boundary audit`**（`set_config` / `process_file` / `output_dir` / `--live-samples` / `config.json` atomic write）を実施する。Tier 1（Rust 単体 + `cargo-mutants --in-diff`）および Tier 2（`ObsHost` モック + 実 `allaganeye` + 合成 MP4）を WSL2 / CI で毎 PR 実行する |
| **`PR 4-3`** | Tier 3 実機 OBS `33.0.3` 自動 E2E ハーネス（`scripts/obs-e2e.mjs`、Node.js 22 標準 `WebSocket` のみ・ゼロ Python、§3.5 の起動/リトライ設定込み、`masked` ケース追加）および `docs/obs-e2e-test.md` | OBS 33.0 は Ubuntu 24.04 の公式サポートを終了しており WSL2 apt には `30.x` しか存在しないため、Tier 3 実 OBS 起動は **Windows 拠点（使い捨て Portable OBS `33.0.3`）を正**とする。`PR 4-3` 着手時に GitHub Actions `windows-latest` 無 GPU ランナー上での起動可否（WARP 等）を実測し、起動不可の場合は Windows CI をビルド・Pester・インストーラ検証までとし、実 OBS 起動を Windows 必須ゲート `G12` に固定する |
| **`PR 4-4`** | 別配布ビルドと 3 層導入ドキュメント。`scripts/build-obs-plugin.ps1`・`obs-plugin/installer/allaganeye-obs.iss`・`scripts/tests/build-obs-plugin.Tests.ps1`（Pester）・`.github/workflows/release-build.yml`（`build-obs-plugin-windows` ジョブ）・`release-publish.yml`（`.zip` と `-installer.exe` の 2 アセット添付、`upload-artifact@v7` / `download-artifact@v7` 整合確認）・`release.yml` paths 更新・`scripts/check-version-consistency.mjs`（`.iss` `#define MyAppVersion` パーサ追加とテスト）および `docs/versioning.md`（`obs-plugin/data/manifest.json` と `.iss` 登録） | **`destructive write boundary audit`**（`[UninstallDelete] {app}` および `/DELETECONFIG=1` の `config.json` 削除）を実施する。Windows CI 上で `ISCC.exe` ビルド・サイレント起動中ブロック（非ゼロ終了）・導入 → アンインストール残骸ゼロ検査を実行する。3 層文書（同梱 `README-obs-plugin.txt` / 公開 `obs-plugin-guide.md` + `README.md`・`docs/quickstart.md`・GitHub Pages 導線 / 開発文書 `docs/system-architecture.md`・`docs/release-process.md` §タグ運用・§手動リリース手順・`docs/l2-e2e-checklist.md`）を整備する |

### 6.3 MVP 外（後続検討）

- ドック内の動画再生プレビュー・1 秒単位の境界微調整・ミニマップ枠ドラッグ編集は既存 Tauri GUI（`allaganeye-gui.exe`）の責務とし、OBS ドックへ二重実装しない。
- `#1228`（ハイライトダイジェスト結合・出力プリセット）の OBS ドック設定への連携は、Phase 5 完了後に需要を見て別 issue で判断する。

## 7. 3 層自動テスト・受け入れゲート（`G12` / `M8` / `M9`）

| 層 / ID | 実行環境 | 検証内容 | 合格条件 |
| --- | --- | --- | --- |
| Tier 1 | WSL2 / CI（毎 PR） | `crates/allaganeye-obs-core` の単体テスト（輝度 `u64` 計算・チャネル満杯 drop・連続録画 3 段保護・設定 JSON 検証/永続化・Hybrid MP4→案 3b 自動フォールバック・C-ABI 往復） | 全 PASS、`cargo-mutants --in-diff` 通過 |
| Tier 2 | WSL2 / CI（毎 PR） | `ObsHost` trait モック + 実 `allaganeye` バイナリ + 合成 MP4 によるイベント連動・中断・孤児ゼロ・`metadata.json` 契約確認・`--live-samples` パリティとフォールバック | 全 PASS、CLI 単体実行と `metadata.json` の決定論的項目が一致 |
| Tier 3 / `G12` | Windows（Portable OBS `33.0.3`） | `scripts/obs-e2e.mjs` による実 OBS 起動・非レガシーロード確認・録画開始/停止・案 3b / MKV 案 3 / 連続録画 / `masked` / `vtuber` 非フック・チャプター打刻検証 | 全 PASS、`obs_frames_dropped == 0`、`frames_dropped_channel == 0`、Hybrid MP4 で欠落ゼロ |
| `M8`（手動） | Windows 実機 | ①通常版 OBS 向けインストーラ `.exe` の起動中ブロック・導入・OBS 33 ロード・アンインストール残骸ゼロ・`config.json` 選択削除確認、②Portable OBS 向け `.zip` の展開・ロード・削除確認 | 公開導入ガイドの手順どおりに導入と完全削除が完了する |
| `M9`（手動） | Windows 実機（OBS 版明記） | 実録画での通し確認（録画 → 試合分割 / 任意で `clips`・`minimap`）および生成済み `metadata.json` の既存 GUI 読み込み確認 | 録画フレームドロップ 0、GUI / CLI と設定・出力が一致する |

## 8. 関連

- 対象 issue: [`#1107`](https://github.com/Idios/kobutachan-allaganeye/issues/1107)
- 親トラッキング: [`#1279`](https://github.com/Idios/kobutachan-allaganeye/issues/1279)
- 先行完了基盤: [`#1277`](https://github.com/Idios/kobutachan-allaganeye/issues/1277) / [`2026-12-20-rust-core-cli-unification-design.md`](2026-12-20-rust-core-cli-unification-design.md)
- リリース開発計画: [`2026-12-20-v050-release-plan.md`](../plans/2026-12-20-v050-release-plan.md)
- 公開 doc 同期先: [`docs/release-process.md`](../../release-process.md) / [`docs/design-overview.md`](../../design-overview.md) / [`docs/spec-index.md`](../../spec-index.md) / [`AGENTS.md`](../../../AGENTS.md)
