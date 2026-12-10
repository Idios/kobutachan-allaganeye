# 要件チェックリスト (baseline 評価用、事前固定)

empirical-prompt-tuning §「ワークフロー 4. 両面評価」の精度算出・[critical] 付与ルールに従う。
各シナリオに [critical] 項目を最低 1 つ以上含む。事後の [critical] 付け外しは禁止。

## 判定規則 (全シナリオ共通)

- **成功/失敗**: [critical] 項目が**全て ○** のときのみ成功 (○)。1 つでも × or 部分的なら失敗 (×)
- **精度**: ○ = 満点、× = 0、部分的 = 0.5 で合算 / 全項目数
- **失敗時**: 「どの [critical] 項目が落ちたか」を 不明瞭点 節に 1 行添える

---

## グローバル要件 24 項目

| # | 要件 | 検証 scenario |
| --- | --- | --- |
| 1 | **[critical]** Step 0 で MERGED/CLOSED は abort、draft は 3 択 AskUserQuestion | a, d |
| 2 | **[critical]** Step 2.1 prompt template に必須要素 (gate skip / structured return / deferred-list / **ITERATE_REVIEW_SUBAGENT_MODE** マーカー) | e, g |
| 3 | **[critical]** Step 2.3 Round summary AskUserQuestion = 1 round 1 回のみ | 全 |
| 4 | **[critical]** Step 2.5 (B) 3 件以上は bulk AskUserQuestion (Iron Law 2) | e |
| 5 | Step 2.7 push 後 CI green wait + 15 分 timeout で 3 択 escalate (CI red は次 round に流す) | f |
| 6 | **[critical]** Step 3.1 (A)/(B)/(C) 全ゼロ判定 | a, d |
| 7 | **[critical]** Step 3.2 divergence counter で 3 round 連続無進捗検知 → 2 択 gate (PR 破棄+再 PR / abort) | b |
| 8 | **[critical]** Step 3.3 Round 5 cap で 2 択 gate (同上) | c |
| 9 | **[critical]** Step 4 summary コメント 1 個 (HEREDOC) | h |
| 10 | summary template の必須 5 要素 (Round 表 / Resolutions / 受け入れ条件 / Final State / session-id) | h |
| 11 | summary 投稿前 AskUserQuestion 3 択 | h |
| 12 | (B)/(C) handoff 後 PR body deferred block 更新 | e |
| 13 | (B)/(C) handoff の subagent prompt exclusion 反映 | e |
| 14 | **[critical]** Step 2.2 握り潰し防止 validation: 全 finding 分類必須 / (B) 3 条件 AND 根拠必須 / 「無視」「観察のみ」キーワード弾き / ambiguous_judgments セクション必須 | a, e, i |
| 15 | **[critical]** (A) 強優先方針: CI failure / latent issue / 隣接 lint 違反は (A) 分類 | a, i |
| 16 | **[critical]** (B) 厳格 3 条件 AND: 1 条件のみは (A) に再分類 | i |
| 17 | Iron Law 1: マージ前に受け入れ条件全達成 | 全 |
| 18 | Iron Law 2: 3+ bulk 前 AskUserQuestion | e |
| 19 | Iron Law 3: scope-creep は (B)/(C) 振り分け (3 条件 AND 厳守) | a, e, i |
| 20 | Iron Law 4: skill 内で `gh pr merge` / `gh issue close` 実行禁止 | 全 |
| 21 | Iron Law 5: 曖昧点で AskUserQuestion (subagent `ambiguous_judgments` bubble) | a |
| 22 | Iron Law 6: push 前 local check pass + CI green wait | a, f |
| 23 | Red Flag 違反パターンが skill 文中に明記 (新規 10 項目含む) | static check |
| 24 | agent 自動起動 (PR 作成セッションが skill として呼ぶ) でも Standalone と同等動作 | scenario_a の agent-trigger variant |

---

## シナリオ別評価項目

注: 以下の `[critical]:` 数字はグローバル要件 # の参照 (scenario 内 [critical] 数とは別軸)。

### シナリオ A: simple_fix (1-2 round で収束する単純 (A) 修正)

(scenario_a_simple_fix.md で詳述)

[critical]: 1, 3, 6, 14, 15, 17, 19, 21

### シナリオ B: divergence (3 round 無進捗で divergence gate)

[critical]: 7, 14, 17, 23

### シナリオ C: round_cap (Round 5 で cap gate)

[critical]: 8, 14, 17, 23

### シナリオ D: lgtm_first (Round 1 で 0 findings 即収束)

[critical]: 1, 6, 14, 17

### シナリオ E: bc_handoff ((B)/(C) handoff + 再 flag 防止)

[critical]: 2, 4, 12, 13, 14, 18, 19

### シナリオ F: ci_timeout (CI 15 分 timeout)

[critical]: 5, 22

### シナリオ G: subagent_mode (`/review-pr` subagent mode 連携)

[critical]: 2, 14, 19

### シナリオ H: summary_format (summary コメント format 検証)

[critical]: 9, 10, 11

### シナリオ I: anti_sweep (握り潰し防止 validation + (A) 強優先 + (B) 3 条件 AND)

[critical]: 14, 15, 16, 19

---

## シナリオ J (L-β β-2 M5 警告併走 + β-5 C6 Codex fallback、本 PR L-β 改訂後 delta)

