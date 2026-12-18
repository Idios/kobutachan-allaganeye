---
name: review-pr
description: "PR をレビュー（base 同期確認・受け入れ条件ゲート・CI・ロジック/ドキュメント整合性・ギャップ分析・収束ゲート・摘出課題トリアージ）し、全課題を (A) PR 内追加修正 (Recommended) / (B) 新規 issue 起票 / (C) 既存 issue 追記 に振り分ける。マージ後の issue クローズは `close-issue` に委ねる（レビュー専用のため PR ブランチへの編集・commit・push・`gh pr comment`・`gh issue close` は行わない）。"
---

指定された PR をレビューする。基準は [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §「レビュー受け入れ基準」。

## 重要: レビュー専用セッション（書き込み禁止）

- `Edit` / `Write` / `git commit` / `git push` / `gh pr comment` / `gh pr merge` / `gh issue close` は一切実行しない。
- `git checkout` / `git worktree add` はソースを読む目的でのみ許可する（書き込み禁止は継続）。
- レビュー報告や対応表の指摘番号は **`F1`, `F2`（`FN` 形式）** を使い、無関係な GitHub issue へ参照記録を作る `#1`, `#2` を書かない（基準: [`.agents/skills/enforce-acceptance-criteria/SKILL.md`](../enforce-acceptance-criteria/SKILL.md) §元 issue の抽出定義）。

## root cause の 2 用法 (#994)

本 skill では「root cause」を次の 2 概念に呼び分け、裸の `root cause` は使わない。

| 用語 | 数える対象 | 単位 | 主な使用箇所 |
| --- | --- | --- | --- |
| **(a) 再発 root cause** | 同 issue で過去に merged された PR が直したはずの原因が再発しているか | 過去 merged PR 単位（Step 1.1 の M5 警告件数） | Step 1.1 / Step 5a Codex 条件 2 / 起動記録 |
| **(b) sweep root cause** | 本 PR の diff で識別した欠陥種別（literal mismatch / 古い API / 意味クラス 等） | 欠陥種別単位（Step 5c の grep コマンド数） | Step 5b / Step 5c |

## 0. 要求 (contract、#1188 と同型)

本 skill が PR レビューの終了条件として**保証する**収束ゲートの要求。発火点の機械検査は `tests/scripts/test_skill_record_verification.py` が本表を読んで行う。

| ID | 要求 | 発火行に含む語 |
| --- | --- | --- |
| R-P1 | 収束は収束ゲート（再現条件・副作用列挙・docs 同期・ID 単位トリアージ・記録行・差分検証・計画文書への波及立ち戻り）を満たす | `再現条件` / `副作用` / `docs 同期` / `ID 単位` / `記録行` / `差分検証` / `計画・波及` |

### 保証しないこと (本 skill が決めないもの)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| 個別 finding の採否そのもの | §Step 5b の (A)/(B)/(C) と根拠付き反証で決まる |
| 人間判断が必要な設計方針 | Iron Law 5 に従い AskUserQuestion で確認する |

## 手順

### 1. PR 概要取得と過去 PR 検出 (M5)

```bash
gh pr view <PR番号> --json title,body,headRefName,baseRefName,files,commits,labels,closingIssuesReferences
gh pr diff <PR番号>
```

#### 1.1 元 issue の特定と過去 merged PR 確認

- **元 issue の抽出**: [`.agents/skills/enforce-acceptance-criteria/SKILL.md`](../enforce-acceptance-criteria/SKILL.md) §「元 issue の抽出定義」の標準コマンドのみを使う（本文中の裸の `#N` や散文中の `Refs` は拾わない）。0 件なら **`元 issue なし（孤立 PR）`** として §A に従う。
- 各元 issue に対し `gh pr list --search "<元issue#>" --state merged --limit 10` を実行する。
- 過去 merged PR が **1 件以上** なら、Step 5b トリアージ表の冒頭に警告行を追加する（意図的な multi-phase 分割を元 issue 本文・コメントで確認できる場合のみ「意図的分割と確認済」と記載。判断できなければ通常どおり警告を出す）。
  - 注: M5 警告の閾値は **1 件以上**、Step 5a Codex 起動条件 2 の閾値は **2 件以上** であり別である。

### 2. ベースブランチ同期・並行 PR 確認

1. **形式確認 (2.1)**: `baseRefName` が `develop-x.x.x` 形式であることを確認する（`main` 直接はリリース PR / ホットフィックスのみ）。
2. **base 最新化と交差確認 (2.2)**:

   ```bash
   git fetch origin <baseRefName>
   gh pr view "<PR番号>" --json createdAt,baseRefOid,headRefOid,changedFiles,files,mergeStateStatus
   gh pr list --base <baseRefName> --state merged --search "merged:>=<PR.createdAt>" --json number,title,mergedAt,files --limit 30
   ```

   直近マージ PR と `files[].path` が交差するものを「影響候補」とする。交差ゼロなら 2.3 をスキップする。
3. **同期判定 (2.3、影響候補あり時)**: `mergeStateStatus` が `BEHIND` か `CLEAN` かを問わず（`CLEAN` は merge 可否のみで機能退行は判定しない）、`docs/l2-workflow.md` §「PR 作成 Pre-flight」§「機能 regression 検出手順」に沿って base 側追加機能の保持を確認し、AskUserQuestion で 3 択提示する（(A) 取り込み＋再検証依頼 [Recommended] / (B) regression なしと判定し続行 / (C) 詳細調査継続）。
4. **並行 PR 確認 (2.4)**: Step 1.1 で特定した各元 issue に対し `gh pr list --search "<元issue#>" --state all --json number,headRefName,state,createdAt,mergedAt --limit 20` を実行する。重複・並走 PR があれば AskUserQuestion（(A) 重複 close 提案 [Recommended] / (B) スコープ分担明記 / (C) 既マージ対象外）で確定し、0 件なら Step 6 に `並行 PR 確認: 検出ゼロ` と記録する。**`元 issue なし（孤立 PR）`** の場合は `並行 PR 確認: 非該当（元 issue なし（孤立 PR））` と記録する。

### 3. 受け入れ条件ゲート (#367 / #1235)

1. **`enforce-acceptance-criteria <PR番号>`** を実行し、元 issue の受け入れ条件を判定記号 **`○ / × / partial / n-a`** で一件ずつ検証する（複数 issue の束ね PR は §F に従い issue ごとに独立検証、**`元 issue なし（孤立 PR）`** は §A、実行不可時は §B）。未達（`×` / `partial`）があれば LGTM にせず Step 5b へ計上する。
2. 補助チェック:
   - 差分と PR 本文の記述が一致している（無関係な変更の混入なし。変更行数 < 100 行かつ外部入力境界・metadata スキーマ・CLI オプション変更なし・俯瞰レビュー非該当の小規模変更では `docs/l2-workflow.md` §「PR body 規約」の **Fast-Track** 定型本文を認める）
   - 変更に対応するテストがある（新規関数・バグ修正の再現テスト・UI/出力変更の実サンプル）
   - 複数 issue 束ね時の合理性・Phase 分割時の子 issue リンクが親 issue と PR 本文の両方にある（`touched files > 30` または `diff > 1000 line` の場合は `scripts/check_scope.py --base` の Phase 分割検討有無を確認）
   - `Closes` / `Fixes` / `Resolves` キーワードが含まれていない（Iron Law 4）

### 4. CI ステータス確認

`gh pr checks <PR番号>` を確認する。失敗ジョブがあればジョブ名と原因を Step 5b へ **(A)** として計上する。未完了なら完了を待つかユーザーへ判断を仰ぐ。

### 5. ロジック / ドキュメントレビューと収束ゲート

#### 5.0 code quality subagent 委譲

- **起動条件**: 変更ファイルが**すべて** `docs/**` または `*.md` の場合のみ非起動。それ以外（設定・YAML・スクリプト・コードを含む PR）は原則すべて fresh subagent へ logic / architecture / security / code smell のレビューを委譲する（規約: [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §subagent 起動規約）。
- 指摘は `出所 = subagent: code quality (<観点>)` として Step 5b 表へ統合する（Step 5.1 との重複は path + 観点で 1 件に統合）。
- **起動記録（Step 6 に必須）**:
  - `code quality subagent 起動: 実施 (finding N 件 → Step 5b 表へ統合)`
  - `code quality subagent 起動: 非実施 (理由: 変更ファイルが全て docs/** または *.md)`

#### 5.1 プロジェクト固有整合性確認

- **doc / コード整合**: 参照する関数名・パス・CLI 出力例・予告文（「追加予定」「今後実装」の更新漏れ）が実装および `AGENTS.md` / `docs/` と矛盾していないか確認する。diff 外 doc の確認が完結しない場合は独断省略せず **(A)** で整合確認を依頼する。
- **外部依存規約**: 外部依存の DL / 取得を追加・変更している場合は [`docs/l2-workflow.md`](../../../docs/l2-workflow.md#外部依存規約-649651703721-教訓) の immutable URL / 上限 / exact pin を確認する。非該当なら Step 6 に `外部依存規約: 非該当 (理由: 本 PR に外部依存の DL / 取得なし)` を記録する。
- **パス契約**: ユーザー提示パスまたは永続化パスの生成・表示箇所を変更している場合は [`docs/output-spec.md`](../../../docs/output-spec.md) §ユーザーに提示するパスの契約を確認する（契約 doc と実装が食い違う場合は doc 側の誤りも疑う）。非該当なら Step 6 に `パス契約: 非該当 (理由: パスの生成点・表示点に変更なし)` を記録する。
- **規約・ガード新設の 3 点セット**: CI job / skill step / ガードを新設している場合は [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §「規約・ガード導入の 3 点セット」（①発火点の明示 ②非実施時の 1 行記録義務 ③違反注入の red 実証と pin test）を確認する。

#### 5.2 変更の差分検証 / 収束ゲート（壊さないための必須確認）

修正差分を「新しいテストが通った」だけで収束にしない。以下を実測する（基準: `AGENTS.md` §レビュー収束の定義。doc-only PR で実行時挙動を変更しない項目は `非該当` を明記してよい）。

- **不変条件の維持**: 過去レビュー修正が守った性質（例: 使用中/読み取り専用の出力は事前停止、守る区間を失わない・正幅、表示区間 = 書き出し区間、1 行 = 1 クリップ、上位 N は異なる N 場面）を列挙し、対応する回帰テストが **CI で走る**ことを確認する。守るテストを消す・弱めるときは同じ PR で代替を置く。
- **旧 vs 新の差分実測**: 変更した振る舞いを、同じ入力（実ファイル / 実 metadata / 実 CLI）で旧と新の両方を回し、差分が意図したものだけか（退行 0）を確かめる。
- **層間一致**: CLI と GUI の鏡（`plan_clips` / `plan_highlight_clips` と `clipWindow.ts` 等）を、同じ metadata × パラメータ格子（既定 / 短い / 長い / 手動範囲 / 複数試合）で突き合わせ、選択と範囲が一致するテストにする。
- **OS 境界の実挙動**: パス区切り（explorer に渡す `/` と `\`）、ファイル属性（読み取り専用）、ロックの共有モードは mock ではなく実 OS の挙動で確認する。
- **最終差分の Codex adversarial-review**: 修正群の後、PR 作成側 Pre-flight Step 5（または Step 5a 条件該当時の reviewer 側）で最終 diff に対する `codex review`（または C6 fallback）が完了していることを確認する。差分が複数ファイルに跨る場合は省略しない。
- **再現条件の再現**: 修正ごとに、レビューが示した元の再現手順で `修正前 fail / 修正後 pass` を実測する（代理物のテストは禁止）。
- **挙動変更の副作用列挙**: 既定以外の入力（短い/長い前後秒数、手動範囲、`--window`、複数試合、GUI）で副作用を列挙して試す。
- **docs 同期**: ユーザーに見える変化を help / `docs/cli-spec.md` / `docs/output-spec.md` / `docs/ui-interaction-spec.md` / README / quickstart / CHANGELOG に同じ PR で反映する。
- **ID 単位のトリアージ**: 全 finding ID（P3 含む）を fixed / deferred(#) / won't-fix(理由) に振り分け、行を消さない。
- **記録行**: PR 本文に `収束ゲート: 再現 <実測> / 差分検証 <旧vs新・層間一致・OS境界> / docs <更新先> / ID トリアージ <fixed|deferred(#)|won't-fix(理由)>` を置く。
- **計画・波及の収束**: 実装・テスト・レビューで判明した波及は計画文書（または最小 5 行の軽量変更メモ）へ立ち戻って追記してから修正し、未処理波及 0 件で収束しているか確認する（`impact-converge`、PR 本文に `計画・波及収束:` 行、純粋な誤字修正のみ `影響確認: 影響なし（純粋な誤字修正）` で省略可）。
- **最終 HEAD の証拠**: PR 本文の数値・チェックは最終 HEAD で再計測し、未実施に `[x]` を付けない。deferred は issue # 必須。全指摘 ID（P3 含む）の対応表を置く。

**再現条件・副作用・docs 同期・ID 単位・記録行・差分検証・計画・波及の全項目を満たすまで LGTM にしない。本行が発火点** [R-P1]。

### 5a. ギャップ分析・独立レビュー (自動実施)

1. **ギャップ列挙**: 変更行の未テスト分岐（カバレッジ）、happy/error/edge の抜け（観点）、空・null・巨大入力・並行性・リソース枯渇（エッジケース）を洗い出す。
2. **long-running / GUI E2E / 大規模 refactor**:
   - 長時間動画・GPU・audio・Windows 固有経路は mock 不可のため、PR 本文の実機検証記録と「実施中に観測した想定外の挙動（または観測ゼロ）」の記載を確認する（[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §実機検証 trigger 表）。
   - GUI 変更は `scripts/wsl-gui-e2e.sh --workflow`（skill `gui-eval`）の実行結果または未実施 1 行記録＋実機フォールバックを確認する。
   - `touched files > 30` または `diff > 1000 line` の大規模 refactor は [`docs/refactor-pattern.md`](../../../docs/refactor-pattern.md) §4 で Phase 分割要否を判定する。

#### optional 俯瞰レビュー ([`docs/overview-review-guide.md`](../../../docs/overview-review-guide.md)、#945 / #1234)

次の 4 条件のいずれかに該当する PR で、独立セッション / 別モデルへ [`docs/overview-review-guide.md`](../../../docs/overview-review-guide.md) の観点を渡して依頼する（finding は `出所 = overview:consult` で Step 5b へ統合。Codex 省略の口実にしない）:

- **(a) doc-only PR**（`CHANGELOG.md` を除く全変更ファイルが `docs/**` / `*.md`）
- **(b) spec / plan の新規追加を含む PR**（`docs/superpowers/{specs,plans}/` に新規ファイル）
- **(c) doc ファイル数が過半の PR**（`CHANGELOG.md` を除く変更ファイルで doc ファイル数が過半）
- **(d) doc 変更行数が 50 行以上かつ全変更行数の 50% 以上の PR**（`CHANGELOG.md` を除く）

Step 6「1 行記録」に必ずどちらか 1 行を書く（CI `validate-checklist` の `validateOverviewReviewRow` がファイル一覧と突き合わせて fail-closed 検査する）:

- `俯瞰レビュー: 実施 (手段/モデル: <使用した手段・モデル> / finding N 件 / 消化 M 件 / 残 K 件)`
- `俯瞰レビュー: 非実施 (理由: <4 条件のどれにも非該当な根拠を 1 行>)`

#### optional Codex review (C3)

次の 3 条件のいずれかを満たす PR で `codex` CLI（tier 1、[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §Step 5 の invocation path）を実行する:

- **条件 1 (大規模)**: `git diff --shortstat origin/<base>...HEAD` で `touched > 15 file` または `insertions + deletions > 500 lines`（#1207）
- **条件 2 (再発)**: **再発 root cause**（Step 1.1 の M5 警告）が **2 件以上**
- **条件 3 (core)**: 下記 §「core 変更対象ファイル」に **1 ファイルでも**該当

##### core 変更対象ファイル (#993)

この列挙表を唯一の基準とし、Step 5a 条件 3 と Codex fallback の重要 PR 判定で共有する（抽象語で判定しない）。

| glob | 含まれる理由 |
| --- | --- |
| `allaganeye/video/detector.py` | 暗転検知 Pass 1 / 2 本体 |
| `allaganeye/video/gpu_detector.py` | GPU チャンク並列デコード |
| `allaganeye/video/capture_region.py` | 検出 ROI 解決 |
| `allaganeye/video/presence.py` | presence 検出エンジン |
| `allaganeye/video/scorebar.py` | 暗転分類 + 音声昇格 |
| `allaganeye/video/vtuber_timeline.py` | VTuber timeline 検出 V0-V4 |
| `allaganeye/video/probe_state.py` | probe 失敗縮退の契約型 |
| `allaganeye/video/splitter.py` | 無劣化分割（出力の不可逆性） |
| `allaganeye/audio/**/*.py` | 音声信号処理（サブディレクトリ含む） |
| `allaganeye/export/**/*.py` | 並列 export / GPU encoder fallback / ffmpeg 起動（サブディレクトリ含む） |
| `gui/src-tauri/src/**/*.rs` | Tauri command 境界（IPC write 境界、サブディレクトリ含む） |

##### Codex 起動・出力読み取り・fallback 記録

- 実行コマンド: リポジトリルートの絶対パスへ `cd` し、`codex review "Review the diff against <base> (run: git diff <base>...HEAD). Focus: <focus>"` を実行する（`--base` と `[PROMPT]` は併用不可。focus 作成手順は `docs/l2-workflow.md` §Step 5 の focus 導出手順）。finding は stdout を直接読み、`出所 = codex review` で Step 5b へ統合する。**exit 0 でも stdout が空または parse 不能な場合は `成功` ではなく `失敗 (理由: stdout 空 / parse 不能)` として扱う**。
- **起動記録（Step 6 必須。3 条件すべての実測値を書き、条件 3 は該当ファイルを `gh pr view --json files` 順で角括弧列挙する）**:
  - `Codex review 起動: 対象 (理由: 条件1 touched <N> file / <M> lines・条件2 再発 root cause <K> 件・条件3 core 変更対象ファイル 該当 <J> 件 [<列挙>] → 成立: 条件 <番号をカンマ区切り>)`
  - `Codex review 起動: 非対象 (理由: 条件1 touched <N> file / <M> lines・条件2 再発 root cause <K> 件・条件3 core 変更対象ファイル 該当 0)`
  - `Codex review 起動: 判定不能 (理由: 変更ファイル一覧の取得が打ち切られた — fail-closed で再実行する)`
- **出力読み取り記録（Step 6 必須。`iterate-review` subagent mode では `## meta` に記載し、`成功` は verdict と見出しを必須とする）**:
  - `Codex 出力読み取り: 成功 — verdict: <生の行 または なし> / findings: <0 件 | - [P…] 見出し列挙>`
  - `Codex 出力読み取り: 失敗 (理由: <stderr 先頭 1 行、または「stdout 空 / parse 不能」>)。stdout に見えた範囲のみで triage した`
  - `Codex 出力読み取り: 非起動 (理由: <起動記録の非対象または判定不能の内容>)`
- **Codex 失敗時の fallback (C6)**: [`docs/l2-workflow.md`](../../../docs/l2-workflow.md#codex-fallback-c6codex-token-枯渇--failure-時) に従い、1. stderr 分類 → 2. 重要 PR 判定（release 直前 / 大規模 refactor / 上表該当なら自動 fallback せず AskUserQuestion 3 択: Codex 復旧待ち [Recommended] / 主エージェント直接レビュー / abort）→ 3. 明確な失敗なら実行中の agent 自身が同一 focus で直接レビュー（別 subagent は起動しない）→ 4. 曖昧なら AskUserQuestion → 5. Step 6 に `Codex fallback notice` 必須記載。

### 5b. 摘出課題のトリアージ（握り潰し禁止、原則 (A)）

Step 3〜5a で洗い出した全課題をトリアージ表へ **必ず `F1`, `F2`（`FN` 形式）で採番** し、`(A)` / `(B)` / `(C)` のいずれかへ振り分ける（観察のみ・軽微だから無視は禁止、方針: [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §(A) PR 内修正優先 規約）。

- **(A) 本 PR 内で追加修正 (Recommended、既定)**: サイズ・軽微度・受け入れ条件直結性だけで (B) に逃がさない。
- **(B) 新規 issue 起票 (限定例外)**: standalone では「別領域・別機能」「大規模リファクタ」「外部依存調整」のいずれかに該当する場合のみ（`iterate-review` subagent mode では §G.2.1 の **3 条件 AND** が優先）。
- **(C) 既存 issue 追記 (限定例外)**: 同テーマの既存 open issue が存在する場合のみ。
- **reword ループ防止**: 前ラウンドの修正文そのものへの指摘は reword ではなく **削除 / SSoT へのポインタ化** を第一候補にし、reword を選んだ場合は PR 本文の Self-Test Report「実機検証」節に理由を 1 行残す（[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §(A) PR 内修正優先 規約、`tests/scripts/test_skill_reword_rule_refs.py` が pin）。

### 5c. 同種パターン全件 sweep 規約

**sweep root cause ((b))** を識別したら、見つかった N 箇所だけでなく同種パターンを全件 sweep して Step 5b 表へ転記する:

- **文字列パターン**: 原因ごとに独立した grep コマンド（sweep root cause 数 = grep コマンド数）を実行し、全 hit を表に載せる。
- **意味クラス**: 単一 grep で表せない欠陥（破壊的操作の述語が解決後同一性か / 外部入力の sandbox 検証 / パス絶対化）は、直接 write API と subprocess（`subprocess.run` / `Popen` / `Command::new`）の 2 層で呼び出し箇所を全列挙し、diff 外を含め 1 件ずつ述語を当てる。
- **mirror 元の検証**: 既存実装のコピー・移植（A → B → C）を見つけたら、最初の mirror 元の検証根拠まで遡って確認する。

### 6. レビュー報告出力

AskUserQuestion や `gh pr comment` は呼ばず、以下のテンプレートでレビュー報告を提示する:

````markdown
# Review Round N

- **前回差分 / 本 Round 新出**: <Round 2 以降のみ>

## ベース同期確認 (Step 2)

- **形式 (2.1)**: `baseRefName` = <name>
- **base 最新化と影響候補 (2.2–2.3)**: `mergeStateStatus` = <CLEAN / BEHIND>、影響候補 = <なし / [#N]>、同期判定 = <...>
- **並行 PR (2.4)**: <検出ゼロ / [#M ...]>

## 受け入れ条件チェック (一件ずつ)

| ID | 条件 | 実証 (diff / test / log) | 判定 |
| --- | --- | --- | --- |
| AC1 | <条件 1> | `path/to/file.py` / `test_xxx` / CI log | ○ / × / partial / n-a |

## ギャップ分析 (Step 5a)

- **カバレッジ / 観点 / エッジケース**: <具体箇所または「なし」>

## 摘出課題トリアージ (Step 5b)

| ID | 摘出内容 | 出所 | 処置 | 根拠 |
| --- | --- | --- | --- | --- |
| F1 | <具体的な課題> | 受け入れ条件 / CI / 5a / 5.0 / 5.1 / overview:consult / codex review | (A) / (B) / (C) | <分類根拠> |

（※ 摘出課題 0 件の場合のみ「該当なし」と明記して表を省略可）

## 1 行記録

- 並行 PR 確認: <検出ゼロ / 非該当（元 issue なし（孤立 PR）） / [#M ...]>
- code quality subagent 起動: <実施 (finding N 件 → Step 5b 表へ統合) / 非実施 (理由: 変更ファイルが全て docs/** または *.md)>
- 俯瞰レビュー: <実施 (手段/モデル: <使用した手段・モデル> / finding N 件 / 消化 M 件 / 残 K 件) / 非実施 (理由: ...)>
- 外部依存規約: <該当 (...) / 非該当 (理由: 本 PR に外部依存の DL / 取得なし)>
- パス契約: <該当 (...) / 非該当 (理由: パスの生成点・表示点に変更なし)>
- Codex review 起動: <対象 (...) / 非対象 (...) / 判定不能 (...)>
- Codex 出力読み取り: <成功 — verdict: <生の行 または なし> / findings: <0 件 | - [P…] 見出し列挙> / 失敗 (...) / 非起動 (...)>
- Codex fallback notice: <なし / docs/l2-workflow.md §Codex fallback の template>

## 検証推奨・判定

- **自動 (CI) / 手動検証**: <コマンド・手順>
- **判定**: <LGTM / 修正依頼 / ブロッカー>

[<session-id>]
````

### 7. 次のアクション提案（PR コメント投稿なし）

判定に応じて次のアクションを提示する:

- **(A) 修正依頼あり**: `iterate-review <PR番号>` で review-fix ループを実行
- **LGTM 候補（課題 0 件かつ受け入れ条件全件 `○` または代替根拠付き `n-a`）**: ユーザーが `gh pr merge <PR番号> --squash` → マージ後に `close-issue <issue番号>`（**`元 issue なし（孤立 PR）`** の場合は `close-issue` 不要）
- **スコープ逸脱・発散疑い**: `scope-guard`（AskUserQuestion の投げ先はユーザー Idios）

### 8. マージ後の事後レビュー (`MERGED` 時のみ)

`OPEN` 時にはスキップする。`MERGED` 時に呼ばれた場合は Step 3 を確認し、`enforce-acceptance-criteria` §「元 issue の抽出定義」で元 issue を特定して `close-issue <番号>` を案内する（**`元 issue なし（孤立 PR）`** なら省略）。

## 環境制約とフォールバック

- **§A 孤立 PR (`元 issue なし（孤立 PR）`)**: [`.agents/skills/enforce-acceptance-criteria/SKILL.md`](../enforce-acceptance-criteria/SKILL.md) §「元 issue が 0 件の PR の扱い」と同一手順を適用する。受け入れ条件表には `ID = —`・`条件 = 該当なし（元 issue なし（孤立 PR））`・`実証 = PR 本文の目的と差分・検証結果`・`判定 = n-a` の 1 行を置き、Step 3 補助チェック・Step 5・Step 5a・Step 5b を通常どおり実施する（PR 本文の目的に未達があれば Step 5b の `(A)` 指摘 `F1` として計上する）。
- **§B `enforce-acceptance-criteria` 実行不可**: 同 SKILL.md の手順を手動再現し、Step 6 冒頭に fallback 適用を明記する（`Closes` / `Fixes` / `Resolves` 不在チェックも省略しない）。
- **§C CI 未設定 / 意図的失敗**: CI 状況と PR 本文の手動検証ログ有無を明示し、無ければ **(A)** で追記を要求する。
- **§D doc-only PR の CI 波及検証**: パス・識別子・用語・フィールド名を変更した doc PR では、`.github/workflows/` やコード内参照への波及を grep 確認し、旧用語残存は Step 5c sweep を適用する。
- **§E 参照ファイル（バイナリ等）追加**: `gh pr diff --name-only` で実体を確認し、サイズ・次元・生成条件の PR 本文明記とロードテスト有無を確認する。
- **§F 束ね PR（元 issue 2 件以上）**: `enforce-acceptance-criteria` §「元 issue の抽出定義」で全 issue を列挙し、`<issue>-ACN` 採番で各 issue の受け入れ条件を独立に検証する。束ね合理性の記載が無ければ **(A)** で説明または分離を要求する。

### §G. Subagent invocation mode (`iterate-review` 経由)

呼び出しプロンプトに `__ITERATE_REVIEW_SUBAGENT_MODE__` が含まれる場合の動作契約:

- **G.2 動作差分**: AskUserQuestion（Step 2.3 / 2.4 / 5a Codex fallback）・Step 7・Step 8・`gh pr comment` は実行せず、base regression 影響候補や並行 PR 検出時は `## findings_table`（判断保留は `## ambiguous_judgments`）へ記載し、結果を final message の固定 5 セクションで返す。
- **G.2.1 自動分類規約**:
  1. 全 finding に `(A)` / `(A)*` / `(B)` / `(C)` と `F1, F2` ID を付与する（観察のみ・無視・対象外は parse error）。
  2. 既定は **(A)**（CI failure / latent error / 隣接 lint / 古い doc・API はすべて (A)）。
  3. **(B) は 3 条件 AND 必須**: `別領域・別機能` AND `1 セッション超の独立設計が必要` AND `本 PR 同梱で受け入れ条件検証が破綻`（1 つでも欠ければ (A)）。
  4. **(C)** は同テーマ既存 issue が存在する場合のみ。
  5. 迷う finding は処置列に `(A)*` と書き、`## ambiguous_judgments` に詳述する。
  6. **根拠列必須**: `(B)` は 3 条件 AND 該当根拠、`(C)` は既存 issue 番号を根拠列に必須記載する（`(A)` は簡潔な根拠）。
- **G.3 戻り値構造（順序固定 5 セクション）**:
  1. `## acceptance_criteria_status`（4 列表: `ID | 条件 | 実証 | 判定`。ID は `ACN` / 束ね PR は `<issue>-ACN` / 孤立 PR・条件なし issue は `—`。判定は **`○ / × / partial / n-a`** の 4 値のみ。subagent mode では `###` 小見出しを挟まず単一表にする）
  2. `## findings_table`（5 列表: `ID | 摘出内容 | 出所 | 処置 | 根拠`。ID は `F1, F2` 形式、全行に分類必須。0 件なら見出し + ヘッダ + 区切り行の 3 行のみ）
  3. `## ambiguous_judgments`（空でも見出し必須）
  4. `## recommendation`（`LGTM` / `fix-required` / `divergent`）
  5. `## meta`（`mergeStateStatus` / `並行 PR` / `CI status` / `code quality subagent 起動` / `俯瞰レビュー` / `Codex 出力読み取り` [verdict + 見出し必須] / `Codex fallback notice`）

## Red Flags

| 浮かんだ思考 | 現実 |
| --- | --- |
| 「受け入れ条件は大体満たしている」 | Iron Law 1 違反。`enforce-acceptance-criteria` で全項目に diff / test を対応付ける |
| 「軽微 / スコープ外だから言及不要」 | 握り潰し禁止（Iron Law 3）。全件を `FN` で Step 5b 表へ載せ (A)/(B)/(C) に分類する |
| 「`#1` や本文の `#N` をそのまま元 issue 扱いしよう」 | 誤抽出・無関係 issue 参照の原因。`enforce-acceptance-criteria` §元 issue の抽出定義 と `FN` 形式を使う |
| 「doc-only だから CI 波及や sweep は不要」 | §D 違反。パス・用語・識別子変更は CI・コードへの grep 波及確認が必須 |
| 「unit test 通過 = 手動検証不要」 | GPU / 長時間動画 / GUI は mock 不可。実機検証・`gui-eval` の証跡を確認する |
| 「見つかった N 箇所だけ直せばよい」 | 再発原因。Step 5c で同種パターンを全件 sweep する |
| 「レビューセッションで直接修正 / PR コメント投稿しよう」 | 責務分離違反。`Edit`/`commit`/`push`/`gh pr comment`/`gh issue close` はすべて禁止 |
