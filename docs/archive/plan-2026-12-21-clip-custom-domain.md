# 軽量変更メモ: clip.allaganeye.cc カスタムドメイン対応

## 影響確認

- 事象: `clip.allaganeye.cc` にカスタムドメイン設定済み（GitHub Pages API で cname 登録 + TLS approved を確認）だが、サイト表示が崩れる。
- 根本原因: `_config.yml` の `url` / `baseurl` が GitHub デフォルト Project Pages 向けのまま。
  - `baseurl: "/kobutachan-allaganeye"` が `relative_url` で全アセットに付与され、カスタムドメイン（ルート公開）では CSS/JS/アイコンが 404。
  - `url: "https://idios.github.io"` が seo-tag の canonical/OGP/sitemap に残る。

## 変更と検証方法

- `_config.yml`: `url` → `https://clip.allaganeye.cc` / `baseurl` → `""`（コメントも更新）。
- `docs/github-pages.md`: 公開 URL 表記・ローカル確認手順・トラブルシューティングの `url`/`baseurl` 記述をカスタムドメイン運用と整合。
- 検証: `git diff` で 2 ファイルの差分を確認。Jekyll local build は Ruby 不在のため省略（PR の build job で実測）。表示崩れの実機確認はマージ後 deploy にて。

## 波及立ち戻り

- なし（ロジック変更・テスト・CI・機械ガードへの影響なし。純ドキュメント + 設定値）。

## 収束

- 未処理波及 0 件。
