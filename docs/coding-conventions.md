# コーディング規約

## 言語・バージョン

- **Rust**: 安定版（`crates/allaganeye-core`, `crates/allaganeye-cli`, `gui/src-tauri`）
- **TypeScript**: GUI（`gui/`、`strict` モード）
- **Node.js**: 22+（リポジトリガード `scripts/*.mjs`・GUI ビルド。GUI mutation testing は 24+）

## フォーマッター / リンター

- **rustfmt / clippy**: Rust の format と lint（`-D warnings`）
- **Oxlint / Oxfmt / tsc**: GUI の lint・format・型チェック
- **rumdl**: Markdown ドキュメントの lint（CI）

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run -p allaganeye-core -p allaganeye-cli
node --test scripts/tests/*.test.mjs
cd gui && npm run lint && npm run typecheck && npm test

# Markdown (CI と同一 version で全 .md チェック)
bash scripts/check-markdownlint.sh
```

設定は [`.rumdl.toml`](../.rumdl.toml)。既存違反のあるルールを disable し、新規コミット時の違反を CI で捕捉する構成。段階的に disable を外す計画は `#474` 系の follow-up issue で管理する。

## スタイル

- Rust: `cargo fmt` 準拠（関数・変数 `snake_case`、型 `PascalCase`、定数 `UPPER_SNAKE_CASE`）
- TypeScript: `gui/.oxlintrc.json` / `gui/.oxfmtrc.json` 準拠
- Node.js ガードスクリプト: `scripts/*.mjs`（標準ライブラリのみ、ESM）
- 日本語コメント OK

## コミットメッセージ

Conventional Commits 形式:

- `feat:` -- 新機能
- `fix:` -- バグ修正
- `refactor:` -- リファクタリング
- `test:` -- テスト追加・修正
- `docs:` -- ドキュメント
- `chore:` -- ビルド・設定等
- 日本語 OK

## テスト

- Rust: `cargo nextest run -p allaganeye-core -p allaganeye-cli` および `cargo nextest run --lib --no-default-features -p allaganeye-gui`（実動画テストは `#[ignore]` で分離する）
- リポジトリガード: `node --test scripts/tests/*.test.mjs`
- GUI: `cd gui && npm test`（Vitest）および `npm run test:mutation:status`

## 文字エンコーディング

- CLI の実行時出力（stdout / stderr）は Windows の `cp932` コンソールでも文字化けしないよう **ASCII 範囲のみ** を使用する
- 置換ルール: `→` -> `->`, `—` -> `--`, `≈` -> `~=`, `≥` -> `>=`
- Rust テスト名・診断メッセージも ASCII を推奨する
- 日本語テキストはコメントおよびドキュメント内で使用してよい
- **WSL2 開発時の注意**: WSL2 (UTF-8 / LF 既定) 上では Windows の `cp932` 起因のエンコーディング問題や CRLF 混入がローカルで再現しにくい。外部コマンド出力は UTF-8 厳格デコードまたは lossy 変換を明示し、改行コードは `.gitattributes`（`.sh` 等は LF、`.bat` は CRLF、`.ps1` は UTF-8 BOM 維持）に従うこと

### 外部プロセス出力のデコード

- `std::process::Command` で ffmpeg / ffprobe の stderr / stdout を文字列化する場合は `String::from_utf8_lossy` を使い、非 UTF-8 バイト列によるパニックを防ぐ
- Node.js ガードでファイルや `git` 出力を読む場合は `new TextDecoder('utf-8', { fatal: true })` で異常バイトを検知する

## エラーハンドリング

- `crates/allaganeye-core/src/error.rs` にエラー型を定義する
- 各エラーに exit code を対応付ける
- CLI レイヤー（`crates/allaganeye-cli/src/error_report.rs`）でエラーを整形し、定めた exit code で終了する

## ドキュメント SSoT 規約 (#818)

同じ仕様値を複数 doc に書かない。**正 1 箇所 + 参照リンク** を原則とする。

### 規約

- 仕様値・定数・挙動説明の**正 (SSoT) は 1 箇所**に置く。正の置き場所は対象領域の spec doc または実装とし、代表は以下:
  - [`docs/cli-spec.md`](cli-spec.md) — CLI 構文・オプション・exit code
  - [`docs/metadata-spec.md`](metadata-spec.md) — `metadata.json` スキーマ (機械可読の正は `schemas/metadata.schema.json`。二層構造は同 doc §SSoT 二層構造 (#612) を参照)
  - 実装 docstring — spec doc の管轄外の内部定数・アルゴリズムパラメータ (例: worker 数上限、probe 間隔)
- 管轄が重なる場合 (例: `--workers` の auto 既定値のように option の既定挙動が内部 cap に由来する場合) は**実装側を正**とし、spec doc は具体値を複製せず「auto (実装の cap に従う)」のような記述 + 実装への参照で書く
- 他の doc から同じ値に言及する場合は、**値を複製せず正へのリンクで参照**する
- `AGENTS.md` は索引として**要約**してよい。数値を書く場合は出典リンクを併記する
- 既存 doc に複製値を見つけたら、その doc の修正時に正 1 箇所へ寄せて他をリンク化する (W6 doc 一括再同期でも本規約を適用する)

### 宣言カタログ (#1079)

規約だけでは複製は消えない。検出機構が無いため、drift はレビューのサンプリングでしか見つからず、spot 単位の修正は収束しない (同じクラスの別 spot が次のラウンドで見つかる)。そこで **複製を持つ事実を 1 行 1 事実で登録する台帳** を [`docs/declaration-catalog.md`](declaration-catalog.md) に置く。

- 各行は `SSoT` / `複製 spot` / `mode` / `gate` / `status` を宣言する
- `mode` は `generated` / `checked` / `runtime-extract` / `prose-only` のいずれか。**機械検証しない選択は `prose-only` として理由付きで明示する** (「検査してゼロ」と「検査しなかった」を区別するため)
- `status` が `active` の行は gate が実装済みでなければならない。未実装のまま `active` と書くと宣言カタログ検査（`scripts/check-declarations.mjs`。移行完了までは `scripts/check_declarations.py` と共存）が落ちる (守られていないのに守られているように見える状態を作らない)
- 行を削除しても checker は 0 を返す (行の削除は drift ではなく「未登録クラス」である)。**id 集合は `scripts/tests/check-declarations.test.mjs`（移行完了までは `tests/scripts/test_check_declarations.py` と共存）が pin する**ため、消失はそちらで検出される
- 新しい規約・宣言を足す PR は、台帳に行を足すか `prose-only` の理由を書く
- **行番号参照の禁止**: living doc で `path:行番号` 形式の参照を書かない。行番号は必ず腐る (実測: `docs/axum-video-server.md` の 43 件がすべて同一 commit 内で 2 行以上ずれていた)。symbol 名で参照し、rename は `scripts/check-doc-code-refs.mjs` の symbol 検査に任せる。履歴記録 (`docs/superpowers/**` 等) は当時の記録なので対象外 (`line-refs` gate)

### 背景 (違反の代表事例)

workers 上限「24」が 4 doc 15 箇所 (うち仕様主張は 8 箇所、残る 7 箇所は当時の計測値を記録した実測記録) に複製されたまま実装 (32) と drift した (2026-06-10 full audit P2-25。監査 headline の「6 doc 7 箇所」は #862 の再突合で実測と不一致であることが判明した)。同種の doc–実装 drift が P2-26〜P2-28 等でも反復しており、値の複製自体が drift の構造的な再発要因。**実測記録は書き換えない** — 行われていない測定条件を記録することになるため、SSoT 化の対象は仕様を主張している箇所に限る。詳細は [`docs/audits/2026-06-10-full-audit.md`](audits/2026-06-10-full-audit.md) および [audit-remediation spec §N3](superpowers/specs/2026-06-10-audit-remediation-design.md#n3-doc-ssot-規約の明文化--release-gate-追記) を参照。
