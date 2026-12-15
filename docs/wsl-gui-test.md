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
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
  gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly gstreamer1.0-libav \
  fonts-noto-cjk xdotool wmctrl x11-utils imagemagick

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
| `--fixture PATH` | 既定の `tests/fixtures/smoke_3s.mp4` の代わりに使う動画 |

ランナーは開始時に既存の `gui/dist` を一時退避し、`VITE_E2E_SEAM=1` で再 build 後に
終了時（成功・失敗・シグナル）へ元の `gui/dist` を復元する。バイナリは一時ディレクトリへ
コピーして実行するので、`recent.json` / `logs/` などの実行時生成物も一時ディレクトリと
一緒に消える。

実行環境で固定している点:

- 専用 Xvfb (`1440x900x24`) を起動し、`GDK_BACKEND=x11` / `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` /
  `WEBKIT_DISABLE_DMABUF_RENDERER=1` / `LIBGL_ALWAYS_SOFTWARE=1` を設定する
- WebDriver capability は `tauri:options` のみ指定する (`browserName: "tauri"` を
  送ると `500 Failed to match capabilities` になる)
- 要素検索 endpoint は W3C 標準の `/session/{id}/element` を使う

## 4. クリーンアップ

### 通常実行

`scripts/wsl-gui-e2e.sh` の `EXIT` / `INT` / `TERM` trap が自動で行う:

- 起動した Xvfb を停止し `/tmp/.X<n>-lock` / X socket を掃除
- 記録した `driver_pgid` / staging バイナリのプロセスを停止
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

# WSL 側の作業チェックアウト自体を削除 (repo root / $HOME / / は拒否)
bash scripts/wsl-gui-cleanup.sh --apply --workspace "$HOME/allaganeye-wsl"
```

`--workspace` は `scripts/wsl-gui-cleanup.sh` を含む repo root を拒否するため、
現在のチェックアウトを誤って消すことはない。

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
