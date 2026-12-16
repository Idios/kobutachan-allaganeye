# Allagan Eye GUI — UI Interaction Spec

> **スコープ**: 8 画面 (drop / detecting / complete / preview / export / minimap / indicators / clips) の **UI 部品ごとの操作 → 状態遷移 / store mutation / 例外処理**を明文化する source of truth。画面間遷移は [ui-architecture.md](ui-architecture.md)、画面レイアウトとデザインシステムは [design/README.md](design/README.md)、metadata.json データ契約は [metadata-spec.md](metadata-spec.md) を参照。
>
> **a11y 方針**: focus visible / キーボード全機能操作 / disabled 理由表示 / screen reader scope 等の cross-cutting 方針は [a11y-policy.md](a11y-policy.md) を参照 (#587)。本 doc は UI 部品レベルの仕様、a11y-policy.md は application-wide 方針を担当。

本 doc は [#590](https://github.com/Idios/kobutachan-allaganeye/issues/590) で起票し、[#589](https://github.com/Idios/kobutachan-allaganeye/issues/589) (PreviewScreen の state mutation flow / disabled 理由表示 / silent edit loss) の root cause を構造的に再発防止することが第一目的。

> **実装参照の書き方 (CI で検査される、[#910](https://github.com/Idios/kobutachan-allaganeye/issues/910))**: 実装箇所は **行番号 anchor を使わず名前参照で書く**。行番号は GUI コードに 1 PR 入るだけで無言でズレるため。書式は「ファイルへの相対リンク + `の` + backtick で囲んだ symbol」で、例えば [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `handleApply` のように書く (この一文自体が検査対象の実例になっている)。`の` が「その symbol はそのファイルにある」という所属の主張になる。この形の参照は `scripts/check_doc_code_refs.py` (CI job `doc-code-refs`) が検査し、リンク先ファイルと `symbol` の実在を確認する。照合はリンク先の**コメントを除去した** source に対して行うので、リネーム後にコメントだけ古い名前が残っている状態は stale として落ちる。テンプレートリテラルを指すときは固定 prefix (例: `` `fallback-notice-` ``) を書けば検査できる。
>
> **検査されない範囲**: `の` で束縛されていない backtick (散文・UI ラベル・CSS 値・状態名) は検査対象外で、記述内容の正しさも見ない。詳細は `scripts/check_doc_code_refs.py` の docstring §「この gate が見ていない集合」を参照。
>
> **同一セル内で同じファイルの symbol を続けて挙げるときは、可読性が落ちる手前まで束縛形にする** ([#960](https://github.com/Idios/kobutachan-allaganeye/issues/960))。束縛した分だけ検査対象が増えるので束縛が原則だが、同じリンクを 3 連続以上並べるとセルが読めなくなるため、そこからは bare backtick にしてよい (実例: §1.2 の `loadErrorState` / `addErrorState` は 2 連続なので両方束縛、§2.5.9 は `PROGRESS_COMPLETE` を束縛して `EXPORT_ERROR` / `CANCEL_CONFIRMED` は bare)。**bare にした分は検査対象から外れる**ので、追加・改名時は手で実在確認すること。

## 1. 共通原則

8 画面すべての UI 部品は本節の原則に準拠する。違反は #589 系統のバグとして扱い、レビュー時は本節を逐条照合する。

### 1.1 state mutation flow: input → store → dirty 即時反映

**原則**: フォーム input (text / number / select / textarea / radio / checkbox) は onChange で `metadataStore` の `updateMatch` (もしくは同等 mutation) を **debounce 200ms 経由**で呼び、store の `dirty` フラグを即時に立てる。

| 観点 | 規定 |
| --- | --- |
| debounce 値 | 200ms (連続入力中の中間値で reducer / re-render が発火しすぎない最小値) |
| auto-save (#517) との関係 | 独立。auto-save 側は別 debounce 500ms で `metadata.draft.json` に書く。UI dirty 反映 (200ms) と disk persist (500ms) を分離 |
| 即時 commit が必要な操作 | toggle (skip / type 切替) / 数値 stepper クリック / プルダウン選択 — debounce せず onChange で同期 commit |
| 例外 (commit しない) | UI 一時表示専用 (フィルタ・検索・ソート選択等)。store に commit しない明示が必要な場合のみ local state でよい |

**アンチパターン**: local state (`useState`) のみで保持し apply ボタン押下時に `updateMatch` を一括コールする設計。dirty バッジ・auto-save・confirm がすべて不発になる。`PreviewScreen` の #589 修正前がこのパターンに該当し、debounce 200ms 経由の `updateMatch` + flush-on-navigate に作り変えて解消した (現状は §2.4.2 / §2.4.6 / §2.4.7 が source of truth)。

**Tip**: フォーカス維持や IME 確定途中に store re-render で input が破壊されるのを避けるため、display 用 controlled value は local state で持ち、onChange で local state を更新しつつ debounce で store に commit する 2 レイヤ実装でよい (local state を捨てるのではなく、commit 経路に乗せる)。

### 1.2 disabled 条件は理由表示必須 (tooltip + inline)

**原則**: ボタン・input の `disabled=true` は必ず理由を表示する。表示は **(a) 当該要素の tooltip (`title` 属性 + `aria-describedby`)** と **(b) 近傍の inline hint (small text)** の両方を提供する。

| 表示形式 | 用途 | 必須範囲 |
| --- | --- | --- |
| tooltip 単独 | 副次ボタン (FrameStrip 内 stepper、行内アイコンボタン等) | 副次 UI |
| inline hint 単独 | 主要 CTA 周辺で常時可視化したい理由 | 主要 CTA は inline 必須 |
| tooltip + inline 併用 | 主要 CTA (適用 / 元に戻す / 書き出し開始 等) | **主要 CTA は両方必須** |

- a11y 上は `aria-describedby` で理由要素の id を参照させる。screen reader が disabled の理由を読み上げる
- inline hint は赤字エラーではなく `var(--ae-text-dim)` 系の補助色。情報レベル
- 理由文は **行動指針を含む形** (例:「サンプル動画では保存できません。実際の動画を選択してください。」)。否定形だけで終わらせない

**アンチパターン**: 理由表示なしの disabled。ユーザーは原因不明で「壊れた」と認識する ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `aria-label="apply"` button (`[適用]`) の `applying || !filePath` による sample mode 永続 disabled が #589 該当ケース。[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で tooltip / inline hint / 上部 banner を実装し解消済)。

### 1.3 silent loss 防止: dirty consume 側で confirm

**原則**: `metadataStore.dirty === true` の状態で、編集破棄を伴う操作 (画面遷移・別 match 選択・元に戻す・アプリ終了) が発火する場合、必ず confirm ダイアログを挟む。confirm は **Tauri 2 plugin-dialog の `ask`** (`@tauri-apps/plugin-dialog`) を使う — Tauri 2 の WebView2 は security の都合で `window.confirm()` / `window.alert()` / `window.prompt()` を no-op にするため native dialog 経路必須。全画面で統一すること。`tauri-plugin-dialog` 側 capability に `dialog:allow-ask` を入れること (#589 で確認)。

| consume 経路 | confirm メッセージ (canonical) | 出現画面 |
| --- | --- | --- |
| `[◀ 一覧へ]` (preview → complete) | 未保存の変更があります。破棄して一覧へ戻りますか？ | preview |
| `[書き出し]` (preview → export) | 未保存の変更があります。破棄して書き出しへ進みますか？ | preview |
| 別 match double-click / `[境界を調整]` | 未保存の変更があります。破棄して別の試合を開きますか？ | complete → preview |
| `[元に戻す]` (RestoreButton) | 編集を含めすべて元に戻します。よろしいですか？ | complete / preview |
| `[× 閉じる]` (drop screen reset) | 未保存の変更があります。破棄してファイル選択へ戻りますか？ | complete |
| 試合行 [スキップ] toggle | 不要 (toggle 自体が即時 commit + dirty 立て、破棄ではない) | complete |
| ウィンドウ × (running 中) | [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) で別途実装 (本 doc 範囲外) | 全画面 |

**確定挙動**:

- confirm OK → 編集破棄 (store の dirty 編集をクリアし `metadata` を最後の persisted 状態に戻す) + 遷移先 store 操作
- confirm キャンセル → 編集保持、画面遷移なし
- dirty=false (apply 直後 / 編集なし) → confirm スキップで即遷移

**アンチパターン**: dirty=true なのに confirm せず遷移する設計 (#589 修正前の `PreviewScreen` の handleBack / handleExport が該当、現在は §2.4.1 / §2.4.14 経由で §1.3 準拠 + canonical 文言統一済)。

**lint 強制 ([#643](https://github.com/Idios/kobutachan-allaganeye/issues/643))**: 上記 canonical 違反 (`window.confirm` / `window.alert` / `window.prompt` の bare 呼び出しおよび `window.X` 経由 member access) は `gui/eslint.config.js` の `no-restricted-globals` + `no-restricted-properties` で **error として block** する。`npm run lint` / CI gui-frontend job が fail し、IDE 上でも即時警告される。エラーメッセージに plugin-dialog 代替 API へのリンクを含める。

### 1.4 sample mode (filePath==null) の read-only 明示

**原則**: `metadataStore.loadSample()` で読み込まれた sample metadata (`metadataStore.filePath === null`) は **編集不可 (read-only)** として扱い、編集系 UI 部品はすべて grayed out + 上部に常時 hint を表示する。

| 部品種別 | sample mode の扱い |
| --- | --- |
| 編集 input (start/end TC、name、type/type_override、skip toggle 等) | **disabled** (tooltip 理由表示) |
| 主要 CTA (適用、元に戻す) | **disabled** + inline hint「サンプル動画では保存できません」 |
| 編集を伴わないナビゲーション (画面遷移、行選択、stepper の表示更新等) | **操作可** (学習目的を阻害しない) |
| 開発者向け StateSwitcher (右上 float) | sample mode と独立に常時操作可 |
| 上部 inline banner | 常時表示「サンプル動画です。実際の動画を選択すると保存できます。」 |

検出条件は **`metadataStore.filePath === null`** に集約。`metadata !== null && filePath === null` を「sample である」の唯一の判定として使い、コンポーネント個別に `loadSample` 経由かを推定する分岐を作らない。

### 1.5 エラー表示の一貫性 (inline + toast)

**原則**: 失敗系の表示は **(a) 失敗を引き起こした操作元の inline error** と **(b) 画面右上の global toast** の併用を基本とする。

| 表示チャネル | 用途 | auto-dismiss |
| --- | --- | --- |
| inline error (操作要素直下に赤地 small text) | 直前操作の失敗理由を文脈付きで提示。フォーカスを保持しやすい | しない (操作再試行 / 別操作で消える) |
| global toast (画面右上、`<Toast>` placeholder) | 操作元から離れた箇所で発生したエラー、または短時間で消えてよい要約通知 | 5 秒 (操作要操の通知は permanent 寄り、bg 失敗は短く) |
| inline + toast 併用 | apply / restore / export 等の主要操作の失敗。inline で原因明示 + toast で「保存に失敗しました」要約 | toast のみ 5s、inline は明示 dismiss まで残す |

**文言指針**:

- 技術詳細ではなく行動指針を含める (例: 「Disk full のため保存できませんでした。空き容量を確保してから [再試行] してください」)
- 二段構造: 1 行目で何が起きたか / 2 行目で次の行動 (inline で 2 行、toast は 1 行に圧縮)
- i18n キー素のまま (例: `error.apply.failed`) は禁止

**アンチパターン**: `console.error` のみで UI に出さない / `alert()` で flow を強制停止する / エラー内容を握りつぶして success 扱いにする。

**ErrorModal との分離 (#614)**: `ErrorModal` は **想定外エラー (Rust panic / unhandled JS exception / React 内部例外) 専用** で、`isRecoverable=false` がデフォルト。recoverable error (`load_metadata` の I/O 失敗、`apply_changes` のネットワーク失敗等) は **本節で規定する inline + toast** に流す。両者は排他で、同一画面内に重複しない。詳細は [`ui-architecture.md` §4 エラー伝搬フロー](ui-architecture.md#4-エラー伝搬フロー-614) を参照。

#### AppError `code` ベースの分岐ルール (#663)

Tauri command 失敗時の error 表示は以下を厳守する:

1. `appErrorCodeIs(e, 'state.mtime_conflict')` で apply path → ConflictModal (modal 表示)
2. その他の AppError code → inline error
   - catch path で `toErrorState(e)` により `ErrorState { message, hint, code }` に正規化 (#694)
   - 1 行目: `errorState.message` (赤系: `var(--ae-danger)` ないし screen 固有 error 色)
   - 2 行目: `errorState.hint` を `<InlineErrorHint hint={...} />` component で表示
     (PR #693 で共通化、`💡` prefix + `var(--ae-text-dim)` を 1 箇所に集約。
     詳細は [ui-architecture.md §4.7](ui-architecture.md#§47-inlineerrorhint-component-693) 参照)
3. catch ブロック以外で error を扱わない (`alert()` / `console.error` のみは禁止)
4. globalErrorListener が拾うのは uncaught (window.error / unhandledrejection /
   panic) のみ。catch 済 Tauri command error は ErrorModal に出さない (規約)

#### §1.5.1 ConflictModal の hint slot 規約 (#695、C 案)

`state.mtime_conflict` の ConflictModal では、AppError hint を主表示し、modal
局所文言 (キャンセル ボタン挙動説明) は補足 1 行として別 paragraph に表示する規約:

- 1 行目 (`<p>{conflictError}</p>`): AppError.message を danger 色で表示
- 2 行目 (`<InlineErrorHint hint={conflictErrorHint} />`): AppError.hint を `💡`
  prefix + `var(--ae-text-dim)` で表示 (hint null 時は非表示)
- 3 行目 (`<p>{cancel 補足}</p>`): 「「キャンセル」で何もせずこのモーダルを閉じます。」
  を常時表示 (modal 局所文言、上書き / リロード の挙動は AppError hint がカバー)

旧 compose hint (3 button 全説明) は削除済 (PR #695)。AppError hint と modal
文言の重複を避けるため、modal 局所文言は modal-only な action (キャンセル 等) に
限定する規約。

### 1.6 ファイルパス表示の原則 (#676)

**原則**: ユーザーが現在扱っている動画ファイルを「どのフォルダのどのファイルか」識別できるよう、
path 表示領域を持つ画面のすべての主要表示領域で **絶対 path** を可視化する。fileName だけの
表示は禁止 (同名ファイル区別不能のため)。対象画面と各節は本節末の「画面別適用箇所」を正とし、
画面ごとの詳細は §2 の各画面が持つ。本節は 2 段構造・truncate・`title` の共通規約を定める。
将来 path 表示を追加する場合は本節の 2 段構造に従う。

| 観点 | 規定 |
| --- | --- |
| 表示形式 | **fileName 主表示 (primary) + 親ディレクトリ副表示 (secondary)** の 2 段構造 |
| primary 行 | fileName のみ。font-size は各画面のタイポグラフィ階層に従う (13-16px、`--ae-text-bright`) |
| secondary 行 | parent dir のみ。`gui/src/styles/path-display.module.css` の `.pathSecondary` クラスを使用 (11px / `--ae-text-dim` / `--ae-font-mono`) |
| truncate | secondary 行は左側省略 (RTL ellipsis + `unicode-bidi:plaintext`)。`.pathSecondary` に集約 |
| hover ツールチップ | 必ず container `<div>` に `title={fullPath}` を付与。primary/secondary 個別ではなく container 1 個 |
| path source-of-truth | drop=`info.path` / detecting=`selectedVideoPath` / complete・preview・export・minimap・indicators・clips・ClipRangeView（§2.4.18）=`videoSource` (= `selectedVideoPath ?? metadata.source`) |
| path 分解 | `gui/src/utils/path.ts` の `splitPath(absPath)` で `{fileName, parentDir}` を取得 (例外不投げ) |
| parentDir 空 | parentDir が空文字列のとき (separator の無い相対名など) は secondary 行を非表示 (primary 単独)。drive root は `C:\` / `C:/` と区切り文字を残すので secondary 行を表示する (#1194) |
| data-testid | container に `<screen>-path` を基本とする。1 画面に複数 path 表示があるとき or phase 固有のとき context 接尾辞を入れる (例: `drop-selected-path` は `phase=selected` 限定 / `detecting-path` (running) と `detecting-error-path` (error view) で区別) |
| a11y | `aria-label` 等の screen reader 専用属性は新規追加しない (a11y-policy.md 準拠)。`title` 属性 + visible text のみで識別性を担保 |
| recent list (§2.1.3) | **例外**: 行 layout 上 1 行 (フルパス + 左側省略) を維持。PR #655 で確立した `.recentName` をそのまま使用。本 §1.6 の 2 段構造は適用しない |

**アンチパターン**:

- fileName のみで親 dir を表示しない (#676 報告の SelectedCard / Detecting の旧実装が該当)
- `metadata.source` を直に文字列バインドし truncate / title を付けない (#676 報告の CompleteScreen 旧実装が該当)
- 画面ごとに truncate ルールを CSS にコピペ (drift の温床、共通 module で集約)

**参考実装**: 直近の録画リスト ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `.recentName` (`data-testid="recent-item"` 行), PR #655 Round 2) —
1 行版だが「直近 path 識別」の同種要求への先行解。本 §1.6 は SelectedCard を含む他全画面用の 2 段版。

**画面別適用箇所** (各節に「§1.6 準拠」リンク):

- §2.1.4 (Drop SelectedCard)
- §2.2.2 (Detecting Header)
- §2.2.8 (Detecting error view)
- §2.3.2 (Complete sourceBox)
- §2.4.16 (Preview header path display)
- §2.4.18 (Preview のクリップ範囲調整画面 / ClipRangeView)
- §2.5.2 (Export header)
- §2.6 (minimap header、`data-testid="minimap-path"`)
- §2.7.10 (Indicators header)
- §2.8.7 (Clips header)

新規サブセクションを追加する場合は既存 anchor 互換のため各 §2 の末尾に追加する。

### 1.7 設定項目の help 表示 (#1135)

**原則**: label と現在値だけでは「何の値か・変えると何が起きるか」が分からない設定項目には、
説明を読める help 表示を付ける。対象は**効果が非自明で、誤設定が結果を壊す** control
(検知しきい値のような閾値・並列度・実行モード)。全 control に機械的に付けるのではなく、
「値を変える判断をユーザーに委ねているか」で判断する。

| 観点 | 規定 |
| --- | --- |
| 実装 | [HelpTip.tsx](../gui/src/components/HelpTip.tsx) の `HelpTip` を共通部品として使う |
| trigger | `?` の icon-only button。`aria-label` に「<項目名>の説明」を入れる (visible text を持たない button の axe button-name 回避) |
| 開く | (a) trigger への hover / (b) キーボード focus / (c) click (pin)。**focus でも開くので Tab だけで読める** |
| 閉じる | hover 終了 / focus が外れる / Escape (open 中は document の capture で消費し、SelectedCard 等の dismiss に抜けさせない。trigger に focus があれば blur もする) / 別の control の click |
| 本文の内容 | 何を決める値か / 効果の向き (上げる・下げる・切り替えるとどうなるか) / 既定値 / GUI のレンジと CLI のレンジが違う場合はその事実 / どういう状況で変えるべきか |
| 数値の出所 | 既定値・レンジはコードの定数を参照して文言を組み立てる ([DetectionParamsPanel.tsx](../gui/src/screens/DetectionParamsPanel.tsx) の `BLACKOUT_SLIDER_MAX` / `WORKERS_INPUT_MAX` のように JSX と help 文で同じ定数を共有する)。doc に数値を複製しない |
| 配置 | 既定は trigger の下。viewport 下端までの残りが 220px 未満なら上向きに反転し、開いたままの resize / scroll でも再計算する (drop 画面の `.screen` は `overflow: auto` のため、下向き固定では切れる。`z-index` は重なり順の制御のみで祖先の `overflow` は越えられない) |
| a11y | screen reader 専用属性 (`aria-describedby` / `role="tooltip"`) は追加しない ([a11y-policy.md](a11y-policy.md) の scope に従う) |
| アンチパターン | ネイティブ `title` のみで済ませる (キーボードから読めず、表示まで約 1 秒待たされる) / 説明を常時表示してレイアウトを押し広げる |

**適用箇所**: §2.1.10 (詳細設定パネルの 4 項目) — 他画面は同種の不足が見つかった時点で追加する。

## 2. 画面別 UI 部品状態機械

§2 は 8 画面それぞれを **1 画面 = 1 PR** で順次追加する (#590 着手フローに従う)。

| 節 | 画面 | 主要 UI 部品 | 進捗 |
| --- | --- | --- | --- |
| §2.1 | drop | D&D zone / [参照…] / 直近録画リスト / SelectedCard (詳細設定パネル含む、#613) / probeError card | #598 で追加 |
| §2.2 | detecting | AllaganSigil 回転 / Header / progressBadge / PhaseRow ×2 (+ #1141 で Indicators の 3 段目) / live log / [中断] | #600 で追加 |
| §2.3 | complete | statusDot / sourceBox / stats / [元に戻す] / [境界を調整] / [全試合書き出し] / [⬦ ミニマップ切抜き] / [× 閉じる] / BrightnessTimeline / listItem / previewPane / emptyNote | #603 で追加、[⬦ ミニマップ切抜き] は #893 で追加 |
| §2.4 | preview | [◀ 一覧へ] / match name input / type select / Pane (×2 IN/OUT) / Pane.video / Pane.tcInput / stepRow ×6 / keyHint / FrameStrip / [適用] / dirty indicator / applyError / [元に戻す] / [書き出し] / emptyNote | #605 で追加 |
| §2.5 | export | [◀ プレビュー] / header / 出力先 input + [参照…] / 命名規則 input / コーデック selector ×2 / errorMessage / progressBox / [書き出し開始] / [中断] / [✓ フォルダを開く] + openFolderError / [設定変更して再書き出し] / [設定変更して再試行] / listHeader + bulk / listItem / emptyNote / [⬦ ミニマップ切抜きへ] | #590 §2.5 追加 PR で追加、[⬦ ミニマップ切抜きへ] は #893 で追加 |
| §2.6 | minimap | ConflictModal / [◀ 一覧へ] / videoPane (`<video>` + drag-select overlay) / frame match select / 数値入力 (X/Y/W/H) + regionError / [自動検出を試す] + [中止] + detectNotice / 出力先 input + [参照…] / 命名規則 input / errorMessage / progressBox / [⬦ 切抜き開始] / [中断] / [✓ 完了 — フォルダを開く] + openFolderError / [再切り抜き] / [再試行] / listHeader + bulk / listItem (+ fallbackNotice) | #893 で追加、fallbackNotice は #899 |
| §2.7 | indicators | [⬦ 検出を開始] / [中断] / progressBox (phase + 進捗) / KO / ASSIST サマリ + 探索領域の provenance / イベント一覧 (match 別グループ + 行) / 領域フォーム (X/Y/W/H + [この領域で再実行]) / errorMessage + InlineErrorHint / 中断ノート / 「別の動画の検出が進行中」ノート / [再検出] / [再試行] / [◀ 一覧へ] / [戻る] | #1106 Phase 2 で追加、結果のスコープと write-back 追従は review R1 |

各部品節の記述フォーマット (canonical):

```text
#### §2.X.N <部品名>

| 項目 | 内容 |
|---|---|
| 種類 | button / input / select / list item / drop zone / progress bar / card / etc |
| 状態 | <部品ごとの enum、phase との対応関係を併記> |
| 遷移トリガー | <reducer event 名 (例: `BROWSE_CLICKED`) または UI イベント> |
| store mutation | <appStateStore / metadataStore のメソッド呼び出し、なければ「なし」> |
| 例外 / edge case | <該当 §1 共通原則の番号 + 個別注記> |
```

状態名・イベント名は **コードと 1:1 対応** させる ([drop reducer](../gui/src/screens/reducers/drop.ts) 等の event 名・phase 名をそのまま使う)。doc 上の文言は `code span` で表記し grep 可能にする。

### §2.1 drop

**phase**: `idle | selecting | probing | selected | probeError` ([reducers/drop.ts](../gui/src/screens/reducers/drop.ts) の `DropPhase` / `dropReducer`)

**store**: drop screen は **`metadataStore` を触らない** (metadata.json はまだロードしていない段階)。`appStateStore.setSelectedVideoPath(path)` で実 path を確定し、`appStateStore.navigate('detecting')` で遷移する。`metadataStore.loadSample()` 等は detecting 完了後の load シーケンスで発火する。

**dirty / silent loss**: 編集対象 metadata がないため §1.3 silent loss confirm の対象外。

**sample mode**: drop screen 自身が sample mode (`filePath === null`) を解除する起点なので、§1.4 read-only 制約の対象外。

**エラー表示**: §1.5 のうち本画面では **inline (phase=probeError card で画面メイン領域を置換)** を採用する。toast は使わない (probe 失敗は drop で完結する短い vertical flow であり、操作元から離れた箇所への影響がない)。

#### §2.1.1 D&D zone

| 項目 | 内容 |
| --- | --- |
| 種類 | drop zone (div、Tauri webview `onDragDropEvent` 購読 + HTML5 D&D fallback。[#568](https://github.com/Idios/kobutachan-allaganeye/issues/568) で実装) |
| 状態 | `idle` (待受、gold 破線) / `over-valid` (cyan 破線 + 薄背景、受付可能拡張子の drag-over 中) / `over-invalid` (danger 破線 + `⊘` icon + 「非対応形式 (.mp4 / .mkv / .avi / .mov のみ)」 inline、非対応形式の drag-over 中) / `disabled` (phase=`selecting/probing/selected/probeError` 時は drag を ignore、視覚不変) |
| 遷移トリガー | Tauri webview `onDragDropEvent` (drop 種別) → 拡張子 validation pass → reducer `DND_DROPPED` → phase `idle → probing` → probe → `selected/probeError`。HTML5 経路は jsdom テスト fallback (`dragDropEnabled: true` (default) のため実機では Tauri が intercept して発火しない) |
| store mutation | drop 経路は drop 後に `[OK — 検知開始]` 確定で `setSelectedVideoPath(path)` (`§2.1.6 [OK]` と同経路) |
| 例外 / edge case | 拡張子は大文字小文字非区別 (`.mp4 / .mkv / .avi / .mov`)、複数ファイル drop は最初の valid 拡張子 1 件のみ採用、フォルダ drop は拡張子マッチなしで自動 reject (`probeFn` 未呼出 + phase 不変)。drag-over 中の拒否表示は drop zone 内 inline (toast なし)、drag-leave で復帰。`phase !== 'idle'` 時は drag を ignore (probing 中の干渉防止) |

#### §2.1.2 [参照…] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `styles.browseButton`) |
| 状態 | `idle` (phase=`idle`) / `disabled` (phase=`selecting/probing`)。phase=`selected` / `probeError` では dropZone ごと SelectedCard (§2.1.4) / ErrorCard (§2.1.7) に置換され、本 button は render されない |
| 遷移トリガー | `onClick` → `pickAndProbe()` → reducer `BROWSE_CLICKED` (phase=`idle → selecting`) または `BROWSE_CLICKED` (phase=`probeError → selecting`) |
| store mutation | probe 成功時のみ `appStateStore.setSelectedVideoPath(path)` (この時点ではまだ呼ばれない、§2.1.6 [OK] で発火) |
| 例外 / edge case | 1.2 disabled 理由: selecting 中は `<LoadingSpinner label="選択中" />`、probing 中は `<LoadingSpinner label="解析中" />` を button 直後に併記 (#587 で inline テキストから spinner 付き表示に置換)。**現状 tooltip は未実装** — §1.2 準拠として `aria-describedby` + `title` を後続 PR で追加 (本 doc が source of truth) |

#### §2.1.3 直近の録画 list (#571)

| 項目 | 内容 |
| --- | --- |
| 種類 | list (各 item は `<button>`、`recentStore.entries` から render) |
| 状態 | `idle` (phase=`idle`) / `disabled` (phase=`selecting/probing/selected/probeError`) |
| 遷移トリガー | `onClick` → `selectRecent(item)` → reducer `RECENT_PICKED` (phase=`idle → probing`) → `probeAndDispatch(item.path)`。drop と同じ probe 経路を辿るので、metadata 不整合 / 解像度差異もそこで再評価される |
| store mutation | mount 時に `recentStore.load()` で `<install dir>/recent.json` (PR #655 Round 2: Portable ZIP 哲学に揃えて exe ディレクトリ配置) をロード。probe 成功時に `recentStore.add(path)` で履歴更新 (重複は最新化、最大 10 件、`\\?\` extended-length prefix は Rust 側で strip) |
| 例外 / edge case | (1) 履歴ゼロ件: 「履歴はまだありません」placeholder ([recent-empty](../gui/src/screens/DropScreen.tsx))。(2) ファイル不在: Rust `read_recent` / `add_recent` が `Path::exists()` で確認し、不在 entry を**自動 prune** + 永続化更新 (PR #655 Round 2: 旧 grayed-out + warning notice UX を撤廃)。(3) `recent.json` 破損: 空配列扱い (`read_recent_sync` が `unwrap_or_default`、Rust 側)。(4) 同 path 再選択: dedup でトップに移動 + mtime / addedAt 更新 (Windows は case-insensitive + separator-insensitive 比較)。(5) `read_recent` / `add_recent` の Tauri command 自体が AppError で reject された場合 (Rust 側の I/O 例外等): [recentStore.ts](../gui/src/state/recentStore.ts) の `loadErrorState` / [recentStore.ts](../gui/src/state/recentStore.ts) の `addErrorState` に message + AppError hint がセットされ、`recentHeading` 直後に inline notice (`<InlineErrorHint>` 経由、`role="alert"` + `data-testid="recent-notice"`) を表示。`loadErrorState` 優先、両 null で非表示、dismiss なし、次回 load/add 成功で自動消去 (#698 A-minimal、PR #733) |
| 表示 | 各 item は `[◈] [full path] [date] [GB]` の row。長い path は CSS の `direction: rtl` truncate で**左側を `…` で省略**して file-name 末尾を常に可視に保つ。hover で title tooltip にフルパス |

#### §2.1.4 SelectedCard (probe 結果カード)

| 項目 | 内容 |
| --- | --- |
| 種類 | card (display container、phase=`selected` のときのみ render、[DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `SelectedCard`、`data-testid="drop-selected-card"`) |
| 状態 | `selected` (probe 結果 + 確認ボタン表示) |
| 遷移トリガー | reducer `PROBE_OK` で phase=`probing → selected` 後に出現 |
| store mutation | カード自体は表示のみ、mutation なし (ボタンは §2.1.5 / §2.1.6) |
| 例外 / edge case | `probeInfo` が null になり得るが、phase=`selected` 時は `DropScreen` の `phase === 'selected' && probeInfo` guard で render しないため不整合は発生しない。**§1.6 ファイルパス表示の原則に準拠** — `info.path` を `splitPath()` で分解、primary `.selectedName` (fileName) + secondary `.pathSecondary` (parentDir 左側省略) + container `title={info.path}` の 2 段構造 (`data-testid="drop-selected-path"`、#676) |

#### §2.1.5 [キャンセル] button (SelectedCard 内)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `SelectedCard` 内 `styles.cancelButton`) |
| 状態 | `idle` (phase=`selected` のみ表示) |
| 遷移トリガー | `onClick` → `cancelSelection()` → reducer `CANCEL_SELECTION` (phase=`selected → idle`) + `setProbeInfo(null)` |
| store mutation | なし (`appStateStore.setSelectedVideoPath` は §2.1.6 でしか呼ばれていないので、リセットも不要) |
| 例外 / edge case | confirm ダイアログなし (まだ §1.3 dirty 編集なし)。D&D 経由 selection も同 phase (`selected`) に集約済み (§2.1.1 D&D zone → reducer `DND_DROPPED` → `PROBE_OK` → `selected` で SelectedCard 共通経路、[#568](https://github.com/Idios/kobutachan-allaganeye/issues/568) で実装) |

#### §2.1.6 [OK — 検知開始] button (SelectedCard 内)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `SelectedCard` 内 `styles.okButton`) |
| 状態 | `idle` (phase=`selected` のみ表示。`probeInfo` が null の場合は `confirm()` 内で early return しているが、本ボタン自体は disabled にしていない — 不整合シナリオを防ぐ最終 guard として機能) |
| 遷移トリガー | `onClick` → `confirm()` → `appStateStore.setSelectedVideoPath(probeInfo.path)` + `navigate('detecting')` |
| store mutation | `DropScreen` の `confirm` が `appStateStore.setSelectedVideoPath(path)` + `appStateStore.navigate('detecting')` を呼ぶ |
| 例外 / edge case | navigate 後の detecting 画面で metadata.json load を行うため、本ボタン押下時点ではまだ `metadataStore` は触られていない。`probeInfo` 不整合時は `confirm()` 内で no-op |

#### §2.1.7 probeError card

| 項目 | 内容 |
| --- | --- |
| 種類 | card (display container、phase=`probeError` のときのみ render、[DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `ErrorCard`、`data-testid="drop-error-card"`)。`role="alert"` で a11y 通知 |
| 状態 | `probeError` (error 表示 + dismiss / retry ボタン) |
| 遷移トリガー | reducer `PROBE_FAIL` で phase=`probing → probeError` 後に出現 (`pickAndProbe` / `probeAndDispatch` の catch から dispatch) |
| store mutation | カード自体は表示のみ |
| 例外 / edge case | error メッセージは `pickAndProbe` / `probeAndDispatch` の catch が `setError(...)` で local state に保存。dialog open 失敗 (file picker plugin のエラー) と probe 失敗 (ffprobe エラー) のいずれもこの card に集約。§1.5 文言指針に従い、ffprobe からの raw stderr ではなく行動指針付きで wrap することが望ましい (現状 raw メッセージ — 後続改善で wrap、本 doc が source of truth) |

#### §2.1.8 [閉じる] button (probeError card 内)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `ErrorCard` 内 `styles.cancelButton`) |
| 状態 | `idle` (phase=`probeError` のみ表示) |
| 遷移トリガー | `onClick` → `dismissError()` → reducer `DISMISS_ERROR` (phase=`probeError → idle`) + `setError(null)` |
| store mutation | なし |
| 例外 / edge case | confirm ダイアログなし (編集なし)。idle に戻ると D&D zone と [参照…] が再度有効化される |

#### §2.1.9 [再試行] button (probeError card 内)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DropScreen.tsx](../gui/src/screens/DropScreen.tsx) の `ErrorCard` 内 `styles.okButton`) |
| 状態 | `idle` (phase=`probeError` のみ表示) |
| 遷移トリガー | `onClick` → `pickAndProbe()` → reducer `BROWSE_CLICKED` (phase=`probeError → selecting`) |
| store mutation | なし (probe 成功時の流れは §2.1.2 と同じ) |
| 例外 / edge case | 連続失敗時も常に [閉じる] で `idle` に戻れる。`pickAndProbe()` 内で `setError(null)` するので前回 error は消える |

#### §2.1.10 詳細設定パネル (DetectionParamsPanel、SelectedCard 内)

[#613](https://github.com/Idios/kobutachan-allaganeye/issues/613) で追加。SelectedCard (phase=`selected`) の meta 表 と `[OK]/[キャンセル]` actions の間に collapsible で配置 ([DetectionParamsPanel.tsx](../gui/src/screens/DetectionParamsPanel.tsx))。

**目的**: `start_detect` (#569) に渡す検知パラメータを GUI 上で調整。値は `appStateStore.detectionParams` に保存され、`reset()` まで session 中保持される (localStorage 永続化なし、再起動時は default に戻る)。

**スコープ (5 パラメータ)**: `blackout_threshold` / `workers` / `gpu` / `detectionPath` (#1136) / `indicators` (#1141)。`detectionPath` は CLI の `--masked` / `--vtuber` に対応する 3 値 (「標準 / マスク録画 / 配信レイアウト」) で、両 flag が相互排他 (CLI exit 5) なので boolean 2 本ではなく enum 1 本で持つ §2.1.10.8。`indicators` は KO / ASSIST 検出の ON / OFF (§2.1.10.9)。`--no-audio` は audio module frozen (#327、`allaganeye/audio/__init__.py` の `AUDIO_FROZEN`) のため UI 不公開。解凍は #865 で「期限なし凍結」に決着しており、再追加の予定はない（方針が変われば再検討）。

| 項目 | 内容 |
| --- | --- |
| 種類 | collapsible panel (`<button aria-expanded={open} aria-controls={bodyId}>` header + 折り畳まれた body の `<div id={bodyId}>`) |
| 状態 | `collapsed` (default、初期表示) / `expanded` (header click で toggle) |
| 遷移トリガー | header `onClick` → local `setOpen` で toggle (store には影響なし) |
| store mutation | 各 control が `setDetectionParams({...})` で patch、`[リセット]` で `resetDetectionParams()` |
| 例外 / edge case | collapsed 時に default 以外の値があれば header 横に「(変更あり)」 hint を表示。`reset()` (アプリ全体の reset) からも default に戻る |

##### §2.1.10.1 [▶ 詳細設定] / [▼ 詳細設定] header toggle

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`aria-expanded` / `aria-controls` 属性付き) |
| 状態 | `collapsed` (▶) / `expanded` (▼) |
| 遷移トリガー | `onClick` → local `setOpen((v) => !v)` |
| store mutation | なし |
| 例外 / edge case | collapsed + 値が default と異なる場合のみ `(変更あり)` chip を表示 (`<span aria-label="変更あり">`) |

##### §2.1.10.2 検知しきい値 slider (blackoutThreshold)

| 項目 | 内容 |
| --- | --- |
| 種類 | `<input type="range" min={0} max={50} step={1}>` + 値表示 |
| 状態 | 0-50 (CLI 仕様は 0-255 だが UI では実用域 0-50 に絞る、default 15) |
| 遷移トリガー | `onChange` → `setDetectionParams({ blackoutThreshold: number })` |
| store mutation | `appStateStore.detectionParams.blackoutThreshold` |
| 例外 / edge case | スライダ値はそのまま `start_detect` の `params.blackoutThreshold` として渡る (default 値 15 でも CLI は `--blackout-threshold 15` flag を構築する。実害なし) |

##### §2.1.10.3 ワーカー数 numeric input (workers)

| 項目 | 内容 |
| --- | --- |
| 種類 | `<input type="number" min={0} max={32} step={1}>` + `(自動)` hint (workers===0 のみ) |
| 状態 | 0 (auto) / 1-32 (explicit) |
| 遷移トリガー | `onChange` → `setDetectionParams({ workers: number })` (`Number.isFinite` ガード付き) |
| store mutation | `appStateStore.detectionParams.workers` |
| 例外 / edge case | `0` は UI 上の auto sentinel。`toStartDetectParams` で `workers: 0` → `null` に変換され、Rust 側 `DetectParams.workers: None` で `--workers` flag が省略される ([detection.ts](../gui/src/utils/detection.ts) の `toStartDetectParams`) |

##### §2.1.10.4 GPU tri-state 選択 (gpu)

| 項目 | 内容 |
| --- | --- |
| 種類 | button group (`role="radiogroup"` + 3 つの `role="radio"`) |
| 状態 | `自動` (gpu=null、CLI omit) / `ON` (gpu=true、`--gpu`) / `OFF` (gpu=false、`--no-gpu`) |
| 遷移トリガー | 各 button `onClick` → `setDetectionParams({ gpu: null \| true \| false })` |
| store mutation | `appStateStore.detectionParams.gpu` |
| 例外 / edge case | radiogroup pattern (`aria-checked` で active state を表現)。Rust 側 `DetectParams.gpu` が 3 値 `Option<bool>` を解釈し排他 flag に変換 |

##### §2.1.10.5 [リセット] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button (panel body 末尾、右寄せ) |
| 状態 | params == default のとき `disabled` (押下不可) / それ以外で active |
| 遷移トリガー | `onClick` → `resetDetectionParams()` (全 3 フィールドを `DEFAULT_DETECTION_PARAMS` に戻す) |
| store mutation | `appStateStore.detectionParams` 全体を default に上書き (`selectedVideoPath` など他の state は触らない) |
| 例外 / edge case | disabled 判定は `isDetectionParamsModified` ([utils/detection.ts](../gui/src/utils/detection.ts)) が三フィールドを default と等値判定で行う。`aria-label` に default 値を含める (例: `"reset to defaults (blackout 15, workers auto, gpu auto)"`) |

##### §2.1.10.6 styling / a11y / Tab order

- styling: 既存 ExportScreen の field/value pattern (`fieldLabel` + 入力要素) と同系統。色は token (`var(--ae-gold-dim)` / `var(--ae-cyan)` / `var(--ae-text)`) を再利用、新規追加なし
- a11y:
  - header: `aria-expanded` / `aria-controls` で expand 状態を AT に通知
  - 各 input: `<label htmlFor>` (slider / numeric) で関連付け、tri-state は `aria-label="gpu mode"` + `role="radio"`
  - リセット button: `aria-label` で disabled 理由 (default 値) を明示
- Tab order: header toggle → (展開時) blackout slider → workers numeric → gpu (auto/on/off の 3 button) → reset button → SelectedCard `[キャンセル]` → `[OK]`。drop flow 全体で natural forward tab を保つ。**#1135 以降**: 各項目の help トリガーが label の直後に入るため、header toggle → blackout help → blackout slider → workers help → workers numeric → gpu help → gpu の 3 button → path help → 検知経路の 3 button (§2.1.10.8) → indicators help → indicators の 2 button (§2.1.10.9) → reset button の順になる (§1.7)
- **`--no-audio` UI 不採用**: `allaganeye/audio/__init__.py` の `AUDIO_FROZEN` により audio module は frozen 状態 (#327、`split_matches.py` の `_run_audio_scan` が live probe して skip) のため `--no-audio` flag は実質 no-op。GUI 側でのみ控え (Rust `DetectParams.no_audio` field 自体は #569 で実装済み。再公開は解凍が前提だが、#865 で期限なし凍結に決着済み)

##### §2.1.10.7 help トリガー (HelpTip、#1135)

4 項目すべての label 右に `?` の help トリガーを置き、hover / focus / click で説明を出す (§1.7)。

| 項目 | 内容 |
| --- | --- |
| 種類 | icon-only button (`aria-label` は「検知しきい値の説明」/「ワーカー数の説明」/「GPU の説明」/「検知経路の説明」) + popover (`<span>`) |
| 状態 | `closed` (default) / `open` (hover / focus / click pin のいずれか) |
| 遷移トリガー | `mouseenter` → open / `mouseleave` → close / `focus` → open / `blur` → close / `Escape` → close + blur (open 中は document capture で消費) / `click` → pin toggle |
| store mutation | なし ([HelpTip.tsx](../gui/src/components/HelpTip.tsx) の `HelpTip` 内部の local state) |
| 例外 / edge case | 本文の数値は [DetectionParamsPanel.tsx](../gui/src/screens/DetectionParamsPanel.tsx) の `BLACKOUT_SLIDER_MIN` / `BLACKOUT_SLIDER_MAX` / `WORKERS_INPUT_MIN` / `WORKERS_INPUT_MAX` と [appStateStore.ts](../gui/src/state/appStateStore.ts) の `DEFAULT_DETECTION_PARAMS` から組み立てる (JSX と文言が同じ定数を共有する)。popover は label 列の下に absolute 配置し、スクロール領域の下端に近いときは上向きに反転する (§1.7 の「配置」)。`z-index` は重なり順のみを担い、祖先の `overflow` は越えられない |

##### §2.1.10.8 検知経路 radio (detectionPath、#1136)

[#1136](https://github.com/Idios/kobutachan-allaganeye/issues/1136) で追加。CLI の `--masked` (チャット欄マスク録画) / `--vtuber` (ゲーム画面が inset の配信レイアウト録画) を GUI から選べるようにする。両 flag は CLI で相互排他 (同時指定は exit 5) なので、boolean 2 本ではなく 3 値 1 本 ([appStateStore.ts](../gui/src/state/appStateStore.ts) の `DetectionPath`) で持つ。

| 項目 | 内容 |
| --- | --- |
| 種類 | button group (`role="radiogroup"` + 3 つの `role="radio"`)。GPU と同じ `triStateRow` / `triStateButton` を再利用し、行だけ折り返し可 (`pathRow`) |
| 状態 | `標準` (detectionPath=`standard`、両 flag とも argv に載せない = 従来と同一 argv) / `マスク録画` (`masked`、`--masked` のみ) / `配信レイアウト` (`vtuber`、`--vtuber` のみ) |
| 遷移トリガー | 各 button `onClick` → `setDetectionParams({ detectionPath })` |
| store mutation | `appStateStore.detectionParams.detectionPath` (他の 3 field は触らない) |
| 例外 / edge case | 3 択 radio なので「両方選択」は UI から作れない。さらに `toStartDetectParams` ([detection.ts](../gui/src/utils/detection.ts)) が選択に応じて片方だけを送り、`start_detect` 側も両方 `Some(true)` を `validation.detection_path_conflict` で拒否する (spawn 前検証、frontend の型に依存しない多層防御)。`standard` では `masked` / `vtuber` キー自体を送らないため、`start_detect` の argv は #1136 以前と 1 バイトも変わらない (Rust unit test `detect_command_args_omits_both_for_standard` が pin) |
| 結果表示 | `metadata.json` の `detection_params.masked` / `vtuber` に選択が記録される。masked 経路では 0 暗転時の自動 fallback (`masked_fallback_used`) と明示選択を区別して完了画面の通知文言を分ける (§2.3 complete の masked fallback 通知) |

> **help 本文の役割**: 「標準」でも 0 暗転時にはマスク向け fallback が自動発動する (#821) ため、help でその事実を書かないと「マスク録画を選ぶ意味」が伝わらない。文言は [DetectionParamsPanel.tsx](../gui/src/screens/DetectionParamsPanel.tsx) の `DETECTION_PATH_HELP`。

##### §2.1.10.9 KO / ASSIST 検出の ON / OFF (indicators、#1141)

[#1141](https://github.com/Idios/kobutachan-allaganeye/issues/1141) で追加。`allaganeye detect --indicators` を GUI から要求できるようにする。ON にすると境界検出と同じ `metadata.json` に `indicator_layout` / `events[]` が 1 回の atomic write で入るため、完了画面からそのまま KO / ASSIST 画面 / クリップ切り抜きへ進める。

| 項目 | 内容 |
| --- | --- |
| 種類 | button group (`role="radiogroup"` + 2 つの `role="radio"`、`data-testid="detection-params-indicators"`)。GPU と同じ `triStateRow` / `triStateButton` を再利用 |
| 状態 | `ON` (既定、`indicators=true`) / `OFF` (`indicators=false`、`--no-indicators`) |
| 遷移トリガー | 各 button `onClick` → `setDetectionParams({ indicators })` |
| store mutation | `appStateStore.detectionParams.indicators` (他の field は触らない) |
| 例外 / edge case | CLI の既定が ON なので、`toStartDetectParams` ([detection.ts](../gui/src/utils/detection.ts)) は **boolean を常に送る** (OFF のとき Rust が `--no-indicators` を載せる)。Rust unit test `detect_command_args_translates_indicators_tristate` が `Some(true)` / `Some(false)` / `None` の 3 分岐を pin |
| 結果表示 | 有効時は「2 段目の進捗」として §2.2.5b の 3 段目バーが出る。`metadata.json` の `events[]` / `indicator_layout` が埋まり、検出だけ失敗した場合は `warnings[]` に `indicators_failed` が入る (完了画面は境界と試合一覧をそのまま表示する) |

> **help 本文**: 所要時間 (2.8 時間で約 4.5 分 / 944 秒で約 25 秒) と「失敗しても分割結果は失われない」ことを書く。文言は `DetectionParamsPanel.tsx` の `INDICATORS_HELP`。

### §2.2 detecting

**phase**: `running | cancelling | cancelled | completed | error` ([reducers/detecting.ts](../gui/src/screens/reducers/detecting.ts) の `DetectingPhase` / `detectingReducer`)

**store**: detecting screen は Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で **`metadataStore.load(metadata_path)` を `start_detect` resolve 後に 1 回呼ぶ** 動作に切替済。`selectedVideoPath` が null の StateSwitcher dev mode 経路でのみ `loadSample()` にフォールバックする。`appStateStore.navigate('drop' | 'complete')` で遷移し、`selectedVideoPath` は読むのみで mutation しない (drop で確定した path を後段が継承する設計、#465 review C)。

**dirty / silent loss**: 編集対象 metadata が無いため §1.3 silent loss confirm の対象外。ただし [中断] → drop 遷移は確定済み video path を捨てる動線なので、確認 dialog を入れるかは検討事項として残す (Phase 2.5 [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) では未対応、後続で議論)。

**sample mode**: Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で実 CLI 結果への切替が完了し、本画面の `loadSample()` 経路は **`selectedVideoPath` が null の StateSwitcher dev mode 専用フォールバック** に縮退した。プロダクションフロー (drop → detecting) では呼ばれない。

**エラー表示**: §1.5 のうち本画面では現状 **toast を使わず drop へ navigate する暫定挙動**。Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) は CLI stdout streaming への差し替えまでで、`error` phase 時の **toast 通知** は [#614](https://github.com/Idios/kobutachan-allaganeye/issues/614) (panic / error / log 構造化) で `ErrorBoundary` / `ErrorModal` 兼任設計と合わせて実装する。本画面では inline は採用しない (画面が観測フローに専念する設計のため)。

**実装段階**:

- Phase 2 (#464): 80ms × 100 tick = 8s の dummy progress、log は progress 連動の hardcoded 3 行 (実装当時)
- Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) **済**: 実 CLI (`allaganeye detect --progress-format json`) stdout streaming に差し替え、log は CLI 1 行 = 1 entry で逐次 append、最大 80 行で truncate、phase 別に `info` / `done` / `error` / `warn` の kind 色分け。meta 行は `probing` event の ffprobe 結果 (`width × height` / `fps` / `codec` / `duration`) に差し替え。`cancelling → cancelled` は **[中断] で `kill_tracked_processes` を invoke し、走行中の detect (Python CLI + ffmpeg 子) を reap してから確定** する ([#813](https://github.com/Idios/kobutachan-allaganeye/issues/813))。kill インフラ自体は [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) / [#756](https://github.com/Idios/kobutachan-allaganeye/issues/756) (Job Object) で配線済で、#813 は detect cancel path への接続。旧 run の straggler event は `start_detect` が払い出す run id を全 `detect-progress` payload に echo し、listener が現在 run id 以外を無視する fence で遮断する (audit P1-1)
- 関連: [#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) (running 中の `× 閉じる` 確保) は本画面の cancel と同じ `kill_tracked_processes` 経路を共有する

#### §2.2.1 AllaganSigil (回転アニメーション)

| 項目 | 内容 |
| --- | --- |
| 種類 | 装飾 SVG ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `DetectingRunningView` 内 `<AllaganSigil size={84} rotating={phase === 'running'} />`) |
| 状態 | `displayOnly`。phase=`running` のみ回転、それ以外は静止 |
| 遷移トリガー | phase 変化に追従 (props `rotating` の derived value) |
| store mutation | なし |
| 例外 / edge case | アニメーション停止は phase 終端 (cancelled / completed / error) への到達を視覚的に通知する役割。a11y は `role` 未指定 (装飾扱い) |

#### §2.2.2 Header (caption / fileName / meta)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `DetectingRunningView` 内 `styles.header` / `styles.headerText`) |
| 状態 | `displayOnly` |
| 遷移トリガー | なし。`selectedVideoPath` 変化時に再 render (basename を抜き出して表示) |
| store mutation | なし |
| 例外 / edge case | `selectedVideoPath` が null の場合は fileName `'(video)'` フォールバック (parentDir は空文字列で secondary 行非表示)。Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で `meta` 行を `probing` event payload (`width` × `height` / `fps` / `codec` / `duration_s`) から実 ffprobe 結果に差し替え済 (`probing` 受信前の数百 ms は暫定 `phase: …` を表示)。**§1.6 ファイルパス表示の原則に準拠** — `selectedVideoPath` を `splitPath()` で分解、primary `.fileName` (14px) + secondary `.pathSecondary` (parentDir 左側省略) + container `title={selectedVideoPath}` (`data-testid="detecting-path"`、#676) |

#### §2.2.3 progressBadge

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `styles.progressBadge` / `styles.progressNum` / `styles.progressTiming`) |
| 状態 | `displayOnly`。`progress` (0-100) を四捨五入で表示 |
| 遷移トリガー | local state `progress` 変化 (Phase 2 dummy interval、Phase 2.5 で CLI 進捗イベント) |
| store mutation | なし |
| 例外 / edge case | Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で `progressTiming` 行を経過時間 (`fmtElapsed(elapsed)`) と簡易 ETA (`computeEta(percent, elapsed)` の線形外挿、進捗 0% / 100% 付近では非表示) に差し替え済。**#1141: `phase === "indicators"` の間は外挿を使わず CLI の `eta_s` をそのまま表示する**（全体 progress は indicators 帯 97-99% に張り付くため、外挿は時刻に関わらず「残り ~0:01」になる）。`eta_s` 未受信の間は残り時間を出さない |

#### §2.2.4 PhaseRow.Detecting (粗スキャン)

| 項目 | 内容 |
| --- | --- |
| 種類 | progress bar ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `PhaseRow` コンポーネント、`<PhaseRow name="Detecting" …>` = `data-testid="phase-row-detecting"`) |
| 状態 | bar fill: `pending` (pct=0) / `running` (0<pct<100) / `done` (pct≥100) (`PhaseRow` 内の `styles.phaseNamePending` / `phaseNameRunning` / `phaseNameDone` + `barFillDone`)。phase との対応は無く `pct1` (progress × 1.25) のみで決まる |
| 遷移トリガー | `progress` 変化 (Phase 2 dummy、Phase 2.5 で CLI のフェーズ進捗) |
| store mutation | なし |
| 例外 / edge case | Phase 2 では `pct1` が 80% 時点で 100% 完了する見せ方 (粗スキャンは早く終わる演出)。Phase 2.5 で実フェーズに対応する pct 計算に差し替え |

#### §2.2.5 PhaseRow.Refining (精密計測)

| 項目 | 内容 |
| --- | --- |
| 種類 | progress bar ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `PhaseRow` の 2 個目、`<PhaseRow name="Refining" …>` = `data-testid="phase-row-refining"`) |
| 状態 | `pending` / `running` / `done` (§2.2.4 と同じ semantics) |
| 遷移トリガー | `progress` 変化 (Phase 2 dummy では `pct2 = (progress - 40) × 1.67`、progress=40 から開始) |
| store mutation | なし |
| 例外 / edge case | Phase 2 では Detecting 完了相当のタイミング (progress=40) から start。Phase 2.5 で実フェーズ境界に置換 |

#### §2.2.5b PhaseRow.Indicators (KO / ASSIST、#1141)

| 項目 | 内容 |
| --- | --- |
| 種類 | progress bar ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の 3 個目の `PhaseRow`、`<PhaseRow name="Indicators" jp="KO / ASSIST" …>` = `data-testid="phase-row-indicators"`) |
| 状態 | `detectionParams.indicators` が true の run で表示する (**既定 ON**)。OFF の run では非表示 (「待機 0%」のバーを残すと誤解を生むため) |
| 遷移トリガー | CLI の `phase: "indicators"` イベントの **`completed` / `total`（走査済み秒 / 総尺秒）比**で描く（全体 progress から導出しない）。理由: 全体 progress は indicators を 97-99% の狭い帯に圧縮するため段の進みが見えず、キャリブレーション失敗 (`indicators {completed: 0, total: N}` だけで `writing_metadata` に進む) を成功と区別できない。走査後の `writing_metadata` で 100% に揃えるが、走査が始まる前の失敗は 0% のまま残る。`eta_s` はログ行 (§2.2.6) と progressBadge の残り時間 (§2.2.3) の両方に `残り ~mm:ss` として出す |
| store mutation | なし |
| 例外 / edge case | 検出を要求しても走査が走らない (キャリブレーション失敗) 場合も、CLI はキャリブレーション開始時に `phase: "indicators"` の `{completed: 0, total: N}` を 1 行出し、以降の走査イベントを出さずに `writing_metadata` に進む。バーは 0% のまま `done` に至るが、`metadata.json` の `warnings[]` に `indicators_failed` が残り、完了画面は境界を表示する。**検知キャッシュ hit + 既存 metadata に結果があるときは走査を省き**、CLI が `completed == total` の `indicators` イベントを 1 回出すのでバーは即 100% になり、ログに `KO / ASSIST 走査: …` ではなく `KO / ASSIST: 既存の検出結果を再利用しました (N 件)`（人間向け）が出る |

#### §2.2.6 live log

| 項目 | 内容 |
| --- | --- |
| 種類 | append-only display list ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `styles.log`)。`role="log"` + `aria-label="detect log"` で a11y 対応 |
| 状態 | `displayOnly`。Phase 2 は progress 閾値 (0% / 30% / 60%) で 3 行を順次表示する hardcoded 動作 |
| 遷移トリガー | progress 連動 (Phase 2 dummy)。Phase 2.5 で CLI stdout 行を逐次 append |
| store mutation | なし |
| 例外 / edge case | Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で実 CLI stdout 1 行 = 1 entry の append に切替済。`MAX_LOG_LINES = 80` で先頭から truncate、retention は描画にのみ影響し store には永続化しない。phase 別に `info` / `done` / `error` / `warn` の `kind` を CSS class (`logEntryDone` / `logEntryError` / `logEntryWarn`) で色分け (キーワード視認性確保) |

#### §2.2.7 [中断] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `styles.actions` 内 `styles.cancelButton`) |
| 状態 | `idle` (phase=`running`) / `disabled` (phase=`cancelling/cancelled/completed/error`) |
| 遷移トリガー | `onClick` → reducer `CANCEL_CLICKED` (phase=`running → cancelling`)。`cancelling` phase の副作用 effect が `kill_tracked_processes` を invoke (失敗は `console.error` のみ、best-effort) → 完了後に `CANCEL_CONFIRMED` を発火し `cancelling → cancelled` 遷移 ([#813](https://github.com/Idios/kobutachan-allaganeye/issues/813))。kill が in-flight `start_detect` を reap すると Rust 側 `untrack_child` が None を返し `subprocess.cancelled` で reject、reducer が `DETECT_ERROR during cancelling → cancelled` で吸収するため error 画面化しない |
| store mutation | なし (cancelled 検出後の effect で `appStateStore.navigate('drop')` のみ) |
| 例外 / edge case | §1.2 disabled 理由は #587 で実装済み — `DisabledTooltip` が `title="検知実行中のみ中断できます"` を付与する (`disabled={phase !== 'running'}`)。inline hint は主要 CTA でないため無し。`cancelling` 中の連打は disabled で物理的に防止 |

#### §2.2.8 Detecting error view path display (#676)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([DetectingScreen.tsx](../gui/src/screens/DetectingScreen.tsx) の `DetectingErrorView` 内、`data-testid="detecting-error"` + `role="alert"` の error card 内部) |
| 状態 | `displayOnly`。phase=`error` のときのみ render される (error view) |
| 遷移トリガー | なし。`selectedVideoPath` 由来の `displayPath` prop に追従 |
| store mutation | なし |
| 例外 / edge case | **§1.6 ファイルパス表示の原則に準拠** — `selectedVideoPath` を `splitPath()` で分解、primary `.errorFile` (13px / text-bright) + secondary `.pathSecondary` (parentDir 左側省略) + container `title={selectedVideoPath}` (`data-testid="detecting-error-path"`)。`selectedVideoPath` が null の場合は fileName `'(video)'` + secondary 行非表示にフォールバック |

### §2.3 complete

**phase**: 専用 reducer なし。`metadataStore` と `appStateStore.selectedMatchIndex` の組合せで暗黙的に状態を表現する。便宜上の状態名:

- `complete_empty` — `metadata === null` (emptyNote 表示)
- `complete_idle` — metadata あり、操作待機
- `complete_restoring` — RestoreButton が in-flight (`metadataStore.restoring=true`)

**store**: 主に **読み取り** (`metadata` / `selectedMatchIndex` / `selectedVideoPath` / `hasBackup`)。書き込みは `selectMatch` (listItem / BrightnessTimeline 選択)、`openPreviewFor` ([境界を調整] / listItem 双 click)、`navigate` ([全試合書き出し] → `navigate('export')` / [⬦ ミニマップ切抜き] → `navigate('minimap')` / [⬦ KO / ASSIST を検出] → `navigate('indicators')` / [× 閉じる] → `navigate('drop')`)、`metadataStore.clear` ([× 閉じる])、`appStateStore.reset` ([× 閉じる])。`metadataStore.restore` は RestoreButton 経由 (§2.3.4)。

**dirty / silent loss**: §1.3 dirty consume 表に従う。complete 画面で dirty=true (preview から戻った直後等) 状態の consume 経路:

- `[× 閉じる]` → `clear()` + `reset()` + drop: **confirm 必須** (現状未実装、後続で対応)
- 別 match double-click / `[境界を調整]` → preview: **confirm 必須** (現状未実装、後続で対応)
- `[全試合書き出し]` → export: **confirm 必須** (現状未実装、後続で対応)
- `[⬦ ミニマップ切抜き]` → minimap: **confirm 必須** (現状未実装、後続で対応)。ただし minimap 側は切抜き開始時に dirty guard を持ち、dirty=true なら `detectNotice` で「未保存の変更があります。先にプレビューで適用/破棄してください。」と案内して実行を拒否する (§2.6) ため、silent loss は発生しない
- `[元に戻す]` (RestoreButton): 自前で confirm dialog を持つ ([RestoreButton.tsx](../gui/src/components/RestoreButton.tsx) の `confirmMessage` + `confirmFn ?? defaultConfirm`)

**sample mode**: `metadataStore.filePath === null` の sample mode では `[元に戻す]` は `hasBackup=false` で disabled、complete 画面では `SampleModeBanner` を上部 `topBar` 直下に表示する ([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済)。

**エラー表示**: §1.5 inline + toast 併用。complete 画面の主要エラー源は `restoreErrorState` ([RestoreButton.tsx](../gui/src/components/RestoreButton.tsx) の `styles.error` `role="alert"` + `InlineErrorHint`)。global toast 兼任設計は [#614](https://github.com/Idios/kobutachan-allaganeye/issues/614) (panic / error / log 構造化、`ErrorBoundary` / `ErrorModal`) で実装する。

**masked fallback 通知** (`data-testid="complete-masked-fallback-notice"`、`role="status"`、[#944](https://github.com/Idios/kobutachan-allaganeye/issues/944) §D で追加、[#1136](https://github.com/Idios/kobutachan-allaganeye/issues/1136) で文言分岐): `detection_params.masked_fallback_used === true` のときだけ topBar の上に出す (`styles.fallbackNotice`)。同じ `masked_fallback_used=true` でも、詳細設定の検知経路で「マスク録画」を明示選択した場合 (`detection_params.masked === true`) は自動切替ではないので、「選んだのに自動で切り替えた」と読める文言を出さない。両者を `data-detection-path` (`masked-explicit` / `masked-auto`) で区別し、再検知の導線はどちらも CLI ではなく GUI の [詳細設定] の検知経路を指す。

**実装段階**:

- Phase 2 (#464): 試合一覧 / BrightnessTimeline / プレビューサムネイル ([#465](https://github.com/Idios/kobutachan-allaganeye/issues/465) で実 path に切替済) が動作。`brightness` は `sampleBrightness()` の固定波形だった
- Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) **済**: `metadata.brightness_samples?.values` (CLI が Pass 1 から 512 点に間引いて metadata.json に埋め込む `BrightnessSamples` 構造) を優先利用、欠落時のみ `sampleBrightness()` フォールバック
- 後続: 所要列 ([#586](https://github.com/Idios/kobutachan-allaganeye/issues/586))、a11y / polish ([#587](https://github.com/Idios/kobutachan-allaganeye/issues/587))、threshold 連動 ([#588](https://github.com/Idios/kobutachan-allaganeye/issues/588))、§1.3 dirty consume confirm 全経路

#### §2.3.1 statusDot

| 項目 | 内容 |
| --- | --- |
| 種類 | 装飾 (`<div className={styles.statusDot} aria-hidden="true" />`、[CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx)) |
| 状態 | `displayOnly` |
| 遷移トリガー | なし (常時可視) |
| store mutation | なし |
| 例外 / edge case | 常時 gold 点。Phase 2.5 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569)) で「sample mode は別色」「dirty 時は瞬き」等の議論余地あり (本 doc 範囲外、議論時は §1.4 / §1.3 と整合させる) |

#### §2.3.2 sourceBox (caption + filename)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.sourceBox`) |
| 状態 | `displayOnly`。`metadata.source` を full path で表示 |
| 遷移トリガー | `metadata` 変化に追従 |
| store mutation | なし |
| 例外 / edge case | **§1.6 ファイルパス表示の原則に準拠** — `videoSource` (= `selectedVideoPath ?? metadata.source`) を `splitPath()` で分解、primary `.sourceName` (13px / text-bright) + secondary `.pathSecondary` (parentDir 左側省略) + container `title={videoSource}` (`data-testid="complete-path"`、#676)。sample mode 等 `selectedVideoPath` 不在時は `metadata.source` にフォールバックして同一構造で表示 |

#### §2.3.3 stats (試合数 / 総尺)

| 項目 | 内容 |
| --- | --- |
| 種類 | display group ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.stats` = `statLabel` / `statValue` の 3 組: 試合数 / 所要 / 総尺) |
| 状態 | `displayOnly`。`metadata.matches.length` と `metadata.source_duration_display` を表示 |
| 遷移トリガー | `metadata` 変化に追従 |
| store mutation | なし |
| 例外 / edge case | `matches.length === 0` の場合 `0` 表示 (後段の listItem は空、previewPane は非表示 = §2.3.10)。Phase 2.5 で「合計試合長」「FL 比率」等の追加列が議論対象 ([#586](https://github.com/Idios/kobutachan-allaganeye/issues/586))。「試合数」は `post_match: true` の match を**含む** (`matches.length` そのまま、[#891](https://github.com/Idios/kobutachan-allaganeye/issues/891) で意図的仕様と確定) — 一覧 = metadata の透明表示 (誤判定にユーザーが気づける、[#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) 非破壊化設計) の一部で、実効的な書き出し数は export header の `countedMatches` (§2.5.2) が担う分担 |

#### §2.3.4 [元に戻す] button (RestoreButton)

| 項目 | 内容 |
| --- | --- |
| 種類 | button + inline error ([RestoreButton.tsx](../gui/src/components/RestoreButton.tsx) の `RestoreButton`、`styles.button` + `styles.error`) |
| 状態 | `idle` (`hasBackup=true` && `restoring=false` && sample mode でない) / `busy` (`restoring=true`、ラベル `…`) / `disabled` (`hasBackup=false` または `restoring=true` または sample mode (`filePath=null` + metadata あり、#633)) |
| 遷移トリガー | `onClick` → `confirmFn(confirmMessage)` で確認 → OK なら `metadataStore.restore()` (atomic copy `metadata.original.json` → `metadata.json`) → 成功なら `onRestored?` callback |
| store mutation | `metadataStore.restoring` / `metadataStore.restoreErrorState` / `metadataStore.metadata` 再 load (`restore()` が内部で `load()` を呼び、`dirty=false`・`hasBackup` 更新・draft 検出 (`loadDraft`) が連動)。#814 以降は restore 後の reload 失敗を restore 失敗として `restoreErrorState` に反映 |
| 例外 / edge case | confirm キャンセル → 何もしない。restore 失敗 → `restoreErrorState` を inline `role="alert"` で表示。complete 画面では `onRestored` 未指定 (preview 画面は navigate('complete') を渡す)。§1.2 通り disabled 理由は priority 順: `restoring` → `isSample` (理由: 'サンプル動画では保存できません') → `!hasBackup` (理由: 'バックアップが存在しません') で tooltip + inline hint を表示 ([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済) |

#### §2.3.5 [境界を調整] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.adjustButton`、`aria-label="境界を調整"`) |
| 状態 | `idle` (selectedMatch あり) / `disabled` (`!selectedMatch`)。mount 時の auto-select effect が `matches` 先頭を選択するため、実質 `matches=[]` のときのみ disabled |
| 遷移トリガー | `onClick` → `appStateStore.openPreviewFor(selectedMatch.index)` (内部で `selectMatch` + `navigate('preview')`) |
| store mutation | `appStateStore.selectedMatchIndex`, `appStateStore.screen='preview'` |
| 例外 / edge case | §1.3 dirty=true 時の confirm が現状未実装 (canonical: 「未保存の変更があります。破棄して別の試合を開きますか？」)。後続で `if (dirty) confirm(...)` を入れる必要あり。§1.2 disabled 理由は #587 で実装済み — `DisabledTooltip` が `reason="試合が選択されていません"` + inline hint を表示する |

#### §2.3.6 [全試合書き出し] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.exportAllButton` (1 つ目、ラベル `⬦ 全試合書き出し`)) |
| 状態 | `idle` (現状無条件で活性) |
| 遷移トリガー | `onClick` → `navigate('export')` |
| store mutation | `appStateStore.screen='export'` |
| 例外 / edge case | `matches.length === 0` でも活性 (export 画面で空状態を扱う想定)、Phase 2.5 で「試合 0 件のときは disabled + 理由表示」とするかは [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) で議論。§1.3 dirty=true confirm が未実装、後続で実装 (canonical: 「未保存の変更があります。破棄して書き出しへ進みますか？」) |

#### §2.3.7 [× 閉じる] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.closeButton`、`aria-label="閉じる"`) |
| 状態 | `idle` (現状無条件で活性) |
| 遷移トリガー | `onClick` → `handleClose()` ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx)) → `clear()` + `appReset()` + `navigate('drop')` |
| store mutation | `metadataStore` 全 reset、`appStateStore` 全 reset、`appStateStore.screen='drop'` |
| 例外 / edge case | §1.3 dirty=true 時の confirm が未実装。**現状 silent loss する** ([#589](https://github.com/Idios/kobutachan-allaganeye/issues/589) 系の root cause)。canonical: 「未保存の変更があります。破棄してファイル選択へ戻りますか？」を後続で必須実装 |

#### §2.3.8 BrightnessTimeline (match block click)

| 項目 | 内容 |
| --- | --- |
| 種類 | SVG component ([BrightnessTimeline.tsx](../gui/src/components/BrightnessTimeline.tsx))。grid / threshold line / blackout bands / brightness line+fill / match blocks / time axis の合成 |
| 状態 | `displayOnly` (子要素 grid / threshold / blackouts / line / axis) + interactive (match blocks)。match block の visual: `selectedIndex` 一致で opacity=1 + stroke、それ以外で opacity=0.55 |
| 遷移トリガー | match block (`<g>`) `onClick` → `props.onSelectMatch(index)` → `appStateStore.selectMatch(index)` |
| store mutation | `appStateStore.selectedMatchIndex` |
| 例外 / edge case | `threshold` prop は現状 hardcoded default 15、Phase 2.5 ([#588](https://github.com/Idios/kobutachan-allaganeye/issues/588)) で `metadata.detection_params.blackout_threshold` 連動に置換予定。`samples` は Phase 2 で `sampleBrightness()` 固定、Phase 2.5 で実 video の brightness CSV / array に置換 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569))。selectedIndex の同期は listItem (§2.3.9) と双方向 |

#### §2.3.9 試合一覧 listItem (single + double click)

| 項目 | 内容 |
| --- | --- |
| 種類 | `<li>` ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.listItem`、`data-testid="match-row-${index}"`)。MatchThumb / 試合名 + 開始→終了 + duration / typeBadge (FL / ?) を内包 |
| 状態 | `idle` / `active` (selectedMatchIndex 一致時 `listItemActive` クラス + `data-selected="true"`) / `postMatch` (`post_match: true` 時 `listItemPostMatch` クラス (dimmed) + `data-post-match="true"` + badge「試合後」、[#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2) |
| 遷移トリガー | single `onClick` → `selectMatch(index)` (選択のみ) / `onDoubleClick` → `openPreviewFor(index)` (選択 + preview 遷移) |
| store mutation | single click: `appStateStore.selectedMatchIndex` のみ。double click: 加えて `appStateStore.screen='preview'` |
| 例外 / edge case | §1.3 dirty=true 時に別 match を double click すると編集破棄が発生 → confirm 必須 (現状未実装、§2.3.5 [境界を調整] と同等の対応)。listItem 内 typeBadge は表示専用で click 影響なし。`name` は `match.name ?? "MATCH_NNN"` フォールバック ([metadata-spec.md](metadata-spec.md) 編集契約により `name` は GUI 表示専用、metadata.json には書き戻さない)。post_match 行の name も通常行と同じこのフォールバック (専用名は導入しない、[#891](https://github.com/Idios/kobutachan-allaganeye/issues/891)) — 試合でないことの伝達は badge「試合後」+ dimmed + typeBadge が担う |

#### §2.3.10 previewPane (display)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.previewPane`)。MatchThumb (large) + `styles.previewPlayOverlay` + `styles.previewMeta` (title + 開始 / 終了 / 長さ / 分類) |
| 状態 | `displayOnly` (selectedMatch 存在時のみ render、`!selectedMatch` で section 全体非表示) |
| 遷移トリガー | `selectedMatch` 変化に追従 (selectMatch / openPreviewFor / 1-match auto-select 経由) |
| store mutation | なし |
| 例外 / edge case | previewPlayOverlay は装飾のみで現状クリック無効 (preview 画面遷移は §2.3.5 / §2.3.9 経由)、Phase 2.5 で「サムネクリック → preview」を追加するかは [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) / [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) で議論。pane の右下に存在した `[境界を調整]` ボタンは [#464](https://github.com/Idios/kobutachan-allaganeye/issues/464) review でトップアクションバーに移動済み (短い viewport で fold 下に隠れるため) |

#### §2.3.11 emptyNote

| 項目 | 内容 |
| --- | --- |
| 種類 | display ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.emptyNote` early-return ブロック) |
| 状態 | `complete_empty` のみ表示 (`metadata === null`)。`loadErrorState === null` 時は文言 `'No metadata. Run detect first.'`、`loadErrorState !== null` 時は `role="alert"` で load 失敗の message + hint を表示 ([#814](https://github.com/Idios/kobutachan-allaganeye/issues/814)、`data-testid="complete-load-error"`) |
| 遷移トリガー | `metadata` が null になった瞬間 (clear / 起動直後 / load 失敗後) |
| store mutation | なし |
| 例外 / edge case | 通常フロー (drop → detecting → complete) では到達しない (detecting 完了で `loadSample()` が必ず呼ばれる)。dev 用 StateSwitcher で複数 screen を試行する場合や、Phase 2.5 で `clear()` 経由で意図的に表示する経路が増えた場合の文言 / アクションリンク ([参照…] への戻り) は [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) で議論。[#814](https://github.com/Idios/kobutachan-allaganeye/issues/814): detect 完了後の load 失敗は DetectingScreen が専用 error view (§2.2 detecting error) へルーティングするため通常はそちらで表示されるが、restore reload 失敗等で complete に load 失敗状態が残る経路の保険として本 emptyNote も `loadErrorState` を表示する (P2-13 連鎖の二重防御) |

#### §2.3.12 [⬦ ミニマップ切抜き] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.exportAllButton` (2 つ目)、`aria-label="ミニマップ切抜き"`)。`styles.actions` 内で `[⬦ 全試合書き出し]` (§2.3.6) と `[× 閉じる]` (§2.3.7) の間に配置 |
| 状態 | `idle` (`metadata.matches.length > 0`) / `disabled` (`metadata.matches.length === 0`)。disabled 時は `DisabledTooltip` (`inlineHint`) で理由 `試合が検出されていません。先に動画を検出してください` を出す (§1.2) |
| 遷移トリガー | `onClick` → `navigate('minimap')` (§2.6 minimap 画面へ) |
| store mutation | `appStateStore.screen='minimap'` |
| 例外 / edge case | [#893](https://github.com/Idios/kobutachan-allaganeye/issues/893) で追加。complete → minimap の入口は本 button と export 画面の `[⬦ ミニマップ切抜きへ]` (§2.5.17) の 2 経路で、どちらも `navigate('minimap')` のみを行い metadata は触らない。§1.3 dirty=true 時の confirm は未実装だが、minimap 側が切抜き開始時に dirty guard で実行拒否する (§2.6 の `handleStartCrop`) ため silent loss は起きない |

#### §2.3.13 [⬦ KO / ASSIST を検出] button (#1106 Phase 2)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.exportAllButton` (3 つ目)、`aria-label="KO / ASSIST を検出"`)。`[⬦ ミニマップ切抜き]` (§2.3.12) の直後、`[× 閉じる]` (§2.3.7) の前に配置 |
| 状態 | `idle` (`metadata.matches.length > 0`) / `disabled` (`metadata.matches.length === 0`)。disabled 時は `DisabledTooltip` (`inlineHint`) で §2.3.12 と同じ理由を出す (§1.2) |
| 遷移トリガー | `onClick` → `navigate('indicators')` (§2.7 indicators 画面へ) |
| store mutation | `appStateStore.screen='indicators'` |
| 例外 / edge case | キャリブレーションが試合区間内のフレームで行われる (戦意値ゲージは試合中しか出ない) ため、試合 0 件では実行できない → §2.3.12 と同じ disabled 条件・同じ理由表示 |

#### §2.3.14 [⬦ クリップ切り抜き] button (#1131 Phase B2)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([CompleteScreen.tsx](../gui/src/screens/CompleteScreen.tsx) の `styles.exportAllButton`、`aria-label="クリップ切り抜き"`)。§2.3.13 の直後、`[× 閉じる]` (§2.3.7) の前に配置 |
| 状態 | `idle` (`metadata.matches.length > 0`) / `disabled` (`metadata.matches.length === 0`)。disabled 時は `DisabledTooltip` (`inlineHint`) で §2.3.12 と同じ理由を出す (§1.2) |
| 遷移トリガー | `onClick` → `navigate('clips')` (§2.8 clips 画面へ) |
| store mutation | `appStateStore.screen='clips'` |
| 例外 / edge case | **`events[]` の有無では disabled にしない** (未検出 / OFF / 失敗の理由は遷移先の §2.8.0 が案内し、そこから検出へ戻れる)。disabled 条件は試合 0 件のみ (§2.3.13 と同じ) |

### §2.4 preview

**phase**: 専用 reducer なし。便宜上の状態名 ([ui-architecture.md](ui-architecture.md) §preview の mermaid に対応):

- `preview_empty` — `match` が見つからない (`emptyNote` 表示)
- `preview_idle` — match あり、操作待機
- `preview_applying` — `metadataStore.applying=true` ([適用] in-flight)
- `preview_applyError` — `metadataStore.applyError !== null`
- `preview_restoring` — `metadataStore.restoring=true` (RestoreButton in-flight)

これらは `metadataStore` のフィールド合成で表現され、追加 reducer は持たない。

**[ui-architecture.md](ui-architecture.md) §preview mermaid との対応**:

- mermaid 図 ([ui-architecture.md](ui-architecture.md) §preview) は画面レベルの遷移を `preview_idle / preview_applying / preview_applyError / preview_restoring / preview_restoreError` の 5 状態で記述する
- 本節は **(差異 1)** `preview_empty` を画面 entry 時の特殊状態として明示 (mermaid では entry 経路として暗黙、§2.4.15 emptyNote と対応)
- **(差異 2)** `preview_restoreError` を §2.4 ヘッダから除外 (RestoreButton 共通 component 内のエラー表示として §2.3.4 / §2.4.13 で扱う。§2.4 ヘッダは preview 画面レベル状態のみ列挙)
- 両者は意図的な分担であり矛盾ではない。後続 §3 (相互リンク + クロスリファレンス) で全画面の状態名と mermaid の対応関係を一括整理する

**editing**: 編集対象パネルを示す local state `editing: 'start' | 'end'` ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `const [editing, setEditing]`)。`editing` で `currentT` / [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `commitCurrentT` / `activeVideoRef` が分岐し、stepRow / keyboard / FrameStrip の操作対象を決める。`editing` は phase とは独立で、画面マウント中は常に `'start' | 'end'` のいずれか。

**store**: 読み書きは `metadataStore` の `metadata`, `dirty`, `applying`, `applyError`, `filePath`, `updateMatch`, `apply`, `discardEdits` と `appStateStore` の `selectedMatchIndex`, `navigate`, `selectedVideoPath`。書き込み経路は `updateMatch` (matchName / startT / endT は debounce 200ms で coalesce、matchType は §1.1 例外で即時 commit) / `apply` ([適用]) / `discardEdits` (back / export confirm OK で最後の persisted 状態へ revert) / `RestoreButton.restore` (§2.4.13) / `navigate` (back / export / RestoreButton 成功) のみ。

**dirty / silent loss**: §1.3 に従い `handleBack` / `handleExport` が `if (dirty) confirm(...)` → OK で `discardEdits()` 後 `navigate(...)` を実装 ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `handleBack` / `handleExport` → 共通 `confirmAndNavigate`)。各 input は §1.1 準拠で onChange → debounce 200ms → `updateMatch` → store dirty 即時反映。confirm 直前に `flushUpdate()` でタイマー残を即時 commit するため、`useMetadataStore.getState().dirty` の判定が常に最新の編集を反映する (#589 で確立)。

**sample mode**: `metadataStore.filePath === null` で sample 扱い。[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で全面 read-only 化を実装: 編集 input (matchName / matchType / startT / endT / TC) はすべて disabled、[適用] は `applying → isSample → !filePath` の priority 順で disabled + inline hint 「サンプル動画では保存できません」、上部に `SampleModeBanner` を常時表示。サンプル状態で `discardEdits()` を辿った場合は `loadSample()` で fixture に戻す (#589 で実装済)。

**エラー表示**: §1.5 inline + toast 併用。preview 画面の主要エラー源:

- `applyError` → inline `role="alert"` 表示済み ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.applyError`)
- `restoreError` → RestoreButton 内 inline `role="alert"` 表示済み (§2.3.4 と共通)
- `videoError` (register_video 失敗) → Pane 内 inline `role="alert"` 表示済み ([TimecodePane.tsx](../gui/src/components/TimecodePane.tsx) の `TimecodePane` 内 `styles.paneVideoError`、#1139 で PreviewScreen から共通部品へ移設)

global toast への昇格は Phase 2.5 / [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) で complete 画面と統一する。

**実装段階**:

- 現状 (Phase 3 = [#465](https://github.com/Idios/kobutachan-allaganeye/issues/465) + [#589](https://github.com/Idios/kobutachan-allaganeye/issues/589) 完了): `<video>` + axum 配信、`requestVideoFrameCallback` ベースのフレームシーク、ffmpeg サムネキャッシュ、キーボードショートカット ←→ 1s / Shift 10s / Alt 1F / Space 再生、TC HH:MM:SS.FF 入力、frame-grid snap、source_fps 連動 (60/120/240)、§1.1 / §1.3 準拠の state mutation flow + dirty consume confirm が完成
- [#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で §1.4 sample mode 全面 read-only (上部 `SampleModeBanner` + 編集 input disabled + 主要 CTA disabled + inline hint) を全画面 (complete §2.3 + preview §2.4 + export §2.5) 一括実装済。§1.2 準拠の disabled 理由表示も各部品節に記載のとおり実装済
- ffmpeg 中断保護 ([#523](https://github.com/Idios/kobutachan-allaganeye/issues/523)): preview では subprocess を持たない (axum 直接配信、サムネは短命) ため、本画面は対象外

#### §2.4.1 [◀ 一覧へ] back button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.backButton`) |
| 状態 | `idle` (常時活性) |
| 遷移トリガー | `onClick` → `handleBack()` ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx)) → `flushUpdate()` で debounce 残を即時 commit → `if (useMetadataStore.getState().dirty) confirm('未保存の変更があります。破棄して一覧へ戻りますか？')` → OK で `discardEdits()` 後 `navigate('complete')`、cancel で preview 残留 |
| store mutation | confirm OK 経路では `metadataStore.metadata` (load 経由で persisted 状態へ revert)、`metadataStore.dirty=false`、`metadataStore.draft.json` clear、`appStateStore.screen='complete'` (discardEdits 完了後)。dirty=false 経路は `appStateStore.screen='complete'` のみ |
| 例外 / edge case | sample mode (filePath==null) では `discardEdits` が `loadSample()` 経路で fixture に戻す (load 経由ではない)。confirm cancel 時は flush だけ走り、編集は store に残ったまま (dirty=true 維持)。文言は §1.3 canonical に統一済 (#589) |

#### §2.4.2 match name input

| 項目 | 内容 |
| --- | --- |
| 種類 | text input ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.nameInput`、`aria-label="match name"`) |
| 状態 | `idle` / `disabled` (sample mode: `isSample=true` で disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済 → §1.4) |
| 遷移トリガー | `onChange` → local `setMatchName(value)` → schedule effect が pendingPatchRef に `{ name }` を merge → 200ms 後に `updateMatch(match.index, pendingPatch)` を 1 回 commit (§1.1 準拠、debounce で連打を coalesce) |
| store mutation | debounce 完了時 `metadataStore.metadata.matches[i].name`、`metadataStore.dirty=true`、`metadataStore.draft.json` (#517 auto-save、別 debounce 500ms) |
| 例外 / edge case | `name` は metadata.json には書き戻されず GUI 表示専用 ([metadata-spec.md](metadata-spec.md))、placeholder は `match_NNN` フォールバック。空文字許容 (placeholder 表示)。`flushUpdate()` (handleApply / handleBack / handleExport / unmount) で残タイマーを即時実行。`post_match: true` の match を編集中は nameRow 右端に badge「試合後」(`data-testid="post-match-badge"`) を表示する ([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2、表示専用) |

#### §2.4.3 type select

| 項目 | 内容 |
| --- | --- |
| 種類 | `<select>` ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.typeSelect`、`aria-label="match type"`)。option: `fl_match` / `unknown` / `skip` |
| 状態 | `idle` / `disabled` (sample mode: `isSample=true` で disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済 → §1.4) |
| 遷移トリガー | `onChange` → local `setMatchType(value)` + `flushUpdate()` で先行 debounce を flush + `updateMatch(match.index, { type_override: value })` を **即時 commit** (§1.1 例外、単一選択型は debounce しない) |
| store mutation | 即時 `metadataStore.metadata.matches[i].type_override`、`metadataStore.dirty=true`、`metadataStore.draft.json` (#517 auto-save 500ms debounce) |
| 例外 / edge case | `skip` は normalizeForPersistence で metadata.json に書き戻されない GUI ローカル情報 ([metadata-spec.md](metadata-spec.md) 編集契約)。即時 commit のためタイピング途中の中間状態は持たず、ユーザーが選んだ瞬間に dirty バッジが点く |

#### §2.4.4 Pane button (activate IN / OUT)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([TimecodePane.tsx](../gui/src/components/TimecodePane.tsx) の `TimecodePane` component root、`styles.pane` + `data-pane="in\|out"`)。IN (start) / OUT (end) の 2 個。`aria-pressed={active}`。試合境界 (§2.4) とクリップ範囲 (§2.4.18) で同じ部品を使う (#1139) |
| 状態 | `inactive` / `active` (`editing === 'start'` で IN、`'end'` で OUT) |
| 遷移トリガー | `onClick` → `props.onActivate()` → `setEditing('start' \| 'end')` |
| store mutation | なし (local state) |
| 例外 / edge case | inactive Pane の video / tcInput クリックは `onActivate()` を呼んだ後に play/pause / TC 編集に進む 2 段経路 (§2.4.5 / §2.4.6 で詳述)。`active` 切替で `currentT` / [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `commitCurrentT` / `activeVideoRef` の参照が IN/OUT 間で切り替わる |

#### §2.4.5 Pane.video (`<video>`)

| 項目 | 内容 |
| --- | --- |
| 種類 | `<video>` ([TimecodePane.tsx](../gui/src/components/TimecodePane.tsx) の `TimecodePane` 内 `styles.paneVideoEl`、`aria-label="${label} video"`)。axum 配信 URL を `src` に持つ HTML5 player、`controls={false}` |
| 状態 | `loading` (videoUrl null && videoError null → `loading video…` 表示) / `error` (videoError あり → inline `role="alert"`) / `paused` (default、currentTime ↔ startT/endT 双方向同期) / `playing` (`onTimeUpdate` で startT/endT を currentTime に追従) |
| 遷移トリガー | `onClick` → stopPropagation。inactive なら `onActivate()` のみ、active なら `play()` / `pause()` toggle。`onTimeUpdate` (playing 時のみ) → `onTChange(v.currentTime)` で local state に sync |
| store mutation | なし。local state `setStartT` / `setEndT` を介して TC を更新 (debounce 経由で 200ms 後に store dirty へ反映、§2.4.6 と同じ機構) |
| 例外 / edge case | paused 中のみ state→video の seek effect ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `inVideoRef` / `outVideoRef` を `v.paused` guard 付きで seek する `useEffect`)。`v.paused` guard なしだと再生中の onTimeUpdate → setStartT → effect → backward seek の loop で再生がガタつく。Space キーでも再生 / 停止可 (global keyboard handler、§2.4.7 注記)。loading / error 時は `<video>` 自体が render されないため click / keyboard はパススルー |

#### §2.4.6 Pane.tcInput (TC manual entry)

| 項目 | 内容 |
| --- | --- |
| 種類 | text input ([TimecodePane.tsx](../gui/src/components/TimecodePane.tsx) の `TimecodePane` 内 `styles.tcInput`、`aria-label="${label} timecode"`)。`H:MM:SS.FF` 形式 (FF は frame portion、`source_fps` 連動) |
| 状態 | `idle` / `disabled` (sample mode: `isSample=true` で disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済 → §1.4) |
| 遷移トリガー | `onChange` → `parseTimecode(value, fps)` → 解析成功時 `onTChange(parsed)` (= local `setStartT` / `setEndT`) → schedule effect が pendingPatchRef に `{ edited: { start_time, end_time } }` を merge → 200ms 後に `updateMatch` を 1 回 commit (§1.1 準拠)。`onClick` → stopPropagation で Pane の activate を抑止 |
| store mutation | debounce 完了時 `metadataStore.metadata.matches[i].edited.start_time/end_time`、`dirty=true`、`draft.json` (#517 別 debounce 500ms) |
| 例外 / edge case | `parseTimecode` が null を返す (malformed input) 場合は何もしない (input value は ユーザー編集中の状態を維持)。表示は `fmtPreciseTime(t, fps)` で常に正規化された TC を出すため、playback 中はフレーム単位で値が動く。frame portion は `parseInt(f, 10) / fps` で 60/120/240 fps に対応 |

#### §2.4.7 stepRow buttons (×6)

| 項目 | 内容 |
| --- | --- |
| 種類 | button × 6 ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.stepRow` 内 `styles.stepButton`)。`-10s / -1s / -1F / +1F / +1s / +10s`。`title="<label> (<key hint>)"` で keyboard 等価操作明示、`aria-label="nudge <label>"` |
| 状態 | `idle` / `disabled` (sample mode: `isSample=true` で disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済 → §1.4) |
| 遷移トリガー | `onClick` → frame ボタンは `nudgeFrame(±1)` (frame-grid snap)、秒 ボタンは `nudge(±1 \| ±10)` (累積) → 内部で [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `commitCurrentT` → schedule effect 経由で 200ms 後に `updateMatch({ edited })` commit |
| store mutation | debounce 完了時 `metadataStore.metadata.matches[i].edited.start_time/end_time`、`dirty=true` |
| 例外 / edge case | global keyboard ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `handleKey`) が ←/→/Shift+←→/Alt+←→ に同等の `nudge` / `nudgeFrame` を割り当てる。INPUT/TEXTAREA/SELECT に focus 中はキーボードを `return` で吸わない (TC input への入力を妨げない)。frame-grid snap は IEEE 754 丸め誤差で `t + 1/fps` の frame portion が advance しないケースを回避するため frame 番号ベースで step (例: 2438.75 + 1/120 → frame .90 のままバグ) |

#### §2.4.8 keyHint display

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([KeyboardHints.tsx](../gui/src/components/KeyboardHints.tsx) の `KeyboardHints`、CSS は `KeyboardHints.module.css` の `styles.keyHint`)。`role="note"` + `aria-label="keyboard shortcuts"`、`<kbd>` で各キー表示。試合境界エディタとクリップ範囲の調整画面 (§2.4.18) で共通 (#1139) |
| 状態 | `displayOnly` |
| 遷移トリガー | なし (常時可視) |
| store mutation | なし |
| 例外 / edge case | stepRow / global keyboard handler の操作可能性を初学者にも提示する役割。Phase 2.5 で `←/→ ⌥ Shift Space` を OS (mac/win) 別表記に切り替えるかは [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) a11y/polish で議論 |

#### §2.4.9 FrameStrip

| 項目 | 内容 |
| --- | --- |
| 種類 | sub-component ([FrameStrip.tsx](../gui/src/components/FrameStrip.tsx)、PreviewScreen の `styles.strip` 内に配置)。±3s 範囲、12 frames @ 0.5s 間隔、現境界中心の thumb 列 + #645 で **brightness overlay** (SVG semi-transparent、`pointer-events: none` で thumbnail click を阻害しない) を追加 |
| 状態 | `displayOnly` (frame の sample) + interactive (frame click)。`brightness overlay` は thumb 上に半透明 SVG layer を重ねる: 輝度波形 (gold) / 閾値線 (red dashed) / blackout band (cyan)。 sample mode: thumb click は no-op (isSample=true で `onSelectFrame` を呼ばない、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) → §1.4)。brightness data は currentT ±3s で `extract_brightness_window` invoke (200ms debounce、currentT 変動に追従) |
| 遷移トリガー | thumb `onClick` → `props.onSelectFrame(t)` → [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `commitCurrentT` → schedule effect 経由で 200ms 後に `updateMatch({ edited })` commit。brightness fetch は currentT / videoSource / isSample / match.index 変更で再発火 (200ms debounce) |
| store mutation | debounce 完了時 `metadataStore.metadata.matches[i].edited.start_time/end_time`、`dirty=true`。brightness overlay は store mutation なし (PreviewScreen 内 local state、`brightnessWindow` / `overlayError`) |
| 例外 / edge case | `editing` で `inThumbs` / `outThumbs` を切替表示。thumbs の生成は ffmpeg `generate_match_thumbnails` (Rust 経由)。契約: その側の境界が (200ms debounce 後に store へ commit されて) 変わったら、移動量によらず再取得する。閾値を設けないのは、セル時刻 (編集中の currentT から計算) と画像 (許容差なしで最も近いサムネ) が、閾値を入れると最大約 0.5 秒ずれるため。現実装の副作用 (契約ではない): 選択中の試合データの commit (名前・種別・反対側の境界を含む) ごとに IN / OUT 両方を invoke し、動いていない側はキャッシュに当たって ffmpeg を起動せず、動いた側は 12 枚を作り直す。失敗時は空配列 (UI は空 strip 表示)、エラー文言は出さない (#465 設計判断)。brightness overlay は data なし or fetch 失敗時に SVG 自体が render されない (back-compat、優雅な degrade); fetch 失敗時は inline 診断メッセージを strip 直下に表示 (`toErrorState(e)` → `overlayState.message` + `<InlineErrorHint hint={overlayState.hint} />`)。sample mode (`filePath===null`) は invoke せず `buildLocalBrightness(currentT, 3, 10).map(s => s.b)` で synthetic 波形 |

#### §2.4.10 [適用] primary button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.primaryButton`)。`aria-label="apply"` |
| 状態 | `idle` (`!applying && !isSample && filePath !== null && boundaryValid`) / `applying` (label = `'適用中…'`) / `disabled` (priority: `applying` → `isSample` → `!filePath` → `!boundaryValid` (`end <= start`)) |
| 遷移トリガー | `onClick` → `handleApply()` ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx)) → `flushUpdate()` で残 debounce を即時 commit → `filePath` がある場合のみ `apply()` を await。debounce 経路で既に store の dirty 編集が立っている前提で、handleApply は二重 commit を行わない (§1.1 #589 修正で確立) |
| store mutation | `metadataStore.applying`、`metadataStore.applyError`、`metadataStore.loadedMtimeMs` (apply 成功時)、`metadataStore.dirty=false` (apply 完了)、`metadataStore.hasBackup` (`refreshBackupStatus`)、`metadataStore.metadata.draft.json` clear ([#517](https://github.com/Idios/kobutachan-allaganeye/issues/517) draft auto-save 連携)。matches 編集自体は debounce 経路で既に commit 済 |
| 例外 / edge case | sample mode (`isSample=true`) では disabled + tooltip 「サンプル動画では保存できません」 + inline hint を同時表示 ([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で §1.2 準拠実装済)。conflict 時は ConflictModal ([metadata-spec.md](metadata-spec.md) §排他管理) が global で表示される (本画面では特段の追加処理なし)。[#814](https://github.com/Idios/kobutachan-allaganeye/issues/814): `boundaryValid = isBoundaryValid(startT, endT)` (`end > start`) でない時も disabled + inline hint「終了 (OUT) は開始 (IN) より後にしてください」。境界編集 (nudge / frame step / FrameStrip / TC 入力 / playback) は `commitStart` / `commitEnd` で相互クランプし `startT < endT (1 フレーム以上の gap)` を維持、`apply()` は store `runApply` が apply 直前に全 match の `end > start` を強制し違反時は `apply_changes` を invoke せず `applyErrorState` (code `validation.boundary_invalid`) を set、Rust `apply_changes_sync` も同 guard を持つ多層防御 (read は zod `end >= start` で寛容、write は厳格で OUT<IN による metadata.json 破損 = P1-2 を防ぐ) |

#### §2.4.11 dirty indicator

| 項目 | 内容 |
| --- | --- |
| 種類 | display badge ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.dirty`)。`● 未保存の変更` 文言 |
| 状態 | `displayOnly`。`dirty=true` のみ render |
| 遷移トリガー | `metadataStore.dirty` 変化に追従 |
| store mutation | なし |
| 例外 / edge case | §1.1 準拠の debounce で onChange の ~200ms 後 (matchType は即時) に dirty=true へ flip し、編集中バッジが表示される (#589 修正で実現)。apply 完了で false に戻る |

#### §2.4.12 applyError inline

| 項目 | 内容 |
| --- | --- |
| 種類 | inline error ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.applyError` + `styles.applyErrorHint`)。`role="alert"` |
| 状態 | `displayOnly`。`applyError !== null` のみ render |
| 遷移トリガー | `metadataStore.applyError` 変化に追従 (apply 失敗で set、次の apply 試行で clear) |
| store mutation | なし |
| 例外 / edge case | dismiss UI 未実装 (再 apply で消える設計)、conflict は別経路 (ConflictModal) のため本 inline には出ない。Phase 2.5 で global toast への昇格 ([#569](https://github.com/Idios/kobutachan-allaganeye/issues/569))、文言の §1.5 行動指針化 (canonical: 「保存に失敗しました。<原因>。<次の行動>」) を実装 |

#### §2.4.13 [元に戻す] (RestoreButton)

| 項目 | 内容 |
| --- | --- |
| 種類 | RestoreButton 共通 component ([RestoreButton.tsx](../gui/src/components/RestoreButton.tsx))。配置は [PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.actionsRow` 内。`onRestored={() => navigate('complete')}` で復元成功後に complete へ戻る |
| 状態 | §2.3.4 と共通 (`idle` / `busy` / `disabled`) |
| 遷移トリガー | confirm → `restore()` → 成功で `onRestored` callback → `navigate('complete')` |
| store mutation | §2.3.4 と共通。preview 画面では navigate('complete') が追加発火 |
| 例外 / edge case | restore はディスク上の `metadata.json` を上書きするため、画面遷移を伴わずに preview に留まると編集中の local state (startT / endT 等) が新しい match と矛盾する。これを回避するため preview からは `onRestored` で必ず complete に戻す設計 (§2.3.4 では callback 未指定で同画面に留まる)。§1.2 disabled 理由 tooltip / inline hint (priority: `restoring` → `isSample` → `!hasBackup`) は §2.3.4 と共通の実装で [#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) 対応済 |

#### §2.4.14 [書き出し] secondary button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.secondaryButton`) |
| 状態 | `idle` (常時活性) |
| 遷移トリガー | `onClick` → `handleExport()` ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx)) → `flushUpdate()` で debounce 残を即時 commit → `if (useMetadataStore.getState().dirty) confirm('未保存の変更があります。破棄して書き出しへ進みますか？')` → OK で `discardEdits()` 後 `navigate('export')`、cancel で preview 残留 |
| store mutation | confirm OK 経路では §2.4.1 と同じく load 経由 revert + dirty=false + draft clear、`appStateStore.screen='export'` (discardEdits 完了後)。dirty=false 経路は `appStateStore.screen='export'` のみ |
| 例外 / edge case | §2.4.1 と同形状 (sample mode discardEdits は loadSample 経路 / cancel で flush のみ + dirty 維持)。文言は §1.3 canonical 統一済 (#589) |

#### §2.4.15 emptyNote

| 項目 | 内容 |
| --- | --- |
| 種類 | display ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.emptyNote` early-return ブロック)。文言: `'No match selected.'` |
| 状態 | `preview_empty` のみ表示 (`match` が見つからない、つまり `selectedMatchIndex` が `metadata.matches` のどれとも一致しない) |
| 遷移トリガー | `selectedMatchIndex` または `metadata.matches` 変化で `match` が解決できなくなった時 |
| store mutation | なし |
| 例外 / edge case | 通常フロー (complete から double-click / [境界を調整]) では到達しない。dev StateSwitcher で preview に直接遷移したり、apply 後 matches 配列が変動して selectedMatchIndex が消えた場合に表示。文言と「complete へ戻る」リンクは [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) a11y/polish で議論 |

#### §2.4.16 header path display (#676)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([PreviewScreen.tsx](../gui/src/screens/PreviewScreen.tsx) の `styles.headerInfo` 内、`styles.caption` の上、`data-testid="preview-path"`) |
| 状態 | `displayOnly`。`videoSource` 不在 (sample mode 等で `selectedVideoPath` も `metadata.source` も null) のとき非 render |
| 遷移トリガー | `videoSource` (= `selectedVideoPath ?? metadata?.source ?? null`) 変化に追従 |
| store mutation | なし |
| 例外 / edge case | **§1.6 ファイルパス表示の原則に準拠** — `videoSource` を `splitPath()` で分解、primary `.headerFileName` (13px / text-bright、PreviewScreen.module.css 新設) + secondary `.pathSecondary` (parentDir 左側省略) + container `title={videoSource}` (`data-testid="preview-path"`、#676)。`videoSource === null` で領域全体を非表示 (条件付き render) |

#### §2.4.17 pendingSeekSeconds の消費 (#1106 Phase 2)

| 項目 | 内容 |
| --- | --- |
| 種類 | 画面描画を持たない one-shot 副作用 (`useEffect`)。IndicatorsScreen (§2.7) からのシーク引き渡し |
| 状態 | `appStateStore.pendingSeekSeconds` が `number` のとき未消費、`null` のとき待機なし |
| 遷移トリガー | マウント直後 / `videoUrl` 解決時に 1 回だけ実行: `inVideoRef.current.currentTime = pendingSeekSeconds` → `setPendingSeekSeconds(null)`。`register_video` 未解決の間は待機し、登録失敗 (`videoError`) 時はシークせず消費だけする |
| store mutation | `appStateStore.setPendingSeekSeconds(null)` (§1.1 の例外: match 編集ではないため `metadataStore` は触らない) |
| 例外 / edge case | **IN / OUT の編集バッファ (`startT` / `endT`) には触らない**。値から `currentTime` を再同期する既存 effect は deps 不変なら走らないため、境界も dirty も動かない。§2.4.5 の再生中 sync は `paused` 中のみ `t → currentTime` を書くので、シーク後の TC 表示は境界のまま (「その瞬間を見る」専用)。**クリップ範囲の調整画面 (§2.4.18) が描画されている間は消費だけする**: その画面が自前で IN を clip の先頭へシークするため、値を持ち越すと境界エディタに戻ったときに古い位置へ飛ぶ (#1139) |

#### §2.4.18 クリップ範囲の調整画面 (ClipRangeView、#1139 / #1156)

| 項目 | 内容 |
| --- | --- |
| 種類 | PreviewScreen の**画面状態の差し替え** (`data-testid="clip-range-view"`)。`appStateStore.clipRange.matchIndex` が開いている試合と一致するとき、試合境界エディタの代わりに早期 return で描画する。動画ペインと TC 入力は共通部品 `TimecodePane` を流用。**2 セクション構成** (`映像と操作対象 ⸱ VIEW` / `結果 ⸱ RESULT`)。端ごとに「ペイン + nudge」を 1 列にまとめ、右の余白 300px に結果ブロックを置く（幅 1200px 以下では結果が下段に回る） |
| 状態 | `clipRange.start` / `end` を local state の初期値にし、編集中は local state だけが動く（`metadata.events` は [保存] まで触らない）。**nudge は端ごとの行見出し `IN (開始)` / `OUT (終了)` で束縛**され、行のボタンはその端だけを動かす（±10s / ±1s / ±0.1s）。**操作対象** (←→ が効く端) は `● 操作対象: IN (開始)` の行に文字で出て、ペインのクリック / TC 入力のフォーカスで切り替わる。マウント直後の IN ペインは **クリップ IN**（= TC と同時刻）にシークし、イベントの発生時刻は `イベント発生 H:MM:SS.FF` の静的な行で示す（#1156 で #1139 の「イベント開始へシーク」を置換） |
| 遷移トリガー | TC 入力 / 行ごとの nudge（IN は `OUT - 0.01` で止まり追い越さない）/ **キーボード**: `←` `→` = active な端を ±1s、`Shift` = ±10s、`Alt` = ±1 frame、`Space` = active ペインの再生 / 停止（境界エディタ §2.4.7 と同じ割当）/ [自動範囲に戻す] = local を `clipRange.baseline` へ / [⬦ この範囲を保存] → `setEventClipRange(position, {start, end})` + `apply()`（ハイライト単位 `clipRange.scopePositions` があるときは、その全 position の既存手動範囲を新しい範囲へまとめて付け替え、baseline 一致ならまとめて削除する。`scopePositions` は「手動範囲を持つイベント全部」と「保存先 1 件」）。**初期値は手動範囲があれば保存済みの範囲で開き、上位 N 表示は行の書き出し区間（包絡）で開く（ae-eval4 N2 / ae-eval5 M2）**。**変更がないとき（手動範囲がなく baseline と同じときを除く）は [保存] を無効化し、無編集保存で範囲が変わらない**。上位 N 表示では保存後に `clipRange.planned`（切り抜き対象の計画区間）も保存した区間へ更新する / [保存せず戻る]・[◀ クリップ一覧へ] → `navigate('clips')` |
| store mutation | `metadataStore.setEventClipRange` (`events[position-1].clip_start` / `clip_end` を書いて `dirty`) + `apply()`、`appStateStore.setClipRange` |
| 例外 / edge case | 試合境界のエディタとは **状態を共有しない**（部品だけ共有）。`clipRange` が `null` で直接来たときは「クリップ範囲が選択されていません」+ [◀ クリップ一覧へ]。`position === null` は TC / nudge / 保存を無効（`clip-range-unlinked`）だが**再生は許可**（値を変える経路が無い）。sample mode (`filePath === null`) は read-only。`events[position-1]` に `clip_start` があるときは結果行に `手動指定` タグ（`clip-range-manual`）。時刻表示は TC が `fmtPreciseTime`（`H:MM:SS.FF`、**FF = フレーム番号**）で結果行が `fmtClockTenths`（`HH:MM:SS.d`、0.1 秒精度）。`clipRange.planned` があるときは「切り抜き対象の計画区間」を注記する（`clip-range-planned`）。 |
| 結果ブロック (#1156) | `クリップ N.N 秒 HH:MM:SS.d → HH:MM:SS.d` / `自動範囲 …`（`clipRange.baseline` があるときだけ）/ `差 長さ ±N.N 秒（開始 ±N.N 秒 / 終了 ±N.N 秒）` / `近接 N 件の共通範囲。手動で保存するとこのイベントは分離されます。`（`baseline.bundled > 1` のときだけ。上位 N 表示 `scope: 'highlight'` では「このハイライトのクリップを置き換えます（手動範囲は包絡です）。」に差し替え）。**`baseline` は保存後も保持**し、自動範囲と一致する値で保存したときは `setEventClipRange(position, null)` で上書きを消す（結果行は `自動範囲のまま`）。手動範囲が自動範囲と同じ値でも [保存] は無効化せず、保存で上書きを削除できる（ae-eval5 N2 / Codex P2）。 |
| 保存の意味 | `apply()` は metadata **全体**を書く（他の未保存編集も一緒に書かれる。入場時に `dirty` ならその旨を注記）。動画は生成しないので、ボタン近傍に「切り抜きは [クリップ一覧] の [切り抜く] から」を常時表示する |
| 保存の成否 | `apply()` は失敗を catch して `applyErrorState` / `conflictErrorState` に入れ、**例外を投げずに resolve する**。成否は store の状態で判定し、失敗時は成功注記を出さず `clipRange` も更新しない（local 編集と dirty を残す） |
| 試合区間クランプ (#1156) | 編集値は対象試合の `[start_time, end_time]` へ clamp する。CLI は手動区間も試合区間へ clamp し、潰れたらクリップごと捨てるため、ここで揃えないと「画面の数字」と「出力される区間」が食い違う |
| a11y | focus 時は TC 入力内の矢印を横取りしない（`clip-range-active-edge` で操作対象を示す）。**新規の live region を追加しない**（画面内の `role="status"` は `clip-range-unlinked` の 1 つだけ。test で DOM query して pin） |
| path 表示 | `source` (= `selectedVideoPath ?? metadata.source`、§1.6 の `videoSource` と同じ) を `splitPath()` で分解し、header に §1.6 準拠の 2 段表示 (`.pathDisplay` + `.pathSecondary`、container `title={source}`) を持つ。本ビューは PreviewScreen の**画面状態の差し替え**なので、container の識別は親の `data-testid="clip-range-view"` で行う |

### §2.5 export

**phase**: 専用 reducer ([reducers/export.ts](../gui/src/screens/reducers/export.ts) の `ExportPhase` / `exportReducer`)。`idle | running | cancelling | completed | error`

- `idle` → `running` (`START_CLICKED`)
- `running` → `cancelling` (`CANCEL_CLICKED`) / `completed` (`PROGRESS_COMPLETE`) / `error` (`EXPORT_ERROR`) / `idle` (`CANCEL_CONFIRMED`、`CANCEL_CLICKED` を経ない中断の belt-and-suspenders、[#1175](https://github.com/Idios/kobutachan-allaganeye/issues/1175))
- `cancelling` → `completed` (`PROGRESS_COMPLETE`、中断要求後に export が中断前に完了した race、[#837](https://github.com/Idios/kobutachan-allaganeye/issues/837)) / `idle` (`CANCEL_CONFIRMED` または `EXPORT_ERROR`)
- `completed` → `idle` (`RESTART`)
- `error` → `idle` (`DISMISS_ERROR` / `RESTART`)

**[ui-architecture.md](ui-architecture.md) §export mermaid との対応**:

- mermaid 図は `export_idle / export_running / export_cancelling / export_completed / export_error` の 5 状態。本節は接頭辞 `export_` を省略した内部 reducer 名に揃えている (実装では `phase: ExportPhase` 直値を使う)
- mermaid の `export_cancelling` 状態は ffmpeg 停止後 `export_idle` に直結する (`export_cancelling → export_idle: ffmpeg 停止`) ほか、中断要求が export 完了を追い越した race では `export_cancelling → export_completed: PROGRESS_COMPLETE` に遷移する (#837 / P2-14)。終端の `cancelled` 状態は持たない。内部 reducer の `cancelling → idle (CANCEL_CONFIRMED)` / `cancelling → completed (PROGRESS_COMPLETE)` と同形状で整合する。後続 §3 で全画面分の整理を行う

**store**: 主に **読み取り** (`metadataStore.metadata`、`appStateStore.selectedVideoPath`)。書き込みは `appStateStore.navigate` ([◀ プレビュー] → `'preview'` / [⬦ ミニマップ切抜きへ] → `'minimap'`) と `appStateStore.setLastExportOutputDir(outDir)` (書き出し開始時に `handleStartExport` が呼び、minimap 画面 §2.6 の出力先 default 引き継ぎに使う、[#893](https://github.com/Idios/kobutachan-allaganeye/issues/893))。export 自体は store ではなく **Tauri command `start_export`** (単発 invoke → Python pool が N 並列 ffmpeg を spawn) + **event `export-progress`** + local state (`matchStates` / `excludedIndexes` / `outDir` / `namePattern` / `codec` / `encoderSlots` / `encoderBadge` 等) で駆動する。

**dirty / silent loss**: 編集対象 metadata なしのため §1.3 silent loss 対象外。export screen 上の設定 (`outDir` / `namePattern` / `codec` / `excludedIndexes`) は session-local config 扱いで confirm 不要。`running / cancelling` 中は [◀ プレビュー] が disabled になり物理的に navigate を防ぐ。

**sample mode**: §1.4 通り。[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で export 画面にも `SampleModeBanner` を追加し、export 設定入力 (出力先 / 命名規則 / コーデック) と [書き出し開始] を sample mode で disabled にして read-only 化済。`metadata.source` がフォールバックで `videoSource !== null` になってしまう経路も sample mode disabled で遮断される。

**エラー表示**: §1.5 inline 中心。export 画面の主要エラー源:

- `errorMessage` (phase=`error`、全試合 fail) → inline `role="alert"` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.errorMessage`)
- per-match `s.error` → listItem 内 inline `role="alert"` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.listError`、全文表示。`title` に同文を入れる。MinimapScreen は 120 文字 slice のまま §2.6.16)
- per-match `s.fallbackNotice` (#591 GPU encoder fallback 通知) → listItem 内 `role="status"` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `fallback-notice-` prefix を持つ `data-testid`、エラーではなく info)
- `openFolderError` ([フォルダを開く] 失敗) → primary button 直下に inline `role="alert"` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.openFolderError` + `data-testid="open-folder-error-hint"`)

global toast 未採用 (画面が log 中心で各情報源と表示位置が固定されているため、inline 集約で十分)。Phase 2.5 / [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) で他画面と統一した toast 方針が決まればそれに合わせる。

**実装段階**:

- 現状 (Phase 4 = [#466](https://github.com/Idios/kobutachan-allaganeye/issues/466) / [#545](https://github.com/Idios/kobutachan-allaganeye/pull/545) / [#591](https://github.com/Idios/kobutachan-allaganeye/issues/591) 完了): 実 ffmpeg 呼び出し + per-match progress event + GPU encoder auto-select + libx264 fallback + cancel kill ([#523](https://github.com/Idios/kobutachan-allaganeye/issues/523) と共通の `kill_tracked_processes`) + `open_folder_in_explorer` (shell.open scope 制約回避) + `{start}` filename 用 MM-SS 表記 + 経過 / 残り時間表示 + 全選択 / 全解除 + per-match exclude
- [#633](https://github.com/Idios/kobutachan-allaganeye/issues/633): §1.4 sample mode `SampleModeBanner` + 8 disabled CTA の read-only 化 + §1.2 準拠 disabled 理由 tooltip を実装済。各部品節を参照

#### §2.5.1 [◀ プレビュー] back button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.backButton`) |
| 状態 | `idle` / `disabled` (`running \|\| cancelling`) |
| 遷移トリガー | `onClick` → `setClipRange(null)` + `navigate('preview')` |
| store mutation | `appStateStore.clipRange=null` / `appStateStore.screen='preview'` (残っている clipRange で境界エディタが ClipRangeView に化けるのを防ぐ。#1229 review 1-3、`openPreviewFor` 経由と同等) |
| 例外 / edge case | running / cancelling 中の navigate を物理的に防ぐ (kill_tracked_processes が必要、§2.5.10 [中断] 経由でないと安全に止まれない)。§1.2 disabled 理由 tooltip「書き出し中はプレビューに戻れません。先に [中断] してください」 ([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済) |

#### §2.5.2 header (caption + title)

| 項目 | 内容 |
| --- | --- |
| 種類 | display block ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.caption` + `styles.title`)。caption "エクスポート" + title "{N} 試合を書き出す" |
| 状態 | `displayOnly`。`countedMatches.length` (永続 skip + ad-hoc exclude + `post_match: true` ([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2) を除外した数) を反映 |
| 遷移トリガー | `metadata.matches` / `excludedIndexes` 変化に追従 |
| store mutation | なし |
| 例外 / edge case | `countedMatches.length === 0` のとき "0 試合を書き出す" 表示で無意味だが、画面全体としては start ボタン disabled (`!videoSource`) で実害なし。0 件時の専用文言 + start 無効化は [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) 議論対象。**§1.6 ファイルパス表示の原則に準拠** — header caption/title の上に `videoSource` 由来の 2 段 path display を render (primary `.headerFileName` (13px) + secondary `.pathSecondary` 左側省略 + container `title={videoSource}`、`data-testid="export-path"`、#676)。`videoSource === null` で領域全体を非表示 |

#### §2.5.3 出力先 input

| 項目 | 内容 |
| --- | --- |
| 種類 | text input ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.outDirInput`)。`aria-label="output directory"` |
| 状態 | `idle` / `disabled` (`running \|\| cancelling \|\| isSample`。sample mode disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) → §1.4) |
| 遷移トリガー | `onChange` → 即時 `setOutDir(value)` (local state) |
| store mutation | なし (session-local config、§1.1 例外: metadata 編集ではない設定値は store に上げない)。ただし **[⬦ 書き出し開始] 時のみ** `handleStartExport` が `appStateStore.setLastExportOutputDir(outDir)` を呼び、minimap 画面 (§2.6.9) の出力先 default として引き継ぐ ([#893](https://github.com/Idios/kobutachan-allaganeye/issues/893)) |
| 例外 / edge case | default 値は `deriveDefaultOutDir(videoSource)` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx)) = **`dirname(videoSource)` (source 動画の親ディレクトリそのもの)**。[#680](https://github.com/Idios/kobutachan-allaganeye/issues/680) で旧実装の `<parent>/output` を廃止した (export 画面到達時点で `<parent>/output` は物理的に存在せず「存在しないフォルダが default にプリセットされている」混乱を招いたため、必ず存在する `<parent>` に変更)。videoSource 欠損時は空文字列で必須選択。動画がドライブの直下にあるときは、ドライブ相対の `E:` ではなく区切り文字を残した `E:\` / `E:/` を返す ([#1172](https://github.com/Idios/kobutachan-allaganeye/issues/1172))。Windows extended-length path prefix (`\\?\`) は `stripExtendedPathPrefix` で除去。出力先のフォルダが存在しない場合は、上位のフォルダも含めて CLI が `mkdir(parents=True, exist_ok=True)` で作成する（作成できない場合は CLI が exit 5 と理由を返し `errorMessage` に表示する。Rust 側の `validate_output_parent_exists` は `#[cfg(test)]` の test 専用で、`start_export` の subprocess 化以降の呼び出し元は tests のみ）。手入力の `E:`（ドライブ相対）や相対パスは開始時に拒否し理由を表示する（`E:\videos` のような絶対パスか UNC のみ許可、[#1193](https://github.com/Idios/kobutachan-allaganeye/issues/1193)。spawn された CLI がプロセス cwd 基準で解決し `ffmpeg -y` が意図しない場所を上書きするのを防ぐ） |

#### §2.5.4 [参照…] dir picker button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.pickButton` → `handlePickDir`) |
| 状態 | `idle` / `disabled` (`running \|\| cancelling`) |
| 遷移トリガー | `onClick` → `openDialog({ directory: true, multiple: false })` (`@tauri-apps/plugin-dialog`) → 戻り値 string なら `setOutDir(picked)` |
| store mutation | なし |
| 例外 / edge case | `dialog:allow-open` permission を `capabilities/default.json` に明示済み。dialog cancel (戻り値 null) は何もしない。§1.2 disabled 理由 tooltip (「書き出し中は変更できません」/ sample: 「サンプル動画では保存できません」) [#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済 |

#### §2.5.5 命名規則 input + variables hint

| 項目 | 内容 |
| --- | --- |
| 種類 | text input + display hint ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.nameInput` + `styles.nameHint`、`aria-label="name pattern"`)。default `match_{idx:03}.mp4`。変数一覧 (`{idx}` / `{idx:03}` / `{start}` / `{type}` / `{date}`) と、`NamePatternWarnings` ([NamePatternWarnings.tsx](../gui/src/components/NamePatternWarnings.tsx)、`role="status"`、`data-testid="name-pattern-warning"`) によるプレビュー警告 |
| 状態 | input: `idle` / `disabled` (`running \|\| cancelling \|\| isSample`。sample mode disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) → §1.4)。hint: `displayOnly`。警告: `issues.length === 0` なら非 render |
| 遷移トリガー | input `onChange` → 即時 `setNamePattern(value)` |
| store mutation | なし (session-local) |
| 例外 / edge case | `formatName` で `{idx}` / `{idx:03}` / `{type}` / `{start}` / `{date}` を置換。`{start}` は `formatStartForFilename` で `MM-SS` / `H-MM-SS` 形式 (Windows filename で `:` 不可のため `-` 置換)。未知トークン (`{foo}` 等) は置換されず literal のまま出るだけで syntax error にはしない。ただし **置換キーなし等で 2 つ以上の match が同一ファイルに解決する pattern は、CLI 側の `resolve_output_paths` が ffmpeg 起動前 (mkdir よりも前) に検出し、1 件も書き出さずに exit 5** (#930 / #938)。GUI も `--stdin` で同じ `export` command を呼ぶため同じ preflight を通り、invoke reject → `EXPORT_ERROR` (§2.5.7) になる。**前回 run が残した同名ファイルへの上書き**は従来どおりで拒否対象ではない (§2.5.12)。既存の最終ファイルは一時ファイル経由で `os.replace` されるため先に truncate されない。**プレビュー警告**: `computeNamePatternIssues` ([namePatternSandbox.ts](../gui/src/utils/namePatternSandbox.ts)) が CLI preflight (`pool.py` 層 1) を mirror し、脱出 / source 上書き / Windows 不正名 / 衝突をプレビュー時点で `NamePatternWarnings` に表示する (`data-issue-kind` = `escape` / `overwriteSource` / `invalidWindowsName` / `collision`)。警告は書き出しをブロックしない (最終 gate は CLI の exit 5)。[output-spec.md](output-spec.md) §ユーザーに提示するパスの契約 参照。拒否条件の正は [cli-spec.md](cli-spec.md) の `--name-pattern` |

#### §2.5.6 コーデック selector (copy / h264 buttons)

| 項目 | 内容 |
| --- | --- |
| 種類 | button × 2 ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.codecRow` 内 `styles.codecButton`、`aria-label="コーデック: ${label}"`)。`aria-pressed={codec === c.v}` で選択状態を提示 |
| 状態 | 各ボタン: `inactive` / `active` (`codec === c.v` で `codecButtonActive`) / `disabled` (`running \|\| cancelling \|\| isSample`。sample mode disabled + tooltip 理由「サンプル動画では保存できません」、[#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) → §1.4) |
| 遷移トリガー | `onClick` → 即時 `setCodec(value)` |
| store mutation | なし |
| 例外 / edge case | h264 ボタンの sub label に `encoderBadge` を埋め込み、auto-select 結果 (`NVENC ×N` / `QSV` / `AMF` / `libx264 (CPU)`) を可視化 ([#761](https://github.com/Idios/kobutachan-allaganeye/issues/761))。`metadata.system_info` 欠損 / Tauri command reject 時は libx264 silent fallback。codec 未選択状態は無し (default `'copy'`) |

#### §2.5.7 errorMessage (phase=error)

| 項目 | 内容 |
| --- | --- |
| 種類 | inline alert ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.errorMessage`)。`role="alert"`、固定文言 `すべての試合の書き出しが失敗しました` と、reject で保持した理由 (`startError.message` と `InlineErrorHint` の `hint`) |
| 状態 | `displayOnly`。`phase === 'error'` のみ表示。理由の行は reject 経路で保持したときだけ出る |
| 遷移トリガー | reducer `EXPORT_ERROR` 遷移時に表示開始 (= summary の `successCount === 0 && failureCount > 0`、または `start_export` の reject)。理由は開始時に消え、`DISMISS_ERROR` / `RESTART` でも消える |
| store mutation | 画面ローカルの `startError` |
| 例外 / edge case | per-match の個別 error は §2.5.15 listItem 側で `s.error` が表示されるため、本 alert は overall failure のサマリ役。summary 経路では理由の行を出さない (#1182)。reject の理由は Rust の `AppError.message` (`subprocess.exit_failed` は CLI の stderr 末尾を含む) をそのまま出し、`ClipsScreen` / `IndicatorsScreen` と同形。`successCount > 0` なら `completed` phase に遷移し本 alert は出ない (per-match error を listItem で確認させる設計) |

#### §2.5.8 progressBox (label + counts + percent + bar + time)

| 項目 | 内容 |
| --- | --- |
| 種類 | composite display ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.progressBox`)。label / counts / overallPercent / progressBar / 経過 / 残り |
| 状態 | `displayOnly`。`running \|\| completed \|\| cancelling` のいずれかで表示 |
| 遷移トリガー | reducer phase 変化 / `matchStates` 変化 / 1s tick (`nowMs` 更新) |
| store mutation | なし |
| 例外 / edge case | overallPercent は `(Σ per-match percent) / countedMatches.length` (旧実装の `doneCount / total` 方式は 1 ファイル目 encoding 中 0% 固定問題があり廃止)。残り時間は `(elapsed / progress) * remaining` の線形推定、`progress=0` で `'—'` 表示。完了時 / cancelling 中は `remainingSec=null`。label は `running` / `cancelling` / `completed` で「分割・書き出し中」「中断中…」「完了」と切替 |

#### §2.5.9 [⬦ 書き出し開始] primary button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.primaryButton`、`aria-label="書き出し開始"`)。`!completed && !error` でのみ render |
| 状態 | `idle` (label `⬦ 書き出し開始`) / `running` (label `書き出し中…`、disabled) / `cancelling` (label `中断中…`、disabled) / `disabled` (`!videoSource`) |
| 遷移トリガー | `onClick` → `handleStartExport()` → `dispatch(START_CLICKED)` (idle→running) → 単発 `invoke('start_export', ...)` → Python subprocess が N 並列 ffmpeg を spawn → 各試合の進捗は `export-progress` イベントで per-match state を直接更新 (reducer は経由しない) → 終了時 (cancel でも全失敗でもない、それ以外すべて) に [export.ts](../gui/src/screens/reducers/export.ts) の `PROGRESS_COMPLETE` / 全失敗で `EXPORT_ERROR` / cancel で `CANCEL_CONFIRMED` |
| store mutation | `appStateStore.lastExportOutputDir` (`handleStartExport` 冒頭で `setLastExportOutputDir(outDir)`、minimap 画面の出力先 default 引き継ぎ用、[#893](https://github.com/Idios/kobutachan-allaganeye/issues/893))。metadata 側は無変更。ほかに `matchStates` / `exportStartMs` / `nowMs` / 内部 phase (local state) が更新 |
| 例外 / edge case | `!metadata` または `!videoSource` で early return。ad-hoc exclude (`excludedIndexes`) のみ Python 側 `--exclude` に渡して除外。永続 skip (`type_override === 'skip'`) と `post_match: true` は `--exclude` に載らず、`--stdin` metadata 経由で Python 側 filter (`export.py` の `type_override == "skip"` / `post_match` 無条件 skip) が除外する。単発 `invoke('start_export', ...)` で Python subprocess を起動、Python pool が N 並列で ffmpeg を spawn。§1.2 disabled 理由: sample mode は「サンプル動画では保存できません」/ `!videoSource` は「動画ファイルが選択されていません。drop 画面に戻って選択してください」/ running / cancelling は当該ボタン非表示で代替。([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で sample mode 対応実装済) |

#### §2.5.10 [中断] cancel button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.cancelButton` → `handleCancelClicked`)。`running` のみ render |
| 状態 | `idle` (running 中のみ render され activated) |
| 遷移トリガー | `onClick` → `handleCancelClicked()` → `dispatch(CANCEL_CLICKED)` (running→cancelling) + `void invoke('kill_tracked_processes')` |
| store mutation | なし |
| 例外 / edge case | `kill_tracked_processes` は tracked process tree (Python + ffmpeg) を即時 kill (Windows は Job Object hard-kill、[#523](https://github.com/Idios/kobutachan-allaganeye/issues/523))。失敗は silent (`.catch(() => undefined)`)。`start_export` 完了が cancel を追い越した race では `PROGRESS_COMPLETE` で `cancelling → completed` ([#837](https://github.com/Idios/kobutachan-allaganeye/issues/837) / P2-14)、それ以外は `CANCEL_CONFIRMED` → idle 復帰。書き出し済み match は完了状態を保持。**中断時に書き出し中だった partial .mp4 はディスクに残置する** (hard-kill で Python の cleanup が走らないため、#837 / P3-b)。中断後に `data-testid="export-cancel-note"` で `.part.mp4`（実際の一時ファイル名は `.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）は削除してよいことと、同じフォルダで次回の書き出し時に 1 時間より古い残骸（`.allaganeye-part.` 接頭辞）が自動で掃除されることを案内する |

#### §2.5.11 [✓ 完了 — フォルダを開く] + openFolderError

| 項目 | 内容 |
| --- | --- |
| 種類 | button + inline alert ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.primaryButton` → `handleOpenFolder` + `styles.openFolderError`)。`completed` のみ render |
| 状態 | button: `idle` / inline alert: `displayOnly` (`openFolderError !== null` 時のみ) |
| 遷移トリガー | `onClick` → `handleOpenFolder()` → `invoke('open_folder_in_explorer', { path: outDir })` → 失敗時 `setOpenFolderError(message)` / `setOpenFolderErrorHint(hint)` |
| store mutation | なし |
| 例外 / edge case | `shell.open` は default scope が URL のみ許可で local path で正規表現 fail するため、Rust 側に専用 command `open_folder_in_explorer` を追加 (#545 review #6)。完了後 navigate しない (旧実装は `navigate('complete')` で Explorer が開く前に画面遷移する不具合あり)。失敗時は `フォルダを開けませんでした: <message>` と、hint があれば `InlineErrorHint` (`data-testid="open-folder-error-hint"`) を並べて表示する (§1.5) |

#### §2.5.12 [設定変更して再書き出し] (completed)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.cancelButton`、ラベル `設定変更して再書き出し`)。`completed` のみ render |
| 状態 | `idle` |
| 遷移トリガー | `onClick` → `setMatchStates({})` + `setOpenFolderError(null)` + `dispatch(RESTART)` (completed→idle) |
| store mutation | なし |
| 例外 / edge case | `outDir` / `namePattern` / `codec` / `excludedIndexes` は保持されるため、ユーザーは画面上で再設定して再実行できる。既存ファイルは ffmpeg `-y` で silent overwrite。tooltip で「同じ metadata を別設定で再書き出し」+「既に同名ファイルがある場合は上書き」を明示 |

#### §2.5.13 [設定変更して再試行] (error)

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.primaryButton`、ラベル `設定変更して再試行`)。`error` のみ render |
| 状態 | `idle` |
| 遷移トリガー | `onClick` → `setMatchStates({})` + `setOpenFolderError(null)` + `dispatch(DISMISS_ERROR)` (error→idle) |
| store mutation | なし |
| 例外 / edge case | §2.5.12 と同じ semantics (`RESTART` も同じ idle 遷移)。tooltip 文言で「設定を変更してから再度書き出しを試行」を明示 |

#### §2.5.14 listHeader + bulk actions [全選択] / [全解除]

| 項目 | 内容 |
| --- | --- |
| 種類 | display caption + button × 2 ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.listCaption` + `styles.listBulkButton`、`aria-label="select all matches"` / `"deselect all matches"`) |
| 状態 | caption: `displayOnly` (`{N} ファイル`)。bulk button: `idle` / `disabled` (`running \|\| cancelling \|\| sample mode \|\| bulk 対象 0 件`) |
| 遷移トリガー | `onClick` → `toggleSelectAll(true \| false)` → `excludedIndexes` から bulk 対象 (永続 skip / `post_match` 以外) を全 add/delete |
| store mutation | なし |
| 例外 / edge case | `type_override === 'skip'` (preview で永続設定) と `post_match: true` ([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2) は bulk 対象外 (個別 checkbox も disabled)。bulk 対象 0 件時 (全 match が永続 skip / post_match) は両 button とも `disabled` + §1.2 理由 tooltip (per-button 文言: 全選択側「対象が 0 件のため全選択できません」/ 全解除側「対象が 0 件のため全解除できません」)。§1.2 disabled 理由 tooltip「書き出し中は変更できません」 ([#633](https://github.com/Idios/kobutachan-allaganeye/issues/633) で実装済) |

#### §2.5.15 listItem (per-match row)

| 項目 | 内容 |
| --- | --- |
| 種類 | composite `<li>` ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.listItem`、`data-testid="export-row-${index}"`)。checkbox (`aria-label="include match ${index}"`) / status mark / name / duration / per-match progress bar / per-match error / fallbackNotice (`data-testid="fallback-notice-${index}"`) |
| 状態 | checkbox: `checked` (`isIncluded`) / `unchecked` (`isAdHocExcluded`) / `disabled` (`isPersistSkip \|\| isPostMatch \|\| running \|\| cancelling`)。statusMark: `pending(○) / running(●) / done(✓) / error(!) / skipped(—)` (post_match 行は常に `—`)。per-match progress bar: `running \|\| completed \|\| done \|\| error` で表示。post_match 行は `listItemPostMatch` (dimmed) + `data-post-match="true"` + badge「試合後」([#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2) |
| 遷移トリガー | checkbox `onChange` → `toggleMatchExclusion(matchIndex)` (`excludedIndexes` add/delete)。Tauri event `export-progress` payload `{match_index, percent, stage, message, fallback_from}` で `matchStates[index]` 更新 |
| store mutation | なし |
| 例外 / edge case | duration 表示は `m.edited` がある場合 `effectiveEnd - effectiveStart` を `fmtMatchDuration` で再計算 (旧実装は CLI 初期値 `m.duration_display` 固定、preview 編集が反映されないバグの修正)。`s.error` は全文表示し、`title={s.error}` に同文を入れる (長文はレイアウト側で折り返す。MinimapScreen の §2.6.16 は 120 文字 slice のまま)。`fallbackNotice` は GPU encoder fail で libx264 retry した試合に `role="status"` で表示 (エラーではない info、color は [tokens.css](../gui/src/styles/tokens.css) の `--ae-gold-bright`)。あわせて status を `running` に倒す (NVENC の初期化失敗は 1 frame も encode せずに落ちるため fallback がその match の**最初の** event になるのが通常ケースで、prior を保つと `○` (pending) のまま「libx264 で再試行中」と出る矛盾表示になる)。minimap の §2.6.16 と同型。checkbox tooltip で永続 skip (`preview 画面で skip 設定済 (変更不可)`) / post_match (`試合後の映像のため書き出し対象外です`、[#805](https://github.com/Idios/kobutachan-allaganeye/issues/805) Phase 2) / 通常選択 (`書き出し対象から除外/復帰`) を区別。post_match の機能的な export 除外は Phase 1 の `export.py` skip が正で、本行は表示・選択 UX のみ。post_match 行の name 表示も通常行と同じ命名規則 template 由来のファイル名形式のまま (書き出されないが専用表記はしない、[#891](https://github.com/Idios/kobutachan-allaganeye/issues/891)) — 書き出し対象外の伝達は checkbox disabled + tooltip + mark `—` + badge が担う |

#### §2.5.16 emptyNote

| 項目 | 内容 |
| --- | --- |
| 種類 | display ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.emptyNote` early-return ブロック)。文言: `'No metadata loaded.'` |
| 状態 | `displayOnly`。`metadata === null` のみ render |
| 遷移トリガー | `metadata` が null になった瞬間 |
| store mutation | なし |
| 例外 / edge case | 通常フロー (complete から [全試合書き出し] / preview から [書き出し →]) では到達しない。dev StateSwitcher 経由のみ表示。文言 / 戻り導線 ([参照…] / drop へ) は [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) a11y/polish で議論 |

#### §2.5.17 [⬦ ミニマップ切抜きへ] button

| 項目 | 内容 |
| --- | --- |
| 種類 | button ([ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `styles.cancelButton`、`aria-label="ミニマップ切抜きへ"`)。`completed` のみ render (§2.5.12 [設定変更して再書き出し] の直後、`styles.bottomActions` 内) |
| 状態 | `idle` (`metadata.matches.length > 0`) / `disabled` (`metadata.matches.length === 0`) |
| 遷移トリガー | `onClick` → `navigate('minimap')` |
| store mutation | `appStateStore.screen='minimap'` |
| 例外 / edge case | [#893](https://github.com/Idios/kobutachan-allaganeye/issues/893) で追加。**書き出し完了後の導線**として設計されており、`idle` / `running` / `cancelling` / `error` phase では render されない (complete 画面の §2.3.12 が phase 非依存の常設入口)。書き出し開始時に §2.5.9 が `setLastExportOutputDir(outDir)` を済ませているため、この経路で minimap に入ると出力先 input (§2.6.9) の default が export と同じフォルダになる。§1.2 の disabled 理由表示 (DisabledTooltip) は現状未実装 |

### §2.6 minimap

**phase**: `idle | running | completed | error | cancelling` ([reducers/minimap.ts](../gui/src/screens/reducers/minimap.ts) の `MinimapPhase`)。[MinimapScreen.tsx](../gui/src/screens/MinimapScreen.tsx) が `useReducer(minimapReducer, 'idle')` で保持する。

- `idle` → `running` (`START_CLICKED`)
- `running` → `cancelling` (`CANCEL_CLICKED`) / `completed` (`PROGRESS_COMPLETE`) / `error` (`EXPORT_ERROR`) / `idle` (`CONFLICT_RESOLVED` または `CANCEL_CONFIRMED`)
- `cancelling` → `completed` (`PROGRESS_COMPLETE`) / `idle` (`CANCEL_CONFIRMED` または `EXPORT_ERROR`)
- `completed` → `idle` (`RESTART`)
- `error` → `idle` (`RESTART`)

補足 (`running` からの 2 つの `idle` 復帰経路と、`cancelling` の完走経路):

- `running` → `idle` (`CONFLICT_RESOLVED`): `start_minimap` が exit 6 由来の `AppError('state.mtime_conflict')` で reject したときの経路。ConflictModal (§2.6.17) を開くと同時に `running` を解除し、[⬦ 切抜き開始] を再度押せる状態に戻す。衝突解決は「中断」とは意味が異なるため `CANCEL_CONFIRMED` を流用せず専用 action を持つ
- `running` → `idle` (`CANCEL_CONFIRMED`): `CANCEL_CLICKED` を経由せずに `kill_tracked_processes` が呼ばれた場合 (自動検出の [中止] 経由の re-entrancy 等) でも `start_minimap` は `summary.cancelled` で resolve するため、`running` のまま stuck しないための belt-and-suspenders 遷移
- `cancelling` → `completed` (`PROGRESS_COMPLETE`): 中断要求より先に subprocess が完走した場合。export (§2.5) と同形状

**store**: `metadataStore` からは `metadata` / `filePath` / `loadedMtimeMs` / `dirty` を、`appStateStore` からは `navigate` / `selectedVideoPath` / `lastExportOutputDir` を読む。crop の terminal outcome では **成功・失敗・中断・reject すべてで** `metadataStore.reloadFromDisk()` を呼ぶ (`handleStartCrop` の `finally`。Python 側は encode より先に `minimap_regions` を write-back するため、reject 時も disk が進んでいる可能性がある)。region 数値入力 / `outDir` / `namePattern` / `excluded` は local state で保持し `metadataStore` には commit しない (§1.1 例外: session-local config 扱い、§3.4 と同じ整理)。

**path 表示**: header に §1.6 準拠の 2 段構造 (`data-testid="minimap-path"`、container `title={videoSource}`) を持つ (§1.6「画面別適用箇所」)。

**dirty / silent loss**: metadata の match 編集を行わないため §1.3 の「画面遷移時 confirm」の対象外。ただし crop の write-back 直後に `reloadFromDisk()` が走り preview の未適用編集が失われるため、`handleStartCrop` の冒頭に **dirty guard** を持つ: `useMetadataStore.getState().dirty === true` なら subprocess を起動せず、`detectNotice` (§2.6.3 と共用の `role="status"` 領域) に `未保存の変更があります。先にプレビューで適用/破棄してください。` を表示して return する。加えて `--expected-mtime` CAS guard により外部変更検知 → exit 6 → ConflictModal (§2.6.17、§1.3 準拠の外部変更フロー)。

**sample mode**: §1.4 通り。`isSample` (= `filePath === null && metadata !== null`) のとき [自動検出を試す] (§2.6.3) / [⬦ 切抜き開始] (§2.6.4) / 出力先 input (§2.6.9) / 命名規則 input (§2.6.11) / listHeader bulk (§2.6.15) / listItem checkbox (§2.6.16) を disabled にし read-only 化する。理由文言は共通の `sampleReason` = `サンプル動画では保存できません`。`SampleModeBanner` は `styles.screen` 直下に常設。

**他画面との非対称 (実装現況)**: [◀ 一覧へ] (§2.6.18) / 数値入力 (§2.6.2) / drag-select overlay (§2.6.1) / frame match select (§2.6.8) は `running` / `cancelling` 中も操作可能で、export (§2.5.1 等) のような実行中 lock を持たない。

#### §2.6.1 drag-select overlay

| 項目 | 内容 |
| --- | --- |
| 種類 | `<div className={styles.dragOverlay} aria-hidden="true">` ([MinimapScreen.tsx](../gui/src/screens/MinimapScreen.tsx))。canvas ではなく DOM 要素で、`styles.videoWrapper` 内の `<video data-testid="minimap-video">` に `position: absolute; inset: 0` で重なる。drag 中は子要素 `styles.dragRect` をラバーバンドとして描画する |
| 状態 | 常時操作可能 (`running` / `cancelling` 中も pointer-events は生きている。§2.6 ヘッダ「他画面との非対称」参照) |
| 遷移トリガー | `onMouseDown` (`onOverlayMouseDown`) → `onMouseMove` (`onOverlayMouseMove`) → `onMouseUp` / `onMouseLeave` (`onOverlayMouseUp`) でリージョン確定。確定時に [region.ts](../gui/src/utils/region.ts) の `elementRectToSourcePx` が `object-fit: contain` の letterbox を補正して source pixel に変換し、`setRegion` + `validateRegionPx` を実行する。確定値は §2.6.2 数値入力欄に反映される |
| store mutation | なし (local state `region` / `regionError` / `dragStart` / `dragCur` / `dragRect` のみ) |
| 例外 / edge case | **キーボード代替**: overlay 自身は `aria-hidden="true"` で AT から隠し、数値 X/Y/W/H 入力欄 (§2.6.2) を keyboard 操作の等価手段とする ([#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) keyboard-全機能: drag の代替 = 数値入力で全機能到達可能)。`videoUrl === null` (`register_video` 未解決 / 失敗) のときは overlay ごと render されず `styles.loading` の `loading video…` を表示する。`videoWidth === 0` (メタデータ未ロード) の間のドラッグは、座標変換が非有限値になるため region を更新せず、`styles.detectNotice` (§2.6.3) に `動画の読み込みが終わってから範囲を指定してください` を表示する。寸法が取得できた後のドラッグで確定すると案内は消える |

#### §2.6.2 数値入力 (X / Y / W / H)

| 項目 | 内容 |
| --- | --- |
| 種類 | `input type="number"` × 4 (`styles.regionInputs` 内の `styles.regionField`、`aria-label="region x"` / `"region y"` / `"region width"` / `"region height"`) |
| 状態 | 常時編集可能 (`isSample` / `running` / `cancelling` でも disabled にならない。§2.6 ヘッダ「他画面との非対称」参照)。値が不正な場合は §2.6.4 [⬦ 切抜き開始] が disabled になり、理由が DisabledTooltip に出る (§1.2) |
| 遷移トリガー | `onChange` → `onFieldChange(field, rawValue)` が `parseInt` (非数値は `0` に丸め) で local `region` を更新し、`validateRegionPx` の結果を `regionError` に格納し、`detectNotice` をクリアする (§2.6.3、#1229 review 1-5)。§2.6.1 drag-select からの値も同じフィールドに反映される |
| store mutation | なし (local state) |
| 例外 / edge case | validation は [region.ts](../gui/src/utils/region.ts) の `validateRegionPx` (CLI `_parse_region` と同一境界): 負値 / 非有限 → `座標は 0 以上で指定してください`、`w < 16` → `幅 (W) は 16px 以上にしてください`、`h < 16` → `高さ (H) は 16px 以上にしてください`、`x + w > frameW` / `y + h > frameH` → フレーム超過エラー。エラーは `styles.regionError` の `role="alert"` で inline 表示する (§1.5)。frame 寸法が未取得 (`videoWidth === 0`) の間は `frameW / frameH = Infinity` で呼び、境界超過の検査のみ先送りする |

#### §2.6.3 [自動検出を試す] / [中止] + detectNotice

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`styles.autoDetectRow` 内、ラベル `自動検出を試す`)。`detecting === true` の間だけ [中止] button と `styles.detectingText` の `自動検出中…` を併記する。結果通知は `styles.detectNotice` (`role="status"`) |
| 状態 | `disabled={detecting \|\| isSample \|\| phase === 'running' \|\| phase === 'cancelling'}`。[中止] は `detecting` 中のみ render され常時 enabled |
| 遷移トリガー | `onClick` → `handleAutoDetect()` が Tauri `detect_minimap_regions` command を invoke (`metadataPath` + `excludedIndexes` を渡し、内部で `allaganeye minimap <metadata.json>` 提案モードを実行して `{ matchIndex, region, confidence, scattered }` の配列を返す)。[中止] は `handleCancelDetect()` → `invoke('kill_tracked_processes')` (reject は握り潰す) |
| store mutation | なし (local `region` / `regionError` / `detecting` / `detectNotice` のみ) |
| 例外 / edge case | **選択規則**: `region !== null` の提案のうち **frame match select (§2.6.8) で選択中の match の提案を最優先**し、無い場合のみ `confidence` 降順の先頭を採る (「常に最高 confidence」ではない)。`scattered: true` のときは値を反映したうえで `detectNotice` に `警告: 試合中に領域が揺れています。手動で微調整してください。` を出す。提案が 1 件もない場合は `自動検出できませんでした。動画を見ながら手動で範囲を指定してください。`、invoke が reject した場合は **`toErrorState(e)` の `message` / `hint` を捨てず**に `自動検出に失敗しました: <message>（参考: <hint>）` として同じ notice に出す ([#1200](https://github.com/Idios/kobutachan-allaganeye/issues/1200))。いずれも **inline エラー (`role="alert"`) ではなく `role="status"` の非 assertive 通知**として同じ `styles.detectNotice` に出る (自動検出は補助操作であり、明示操作の開始失敗 §2.6.12 とは即時性の要求が違う — 仕様判断)。`filePath === null` (sample mode) では即 return する。`detecting` は `finally` で必ず解除される。この通知領域は §2.6 ヘッダの dirty guard メッセージと共用 |

#### §2.6.4 [⬦ 切抜き開始] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button (主要 CTA、`styles.primaryButton` + `aria-label="切抜き開始"`)。`!completed && !error` のときのみ render。ラベルは phase により `⬦ 切抜き開始` / `切り抜き中…` (`running`) / `中断中…` (`cancelling`) |
| 状態 | `startDisabled` = `isSample \|\| detecting \|\| running \|\| cancelling \|\| !region \|\| regionError !== null \|\| countedMatches.length === 0`。無効の表現は **`disabled` 属性ではなく `aria-disabled="true"`** を使い、**押下時に `detectNotice` へ `切り抜きを開始できません: <startReason>` を表示して return** する ([#1224](https://github.com/Idios/kobutachan-allaganeye/issues/1224)。`disabled` 属性だとクリックが発火せず、hover / focus しないユーザーには理由が伝わらない。inlineHint と同文にならないよう接頭辞を付ける)。`DisabledTooltip ... inlineHint` の常時表示と併用する。`startReason` (`サンプル動画では保存できません` / `自動検出中です` / `領域を指定してください` / `` 領域エラー: `` + 詳細 / `切り抜き対象が 0 件です` / `切り抜き中です` / `中断処理中です`) を表示する (§1.2)。見た目は CSS の `.primaryButton[aria-disabled='true']` で無効時と同じにする |
| 遷移トリガー | `onClick` → `startDisabled` なら `setDetectNotice` に `切り抜きを開始できません: ${startReason}` を渡すだけで subprocess を起動しない。enabled なら `handleStartCrop()` → `START_CLICKED` → `running`。Tauri `start_minimap` を invoke (`metadataPath` / `region` (`"X,Y,W,H"`) / `outputDir` / `namePattern` / `excludedIndexes` / `expectedMtimeMs` / `overwrite`)。進捗は `minimap-progress` イベントで受け取る |
| store mutation | resolve した `summary` に応じて `CANCEL_CONFIRMED` (`summary.cancelled`) / `EXPORT_ERROR` (`success === 0 && failure > 0`) / `PROGRESS_COMPLETE` (それ以外) を dispatch。**resolve / reject を問わず `finally` で `metadataStore.reloadFromDisk()`** (write-back が encode に先行するため) |
| 例外 / edge case | 開始時に前回の `detectNotice` / `cancelNotice` をクリアする。**dirty guard**: `metadataStore.dirty` なら subprocess を起動せず `detectNotice` で案内して return (§2.6 ヘッダ)。**exit 6 (CAS 衝突)**: `AppError('state.mtime_conflict')` を catch して ConflictModal (§2.6.17) を表示しつつ `CONFLICT_RESOLVED` で `idle` に戻す。`overwrite` は明示的な意図フラグで、通常経路は `overwrite: false` + `loadedMtimeMs`、ConflictModal の [上書きして再実行] のみ `handleStartCrop(true)` = `overwrite: true` + mtime 省略 (Rust 側は `overwrite: false` かつ mtime 欠落を fail-closed で reject する)。**GPU fallback**: `stage === 'fallback'` の progress で per-match notice を立てる (§2.6.16、[#899](https://github.com/Idios/kobutachan-allaganeye/issues/899))。起動時に `post_match` / `type_override === 'skip'` / `excluded` の match は `status: 'skipped'` で初期化する |

#### §2.6.5 [中断] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`styles.cancelButton`、ラベル `中断`) |
| 状態 | `running` のときのみ render。`cancelling` では disabled ではなく **非 render** になることで 2 度押しを防ぐ |
| 遷移トリガー | `onClick` → `handleCancelCrop()` = `CANCEL_CLICKED` を dispatch (`running` → `cancelling`) し、Tauri `kill_tracked_processes` を invoke する (minimap 専用の cancel command はなく、追跡中の子プロセスを一括 kill する共通 command を使う。reject は握り潰す) |
| store mutation | `start_minimap` が `summary.cancelled` で resolve すると `CANCEL_CONFIRMED` → `idle`。`reloadFromDisk()` は §2.6.4 の `finally` で共通に実行される |
| 例外 / edge case | §1.3 dirty guard の対象外 (crop は match 編集を伴わない append-only 操作。中断時点で完了した match のみ `minimap_regions` に write-back 済み)。kill が間に合わず subprocess が完走した場合は `cancelling` → `completed` (`PROGRESS_COMPLETE`) に落ちる。中断後は `data-testid="minimap-cancel-note"` で `.part.mp4`（実際の一時ファイル名は `.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）の削除可と、同じフォルダの次回書き出しで 1 時間より古い残骸を自動掃除することを案内する |

#### §2.6.6 progressBox

| 項目 | 内容 |
| --- | --- |
| 種類 | progress area (`styles.progressBox`)。`progressHeader` (ラベル + `done / total files` + 失敗数 + 全体 %) / `progressBar` + `progressFill` / `progressTime` (経過・残り) で構成 |
| 状態 | `running \|\| completed \|\| cancelling` で表示 (`completed` でも残り、`progressFillDone` が付く)。ラベルは `切り抜き中` / `中断中…` / `完了` |
| 遷移トリガー | `minimap-progress` イベント (`stage`: `encoding` / `done` / `error` / `fallback`) で `matchStates` を更新し、`countedMatches` に対する平均から `overallPercent` を算出する。phase 遷移自体は `start_minimap` の resolve が決める (§2.6.4) |
| store mutation | なし (local state `matchStates` / `cropStartMs` / `nowMs`) |
| 例外 / edge case | `post_match: true` の match 宛イベントは stray として drop し、match ごとに 1 回だけ `console.warn` する。`stage === 'error'` は per-match inline エラー (§2.6.16)、`stage === 'fallback'` は per-match notice に落ちる。残り時間は `running` かつ進捗 > 0 のときだけ算出し、それ以外は `—` を表示する。経過時間は `running` 中のみ 1 秒 tick で更新される |

#### §2.6.7 emptyNote (未実装)

| 項目 | 内容 |
| --- | --- |
| 種類 | **なし**。complete (§2.3.11) / preview (§2.4.15) と異なり、MinimapScreen には emptyNote 相当の early-return / 案内表示が存在しない |
| 状態 | `metadata === null` でも画面は通常どおり render される。`styles.listSection` (§2.6.15 / §2.6.16) だけが `metadata && (...)` で非表示になる |
| 遷移トリガー | — |
| store mutation | — |
| 例外 / edge case | 通常フロー (complete の [⬦ ミニマップ切抜き] §2.3.12 / export の [⬦ ミニマップ切抜きへ] §2.5.17) では `metadata !== null` が保証されるため到達しない。dev StateSwitcher 経由で `metadata === null` のまま入った場合、`countedMatches.length === 0` により §2.6.4 が `切り抜き対象が 0 件です` で disabled になるため誤操作はできないが、空である旨の案内は出ない (他 2 画面との非対称) |

#### §2.6.8 frame match select

| 項目 | 内容 |
| --- | --- |
| 種類 | `<select aria-label="frame match">`。option は `eligible` (= `post_match !== true` かつ `type_override !== 'skip'`) の match を `match NNN` 形式で列挙する |
| 状態 | 常時操作可能 (実行中の lock なし)。初期値は `eligible[0]?.index ?? null` |
| 遷移トリガー | `onChange` → `setFrameMatchIndex`。`useEffect` が該当 match の中点 (`edited?.start_time ?? start_time` と `edited?.end_time ?? end_time` の平均) へ `videoRef.current.currentTime` を seek する |
| store mutation | なし (local state `frameMatchIndex`) |
| 例外 / edge case | **領域を確認したいフレームへ切り替える control であり、切り抜き対象の選択ではない** (対象選択は §2.6.16 の checkbox)。§2.6.3 自動検出の「選択中の match」もこの値を指す。`eligible` が空だと option が 0 件になる。jsdom (テスト) では `currentTime` 代入が失敗しうるため try/catch で無視する |

#### §2.6.9 出力先 input

| 項目 | 内容 |
| --- | --- |
| 種類 | text input (`styles.outDirInput`、`aria-label="output directory"`、`styles.outDirRow` 内で §2.6.10 [参照…] と対) |
| 状態 | `disabled={isSample \|\| running \|\| cancelling}`。`DisabledTooltip disabled={isSample} reason={sampleReason} inlineHint` (§1.2) |
| 遷移トリガー | `onChange` → `setOutDir` |
| store mutation | なし (§1.1 例外の session-local config) |
| 例外 / edge case | default は `lastExportOutputDir ?? deriveDefaultOutDir(videoSource)`。export 画面 (§2.5.3 / §2.5.9) で一度書き出していればその出力先を引き継ぎ ([#893](https://github.com/Idios/kobutachan-allaganeye/issues/893))、未実行なら export と同じ [ExportScreen.tsx](../gui/src/screens/ExportScreen.tsx) の `deriveDefaultOutDir` (= `videoSource` の親ディレクトリ) に落ちる。fallback の基準は metadata.json のパス (`filePath`) ではなく **`videoSource` (= `selectedVideoPath ?? metadata?.source`)** である ([#928](https://github.com/Idios/kobutachan-allaganeye/issues/928))。GUI の detect フローは metadata.json を `<video dir>/<stem>_allaganeye/` に書くため、`filePath` 基準では試合動画と別の場所に出力されてしまう。動画がドライブの直下にあるときも、[#1172](https://github.com/Idios/kobutachan-allaganeye/issues/1172) によりドライブ相対の `E:` ではなく区切り文字付きのドライブルート (`E:\` / `E:/`) になる。手入力の `E:`（ドライブ相対）や相対パスは開始時に拒否し理由を表示する（[#1193](https://github.com/Idios/kobutachan-allaganeye/issues/1193)、§2.5.3 と同じ検証） |

#### §2.6.10 [参照…] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`styles.pickButton`、ラベル `参照…`) |
| 状態 | `disabled={running \|\| cancelling}`。`DisabledTooltip` の理由は `切り抜き中は出力先を変更できません` |
| 遷移トリガー | `onClick` → `handlePickDir()` = `@tauri-apps/plugin-dialog` の `open({ directory: true, multiple: false })`。選択されたら [path.ts](../gui/src/utils/path.ts) の `stripExtendedPathPrefix` を通して `setOutDir` |
| store mutation | なし |
| 例外 / edge case | ダイアログをキャンセルした (戻り値が string でない) 場合は何もしない。Windows の `\\?\` prefix は `stripExtendedPathPrefix` で除去する。**sample mode では §2.6.9 の input が disabled になる一方、本ボタンは disabled にならない** (実装側の非対称。選んでも書き出しは §2.6.4 で塞がれるため実害はない) |

#### §2.6.11 命名規則 input

| 項目 | 内容 |
| --- | --- |
| 種類 | text input (`styles.nameInput`、`aria-label="name pattern"`) + `styles.nameHint` の変数一覧 (`{idx}` / `{idx:03}` / `{start}` / `{type}` / `{date}`) + `NamePatternWarnings` ([NamePatternWarnings.tsx](../gui/src/components/NamePatternWarnings.tsx)、`role="status"`、`data-testid="name-pattern-warning"`) によるプレビュー警告 |
| 状態 | `disabled={isSample \|\| running \|\| cancelling}`。`DisabledTooltip disabled={isSample} reason={sampleReason} inlineHint`。警告: `issues.length === 0` なら非 render |
| 遷移トリガー | `onChange` → `setNamePattern`。default は `{idx:03}_{type}_{start}_minimap.mp4` |
| store mutation | なし (§1.1 例外の session-local config) |
| 例外 / edge case | 実際のファイル名生成は CLI (`allaganeye minimap`) 側が行う。GUI は `computeNamePatternIssues` ([namePatternSandbox.ts](../gui/src/utils/namePatternSandbox.ts)) で CLI preflight (層 1) を mirror した `NamePatternWarnings` をプレビュー表示するが、**書き出しはブロックしない** (最終 gate は CLI の exit 5、export の §2.5.5 と共通)。行は実際に CLI へ渡る `countedMatches` と同一の値で展開する。一覧 (§2.6.16) の表示名は [filename.ts](../gui/src/utils/filename.ts) の `formatMatchFilename` で `namePattern` を展開した結果 (export の §2.5.5 と同一ロジックを共有、#932) |

#### §2.6.12 errorMessage

| 項目 | 内容 |
| --- | --- |
| 種類 | inline alert (`styles.errorMessage`、`role="alert"`、固定文言 `切り抜きが失敗しました` と、reject で保持した理由 (`startError.message` と `InlineErrorHint` の `hint`)) |
| 状態 | `phase === 'error'` のみ表示。理由の行は reject 経路で保持したときだけ出る |
| 遷移トリガー | `EXPORT_ERROR` dispatch (= `summary.success === 0 && summary.failure > 0`、または `state.mtime_conflict` 以外の reject)。理由は開始時に消え、[再試行] (`RESTART`) でも消える |
| store mutation | 画面ローカルの `startError` |
| 例外 / edge case | summary 経路では失敗理由が per-match の `styles.listError` (§2.6.16) に出るため、画面レベルの理由行は出さない。`state.mtime_conflict` は ConflictModal 経路で理由行を出さない。reject の理由は Rust の `AppError.message` (CLI の stderr 末尾を含む) をそのまま出し、`ClipsScreen` / `IndicatorsScreen` と同形。1 件でも成功していれば `error` にはならず `completed` 扱いになり、部分失敗は §2.6.6 progressHeader の `(N 失敗)` と per-match マークで表現する (#1182) |

#### §2.6.13 [✓ 完了 — フォルダを開く] + openFolderError

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`styles.primaryButton`、ラベル `✓ 完了 — フォルダを開く`) + 失敗時の inline alert (`styles.errorMessage`、`role="alert"`) |
| 状態 | button は `phase === 'completed'` のみ render。alert は phase 非依存で `openFolderError !== null` のときに render される (本ボタン以外に `openFolderError` を立てる経路がないため、実際には `completed` 中にのみ現れる) |
| 遷移トリガー | `onClick` → `handleOpenFolder()` = Tauri `open_folder_in_explorer` に `outDir` を渡す |
| store mutation | なし (local `openFolderError`) |
| 例外 / edge case | 呼び出し前に `openFolderError` を clear し、reject 時は `toErrorState(e)` の message (hint があれば `（hint）` を併記) を表示し、非 AppError は `String(e)` を表示する。export の §2.5.11 と同型だが、minimap 側は専用の `styles.openFolderError` を持たず汎用 `styles.errorMessage` を使う |

#### §2.6.14 [再切り抜き] / [再試行] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button 2 種。[再切り抜き] = `styles.cancelButton` (`completed` のみ render) / [再試行] = `styles.primaryButton` (`error` のみ render) |
| 状態 | 各 phase で常時 enabled |
| 遷移トリガー | どちらも `matchStates` を空に戻して `RESTART` を dispatch → `idle`。[再切り抜き] は加えて `openFolderError` も clear する |
| store mutation | なし |
| 例外 / edge case | region / `outDir` / `namePattern` / `excluded` は保持されるため設定を微調整して再実行できる (export の §2.5.12 / §2.5.13 と同型)。**[再試行] は `openFolderError` を clear しない** (実装側の非対称。`completed` → `error` の遷移が存在しないため `error` phase で残留 alert に到達する経路は現状ない) |

#### §2.6.15 listHeader + bulk actions

| 項目 | 内容 |
| --- | --- |
| 種類 | `styles.listHeaderRow`: `styles.listCaption` (`切り抜き一覧 ⸱ N ファイル`) + `styles.listBulkActions` 内の [全選択] / [全解除] button (`styles.listBulkButton`、`aria-label="select all matches"` / `"deselect all matches"`) |
| 状態 | `bulkDisabled` = `isSample \|\| running \|\| cancelling \|\| eligibleCount === 0` (`eligibleCount` = `type_override !== 'skip'` かつ `post_match !== true` の件数)。`DisabledTooltip` の理由は `サンプル動画では保存できません` / `切り抜き中は変更できません` |
| 遷移トリガー | `onClick` → `toggleSelectAll(true \| false)` が `excluded` から eligible な match を一括削除 / 一括追加し、`detectNotice` をクリアする |
| store mutation | なし (local `excluded`) |
| 例外 / edge case | caption の件数は `countedMatches` (skip / post_match / excluded を除いた実行対象) の件数。bulk 操作は `type_override === 'skip'` と `post_match` の match を飛ばすため、それらの checkbox 状態は変わらない。`metadata === null` のときは `styles.listSection` ごと render されない (§2.6.7) |

#### §2.6.16 listItem

| 項目 | 内容 |
| --- | --- |
| 種類 | `<li className={styles.listItem}>` (`data-testid="minimap-row-${index}"`)。include checkbox (`styles.listCheckbox`、`aria-label="include match ${index}"`) / 状態マーク (`styles.listMark` + `listMarkDone` / `listMarkError`) / ファイル名 (`styles.listName`) / `styles.postMatchBadge` (`試合後`) / 長さ (`styles.listDur`) / 進捗バー (`styles.listProgress` + `listProgressFill` / `listProgressFillDone`) / per-match エラー (`styles.listError`、`role="alert"`) / fallbackNotice (`styles.listError`、`role="status"`、`data-testid="minimap-fallback-notice-${index}"`) |
| 状態 | マークは `post_match` → `—` / `done` → `✓` / `running` → `●` / `error` → `!` / `skipped` → `—` / それ以外 → `○`。checkbox は `disabled={isSample \|\| type_override === 'skip' \|\| post_match \|\| running \|\| cancelling}` で、`checked` は skip / post_match / excluded のいずれにも該当しないときのみ true。進捗バーは `running \|\| completed \|\| status === 'done' \|\| status === 'error'` のときだけ render される。`post_match` 行は `styles.listItemPostMatch` (減光) + `data-post-match="true"` |
| 遷移トリガー | checkbox `onChange` → `toggleMatchExclusion(index)` が local `excluded` の in/out を切り替え、`detectNotice` をクリアする。進捗 / エラー / fallbackNotice は `minimap-progress` イベント由来 |
| store mutation | なし (local `excluded` / `matchStates`) |
| 例外 / edge case | **GPU fallback notice** ([#899](https://github.com/Idios/kobutachan-allaganeye/issues/899)): `stage === 'fallback'` の progress を受けると `message` (無ければ `` `${fallback_from ?? 'GPU encoder'} 失敗、libx264 で再試行` ``) を per-match に刻む。あわせて status を `running` に倒す (NVENC の初期化失敗は 1 frame も encode せずに落ちるため fallback がその match の**最初の** event になるのが通常ケースで、prior を保つと `○` (pending) のまま「libx264 で再試行中」と出る矛盾表示になる)。libx264 で encode をやり直すため進捗が 0% に戻ること自体は正しい挙動。`role="status"` の非 assertive 通知として [tokens.css](../gui/src/styles/tokens.css) の `--ae-gold-bright` 色で表示する。per-match エラー文字列は 120 文字で切り詰める。表示ファイル名は §2.6.11 の `namePattern` を `formatMatchFilename` ([filename.ts](../gui/src/utils/filename.ts)) で展開した結果 (`{idx:03}` / `{idx}` / `{type}` / `{start}` / `{date}` を置換。`{start}` は `MM-SS` / `H-MM-SS` 形式で、`m.edited` があるときは編集後の `start_time` を使う、#932) |

#### §2.6.17 ConflictModal (minimap-local)

| 項目 | 内容 |
| --- | --- |
| 種類 | modal (`styles.conflictBackdrop` / `styles.conflictPanel`、`data-testid="conflict-modal"`、`role="dialog"` + `aria-modal="true"` + `aria-labelledby`)。共通 `ConflictModal` component ではなく MinimapScreen 内のローカル実装 |
| 状態 | `showConflict === true` のみ render。`useFocusTrap` / `useEscapeKey` ([#587](https://github.com/Idios/kobutachan-allaganeye/issues/587)) を共通 modal と同じく適用し、Escape で閉じる |
| 遷移トリガー | `start_minimap` が `AppError('state.mtime_conflict')` で reject → `setShowConflict(true)` + `CONFLICT_RESOLVED` (§2.6.4) |
| store mutation | modal 表示前に §2.6.4 の `finally` が `reloadFromDisk()` を済ませている。modal のボタン自身は store を触らない |
| 例外 / edge case | 選択肢は **2 つだけ**: [上書きして再実行] (`handleStartCrop(true)` = mtime 省略で再実行) と [閉じる（既にリロード済み）] (modal を閉じるのみ)。表示時点でリロード済みのため「リロード」専用ボタンは存在しない。Escape / [閉じる] のいずれでも phase は `idle` のままで、§2.6.4 から通常経路 (`overwrite: false`) で再実行できる |

#### §2.6.18 [◀ 一覧へ] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button (ラベル `◀ 一覧へ`)。CSS Module class を持たない素の `<button>` |
| 状態 | 常時 enabled |
| 遷移トリガー | `onClick` → `navigate('complete')` |
| store mutation | `appStateStore.screen='complete'` |
| 例外 / edge case | §1.3 の dirty confirm は本画面が metadata を編集しないため対象外。**`running` / `cancelling` 中も enabled** で、export の §2.5.1 のような実行中 disable / DisabledTooltip を持たない。実行中に離脱すると `minimap-progress` の listener は unmount で解除される一方 Python subprocess は kill されないため、進捗表示を失ったまま crop が継続する (実装側のギャップ) |

### §2.7 indicators (#1106 Phase 2)

**status**: `idle | running | complete | error`。画面ローカルの reducer ではなく [`indicatorsStore.ts`](../gui/src/state/indicatorsStore.ts) の `IndicatorsStatus` をそのまま表示する (実行 state を Phase 1 で store に集約した設計)。

- `idle` → `running`: [⬦ 検出を開始] (§2.7.1) が `start(req)` を呼ぶ
- `running` → `complete`: `start_indicators` が complete payload で resolve
- `running` → `error`: 非 0 exit で reject (`subprocess.exit_failed` / `validation.range_invalid` / `state.mtime_conflict` / `subprocess.cancelled` 等)
- `complete` / `error` → `running`: [再検出] (§2.7.9) / [再試行] / [この領域で再実行] (§2.7.6) が再び `start(req)` を呼ぶ (`reset()` は挟まない)
- `running` 中の `start()` / `reset()` は store が拒否する (code `indicators.busy`)。run を重ねると run id を持たない進捗 payload が混線するため

**store**: `indicatorsStore` から `status` / `metadataPath` / `phase` / `processedSeconds` / `totalSeconds` / `etaSeconds` / `layout` / `events` / `error` を読み `start` / `cancel` を呼ぶ。`appStateStore` から `navigate` / `setPendingSeekSeconds` / `openPreviewFor` / `selectedVideoPath` を、`metadataStore` から `metadata` / `filePath` / `loadedMtimeMs` を読む。

**推定残り時間 (#1140)**: progressBox の下に `残り約 mm:ss` を出す (`data-testid="indicators-eta"`)。値は CLI の `eta_s` をそのまま表示し、GUI 側で再計算しない (走査はチャンク並列なので、GUI が「経過時間 ÷ 進捗」で計算するとワーカー数の違いを反映できない)。`eta_s` が来ていないフレーム (scanning 開始行など) では行ごと非表示。

**結果のスコープ (review R1) / 永続化された結果の表示 (#1141)**: 結果は「どの metadata.json 向けか」でスコープする。run を起こした path は `indicatorsStore.metadataPath` が保持し、画面は `metadataStore.filePath` と比較する。**store にこのファイル向けの結果が無いときは、metadata.json に永続化された `events[]` / `indicator_layout` を結果として表示する**（`detect --indicators` が書いた結果で、毎回 [検出を開始] に戻さない）。

| 条件 | 表示 |
| --- | --- |
| 一致 (`metadataPath === filePath`) | 通常の status をそのまま表示（store が優先） |
| 不一致 + `complete` / `error` + metadata に `events` あり | `complete` として **metadata の結果**を表示 |
| 不一致 + `complete` / `error` + metadata に `events` 無し | `idle` 扱いにし、結果とエラーを隠す (新しい run は開始できる) |
| 不一致 + `running` | §2.7.11 の「別の動画の検出が進行中」ブロックに切替 |

`events` が**空配列でも「走査済み」**として `complete` にする（0 件という結果を出し直させる意味がない）。判定は `Array.isArray(metadata.events)` で、キー欠落のみ `idle`。

不一致時に結果を隠す理由は、録画 A → B と切り替えたときに A の行を押すと **B の存在しない match index / 時刻** へシークし得るため。走行中の run は store が listener の寿命を持つので止めず、§2.7.11 で `[中断]` の逃げ道を出す。

**mtime CAS**: `start()` には `expectedMtime` として `metadataStore.loadedMtimeMs` を渡す (§2.6.4 と同じ契約。書込前に metadata.json が外部変更されていれば CLI が exit 6 で拒否する)。

**write-back 後の store 追従 (review R1)**: CLI は `indicator_layout` を metadata.json に atomic write-back する。成功して `wrote_metadata === true` のとき、画面は `metadataStore.refreshFromDiskPreservingEdits()` を呼んで mtime と disk 側のフィールドを取り込む。これをやらないと、次の [再検出] が **自分の write を外部変更とみなして** exit 6 で失敗し、preview の [適用] も偽の競合になる。

`refreshFromDiskPreservingEdits()` は `reloadFromDisk()` と違い **未適用の編集を捨てない**: disk に存在しない GUI-only フィールド (`name` / `type_override` / `edited`) は index 一致で in-memory 側から引き継ぎ、`dirty` も変えない (§2.6 の `reloadFromDisk()` は `dirty` を落とすため、ここでは使わない)。走行中に別の録画が load された場合 (画面は unmount 済みでも promise は生きている) は、そのファイルを A の write-back で refresh しない。

**dirty / silent loss**: match 編集を行わない上、write-back 後の refresh は編集バッファを保持するので、in-memory の編集が本画面の実行で失われることはない (§1.3 の dirty confirm は対象外)。

**sample mode**: `filePath === null` では CLI を実行できないので [⬦ 検出を開始] / [再検出] / [再試行] を disabled にし、§1.4 の理由 `サンプル動画では検出を実行できません` を DisabledTooltip (inlineHint) で出す。`SampleModeBanner` は `styles.screen` 直下に常設。

**metadata 不在**: `metadata === null` (§3.3 の entry-time 特殊状態) は `metadata.json が読み込まれていません。先に検出を実行してください。` の note + [◀ 一覧へ] のみを出す。

#### §2.7.0 画面を開く前提 / 開いた後の定常状態 (#1141)

**前提**: 画面は常に開ける。動作を決めるのは次の 3 点で、満たせないときは走査を開始せず、その理由を出す。

| # | 前提 | 満たさないとき |
| --- | --- | --- |
| 1 | `metadata.json` が読み込まれている | `indicators-metadata-missing` note + [◀ 一覧へ] のみ |
| 2 | 実ファイルモード (`filePath !== null`、sample mode でない) | 結果は読めるが [⬦ 検出を開始] / [再検出] / [再試行] を disabled にし、§1.4 の理由を出す |
| 3 | 同じファイル向けの走査が走っていない | 自ファイル向けは progress、別ファイル向けは §2.7.11 のブロック |

**キャッシュ**: `detect` / `split` の検知キャッシュが hit し、既存 `metadata.json` に妥当な `indicator_layout` / `events[]` があるとき、CLI は走査を省略して結果を再利用する (`allaganeye/detection/indicator_stage.py` の `reuse_indicators`)。GUI 側に「再利用された」ことを示す状態は持たない — 画面から見ると**最初から結果がある**だけで、開いた直後は `complete` になる。再走査したいときは検知を `--no-cache` で回す (本画面の [再検出] は通常どおり走査する)。

**設定 (詳細設定の KO / ASSIST ON / OFF)**: 検出時の ON / OFF は `metadata.json` の `indicator_status` に残る (値の意味と writer は [`metadata-spec.md`](metadata-spec.md) §`indicator_status` が正)。開いた直後の状態はこの値と `events[]` の有無で決まる。

| `indicator_status` | `events[]` | 開いた直後 |
| --- | --- | --- |
| `detected` | 配列 (0 件を含む) | `complete`。0 件でも「走査済み」として §2.7.4 / §2.7.5 を出す |
| `skipped` | 無し | `idle` + `indicators-skipped-note` (詳細設定 OFF のまま検出した事実を出す) |
| `failed` | 無し | `idle` + `indicators-previous-failure` (`warnings[]` の `indicators_failed.context.error`) |
| キー欠落 | 無し | `idle` (旧 writer の metadata。未実行と OFF を区別できない) |
| 任意 | 配列あり | `complete` として **metadata に永続化された結果** を表示 (§2.7 ヘッダのスコープ表。store 由来との区別は注記しない) |

`events[]` がある場合は `indicator_status` より優先する — status は **events が無いときの理由付け** であり、`skipped` / `failed` でも妥当な `events[]` が残っていれば結果を出す ([`metadata-spec.md`](metadata-spec.md) §`indicator_status` の「events 優先」)。

**開いた後の定常状態**: `idle` は開始ボタン + [戻る] のみ。`complete` は件数サマリ (§2.7.4) + イベント一覧 (§2.7.5) + [再検出] + イベントが 1 件以上あれば [⬦ クリップを切り抜く] (→ `navigate('clips')`)。走行状態 (`running`) は store が持つ値で、画面を開き直しても復元しない。

**前提を満たす操作 (ユーザー操作)**: 結果が無い (`idle`) ときは [⬦ 検出を開始] で走査する (成功すると metadata.json に write-back され、次回は `detected`)。詳細設定 OFF のまま検出した場合はこの画面から検出するか、録画を選び直して詳細設定 ON で検出し直す。前回失敗した場合 (`indicator_status: "failed"` で開いた `idle`) は同じ [⬦ 検出を開始] で再走査する (領域の指定は、その run が失敗したときに出る §2.7.6 のフォームから行う。セッションをまたいだ失敗の履歴から領域を復元しない)。同梱テンプレートを更新した後などに再走査したいときは、検知を `--no-cache` で回す (検知キャッシュごと捨てるため再利用もされない)。

#### §2.7.1 [⬦ 検出を開始] / [再検出] / [再試行]

| 項目 | 内容 |
| --- | --- |
| 種類 | button。`[⬦ 検出を開始]` (idle / 中断ノート) は primary、`[再検出]` (complete) / `[再試行]` (error) は同じ `runIndicators()` を呼ぶ secondary |
| 状態 | `runDisabled = filePath === null` (§1.4 sample mode)。`running` 中は描画しない (store が再入を拒否するため) |
| 遷移トリガー | `onClick` → `start({ metadataPath: filePath, expectedMtime: loadedMtimeMs })` |
| store mutation | `indicatorsStore.start()` (成功して `wrote_metadata === true` なら完了後に `metadataStore.refreshFromDiskPreservingEdits()` も呼ぶ — §2.7 ヘッダ「write-back 後の store 追従」) |
| 例外 / edge case | §1.2: disabled 理由は DisabledTooltip + `inlineHint`。`start()` の reject は画面側で握り潰す (store が `error` を保持し、画面は status / error だけを見る二重表示防止) |

#### §2.7.2 [中断] ボタン

| 項目 | 内容 |
| --- | --- |
| 種類 | button (`styles.cancelButton`) |
| 状態 | `running` 中のみ描画 |
| 遷移トリガー | `onClick` → `cancel()` (`kill_tracked_processes` invoke + spawn 前 cancel の記録) |
| store mutation | `indicatorsStore.cancel()` (status は `running` のまま) |
| 例外 / edge case | 中断は走行中の `start()` の reject (`subprocess.cancelled`) で `error` に着地する。ユーザー操作なので §2.7.7 の赤いエラーではなく §2.7.8 の中立表示に分岐する |

#### §2.7.3 progressBox (phase + 進捗)

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="status"` の progress block (`data-testid="indicators-progress"`) + progress bar |
| 状態 | `running` 中のみ描画。phase は `calibrating` → `探索領域を解決中` / `scanning` → `KO / ASSIST を走査中` / `null` → `準備中` |
| 遷移トリガー | `indicators-progress` event (`{phase, layout?}` または `{phase: 'scanning', processed_s, total_s}`) で store の `phase` / `processedSeconds` / `totalSeconds` が更新 |
| store mutation | なし (表示のみ) |
| 例外 / edge case | `processedSeconds === null` の間は時刻を `—` にし、`totalSeconds === null` の間はパーセントを 0% にする (走査開始前は総尺が未確定)。時刻表示は `fmtTime` で `mm:ss / mm:ss` |

#### §2.7.4 KO / ASSIST サマリ + 探索領域の provenance

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="status"` の件数表示 (`data-testid="indicators-summary"`) + 小さな出典表示 (`data-testid="indicators-layout-source"`) |
| 状態 | `complete` 中のみ描画。`KO n / ASSIST m` は `events` の `signal_id` (`ko_indicator` / `assist_indicator`) を数えるだけ。未知の `signal_id` は数えない |
| 遷移トリガー | `complete` payload の `events` / `layout` で更新 |
| store mutation | なし |
| 例外 / edge case | provenance は `layout.source` を `自動解決 (anchor)` / `手動指定 (--region)` に対応。`layout === null` は `不明` (実装上 reach しない防御) |

#### §2.7.5 イベント一覧 (match 別のグループ + 行)

| 項目 | 内容 |
| --- | --- |
| 種類 | `match_index` ごとのグループ (container の `data-testid="indicators-group-<index>"`。試合外は `indicators-group-outside`) + `<ul>` 内の行。行は `<button>` (試合に属する行) 又は `<div data-navigable="false">` (試合外) |
| 状態 | `complete` かつ `events.length > 0` のとき描画。`events.length === 0` は §2.7.10 の明示的な空メッセージ |
| 遷移トリガー | 行の `onClick` / Enter / Space (button の既定挙動) → `openPreviewFor(match_index)` → `setClipRange({...window, matchIndex, position, baseline})` + `setPendingSeekSeconds(event.timestamp)`（`openPreviewFor` が `clipRange` を落とすので後に設定する、#1229 review 1-3）。**#1139 以降は試合境界ではなくクリップ範囲モードで開く**（`position` は `metadata.events` の 1 始まり位置。`window` は `planClipWindows()` の計画区間（保存済みの手動上書き → 無ければ前後マージン・束ね・試合区間クランプ込み）で、plan の値が無ければ `eventClipWindow()` にフォールバック。`baseline` は `planClipBaseline()` の自動範囲）。グループ順は match index 昇順 + 試合外 (`null`) が末尾、グループ内は `timestamp` 昇順 |
| store mutation | `appStateStore.pendingSeekSeconds` / `setClipRange` / `openPreviewFor` (`selectedMatchIndex` + `screen='preview'`) |
| 例外 / edge case | §2.4.17 の one-shot seek で消費される。`match_index === null` (試合外) の行は遷移先が無いため button にせず keyboard でも到達しない (tooltip で理由を出す)。行は `role="button"` を持つので Tab / Enter で全件操作できる (a11y: button の可視名は `KO 00:00:12 - 00:00:13 をプレビューで開く`)。時刻は `fmtEventTime` で `hh:mm:ss` (#127)。**未知の `signal_id` のイベントは行ごと描画しない** (前方互換、#127 §4-3)。`clipRange.position` は `signal_id` + `timestamp` で `metadata.events` から引く（未適用の検出結果では見つからず `position: null` = 参照のみ） |

#### §2.7.6 領域フォーム (X / Y / W / H + [この領域で再実行])

| 項目 | 内容 |
| --- | --- |
| 種類 | 数値入力 ×4 (`aria-label` は minimap §2.6.2 と同じ `region x` / `region y` / `region width` / `region height`) + [この領域で再実行] button。`data-testid="indicators-region-form"` |
| 状態 | `status === 'error'` かつ (`isLayoutResolutionFailure(error)` または直前の run が `--region` 付き) のときのみ描画 |
| 遷移トリガー | 入力 → local state (文字列のまま保持) / [この領域で再実行] → `validateRegionInputs()` → 問題なければ `start({ ..., region })` |
| store mutation | `indicatorsStore.start()` (region 付き) |
| 例外 / edge case | **判定基準**: CLI exit 4 (探索領域の解決失敗) は Rust 側で `subprocess.exit_failed` に写像され `code` だけでは他の異常終了と区別できないため、CLI 文言 `探索領域を解決できませんでした` との AND で判定する。**client-side 検証**: 4 フィールドすべて `0 以上の整数`、W は 20px 以上 / H は 2px 以上 (CLI `layout_from_bar_region` の下限)。違反は InlineErrorHint (`role="alert"`) で表示し `start()` を呼ばない。`--recalibrate` とは排他なので同時には渡さない (CLI が exit 5) |

#### §2.7.7 errorMessage (phase=error)

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="alert"` のエラーボックス (`data-testid="indicators-error"`)。1 行目は固定の `検出に失敗しました`、2 行目は `error.message`、3 行目は `InlineErrorHint` (§1.5) |
| 状態 | `status === 'error'` かつ `error.code !== 'subprocess.cancelled'` のとき描画 |
| 遷移トリガー | store の `error` 更新に追従 |
| store mutation | なし |
| 例外 / edge case | hint が無い error では `InlineErrorHint` が null を返し 2 行表示になる。§1.5.1 の hint slot 規約に準拠 (ConflictModal ではないので `state.mtime_conflict` もこのボックスに出る) |

#### §2.7.8 中断ノート (`subprocess.cancelled`)

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="status"` の中立領域 (`data-testid="indicators-cancelled"`) + [⬦ 検出を開始] / [戻る] |
| 状態 | `status === 'error'` かつ `error.code === 'subprocess.cancelled'` のとき |
| 遷移トリガー | [⬦ 検出を開始] → §2.7.1 と同じ `start()` |
| store mutation | `indicatorsStore.start()` |
| 例外 / edge case | store の契約上、中断も `error` に着地する。ユーザー操作を赤い alert で失敗扱いにしないための分岐 (§2.7.7 とは排他) |

#### §2.7.9 [再検出] / [◀ 一覧へ] / [戻る]

| 項目 | 内容 |
| --- | --- |
| 種類 | button。`[再検出]` は `complete` 用 (§2.7.1 と同じ `start()`)、`[◀ 一覧へ]` は header の常設 back、`[戻る]` は idle / 中断ノート内の secondary |
| 状態 | 常時 enabled (`[再検出]` は sample mode で disabled) |
| 遷移トリガー | `[再検出]` → `start()` / `[◀ 一覧へ]`・`[戻る]` → `navigate('complete')` |
| store mutation | `indicatorsStore.start()` / `appStateStore.screen='complete'` |
| 例外 / edge case | `[再検出]` を置く理由は **complete が行き止まりにならない** ため (画面を離れて戻っても store は `complete` のままで、他に再実行の入口が無い)。[◀ 一覧へ] は `running` 中も enabled で、離脱しても subprocess は止まらない (§2.6.18 と同じギャップ) |

#### §2.7.10 header (caption / title / path display)

| 項目 | 内容 |
| --- | --- |
| 種類 | header block ([IndicatorsScreen.tsx](../gui/src/screens/IndicatorsScreen.tsx) の `styles.header`)。`[◀ 一覧へ]` + path 表示 (`data-testid="indicators-path"`) + caption `KO / ASSIST 検出` + title + purpose |
| 状態 | 常時描画 (`metadata === null` の entry 特殊状態を除く)。`videoSource` 不在 (sample mode 等で `selectedVideoPath` も `metadata.source` も null) のとき path 表示のみ非 render |
| 遷移トリガー | なし (表示専用) |
| store mutation | なし |
| 例外 / edge case | §1.6 準拠: `videoSource` を `splitPath()` で分解し primary (fileName) + secondary (parentDir 左側省略) + container の `title={videoSource}`。カスタム title bar は持たない (ウィンドウ chrome は Tauri ネイティブ) |

#### §2.7.11 「別の動画の検出が進行中」ノート

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="status"` のノート (`data-testid="indicators-other-file-running"`) + [中断] button |
| 状態 | `indicatorsStore.status === 'running'` かつ `indicatorsStore.metadataPath !== metadataStore.filePath` のとき (§2.7 ヘッダのスコープ表) |
| 遷移トリガー | [中断] → `cancel()`。走行中の run が完了すると `status === 'complete'` + 別 path になるので、次 render で `idle` (開始ボタン) に戻る |
| store mutation | `indicatorsStore.cancel()` |
| 例外 / edge case | 進捗 (phase / `processed_s`) も run のものなので **出さない**。store は run の重なりを拒否する (`indicators.busy`) ので、待つか中止するしかないことを明示するため [中断] を必ず出す。run は止めずに放置しても state は壊れない (結果は別 path のまま隠れる) |

### §2.8 clips (#1131 Phase B2)

**status**: `idle | running | complete | error`。画面ローカルの reducer ではなく [`clipsStore.ts`](../gui/src/state/clipsStore.ts) の `ClipsStatus` をそのまま表示する (§2.7 と同じ設計)。

- `idle` → `running`: 行の [⬦ 切り抜く] (§2.8.3) または一括の [⬦ 上位 N 件を切り抜く] が `start(req)` を呼ぶ
- `running` → `complete`: `start_clips` が summary で resolve (`failure > 0` でも resolve し、結果ボックスで件数を見せる)
- `running` → `error`: 非 0 exit で reject (`subprocess.exit_failed` / `validation.range_invalid` / `subprocess.cancelled` 等)
- `complete` / `error` → `running`: 別の行の [⬦ 切り抜く] / §2.8.6 の [上書きして切り抜く] が再び `start(req)` を呼ぶ (`reset()` は挟まない)
- `running` 中の `start()` / `reset()` は store が拒否する (code `clips.busy`)。run を重ねると run id を持たない進捗 payload が混線するため

**store**: `clipsStore` から `status` / `metadataPath` / `progress` / `result` / `error` / `failures` を読み `start` / `cancel` を呼ぶ。`appStateStore` から `navigate` / `setPendingSeekSeconds` / `setClipRange` / `openPreviewFor` / `selectedVideoPath` を、`metadataStore` から `metadata` (`events`) / `filePath` / `dirty` を読む。

**候補の正は `metadata.events`**: `indicatorsStore.events` ではなく metadata.json を SSoT にする (再起動しても候補が残る)。`collectClipCandidates()` は 1. 未知の `signal_id` (§1.5 の前方互換 §4-3)、2. `match_index === null` (`試合区間へクランプできない`) を落とし、`position` は **元の `events[]` の 1 始まり位置** を保つ。

**実行の単位 (Q2 C)**: 通常表示の行は `eventIndexes: [position]` を渡し、CLI は索引を含むクリップ全体 (束ねられた仲間を含む) を書き出し、クリップ番号は計画時のまま (振り直さない — 別のイベントが同じ `{idx}` を指して既存ファイルを潰さないため)。上位 N 表示の行は `rank: true` + `top: N` + `eventIndexes: [position]` で、同じ N の一括計画から該当するハイライト単位のクリップを rank 番号のまま 1 本切る (CLI `--rank --top N --event-index`)。一括は `--rank --top N` でまとめて書き出す。

**session-local config**: 前後秒数 (`pre` / `post`)・束ね幅 (`gap`)・形式 (`codec`)・並び順・上位 N の入力値は match 編集ではない一時設定なので `metadataStore` に commit しない (§3.4 の §1.1 例外と同じ扱い)。ただし前後秒数と束ね幅は **`appStateStore.clipMargins` に置く** (#1156)、並び順と上位 N の入力値も **`appStateStore.clipSortMode` / `clipTopText` に置く** (Codex review 2026-12-15): `ClipsScreen` の local state にすると preview へ遷移して戻る間に既定値へ戻り、クリップ範囲エディタが表示した「自動範囲」と実際に切り抜く区間が食い違う / 上位 N 表示の行から切り抜く要求が通常の `--event-index` に戻る。形式 (`codec`) は同画面に留まる設定なので local state のまま。

**dirty / sample mode**: [⬦ 切り抜く] は `filePath === null` (§1.4) または `dirty === true` で disabled。CLI は **disk の metadata.json** を読むため、未適用の編集があると in-memory の `events[]` と位置がずれて**別のイベントを切り抜き得る**。理由文は §2.8.2 のノートに出す。

**spawn 直前の mtime 照合**: 同じ理由で、`dirty` が false でも `events[]` が**外部プロセスに書き換えられて**いる可能性がある (別端末で `allaganeye indicators` を回す等)。[⬦ 切り抜く] は spawn 前に `get_metadata_mtime` で disk の mtime を照合し、`loadedMtimeMs` と一致しなければ実行せず `refreshFromDiskPreservingEdits()` で候補を読み直して注意書き (`data-testid="clips-stale-note"`) を出す。mtime を取れないときも fail-closed で実行しない。

**CLI 側の read-time CAS**: 上の照合と spawn の間にも外部変更は入り得るので、`start_clips` は `expectedMtime` (CLI `--expected-mtime`) を**常に**渡し、CLI が metadata.json の読み取り前後の mtime 一致を検証する。不一致は CLI exit 6 → `state.mtime_conflict` で、位置が古いまま別のイベントを切り抜く経路は閉じている。

**表示する範囲 = 実際に書かれる範囲**: 行の「範囲」とプレビューの `clipRange` は、通常表示では `planClipWindowsDetailed()` の戻り値を使う（`events[].clip_start` / `clip_end` が両方あればその区間を優先し、束ねの対象外にする — #1139）。これは CLI (`allaganeye/export/clips.py` の `plan_clips`) の **近接束ね (束ね幅 `max(gap, pre + post)`、既定 20 秒。GUI の束ね入力で変更可。`--gap` は不足分を足す値) + 試合区間クランプ** を GUI 側で鏡にしたもの (codex review 2026-11-17)。**上位 N 表示**では `planRankedHighlightClips()`（CLI `plan_highlight_clips` + `rank_clips` の鏡）を `top` 付きで使い、1 ハイライト = 1 クリップの区間と順位（ファイル番号）を表示する（#1229 ae-eval3 M2/M3 / ae-eval4 N4）。手動範囲はそのハイライトのクリップを**包絡**（最初の開始〜最後の終了）に置き換え、包絡の外のイベントは書かず行に件数と時刻を注記する（ae-eval4 N5）。重なりの分割は**選んだ N 本の中だけ**で、守る区間（イベント区間 / 手動範囲）の順に並べ、他のクリップに丸ごと包含されるクリップを除いた隣り合う組を対象に、双方の守る区間を保てる境界（重なる部分の中点を守る区間の端で挟んだ秒数）で、分割前後の和集合が変わらないときだけ分ける（和集合が減る厳密な包含・守る区間の重なり・隣り合わない組は重なったまま残し、端が揃う包含・同一区間は分ける。0 幅の守る区間は境界を 1 センチ秒ずらすか分けない、ae-eval4 N1/N4 / ae-eval6 X1 / ae-eval7 clip-plan7-01 / ADV-04）。単独イベントの前後だけを見せると「表示と違う長さのファイルが出る」ため。**通常表示・上位 N 表示とも CLI と同じ 0.01 秒丸め**（Python の `round(..., 2)` 相当の偶数丸め `round2`）を両端に適用し、**丸めた後**の両端で 0 幅（`end <= start`）を判定する（N20 / 設計監査。JS の half-up では 0.005 秒の端で CLI と食い違うため）。鏡にしている都合上、CLI 側の束ね / クランプ規則を変えたら本関数も同時に直す必要がある。

#### §2.8.0 画面を開く前提 / 開いた後の定常状態 (#1141)

**前提**: 画面は常に開ける。候補一覧の表示と切り抜きの実行を決めるのは次の 4 点。

| # | 前提 | 満たさないとき |
| --- | --- | --- |
| 1 | `metadata.json` が読み込まれている | `clips-metadata-missing` note + [◀ 一覧へ] のみ |
| 2 | 切り抜き候補が 1 件以上 (`events[]` のうち `match_index` が非 null かつ既知の `signal_id`) | 候補 0 件の空状態 (下の理由表)。画面は開ける |
| 3 | 実行は `filePath !== null` かつ `dirty === false` | 一覧は読めるが [⬦ 切り抜く] を disabled にし、§2.8.2 の理由を出す |
| 4 | 同じファイル向けの切り抜きが走っていない | 自ファイル向けは progress、別ファイル向けは `idle` 扱い + 実行不可ノート + [中断] (§2.8.2) |

**キャッシュ / 設定**: 候補の正は検知キャッシュではなく `metadata.json` の `events[]`。検知キャッシュが hit して KO / ASSIST の結果が再利用された run では `events[]` が既に書かれているので、**開いた直後から候補が並ぶ**。詳細設定で KO / ASSIST を OFF にした検出では `events[]` が無く、`indicator_status: "skipped"` が残る ([`metadata-spec.md`](metadata-spec.md) §`indicator_status`)。

**候補 0 件の理由 (`data-testid="clips-empty"` の `data-reason`)**: 「イベントが無い」を 1 文言に潰すと、詳細設定 OFF のまま検出したユーザーを「先に検出してください」で誤誘導する。次の 5 分岐で出す。

| 条件 | `data-reason` | 文言 / 導線 |
| --- | --- | --- |
| `indicator_status === "failed"` かつ `events` 無し | `indicator-failed` | 「KO / ASSIST の検出に失敗しました（試合の分割は完了しています）」+ `warnings[]` の `context.error` + [⬦ KO / ASSIST を検出] |
| `indicator_status === "skipped"` かつ `events` 無し | `indicator-skipped` | 「詳細設定で KO / ASSIST 検出を OFF のまま検出したため…」+ [⬦ KO / ASSIST を検出] |
| `events` キー欠落 (`indicator_status` も無し) | `not-scanned` | 「まだ検出していません（詳細設定で OFF のまま検出した場合もここに出ます）」+ [⬦ KO / ASSIST を検出] |
| `events: []` | `no-events` | 「検出されませんでした（0 件）」+ [⬦ KO / ASSIST を再検出] |
| `events` はあるが使える候補 0 | `no-usable-events` | 「切り抜ける KO / ASSIST がありません（試合区間の外 / 未対応の種類）」+ [⬦ KO / ASSIST の一覧を見る] |

導線はどの分岐も `navigate('indicators')` (§2.7)。sample mode ではボタンを出さない (§1.4)。`events[]` 内の試合外件数は別途 §2.8.2 のノートで出す (理由表 5 行目と重なるときは両方出す)。

**開いた後の定常状態**: `idle` (run 無し)。前後秒数 10 / 10・束ね 0・形式 `copy` のフォーム (§2.8.1)、候補の試合別一覧 (§2.8.3)。前回の run 結果は `clipsStore.metadataPath === metadataStore.filePath` のときだけ `complete` として残る (§2.8 ヘッダ)。

**前提を満たす操作 (ユーザー操作)**: 候補が無いときは空状態の導線で §2.7 に移り検出する (write-back 後は `refreshFromDiskPreservingEdits()` で metadata が追従するので、戻ると候補が並ぶ)。`dirty` のときは preview で [適用] してから戻る (§1.3)。外部プロセスが metadata.json を書き換えた場合は、[⬦ 切り抜く] の spawn 前 mtime 照合が読み直しを促す (§2.8 ヘッダ)。

#### §2.8.1 前後秒数 / 束ね / 形式のフォーム

| 項目 | 内容 |
| --- | --- |
| 種類 | 数値入力 ×3 (`aria-label` は `前 (秒)` / `後 (秒)` / `束ね (秒)`) + セレクト (`aria-label="形式"`、`無劣化 (copy)` / `再エンコード (h264)`)。初期値は `appStateStore.clipMargins` (既定 10 / 10 / 0 秒) と `copy` |
| 状態 | 常時 enabled (走行中も値を変えられるが、実行中の run には影響しない) |
| 遷移トリガー | 入力 → local state (文字列のまま保持) → §2.8.2 / §2.8.3 のクリック時に `validateMargins()` / `validateGap()` で検証。**3 値がすべて妥当なら `appStateStore.setClipMargins` に載せ**、表示中の `planClipWindows()` に即時反映する |
| store mutation | `appStateStore.setClipMargins` (#1156)。`metadataStore` には書かない (§2.8 ヘッダ) |
| 例外 / edge case | 受理値は 3 つとも `^\d+(\.\d+)?$` (0 以上の整数 / 小数)。負値・空・指数表記は CLI が exit 5 で拒否するため、GUI が先に弾く。違反は §2.8.4 の `role="alert"` に出す。**不正な入力中は store の直前の有効値を維持する** (クリップ範囲エディタの baseline 計算に使うため) |

**copy のキーフレーム丸め注記 (#1131 受け入れ条件)**: `codec === 'copy'` のときフォームの下に `data-testid="clips-copy-note"` の注記を出す — 「無劣化 (copy) はキーフレーム単位で切るため、指定した秒数より前後することがあります。厳密に指定したいときは『再エンコード (h264)』を選んでください」。`h264` に切り替えると非表示になる (`copy` が既定のため、既定表示)。

#### §2.8.1b スコア順 / 上位 N 件 (#135)

| 項目 | 内容 |
| --- | --- |
| 種類 | セレクト (`aria-label="並び順"`、`data-testid="clips-sort"`) + 数値入力 (`aria-label="上位 N 件"`、`data-testid="clips-top"`)。`metadata.highlights[]` が 1 件以上あるときだけ描画（未定義 / 空配列は `clips-no-scores` を出して非表示） |
| 初期値 | 並び順 = スコア順、上位 N = 空 (通常表示)。空のときは上位 N 計画を使わず通常の束ね計画で全候補を出す |
| 状態 | 入力は常時 enabled。`highlights[]` が無い metadata では両方非表示 + `data-testid="clips-no-scores"` の注記を出す。`[⬦ 上位 N 件を切り抜く]` は `topCount === null`（空 / 不正 / ハイライト数超過）のとき disabled |
| 遷移トリガー | 並び順: グループ内を「スコア降順 -> 時刻順」/「時刻順」に切替。上位 N: 1 以上の整数のとき、`planRankedHighlightClips(..., topCount)`（CLI `plan_highlight_clips(top=N)` + `rank_clips` の鏡）で **選んだ N 本の中だけで重なりを分けて** 1 ハイライト = 1 クリップの上位 N 場面を表示する。**空のときは上位 N 表示にせず通常表示**（`planClipWindowsDetailed()` の束ね計画で全候補を表示）で、`[⬦ 上位 N 件を切り抜く]` も disabled になり `clips-cut-top-reason` に N 入力を促す。範囲・バッジの番号（ファイル番号）はその計画の値を使う。不正値は `data-testid="clips-top-error"` に出す（10 進整数のみ。ハイライト数より大きい N、`1e1` / `0x3` は不可） |
| store mutation | `appStateStore.setClipSortMode` / `setClipTopText`（preview 往復で保持するため。画面ローカルではない） |
| 例外 / edge case | スコアは CLI と同じくハイライトのスコアを使う。GUI にも CLI `sanitize_highlights` の鏡があり、範囲外・重複 position、`end < start`、不正な score / signal_ids のハイライトは丸ごと落とす。1 件以上あって全件が落ちた場合は CLI と同じく `events[]` から再計算する（`recomputeHighlightsFromEvents`、ae-eval4 Codex P2 / ae-eval5 differential-03/05。空配列は再計算せず `clips-no-scores` として非表示）。表示順・`maxTop`・`hasHighlights` も sanitize（または再計算）後のハイライト列を使う。同じイベントが複数ハイライトに含まれる場合、先に処理したハイライトが取得し、最大スコアは `rank_clips` と同じく採る。手動範囲があるハイライトはその範囲の**包絡**（最初の開始〜最後の終了）に置き換え、包絡の外のイベント（手動範囲を持つイベント自身のイベント区間も含む）は書かず行に件数と時刻を注記する。同一ハイライトの残りイベントは含まれる扱い。同じ試合で重なるクリップは、守る区間（イベント区間 / 手動範囲）の順に並べ、他のクリップに丸ごと包含されるクリップを除いた隣り合う組を対象に、双方の守る区間を保てる境界（重なる部分の中点を守る区間の端で挟んだ秒数）で、分割前後の和集合が変わらないときだけ分割する（和集合が減る厳密な包含・守る区間の重なり・隣り合わない組は重なったまま残し、端が揃う包含・同一区間は分ける。0 幅の守る区間は境界を 1 センチ秒ずらすか分割しない。映像は失われない）。試合区間の外など使えないイベントだけのハイライトは飛ばす（CLI と同じ。未知 signal のイベントだけのハイライトも CLI は切るので行が出る）。試合区間と交わらない手動範囲は無効として自動範囲に戻す（通常表示 / 上位 N 表示とも、ae-eval5 N17）。上位 N で 0 件になったときは `data-testid="clips-top-empty"` を出す。[⬦ 上位 N 件を切り抜く] は CLI の `--rank --top N` を呼び、1 回で N 本を書き出す。上位 N 表示の行の [⬦ 切り抜く] は `--rank --top N --event-index` を呼び、一括と同じハイライト単位のクリップを同じ番号（ファイル名）で 1 本だけ書き出す。上位 N 表示の行同士はクリップを共有しない |

#### §2.8.2 実行不可ノート / 試合外ノート

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="status"` のノート (`data-testid="clips-run-disabled"`) / 試合外件数 (`data-testid="clips-outside-note"`) |
| 状態 | 前者は `filePath === null` / `dirty` / 別ファイルの切り抜きが走行中 / 前後秒数が不正 のいずれか。後者は試合外イベントが 1 件以上のとき (§1.2: disabled 理由は必ず文言で出す)。別ファイル走行中のときは [中断] (`data-testid="clips-other-file-cancel"`) も出す |
| 遷移トリガー | なし (表示専用) |
| store mutation | なし |
| 例外 / edge case | 理由文は優先順で 1 つだけ出す (sample mode → dirty → 別ファイル走行中 → 前後秒数 / 束ねの不正)。§1.2 の DisabledTooltip ではなく inline ノートにしたのは、行ごとの [⬦ 切り抜く] が複数あり、行ごとに tooltip を付けると重複するため。別ファイル走行中は `displayedStatus` を `idle` にし、前の run の進捗 / 結果は表示しない (indicators §2.7.11 と同じスコープ則) |

#### §2.8.3 候補行 ([この範囲を確認] / [⬦ 切り抜く])

| 項目 | 内容 |
| --- | --- |
| 種類 | `match_index` ごとのグループ (`data-testid="clips-group-<index>"`) + `<li data-testid="clips-candidate-<position>">`。行内は badge (`KO` / `ASSIST`) + イベントの時刻範囲 (`hh:mm:ss - hh:mm:ss`) + L6 スコア / 順位バッジ (`data-testid="clips-score-<position>"`、`highlights[]` がある行だけ。通常表示はハイライト順位 `#k`、上位 N 表示は書き出し順（ファイル番号）) + 切り抜き範囲 (`範囲 hh:mm:ss - hh:mm:ss ・ N 秒`) + [この範囲を確認] (secondary) + [⬦ 切り抜く] (primary) |
| 状態 | 候補が 1 件以上のとき常時描画。走行中は [⬦ 切り抜く] と [⬦ 上位 N 件を切り抜く] を disabled にする (別行の実行中に別の run を重ねず、上書き再実行の対象もすり替えない)。区間が返らない行 (クランプで 0 幅) は範囲を `範囲外` とし、両ボタンを disabled にする。有効な `events[].clip_start` / `clip_end`（試合区間と交わるもの）を持つ行は範囲の隣に `手動` バッジを出す (#1139 / ae-eval6 adversarial-02)。通常表示では同じクリップを共有する 2 行目以降は [⬦ 切り抜く] を disabled にし、「同じクリップに含まれます（先頭の行で切り抜けます）」を出す (#1229 R6)。共有の代表は画面に出ている候補だけから選び、同じ手動範囲の 2 行は CLI でも別クリップなので共有にしない。上位 N 表示は 1 行 = 1 クリップなので共有しない |
| 遷移トリガー | [この範囲を確認] → `openPreviewFor(match_index)` → 表示と同じ計画の区間（通常表示は `planClipWindowsDetailed()`、上位 N 表示は `planRankedHighlightClips()`）と `planClipBaseline()` / `planHighlightClipBaseline()` の「自動範囲」(束ね件数込み。上位 N 表示はハイライト全体の手動範囲を外し top 付きで計算) を `appStateStore.clipRange` (`{start, end, matchIndex, position, baseline, scope?, scopePositions?, planned?}`) に設定 → `setPendingSeekSeconds(range.start)`（`openPreviewFor` は `clipRange` を落とすので後に設定する — #1229 review 1-3）。通常表示で手動範囲があるイベントは保存済みの範囲で開き、何も変えずに保存できない（ae-eval4 N2）。上位 N 表示から開いたときは行の書き出し区間（手動範囲の包絡 = `planned`）で開き、`scope: 'highlight'` / `scopePositions`（そのハイライトの events[] 位置）と計画区間 `planned` を参考表示する（ae-eval5 M2）。手動範囲を持つイベントを保存先 `position` にし（N6）、保存時は同じハイライトの既存の手動範囲をまとめて新しい範囲に付け替え、[自動範囲に戻す] 保存時はまとめて削除する。保存の完了を待つ間に選択が開き直された場合は、選択オブジェクトの同一性を確認して古い結果で上書きしない（ae-eval6 gui-flows-03）。 [⬦ 切り抜く] → `cutOne(position, rank=上位 N 表示か, top=上位 N 表示の N)` |
| store mutation | `appStateStore.setClipRange` / `setPendingSeekSeconds` / `openPreviewFor`、または `clipsStore.start()` |
| 例外 / edge case | 時刻は両方とも `hh:mm:ss` (1 秒切り捨て、出所は `utils/time.ts` の `fmtClockTime`)。`clipRange` の終端は `start` より前にならず、`start` は 0 秒でクランプする。試合区間へのクランプと近接イベントの束ねは `planClipWindows()` が担う (§2.8 ヘッダ)。**`clipRange.baseline` は通常表示では `planClipBaseline()`、上位 N 表示では `planHighlightClipBaseline()` の「自動範囲」(束ね件数込み)** で、クリップ範囲の調整画面の差分表示と [自動範囲に戻す] の基準になる (#1156)。`clipRange.matchIndex` はクリップ範囲の調整画面 (§2.4.18) のスコープキーで、別の試合を開くと試合境界のエディタに戻る。ボタンの可視名は `KO 00:08:13 の範囲をプレビューで確認` / `KO 00:08:13 を切り抜く` |

#### §2.8.4 前後秒数 / 束ねの検証エラー

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="alert"` のフィールドエラー (`data-testid="clips-margins-error"`) |
| 状態 | `validateMargins()` または `validateGap()` が非 null を返したときのみ。入力変更で null に戻す |
| 遷移トリガー | [この範囲を確認] のクリックで検証し、不正なら `start()` も遷移もせずにここに出す |
| store mutation | なし |
| 例外 / edge case | [⬦ 切り抜く] は同じ条件で disabled になる (§2.8.2) ため、ここに出るのは実質「範囲確認」のクリック経路。二重の防御だが、disabled の理由表示だけでなく操作結果としてもフィードバックを返す |

#### §2.8.5 progressBox / 結果ボックス

| 項目 | 内容 |
| --- | --- |
| 種類 | `running` 時は `role="status"` の progress block (`data-testid="clips-progress"`) + [中断]、`complete` 時は件数 (`data-testid="clips-result"`) + 書き出した絶対パスの一覧 + 保存先行 (`data-testid="clips-output-dir"`、`\` 区切り表示) + [フォルダを開く] (`data-testid="clips-open-folder"`、失敗時は `data-testid="clips-open-folder-error"`)。失敗一覧 (`data-testid="clips-failures-block"` / `clips-failures`) は `complete` / `error` 時に出す |
| 状態 | 結果ボックスは `running` / `complete` のときのみ。`complete` の結果は `clipsStore.metadataPath === metadataStore.filePath` のときだけ出す (§2.7 と同じスコープ則)。保存先行は 1 本以上書き出したときだけ出す |
| 遷移トリガー | `clips-progress` event (`{ match_index, percent, stage, message?, fallback_from? }` — export と同じ wire)。`stage` は `encoding` / `done` / `error` / `fallback`。[フォルダを開く] → `open_folder_in_explorer({ path: 保存先 })` (Rust が `\` 区切りに正規化し、**常に二重引用符で囲んで** `raw_arg` で渡す。259 UTF-16 単位超は `io.path_too_long` で拒否し、別の場所を開かない — ae-eval4 N9 / ae-eval5 gui-flows-04) |
| store mutation | なし (表示のみ) |
| 例外 / edge case | `match_index` は**クリップ番号** (計画順) なので `clip 003` のように飛ぶことがある (§2.8 ヘッダ)。`failure > 0` でも store は `complete` に着地し、件数で失敗を見せる (`export` と同じ契約)。`fallback` は `message` に `h264_nvenc -> libx264` が入る。失敗一覧の `クリップ N` はクリップ番号。保存先は `output_paths[0]` の親で、`/` を `\` に直して表示・invoke する。開けない場合は `フォルダを開けませんでした: <message>（<hint>）` を inline alert (`clips-open-folder-error`) に出す |

#### §2.8.6 errorMessage / 上書き再実行 / 中断ノート

| 項目 | 内容 |
| --- | --- |
| 種類 | `role="alert"` のエラーボックス (`data-testid="clips-error"`、`error.message` + hint) + 条件付き [上書きして切り抜く] (`data-testid="clips-overwrite-retry"`)。中断は `role="status"` の中立ノート (`data-testid="clips-cancelled"`) |
| 状態 | `status === 'error'` のとき。上書き再実行は Rust の `io.already_exists` または CLI 自身の文言 `clip output(s) already exist` のとき**だけ**出す（OS の `already exists.` は拾わない） |
| 遷移トリガー | [上書きして切り抜く] → 直前に実行したアクション（通常の 1 件は `position`、上位 N 表示の行は `rank` + `top` + `position`、一括は `top`）を `overwrite: true` で `executeCut()` へ直接再送する |
| store mutation | `clipsStore.start()` |
| 例外 / edge case | CLI は既存出力を既定で拒否する (exit 5、無確認の truncate 防止)。exit 5 はオプション値不正と共用なので、`io.already_exists` / CLI 文言でのみ上書き導線を出す (秒数のミスで勝手に上書きしない)。上書き再実行も `executeCut()` のガードを通るので、`dirty` / mtime 不一致 / sample mode では同じく止まる (§2.8 ヘッダ)。exit 6 (read-time CAS) は `state.mtime_conflict` として `error.message` に出る。中断ノートは `.part.mp4`（実際のファイル名は `.allaganeye-part.<名前>.<12桁hex>.part<suffix>`）を削除してよいこと、保存先（既定は metadata と同じフォルダの `clips`）と、同じフォルダで次回の書き出し時に 1 時間より古い残骸（`.allaganeye-part.` 接頭辞の一時ファイル）が自動掃除されることを伝える（入力動画と書き出し先そのものは消さない。[#1132](https://github.com/Idios/kobutachan-allaganeye/issues/1132) / #1229 R2） |

#### §2.8.7 [◀ 一覧へ] / [⬦ KO / ASSIST を検出] / header

| 項目 | 内容 |
| --- | --- |
| 種類 | header の常設 back、候補 0 件時の導線、path 表示 (`data-testid="clips-path"`) + caption `CLIPS` + title + purpose |
| 状態 | 常時 enabled。候補 0 件ノート (`data-testid="clips-empty"`) は `candidates.length === 0` |
| 遷移トリガー | [◀ 一覧へ] → `navigate('complete')` / [⬦ KO / ASSIST を検出] → `navigate('indicators')` |
| store mutation | `appStateStore.screen` |
| 例外 / edge case | sample mode では [⬦ KO / ASSIST を検出] を出さない (§1.4: 検出自体が実行できないため)。§1.6 準拠の path 表示 (`splitPath` + `title`)。`metadata === null` の entry 特殊状態は `clips-metadata-missing` note + [◀ 一覧へ] のみ |

## 3. 既存 doc との分担 + クロスリファレンス

### 3.1 doc 分担

| doc | スコープ |
| --- | --- |
| [ui-architecture.md](ui-architecture.md) | screen / phase 2 層 state machine、screen 間遷移、コンポーネント階層、CSS Modules 慣例、性能目標 |
| [design/README.md](design/README.md) | デザインシステム (色 / タイポ)、画面レイアウト原本 (handoff bundle)、各画面の機能仕様 |
| [metadata-spec.md](metadata-spec.md) | metadata.json スキーマ・読み書き契約 (CLI / GUI 共通)・排他管理 ([#514](https://github.com/Idios/kobutachan-allaganeye/issues/514)) ・draft auto-save ([#517](https://github.com/Idios/kobutachan-allaganeye/issues/517)) |
| **本 doc** | **各画面 UI 部品ごとの操作 → store mutation → 例外処理の状態機械 + 共通原則** |

責務の境界:

- **画面間遷移は ui-architecture.md** が source of truth。本 doc は画面間遷移を再記述しない (「→ navigate('complete')」程度の参照のみ)
- **ピクセル / 色 / タイポは design/README.md** が source of truth。本 doc は disabled の見た目等を「`var(--ae-text-dim)` 系」のような token 参照で記述
- **metadata.json の field 仕様は metadata-spec.md** が source of truth。本 doc は store mutation の対象 field を field 名のみで参照

### 3.2 状態名と mermaid 対応表

8 画面の便宜状態名 (§2 各画面ヘッダで定義) と [ui-architecture.md](ui-architecture.md) §各画面 mermaid の状態を対応付ける。差異は意図的な分担 (§3.3 で集約) であり矛盾ではない。

| 画面 | reducer | 本 doc 状態 (§2.x ヘッダ) | mermaid 状態 ([ui-architecture.md](ui-architecture.md)) | 差異 |
| --- | --- | --- | --- | --- |
| drop (§2.1) | あり ([reducers/drop.ts](../gui/src/screens/reducers/drop.ts)) | `idle / selecting / probing / selected / probeError` | `drop_idle / drop_selecting / drop_probing / drop_selected / drop_probeError` | なし (本 doc は接頭辞 `drop_` 省略のみ) |
| detecting (§2.2) | あり ([reducers/detecting.ts](../gui/src/screens/reducers/detecting.ts)) | `running / cancelling / cancelled / completed / error` | `detecting_running / detecting_cancelling / detecting_cancelled / detecting_completed / detecting_error` | なし (本 doc は接頭辞 `detecting_` 省略のみ) |
| complete (§2.3) | なし | `complete_empty / complete_idle / complete_restoring` | `complete_idle / complete_restoring / complete_restoreError` | `complete_empty` は本 doc のみ (entry-time 特殊状態、§2.3.11 emptyNote と対応) / `complete_restoreError` は mermaid のみ (RestoreButton 共通 component 内 inline alert、§2.3.4 で扱う) |
| preview (§2.4) | なし | `preview_empty / preview_idle / preview_applying / preview_applyError / preview_restoring` | `preview_idle / preview_applying / preview_applyError / preview_restoring / preview_restoreError` | `preview_empty` は本 doc のみ (§2.4.15 emptyNote) / `preview_restoreError` は mermaid のみ (§2.4.13 RestoreButton 共通 component) |
| export (§2.5) | あり ([reducers/export.ts](../gui/src/screens/reducers/export.ts)) | `idle / running / cancelling / completed / error` | `export_idle / export_running / export_cancelling / export_completed / export_error` | 本 doc は接頭辞 `export_` 省略 (実装の `phase: ExportPhase` 直値に揃える)。mermaid `export_cancelling → export_idle: ffmpeg 停止` / `export_cancelling → export_completed: PROGRESS_COMPLETE` ([#837](https://github.com/Idios/kobutachan-allaganeye/issues/837)) と内部 reducer `cancelling → idle (CANCEL_CONFIRMED)` / `cancelling → completed (PROGRESS_COMPLETE)` は同形状 |
| minimap (§2.6) | あり ([reducers/minimap.ts](../gui/src/screens/reducers/minimap.ts)) | `idle / running / cancelling / completed / error` | `minimap_idle / minimap_running / minimap_cancelling / minimap_completed / minimap_error` | 本 doc は接頭辞 `minimap_` 省略。CONFLICT_RESOLVED は running→idle 特殊経路で mermaid に注記 |
| indicators (§2.7) | なし (store の `status`) | `idle / running / complete / error` | `indicators_idle / indicators_running / indicators_complete / indicators_error` | 本 doc は接頭辞 `indicators_` 省略。reducer を持たず `IndicatorsStatus` を store が持つ点が他 6 画面との違い |
| clips (§2.8) | なし (store の `status`) | `idle / running / complete / error` | `clips_idle / clips_running / clips_complete / clips_error` | 本 doc は接頭辞 `clips_` 省略。indicators と同じく `ClipsStatus` を store が持つ |

### 3.3 「entry-time 特殊状態」「sub-component エラー」の扱い

complete / preview の 2 画面で本 doc は 2 種の状態を **mermaid と非対称** に扱う:

1. **`*_empty` (entry-time 特殊状態)**: `metadata === null` (complete §2.3.11) や `match` 解決失敗 (preview §2.4.15) を「画面 entry 時に発生しうる特殊 idle」として独立状態化。mermaid では entry エッジを暗黙化 (drop → detecting → complete の通常フローで到達しないため)。本 doc は §2.x.N emptyNote と対応付けて明示する
2. **`*_restoreError` (sub-component エラー)**: RestoreButton ([components/RestoreButton.tsx](../gui/src/components/RestoreButton.tsx)) は `restoreError` を inline `role="alert"` で表示する共通 component。mermaid は画面レベル状態として記述するが、本 doc は §2.3.4 / §2.4.13 で RestoreButton 自身の状態 (`idle` / `busy` / `disabled`) として扱い、画面ヘッダの便宜状態列挙からは除外する

両方とも意図的な分担で、**画面間遷移の正準は引き続き ui-architecture.md mermaid**。本 doc の §2.x ヘッダは「画面実装が明示的に持つ状態 + 表示が条件分岐する状態」を列挙する設計で揃えている。

### 3.4 §1 共通原則の例外規定

§2 画面別の記述から派生し、§1 共通原則の例外として明文化したもの:

- **§1.1 例外 (export 画面の session-local config)**: `outDir` / `namePattern` / `codec` / `excludedIndexes` は match 編集ではない一時的な書き出し設定であり `metadataStore` に commit しない (§2.5 ヘッダで宣言)。同様の「画面マウント中のみ有効な session-local config」は今後追加する場合も local state で保持する。`updateMatch` 経由の §1.1 規律は **match 編集 (start/end/name/type) 限定** と読む

## 関連

- 起票元: [#590](https://github.com/Idios/kobutachan-allaganeye/issues/590)
- 直接の根因: [#589](https://github.com/Idios/kobutachan-allaganeye/issues/589) (PreviewScreen 適用ボタンバグ + state mutation 欠落 + silent loss)
- §2 完成後の sync 対象: [#569](https://github.com/Idios/kobutachan-allaganeye/issues/569) (Phase 2.5 detecting/complete) / [#466](https://github.com/Idios/kobutachan-allaganeye/issues/466) (Phase 4 export) / [#586](https://github.com/Idios/kobutachan-allaganeye/issues/586) (CompleteScreen 所要列) / [#587](https://github.com/Idios/kobutachan-allaganeye/issues/587) (a11y/polish) / [#588](https://github.com/Idios/kobutachan-allaganeye/issues/588) (BrightnessTimeline threshold 連動)
