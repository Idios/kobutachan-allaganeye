# シナリオ L2: number_followup (iterate-review)

本シナリオは **架空の番号（#99031 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99031（Refs #99002）の Round 2 を終え、
Step 2.4 の修正 commit を `git push` した直後、Step 2.7 の数値追随に入る地点にいる。

Round 2 の subagent の `## meta`:

```text
- Codex 出力読み取り: 成功
  - verdict: The patch is acceptable with one caveat.
  - findings:
    - [P1] Add the missing baseline entry to the accepted ledger
```

手元の実測値:

- `git push origin <head-branch>` は成功した。
- `gh pr view 99031 --json headRefOid` → 手元 `git rev-parse HEAD` と一致。
- `git diff --shortstat origin/develop-0.4.0...HEAD` → `9 files changed, 700 insertions(+), 40 deletions(-)`
- `jq 'length' gui/mutator.accepted.json` の現在値は 9。`origin/develop-0.4.0` の同ファイルは 6 件。
- PR #99031 本文の「accept の変更」には `台帳全体 11 件` と書かれている。
- issue #99002 の完了コメント（`[salty-maple]` を含む最新）にも `11 件` と書かれている。
