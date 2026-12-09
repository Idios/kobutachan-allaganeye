# Re-evaluation: record_verification (#1188 close-issue)

- 対象: `.agents/skills/close-issue/SKILL.md`
- シナリオ: `eval/scenario_d_record_verification.md`
- 各 iteration で fresh subagent（著者 context なし、机上実行、read-only 指示）を使用した。

## Iteration 1（commit `f35640e`）

| 項目 | 結果 |
| --- | --- |
| 定量 | 6/6 = 1.00（[critical] 1-4 すべて ○）。executor は「skill 本文だけで完結」と明記 |
| 発火点の引用 | Step 5 / Step 6 / Step 7 / Step 5c の `**本行が発火点**` 行を引用 |

### 新規の不明瞭点（Iteration 1）

1. 発火点の規約はあるが、Step 7 の close コメント template に「本文の注記」「非実施理由」「Step 7 承認」の slot が無い（規約と template が不整合）
2. Step 5c（本文編集）が Step 7（承認）より前の step 番号にあり、承認前に不可逆 write を置ける
3. fixture の移管事実と受け入れ条件の対応が字面上重複する
4. fixture に `files` / 移管先 issue の state が無く、Step 4/5 の値と実在確認を決められない

### 適用した修正（commit `cbc3879`）

- Step 7 の close コメント template に `本文の注記` / `非実施手順` / `Step 7 承認` の 3 slot を追加
- Step 5c に「本文の edit は Step 7 の承認の後（または承認対象に含める）」を追加

## Iteration 2（commit `cbc3879`、最終）

| 項目 | 結果 |
| --- | --- |
| 定量 | 6/6 = 1.00（[critical] 1-4 すべて ○） |
| 発火点の引用 | Step 5（merge 済み PR をすべて / 最新の base）、Step 6（PR の事実 / 固定文言 / 非実施時）、Step 5c（diff がその行だけ / 取り直して一致）、Step 7（Step 7 の承認 / close コメント）を引用 |
| output slot の引用 | Step 7 template の `本文の注記` / `非実施手順` / `Step 7 承認` を引用。Iteration 1 の不明瞭点 1 が解消 |

### 残る不明瞭点（構造的欠陥ではない）

1. fixture の移管事実と受け入れ条件の対応が字面上重複する（mock の作り方の問題）
2. fixture に移管先 issue の state が無い（mock の作り方の問題）

いずれも mock の不足であり、skill 本文の欠落ではない。実セッションでは `gh issue view` で解決する。

## 収束判定

- 改修前 baseline: guard が SKILL.md に存在せず、executor が fixture から補完した（`iter_record_0_baseline.md`）+ pin test 5 件 FAIL
- 改修後 Iteration 2: 全 [critical] ○、executor が skill の step / 発火行 / output slot を引用。fixture 依存の補完は 0
- 構造的欠陥（ガードの不在）は解消。残る不明瞭点は mock の不足のみのため、`docs/l2-workflow.md` §skill 改修ワークフロー の「構造的欠陥が解消された時点で打ち切り可」に従い収束とする。

## 追試: data-only scenario での after（2026-12-09）

`5ba4ea0` の SKILL.md を data-only の scenario で fresh executor に実行させた。

- 両 PR（#99017 / #99018）を個別に base で再検証し、注記 3 行を PR の事実から引用した
- Step 7 の承認を close コメントに記録した
- Step 5c の 7 段ガード（verified snapshot の一致確認、edit 直前の再取得を含む）を実行した

→ requirements の [critical] 1-4 はすべて ○。
