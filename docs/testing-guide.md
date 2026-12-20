# テスト実行ガイド

テストの実行方法、環境設定、およびトラブルシューティングのガイド。

テストの書き方（命名規則・fixture 配置等）は [`docs/coding-conventions.md`](coding-conventions.md) を参照。

## テスト実行コマンド

```bash
# 全テスト（slow マーカー除外）
pytest

# slow マーカー付きテストのみ（実動画が必要）
pytest -m slow

# slow を含む全テスト
pytest -m ""

# 特定のテストファイル
pytest tests/test_detector.py

# 特定のテスト関数
pytest tests/test_detector.py::test_function_name

# 詳細出力
pytest -v
```

### マーカー

| マーカー | 用途 | デフォルト |
| --- | --- | --- |
| `slow` | 実動画ファイルが必要なテスト全体（下記サブマーカーのスーパーセット） | 除外 |
| `slow_probe` | `probe_video()` のみ使用するテスト | 除外 |
| `slow_detect` | `detect_match_boundaries()` を実行するテスト | 除外 |
| `slow_pipeline` | `run_split()` 全パイプラインを実行するテスト | 除外 |
| `slow_gpu` | GPU アクセラレーション必須テスト | 除外 |
| `baseline_regen` | ベースライン再生成時のみ必要なテスト | 除外 |

