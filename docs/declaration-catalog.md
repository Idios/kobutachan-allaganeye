# Declaration Catalog

同一の事実が 2 spot 以上に現れるものの台帳。各行は「SSoT 1 箇所 + 複製 spot + 強制モード」を宣言する。**正は本表**で、強制は `scripts/check-declarations.mjs` が実装し、id 集合の固定は `scripts/tests/check-declarations.test.mjs` が担う。

## 規約

- 行を追加するときは `mode` を必ず 1 つ選ぶ。`prose-only` は「機械検証しない」ことの**明示**であり、理由を備考に書く
- `gate` は `none` / `ci:<job>[:<step 名 substring>]` / `script:<path>::<func>` のいずれか。複数は `+` で連ねる
- `status` は `active` (gate 実装済み) か `planned:<phase>` (未実装。phase は実装計画の PR 番号)
- **行を消すと検査は緑のまま**になる (未登録クラスは drift ではない)。消失は test の id 集合 pin が検出する
- **備考に書くのは ① SSoT の所在 ② gate を持たない理由 (または gate の根拠) ③ 再確認トリガー。** 検証機構の内訳 (どの test / 定数が何を検査するか) を**箇所数や対応表として列挙しない** — 内訳は実装側を読めば分かる。列挙すると実装変更のたびに台帳側だけが陳腐化し、検証境界の事実誤認を生む (実例: #1093 のレビューで過大記述 → 過少記述 → symbol 名の誤りと 3 ラウンド消費)。1 文の根拠を添えるのは可 (規制するのは列挙である)

## 台帳

| id | 事実 | SSoT | 複製 spot | mode | gate | status |
| --- | --- | --- | --- | --- | --- | --- |
| exit-codes | exit code と実装の対応 | crates/allaganeye-core/src/error.rs | AGENTS.md | checked | script:scripts/check-declarations.mjs::check_exit_codes | active |
| cli-options | サブコマンドの option 集合 | crates/allaganeye-cli/src/cli.rs | docs/cli-spec.md | checked | script:scripts/check-declarations.mjs::check_cli_options | active |
| tauri-commands | #[tauri::command] の関数集合 | gui/src-tauri/src | docs/tauri-commands.md, gui/src/types/tauri-bindings.generated.ts | checked | ci:doc-tauri-commands-drift + ci:gui-rust-linux:Verify generated tauri-bindings.generated.ts is up to date | active |
| bulk-threshold | bulk 操作の閾値 3 件 | AGENTS.md | docs/l2-workflow.md | checked | script:scripts/check-declarations.mjs::check_bulk_threshold | active |
| required-checks | required status checks 8 件 | docs/release-process.md | .github/workflows/ci.yml, .github/workflows/markdownlint.yml, .github/workflows/pr-checklist.yml | checked | script:scripts/check-declarations.mjs::check_required_checks | active |
| line-refs | living doc の行番号参照禁止 | docs/coding-conventions.md | AGENTS.md, docs/*.md, .agents/skills/*/SKILL.md | checked | script:scripts/check-declarations.mjs::check_line_refs | active |
| path-refs | backtick path 参照の解決 | docs/coding-conventions.md | AGENTS.md, docs/*.md, .agents/skills/*/SKILL.md | checked | script:scripts/check-declarations.mjs::check_path_refs | active |
| metadata-schema | metadata.json スキーマ | schemas/metadata.schema.json | gui/src/types/metadata.generated.ts | generated | ci:gui-frontend:Verify generated metadata.generated.ts is up to date | active |
| indicator-events | L4 イベント (`events[]` / `HighlightEvent`) のフィールド集合と意味 | schemas/metadata.schema.json | docs/metadata-spec.md, docs/cli-spec.md, docs/output-spec.md, docs/tauri-commands.md, docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md | checked | script:scripts/check-declarations.mjs::check_indicator_events | active |
| indicator-status | KO / ASSIST ステージ結果 (`indicator_status`) の値と writer 規則 | schemas/metadata.schema.json | docs/metadata-spec.md, docs/cli-spec.md, docs/output-spec.md, docs/ui-interaction-spec.md | prose-only | none | active |
| version-locations | バージョン保持箇所 | scripts/check-version-consistency.mjs | docs/versioning.md | checked | ci:version-check | active |
| error-hints | Tauri error と hint の対応 | gui/src-tauri/src/error.rs | docs/tauri-commands.md | checked | ci:doc-error-hint-drift | active |
| shipped-commands | 出荷サブコマンド集合 | crates/allaganeye-cli/src/cli.rs | README.md, docs/quickstart.md | checked | ci:feature-announcement | active |
| model-routing | 用途別モデル割当 | AGENTS.md | docs/l2-workflow.md, docs/overview-review-guide.md | prose-only | none | active |
| gui-screens | GUI 画面数 8 | gui/src/state/appStateStore.ts | AGENTS.md, docs/gui-development.md, docs/ui-architecture.md, docs/ui-interaction-spec.md, docs/design/README.md, README.md | prose-only | none | active |
| detection-modules | Rust コアのモジュール一覧 | crates/allaganeye-core/src | AGENTS.md | prose-only | none | active |
| codex-invocation | codex CLI の focus 渡し方 (`--base` と `[PROMPT]` の併用不可 / PROMPT 単独形式) | docs/l2-workflow.md | .agents/skills/review-pr/SKILL.md | prose-only | none | active |
| sweep-classes | 用語 sweep checker の検出 class 5 種 | scripts/check-agent-migration-sweep.mjs | AGENTS.md, .github/workflows/ci.yml, scripts/tests/check-agent-migration-sweep.test.mjs | prose-only | none | active |
| sweep-exclusions | 用語 sweep checker の除外 class と各 class の追跡状況 | scripts/check-agent-migration-sweep.mjs | AGENTS.md, scripts/tests/check-agent-migration-sweep.test.mjs | prose-only | none | active |
| zed-hook-fallbacks | Zed 期の強制・継続機構の対応表 (hook 別の代替と強制力) | docs/l2-workflow.md | AGENTS.md | prose-only | none | active |
| rust-audit-ignores | cargo audit の ignore 台帳 (既知 advisory 10 件) と CI gate の関係 | gui/src-tauri/.cargo/audit.toml | .github/workflows/security-audit.yml, docs/ci-security-audit.md | prose-only | none | active |
| prose-not-restatement | 規約 doc / 台帳の備考で実装の内訳を prose 複製しない | docs/declaration-catalog.md | docs/l2-workflow.md | prose-only | none | active |
| layer-model | レイヤー構成（L1〜L8 の名称・目的） | AGENTS.md | docs/release-process.md, docs/design-overview.md, docs/issue-policy.md, docs/superpowers/plans/2026-09-04-v040-roadmap.md | prose-only | none | active |
| mutation-gate-scope | mutation wrapper で差分 / full モードの判定と、変更ソースのゲートが掛かる run / 掛からない run の条件（squash 後の内容一致祖先・rebase 分岐点フォールバック・既測定時 fail-closed を含む） | gui/scripts/mutation.mjs | AGENTS.md, docs/testing-guide.md | prose-only | none | active |
| gui-eval | GUI 評価の標準機構 (WSL headless GUI E2E) と非実施時の記録義務 | AGENTS.md | docs/l2-workflow.md, .agents/skills/gui-eval/SKILL.md, docs/wsl-gui-test.md, docs/testing-guide.md, docs/l2-e2e-checklist.md | prose-only | none | active |
| pages-site | GitHub Pages の公開 URL / デプロイ元 branch / 公開対象 | docs/github-pages.md | .github/workflows/pages.yml, _config.yml, README.md, assets/js/site.js | prose-only | none | active |
| convergence-gate | レビュー収束の定義と変更時検証（再現・差分・層間一致・OS境界・Codex最終レビュー・ID トリアージ） | AGENTS.md | .agents/skills/review-pr/SKILL.md | prose-only | none | active |
| dual-env-workflow | WSL2 + Windows 二拠点並列開発の責務分担と開発環境前提 | docs/l2-workflow.md | AGENTS.md, docs/developer-setup.md, docs/gui-development.md, docs/wsl-gui-test.md, docs/testing-guide.md, docs/release-process.md | prose-only | none | active |
| change-convergence-workflow | 変更収束ワークフロー（影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束、S2 適用境界、Iron Law 3 波及拡大境界） | docs/l2-workflow.md | AGENTS.md, .agents/skills/impact-converge/SKILL.md, .agents/skills/scope-guard/SKILL.md, .agents/skills/review-pr/SKILL.md, docs/issue-policy.md, .github/pull_request_template.md | prose-only | none | active |
| overview-review-launch-condition | 俯瞰レビューの起動条件（4 条件・50 行未満軽微 doc 免除・`CHANGELOG.md` 除外）と記録書式 | .github/scripts/check-pr-checklist.js | .github/pull_request_template.md, docs/overview-review-guide.md, AGENTS.md, .agents/skills/review-pr/SKILL.md | prose-only | none | active |
| source-issue-extraction | PR からの「元 issue」抽出定義（`closingIssuesReferences` ∪ 行頭 `Refs` 宣言行）・孤立 PR 文言・判定記号 4 値・`FN` 記法 | .agents/skills/enforce-acceptance-criteria/SKILL.md | .agents/skills/review-pr/SKILL.md, .agents/skills/close-issue/SKILL.md, docs/l2-workflow.md | prose-only | none | active |
| root-dotfiles-guard | repo root 直下の追跡許可ドットファイル allowlist とスクリプト拡張子禁止ガード | scripts/check-root-dotfiles.mjs | .github/workflows/ci.yml, docs/l2-workflow.md, .gitignore | checked | ci:repo-guards:Check root dotfiles and scripts | active |
| win-test-ci-scope | Windows 専用パス・hook テストを CI job `repo-guards-windows` が実行する範囲と対象外 | docs/testing-guide.md | docs/gui-development.md, .github/workflows/ci.yml | prose-only | none | active |
| fast-track-pr-criteria | Fast-Track PR 本文の適用条件（実質追加 < 150 行・境界/スキーマ/CLI オプション変更なし・俯瞰レビュー非該当）と免除記録 | docs/l2-workflow.md | AGENTS.md, .github/pull_request_template.md, .github/scripts/check-pr-checklist.js, .agents/skills/review-pr/SKILL.md | prose-only | none | active |
| phase-split-thresholds | Phase 分割検討閾値（実質対象ファイル <= 30・実質追加行 <= 1,000）と規模集計除外対象 | scripts/check-scope.mjs | .github/scripts/check-pr-checklist.js, AGENTS.md, docs/l2-workflow.md, docs/issue-policy.md, docs/refactor-pattern.md, .github/pull_request_template.md, .agents/skills/review-pr/SKILL.md, .agents/skills/scope-guard/SKILL.md, .agents/skills/impact-converge/SKILL.md | checked | script:scripts/check-declarations.mjs::check_phase_split_thresholds | active |
| review-triage-policy | レビュー指摘の (A) 必須修正 5 種と 5 種外の行き先（同 commit 即時吸収 / スコープ別常設メンテナンス親 Issue へ (C) 集約） | docs/l2-workflow.md | AGENTS.md, .agents/skills/review-pr/SKILL.md | prose-only | none | active |
| gui-artifact-finalize-once | GUI の mutation 台帳更新と README スクリーンショット再撮影は PR マージ直前の最終コミット前に 1 回だけ行う（修正中は `--reporter` での差分確認のみ） | docs/testing-guide.md | AGENTS.md, docs/l2-workflow.md, .agents/skills/impact-converge/SKILL.md, .github/pull_request_template.md, scripts/capture-readme-screens.mjs | prose-only | none | active |
| mutation-accept-reason-no-line-refs | `gui/mutator.accepted.json` の `reason` にソース行番号を書かない（関数名・条件式・シンボル名で書く） | docs/testing-guide.md | AGENTS.md, scripts/tests/mutator-accepted-reasons.test.mjs | prose-only | none | active |
| cli-gui-parity | CLI オプションと GUI 到達性（公開 / 非公開と理由）の対応表 | docs/ui-interaction-spec.md | docs/gui-development.md, docs/tuning-guide.md, docs/l2-workflow.md, .github/pull_request_template.md | prose-only | none | active |
| python-retirement-sweep | Python 完全撤去ガード（追跡 Python 資産・CI workflow・Dependabot・living doc の残存ゼロ） | scripts/check-python-retirement-sweep.mjs | .github/workflows/ci.yml, scripts/tests/check-python-retirement-sweep.test.mjs | checked | ci:repo-guards:Check Python retirement sweep | active |

## 備考

### mirror から外した spot (Phase 2 の判断)

- **`exit-codes`**: `docs/cli-spec.md` の per-command Exit Codes 表は「そのコマンドの挙動」の記述であり、全体表 (AGENTS.md) とは事実の粒度が違う。全部を機械突合すると散文まで縛るため、**AGENTS.md の全体表のみ**を検査対象にした。`output-spec.md` / `metadata-spec.md` の code 言及も同様に文脈記述
- **`tauri-commands-agents`**: 行を削除した。`AGENTS.md` の command 列挙をやめて [`docs/tauri-commands.md`](tauri-commands.md) へのポインタにしたため、複製そのものが消えた (#818 の「複製せずリンク」)。行の削除は test の id 集合 pin が検出する
- **`iron-law`**: 行を削除した。Claude Code 専用 `session-start.sh` hook を廃止 (#1236) したことで Iron Law 本文の所在が `AGENTS.md` 単一になり、複製 spot が消滅した
- **`test-migration-ledger`**: 行を削除した。`PR 3-8f2` で Python 資産の撤去が完了し、残存ゼロを検査する `python-retirement-sweep` へ役割を移した

### prose-only の理由

- `pages-site`: SSoT は `docs/github-pages.md`。公開 URL / デプロイ元 branch / 公開対象の一覧と初回セットアップ手順を同 doc に集約し、workflow / `_config.yml` / README は設定値またはポインタのみを持つ。`assets/js/site.js` の除外 path リダイレクト対象は `_config.yml` の `exclude` と同期する。**gate を持たない理由**: GitHub Pages 側の設定と自然言語の説明が対象で、repo 内に機械可読な正が無い。**再確認トリガー**: repository rename / custom domain 設定 / deploy branch の変更 / 公開対象の追加・除外。
- `mutation-gate-scope`: SSoT は `gui/scripts/mutation.mjs`（モード判定・基準解決・fail-closed と `gate` 記録）。**gate を持たない理由**: 実行時の分岐自体は `scripts/tests/mutation-wrapper-base-fallback.test.mjs` と CI `mutation-baseline` が検査するが、doc 側の散文説明との一致は自然言語の判定であり機械化しない。**再確認トリガー**: `runs` の組み立て / モード判定（差分 vs full）/ 基準解決（履歴・squash 祖先・rebase フォールバック・fail-closed）を変えたとき (#1179 / #1203 / #1204)
- `gui-eval`: SSoT は `AGENTS.md` §Iron Law 6。**gate を持たない理由**: GUI 評価を実施したか / 未実施理由を記録したかは自然言語の判断で機械化できない。**再確認トリガー**: `scripts/wsl-gui-e2e.sh` のオプション・workflow の操作対象を変えたとき / GUI 評価ルールの条文を変えたとき

- `model-routing`: モデル名は外部サービス側の名称で、repo 内に機械可読な正が無い。**再確認トリガー**: モデルの追加・廃止 / ルーティング表の行追加・削除 / OpenCode・Zed の `subagent`・`spawn_agent` 仕様変更。変更時は `AGENTS.md` §モデルルーティング を起点に手動照合する
- `rust-audit-ignores`: ignore の正は `gui/src-tauri/.cargo/audit.toml` の `[advisories] ignore` (ID 列はここにしかない)。「ignore に無い advisory が存在しないこと」は CI の `cargo audit --deny warnings` が検査するが、doc 散文・追跡 issue との整合は機械化しない。**再確認トリガー**: ignore の ID を追加・削除したとき / `security-audit.yml` の `working-directory` を変えたとき (cargo-audit は `<cwd>/.cargo/audit.toml` しか読まないため、位置が変わると ignore が効かない)
- `gui-screens`: 画面数の正は `gui/src/state/appStateStore.ts` の `AppScreen`（現在 8）。`gui/src/screens/` には画面でないコンポーネント (`DetectionParamsPanel.tsx` / `ClipRangeView.tsx`) も同居するため、**ディレクトリの `.tsx` 数とは一致しない**（実測 10）。doc 側の画面数の主張は文脈付きで機械抽出すると誤検出が多いため prose-only。**再確認トリガー**: `AppScreen` への追加・削除。変更時に台帳の数と doc の「N 画面」を照合する
- `detection-modules`: `AGENTS.md` §モジュール構成 は索引であり、`detection/*` は行内で列挙される。完全一致を強制すると索引の自由度を失う。**再確認トリガー**: `crates/allaganeye-core/src/` または `crates/allaganeye-cli/src/` への module 追加・削除・rename。`scripts/check-doc-code-refs.mjs` の symbol 検査が rename を拾う
- `codex-invocation`: 検証対象は **外部 CLI (`codex`) の受理仕様**であり、CI に `codex` を持ち込まない方針のため機械検証しない。**再実測トリガー**: `codex` CLI を version up したとき / `codex review --help` の `[PROMPT]`・`--base` の記述が変わったとき。実測記録は `docs/l2-workflow.md` §Step 4 の invocation path の注記 (日付・version 付き)
- `sweep-classes`: 検出 class の定義と一致検査は `scripts/check-agent-migration-sweep.mjs` と `scripts/tests/check-agent-migration-sweep.test.mjs` を正とする。**台帳の gate では検証しない** (`gate: none`)。`ci:<job>` は job 単位、`script:<path>::<func>` は関数単位でしか指せず、テスト側の一致検査を `checked` として表せない。**再確認トリガー**: checker に検出 class を追加・削除したとき / `AGENTS.md` の sweep 種別列挙を編集したとき
- `sweep-exclusions`: 除外 class と追跡状況の帰属は `scripts/check-agent-migration-sweep.mjs` と `scripts/tests/check-agent-migration-sweep.test.mjs` を正とし、**本台帳では再掲しない**。**台帳の gate では検証しない** (`gate: none`)。**再確認トリガー**: 除外 class の追加・削除 / 追跡先 issue の起票・クローズ (追跡先が CLOSED になったら「追跡しない / 追跡済み」へ人手で書き換える)
- `prose-not-restatement`: 基準は本 doc §規約 (備考に書く内容の制約) を正とし、ここには複製しない。`docs/l2-workflow.md` §(A) PR 内修正優先 規約 側はレビュー時の適用 (reword より削除 / ポインタ化) を書く。**gate を持たない理由**: 「備考が実装の内訳を列挙していないか」は自然言語の完全性の判定であり、機械化できない (弱い gate を `checked` として提示すると、何を検証しているかを誤読させる)。**再確認トリガー**: 台帳に新しい備考 bullet を追加したとき / レビューで「前ラウンドの修正文そのもの」への指摘が 2 ラウンド続いたとき。**2026-11-11 に発火** (PR #1108 の 4 ラウンド連続) し、`review-pr` skill に発火点を置いた。参照の存在は pin するが、規約の適用可否は依然として機械化しないため gate は `none` のまま (#1112)
- `zed-hook-fallbacks`: SSoT は `docs/l2-workflow.md` §Zed 期の強制・継続機構 の機構マトリクス (強制力の尺度を含む)。`AGENTS.md` は同節への**ポインタ spot** で、事実の複製は置かない。同 doc 内の §強制メカニズム / §ローカルブランチ掃除 / §俯瞰レビュー fallback の注記は**同節を参照する 1 行**にとどめ、機構別の代替・強制力を再掲しない。**再確認トリガー**: 強制・継続機構や手動代替手順を変更したとき / エージェント基盤側に機械強制 hook が追加されたとき (#1067 / #1236)
- `layer-model`: レイヤー構成 (L1〜L8 の名称・目的) は設計の narrative で、**repo 内に機械可読な正が無い** (コード側に層分割は存在しない)。同じ構成が 5 spot に現れるため台帳に載せる。SSoT は `AGENTS.md` §段階的アーキテクチャ。**リリース割当は本行の対象外** (正は `docs/release-process.md` のバージョンマトリクス)。**gate を持たない理由**: 層名と目的は散文で、一致検査は自然言語の意味判定になる (弱い gate を `checked` として提示すると検証範囲を誤読させる)。**再確認トリガー**: レイヤーの挿入・繰り下げ・統合を決定したとき (2026-11-10 の L5 = OBS プラグイン挿入が該当)。このときは層番号で個別の層を指す doc を grep で掃く (#1108 のレビューで `release-process.md` / `design-overview.md` / `bug-report-guide.md` の取りこぼしが見つかっている)
- `indicator-status`: enum の**形**は `gui/scripts/generate-ts.mjs` の drift gate (`metadata-schema` 行) が押さえる。**gate を持たない理由**: どの値をどの writer が書くかは実行経路の事実で、schema だけからは検証できない。値の意味は `docs/metadata-spec.md` §`indicator_status` を正とする。**再確認トリガー**: 値を追加・改名したとき / writer を追加・削除したとき / GUI の空状態分岐 (§2.8.0) を変えたとき
- `convergence-gate`: SSoT は `AGENTS.md` §レビュー収束の定義。複製は `review-pr` Step 5.2 (R-P1) の手順内にある。**gate を持たない理由**: 「元の再現条件で fail→pass を実測したか」「旧 vs 新の差分が意図したものだけか」「OS 実挙動を確認したか」は実行結果の評価で、CI で機械検証できない（弱い gate を checked として提示しない）。**再確認トリガー**: 収束ゲートの条件や `review-pr` skill の手順を変えたとき / PR が 2 巡以上収束しなかったとき (2026-12-14 に PR #1229 の ae-eval3 で発火、ae-eval4 N11 で requirement pin を review-pr に置いた)
- `dual-env-workflow`: SSoT は `docs/l2-workflow.md` §二拠点並列開発 (WSL2 + Windows)。他 doc は対象領域のポインタ・拠点別手順のみを持つ。**gate を持たない理由**: 拠点間の開発責務分担は自然言語の運用方針であり、機械検証できない（弱い gate を checked として提示しない）。**再確認トリガー**: L5 OBS プラグイン等の新規開発領域を追加するとき / ユーザー配布ターゲットを変更するとき / WSL2・Windows CI ジョブ境界を変更するとき (#1236)
- `change-convergence-workflow`: SSoT は `docs/l2-workflow.md` §変更収束ワークフロー。複製 spot は入口ルール・手順実装・収束ゲート接続を持つ。**gate を持たない理由**: 「影響確認を実施したか」「波及判明時に計画文書へ立ち戻ってから修正したか」は実行過程の判断であり CI で機械検証できない（発火行と必須条項の pin は `scripts/tests/skill-record-verification.test.mjs` が担うが、弱い gate を checked として提示しない）。**再確認トリガー**: 変更収束ループの段階・S2 適用境界・Iron Law 3 の波及拡大基準・導入スキル構成を変更するとき (#1236)
- `overview-review-launch-condition`: SSoT は `.github/scripts/check-pr-checklist.js` の `evaluateLaunchCondition` / `validateOverviewReviewRow`。複製 spot は PR テンプレート・ガイド・スキル・AGENTS.md の案内文。**gate を持たない理由**: 実行時の判定自体は CI `validate-checklist` と `.github/scripts/check-pr-checklist.test.js` が検査するが、各 doc 間の散文説明の一致は機械検証しない（弱い gate を checked として提示しない）。**再確認トリガー**: 起動条件の閾値・除外対象・記録書式を変更するとき (#1234)
- `win-test-ci-scope`: SSoT は `docs/testing-guide.md` §クロスプラットフォームテストの実行範囲。`docs/gui-development.md` はポインタ、`.github/workflows/ci.yml` は選択される対象一覧を持つ。**gate を持たない理由**: 「追加した Windows 専用テストが CI ジョブ（`repo-guards-windows`）の実行行で選択されているか」は自然言語の説明と CI 設定の照合であり、機械化していない（弱い gate を `checked` として提示しない）。**再確認トリガー**: Windows 専用テストを追加・削除したとき / 該当 CI ジョブのテスト実行行を変えたとき / CI の対象 OS を変えたとき (#32)
- `source-issue-extraction`: SSoT は `.agents/skills/enforce-acceptance-criteria/SKILL.md` §元 issue の抽出定義。他 skill と `docs/l2-workflow.md` は同節を参照する。**gate を持たない理由**: 参照存在と抽出コマンドの実測挙動は `scripts/tests/skill-record-verification.test.mjs` が pin するが、自然言語の手順文全体の一致は機械検証しない（弱い gate を checked として提示しない）。**再確認トリガー**: 元 issue の抽出規則・孤立 PR の統一文言・判定記号・`FN` 記法を変更するとき (#1235)
- `fast-track-pr-criteria`: SSoT は `docs/l2-workflow.md` §PR body 規約 §1 Fast-Track。実質追加行数の上限（`< 150`）自体は `.github/scripts/check-pr-checklist.js` が検査するが、「外部入力境界・スキーマ・CLI オプションの追加・変更なし」の意味判定や免除記録の散文説明一致は機械化しない（弱い gate を checked として提示しない）。**再確認トリガー**: Fast-Track の行数上限・除外条件・免除記録項目を変更するとき (PR #1250)
- `review-triage-policy`: SSoT は `docs/l2-workflow.md` §(A) PR 内修正優先 規約。複製 spot は `AGENTS.md` §レビュー指摘のトリアージと (A) 必須修正 5 種 と `review-pr` Step 5b。**gate を持たない理由**: 「5 種のどれに当たるか」「5 分以内に直せるか」は自然言語の判断であり CI で機械検証できない（弱い gate を checked として提示しない）。**再確認トリガー**: 必須修正 5 種の内容・5 種外の行き先・スコープ別常設メンテナンス親 Issue の運用を変えたとき (Stage 1-2)
- `gui-artifact-finalize-once`: SSoT は `docs/testing-guide.md` §「GUI mutation testing」§「台帳更新のタイミング」と §README スクリーンショットの鮮度。**gate を持たない理由**: 「最終コミット前に 1 回だけ行ったか」は実行順序の判断であり CI で機械検証できない（台帳・スクショの鮮度自体は CI `mutation-baseline` / `screenshot-freshness` が見る）。**再確認トリガー**: 台帳更新 / 再撮影のタイミング規則を変えたとき / 対象 path の自動チェック表 (`docs/l2-workflow.md` §PR 作成 path 別自動チェック) を変えたとき (Stage 1-3)
- `mutation-accept-reason-no-line-refs`: SSoT は `docs/testing-guide.md` §「生存 mutant の扱い」。複製 spot は `AGENTS.md` §Iron Law 6 と検査 test。**gate を持たない理由**: 機械検査は `scripts/tests/mutator-accepted-reasons.test.mjs` で行うが、台帳の `gate` 欄は CI job か `scripts/check-declarations.mjs` に登録した関数単位でしか宣言できず、test 側の検査を `checked` として提示しない（弱い gate を checked として提示しない）。**再確認トリガー**: `reason` の記述規約を変えたとき / accept の保存形式を変えたとき (Stage 1-3、Refs #1199)
- `cli-gui-parity`: SSoT は `docs/ui-interaction-spec.md` §「CLI オプションと GUI 到達性の対応表」。`docs/tuning-guide.md` は個別パラメータの GUI 導線、`docs/l2-workflow.md` と `.github/pull_request_template.md` は CLI オプション追加時の更新義務を持つ。**gate を持たない理由**: 表の網羅性（CLI の全オプションが表に載っているか）と GUI 実装との一致は自然言語とコードの照合であり、機械化していない（弱い gate を `checked` として提示しない）。**再確認トリガー**: CLI オプションの追加・変更・削除 / GUI に control を追加したとき / 非公開理由（自動・frozen・CLI 専用・未対応）を変えたとき (#1138)
