# WSL2 + Xvfb GUI E2E テスト

Windows 11 Home では Sandbox が使えないため、WSL2 (Ubuntu 24.04) 上で
Tauri GUI をヘッドレスにビルド・起動・操作・スクリーンショット取得するための
手順とクリーンアップ機構をまとめる。

## 構成

| 層 | 役割 |
| --- | --- |
| `scripts/wsl-gui-e2e.sh` | WSL2/Linux 側のエントリポイント。フロントエンドを `VITE_E2E_SEAM=1` で build、debug Tauri バイナリを build、専用 Xvfb を起動し、終了時に全て後始末する |
| `scripts/e2e/gui-smoke.mjs` | Node 22 組込み `fetch` のみの WebDriver クライアント。`tauri-driver` + `/usr/bin/WebKitWebDriver` で実アプリを操作する |
| `scripts/wsl-gui-cleanup.sh` | クラッシュ後の stale run dir / 残存プロセス掃除、`--build-cache` での容量回収、`--workspace` での WSL チェックアウト削除 |

E2E スモーク (`gui-smoke.mjs`) が確認する内容:

1. 実 Tauri ウィンドウの起動と DropScreen の描画
2. `VITE_E2E_SEAM=1` の dialog seam → `probe_video` (Rust + ffprobe) → 選択カード
3. キャンセルで idle に戻る遷移
4. drag seam → `probe_video` → 選択カード
5. 各段階のスクリーンショット (1440x900 PNG)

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

# Node.js 22+ (Ubuntu 24.04 の既定 nodejs は 18 のため NodeSource を使う)
curl -fsSL https://deb.nodesource.com/setup_22.x | sudo -E bash -
sudo apt-get install -y nodejs
node --version   # v22 以上であること

# ユーザー領域の Rust toolchain (sudo 不要)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
source "$HOME/.cargo/env"

# Tauri 公式の Linux WebDriver プロキシ
cargo install tauri-driver --locked
```

- `xdg-utils` は GUI の「フォルダを開く」(`xdg-open`) 用。
- `ffmpeg` は apt 版で動くが、検出精度の byte-exact 比較をする場合は CI と同じ
  BtbN linux64 LGPL を `ALLAGANEYE_FFMPEG` で指定する。
- Python CLI を実際に起動する E2E (detect/export) を増やす場合は、WSL 側で
  `python3 -m venv .venv` → `pip install -e ".[dev]" -c constraints.txt` を
  済ませ、venv の `bin` を PATH 先頭に置く (`resolve_python_fallback` は Linux で
  `python3` を使う)。

## 2. WSL 側の作業チェックアウト

Windows 側の git worktree は `.git` ファイルが `E:/...` を指すため WSL の git から
使えず、`/mnt/e` 上の `node_modules` / `target` は実行速度・プラットフォーム差の
面で共有しない。WSL の ext4 (`$HOME` 配下) に専用 clone を置く:

```bash
# 例: Windows の main repo をローカル remote として shared clone
git clone --shared --branch develop-0.4.0 \
  /mnt/e/projects/kobutachan-tools/kobutachan-allaganeye \
  "$HOME/allaganeye-wsl"
