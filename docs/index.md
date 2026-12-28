# ドキュメント

Allagan Eye の公開ドキュメント索引です。リポジトリ内の Markdown をそのまま Jekyll で HTML 化しているため、ここに載っていない設計資料も [GitHub の docs ディレクトリ](https://github.com/Idios/kobutachan-allaganeye/tree/main/docs) から辿れます。

> [!TIP]
> はじめて使う方は [Quick Start Guide](quickstart.md) から読んでください。分割結果が期待と異なる場合は [パラメータ調整ガイド](tuning-guide.md) を参照してください。

## はじめに

- [Quick Start Guide](quickstart.md) — Portable ZIP の展開、GUI / D&D の使い方、SmartScreen 警告への対処
- [OBS プラグイン導入ガイド](obs-plugin-guide.md) — OBS Studio 33 以降向けプラグインの導入・使い方・アンインストール
- [パラメータ調整ガイド](tuning-guide.md) — 試合分割がうまくいかないときの調整
- [バグ報告ガイド](bug-report-guide.md) — Issue の書き方、動画添付時のプライバシー配慮
- [Developer Setup Guide](developer-setup.md) — ソースから CLI / GUI を起動する

## CLI とデータ仕様

- [CLI コマンド仕様](cli-spec.md) — `allaganeye` サブコマンドとオプション
- [出力仕様マトリクス](output-spec.md) — オプション組み合わせごとの出力
- [metadata.json 仕様](metadata-spec.md) — 検知結果・イベント・ハイライトのデータ契約
- [システムアーキテクチャ](system-architecture.md) — CLI / GUI / installer の構成と起動経路
- [Tauri コマンド一覧](tauri-commands.md) — GUI と Rust バックエンドの境界
- [axum 動画配信サーバ](axum-video-server.md) — GUI 内プレビュー用の HTTP 配信

## 設計

- [システム設計概要](design-overview.md) — L1〜L8 のレイヤ構成とロードマップ
- [動画処理設計](video-processing.md) — デコード、GPU アクセラレーション、分割
- [スコアバー検出設計](scorebar-detection-design.md) — FL 試合判定の信号処理
- [検出マップ](detection-map.md) — 検出サブシステムの現状マップ
- [GUI デザイン仕様](design/README.md) — Aetheric Observatory の画面・色・タイポ
- [UI アーキテクチャ](ui-architecture.md) — 画面と phase の状態機械
- [UI 操作仕様](ui-interaction-spec.md) — 部品ごとの操作と状態遷移

## 開発

- [GUI 開発ガイド](gui-development.md) — Tauri / React / Vite の開発手順
- [WSL GUI E2E テスト](wsl-gui-test.md) — WSL2 + Xvfb + WebDriver のヘッドレス GUI テストとクリーンアップ
- [OBS プラグイン自動 E2E テスト](obs-e2e-test.md) — Portable OBS 33.0.3 を使った Tier 3 自動 E2E（G12）
- [テスト実行ガイド](testing-guide.md) — cargo nextest / node --test / vitest / mutation testing
- [コーディング規約](coding-conventions.md) — 命名、テスト配置、ドキュメント SSoT
- [L2 ワークフロー](l2-workflow.md) — issue / PR / レビューの運用
- [俯瞰レビューガイド](overview-review-guide.md) — 設計・方針・ドキュメント整合のモデル非依存レビュー観点
- [Issue ポリシー](issue-policy.md) — issue prefix とラベル
- [リリース戦略・手順](release-process.md) — バージョンマトリクスと release 手順
- [バージョニング](versioning.md) — バージョン保持箇所と更新手順
- [リファクタリングパターン](refactor-pattern.md) — Phase 分割の基準
- [a11y ポリシー](a11y-policy.md) — キーボード操作とスクリーンリーダー対応
- [宣言カタログ](declaration-catalog.md) — 同一事実の SSoT と複製 spot の台帳

## 品質・運用

- [L1 品質基準](l1-quality-criteria.md) — 検知精度の受け入れ基準
- [L2 E2E チェックリスト](l2-e2e-checklist.md) — GUI のリリース前確認
- [ベンチマーク](benchmarks.md) — 処理時間の実測
- [参照動画](reference-videos.md) — 検証に使う録画の一覧
- [allaganeye-guard 連携](guard-integration.md) — 外部動画のセキュリティ検査
- [マークダウン lint ガイド](markdownlint-guide.md) — よくある違反と修正
- [プロセスツリー孤児監査](process-tree-orphan-audit.md) — 子プロセス残留の調査
- [v0.3.0 ベースライン監査](v030-baseline-audit.md) — v0.3.0 時点の記録
- [このサイトの運用](cloudflare-pages.md) — Cloudflare Pages のビルドとデプロイ

## アーカイブ・監査記録

- [L1 検出再設計（アーカイブ）](archive/l1-detection-redesign.md)
- [設計 spec 索引（履歴）と公開 doc の対応](spec-index.md) — dated spec がどの公開 doc に引き継がれたかの台帳
- [2026-04-19 PR 監査](audits/2026-04-19-pr-audit.md)
- [2026-06-10 全体監査](audits/2026-06-10-full-audit.md)
- [2026-05-16 v0.2.1 監査ログ](audit-logs/2026-05-16-v0.2.1-audit.log)
- [ナレッジベース](knowledge/README.md)
- [変更履歴（CHANGELOG）](https://github.com/Idios/kobutachan-allaganeye/blob/main/CHANGELOG.md)
- [CI セキュリティ監査](https://github.com/Idios/kobutachan-allaganeye/blob/main/docs/ci-security-audit.md) — Liquid 構文を含むためサイトでは HTML 化せず GitHub で参照
- [開発セッションの設計史料](https://github.com/Idios/kobutachan-allaganeye/tree/main/docs/superpowers) — dated plan / spec はサイト対象外
