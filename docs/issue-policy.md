# GitHub Issue 作成ポリシー

> 対象: このリポジトリで作業する全エージェント（OpenCode / Zed 上の主エージェント / Codex / その他 LLM）および人間

---

## 1. 基本ルール

- **アサイン**: 全 issue を `Idios` にアサインする
- **言語**: タイトル・本文ともに日本語で記述する
- **重複確認**: issue を作成する前に既存 issue を検索し、同一内容がなければ作成する
- **粒度**: 1 issue = 1 つの問題・タスク。複数の問題をまとめない
- **作成者の明示**: 本文の末尾に `作成: <session-id>` を記載する（例: `作成: lead-1`）。issue クローズ時の責任者特定に使用する

---

## 2. タイトル形式

```json
[prefix] 概要を簡潔に（〜40文字以内）
```

### prefix 一覧

| prefix | 意味 | GitHub ラベル |
| -------- | ------ | -------------- |
| `[bug]` | 動作が仕様・期待と異なる不具合 | `bug` |
| `[doc]` | ドキュメントの誤記・矛盾・欠落 | `doc` |
| `[refactor]` | 振る舞いを変えないコード改善 | `refactor` |
| `[question]` | 設計意図の確認・判断が必要な事項 | `question` |
| `[risk]` | セキュリティ・運用上のリスク・懸念 | `risk` |
| `[task]` | 調査・確認・セットアップ作業 | `task` |

### スコープラベル

上記の prefix ラベルに加えて、対象スコープに応じて以下のラベルを付与する。

