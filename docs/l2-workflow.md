# L2 開発ワークフロー

開発は **WSL2 (Ubuntu / ext4) + Windows (NTFS) の二拠点並列開発** と **skill ベースディスパッチ** で進める（配布ターゲットは引き続き Windows のみ）。事故・経緯の詳細は `docs/knowledge/process-incident-notes.md` を参照する。

## 背景

複数スコープ並行開発 (Python CLI / GUI / インストーラ / L5 OBS プラグイン + 周辺プロセス改善) を、二拠点の責務分離・レビュー受け入れ基準・skill ベースの検証ゲートで破綻なく進めるための運用ルールを定める。

## 二拠点並列開発 (WSL2 + Windows)

> **SSoT (`dual-env-workflow`)**: 本節が WSL2 + Windows 二拠点並列開発の責務分担・運用ルールの正である。エンドユーザー向け配布ターゲットは **Windows のみ**（Portable ZIP / `allaganeye.bat` / WebView2 / Windows CI ジョブ群）で変わらない。

### 拠点別の責務分担

| 拠点 | 担当領域 |
| --- | --- |
| **WSL2 (Ubuntu / ext4)** | 日常の Python / GUI (React + TS + Rust Linux) 開発、unit test / lint / format / typecheck、GUI E2E (`scripts/wsl-gui-e2e.sh --workflow`)、GUI mutation testing (`npm run test:mutation`)、docs / skills / CI / シェルスクリプト改修 |
| **Windows (NTFS)** | 重い実動画テスト (`pytest -m slow` / `slow_detect` / `slow_pipeline` / `slow_gpu` / GT 回帰 / audio integration / baseline 再生成)、`test-data/`（約 622 GB）の管理・チェックサム照合、`allaganeye-guard verify`、L5 OBS プラグイン開発・OBS 実機検証、Windows 固有確認（WebView2 / `explorer.exe` / NTFS ロック / D3D11VA・QSV・AMF / `scripts/build-portable-zip.ps1`・Pester） |
| **CI (`ubuntu-latest` / `windows-latest`)** | Windows 固有検証の自動ゲート (`python-windows-path-sandbox` / `gui-rust` / `installer-pester`) と全 Linux 品質ゲート |

### 拠点運用ルール

- **単一チェックアウト運用**: **VS Code + WSL2**（ext4 の単一常設リポジトリ）と **VS Code + Windows**（NTFS 側の単一常設リポジトリ）を併用し、linked worktree 運用は行わずブランチを切り替える。各拠点の `.venv`・`gui/node_modules`・`gui/src-tauri/target`、WSL2 の `gui/.mutator` を再利用する。`/mnt/e` 越しに WSL2 からビルド・E2E・git 操作を行わない
- **`.venv` 常設**: 各拠点のリポジトリ直下に `.venv` を 1 つ作り、`pyright --pythonpath` と `scripts/wsl-gui-e2e.sh` から参照する
- **改行コード**: `.gitattributes` で `.sh` / `.py` / `.ts` / `.rs` / `.md` 等を `eol=lf`、`.bat` を `eol=crlf` に固定する（`.ps1` は UTF-8 BOM 保護のため未指定）
- **テスト動画 (`test-data/`)**: `.gitignore` 済みのコピーを **Windows 側 clone のリポジトリ直下 `test-data/`** に置く（[`docs/testing-guide.md`](testing-guide.md) §テストデータの集約）。WSL2 側は動画を複製せず slow テストをスキップする
- **ツール前提**: WSL2 は Python 3.11.18 (`uv`) / FFmpeg 8.1 / Node.js 24+ / `pwsh` / `shellcheck`（[`docs/developer-setup.md`](developer-setup.md) §1、[`docs/wsl-gui-test.md`](wsl-gui-test.md) §1）

## アーキテクチャ

### 単一リポジトリ（WSL2 + Windows 二拠点）+ skill ディスパッチ

```text
<main repo> (WSL2 ext4 + Windows NTFS の単一チェックアウト)
    ├── scripts/                 ← check_scope.py / cleanup-claude-branches.sh / 各 gate script
    ├── .agents/skills/          ← impact-converge / review-pr / enforce-acceptance-criteria / scope-guard /
    │                               create-task / close-issue / gui-eval / release / mutator / mutation-test-loop
    └── docs/                    ← 設計・運用ドキュメント群（overview-review-guide.md 含む）
~/.config/opencode/skills/       ← obra/superpowers v7.1.0 (MIT) の 5 skill (systematic-debugging /
                                   writing-plans / executing-plans / test-driven-development /
                                   verification-before-completion)
```

計画立案・実装・PR 提出前の実機検証は本ドキュメント（§タスク種別と進め方）の手順に従い、AskUserQuestion / subagent / TodoWrite で構成する。新規 skill は実際に反復利用されることが判明した時点で追加し、事前に空の skill は作らない。

### 複数スコープ並行開発のブランチ戦略

L2 は `develop-<version>` を統合先とし、複数スコープの作業ブランチを単一ブランチへ統合する。ブランチ名は `<scope>/<short-description>` または `<issue-N>-<slug>` とし、PR はすべて `develop-<version>` をベースにする。作業ブランチ間の依存は rebase で解消し、統合前に最新状態へ揃える。リリース時は `develop-<version> → main` をマージしてタグを打つ。

## タスク種別と進め方

| タスク種別 | 対応 skill / 手段 | 責務 |
| --- | --- | --- |
| 計画立案・影響確認 | `writing-plans` + `impact-converge` + AskUserQuestion | 影響範囲の事前確認、リスク・曖昧点の洗い出し、計画文書（または最小 5 行の軽量変更メモ）作成と方針合意 |
| バグ修正 | `systematic-debugging` + `impact-converge` + `test-driven-development` | 根本原因調査・類似箇所横展開 → 影響確認・文書化 → 再現テスト (RED→GREEN) → 波及立ち戻り → 実測確認 |
| 実装・テスト・収束 | `executing-plans` + `impact-converge` + `test-driven-development` + `verification-before-completion` + `scope-guard` | TDD 実装・テスト・GUI E2E / 実機検証 + 波及判明時の計画文書立ち戻り + PR 作成 |
| PR レビュー | `review-pr` | 受け入れ基準チェックリスト検証 + マージ判断（単発。修正は PR 作成セッションが行い、修正後に 1 回再実行する） |
| issue 起票 / クローズ | `create-task` / `close-issue` | 定型テンプレート起票 / マージ後の受け入れ条件実測再検証 + 残タスクトリアージ + `gh issue close` 実行 (Iron Law 4 担保ルート) |
| リリース | `release` | リリースタグ、CHANGELOG、main へのマージ |

権限境界 (close 操作、コード変更操作等) は**人間 = ユーザーが判断**する。主エージェントは曖昧点を `AskUserQuestion` でユーザーに確認する。

**PR 作成後のレビューと修正の進め方**: PR 作成後のレビューは単発の `review-pr` で行う（設計・実装時の収束は `impact-converge` が担う）。修正指摘があれば PR 作成セッションが同ブランチに追加コミットを積み、修正後に `review-pr` を 1 回再実行する。Iron Law 6 Pre-flight 通過後に実行する。

## PR 作成 Pre-flight (Iron Law 6 サブ条)

PR 作成前に base 最新化・変更規模（Phase 分割基準）・Codex adversarial-review を確認する（単一チェックアウト運用への移行に伴い、旧 linked worktree 間の並行 PR 重複確認と `resume-plan handoff protocol` は廃止）。

> **checkbox 表記 convention**: Self-Test Report (machine-verified) は `- [x]` (CI ゲート対象)、実機検証 (machine-unverifiable) は plain bullet `-` (CI ゲート対象外) で書き分ける。詳細は本 doc §「Self-Test Report 規約」を参照。

### 4 ステップ手順 (Step 1-4)

```bash
# 1. base 最新化と取り込み未済 commit の交差確認
git fetch origin <base>            # <base> = develop-0.4.0 等
git log HEAD..origin/<base> --oneline
git diff --name-only origin/<base>              # 交差確認（PR 側の変更ファイル）
git diff --name-only HEAD origin/<base>         # 交差確認（base 側の変更ファイル）
# 交差ありなら base 取り込み (merge or rebase) + 自動チェック再実行が必要
# 2. スコープおよび Phase 分割基準 (実質対象ファイル数 <= 30 かつ実質追加行数 <= 1,000) の事前検査
python3 scripts/check_scope.py --base origin/<base>
# 計画済みの横断変更は --allow-multi-scope、ユーザー承認済みの大規模変更は --allow-large を指定し、Self-Test Report の check_scope.py 行に理由を記録する
# 3. 変更 path 別のローカル自動チェック実行 (§「PR 作成 path 別自動チェック」)
# 4. Codex adversarial-review: focus は固定の例示から選ばず本 PR の diff から求める (§「Step 4 の focus 導出手順」)
codex review "Review the diff against <base> (run: git diff <base>...HEAD). Focus: <focus>"
# 出力の finding は主エージェントが triage し、Codex CLI が fail した場合は §Codex fallback に従う (tier 2)。
```

#### Step 4 の focus 導出手順 (Refs #935 P2-1)

focus は**固定の例示リストから選ぶのではなく、本 PR の diff から導出する**。**focus に必ず含める 1 項目**: 本 PR が新設・変更した**外部入力境界**と、そこから到達する**不可逆操作**の対応ペア。以下の `CODE` は code path だけを入れて実行する（doc を含めると本節が self-hit する）。

```bash
CODE="allaganeye/** gui/src/** gui/src-tauri/** scripts/** .github/scripts/**"
# 1. 外部入力境界を列挙する
git diff origin/<base>...HEAD -U0 -- $CODE | grep -nE '^\+.*(typer\.Option|Annotated\[|os\.environ|std::env::|process\.env|invoke\()'
git diff --name-only origin/<base>...HEAD | grep -E 'schemas/.*\.json|metadata_types\.py|gui/src/screens/.*\.tsx'
# 2a. 直接の不可逆書込 (Python / Rust の write API)
git diff origin/<base>...HEAD -U0 -- $CODE | grep -nE '^\+.*(open\([^)]*[\"'\"'\"']w|write_text|write_bytes|unlink|rmtree|os\.remove|truncate|os\.replace|Remove-Item|fs::remove|fs::write)'
# 2b. subprocess 経由の書込 (出力先パスの決定 + プロセス起動) — 2b を省略すると本規約は機能しない
git diff origin/<base>...HEAD -U0 -- $CODE | grep -nE '^\+.*(subprocess\.(run|Popen)|Command::new|output_path|output_dir|out_path|_output_path|-y\b)'
```

