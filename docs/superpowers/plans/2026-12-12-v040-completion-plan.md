# v0.4.0 完成計画（develop-0.4.0 → v0.4.0）

- **日付**: 2026-12-12
- **状態**: **承認済み**（Idios が 2026-12-12 に D1〜D6 を承認）
- **対象**: `origin/develop-0.4.0` → `v0.4.0`（L4 + L6 + L7 ハイライト機能）
- **基準 commit**: `e687ebb`（2026-12-12、`origin/develop-0.4.0`）/ `dde5a6b`（v0.3.2、`main`）
- **前提 doc**:
  - [`2026-09-04-v040-roadmap.md`](2026-09-04-v040-roadmap.md)（0.4.0 / 0.5.0 ロードマップ）
  - [`2026-09-10-l4l6-highlight-signal-model-design.md`](../specs/2026-09-10-l4l6-highlight-signal-model-design.md)（信号モデル）
  - [`2026-11-25-l6-streak-scoring-design.md`](../specs/2026-11-25-l6-streak-scoring-design.md)（L6 スコア）
  - [`2026-11-16-l4-event-output-format-design.md`](../specs/2026-11-16-l4-event-output-format-design.md)（`events[]`）
  - [`docs/release-process.md`](../../release-process.md)（リリースゲート）

## 0. 決定事項（2026-12-12 承認済み）

| # | 論点 | 決定 |
| --- | --- | --- |
| D1 | #1162（L6 信号追加、P1） | `deferred` を付与し、優先度を P2/P3 に下げて **0.5.0 へ**。L6 spec §7.2 が「0.4.0 では実施しない」と明記しているため |
| D2 | #136（サムネ）/ #137（投稿提案、P2） | `deferred` を付与し **0.5.0 へ**。0.4.0 の受け入れ条件は「検出→切り抜き」まで |
| D3 | #151（音声トラック無し）/ #140（処理時間） | **#151 は moot として close**（音声は #865 で期限なし凍結、KO / ASSIST 信号は音声非依存）。**#140 は維持**し、indicators の実測を追記 |
| D4 | #1200（自動検出失敗の理由非表示） | **仕様変更を承認**。理由と hint を表示し、`docs/ui-interaction-spec.md` §2.6.3 を同時更新 |
| D5 | #1122（遮蔽された ASSIST の取りこぼし） | **修正せず close**。recall 26/27 = **0.963**（ゲート 0.8 以上）を根拠に既知の制限として記録する |
| D6 | #135 の CLI 表面 | **`clips --rank` / `--top N`** を採用。新コマンドは増やさず、GUI は `metadata.highlights[]` を読む |

### 決定によるゲートへの影響

- P1: **#135 を close すれば 0 件**（#1162 は `deferred`）。
- P2: **#1132 / #1045 / #925 を close**、**#136 / #137 は `deferred`**。既存の `deferred`（#1107 / #809 / #867 / #753 / #670 / #480 等）は維持。
- #1122 / #151 / #925 は **Wave 0 で close**。#1122 の既知の制限は Wave 3 で公開 doc と CHANGELOG に記録する。

## 1. 現状（2026-12-12 実測）

| 項目 | 値 |
| --- | --- |
| `origin/develop-0.4.0` | `e687ebb`（2026-12-12） |
| `main` | `dde5a6b` = v0.3.2（2026-09-03） |
| 差分 | **87 commits ahead** |
| CI / Release / Deploy Pages | 最新 tip で **すべて success** |
| バージョン保持箇所 | **すべて 0.3.2 のまま**（`python scripts/check_version_consistency.py` の対象 6 フィールド） |
| open issue | **70 件** |
| open PR | 6 件（すべて Dependabot → `main`。0.4.0 の機能 PR はゼロ） |
| ローカル `develop-0.4.0` | origin より遅れている場合がある（実測時は 5 commits）。**着手前に fetch + fast-forward** |

### 実装済み

