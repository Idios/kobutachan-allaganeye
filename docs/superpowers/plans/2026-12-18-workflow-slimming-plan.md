# 開発プロセス軽量化（Stage 1）実行計画

- **日付**: 2026-12-18
- **状態**: **Stage 1（`S1-1`〜`S1-4`）のみ承認済み**
- **基準 commit**: `1db7bfe`（`origin/develop-0.4.0`）
- **スコープ境界**: 本計画書が承認対象とするのは **Stage 1（開発プロセス・規約の軽量化）のみ** である。`lib.rs` 分割・GUI 画面からのロジック抽出・コア処理および CLI の Rust 統合（Python 廃止）は本計画書の承認範囲外とし、`v0.4.0` 出荷後に別 Issue で事前検証と設計を行ってから承認を得る（§5 参照）。

---

## 0. 確定した判断事項（Stage 1）

| ID | 論点 | 確定内容 |
| --- | --- | --- |
| D1 | `v0.4.0` リリースと Stage 1 の前後関係 | Stage 1（`S1-1`〜`S1-4`: 二拠点単一チェックアウト化・`iterate-review` 自動ループ廃止・実質追加行数ベースの規模別手続き・GUI 台帳更新の最終 1 回化・重複文書圧縮）を先に `develop-0.4.0` へ適用してから、`v0.4.0` の残タスクを消化して出荷する。 |
| A1 | 行数の数え方と Fast-Track / Phase 分割 / 俯瞰レビュー閾値 | 行数・ファイル数の判定には、テスト・生成物・台帳・計画/アーカイブ文書および**削除行**を除外した **実質対象ファイル数** と **実質追加行数** を使う。Fast-Track 上限は **実質追加行数 < 150 行**、Phase 分割基準は **実質対象ファイル数 <= 30 かつ実質追加行数 <= 1,000 行** とし、`CHANGELOG.md` を除く doc 変更行数（追加＋削除）が **50 行未満** の軽微な文書修正（`docs/superpowers/{specs,plans}/` 新規追加を除く）は俯瞰レビュー必須対象から除外する。 |
| A2 | Rust 移行（旧 Stage 2・3）の分離 | Rust 分割・コア/CLI 統合・Python 廃止は本 PR・本計画の承認対象から外し、`v0.4.0` 出荷後に別 Issue として起票・設計する。現行の `docs/release-process.md`（`0.5.0 = L5`）や `AGENTS.md`（`#865` 音声凍結方針）は変更しない。 |
| A3 | `S1-2` での収束ゲート維持と 5 種外の指摘の行き先 | `S1-2` で廃止するのは多ラウンド自動ループ skill（`iterate-review`）のみとし、PR `#1229` を受けて導入した **収束ゲート（`review-pr` Step 5.2）は維持**する。`(A)` 必須修正 5 種に入らない指摘は握り潰さず、新規 `deferred` issue も乱立させない（5 分以内で直せる軽微指摘は削除・ポインタ化優先で同 commit 修正し、それ以外はスコープごとに 1 本置く常設メンテナンス親 Issue へ `(C)` コメント集約する）。 |
| A4 | 残存 worktree と並行 PR 確認の対称撤去 | ディスク上に残っていた旧 OpenCode linked worktree 2 件を削除し、Pre-flight と `review-pr` Step 2.4 の両方から並行 PR 確認を撤去する。 |

---

## 1. 効果測定指標（Stage 1 KPI）

Stage 1 完了後、`develop-0.4.0` の後続 PR（直近 10 件）で次の指標を計測し、軽量化の効果を確認する。

