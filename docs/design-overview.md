# システム設計概要 (レイヤ構造)

> **スコープ**: 本 doc はレイヤ (L1〜L8) の役割と段階的ロードマップを扱う。リリース割当の正は [`release-process.md`](release-process.md) のバージョンマトリクス。現時点での CLI / GUI / installer の組み合わせ構成と起動経路は [system-architecture.md](system-architecture.md) を参照。

## 概要

Allagan Eye は FF14 フロントラインの長時間録画動画を段階的に処理するツール (L1 CLI / L2a GUI / L2b installer)。

## 段階的アーキテクチャ

```text
┌─────────────────────────────────────────────────┐
│  L1: 試合分割                                     │
│  入力: OBS録画 (MP4/MKV)                          │
│  処理: ffmpeg 暗転検知 → FFmpeg 無劣化分割          │
│  出力: 試合ごとの MP4 + metadata.json              │
├─────────────────────────────────────────────────┤
│  L2: 配布・統合（リリース済み v0.2.1）               │
│  GUI サポート + ゼロ環境構築配布                     │
├─────────────────────────────────────────────────┤
│  L3: 配信形式対応 + 性能改善（リリース済み v0.3.0）  │
│  入力: L1/L2 で扱う OBS 録画 (チャット欄マスク含む)   │
│  処理: minimap 切抜き / masked 品質改善             │
│        export 並列化 / ZIP size / detect 高速化     │
│  出力: 既存 metadata.json 拡張 + minimap artifact   │
│  ※ VTuber 対応: `--vtuber` timeline 検出 V0-V4 実装済  │
│     (#895 P3 完了)。`--vtuber` hidden 解除済み。        │
├─────────────────────────────────────────────────┤
│  L4 (former L3): メタデータ化（実装済み / 0.4.0）    │
│  入力: L1 の試合動画 + metadata.json                 │
│  処理: KO / ASSIST 検出 + 前後秒数指定の切り抜き     │
│  出力: events[] / クリップ mp4（clips、#1130）       │
├─────────────────────────────────────────────────┤
│  L5: Rust 一本化 (#1277) + OBS 統合 (#1107)          │
│  状態: 実装済み / 0.5.0（OBS 33 以降向け別配布）      │
│  処理: Rust コア一本化 + OBS 常駐ドック完結           │
├─────────────────────────────────────────────────┤
│  L6 (former L4): 価値評価（0.4.0 実装済み）          │
│  入力: L4 のイベントデータ                         │
│  処理: rule-based スコアリング（ML は精度検証後）    │
│  出力: metadata.highlights[]（スコア + 順位）         │
├─────────────────────────────────────────────────┤
│  L7 (former L5): 自動編集（0.4.0 実装済み）           │
│  入力: L6 の判定結果 + L1 の動画                     │
│  処理: 価値の高いシーンを自動判別して切り抜く        │
│  ※ L4 の切り抜きの発展形だが別物（対象は L6 が選ぶ） │
│  出力: スコア順クリップ（clips --rank/--top）         │
├─────────────────────────────────────────────────┤
│  L8 (former L6): プライバシー・精密分割（拡張）       │
│  プレイヤー名ぼかし、再エンコード分割モード          │
└─────────────────────────────────────────────────┘
```

> L8 (former L6) は暫定計画。レイヤー番号の変遷（L5 = OBS プラグイン挿入に伴う繰り下げ）は `AGENTS.md` §段階的アーキテクチャ、リリース割当は `docs/release-process.md`、Rust 一本化設計は [`2026-12-20-rust-core-cli-unification-design.md`](superpowers/specs/2026-12-20-rust-core-cli-unification-design.md)、L5 OBS 33 プラグイン統合設計は [`2026-12-27-l5-obs-integration-design.md`](superpowers/specs/2026-12-27-l5-obs-integration-design.md)、利用手順は [obs-plugin-guide.md](obs-plugin-guide.md) を参照。

## L1: 試合分割の設計

### UI変化検知