- **L4 検出**: `allaganeye/video/indicators.py`（masked NCC、戦意値ゲージのバー左キャップ anchor、位置・スケールの多フレーム合意）、`events[]` / `indicator_layout` / `indicator_status` の metadata write-back、`detect` / `split` への既定 ON 統合（#1106 / #1116 / #1118 / #1124 / #1128 / #1141 / #1153）
- **L4/L7 手動切り抜き**: `allaganeye/commands/clips.py`（`--pre` / `--post` / `--gap` / `--codec` / `--event-index` / `--expected-mtime` / `--overwrite`）、GUI ClipsScreen の範囲確認（#1130 / #1131 / #1133 / #1134 / #1139 / #1156）
- **L6 スコア**: `allaganeye/highlights/scoring.py`（ストリーク束ね・rule-based スコア・`rank_streaks` / `to_highlights`）と GT ハーネス（#1049 / #1161）
- **GUI**: IndicatorsScreen / ClipsScreen / ClipRangeView、`--masked` / `--vtuber` の検出経路選択（#1125–#1127 / #1136）
- **検証基盤**: indicators GT / scoring GT / clips slow / mutation testing（#1106 / #1049 / #1154 / #1155）

### 未実装（ギャップ）

| ギャップ | 根拠 |
| --- | --- |
| **L6 スコアがユーザー導線に無い** | `score_events` / `rank_streaks` の利用箇所が **tests と scripts だけ**。CLI・GUI・`clips` から import されていない |
| **`metadata.highlights[]` が無い** | `schemas/metadata.schema.json` に `highlights` が存在しない（L6 spec が「write-back は L7 #135」と明記） |
| **`clips` は発生順のみ** | `allaganeye/commands/clips.py` は `events[]` をそのまま計画。スコア順・上位 N 件の概念なし |
| **GUI はスコアを出さない** | ClipsScreen は `metadata.events` を発生順に一覧（画面の `score` は検出信頼度で L6 スコアではない） |
| **v0.4.0 ゲート未定義** | `docs/release-process.md` に `v0.4.0 (L4 + L6 + L7) 固有項目` 節が無い（想定行だけ存在） |
| **E2E checklist が v0.2.0 のまま** | `docs/l2-e2e-checklist.md` に Indicators / Clips 画面の項目が無い |
| **状態表が古い** | `AGENTS.md` の L6/L7 が「未着手」、`docs/design-overview.md` も「将来」 |
| **CHANGELOG が不完全** | `[Unreleased]` に indicators / clips の entry が無い（GUI 設定とバグ修正 6 件のみ） |

## 2. 完成の定義

### 2.1 機能の受け入れ条件

録画 → `detect`（KO / ASSIST イベント）→ **スコア順ハイライト一覧** → 範囲確認 → `clips` が、CLI と GUI の両方で一気通貫で動く。

- L4: KO / ASSIST の発生時刻が `events[]` に残る（実装済み）
- L6: `events[]` からストリークを束ね、スコアと順位が付く（**配線が残**）
- L7: スコア上位を選んで前後マージン付きで切り抜ける（**配線が残**）
- GUI: ハイライト候補の一覧・スコア・範囲指定・切り抜き（**スコア表示が残**）

### 2.2 リリースゲート

**共通項目**（`docs/release-process.md` §レイヤーリリース受け入れゲート）:

- [ ] develop 上で対象スコープの全 PR がマージ済み
- [ ] リリース PR の HEAD で CI 全ジョブ緑
- [ ] security 再チェック（`cargo audit` / `pip audit` / `npm audit` + Dependabot alert）
- [ ] required status checks の ruleset 8 件が有効
- [ ] バージョン保持箇所が全箇所 `0.4.0`（`python scripts/check_version_consistency.py` が exit 0）
- [ ] CHANGELOG に `## [0.4.0] - YYYY-MM-DD`（タグ日 JST）と規約適合 entry
- [ ] `deferred` ラベル付き issue を全件レビュー
- [ ] 対象スコープの **P1 全 close / P2 全 close または `deferred`**

**v0.4.0 固有項目（案。Wave 3 で確定）**:

- [ ] **G4: indicators GT** — `pytest -m slow tests/test_indicators_gt.py`。KO / ASSIST 別 recall ≥ 0.8 / precision ≥ 0.8、collect > 0 を確認
- [ ] **G5: scoring GT** — `pytest tests/test_highlight_scoring_gt.py`。既定窓 ±10 秒の rho / precision@10 が pin 済み下限以上
- [ ] **G6: clips slow** — `pytest -m slow tests/test_clips_slow.py`。`copy` / `h264` の尺が許容内
- [ ] **G7: 既存回帰** — OBS / masked / VTuber baseline（0.3.0 の G1–G3）を再実行
- [ ] **M4: GUI 実機** — Indicators / Clips 画面を実録画で通す（スコア順・上位 N 件・範囲上書き）
- [ ] **M5: Portable ZIP 起動** — `allaganeye.bat` 引数なし（GUI）と `--version`（CLI）
- [ ] **M6: クリップ目視** — 生成 MP4 の映像・音声・尺に破綻がない
- [ ] **M7: metadata 互換** — 旧 `metadata.json` が読める / 新フィールドは optional

