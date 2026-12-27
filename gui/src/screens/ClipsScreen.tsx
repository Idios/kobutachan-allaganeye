/**
 * ClipsScreen — KO / ASSIST の前後秒数を指定して 1 件ずつ / 上位 N 件を切り抜く (#1131 Phase B2)。
 *
 * L4 の切り抜きは「イベント (KO / ASSIST の表示) の前 `pre` 秒〜後 `post` 秒」を
 * 元録画から切り出す。L7 (#135) の「自動で価値の高いシーンを判別して切り抜く」
 * とは別物で、こちらは**ユーザーが範囲を指定する**画面。
 *
 * 一覧は `metadata.events` (#127) から復元する。`indicatorsStore` の結果ではなく
 * **metadata.json を SSoT** にするので、アプリを再起動しても候補が残る。ただし
 * CLI (`allaganeye clips`) は **disk の metadata.json** を読むため、未適用の編集が
 * ある (`metadataStore.dirty`) 間は切り抜きを実行しない。
 *
 * 行ごとの操作は 2 つ:
 *
 * - [この範囲を確認] — `clipRange` と `pendingSeekSeconds` を appStateStore に積んで
 *   preview へ遷移する (PreviewScreen が範囲バナーと先頭 / 末尾シークを出す)
 * - [切り抜く] — `useClipsStore.start()` で `start_clips` を invoke する
 *   （通常表示は `--event-index` に `metadata.events` の 1 始まり位置、上位 N 表示は
 *   `--rank --event-index` で一括と同じハイライト単位クリップを切る）。
 *   [⬦ 上位 N 件を切り抜く] は `--rank --top N` でまとめて書き出す。
 *
 * 実行は直列 (store が走行中の再入を拒否する)。既存出力があると CLI が exit 5 で
 * 拒否するので、そのときだけ [上書きして切り抜く] を出す (#1132 の緩和)。
 * 判定は Rust が返す code (`io.already_exists`) か CLI 自身の文言
 * (`clip output(s) already exist`) で行い、OS の "already exists." は拾わない。
 */
import { invoke } from '@tauri-apps/api/core';
import { useEffect, useId, useMemo, useState } from 'react';

import screenLayout from '../styles/screen-layout.module.css';

import { AllaganFrame } from '../components/AllaganFrame';
import { HelpTip } from '../components/HelpTip';
import { InlineErrorHint } from '../components/InlineErrorHint';
import { SampleModeBanner } from '../components/SampleModeBanner';
import { ScreenHeader } from '../components/ScreenHeader';
import { CODEC_HELP } from '../constants/helpText';
import { toErrorState } from '../lib/appError';
import { useAppStateStore } from '../state/appStateStore';
import {
  useClipsStore,
  type ClipDigestOrder,
  type ClipFpsCap,
  type ClipResolution,
  type ClipsRequest,
} from '../state/clipsStore';
import { useMetadataStore } from '../state/metadataStore';
import {
  buildClipFailureLabels,
  buildHighlightScoreMap,
  collectClipCandidates,
  computeRepresentativeMap,
  describeClipProgress,
  describeEmptyCandidates,
  effectiveVideoOptions,
  formatClipFailureLine,
  groupClipCandidates,
  isAlreadyExistsError,
  parseClipFpsCap,
  parseClipResolution,
  parseGapSafe,
  parseMarginsSafe,
  parseTopCount,
  validateGap,
  validateMargins,
  type ClipCandidate,
  type ClipCandidateGroup,
  type ClipEmptyReason,
  type ClipEmptyState,
  type HighlightScore,
} from '../utils/clipsHelpers';
import {
  DEFAULT_GAP_SECONDS,
  DEFAULT_MARGIN_SECONDS,
  overrideWindowFor,
  planClipBaseline,
  planClipWindows,
  planClipWindowsDetailed,
  planHighlightClipBaseline,
  planRankedHighlightClips,
  round2,
  sanitizeHighlightsForPlan,
} from '../utils/clipWindow';
import { splitPath } from '../utils/path';
import { signalLabel } from '../utils/signals';
import { fmtClockTime } from '../utils/time';
import styles from './ClipsScreen.module.css';

// ── Constants ───────────────────────────────────────────────────────────────

// 範囲算出の規則は `../utils/clipWindow.ts` (CLI `plan_clips` の鏡)。
export { DEFAULT_GAP_SECONDS, DEFAULT_MARGIN_SECONDS, planClipWindows };
// 純粋ヘルパーは `../utils/clipsHelpers.ts` へ移設（既存テスト互換のため再公開）。
export {
  buildHighlightScoreMap,
  collectClipCandidates,
  describeEmptyCandidates,
  groupClipCandidates,
  validateGap,
  validateMargins,
  type ClipCandidate,
  type ClipCandidateGroup,
  type ClipEmptyReason,
  type ClipEmptyState,
  type HighlightScore,
};

/**
 * #1137 -- 設定項目の help 本文 (docs/ui-interaction-spec.md §1.7)。
 * 既定値はコード定数から組み立て、doc 側に数値を複製しない。
 */
const PRE_HELP = [
  `イベント時刻より前をどこまで含めるか（秒）です。既定は ${DEFAULT_MARGIN_SECONDS} 秒です。`,
  '値を増やすと KO / ASSIST の直前の動きも入りますが、クリップは長くなります。0 にするとイベント時刻から始めます。',
].join(' ');

const POST_HELP = [
  `イベント時刻より後をどこまで含めるか（秒）です。既定は ${DEFAULT_MARGIN_SECONDS} 秒です。`,
  '値を増やすと KO / ASSIST の直後の動きも入りますが、クリップは長くなります。0 にするとイベント時刻で終わります。',
].join(' ');

const GAP_HELP = [
  'この秒数以内に近いイベントを 1 本のクリップにまとめます。',
  `まとめる幅は max(束ね, 前 + 後) 秒です。既定は ${DEFAULT_GAP_SECONDS} で、前後のマージン込みで重なるイベントだけをまとめます。`,
  '上位 N 件の表示（--rank）では使いません。',
].join(' ');

const SORT_HELP =
  '候補と上位 N 件の並び順です。スコア順は見せ場の評価が高い順、発生順は試合中の時刻順です。';

const TOP_HELP =
  'スコア上位の何件を切り抜くかです。空欄なら全ハイライトを 1 ハイライト = 1 クリップで表示します。数値を入れると上位 N 件に絞り込んでまとめて切り抜けます。入力できるのは 1 以上の整数です。';

const RESOLUTION_HELP =
  '再エンコード (h264) のときだけ選べる出力解像度です。1080p / 720p は縦横比を保ったまま拡大せず縮小します。縦長 9:16 は 1080×1920 固定で上下にぼかし背景を入れます。無劣化 (copy) のときは変更できません。';

