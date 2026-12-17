---
name: iterate-review
description: PR 作成後の review-fix ループを subagent dispatch で自動化する。`review-pr` を fresh subagent で実行し findings を構造化 return させ、主セッションが (A) 修正 / (B)(C) handoff / push / CI wait を行い、Step 5b 表が全ゼロまたは Round 5 / 発散検知まで繰り返す。収束時は summary コメント 1 個を投稿。`review-pr` の per-finding comment 投稿は本 skill が代替する形で廃止する。

---

PR 作成後の review → fix → review ループを自動化する。指定された PR をレビューと修正のループで収束させ、最終的に summary コメントを投稿する。

## 起動経路 (2 系統)

- **user 手動**: `iterate-review <PR#>` を Idios が直接 invoke
- **agent 自動**: PR 作成セッション (= 実装した主セッション) が PR 作成完了直後に `iterate-review <PR#>` を skill として自走呼出。Iron Law 6 Pre-flight 通過後に呼ぶ前提

## 主要フロー (overview)

1. Step 0: Pre-flight (PR open / draft / state 確認のみ。base sync は subagent dispatch 内 review-pr Step 2 に委譲)
2. Step 1: ループ初期化 (Round=1, handoff_state=[], findings_history={}, divergence_counter=0)
3. Step 2: Round N 実行 (subagent dispatch → parse → AskUserQuestion → fix/handoff → push → CI wait)
4. Step 3: 判定 (収束 / 発散 / 打ち切り)
5. Step 4: Final summary comment (HEREDOC で投稿、AskUserQuestion 3 択で承認)
6. Step 5: LGTM 候補通知 (user merge → close-issue handoff)

詳細仕様: [docs/superpowers/specs/2026-05-10-iterate-review-and-review-pr-redesign.md](../../../docs/superpowers/specs/2026-05-10-iterate-review-and-review-pr-redesign.md)

## 0. 要求 (contract、#1188)

本 skill が**保証する**のは次の 9 件だけである。各行は「round の記録に残す義務」であり、
手順本文で自己標識と要求 ID を併記した行がその実装点である。発火点の機械検査は
`tests/scripts/test_skill_record_verification.py` が**本表を読んで**行うので、
**発火行に含む語の正は本表の第 3 列**である (本文の言い回しを変えるときは本表の語も同時に直す。
test 側に語を複製しない)。

| ID | 要求 | 発火行に含む語 |
| --- | --- | --- |
| R-I1 | round 記録の Codex 欄は、その round の meta の verdict と見出しを逐語引用し、件数を見出しから数える | `verdict` / `生のまま引用` |
| R-I2 | Codex の全見出しを、表の行・根拠付き反証・引き継ぎ済みのいずれかに束縛する (部分掲載を許さない) | `見出し` / `束縛` |
| R-I3 | Codex 非起動は shortstat の実測値で理由を書き、条件 1 該当なら起動する | `git diff --shortstat` / `起動しなかった` |
| R-I4 | 同一 round の数値変化を PR 本文と完了コメントに追随する (対象 PR の追加分と台帳全体を区別) | `同じ round で` / `完了コメント` |
| R-I5 | 数値の公開は push 成功（GitHub の PR head OID と手元 HEAD の一致）後に行う | `PR head OID` / `headRefOid` |
| R-I6 | Pre-flight の Codex 出力を round の結果として再掲しない | `round の結果` / `再掲しない` |
| R-I7 | 実施しない手順は理由を 1 行、Step 2.3 の `- 記録:` と Final State に残す | `実施しない場合` / `理由を 1 行` |
| R-I8 | 収束判定は findings 0・受け入れ条件全実証・Codex 見出し全処置の 3 条件すべて | `収束` / `未処置` |
| R-I9 | PR 本文の更新は close-issue §5c の共通 5 段手順を使う | `取得` / `再取得一致` |
| R-I10 | 収束は findings 0・受け入れ条件全実証・Codex 見出し全処置の 3 条件すべて | `(A)/(B)/(C) all 0` / `全件実証済` |
| R-I11 | 収束は差分検証ゲートと収束ゲート（再現条件・副作用列挙・docs 同期・ID 単位トリアージ・記録行・不変条件・旧vs新・層間一致・OS境界・Codex最終レビュー・最終HEAD証拠・deferred の issue #・計画文書への波及立ち戻り）を満たす | `再現条件` / `副作用` / `docs 同期` / `ID 単位` / `記録行` / `差分検証` / `最終 HEAD` / `計画・波及` |

