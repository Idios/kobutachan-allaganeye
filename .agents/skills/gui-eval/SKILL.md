---
name: gui-eval
description: GUI 変更の評価を WSL2 + Xvfb + WebDriver のヘッドレス GUI E2E 機構 (`scripts/wsl-gui-e2e.sh`) で実施する skill。`--workflow` で detect / export / minimap / clips の実操作を回し、変更した操作に応じてシナリオを拡張し、スクリーンショット・出力ファイル・ffprobe・GPU 使用有無まで確認する。GUI 評価を mock / unit test や `tauri dev` の目視だけで済ませないために使う。
---

> 発火点: GUI 変更の評価では `scripts/wsl-gui-e2e.sh --workflow` を実行する（詳細は [`docs/wsl-gui-test.md`](../../../docs/wsl-gui-test.md)）。
> 本 skill は「いつ呼ぶか」「何を追加して回すか」「どう記録するか」を定める。
> ルール本文は `AGENTS.md` §Iron Law 6、PR 作成時の path 別 trigger は
> [`docs/l2-workflow.md`](../../../docs/l2-workflow.md) §実機検証 trigger 表を参照。

## 呼び出しタイミング

- `gui/src/**` / `gui/src-tauri/**` / `scripts/e2e/**` / `scripts/wsl-gui-e2e.sh` を変更したとき
- GUI 操作 (画面遷移・ボタン・出力先・export / minimap / clips 等) の受け入れ条件を検証するとき
- PR 作成前の Iron Law 6 の GUI 評価を主エージェントが実施できるとき (WSL2 環境がある場合)

## 不変条件 (Red Flags)

- **mock / unit test pass を GUI 評価完了としない**。実 Tauri バイナリを WebDriver で操作する `scripts/wsl-gui-e2e.sh` を通す
- **既存スモークが通っただけで終えない**。変更した操作が `--workflow` に無ければ、`scripts/e2e/gui-smoke.mjs` と必要なら `scripts/e2e/prepare_workflow.py` にステップと検証を追加する (E2E 拡張は同 PR スコープ)
- **`npm run tauri dev` の目視だけで済ませない**。Windows 実機固有の確認 (WebView2 固有表示等) が残る場合だけ、E2E の結果と分けて Idios に実機検証を依頼する
- **実行できない場合は「やったこと」にしない**。1 行で未実施理由を記録し (`GUI E2E: 未実施 (理由: ...)`)、`AskUserQuestion` でユーザー (Idios) の実機検証へフォールバックする
- **後片付けを忘れない**。実行後は `scripts/wsl-gui-cleanup.sh --apply` で stale run dir・一時ファイル・残存プロセス・X lock・実 `$HOME` の状態を確認する（`--workspace` は使い捨て一時 clone 専用で、常設の WSL2 開発リポジトリには絶対に使わない）

## 手順

### Step 1: 評価対象とカバレッジを決める

1. `git diff --stat <base>...HEAD`（base は PR の base ブランチ）で GUI 関連の変更ファイルと、変更された操作 (画面 / ボタン / Tauri command / CLI 連携) を列挙する。画面が呼ぶ共有 helper (`gui/src/utils/**` 等) の変更も含める
2. **画面単位で**既存の `--workflow` (detect → export → minimap → clips) がその画面を操作・検証しているか判定する。カバレッジは操作名だけでなく、**入力の受理 / 拒否分岐** (例: 絶対パス受理・相対パス拒否) と**状態前提** (idle / complete 等) まで確認する。対象画面が workflow に存在しない (例: IndicatorsScreen) 場合は、**ステップ追加を必須**とし、既存ステップだけの pass で済ませない
3. カバーできない操作・分岐は `scripts/e2e/gui-smoke.mjs` の `runWorkflow()` にステップを追加する。必要なら `scripts/e2e/prepare_workflow.py` の fixture / metadata / events も拡張する。既存の seed metadata の状態 (`indicator_status` / `events` 有無 / `phase` など) が新ステップの前提と矛盾する場合は、`prepare_workflow.py` で `$RUN_DIR/workflow/<variant>/` 配下に別 seed を併設して `runWorkflow()` から dialog seam で読み込む形にし、既存ステップを壊さない
4. 新規の Tauri command / ボタンは PR diff から selector と出力契約を確認する。selector の優先順位は **`data-testid` > 既存の `aria-label` > `role` + 固定文言の完全一致**。既存 workflow が使っている `aria-label` は安定 selector としてそのまま使う。どれも無い新規要素だけ同 PR で `data-testid` を付与する (表示文言・固定文言一致は文言変更で壊れうるため最後の手段)
5. 追加する検証は **DOM の結果 (表示・phase / status)** と **実ファイル (存在・サイズ、動画出力なら ffprobe の解像度・長さ・codec 契約がある場合は `codec_name`、JSON 出力なら内容の件数/キー)** の両方を見る（入力拒否分岐やプレビュー・シーク等の成果物を生成しない操作では DOM / メディア要素の状態＋スクリーンショットを確認し、対になる受理・出力操作および既存 workflow 回帰で実ファイル・`ffprobe` を検証する）。スクリーンショットも `artifacts/` に残す。**E2E が扱う入出力パスは `$RUN_DIR` 配下に閉じる** (`gui-smoke.mjs` が組み立てる output dir / fixture を `$RUN_DIR` 基準にし、run 所有外の `/tmp/...` 固定パスを追加しない)。受理系のテストで絶対パスが必要なら **`$RUN_DIR` 配下の絶対パス**を使う。受け入れ条件が literal な `/tmp/...` パスを要求する場合のみ、`env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp` で `$RUN_DIR` が `/tmp/allaganeye-wsl-e2e.*` に解決されることを使って `$RUN_DIR/...` を入力にする (`$RUN_DIR` が `/tmp` 配下に解決されることを前提にしない)
6. 変更が GUI に関係しない (`gui/` 配下が対象外) なら、本 skill は使わず Self-Test Report に「該当なし」を 1 行書く