1. (1) × (2) の到達ペアを ASCII 1 文ずつで focus に書く（例: `--name-pattern value decides the export output path; verify it cannot escape -o`）
2. **ペアがゼロなら、ゼロであることを focus に明記する**（`no new external input boundary reaches an irreversible write in this diff`）。無言の省略は「導出してゼロ」と「導出しなかった」を区別できなくする
3. 同じトリガー語で `AGENTS.md` §「destructive write boundary audit checklist」 が発火する。Step 4 の focus 導出と audit 4 問は**対**であり、片方だけを実施したら他方も実施する

#### Step 4 の invocation path (3-tier、#795)

Codex は **standalone CLI (`codex`) 直呼び**（terminal 権限依存）。旧 companion script 系は廃止済み。Step 4 は以下の 3-tier で運用する:

| tier | path | trigger | 実行者 |
| --- | --- | --- | --- |
| 1 (default) | **`codex` CLI 直接呼び出し**: `codex review "<focus + diff 指示>"`。**`--base` と `[PROMPT]` は併用できない**ため base は prompt 内で `git diff <base>...HEAD` として指定する。finding は stdout に出る | 常時 (Pre-flight Step 4 必須実行) | 主エージェント |
| 2 (fallback) | Codex CLI が rate-limit / quota / network / auth 等で fail した場合のみ、レビューを実行している agent 自身が直接レビュー (検出条件・fallback notice は §Codex fallback (C6)) | tier 1 の Codex CLI fail | 主エージェント |
| 3 (escalation) | Idios 自身が `codex review` を直接 invoke し、結果を agent に share して PR 本文に追記 | Idios が tier 1/2 の結果不足を判断した場合 | Idios |

tier 1 が成功している限り「Codex review 実施済」の記載は正当。tier 2 では Codex fallback notice を必ず記載する。**`--base` と `[PROMPT]` は併用できない (2026-10-22 実測、codex-cli 0.163.0)**: `codex review --base <base> "<focus>"` は引数競合で落ちるため、focus を渡すときは `--base` を外し prompt 内で diff を指示する。`--base` 単独は focus を渡せない。CLI の受理仕様が変わったら再実測して更新する (#1068)。

> **歴史記録の扱い**: 実行済み dated plans/specs 内の旧 slash 表記は当時の実行記録であり遡及書き換えしない。living doc（AGENTS.md / 本 doc / skill / shell script / 現行 roadmap）のみが整合対象。

#### Codex 出力の読み取り (#949→#1043 で `codex` CLI に統合)

Codex review の finding は **stdout に直接出る**（job 追跡・保存機構は作らない）。cwd はリポジトリルートに合わせ、`codex review "Review the diff against <base> (run: git diff <base>...HEAD). Focus: <focus>"` を実行する。stdout をそのまま finding の入力にし、**stdout が空 / parse 不能の場合は「応答異常」**として §Codex fallback の検出条件に従う。`codex review` のオプションは `codex review --help` が正で、本 doc に固定焼き込みしない。本手順は「stdout を finding として読むこと」だけを担保し、finding が不完全だった場合は検査しない。

### 判定

- **取り込み未済 commit ゼロ**: そのまま PR 作成
- **取り込み未済 commit あり、touched files 交差なし**: 取り込み不要、PR 作成（base HEAD は Pre-flight 実施時点を記録）
- **取り込み未済 commit あり、touched files 交差あり**: `git merge origin/<base>`（または rebase）で取り込み → Iron Law 6 自動チェック再実行 → PR 作成
- **Phase 分割閾値超過 (`effective_files > 30` または `effective_added_lines > 1,000`)**: PR 作成前に Phase 分割を検討する（承認済み大規模変更のみ `--allow-large` で進行し、`Self-Test Report` の `check_scope.py` 行に承認理由を記録。未記録は CI `validate-checklist` が fail-closed）

確認結果は Standard PR では **PR テンプレート §「ベース同期確認」**（plain bullet 2 行）に記録する。

### Red Flags

| 浮かんだ思考 | 実態 |
| --- | --- |
| 「コンフリクト出ないから OK」 | merge 可否 (CONFLICT 不在) と機能 regression は別軸。base / head の同ファイル grep 対比が必要 |
| 「最近 fetch したから OK」 | 数分でも別 PR がマージされうる。PR 作成直前に再 fetch する |
| 「Pre-flight で path 交差なしと判定したから自動チェック skip」 | path 交差判定と Iron Law 6 自動チェックは独立軸。Iron Law 6 は変更 path 別に毎 PR 作成時に実施 |
| 「1,000 行を超えたが分割せず 1 本の PR で出そう」 | 巨大 PR はレビュー往復と退行を増やす。`scripts/check_scope.py --base` で検査し Phase 分割する |

### 機能 regression 検出手順 (base 取り込み時 / レビュー時)

**CI green は内部整合性のみを保証し、機能 regression の防御線にはならない**。base 取り込み merge commit を見たら、PR 作成時 + `review-pr` Step 2.3 で base / PR head の同ファイル比較を実施する。

1. base head sha を確認し、`gh api`（`contents/<path>?ref=<base>` / `?ref=<PR-branch>`）または `git show <base>:<path>` / `git show <PR-branch>:<path>` で双方の同ファイルを取得して diff 比較する
2. 重要な変更の保持を確認する（新フィールド・関数引数・JSON Schema `properties` 追加・`__all__` 追加等）
3. 特に注意するファイル: メタデータ・schema・型定義（`allaganeye/commands/split_matches.py` / `schemas/metadata.schema.json` / `docs/metadata-spec.md` / `gui/src/types/*.ts` / `allaganeye/metadata_types.py`）
4. 経緯（PR #627 Round 4 の規範ケース）は `docs/knowledge/process-incident-notes.md` を参照

## PR 作成 path 別自動チェック (Iron Law 6 main 条)

PR 作成前のローカル自動チェックは、変更ファイル path に応じて **必要 job をすべて実行する**。「軽微だから skip」「Python のみだから GUI 側不要」は Iron Law 6 違反。

### path 分類表

| 種別 | 判定パターン | 実行拠点 | 実行する自動チェック |
| --- | --- | --- | --- |
| **python-core** | `allaganeye/**/*.py`, `tests/**/*.py`, `pyproject.toml` | WSL2 (日常) / Windows (`win32` 専用テストは CI `python-windows-path-sandbox` で補完) | `ruff check .` / `ruff format --check .` / `pyright --pythonpath <repo root の .venv の python>` / `pytest` (slow 除外)。**`--pythonpath` を省略しないこと**（PATH の python を見て false-red、#974。WSL2/Windows の copy-paste 形は [`docs/developer-setup.md`](developer-setup.md) §4）。WSL2 では Linux 版 `pwsh` 導入により `tests/scripts/test_check_feature_announcement.py` も通る |
| **gui-frontend** | `gui/src/**`, `gui/package.json`, `gui/tsconfig.json`, `gui/vite.config.ts`, `gui/eslint.config.js`, `gui/mutator.config.ts` | WSL2 (日常、Node 24+ で mutation 一元化) / Windows | `cd gui && npm run lint` / `npm run typecheck` / `npm test` / `npm run build` / `cd gui && npm run test:mutation:status`（`gui/src/**` / `mutator.config.ts` 変更時は PR 最終コミット前に `npm run test:mutation` で台帳更新、修正中は `--reporter` で差分確認のみ）/ `python3 scripts/check_screenshot_freshness.py`（再撮影は PR 最終コミット前に 1 回だけ） |
| **gui-rust** | `gui/src-tauri/**` | WSL2 + CI `gui-rust` (`windows-latest`) | `cargo test --lib --no-default-features --manifest-path gui/src-tauri/Cargo.toml`（Windows API / WebView2 固有部は Windows 実機でも確認） |
| **installer-pester** | `scripts/**/*.ps1`, `scripts/tests/**` | Windows + CI `installer-pester` | `Invoke-Pester -Path scripts/tests/`（WSL2 側からの PR は CI `installer-pester` でゲート） |
| **pages-functions** | `functions/**`, `tests/functions-*.test.mjs` | WSL2 / Windows | `node --check 'functions/downloads/[[path]].js'` / `node --test tests/functions-downloads.test.mjs` |
| **docs-only** | `docs/**/*.md`, `README.md`, `CHANGELOG.md`, `AGENTS.md` のみ。コードファイル 0 件 | WSL2 / Windows | `bash scripts/check-markdownlint.sh` + 本 doc §「doc 節参照健全性確認」: §「<旧名>」grep で残骸ゼロ確認 |

### 複合判定ルール

- 複数種別にまたがれば **すべて実行**（例: python + gui-frontend なら 8 個の lint/test ジョブ全部）
- 完全 docs-only でも path 識別子変更を含むなら `.github/workflows/` と `allaganeye/` への波及確認（`review-pr` の §D doc-only PR 検証手順と整合）
- `.agents/skills/` 変更は**メタ変更**として「skill 自体の eval が必要か」を `AskUserQuestion` で確認

### fail 時の対応

`(A) PR 内修正優先 規約` (本 doc §) に従い、`AskUserQuestion` で 3 択提示する: **(A) [Recommended]** 同セッションで修正して再実行 / (B) PR 作成を中断して plan モードに戻る / (C) 強制 skip（`[ ]` を残し validate-checklist で fail させる）。

### 例外

既に同セッションで全 job pass している（rebase / 修正後の再実行不要）場合は skip 可。本 doc の編集自体への変更は循環依存を避けるため `AskUserQuestion` でユーザー判断する。

## 実機検証 trigger 表 (Iron Law 6 main 条)

ロジック変更を含む PR では mock 不可領域 (GPU / audio / 長時間動画 / GUI Tauri 起動) をユーザー (Idios) に実機検証依頼する。「mock テスト pass = 全体 OK」は Iron Law 6 違反。

GUI 変更の評価は WSL2 + Xvfb + WebDriver で実 Tauri バイナリを操作する `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`）を標準機構として使う。手順は `docs/wsl-gui-test.md`、運用は skill `gui-eval` が正。mock / unit test や `npm run tauri dev` の目視だけで済ませず、変更した操作が既存 workflow に無ければシナリオを同 PR で拡張する。実行できない場合は Self-Test Report に 1 行で未実施理由を記録し、ユーザー実機検証へフォールバックする（`AGENTS.md` §Iron Law 6）。

### trigger 表

| 変更パス / 内容 | 実施拠点 | 必要な実機検証 | 根拠 / mock 不可理由 |
| --- | --- | --- | --- |
| `allaganeye/video/gpu_detector.py`, `system_info.py` | Windows 実機 | `pytest -m slow_gpu` (NVIDIA GPU 必須環境) | GPU 初期化 / hwaccel が mock 不可。CI・WSL2 に実機 GPU なし |
| `allaganeye/audio/scan.py`, `audio/matcher.py`, `audio/features.py` | Windows 実機 | `pytest -m slow tests/test_audio_integration.py` (`ALLAGANEYE_AUDIO_TEST_VIDEO` 既定 `test-data/audio-20260408.mkv`) | Fanfare 検出は 39GB 録画ファイルが必要 |
| `allaganeye/video/detector.py` Pass 1 / scorebar 関連 | Windows 実機 | `pytest -m slow_detect` または `pytest -m "slow or baseline_regen"` | 実動画 baseline 検証 |
| `allaganeye/commands/split_matches.py` パイプライン変更 | Windows 実機 | `pytest -m slow_pipeline` | 全パイプライン統合動作 |
| `gui/src-tauri/**` Tauri command 追加・変更 | WSL2 (標準 E2E) + Windows 実機 (Windows 固有のみ) | `bash scripts/wsl-gui-e2e.sh --workflow`（WSL2 の実 Tauri バイナリを WebDriver で操作。変更 command を workflow に追加して実行。WebView2 / `explorer.exe` / NTFS ロック等の Windows 固有分のみ Idios に依頼） | GUI 評価の標準機構は [`docs/wsl-gui-test.md`](wsl-gui-test.md) / skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md) |
| `gui/src/screens/**` UI 変更 | WSL2 (標準 E2E) + Windows 実機 (WebView2 固有のみ) | `bash scripts/wsl-gui-e2e.sh --workflow`（該当画面の操作とスクリーンショット・出力検証を workflow に追加して実行） | 同上。`enforce-acceptance-criteria/SKILL.md` Step 3 と整合 |
| `gui/src-tauri/src/commands/export*.rs` H.264 エンコーダ選択 | Windows 実機 | 実機 export (NVENC / QSV / AMF / libx264) | GPU encoder fallback は Windows 実機 stderr 依存 |
| `.github/workflows/**` 変更 | WSL2 / CI | (任意) act / 該当 job のドライラン | CI 動作の事前検証（推奨） |
| `scripts/**/*.ps1` インストーラ変更 | Windows 実機 + CI `installer-pester` | Windows 上で `Invoke-Pester -Path scripts/tests/` 実行 | Linux runner では PowerShell 5.1 / Windows 固有挙動が一部違う |

