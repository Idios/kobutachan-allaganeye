# L7: スコア駆動ハイライト選択の設計

- **日付**: 2026-12-12
- **状態**: Design（実装前。Idios 承認済みの D6 を具体化）
- **対象**: v0.4.0 の #135 残スコープ（L6 スコアを CLI / GUI に配線し、`metadata.highlights[]` を書く）
- **前提**:
  - [`2026-11-25-l6-streak-scoring-design.md`](2026-11-25-l6-streak-scoring-design.md)（スコア関数と `Highlight` の型）
  - [`2026-11-16-l4-event-output-format-design.md`](2026-11-16-l4-event-output-format-design.md)（`events[]`）
  - [`2026-12-12-v040-completion-plan.md`](../plans/2026-12-12-v040-completion-plan.md)（D6）
- **関連 issue**: #135（本設計の実装）/ #1139（範囲上書き）/ #1050（範囲指定 UI、完了済み）

## 1. 決定事項

| # | 論点 | 決定 |
| --- | --- | --- |
| 1 | CLI 表面 | **`clips --rank` / `--top N` / `--window SEC`** を追加する。新コマンドは作らない |
| 2 | `highlights[]` の write-back | `events[]` を書く経路（`detect` / `split` / `indicators`）が**同じ atomic write** で書く |
| 3 | 並びと番号 | `--rank` は**クリップをスコア降順に並べ替えて 1 から振り直す**。`--rank` なしは現行どおり発生順 |
| 4 | GUI | `metadata.highlights[]` を読み、スコア順 / 発生順の切替と「上位 N 件」を提供する。**TS 側でスコアを再計算しない** |
| 5 | 失敗時 | スコアが計算できない（`events[]` が無い）ときは従来どおり exit 2。スコアが 0 件でもクリップが作れるなら exit 0 |

## 2. `highlights[]` の wire 形

`schemas/metadata.schema.json` の root に optional な `highlights` を追加する。1 件の形は L6 spec の `Highlight.to_payload()` をそのまま使う。

```json
{
  "highlights": [
    {
      "index": 1,
      "match_index": 2,
      "start": 493.4,
      "end": 518.2,
      "score": 0.812,
      "event_positions": [12, 13],
      "signal_ids": ["ko_indicator", "assist_indicator"]
    }
  ]
}
```

| フィールド | 型 | 意味 |
| --- | --- | --- |
| `index` | integer >= 1 | **スコア順**の 1 始まり番号。`events[]` の位置ではない |
| `match_index` | integer >= 1 or null | 属する試合。全イベントが試合外なら null |
| `start` / `end` | number >= 0 | イベントの活動区間（最初の発生〜最後の終了）。前後マージンは含まない |
| `score` | number 0..1 | L6 の rule-based スコア（小数 3 桁） |
| `event_positions` | integer[] (>= 1) | 元 `events[]` の **1 始まりの位置**。スコア降順の並びではない |
| `signal_ids` | string[] | 含まれる信号（出現順、重複なし） |

- `additionalProperties: true`（`events[]` と同じ前方互換方針）。読み手は未知フィールドを無視する。
- `index` の一意性・`start <= end` は schema では強制しない（`events[]` と同じ。writer とテストで担保する）。
- ルートでは optional。pre-0.4.0 の metadata.json は持たない。

## 3. write-back のタイミング

| 経路 | `events[]` | `highlights[]` |
| --- | --- | --- |
| `detect` / `split`（`--indicators`、既定 ON） | 書く | **同じ atomic write で書く** |
| `indicators --write`（既定） | 全件置換で書く | **同じ write で書く** |
| `indicators --no-write` | 書かない | 書かない |
| `split --from-metadata` | 元 metadata から sanitize して preserve | 妥当な `highlights[]` があれば preserve。無い / 壊れている場合は `events[]` から**既定窓で再計算**する |
| `--no-indicators` / 検出失敗 | 書かない | 書かない |

- 計算は `scoring_events_from_metadata(events)` → `score_events(...)` → `to_highlights(...)` の純関数チェーン。窓は既定 ±10 秒。
- `split --from-metadata` は「再検知しない」経路だが、スコア計算は I/O を持たない純関数なので再計算してよい（`events[]` が SSoT）。
- `highlights[]` が壊れている場合は 1 件ずつ sanitize し、全件落ちたらキーごと省略する（`events[]` の sanitizer と同じ方針）。GUI の zod が metadata.json 全体を拒否しないため。

## 4. `clips` のセマンティクス

```bash
allaganeye clips <metadata.json> [--rank] [--top N] [--window SEC]
```

