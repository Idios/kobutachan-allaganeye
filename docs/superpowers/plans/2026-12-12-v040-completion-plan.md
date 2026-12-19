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

### 判断の定義（D-A(a)〜D-D(a)、ae-eval3 で追加）

旧レコードの参照名が消えないよう、判断点の内容をここに固定する。

| 記号 | 判断 | 内容 |
| --- | --- | --- |
| D-A(a) | `--rank` の計画 | `--rank` はハイライト単位で計画する（通常束ねを使わず 1 ハイライト = 1 クリップ） |
| D-B(a) | 束ね幅の既定 | `--gap` 既定 0、束ね幅は `max(gap, pre + post)` |
| D-C(a) | 上位 N の表示 | 上位 N 表示は 1 行 = 1 クリップ |
| D-D(a) | 0.4.0 前倒し | 2-2（保存先・フォルダを開く）と 2-4（exit 5 の日本語化）を本 PR に前倒し |

### 本 PR で修正したもの

| # | 問題 | 作り込んだ要因 | 修正 | 再発防止 |
| --- | --- | --- | --- | --- |
| 1-1 | `clips --rank --top N` がクリップ本数で数え、同じ見せ場が 2 本で上位を食う | **スコア単位（ハイライト）と切り抜き単位（gap 束ね）の不一致**。L6 は ±10 秒窓で束ねるのに、切り抜きは gap=5 秒で別に束ねていた。T1.9 は手動 E2E だけで、CLI/GUI の順序一致を自動テストしていなかった | `plan_clips` の束ね判定を `max(gap, pre+post)` にし、margin 込みで重なる区間を分割しない。GUI の鏡 (`clipWindow.ts`) も同じ規則にそろえた | `test_margin_overlap_merges_even_with_a_small_gap` / `test_clip_windows_never_overlap` / `test_clips_top_counts_distinct_scenes` / GUI の `merges events whose margined windows overlap` を追加 |
| 1-2 | GUI に「上位 N 件をまとめて切り抜く」が無い | W1-4 で一覧の絞り込みだけを実装し、「切り抜く」は行単位のまま。T1.8 の手順と計画の受け入れ条件を UI で確認していなかった | `[⬦ 上位 N 件を切り抜く]` を追加し、Rust `start_clips` に `rank` / `top` を追加。CLI の `--rank --top` を直接呼ぶので GUI/CLI が同じ場面を選ぶ | `cuts the top N scenes in one run` / `keeps the bulk-cut button disabled until N is valid`、Rust は `argv_emits_rank_and_top` / `argv_top_implies_rank` / `argv_rank_false_alone_omits_rank` を追加 |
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
| Codex 再レビュー P2 | GUI の上位 N 件が raw highlights を数え、一括 export の束ね後クリップとずれる | 1-2 の GUI 上位 N を既存 `positionsForTopHighlights` の再利用で実装した。**1-1 で束ね規則を直したが、`--rank --top` の「単位」を GUI 側の選択に伝播させていなかった**。GUI と CLI の選択一致を突き合わせるテストが無かった | ae-eval3 M2/M3 で `planRankedHighlightClips()`（CLI `plan_highlight_clips` + `rank_clips` の鏡）へ置き換え、1 行 = 1 ハイライト単位クリップに統一した | `test_highlight_clip_parity_fixture_matches_gui_mirror`（CLI）/ `matches the CLI plan for case`（GUI、共有フィクスチャ）/ `shows the highlight-unit window and rank and keeps every top N row cuttable` |
| gui-rust ビルド失敗 | `gui-rust` job の `cargo test --lib --no-default-features` が落ちた（`StartClipsRequest` の `rank`/`top` 未指定） | 1-2 で struct にフィールドを追加した際、`#[cfg(test)]` の fixture 2 箇所を更新せず、検証を **`cargo check` だけで済ませた**。`cargo check` は `cfg(test)` をコンパイルしないため CI の `cargo test --lib` だけが落ちる。さらに PR 本文は「argv の契約は既存テストで担保」と、**存在しないテストを前提に書いていた** | fixture を更新し、`--rank` / `--top` / `--top` が `--rank` を含意 / `rank: false` 単独では出さない の 3 テストを追加。以後 `gui/src-tauri/**` 変更時は `cargo test --lib --no-default-features` を回す | `argv_emits_rank_and_top` / `argv_top_implies_rank` / `argv_rank_false_alone_omits_rank` |
| Codex 再々レビュー（f754033c に対し）P2 | GUI 上位 N が **同じ区間の明示クリップを 1 本にまとめ**、CLI の別クリップ書き出しと件数がずれる | （当時の GUI 上位 N のグループ鍵を window 範囲にしたため）`plan_clips` が別クリップにする明示区間（`clip_start`/`clip_end`）まで同じ区間なら畳んでいた。**CLI のグループ規則（明示区間は束ねない）を鍵に反映していなかった**（P2 修正時に束ね規則だけを見て、明示区間の例外を見落とした） | 明示区間を別グループにし、タイブレークを `rank_clips`（score↓ → match → start → end → 発生順）にそろえた。その後 ae-eval3 M1 で通常表示は `planClipWindowsDetailed().groups`、上位 N 表示は `planRankedHighlightClips()` のハイライト単位に一本化した | `does not treat two explicit clips with the same range as shared` / `orders tied clips by match, start, end, then input order`（GUI）/ `test_rank_uses_manual_range_for_the_whole_highlight`（CLI） |

### 第 2 回レビュー（2026-12-14, ae-eval2）と判断

別セッションの再評価（`E:\tmp\ae-eval2\report\summary.md`、70 件 → 重複統合で R1–R7）を事実確認した。**収束しなかった原因と再発防止は §開発ワークフロー §レビュー収束の定義 に記録し、AGENTS.md + `review-pr` / `iterate-review` skill に収束ゲートを新設**（`8f8817c7`）。