### 保証しないこと (本 skill が決めないもの。**成果物を変える不明点はここに入れない**)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| Codex の生成品質（指摘の内容そのものの正しさ） | 記録が meta に忠実であることだけを保証する。**個別指摘の採否は in-contract**（(A)/(B)/(C) の分類と根拠付き反証で決まる） |
| `review-pr` 側の起動条件の**しきい値の制定**（値そのもの） | しきい値の定義は `review-pr` が SSoT。**実測値をしきい値に当てはめる判定は in-contract**（R-I3。条件該当なら再 dispatch） (#1207) |
| subagent の stdout の保存 | 保存機構は作らない (`docs/l2-workflow.md`)。記録は `## meta` を正とし、literal で照合できる範囲で検査する |

> 上記以外の不明点は **in-contract** として扱う。例: 同時更新時の公開停止、PR 本文の部分成功、
> 見出し比較の正規化、引き継ぎ済みの照合、数値の単位判定、**個別指摘の採否**、
> **しきい値の実測値への適用**は、すべて本節の規則 (R-I2 / R-I3 / R-I4 / R-I5 / R-I9) で決まるので**除外にしない**。

### 用語 (記録の置き場。ここで閉じる)

以下は本文の随所で参照する名前である。**置き場をここで 1 回だけ定め、他節は名前で使う**
(同じ事実を 2 spot に書かない)。

| 名前 | 定義 (置き場) |
| --- | --- |
| round 記録の `- 記録:` 行 | Step 2.3 の Round summary に置く 1 行。同じ内容を Step 4.2 の Final State にも転記する |
| 完了コメント | 実装セッションが元 issue へ投稿した完了報告コメント (`gh issue view <issue> --comments` で `<session-id>` を含む最新コメント)。訂正は同じ issue へ**追記**する (PR には書かない) |
| verdict 行 | subagent の `## meta` の `Codex 出力読み取り` slot にある `verdict:` 行。stdout に複数段落があっても、記録に使うのはこの行だけ |
| Codex 見出し | 同じ slot の `- [P…]` で始まる行 (literal をそのまま引用する) |
| Pre-flight の Codex 出力 | PR 本文の Pre-flight 節にだけ書く。round の記録には**残さない** (再掲の入口を作らない) |
| shortstat | `git diff --shortstat origin/<base>...HEAD` の出力 (file 数と insertions+deletions) |

## 手順

### Step 0: Pre-flight

PR の状態を確認し、ループ可能か判定する。

```bash
gh pr view <PR番号> --json state,isDraft,headRefName,baseRefName,closingIssuesReferences
```

判定:

- `state == CLOSED` または `state == MERGED` → 「ループ対象外」エラー終了
- `isDraft == true` → AskUserQuestion 3 択 (draft でも進める / draft 解除を待つ / abort)
- それ以外 (state == OPEN + isDraft == false) → Step 1 へ

#### Base sync + 並行 PR 確認

base 最新化 + 直近マージ PR + 並行 worktree PR 重複確認は `review-pr` Step 2 を踏襲。本 skill では `review-pr` Step 2 へリンクし、subagent dispatch (Step 2.1) 内で実行されることに依拠して再掲しない。Pre-flight 段階では `gh pr view` の取得のみで十分。

### Step 1: ループ初期化

会話 context 内で以下を保持:

- `Round = 1`
- `handoff_state = []` (要素: `{topic, classification, issue_number, round}`)
- `findings_history = {}` (key: round 番号, value: Step 5b 表)
- `divergence_counter = 0`

### Step 2: Round N 実行

#### Step 2.1 Subagent dispatch

`Agent` tool (subagent_type: `general-purpose`) で fresh subagent を spawn。**毎ラウンド新しい subagent** を起動 (context 汚染回避)。

> **subagent 起動規約**: 本 dispatch は [`docs/l2-workflow.md` §subagent 起動規約](../../../docs/l2-workflow.md#subagent-起動規約-746-phase-c--741-task-5-教訓) に準拠する。`__ITERATE_REVIEW_SUBAGENT_MODE__` marker + `(A)*` / ambiguous_judgments の自己申告 (下記 prompt template の item 6 / 7) で HARD-GATE (Stop conditions / 独断 fix 禁止) を担保する。controller (本 skill) が Step 2.2 validation で「無視 / 観察のみ / スコープ対象外」キーワード単独行を parse error とすることで、subagent の独断 fix 倍数を 0 に抑える。F6 / F7 と同型の事象を再発させない。
>
> **Codex fallback (C6)**: subagent が `review-pr` 内で Codex review (tier 1 = `codex` CLI 直接呼び出し `codex review "<focus + diff 指示>"`。§Codex 運用、`docs/l2-workflow.md` §Step 5 の invocation path (3-tier、#795) 参照) を実行して fail した場合は [`docs/l2-workflow.md` §Codex fallback](../../../docs/l2-workflow.md#codex-fallback-c6codex-token-枯渇--failure-時) の手順に従い、**レビューを実行している subagent 自身が直接レビューする**（別 subagent は spawn しない。同一 model で bias が変わらず、入れ子 dispatch は実行環境依存のため）。Final summary comment (Step 4) に「Codex fallback notice」を必須記載 (Iron Law 5 整合)。**Step 2.3 の per-round Round summary AskUserQuestion ではなく、収束時に 1 回投稿する Step 4 の summary comment を指す。**
>
> **Codex 出力の読み取り (#949→#1043 で `codex` CLI に統合)**: Codex review が exit 0 で完了した場合、subagent は `review-pr` §「Codex 出力の読み取り」に従い **`codex review` の stdout を finding として読む** (旧 companion script の `status` / `result` / job id 追跡機構は廃止済)。stdout に見えた分だけ triage するのではなく、stdout 全体を読む。exit 0 でも stdout が空 / parse 不能なら「応答異常」として fallback 手順に従う。subagent は下記 prompt template item 7 の `## meta` に `Codex 出力読み取り` 行として申告し、controller はそれを Step 4 の Final summary へ転記する。**fallback ではないので Codex fallback notice とは別行**。

prompt template (固定):

````text
__ITERATE_REVIEW_SUBAGENT_MODE__

PR #<N> を review してください。`review-pr` skill を invoke しますが、以下の特例を必ず適用してください:

1. Step 6 / Step 7 の AskUserQuestion / `gh pr comment` 投稿 を SKIP
2. Step 5b トリアージ表を markdown 表形式で final message に含める
3. 以下の deferred topics は findings から exclude:
   <handoff_state を箇条書き、空なら "(なし)">
4. PR body の `<!-- iterate-review:deferred:start --> ... <!-- iterate-review:deferred:end -->` ブロック内 topics も exclude
5. Step 3 の受け入れ条件逐条検証結果 (`enforce-acceptance-criteria`) も final message に含める
6. **(A) 強優先方針 + 握り潰し禁止**:
   - **すべての finding に必ず分類 (A) / (A)* / (B) / (C) のいずれかを付与** (`(A)*` は ambiguous case の cross-reference 記法)
   - **指摘は原則すべて PR 内対応 (Iron Law 1 担保)**: 観察コメントのみ / スコープ対象外と自己判断 / 軽微だから無視 は **すべて NG** (parse error として orchestrator が再 dispatch)
   - **(A) を最優先**: CI failure / latent type error / 隣接ファイル lint 違反 等は全部 (A)
   - **(B) は厳格 3 条件 AND 必須**: `別領域・別機能` AND `1 セッション超の独立設計が必要` AND `本 PR 同梱で受け入れ条件検証が破綻`。**サイズ単独 / scope-out 単独 / 受け入れ条件直結性単独では (B) 化不可**
   - **(C) は同テーマ既存 issue が存在する場合のみ**
   - 判定に迷う finding は `(A)*` と記載し、ambiguous_judgments に詳述する (`ambiguous` 単独記載は禁止。`(A)*` が正式記法 = §G.2.1 item 5 準拠)
7. final message は以下の構造で return する。**下の ```markdown fence は提示のためのもので、return には含めない** (fence 込みで返すか裸で返すかが割れると、セクション終端の判定まで揺れる):

   ```markdown
   ## acceptance_criteria_status
   | # | 条件 | 実証 | 判定 |
   | --- | --- | --- | --- |
   | 1 | <元 issue の受け入れ条件を逐語> | `path:line` / `test_name` / CI job 名 | ○ |
   <条件 1 件につき 1 行。判定は **○ / × / partial の 3 値のみ** (他の記号を使わない)。
    **受け入れ条件がゼロになる原因は 2 通りあり、どちらもセクションを空にせず 1 行を置く**
    (原因の分岐を数えずに定型文を 1 つしか置かないと、書かれていない分岐で実行者が文言を発明する):

    **表の 4 列すべてに値を与える** (列を一部だけ指定した定型は、指定されていない列で実行者が発明する):

    | 原因 | `#` 列 | 条件列に書く literal | 実証列 | 判定列 |
    | --- | --- | --- | --- | --- |
    | issue はあるが `## 受け入れ条件` 節が無い | `1` | `受け入れ条件なし (issue に \`## 受け入れ条件\` 節が存在しない)` | 代替判定根拠 | `○` |
    | PR に紐づく issue が無い (孤立 PR、`review-pr` §A fallback) | `1` | `受け入れ条件なし (PR に紐づく issue が存在しない = 孤立 PR、§A fallback 適用)` | 代替判定根拠 | `○` |

    実証列は「代替判定根拠」という説明ではなく **列挙された形のいずれか**で埋める —
    `PR 本文 §<節名> ↔ <path:line 範囲>` / `CI green (<job 名>)` / `Step 5 doc 整合性 OK` /
    `Step 5a ギャップ分析 finding 0` を `/` で連ねる。**本質的に PR ごとに変わるセルは
    literal ではなく「選べる形の集合」で与える** — 説明語だけ置くと実行者が散文を発明する。**この 3 値が本 skill 全体の正**で、
    controller 側の Round summary (Step 2.3) と Final summary (Step 4.2) も同じ記号を使う —
    `✓` 等の別記号を view ごとに使うと写像規則が必要になり、片方の view にだけ
    「他の記号を使わない」と書いた形は、書かれていない view を緩いと読ませる抜け道になる。
    受け入れ条件を持たない issue なら、判定列 `○` の 1 行に
    「受け入れ条件なし (issue に `## 受け入れ条件` 節が存在しない)」と書く — セクションは空にしない>

   ## findings_table
   | # | 摘出内容 | 出所 | 処置 | 根拠 |
   | --- | --- | --- | --- | --- |
   <finding 1 件につき 1 行。**ゼロ件なら見出し + ヘッダ行 + 区切り行の 3 行だけを返し、
    データ行を 1 行も書かない** — literal の正は Step 2.2 §「findings ゼロ件の記法」。
    空でもセクション自体は必須記載 (ambiguous_judgments と同じ規約)。
    出所列の値は自由文でよいが、Codex review 由来は必ず `codex review` と書く (Step 2.2 item 8 がこの値を見る)>

   ## ambiguous_judgments
   - <subagent が auto 判断できなかった点を 1 件 1 行。**空なら箇条書き行を 1 行も書かず、見出しだけを残す**
     (findings_table のゼロ件がデータ行 0 行なのと対応する。`- (なし)` のような自由文は書かない)>

   ## recommendation
   <LGTM / fix-required / divergent。決定規則: findings_table のデータ行が 0 行 かつ
    受け入れ条件が全件実証済なら `LGTM` / findings が 1 件以上なら `fix-required` /
    同一 topic が round を跨いで再出現しているなら `divergent`。
    **収束判定は controller が findings 件数で行う** (Step 3.1) ため、本フィールドは
    controller の判定を上書きしない — 食い違ったら controller 側が正>

   ## meta
   - mergeStateStatus: <CLEAN/BEHIND/...>
   - 並行 PR: <検出ゼロ / [#X handled]>
   - CI status: <green/failing/pending>
   - Codex 出力読み取り: <成功 / 失敗 (理由: <1 行>、stdout の範囲のみで triage) / 非起動 (理由: <起動記録の非対象 (3 条件の実測値) または 判定不能 (fail-closed)>)>
        <成功の書式: `成功 — verdict: <生の行> / findings: <0 件 | - [P…] の見出しを生のまま列挙>`。複数行になる見出しはこの slot の直後にインデントして続け、別 slot を新設しない。反証した finding は `→ 反証 (根拠: ...)` と記す>
     <非起動 の理由は `review-pr` を読まずとも書けるよう、代表形をここに置く:
      `条件1 touched <N> file / <M> lines・条件2 再発 root cause <K> 件・条件3 core 変更対象ファイル 該当 0`
      (判定不能 由来なら `変更ファイル一覧の取得が打ち切られ起動判定ができない`)>
   ```

8. **Codex review を起動した場合は、finding を `review-pr` §「Codex 出力の読み取り」の手順で読む（subagent は stdout 全体を読む）。controller に渡すのは `## meta` の `Codex 出力読み取り` slot だけとし、controller は stdout を保存しない（Step 2.3b と `docs/l2-workflow.md` §Codex 出力の読み取り に従う）。** `## meta` の `Codex 出力読み取り` 行は**省略不可**で、`失敗` と `非起動` は**理由も必須** (省略はいずれも parse error)。`非起動` の理由には `review-pr` の「起動記録 (該当時 / 不該当時とも必須)」の**非対象行または判定不能行**の内容を畳んでよい (#1063。どちらを畳んだかは理由の形で区別する) — **この行以外に Codex 関連の slot を新設しない**
````

#### Step 2.2 Findings parse + 握り潰し防止 validation

Agent tool の戻り値 markdown から `## findings_table` セクションの表行を抽出。各行を `{round, n, finding, source, classification, rationale}` として `findings_history[round]` に蓄積。

#### findings ゼロ件の記法 (#995)

**ゼロ件は例外ではなく通常経路である** (§4.1 が「Round 1 で 0 findings (即収束)」を想定ケースとして
扱っている)。記法を定義しないと実行者ごとに割れ、正しい return が parse error 扱いになる。

**正 — この 3 行をそのままコピーして返す** (`## findings_table` の literal はここ 1 箇所だけが正。
Step 2.1 prompt template item 7 の記述もこのブロックを指す — **行番号ではなく名前で参照する**):

```markdown
## findings_table
| # | 摘出内容 | 出所 | 処置 | 根拠 |
| --- | --- | --- | --- | --- |
```

**区切り行 (`| --- | ... |`) は必須**で、**データ行として数えない**。区切り行が無いと GFM の表として
成立せず、「markdown 表形式で返せ」という要求 (Step 2.1 の subagent 契約) と矛盾する。
Step 4.2 の summary テンプレートも区切り行を**持っている**。**ここで揃えるのは「区切り行の有無」という軸だけ**で、
区切り行の字面 (`| --- |` と `|---|` のパディング差) は揃えていない。

誤りの形と、それを落とす validation item:

| 誤った return | 落ちる item |
| --- | --- |
| `\| - \| なし \| - \| - \| - \|` のようなプレースホルダ **データ行** | **item 1** (処置列が `(A)` / `(A)*` / `(B)` / `(C)` のいずれでもない) |
| `なし` / `N/A` / `該当なし` 等の**自由文**をセクション本文に置く | **item 1** (`\|` で始まらない非空行は表行として読めないため。下記 item 1 の後半を参照) |
| `## findings_table` セクション**自体を省く** | **item 4** (必須セクションの存在検査。ゼロ件とセクション欠落は別事象で、セクションが無い return は「表を作り忘れた / 別書式で返した」と区別できない) |

> **記録義務は分岐を網羅する** (`review-pr` §「起動記録」、#945)。異常系・非ゼロ件だけに定型を
> 用意すると、正常系 (ゼロ件) のたびに実行者が文言を発明して表記が揺れる。本節はその原則の適用で、
> `## ambiguous_judgments` の「空でもセクション自体は必須記載」と同じ書式・同じ理由である。

**下記 validation item 1-7 に対するゼロ件記法の当たり方** (各項目 1 件ずつ)。
**前提: return 全体が Step 2.1 の final message テンプレート (`## acceptance_criteria_status` /
`## findings_table` / `## ambiguous_judgments` / `## recommendation` / `## meta`) を備えていること。**
本表は「ゼロ件記法がこの item を壊さないか」を見るものであって、「findings_table セクション単体で
足りる」という意味ではない (item 4 / 6 は別セクションの存在を見る):

| item | 検査内容 | ヘッダ行のみの return での判定 |
| --- | --- | --- |
| 1 | 全 finding に classification がある | **通る**。データ行が 0 行なので「classification を欠く行」も 0 行 |
| 2 | (B) 主張行には trigger 根拠列がある | **通る**。(B) 行が 0 行 |
| 3 | 「無視」「観察のみ」「スコープ対象外」を単独で含む行がない | **通る**。ヘッダ行にこれらの語は含まれない (`なし` 等の自由文は本 item ではなく **item 1** で落ちる。帰属は上の誤り表が正) |
| 4 | 必須セクションが存在する | **通る (条件付き)**。テンプレートの 5 セクションすべてを置くこと。1 つでも省けば本 item で parse error |
| 5 | 受け入れ条件の未達が findings に反映されている | **通る (条件付き)**。`## acceptance_criteria_status` が全件実証済であることが前提。`×` / `partial` が 1 行でもあるのに findings 0 件なら parse error |
| 6 | (A) 強優先方針違反検出 | **通る**。分類対象の finding が 0 件 |
| 7 | `## meta` に `Codex 出力読み取り` 行がある | **通る (条件付き)**。findings 件数とは独立だが、`## meta` に当該行が無ければ本 item で parse error。Codex 非起動なら `非起動 (理由: ...)` で理由括弧まで必須。禁止語彙は item 7 本文の 3 行が正 (ここには写さない) |

**セクションの定義**: 「セクション」とは **`##` 見出し行から次の `##` 見出し行の直前まで**を指す
(次の見出し行はそのセクションに含まない)。

**item ごとの検査対象 roster (本節が正)**。**「scope を共有する item の集合」ではなく
`(item, 対象セクション, 期待する行形式)` の三つ組で定義する** — 同じセクションを見る item でも
期待する行形式が違うため、集合に畳むと「同じ検査を両セクションに適用する」と読まれて衝突する
(実際 `## ambiguous_judgments` は `-` 始まりの箇条書きが正なので、findings_table 用の
「パイプ始まりでなければ parse error」を当てると 1 件でも書いた時点で必ず落ちる):

| item | 対象セクション | 期待する行形式 |
| --- | --- | --- |
| 1 | `## findings_table` **のみ** | 見出し行 / パイプ始まりの表行 |
| 2 | `## findings_table` のデータ行 | (B) 行の根拠列 |
| 3 | `## findings_table` + `## ambiguous_judgments` | 行形式は問わない (キーワード grep のみ) |
| 4 | **テンプレートの 5 セクションすべて** | セクションの**存在**のみ |
| 5 | `## acceptance_criteria_status` × `## findings_table` の横断 | 判定列と finding の対応 |
| 6 | `## findings_table` のデータ行 | 処置列の分類 |
| 7 | `## meta` | 状態語 + 理由括弧 + 語彙 |

**この表を各 item の本文へ再掲しない** — 再掲すると membership が割れる
(定義だけを 1 箇所にしても roster が複数箇所にあれば同じことが起きる)。

**return 全体の空白の扱い**: セクション間の空行・末尾改行・インデントは**有意ではない**。
検査はいずれも非空行に対して行う。**dispatch prompt の `__ITERATE_REVIEW_SUBAGENT_MODE__` marker は
return に echo しない** (marker は入力側の契約)。

**抽出時の必須 validation (握り潰し防止)**:

1. **全 finding に classification がある / セクション内に表行以外の本文を置かない**: `## findings_table` セクション内の**非空行は、見出し行 (`##` で始まる) か、ヘッダ行・区切り行・データ行 (いずれもパイプ文字で始まる)** でなければならない。パイプ文字で始まらない非空行 (`なし` / `N/A` / `該当なし` / 説明文 等) があれば **parse error** — 自由文を許すと「ゼロ件」と「表を書かずに散文で済ませた」が区別できなくなる。データ行については、各行の処置列が `(A)` / `(A)*` / `(B)` / `(C)` のいずれか。`(A)*` は ambiguous_judgments セクションとの cross-reference が必須 (subagent が自動判断できなかった finding に使用、`ambiguous` 単独記載は禁止)。空欄 / 「観察のみ」 / 「対象外」/ `ambiguous` 単独等は **parse error**。Round 2+ で `handoff_state` に既登録の topic が再度 findings_table に含まれる場合も **parse error** (= subagent が exclusion を尊重していない)。ただし Codex が同一見出しを再掲したときに item 8 の束縛先を作るための `→ 引き継ぎ済み (issue: #<N>, Round: <R>)` 行は例外とする（新規の finding を既登録 topic 名で載せるのは引き続き parse error）
2. **(B) 主張行には trigger 根拠列がある**: rationale 列に「別領域・別機能 AND 1 セッション超 AND 受け入れ条件検証破綻」3 条件への該当言及があるか。1 条件のみの (B) は **parse error** (= subagent が誤分類)
3. **subagent return に「無視」「観察のみ」「スコープ対象外」のキーワードを単独で含む行がない**: 文字列 grep で検出、ヒットしたら **parse error**。**「単独で含む」= 行から記号・空白を除いた本体がそのキーワードと一致すること**を指す。`## ambiguous_judgments` には「スコープ対象外かどうか判断できなかった」のように**正直な申告としてこの語を含む bullet** が来うるので、部分一致で落とすと**正しく書くほど parse error になる** (`## meta` の記録行について既に述べたのと同じ構図。禁止語彙 gate は対象セクションごとに positive fixture で緑を確認してから roster に載せる)。**検査範囲は上記 §「item ごとの検査対象 roster」に従う** (ここに再掲しない。名前参照は参照先ブロックの見出しの字面をそのまま引く)。roster に無いセクション — とりわけ `## meta` の状態記録行 (`Codex 出力読み取り: 非起動 (理由: ...)` 等) は**対象外**である。記録義務を課した行が握り潰し検出に巻き込まれると、正しく申告するほど parse error になるため
4. **必須セクションが存在する** (空でもセクション自体は必須): **`## acceptance_criteria_status` / `## findings_table` / `## ambiguous_judgments` / `## recommendation` / `## meta` の 5 つすべて**を検査し、**いずれかが不在なら parse error**。**「空でもよい」セクションだけでなく、parser が読む全セクションを対象にする** — `## acceptance_criteria_status` が不在だと item 5 が「`×` / `partial` の行が無い」= 適合と同じ観測値になり、まさに本 item が塞ごうとしている false-green が別セクションで再現する。**`## findings_table` をこの item に含めるのが要点** — 含めないと、セクションごと落とした return が「データ行 0 行」と同じ観測値になり、item 1 / 2 / 6 を空虚に通過して「(A)/(B)/(C) all 0 = 収束」→ LGTM summary 投稿まで静かに通る (不在が『違反ゼロ』と同じ観測値になる検査は false-green を生む)
5. **受け入れ条件の未達が findings に反映されている**: `## acceptance_criteria_status` に `×` / `partial` / 未実証の行があるなら、**その各行に対応する `(A)` finding が `## findings_table` に存在しなければ parse error**。
   **これが無いと「受け入れ条件が落ちているのに findings ゼロ」= 収束 → LGTM が通る** (Codex adversarial-review [high])。
   Step 2.2 は findings_table しか件数に数えないため、未達の受け入れ条件は (A) finding に変換されない限り
   Step 3.1 の収束判定から**構造的に見えない**。ゼロ件記法を整備したことで、この経路は
   「正しく見える return」として通りやすくなっている
6. **(A) 強優先方針違反検出**: `latent issue / CI failure / 隣接ファイル lint 違反 / 古い API 残存 / 古い doc 記述` 等の典型 (A) trigger を含む finding が (A) 以外 ((A)* / (B) / (C)) に分類されている場合は **parse error**
7. **`## meta` に `Codex 出力読み取り` 行がある** (#949): `成功` / `失敗 (理由: ...)` / `非起動 (理由: ...)` のいずれかで始まること。行の不在は **parse error**。`成功` は verdict 行と `- [P…]` の見出し（0 件なら `findings: 0 件`）を `Codex 出力読み取り` slot（同一行および続くインデント行を含む）に含むこと（欠落は parse error）。review-pr の `## meta` 例（`成功 (stdout の finding を入力にした)`）は本 slot の要件を満たさない。prompt の本 slot が上書きする。**`失敗` と `非起動` はどちらも理由が必須**で、理由括弧を欠いたものは parse error (根拠は「読んだ」「読めなかった」「起動していない」を事後に区別できなくすることであり、この理屈は 2 分岐に等しく効く。片方だけを名指しすると、名指しされていない側が緩いと読める抜け道になる)。`非起動` の理由は `review-pr` Step 5a §「起動記録 (該当時 / 不該当時とも必須)」の非対象行または判定不能行と同一内容でよい (**同 record の専用スロットは増やさず本行に畳む**)。畳んだ完成形の例:

   ```text
   - Codex 出力読み取り: 非起動 (理由: 条件1 touched 4 file / 210 lines・条件2 再発 root cause 1 件・条件3 core 変更対象ファイル 該当 0)
   - Codex 出力読み取り: 非起動 (理由: 変更ファイル一覧の取得が打ち切られ起動判定ができない — 起動記録の判定不能 (fail-closed) と同じ)
   ```

   > **理由の literal の正は prompt template 側 (Step 2.1 の `## meta` に置いた代表形) 1 箇所**で、
   > 上の行はそれを scenario 値で埋めた例にすぎない。**同じ literal の worked example を 2 箇所に持たない** —
   > 持つと片方だけ古くなる。
   >
   > **`非起動` の理由が下記のいずれかに当たったら parse error にする。**
   >
   > - `single root cause` を含む
   > - `non-L1-core` を含む
   > - `root cause` が出現するのに、その直前が `再発` **でない** (= 修飾語の無い裸の用法)
   >
   > 3 番目は「裸の」を判定可能な形に落としたもの。**単純な部分文字列一致で `root cause` を
   > 禁止すると、正の代表形が含む `条件2 再発 root cause <K> 件` 自身に当たって、
   > 指示どおり書いた return が parse error になる** (禁止語彙 gate は、正の literal に対して
   > 緑になること (positive fixture) と旧語彙に対して赤になること (negative fixture) の
   > 両方を確認してから置く)。禁止リストの正は本 3 行だけで、他所は名前で参照する
   > `review-pr` は 3 条件を 1 つずつ実測値付きで書くことを要求しており、旧語彙は「どの条件が
   > どう不成立だったか」を事後に復元できない (= 監査不能な skip)。
   >
   > 上記の語彙検査を除けば **本 validation は構文検査** — 状態語で始まっているか、`失敗` / `非起動` に理由括弧があるか、の 2 点を見る。**理由の中身が十分に具体的かどうか (`(理由: 特になし)` のような空疎な理由) までは検査しない。** 意味の妥当性は Step 2.3 の Round summary で controller が目視する

8. **Codex の見出しと findings_table を突合する** (#1188, R19): その round の `Codex 出力読み取り` 行の `- [P…]` 見出しの**各々**が、対応する codex review 由来のデータ行（同じ行を複数の見出しが参照してよい）か `→ 反証 (根拠: ...)` に結び付いていることを確認する。結び付いていない見出しが 1 件でもあれば parse error（一部の見出しだけを表に載せて通過させない）。行または反証の根拠に、その見出しの literal（生の見出し文字列）を含めること（literal の存在で機械検査できるようにする。**部分一致で足りる** — 行全体の一致は要求しない）。**見出しの比較規則**: meta の行頭のダッシュと空白を除いた文字列を literal とする（表の行は `[P2] …` を含めばよい）。**既に handoff 済みの見出しが再出現した場合**は、`→ 引き継ぎ済み (issue: #<N>, Round: <R>)` の形で束縛する（束縛先は「データ行」「反証」「引き継ぎ済み」の 3 形式に限る。4 形式目を作らない）。このとき `handoff_state` に **topic が見出しの literal と一致する要素**があり、その `issue_number` / `round` が行の値と一致することを確かめる（一致する要素が無ければ parse error）。**本行が発火点** [R-I2]。

**parse error 時の対処**:

- 1 度目: 主セッションが subagent に対して具体的に欠陥を伝えて再 dispatch (Agent tool 再実行)。具体例: 「Step 5b 表 5 行目の (B) は trigger 根拠が `スコープ外` のみで 3 条件 AND 不成立。(A) に再分類して return せよ」
- 2 度目: AskUserQuestion で user に「subagent が分類規約を満たさない findings を返している。手動でトリアージするか abort するか」を提示

#### Step 2.3 Round summary AskUserQuestion (1 round 1 回のみ)

Round N の集計表示 + AskUserQuestion 2 択。Round 開始時の主要 gate (例外: Step 2.5 (B) 3+ bulk Iron Law 2 gate / Step 2.7 timeout gate / ambiguous_judgments 拡張)。

提示内容:

````text
Round N findings:
- (A): <件数>
- (B): <件数>
- (C): <件数>
- 受け入れ条件 (Step 3): <全 ○ = 全行 ○ / 全 × = 全行 × / それ以外（未達が 1 行以上）= partial あり>
- ambiguous_judgments: <件数> (詳細は別途展開)
- Codex (Round N): <`## meta` の `Codex 出力読み取り` の状態語をそのまま使う: 成功 → verdict 行と `- [P…]` の見出しを生のまま引用し件数を書く / 失敗 (理由) / 非起動 (理由: 実測値)。非起動は条件 1 に該当しない場合のみ>
- 記録: <shortstat 実測値 (Codex を起動した round は「対象外」と書く。R-I3 は非起動 round の義務) / 数値追随 / 非実施理由 / Pre-flight 出力の非掲載理由 (常に 1 行書く。「なし」と書かない)>。上記以外の項目は該当しないとき「なし」と書く。(A) commit がある round はその commit 後、(A) 0 件の round は push 前（push 不要なら round 終了前）に確定し、Step 4.2 の Final State にも転記する。**提示時点の値は暫定でよく、確定は上記の時点で行う**>

選択:
- (i) proceed (本 round の findings を処理) (Recommended、ambiguous なし時)
- (ii) abort (loop 中断、現状で create-task など手作業に切替)
````

`ambiguous_judgments` がある場合、追加 AskUserQuestion でユーザー判断を仰ぐ。1 AskUserQuestion call は最大 4 questions まで束ねられる仕様 (= AskUserQuestion tool 上限) を活用し、5 件以上は複数 call に分割。1 round あたりの AskUserQuestion 呼び出し総数は「Round summary 1 + ambiguous_judgments の必要分 + Step 2.5/2.7 の例外 gate」を上限とする。

##### AskUserQuestion 設計規約 (scope 拡大選択肢を出さない、#732 教訓)

subagent reviewer が「scope 外」(= (B) 起票 or (A) re-run 推奨) と判定した finding について、controller (主セッション) が AskUserQuestion を組み立てる際、**「本 PR 内修正 (scope 拡大)」を選択肢に追加しない**。subagent recommendation を**第一の選択肢 (Recommended)** に置き、subagent が挙げた選択肢のみ提示する。user が `Other` で明示提案するまで scope 拡大は出さない。

**Why**: PR #732 (#708 = bash + docs scope) で Round 2/3 ともに、subagent reviewer が「(A) re-run」または「(B) 新規 issue 起票」を recommended と判定したが、controller が AskUserQuestion に「本 PR 内修正」を選択肢として追加 → user が選択 → 本 PR 内 commit (`8eff1d2` / `ee77e37`) で scope 拡大が発生。両回とも user が「scope 拡大」を選んだが、それは controller が **そもそも選択肢として提示した**から。subagent recommended のみを提示していれば scope creep は発生しなかった。「Round 2 で 1 件本 PR 内修正した実績がある」を Round 3 で sweep に倒した根拠にしたのも、典型的な Red Flag 「ついで」合理化。

Iron Law 3 と AGENTS.md plugin override 規約は「user の明示判断が最優先」だが、選択肢の提示自体が誘導である以上、user の選択を「user 判断」と扱って scope creep を正当化するのは責任転嫁。

**How to apply**:

1. subagent reviewer の recommendation を **第一の選択肢 (Recommended)** にする
2. ambiguous_judgments の処置は subagent が挙げた選択肢のみ提示。controller が独自に「本 PR 内修正」「scope 拡大」を**追加しない**
3. scope 拡大が本当に必要 (連続して同種 finding が出る等) と思ったら、user に AskUserQuestion で問う前に **`scope-guard` skill** を呼び、scope 拡大の妥当性を独立判定する
4. user が `Other` 経由で「本 PR 内修正したい」と明示した場合のみ scope 拡大に倒す
5. 「Round N で同じ **sweep root cause** ((b)、`review-pr` §「root cause の 2 用法」) を 1 件本 PR 内修正した」は Round N+1 で sweep の根拠に**ならない**。各 finding は独立に subagent recommended に従う

関連 PR: #732 (commit `8eff1d2`, `ee77e37` が scope creep 該当)。

`<N>` には PR 番号 (<PR番号>) を埋める。`<handoff_state を箇条書き>` には Step 1 で初期化した `handoff_state` の内容 (空なら "(なし)") を埋める。

#### Step 2.3b 記録の実測照合 (#1188)

**本節は Step 2.3 の Round summary を user に提示する前に済ませる**（順序は 2.3b → 2.3。
不正な meta を user に見せない）。round の記録と summary を実測と照合させる。以下はすべて規約の適用で、各行が発火点である。

- round summary には、Codex を起動した round の **verdict** 行と `- [P…]` の見出しを**生のまま引用**し、件数はその見出し行から数える（subagent の `## meta` の `Codex 出力読み取り` 行から転記する。controller は stdout を保存しないため、meta の verdict / 見出しを正とする。verdict 行の特定は §0 用語の定義に従う）。**提示する summary では meta の行をそのまま（行頭のダッシュ込みで）引用し、機械照合（item 8）ではダッシュを除いた literal を使う**（引用と照合で表記が異なるのは意図的）。「NO FINDING」等の要約に置き換えない。1 round に複数回走った場合は全回を回番号付きで引用し、反証した finding は `→ 反証 (根拠: ...)` と記す。**本行が発火点** [R-I1]。
- **Codex を起動しなかった** round は、理由を実測値（`git diff --shortstat origin/<base>...HEAD` の file 数と insertions+deletions）付きで書く。controller が自分で実測して申告値と照合し、未実測の見積もり、または**条件 1**（しきい値の定義は `review-pr` Step 5a §「起動記録」の条件 1 が SSoT）に該当するのに非起動なら parse error にして再 dispatch する。**本行が発火点** [R-I3]。
- round で数値（accept 件数・diff 行数など）が変わった場合は、Step 2.4 の commit 後、Step 2.7 の **push 成功後・CI wait 前**に、**同じ round で** PR 本文と**完了コメント**も更新する。公開の前提は「**GitHub が返す PR head OID が手元 HEAD と一致**」とし、`gh pr view <PR#> --json headRefOid` で確認する（ローカルの追跡 ref `origin/<head-branch>` だけの一致では足りない。他セッションが push した場合に古い値を公開する）。取得不能・不一致なら**両方の公開を止める**。push が失敗したら数値を公開しない。公開後に push が失敗したら、同じ値で更新し直すまで round を閉じない。(A) 0 件で push しない round でも同じ確認をする。**完了コメント** = 実装セッションが元 issue へ投稿した完了報告コメントで、訂正は同じ issue へ追記する（PR には書かない）。PR 本文は操作前に取り直し、diff がその行だけであることを確認する（**同じ数値が複数行に出る場合は対象行をすべて列挙し、対象行以外に差分が無いことを確認して置換する**）。数値は「対象 PR の追加分」と「台帳全体」を区別し、比較 ref と集計単位（例: `jq 'length'` は台帳全体、PR 追加分は base..head の差分）と元コメントを特定してから置換する。**対象文がどちらの単位か決められない場合は独断で置換せず、`AskUserQuestion` で確認する**。過去 round の未追随を後で検出したら、検出した round で追随し、`- 記録:` に「遅延: Round N 分」と書く（起点 round を特定できない場合は「遅延: 起点 round 不明」と実測値を併記する）。PR 本文の編集は close-issue §5c と同じ規則で行う。**部分成功**（PR 本文だけ成功・完了コメント失敗など）は round を閉じず、失敗側だけを再試行する（再試行前に既存コメントを確認して重複を防ぐ）。**本行が発火点** [R-I4] [R-I5]。
- **Pre-flight** の Codex 出力を round の結果として**再掲しない**（round の Codex 結果は、その round で起動した Codex review の stdout だけから取る。Pre-flight の出力は PR 本文の Pre-flight 節にだけ書く）。Pre-flight で見つかった finding は**本 skill では処置しない**（round の対象外）。(A) 相当の欠陥なら PR 本文の Pre-flight 節に記録し、必要なら別 issue にする。**本行が発火点** [R-I6]。
- **非実施時の記録**: 上記のいずれかを実施しない場合（例: Codex 非起動、数値変化なし）は、実施しない場合の理由を 1 行、Step 2.3 の `- 記録:` 行（と Step 4.2 の Final State）に残す。**該当しない項目は「なし」と書く**（理由を創作しない）。Codex 起動 round の shortstat「対象外」は非実施理由に数えない（別スロットの記述）。shortstat 欄が「対象外」で、他に非実施が無ければ `非実施理由: なし` と併記してよい。**本行が発火点** [R-I7]。

#### Step 2.4 (A) findings 修正

各 (A) に対し主セッションが:

1. 該当 path:line を Read で内容確認し、修正が波及するコード・テスト・CI・ドキュメント・機械ガードを洗い出す。当初の計画文書（または軽量変更メモ）に未記載の波及が見つかった場合は、**修正前に計画文書（波及ログ）へ立ち戻って追記**してから編集に入る（`impact-converge` 準拠）
2. 失敗テスト先行（`test-driven-development`）で Edit・修正を実施
3. 変更 path に応じた local check (Iron Law 6 サブ条 = `docs/l2-workflow.md` §「PR 作成 path 別自動チェック」):
   - Python (`*.py`): `ruff check . && ruff format --check . && pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python" && pytest` (`--pythonpath` 省略は false-red、#974。Windows は `.venv/Scripts/python.exe`)
   - GUI (`gui/src/**`, `gui/src-tauri/**`): `npm run lint && npm run typecheck && npm test && npm run build && cargo check`
   - Markdown (`docs/**.md`, `*.md`): `bash scripts/check-markdownlint.sh` (violation fix recipe は [`docs/markdownlint-guide.md`](../../../docs/markdownlint-guide.md) §typical fixes を参照、M10)
   - **差分検証 (壊さない確認、`review-pr` Step 5.2 と同内容)**: 触る不変条件を列挙し、対応する回帰テストが CI で走ることを確認（守るテストを消すなら代替を置く）。旧 vs 新の差分実測、CLI/GUI の層間一致（同じ metadata × パラメータ格子）、OS 境界（パス区切り・属性・ロック・explorer 引数）の実挙動、最終 diff への Codex adversarial-review を round 終了までに実施する
4. **1 round = 1 commit** で集約: 全 (A) を 1 つの commit にまとめる (round 単位の atomicity を確保、Round 別 SHA を summary コメントで参照しやすくするため)。message テンプレ: `fix(round-N): <要約> (Refs #<元 issue>)`。例外として、push 失敗で reset → 再 commit が必要な場合のみ複数 commit になる可能性を許容

> **M5 同 issue 過去 PR 警告の併走**: `review-pr` Step 1.1 で同 issue 過去 merged PR が ≥1 件検出された場合、その警告は subagent の Step 5b 表冒頭に転記されて return される。controller (本 skill) は Step 2.2 parse 後の Step 2.3 Round summary 提示時に user に再度明示する (**再発 root cause** ((a)、`review-pr` §「root cause の 2 用法」) の重点確認の促し。ここは過去 merged PR 単位の話で、Step 5c の sweep root cause ((b)) ではない)。

#### Step 2.5 (B) findings handoff (新規 issue 起票、限定例外パス)

> **(B) 起票は限定例外 (Iron Law 3 担保)**: 「指摘は原則すべて PR 内対応」(§1 (A) 強優先方針) に従い、ほとんどの finding は (A) で消化される。本 step に来るのは Step 2.2 validation を通過した「真に (B) trigger 3 条件 AND 該当」の finding のみ。スコープ単独・サイズ単独・受け入れ条件直結性単独で (B) 化された finding はここに到達しない (= validation で reject される)。scope-creep の受け皿は Iron Law 3 担保。
>
> **注 (C2 設計意図)**: 本 skill が dispatch する **subagent mode では §G.2.1 通り AND 3 条件** (`別領域・別機能` AND `1 セッション超の独立設計が必要` AND `本 PR 同梱で受け入れ条件検証が破綻`) で厳格判定する。**standalone `review-pr` 単体使用時は OR 3 択** (`外部依存・側チケット調整が必要` 単独でも (B) trigger として有効) を許容する。この非対称は **意図的設計**: standalone は人間レビュアーが文脈判断するため柔軟性を持つ、subagent mode は機械処理のため parse error リスクを減らすべく厳格化している。

各 (B) に対し:

1. **(B) trigger 3 条件 AND 達成** を再確認: `別領域・別機能` AND `1 セッション超の独立設計が必要` AND `本 PR 同梱で受け入れ条件検証が破綻` の **すべて満たす** ことを rationale で確認。1 つでも欠ける場合は (A) に再分類して Step 2.4 へ戻す
2. **3 件以上の (B) は Iron Law 2 に従い AskUserQuestion で全件確認** (1 件 sample 提示 + 「全件 OK / 個別調整 / やめる」3 択)。3 件以上の (B) が一度に出るのは **設計疑い** のシグナルであり、user に「PR スコープが大きすぎる可能性」を提示
3. 2 件以下はそのまま `create-task` で起票
4. 起票後の issue 番号を `handoff_state` に追加
5. PR body の deferred block を更新:

   ```bash
   # 全文 HEREDOC で貼り直さない。取得 → 対象行だけ編集 → 非空 → 直前再取得 → edit → 直後再取得。
   gh pr view <PR番号> --repo <repo> --json body --jq .body > <body-file>
   # 末尾 LF を 1 個除き、CRLF のみ LF 化して **verified snapshot**（取得時に保存した原本）と byte 比較する（差分なしを確認）
   # <body-file> の deferred ブロックだけを編集し、diff がその行だけ・非空を確認する
   # edit 直前に同じ規則で取り直して **verified snapshot** と一致することを確認する
   gh pr edit <PR番号> --repo <repo> --body-file <body-file>
   # edit 直後に同じ規則で取り直して **編集案** と一致することを確認する（不一致なら round を閉じない）
   ```

   本文の更新は **close-issue §5c の共通 5 段**（取得 → 対象行だけの diff → 非空 → edit 直前の再取得一致 → edit 直後の再取得一致）をそのまま使う。取得と正規化の規則（末尾 LF を 1 個除く / CRLF のみ LF 化 / 単独 CR は保持）も同節に従う。**本行が発火点** [R-I9]。

   更新後の deferred ブロックの期待形（貼り直し用ではなく、`<body-file>` 内でこの形にする）:

   ```markdown
   <!-- iterate-review:deferred:start -->
   ## Deferred Findings (managed by iterate-review)

   - [B] Round 1: <topic 50 字以内> → deferred-to: #708 (新規)
   - [C] Round 2: <topic> → deferred-to: #680 (既存)

   <!-- iterate-review:deferred:end -->
   ```

#### Step 2.6 (C) findings handoff (既存 issue 追記、Iron Law 3 担保)

1. 既存 issue へ `gh issue comment <既存 issue#> --body-file -` で方針記録 (HEREDOC、UTF-8 対策。`feedback_gh_command_ja_heredoc.md` 準拠):

   ```bash
   gh issue comment <既存 issue#> --body-file - <<'EOF'
   ## iterate-review Round <N> 由来の追記

   PR #<PR#> をレビュー中に本 issue (#<既存 issue#>) と関連する課題を発見。
   
   - **finding**: <topic 50 字以内>
   - **本 PR スコープ判定**: (C) 既存 issue 追記 (重複起票回避)
   
   詳細は PR #<PR#> 内で議論。
   
   [<session-id>]
   EOF
   ```

2. `handoff_state` 追加 + PR body deferred block 更新 (Step 2.5 と**同じ手順**。Step 2.5 のコードブロックにある取得 → 対象行だけの編集 → diff / 非空 → edit 直前・直後の再取得一致を、deferred block の編集でも同じように行う)

#### Step 2.7 Push + CI wait

**順序を固定する**: `git push origin <head-branch>` → `gh pr view <PR番号> --json headRefOid` が手元 HEAD と一致することを確認（不一致・取得不能なら公開しない）→ Step 2.3b の数値追随（PR 本文・完了コメント）→ `gh pr checks <PR番号> --watch`。push が失敗したら数値を公開せず、原因を解消して再 push する。数値追随の片側だけが成功した場合は round を閉じず、失敗側だけを再試行する（再試行前に既存を確認して重複を防ぐ）。

- `git push origin <head-branch>`
- `gh pr checks <PR番号> --watch` で CI 状態確定 (success / failure) を 15 分まで待機
- **CI green (success)**: 次 round へ進める
- **CI red (failure)**: 本 step では abort しない。次 round の `review-pr` Step 4 が CI 失敗を findings に拾う前提 (`review-pr` Step 4 「失敗あり: 失敗ジョブ名と概要を user に報告」を踏襲)。CI red が複数 round 連続で再発生する場合は §2.6 divergence 検知で打切り判定
- **timeout (15 分超)**: AskUserQuestion 3 択 (待ち続ける (timeout 30 分に延長して poll 継続) / CI 無視で次 round / abort)

実装ノート: `gh pr checks --watch` の timeout は CLI 側で直接制御できないため、以下のいずれかで wrap する:

- **WSL2 / Linux / macOS**: `timeout 900 gh pr checks ...`
- **Windows + Git Bash (補足: coreutils 版 timeout 利用可能時)**: `timeout 900 gh pr checks ...` (Git Bash 環境で `which timeout` が `/usr/bin/timeout` 等を指すこと、Windows 標準の `timeout.exe` ではないことを確認)
- **Windows PowerShell (補足)**: `Start-Job -ScriptBlock { gh pr checks $args[0] --watch } -ArgumentList <PR#> | Wait-Job -Timeout 900`

### Step 3: 収束 / 発散 / 打ち切り判定

#### Step 3.1 収束 (success path)

(A)/(B)/(C) all 0 **かつ `## acceptance_criteria_status` が全件実証済** → Step 4 (Final summary comment) へ。**本行が発火点** [R-I10]。

**Codex の見出しも処置済みであること** (#1188, R19): (A)/(B)/(C) が 0 件でも、round の `Codex 出力読み取り` 行に見出しが残っていれば収束させない。各見出しは findings_table で (A)/(B)/(C) のいずれかに処置されているか、`→ 反証 (根拠: ...)` で反証されているか、`→ 引き継ぎ済み (issue: #N, Round: R)` で引き継がれている必要がある。**過去 round の見出しも含め、未処置の見出しが 1 件でも残っていれば収束させない**（R4 の 1 件落ちを拾う）。**本行が発火点** [R-I8]。

> **findings 件数だけで収束を決めない** (Codex adversarial-review [high])。受け入れ条件に `×` / `partial` が
> 残ったまま findings がゼロなら、それは収束ではなく **Iron Law 1 の未達**である。Step 2.2 の
> validation item 5 が「未達の受け入れ条件は (A) finding として現れる」ことを強制するので、
> 正常な経路では両者が一致する。**一致しない return が来たら収束させず parse error として再 dispatch する。**

#### 収束ゲート (AGENTS.md §レビュー収束の定義、正は同節)

(A)/(B)/(C) 0 件でも、修正群が以下を満たさない限り収束させない。満たさない場合は finding として次 round へ回す。

- **再現条件の再現**: 修正はレビューが示した元の再現手順で `修正前 fail / 修正後 pass` を実測する（代理物のテスト禁止）。
- **挙動変更の副作用列挙**: 既定以外の入力（短い/長い前後秒数、手動範囲、`--window`、複数試合、GUI）で副作用を列挙して試す。
- **docs / help / CHANGELOG 同期**: ユーザーに見える変化を help / `docs/cli-spec.md` / `docs/output-spec.md` / `docs/ui-interaction-spec.md` / README / quickstart / CHANGELOG に同じ PR で反映する。
- **ID 単位のトリアージ**: 全 finding ID（P3 含む）を fixed / deferred(#) / won't-fix(理由) に振り分け、行を消さない。
- **記録行**: PR 本文に `収束ゲート: 再現 <実測> / 差分検証 <旧vs新・層間一致・OS境界> / docs <更新先> / ID トリアージ <fixed|deferred(#)|won't-fix(理由)>` を置く。
- **計画・波及の収束**: 修正中に見つかった波及は計画文書（または最小 5 行の軽量変更メモ）へ立ち戻って追記してから修正・テストし、未処理波及 0 件で収束していること（`impact-converge`、PR 本文に `計画・波及収束:` 行、純粋な誤字修正のみ `影響確認: 影響なし（純粋な誤字修正）`）。
- **差分検証**: 不変条件の維持（対応テストが CI で走る）/ 旧 vs 新の差分実測 / 層間一致（CLI と GUI を同じ metadata × 格子で）/ OS 境界の実挙動 / 最終 diff の Codex adversarial-review / 最終 HEAD での PR 数値再計測 / deferred の issue 番号。

**再現条件・副作用・docs 同期・ID 単位・記録行・差分検証・最終 HEAD・計画・波及の全項目を満たすまで収束させない。本行が発火点** [R-I11]。

#### Step 3.2 発散検知

- `divergence_counter` 管理:
  - Round N の (A) 件数 `>=` 前 round の (A) 件数 (= 減少していない、増えた場合も含む) → `counter++`
  - Round N の (A) 件数 `<` 前 round の (A) 件数 (= 減少) → `counter = 0` にリセット
  - Round 1 (前 round 不在) の場合は counter 初期値 0 のまま
- `counter == 3` (= 3 round 連続で減少なし) → user gate 2 択

> **reword ループの遮断 (#1112)**: 前ラウンドの修正文そのものへの指摘は、reword ではなく **削除 / SSoT へのポインタ化** を第一候補とする ([`docs/l2-workflow.md` §(A) PR 内修正優先 規約](../../../docs/l2-workflow.md))。reword を選んだ場合は **PR 本文の Self-Test Report「実機検証 (machine-unverifiable)」節に理由を 1 行** 残す (規約本文の要求。本 summary で置き換えない)。Step 4 の Final summary には削除 / ポインタ化で処理した件数を 1 行残す。本規約の存在は `tests/scripts/test_skill_reword_rule_refs.py` が pin する（#1112）。

#### Step 3.3 ラウンドキャップ

Round == 5 + 未収束 → user gate 2 択。

#### Step 3.4 user gate 2 択 (発散・キャップ共通)

```text
- (i) PR 破棄 + scope 整理 + 再 PR (Recommended)
    → user に `gh pr close` (branch 維持、後続調査用に残す) を**提案** (skill は実行しない、Iron Law 4 担保)
    → scope-guard で残課題を整理し sub-PR に分割
    → create-task で必要なら子 issue を整備
    → 各 sub-PR を順次作成 → iterate-review で個別収束
    → user 主導の workflow、本 skill は abort して引き継ぐ
- (ii) abort (state を残して手動介入)
    → iterate-review は終了、PR / branch は現状維持
    → user が手動で残 finding を判断 (merge する / 修正続行 / scope-guard 等)
```

> **(iii) 残 (A) 別 issue 化選択肢の不採用**: 「残 (A) を別 issue 化して merge」は issue 数収束方針 と矛盾するため**選択肢から除外**。Round 5 まで来たということは PR スコープが大きすぎたか実装方針が不適切のため、PR 単位での再構成 (i) が筋。残 (A) を逃がし弁にしないことで「(A) 内消化」原則を機構的に担保する (Iron Law 3 担保)。
>
> **(ii) abort 選択後の運用**: user が手動で残 finding を判断する (merge する / 修正続行 / scope-guard 等)。iterate-review は終了し PR / branch は現状維持のため、user 主導の workflow に切り替わる。

### Step 4: Final summary comment

(A)/(B)/(C) all 0 で収束したら、1 PR コメントを投稿する。

#### 4.1 投稿前 user 承認

> Round 1 で 0 findings (即収束) でも summary 投稿は実施推奨。skip 選択肢 (iii) は loop 終了のみで、コメント未投稿の場合 PR の review-fix 履歴が残らない。受け入れ条件実証記録としての価値があるため (i) が Recommended。

AskUserQuestion 3 択:

- (i) 投稿する (Recommended)
- (ii) 微調整して投稿 (markdown を user に提示 → 修正 → 再承認)
- (iii) skip 投稿 (loop は終了、コメントは残さない)

#### 4.2 summary template

`````markdown
# iterate-review Summary

PR は <R> ラウンドの review-fix で収束。全 findings 解消完了。

## Findings by Round

| Round | (A) | (B) | (C) | 主な topic |
|---|---|---|---|---|
| 1 | <n> | <n> | <n> | <"; "区切り 30 字以内> |
| <R> | 0 | 0 | 0 | 収束 |

## Resolutions

### (A) PR 内修正
- Round <R> #<n>: `path:line` <topic 50 字以内> → `<commit SHA[:7]>`

### (B) 別 issue 起票
- Round <R>: <topic> → #<新規 issue#> (新規)

### (C) 既存 issue 追記
- Round <R>: <topic> → #<既存 issue#> (追記コメント link)

(各 section 該当なしなら "(なし)" のみ)

## Final 受け入れ条件 (acceptance criteria)

| # | 条件 | 実証 | 判定 |
|---|---|---|---|
| 1 | <条件> | `path:line` / `test_name` / CI log | ○ |

## Final State

- CI: green (last commit `<SHA[:7]>`)
- 受け入れ条件: 全 ○
- (A) 残: 0 / (B) handoff: <#N1, #N2 or なし> / (C) handoff: <#M1 or なし>
- reword ループ対策: 削除 / ポインタ化 <n> 件 / reword <n> 件 (reword の理由は PR 本文の Self-Test Report に記載済のためここには書かない)
- 並行 PR: <検出ゼロ / [#X handled]>
- base sync: <CLEAN / 取り込み済み>

## Codex 出力読み取り (#949)

(各 Round の subagent `## meta` から転記（stdout は参照しない。meta の verdict / 見出しを正とする）。各 Round について verdict 行と `- [P…]` の見出しを生のまま引用し、件数をそこから数える。「全 Round 成功」の 1 行で済ませない（件数と見出しを落とすと #1183 の「NO FINDING」誤記と同じ観測値になる）。1 Round でも失敗 / 非起動があれば Round 番号付きで理由を列挙する)

- Round <N>: <成功 / 失敗 (理由: <1 行>、stdout の範囲のみで triage) / 非起動 (理由)> — verdict 行と `- [P…]` の見出しを生のまま引用し、件数をそこから数える

## Codex fallback notice (J-4 fix、C6 整合)

(Round 内で Codex review (`codex CLI review`) が fail し fallback で代替実行した場合は以下を必須記載。fallback ゼロなら "(なし)" を残す)

> **Codex fallback notice**: Round <N> で Codex CLI が <検出条件: rate.?limit / 429 / quota / auth / timeout 等> で fail したため、DeepSeek の直接レビューで代替実行しました。
> Codex 側の review は次セッションで再試行を推奨します。
> stderr 要約: <stderr の先頭 200 字>

(Iron Law 5 整合、Idios が Codex review 済と誤認するリスク回避)

[<session-id>]
`````

#### 4.3 投稿コマンド (HEREDOC + `--body-file -`)

```bash
gh pr comment <PR#> --body-file - <<'EOF'
# iterate-review Summary
...
EOF
```

inline `--body "..."` は日本語が UTF-8 破損するため禁止 (`feedback_gh_command_ja_heredoc.md`)。

#### 4.4 length 対策

Round 数 5 + findings 多数で極端に長くなる場合:

- `<details>` で Round 詳細を折り畳み
- topic 文字数制限 (30 / 50 字)

`<details>` 適用例:

```markdown
<details>
<summary>Round 1 詳細 (4 件)</summary>

| # | Finding | Class | Resolution |
|---|---|---|---|
| 1 | ... | (A) | ... |

</details>
```

### Step 5: 次の handoff

「LGTM 候補です。`gh pr merge <PR番号> --squash` で merge してください。マージ後は `close-issue <issue#>` で実測再検証してから手動クローズしてください」を user に提示。

本 skill 内で merge / close は実行しない (Iron Law 4 + 5 担保)。

## 環境制約・フォールバック

- **§A 孤立 PR (issue 紐付けなし)**: `review-pr` §A を継承。subagent prompt に「孤立 PR fallback 適用」と明記
- **§B `enforce-acceptance-criteria` 実行不可**: subagent 側で fallback、本 skill は subagent 結果に従う
- **session crash mid-loop**: state は会話 + PR body deferred block。再 invoke で deferred block + 残 commit から推論して継続可能 (PR body は永続)

## Red Flags (本 skill 固有、Iron Law Red Flags と呼応)

| 浮かんだ思考 | 実態 |
| --- | --- |
| 「subagent の findings を信じすぎず、自分で再判定」 | Iron Law 5 違反。subagent が Step 5b で出した分類は尊重する。再判定は user gate のみ |
| 「Round 6 で打ち切らずあと 1 回」 | divergence パターン。skill 規定の cap (5) を破らない |
| 「(A) 修正で副次的に (B) trigger 該当の変更が発生」 | scope-guard 案件。Step 2.4 中に追加 (B) 判定なら次 round へ持ち越さず即 handoff (ただし 3 条件 AND 厳格判定) |
| 「summary コメント前に LGTM コメントを別途投稿」 | 二重投稿。final summary が LGTM の役割も兼ねる |
| 「per-finding でコメント投稿した方が個別追跡しやすい」 | 仕様違反。per-finding 投稿は本設計で全廃 (ユーザー指示) |
| 「軽微な指摘だから observe 表記で済ませよう」 | **握り潰しパターン**。Step 2.2 validation で parse error。すべての finding は (A)/(A)*/(B)/(C) のいずれかに必ず分類 |
| 「scope 外だから (B) 起票しよう」 | (A) 強優先方針違反。scope 外単独は (B) trigger 不成立。3 条件 AND を確認、満たさなければ (A) |
| 「CI が flaky / 環境起因だから無視で OK」 | 仕様違反。CI failure / latent issue / 環境起因問題はすべて (A) で PR 内対応 |
| 「Round 5 で残った 1 件くらい別 issue にしておこう」 | (iii) 不採用方針違反。残 (A) を別 issue に逃がさず、PR 破棄 (i) または手動 abort (ii) のいずれかで対応 |
| 「issue 数を増やしたくないが、本件は scope-out なので例外」 | (B) trigger 3 条件 AND を再確認。1 つでも欠ければ (A)。「例外」が頻発するのは判定基準のブレ |

## 呼び出し例

```text
iterate-review 443
```

ユーザーが PR 番号を指定して呼び出す、または PR 作成セッションが skill として自走呼出する。
