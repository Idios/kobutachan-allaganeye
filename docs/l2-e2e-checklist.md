# L2 E2E Checklist (v0.2.0 リリース品質ゲート)

> **Status**: v0.2.0 リリース直前に Idios が手動実施
> **v0.4.0 追記**: L4 / L6 / L7 のハイライト導線を T1.7–T1.9 として追加した。`docs/release-process.md` の v0.4.0 固有項目 **M4 / M6** は本 doc の T1.7–T1.9 を指す
> **本 doc の用途**: 2 スコープ (GUI / installer) 合流後のリグレッション検出。`docs/release-process.md §94` v0.2.0 固有項目から本 doc を必須参照
> **GUI 評価 / CI 自動化方針**: GUI 変更の評価は WSL2 + Xvfb + WebDriver による実 Tauri バイナリ E2E（`scripts/wsl-gui-e2e.sh --workflow`）を標準機構とし、ローカル開発者向けに実行する（CI 非実行）。ルールは `AGENTS.md` §Iron Law 6、手順は [`docs/wsl-gui-test.md`](./wsl-gui-test.md)、運用は skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md)。v0.2.0 当時の手動 checklist（§3〜§6）は履歴として残す。採用判断と CI コストは §7 を参照

## §1 Overview

### 目的

L2 (v0.2.0) の 2 スコープ (`l2a-gui` / `l2b-installer`) が合流したリリース成果物 (Portable ZIP) で、ユーザーが体験する E2E フロー (動画 drop → detect → preview 編集 → export) のリグレッションを手動検出する。

### 位置付け

- `docs/release-process.md §94 v0.2.0 (L2: GUI サポート + ゼロ環境構築配布) 固有項目` のチェックリストから本 doc が必須参照される
- 既存 §97 Portable ZIP smoke test を T1 (§3 で定義) に置換 (集約)
- v0.2.0 時点では自動化は範囲外（現行の GUI 評価・自動化方針は §7 を参照）

### 成功条件

- T1 (基本フロー): 全 step expected 通過
- T2 (エラーリカバリ): 全 step expected 通過
- パフォーマンス目安 (§5 で定義) を満たす
- screenshot + evidence log が `logs/qa/v0.2.0/` 配下に保存

## §2 前提環境