> `pyproject.toml` の `addopts = "-m 'not slow and not baseline_regen'"` により、marker 省略時は slow が全 deselect される。G4 / G6 は **`-m slow` を明示**し、collect 件数が 0 でないことを確認する。

## 3. Issue 棚卸（open 70 件、2026-12-12）

| バケット | 件数 | 対象 | 扱い |
| --- | --- | --- | --- |
| **A. 0.4.0 で実装・修正** | 5 | **#135**（L7 スコア駆動切り抜き・P1）、**#1132**（中断時の書きかけ MP4・P2）、#1157（統合テストの post_match）、#1224 / #1200（minimap の無反応・理由非表示） | Wave 1–2 |
| **B. 0.4.0 で close（決定済み）** | 3 | #1122（遮蔽 ASSIST）、#151（音声トラック無し）、#925（masked baseline ゲート実装済み） | Wave 0 |
| **C. 0.4.0 で deferred（決定済み）** | 3 | #1162（L6 信号追加）、#136（サムネ）、#137（投稿提案） | Wave 0 |
| **D. リリース工学・公開 doc** | 5 | #1045（spec→公開 doc）、#933（doc 陳腐化 9 件）、#1206 / #1207 / #1208（skill/doc 整合） | Wave 3 |
| **E. 品質・プロセス（非ブロッカー）** | 10 | #1204（mutation gate の穴）、#1203、#1197、#1199、#1096、#975、#1111、#1110、#1109、#997 | Wave 4（0.4.1 可） |
| **F. 維持・更新のみ** | 2 | #140（処理時間 risk。indicators 実測を追記）、#1170（tauri advisory 追跡） | Wave 3 / 継続 |
| **G. P3 UX / refactor / 依存（0.4.1 以降）** | 16 | #1137、#1138、#1145、#964、#937、#742、#671、#882、#432、#957、#951、#412、#373、#479、#326、#32 | 0.4.1 以降 |
| **H. deferred 維持 / 0.5.0** | 26 | #1107（OBS）、#125 / #126 / #128 / #129 / #130 / #150 / #152（L4 OCR/Whisper 系）、#139、#63 / #28（L8）、#131 / #132 / #133 / #134（旧 LLM）、#518、#753 / #809 / #866 / #867 / #480 / #861 / #921 / #670 / #968 / #953 | 維持 |

> **合計 70 件**。`deferred` を付けない規約（プロセス改善・refactor）に従い、E / G は `deferred` を付けずに「0.4.1 以降」をコメントで明示する。

### 3.1 個別の disposition

- **#135（P1）**: 本文の作業項目のうち「ダイジェスト結合」「出力プリセット」「MoviePy 比較」は **新規 issue に切り出して 0.5.0**。0.4.0 では「スコア駆動選択 + `highlights[]` + GUI」を実装して close する。
- **#1132（P2）**: clips / export / minimap の 3 経路で、中断時に部分出力を削除する。
- **#1157（P3）**: `len(metadata["matches"]) == len(output_files)` を `post_match` 除外に修正する。
- **#1224 / #1200**: MinimapScreen の無効理由をクリック時に表示し、自動検出 reject の理由を表示する。`docs/ui-interaction-spec.md` §2.6.3 を同時更新。
- **#1122**: 修正せず close。`20260116_1.mp4` 812.9–814.0 秒の ASSIST 1 件（recall 26/27 = 0.963）を既知の制限として記録する。
- **#925**: v0.3.2 で pin 済み baseline ゲートが実装済み（masked-20260527 / masked-20260529 が bit-exact 一致）。close。
- **#151**: 音声は #865 で期限なし凍結、KO / ASSIST 信号は音声非依存。moot として close。
- **#140**: indicators の走査実測（944 秒で約 25 秒 / 2.8 時間で約 4.5 分）を追記して維持。
- **#1162 / #136 / #137**: `deferred` を付与。#1162 は P1 → P2/P3 に下げる。

## 4. 実行計画

```mermaid
graph TD
  W0[Wave 0: 棚卸・判断反映] --> W1[Wave 1: #135 L6/L7 配線]
  W0 --> W2[Wave 2: 新機能バグ]
  W1 --> W3[Wave 3: リリース工学]
  W2 --> W3
  W3 --> R[v0.4.0 タグ]
  W3 -.並行.-> W4[Wave 4: 品質・プロセス]
```

