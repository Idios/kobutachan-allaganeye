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
| R-W3 | 変更台帳の全 ID 完了・未処理波及 0 件・全チェック実測 pass・横断 grep 0 件の 4 条件を満たすまで収束させない | `変更台帳` / `未処理波及 0 件` / `実測 pass` / `横断 grep 0 件` |
| R-W4 | 完了時または省略時に PR 本文（または完了報告）へ 1 行記録を残す | `計画・波及収束:` / `影響なし（純粋な誤字修正）` / `空欄・無記載は未実施扱い` |

### 保証しないこと (本 skill が決めないもの)

| 本 skill が決めないこと | 扱い |
| --- | --- |
| 大規模化（touched > 30 file / diff > 1000 line）や別レイヤー独立設計の分割判断 | `scope-guard` および [`docs/refactor-pattern.md`](../../../docs/refactor-pattern.md) に従い `AskUserQuestion` でユーザー確認する |
| PR 作成後のレビュー指摘の (A)/(B)/(C) トリアージ・発散検知 | `review-pr` / `iterate-review` に委譲する（ただし (A) 修正中の波及立ち戻りは本 skill を適用） |
| 実機検証・GUI E2E の個別シナリオ内容 | `gui-eval` と [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §実機検証 trigger 表 に従う |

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
4. **ドキュメント / ヘルプ / CHANGELOG**: `--help`, `docs/cli-spec.md`, `docs/output-spec.md`, `docs/ui-interaction-spec.md`, `docs/l2-workflow.md`, `AGENTS.md`, `CHANGELOG.md` 等
5. **機械ガード**:
   - `scripts/check_declarations.py` / `docs/declaration-catalog.md` / `tests/scripts/test_check_declarations.py`
   - `scripts/check_agent_migration_sweep.py` / `tests/scripts/test_check_agent_migration_sweep.py`
   - `scripts/check_doc_code_refs.py` / `scripts/check_scope.py`
   - `tests/scripts/test_skill_record_verification.py` / `tests/scripts/test_wsl_gui_docs_drift.py` / `tests/scripts/test_gui_eval_rule.py`
   - `.github/scripts/check-pr-checklist.js` / `scripts/check-markdownlint.sh`

### Step 2: 文書化（Plan / Change Note）

Step 1 の洗い出し結果を `writing-plans`（通常〜大規模）または上記 **最小 5 行の軽量変更メモ**（小規模）へ記録してから、初めてコード・設定の編集に入る。

- 変更台帳の各項目に「ID / 対象ファイル / 変更内容 / 検証方法 / 状態」を持たせる
- 計画文書に「波及・追加修正ログ」セクションを用意する

### Step 3: 実装・テスト（Execute & Verify）

1. `executing-plans` に沿って計画の項目を順に実装する
2. 機能追加・バグ修正は `test-driven-development` に従い、必ず **失敗テスト先行 (RED → GREEN → REFACTOR)** で進める
3. 各検証は `verification-before-completion` に従い、最新状態のコマンドを実際に実行して終了コードと出力を確認する

### Step 4: 波及立ち戻り（Ripple-Back）

実装・テスト・レビュー中に、当初の計画文書（または軽量変更メモ）に記載していないファイル・テスト・CI・ドキュメント・機械ガードへの波及が判明した場合:

1. **その場で無記録に修正しない** — いったん手を止める
2. **計画文書（変更台帳・波及ログ）へ立ち戻って**、発見した波及内容・追加対象ファイル・追加検証方法を追記する
3. 波及の種別を `scope-guard`（Iron Law 3）に照らして判定する:
   - **直接の波及先**（呼び出し元、テスト、CI、機械ガード、関連 doc、同種バグの横展開）→ 計画文書へ追記した正当なスコープ拡大として受け入れ、Step 3 に戻って修正・テストする
   - **無関係な「ついで直し」**（今回の変更と因果関係のない既存不満・別機能改善）→ 受け入れない。`scope-guard` の (a) 別 issue 起票 / (b) revert に回す
   - **大規模化**（touched > 30 file または diff > 1000 line）や別レイヤーの独立設計が必要 → `AskUserQuestion` でユーザーに Phase 分割 / 別 issue 分離を確認する
4. 追加修正のテスト結果がさらに別の波及を生んだ場合も、同じループ（Step 1 → Step 2 → Step 3 → Step 4）を繰り返す

**実装・テスト・レビュー中に判明した波及はその場で無記録に直さない。必ず計画文書へ立ち戻り、影響範囲と検証方法を追記してから修正・テストを反復する。本行が発火点** [R-W2]。

### Step 5: 収束判定（Convergence Check）

以下の 4 条件を **すべて** 満たすまで Step 1〜4 を反復する:

1. **変更台帳の全 ID が完了**: 全項目が `done`（または合意済みの `deferred (#issue)` / `won't-fix (理由)`）である
2. **未処理波及 0 件**: 波及・追加修正ログに `in-progress` / `open` / 未処置の項目が残っていない
3. **全チェックが最新 HEAD で実測 pass**: 変更パスに応じた自動チェック・機械ガード・回帰テストが最新状態で exit 0 である（`verification-before-completion`）
4. **取りこぼし横断 grep 0 件**: 変更した識別子・旧表記・節参照・設定キーを repo 横断 grep し、未更新の残存が 0 件である

**変更台帳の全 ID 完了・未処理波及 0 件・全チェックの最新実測 pass・取りこぼし横断 grep 0 件の 4 条件をすべて満たすまで収束とみなさない。本行が発火点** [R-W3]。

## 記録義務（完了時 / 省略時とも 1 行必須）

PR 本文（Self-Test Report の実機検証欄または収束ゲート行の直下）または作業完了報告に、以下のいずれか 1 行を必ず残す:

- **通常実施時**: `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 0 件)`
- **誤字修正による省略時**: `影響確認: 影響なし（純粋な誤字修正）`

**完了時は `計画・波及収束:` 行、純粋な誤字修正による省略時は `影響なし（純粋な誤字修正）` の 1 行記録を必ず残す（空欄・無記載は未実施扱い）。本行が発火点** [R-W4]。

## Red Flags（この思考が浮かんだら STOP）

| 浮かんだ思考 | 現実 | 取るべき行動 |
| --- | --- | --- |
| 「小さいバグ修正だからメモを書かずに直そう」 | S2 違反。小さいバグほど波及・類似箇所を見落とす | 最小 5 行の軽量変更メモを書いてから `systematic-debugging` → TDD |
| 「テストが落ちた別ファイルもついでに直しておこう（記録は後で）」 | 無記録修正は波及の追跡を壊す | 手を止めて計画文書（波及ログ）へ追記してから修正 |
| 「前から気になっていた別箇所も一緒に綺麗にしておこう」 | 波及ではなく無計画な「ついで直し」（Iron Law 3 違反） | `scope-guard` で別 issue 起票または revert |
| 「変更したファイルのテストが通ったから収束」 | 隣接テスト・機械ガード・横断 grep の確認が抜けている | Step 5 の 4 条件すべてを実測確認する |
| 「誤字修正のついでに説明文の仕様も少し書き換えた」 | 仕様変更が入ったら純粋な誤字修正ではない | 軽量変更メモに切り替えて影響確認を行う |
