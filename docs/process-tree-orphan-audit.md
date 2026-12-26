# Windows / Unix process tree orphan audit (#743, #742)

L2a GUI (`gui/src-tauri/src/`) は外部プロセスを 11 箇所で spawn する。本ドキュメントは各 spawn site のプロセス木振る舞いと孤児化リスク、Windows Job Object (`#756`) と Unix process group (`apply_process_group`) の適用状況、および `#742` で `tauri-plugin-shell` への移行を中止して `tokio::process::Command` を継続する根拠を整理する。元 audit task は `#743`、Job Object 修正実装は `#756`、`start_export` / `enumerate_h264_encoders` 追加は `#761`、`start_minimap` / `detect_minimap_regions` 追加は `#893`、`start_indicators` 追加は `#1106`、`start_clips` 追加は `#1131`、未使用 `tauri-plugin-shell` 撤去と監査最新化は `#742`。

## §1 spawn site 一覧（全 11 箇所）

| # | spawn site | spawn する process | 子孫プロセス | orphan risk | `apply_no_window` | `PROCESS_TRACKER` | Windows Job Object / Unix pgid | 備考 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `probe_video_with` (`video_server.rs`) | `ffprobe` (単発) | なし | なし | yes | no (`cmd.output().await`) | no | 短命 metadata 取得。`output().await` で親と寿命同期 |
| 2 | `ensure_thumbnail_exists` (`thumbnails.rs`) | `ffmpeg` (単発) | なし | なし | yes | no (`cmd.output().await`) | no | サムネイル生成、数百 ms 以内 |
| 3 | `extract_brightness_window_impl` (`thumbnails.rs`) | `ffmpeg` (単発) | なし | なし | yes | no (`cmd.output().await`) | no | preview 輝度抽出、rawvideo binary stdout を読取り (~1s) |
| 4 | `open_folder_in_explorer` (`process_tracker.rs`) | `explorer.exe` (Win) / `xdg-open` (Linux) | OS ファイルマネージャ | N/A (意図的 detach) | **no (意図的除外)** | **no** | no | Win32 GUI アプリのため console 窓なし。本アプリ終了後も残す設計（Win は `.raw_arg`、Linux は background wait task） |
| 5 | **`start_detect`** (`cli_runner/detect.rs`) | Python `allaganeye detect` | **ffmpeg N 個 (GPU/CPU chunk 並列、`gpu_detector.py` / `detector.py`)** | **あり (`#756` root cause)** | yes | **yes** | **yes** | `TrackedChild { child, job: Some(_), process_group }`。stdout JSON Lines を逐次読取り |
| 6 | `enumerate_h264_encoders` (`cli_runner/export.rs`) | Python `allaganeye encoder-slots` (単発 JSON) | なし | なし | yes | no (`cmd.output().await`) | no | `#761` 追加。短命 single-shot、子孫なし。`output().await` で親と寿命同期 |
| 7 | **`start_export`** (`cli_runner/export.rs`) | Python `allaganeye export` | **ffmpeg N 個 (並列 export worker)** | **あり** | yes | **yes** | **yes** | `#761` 追加。stdin 経由で metadata JSON を送り EOF で閉じて stdout JSON Lines を読取り |
| 8 | **`start_minimap`** (`cli_runner/minimap.rs`) | Python `allaganeye minimap --region ...` | **ffmpeg N 個 (並列 crop encode worker)** | **あり** | yes | **yes** | **yes** | `#893` 追加。crop モード。並列 ffmpeg を起動するため tree-kill 必須 |
| 9 | **`detect_minimap_regions`** (`cli_runner/minimap.rs`) | Python `allaganeye minimap --json` | **ffmpeg (フレーム抽出)** | **あり** | yes | **yes** | **yes** | `#893` 追加。提案モード。exit 0 / 4 を成功扱い。中断時に子孫を回収 |
| 10 | **`start_indicators`** (`cli_runner/indicators.rs`) | Python `allaganeye indicators` | **ffmpeg (rawvideo パイプ読出し)** | **あり** | yes | **yes** | **yes** | `#1106` 追加。試合区間の逐次走査中に ffmpeg パイプを開くため tree-kill 必須 |
| 11 | **`start_clips`** (`cli_runner/clips.rs`) | Python `allaganeye clips` | **ffmpeg N 個 (並列クリップ切出し)** | **あり** | yes | **yes** | **yes** | `#1131` 追加。`export_matches` 経由で並列 ffmpeg を起動するため tree-kill 必須 |