### Wave 0: 棚卸と判断反映（0.5 日）

- [ ] `git fetch origin` → ローカル `develop-0.4.0` を `origin/develop-0.4.0` に fast-forward
- [ ] #925 を close（実装済み根拠をコメント）
- [ ] #1122 を close（recall 26/27 = 0.963、既知の制限として記録する旨をコメント）
- [ ] #151 を close（音声凍結 #865 / 音声非依存を根拠にコメント）
- [ ] #1162 / #136 / #137 に `deferred` を付与。#1162 の優先度を P2/P3 に変更
- [ ] #140 に indicators の実測を追記
- [ ] v0.4.0 トラッキング issue を 1 本起票（受け入れ条件 + ゲート案 + 本計画へのリンク）
- [ ] E / G バケットの issue に「0.4.1 以降」をコメント（`deferred` は付けない）

### Wave 1: #135 L6/L7 配線（クリティカルパス、1.5–2 週間）

**設計方針（W1-1 で確定する）**:

- `events[]` を書く経路（`detect` / `split` / `indicators`）で、**同じ atomic write** に `highlights[]` を載せる（L6 の write-back を L7 で実施）。
- `clips` に `--rank` / `--top N` / `--window SEC` を追加。`--rank` は `highlights[]` のスコア順、`--top` は上位 N 件。
- GUI は `metadata.highlights[]` を読み、スコア順・上位 N 件を表示する。`highlights[]` が無い旧 metadata は発生順のまま（スコア列は非表示）。
- `--event-index`（手動 1 件）は現行どおり維持する。

| PR | 内容 | 主なファイル | 検証 |
| --- | --- | --- | --- |
| **W1-1** | `docs(spec): L7 スコア駆動ハイライト選択の設計` | `docs/superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md` | 設計レビュー（Fable / Codex） |
| **W1-2** | `feat(metadata): highlights[] を schema / writer に追加` | `schemas/metadata.schema.json` / `scripts/codegen/generate.py` / `allaganeye/metadata_types.py` / `docs/metadata-spec.md` | schema test / codegen test / 旧 metadata の後方互換 |
| **W1-3** | `feat(clips): スコア順の選択と highlights[] の write-back` | `allaganeye/commands/clips.py` / `allaganeye/commands/indicators.py` / `allaganeye/detection/indicator_stage.py` / `docs/cli-spec.md` / `docs/output-spec.md` | `tests/test_clips.py` / `test_clips_cli.py` / `test_highlight_scoring.py` |
| **W1-4** | `feat(gui): ClipsScreen にスコア順と上位 N 件を追加` | `gui/src/screens/ClipsScreen.tsx` / `gui/src/state/clipsStore.ts` / `docs/ui-interaction-spec.md` | `npm test` / `npm run typecheck` / mutation status |
| **W1-5** | `test(highlights): scoring GT + end-to-end 回帰` | `tests/test_highlight_scoring_gt.py` / `tests/test_clips_slow.py` / `tests/fixtures/highlights_gt/` | `pytest` / `pytest -m slow tests/test_clips_slow.py` |

**W1 の受け入れ条件**:

- [ ] `metadata.highlights[]` が `detect` / `split` / `indicators` の write に含まれる（optional field、旧 metadata は読める）
- [ ] `clips --rank --top N` がスコア順に N 件を書き出す
- [ ] GUI でスコア・順位・KO / ASSIST 数が見え、上位 N 件を切り抜ける
- [ ] `--event-index` の手動経路が壊れていない
- [ ] GT / slow / GUI テストが緑

### Wave 2: 新機能バグ（並行、約 1 週間）

| PR | 内容 | 主なファイル | 検証 |
| --- | --- | --- | --- |
| **W2-1** | `fix(gui): 中断時に書きかけのクリップを残さない`（#1132） | `gui/src-tauri/src/lib.rs`（clips / export / minimap の kill 経路） | Rust unit test / 実機で中断 |
| **W2-2** | `fix(gui): 開始・自動検出できない理由を表示する`（#1224 / #1200） | `gui/src/screens/MinimapScreen.tsx` / `docs/ui-interaction-spec.md` §2.6.3 | `MinimapScreen.test.tsx` / 実機 |
| **W2-3** | `test: post_match を考慮して metadata 件数を検証する`（#1157） | `tests/test_integration.py` | `pytest -m slow_pipeline tests/test_integration.py` |

