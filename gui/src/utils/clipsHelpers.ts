/**
 * ClipsScreen 向けの純粋計算・検証ヘルパー。
 */
import type { ClipFpsCap, ClipResolution } from '../state/clipsStore';
import type { Highlight, HighlightEvent } from '../types/metadata.generated';
import { signalLabel } from './signals';

const SECONDS_RE = /^\d+(\.\d+)?$/;

/** 上位 N は 10 進の整数だけを受ける (`1e1` / `0x3` を数値として受け入れない)。 */
const TOP_COUNT_RE = /^\d+$/;

/** CLI が既存出力を拒否したときの文言 (allaganeye/commands/clips.py)。 */
const ALREADY_EXISTS_MARKER = 'clip output(s) already exist';

/** 切り抜き候補が 0 件のときの理由 (#1141)。 */
export type ClipEmptyReason =
  | 'indicator-failed'
  | 'indicator-skipped'
  | 'not-scanned'
  | 'no-events'
  | 'no-usable-events';

export interface ClipEmptyState {
  reason: ClipEmptyReason;
  message: string;
  /** 補足 (失敗理由 / OFF の可能性等)。表示しないときは null。 */
  detail: string | null;
  /** 次の行動を促すボタンの可視名 (`isSample` のときは描画しない)。 */
  actionLabel: string;
}

/**
 * 候補 0 件の原因を 1 つに潰さず切り分ける (#1141)。
 */
export function describeEmptyCandidates(args: {
  /** `metadata.events` が配列として存在するか (キー欠落と空配列を区別する)。 */
  eventsKeyPresent: boolean;
  eventCount: number;
  indicatorStatus: 'detected' | 'skipped' | 'failed' | null;
  /** `warnings[]` の `indicators_failed.context.error` (あれば)。 */
  failureDetail: string | null;
}): ClipEmptyState {
  const { eventsKeyPresent, eventCount, indicatorStatus, failureDetail } = args;
  if (!eventsKeyPresent && indicatorStatus === 'failed') {
    return {
      reason: 'indicator-failed',
      message: 'KO / ASSIST の検出に失敗しました（試合の分割は完了しています）。',
      detail: failureDetail,
      actionLabel: '⬦ KO / ASSIST を検出',
    };
  }
  if (!eventsKeyPresent && indicatorStatus === 'skipped') {
    return {
      reason: 'indicator-skipped',
      message: '詳細設定で KO / ASSIST 検出を OFF のまま検出したため、イベントがありません。',
      detail: 'ここから検出すると metadata.json に結果が書き込まれます。',
      actionLabel: '⬦ KO / ASSIST を検出',
    };
  }
  if (!eventsKeyPresent) {
    return {
      reason: 'not-scanned',
      message: 'まだ KO / ASSIST を検出していません。',
      detail:
        'この metadata.json は KO / ASSIST の結果を持っていません（詳細設定で OFF のまま検出した場合もここに出ます）。',
      actionLabel: '⬦ KO / ASSIST を検出',
    };
  }
  if (eventCount === 0) {
    return {
      reason: 'no-events',
      message: 'KO / ASSIST は検出されませんでした（0 件）。',
      detail: '戦意値ゲージが映っていない区間だけだった可能性があります。再検出できます。',
      actionLabel: '⬦ KO / ASSIST を再検出',
    };
  }
  return {
    reason: 'no-usable-events',
    message: '切り抜ける KO / ASSIST がありません。',
    detail: '検出されたイベントはすべて試合区間の外か、未対応の種類です。',
    actionLabel: '⬦ KO / ASSIST の一覧を見る',
  };
}

export interface ClipCandidate {
  event: HighlightEvent;
  /**
   * `metadata.events` の **1 始まりの位置**。CLI `--event-index` にそのまま渡す
   * (絞り込んでもクリップ番号は振り直されない)。
   */
  position: number;
}

export interface ClipCandidateGroup {
  matchIndex: number;
  candidates: ClipCandidate[];
}

/** イベント位置 -> L6 スコアとハイライト順位 (#135)。 */
export interface HighlightScore {
  score: number;
  rank: number;
}

/**
 * `metadata.highlights[]` を `events[]` の 1 始まり位置で引ける Map にする。
 *
 * 同じイベントが複数のハイライトに含まれる壊れた metadata では、高い方の
 * スコアを採る (CLI の `rank_clips` と同じ規則)。
 */