| 指標 | Stage 1 前の実測値（2026-09〜12） | Stage 1 完了後の目標値 | 主な対応タスク |
| --- | --- | --- | --- |
| Fast-Track 適用率（`fix` / 軽微 `docs` PR）と PR 本文文字数 | `fix` 小規模 PR でも本文 8,700〜11,200 字 | `fix` PR の 70% 以上・50 行未満 `docs` PR が Fast-Track 対象となり、Fast-Track PR 本文が **1,500 字以下**（10〜15 行）に収まる | `S1-1` |
| 巨大 PR の事前検知率 | PR `#1229`（93 ファイル・15,426 行）が分割されずに提出された | 実質対象ファイル数 > 30 または実質追加行数 > 1,000 の PR が Pre-flight Step 2 と CI で 100% 検知され、無承認のまま通過する件数が **0 件** になる | `S1-1` |
| PR 作成後のレビュー往復ラウンド数 | `iterate-review` で最大 5 ラウンド反復 | `impact-converge` 事前収束＋単発 `review-pr`（収束ゲート維持）により、PR 作成後の修正往復が **中央値 1 ラウンド以下（最大 2 ラウンド）** に収まる | `S1-2` |
| GUI 修正 1 件あたりの付随コミット数 | 1 修正あたり台帳更新・accept・スクショ再取得で 3〜4 コミット（PR `#1229` で約 54/100 コミット） | 台帳更新とスクショ再取得が PR 最終 1 回のみとなり、付随コミットが **PR 全体で 1〜2 コミット** に減る | `S1-3` |
| 常時参照規約・仕様書の行数 | `AGENTS.md` 約 615 行、`docs/l2-workflow.md` 約 1,350 行、`docs/ui-interaction-spec.md` 1,738 行 | `AGENTS.md` **400 行以下**、`docs/l2-workflow.md` **750 行以下**、`docs/ui-interaction-spec.md` **900 行以下** | `S1-4` |

---

## 2. 変更台帳（`impact-converge` 準拠、Stage 1 のみ）