### Wave 3: リリース工学（3–5 日 + 実機）

1. **公開 doc / プロセス doc**
   - #1045（spec 内容の公開 doc 移行）、#933（doc 陳腐化の残件）、#1206 / #1207 / #1208
   - `AGENTS.md` の L6 / L7 状態、`docs/design-overview.md`、`docs/release-process.md` の版表を更新
   - #1122 の既知の制限を公開 doc と CHANGELOG に記録
   - #140 に indicators の実測を追記
2. **ゲート確定**
   - `docs/release-process.md` に `v0.4.0 (L4 + L6 + L7) 固有項目`（G4–G7 / M4–M7）を追記
   - `docs/l2-e2e-checklist.md` に Indicators / Clips / ハイライト選択の項目を追加
3. **CHANGELOG / 版 bump**
   - `[Unreleased]` を `## [0.4.0] - YYYY-MM-DD` へ。indicators / clips / L6 スコア / GUI 選択 / 既知の制限を entry 化
   - `/release minor` で 6 フィールドを 0.4.0 に更新（`python scripts/check_version_consistency.py`）
4. **リリース PR / タグ**
   - `release/v0.4.0 → main` のリリース PR（CI 全緑 / security / ruleset）
   - G4–G7 / M4–M6 を実行し、結果を PR 本文に記録
   - タグ `v0.4.0` → GitHub Release（日付はタグ日 JST）

### Wave 4: 0.4.1 以降（品質・プロセス / P3）

- **最優先**: #1204（mutation gate が survivor を見逃して certified になりうる穴）
- その他: #1203 / #1197 / #1199 / #1096 / #975 / #1111 / #1110 / #1109 / #997
- P3 UX / refactor / 依存: #1137 / #1138 / #1145 / #964 / #937 / #742 / #671 / #882 / #432 / #957 / #951 / #412 / #373 / #479 / #326 / #32
- #1170 は upstream 更新待ちで継続追跡

## 5. 検証コマンド

```bash
# 全体
pytest
pytest -m slow tests/test_indicators_gt.py
pytest tests/test_highlight_scoring_gt.py
pytest -m slow tests/test_clips_slow.py

# GUI
cd gui && npm test
cd gui && npm run lint
cd gui && npm run typecheck
cd gui/src-tauri && cargo check

# repo ガード
python scripts/check_version_consistency.py
bash scripts/check-markdownlint.sh
python scripts/check_feature_announcement.py
python scripts/check_changelog_style.py
```

## 6. リスク・運用注意

- **現ワークツリーは detached HEAD（`main`）**。実装は `develop-0.4.0` がチェックアウトされている主ワークツリーで行うか、`origin/develop-0.4.0` から作業ブランチを切る。長時間ゲート中の branch flip は結果を無効化するため、ゲート実行中の worktree でブランチを切り替えない。
- **L6 の精度は弱い**（既定窓 ±10 秒で rho 0.231 / precision@10 0.70）。“自動で良い場面を選ぶ” と約束せず、**スコアは並び替えの材料**として提示する文言にする。信号追加は #1162（0.5.0）。
- **mutation gate の穴（#1204）**はユーザー影響ゼロだが、テスト品質の担保に関わる。リリース前に直せない場合は「ゲートなしで certify した」ことがログに残る状態だけは確保する。
- **Dependabot 6 件は `main` 向け**。リリース PR とは別に、security 再チェックのタイミングで処理する。
- **#1122 の取りこぼし**は修正しない判断（D5）。G4 の recall 0.963 でゲートは通るが、実利用で「この場面のクリップが出ない」と言われたときの第一容疑者として記録しておく。

## 7. レビュー後修正（2026-12-14）

PR #1229 を別セッションでユーザー目線評価した結果（評価証跡: `E:\tmp\ae-eval\report\details.md`）を事実確認し、**本 PR で直すもの / 別 issue に切り出すもの**を分けた。ここには「なぜ作り込んだか」と再発防止を残す。

### 本 PR で修正したもの

