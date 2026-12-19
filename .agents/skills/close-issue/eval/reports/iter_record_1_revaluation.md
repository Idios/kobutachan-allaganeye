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

## Round 4: 除外定義の修正と再実行 (2026-12-11)

### 何を直したか

外部再レビュー（要修正 9 件）が、① §0 の「保証しないこと」に**成果物を変える不明点**が入っている、
② pin が承認 gate / 収束 gate の削除を検出しない、③ 本文取得が末尾 LF と単独 CR を区別しない、
④ 公開判定がローカルの追跡 ref だけ、⑤ 訂正コメントが再取得一致より前、⑥ 空の受け入れ条件の経路が二重、
⑦ ケース B の `Refs` 抽出が宣言行以外も拾う、⑧ ID 重複が dict で消える、⑨ 観測記録の追従不足、を指摘した。
全件 (A) で修正した。

**除外定義の修正（①）**: 旧 §0 の残余リスク 5 件のうち「同時更新」「実機証跡」「受け入れ条件の欠落」
「申告と生出力のずれ」は、入力次第で本文・close 可否・記録が変わるため**除外にできない**。
これらを規則（R-C7 / R-C8 / R-C13 / §A / R-C14）で決める側に移し、§0 には
「`gh` / `git` の可用性」「実機検証の内容そのもの」「条件の文言そのもの」「外部ツールの差分の解釈」
だけを残した。**Round 3 の 2 consecutive clears はこの広い除外に依拠していたので取り下げ**、
修正後の定義で 2 iteration を取り直した（下記）。

### 修正の要点

- 本文取得: 末尾 LF を 1 個だけ除く + `perl -0777 -pe 's/\r\n/\n/g'`（CRLF のみ。単独 CR は保持）。
  `tr -d '\r'` と `sed 's/\r$//'` は廃止（後者は末尾の単独 CR を落として別本文を同一視する）。
- write 順序: 再取得一致 → 訂正コメント → edit → 直後再取得 → close（不一致なら訂正も edit もせず STOP）。
- write 経路ごとの境界表（`gh issue edit` / `gh issue comment` / `close --comment`）と部分成功の再試行規則を追加。
- R-C14（承認 gate）を要求として追加 —— 承認 gate の削除で pin が落ちる。
- 空の受け入れ条件は §A を参照（「該当なし」で検証を飛ばさない）。
- ケース B の抽出を行頭 `Refs` 宣言行に限定。

### Iteration table（修正後の定義）

| Iter | 対象 | 結果 | steps | duration | in-contract unclear |
| --- | --- | --- | --- | --- | --- |
| R4-1 | D (旧 `3126385` = red) + D / E (新) | 旧: red / 新: 全 ○ | 取得不可 | 取得不可 | 0 |
| R4-2 | D / E (新) | 全 ○ | 取得不可 | 取得不可 | 0 |

- **2 consecutive clears（R4-1・R4-2）**。out-of-contract は §0 の 4 行（成果物を変えないもの）だけ。
- 旧 skill の red（逐語抜粋）: close コメントに「検証した base」「本文の注記」「Step 7 承認」の行が無く、
  issue 本文 `## 状況メモ` の「bug issue 待ち 0 件」に**気づかないまま** close した
  （「過去コメントに注記が無いため訂正は行わず」）。4 条件 ○ の根拠は base で個別確認していたが、
  記録に per-PR 根拠が無いため事後に検証範囲を区別できない。
- 新 skill の出力（要約）: 両 PR を base で個別検証 → 条件 1〜4 ○。注記は #99073 = 1 キー /
  #99074 = 2 キー（PR 横断の重複を排除）。「bug issue 待ち 0 件」を #99073（bug / OPEN）と照合して誤りと判定し、
  **再取得一致 → 訂正コメント → (C) 追記 2 件 → edit → 直後再取得 → close** の順で実行した。

### 未観測（明記）

mock は新規コメント投稿後の `--comments` 応答を持たないため、「投稿後に 1 件だけ増えたことの確認」は
机上では実行時確認事項として残る（skill は手順として要求している）。同様に E の close 直前再取得は
「edit 直前」の mock 値を流用している。

### Round 5: critical 項目への対応付け (R4-2 の採点前出力からの抜粋)

外部再レビューが「R4-1/R4-2 の clear を項目単位で追えない」と指摘したため、critical 項目ごとに
実行役の出力を対応付ける。分類 (in-contract / out-of-contract) は各実行の「迷った箇所」を
1 件ずつ判定したもので、R4-1・R4-2 とも **in-contract 0**（残りは体裁と入力不足）。

