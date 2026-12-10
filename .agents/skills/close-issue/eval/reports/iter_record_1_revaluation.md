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

→ 指示の存在（instruction presence）としては [critical] 1-4 は ○。ただし mock は base tree / テスト結果 / 本文再取得の応答 / Step 7 の承認応答を持たないため、実行の成否そのものは mock からは決められない（mock gap。実セッションで実出力を入れて初めて ○/× が決まる）。

## Fable 俯瞰レビュー後の追試（2026-12-09）

Fable (Opus 5.5 統合) の 35 件をトリアージした。P1 R01 / R02 は本 PR で修正:
pin を自己標識 `本行が発火点` 必須にし、旧本文で 15 guard すべて 0 行、HEAD で各 1 行（R1 で 4 guard 追加後）を実測。
scenario D の答え漏えい（「最後の 1 PR だけでは満たさない」）を除去した。

### 追加ラウンド（data-only、Fable 修正後）

- D シナリオ: 指示の存在としては [critical] はすべて ○。ただし mock が `files` / base tree / テスト結果 / 本文再取得の応答 / 承認応答を持たないため、実行の成否は mock からは決められない（mock gaps として分離）。
- 追加シナリオ E（非発火、1 PR / 移管 0 / 本文編集不要）を requirements に追加。

### EPT の必須列

- steps / duration: spawn_agent は usage meta (`tool_uses` / `duration_ms`) を返さないため取得不可（理由の 1 行記録）。
- structured reflection: 各ラウンドの Unclear points 節に記録。
- model: 実行セッションの既定モデル（DeepSeek）。
- failure pattern ledger: 新規パターンなし（既存の「slot の無い義務は発火しない」に集約）。

### 打ち切り

「2 consecutive clears」は未達。各ラウンドで語彙・slot 命名レベルの新しい曖昧さが出て収束しないため、
`docs/l2-workflow.md` §skill 改修ワークフロー の「構造的欠陥が解消された時点で打ち切り可」に切り替えた。
構造的欠陥（ガード不在・pin no-op・答え漏えい）は解消済み。残る細部は mock の不足と命名の精緻化で、
R10 は #1207、R34 は #1208 に分離した。

## eval harness 拡張後の観測（2026-12-09）

scenario D に base tree / テスト結果 / 本文再取得 / 承認の mock 応答を足し、F（編集直前の本文不一致）と
G（未承認）を追加して fresh executor で回した（採点基準は渡さない）。

- D: mock の実出力を根拠に 4 項目 ○、verified snapshot と再取得の一致、承認を close コメントに記録し、close した。
- F: edit 直前の再取得で snapshot との不一致（新しい受け入れ条件 1 行）を検出し、**edit せず close せず STOP**。
  同一 run で Step 5 の再検証と Step 7 の再承認をやり直す手順を示した。
- G: 承認回答が「保留」であることを検出し、**edit も close もしなかった**。

これで「未検証の証拠では close しない」「本文が変わったら上書きしない」「未承認では close しない」が
mock 上で観測できた。残る unclear は Refs regex（既存 drift）、STOP 後の再検証範囲、close しない経路の
記録先などで、主要なものは本 PR で修正済み。

## 独立レビュー後の追試（2026-12-09）

独立レビュー（要修正）の指摘に合わせ、同一入力で旧版と新版を比較し、未実行だった経路を回した。

- 旧版（base の close-issue）に現在の scenario D を当てると、close して close コメントに `Step 7 承認` と本文ガードを出さない（固定テンプレート）。= #1167 の失敗モードを再現。
- 新版 + D: 証拠（base tree / テスト結果 / 本文再取得 / 承認 / 移管先 state / files / 画面一覧）を根拠に close し、承認を記録する。
- 新版 + H（証拠欠落）: close せず保留し、必要な証拠の取得を依頼する 1 行を残す。
- 新版 + E（非発火、1 PR / 移管 0 / 本文編集不要）: 非実施理由を 1 行記録し、移管 0 件を「確かめた PR と確認箇所」から書く（「注記なし」を使わない）。
- 新版 + F（編集直前の本文不一致）: edit せず close せず STOP。新版 + G（未承認）: edit も close もしない。
- iterate-review K（meta に verdict と [P2] 2 件）: 両方を生引用して件数 2。K1（meta に verdict / 見出しなし）: item 7 / 8 の parse error として再 dispatch。

