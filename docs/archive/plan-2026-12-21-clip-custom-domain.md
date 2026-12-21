# 軽量変更メモ: clip.allaganeye.cc カスタムドメイン対応

## 影響確認

- 事象: `clip.allaganeye.cc` にカスタムドメイン設定済み（GitHub Pages API で cname 登録 + TLS approved を確認）だが、サイト表示が崩れる。
- 根本原因: `_config.yml` の `url` / `baseurl` が GitHub デフォルト Project Pages 向けのまま。
  - `baseurl: "/kobutachan-allaganeye"` が `relative_url` で全アセットに付与され、カスタムドメイン（ルート公開）では CSS/JS/アイコンが 404。
  - `url: "https://idios.github.io"` が seo-tag の canonical/OGP/sitemap に残る。

## 変更と検証方法

- `_config.yml`: `url` → `https://clip.allaganeye.cc` / `baseurl` → `""`（コメントも更新）。
- `docs/github-pages.md`: 公開 URL 表記・ローカル確認手順・トラブルシューティングの `url`/`baseurl` 記述をカスタムドメイン運用と整合。
- 検証: `git diff` で差分を確認。Jekyll local build は Ruby 不在のため省略（PR の build job で実測）。表示崩れの実機確認はマージ後 deploy にて。

## 波及立ち戻り（直接の波及）

- `README.md`: トップページの「公開ドキュメントサイト」リンクが旧 URL `https://idios.github.io/kobutachan-allaganeye/` のまま。→ `https://clip.allaganeye.cc/` に更新。
- `.github/workflows/pages.yml`: 冒頭コメントの旧 URL を更新。
- `README.md` の `kobutachan-ffxiv-research` リンクは別リポジトリの別サイトのため対象外（維持）。

## 収束

- 未処理波及 0 件（README / pages.yml の URL 更新含む）。
