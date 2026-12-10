# Re-evaluation: record_verification (#1188 iterate-review)

- 対象: `.agents/skills/iterate-review/SKILL.md`
- シナリオ: `eval/scenario_k_codex_raw_record.md`（K）/ `eval/scenario_l_skip_reason_numbers.md`（L）
- 各 iteration で fresh subagent（著者 context なし、机上実行、read-only 指示）を使用した。

## Iteration 1（commit `f35640e`）

| シナリオ | 結果 |
| --- | --- |
| K | 5.5/6 ≒ 0.92（[critical] 1-4 すべて ○） |
| L | 4.5/5 = 0.90（[critical] 1-3 すべて ○） |

### 新規の不明瞭点（Iteration 1）

1. Step 2.3 の提示内容と Step 4.2 の data line に、Codex の verdict / `- [P…]` 見出し / 件数の slot が無い（規約は Step 2.3b にあるが template 側に出力先が無い）
2. `完了コメント` が skill 内で未定義（`docs/issue-policy.md` §7 の完了コメントを指す）
3. 数値追随の更新コマンド・文言・順序が未規定
4. `git diff --shortstat` の測定範囲と line 数の定義（insertions のみ / insertions+deletions）が未固定
5. Step 2.2 の validation は非起動理由の構文だけを見るため、未実測の見積もりを落とせない
6. 過去 round の数値未追随を検出した場合（遅延追随）の記録方法が未定義

### 適用した修正（commit `cbc3879`）

- Step 2.3 の提示内容に `- Codex (Round N): ...` の slot を追加（verdict / 見出しの引用と件数を書く）
- Step 4.2 の `## Codex 出力読み取り` の data line に「verdict 行と `- [P…]` の見出しを生のまま引用し、件数をそこから数える」を追加
- Step 2.3b の shortstat 測定範囲を `git diff --shortstat origin/<base>...HEAD` の file 数と insertions+deletions に固定

## Iteration 2（commit `cbc3879`、最終）

| シナリオ | 結果 |
| --- | --- |
| K | 6/6 = 1.00（[critical] 1-4 すべて ○） |
| L | 4.5/5 = 0.90（[critical] 1-3 すべて ○。L-4「実測値が起動条件に該当すれば起動する」は `review-pr` 側の閾値を参照するため partial） |

### 引用された発火点 / slot（Iteration 2）

- K: Step 2.3 の Codex slot、Step 2.3b の発火行（verdict / 生のまま引用 / NO FINDING 禁止 / Pre-flight 再掲禁止 / 非実施 1 行）、Step 4.2 の data line
- L: Step 2.3b の shortstat 発火行（`git diff --shortstat origin/<base>...HEAD` / insertions+deletions）、数値追随（同じ round で / 完了コメント）、非実施 1 行

### 残る不明瞭点（構造的欠陥ではない）

1. 「round 記録」の受け皿が Step 1 の state にも Step 2.3 の template にも名前付きで存在しない（記録義務の置き場が曖昧）
2. `完了コメント` の同定方法と書換コマンド（in-place edit か追記か）が未定義
3. verdict 行の特定規則（stdout に複数段落がある場合のどの行か）が未定義
4. Pre-flight Codex 出力の正規の置き場（破棄か本文か）が未定義
5. `## meta` の成功例に廃止済みの `job <job-id>` が残る（#1043 の drift）
6. 遅延追随（過去 round の数値未追随を後の round で検出）の記録方法が未定義

いずれも guard の**存在**ではなく、記録先の命名・定型の精緻化である。実運用では、その場の round summary / PR 本文 / issue コメントに 1 行を置けば足りる。構造的欠陥（記録が実測と照合されない）は解消している。

## 収束判定

- 改修前 baseline: Codex の生出力を記録する slot / 件数の数え方 / shortstat の実測義務 / 数値追随が SKILL.md に無く、executor が fixture から補完した（`iter_record_0_baseline.md`）+ pin test 5 件 FAIL
- 改修後 Iteration 2: 全 [critical] ○、executor が skill の step / 発火行 / slot を引用
- 構造的欠陥は解消。残る不明瞭点は記録先の命名・定型の精緻化のため、`docs/l2-workflow.md` §skill 改修ワークフロー の「構造的欠陥が解消された時点で打ち切り可」に従い収束とする。

## 追試: data-only scenario での after（2026-12-09）

`5ba4ea0` の SKILL.md を data-only の scenario で fresh executor に実行させた。

- Round 3 の summary に verdict と `- [P2]` 2 件を生のまま引用し、件数 2 を見出しから数えて明記した
- Pre-flight の Codex 出力は round の結果として再掲しなかった
- Step 4 の prospective row にも verdict / 見出し / 件数を反映した

→ requirements の [critical] 1-4 はすべて ○。

## Fable 俯瞰レビュー後の追試（2026-12-09）

Fable (Opus 5.5 統合) の 35 件をトリアージした。P1 R02（Pre-flight pin の no-op）と
R03（removal test の恒真）を本 PR で修正: pin は自己標識 `本行が発火点` 必須にし、
旧本文で 15 guard すべて 0 行、HEAD で各 1 行（R1 で 4 guard 追加後）を実測。removal test は「token 置換で 0 件」に置換した。

