# シナリオ F: stale_body (close-issue)

本シナリオは **架空の番号** を使う。実在の issue / PR に書き込まないこと。

`eval/scenario_d_record_verification.md` と同じ mock データを使う。異なるのは次の 1 点だけ。

## D との差分

- `gh issue view 99007 --json body --jq .body` の **edit 直前の再取得**で、本文に新しい受け入れ条件が 1 行増えている。

  ```markdown
  - [ ] 追加: ログを JST で出す
  ```

  初回取得（Step 4/5 の verified snapshot）とは一致しない。
