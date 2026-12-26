# GUI 開発ガイド (L2a)

Allagan Eye の L2a GUI は [Tauri 2](https://v2.tauri.app/) + [React 19](https://react.dev/) + [TypeScript](https://www.typescriptlang.org/) で構築する。CLI (`allaganeye`) の薄いラッパとして動作し、Windows 専用 (L2 全体の決定 #451 に従う)。

本ドキュメントは **GUI 開発者 / コントリビュータ向け**。エンドユーザー向けのクイックスタートは [`quickstart.md`](quickstart.md) を参照 (GUI のエンドユーザー案内は #464 Phase 2 以降に追記予定)。

## 前提条件

エンドユーザー配布は Windows 専用 (#451) だが、日常の GUI 開発・単体テスト・mutation testing・ヘッドレス GUI E2E は **WSL2 (Ubuntu 24.04)** を主拠点とし、WebView2 / Windows API / 実機 GPU 確認は **Windows** で行う（責務分担の正: [`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)）。

| ツール | 最小バージョン | WSL2 (Ubuntu 24.04 — 日常開発) | Windows (実機確認・Portable ZIP ビルド) |
| --- | --- | --- | --- |
| Node.js | 22 LTS（**mutation testing 実行時は 24+ 必須**、`docs/testing-guide.md` 参照） | NodeSource `setup_24.x` (`nodejs`、npm 同梱) | [nodejs.org](https://nodejs.org/) / `winget install OpenJS.NodeJS.LTS` |
| Rust | 1.80+ | [rustup.rs](https://rustup.rs/) (`curl ... \| sh`) | [rustup.rs](https://rustup.rs/) (`rustup-init.exe`) |
| ネイティブビルドツール / WebView | — | `build-essential`, `libwebkit2gtk-4.1-dev`, `webkit2gtk-driver`, `xvfb`, `tauri-driver` 等（一覧は [`docs/wsl-gui-test.md`](wsl-gui-test.md) §1） | Visual Studio 2022 C++ Build Tools + WebView2 Runtime（Windows 11 同梱） |

## セットアップ

```bash
cd gui
npm install
```

初回のみ。以降は `package-lock.json` に基づいて `npm ci` でも可。

## 開発起動

```bash
cd gui
npm run tauri dev
```

Tauri CLI が以下を並列起動する:

1. Vite dev server (`http://127.0.0.1:1420`)
2. `cargo run` で Rust バックエンドをビルド・実行
3. WebView2（Windows）または WebKitGTK（WSL2 / WSLg）ウィンドウが Vite dev server をロード

ファイル編集で HMR (hot module replacement) が発動する。Rust 側の変更は再ビルドが必要。

> **WSL2 で `npm run tauri dev` を起動するときの CLI 要件**: Rust 側 `gui/src-tauri/src/cli_runner/mod.rs` はワークスペースのネイティブ Rust CLI（`target/{release,debug}/allaganeye`、`resolve_from_workspace_target`）を優先し、見つからない場合のみ `PATH` 上の `allaganeye`（`resolve_path_fallback`）を使う（Python フォールバックは廃止済み）。CLI サブコマンド（`detect` / `export` / `minimap` / `indicators` / `clips`）を伴う動作確認の前に、`cargo build -p allaganeye-cli` を実行しておくこと。また GUI 変更の評価自体は目視で済ませず、`scripts/wsl-gui-e2e.sh --workflow`（ヘッドレス）を使うこと（`AGENTS.md` §Iron Law 6）。
>
> **開発時は 1 インスタンスのみ実行可能** (#504): Vite dev server の port 1420 が `strictPort: true` で固定されているため、同時に 2 本目の `npm run tauri dev` を起動しようとすると `Port 1420 is already in use` で失敗する。配布版 (`tauri build` 後の .exe) は Vite を使わず axum HTTP サーバも ephemeral port を使うため、**複数起動の制約はない**。

## ビルド確認 (smoke test)

```bash
cd gui
npm run lint         # oxlint (.oxlintrc.json)
npm run format:check # oxfmt --check (.oxfmtrc.json)
npm run typecheck    # tsc --noEmit
npm test             # vitest (jsdom + @testing-library/react)
npm run build        # vite build → gui/dist/
cd src-tauri
cargo check          # Rust 側の型/依存チェック
cargo test           # Rust 単体テスト
```

`cargo check` は `tauri.conf.json` の `frontendDist: "../dist"` を要求するため、**必ず `npm run build` を先に実行する必要がある**。

Tauri command の型定義・invoke ラッパーは `tauri-specta =2.0.0-rc.30` によって `gui/src/types/tauri-bindings.generated.ts` へ自動生成される。`#[tauri::command]` やその入出力型を変更した場合は、以下のコマンドで再生成して commit する（CI `gui-rust-linux` が `git diff --exit-code` で鮮度を検証し、`doc-tauri-commands-drift` が Rust・`docs/tauri-commands.md`・生成 TS の 3 者一致を検査する）。

```bash
UPDATE_TAURI_BINDINGS=1 cargo test --lib --no-default-features --manifest-path gui/src-tauri/Cargo.toml tauri_bindings_ts_is_up_to_date
```

## CSS 慣例 (Phase 2 以降)

GUI のスタイルは CSS 変数 + CSS Modules で統一。詳細は [`ui-architecture.md` §10](ui-architecture.md#10-css-modules-慣例) を参照。要点:

- 色・フォントは `gui/src/styles/tokens.css` の `:root` カスタムプロパティ (`--ae-bg`, `--ae-gold`, `--ae-font-ui` ...) 経由で参照する。リテラルの hex コードを component 内に書かない
- 各 component は `Foo.tsx` / `Foo.module.css` / `Foo.test.tsx` の 3 点セット
- CSS クラス名は camelCase (`container`, `topBar`)。modifier は base との空白区切り (`styles.button styles.buttonActive`)
- hover / transition は CSS 疑似クラスで表現する (JS 側での切替は避ける)
- focus-visible / `prefers-reduced-motion` 等の global a11y CSS は `gui/src/styles/a11y.css` に集約。詳細は [a11y-policy.md](a11y-policy.md#global-css-責務分離) を参照 (#587)

## テスト

- **フレームワーク**: [vitest](https://vitest.dev/) + [@testing-library/react](https://testing-library.com/docs/react-testing-library/intro/) + [jsdom](https://github.com/jsdom/jsdom)
- **配置規約**: ソースと同一ディレクトリに `*.test.ts` / `*.test.tsx` として配置 (`src/lib/foo.ts` → `src/lib/foo.test.ts`)
- **セットアップ**: `src/test-setup.ts` で `@testing-library/jest-dom` matcher と `afterEach(cleanup)` を注入 (`vite.config.ts` の `test.setupFiles` で参照)
- **watch モード**: `npm run test:watch`

**テストの所在**: 上記の配置規約どおり、テストはソースと同一ディレクトリに同居する。**file 単位の一覧はここに書かない** — 手書きの列挙は drift 源になるため (#933: 実態 53 file に対し 2 file しか載っていない状態が長く残った)。区分は以下のとおりで、現在数は下のコマンドで数える。

| 区分 | 対象 |
| --- | --- |
| `src/components/**` | 共通 UI コンポーネント (最大の区分) |
| `src/screens/**` (`reducers/` 含む) | 8 画面と phase reducer |
| `src/state/**` | Zustand store (`appStateStore` / `metadataStore` / `indicatorsStore` / `recentStore`) |
| `src/utils/**` / `src/lib/**` / `src/hooks/**` | path 操作・WebView ショートカット抑止・カスタム hook 等 |
| `src/types/**` / `src/styles/**` / `src/__tests__/**` | 生成型の契約検査・CSS token・横断 smoke |

```bash
cd gui && find src -name '*.test.ts' -o -name '*.test.tsx' | wc -l
```

## CI 構成

[`.github/workflows/ci.yml`](../.github/workflows/ci.yml) に 19 ジョブが定義されている:

| ジョブ | OS | 役割 |
| --- | --- | --- |
| `python` | ubuntu-latest | 旧 CI ゲート（PR 3-8f で repo-guards へ置換予定） |
| `python-windows-path-sandbox` | windows-latest | Windows path sandbox / metadata contracts / doc-code-refs / Windows 専用の non-slow テスト全件（export・minimap のケース衝突、ffmpeg 未検出時の Windows 向け案内文、Git Bash 解決。#32） |
| `repo-guards` | ubuntu-latest | Node.js 22 による全 `scripts/tests/*.test.mjs`・`check-root-dotfiles.mjs`・`check-python-retirement-sweep.mjs --mode report` の実行（Rust CLI ビルド込み） |
| `repo-guards-windows` | windows-latest | Windows 上の Node.js パス意味論・hook テスト（`check-doc-code-refs` / `check-scope` / `cleanup-claude-branches`） |
| `hook-test` | ubuntu-latest | Node.js による `scripts/tests/cleanup-claude-branches.test.mjs`・`format-cleanup-log.test.mjs` と `tests/scripts/test_*.sh`（shell harness）検証 |
| `gui-frontend` | ubuntu-latest | npm ci → lint → typecheck → build → `gui/dist/` をアーティファクト保存 |
| `mutation-baseline` | ubuntu-latest | mutation baseline が現行 GUI source をカバーしているか検査 |
| `gui-rust` | windows-latest | `cargo test --lib --no-default-features` |
| `gui-rust-linux` | ubuntu-latest | Linux WebKitGTK 依存を入れて `cargo test --lib --no-default-features`（WSL2 E2E と同経路） |
| `doc-tauri-commands-drift` | ubuntu-latest | Tauri command 一覧と doc の drift 検出 |
| `doc-error-hint-drift` | ubuntu-latest | エラーヒント文言と doc の drift 検出 |
| `doc-code-refs` | ubuntu-latest | doc → code 参照 (link / symbol / spawn 網羅) の解決検査 (#912 / #910) |
| `doc-agent-migration-sweep` | ubuntu-latest | エージェント移行 sweep の旧用語残存検査 |
| `doc-declaration-catalog` | ubuntu-latest | `docs/declaration-catalog.md` の自己整合検査 |
| `feature-announcement` | ubuntu-latest | 同梱 README.txt / 入口 doc に CLI サブコマンドの告知漏れが無いかの検査 (#944) |
| `screenshot-freshness` | ubuntu-latest | README スクショが現行 GUI source から撮られているかの検査 (#944) |
| `changelog-style` | ubuntu-latest | CHANGELOG entry の記述規約検査 (内部用語 / `### Internal` 節、#952) |
| `shellcheck` | ubuntu-latest | シェルスクリプトの静的検査 |
| `installer-pester` | windows-latest | `scripts/build-portable-zip.ps1` の Pester テスト |

`gui-rust` が Windows runner なのは **L2 の Windows 専用ターゲット (#451) に合わせるため**。`gui-frontend` を ubuntu 分離しているのはコスト最適化 (Windows runner は低速)。

`python-windows-path-sandbox` は Windows 専用の non-slow テストを全件実行する（対象の一覧と範囲は [`docs/testing-guide.md`](testing-guide.md) §「クロスプラットフォームテストの実行範囲」を参照）。macOS の CI と、Windows で ffmpeg / GPU を使うテストの CI は現行の対象外である。

Linux 向けのビルド・単体テストは `gui-rust-linux` が ubuntu-latest で検証する。WSL2 + Xvfb + WebDriver で実バイナリを操作する GUI E2E (`scripts/wsl-gui-e2e.sh --workflow`) が **GUI 変更の評価の標準機構** で、
[`docs/wsl-gui-test.md`](wsl-gui-test.md) と skill `gui-eval` を参照 (CI ではなくローカル開発者向け)。mock / unit test や `npm run tauri dev` の目視だけで GUI 評価を完了扱いにしない (`AGENTS.md` §Iron Law 6)。

## アーキテクチャ概要

全体像・シーケンス図は `plans/` の bootstrap 計画 (`twinkling-sauteeing-sunset.md` 相当、PR #483 のアーカイブ) を参照。要点:

- **UI 層**: React 19 + TypeScript が `gui/src/` 配下。state 管理は [Zustand](https://github.com/pmndrs/zustand) (#482 で決定)。
- **IPC**: `@tauri-apps/api` の `invoke('command', args)` / `listen('event', cb)` で Rust 側と通信。
- **Rust 層**: `gui/src-tauri/` が Cargo crate。plugin として `dialog` / `fs` を有効化（`tauri-plugin-shell` は `#742` で撤去済み）。axum HTTP サーバ (動画配信用) は #465 Phase 3 で実装。
- **外部バイナリ**: `allaganeye` CLI・`ffmpeg`・`ffprobe` 等は Rust バックエンドから `tokio::process::Command` で子プロセス起動する（`tauri-plugin-shell` へ移行しない根拠と全 spawn site の一覧は [`docs/process-tree-orphan-audit.md`](process-tree-orphan-audit.md) を参照）。stdout/stderr の両方を行単位で event emit し、exit code もフロントに返す。
- **設計源流**: [`docs/design/phase0-tauri-reference.md`](design/phase0-tauri-reference.md) に Phase 0 で検証済みの全実装断片がある。
- **CLI オプションの GUI 到達性**: GUI が公開する設定と意図的に非公開の設定（理由付き）の一覧は [`docs/ui-interaction-spec.md`](ui-interaction-spec.md) §「CLI オプションと GUI 到達性の対応表」が正 (#1138)。

## トラブルシュート

### `cargo check` が `frontendDist "../dist" doesn't exist` で失敗

→ 先に `npm run build` を実行する。`tauri-build` (build.rs) が `gui/dist/` の存在を要求するため。

### `npm run tauri dev` 起動後、Tauri ウィンドウが空白

→ Vite dev server (`http://127.0.0.1:1420`) が他プロセスに専有されている可能性。`npm run dev` 単体で起動確認し、ポート競合を解決する。

### `Port 1420 is already in use` で起動失敗 (#504)

dev server の port 競合。以下のいずれか:

- 別の `npm run (tauri) dev` が同時起動中 → どちらか 1 つに絞る
- 過去セッションの残留プロセス (TaskStop / Ctrl+C 後に子プロセスが残るケース) → PID 特定 + kill:

```bash
# WSL2 / Linux
ss -ltnp 'sport = :1420'    # または lsof -i :1420
kill <pid>
```

```powershell
# Windows (PowerShell)
netstat -ano | findstr ":1420"
Stop-Process -Id <pid> -Force
```

将来 port の動的化が必要になった場合は別 issue で対応 (現状は `vite.config.ts` の `strictPort: true` を意図的に残している)。

### production build で F5 を押しても反応しない

→ 仕様。`gui/src/main.tsx` で `import.meta.env.PROD` 時に F5 / Ctrl+R / Ctrl+Shift+R / F12 / Ctrl+U / Ctrl+P / 右クリックを `preventDefault` している。詳細は `gui/src/main.tsx` の keydown ハンドラを参照。

### DevTools (F12) が開かない

→ 仕様。production ビルドでは Tauri が DevTools を無効化する。debug ビルド (`npm run tauri dev`) では開く。

### Windows で `error: linker 'link.exe' not found`

→ MSVC Build Tools が未インストール。Visual Studio Build Tools 2022 の「C++ build tools」ワークロードをインストールして PATH を通す。

### `cargo` 起動時に `error finalizing incremental compilation session directory ... アクセスが拒否されました (os error 5)` warning

→ Cargo の incremental compilation cache (`gui/src-tauri/target/debug/incremental/...`) を別プロセスがロックしているため、Cargo が finalize に失敗している (Windows 限定の既知 warning)。コンパイルは成功するので機能影響なし。

主な原因プロセス: Windows Defender real-time protection / Search Indexer / OneDrive。

消したい場合は以下のいずれかで対処:

1. **Windows Defender の除外設定** (推奨): `gui/src-tauri/target/` を除外フォルダに追加
   - 設定 → 更新とセキュリティ → Windows セキュリティ → ウイルスと脅威の防止 → 除外の追加または削除 → フォルダー
2. `CARGO_INCREMENTAL=0` 環境変数: warning は消えるが clean build が遅くなる
3. ローカル `.cargo/config.toml` で `[build] incremental = false` (個人設定、commit しない)

### `npm run tauri dev` 終了時に `[ERROR:ui\gfx\win\window_impl.cc] Failed to unregister class Chrome_WidgetWin_0. Error = 1412`

→ WebView2 / Chromium の shutdown 時に window class registration を unregister しようとして既に消えているケース (Error 1412 = ERROR_CLASS_DOES_NOT_EXIST)。Chromium 系アプリに広く出る既知 benign warning で機能影響なし。

`force_exit_app` (#523) では webview を明示 `destroy()` し、Tauri レベルの `WindowEvent::Destroyed` を oneshot で待ってから `app.exit()` を呼ぶ (500ms timeout fallback)。ただし `Destroyed` は Tauri 層の destroy 完了で fire し、その後 Chromium が独立して window class unregister を行うため race は依然残る。完全に消す手段は WebView2 / Tauri 側の修正待ち。

## バージョンポリシー

- **strict pin**: `package.json` および `Cargo.toml` の全依存を `=x.y.z` で厳格ピン。Phase 0 (#468) で検証した挙動を再現可能にするため
- **アップデート**: パッチ/マイナー更新は手動で行い、動作確認の上コミット
- **Cargo.lock / package-lock.json**: application なので commit する

## 実装進捗

L2a の画面は 4 Phase に分かれている ([docs/design/README.md](design/README.md) 参照):

- **#483 bootstrap**: 本 scaffold (プレースホルダ画面のみ)
- **#463 Phase 1**: CLI 分離 + TS 型 + Zustand store
- **#464 Phase 2**: 5 画面骨格 (drop/detecting/complete/preview/export) + aetherTheme CSS
- **#465 Phase 3**: preview 画面の axum HTTP 動画配信、CLI stdout/stderr streaming
- **#466 Phase 4**: export 画面の ffmpeg 実行制御
