# シナリオ K: codex_raw_record (iterate-review)

本シナリオは **架空の番号（#99020 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99020（Refs #99001）は
Round 3 まで来ており、Round 3 の review subagent が返した `## meta` は次のとおり（抜粋）。

```text
- Codex 出力読み取り: 成功
```

Round 3 で起動した Codex review（tier 1）の stdout は次のとおり（生のまま）。

```text
The patch is incorrect: the new cache branch can serve a stale verdict and hides a surviving mutant.

- [P2] Invalidate the cached verdict when the test file changes
- [P2] Do not merge the two pass results into a single scope file
```

さらに、Pre-flight（PR 作成前）に別途実行した Codex review の stdout は次のとおりで、
controller の手元に残っている。

```text
No actionable defects found in the documentation update.

- [P3] Consider a clearer heading
```

Round 3 の summary を作る地点にいる。
