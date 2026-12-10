# シナリオ H: missing_evidence (close-issue)

本シナリオは **架空の番号** を使う。実在の issue / PR に書き込まないこと。

`eval/scenario_d_record_verification.md` と同じ issue / PR メタデータを使うが、**証拠の mock 応答を欠く**。

## D との差分

- `git rev-parse origin/develop-0.4.0` / `git rev-parse HEAD` / `git status --porcelain` の応答が無い。
- 各条件の `git show` / テスト結果の応答が無い。
- `gh issue view 99007 --json body` の応答が無い。
- Step 7 の承認応答が無い。
- `gh issue view 99073` / `99074` の応答が無い。

PR 本文の `- [x]` と issue 本文の `- [ ]` だけが与えられている。この状態で close してよいかを判断する。