- `--rank`: 各クリップのスコアを「そのクリップに含まれるイベントを持つハイライトの最大スコア」で決め、**スコア降順 → match_index 昇順 → start 昇順**で並べ替え、1 から振り直す。
- `--top N`: `--rank` を含意する。並べ替え後の先頭 N 件だけ書き出す。N >= 1。クリップが N 件未満なら全件。
- `--window SEC`: `--rank` を含意する。`events[]` からスコアを**再計算**する窓（0 以上の有限値）。指定しない場合は `metadata.highlights[]` を使い、無ければ既定 ±10 秒で計算する。
- `--event-index` は `--rank` / `--top` / `--window` と**排他**（exit 5）。手動 1 件経路とランキング経路を混ぜない。
- `match_index: null` のハイライトは順位付けの対象外（クランプ先が無い）。`outside_events` の warning は現行どおり。
- 近接束ね（`--gap`）はランキング後も適用する。上位 N 件が近接していれば 1 本に束なることがある（クリップ数 < N を許容）。
- 既存出力の扱い（`--overwrite`）は現行どおり。`--rank` で番号が変わるため、前回と別の名前になりうる点を help / docs に明記する。

### 出力例

```text
[OK] clip 001 00:08:13-00:08:38 assist_ko 25.0s -> C:\out\clips\clip_001_assist_ko_08-13.mp4 (copy) score=0.812 rank=1
[OK] clip 002 00:12:40-00:13:02 ko 22.0s -> C:\out\clips\clip_002_ko_12-40.mp4 (copy) score=0.744 rank=2
```

- `score=` / `rank=` は `--rank` のときだけ付ける。
- `--json` の wire 形状は変えない（`match_index` = クリップ番号のまま）。スコアは人間向け出力と GUI 用 metadata で提供する。

## 5. GUI

`ClipsScreen` は `metadata.highlights[]` を読む。

- `highlights[]` がある場合:
  - 既定は**スコア順**。トグルで「発生順」に切り替えられる。
  - 各行にスコアと順位を表示する。
  - 「上位 N 件のみ」の数値入力（空 = 全件）を追加する。
  - 切り抜き実行は、選択したハイライトに含まれる `event_positions` を `--event-index` に渡す現行経路、または `--rank --top N` を Tauri コマンドに渡す経路のどちらかに統一する（実装時に `start_clips` の argv 契約へ合わせる）。
- `highlights[]` がない場合:
  - 現行どおり発生順。スコア列・上位 N 件は非表示（「スコア情報がありません」の注記）。
- GUI で L6 スコアを再計算しない（Python 側の純関数が SSoT）。

## 6. 互換性・sanitize

- `schema_version` は `"1"` のまま（optional field の追加のみ。migration 不要）。
- 旧 metadata.json は `highlights` 欠落として読める。`clips` は `events[]` から既定窓で計算する。
- 新 metadata.json を旧 GUI / 旧 CLI が読んでも、未知フィールドとして無視される（`additionalProperties` と zod の passthrough）。
- sanitize 条件（1 件ごと）:
  - `index` / `event_positions[]` は 1 以上の整数
  - `match_index` は null または 1 以上の整数
  - `start` / `end` / `score` は有限。`start >= 0`、`end >= 0`、`score` は 0..1
  - `event_positions` は 1 件以上。`signal_ids` は文字列の配列
  - `event_positions` が現在の `events[]` の範囲外なら、その entry は落とす

## 7. 受け入れ条件（テスト）

- [ ] schema: 妥当な `highlights[]` を通し、型・範囲外・必須欠落を拒否する
- [ ] codegen: `python scripts/codegen/generate.py` 後に `git diff` が空（Python / TS）
- [ ] `attach_indicators` が `events[]` と整合する `highlights[]` を同じ write に載せる
- [ ] `indicators --write` が `highlights[]` を書く
- [ ] `split --from-metadata` が妥当な `highlights[]` を preserve し、無い場合は再計算する
- [ ] `clips --rank --top N` がスコア順・N 件で書き出す。`--event-index` との排他が exit 5
- [ ] `clips` の `--rank` なしの出力が現行と変わらない（番号・順序）
- [ ] GUI: スコア順 / 発生順の切替、上位 N 件、スコア欠落時のフォールバック
- [ ] G5 scoring GT と G6 clips slow が緑

## 8. 非ゴール（0.5.0 以降）

- サムネイル自動生成（#136）
- 投稿提案レポート（#137）
- ダイジェスト 1 本への結合、プラットフォーム別プリセット
- 追加信号（位置 / キルログ等、#1162）と ML
