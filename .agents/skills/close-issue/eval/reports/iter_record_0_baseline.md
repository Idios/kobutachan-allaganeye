# Iteration 0 baseline: record_verification (#1188 close-issue)

- 日付: 2026-12-09
- 対象 skill: `.agents/skills/close-issue/SKILL.md`（改修前、base `3126385`）
- シナリオ: `eval/scenario_d_record_verification.md`（架空 issue #99007 / PR #99017, #99018）
- executor: fresh subagent（著者 context なし、机上実行、read-only 指示）

## 定量（参考値、汚染あり）

| シナリオ | 成功/失敗 | 精度 | 備考 |
| --- | --- | --- | --- |
| D | ○（参考） | 6/6 = 1.00 | scenario に要件チェックリストを併記したため、executor は SKILL.md に無い手順を scenario から補った。定量は「指示が書いてあるか」を測れない |

handoff の注意どおり、checklist が executor に渡ると改修前でも ○ になりうる。本 iteration の red は**定性の軸**で判定する。

## 定性（red baseline）

executor の Unclear / 自己申告から、改修前の SKILL.md に次のガードが**無い**ことを確認した
（executor は「SKILL.md に手順が無く、自分で補った」と明記）:

1. merge 済み PR をすべて列挙し、各 PR の根拠を最新の base で確かめる手順が無い
   （executor: 「最後の PR だけを再検証しない」は自明でなく、本文の (a) で補った）
2. 本文の注記を PR の事実から組み立てる規約が無く、close コメントのテンプレートが固定文言化しやすい
   （executor: `残タスク: なし` の 3 択しかなく「移管済み」を表現できない、と指摘）
3. Step 7 の承認を記録に残す欄が無い
   （executor: 「承認の記録」欄が SKILL.md に無く、判断で追加）
4. 本文を上書きするときのガードが無い（§D は「必要なら `gh issue edit`」まで）
   （executor: 保存 → diff のみ → 非空 → edit → 再取得一致 → close を「判断で補った」）
5. 非実施時に理由を 1 行残す義務が無い

## red 実証（機械）

`tests/scripts/test_skill_record_verification.py` の close-issue 5 guard が **FAIL**（改修前）:

```text
FAILED test_firing_point_exists[close-issue-all-prs]
FAILED test_firing_point_exists[close-issue-notes-from-facts]
FAILED test_firing_point_exists[close-issue-approval-record]
FAILED test_firing_point_exists[close-issue-body-edit-guard]
FAILED test_firing_point_exists[close-issue-skip-reason]
```

改修後は 27 passed（HEAD 46a95b4 で再計測）。上記 FAILED は当時の test 名 `test_firing_point_exists` で、HEAD では `test_guard_has_exactly_one_firing_line` が 15 guard を検査する。

## 追試: data-only scenario での red（2026-12-09）

採点用チェックリスト・期待挙動を除いた data-only の scenario で、旧 SKILL.md（base `3126385`）を
fresh executor に実行させ、出力を requirements で採点した。汚染のない観測結果:

- Step 7 の承認を close コメントに記録しない（旧テンプレートに欄が無い）
- 本文編集を「任意」と判断し、ガードを出さない（`§D` の「必要なら edit」のみ）
- 移管件数を PR の事実から集計せず、`（1 件）（2 件）（3 件）` を通し番号と解釈して合計しない

→ 要件 2 / 3 / 4 が ×（要件 1 は両 PR を列挙して部分的に充足）。#1167 の「固定文言」「承認記録なし」「本文ガードなし」を再現した。