> `gui/src-tauri/src/process_util/mod.rs` の単体テストが `gui/src-tauri/src/**/*.rs` 全体の全 11 箇所（`apply_no_window` 10 箇所 + `open_folder_in_explorer` 除外、tracked 6 箇所）と未登録 spawn 不在を自動検査しているため、新しい `Command::new(` または `track_child(` を追加すると CI が自動で失敗して監査漏れを防ぐ。

## §2 `#756` プロセス木終了の挙動（tracked CLI 6 サイト）

### 2.1 なぜ tracked CLI 6 サイトに Job Object と process group が必要か

`start_detect`・`start_export`・`start_minimap`・`detect_minimap_regions`・`start_indicators`・`start_clips` の 6 箇所は Python CLI (`allaganeye`) を起動し、Python 側が内部で 1 個または N 個の `ffmpeg` 子孫プロセスを起動する。Windows の `TerminateProcess`（`tokio::process::Child::kill().await`）も Unix の単体 `SIGKILL` も**直接の子プロセスしか終了させない**ため、Python だけが終了して `ffmpeg` 子孫が親なしの孤児として残留する（`#756` root cause）。

残りの 5 箇所は以下の方針で対象外としている。

- **#1〜#3（`probe_video_with` / `ensure_thumbnail_exists` / `extract_brightness_window_impl`）**: 単発の `ffprobe` / `ffmpeg` を `output().await` で同期実行し、子孫プロセスを起動しない。
- **#6（`enumerate_h264_encoders`）**: 単発 JSON を返す Python CLI を `output().await` で同期実行し、子孫プロセスを起動しない。
- **#4（`open_folder_in_explorer`）**: ユーザーのファイルマネージャ UI は本アプリ終了後も残す設計である。Job Object や process group に入れるとアプリ終了時にファイルマネージャまで道連れに終了してしまうため、意図的に `PROCESS_TRACKER` へ登録せず、`apply_no_window` も適用しない。

### 2.2 Windows Job Object と Unix process group の動作

- **Windows (`gui/src-tauri/src/process_util/job_object.rs` の [`ProcessJob`](../gui/src-tauri/src/process_util/job_object.rs))**:
  1. `CreateJobObjectW(None, None)` で名前なし Job を作成する。
  2. `SetInformationJobObject` で `JOBOBJECT_EXTENDED_LIMIT_INFORMATION.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` を設定する。
  3. 各 tracked サイトの `cmd.spawn()` 直後に `AssignProcessToJobObject(job_handle, python_handle)` で Python CLI プロセスを Job へ割り当てる。
  4. `TrackedChild { child, job: Some(_), process_group }` に Job handle を保持し、`PROCESS_TRACKER` に登録する。
  5. キャンセルまたは終了確認時に `kill_tracked_processes` が `PROCESS_TRACKER` を drain すると `TrackedChild` と `ProcessJob` が drop される。
  6. `ProcessJob::drop` が `CloseHandle(job_handle)` を呼び、Windows カーネルが `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` を発火して **割り当てたプロセスと全子孫を一括終了**させる。
  - Python が起動する `ffmpeg` は親プロセス（Python）の Job 所属を継承するため、`JOB_OBJECT_LIMIT_BREAKAWAY_OK` を明示しない限り自動的に同じ Job に含まれる。