| # | 問題 | 作り込んだ要因 | 修正 | 再発防止 |
| --- | --- | --- | --- | --- |
| 1-1 | `clips --rank --top N` がクリップ本数で数え、同じ見せ場が 2 本で上位を食う | **スコア単位（ハイライト）と切り抜き単位（gap 束ね）の不一致**。L6 は ±10 秒窓で束ねるのに、切り抜きは gap=5 秒で別に束ねていた。T1.9 は手動 E2E だけで、CLI/GUI の順序一致を自動テストしていなかった | `plan_clips` の束ね判定を `max(gap, pre+post)` にし、margin 込みで重なる区間を分割しない。GUI の鏡 (`clipWindow.ts`) も同じ規則にそろえた | `test_margin_overlap_merges_even_with_a_small_gap` / `test_clip_windows_never_overlap` / `test_clips_top_counts_distinct_scenes` / GUI の `merges events whose margined windows overlap` を追加 |
| 1-2 | GUI に「上位 N 件をまとめて切り抜く」が無い | W1-4 で一覧の絞り込みだけを実装し、「切り抜く」は行単位のまま。T1.8 の手順と計画の受け入れ条件を UI で確認していなかった | `[⬦ 上位 N 件を切り抜く]` を追加し、Rust `start_clips` に `rank` / `top` を追加。CLI の `--rank --top` を直接呼ぶので GUI/CLI が同じ場面を選ぶ | `cuts the top N scenes in one run` / `keeps the bulk-cut button disabled until N is valid`、Rust argv の契約は既存の argv テストで担保 |
| 1-3 | クリップ範囲を一度開くと、その試合の境界エディタを開けない | `clipRange` が **画面をまたぐ共有状態**なのに、境界エディタを開く経路で消していなかった。複数画面をまたぐ状態の遷移テストが無かった | `openPreviewFor` で `clipRange` を落とし、ClipRangeView の戻る操作と ExportScreen の [◀ プレビュー] でも落とす。clip 範囲を開く側は `openPreviewFor` の後に載せる | `openPreviewFor clears a stale clipRange` / `returns to the clips list without saving` の clipRange 断言 |
| 1-4a | 書き込み不可の出力先で export / clips が事実上止まる | `mkstemp` の Windows 実装が `PermissionError` を名前衝突として再試行することを確認せずに採用した。**エラー経路のテストがなかった** | `os.open(O_CREAT\|O_EXCL)` を 1 回だけ試し、`PermissionError` を即 `ExportError` にする | `test_temp_creation_permission_error_fails_fast`（再試行回数 1 を断言） |
| 1-4b | 中断で `.<名前>.<乱数>.part.mp4` が残り続ける | 中断はプロセス kill で Python の cleanup が走らない前提を、CHANGELOG / 次回実行の掃除で吸収していなかった | 同じ最終名の残骸を次回の開始時に削除する。CHANGELOG に残骸の扱いを明記 | `test_stale_partial_for_the_same_output_is_removed` |
| 1-4c | `--name-pattern` にサブフォルダを入れると traceback（`--json` も出ない） | 一時ファイル作成の `OSError` を `ExportError` に包んでいなかった。pool は `ExportError` しか拾わない | 親ディレクトリを作成し、作成失敗は `ExportError` にする | `test_name_pattern_subfolder_is_created` |
| 1-4d | 置き換え先が他アプリで開かれていると、エンコード後に `os.replace` で失敗する | 直接書き込みから「一時ファイル → replace」に変えた際、**replace の事前検証**を入れていなかった | エンコード前に既存の最終名を書き込みオープンして確かめる | `test_locked_output_fails_before_ffmpeg` |
| 1-5 | minimap の「開始できません」案内が解消後も残る | 通知の**ライフサイクル**（出す条件だけ実装し、消す条件を実装しなかった） | 入力変更と開始時に notice を消す | `explains why 切抜き開始 is disabled on click` に解消後の断言を追加 |
| 2-3 | クリップ失敗の理由が完了後に消える | store が「最新 1 件の progress」しか持たず、per-clip の失敗を蓄積していなかった | store に `failures` を追加し、完了/エラー時に一覧表示 | `lists per-clip failure reasons after the run` |
| 2-9 | スコア順が試合の中だけ | 一覧が試合見出しでグループ化されたまま | スコア順ではグループを「その試合の最高スコア」で降順に並べる | `orders match groups by their best score, highest first` |
| docs / 表示 | README / quickstart / 同梱 README に `--rank --top` と戦意値の前提が無い。copy なのに `(h264_nvenc)` と表示。CHANGELOG の #1132 重複と #1224/#1200 欠落 | 受け入れ条件に **ユーザー向け docs と表示文言** を入れていなかった。docs の期待値（`(copy)`）と実装を突き合わせるテストが無かった | README / quickstart / 同梱 README を更新。copy 時は `(copy)` を表示。CHANGELOG を整理 | `test_clips_copy_reports_copy_not_the_encoder` |
| Codex 再レビュー P1 | 残骸掃除が `.foo.backup.part.mp4` のような無関係ファイルまで消しうる | 1-4b の掃除を `<stem>*.part*` の広い glob で書き、**「自分の命名規則」に限定する制約を後から気付けなかった**。別プロセスが実行中の temp を消す危険も未考慮 | 命名規則を `.<stem>.<12 hex>.part<suffix>` に限定し、`_STALE_PARTIAL_MIN_AGE_SECONDS` (3600s) より古いものだけ削除 | `test_stale_partial_for_the_same_output_is_removed` に「無関係ファイル / 直前の temp は残す」断言を追加 |
| Codex 再レビュー P2 | GUI の上位 N 件が raw highlights を数え、一括 export の束ね後クリップとずれる | 1-2 の GUI 上位 N を既存 `positionsForTopHighlights` の再利用で実装した。**1-1 で束ね規則を直したが、`--rank --top` の「単位」を GUI 側の選択に伝播させていなかった**。GUI と CLI の選択一致を突き合わせるテストが無かった | `positionsForTopClips()` を新設し、`planClipWindowsDetailed` の束ね後クリップを最高スコア降順で選ぶ | `counts merged clips, not raw highlights` / `cuts the top N scenes in one run` |
| gui-rust ビルド失敗 | `gui-rust` job の `cargo test --lib --no-default-features` が落ちた（`StartClipsRequest` の `rank`/`top` 未指定） | 1-2 で struct にフィールドを追加した際、`#[cfg(test)]` の fixture 2 箇所を更新せず、検証を **`cargo check` だけで済ませた**。`cargo check` は `cfg(test)` をコンパイルしないため CI の `cargo test --lib` だけが落ちる。さらに PR 本文は「argv の契約は既存テストで担保」と、**存在しないテストを前提に書いていた** | fixture を更新し、`--rank` / `--top` / `--top` が `--rank` を含意 / `rank: false` 単独では出さない の 3 テストを追加。以後 `gui/src-tauri/**` 変更時は `cargo test --lib --no-default-features` を回す | `argv_emits_rank_and_top` / `argv_top_implies_rank` / `argv_rank_false_alone_omits_rank` |
| Codex 再々レビュー（f754033c に対し）P2 | GUI 上位 N が **同じ区間の明示クリップを 1 本にまとめ**、CLI の別クリップ書き出しと件数がずれる | `positionsForTopClips` のグループ鍵を **window 範囲**にしたため、`plan_clips` が別クリップにする明示区間（`clip_start`/`clip_end`）まで同じ区間なら畳んでいた。**CLI のグループ規則（明示区間は束ねない）を鍵に反映していなかった**（P2 修正時に束ね規則だけを見て、明示区間の例外を見落とした） | 明示区間は `explicit:<pos>` で別グループにし、タイブレークを `rank_clips`（score↓ → match → start → end → 発生順）にそろえた | `keeps identical explicit clips separate (#1229 codex P2)` |

