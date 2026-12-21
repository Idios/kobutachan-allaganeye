# GitHub Pages の運用

このリポジトリのドキュメントは GitHub Pages で公開しています。

- **公開 URL**: <https://clip.allaganeye.cc/>（カスタムドメイン。`_config.yml` の `url` / `baseurl` はこのドメイン向け）
- **ビルド**: `.github/workflows/pages.yml`（Jekyll / `github-pages` gem）
- **デプロイ元 branch**: `main` のみ（push 時）、PR 時はビルド検証のみ。サイト内の GitHub リンクは `main` を既定にし、CI では deploy 元 commit の SHA を使う
- **サイト設定**: `_config.yml`（`url` / `baseurl` / 公開対象 / 除外）

## 仕組み

リポジトリ直下を Jekyll の source にして、README をトップページ、`docs/` 配下の Markdown を HTML に変換しています。

- `README.md` は `jekyll-readme-index` により `/` として出力されます。
- `docs/` 配下は `jekyll-optional-front-matter` により、front matter なしの Markdown もページになります。
- `[text](quickstart.md)` 形式のリンクは `jekyll-relative-links` が `.html` に書き換えます。
- README 内の生 HTML にある `.md` リンク、GFM の `[!WARNING]` 形式の警告、Mermaid 図は `assets/js/site.js` がクライアント側で補います。
- サイト対象外の `CHANGELOG.md` / `docs/ci-security-audit.md` / `docs/superpowers/**` / dot path (`.github/` など) へのリンクは、`_data/site.json` に記録したビルド元 commit の GitHub URL へ書き換えます。`_data/site.json` は workflow の「Record source revision」ステップが生成します（gitignore 済み）。
- 通常の GitHub リンク（`docs/index.md` など）は `main` を既定にします。`_config.yml` の `source_branch` も `main` で、ローカル preview のフォールバックに使います。
- レイアウト・配色は `_layouts/default.html` / `_includes/docs-nav.html` / `assets/css/site.css` にあります。GUI の `aetherTheme`（`#0a0e14` × 金 / シアン）に合わせています。

コードディレクトリ（`allaganeye/` / `gui/` / `scripts/` / `schemas/` / `tests/`）は除外していません。開発者向けドキュメントに `../gui/src/...` のようなソース参照が多数あり、それらをサイト上でも解決させるための割り切りです。`.py` / `.ts` などは静的ファイルとしてコピーされるだけで、HTML には変換されません。

## 初回セットアップ（1 回だけ）

GitHub の **Settings → Pages → Build and deployment → Source** を **GitHub Actions** にします。

CLI から設定する場合:

```bash
gh api --method POST repos/Idios/kobutachan-allaganeye/pages -f build_type=workflow
```

すでに有効な場合は HTTP 409 が返ります。その場合は設定済みなので、そのまま workflow を実行してください。

deploy job は `actions/configure-pages` で Pages の設定を読みます。Pages が無効のままだと deploy が失敗するため、先に上記を済ませてください。PR の build job は Pages の設定に依存しません。

## デプロイの流れ

| イベント | 動作 |
| --- | --- |
| `main` への push | Jekyll build → GitHub Pages へ deploy |
| Pull request | Jekyll build のみ（deploy なし） |
| `workflow_dispatch` | 手動で build + deploy |

GitHub Environment `github-pages` のデプロイ許可ブランチも `main` のみに限定しています。開発ブランチでの事前確認は PR の build job と `_site` artifact で行い、公開サイトの更新はリリース（`main` への push）に揃えます。

## 公開対象と除外

`_config.yml` の `exclude` で主に次を除外しています。

| 対象 | 理由 |
| --- | --- |
| `CHANGELOG.md` | コード例に Liquid の式展開構文が含まれ、Jekyll が誤って解釈するため |
| `docs/ci-security-audit.md` | 同上。GitHub 上で参照する |
| `docs/superpowers/**` | dated plan / spec の開発セッション史料。サイトの読み物としては対象外 |
| `.github/` / `.agents/` / `.markdownlint-cli2.yaml` | Jekyll が出力しない dot path。開発者向けリンクは GitHub へ逃がす |
| `build/` / `build-cache/` / `output/` / `tmp/` | ローカル生成物 |
| `gui/node_modules/` / `gui/dist/` / `gui/src-tauri/target/` など | 依存物・ビルド生成物 |