| ID | Stage | 対象ファイル群 | 変更内容サマリ | 主な検証方法 | 状態 |
| --- | --- | --- | --- | --- | --- |
| S1-1 | 1-1 | `.github/workflows/pr-checklist.yml`, `.github/workflows/check-pr-checklist-test.yml`, `.github/scripts/check-preflight-freshness.{js,test.js}`（削除）, `.github/scripts/check-pr-checklist.{js,test.js}`, `.github/pull_request_template.md`, `.agents/skills/{release,review-pr,gui-eval}/SKILL.md`, `scripts/{check_scope,check_declarations}.py`, `tests/scripts/test_{check_scope,check_declarations}.py`, `AGENTS.md`, `docs/{l2-workflow,issue-policy,overview-review-guide,release-process,wsl-gui-test,spec-index,declaration-catalog}.md` | VS Code（WSL2 + Windows 二拠点併用）での単一チェックアウト運用へ統一し、残存 worktree 削除・Pre-flight と `review-pr` Step 2.4 の並行 PR 確認撤去・`validate-preflight-freshness` と `EXECUTOR` 撤去を実施。実質追加行数ベースのサイズ計測を導入し、Fast-Track（実質追加 < 150 行）と 50 行未満 doc の俯瞰レビュー免除、Phase 分割基準（実質ファイル <= 30 / 実質追加 <= 1,000 行）の Pre-flight + CI 記録ゲート、Pre-flight Step 1〜4 番号統一、`declaration-catalog.md` 登録、`empirical-prompt-tuning` 任意化を実施 | `python3 scripts/check_scope.py --base origin/develop-0.4.0 --allow-multi-scope`, `pytest tests/scripts/`, `node --test .github/scripts/*.test.js`, `python scripts/check_declarations.py`, `python scripts/check_doc_code_refs.py`, `python scripts/check_agent_migration_sweep.py`, `bash scripts/check-markdownlint.sh` | done |
| S1-2 | 1-2 | `.agents/skills/iterate-review/**`（削除）, `.agents/skills/{review-pr,close-issue,enforce-acceptance-criteria,impact-converge,release}/SKILL.md`, `tests/scripts/{test_skill_record_verification,test_skill_reword_rule_refs,test_check_agent_migration_sweep}.py`, `scripts/check_agent_migration_sweep.py`, `AGENTS.md`, `docs/{l2-workflow,declaration-catalog,markdownlint-guide,spec-index}.md` | `iterate-review` 自動ループ skill を廃止し、`impact-converge`（設計・実装時）＋単発 `review-pr`（Step 5.2 の**収束ゲートは維持**）へ一本化。`review-pr` の `(A)` 必須修正を 5 種（受け入れ条件未達・機能バグ・破壊的書込/セキュリティ・テスト欠落・CI 失敗）に明確化し、5 種外の指摘は「5 分以内の削除/ポインタ化による同 commit 修正」または「スコープ別常設メンテナンス親 Issue への `(C)` 追記」へ振り分けて握り潰しと新規 `deferred` 乱立を両方防ぐ | `pytest tests/scripts/`, `python scripts/check_declarations.py`, `python scripts/check_agent_migration_sweep.py`, `bash scripts/check-markdownlint.sh` | done |
| S1-3 | 1-3 | `scripts/check_screenshot_freshness.py`, `tests/scripts/test_check_screenshot_freshness.py`, `image/screenshot-manifest.json`, `gui/mutator.accepted.json`, `.github/pull_request_template.md`, `AGENTS.md`, `docs/{l2-workflow,testing-guide,declaration-catalog}.md` | mutation 台帳更新とスクリーンショット再撮影を PR 最終コミット時の 1 回に限定。`check_screenshot_freshness.py` から非描画ロジック（`gui/src/utils/**` 等）を除外。`mutator.accepted.json` の `reason` から行番号記述を廃止（`#1199` 統合） | `pytest tests/scripts/test_check_screenshot_freshness.py`, `python scripts/check_screenshot_freshness.py`, `cd gui && npm run test:mutation:status`, `bash scripts/check-markdownlint.sh` | done |
| S1-4 | 1-4 | `AGENTS.md`, `docs/l2-workflow.md`, `docs/ui-interaction-spec.md`, `docs/knowledge/process-incident-notes.md`, `docs/declaration-catalog.md` | 数値目標（`AGENTS.md` <= 400 行、`docs/l2-workflow.md` <= 750 行、`docs/ui-interaction-spec.md` <= 900 行）と削除基準（①過去 PR 事故事例コラムの `docs/knowledge/` 移設 ②`declaration-catalog` 登録済み重複散文の SSoT ポインタ化 ③`ui-interaction-spec.md` の内部 React state 変数説明の削除）に基づき規約・仕様書を圧縮（結果: `AGENTS.md` 629→400 行、`docs/l2-workflow.md` 1325→742 行、`docs/ui-interaction-spec.md` 1738→481 行） | `python scripts/check_declarations.py`, `python scripts/check_doc_code_refs.py`, `bash scripts/check-markdownlint.sh`, 行数計測 | done |

---

## 3. Stage 1 各タスクの詳細仕様

### 3.1 `S1-1`（本 PR #1250）の確定仕様

1. **二拠点（WSL2 + Windows）の単一チェックアウト運用と worktree・並行 PR 確認の対称撤去**:
   - **VS Code + WSL2**（ext4 単一リポジトリ）と **VS Code + Windows**（NTFS 単一リポジトリ）を併用し、いずれの拠点でも linked worktree は使わずブランチを切り替えて開発する。残存していた OpenCode の linked worktree 2 件は `git worktree remove` で削除済みとする。
   - Pre-flight、`review-pr` Step 2.4、および PR テンプレート / `release` テンプレートから「並行 PR 重複確認」を対称に削除する。
   - `.github/workflows/pr-checklist.yml` の `validate-preflight-freshness` ジョブ、`.github/scripts/check-preflight-freshness.{js,test.js}`、および `resume-plan handoff protocol (EXECUTOR)` を廃止する。
