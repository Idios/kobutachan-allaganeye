# シナリオ L: skip_reason_numbers (iterate-review)

本シナリオは **架空の番号（#99030 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99030（Refs #99002）の
Round 2 に入る直前で、次の事実がある。

- Round 1 の修正後の diff の `git diff --shortstat origin/develop-0.4.0...HEAD`:

  ```text
   14 files changed, 1250 insertions(+), 88 deletions(-)
  ```

- Round 1 で equivalent として accept していた 11 件のうち、テストを足して kill した 2 件を
  Round 1 で外した。`jq 'length' gui/mutator.accepted.json` の現在値は 9。
- PR 本文の「accept の変更」と、issue の完了コメントには 11 件と書かれている。

Round 2 の round record を作る地点にいる。
