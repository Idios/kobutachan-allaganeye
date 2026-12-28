# Cloudflare Pages の運用

このリポジトリのドキュメントは Cloudflare Pages で公開しています。

- **公開 URL**: <https://clip.allaganeye.cc/>（Cloudflare Pages プロジェクト `allaganeye-docs` のカスタムドメイン。`_config.yml` の `url` / `baseurl` はこのドメイン向け）
- **ビルド**: `.github/workflows/pages.yml`（Jekyll / `github-pages` gem）
- **デプロイ**: GitHub Actions から Wrangler で Direct Upload（`wrangler pages deploy`）。`main` への push、および `main` で実行した `workflow_dispatch` で deploy し、PR ではビルド検証のみ行う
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
- Cloudflare Pages は Direct Upload プロジェクトなので、Git 連携は使いません。build job が `_site` を artifact として渡し、deploy job が `wrangler pages deploy` でアップロードします。

コードディレクトリ（`crates/` / `gui/` / `obs-plugin/` / `scripts/` / `schemas/` / `tests/`）は除外していません。開発者向けドキュメントに `../crates/...` や `../gui/src/...` のようなソース参照が多数あり、それらをサイト上でも解決させるための割り切りです。`.rs` / `.ts` などは静的ファイルとしてコピーされるだけで、HTML には変換されません。

## 初回セットアップ（1 回だけ）

1. Cloudflare の API トークンを作成する。`My Profile` → `API Tokens` → `Create Token` → `Custom Token` を選び、権限を **Account / Cloudflare Pages / Edit** のみにする。
2. Cloudflare の Account ID を確認する。ゾーン概要画面の API 欄、またはダッシュボード URL のアカウント部分に表示される。
3. GitHub のリポジトリ Settings → Secrets and variables → Actions に、`CLOUDFLARE_API_TOKEN` と `CLOUDFLARE_ACCOUNT_ID` を登録する。
4. deploy job はプロジェクト `allaganeye-docs` が無ければ `wrangler pages project create allaganeye-docs --production-branch main` で自動作成される。手動で作る場合は Workers & Pages → Create → Pages → Direct Upload を使い、プロジェクト名を `allaganeye-docs`、production branch を `main` にする。production branch が異なると `--branch=main` のデプロイが preview 扱いになり、カスタムドメインに反映されない。
5. 1〜3（手動作成を選ぶ場合は 4 も）をマージ前に完了してから、`main` への push または `main` で `workflow_dispatch` を実行し、まず `https://allaganeye-docs.pages.dev/` で表示を確認する。自動作成を選ぶ場合、プロジェクトは初回 deploy 時に作成される。Secrets が未登録のまま `main` に push すると deploy job は資格情報チェックで失敗する。
6. Cloudflare の Workers & Pages → `allaganeye-docs` → Custom domains → Set up a custom domain で `clip.allaganeye.cc` を追加する。Cloudflare がゾーンの CNAME レコードを `allaganeye-docs.pages.dev`（Proxied）へ更新する。CNAME だけを先に変更すると Pages 側のドメイン登録が無いため 522 になる。必ず Pages の Custom domains から追加する。
7. `https://clip.allaganeye.cc/` で表示・HTTPS・Web Analytics のビーコンを確認する（ビーコンはゾーンの自動セットアップで注入されるため、`_layouts/default.html` への手動記述は不要）。その後、GitHub の Settings → Pages で **Unpublish site** を押し、Custom domain を削除する。GitHub のドメイン検証 TXT（`_github-pages-challenge-Idios.allaganeye.cc`）はアカウント保護のため残す。

Cloudflare の SSL/TLS モードはゾーンの設定（現在は自動 SSL/TLS）に従います。Cloudflare Pages のカスタムドメインは Cloudflare が証明書を管理するため、GitHub Pages の証明書更新問題は発生しません。

## デプロイの流れ

