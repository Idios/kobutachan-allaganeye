# markdownlint guide

`docs/` 配下の markdown 編集時に踏みやすい lint violation と、`.rumdl.toml` の exclude パターンの規約。

## このドキュメントの位置付け

以下の経路から参照される。違反 fix で迷ったとき、exclude pattern を新規追加するとき、glob semantics を再確認したいときに引く:

- `.rumdl.toml` の header comment
- `scripts/check-markdownlint.sh` の lint failure 時 stderr hint
- `AGENTS.md` §コマンド の markdownlint 行直下
- `review-pr` skill Step 5b トリアージ（Markdown lint 違反は原則 (A) で本 PR 内に修正）

## ローカル実行

```bash
# 全 .md チェック (CI と同じ rumdl v0.4.2。初回実行時に SHA256 検証済みバイナリをキャッシュ)
bash scripts/check-markdownlint.sh

# 変更 file 限定で fix を試す
bash scripts/check-markdownlint.sh --fix <path>...
```

CI: `.github/workflows/markdownlint.yml`（全 PR で実行、`rumdl check .`。paths filter は #947 で撤去）。Node.js は不要である。

## 設定概要（`.rumdl.toml`）

- `disable`: `MD013`（行長）・`MD036`（強調の見出し代替）・`MD041`（先頭 H1）・`MD057`（相対リンク存在検査。living doc は `scripts/check-doc-code-refs.mjs` が担い、履歴 doc の旧相対パスを許容）・`MD076` / `MD077`（`#474` 基準外の `rumdl` 独自ルール）
- `[MD018]`: `magiclink = true`（行頭の `#805` 等の issue 参照を許容し、`###見出し` は検出）
- `[MD024]`: `siblings-only = true`（`CHANGELOG.md` の別リリース間の同名見出しを許容）
- `[MD060]`: `style = "compact"`（`| col1 | col2 |` 形式を強制）

## ignore パターン規約

`.rumdl.toml` の `exclude` に追加するときは **`**/<name>/**` 形式** で書く。裸の 1 階層 path 直書きは禁止 (例えば `node_modules/` 単独では nested `gui/node_modules/` に効かない)。ただし、特定の親ディレクトリ配下にしか作られない作業ディレクトリは、除外範囲を狭く保つため親を明示した path (`gui/.mutator/**`、#1190) で指定してよい。

### 現在の ignores (2026-12 時点)

表は現状の設定値で、既存 entry には上の規約より前の書き方が残っている。新規追加時は上の規約に従う。

| パターン | 由来 PR / 理由 |
| --- | --- |
| `node_modules/**` / `**/node_modules/**` | 依存物。nested `gui/node_modules` も除外 (#700 PR #717) |
| `.venv/**` | Python venv |
| `.git/**` | Git 管理情報 |
| `.pytest_cache/**` | 旧テスト実行キャッシュ（PR 3-8f で整理予定） |
| `.ruff_cache/**` | 旧リンターキャッシュ（PR 3-8f で整理予定） |
| `**/kobutachan_allaganeye.egg-info/**` | 旧パッケージメタデータ（PR 3-8f で整理予定） |
| `build/**` / `build-cache/**` | Portable ZIP build dry-run 出力 / Portable ZIP build キャッシュ (#723 PR #724) |
| `output/**` | detect output / temp PR body draft 等の local 生成物 (#793) |
| `gui/.mutator/**` | mutation testing の作業ファイル置き場 (計測ログ・PR 本文の下書き等、`.gitignore` 済み、#1190) |
| `**/.agents/skills/mutator/**` / `**/.agents/skills/mutation-test-loop/**` | @mizchi/mutator 同梱 skill (#1154)。`npx mutator init-skill` の出力を無改変で置く (upstream の表組みは MD060 と異なる) |
| `**/.superpowers/**` | superpowers SDD scratch (task brief / report / ledger。`.gitignore` 済み local 生成物、#481 PoC session) |

## 典型的な lint violation (発火しやすい上位 3 ルール)

### MD028 no-blanks-blockquote

連続する `> ...` blockquote 間に空行があると「同一 blockquote 内の blank line」と判定されてエラー。

**Fix**: `>` のみの行 (空 blockquote 行) で連結する。

```text
> **Note A**: ...
>
> **Note B**: ...
```

### MD056 table-column-count + MD060 table-column-style

table cell の inline code に `|` (例: `` `AppError|null` ``) があると、code span を無視して table separator として parse され、cell 数 mismatch エラー。

**Fix**: `\|` で escape (例: `` `AppError\|null` ``)。GFM の table parser は `\|` を escape として認識、render 時に backslash を消費して `|` 表示。backtick 内でも escape 適用。

TypeScript 型 (`Foo|null`、`A|B` 等) を含む table cell は最初から `\|` で書く。

### MD060 table-column-style "compact"

separator 行 (`| --- | --- |`) と data 行 (`| col1 | col2 |`) の pipe 周りスペースを統一する。1 つの table 内で混ぜると compact-style violation。

**Fix**: 全行で `| ... | ... |` (前後にスペース) 形式に揃える。`|---|---|` 形式は data 行が `| col |` の場合に MD060 違反になる。

## history (発生 PR と修正)

- PR #494 / #500-502: 初期導入時 MD022/MD024/MD028-32/MD038/MD040/MD041/MD036 を整理 (`docs/` 配下を一掃)
- PR #717: nested `gui/node_modules/**/*.md` を ignore に追加 (#700 修正)
- PR #724: `build/**` を ignore に追加 (#723 修正)
- PR #709: TS 型を含む table cell (`*ErrorState: AppError|null` 等) で MD028 / MD056+MD060 4 errors 発生 → escape 修正
- PR #746: brainstorming sweep 漏れで dangling reference fix の Phase D が発生 (markdownlint 自体は別件)

## 関連

- `.rumdl.toml` — exclude + enabled rules の本体
- `scripts/check-markdownlint.sh` — ローカル全件チェック script
- [rvben/rumdl README](https://github.com/rvben/rumdl) — 上流ドキュメント
