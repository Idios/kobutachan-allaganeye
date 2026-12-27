/**
 * ExportScreen / MinimapScreen で共有する一括実行・進捗計算・領域選択の純粋ヘルパー。
 */
import { stripExtendedPathPrefix } from './path';
import type { RegionPx } from './region';

export type MatchStatus = 'pending' | 'running' | 'done' | 'error' | 'skipped';

export interface MatchState {
  status: MatchStatus;
  percent: number;
  error?: string;
  errorHint?: string;
  /** GPU encoder 失敗時に libx264 へ retry したときの per-match notice。 */
  fallbackNotice?: string;
}

export interface BatchProgressPayload {
  match_index: number;
  percent: number;
  stage: 'encoding' | 'done' | 'error' | 'fallback';
  message?: string;
  hint?: string;
  /** 例: `"h264_nvenc -> libx264"`。`stage === 'fallback'` で入る。 */
  fallback_from?: string;
}

export interface EncoderSlot {
  slot_index: number;
  encoder_kind: 'Libx264' | 'Nvenc' | 'Qsv' | 'Amf';
  display_label: string;
}

export const LIBX264_SLOT: EncoderSlot = {
  slot_index: 0,
  encoder_kind: 'Libx264',
  display_label: 'libx264 (CPU)',
};

export interface ExportSummary {
  success: number;
  failure: number;
  skipped: number;
  cancelled: boolean;
}

export interface BatchMatchLike {
  index: number;
  type_override?: string | null;
  post_match?: boolean;
}

export interface BatchProgressMetrics<T extends BatchMatchLike> {
  countedMatches: T[];
  doneCount: number;
  errorCount: number;
  overallPercent: number;
  elapsedSec: number | null;
  remainingSec: number | null;
}

export interface MinimapProposalItem {
  matchIndex: number;
  region: RegionPx | null;
  confidence: number;
  scattered: boolean;
}