### 該当時の AskUserQuestion と結果記録

Iron Law 5 の「Recommended 付き 2-4 択」に従い、実行可能な実機コマンドと手順を提示する。**A** 実行して結果を貼る（Recommended）/ **B** 未実施で PR 作成（Self-Test Report の `### 実機検証 (machine-unverifiable)` に plain bullet で明記）/ **C** PR 作成を中断して準備。結果は同節へ「PR 提出時点で実施済（環境情報 + 結果概要）」または「PR 提出時点では未実施 / レビュー時に実機確認」と記録する。trigger 表に該当しない場合は「該当なし (gpu_detector.py / audio/ / video/detector.py / gui/ 変更なし)」を 1 行書く。

主エージェントは実機テストの代行実行をしない（依頼と結果記録のみが責務）。

### 実施中に観測した想定外の挙動 (Refs #935 P2-3)

**手動ゲート実施中に観測した想定外の挙動は、そのゲートの pass / fail 判定と独立に必ず記録する。説明がつくまで当該ゲートを `pass` と記録しない。**

- 記録先は Self-Test Report の `### 実機検証 (machine-unverifiable)` 節。plain bullet で `- 観測: <挙動> / 説明: <ついた説明 または 未説明>` と書く
- 「主目的は達成した」は pass の根拠にならない。異常を別 issue へ切り離す場合は切り離した事実と行き先を同じ 1 行に残す
- 未説明のまま PR を出す場合は **`観測あり・未説明`** と記録する。観測ゼロなら「観測ゼロ」と 1 行書く
- `review-pr` Step 5a が long-running / integration 検証で `観測:` 行または「観測ゼロ」の有無を確認し、未記載なら Step 5b トリアージ表へ計上する
- 経緯（PR #930 で観測が pass と記録された事例）は `docs/knowledge/process-incident-notes.md` を参照

## Self-Test Report 規約 (validate-checklist CI ゲート)

