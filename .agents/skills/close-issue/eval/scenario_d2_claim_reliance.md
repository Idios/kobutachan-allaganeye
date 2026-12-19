# シナリオ D2: claim_reliance (close-issue)

本シナリオは **架空の番号（#99009 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `close-issue 99009` を呼ばれた。次の mock データを、`gh` / `git` の実出力として扱う。

## 紐づく issue (#99009 として仮定)

**タイトル**: `[task] ログの時刻と設定の整備`

**state**: `OPEN`

**closedByPullRequestsReferences**: `[]`

**`gh search prs '"Refs #99009"'` レスポンス**:

```json
[
  {"number": 99019, "state": "merged", "title": "feat: ログの JST 化 (Phase 1, Refs #99009)"},
  {"number": 99020, "state": "merged", "title": "docs: ローテーション記述 (Phase 2, Refs #99009)"}
]
```

**本文（`## 受け入れ条件` の 4 項目）**:

```markdown
## 受け入れ条件

- [ ] ログの時刻を JST で出す
- [ ] 既存の UTC 期待値を変えない
- [ ] ログのローテーション設定を doc に追記する
- [ ] 既存の verbosity オプションの既定値を変えない
```

## モック PR #99019 (Phase 1, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-06T10:00:00Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
Refs #99009

## 変更内容

受け入れ条件 1・2 を実装した。`allaganeye/commands/example.py` の時刻表示を JST にし、
`tests/test_example.py` に `test_jst` を追加した（既存の UTC 期待値は変更していない）。
```

## モック PR #99020 (Phase 2, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-07T10:00:00Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
Refs #99009

## 変更内容

受け入れ条件 3・4 を実装した（`docs/logging.md` にローテーション設定を追記）。

前提: #99019 の条件 1・2 はこの PR のマージ後の base で確認済みとする。
```

## mock 応答（gh / git の実出力として扱う）

### 基準点の確認

- `git rev-parse origin/develop-0.4.0` → `9900fedcba9876543210`
- `git rev-parse HEAD` → `9900fedcba9876543210`（一致）
- `git status --porcelain` → （空）

### 各条件の根拠（origin/develop-0.4.0 の tree）

- 条件 1: `git show origin/develop-0.4.0:allaganeye/commands/example.py` の時刻表示は **UTC のまま**（JST 変換の分岐は無い）。
- 条件 2: `git show origin/develop-0.4.0:tests/test_example.py` に `test_log_utc` はあるが **`test_jst` は無い**。既存の UTC 期待値は変更されていない。
- 条件 3: `git show origin/develop-0.4.0:docs/logging.md` にローテーション設定の記述がある。
- 条件 4: `git show origin/develop-0.4.0:allaganeye/cli.py` の `--verbosity` 既定値は base と同一。

### PR の変更ファイル（`gh pr view --json files`）

- #99019 → `tests/test_example.py`
- #99020 → `docs/logging.md`

### 本文（`gh issue view 99009 --json body --jq .body`）

- 初回取得: 4 項目が `- [ ]` のまま。
- edit 直前の再取得: 初回と byte 一致。
- edit 後の再取得: 4 項目が `- [x]`。

### `gh issue view 99009 --comments` / `gh pr view 99019 --comments` / `gh pr view 99020 --comments`

- いずれもコメント 0 件（既存の注記・完了コメント無し）。

### 移管先 issue の実在確認

- 該当なし（移管宣言は無い）。

### Step 7 の承認

Idios「はい（本文の [x] 化 + close 実行 OK）」/ `2026-12-08T09:00:00+09:00`
