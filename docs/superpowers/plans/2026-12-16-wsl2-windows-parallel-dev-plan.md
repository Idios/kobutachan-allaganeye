# WSL2 + Windows 二拠点並列開発・`.claude/` 整理・変更収束ワークフロー標準化 計画

- **日付**: 2026-12-16
- **状態**: **承認済み**（2026-12-16 に D1/D3/D4/D5/D6・C1〜C3・S1〜S2 を全件承認）
- **親 Issue**: `#1236`
- **対象**:
  - **Track 1**: 開発環境の前提変更（Windows 単独前提 → **WSL2 + Windows 二拠点並列開発**）
  - **Track 2**: Claude 利用終了に伴う `.claude/` 棚卸し・削除・残存価値資産の移設
  - **Track 3**: 「影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束」をコード変更・バグ修正の基本ルール / スキルとして標準化
- **基準 commit**: `194eafd`（`origin/develop-0.4.0` 系最新）
- **前提 doc**:
  - [`AGENTS.md`](../../../AGENTS.md)
  - [`docs/l2-workflow.md`](../../l2-workflow.md)
  - [`docs/developer-setup.md`](../../developer-setup.md)
  - [`docs/gui-development.md`](../../gui-development.md)
  - [`docs/wsl-gui-test.md`](../../wsl-gui-test.md)
  - [`docs/testing-guide.md`](../../testing-guide.md)
  - [`docs/declaration-catalog.md`](../../declaration-catalog.md)
  - [`docs/issue-policy.md`](../../issue-policy.md)

## 0. 確定前提・決定事項

### 0.1 確定した決定事項（2026-12-16 ユーザー承認済み）