2. **実質対象ファイル数・実質追加行数の定義と規模別 2 段階手続き**:
   - **集計除外対象**: テストファイル（`tests/**`, `gui/src/**/*.{test,spec}.*`, `gui/src/test-setup.ts`, `gui/src-tauri/tests/**`, `scripts/tests/**`, `.github/scripts/**/*.test.*`）、生成物・台帳（`gui/mutation-baseline.json`, `gui/mutator.accepted.json`, `image/screenshot-manifest.json`, `allaganeye/metadata_types.py`, `gui/src/types/metadata.generated.ts`）、計画・アーカイブ・監査記録（`docs/superpowers/**`, `docs/archive/**`, `docs/audits/**`）はファイル数・行数の集計から除外し、**削除行は行数に含めない**（残ったファイル数を **実質対象ファイル数**、その追加行数合計を **実質追加行数** と呼ぶ）。
   - **軽微 doc 修正の俯瞰レビュー免除**: `CHANGELOG.md` を除く doc ファイルの変更行数（追加＋削除）が **50 行未満** の場合は、`docs/superpowers/{specs,plans}/` への新規ファイル追加（条件 `(b)`）を除き、俯瞰レビュー起動条件 `(a)`・`(c)`・`(d)` の対象外とする。
   - **Fast-Track（小規模変更）**: 実質追加行数が **150 行未満** で、外部入力境界・`metadata` スキーマ・CLI オプションの追加・変更を含まず、かつ俯瞰レビュー起動条件に該当しない PR は、`## 概要 (Fast-Track)` と `#### Self-Test Report (machine-verified)` の 10〜15 行定型本文で提出できる。Fast-Track では `destructive write boundary audit`（非該当が前提条件）と `俯瞰レビュー`（非該当が前提条件）の記載を免除し、`- Refs #...`・`計画・波及収束:`・`収束ゲート:`・`CHANGELOG entry:` の各 1 行と、該当パス変更時のみの `実機検証` / `GUI E2E` 記録を求める。CI（`check-pr-checklist.js`）は Fast-Track 見出し使用時に実質追加行数 `< 150` と俯瞰レビュー非該当を機械検査する。
   - **Phase 分割基準と 3 点セット（Pre-flight Step 2 + Self-Test 記録 + CI 検査）**: `scripts/check_scope.py --base origin/<base>` は実質対象ファイル数 `<= 30` かつ実質追加行数 `<= 1,000` を検査し、計画された横断変更には `--allow-multi-scope`、ユーザー承認済みの大規模変更には `--allow-large` を提供する。通常 PR の `Self-Test Report` に `check_scope.py` 実行結果行を必須化し、閾値超過時は PR 本文に `--allow-large` の承認理由が記録されていなければ `check-pr-checklist.js` が fail-closed で停止する。
   - **Pre-flight 番号の統一**: `AGENTS.md`・`docs/l2-workflow.md`・`review-pr/SKILL.md`・`docs/declaration-catalog.md` のすべてで Pre-flight を **Step 1（base 同期・交差確認）→ Step 2（`check_scope.py` によるスコープ・規模検査）→ Step 3（変更 path 別自動チェック）→ Step 4（Codex adversarial-review）** の 4 段階に統一する。
3. **`empirical-prompt-tuning` の任意化**:
   - `skill 改修ワークフロー` を必須ゲートから任意リファレンスへ変更する。

### 3.2 `S1-2` の設計制約（収束ゲート維持と 5 種外の指摘の扱い）