| 項目 | 値 |
| --- | --- |
| OS | Windows 10/11 |
| サンプル動画 | `test-data/audio-20260408.mkv` (9 試合含む録画を default 推奨) |
| Portable ZIP | `allaganeye-v0.2.0-windows.zip` 展開済 |
| 同梱バイナリ健全性 | [#668](https://github.com/Idios/kobutachan-allaganeye/issues/668) のチェックが PASS していること (前提) |
| ffmpeg | 同梱 BtbN LGPL ビルドを使用、PATH に追加されていなくてもよい |

### 環境 variable

- `ALLAGANEYE_SAMPLE_VIDEO_DIR`: テスト動画ディレクトリ（既定 `test-data/`、Windows 側 clone）
- 未設定なら `[参照...]` ボタンで個別動画を選択 (T1.3 操作の代替経路)

### 出力先

- screenshot: `logs/qa/v0.2.0/T<N>-step<M>-<label>.png`
- evidence log: `logs/qa/v0.2.0/T<N>-step<M>-<label>.log`

## §3 T1: 基本フロー (正常系)

### T1.1 Portable ZIP 展開

**操作:**

1. `allaganeye-v0.2.0-windows.zip` を任意のディレクトリに展開
2. 展開後ディレクトリに `allaganeye.bat` / `allaganeye-gui.exe` / `bin/ffmpeg.exe` などが揃っていることを確認

**Expected:**

- 同梱物の存在を visual で確認
- [#668](https://github.com/Idios/kobutachan-allaganeye/issues/668) 同梱物健全性チェックが PASS する状態 (T1.2 で起動時 check)

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T1-step1-extracted.png` (展開後ディレクトリ)
- log: なし

### T1.2 CLI smoke + GUI 起動

> **背景**: Portable ZIP は別 exe 方式 ([#527](https://github.com/Idios/kobutachan-allaganeye/issues/527) 確定) で `allaganeye.bat` 引数なし (ダブルクリック) = GUI 起動 (v0.2.0+ [#617](https://github.com/Idios/kobutachan-allaganeye/issues/617)) / `allaganeye.bat <args>` = CLI / `allaganeye-gui.exe` 直接 = GUI。両経路の起動 smoke を本 step で集約 (`docs/release-process.md §94` line 99 と整合)。

**操作:**

1. `allaganeye.bat --version` を実行 (CLI 起動 smoke)
2. `allaganeye-gui.exe` をダブルクリックで起動 (GUI 直接起動 smoke)
3. `allaganeye.bat` をダブルクリック (引数なし) で GUI が起動することを確認 ([#617](https://github.com/Idios/kobutachan-allaganeye/issues/617) 経路 smoke)

**Expected:**

- 1 で正しい version 文字列 (`allaganeye 0.2.0`) が stdout に表示
- 2 で Tauri ウィンドウが開く (DropScreen 表示)
- 3 で `allaganeye.bat` ダブルクリック後 cmd ウィンドウが残らず Tauri ウィンドウが開く (DropScreen 表示)、引数なしダブルクリック経路 ([#617](https://github.com/Idios/kobutachan-allaganeye/issues/617)) が動作
- [#668](https://github.com/Idios/kobutachan-allaganeye/issues/668) 健全性 check が PASS した状態でモーダル表示なし
- `logs/error-YYYYMMDD.log` にエラー記録なし

**Evidence:**

- log: `allaganeye.bat --version` の stdout → `logs/qa/v0.2.0/T1-step2-cli-version.log`
- screenshot: `logs/qa/v0.2.0/T1-step2-launched.png` (起動直後の DropScreen)
- log: `allaganeye-gui.exe` 起動直後の `logs/error-YYYYMMDD.log` を copy → `logs/qa/v0.2.0/T1-step2-startup.log`
- screenshot: `logs/qa/v0.2.0/T1-step2-bat-double-click.png` (`allaganeye.bat` ダブルクリック → GUI 起動の cmd 残らない確認、[#617](https://github.com/Idios/kobutachan-allaganeye/issues/617))

### T1.3 サンプル動画 drop → detecting → complete

**操作:**

1. GUI ウィンドウに `test-data/audio-20260408.mkv` を drag & drop (または `[参照...]` ボタンで選択)

**Expected:**

- DropScreen → DetectingScreen に即時遷移
- フェーズバー (Detecting / Refining) が進行
- ライブログ panel に CLI stdout が行単位で stream
- 検知時間: ≤ 10 min (GPU mode、§5 パフォーマンス目安)
- 検知完了後 CompleteScreen に自動遷移
- 試合一覧に 9 件のカードが表示される

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T1-step3-detecting.png`, `T1-step3-complete.png`
- log: CLI stdout 全文 + 検知時間記録 → `logs/qa/v0.2.0/T1-step3-detect.log`

### T1.4 preview で境界 ±5s 調整

**操作:**

1. CompleteScreen で 1 試合のカードを double-click
2. PreviewScreen に遷移
3. 開始 / 終了境界を ±5s 範囲で調整
4. `[適用]` ボタンで保存

**Expected:**

- PreviewScreen で動画が再生可能 (axum video server 経由)
- 境界調整後 `metadata.json` に変更が反映される
- `[元に戻す]` ボタンが **enabled 状態であることを visual で確認** (押下はしない、復元動作は本 step のスコープ外)

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T1-step4-preview.png`, `T1-step4-applied.png`
- log: `metadata.json` の diff → `logs/qa/v0.2.0/T1-step4-metadata-diff.log`

### T1.5 export で 9 試合 MP4 書き出し

**操作:**

1. ExportScreen に遷移
2. `[全試合書き出し]` をクリック
3. 進捗が完了するまで待つ

**Expected:**

- 9 試合分の MP4 が `output/` 配下に生成
- export 時間: ≤ 3 min (copy mode、§5 パフォーマンス目安)
- ExportScreen 内 sub-label の text (`(NVENC)` / `(QSV)` / `(AMF)` / `libx264 (CPU)` のいずれか) を **visual 確認**、環境の GPU vendor と一致すること

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T1-step5-exporting.png`, `T1-step5-done.png`
- log: ExportScreen 内部ログ + 出力 MP4 一覧 → `logs/qa/v0.2.0/T1-step5-export.log`

### T1.6 出力検証 (合計時間 ±1s)

**操作:**

> **`metadata.json` の場所**: `allaganeye split` で `-o output/` 指定時は `output/metadata.json` に書かれる (CLI default)。GUI workflow では入力動画と同じディレクトリの `metadata.json` を参照する場合があるため、本 step では実際の path を確認してから `$METADATA_JSON` 変数に代入して使う (例: `export METADATA_JSON=output/metadata.json`)。

1. 出力された 9 試合 MP4 の duration 合計を `ffprobe` + `awk` で取得:

   ```bash
   # 合計時間を計算 (ffprobe 出力を秒単位で sum)
   for f in output/*.mp4; do
     ffprobe -v error -show_entries format=duration -of csv=p=0 "$f"
   done | awk '{sum += $1} END {print sum}'
   ```

2. 元動画の試合領域 timestamp 合計を `metadata.json` から `jq` で抽出 (実 schema は `docs/metadata-spec.md` §Match line 90-91 で `start_time` / `end_time`):

   ```bash
   jq '[.matches[] | .end_time - .start_time] | add' "$METADATA_JSON"
   ```

3. 1 と 2 の差分を計算し、絶対値が ≤ 1.0 であることを確認

**Expected:**

- 差分 ≤ 1s (合計時間ベース)

**Evidence:**

- log: `ffprobe` 結果 + 差分計算結果 → `logs/qa/v0.2.0/T1-step6-duration-check.log`

### T1.7 KO / ASSIST 検出 → highlights 生成 (L4 / L6)

**操作:**

1. CompleteScreen で `[⬦ KO / ASSIST を検出]` をクリックし IndicatorsScreen へ遷移
2. 対象試合を選んで実行 (探索領域は自動。失敗時は手動指定 fallback を使う)
3. 完了後、`metadata.json` の `events[]` / `highlights[]` を確認

**Expected:**

- 実録画で `events[]` が 0 件ではない (KO / ASSIST の時刻が入る)
- `highlights[]` が同じ write で入り、各要素に `score` / `start` / `end` / `event_positions` がある
- GUI の結果行が KO / ASSIST 件数と区間数を表示する
- 未検出だった場合は警告が `warnings[]` に記録され、画面に理由が出る (無反応にならない)

**Evidence:**

- screenshot: `logs/qa/v0.4.0/T1-step7-indicators.png`
- log: `jq '.events | length, (.highlights // [] | length)' "$METADATA_JSON"` → `logs/qa/v0.4.0/T1-step7-events.log`

### T1.8 スコア順ハイライトの範囲確認と切り抜き (L7)

**操作:**

1. CompleteScreen で `[⬦ クリップ切り抜き]` をクリックし ClipsScreen へ遷移
2. 並び順が「スコア順」であること、各候補にスコア badge が出ることを確認
3. 並び順を「時刻順」に切り替えて元に戻す
4. 上位 N 件 (`3` など) を入力し、`[⬦ 上位 N 件を切り抜く]` でまとめて切り抜く
5. 完了後、結果ブロックの書き出しパスと出力先で生成 MP4 を確認する

**Expected:**

- スコア順 / 時刻順の切替が両方向で動く。スコア列は `highlights[]` の値で、GUI 側で再計算しない
- 上位 N 件で **スコア降順の先頭 N 件だけ**が切り抜かれる
- `highlights[]` が無い旧 metadata ではスコア列が出ず、発生順のまま (クラッシュしない)
- `pre-0.5.0` の `metadata.json`（`detection_params.no_audio` が `true` / `false` のもの）をそのまま読み込める（`M7`）。一方、`v0.5.0` 以降の新規出力には `no_audio` が含まれない
- N に不正値 (0 / 非数値) を入れると理由が表示され、実行されない

**Evidence:**

- screenshot: `logs/qa/v0.4.0/T1-step8-clips-score.png`, `T1-step8-clips-top.png`
- log: 出力 MP4 一覧と各 duration (`ffprobe`) → `logs/qa/v0.4.0/T1-step8-clips.log`

### T1.8b ダイジェスト結合と解像度 / fps オプション (#1228)

**操作:**

1. ClipsScreen で「形式」が `無劣化 (copy)` の間、「解像度」「fps 上限」が disabled かつ `元のまま` 表示であることを確認する
2. 「形式」を `再エンコード (h264)` に切り替え、「解像度」を `縦長 9:16（1080×1920・上下ぼかし）`、「fps 上限」を `上限 30fps` に変更する
3. 「ダイジェスト並び順」で `発生順` / `スコア順` を切り替え、必要に応じて「個別クリップも残す」をオンにする
4. `[⬦ ダイジェスト 1 本にまとめる]` をクリックし、完了後に `digest.mp4` の解像度・fps・長さ・音声同期を確認する
5. 同名 `digest.mp4` が存在する状態でもう一度 `[⬦ ダイジェスト 1 本にまとめる]` を押し、`[上書きして切り抜く]` で再実行できることを確認する

**Expected:**

- `copy` と `h264` を往復すると選択中の「解像度」「fps 上限」が保持される
- `digest.mp4` が 1 本だけ生成され（`個別クリップも残す` オフ時）、`.allaganeye-part.*` の一時ファイルが残らない
- `ffprobe` で `codec_name=h264`、指定解像度（縦長 9:16 は `1080x1920`）、および指定 fps 上限以下であることを確認できる
- CLI `allaganeye clips "$METADATA_JSON" --rank --digest --codec h264 --resolution 1080x1920 --fps 30` と同じ結合結果になる（`highlights[]` が無い録画では `--rank` なし。GUI で上位 N 件・`スコア順`・`個別クリップも残す` を指定した場合は `--top N` / `--digest-order score` / `--keep-clips` を併用する）

**Evidence:**

- screenshot: `logs/qa/v0.5.0/T1-step8b-digest.png`
- log: `ffprobe` 出力と CLI 比較結果 → `logs/qa/v0.5.0/T1-step8b-digest.log`

### T1.9 CLI 等価経路 (clips --rank --top)

**操作:**

1. T1.8 と同じ `metadata.json` に対し `allaganeye clips "$METADATA_JSON" -o logs/qa/v0.4.0/cli-clips --rank --top 3` を実行

**Expected:**

- GUI の上位 3 件と同じハイライトが同じ順で選ばれる (スコアは CLI / GUI で同一)
- 前後マージン (`--pre` / `--post`) の既定値で尺が想定どおり
- `--event-index` の手動 1 件経路も引き続き動く

**Evidence:**

- log: CLI stdout と出力 MP4 一覧 → `logs/qa/v0.4.0/T1-step9-cli-clips.log`

## §4 T2: エラーリカバリ

> **障害注入手段**: 本 spec で **(a) export 中に Tauri × ボタンで process kill** を採用 (再現性高、[#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) と動作定義が連動)。別 (b) read-only path / (c) input 削除 は OS 依存で除外 (spec §4.3)
>
> **前提**: [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) (ffmpeg 中断と graceful kill) の実装が前提。**[#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) 完了前は T2 を skip 可、ただし checklist 本体には記述しておく** (将来の T2 enable 時にすぐ実施可能)

### T2.1 障害注入: export 中に Tauri × ボタンで process kill

**操作:**

1. T1.5 と同じ手順で export を開始 (9 試合の書き出し)
2. **5 試合目以降の出力中** で Tauri ウィンドウの × ボタンをクリック
3. confirm dialog ([#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) 実装) で `[OK]` を選択
4. アプリが graceful kill → 終了

**Expected:**

- confirm dialog が表示される
- `[OK]` で子 ffmpeg process が graceful kill (SIGTERM 相当)
- アプリがクラッシュなく終了 (Rust panic / JS error なし)

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T2-step1-confirm-dialog.png`, `T2-step1-cancelled.png`
- log: `logs/error-YYYYMMDD.log` を copy → `logs/qa/v0.2.0/T2-step1-error.log` (panic / 例外なし確認)

### T2.2 完成 MP4 の保護

**操作:**

1. `output/` ディレクトリを開く
2. 既に書き出し完了済の MP4 (kill 直前まで完成していた試合) を確認

**Expected:**

- 完成済 MP4 (4-5 試合分相当) は破損なく残る
- kill 時に出力中だった 1 試合分の MP4 は incomplete または 0 byte の可能性あり (許容)
- 未着手の試合は `output/` に MP4 ファイルが存在しない

**Evidence:**

- log: `output/*.mp4` 一覧 + 各 MP4 の duration (`ffprobe`) → `logs/qa/v0.2.0/T2-step2-output-state.log`

### T2.3 失敗試合のエラー表示 UI 検証

**操作:**

1. アプリを再起動 (`allaganeye-gui.exe` 再実行)
2. 前回 metadata.json が自動 restore ([#574](https://github.com/Idios/kobutachan-allaganeye/issues/574) で実装予定、未実装なら手動で再 drop)
3. ExportScreen を確認

**Expected:**

- **[#574](https://github.com/Idios/kobutachan-allaganeye/issues/574) 実装後**: 前回 export の状態が CompleteScreen / ExportScreen に自動 restore される
- **[#574](https://github.com/Idios/kobutachan-allaganeye/issues/574) 未実装時 (代替: 手動 drop)**: アプリ再起動後、サンプル動画を再 drop し ExportScreen に到達。前回失敗 / 未完了試合に notice / fallback マーカー ([#591](https://github.com/Idios/kobutachan-allaganeye/issues/591) fallback notice + 本 spec の error UI 拡張) が表示される
- ユーザーが失敗試合のみ再 export 可能

**Evidence:**

- screenshot: `logs/qa/v0.2.0/T2-step3-restored.png`, `T2-step3-error-ui.png`
- log: `logs/error-YYYYMMDD.log` の最新 + 再起動後の起動 log → `logs/qa/v0.2.0/T2-step3-restart.log`

### T2.4 v0.5.0 中断後始末の実機確認（M10 / #1230）

`v0.5.0` では、`T2.2` の旧注記（不完全または 0 byte を許容）に代わり、一時ファイル `.allaganeye-part.*` の即時削除と完了済み MP4 の無傷保護を確認する。

**操作:**

1. `copy` および `h264`（NVENC）のそれぞれで、複数本の書き出しまたはクリップ作成を開始する
2. 1 本以上が完了したあと、次ファイルの出力中にキャンセル（またはウィンドウ × で中断）する
3. 出力フォルダ直下のファイル一覧を確認し、完了済み MP4 を `ffprobe` で検査する

**Expected:**

- 書きかけの `.allaganeye-part.*` が即座に削除され、出力フォルダに残らない
- 中断前に完了していた MP4 が破損せず、`ffprobe` で正常に再生時間とストリームを読める
- 未着手の出力ファイルが存在しない

**Evidence:**

- log: 出力フォルダのファイル一覧と完了済み MP4 の `ffprobe` 出力 → `logs/qa/v0.5.0/T2-step4-cancel-cleanup.log`

### T2 skip 条件

- [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) 未マージ時は T2 全 step を skip し、checklist には「[#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) マージ後に実施」と注記
- [#574](https://github.com/Idios/kobutachan-allaganeye/issues/574) 未マージ時は T2.3 expected の「自動 restore」を「手動 drop で代替」と注記

### T2 障害注入 (b) (c) を採用しない理由 (spec §4.3 抜粋)

- (b) read-only path: OS / FS 依存 (NTFS read-only attribute, Windows ACL) で再現性低
- (c) input 削除中: Windows FS lock により export 中の削除が拒否される可能性、再現困難

## §5 パフォーマンス目安

| 計測対象 | 目安 | 計測手段 |
| --- | --- | --- |
| 検知時間 (GPU mode) | ≤ 10 min | DetectingScreen の経過時間表示 + CLI verbose 出力 |
| 9 試合 export (copy mode) | ≤ 3 min | ExportScreen 進捗 + CLI verbose |
| GUI seek p95 | ≤ 200 ms | PreviewScreen で 1 試合ロード → 試合内一様分布で 30 random seek を実施し、各 seek の `seeking` event 発火から対応する `seeked` event 着火までの interval を 30 サンプル取得 → P95 (= 28 番目に小さい値) を採用。DevTools Performance タブで record |

### 計測の record

- 各値を `logs/qa/v0.2.0/perf-summary.log` に記載
- 目安超過時は **目安充足ラインまでパフォーマンス改善** または **目安を緩和する根拠を Idios 判断で記録**

## §6 成功基準

- [ ] T1.1-T1.6 全て expected 通過
- [ ] T1.7-T1.9 全て expected 通過 (L4 / L6 / L7 導線、v0.4.0)
- [ ] T2.1-T2.3 全て expected 通過 ([#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) 未マージ時は skip 注記)
- [ ] §5 パフォーマンス目安 全項目を実測値で satisfy
- [ ] 9 試合 MP4 が全て `output/` に生成
- [ ] `logs/qa/v0.2.0/` 配下に screenshot + evidence log が保存される
- [ ] T1.6 合計時間差分 ≤ 1s

## §6.5 v0.5.0 L5 OBS プラグイン手動検証（M8 / M9）

`v0.5.0` の別配布 OBS プラグイン（`#1107`）は、Windows 実機で以下の `M8` / `M9` を実施する。手順の詳細は [OBS プラグイン導入ガイド](obs-plugin-guide.md) を参照する。

### M8: 別配布 2 アセットの導入・完全削除二段 smoke

- [ ] **通常版 OBS 向けインストーラ `.exe`（`allaganeye-obs-plugin-v<version>-windows-installer.exe`）**:
  - OBS Studio 33 起動中に実行すると導入が阻止される
  - SmartScreen（「詳細情報」→「実行」）と UAC 承認後に `C:\ProgramData\obs-studio\plugins\allaganeye-obs\` へ配置される
  - OBS 33 を起動すると「ドック」→「Allagan Eye」が表示され、OBS ログに `[allaganeye-obs] loaded` が記録される
  - OBS 33 起動中に Windows「設定 → アプリ」からアンインストールすると削除が阻止される
  - OBS 33 終了後にアンインストールすると配置フォルダ配下が残骸ゼロで削除され、`config.json` の残置 / 削除を選択できる
- [ ] **Portable 版 OBS 向け `.zip`（`allaganeye-obs-plugin-v<version>-windows.zip`）**:
  - ZIP のプロパティ「許可する」→ 展開 → `<OBS フォルダ>\plugins\allaganeye-obs\` 配置で OBS 33 に読み込まれる
  - 配置フォルダの削除だけでアンインストールが完了し、レジストリへの書き込みが残らない

### M9: 実機 OBS Studio 33 通し録画検証

- [ ] 使用した OBS Studio のバージョンを明記する
- [ ] 案 3b（既定）で実録画を実施し、録画停止後に試合分割（任意で `clips` / `minimap`）が自動完了し、録画フレームドロップ 0 を確認する
- [ ] 出力された `<録画名>_allaganeye\metadata.json` を `allaganeye-gui.exe` で読み込み、試合境界・設定・出力結果が GUI / CLI と一致することを確認する
- [ ] ドック画面の実機スクリーンショット（通常状態 / 設定展開状態）を撮影し、`docs/obs-plugin-guide.md` への添付可否を確認する

## §7 CI 自動化方針

### 現行方針 (v0.4.0 以降)

- **GUI 変更の評価は WSL2 + Xvfb + WebDriver による実 Tauri バイナリ E2E を標準機構とする**。`scripts/wsl-gui-e2e.sh --workflow` が detect → export → minimap crop → clip cut を実 Tauri バイナリ（`tauri-driver` + `WebKitWebDriver`）に対して実行し、出力 MP4 を `ffprobe` で検証する
- 実行環境は WSL2 (Ubuntu 24.04) + Xvfb + `tauri-driver` + `WebKitWebDriver`。前提パッケージ・実行手順・クリーンアップは [`docs/wsl-gui-test.md`](./wsl-gui-test.md)、運用手順は skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md)、ルールは `AGENTS.md` §Iron Law 6 を参照
- 実行場所は**ローカル開発者の WSL2**。CI では実行しない。既存の Linux CI job `gui-rust-linux` は Linux 向けのビルドと `cargo test --lib --no-default-features` のみを担当し、Xvfb / WebDriver / 実バイナリ起動は行わない
- `vitest` は UI ロジック・コンポーネント・store の高速な単体検証を担い、実 Tauri バイナリ操作の代替にはしない（分界: UI 単体は `vitest`、実画面操作と CLI / ffmpeg / ファイル出力は `scripts/wsl-gui-e2e.sh --workflow`）
- fixture は大容量録画を使わない:
  - smoke: `tests/fixtures/smoke_3s.mp4`（3 秒）
  - `--workflow`: `scripts/e2e/prepare-workflow.mjs` が ffmpeg の `testsrc2` で合成動画（既定 60 秒 / 320×180 / 10fps）を生成し、検知キャッシュと bootstrap `metadata.json` を置く。実試合の動画は不要
- E2E 本体は `AE_E2E_TIMEOUT`（既定 180 秒）で timeout される。別途 frontend build と Rust debug build が先行し、build 時間は環境依存（`--skip-build` で再利用可能）

### 採用しなかった候補と理由

| 候補 | 判定 | 理由 |
| --- | --- | --- |
| Playwright + Tauri webview | 不採用 | リポジトリの既存 Playwright 利用は `scripts/capture-readme-screens.mjs` の Vite dev + サンプル metadata による README スクリーンショット撮影のみで、実 Tauri バイナリを操作しない。Playwright は実 Tauri の WebView2 / WebKitGTK に接続する公式経路を持たず、Rust command・CLI subprocess・ffmpeg を含む実経路を検証できない。Tauri 公式の WebDriver 経路（`tauri-driver` + プラットフォームの WebDriver）で実バイナリを操作する方式を採用した |
| Tauri mock driver | 不採用 | frontend の IPC をモックに置き換える評価用 driver で、Rust command / CLI subprocess / ffmpeg / 実 WebView 描画を検証できない。mock の pass を GUI 評価完了としない `AGENTS.md` §Iron Law 6 / skill `gui-eval` の方針に合わない |

### CI 実行コストの見積

| 項目 | 見積 | 根拠 |
| --- | --- | --- |
| Windows runner の増設 | 不要 | GUI の CI job は既存の `gui-rust` (windows-latest) と `gui-rust-linux` (ubuntu-latest) のままで、WSL E2E は CI に載せない |
| Linux CI (`gui-rust-linux`) | 既存 job の範囲内 | Linux WebKitGTK 依存を入れて `cargo test --lib --no-default-features` を実行する。Xvfb / WebDriver / 実バイナリ起動は行わない |
| WSL E2E の実行コスト | 開発者ローカルのみ | `scripts/wsl-gui-e2e.sh` はローカル実行前提。CI の runner 時間・分課金は増えない |
| fixture の配布・取得コスト | なし | 合成動画を実行時に生成する（`scripts/e2e/prepare-workflow.mjs`）。試合動画 fixture を repo / CI に置かない |
| E2E 本体の実行上限 | 180 秒（既定） | `scripts/wsl-gui-e2e.sh` が `AE_E2E_TIMEOUT`（既定 180）で `scripts/e2e/gui-smoke.mjs` を timeout する。build 時間は別途（環境依存） |

### #671 確認項目との対応

| #671 の確認項目 | 判定 / 根拠 |
| --- | --- |
| 1. Playwright + Tauri webview の feasibility 検証 | 不採用。理由は「採用しなかった候補と理由」 |
| 2. Tauri mock driver の Phase 0 評価 | 不採用。frontend-only mock は実バイナリ E2E の代替にならないため Phase 0 評価は実施せず、実バイナリ + WebDriver 方式を採用した |
| 3. CI 実行コスト見積 | 「CI 実行コストの見積」のとおり。Windows runner 追加なし・`gui-rust-linux` は既存範囲・WSL E2E はローカル・fixture は合成生成 |
| 4. 既存 vitest と切り分けた spec / scope | 「現行方針」の vitest / E2E の分界を参照 |
| 5. 採用案決定後の実装 | PR [#1231](https://github.com/Idios/kobutachan-allaganeye/pull/1231) で実装済み |

### v0.2.0 方針 (当時の記録)

- **手動 checklist 主体**（本 doc §3〜§6）のみ
- CI 実行は対象外
- Idios 実機（Windows + `ALLAGANEYE_SAMPLE_VIDEO_DIR` 設定済）で実施

> 上記は v0.2.0 リリース当時の記録。現行の採用判断と CI 方針は本節冒頭「現行方針 (v0.4.0 以降)」を正とする。

## §8 References

- [`docs/wsl-gui-test.md`](./wsl-gui-test.md) — GUI 評価の標準機構 (WSL2 + Xvfb + WebDriver) の手順・クリーンアップ
- skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md) — GUI 評価の運用
- [`docs/gui-development.md`](./gui-development.md) — GUI 開発ガイド (CI 構成)
- [`docs/obs-plugin-guide.md`](./obs-plugin-guide.md) — OBS プラグイン導入ガイド（M8 / M9 参照先）
- [`docs/obs-e2e-test.md`](./obs-e2e-test.md) — Portable OBS 33.0.3 自動 E2E 手順（G12）
- [`docs/release-process.md` §94 v0.2.0 (L2: GUI サポート + ゼロ環境構築配布) 固有項目](./release-process.md#v020-l2-gui-サポート--ゼロ環境構築配布-固有項目) — 本 doc を必須参照
- [`docs/l2-workflow.md` §実機検証 trigger 表](./l2-workflow.md) — 実機検証ルール
- [`docs/ui-architecture.md` §5 preview](./ui-architecture.md#5-各画面の-phase-state) — preview 画面の状態機械
- [`docs/axum-video-server.md`](./axum-video-server.md) — preview 画面の動画配信仕様 (T1.4 関連)
- [#668](https://github.com/Idios/kobutachan-allaganeye/issues/668) — Portable ZIP 同梱バイナリ健全性 (本 doc 前提)
- [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) — ffmpeg 実行中の安全な中断 (T2 障害注入 (a) の実装前提)
- [#574](https://github.com/Idios/kobutachan-allaganeye/issues/574) — 前回 metadata 自動再現 (T2.3 expected の前提)
- [#591](https://github.com/Idios/kobutachan-allaganeye/issues/591) — H.264 GPU encoder auto-select / fallback notice (T1.5 / T2.3 関連)