const FPS_HELP =
  '再エンコード (h264) のときだけ選べるフレームレート上限です。元動画が上限以下なら元のまま出力されます。無劣化 (copy) のときは変更できません。';

const DIGEST_ORDER_HELP =
  'ダイジェスト 1 本に結合するときの並び順です。既定の発生順は元録画の時刻順、スコア順は見せ場の評価が高い順です。一覧の「並び順」とは別に指定できます。';

interface CutParams {
  pre: number;
  post: number;
  gap: number;
  codec: 'copy' | 'h264';
  resolution?: ClipResolution;
  fps?: ClipFpsCap;
}

type LastAction =
  | {
      type: 'one';
      position: number;
      rank: boolean;
      top?: number | null;
      params: CutParams;
    }
  | { type: 'top'; count: number; params: CutParams }
  | {
      type: 'digest';
      rank: boolean;
      top?: number | null;
      digestOrder: ClipDigestOrder;
      keepClips: boolean;
      params: CutParams;
    };

// ── Component ───────────────────────────────────────────────────────────────

export function ClipsScreen() {
  // #1137 -- ラベルを `htmlFor` で入力へ結び付ける (label クリックで入力へ
  // フォーカスする挙動を保つ。HelpTip のボタンを label の中へ入れると
  // ラベル可能要素が二重になるため、label と HelpTip は兄弟に置く)。
  const preInputId = useId();
  const postInputId = useId();
  const gapInputId = useId();
  const codecSelectId = useId();
  const resolutionSelectId = useId();
  const fpsSelectId = useId();
  const digestOrderSelectId = useId();
  const sortSelectId = useId();
  const topInputId = useId();

  const metadata = useMetadataStore((s) => s.metadata);
  const filePath = useMetadataStore((s) => s.filePath);
  const dirty = useMetadataStore((s) => s.dirty);

  const selectedVideoPath = useAppStateStore((s) => s.selectedVideoPath);
  const navigate = useAppStateStore((s) => s.navigate);
  const setPendingSeekSeconds = useAppStateStore((s) => s.setPendingSeekSeconds);
  const setClipRange = useAppStateStore((s) => s.setClipRange);
  const openPreviewFor = useAppStateStore((s) => s.openPreviewFor);

  const status = useClipsStore((s) => s.status);
  const runMetadataPath = useClipsStore((s) => s.metadataPath);
  const progress = useClipsStore((s) => s.progress);
  const result = useClipsStore((s) => s.result);
  const error = useClipsStore((s) => s.error);
  const failures = useClipsStore((s) => s.failures);
  // 2-2: 書き出し先 (実際に書いた file の親) を結果に出す。
  const clipsOutputDir =
    result !== null && result.output_paths.length > 0
      ? splitPath(result.output_paths[0]).parentDir.replace(/\//g, '\\')
      : null;

  const start = useClipsStore((s) => s.start);
  const cancel = useClipsStore((s) => s.cancel);

  const clipMargins = useAppStateStore((s) => s.clipMargins);
  const setClipMargins = useAppStateStore((s) => s.setClipMargins);

  // 入力欄は編集中の文字列を保持する (不正値を即座に捨てない / エラーを出す) が、
  // 実効値は `appStateStore.clipMargins` が持つ (#1156)。local state だけで持つと
  // preview へ遷移して戻る間に既定値へ戻り、クリップ範囲エディタの「自動範囲」と
  // 実際に切り抜く区間が食い違う。
  const [preText, setPreText] = useState(String(clipMargins.pre));
  const [postText, setPostText] = useState(String(clipMargins.post));
  // #1131 受け入れ条件: 束ね幅 (CLI `--gap`) も GUI から変えられる。
  const [gapText, setGapText] = useState(String(clipMargins.gap));

  const [codec, setCodec] = useState<'copy' | 'h264'>('copy');
  const [resolution, setResolution] = useState<ClipResolution>('original');
  const [fps, setFps] = useState<ClipFpsCap>('original');
  const [digestOrder, setDigestOrder] = useState<ClipDigestOrder>('chronological');
  const [keepClips, setKeepClips] = useState(false);
  const [marginsError, setMarginsError] = useState<string | null>(null);
  /** 直近の実行対象 (上書き再実行のために覚えておく)。
   * 拒否された実行の内容（前後 / 束ね / 形式 / N）をそのまま再実行する。 */
  const [lastAction, setLastAction] = useState<LastAction | null>(null);
  /** 失敗表示時に実行時点の番号・時刻ラベルを保つスナップショット (#1230 review P2)。 */
  const [failureLabelsSnapshot, setFailureLabelsSnapshot] = useState<Map<number, string> | null>(
    null,
  );
  /** 実行直前に metadata.json の外部変更を検知して読み直したときの通知。 */
  const [staleNote, setStaleNote] = useState<string | null>(null);
  /** [フォルダを開く] に失敗したときの表示 (#1229 ae-eval3 P3)。 */
  const [folderOpenError, setFolderOpenError] = useState<string | null>(null);

  const videoSource = selectedVideoPath ?? metadata?.source ?? null;
  const isSample = filePath === null;

  const allEvents = metadata?.events;
  const highlights = metadata?.highlights;
  // ae-eval5 differential-05: 表示順・maxTop・hasHighlights も CLI と同じ
  // sanitize (または全件不正時の再計算フォールバック) 後のハイライト列を使う。
  // 生の highlights が無い / 空のときは従来どおり上位 N 表示を出さない。
  const normalizedHighlights = useMemo(
    () =>
      Array.isArray(highlights) &&
      highlights.length > 0 &&
      allEvents !== undefined
        ? sanitizeHighlightsForPlan(allEvents, highlights)
        : [],
    [allEvents, highlights],
  );
  const hasHighlights = normalizedHighlights.length > 0;
  // 妥当な入力だけ store へ反映する（不正な入力中は直前の値を維持）。
  useEffect(() => {
    if (validateMargins(preText, postText) !== null) return;
    if (!hasHighlights && validateGap(gapText) !== null) return;
    const { pre, post } = parseMarginsSafe(preText, postText);
    const nextGap = hasHighlights ? clipMargins.gap : parseGapSafe(gapText);
    if (pre === clipMargins.pre && post === clipMargins.post && nextGap === clipMargins.gap) {
      return;
    }
    setClipMargins({ pre, post, gap: nextGap });
  }, [preText, postText, gapText, hasHighlights, clipMargins.pre, clipMargins.post, clipMargins.gap, setClipMargins]);
  const highlightScores = useMemo(
    () => buildHighlightScoreMap(normalizedHighlights),
    [normalizedHighlights],
  );
  const sortMode = useAppStateStore((s) => s.clipSortMode);
  const setSortMode = useAppStateStore((s) => s.setClipSortMode);
  const topText = useAppStateStore((s) => s.clipTopText);
  const setTopText = useAppStateStore((s) => s.setClipTopText);

  const candidates = useMemo(
    () => collectClipCandidates(allEvents),
    [allEvents],
  );

  // スコア情報の無い metadata では maxTop が 0 になるので上位 N は無効。
  // 保存された clipTopText が残っていても入力欄は隠れるため、行の表示・番号・
  // 書き出しが食い違わないよう topCount を null に戻す (Codex review 2026-12-15)。
  const maxTop = normalizedHighlights.length;
  const { topCount, topError } = parseTopCount({
    topText,
    maxTop,
    hasHighlights,
  });
  // #1229 R5 / D-C(a) + #1230 A1: highlights[] がある metadata では
  // top の有無に関わらず **1 行 = 1 ハイライト単位クリップ** へ統一する。
  // 通常表示と一括切り抜きで計画・番号・保存先が一致し、重複出力を防ぐ。
  const highlightView = useMemo(() => {
    if (!hasHighlights) return null;
    const clips = planRankedHighlightClips(
      allEvents,
      metadata?.matches ?? [],
      normalizedHighlights,
      clipMargins.pre,
      clipMargins.post,
      topCount,
    );
    const rows: ClipCandidate[] = [];
    const infoByPosition = new Map<
      number,
      { score: number; rank: number }
    >();
    const windowByPosition = new Map<number, { start: number; end: number }>();
    const positionsByPosition = new Map<number, number[]>();
    const excludedByPosition = new Map<
      number,
      { position: number; timestamp: number }[]
    >();
    for (const clip of clips) {
      const position = clip.positions[0];
      const event = (allEvents ?? [])[position - 1];
      if (event === undefined) continue;
      rows.push({ event, position });
      infoByPosition.set(position, { score: clip.score, rank: clip.rank });
      windowByPosition.set(position, { start: clip.start, end: clip.end });
      positionsByPosition.set(position, clip.positions);
      excludedByPosition.set(position, clip.excludedEvents);
    }
    return {
      rows,
      infoByPosition,
      windowByPosition,
      positionsByPosition,
      excludedByPosition,
    };
  }, [allEvents, metadata, normalizedHighlights, clipMargins, hasHighlights, topCount]);
  const visibleCandidates = useMemo(
    () => (highlightView === null ? candidates : highlightView.rows),
    [candidates, highlightView],
  );
  const groups = useMemo(
    () =>
      groupClipCandidates(
        visibleCandidates,
        hasHighlights && sortMode === 'score'
          ? (highlightView?.infoByPosition ?? highlightScores)
          : undefined,
      ),
    [visibleCandidates, hasHighlights, sortMode, highlightView, highlightScores],
  );
  const outsideCount = useMemo(() => {
    const events = allEvents ?? [];
    return events.filter(
      (e) => signalLabel(e.signal_id) !== null && e.match_index === null,
    ).length;
  }, [allEvents]);

  // #1141 -- 候補 0 件の理由を切り分ける材料。`indicator_status` はこの
  // フィールドを書く writer (0.4.0+) の metadata にだけ入る。
  const indicatorStatus = metadata?.indicator_status ?? null;
  const eventsKeyPresent = Array.isArray(allEvents);
  const indicatorWarning = (metadata?.warnings ?? []).find(
    (warning) => warning.code === 'indicators_failed',
  );
  const indicatorFailureDetail =
    typeof indicatorWarning?.context?.error === 'string'
      ? indicatorWarning.context.error
      : null;
  const emptyState = describeEmptyCandidates({
    eventsKeyPresent,
    eventCount: allEvents?.length ?? 0,
    indicatorStatus,
    failureDetail: indicatorFailureDetail,
  });

  // 走行中の run が別ファイル向けなら、その進捗も結果も見せない (§2.8.0 前提 4)。
  // 画面は idle 扱いにし、[⬦ 切り抜く] を disabled + 理由 + [中断] で逃げ道を出す
  // (indicators の §2.7.11 と同じ規則)。
  const runIsForThisFile =
    runMetadataPath !== null && runMetadataPath === filePath;
  const runningElsewhere = status === 'running' && !runIsForThisFile;
  const displayedStatus = runIsForThisFile ? status : 'idle';
  const cancelled =
    displayedStatus === 'error' && error?.code === 'subprocess.cancelled';
  // 「既存出力あり」で止まったときだけ上書き再実行を出す (それ以外の exit 5 は
  // 秒数の入力ミス等なので、勝手に overwrite を立てない)。
  const canOverwriteRetry =
    displayedStatus === 'error' && isAlreadyExistsError(error);

  const formError =
    validateMargins(preText, postText) ?? (hasHighlights ? null : validateGap(gapText));
  const runDisabledReason = isSample
    ? 'サンプル動画では切り抜きを実行できません'
    : dirty
      ? '未適用の編集があります。先に [適用] してから切り抜いてください'
      : runningElsewhere
        ? '別の動画の切り抜きが進行中です。完了を待つか [中断] で停止してください'
        : formError;
  const runningHere = displayedStatus === 'running';
  const runDisabled = runDisabledReason !== null && !runningHere;

  // 実際に書き出される区間 (CLI の `plan_clips` + クランプの鏡)。
  // pre / post / gap を編集したら再計算するので、表示とプレビューが常に一致する。
  const clipPlan = useMemo(
    () =>
      planClipWindowsDetailed(
        allEvents,
        metadata?.matches ?? [],
        clipMargins.pre,
        clipMargins.post,
        clipMargins.gap,
      ),
    [allEvents, metadata, clipMargins],
  );
  const windows = clipPlan.windows;
  // #1229 R6 + ae-eval3: 同じクリップを共有する行の先頭を求める。先頭以外は
  // [切り抜く] を無効にする (先頭以外を切り抜くと、同じファイル名で exit 5 になる)。
  // 代表は**画面に出ている候補だけ**から選ぶ (未知 signal の非表示イベントが
  // 代表になると、見えている行がすべて無効になる)。共有は区間の一致ではなく
  // 計画のグループで判定する (同じ手動範囲の 2 行は CLI でも別クリップ)。
  const representative = useMemo(
    () => computeRepresentativeMap(groups, windows, clipPlan.groups),
    [groups, windows, clipPlan],
  );

  /** 行の「実際の区間」。クランプの結果 0 幅なら null (クリップにならない)。 */
  function windowFor(position: number): { start: number; end: number } | null {
    if (highlightView !== null) return highlightView.windowByPosition.get(position) ?? null;
    return windows.get(position) ?? null;
  }

  const failureLabels = useMemo(() => {
    if (failureLabelsSnapshot !== null) return failureLabelsSnapshot;
    if (highlightView !== null) {
      return buildClipFailureLabels({
        highlightRows: highlightView.rows.map((row) => {
          const info = highlightView.infoByPosition.get(row.position);
          const kind = signalLabel(row.event.signal_id) ?? row.event.signal_id;
          return {
            rank: info?.rank ?? row.position,
            label: `${kind} ${fmtClockTime(row.event.timestamp)}`,
          };
        }),
      });
    }
    return buildClipFailureLabels({});
  }, [failureLabelsSnapshot, highlightView]);

  function buildLabelsForAction(action: LastAction): Map<number, string> {
    if (action.type === 'top' || action.rank) {
      const planned = planRankedHighlightClips(
        allEvents,
        metadata?.matches ?? [],
        normalizedHighlights,
        action.params.pre,
        action.params.post,
        action.type === 'top' ? action.count : (action.top ?? null),
      );
      return buildClipFailureLabels({
        highlightRows: planned.flatMap((clip) => {
          const ev = allEvents?.[clip.positions[0] - 1];
          if (ev === undefined) return [];
          const kind = signalLabel(ev.signal_id) ?? ev.signal_id;
          return [{ rank: clip.rank, label: `${kind} ${fmtClockTime(ev.timestamp)}` }];
        }),
      });
    }
    if (action.type === 'digest') return buildClipFailureLabels({});
    if (allEvents === undefined) return buildClipFailureLabels({});
    const plan = planClipWindowsDetailed(
      allEvents,
      metadata?.matches ?? [],
      action.params.pre,
      action.params.post,
      action.params.gap,
    );
    const targetGroup = plan.groups.get(action.position);
    const ev = allEvents[action.position - 1];
    if (targetGroup === undefined || ev === undefined) {
      return buildClipFailureLabels({});
    }
    const ordered: { key: number; matchIndex: number; start: number; end: number }[] = [];
    const seen = new Set<number>();
    for (const [pos, key] of plan.groups) {
      if (seen.has(key)) continue;
      seen.add(key);
      const w = plan.windows.get(pos);
      const matchIndex = allEvents[pos - 1]?.match_index;
      if (w === undefined || matchIndex === null || matchIndex === undefined) continue;
      ordered.push({ key, matchIndex, start: w.start, end: w.end });
    }
    ordered.sort((a, b) => a.matchIndex - b.matchIndex || a.start - b.start || a.end - b.end);
    const clipNumber = ordered.findIndex((entry) => entry.key === targetGroup) + 1;
    if (clipNumber <= 0) return buildClipFailureLabels({});
    const kind = signalLabel(ev.signal_id) ?? ev.signal_id;
    return buildClipFailureLabels({
      singleClip: { clipNumber, label: `${kind} ${fmtClockTime(ev.timestamp)}` },
    });
  }

  const percent =
    progress === null ? null : Math.max(0, Math.min(100, progress.percent));
  const progressHeader = describeClipProgress(progress);

  /**
   * 1 件だけ切り抜く。`overwrite` は「既存出力あり」で一度止まった後の再実行でだけ
   * true にする (無確認の truncate をしない)。
   *
   * spawn の直前に **disk の mtime を照合**する: CLI は disk の metadata.json を
   * 読むので、load 後に外から `events[]` が書き換わっていたら位置が別のイベントを
   * 指し、上書き再実行では無関係のクリップを潰し得る (codex review 2026-11-17)。
   * 変わっていたら reload して 1 度止め、ユーザーに再クリックさせる。
   */
  /** 直近の実行内容（上書き再実行で同じ要求を再送する）。 */
  async function executeCut(action: LastAction, overwrite: boolean): Promise<void> {
    const path = filePath;
    if (path === null || dirty) {
      // ボタンは disabled だが、再実行ボタン経由の呼び出しもここで止める。
      return;
    }
    if (useClipsStore.getState().status === 'running') return;
    setStaleNote(null);
    const knownMtime = await freshMtimeOrNull(path);
    if (knownMtime === null) return;

    const { pre, post, gap, codec: actionCodec, resolution: actionResolution, fps: actionFps } =
      action.params;
    const base = {
      metadataPath: path,
      pre,
      post,
      gap,
      codec: actionCodec,
      ...(actionResolution !== undefined ? { resolution: actionResolution } : {}),
      ...(actionFps !== undefined ? { fps: actionFps } : {}),
    };
    const request: ClipsRequest =
      action.type === 'one'
        ? {
            ...base,
            ...(action.rank ? { rank: true } : {}),
            ...(action.top != null ? { top: action.top } : {}),
            eventIndexes: [action.position],
            overwrite,
            // read-time CAS: 読み取り直前に CLI が同じ mtime を見ることを強制する
            // (上の mtime 照合と spawn の間に外部変更が入っても、CLI 側で exit 6 になる)。
            expectedMtime: knownMtime,
          }
        : action.type === 'top'
          ? {
              ...base,
              rank: true,
              top: action.count,
              overwrite,
              expectedMtime: knownMtime,
            }
          : {
              ...base,
              ...(action.rank ? { rank: true } : {}),
              ...(action.top != null ? { top: action.top } : {}),
              digest: true,
              digestOrder: action.digestOrder,
              ...(action.keepClips ? { keepClips: true } : {}),
              overwrite,
              expectedMtime: knownMtime,
            };
    setFailureLabelsSnapshot(buildLabelsForAction(action));
    setLastAction(action);
    try {
      await start(request);
    } catch {
      // store が error を保持する (画面は status / error だけを見る)。
    }
  }

  async function cutOne(
    position: number,
    rank: boolean,
    top: number | null = null,
  ): Promise<void> {
    // ボタンは formError / 実行中で無効なので、ここでの検証は行わない
    // (到達しない分岐を残すと mutation の未到達コードになる、ae-eval4 N24)。
    await executeCut(
      {
        type: 'one',
        position,
        rank,
        top,
        params: { ...clipMargins, codec, ...effectiveVideoOptions(codec, resolution, fps) },
      },
      false,
    );
  }

  /**
   * 上位 N 件をまとめて切り抜く (#1229 review 1-2)。CLI の `--rank --top N` に
   * 委ねるので、GUI の一覧と同じハイライトが同じ順で選ばれる (T1.9)。
   */
  async function cutTop(): Promise<void> {
    if (topCount === null) return;
    await executeCut(
      {
        type: 'top',
        count: topCount,
        params: { ...clipMargins, codec, ...effectiveVideoOptions(codec, resolution, fps) },
      },
      false,
    );
  }

  /**
   * 対象クリップを 1 本のダイジェスト MP4 に結合する (#1228)。
   * `hasHighlights` 時は `topCount` の有無に関わらず `rank: true` を送り、
   * 画面表示と CLI の計画単位を一致させる (#1230 A1)。
   */
  async function cutDigest(): Promise<void> {
    await executeCut(
      {
        type: 'digest',
        rank: hasHighlights,
        top: topCount,
        digestOrder: hasHighlights ? digestOrder : 'chronological',
        keepClips,
        params: { ...clipMargins, codec, ...effectiveVideoOptions(codec, resolution, fps) },
      },
      false,
    );
  }

  /**
   * 実行直前に metadata.json の mtime を照合する (#1131)。変化があった / 照合でき
   * ないときは読み直して null を返す (位置が古い可能性があるので走らせない)。
   */
  async function freshMtimeOrNull(path: string): Promise<number | null> {
    const knownMtime = useMetadataStore.getState().loadedMtimeMs;
    let diskMtime: number | null;
    try {
      diskMtime = await invoke<number | null>('get_metadata_mtime', { path });
    } catch {
      diskMtime = null;
    }
    if (diskMtime === null || knownMtime === null || diskMtime !== knownMtime) {
      // 照合できない / 変わっている: 実行しない (位置が古い可能性がある)。
      try {
        await useMetadataStore.getState().refreshFromDiskPreservingEdits();
        setStaleNote(
          'metadata.json が外部で更新されていたため、候補を読み直しました。内容を確認してもう一度切り抜いてください。',
        );
      } catch {
        setStaleNote(
          'metadata.json を読み直せませんでした。一覧へ戻って読み込み直してください。',
        );
      }
      return null;
    }
    return knownMtime;
  }

  /** イベントに保存済みの手動範囲 (試合区間へクランプ、CLI と同じ 0.01 秒丸め)。無効なら null。 */
  function savedManualRange(position: number): { start: number; end: number } | null {
    // position は events から作った候補の位置なので allEvents は存在する。
    const event = allEvents![position - 1]!;
    const raw = overrideWindowFor(event);
    if (raw === null) return null;
    let span: { start: number; end: number } | null = null;
    const matches = metadata?.matches;
    if (matches !== undefined) {
      for (const match of matches) {
        if (
          match.index === event.match_index &&
          Number.isInteger(match.index) &&
          Number.isFinite(match.start_time) &&
          Number.isFinite(match.end_time) &&
          match.end_time > match.start_time
        ) {
          span = { start: match.start_time, end: match.end_time };
        }
      }
    }
    const lo = Math.max(0, span?.start ?? 0);
    const hi = span?.end ?? Number.POSITIVE_INFINITY;
    const start = round2(Math.max(lo, Math.min(raw.start, hi)));
    const end = round2(Math.max(start, Math.min(raw.end, hi)));
    if (end <= start) return null;
    return { start, end };
  }

  /** 行の [この範囲を確認] — 実際に書かれる区間を積んで preview へ。 */
  function confirmRange(candidate: ClipCandidate): void {
    const message =
      validateMargins(preText, postText) ?? (hasHighlights ? null : validateGap(gapText));
    setMarginsError(message);
    if (message !== null) return;
    const planned = windowFor(candidate.position);
    const matchIndex = candidate.event.match_index;
    if (planned === null || matchIndex === null) return;
    let savePosition = candidate.position;
    const rowPositions =
      highlightView !== null
        ? highlightView.positionsByPosition.get(candidate.position)!
        : null;
    if (rowPositions !== null) {
      savePosition =
        rowPositions.find((p) => savedManualRange(p) !== null) ??
        candidate.position;
    }
    const saved = savedManualRange(savePosition);
    // ae-eval5 M2: ハイライト表示は行の書き出し区間 (手動範囲の包絡 = planned) で
    // 開く。保存先 1 件の範囲で開くと、保存時に他のイベントの手動範囲まで
    // その範囲へ上書きされ、包絡が縮んで映像 (KO 等) が失われる。
    const range = highlightView !== null ? planned : (saved ?? planned);
    // #1156: 「自動範囲」= 手動上書きを消したときの実効区間 (束ね + クランプ込み)。
    // ハイライト表示ではハイライト全体の手動範囲を外した計画で求める (ae-eval4 N6)。
    const baseline =
      highlightView !== null
        ? planHighlightClipBaseline(
            allEvents,
            metadata?.matches ?? [],
            normalizedHighlights,
            clipMargins.pre,
            clipMargins.post,
            savePosition,
            { clearPositions: rowPositions!, top: topCount },
          )
        : planClipBaseline(
            allEvents,
            metadata?.matches ?? [],
            clipMargins.pre,
            clipMargins.post,
            clipMargins.gap,
            candidate.position,
          );
    // #1229 review 1-3: openPreviewFor は clipRange を落として境界エディタを
    // 開くため、クリップ範囲指定はその後に載せる (順序を逆にすると消える)。
    openPreviewFor(matchIndex);
    setClipRange({
      ...range,
      matchIndex,
      position: savePosition,
      baseline,
      ...(highlightView !== null
        ? { scope: 'highlight' as const, scopePositions: rowPositions! }
        : {}),
      ...(saved !== null ? { planned } : {}),
    });
    setPendingSeekSeconds(range.start);
  }

  if (!metadata) {
    return (
      <div className={screenLayout.screenScroll} data-testid="clips-screen" data-status="idle">
        <div className={styles.emptyNote} role="status" data-testid="clips-metadata-missing">
          metadata.json が読み込まれていません。先に検出を実行してください。
        </div>
        <button
          type="button"
          className={screenLayout.backButton}
          onClick={() => navigate('complete')}
        >
          ◀ 一覧へ
        </button>
      </div>
    );
  }

  return (
    <div className={screenLayout.screenScroll} data-testid="clips-screen" data-status={displayedStatus}>
      <SampleModeBanner />

      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => navigate('complete')}
        videoPath={videoSource}
        pathTestId="clips-path"
        caption="CLIPS"
        title="KO / ASSIST の前後を切り抜く"
        purpose="KO / ASSIST が表示された時刻の前後を秒数で指定して、元録画からクリップを切り出します。1 件ずつ範囲を確認して切り抜けます。スコア上位 N 件は見せ場（1 ハイライト = 1 クリップ）ごとにまとめて切り抜けます。"
      />

      <AllaganFrame className={styles.panel}>
        <div className={styles.controls}>
          <div className={styles.controlField}>
            <label htmlFor={preInputId}>前 (秒)</label>
            <HelpTip label="前 (秒)の説明" testId="clips-pre-help">
              {PRE_HELP}
            </HelpTip>
            <input
              id={preInputId}
              type="number"
              min={0}
              step={1}
              value={preText}
              aria-label="前 (秒)"
              onChange={(e) => {
                setPreText(e.target.value);
                setMarginsError(null);
              }}
            />
          </div>
          <div className={styles.controlField}>
            <label htmlFor={postInputId}>後 (秒)</label>
            <HelpTip label="後 (秒)の説明" testId="clips-post-help">
              {POST_HELP}
            </HelpTip>
            <input
              id={postInputId}
              type="number"
              min={0}
              step={1}
              value={postText}
              aria-label="後 (秒)"
              onChange={(e) => {
                setPostText(e.target.value);
                setMarginsError(null);
              }}
            />
          </div>
          {!hasHighlights && (
            <div className={styles.controlField}>
              <label htmlFor={gapInputId}>束ね (秒)</label>
              <HelpTip label="束ね (秒)の説明" testId="clips-gap-help">
                {GAP_HELP}
              </HelpTip>
              <input
                id={gapInputId}
                type="number"
                min={0}
                step={1}
                value={gapText}
                aria-label="束ね (秒)"
                onChange={(e) => {
                  setGapText(e.target.value);
                  setMarginsError(null);
                }}
              />
            </div>
          )}
          <div className={styles.controlField}>
            <label htmlFor={codecSelectId}>形式</label>
            <HelpTip label="形式の説明" testId="clips-codec-help">
              {CODEC_HELP}
            </HelpTip>
            <select
              id={codecSelectId}
              value={codec}
              aria-label="形式"
              data-testid="clips-codec"
              onChange={(e) => setCodec(e.target.value === 'h264' ? 'h264' : 'copy')}
            >
              <option value="copy">無劣化 (copy)</option>
              <option value="h264">再エンコード (h264)</option>
            </select>
          </div>
          <div className={styles.controlField}>
            <label htmlFor={resolutionSelectId}>解像度</label>
            <HelpTip label="解像度の説明" testId="clips-resolution-help">
              {RESOLUTION_HELP}
            </HelpTip>
            <select
              id={resolutionSelectId}
              className={styles.resolutionSelect}
              value={codec === 'h264' ? resolution : 'original'}
              disabled={codec !== 'h264'}
              data-testid="clips-resolution"
              onChange={(e) => setResolution(parseClipResolution(e.target.value))}
            >
              <option value="original">元のまま</option>
              <option value="1080p">1080p（最大 1920×1080）</option>
              <option value="720p">720p（最大 1280×720）</option>
              <option value="1080x1920">縦長 9:16（1080×1920・上下ぼかし）</option>
            </select>
          </div>
          <div className={styles.controlField}>
            <label htmlFor={fpsSelectId}>fps 上限</label>
            <HelpTip label="fps 上限の説明" testId="clips-fps-help">
              {FPS_HELP}
            </HelpTip>
            <select
              id={fpsSelectId}
              value={codec === 'h264' ? fps : 'original'}
              disabled={codec !== 'h264'}
              data-testid="clips-fps"
              onChange={(e) => setFps(parseClipFpsCap(e.target.value))}
            >
              <option value="original">元のまま</option>
              <option value="60">上限 60fps</option>
              <option value="30">上限 30fps</option>
            </select>
          </div>
          {hasHighlights && (
            <>
              <div className={styles.controlField}>
                <label htmlFor={sortSelectId}>並び順</label>
                <HelpTip label="並び順の説明" testId="clips-sort-help">
                  {SORT_HELP}
                </HelpTip>
                <select
                  id={sortSelectId}
                  value={sortMode}
                  aria-label="並び順"
                  data-testid="clips-sort"
                  onChange={(e) =>
                    setSortMode(e.target.value === 'time' ? 'time' : 'score')
                  }
                >
                  <option value="score">スコア順</option>
                  <option value="time">発生順</option>
                </select>
              </div>
              <div className={styles.controlField}>
                <label htmlFor={topInputId}>上位 N 件</label>
                <HelpTip label="上位 N 件の説明" testId="clips-top-help">
                  {TOP_HELP}
                </HelpTip>
                <input
                  id={topInputId}
                  type="text"
                  inputMode="numeric"
                  pattern="[0-9]*"
                  value={topText}
                  placeholder="すべて"
                  aria-label="上位 N 件"
                  data-testid="clips-top"
                  onChange={(e) => setTopText(e.target.value)}
                />
              </div>
            </>
          )}
        </div>
        {topError !== null && (
          <div className={styles.fieldError} role="alert" data-testid="clips-top-error">
            {topError}
          </div>
        )}
        {!hasHighlights && candidates.length > 0 && (
          <div className={styles.note} data-testid="clips-no-scores">
            この metadata.json にはスコア情報がありません。KO / ASSIST を再検出するとスコア順に並べられます。
          </div>
        )}
        {hasHighlights && (
          <div className={styles.bulkRow}>
            <button
              type="button"
              className={screenLayout.secondaryButtonCompact}
              onClick={() => void cutTop()}
              disabled={runDisabled || runningHere || topCount === null}
              data-testid="clips-cut-top"
            >
              {topCount === null
                ? '⬦ 上位 N 件を切り抜く (N を入力)'
                : `⬦ 上位 ${topCount} 件を切り抜く`}
            </button>
            <span className={styles.note} data-testid="clips-cut-top-reason">
              {topCount === null
                ? '上位 N 件を入力すると、その件数をまとめて切り抜けます。'
                : `スコア上位 ${topCount} 件の見せ場を、1 ハイライト = 1 クリップとして切ります（ファイル番号はスコア順）。`}
            </span>
          </div>
        )}
        {candidates.length > 0 && (
          <div className={styles.bulkRow} data-testid="clips-digest-row">
            {hasHighlights && (
              <div className={styles.controlField}>
                <label htmlFor={digestOrderSelectId}>ダイジェスト並び順</label>
                <HelpTip label="ダイジェスト並び順の説明" testId="clips-digest-order-help">
                  {DIGEST_ORDER_HELP}
                </HelpTip>
                <select
                  id={digestOrderSelectId}
                  value={digestOrder}
                  data-testid="clips-digest-order"
                  onChange={(e) =>
                    setDigestOrder(e.target.value === 'score' ? 'score' : 'chronological')
                  }
                >
                  <option value="chronological">発生順</option>
                  <option value="score">スコア順</option>
                </select>
              </div>
            )}
            <button
              type="button"
              className={screenLayout.secondaryButtonCompact}
              onClick={() => void cutDigest()}
              disabled={
                runDisabled ||
                runningHere ||
                topError !== null ||
                visibleCandidates.length === 0
              }
              data-testid="clips-cut-digest"
            >
              ⬦ ダイジェスト 1 本にまとめる
            </button>
            <label className={styles.checkboxLabel}>
              <input
                type="checkbox"
                checked={keepClips}
                data-testid="clips-keep-clips"
                onChange={(e) => setKeepClips(e.target.checked)}
              />
              個別クリップも残す
            </label>
          </div>
        )}
        {codec === 'copy' && (
          <div className={styles.copyNote} data-testid="clips-copy-note">
            無劣化 (copy) はキーフレーム単位で切るため、指定した秒数より前後することがあります。ダイジェスト結合時も結合境界で最大約 2 秒ずれる可能性があります。厳密に指定・結合したいときは「再エンコード (h264)」を選んでください。
          </div>
        )}
        {codec === 'h264' && resolution === '1080x1920' && (
          <div className={styles.copyNote} data-testid="clips-vertical-note">
            縦長 9:16（1080×1920）で出力されます。前景は縦横比を保って中央に配置され、上下にぼかし背景が付きます。
          </div>
        )}
        {marginsError !== null && (
          <div className={styles.fieldError} role="alert" data-testid="clips-margins-error">
            {marginsError}
          </div>
        )}
        {runDisabled && (
          <div className={styles.note} role="status" data-testid="clips-run-disabled">
            {runDisabledReason}
          </div>
        )}
        {runningElsewhere && (
          <button
            type="button"
            className={styles.cancelButton}
            onClick={cancel}
            data-testid="clips-other-file-cancel"
          >
            中断
          </button>
        )}
        {outsideCount > 0 && (
          <div className={styles.note} data-testid="clips-outside-note">
            {outsideCount} 件は試合区間の外にあるため切り抜けません。
          </div>
        )}
        {staleNote !== null && (
          <div className={styles.note} role="status" data-testid="clips-stale-note">
            {staleNote}
          </div>
        )}

        {displayedStatus === 'running' && (
          <div className={styles.stateBlock} data-testid="clips-progress">
            <div className={styles.progressBox} role="status">
              <div className={styles.progressHeader}>
                <span className={styles.progressLabel}>{progressHeader.label}</span>
                <span className={styles.progressTime}>
                  {progressHeader.target}
                  {progress === null
                    ? ''
                    : ` ・ ${Math.round(percent ?? 0)}% ・ ${progress.stage}`}
                </span>
              </div>
              <div className={styles.progressBar}>
                <div
                  className={styles.progressFill}
                  style={{ width: `${percent ?? 0}%` }}
                />
              </div>
              {progress?.message !== undefined && progress.message !== '' && (
                <div className={styles.progressMessage}>{progress.message}</div>
              )}
            </div>
            <button type="button" className={styles.cancelButton} onClick={cancel}>
              中断
            </button>
          </div>
        )}

        {displayedStatus === 'complete' && result !== null && (
          <div className={styles.stateBlock} data-testid="clips-result">
            <div className={styles.summary} role="status">
              <span className={styles.summaryOk}>成功 {result.success}</span>
              <span className={styles.summaryDivider} aria-hidden="true">
                /
              </span>
              <span className={styles.summaryFail}>失敗 {result.failure}</span>
            </div>
            {result.output_paths.length > 0 && (
              <ul className={styles.outputList}>
                {result.output_paths.map((outputPath) => {
                  const displayPath = outputPath.replace(/\//g, '\\');
                  return (
                    <li key={outputPath} className={styles.outputItem}>
                      <span className={styles.outputPath} title={displayPath}>
                        {displayPath}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}
            {clipsOutputDir !== null && (
              <div className={styles.bulkRow}>
                <span className={styles.note} data-testid="clips-output-dir">
                  保存先: {clipsOutputDir}
                </span>
                <button
                  type="button"
                  className={screenLayout.secondaryButtonCompact}
                  onClick={() => {
                    setFolderOpenError(null);
                    void invoke('open_folder_in_explorer', {
                      path: clipsOutputDir,
                    }).catch((e: unknown) => {
                      const state = toErrorState(e);
                      setFolderOpenError(
                        state.hint
                          ? `フォルダを開けませんでした: ${state.message}（${state.hint}）`
                          : `フォルダを開けませんでした: ${state.message}`,
                      );
                    });
                  }}
                  data-testid="clips-open-folder"
                >
                  フォルダを開く
                </button>
                {folderOpenError !== null && (
                  <span
                    className={styles.note}
                    role="alert"
                    data-testid="clips-open-folder-error"
                  >
                    {folderOpenError}
                  </span>
                )}
              </div>
            )}
          </div>
        )}

        {runIsForThisFile &&
          failures.length > 0 &&
          (displayedStatus === 'complete' || displayedStatus === 'error') && (
            <div className={styles.stateBlock} role="alert" data-testid="clips-failures-block">
              <div className={styles.listHeader}>失敗したクリップ</div>
              <ul className={styles.failureList} data-testid="clips-failures">
                {failures.map((failure, index) => (
                  <li key={`${failure.matchIndex}-${index}`}>
                    <div>{formatClipFailureLine(failure.matchIndex, failure.message, failureLabels)}</div>
                    {failure.hint && (
                      <div data-testid={`clips-failure-hint-${failure.matchIndex}-${index}`}>
                        <InlineErrorHint hint={failure.hint} />
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            </div>
          )}

        {displayedStatus === 'error' && (
          <div className={styles.stateBlock} data-testid="clips-error">
            {cancelled ? (
              <div className={styles.note} role="status" data-testid="clips-cancelled">
                {`切り抜きを中断しました。進行中の一時ファイル（.allaganeye-part.*.part.mp4 / .allaganeye-part.*.part.txt）は自動で削除されます。保存先（${splitPath(filePath!).parentDir.replace(/\//g, '\\')}\\clips）に使用中などで万一残っている場合は削除して構いません（同じフォルダで次回書き出すと、1 時間より古い残骸も自動で掃除されます）。`}
              </div>
            ) : (
              <div className={screenLayout.errorMessage} role="alert">
                <span>{error?.message ?? toErrorState(error).message}</span>
                {error?.hint !== null && error?.hint !== undefined && (
                  <span className={styles.errorHint}>{error.hint}</span>
                )}
                {canOverwriteRetry && lastAction !== null && (
                  <button
                    type="button"
                    className={screenLayout.secondaryButtonCompact}
                    onClick={() => void executeCut(lastAction, true)}
                    disabled={runDisabled}
                    data-testid="clips-overwrite-retry"
                  >
                    上書きして切り抜く
                  </button>
                )}
              </div>
            )}
          </div>
        )}

        {candidates.length === 0 ? (
          <div className={styles.emptyBlock}>
            <div
              className={styles.emptyNote}
              data-testid="clips-empty"
              data-reason={emptyState.reason}
            >
              {emptyState.message}
            </div>
            {emptyState.detail !== null && (
              <div className={styles.note} data-testid="clips-empty-detail">
                {emptyState.detail}
              </div>
            )}
            {!isSample && (
              <button
                type="button"
                className={screenLayout.secondaryButtonCompact}
                onClick={() => navigate('indicators')}
              >
                {emptyState.actionLabel}
              </button>
            )}
          </div>
        ) : visibleCandidates.length === 0 ? (
          <div className={styles.emptyBlock}>
            <div className={styles.emptyNote} data-testid="clips-top-empty">
              {topCount !== null
                ? `上位 ${topCount} 件に切り抜けるイベントがありません。`
                : '切り抜けるハイライトがありません。'}
            </div>
          </div>
        ) : (
          <div className={styles.groups}>
            {groups.map((group) => (
              <div
                key={group.matchIndex}
                className={styles.group}
                data-testid={`clips-group-${group.matchIndex}`}
              >
                <div className={styles.groupHeading}>
                  {`MATCH_${String(group.matchIndex).padStart(3, '0')}`}
                </div>
                <ul className={styles.candidateList}>
                  {group.candidates.map((candidate) => {
                    const { event, position } = candidate;
                    const kindLabel = signalLabel(event.signal_id) ?? event.signal_id;
                    // 実際に書き出される区間 (束ね + 試合区間クランプ済)。
                    const range = windowFor(position);
                    const rowPositions =
                      highlightView?.positionsByPosition.get(position) ?? [position];
                    // ae-eval6 adversarial-02: 試合外の手動範囲は planner が無効として
                    // 自動範囲に戻すので、バッジも有効な範囲のときだけ付ける。
                    const manual = rowPositions.some((p) => savedManualRange(p) !== null);
                    // ae-eval6 N17: 試合外の手動範囲が自動範囲へ戻されたことを注記する。
                    // round2 のゼロ幅崩壊で「範囲外」になる行には出さない。
                    const manualOutside =
                      range !== null &&
                      rowPositions.some((p) => {
                        const ev = allEvents?.[p - 1];
                        return (
                          ev !== undefined &&
                          overrideWindowFor(ev) !== null &&
                          savedManualRange(p) === null
                        );
                      });
                    const score =
                      highlightView !== null
                        ? highlightView.infoByPosition.get(position)
                        : highlightScores.get(position);
                    const duration =
                      range === null ? 0 : Math.max(0, range.end - range.start);
                    // #1229 R6 + ae-eval3: 同じクリップを共有する 2 行目以降は
                    // [切り抜く] を無効にする (先頭以外を切り抜くと、同じファイル名で exit 5 になる)。
                    // ハイライト表示は 1 行 = 1 クリップなので共有しない。
                    const firstOfClip = representative.get(position);
                    const isSecondary =
                      highlightView === null &&
                      firstOfClip !== undefined &&
                      firstOfClip !== position;
                    return (
                      <li
                        key={`${event.signal_id}-${event.timestamp}-${position}`}
                        className={styles.candidateItem}
                        data-testid={`clips-candidate-${position}`}
                      >
                        <span className={styles.kindBadge} data-kind={event.signal_id}>
                          {kindLabel}
                        </span>
                        <span className={styles.timeRange}>
                          {`${fmtClockTime(event.timestamp)} - ${fmtClockTime(event.end)}`}
                        </span>
                        {score !== undefined && (
                          <span
                            className={styles.scoreBadge}
                            title={
                              highlightView !== null
                                ? `ハイライトスコア ${score.score.toFixed(3)} / 書き出し順 (ファイル番号) ${score.rank}`
                                : `ハイライトスコア ${score.score.toFixed(3)} / ハイライト順位 #${score.rank}`
                            }
                            data-testid={`clips-score-${position}`}
                          >
                            score {score.score.toFixed(3)} ・ #{score.rank}
                          </span>
                        )}
                        <span className={styles.clipRange}>
                          {range === null
                            ? '範囲外'
                            : `範囲 ${fmtClockTime(range.start)} - ${fmtClockTime(range.end)} ・ ${duration.toFixed(1)} 秒`}
                        </span>
                        {manual && (
                          <span
                            className={styles.manualBadge}
                            title="プレビューで指定したクリップ範囲"
                            data-testid={`clips-manual-${position}`}
                          >
                            手動
                          </span>
                        )}
                        {manualOutside && (
                          <span
                            className={styles.note}
                            data-testid={`clips-manual-outside-${position}`}
                          >
                            手動範囲が試合外のため自動範囲を使用します
                          </span>
                        )}
                        {(highlightView?.excludedByPosition.get(position)?.length ?? 0) > 0 && (
                          <span
                            className={styles.note}
                            data-testid={`clips-excluded-${position}`}
                          >
                            {`手動範囲の外にあるイベントは書き出されません: ${
                              highlightView!.excludedByPosition.get(position)!.length
                            } 件（${highlightView!.excludedByPosition
                              .get(position)!
                              .map((entry) => fmtClockTime(entry.timestamp))
                              .join(', ')}）`}
                          </span>
                        )}
                        {isSecondary && (
                          <span className={styles.note} data-testid={`clips-shared-${position}`}>
                            同じクリップに含まれます（先頭の行で切り抜けます）
                          </span>
                        )}
                        <button
                          type="button"
                          className={screenLayout.secondaryButtonCompact}
                          onClick={() => confirmRange(candidate)}
                          disabled={range === null}
                          aria-label={`${kindLabel} ${fmtClockTime(event.timestamp)} の範囲をプレビューで確認`}
                          data-testid={`clips-preview-${position}`}
                        >
                          この範囲を確認
                        </button>
                        <button
                          type="button"
                          className={styles.cutButton}
                          onClick={() =>
                            void cutOne(
                              position,
                              highlightView !== null,
                              topCount,
                            )
                          }
                          disabled={
                            runDisabled ||
                            runningHere ||
                            range === null ||
                            isSecondary
                          }
                          aria-label={`${kindLabel} ${fmtClockTime(event.timestamp)} を切り抜く`}
                          title={
                            isSecondary
                              ? '同じクリップの先頭の行で切り抜けます'
                              : undefined
                          }
                          data-testid={`clips-cut-${position}`}
                        >
                          ⬦ 切り抜く
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>
            ))}
          </div>
        )}
      </AllaganFrame>
    </div>
  );
}
