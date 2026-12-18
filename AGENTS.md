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
   - PR 作成前に変更ファイル path に応じた自動チェック (Python: `ruff check .` / `ruff format --check .` / `pyright --pythonpath <venv python>` / `pytest`、GUI: `npm run lint` / `typecheck` / `test` / `build` / `cargo check` / **`npm run test:mutation:status`**) を全 pass させる。「軽微だから skip」「Python のみだから GUI 側不要」は Red Flag (失敗パターン A 再発)
   - **`gui/src/**` / `gui/mutator.config.ts` 等を変えたときの mutation フロー** (順序厳守。CI job `mutation-baseline` が hard gate):
     1. `cd gui && npm run test:mutation` — **差分のみ 2 pass**（① `--since <前回計測時点の commit> --fail-on-survived` = 変更ソースのゲート / ② `--since … --include-test-changes` = テスト変更分も計測）を完走させる。**① で survivor が残ると exit 2 で止まり、台帳も更新されない**。**計測対象は commit 済みであること**（未コミットだと台帳は書かれない。台帳自身は未コミットで良い）
     2. ①で止まったら、その mutant を **1 件ずつトリアージ**する: (a) テストを追加して殺す / (b) デッドコードなら削除する (`--reporter simplify`) / (c) equivalent なら `npx mutator accept <key> --reason "..."` で理由付き記録（`reason` にはソース行番号を書かず関数名・条件式で書く。`gui/mutator.accepted.json` の `reason` にソース行番号が無いことは `tests/scripts/test_mutator_accepted_reasons.py` が検査する）。**未トリアージのまま放置しない**
     3. **台帳の更新は実装・修正が終わった PR マージ直前の最終コミット前に 1 回だけ行う**。修正途中は `--reporter` 付きの run（台帳を更新しない）で差分と gap を確認する。`--reporter` なしの run を ②まで通したら、更新された `gui/mutation-baseline.json` を最終コミットに含め、`npm run test:mutation:status` が `FRESH` であることを確認する
     4. **README スクリーンショットの再撮影も PR マージ直前の最終コミット前に 1 回だけ行う**。`scripts/check_screenshot_freshness.py` の対象 source に触れた PR は、修正途中では撮り直さず、最終盤で再撮影して `python3 scripts/check_screenshot_freshness.py --update` を実行する（詳細は [docs/testing-guide.md](docs/testing-guide.md) §README スクリーンショットの鮮度）

     **squash merge 後の新しいブランチでも、最初の変更より前に計測する必要はない** (#1179 / #1204): 前回計測の tree と `merge-base(HEAD, DEFAULT_SINCE)`（最新の `origin/develop-*` を自動解決、`MUTATION_BASE_REF` で上書き可）の内容が一致する祖先（調べるのはこの 1 点だけ）があれば、変更を commit してからで差分モードになる。条件は、この worktree の marker（`.mutator/full-run.json`）が有効・設定が一致・`DEFAULT_SINCE` の ref を fetch 済みであること（いずれかを欠くと full。未コミットのままだと `--plan` / `--reporter` は full になるので、`--reporter` で gaps を見るのも最初の commit の後に行う）

     **`--reporter` を明示した run（差分・full モードとも）は台帳を更新しない**（ゲートを挟まないため）。gaps を見るのは `--reporter` 付き、台帳を書くのは `--reporter` なしで回す。モード判定は `npm run test:mutation -- --plan` で実行前に確認できる

     **ゲートが掛かる run (#1179 / #1204)**: 差分モードに加え、**full モードでも先頭に `--since <基準> --fail-on-survived` のゲート pass を回す**（survivor が残れば exit 2 で台帳を書かず、full pass を回す前に止まる）。基準は (1) 履歴にある前回計測 commit、(2) 内容一致祖先（squash 後）、(3) 分岐点フォールバック（前進した `origin/develop-*` への rebase 等で (1)(2) が不成立でも `merge-base(HEAD, DEFAULT_SINCE)` が `HEAD` と異なれば `merge-base..HEAD` の自ブランチ変更分をゲート）の順で決める。既測定状態（台帳または marker あり）なのに (1)〜(3) のいずれも解決できない場合（ref 未 fetch / 最初の変更 commit 前 / 台帳破損等）は **fail-closed（exit 2）** で停止する。**ゲートなしで certify できるのは台帳も marker も無い本当の初回、または `MUTATION_ALLOW_UNGATED=1` を明示した場合のみ**で、理由を `--plan`・stderr・台帳 `gate` フィールドに残す。ゲートが数えるのは `Survived` だけで、`NoCoverage`（`not reached`）は対象外 — 変更ソースの NoCoverage は pass 1 のログの `not reached` 節と 1 file 計測の gap で拾う（正は [docs/testing-guide.md](docs/testing-guide.md) §実行モードの切り替え）

     手順の正は `docs/testing-guide.md` §「GUI mutation testing」§「変更したときのチェックリスト」。skill `mutation-test-loop` を使う場合は `--since` に `--include-test-changes` を足すこと（付けないとテスト変更だけの差分が 0 件になる）
   - ロジック変更 (`gpu_detector.py` / `audio/*.py` / `video/detector.py` / `gui/src-tauri/**` 等) を含む場合は、ユーザー (Idios) に実機検証 (GPU / audio / 長時間動画 / GUI Tauri 起動) を `AskUserQuestion` で依頼する。「mock テスト pass = 実機検証不要」は Red Flag (失敗パターン B 再発)
   - **GUI 評価は WSL headless GUI E2E を使う (Iron Law 6 GUI 条)**: `gui/src/**` / `gui/src-tauri/**` / `scripts/e2e/**` / `scripts/wsl-gui-e2e.sh` の変更評価では、mock / unit test や `npm run tauri dev` の目視だけで済ませず、実 Tauri バイナリを WebDriver で操作する `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`）を使う。変更した操作が既存 workflow に無ければシナリオを同 PR で拡張する。手順は `docs/wsl-gui-test.md`、運用は skill `gui-eval`。WSL 環境等で実行できない場合は 1 行で未実施理由を記録し、`AskUserQuestion` でユーザー (Idios) の実機検証へフォールバックする。「mock テスト pass = GUI 評価完了」は Red Flag
   - **PR 作成 Pre-flight (Step 1-4)**: **Step 1** base 同期 (`git fetch origin <base>`) と取り込み未済 commit (`git log HEAD..origin/<base>`) の変更ファイル交差確認 → **Step 2** 規模・スコープ事前検査 (`python3 scripts/check_scope.py --base origin/<base>`、実質対象ファイル数 > 30 または実質追加行数 > 1,000 の場合は PR 作成前に Phase 分割を検討し、承認済み大規模変更は `--allow-large` と承認理由を `Self-Test Report` に記録) → **Step 3** 変更 path 別のローカル自動チェック全 pass → **Step 4** Codex adversarial-review (focus は固定の例示から選ばず本 PR の diff から求める — 新設・変更した外部入力境界と不可逆操作の対応ペアを列挙して必ず含める。ペアがゼロならゼロと focus に明記する)。「コンフリクト出ないから OK」は Red Flag (`docs/l2-workflow.md` §「PR 作成 Pre-flight」 参照)
   - **PR 本文の規模別 2 段階規約**: 実質追加行数（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）が **150 行未満**で、外部入力境界・metadata スキーマ・CLI オプションの追加・変更を含まず、かつ俯瞰レビュー起動条件に該当しない小規模変更（50 行未満の軽微 doc 修正を含む）は **Fast-Track 定型本文（10〜15 行）**で提出できる（Fast-Track では `destructive write boundary audit` と `俯瞰レビュー` の記載を免除し、`計画・波及収束:`・`収束ゲート:`・`- Refs #...`・`CHANGELOG entry:`、および対象 path 変更時の `実機検証` / `GUI E2E` を記載する）。machine-verified は `[x]`、machine-unverifiable は plain bullet `-` で書き分ける (`docs/l2-workflow.md` §「Self-Test Report 規約」 / §「PR body 規約」 参照)

## Red Flags (この思考が浮かんだら STOP)

| 浮かんだ思考 | 現実 |
| --- | --- |
| 「軽微だから勝手に直してよい」 | Iron Law 3 違反。直接の波及なら計画文書へ追記、無関係なら別 issue に分ける |
| 「ついでにこれも修正しておこう」 | Iron Law 3 違反。影響範囲外の無計画な変更はスコープ外 |
| 「小さいバグ修正だからメモを書かずにすぐ直そう」 | 変更収束ワークフロー違反（S2）。コード・設定・バグ修正は最小 5 行の軽量変更メモ＋影響確認が必須（純粋な誤字修正のみ 1 行省略可） |
| 「波及した別ファイルも今の流れで直して記録は後で」 | 無記録修正は波及の追跡を壊す。先に計画文書（波及ログ）へ立ち戻ってから修正する (`impact-converge`) |
| 「ユーザー確認は冗長だろう」 | Iron Law 2 / 5 違反。独走パターン #399 の再発 |
| 「受け入れ条件は大体満たしてる」 | Iron Law 1 違反。「大体」は NG。逐条検証必須 |
| 「Closes を付ければ自動で閉じて便利」 | Iron Law 4 違反。手動クローズ厳守 |
| 「観察 (修正不要) とコメントしておこう」 | #399 B 違反。別 issue 起票 or escalate |
| 「ローカル lint 通ったから PR 出して大丈夫」 | Iron Law 6 違反。変更 path から必要 job を判定 (Python / GUI / installer / docs)。GUI 変更を含むなら `npm run lint` / `typecheck` / `test` / `build` / `cargo check` も実行 |
| 「mock テスト pass = 実機検証不要」 | Iron Law 6 違反。GPU / audio / 長時間動画 / GUI Tauri は mock 不可。該当 path 変更時は `AskUserQuestion` で依頼 |
| 「mock テスト pass = GUI 評価完了」「GUI は `npm run tauri dev` の目視だけでよい」 | Iron Law 6 違反。GUI 評価は `scripts/wsl-gui-e2e.sh`（実操作は `--workflow`、skill `gui-eval`）で行う。実行不能なら 1 行で未実施理由を記録し `AskUserQuestion` で実機検証依頼 |
| 「コンフリクト出ないから base 取り込み確認は不要」 | Iron Law 6 Pre-flight 違反。merge 可否と機能 regression は別軸。PR #627 Round 4 の失敗パターン C 再発 |
| 「30 ファイル / 1,000 行を超えたが 1 本の PR で出してしまおう」 | Iron Law 3 / Pre-flight 違反。PR 作成前に `scripts/check_scope.py --base` で検知し Phase 分割を検討する |
| 「(A) PR 内修正は PR が大きくなるから別 issue にしよう」 | レビュー摘出問題は原則 (A) PR 内追加修正 (`docs/l2-workflow.md` §「(A) PR 内修正優先 規約」)。サイズだけで (B) を選ばない |

詳細は `docs/l2-workflow.md` を参照。Iron Law が不明確な場合は先に l2-workflow.md を読むこと。

## プロジェクト概要

FF14 PvPコンテンツ「フロントライン」の長時間録画動画（OBS, MP4/MKV）から、試合単位の分割・ハイライト抽出・投稿価値の評価を段階的に自動化するCLIツール。

### 段階的アーキテクチャ

**コアレイヤー（L1〜L7）**

| レイヤー | 処理 | 技術 | 状態 |
| --- | --- | --- | --- |
| L1: 試合分割 | 暗転検知で試合単位に分割 | FFmpeg（検知+分割） | **リリース済み** (v0.1.0-preview 2026-04-17, v0.1.1 2026-04-20) |
| L2: 配布・統合 | GUI + ゼロ環境構築配布 | Tauri 2.x + React 19 + TS | **リリース済み** (v0.2.0 / v0.2.1) |
| L3: 配信形式対応 + 性能改善 | minimap 切抜き / masked (チャット欄画像マスク) 品質 / export 並列・ZIP size・detect 高速化 | OpenCV / template matching / NVENC・QSV・AMF / Tauri | **リリース済み** (v0.3.0) |
| L4 (former L3): メタデータ化 | 自プレイヤーの KO / ASSIST 発生をタイムスタンプ化（初期信号）＋**前後秒数を指定した切り抜き** | テンプレートマッチ（OpenCV の masked NCC）+ numpy（検出）/ FFmpeg（切り抜き、`clips`）（#1116 / #1118 / #1128 / #1130）。L6 / L7 の採用技術は未確定（#1046 で選定）。 | イベント抽出は実装済み（#1106 完了 2026-11-16）。切り抜きは CLI を PR #1130、GUI（ClipsScreen + プレビュー範囲確認）を #1131 Phase B2 で実装。リリースは 0.4.0 |
| L5: OBS プラグイン統合 | **要件: OBS 上で作業を完結できること**。現時点の第一候補は OBS プラグイン（既存 GUI / CLI は継続サポートで、置き換えではない） | **未確定**（#1107 で方式比較） | 未着手 |
| L6 (former L4): 価値評価 | 抽出イベントを rule-based でスコアリング（ML は精度検証後） | Python 純関数（`allaganeye/highlights/scoring.py`、#1049）。`metadata.highlights[]` を `events[]` と同じ write で書く | **実装済み**（0.4.0。rule-based。ML は精度検証後） |
| L7 (former L5): 自動編集 | **L6 の評価で価値の高いシーンを自動判別**して切り抜く（L4 の前後指定切り抜きの発展形だが**別物**。手動の前後秒数指定は L4 側） | FFmpeg（切り出し）+ Python の選択関数（`highlights/selection.py`、#135） | **実装済み**（0.4.0。`clips --rank/--top` + GUI スコア順 / 上位 N 件） |

**拡張レイヤー（L8、暫定）**

| レイヤー | 処理 | 状態 |
| --- | --- | --- |
| L8 (former L6): プライバシー・精密分割 | プレイヤー名ぼかし、再エンコード分割 | 計画中 |

> **レイヤー番号の変遷 (2026-11-10)**: L5（OBS プラグイン統合）を L4 と **2026-05-18〜11-10 の L5** の間に挿入した。これに伴い **2026-05-18〜11-10 の L5 → L6 / 同 L6 → L7 / 同 L7 → L8**。表中の `(former X)` は **2026-05-18 の L3 再定義より前**の番号で、挿入前の番号とも別系列である。**番号は処理順・リリース順を表さない**。リリース割当の正は [`docs/release-process.md`](docs/release-process.md) のバージョンマトリクス（**本表はリリース割当を持たない**）。
>
> **技術列について**: 「未確定」は **採用技術（ライブラリ・方式）** を指す。初期信号・初期スコアリングの方式は spec / ロードマップで確定済み。Tesseract / Whisper / ML / MoviePy を確定技術として書かない（採用は #1046 の選定で決める）。

**設計原則**: ツールの独立性・ポータビリティを保つため、Web 経由のサービスや大規模モデルをツールの実行時依存に含めない。AI（LLM）はツール自体の設計と評価にのみ用いる。動画編集・変換は FFmpeg/OpenCV 等のライブラリで実行する。ローカル ML（scikit-learn 等の軽量モデル）は信号処理・分類で必要に応じて使用してよい。

## コマンド

詳細は [`docs/testing-guide.md`](docs/testing-guide.md) を参照（GPU テスト間インターバル、サンプルデータ設定等）。CLI 構文は [`docs/cli-spec.md`](docs/cli-spec.md)、オプション組み合わせごとの出力仕様は [`docs/output-spec.md`](docs/output-spec.md) (#405 マトリクス v2)、CLI と GUI の全体構成・起動経路は [`docs/system-architecture.md`](docs/system-architecture.md) (#527) を参照。

> **配布物の起動経路**: Portable ZIP の `allaganeye.bat` 引数なしダブルクリック (v0.2.0+ #617) = GUI (`allaganeye-gui.exe`) 起動 / `allaganeye.bat <args>` = CLI 起動 / Tauri bundle の `allaganeye-gui.exe` 直接 = GUI 起動。**別 exe 方式** (#527 で確定)。

```bash
# テスト
pytest                          # 全テスト（slowマーカー除外）
pytest -m slow                  # 動画ファイル必要なテスト
pytest tests/test_detector.py   # 単体テスト

# Lint / 型チェック
ruff check .
ruff format --check .
# 型チェック。--pythonpath 必須 (素の pyright も python -m pyright も PATH の python を見るため false-red、#974)
# git 解決形にすると repo root / worktree の両方で効く (worktree に .venv は無い)
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python"          # WSL2 / Linux / macOS
pyright --pythonpath "$(dirname "$(git rev-parse --git-common-dir)")/.venv/Scripts/python.exe"  # Windows
bash scripts/check-markdownlint.sh   # markdownlint (CI と同 version で全 .md チェック、--fix で自動修正)
# violation の fix recipe / ignore pattern 規約は docs/markdownlint-guide.md を参照

# CLI
allaganeye detect <video_path>                          # 検知のみ (metadata.json 出力、#463)
allaganeye split --from-metadata <metadata.json>        # metadata.json から分割のみ (#463)
allaganeye split <video_path>           # 試合分割 (detect + split の一気通貫、後方互換)
allaganeye split <video_path> -o <dir>  # 出力先指定
allaganeye split <video_path> --gpu     # GPU アクセラレーション検知
allaganeye split <video_path> --workers 8  # ワーカー数指定
allaganeye split <video_path> --no-cache   # キャッシュ無視で再検知
allaganeye split <video_path> --no-audio   # 音声昇格の無効化フラグ（#327 で凍結、#865 で期限なし凍結が正式方針。常にスキップされ本フラグは無効）
allaganeye split <video_path> --quiet      # 進捗抑制（出力ファイルのみ）
allaganeye split <video_path> -v           # verbose（環境情報・パイプライン統計を表示、#336）
allaganeye --version                       # バージョン表示（短縮形: -V、#337）
allaganeye debug-brightness <video_path>   # フレーム輝度 CSV 出力
allaganeye minimap <metadata.json>                               # エリアマップ window 領域を提案（exit 4）
allaganeye minimap <metadata.json> --region X,Y,W,H [-o DIR]    # 指定領域で crop + H.264 encode
allaganeye export <metadata.json> -o <dir>                       # metadata から並列書き出し (#761、default codec=copy)
allaganeye export <metadata.json> -o <dir> --codec h264           # H.264 再エンコード（NVENC/QSV/AMF/libx264 を自動選択）
allaganeye indicators <metadata.json> [-o events.json] [--json]   # KO / ASSIST インジケータ検出 (#1106、0.1 秒刻み。indicator_layout を metadata に write-back)
allaganeye clips <metadata.json> [-o DIR] [--pre SEC] [--post SEC] [--gap SEC] [--rank] [--top N] [--window SEC]  # L4 イベントの前後を切り抜く。--rank/--top は L6 スコア順 (#135/#1050。既定 copy、--codec h264 で再エンコード)

# GUI (L2a Tauri、#483 で bootstrap)
# 詳細は docs/gui-development.md を参照
cd gui && npm install                   # 初回セットアップ
cd gui && npm run tauri dev             # dev ウィンドウ起動
cd gui && npm test                      # vitest 単体テスト
cd gui && npm run test:mutation         # mutation testing (初回 full / 以後差分。Node 24+、#1154)
cd gui && npm run test:mutation:status  # 前回の計測が今のソースに有効か (FRESH / STALE、CI と同じ判定)
cd gui && npm run lint                  # eslint
cd gui && npm run typecheck             # tsc --noEmit
cd gui && npm run build                 # vite build (gui/dist/ 生成)
cd gui/src-tauri && cargo check         # Rust 型/依存チェック
```

## 文章の書き方

会話での回答やドキュメントなど、日本語の文章を生成するときは次のルールに従う。

- ユーザーが意思を持って行うことは能動態、システムが自動で行うことは受動態で書く
  - 例: 「利用者が金額を確定する」「確定すると、差分が記録される」
- 体言止めは箇条書き以外で使わない
- 比喩的なビジネス表現を使わず、具体的に書く。何が重要なのか、何を変更するのかが明確に分かる表現にする
  - 使わない言葉: 「本丸」「肝」「目玉」「柱」
- 一般的な業務文書で常用しない言葉は使わず、簡潔な言葉で書く
  - 使わない言葉（かっこ内は言い換えの例）:
    - 「正本」（元になるデータ、基準になるファイル）
    - 「導出」（計算する、求める、〜をもとに作る）
    - 「表出」（見つかる、表に出る）
    - 「帰結」（結果）
    - 「所与」（決まっている、前提の）
    - 「毀損」（損なう、下げる）
    - 「逐条」（一件ずつ）
- 意味を推測させる表現は使わない
  - 抽象的な言葉で済ませず、何を、どうするのかを書く。抽象的な言葉の例: 「適切に」「効果的に」「様々な」「柔軟に」「しっかり」
  - 例: 「適切に設定する」ではなく「タイムアウトを30秒に設定する」と書く
  - 「重要です」と書くときは、何が起きるから重要なのかも書く
- 同じ内容を何度も書かない。同じ内容を書くのは、本文と要点のまとめの2回までにする
  - 書き出しで、質問や依頼の内容を言い直さない
  - 本文が短いときは、要点のまとめを書かない
  - 会話の前の回答や、文書の前の章で書いた内容はくり返さず、「前の回答で挙げた〜」のように参照する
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
| `cli.py` | Typer CLIエントリポイント。コマンドルーティング |
| `config.py` | 設定管理（検知閾値、出力パス等） |
| `exceptions.py` | エラークラス + exit code マッピング |
| `ffmpeg_path.py` | ffmpeg/ffprobe のパス自動検索（winget, Homebrew, PATH, 環境変数） |
| `system_info.py` | `-v` verbose ヘッダ用のハード情報取得 (#377) + GPU vendor probe (`probe_gpu_vendors`)。全 public helper は失敗しても例外を投げない。失敗時の戻り値は型ごとに異なり、`str` を返すスカラ helper (`get_cpu_info` / `get_gpu_info` / `get_memory_info` / `get_disk_info`) は `"(unavailable)"`、`list` を返す helper (`probe_gpu_vendors` / `get_gpu_info_lines`) は空リスト、`gpu_vendor_probe_warning` は `None` を返す |
| `integrity.py` | Portable ZIP 同梱物の整合性検査 (#668)。`integrity-manifest.json` を読み CLI `--version` で検証 (exit 7)。Rust 側 `gui/src-tauri/src/integrity.rs` が同ロジックをミラー |
| `metadata_types.py` | **自動生成** (`python scripts/codegen/generate.py`、#612)。`schemas/metadata.schema.json` から TypedDict を生成。手編集禁止 |
| `commands/split_matches.py` | split コマンドのオーケストレーション。タイムスタンプ表示・gap 検出・sample_interval 自動調整 |
| `commands/debug_brightness.py` | debug-brightness コマンド。フレーム輝度を CSV 出力（閾値チューニング用） |
| `video/probe.py` | ffprobe でメタデータ取得（解像度、fps、長さ） |
| `video/detector.py` | チャンク分割デコードで暗転検知、試合境界抽出（CPU モード、#214 以降）。Pass 2 の精密計測のみ per-frame `-ss` プローブを使う |
| `video/gpu_detector.py` | GPU アクセラレーション検知（チャンク並列デコード） |
| `video/capture_region.py` | 検出 ROI（`CaptureRegion`）の解決。scorebar 帯 anchor の多フレーム consensus（`detect_scorebar_band_region` / `consensus_scorebar_localization`）/ FULL_FRAME 縮退。`--vtuber` gate 内でのみ有効（L3 Phase 1）。`localize_scorebar_at_anchor`（anchor ±60px 帯 + x-IoU gate、per-video v2 相当、#822）は masked fallback の at-anchor presence primitive として共用。検出 subsystem の現状 map は [docs/detection-map.md](docs/detection-map.md)。解決結果は metadata.json `capture_regions` に永続化 (#810、RegionTimeline serialize 形 + 縮退 provenance) |
| `video/presence.py` | presence（scorebar 在/不在）ベースの試合検出エンジン + GT 突合ハーネス基盤（L3 Phase 1。2 信号 fusion 再アーキ spec 参照） |
| `video/vtuber_timeline.py` | VTuber presence x motion timeline 検出 V0-V4。`--vtuber` gate 内でのみ動作（OBS/masked path は非接触）。V0 anchor 解決 / V1 全域 10s stride scan / V2 rolling-window 粗 segmentation / V3 gap merge 裁定 + blackout-peek override + 境界 snap / V4 segment 検証。縮退 4 trigger（anchor 失敗 / UNKNOWN 過半 / V2 空 / V4 が全 segment を drop）で従来 band-crop path へ fall back。詳細 spec: [docs/superpowers/specs/2026-07-17-vtuber-timeline-detection-design.md](docs/superpowers/specs/2026-07-17-vtuber-timeline-detection-design.md) |
| `video/probe_state.py` | probe 失敗縮退の統一契約型（`PresenceState` tri-state / `PresenceSample` / `ProbeFailurePolicy`、#824）。presence / capture_region / scorebar / detector から import される中立 module（circular import 回避） |
| `video/indicators.py` | KO / ASSIST インジケータ検出（L4 信号抽出、#1106 作業項目 2–3）。常時表示の戦意値ゲージの**バー左キャップ**をアンカーに、複数フレームの合意（同一位置 + 同一スケール）で動画ごとにスケールと位置を解決し、バンド内を **グリフ画素だけの masked NCC** で `K.O.!!` → ko / `ASSISTED!` → assist / それ以外（`BOOSTED!` 等）→ 無視 の 3 分岐にする。`layout_to_payload` / `layout_from_payload` が metadata 永続化形（正規化座標）を担う。`event_to_payload` が L4 イベントの wire 形（`$defs/HighlightEvent`、#127）を担う。同梱テンプレートは `video/refs/indicators.npz`。実測の正は [docs/superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md](docs/superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md) §7。CLI 表面は `commands/indicators.py`、イベント形式の設計は [docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md](docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md) |
| `video/frames.py` | 逐次グレースケールフレーム読み出し (#1106)。ffmpeg の rawvideo パイプで指定 fps のフレームを stream する（`indicators` コマンド専用。detector のチャンク並列デコーダとは別物）。`-ss` は `-i` の前 / `-t` は `-i` の後という**引数順序に依存**するため、順序は `tests/test_indicators_frames.py` が pin している |
| `video/scorebar.py` | スコアバーフィルタリング（暗転分類・試合内/非FL判定）+ 音声昇格。masked path では `_presence_at_anchor_from_raw`（at-anchor tri-state）を使い、分類規則を変更（in_match 全除去 / non_fl keep）。masked fallback の 2 層構成（Layer 1 anchor 解決 + Layer 2 segment 検証）は [#822 spec](docs/superpowers/specs/2026-07-11-issue-822-masked-oversplit-anchor-design.md) および [docs/detection-map.md](docs/detection-map.md) §5.4 を参照 |
| `video/splitter.py` | FFmpeg で動画分割（-c copy） |
| `export/encoder.py` | H.264 エンコーダ選択ロジック (#761)。GUI Rust 側から移植し CLI / GUI で単一の正を共有 |
| `export/nvenc_probe.py` | SKU テーブルによる NVENC 物理エンジン数の推定 (#761)。live な `nvidia-smi` probe は不採用 |
| `export/pool.py` | 並列 export オーケストレータ (#761)。`ThreadPoolExecutor` で N ワーカーを起動し、`cancel_event` で in-flight ffmpeg を kill |
| `export/paths.py` | 書き出しパスの共通ヘルパ (#1229)。長い Windows パスの `\\?\` 変換 (`os_path`) / 確認用の解決 (`resolve_for_check`) / OSError 表示の `\\?\` 除去 (`display_os_error`) / パス長・不正文字の注釈 (`path_error_note`)。書き出し・事前確認・ロック検査のすべてが同じ変換を通るよう集約する |
| `export/clips.py` | L4 イベントから切り抜きクリップを計画する純関数 (#135 / #1050 Phase A)。近接イベントの束ね（`--gap`）/ 前後マージン（`--pre` / `--post`）/ 試合区間へのクランプを担い、ffmpeg は呼ばない。設計の正は [docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md](docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md) と同じ `events[]` |
| `export/ffmpeg_runner.py` | 単一 match の ffmpeg 起動 + libx264 fallback retry (#761)。NVDEC/NVENC 失敗パターン検知は `_nvenc_decode_stage_failure` (#791 / #899) |
| `highlights/scoring.py` | L6 価値評価 (#1049)。`events[]` の KO / ASSIST を時間窓（既定 ±10 秒、`window_seconds` で変更可）でストリークに束ね、重み付き長さ（KO > ASSIST）+ 密度で 0..1 にスコア化する純関数。束ねは `match_index` ごとに分ける。設計と GT 検証（Spearman / 上限 / 限界）は [docs/superpowers/specs/2026-11-25-l6-streak-scoring-design.md](docs/superpowers/specs/2026-11-25-l6-streak-scoring-design.md)。GT 裁定用のコンタクトシート生成は `scripts/highlights_gt_sheets.py`（dev 専用、`output/` は gitignore） |
| `highlights/selection.py` | L7 のスコア駆動選択 (#135)。`events[]` から `highlights[]` を作る純関数、preserve sanitizer、クリップのスコア降順並べ替え / 上位 N 件 (`rank_clips`)。I/O を持たない。設計は [docs/superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md](docs/superpowers/specs/2026-12-12-l7-scored-highlight-selection-design.md) |
| `export/schema.py` | stdout JSON Lines の wire protocol dataclass (#761)。Rust `start_export` が `ExportProgress` イベントへ変換 |
| `export/wire.py` | thread-safe な stdout JSON Lines emitter (#761)。`threading.Lock` で 1 行 emit の原子性を保証 |
| `audio/extract.py` | ffmpeg で音声 PCM 抽出 |
| `audio/features.py` | log-mel スペクトログラム計算と保存 |
| `audio/matcher.py` | 参照 BGM と target の相互相関で peak 検出 |
| `audio/scan.py` | 動画全域を走査して Fanfare ピークを返す |
| `audio/refs/` | 同梱参照特徴量（`fanfare.npz` / `war_room.npz`、#306） |
| `commands/detect.py` | detect コマンド。検知のみ実行し metadata.json を出力 (#463) |
| `commands/minimap.py` | minimap コマンド。提案モード（領域検出・表示、exit 4）/ crop モード（`--region` 指定、H.264 encode + metadata write-back、#481） |
| `commands/export.py` | export コマンド (#761)。metadata.json (positional または `--stdin`) を読み、エンコーダスロットを列挙して並列 export を実行。`--json` で JSON Lines 進捗を emit |
| `commands/indicators.py` | indicators コマンド (#1106 作業項目 9)。metadata.json を読み、試合区間内のフレームで探索領域をキャリブレーション (またはキャッシュを再利用) し、0.1 秒刻みで KO / ASSIST を検出して出力する。`indicator_layout` とイベント列 (`events`、#127) を metadata に write-back（`--expected-mtime` CAS 対応）。人間向け summary の時刻は `hh:mm:ss` |
| `commands/clips.py` | clips コマンド (#135 / #1050 Phase A)。`metadata.json` の `events[]` から前後マージン付きクリップを計画し、`export_matches` を再利用して書き出す（既定 `--codec copy`、`--codec h264` で再エンコード）。`--json` は `export` と同じ wire 形状（`match_index` = クリップ番号） |
| `commands/encoder_slots.py` | 隠しコマンド `encoder-slots` (#761)。GUI Tauri `enumerate_h264_encoders` が subprocess で呼び、EncoderSlot 一覧を JSON で返す |
| `video/areamap.py` | エリアマップ window の seed 検出 + per-match consensus（`resolve_match_regions`）。cv2 は lazy import（opencv 未インストール環境でも import 失敗しない）。提案モード専用 (#481) |
| `detection/` | 検知パイプラインの共有ヘルパ (#463)。`format.py` (フォーマッタ) / `metadata_writer.py` (atomic read/write) / `migrations.py` (`schema_version` 検証 + 前方 migration、#515) / `progress_emitter.py` (`--progress-format json` の JSON Lines emitter、#569) / `warnings.py` (metadata `warnings` の payload scaffold、#518) |
| `tools/regen_audio_refs.py` | 同梱参照特徴量 (`audio/refs/*.npz`) をメンテナ手元の録画から再生成する開発用スクリプト |
| `gui/` | L2a Tauri GUI (React 19 + TS + Vite + Zustand + zod)。`#483` で bootstrap、`#463` で data 層、`#464` で画面骨格 + CSS Modules、`#516` で `[元に戻す]` 機能、`#514` で排他管理 (mtime 検知 + ConflictModal)、`#587` で a11y polish (focus trap / Escape / DisabledTooltip / jest-axe)、`#893` で minimap crop GUI 統合 (MinimapScreen + `start_minimap` Tauri command、GUI 完結)。詳細は [docs/gui-development.md](docs/gui-development.md) / [docs/design/README.md](docs/design/README.md) / [docs/ui-architecture.md](docs/ui-architecture.md) / [docs/ui-interaction-spec.md](docs/ui-interaction-spec.md) (#590, UI 部品ごとの操作 → 状態遷移 / store mutation / 例外処理) / [docs/a11y-policy.md](docs/a11y-policy.md) (#587, screen reader scope / キーボード全機能 / focus visible 等) |
| `gui/src/screens/` | 8 画面 (drop / detecting / complete / preview / export / minimap / indicators / clips) + phase reducer。#464 で追加、#893 で MinimapScreen 追加（minimap crop GUI 統合、drag-select + 数値入力 + 自動検出 + 進捗表示）、#1106 Phase 2 で IndicatorsScreen 追加（KO / ASSIST 検出 + 探索領域の手動指定 fallback + preview へのシーク引き渡し）、#1131 Phase B2 で ClipsScreen 追加（KO / ASSIST の前後秒数を指定した 1 件ずつの切り抜き / スコア上位 N 件の一括切り抜き + clipRange 経由の preview 範囲確認） |
| `gui/src/components/` | 共通 UI コンポーネント (AllaganCorner / AllaganFrame / AllaganSigil / StateSwitcher / BrightnessTimeline / FrameStrip / MatchThumb / RestoreButton / SampleModeBanner / ConflictModal / DraftRestoreModal / ErrorModal / DisabledTooltip 等)。#464 で追加、#633 で sample mode 全画面 read-only。カスタム title bar は不採用 (prototype の `WindowChrome` は未実装。Windows-only #451 のため Tauri ネイティブ title bar に一本化 — 正は [docs/ui-architecture.md](docs/ui-architecture.md) §コンポーネント階層) |
| `gui/src/state/` | Zustand store (`appStateStore` = screen + selection + detectionParams + `pendingSeekSeconds` + `clipRange` / `metadataStore` = load/apply/restore/loadSample / `indicatorsStore` = indicators の実行状態 #1106 / `clipsStore` = clips の実行状態 #1131 / `recentStore` = `<install dir>/recent.json` 履歴 #571 + PR #655 Round 2 で exe ディレクトリ配置に変更) |
| `gui/src/styles/tokens.css` | `aetherTheme` の CSS 変数定義 (#464 で追加) |
| `gui/src/styles/path-display.module.css` | 画面横断のファイルパス表示 CSS Module (`.pathDisplay` container / `.pathSecondary` parent dir 行 RTL ellipsis truncate)、#676 で追加 (`docs/ui-interaction-spec.md §1.6` 参照) |
| `gui/src/utils/path.ts` | Windows / POSIX path 操作 utility。`stripExtendedPathPrefix` (Windows `\\?\` prefix 除去) / `joinPath` (OS-appropriate separator) / `splitPath` (fileName + parentDir 分解、#676 で追加) |
| `gui/src-tauri/` | Tauri 2 Rust バックエンド。**command 一覧の正は [`docs/tauri-commands.md`](docs/tauri-commands.md)** (本表では列挙しない)。axum/tower-http による動画配信は #465 で実装。`start_export` は Python subprocess を起動して JSON Lines で進捗を受け取り、`enumerate_h264_encoders` は GPU SKU table から利用可能エンコーダスロット一覧を返す (#761)。`start_minimap` は `allaganeye minimap` subprocess を起動し `minimap-progress` イベントで進捗を emit する (#893)。GUI → CLI 呼び出し口と argv の正は [`docs/system-architecture.md`](docs/system-architecture.md) §2.3 |

### 検知アルゴリズム（detector.py）

**Pass 1: 粗いスキャン**

1. `duration_hint` から `sample_interval` 秒間隔のタイムスタンプを生成（長時間動画は自動で 2-3s に調整）
2. 動画をチャンクに分割し、各チャンクをそれぞれ 1 プロセスの ffmpeg で dual seek + `select='not(mod(n,N))'` filter によりデコード。フレームは 320x180 grayscale (#214 / #576)
3. `ThreadPoolExecutor` で並列実行。チャンク数は `_scan_cpu`、ワーカー数上限は `_resolve_workers` が解決する (正: `allaganeye/video/detector.py`)
4. 各フレームの平均輝度が `blackout_threshold` 以下なら暗転と判定
5. 連続する暗転フレームを `_group_blackout_regions()` で blackout region にマージ

**transition expansion**
6. 各暗転領域の前後で brightness < 55（`_TRANSITION_THRESHOLD`）のフレームが連続する区間を暗転領域に含めて拡張

**Pass 2: 精密計測**
7. 各暗転候補の ±5s を 0.25s 間隔で再プローブし、正確な持続時間を計測

**スコアバーフィルタリング**（`src_resolution` 提供時、CLIのデフォルトパス）
8. `filter_blackouts_with_scorebar()` で各暗転領域の前後フレームのスコアバー有無を判定し、暗転を分類（`match_boundary` / `in_match` / `non_fl`）。V2 検出 (`_has_scorebar_v2`) は 1920x1080 リサイズ後に **two-path OR semantics** で GC 紋章 3 点 AND 判定 (#307, #522): **Primary=absolute `_EMBLEM_POSITIONS`** (pre-#522 validated)、**Rescue=dynamic span (`_find_scorebar_horizontal_range`) + `_EMBLEM_RELATIVE_POSITIONS` 相対比**。Primary pass で short-circuit、両 path fail で False。`raw_rgb` None / opencv 未インストール時のみ None → V1 (`_has_scorebar`, channel-std + edge) フォールバック。1080p OBS validated set の挙動を完全保持しつつ 4K Game DVR の HUD スケール差異は Rescue で救済
9. `non_fl`（非FL暗転）と短い `in_match`（試合内暗転）を除外。隣接する `match_boundary` ペア間の短いギャップをマージ

**音声昇格**（#288。**期限を定めない凍結が正式方針**（#865、2026-08-26 確定）: `AUDIO_FROZEN=True` のため `--no-audio` の値に関わらずスキャンは常にスキップされ、verbose では `audio=frozen` と表示される #384。以下は解凍時の挙動）

> **凍結継続の決着**（#865）: 「解凍 / Q3 手順での撤去 / 凍結継続」の 3 択を比較したうえで**凍結継続**を選んだ。凍結中の実行時コストはゼロ（スキャンは無条件スキップ、`--no-audio` は無効、verbose 表示のみ）である一方、撤去は patch release で CLI 表面（`--no-audio`）と `scipy` 依存を落とす破壊的変更になる。**再評価の期日は設けない**。次の自然な契機は二信号検出の再アーキで、その帰趨が複合信号統合（下記 (B) 条件）の要否を決める。解凍時の検討材料は `allaganeye/audio/__init__.py` の `AUDIO_FROZEN` 付近に集約してある（根拠 issue #327 が closed で、open issue の台帳から辿れないため）。撤去する場合の 3 手順は同ファイル冒頭 docstring に記載。

- `audio/scan.py` で動画全域の音声から Fanfare ピーク（log-mel 相関 sim ≥ 0.65）を抽出
- `in_match` 分類された暗転のうち、暗転終了後 0-60s 以内に Fanfare ピークがあるものを `match_boundary` に昇格
- スコアバー残像で誤分類された試合境界（例: 2026-04-08 57:53）を救済
- 既知の制約: Fanfare は試合中にも弱いピーク（sim 0.65-0.75）を出すため、本条件のみでは偽陽性が混入しうる。WR 参照は #306 で同梱済み（`war_room.npz`）。解凍時に WR→Fanfare 間隔による (B) 条件を追加して偽陽性を除去する計画（解凍の可否は #865 で「期限なし凍結」に決着済み。上記 blockquote を参照）

**フィルタリング・抽出**
10. `min(min_blackout_duration, _REFINED_MIN_BLACKOUT)` 未満の短い暗転を除外（リスポーン暗転の誤判定防止）
11. blackout region 間の非暗転区間を試合セグメントとして抽出（暗転内パディング付き）

**検出の動作確認済み環境と制限事項**

- 動作確認済み: ハイスペック PC（高速 SSD、高性能 GPU）での OBS 録画。試合間暗転 2-5 秒程度
- 未検証: 低スペック環境でローディング画面が長い（10 秒超）ケース
- 既知の制限: ローディング画面が純粋な黒画面でなく UI 要素（スピナー、ロゴ等）を含む場合、brightness が 15-55 の範囲で変動し暗転が分断されることがある。分断された各区間が `min_blackout_duration` 未満になると試合境界を検出できない
- 解消済みの制限 (legacy fps filter path、#576 で構造的対策 → #864 で撤去): ffmpeg `fps` filter のフレーム選択は version 依存で、8.1 で output PTS と実フレーム内容に最大 ~1.1s のオフセットが発生する事例あり (#575)。現行 path (`-vf select='not(mod(n,N))'` + dual seek、frame-index ベース) は ffmpeg version 非依存。v0.3.0 で transitional な env var rollback を残していたが #864 で legacy path ごと撤去したため、**現在 fps filter 経路は存在しない** (fps metadata が 解決できない場合は縮退せず `VideoProcessingError`。`probe` が `fps <= 0` を hard fail するため production 経路では到達しない)。検証データは [`docs/video-processing.md`](docs/video-processing.md) §「ffmpeg fps filter の version 依存制約」を参照
- post-match trailing の扱い ([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) 段階2 Phase 1 で default path 非破壊化済): 試合終了後の trailing (lobby/city) は `_flag_post_match_trailing` (#797 の不可逆削除を置換) が **scorebar 不在を根拠に `post_match: true` フラグ付与**するのみで、削除はしない。default split (MP4) からは除外しつつ metadata には保持する (detect / split --from-metadata / export 全経路でフラグ保持 + MP4 除外)。これにより「scorebar FN 環境 (未対応 HUD layout / 4K Game DVR 等) で実試合の trailing を silent に削除しうる」という旧 silent-loss リスクは構造的に消滅した (削除という不可逆操作自体が存在しない)。視覚 UX (badge/dimming + ExportScreen non-selectable row) も Phase 2 で実装済み (#805 完結: CompleteScreen/PreviewScreen badge + ExportScreen 選択不可 + 常時 `—` mark)

**GPU モード** (`--gpu`)

- CPU モードの Pass 1 を GPU チャンク並列デコードで代替（`gpu_detector.py`）
- 動画を N チャンク（短動画は `min(cpu_count, 16)`、長動画は `_TARGET_CHUNK_WALL_SECS=90s` を目安に `_MAX_CHUNKS=32` まで細分化 / #437）に分割し、各チャンクで長寿命の ffmpeg プロセスを vendor 別 hwaccel (`-hwaccel <name>` (+ 必要なら `-hwaccel_output_format`) + `-c:v <decoder>`、vendor が解決できない場合のみ `-hwaccel auto`) + dual seek + `select='not(mod(n,N))'` フィルタで起動 (正: [`docs/video-processing.md`](docs/video-processing.md) §GPU アクセラレーション)
- ffmpeg 並列上限は `max_parallel = min(cpu_count, 16)` で固定、長動画では chunks > max_parallel となり wave 実行（chunk 完了ごとにラベル更新頻度を確保）
- GPU 初期化コストを分散し、1プロセスあたり多数フレームをデコードすることで効率化
- Pass 1 以降の処理（transition expansion, Pass 2, フィルタリング）は CPU/GPU 共通
- GPU 利用不可時は自動で CPU モードにフォールバック
- vendor 自動選択 (#546 / #553 / #550 / #582): `allaganeye.system_info.probe_gpu_vendors()` で検出した GPU から `_VENDOR_PREFERENCE = ("nvidia", "amd", "intel")` 順で選択。実装済み vendor は NVIDIA (cuvid, #546) / AMD (d3d11va + hwdownload, #553) / Intel (QSV + hwdownload, #550 h264/hevc/av1 + #582 vp9) の 3 つ。default (auto) は NVIDIA > AMD > Intel の preference 順で実装済み vendor を選ぶ
- Windows の GPU 列挙は `wmic` を第一候補とし、`wmic` 非搭載環境 (Windows 11 24H2 以降で既定削除) では PowerShell `Get-CimInstance Win32_VideoController` にフォールバックする (#860)。両方失敗した場合は vendor 検出なし = CPU モードに縮退する
- probe 結果は metadata.json `system_info` フィールドに記録され (#591)、GUI export 画面が H.264 再エンコードのエンコーダ選択 (NVENC / QSV / AMF / libx264 fallback) に使う。`--no-gpu` 指定時でも probe は実行し `gpu_vendors_available` を埋めるが、`gpu_vendor_used` は `null` になる
- GUI export の H.264 再エンコード (#761): GUI 書き出し開始時に `start_export` Tauri コマンドへ単発 invoke → Python subprocess が `enumerate_h264_encoders` で決定した N スロット分の ffmpeg を pool 並列で spawn。GPU 初期化失敗 (NVENC `No NVENC capable devices found` 等) は Python 側で検知して libx264 で 1 回 retry し、`stage="fallback"` の `export-progress` イベントを emit (フロントエンドが per-match notice 表示)
- NVENC 選択時は NVDEC zero-copy decode 経路 (`-hwaccel cuda -hwaccel_output_format cuda` を `-i` の前に挿入、#791)。NVENC encoder init failure に加え NVDEC decode-stage 失敗 (CUDA dynamic load / device creation / decoder device setup / `cuvidCreateDecoder` / `hwaccel transfer data failed` 等) も libx264 fallback の trigger 対象 (`_GPU_ENCODER_FAILURE_PATTERNS[NVENC]` 計 14 pattern = encoder-init 3 + NVDEC 11 を 3 layer 構成: Layer 1 CUDA dynamic load 2 / Layer 2 device creation・setup 5 / Layer 3 decoder・transfer 4)。QSV/AMF 側の decode hwaccel は #762 で実機検証込みで wire 予定 (現状 `_DECODE_HWACCEL_ARGS` で `()` no-op)
- minimap crop 等 `-vf crop` フィルタ有りの NVENC 経路は zero-copy が使えない (GPU frame を CPU crop に渡せない) ため、#899 で `-hwaccel cuda` 単独 (auto-download) で NVDEC decode + CPU crop + NVENC encode する。fallback は 3-tier: NVDEC decode 段失敗 → software decode + NVENC (silent、fallback_cb 呼ばない) → NVENC encode 失敗 → libx264。`_DECODE_HWACCEL_ARGS_FILTERED` / `_nvenc_decode_stage_failure` (`allaganeye/export/ffmpeg_runner.py`)。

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
| 130 | SIGINT (Ctrl+C) によるキャンセル。`export` (#761) / `minimap` crop (#481) が並列処理の中断時に返す |

> コマンド別の詳細 (どのコマンドがどのコードを返すか) は [`docs/cli-spec.md`](docs/cli-spec.md) の各コマンド §Exit Codes を参照。

### 外部依存

- **ffmpeg / ffprobe**: 4.1 以上。PATH、`ALLAGANEYE_FFMPEG` 環境変数、または OS 別既知パスから自動検索（`allaganeye/ffmpeg_path.py`）。配布版・開発環境ともに LGPLv3 版 (BtbN FFmpeg-Builds `win64-lgpl-shared`、libdav1d 入り) の使用を推奨 (#508)
  - Windows: `ALLAGANEYE_FFMPEG` で BtbN LGPL ビルドを指定する運用を推奨。既存 winget (`Gyan.FFmpeg`, GPL) のインストール先も後方互換で自動検索される
  - macOS: Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`) を自動検索
- **Python パッケージ**: numpy, typer, click, scipy, opencv-python-headless（scorebar V2 検出で使用 #307）。click は `allaganeye/cli.py` / `commands/split_matches.py` / tests が直接 import するため明示依存として宣言し、`typer<0.25` / `click<8.4` に pin している (#808)
- **配布・対応プラットフォーム**: エンドユーザー向け配布・サポート対象は **Windows のみ**（Portable ZIP / 実動画動作確認済み）。macOS は未検証。開発自体は **WSL2 (日常開発・GUI E2E・mutation testing) + Windows (重い実動画テスト・L5 OBS プラグイン・Windows 固有実機検証)** の二拠点並列運用で行う（責務分担の正: [`docs/l2-workflow.md` §二拠点並列開発](docs/l2-workflow.md#二拠点並列開発-wsl2--windows)）

### 動画サンプルデータ

テスト・開発用の動画（`slow` マーカー付きテスト、40 ファイル・約 622 GB）は **Windows 側 clone のリポジトリ直下 `test-data/`** に集約してある（`.gitignore` 済み、コミットしない）。テストは未設定でも `test-data/` を既定のルートとして使い、環境変数 `ALLAGANEYE_SAMPLE_VIDEO_DIR` で上書きできる（WSL2 側の日常開発では unit test のみ回し、`/mnt/e` 経由の長時間 slow テストは行わない。詳細は [`docs/l2-workflow.md` §二拠点並列開発](docs/l2-workflow.md#二拠点並列開発-wsl2--windows)）。

```bash
# Windows（既定のまま test-data/ を使うなら設定不要）
set ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data

# Linux / macOS
export ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data
```

- OBS 長時間録画: `test-data/obs-YYYYMMDD.mkv`（30-80GB、複数試合を含む）
- 手動で試合分割済みの MP4: `test-data/obs-YYYYMMDD_N.mp4`
- `test-data/` が無い場合（WSL2 側 clone / CI）、`sample_video_dir` fixture を使うテスト（`slow` マーカー）はスキップされる
- VTuber/masked 系 slow テスト用 VOD は `test-data/vtuber-*.mp4` / `test-data/masked-*.mkv`（`ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER` / `ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA` の既定も `test-data/`）、音声 primary は `test-data/audio-20260408.mkv`（`ALLAGANEYE_AUDIO_TEST_VIDEO` の既定）。詳細と WSL2 エージェント向けの注意は [`docs/testing-guide.md`](docs/testing-guide.md) §サンプル動画データの設定

## Portable ZIP 哲学

ツール側はユーザー環境を変更しない。ファイル関連付け / レジストリ / PATH / 自動起動登録は提案禁止。展開 = インストール、削除 = アンインストール の Portable ZIP 哲学を維持する (2026-04-27 ユーザー方針確定)。

## 外部依存の版固定規約

> §アーキテクチャ §外部依存 (runtime deps: ffmpeg / Python pkg / platforms) とは別。本 § は **版を固定するルール** (DL URL / 依存 manifest / constraints)。

外部依存 (Python / npm / cargo / OS binary tarball 等) は版を固定する。(a) DL コードは **immutable URL** で pin する (b) 依存 manifest は**上限を付ける** (c) 再現が要る版は **exact pin** する。詳細・受け入れ可能ソース・禁止パターン・検証手順は [`docs/l2-workflow.md` §外部依存規約](docs/l2-workflow.md#外部依存規約-649651703721-教訓) を参照。

Python 依存は 2 層構成 (#916)。`pyproject.toml` = **外部への互換範囲の宣言** (上限必須)、`constraints.txt` = **repo 内の再現環境** の exact pin。範囲指定は「範囲内の最新」に解決されるので再現にはならない (`>=4.8,<5` は実測で 4.14.0.94 に解決する)。`pip install` を足すときは `-c constraints.txt` を必ず付ける。

代表事例: get-pip.py SHA pin (#649→#651→#703)、BtbN FFmpeg monthly snapshot (#721)、cv2 の 4.x 固定 + baseline provenance の exact pin (#916)。

## セキュリティ検査（allaganeye-guard 運用連携）

外部ユーザーから受領した動画ファイルを処理する前に、独立ツール `allaganeye-guard` でセキュリティ検査を行う。**プログラムレベルでの結合は行わず**、主エージェント + 人間メンテナ Idios が手動で `allaganeye-guard verify` を実行する運用ルールとする (2026-04-21 方針確定、#454 参照)。詳細は [`docs/guard-integration.md`](docs/guard-integration.md)、外部ユーザー向けバグ報告案内は [`docs/bug-report-guide.md`](docs/bug-report-guide.md) を参照。

- **リポジトリ**: [Idios/kobutachan-allaganeye-guard](https://github.com/Idios/kobutachan-allaganeye-guard) (独立パッケージ)
- **運用**: `allaganeye-guard verify <file>` → PASS (exit 0 / 1) 後に `allaganeye split` で処理
- **外部動画データの検査**: Idios 以外のユーザーが issue・PR に添付した動画は、`allaganeye-guard verify` が PASS するまで処理しない (`docs/guard-integration.md` §5 参照)
- allaganeye 側に guard を import する実装・optional-deps・統合 exit code は持たない (独立性維持)

## リリース戦略

詳細は [`docs/release-process.md`](docs/release-process.md) を参照。Patch release (v0.M.N → v0.M.(N+1)) は [§Patch release の Track 構造](docs/release-process.md#patch-release-の-track-構造) (Track A-D 並列化) に従う。

## 開発ワークフロー

**WSL2 + Windows の二拠点並列開発 + skill ベースディスパッチ**を採用。拠点別の責務分担・運用ルールの正は [`docs/l2-workflow.md` §二拠点並列開発](docs/l2-workflow.md#二拠点並列開発-wsl2--windows) を参照。

- 既存 skill（repo 内 `.agents/skills/`）: `impact-converge`, `review-pr`, `enforce-acceptance-criteria`, `scope-guard`, `create-task`, `close-issue`, `release`, `gui-eval`, `mutator`, `mutation-test-loop`（利用環境の skill tool または手動追従で実行）。`mutator` / `mutation-test-loop` は `@mizchi/mutator` 同梱の skill を配置したもの（`mutator/SKILL.md` のみ `--dir` の 1 文を repo 構成へ調整。詳細は `docs/testing-guide.md` §エージェント skill）。外部基盤 5 スキル（`obra/superpowers` v7.1.0, MIT: `systematic-debugging`, `writing-plans`, `executing-plans`, `test-driven-development`, `verification-before-completion`）は repo に同梱せず、ユーザー環境の `~/.config/opencode/skills/` に配置して利用する（#1236、配置案内: `docs/developer-setup.md`）
- **変更収束ワークフロー（基本プロセス、#1236）**: 機能追加・リファクタだけでなく**すべてのコード変更・設定変更・バグ修正**で「**影響確認 → 文書化 → 実装・テスト → 波及立ち戻り → 収束**」を標準プロセスとする（詳細 SSoT: [`docs/l2-workflow.md` §変更収束ワークフロー](docs/l2-workflow.md#変更収束ワークフロー-1236)）。小規模変更も**最小 5 行の軽量変更メモ**を必須とし、**純粋な誤字修正のみ** `影響確認: 影響なし（純粋な誤字修正）` の 1 行確認で省略可。発火点は `impact-converge`（`R-W1`〜`R-W4`）・`scope-guard`・`review-pr` Step 5.2（`R-P1`）、pin test は `tests/scripts/test_skill_record_verification.py`。完了時は PR 本文へ `計画・波及収束: <計画文書パス または 軽量変更メモ> / 波及 <N> 件 (未処理 0 件)` を 1 行記録する（空欄・無記載は未実施扱い）
- ユーザー (Idios) が戦略・方針を判断し、主エージェントは選択肢提示と実装を担う
- skill (`.agents/skills/*/SKILL.md`) の新規作成や複雑な構造変更時は、任意で mizchi `empirical-prompt-tuning` protocol を参照できる（必須ゲートではない）。詳細は [`docs/l2-workflow.md` §skill 改修ワークフロー](docs/l2-workflow.md#skill-改修ワークフロー-empirical-prompt-tuning) を参照
- 規約 / ガード / チェックを**新設**する PR は **3 点セット** (①発火点をファイルと行で指定 ②非実施時の 1 行記録義務 ③発火側の red 実証) を必ず揃える。詳細は [`docs/l2-workflow.md` §規約・ガード導入の 3 点セット](docs/l2-workflow.md) を参照
- 同じ事実を 2 spot 以上に書く場合は [`docs/declaration-catalog.md`](docs/declaration-catalog.md) に 1 行登録する (SSoT / 複製 spot / mode / gate)。台帳の自己整合は `scripts/check_declarations.py`、id 集合の消失は `tests/scripts/test_check_declarations.py` が検出する (#1079)

### レビュー指摘のトリアージと (A) 必須修正 5 種

PR 作成後のレビューは単発の `review-pr` で行う（旧 multi-round 自動ループ skill は Stage 1-2 で廃止し、設計・実装時の収束は `impact-converge` が担う）。`review-pr` が摘出した課題は次の規則で振り分ける（詳細 SSoT: [`docs/l2-workflow.md` §(A) PR 内修正優先 規約](docs/l2-workflow.md#a-pr-内修正優先-規約)）。

- **(A) 必須修正（本 PR で必ず直す 5 種）**: ①受け入れ条件未達 ②機能バグ・退行 ③破壊的書込・セキュリティ境界欠陥 ④変更に対するテスト欠落 ⑤CI / 機械ガード失敗。サイズ・軽微度を理由に先送りしない。
- **5 種外の指摘**（既存文書の言い回し改善・リファクタ提案・周辺コメント整理など）は、黙殺も新規 `deferred` issue 起票もしない。削除または SSoT へのポインタ化を中心に 5 分以内で副作用なく直せるものは同 commit で吸収し、それ以外はスコープ（`docs` / `gui` / `cli`）ごとに 1 本置く常設メンテナンス親 Issue へ (C) コメントとして集約する。

### レビュー収束の定義（収束しない原因と必須検証手順）

外部レビューの指摘が繰り返し残るのは、**「diff を直した」ことと「元の再現条件で直った」ことが別**だから。PR #1229 (v0.4.0 完了) では、Codex の diff レビューが 0 件 + CI green を「収束」と誤認し、上記 (A) の修正を回したのに、再現条件・副作用・docs 同期・指摘 ID の振り分けが漏れて 2 巡した。以下を **収束ゲート** とし、`review-pr` の終了条件に含める。

**収束の定義**: レビューの全 finding（**ID 単位**、`1-4b` / `R3` のような番号）が (a) 修正済み、(b) 別 issue へ handoff 済み（issue # 付き）、(c) 対応しない（理由付き）のいずれかに振り分けられ、かつ (a) の各項目が下記 1–4 を満たすこと。「未着手」「検討中」「コメントだけ」を残さない。

1. **再現条件の再現 (repro-fidelity)**: 修正は「レビューが示した元の再現手順」で再現させ、`修正前 fail / 修正後 pass` を実測する。**代理物でのテストは禁止**（例: 実ファイルロックの代わりに出力先をディレクトリにする / mock だけ）。代理で通ったテストは「何も確かめていない」ものとして扱う。
2. **挙動変更の副作用列挙 (side-effect enumeration)**: 既定値以外の入力辺（`--pre/--post/--gap/--window`、手動の `clip_start/end`、複数試合、GUI の短い/長い値）を列挙し、既定・最小・最大・手動の各条件でテストする。既定値だけで「直った」と結論しない。
3. **docs / help / CHANGELOG 同期**: ユーザーに見える挙動を変えたら、`--help`（docstring）・`docs/cli-spec.md`・`docs/output-spec.md`・README / quickstart / 同梱 README・`docs/ui-interaction-spec.md`・`CHANGELOG.md`・`docs/tauri-commands.md` / `docs/system-architecture.md`（該当時）を同じ PR で更新する。**コード+テストだけで「修正完了」にしない**。
4. **ID 単位のトリアージ**: レビューが付けた全 ID を表にし、行の消失を許さない（`docs/l2-workflow.md` §triage と同じ規律）。

**新設した削除・掃除・上書きコードは §destructive write boundary audit の対象**（入力境界だけでなく、新しくファイルを消す/上書きする経路も 4 問に答える）。

#### 変更時の差分検証（壊さないための必須手順）

修正が既存の挙動を壊していないことを、**単体テストと CI green だけでは判断しない**。PR #1229 の再検証 (ae-eval3) では、R1–R7 の修正が新しい major 4 件を生んだ（手動範囲で rank が悪化 / 上位 N 表示の範囲と書き出しの不一致 / 上位 N で表示外の行を理由に［切り抜く］が無効 / explorer に `/` 区切りを渡して「ドキュメント」が開く）。以下を修正バッチの終了前に実施する。

1. **不変条件の維持**: 過去の修正が守った性質（例: 使用中・読み取り専用の出力はエンコード前に止まる / 守る区間（イベント区間 / 手動範囲）を失わない・正幅 / 表示区間 = 書き出し区間 / 上位 N は異なる N 場面 / 1 行 = 1 クリップ）を列挙し、対応する回帰テストが **CI で走る**ことを確認する。守るテストを消す・弱めるなら、同じ PR で新しい規則の代替テストを置く。
2. **旧 vs 新の差分実測**: 変更した振る舞いを、同じ入力（実ファイル / 実 metadata / 実 CLI）で**旧と新の両方**を実行し、差分が意図したものだけか（退行 0）を確かめる。
3. **層間一致**: CLI と GUI の鏡（例: `plan_clips` / `plan_highlight_clips` と `clipWindow.ts`）を、同じ metadata × パラメータ格子（既定 / 短い / 長い / 手動範囲 / 複数試合）で突き合わせ、選択と範囲が一致するテストを持つ。
4. **OS 境界の実挙動**: パス区切り（explorer に渡す `/` と `\`）、ファイル属性（読み取り専用）、ロックの共有モード（`FILE_SHARE_DELETE`）は、mock の invoke 期待値ではなく **実 OS の挙動**で確認する（Tauri 実機 1 回を含む）。
5. **最終差分の Codex adversarial-review**: 修正群の後、最終 diff に `codex review --base <base>` を回す（差分が大きく複数ファイルに跨る場合は省略しない）。
6. **最終 HEAD の証拠**: PR 本文の数値・チェックは**最終 HEAD で再計測**する。未実施に `[x]` を付けない。deferred は issue # 必須。全指摘 ID（P3 含む）の対応表を置く。

- **発火点**: `.agents/skills/review-pr/SKILL.md` §Step 5.2「変更の差分検証」（要求 ID `R-P1`、`tests/scripts/test_skill_record_verification.py` が発火行を pin。living doc の行番号は `check_declarations.py` の line-refs 規約で書けないため Step 名 + pin test で特定する） / ユーザーに見える挙動変更を含む PR の Pre-flight Step 4 後
- **非実施時の記録義務**: PR 本文に 1 行 `収束ゲート: 再現 <実測> / 差分検証 <旧vs新・層間一致・OS境界> / docs <更新先> / ID トリアージ <fixed|deferred(#)|won't-fix(理由)>` を置く（空欄・無記載は未実施扱い）
- **red 実証**: 本節は PR #1229 の 2 巡（Codex 0 件でも R1–R7 残存）と ae-eval3 の再検証（修正が新たな退行を生んだ）を根拠に新設・更新（2026-12-14）。旧手順では R1–R7 の ID 表・差分検証・層間一致が欠けて 2 巡しても収束しなかった（Red）。`tests/scripts/test_skill_record_verification.py` が `R-P1` の発火行を要求し、AGENTS.md と skill の両方から発火行を外すと red になる（発火側の pin）。宣言台帳は `docs/declaration-catalog.md` の `convergence-gate` 行。

#### Red Flags（収束の誤認）

| 浮かんだ思考 | 現実 |
| --- | --- |
| 「Codex / サブエージェントが指摘 0 件だから収束」 | Codex は diff の静的レビュー。再現条件・副作用・docs 同期・ID 振り分けは別軸 (#1229 で 2 巡) |
| 「テスト pass = 修正の実証」 | 代理物のテスト（ディレクトリでロック代用等）は何も確かめていない (#1229 R1) |
| 「既定値で直ったから OK」 | 短い前後秒数・手動範囲で再発する (#1229 R3) |
| 「コードとテストを直したから完了」 | help / docs / CHANGELOG 未同期は未完了 (#1229 R4/R7) |
| 「この指摘は軽いので書かなくてよい」 | ID を消すと握り潰し。fixed / deferred(#) / won't-fix(理由) のどれかに必ず振る |
| 「新設 code は入力境界じゃないから boundary audit 対象外」 | ファイルを消す/上書きする新規コードも対象 (#1229 `_cleanup_stale_partials`) |
| 「既存テストが全部通ったから壊していない」 | 既存テストは旧の不変条件を回帰テストとして持っているとは限らない。差分実測・層間一致・OS 実挙動を別途確認する (ae-eval3 で M2/M3/M4) |
| 「修正のあとに Codex を回さなくても大丈夫」 | 修正群そのものが新しい退行を生む。最終 diff に必ず回す (ae-eval3) |

### Iron Law と強制メカニズム

プロジェクト基本ルールは本ファイル (AGENTS.md) §Iron Law (6 条 + Red Flags 表) に記される。条文と Red Flags の正は同節。違反が 1% でも疑われる状況では STOP し `AskUserQuestion` でユーザー確認する。

強制メカニズムの詳細は [docs/l2-workflow.md](docs/l2-workflow.md) §強制メカニズム を参照。**hook を使わないエージェント運用での強制力・代替手順の正は同 doc §Zed 期の強制・継続機構** (#1067 / #1236)。

### Memory 活用 (ユーザー訂正の蓄積)

ユーザーが主エージェントの判断を訂正した場合、汎用知見として再利用すべき内容は `docs/knowledge/` への記録または本ファイル / 該当規約ドキュメントへの反映を検討する（詳細は [docs/l2-workflow.md](docs/l2-workflow.md) §Memory 階層化）。蓄積対象の例:

- 優先度判定基準の訂正 (「この観点は P1」「このレベルの UX 品質は P3」等)
- ラベル振り分け基準の訂正 (`deferred` / スコープラベル判定の根拠)
- レビュー判断基準の訂正
- bulk 操作の閾値・順序の訂正

蓄積した基準を次セッション以降で読み返し、同じ訂正を繰り返さないようにする。個別セッションの一時状態 (進行中の PR 番号・作業中の issue 等) は計画文書 / TodoWrite に残す。

### バグ修正時の方針

バグ修正も機能追加・リファクタと同じ**変更収束ワークフロー（`impact-converge`）**を必須とする。「症状をとりあえず直す」だけで完了せず、以下の順で収束させる（#1236）:

1. **根本原因調査・類似箇所横展開 (`systematic-debugging` Phase 1-2)**: エラー再現・原因特定に加え、同種パターンの類似箇所を repo 横断で洗い出す
2. **影響確認と計画文書化 (`impact-converge` / `writing-plans`)**: コード・テスト・CI・ドキュメント・機械ガードへの波及を計画文書（小規模バグは最小 5 行の軽量変更メモ）に記録してから編集に入る
3. **再現テスト先行 (`test-driven-development`)**: 失敗する再現テストを書いて RED を確認してから最小限の修正で GREEN にする
4. **波及立ち戻り・収束 (`impact-converge` / `verification-before-completion`)**: 修正・テストで新たな波及が出たら計画文書へ立ち戻って追記してから追加修正し、未処理波及 0 件・全チェック実測 pass まで反復する（別レイヤーの独立設計が必要な場合のみ追加 issue 起票）

#### encoding boundary audit checklist (#656/#657/#662 教訓)

subprocess / IPC / OS API を介した encoding fix を行うときは、**以下 3 層をすべて audit** すること。1 層だけ fix すると別層で再発する (F4: PR #657 Python 側 fix → #662 Rust 側追加 fix が必要だった事例)。

1. **Python 側** (CLI / scripts): `subprocess.Popen(..., encoding=...)` / `sys.stdout.reconfigure(encoding='utf-8')` / `os.fsencode` / `Path` の Unicode 扱い
2. **Rust 側** (Tauri / `gui/src-tauri/`): `tokio::process::Command` の stdin/stdout encoding / `OsString` / `Path::to_string_lossy()` の `\u{FFFD}` 混入 / `serde_json::from_str` の BOM 拒否
3. **OS code page**: Windows なら `chcp 65001` 想定の動作 / cp932 環境での fallback / GitHub Actions runner (`pwsh` UTF-8 BOM-less 出力 vs PowerShell 5.1 BOM 付き)

実装 PR では各 fix が 3 層のうちどこを touch するか PR 本文に明示。3 層に跨る fix は **Phase 分割の対象**になりうる (`docs/refactor-pattern.md`)。

#### `codex exec` 限定使用 (C4、spec O5 (b) 確定)

根本原因分析 / 類似バグ調査 phase で `codex` CLI の rescue を限定的に併用してよい。常用は禁止 (Codex review = tier 1 `codex` CLI review を優先)。詳細は §Codex 運用 §rescue を参照。

### 大規模 refactor の Phase 分割

単一 PR で実質対象ファイル数 > 30 または実質追加行数 > 1,000（テスト・生成物・台帳・計画/アーカイブ文書および削除行を除く）を超えそうな変更は [`docs/refactor-pattern.md`](docs/refactor-pattern.md) §1 適用条件を確認し、Phase 分割を検討する。AppError migration (#663→#689→#714/716/725/730/733→#745→#746) が reference 実例。

## 用語 sweep 完全性 checklist (#1041/#1042 教訓)

repo 全域の用語 sweep (slash command の skill 名化、旧 path / 旧 filename の置換、主エージェント表記の反転 (#1043)、Codex invocation 契約の一本化、Claude Code plugin 旧表記の置換 (#1064)) を含む PR は、**「まとめて置換」だけでは漏れる** (PR #1051 は Round 4/5 まで session-start.sh / versioning.md の残存を個別に拾った)。

sweep の完全性は [`scripts/check_agent_migration_sweep.py`](scripts/check_agent_migration_sweep.py) が living doc (`.md` / `.sh` の doc / skill / shell script) の旧用語残存を検出し、CI job `doc-agent-migration-sweep` が gate する。本 checklist の対象は、この check が検出する **5 class** — slash command / 旧 path・旧 filename / 主エージェント=Claude 表記 / Codex 旧 invocation 契約 / Claude Code plugin 旧表記 — である。

sweep は **「旧用語リスト更新 → sweep 前の実 tree で red を確認 → sweep → CI green で完全性を実証」** の順で行う。red を確認せず green だけを見ると、追加した class が実際に発火することを示せない。

**検出 class を追加する際は positive / negative 両 fixture を必須とする。** ここで **positive = 検出すべき入力**、**negative = 検出してはならない維持対象** を指す (fixture の命名もこの向きに揃える)。片側だけだと誤検出 / 取り逃しのどちらかが pin されず、後続の変更で silent に壊れる。fixture の置き場は [`tests/scripts/test_check_agent_migration_sweep.py`](tests/scripts/test_check_agent_migration_sweep.py)。

> **適用範囲 (機械検査あり)**: #1075 で meta-test が入り、`scripts/check_agent_migration_sweep.py` の各 regex 分岐 (「分岐を外すと検出されなくなること」) と、各 literal list の語 (「positive fixture を持つこと」/「negative fixture を誤検出しないこと」) を [`tests/scripts/test_check_agent_migration_sweep.py`](tests/scripts/test_check_agent_migration_sweep.py) が検査する。**class を追加するときは list に語を足すだけでなく positive / negative fixture も同時に更新する** (positive は「fixture 集合 = list 集合」、negative は「class ごとに 1 件以上」を test が要求するため、どちらかが欠けると red になる)。本ルールは [`docs/l2-workflow.md`](docs/l2-workflow.md) §「規約・ガード導入の 3 点セット」の適用対象である。

### 検査対象外 (SSoT は実装)

除外の正は `scripts/check_agent_migration_sweep.py` の `_SCAN_EXTS` (走査拡張子の allowlist) / `_EXCLUDED_GLOBS` (path glob) / `_SKIP_DIRS` (任意階層のディレクトリ名) であり、本節はその要約である。逸脱時は実装を正とする。

- **コードファイル** (`.py` / `.js` / `.ts` / `.tsx` / `.rs` / `.ps1` / `.yml` 等): 対象外。コードコメントの旧参照は本 sweep ではなく #1076 で棚卸した (2026-10 実測で残置 0 件)。棚卸 #1044 は未参照ファイルの削除が範囲で、コードコメントの修正は含まない。
- **履歴記録**: `CHANGELOG.md` / `docs/superpowers/**` (dated plans・specs に限らず、同 dir 配下の非 dated 記録も含む) / `docs/archive/**` / `docs/audits/**`。
- **eval fixture** (`.agents/skills/**/eval/**`): 特定時点の評価基準・シナリオを固定する記録なので遡及置換しない。ただし **skill の契約自体が変わった場合は、eval の妥当性を保つため fixture の期待値を更新する** (PR #1071 に前例)。**未更新の残置は歴史記録として保持し、追跡しない** (#1044 で確定。2026-10 時点の残存は `eval/reports/**` と sweep 系 scenario の旧 invocation 契約で、いずれも当時の実行記録)。
- **`gui/**`**: GUI ソースのため `.md` でも対象外 (screenshot-freshness 回避)。
- **`build-cache/`**: Portable ZIP の build キャッシュ置き場 (`.gitignore` 済)。`.md` が混ざっても検査しない。red 実証の一時展開先には使わず repo 外に置くこと (#1066)。

## destructive write boundary audit checklist (#930 教訓)

**発火条件**: 本 PR が**新設・変更した外部入力境界** (CLI option / metadata field / GUI 自由入力 / 環境変数) と、そこから**到達する不可逆操作** (上書き / 削除 / truncate) がある場合。**既存境界の入力の扱いを変えただけでも発火する** (本節の 4 問は「新しい書込経路を足す / 既存の書込経路の入力を変えるとき」を対象とするため)。[`docs/l2-workflow.md` §Step 4 の focus 導出手順](docs/l2-workflow.md) と**同じトリガー語で発火する対の規約**であり、片方を実施したら他方も実施する。

> **配置の意図**: 本節は §開発ワークフロー §バグ修正時の方針 の**配下ではない**。#930 の欠陥を作り込んだのは feature PR (#787 / #885) であって bug-fix workflow ではないため、その位置では本件に対して一度も発火しない。

新しい書込経路を足す / 既存の書込経路の入力を変えるときは、**以下 4 問すべてに答える**こと。1 問でも答えられないなら、その経路はまだ検査されていない。

1. **入力はどこから来るか** — argv (CLI option) / metadata field / GUI 自由入力 / 環境変数のどれか。**複数経路から来るなら全部挙げる**
2. **述語は「解決後の同一性」か、それとも「名前・文字列」か** — 書込先・削除対象を選ぶ判定が realpath / OID / content hash のような**解決後の同一性**に基づくか、名前一致・文字列前方一致に基づくか。後者なら、その名前が指す実体が意図した実体である保証を示す
3. **その同一性は書込対象どうしの間でも一意か** — 複数の対象が同じ書込先に解決しうるか (例: 2 つの match が同名ファイルへ落ちる)。一意でないなら衝突時の挙動を示す
4. **失敗時に不可逆か** — truncate / 上書き / 削除を伴うか。伴うなら、失敗しても原本が残る順序 (temp へ書いてから `os.replace` 等) になっているか

**実装 PR（Standard 本文）では 4 問の答えを PR 本文に明示する。** 該当なしなら「新設・変更した外部入力境界なし」を 1 行書く (無記載では「検査してゼロだった」と「検査しなかった」が区別できない。なお Fast-Track PR は外部入力境界の新設・変更を含まないことが適用条件であるため、Fast-Track 宣言自体をもって本 1 行の個別記載は免除される)。

> **根拠 (#930)**: `--name-pattern` の値が `-o` の外へ脱出し、原本 MP4 を **exit 0 + `[OK]` のまま不可逆に破壊しうる**欠陥が、plan → subagent → `review-pr` → Codex adversarial-review の各層をすべて通過した。当時の skill には「security」「外部入力」という**抽象語の観点は既に存在していた**。それでも検出されなかった。**抽象語の観点は具体的な欠陥クラスへの検出力を持たない。検出力は具体列挙にのみ宿る。**

## プロセス規律（採用事項）

以下のプロセス規律を採用する。本 repo 固有の収束スキル（`impact-converge`）は `.agents/skills/` に配置し、外部基盤 5 スキル（`obra/superpowers` v7.1.0, MIT）は repo に登録せずユーザー環境の `~/.config/opencode/skills/` に配置して OpenCode 等から呼び出して遵守する（#1236）。

- **変更収束ループ (`impact-converge`)**: 影響確認 → 文書化（計画文書 / 最小 5 行変更メモ）→ 実装・テスト → 波及立ち戻り → 収束（SSoT: [`docs/l2-workflow.md`](docs/l2-workflow.md) §変更収束ワークフロー）
- **Systematic Debugging (`systematic-debugging`)**: バグ・テスト失敗時は Phase 1 根本原因調査を完了するまで修正案を書かない（3 回失敗で設計再考）
- **Plan & Execute (`writing-plans` / `executing-plans`)**: 変更前にファイル・インタフェース・テスト・波及ログを計画文書化し、段階実行する
- **TDD (`test-driven-development`)**: HARD-GATE を全面採用。Red-Green-Refactor (NO PRODUCTION CODE WITHOUT FAILING TEST FIRST) を遵守する
- **Verification (`verification-before-completion`)**: 完了・pass を主張する前に最新 HEAD で検証コマンドを実行し実測出力を確認する
- **Brainstorming**: creative work (新規 feature / 大きな設計変更 / refactor) 前に必ず行う
- **Code review**: `review-pr` と独立レビュー（Codex + [`docs/overview-review-guide.md`](docs/overview-review-guide.md)）で受け入れ条件・収束ゲート・波及収束を検証する
- **チェックアウト運用**: VS Code（WSL2 + Windows の二拠点併用）で、各拠点とも linked worktree を作らない単一リポジトリのブランチ切替で開発する（[`docs/l2-workflow.md`](docs/l2-workflow.md) §二拠点並列開発）

## Codex 運用

Codex を Iron Law 3 / 5 と衝突しない形で workflow に統合する。設計原則: **Codex は adversarial second-opinion 専用、自身に独断 fix させない**。詳細 spec は [`docs/superpowers/specs/2026-05-17-v020-v021-retro-codex-integration-design.md`](docs/superpowers/specs/2026-05-17-v020-v021-retro-codex-integration-design.md) §4.3 / §7。

### review / adversarial-review (C2 / C3)

- 全 turn 自動の Stop-time review gate は **OFF のまま**保持 (spec O1 (b) 確定)
- 代わりに `review-pr` (Step 5a) で**明示 invocation**
- Iron Law 6 Pre-flight Step 4 として Codex adversarial-review を必ず実行 ([`docs/l2-workflow.md` §PR 作成 Pre-flight](docs/l2-workflow.md#pr-作成-pre-flight-iron-law-6-サブ条))
- **invocation path は 3-tier** (#795): **tier 1 (default) = `codex` CLI 直接呼び出し** (`codex review`、terminal から Codex を実行) / tier 2 (fallback) = Codex CLI fail 時のみ主エージェントが直接レビュー + Codex fallback notice (C6) / tier 3 (escalation) = Idios が直接 invoke。詳細は [`docs/l2-workflow.md` §Step 4 の invocation path](docs/l2-workflow.md#step-4-の-invocation-path-3-tier795)

### rescue (C4)

- `codex exec` は **root-cause 調査専用** (spec O5 (b) 確定、常用禁止)
- rescue は agent からの invoke 可 (3-tier (#795) の制約は review / adversarial-review のみ。rescue を tier 3 = Idios 専用と誤読しない)
- 機能実装 / refactor / docs 改修等の default invocation は禁止
- 使う場合は rescue prompt に `<action_safety>` で「scope を超える finding → 独断 fix 禁止、BLOCKED 報告」を必ず明記 (M3 整合)
- `--write` default のままだが、Codex が write する場合は staging のみ、commit / push は controller の明示指示後
- rescue 完了後、Idios に finding を提示し「本 PR 修正 / 別 issue / 無視」の 3 択
- `scope-guard` skill が Codex commit (`git log --author='codex\|Codex'`) を検査範囲に含める

### Token 枯渇時の fallback (C6)

Codex CLI が rate-limit / quota / network / auth 等で fail した場合、**レビューを実行している agent 自身**（主エージェント。`review-pr` が subagent として dispatch されている場合はその subagent）が直接レビューを fallback として実行する（別 subagent は spawn しない。同一 model で bias が変わらないため）。**fallback 実行時は skill report に「Codex fallback notice」を必須記載** (Iron Law 5 整合、Codex review 済との誤認防止)。

詳細 (検出条件 / 戦略 / 擬似コード example) は [`docs/l2-workflow.md` §Codex fallback](docs/l2-workflow.md#codex-fallback-c6codex-token-枯渇--failure-時) を参照。

### subagent + Codex 直列構成 (C5)

大規模実装 / 重要 PR では fresh subagent が実装 → controller が reachability 確認 → Codex review (agent 実行は `codex` CLI review = 3-tier の tier 1 と同様) で adversarial pass → 主エージェント + Idios で triage、の **4 stage 直列**で進める。Iron Law 6 Pre-flight Step 4 (C2、PR 作成直前 / 必須) とは別用途で、`review-pr` 段階の **deep-dive** で使う optional flow。

詳細 (Flow 図 / 違い table / 並列ではなく直列にする理由) は [`docs/l2-workflow.md` §subagent + Codex 直列構成](docs/l2-workflow.md#subagent--codex-直列構成-c5) を参照。

## モデルルーティング（用途別モデル使い分け）

開発時のサブエージェント / レビューを用途別のモデルへ振り分ける。**本ツールの実行時依存ではなく開発運用のみ**（CLI/GUI の挙動・出力は変わらない）。**主エージェントは OpenCode / Zed 上のメインモデル（DeepSeek V4 Pro / Gemini 等）**、技術レビューは **Codex**、俯瞰レビューは **別モデルまたは独立セッション**（観点の正: [`docs/overview-review-guide.md`](docs/overview-review-guide.md)）へ振り分ける（Claude 利用は #1236 で終了）。設計 spec (Superseded / 履歴) は [`docs/superpowers/specs/2026-08-28-model-routing-deepseek-fallback-design.md`](docs/superpowers/specs/2026-08-28-model-routing-deepseek-fallback-design.md) を参照。

ルーティングは**アドバイザリ**（hook 強制はしない）。担保は本節のガイダンスと主エージェントの規律。

### 対応表

| 用途 | モデル / ツール | 呼び出し |
| --- | --- | --- |
| メイン（設計判断・複雑デバッグ・アーキ変更・新機能・統括） | 高推論モデル（DeepSeek V4 Pro / Gemini 等） | OpenCode / Zed 上の主エージェント |
| 低・中難度定型（検索/リネーム/フォーマット/テスト作成/定型 doc 更新） | 軽量モデル（DeepSeek V4 Flash 等） | `subagent` / `spawn_agent`（委譲先モデルは用途に応じて選定） |
| 技術レビュー・相談（バグ/セキュリティ/GPU fallback/encoding/adversarial） | Codex | `codex` CLI 直呼び（terminal 権限依存、§Codex 運用） |
| 全体レビュー・相談（設計方針/UX/ドキュメント整合/受け入れ条件妥当性/俯瞰） | 独立セッション / 別モデル（高推論モデル） | [`docs/overview-review-guide.md`](docs/overview-review-guide.md) の観点を渡して read-only で依頼 |

### 俯瞰レビューの推奨トリガー地点（原則。強制ではない）

- spec / design doc / 計画書 執筆完了後・ユーザーレビュー前
- brainstorming で選択肢が割れて決めきれないとき
- 受け入れ条件を新規策定した issue の起票前
- PR 作成時の CI ゲート起動条件（`#945` / `#1234`: `(a)` 50 行以上の doc-only PR / `(b)` `docs/superpowers/{specs,plans}/` への新規追加 / `(c)` 50 行以上かつ doc ファイル過半 / `(d)` doc 変更行数 50 行以上かつ 50% 以上。`CHANGELOG.md` は比率・行数計算から除外）およびリリース Step 0a-2

### 俯瞰レビューと Codex の棲み分け

- **修正先が「コード/テスト diff」→ Codex**、**「文書・方針・プロセス」→ 俯瞰レビュー（[`docs/overview-review-guide.md`](docs/overview-review-guide.md)）**。
- invariant / 不可逆操作に関わる spec は**両方**にかける（併存レイヤー、重複コスト許容）。
- **「俯瞰レビューを実施した」≠ Codex レビュー不要**。俯瞰レビュー一次通過を Codex 省略の口実にしない。

### ビルトインエージェント

Zed の `spawn_agent` はモデル上書き不可で常に親（メイン）を継承する。委譲先モデルは用途に応じて手動選定する。OpenCode の `subagent` も既定では親を継承し、明示指示時のみ別モデルを指定する。

### レビュー実行経路（独立モデル / Codex）

Codex は `codex` CLI を terminal から直呼びする（権限・導入が無い場合は Idios 手動 invoke または独立 fresh subagent / 主エージェント代行 + Codex fallback notice）。俯瞰レビューは別モデルまたは独立 fresh subagent に [`docs/overview-review-guide.md`](docs/overview-review-guide.md) の観点を渡して read-only で実施する。

**正直な制約**:

- skill 実行は **主エージェントが `.agents/skills/*/SKILL.md` を read して手順を追従**する形。`Agent` subagent / `AskUserQuestion` は利用環境の等価物（`subagent` / `spawn_agent` / 散文 N 択の確認）で**読み替える**（**skill 本文の tool 名は可搬性のため置換しない**。択数・書式・停止条件は [`docs/l2-workflow.md`](docs/l2-workflow.md) §Zed 期の強制・継続機構 §AskUserQuestion の等価物 を参照）。
- **Codex をエージェントから呼べるかは terminal 権限・CLI 導入有無に依存**する。無い場合は Idios 手動 invoke または fallback に落ちる。

**fallback notice（記録義務、C6 同型）**: 別モデルまたは独立セッションが利用できず主エージェント自身が俯瞰レビューを代行した成果物には、異モデル独立レビュー済との誤認を防ぐため以下を明示する。

> **俯瞰レビュー fallback notice**: 本成果物の俯瞰レビューは独立モデル不可のため主エージェント（<使用モデル>）が代行しました。重要変更は別モデル / 独立セッションでの再レビューを推奨します。

## AGENTS.md 継続改善

ユーザーから「AGENTS.md に追記して」等の指示があった場合、このファイルを即座に更新する。
更新後は変更箇所をユーザーに報告する。

## GitHub Issue 作成ルール

詳細は [`docs/issue-policy.md`](docs/issue-policy.md) を参照。

## PR 作成ルール

PR Pre-flight・規模別 2 段階本文（Fast-Track / Standard）・path 別自動チェック・実機検証 trigger・Self-Test Report 規約・PR 規約 (develop ベース / Closes 禁止 / 1 PR = 1 scope / session-id 等) は [`docs/l2-workflow.md`](docs/l2-workflow.md) 各 § を参照。Iron Law 6 (本ファイル §Iron Law) も参照。

## ユーザー指示の短縮記法

| 記法 | 展開 |
| --- | --- |
| `is<N>` | GitHub Issue #N を参照 |
| `pr<N>` | GitHub PR #N を参照 |
| `issue#<N>` | GitHub Issue #N を参照 |
| `PR#<N>` | GitHub PR #N を参照 |
