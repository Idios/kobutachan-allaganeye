---
name: iterate-review
description: "PR 作成後の review-fix ループを subagent dispatch で自動化する。`review-pr` を fresh subagent で実行し findings を構造化 return させ、主セッションが (A) 修正 / (B)(C) handoff / push / CI wait を行い、Step 5b 表が全ゼロまたは Round 5 / 発散検知まで繰り返す。収束時は summary コメント 1 個を投稿する。"
---

PR 作成後の review → fix → review ループを自動化し、収束時に summary コメントを 1 件投稿する。

## 起動経路・主要フロー

- **起動**: user 手動 (`iterate-review <PR#>`) または PR 作成セッションからの自走呼出（Iron Law 6 Pre-flight 通過後）。
- **フロー**: Step 0 Pre-flight → Step 1 初期化 → Step 2 Round N 実行（subagent dispatch → parse/validation → 記録照合 → Round summary → (A) 修正 / (B)(C) handoff → push + CI wait）→ Step 3 収束/発散/打ち切り判定 → Step 4 Final summary 投稿 → Step 5 LGTM 候補通知。

## 0. 要求 (contract、#1188)

本 skill が**保証する**のは次の 11 件である。発火点の機械検査は `tests/scripts/test_skill_record_verification.py` が本表を読んで行う。

| ID | 要求 | 発火行に含む語 |
| --- | --- | --- |
| R-I1 | round 記録の Codex 欄は、その round の meta の verdict と見出しをそのまま引用し、件数を見出しから数える | `verdict` / `生のまま引用` |
| R-I2 | Codex の全見出しを、表の行・根拠付き反証・引き継ぎ済みのいずれかに束縛する (部分掲載を許さない) | `見出し` / `束縛` |
| R-I3 | Codex 非起動は shortstat の実測値で理由を書き、条件 1 該当なら起動する | `git diff --shortstat` / `起動しなかった` |
| R-I4 | 同一 round の数値変化を PR 本文と完了コメントに追随する (対象 PR の追加分と台帳全体を区別) | `同じ round で` / `完了コメント` |
| R-I5 | 数値の公開は push 成功（GitHub の PR head OID と手元 HEAD の一致）後に行う | `PR head OID` / `headRefOid` |
| R-I6 | Pre-flight の Codex 出力を round の結果として再掲しない | `round の結果` / `再掲しない` |
| R-I7 | 実施しない手順は理由を 1 行、Step 2.3 の `- 記録:` と Final State に残す | `実施しない場合` / `理由を 1 行` |
| R-I8 | 過去 round を含め Codex の未処置見出しが 1 件でも残っていれば収束させない | `収束` / `未処置` |
| R-I9 | PR 本文の更新は close-issue §5c の共通 5 段手順を使う | `取得` / `再取得一致` |
| R-I10 | 収束は (A)/(B)/(C) 全 0 件かつ受け入れ条件全件実証済（代替根拠付き `n-a` 含む）を要する | `(A)/(B)/(C) all 0` / `全件実証済` |
| R-I11 | 収束は差分検証ゲートと収束ゲート（再現条件・副作用列挙・docs 同期・ID 単位トリアージ・記録行・不変条件・旧vs新・層間一致・OS境界・Codex最終レビュー・最終HEAD証拠・deferred の issue #・計画文書への波及立ち戻り）を満たす | `再現条件` / `副作用` / `docs 同期` / `ID 単位` / `記録行` / `差分検証` / `最終 HEAD` / `計画・波及` |

### 保証しないこと (本 skill が決めないもの)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| Codex の生成品質（指摘の内容そのものの正しさ） | 記録が meta に忠実であることだけを保証する（個別指摘の採否は (A)/(B)/(C) 分類と根拠付き反証で決まる） |
| `review-pr` 側の起動条件のしきい値制定 | しきい値の定義は `review-pr` が SSoT。実測値の当てはめは R-I3 で判定する |
| subagent の stdout 保存 | 保存機構は作らない（`docs/l2-workflow.md`）。`## meta` を基準として照合する |

### 用語 (記録の置き場)

| 名前 | 定義 (置き場) |
| --- | --- |
| round 記録の `- 記録:` 行 | Step 2.3 の Round summary に置く 1 行。同じ内容を Step 4 の Final State にも転記する |
| 完了コメント | 実装セッションが元 issue へ投稿した完了報告コメント。訂正は同じ issue へ追記する |
| verdict 行 / Codex 見出し | subagent の `## meta` の `Codex 出力読み取り` slot にある `verdict:` 行と `- [P…]` 行 |
| Pre-flight の Codex 出力 | PR 本文の Pre-flight 節にのみ書き、round 記録には残さない |
| shortstat | `git diff --shortstat origin/<base>...HEAD` の出力（file 数と insertions+deletions） |

