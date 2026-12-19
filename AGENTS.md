# Allagan Eye

## Iron Law（絶対禁止事項）

このプロジェクト (kobutachan-allaganeye) には以下の Iron Law がある。
違反が「1% でも」疑われる状況では STOP して AskUserQuestion でユーザー確認すること。
合理化 ("軽微だから", "後で直す", "ついでに") は Red Flag として自覚し、必ず止まる。

1. **NO PR MERGE WITHOUT ALL ACCEPTANCE CRITERIA CHECKED**
   - 元 issue の `## 受け入れ条件` 各項目を逐条引用し、対応する diff / test を逐条引用してからでないと LGTM 出さない (#367 対策)
   - `review-pr` skill 実行時は `enforce-acceptance-criteria` skill を必ず呼ぶ
2. **NO BULK OPERATION WITHOUT AskUserQuestion CONFIRMATION**
   - 3 件以上の issue 編集・ラベル付替・ブランチ削除・マージ・クローズ等は必ず事前確認 (#399 C, #400)
   - サンプル 1 件提示 + 「全件 OK / 個別調整 / やめる」の 3 択で聞く
3. **NO UNDOCUMENTED SCOPE CREEP (無計画な「ついで直し」禁止 / 波及拡大は文書化経由)**
   - 影響範囲外の無関係な変更（「ついでに直した」「前から気になっていた軽微な改善」）を混ぜるのは引き続き禁止。`scope-guard` skill で別 issue 起票または revert する
   - 一方で、影響範囲調査・テスト・レビューで判明した**直接の波及先**（呼び出し元・テスト・CI・機械ガード・関連ドキュメント・同種バグの横展開）は、**その場で無記録に直さず計画文書（または最小 5 行の軽量変更メモ）へ立ち戻って影響範囲と検証方法を記録してから**修正・テストする正当なスコープ拡大として受け入れる（`impact-converge` skill、#1236）
   - 大規模化（touched > 30 file または diff > 1000 line）や別レイヤーの独立設計が必要な場合は `AskUserQuestion` でユーザーに Phase 分割 / 別 issue 分離を確認する（集計はテスト・生成物・台帳・計画/アーカイブ文書および削除行を除く実質対象ファイル数 > 30 または実質追加行数 > 1,000）
4. **NO Closes / Fixes / Resolves KEYWORDS**
   - PR 本文・コミットメッセージで issue 自動クローズキーワード禁止
   - マージ後に受け入れ条件を実測検証してから手動 `gh issue close`
5. **NO INDEPENDENT JUDGMENT ON AMBIGUOUS POINTS**
   - 曖昧と認識している判断点は独断で prescribe せず AskUserQuestion で多肢選択
   - 「Recommended 付き 2-4 択」が標準
6. **NO PR CREATION WITHOUT VERIFIED CHECKS**
   - PR 作成前に変更ファイル path に応じた自動チェック (Python: `ruff check .` / `ruff format --check .` / `pyright --pythonpath <venv python>` / `pytest`、GUI: `npm run lint` / `typecheck` / `test` / `build` / `cargo check` / **`npm run test:mutation:status`**) を全 pass させる。「軽微だから skip」「Python のみだから GUI 側不要」は Red Flag
   - **`gui/src/**` / `mutator.config.ts` 変更時の mutation 手順**は `docs/testing-guide.md` §「GUI mutation testing」が正（差分 2 pass、survivor の 1 件ずつトリアージ、台帳更新は PR マージ直前の最終コミット前に 1 回、accept `reason` に行番号を書かない）。ゲート条件と `--since` の解決は `gui/scripts/mutation.mjs` が正（`docs/declaration-catalog.md` の `mutation-gate-scope` / `gui-artifact-finalize-once` / `mutation-accept-reason-no-line-refs`）
   - README スクリーンショットの再撮影も PR マージ直前の最終コミット前に 1 回だけ行い、`python3 scripts/check_screenshot_freshness.py --update` を実行する
   - ロジック変更 (`gpu_detector.py` / `audio/*.py` / `video/detector.py` / `gui/src-tauri/**` 等) を含む場合は、ユーザー (Idios) に実機検証 (GPU / audio / 長時間動画 / GUI Tauri 起動) を `AskUserQuestion` で依頼する。「mock テスト pass = 実機検証不要」は Red Flag
   - **GUI 評価は WSL headless GUI E2E を使う (Iron Law 6 GUI 条)**: `gui/src/**` / `gui/src-tauri/**` / `scripts/e2e/**` / `scripts/wsl-gui-e2e.sh` の変更評価では、mock / unit test や `npm run tauri dev` の目視だけで済ませず、実 Tauri バイナリを WebDriver で操作する `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`）を使う。変更した操作が既存 workflow に無ければシナリオを同 PR で拡張する。手順は `docs/wsl-gui-test.md`、運用は skill `gui-eval`。WSL 環境等で実行できない場合は 1 行で未実施理由を記録し、`AskUserQuestion` でユーザー (Idios) の実機検証へフォールバックする。「mock テスト pass = GUI 評価完了」は Red Flag
   - **PR 作成 Pre-flight (Step 1-4)**: **Step 1** base 同期と取り込み未済 commit の変更ファイル交差確認 → **Step 2** 規模・スコープ事前検査 (`scripts/check_scope.py --base origin/<base>`、超過時は Phase 分割を検討し承認済み大規模変更のみ `--allow-large` と理由を Self-Test Report に記録) → **Step 3** 変更 path 別のローカル自動チェック全 pass → **Step 4** Codex adversarial-review（focus は本 PR の diff から求め、新設・変更した外部入力境界と不可逆操作の対応ペアを必ず含める。ゼロならゼロと明記）。詳細は `docs/l2-workflow.md` §「PR 作成 Pre-flight」
   - **PR 本文の規模別 2 段階規約**: 実質追加行数（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）が **150 行未満**で、外部入力境界・metadata スキーマ・CLI オプションの追加・変更を含まず、俯瞰レビュー起動条件に該当しない小規模変更（50 行未満の軽微 doc 修正を含む）は **Fast-Track 定型本文（10〜15 行）**で提出できる（`docs/l2-workflow.md` §「PR body 規約」が正）

## Red Flags (この思考が浮かんだら STOP)

| 浮かんだ思考 | 現実 |
| --- | --- |
| 「軽微だから勝手に直してよい」「ついでにこれも修正しておこう」 | Iron Law 3 違反。直接の波及なら計画文書へ追記、無関係なら別 issue に分ける |
| 「小さいバグ修正だからメモを書かずにすぐ直そう」 | 変更収束ワークフロー違反（S2）。コード・設定・バグ修正は最小 5 行の軽量変更メモ＋影響確認が必須（純粋な誤字修正のみ 1 行省略可） |
| 「波及した別ファイルも今の流れで直して記録は後で」 | 無記録修正は波及の追跡を壊す。先に計画文書（波及ログ）へ立ち戻ってから修正する (`impact-converge`) |
| 「ユーザー確認は冗長だろう」「受け入れ条件は大体満たしてる」 | Iron Law 2 / 5 違反、Iron Law 1 違反（大体は NG・逐条検証必須） |
| 「Closes を付ければ自動で閉じて便利」 | Iron Law 4 違反。手動クローズ厳守 |
| 「観察 (修正不要) とコメントしておこう」 | #399 B 違反。別 issue 起票 or escalate |
| 「ローカル lint 通ったから PR 出して大丈夫」 | Iron Law 6 違反。変更 path から必要 job を判定 (Python / GUI / installer / docs) |
| 「mock テスト pass = 実機検証不要」「mock テスト pass = GUI 評価完了」 | Iron Law 6 違反。GPU / audio / 長時間動画 / GUI Tauri は mock 不可。GUI は `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`、skill `gui-eval`）で行う |
| 「コンフリクト出ないから base 取り込み確認は不要」 | Iron Law 6 Pre-flight 違反。merge 可否と機能 regression は別軸 |
| 「30 ファイル / 1,000 行を超えたが 1 本の PR で出してしまおう」 | Iron Law 3 / Pre-flight 違反。`scripts/check_scope.py --base` で検知し Phase 分割を検討する |
| 「(A) PR 内修正は PR が大きくなるから別 issue にしよう」 | レビュー摘出問題は原則 (A) PR 内追加修正 (`docs/l2-workflow.md` §「(A) PR 内修正優先 規約」) |

詳細は `docs/l2-workflow.md` を参照。過去の失敗事例の経緯は `docs/knowledge/process-incident-notes.md` に置く。

## プロジェクト概要

FF14 PvPコンテンツ「フロントライン」の長時間録画動画（OBS, MP4/MKV）から、試合単位の分割・ハイライト抽出・投稿価値の評価を段階的に自動化するCLIツール。

### 段階的アーキテクチャ

**コアレイヤー（L1〜L7）**

| レイヤー | 処理 | 技術 | 状態 |
| --- | --- | --- | --- |
| L1: 試合分割 | 暗転検知で試合単位に分割 | FFmpeg（検知+分割） | **リリース済み** (v0.1.0-preview / v0.1.1) |
| L2: 配布・統合 | GUI + ゼロ環境構築配布 | Tauri 2.x + React 19 + TS | **リリース済み** (v0.2.0 / v0.2.1) |
| L3: 配信形式対応 + 性能改善 | minimap 切抜き / masked 品質 / export 並列・ZIP size・detect 高速化 | OpenCV / template matching / NVENC・QSV・AMF / Tauri | **リリース済み** (v0.3.0) |
| L4 (former L3): メタデータ化 | 自プレイヤーの KO / ASSIST 発生のタイムスタンプ化＋前後秒数指定の切り抜き | masked NCC + numpy / FFmpeg（`clips`） | 実装済み（0.4.0） |
| L5: OBS プラグイン統合 | OBS 上で作業を完結できること（既存 GUI / CLI は置き換えない） | 未確定（#1107 で方式比較） | 未着手 |
| L6 (former L4): 価値評価 | 抽出イベントを rule-based でスコアリング | Python 純関数（`allaganeye/highlights/scoring.py`、#1049） | 実装済み（0.4.0、ML は精度検証後） |
| L7 (former L5): 自動編集 | L6 の評価で価値の高いシーンを切り抜く | FFmpeg + `highlights/selection.py`（#135） | 実装済み（0.4.0。`clips --rank/--top` + GUI 上位 N 件） |

**拡張レイヤー（L8、暫定）**: プライバシー・精密分割（プレイヤー名ぼかし、再エンコード分割）— 計画中。

> **レイヤー番号の変遷 (2026-11-10)**: L5（OBS プラグイン統合）を L4 と旧 L5 の間に挿入し、以降を L6 / L7 / L8 へ繰り下げた。`(former X)` は 2026-05-18 の L3 再定義より前の番号で、番号は処理順・リリース順を表さない。リリース割当の正は [`docs/release-process.md`](docs/release-process.md) のバージョンマトリクス。技術列の「未確定」は採用技術（ライブラリ・方式）を指す（Tesseract / Whisper / ML / MoviePy を確定技術として書かない）。

**設計原則**: ツールの独立性・ポータビリティを保つため、Web 経由のサービスや大規模モデルをツールの実行時依存に含めない。AI（LLM）はツール自体の設計と評価にのみ用いる。動画編集・変換は FFmpeg/OpenCV 等のライブラリで実行し、ローカル ML（scikit-learn 等の軽量モデル）は信号処理・分類で必要に応じて使用してよい。

## コマンド

詳細は [`docs/testing-guide.md`](docs/testing-guide.md)（GPU テスト間インターバル、サンプルデータ設定等）、CLI 構文は [`docs/cli-spec.md`](docs/cli-spec.md)、出力仕様は [`docs/output-spec.md`](docs/output-spec.md)、全体構成・起動経路は [`docs/system-architecture.md`](docs/system-architecture.md) を参照。

> **配布物の起動経路**: Portable ZIP の `allaganeye.bat` 引数なしダブルクリック = GUI (`allaganeye-gui.exe`) 起動 / `allaganeye.bat <args>` = CLI 起動 / `allaganeye-gui.exe` 直接 = GUI 起動（別 exe 方式）。

```bash
pytest / pytest -m slow / pytest tests/test_detector.py
ruff check . && ruff format --check .
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python"          # WSL2 / Linux / macOS
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/Scripts/python.exe"  # Windows
bash scripts/check-markdownlint.sh   # --fix で自動修正、規約は docs/markdownlint-guide.md
allaganeye detect <video_path> / split --from-metadata <metadata.json> / split <video_path> [-o DIR] [--gpu] [--workers N] [--no-cache] [--quiet] [-v]
allaganeye --version / debug-brightness <video_path>
allaganeye minimap <metadata.json> [--region X,Y,W,H [-o DIR]]
allaganeye export <metadata.json> -o <dir> [--codec h264] / indicators <metadata.json> [-o events.json] [--json]
allaganeye clips <metadata.json> [-o DIR] [--pre SEC] [--post SEC] [--gap SEC] [--rank] [--top N] [--window SEC]
cd gui && npm install / npm run tauri dev / npm test / npm run lint / npm run typecheck / npm run build
cd gui && npm run test:mutation / npm run test:mutation:status   # GUI mutation testing（詳細は docs/testing-guide.md）
cd gui/src-tauri && cargo check
```

## 文章の書き方

会話での回答やドキュメントなど、日本語の文章を生成するときは次のルールに従う。

- ユーザーが意思を持って行うことは能動態、システムが自動で行うことは受動態で書く（例: 「利用者が金額を確定する」「確定すると、差分が記録される」）
- 体言止めは箇条書き以外で使わない
- 比喩的なビジネス表現を使わず、具体的に書く。使わない言葉: 「本丸」「肝」「目玉」「柱」
- 一般的な業務文書で常用しない言葉は使わず簡潔に書く。使わない言葉（言い換え）: 「正本」（元になるデータ）・「導出」（計算する）・「表出」（見つかる）・「帰結」（結果）・「所与」（決まっている）・「毀損」（損なう）・「逐条」（一件ずつ）
- 意味を推測させる表現は使わない。抽象語の例「適切に」「効果的に」「様々な」「柔軟に」「しっかり」で済ませず、「適切に設定する」ではなく「タイムアウトを30秒に設定する」と書く。「重要です」は何が起きるから重要かを併記する
- 同じ内容を何度も書かない（本文と要点のまとめの 2 回まで）。書き出しで質問や依頼を言い直さず、本文が短いときはまとめを書かず、前の回答や章で書いた内容は参照する
- 引用する原文（仕様書など）にこれらのルールに合わない表現があるときも、原文を書き換えずにそのまま引用する

## アーキテクチャ

### データフロー（L1）

```text
MP4/MKV入力 → probe.py（ffprobe でメタデータ取得）
           → detector.py（チャンク分割デコードで暗転検知 → 試合境界タイムスタンプ）
           → splitter.py（FFmpeg -c copy で無劣化分割）
           → 出力: 試合ごとのMP4 + metadata.json
```

### モジュール構成

| モジュール | 責務 |
| --- | --- |
| `cli.py` / `config.py` / `exceptions.py` / `ffmpeg_path.py` | Typer CLI エントリ・設定管理・エラー/exit code マッピング・ffmpeg パス自動検索 |
| `system_info.py` / `integrity.py` | ハード情報 + GPU vendor probe（public helper は失敗時に型別既定値を返す）/ Portable ZIP 整合性検査（exit 7、Rust `gui/src-tauri/src/integrity.rs` がミラー） |
| `metadata_types.py` | **自動生成**（`python scripts/codegen/generate.py`）。`schemas/metadata.schema.json` から TypedDict を生成。手編集禁止 |
| `commands/split_matches.py` / `detect.py` / `debug_brightness.py` | split / detect のオーケストレーション・フレーム輝度 CSV 出力 |
| `commands/minimap.py` / `export.py` / `encoder_slots.py` | minimap 提案・crop / 並列 export（JSON Lines 進捗）/ 隠しコマンド `encoder-slots` |
| `commands/indicators.py` / `clips.py` | KO / ASSIST 検出と write-back / L4 イベント由来クリップの計画と書き出し |
| `video/probe.py` / `splitter.py` / `detector.py` / `gpu_detector.py` | probe・無劣化分割・暗転検知（CPU / GPU チャンク並列） |
| `video/capture_region.py` / `presence.py` / `probe_state.py` | ROI・scorebar anchor の consensus 解決と縮退 / presence ベース試合検出 / probe 失敗縮退の契約型（[docs/detection-map.md](docs/detection-map.md)） |
| `video/vtuber_timeline.py` / `scorebar.py` / `areamap.py` | VTuber timeline 検出 V0-V4 / スコアバーフィルタリング + 音声昇格 / エリアマップ seed 検出（cv2 は lazy import） |
| `video/indicators.py` / `frames.py` | KO / ASSIST 検出（masked NCC、レイアウト解決、`layout_*` / `event_to_payload`）/ 逐次グレースケールフレーム読み出し |
| `export/encoder.py` / `nvenc_probe.py` / `pool.py` / `ffmpeg_runner.py` | エンコーダ選択（CLI/GUI 共通）・NVENC 推定 / 並列 export と libx264 fallback・NVDEC/NVENC 失敗検知 |
| `export/paths.py` / `schema.py` / `wire.py` / `clips.py` | パスヘルパ（`\\?\` 変換・注釈）/ stdout JSON Lines protocol と emitter / クリップ計画の純関数 |
| `highlights/scoring.py` / `selection.py` | L6 rule-based スコアリング / L7 スコア駆動選択・`rank_clips`（I/O なし） |
| `audio/extract.py` / `features.py` / `matcher.py` / `scan.py` / `refs/` | 音声 PCM 抽出・log-mel・相互相関・全域スキャン・同梱参照特徴量（`fanfare.npz` / `war_room.npz`） |
| `detection/` / `tools/regen_audio_refs.py` | 検知パイプライン共有ヘルパ（`format.py` / `metadata_writer.py` / `migrations.py` / `progress_emitter.py` / `warnings.py`）/ 参照特徴量の再生成 |
| `gui/` | Tauri GUI（React 19 + TS + Vite + Zustand + zod）。詳細は [docs/gui-development.md](docs/gui-development.md) / [docs/ui-architecture.md](docs/ui-architecture.md) / [docs/ui-interaction-spec.md](docs/ui-interaction-spec.md) / [docs/a11y-policy.md](docs/a11y-policy.md) |
| `gui/src/screens/` / `components/` / `state/` / `utils/path.ts` | 8 画面 + phase reducer / 共通部品 / Zustand store（`appStateStore` / `metadataStore` / `indicatorsStore` / `clipsStore` / `recentStore`）/ path 操作 |
| `gui/src-tauri/` | Tauri 2 Rust バックエンド。**command 一覧の正は [`docs/tauri-commands.md`](docs/tauri-commands.md)**。GUI → CLI 呼び出し口と argv の正は [`docs/system-architecture.md`](docs/system-architecture.md) §2.3 |
| `gui/src-tauri/` | Tauri 2 Rust バックエンド。**command 一覧の正は [`docs/tauri-commands.md`](docs/tauri-commands.md)**。GUI → CLI 呼び出し口と argv の正は [`docs/system-architecture.md`](docs/system-architecture.md) §2.3 |

### 検知アルゴリズム（detector.py）

- **Pass 1（粗いスキャン）**: `duration_hint` から `sample_interval` 秒間隔のタイムスタンプを生成し、動画をチャンク分割して各チャンクを ffmpeg の dual seek + `select='not(mod(n,N))'` で 320x180 grayscale デコードする（`ThreadPoolExecutor` 並列）。平均輝度が `blackout_threshold` 以下のフレームを暗転と判定して `_group_blackout_regions()` でマージし、前後 brightness < 55 の連続区間を transition expansion で含める
- **Pass 2（精密計測）**: 各暗転候補の ±5s を 0.25s 間隔で再プローブして持続時間を計測する
- **スコアバーフィルタリング**（`src_resolution` 提供時）: `filter_blackouts_with_scorebar()` が暗転を `match_boundary` / `in_match` / `non_fl` に分類する（V2 は 1920x1080 で two-path OR の紋章 3 点 AND、opencv 未導入時は V1）。`non_fl` と短い `in_match` を除外し、隣接 `match_boundary` 間の短いギャップをマージする
- **音声昇格**（#288、#865 で**期限を定めない凍結が正式方針**）: `AUDIO_FROZEN=True` のため `--no-audio` の値に関わらずスキャンは常にスキップされ、verbose 表示のみ `audio=frozen` となる。解凍時の検討材料は `allaganeye/audio/__init__.py` を参照
- **フィルタリング・抽出**: 短い暗転を除外し、blackout region 間の非暗転区間を試合セグメントとして抽出する。post-match trailing は `_flag_post_match_trailing` が `post_match: true` を付与するだけで削除せず、default split の MP4 から除外しつつ metadata に保持する
- **既知の制限**: UI 要素を含むローディング画面では brightness が 15-55 で変動して暗転が分断され、境界を検出できないことがある。その他の既知制約・解消済み制限の経緯は `docs/knowledge/process-incident-notes.md` を参照

**GPU モード（`--gpu`）**: CPU モードの Pass 1 を GPU チャンク並列デコード（`gpu_detector.py`）で代替し、vendor 別 hwaccel + dual seek + `select` フィルタで起動する（正: [`docs/video-processing.md`](docs/video-processing.md) §GPU アクセラレーション）。並列上限は `min(cpu_count, 16)`、長動画は wave 実行、GPU 利用不可時は自動で CPU へフォールバックする。Pass 1 以降は CPU/GPU 共通

- vendor 自動選択: `probe_gpu_vendors()` の結果から NVIDIA (cuvid) > AMD (d3d11va) > Intel (QSV) の順で選ぶ。Windows の GPU 列挙は `wmic`、非搭載環境では PowerShell の `Get-CimInstance Win32_VideoController` にフォールバックする
- probe 結果は metadata.json `system_info` に記録され、GUI export の H.264 エンコーダ選択に使う。`--no-gpu` でも probe は実行し `gpu_vendors_available` を埋める
- GUI export は `start_export` 単発 invoke → Python subprocess が `enumerate_h264_encoders` の決定スロット数で pool 並列 spawn する。GPU 初期化失敗・NVDEC decode-stage 失敗は libx264 で 1 回 retry し `stage="fallback"` を emit する（失敗パターンと `-vf crop` 併用時の 3-tier fallback は `allaganeye/export/ffmpeg_runner.py` が正）

### Exit Codes

| コード | 意味 |
| --- | --- |
| 0 | 正常終了 |
| 1 | 一般エラー |
| 2 | 入力ファイル不正（存在しない、未対応形式） |
| 3 | FFmpeg / ffprobe エラー |
| 4 | 検知失敗（試合境界が見つからない） |
| 5 | 設定値不正（パラメータの範囲外等） |
| 6 | metadata write-back の CAS 衝突 (外部変更検知、GUI が ConflictModal 表示) |
| 7 | 同梱物欠損 (Portable ZIP integrity-manifest.json で listed file が missing / size 不一致、#668) |
| 130 | SIGINT (Ctrl+C) によるキャンセル。`export` / `minimap` crop が並列処理の中断時に返す |

> コマンド別の詳細は [`docs/cli-spec.md`](docs/cli-spec.md) の各コマンド §Exit Codes を参照。

### 外部依存

- **ffmpeg / ffprobe**: 4.1 以上。PATH、`ALLAGANEYE_FFMPEG`、OS 別既知パスから自動検索（`allaganeye/ffmpeg_path.py`）。配布版・開発環境ともに LGPLv3 版（BtbN の `win64-lgpl-shared`）を推奨する
- **Python パッケージ**: numpy, typer, click, scipy, opencv-python-headless（click は直接 import するため明示依存とし `typer<0.25` / `click<8.4` に pin）
- **配布・対応プラットフォーム**: エンドユーザー向け配布・サポートは **Windows のみ**（macOS 未検証）。開発は **WSL2（日常開発・GUI E2E・mutation testing）+ Windows（重い実動画テスト・L5 OBS プラグイン・Windows 固有実機検証）** の二拠点並列（責務分担の正: [`docs/l2-workflow.md` §二拠点並列開発](docs/l2-workflow.md#二拠点並列開発-wsl2--windows)）

### 動画サンプルデータ

テスト用動画（`slow` マーカー付きテスト、40 ファイル・約 622 GB）は **Windows 側 clone のリポジトリ直下 `test-data/`** に集約する（`.gitignore` 済み、`ALLAGANEYE_SAMPLE_VIDEO_DIR` で上書き可）。WSL2 では unit test のみ実行し、`/mnt/e` 経由の slow テストは行わない。OBS 録画 `test-data/obs-YYYYMMDD.mkv` / 分割済み `test-data/obs-YYYYMMDD_N.mp4` / VTuber・masked 系 `test-data/vtuber-*.mp4`・`test-data/masked-*.mkv` / 音声 primary `test-data/audio-20260408.mkv` を使う。`test-data/` が無い場合（WSL2 / CI）は `test-data/` 既定 fixture の `slow` テストがスキップされる。詳細は [`docs/testing-guide.md`](docs/testing-guide.md) §サンプル動画データの設定。

## Portable ZIP 哲学

ツール側はユーザー環境を変更しない。ファイル関連付け / レジストリ / PATH / 自動起動登録は提案禁止。展開 = インストール、削除 = アンインストール の Portable ZIP 哲学を維持する (2026-04-27 ユーザー方針確定)。

## 外部依存の版固定規約

§アーキテクチャ §外部依存 (runtime deps) とは別に、**版を固定するルール** を定める。外部依存 (Python / npm / cargo / OS binary tarball 等) は版を固定する。(a) DL コードは **immutable URL** で pin する (b) 依存 manifest は**上限を付ける** (c) 再現が要る版は **exact pin** する。詳細・受け入れ可能ソース・禁止パターン・検証手順は [`docs/l2-workflow.md` §外部依存規約](docs/l2-workflow.md#外部依存規約-649651703721-教訓) を参照する。Python 依存は `pyproject.toml`（互換範囲の宣言、上限必須）と `constraints.txt`（repo 内の再現環境の exact pin）の 2 層構成。`pip install` を足すときは `-c constraints.txt` を必ず付ける。

## セキュリティ検査（allaganeye-guard 運用連携）

外部ユーザーから受領した動画ファイルを処理する前に、独立ツール `allaganeye-guard` でセキュリティ検査を行う。**プログラムレベルでの結合は行わず**、主エージェント + 人間メンテナ Idios が手動で `allaganeye-guard verify` を実行する運用ルールとする（2026-04-21 方針確定、#454）。詳細は [`docs/guard-integration.md`](docs/guard-integration.md) と [`docs/bug-report-guide.md`](docs/bug-report-guide.md) を参照する。allaganeye 側に guard を import する実装・optional-deps・統合 exit code は持たない。

## リリース戦略

詳細は [`docs/release-process.md`](docs/release-process.md) を参照。Patch release は同 doc の Track 構造に従う。

## 開発ワークフロー

**WSL2 + Windows の二拠点並列開発 + skill ベースディスパッチ**を採用する。拠点別の責務分担・運用ルールの正は [`docs/l2-workflow.md` §二拠点並列開発](docs/l2-workflow.md#二拠点並列開発-wsl2--windows) を参照する。

- 既存 skill（repo 内 `.agents/skills/`）: `impact-converge`, `review-pr`, `enforce-acceptance-criteria`, `scope-guard`, `create-task`, `close-issue`, `release`, `gui-eval`, `mutator`, `mutation-test-loop`（利用環境の skill tool または手動追従で実行）。外部基盤 5 スキル（`obra/superpowers` v7.1.0, MIT: `systematic-debugging`, `writing-plans`, `executing-plans`, `test-driven-development`, `verification-before-completion`）は repo に同梱せず、ユーザー環境の `~/.config/opencode/skills/` に配置して利用する（配置案内: `docs/developer-setup.md`）
- **変更収束ワークフロー（基本プロセス、#1236）**: すべてのコード変更・設定変更・バグ修正で「**影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束**」を標準プロセスとする（詳細 SSoT: [`docs/l2-workflow.md` §変更収束ワークフロー](docs/l2-workflow.md#変更収束ワークフロー-1236)）。小規模変更も**最小 5 行の軽量変更メモ**を必須とし、**純粋な誤字修正のみ** 1 行確認で省略可。発火点は `impact-converge`（`R-W1`〜`R-W4`）・`scope-guard`・`review-pr` Step 5.2（`R-P1`）、pin test は `tests/scripts/test_skill_record_verification.py`。収束時は PR 本文へ `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 0 件)` を 1 行記録し、未収束・中間報告時は作業報告に `(未処理 <M> 件: <項目と理由>)` として完了主張・PR 作成を禁止する（ユーザー承認済みの実機検証フォールバックは §実機検証 trigger 表の 1 行記録で閉じる）
- ユーザー (Idios) が戦略・方針を判断し、主エージェントは選択肢提示と実装を担う
- skill (`.agents/skills/*/SKILL.md`) の新規作成や複雑な構造変更時は、任意で mizchi `empirical-prompt-tuning` protocol を参照できる（必須ゲートではない）
- 規約 / ガード / チェックを**新設**する PR は **3 点セット**（①発火点をファイルと行で指定 ②非実施時の 1 行記録義務 ③発火側の red 実証）を必ず揃える（詳細は [`docs/l2-workflow.md` §規約・ガード導入の 3 点セット](docs/l2-workflow.md)）
- 同じ事実を 2 spot 以上に書く場合は [`docs/declaration-catalog.md`](docs/declaration-catalog.md) に登録する。自己整合は `scripts/check_declarations.py`、id 集合の消失は `tests/scripts/test_check_declarations.py` が検出する

### レビュー指摘のトリアージと (A) 必須修正 5 種

PR 作成後のレビューは単発の `review-pr` で行う。摘出した課題の振り分け（(A) 必須修正 5 種 / 5 種外の行き先）は [`docs/l2-workflow.md` §(A) PR 内修正優先 規約](docs/l2-workflow.md#a-pr-内修正優先-規約) が正である（`docs/declaration-catalog.md` の `review-triage-policy`）。

### レビュー収束の定義（収束しない原因と必須検証手順）

**収束の定義**: レビューの全 finding（**ID 単位**）が (a) 修正済み、(b) 別 issue へ handoff 済み（issue # 付き）、(c) 対応しない（理由付き）のいずれかに振り分けられ、かつ (a) の各項目が下記 1–4 を満たすこと。「未着手」「検討中」「コメントだけ」を残さない。以下を **収束ゲート** とし、`review-pr` の終了条件に含める。

1. **再現条件の再現 (repro-fidelity)**: 修正は「レビューが示した元の再現手順」で再現させ、`修正前 fail / 修正後 pass` を実測する。**代理物でのテストは禁止**（実ファイルロックの代わりに出力先をディレクトリにする / mock だけ等）。
2. **挙動変更の副作用列挙 (side-effect enumeration)**: 既定値以外の入力辺（`--pre/--post/--gap/--window`、手動の `clip_start/end`、複数試合、GUI の短い/長い値）を列挙し、既定・最小・最大・手動の各条件でテストする。
3. **docs / help / CHANGELOG 同期**: ユーザーに見える挙動を変えたら、`--help`（docstring）・`docs/cli-spec.md`・`docs/output-spec.md`・README / quickstart / 同梱 README・`docs/ui-interaction-spec.md`・`CHANGELOG.md`・`docs/tauri-commands.md` / `docs/system-architecture.md`（該当時）を同じ PR で更新する。
4. **ID 単位のトリアージ**: レビューが付けた全 ID を表にし、行の消失を許さない。

**新設した削除・掃除・上書きコードは §destructive write boundary audit の対象**（入力境界だけでなく、新しくファイルを消す/上書きする経路も 4 問に答える）。

#### 変更時の差分検証（壊さないための必須手順）

修正が既存の挙動を壊していないことを、単体テストと CI green だけでは判断しない。以下を修正バッチの終了前に実施する（経緯は `docs/knowledge/process-incident-notes.md`）。

1. **不変条件の維持**: 過去の修正が守った性質（例: 使用中・読み取り専用の出力はエンコード前に止まる / 守る区間（イベント区間 / 手動範囲）を失わない・正幅 / 表示区間 = 書き出し区間 / 上位 N は異なる N 場面 / 1 行 = 1 クリップ）を列挙し、対応する回帰テストが **CI で走る**ことを確認する。守るテストを消す・弱めるなら、同じ PR で新しい規則の代替テストを置く。
2. **旧 vs 新の差分実測**: 変更した振る舞いを、同じ入力（実ファイル / 実 metadata / 実 CLI）で**旧と新の両方**を実行し、差分が意図したものだけか（退行 0）を確かめる。
3. **層間一致**: CLI と GUI の鏡（例: `plan_clips` / `plan_highlight_clips` と `clipWindow.ts`）を、同じ metadata × パラメータ格子（既定 / 短い / 長い / 手動範囲 / 複数試合）で突き合わせ、選択と範囲が一致するテストを持つ。
4. **OS 境界の実挙動**: パス区切り（explorer に渡す `/` と `\`）、ファイル属性（読み取り専用）、ロックの共有モード（`FILE_SHARE_DELETE`）は、mock の invoke 期待値ではなく **実 OS の挙動**で確認する（Tauri 実機 1 回を含む）。
5. **最終差分の Codex adversarial-review**: 修正群の後、最終 diff に `codex review --base <base>` を回す（差分が大きく複数ファイルに跨る場合は省略しない）。
6. **最終 HEAD の証拠**: PR 本文の数値・チェックは**最終 HEAD で再計測**する。未実施に `[x]` を付けない。deferred は issue # 必須。全指摘 ID（P3 含む）の対応表を置く。

- **発火点**: `.agents/skills/review-pr/SKILL.md` §Step 5.2「変更の差分検証」（要求 ID `R-P1`、`tests/scripts/test_skill_record_verification.py` が発火行を pin。living doc の行番号は `check_declarations.py` の line-refs 規約で書けないため Step 名 + pin test で特定する） / ユーザーに見える挙動変更を含む PR の Pre-flight Step 4 後
- **非実施時の記録義務**: PR 本文に 1 行 `収束ゲート: 再現 <実測> / 差分検証 <旧vs新・層間一致・OS境界> / docs <更新先> / ID トリアージ <fixed|deferred(#)|won't-fix(理由)>` を置く（空欄・無記載は未実施扱い）
- **red 実証**: `tests/scripts/test_skill_record_verification.py` が `R-P1` の発火行を要求し、AGENTS.md と skill の両方から発火行を外すと red になる。宣言台帳は `docs/declaration-catalog.md` の `convergence-gate` 行。

#### Red Flags（収束の誤認）

- Codex / サブエージェントが指摘 0 件でも、再現条件・副作用・docs 同期・ID 振り分けは別軸として確認する
- テスト pass は修正の実証ではない（代理物のテストは無効）。既定値で直っても短い前後秒数・手動範囲で再発しうる
- コードとテストだけでは未完了（help / docs / CHANGELOG の同期が要る）。既存テストが通っても差分実測・層間一致・OS 実挙動を確認する
- 軽い指摘も ID を消さず fixed / deferred(#) / won't-fix(理由) のどれかに振る。新設した削除・上書きコードも boundary audit 対象
- 修正後は最終 diff に Codex を必ず回す（修正群そのものが新しい退行を生む）

### Iron Law と強制メカニズム

プロジェクト基本ルールの正は本ファイル (AGENTS.md) §Iron Law (6 条 + Red Flags 表)。強制メカニズムと hook を使わない運用での代替手順は [`docs/l2-workflow.md`](docs/l2-workflow.md) §強制メカニズム / §Zed 期の強制・継続機構 を参照する。

### Memory 活用 (ユーザー訂正の蓄積)

ユーザーが主エージェントの判断を訂正した場合、汎用知見として再利用すべき内容は `docs/knowledge/` への記録または本ファイル / 該当規約ドキュメントへの反映を検討する（詳細は [`docs/l2-workflow.md`](docs/l2-workflow.md) §Memory 階層化）。蓄積対象は優先度判定基準・ラベル振り分け基準・レビュー判断基準・bulk 操作の閾値/順序の訂正等。蓄積した基準を次セッション以降で読み返し、個別セッションの一時状態は計画文書 / TodoWrite に残す。

### バグ修正時の方針

バグ修正も機能追加・リファクタと同じ**変更収束ワークフロー（`impact-converge`）**を必須とする。「症状をとりあえず直す」だけで完了せず、以下の順で収束させる（#1236）:

1. **根本原因調査・類似箇所横展開 (`systematic-debugging` Phase 1-2)**: エラー再現・原因特定に加え、同種パターンの類似箇所を repo 横断で洗い出す
2. **影響確認と計画文書化 (`impact-converge` / `writing-plans`)**: コード・テスト・CI・ドキュメント・機械ガードへの波及を計画文書（小規模バグは最小 5 行の軽量変更メモ）に記録してから編集に入る
3. **再現テスト先行 (`test-driven-development`)**: 失敗する再現テストを書いて RED を確認してから最小限の修正で GREEN にする
4. **波及立ち戻り・収束 (`impact-converge` / `verification-before-completion`)**: 修正・テストで新たな波及が出たら計画文書へ立ち戻って追記してから追加修正し、未処理波及 0 件・全チェック実測 pass まで反復する（別レイヤーの独立設計が必要な場合のみ追加 issue 起票）

#### encoding boundary audit checklist (#656/#657/#662 教訓)

subprocess / IPC / OS API を介した encoding fix を行うときは、**以下 3 層をすべて audit** すること。1 層だけ fix すると別層で再発する。

1. **Python 側** (CLI / scripts): `subprocess.Popen(..., encoding=...)` / `sys.stdout.reconfigure(encoding='utf-8')` / `os.fsencode` / `Path` の Unicode 扱い
2. **Rust 側** (Tauri / `gui/src-tauri/`): `tokio::process::Command` の stdin/stdout encoding / `OsString` / `Path::to_string_lossy()` の `\u{FFFD}` 混入 / `serde_json::from_str` の BOM 拒否
3. **OS code page**: Windows なら `chcp 65001` 想定の動作 / cp932 環境での fallback / GitHub Actions runner (`pwsh` UTF-8 BOM-less 出力 vs PowerShell 5.1 BOM 付き)

実装 PR では各 fix が 3 層のうちどこを touch するか PR 本文に明示する。3 層に跨る fix は **Phase 分割の対象**になりうる (`docs/refactor-pattern.md`)。

#### `codex exec` 限定使用 (C4、spec O5 (b) 確定)

根本原因分析 / 類似バグ調査 phase で `codex` CLI の rescue を限定的に併用してよい。常用は禁止 (Codex review = tier 1 `codex` CLI review を優先)。詳細は §Codex 運用 §rescue を参照。

### 大規模 refactor の Phase 分割

単一 PR で実質対象ファイル数 > 30 または実質追加行数 > 1,000（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）を超えそうな変更は [`docs/refactor-pattern.md`](docs/refactor-pattern.md) §1 適用条件を確認し、Phase 分割を検討する。

## 用語 sweep 完全性 checklist (#1041/#1042 教訓)

repo 全域の用語 sweep（slash command の skill 名化、旧 path / 旧 filename の置換、主エージェント表記の反転、Codex invocation 契約の一本化、Claude Code plugin 旧表記の置換）を含む PR は、「まとめて置換」だけでは漏れる。

sweep の完全性は [`scripts/check_agent_migration_sweep.py`](scripts/check_agent_migration_sweep.py) が living doc (`.md` / `.sh` の doc / skill / shell script) の旧用語残存を検出し、CI job `doc-agent-migration-sweep` が gate する。本 checklist の対象は、この check が検出する **5 class** — slash command / 旧 path・旧 filename / 主エージェント=Claude 表記 / Codex 旧 invocation 契約 / Claude Code plugin 旧表記 — である。sweep は **「旧用語リスト更新 → sweep 前の実 tree で red を確認 → sweep → CI green で完全性を実証」** の順で行う。検出 class を追加する際は positive / negative 両 fixture を必須とし、list への語追加と同時に fixture を更新する（詳細は [`tests/scripts/test_check_agent_migration_sweep.py`](tests/scripts/test_check_agent_migration_sweep.py)、`docs/declaration-catalog.md` の `sweep-classes`）。

### 検査対象外 (SSoT は実装)

除外の正は `scripts/check_agent_migration_sweep.py` の `_SCAN_EXTS` / `_EXCLUDED_GLOBS` / `_SKIP_DIRS` であり、本節はその要約である。逸脱時は実装を正とする。

- **コードファイル** (`.py` / `.js` / `.ts` / `.tsx` / `.rs` / `.ps1` / `.yml` 等): 対象外。コードコメントの旧参照は #1076 で棚卸済み（2026-10 実測で残置 0 件。棚卸 #1044 は未参照ファイル削除が範囲でコードコメント修正を含まない）
- **履歴記録 / eval fixture**: `CHANGELOG.md` / `docs/superpowers/**` / `docs/archive/**` / `docs/audits/**` は当時の記録として対象外。`.agents/skills/**/eval/**` も遡及置換せず、skill の契約変更時のみ期待値を更新し、未更新の残置は追跡しない（#1044 で確定）
- **`gui/**`**: GUI ソースのため `.md` でも対象外 (screenshot-freshness 回避)
- **`build-cache/`**: Portable ZIP の build キャッシュ置き場 (`.gitignore` 済、#1066)。red 実証の一時展開先には使わず repo 外に置く

## destructive write boundary audit checklist (#930 教訓)

**発火条件**: 本 PR が**新設・変更した外部入力境界** (CLI option / metadata field / GUI 自由入力 / 環境変数) と、そこから**到達する不可逆操作** (上書き / 削除 / truncate) がある場合。既存境界の入力の扱いを変えただけでも発火する。[`docs/l2-workflow.md` §Step 4 の focus 導出手順](docs/l2-workflow.md) と**同じトリガー語で発火する対の規約**であり、片方を実施したら他方も実施する（経緯は `docs/knowledge/process-incident-notes.md`）。

新しい書込経路を足す / 既存の書込経路の入力を変えるときは、**以下 4 問すべてに答える**こと。1 問でも答えられないなら、その経路はまだ検査されていない。

1. **入力はどこから来るか** — argv (CLI option) / metadata field / GUI 自由入力 / 環境変数のどれか。**複数経路から来るなら全部挙げる**
2. **述語は「解決後の同一性」か、それとも「名前・文字列」か** — 書込先・削除対象を選ぶ判定が realpath / OID / content hash のような**解決後の同一性**に基づくか、名前一致・文字列前方一致に基づくか。後者なら、その名前が指す実体が意図した実体である保証を示す
3. **その同一性は書込対象どうしの間でも一意か** — 複数の対象が同じ書込先に解決しうるか。一意でないなら衝突時の挙動を示す
4. **失敗時に不可逆か** — truncate / 上書き / 削除を伴うか。伴うなら、失敗しても原本が残る順序 (temp へ書いてから `os.replace` 等) になっているか

**実装 PR（Standard 本文）では 4 問の答えを PR 本文に明示する。** 該当なしなら「新設・変更した外部入力境界なし」を 1 行書く（Fast-Track PR は外部入力境界の新設・変更を含まないことが適用条件のため、Fast-Track 宣言自体をもって本 1 行の個別記載は免除される）。

## プロセス規律（採用事項）

以下のプロセス規律を採用する。本 repo 固有の収束スキル（`impact-converge`）は `.agents/skills/` に配置し、外部基盤 5 スキル（`obra/superpowers` v7.1.0, MIT）は repo に登録せずユーザー環境の `~/.config/opencode/skills/` に配置して利用する（#1236）。

- **変更収束ループ (`impact-converge`)**: 影響確認 → 文書化（計画文書 / 最小 5 行変更メモ）→ 実装・テスト → 波及立ち戻り → 収束（SSoT: [`docs/l2-workflow.md`](docs/l2-workflow.md) §変更収束ワークフロー）
- **Systematic Debugging (`systematic-debugging`)**: バグ・テスト失敗時は Phase 1 根本原因調査を完了するまで修正案を書かない（3 回失敗で設計再考）
- **Plan & Execute (`writing-plans` / `executing-plans`)**: 変更前にファイル・インタフェース・テスト・波及ログを計画文書化し、段階実行する
- **TDD (`test-driven-development`)**: HARD-GATE を全面採用。Red-Green-Refactor (NO PRODUCTION CODE WITHOUT FAILING TEST FIRST) を遵守する
- **Verification (`verification-before-completion`)**: 完了・pass を主張する前に最新の作業ツリー（PR 作成時は最新 HEAD）で検証コマンドを実行し実測出力を確認する
- **Brainstorming**: creative work (新規 feature / 大きな設計変更 / refactor) 前に必ず行う
- **Code review**: `review-pr` と独立レビュー（Codex + [`docs/overview-review-guide.md`](docs/overview-review-guide.md)）で受け入れ条件・収束ゲート・波及収束を検証する
- **チェックアウト運用**: VS Code（WSL2 + Windows の二拠点併用）で各拠点とも linked worktree を作らず単一リポジトリのブランチ切替で開発する

## Codex 運用

Codex を Iron Law 3 / 5 と衝突しない形で workflow に統合する。設計原則: **Codex は adversarial second-opinion 専用、自身に独断 fix させない**。詳細 spec は [`docs/superpowers/specs/2026-05-17-v020-v021-retro-codex-integration-design.md`](docs/superpowers/specs/2026-05-17-v020-v021-retro-codex-integration-design.md) §4.3 / §7。

### review / adversarial-review (C2 / C3)

- 全 turn 自動の Stop-time review gate は **OFF のまま**保持し、代わりに `review-pr` (Step 5a) で**明示 invocation** する。Iron Law 6 Pre-flight Step 4 として Codex adversarial-review を必ず実行する（[`docs/l2-workflow.md` §PR 作成 Pre-flight](docs/l2-workflow.md#pr-作成-pre-flight-iron-law-6-サブ条)）
- **invocation path は 3-tier** (#795): **tier 1 (default) = `codex` CLI 直接呼び出し** (`codex review`) / tier 2 (fallback) = Codex CLI fail 時のみ主エージェントが直接レビュー + Codex fallback notice (C6) / tier 3 (escalation) = Idios が直接 invoke（[`docs/l2-workflow.md` §Step 4 の invocation path](docs/l2-workflow.md#step-4-の-invocation-path-3-tier795)）

### rescue (C4)

- `codex exec` は **root-cause 調査専用**（常用禁止）。rescue は agent からの invoke 可（3-tier の制約は review / adversarial-review のみ）。機能実装 / refactor / docs 改修等の default invocation は禁止
- 使う場合は rescue prompt に `<action_safety>` で「scope を超える finding → 独断 fix 禁止、BLOCKED 報告」を明記する。`--write` default のままだが、Codex が write する場合は staging のみ、commit / push は controller の明示指示後
- rescue 完了後、Idios に finding を提示し「本 PR 修正 / 別 issue / 無視」の 3 択を取る。`scope-guard` skill が Codex commit (`git log --author='codex\|Codex'`) を検査範囲に含める

### Token 枯渇時の fallback (C6)

Codex CLI が rate-limit / quota / network / auth 等で fail した場合、**レビューを実行している agent 自身**（主エージェント。`review-pr` が subagent として dispatch されている場合はその subagent）が直接レビューを fallback として実行する（別 subagent は spawn しない）。**fallback 実行時は skill report に「Codex fallback notice」を必須記載**する。詳細は [`docs/l2-workflow.md` §Codex fallback](docs/l2-workflow.md#codex-fallback-c6codex-token-枯渇--failure-時) を参照。

### subagent + Codex 直列構成 (C5)

大規模実装 / 重要 PR では fresh subagent 実装 → controller の reachability 確認 → Codex review → 主エージェント + Idios で triage の **4 stage 直列**で進める（`review-pr` 段階の deep-dive 用 optional flow）。詳細は [`docs/l2-workflow.md` §subagent + Codex 直列構成](docs/l2-workflow.md#subagent--codex-直列構成-c5) を参照。

## モデルルーティング（用途別モデル使い分け）

開発時のサブエージェント / レビューを用途別モデルへ振り分ける（実行時依存ではなく開発運用のみ）。主エージェントは高推論モデル、技術レビューは Codex、俯瞰レビューは別モデルまたは独立セッション（観点: [`docs/overview-review-guide.md`](docs/overview-review-guide.md)）。アドバイザリであり hook 強制はしない。

| 用途 | モデル / ツール | 呼び出し |
| --- | --- | --- |
| メイン（設計判断・複雑デバッグ・アーキ変更・新機能・統括） | 高推論モデル（DeepSeek V4 Pro / Gemini 等） | OpenCode / Zed 上の主エージェント |
| 低・中難度定型（検索/リネーム/フォーマット/テスト作成/定型 doc 更新） | 軽量モデル（DeepSeek V4 Flash 等） | `subagent` / `spawn_agent`（委譲先モデルは用途に応じて選定） |
| 技術レビュー・相談（バグ/セキュリティ/GPU fallback/encoding/adversarial） | Codex | `codex` CLI 直呼び（terminal 権限依存、§Codex 運用） |
| 全体レビュー・相談（設計方針/UX/ドキュメント整合/受け入れ条件妥当性/俯瞰） | 独立セッション / 別モデル（高推論モデル） | [`docs/overview-review-guide.md`](docs/overview-review-guide.md) の観点を渡して read-only で依頼 |

### 俯瞰レビューの推奨トリガー地点（原則。強制ではない）

- spec / design doc / 計画書の執筆完了後・ユーザーレビュー前、brainstorming で選択肢が割れたとき、受け入れ条件を新規策定した issue の起票前
- PR 作成時の CI ゲート起動条件（正は `.github/scripts/check-pr-checklist.js`、`docs/declaration-catalog.md` の `overview-review-launch-condition`）およびリリース Step 0a-2

### 俯瞰レビューと Codex の棲み分け

- **修正先が「コード/テスト diff」→ Codex**、**「文書・方針・プロセス」→ 俯瞰レビュー**。invariant / 不可逆操作に関わる spec は**両方**にかける
- **「俯瞰レビューを実施した」≠ Codex レビュー不要**。俯瞰レビュー一次通過を Codex 省略の口実にしない

### ビルトインエージェントとレビュー実行経路

- Zed の `spawn_agent` はモデル上書き不可で親（メイン）を継承する。OpenCode の `subagent` は既定で親を継承し、明示指示時のみ別モデルを指定する。委譲先モデルは用途に応じて手動選定する
- Codex は `codex` CLI を terminal から直呼びする（権限・導入が無い場合は Idios 手動 invoke または独立 fresh subagent / 主エージェント代行 + Codex fallback notice）。俯瞰レビューは別モデルまたは独立 fresh subagent に [`docs/overview-review-guide.md`](docs/overview-review-guide.md) の観点を渡して read-only で実施する
- skill 実行は主エージェントが `.agents/skills/*/SKILL.md` を read して追従する形。`Agent` subagent / `AskUserQuestion` は利用環境の等価物（`subagent` / `spawn_agent` / 散文 N 択の確認）で**読み替える**（skill 本文の tool 名は可搬性のため置換しない。択数・書式・停止条件は [`docs/l2-workflow.md`](docs/l2-workflow.md) §Zed 期の強制・継続機構 §AskUserQuestion の等価物 を参照）。Codex の起動可否は terminal 権限・CLI 導入有無に依存する

**fallback notice（記録義務、C6 同型）**: 別モデルまたは独立セッションが利用できず主エージェント自身が俯瞰レビューを代行した成果物には、以下を明示する。

> **俯瞰レビュー fallback notice**: 本成果物の俯瞰レビューは独立モデル不可のため主エージェント（<使用モデル>）が代行しました。重要変更は別モデル / 独立セッションでの再レビューを推奨します。

## AGENTS.md 継続改善

ユーザーから「AGENTS.md に追記して」等の指示があった場合、このファイルを即座に更新する。更新後は変更箇所をユーザーに報告する。

## GitHub Issue 作成ルール

詳細は [`docs/issue-policy.md`](docs/issue-policy.md) を参照する。

## PR 作成ルール

PR Pre-flight・規模別 2 段階本文（Fast-Track / Standard）・path 別自動チェック・実機検証 trigger・Self-Test Report 規約・PR 規約は [`docs/l2-workflow.md`](docs/l2-workflow.md) 各 § を参照する。Iron Law 6 (本ファイル §Iron Law) も参照。

## ユーザー指示の短縮記法

| 記法 | 展開 |
| --- | --- |
| `is<N>` | GitHub Issue #N を参照 |
| `pr<N>` | GitHub PR #N を参照 |
| `issue#<N>` | GitHub Issue #N を参照 |
| `PR#<N>` | GitHub PR #N を参照 |