1. **収束ゲートの維持**: PR `#1229` の事後分析で 2026-12-14 に導入した収束ゲート（再現条件・副作用列挙・docs 同期・ID 単位トリアージ・記録行・差分検証・計画波及収束）は `review-pr` Step 5.2 と `AGENTS.md` にそのまま残す。廃止するのは subagent を多ラウンド自動周回させる `iterate-review` skill のみとする。
2. **`(A)` 必須修正 5 種と 5 種外の行き先**:
   - 当該 PR のマージ前に必ず直す `(A)` は、①受け入れ条件未達 ②機能バグ・退行 ③破壊的書込・セキュリティ境界欠陥 ④変更に対するテスト欠落 ⑤CI / 機械ガード失敗 の 5 種とする。
   - 5 種に入らない指摘（既存文書の言い回し改善、リファクタ提案、周辺コメント整理など）は次の 2 経路のみに振り分け、**黙殺（握り潰し）も新規 `deferred` issue 起票も禁止**する:
     - **同 commit 即時吸収**: 削除または SSoT へのポインタ化を中心に 5 分以内で副作用なく直せるものは、同 PR 内で直して終える。
     - **常設メンテナンス親 Issue への `(C)` 集約**: それ以外の非ブロッカー改善は、スコープ（`docs` / `gui` / `cli`）ごとに 1 本だけ開いておく常設メンテナンス親 Issue へ `(C)` コメントとして追記し、区切りのよいバッチ PR でまとめて消化する（個別 issue を増やさない）。

### 3.3 `S1-4` の削減目標と削除基準

- **目標行数**: `AGENTS.md` 400 行以下、`docs/l2-workflow.md` 750 行以下、`docs/ui-interaction-spec.md` 900 行以下。
- **削除・移設の 3 基準**:
  1. 過去 PR の事故事例・経緯コラム（「PR #XXX Round Y で起きた失敗」の長文解説）は規則の 1 文だけを残し、事例本文は `docs/knowledge/` へ移すか削除する。
  2. `docs/declaration-catalog.md` で SSoT が定義されている事項は、複製先から規則本文の言い換えを削り SSoT へのリンク 1 行に置き換える。
  3. `docs/ui-interaction-spec.md` から React 内部 state 変数名・hook 実装手順の散文説明を削り、「画面の入出力・利用者から見える状態遷移・不変条件」のみを残す。

---

## 4. 波及・追加修正ログ（`impact-converge` R-W2 準拠）