export interface OverlayDragRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * source video の親ディレクトリを既定出力先として返す。
 * Windows 拡張長パス `\\?\` を除去し、ドライブ直下では区切り文字を残す (#680 / #1172)。
 */
export function deriveDefaultOutDir(videoSource: string | null): string {
  if (!videoSource) return '';
  const normalized = stripExtendedPathPrefix(videoSource);
  const idx = Math.max(normalized.lastIndexOf('/'), normalized.lastIndexOf('\\'));
  if (idx <= 0) return '';
  const parent = normalized.slice(0, idx);
  if (/^[A-Za-z]:$/.test(parent)) return normalized.slice(0, idx + 1);
  return parent;
}

/** H.264 エンコーダボタンに表示するバッジ文字列を組み立てる。 */
export function formatEncoderBadge(slots: readonly EncoderSlot[]): string {
  return slots.length > 1
    ? `${slots[0].display_label.split(' ')[0]} ×${slots.length}`
    : slots[0].display_label;
}

/** 個別 match index の除外状態を反転した新しい Set を返す。 */
export function toggleExcludedIndex(
  prev: ReadonlySet<number>,
  matchIndex: number,
): ReadonlySet<number> {
  const next = new Set(prev);
  if (next.has(matchIndex)) {
    next.delete(matchIndex);
  } else {
    next.add(matchIndex);
  }
  return next;
}

/** `skip` と `post_match` を除く全試合を一括選択 / 一括解除した新しい Set を返す。 */
export function toggleAllExcludedIndexes(
  prev: ReadonlySet<number>,
  matches: readonly BatchMatchLike[],
  selectAll: boolean,
): ReadonlySet<number> {
  const next = new Set(prev);
  for (const m of matches) {
    if (m.type_override === 'skip' || m.post_match) continue;
    if (selectAll) {
      next.delete(m.index);
    } else {
      next.add(m.index);
    }
  }
  return next;
}

/** 実行開始時の per-match 初期状態マップを作る。 */
export function createInitialMatchStates(
  matches: readonly BatchMatchLike[],
  excludedIndexes: ReadonlySet<number>,
): Record<number, MatchState> {
  const nextStates: Record<number, MatchState> = {};
  for (const m of matches) {
    if (m.type_override === 'skip' || m.post_match || excludedIndexes.has(m.index)) {
      nextStates[m.index] = { status: 'skipped', percent: 0 };
    } else {
      nextStates[m.index] = { status: 'pending', percent: 0 };
    }
  }
  return nextStates;
}

/** 1 件の進捗イベントを per-match 状態マップへ反映する。 */
export function applyMatchProgressEvent(
  prev: Record<number, MatchState>,
  p: BatchProgressPayload,
): Record<number, MatchState> {
  const prior = prev[p.match_index] ?? {
    status: 'pending' as MatchStatus,
    percent: 0,
  };
  let status: MatchStatus = prior.status;
  if (p.stage === 'encoding') status = 'running';
  else if (p.stage === 'done') status = 'done';
  else if (p.stage === 'error') status = 'error';
  else if (p.stage === 'fallback') status = 'running';
  const fallbackNotice =
    p.stage === 'fallback'
      ? (p.message ?? `${p.fallback_from ?? 'GPU encoder'} 失敗、libx264 で再試行`)
      : prior.fallbackNotice;
  return {
    ...prev,
    [p.match_index]: {
      ...prior,
      status,
      percent: p.percent,
      error: p.stage === 'error' ? p.message : prior.error,
      errorHint: p.stage === 'error' ? (p.hint?.trim() || undefined) : prior.errorHint,
      fallbackNotice,
    },
  };
}

/** 対象試合集合から完了数・エラー数・全体進捗 %・経過 / 残り秒を計算する。 */
export function computeBatchProgressMetrics<T extends BatchMatchLike>(args: {
  matches: readonly T[];
  excludedIndexes: ReadonlySet<number>;
  matchStates: Readonly<Record<number, MatchState>>;
  startMs: number | null;
  nowMs: number;
  running: boolean;
}): BatchProgressMetrics<T> {
  const { matches, excludedIndexes, matchStates, startMs, nowMs, running } = args;
  const countedMatches = matches.filter(
    (m) => m.type_override !== 'skip' && !m.post_match && !excludedIndexes.has(m.index),
  );
  const doneCount = countedMatches.filter((m) => matchStates[m.index]?.status === 'done').length;
  const errorCount = countedMatches.filter((m) => matchStates[m.index]?.status === 'error').length;
  const totalPercentSum = countedMatches.reduce((acc, m) => {
    const s = matchStates[m.index];
    if (!s) return acc;
    if (s.status === 'done') return acc + 100;
    if (s.status === 'running') return acc + s.percent;
    return acc;
  }, 0);
  const overallPercent =
    countedMatches.length === 0 ? 0 : Math.round(totalPercentSum / countedMatches.length);
  const elapsedSec = startMs === null ? null : Math.max(0, (nowMs - startMs) / 1000);
  const totalProgressUnits = totalPercentSum / 100;
  const remainingUnits = Math.max(0, countedMatches.length - totalProgressUnits);
  const remainingSec =
    !running || elapsedSec === null || totalProgressUnits === 0
      ? null
      : (elapsedSec / totalProgressUnits) * remainingUnits;
  return {
    countedMatches,
    doneCount,
    errorCount,
    overallPercent,
    elapsedSec,
    remainingSec,
  };
}

/** minimap 自動検出候補から表示中試合優先・なければ最大 confidence を選ぶ。 */
export function selectBestMinimapProposal(
  proposals: readonly MinimapProposalItem[],
  currentMatchIndex: number | null,
): MinimapProposalItem | null {
  const withRegion = proposals.filter((p) => p.region !== null);
  const current = withRegion.find((p) => p.matchIndex === currentMatchIndex);
  return current ?? [...withRegion].sort((a, b) => b.confidence - a.confidence)[0] ?? null;
}

/** minimap 切り抜き開始ボタンの無効理由を返す (実行可能なら空文字)。 */
export function describeMinimapStartDisabledReason(args: {
  isSample: boolean;
  sampleReason: string;
  detecting: boolean;
  region: RegionPx | null;
  regionError: string | null;
  countedCount: number;
  running: boolean;
  cancelling: boolean;
}): string {
  const {
    isSample,
    sampleReason,
    detecting,
    region,
    regionError,
    countedCount,
    running,
    cancelling,
  } = args;
  if (isSample) return sampleReason;
  if (detecting) return '自動検出中です';
  if (!region) return '領域を指定してください';
  if (regionError) return `領域エラー: ${regionError}`;
  if (countedCount === 0) return '切り抜き対象が 0 件です';
  if (running) return '切り抜き中です';
  if (cancelling) return '中断処理中です';
  return '';
}

/** ドラッグ始点・終点・基準原点からオーバーレイ相対の矩形を算出する。 */
export function computeOverlayDragRect(
  start: { x: number; y: number },
  cur: { x: number; y: number },
  origin: { left: number; top: number },
): OverlayDragRect {
  return {
    left: Math.min(start.x, cur.x) - origin.left,
    top: Math.min(start.y, cur.y) - origin.top,
    width: Math.abs(cur.x - start.x),
    height: Math.abs(cur.y - start.y),
  };
}
