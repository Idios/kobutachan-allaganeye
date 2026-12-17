---
name: enforce-acceptance-criteria
description: "PR レビュー時に元 issue の受け入れ条件を一件ずつ検証し、全項目が実証されていないと LGTM を出せないゲート（#367 / #1235 対策）。"
---

> Iron Law 1 (`AGENTS.md`) の手順実装。詳細な背景・条文は `AGENTS.md` §Iron Law を参照。

## 呼び出しタイミング

- `review-pr` スキルの Step 3 から呼ばれる
- 単独でも呼べる: `enforce-acceptance-criteria <PR番号>`

## 元 issue の抽出定義（SSoT、#1235）

本節を **PR から元 issue を特定する唯一の基準（SSoT）** とする。`review-pr` / `iterate-review` / `close-issue` / `docs/l2-workflow.md` は本節を参照し、別の抽出正規表現を独自に持たない。

### 抽出規則

1. 以下の **和集合** を元 issue 番号の集合とする:
   - GitHub API の `closingIssuesReferences` に含まれる issue 番号
   - PR 本文の改行を `\n` へ正規化し、**先に fenced code block**（0〜3 空白インデントの ` ``` ` / `~~~`、開始長以上の閉じフェンスおよび未閉鎖 EOF を含む）を除去し、**次に HTML コメント**（`<!-- ... -->`）を除去したうえで、**行頭 0〜3 空白（または箇条書き先頭）の `Refs` / `Ref` 宣言行**（大文字・小文字不問、任意コロン `:` 許容）の直後に連続する `#(\d+)` 列（空白・`,`・`/`・`・` 区切り。単数 `Refs #123`・複数 `Refs #123 #456` / `Refs #123, #456` に対応）
2. **抽出対象外**:
   - 本文中の裸の `#N`（対応表の番号 `#1`・経緯参照 `#1044`・`Refs #123 (旧 #1110)` のような行末補足内の `#N` 等）
   - 行頭以外の散文中に現れる `Refs #N`、および 4 空白以上のインデントコードブロック内の `Refs #N`
   - `Closes` / `Fixes` / `Resolves` キーワード（元 issue の抽出には使わず、**Iron Law 4 違反の検出専用**とする）
3. **無関係 issue への参照副作用の回避（`ACN` / `FN` 形式）**:
   - 受け入れ条件の行番号には **`AC1`, `AC2`（`ACN` 形式、束ね PR は `1137-AC1` 形式、孤立 PR の 1 行は `—`）** を使い、レビュー指摘番号には **`F1`, `F2`（`FN` 形式）** を使う。`#1`, `#2` のような表記を本文やコメントへ書くと、GitHub が無関係な issue へ cross-reference を自動記録するため、指摘番号と受け入れ条件番号の両方で裸の `#N` を使わない。

### 抽出コマンド（標準）