フロントラインの試合には以下の特徴的な画面遷移がある (退出後から待機画面へ戻り、次の試合のロードへ進む循環。#933 で待機画面を独立項目として追加):

1. **待機画面**: 突入前のロビー (WAR ROOM / ウルヴズジェイル係船場)。ここから次試合のロードへ移る
2. **ロード画面**: 暗転（黒画面）→ マップ表示
3. **試合中**: ゲームUI（HP/MPバー、ミニマップ、スコアボード）
4. **リザルト画面**: スコアボード、MVP表示
5. **退出後**: キャラクター画面 or 次の待機画面 (1 に戻る)

### 検知戦略: 3段階パイプライン

試合境界の暗転には 3 パターンがあり、それぞれ異なる戦略で対応する:

| パターン | 特徴 | 対応戦略 |
| --- | --- | --- |
| A: 長い暗転 | 7.0s 暗転 | Pass 1 の粗いスキャン + min_blackout_duration |
| B: 短い暗転 + ロビー | 2.5s 暗転 + ~51 brightness が 20s | transition expansion |
| C: 短い暗転 + 明るい画面 | 2.0s 暗転 + 即 brightness 79 | 2パス精密計測 |

**パイプライン**:

1. **Pass 1: 粗いスキャン** — 1-3s 間隔で全区間をサンプリング。動画をチャンクに分割し、チャンクごとに 1 プロセスの ffmpeg で dual seek + `select` filter デコードして暗転候補を収集 (正: [video-processing.md](video-processing.md) §フレームサンプリング方式)
2. **transition expansion** — 暗転に隣接するロビー画面（brightness < 55）を暗転領域に含めて拡張（パターン B 対応）
3. **Pass 2: 精密計測** — 暗転候補を ±5s / 0.25s 間隔で再プローブし、正確な持続時間を計測（パターン C 対応）
4. **スコアバーフィルタリング** — `src_resolution` 指定時のみ。暗転前後のフレームを RGB プローブし、FL スコアバー（画面上部中央の 3GC 得点バー）の有無で暗転を分類。試合内暗転（キャラダウン等、< 3.5s）と非 FL 暗転を除外（#111）
5. **フィルタリング** — 持続時間で min_blackout_duration を判定し、リスポーン暗転を除外
6. **セグメント抽出** — 暗転領域間の非暗転区間を試合セグメントとして抽出（暗転内パディング付き）。隣接する暗転の分類から各セグメントに `type` を付与

**GPU モード** (`--gpu`): Pass 1 を GPU チャンク並列デコードで代替。CPU モードと同じ dual seek + `select` filter 方式だが、vendor 別 hwaccel によるハードウェアデコードを使い、チャンク数を動画長に応じて動的調整する (#437)。GPU 初期化コストを分散し高速化。Pass 1 以降は CPU/GPU 共通。利用不可時は CPU フォールバック。詳細は [video-processing.md](video-processing.md) §GPU アクセラレーション検知 が正。

### スコアバーフィルタリング (#111)

暗転検知だけでは分類できないパターン（キャラダウン暗転、非 FL コンテンツ暗転）を、FL スコアバーの有無で判別する。`detect_match_boundaries()` に `src_resolution` が渡された場合に有効化。

**スコアバー検出**: 暗転前後のフレームを RGB プローブし、画面上部中央の ROI を分析する。現行 default は V2 (`has_scorebar_v2`) で、1920x1080 リサイズ後に GC 紋章 3 点の AND 判定を絶対位置 / dynamic span の two-path OR で行う (#307 / #522)。V1 (`has_scorebar_v1`、RGB チャンネル間標準偏差 + エッジ) はフォールバックとして残る。閾値・ROI の具体値は [scorebar-detection-design.md](scorebar-detection-design.md) が正。

**暗転分類**: 前後 3 フレーム（1 秒間隔）の多数決で 4 種に分類:

| 分類 | 条件 | 処理 |
| --- | --- | --- |
| `in_match` | 前後ともスコアバーあり | < 3.5s → 除去、≥ 3.5s → 保持 |
| `match_boundary` | 片側のみスコアバーあり | 保持 |
| `non_fl` | 前後ともスコアバーなし | 除去 |
| `unknown` | プローブ失敗 | 保持（安全側） |

**セグメント type**: 隣接する暗転の分類からセグメントの種別を推論し、metadata.json に記録:

| 条件 | type |
| --- | --- |
| 両隣が `match_boundary` or `in_match` | `"fl_match"` |
| それ以外（先頭/末尾、unknown 隣接等） | `"unknown"` |

詳細は `docs/video-processing.md` を参照。

### 分割方式

- FFmpeg の `-c copy` で無劣化コピー（高速）
- キーフレーム境界で分割（暗転内パディングにより試合映像は切れない）

### 出力形式

抜粋 (必須フィールドと v0.3.0 で加わったものを示す)。**全フィールドの正は [`schemas/metadata.schema.json`](../schemas/metadata.schema.json)** で、`gui/src/types/metadata.generated.ts` はそこから自動生成される。

```json
{
  "schema_version": "1",
  "source": "2026-01-20 22-33-17.mkv",
  "source_duration": 7303.0,
  "source_duration_display": "2:01:43",
  "source_fps": 60.0,
  "detected_at": "2026-04-19T12:34:56Z",
  "detection_params": {
    "sample_interval": 2.0,
    "blackout_threshold": 15.0,
    "min_match_duration": 300.0,
    "min_blackout_duration": 3.0,
    "use_gpu": null,
    "workers": null,
    "masked": false,
    "masked_fallback_used": false,
    "vtuber": false
  },
  "matches": [
    {
      "index": 1,
      "start_time": 148.0,
      "end_time": 990.0,
      "start_display": "02:28",
      "end_display": "16:30",
      "duration": 842.0,
      "duration_display": "14m02s",
      "type": "fl_match",
      "output_file": "match_001.mp4"
    },
    {
      "index": 2,
      "start_time": 6980.0,
      "end_time": 7303.0,
      "start_display": "1:56:20",
      "end_display": "2:01:43",
      "duration": 323.0,
      "duration_display": "5m23s",
      "type": "unknown",
      "post_match": true
    }
  ],
  "gaps": [
    {
      "start_time": 3012.0,
      "end_time": 4539.0,
      "start_display": "50:12",
      "end_display": "75:39",
      "duration": 1527.0,
      "duration_display": "25m27s"
    }
  ]
}
```

`matches[1]` は **試合終了後の trailing** (`post_match: true`) の例。既定の split / export では MP4 を生成しないため `output_file` を持たない ([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805))。`--keep-trailing` を付けると通常の試合として扱われる。

上記のほか `warnings` / `system_info` / `brightness_samples` / `capture_regions` / `minimap_regions` / `detection_started_at` / `detection_completed_at` が状況に応じて付く。

## 外部ツール依存

| ツール | 用途 | 必須 | 検索方法 |
| --- | --- | --- | --- |
| ffmpeg 4.1+ | 動画分割・暗転検知プローブ | Yes | PATH -> `ALLAGANEYE_FFMPEG` 環境変数 -> OS 別既知パス（自動検索） |
| ffprobe 4.1+ | 動画メタデータ取得 | Yes | 同上 |

CLI / 画像処理（scorebar V2・輝度計算等）はネイティブ Rust（`crates/allaganeye-core` / `crates/allaganeye-cli`）に統合されており、外部 Python ランタイムへの実行時依存はない。

## クロスプラットフォーム対応

コアおよび CLI は Rust（`crates/allaganeye-core`）で実装され、ffmpeg のパス検索のみ OS 別ロジックを持つ（`crates/allaganeye-core/src/ffmpeg_path.rs`）。

| 優先度 | OS | 状態 | ffmpeg 自動検索 |
| --- | --- | --- | --- |
| 1 | Windows | 対応済み | `ALLAGANEYE_FFMPEG` で BtbN LGPLv3 shared (#508 推奨) または winget (`Gyan.FFmpeg`, GPL、後方互換 fallback) |
| 2 | Linux | 未検証 | パッケージマネージャで PATH に入る（CI は lint/型チェックのみ） |
| 3 | macOS | 未検証 | Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`) |

## セキュリティ検査（allaganeye-guard 運用連携）

外部ユーザーから受領した動画ファイルを処理する前に、独立ツール `kobutachan-allaganeye-guard` でセキュリティ検査を行う。**プログラムレベルでの結合は行わず**、主エージェント + 人間メンテナ Idios が手動で `allaganeye-guard verify` を実行する運用ルールとする (2026-04-21 方針確定、#454 参照)。

- **リポジトリ**: `Idios/kobutachan-allaganeye-guard` (独立パッケージ)
- **依存方向**: 運用上のみ一方向 (guard verify 先行 → allaganeye split 後続)。パッケージ依存関係としては**完全独立** (import / optional-deps / 統合 exit code を持たない)
- **運用**: `allaganeye-guard verify <file>` → PASS (exit 0 / 1) 後に `allaganeye split` で処理

詳細は `docs/guard-integration.md` を参照。

## 価値評価（L6 (former L4)、0.4.0）

L6 は投稿価値の評価を担う。MVP は rule-based（ストリークスコアリング）で、`crates/allaganeye-core/src/highlights/scoring.rs` が `events[]` から `metadata.highlights[]` を計算する。ML（scikit-learn 等）は精度検証後に追加する。スコア駆動の選択（L7）は `clips --rank/--top` と GUI のスコア順 / 上位 N 件が担い、実装は `crates/allaganeye-core/src/highlights/selection.rs`。設計は [L6 scoring](superpowers/specs/2026-11-25-l6-streak-scoring-design.md) / [L7 selection](superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md) を参照。サムネイル / 投稿提案は 0.5.0 以降（#136 / #137）。