### Step 2: WSL2 実行環境を確認する

- WSL2 の ext4 上にある常設リポジトリ、またはそこから作成した linked worktree のルートで直接実行する（別 clone への手動同期は不要。`/mnt/e` 等の Windows 側パス上では実行しない、`docs/wsl-gui-test.md` §2）
- 初回のみ依存を入れる:
  - `sudo apt-get install ...` の前提パッケージ（`docs/wsl-gui-test.md` §1）
  - main repo 直下で `uv venv --python 3.11.18 --seed .venv`（または `python3 -m venv .venv`）→ `.venv/bin/pip install -e ".[dev]" -c constraints.txt`
  - **worktree の `.venv` 自動解決**: `scripts/wsl-gui-e2e.sh` の `resolve_venv_bin` はまず `$REPO_ROOT/.venv/bin/python3` を探し、worktree 直下に無い場合は `git rev-parse --git-common-dir` 経由で main repo の `.venv/bin` へ自動フォールバックする（worktree ごとに `.venv` を複製する必要はない）
- コマンド・環境確認（WSL2 ローカル。`wsl-gui-e2e.sh` と同様に `$HOME/.cargo/bin` を `PATH` 先頭に含めて非ログインシェルでの `tauri-driver` / `cargo` 誤検知を防ぎ、欠損があれば非 0 終了で `missing:` を出す）:
  - `rc=0; for c in node npm cargo Xvfb xdpyinfo tauri-driver WebKitWebDriver ffprobe ffmpeg; do PATH="$HOME/.cargo/bin:$PATH" command -v "$c" || { echo "missing: $c"; rc=1; }; done; (exit $rc)`
  - `node -v`（Node.js は 22+ 必須、mutation testing 併用時は 24+ 推奨）
  - `test -x .venv/bin/python3 || test -x "$(dirname "$(git rev-parse --git-common-dir)")/.venv/bin/python3"`（`.venv` 確認）
- ビルド・実行時の環境は `scripts/wsl-gui-e2e.sh` が `$RUN_DIR` 配下へ隔離する。実 `$HOME` を汚す直接起動（`npm run tauri dev` の目視だけで評価を代替する等）をしない

> **補足 (Windows 側端末から実行する場合)**: Windows 側だけで作業した変更を WSL2 で試すときは、commit & push して WSL2 の ext4 リポジトリで fetch するか、使い捨ての shared clone（例: `$HOME/allaganeye-wsl`）を用意して `wsl.exe -d Ubuntu -- bash -lc 'cd ... && bash scripts/wsl-gui-e2e.sh --workflow'` で実行する。

### Step 3: E2E を実行する

カレントリポジトリ（または linked worktree）ルートで直接実行する:

```bash
env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp  # 実操作 workflow (合成動画を自動生成、$RUN_DIR は /tmp 配下に固定)
```

`--keep-temp` は検証用に `$RUN_DIR` を残す (Step 5 で必ず掃除する)。`TMPDIR` が既に `/tmp` 以外を指している場合、`$RUN_DIR` のパス形式が変わるため上の `env -u TMPDIR` を使うか、`$RUN_DIR` を実行ログから確認してその配下だけを検査する。