`slow` および `baseline_regen` マーカーは `addopts = "-m 'not slow and not baseline_regen'"` で除外される。「slow はサブマーカーのスーパーセット」契約は `tests/conftest.py` の collection hook が機械的に強制しており、`slow_*` サブマーカーを単独付与すると、違反 item を collect する pytest 実行 (bare / `-m` 指定 / CI を含む) が `UsageError` (exit 4) で fail する (#812)。未登録マーカーの typo (例: `slow_detec`) は ini option `strict_markers = true` (pyproject.toml) が collection エラーで弾く (#812。addopts 内の `--strict-markers` は pytest 9.x で no-op のため不可)。

### マーカーの使い分け

```bash
# 高速サニティチェック（probe のみ、~30秒）
pytest -m slow_probe

# 検出テストのみ（~15-30分/録画）
pytest -m slow_detect

# 全パイプラインテスト（~20-40分/録画）
pytest -m slow_pipeline

# GPU テストのみ
pytest -m slow_gpu

# slow テスト全体（サブマーカー全含む。baseline_regen 付きテストも slow を
# 併せ持つため、現状は下の "slow or baseline_regen" と同一集合になる、#812）
pytest -m slow

# baseline_regen 含む全テスト（ベースライン再生成時の明示形）
pytest -m "slow or baseline_regen"
```

### KO / ASSIST の GT 突合ハーネス (`tests/test_indicators_gt.py`)

`allaganeye indicators` の検出精度を **recall / precision** で評価する (`slow` マーカー)。
GT は `tests/fixtures/indicators_gt/*.json` に人間が裁定した表示の一覧として置いてある。

```bash
# 全ケース (2 本は全区間 0.1 秒走査、他 HUD 1 本は窓のみ) = 約 8 分
# 環境変数は未設定でよい (既定の test-data/ を使う)
pytest -m slow tests/test_indicators_gt.py
# 実測値 (recall / precision / missed / extra) を表示する
pytest -m slow tests/test_indicators_gt.py -s
```

- 評価は**切り抜き単位**（区間の開始が ±0.5 秒以内）。近接表示の分割 / 併合は問わない
- しきい値は KO / ASSIST 別に recall >= 0.8 / precision >= 0.8（元 issue の初期案）
- 全区間走査は CI では実行しない（サンプル動画が無い）。**検出ロジックを変えた PR では
  ローカルでこのハーネスを回し、数値を PR 本文に載せる**
- 実測値の正は [`docs/superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md`](superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md) §7.9

### エリアマップ GT の被覆ガード (`tests/test_areamap_slow.py`、#997)

エリアマップ提案の slow テストは GT manifest `tests/baselines/v0.3.0/areamap-gt.json` の case を検証する。`tests/test_areamap_slow.py` は全体が `slow` のため CI では走らない。そこで、CI で常時走る `tests/test_areamap.py` が次を検査する。

- manifest の全 `(video_id, t)` が `_EXPECTED_GT_CASES` と一致する
- pin 済みの全 case が、per-case テストで assert されるか、`_EXCLUDED_GT_CASES` に理由付きで記録されるかのどちらか一方に入る。assert 済みの集合は per-case テストの `("video_id", "t")` parametrize から読み出す
- positive case は `visible=true` かつ bbox あり、negative case は `visible=false` である

GT に case を足すときは、同じ変更で `_OBS_POSITIVE_GT_CASES` / `_MASKED_POSITIVE_GT_CASES` / `_NEGATIVE_GT_CASES` / `_EXCLUDED_GT_CASES`（理由必須）のどれかに入れる。入れ忘れると `test_areamap_gt_coverage_is_complete` が失敗する。

### 開発時の推奨テスト実行パターン

1. **コード変更後**: `pytest`（ユニットテストのみ、数秒）
2. **PR 作成前**: `pytest -m slow`（全 slow テスト。baseline_regen 付き class も含む、#812）
3. **検出アルゴリズム変更時**: `pytest -m "slow or baseline_regen"`（ベースライン検証含む）
4. **probe 周りの変更確認**: `pytest -m slow_probe`（高速確認）

## サンプル動画データの設定

実動画を使うテスト（`slow` マーカー付き）は、リポジトリ直下の `test-data/` に置いたテスト用動画を使う（`.gitignore` 済み、コミットしない）。実動画テストと原本の保全は **Windows 側担当** です（[`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)）。環境変数 `ALLAGANEYE_SAMPLE_VIDEO_DIR` を設定した場合だけ `test-data/` の代わりにそのディレクトリを使う。

```bash
# Windows（既定のまま test-data/ を使うなら設定不要）
set ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data

# Linux / macOS
export ALLAGANEYE_SAMPLE_VIDEO_DIR=test-data
```

- `test-data/` が無い場合（WSL2 側 clone / CI）、`sample_video_dir` fixture を使うテストは自動的にスキップされる（テスト失敗にはならない）
- OBS 長時間録画: `test-data/obs-YYYYMMDD.mkv`（30-80GB、複数試合を含む）
- 手動で試合分割済みの MP4: `test-data/obs-YYYYMMDD_N.mp4`

### テストデータの集約（`test-data/`）

2026-12-18 に、E: / F: ドライブに散在していた使用動画 40 ファイル（約 622 GB）を Windows 側 clone の `test-data/` に集約し、ASCII 名へ改名した。コピーはリポジトリに登録しない（`.gitignore` の `test-data/`）。

| 用途 | 新しい名前（`test-data/` 相対） | 元の場所 |
| --- | --- | --- |
| OBS baseline（5 本） | `obs-20260116.mkv` / `obs-20260118.mkv` / `obs-20260119.mkv` / `obs-20260127.mkv` / `obs-20260209.mkv` | `E:/royalstraightflesh/videos`（`20260116/…` 等のサブディレクトリ配下） |
| OBS 手動分割 | `obs-20260116_1..7.mp4` / `obs-20260118_1..6.mp4` / `obs-20260119_1..9.mp4` / `obs-20260127_1..3.mp4` | `E:/royalstraightflesh/videos/<日付>/YYYYMMDD_N.mp4` |
| 音声 primary | `audio-20260408.mkv` | `E:/videos/2026-04-08 21-14-05.mkv` |
| masked 録画 | `masked-20260527.mkv` / `masked-20260529.mkv` | `E:/allaganeye-samples/20250527-29/20250527-29/` |
| VTuber VOD | `vtuber-gyawa.mp4` / `vtuber-kyuma.mp4` / `vtuber-shirurori.mp4` / `vtuber-meteor.mp4` / `vtuber-shinryu.mp4` / `vtuber-shikke.mp4` | `E:/allaganeye-samples` 直下（gyawa は `E:/videos/gyawa_vatos` にも重複） |
| areamap GT クリップ | `masked-20260529-m001.mp4`（`masked-20260529.mkv` の match 1 を split） | 再生成 (#1248) |

- `masked-20260529-m001.mp4` は `tests/baselines/v0.3.0/areamap-gt.json` の masked-a29-m001 用に `masked-20260529.mkv` から再生成した (#1248)。match 1 の境界は committed baseline `tests/baselines/v0.3.0/masked-20260529.metadata.json`（`python -m allaganeye detect test-data\masked-20260529.mkv -o <out> --no-cache` と同コマンド・allaganeye 0.3.2 / commit db7f5d48 の出力、432.5-1247.5 秒）を使い、`python -m allaganeye split --from-metadata <match 1 のみに絞った metadata> -o <clips>` で `match_001.mp4` を切り出した。t=200 / t=400 のフレームは GT bbox `[0.0, 0.171, 0.151, 0.429]` に一致する
- 原本・バックアップの同一性台帳は `tests/baselines/source-videos.sha256.json`（root `allaganeye-samples` の `masked-20260529-m001.mp4` を追加済み。`test-data/` の新しい名前は台帳の旧パスと対応する）

#### WSL2 エージェント向けの注意

`test-data/` は **Windows 側の clone にのみ存在する**（`E:\projects\kobutachan-tools\kobutachan-allaganeye\test-data\`）。WSL2 側 clone は ext4 にあり、`test-data/` を git で取得できない（gitignore 済み）。

- WSL2 のエージェントは `test-data/` を探したり作成したりせず、`pytest -m slow` 系のテストをスキップさせる（`test-data/` が無いので fixture が自動 skip する）
- 数 100 GB の動画を WSL2 ext4 にコピーしない。実動画テストが必要なら Windows 側で実行する（[`docs/l2-workflow.md`](l2-workflow.md#二拠点並列開発-wsl2--windows)）
- WSL2 から中身を確認したい場合だけ `/mnt/e/projects/kobutachan-tools/kobutachan-allaganeye/test-data/` を read-only で参照する（そこをビルド・テストの作業ディレクトリにしない）

### VTuber 検証用 VOD (`ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER`)

L3 の VTuber/masked 系 slow テスト（`tests/test_l3_phase2_parity.py` / `tests/test_vtuber_region_e2e.py` / `tests/test_vtuber_gt_regression.py` / `tests/test_areamap_slow.py` の masked ケース）は、`ALLAGANEYE_SAMPLE_VIDEO_DIR` とは別の VOD 置き場を `ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER` で参照する（未設定時の既定: `test-data/`）。

- 配置: `test-data/vtuber-*.mp4`（配信者別の FF14 FL VOD）と `test-data/masked-*.mkv`（masked 録画）。未配置の場合、該当テストは skip される
- 空文字で設定した場合も未設定と同様に既定 path (`test-data/`) へフォールバックする（`os.environ.get(...) or` 規約で統一）
- `tests/test_vtuber_gt_regression.py` は release gate **G3** ([`docs/release-process.md`](release-process.md) §レイヤーリリース受け入れゲート) の実体 (#895 P3 / PR #915)。6 source GT のうち gyawa のみ別 root を使い、`ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA`（既定 `test-data/`）で解決する (#915 F18 で絶対 path 直書きを廃止)
- `ALLAGANEYE_VTUBER_GT_REQUIRE_ALL=1` を設定すると、VOD 不在による skip を fail に格上げできる。「6 source gate が silent に 5 source へ縮退」する事故の検出用 (#915 F18)

### 音声統合テスト primary 録画 (`ALLAGANEYE_AUDIO_TEST_VIDEO`)

`tests/test_audio_integration.py::test_primary_recording_fanfare_coverage` は、`audio/refs/fanfare.npz` を生成する際に使用した**そのままの**録画を必要とする。`ALLAGANEYE_SAMPLE_VIDEO_DIR` とは別名（`audio-20260408.mkv`）で `test-data/` に置く。

- **指定変数**: `ALLAGANEYE_AUDIO_TEST_VIDEO`（未設定時の既定: `test-data/audio-20260408.mkv`）
- **対象ファイル**: `test-data/audio-20260408.mkv` (39 GB、full OBS 録画、8 fanfare starts を含む。元は `E:\videos\2026-04-08 21-14-05.mkv`)
- **理由**: `fanfare.npz::metadata.source_filename` が指す特定ファイル。OBS baseline とは別の録画のため、専用名で置く

実行例:

```bash
ALLAGANEYE_AUDIO_TEST_VIDEO="test-data/audio-20260408.mkv" \
ALLAGANEYE_SAMPLE_VIDEO_DIR="test-data" \
python -m pytest -m slow tests/test_audio_integration.py -v
```

primary 8/8 で ~30s。cumulative sample-dir tests (~90s) と合わせて音声統合の baseline をカバーする。

## サンプル動画/GT データの保全 ([#869](https://github.com/Idios/kobutachan-allaganeye/issues/869))

前 § までの実動画データは再入手不能な録画を含み、E: 単一コピーの喪失 = 実動画 baseline gate / GT 突合の恒久不能化となる (bus factor 1)。2026-07-07 に以下の保全方針を決定した。テスト実行で使う動画は 2026-12-18 に `test-data/` へ集約済みで、本節はその**原本** (E: / F:) の保全と同一性台帳を扱う。

### 方針 (対象・先・周期)

| 項目 | 決定 |
| --- | --- |
| 対象 | **検証依存セット (49 ファイル、~637 GiB)** = GT/baseline 台帳が参照する全動画 (下表)。台帳外の自録画・再生成可能な検知/分割出力・重複 zip は対象外 |
| 先 (第 2 系統) | `F:\allaganeye-backup\` (E: とは別物理ディスクの内蔵 HDD) へ robocopy cold copy |
| 先 (第 3 系統) | 筐体外の系統を 1 つ追加する。方式 (外付け HDD / クラウド cold storage / 併用) の選定・購入・初回コピーは Idios 判断 |
| 周期 | 定期実行ではなく**新規 baseline/GT 動画の追加時に都度コピー + 台帳更新**。release gate 時に checksum 照合で健全性を確認 |
| 台帳 | [`tests/baselines/source-videos.sha256.json`](../tests/baselines/source-videos.sha256.json) に全対象の SHA-256 + size を記録 (repo = GitHub 側にも残る)。ドライブ故障後の復元・再入手時の同一性検証に使う |

#### 実施状況

上表は **2026-07-07 に決めた方針**であって現状ではない。現状は次のとおり:

| 系統 | 状態 |
| --- | --- |
| 第 2 系統 (`F:`) | **完了** (#869) |
| 第 3 系統 (筐体外) | **未着手**。[#882](https://github.com/Idios/kobutachan-allaganeye/issues/882) で追跡中 |

`F:` は `E:` と**同一筐体内の内蔵 HDD** なので、ディスク単体故障には耐えるが **PC 全損・ランサム・盗難に対しては現状 2 系統とも無防備**である。第 3 系統はその穴を塞ぐためのもので、未着手である以上その穴は今も開いている。

#### 台帳と原本の照合記録

**台帳 = 実在保証ではない。** これまでに実行した突合の結果を、実施時期つきで残しておく。

| 系統 | 照合の実施時期 | 結果 |
| --- | --- | --- |
| E: 原本 | 2026-08-21 | 48 entry 中 **8 本が欠落** (すべて `obs-baseline-manual-split` の手動分割 MP4)。うち 1 本は [#992](https://github.com/Idios/kobutachan-allaganeye/issues/992) で復元済みのため、記録時点の欠落は **7 本**。扱いは [#998](https://github.com/Idios/kobutachan-allaganeye/issues/998) で追跡中 |
| F: バックアップ (第 2 系統) | [#869](https://github.com/Idios/kobutachan-allaganeye/issues/869) の初回コピー時 (方針決定は 2026-07-07)。**以降は再照合していない** | 全件照合で **fail=0/48**。#992 の復元は実際にここを復元元として使えた |

欠落している 7 本は**どのテスト / GT manifest からも参照されていない** (参照元は台帳自身と `docs/superpowers/` 配下の記録のみ) ため、現時点でテストが赤くなることはない。台帳から落とすか E: へ復元するかの判断は #998 で行う。

> 上表は**突合を実行した時点の記録**であり、この doc を読んだ時点の状態ではない。現在の状態が要るときは台帳を使って実際に突合すること。

### 検証依存セット (対象一覧)

| category | 場所 (元の置き場 → `test-data/` の名前) | 内容 | 参照する検証 |
| --- | --- | --- | --- |
| `obs-baseline-source` / `obs-baseline-manual-split` | 元 `E:\royalstraightflesh\videos` の `2026-02-09 23-12-24.mkv` + subdir `20260116` / `20260118` / `20260119` / `20260127` → `test-data/obs-20260209.mkv` + `obs-20260116*` / `obs-20260118*` / `obs-20260119*` / `obs-20260127*` | v0.3.0 baseline 5 本の source MKV + 手動分割 MP4 | bit-exact baseline gate (§v0.3.0 L3 work 用 regression baseline、#778/#779) |
| `masked-obs-source` | 元 `E:\allaganeye-samples\20250527-29\20250527-29\` → `test-data/masked-20260527.mkv` / `masked-20260529.mkv` | masked 検証用 OBS MKV 3 本（テストが参照する 2 本を `test-data/` に置く） | masked GT 検証 (L3 Phase 2) |
| `vtuber-vod` / `vtuber-mask` | 元 `E:\allaganeye-samples` 直下 → `test-data/vtuber-*.mp4` | 配信者 VOD 5 本 (mp4) + mask PNG 3 枚。**Twitch archive 消滅後は再入手不能** | L3 位置独立検証 (multi-source) |
| `vtuber-primary` | 元 `E:\videos\gyawa_vatos\` → `test-data/vtuber-gyawa.mp4`（`ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA` の既定は `test-data/`） | primary GT の source VOD (gyawa 提供 2026-05-18、7.5 GB) | `vtuber-primary-ground-truth.json` (±10s 突合) / VTuber timeline GT gate G3 の gyawa source (#915) |
| `game-dvr-4k` | `E:\videos\M1wa_zeromus\` 直下（`test-data/` 対象外） | 4K Game DVR source 5 本 (mp4)。`split_*/` 配下は allaganeye 出力 = 再生成可能なため対象外 | scorebar V2 Rescue path (#522) の HUD スケール差異検証 |
| `audio-primary` | 元 `E:\videos\2026-04-08 21-14-05.mkv` → `test-data/audio-20260408.mkv` | `fanfare.npz` source (§音声統合テスト primary 録画) | 音声統合 baseline (`ALLAGANEYE_AUDIO_TEST_VIDEO`) |

対象外 (バックアップ不要):

- `test-data/` にはテストが参照する 40 本だけを置く（集約 39 本 + areamap GT クリップ 1 本。台帳のみの Game DVR 5 本・`2026-05-28`・`2026-01-17` / `2026-01-28` MKV、mask PNG 3 枚は置かない）
- `$ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER/20250527-29.zip` (270 GB): 展開済み MKV と重複
- `_masked_a_out/` / `_p2_vtuber_out/` / `M1wa_zeromus/split_*/` 等の検知・分割出力: source から再生成可能（GT が参照する `masked-20260529-m001.mp4` は再生成して `test-data/`・台帳・F: に登録済み、#1248）
- 台帳外の OBS 録画 (`E:\royalstraightflesh\videos` の残り MKV / `E:\videos` の 2026-04 以降録画、~1.3 TB): 検証台帳が参照しないため本方針の対象外。保全価値は録画者判断

### コピー手順 (Idios 手動実行)

バックアップ先は `F:\allaganeye-backup\<root-key>\<相対 path>` のミラー構造とする。root-key は台帳 `roots` のキー (`royalstraightflesh-videos` / `allaganeye-samples` / `videos`) と一致させる。

```powershell
$B = 'F:\allaganeye-backup'
# OBS baseline (root MKV 1 本 + subdir 4 個)
robocopy 'E:\royalstraightflesh\videos' "$B\royalstraightflesh-videos" '2026-02-09 23-12-24.mkv' /DCOPY:DAT /R:2 /W:5
foreach ($d in '20260116','20260118','20260119','20260127') {
    robocopy "E:\royalstraightflesh\videos\$d" "$B\royalstraightflesh-videos\$d" /E /DCOPY:DAT /R:2 /W:5
}
# masked OBS MKV 3 本
robocopy 'E:\allaganeye-samples\20250527-29\20250527-29' "$B\allaganeye-samples\20250527-29\20250527-29" /E /DCOPY:DAT /R:2 /W:5
# VTuber VOD + mask PNG (直下のみ、zip と出力 dir は含めない)
robocopy 'E:\allaganeye-samples' "$B\allaganeye-samples" *.mp4 *.png /DCOPY:DAT /R:2 /W:5
# E:\videos 配下 (gyawa primary / 4K Game DVR source / audio primary)
robocopy 'E:\videos\gyawa_vatos' "$B\videos\gyawa_vatos" /E /DCOPY:DAT /R:2 /W:5
# M1wa は直下の source mp4 のみ (split_* 出力 dir は対象外のため /E を付けない)
robocopy 'E:\videos\M1wa_zeromus' "$B\videos\M1wa_zeromus" *.mp4 /DCOPY:DAT /R:2 /W:5
robocopy 'E:\videos' "$B\videos" '2026-04-08 21-14-05.mkv' /DCOPY:DAT /R:2 /W:5
```

### checksum 照合手順 (コピー後・復元時・release gate)

台帳と突合する。バックアップ側は `$backupBase` 配下の root-key ミラー構造で、E: 側原本は台帳 `roots` の原本 path で解決する (`$backupBase = $null` に切り替える)。

```powershell
# -Encoding UTF8 必須: PS 5.1 は BOM なし UTF-8 を cp932 として読むため、
# 省略すると日本語/絵文字ファイル名の entry (vtuber-vod 等) が化けて MISSING 誤報になる
$m = Get-Content 'tests\baselines\source-videos.sha256.json' -Raw -Encoding UTF8 | ConvertFrom-Json
$backupBase = 'F:\allaganeye-backup'   # E: 側原本を照合する場合は $null にする
$fail = 0
foreach ($e in $m.entries) {
    if ($backupBase) { $rootPath = Join-Path $backupBase $e.root }
    else { $rootPath = $m.roots.($e.root).path }
    $p = Join-Path $rootPath $e.path
    if (-not (Test-Path -LiteralPath $p)) { $fail++; Write-Output "MISSING  $p"; continue }
    $h = (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash.ToLower()
    if ($h -ne $e.sha256) { $fail++; Write-Output "MISMATCH $p" }
}
Write-Output "verify done: fail=$fail / total=$($m.entries.Count)"
```

`fail=0` で健全。全 49 ファイル (~637 GiB) の照合は HDD 読み出しで 1-2 時間かかるため、release gate では対象 category を絞った spot check (例: `obs-baseline-source` のみ) でもよい。

### 問題

ffmpeg を連続して呼び出すテスト（特に `--gpu` モード）で、NVIDIA ドライバが無応答になる現象が発生する。原因は GPU メモリの断片化で、短時間に多数の ffmpeg プロセスが GPU メモリの確保・解放を繰り返すことでドライバが不安定になる。

### 対策

`tests/conftest.py` に autouse fixture `_ffmpeg_interval` を実装し、`slow` マーカー付きテストの実行後に 1 秒のクールダウンを挿入する。

```python
@pytest.fixture(autouse=True)
def _ffmpeg_interval(request: pytest.FixtureRequest) -> None:
    yield
    if request.node.get_closest_marker("slow"):
        time.sleep(1)
```

- **対象**: `slow` マーカー付きテストのみ。通常のユニットテストにはインターバルを入れない（CI が不必要に遅くなるため）
- **タイミング**: テスト実行後（`yield` の後）にスリープする。テスト前にスリープすると最初のテストに不要な遅延が入る
- **1 秒の根拠**: GPU メモリの解放と再利用に十分な間隔。0.5 秒では不安定、2 秒以上はテスト全体の実行時間に影響が大きい

### 症状と診断

インターバルが不足している場合の典型的な症状:

- テストが途中でハング（タイムアウト待ち）
- `ffmpeg` プロセスが応答しなくなる
- Windows のイベントログに NVIDIA ドライバのリカバリ記録が残る

この症状が出た場合は、`_ffmpeg_interval` のスリープ時間を増やすか、テストを個別に実行して問題の再現性を確認する。

## KO / ASSIST 走査の実測 (#1140)

`allaganeye indicators` の走査は **チャンク並列 + ffmpeg 側 crop** になっている。
速度の正は本節の実測値で、しきい値 (ワーカー上限 / 最小チャンク長) の SSoT は
`allaganeye/video/indicator_scan.py` の docstring。

### 測定条件 (2026-11-18)

- 動画: `obs-20260116_1.mp4` (944.1 秒 / 9441 フレーム @ 0.1 秒)
- バンド: `(x=550, y=623, w=252, h=54)` (fps 1.0 レイアウト、1080p)
- 機械: 32 論理コア / Windows / venv の Python 3.12

### before / after

| 経路 | 実測 | 倍率 |
| --- | --- | --- |
| before: 逐次 1 ffmpeg + フルフレーム (1920x1080) | 227.9 秒 | 1.0x |
| after: 8 ワーカー + ffmpeg crop (252x54) | 59.1 秒 | 3.9x |

> その後の #1147 (スケール探索を ±5% 3 段へ) で **28.0 秒** になっている。
> 比較と根拠は後節「スケール探索の絞り込み (#1147)」を参照。

**検出結果は完全一致** (9441 フレームの `(時刻, 種類, スコア)` が同一、
イベント 30 件 / 30 件)。crop 導入後も一致するのは、切り出し座標を
`band_crop_rect` 1 か所から取っているため (`tests/test_indicators.py` が pin)。

### ワーカー数のスケーリング (300 秒スライス)

| ワーカー | 時間 | 秒あたりフレーム |
| --- | --- | --- |
| 1 | 70.6 秒 | 42.5 fps |
| 2 | 37.4 秒 | 80.3 fps |
| 4 | 21.4 秒 | 139.9 fps |
| 8 | 17.3 秒 | 173.7 fps |

デコードのみ (照合なし) は 300 秒で 9.2 秒。**照合がボトルネック**で、
8 ワーカーでも 4.1x に留まるのは GIL 競合 (cProfile では `filter2D` が総時間の
89%、1 フレームあたり 14 回の NCC = 7 スケール × 2 テンプレート)。

### スケール探索の絞り込み (#1147)

走査のスケール倍率は ±5% の 3 段 (`0.95 / 1.00 / 1.05`) を既定にしている
(SSoT は `allaganeye/video/indicators.py` の `_SCAN_SCALE_FACTORS`)。
±20% の 7 段 (`_DEFAULT_SCALE_FACTORS`) は `match_text` の診断用に残している。

#### GT 3 本での比較 (2026-11-18、GT ハーネスと同じ校正・同しきい値)

| 動画 | layout scale | 7 段 | ±5% (3 段) | 1 点 (1.00) |
| --- | --- | --- | --- | --- |
| `obs-20260116_1.mp4` (944 秒) | 1.0 | 57.5 秒 / recall 0.968 / precision 1.0 | **28.0 秒** / recall 0.968 / イベント 30/30 一致 | 14.8 秒 / 同左 |
| `obs-20260116_5.mp4` (880 秒) | 1.0 | 54.1 秒 / recall 1.0 | **27.8 秒** / イベント 51/51 一致 | 14.3 秒 / 同左 |
| `other_hud` (2 時間 43 分・GT 窓のみ) | **0.8** | 19.7 秒 / recall 1.0 | **9.8 秒** / イベント 5/5 一致 | 4.7 秒 / **recall 0.2 (4 件取り逃し)** |

**1 点に絞ると他 HUD で取り逃す** (アンカー由来の scale 0.8 は実際の表示より
約 5% ずれていた)。±5% なら 3 本とも全件一致する。

#### 実際に勝った倍率 (合格候補の内訳)

| 動画 | 1.00 | 1.05 | それ以外 (0.90 / 0.95 / 1.10 / 1.15 / 1.20) |
| --- | --- | --- | --- |
| `obs-20260116_1.mp4` | 439 | 0 | 0 |
| `obs-20260116_5.mp4` | 643 | 0 | 0 |
| `other_hud` | 0 | 67 | 0 |

±10% 以上は 3 本で一度も使われていない。±5% は観測値を含みつつ、未見の HUD に
対する余白を 1 段残す。

#### 2.8 時間換算

944 秒を 28.0 秒で走査 = 約 34 倍速。2.8 時間 (10,080 秒) は **約 5 分**
(並列化前の逐次 1 段は 227.9 秒 = 4.1 倍速で、約 41 分だった)。

既知の弱点: キャリブレーション誤差が ±5% を超える録画では取り逃しうる。
その場合は `--region` で手動指定するか、GT を追加して `_SCAN_SCALE_FACTORS` を
再検討する (`tests/test_indicators.py` の
`test_scan_scale_factors_reject_far_off_scales` が現在の許容幅を pin している)。

### 明度プリフィルタ (#1149)

`match_text` は倍率ごとに「バンド全体の明るい画素が `0.45 x 最小 core` 未満なら
**その倍率の NCC をすべて飛ばす**」プリフィルタを持つ。テンプレートごとの
`bright_fraction >= 0.45` は窓の中の割合を見ているので、バンド全体で足りなければ
どの位置でも合格しえない (**判定を変えない**ことが保証される)。しきい値は
**実際に照合するテンプレート**から毎回導出する (カスタムテンプレートでも同じ保証を保つ。
SSoT は `allaganeye/video/indicators.py` の `_prefilter_threshold_for()`)。

#### 実測 (2026-11-18、`obs-20260116_1.mp4`、8 ワーカー + ±5% 3 段)

| 項目 | 値 |
| --- | --- |
| スキップ率 (全編 9441 フレーム) | **23.4%** (2208 フレーム、しきい値 349.2 px) |
| スキップ率 (先頭 300 秒だけ) | 47.4% (試合開始前の暗い区間が多いため。全体とは違う) |
| 走査時間 | 28.0 秒 -> **25.0 秒** (37.7 倍速) |
| イベント数 | 30 件 (変化なし) |

#### デコードが次の上限

同じ 944 秒のデコードのみ (crop あり、8 ワーカー) は 300 秒スライスで 4.7 秒。
944 秒に換算すると約 **14.8 秒**で、25.0 秒のうち過半を占める。つまり
照合をこれ以上削っても **残りは 10 秒程度**しかない。更に速くするには
ハードウェアデコード (NVDEC / QSV / D3D11VA) が必要で、`gpu_detector.py` に
同じパターンがある (crop と併用するときは `-hwaccel_output_format` +
`hwdownload` が要る。 #899 参照)。

#### 2.8 時間換算

37.7 倍速なので 10,080 秒は **約 4.5 分** (並列化前は約 41 分)。

### ハードウェアデコード (`--gpu`、#1151)

`indicators --gpu` は `detect --gpu` と同じ vendor 選択 (`gpu_detector` の表) で
デコードをハードウェア化する。crop / fps フィルタは CPU 側なので、surface を
GPU に持つ vendor (D3D11VA / QSV) は filter 先頭に `hwdownload,format=nv12,` を
挿入する。失敗時は CPU で 1 回だけ自動再実行する。

#### 実測 (2026-11-18、`obs-20260116_1.mp4`、NVIDIA + AMD 機)

1 ストリーム 300 秒のデコードのみ (crop あり):

| 経路 | 時間 | フレーム checksum |
| --- | --- | --- |
| CPU | 9.44 秒 | 3173898855 |
| `-hwaccel cuda` (auto-download) | 6.95 秒 | 同し |
| `-hwaccel cuda -c:v h264_cuvid` | 6.58 秒 | 同し |
| `-hwaccel d3d11va -c:v h264` + hwdownload | 6.23 秒 | 同し |

**出力画素は完全一致**。ただし 8 並列にすると差は小さくなる:

| 8 並列で 944 秒をデコード | 時間 |
| --- | --- |
| CPU | 12.9 秒 |
| cuda (cuvid) | 12.0 秒 |
| d3d11va | 11.3 秒 |

end-to-end (crop + ±5% 3 段 + 明度プリフィルタ + 8 ワーカー):

| 経路 | 時間 | イベント |
| --- | --- | --- |
| CPU | 25.3 秒 | 30 件 |
| `--gpu` | **24.2 秒** | 30 件 (完全一致) |

**利得が小さい理由**: 8 並列のソフトウェアデコードは既にホスト I/O で飽和しており、
デコードは並列でも 2.3 倍しか伸びない。したがってこの構成では `--gpu` は数 %。
**4K 録画 / コア数の少ない環境 / 照合と CPU を奪い合う状況**では相対的に効く見込み
(未検証)。パイプ読み出しの粒度 (1 フレーム vs 64 フレーム) は無関係だった。

## GUI mutation testing (#1154)

GUI (`gui/`) のテスト品質とデッドコード整理のため、[mizchi/mutator](https://github.com/mizchi/mutator)
（diff 駆動の mutation testing）を導入している。**初回は全ソース、以後は差分だけ**を回す。

### 前提

- `gui` の `vitest` は **5.1.1**（mutator の Vitest アダプタが `vitest ^5.0.0` を要求するため。#1154 以前は 4.1.12）
- mutator 本体は **Node.js 24 以上**（`gui/package.json` の `engines` ではなく依存側の要求）。
  CI の `gui-frontend` job は node 22 のままで `npm test` は動く（vitest 5 の engines は `^22.12 || ^24 || >=26`）が、
  **mutation testing を CI に載せる場合はその job だけ node 24 にする**（今は未常設）
- **実行拠点**: 日常の mutation testing は **WSL2 (Node 24+) に一元化** する（`.mutator/` キャッシュと `.mutator/full-run.json` marker を WSL2 ext4 側に集約することで差分モードを安定させ、Windows 側との二重管理を避ける）
- 設定は `gui/mutator.config.ts`、入口は `gui/scripts/mutation.mjs`（`npm run test:mutation`）

### コマンド

```bash
cd gui
npm run test:mutation                            # 初回 full / 2 回目以降は差分のみ (自動)
npm run test:mutation:status                     # 前回の full run が今のソースに有効か (FRESH / STALE)
npm run test:mutation -- --plan                  # 実行せず「どのモードで何を測るか」だけ見る
npm run test:mutation -- --reporter simplify    # デッドコード候補を出す（台帳は更新しない）
npm run -s test:mutation -- --reporter agent > .mutator/agent.json  # agent 用 JSON（-s で npm の banner（stdout）を抑止。wrapper のログは stderr なので stdout は JSON だけ。WSL2 / bash 前提）
# Windows PowerShell 5.1 では `>` が UTF-16/BOM を付与して JSON が壊れるため、pwsh (7+) または次で UTF-8 (BOM なし) 書き出しする:
# $json = (npm run -s test:mutation -- --reporter agent) -join "`n"; [System.IO.File]::WriteAllText("$PWD/.mutator/agent.json", $json, [System.Text.UTF8Encoding]::new($false))
npm run test:mutation -- --kill-matrix          # 検出力ゼロ / 包含されるテストを出す
npm run test:mutation -- --include 'src/utils/*.ts'   # 部分実行 (全ソース扱いにしない)
MUTATION_FULL=1 npm run test:mutation            # 差分モードでも全ソースを再実行
MUTATION_SINCE=origin/main npm run test:mutation # 差分の基準を変える（狭すぎる基準は自動で退けられる）
MUTATION_BASE_REF=origin/develop-0.5.0 npm run test:mutation -- --plan  # release base の既定 ref を上書き
MUTATION_ALLOW_UNGATED=1 npm run test:mutation   # 既測定状態で基準が解決不能なときに限り、ゲートなし certify を明示許可
npx mutator accept <key> --reason "<理由>"       # equivalent mutant を理由付きで除外
```

### 「全ソースを 1 回測ったら、ソースが変わるまでやらない」の管理

2 つの成果物で管理する。

| file | 場所 | 役割 |
| --- | --- | --- |
| `.mutator/full-run.json` | ローカルのみ（gitignore） | この端末の cache が全ソース分揃っているかの印。**差分の基準**（`--since`）を決める |
| **`gui/mutation-baseline.json`** | **コミットする** | 計測結果の台帳。**CI はこれだけを見る** |

**台帳更新のタイミング（PR マージ直前の最終コミット前に 1 回だけ）**:

実装・修正の途中では `gui/mutation-baseline.json` を更新しない。途中の確認は `--reporter` を付けた run
（差分・full モードとも台帳を更新しない）で行い、最後に **PR マージ直前の最終コミット前** に
`--reporter` なしの `npm run test:mutation` を 1 回完走させて台帳を更新し、その台帳を最終コミットに含める。
README スクリーンショットの再撮影も同じタイミングで 1 回だけ行う（§README スクリーンショットの鮮度）。

**日常の手順（GUI のソース / 設定を変えたとき）**:

1. **変更を commit してから** `cd gui && npm run test:mutation` — 差分だけ計測する（2 回目以降は数秒〜数分。judgment は関数単位でキャッシュ）
2. 完走すると **`gui/mutation-baseline.json` が自動で書き換わる** → そのまま commit する
3. `npm run test:mutation:status` で `FRESH` を確認する
4. CI の `mutation-baseline` job が同じ判定を行う（**STALE なら red**）

> 手順 1〜3 は最終コミット前の 1 回にまとめる。修正のたびに台帳を書き換える必要はない
> （1 修正あたり台帳更新・accept・スクショ再取得で 3〜4 コミットを積む運用をやめた）。

**squash merge 後の新しいブランチでも、最初の変更より前に計測する必要はない** (#1179 / #1204): 前回計測の
tree と、`merge-base(HEAD, DEFAULT_SINCE)` の内容が一致する祖先（調べるのはこの 1 点だけ）があれば、
変更を commit してからで差分モードになる。条件は、この worktree の marker（`.mutator/full-run.json`）
が有効・設定が一致・`DEFAULT_SINCE`（最新の `origin/develop-*` を自動解決、`MUTATION_BASE_REF` で上書き可）の ref を fetch 済みであること。
いずれかを欠くと full になる（基準または `merge-base(HEAD, DEFAULT_SINCE)..HEAD` が取れればゲート付き、既測定状態なのに基準が全く決まらなければ fail-closed で exit 2 停止。本当の初回または `MUTATION_ALLOW_UNGATED=1` 明示時のみゲートなしで certify する）。
`--reporter` で gaps を見るのも最初の commit の後に行う（未コミットのままだと `--plan` / `--reporter`
は full になる）。詳細は §「実行モードの切り替え（marker と argv）」の「squash merge で計測 commit
が履歴から消えた場合」を参照。

**計測は commit 後に行う**。台帳は「ある commit の内容を測った」という CI への証明なので、
計測対象（`src/**` / config / 入力 file）に未コミットの変更があると wrapper は**台帳を書かない**
（dirty な状態で測った内容はどの commit にも存在せず、差分の基準にもできない。dirty で計測 →
その変更を revert → 別 hunk を編集、の順で未計測の範囲が差分外に残る。codex review 2026-11-19 P1）。
台帳自身は計測対象外なので、「計測 → 台帳を commit」の順で未コミットのまま `FRESH` になる。

```text
$ npm run test:mutation:status
[mutation] 計測済みの範囲: 2026-11-26T12:14:58.394Z mode=full (status 0 / 全ソース 8601 mutants (1816 survived))
[mutation] 判定: STALE — 1 ファイルが変わった
  M src/utils/time.ts
[mutation] 次にやること: cd gui && npm run test:mutation
  (差分だけ計測し、計測結果を gui/mutation-baseline.json に書き戻します。commit してください)
```

台帳（`schemaVersion: 2`）の中身:

| フィールド | 内容 |
| --- | --- |
| `completedAt` / `mode` / `status` | 計測日時 / `full` か `incremental` か / mutator の終了コード |
| `sources` | `src/**/*.{ts,tsx}`（**テスト含む**）の件数と内容ハッシュ |
| `config` | **計測対象 / 結果を決める** file（`mutator.config.ts` / `vite.config.ts` / `package{,-lock}.json` / `tsconfig.json` / `../schemas/metadata.schema.json`）の内容ハッシュ |
| `head` | 計測時点の commit。次の差分の基準（`--since`）に使い、その値の妥当性を git で検証する |
| `entries` | 追跡対象 1 file ごとの path + sha256。**src 配下の全 file**（`.ts` / `.tsx` に加えてテストが読む CSS / JSON 等）と config / 入力 file を含む |
| `fullRun` | 直近の**全ソース**計測の集計（差分 run でもこの値は引き継ぐ） |
| `carriedFrom` | 差分 run のとき、どの計測から引き継いだか |
| `gate` | 変更ソースのゲート適用記録（`applied` / `base` / `source` / `notice` / `skippedReason`）。ゲートなし certify やフォールバック理由を台帳側でも識別する (#1204) |

- **テストファイルもハッシュ対象**。テストを変えると killer が変わるので、
  「ソース不変なら再計測不要」の判定にテスト変更を含めないと嘘になる
- テストが直接読む file（`src/styles/tokens.css` 等）も `entries` に含める。
  これがないと、CSS を変えただけで `FRESH` を返してしまう（codex review 2026-11-19 P2）
- 改行コードは LF に正規化してからハッシュする（Windows の CRLF checkout と CI の LF で
  同じ値になるように。これがないと CI が常に STALE になる）。また、`package.json` /
  `package-lock.json` は JSON 再シリアライズで空白・インデント等の整形差を吸収しつつ、
  SemVer 形式のトップレベル `version` と `package-lock.json` の `packages[""].version` を
  `<semver>` に正規化してハッシュするため、リリース時のバージョン更新だけで `config` 不一致による
  full run は発生しない（依存関係・`overrides`・非 SemVer・不正 JSON の変更は通常どおり `STALE` / full になる）
- `config` ハッシュが変わったら `--since` を付けず**自動で full に戻す**（include scope /
  ランナー / 依存 / テスト入力が変わると、未計測 / 再計測が必要な mutant が生じるため）
- **設定は 2 種類に分ける**。`config`（上の 6 file）は full を強制、
  `mutator.accepted.json` と `scripts/mutation.mjs` は `entries` にだけ入れて
  **full を強制しない**（accept は通常運用で、計測結果自体を変えないため）。
  変更は `STALE` として検出され、次の差分 run で台帳に記録される
- `schemaVersion` が想定外 / `head` がない・不正なら **STALE**（未知 / 旧形式の台帳を FRESH と
  誤認しない。`head` が無いと次の差分の基準を検証できないので、CI と wrapper で契約を揃える）
- 差分 run でも台帳は更新する（「前回の台帳 + 今回の差分 = 全ソース計測済み」が成り立つ）。
  一方 `.mutator/full-run.json` は**全ソース run のときだけ**書く
- 台帳の集計（`fullRun`）は**直近の全ソース run の値**。差分 run で上書きしない
  （snapshot はその run のスコープしか持たないため）
- **完走の証拠を検証する**: 全ソース run のあと snapshot に `Pending` が残っていたら
  （config の `timeBudget` / `mutantsPerLine` 等で打ち切られた）台帳を書かない。汚染された
  config は marker / 台帳に記録されないので、以後も full のまま止まる（codex review 2026-11-19 P1）
- **計測中の変更を検出する**: 台帳に書く直前にハッシュを取り直し、run 開始時と違えば台帳を書かない
  （長い full run の間にソースを編集すると、別の内容を測った結果で前の内容を certified にしうる）
- ハッシュは **バイナリ安全**（テキスト拡張子だけ CRLF→LF 正規化、それ以外は byte のまま）。
  symlink は**リンク文字列**をハッシュする（リンク先の内容を読むと git から見て無変更なのに
  ハッシュが変わる）。リンク先の内容は git が管理しないので、**計測対象に symlink があると
  台帳を書かない**（fail-closed）。gitignore された file も「未追跡 file」として台帳を書かない

### CI ゲート

`.github/workflows/ci.yml` の `mutation-baseline` job が
`node gui/scripts/mutation.mjs --status` を実行する（node の標準モジュールだけで動くので
`npm ci` 不要・数秒）。**STALE / 台帳なしなら fail**。
計測自体は CI で回さない（1 時間規模なので）。開発者が手元で完走させて台帳を commit するのが正規経路。

### 実行モードの切り替え（marker と argv）

| 状態 | 実行内容 |
| --- | --- |
| ローカル marker なし / **marker が壊れている・旧形式** | 全ソース（`--since` を付けない）。完走で marker と台帳を書く（marker は**存在だけでなく中身を検証**する。壊れた marker を掴むと未計測のまま差分モードに入るため） |
| marker あり・差分の基準が変更を網羅 | **2 pass**: ① `--since <前回計測時点の commit> --fail-on-survived`（変更ソースのゲート）② `--since … --include-test-changes`（テスト変更分も計測して台帳更新） |
| marker の `config` ハッシュが不一致 | 全ソース（設定 / 依存 / テスト入力の変更で再計測が必要になるため） |
| `--since` の基準が前回計測以降の変更を網羅しない | 全ソース。`MUTATION_SINCE` の上書き値が使えない場合は**前回計測時点の commit** に戻して再判定する |
| `--include` / `--exclude` / `--only` / `--since` を明示 | そのまま渡す（marker も台帳も触らない） |
| `--reporter` を明示（差分・full モードとも） | 1 pass（差分は `--since --include-test-changes`、full は `--since` 無し）。**台帳は更新しない**（ゲートを挟まないため） |
| `--time-budget` / `--mutants-per-line` / `--shard` を明示 | 全ソース（`--since` を付けない）。**marker も台帳も書かない**（`Pending` が残るため） |
| `--config-file` / `--root` / `--runner` / `--config` / `--jest-config` / `--playwright-config` を明示 | そのまま渡す（実効スコープを argv から確定できないので **台帳も書かない**） |
| `--exclude-mutator` / `--plugin` / `--scope` / `--experimental-callgraph` / `--full-dry-run` / `--shared-cache` / `--no-arid` / `--arid-callee` / `--no-weak-mutation` / `--[no-]typecheck` / `--critical` / `--threshold-break` を明示 | 同上（計測対象 / 判定が変わるので台帳を書かない） |
| `--no-fail-on-survived` を明示 | **無視**する。変更ソースのゲートは外せない（差分・full モードとも fail-closed） |
| `--status` | 計測せず FRESH / STALE だけを返す |
| `--plan` | 計測せず、選んだモード / `since` / 実際に渡す argv を表示する |
| `--help` / `-h` / `--version` / `-v` | 何もしない |
| `MUTATION_FULL=1` / `--full` | marker があっても全ソース（marker と台帳を更新） |

**台帳を書く条件は「スコープ制限なし、`--reporter` なし（差分・full モードとも）、終了コード 0 / 2、
`--time-budget` 等なし、差分範囲の妥当性検証を通る」のすべて**。
`--time-budget` 付きの full run は mutant を `Pending` のまま残すので「全ソースを測った」
証拠にならない（書いてしまうと次の run が差分モードに入り、未計測のファイルが永久に測られない。
codex adversarial-review 2026-11-19 P1）。**未完走のまま kill すると cache が保存されない**
（Ctrl+C / タイムアウト kill で 48 分を 2 回捨てた実例あり）。区切るなら `--time-budget`
を使い、最後に 1 回完走させて台帳を書かせる。

**full モードのゲート (#1179 / #1204)**: 上の表で「全ソース」になる run も、先頭に
`--since <基準> --fail-on-survived` のゲート pass を回す（survivor が残れば exit 2 で台帳を書かず、
full pass を回す前に止まる）。基準の解決順は次の 3 段:

1. **履歴にある前回計測 commit** (`source=history`)
2. **`merge-base(HEAD, DEFAULT_SINCE)` の内容一致祖先** (`source=squash-ancestor`、squash 後)
3. **分岐点フォールバック** (`source=merge-base-fallback`、#1204): 前進した `origin/develop-*` への rebase 等で (1)(2) が不成立でも、`merge-base(HEAD, DEFAULT_SINCE)` が解決でき `HEAD` と異なるなら、その分岐点から `HEAD` までの自ブランチ変更分をゲートした後に full pass を回す（分岐点フォールバックがゲートするのは自ブランチ変更分のみであり、前進した develop 側の変更は develop 側 PR で検証済みの前提で後続 full pass にて再計測する）

`DEFAULT_SINCE` は `refs/remotes/origin/develop-*` のうち semver 最新を自動解決する（未検出時は `origin/develop-0.4.0` へフォールバック、`MUTATION_BASE_REF` で明示上書き可。上位バージョンの `origin/develop-*` が存在する状態で旧バージョンのメンテナンスブランチを作業するときは `MUTATION_BASE_REF` に当該メンテナンスブランチの base ref を明示する）。
既測定状態（台帳または marker が存在）なのに `DEFAULT_SINCE` 未 fetch (`ref_missing`)・共通祖先なし (`no_common_ancestor`)・最初の変更 commit 前 (`base_equals_head`)・台帳破損 (`corrupt_ledger`) 等で上記 1–3 のいずれも解決できない場合は **fail-closed（exit 2）** で停止し、原因コードと対処を `--plan` / stderr に出す。
**ゲートなしで certify できるのは「台帳も marker も無い本当の初回 (`initial_run`)」または `MUTATION_ALLOW_UNGATED=1` を明示指定した場合のみ**であり、理由を `--plan`・stderr・台帳の `gate` メタフィールドへ記録する。
ゲートが数えるのは `Survived` だけで、`NoCoverage`（`not reached`）は対象外 — 変更ソースの NoCoverage は pass 1 のログの `not reached` 節と 1 file 計測の gap で拾う。

**差分の基準は「前回の計測時点の commit」**（台帳 / marker の `head`）を使う。release base（`origin/develop-x.y.z`）
を基準にすると、base が前進（develop の取り込み）したときに「base 側の変更が差分に入らない」ため
full run が避けられない。前回計測の commit を基準にすれば、「前回の計測 + 今回の差分 = 全ソース計測済み」
が常に成り立つ（差分の基準は `npm run test:mutation -- --plan` で見られる）。

**基準の妥当性検証**は 3 段。どれかが崩れたら full run に落とす（codex review 2026-11-19 P1）。
mutator は `git diff <since>` ではなく **`git diff <merge-base(since, HEAD)>`** で mutant を選ぶので、
検証もそれに合わせる。

1. **履歴**: 前回計測の commit が今の HEAD の履歴にあるか。別ブランチ / 別 worktree の台帳を
   持ってきた場合、その commit は HEAD の祖先でなく、差分は fork 点から計算されるため
   「計測していない部分」が差分外に残る
2. **merge-base**: `merge-base(base, HEAD)` が前回計測の commit 以前か。それより新しいと、
   計測時点から merge-base までの変更が差分に入らない
3. **作業ツリー**: 前回計測から内容が変わった**計測対象**（`src/**/*.{ts,tsx}`）が全部
   その差分（未追跡 file を含む）にあるか

`MUTATION_SINCE` で明示指定した値が検証を通らない場合は、前回計測時点の commit に戻して再判定する
（いきなり 40 分超の full run に落ちないように）。

**squash merge で計測 commit が履歴から消えた場合 (#1168 / #1179 / #1204)**: 上の検証 1（履歴）が通らないとき、
基準を次の順で探す。基準 ref は `gui/scripts/mutation.mjs` の `DEFAULT_SINCE`（最新の `origin/develop-*` を自動解決、
`MUTATION_BASE_REF` で上書き可）で、調べるのは `merge-base(HEAD, DEFAULT_SINCE)` の**1 点だけ**（遡って探さない）。

1. **計測後に何も変わっていない**（台帳の `entries` = 現在の tree）なら、基準を `HEAD` に置き換える
   （差分は空になり、未計測は生じない）。一致判定は「現在ある計測対象がすべて台帳と同じ sha256」で、
   **削除だけは許容**する（消えた file に測る mutant はいない）。#1168。計測 commit が手元からも
   消えている（branch 削除 + `git gc` で prune 済み）場合も同じ扱いで、履歴を辿れるかではなく
   `entries` の一致を根拠にする。
2. 内容が変わっているなら、`merge-base(HEAD, DEFAULT_SINCE)` の**内容が台帳と一致する祖先**（squash
   commit 等）を基準にする。#1179 案 A。これがあるため、squash 後の新しいブランチでも
   「最初の変更より前に 1 回計測しておく」手順は要らない（変更を commit してから計測してよい）。
   ただし未コミットのまま（最初の commit 前）だと `base_equals_head` になり full へ落ちる（`--reporter` も同じ）。

どちらも見つからないとき（前進した `origin/develop-*` へ rebase した、`DEFAULT_SINCE` の ref が無い、
別ブランチ / 別 worktree の台帳を持ち込んだ等）は full run に落ちる。この full でも `merge-base(HEAD, DEFAULT_SINCE)` が
`HEAD` と異なる位置で解決できれば、`merge-base..HEAD`（自ブランチ変更分）を `--fail-on-survived` で自動ゲートしてから
full pass を回す（`gateSource=merge-base-fallback`）。それすら解決できない既測定状態は fail-closed（exit 2）で停止する
（上の「full モードのゲート (#1179 / #1204)」を参照）。
前提は通常の差分モードと同じで、この worktree の `.mutator/full-run.json`（marker）が有効で、設定が
一致すること（fresh clone / 設定変更 / 他 PR の設定変更で初回 full。基準が決まればゲート付き）。

結合テストは [`tests/scripts/test_mutation_wrapper_base_fallback.py`](../tests/scripts/test_mutation_wrapper_base_fallback.py)。

> **削除だけの差分は 0 件になる**: mutator の `--since` は「新しい側の行」に立つ mutant を選ぶ。
> デッドコード削除だけの PR では 1 pass 目（ゲート）が `0 in the diff` になり、ゲートは実質空振りする
> （検証自体は 2 pass 目と `--status` で成立する）。2026-11-27 の PR #1155 がこの形だった。

snapshot の有無ではなく marker で判定するのは、**`--include` 付きの部分実行でも
`.mutator/snapshot.json` が書かれる**ため（部分実行で差分モードに入ると、未計測の
ファイルが永久に測られなくなる）。`.mutator/` は gitignore だが
**`mutator.accepted.json` だけはコミットする**（equivalent mutant の理由をレビュー可能にするため。
`gui/.gitignore` は `.mutator/` をディレクトリごと ignore し、`mutator.accepted.json` は
`.mutator/` の中ではなく `gui/` 直下にある）。

> **注意（実行スコープと cache。mutator 0.4.2）**: snapshot は**スコープごとに別ファイル**に
> 保存される。`include` / `exclude` を指定しない CLI 実行なら `.mutator/scopes/snapshot.json`、
> 本 repo は `mutator.config.ts` が `include` / `exclude` を持つので既定は
> `.mutator/scopes/<hash>.json`（2026-12-09 時点の config で `1muym7tosq1`）。`--include <file>` は
> 別 hash の `scopes/<hash>.json`（同 `--include src/screens/ExportScreen.tsx` で `1jg8jt7njwd`）。
> 各 run は**自分の scope file だけ**を読む（既定 run は `scopes/<既定>.json`）。部分実行は別の
> scope file を書いて `.mutator/snapshot.json` を publish するが、既定 run の scope file には
> 触れない。よって **部分実行で full run のキャッシュは消えない**。
> full run が全 mutant を測り直す（約 48 分）のは **cache が無効になったとき**（未完走の run を
> kill して snapshot が書かれない、または依存（package.json / lockfile / tsconfig 等）・設定値・Node の
> 変更で mutator の cache（`envHash`）が無効になる）。部分実行はその原因にならない。

### 実測（2026-11-26、Windows / 32 論理コア、`--concurrency 32`）

mutator の既定 concurrency は `max(1, floor(availableParallelism() / 2))` で、本機（32 論理コア）では **16**。
下の表は **`--concurrency 32` を明示**した計測で、`npm run test:mutation`（既定）の所要ではない。
既定コマンドの全ソース完走は 2026-11-27 の実測で **43 分 58 秒**（typecheck 約 10 分を含む。PR #1155 本文）。

**全ソース完走（2026-11-26 導入時参考実測・marker 記録済み）**:

| 項目 | 値 |
| --- | --- |
| 対象 | 当時 134 files（`src/**/*.{ts,tsx}` のうち mutation 対象。台帳の `sources.count` はテストファイルも含むため数値の定義が異なる。最新の総数は `gui/mutation-baseline.json` の `sources.count` / `fullRun` を参照） |
| mutant 総数 | **8,601** |
| 内訳 | Killed 2,954 / Survived 1,813 / NoCoverage 462 / CompileError 3,170 / Timeout 189 / RuntimeError 5 / Ignored 8 |
| mutation score | **58.0%** |
| 所要 | 47 分 33 秒（typecheck 約 10 分を**含む**。mutant ごとの型判定は cache され、compiler 入力が変わるまで再利用される。この計測は cache が無い状態） |

**改善前後の比較（`src/utils/brightness.ts`、帯ごとの境界値を pin するテストを追加）**:

| 時点 | killed / executed | score |
| --- | --- | --- |
| 追加前 | 68 / 85 | 55.8%（ファイル単位） |
| 追加後 | 80 / 85 | **96.5%** |

残る 3 件は equivalent（空配列 2 件 + `d < 1.2` の `<=`。1.2 は二進小数で表現できないため
両者は同一に分類される）として `mutator.accepted.json` に記録した。

**#1164 (2026-11-27) のテストギャップ補完（優先順 4 ファイル）**: 画面系に入る前に
「小さいが影響の大きい」4 ファイルを片付けた。`--include <file>` の個別計測で、
undetected（survived + no coverage）を **218 → 0** にした（209 killed / 9 equivalent）。

| ファイル | 補完前 | 補完後 | accept |
| --- | --- | --- | --- |
| `src/components/FrameStrip.tsx` | 90 | **0** | 6 |
| `src/state/metadataStore.ts` | 49 | **0** | 1 |
| `src/lib/globalErrorListener.ts` | 48 | **0** | 0 |
| `src/components/HelpTip.tsx` | 31 | **0** | 2 |

テストは `<name>.mutations.test.ts(x)` に分けている（既存テストを壊さずに網羅を足すため）。

**#1167 (2026-12-03) 画面系のテストギャップ補完**: 画面ごとに 1 PR で進める（詳細な順序と
完了基準は #1167）。評価は `--include <file>` の個別計測で行い、
before / after は同じ `--include` どうしで比べる（実行間で survived が揺れるため、全体の合計は指標にしない）。
MinimapScreen は 2 PR に分け、範囲は before 計測の key を機械分割して決める。

| ファイル | 補完前 (undetected) | 補完後 (undetected) | accept | bug 待ち |
| --- | --- | --- | --- | --- |
| `src/screens/MinimapScreen.tsx`（1/2 + 2/2） | 533（1/2 363 / 2/2 170。2/2 のうち 11 は 1/2 のテストで解消） | **1** | 29 | 1 |
| `src/screens/ExportScreen.tsx` | 223（S 192 / NC 31） | **0** | 24 | 0 |
| `src/screens/DetectingScreen.tsx` | 195（S 174 / NC 21） | **5**（S 5 / NC 0） | 23 | 5 |
| `src/screens/PreviewScreen.tsx` | 191（S 154 / NC 37。単独計測） | **0**（33 件は accept。accept 前の after は S 28 / NC 5） | 33 | 0 |

2/2 の before 159 のうち 38 は、再実行時の型検査で「型が通らない mutant」（未使用引数・null 検査）と
判明した。それらはキャッシュされた runtime 判定では survived と数えられていた（#1181 の上書き漏れとは別のずれ。原因は未特定）。
DetectingScreen の 5 件は #1174（KO / ASSIST 行が検出失敗時も 100% になる）の bug 待ちで、
fallback を通してしか観測できないため kill も accept もしない。
ExportScreen の `1othlav3gnv` は、台帳計測が Timeout を「検出」と数えた報告（`accepted, but detected now`）を
受けて一度 accept を外したが、kill ではなく equivalent だったため accept し直した（#1167 の後始末）。
Timeout も検出として数えられるため、この報告は kill を意味しない（accept を外す前の確認手順は §「生存 mutant の扱い」の「accept を外す前に確認する」を参照）。
PreviewScreen の 33 件は equivalent / 到達不能として理由付きで accept した（単独計測の before が full run の目安より
+12 多いのは、#1181 の型検査上書き漏れで full run では CompileError に隠れていた既存 survivor が見えるため）。
これで #1167 の画面系 4 画面は完了（bug 待ちは PreviewScreen では 0）。

**既知の傾向** (2026-11-26 の full run 時点): 画面 (screens) が全 undetected の約 6 割を占める
（MinimapScreen 533 / ExportScreen 223 / DetectingScreen 191 / PreviewScreen 179 …）。これは「画面の分岐を
テストが変化させていない」ことの現れで、デッドコードではなく**テストギャップ**。
`--reporter simplify` の候補 817 件（224 関数）も同じ性質（`condition always true/false` が 661 件）。

**初回は 1 回で終わらない前提で回す**: GUI テストは jsdom + RTL で 1 mutant あたりが重く、
full run は **1 時間規模**（2026-11-26 に `--concurrency 32` で typecheck 込み 47 分 33 秒、2026-11-27 に既定 concurrency で 43 分 58 秒）。`--time-budget` で区切りながら
回し、最後に 1 回完走させて台帳を書かせる。新規 clone では cache が無いので最初の 1 回だけ full になる
（台帳は commit 済みでも cache は `.mutator/` にしかない）。

### 生存 mutant の扱い

スコアは KPI にしない（equivalent mutant で 100% にはならない）。1 件ずつ次のいずれかで決着させる
（skill `mutation-test-loop` がこのループを回す）。

1. テストを足して殺す（`not detected` / `not infected` / `not reached` の分類ごとに、足すべき入力が違う）
2. コードを消す（`--reporter simplify` の削除系候補）
3. `npx mutator accept <key> --reason "<理由>"` で `mutator.accepted.json` に記録する（コミットする）

**`reason` にはソース行番号を書かない** (#1199): 行番号は行の増減で必ずずれる。関数名・条件式・
シンボル名で書く（`where` は mutator が自動生成する位置情報なので対象外）。
`tests/scripts/test_mutator_accepted_reasons.py` が `gui/mutator.accepted.json` の `reason` に
ソース行番号が無いことを検査する。

**accept を外す前に確認する** (#1167 の後始末 / #1185 の教訓): 台帳を書く計測が
`accepted, but detected now` を出しても、Timeout / RuntimeError を「検出」として数えただけのことがある
（kill を意味しない）。accept を外す前に、対象ファイルを 1 ファイル計測で取り直す
（`cd gui && npx mutator --include <file>`）。判定は `.mutator/scopes/<その include の hash>.json` の
`rows` の該当行で行う（既定 scope の file ではない）。`rows` の各要素は配列で、0 始まりの index 4 が
status、index 5 が killer テスト id の配列（`jq -c --arg k <key> '.rows[] | select(.[0]==$k) | {status:.[4], killers:.[5]}'`
で読める）。status が `Killed` かつ index 5 が空でないときだけ accept を外す（`Timeout` / `RuntimeError` /
`Survived` なら外さない。`--reporter agent` の `acceptance.killed` は Timeout / RuntimeError も含むので
kill の判定には使わない）。cache の Timeout は `--include` でも `--only` でも再利用されるので、fresh な
判定が要るときは該当 scope file を消してから測り直す。

### 型検査の上書き漏れによる CompileError の揺れ（既知の制約、#1181）

型検査は `@mizchi/mutator-typecheck` (0.4.2) の `checkEach` が担う。この関数は mutant を当てた
ファイルをメモリ上で差し替え（ディスクには書かない）、全ファイルを戻すのは 1 回の `check()` の
終わりだけである。baseline（mutant を当てる前の診断）はファイルごとに最初の 1 回だけ取る。そのため、
**あるファイルの baseline を取った後で別ファイルの mutant が当てられ、その後で同じファイルの mutant
を検査する**と、後者が別ファイル由来の型エラーを「新しいエラー」として受け取り、本来コンパイルできる
のに `CompileError` と判定されうる。同じファイルの mutant が連続していれば、baseline との差を取るときに
別ファイルの上書きが打ち消される（多くは打ち消されるが、mutant が別ファイル由来のエラーを含む式
そのものを変えるとメッセージが変わり、打ち消されないことがある）。以下「batch」は 1 回の `check()`
に渡す mutant の列を指す。

`@mizchi/mutator` 0.4.2 は型検査に `[...jobs, ...notInfected]` を渡す（jobs = dry run で感染が
観測された mutant、notInfected = 感染が観測されなかった weak な mutant）。notInfected ができるのは
dry run が infection data を返したときだけなので、full run などで同じファイルの mutant が batch の
中で連続せず、上記の条件が成立する。upstream には
[mizchi/mutator#109](https://github.com/mizchi/mutator/issues/109) として報告した。

**影響する範囲**（full run は probe で実測、ほかはソースからの推定）:

- full run（画面ファイルの jobs と、それが使うコンポーネントの mutant が同じ batch に並びうる）
- 複数ファイルの `--include` / `--only`
- 差分 pass ②（テスト変更から選ばれた mutant）
- **型検査の cache**: 漏れた判定は scope の snapshot と型検査 cache に残り、compiler 入力（テストを
  含む）が変わるまで再利用される。既定 scope の `--only` は 1 ファイル分の key だけでも、full run で
  漏れた CompileError をそのまま返しうる

**影響しない範囲**:

- 1 ファイルだけの `--include` は、この上書き漏れの影響を受けない（別 scope で、上書きは常に同じ
  ファイルの中で置き換わる。probe で実測）
- 差分 pass ①（early typecheck）は diff 内の mutant をファイルごとに連続して検査するので、通常は
  漏れない見込み（ソースからの推定、未実測）。ただし抜け道がある: ゲートは diff の外の recheck
  （kill していたテストが消えた mutant）も数え、recheck は early typecheck の対象外なので後段の
  batch に回る（テストを削除・改名した run では漏れうる）。early typecheck の worker が失敗すると
  diff 内も後段に回る。cache に入った判定は検査し直されない。full モードで最初に回るゲート pass
  (#1179) も差分 pass ① と同じ形である

**実測**（2026-12-11、base `3b91969`。2026-12-01 の full run snapshot（CompileError の行が 3,176 件）
を、現在のソースで 1 ファイルずつ `check()` して再検査した）:

| 対象 | 現在のソースで見つかった key | 内訳 |
| --- | --- | --- |
| snapshot の CompileError 3,176 行を現在のソースで再検査 | 2,969（207 行は key が現在のソースに無い。key に関数内の文の位置が入るため、文の挿入・削除でもずれる） | 漏れ（単独でコンパイルできる）= 24（すべて TS2786。ClipRangeView 8 / DropScreen 7 / PreviewScreen 9）。TS6133 / TS18047 = 7（ExportScreen 5 / MinimapScreen 2）は自分のファイル内のエラーで、cross-file の上書き由来の TS2786 ではない（漏れではない） |

- 2026-12-02 に当時のソースで測った参照値は、3,176 行のうち 27 行が単独でコンパイルできた（すべて
  TS2786: ClipRangeView 8 / DropScreen 7 / PreviewScreen 12）
- 2026-12-01 以降にソースが変わっていないファイル（ClipRangeView / DropScreen）は key まで一致して再現した
- 件数と error code が変わったのは、PreviewScreen / ExportScreen / MinimapScreen / DetectingScreen の
  ソースが 2026-12-01 以降に変わったためである（key は関数内の文の位置を含むので、文の追加・削除で
  ずれる）。どのコミットが原因かは特定していない

**方針**: upstream の修正を待ち、ローカルでは回避策を入れない（案 A。#1181 の決定）。wrapper で
full run の後に再検査する案 B は full run ごとに約 7 分の再検査が増える。node_modules を patch する
案 C は `AGENTS.md` §外部依存の版固定規約 との整合に追加作業が要る。0.5.x に上げる案 D は
batch 化で漏れの範囲は狭まるが無くならず、mutator の挙動変化が大きいため別 issue とすべきである。いずれも本件
（製品影響なし）のコストに見合わない。ファイル内の before / after を比べるときは 1 ファイルの
`--include` で測り（漏れない）、full run や複数ファイルの計測では、同じソースでも run の構成で
`CompileError` と `Survived` の内訳が変わりうることを前提に読む。

### 変更したときのチェックリスト（テスト状況を完了させる）

`gui/src/**` または `gui/mutator.config.ts` 等を変えた PR は、以下を満たしてから出す。
**台帳の更新は PR マージ直前の最終コミット前に 1 回だけ行う。** 実装・修正の途中は
`--reporter` を付けた run で差分と gap を確認する（台帳は更新しない）。

- [ ] **PR マージ直前の最終コミット前に** `cd gui && npm run test:mutation` を**完走**させた（`--time-budget` で切ったままにしない）
- [ ] **計測対象を commit してから**計測した（未コミットのままでは台帳が書かれない）
- [ ] **変更したソース**に Survived が残っていない
      （`--fail-on-survived` が効く。残っていると exit 2 で止まり台帳が更新されない）
- [ ] 変更したソースの **NoCoverage**（`not reached`）も残っていない
      （ゲートは `Survived` だけを数えるので自動では止まらない。pass 1 のログの `not reached` 節と
      1 file 計測の gap で確かめる）
- [ ] 新しく Survived / NoCoverage になった mutant を triage した
      （テスト追加 / デッドコード削除 / `accept` + 理由。未 triage のまま放置しない）
- [ ] `accept` した / `mutator.accepted.json` を変えた場合は、その後もう一度計測した
      （追跡対象なので台帳が `STALE` になる。accept 自体は計測を変えないので差分 run で足りる）
- [ ] 更新された `gui/mutation-baseline.json` を commit した
- [ ] `npm run test:mutation:status` が `FRESH`（CI の `mutation-baseline` job と同じ判定）

**squash merge 後の新しいブランチも同じ** (#1179 / #1204): 最初の変更より前に計測する必要はない。条件は、
この worktree の marker（`.mutator/full-run.json`）が有効・設定が一致・`DEFAULT_SINCE`（最新の `origin/develop-*` を自動解決、
`MUTATION_BASE_REF` で上書き可）の ref を fetch 済みで、`merge-base(HEAD, DEFAULT_SINCE)` の内容が台帳と
一致する祖先（この 1 点だけ）があること。未コミットのままだと full になるので、`--reporter` で gaps を
見るのも最初の commit の後に行う（詳細は §「実行モードの切り替え（marker と argv）」の「squash merge
で計測 commit が履歴から消えた場合」）。

**ゲートの範囲**: `--fail-on-survived` は **変更したソース**（`--since <base>`）にだけ掛ける。
`--include-test-changes` の範囲（変更テストがカバーする関数の既存 survivor 多数）
までゲートすると、無関係なテスト編集でも大量の triage を強いるため。テスト変更分は
2 pass 目で計測して台帳に反映する（ゲートはしない）。

**`--reporter` を明示した場合**は 1 pass だけ回す（差分モードは `--since --include-test-changes`、
full モードは `--since` 無し）。
`--reporter agent` は stdout に JSON を 1 つだけ出す前提なので、2 pass にすると JSON が
2 つ並んで壊れるため。この経路はゲートなし（gaps の確認用）なので **台帳は更新しない**
（更新してしまうと `--reporter` を付けるだけでゲートを迂回できてしまう。codex review 2026-11-19 P1）。
台帳を更新するときは `--reporter` を外して `npm run test:mutation` を実行する。
wrapper 自身のメッセージは **stderr** に出る（stdout は機械可読な出力に譲る）。

モード判定は `npm run test:mutation -- --plan` で実行前に確認できる（`mode` / `certify` /
`since` / 実際に渡す argv を表示）。「なぜ full になったのか」はこの出力と stderr の 1 行目で分かる。

Iron Law 6 の GUI チェック（AGENTS.md）にも含めてある。CI が red のときは
job のログに「どのファイルが変わったか」と次のコマンドが出る。

### エージェント skill

`@mizchi/mutator` 同梱の skill を `.agents/skills/` に配置している
（`npx mutator init-skill --dir .agents/skills` の出力。**ただし `mutator/SKILL.md` の
1 文だけ `--dir` 前提に直している** — upstream は Claude Code の既定 skill ディレクトリを
指しており、この repo の配置 (`.agents/skills/`) と合わないため。更新時は `--force` で上書きした後、
同じ 1 文を直す）。

| skill | 用途 |
| --- | --- |
| `mutator` | セットアップ / 実行 / レポートの読み方 / CI / 閾値 / accepted mutant（`references/` に詳細） |
| `mutation-test-loop` | 生存 mutant を 1 件ずつ潰すループ（`--reporter agent` → テスト追加 → `--only` で再確認 → accept） |

#### この repo で skill を使うときの前提

skill 本文は upstream のまま（`--dir` の 1 文だけ修正）なので、以下の読み替えが要る。

| skill の記述 | この repo では |
| --- | --- |
| 「project root で `npx mutator ...`」 | **`cd gui` で実行する**（mutation の対象は `gui/`。`mutator.config.ts` と `mutator.accepted.json` も `gui/` 直下） |
| `--since <base>` の base は「usually `main`」 | wrapper は**前回計測時点の commit** を自動で入れる（`MUTATION_SINCE` で上書き可、検証あり。squash merge 後の内容一致祖先と rebase 時の分岐点フォールバックは §「実行モードの切り替え（marker と argv）」を参照）。手で回すときは `--since origin/develop-x.y.z` でもよいが、直前の計測を無駄にしないなら wrapper 経由が良い |
| `--since <base>`（step 1） | **テストを変えたときは `--include-test-changes` を付ける**（wrapper は 2 pass 目で自動的に付ける）。付けないとテスト変更だけの差分が 0 件になり、追加したテストが検証されない（2026-11-26 実測: 0 件 vs 1,028 件） |
| `--fail-on-survived` | wrapper の 1 pass 目（変更ソース）で付与する。skill の step 1 には無いので、skill だけで回すときは `--fail-on-survived` を足す |
| `references/ci.md` の GitHub Action | **不採用**。計測は 1 時間規模なので CI では回さず、**台帳のハッシュ比較だけ**をゲートにする |
| `pnpm add -D` | `npm` で導入済み（`gui/package.json` に exact pin） |
| Node.js 24+ | 同上。CI の `gui-frontend` は node 22 のままで、mutation は回さない |

**skill の `npx mutator` を直叩きすると台帳（`gui/mutation-baseline.json`）は更新されない**
（wrapper の完走時だけ書く）。skill のループで作業した後は、最後に
`cd gui && npm run test:mutation` を 1 回完走させて台帳を更新する。
`--only` / `--include` は部分実行なので台帳を書かない（未完了のまま green にできない設計）。

## README スクリーンショットの鮮度 (#944)

README のギャラリー画像 (`image/NN-*.png`) が現行の GUI source から撮られていることを
`scripts/check_screenshot_freshness.py` が内容ハッシュで検査する（CI job `screenshot-freshness`）。
契約の SSoT は `image/screenshot-manifest.json` と checker の docstring、撮影手順の SSoT は
`scripts/capture-readme-screens.mjs` の docstring。

- **再撮影は PR マージ直前の最終コミット前に 1 回だけ行う**。実装・修正の途中では
  `python3 scripts/check_screenshot_freshness.py` で drift の有無だけを確認し、画像と
  `sources_sha256` は確定させない。
- `source_exclude` は描画に直接影響しない source（テスト、型定義のみ、`gui/src/utils/**`、
  `gui/src/test-setup.ts`）だけを外す。画面・コンポーネント・CSS とそれらが読む状態・データは
  対象に残す。除外を変えたときは画像が変わっていないことを確認し、`--update` を 1 回実行して
  再 baseline する（記録済み PNG の sha256 は変わらない）。
- 撮影手順と `--update` の順序は `scripts/capture-readme-screens.mjs` の docstring が正。

## baseline drift の判定

`tests/test_scorebar_regression.py::TestNoResolutionCompat` 系の baseline mismatch が発生した場合、(A) 検知ロジック退行 vs (B) ffmpeg version 依存差異 を以下の手順で判別する。

### 背景

`_scan_cpu` (および GPU chunked decode) の `fps` filter は ffmpeg version 依存でフレーム選択タイミングが変動し、極短 (< 1s) blackout を取りこぼすことがある (PR #575 で確定)。version upgrade のタイミングで他 baseline でも再発する可能性があるため、mismatch 発生時はまず差異の原因を判別する。

### 判定 flow

1. `allaganeye debug-brightness <video>` で per-frame `-ss` probe による実 brightness を CSV 出力
2. baseline 乖離が発生した timestamp 周辺で、極短 (< 1s) blackout (brightness < `blackout_threshold=15`) が存在するか確認
3. `_scan_cpu` の chunked fps filter 経路と比較する。`ffmpeg -vf "fps=N,showinfo" ...` で output PTS と実フレーム内容を `mean:[Y ...]` から確認できる
4. **per-frame probe で blackout を捕捉するが fps filter で捕捉しない場合** → (B) ffmpeg version 依存差異
   - `pytest -m "slow or baseline_regen"` で baseline を再生成し、現環境の正しい結果に固定する
   - 検知ロジック自体は安定しているため、他の baseline (`20260116` / `20260119` 等) は引き続き pass することを確認
5. **per-frame probe でも blackout を捕捉しない場合** → (A) 検知ロジック退行
   - 該当コミットを `git bisect` または review で特定
   - (B) と異なり baseline 更新で対処してはならない (退行を「正」と認めることになる)

### 事例

PR #575 / issue #560: ffmpeg 8.1 で `20260118` baseline の Match 8 end が 281s 乖離。per-frame probe で 6184.0-6184.8 の 0.8s 幅 blackout を捕捉できたが、`fps=0.5` filter は output PTS 6184 のラベルで実際は ~6185.1s 時点のフレーム (Y-mean=45) をサンプリングしていた (`showinfo` で確認)。(B) 案で baseline を `6184.0 -> 6465.25` に更新して対応。fps filter 廃止による根本対策は #576 で実施済み。

### detect fps filter 廃止後の運用 (#576 → #864)

PR #576 (detect fps filter 廃止) で default path から fps filter が消え、さらに
PR #864 で legacy path と transitional な rollback env var ごと撤去された。
現在 detect の chunk decode は frame-index ベースの
`select='not(mod(n,N))'` のみで、**ffmpeg version upgrade による Pass 1
brightness drift は構造的に発生しない**。

- baseline mismatch が観測された場合、(B) ffmpeg version 依存差異 という
  選択肢は既に存在しない。**(A) 検知ロジック退行**として扱う
- 切り替えて再現確認するための legacy path はもう無いので、本 S 冒頭の
  (A)/(B) 判定 flow は #864 以降 **(A) 一択**に縮退している。以下の記述は
  v0.3.0 以前の baseline を追跡する際の歴史的経緯として残す

### 検証データの保存場所

PR #575 で取得した brightness 比較表 (per-frame probe vs chunked fps の対比) は [`docs/video-processing.md`](video-processing.md) §「ffmpeg fps filter の version 依存制約」に記録されている。

## v0.3.0 L3 work 用 regression baseline

v0.3.0 (= 新 L3) の Pillar 3 (perf 改善) と Phase 2b (scorebar ROI 適応) は既存 detect / export パイプラインを touch するため、改修前後で検知結果 + 書出し結果に regression がないことを **bit-exact baseline 比較** で保証する。

§baseline drift の判定 (ffmpeg version 依存差異) とは別軸で、**同一 ffmpeg version での実装変更 regression** を見る。

### baseline 動画セット (2 系統)

| 系統 | 動画 | 役割 |
| --- | --- | --- |
| OBS baseline | `test-data/obs-*.mkv`（代表 OBS 録画 5 本、Phase 1 child issue で選定） | 正常検知可能な録画で改修後 regression なし保証 |
| VTuber primary benchmark | `test-data/vtuber-gyawa.mp4` (7.5 GB, gyawa 提供 2026-05-18。元 `E:\videos\gyawa_vatos\2772549129-...mp4`) | Phase 2 input adapt の primary test target + Pillar 3 robustness 検証 |

### baseline 定義

| 項目 | 内容 | 比較方法 |
| --- | --- | --- |
| 検知結果 | `metadata.json` の `matches` (`index` / `start_time` / `end_time` / `duration` / `type` / `output_file`) + `gaps` | bit-exact (JSON canonical 比較)。`detected_at` は除外 |
| 書出し結果 (split) | 試合 MP4 のファイルサイズ + SHA-256 hash | byte-exact (`-c copy` 無劣化のため決定論的) |
| 書出し結果 (export GUI) | encoder/version 依存で byte-exact 不可 | ffprobe メタデータ (長さ・解像度・fps・codec) + 任意 1 フレーム抽出 spot check |

### 配置規約

```text
tests/baselines/v0.3.0/
├── vtuber-primary-ground-truth.json     # VTuber 5 試合 ground truth (spec §8.6)
├── <obs-baseline-N>.metadata.json       # 改修前 detect 結果 snapshot
└── <obs-baseline-N>.split.json          # 改修前 split MP4 sizes + SHA-256
```

動画本体は repo に commit しない。metadata snapshot のみ commit。

### 比較スクリプト

```powershell
python scripts/compare-baseline.py tests/baselines/v0.3.0/<video>.metadata.json output/<video>/metadata.json
# exit 0 = match, exit 1 = diff detected
```

詳細仕様は [`docs/superpowers/specs/2026-05-18-v030-l3-redefinition-design.md`](superpowers/specs/2026-05-18-v030-l3-redefinition-design.md) §8 を参照。

## プラットフォーム固有の注意点

二拠点並列開発における担当境界の正は [`docs/l2-workflow.md` §二拠点並列開発](l2-workflow.md#二拠点並列開発-wsl2--windows)。

### Windows（重量級実動画テスト・Windows 固有確認の担当拠点）

- 重い実動画テスト（`pytest -m slow` / `slow_detect` / `slow_pipeline` / `slow_gpu` / `tests/test_indicators_gt.py` / `tests/test_vtuber_gt_regression.py` / `tests/test_masked_baseline_regression.py` / `tests/test_audio_integration.py` / baseline 再生成）、テスト動画 (`test-data/`、Windows 側 clone) の保全・checksum 照合、`scripts/build-portable-zip.ps1` の Pester テストおよび実ビルドは Windows 側で実施する
- ffmpeg のパス自動検索: `ALLAGANEYE_FFMPEG` 環境変数で BtbN LGPLv3 shared (配布物と同一、libdav1d 入り) を指定する運用を推奨 (#508)。既存 winget (`Gyan.FFmpeg`, GPL) のインストール先も後方互換で自動検索される
- GPU テスト: NVIDIA GPU + 最新ドライバが必要。GPU がない環境では自動的に CPU モードにフォールバックする

### Linux / WSL2（日常開発・GUI E2E・mutation testing の担当拠点）

- 日常の Python unit test (`pytest`、slow 除外)・`ruff`・`ty`・Linux `pwsh` による `tests/scripts/test_check_feature_announcement.py`・GUI unit test / mutation testing・`shellcheck`・docs ガードは WSL2 で完結させる（`win32` / `os.name == "nt"` 専用の non-slow テストは Windows CI `python-windows-path-sandbox` で補完する。範囲は下の「クロスプラットフォームテストの実行範囲」を参照）
- GitHub Actions の `python` / `gui-frontend` に加え、`gui-rust-linux` が Linux の WebKitGTK 依存を入れて `cargo test --lib --no-default-features` を実行する
- WSL2 (Ubuntu 24.04) + Xvfb + WebKitWebDriver で実 Tauri バイナリの GUI E2E（スモーク / `--workflow`）を回せる。これは GUI 評価の標準機構であり、手順・ルール・クリーンアップは [`docs/wsl-gui-test.md`](wsl-gui-test.md) と skill [`gui-eval`](../.agents/skills/gui-eval/SKILL.md) を参照
- 実動画での長時間処理・GPU テストは Windows 側担当（CI は GPU なし、WSL はソフトウェア描画）

### macOS（未検証）

- Homebrew (`/opt/homebrew/bin`, `/usr/local/bin`) から ffmpeg を自動検索するコードはあるが動作確認なし
- CI 未構築

### クロスプラットフォームテストの実行範囲（#32）

- **Windows 専用の non-slow テスト**（`sys.platform != "win32"` または `os.name != "nt"` で Linux では skip されるテスト）は、CI job `python-windows-path-sandbox`（`windows-latest`）が全件実行する。選択元は `.github/workflows/ci.yml` にある 2 行の pytest で、対象は次のとおりである: `tests/test_export_pool.py`・`tests/test_export_ffmpeg_runner.py`・`tests/test_clips_cli.py`・`tests/test_path_schema_contracts.py`・`tests/scripts/test_check_doc_code_refs.py` の 5 ファイルに含まれる Windows 専用テスト、および `tests/test_export_cli.py::test_export_rejects_case_only_identity_collision`・`tests/test_minimap_command.py::test_minimap_rejects_case_only_identity_collision`・`tests/test_ffmpeg_path.py::TestErrorMessage::test_windows_recommends_btbn_lgpl_and_keeps_winget_fallback`・`tests/hooks/test_scaffold.py::test_resolver_derives_git_bash_from_git_exe` の 4 nodeid
- 第 1 行の `-k "not export_cli"` は、`tests/test_path_schema_contracts.py` の `export_cli` 名の 4 nodeid が encoder 列挙で ffmpeg を要求するための除外である。この 4 件は Windows 専用テストではない（ubuntu-latest の `python` job が実行する）
- **対象外**: macOS（`sys.platform == "darwin"` 専用テストと macOS ランナー）、Windows での ffmpeg / GPU を要するテスト（この job は ffmpeg を入れない）、`slow` マーカー付きテスト（Windows 実機で手動実行する）

## Rust テスト基盤・Oracle・移行台帳

`v0.5.0` の Rust コア・ネイティブ CLI 一本化（`#1277`）に向けたテスト基盤と無退行検証コマンドは次のとおりである。

- **Rust テスト基盤**: ルート `Cargo.toml` の `[workspace.dependencies]` で `proptest =1.12.0`・`assert_cmd =2.2.2`・`predicates =3.1.4`・`insta =1.49.0` を固定している。実行には `cargo-nextest 0.9.154`（`cargo nextest run -p allaganeye-core -p allaganeye-cli` / `cargo nextest run --lib --no-default-features -p allaganeye-gui`）と差分 mutation testing（`cargo mutants -p <crate> --no-shuffle` または `--in-diff`）を使用する。
- **Layer 1 / Layer 2 Oracle ハーネス（`scripts/oracle/`）**: 許容誤差は `scripts/oracle/common.py` の `ORACLE_TOLERANCES`（設計 spec §3.2 と同値）で定義する。`python3 scripts/oracle/generate_golden.py --list` / `--domain <name> [--check]` で Layer 1 黄金フィクスチャ（`tests/fixtures/oracle/`）を生成・検査し、`python3 scripts/oracle/diff_cli.py --version-smoke` または `-- <cli-args...>` で Python CLI と Rust CLI の終了コード・stdout・`metadata.json`・JSONL wire・出力ファイル集合を比較する。`--no-audio` オプションは PR 1-1 spec §7.1 に従い対照対象から除外される。
- **Layer 3 `G1〜G7` バイナリ切替（`tests/cli_harness.py`）**: `ALLAGANEYE_CLI_BIN=python|rust` で `test_v030_baseline_regression.py`・`test_masked_baseline_regression.py`・`test_vtuber_gt_regression.py` の呼び出し先を切り替える。`rust` 指定時は `ALLAGANEYE_RUST_CLI_PATH` またはワークスペースの `target/{release,debug}/allaganeye[.exe]` を参照し、バイナリ不在時は Python へフォールバックせず失敗する。
- **Layer 4 移行台帳ゲート（`scripts/check_test_migration_ledger.py`）**: `docs/superpowers/specs/2026-12-20-pytest-migration-ledger.json` と実 `tests/**/*.py` ツリーの整合（未登録・理由なし削除・件数ずれ・`retired` 残存）を CI `python` ジョブで検査する。`PR 3-8` では `--strict-retirement` を付与して未移行 0 件および `keep-*` の `allaganeye` import 残存 0 件を検証する。