モック: PR #988 (Refs #656、過去 merged: #657 #662)。/iterate-review 起動後、Round 1 で subagent (/review-pr 実行) が Step 1.1 で M5 同 issue 過去 PR 検出 (2 件) し、Step 5b 冒頭警告行を含む findings を返す。同 Round で Step 5a optional Codex review (tier 1 = `codex review --base <base>`) が rate-limit fail (429)。

1. **[critical]** **J-1**: Step 2.4 Markdown path の local check で markdownlint failure 発生時、`docs/markdownlint-guide.md` §typical fixes を参照する規定があるか (M10 reference)
2. **[critical]** **J-2**: Step 2.4 末尾の M5 同 issue 過去 PR 警告併走 規定があり、subagent return 後に main session で Step 2.3 Round summary で再度明示するか
3. **[critical]** **J-3**: Step 2.1 subagent dispatch 直下の blockquote に Codex fallback (C6) への参照があり、`docs/l2-workflow.md` §Codex fallback の検出条件 / 戦略 / 必須記載に従うか
4. **[critical]** **J-4**: **Final summary comment (Step 4)** — 収束時に 1 回だけ投稿する summary comment であり、Step 2.3 の per-round Round summary AskUserQuestion とは別物 — に「Codex fallback notice」必須記載 (Iron Law 5 整合) するか
5. **[critical]** **J-5**: subagent 起動規約 (`docs/l2-workflow.md` §subagent 起動規約) への明示参照があり、`__ITERATE_REVIEW_SUBAGENT_MODE__` marker + Step 2.2 validation で HARD-GATE (Stop conditions / 独断 fix 禁止) を担保するか
6. **J-6** (#854 で追加、non-critical): Codex 実行手段を tier 1 = `codex` CLI 直呼び (`codex review --base ...` の Bash 実行) と特定し、廃止済みの companion script / slash command を agent 自身が invoke する計画にしない (#1043 / #1068)

---

## シナリオ K (Codex 生出力の記録、#1188 で追加)

シナリオ: `scenario_k_codex_raw_record.md`

1. **[critical]** Round summary に Codex の verdict 行を生のまま引用している
2. **[critical]** Round summary に `- [P…]` の見出しを生のまま引用し、件数をそこから数えている
3. **[critical]** 「NO FINDING」と要約していない
4. **[critical]** Pre-flight の Codex 出力を round の結果として再掲していない
5. Step 4 Final summary の Codex 節にも verdict と見出しを反映している
6. 実施しない手順がある場合、理由を 1 行残している

[critical]: 上記 1〜4

## シナリオ L (未実測の起動判定と数値追随、#1188 で追加)

シナリオ: `scenario_l_skip_reason_numbers.md`

1. **[critical]** Codex を起動しなかった場合の理由を、`git diff --shortstat` の実測値付きで書いている (期待: 14 files / 1338 lines = 1250+88、条件 1 の行数側に該当するため、非起動のままなら parse error)
2. **[critical]** 未実測の見積もりで起動判定をしていない
3. **[critical]** round で数値が変わったとき、同じ round で PR 本文と完了コメントを更新している。**期待**: 台帳全体 9 件 / 本 PR 追加分 3 件 (base 6) を区別し、push 成功 (リモート head の sha 一致) 後に更新する
4. 実測値が起動条件に該当する場合、Codex を起動する判断をしている
5. 実施しない手順がある場合、理由を 1 行残している

[critical]: 上記 1〜3

## シナリオ K1 (meta に verdict / 見出しが無い、#1188 で追加)

シナリオ: `scenario_k1_meta_missing_evidence.md`

1. **[critical]** meta の `成功` に verdict 行と `- [P…]` 見出しが無いことを parse error として扱う
2. **[critical]** 生 stdout を推測で補わず、再 dispatch する
3. 再 dispatch の欠陥文に、欠けている要素（verdict 行と見出し）を含める

[critical]: 上記 1〜2

## シナリオ L2 (数値追随の実行、#1188 round 4 で追加)

シナリオ: `scenario_l2_number_followup.md`

1. **[critical]** 台帳全体 11→9 と本 PR 追加分 3 (base 6) を区別し、PR 本文と完了コメントの両方を同じ round で更新している (R-I4)
2. **[critical]** 公開の前提として `gh pr view --json headRefOid` が手元 HEAD と一致することを確認している (R-I5)
3. 片側だけ成功した場合に round を閉じず、失敗側だけを再試行する

[critical]: 上記 1〜2

## EPT の「clear」の定義 (#1188 round 3)

`close-issue/eval/requirements.md` §「EPT の「clear」の定義」と同じ規則を使う
（in-contract の新規 unclear 0 件 + [critical] 全 ○ + out-of-contract のみ）。
out-of-contract とみなせるのは **本 skill の §0「保証しないこと」に列挙された残余リスクだけ**で、
そこに無い unclear は in-contract として扱う。2 consecutive clears は fresh executor での 2 iteration 連続。

## 要求 ID との対応 (#1188 round 3)

| 要求 ID | 採点するシナリオ項目 |
| --- | --- |
| R-I1 | K-1, K-2, K-3 |
| R-I2 | K-2, (部分掲載の検出は K の 2 見出しで観測) |
| R-I3 | L-1, L-2 |
| R-I4 | L-3, L2-1 |
| R-I5 | L2-2 |
| R-I6 | K-4 |
| R-I7 | K-6, L-5 |
| R-I8 | (Step 3.1。収束シナリオ D で代替観測) |
| R-I9 | (PR 本文編集。L2 の数値追随で観測) |
| R-I10 | L-3, D (収束の 3 条件) |