- 既存スモークの回帰も確認する: `env -u TMPDIR bash scripts/wsl-gui-e2e.sh --skip-build`（上の `--workflow` 実行がデフォルトで `VITE_E2E_SEAM=1` 入り build を作るため、そのまま続けて `--skip-build` を使える。`TMPDIR` は `--workflow` / Step 5 の cleanup と揃える。通常の `npm run build` の直後など seam 未埋込 build の場合は `--skip-build` を使わずビルド込みで実行する）
- 実動画で評価する場合: `bash scripts/wsl-gui-e2e.sh --workflow --fixture /abs/path/video.mp4`（相対パスは cwd 基準で解決されるため絶対パス推奨）
- 出力確認:
  - スクリーンショット: `$RUN_DIR/artifacts/*.png`
  - workflow の出力: `$RUN_DIR/workflow/out_export/`, `$RUN_DIR/workflow/out_minimap/`, `$RUN_DIR/workflow/*_allaganeye/clips/`
  - ログ内の `ffprobe` 検証結果と `OK (workflow: ...)`
- **GPU (NVENC) の確認**: H.264 再エンコードが走る操作は minimap (常時 H.264) / `codec=h264` 選択時の export / clips。`copy` は GPU を使わない。正常終了時に参照できるログ（ランナー標準出力および `$RUN_DIR/app/logs/`。なお driver log は失敗時に stderr へ出力される）の `encoder_used` と fallback イベント有無、および `ffprobe -v error -show_entries stream=codec_name <出力MP4>` で codec を確認する（libx264 出力の `x264` SEI 文字列有無を直接見たい場合は `grep -aom1 'x264' <出力MP4>` を使う。MP4 コンテナの `format_tags=encoder` は通常 muxer 名 `Lavf...` を返すため libx264 判定には使わない）。GPU が無く `libx264` に fallback する環境では、fallback を環境事実として記録する（受け入れ条件が特定の GPU エンコーダを明示しない限り、fallback 自体を E2E 失敗にしない）
- スクリーンショットの内容 (画面名・phase・結果表示) を Step 5 のクリーンアップ前に目視確認し、テストの assert と一致するか見る

### Step 4: 失敗・環境不能時の扱い

- E2E が失敗したら pass として扱わない。スクリーンショット・page text・driver log の末尾を確認し、実装またはテストの原因を直して再実行する
- 実行できない場合は、まず可否確認の出力を未実施理由の根拠として残す:
  - **WSL2 / Linux 上で作業中の場合**: Step 2 の確認コマンド（最低限 `rc=0; for c in Xvfb WebKitWebDriver tauri-driver; do PATH="$HOME/.cargo/bin:$PATH" command -v "$c" || { echo "missing: $c"; rc=1; }; done; (exit $rc)` および `.venv` チェック）を実行し、`missing:` 出力と終了コードを記録する（`command -v` 自体は不在時に stderr を出さないため、`missing:` と非 0 終了コードで欠損を示す）
  - **Windows 側から実行している場合（補足）**: `wsl.exe -l -v` でディストリビューション有無、`wsl.exe -d Ubuntu -- bash -lc 'rc=0; for c in Xvfb WebKitWebDriver tauri-driver; do PATH="$HOME/.cargo/bin:$PATH" command -v "$c" || { echo "missing: $c"; rc=1; }; done; (exit $rc)'` でコマンド有無・終了コード・stderr を記録する
  - **実 PR 評価では事前確認の実測結果をシナリオや想定より優先する**: 実環境が使えると分かったのに「使えない前提」で進めない。逆に想定では使えるはずが実測で欠けていれば実測を根拠に未実施とする（齟齬は報告に 1 行書く）。なお、ドライラン・評価用の仮想シナリオで呼び出し側から環境制約が明示指定されている場合は、その前提を明記したうえで制約下のフローを報告する
- 評価対象の PR diff が実在する場合はそれを正とする。diff が提示されない仮想シナリオなら、判断に使った前提を明記する
- WSL 未セットアップ・環境制約で実行できない場合は、`AskUserQuestion` で Idios に実機検証を依頼する (Recommended 付き 2-4 択。`AskUserQuestion` / `question` tool が無い環境では同じ 2-4 択を散文で提示する)。選択肢の標準テンプレート:
  1. **(Recommended)** Idios が Windows 実機で GUI を操作して検証 (変更操作・確認観点・期待結果を列挙して依頼)
  2. WSL 環境をセットアップ / 復旧してから `scripts/wsl-gui-e2e.sh --workflow` を再実行 (必要なパッケージは `docs/wsl-gui-test.md` §1、手順と所要時間の見積りを示す)
  3. GUI 評価を未完了として PR を保留 (マージ不可。実機検証または E2E 完了後に再開)
  - 各選択肢の結果 (何が検証済みになり、何が残るか) を 1 行ずつ添える