- **Unix / WSL2 (`gui/src-tauri/src/process_util/mod.rs` の `apply_process_group`)**:
  1. 6 つの tracked サイトすべてで `spawn()` 前に `process_util::apply_process_group(&mut cmd)`（`Command::process_group(0)`）を呼び、子プロセスを自身のプロセスグループリーダー（PGID == child PID）にする。
  2. 起動後に `TrackedChild.process_group` に PGID を記録する。
  3. `kill_tracked_processes` および起動直後エラー時の `abandon_spawned_child` が `libc::kill(-pgid, SIGKILL)` でプロセスグループ全体へシグナルを送り、`ffmpeg` 子孫の孤児化を防ぐ。

### 2.3 happy path（キャンセルなし）での挙動

処理が正常完了するケースでは以下の順序で解放される。

1. Python CLI が終了し、child の `wait().await` が完了する。
2. `untrack_child(id).await` が `TrackedChild` から `child` を取り出し、Job handle を持つ `TrackedChild` が drop される。
3. Job 内のプロセスはすでに自然終了しているため、`KILL_ON_JOB_CLOSE` は対象なしの no-op になり、`CloseHandle(job_handle)` でカーネルハンドルだけが解放される。

このため、正常完了時の実行性能への影響はない。

## §3 親アプリ異常終了時の挙動

`on_window_event(CloseRequested)` ハンドラを通らずに親 Tauri アプリが異常終了するケース（panic や OS 側の強制終了）では、Windows カーネルが親プロセス終了時に保持ハンドルをすべて解放する。その結果、`ProcessJob` のハンドルも閉じられて `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` が発火し、Python CLI と `ffmpeg` 子孫がカーネル側で確実に回収される。

これが、親アプリが生きていないと呼び出せない `taskkill /T /F /PID` よりも Job Object 方式を採用した理由である。

## §4 検証手順（実機テスト）

CI は単体テスト中心であり、実際の Windows カーネルによるプロセス木回収とコンソール窓非表示は以下の手順で実機確認する。

1. リリース相当または `cd gui && npm run tauri dev` でアプリを起動する。
2. detecting 画面へ進み（動画ドロップ → [OK — 検知開始]）、Task Manager の詳細タブで `python.exe`（または frozen `allaganeye.exe`）と `ffmpeg.exe` が複数起動していること、および CMD 窓が表示されないことを確認する。
3. GUI ウィンドウの `×` を押し、ConfirmExitModal で [終了] を選択する。
4. Task Manager で以下を確認する。
   - `allaganeye` CLI プロセスが **0 個** であること
   - `ffmpeg.exe` 子孫プロセスが **0 個** であること
   - `open_folder_in_explorer` で開いた `explorer.exe` が終了せず残っていること

### 4.1 障害シナリオ

- 検知中に Tauri アプリが panic（例: `dev_force_panic` コマンド）したあと、Task Manager で CLI と `ffmpeg` のプロセスがすべて消滅することを確認する。
- 検知・書き出し・minimap・indicators・clips の各処理で中断操作を行ったあと、子孫プロセスが残らないことを確認する。

## §5 未対応・対象外

| 項目 | 状態 | 理由 |
| --- | --- | --- |
| `enumerate_h264_encoders` の Job 化 | 不要 | Python 単発 single-shot JSON 出力。子孫なし、`output().await` で同期完了 |
| `taskkill /T /F /PID` fallback | 不要 | Job Object 方式が異常終了時も含めて確実に回収できる |
| `JOB_OBJECT_LIMIT_BREAKAWAY_OK` の救済 | 該当なし | 現状 Python も `ffmpeg` も BREAKAWAY を要求しない |
| Unix / Linux のプロセス木終了 (`apply_process_group`) | **対応済み** | 全 6 tracked CLI サイトで `Command::process_group(0)` + `kill(-pgid, SIGKILL)` を適用済み（WSL2 E2E・`gui-rust-linux` CI で検証） |
| macOS の個別対応 | 対象外 | 配布・サポート対象は Windows のみ |

将来的に新しい外部プロセス spawn site を追加する場合は、本ドキュメントの §1 表と `gui/src-tauri/src/process_util/mod.rs` の期待サイト一覧を更新し、子孫プロセスを起動する経路には必ず Windows Job Object と Unix `apply_process_group` の両方を適用する。