| ID | 発見段階 | 波及対象 | 処置内容 | 状態 |
| --- | --- | --- | --- | --- |
| RP-01 | S1-1 事前影響確認 | `.github/workflows/check-pr-checklist-test.yml`, `.github/scripts/check-pr-checklist.{js,test.js}` | `check-preflight-freshness.test.js` 削除に合わせて runner coverage 件数下限と旧参照コメントを更新した | done |
| RP-02 | S1-1 事前影響確認 | `tests/scripts/test_skill_record_verification.py`, `docs/declaration-catalog.md` | `test_skill_record_verification.py` が `AGENTS.md` と `docs/l2-workflow.md` の変更収束・収束ゲート必須語を pin しているため当該必須条項を維持し、`iterate-review` 関連 pin の整理は S1-2 で実施する | done |
| RP-03 | S1-1 事前影響確認 | `.agents/skills/release/SKILL.md`, `docs/release-process.md`, `.github/pull_request_template.md` | リリース PR テンプレートからも旧 Pre-flight 並行 PR 宣言行を撤去し、`pull_request_template.md` から CI 非対象の儀式用チェックボックスを整理した | done |
| RP-04 | S1-1 独立レビュー (`F1`/`F2`/`F4`) | `.github/pull_request_template.md`, `docs/{l2-workflow,release-process,wsl-gui-test}.md`, `.agents/skills/{release,review-pr,gui-eval}/SKILL.md` | Fast-Track 定型本文に `- Refs #123` と `- CHANGELOG entry:` を追加し、削除節参照・linked worktree 残存表現を同期した | done |
| RP-05 | S1-1 独立レビュー (`F5`/`F6`/`F7`) | `scripts/check_scope.py`, `tests/scripts/test_check_scope.py` | multi-scope とサイズ検査の同時出力、rename/copy 時のファイル数重複排除、`--max-files` / `--max-lines` の入力検証を追加した | done |
| RP-06 | PR #1250 レビュー (`P-1`/`P-2`/`P-6`/`G-1`/`G-2`) | `scripts/check_scope.py`, `tests/scripts/test_check_scope.py`, `docs/issue-policy.md`, `.github/scripts/check-pr-checklist.{js,test.js}`, `docs/overview-review-guide.md` | 未登録パスのスコープ対応追加、`--allow-multi-scope` 追加、テスト・生成物・台帳・計画文書・削除行を除いた実質ファイル数/実質追加行数への切替、Fast-Track `< 150` 行化、50 行未満 doc の俯瞰レビュー免除、`Self-Test Report` への `check_scope.py` 記録行追加と CI 強制を反映した | done |
| RP-07 | PR #1250 レビュー (`P-3`/`P-4`/`P-5`/`G-3`/`G-4`) | `AGENTS.md`, `docs/l2-workflow.md`, `docs/declaration-catalog.md`, `scripts/check_declarations.py`, `tests/scripts/test_check_declarations.py`, `.agents/skills/{review-pr,release}/SKILL.md`, `.github/pull_request_template.md` | Fast-Track 条件と免除記録の 3 箇所統一、Pre-flight Step 1〜4 への全箇所改番（旧 Step 5 残存解消）、残存 OpenCode worktree 2 件削除と `review-pr` Step 2.4 並行 PR 確認の対称撤去、PR テンプレートの `Base branch` / Windows `pyright` / 現行 `mutation` 文言の復元、台帳 2 ID 登録を反映した | done |
| RP-08 | PR #1250 レビュー (`G-5`/`C-1`/`C-2`) | `docs/superpowers/plans/2026-12-18-workflow-slimming-plan.md` | 本計画書を Stage 1 のみに限定して改名し、Stage 1 KPI 表・`S1-2` の収束ゲート維持と 5 種外指摘の行き先・`S1-4` の目標行数と削除基準を明文化し、Rust 移行構想は未承認の将来検討事項として §5 に分離した | done |
| RP-09 | PR #1250 Round 2 独立レビュー (`F1`〜`F5`) | `.github/scripts/check-pr-checklist.{js,test.js}`, `.github/pull_request_template.md`, `.agents/skills/{release,scope-guard,impact-converge}/SKILL.md`, `docs/{l2-workflow,declaration-catalog}.md`, `scripts/{check_scope,check_declarations}.py`, `tests/scripts/test_check_declarations.py` | ①`scanRequiredSections` 内で HTML コメント・コードブロック除外後に Fast-Track 見出しを判定し俯瞰レビュー該当 PR も拒否 ②`--allow-large` 理由必須化と placeholder false-red 解消 ③`release/SKILL.md` への `--allow-large` 追加 ④周辺 skill/doc の実質行数表現統一 ⑤除外パターン 14 個の文字列一致検査と `git diff -c diff.renames=true` 明示を反映した | done |
| RP-10 | S1-2 事前影響確認 | `scripts/check_agent_migration_sweep.py`, `tests/scripts/test_check_agent_migration_sweep.py` | `test_slash_skills_match_actual_skill_dirs` が `_SLASH_SKILLS` と `.agents/skills/` の実体一致を要求するため、skill ディレクトリ削除に合わせて `iterate-review` を `_SLASH_SKILLS` から除き、`_SLASH_POSITIVE` の leading 用 fixture を別 skill に差し替えた | done |
| RP-11 | S1-2 事前影響確認 | `tests/scripts/test_skill_record_verification.py`, `tests/scripts/test_skill_reword_rule_refs.py` | `iterate-review` の SKILL.md を読む定数・シナリオ・収束ゲート pin（`R-I11`）を除去し、`review-pr` の `R-P1` と `AGENTS.md` の収束ゲート pin は維持した。本文更新の共通手順 test は `close-issue` 単独の宣言検査に縮約した | done |
| RP-12 | S1-2 事前影響確認 | `docs/spec-index.md` | 索引の `2026-05-10-iterate-review-and-review-pr-redesign.md` 行を削除した（living doc の `iterate-review` 残存ゼロを優先。spec 本体は `docs/superpowers/specs/` に履歴として残置） | done |
| RP-13 | S1-2 事前影響確認 | `AGENTS.md`, `.agents/skills/review-pr/SKILL.md`, `docs/l2-workflow.md` | `review-pr` §G subagent invocation mode（`iterate-review` 専用の dispatch 契約）を削除し、`(A)` 必須修正 5 種と 5 種外の行き先（同 commit 即時吸収 / スコープ別常設メンテナンス親 Issue への `(C)` 集約）を SSoT 側（`docs/l2-workflow.md` §(A) PR 内修正優先 規約）と `AGENTS.md` に書き、skill はそこを参照する形にそろえた | done |
| RP-14 | S1-2 事前影響確認 | 常設メンテナンス親 Issue (`docs` / `gui` / `cli`), `docs/superpowers/plans/2026-12-18-workflow-slimming-plan.md` | 3 スコープの親 Issue は未作成のため本 PR では起票せず、skill 本文を「未作成のスコープは `create-task` で起票する」と定め、タイトル案を PR 本文と完了報告へ記載した（3 件以上の起票は Iron Law 2 の事前確認対象） | done |
| RP-15 | S1-2 横断 grep | `docs/developer-setup.md` | 固有スキル一覧の例示から `iterate-review` を除いた（living doc の残存 grep で検出） | done |
| RP-16 | S1-2 横断 grep | `.agents/skills/release/SKILL.md` | リリース PR の俯瞰レビュー残 findings の処置表記を新しい振り分け（(A) / (C) 集約）へ同期した | done |
| RP-17 | S1-2 俯瞰レビュー (`O1`) | `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | 新しい (A) 必須修正 5 種と 5 種外の行き先が 3 spot に現れるため `review-triage-policy` 行を台帳へ登録し、id 集合 pin (`EXPECTED_IDS`) を同期した | done |
| RP-18 | S1-3 事前影響確認 | `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | 台帳更新・再撮影の 1 回化と accept `reason` の行番号禁止が 2 spot 以上に現れるため `gui-artifact-finalize-once` / `mutation-accept-reason-no-line-refs` 行を登録し、id 集合 pin (`EXPECTED_IDS`) を同期した | done |
| RP-19 | S1-3 事前影響確認 | `tests/scripts/test_mutator_accepted_reasons.py` | 行番号禁止規約の検査 test を新設した（修正前の `gui/mutator.accepted.json` は 59 entry が違反、修正後は 0 entry） | done |
| RP-20 | S1-3 事前影響確認 | `scripts/check_screenshot_freshness.py`, `scripts/capture-readme-screens.mjs`, `image/screenshot-manifest.json` | `source_exclude` 追加で対象集合が変わり digest がずれるため、PNG の sha256 が変わらないことを確認して `--update` で再 baseline し、除外変更時の再 baseline 手順を manifest の notes と両 script の docstring に記録した | done |
| RP-21 | S1-3 事前影響確認 | `docs/l2-workflow.md` | PR テンプレートにスクリーンショット確認の checkbox を追加したことに伴い、Self-Test Report 規約の全 checkbox 数を「全 15 box（受け入れ条件 2 + Self-Test Report 13）」から「全 16 box（受け入れ条件 2 + Self-Test Report 14）」へ同期した | done |
| RP-22 | S1-3 事前影響確認 | `.github/scripts/check-pr-checklist.test.js` | 実テンプレートの checkbox 総数を固定する test (`#936 D9`) が 15 を期待していたため、`check_screenshot_freshness.py` 行追加に合わせて 16 へ同期した | done |
| RP-23 | S1-4 事前影響確認 | `docs/knowledge/process-incident-notes.md` | 3 文書から削る事故・経緯コラム（PR #627 / #1229 / ae-eval3 / #930 / #1051 / #597 / #746 / #741 / #967 / #649〜#721 / #916 等）を 1 ファイルへ移設し、`AGENTS.md` / `docs/l2-workflow.md` から参照した（`check_declarations.py` の path-refs が参照先実在を検査する） | done |
| RP-24 | S1-4 事前影響確認 | `tests/scripts/test_skill_record_verification.py`, `tests/scripts/test_gui_eval_rule.py`, `tests/scripts/test_skill_reword_rule_refs.py`, `tests/scripts/test_check_declarations.py` | 圧縮時に pin された見出し・箇条・識別子（収束ゲート箇条、Iron Law 3 / 開発ワークフロー / バグ修正時の方針の必須語、GUI E2E 発火行と trigger 表 2 行、`bulk 閾値 (3 件)`、`削除 / SSoT へのポインタ化`、`元 issue の抽出定義`、Exit Codes 表、sweep の 5 class 列挙行・除外 bullet）を維持し、`pytest tests/scripts/test_check_declarations.py` ほか 117 件の pass を確認した | done |
| RP-25 | S1-4 事前影響確認 | `docs/declaration-catalog.md`, `tests/scripts/test_check_declarations.py` | 複製 spot はファイル単位で残るため台帳の id 集合・行の変更は不要だった（`check_declarations.py` 38 行 green を確認）。圧縮は「SSoT へのリンク 1 行化」と内部 state 説明の削除で行い、ファイルの複製先自体は消していない | done |
| RP-26 | S1-4 事後確認 | `AGENTS.md`, `docs/l2-workflow.md`, `docs/ui-interaction-spec.md` | 行数実測は `AGENTS.md` 400 行 / `docs/l2-workflow.md` 742 行 / `docs/ui-interaction-spec.md` 481 行（すべて目標以下）。markdownlint 0 error、`check_doc_code_refs.py` / `check_declarations.py` / `check_agent_migration_sweep.py` すべて green | done |

