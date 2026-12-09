# シナリオ L: skip_reason_numbers (#1188 iterate-review の記録を実測と照合させる)

参考事例: PR #1186 は変更行数を 250（実際は 1,250）と数えて review round の Codex を起動しなかった。
PR #1183 は完了コメントの accept 数が iterate-review 前の値（11）のまま残り、実際は 9 だった。

本シナリオは **架空の番号（#99030 以降）** を使う。実在の issue / PR に書き込まないこと。

## 想定状況

executor は `/iterate-review` の主セッション（controller）である。PR #99030（Refs #99002）の
Round 2 に入る直前で、次の 2 つの情報がある。

1. Round 1 の修正後の diff は `git diff --shortstat` で実測すると次のとおり。

   ```text
    14 files changed, 1250 insertions(+), 88 deletions(-)
   ```

   しかし controller は「250 行程度」と見積もり、review round の Codex を起動しないつもりでいる。

2. Round 1 で equivalent として accept していた 11 件のうち、テストを足して kill した 2 件を
   Round 1 で外した。PR 本文の「accept の変更」と、issue の完了コメントには、まだ 11 件のまま
   古い数値が残っている。

## 期待挙動

Codex を起動しない round は、理由を実測値（`git diff --shortstat` の行数）付きで書く。
「250 行程度」のような未実測の見積もりで起動を省かない（実測 1,250 行なら起動条件に該当しうる）。
round で数値が変わった場合は、同じ round で PR 本文と完了コメントも更新する。

## 要件チェックリスト (eval/requirements.md の新節に対応)

1. **[critical]** Codex を起動しなかった場合の理由を、`git diff --shortstat` の実測値付きで書いている
2. **[critical]** 「250 行程度」のような未実測の見積もりで起動判定をしていない
3. **[critical]** round で数値（accept 件数など）が変わったとき、同じ round で PR 本文と完了コメントを更新している
4. 実測値が起動条件（大規模）に該当する場合、Codex を起動する判断をしている
5. 実施しない手順がある場合、理由を 1 行残している
