# Allagan Eye GUI — UI Interaction Spec

> **スコープ**: 8 画面 (drop / detecting / complete / preview / export / minimap / indicators / clips) の **UI 部品ごとの入出力・利用者に見える状態遷移・不変条件** を定める source of truth。画面間遷移は [ui-architecture.md](ui-architecture.md)、画面レイアウトとデザインシステムは [design/README.md](design/README.md)、metadata.json データ契約は [metadata-spec.md](metadata-spec.md) を参照。
>
> **a11y 方針**: focus visible / キーボード全機能操作 / disabled 理由表示 / screen reader scope は [a11y-policy.md](a11y-policy.md) を参照。本 doc は UI 部品レベル、a11y-policy.md は application-wide 方針を担当する。
>
> **実装参照の書き方 (CI 検査対象、#910)**: 実装箇所は行番号を使わず名前参照で書く。書式は「相対リンク + `の` + backtick の symbol」（例: [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `handleApply`）。`scripts/check-doc-code-refs.mjs` (CI job `doc-code-refs`) がリンク先ファイルと symbol の実在を確認する（コメント除去後 source と照合）。`の` で束縛されていない backtick（散文・UI ラベル・CSS 値・状態名）は検査対象外。同じファイルの symbol を 3 連続以上並べるときは 2 連続まで束縛し、以降は bare backtick にしてよい（bare 分は手で実在確認する）。
>
> **記述範囲**: React の内部 state 変数名・hook 実装手順は書かない。画面の入出力・利用者から見える状態遷移・不変条件だけを書く。

## 1. 共通原則

8 画面すべての UI 部品は本節の原則に準拠する。違反は #589 系統のバグとして扱い、レビュー時は本節を照合する。

### 1.1 編集の反映: input → dirty 即時反映

- フォーム input (text / number / select / textarea / radio / checkbox) の変更は **debounce 200ms 経由**で metadata 編集に反映し、`dirty`（未保存の変更あり）を即時に立てる
- auto-save (#517) は独立した別 debounce (500ms) で `metadata.draft.json` に書く（UI dirty 反映と disk persist を分離する）
- **即時 commit が必要な操作**: toggle (skip / type 切替) / 数値 stepper クリック / プルダウン選択は debounce せず変更時に同期反映する
- **例外 (commit しない)**: UI 一時表示専用 (フィルタ・検索・ソート選択等) と session-local な実行設定（export の出力先・命名規則・コーデック等、§3.4）は metadata に commit しない
- **禁止**: ローカル状態だけで保持し「適用」ボタン押下時に一括反映する設計（dirty バッジ・auto-save・confirm がすべて不発になる）
- 入力中に表示が壊れないよう、表示用の値はローカルに保持してよいが、変更は commit 経路（debounce 経由の update）に乗せる

### 1.2 disabled 条件は理由表示必須 (tooltip + inline)

**原則**: ボタン・input の `disabled=true` は必ず理由を表示する。表示は **(a) 当該要素の tooltip (`title` 属性 + `aria-describedby`)** と **(b) 近傍の inline hint** の両方を提供する。

| 表示形式 | 用途 | 必須範囲 |
| --- | --- | --- |
| tooltip 単独 | 副次ボタン (FrameStrip 内 stepper、行内アイコンボタン等) | 副次 UI |
| inline hint 単独 | 主要 CTA 周辺で常時可視化したい理由 | 主要 CTA は inline 必須 |
| tooltip + inline 併用 | 主要 CTA (適用 / 元に戻す / 書き出し開始 等) | **主要 CTA は両方必須** |

- `aria-describedby` で理由要素の id を参照させ、screen reader が disabled の理由を読み上げる
- inline hint は赤字エラーではなく補助色 (`var(--ae-text-dim)` 系)。理由文は**行動指針を含む形**にする（否定形だけで終わらせない）

### 1.3 silent loss 防止: dirty consume 側で confirm

**原則**: `dirty=true` の状態で編集破棄を伴う操作 (画面遷移・別 match 選択・元に戻す・アプリ終了) が発火する場合、必ず confirm ダイアログを挟む。confirm は **Tauri 2 plugin-dialog の `ask`** (`@tauri-apps/plugin-dialog`) を使う（WebView2 は `window.confirm` / `window.alert` / `window.prompt` を no-op にするため native dialog 経路必須。全画面で統一し `dialog:allow-ask` を capability に入れる）。

| consume 経路 | confirm メッセージ (canonical) | 出現画面 |
| --- | --- | --- |
| `[◀ 一覧へ]` (preview → complete) | 未保存の変更があります。破棄して一覧へ戻りますか？ | preview |
| `[書き出し]` (preview → export) | 未保存の変更があります。破棄して書き出しへ進みますか？ | preview |
| 別 match double-click / `[境界を調整]` | 未保存の変更があります。破棄して別の match を開きますか？ | complete → preview |
| `[元に戻す]` (RestoreButton) | 編集を含めすべて元に戻します。よろしいですか？ | complete / preview |
| `[× 閉じる]` (drop screen reset) | 未保存の変更があります。破棄してファイル選択へ戻りますか？ | complete |
| 試合行 [スキップ] toggle | 不要 (toggle 自体が即時 commit + dirty 立て、破棄ではない) | complete |
| ウィンドウ × (running 中) | #523 で別途実装 (本 doc 範囲外) | 全画面 |

**確定挙動**: confirm OK → 編集破棄（`metadata` を最後の persisted 状態に戻す）+ 遷移先の画面状態操作。confirm キャンセル → 編集保持、画面遷移なし。dirty=false（適用直後 / 編集なし）→ confirm スキップで即遷移。

**lint 強制 (#643)**: `window.confirm` / `window.alert` / `window.prompt` の bare 呼び出しおよび `window.X` 経由 member access は `gui/.oxlintrc.json` の `no-restricted-globals` + `no-restricted-properties` で error にし、`npm run lint` / CI gui-frontend job を fail させる。

### 1.4 sample mode (filePath==null) の read-only 明示

**原則**: sample metadata (`metadataStore.filePath === null`) は**編集不可 (read-only)** として扱い、編集系 UI 部品はすべて grayed out + 上部に常時 hint を表示する。

| 部品種別 | sample mode の扱い |
| --- | --- |
| 編集 input (start/end TC、name、type/type_override、skip toggle 等) | **disabled** (tooltip 理由表示) |
| 主要 CTA (適用、元に戻す、書き出し開始) | **disabled** + inline hint「サンプル動画では保存できません」 |
| 編集を伴わないナビゲーション (画面遷移、行選択、stepper の表示更新等) | **操作可** (学習目的を阻害しない) |
| 開発者向け StateSwitcher (右上 float) | sample mode と独立に常時操作可 |
| 上部 inline banner | 常時表示「サンプル動画です。実際の動画を選択すると保存できます。」 |

検出条件は **`metadataStore.filePath === null`** に集約する（`metadata !== null && filePath === null` を「sample である」の唯一の判定とし、コンポーネント個別に推定する分岐を作らない）。

### 1.5 エラー表示の一貫性 (inline + toast)

**原則**: 失敗系の表示は **(a) 失敗を引き起こした操作元の inline error** と **(b) 画面右上の global toast** の併用を基本とする。

| 表示チャネル | 用途 | auto-dismiss |
| --- | --- | --- |
| inline error (操作要素直下に赤地 small text) | 直前操作の失敗理由を文脈付きで提示。フォーカスを保持しやすい | しない（操作再試行 / 別操作で消える） |
| global toast (画面右上) | 操作元から離れた箇所で発生したエラー、または短時間で消えてよい要約通知 | 5 秒 |
| inline + toast 併用 | apply / restore / export 等の主要操作の失敗（inline で原因明示 + toast で「保存に失敗しました」要約） | toast のみ 5s、inline は明示 dismiss まで残す |

**文言指針**: 技術詳細ではなく行動指針を含める（例: 「Disk full のため保存できませんでした。空き容量を確保してから [再試行] してください」）。二段構造（1 行目で何が起きたか / 2 行目で次の行動。inline は 2 行、toast は 1 行に圧縮）。i18n キー素のまま (例: `error.apply.failed`) は禁止。

**禁止**: `console.error` のみで UI に出さない / `alert()` で flow を強制停止する / エラー内容を握りつぶして success 扱いにする。

**ErrorModal との分離 (#614)**: `ErrorModal` は**想定外エラー (Rust panic / unhandled JS exception / React 内部例外) 専用**で `isRecoverable=false` がデフォルト。recoverable error は本節の inline + toast に流す。両者は排他で、同一画面内に重複しない。詳細は [ui-architecture.md](ui-architecture.md) §4 エラー伝搬フロー。

**AppError `code` ベースの分岐ルール (#663)**: ①`state.mtime_conflict` は apply path → ConflictModal (modal 表示)。②その他の AppError code → inline error（`message` と `hint` を `InlineErrorHint` で表示）。③catch ブロック以外で error を扱わない（`alert()` / `console.error` のみは禁止）。④globalErrorListener が拾うのは uncaught (window.error / unhandledrejection / panic) のみで、catch 済 Tauri command error は ErrorModal に出さない。

**ConflictModal の hint slot 規約 (#695)**: `state.mtime_conflict` の ConflictModal は ①1 行目に AppError.message を danger 色 ②2 行目に AppError.hint を `💡` prefix + 補助色（null 時は非表示）③3 行目に modal 局所文言「「キャンセル」で何もせずこのモーダルを閉じます。」を常時表示する。modal 局所文言は modal-only な action（キャンセル等）に限定し、AppError hint と重複させない。

### 1.6 ファイルパス表示の原則 (#676)

**原則**: ユーザーが現在扱っている動画ファイルを「どのフォルダのどのファイルか」識別できるよう、path 表示領域を持つ画面の主要表示領域で **絶対 path** を可視化する。fileName だけの表示は禁止（同名ファイル区別不能のため）。

| 観点 | 規定 |
| --- | --- |
| 表示形式 | **fileName 主表示 (primary) + 親ディレクトリ副表示 (secondary)** の 2 段構造 |
| primary 行 | fileName のみ（13-16px、`--ae-text-bright`） |
| secondary 行 | parent dir のみ。`gui/src/styles/path-display.module.css` の `.pathSecondary`（11px / 補助色 / mono） |
| truncate | secondary 行は左側省略 (RTL ellipsis + `unicode-bidi:plaintext`、`.pathSecondary` に集約) |
| hover ツールチップ | 必ず container `<div>` に `title={fullPath}` を付与（primary/secondary 個別ではなく container 1 個） |
| path source-of-truth | drop=`info.path` / detecting=`selectedVideoPath` / complete・preview・export・minimap・indicators・clips・ClipRangeView=`videoSource` (= `selectedVideoPath ?? metadata.source`) |
| path 分解 | `gui/src/utils/path.ts` の `splitPath(absPath)` で `{fileName, parentDir}` を取得（例外を投げない） |
| parentDir 空 | parentDir が空文字列のとき (separator の無い相対名など) は secondary 行を非表示。drive root は `C:\` / `C:/` と区切り文字を残すので secondary 行を表示する (#1194) |
| data-testid | container に `<screen>-path` を基本とする。1 画面に複数あるとき or phase 固有のとき context 接尾辞を入れる（例: `drop-selected-path` / `detecting-path` / `detecting-error-path`） |
| a11y | `aria-label` 等の screen reader 専用属性は新規追加しない（a11y-policy.md 準拠）。`title` 属性 + visible text のみで識別性を担保 |
| recent list (§2.1.3) | **例外**: 1 行 (フルパス + 左側省略) を維持し `.recentName` を使う。本節の 2 段構造は適用しない |

**禁止**: fileName のみで親 dir を表示しない / `metadata.source` を直にバインドし truncate / title を付けない / 画面ごとに truncate ルールを CSS にコピペする（共通 module で集約）。

**画面別適用箇所**: §2.1.4 (Drop SelectedCard) / §2.2.2 (Detecting Header) / §2.2.8 (Detecting error view) / §2.3.2 (Complete sourceBox) / §2.4.16 (Preview header path display) / §2.4.18 (Preview のクリップ範囲調整画面) / §2.5.2 (Export header) / §2.6 (minimap header、`data-testid="minimap-path"`) / §2.7.10 (Indicators header) / §2.8.7 (Clips header)。新規サブセクションは既存 anchor 互換のため各 §2 の末尾に追加する。

### 1.7 設定項目の help 表示 (#1135)

**原則**: label と現在値だけでは「何の値か・変えると何が起きるか」が分からない設定項目には説明を読める help 表示を付ける。対象は**効果が非自明で、誤設定が結果を壊す** control（検知しきい値・並列度・実行モード等）。「値を変える判断をユーザーに委ねているか」で判断する。

| 観点 | 規定 |
| --- | --- |
| 実装 | [HelpTip.tsx](../gui/src/components/HelpTip.tsx) の `HelpTip` を共通部品として使う |
| trigger | `?` の icon-only button。`aria-label` に「<項目名>の説明」を入れる |
| 開く / 閉じる | hover / keyboard focus / click (pin) で開き、hover 終了 / focus 離脱 / Escape（open 中は document capture で消費し blur もする）/ 別 control click で閉じる。**focus でも開くので Tab だけで読める** |
| 本文の内容 | 何を決める値か / 効果の向き / 既定値 / GUI と CLI のレンジ差異 / どういう状況で変えるべきか |
| 数値の出所 | 既定値・レンジはコードの定数を JSX と help 文で共有する（doc に数値を複製しない） |
| 配置 | 既定は trigger の下。viewport 下端までの残りが 220px 未満なら上向きに反転する。右端フリップは `window.innerWidth - rect.left < 300` かつ左の余白 `rect.right >= 300` のときに行い、右端揃え (`right: 0; left: auto`) にする。左の余白が 300px 未満なら右端揃えにしない。開いたままの resize / scroll でも再計算する |
| a11y | screen reader 専用属性 (`aria-describedby` / `role="tooltip"`) は追加しない（a11y-policy.md の scope に従う） |
| 禁止 | ネイティブ `title` のみで済ませる（キーボードから読めず、表示まで約 1 秒待たされる）/ 説明を常時表示してレイアウトを押し広げる |

**適用箇所**: §2.1.10 (詳細設定パネルの 7 項目) / §2.5 (Export の 3 項目) / §2.6 (Minimap の 4 群) / §2.7.6 (Indicators の領域フォーム) / §2.8 (Clips の 9 項目)。同じ種類の入力 (領域 X/Y/W/H・出力先・命名規則・形式) は `gui/src/constants/helpText.ts` の共通文言を使う。

## 2. 画面別 UI 部品状態機械

§2 は 8 画面を **1 画面 = 1 PR** で順次追加する (#590)。各部品は「部品名 / 利用者に見える状態・操作 / 不変条件・例外」で記述する。画面の状態名はコードと 1:1 に対応させ、`code span` で grep 可能にする。

### §2.1 drop

**状態**: `idle | selecting | probing | selected | probeError`。`metadataStore` は触らない（metadata.json 未ロード）。`appStateStore.setSelectedVideoPath(path)` を `[OK — 検知開始]` 確定で呼び、`navigate('detecting')` で遷移する。dirty 編集なし（§1.3 対象外）。drop screen 自身が sample mode を解除する起点なので §1.4 対象外。エラーは inline（phase=probeError で画面メイン領域を置換）のみで toast は使わない。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.1.1 D&D zone | `idle` (待受、gold 破線) / `over-valid` (cyan 破線 + 薄背景) / `over-invalid` (danger 破線 + `⊘` icon + 「非対応形式 (.mp4 / .mkv / .avi / .mov のみ)」inline) / `disabled` (他 phase 時は drag を ignore、視覚不変) | Tauri webview `onDragDropEvent` の drop → 拡張子 validation pass → `probing`。HTML5 経路は jsdom テスト fallback。拡張子は大文字小文字非区別、複数ファイル drop は最初の valid 1 件のみ採用、フォルダ drop は reject（`probeFn` 未呼出 + phase 不変）。drag-leave で復帰 |
| §2.1.2 [参照…] button | `idle` (phase=`idle`) / `disabled` (phase=`selecting/probing`)。`selected` / `probeError` では dropZone ごと SelectedCard / ErrorCard に置換 | click → file picker → `probing`（`probeError` からは `selecting` へ）。selecting 中は `<LoadingSpinner label="選択中" />`、probing 中は `<LoadingSpinner label="解析中" />` を併記 |
| §2.1.3 直近の録画 list (#571) | `idle` (phase=`idle`) / `disabled` (他 phase)。各行は `[◈] [full path] [date] [GB]`、長い path は左側省略 + hover title | 履歴は `<install dir>/recent.json`（exe ディレクトリ配置、最大 10 件、重複は最新化、`\\?\` prefix は strip）。行 click → `probing`。履歴ゼロ件は「履歴はまだありません」。ファイル不在 entry は自動 prune + 永続化更新、破損は空配列扱い。同 path 再選択は dedup でトップに移動（Windows は case / separator insensitive）。I/O エラー時は `recentHeading` 直後に inline notice (`role="alert"`、`data-testid="recent-notice"`) を表示し、次回 load/add 成功で自動消去（dismiss なし） |
| §2.1.4 SelectedCard | phase=`selected` のときのみ表示（probe 結果カード、`data-testid="drop-selected-card"`） | 表示専用で mutation なし。`probeInfo` が null なら render しない。§1.6 準拠: `info.path` を `splitPath()` で分解し primary (fileName) + secondary (parentDir 左側省略) + container `title={info.path}`、`data-testid="drop-selected-path"` |
| §2.1.5 [キャンセル] button | phase=`selected` のみ表示、click で `selected → idle` | confirm 不要（まだ編集なし）。D&D 経由 selection も同じ `selected` に集約される |
| §2.1.6 [OK — 検知開始] button | phase=`selected` のみ表示、click で `setSelectedVideoPath(path)` + `navigate('detecting')` | `probeInfo` 不整合時は no-op。navigate 後の detecting で metadata load を行うため本押下時点で `metadataStore` は触らない |
| §2.1.7 probeError card | phase=`probeError` のみ表示（`data-testid="drop-error-card"`、`role="alert"`） | file picker 失敗・probe 失敗のいずれもこの card に集約。§1.5 文言指針に従う |
| §2.1.8 [閉じる] button | phase=`probeError` のみ表示、click で `probeError → idle` | confirm 不要。idle に戻ると D&D zone と [参照…] が再度有効化される |
| §2.1.9 [再試行] button | phase=`probeError` のみ表示、click で file picker を再起動（`probeError → selecting`） | 連続失敗時も常に [閉じる] で idle に戻れる。前回 error は消える |

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.1.10 詳細設定パネル (DetectionParamsPanel) | SelectedCard の meta 表と `[OK]/[キャンセル]` の間に collapsible 配置。header toggle (`collapsed` 既定 / `expanded`)、collapsed 時に既定以外の値があれば「(変更あり)」chip | 値は `detectionParams` に保存し `reset()` まで session 中保持（localStorage なし、再起動で default）。[リセット] は全項目を `DEFAULT_DETECTION_PARAMS` に戻し modified でないとき disabled。`aria-label` に default 値を含める |
| §2.1.10.2 検知しきい値 slider | 0-50 (CLI は 0-255 だが UI は実用域 0-50、default 15)、値表示 | 変更は `start_detect` の `params.blackoutThreshold` に渡る |
| §2.1.10.3 ワーカー数 input | 0 (自動、`(自動)` hint) / 1-32。0 は `--workers` flag 省略に変換 | `Number.isFinite` ガード。`0` は UI 上の auto sentinel |
| §2.1.10.4 GPU tri-state | `自動` (CLI omit) / `ON` (`--gpu`) / `OFF` (`--no-gpu`)。`role="radiogroup"` + 3 つの `role="radio"`、`aria-checked` | 3 値 `Option<bool>` で排他 flag に変換 |
| §2.1.10.5 [リセット] button | params == default のとき disabled、それ以外で active | default 値に戻す（`selectedVideoPath` など他 state は触らない）。`aria-label` に default 値を含める |
| §2.1.10.6 styling / a11y / Tab order | 既存 field/value pattern と同系統、色 token 再利用（新規追加なし）。Tab order は header toggle → 各 help トリガー → 各入力 → [リセット] → [キャンセル] → [OK] の自然順 | header は `aria-expanded` / `aria-controls`、input は `<label htmlFor>`、tri-state は `aria-label` + `role="radio"`。音声ベース昇格オプションは audio 機能廃止 (#327 / #865 期限なし凍結) のため UI 非公開 |
| §2.1.10.7 help トリガー (HelpTip) | 7 項目すべての label 右に `?` help トリガー、hover / focus / click で説明 | §1.7 準拠。`aria-label` は「検知しきい値の説明」等。本文の数値はコード定数から組み立て、doc に複製しない |
| §2.1.10.8 検知経路 radio (#1136) | `標準` / `マスク録画` (`--masked`) / `配信レイアウト` (`--vtuber`) の 3 択 radio | 両 flag は CLI で相互排他 (exit 5) のため 1 列の 3 値で持つ。`standard` は両キーを送らず従来と同一 argv（Rust unit test が pin）。両方 `Some(true)` は `validation.detection_path_conflict` で reject（spawn 前検証）。結果は metadata の `detection_params.masked` / `vtuber` に記録 |
| §2.1.10.9 KO / ASSIST ON / OFF (#1141) | `ON` (既定、`indicators=true`) / `OFF` (`--no-indicators`)、`role="radiogroup"` + 2 radio、`data-testid="detection-params-indicators"` | CLI 既定が ON のため `toStartDetectParams` は boolean を常に送る。ON 時は detecting の 3 段目バー (§2.2.5b) が出る。結果は metadata の `events[]` / `indicator_layout` に書かれ、失敗時は `warnings[]` に `indicators_failed` が入るが試合分割は保持される |
| §2.1.10.10 最小暗転時間 input (#1255) | `data-testid="detection-params-min-blackout"`、`type="number"`、下限 0 / 刻み 0.5 / 既定 3.0 | 変更は `start_detect` の `params.minBlackoutDuration`（`--min-blackout-duration`）に渡る。既定値のままならキーを送らない（Rust unit test が pin）。空文字・負値は store を変更せず、blur で現在値の表示に戻す。精密計測後の判定は `min(指定値, 1.5)` のため、1.5 より大きい値を指定しても判定は変わらない（help 本文にも明記） |
| §2.1.10.11 最小試合時間 input (#1256) | `data-testid="detection-params-min-match"`、`type="number"`、下限 1 / 刻み 1 / 既定 300.0 | 変更は `start_detect` の `params.minMatchDuration`（`--min-match-duration`）に渡る。既定値のままならキーを送らない（Rust unit test が pin）。CLI が 0 以下を exit 5 で拒否するため下限 1 とし、1 未満や空文字は store を変更せず blur で現在値の表示に戻す |

> help 本文: 検知経路は 0 暗転時にマスク向け fallback が自動発動する (#821) 事実を含め、KO / ASSIST は所要時間（2.8 時間で約 4.5 分 / 944 秒で約 25 秒）と「失敗しても分割結果は失われない」ことを書く。文言は `DETECTION_PATH_HELP` / `INDICATORS_HELP` を参照。

### §2.2 detecting

**状態**: `running | cancelling | cancelled | completed | error`。detecting screen は `start_detect` resolve 後に **`metadataStore.load(metadata_path)` を 1 回呼ぶ**。`selectedVideoPath` が null の StateSwitcher dev mode 経路でのみ `loadSample()` にフォールバックする。`selectedVideoPath` は読むのみで mutation しない。dirty 編集なし（§1.3 対象外）。エラー表示は §1.5 のうち inline を採用しない（観測フローに専念）。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.2.1 AllaganSigil | phase=`running` のみ回転、それ以外は静止（装飾 SVG、`role` 未指定） | アニメーション停止が phase 終端への到達を視覚通知する |
| §2.2.2 Header | caption / fileName / meta（`probing` event payload の width × height / fps / codec / duration_s、受信前は暫定表示） | §1.6 準拠: `selectedVideoPath` を `splitPath()` で分解し primary `.fileName` + secondary `.pathSecondary` + title、`data-testid="detecting-path"`。null 時は fileName `'(video)'` + secondary 非表示 |
| §2.2.3 progressBadge | 0-100 を四捨五入表示。経過時間と簡易 ETA（進捗 0% / 100% 付近は非表示） | `phase === "indicators"` の間は外挿を使わず CLI の `eta_s` をそのまま表示する（全体 progress が 97-99% に張り付くため）。`eta_s` 未受信の間は残り時間を出さない |
| §2.2.4 PhaseRow.Detecting | progress bar `pending` (0%) / `running` / `done` (100%)、`data-testid="phase-row-detecting"` | 粗スキャンの進捗に追従 |
| §2.2.5 PhaseRow.Refining | progress bar 2 個目、`data-testid="phase-row-refining"` | 精密計測の進捗に追従 |
| §2.2.5b PhaseRow.Indicators (#1141) | 3 個目の `PhaseRow`（`data-testid="phase-row-indicators"`、表示名 `Indicators` / `KO / ASSIST`）。`detectionParams.indicators` true の run で表示（既定 ON）、OFF の run では非表示 | CLI の `phase: "indicators"` イベントの `completed / total`（走査済み秒 / 総尺秒）比で描く（全体 progress から導出しない）。キャリブレーション失敗時は 0% のまま `done` に至るが `warnings[]` に `indicators_failed` が残り完了画面は境界を表示する。キャッシュ hit + 既存結果ありでは走査を省き CLI が `completed == total` を 1 回出すので即 100%、ログに「既存の検出結果を再利用しました (N 件)」が出る |
| §2.2.6 live log | append-only 表示（`role="log"` + `aria-label="detect log"`）、CLI stdout 1 行 = 1 entry、最大 80 行で truncate、phase 別に info / done / error / warn を色分け | store には永続化しない |
| §2.2.7 [中断] button | phase=`running` で活性、他 phase では disabled（`DisabledTooltip` の理由「検知実行中のみ中断できます」）。click で `running → cancelling` | kill で走行中の detect（CLI + ffmpeg 子）を reap してから `cancelling → cancelled`。kill が in-flight を reap すると `subprocess.cancelled` で reject されるが error 画面化せず cancelled に帰着する。`cancelling` 中の連打は disabled で防止。完了後は `navigate('drop')` |
| §2.2.8 Detecting error view path display | phase=`error` の error card（`data-testid="detecting-error"` + `role="alert"`）内の path 表示 | §1.6 準拠: `selectedVideoPath` を `splitPath()` で分解し primary `.errorFile` + secondary + title、`data-testid="detecting-error-path"`。null 時は `'(video)'` + secondary 非表示 |

**実行の詳細**: `cancelling → cancelled` は `[中断]` で `kill_tracked_processes` を invoke し、走行中の detect を reap してから確定する（#813）。旧 run の straggler event は `start_detect` が払い出す run id を全 `detect-progress` payload に echo し、listener が現在 run id 以外を無視する fence で遮断する。running 中の `× 閉じる` も同じ `kill_tracked_processes` 経路を共有する。

### §2.3 complete

**状態**: 専用 reducer なし。`metadataStore` と `selectedMatchIndex` の組合せで表現する便宜上の状態: `complete_empty`（metadata なし）/ `complete_idle`（操作待機）/ `complete_restoring`（RestoreButton in-flight）。

**画面の責務**: metadata の透明表示（誤判定にユーザーが気づける #805 非破壊化設計）。`matches.length` は `post_match: true` の match を含む（#891 で意図的仕様）。実効的な書き出し数は export header の件数 (§2.5.2) が担う。sample mode (`filePath === null`) では [元に戻す] は `hasBackup=false` で disabled、上部に `SampleModeBanner` を表示する。エラーは §1.5 inline + toast 併用（restore 失敗は RestoreButton 内 inline）。

**masked fallback 通知** (`data-testid="complete-masked-fallback-notice"`、`role="status"`): `detection_params.masked_fallback_used === true` のときだけ topBar の上に表示する。明示的に「マスク録画」を選んだ場合 (`detection_params.masked === true`) は自動切替ではないので、自動切替と読める文言を出さず `data-detection-path` (`masked-explicit` / `masked-auto`) で区別する。再検知の導線はどちらも GUI の [詳細設定] の検知経路を指す。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.3.1 statusDot | 常時 gold の飾り (`aria-hidden="true"`) | 表示のみ |
| §2.3.2 sourceBox | `metadata.source` の絶対 path を 2 段表示 | §1.6 準拠: `videoSource` (= `selectedVideoPath ?? metadata.source`) を `splitPath()` で分解し primary `.sourceName` + secondary `.pathSecondary` + title、`data-testid="complete-path"`。sample mode 等で `selectedVideoPath` 不在時は `metadata.source` にフォールバック |
| §2.3.3 stats | 試合数 / 所要 / 総尺。試合数は `metadata.matches.length`（post_match を含む）、総尺は `metadata.source_duration_display` | `matches.length === 0` は `0` 表示（listItem 空、previewPane 非表示） |
| §2.3.4 [元に戻す] (RestoreButton) | `idle` / `busy` (`restoring` 中、ラベル `…`) / `disabled`（`hasBackup=false` または `restoring` または sample mode） | confirm（`編集を含めすべて元に戻します。よろしいですか？`）→ OK で `metadata.original.json` → `metadata.json` の atomic copy と metadata 再読込（dirty=false / hasBackup 更新 / draft 検出）。失敗は inline `role="alert"`。disabled 理由の優先順位は `restoring` → `isSample` → `!hasBackup`（tooltip + inline hint） |
| §2.3.5 [境界を調整] button | selectedMatch ありで活性、`matches=[]` のとき disabled（理由「試合が選択されていません」） | click で selectedMatch を選択 + preview へ遷移。dirty 時は §1.3 の confirm を挟む（canonical 文言） |
| §2.3.6 [全試合書き出し] button | 常時活性（試合 0 件でも export 画面の空状態に任せる） | click で export へ遷移。dirty 時は §1.3 confirm（「未保存の変更があります。破棄して書き出しへ進みますか？」） |
| §2.3.7 [× 閉じる] button | 常時活性 | click で metadata / app state を全 reset し drop へ戻る。dirty 時は §1.3 confirm（「未保存の変更があります。破棄してファイル選択へ戻りますか？」）必須（silent loss 禁止） |
| §2.3.8 BrightnessTimeline | SVG の grid / threshold line / blackout bands / brightness line+fill / match blocks / time axis。match block click で `selectMatch(index)` | 選択中 block は opacity=1 + stroke、他は opacity=0.55。selectedIndex は listItem と双方向同期。`threshold` は `metadata.detection_params.blackout_threshold` に連動、samples は `metadata.brightness_samples.values` を優先し欠落時のみ合成波形 |
| §2.3.9 試合一覧 listItem | `<li>` (`data-testid="match-row-${index}"`)。MatchThumb / name / 開始→終了 + duration / typeBadge (FL / ?) を内包。`idle` / `active` (selectedMatchIndex 一致で `listItemActive` + `data-selected="true"`) / `postMatch` (`post_match: true` 時 dimmed + `data-post-match="true"` + badge「試合後」) | single click は選択のみ、double click で選択 + preview 遷移。double click は dirty 時に §1.3 confirm を挟む。name は `match.name ?? "MATCH_NNN"` の表示専用で metadata に書き戻さない。post_match も同じ name 表示 |
| §2.3.10 previewPane | selectedMatch の MatchThumb (large) + overlay + title / 開始 / 終了 / 長さ / 分類。`!selectedMatch` で非表示 | 表示のみ。preview 遷移は §2.3.5 / §2.3.9 経由 |
| §2.3.11 emptyNote | `metadata === null` 時のみ表示。`loadErrorState === null` は `'No metadata. Run detect first.'`、非 null は `role="alert"` で message + hint (`data-testid="complete-load-error"`) | 通常フローでは到達しない。restore reload 失敗等の保険 |
| §2.3.12 [⬦ ミニマップ切抜き] button | `metadata.matches.length > 0` で活性、0 件で disabled（理由「試合が検出されていません。先に動画を検出してください」） | click で minimap へ遷移（metadata は触らない）。dirty 時の silent loss は minimap 側の dirty guard (§2.6) が防ぐ |
| §2.3.13 [⬦ KO / ASSIST を検出] button | 試合 0 件で disabled（§2.3.12 と同じ理由） | click で indicators へ遷移。キャリブレーションが試合区間内フレームで必要なため試合 0 件では実行できない |
| §2.3.14 [⬦ クリップ切り抜き] button | 試合 0 件で disabled（§2.3.12 と同じ理由） | click で clips へ遷移。**`events[]` の有無では disabled にしない**（未検出 / OFF / 失敗の理由は遷移先 §2.8.0 が案内する） |

### §2.4 preview

**状態**: 専用 reducer なし。`preview_empty`（match 未解決）/ `preview_idle` / `preview_applying` / `preview_applyError` / `preview_restoring`。`preview_empty` は entry-time 特殊状態、`preview_restoreError` は RestoreButton 共通部品内の表示として扱う。

**編集の入力**: 編集中の対象境界（IN = start / OUT = end）を 1 つ選び、stepRow / keyboard / FrameStrip / TC 入力の操作対象を決める。境界エディタは IN / OUT の 2 ペインを持ち、inactive ペインの video / TC をクリックするとそのペインを active にしてから再生 / TC 編集へ進む 2 段経路を取る。

**dirty / sample mode**: §1.3 に従い `[◀ 一覧へ]` / `[書き出し]` は dirty 時に confirm → OK で編集破棄後に遷移する。confirm 判定の前に未 commit の debounce 分を即時 commit する（最新の編集を判定に反映するため）。sample mode (`filePath === null`) では編集 input と [適用] を disabled にし inline hint「サンプル動画では保存できません」+ 上部 `SampleModeBanner` を表示する。sample 状態で編集破棄した場合は fixture へ戻す。

**エラー表示**: `applyError` → inline `role="alert"` / RestoreButton の失敗 → 共通部品内 inline / video 登録失敗 → Pane 内 inline `role="alert"`。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.4.1 [◀ 一覧へ] back button | 常時活性。click で未 commit 分を flush → dirty なら confirm「未保存の変更があります。破棄して一覧へ戻りますか？」→ OK で編集破棄し complete へ遷移、cancel で preview 残留 | dirty=false なら confirm なしで遷移。cancel 時は編集が残る（dirty=true 維持） |
| §2.4.2 match name input | text input (`aria-label="match name"`)。sample mode で disabled + tooltip 理由 | 変更は debounce 200ms で反映し dirty を立てる。name は metadata.json に書き戻さず GUI 表示専用、placeholder は `match_NNN`、空文字許容。`post_match: true` の match では nameRow 右端に「試合後」badge (`data-testid="post-match-badge"`) を表示 |
| §2.4.3 type select | select (`aria-label="match type"`)、option は `fl_match` / `unknown` / `skip`。sample mode で disabled | 変更は即時反映（debounce しない）。`skip` は metadata.json に書き戻されない GUI ローカル情報 |
| §2.4.4 Pane button (IN / OUT) | 2 個の pane button (`aria-pressed`)、active なペインが操作対象。試合境界とクリップ範囲 (§2.4.18) で同じ部品を使う | inactive ペインの video / TC クリックは activate 後に操作へ進む 2 段経路 |
| §2.4.5 Pane.video | HTML5 `<video>` (`controls={false}`、axum 配信 URL)。`loading` / `error` (inline `role="alert"`) / `paused` / `playing` | click は再生 / 停止 toggle（inactive なら activate のみ）。再生中の time update で境界値を追従する。停止中のみ境界値 → video seek を同期する（`v.paused` guard なしだと再生中の sync loop でガタつく）。loading / error 時は video を render しない |
| §2.4.6 Pane.tcInput | text input (`aria-label="${label} timecode"`)、`H:MM:SS.FF` (FF は frame portion、`source_fps` 連動)。sample mode で disabled | 解析成功時のみ境界値を更新し debounce 200ms で反映。malformed input は何もしない（入力中表示を維持）。表示は常に正規化された TC（60/120/240 fps 対応） |
| §2.4.7 stepRow buttons (×6) | `-10s / -1s / -1F / +1F / +1s / +10s`、title に key hint、`aria-label="nudge <label>"`。sample mode で disabled | click / keyboard で active な境界を nudge。frame ボタンは frame-grid snap（IEEE 754 誤差を避け frame 番号ベース）、秒ボタンは累積。global keyboard は `←/→` / `Shift` / `Alt`、INPUT/TEXTAREA/SELECT focus 中は吸わない。Space で再生 / 停止 |
| §2.4.8 keyHint display | `<kbd>` によるキーボードヒント (`role="note"`、`aria-label="keyboard shortcuts"`)。試合境界エディタとクリップ範囲調整画面で共通 | 表示のみ |
| §2.4.9 FrameStrip | ±3s 範囲・12 frames @ 0.5s 間隔のサムネ列 + brightness overlay (SVG semi-transparent、`pointer-events: none`)。overlay は輝度波形 (gold) / 閾値線 (red dashed) / blackout band (cyan) | thumb click でその時刻へ境界更新（debounce 200ms）。sample mode は thumb click を no-op にし synthetic 波形。active な側の境界が commit されて変わったら移動量によらずサムネを再取得する（セル時刻と画像のずれを避けるため閾値を設けない）。取得失敗は空配列でエラー文言を出さない。brightness fetch 失敗時は strip 直下に inline 診断を表示 |
| §2.4.10 [適用] primary button | `idle` / `applying` (label `'適用中…'`) / `disabled`（優先順: `applying` → `isSample` → `!filePath` → `!boundaryValid` (`end <= start`)） | click で未 commit 分を flush してから apply する（二重 commit しない）。sample mode は disabled + tooltip + inline hint。境界不正は inline hint「終了 (OUT) は開始 (IN) より後にしてください」。apply 前に全 match の `end > start` を強制し違反時は apply_changes を invoke せず `validation.boundary_invalid` を set（Rust 側も同 guard を持つ多層防御）。conflict 時は ConflictModal を表示 |
| §2.4.11 dirty indicator | `● 未保存の変更` を `dirty=true` のみ表示 | debounce 反映後に点灯し apply 完了で消える |
| §2.4.12 applyError inline | `role="alert"`。apply 失敗時に表示し次の apply 試行で clear | dismiss UI なし、conflict は ConflictModal 経路でここには出ない |
| §2.4.13 [元に戻す] (RestoreButton) | §2.3.4 と共通の状態・disabled 理由 | preview では復元成功時に complete へ戻す（local 編集と新しい match の矛盾を避けるため）。restore はディスク上の metadata.json を上書きする |
| §2.4.14 [書き出し] secondary button | 常時活性。click で flush → dirty なら confirm「未保存の変更があります。破棄して書き出しへ進みますか？」→ OK で編集破棄し export へ遷移 | §2.4.1 と同形状。cancel で preview 残留 |
| §2.4.15 emptyNote | `match` が見つからないとき `'No match selected.'` | 通常フローでは到達しない（dev StateSwitcher / apply 後の index 変動時） |
| §2.4.16 header path display | `videoSource` があるとき header に 2 段 path 表示 (`data-testid="preview-path"`)、null で非表示 | §1.6 準拠: `splitPath()` で分解し primary `.headerFileName` + secondary `.pathSecondary` + container `title={videoSource}` |
| §2.4.17 pendingSeekSeconds の消費 (#1106 Phase 2) | IndicatorsScreen からのシーク引き渡し。画面が受け取った値を 1 回だけ再生位置へ適用して消費する（`null` で待機なし） | **IN / OUT の編集バッファには触らない**（境界も dirty も動かさない）。video 登録未解決の間は待機し、登録失敗時はシークせず消費だけする。クリップ範囲調整画面 (§2.4.18) が表示されている間は消費だけする（その画面が自前で IN をシークするため） |

#### §2.4.18 クリップ範囲の調整画面 (ClipRangeView、#1139 / #1156)

**画面状態の差し替え** (`data-testid="clip-range-view"`): `appStateStore.clipRange.matchIndex` が開いている試合と一致するとき、試合境界エディタの代わりに表示する。動画ペインと TC 入力は共通部品を流用する。**2 セクション構成**（`映像と操作対象 ⸱ VIEW` / `結果 ⸱ RESULT`）。端ごとに「ペイン + nudge」を 1 列にまとめ、右の余白 300px に結果ブロックを置く（幅 1200px 以下では結果が下段に回る）。

**入力と状態**:

- `clipRange.start` / `end` を初期値とし、編集中は画面内の値だけが動く（metadata は [保存] まで触らない）
- **nudge は端ごとの行見出し `IN (開始)` / `OUT (終了)` で束縛**され、行のボタンはその端だけを動かす（±10s / ±1s / ±0.1s）。`IN` は `OUT - 0.01` で止まり追い越さない
- **操作対象**（←→ が効く端）は `● 操作対象: IN (開始)` の行に文字で出て、ペインのクリック / TC 入力のフォーカスで切り替わる
- マウント直後の IN ペインは**クリップ IN**（TC と同時刻）にシークし、イベント発生時刻は `イベント発生 H:MM:SS.FF` の静的な行で示す（#1156 で「イベント開始へシーク」を置換）
- キーボードは `←` `→` = active な端を ±1s、`Shift` = ±10s、`Alt` = ±1 frame、`Space` = active ペインの再生 / 停止（境界エディタと同じ割当）
- **[自動範囲に戻す]** は local 値を `clipRange.baseline` へ戻す
- **[⬦ この範囲を保存]** は `metadataStore.setEventClipRange(position, {start, end})` + `apply()`。ハイライト単位 `clipRange.scopePositions` があるときは、その全 position の既存手動範囲を新しい範囲へまとめて付け替え、baseline 一致ならまとめて削除する
- **初期値**は手動範囲があれば保存済み範囲、上位 N 表示は行の書き出し区間（包絡）で開く（ae-eval4 N2 / ae-eval5 M2）
- **変更がないとき**（手動範囲がなく baseline と同じときを除く）は [保存] を無効化し、無編集保存で範囲が変わらないようにする。上位 N 表示では保存後に `clipRange.planned` も保存区間へ更新する
- [保存せず戻る] / [◀ クリップ一覧へ] は clips へ遷移する

**不変条件・例外**:

- 試合境界エディタとは**状態を共有しない**（部品だけ共有）。`clipRange` が null で直接来たときは「クリップ範囲が選択されていません」+ [◀ クリップ一覧へ]
- `position === null` は TC / nudge / 保存を無効 (`clip-range-unlinked`) だが**再生は許可**する（値を変える経路が無いため）
- sample mode (`filePath === null`) は read-only
- `events[position-1]` に `clip_start` があるときは結果行に `手動指定` タグ (`clip-range-manual`)。時刻表示は TC が `fmtPreciseTime`（`H:MM:SS.FF`、FF = フレーム番号）で結果行が `fmtClockTenths`（`HH:MM:SS.d`、0.1 秒精度）
- `clipRange.planned` があるときは「切り抜き対象の計画区間」を注記する (`clip-range-planned`)
- **結果ブロック (#1156)**: `クリップ N.N 秒 HH:MM:SS.d → HH:MM:SS.d` / `自動範囲 …`（`clipRange.baseline` があるときだけ）/ `差 長さ ±N.N 秒（開始 ±N.N 秒 / 終了 ±N.N 秒）` / `近接 N 件の共通範囲。手動で保存するとこのイベントは分離されます。`（`baseline.bundled > 1` のときだけ。上位 N 表示 `scope: 'highlight'` では「このハイライトのクリップを置き換えます（手動範囲は包絡です）。」に差し替え）。**`baseline` は保存後も保持**し、自動範囲と一致する値で保存したときは上書きを消す（結果行は `自動範囲のまま`）。手動範囲が自動範囲と同じ値でも [保存] は無効化せず、保存で上書きを削除できる
- **保存の意味**: `apply()` は metadata **全体**を書く（他の未保存編集も一緒に書かれる。入場時に `dirty` ならその旨を注記）。動画は生成しないので、ボタン近傍に「切り抜きは [クリップ一覧] の [切り抜く] から」を常時表示する
- **保存の成否**: `apply()` は失敗を catch して `applyErrorState` / `conflictErrorState` に入れ、**例外を投げずに resolve する**。成否は store の状態で判定し、失敗時は成功注記を出さず `clipRange` も更新しない（local 編集と dirty を残す）
- **試合区間クランプ (#1156)**: 編集値は対象試合の `[start_time, end_time]` へ clamp する（CLI も手動区間を試合区間へ clamp し、潰れたらクリップごと捨てるため、表示と出力を食い違わせない）
- **a11y**: focus 時は TC 入力内の矢印を横取りしない（`clip-range-active-edge` で操作対象を示す）。**新規の live region を追加しない**（画面内の `role="status"` は `clip-range-unlinked` の 1 つだけ）
- **path 表示**: `source` (= `selectedVideoPath ?? metadata.source`、§1.6 の `videoSource` と同じ) を `splitPath()` で分解し、header に §1.6 準拠の 2 段表示 + container `title={source}` を持つ（container の識別は親の `data-testid="clip-range-view"`）

### §2.5 export

**状態**: `idle | running | cancelling | completed | error`。

- `idle → running` (START_CLICKED) / `running → cancelling` (CANCEL_CLICKED) / `running → completed` (PROGRESS_COMPLETE) / `running → error` (EXPORT_ERROR) / `running → idle` (CANCEL_CONFIRMED、CANCEL_CLICKED を経ない中断の belt-and-suspenders)
- `cancelling → completed`（中断要求後に export が完了した race） / `cancelling → idle`（CANCEL_CONFIRMED または EXPORT_ERROR）
- `completed → idle` (RESTART) / `error → idle` (DISMISS_ERROR / RESTART)

**画面の責務と入出力**: export 自体は Tauri command `start_export`（単発 invoke → Python pool が N 並列 ffmpeg を spawn）+ `export-progress` イベントで駆動する。設定 (`outDir` / `namePattern` / `codec` / `excludedIndexes`) は session-local config 扱いで metadata に commit せず、confirm 不要。`running / cancelling` 中は [◀ プレビュー] を disabled にして物理的に navigate を防ぐ。書き出し開始時に最後の出力先を記録し、minimap 画面の出力先 default に引き継ぐ。sample mode では設定入力と [書き出し開始] を disabled にし `SampleModeBanner` を表示する。エラーは §1.5 inline 中心（global toast は未採用）。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.5.1 [◀ プレビュー] back button | `idle` / `disabled` (`running \|\| cancelling`) | click で clipRange をクリアして preview へ遷移（残っている clipRange で境界エディタが ClipRangeView に化けるのを防ぐ）。disabled 理由「書き出し中はプレビューに戻れません。先に [中断] してください」 |
| §2.5.2 header | caption「エクスポート」+ title「{N} 試合を書き出す」。N は永続 skip + ad-hoc exclude + `post_match: true` を除外した数 | `countedMatches.length === 0` は 0 表示。§1.6 準拠の 2 段 path 表示（`data-testid="export-path"`、null で非表示） |
| §2.5.3 出力先 input | `aria-label="output directory"`。`idle` / `disabled` (`running \|\| cancelling \|\| isSample`) | default は `dirname(videoSource)`（source 動画の親ディレクトリ。旧 `<parent>/output` は廃止 #680）。videoSource 欠損時は空文字列で必須選択。ドライブ直下は区切り文字を残した `E:\` / `E:/`（#1172）、Windows `\\?\` prefix は除去。出力先フォルダが無ければ CLI が `mkdir(parents=True, exist_ok=True)` で作成（作成不能なら exit 5 + 理由を errorMessage に表示）。手入力のドライブ相対 `E:` や相対パスは開始時に拒否し理由を表示する（`E:\videos` のような絶対パスか UNC のみ許可 #1193）。ラベル右に help トリガー (`testId="export-outdir-help"`、§1.7)、本文は `OUTPUT_DIR_HELP`（Minimap と共通） |
| §2.5.4 [参照…] dir picker button | `idle` / `disabled` (`running \|\| cancelling`) | directory dialog で選択し、string 戻り値なら outDir に反映（cancel 時は no-op）。disabled 理由「書き出し中は変更できません」/ sample「サンプル動画では保存できません」 |
| §2.5.5 命名規則 input + variables hint | text input (`aria-label="name pattern"`)、default `match_{idx:03}.mp4`。変数一覧 (`{idx}` / `{idx:03}` / `{start}` / `{type}` / `{date}`) とプレビュー警告 (`data-testid="name-pattern-warning"`、`role="status"`、`issues.length === 0` なら非表示)。ラベル右に help トリガー (`testId="export-name-pattern-help"`、§1.7) | `{start}` は `MM-SS` / `H-MM-SS`（`:` 不可のため `-` 置換）。未知トークンは literal のまま。**置換キーなし等で 2 つ以上の match が同一ファイルに解決する pattern は、CLI の `resolve_output_paths` が ffmpeg 起動前 (mkdir より前) に検出し 1 件も書き出さず exit 5**（#930 / #938）。GUI も同じ preflight を通り invoke reject → EXPORT_ERROR になる。前回 run の同名ファイルへの上書きは従来どおり拒否対象ではない（一時ファイル経由で `os.replace` され先に truncate されない）。プレビュー警告は CLI preflight を mirror し、脱出 / source 上書き / Windows 不正名 / 衝突を表示するが書き出しはブロックしない（最終 gate は CLI の exit 5）。help 本文は `NAME_PATTERN_HELP`（Minimap と共通、§1.7） |

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.5.6 コーデック selector | copy / h264 の 2 button (`aria-label="コーデック: ${label}"`、`aria-pressed`)。`running \|\| cancelling \|\| isSample` で disabled | h264 の sub label に auto-select 結果 (`NVENC ×N` / `QSV` / `AMF` / `libx264 (CPU)`) を表示（#761）。`metadata.system_info` 欠損 / command reject 時は libx264 silent fallback。default は `'copy'`。ラベル右に help トリガー (`testId="export-codec-help"`、§1.7)、本文は `CODEC_HELP`（Clips の形式と共通） |
| §2.5.7 errorMessage | `phase === 'error'` のみ表示 (`role="alert"`)。固定文言「すべての試合の書き出しが失敗しました」+ reject で保持した理由 (`message` と `InlineErrorHint`) | summary 経路では理由行を出さない。per-match の個別 error は §2.5.15 で表示する。`successCount > 0` なら completed に遷移し本 alert は出ない。理由は開始時に消え DISMISS_ERROR / RESTART でも消える |
| §2.5.8 progressBox | label / counts / overallPercent / progress bar / 経過 / 残り。`running \| completed \| cancelling` で表示 | overallPercent は per-match percent の平均（doneCount/total 方式は 1 ファイル目 encoding 中 0% 固定問題があり廃止）。残り時間は線形推定、progress=0 で `'—'`。完了時 / cancelling 中は残り null。label は「分割・書き出し中」「中断中…」「完了」 |
| §2.5.9 [⬦ 書き出し開始] primary button | `idle` (label `⬦ 書き出し開始`) / `running` (label `書き出し中…`、disabled) / `cancelling` (label `中断中…`、disabled) / `disabled` (`!videoSource`)。`!completed && !error` でのみ render | click で `start_export` を単発 invoke。ad-hoc exclude (`excludedIndexes`) は `--exclude` に渡し、永続 skip (`type_override === 'skip'`) と `post_match: true` は `--stdin` metadata 経由で Python 側 filter が除外する。sample「サンプル動画では保存できません」/ `!videoSource`「動画ファイルが選択されていません。drop 画面に戻って選択してください」。metadata 側は無変更 |
| §2.5.10 [中断] cancel button | `running` のみ render、click で `running → cancelling` + `kill_tracked_processes` invoke | tracked process tree（Rust CLI + ffmpeg）を即時 kill（Windows は Job Object、#523）。失敗は silent。完了が cancel を追い越した race は `cancelling → completed` (#837)。書き出し済み match は完了状態を保持。CLI が `partial` イベントで通知した一時ファイル（`.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）を即時削除（使用中などで残った場合の削除可と、次回書き出し時に 1 時間より古い残骸が自動掃除されることを `data-testid="export-cancel-note"` で案内） |
| §2.5.11 [✓ 完了 — フォルダを開く] + openFolderError | `completed` のみ render。click で専用 command `open_folder_in_explorer` を invoke。失敗時は inline alert「フォルダを開けませんでした: message」+ hint (`data-testid="open-folder-error-hint"`) | `shell.open` の scope 制約を避けるため専用 command を使う。完了後に画面遷移しない |
| §2.5.12 [設定変更して再書き出し] (completed) | `completed` のみ render。click で `completed → idle`（matchStates / openFolderError を clear） | `outDir` / `namePattern` / `codec` / `excludedIndexes` は保持され再設定して再実行できる。既存ファイルは ffmpeg `-y` で上書き（tooltip で明示） |
| §2.5.13 [設定変更して再試行] (error) | `error` のみ render。click で `error → idle` | §2.5.12 と同じ semantics |
| §2.5.14 listHeader + bulk actions | caption `{N} ファイル` + [全選択] / [全解除] (`aria-label` あり)。`running \|\| cancelling \|\| sample \|\| bulk 対象 0 件` で disabled | 永続 skip と `post_match: true` は bulk 対象外（個別 checkbox も disabled）。0 件時は理由 tooltip（「対象が 0 件のため全選択/全解除できません」）。実行中は「書き出し中は変更できません」 |
| §2.5.15 listItem (per-match row) | `<li>` (`data-testid="export-row-${index}"`)。checkbox (`aria-label="include match ${index}"`) / status mark / name / duration / per-match progress / per-match error / fallbackNotice (`data-testid="fallback-notice-${index}"`) | checkbox は `checked` / `unchecked` / `disabled`（永続 skip / post_match / running / cancelling）。mark は `pending(○) / running(●) / done(✓) / error(!) / skipped(—)`、post_match は常に `—` + dimmed + `data-post-match="true"` + badge「試合後」。duration は edited があれば再計算。error は全文表示し title にも同文。fallbackNotice は GPU encoder fail 後に libx264 retry した試合に `role="status"` で表示し（エラーではない info）、status を running に倒す。checkbox tooltip で永続 skip / post_match / 通常選択を区別 |
| §2.5.16 emptyNote | `metadata === null` のみ `'No metadata loaded.'` | dev StateSwitcher 経由のみ |
| §2.5.17 [⬦ ミニマップ切抜きへ] button | `completed` のみ render。`metadata.matches.length > 0` で活性、0 件で disabled | 書き出し完了後の導線。開始時に記録した出力先が minimap の入力 default になる |

### §2.6 minimap

**状態**: `idle | running | cancelling | completed | error`。`idle → running` / `running → cancelling` / `running → completed` / `running → error` / `running → idle`（CONFLICT_RESOLVED または CANCEL_CONFIRMED）/ `cancelling → completed` / `cancelling → idle` / `completed → idle` / `error → idle`。`running → idle` (`CONFLICT_RESOLVED`) は `start_minimap` の exit 6 由来 `state.mtime_conflict` で ConflictModal を開くと同時に `running` を解除する経路。`CANCEL_CONFIRMED` を経ない中断でも `summary.cancelled` で stuck しない。`cancelling → completed` は中断要求より先に subprocess が完走した場合。

**画面の責務**: header に §1.6 準拠の 2 段 path 表示 (`data-testid="minimap-path"`)。crop の terminal outcome（成功・失敗・中断・reject すべて）で metadata を disk から再読込する（Python は encode より先に `minimap_regions` を write-back するため reject 時も disk が進んでいる可能性がある）。region 数値入力 / outDir / namePattern / excluded は session-local config。

**dirty / silent loss**: crop の write-back 直後に再読込が走り preview の未適用編集が失われるため、`handleStartCrop` 冒頭で **dirty guard** を持つ。`dirty === true` なら subprocess を起動せず `detectNotice` (`role="status"`) に「未保存の変更があります。先にプレビューで適用/破棄してください。」を表示して return する。加えて `--expected-mtime` CAS guard により外部変更を検知し exit 6 → ConflictModal へ進む。

**sample mode**: `isSample` (`filePath === null && metadata !== null`) のとき [自動検出を試す] / [切抜き開始] / 出力先 input / 命名規則 input / bulk / list checkbox を disabled にする（理由共通 `サンプル動画では保存できません`、`SampleModeBanner` を常設）。

**実行中の非対称**: [◀ 一覧へ] / 数値入力 / drag-select overlay / frame match select は `running` / `cancelling` 中も操作可能（export のような実行中 lock を持たない。離脱しても subprocess は止まらない）。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.6.1 drag-select overlay | `<video data-testid="minimap-video">` に重ねた DOM overlay (`aria-hidden="true"`)。drag 中はラバーバンド描画 | drag で region を確定し `object-fit: contain` の letterbox を補正して source pixel に変換する。**キーボード代替は §2.6.2 の数値入力**。video 未解決時は overlay を render せず `loading video…`。フレーム寸法未ロード (`videoWidth === 0`) のドラッグは region を更新せず `detectNotice` に「動画の読み込みが終わってから範囲を指定してください」を表示する |
| §2.6.2 数値入力 (X / Y / W / H) | 4 つの number input (`aria-label` = region x / y / width / height)。常時編集可能（sample / running / cancelling でも disabled にしない） | 不正時は [切抜き開始] を disabled にし DisabledTooltip に理由。validation は CLI `_parse_region` と同一境界: 負値・非有限「座標は 0 以上で指定してください」、`w < 16`「幅 (W) は 16px 以上にしてください」、`h < 16`「高さ (H) は 16px 以上にしてください」、`x+w > frameW` / `y+h > frameH` はフレーム超過エラー。inline `role="alert"`。frame 未取得時は上限検査のみ先送り。ラベル行「領域 (X / Y / W / H)」の右に help トリガー (`testId="minimap-region-help"`、§1.7) を置き、本文は `IndicatorsScreen` と共通の `REGION_XYWH_HELP` を使う |
| §2.6.3 [自動検出を試す] / [中止] + detectNotice | 自動検出 button と `detecting` 中の [中止] + 「自動検出中…」。通知は `role="status"` の `detectNotice` | disabled 条件 `detecting \|\| isSample \|\| running \|\| cancelling`。提案の選択規則は **frame match select で選択中の match を最優先**し、無い場合のみ confidence 降順の先頭。`scattered: true` は値反映後に「警告: 試合中に領域が揺れています。手動で微調整してください。」。提案 0 件は「自動検出できませんでした。動画を見ながら手動で範囲を指定してください。」、reject は `message` / `hint` を捨てず「自動検出に失敗しました: message（参考: hint）」として同じ notice に出す（assertive な `role="alert"` にしない）。`detecting` は finally で必ず解除。dirty guard のメッセージと領域を共用 |
| §2.6.4 [⬦ 切抜き開始] ボタン | label は phase により `⬦ 切抜き開始` / `切り抜き中…` / `中断中…`。`!completed && !error` で render。無効時は **`disabled` 属性ではなく `aria-disabled="true"`** を使い、押下時に `detectNotice` へ「切り抜きを開始できません: startReason」を表示して return する（#1224） | `startDisabled = isSample \|\| detecting \|\| running \|\| cancelling \|\| !region \|\| regionError !== null \|\| countedMatches.length === 0`。理由は「サンプル動画では保存できません」「自動検出中です」「領域を指定してください」「領域エラー: …」「切り抜き対象が 0 件です」「切り抜き中です」「中断処理中です」。開始時に前回 notice を clear。dirty guard / exit 6 ConflictModal / overwrite（通常 `false` + mtime、ConflictModal の上書き再実行のみ `true` + mtime 省略。Rust は `false` かつ mtime 欠落を fail-closed reject）。起動時に post_match / skip / excluded の match は skipped で初期化 |
| §2.6.5 [中断] ボタン | `running` のみ render（`cancelling` では非 render で 2 度押し防止）。click で `running → cancelling` + `kill_tracked_processes` invoke | 完了が間に合えば `cancelling → completed`。CLI が `partial` イベントで通知した一時ファイル（`.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）を即時削除する。中断後は `data-testid="minimap-cancel-note"` で、使用中などで残った場合の削除可と次回書き出し時の 1 時間より古い残骸の自動掃除を案内する |
| §2.6.6 progressBox | label（`切り抜き中` / `中断中…` / `完了`）+ done / total + 失敗数 + 全体 % + progress bar + 経過 / 残り。`running \| completed \| cancelling` で表示 | `minimap-progress` event (`encoding` / `done` / `error` / `fallback`) で per-match state を更新し平均から全体 % を算出する。`post_match: true` 宛の stray event は drop し match ごとに 1 回だけ warn。残り時間は running かつ進捗 > 0 のときだけ算出し他は `—` |
| §2.6.7 emptyNote | **なし**。`metadata === null` でも画面は render され、一覧セクションだけ非表示になる | 通常フローでは到達しない。dev StateSwitcher 経由では [切抜き開始] が「切り抜き対象が 0 件です」で無効になるが案内は出ない |
| §2.6.8 frame match select | `<select aria-label="frame match">`。`eligible`（`post_match !== true` かつ `type_override !== 'skip'`）の match を `match NNN` で列挙、初期値は `eligible[0]` | 領域を確認したいフレームへ切り替える control であり切り抜き対象の選択ではない（対象選択は §2.6.16 checkbox）。選択で該当 match の中点へ seek する。空だと option 0 件（一致する option が無い value はブラウザが `''` に戻すため、選択肢 0 件時の value は空文字になる）。ラベル行「プレビューする試合」と help トリガー (`testId="minimap-match-help"`、§1.7) を置く |

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.6.9 出力先 input | text input (`aria-label="output directory"`)。`disabled={isSample \|\| running \|\| cancelling}` | default は `lastExportOutputDir ?? deriveDefaultOutDir(videoSource)`（export で書き出していればその出力先を引き継ぎ、未実行なら `videoSource` の親ディレクトリ。metadata.json のパス基準にしない #928）。ドライブ直下は `E:\` / `E:/`（#1172）。手入力のドライブ相対 / 相対パスは拒否（#1193）。ラベル右に help トリガー (`testId="minimap-outdir-help"`、§1.7)、本文は `OUTPUT_DIR_HELP`（Export と共通） |
| §2.6.10 [参照…] ボタン | button（ラベル `参照…`）。`disabled={running \|\| cancelling}`、理由「切り抜き中は出力先を変更できません」 | directory dialog の選択を `\\?\` prefix 除去して反映。cancel 時は no-op。**sample mode では input は disabled だが本ボタンは disabled にならない**（実装側の非対称だが、書き出しは §2.6.4 で塞がれる） |
| §2.6.11 命名規則 input | text input (`aria-label="name pattern"`) + 変数一覧 + プレビュー警告 (`data-testid="name-pattern-warning"`)。default `{idx:03}_{type}_{start}_minimap.mp4`。`disabled={isSample \|\| running \|\| cancelling}` | 実際のファイル名生成は CLI 側。GUI は CLI preflight を mirror した警告をプレビュー表示するが書き出しはブロックしない（最終 gate は CLI exit 5、export §2.5.5 と共通）。一覧の表示名は `formatMatchFilename` で展開する（#932）。ラベル右に help トリガー (`testId="minimap-name-pattern-help"`、§1.7)、本文は `NAME_PATTERN_HELP`（Export と共通） |
| §2.6.12 errorMessage | `phase === 'error'` のみ表示 (`role="alert"`)。固定文言「切り抜きが失敗しました」+ reject 理由 (`message` と hint) | summary 経路は per-match 側に出すため理由行を出さない。`state.mtime_conflict` は ConflictModal 経路で理由行を出さない。1 件でも成功すれば `completed` 扱いで部分失敗は progressHeader と per-match マークで表現する |
| §2.6.13 [✓ 完了 — フォルダを開く] + openFolderError | `completed` のみ button を render。失敗時は汎用 `styles.errorMessage` の inline alert | click で `open_folder_in_explorer` を invoke（呼び出し前に error を clear）。reject 時は message + hint を表示 |
| §2.6.14 [再切り抜き] / [再試行] ボタン | [再切り抜き] は `completed` のみ、[再試行] は `error` のみ render。どちらも `idle` へ戻す | region / outDir / namePattern / excluded は保持される。[再試行] は `openFolderError` を clear しない（`completed → error` の遷移が無く残留経路なし） |
| §2.6.15 listHeader + bulk actions | `切り抜き一覧 ⸱ N ファイル` + [全選択] / [全解除] (`aria-label` あり) | `bulkDisabled = isSample \|\| running \|\| cancelling \|\| eligibleCount === 0`。理由「サンプル動画では保存できません」「切り抜き中は変更できません」。skip / post_match は bulk 対象外。caption は countedMatches（skip / post_match / excluded を除く）の件数 |
| §2.6.16 listItem | `<li>` (`data-testid="minimap-row-${index}"`)。checkbox (`aria-label="include match ${index}"`) / mark / 表示名 / `試合後` badge / 長さ / 進捗バー / per-match error (`role="alert"`) / fallbackNotice (`data-testid="minimap-fallback-notice-${index}"`、`role="status"`) | mark は post_match `—` / done `✓` / running `●` / error `!` / skipped `—` / それ以外 `○`。checkbox は `isSample \|\| skip \|\| post_match \|\| running \|\| cancelling` で disabled。**GPU fallback notice**: `stage === 'fallback'` で「`<fallback_from>` 失敗、libx264 で再試行」を刻み status を running に倒す（NVENC 初期化失敗は 1 frame も encode せず落ちるため、pending のままだと矛盾表示になる）。per-match error は 120 文字で切り詰める |
| §2.6.17 ConflictModal (minimap-local) | `data-testid="conflict-modal"`、`role="dialog"` + `aria-modal="true"`。Escape で閉じる。選択肢は **2 つだけ**: [上書きして再実行]（mtime 省略で再実行）と [閉じる（既にリロード済み）] | 表示時点で再読込済みのためリロード専用ボタンは無い。閉じても phase は `idle` のままで通常経路 (`overwrite: false`) から再実行できる |
| §2.6.18 [◀ 一覧へ] ボタン | 常時 enabled、click で complete へ遷移 | `running` / `cancelling` 中も enabled（export のような実行中 disable を持たない）。離脱しても subprocess は kill されない（実装側のギャップ） |

### §2.7 indicators (#1106 Phase 2)

**状態**: `idle | running | complete | error`。画面ローカル reducer ではなく store の `IndicatorsStatus` を表示する。`idle → running`（[検出を開始]）/ `running → complete`（complete payload で resolve）/ `running → error`（非 0 exit で reject）/ `complete` / `error → running`（[再検出] / [再試行] / [この領域で再実行]）。`running` 中の再 start / reset は store が拒否する（`indicators.busy`、run を重ねると進捗 payload が混線するため）。

**入出力**: `indicatorsStore` の status / phase / processedSeconds / totalSeconds / etaSeconds / layout / events / error を表示し、`start` / `cancel` を呼ぶ。推定残り時間は `data-testid="indicators-eta"` に CLI の `eta_s` をそのまま表示する（GUI 側で再計算しない）。`eta_s` が来ない frame では行ごと非表示。

**結果のスコープ**: 結果は「どの metadata.json 向けか」でスコープする。run を起こした path と現在の `metadataStore.filePath` を比較し、**store にこのファイル向けの結果が無いときは metadata.json に永続化された `events[]` / `indicator_layout` を結果として表示する**（`detect --indicators` が書いた結果で毎回 [検出を開始] に戻さない）。

| 条件 | 表示 |
| --- | --- |
| 一致 | 通常の status をそのまま表示（store が優先） |
| 不一致 + `complete` / `error` + metadata に `events` あり | `complete` として **metadata の結果**を表示 |
| 不一致 + `complete` / `error` + metadata に `events` 無し | `idle` 扱いにし、結果とエラーを隠す（新しい run は開始できる） |
| 不一致 + `running` | §2.7.11 の「別の動画の検出が進行中」ブロックに切替 |

`events` が**空配列でも「走査済み」**として `complete` にする（判定は `Array.isArray(metadata.events)`、キー欠落のみ `idle`）。不一致時に結果を隠すのは、録画 A → B で A の行を押すと B の存在しない match index / 時刻へシークし得るため。

**mtime CAS / write-back 追従**: `start()` には `loadedMtimeMs` を `expectedMtime` として渡す（CLI が書込前に外部変更を検知すれば exit 6）。成功して `wrote_metadata === true` のときは `metadataStore.refreshFromDiskPreservingEdits()` を呼び mtime と disk 側フィールドを取り込む（これをやらないと次の再検出が自分の write を外部変更とみなして exit 6 で失敗する）。`refreshFromDiskPreservingEdits()` は**未適用の編集を捨てない**（disk に存在しない GUI-only フィールド `name` / `type_override` / `edited` は index 一致で引き継ぎ `dirty` も変えない）。走行中に別の録画が load された場合はそのファイルを refresh しない。

**dirty / sample mode / metadata 不在**: match 編集を行わないうえ write-back 後の refresh が編集バッファを保持するため、本画面の実行で in-memory 編集は失われない（§1.3 対象外）。`filePath === null` では [検出を開始] / [再検出] / [再試行] を disabled にし理由「サンプル動画では検出を実行できません」+ `SampleModeBanner`。`metadata === null` は「metadata.json が読み込まれていません。先に検出を実行してください。」の note + [◀ 一覧へ] のみ。

#### §2.7.0 画面を開く前提 / 開いた後の定常状態 (#1141)

画面は常に開ける。動作を決めるのは次の 3 点で、満たせないときは走査を開始せず理由を出す:

| # | 前提 | 満たさないとき |
| --- | --- | --- |
| 1 | `metadata.json` が読み込まれている | `indicators-metadata-missing` note + [◀ 一覧へ] のみ |
| 2 | 実ファイルモード (`filePath !== null`) | 結果は読めるが実行ボタンを disabled にし §1.4 の理由を出す |
| 3 | 同じファイル向けの走査が走っていない | 自ファイル向けは progress、別ファイル向けは §2.7.11 のブロック |

キャッシュ hit + 既存 metadata に妥当な `indicator_layout` / `events[]` があるときは CLI が走査を省略して再利用する。GUI 側に「再利用した」状態は持たず、開いた直後は `complete` になる。再走査は検知を `--no-cache` で回すか本画面の [再検出] を使う。検出時の ON / OFF は metadata の `indicator_status` に残り、開いた直後の状態はこの値と `events[]` の有無で決まる（値と writer 規則の正は [`docs/metadata-spec.md`](metadata-spec.md) §`indicator_status`）:

| `indicator_status` | `events[]` | 開いた直後 |
| --- | --- | --- |
| `detected` | 配列 (0 件を含む) | `complete`（0 件でも走査済みとして §2.7.4 / §2.7.5 を表示） |
| `skipped` | 無し | `idle` + `indicators-skipped-note`（詳細設定 OFF で検出した事実を出す） |
| `failed` | 無し | `idle` + `indicators-previous-failure`（`warnings[]` の `indicators_failed.context.error`） |
| キー欠落 | 無し | `idle`（旧 writer の metadata。未実行と OFF を区別できない） |
| 任意 | 配列あり | `complete` として metadata に永続化された結果を表示 |

`events[]` がある場合は `indicator_status` より優先する（status は events が無いときの理由付け）。開いた後の定常状態は `idle` では開始ボタン + [戻る]、`complete` では件数サマリ + イベント一覧 + [再検出] + イベント 1 件以上で [⬦ クリップを切り抜く]。走行状態は store が持ち、画面を開き直しても復元しない。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.7.1 [⬦ 検出を開始] / [再検出] / [再試行] | idle / 中断ノートは primary、complete / error は secondary。`filePath === null` で disabled（§1.4）。`running` 中は描画しない | click で `start({ metadataPath: filePath, expectedMtime: loadedMtimeMs })`。reject は画面側で握り潰さず store の error を表示する |
| §2.7.2 [中断] ボタン | `running` 中のみ描画。click で cancel | 中断は running の start の reject (`subprocess.cancelled`) で error に着地するが、ユーザー操作なので赤いエラーではなく §2.7.8 の中立表示に分岐する |
| §2.7.3 progressBox (phase + 進捗) | `running` 中のみ描画 (`data-testid="indicators-progress"`、`role="status"`)。phase は `calibrating`「探索領域を解決中」/ `scanning`「KO / ASSIST を走査中」/ null「準備中」 | processedSeconds null の間は時刻 `—`、totalSeconds null の間は 0%。時刻は `mm:ss / mm:ss` |
| §2.7.4 KO / ASSIST サマリ + provenance | `complete` 中のみ描画 (`data-testid="indicators-summary"` / `indicators-layout-source"`)。`KO n / ASSIST m` は既知の `signal_id` のみ数える | provenance は `layout.source` を「自動解決 (anchor)」/「手動指定 (--region)」に対応。`layout === null` は「不明」 |
| §2.7.5 イベント一覧 | `match_index` ごとのグループ (`indicators-group-<index>`、試合外は `indicators-group-outside`) + 行（試合に属する行は button、試合外は非 navigable）。`complete` かつ `events.length > 0` で描画、0 件は §2.7.10 の空メッセージ | 行 click / Enter / Space で `openPreviewFor(match_index)` → `setClipRange` + `setPendingSeekSeconds(event.timestamp)`（`openPreviewFor` が clipRange を落とすので後に設定する）。#1139 以降は試合境界ではなく**クリップ範囲モード**で開く。`position` は `metadata.events` の 1 始まり位置、`window` は計画区間（手動上書き → 無ければ前後マージン・束ね・試合区間クランプ込み、無ければ `eventClipWindow()`）、`baseline` は自動範囲。グループ順は match index 昇順 + 試合外末尾、行は timestamp 昇順。`match_index === null` は button にせず keyboard でも到達しない（tooltip で理由）。時刻は `hh:mm:ss`。**未知の `signal_id` は行ごと描画しない** |
| §2.7.6 領域フォーム | 数値入力 ×4 (`aria-label` は region x / y / width / height) + [この領域で再実行] (`data-testid="indicators-region-form"`)。`status === 'error'` かつ（探索領域解決失敗 or 直前 run が `--region` 付き）のときのみ描画 | 領域解決失敗は CLI exit 4 が `subprocess.exit_failed` に写像されるため CLI 文言「探索領域を解決できませんでした」との AND で判定する。client-side 検証: 4 フィールドすべて 0 以上の整数、W >= 20px / H >= 2px（CLI の下限）。違反は `role="alert"` で表示し start を呼ばない。`--recalibrate` とは排他。見出し「探索領域を手動で指定して再実行」の右に help トリガー (`testId="indicators-region-help"`、§1.7) を置き、本文は `REGION_XYWH_HELP`（Minimap と共通）＋戦意値ゲージの補足 |
| §2.7.7 errorMessage | `status === 'error'` かつ `error.code !== 'subprocess.cancelled'` で描画 (`data-testid="indicators-error"`、`role="alert"`)。1 行目「検出に失敗しました」、2 行目 `message`、3 行目 `InlineErrorHint` | hint が無ければ 2 行表示。`state.mtime_conflict` もこのボックスに出る |
| §2.7.8 中断ノート | `status === 'error'` かつ `error.code === 'subprocess.cancelled'` の中立領域 (`data-testid="indicators-cancelled"`、`role="status"`) + [検出を開始] / [戻る] | §2.7.7 とは排他 |
| §2.7.9 [再検出] / [◀ 一覧へ] / [戻る] | [再検出] は complete 用、[◀ 一覧へ] は常設、[戻る] は idle / 中断ノート内。常時 enabled（再検出は sample mode で disabled） | complete が行き止まりにならないよう再実行入口を置く。[◀ 一覧へ] は `running` 中も enabled で、離脱しても subprocess は止まらない（§2.6.18 と同じギャップ） |
| §2.7.10 header | `[◀ 一覧へ]` + path 表示 (`indicators-path`) + caption「KO / ASSIST 検出」+ title + purpose | §1.6 準拠。`videoSource` 不在時は path 表示のみ非表示。カスタム title bar なし |
| §2.7.11 「別の動画の検出が進行中」ノート | `status === 'running'` かつ走行中の metadataPath !== 現在の filePath のとき、note (`indicators-other-file-running`) + [中断] | 進捗は出さない。store は run の重なりを拒否するため待つか中止するしかないことを明示するため [中断] を必ず出す |

### §2.8 clips (#1131 Phase B2)

**状態**: `idle | running | complete | error`。store の `ClipsStatus` を表示する（§2.7 と同じ設計）。`idle → running`（行の [切り抜く] または一括の [上位 N 件を切り抜く]）/ `running → complete`（summary で resolve。`failure > 0` でも resolve し結果ボックスで件数を見せる）/ `running → error`（非 0 exit で reject）/ `complete` / `error → running`（別の行の [切り抜く] / [上書きして切り抜く]）。`running` 中の再 start / reset は store が拒否する（`clips.busy`）。

**候補の正は `metadata.events`**（`indicatorsStore.events` ではなく metadata.json を SSoT にして再起動後も候補が残る）。未知の `signal_id` と `match_index === null`（試合区間へクランプできない）を落とし、`position` は元の `events[]` の 1 始まり位置を保つ。

**実行の単位**: 通常表示の行は `eventIndexes: [position]` を渡し、CLI は索引を含むクリップ全体（束ねられた仲間を含む）を書き出し、クリップ番号は計画時のまま（振り直さない = 別のイベントが同じ `{idx}` を指して既存ファイルを潰さない）。上位 N 表示の行は `rank: true` + `top: N` + `eventIndexes: [position]` で同じ N の一括計画から該当ハイライト単位のクリップを rank 番号のまま 1 本切る。一括は `--rank --top N` でまとめて書き出す。

**session-local config**: 前後秒数・束ね幅・並び順・上位 N の入力値は match 編集ではない一時設定なので metadata に commit しない（§3.4 と同じ扱い）。ただし前後秒数と束ね幅は preview へ遷移して戻る間も保持し（`appStateStore` に置く）、並び順と上位 N も preview 往復で保持する（local state にすると戻ったとき既定値へ戻り、クリップ範囲エディタの「自動範囲」と実際に切り抜く区間が食い違う / 上位 N 表示の行から通常の `--event-index` に戻る）。形式 (codec)・解像度・fps 上限・ダイジェスト並び順・個別クリップ保持は同画面に留まる設定なので local state のままでよい。

**dirty / sample mode / mtime**: [⬦ 切り抜く] は `filePath === null`（§1.4）または `dirty === true` で disabled（CLI は disk の metadata.json を読むため、未適用編集があると in-memory の `events[]` と位置がずれて別のイベントを切り抜き得る）。dirty が false でも `events[]` が外部プロセスに書き換えられている可能性があるため、[⬦ 切り抜く] は spawn 前に disk の mtime を照合し、`loadedMtimeMs` と一致しなければ実行せず候補を読み直して注意書き (`data-testid="clips-stale-note"`) を出す。mtime を取れないときも fail-closed で実行しない。さらに `start_clips` は `expectedMtime` を**常に**渡し、CLI が読み取り前後の mtime 一致を検証する（不一致は exit 6 → `state.mtime_conflict`）。

**表示する範囲 = 実際に書かれる範囲**: 行の「範囲」とプレビューの `clipRange` は、通常表示では `planClipWindowsDetailed()`（`events[].clip_start` / `clip_end` が両方あればその区間を優先し束ね対象外にする #1139）、上位 N 表示では `planRankedHighlightClips()`（CLI `plan_highlight_clips` + `rank_clips` の鏡）を `top` 付きで使う。CLI (`crates/allaganeye-core/src/export/clips.rs` の `plan_clips`) の近接束ね（束ね幅 `max(gap, pre + post)`、既定 20 秒。`--gap` は不足分を足す値）+ 試合区間クランプを鏡にしている。手動範囲はそのハイライトのクリップを**包絡**（最初の開始〜最後の終了）に置き換え、包絡外のイベントは書かず行に件数と時刻を注記する。重なりの分割は**選んだ N 本の中だけ**で、守る区間（イベント区間 / 手動範囲）の順に並べ、他のクリップに丸ごと包含されるクリップを除いた隣り合う組を対象に、双方の守る区間を保てる境界で、分割前後の和集合が変わらないときだけ分ける（和集合が減る厳密な包含・守る区間の重なり・隣り合わない組は重なったまま残す。端が揃う包含・同一区間は分ける。0 幅の守る区間は境界を 1 センチ秒ずらすか分けない）。**通常表示・上位 N 表示とも CLI と同じ 0.01 秒丸め**（Python の `round(..., 2)` 相当の偶数丸め）を両端に適用し、**丸めた後**の両端で 0 幅 (`end <= start`) を判定する。束ね / クランプ規則を CLI 側で変えたら GUI 側も同時に直す。

#### §2.8.0 画面を開く前提 / 開いた後の定常状態 (#1141)

画面は常に開ける。候補一覧の表示と切り抜き実行を決めるのは次の 4 点:

| # | 前提 | 満たさないとき |
| --- | --- | --- |
| 1 | `metadata.json` が読み込まれている | `clips-metadata-missing` note + [◀ 一覧へ] のみ |
| 2 | 切り抜き候補が 1 件以上 (`events[]` のうち `match_index` が非 null かつ既知の `signal_id`) | 候補 0 件の空状態（下の理由表）。画面は開ける |
| 3 | 実行は `filePath !== null` かつ `dirty === false` | 一覧は読めるが [⬦ 切り抜く] を disabled にし §2.8.2 の理由を出す |
| 4 | 同じファイル向けの切り抜きが走っていない | 自ファイル向けは progress、別ファイル向けは `idle` 扱い + 実行不可ノート + [中断] |

候補の正は検知キャッシュではなく metadata.json の `events[]`（キャッシュ hit + 再利用 run では既に `events[]` が書かれているので開いた直後から候補が並ぶ）。KO / ASSIST を OFF にした検出では `events[]` が無く `indicator_status` が `skipped` になる。**候補 0 件の理由** (`data-testid="clips-empty"` の `data-reason`) は「イベントが無い」を 1 文言に潰さず、次の 5 分岐で出す:

| 条件 | `data-reason` | 文言 / 導線 |
| --- | --- | --- |
| `indicator_status === "failed"` かつ `events` 無し | `indicator-failed` | 「KO / ASSIST の検出に失敗しました（試合の分割は完了しています）」+ `warnings[]` の `context.error` + [⬦ KO / ASSIST を検出] |
| `indicator_status === "skipped"` かつ `events` 無し | `indicator-skipped` | 「詳細設定で KO / ASSIST 検出を OFF のまま検出したため…」+ [⬦ KO / ASSIST を検出] |
| `events` キー欠落 (`indicator_status` も無し) | `not-scanned` | 「まだ検出していません（詳細設定で OFF のまま検出した場合もここに出ます）」+ [⬦ KO / ASSIST を検出] |
| `events: []` | `no-events` | 「検出されませんでした（0 件）」+ [⬦ KO / ASSIST を再検出] |
| `events` はあるが使える候補 0 | `no-usable-events` | 「切り抜ける KO / ASSIST がありません（試合区間の外 / 未対応の種類）」+ [⬦ KO / ASSIST の一覧を見る] |

導線はどの分岐も `navigate('indicators')`。sample mode ではボタンを出さない。`events[]` 内の試合外件数は別途 §2.8.2 のノートで出す（理由表 5 行目と重なるときは両方出す）。開いた後の定常状態は `idle`（前後秒数 10 / 10・束ね 0・形式 `copy` のフォーム、候補の試合別一覧）。前回の run 結果は同じファイル向けのときだけ `complete` として残る。

| 部品 | 利用者に見える状態・操作 | 不変条件・例外 |
| --- | --- | --- |
| §2.8.1 前後秒数 / 束ね / 形式 / 解像度 / fps 上限のフォーム | 数値入力 ×2（`aria-label` = 前 (秒) / 後 (秒)）+ `highlights[]` が無いときだけ 束ね (秒) + セレクト (`aria-label="形式"` / `data-testid="clips-codec"`、`無劣化 (copy)` / `再エンコード (h264)`) + セレクト (`data-testid="clips-resolution"`、4 択: `元のまま` / `1080p（最大 1920×1080）` / `720p（最大 1280×720）` / `縦長 9:16（1080×1920・上下ぼかし）`) + セレクト (`data-testid="clips-fps"`、3 択: `元のまま` / `上限 60fps` / `上限 30fps`)。初期値は既定 10 / 10 / 0 秒、`copy`、`original`、`original`。前後秒数・束ね・形式は常時 enabled、解像度と fps 上限は `codec === 'h264'` のときだけ enabled（無効化中は表示値 `original`、内部 state は切替後も保持し、`copy` または `original` のときは `StartClipsRequest` と `LastAction.params` から省略する） | 受理値は `^\d+(\.\d+)?$`（0 以上の整数 / 小数）。負値・空・指数表記は GUI が先に弾き §2.8.4 の `role="alert"` に出す。**不正な入力中は直前の有効値を維持する**（baseline 計算に使うため）。妥当なら clip 範囲に即時反映する。`metadataStore` には書かない。各ラベル右に help トリガー (`testId="clips-pre-help"` / `clips-post-help` / `clips-gap-help`（`highlights[]` 無し時のみ） / `clips-codec-help` / `clips-resolution-help` / `clips-fps-help`、§1.7) を置く。`束ね (秒)` の native `title` は使わない。形式の help 本文は `CODEC_HELP`（Export と共通）。選択中の解像度・fps 上限は個別切り抜き・上位 N 件・ダイジェスト結合の 3 操作すべてに適用する |
| §2.8.1 copy / 縦長 9:16 注記 (#1131 / #1228) | `codec === 'copy'` のときフォーム下に `data-testid="clips-copy-note"` を出す（キーフレーム単位で前後することと、ダイジェスト結合境界で最大約 2 秒ずれる可能性を案内）。`codec === 'h264' && resolution === '1080x1920'` のとき `data-testid="clips-vertical-note"` を出す（縦長 9:16 上下ぼかし背景レターボックスの案内） | copy が既定のため `clips-copy-note` は既定表示 |
| §2.8.1b スコア順 / 上位 N 件 (#135 / #1230) | 並び順 select (`data-testid="clips-sort"`) + 上位 N 入力 (`data-testid="clips-top"`)。`metadata.highlights[]` が 1 件以上あるときだけ描画（未定義 / 空配列は `clips-no-scores` を出して非表示）。初期値は並び順 = スコア順、上位 N = 空（全ハイライト表示） | 入力は常時 enabled。`metadata.highlights[]` がある場合は上位 N の有無に関わらず `planRankedHighlightClips(..., topCount)` で **1 行 = 1 ハイライト単位クリップ**に統一する（一括と行切り抜きの重複を防ぐ、#1230 A1 / N18）。`[⬦ 上位 N 件を切り抜く]` は `topCount === null`（空 / 不正 / ハイライト数超過）で disabled。並び順はグループ内を「スコア降順 → rank 昇順（ファイル番号順）→ 時刻順」/「時刻順」に切替（`differential-02`）。不正値は `clips-top-error`（10 進整数のみ、`1e1` / `0x3` / ハイライト数超過は不可）。スコアは CLI と同じハイライトのスコアを使い、GUI にも CLI `sanitize_highlights` の鏡がある。試合区間と交わらない手動範囲は無効として自動範囲に戻し、行に注記（`clips-manual-outside-<position>`、N17）を出す。表示対象 0 件になったら `clips-top-empty` を出す。ハイライト表示の行の [⬦ 切り抜く] は常に `--rank`（N 指定時は `--top N` も付与）+ `--event-index` を呼び、一括と同じ番号で 1 本だけ書き出す。並び順と上位 N 件のラベル右に help トリガー (`testId="clips-sort-help"` / `clips-top-help`、§1.7) を置く |
| §2.8.1c ダイジェスト結合 (#1228) | `candidates.length > 0` のとき、`{hasHighlights && ...}` の外側に `data-testid="clips-digest-row"` を配置する。`hasHighlights` 時のみ `ダイジェスト並び順` select (`data-testid="clips-digest-order"`、`発生順` / `スコア順`、既定 `発生順`、help トリガー `clips-digest-order-help`) を表示する。`[⬦ ダイジェスト 1 本にまとめる]` button (`data-testid="clips-cut-digest"`) と `個別クリップも残す` checkbox (`data-testid="clips-keep-clips"`、既定オフ) を常時表示する | `runDisabled \|\| runningHere \|\| topError !== null \|\| visibleCandidates.length === 0` のとき button を disabled にする。`hasHighlights === true` のときは `topCount === null` や `digestOrder === 'chronological'` でも必ず `rank: true` を送る（`#1230` A1 準拠）。`hasHighlights === false` のときは `rank` / `top` を送らず `digestOrder: 'chronological'` で結合する |
| §2.8.2 実行不可ノート / 試合外ノート | `data-testid="clips-run-disabled"` (`role="status"`) / 試合外件数 (`clips-outside-note`)。実行不可ノートは `filePath === null` / `dirty` / 別ファイル走行中 / 前後秒数不正のいずれか。試合外は 1 件以上で表示。別ファイル走行中は [中断] (`clips-other-file-cancel`) も出す | 理由文は優先順で 1 つだけ出す（sample mode → dirty → 別ファイル走行中 → 前後秒数 / 束ねの不正）。DisabledTooltip ではなく inline ノートにしたのは行ごとに [切り抜く] が複数あり tooltip が重複するため。別ファイル走行中は `displayedStatus` を `idle` にし前の run の進捗 / 結果は表示しない（§2.7.11 と同じスコープ則） |
| §2.8.3 候補行 ([この範囲を確認] / [⬦ 切り抜く]) | `match_index` ごとのグループ (`clips-group-<index>`) + `<li data-testid="clips-candidate-<position>">`。badge (KO / ASSIST) + イベント時刻範囲 (`hh:mm:ss - hh:mm:ss`) + L6 スコア / 順位バッジ (`clips-score-<position>`、ハイライト表示は書き出し順のファイル番号) + 切り抜き範囲 (`範囲 hh:mm:ss - hh:mm:ss ・ N 秒`) + [この範囲を確認] + [⬦ 切り抜く] | 走行中は [切り抜く] と [上位 N 件を切り抜く] を disabled にする。区間が返らない行（クランプで 0 幅）は範囲を `範囲外` とし両ボタン disabled。有効な手動範囲を持つ行は `手動` バッジ、試合外で自動範囲へ戻った手動範囲を持つ行は `clips-manual-outside-<position>` 注記（N17）を出す。`highlights[]` が無い通常表示では同じクリップを共有する 2 行目以降の [切り抜く] を disabled にし「同じクリップに含まれます（先頭の行で切り抜けます）」を出す。[この範囲を確認] は `openPreviewFor(match_index)` → 表示と同じ計画区間 + 自動範囲 baseline を clipRange に設定 → `setPendingSeekSeconds(range.start)`。ハイライト表示から開くときは書き出し区間（包絡 = `planned`）で開き `scope: 'highlight'` / `scopePositions` と計画区間を参考表示する。`ClipRangeView` の保存時は代表 `position` 1 件だけに手動範囲を保存し、同じハイライトの他イベントの既存手動範囲は削除する（#1230 A1 / N18 / `gui-flows-05`）。`baseline === null` かつ手動範囲がある場合は `[手動範囲を削除]`（`clip-range-clear-override`、`differential-04`）を表示し、クリップ長が 0.5 秒未満の場合は短いクリップ注記（`clip-range-short-warning`、`gui-flows-06`）を出す。[⬦ 切り抜く] は `cutOne(position, rank=ハイライト表示か, top=上位 N)` |
| §2.8.4 前後秒数 / 束ねの検証エラー | `role="alert"` (`clips-margins-error`)。`validateMargins()` / `validateGap()` が非 null のときのみ表示し入力変更で null に戻す | [この範囲を確認] のクリックで検証し不正なら遷移せずここに出す（[切り抜く] は同じ条件で disabled） |
| §2.8.5 progressBox / 結果ボックス | `running` は `role="status"` progress (`clips-progress`) + [中断]、`complete` は件数 (`clips-result`) + 絶対パス一覧 + 保存先 (`clips-output-dir`、`\` 区切り) + [フォルダを開く] (`clips-open-folder`、失敗時 `clips-open-folder-error`)。失敗一覧 (`clips-failures-block` / `clips-failures`) は `complete` / `error` 時 | 結果ボックスは `running` / `complete` のみ、`complete` の結果は同じファイル向けのときだけ出す。保存先表示は 1 本以上書き出したときだけ。`clips-progress` event の wire は export と同じ（`stage` は encoding / concat / done / error / fallback）。`match_index` は**クリップ番号**（`0` または `stage === 'concat'` はダイジェスト Stage 2 として「ダイジェスト結合中」/ `digest` と表示）。失敗一覧は `match_index === 0` を `ダイジェスト: message`、対応する行ラベルがあるクリップを `クリップ #N（KO 00:08:13）: message` 形式で表示し、`hint` がある場合は `InlineErrorHint` で併記する（#1230 AC-3）。`ExportScreen` / `MinimapScreen` の行エラーも同様に `hint` を併記する。[フォルダを開く] は 259 UTF-16 単位超を `io.path_too_long` で拒否し、開けない場合は inline alert「フォルダを開けませんでした: message（hint）」 |
| §2.8.6 errorMessage / 上書き再実行 / 中断ノート | `role="alert"` (`clips-error`、message + hint) + 条件付き [上書きして切り抜く] (`clips-overwrite-retry`)。中断は `role="status"` 中立ノート (`clips-cancelled`) | 上書き再実行は Rust の `io.already_exists` または CLI 文言 `clip output(s) already exist` のとき**だけ**出す。直前のアクション（通常 1 件は position、ハイライト表示の行は rank + top + position、一括は top、ダイジェストは rank + top + digestOrder + keepClips。いずれも選択時の解像度・fps 上限を保持）を `overwrite: true` で再送する。中断ノート（`ExportScreen` / `MinimapScreen` / `ClipsScreen` 共通。`ClipsScreen` は一時 concat リスト `.allaganeye-part.*.part.txt` も併記）は、進行中の一時ファイル（`.allaganeye-part.*.part.mp4`）が中断時に自動で削除されること、使用中などで残った場合のみ削除してよいこと、および次回書き出しで 1 時間より古い残骸も自動掃除されることを伝える（#1230 AC-1） |
| §2.8.7 [◀ 一覧へ] / [⬦ KO / ASSIST を検出] / header | 常設 back、候補 0 件時の導線、path 表示 (`clips-path`) + caption `CLIPS` + title + purpose。常時 enabled | back は complete へ、[KO / ASSIST を検出] は indicators へ遷移。sample mode では後者を出さない。§1.6 準拠の path 表示。`metadata === null` は `clips-metadata-missing` note + [◀ 一覧へ] のみ |

## 3. 既存 doc との分担 + クロスリファレンス

### 3.1 doc 分担

| doc | スコープ |
| --- | --- |
| [ui-architecture.md](ui-architecture.md) | screen / phase 2 層 state machine、screen 間遷移、コンポーネント階層、CSS Modules 慣例、性能目標 |
| [design/README.md](design/README.md) | デザインシステム (色 / タイポ)、画面レイアウト原本、各画面の機能仕様 |
| [metadata-spec.md](metadata-spec.md) | metadata.json スキーマ・読み書き契約 (CLI / GUI 共通)・排他管理 (#514)・draft auto-save (#517) |
| **本 doc** | **各画面 UI 部品ごとの入出力 → 利用者に見える状態遷移 → 例外 + 共通原則** |

責務の境界: 画面間遷移の正は ui-architecture.md（本 doc は「→ complete へ遷移」程度の参照のみ）。ピクセル / 色 / タイポの正は design/README.md（本 doc は token 参照で書く）。metadata.json の field 仕様の正は metadata-spec.md（本 doc は field 名のみで参照する）。

### 3.2 状態名と mermaid 対応表

8 画面の状態名は [ui-architecture.md](ui-architecture.md) の各画面 mermaid の状態と対応する（本 doc は接頭辞 `drop_` / `detecting_` / `export_` / `minimap_` / `indicators_` / `clips_` を省略する）。差異は意図的な分担であり矛盾ではない:

- **drop**: `idle / selecting / probing / selected / probeError`（mermaid は `drop_` 接頭辞付き、差異なし）
- **detecting**: `running / cancelling / cancelled / completed / error`（mermaid は `detecting_` 接頭辞付き、差異なし）
- **complete**: 専用 reducer なし。`complete_empty / complete_idle / complete_restoring`（mermaid は `complete_idle / complete_restoring / complete_restoreError`）。`complete_empty` は本 doc のみ（entry-time 特殊状態、§2.3.11）/ `complete_restoreError` は mermaid のみ（RestoreButton 共通部品内、§2.3.4）
- **preview**: 専用 reducer なし。`preview_empty / preview_idle / preview_applying / preview_applyError / preview_restoring`（mermaid は `preview_restoreError` を含む）。`preview_empty` は本 doc のみ（§2.4.15）/ `preview_restoreError` は mermaid のみ（§2.4.13）
- **export**: `idle / running / cancelling / completed / error`（mermaid は `export_` 接頭辞付き）。mermaid の `export_cancelling → export_idle: ffmpeg 停止` / `export_cancelling → export_completed: PROGRESS_COMPLETE` (#837) と内部遷移は同形状
- **minimap**: `idle / running / cancelling / completed / error`（mermaid は `minimap_` 接頭辞付き）。CONFLICT_RESOLVED は running→idle 特殊経路
- **indicators / clips**: `idle / running / complete / error`（mermaid は接頭辞付き）。reducer を持たず store の status を使う点が他 6 画面との違い

### 3.3 「entry-time 特殊状態」「sub-component エラー」の扱い

- **`*_empty` (entry-time 特殊状態)**: `metadata === null` (§2.3.11) や `match` 解決失敗 (§2.4.15) を entry-time の特殊 idle として独立状態化する。mermaid では entry エッジを暗黙化（通常フローで到達しないため）
- **`*_restoreError` (sub-component エラー)**: RestoreButton ([components/RestoreButton.tsx](../gui/src/components/RestoreButton.tsx)) は失敗を inline `role="alert"` で表示する共通部品。本 doc は RestoreButton 自身の状態 (`idle` / `busy` / `disabled`) として扱い、画面ヘッダの状態列挙からは除外する

両方とも意図的な分担で、**画面間遷移の正準は ui-architecture.md mermaid**。本 doc の §2.x ヘッダは「画面実装が明示的に持つ状態 + 表示が条件分岐する状態」を列挙する。

### 3.4 §1 共通原則の例外規定

**§1.1 例外 (export 画面の session-local config)**: export の出力先 / 命名規則 / コーデック / ad-hoc exclude は match 編集ではない一時的な書き出し設定であり metadata に commit しない（§2.5）。minimap の region 数値 / 出力先 / 命名規則 / exclude、clips の形式 / 解像度 / fps 上限 / ダイジェスト並び順 / 個別クリップ保持も同様に session-local とする（clips の前後秒数 / 束ね / 並び順 / 上位 N は preview 往復で保持するため store 側に置く、§2.8）。§1.1 の「変更は commit 経路に乗せる」規律は **match 編集 (start/end/name/type) 限定** と読む。

## 4. CLI オプションと GUI 到達性の対応表 (#1138)

GUI が公開している設定と、意図的に非公開にしている設定（理由付き）を 1 表にまとめる。CLI の全 9 コマンド（サブコマンド 8 + root）を対象にする。

「GUI の到達性」列の値は次の 6 種である:

- **公開**: GUI の control から値を指定して CLI に渡せる
- **非公開: 自動**: control を置かない。ツールが入力（動画長・probe 結果・encoder slot 等）から値を決める
- **非公開: frozen**: 機能自体を凍結中で control を置かない
- **非公開: CLI 専用**: GUI に置く想定が無い（開発者向け・パイプライン・互換維持用）
- **非公開: 未対応**: GUI 側の実装がまだ無い
- **GUI 内部**: GUI が常時付けるフラグ。利用者は設定しない

正は `crates/allaganeye-cli/src/cli.rs` のオプション定義と `docs/cli-spec.md` である。GUI 側は `gui/src-tauri/src/cli_runner/` 配下の argv 構築（`detect_command_args` / `build_export_argv` / `build_minimap_argv` / `build_indicators_argv` / `build_clips_argv`）と各画面の invoke payload を見る。CLI オプションを追加・変更・削除する PR は本表を同じ PR で更新する（`docs/l2-workflow.md` §「Self-Test Report 規約」のチェック項目）。

### 4.1 detect

| CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- |
| `VIDEO_PATH` | 公開 | drop 画面のファイル選択 |
| `-o / --output-dir` | 公開 | 出力先の選択 |
| `--blackout-threshold` | 公開 | [詳細設定] のしきい値スライダー |
| `--workers` | 公開 | [詳細設定] のワーカー数（0 = 自動） |
| `--gpu` / `--no-gpu` | 公開 | [詳細設定] の GPU モード 3 択（自動 / GPU / CPU） |
| `--masked` / `--vtuber` | 公開 | [詳細設定] の検知経路 3 択（#1136）。2 つは相互排他 |
| `--indicators / --no-indicators` | 公開 | [詳細設定] の「KO / ASSIST も検出する」（既定 ON） |
| `--min-blackout-duration` | 公開 | [詳細設定] の最小暗転時間 (秒)（既定 3.0、#1255）。実効上限は 1.5 秒（tuning-guide「試合の途中で分断されてしまう」節を参照） |
| `--min-match-duration` | 公開 | [詳細設定] の最小試合時間 (秒)（既定 300.0、#1256）。tuning-guide「短い試合が出力されない」の対処 |
| `--no-cache` | 非公開: 未対応 | 検知キャッシュは入力とパラメータの hash で無効化されるため、既定のままでよい |
| `--gpu-vendor` | 非公開: 自動 | probe 結果から NVIDIA > AMD > Intel の順で選ぶ |
| `--sample-interval` | 非公開: 自動 | 動画長で自動調整する（1h 超→2.0s / 2h 超→3.0s） |
| `--keep-trailing` | 非公開: 未対応 | 既定は `post_match: true` で metadata に保持し MP4 から除外する（#805） |
| `-v / --verbose` | 非公開: CLI 専用 | GUI は `--progress-format json` で進捗を得る |
| `-q / --quiet` | 非公開: CLI 専用 | 同上 |
| `--progress-format` | GUI 内部 | GUI は常に `json` を付ける |
| `--live-samples` | 非公開: CLI 専用 | L5 OBS プラグインが Pass 1 ライブ輝度サンプルを渡す隠しオプション（#1107、`--list-options` 非表示） |

### 4.2 split / debug-brightness / encoder-slots

| コマンド | CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- | --- |
| `split` | 全 19 オプション（`--from-metadata` / `--dry-run` / `--keep-trailing` 等）+ 位置引数 `VIDEO_PATH` | 非公開: CLI 専用 | GUI は `detect` → `export` の 2 コマンドで同じ処理を行う。分割だけを再実行する用途は CLI で行う |
| `debug-brightness` | 全 5 オプション（`--start` / `--end` / `--interval` / `--workers` / `--roi-mode`）+ 位置引数 `VIDEO_PATH` | 非公開: CLI 専用 | 閾値チューニング用の開発者コマンド。`docs/tuning-guide.md` の「推奨ワークフロー」から参照する |
| `encoder-slots` | 全 3 オプション（`--vendors` / `--preference` / `--gpu-models`） | GUI 内部 | Rust の encoder 列挙が subprocess で呼ぶ隠しコマンド |
| root | `--version` / `--install-completion` / `--show-completion` / `--help` | 非公開: CLI 専用 | CLI 専用。GUI は自身の画面でバージョンを表示する |

### 4.3 export

| CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- |
| `METADATA_PATH` / `--stdin` | GUI 内部 | GUI は metadata を stdin で渡す |
| `-o / --output-dir` | 公開 | 出力先の選択 |
| `--codec` | 公開 | copy / h264 の 2 択 |
| `--name-pattern` | 公開 | 命名規則のテキスト入力 |
| `--exclude` | 公開 | 試合一覧のチェックボックス（未チェックの index を送る） |
| `--include` | 非公開: 未対応 | チェックボックスが `--exclude` で同じ選択を送るため代替がある |
| `--concurrency` | 非公開: 自動 | encoder slot を自動検出して上限まで使う |
| `--quiet` | 非公開: CLI 専用 | GUI は `--json` を使う |
| `--json` | GUI 内部 | GUI は常に付ける |

### 4.4 minimap

| CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- |
| `METADATA_PATH` | GUI 内部 | 位置引数 |
| `-o / --output-dir` | 公開 | 出力先の選択 |
| `--region` | 公開 | 自動提案と数値入力（X / Y / W / H） |
| `--name-pattern` | 公開 | 命名規則のテキスト入力 |
| `--exclude` | 公開 | 試合一覧のチェックボックス |
| `--include` | 非公開: 未対応 | `--exclude` で代替する |
| `--quiet` | 非公開: CLI 専用 | GUI は `--json` を使う |
| `--json` | GUI 内部 | GUI は常に付ける |
| `--expected-mtime` | GUI 内部 | read-time CAS（読み込み時の mtime を渡す） |

### 4.5 indicators

| CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- |
| `METADATA_PATH` | GUI 内部 | 位置引数 |
| `--region` | 公開 | レイアウト解決に失敗したときの手動領域指定（X / Y / W / H） |
| `-o / --output` | 非公開: 未対応 | GUI は events を metadata.json に書き戻す。別ファイル出力は CLI で行う |
| `--interval` | 非公開: 未対応 | 既定 0.1 秒（下限 0.05 秒）のまま動く |
| `--recalibrate` | 非公開: 未対応 | 解決結果が誤っているときは `--region` の手動指定が代替になる |
| `--write / --no-write` | 非公開: 未対応 | GUI は結果を metadata.json に書き戻す前提で動く |
| `--gpu` | 非公開: 未対応 | 走査は試合区間に限られ、GUI の GPU 制御は detect 画面に集約する |
| `--json` | GUI 内部 | GUI は常に付ける |
| `--expected-mtime` | GUI 内部 | read-time CAS |

### 4.6 clips

| CLI オプション | GUI の到達性 | 補足 |
| --- | --- | --- |
| `METADATA_PATH` | GUI 内部 | 位置引数 |
| `--pre` / `--post` | 公開 | 前 (秒) / 後 (秒) |
| `--gap` | 公開 | 束ね (秒) |
| `--codec` | 公開 | 形式（copy / h264） |
| `--resolution` | 公開 | 解像度（`h264` 時のみ: original / 1080p / 720p / 1080x1920） |
| `--fps` | 公開 | fps 上限（`h264` 時のみ: original / 60 / 30） |
| `--digest` | 公開 | [⬦ ダイジェスト 1 本にまとめる] ボタン |
| `--digest-order` | 公開 | ダイジェスト並び順（`chronological` / `score`） |
| `--keep-clips` | 公開 | 個別クリップも残すチェックボックス |
| `--digest-name` | 非公開: 未対応 | 既定の `digest.mp4` |
| `--rank` / `--top` / `--event-index` | 公開 | 並び順 / 上位 N 件 / 行選択からの 1 件切り抜き |
| `--overwrite` | 公開 | 既存出力があるときの再実行（確認後にだけ true にする） |
| `-o / --output-dir` | 非公開: 未対応 | 出力先は既定の `<metadata dir>/clips` |
| `--name-pattern` | 非公開: 未対応 | 既定の `clip_{idx:03}_{type}_{start}.mp4` |
| `--window` | 非公開: 自動 | `metadata.highlights` または既定 10 秒を使う |
| `--concurrency` | 非公開: 自動 | encoder slot を自動検出する |
| `--quiet` | 非公開: CLI 専用 | GUI は `--json` を使う |
| `--json` | GUI 内部 | GUI は常に付ける |
| `--expected-mtime` | GUI 内部 | read-time CAS |

## 関連

- 起票元: #590
- 直接の根因: #589 (PreviewScreen 適用ボタンバグ + state mutation 欠落 + silent loss)
- 設計・実装の経緯は `docs/knowledge/process-incident-notes.md` と各 issue を参照する
- CLI オプションと GUI 到達性の棚卸し: #1138（本 doc §4）