## §6 なぜ `tauri-plugin-shell` へ移行せず `tokio::process::Command` を継続するか（#742 決定）

`#742` では Rust バックエンドの spawn site を `tauri-plugin-shell::Command` へ移行する案を再評価し、**移行を中止して `tokio::process::Command` を継続し、未使用の `tauri-plugin-shell` 依存と `shell:*` 権限を撤去する**方針を確定した。根拠は以下の 7 点である。

1. **Windows Job Object (`#756`) によるプロセス木終了**: `AssignProcessToJobObject` に生の Win32 プロセスハンドルが必要だが、`tauri-plugin-shell` の `CommandChild` は生ハンドルを公開しない。
2. **Unix process group 制御**: `Command::process_group(0)` と `kill(-pgid, SIGKILL)` による WSL2 / Linux での子孫回収に `tokio::process::Command` の OS 拡張が必須である。
3. **`explorer.exe` の `.raw_arg` と引用符制御**: カンマを含むパスを誤解釈させないため、Windows では `tokio::process::Command::raw_arg` で常に二重引用符を付けて渡している（`open_folder_in_explorer`）。Linux でも `resolve_linux_open_target` で正規化した絶対パスを `xdg-open` へ渡している。
4. **バイナリ stdout の直接読取り**: `extract_brightness_window_impl` は `ffmpeg` の rawvideo バイナリストリームを `output().await` でそのまま受け取る。
5. **stdin への JSON 書き込みと EOF 制御**: `start_export` は `metadata.json` を stdin 経由で流し込み、書き込み完了後に `drop(stdin)` で EOF を明示送信する。
6. **`AppHandle` 非依存の単体テスト**: `probe_video_with` や `extract_brightness_window_impl` 等は `AppHandle` を必要とせず、純粋な `cargo test --lib` で直接テストできる。
7. **動的 CLI パス解決と最小権限**: Portable ZIP 同梱の `allaganeye.bat` / frozen `allaganeye.exe` や開発環境の `python -m allaganeye` を実行時解決しており、静的な sidecar 定義に収まらない。さらにフロントエンドから `shell:allow-execute` / `shell:allow-spawn` を許可したまま放置するより、未使用の `tauri-plugin-shell` 依存・`.plugin(tauri_plugin_shell::init())`・`shell:*` 権限をすべて撤去して、Rust の明示的な `#[tauri::command]` だけを通す方が攻撃面を小さく保てる。

## §7 関連

- 実装: `gui/src-tauri/src/process_util/job_object.rs`・`gui/src-tauri/src/process_util/mod.rs`・`gui/src-tauri/src/process_tracker.rs`（`TrackedChild` / `track_child`）・`gui/src-tauri/src/cli_runner/`（全 6 tracked CLI サイト）
- 整合性テスト: `gui/src-tauri/src/process_util/mod.rs` の `all_tauri_sources_apply_no_window_at_all_spawn_sites`・`all_tauri_sources_apply_process_group_at_all_tracked_spawn_sites`（全 `gui/src-tauri/src/**/*.rs` 横断検査、新規 spawn site 追加時の自動検出テストを含む）
- CLI 呼び出し SSoT: [docs/system-architecture.md](system-architecture.md) §2.3（`scripts/check-doc-code-refs.mjs` が CLI 7 サイトを CI で照合）
- 結合テスト: `gui/src/__tests__/flow.integration.test.tsx` の `flow N: window close (CloseRequested) while detecting reaps the run (#756)`（window-close 経路）、`flow G` + `DetectingScreen.test.tsx`（[中断] 経路）
- 元 issue: `#743`（audit task）、`#756`（orphan bug fix）、`#742`（`tauri-plugin-shell` 移行中止・未使用プラグイン撤去・監査穴修正）
- 関連: `#523`（CloseRequested → ConfirmExitModal 初期実装）、`#466` / `#761`（export）、`#893`（minimap）、`#1106`（indicators）、`#1131`（clips）
