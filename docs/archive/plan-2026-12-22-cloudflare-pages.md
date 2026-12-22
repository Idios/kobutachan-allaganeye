# 軽量変更メモ: ドキュメントサイトの Cloudflare Pages 移行

## 影響確認

- 背景: GitHub Pages を Cloudflare プロキシ配下で使うと証明書の自動更新が失敗するため、配信先を Cloudflare Pages の Direct Upload に移す。
- 影響: `.github/workflows/pages.yml`、`_config.yml` のコメント、`docs/cloudflare-pages.md`（旧 `docs/github-pages.md`）、`docs/github-pages.md`（案内 stub）、`_includes/docs-nav.html`、`docs/index.md`、`docs/declaration-catalog.md`、`.gitignore` のコメント。
- 公開 URL `https://clip.allaganeye.cc/`、`_config.yml` の `url` / `baseurl`、サイト本文・レイアウトは変更しない。GitHub のドメイン検証 TXT は残す。
- 手動作業: Cloudflare API トークン（Account / Cloudflare Pages / Edit）と Account ID の GitHub Secrets 登録、Cloudflare Pages の Custom domains への `clip.allaganeye.cc` 追加、GitHub Pages の Unpublish site。プロジェクト `allaganeye-docs` は workflow が無ければ自動作成する。Secrets 登録は `main` への push 前に完了する。

## 変更と検証方法

- workflow: build job は従来どおり Jekyll で `_site` を作り artifact として保存する。deploy job は `main` 参照時だけ `cloudflare/wrangler-action@v4`（Wrangler 4.176.1 を exact pin）で `wrangler pages deploy` を実行する。
- docs: Cloudflare Pages の初回セットアップ、Direct Upload、`.html` → 拡張子なし URL の 308、`404.html`、Web Analytics の注入条件、既存 URL の案内 stub を記載する。
- 検証: YAML 構文、markdownlint、`scripts/check_declarations.py`、`tests/scripts/test_check_declarations.py`、`scripts/check_doc_code_refs.py` を実行する。Jekyll build は Ruby 不在のため PR の build job で実測する。Cloudflare Pages の実配信と `clip.allaganeye.cc` の切替は Secrets 登録・Custom domains 追加後に実測する。

## 波及立ち戻り（直接の波及）

- `docs/declaration-catalog.md`: `pages-site` の SSoT を `docs/cloudflare-pages.md` に更新し、公開先の説明を Cloudflare Pages に合わせる。
- `docs/index.md` と `_includes/docs-nav.html`: Cloudflare Pages 運用ページへのリンクに更新する。
- `_config.yml` と `.gitignore`: GitHub Pages 前提のコメントをドキュメントサイト / Jekyll の表現に更新する。
- `docs/github-pages.md`: 旧 URL の参照用に移行案内の stub を残す（`sitemap: false`）。
- 過去の計画文書 `docs/archive/plan-2026-12-21-clip-custom-domain.md` は当時の記録として更新しない。

## CI 失敗の修正 (2026-12-22)

- マージ後の Deploy Cloudflare Pages が失敗。`cloudflare/wrangler-action@v4` の `preCommands` が複数行の shell 構文を 1 行ずつ別実行するため、`if ... fi` が構文エラーになっていた。
- 修正: プロジェクト一覧確認と不在時の `wrangler pages project create` を通常の GitHub Actions step に分離し、`preCommands` を削除する。
- 検証: workflow の YAML 構文と `check_scope.py` を確認し、`main` への push 後に Actions の deploy 成功と `https://allaganeye-docs.pages.dev/` を確認する。

## 収束

- 未処理波及 0 件（上記の直接波及をすべて反映済み）。