| ID | 判定 | 対応 |
| --- | --- | --- |
| R1 1-4d の事前検査が効かない（`O_WRONLY` では `FILE_SHARE_DELETE` 無しを検出できない） | 一部（回帰あり） | **修正済み**: Windows は `CreateFileW(DELETE)`。ae-eval3 で見つかった読み取り専用ファイルの回帰は `stat.S_IWRITE` の事前検査を追加して修正。回帰テストは別プロセスの実 `open(rb)` で保持し、`python-windows-path-sandbox` の CI 対象に追加。旧実装ハング防止のため mock を即失敗にした |
| R2 中断の残骸が消えない / 名前変更で永久に残る / CHANGELOG 未記載 | 一部 | **修正済み**: 一時ファイル名を `.allaganeye-part.<stem>.<12 hex>.part<suffix>` にし、その接頭辞を持つ古いファイルだけ掃除（利用者ファイルを消さない）。CHANGELOG / cli-spec / 中断ノート（clips / export / minimap）を同期。**即時削除（中断時に Rust が消す）は未実装** → #1230 |
| 2-2 保存先と［フォルダを開く］ | — | **修正済み**: 完了後に保存先（`\` 区切り）を表示し [フォルダを開く] を追加。Rust `explorer_path` が `/` を `\` に正規化し、失敗時は画面に表示する |
| R3 短い前後秒数・手動範囲・`--window` で上位 N が重複 | 一部 | **修正済み**: `plan_highlight_clips` で 1 ハイライト = 1 クリップ。手動範囲はそのハイライトのクリップを置き換え（判断点 1 (a)）、同じ試合で重なるクリップは中点で分割（判断点 3 (b)）。GUI は `planRankedHighlightClips` の鏡。再現テスト: `test_rank_groups_a_highlight_even_with_short_margins` / `test_rank_top_with_manual_range_counts_distinct_scenes` / `test_rank_splits_overlapping_clips_at_the_midpoint` / 共有フィクスチャ parity |
| R4 束ね規則の変更が未説明（`--gap` が既定で無効化） | 一部 | **修正済み**: 既定 gap 0 + 束ね幅 `max(gap, pre + post)` を docs / `--help` / CHANGELOG に同期。`--rank` は `--gap` を使わないこと、計画そのものが変わることを cli-spec / output-spec / help に明記 |
| R5 一括ボタンの説明文・番号がファイルと不整合 | 一部 | **修正済み**: 上位 N 表示は **1 行 = 1 ハイライト単位クリップ**。範囲・バッジ番号は CLI と同じ計画から取り、行の [切り抜く] は `--rank --event-index` で一括と同じクリップを同じ番号で書く。テスト: `shows the highlight-unit window and rank and keeps every top N row cuttable` / `cuts the highlight-unit clip from a top N row` |
| R6 束ね拡大で exit5 頻発 / KO-ASSIST 初期区間が食い違う | 一部 | **修正済み**: 通常表示の共有は「画面に出ている候補」から代表を選び、計画のグループで判定（未知 signal の非表示行が代表にならない / 同じ手動範囲は別クリップ）。上位 N 表示は 1 行 = 1 クリップで共有しない。exit5 の既存出力は `io.already_exists` + 日本語 hint に写し、GUI は code または CLI 文言で判定（OS の `already exists.` を拾わない） |
| R7 docs / 記録の食い違い（CHANGELOG/README/tauri-commands/system-architecture/plan §7/boundary audit/未振り分け ID） | — | **修正済み**: CHANGELOG / README / docs/cli-spec / output-spec / quickstart / ui-architecture / ui-interaction-spec / tauri-commands / plan §7 を同期。destructive write boundary audit の 5（新一時ファイル接頭辞）を PR 本文に記載 |
| P3（操作・表示・境界ケース） | 磨き込み | 下の ae-eval3 表で ID 単位に fixed / deferred を振り分け。主な修正: 実行中のボタン無効化と要求スナップショット、上位 N 入力の厳密化と上限、フォルダを開く失敗表示、中断ノートのバッククォート、バッジ title、copy の `encoder_used`、minimap 通知のクリア、`plan_highlight_clips` 異常系テスト、docs の順序 |

未振り分けだった ID（R7）: 2-2 / 2-10 残 / gui-clips#4 / compat-scale#8,#9 を本表に含め、D-D(a) に従い 2-2 と 2-4 を 0.4.0 に前倒しした。

### 第 3 回レビュー（2026-12-14, ae-eval3）と対応

再検証（`E:\tmp\ae-eval3\report\summary.md`）の major M1–M4 と回帰・minor・P3 を事実確認し、判断点 1 (a) / 2 (a) / 3 (b) / 4 (a) で修正した。**作り込み要因**: G-D の鏡 `clipWindow.ts` を CLI の `plan_highlight_clips` ではなく `plan_clips` のままにしていたこと（M2/M3）、手動範囲の扱いを rank 計画に反映していなかったこと（M1）、`os.replace` の事前検査を `O_WRONLY` のまま残したこと（R1 回帰）、explorer へ渡すパス区切りを実測しなかったこと（M4）、指示のない ID を表に残したこと（R7）。再発防止は §変更時の差分検証（層間一致の共有フィクスチャ / OS 境界の実挙動 / ID トリアージ）と `review-pr` / `iterate-review` の収束ゲート。

| ID | 対応 | 根拠 / テスト |
| --- | --- | --- |
| M1 手動範囲の rank 分割 | fixed | 判断点 1 (a): 手動範囲でハイライトのクリップを置換（`test_rank_uses_manual_range_for_the_whole_highlight`） |
| M2 上位 N の表示範囲と一括の不一致 | fixed | 判断点 2 (a): GUI に `planRankedHighlightClips` の鏡、共有フィクスチャ parity、行の [切り抜く] は `--rank --event-index` |
| M3 上位 N で画面外の先頭行を理由に無効化 | fixed | 判断点 2 (a): 上位 N は 1 行 = 1 クリップ。`shows the highlight-unit window and rank and keeps every top N row cuttable` |
| M4 ［フォルダを開く］がドキュメントを開く | fixed | Rust `explorer_path` + `explorer_path_converts_forward_slashes`、表示は `\` 区切り、失敗表示 |
| R1 読み取り専用の回帰 / CI 未実行 / ハング | fixed | `test_readonly_output_fails_before_ffmpeg`、`python-windows-path-sandbox` に対象追加、mock は即失敗 |
| R2 残骸削除の述語 / 案内範囲 / 即時削除 | 述語・案内 fixed、即時削除 deferred (#1230) | `.allaganeye-part.` 接頭辞 + `test_stale_partial_for_a_renamed_output_is_removed` / `user_file` 断言、export / minimap の中断ノート、CHANGELOG・cli-spec |
| R3 rank クリップの重なり / `--gap` 不使用 / help | fixed | 判断点 3 (b) 中点分割、`--help`・docs・CHANGELOG 同期、`test_rank_splits_overlapping_clips_at_the_midpoint` |
| R4 旧規則の記述残存 | fixed | quickstart / ui-architecture / ui-interaction-spec / コメント・テスト名を同期 |
| R5/R6 クリップにならないハイライト・未知 signal・同手動範囲 | fixed | GUI は CLI と同じレコード判定。未知 signal はトップ表示にも出し、共有代表は可視候補から選ぶ |
| R7 docs / plan §7 | fixed | 本節更新 + 各 docs 同期 |
| 2-4 OS の already exists 誤判定 / 写像 | fixed | Rust は CLI 文言 `clip output(s) already exist` のみ、GUI は code または同文言。`exit_5_os_file_exists_message_is_not_io_already_exists` |
| P3 実行中の一括・行ボタン / 再実行要求のすり替わり | fixed | 実行中は disabled + 要求スナップショットで再実行 |
| P3 上位 N 入力の指数・16 進・上限 | fixed | `TOP_COUNT_RE` + ハイライト数上限。`rejects exponent / hex / too-large top N` |
| P3 フォルダを開く失敗の無表示 / バッジ title / 中断ノート | fixed | `clips-open-folder-error`、通常表示はハイライト順位 title、 `.part.mp4` 文言整理 |
| P3 minimap の通知残り | fixed | 選択変更で `detectNotice` をクリア |
| P3 `--top` 未達の案内 / rank の merged 文言 | fixed | CLI が note を出し、文言を「share a clip with other events」に統一 |
| P3 異常系テスト / docs の順序 | fixed | `plan_highlight_clips` 異常系 4 テスト、ui-interaction-spec の手順順序を修正 |
| P3 copy の `encoder_used` / 書き出し画面のエラー 120 文字切り | fixed | ffmpeg_runner が copy で `"copy"` を返す、ExportScreen は全文を title 付きで表示 |
| P3 即時削除 / 一括後の別名重複 / 失敗一覧の英語理由 | deferred (#1230) | 別 issue へ起票済み |
| 2-10 残 / gui-clips#4 の残り / compat-scale#8,#9 | deferred (#1230) | 別 issue へ起票済み |

メモ（memory 相当）: Windows で置き換え先が使用中かは `O_WRONLY` で開いても検出できない（`FILE_SHARE_DELETE` の有無が条件）。`explorer.exe` に `/` 区切りパスを渡すと「ドキュメント」が開く（エラーにならない）。

### 第 4 回レビュー（2026-12-15, Codex adversarial-review）と対応

ae-eval3 対応後の差分に対する Codex レビューで P2 が 8 件出た。**作り込み要因**は、共有フィクスチャで「代表的な条件」は突き合わせたが **分割の適用順（入れ子の手動範囲）・0.01 秒境界の丸め（Python の偶数丸めとの差）・前後マージン非対称時のイベント保持・画面遷移や metadata 切替をまたぐ状態・一括ボタン経由の入力検証・長いファイル名**という境界条件を実測していなかったこと。差分が 26 ファイル・+765/−338 行と大きくなり、`codex review --base develop-0.4.0` を再実行して初めて見つかった。

| ID | 問題 | 修正 | テスト |
| --- | --- | --- | --- |
| P2-1 入れ子の手動範囲で中点分割が順序依存 | 左から順に分割すると、入れ子のクリップが親クリップと重なったまま残る | 重なり分割を右から左へ適用（`allaganeye/export/clips.py` / `gui/src/utils/clipWindow.ts`） | `test_rank_splits_nested_manual_ranges_without_inverting_order` / `splits nested manual ranges without inverting order (Codex review)` |
| P2-2 プレビュー往復で上位 N の選択状態が消える | `clipSortMode` / `clipTopText` が画面ローカル state だった | `appStateStore` に永続化 | `preserves top N and sort mode across a preview round trip` / `starts with score order and an empty top-N input before any reset()` |
| P2-3 一括の [切り抜く] が入力検証を飛ばす | ae-eval4 N24 で見直し: ボタンは `formError` / 実行中で無効なので `cutOne` / `cutTop` の検証は到達不能だった | 到達不能な防御検証を削除し、accepted mutant も削除 | 到達不能コードが残らないことを mutation で確認 |
| P2-4 一時ファイル名が長い出力名で NTFS の 255 文字上限を超える | `_partial_output_path` が stem をそのまま埋め込んでいた | temp stem を先頭 64 文字に切る（短い名前は不変） | `test_partial_name_fits_ntfs_component_limit_for_long_stem` |
| P2-5 0.01 秒まで丸めた重なりの分割が CLI と GUI で食い違う | 中点が端点に潰れる 0.01 秒の重なりで CLI は分割を諦め（重なりが残る）、GUI は無条件に中点を適用していた（0 幅クリップ）。整数センチ秒で境界を決めておらず、端の丸めを突き合わせていなかった | 整数センチ秒で中点と隣接境界を探す同じ規則を CLI / GUI に実装。正幅の 2 本に分けられない 0.01 秒の重なりは 1 本にまとめ、右隣と重なりを再確認する。docs / CHANGELOG / help を同期 | `test_rank_merges_identical_centisecond_manual_ranges` / `test_rank_splits_centisecond_overlap_at_valid_centisecond_boundary` / `test_rank_splits_same_start_centisecond_overlap_with_ceil` / `test_rank_resolves_overlap_after_merging_identical_ranges` と GUI 側の同名 4 テスト |
| P2-6 非対称な前後マージンで重なると、分割がクリップ自身のイベントを切り落とす | 分割境界をクリップ全体（イベント + マージン）の中点だけで決めており、イベント区間（コア）を保つ制約を入れていなかった | 各クリップのコア区間（自動はイベント区間、手動は指定範囲）を保持し、境界をコアを失わない範囲 [max(overlap_start, a.start+0.01, a.coreEnd), min(overlap_end, b.end-0.01, b.coreStart)] に収める。制約を満たせない（コアが重なる / 入れ子の手動範囲）ときは中点フォールバック。CLI / GUI を同じ規則にし、共有フィクスチャの期待値と docs / CHANGELOG / help を同期 | `test_rank_split_preserves_events_when_margins_overlap` / `test_rank_split_keeps_positive_width_at_overlap_boundaries` / GUI 側の同名テスト / 共有フィクスチャ parity |
| P2-7 スコア情報の無い metadata に切り替えても上位 N が有効なまま | `clipTopText` を store に永続化した際、入力欄は `hasHighlights` で隠すが `topCount` は無条件に計算していた。CLI は `--rank` で highlights を再計算するため、GUI の表示（個別イベント）と書き出し（ハイライト単位）が食い違う | `maxTop` を 0 にし、`topCount` を無効化。`topError` も `hasHighlights` で gate | `ignores a stored top N when the metadata has no highlights (Codex review)` |
| P2-8 Python `round(..., 2)` と JS `toFixed(2)` の丸め差 | `100.125` は Python で 100.12、JS では 100.13。0 マージンで 0.001 秒幅の区間が GUI では 0 幅になり消えるが CLI は残す | `round2` を IEEE 754 の仮数 / 指数を BigInt で分解し、厳密な二進値に十進 2 桁の偶数丸めを実装（Python と同じ）。共有フィクスチャ `clip_rounding_parity.json` を追加 | `matches Python round(2) on rounding ties (Codex review)` / `test_rounding_parity_fixture_matches_gui_mirror` / `round2 (Python round(..., 2) parity)` |

修正後の最終差分にも `codex review --base develop-0.4.0` を再実行し、残指摘 0 を確認した（2026-12-15、P2-1〜P2-8 修正後）。

### 第 5 回レビュー（2026-12-15, ae-eval4）と対応

再検証（`E:\tmp\ae-eval4\report\summary.md`）の N1–N11 と P3 を事実確認し、判断点 1 (a) / 2 (a) / 3 (a) / 4 (a) で修正した。**作り込み要因**:

- N1: 「重なりを中点で分ける」規則を、包含・守る区間の重なりに適用できるか検証していなかった（前回の判断 3 (b) の副作用）。
- N4: `--top` の選抜と重なり分割の順序を決めていなかった（書き出さないクリップが上位クリップを削る）。
- N5: 手動範囲を包絡にしたとき、外れたイベントを利用者に伝える経路がなかった。
- N7/N8: 一時ファイル接頭辞でパスが長くなり、長いパスの扱いを実測せずに接頭辞を足した。
- N9: explorer.exe の引数は「`/` → `\`」だけで足りると考え、カンマ区切り・引用符を実測しなかった。
- N3/N11: skill 改修の EPT 記録と、収束ゲートの要求/pin の網羅（review-pr / AGENTS.md）を確認していなかった。

再発防止は §変更時の差分検証（層間一致・旧 vs 新・OS 境界・最終 Codex レビュー・ID 単位トリアージ）と、`review-pr` / `iterate-review` の収束ゲート要求（R-P1 / R-I11）の pin 強化。

| ID | 対応 | 根拠 / テスト |
| --- | --- | --- |
| N1 rank の重なり分割で内容が消える | fixed | 判断点 1 (a): 双方の守る区間を保てるときだけ中点分割、保てない組は重なったまま残す（`test_rank_keeps_nested_manual_ranges_without_losing_video` / `test_rank_keeps_identical_centisecond_manual_ranges_separate` / `planRankedHighlightClips` の同名テスト） |
| N2 無編集保存で手動範囲が縮む | fixed | 保存済み範囲でエディタを開き、変更がなければ [保存] 無効（`marks an existing manual window and keeps it as the initial value` / `ignores a non-finite endpoint instead of corrupting the range` / `falls back to the clips list when no clip range is selected` の保存ボタン断言） |
| N3 skill 改修の EPT 記録が無い | fixed | PR 本文に `### empirical prompt tuning` 節を追加（評価シナリオの実行結果を記録） |
| N4 書き出さない隣のクリップに上位が削られる | fixed | 判断点 2 (a): `--top` は分割前に上位 N 本を選抜（`test_rank_top_selects_before_splitting_overlaps` / GUI 同名テスト / `uses the highlight-unit baseline when previewing a top N row`） |
| N5 手動範囲外のイベントが無言で消える | fixed | 判断点 3 (a): 包絡外のイベントを `excluded_events` に記録し CLI note / GUI 注記で件数と時刻を表示（`test_rank_manual_range_reports_events_outside_the_envelope` / `test_clips_rank_reports_events_excluded_by_manual_range` / `notes events excluded by a manual range envelope (N5)`） |
| N6 上位 N のエディタが別イベントの手動範囲を自動扱い | fixed | 手動範囲を持つイベントを保存先にし、baseline は全 position クリア + top で計算（`opens the saved manual range with the highlight scope and edits its owning event (N2/N6)` / `explains that a top-N save replaces the highlight clip (ae-eval4 N6)`） |
| N7 書き出せるパス長の上限低下 / N8 260 文字超でエンコード後に失敗 | fixed | 判断点 4 (a): Python 側の一時ファイル作成・置換・掃除・ロック検査を `\\?\` パスに変換（`test_long_output_path_succeeds_with_extended_prefix` / `test_output_file_name_over_255_fails_before_ffmpeg`） |
| N9 カンマを含む保存先で [フォルダを開く] がドキュメントを開く | fixed | `explorer_arg` で常に二重引用符（`explorer_arg_always_quotes_comma_paths`） |
| N10 docs の食い違い（和集合・--overwrite・残骸） | fixed | cli-spec / output-spec / ui-interaction-spec / ui-architecture / README / quickstart / CHANGELOG を同期 |
| N11 手続きと記録（収束ゲート節・pin・ID 振り分け・存在しないテスト名） | fixed | review-pr に `## 0. 要求` R-P1 / Step 5.2 収束ゲート、iterate-review R-I11 を拡張。`test_skill_record_verification.py` に review-pr・固定 ID・AGENTS.md 発火点の pin を追加 |
| N12 2-4 の案内 / OS 既存エラー | fixed | CLI 文言を日本語化し、`cannot create output directory` を `io.write_failed` に写す（`exit_5_already_exists_message_is_japanese_with_count_and_example` / `exit_5_cannot_create_output_directory_maps_to_write_failed`） |
| N13 中断ノートの条件 / 保存先 | fixed | clips / export / minimap のノートに「同じフォルダ」「1 時間より古い」、clips は既定保存先を表示 |
| N14 ACL / ディレクトリを「閉じて」と案内 | fixed | `_assert_output_replaceable` でディレクトリは専用文言、WinError 32 のみ「他のアプリで閉じて」 |
| N15 完了後ファイル一覧が `/` 区切り | fixed | `output_paths` 表示を `\` に正規化（`ClipsScreen.test.tsx` の出力パス断言） |
| N16 代表行が無効行より下に出る | fixed | 代表行を表示順（`groups` の並び）で選ぶ（`representative`） |
| N17 手動範囲が試合の完全外 | fixed | 試合区間と交わらない手動範囲は無効として自動範囲に戻す（`test_rank_ignores_manual_range_outside_match` / GUI 同名テスト） |
| N18 上位 N 保存で通常表示が重複 | deferred (#1230) | 既存の通常表示の束ね規則（#1139）側の挙動。別 issue で扱う |
| N19 `--event-index 31` の文言 | fixed | 一致しなかった索引を明示する note（`test_clips_event_index_out_of_range_explains_the_index`） |
| N20 通常表示の round2 未適用 | fixed（設計監査 2026-12-15） | 既存の CLI/GUI 丸め差。通常計画パリティフィクスチャで固定し本 PR で解消（#1230 から外す） |
| N21 1 イベント複数ハイライトの重複 | fixed | 先に処理したハイライトがイベントを取得（`test_rank_deduplicates_event_shared_by_two_highlights` / GUI 同名テスト） |
| N22 GUI に sanitize_highlights の鏡が無い | fixed | GUI 計画で CLI sanitizer と同じ条件の不正ハイライトを落とす（`drops highlights rejected by the CLI sanitizer mirror (ae-eval4 N22)`） |
| N23 help の無条件文言 | fixed | `--rank` help を「双方の守る区間を保てるときだけ分割」に修正 |
| N24 到達不能検証の accept | fixed | `cutOne` / `cutTop` の到達不能検証と対応 accepted mutant を削除 |
| N25 殺せる accepted mutant | fixed | `1kctwc8wcpo` / `83b4p60fm4` を accepted から削除（旧分割コードの消滅で stale） |
| N26 ui-interaction-spec の誤り 3 点 | fixed | 「ログイン後」→「中断後」、store mutation を `appStateStore` に修正、上書き再実行の記述を `executeCut()` に修正 |
| N27 AGENTS.md の「鍵」 | fixed | 「鏡」に修正 |
| N28 `--top` note / `clips-top-empty` のテスト | fixed | `test_clips_top_reports_when_fewer_clips_than_requested` / `shows clips-top-empty when no event falls in a valid match span (N28)` |
| N29 docs に `--expected-mtime` が無い | fixed | tauri-commands / system-architecture の `start_clips` に追記 |

未振り分けだった前回 ID の整理: `runner-02` = N8、`runner-08` / `runner-09` / `docs-checks-04` / `adversarial-03` = N7、`clip-plan-08` = N5/N21、`gui-flows-10` = N16、`gui-flows-12` = N17、`docs-process-13` / `docs-process-15` / `docs-process-16` / `checks-02` = N10/N11 として fixed。

### 第 5 回の Codex 再レビュー (2026-12-15)

N1–N11 修正後の最終差分に `codex review --base origin/develop-0.4.0` を回し、以下の P2 をすべて PR 内で修正した。

| 指摘 | 修正 |
| --- | --- |
| 自動範囲と同じ値の手動上書きを保存で消せない | `canSave` に `manual && isAtBaseline` を追加し、保存で上書きを削除できる。`allows saving an unchanged override at the baseline to clear it` |
| ハイライト単位の保存/リセットが 1 イベントにしか効かない | `clipRange.scopePositions` を渡し、既存の手動範囲をまとめて付け替え/削除する。`updates every existing override in the highlight when saving` / `clears every override in the highlight when saving at the baseline` |
| highlights が全件不正なとき GUI が個別クリップを作る (CLI は events から再計算) | `recomputeHighlightsFromEvents` で CLI の scoring フォールバックを鏡にした。`recomputes highlights from events when every persisted highlight is rejected` / `matches CLI scoring fallback for grouping, weights and tie order` |
| 巨大整数 timestamp の `float()` が `OverflowError` | `scoring_events_from_metadata` で `_finite_float` により桁あふれをスキップ。`test_overflowing_timestamps_are_skipped` |

最終再レビューで具体的な回帰指摘なし (静的レビュー)。

### 第 6 回レビュー（2026-12-15, ae-eval5）と対応

再検証（`E:\tmp\ae-eval5\report\summary.md`）の M1–M3・minor・P3 を事実確認し修正した。**作り込み要因**:

- M1: N7 で書き出し側だけを `\\?\` パス対応にし、既存確認 (`clips.py` の `path.exists()`) と `mkdir` を同じ変換に通していなかった（書き込み経路の届く範囲を広げたのに、守る確認を同じ変換に通さなかった）。
- M2: 上位 N 表示の範囲エディタを保存先 1 件の手動範囲で開いていたため、保存時に他の手動範囲を縮小包絡で上書きしていた。さらに excluded 判定が explicit イベントを無条件除外し、イベント区間で判定していなかった。
- M3 / clip-plan-01: `_split_overlaps` が隣接組だけを見て、クリップどうしの包含を見ていなかった。不変条件「分割前の区間の和集合・守る区間を失わない」の格子テストが無かった。
- differential-01: GUI から分割後の再ソートを削除し、同点スコアのファイル番号が CLI と逆になった。共有フィクスチャが本番の top 選抜前後を通っていなかった。
- docs-checks-01/02/06: EPT 記録が簡略版だった。mutation の accepted key が関数改名で変わったのに旧 key を stale 削除し、新しい key を未 accept のままにした。収束ゲートの箇条を pin する test が無かった。

| ID | 対応 | 根拠 / テスト |
| --- | --- | --- |
| M1 長いパスで既存クリップを確認なしに上書き | fixed | `commands/clips.py` の既存確認と `mkdir` を `_os_path` に統一。`test_clips_refuses_to_overwrite_at_long_path` / `test_clips_existing_check_uses_extended_path_conversion` / `test_clips_creates_output_dir_through_extended_path_conversion` |
| M2 上位 N で複数手動範囲を保存すると他方の KO が消える | fixed | 判断点 1 (a): 上位 N のエディタを行の書き出し区間（包絡）で開き、保存後の `planned` を更新。excluded はイベント区間で判定し explicit も除外しない。`opens a top N row at the envelope even with two manual ranges` / `reports an explicit event that lies outside its own manual range` / `keeps the whole envelope when a highlight has two manual ranges` |
| M3 包含するクリップの尾部が消える | fixed | 判断点 2 (a): クリップどうしの包含（`b.end <= a.end`）は分けない。全組を収束まで検査。`test_rank_does_not_split_a_containing_clip` / `test_split_overlaps_preserves_union_and_cores` / GUI 格子テスト |
| clip-plan-01 隣り合わない組の重なりが残る | fixed | 分割後に並べ直し、同じ試合で重なる全組を収束するまで検査（CLI / GUI 同一規則） |
| differential-01 同点時の順位が CLI と逆 | fixed | GUI に分割後の `(match, start, end)` 安定ソートを復元。共有フィクスチャに tie_top を追加 |
| N22 の mutation survivor (score 0/1 境界) | fixed | 有効ハイライトと score 0/1 を混ぜる `keeps score 0 and score 1 alongside a valid highlight` を追加 |
| N5/N17/N19/N23/N10 の残り | fixed | excluded のイベント区間判定・signal_ids/merged_events を除外後で計算。通常モードも試合外手動範囲を自動範囲に戻す。`--event-index` の缺失理由を分類。`--rank --window` の記述を実態に合わせた |
| runner-02 / adversarial-07 / runner-05 | fixed | `_publish_output` のメッセージから `\\?\` を除く。ファイル名上限を UTF-16 単位で数える。Windows の末尾ドット/空白名を sandbox で拒否 |
| runner-04 / gui-flows-03/04/05 / N12/N13/N14 | fixed | export / minimap の出力先作成失敗を exit 5 + `--json` の error 行に写す。GUI のフォルダ作成エラーにパスを含め hint を重複させない。explorer は 260 文字超を `io.path_too_long` で拒否。中断ノートの余分な空白を除去 |
| differential-03 / differential-05 / differential-06 | fixed | フォールバックの密度係数を `(1.0 - 0.7)` に統一。表示順・maxTop も sanitize/再計算後のハイライト列を使用。`scripts/generate_clip_plan_parity.py` を追加し、フィクスチャを本番経路で再生成（包含・包含尾部・非隣接・excluded・入れ子・同点・フォールバック・不正部分集合・試合外手動範囲） |
| differential-02 (match_index 1.0) | fixed | CLI の計画側も整数値の float を int として扱う。`test_integral_float_match_index_is_treated_as_int` |
| differential-04 自動範囲が null の理由 | 文言改善 / 導線は deferred (#1230) | `自動範囲では上位 N 件に入りません（手動範囲を外すと対象から外れます）` |
| docs-checks-06 / 07 | fixed | 収束ゲート箇条の block-level pin と red 実証テストを追加。AGENTS.md / review-pr の不変条件例を更新 |
| docs-checks-08 | fixed | 改名後の exponent 2 mutant（`1cg2086i63y` / `tgtn5q19kd`）を equivalent として再 accept |
| docs-checks-09 / 10 / N9 / N10 | fixed | 同梱 README、explorer 引用符・長さ制限、ui-interaction-spec §2.4.18 / §2.8、cli-spec の長いパス・ランク規則、help/docstring、CLI 文言を同期 |
| docs-checks-01 (N3) | fixed | PR 本文に baseline / Iteration table / 両 skill の評価結果を記載（下記 PR 本文参照） |
| docs-checks-03 / 04 / 05 | fixed | PR 本文の名前・数値・収束ゲートの実測根拠を更新。N18/N20/info 4 件と残り P3 を #1230 に追記 |

未振り分けだった ae-eval4 info: `differential-04` = match_index 1.0（fixed）/ `runner-06` = 残骸掃除の残件（#1230）/ `gui-flows-07` = 一括後の別名重複（#1230 項目 2）/ `docs-checks-16` = #1230 の棚卸し詳細（#1230）。

### 第 7 回レビュー（2026-12-16, ae-eval6）と対応

ae-eval6 の X1 / X2・minor・P3 を修正した。作り込み要因は、X1 で「隣り合う組だけを守る区間順で見る」規則が包含クリップを挟む組やネストした分割順序を扱えていなかったこと、X2 で書き込み経路だけを `\\?\` パス対応に統一し、出力先チェックの `resolve()` を同じ変換に通さなかったこと。

| ID | 対応 | 根拠 / テスト |
| --- | --- | --- |
| X1 rank の重なり分割が手動範囲なしでも重なる | fixed: 守る区間 (core) の順で隣り合う組だけを、和集合 (センチ秒整数) が変わらず両方正幅のときだけ中点分割 | `test_rank_split_grid_without_manual_ranges_has_no_overlaps` / `test_rank_split_x1_reproduction_pre30_post30` / `test_split_overlaps_random_manual_ranges_keep_union_and_cores` / GUI 格子テスト / 実録画 320 計画 |
| X2 長い `-o` 内ジャンクションで元動画上書き | fixed: `paths.resolve_for_check` を共通化し、pool の resolve / stat / source 同一性を同じ変換に統一 | `test_render_and_sandbox_resolves_via_shared_path_helper` / `test_resolver_rejects_junction_escape_from_long_output_dir` / `test_os_path_uses_utf16_units_for_emoji_paths` |
| runner-04 / docs-checks-02 minimap mkdir 失敗 | fixed: exit 5 + error 行、Rust `parse_planning_error_message` / `cli_exit_error` で日本語化 | `test_minimap_command.py` / Rust `export_and_minimap_mkdir_error_is_japanese_write_failed` |
| docs-checks-01 / runner-05 長パス回帰テスト | fixed: 最終パスだけ長くする配置へ組み直し、CI Windows job に追加（CI は LongPathsEnabled=1 のため spy テストも併用） | `test_clips_refuses_to_overwrite_at_long_path` |
| N19 / N5 / clip-plan-05 / gui-flows-03/04 / adversarial-02/06/07 | fixed: 失敗理由の分類、excluded 件数、rank 分割規則の docs、保存 stale ガード、フォルダを開く hint、末尾ドット規則の GUI 鏡 | `test_clips_manual_range_outside_match_is_not_misreported_as_top` / `test_rank_clips_does_not_count_excluded_events_as_merged` / GUI テスト |
| N3 (docs-checks-08) / N10 / N11 | fixed / deferred: EPT 記録と pin 強化は実施、edge scenario 追加と docs 残は #1230 | PR 本文 EPT 節 / `test_skill_record_verification.py` |
| Codex 最終再レビュー P2 残骸掃除が命名規則に一致する入力動画を消しうる | fixed: `source` を `_partial_output_path` に渡し、入力動画と最終出力を保護 | `test_stale_partial_cleanup_preserves_source_video` / `test_stale_partial_cleanup_preserves_output_matching_pattern` |
| その他 P3 | deferred (#1230): 既存挙動・性能・制限事項 | #1230 |

### 第 8 回レビュー（2026-12-16, ae-eval7）と対応

作り込み要因: (1) `display_os_error` が `str(exc)` の repr に文字列置換をかけており、壊れたパスを出していた。(2) 書き出し・確認の両経路で同じ変換を使う方針を、パス表示・長さ判定・ファイル同一性の比較にまで広げていなかった。(3) 重なり分割の順序と包含の扱いを局所的に直しただけで、分割の順序依存と包含クリップを挟む組を同時に検証していなかった。(4) PR 本文・plan・#1230 の ID 振り分けと数値を最終状態へ同期する手順が不足していた。

| ID | 対応 | 根拠 / テスト |
| --- | --- | --- |
| gf7-01 / runner7-02 / docs-checks-01 `display_os_error` が壊れたパスを出す | fixed: `strerror` / `winerror` / `filename` から文を組み立て直し、`strip_extended_prefix` を通す | `test_display_path_helpers_strip_extended_prefix`（期待文字列全体） / `test_display_os_error_reads_real_long_path_as_extended_stripped` |
| gf7-02 / ADV-03 export・minimap の exit 5 に数値ヒント | fixed: `cli_error` があるときは stderr を連結せず、名前パターン拒否を `validation.path_invalid` + 日本語 hint に写す。minimap の `--region` は `range_invalid` を維持 | Rust `export_name_pattern_rejection_is_path_invalid_not_numeric_hint` / `minimap_region_exit_5_stays_validation_range_invalid` |
| gf7-03 / ADV-02 / runner7-03 WinError 123 を長すぎると誤案内 | fixed: `path_error_note` で 206 / errno 36 と、123 は 260 UTF-16 単位以上のときだけ too long、短い場合は invalid characters。Rust で `io.path_too_long` / `validation.path_invalid` に写す | `test_path_error_note_distinguishes_too_long_and_invalid_characters` / `test_clips_output_dir_invalid_characters_is_not_reported_as_too_long` / Rust `mkdir_path_too_long_maps_to_io_path_too_long` / `mkdir_invalid_characters_maps_to_path_invalid` |
| runner7-01 / ADV-01 UNC 別名で残骸掃除が入力動画を消す | fixed: 保護対象を `(st_dev, st_ino)` の集合にし、stat できない候補は消さない | `test_stale_partial_cleanup_preserves_source_through_unc_alias` / `test_stale_partial_cleanup_preserves_hardlink_to_source` |
| clip-plan7-01 包含された短い手動範囲を挟む自動クリップの重なり | fixed: 包含されるクリップを隣接判定から外した両隣の組も検査し、ペアの処理順を開始側から左→右にして順序依存を除去 | `test_rank_splits_around_a_contained_short_manual_range` / GUI テスト / パリティフィクスチャ `sandwich` / 実録画 `run5_inside_tiny` の重なり 87.22→0.01 秒 |
| ADV-04 同じ時刻の 0 幅イベントが分割で映像を失う | fixed: 左クリップの守る区間が 0 幅なら境界下限を 1 センチ秒ずらし、取れなければ分割しない | `test_rank_zero_width_events_at_same_time_are_not_split` / GUI テスト / パリティフィクスチャ `zero_width_equal` |
| clip-plan7-02 0 幅で書かれないイベントに `--top` を案内 | fixed: トップ無し計画でも入らない場合は `has no positive-width clip inside its match interval` を返す | `test_clips_zero_width_event_is_not_misreported_as_top` |
| differential-07 / gf7-04 ドット・空白だけの名前を GUI が警告しない | fixed: ドット・空白だけの成分を Windows 解決と同じく畳み込み、出力先自身に解決される名前を escape として警告 | `namePatternSandbox.test.ts` の 6 パターン |
| differential-09 / gf7-05 / docs-checks-04 未振り分け ID と設計監査の記述 | fixed: 第7回表に `gui-flows-01` / `differential-01` / `adversarial-04` / `differential-04` を追加し、設計監査の主張を「GUI は zod が読み込みで拒否する」に修正 | 本 plan / PR 本文 |
| docs-checks-02 等価でない mutation accept | fixed: `11mslq4axhh` (toLowerCase→toUpperCase) の accept を削除し、ß/ss・ı/i・K/k・ﬀ/FF のテストで kill | `matches CLI lowercasing for distinct Unicode letter pairs (ae-eval7 docs-checks-02)` / mutation 再計測 |
| docs-checks-03 / 05 / 06 / 07 / 08 / gf7-06 / verify-plan-01 | fixed: 分割規則の docs・help・CHANGELOG を厳密な包含と端が揃う包含に合わせて更新。PR 本文の旧数値・空行・重複名・Fable 行を修正。CI の LongPathsEnabled 制約を記録。`skipif` 復元。export の Exit Codes 表を同期。フォルダ不在の日本語化。ドットだけのパターンの拒否文を「出力フォルダ自身」に修正 | docs 同期 / Rust `validate_open_folder_request_rejects_missing_path` / `test_resolve_output_paths_keeps_dots_only_component_distinct` |
| differential-11（info、一部） | 一部 fixed / 残り deferred (#1230): パリティフィクスチャに `sandwich` / `zero_width_equal` を追加。GUI の乱数不変条件テストは #1230 | パリティフィクスチャ再生成 |
| Codex 再レビュー P2 カスタム `--name-pattern` が一時ファイル命名規則に一致 | fixed: 一時ファイルの名前空間を予約名として CLI sandbox / GUI プレビューで拒否 | `test_resolver_rejects_reserved_temp_file_name` / `namePatternSandbox.test.ts` |
| Codex 再レビュー P2 `events` sanitize で位置がずれた旧 `highlights[]` を preserve | fixed: 要素数が変わったら preserve せず再計算（reuse / `--from-metadata`） | `test_split_from_metadata_recomputes_highlights_when_events_are_filtered` / `test_detect_indicators_recomputes_highlights_when_reused_events_are_filtered` |

### base マージと最終仕上げ（2026-12-16）

- base `origin/develop-0.4.0` の進行（`64cf7e25` #1231 WSL ヘッドレス GUI E2E / `c595ee44` #1233）を `68f1beb1` で取り込み。コンフリクト解消: `gui/src-tauri/src/lib.rs`（base の Linux `xdg-open` と HEAD の `explorer_path` / `explorer_arg` / `explorer_path_too_long` を併合）、`ExportScreen.tsx` / `MinimapScreen.tsx`（`cancelNotice` と base の `isAbsoluteOutputPath`）、`docs/tauri-commands.md`、`image/screenshot-manifest.json`（再撮影で更新）。
- mutation 差分ゲート（`--since c595ee44 --fail-on-survived`）に残った 16 survived + 4 NoCoverage をトリアージ。`clipWindow.ts` の重なり分割ループ再実行と `ClipsScreen.tsx:1209` の上位 N 共有判定は回帰テストで kill（`repeats overlap splitting after a split makes a clip contained (mutation)` / `keeps every top N row cuttable even when two highlights bundle in the all-view plan`）。残り 18 件は等価 / 到達不能を理由付きで `mutator.accepted.json` に記録。差分ゲートは score 100.0%（Killed 903 / Timeout 1 / Ignored 30 / CompileError 700 / Survived 0 / NoCoverage 0）。
- base マージで `gui/package.json` / `package-lock.json` が変わったため full 計測を実施し台帳を更新（`9fbce326`）。全ソース 10012 mutants（Killed 5010 / Timeout 53 / RuntimeError 4 / Survived 878 / NoCoverage 127 / CompileError 3811 / Ignored 129、score 83.4%）と marker を更新し、`npm run test:mutation:status` は **FRESH**。full 側の Survivor は base から存在するコード・データ（`sampleMetadata` ほか）で、本ブランチ差分のゲート対象は 0。

### 設計監査（2026-12-15、追加指摘予防）

外部レビューを待たずに CLI/GUI の計画ロジック・入力境界・丸め・docs の契約を突き合わせ、以下の設計穴を本 PR 内で修正した。

| 論点 | 修正 | テスト / 根拠 |
| --- | --- | --- |
| N20: 通常表示 (`planClipWindowsDetailed`) が CLI `plan_clips` と違い未丸め・half-up 近似で判定していた | 通常表示も `round2` (Python `round(...,2)` 同等の偶数丸め) を両端に適用し、丸めた後 `end <= start` で落とす。`windowSurvives` / `MIN_WINDOW_SECONDS` を削除 | `tests/fixtures/clip_normal_plan_parity.json` (rounding / bundling / manual_mixed / invalid_inputs) を CLI/GUI 双方のテストで共有。`test_normal_plan_parity_fixture_matches_gui_mirror` / `planClipWindowsDetailed CLI normal-plan parity (N20)` / `writes a raw sub-centisecond auto window when rounding widens it (N20)` / `opens a saved manual range with CLI rounding (N20)` |
| `matches[].index` の整数値 float (`3.0`) が CLI `_match_spans` でだけ落ちていた | `_match_spans` を `_match_index` に統一し、CLI / GUI とも整数値 float を int として受理 | `test_integral_float_match_index_is_treated_as_int` / normal fixture の matches.index 3.0 |
| 欠損 `end` / 非整数 `match_index` / 空 `signal_id` の入力境界が GUI と CLI でずれていた | GUI 計画 (通常 / rank) を CLI と同じ受理規則に統一 (欠損 `end` は `timestamp` にフォールバック、非整数 match / 空 signal はスキップ) | rank parity `malformed_events` / normal parity `invalid_inputs` |
| `savedManualRange` がクランプ後の値を丸めず、壊れた matches を見ていた | CLI と同じ有効な match span の探索 (後勝ち) + `round2` クランプに統一 | `opens a saved manual range with CLI rounding (N20)` |
| `highlights[]` 空配列 / 欠損時の上位 N UI の境界が暗黙だった | docs に「未定義 / 空配列は `clips-no-scores` で非表示、1 件以上で全件不正なら CLI と同じ再計算」を明記 | `docs/ui-interaction-spec.md` §2.8.1b |
| docs の「通常表示は四捨五入しない」記述が実装方針と矛盾 | CLI/GUI とも `round2` に統一した記述へ更新。CHANGELOG に GUI 範囲表示の丸め一致を追記 | `docs/ui-interaction-spec.md` §2.8 / `CHANGELOG.md` Unreleased |

### 別 issue に切り出すもの（本 PR のスコープ外）

評価の §2-1 / 2-5 / 2-6 / 2-7 / 2-8 と §3 は、いずれも既存画面・既存 CLI の設計変更を含むため、本 PR では直さない。事実確認済みのものは証跡付きで起票する（起票は Idios 承認後）。

- 2-1: 検知完了画面の KO/ASSIST 結果表示とエラー文言の日本語化（`gui/src-tauri/src/lib.rs` の exit code マッピング。2-4 は ae-eval2 で前倒し済み）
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