```

> Windows worktree 側で編集した内容を試すときは、変更ファイルを WSL 側へ同期する
> (例: `cp` / `rsync`) か、別ブランチを push して WSL clone で fetch する。
> `ae-wsl-poc` のような一時 clone も同じ扱い。

## 3. 実行

```bash
cd "$HOME/allaganeye-wsl"
bash scripts/wsl-gui-e2e.sh
```

Windows の Zed 端末からは:

```powershell
wsl.exe -d Ubuntu -- bash -lc 'cd "$HOME/allaganeye-wsl" && bash scripts/wsl-gui-e2e.sh'
```

オプション:

| オプション | 意味 |
| --- | --- |
| `--skip-build` | 前回の E2E build 済みバイナリを使う（初回や seam 未埋込 build では使わない） |
| `--keep-temp` | 一時ディレクトリ（スクリーンショット・ログ）を残す。確認後に必ず掃除する |
| `--fixture PATH` | 既定の `tests/fixtures/smoke_3s.mp4` の代わりに使う動画（相対パス可、解像度は ffprobe で自動検出して検証） |

ランナーは build を伴う実行時のみ、既存の `gui/dist` を同一 FS 上の
`gui/.dist-e2e-backup.<pid>` へ atomic に退避し、終了時（成功・失敗・シグナル）に元の
`gui/dist` を復元する（`--skip-build` 時は退避・復元しない）。復元の `mv` に失敗した場合は
backup を残してエラー終了するので、`scripts/wsl-gui-cleanup.sh` で回収できる。

バイナリは一時ディレクトリへコピーして実行し、`recent.json` / `logs/` / `cache/`
（実行ファイル基準）に加えて `XDG_DATA_HOME` / `XDG_CACHE_HOME` / `XDG_CONFIG_HOME` /
`XDG_STATE_HOME` も `$RUN_DIR/xdg/` 配下へ隔離する（WebKitGTK の状態を実 `$HOME` に
残さない）。`LOG_DIR_OVERRIDE` は unset する。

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

- 起動した Xvfb を停止し、lock ファイル内の PID が起動した Xvfb と一致する場合のみ
  `/tmp/.X<n>-lock` / X socket を掃除
- 記録した `driver_pgid`（`/proc/<pid>/cmdline` が `tauri-driver` のときのみ）/
  staging バイナリのプロセスを停止
- 一時退避した `gui/dist` を復元
- `/tmp/allaganeye-wsl-e2e.*` の一時ディレクトリを削除 (`--keep-temp` 時を除く)

### クラッシュ後の回収・容量削減

`SIGKILL` など trap が走らない中断や、ビルドキャッシュを消したいとき:

```bash
# dry-run: 何を消すか確認
bash scripts/wsl-gui-cleanup.sh

# stale な run dir / 残存プロセスを実際に掃除
bash scripts/wsl-gui-cleanup.sh --apply

# ビルド成果物も削除 (gui/dist, gui/node_modules, gui/src-tauri/target)
bash scripts/wsl-gui-cleanup.sh --apply --build-cache

# WSL 側の作業チェックアウト自体を削除
# ($HOME 配下の ext4 かつ .git と pyproject.toml を持つ checkout のみ許可。
#  repo root 自身 / symlink / $HOME・repo の祖先 / /mnt/* は拒否)
cp scripts/wsl-gui-cleanup.sh /tmp/wsl-gui-cleanup.sh
bash /tmp/wsl-gui-cleanup.sh --apply --workspace "$HOME/allaganeye-wsl"
rm -f /tmp/wsl-gui-cleanup.sh
```

`--workspace` はスクリプト自身のチェックアウト (現在の repo root) を拒否するため、
削除したいチェックアウトとは別の場所から実行する（上記のように `/tmp` へコピーして
実行する。他の掃除対象はスクリプト位置基準なので `--workspace` 以外と併用しない）。

`wsl-gui-cleanup.sh` は実行中の `wsl-gui-e2e.sh`（`runner_pid` が生存）を検出したら
その run dir をスキップし、PID は `/proc/<pid>/cmdline` の内容一致と `> 1` を確認してから
停止する。`SIGKILL` 中断で残った `gui/.dist-e2e-backup.<pid>` は `gui/dist` が不在なら
復元し、両方存在する場合は警告して残す。

## 制限事項

- ネイティブのファイルダイアログ / OS ドラッグ&ドロップは WebDriver で操作できないため、
  E2E は seam 経由で同じ React + Rust (`probe_video` → ffprobe) 経路を通す。
- Linux のフォント・描画 (WebKitGTK + ソフトウェア描画) は Windows の WebView2 と
  完全一致しない。スクリーンショット回帰は WSL 上で生成したベースライン同士で比較する。
- WSL の `/tmp/.X11-unix` が mode `0777` のため Xvfb は filesystem socket を作れず
  Linux abstract socket で待ち受ける。ランナーは socket ファイルではなくプロセス生存で
  起動確認する。
- 現状の E2E は DropScreen + probe_video のスモーク。detect/export まで含む E2E は
  Python venv・短尺動画 fixture・テスト用 stop 経路を別途整備して拡張する。
- Unix のプロセスグループ kill は `kill_tracked_processes`（キャンセル / 終了フロー）
  経由でのみ実行され、Windows の Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) の
  ようにアプリ自体がクラッシュ / `SIGKILL` された場合の自動回収はされない。
  その場合は `scripts/wsl-gui-cleanup.sh --apply` で回収する。