| ラベル | 対象スコープ |
| -------- | ----------- |
| `l2a-gui` | L2 GUI 関連 (#105 系) |
| `l2b-installer` | L2 インストーラ関連 (#106 系) |
| `l2-workflow` | 開発プロセス改善 + allaganeye-guard 運用連携 doc 整備 |
| `l2-decision` | 方針判断が必要な issue |
| `l1-residual` | L1 残課題 (#412-#440 系) |

> `l2c-guard` ラベルは 2026-04-21 廃止 (guard との program integration 構想を破棄、#454 参照)。関連 doc 整備は `l2-workflow` で追跡。

L3 以降のレイヤーは着手時に運用ルールを判断する。v0.3.0 (新 L3) 以降、新規レイヤー label は追加せず title prefix で識別する (詳細は下の §レイヤー番号を含む title prefix 規約 参照)。

#### レイヤー番号を含む title prefix 規約

**新規レイヤー label は追加せず**、issue title prefix で識別する。以下は 2026-11-10（L5 = OBS プラグイン統合の挿入）時点の現在形:

```text
[type] L3: <要約>                                    ← L3 (minimap+masked+perf+VTuber。VTuber は 2026-07-17 再開 #895)
[type] L4 (former L3): <要約>                        ← L4 メタデータ化 (初期信号は KO/ASSIST インジケータ)
[type] L5: <要約>                                    ← L5 OBS プラグイン統合 (2026-11-10 に挿入)
[type] L6 (former L4): <要約>                        ← L6 価値評価 (初期は rule-based)
[type] L7 (former L5): <要約>                        ← L7 自動編集
[type] L8 (former L6): <要約>                        ← L8 privacy
```

> `(former X)` は **2026-05-18 の L3 再定義より前**の番号（当時の番号体系）を指す。2026-11-10 の挿入で繰り下がった直前の番号（例: 価値評価は 2026-05-18〜11-10 では L5）とは別系列。対応表は `AGENTS.md` §段階的アーキテクチャに 1 箇所だけ置く。
>
> **rename の扱い (2026-11-10)**: 2026-05-18 の spec §4.1（「title rename 時は `[type] L4 (former L3): …` 形式で**1 回だけ** rename。以後の rename 連鎖は禁止」）を、L5 挿入に伴い**今回だけ上書き**した。**現番号の部分だけ**を rename し（`former` 部分は変えない）、検索性を維持している。この上書きをここに記録する。

詳細は [`docs/superpowers/specs/2026-05-18-v030-l3-redefinition-design.md`](superpowers/specs/2026-05-18-v030-l3-redefinition-design.md) §5 を参照。

### 優先度ラベル

issue の優先度を示すラベル。全 issue に必須ではなく、優先順位の判断が必要な場合に付与する。

| ラベル | 意味 | 付与基準 |
| -------- | ------ | ---------- |
| `P1-high` | 高: 後続タスクの前提条件となる | 他の issue やリリースがこの完了を待っている |
| `P2-medium` | 中: 計画内で対応すべき | ロードマップ上のタスク、品質改善 |
| `P3-low` | 低: 余裕があれば対応 | 技術的負債、改善提案、調査 |

- 優先度の判断はユーザー (Idios) が行う。主エージェントは `AskUserQuestion` で選択肢を提示
- 優先度ラベルは prefix ラベル・スコープラベルと併用する
- 判断が難しい場合はラベルなしでよい（未付与 = 未判定）

### path↔scope 対応表 (`scripts/check-scope.mjs` 用、M7)

`scripts/check-scope.mjs` がこの表を参照して **multi-scope detection** を行う（`node scripts/check-scope.mjs` で staged ファイル、`--base <ref>` でブランチ差分を検査）。新規 top-level dir を repo に追加した時は本表も同時に更新すること (path↔scope のメンテ責任)。

| path glob (regex 風) | scope label | 該当 prefix label |
| --- | --- | --- |
| `^allaganeye/` | l1-cli | bug / refactor / task |
| `^crates/` | l1-cli | feat / refactor / task |
| `^Cargo\.toml$` / `^Cargo\.lock$` | l1-cli | chore |
| `^tests/` | l1-cli | test |
| `^schemas/` | l1-cli | feat / task |
| `^gui/src/` | l2a-gui | feat(gui) / fix(gui) |
| `^gui/src-tauri/` | l2a-gui | feat(gui) / refactor(gui) |
| `^gui/scripts/` | l2a-gui | task |
| `^gui/[^/]+$` (catch-all、`gui/` 直下の package.json / vite.config.ts / index.html / tsconfig*.json / .oxlintrc.json / .oxfmtrc.json / README.md / .gitignore / package-lock.json 等) | l2a-gui | feat(gui) / chore(gui) |
| `^scripts/` | l2b-installer | feat(installer) / fix(installer) |
| `^\.github/workflows/` | l2-ci | ci |
| `^\.github/scripts/` | l2-ci | ci |
| `^\.github/dependabot\.yml$` | l2-ci | chore(ci) |
| `^\.github/ISSUE_TEMPLATE/` | l2-workflow | task / doc |
| `^\.github/pull_request_template\.md$` | l2-workflow | task / doc |
| `^\.agents/` | l2-workflow | refactor(skill) / chore(skills) |
| `^\.vscode/` | l2-workflow | chore |
| `^docs/` | l2-docs | doc |
| `^image/` / `^assets/` / `^_includes/` / `^_layouts/` / `^_config\.yml$` / `^404\.md$` | l2-docs | doc |
| `^AGENTS\.md$` / `^README\.md$` / `^CHANGELOG\.md$` / `^LICENSE$` | l2-docs | doc |
| `^pyproject\.toml$` / `^constraints\.txt$` | l1-cli | chore |
| `^\.rumdl\.toml$` | l2-ci | chore(ci) |
| `^\.gitignore$` / `^\.gitattributes$` | l2-workflow | chore |

#### 判定規則

- **distinct scope 数 ≥ 2**: multi-scope change。`scripts/check-scope.mjs` が既定で exit 1 を出す。Iron Law 3 (`scope-guard` / `impact-converge`) に従い、計画文書に記録済みの直接の波及拡大またはユーザー承認済みの横断変更であれば `--allow-multi-scope` を指定し PR 本文の `Self-Test Report` に理由を記録する。無関係な混入であれば revert または別 issue へ分離する
- **unknown path**: 上記表に hit しない path が含まれている。`--allow-multi-scope` 指定時も常に exit 1 で停止する。本表と `scripts/check-scope.mjs` に追記するか、不要な変更を除外する
- **Phase 分割基準（変更規模検査）**: テスト・生成物・台帳・計画/アーカイブ文書（`docs/superpowers/**` / `docs/archive/**` / `docs/audits/**`）および純削除ファイルを除いた **実質対象ファイル数 > 30**、または同対象ファイルの **実質追加行数（削除行を含まない追加行合計） > 1,000** で exit 1 を出す。ユーザー承認済みの大規模変更は `--allow-large` を指定し、PR 本文の `Self-Test Report` に承認理由を記録する

#### メンテナンス

新規 top-level dir (例: `obs-plugin/` 新設) を repo に追加するときは:

1. 本表に対応行を追加 (scope label を決める)
2. `scripts/check-scope.mjs` の `PATH_SCOPE_MAP`（in-source の元データ、移行完了までは `scripts/check_scope.py` の `_PATH_SCOPE_MAP` も同期）を更新

doc と source の同期は CI で drift check 可能 (future)。

---

## 3. 本文フォーマット

prefix に応じて以下のテンプレートを使用する。

### preamble 規約 (refactor / task / risk のみ)

`refactor` / `task` / `risk` の 3 prefix では、`## 概要` 直後に以下 3 section を **必須** preamble として含める:

- `## 期待値 (あるべき姿)`: 2-4 文。完了後にコード or 状態がどうあるべきか + なぜ目指すか
- `## 現状`: 2-4 文。今どうなっているか + 期待値とのギャップ
- `## ユーザー影響・重要性`: **1 行で** 位置付け (1 行を超える場合は別 section に分離: refactor=ブロッカー / risk=顕在化時被害詳細)

書けないなら起票しない (= まだ issue 化に値する整理ができていない signal)。`bug` / `doc` / `question` は現行どおり preamble 不要 (既に「現状 / 問題」が分離されている)。

### [bug] テンプレート

```markdown
## 概要
<1〜2 文で何が起きているか>

## 該当コード
<ファイルパス:行番号> または コードブロック

## 問題
<なぜ誤りか、どんな条件で発現するか>

## 修正方針
<修正方法の案>
```

### [doc] テンプレート

```markdown
## 概要
<何がどう誤っているか>

## 対象箇所
<ファイルパス と 行番号またはセクション名>

## 誤記内容 / 矛盾内容
<現状の記載 vs 正しい内容（表形式推奨）>

## 対応方針
<修正方法の案>
```

### [refactor] テンプレート

```markdown
## 概要
<1-2 文で何を refactor する issue か>

## 期待値 (あるべき姿)
<2-4 文。完了後にコードがどうあるべきか + なぜ目指すかの理由>

## 現状
<2-4 文。今のコードがどうなっているか + 期待値とのギャップ>

## ユーザー影響・重要性
<1 行で位置付け。例:「ユーザー影響なし、メンテ性負債」「将来のセキュリティ整合性」>

## 該当箇所
<ファイルパス:行番号>

## ブロッカー / なぜ現状で止まっているか
<実装上のハードル、後回しの理由。不要なら省略可>

## 対応方針
<改善方法の案>

## 受け入れ条件 (任意)
- [ ] ...

## 関連 (任意)
- 元 umbrella: #...
- spec: ...
- 関連 PR: ...
```

### [question] テンプレート

```markdown
## 概要
<何を確認したいか>

## 現状
<現在のコード・ドキュメントの状態>

## 確認事項
<箇条書きで確認したい点>

## 対応方針
<確認後に想定される対応>
```

### [risk] テンプレート

```markdown
## 概要
<1-2 文でどんなリスク・懸念か>

## 期待値 (あるべき姿)
<2-4 文。リスクが低減された後の状態 + なぜ目指すか>

## 現状
<2-4 文。今のリスク状態 + どこに risk が存在するか>

## ユーザー影響・重要性
<1 行で位置付け: 顕在化時の被害規模・誰に影響するか>

## 該当箇所 (任意)
<ファイルパス:行番号 など>

## 顕在化時の被害詳細
<具体的な被害ストーリー、攻撃ベクター、影響範囲>

## 対応方針
<リスク低減策の案>

## 受け入れ条件 (任意)
- [ ] ...
```

### [task] テンプレート

```markdown
## 概要
<1-2 文で何をするタスクか>

## 期待値 (あるべき姿)
<2-4 文。完了後にどういう状態になるか + なぜ必要か>

## 現状
<2-4 文。今どうなっているか + 期待値とのギャップ>

## ユーザー影響・重要性
<1 行で位置付け。例:「ユーザー直結機能」「内部観察記録」「依存タスクの前提」>

## 背景 (任意)
<経緯 / 依存タスク / 関連 issue/PR の解説 (期待値とは別)>

## 確認項目 / 作業項目
- [ ] 項目1
- [ ] 項目2

## 対応方針
<作業の進め方・完了条件>

## 受け入れ条件 (任意)
- [ ] ...
```

---

## 4. issue を作成すべきケース

以下の場合は issue を作成する：

- コードまたはドキュメントに誤り・矛盾・欠落を発見したが、**現在のタスクのスコープ外**である
- 修正が必要だが、**設計判断が必要**で自律的に直せない
- 将来対応すべき**技術的負債・未決事項**を記録したい

---

## 5. issue を作成すべきでないケース

以下の場合は issue を作成せず、直接修正する：

- 現在のタスクのスコープ内で即座に直せる軽微な誤字・フォーマット
- ユーザーから明示的に修正を依頼されている

---

## 6. コミットと issue の紐付け

issue に関連するコミットを作成する場合、コミットメッセージに `#番号` を含める。

```text
fix: total_assets=0 のとき誤フォールバックする不具合を修正 (#7)
```

### ルール

- **関連する issue がある修正には必ず `#番号` を含める**
- `Closes` / `Fixes` / `Resolves` キーワードは使わない（issue のクローズは手動で行う。詳細は §7 参照）
- 1つのコミットが複数の issue に関連する場合は全て記載する（例: `#2, #3`）

---

## 7. Issue のライフサイクル管理

Issue のスコープラベル (`l2a-gui`, `l2b-installer` 等) と優先度で作業対象を特定する。

> **triage / roadmap 策定の入力は open issue だけではない (Refs #870)**: release triage や roadmap 更新で作業対象を洗い出すときは、**open issue に加えて (2) 監査 spec の未起票表・棚卸し表 (3) 直近 close issue の後継 issue 実在確認 (4) docs の「別 issue」「follow-up」「削除予定」宣言のうち実在 issue 番号を伴わないもの** の計 4 系統を入力に含める。実行コマンドと根拠は [`docs/l2-workflow.md` §「triage / roadmap 策定時の入力 4 系統」](l2-workflow.md) を参照。**本節 (ライフサイクル = 1 件ごとの状態遷移) と 4 系統 (台帳全体の総点検) は別軸**であり、本節の運用を守っていても台帳外の残タスクは漏れる (2026-07-06 sweep で 13 件を実証)。

### コメント確認原則

issue の状態を判断する前に、**必ずコメント全文を確認する**（`gh issue view <番号> --comments`）。ボディだけで状態を判断してはならない。コメントには着手宣言、完了報告、テスト結果など、ボディに反映されていない最新情報が含まれる。

### 着手時

- issue にコメント `着手: <session-id>` を投稿する（監査・トレーサビリティ用に worktree 名を記録）

### 完了時（PR 作成時）

作業完了後に PR を提出したら、以下を行う:

1. **issue にコメント**: `完了: <session-id> → PR #番号`（対応内容の要約を添える）
2. **チェックボックスの更新**: issue 本文にチェックボックス（`- [ ]`）がある場合、完了した項目にチェックを入れる。本文の上書きは inline の `gh issue edit <番号> --body "..."` ではなく **`--body-file <編集案>`** を使い、`.agents/skills/close-issue/SKILL.md` §5c の 5 段ガード（verified snapshot → diff がその行だけ → 非空 → edit 直前の再取得一致 → `--body-file` → edit 直後の再取得一致）に従う (#1208)。

```bash
# 完了コメントの例
gh issue comment <番号> --body "完了: relaxed-mestorf-9807da → PR #42
暗転検知の閾値パラメータを追加"
```

### PR マージ後（クローズ）

PR マージ後、受け入れ条件を**マージ後 base ブランチで実測再検証**してから関連 issue をクローズする (Iron Law 4)。クローズは以下のいずれかのルートで実施する:

- **`close-issue <issue番号>` skill** (推奨、#594 で新設): マージ後の受け入れ条件実測再検証 + 残タスクトリアージ + ユーザー承認後の close を一気通貫で実施
- **ユーザー (Idios) 手動クローズ**: 上記と同等の検証を手動で実施

```bash
# 手動クローズ時のコマンド例
gh issue close <番号> --repo Idios/kobutachan-allaganeye \
  --comment "マージ確認: <session-id> ← PR #番号"
```

詳細は `docs/l2-workflow.md` §「Issue クローズルール」 / `.agents/skills/close-issue/SKILL.md` を参照。

**例外: 未完了のチェックボックスがある場合**

issue 本文に未チェックの項目（`- [ ]`）が残っている場合、クローズせず残作業を継続する。残タスクが別スコープになる場合は子 issue を新規起票し、親 issue 本文に子 issue 番号を記載する (#367 対策)。

---

## 8. Issue クローズポリシー

### クローズしてよいケース

| ケース | 例 |
| --- | --- |
| 問題が解決した | PR マージにより修正完了 |
| 重複 | 別 issue で対応済み |
| 対応不要と最終判断 | 仕様通り（won't fix）、再現不能 |
| 無効化 | 前提が変わり issue 自体が無意味に |

### クローズしてはいけないケース

| ケース | 代わりの対応 |
| --- | --- |
| 現バージョンのスコープ外 | `deferred` ラベルを付与して open のまま残す |
| 優先度が低い | `P3-low` ラベルのまま open |

**「スコープ外 ≠ クローズ」が原則**。未解決の issue をクローズすると将来の再検討漏れにつながる。

### `deferred` ラベルの運用

- **付与タイミング**: 現バージョンのスコープ外と判断した時点で付与する
- **見直しタイミング**: バージョンリリース（タグ打ち）時にユーザー (Idios) が全 `deferred` issue をレビューし、次バージョンのスコープに含めるか判断する
- **スコープに含める場合**: `deferred` を外し、適切なスコープラベル + 優先度ラベルに変更する
- **引き続き先送りの場合**: そのまま残す

#### v0.3.0 期間中の運用 (2026-05-18 以降) — **履歴**

> **2026-11-10 以降は直後の §現在の運用 を正とする。** 以下は当時の記録として残す。

**`deferred` ラベルを外す = v0.3.0 (新 L3) で必須対応** と扱っていた:

- v0.3.0 着手対象に選定された issue: `deferred` を外す
- それ以外の issue: `deferred` を維持
- 検索: v0.3.0 アクティブセット = `is:open -label:deferred`

詳細は [`docs/superpowers/specs/2026-05-18-v030-l3-redefinition-design.md`](superpowers/specs/2026-05-18-v030-l3-redefinition-design.md) §5.2 を参照。

#### 現在の運用 (2026-11-10 以降)

**層番号ではなく「どのバージョンの対象か」で判定する**（L4〜L8 を一律に `deferred` 維持とはしない。v0.3.0 期の層番号ベースの規則は上の §履歴 に移した）。

- 当該バージョンの対象に選定された issue: `deferred` を外す（例: 0.4.0 = L4 / L6 / L7 の実装 issue。→ ロードマップ §3.1）
- 当該バージョンの対象外: `deferred` を維持（例: 0.5.0 = L5（OBS）の #1107、L8（0.6.0）の #28 / #63）
- **バグ修正・プロセス改善は当該バージョン内でやりきる**: `bug` / 検証・テスト基盤 / 依存移行 / refactor / 開発プロセス改善の issue は、機能スコープの対象外でも `deferred` を付けない（2026-11-11 Idios 決定。0.4.0 では該当 15 件の `deferred` を外した）。`deferred` は「将来のレイヤー・バージョンでしか意味を持たない issue」に限る
- 検索: アクティブ集合は**バージョンごとに** `is:open -label:deferred`（同じ式をバージョンの文脈で読む）

#### `l1-residual` + `deferred` dual-label 規約

`l1-residual` ラベル**単独では** v0.2.0 (L2) scope から自動で外れない。L1 期間積み残し issue を現バージョン (L2 以降) scope 外と明示するには **`deferred` + `l1-residual` の dual-label** が必要。両ラベルは別目的:

- `deferred` = scope 判定 (現バージョンで対応しない、release 時にレビュー)
- `l1-residual` = 起源カテゴリ (L1 期間の積み残し)

scope 判定には `deferred` が必須。実在の dual-label 運用例: [#412](https://github.com/Idios/kobutachan-allaganeye/issues/412) `[enhancement,deferred,l1-residual]`、[#634](https://github.com/Idios/kobutachan-allaganeye/issues/634) `[P3-low,doc,deferred,l1-residual]`。

棚卸し時に分類漏れを検出する query:

```bash
# l1-residual だけ付いて deferred 不在 = 分類漏れ
gh issue list --state open --label l1-residual \
  --json number,labels \
  --jq '.[] | select(([.labels[].name] | index("deferred")) | not) | "#\(.number) needs deferred"'
```

## GitHub Issue Forms の制約 (URL pre-fill 不可)

GitHub Issue Forms (`.yml` schema、`.github/ISSUE_TEMPLATE/bug_report.yml` 等) は **`title` / `labels` / `assignees` / `projects` / `template` 以外の custom field** (textarea / input / dropdown など、`id:` で指定する field) を **URL query string で pre-fill しない** (GitHub 仕様、2026-05 時点)。

例えば `?template=bug_report.yml&actual=HELLO` でも `実際の動作` textarea は空のまま開く。Markdown 形式の従来 template (`*.md` ファイル) なら `?body=...` で pre-fill 可能だが、Issue Forms はサポートされない。長年の feature request あり (参考: <https://github.com/orgs/community/discussions/22335>) だが未実装。

**設計時の代替策**: ErrorModal 等で「クラッシュ情報を自動添付」する設計が必要な場合、URL pre-fill ではなく **clipboard copy + 手動 paste** 方式を使う (Plan B、#669 / PR #726 で採用)。`navigator.clipboard.writeText()` で Markdown 本文を組み立てて、user が form の textarea にペーストする UX が standard。

---

## 9. gh コマンド例

```bash
# [bug] の例
gh issue create \
  --repo Idios/kobutachan-allaganeye \
  --title "[bug] ○○が△△のとき誤動作する" \
  --body "..." \
  --label "bug" --label "P1-high" \
  --assignee "Idios"

# [task] の例 (L2 GUI スコープ)
gh issue create \
  --repo Idios/kobutachan-allaganeye \
  --title "[task] ○○を調査する" \
  --body "..." \
  --label "task" --label "l2a-gui" --label "P2-medium" \
  --assignee "Idios"
```

> **PowerShell での注意**: 本文に特殊文字（バッククォート、シングルクォート等）が含まれる場合は
> ヒアストリング（`@'...'@`）または変数（`$body = @'...'@`）を使うこと。
