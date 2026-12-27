# 変更計画: clip.allaganeye.cc 同ドメイン配布 ZIP ストリーミングプロキシ（Pages Functions）

## 目的

`clip.allaganeye.cc` の配布 ZIP ダウンロードを、GitHub Releases への直接リンクから、ZIP 実体を GitHub Releases のみに置いたまま同ドメイン `https://clip.allaganeye.cc/downloads/allaganeye-v<version>-windows.zip`（および将来のチェックサム公開向けに先行許可した `.zip.sha256`）からストリーミング配信する構成に変更する。

## 構成確認結果

- 配信基盤は Cloudflare Pages（プロジェクト名 `allaganeye-docs`、カスタムドメイン `clip.allaganeye.cc`）。
- デプロイ方式は GitHub Actions（`.github/workflows/pages.yml`）の Direct Upload（リポジトリルートを cwd として `wrangler@4.176.1 pages deploy _site` を実行）。
- そのため Cloudflare Worker ではなく、リポジトリ直下の Pages Functions（`functions/downloads/[[path]].js`）を採用する。Wrangler が cwd 直下の `functions/` を自動検出してバンドル・デプロイし、`_routes.json` も自動生成する。

## 影響確認（5 領域）

1. **コード / 呼び出し元 / 同種箇所**: `functions/downloads/[[path]].js` を新設する（`export async function onRequest(context)` のみ export）。
2. **テスト**: 依存ゼロの `node:test` + `node:assert/strict` による `tests/functions-downloads.test.mjs` を追加する。Vitest（`gui/vite.config.ts`）は `gui/src/**/*.{test,spec}.{ts,tsx}` のみ、pytest（`pyproject.toml`）は `*.py` のみ対象のため誤収集されない。
3. **CI / ビルド / 設定**: `.github/workflows/ci.yml` に `pages-functions` job（`node --check` + `node --test`）を追加する。Jekyll が `functions/` を静的ファイルとして `_site` にコピーしないよう `_config.yml` の `exclude` と `assets/js/site.js` の `EXCLUDED_SITE_PREFIXES` を同期する。
4. **ドキュメント / ヘルプ**: `README.md`、`docs/quickstart.md` の主ダウンロードリンクを新 URL へ更新し、GitHub Releases をミラー・確認先として残す。`docs/cloudflare-pages.md` に Pages Functions の運用・設定・動作確認手順を追記する。`docs/versioning.md`・`docs/issue-policy.md`・`.agents/skills/release/SKILL.md`・`.github/workflows/release-build.yml` の記述を同期する。
5. **機械ガード**: `scripts/check_scope.py`（`^functions/` → `l2-docs`）および `tests/scripts/test_check_scope.py` を更新する。`scripts/check_version_consistency.py` に `README.md` と `docs/quickstart.md` のダウンロード URL / ファイル名のバージョン検査を追加し、`docs/versioning.md` および `tests/scripts/test_check_version_consistency.py` を更新する。

## 変更台帳