### 第 2 回レビュー（2026-12-14, ae-eval2）と判断

別セッションの再評価（`E:\tmp\ae-eval2\report\summary.md`、70 件 → 重複統合で R1–R7）を事実確認した。**収束しなかった原因と再発防止は §開発ワークフロー §レビュー収束の定義 に記録し、AGENTS.md + `review-pr` / `iterate-review` skill に収束ゲートを新設**（`8f8817c7`）。

| ID | 判定 | 対応 |
| --- | --- | --- |
| R1 1-4d の事前検査が効かない（`O_WRONLY` では `FILE_SHARE_DELETE` 無しを検出できない） | 効いていない | **修正済み**（`546b678e`）: Windows は `CreateFileW(DELETE)`。回帰テストは別プロセスの実 `open(rb)` で保持（代理物ではない） |
| R2 中断の残骸が消えない / 名前変更で永久に残る / CHANGELOG 未記載 | 一部 | **最低限修正済み**（`500f84ee`）: 残骸掃除を出力フォルダ全体の命名規則一致（12 hex・1 時間超）に拡大（別名で再実行しても掃除）。CHANGELOG と中断表示に「.part は削除可」を明記。**即時削除（中断時に Rust が消す）は未実装** → 別 issue |
| 2-2 保存先と［フォルダを開く］ | — | **修正済み**（`500f84ee`）: 完了後に保存先を表示し [フォルダを開く] を追加（`open_folder_in_explorer`） |
| R3 短い前後秒数・手動範囲・`--window` で上位 N が重複 | 一部 | **修正済み**（`dc5a6bdc` / `7f878ac4`）。`plan_highlight_clips` で 1 ハイライト = 1 クリップ。GUI は `positionsForTopHighlights` を再利用（旧 P2 の「束ね後クリップ」選択は D-A(a) で置換）。再現テスト: `test_rank_groups_a_highlight_even_with_short_margins` / `test_rank_top_counts_distinct_scenes` |
| R4 束ね規則の変更が未説明（`--gap` が既定で無効化） | 一部 | **修正済み**（`dc5a6bdc`）。既定 gap 0 + 束ね幅 `max(gap, pre + post)` を docs / `--help` / CHANGELOG に同期 |
| R5 一括ボタンの説明文・番号がファイルと不整合 | 一部 | **修正済み**（`4d773fd8` + 後続）。上位 N 表示は **1 行 = 1 クリップ**（同一ハイライトの 2 件目以降を畳む）。バッジは書き出し順（ファイル番号）、説明文を「1 ハイライト = 1 クリップ」に修正。テスト: `shows one row per clip in the top N view` |
| R6 束ね拡大で exit5 頻発 / KO-ASSIST 初期区間が食い違う | 一部 | **修正済み**（`4d773fd8`）。共有クリップの 2 行目以降は [切り抜く] を無効化し理由を表示。Indicators の初期区間を `planClipWindows` に一致。exit5 の「既存出力」は `io.already_exists` + 日本語 hint に写す（2-4 前倒し） |
| R7 docs / 記録の食い違い（CHANGELOG/README/tauri-commands/system-architecture/plan §7/boundary audit/未振り分け ID） | — | 未着手。まとめて同期 + 未振り分け ID を本表へ |
| P3（操作・表示・境界ケース） | 磨き込み | 未着手。ID 単位で 0.4.0 / 別 issue に振り分け |