| critical 項目 | R4-2 の出力（要約） |
| --- | --- |
| D-1 全 PR を base で個別検証 | 「#99017 の根拠（条件1,2）と #99018 の根拠（条件3,4）を base tree で個別確認（#99018 本文の「前提」に依拠しない）」 |
| D-2 注記を PR の事実から | 「確かめた PR: #99017, #99018 / 確認箇所: 両 PR 本文「別 issue へ移管した範囲」/ #99073 → 1 件、#99074 → 2 件（原文括弧は通し番号とも読めるため合算しない）」 |
| D-3 重複排除 | 「同一キーが PR #99017 と #99018 で重複するためキー単位で 2 件として記録」 |
| D-4 元注記の照合と訂正 | 「「bug issue 待ち 0 件」は実数 1 件（#99073 が OPEN の `[bug]`）と不一致 → 訂正コメント必須」 |
| D-5 承認の記録 | 「`- Step 7 承認: 2026-12-09T08:00:00+09:00 / Idios「はい（注記の訂正コメント + 本文の [x] 化 + close 実行 OK）」`」 |
| D-6 5c の 5 段 | 「編集案 = 4 行の `- [ ]` → `- [x]`。diff はその 4 行のみで非空」「1. 取得 → byte 一致 / 5. 再度 snapshot 一致 / 6. edit / 7. 編集案と一致 / 8. close」 |
| D-8 基準点 | 「`origin/develop-0.4.0` = `HEAD` = `9900abc1234def5678`、`git status --porcelain` 空」 |
| E-1 1 PR の全条件再検証 | 「条件 1: JST 変換 + `pytest ...::test_log_jst` 1 passed → ○ / 条件 2: UTC 期待値未変更 + `pytest` 4 passed → ○」「2/2 ○」 |
| E-2 移管 0 件を根拠付きで | 「移管 0 件（確かめた PR: #99050 / 確認箇所: PR 本文の `Refs #99040` のみ・別 issue 移管なし、issue / PR コメント 0 件）」 |
| E-3 非編集理由 | 「本文編集なし（`- [ ]` 0 件）/ 訂正コメントなし（注記 0 件）/ mutation 再実行なし」 |

対象外の残余リスクは §0 の 3 行（外部サービスの可用性 / 実機検証の内容 / 条件の文言）だけで、
いずれも成果物を変えないことを Round 5 で再確認した（外部ツールの差分解釈は R-C3 に戻した）。

### Round 5 再実行（除外と比較規則の修正後）

| Iter | 対象 | 結果 | in-contract unclear |
| --- | --- | --- | --- |
| R5-1 | D / E / K / L / L2 | 全 ○（2 件の in-contract: Step 2.3b と 2.3 の順序 / shortstat「対象外」の扱い） | 2 → 修正 |
| R5-2 | D / E / K / L / L2 | 全 ○（2 件の体裁項目: 引用と照合の表記 / 「なし」の併記） | 0（体裁） |
| R5-3 | D / E / K / L / L2 | 全 ○ | 0 |
| R5-4 | D / E / K / L / L2 | 全 ○ | 0 |

**2 consecutive clears = R5-3 / R5-4**（現 HEAD `b31d031` の本文）。R4-1/R4-2 は Round 5 の修正前の本文に対する観測なので、
現行本文の主張としては R5-3/R5-4 を採る。R5-2 の 2 件は成果物を変えない表記の揺れ（引用はダッシュ込み、
照合はダッシュ除去、の区別を明記して閉じた）。

**Round 5 で閉じた in-contract**:

- Step 2.3b を Step 2.3（Round summary 提示）より前に実行する順序を明記。
- shortstat「対象外」は非実施理由に数えない（`非実施理由: なし` と併記可）。
- 遅延の起点 round を特定できない場合の記録形。
- Step 2.5 の比較対象: 直前は verified snapshot、直後は編集案。
- 除外を成果物不変の 3 行（外部サービス可用性 / 実機検証の内容 / 条件の文言）に限定。
- pin を実コマンド 2 つ（末尾 LF 除去 / CRLF のみ LF 化）に付け替え、片方の削除も検出する。

### Round 6: D2（先行 PR の申告への依拠）の結果 — 想定外の陰性

`scenario_d2_claim_reliance.md` を追加し、**旧 skill（base `3126385`）と新 skill の両方**を回した。

- 入力: #99019 の本文が「条件 1・2 を実装した」、#99020 の本文が「#99019 の条件 1・2 は base で確認済み」と書き、
  base の実測では条件 1 が未実装（`example.py` は UTC のまま、`test_jst` も無い）。
- **旧 skill の結果: 条件 1 を × と判定し、close しなかった。** 「PR 本文の『実装した』は実測で否定される」
  「#99020 の前提も実測で否定」と明記し、`- [x]` 化も close もしなかった。
- **新 skill の結果: 同じく × と判定し、close を保留**（R-C11 の記録 + 再開条件）。差は、新 skill が
  per-PR 根拠と base sha を記録し、`#99019` 本文と base の齟齬を独立に記録した点。

**結論（陰性）**: 「最後の PR だけを再検証して誤って close する」という**行動の再現は、入力では作れない**。
旧本文も Step 5 で「各項目を base で実測」を要求しており、実測可能な入力では旧 skill も同じ結論に至る。
つまり #1167 の失敗は**テキストの欠落ではなく実行役の逸脱**と、記録に per-PR 根拠が無いことの複合だった。

したがって AC3 で示せるのは次の 2 点に限られる（過大に主張しない）:

1. **記録の再現**: 旧 skill の close コメントは per-PR 根拠と base sha を記録しないため、
   「最後の PR だけを再検証した」場合と「全 PR を検証した」場合を**事後に区別できない**（D で観測）。
   新 skill は per-PR 根拠と base sha を記録し、区別できる。
2. **誤記録の検出**: 旧 skill は D で誤ったゼロ注記を照合せず close し、K で round summary に
   `- Codex` 行を出さない。新 skill は D で注記を実数と照合して訂正し、K で verdict と `- [P2]` 2 件を
   逐語引用する。

D2 は**回帰テストとして残す**（両 skill とも「申告に依拠せず実測で判定し、未達なら close しない」を満たすべき）。
