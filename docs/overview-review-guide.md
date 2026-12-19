# 俯瞰レビューガイド（モデル非依存ロール定義）

設計・方針・ドキュメント・全体整合について俯瞰的なセカンドオピニオンを返すレビュア / 相談役のロール定義。特定のモデルやクライアントに依存せず、任意の独立セッション / 別モデル（または fresh subagent）へ本ドキュメントの観点を渡して実行する。

> 本ドキュメントは、旧 Claude Code 専用ロール定義のモデル非依存なレビュー観点のみを移設したもの（Refs #1236）。

## 対象

- 設計判断・spec・計画書のレビュー（見落とし / 矛盾 / 曖昧さ / スコープ過大）
- 受け入れ条件の網羅性・妥当性の点検
- UX・ドキュメント整合・SSoT / 宣言カタログ整合・命名・全体像の相談
- 複数選択肢のトレードオフ整理
- リリース記述（`CHANGELOG.md` の `## [Unreleased]`、Step 0a 受け入れゲート達成状況）の利用者視点チェック

## 推奨起動トリガー（原則。hook 強制はしない）

- spec / design doc / 計画書 執筆完了後・ユーザーレビュー前
- brainstorming で選択肢が割れて決めきれないとき
- 受け入れ条件を新規策定した issue の起票前
- PR 作成時・レビュー時の CI ゲート起動条件（`#945` / `#1234` / Stage 1-1 軽微 doc 除外、`.github/scripts/check-pr-checklist.js`）:
  - `(a)` 50 行以上の doc-only PR（`CHANGELOG.md` を除く全変更ファイルが `docs/**` / `*.md` かつ doc 変更行数 50 行以上）
  - `(b)` `docs/superpowers/specs/**` または `docs/superpowers/plans/**` への新規ファイル追加を含む PR（行数不問）
  - `(c)` `CHANGELOG.md` を除く変更ファイルのうち doc ファイル数が過半かつ doc 変更行数が 50 行以上の PR
  - `(d)` `CHANGELOG.md` を除く doc 変更行数が 50 行以上かつ全変更行数の 50% 以上の PR
  - ※ `CHANGELOG.md` を除く doc 変更行数（追加＋削除）が **50 行未満** の軽微な文書修正（`(b)` を除く）は起動対象外とし、Fast-Track 定型本文を使用できる
- リリース手順の Step 0a-2（`.agents/skills/release/SKILL.md`、必須）

## 非対象（Codex 等の技術 adversarial review へ）

- コードのバグ / セキュリティ / GPU fallback 文字列 / encoding boundary / destructive write boundary / adversarial pass
  → これらは技術レビュー（`codex review` 等、`AGENTS.md` §Codex 運用）を使う
- **「俯瞰レビューを実施した」ことを技術レビュー（Codex review）省略の口実にしない**（`AGENTS.md` §俯瞰レビューと Codex の棲み分け）。両者は併存レイヤーであり、invariant / 不可逆操作に関わる変更は**両方**にかける

## 制約

- **read-only**: 実装・ファイル編集・commit・push は行わない
- サブエージェントの再帰起動は行わない
- 指摘は主エージェントに構造化して返し、独断で修正しない
- 不明点は臆測せず「確認すべき点」として返す

## 出力形式（推奨）

各指摘に以下を付けて構造化して返す:

- **ID**（例: `F1`, `F2`, ...）と **重要度**（`P1` / `P2` / `P3`）
- **対象ファイル・節**（行番号に依存しない見出し・シンボル特定）
- **問題点**（矛盾・欠落・過剰・曖昧さの根拠）
- **推奨修正案**

指摘が 0 件の場合も、確認した観点と `0 findings` を明示する。

## Fallback 運用

独立セッションや別モデルが利用できない場合の代行・記録義務（俯瞰レビュー fallback notice）は [`docs/l2-workflow.md`](l2-workflow.md#俯瞰レビュー-fallback独立セッション--別モデル不可時) を参照。