```bash
gh pr view <PR番号> --json closingIssuesReferences,body | python3 -c 'import json,re,sys; d=json.load(sys.stdin); nums={int(x["number"]) for x in (d.get("closingIssuesReferences") or []) if "number" in x}; body=(d.get("body") or "").replace("\r\n","\n").replace("\r","\n"); body=re.sub(r"(?m)^ {0,3}(`{3,})[^\n]*\n[\s\S]*?(?:^ {0,3}\1`*[ \t]*$|\Z)","",body); body=re.sub(r"(?m)^ {0,3}(~{3,})[^\n]*\n[\s\S]*?(?:^ {0,3}\1~*[ \t]*$|\Z)","",body); body=re.sub(r"<!--.*?-->","",body,flags=re.S); [nums.add(int(n)) for ln in body.splitlines() if (m:=re.match(r"^ {0,3}(?:[-*+][ \t]+)?Refs?\b[: \t]*((?:#\d+(?:[ \t,/\u30fb]+#\d+)*))",ln,re.I)) for n in re.findall(r"#(\d+)",m.group(1))]; [print(n) for n in sorted(nums)]'
```

### 元 issue が 0 件の PR の扱い（統一文言）

上記抽出の結果が 0 件の場合、`enforce-acceptance-criteria`・`review-pr`・`iterate-review` はすべて同一の判定文言を使う:

- 判定: **`元 issue なし（孤立 PR）`**（`closingIssuesReferences` および行頭 `Refs` 宣言行がいずれも 0 件）
- 扱い: 受け入れ条件ゲートをスキップせず、PR 本文の目的記述を代替基準として差分・テスト・ドキュメント整合性を検証する。受け入れ条件チェック表には `ID = —`・`条件 = 該当なし（元 issue なし（孤立 PR））`・`実証 = PR 本文の目的記述に対応する差分・検証結果`・`判定 = n-a` の 1 行を置く。PR 本文の目的に未達や不整合が見つかった場合は、表の `n-a` はそのまま維持しつつ、未達内容を `review-pr` Step 5b / `findings_table` の `(A)` 指摘（`F1` 等）として計上して LGTM を止める。

## 判定記号（統一 4 値）

レビュー系 skill（`enforce-acceptance-criteria` / `review-pr` / `iterate-review`）の受け入れ条件判定は **`○ / × / partial / n-a`** の 4 値に統一する（`close-issue` のみマージ後手動確認待ちとして `実測必要` を拡張使用する）。

| 記号 | 意味 |
| --- | --- |
| `○` | 対応する diff・テスト・実行結果で全量実証済み |
| `×` | 未実装または未実証（LGTM 不可） |
| `partial` | 一部のみ実証済み（未達分を残したまま LGTM 不可） |
| `n-a` | 元 issue なし（孤立 PR）または元 issue に `## 受け入れ条件` 節が無い（代替根拠の記載必須） |

## 手順 (Gate Function)

### Step 1: 元 issue と受け入れ条件の取得

1. 上記 §「元 issue の抽出定義」のコマンドで元 issue 番号をすべて取得する。
2. 0 件なら **`元 issue なし（孤立 PR）`** として §「元 issue が 0 件の PR の扱い」の代替検証へ進む。
3. 1 件以上なら、各 issue について `## 受け入れ条件` 節を取得する:

```bash
gh issue view <ISSUE番号> --json body | python3 -c 'import json,sys; b=(json.load(sys.stdin).get("body") or "").replace("\r\n","\n"); print(b.split("## 受け入れ条件")[1].split("\n## ")[0].strip() if "## 受け入れ条件" in b else "NO ACCEPTANCE CRITERIA FOUND")'
```

- 複数 issue を束ねている PR は、各 issue の受け入れ条件を独立に扱う（`1137-AC1` のように issue 番号プレフィックス付きで採番し、単一の 4 列表へ並べる。standalone の報告では issue ごとの見出し分けも可）。
- issue に `## 受け入れ条件` 節が無い場合は、`ID = —`・判定 `n-a` で代替根拠（issue 本文の期待値・作業項目との対応）を明記し、手動確認が必要である旨をユーザーへ報告する。

### Step 2: 対応する diff / test の一件ずつの対応付け

`review-pr` / `iterate-review` と共通の 4 列形式で、各受け入れ条件に対する diff・テスト・実行ログを明示する:

| ID | 条件 | 実証 (diff / test / log) | 判定 |
| --- | --- | --- | --- |
| AC1 | (受け入れ条件をそのまま引用) | `<ファイル:範囲>` / `<test_*.py::test_*>` / 実行ログ | `○ / × / partial / n-a` |

**1 項目でも対応 diff / テストが示せない場合は `×` または `partial` とし、LGTM にしない。**

### Step 3: 追加ゲート確認（全項目を満たして通過）

- 受け入れ条件の全項目を漏れなく引用し、対応 diff・テスト名・通過結果（`gh pr checks` または手元実行ログ）を確認した
- 再現テスト（修正前 FAIL → 修正後 PASS）が求められている場合、修正前 FAIL の実証記録を確認した
- 参照ファイル（バイナリ等）の追加がある場合、`gh pr diff --name-only` で実体を確認した
- UI / CLI 出力変更がある場合、実サンプル（出力ログまたはスクリーンショット）が PR 本文にある
- 先送り（Phase 2 等）がある場合、子 issue 番号が PR 本文と親 issue 本文の両方に記載されている
- PR 本文・コミットメッセージに `Closes` / `Fixes` / `Resolves` キーワードが含まれていない（Iron Law 4）

### Step 4: 結果出力（書き込み・コメント投稿なし）

本 skill は read-only 契約（`review-pr` と整合）とし、`gh pr comment` は実行しない。呼び出し元（`review-pr` またはユーザー）へ以下の構造で結果を返す:

- **全件 `○`（または代替根拠付きの `n-a`）**: `acceptance-criteria verified` として上記の対応表を返し、`review-pr` の後続ステップへ進む（孤立 PR で PR 本文目的に未達がある場合は、未達事項を `F1` として `review-pr` Step 5b へ渡す）。
- **`×` または `partial` あり**: 未達項目を `F1, F2`（`FN` 形式）で列挙し、理由と具体的な修正指示を `review-pr` Step 5b のトリアージ表へ引き渡す。

## Red Flags

| 浮かんだ思考 | 現実 | 取るべき行動 |
| --- | --- | --- |
| 「大体満たしている」 | Iron Law 1 は 100% 必須 | 未達項目を `FN` で列挙し `×` / `partial` にする |
| 「本文に `#1` があるから元 issue だ」 | 裸の `#N` は対応表番号などの誤抽出原因 | §「元 issue の抽出定義」のコマンドのみで判定する |
| 「束ね PR だから条件は共通だろう」 | 各 issue の条件は独立に検証する | `<issue>-ACN` 採番で全 issue 分を独立検証する |
| 「テスト通過は後で確認すればよい」 | 証拠なしの `○` は禁止 | 実行ログまたは CI 通過を確認する |

## 参考

- `docs/l2-workflow.md` §「レビュー受け入れ基準 (#367 対策)」
- `docs/issue-policy.md` §「Issue のライフサイクル管理」
- `#367` / `#343` / `#1110` / `#1235`