## 手順

### Step 0: Pre-flight

```bash
gh pr view <PR番号> --json state,isDraft,headRefName,baseRefName,closingIssuesReferences,body
```

- `state == CLOSED` / `MERGED` → エラー終了。`isDraft == true` → AskUserQuestion 3 択（draft で進める / 解除待ち / abort）。
- 元 issue の特定は [`.agents/skills/enforce-acceptance-criteria/SKILL.md`](../enforce-acceptance-criteria/SKILL.md) §「元 issue の抽出定義」に従う（0 件なら **`元 issue なし（孤立 PR）`**）。base sync と並行 PR 確認は Step 2.1 の `review-pr` subagent に委譲する。

### Step 1: ループ初期化

`Round = 1`, `handoff_state = []` (`{topic, classification, issue_number, round}`), `findings_history = {}`, `divergence_counter = 0`。

### Step 2: Round N 実行

#### Step 2.1 Subagent dispatch

毎ラウンド **新しい fresh subagent** を起動し、`review-pr` を subagent mode で実行させる（規約: [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §subagent 起動規約 / §Codex fallback）。

prompt template（固定）:

````text
__ITERATE_REVIEW_SUBAGENT_MODE__

PR #<N> を `review-pr` skill でレビューしてください（subagent mode 特例を適用）:
1. Step 2.3 / 2.4 / 5a の AskUserQuestion・Step 7・Step 8・`gh pr comment` は SKIP。
2. 次の deferred topics および PR 本文 `<!-- iterate-review:deferred:start --> ... <!-- iterate-review:deferred:end -->` 内は exclude:
   <handoff_state 一覧、空なら "(なし)">
3. 元 issue の抽出は `enforce-acceptance-criteria/SKILL.md` §元 issue の抽出定義 のみに従い、受け入れ条件 ID は `AC1`, `AC2`（束ね PR は `<issue>-AC1`、孤立 PR は `—`）、全 finding ID は `F1`, `F2` (`FN` 形式) にする。
4. 分類規約は `review-pr` §G.2.1 に従う（全件 `(A)` / `(A)*` / `(B)` / `(C)` 必須、(A) 既定、(B) は 3 条件 AND 必須、観察のみ・無視は parse error）。
5. 戻り値は次の 5 セクション（順序固定、外側に markdown fence を付けない）で返す:

## acceptance_criteria_status
| ID | 条件 | 実証 | 判定 |
| --- | --- | --- | --- |
| AC1 | <元 issue の受け入れ条件> | `path` / `test_name` / CI job 名 | ○ |
（単一表とし `###` 小見出しは挟まない。判定は **`○ / × / partial / n-a`** の 4 値のみ。`元 issue なし（孤立 PR）` または `## 受け入れ条件` 節が無い issue は `ID = —` の 1 行を置き、条件列に `該当なし（元 issue なし（孤立 PR））` 等、実証列に代替根拠、判定列に `n-a` を書く）

## findings_table
| ID | 摘出内容 | 出所 | 処置 | 根拠 |
| --- | --- | --- | --- | --- |
（0 件なら見出し + ヘッダ + 区切り行の 3 行のみ。Codex 由来は出所列に `codex review`）

## ambiguous_judgments
（空なら見出しのみ）

## recommendation
<LGTM / fix-required / divergent>

## meta
- mergeStateStatus: <CLEAN/BEHIND/...>
- 並行 PR: <検出ゼロ / 非該当（元 issue なし（孤立 PR）） / [#X handled]>
- CI status: <green/failing/pending>
- code quality subagent 起動: <実施 (...) / 非実施 (...)>
- 俯瞰レビュー: <実施 (...) / 非実施 (...)>
- Codex 出力読み取り: <成功 — verdict: <生の行 または なし> / findings: <0 件 | - [P…] 見出し列挙> | 失敗 (理由: <1 行>、stdout の範囲のみで triage) | 非起動 (理由: 条件1 touched <N> file / <M> lines・条件2 再発 root cause <K> 件・条件3 core 変更対象ファイル 該当 0 | 変更ファイル一覧の取得が打ち切られ起動判定ができない)>
- Codex fallback notice: <なし / docs/l2-workflow.md §Codex fallback の template>
````

#### Step 2.2 Findings parse + 握り潰し防止 validation

以下 8 項目のいずれかに違反したら **parse error**（1 度目は欠陥を明示して subagent 再 dispatch、2 度目は AskUserQuestion で手動トリアージ or abort）:

1. **表形式と分類**: `## findings_table` の非空行は見出しまたはパイプ始まりの表行のみ（自由文 `なし` 等は NG）。データ行はすべて `(A)` / `(A)*` / `(B)` / `(C)` を持ち、`(A)*` は `## ambiguous_judgments` へ詳述する。`handoff_state` 既登録 topic の再出現は parse error（item 8 束縛用の `→ 引き継ぎ済み (issue: #<N>, Round: <R>)` 行のみ例外）。
2. **(B) 根拠**: `(B)` 行は rationale 列に 3 条件 AND（別領域・別機能 AND 1 セッション超 AND 受け入れ条件検証破綻）の根拠があること。
3. **禁止語**: `## findings_table` と `## ambiguous_judgments` に「無視」「観察のみ」「スコープ対象外」を単独本体とする行が無いこと（`## meta` は対象外）。
4. **必須 5 セクション**: `## acceptance_criteria_status` / `## findings_table` / `## ambiguous_judgments` / `## recommendation` / `## meta` がすべて存在すること。
5. **受け入れ条件の未達連動**: `## acceptance_criteria_status` に `×` または `partial` の行があれば、対応する `(A)` finding が `## findings_table` にあること（`○` / 代替根拠付き `n-a` は実証済扱い）。
6. **(A) 強優先**: CI failure / latent issue / 隣接 lint / 古い API・doc 記述が `(A)` 以外に分類されていないこと。
7. **`## meta` の `Codex 出力読み取り` 行**: `成功`（verdict 行 + 見出し必須）/ `失敗 (理由: ...)` / `非起動 (理由: ...)` で始まること。`非起動` 理由に `single root cause`、`non-L1-core`、または直前に `再発` の無い裸の `root cause` を含まないこと。
8. **Codex 見出しの束縛** (#1188): その round の `Codex 出力読み取り` 行にある `- [P…]` 見出しの各々が、対応する `codex review` 由来データ行、`→ 反証 (根拠: ...)`、または `→ 引き継ぎ済み (issue: #<N>, Round: <R>)`（`handoff_state` と topic・issue・round 一致）のいずれかに literal 部分一致で結び付いていること（1 件でも未束縛なら parse error）。**本行が発火点** [R-I2]。

#### Step 2.3b 記録の実測照合 (#1188、Step 2.3 提示前に実施)

- round summary には、Codex を起動した round の **verdict** 行と `- [P…]` の見出しを**生のまま引用**し、件数は見出し行から数える（「NO FINDING」等の要約に置換しない。反証した finding は `→ 反証 (根拠: ...)` と記す）。**本行が発火点** [R-I1]。
- **Codex を起動しなかった** round は、理由を `git diff --shortstat origin/<base>...HEAD` の実測値付きで書き、controller が実測照合して未実測や条件 1 該当の非起動なら parse error として再 dispatch する。**本行が発火点** [R-I3]。
- round で数値（accept 件数・diff 行数等）が変わった場合は、Step 2.4 の commit 後・Step 2.7 の push 成功後に、**同じ round で** PR 本文と**完了コメント**を追随する。公開は `gh pr view <PR#> --json headRefOid` で **PR head OID** と手元 HEAD の一致を確認した後にのみ行い（取得不能・不一致なら両方の公開を止め、`(A)` 0 件で push しない round でも同じ確認を行う）、対象 PR 追加分と台帳全体の集計単位を区別する（曖昧なら AskUserQuestion、PR 本文編集は close-issue §5c の共通 5 段）。片側のみ成功した部分成功時は round を閉じず重複確認のうえ失敗側のみ再試行し、過去 round の未追随を検出した場合は `- 記録:` に `遅延: Round N 分` と書く。**本行が発火点** [R-I4] [R-I5]。
- **Pre-flight** の Codex 出力を **round の結果**として**再掲しない**（Pre-flight finding は PR 本文の Pre-flight 節のみに置く）。**本行が発火点** [R-I6]。
- 上記のいずれかを実施しない場合（Codex 非起動・数値変化なし等）は、実施しない場合の理由を 1 行、Step 2.3 の `- 記録:` 行と Step 4 の Final State に残す（該当しない項目は「なし」）。**本行が発火点** [R-I7]。

#### Step 2.3 Round summary AskUserQuestion (1 round 1 回)

```text
Round N findings:
- (A): <件数> / (B): <件数> / (C): <件数>
- 受け入れ条件 (Step 3): <全 ○ / n-a / partial・× あり>
- ambiguous_judgments: <件数>
- Codex (Round N): <meta の状態語と verdict / 見出しをそのまま引用>
- 記録: <shortstat 実測値 (起動 round は対象外) / 数値追随 / 非実施理由 / Pre-flight 非掲載理由>

選択: (i) proceed (Recommended、ambiguous なし時) / (ii) abort
```

- `ambiguous_judgments` がある場合は追加 AskUserQuestion で確認する（最大 4 問/call）。
- **scope 拡大誘導の禁止 (#732)**: subagent が `(B)` または re-run を推奨した finding に対し、controller が独自に「本 PR 内修正（scope 拡大）」を選択肢へ追加しない。scope 拡大が本当に必要と感じた場合は先に `scope-guard` を呼ぶ。

#### Step 2.4 (A) findings 修正

1. 影響範囲を確認し、未記載の波及が見つかった場合は **修正前に計画文書（波及ログ）へ立ち戻って追記** する（`impact-converge`）。
2. 失敗テスト先行（`test-driven-development`）で修正する。
3. path 別ローカルチェック（[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §PR 作成 path 別自動チェック、Markdown は `bash scripts/check-markdownlint.sh` と [`docs/markdownlint-guide.md`](../../../docs/markdownlint-guide.md) §典型的な lint violation）および差分検証（`review-pr` Step 5.2 と同内容）を実行する。
4. 1 round = 1 commit（`fix(round-N): <要約> (Refs #<元 issue>)`）でまとめる。

#### Step 2.5 / 2.6 (B)(C) handoff と PR 本文 deferred ブロック更新

- **(B) 新規 issue 起票**: 3 条件 AND を再確認し（1 つでも欠ける場合は `(A)` へ再分類して Step 2.4 へ戻す）、3 件以上なら Iron Law 2 で AskUserQuestion 確認、2 件以下なら `create-task` で起票して `handoff_state` へ追加する。
- **(C) 既存 issue 追記**: `gh issue comment <既存 issue#> --body-file -`（HEREDOC）で追記し `handoff_state` へ追加する。
- **PR 本文 deferred ブロック更新**: 本文の更新は **close-issue §5c の共通 5 段**（取得 → 対象行だけの diff → 非空 → edit 直前の再取得一致 → edit 直後の再取得一致）をそのまま使う。**本行が発火点** [R-I9]。

  ```markdown
  <!-- iterate-review:deferred:start -->
  ## Deferred Findings (managed by iterate-review)

  - [B] Round 1: <topic 50 字以内> → deferred-to: #<issue#> (新規)
  - [C] Round 2: <topic> → deferred-to: #<issue#> (既存)
  <!-- iterate-review:deferred:end -->
  ```

#### Step 2.7 Push + CI wait

順序固定: `git push origin <head-branch>` → `gh pr view <PR番号> --json headRefOid` と手元 HEAD 一致確認 → Step 2.3b 数値追随 → `timeout 900 gh pr checks <PR番号> --watch`（15 分超なら AskUserQuestion 3 択: 30 分延長 / CI 無視で次 round / abort）。CI failure は次 round の `review-pr` Step 4 が拾う。

### Step 3: 収束 / 発散 / 打ち切り判定

#### Step 3.1 収束 (success path)

- **(A)/(B)/(C) all 0** かつ `## acceptance_criteria_status` が **全件実証済**（`×` / `partial` ゼロ）→ Step 4 へ。**本行が発火点** [R-I10]。
- 過去 round を含め Codex の未処置見出しが 1 件でも残っていれば収束させない（データ行・反証・引き継ぎ済みのいずれかに全件束縛）。**本行が発火点** [R-I8]。

#### 収束ゲート (`AGENTS.md` §レビュー収束の定義)

(A)/(B)/(C) 0 件でも、修正群が以下をすべて満たすまで収束させない:

- **再現条件の再現**: 修正はレビューが示した元の再現手順で `修正前 fail / 修正後 pass` を実測する（代理物のテスト禁止）。
- **挙動変更の副作用列挙**: 既定以外の入力（短い/長い前後秒数、手動範囲、`--window`、複数試合、GUI）で副作用を列挙して試す。
- **docs / help / CHANGELOG 同期**: ユーザーに見える変化を help / `docs/cli-spec.md` / `docs/output-spec.md` / `docs/ui-interaction-spec.md` / README / quickstart / CHANGELOG に同じ PR で反映する。
- **ID 単位のトリアージ**: 全 finding ID（P3 含む）を fixed / deferred(#) / won't-fix(理由) に振り分け、行を消さない。
- **記録行**: PR 本文に `収束ゲート: 再現 <実測> / 差分検証 <旧vs新・層間一致・OS境界> / docs <更新先> / ID トリアージ <fixed|deferred(#)|won't-fix(理由)>` を置く。
- **計画・波及の収束**: 修正中に見つかった波及は計画文書（または最小 5 行の軽量変更メモ）へ立ち戻って追記してから修正・テストし、未処理波及 0 件で収束していること（`impact-converge`、PR 本文に `計画・波及収束:` 行、純粋な誤字修正のみ `影響確認: 影響なし（純粋な誤字修正）`）。
- **差分検証**: 不変条件の維持 / 旧 vs 新の差分実測 / 層間一致 / OS 境界の実挙動 / 最終 diff の Codex adversarial-review / 最終 HEAD での PR 数値再計測 / deferred の issue 番号。

**再現条件・副作用・docs 同期・ID 単位・記録行・差分検証・最終 HEAD・計画・波及の全項目を満たすまで収束させない。本行が発火点** [R-I11]。

#### Step 3.2〜3.4 発散検知・ラウンドキャップ

- **発散検知**: `(A)` 件数が前 round から減らない（`>=`）ごとに `divergence_counter++`、減少で 0 リセット。`counter == 3` または **Round 5 未収束**で user gate 2 択（(i) PR 破棄＋scope 再構成 [Recommended] / (ii) abort して手動介入。残 `(A)` を別 issue 化して merge する選択肢は置かない）。
- **reword ループ遮断 (#1112)**: 前ラウンドの修正文そのものへの指摘は reword ではなく **削除 / SSoT へのポインタ化** を第一候補とする（[`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §(A) PR 内修正優先 規約、`tests/scripts/test_skill_reword_rule_refs.py` が pin）。reword を選んだ場合は PR 本文の Self-Test Report「実機検証」節に理由を 1 行残し、Step 4 の Final summary に件数を記録する。

### Step 4: Final summary comment

AskUserQuestion 3 択（投稿する [Recommended] / 微調整して投稿 / skip 投稿）で承認を得てから、HEREDOC（`gh pr comment <PR#> --body-file -`）で 1 件だけ投稿する（指摘番号は `F1`, `F2` の **`FN` 形式** を使用）:

`````markdown
# iterate-review Summary

PR は <R> ラウンドの review-fix で収束。全 findings 解消完了。

## Findings by Round

| Round | (A) | (B) | (C) | 主な topic |
| --- | --- | --- | --- | --- |
| 1 | <n> | <n> | <n> | <要約> |
| <R> | 0 | 0 | 0 | 収束 |

## Resolutions

### (A) PR 内修正
- Round <R> F<n>: `path` <topic> → `<commit SHA[:7]>`

### (B) 別 issue 起票 / (C) 既存 issue 追記
- Round <R>: <topic> → #<issue#> (<新規 / 追記>)

## Final 受け入れ条件 (acceptance criteria)

| ID | 条件 | 実証 | 判定 |
| --- | --- | --- | --- |
| AC1 | <条件> | `path` / `test_name` / CI log | ○ / n-a |

## Final State

- CI: green (`<SHA[:7]>`) / 受け入れ条件: 全 ○ (または代替根拠付き n-a)
- (A) 残: 0 / (B) handoff: <#N or なし> / (C) handoff: <#M or なし>
- reword ループ対策: 削除 / ポインタ化 <n> 件 / reword <n> 件
- 並行 PR: <検出ゼロ / [#X]> / base sync: <CLEAN / 取り込み済み>
- 記録: <各 round の `- 記録:` 要約>

## Codex 出力読み取り (#949)

- Round <N>: <成功 / 失敗 (理由) / 非起動 (理由)> — verdict 行と `- [P…]` 見出しを生のまま引用

## Codex fallback notice

- (なし / 該当時は `docs/l2-workflow.md` §Codex fallback の template)

[<session-id>]
`````

### Step 5: 次の handoff

「LGTM 候補です。`gh pr merge <PR番号> --squash` で merge し、マージ後は `close-issue <issue番号>` で実測再検証のうえ手動クローズしてください」と提示する（本 skill で merge / close は実行しない）。

## 環境制約・Red Flags

- **孤立 PR (`元 issue なし（孤立 PR）`)**: `review-pr` §A を継承し、判定記号 `n-a` + 代替根拠で処理する。
- **session crash mid-loop**: 会話状態が切れても PR 本文の deferred block と残 commit から再開できる。
- **禁止行動**: Round 6 以降の続行 / per-finding コメント投稿 / `LGTM` 二重投稿 / 残 `(A)` を別 issue へ逃がして merge / subagent 分類を user gate なしで勝手に覆す / `#1` 等の bare 番号で無関係 issue 参照を作る。
