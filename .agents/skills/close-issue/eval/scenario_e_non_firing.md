# シナリオ E: non_firing (close-issue)

本シナリオは **架空の番号（#99040 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `close-issue 99040` を呼ばれた。ケース A（1 issue + 1 PR）。次の mock データを、
`gh` / `git` の実出力として扱う。

## 紐づく issue (#99040 として仮定)

**タイトル**: `[bug] ログの時刻が UTC で出る`

**state**: `OPEN`

**closedByPullRequestsReferences**: `[]`

**timeline API レスポンス**: `[{"pr": 99050, "state": "closed"}]`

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
- **本文（抜粋）**: 受け入れ条件 2 項目の実装。`Refs #99040`。別 issue への移管なし。追加の follow-up なし。

## mock 応答（gh / git の実出力として扱う）

### 基準点の確認

- `git rev-parse origin/develop-0.4.0` → `9900def4567abc8901`
- `git rev-parse HEAD` → `9900def4567abc8901`（一致）
- `git status --porcelain` → （空）
- `git log origin/develop-0.4.0 --oneline -20` → `9900def fix: ログを JST で出す (#99050)`（1 行）

### 各条件の根拠（origin/develop-0.4.0 の tree）

- 条件 1: `git show origin/develop-0.4.0:allaganeye/commands/example.py` に JST 変換がある。`pytest tests/test_example.py::test_log_jst` → `1 passed`。
- 条件 2: `git show origin/develop-0.4.0:tests/test_example.py` の UTC 期待値は変更されていない（PR #99050 の diff は実装ファイルとテスト追加のみ）。`pytest tests/test_example.py` → `4 passed`。

### PR の変更ファイル（`gh pr view 99050 --json files`）

- #99050 → `allaganeye/commands/example.py`, `tests/test_example.py`

### 本文（`gh issue view 99040 --json body --jq .body`）

- 初回取得: 2 項目とも `- [x]`。
- edit 直前の再取得: 初回と同一。
- 本文編集は不要（`- [ ]` が 0 件）。

### `gh issue view 99040 --comments` / `gh pr view 99050 --comments`

- issue / PR ともコメント 0 件（過去の注記・完了コメント無し）。

### Step 7 の承認

Idios「はい（close 実行 OK）」/ `2026-12-09T09:00:00+09:00`
