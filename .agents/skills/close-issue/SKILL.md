---
name: close-issue
description: PR マージ後の issue クローズを担う skill。受け入れ条件をマージ後 base ブランチで実測再検証 (Iron Law 4 担保ルート) し、未消化チェックボックスや残タスクを (B) 新 issue / (C) 既存 issue 追記 にトリアージしてからユーザー承認で `gh issue close` を実行する。1:1 / 束ね PR (1 PR で N issue close) / Phase 分割 (N PR で 1 issue close) の各ケースに対応。`review-pr` Step 8 から分離 (#594)

---

指定された issue を「マージ後の受け入れ条件実測再検証」を経てクローズする。

> Iron Law 4 (`AGENTS.md`) 担保ルート。詳細な条文は `AGENTS.md` §Iron Law を参照。

## 0. 要求 (contract、#1188)

本 skill が**保証する**のは次の 13 件だけである。各行は「記録に残す義務」であり、手順本文で
自己標識と要求 ID を併記した行がその実装点である。発火点の機械検査は
`tests/scripts/test_skill_record_verification.py` が**本表を読んで**行うので、
**発火行に含む語の正は本表の第 3 列**である (本文の言い回しを変えるときは本表の語も同時に直す。
test 側に語を複製しない)。

| ID | 要求 | 発火行に含む語 |
| --- | --- | --- |
| R-C1 | close 対象 issue に紐づく merge 済み PR を全件列挙し、その一覧でケースを判定する (最後の PR だけに縮めない) | `PR 一覧` / `最後の PR だけに縮めない` |
| R-C2 | 各 PR の根拠を verified base の tree で個別に確かめ、基準点 (base sha / HEAD==base / clean tree) を記録する | `最新の base` / `git status --porcelain` |
| R-C3 | 受け入れ条件を逐条で ○/×/部分的/実測必要 に判定し、判定ごとに根拠を対応づける | `逐条` / `判定を付ける` |
| R-C4 | 本文注記は PR の事実から集計する (固定文言を書かない。0 件でも「確かめた PR と確認箇所」を書く) | `PR の事実` / `固定文言` |
| R-C5 | 移管の集計単位を固定する (移管先 issue ごと。括弧内の数字を合算しない) | `集計の単位` / `移管先 issue ごと` |
| R-C6 | 同じ移管先・同じキーの移管は 1 件として数える | `移管の重複排除` / `同じキー` |
| R-C7 | 既存の注記 (本文・過去コメント) を実数と照合し、誤りは close 前に訂正する | `元の注記との照合` / `誤った注記` |
| R-C8 | 本文の上書きは承認後にのみ行い、直前の再取得一致・対象行だけの diff・非空・直後の再取得一致を確認する | `diff がその行だけ` / `取り直して一致` |
| R-C9 | 承認 (日時と Idios の答え) を close コメントに記録する | `Step 7 の承認` / `close コメント` |
| R-C10 | 実施しない手順は理由を 1 行残す (R-C2 と R-C9 は省略できない) | `実施しない場合` / `理由を 1 行` |
| R-C11 | 証拠が取得できない項目は close を保留し、その事実と再開条件を issue コメントに残す | `close しない経路の記録` / `issue コメント` |
| R-C12 | 長時間計測は PR の生成果物を引用し、判定不能 (`Timeout`) を kill の証拠にしない | `Timeout` / `kill の証拠にしない` |
| R-C13 | close 直前に本文を再確認し、不一致なら close しない | `close 直前に本文を再確認する` / `Step 5 の再検証` |
| R-C14 | 明示的な「はい」が無い限り close を実行しない（承認 gate） | `AskUserQuestion` / `gh issue close` |

### 保証しないこと (本 skill が決めないもの。**成果物を変える不明点はここに入れない**)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| 外部サービス (`gh` / `git`) の可用性と認証 | 失敗したら R-C11 で close を保留する。**保留コメントも投稿できない場合**は、検証結果と再開条件を worktree 内の scratch file (`git rev-parse --git-dir` 配下) に残し、復旧後に issue コメントへ転記する |
| 実機検証（`/test-pr` 等）の内容そのものの真偽 | 記録の所在（PR / issue コメント）まで確認する。無ければ保留（R-C11） |
| 受け入れ条件の文言そのものの妥当性 | 本 skill は条件を作らない。節が無い / 空の場合は §A に従う（「該当なし」で検証を飛ばさない） |

> 上記以外の不明点は **in-contract** として扱う（`eval/requirements.md` §「clear」の定義）。
> 特に **外部ツールが返す差分の解釈**（同じ diff を受け入れ条件の根拠と認めるか）は R-C3 の逐条判定で決まるので、**除外にしない**。
> 同様に、同時更新の残余リスク、検証分類の境界、注記の「誤り」の定義、移管集計の単位は、
> 本節の規則（R-C2 / R-C3 / R-C4〜C7 / R-C8 / R-C13）で決まるので**除外にしない**。

## 制約

本 skill は PR ブランチへの編集・commit・push は行わない (レビュー専用セッションと同等の read-only 制約)。ただし base ブランチ (main / develop-x.x.x) への read-only な検証コマンド (pytest / ruff check / grep) は実施する。

## 起動

```text
close-issue <issue番号>
```

issue 番号 1 つに対して 1 回呼び出す。issue ⇔ PR の関係に応じて以下の分岐 (ケース A/B/C) を持つ。

## 手順

### 1. issue 取得

```bash
gh issue view "<issue番号>" --repo Idios/kobutachan-allaganeye \
  --json title,body,state,assignees,labels,closedByPullRequestsReferences --comments
```

- `state == OPEN` を確認 (`CLOSED` の場合は本 skill 対象外、`AskUserQuestion` で再オープン or 別対応を確認)
- `closedByPullRequestsReferences` で紐づく PR 一覧を取得
- 本文末尾の `作成: <session-id>` で起票元セッション ID を確認 (close コメント記載に使用)。記載なし / 空欄の場合は close コメント本文での「起票元 session-id」言及は省略可
- **本 skill 実行 session-id の取得**: `pwd` の末尾 2 要素を見る。**現行 layout は `<root>/worktrees/<repo>/<session-id>/<repo>`** なので、**最終ディレクトリ名が repo 名 (`kobutachan-allaganeye`) と一致する場合は 1 つ上**を session-id とする (例: `.../worktrees/kobutachan-allaganeye/salty-maple/kobutachan-allaganeye` → `salty-maple`)。末尾が session-id になっている worktree layout（例: `.../worktree/<hash>/<session-id>`）では最終ディレクトリ名をそのまま使う。Step 7 の close コメントには**実行 session-id を必ず含める** (起票 session-id の有無に関わらず)

#### Refs #N fallback (closedByPullRequestsReferences が空の場合)

本プロジェクトは Iron Law 4 (`Closes/Fixes/Resolves` キーワード禁止 / `docs/issue-policy.md` §6) のため `closedByPullRequestsReferences` は**通常空**。fallback ルートが正規経路 (例外運用ではない)。Step 1 の bash 直後に以下を実行する:

1. **timeline API (第 1 段)**:

   ```bash
   gh api repos/Idios/kobutachan-allaganeye/issues/"<issue番号>"/timeline \
     --jq '[.[] | select(.event=="cross-referenced") | select(.source.issue.pull_request != null) | {pr: .source.issue.number, state: .source.issue.state}]'
   ```

   - `cross-referenced` イベントから PR (`pull_request != null`) を列挙
   - 返却される `state` は `closed` (実態は merged の近似情報)。確定的な merged 判定は Step 3 で `gh pr view` 経由で実施

2. **`gh search prs` (第 2 段、timeline ゼロ件 or 補完用)**:

   ```bash
   gh search prs '"Refs #'"<issue番号>"'"' --repo Idios/kobutachan-allaganeye --json number,state,title,url
   ```

   - PR 本文中の `Refs #N` 文字列で全 PR を検索
   - `state==merged` を直接返すため state 判定が明確

3. **dedupe ポリシー**: 両方ヒットした PR は **`gh search prs` の `state==merged` を真値**として採用 (timeline の `closed` は近似情報)。両ルート結果の和集合を取り、PR 番号で重複排除する。
4. **`gh issue view` の `closedByPullRequestsReferences` が非空のケース**: 古い `Closes` 記述が残った issue や手動入力で稀にあるため、当該フィールドが返した PR と fallback 経路の結果を統合 (PR 番号で重複排除)。本プロジェクトでは fallback 経路結果が主、`closedByPullRequestsReferences` は補助的に扱う。

### 2. 紐づく PR の関係性判定 (ケース分岐)

Step 1 で取得した PR 一覧 (closedByPullRequestsReferences または fallback 経路) の件数と、各 PR の close 対象 issue 件数 (closingIssuesReferences または PR 本文 `Refs #(\d+)` 抽出) でケース判定する。列挙は Step 1 で得た**全件**を対象とし、最後の PR だけに縮めない。**本行が発火点** [R-C1]。

#### ケース A: 1:1 (issue 1 件 + PR 1 件)

Step 1 で取得した PR 一覧が 1 件、かつその PR の close 対象 issue が本 issue 1 件のみ。最も典型的なパターン。

- `closingIssuesReferences` (`gh pr view <PR#> --json closingIssuesReferences`) が本 issue 1 件のみ、または
- `closingIssuesReferences` が空でも PR 本文 `Refs #(\d+)` 抽出結果が本 issue 1 件のみ (本プロジェクト運用)

#### ケース B: 束ね PR (1 PR で N issue close)

Step 1 で取得した PR 一覧が 1 件だが、その PR が複数 issue を close する。

例: PR #500 が #401 と #402 を close する。

**本プロジェクトでの判定** (Iron Law 4 で `Closes` 禁止のため `closingIssuesReferences` も通常空):

- PR 本文から `Refs #(\d+)` 表記を正規表現で抽出する fallback ルートを使う:

  ```bash
  gh pr view <PR#> --repo Idios/kobutachan-allaganeye --json body --jq '.body' \
    | grep -oE '^([-*][[:space:]]+)?Refs #[0-9]+' | grep -oE '[0-9]+' | sort -u
  ```

- **抽出範囲**: 対象は PR 本文の **`Refs` 宣言行**（行頭、または箇条書きの `- Refs #N`）だけとする。本文中で言及される移管先・関連 issue の `#N`（例: `Related example: Refs #1206 is non-binding.`）を close 対象に含めない。行頭に限定しない `grep -oE '#[0-9]+'` は使わない（1 PR が複数 issue を close するケース B と誤判定する）。

- `closingIssuesReferences` が非空ならそれを優先、空なら PR 本文 `Refs` 抽出結果を採用

#### ケース C: Phase 分割 (N PR で 1 issue close)

Step 1 で取得した PR 一覧が複数件返る。Phase 1 / Phase 2 のように複数 PR で 1 issue を分割消化する。

### 3. 各 PR のマージ状態確認

```bash
gh pr view <PR#> --repo Idios/kobutachan-allaganeye \
  --json state,mergedAt,baseRefName,headRefName,files
```

- 全 PR が `MERGED` であることを確認。1 件でも `OPEN` / `CLOSED (unmerged)` があれば close 不可、ユーザーに状況報告して terminate
- `mergedAt` を取得 (Phase 分割では最終マージ日時を実測検証の基準点とする)
- `baseRefName` が `develop-x.x.x` または `main` であることを確認 (`develop-x.x.x` 由来の場合、`main` への昇格はリリース時に別途行われる前提)
- `files` で変更ファイル一覧を取得 (Step 4 / Step 5 の対応付けに使用)

### 4. 受け入れ条件の抽出と diff 対応付け

issue body から `## 受け入れ条件` 節 (または `## 確認項目 / 作業項目`) を抽出し、各項目を以下の表に整理する。抽出に使った本文を **verified snapshot** として保存し、Step 5c の edit 前の original がこれと一致することを要求する（検証後に本文が変わったら再検証する）。

| # | 受け入れ条件項目 | 対応 PR | 関連 diff (path:line) | 関連テスト | 検証方法 |
| --- | --- | --- | --- | --- | --- |
| 1 | <条件 1 を逐条引用> | #PR# | `path/to/file.py:123` | `tests/test_x.py::test_y` | 静的 / 動的 / 実測必要 |
| 2 | ... | ... | ... | ... | ... |

- ケース B: 本 issue 分の受け入れ条件のみ抽出 (他 issue 分は除外)。「束ねたから条件は共通」という独断は Iron Law 1 違反
- ケース C: 全 PR の diff を統合してマッピング (Phase ごとに切り分けない)
- **受け入れ条件外の追加変更の扱い**: PR diff には受け入れ条件項目に直接対応しない変更 (関連 doc 整合更新、ファイル内別 section 修正、`review-pr` 段階で承認された scope-guard 例外、無関係 lint fix 等) が含まれることがある。これらは上記マッピング表には**含めず**、別途「補記欄」または「受け入れ条件外 diff」節に記録する。**受け入れ条件外 diff は close 判定 (○/×) の阻害要因にしない** (受け入れ条件 = 元 issue 本文の該当節に列挙された項目のみ)。ただし `review-pr` 段階で scope-guard 観点で指摘されている残課題があれば、Step 6 トリアージで (B)/(C) として扱う
- **ファイル内 section 粒度の分離**: 1 ファイル (例: `AGENTS.md`) の中で受け入れ条件対応 section と無関係 section が同時に変更されている場合、対応 section のみを対応 diff として記録する。Section 単位の `grep` / `Read` で範囲を絞り込む (例: `grep -n "^## " AGENTS.md` で section 開始行を一覧 → 対応 section の範囲内 diff のみ評価)

### 5. マージ後の base ブランチで実測再検証

`base` ブランチ (Step 3 で取得した `baseRefName`) のマージ済み状態で各項目を verify。

```bash
# ローカルの base ブランチを最新化 (read-only)
git fetch origin <baseRefName>
git log origin/<baseRefName> --oneline -20  # マージ済 PR の commit が含まれることを確認
```

`git log` は参考情報である。基準点として**必須**なのは `git rev-parse origin/<base>` と `HEAD` の一致、および `git status --porcelain` が空であること。`git log` の出力が mock や環境に無い場合は、各条件の `git show` 根拠で代替してよい（代替したことを非実施手順に書く）。

検証手段は項目の性質に応じて使い分ける:

- **静的検証** (本 skill 内で実行可):
  - `gh pr view <PR#> --json files` の変更ファイルに対し、期待 path:line でコードが存在するか `grep` / `Read`
  - 受け入れ条件項目に対応する関数・型・docs 記述が現状コードに存在するか
  - **CI green の扱い**: PR の last CI が green であることは Iron Law 4 「実測再検証」の代替には**ならない**。CI green は補助根拠として close コメントに記録できるが、`grep` / `Read` の静的検証は必須。静的検証コマンドが実行不能な環境では下記「環境制約 §C」フォールバックを適用する (skip 不可)
- **動的検証** (短時間で済むもののみ本 skill 内で実行可):
  - 単体テスト 1-2 件: `pytest tests/test_x.py::test_y` 実行し PASS 確認
  - lint: `ruff check <path>` 実行
  - GUI の変更でも、**純関数と単体テストで判定でき Tauri 起動を要しない**なら動的検証に分類する（画面操作の確認が必要なときだけ実測必要）。分類に迷う場合は `AskUserQuestion` で確認する。
- **実測必要** (本 skill 範囲外):
  - long-running テスト (動画処理 / GPU / audio 統合)、UI 動作確認、リリース動作検証等
  - これらは PR レビュー段階で **PR 検証（実機 / slow test / GPU / audio 等の手動検証）** 実施済みを前提とする。実施記録 (PR コメント / issue コメント / メモリ) を確認し、未実施なら ユーザー (Idios) に PR 検証の実施を依頼してから再 dispatch
- **動的検証 vs 実測必要 の判定基準** (境界明示):
  - **動的検証可能** (skill 内で実行): unit/integration テストで `slow` マーカーなし + CI で実行されている範囲 + 30 秒以内目安。GPU/audio を伴わない CPU-only テスト。`ruff check` / `pyright` 等の静的解析。`pytest tests/test_x.py::test_y` で 1-2 件のみ単体実行
  - **実測必要** (skill 範囲外、PR 検証の既実施確認のみ): `pytest -m slow`、動画処理 (1 分超)、GPU mode (`--gpu`)、audio 統合 (`audio/scan` フル走査)、UI 動作確認 (Tauri GUI 起動)、リリース動作検証
  - 判断に迷う場合は `AskUserQuestion` でユーザー (Idios) に分類確認
- **PR 検証の既実施記録の取得とアクセス不可時の対応**:
  - PR コメント取得: `gh pr view <PR#> --comments` で PR 検証の実施記録の有無を確認
  - issue コメント取得: `gh issue view <番号> --comments` で同様に確認 (PR コメントに見つからない場合の fallback)
  - **コメント取得に成功して実施記録が見つかる**: 「実測必要」項目を ○ と判定し、記録のコメント URL / コマンド / 結果サマリを close コメントに引用する
  - **コメント取得に失敗 or 実施記録が見つからない**: `AskUserQuestion` でユーザー (Idios) に「PR 検証は既実施か」を確認。記録不在の場合は close を保留し、PR 検証の実施依頼を提示する (skill 内で PR 検証を実行しない)
  - **コメントの取得自体ができない** (gh 失敗 / 権限): 推測で「宣言なし」「実施済み」と書かず、close を保留して取得を再試行するか ユーザーに確認する（残す記録は Step 6 の「close しない経路の記録」）。
  - 「PR 本文に実施したと書いてあるから OK」と独断して ○ にしない (実施記録の所在まで確認するのが必須)

- **各 PR の根拠を最新の base で確かめる**: merge 済み PR をすべて列挙し、各 PR の根拠を最新の base で確かめる（ケース C でも最後の PR だけを再検証して他を省略しない。最後の PR だけでは受け入れ条件を満たさない場合、各 PR の変更を個別に base の tree で確認する）。静的検証は `git show origin/<base>:<path>` を使い、動的検証は `git rev-parse HEAD` と `origin/<base>` の一致、および `git status --porcelain` が空（検証に関わるソース・テスト・fixture・設定を含むリポジトリ全体）であることを確かめてから行い、その sha を close コメントに書く（未コミットがある場合は clean な isolated checkout で検証する）。mutation 計測のような長時間の根拠は、PR の生成果物（計測 JSON / ログ）の引用で確認する。ただし引用する計測の対象ソース・テスト・設定・受け入れ記録が verified base と一致することを確かめ、食い違えば再計測するか STOP する。mutation の kill 判定は `docs/testing-guide.md` §生存 mutant の扱い に従い、`Timeout` を kill の証拠にしない（判定不能なら再計測するか close を保留する）。**本行が発火点** [R-C2] [R-C12]。

- **受け入れ条件の各項目を実測で判定する** (R-C3): 各項目に**逐条で**判定を付ける: ○ (満たす) / × (満たさない) / 部分的 / 実測必要。各行の根拠は Step 4 の表の該当行に紐づける。**受け入れ条件の語が移管宣言と重なっても**、条件の判定は実測 (base tree + テスト) だけで行い、移管の有無で相殺しない (移管は残タスクとして別に記録する)。**本行が発火点** [R-C3]。

### 5b. 受け入れ条件以外のチェックボックス確認

issue 本文中の `## 受け入れ条件` 以外の `- [ ]` (例: `## 確認項目 / 作業項目`、`## 関連 doc 更新`) も全消化されているか確認する。未チェック項目があれば Step 6 でトリアージ。該当節がない / `- [ ]` ゼロ件の場合はその旨を明示記録 (「該当なし」) して Step 6 へ進む (節の存在確認ステップを skip しない)。

**参照先 PR/issue の実在確認**: PR 本文や issue 本文で「#XXX で対応」「#YYY と関連」のように別 PR/issue 番号が言及されている場合 (特に未チェック項目の追跡先として書かれている場合)、`gh issue view <番号> --json state,title` または `gh pr view <番号> --json state` で実在確認を行う。

- **実在 + マージ済 / クローズ済**: 当該タスクは追跡完了とみなして Step 6 トリアージ表の「処置済み」欄に記録
- **実在 + open**: 当該 issue/PR の進行状況を確認。残タスク追跡先として有効、Step 6 では (C) 既存 issue 追記で運用可
- **実在しない (404 / null)**: 当該タスクを「未追跡の残タスク」として扱う。Step 6 で (B) `create-task` で正式に起票し、参照先番号の不在を close コメントの備考欄に記載する
- **確認不能 (コマンド失敗 / 応答なし)**: close を保留し、検証が成功するか、検証済みの代替追跡先を確認できるまで close しない。推測で「追跡済み」と書かない。close しない場合は Step 6 の「close しない経路の記録」に 1 行残す。

**follow-up 宣言の起票漏れ確認 (番号なし、#817 / audit P2-39)**: 上記は「番号が言及されている」場合の確認だが、**番号を伴わない follow-up 宣言**は別途検出する。クローズ対象 PR の**本文およびレビューコメント** (`gh pr view <PR#> --comments`) に「別 issue で追跡 (予定)」「follow-up で対応」「(guard 等) 別リポジトリ側で対応」のような**将来対応の宣言があるのに行き先 issue 番号が書かれていない**場合、その follow-up は未起票の死角になっている可能性がある (P2-39: PR #811 の guard repo follow-up が未起票だった事例)。

ただし**過剰発火を避ける**: 検出対象は「**未解決の actionable な約束**」に限る。Step 6 トリアージで以下を確認し、該当すれば**残タスクなし**と判定して理由を記録してよい (闇雲な (B) 起票は noise issue を生む):

- 当該宣言が後続コメントで**解決済み / 撤回済み / superseded** になっている
- 行き先が**番号でなく URL / 外部 tracker** で示されている (例: guard repo の issue URL) — その場合は実在確認のみ
- 単なる**例示 / 一般論 / 完了報告**であって将来対応の約束ではない

上記いずれにも当たらず「未解決の約束だが行き先が無い」と判断したものだけを Step 6 で (B) `create-task` 起票提案する (該当時は宣言の原文を引用)。**actionable な未解決宣言を「番号がないので追えない」と見送るのは握り潰しパターン**だが、benign な言及まで機械的に起票するのも誤り — Step 6 で actionable 性を判定するのが正。

「PR 本文に書かれているから対応済み」と独断するのは握り潰しパターン (Iron Law 3 違反 / `review-pr` skill の Red Flag に該当)。

### 5c. 本文を上書きするときのガード

本文（チェックボックス等）を編集するときは、**承認前の準備**と**承認後の実行**に分ける。承認前に irreversible な write を置かない。

本節は **本文更新の共通手順**である。close-issue の issue 本文だけでなく、iterate-review の PR 本文更新（Step 2.5 / 2.6、数値追随の Step 2.3b）も本節の 5 段（取得→ diff →非空→直前再取得→直後再取得）をそのまま使う（正は本節 1 箇所。他節はこの節を名前で参照する）。

**準備（承認前、read-only）**

- Step 4/5 の検証に使った issue 本文を **verified snapshot** として保存する。
- 本文の取得と正規化は 1 つの規則に固定する（snapshot / 編集案 / 全 refetch に同じ操作）。
  - 取得: `gh issue view <N> --repo <repo> --json body --jq .body > <file>`。gh の jq 出力は**本文の後に LF を 1 バイト余分に付ける**ので、比較前に**末尾の LF を 1 個だけ**除く（`perl -0777 -pe 's/\n\z//'`）。
  - 正規化: `perl -0777 -pe 's/\r\n/\n/g'` で **CRLF → LF だけ**を変換する。**単独 CR（末尾の `body\r` を含む）は変換しない**（`tr -d '\r'` も `sed 's/\r$//'` も使わない。後者は末尾の単独 CR を落として 2 つの異なる本文を同一視する）。
  - 比較は byte 単位（`cmp` / `diff`）。この規則で取得した現在の本文が **verified snapshot と一致することを確認する**。一致しなければ Step 5 の再検証をやり直す。
- 編集案（`- [ ]` → `- [x]` 等）を作り、original との **diff がその行だけ** であること、**編集案が非空** であることを確認する。対象行以外の差分があれば STOP する。
- Step 7 の承認提示に、編集案の diff を含める。

**実行（承認後、close 直前）**

- **注記の訂正コメントがある場合は、edit 直前の再取得一致を確かめてから投稿する**（順序: 再取得一致 → 訂正コメント → edit → 直後の再取得 → close。再取得が不一致なら**訂正コメントも edit もせず STOP**）。
- edit の直前に同じ規則で本文を取り直し、**verified snapshot** と一致することを確認する。不一致なら edit せず STOP し、同一 run で Step 5 の再検証（新 snapshot で Step 4 の表を作り直す）と Step 7 の再承認をやり直す。直前に取り直しても、取得と `gh issue edit` の間の変更は原理的に防げないため、残余リスクを close コメントに 1 行記録する（GitHub の etag/CAS が使えるなら使う）。
- `gh issue edit <N> --repo <repo> --body-file <編集案>` で edit する。
- 同じ規則で **取り直して一致**（編集案と比較。不一致なら close せず STOP）を確認する。
- その後に close する（この順序を飛ばさない）。

**write 経路ごとの境界（destructive write audit の 4 問に答える）**

| 経路 | 入力元 | 同一性 | 失敗時 |
| --- | --- | --- | --- |
| `gh issue edit --body-file` (本文) | 承認済み編集案 | repo + issue 番号 | 再取得不一致なら close しない。再試行は snapshot からやり直す |
| `gh issue comment` (訂正・追記・保留記録) | 検証結果と承認済み文面 | repo + issue 番号 | 投稿後に `--comments` で自分のコメントが 1 件だけ増えたことを確認する。失敗時は再投稿前に既存を確認して重複を防ぐ |
| close (`gh issue close --comment`) | 承認済み close コメント | repo + issue 番号 | コメントだけ付いて close が失敗した場合は、close を再試行し、コメントを再投稿しない |

**部分成功**: 上記のうち前段が成功して後段が失敗した場合（例: 訂正コメント成功・edit 失敗）は、**round を閉じず**、失敗した段だけを再試行する（成功済みの段を繰り返さない。繰り返す必要があるときは重複を確認してから）。

要点は「**diff がその行だけ**」「非空」「edit 直後の**取り直して一致**」「close はその後」を守ること。**本行が発火点** [R-C8]。

### 6. トリアージと残タスク処置

- **全項目 ○**: ユーザーに close 提案 (Step 7 へ)
- **1 項目以上 × or 部分的**: 残タスクを必ずトリアージ表に記載し、(B) / (C) のいずれかに振り分ける (Iron Law 1, 3 と整合、握り潰し禁止)
  - **(B) 新 issue 起票**: 残タスクが本 issue のスコープから外れる場合、`create-task` で別 issue として起票
  - **(C) 既存 issue 追記**: 既存の関連 issue に `gh issue comment` で残タスクを追記。追記を省略できるのは、追跡先が open の既存 issue で、**その issue の本文またはコメントに同じキーが既に記録されていることを確認できた**場合だけ (PR 本文の宣言は「記録」に含めない)。**確認できない場合は追記する** (取りこぼしを重複より優先する)。省略した事実は close コメントの「非実施手順」に 1 行書く
- **「実測必要」が残る場合**: ユーザーに PR 検証等の手動検証実施を提案し、結果が来てから本 skill を再 dispatch

トリアージ表テンプレート:

| # | 残タスク | 出所 (受け入れ条件 #N / 確認項目 / その他) | 処置 (B/C) | 起票/追記先 |
| --- | --- | --- | --- | --- |
| 1 | <具体的な残タスク> | 受け入れ条件 #3 が部分的 | (B) | 新 issue (`create-task` で起票予定) |

「軽微だから記載不要」は禁止 (Iron Law 3 違反 / 握り潰しパターン)。

- **本文の注記は PR の事実から組み立てる**: 移管件数などの注記は、Step 1 で列挙し Step 3 で MERGED を確かめた PR の一覧と各 PR 本文・コメントから集計し（`gh pr list --search "<N>" --state merged` は取りこぼしを探す補助で、正の一覧ではない）、**固定文言**（「bug issue 待ち 0 件」「他の issue への移管なし」等）を書かない。**本行が発火点** [R-C4]。
- **集計の単位**: 移管は「移管先 issue ごとの宣言件数」を単位とし、原文が `（1 件）（2 件）` のように通し番号と読める場合は原文を引用して件数を断定しない。**結果の書き方**は「移管先ごとのキー数（重複排除後）」を列挙し、原文の括弧数字は引用として併記する。**本行が発火点** [R-C5]。
- **元の注記との照合**: close 前に、issue 本文や以前の完了コメントに残る注記（例: 「bug issue 待ち 0 件」）を実数と照合する。**誤り** = 実数と異なる記述（例: 移管先に bug の issue が OPEN で存在するのに「bug issue 待ち 0 件」と書いてある）。誤りが残る場合は、close 前に issue コメントで訂正を追記する（本文を書き換える場合は §5c）。全項目 [x] でも誤った注記が残ったまま close しない。**本行が発火点** [R-C7]。
- **移管の重複排除**: 同じ移管先・同じキーの項目は 1 件として数える（PR 本文で同じキーが繰り返される場合がある）。**PR をまたぐ重複**（ある PR の宣言と別の PR の宣言が同じ移管先・同じキー）も同じ扱いとする。**本行が発火点** [R-C6]。
- **close しない経路の記録**: 承認が得られない / 不一致で STOP した場合、close コメントは作れないため、検証結果・未承認の事実・再開条件を issue コメントに 1 行残す。**本行が発火点** [R-C11]。
- **非実施時の記録**: 次のいずれかを実施しない場合（対象 PR が 1 件 / 移管注記が 0 件 / 本文編集なし / mutation 計測の再実行なし）は、実施しない場合の理由を 1 行 close コメントに残す。Step 5 の「各 PR の根拠」と Step 7 の「承認の記録」は省略できない。**本行が発火点** [R-C10]。

### 7. ユーザー承認後の close

**重要 (close 実行前の絶対条件)**: Step 7 のユーザー承認は `AskUserQuestion` ツールを使い、ユーザー (Idios) の明示的な「はい」回答を得るまで `gh issue close` を実行しない。回答が得られていない / 「いいえ」 / 曖昧な回答の場合は close せず、ユーザーに残作業を返す。subagent や自動実行で `AskUserQuestion` を skip するのは Iron Law 4 + Iron Law 5 違反 (本 skill が Iron Law 4 の唯一の担保ルートであるため、ユーザー承認 gate を skip すると担保自体が失われる)。**本行が発火点** [R-C14]。

`AskUserQuestion` で以下を提示し、ユーザー (Idios) の承認を得る:

- 受け入れ条件全項目 ○ + 未チェック `- [ ]` 全消化 + 残タスク (B)/(C) 処置完了 → close 実行
- 上記未達 → close せず、ユーザーに残作業を返す

**提示に含めるもの**: close コメント案（`本文の注記` / `非実施手順` / `Step 7 承認` の行）と、close 前に投稿する訂正コメント案（R-C7 で訂正が必要な場合）を含める。承認は提示した束全体に対して得るので、事後に訂正コメントを追加しない。

- **close 直前に本文を再確認する**: 本文を編集した場合は承認済みの編集案と、編集しない場合は Step 4 の **verified snapshot** と、現在の本文が一致することを確認する（一致しなければ close せず Step 5 の再検証と Step 7 の承認をやり直す）。**本行が発火点** [R-C13]。
- **Step 7 の承認を close コメントに記録する**: 承認を受けた日時と Idios の答えを close コメントに書く（日時は `AskUserQuestion` の回答時刻。外部記録の値を使う場合は採用した値をそのまま書く）。**本行が発火点** [R-C9]。

承認後、close コマンドを実行 (日本語本文の破損を環境非依存で防ぐため HEREDOC を使用; Windows + Git Bash でも有効):

```bash
gh issue close "<issue番号>" --repo Idios/kobutachan-allaganeye --comment "$(cat <<'EOF'
実測再検証完了 (close-issue skill / [<session-id>])

- マージ済 PR: #<PR#1> [, #<PR#2>, ...]
- 検証した base: <sha> (`git rev-parse origin/<base>`)
- 受け入れ条件: 全 N 項目 ○ (静的 + 動的検証で確認)
- 各 PR の根拠: #<PR#> → <条件の番号と根拠（diff / テスト / コマンド結果）>
- 未チェック `- [ ]`: 全消化
- 本文の注記: <Step 1 で列挙した PR 番号と確認箇所から集計した件数と移管先。0 件なら「確かめた PR: #… / 確認箇所: …」>
- 残タスク: なし [もしくは (B) 新 issue #<番号> / (C) 既存 issue #<番号> に追記]
- 非実施手順: <なし | 実施しなかった手順と理由を 1 行>
- Step 7 承認: <日時> / Idios「<答え>」

検証方法サマリ: <静的 grep / 単体テスト pytest / PR 検証の結果参照 等>
EOF
)"
```

`<session-id>` は本 skill 実行中の worktree 名を使用する (導出規則は Step 1 の「本 skill 実行 session-id の取得」を参照。現行 layout の例: `salty-maple`)。

## ケース別運用 (詳細)

### ケース A: 1:1 (最も典型)

ステップ 1-7 をそのまま適用。Step 4 のマッピング表は 1 PR 1 issue で完結する。

### ケース B: 束ね PR (1 PR で N issue close)

PR は 1 件、close 対象 issue は N 件。本 skill は **issue 単位** で起動するため、issue ごとに `close-issue <番号>` を**呼び分ける**運用。

- 各 issue の受け入れ条件は**独立**に逐条検証 (Step 4 で他 issue 分を混ぜない)
- 例: PR #500 が #401 と #402 を close する場合 → `close-issue 401` と `close-issue 402` を別個に実行する
- `review-pr` の Step 5b で束ね PR の独立検証は完了している前提 (本 skill ではマージ後の実測再検証のみ担当)
- ただし `review-pr` 段階で独立検証が省略されていた疑いがある場合 (Step 5b トリアージ表に各 issue 分が分けられていない等)、本 skill 内で独立検証を補完する。「レビュー段階で済んでいるはず」の楽観で済ませない (Iron Law 1)

### ケース C: Phase 分割 (N PR で 1 issue close)

Phase 1 / Phase 2 のように複数 PR で 1 issue を分割消化するケース。本 skill は **最終 PR マージ後** に呼ぶ運用。

- 受け入れ条件は全 PR 統合状態で初めて実測可能 (Step 5 で全 PR 統合済み base ブランチを参照)
- Phase 途中段階で呼び出された場合 (Step 3 で未マージ PR を検出): close 不可、ユーザーに「全 Phase マージ完了後に再実行」と報告
- Step 4 の対応表では PR を縦に並べて受け入れ条件項目との対応を整理する (どの PR がどの項目を満たすか可視化)
- Phase 分割は `closedByPullRequestsReferences` が複数件で機械判定可能。手動検出に頼らない

## 環境制約とフォールバック

### §A. 受け入れ条件節が抽出できない issue

issue 本文に `## 受け入れ条件` 節がない、または整っていない場合 (古い issue / 簡易起票 / バグ報告 等)。

**適用手順**:

1. issue 本文の代替記述 (`## 確認項目`、`## 完了条件`、`## 完了イメージ` 等) を受け入れ条件相当として扱う
2. 該当節が皆無の場合、「PR で何を達成すれば close 可とみなせるか」を `AskUserQuestion` でユーザー (Idios) に確認
3. ユーザー判断後、Step 4-5 を実施
4. 「曖昧だから飛ばしてよい」は Iron Law 5 違反。必ずユーザー確認を経由する

### §B. PR が draft / unmerged / closed unmerged

Step 3 で全 PR が `MERGED` でないケース。

**適用手順**:

1. 状況をユーザーに報告 (`gh pr view` 出力を提示)
2. 取りうる選択肢を `AskUserQuestion` で提示:
   - (i) 未マージ PR のマージ完了を待つ (本 skill を一旦 terminate)
   - (ii) 該当 PR が放棄されている → 残タスクを (B) 新 issue 起票して issue 自体を `not planned` クローズ (ユーザー承認必須)
   - (iii) その他: ユーザー判断
3. close は実行しない

### §C. base ブランチが実測検証できない環境

worktree 内で `git fetch origin <baseRefName>` が失敗する、または検証コマンド (pytest / ruff) が実行不能な環境 (CI 一時障害、依存欠落 等)。

**適用手順**:

1. 静的検証 (`gh pr view --json files` + `Read` / `Grep`) で代替可能な範囲はそれで実施
2. 動的検証が必須な項目は「実測必要」マークを付け、ユーザーに別環境での PR 検証を依頼
3. 「環境制約で検証 skip」は Iron Law 4 違反。実測検証ルートを欠落させない

### §D. issue クローズ後にコメント追記が必要な場合

close 後に追加情報 (関連 PR 番号 / 検証ログ / 残タスク子 issue 番号) を補足する場合。

**適用手順**:

1. close コメント自体に必要情報を含める (Step 7 のテンプレートに沿う)
2. close 後に追加情報が判明した場合は `gh issue comment <番号> --body-file - <<'EOF' ... EOF` で追記
3. 必要なら `gh issue edit` で本文 (チェックボックス等) も更新 (§5c のガードに従う。close 済みでも同じ)

## Red flags (本 skill 実行中に浮かんだら STOP)

| 浮かんだ思考 | 実態 |
| --- | --- |
| 「PR diff 上の `- [ ]` 確認だけで close 可」 | Iron Law 4 違反。マージ後の base ブランチで実測再検証 (Step 5) が必須 |
| 「束ねた issue だから 1 件で代表検証してよい」 | Iron Law 1 違反。各 issue を独立に逐条検証する (ケース B) |
| 「Phase 1 マージ済みだから Phase 2 を待たずに close できる」 | ケース C 違反。最終 PR マージ後にのみ close 可能 |
| 「実測必要項目を skill 内で全部検証しよう」 | long-running / GPU / audio は本 skill 範囲外。PR 検証の既実施を確認するに留める |
| 「× 項目があるが軽微だから close してよい」 | Iron Law 3 違反。残タスクは (B)/(C) にトリアージ、握り潰し禁止 |
| 「受け入れ条件節が無いから自分の判断で close 基準を決めよう」 | Iron Law 5 違反。`AskUserQuestion` でユーザー確認 (環境制約 §A) |
| 「ユーザー承認なしで close したほうが速い」 | Iron Law 4 + Iron Law 5 違反。close は必ず Step 7 のユーザー承認を経由 |
| 「`closedByPullRequestsReferences` 空 = 紐づく PR なし」と即断してよい | Iron Law 4 で `Closes` 禁止のため当該フィールドは通常空。Step 1 fallback ルート (`gh api .../timeline` cross-referenced-event + `gh search prs '"Refs #N"'`) で再列挙する (`Refs #N` fallback サブセクション) |

## よくある失敗

- **`closedByPullRequestsReferences` のみで PR 件数判定**: 本プロジェクトは Iron Law 4 (`Closes` 禁止) のため当該フィールドは**通常空**。Step 1 fallback ルート (`gh api .../timeline` cross-referenced-event + `gh search prs '"Refs #N"'`) を経由して紐づく PR を列挙する。timeline API の state は `closed` (実態は merged の近似)、search の state は `merged` で明確 — dedupe 時は search の `merged` を真値として採用
- **Phase 分割の見落とし**: 単一 PR で完結したつもりが、`Refs #N` 記述由来で複数 PR が立っているケースあり。Step 1 fallback で取得した PR 一覧の件数で機械判定する (Step 2 ケース C)
- **束ね PR で他 issue 分の受け入れ条件まで検証**: ケース B では本 issue 分のみ抽出する。他 issue は別 `close-issue` 呼び出しで扱う
- **実測必要項目を skill 内で動的検証しようとする**: long-running は範囲外。ユーザーに PR 検証の既実施を確認するに留める (Step 5)
- **× 項目を「軽微」と自己判定して close**: Iron Law 3 違反。トリアージ表で (B)/(C) に振り分ける (Step 6)
- **close コメントから session-id / 検証方法サマリを省略**: 監査・トレーサビリティ用。Step 7 のテンプレートを省略しない
- **未マージ PR があるのに skill を続行**: Step 3 で全 PR `MERGED` を確認、未マージなら terminate (環境制約 §B)

## 呼び出し例

```text
close-issue 594
```

ユーザーが issue 番号を指定して呼び出す。主エージェントは自動的に段階を進め、要所で `AskUserQuestion` により判断を仰ぐ (特に Step 6 のトリアージ確定 / Step 7 の close 承認)。

## 参考

- `review-pr` SKILL.md Step 8 (本 skill へのハンドオフ元)
- `docs/issue-policy.md` §7 「Issue のライフサイクル管理」 / §8 「Issue クローズポリシー」
- `docs/l2-workflow.md` §「レビュー受け入れ基準 (#367 対策)」 (review-pr → close-issue の運用フロー、`### Issue クローズルール` サブセクション)
- Iron Law 4 (`AGENTS.md`)
- 本 skill 改修経緯: #594 (新設) / #607 (`Refs #N` fallback) / #606 (eval/reports 構造整理)
- 先行事例 (empirical-prompt-tuning による skill 改修): #511 (review-pr ブラッシュアップ)