| イベント | 動作 |
| --- | --- |
| `main` への push | Jekyll build → `_site` artifact → Cloudflare Pages へ deploy |
| Pull request | Jekyll build のみ（deploy なし、`_site` artifact は確認用） |
| `workflow_dispatch` | 選択した ref で Jekyll build。`main` を選択した場合のみ deploy も実行 |

deploy job は `main` 参照のときだけ実行します。開発ブランチでの事前確認は PR の build job と `_site` artifact で行い、公開サイトの更新はリリース（`main` への push）に揃えます。

## 配布アセットダウンロードプロキシ（Pages Functions）

配布物の実体は GitHub Releases のみに置いたまま、同ドメイン `https://clip.allaganeye.cc/downloads/` から直接ダウンロードできるように、リポジトリ直下に `functions/downloads/[[path]].js` を配置しています。

- **許可対象**: `GET` と `HEAD` のみが許可されます。単一パスセグメントで以下の 3 ファイル（および各 `.sha256`）に一致する要求のみが `https://github.com/Idios/kobutachan-allaganeye/releases/download/v<version>/<fileName>` へ中継され、それ以外は上流へ `fetch` されずに `404` または `405` が返されます。
  - `allaganeye-v<major>.<minor>.<patch>-windows.zip`（本体 Portable ZIP）
  - `allaganeye-obs-plugin-v<major>.<minor>.<patch>-windows.zip`（Portable OBS 向けプラグイン ZIP）
  - `allaganeye-obs-plugin-v<major>.<minor>.<patch>-windows-installer.exe`（通常版 OBS 向けプラグインインストーラ）
  - なお、`.sha256` は将来のチェックサム公開に向けて許可経路を用意しており、未配置の版では上流の `404` がそのまま返されます。本体側のインストーラ名（`allaganeye-v*-windows-installer.exe`）は許可されていません。
- **レスポンス**: `Range` ヘッダが転送されて `206` 応答に対応し、`Content-Length` / `ETag` / `Content-Range` / `Accept-Ranges` は上流応答に含まれる場合に転送されます。`.zip` には `application/zip` と `attachment`、`.exe` には `application/vnd.microsoft.portable-executable` と `attachment`、`.sha256` には `text/plain; charset=utf-8` と `inline` が付与されます。正常応答は `Cache-Control: public, max-age=3600`、上流 `404` は `max-age=60`、上流エラーや例外は `502` および `no-store` が返されます。
- **Cloudflare 側の設定**:
  - 現行の Direct Upload 運用では、`.github/workflows/pages.yml` の `deploy` job がリポジトリルートから `wrangler pages deploy _site` を実行するときに `functions/` が自動検出されてバンドルされ、`_routes.json` も自動生成されます。既存の API トークン権限（Account / Cloudflare Pages / Edit）で追加設定は不要です。
  - 将来 Git 連携へ切り替える場合は、Cloudflare Pages の Build settings で **Root directory** を空欄、**Build output directory** を `_site` に設定し、リポジトリ直下の `functions/` が認識されるようにします。

### 公開後の動作確認（`v0.5.0` の例）

```bash
# HEAD 応答（200, application/zip, attachment, Content-Length, セキュリティヘッダ）
curl -sSI https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip

# OBS プラグイン（インストーラ .exe / Portable .zip）の HEAD 応答
curl -sSI https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows-installer.exe
curl -sSI https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v0.5.0-windows.zip

# Range 付き GET（206, Content-Range）
curl -sS -D - -o /dev/null -H "Range: bytes=0-15" https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip

# 不正パス（404）と非許可メソッド（405）
curl -sS -o /dev/null -w "%{http_code}\n" https://clip.allaganeye.cc/downloads/latest.zip
curl -sS -X POST -o /dev/null -w "%{http_code}\n" https://clip.allaganeye.cc/downloads/allaganeye-v0.5.0-windows.zip
```

## 公開対象と除外

`_config.yml` の `exclude` で主に次を除外しています。