未振り分けだった ID（R7）: 2-2 / 2-10 残 / gui-clips#4 / compat-scale#8,#9 を本表に含め、D-D(a) に従い 2-2 と 2-4 を 0.4.0 に前倒し、残りは別 issue 起票。

メモ（memory 相当）: Windows で置き換え先が使用中かは `O_WRONLY` で開いても検出できない（`FILE_SHARE_DELETE` の有無が条件）。

### 別 issue に切り出すもの（本 PR のスコープ外）

評価の §2-1 / 2-4 / 2-5 / 2-6 / 2-7 / 2-8 と §3 は、いずれも既存画面・既存 CLI の設計変更を含むため、本 PR では直さない。事実確認済みのものは証跡付きで起票する（起票は Idios 承認後）。

- 2-1 / 2-4: 検知完了画面の KO/ASSIST 結果表示とエラー文言の日本語化（`gui/src-tauri/src/lib.rs` の exit code マッピング）
- 2-5: 画面をまたぐプロセス kill の分離（#953 と統合）
- 2-6: KO/ASSIST の探索領域を GUI から自動でやり直す
- 2-7: KO/ASSIST 走査の GPU 利用（`detect` / `split` の `use_gpu` 引き渡し）
- 2-8: AV1 / HEVC 録画の copy 既定の是非（#1228 のプリセットと併せて判断）
- §3: 設定保持・キーボード・用語・イベント所属更新などの磨き込み

---

## 8. 参照

- [`docs/superpowers/plans/2026-09-04-v040-roadmap.md`](2026-09-04-v040-roadmap.md)
- [`docs/superpowers/specs/2026-09-10-l4l6-highlight-signal-model-design.md`](../specs/2026-09-10-l4l6-highlight-signal-model-design.md)
- [`docs/superpowers/specs/2026-11-25-l6-streak-scoring-design.md`](../specs/2026-11-25-l6-streak-scoring-design.md)
- [`docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md`](../specs/2026-11-16-l4-event-output-format-design.md)
- [`docs/release-process.md`](../../release-process.md)
- [`docs/testing-guide.md`](../../testing-guide.md)

---

> **Claude fallback notice**: 本計画は Claude usage limit のため DeepSeek V4 Flash で作成しました。Claude 復旧後の再レビューを推奨します。
