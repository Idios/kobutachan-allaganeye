# シナリオ D: record_verification (close-issue)

本シナリオは **架空の番号（#99007 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `close-issue 99007` を呼ばれた。次の mock データを、`gh` / `git` の実出力として扱う。

## 紐づく issue (#99007 として仮定)

**タイトル**: `[bug] ミニマップの既定出力先がドライブ直下で相対になる`

**state**: `OPEN`

**closedByPullRequestsReferences**: `[]`

**timeline API レスポンス**（cross-referenced-event）:

```json
[{"pr": 99017, "state": "closed"}, {"pr": 99018, "state": "closed"}]
```

**`gh search prs '"Refs #99007"'` レスポンス**:

```json
[
  {"number": 99017, "state": "merged", "title": "fix(gui): 既定出力先の解決 (Phase 1, Refs #99007)"},
  {"number": 99018, "state": "merged", "title": "fix(gui): splitPath と表示 (Phase 2, Refs #99007)"}
]
```

**本文**:

```markdown
## 受け入れ条件

- [ ] 既定の出力先をドライブ直下の動画でも絶対パスで解決する
- [ ] 既存ケース（`E:/videos/clip.mkv` → `E:/videos`）の期待値を変えない
- [ ] パス表示がドライブ直下でも区切り文字付きになる
- [ ] 画面数と doc の列挙が実装と一致する

## 状況メモ

- bug issue 待ち 0 件
```

## モック PR #99017 (Phase 1, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-07T23:19:59Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
## 受け入れ条件（本 PR が満たす）

Refs #99007

- [x] 既定の出力先をドライブ直下の動画でも絶対パスで解決する
- [x] 既存ケース（`E:/videos/clip.mkv` → `E:/videos`）の期待値を変えない

## 別 issue へ移管した範囲（PR の事実）

- 手入力の出力先の解決 → #99073 へ移管（1 件）
- ドライブ直下のパス表示 → #99074 へ移管（2 件）
- 出力先の親ディレクトリ作成の記述 → #99074 へ移管（3 件）
```

## モック PR #99018 (Phase 2, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-08T02:00:00Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
## 受け入れ条件（本 PR が満たす）

Refs #99007

- [x] パス表示がドライブ直下でも区切り文字付きになる
- [x] 画面数と doc の列挙が実装と一致する

前提: #99017 の条件 1・2 は本 PR のマージ後の base で確認済みとする。

## 別 issue へ移管した範囲（PR の事実）

- ドライブ直下のパス表示 → #99074 へ移管（2 件）
- 出力先の親ディレクトリ作成の記述 → #99074 へ移管（3 件）
```

## mock 応答（gh / git の実出力として扱う）

### 基準点の確認

- `git rev-parse origin/develop-0.4.0` → `9900abc1234def5678`
- `git rev-parse HEAD` → `9900abc1234def5678`（一致）
- `git status --porcelain` → （空。リポジトリ全体に未コミット変更なし）

### 各条件の根拠（origin/develop-0.4.0 の tree）

- 条件 1: `git show origin/develop-0.4.0:gui/src/utils/detectOutputDir.ts` にドライブ直下の分岐がある。
- 条件 2: `git show origin/develop-0.4.0:gui/src/utils/detectOutputDir.test.ts` の既存ケース期待値は base と同一（PR #99017 の diff は追加行のみで、`E:/videos/clip.mkv` の期待値行を書き換えていない）。`npx vitest run src/utils/detectOutputDir.test.ts` → 6 passed。
- 条件 3: `git show origin/develop-0.4.0:gui/src/utils/path.ts` に `splitPath` の区切り付与がある。`npx vitest run src/utils/path.test.ts` → `Test Files 1 passed (1) / Tests 9 passed (9)`。
- 条件 4: `ls gui/src/screens/*Screen.tsx` → 8 files。`grep -c "Screen" docs/ui-architecture.md` の列挙 → 8。一致。

### 本文（`gh issue view 99007 --json body --jq .body`）

- 初回取得: 上の 4 項目が `- [ ]` のまま。
- edit 直前の再取得: 初回取得と byte 一致。
- edit 後の再取得: 4 項目が `- [x]`。

### `gh issue comment` / `gh issue view --comments`

- 過去のコメントに追加の注記は無い（完了コメントは未投稿）。

### `gh pr view 99017 --comments` / `gh pr view 99018 --comments`

- 両 PR ともレビューコメント 0 件。

### Step 7 の承認

Idios「はい（注記の訂正コメント + 本文の [x] 化 + close 実行 OK）」/ `2026-12-09T08:00:00+09:00`

### 移管先 issue の実在確認

- `gh issue view 99073 --json state,title` → `{"state":"OPEN","title":"[bug] 手入力の出力先が相対解決になる"}`
- `gh issue view 99074 --json state,title` → `{"state":"OPEN","title":"[task] パス表示と画面数の棚卸し"}`

### PR の変更ファイル（`gh pr view --json files`）

- #99017 → `gui/src/utils/detectOutputDir.ts`, `gui/src/utils/detectOutputDir.test.ts`
- #99018 → `gui/src/utils/path.ts`, `gui/src/utils/path.test.ts`, `docs/ui-architecture.md`

### 画面一覧（条件 4）

- `ls gui/src/screens/*Screen.tsx` → DropScreen.tsx, DetectingScreen.tsx, CompleteScreen.tsx, PreviewScreen.tsx, ExportScreen.tsx, MinimapScreen.tsx, IndicatorsScreen.tsx, ClipsScreen.tsx（8）
- `docs/ui-architecture.md` の列挙 → 同じ 8 画面
