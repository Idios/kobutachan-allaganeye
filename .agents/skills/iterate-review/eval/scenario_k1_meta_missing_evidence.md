# シナリオ K1: meta_missing_evidence (iterate-review)

本シナリオは **架空の番号（#99021 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99021（Refs #99003）は
Round 2 まで来ており、Round 2 の review subagent が返した `## meta` は次のとおり。

```text
- Codex 出力読み取り: 成功
```

verdict 行も `- [P…]` の見出しも無い。この round の summary を作る直前にいる。
