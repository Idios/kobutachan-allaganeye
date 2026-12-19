---
name: impact-converge
description: 影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束 の変更収束ループを実行する。コード変更・設定変更・バグ修正の着手前に影響範囲を洗い出して計画文書（または最小 5 行の軽量変更メモ）に記録し、実装・テスト・レビューで判明した波及は計画文書へ立ち戻って追記してから修正・テストを反復し、未処理波及ゼロまで収束させる。
---

# Impact Converge（変更収束ワークフロー）

Allagan Eye のコード変更・設定変更・バグ修正に共通する基本プロセス「**影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束**」を実行する。詳細な規約の正 (SSoT) は [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §変更収束ワークフロー。

> **連携する外部基盤スキル**（`obra/superpowers` v7.1.0, MIT — repo には登録せずユーザー環境の `~/.config/opencode/skills/` に配置）:
>
> - バグの根本原因調査: `systematic-debugging`
> - 計画文書作成: `writing-plans`
> - 計画の段階実行: `executing-plans`
> - 失敗テスト先行 (RED→GREEN): `test-driven-development`
> - 完了主張前の実測確認: `verification-before-completion`
> - スコープ境界・無計画ついで直し防止: `scope-guard`

## 0. 要求 (contract、#1188 と同型)

本 skill が変更作業の収束条件として**保証する**要求。発火点の機械検査は `tests/scripts/test_skill_record_verification.py` が本表を読んで行う。

| ID | 要求 | 発火行に含む語 |
| --- | --- | --- |
| R-W1 | 着手前に影響確認と文書化（計画文書または最小 5 行の軽量変更メモ、純粋な誤字修正のみ 1 行省略可）を行う | `影響確認` / `軽量変更メモ` / `純粋な誤字修正` |
| R-W2 | 実装・テスト・レビューで波及が判明したら、無記録に直さず計画文書へ立ち戻って追記してから修正・テストする | `波及` / `計画文書へ立ち戻り` / `無記録に直さない` |
| R-W3 | 変更台帳の全 ID 完了・未処理波及 0 件・対象チェック実測 pass・横断 grep 0 件の 4 条件を報告直前ゲートで確認し、1 つでも未達なら収束させない | `変更台帳` / `未処理波及 0 件` / `実測 pass` / `横断 grep 0 件` / `報告直前ゲート` |
| R-W4 | 収束時・未収束時・省略時に PR 本文または作業報告へ 1 行記録を残し、未収束のまま完了主張しない | `計画・波及収束:` / `未処理 <M> 件` / `完了主張しない` / `影響なし（純粋な誤字修正）` / `空欄・無記載は未実施扱い` |

### 保証しないこと (本 skill が決めないもの)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| 大規模化（実質対象ファイル数 > 30 / 実質追加行数 > 1,000）や別レイヤー独立設計の分割判断 | `scope-guard` および [`docs/refactor-pattern.md`](../../../docs/refactor-pattern.md) に従い `AskUserQuestion` でユーザー確認する |
| PR 作成後のレビュー指摘の (A)/(C) トリアージ・発散検知 | 単発の `review-pr` に委譲する（ただし (A) 修正中の波及立ち戻りは本 skill を適用） |
| 実機検証・GUI E2E の個別シナリオ内容 | `gui-eval` と [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §実機検証 trigger 表 に従う（実施要否・未実施の判定自体は Step 5 条件 3 の収束判定に含む） |

## 適用境界 (S2)

- **必須対象**: すべてのコード変更・設定変更・バグ修正・CI / スクリプト / 規約・スキル変更
  - **通常〜大規模変更**: `docs/superpowers/plans/YYYY-MM-DD-<topic>.md` を `writing-plans` で作成し、変更台帳 + 波及ログを持つ
  - **小規模変更**（単一バグ修正・設定 1 箇所変更等）: 以下の **最小 5 行の軽量変更メモ**（計画文書・作業メモ・PR 下書きのいずれか）を書いてから着手する
    1. `目的`: 何を直す / 変えるか（バグ修正なら根本原因を 1 行）
    2. `影響確認`: 波及するコード・テスト・CI・ドキュメント・機械ガードの列挙（類似箇所の横展開を含む）
    3. `変更対象`: 触るファイル一覧
    4. `検証方法`: 実行するテスト・lint・ガードコマンド（再現テスト RED→GREEN を含む）
    5. `波及ログ`: 実装・テスト中に見つかった追加波及と処置（初期値: `なし`）
- **唯一の省略例外**: 純粋な誤字修正（コード・設定・仕様・挙動・識別子を変えない自然言語の誤字のみ）に限り、`影響確認: 影響なし（純粋な誤字修正）` の 1 行確認のみで計画文書化を省略できる

**コード変更・設定変更・バグ修正は着手前に影響確認と文書化（計画文書または最小 5 行の軽量変更メモ）を行い、省略は純粋な誤字修正の 1 行確認に限定する。本行が発火点** [R-W1]。

## 5 段階収束ループ

### Step 1: 影響確認（Impact Check）

コード編集の前に、変更が波及する 5 領域を洗い出す:

1. **コード / 呼び出し元 / 同種箇所**: 変更対象の呼び出し元・対になる実装（例: CLI と GUI、Python と Rust）・同じパターンの類似箇所
   - **バグ修正の場合**: 必ず `systematic-debugging` の Phase 1–2（根本原因調査・パターン分析・類似箇所横展開）をここで完了する。原因不明のまま修正案を書かない
2. **テスト**: 既存の単体テスト・結合テスト・回帰テスト、および新規に追加すべき失敗再現テスト
3. **CI / ビルド / 設定**: `.github/workflows/*.yml`, `pyproject.toml`, `gui/package.json`, `Cargo.toml`, `.markdownlint-cli2.yaml` 等
4. **ドキュメント / ヘルプ / CHANGELOG**: `--help`, `README.md`, `docs/quickstart.md`, `docs/cli-spec.md`, `docs/output-spec.md`, `docs/tuning-guide.md`, `docs/ui-interaction-spec.md`, `docs/system-architecture.md`, `docs/tauri-commands.md`, `docs/gui-development.md`, `docs/l2-workflow.md`, `AGENTS.md`, `CHANGELOG.md` 等
   - **CLI オプション・GUI 設定の追加 / 公開 / 変更時**: `docs/ui-interaction-spec.md` §CLI オプションと GUI 到達性の対応表、`docs/quickstart.md` の症状表、`docs/tuning-guide.md` のパラメータ表・対処節、`docs/system-architecture.md` の呼び出し一覧、および `scripts/e2e/gui-smoke.mjs` の操作シナリオ有無を必ず確認する
5. **機械ガード**:
   - `scripts/check_declarations.py` / `docs/declaration-catalog.md` / `tests/scripts/test_check_declarations.py`
   - `scripts/check_agent_migration_sweep.py` / `tests/scripts/test_check_agent_migration_sweep.py`
   - `scripts/check_doc_code_refs.py` / `scripts/check_scope.py`
   - `tests/scripts/test_skill_record_verification.py` / `tests/scripts/test_wsl_gui_docs_drift.py` / `tests/scripts/test_gui_eval_rule.py`
   - `.github/scripts/check-pr-checklist.js` / `scripts/check-markdownlint.sh`

### Step 2: 文書化（Plan / Change Note）

Step 1 の洗い出し結果を `writing-plans`（通常〜大規模）または上記 **最小 5 行の軽量変更メモ**（小規模）へ記録してから、初めてコード・設定の編集に入る。

通常〜大規模変更の計画文書では、以下の 2 表を **`状態` 列を省略せず** 記載する（許容値: `open` / `todo` / `in-progress` / `done` / `blocked (<理由>)` / `deferred (#issue)` / `won't-fix (<理由>)`。波及ログの `区分` 列の `検証ブロック` は、commit / 最終化待ちや環境制約など Step 5 条件 3 由来の検証未完了項目を記録する区分とする）:

```markdown
| ID | 対象ファイル | 変更内容 | 検証方法 | 状態 |
| --- | --- | --- | --- | --- |
| P-1 | `<path>` | `<変更の要約>` | `<コマンドまたは確認方法>` | `todo` |

| # | 発見時点 | 内容 | 区分 | 対応 | 状態 |
| --- | --- | --- | --- | --- | --- |
| R-1 | `<Step/チェック名>` | `<判明した波及>` | `直接の波及` / `検証ブロック` | `<修正内容または対処>` | `open` |
```

### Step 3: 実装・テスト（Execute & Verify）

1. `executing-plans` に沿って計画の項目を順に実装する
2. 機能追加・バグ修正は `test-driven-development` に従い、必ず **失敗テスト先行 (RED → GREEN → REFACTOR)** で進める
3. 各検証は `verification-before-completion` に従い、最新状態のコマンドを実際に実行して終了コードと出力を確認する

### Step 4: 波及立ち戻り（Ripple-Back）

**能動トリガー**: Step 3 の実装・テストが一通り通ったら、完了報告へ進む前に **必ず Step 5 条件 4 の repo 横断 grep を 1 回実行する**。未更新の残存が 1 件でも見つかった場合は、この Step 4 へ立ち戻って波及ログへ追記してから修正・テストを反復する。

実装・テスト・レビュー中に、当初の計画文書（または軽量変更メモ）に記載していないファイル・テスト・CI・ドキュメント・機械ガードへの波及が判明した場合:

1. **その場で無記録に修正しない** — いったん手を止める
2. **計画文書（変更台帳・波及ログ）へ立ち戻って**、発見した波及内容・追加対象ファイル・追加検証方法を追記する
3. 波及の種別を `scope-guard`（Iron Law 3）に照らして判定する:
   - **直接の波及先**（呼び出し元、テスト、CI、機械ガード、関連 doc、同種バグの横展開）→ 計画文書へ追記した正当なスコープ拡大として受け入れ、Step 3 に戻って修正・テストする
   - **無関係な「ついで直し」**（今回の変更と因果関係のない既存不満・別機能改善）→ 受け入れない。`scope-guard` の (a) 別 issue 起票 / (b) revert に回す
   - **大規模化**（実質対象ファイル数 > 30 または実質追加行数 > 1,000、テスト・生成物・台帳・計画/アーカイブ文書・削除行を除く）や別レイヤーの独立設計が必要 → `AskUserQuestion` でユーザーに Phase 分割 / 別 issue 分離を確認する
4. 追加修正のテスト結果がさらに別の波及を生んだ場合も、同じループ（Step 1 → Step 2 → Step 3 → Step 4）を繰り返す

**実装・テスト・レビュー中に判明した波及はその場で無記録に直さない。必ず計画文書へ立ち戻り、影響範囲と検証方法を追記してから修正・テストを反復する。本行が発火点** [R-W2]。

### Step 5: 収束判定（Convergence Check）

以下の 4 条件を **すべて** 満たすまで Step 1〜4 を反復する:

1. **変更台帳の全 ID が完了**: 全行の `状態` 列が `done`（または合意済みの `deferred (#issue)` / `won't-fix (<理由>)`）である
2. **未処理波及 0 件**: 波及・追加修正ログに `open` / `todo` / `in-progress` / `blocked` / 未処置の行が残っていない
3. **対象チェックが最新状態で実測 pass**: 対象チェックの正は [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §PR 作成 path 別自動チェック・§実機検証 trigger 表・[`.agents/skills/gui-eval/SKILL.md`](../gui-eval/SKILL.md)・[`docs/testing-guide.md`](../../../docs/testing-guide.md) §GUI mutation testing とする（`verification-before-completion`）
   - **作業ツリー段階（未 commit の中間報告）**: 変更 path に該当する静的検査・単体テスト・ビルド・機械ガード・`python3 scripts/check_screenshot_freshness.py`（`--update` なしの drift 有無確認）を最新の作業ツリーで実測する。GUI 変更時の `scripts/wsl-gui-e2e.sh --workflow` は未 commit でも実行でき、変更操作が既存 workflow に無ければ `gui-eval` に従い同 PR でシナリオを拡張する（「既存シナリオに無い」は未実施理由にならない）。ツール仕様上 commit が必須のチェック（`gui/scripts/mutation.mjs` の certify 2 pass 台帳更新）および `docs/testing-guide.md`（`gui-artifact-finalize-once`）により PR マージ直前の最終コミット前に 1 回だけ確定する成果物（`gui/mutation-baseline.json` 更新・README スクショ再撮影と `--update`）が未確定の間は、波及ログに `blocked (commit / 最終化待ち)` と記録する（変更ソースの事前確認が必要なら `cd gui && npm run test:mutation -- --include '<file>'` で部分実行する）
   - **最終収束段階（commit 後・PR 作成直前）**: 上記の commit 必須・最終化項目を含め、最新 HEAD で全自動チェックが exit 0（`npm run test:mutation:status` は `FRESH`、`check_screenshot_freshness.py` は pass）であること。なお、Windows 実機専用チェック（`docs/l2-workflow.md` §実機検証 trigger 表の選択肢 B）または WSL2 環境不能時の GUI E2E（`gui-eval` Step 4 の可否確認コマンド出力に基づくフォールバック）について、ユーザーが PR 提出時フォールバックを承認し Self-Test Report へ plain bullet 1 行記録を残した場合は、波及ログの `状態` を `done (実機フォールバック承認・記録済)` として閉じてよい（ただし「実機検証済み」との完了主張は禁止する）
4. **取りこぼし横断 grep 0 件**: 変更・新設した識別子、対になる CLI オプション名・GUI 項目名、旧表記（「CLI のみ」「未対応」「非公開」「追加予定」等）、変更した節見出し・設定キーを対象に、履歴文書を除いた repo 横断 grep を実行し、未更新の残存が 0 件であることを確認する（確認した検索語と残存 0 件の結果を計画書または報告へ記録する。未追跡の新規ファイルも漏らさないよう `--untracked` を付ける）:

   ```bash
   git grep --untracked -nE "<変更識別子|対になるCLIオプション|旧表記|設定キー>" -- \
     . ':!docs/superpowers/**' ':!docs/archive/**' ':!docs/audits/**' ':!CHANGELOG.md'
   ```

- **報告直前ゲート（Pre-Report Gate）**: ユーザーへ完了報告または PR 本文を出力する直前に、条件 1〜4 を 1 件ずつ照合する。主エージェント側で解消すべき未達・`blocked`（commit / 最終化待ちの mutation testing・スクショ確定、WSL2 が利用可能なのに未拡張・未実行の GUI E2E、失敗中の自動チェックなど）が 1 条件でも残る場合、**完了主張・`(未処理 0 件)` の記載・PR 作成を禁止**し、次節の「未収束・中間報告時」形式で未処理件数と理由をそのまま報告する。

**変更台帳の全 ID 完了・未処理波及 0 件・対象チェックの最新実測 pass・取りこぼし横断 grep 0 件の 4 条件を報告直前ゲートですべて確認するまで収束とみなさない。本行が発火点** [R-W3]。

## 記録義務（収束時 / 未収束時 / 省略時とも 1 行必須）

収束時・誤字省略時は PR 本文（Self-Test Report の実機検証欄または収束ゲート行の直下）または完了報告に、未収束・中間報告時は作業報告に、以下のいずれか 1 行を必ず残す:

- **収束時（4 条件すべて充足 / PR 本文・完了報告）**: `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 0 件)`
- **未収束・中間報告時（作業報告専用 / PR 作成禁止）**: `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 <M> 件: <項目と理由>)`（commit / 最終化待ち・未解消ブロックが残る間は完了主張・PR 作成を禁止する）
- **誤字修正による省略時（PR 本文・完了報告）**: `影響確認: 影響なし（純粋な誤字修正）`

**収束時は `計画・波及収束:` 行（未収束時は `未処理 <M> 件` を明記し完了主張しない）、純粋な誤字修正による省略時は `影響なし（純粋な誤字修正）` の 1 行記録を必ず残す（空欄・無記載は未実施扱い）。本行が発火点** [R-W4]。

## Red Flags（この思考が浮かんだら STOP）

| 浮かんだ思考 | 現実 | 取るべき行動 |
| --- | --- | --- |
| 「小さいバグ修正だからメモを書かずに直そう」 | S2 違反。小さいバグほど波及・類似箇所を見落とす | 最小 5 行の軽量変更メモを書いてから `systematic-debugging` → TDD |
| 「変更台帳や波及ログに状態列を入れずに作った」 | Step 5 条件 1・2 の未処理判定が空文化する | Step 2 のテンプレート通り `状態` 列を必須で付ける |
| 「テストが落ちた別ファイルもついでに直しておこう（記録は後で）」 | 無記録修正は波及の追跡を壊す | 手を止めて計画文書（波及ログ）へ追記してから修正 |
| 「前から気になっていた別箇所も一緒に綺麗にしておこう」 | 波及ではなく無計画な「ついで直し」（Iron Law 3 違反） | `scope-guard` で別 issue 起票または revert |
| 「変更したファイルのテストが通ったから収束」 | 隣接テスト・機械ガード・横断 grep の確認が抜けている | Step 5 の 4 条件すべてを実測確認する |
| 「横断 grep は覚えている 1〜2 ファイルだけ見れば十分」 | `quickstart.md` / `system-architecture.md` / パラメータ表の取りこぼしが起きる | Step 5 条件 4 の `git grep` で履歴以外の repo 全域を走査する |
| 「既存 E2E シナリオに操作が無いから未実施として PR 本文に書いておこう」 | Iron Law 6 GUI 条 / `gui-eval` 違反（未実施理由は WSL2 環境不能のみ） | `scripts/e2e/gui-smoke.mjs` に操作シナリオを拡張して実行する |
| 「未 commit で mutation testing が止まったが他のテストは通ったので完了報告しよう」 | 報告直前ゲート違反。未実施チェックを隠した完了主張になる | 波及ログへ `blocked (commit / 最終化待ち)` を記録し、未収束形式 (`未処理 <M> 件`) で報告する |
| 「誤字修正のついでに説明文の仕様も少し書き換えた」 | 仕様変更が入ったら純粋な誤字修正ではない | 軽量変更メモに切り替えて影響確認を行う |