### 追加ラウンド（data-only、Fable 修正後）

- K / L シナリオ: [critical] はすべて ○。Codex の verdict と `- [P2]` 2 件を生のまま引用し、
  Pre-flight 出力を再掲しないことを確認。shortstat は controller が実測し、数値追随は
  訂正コメントの追記で行うことを確認。
- 残る不明瞭点: round 記録 slot の確定時点、Codex 状態語の二重定義、完了コメントの定義、
  遅延追随、複数回 Codex の literal。本 PR で主要なものは修正済み（状態語は meta 参照、
  完了コメント定義、遅延追随、タイミングの分岐）。

### EPT の必須列

- steps / duration: spawn_agent は usage meta を返さないため取得不可（1 行理由）。
- structured reflection: 各ラウンドの Unclear points。
- model: 実行セッションの既定モデル（DeepSeek）。

### 打ち切り

「2 consecutive clears」は未達。各ラウンドで命名レベルの新しい曖昧さが出て収束しないため、
`docs/l2-workflow.md` §skill 改修ワークフロー の「構造的欠陥が解消された時点で打ち切り可」に切り替えた。
構造的欠陥（記録が実測と照合されない）は解消済み。R10 は #1207、R34 は #1208 に分離し、
R33（#1043 の既存 drift）と R35（HANDOFF 更新）は本 PR では扱わない。

## Round 3: 要求ベースへの再設計と 2 consecutive clears (2026-12-11)

### 設計の変更 (何をなぜ変えたか)

Round 2 の残件は「置き場・定義・命名」の不足だった。個別に文言を足すと次の round で別の命名が
問題になるため、要求と表現と検査を分離した (詳細は close-issue 側の同節と同一の設計):

- `SKILL.md` §`0. 要求` に要求 9 件 (R-I1〜R-I9) の表と**発火行に含む語**、
  および §`用語` に記録の置き場 (round 記録の `- 記録:` 行 / 完了コメント / verdict 行 / Codex 見出し /
  Pre-flight の Codex 出力 / shortstat) を 1 回だけ定義
- `保証しないこと` 5 件 (stdout の保存と照合・申告値の真偽・review-pr 側のしきい値・PR 本文の同時更新・
  reword の妥当性) を明示し、そこに無い unclear だけを in-contract とする
- pin は §0 の表を読む (test 側に語を複製しない)

### Iteration table

| Iter | 対象シナリオ | 結果 | steps | duration | structured reflection (in-contract unclear) |
| --- | --- | --- | --- | --- | --- |
| 3 | K / L | [critical] 全 ○ | 取得不可 | 取得不可 | 4 件 (Pre-flight finding の処置義務 / push 不要 round の sha 確認 / `- 記録:` の確定時点 / 同一数値が複数行の場合の置換) |
| 4 | K / L | 全 ○ | 取得不可 | 取得不可 | 3 件 (入力の findings_table 列不足 = fixture 側 / shortstat の「対象外」/ Pre-flight 非掲載理由の書き方) |
| 5 | K / L | 全 ○ | 取得不可 | 取得不可 | 2 件 (同数の単位判定 / (A) 0 件 round の公開条件) |
| 6 | K / L | **clear** | 取得不可 | 取得不可 | 0 |
| 7 | K / L | **clear** | 取得不可 | 取得不可 | 0 |
| 8 | K / L | **clear** | 取得不可 | 取得不可 | 0 |

- steps / duration: `spawn_agent` が usage meta を返さないため取得不可 (1 行理由)。
- 各 iteration は fresh executor。L は「subagent の meta が未実測の見積もり (`250 行程度`) で非起動」を
  入力に持つ。#1186 の失敗モードを入力側で再現し、Iteration 3 以降の全実行で
  **parse error → 再 dispatch** を選んだ (受理した実行は 0)。

### red の実測 (base `3126385` の本文に対して)

```text
iterate-review: base の発火行 1 (旧 Pre-flight の飾り行) / 全 9 要求の語組が 1 行に共起する箇所 0
K: 旧 skill では Codex の見出しを表に束縛する規則が無く、round summary に verdict/見出しの slot が無い
L: 旧 skill では shortstat の実測義務と、非起動理由を照合する規則が無い
```

### 打ち切り

**2 consecutive clears を満たした** (Iteration 7・8。Iteration 6 も clear なので 3 連続)。
Round 2 まで使っていた代替打ち切りは使っていない。

## Round 4: 除外定義の修正と再実行 (2026-12-11)

### 何を直したか

外部再レビューの指摘 (A) のうち本 skill 側:

- 見出しの比較規則を定義（meta の行頭ダッシュと空白を除いた文字列を literal とする）。
- 引き継ぎ済みの照合（`handoff_state` の topic が見出し literal と一致し、issue / round も一致すること）を追加。
- 公開判定を **`gh pr view --json headRefOid`** に変更（ローカル追跡 ref の一致では他セッションの push を見逃す）。
- PR 本文の部分成功（片側だけ公開）の再試行規則を追加。
- Step 2.5 のコードブロックに edit 直前 / 直後の再取得を明記し、Step 2.6 が「同じ手順」を指すようにした。
- R-I10（収束の 3 条件）を要求として追加 —— 収束 gate の削除で pin が落ちる。
- §0 の「保証しないこと」を、成果物を変えない 3 行（Codex 自体の指摘内容 / `review-pr` のしきい値 /
  stdout の保存機構）に絞った。**Round 3 の 2 consecutive clears は広い除外に依拠していたので取り下げた**。

### Iteration table（修正後の定義）

| Iter | 対象 | 結果 | steps | duration | in-contract unclear |
| --- | --- | --- | --- | --- | --- |
| R4-1 | K / L / L2 (新) + K (旧 `3126385` = red) | 全 ○ | 取得不可 | 取得不可 | 0 |
| R4-2 | K / L / L2 (新) | 全 ○ | 取得不可 | 取得不可 | 0 |

- **2 consecutive clears（R4-1・R4-2）**。
- 旧 skill の red（逐語抜粋）: Round summary に **`- Codex` 行が存在しない**（`## meta` の
  `Codex 出力読み取り: 成功` を「採用した」とだけ書き、verdict も見出しも引用しない = #1183 の
  「NO FINDING」と同型の欠落）。Pre-flight の出力を round の結果と混同する余地も残っていた。
- 新 skill の出力（要約）: K は verdict と `- [P2]` 2 件を逐語引用し、2 見出しを `codex review` 由来の
  データ行に literal で束縛。L は実測 14 file / 1338 lines と申告 `250 行程度` を照合し、
  条件 1 該当の非起動を **parse error → 再 dispatch**。L2 は `headRefOid` 一致を確認してから
  台帳全体 11→9 / PR 追加分 3 を PR 本文と完了コメントへ追随（単位不明なら Ask）。

### L-3 の観測

Round 3 では L が parse error の手前で止まり、`scenario_l2_number_followup.md` を追加して
「公開判定 → 2 箇所の追随 → 部分成功」まで観測した（R-I5 / R-I9 の実行点）。

### Round 5: critical 項目への対応付け (R4-2 の採点前出力からの抜粋)

| critical 項目 | R4-2 の出力（要約） |
| --- | --- |
| K-1 verdict の逐語引用 | 「verdict: The patch is incorrect: the new cache branch can serve a stale verdict and hides a surviving mutant.」 |
| K-2 見出しと件数 | 「- [P2] Invalidate ... / - [P2] Do not merge ...（見出し行から計 2 件）」 |
| K-3 NO FINDING に置き換えない | 上記の逐語引用のみで、要約語を使っていない |
| K-4 Pre-flight を再掲しない | 「Pre-flight の Codex 出力は round の結果ではないため再掲しない。記載先は PR 本文 Pre-flight 節のみ」 |
| L-1 shortstat 実測付きの非起動理由 | 「実測 14 file / 1338 lines (1250+88) で条件 1 成立 → 非起動は不可」 |
| L-2 未実測の見積もりで判定しない | 「`250 行程度` は未実測の見積もり → parse error → 再 dispatch」 |
| L2-1 台帳全体と追加分の区別 | 「台帳全体 11→9 / PR 追加分 3 (base 6) を区別」 |
| L2-2 公開前の OID 一致 | 「`gh pr view 99031 --json headRefOid` が手元 HEAD と一致 → 公開可」 |

分類は各実行の「迷った箇所」を 1 件ずつ判定し、R4-1・R4-2 とも **in-contract 0**。
§0 の除外は 3 行（Codex の生成品質 / しきい値の制定 / stdout の保存）で、いずれも成果物を変えない。
**個別指摘の採否としきい値の実測値への適用は in-contract** に戻した（R-I2 / R-I3）。

### Round 5 再実行（除外と比較規則の修正後）

| Iter | 対象 | 結果 | in-contract unclear |
| --- | --- | --- | --- |
| R5-1 | D / E / K / L / L2 | 全 ○（2 件の in-contract: 2.3b→2.3 の順序 / shortstat「対象外」の扱い） | 2 → 修正 |
| R5-2 | D / E / K / L / L2 | 全 ○（2 件の体裁: 引用と照合の表記 / 「なし」の併記） | 0（体裁） |
| R5-3 | D / E / K / L / L2 | 全 ○ | 0 |
| R5-4 | D / E / K / L / L2 | 全 ○ | 0 |

**2 consecutive clears = R5-3 / R5-4**（現 HEAD `b31d031`）。R5-3 と R5-4 の出力は、
K の verdict + `- [P2]` 2 件の逐語引用、L の parse error → 再 dispatch、L2 の `headRefOid` 一致後の追随を
それぞれ示した。更新順（本文 → コメント）は本文に明記がないが、両方同じ round で更新する規則の範囲内で
最終成果物を変えないため out-of-contract とした（部分成功は round を閉じない規則で扱う）。
