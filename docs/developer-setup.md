# Developer Setup Guide

このドキュメントは **開発者向け** の手順書です。ソースコードから allaganeye を動かしたい場合、または動作確認やパッケージ変更を行いたい場合のみ参照してください。

一般ユーザーは [Quick Start Guide](quickstart.md) の Portable ZIP 配布物を利用してください（Git / Rust / Node.js / ffmpeg の個別インストールは不要です）。

## 1. 前提条件の確認

本プロジェクトは **WSL2 (Ubuntu 24.04 / ext4) + Windows (NTFS) の二拠点並列開発** を採用しています（責務分担の正: [`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)）。エンドユーザー向けの配布ターゲットは引き続き Windows のみです。

基本の開発セットアップには以下のソフトウェアが必要です:

- **Git**: ソースコードの取得・更新に使います
- **Rust 安定版 (`rustup`)**: ネイティブ CLI (`allaganeye`)・コア (`allaganeye-core`)・Tauri バックエンド (`allaganeye-gui`) のビルドとテストに使います（必要に応じて `cargo-nextest` と `cargo-mutants` を導入します）
- **Node.js 24+ / npm**: `gui/` ビルド・テスト、GUI mutation testing（`@mizchi/mutator` が Node 24+ 必須、`docs/testing-guide.md` 参照）、および `scripts/*.mjs` / `scripts/tests/*.test.mjs` の repo guard テスト実行に使います。Markdown lint は `scripts/check-markdownlint.sh` が SHA256 検証済みの `rumdl` バイナリを自動でキャッシュします
- **ffmpeg / ffprobe 8.1 LGPLv3 推奨**: 動画の解析・分割エンジンです。最低 4.1 で動作しますが、CI / Portable ZIP は BtbN の LGPLv3 `n8.1.3` shared（Windows は `win64-lgpl-shared`、WSL2/Linux は `linux64-lgpl-shared`）に固定しているので同系列を推奨します
- **WSL2 日常開発の追加ツール**:
  - **`pwsh` (PowerShell 7 Linux 版)**: `node scripts/check-feature-announcement.mjs` と `scripts/tests/check-feature-announcement.test.mjs` を CI (`ubuntu-latest`) と同じ条件で WSL2 上で pass させるために導入する
  - **`shellcheck`**: `scripts/*.sh` の静的検査（CI `shellcheck` と同じ検証をローカルで事前実行するため）
  - **WebKitGTK / Xvfb / `tauri-driver`**: GUI ビルドおよびヘッドレス GUI E2E (`scripts/wsl-gui-e2e.sh`) 用。導入コマンドは [`docs/wsl-gui-test.md`](wsl-gui-test.md) §1 を参照

### Git

```bash
git --version
```

#### インストール方法

**Windows**（いずれか 1 つ）:

```bash
# git-scm.com からインストーラをダウンロード（推奨）
# https://git-scm.com/downloads/win → デフォルト設定でインストール

# winget
winget install Git.Git
```

**macOS**:

```bash
# Xcode Command Line Tools（推奨）
xcode-select --install

# Homebrew
brew install git
```

**Linux (Ubuntu/Debian)**:

```bash
sudo apt update && sudo apt install git
```

#### インストール確認

```bash
git --version   # "git version 2.x" 以上が表示されること
```

### Rust ツールチェーン

```bash
rustc --version
cargo --version
```

[rustup](https://rustup.rs/) で安定版を導入し、テスト用に `cargo-nextest`（必要に応じて差分 mutation 用の `cargo-mutants`）を入れます。

```bash
cargo install cargo-nextest --locked
```

### ffmpeg / ffprobe (4.1 以上)

```bash
ffmpeg -version
ffprobe -version
```

**推奨: ffmpeg 8.1 LGPLv3** (CI / Portable ZIP と同じ系列)。**最低バージョン: 4.1**（`-avoid_negative_ts make_zero` 等の機能を使用）が、CI / Portable ZIP 同梱版との挙動差を避けるため 8.1 LGPLv3 を推奨します。

#### インストール方法

**Windows**:

**推奨: BtbN の LGPLv3 ビルド** (CI / Portable ZIP と同一系列、#508)。[BtbN/FFmpeg-Builds/releases](https://github.com/BtbN/FFmpeg-Builds/releases) の monthly snapshot から `ffmpeg-n8.1-*-win64-lgpl-shared*.zip` (実アセット名は `ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip` のように末尾に snapshot 系列が付く場合がある) をダウンロードして任意のフォルダに展開し、`ALLAGANEYE_FFMPEG` にその `bin/` を指定します:

```bash
# 現在のセッションのみ
set ALLAGANEYE_FFMPEG=C:\path\to\ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1\bin
```

パッケージマネージャ経由でも動作しますが、いずれも **GPL ビルド**であり CI / Portable ZIP 同梱版 (LGPLv3) とライセンス系列が異なります。手軽さを優先する場合のみ使ってください:

```bash
# winget (GPL ビルド)
winget install Gyan.FFmpeg

# scoop (GPL ビルド)
scoop install ffmpeg

# Chocolatey (GPL ビルド)
choco install ffmpeg
```

`winget` のインストール先は自動検索されるため、`Gyan.FFmpeg` を使う場合 PATH 設定は通常不要です (後方互換、`crates/allaganeye-core/src/ffmpeg_path.rs`)。

**macOS**:

```bash
brew install ffmpeg
```

**WSL2 / Linux (Ubuntu/Debian)**:

```bash
# 基本導入 (apt 版でも多くの unit test / GUI E2E は動作)
sudo apt update && sudo apt install ffmpeg
```

CI と同一の BtbN LGPLv3 8.1 系列で揃える場合（検出・クリップ出力の比較時推奨）は、[BtbN/FFmpeg-Builds/releases](https://github.com/BtbN/FFmpeg-Builds/releases) の monthly snapshot から `ffmpeg-n8.1-*-linux64-lgpl-shared-8.1.tar.xz` を展開し、`ALLAGANEYE_FFMPEG` にその `bin/` を指定します（現行の固定タグ・SHA256 は [§9](#9-依存ツールffmpeg-バージョン更新チェックリスト) および `.github/workflows/ci.yml` を参照）。

#### インストール確認

```bash
ffmpeg -version   # "ffmpeg version 8.1" (推奨) または "ffmpeg version 4.x" 以上が表示されること
ffprobe -version  # 同上
```

**PATH が通らない場合**: Allagan Eye は winget のインストール先を自動検索するため、多くの場合 PATH の手動設定は不要です。自動検索で見つからない場合は `ALLAGANEYE_FFMPEG` 環境変数に ffmpeg/ffprobe の入ったディレクトリを指定してください:

```bash
# Windows（現在のセッションのみ）
set ALLAGANEYE_FFMPEG=C:\path\to\ffmpeg\bin

# Linux / macOS（現在のセッションのみ）
export ALLAGANEYE_FFMPEG=/path/to/ffmpeg/bin
```

**永続化する場合**:

```bash
# Windows: システム環境変数に追加（管理者権限不要）
setx ALLAGANEYE_FFMPEG "C:\path\to\ffmpeg\bin"

# Linux (bash): ~/.bashrc に追記
echo 'export ALLAGANEYE_FFMPEG=/path/to/ffmpeg/bin' >> ~/.bashrc

# macOS (zsh): ~/.zshrc に追記
echo 'export ALLAGANEYE_FFMPEG=/path/to/ffmpeg/bin' >> ~/.zshrc
```

### WSL2 追加ツール (`pwsh` / `shellcheck` / Node.js 24+)

WSL2 で repo guard テスト全件（`scripts/tests/check-feature-announcement.test.mjs` 含む）・`shellcheck`・GUI mutation testing をローカルで完結させるため、以下を導入します:

```bash
# PowerShell 7 (pwsh) — Ubuntu 24.04 公式 Microsoft apt リポジトリ
sudo apt-get update
sudo apt-get install -y curl wget apt-transport-https software-properties-common
source /etc/os-release
wget -q -O /tmp/packages-microsoft-prod.deb "https://packages.microsoft.com/config/ubuntu/${VERSION_ID}/packages-microsoft-prod.deb"
sudo dpkg -i /tmp/packages-microsoft-prod.deb
rm -f /tmp/packages-microsoft-prod.deb
sudo apt-get update
sudo apt-get install -y powershell

# shellcheck (シェルスクリプト静的検査、CI shellcheck と同一用途)
sudo apt-get install -y shellcheck

# Node.js 24+ (npm 同梱。gui/ および mutation testing で 24+ 必須)
curl -fsSL https://deb.nodesource.com/setup_24.x | sudo -E bash -
sudo apt-get install -y nodejs
```

#### インストール確認

```bash
pwsh --version        # PowerShell 7.x
shellcheck --version  # ShellCheck 0.9+
node --version        # v24.x 以上
npm --version
```

GUI ビルド・ヘッドレス GUI E2E に必要な Rust / WebKitGTK / Xvfb / `tauri-driver` の導入は [`docs/wsl-gui-test.md`](wsl-gui-test.md) §1 を参照してください。

## 2. インストール

> **WSL2 では ext4 (`$HOME` 配下、例: `$HOME/projects/allaganeye`) に clone してください。** Windows 側 (`/mnt/e` 等) に置いた repo で WSL2 ビルドや git worktree を動かさないでください（速度・権限・`.git` パス不整合の原因になります）。

```bash
git clone https://github.com/Idios/kobutachan-allaganeye.git
cd kobutachan-allaganeye

# Rust CLI / core のビルド
cargo build -p allaganeye-cli

# GUI / guard 依存のインストール
cd gui && npm ci && cd ..
```

> SSH を使う場合: `git clone git@github.com:Idios/kobutachan-allaganeye.git`

### 外部基盤スキル（OpenCode ユーザー環境、#1236）

変更収束ワークフロー（[`docs/l2-workflow.md`](l2-workflow.md) §変更収束ワークフロー）で使用する `obra/superpowers` v7.1.0（MIT License）の基盤 5 スキルは、リポジトリ（`.agents/skills/`）には登録せず、開発者の OpenCode ユーザー環境ディレクトリ `~/.config/opencode/skills/` に配置する:

- `~/.config/opencode/skills/systematic-debugging/`
- `~/.config/opencode/skills/writing-plans/`
- `~/.config/opencode/skills/executing-plans/`
- `~/.config/opencode/skills/test-driven-development/`
- `~/.config/opencode/skills/verification-before-completion/`

各ディレクトリに `SKILL.md` と上流 MIT `LICENSE` を配置する。本リポジトリ固有のスキル（`impact-converge` / `scope-guard` / `review-pr` 等）のみ `.agents/skills/` で管理する。

## 3. 更新

```bash
cd kobutachan-allaganeye
```

最新版を取得します。`Cargo.lock` や `gui/package-lock.json` が変わった場合は `cd gui && npm ci` や再ビルドを行います。

```bash
git pull
cargo build -p allaganeye-cli
```

## 4. 開発用コマンド

```bash
# Rust 整形・Lint・テスト
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run -p allaganeye-core -p allaganeye-cli
cargo nextest run --lib --no-default-features -p allaganeye-gui

# Repo guard / スクリプトテスト (Node.js 22+)
node --test scripts/tests/*.test.mjs
node scripts/check-doc-code-refs.mjs
node scripts/check-agent-migration-sweep.mjs
bash scripts/check-markdownlint.sh

# Windows 実動画テスト (test-data/ 配置済み環境のみ)
cargo test -p allaganeye-cli --test gate_g1_obs_and_masked_baseline -- --ignored
```

### Windows: Pester v5 (scripts/ 用 PowerShell ユニットテスト)

`scripts/build-portable-zip.ps1` の関数ユニットテスト (`scripts/tests/`) は Pester v5 を使います。build-portable-zip.ps1 を変更する場合のみ必要で、Linux / macOS のみでの開発なら入れなくても構いません (CI が Windows runner で `installer-pester` ジョブとして常時実行します)。

```powershell
# 初回: PowerShell Gallery から Pester v5 をユーザースコープにインストール
# (PowerShell 5.1 では TLS 1.2 を先に有効化する必要があります)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Install-Module Pester -MinimumVersion 5.0.0 -Scope CurrentUser -Force -SkipPublisherCheck

# テスト実行
Invoke-Pester -Path scripts/tests/ -Output Detailed
```

テスト対象: `Invoke-Download` の SHA256 検証、`Assert-FFmpegLayout` の BtbN 展開レイアウト検証、`Format-ReadmeContent` の LGPLv3 文言、`File encoding (#704)` の BOM 検証 (PS5.1 + 日本語コメント parse 担保)、`Integrity manifest encoding (#729)` の BOM-less byte-level 検証 (`[IO.File]::WriteAllText` + `UTF8Encoding($false)` の canonical pattern pin)。詳細は [`scripts/tests/build-portable-zip.Tests.ps1`](../scripts/tests/build-portable-zip.Tests.ps1)。

## 5. サンプル動画データ

実動画テスト（`--ignored`）や実動画での動作確認は **Windows 側担当** です（[`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)）。使用する動画は Windows 側 clone のリポジトリ直下 `test-data/` に集約してあり（`.gitignore` 済み）、テストは未設定でも `test-data/` を既定のルートとして使います。環境変数 `ALLAGANEYE_SAMPLE_VIDEO_DIR` で上書きできます（WSL2 側から `/mnt/e` 経由で長時間動画テストを回さないでください）。

```bash
# Windows（既定のまま test-data/ を使うなら設定不要）
set ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data

# Linux / macOS
export ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data
```

- `test-data/` は Windows 側 clone にのみ置きます（WSL2 側 clone には無いため、WSL2 では `--ignored` の実動画テストを実行しません）
- ファイル名: `obs-YYYYMMDD.mkv`（OBS 長時間録画）/ `obs-YYYYMMDD_N.mp4`（手動で試合分割済み）/ `vtuber-*.mp4` / `masked-*.mkv` / `audio-20260408.mkv`
- ファイル名と元の録画の対応は [`docs/testing-guide.md`](testing-guide.md) §サンプル動画データの設定 を参照

## 6. CLI コマンドリファレンス

開発中の動作確認で使う主要コマンド:

```bash
# 試合分割
allaganeye split <video_path>
allaganeye split <video_path> -o <output_dir>
allaganeye split <video_path> --dry-run       # 検知のみ、分割しない
allaganeye split <video_path> --gpu           # GPU アクセラレーション検知
allaganeye split <video_path> --workers 8     # ワーカー数指定
allaganeye split <video_path> --no-cache      # キャッシュ無視で再検知
allaganeye split <video_path> -v              # verbose 出力
allaganeye split <video_path> -q              # 進捗抑制

# バージョン
allaganeye --version

# フレーム輝度 CSV 出力（閾値チューニング用）
allaganeye debug-brightness <video_path> --start 100 --end 200 --interval 0.5
```

全オプションと出力仕様は [CLI コマンド仕様](cli-spec.md) および [出力仕様マトリクス](output-spec.md) を参照してください。

## 7. 対応プラットフォーム（配布ターゲット vs 開発環境）

エンドユーザー向けの配布ターゲットと、開発者向けの開発拠点は分けて管理します（詳細: [`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)）。

| 区分 | OS / 環境 | 状態 | 役割・備考 |
| --- | --- | --- | --- |
| ユーザー配布ターゲット | **Windows** | **対応済み（唯一の配布対象）** | Portable ZIP 配布・実動画 / GPU / WebView2 動作確認済み |
| 開発拠点 (日常) | **WSL2 (Ubuntu 24.04 / ext4)** | **稼働中** | Rust / GUI 日常開発・unit test・lint/typecheck・GUI E2E (`wsl-gui-e2e.sh`)・GUI mutation testing・docs/CI 改修 |
| 開発拠点 (重量級 / Windows 固有) | **Windows (NTFS)** | **稼働中** | Rust `--ignored` 実動画 GT・baseline・L5 OBS プラグイン・Windows 実機確認・Portable ZIP ビルド / Pester |
| その他 | macOS | 未検証 | Homebrew パス自動検索のコードはあるが動作確認・CI なし |

## 8. 関連ドキュメント

- [パラメータ調整ガイド](tuning-guide.md)
- [CLI コマンド仕様](cli-spec.md)
- [出力仕様マトリクス](output-spec.md)
- [システムアーキテクチャ](design-overview.md)
- [動画処理設計](video-processing.md)
- [リリース戦略・手順](release-process.md)
- [コーディング規約](coding-conventions.md)

## 9. 依存ツール・FFmpeg バージョン更新チェックリスト

CI / Portable ZIP / 開発環境で FFmpeg や依存パッケージのバージョンを揃えるため、更新時は該当箇所を同時に更新する。

### FFmpeg (現在 BtbN LGPLv3 n8.1.3 shared / `autobuild-2026-11-30-12-45` monthly snapshot に固定)

更新手順 (#705 monthly snapshot policy):

1. [BtbN/FFmpeg-Builds/releases](https://github.com/BtbN/FFmpeg-Builds/releases) で **monthly snapshot** = タグ名が `autobuild-YYYY-MM-{28,29,30,31}-*` (各月末日 daily が survive したもの) を選ぶ。**daily 中間タグ (例: `autobuild-2026-05-06-13-32`) は禁止** (~14 日で BtbN GC、Pester `BtbN pinning policy (#705)` regression test で reject される)。
1. その release の `checksums.sha256` から win64 + linux64 の 2 資産 SHA256 を取得:

   ```bash
   curl -sL "https://github.com/BtbN/FFmpeg-Builds/releases/download/<タグ名>/checksums.sha256" \
     | grep -E 'win64-lgpl-shared-8\.1\.zip$|linux64-lgpl-shared-8\.1\.tar\.xz$'
   ```

   2 行出力 = 各 asset の SHA256 + ファイル名。BtbN naming は monthly snapshot のタイミングで OLD format (`ffmpeg-n<ver>-<count>-g<commit>-...`) と NEW format (`ffmpeg-n<ver>-...`) のどちらにもなりうる。`Get-FFmpegSourceRef` は両対応済 (`scripts/tests/build-portable-zip.Tests.ps1` の `Describe 'Get-FFmpegSourceRef'` 参照)。
1. 以下の場所を**同一タグ・同一 SHA256 系列で**更新する (下表、常時更新の 3 行 + 条件付き 2 行 = 計 5 行)。major version 系列変更 (例: 8.x → 9.x) 時は docs の major version 記述 (下表 4-5 行目) も揃える。cache key に SHA256 が埋め込まれているので、SHA256 を変更すれば CI / release 両方のキャッシュが自動で invalidate される。
1. **Windows 側で** ローカルの Portable ZIP build が緑になることを確認 (`pwsh ./scripts/build-portable-zip.ps1 -Version <version> -SkipArchive`) し、PR で CI の `build / build-windows` と `repo-guards` と `installer-pester` ジョブが全て通ることを確認する

| 場所 | キー |
| --- | --- |
| `scripts/build-portable-zip.ps1` | `$FFmpegBuildTag` / `$FFmpegAsset` / `$FFmpegSha256` (`$FFmpegSourceRef` は asset 名から自動抽出) |
| `.github/workflows/ci.yml` (`Cache FFmpeg archive` / `Download FFmpeg archive (cache miss)` / `Install ffmpeg` の 3 ステップ) | cache `key` 内 SHA256 + DL step の URL + install step の `FFMPEG_SHA256` (linux64-lgpl-shared 版) |
| `.github/workflows/release-build.yml` (`Cache FFmpeg archive` ステップ) | cache `key` 内 SHA256 (win64-lgpl-shared 版、build-portable-zip.ps1 の SHA256 と同じ値) |
| `docs/developer-setup.md` §1 | 「ffmpeg / ffprobe 8.1 LGPLv3 推奨」「推奨: ffmpeg 8.1 LGPLv3」の major version 記述 (系列変更時のみ) |
| `docs/quickstart.md` §10 | 対応 FFmpeg ソース ref (commit hash の場合は `g<commit>`、release tag の場合は `n<version>`) の記述 (upstream ref 変更時) |

### Rust / Node.js 依存の更新

- **Rust**: `Cargo.toml` / `crates/*/Cargo.toml` / `gui/src-tauri/Cargo.toml` と `Cargo.lock` を更新し、`cargo audit`・`osv-scanner`・`cargo nextest run` を通す。
- **Node.js / GUI**: `gui/package.json` と `gui/package-lock.json` を更新し、`cd gui && npm ci && npm audit --audit-level=moderate && npm run lint && npm run typecheck && npm test && npm run build` を通す。