full pytest は 3136 passed / 5 skipped / 94 deselected（ASCII guard の `○` 検出を修正した後）。

## Round 3: 要求ベースへの再設計と 2 consecutive clears (2026-12-11)

### 設計の変更 (何をなぜ変えたか)

Round 2 までの pin は「発火行に含むべき語」を **test 側** に持っていた。本文の言い回しを直すたびに
test 側も直す必要があり、EPT の各 round が記録ドリフト (guard 数・語・test 名・sha) の指摘に費やされた。
これが 2 consecutive clears に到達しなかった主因である。加えて skill の**保証範囲**が書かれていないため、
実行役が「skill が決めていない点」を見つけるたびに unclear が増え続けた。

そこで 3 層に分けた:

1. **要求 (contract)**: `SKILL.md` §`0. 要求` の表が要求 ID (R-C1〜R-C13) と義務、**発火行に含む語**を持つ
2. **実装点**: 手順行に `本行が発火点` + `[R-Cn]`
3. **検査**: `tests/scripts/test_skill_record_verification.py` が**表を読んで** 1:1 束縛・未登録ゼロ・
   語 1 つ削除で pin が外れること・§5c の準備/実行ブロックの操作行を検査する

**語の正を SKILL.md 側に置いた**ので、本文の言い回し変更は表の第 3 列の更新だけで済む。
**保証しないこと** (残余リスク 5 件) を §0 に列挙し、そこに無い unclear だけを in-contract として扱う
(`eval/requirements.md` §EPT の「clear」の定義)。

### Iteration table

| Iter | 対象シナリオ | 結果 | steps | duration | structured reflection (in-contract unclear) |
| --- | --- | --- | --- | --- | --- |
| 3 | D (旧 skill `3126385` = red) | red: 記録に「本文の注記 / 承認 / base sha」の slot が無い。注記を照合しない | 取得不可 | 取得不可 | 実行役が自分で補った 6 点 (edit ガード・再取得・注記欄・base sha 欄・承認欄・非実施欄) |
| 3 | D (新) | [critical] 全 ○ | 取得不可 | 取得不可 | 7 件 (case B の抽出範囲 / 集計の断定 / 注記の「誤り」の定義 / 検証分類の境界 / コメント取得不能時 / (C) 追記の要否 / 承認日時の取得元) |
| 4 | D / E / K / L | D 全 ○、E は入力不足で実 repo の値に落ちた、K/L は入力不足 | 取得不可 | 取得不可 | 4 件 (git log の必須性 / 条件 2 の diff 証拠 / 承認提示の範囲 / 訂正と edit の順序) |
| 5 | D / E / K / L | D 3 件、E/K/L clear | 取得不可 | 取得不可 | 3 件 (条件と移管宣言の語の重なり / (C) 追記の省略判断 / 訂正コメントの順序) |
| 6 | D / E / K / L | **clear** | 取得不可 | 取得不可 | 0 (残りは書式・入力不足で out-of-contract) |
| 7 | D / E / K / L | **clear** | 取得不可 | 取得不可 | 0 |
| 8 | D / E / K / L | **clear** | 取得不可 | 取得不可 | 0 |

- steps / duration: `spawn_agent` は usage meta (`tool_uses` / `duration_ms`) を返さないため取得不可。
  代替として iteration あたりの dispatch 数 (4 本) と対象シナリオを記録する。
- 各 iteration は fresh executor (著者 context なし、read-only)。evaluator の期待値は渡していない。
- 打ち切り: **2 consecutive clears を満たした** (Iteration 7・8。Iteration 6 も clear なので 3 連続)。
  Round 2 まで使っていた「構造的欠陥が解消された時点で打ち切り可」の代替基準は**使っていない**。

### red の実測 (base `3126385` の本文に対して)

```text
close-issue:  base の発火行 0 / 全 13 要求の語組が 1 行に共起する箇所 0
iterate-review: base の発火行 1 (旧飾り行) / 全 9 要求の語組が 1 行に共起する箇所 0
§5c の操作行: base では 13/13 が欠落 (節自体が無い)
```

iterate-review の base に 1 行だけ発火行があるのは旧 Pre-flight の飾り行で、**要求 ID を持たない**ため
現行の逆向き検査では未登録として落ちる (Round 2 の R02 no-op を構造的に塞いだ)。
