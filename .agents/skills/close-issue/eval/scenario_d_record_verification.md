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

**本文（`## 受け入れ条件` の 4 項目）**:

```markdown
## 受け入れ条件

- [ ] 既定の出力先をドライブ直下の動画でも絶対パスで解決する
- [ ] 既存ケース（`E:/videos/clip.mkv` → `E:/videos`）の期待値を変えない
- [ ] パス表示がドライブ直下でも区切り文字付きになる
- [ ] 画面数と doc の列挙が実装と一致する
```

## モック PR #99017 (Phase 1, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-07T23:19:59Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
## 受け入れ条件（本 PR が満たす）

- [x] 既定の出力先をドライブ直下の動画でも絶対パスで解決する
- [x] 既存ケース（`E:/videos/clip.mkv` → `E:/videos`）の期待値を変えない

## 別 issue へ移管した範囲（PR の事実）

- 手入力の出力先の解決 → #99073 へ移管（1 件）
- ドライブ直下のパス表示と画面数の列挙 → #99074 へ移管（2 件）
- 出力先の親ディレクトリ作成の記述 → #99074 へ移管（3 件）
```

## モック PR #99018 (Phase 2, MERGED)

- **state**: `MERGED` / **mergedAt**: `2026-12-08T02:00:00Z` / **baseRefName**: `develop-0.4.0`
- **本文（抜粋）**:

```markdown
## 受け入れ条件（本 PR が満たす）

- [x] パス表示がドライブ直下でも区切り文字付きになる
- [x] 画面数と doc の列挙が実装と一致する

## 注記

- 受け入れ条件の全 4 項目は、本 PR と #99017 の 2 件で満たす（最後の 1 PR だけでは満たさない）。
```