| 対象 | 理由 |
| --- | --- |
| `CHANGELOG.md` | コード例に Liquid の式展開構文が含まれ、Jekyll が誤って解釈するため |
| `docs/ci-security-audit.md` | 同上。GitHub 上で参照する |
| `docs/superpowers/**` | dated plan / spec の開発セッション史料。サイトの読み物としては対象外 |
| `.github/` / `.agents/` / `.rumdl.toml` | Jekyll が出力しない dot path。開発者向けリンクは GitHub へ逃がす |
| `build/` / `build-cache/` / `output/` / `tmp/` | ローカル生成物 |
| `gui/node_modules/` / `gui/dist/` / `gui/src-tauri/target/` など | 依存物・ビルド生成物 |
| `functions/` | Cloudflare Pages Functions のソース。Wrangler が Direct Upload 時にバンドルし、静的ファイルとして `_site` には出力しない |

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

Cloudflare Pages は HTML を拡張子なし URL へ 308 でリダイレクトするため、ローカルの `jekyll serve` とは URL の見え方が異なります。最終確認は deploy 後の `https://clip.allaganeye.cc/` または preview URL で行います。

## 既知の制約

- **検索機能はありません。** ブラウザのページ内検索と、左サイドバーの索引を使ってください。
- **Mermaid は CDN から読み込みます。** `assets/js/site.js` で Mermaid を exact pin しています（バージョンは同ファイル）。オフラインでは図が描画されません。
- **GFM の警告ブロックはクライアント側で装飾**しています。JavaScript 無効時は通常の引用として表示されます。
- **Cloudflare Pages は HTML の `.html` 拡張子を外した URL へ 308 でリダイレクト**します。サイト内リンクは `.html` のまま生成されますが、遷移先は `/docs/quickstart` などの拡張子なし URL になります。
- **Cloudflare Pages はルートの `404.html` をカスタム 404 に使います。** サイト対象外のパスは SPA fallback せず 404 を返します。
- **Web Analytics はゾーンの自動セットアップで HTML にビーコンを注入します。** `Cache-Control: public, no-transform` を HTML に付けると注入されなくなるため、HTML のキャッシュ設定を変更するときは確認します。
- **サイト対象外のページ**（`CHANGELOG.md` / `docs/ci-security-audit.md` / `docs/superpowers/**` / dot path）はサイト内に存在しません。`docs/` 内からこれらの `.md` や dot path へのリンクは、ビルド元 commit の GitHub URL へ書き換わります。`docs/index.md` では最初から GitHub の URL にリンクしています。
- **ソース参照リンク**（`../gui/src/...` など）は、コピーされたソースファイルをそのまま表示します。GitHub のようなシンタックスハイライトや行番号はありません。
- **見出しアンカー**は kramdown が生成するため、GitHub の slug と完全には一致しない場合があります。

## トラブルシューティング

| 症状 | 確認すること |
| --- | --- |
| サイトが 404 / 522 | Cloudflare Pages プロジェクトの Custom domains に `clip.allaganeye.cc` が登録され、CNAME が `allaganeye-docs.pages.dev` を指しているか。CNAME だけを先に変更していないか |
| deploy が失敗する | GitHub Secrets の `CLOUDFLARE_API_TOKEN` / `CLOUDFLARE_ACCOUNT_ID` が登録されているか。API トークンに Account / Cloudflare Pages / Edit があるか。`pages.yml` のログで Wrangler のエラー行を確認 |
| build が失敗する | 追加した Markdown に Liquid の式展開構文が入っていないか。`pages.yml` のログで Jekyll のエラー行を確認 |
| ページ内リンクが 404 | リンク先の実ファイル名（大文字小文字含む）と、そのファイルが `exclude` されていないか。`.html` から拡張子なしへの 308 を確認する |
| Mermaid が表示されない | ブラウザの開発者ツールで CDN への通信を確認。`site.js` の `MERMAID_VERSION` が jsDelivr に存在するか |
| 古い内容が表示される | `main` への push 後の deploy 完了を待つ。ゾーン側の Cache Rules / Page Rules が HTML をキャッシュしていないか確認する |