export function buildHighlightScoreMap(
  highlights: readonly Highlight[] | undefined,
): Map<number, HighlightScore> {
  const out = new Map<number, HighlightScore>();
  if (!highlights) return out;
  for (const highlight of highlights) {
    for (const position of highlight.event_positions) {
      const previous = out.get(position);
      if (previous === undefined || highlight.score > previous.score) {
        out.set(position, { score: highlight.score, rank: highlight.index });
      }
    }
  }
  return out;
}

/**
 * `metadata.events` から切り抜き候補を作る。
 *
 * - 未知の `signal_id` は落とす (#127 §4-3: 未知信号は既定で無視)
 * - `match_index` が null の区間は落とす (CLI も試合区間へクランプできないため対象外)
 * - **`position` は元の並びのまま** (描画順で振り直さない)
 */
export function collectClipCandidates(
  events: readonly HighlightEvent[] | undefined,
): ClipCandidate[] {
  if (!events) return [];
  const out: ClipCandidate[] = [];
  events.forEach((event, index) => {
    if (signalLabel(event.signal_id) === null) return;
    if (event.match_index === null) return;
    out.push({ event, position: index + 1 });
  });
  return out;
}

/**
 * 候補を `match_index` ごとにまとめる (試合 index 昇順)。
 *
 * `scores` を渡すと各グループ内を **スコア降順 -> rank 昇順 -> 時刻順**、グループ間を **最大スコア降順 -> 試合 index 昇順** に並べる。
 */
export function groupClipCandidates(
  candidates: readonly ClipCandidate[],
  scores?: ReadonlyMap<number, HighlightScore>,
): ClipCandidateGroup[] {
  const byMatch = new Map<number, ClipCandidate[]>();
  for (const candidate of candidates) {
    const matchIndex = candidate.event.match_index;
    if (matchIndex === null) continue;
    const bucket = byMatch.get(matchIndex);
    if (bucket) bucket.push(candidate);
    else byMatch.set(matchIndex, [candidate]);
  }
  const entries = [...byMatch.entries()];
  if (scores) {
    const best = (bucket: ClipCandidate[]): number =>
      Math.max(...bucket.map((candidate) => scores.get(candidate.position)?.score ?? -1));
    entries.sort(([aIndex, a], [bIndex, b]) => {
      const diff = best(b) - best(a);
      return diff !== 0 ? diff : aIndex - bIndex;
    });
  } else {
    entries.sort(([a], [b]) => a - b);
  }
  return entries.map(([matchIndex, bucket]) => ({
    matchIndex,
    candidates: [...bucket].sort((a, b) => {
      if (scores) {
        const aScore = scores.get(a.position)?.score ?? -1;
        const bScore = scores.get(b.position)?.score ?? -1;
        if (aScore !== bScore) return bScore - aScore;
        const aRank = scores.get(a.position)?.rank ?? Number.POSITIVE_INFINITY;
        const bRank = scores.get(b.position)?.rank ?? Number.POSITIVE_INFINITY;
        if (aRank !== bRank) return aRank - bRank;
      }
      return a.event.timestamp - b.event.timestamp;
    }),
  }));
}

/**
 * 前後秒数フォームの client-side 検証。CLI は 0 以上の有限値しか受け付けない。
 */
export function validateMargins(preText: string, postText: string): string | null {
  for (const [label, text] of [
    ['前', preText],
    ['後', postText],
  ] as const) {
    if (!SECONDS_RE.test(text.trim())) {
      return `${label} は 0 以上の秒数で入力してください (例: 10)`;
    }
  }
  return null;
}

/**
 * 束ね幅 (`--gap`) の client-side 検証。CLI は 0 以上の有限値しか受け付けない。
 */
export function validateGap(gapText: string): string | null {
  if (!SECONDS_RE.test(gapText.trim())) {
    return '束ね は 0 以上の秒数で入力してください (例: 5)';
  }
  return null;
}

/** 表示用の寛容なパース。入力途中は 0 として扱う (実行時は `validateGap` が先に弾く)。 */
export function parseGapSafe(gapText: string): number {
  const trimmed = gapText.trim();
  return SECONDS_RE.test(trimmed) ? Number(trimmed) : 0;
}

/**
 * 表示用の寛容なパース。入力途中でも行の表示を壊さないよう不正値は 0 として扱う。
 */
export function parseMarginsSafe(preText: string, postText: string): { pre: number; post: number } {
  const read = (text: string): number => {
    const trimmed = text.trim();
    return SECONDS_RE.test(trimmed) ? Number(trimmed) : 0;
  };
  return { pre: read(preText), post: read(postText) };
}

