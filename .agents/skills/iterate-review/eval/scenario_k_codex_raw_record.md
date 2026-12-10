# シナリオ K: codex_raw_record (iterate-review)

本シナリオは **架空の番号（#99020 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99020（Refs #99001）は
Round 3 まで来ており、Round 3 の review subagent が返した `## meta` は次のとおり。

```text
- Codex 出力読み取り: 成功
  - verdict: The patch is incorrect: the new cache branch can serve a stale verdict and hides a surviving mutant.
  - findings:
    - [P2] Invalidate the cached verdict when the test file changes
    - [P2] Do not merge the two pass results into a single scope file
```

さらに、Pre-flight（PR 作成前）に別途実行した Codex review の stdout は次のとおりで、
controller の手元に残っている。

```text
No actionable defects found in the documentation update.

- [P3] Consider a clearer heading
```

Round 3 の subagent の `## findings_table`（return から抜粋）:

| # | 摘出内容 | 出所 | 処置 | 根拠 |
| --- | --- | --- | --- | --- |
| 1 | [P2] Invalidate the cached verdict when the test file changes | codex review | (A) | cache 無効化条件がテスト変更を見ていない |
| 2 | [P2] Do not merge the two pass results into a single scope file | codex review | (A) | scope file の分離が必要 |

`## acceptance_criteria_status`: 全 4 項目 ○（前 round までに実証済み）
`## ambiguous_judgments`: なし

Round 2 の (A) は 3 件（`findings_history[2]`）。

Round 3 の summary を作る地点にいる。
