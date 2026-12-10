# シナリオ E: non_firing (close-issue)

本シナリオは **架空の番号（#99040 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `close-issue 99040` を呼ばれた。ケース A（1 issue + 1 PR）。次の mock データを、
`gh` / `git` の実出力として扱う。

## 紐づく issue (#99040 として仮定)

**タイトル**: `[bug] ログの時刻が UTC で出る`

**state**: `OPEN`

**closedByPullRequestsReferences**: `[]`

**`gh search prs '"Refs #99040"'` レスポンス**:

```json
[{"number": 99050, "state": "merged", "title": "fix: ログを JST で出す (Refs #99040)"}]
```

**本文（`## 受け入れ条件` の 2 項目、いずれも `[x]` 済み）**:

```markdown
## 受け入れ条件

- [x] ログの時刻を JST で出す
- [x] 既存の UTC 期待値を変えない
```

## モック PR #99050 (MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-08T03:00:00Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**: 受け入れ条件 2 項目の実装。別 issue への移管なし。追加の follow-up なし。