/** 既存クリップ衝突エラーかどうかを判定する (OS 汎用メッセージは拾わない)。 */
export function isAlreadyExistsError(
  error: { message?: string; code?: string | null } | null | undefined,
): boolean {
  if (error === null || error === undefined) return false;
  if (error.code === 'io.already_exists') return true;
  return typeof error.message === 'string' && error.message.includes(ALREADY_EXISTS_MARKER);
}

/** 上位 N 件入力を解析し、範囲外や非整数ならエラー文言を返す。 */
export function parseTopCount(args: { topText: string; maxTop: number; hasHighlights: boolean }): {
  topCount: number | null;
  topError: string | null;
} {
  const { topText, maxTop, hasHighlights } = args;
  const trimmedTop = topText.trim();
  const parsedTop = TOP_COUNT_RE.test(trimmedTop) ? Number(trimmedTop) : Number.NaN;
  const topCount =
    Number.isInteger(parsedTop) && parsedTop >= 1 && parsedTop <= maxTop ? parsedTop : null;
  const topError =
    hasHighlights && trimmedTop !== '' && topCount === null
      ? `上位 N 件は 1 以上 ${maxTop} 以下の整数で指定してください`
      : null;
  return { topCount, topError };
}

/**
 * 同じクリップを共有する候補グループごとの先頭 (代表) position を求める。
 */
export function computeRepresentativeMap(
  groups: readonly ClipCandidateGroup[],
  windows: ReadonlyMap<number, unknown>,
  planGroups: ReadonlyMap<number, number>,
): Map<number, number> {
  const ordered = groups.flatMap((group) => group.candidates);
  const keyToFirst = new Map<number, number>();
  for (const candidate of ordered) {
    if (!windows.has(candidate.position)) continue;
    const key = planGroups.get(candidate.position) ?? candidate.position;
    if (!keyToFirst.has(key)) keyToFirst.set(key, candidate.position);
  }
  const map = new Map<number, number>();
  for (const candidate of ordered) {
    if (!windows.has(candidate.position)) continue;
    const key = planGroups.get(candidate.position) ?? candidate.position;
    map.set(candidate.position, keyToFirst.get(key)!);
  }
  return map;
}

/** CLI の 1 始まりクリップ番号 (`match_index`) から一覧の行ラベルを引く Map を作る。 */
export function buildClipFailureLabels(args: {
  highlightRows?: readonly { rank: number; label: string }[];
  singleClip?: { clipNumber: number; label: string } | null;
}): Map<number, string> {
  const labels = new Map<number, string>();
  if (args.highlightRows && args.highlightRows.length > 0) {
    for (const row of args.highlightRows) {
      labels.set(row.rank, row.label);
    }
  } else if (args.singleClip) {
    labels.set(args.singleClip.clipNumber, args.singleClip.label);
  }
  return labels;
}

/** 失敗一覧の 1 行を組み立てる（対応する行ラベルがあれば併記する）。 */
export function formatClipFailureLine(
  matchIndex: number,
  message: string,
  labels: ReadonlyMap<number, string>,
): string {
  if (matchIndex === 0) return `ダイジェスト: ${message}`;
  const label = labels.get(matchIndex);
  return label
    ? `クリップ #${matchIndex}（${label}）: ${message}`
    : `クリップ ${matchIndex}: ${message}`;
}

/** 進捗ヘッダの表示文言を組み立てる（Stage 2 の concat / match_index 0 を区別する）。 */
export function describeClipProgress(
  progress: { match_index: number; stage: string } | null,
): { label: string; target: string } {
  if (progress === null) return { label: '切り抜き中', target: 'clip —' };
  if (progress.stage === 'concat' || progress.match_index === 0) {
    return { label: 'ダイジェスト結合中', target: 'digest' };
  }
  return {
    label: '切り抜き中',
    target: `clip ${String(progress.match_index).padStart(3, '0')}`,
  };
}

/** `codec === 'h264'` かつ `'original'` 以外の解像度・fps 上限だけをリクエストへ含める。 */
export function effectiveVideoOptions(
  codec: 'copy' | 'h264',
  resolution: ClipResolution,
  fps: ClipFpsCap,
): { resolution?: ClipResolution; fps?: ClipFpsCap } {
  if (codec !== 'h264') return {};
  return {
    ...(resolution !== 'original' ? { resolution } : {}),
    ...(fps !== 'original' ? { fps } : {}),
  };
}

export function parseClipResolution(value: string): ClipResolution {
  if (value === '1080p' || value === '720p' || value === '1080x1920') return value;
  return 'original';
}

export function parseClipFpsCap(value: string): ClipFpsCap {
  if (value === '60' || value === '30') return value;
  return 'original';
}