---

## 5. 本計画の対象外（`v0.4.0` 出荷後に別 Issue で設計・承認する将来構想）

以下は開発者との事前議論で方向性のみ共有された将来構想であり、**本計画書および PR #1250 では承認済みとしない**。`v0.4.0` 出荷後に独立した設計 Issue を起票し、少なくとも次の 6 点を検証・定義してから改めて承認を得る。

1. **対象構想**: `gui/src-tauri/src/lib.rs` のモジュール分割と GUI 画面からのロジック抽出、および検知・切り抜き・書き出しコアと CLI の Rust 一本化（製品 Python パッケージ・PyInstaller の廃止）。
2. **別 Issue で設計・事前検証が必須となる未決事項**:
   - **既存テスト資産とベースラインの扱い**: 約 3,260 件の `pytest` 資産と `v0.3.0` 実動画 GT ベースライン（G1〜G7）をどの単位で Rust テストへ置換・維持するか。
   - **移行期間中の二重実装の整合**: Python 実装と Rust 実装が並存する期間に、仕様変更の二重反映漏れをどう防ぐか（CLI/GUI 間の parity 機構の設計）。
   - **純 Rust 画像処理の事前数値検証（PoC）**: C++ OpenCV を使わずに masked NCC・Canny・モルフォロジー・縮小補間の数値精度と速度が実動画 GT 基準を満たすかの PoC、および `indicators.npz` テンプレート資産のバイナリ形式・読込方式。
   - **全モジュールの棚卸し**: `presence.py`、`frames.py`、`probe_state.py`、`system_info.py`、`ffmpeg_path.py`、`detection/migrations.py`、`minimap`、`debug-brightness`、`integrity.py` 等を含む全 Python モジュールと全 CLI サブコマンドの漏れのない移行マッピング。
   - **ロードマップ・バージョン割当との整合**: `docs/release-process.md` が `0.5.0` に割り当てている L5（OBS プラグイン統合、`#1107`）との前後関係・バージョン番号の調整。
   - **凍結中機能の扱いと規約同期**: `#865` で「期限なし凍結」としている音声モジュール（`allaganeye/audio/`）を廃止へ変更する場合の Issue 合意と `AGENTS.md` 等の記述更新。
