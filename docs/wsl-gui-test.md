# WSL2 + Xvfb GUI E2E テスト

WSL2 (Ubuntu 24.04 / ext4) の日常開発環境上で、Tauri GUI をヘッドレスにビルド・起動・操作・スクリーンショット取得するための手順とクリーンアップ機構をまとめる（二拠点並列開発における WSL2 拠点の責務分担は [`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows) を参照）。

> **GUI 評価の標準機構**: GUI 変更の評価では本機構（`scripts/wsl-gui-e2e.sh` / `--workflow`）を使う。
> ルールは `AGENTS.md` §Iron Law 6、運用は skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md)。
> 実行できない場合は 1 行で未実施理由を記録し、ユーザー実機検証へフォールバックする。

## 構成

| 層 | 役割 |
| --- | --- |
| `scripts/wsl-gui-e2e.sh` | WSL2/Linux 側のエントリポイント。フロントエンドを `VITE_E2E_SEAM=1` で build、debug Tauri バイナリを build、専用 Xvfb を起動し、終了時に全て後始末する |
| `scripts/e2e/gui-smoke.mjs` | Node 22 組込み `fetch` のみの WebDriver クライアント。`tauri-driver` + `/usr/bin/WebKitWebDriver` で実アプリを操作する (`AE_E2E_WORKFLOW=1` で workflow モード) |
| `scripts/e2e/prepare_workflow.py` | workflow 用の合成動画・検知キャッシュ・bootstrap `metadata.json` を準備する (`--workflow` 時のみ) |
| `scripts/wsl-gui-cleanup.sh` | クラッシュ後の stale run dir / 残存プロセス掃除、`--build-cache` での容量回収、`--workspace` での WSL チェックアウト削除 |

E2E スモーク (`gui-smoke.mjs`) が確認する内容:

1. 実 Tauri ウィンドウの起動と DropScreen の描画
2. `VITE_E2E_SEAM=1` の dialog seam → `probe_video` (Rust + ffprobe) → 選択カード
3. キャンセルで idle に戻る遷移
4. drag seam → `probe_video` → 選択カード
5. 各段階のスクリーンショット (1440x900 PNG)

`--workflow` 指定時は `gui-smoke.mjs` が以下の実操作を順に実行し、出力 MP4 を
`ffprobe` で検証する (スクリーンショットは `artifacts/`):

1. DropScreen → 検知確認 → 検知完了 (`detect` は事前シードした `.detection_cache.json` で cache hit、bootstrap metadata の `indicator_layout` / `events` 2 件を `reuse_indicators` が再利用)
2. ExportScreen: 出力先を指定して `書き出し開始` → `match_001.mp4` が生成される
3. MinimapScreen: 領域 `0,0,160,90` を指定して `切抜き開始` → 切り抜き MP4 が生成される
4. ClipsScreen: KO イベント 1 件を `切り抜く` → クリップ MP4 が生成され `成功 1 / 失敗 0` が表示される
5. ClipsScreen: 上位 N 件に `2` を入力して `上位 2 件を切り抜く` → ハイライトごとの 2 本 (`clip_001_*` / `clip_002_*`) が生成され `成功 2 / 失敗 0` が表示される

`VITE_E2E_SEAM=1` はテスト専用フック (`window.__ALLAGANEYE_E2E_OPEN_DIALOG__` /
`window.__ALLAGANEYE_E2E_EMIT_DRAG__`) を有効にする。通常の build では seam は無効。

## 1. WSL2 初期セットアップ (一度だけ)

Ubuntu 24.04 を想定。sudo が必要なのは apt のみ。

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential pkg-config libssl-dev libgtk-3-dev \
  libwebkit2gtk-4.1-dev webkit2gtk-driver \
  librsvg2-dev libayatana-appindicator3-dev libxdo-dev \
  python3-venv python3-pip ffmpeg xdg-utils \
  xvfb xdotool wmctrl x11-utils imagemagick \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
  fonts-noto-cjk

# Node.js 24+ 推奨 (ランナーの最低要件は Node 22+ だが、GUI mutation testing は 24+ 必須。
# Ubuntu 24.04 の既定 nodejs は 18 のため NodeSource を使う。nodejs パッケージに npm も含まれる)
curl -fsSL https://deb.nodesource.com/setup_24.x | sudo -E bash -
sudo apt-get install -y nodejs
node --version   # v24 以上推奨 (v22 以上であることをランナーが検証する)
npm --version

# ユーザー領域の Rust toolchain (sudo 不要)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
source "$HOME/.cargo/env"

# Tauri 公式の Linux WebDriver プロキシ
cargo install tauri-driver --locked
```

- `xdg-utils` は GUI の「フォルダを開く」(`xdg-open`) 用。
- `x11-utils` は Xvfb 起動確認に使う `xdpyinfo` を提供する。
- `ffmpeg` は apt 版で動くが、検出精度の byte-exact 比較をする場合は CI と同じ
  BtbN linux64 LGPL を `ALLAGANEYE_FFMPEG` で指定する。
- `--workflow` は Python CLI (`detect` / `export` / `minimap` / `clips`) を実際に起動するため、WSL2 側に `.venv` が必要。main repo 直下で `uv venv --python 3.11.18 --seed .venv`（または `python3 -m venv .venv`）→ `.venv/bin/pip install -e ".[dev]" -c constraints.txt` を済ませておく。`wsl-gui-e2e.sh` の `resolve_venv_bin` はまず `$REPO_ROOT/.venv/bin/python3` を探し、linked worktree で不在の場合は `git rev-parse --git-common-dir` 経由で main repo の `.venv/bin` へ自動フォールバックして `PATH` 先頭に置く（Rust の `resolve_python_fallback` が Linux で `python3` を使う経路に解決させる）。
- WSL2 日常開発で併せて導入する `pwsh`（PowerShell 7 Linux 版）・`shellcheck`・Python 3.11.18 (`uv`) の手順は [`docs/developer-setup.md`](developer-setup.md) §1 を参照。

## 2. WSL 側の作業チェックアウト

WSL2 日常開発では、WSL の ext4（例: `$HOME/projects/allaganeye`）に置いた常設リポジトリ、およびそこから作成した linked worktree 上でそのまま開発・E2E 実行を行う（別 clone への手動同期は不要）。Windows 側の git worktree（`/mnt/e/...`）は `.git` ファイルが `E:/...` を指すため WSL の git から使えず、`/mnt/e` 上の `node_modules` / `target` は速度・プラットフォーム差の面で共有しない。

> **補足 (Windows 側だけで作業した変更を WSL2 で一時検証したい場合)**: Windows 側の main repo をローカル remote として使い捨ての shared clone（例: `$HOME/allaganeye-wsl`）を作り、ブランチを fetch して検証できる。検証後にこの一時 clone を消す用途が後述の `--workspace` である（常設の WSL2 開発リポジトリには `--workspace` を使わない）。
>
> ```bash
> git clone --shared --branch develop-0.4.0 \
>   /mnt/e/projects/kobutachan-tools/kobutachan-allaganeye \
>   "$HOME/allaganeye-wsl"
> ```

## 3. 実行

WSL2 のリポジトリ（または linked worktree）ルートで直接実行する:

```bash
bash scripts/wsl-gui-e2e.sh            # スモーク (DropScreen + probe_video)
bash scripts/wsl-gui-e2e.sh --workflow # 実操作 workflow (detect / export / minimap / clips)
```

> **補足 (Windows 側端末から実行する場合)**:
>
> ```powershell
> wsl.exe -d Ubuntu -- bash -lc 'cd "$HOME/projects/allaganeye" && bash scripts/wsl-gui-e2e.sh --workflow'
> ```

オプション:

| オプション | 意味 |
| --- | --- |
| `--skip-build` | 前回の E2E build 済みバイナリを使う（初回や seam 未埋込 build では使わない） |
| `--keep-temp` | 一時ディレクトリ（スクリーンショット・ログ）を残す。確認後に必ず掃除する |
| `--fixture PATH` | 既定の `tests/fixtures/smoke_3s.mp4` の代わりに使う動画（相対パス可、解像度は ffprobe で自動検出して検証）。`--workflow` 併用時は `$RUN_DIR` 内へコピーしてから `prepare_workflow.py` を実行するため、元動画の隣には書き込まない |
| `--workflow` | detect → export → minimap → clips の実操作 E2E を実行する。既定では合成動画を生成し、チェックアウトの `.venv` が必要（`--fixture` を併用すると既存動画で実行） |

ランナーは build を伴う実行時のみ、既存の `gui/dist` を同一 FS 上の
`gui/.dist-e2e-backup.<pid>.<starttime>` へ atomic に退避し、終了時（成功・失敗・シグナル）に元の
`gui/dist` を復元する（`--skip-build` 時は退避・復元しない）。退避先が既に存在する場合は上書きせず
エラー停止する。build 中は sibling marker `gui/.dist-e2e-active`
（`<pid>.<starttime>`）を置き、SIGKILL 後の `scripts/wsl-gui-cleanup.sh` が
「その実行が作った seam build の `gui/dist`」と「利用者が後から作った build」を区別できるようにする。
marker は build 開始前に noclobber（`O_CREAT|O_EXCL`）で原子的に取得し、既存 marker
（実行中または未回収クラッシュ）があれば `gui/dist` に触る前にエラー停止する
（その場合は先に `bash scripts/wsl-gui-cleanup.sh --apply` を実行する）。並行起動の
2 本目も同じ原子取得で拒否される。
復元は「現在の `gui/dist` を退避 → backup を `gui/dist` へ rename → 旧 dist を削除」
の順で行い、途中で失敗したら旧 dist を戻して backup を残すので、`scripts/wsl-gui-cleanup.sh` で回収できる。

バイナリは一時ディレクトリへコピーして実行し、実行時環境は `$RUN_DIR` 配下へ隔離する:

- `recent.json` / `logs/` / `cache/`（実行ファイル基準）
- `HOME` / `TMPDIR` / `XDG_DATA_HOME` / `XDG_CACHE_HOME` / `XDG_CONFIG_HOME` /
  `XDG_STATE_HOME` / `XDG_RUNTIME_DIR` / `MESA_SHADER_CACHE_DIR`
- `LOG_DIR_OVERRIDE` と `ALLAGANEYE_*` の上書き環境変数は unset する
- `AE_E2E_WORKFLOW` / `AE_E2E_WORKFLOW_DIR` は `--workflow` の有無から毎回明示的に設定/unset し、
  開発者シェルの継承値で smoke モードが workflow に入らないようにする

## 設計契約（所有権・破壊的操作・隔離）

過去の実装では PID/PGID をそのまま信頼し、コピーしたスクリプトが別ディレクトリを狙う余地を残し、
実 `$HOME` へ WebKit 状態が漏れる経路があった。現在は以下を不変条件として維持する:

1. **実行所有権 (run identity)**: ランナーは一意な `$RUN_DIR` を発行し、テスト用の子プロセスへ
   `AE_E2E_RUN_ID=$RUN_DIR` を継承させる。`pids` には `runner_pid` / `xvfb_pid` / `driver_pgid` に
   加えて `/proc/<pid>/stat` の `starttime`（PID 再利用を区別するプロセス実体 ID）を記録する。
   クリーンアップは `PID+starttime`、`AE_E2E_RUN_ID` 環境、`$RUN_DIR/app/allaganeye-gui` の
   完全一致 cmdline のいずれかで所有を証明できたプロセスだけを signal し、曖昧な記録は
   fail-closed でスキップする。
2. **破壊的操作の前提検証**: `wsl-gui-e2e.sh` は repo layout（`pyproject.toml` /
   `allaganeye/` / `gui/src-tauri`）を起動時に検証する。`wsl-gui-cleanup.sh` はスクリプト自身が
   チェックアウト内にあるときだけ repo 対象操作を行う（`/tmp` にコピーした場合は `--workspace`
   専用で、`--build-cache` は fail-closed）。`--workspace` は symlink / `/` / `HOME` /
   祖先 / `/mnt/*` / `HOME` と別ファイルシステム / `.git` または `pyproject.toml` または
   `allaganeye/` 不在を拒否する。
3. **環境隔離**: 上記のとおり `HOME`・XDG・TMPDIR・Mesa キャッシュを `$RUN_DIR` に閉じ込め、
   実行後に実 `$HOME` へ状態を残さない。

失敗経路でも子プロセスを残さない: Rust 側の tracked spawn は spawn と登録の間に失敗した場合
`abandon_spawned_child` で Unix プロセスグループごと終了させる。

実行環境で固定している点:

- 専用 Xvfb (`1440x900x24`) を起動し、`GDK_BACKEND=x11` / `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` /
  `WEBKIT_DISABLE_DMABUF_RENDERER=1` / `LIBGL_ALWAYS_SOFTWARE=1` を設定する
- WebDriver capability は `tauri:options` のみ指定する (`browserName: "tauri"` を
  送ると `500 Failed to match capabilities` になる)
- 要素検索 endpoint は W3C 標準の `/session/{id}/element` を使う
- 検証する解像度文字列は fixture から ffprobe で取得し `AE_E2E_EXPECT_RESOLUTION` で渡す

## 4. クリーンアップ

### 通常実行

`scripts/wsl-gui-e2e.sh` の `EXIT` / `INT` / `TERM` trap が自動で行う:

- `AE_E2E_RUN_ID` が一致するプロセス（node / tauri-driver 配下 / WebKitWebDriver / app / Xvfb）と
  staging バイナリのプロセスを停止
- 起動した Xvfb を停止し、lock ファイル内の PID が起動した Xvfb と一致する場合のみ
  `/tmp/.X<n>-lock` / X socket を掃除
- 記録した `driver_pgid`（PID+starttime・`tauri-driver` cmdline・run-id 環境が一致するときのみ）
  のプロセスグループを停止
- 一時退避した `gui/dist` を rollback 付きで復元
- `/tmp/allaganeye-wsl-e2e.*` の一時ディレクトリを削除 (`--keep-temp` 時を除く)

### クラッシュ後の回収・容量削減

`SIGKILL` など trap が走らない中断や、ビルドキャッシュを消したいとき:

```bash
# dry-run: 何を消すか確認
bash scripts/wsl-gui-cleanup.sh

# stale な run dir / 残存プロセスを実際に掃除
bash scripts/wsl-gui-cleanup.sh --apply

# ビルド成果物も削除 (gui/dist, gui/node_modules, gui/src-tauri/target)
# 実行中または dist 所有権が未解決の marker/backup がある場合は拒否される
bash scripts/wsl-gui-cleanup.sh --apply --build-cache

# 使い捨ての一時 clone 自体を削除する場合のみ使用 (常設の WSL2 開発リポジトリには使わない)
# (HOME 配下の ext4 かつ .git と pyproject.toml と allaganeye/ を持つ checkout のみ許可。
#  repo root 自身 / symlink / HOME・repo の祖先 / /mnt/* / HOME と別 FS は拒否)
cp scripts/wsl-gui-cleanup.sh /tmp/wsl-gui-cleanup.sh
bash /tmp/wsl-gui-cleanup.sh --apply --workspace "$HOME/allaganeye-wsl"
rm -f /tmp/wsl-gui-cleanup.sh
```

`--workspace` はスクリプト自身のチェックアウト (現在の repo root) を拒否するため、
削除したいチェックアウトとは別の場所から実行する。`/tmp` にコピーしたスクリプトは
repo root を検証できないため repo 対象の掃除を無効化して警告を出し、`--build-cache` は
エラーで停止する（`--workspace` だけを指定すること）。

`wsl-gui-cleanup.sh` は実行中の `wsl-gui-e2e.sh`（`runner_pid` + `starttime` が一致）を検出したら
その run dir をスキップする。記録された PID は `/proc/<pid>/stat` の `starttime` と
`/proc/<pid>/environ` の `AE_E2E_RUN_ID` / `/proc/<pid>/cmdline` を照合してから停止し、
`starttime` が無い・一致しない記録は fail-closed でスキップする。SIGTERM 後の SIGKILL 昇格でも
停止直前の `starttime` を再検証し、PID 再利用時に無関係なプロセスを signal しない。PID+starttime が一致する
記録は cmdline が想定外でも実行中扱いにしてスキップする（marker / backup の所有者判定も
同じ二段判定）。古いランナーが `SIGKILL` で残した `gui/.dist-e2e-backup.<pid>.<starttime>` は
`gui/dist` が不在なら復元し、両方存在する場合は警告して残す。`gui/.dist-e2e-active` が
残っていて backup があれば、その実行の seam build を退避して backup を復元してから marker を消す。
backup が無い marker は「退避前の元 dist」と「復元後の dist」を区別できないため、
`gui/dist` が存在する場合はどちらも削除せず警告して残す（ログ: `marker without backup`。手動で確認する）。marker の所有者が
実行中・内容不正・他 build と未接続な場合、または実行中/未解決の marker・backup・run がある場合は
fail-closed で残し、`--build-cache` も拒否する（ログ: `refusing --build-cache`）。

### 自動テスト

- `tests/scripts/test_wsl_gui_cleanup.sh` — クリーンアップの所有権検証・PID 再利用耐性・
  run-id kill・dist backup 復元・workspace ガード・`--build-cache` fail-closed を検証する
- `tests/scripts/test_wsl_gui_docs_drift.py` — CI job 表・前提パッケージ・CLI オプションの
  ドキュメント drift を検証する

## 制限事項

- ネイティブのファイルダイアログ / OS ドラッグ&ドロップは WebDriver で操作できないため、
  E2E は seam 経由で同じ React + Rust (`probe_video` → ffprobe) 経路を通す。
- Linux のフォント・描画 (WebKitGTK + ソフトウェア描画) は Windows の WebView2 と
  完全一致しない。スクリーンショット回帰は WSL 上で生成したベースライン同士で比較する。
- WSL の `/tmp/.X11-unix` が mode `0777` のため Xvfb は filesystem socket を作れず
  Linux abstract socket で待ち受ける。ランナーは `xdpyinfo -display ":<n>"` の疎通と
  X lock ファイルの PID 一致（lock が無い場合はプロセス生存）で起動確認する。
- 通常の E2E は DropScreen + probe_video のスモーク。`--workflow` を付けると
  detect / export / minimap / clips まで Python CLI 込みで検証する（合成動画は
  スコアバーやインジケータのグリフを持たないため、検知キャッシュと bootstrap
  metadata で 1 試合・1 KO イベントをシードする）。
- Unix のプロセスグループ kill は `kill_tracked_processes`（キャンセル / 終了フロー）
  経由でのみ実行され、Windows の Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) の
  ようにアプリ自体がクラッシュ / `SIGKILL` された場合の自動回収はされない。
  その場合は `scripts/wsl-gui-cleanup.sh --apply` で回収する
  （E2E プロセスは `AE_E2E_RUN_ID` で所有を証明して停止する）。