| ID | 対象ファイル | 変更内容 | 検証方法 | 状態 |
| --- | --- | --- | --- | --- |
| P-1 | `docs/superpowers/plans/2026-12-27-clip-downloads-proxy.md` | 本変更計画メモを作成 | `bash scripts/check-markdownlint.sh` | `done` |
| P-2 | `tests/functions-downloads.test.mjs` | Pages Functions の単体テスト（RED→GREEN）を作成 | `node --test tests/functions-downloads.test.mjs` | `done` |
| P-3 | `functions/downloads/[[path]].js` | 許可リスト付きストリーミング中継プロキシを実装 | `node --check` / `node --test` / `wrangler pages functions build` | `done` |
| P-4 | `_config.yml`, `assets/js/site.js` | `functions` を Jekyll 除外対象へ追加しリダイレクト除外リストと同期 | `check_declarations.py` / `node --check assets/js/site.js` / `yaml.safe_load` | `done` |
| P-5 | `scripts/check_scope.py`, `docs/issue-policy.md`, `tests/scripts/test_check_scope.py` | `^functions/` → `l2-docs` を追加 | `pytest tests/scripts/test_check_scope.py` / `check_scope.py` | `done` |
| P-6 | `.github/workflows/ci.yml` | `pages-functions` job（`node --check` と `node --test`）を追加 | `yaml.safe_load` / `check_declarations.py` | `done` |
| P-7 | `README.md`, `docs/quickstart.md`, `docs/cloudflare-pages.md` | ダウンロード主リンク更新・運用ガイド追記 | `check-markdownlint.sh` / `check_doc_code_refs.py` | `done` |
| P-8 | `scripts/check_version_consistency.py`, `docs/versioning.md`, `tests/scripts/test_check_version_consistency.py` | 新 URL とファイル名のバージョン整合検査を追加 | `check_version_consistency.py` / `pytest tests/scripts/test_check_version_consistency.py` | `done` |
| P-9 | `.agents/skills/release/SKILL.md`, `.github/workflows/release-build.yml` | バージョン保持ファイル数のコメント・案内を更新（6 → 8 ファイル） | 横断 `git grep` / `check-markdownlint.sh` / `yaml.safe_load` | `done` |
| P-10 | `docs/gui-development.md` | §`CI 構成` を 18 ジョブへ更新し `pages-functions` 行を追加 | `pytest tests/scripts/test_wsl_gui_docs_drift.py` | `done` |
| P-11 | `docs/cloudflare-pages.md`, `docs/versioning.md`, `.agents/skills/release/SKILL.md`, `docs/declaration-catalog.md`, `scripts/check_declarations.py`, `docs/l2-workflow.md` | 俯瞰レビュー F1〜F6 の直接波及を反映 | `check_declarations.py` / `check-markdownlint.sh` / `check_doc_code_refs.py` | `done` |
| P-12 | `scripts/check_version_consistency.py`, `tests/scripts/test_check_version_consistency.py` | tier 2 adversarial-review 指摘（URL 末尾境界・空抽出防止・コメント更新）と `.zipx` 回帰テストを追加 | `pytest tests/scripts/test_check_version_consistency.py` / `pyright@1.1.414` | `done` |

## 波及ログ