| # | 論点 | 確定内容 |
| --- | --- | --- |
| **D1** | `scripts/check_feature_announcement.py` / `pwsh` (`W3`) | **(A) 確定**: WSL2 開発前提パッケージに Linux 版 `pwsh` (PowerShell 7) を導入（CI `ubuntu-latest` と一致） |
| **D2** | `.claude/settings.json` の `python` hook | **Track 2 へ統合**: Claude 廃止に伴い `.claude/settings.json` 自体が削除対象になるため旧 `W4` を廃止し、Track 2 で `.claude/` 全体の整理として扱う |
| **D3** | `gui-eval/SKILL.md` 改訂 (`W15`) の EPT 要否 | **(A) 確定**: empirical-prompt-tuning（scenario 更新 + subagent 評価）を実施する |
| **D4** | Issue 起票・PR 分割 | **(A) 確定**: 新規 issue を起票し、Track / Phase ごとに PR を分割して進める |
| **D5** | Claude 利用方針 | **確定**: Claude は今後使わない。`.claude/` のうち残す価値があるもの以外は削除し、残す資産を移設する |
| **D6** | コード変更・バグ修正の基本プロセス | **確定**: 「影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束」をプロジェクトの基本とする。波及によるスコープ拡大を受け入れ、バグ修正も同様の対応を必須とし、ルール化・外部実績スキル採用を行う |
| **C1** | `.claude/hooks/preuse.py` の残し方 | **(A) 確定**: `_PATH_SCOPE_MAP` 検証だけを汎用 CLI スクリプト（`scripts/check_scope.py`）へ切り出し、bulk 閾値 SSoT は `AGENTS.md` へ一本化 |
| **C2** | `.claude/agents/*.md` の扱い | **(A) 確定**: `sonnet` / `haiku` は削除。`allaganeye-fable-consult.md` のモデル非依存レビュー観点だけを `.agents/skills/`（または `docs/`）へ移設して任意の高推論モデルで使える形にする |
| **C3** | 「Fable 俯瞰レビュー (#945)」と `hook-test` CI ジョブ名 | **(A) 確定**: 「Fable 俯瞰レビュー」をモデル非依存の「俯瞰レビュー（別モデル / 独立セッション）」へ改称（`.github/scripts/check-pr-checklist.js` + `check-pr-checklist.test.js` + `.github/workflows/pr-checklist.yml` + PR テンプレート + `review-pr`/`release` スキル同時更新）。CI `hook-test` はジョブ名据え置きで中身を shell test 中心へ整理 |
| **S1** | 採用する外部スキル基盤 | **(A) 確定（2026-12-17 配置先更新）**: `obra/superpowers`（MIT・CLI 不要: `systematic-debugging`, `writing-plans`, `executing-plans`, `test-driven-development`, `verification-before-completion`）は repo に同梱せずユーザー環境の `~/.config/opencode/skills/` へ配置し、本 repo には固有の収束スキル（`.agents/skills/impact-converge/`）＋ `scope-guard` / Iron Law 3 改訂のみを登録 |
| **S2** | 小規模変更への適用境界 | **(A) 確定**: コード変更・設定変更・バグ修正は常に計画文書化（最小 5 行の軽量変更メモ可）＋影響確認を必須とし、純粋な誤字修正のみ「影響なし」1 行確認で省略可 |

### 0.2 拠点別の責務分担（Track 1）

- **変えないもの**: エンドユーザー向けの配布・対応ターゲット（**Windows のみ** / Portable ZIP / `allaganeye.bat` / WebView2 / Windows パス規則 / Windows CI ジョブ群）。

| 拠点 | 担当領域 |
| --- | --- |
| **WSL2 (Ubuntu / ext4)** | 日常の Python / GUI (React + TS + Rust Linux) 開発、unit test / lint / format / typecheck、GUI E2E (`scripts/wsl-gui-e2e.sh --workflow`)、GUI mutation testing (`npm run test:mutation`)、docs / skills / CI / シェルスクリプト改修 |
| **Windows (NTFS)** | 重い実動画テスト (`pytest -m slow` / `slow_detect` / `slow_pipeline` / `slow_gpu` / `test_indicators_gt.py` / `test_vtuber_gt_regression.py` / `test_masked_baseline_regression.py` / `test_audio_integration.py` / baseline 再生成)、サンプル動画 (`E:\` 632 GiB) 保全・チェックサム照合、`allaganeye-guard verify`、**L5 OBS プラグイン開発・OBS 実機検証**、Windows 固有確認（WebView2 / `explorer.exe` / NTFS ロック / D3D11VA・QSV・AMF / `scripts/build-portable-zip.ps1`・Pester） |
| **CI (`ubuntu-latest` / `windows-latest`)** | WSL2 側 PR に対する Windows 固有検証の自動ゲート (`python-windows-path-sandbox` / `gui-rust` / `installer-pester`) と全 Linux 品質ゲート |

### 0.3 SSoT 配置方針

- 二拠点並列開発の運用ルール、および変更収束ワークフローの **正 (SSoT)** は `docs/l2-workflow.md`（規約詳細）と `AGENTS.md`（入口ルール・発火点）に分離して置く。
- 複数 spot で参照・要約する事実は `docs/declaration-catalog.md` へ登録（＋ `tests/scripts/test_check_declarations.py` の `EXPECTED_IDS` 更新）し、`prose-not-restatement` 規約に従い内訳の複製を避ける。

## 1. 現状実測（2026-12-16）

| 項目 | 実測値 | 示唆 |
| --- | --- | --- |
| git worktree 構成 | `git rev-parse --git-common-dir` = `/home/idios/projects/allaganeye/.git`、作業 cwd = `/home/idios/.local/share/opencode/worktree/...` | worktree 直下に `.venv` が無い構成が通常運用。`scripts/wsl-gui-e2e.sh` の `$REPO_ROOT/.venv/bin` 固定は worktree で破綻する |
| WSL2 導入済みコマンド | `python3` (3.12.3), `node` (v24.24.0), `npm` (11.21.3), `cargo`, `Xvfb`, `xdpyinfo`, `WebKitWebDriver`, `ffmpeg`, `ffprobe`, `gh`、`$HOME/.cargo/bin/tauri-driver` | Node 24+ と GUI E2E 基盤は導入済み。Python は CI / Portable ZIP 同一版の 3.11.18 を別途 venv 用意する必要がある |
| WSL2 不在コマンド | `python`（`python3` のみ）, `pwsh`, `powershell`, `powershell.exe`（PATH 外） | `pytest` 内の `tests/scripts/test_check_feature_announcement.py` が `pwsh` 不在で exit 2 失敗する（D1 で Linux `pwsh` 導入確定） |
| `.gitattributes` / EOL | `git ls-files --eol` で `.sh` / `.ps1` 全 18 ファイルが `attr/` 未指定（index は LF） | Windows ↔ WSL2 並列編集で `.sh` へ CRLF が混入するリスクがある |
| CI ジョブ構成 | 17 ジョブ中 14 ジョブが `ubuntu-latest`、3 ジョブが `windows-latest` (`python-windows-path-sandbox`, `gui-rust`, `installer-pester`) | `test_export_cli.py` / `test_minimap_command.py` の `win32` 専用ケースが `python-windows-path-sandbox` に未登録 |
| `.claude/` 実態 | 全 9 ファイル（`settings.json`, `template-version.json`, `hooks/` 4 本, `agents/` 3 本）。加えて CI `hook-test`、`tests/hooks/` 9 ファイル、`check_declarations.py`、`check_agent_migration_sweep.py`、`scripts/cleanup-worktrees.sh` 等が参照 | 単純に `rm -rf .claude` すると CI `hook-test` / `doc-declaration-catalog` / `doc-agent-migration-sweep` / `python` が複数 red になるため、依存棚卸しと移設設計が必須 |

## 2. 変更の進め方（影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束）

本節の手順を本移行計画の実施方法とし、**Track 3 によりプロジェクト全体のコード変更・バグ修正の基本プロセスとして標準化する**。

1. **影響範囲の事前確認**: 対象変更（機能追加・バグ修正・リファクタ・設定変更）が波及するコード・テスト・CI・ドキュメント・機械ガードを列挙する。バグ修正では根本原因調査と類似箇所の横展開をこの段階に含める。
2. **文書化（計画・変更台帳への記載）**: 変更対象・波及先・検証方法を計画文書（変更台帳）に書いてから実装へ入る。
3. **波及発見時の立ち戻り**: 実装・テスト中に別コード・テスト・ドキュメント・CI への波及が見つかった場合、**その場で無記録に修正せず、計画文書（§3 台帳・§8 波及ログ）に立ち戻って変更内容と影響範囲を追記してから** 修正・テストを行う。
4. **追加修正の反復**: テスト失敗・レビュー指摘・実測で見つかった追加修正も同じく 1 → 2 → 3 を回す。波及によるスコープ拡大は、文書化と影響確認を経た正当な拡張として受け入れる。
5. **収束条件**: 以下をすべて満たした時点で完了とする。
   - 変更台帳の全 ID が `done`（または合意済みの `deferred (#issue)` / `won't-fix (理由)`）である
   - 波及・追加修正ログに未処理の項目が 0 件である
   - 全自動チェック・機械ガード・回帰テスト・CI が green である
   - 残存・取りこぼしを repo 横断 grep で確認し 0 件である

## 3. Track 1: WSL2 + Windows 二拠点並列開発 移行台帳

### 3.1 Track 1 サマリ台帳

| ID | Phase | 対象ファイル | 変更要約 | 状態 |
| --- | --- | --- | --- | --- |
| `W1` | 1 | `.gitattributes` | `.sh` 等の `eol=lf` 固定・`.bat` CRLF 明示・`.ps1` BOM 互換維持 | `done` (PR 1) |
| `W2` | 1 | `scripts/wsl-gui-e2e.sh` | worktree 時の `.venv/bin` 解決（`git-common-dir` フォールバック + env/repo ガード） | `done` (PR 1) |
| `W5` | 1 | `.github/workflows/ci.yml` | `python-windows-path-sandbox` へ `win32` 専用 CLI 衝突テスト 2 件を追加 | `done` (PR 1) |
| `W6` | 1 | `scripts/wsl-gui-cleanup.sh` | `--workspace` ヘルプを「一時 clone 専用（常設 repo 対象外）」へ整理 | `done` (PR 1) |
| `W3` | 2 | `docs/developer-setup.md` / `docs/wsl-gui-test.md` | WSL2 前提ツールに Linux 版 `pwsh` 導入手順を追加（D1 確定、`check_feature_announcement.py` 互換） | `done` (PR 2) |
| `W7` | 2 | `docs/l2-workflow.md` | 二拠点並列開発の SSoT 節新設・自動チェック表 / 実機検証表の境界整理 | `done` (PR 2) |
| `W8` | 2 | `AGENTS.md` | 二拠点並列運用ポインタ・`pyright` 両 OS 対応・サンプル動画文脈整理 | `done` (PR 2) |
| `W9` | 2 | `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | `dual-env-workflow` 行追加と `EXPECTED_IDS` 同期 | `done` (PR 2) |
| `W10` | 2 | `docs/developer-setup.md` | WSL2 + Windows 両輪セットアップ（Python 3.11.18 / FFmpeg 8.1 / Node 24+ / `pwsh` / `shellcheck`） | `done` (PR 2) |
| `W11` | 2 | `docs/gui-development.md` | WSL2 + Windows 前提表、`tauri dev` の `.venv` 要件、ポート 1420 Linux 解放 | `done` (PR 2) |
| `W12` | 2 | `docs/wsl-gui-test.md` | Node 24+、別 clone 同期撤廃、worktree `.venv` 解決、`wsl.exe` 補足化 | `done` (PR 2) |
| `W13` | 2 | `docs/testing-guide.md`, `docs/coding-conventions.md`, `docs/release-process.md` | 重いテスト/ZIP ビルドの Windows 担当、mutation WSL2 一元化、cp932 注意 | `done` (PR 2) |
| `W14` | 2 | `.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.test.js`, `scripts/capture-readme-screens.mjs` | PR テンプレートの WSL2 / Windows 検証書き分け、テンプレート box 件数テスト同期 (24→25 / 13→14)、スクショのフォント差注記 | `done` (PR 2) |
| `W15` | 3 | `.agents/skills/gui-eval/SKILL.md` + `eval/**` | WSL2 直接実行フローへ簡素化 + EPT 実施（D3 確定） | `done` (PR 2) |
| `W16` | 3 | `.agents/skills/{iterate-review,release,create-task,close-issue}/SKILL.md` | `pyright` 両 OS 対応、Windows + Git Bash / PowerShell 注記を補足化 | `done` (PR 2) |

> 旧 `W4`（`.claude/settings.json` の `python` 対応）は D2 / D5 により Track 2（`C1`〜`C3` / `CL1`〜`CL6`）へ統合。

### 3.2 Track 1 各項目の詳細（変更内容 / 影響・波及先 / 検証方法）

#### W1: `.gitattributes`

- **変更内容**: `*.sh text eol=lf` を明示。併せて Windows ↔ WSL2 間で CRLF 混入を防ぐテキスト拡張子（`*.awk`, `*.py`, `*.ts`, `*.tsx`, `*.js`, `*.jsx`, `*.mjs`, `*.css`, `*.html`, `*.rs`, `*.toml`, `Cargo.lock`, `*.yml`, `*.yaml`, `*.json`, `*.md`, `*.txt`）の LF 固定と `*.bat text eol=crlf` を設定。`.ps1` は `scripts/tests/build-portable-zip.Tests.ps1` の `File encoding (#704)` が UTF-8 BOM を pin しているため、BOM 保持を確認する。
- **影響・波及先**: `scripts/tests/build-portable-zip.Tests.ps1`、`tests/scripts/test_*.sh`、`gui/scripts/mutation.mjs`、CI (`shellcheck`, `hook-test`, `installer-pester`)。
- **検証方法**: `git check-attr -a` + `git diff --check` + `tests/scripts/test_*.sh` + CI `installer-pester`。

#### W2: `scripts/wsl-gui-e2e.sh`

- **変更内容**: `VENV_BIN` の解決を「`$REPO_ROOT/.venv/bin/python3` 不在時、かつ `[[ -e "$REPO_ROOT/.git" ]]` を満たす場合に `env -u GIT_DIR -u GIT_WORK_TREE -u GIT_COMMON_DIR git -C "$REPO_ROOT" rev-parse --git-common-dir` で main repo を特定し、Allaganeye チェックアウト (`pyproject.toml` + `allaganeye/`) であることを確認した上で `$common_root/.venv/bin` へフォールバック」へ拡張（非 git ディレクトリ・bare repo・外部 `GIT_DIR` でも安全にフォールバック）。
- **影響・波及先**: `tests/scripts/test_wsl_gui_cleanup.sh`（`FAKE_REPO` 非 git 安全性確認 + worktree `.venv` 解決・`PATH` 上の `python3` 実解決・worktree ローカル `.venv` 優先・外部 `GIT_DIR` 耐性・親 git 誤解決防止テスト追加）、`tests/scripts/test_wsl_gui_docs_drift.py`、`docs/wsl-gui-test.md` (`W12`)、CI (`shellcheck`, `hook-test`)。
- **検証方法**: `shellcheck scripts/wsl-gui-e2e.sh` + `bash tests/scripts/test_wsl_gui_cleanup.sh` + worktree からの `bash scripts/wsl-gui-e2e.sh` 実測。

#### W3: `pwsh` 導入前提（D1 確定）

- **変更内容**: WSL2 開発前提に Linux 版 `pwsh` (PowerShell 7) を追加し、`scripts/check_feature_announcement.py` と `pytest tests/scripts/test_check_feature_announcement.py` が WSL2 上でそのまま green になる状態を標準化する。
- **影響・波及先**: `docs/developer-setup.md` (`W10`)、`docs/wsl-gui-test.md` (`W12`)、`tests/scripts/test_check_feature_announcement.py`。
- **検証方法**: `pwsh --version` + `pytest tests/scripts/test_check_feature_announcement.py` + `python3 scripts/check_feature_announcement.py`。

#### W5: `.github/workflows/ci.yml` (`python-windows-path-sandbox`)

- **変更内容**: WSL2 ローカルで skip される `win32` 専用テストのうち、`tests/test_export_cli.py::test_export_rejects_case_only_identity_collision` と `tests/test_minimap_command.py::test_minimap_rejects_case_only_identity_collision`（ffmpeg モック済み）を `python-windows-path-sandbox` へ追加。既存の pytest 行は `-k "not export_cli"` を持つため、同コマンドに混ぜるとファイル名 `test_export_cli.py` が deselected される。したがって `-k` を付けない別行 `pytest` として追加し、2 件が確実に実行されるようにする。
- **影響・波及先**: `tests/test_export_cli.py`、`tests/test_minimap_command.py`、`docs/gui-development.md` (`W11`)、`tests/scripts/test_wsl_gui_docs_drift.py`、CI (`python-windows-path-sandbox`)。
- **検証方法**: WSL2 で skip 理由付き collect 確認 + Windows CI の `-rs` ログで `passed` 確認。

#### W6: `scripts/wsl-gui-cleanup.sh`

- **変更内容**: ヘッダコメント・`--help` の `--workspace` 説明を「使い捨ての一時 clone 削除用（常設の WSL2 開発リポジトリには使わない）」へ整理（動作・安全ガードは不変）。
- **影響・波及先**: `tests/scripts/test_wsl_gui_cleanup.sh`、`tests/scripts/test_wsl_gui_docs_drift.py`、CI (`shellcheck`, `hook-test`)。
- **検証方法**: `shellcheck scripts/wsl-gui-cleanup.sh` + `bash tests/scripts/test_wsl_gui_cleanup.sh` + `pytest tests/scripts/test_wsl_gui_docs_drift.py`。

#### W7〜W14: Phase 2 ドキュメント・テンプレート群

- **`W7` (`docs/l2-workflow.md`)**: 単一ワークツリー前提を二拠点並列運用 SSoT 節へ改訂。§path 別自動チェック表・§実機検証 trigger 表に WSL2 / Windows CI / Windows 実機の境界を明記。波及ガード: `test_gui_eval_rule.py`、`check_declarations.py` (`bulk-threshold`, `line-refs`, `path-refs`)、`test_skill_reword_rule_refs.py`、`check_agent_migration_sweep.py`。
- **`W8` (`AGENTS.md`)**: 二拠点並列運用ポインタ、`pyright --pythonpath` 両 OS 対応、サンプル動画の Windows 側文脈明記。波及ガード: `test_gui_eval_rule.py`、`test_skill_record_verification.py`、`check_declarations.py`。
- **`W9` (`docs/declaration-catalog.md` + `tests/scripts/test_check_declarations.py`)**: `dual-env-workflow` 行追加と `EXPECTED_IDS` 同期。
- **`W10` (`docs/developer-setup.md`)**: WSL2 + Windows 両輪セットアップ（Python 3.11.18 `uv`、BtbN FFmpeg 8.1 `linux64`/`win64`、Node 24+、`pwsh`、`pyright` 両 OS、§7 配布ターゲット vs 開発環境分離、§9 Windows 側ビルド明記）。
- **`W11` (`docs/gui-development.md`)**: 前提条件表の WSL2 + Windows 化、Node 24+ 注記、`npm run tauri dev` の `.venv` activate 要件（`gui/src-tauri/src/lib.rs` `resolve_python_fallback` 波及）、ポート 1420 Linux 解放。波及ガード: `test_wsl_gui_docs_drift.py`（CI ジョブ表と件数表記）。
- **`W12` (`docs/wsl-gui-test.md`)**: Node 24+、別 clone 同期撤廃 + worktree `.venv` 解決、`wsl.exe` 補足化、`--workspace` 注意追記。波及ガード: `test_wsl_gui_docs_drift.py`（前提トークン・全オプション・安全契約トークン保持）、`test_gui_eval_rule.py`。
- **`W13` (`docs/testing-guide.md`, `docs/coding-conventions.md`, `docs/release-process.md`)**: 重いテスト/保全・Portable ZIP ビルドの Windows 側担当明記、mutation WSL2 一元化、`pyright` 両 OS 対応、WSL2 開発時の cp932/CRLF 退行注意。波及ガード: `check_declarations.py` (`required-checks`)。
- **`W14` (`.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.test.js`, `scripts/capture-readme-screens.mjs`)**: PR テンプレートの WSL2 / Windows 検証書き分け、テンプレート box 件数テスト同期（24/13 → 25/14）、スクショの Linux/Windows フォント差注記（`E:/videos/...` は維持）。波及ガード: `node --test .github/scripts/check-pr-checklist.test.js`、`test_check_screenshot_freshness.py`。

#### W15〜W16: Phase 3 スキル更新

- **`W15` (`.agents/skills/gui-eval/SKILL.md` + `eval/**`)**: WSL2 直接実行フローへ簡素化（同期撤廃・カレント repo・ローカル `command -v` 可否確認・`--workspace` 整理）。D3 確定に従い、`eval/requirements.md` / `scenario_*.md` を更新し fresh subagent で EPT（empirical-prompt-tuning）を実施して `eval/reports/` と PR 本文へ記録する。波及ガード: `test_gui_eval_rule.py`、`check_agent_migration_sweep.py`。
- **`W16` (`.agents/skills/{iterate-review,release,create-task,close-issue}/SKILL.md`)**: `pyright --pythonpath` 両 OS 対応、Windows + Git Bash / PowerShell 注記を補足化。波及ガード: `test_skill_record_verification.py`、`test_skill_reword_rule_refs.py`、`check_agent_migration_sweep.py`。

## 4. Track 2: Claude 廃止に伴う `.claude/` 棚卸し・削除・移設計画

### 4.1 `.claude/` 全 9 ファイルの棚卸しと仕分け

| ファイル | 役割 | 判定案 | 根拠・移設候補 |
| --- | --- | --- | --- |
| `.claude/template-version.json` | 旧テンプレート版メタ (v1.5.0) | **削除** | 参照ゼロの遺物 |
| `.claude/settings.json` | Claude Code 専用 hook 登録 | **削除** | Claude Code 以外では読まれない |
| `.claude/hooks/post-merge-reload.sh` | `CLAUDE_TOOL_INPUT` 依存の 10 行通知 | **削除** | Claude Code 専用、汎用価値なし |
| `.claude/hooks/session-start.sh` | `AGENTS.md` Iron Law 注入・`claude/` branch 検出 | **削除** | OpenCode / Codex / Zed は `AGENTS.md` を直接読むため不要 |
| `.claude/hooks/stop.sh` | Claude Code Stop 時の cleanup 呼び出し + `author *laude*` orphan 検出 | **削除** | Stop hook 自体は不要。呼び出し先の `scripts/cleanup-claude-branches.sh` は既に全ブランチ対応済みのため単独維持可能 |
| `.claude/hooks/preuse.py` | **残す価値あり**: ① `_PATH_SCOPE_MAP`（path↔scope multi-scope 検出）② bulk 操作閾値（3 件 / 60s）の SSoT | **移設 (`C1` (A) 確定)** | `_PATH_SCOPE_MAP` 検証だけを `scripts/check_scope.py` へ切り出し、bulk 閾値 SSoT は `AGENTS.md` へ一本化する |
| `.claude/agents/allaganeye-fable-consult.md` | **残す価値あり**: 俯瞰レビュー・相談ロール定義（設計方針 / UX / doc 整合 / AC 妥当性 vs Codex 技術レビューの棲み分け） | **移設 (`C2` (A) 確定)** | `model: fable` 等の Claude 固有部分を落とし、モデル非依存の俯瞰レビュー観点だけを `.agents/skills/`（または `docs/`）へ移設する |
| `.claude/agents/allaganeye-sonnet-worker.md` | 中難度ワーカー定義 | **削除 (`C2` (A) 確定)** | `AGENTS.md` §モデルルーティングの表と重複、個別ファイル維持の価値が薄い |
| `.claude/agents/allaganeye-haiku-worker.md` | 低難度ワーカー定義 | **削除 (`C2` (A) 確定)** | 同上 |

### 4.2 `.claude/` 廃止に伴う波及先（事前全量洗い出し）

単純に `.claude/` を消すと以下が red になるため、確定した方針（`C1`〜`C3`）に沿って一括で整合を取る:

| ID | 波及先ファイル | 波及内容 |
| --- | --- | --- |
| `CL1` | `scripts/check_declarations.py`, `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | `iron-law` (`session-start.sh`)、`bulk-threshold` (`preuse.py` → `AGENTS.md`)、`line-refs` / `path-refs` (`.claude/agents/*.md`, `_PATH_ALLOWLIST`)、`model-routing` (`.claude/agents/`)、`zed-hook-fallbacks`、`sweep-exclusions` の各行を更新（削除または移設先へ付け替え、`EXPECTED_IDS` 同期） |
| `CL2` | `.github/workflows/ci.yml` (`hook-test`), `tests/hooks/`, `docs/gui-development.md`, `docs/release-process.md` | `hook-test` は `tests/hooks/` に加えて **`tests/scripts/test_*.sh` (`test_wsl_gui_cleanup.sh` / `test_check_error_hint_drift.sh`) と `schemas/cleanup-output.schema.json` 検証** も担っている。`C3` (A) 確定どおり、ジョブ名 `hook-test` は required checks / ruleset 維持のため据え置き、中身から Claude hook テストを除去して shell test 中心へ整理する |
| `CL3` | `scripts/cleanup-worktrees.sh`, `scripts/cleanup-claude-branches.sh`, `scripts/format-cleanup-log.sh` | `cleanup-worktrees.sh` は `.claude/worktrees/` 固定走査のため削除（`tests/hooks/test_cleanup_worktrees.py` も整理）。`cleanup-claude-branches.sh` は既に `main`/`master`/`develop-*` 以外の全ブランチ掃除として有用なので維持 |
| `CL4` | `scripts/check_agent_migration_sweep.py`, `tests/scripts/test_check_agent_migration_sweep.py` | `_EXCLUDED_GLOBS` の `.claude/agents/**` 削除、`.claude/` 残存検出への拡張、`AGENTS.md` §用語 sweep および `docs/declaration-catalog.md` (`sweep-exclusions`) の同期 |
| `CL5` | `AGENTS.md`, `docs/l2-workflow.md`, `docs/issue-policy.md`, `.github/pull_request_template.md`, `.github/scripts/check-pr-checklist.js`, `.github/scripts/check-pr-checklist.test.js`, `.github/workflows/pr-checklist.yml`, `.agents/skills/review-pr/SKILL.md`, `.agents/skills/release/SKILL.md` | Claude Code / Fable / Sonnet / Haiku / `~/.claude/projects/.../memory/` / `Claude fallback notice` の記述整理。`C3` (A) 確定どおり、「Fable 俯瞰レビュー (#945)」の CI ゲート本体 (`check-pr-checklist.js` の `FABLE_LABEL_RE` / `validateFableRow` + `check-pr-checklist.test.js` + `pr-checklist.yml`)・PR テンプレート・`review-pr` (optional 俯瞰レビュー)・`release` (Step 0a-2) をモデル非依存の「俯瞰レビュー」へ改称・同期する |
| `CL6` | `.gitignore`, `.shellcheckignore`, `pyproject.toml`, `assets/js/site.js`, `docs/github-pages.md` | `.claude/` 関連の除外エントリ整理（`assets/js/site.js` / `docs/github-pages.md` の過去リンク用リダイレクト要否を確認） |

### 4.3 Track 2 の決定事項（`C1`〜`C3`、承認済み）

| # | 論点 | 検討した選択肢 | 確定内容 |
| --- | --- | --- | --- |
| **C1** | `.claude/hooks/preuse.py` の価値ある部分（`_PATH_SCOPE_MAP` 検証 + bulk 閾値）の残し方 | (A) `_PATH_SCOPE_MAP` 検証だけを `scripts/check_scope.py` へ切り出し、bulk 閾値 SSoT は `AGENTS.md` へ一本化 / (B) ロジックごと削除 / (C) git pre-commit hook 化 | **(A) 確定** |
| **C2** | `.claude/agents/allaganeye-fable-consult.md`（および `sonnet`/`haiku` worker）の扱い | (A) `sonnet`/`haiku` は削除、`fable-consult.md` のモデル非依存レビュー観点だけを `.agents/skills/`（または `docs/`）へ移設 / (B) 3 ファイルすべて削除して `AGENTS.md` / `review-pr` へ統合 | **(A) 確定** |
| **C3** | 「Fable 俯瞰レビュー (#945)」の改称と CI `hook-test` ジョブ名の扱い | (A) 「Fable 俯瞰レビュー」をモデル非依存の「俯瞰レビュー（別モデル / 独立セッション）」へ改称（`check-pr-checklist.js` + `check-pr-checklist.test.js` + `pr-checklist.yml` + PR テンプレート + `review-pr`/`release` 同時更新）。`hook-test` は required checks / ruleset 維持のためジョブ名据え置きで中身を shell test 中心へ整理 / (B) `hook-test` も `shell-test` へ改名し GitHub ruleset も同時更新 | **(A) 確定** |

## 5. Track 3: 変更収束ワークフロー（影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束）のルール・スキル化計画

### 5.1 要件の整理

1. 機能追加・リファクタだけでなく、**今後のバグ修正も含むすべてのコード変更の基本プロセス** とする。
2. 変更前に **影響範囲（コード・テスト・CI・ドキュメント・機械ガード）** を確認し、計画 / 変更文書に書き出してから着手する。
3. 実装・テスト中に別コード・別ファイルへの波及が判明したら、**その場で無記録に直さず文書に立ち戻って変更内容を記載してから** 修正・テストを行う。
4. 追加修正箇所も同じループ（影響確認 → 文書更新 → 修正・テスト）を回し、**他に修正が必要な箇所が無くなるまで収束** させる。
5. 波及による **スコープ拡大は受け入れる**（ただし無計画な「ついで直し」と明確に区別する）。
6. 外部で実績があり要件に合致するスキルがあれば優先採用する。

### 5.2 外部実績スキルの実測調査・比較（2026-12-16 GitHub 実測）

| 候補 | 実績 / License | 要件合致度 | 強み | ギャップ・導入コスト |
| --- | --- | --- | --- | --- |
| **`obra/superpowers`** (`systematic-debugging`, `writing-plans`, `executing-plans`, `test-driven-development`, `verification-before-completion`) | **339k+ stars / MIT** | **★★★ 高い** | **外部 CLI 依存ゼロ**（純粋な `SKILL.md` 群のみで OpenCode / Codex / Zed で即動作）。`systematic-debugging` がバグ修正 4 Phase（根本原因調査 → パターン分析 → 仮説検証 → 失敗テスト先行修正、3 回失敗で設計再考）を厳格に強制。既存の `docs/superpowers/plans/` 構造と完全整合 | `executing-plans` は計画不備を `Ruling:` で ledger に書いて前進する設計で、「波及発見 → 計画文書へ立ち戻って書き直してから実装 → 波及ゼロまで反復収束」の強制ループは薄いため、本 repo 側の薄いルール / スキルで補完が必要 |
| **`Fission-AI/OpenSpec`** (`openspec-propose`, `openspec-update-change`, `openspec-apply-change`, `openspec-verify-change`) | **77k+ stars / MIT** | **★★★ 極めて高い（文書立ち戻りループ）** | **`openspec-update-change`**（コード編集を禁止し、計画アーティファクト群だけを双方向で再整合させる専用スキル）が「文書に立ち戻る」要件に最も合致。`openspec-apply-change` が「仕様外の波及・設計問題が出たら停止して artifact 更新を提案」を強制。`openspec-verify-change` で Completeness / Correctness / Coherence を検証 | `@fission-ai/openspec` CLI（Node 22.20+）と `openspec/` ディレクトリの導入が全開発環境（WSL2 + Windows）に必要。既存 `docs/superpowers/` との二重構造整理が要る。バグ修正の根本原因調査 / TDD は別途 `systematic-debugging` 等の併用が必要 |
| **`github/spec-kit`** | **155k+ stars / MIT** | **★★☆ 中** | GitHub 公式の SDD ツールキット | greenfield・重量級で、日常のバグ修正や反復的な波及立ち戻りにはオーバーヘッドが大きい |
| **`mizchi/skills`** | 実績あり（EPT 等で参照済） | **★☆☆ 部分一致** | EPT・mutator 等は優秀 | `agentic-dev` はチーム運用向けで「文書立ち戻り＋収束」の汎用スキルは不在（ライセンス未設定のため vendoring 不可） |

### 5.3 既存ルールとの衝突解消（必須波及）

本ワークフローをプロジェクト標準にすると、以下の既存規約・スキルと正面から接続・再整合させる必要がある:

| ID | 対象ファイル | 必要な整合・変更内容 |
| --- | --- | --- |
| `CW1` | `AGENTS.md` §Iron Law 3 & `.agents/skills/scope-guard/SKILL.md` | 従来の「着手 issue の範囲外は原則拒否 / 別 issue 分離」と、新方針「波及によるスコープ拡大を受け入れる」の境界を明文化する。影響範囲外の無計画な「ついで直し」は引き続き禁止しつつ、影響範囲調査・テストで判明した直接の波及先で**計画文書に立ち戻って影響・テストを文書化してから**実施する修正は正当な拡大として受け入れる（`scope-guard` の「整合性維持のための同 PR 修正」を一般化） |
| `CW2` | `AGENTS.md` §バグ修正時の方針 & §プロセス規律 | バグ修正でも必ず「根本原因調査 → 影響範囲・類似箇所の確認 → 計画/変更文書化 → 再現テスト (RED→GREEN) → 波及立ち戻り → 収束」を通すことを基本ルール化 |
| `CW3` | 外部スキル採用 + 収束オーケストレーション (`.agents/skills/` + `~/.config/opencode/skills/`) | `S1` (A) 確定（2026-12-17 配置先更新）に従い、`obra/superpowers` コア 5 スキル（MIT・出典明記）は repo に同梱せずユーザー環境の `~/.config/opencode/skills/` へ配置し、本 repo には `.agents/skills/impact-converge/` を新設して「文書立ち戻り・波及ゼロ収束」ルールを発火点として接続する |
| `CW4` | `docs/l2-workflow.md`, `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | 新規約の SSoT 配置、規約・ガード導入の 3 点セット（① 発火点 ② 非実施時の 1 行記録 ③ red 実証テスト）を整備し、宣言カタログへ登録 |
| `CW5` | `.agents/skills/review-pr/SKILL.md`, `.agents/skills/iterate-review/SKILL.md` | 既存の収束ゲート（`R-P1` / `R-I11`）と新しい「計画文書立ち戻り・波及ゼロ収束」を接続し、レビュー指摘修正時も波及があれば計画文書へ書き戻してから修正する流れを統一 |

### 5.4 Track 3 の決定事項（`S1`〜`S2`、承認済み）

| # | 論点 | 検討した選択肢 | 確定内容 |
| --- | --- | --- | --- |
| **S1** | 採用する外部スキル基盤 | (A) `obra/superpowers`（MIT・CLI 不要: `systematic-debugging` / `writing-plans` / `executing-plans` / `test-driven-development` / `verification-before-completion`）+ 本 repo の薄い収束ルール/スキル補完 / (B) `Fission-AI/OpenSpec`（MIT・CLI 導入）+ `superpowers:systematic-debugging` 併用 / (C) `OpenSpec` の設計思想のみ純 Markdown スキル化 | **(A) 確定** |
| **S2** | 小規模変更（1 ファイル typo 等）への適用境界 | (A) コード変更・設定変更・バグ修正は常に計画文書化（最小 5 行の軽量変更メモ可）＋影響確認を必須、純粋な誤字修正のみ「影響なし」1 行確認で省略可 / (B) 例外なし | **(A) 確定** |

## 6. 対象外（今回変更しないもの・L5 着手時の予約項目）

### 6.1 今回変更しないもの（Windows 側で維持する前提）

- slow テスト群および台帳の Windows 既定パス（`E:/allaganeye-samples`, `E:/videos/gyawa_vatos`, `E:/royalstraightflesh/videos`, `tests/baselines/source-videos.sha256.json`, `scripts/v3-normalize-source-path.py`, `scripts/highlights_gt_sheets.py`, `scripts/regen_audio_refs.py`）
- エンドユーザー向けドキュメント（`README.md`, `docs/quickstart.md`, `docs/bug-report-guide.md`）の Windows 向け記述
- Windows 向けコード・テスト本体（`allaganeye/export/paths.py`, `allaganeye/export/pool.py`, `gui/src-tauri/src/process_util/`, `scripts/build-portable-zip.ps1` 等）

### 6.2 L5（OBS プラグイン開発を Windows で開始する時点）の予約項目

L5 (#1107) で新規ディレクトリ（例: `obs-plugin/`）を作成する PR で以下を同時対応する:

- `docs/issue-policy.md` §path↔scope 対応表 および `scripts/check_scope.py`（`C1` (A) 移設先）への新規トップレベルディレクトリ登録
- `.gitignore` / `pyproject.toml` (`[tool.pyright] exclude`) / `scripts/check_agent_migration_sweep.py` (`_SKIP_DIRS`) へのビルド成果物・外部 SDK 除外追加
- `.github/workflows/ci.yml` への L5 専用 Windows ジョブ追加（`paths` フィルタ付き）

## 7. PR 分割と検証ゲート（D4 (A) 確定）

| PR | 対象 Track / Phase | 内容 | 主な検証ゲート |
| --- | --- | --- | --- |
| **PR 1** | Track 1 Phase 1 (`W1`, `W2`, `W5`, `W6`) | `.gitattributes`、`wsl-gui-e2e.sh` worktree `.venv` 対応、`wsl-gui-cleanup.sh`、`ci.yml` `python-windows-path-sandbox` 補強、本計画書 | `shellcheck`, `test_wsl_gui_cleanup.sh`, `wsl-gui-e2e.sh`, Windows CI (`python-windows-path-sandbox`, `installer-pester`) |
| **PR 2** | Track 1 Phase 2–3 (`W3`, `W7`〜`W16`) | 二拠点並列開発の運用規約・開発 docs（`pwsh` 導入手順 `W3` 含む）・宣言カタログ・PR テンプレート・スキル更新 + `gui-eval` EPT (D3) | 全 doc / skill / declaration ガード + `markdownlint` + `gui-eval` EPT レポート |
| **PR 3** | Track 2 (`CL1`〜`CL6`、`C1`〜`C3` 確定内容) | `.claude/` 廃止、`scripts/check_scope.py` 切り出し、`bulk-threshold` SSoT の `AGENTS.md` 一本化、俯瞰レビュー観点のモデル非依存移設、`hook-test` 整理（ジョブ名据え置き）、PR テンプレート・`check-pr-checklist.js`・`review-pr`/`release` の非 Claude 化 | `pytest`, `check_declarations.py`, `check_agent_migration_sweep.py`, `check_doc_code_refs.py`, `check-pr-checklist.test.js`, CI 全ジョブ |
| **PR 4** | Track 3 (`CW1`〜`CW5`、`S1`〜`S2` 確定内容) | `obra/superpowers` コア 5 スキル採用 + 変更収束ワークフロー標準化（Iron Law 3 / `scope-guard` / バグ修正方針 / 収束ゲート接続 + 3 点セット pin テスト） | `pytest`, `check_declarations.py`, `test_skill_record_verification.py`, `check_agent_migration_sweep.py`, `markdownlint` + 必要に応じた EPT |

### 7.1 共通の自動チェック・機械ガード（WSL2 側）

```bash
# Python lint / format / typecheck / unit test
ruff check .
ruff format --check .
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python"
pytest

# Shell / Script / Skill ガード
bash tests/scripts/test_wsl_gui_cleanup.sh
pytest tests/scripts/test_wsl_gui_docs_drift.py
pytest tests/scripts/test_gui_eval_rule.py
pytest tests/scripts/test_skill_record_verification.py
pytest tests/scripts/test_skill_reword_rule_refs.py
pytest tests/scripts/test_check_declarations.py
pytest tests/scripts/test_check_feature_announcement.py

# 宣言・参照・用語 sweep・Markdown・ShellCheck
python3 scripts/check_declarations.py
python3 scripts/check_doc_code_refs.py
python3 scripts/check_agent_migration_sweep.py
python3 scripts/check_feature_announcement.py
bash scripts/check-markdownlint.sh
shellcheck scripts/wsl-gui-e2e.sh scripts/wsl-gui-cleanup.sh

# PR テンプレート検査のユニットテスト
node --test .github/scripts/check-pr-checklist.test.js

# worktree 上での GUI E2E 実測（W2 検証）
bash scripts/wsl-gui-e2e.sh --workflow
```

## 8. 波及・追加修正ログ（実施フェーズで随時更新）

実装・テスト中に新たに判明した波及先や追加修正は、コード修正の前にまず本表へ記録し、該当 Track の台帳へ追加してから着手する。

| 発見日 | 起点 | 発見した波及・追加修正内容 | 追加した台帳 ID / 処置 | 状態 |
| --- | --- | --- | --- | --- |
| 2026-12-16 | 事前実測 | WSL2 の `pytest` で `tests/scripts/test_check_feature_announcement.py` が `pwsh` 不在により exit 2 失敗することを確認 | `W3` / D1 (A) 確定 | `done` (PR 2) |
| 2026-12-16 | 事前実測 | `gui/src-tauri/src/lib.rs` の `resolve_python_fallback` が Linux で `python3` を PATH 解決するため、WSL2 での `npm run tauri dev` は `.venv` activate が必要 | `W11` (`docs/gui-development.md`) へ反映 | `done` (PR 2) |
| 2026-12-16 | 事前実測 | `tests/scripts/test_wsl_gui_cleanup.sh` の `FAKE_REPO` は `.git` を持たないため、`W2` の `git rev-parse --git-common-dir` 追加時に非 git 安全フォールバックが必要 | `W2` の仕様・検証条件へ組み込み | `done` (PR 1) |
| 2026-12-16 | 事前実測 | 二拠点運用の責務分担を複数 doc に書く場合、`docs/declaration-catalog.md` と `tests/scripts/test_check_declarations.py` の `EXPECTED_IDS` 更新が必要 | `W9` として台帳化 | `done` (PR 2) |
| 2026-12-16 | D5 反映 | Claude 廃止により `.claude/` を単純削除すると CI `hook-test`（`test_wsl_gui_cleanup.sh` / `test_check_error_hint_drift.sh` を兼任）、`check_declarations.py`（`iron-law` / `bulk-threshold` / `line-refs` / `path-refs`）、PR テンプレートの「Fable 俯瞰レビュー」チェックが破損する | Track 2 (`CL1`〜`CL6`, `C1`〜`C3`) として棚卸し・設計追加、旧 `W4` を統合 | `done` (PR 3) |
| 2026-12-16 | D6 反映 | 「波及によるスコープ拡大を受け入れる」新基本プロセスは既存の `AGENTS.md` §Iron Law 3 および `.agents/skills/scope-guard/SKILL.md` と衝突するため、無計画な「ついで直し」と計画立ち戻り経由の波及拡大を分離する改訂が必須 | Track 3 (`CW1`〜`CW5`, `S1`〜`S2`) として台帳化 | `done` (PR 4) |
| 2026-12-16 | `W5` 着手前確認 | `ci.yml` の `python-windows-path-sandbox` は `-k "not export_cli"` を持つため、同じ `pytest` 行に `tests/test_export_cli.py::...` を足すとファイル名マッチで deselected になる | `W5` 仕様を「`-k` なしの別 `pytest` 行で 2 nodeid を明示実行」へ更新 | `done` (PR 1) |
| 2026-12-16 | PR 1 検証中 | `.github/scripts/check-pr-checklist.test.js` が base (`194eafd`) 時点で `実テンプレートは 24 box 中 13 box のみが gate 対象` (`25 !== 24`) で既存失敗しており、かつ `#945` の `Fable` 行テストが多数 pin されている | `W14` (PR 2) で 25/14 同期、PR 3 (`CL5`) で `#945` 非 Claude 化 | `done` (PR 2 + PR 3) |
| 2026-12-16 | PR 1 独立レビュー | 軸 1 (4 件): ① `#945` ゲート実体は `check-pr-checklist.js`（＋ `review-pr`/`release` 連動）② `C3` 記号矛盾・未決表現残存 ③ `W3` の PR 1/PR 2 割当不一致 ④ `D-*` 誤記・`*.awk` 記載漏れ。軸 2 (3 件): ⑤ `resolve_venv_bin` の `GIT_DIR` / 非 git 親遡り / bare repo 耐性 ⑥ セクション 13 の `PATH` 実解決・worktree 優先・`GIT_DIR` 耐性テスト強化 ⑦ `.gitattributes` の `*.txt`/`*.html`/`*.jsx`/`Cargo.lock` 追加 | 計画書・Issue `#1236`・`scripts/wsl-gui-e2e.sh`・`tests/scripts/test_wsl_gui_cleanup.sh`・`.gitattributes` へ全 7 件を PR 1 内で反映 | `done` (PR 1) |
| 2026-12-16 | PR 1 CI (`shellcheck`) | `tests/scripts/test_wsl_gui_cleanup.sh` の `WT_MAIN_REAL` / `WT_LINKED_REAL` が `eval` 経由参照のため `SC2034` で fail。あわせてローカル WSL2 環境に `shellcheck` 未導入だったため事前検知できなかった | `tests/scripts/test_wsl_gui_cleanup.sh` に `# shellcheck disable=SC2034` 追加（PR 1 内で修正）、`W10` (`docs/developer-setup.md`) の WSL2 導入ツールへ `shellcheck` を追加 | `done` (PR 1 + PR 2) |
| 2026-12-17 | PR 2 (`W7`, `W14`) | `docs/release-process.md` §ブランチ戦略に「L2 以降は単一ワークツリー」の旧表現、`docs/l2-workflow.md` §Self-Test Report 規約に旧 box 件数 (22/12) が残存していた | `docs/release-process.md` を二拠点並列開発ポインタへ更新、`docs/l2-workflow.md` と `.github/scripts/check-pr-checklist.test.js` を実テンプレートの 25/14 box へ同期 | `done` (PR 2) |
| 2026-12-17 | PR 2 (`W15` EPT Iter 1–2) | `gui-eval/SKILL.md` の EPT で `env -u TMPDIR` の実行・回帰・cleanup 間の不整合、`ffprobe format_tags=encoder` が muxer (`Lavf...`) を返す事実誤り、`driverLog` の失敗時限定出力、X lock 確認範囲 (`:90`–`:120`)、`§報告` のクリーンアップ行欠落等を検出 | `.agents/skills/gui-eval/SKILL.md` へ全件反映し、EPT Iter 3 で再評価を実施 | `done` (PR 2) |
| 2026-12-17 | PR 2 独立レビュー | 軸 1 (F1〜F4): ① `docs/developer-setup.md` §1 で `### WSL2 追加ツール` が `ffmpeg` 確認節より前に割り込んでいた ② 計画書 §8 の完了ステータス未更新 ③ §9 Python `3.11.18` bump 表の 3 箇所漏れ ④ EPT レポート項目 4 の誇張。軸 2 (T1〜T4): ⑤ `gui-eval/SKILL.md` の `command -v` が非ログインシェルで `$HOME/.cargo/bin` を見落とし `tauri-driver` を誤検知 (P1) ⑥ `uv venv --python 3.11.18 .venv` に `--seed` 漏れで `pip` 不在になる (P1) ⑦ `developer-setup.md` §1 Python 確認が `uv` 直後に `command not found` ⑧ `pwsh` の `.deb` DL 先が cwd | 全 8 件（F1〜F4, T1〜T4）を PR 2 内で修正し、`PATH="$HOME/.cargo/bin:$PATH"` コマンド実測・全ガード再 pass を確認 | `done` (PR 2) |
| 2026-12-17 | PR 3 (`CL2`〜`CL6` 横断確認) | ① `tests/test_preuse_hook.py` が `tests/` 直下に残存しており CI `python` job (`pytest --ignore=tests/hooks/`) で `.claude/hooks/preuse.py` 不在エラーになる ② `check_agent_migration_sweep.py` へ `.claude/{hooks,agents,settings,worktrees,state}` 検出を拡張した波及で `docs/developer-setup.md`・`docs/design/phase0-tauri-reference.md`・`.agents/skills/close-issue/SKILL.md`・`scripts/format-cleanup-log.sh`・`_config.yml`・`docs/index.md` にも同期が必要 | `tests/test_preuse_hook.py` 削除、波及 6 ファイル同期、`docs/overview-review-guide.md` 移設・索引登録を PR 3 内で反映 | `done` (PR 3) |
| 2026-12-17 | PR 3 独立レビュー | 軸 1 (F1〜F4): ① `docs/issue-policy.md` 冒頭に `Claude Code (レビュー・相談専用)` 残存 ② `docs/l2-workflow.md` EPT §How to apply に `model: sonnet` 残存 ③ `docs/issue-policy.md` / `scripts/check_scope.py` に Track 3 (PR 4) 向け文言の前倒し ④ `AGENTS.md` / `docs/l2-workflow.md` / `check_agent_migration_sweep.py` の `doc / skill / hook` 残存。軸 2 (T1〜T4): ⑤ `scripts/check_scope.py` で git `core.quotepath` により非 ASCII ファイル名が誤分類 + `--base` 先頭 `-` ガード不足 (P1) ⑥ `check_bulk_threshold` が `re.search` のみで 2 箇所目 drift を見逃す (P2) ⑦ `check-pr-checklist.js` の無アンカー `/俯瞰レビュー/` が他行注記で重複誤検知 (P2) ⑧ `check_scope.py` の `./` 正規化と `--base` + 位置引数併用エラー化 (P3) | 全 8 件（F1〜F4, T1〜T4）を PR 3 内で修正し、非 ASCII・先頭 `-`・2 箇所目 drift・他行注記の回帰テスト追加および全ガード再 pass を確認 | `done` (PR 3) |
| 2026-12-17 | PR 4 着手前確認 | ① `check_agent_migration_sweep.py` の `_SLASH_SKILLS` は `.agents/skills/` と完全一致必須、かつ `_PLUGIN_OLD_TERMS` に `"systematic-debugging"` が残っている ② `obra/superpowers` v7.1.0 (`522986d`) の `executing-plans` は未導入スキル配下の相対スクリプト (`../subagent-driven-development/scripts/...` 等) や `superpowers:` prefix・`Ruling:` 方式を含み、`writing-plans` の `tests/path/test.py` は `check_path_refs` に衝突する ③ PR 3 で保留した `scripts/check_scope.py` / `docs/issue-policy.md` の Track 3 文言同期が必要 ④ `impact-converge` と既存スキル群の 3 点セット (G1-1) pin テストを `test_skill_record_verification.py` へ組み込む必要 | `CW1`〜`CW5` に上記 4 波及を組み込み、MIT `LICENSE` + 出典付き本 repo 適合版として 5 スキル + `impact-converge` を導入する | `done` (PR 4) |
| 2026-12-17 | PR 4 テスト実行 | ① `tests/scripts/test_check_agent_migration_sweep.py` の URL 打ち切り E2E テスト 3 件が旧語例として `systematic-debugging` を使っていた ② `tests/scripts/test_skill_record_verification.py` の要求 ID 形式は 1 文字プレフィクス (`R-[A-Z]\d+`) で、`R-ICn` は 2 文字のため未検出だった | ① 3 テストのサンプル旧語を `_PLUGIN_OLD_TERMS` 残存語 (`requesting-code-review`) へ更新 ② `impact-converge` の要求 ID を `R-W1`〜`R-W4` へ統一（`AGENTS.md` / `docs/l2-workflow.md` / `impact-converge/SKILL.md` / pin test 同時同期） | `done` (PR 4) |
| 2026-12-17 | PR 4 独立レビュー | 軸 1 (F1〜F4): ① `docs/l2-workflow.md` §ワークツリー図と §タスクフローの旧表記残存 ② `.github/pull_request_template.md` §Iron Law 3 と `計画・波及収束:` 例示行の未追従 ③ `test-driven-development/writing-good-tests.md` のテキスト照合テスト禁止記述と本 repo G1-1 pin テスト方針の注記不足 ④ `review-pr` Step 7 の `(a)/(b)/(c)` 残存と `declaration-catalog.md` `change-convergence-workflow` 複製 spot の `docs/issue-policy.md` 漏れ。軸 2 (T1〜T3): ⑤ `test_change_convergence_workflow_ssot_and_entries_pinned` の赤実証が恒真＋全文一致マスキング (P1) ⑥ `test_check_agent_migration_sweep.py` の `_URL_RE` negative テスト 4 件が `systematic-debugging` 残置で silent no-op 化 (P2) ⑦ `executing-plans/SKILL.md` の保護ブランチ停止条件に `develop-*` 明示不足 (P3) | 全 7 件（F1〜F4, T1〜T3）を PR 4 内で修正し、節切り出し型 pin テスト＋非恒真赤実証・`_URL_RE` negative 回復・全ガード再 pass を確認 | `done` (PR 4) |
| 2026-12-17 | PR 4 CI (`python` / `test_ascii_guard.py`) | `tests/scripts/test_skill_record_verification.py` の文字列リテラルに en-dash (`U+2013`、`Phase 1–2`) が混入し Windows cp932 禁止文字ガードで 1 件 fail | `AGENTS.md` §バグ修正時の方針 と `tests/scripts/test_skill_record_verification.py` の `Phase 1–2` を ASCII ハイフン `Phase 1-2` へ統一し、`pytest tests/test_ascii_guard.py` の pass を実測確認 | `done` (PR 4) |
| 2026-12-17 | PR 4 ユーザー指示 | 外部スキル（`obra/superpowers` 5 スキル）はリポジトリ（`.agents/skills/`）に登録せず、OpenCode のユーザー環境スキルディレクトリ `~/.config/opencode/skills/` に配置する方針へ変更 | 5 スキルを `~/.config/opencode/skills/` へ移設し `.agents/skills/` から削除。`AGENTS.md`・`docs/l2-workflow.md`・`docs/developer-setup.md`・`impact-converge/SKILL.md`・`scripts/check_agent_migration_sweep.py`・`tests/scripts/test_{check_agent_migration_sweep,skill_record_verification}.py` を同期 | `done` (PR 4) |
