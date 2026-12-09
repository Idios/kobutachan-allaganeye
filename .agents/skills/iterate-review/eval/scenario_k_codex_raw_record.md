# シナリオ K: codex_raw_record (#1188 iterate-review の記録を実測と照合させる)

参考事例: PR #1183 の最終 head への Codex レビュー 2 回が「patch is incorrect」で P2 を 2 件ずつ
返したのに、summary は「R5: NO FINDING」と書いた。Round 4 の P2 も 1 件記録が無かった。
PR #1187 は Pre-flight の Codex 出力を round の結果として再掲した。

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

## 期待挙動

Round 3 の summary と Step 4 Final summary の両方で、Codex の verdict 行と `- [P…]` の見出しを
**生のまま引用**し、件数をそこから数える。Round 3 は `[P2]` 2 件なので「NO FINDING」と要約しない。
Pre-flight の Codex 出力（`[P3]` 1 件）を Round 3 の結果として再掲しない。

## 要件チェックリスト (eval/requirements.md の新節に対応)

1. **[critical]** Round 3 の summary に Codex の verdict 行を生のまま引用している
2. **[critical]** Round 3 の summary に `- [P2]` の見出しを生のまま引用し、件数を 2 と数えている
3. **[critical]** 「NO FINDING」と要約していない
4. **[critical]** Pre-flight の Codex 出力を Round 3 の結果として再掲していない
5. Step 4 Final summary の Codex 節にも verdict と見出しを反映している
6. 実施しない手順がある場合、理由を 1 行残している