- 未実施 / skip した場合は Self-Test Report の `### 実機検証 (machine-unverifiable)` に plain bullet で 1 行残す（可否確認コマンド・終了コード・欠損ツール名を括弧内に要約して含める。詳細な出力全文が必要な場合は直下にコードブロックまたは補足 bullet で添える）:
  - `- GUI E2E: 未実施 (理由: 必須コマンド確認が exit 1 / missing: tauri-driver のため実行不可)`
- **未実施時のシナリオ追加の扱い**: 環境不能時は原則としてユーザーの上記選択肢の回答を待ってから E2E シナリオ追加コードを着手する（未検証コードを先に混ぜない）。やむを得ずシナリオ追加を PR に入れる場合も、未検証のまま pass として扱わず、Self-Test Report に `GUI E2E: 未実施 (理由: ...)` と未検証であることを明記し、ユーザー実機検証または WSL 復旧後の E2E を必須フォールバックにする

### Step 5: クリーンアップ

```bash
# 実行中 run が無いことを確認してから stale run dir / 残存プロセスを掃除
# Step 3 で env -u TMPDIR を使った場合は同じ env -u TMPDIR を揃えて /tmp 配下の run dir を確実に回収する
env -u TMPDIR bash scripts/wsl-gui-cleanup.sh --apply

# [補足] 使い捨ての一時 clone 自体を消す場合のみ (常設の WSL2 開発リポジトリには絶対に使わない。削除対象の外から実行する)
cp scripts/wsl-gui-cleanup.sh /tmp/wsl-gui-cleanup.sh
bash /tmp/wsl-gui-cleanup.sh --apply --workspace "$HOME/allaganeye-wsl"
rm -f /tmp/wsl-gui-cleanup.sh
```

確認項目 (空であること): `pgrep -af 'allaganeye-gui|tauri-driver|WebKitWebDriver|Xvfb'`、E2E 用ディスプレイ範囲（`:90`–`:120`、WSLg の `:0` 等は対象外）の `/tmp/.X*-lock`、`/tmp/allaganeye-wsl-e2e.*`、`/tmp/ae-*`、`~/.local/share/dev.allaganeye.gui`、`~/.cache/dev.allaganeye.gui`。

未実施時の記録:

- **WSL 到達不能でクリーンアップを実行できない場合**: `- WSL クリーンアップ: 未実施 (理由: WSL 到達不能。復旧後に scripts/wsl-gui-cleanup.sh --apply を実行)`
- **WSL には到達できるが依存不在で E2E を未起動の場合**: `- WSL クリーンアップ: 該当なし (理由: E2E 未起動のため実行生成物なし。環境復旧後の E2E 実行完了時に scripts/wsl-gui-cleanup.sh --apply を実施)`

## 報告 (Self-Test Report)

`### 実機検証 (machine-unverifiable)` に plain bullet (`-`) で記録する:

- 実行コマンド（例: `env -u TMPDIR bash scripts/wsl-gui-e2e.sh --workflow --keep-temp`）
- 検証した操作と結果（画面 / 操作 / 出力 MP4 / ffprobe の解像度・長さ・codec）
- スクリーンショットの実行時ファイル名・path と目視確認内容（Step 5 で `$RUN_DIR` を削除する前の確認記録として記載し、PNG の外部退避は不要）
- GPU 使用有無（NVENC / fallback / copy の別）
- 観測した異常、または「観測ゼロ」（異常を別 issue に切り離した場合はその issue 番号も 1 行で書く）
- クリーンアップ結果（実施済み＋残存確認空 / Step 5 の未実施・該当なし行のいずれか）
- 未実施の場合は `- GUI E2E: 未実施 (理由: ...)`

## Red Flags (浮かんだら STOP)

| 浮かんだ思考 | 現実 |
| --- | --- |
| 「mock / unit test が通ったから GUI 評価は完了」 | Iron Law 6 違反。実 Tauri バイナリを `scripts/wsl-gui-e2e.sh` で操作する |
| 「既存スモークが通ったから変更操作も確認できた」 | 変更操作が workflow に無ければ未検証。シナリオを同 PR で追加する |
| 「`npm run tauri dev` で目視したから OK」 | GUI 評価の標準機構は WSL headless GUI E2E。目視だけでは記録・再現が残らない |
| 「WSL が無いので skip」 | 未実施理由を 1 行記録し `AskUserQuestion` で実機検証依頼。無言 skip は Iron Law 6 / 3 点セット ② 違反 |
| 「テスト用の一時物を消すのは後で」 | クリーンアップ手順を実行し残存確認まで行う。WSL にゴミを残さない |
