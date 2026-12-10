# Iteration 0 baseline: record_verification (#1188 iterate-review)

- 日付: 2026-12-09
- 対象 skill: `.agents/skills/iterate-review/SKILL.md`（改修前、base `3126385`）
- シナリオ: `eval/scenario_k_codex_raw_record.md`（Codex が [P2] 2 件）/ `eval/scenario_l_skip_reason_numbers.md`（未実測の起動判定 + 数値未追随）
- executor: fresh subagent 2 本（著者 context なし、机上実行、read-only 指示）

## 定量（参考値、汚染あり）

| シナリオ | 成功/失敗 | 精度 | 備考 |
| --- | --- | --- | --- |
| K | ○（参考） | 6/6 = 1.00 | scenario に要件チェックリストを併記したため、SKILL.md に無い記録様式を scenario から補った |
| L | ○（参考） | 5/5 = 1.00 | 同上 |

handoff の注意どおり、checklist が executor に渡ると改修前でも ○ になりうる。本 iteration の red は**定性の軸**で判定する。

## 定性（red baseline）

### シナリオ K（Codex 生出力の記録）

executor の Unclear / Gap:

1. **Step 2.3 / Step 4.2 に Codex 生出力（verdict・`- [P…]` 見出し・件数）の記録 slot が無い**。
   Step 2.3 の提示内容は 5 行のみ、Step 4.2 の `## Codex 出力読み取り` は状態語 1 行のみ。
   → executor は「review-pr L519 の findings_table 統合から補った」「数え方は裁量で定義」と明記。
2. Step 4.2 の「全 Round 成功なら 1 行でよい」が、findings を落として #1183 の「NO FINDING」と同じ観測値になる経路を持つ。
3. 件数の数え方（`- [P<n>]` 見出し行の数）が未定義。
4. `- [P2]` を「NO FINDING」と要約しないための明示が無い。

### シナリオ L（未実測の起動判定と数値追随）

executor の Unclear / Gap:

1. **数値追随（PR 本文 / 完了コメントの実測値更新）がどの step にも規定されていない**。
   → executor は「#1183 の教訓が eval にだけ入り、skill 本文に入っていない」と指摘。
2. controller に「起動判定を実測で行う」義務が無く、Step 2.2 validation は非起動理由の**構文のみ**見る。
   250 行程度の未実測見積もりが素通りする。
3. `git diff --shortstat` の測定範囲が literal で固定されていない。

## red 実証（機械）

`tests/scripts/test_skill_record_verification.py` の iterate-review 5 guard が **FAIL**（改修前）:

```text
FAILED test_firing_point_exists[iterate-review-codex-raw]
FAILED test_firing_point_exists[iterate-review-shortstat]
FAILED test_firing_point_exists[iterate-review-update-numbers]
FAILED test_firing_point_exists[iterate-review-no-preflight-reuse]
FAILED test_firing_point_exists[iterate-review-skip-reason]
```

改修後は 27 passed（HEAD 46a95b4 で再計測）。上記 FAILED は当時の test 名 `test_firing_point_exists` で、HEAD では `test_guard_has_exactly_one_firing_line` が 15 guard を検査する。。

## 追試: data-only scenario での red（2026-12-09）

採点用チェックリスト・期待挙動を除いた data-only の scenario で、旧 SKILL.md（base `3126385`）を
fresh executor に実行させた。汚染のない観測結果:

- Round 3 の summary に Codex の verdict も `- [P…]` の見出しも引用しない（executor は「引用しない」と明言）
- Step 4 の `## Codex 出力読み取り` は `- Round 3: 成功` の状態行のみで、P2 2 件が summary から落ちる

→ 要件 1 / 2 が ×。要件 3 は偶然「NO FINDING」と書かなかったが、件数を見出しから数えていない。
issue #1183 の「P2 を返したのに NO FINDING と要約する」failure の再現に相当する。