| # | 発見時点 | 内容 | 区分 | 対応 | 状態 |
| --- | --- | --- | --- | --- | --- |
| R-1 | 事前確認 | `docs/versioning.md` の表と `scripts/check_version_consistency.py` の `VERSION_LOCATIONS` は `test_versioning_doc_lists_exactly_the_guarded_locations` で厳密突合される | `直接の波及` | P-8 で両方とテストを同時更新する | `done` |
| R-2 | 事前確認 | `.agents/skills/release/SKILL.md` と `.github/workflows/release-build.yml` に「6 ファイル」記載がある | `直接の波及` | P-9 で 8 ファイルへ更新する | `done` |
| R-3 | 事前確認 | 新規 top-level dir `functions/` は `scripts/check_scope.py` と `docs/issue-policy.md` に未登録のため unknown scope path になる | `直接の波及` | P-5 で `^functions/` → `l2-docs` を追加する | `done` |
| R-4 | 事前確認 | `_config.yml` の `exclude` に `functions` を追加すると `assets/js/site.js` の `EXCLUDED_SITE_PREFIXES` とも同期が必要（`declaration-catalog.md` `pages-site`） | `直接の波及` | P-4 で両方を同期する | `done` |
| R-5 | 全 `pytest` | `tests/scripts/test_wsl_gui_docs_drift.py::test_gui_development_ci_job_table_matches_ci_yml` が `docs/gui-development.md` §`CI 構成` の `pages-functions` 未記載（17 → 18 ジョブ）を検出 | `直接の波及` | P-10 で `docs/gui-development.md` を更新する | `done` |
| R-6 | 俯瞰レビュー (#945) | F1〜F6 指摘（`.zip.sha256` 未添付注記、リリース直後の 404 窓注記、`README.md` / `docs/quickstart.md` の部分更新注意、`pages-site` 台帳と `_KNOWN_ROOTS` の同期、`docs/l2-workflow.md` の `pages-functions` 行、`curl` 例と文体統一、テストコメント更新）。F4 の `gui/vite.config.ts` コメント（`他 5 ファイル`）は GUI 変更を誘発するため本 PR 対象外（残 1 件） | `直接の波及` | P-11・P-12 で反映し、対象外 1 件を PR 本文へ記録する | `done` |
| R-7 | tier 2 adversarial-review | `scripts/check_version_consistency.py` の `_DOWNLOAD_URL_VERSION_RE` に末尾境界 `(?![A-Za-z0-9_-])` が無く、`.zipx` 等で `_DOWNLOAD_FILENAME_VERSION_RE` が空配列になり得る | `直接の波及` | P-12 で末尾境界と空抽出時の `VersionProbeError` および回帰テストを追加する | `done` |

## 検証結果

- `node --check 'functions/downloads/[[path]].js'`: exit 0
- `node --test tests/functions-downloads.test.mjs`: 10 pass / 0 fail（RED 確認後に GREEN）
- `npx --yes wrangler@4.176.1 pages functions build --outdir .../scratch/pages-fn-check`: Compiled Worker successfully（exit 0）
- `node --check assets/js/site.js`: OK
- YAML 構文確認（`.github/workflows/ci.yml`, `.github/workflows/release-build.yml`, `_config.yml`）: OK
- `scripts/check_version_consistency.py`: exit 0（全 9 箇所が `0.4.1` で一致）
- `scripts/check_version_consistency.py --list-paths`: exit 0（8 ファイル出力）
- `scripts/check_declarations.py` / `check_doc_code_refs.py` / `check_agent_migration_sweep.py` / `check_root_dotfiles.py` / `check_changelog_style.py` / `check_screenshot_freshness.py`: すべて exit 0
- `ruff check . && ruff format --check .`: exit 0（456 files already formatted）
- `npx --yes pyright@1.1.414 --pythonpath <venv python>`: 0 errors, 0 warnings, 0 informations（exit 0）
- 全 `pytest`（`pwsh` 依存 2 件除外）: 初回 3280 passed / 1 failed（`test_wsl_gui_docs_drift.py`）。P-10・P-12 修正後、関連 7 ファイル（`test_wsl_gui_docs_drift.py` 含む）で 380 passed, 8 skipped（exit 0）
- `scripts/check_scope.py --allow-multi-scope <対象パス>`: exit 0（unknown path 0 件）
- `bash scripts/check-markdownlint.sh`: exit 0（238 file(s), 0 error(s)）
- 横断 grep（`releases/latest|allaganeye-\*-windows\.zip|6 ファイル`）: 未更新の残存 0 件（残ったヒットは Release バッジ・ミラー案内・`_layouts/default.html` の Releases ナビリンク・汎用展開手順・テスト fixture・無関係な文字列のみ）。`gui/vite.config.ts` の「他 5 ファイル」コメントは GUI 変更を誘発するため本 PR 対象外。
- 俯瞰レビュー (#945): fresh research subagent (`flash`) で finding 7 件（F1〜F7）→ 6 件消化・残 1 件（`gui/vite.config.ts` コメント、対象外）。
- Codex adversarial-review (tier 2 fallback): `codex` CLI 未導入のため主エージェントが直接レビューし、finding 1 件（`_DOWNLOAD_URL_VERSION_RE` の末尾境界不足）を検出・修正（残 0 件）。
- 環境制約で未実行: `pwsh` 未導入のため `scripts/check_feature_announcement.py` と該当 2 テスト（CI `feature-announcement` / `python` job で検証）。`gui/node_modules` 不在のため `cd gui && npm test` は未実行（`gui/` 未変更）。