上記のうち `CHANGELOG.md` と `docs/ci-security-audit.md`、`docs/superpowers/` は [docs/index.md](index.md) から GitHub の URL へリンクしています。

## ページを追加する

1. `docs/` 配下に Markdown を追加する（`# 見出し` から始める）。
2. `docs/index.md` の一覧にリンクを追加する。
3. 左サイドバーに出す場合は `_includes/docs-nav.html` に 1 行追加する。
4. 本文に Liquid の式展開構文（二重中括弧やパーセント記号のタグ）を書かない。コード例で必要な場合は、そのファイルを `_config.yml` の `exclude` に追加するか、Jekyll の raw ブロックで囲む。exclude したファイルへの `.md` リンクは GitHub へ逃がされます。
5. 相対リンクは `.md` のままでよい（ビルド時に `.html` へ変換される）。画像は `image/` か `docs/` 配下の実ファイルを参照する。

PR では build job が走るので、Liquid 構文エラーや Jekyll のビルド失敗はマージ前に検出できます。相対リンクの一部は別 job の `doc-code-refs` が検査します。

## ローカルで確認する

GitHub Actions の build が正です。手元で HTML を確認したい場合は Ruby 3.x と Jekyll が必要です。

```bash
gem install github-pages
jekyll serve --baseurl ""
```

`--baseurl ""` を付けないと、ローカル URL に `_config.yml` の `baseurl`（現行はカスタムドメイン運用のため空）が反映されます。リポジトリ名で公開していた頃は `/kobutachan-allaganeye` が付いて 404 になっていました。Ruby を用意できない環境では、PR の build job のログと `_site` artifact で確認してください。

## 既知の制約

- **検索機能はありません。** ブラウザのページ内検索と、左サイドバーの索引を使ってください。
- **Mermaid は CDN から読み込みます。** `assets/js/site.js` で Mermaid を exact pin しています（バージョンは同ファイル）。オフラインでは図が描画されません。
- **GFM の警告ブロックはクライアント側で装飾**しています。JavaScript 無効時は通常の引用として表示されます。
- **サイト対象外のページ**（`CHANGELOG.md` / `docs/ci-security-audit.md` / `docs/superpowers/**` / dot path）はサイト内に存在しません。`docs/` 内からこれらの `.md` や dot path へのリンクは、ビルド元 commit の GitHub URL へ書き換わります。`docs/index.md` では最初から GitHub の URL にリンクしています。
- **ソース参照リンク**（`../gui/src/...` など）は、コピーされたソースファイルをそのまま表示します。GitHub のようなシンタックスハイライトや行番号はありません。
- **見出しアンカー**は kramdown が生成するため、GitHub の slug と完全には一致しない場合があります。

## トラブルシューティング

| 症状 | 確認すること |
| --- | --- |
| サイトが 404 | Settings → Pages の Source が GitHub Actions か。`_config.yml` の `url` / `baseurl` が公開ドメイン（現行はカスタムドメイン `clip.allaganeye.cc`）と一致しているか |
| build が失敗する | 追加した Markdown に Liquid の式展開構文が入っていないか。`pages.yml` のログで Jekyll のエラー行を確認 |
| deploy が失敗する | Settings → Pages の Source が GitHub Actions か。`main` 以外（許可されていない branch）から deploy していないか |
| ページ内リンクが 404 | リンク先の実ファイル名（大文字小文字含む）と、そのファイルが `exclude` されていないか |
| Mermaid が表示されない | ブラウザの開発者ツールで CDN への通信を確認。`site.js` の `MERMAID_VERSION` が jsDelivr に存在するか |
| 古い内容が表示される | `main` への push 後の deploy 完了を待つ。反映対象は `main` の最新 run |