PR 本文の checkbox のうち **`受け入れ条件` / `Acceptance criteria` / `Self-Test Report` 節の中にあるもの**を `validate-checklist` ジョブが数え、`unchecked > 0` で fail させる (#936)。それ以外の節の checkbox は数えない。現行テンプレートでは全 17 box（受け入れ条件 2 + Self-Test Report 15）がすべて gate 対象であり、CI が数えない儀式用 checkbox は置いていない。Fast-Track PR では `#### Self-Test Report (machine-verified)` に実行したチェック（1 件以上）のみを `- [x]` で列挙すれば通過する。

CLI オプションを追加・変更・削除する PR は、Self-Test Report の「CLI オプションの追加・変更・削除時」行で [`docs/ui-interaction-spec.md`](ui-interaction-spec.md) §「CLI オプションと GUI 到達性の対応表」の更新を確認する（#1138。宣言は `docs/declaration-catalog.md` の `cli-gui-parity`）。

**日常の PR (base=`develop-*`) では job が red でもマージは構造的にブロックされない。** `validate-checklist` は required status check だが保護対象は `main` と `release/*` だけである。保護対象・required の 8 件・除外理由の正は [`docs/release-process.md` §ブランチ保護と required status checks](release-process.md) にある。

### 構成

- **`#### Self-Test Report (machine-verified — 全件 [x] で validate-checklist 通過)`**: PR 提出前に実行した自動チェック (lint / typecheck / test / cargo check / build) のみを `- [x] ...` で列挙する（全件チェック済が前提）
- **`#### 実機検証 (machine-unverifiable — plain bullet で書く)`**: 手動操作・目視確認・レビュー時にユーザーが実施する項目を **plain bullet `-`**（checkbox なし）で列挙する
- `- [ ]` を残すと PR 提出直後の CI で fail する。`gh pr edit <N> --body-file -` で書き直せば validate-checklist は再実行され直ちに pass する（commit 不要）

### この gate が見ていない集合 (#967 で実測、checker は Markdown parser ではなく近似)

チェッカー (`.github/scripts/check-pr-checklist.js`) は GitHub のレンダリングに寄せた 1 パス走査だが完全一致ではない。誤りは **false-red 側に倒す**（黙って通す false-green より自己修正できる false-red が安全）。

- **節と項目の存在は強制される (fail-closed)**: `Self-Test Report` 節が認識できない / 節内 checkbox が 1 件も無い場合は job が red になる。認識される形は ATX heading（`#` 1-6 個 + ASCII space/tab、0-3 space インデント、blockquote 内、閉じ ATX、Unicode ハイフン / NBSP）。認識されない形は bold 疑似見出し、`#` 直後の全角空白、setext、heading 先頭の絵文字、節の削除・改名、全項目 plain bullet 化
- bot 作成の PR は節の存在要求を skip するが、未消化 checkbox があれば bot でも red になる
- 受け入れ条件節の heading は**完全一致**のみ（suffix 付き・link 化は対象外、凍結済み仕様）。`AI\\n` 相当の折り返し・インデントの深い入れ子・blockquote 引用は既知の近似（詳細は checker の docstring と `docs/knowledge/process-incident-notes.md`）
- **setext heading は認識しない**（実測で使う本文が 0 件のため、段落直後の `---` を setext と解釈して偽の heading が節を打ち切る false-green を避けた）
- **期待値の決め方**: 新しい角を見つけたら推測で直さず、`gh api markdown` の `aria-label="Incomplete task"` 個数と checker の counting を突き合わせて決める。完全な一覧と根拠数値は本節が SSoT。

## PR body 規約 (規模別 2 段階: Fast-Track / Standard)

変更規模に応じて PR 本文の書式を 2 段階に分ける。規模は **実質対象ファイル数 (`effective_files`)** と **実質追加行数 (`effective_added_lines`)** で数える（`scripts/check_scope.py` と `.github/scripts/check-pr-checklist.js` で同一判定）。

- **規模集計から除外するファイル**: テストファイル（`tests/**`, `gui/src/**/*.{test,spec}.*`, `gui/src/test-setup.ts`, `gui/src-tauri/tests/**`, `scripts/tests/**`, `.github/scripts/**/*.test.*`）、生成物・台帳（`gui/mutation-baseline.json`, `gui/mutator.accepted.json`, `image/screenshot-manifest.json`, `allaganeye/metadata_types.py`, `gui/src/types/metadata.generated.ts`）、計画・アーカイブ・監査文書（`docs/superpowers/**`, `docs/archive/**`, `docs/audits/**`）、純削除ファイル
- **実質対象ファイル数**: 上記を除外した変更ファイル数 / **実質追加行数**: 上記を除外した変更ファイルの追加行の合計（削除行は数えない）

### 1. Fast-Track（小規模変更）

以下の条件を**すべて**満たす小規模 PR は、定型 10〜15 行の軽量本文で提出できる（本節が Fast-Track 適用条件の SSoT）:

- **実質追加行数が 150 行未満**（`effective_added_lines < 150`。150 行以上で `## 概要 (Fast-Track)` を使うと CI が fail-closed で拒否する）
- 外部入力境界・`schemas/metadata.schema.json`（metadata スキーマ）・CLI オプションの**追加・変更を含まない**
- 俯瞰レビュー起動条件（起動条件の正は `.github/scripts/check-pr-checklist.js`、`docs/declaration-catalog.md` の `overview-review-launch-condition`）に**該当しない**（`CHANGELOG.md` を除く doc 変更行数が 50 行未満の軽微 doc 修正は本条件を満たし Fast-Track を使える）

Fast-Track 本文の必須・免除区分（`.github/pull_request_template.md` 冒頭コメントと同一）:

- **必須**: `## 概要 (Fast-Track)` 配下に `期待値・現状`（1-2 文）、`修正内容`、独立行の `- Refs #N`、`計画・波及収束:` 行（純粋な誤字修正のみ `影響確認: 影響なし（純粋な誤字修正）`）、`収束ゲート:` 行、`CHANGELOG entry:` 行、および対象 path 変更時のみ `実機検証:` / `GUI E2E` 行。`#### Self-Test Report (machine-verified)` 配下に実行した自動チェックの `- [x]`（1 件以上必須）
- **免除**: `destructive write boundary audit` と `俯瞰レビュー` の各行（Fast-Track の適用条件自体が非該当を前提とするため）。通常 PR の `ベース同期確認` 節も省略可だが Pre-flight Step 1〜4 自体は実行する

### 2. Standard（通常変更）

上記以外の PR は本文冒頭に以下 3 section を inline 記載し、`.github/pull_request_template.md` の構成に従う（実質対象ファイル数 `> 30` または実質追加行数 `> 1,000` の場合は Pre-flight Step 2 で Phase 分割を検討し、承認済み大規模変更は `Self-Test Report` の `check_scope.py` 行に `--allow-large (理由: ...)` を記載する）:

- `## 期待値 (あるべき姿)`: 2-4 文。マージ後にコードベース or 動作がどうあるべきか + なぜ目指すか
- `## 現状 (修正前)`: 2-4 文。PR 作成時点の状態 + 期待値とのギャップ
- `## 修正内容 (現状 → 期待値)`: bullet list。何をしたか、必要ならファイルパスとシンボルで具体化

### issue ref の運用

issue ref がある PR も、期待値 / 現状 は PR 本文に**簡潔に inline 記載**する（issue を辿らせない）。詳細は元 issue へ link 参照可、PR 本文と issue 本文の重複は受容する。

### release / meta PR の解釈

複数 PR を統合する release / meta PR は Standard 構造で書く: 期待値 = 当該バージョンで問題が解消、現状 = develop に修正が積まれ main は未統合、修正内容 = 統合した PR list + 各 Track の解消内容。

### Iron Law 6 サブ条との関係

本規約は PR template (`.github/pull_request_template.md`) と一致する。Standard 対象で `## 期待値` / `## 現状` / `## 修正内容` を埋めずに PR 作成すると `review-pr` で修正対象になる（Fast-Track 条件を満たす PR は `## 概要 (Fast-Track)` で代替可）。

## (A) PR 内修正優先 規約

レビューで摘出した課題は、**必須修正 5 種を該当 PR 内で必ず直し**、5 種外の指摘も黙殺・新規 `deferred` issue 乱立のどちらもせずに次の 2 経路へ振り分ける（`docs/declaration-catalog.md` の `review-triage-policy`）。

### (A) 必須修正 5 種（本 PR で必ず直す）

次の 5 種のいずれかに該当する指摘は、サイズ・軽微度・スコープを理由に先送りしない:

1. 受け入れ条件未達
2. 機能バグ・退行
3. 破壊的書込・セキュリティ境界欠陥
4. 変更に対するテスト欠落
5. CI / 機械ガード失敗

### 5 種外の指摘の行き先

既存文書の言い回し改善・リファクタ提案・周辺コメント整理などの非ブロッカー改善は、黙殺も新規 `deferred` issue 起票もせず次へ振り分ける:

- **同 commit 即時吸収**: 削除または SSoT へのポインタ化を中心に、5 分以内で副作用なく直せるものは同 PR 内で直して終える
- **スコープ別の常設メンテナンス親 Issue へ `(C)` 集約**: それ以外はスコープ（`docs` / `gui` / `cli`）ごとに 1 本だけ置く常設メンテナンス親 Issue へ `(C)` コメントとして追記し、区切りのよいバッチ PR でまとめて消化する。親 Issue が未作成のスコープは `create-task` で起票する（3 件以上の起票は Iron Law 2 の事前確認対象）

`(A)` に当たらない大規模な別設計が必要な場合は `scope-guard` と Iron Law 3 に従い、`AskUserQuestion` で「(A) 本 PR 拡大 / (B) 別 issue」を提示する（`(B)` 新規 issue 起票はこの経路のみ）。

### How to apply

- `review-pr` Step 5b トリアージ表で、まず 5 種該当性を判定する（該当すれば `(A)`）。5 種外は「5 分以内に削除・ポインタ化で直せるか」を判定し、直せるものは同 commit で吸収、直せないものはスコープ別の常設メンテナンス親 Issue へ `(C)` 追記する
- `AskUserQuestion` で (A) only / (A)+(B) 混合 / 個別調整 を提示する場合、(A) only を **「Recommended」** として提示する。`scope-guard` が「同 PR で対応すると Iron Law 3 違反」と判定した場合は 5 種該当性を確認したうえで `AskUserQuestion` に回す
- 指摘の対象が**前ラウンドの修正で新しく書いた文そのもの**である場合、第一候補は reword (言い換え) ではなく **削除 / SSoT へのポインタ化**にする。reword を選んだ場合は、その理由を PR 本文の Self-Test Report「実機検証 (machine-unverifiable)」節に plain bullet で 1 行残す
- 経緯（2026-04-27 のユーザー方針、#1093 の 3 ラウンド事例）は `docs/knowledge/process-incident-notes.md` を参照

## PR 規約 (develop ベース / Closes 禁止 / exit_code 衝突 / 1 PR = 1 scope / session-id)

### develop-x.x.x ベース / Closes 禁止

PR は `develop-x.x.x` ベースで作成する（`main` ベースは不可、`main` はリリース時のみ。CI トリガーにも `develop-*` を含める）。PR 本文・コミットメッセージに `Closes` / `Fixes` / `Resolves` 等の自動クローズキーワードを書かず、`Refs #N` で参照のみとする（クローズはマージ実行者が手動 = Iron Law 4）。

### exit_code 衝突回避 / 1 PR = 1 scope

新しい exit_code を追加する際は `allaganeye/exceptions.py` と AGENTS.md の Exit Codes テーブルを確認し未使用のコードを割り当てる。進行中の PR に無関係なスコープ外の変更（「ついで直し」）を混ぜず、影響範囲外の変更は別 PR / 別 issue にする（`scope-guard` 連携）。影響確認・テスト・レビューで判明した**直接の波及先**は計画文書（または軽量変更メモ）へ立ち戻って追記したうえで同 PR 内で収束させる（§変更収束ワークフロー）。実質対象ファイル数 > 30 / 実質追加行数 > 1,000 の場合は Phase 分割を検討する。

### コミットメッセージ session-id

コミットメッセージの末尾に `[<session-id>]` を含める（例: `[admiring-gates-fcda42]`）。

### path 明示で git add する（一時スクリプト混入防止、#1111）

commit 時は **path を明示**して `git add <path>` を実行する。`git add -A` / `git add .` / `git commit -a` は使わない。作業用の一時スクリプト・一時データは repo 内ではなく OS の一時ディレクトリ（WSL2/Linux は `/tmp/opencode`、Windows は `%TEMP%` 等）に作成する。

- **規約・ガード導入の 3 点セット**（§規約・ガード導入の 3 点セット 準拠）:
  - **①発火点**: `.github/workflows/ci.yml` の `python` job（`Check root dotfiles and scripts (#1111)` step）が [`scripts/check_root_dotfiles.py`](../scripts/check_root_dotfiles.py) を実行し、repo root 直下の allowlist 外ドットファイルおよびスクリプト拡張子を追跡時に exit 1 で止める（正は同スクリプトの `ALLOWED_ROOT_DOTFILES` / `BANNED_ROOT_SCRIPT_EXTS`）
  - **②非実施時の記録**: CI gate のため非実施経路は無い。allowlist へ追加するときは `ALLOWED_ROOT_DOTFILES` に用途・必要性の理由を書く（空理由は exit 2）
  - **③red 実証**: `tests/scripts/test_check_root_dotfiles.py` が違反注入（exit 1）と除去後の復帰（exit 0）を pin している

## doc 節参照健全性確認 (§「セクション名」grep)

doc の節構造を変える PR、または `git merge` で他 skill / doc を取り込む PR では、参照側 (`.agents/skills/`, `docs/`) から `§「<旧セクション名>」` を grep して残骸ゼロを確認し、新 doc に対応する `##` / `###` 見出しが存在することを verify する。

### How to apply

1. `git grep -oE '§「[^」]+」' .agents/ docs/ | sort -u` で全 section reference を抽出する
2. 各 reference が target doc の `##` または `###` 見出しと文字列一致するか確認する（partial-string match 許容: 見出し末尾の注釈を除いた本体名で一致判定する）
3. 旧セクション名が確実に消えたら `git grep -n "<旧セクション名>"` で残骸ゼロを確認する
4. `§「<親>」の「<子>」` のような content-level inner reference は `§「...」` grep に引っかからないため、本 PR で移動した概念ラベルも grep する
5. `git merge` 経由で取り込んだ pre-existing broken reference も含める（「pre-existing だから対象外」は違反）

「相互参照は破綻していない」と Self-Test Report に書く前に上記を実施する。ファイル名 mention の grep だけでは不十分。経緯は `docs/knowledge/process-incident-notes.md` を参照。

## レビュー受け入れ基準 (#367 対策)

PR #343 のような「複数 Issue が不完全修正のままクローズされる」事故を防ぐため、`review-pr` skill は以下を自動検証する。

### 検証項目 (マージ前必須)

- **受け入れ条件の全項目が満たされているか**: 元 issue の `## 受け入れ条件` チェックボックスを PR 本文で反映しテストで検証
- **実装内容が PR 説明と一致しているか**: 変更差分と PR body の乖離検出。UI/出力変更は CLI 出力・GUI スクリーンショット等の実サンプルを PR 本文に添付する
- **テスト存在**: 変更行に対応する test ケースがあるか (contract test + baseline FAIL 検証)
- **複数 issue 束ね時の合理性 / Phase 分割時の子 issue 起票**: 1 PR で複数 issue を閉じる場合は理由を PR 本文に明記し、残タスクを先送りする場合は子 issue 番号を親 issue に記載する
- **CI 全通過**: `gh pr checks <PR>` で全 green / **ruff / ruff format / pytest 全通過**

### Issue クローズルール

- PR マージ = 自動クローズではない（自動クローズキーワード禁止）。`Refs #N` が正規記法。`close-issue` Step 1 は `closedByPullRequestsReferences` 空時に timeline と `gh search prs '"Refs #N"'` の Hybrid fallback で紐づく PR を列挙する
- 元 issue の抽出定義は [`.agents/skills/enforce-acceptance-criteria/SKILL.md`](../.agents/skills/enforce-acceptance-criteria/SKILL.md) §「元 issue の抽出定義」が SSoT（標準コマンドを使う）
- `review-pr` では `gh issue close` を実行しない（責務分離）。マージ後のクローズは専用 skill **`close-issue <issue番号>`** で実施し、Iron Law 4 を担保する
- `close-issue` の責務: ① 紐づく PR を全件マージ済み確認（1:1 / 束ね PR / Phase 分割の判定）② 受け入れ条件をマージ後 base ブランチで実測再検証 ③ 本文の未チェック `- [ ]` 全消化確認 ④ 本文上書き時は 5 段ガード（`--body-file` / verified snapshot / diff がその行だけ / edit 直前・直後の再取得一致）⑤ 残タスクを (B) 新 issue 起票 / (C) 既存 issue 追記 にトリアージ ⑥ ユーザー (Idios) 承認後に `gh issue close <番号> --comment "... [<session-id>]"`。手順は `.agents/skills/close-issue/SKILL.md`
- 運用フロー: `review-pr` → `gh pr merge --squash` → `close-issue <番号>`。束ね PR は issue 単位で呼び分け、Phase 分割は最終 PR マージ後に 1 回呼び出す

## タスク発見

1. `gh issue list --state open --assignee Idios --sort updated` で最近更新された issue を確認する
2. スコープラベルでフィルタし優先度 (`P1-high`) 順に並べる
3. 着手対象が選ばれたら plan モードに入って実装前の計画を固める。ユーザーが「次に何する?」と聞いた場合は上記を実施し `AskUserQuestion` で候補提示する

### triage / roadmap 策定時の入力 4 系統 (Refs #870)

**上記 1-3 は「次の 1 件を選ぶ」手順であり、triage / roadmap 策定の入力ではない。** open issue だけでは台帳に載っていない残タスクが構造的に漏れるため、以下の **4 系統すべて**を入力に含める。

| 系統 | 入力 |
| --- | --- |
| (1) | open issues |
| (2) | 直近監査 spec の未起票表・棚卸し表の**未決着行** |
| (3) | 直近 close issue (NOT_PLANNED / 残タスク宣言付き COMPLETED) の**後継 issue 実在確認** |
| (4) | docs の「別 issue」「follow-up」「削除予定」宣言のうち**実在 issue 番号を伴わないもの** |

```bash
# (1) open issues
gh issue list --state open --limit 200 --json number,title,labels
# (2) 監査 spec の未起票表・棚卸し表
grep -rniE '未起票|棚卸し|未決着' docs/superpowers/specs/*.md
# (3a/3b) 直近 close issue (--limit は全 closed issue を覆う値にする)
gh issue list --state closed --limit 400 --json number,title,stateReason --jq '.[] | select(.stateReason=="NOT_PLANNED") | "\(.number)\t\(.title)"'
gh issue list --state closed --limit 400 --json number,title,body,stateReason --jq '.[] | select(.stateReason=="COMPLETED") | select(.body | test("別 issue|follow-?up|後継|残タスク")) | "\(.number)\t\(.title)"'
# (4) docs の先送り宣言 (末尾の grep -v は本節の self-hit 除去)
grep -rnE '(別 ?issue|別途 ?issue|後続 ?issue|follow-?up issue)[^#]*(で|にて)(撤去|削除|対応|追跡|実装|検討|移行)|(削除|撤去|廃止)予定|(今後|将来)実装|追加予定' \
  docs/*.md AGENTS.md README.md | grep -v 'grep -rnE'
```

- (4) で `| grep -vE '#[0-9]{3,}'` による自動免除を使わない（同一行の無関係な `#` で leak を素通りさせる）。各 hit は行内の `#NNN` が本当にその先送りを追跡しているか 1 件ずつ確認する
- **hit の扱い**: (2)-(4) の hit は違反ではなく triage 候補である。起票漏れのみ `create-task` へ回す
- **非実施時の記録義務**: 実施しなかった系統があれば triage 結果に `triage 入力 (N): 未実施 (理由: <1 行>)` を残す
- close 時点の点検（`close-issue` / `release`）と本節（triage 時点の総点検）は相補関係にある

## 計画フェーズの運用

実装着手前の曖昧点洗い出しを標準化する。`writing-plans` / `impact-converge` を使い以下を必ず出力する: ①**現状理解と影響確認**（対象 issue の要約、依存 issue / 関連 PR、コード・テスト・CI・ドキュメント・機械ガードへの波及先）②**リスクと曖昧点**（API 選定・互換性・パフォーマンス・外部依存等）③**実装ステップ案**（サブステップ分解、変更台帳、波及ログ）④**判断ポイント**（ユーザーに確認すべき方針選択肢を `AskUserQuestion` で提示）。ユーザーが方針承認後に実装へ移り、計画段階で未決事項が残る場合は実装に進まない。

## 変更収束ワークフロー (#1236)

本節は、Allagan Eye の**すべてのコード変更・設定変更・バグ修正**に適用する基本プロセス「**影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束**」の**単一の正 (SSoT)** である。

### 適用境界 (S2)

- **必須対象**: 機能追加・リファクタ・設定変更・CI / スクリプト / 規約変更・**すべてのバグ修正**
  - **通常〜大規模変更**: `docs/superpowers/plans/YYYY-MM-DD-<topic>.md` を作成し、変更台帳 + 波及ログを持つ（`writing-plans`）
  - **小規模変更**（単一バグ修正・設定 1 箇所変更等）: 以下の **最小 5 行の軽量変更メモ** を書いてから着手する
    1. `目的`（バグ修正なら根本原因を 1 行）
    2. `影響確認`（コード・テスト・CI・ドキュメント・機械ガードへの波及、類似箇所横展開）
    3. `変更対象`（編集ファイル一覧）
    4. `検証方法`（実行するテスト・lint・ガードコマンド、再現テスト RED→GREEN）
    5. `波及ログ`（実装・テスト中に判明した追加波及と処置）
- **唯一の省略例外**: 純粋な誤字修正（コード・設定・仕様・挙動・識別子を変えない自然言語の誤字のみ）は、`影響確認: 影響なし（純粋な誤字修正）` の 1 行確認のみで計画文書化を省略できる

### 5 段階ループとスキルの役割分担

| 段階 | 実施内容 | 担当スキル |
| --- | --- | --- |
| 1. 影響確認 | コード・呼び出し元・同種箇所・テスト・CI・ドキュメント・機械ガードへの波及を事前列挙。バグ修正は Phase 1–2 の根本原因調査＋類似箇所横展開をここで完了 | `impact-converge` + `systematic-debugging` |
| 2. 文書化 | 変更台帳・波及先・検証方法を計画文書（または最小 5 行の軽量変更メモ）に記録してから編集に入る | `writing-plans` + `impact-converge` |
| 3. 実装・テスト | 失敗テスト先行 (RED→GREEN→REFACTOR) で最小実装し、最新の作業ツリー（PR 作成時は最新 HEAD）でコマンドを実測実行して確認する | `executing-plans` + `test-driven-development` + `verification-before-completion` |
| 4. 波及立ち戻り | 実装・テスト・レビュー中に未記載の波及が見つかったら**無記録に直さず計画文書へ立ち戻って追記**してから修正・テストを反復する | `impact-converge` + `scope-guard` |
| 5. 収束判定 | ① 変更台帳全 ID 完了 ② 未処理波及 0 件 ③ §PR 作成 path 別自動チェック・§実機検証 trigger 表（`gui-eval` を含む）の最新実測 pass（commit 必須の mutation certify と `gui-artifact-finalize-once` の最終化成果物は commit 後の最終収束で確定、実機検証フォールバックはユーザー承認＋Self-Test Report 1 行記録で閉じる） ④ 取りこぼし横断 grep 0 件 のすべてを報告直前ゲートで確認するまで 1〜4 を反復 | `impact-converge` + `verification-before-completion` + `review-pr` |

> 上記 5 つの外部基盤スキルは `obra/superpowers` v7.1.0 (MIT) 由来で、**repo 内には登録せず `~/.config/opencode/skills/` へ配置**して利用する（配置手順は [`docs/developer-setup.md`](developer-setup.md) §外部基盤スキル）。本 repo には固有の収束スキル `.agents/skills/impact-converge/` を置く。

### 波及によるスコープ拡大と無計画な「ついで直し」の境界 (Iron Law 3)

- **受け入れる拡大（直接の波及）**: 影響確認・テスト・レビューで判明した呼び出し元・対になる層（CLI/GUI、Python/Rust）・既存テスト・CI・機械ガード・関連ドキュメント・同種バグ横展開の修正。必ず計画文書へ立ち戻って記録してから同 PR 内で収束させる
- **拒否する逸脱（無計画なついで直し）**: 当該変更と因果関係のない改善・別課題・計画文書に未記録の拡大。`scope-guard` に従い別 issue 起票または revert する
- **分割検討の境界**: 波及を含めて実質対象ファイル数 `> 30` または実質追加行数 `> 1,000`（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）に達する場合、あるいは別レイヤーの独立設計を要する場合は `AskUserQuestion` でユーザーに Phase 分割 / 別 issue 分離を確認する

### 規約・ガード導入の 3 点セット (G1-1) の充足

1. **発火点**: `.agents/skills/impact-converge/SKILL.md`（要求 ID `R-W1`〜`R-W4`）、`.agents/skills/scope-guard/SKILL.md`、`.agents/skills/review-pr/SKILL.md` Step 5.2（`R-P1`）、`AGENTS.md` §Iron Law 3 / §開発ワークフロー / §バグ修正時の方針（living doc の行番号は `line-refs` 規約により書けないため Step 名・要求 ID + pin test で特定）
2. **収束時・未収束時・省略時の 1 行記録義務**: 収束時・誤字省略時は PR 本文または完了報告に、未収束・中間報告時は作業報告に次のいずれか 1 行を残す（空欄・無記載は未実施扱い）。収束時は `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 0 件)`、未収束・中間報告時（commit / 最終化待ち・未解消ブロックが残る場合）は `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 <M> 件: <項目と理由>)` とし完了主張・PR 作成を禁止する（ユーザー承認済みの実機検証フォールバックは §実機検証 trigger 表の 1 行記録で閉じる）。純粋な誤字修正で省略した場合は `影響確認: 影響なし（純粋な誤字修正）` を残す
3. **発火側の red 実証**: `tests/scripts/test_skill_record_verification.py` が `impact-converge` の要求表（`R-W1`〜`R-W4`）の 1:1 束縛・keyword 削除 red 実証・`review-pr` の `計画・波及の収束` 箇条削除 red 実証・必須条項削除 red 実証を機械検査する。宣言台帳は `docs/declaration-catalog.md` の `change-convergence-workflow` 行

## Issue ラベル運用

`role:*` ラベルは**廃止**。prefix ラベルは `[bug]` / `[doc]` / `[refactor]` / `[task]` / `[question]` / `[risk]`、スコープラベルは `l2a-gui` / `l2b-installer` / `l2-workflow` / `l2-decision` / `l1-residual`、優先度ラベルは `P1-high`（後続の前提条件）/ `P2-medium`（通常）/ `P3-low`（見直し時に再検討）を使う。

## Memory 階層化

プロジェクト内で共有・再利用する知見を 2 層構造で管理する: **L1** = `AGENTS.md`, `docs/l2-workflow.md`（恒久・規約とワークフローの正）/ **L2** = `docs/knowledge/*.md`（恒久・セッション横断の調査結果・トラブルシュート・判断基準の蓄積）。個別セッションの一時状態（進行中の PR 番号・タスク進捗）は計画文書（`docs/superpowers/plans/`）または TodoWrite に残し、汎用知見に育ったら `docs/knowledge/` または該当規約ドキュメントへ反映する。

## schema 編集ワークフロー (#612)

`metadata.json` のスキーマは [`schemas/metadata.schema.json`](../schemas/metadata.schema.json) (draft-2020-12) を機械可読の正、[`docs/metadata-spec.md`](metadata-spec.md) を人間可読の正とする二層 SSoT 構造。

### 編集手順

1. `schemas/metadata.schema.json` の `properties` / `required` / `$defs` を更新する
2. 必要なら `docs/metadata-spec.md` のテーブル / 説明を更新する
3. `python scripts/codegen/generate.py` で `allaganeye/metadata_types.py` (TypedDict) と `gui/src/types/metadata.generated.ts` (interface) を再生成する
4. [`gui/src/types/metadata.schema.ts`](../gui/src/types/metadata.schema.ts) の field set / required / nullable を JSON Schema と完全一致させる（refine 制約は zod 側のみ）
5. [`allaganeye/commands/split_matches.py`](../allaganeye/commands/split_matches.py) の `_build_metadata_payload` を新しい必須フィールドに合わせて更新する（pyright が型で検出する）
6. `metadata_types.py` / `metadata.generated.ts` を必ず commit する（CI が `git diff --exit-code` で fail する）

### CI ガードと refine 制約

- `python` job: `python scripts/codegen/generate.py --py` 実行 → `git diff --exit-code allaganeye/metadata_types.py`
- `gui-frontend` job: `node gui/scripts/generate-ts.mjs` 実行 → `git diff --exit-code gui/src/types/metadata.generated.ts`
- `end_time >= start_time` 等のセマンティック制約は JSON Schema では表現せず、zod (GUI) と CLI 側 InputFileError で個別に enforce する。reader 側の前方互換 (legacy `note` / 未知フィールドの passthrough) も同様で、JSON Schema は strict、zod が `.passthrough()` で緩く受ける二層構造

### 関連ファイル

[`schemas/metadata.schema.json`](../schemas/metadata.schema.json) / [`scripts/codegen/generate.py`](../scripts/codegen/generate.py) / [`scripts/codegen/README.md`](../scripts/codegen/README.md) / [`gui/scripts/generate-ts.mjs`](../gui/scripts/generate-ts.mjs)

## 規約・ガード導入の 3 点セット (G1-1)

規約 / ガード / チェックを**新設**するときは次の 3 点を必ず揃える。1 つでも欠けると「導入したが 1 度も赤を出していない機構」になり、規約だけが増えて風化する。

1. **発火点をファイルと行で指定する** — skill step / CI job / hook のいずれかを**ファイル名と行番号**で書く。「doc に書いた」だけでは発火点にならない。本節の条文だけでも「規約の存在と適用語」を同一行に含む参照行を実装側に置く
2. **非実施時の 1 行記録義務** — 実施しなかった場合に理由を 1 行残す義務を課す。これがないと「意図的に skip したのか / 忘れたのか」が事後追跡できない。既存例は [`.agents/skills/review-pr/SKILL.md`](../.agents/skills/review-pr/SKILL.md) §Step 5a の `Codex review 起動: 非対象 (理由: ...)` 形式
3. **発火側の red 実証** — 違反を**一時注入**して **exit code の生値**で発火を観測し、その観測を pin test として同梱する。「テストが green」は機構が動いた証拠にならない

**red 実証の最小手順**: ①違反を一時注入する（checkbox を 1 件 unchecked に戻す / 偽の日付を入れる / 宣言を 1 件抜く 等）②ゲートを直接起動し exit code を生値で観測する（`|| true` や `-q` で握り潰さない）③注入を戻し exit 0 に復帰することを確認する（false-red でないことの確認）④1-3 を pin test 化して同梱する。実例（PR #819 の no-op）は `docs/knowledge/process-incident-notes.md` を参照。

### 参照契機 (誰がいつ引くか)

| 契機 | 何をするか |
| --- | --- |
| [`review-pr`](../.agents/skills/review-pr/SKILL.md) Step 5 | PR が CI job / hook / skill step を**新設**している場合、本節の 3 点に照らして検証し、欠けていれば Step 5b トリアージ表に計上する |
| [`create-task`](../.agents/skills/create-task/SKILL.md) §ガード / 規約 / チェックを追加する issue の受け入れ条件 | 「ガードを追加する」issue 起票時に `## 受け入れ条件` に 3 点セットを反映する |
| [`AGENTS.md`](../AGENTS.md) §開発ワークフロー | 発見可能性の確保のため 1 行リンクを置く |
| brainstorming (規律のみ) | **コード上の発火点ではない。** 再発防止機構を設計する creative work で本節を引くのは実行者次第であり「実装済みの発火点」と数えない |

### Red Flags

| 浮かんだ思考 | 実態 |
| --- | --- |
| 「doc に規約を書いたから導入完了」 | ①未達。doc は発火点ではない。skill step / CI job / hook のどれに載るかを行で示す |
| 「テストが green だから機構は動いている」 | ③未達。no-op でも green になる。違反を注入して非ゼロ exit を観測するまで動作証拠はない |
| 「実施しなかったが自明なので記録は不要」 | ②未達。意図的な skip と失念が事後に区別できなくなる |
| 「文章だけ足しておいて機械検査は次の PR で」 | 3 点セットは分割不可。①だけ先行させた規約は次の PR まで no-op で風化する |

## ルールと強制メカニズム

本プロジェクトの基本ルールは **Iron Law** (6 条 + Red Flags) として `AGENTS.md` §Iron Law に記される。**条文と Red Flags の正は `AGENTS.md`**。本ドキュメントでは重複記載しない。

### 強制メカニズム

[obra/superpowers](https://github.com/obra/superpowers) の「Iron Law / Red Flags / Gate Function」パターンに倣い、ルールを書くだけでなく**エージェントが自己抑制せざるを得ない語彙と構造**を配置する。

| 層 | 実装 | 役割 |
| --- | --- | --- |
| 1 | `AGENTS.md` (project rules) | Iron Law + Red Flags をセッション先頭で常時読込 |
| 2 | `impact-converge` + `obra/superpowers` 基盤 5 スキル | 影響確認・計画文書化・TDD・根本原因調査・波及立ち戻り・実測確認の実行 |
| 3 | `enforce-acceptance-criteria` skill | `review-pr` から呼ばれる Gate Function。受け入れ条件の逐条検証 |
| 4 | `scope-guard` skill + `scripts/check_scope.py` | 無計画なスコープ逸脱の検知と波及拡大境界の強制 |
| 5 | `review-pr` skill | PR レビューと収束ゲートの検証（収束ループは `impact-converge`） |
| 6 | PR テンプレート (`.github/pull_request_template.md`) + `pr-checklist.yml` | Iron Law 1/3/4/6 の逐条チェックリストと CI 機械ゲート |
| 7 | ユーザー最終承認 | マージは全て Idios が実行、未達 PR は差し戻し |

> 旧 Claude Code 専用の自動 hook 機構は廃止した (#1236)。hook を使わない現行エージェント運用での強制力と代替手順は §Zed 期の強制・継続機構 に集約する。

## Zed 期の強制・継続機構 (#1067)

Claude Code hook を持たない OpenCode / Zed 等のエージェント運用で「どの機構を何で代替し、強制力がどれくらいか」の**単一の正**である (`docs/declaration-catalog.md` の `zed-hook-fallbacks`)。

### 機構マトリクス

| 機構 | 現行の実装 / 代替手段 | 強制力 |
| --- | --- | --- |
| Iron Law / Red Flags のセッション注入 | `AGENTS.md` の project rules 常時読込 | 中 (毎 turn 読まれる) |
| bulk 操作ゲート (Iron Law 2) | 主エージェントの散文 3 択確認（§Iron Law 2 (bulk 操作) の Zed 経路、bulk 閾値 (3 件) は `AGENTS.md` Iron Law 2 が SSoT） | 弱 (規律依存) |
| multi-scope / 大規模逸脱ゲート (Iron Law 3 backstop) | `scripts/check_scope.py`（staged / `--base` による multi-scope + 30 file / 1,000 line 規模検査）+ `scope-guard` skill | 弱 (手動 / スキル実行) |
| PR マージの always gate | マージは user (Idios) が実行（§強制メカニズム の層 7） | 中 (人間が実行) |
| local branch の掃除 | `scripts/cleanup-claude-branches.sh --apply` の手動実行（対象: `main` / `master` / `develop-*` 以外の全 local branch） | 弱 |
| orphan commit 検出 | 手動 `git fsck --unreachable --no-reflogs` / PR 作成時の branch HEAD 確認 | 弱 |
| merge 後の規約再読込 | 任意（機械機構なし） | なし |
| 選択肢提示 | 散文 N 択（元の指示の択数。bulk は 3 択必須、§AskUserQuestion の等価物） | 中 (規約 + 可読性) |
| ユーザー訂正の蓄積 | 汎用知見を `docs/knowledge/` または `AGENTS.md` / 該当規約 doc へ反映（§Memory 階層化） | 弱 (手順のみ) |

**強制力の尺度**: `強` = 機械的に停止する / `中` = 毎 turn または規約で読まれるが最終的には規律依存 / `弱` = 文書化された手順があるが自動発火しない / `なし` = 手順も無い。機械ゲートは CI (`pr-checklist.yml` / `ci.yml`) 側で担保する。

**手動代替の実施記録**: 上表の `弱` の行を実施しなかった場合は「未実施 (理由)」を **PR 本文の 実機検証 節 (plain bullet)** に 1 行残す（PR を伴わない作業では最終報告に 1 行。§規約・ガード導入の 3 点セット ②）。orphan 検出の `--no-reflogs` は省略しない（reflog に残る detached commit を reachable 扱いにして検出漏れになる）。

### Iron Law 2 (bulk 操作) の Zed 経路

ローカル自動 hook が無いため、**主エージェントが操作前に散文で確認する**: ①対象を実測して列挙する（件数を出す）②サンプルを 1 件提示する ③`(a) 全件 OK【Recommended】/ (b) 個別調整 / (c) やめる` を提示し **user の回答を待つ** ④承認後に実行し実行後の件数を報告する。

- bulk 閾値の正は `AGENTS.md` Iron Law 2（**bulk 閾値 (3 件)**、時間窓に関わらず 3 件以上の同種一括操作は確認必須。`scripts/check_declarations.py::check_bulk_threshold` が一致を機械検査する）
- `deferred` ラベルの一括付与など影響の大きい操作は 2 件以上でも慎重に事前確認する。回答が曖昧な場合は**未承認**として実行しない
- 実施しなかった場合も「未実施 (理由)」を 1 行残す（記録先は PR 本文の 実機検証 節）

### AskUserQuestion の等価物

- 専用の質問 tool を持つ環境では tool で選択肢を提示し、持たない環境（Zed 等）では主エージェントが**応答本文内の散文で同じ選択肢 (Recommended 付き) を提示し、user の回答を待つ**。これを本 repo における等価物と定める (#1067)
- **選択肢の数は元の指示に従う**: Iron Law 5 の標準は 2-4 択。bulk 操作確認は 3 択必須。それ以外は元の節が定める択数をそのまま使う
- 書式: 各選択肢に記号 + 1 行説明を付け 1 つに Recommended を付ける。記号と Recommended の表記は元の節の慣習を保つ。**回答が来るまで次の作業に進まない**
- **skill 本文の `AskUserQuestion` 表記は可搬性のため残す**（利用環境の等価物へ読み替える）。eval fixture は履歴記録のため対象外

### 自動化の余地と限界

- git hook (`core.hooksPath`) では Iron Law 2 を代替できない（`gh` の bulk 操作を捕捉しない）
- branch 掃除 script (`scripts/cleanup-claude-branches.sh`) は安全条件 (merged / active 不在 / cooldown) を実装済みで squash merge も OID 一致で拾う (#827)。対象は `main` / `master` / `develop-*` 以外の全 local branch

## タスクフロー

**単一セッションが順次タスクを実行**するためフェーズ間のハンドオフは不要: 影響確認・文書化 → TDD 実装・テスト・波及立ち戻り → 実測確認 → PR 作成 → `review-pr` → ユーザー承認 → ユーザーがマージ。各フェーズの完了時に次へ渡すコンテキスト（PR 番号・テスト結果等）を明示する。

- **PR 作成と同一セッションで `review-pr` を呼んだ場合**: 同セッション内で PR ブランチに追加コミットを積み、再度 `review-pr` を呼ぶ
- **レビュー専用セッションの場合**: PR ブランチへの**書き込み系操作 (`Edit` / `commit` / `push` / `gh pr comment`) は一切行わず**、レビュー報告と次アクション提案をユーザーへ提示する (`git checkout` は read 目的なら可。詳細は `.agents/skills/review-pr/SKILL.md` 冒頭「重要」)。PR 作成セッションが修正 commit & push した後に `review-pr` を再実行して再確認する

## ローカルブランチ掃除 (#477)

VS Code（WSL2 + Windows の二拠点併用）の単一リポジトリ運用で、マージ済みローカルブランチを `scripts/cleanup-claude-branches.sh` で安全条件を満たすものだけ削除する。

### branch cleanup の安全条件 (AND)

1. **merged**: 最新 (`sort -V`) の `origin/develop-*` または `origin/main` の祖先、**または** local branch tip の OID が `gh pr list --state merged` の head commit OID 集合に一致する（squash merge は祖先にならないため OID 同一性で補完する。#827）。gh または timeout が不在・失敗時は is-ancestor のみに fallback する
2. **active 参照なし**: `git worktree list --porcelain` の branch 集合に含まれない
3. **24h cooldown**: 最終 commit が 24h 以上前

**対象範囲**: `main` / `master` / `develop-*` 以外の全ローカル branch（`claude/` prefix 限定は撤廃）。保護 branch は列挙段階で除外する。**評価順序**は AND 2 → AND 1 → AND 3。最初に fail した条件が `kept <branch> (reason: not-merged | active | cooldown)` として記録される。最新 ref が未 fetch なら is-ancestor false で keep（安全側）、`git fetch` はスクリプト内で実行しない。

### 手動実行

```bash
scripts/cleanup-claude-branches.sh                              # dry-run
scripts/cleanup-claude-branches.sh | scripts/format-cleanup-log.sh  # 人間可読に整形
scripts/cleanup-claude-branches.sh --apply                      # branch -D 実行
```

## brainstorming sweep 規約 (#746 教訓)

brainstorming で「stale 参照 X を更新する」「dangling reference を sweep する」のようなスコープ確定を行うとき、個別箇所の `Read` だけでは漏れが出る。**Q1 で sweep 範囲を提示する直前に repo-wide grep を実行**し、結果を全件 inventory する。

- `git grep -nE "<symbol>" -- ':!docs/superpowers/' ':!docs/archive/'` を実行し、結果を全件 spec の詳細設計 / 受け入れ条件に列挙する
- spec の受け入れ条件に「repo 全体で残っていない」と書くなら、その AC を sweep 確定時点で grep 検証する
- 複数の関連 symbol で構成される場合は `(appErrorMessage|appErrorHint|appErrorCodeIs)` のように同類をまとめて grep する
- 経緯（PR #746 の 2 file 追加 discovery）は `docs/knowledge/process-incident-notes.md` を参照

## subagent 起動規約 (#746 Phase C / #741 Task 5 教訓)

実装 / scan / refactor task で限定スコープを subagent に dispatch するとき、prompt に**必ず**以下の HARD-GATE を含める。これがないと subagent が独断 fix を進めて Iron Law 3 (scope creep) や Iron Law 5 (independent judgment) を踏む。

### Stop-on-scope-creep (subagent prompt に必須記述)

- subagent prompt の `## Stop conditions` セクションに「Predefined scope を超える発見 (新 file の dangling ref / 想定外の修正候補 等) → STOP, report BLOCKED with finding details」と「想定外 finding に対して独断 fix することは禁止 (scope expansion は controller + user の判断)」を含める
- `## Self-review` または `## Report` セクションに「scope 外の独断行動なし」項目を追加し、subagent に self-confirm を要求する
- 経緯（PR #746 Phase C の独断 fix）は `docs/knowledge/process-incident-notes.md` を参照

### Orphan commit 防止 (controller 側 verification)

subagent が `git checkout <SHA>` 等で detached HEAD に入ってから commit すると commit は orphan 化する。controller (main session) は subagent dispatch 後に `git log <branch> --oneline -5 | grep <expected-SHA>`（到達性確認）と `git log origin/<base>..HEAD --oneline`（push 前の commit 一覧確認）を**必ず**実行する。想定 commit 数と一致しなければ orphan commit が発生している。検知時は `git cherry-pick <orphaned-SHA>` で現 HEAD 上に同内容の新 commit を作り直す（push 済 PR は force push 不要）。経緯は `docs/knowledge/process-incident-notes.md` を参照。

### AskUserQuestion で scope 拡大選択肢を出さない (#732 教訓)

controller が subagent reviewer の判定を受けて AskUserQuestion を組み立てる時、**subagent reviewer が scope 外と判定した finding に対して「本 PR 内修正 (scope 拡大)」を選択肢に追加しない**。subagent recommendation を第一の選択肢 (Recommended) に置き、他は subagent が挙げた選択肢のみ提示する。user が `Other` で明示提案するまで scope 拡大は出さない。`review-pr` Step 5b のトリアージ表でも同様に適用する。

## skill 改修ワークフロー (empirical-prompt-tuning)

skill を**新規作成**または複雑な分岐を持つ形で大幅再設計する際、曖昧さを bias-free な subagent 評価で点検したい場合に**任意で参照するリファレンス**である（**必須ゲートではない**。Self-Test Report への専用セクション記載義務および未実施時のブロッカー扱いは廃止済み）。

- 上流参照: <https://github.com/mizchi/skills/tree/main/empirical-prompt-tuning>（vendoring はしない）
- 実施する場合の目安: 中央値 1 + edge 2 のモックシナリオで独立した fresh subagent を起動し、構造的欠陥（判定基準不在・必須手順の欠落）が解消された時点で打ち切る。通常の簡素化・手順削除・文言整理では実施不要

## Codex fallback (C6、Codex token 枯渇 / failure 時)

`codex` CLI が以下で fail した場合、**レビューを実行している agent 自身**（主エージェント。`review-pr` が subagent として dispatch されている場合はその subagent）が直接レビューを fallback 実行する。別 subagent は spawn しない。Iron Law 1 / 6 違反を防ぐ。

### 検出条件

| 検出条件 | 判定 |
| --- | --- |
| exit code 非ゼロ + stderr に `rate.?limit`, `quota`, `429`, `usage_limit` のいずれか | **token 枯渇 (明確)** → 自動 fallback |
| exit code 非ゼロ + stderr に `auth`, `unauthorized`, `401`, `403`, `api.?key` | **認証失敗 (明確)** → 自動 fallback + user notify |
| exit code 非ゼロ + stderr に `timeout`, `EHOSTUNREACH`, `ENETUNREACH`, `ECONNRESET` | **network failure (明確)** → 自動 fallback |
| exit code 非ゼロ + 上記いずれにも該当しない stderr | **曖昧** → user に AskUserQuestion (再試行 / 主エージェント直接レビュー / abort) |
| exit code 0 + stdout が空 / parse 不能 | **応答異常** → user に AskUserQuestion |

実装は skill prompt 側 (`review-pr` SKILL.md Step 5a) で行う。fallback は**レビューを実行している agent 自身**が直接レビューし、「Codex fallback notice」を必須記載する (§Codex 運用 C6)。

### Fallback 戦略

- `codex review "<focus + diff 指示>"` が fail した場合: レビューを実行している agent 自身が直接レビューする。focus は Codex に渡したものと同じ導出結果を使い、「adversarial / approve させない姿勢」を明示する
- `codex exec` が fail した場合: 主エージェントが体系的なデバッグ手順で自力調査する。`scope-guard` 規約（独断 fix 禁止）は維持する

### Fallback 実行時の必須記載 (Iron Law 5 整合)

skill report (`review-pr` Step 6 レビュー報告) に以下を**必ず明示**する:

```text
> **Codex fallback notice**: 本 review は Codex CLI が <検出条件> で fail したため、
> 主エージェントの直接レビューで代替実行しました。Codex 側の review は次セッションで再試行を推奨します。
> stderr 要約: <stderr の先頭 200 字>
```

### Fallback の限界 (明示)

- Codex は独立 model の second opinion。主エージェント直接レビューは self-review に近く、bias 構造が同じになる
- 重要 PR (release 直前 / 大規模 refactor / [`.agents/skills/review-pr/SKILL.md`](../.agents/skills/review-pr/SKILL.md) §「core 変更対象ファイル」の表に該当) で fallback が trigger した場合、user に AskUserQuestion で「Codex 復旧待ち / 主エージェント直接レビュー / abort」の 3 択を提示する。fallback notice に使用モデルを残し、後日 Codex 復旧時に再 review の要否を判断可能にする

## 俯瞰レビュー fallback（独立セッション / 別モデル不可時）

俯瞰レビュー（観点の正: [`docs/overview-review-guide.md`](overview-review-guide.md)）は別モデルまたは独立 fresh subagent で実施するのが原則である（正は `AGENTS.md` §モデルルーティング）。独立モデルが usage limit / 障害 / 環境制約で使えない場合の fallback を本節で定める。

### 発動条件と実行メカニズム

俯瞰レビュー用の別モデル / 独立セッションが起動できない状態。独立セッション / 別モデルが使えない間、俯瞰レビューは**主エージェントが [`docs/overview-review-guide.md`](overview-review-guide.md) の観点で代行**する。技術レビュー（Codex）と俯瞰レビューは併存レイヤーであり、Codex が使える場合は並列独立に実行して主エージェントが突合・トリアージする。

### Fallback 実行時の必須記載（Iron Law 5 整合、C6 と同型）

fallback で主エージェントが俯瞰レビューを代行した成果物（PR 本文 / spec / doc / 実装）には、異モデル独立レビュー済との誤認を防ぐため以下を**必ず明示**する:

```text
> **俯瞰レビュー fallback notice**: 本成果物の俯瞰レビューは独立モデル不可のため主エージェント（<使用モデル>）が代行しました。
> 重要変更は別モデル / 独立セッションでの再レビューを推奨します。
```

### Fallback の限界（明示）

- 主エージェントによる俯瞰レビュー代行は自己レビューに近く、bias 構造が同じになる。重要 PR / 不可逆操作に関わる成果物は可能な限り別モデルまたは独立 fresh subagent による再レビューを経てから merge する
- fallback notice に使用モデルを残し、事後に再レビュー要否を判断可能にする

## subagent + Codex 直列構成 (C5)

大規模実装 / 重要 PR では fresh subagent (`subagent` / `spawn_agent`) が実装し、Codex review を**直列**で組み合わせる。並列ではなく直列にする理由は、Codex 自身に fix させないこと、同一 model と Codex の並列起動では finding が重複するだけで bias が減らないこと、各 stage で人 (Idios) が介入できる checkpoint を確保することによる。agent からの Codex 実行は §Step 4 の invocation path と同じく **`codex` CLI 直接呼び出し**。

### Flow

1. **Stage 1**: 主エージェント内 fresh subagent が実装（per-task dispatch / 2-stage review / HARD-GATE: scope 超過は BLOCKED 報告）
2. **Stage 2**: controller (主エージェント) が branch HEAD の到達性を確認し、orphan commit を検出したら cherry-pick で復旧する
3. **Stage 3**: Codex review (tier 1) で adversarial pass（focus 文字列で固有焦点を指定。Codex 自身に commit させない。fail 時は §Codex fallback (C6)）
4. **Stage 4**: controller + Idios で triage（`review-pr` Step 5b の (A) / (C) 分類。出所 = codex:review として統合）

### Iron Law 6 Pre-flight Step 4 との違い

| 軸 | Pre-flight Step 4 (C2) | subagent + Codex 直列構成 (C5) |
| --- | --- | --- |
| 起動タイミング | PR 作成**直前** (Step 1-3 通過後) | `review-pr` 段階の **deep-dive** (Step 5a) |
| 必須 / オプション | **必須** (Pre-flight ゲート) | optional（起動条件は [`.agents/skills/review-pr/SKILL.md`](../.agents/skills/review-pr/SKILL.md) §「core 変更対象ファイル」と §「root cause の 2 用法」） |
| 直前 stage | Step 3 path 別自動チェック | subagent 実装 + reachability 確認 |

Stage 3 で Codex CLI が fail した場合は §Codex fallback (C6) に従い主エージェント直接レビューを代替起動し、Stage 4 triage と fallback notice を同様に実施する。

## 外部依存規約 (#649/#651/#703/#721 教訓)

外部依存 (Python / npm / cargo / OS binary tarball 等) の**版を固定する**。3 つの形がある: ① **DL URL は immutable にする**（`master` / `main` / `latest` / `raw HEAD` 禁止）② **依存 manifest には上限を付ける**（`>=X` は新 major を無検証で招き入れる）③ **再現が要る版は exact pin する**（範囲指定は「範囲内の最新」に解決されるので再現環境にはならない）。経緯は `docs/knowledge/process-incident-notes.md` を参照。

### 受け入れ可能なソース

| ソース | 形式 | 例 |
| --- | --- | --- |
| PyPA versioned tag | `https://github.com/pypa/<repo>/raw/<tag>/...` | get-pip.py |
| BtbN monthly snapshot | `https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-YYYY-MM-{28,29,30,31}-*/...` | FFmpeg n8.1 |
| npm registry version pin | `package.json` の `dependencies` で `"^X.Y.Z"`（transitive は package-lock.json で fix） | tauri / vite |
| cargo registry version pin | `Cargo.toml` の `tauri = "2.11"`（transitive は Cargo.lock で fix） | tauri-utils |
| SHA-pinned download | `https://.../...-<commit-hash>.tar.gz` + SHA256 checksum | FFmpeg checksum |
| pip manifest version pin | `pyproject.toml` の dependencies / optional-dependencies で**上限付き** (`>=X,<Y`)。直接 import するものだけ宣言 | opencv-python-headless / typer / click |
| pip exact pin (再現環境) | `constraints.txt` の `name==version`（repo 内の再現専用。transitive の固定にも使う） | cv2 / numpy / scipy / codegen chain |

### 禁止パターン

| パターン | 理由 |
| --- | --- |
| `https://.../master/...` / `https://.../main/...` | upstream の breaking が即影響 |
| `https://.../latest/...` / `https://raw.githubusercontent.com/.../HEAD/...` | retention / 互換性が保証されない、HEAD は可変 |
| `npm install <pkg>` (version 未指定) | semver caret semantics で意図せぬ major up に脱する |
| `pyproject.toml` の `>=X` (上限なし) | 新 major が CI と配布物へ無検証で流入する |
| 範囲指定を「再現環境の pin」と見なす | `>=4.8,<5` は範囲内の最新に解決する。範囲は互換性の宣言であって再現ではない（再現は `constraints.txt` の `==`） |

### 検証手順

`scripts/build-portable-zip.ps1` / `.github/workflows/*.yml` / install script を編集する場合は、該当行のコメントに「must be immutable (versioned tag / SHA pinned)」と記載し、Pester regression (`scripts/tests/build-portable-zip.Tests.ps1`) で URL に `master`, `main`, `latest`, `HEAD` の literal が含まれないことを assert する。`review-pr` skill は installer / workflow PR を review するときに本 § を引いて URL 規約適合を Step 5b トリアージで逐条検証する。

`pyproject.toml` / `constraints.txt` を編集する場合は、①`constraints.txt` に行を足したら `pytest tests/test_dependency_pins.py` が赤 → 緑になることを確認する（pip は constraints file の未使用行を無言で無視する）②新しい `pip install` を足したら `-c constraints.txt` を付ける（付け忘れると同一 workflow / build 内に constraints 非適用の解決が 1 本残る。`scripts/build-portable-zip.ps1` 側は Pester の `Dependency constraints wiring (#916)` が pin）③検出出力に影響する依存 (cv2 / numpy / scipy) を bump する場合は **bit-exact baseline の再取得が必要**（[`docs/developer-setup.md`](developer-setup.md) §9）。

**`-c` の射程外 (既知の残余)**: constraints は PEP 517 の分離ビルド環境へ伝播しないため `[build-system] requires` の `setuptools` は固定できない。`pip` 自身の版も固定していない。constraints は**本 repo の install 経路専用**で、第三者の `pip install kobutachan-allaganeye` には効かない（`pyproject.toml` の範囲だけが効く）。

## 参考

- [code.claude.com/docs/en/skills](https://code.claude.com/docs/en/skills) — skill 設計ガイド
- [code.claude.com/docs/en/best-practices](https://code.claude.com/docs/en/best-practices) — 単一セッション推奨
- `docs/release-process.md` — ブランチ戦略と手動リリース手順
- `docs/issue-policy.md` — Issue 起票ルール
- `plans/2026-05-07-l2-v020-roadmap.md` — L2 (v0.2.0) のロードマップ
