/**
 * 切り抜き範囲の算出 (#1131 / #1139)。
 *
 * 規則の正は CLI (`allaganeye/export/clips.py`) で、ここはその鏡:
 *
 * 1. `events[].clip_start` / `clip_end` が両方あれば **ユーザー指定の区間**。
 *    `--pre` / `--post` も近接束ねも適用せず、試合区間へクランプするだけ
 *    (#1139)。片方だけ / 逆転区間は無視する。
 * 2. それ以外は `timestamp` 昇順に並べ、`次の start - 現在の end <= max(gap, pre + post)`
 *    なら同じグループへ束ね、`[開始 - pre, 終端 + post]` を試合区間へクランプする。
 *    `pre + post` を含めるのは、前後マージンを付けた区間が重なるイベントを
 *    別クリップに分割しないため (#1229 review 1-1)。
 * 3. クランプ後に両端を `round(..., 2)` し、`end <= start` のグループは
 *    クリップにならない (CLI の `plan_clips` と同じ順序)。
 *
 * 丸めは Python の `round(..., 2)` と同じ **偶数丸め** (`round2`)。JS の
 * `toFixed(2)` / `Math.round` は tie で切り上がるため、0.005 秒の端で GUI だけが
 * 「範囲外」と判定する差になる (codex review 2026-11-17 / 2026-12-15 / N20)。
 */

import type { Highlight, HighlightEvent } from '../types/metadata.generated';

/** CLI `clips` の `--pre` / `--post` 既定値。 */
export const DEFAULT_MARGIN_SECONDS = 10;

/** CLI `clips` の `--gap` 既定値。束ね幅は `max(gap, pre + post)`。 */
export const DEFAULT_GAP_SECONDS = 0;



export interface ClipWindow {
  start: number;
  end: number;
}

function finite(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

/**
 * イベントに保存された**ユーザー指定の区間** (#1139)。無効なら null。
 *
 * 両方が有限値で `end > start` のときだけ有効 (CLI の受理条件と同じ)。
 */
export function overrideWindowFor(
  event: Pick<HighlightEvent, 'clip_start' | 'clip_end'>,
): ClipWindow | null {
  const start = event.clip_start;
  const end = event.clip_end;
  if (!finite(start) || !finite(end) || end <= start) return null;
  return { start, end };
}

/**
 * イベント 1 件の「自動」区間 (`pre` / `post` 付き、0 秒でクランプ)。
 *
 * 表示やプレビューの初期値に使う。実際に書かれる区間は `planClipWindows`。
 */
export function eventClipWindow(
  event: Pick<HighlightEvent, 'timestamp' | 'end'>,
  pre: number = DEFAULT_MARGIN_SECONDS,
  post: number = DEFAULT_MARGIN_SECONDS,
): ClipWindow {
  const start = Math.max(0, event.timestamp - pre);
  const end = Math.max(start, event.end + post);
  return { start, end };
}


/**
 * CLI (`allaganeye/export/clips.py`) の `round(value, 2)` と同じ丸め。
 *
 * Python は厳密な二進値に対して十進 2 桁へ **偶数丸め** する。JS の
 * `toFixed(2)` は tie で切り上げになるため、`100.125` が 100.13 に化けて
 * CLI (100.12) とクリップの有無・並びが食い違う (Codex review 2026-12-15)。
 * IEEE 754 の仮数と指数を分解し、整数 (BigInt) で正確に偶数丸めする。
 */
function roundToDigits(value: number, digits: number): number {
  if (!Number.isFinite(value)) return value;
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value, false);
  const high = view.getUint32(0, false);
  const low = view.getUint32(4, false);
  const negative = high >>> 31 === 1;
  const exponentBits = (high >>> 20) & 0x7ff;
  // 0 / 非正規数 (|x| < 2^-1022) は丸めると必ず 0 になるので、
  // 隠しビットを足した近似値でも結果は変わらない。分岐を増やさない。
  const mantissa =
    ((BigInt(high & 0xfffff) << 32n) | BigInt(low)) | (1n << 52n);
  const exponent = exponentBits - 1023 - 52;
  const scaled = mantissa * 10n ** BigInt(digits);
  let rounded: bigint;
  if (exponent > 0) {
    rounded = scaled << BigInt(exponent);
  } else if (exponent === 0) {
    rounded = scaled;
  } else {
    const denominator = 1n << BigInt(-exponent);
    const quotient = scaled / denominator;
    const remainder = scaled % denominator;
    const twice = remainder * 2n;
    if (twice > denominator) {
      rounded = quotient + 1n;
    } else if (twice < denominator) {
      rounded = quotient;
    } else {
      rounded = quotient % 2n === 0n ? quotient : quotient + 1n;
    }
  }
  const magnitude = Number(`${rounded}e-${digits}`);
  return negative ? -magnitude : magnitude;
}

export function round2(value: number): number {
  return roundToDigits(value, 2);
}

/** 区間の和集合の長さ (センチ秒の整数)。CLI と GUI で同じ判定にする。 */
export function unionCents(
  group: readonly { start: number; end: number }[],
): number {
  const cents = group
    .map((u) => [Math.round(u.start * 100), Math.round(u.end * 100)])
    .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  let total = 0;
  let current: [number, number] | null = null;
  for (const [a, b] of cents) {
    if (current === null || a > current[1]) {
      if (current !== null) total += current[1] - current[0];
      current = [a, b];
    } else if (b > current[1]) {
      current[1] = b;
    }
  }
  if (current !== null) total += current[1] - current[0];
  return total;
}

/** 守る区間 (core) の順。隣り合う組の判定に使う (ae-eval6 X1)。 */
export function compareProtectedUnits(
  a: { coreStart: number; coreEnd: number; start: number; end: number },
  b: { coreStart: number; coreEnd: number; start: number; end: number },
): number {
  return (
    a.coreStart - b.coreStart ||
    a.coreEnd - b.coreEnd ||
    a.start - b.start ||
    a.end - b.end
  );
}

function clampCore(
  coreStart: number,
  coreEnd: number,
  start: number,
  end: number,
): [number, number] {
  const cs = Math.min(Math.max(coreStart, start), end);
  const ce = Math.min(Math.max(coreEnd, cs), end);
  return [cs, ce];
}

/**
 * 重なり [bStart, min(aEnd, bEnd)] を分ける境界 (2 桁の秒)。
 *
 * 区間は 2 桁に丸め済みなので整数のセンチ秒で中点を求め、CLI
 * (`allaganeye/export/clips.py` の `_overlap_boundary`) と同じ境界にする。
 * 前後のマージンで重なった場合は、それぞれのクリップが元のイベント区間
 * (コア) を失わない範囲に境界を収める (Codex review 2026-12-15)。コア区間が
 * 重なって制約を満たせないときは正幅のクリップを優先し、重なりの中点に近い
 * センチ秒を使う。丸めで中点が端点に潰れた場合は隣のセンチ秒を試し、正幅の
 * 2 本に分けられないときは null を返す (同じ端で 0.01 秒の重なりのとき)。
 */
function splitOverlapBoundary(
  aStart: number,
  aEnd: number,
  aCoreStart: number,
  aCoreEnd: number,
  bStart: number,
  bEnd: number,
  bCoreStart: number,
): number | null {
  const aStartC = Math.round(aStart * 100);
  const bEndC = Math.round(bEnd * 100);
  const overlapStartC = Math.round(bStart * 100);
  const overlapEndC = Math.round(Math.min(aEnd, bEnd) * 100);
  // overlap は 0.01 秒以上あるので midC / midC + 1 は重なりの中に収まる。
  const midC = Math.floor((overlapStartC + overlapEndC) / 2);
  let coreEndC = Math.round(aCoreEnd * 100);
  // ADV-04: 左クリップの守る区間が 0 幅なら境界を 1 センチ秒後ろへずらす。
  if (Math.round(aCoreStart * 100) === coreEndC) coreEndC += 1;
  const validLow = Math.max(overlapStartC, aStartC + 1, coreEndC);
  const validHigh = Math.min(
    overlapEndC,
    bEndC - 1,
    Math.round(bCoreStart * 100),
  );
  if (validLow > validHigh) return null;
  return Math.min(Math.max(midC, validLow), validHigh) / 100;
}

/** 他のクリップに丸ごと包含されるクリップの位置 (CLI `_contained_unit_indexes` の鏡)。 */
function containedUnitIndexes(
  group: readonly { start: number; end: number }[],
): Set<number> {
  const order = group
    .map((unit, index) => ({ unit, index }))
    .sort((a, b) => a.unit.start - b.unit.start || b.unit.end - a.unit.end);
  const contained = new Set<number>();
  let bestStart: number | null = null;
  let bestEnd = -Infinity;
  for (const { unit, index } of order) {
    if (
      bestStart !== null &&
      bestEnd >= unit.end &&
      (bestStart < unit.start || bestEnd > unit.end)
    ) {
      contained.add(index);
    }
    if (bestStart === null || unit.end > bestEnd) {
      bestStart = unit.start;
      bestEnd = unit.end;
    }
  }
  return contained;
}

/** 実際に書き出される区間を `metadata.events` の 1 始まり位置で引く map を作る。 */
export function planClipWindows(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  pre: number,
  post: number,
  gap: number = DEFAULT_GAP_SECONDS,
): Map<number, ClipWindow> {
  return planClipWindowsDetailed(events, matches, pre, post, gap).windows;
}

/** 区間と、その区間を共有しているイベント数。 */
export interface ClipPlan {
  windows: Map<number, ClipWindow>;
  /** `position` -> その区間を共有するイベント数 (ユーザー指定区間は常に 1)。 */
  bundled: Map<number, number>;
  /**
   * `position` -> 同じクリップになるグループの識別子 (自動束ねは先頭位置、
   * ユーザー指定区間は常に自分自身)。同じ区間でも明示区間同士は別クリップに
   * なるため、区間の一致ではなくこのキーで共有を判定する。
   */
  groups: Map<number, number>;
}

/**
 * 実際に書き出される区間 + 束ね件数 (#1156)。
 *
 * 「自動範囲」の表示と、手動保存で束ねから外れる副作用の告知に使う。
 */
export function planClipWindowsDetailed(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  pre: number,
  post: number,
  gap: number = DEFAULT_GAP_SECONDS,
): ClipPlan {
  const spans = new Map<number, { start: number; end: number }>();
  for (const match of matches) {
    if (
      Number.isInteger(match.index) &&
      Number.isFinite(match.start_time) &&
      Number.isFinite(match.end_time) &&
      match.end_time > match.start_time
    ) {
      spans.set(match.index, { start: match.start_time, end: match.end_time });
    }
  }

  interface Item {
    position: number;
    matchIndex: number;
    start: number;
    end: number;
  }
  const items: Item[] = [];
  const explicit: Item[] = [];
  (events ?? []).forEach((event, index) => {
    const matchIndex = event.match_index;
    if (
      typeof event.signal_id !== 'string' ||
      event.signal_id.length === 0 ||
      matchIndex === null ||
      !Number.isInteger(matchIndex) ||
      !spans.has(matchIndex)
    ) {
      return;
    }
    const timestamp = event.timestamp;
    if (!finite(timestamp)) return;
    const rawEnd: unknown = event.end;
    const endValue =
      rawEnd === undefined || rawEnd === null ? timestamp : rawEnd;
    if (!finite(endValue)) return;
    const item: Item = {
      position: index + 1,
      matchIndex,
      start: timestamp,
      end: Math.max(endValue, timestamp),
    };
    const override = overrideWindowFor(event);
    if (override !== null) {
      // ユーザー指定区間は束ねない (明示した範囲を隣と合成しない)。
      // 試合区間と交わらない手動範囲は無効として自動範囲に戻す
      // (ae-eval5 clip-plan-04 / gui-flows-06、N17)。
      const span = spans.get(matchIndex)!;
      if (
        Math.max(0, span.start, override.start) <
        Math.min(span.end, override.end)
      ) {
        explicit.push({ ...item, start: override.start, end: override.end });
        return;
      }
    }
    items.push(item);
  });
  items.sort((a, b) =>
    a.matchIndex !== b.matchIndex
      ? a.matchIndex - b.matchIndex
      : a.start !== b.start
        ? a.start - b.start
        : a.end - b.end,
  );

  const windows = new Map<number, ClipWindow>();
  const bundled = new Map<number, number>();
  const groups = new Map<number, number>();
  // CLI と同じく、前後マージン込みの区間が重なるイベントは束ねる (#1229 review 1-1)。
  const mergeThreshold = Math.max(gap, pre + post);

  let group: Item & { positions: number[] } | null = null;
  const flush = () => {
    if (group === null) return;
    for (const position of group.positions) {
      const span = spans.get(group.matchIndex)!;
      const start = round2(Math.max(0, span.start, group.start - pre));
      const end = round2(Math.min(span.end, group.end + post));
      if (end > start) {
        windows.set(position, { start, end });
        bundled.set(position, group.positions.length);
        groups.set(position, group.positions[0]);
      }
    }
    group = null;
  };
  for (const item of items) {
    if (
      group !== null &&
      group.matchIndex === item.matchIndex &&
      item.start - group.end <= mergeThreshold
    ) {
      group.end = Math.max(group.end, item.end);
      group.positions.push(item.position);
      continue;
    }
    flush();
    group = { ...item, positions: [item.position] };
  }
  flush();

  for (const item of explicit) {
    const span = spans.get(item.matchIndex)!;
    const start = round2(Math.max(0, span.start, item.start));
    const end = round2(Math.min(span.end, item.end));
    if (end > start) {
      windows.set(item.position, { start, end });
      bundled.set(item.position, 1);
      groups.set(item.position, item.position);
    }
  }
  return { windows, bundled, groups };
}

/** 「自動範囲」= 手動上書きを消したときに `planClipWindows` が返す区間 (#1156)。 */
export interface ClipBaseline extends ClipWindow {
  /** この区間を共有するイベント数 (1 は束ねなし)。 */
  bundled: number;
}

/**
 * イベント 1 件の「自動範囲」を引く (#1156)。
 *
 * 対象イベントの `clip_start` / `clip_end` を消したクローンで計画を引き直すので、
 * **近接イベントの束ね (`gap`) と試合区間へのクランプを含む実効値**になる。
 * イベント単体の `timestamp ± pre/post` ではない点が重要 (束ねを無視すると
 * 表示と実際のクリップが食い違う)。
 *
 * クランプで 0 幅になる (クリップにならない) 場合は null。
 */
export function planClipBaseline(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  pre: number,
  post: number,
  gap: number,
  position: number,
): ClipBaseline | null {
  const cleared = (events ?? []).map((event, index) => {
    if (index !== position - 1) return event;
    const next: Record<string, unknown> = { ...event };
    delete next.clip_start;
    delete next.clip_end;
    return next as HighlightEvent;
  });
  const plan = planClipWindowsDetailed(cleared, matches, pre, post, gap);
  const window = plan.windows.get(position);
  if (window === undefined) return null;
  return {
    start: window.start,
    end: window.end,
    bundled: plan.bundled.get(position) ?? 1,
  };
}

/**
 * `--rank` の 1 クリップ分 (ハイライト単位の計画 + rank_clips の順位)。
 * CLI (`plan_highlight_clips` + `rank_clips`) の鏡 (#1229 ae-eval3 M2/M3)。
 */
export interface HighlightUnitClip extends ClipWindow {
  matchIndex: number;
  /** このクリップに含まれる `events[]` の 1 始まり位置 (昇順)。 */
  positions: number[];
  explicit: boolean;
  score: number;
  /** スコア降順の 1 始まり順位 = `--rank` のファイル番号。 */
  rank: number;
  /** 同じハイライトのうち手動範囲の外にあって書かれないイベント (ae-eval4 N5)。 */
  excludedEvents: { position: number; timestamp: number }[];
}

const DEFAULT_SCORE_WINDOW_SECONDS = 10;

interface ScoringEvent {
  kind: 'ko' | 'assist';
  start: number;
  end: number;
  position: number;
  signalId: string;
  matchIndex: number | null;
}

export function roundScore3(value: number): number {
  return roundToDigits(value, 3);
}

/**
 * CLI `highlights_from_events` の鏡 (全ハイライトが sanitize で落ちたときの
 * 再計算フォールバック、ae-eval4 Codex P2)。
 *
 * `allaganeye/highlights/scoring.py` の既定重み・窓・並びをそのまま写す。
 */
export function recomputeHighlightsFromEvents(
  events: readonly HighlightEvent[],
): Highlight[] {
  const scoring: ScoringEvent[] = [];
  events.forEach((event, index) => {
    const kind =
      event.signal_id === 'ko_indicator'
        ? 'ko'
        : event.signal_id === 'assist_indicator'
          ? 'assist'
          : null;
    if (kind === null) return;
    const start = event.timestamp;
    const rawEnd = event.end;
    if (!Number.isFinite(start) || !Number.isFinite(rawEnd)) return;
    const rawMatch = event.match_index as unknown;
    const matchIndex =
      typeof rawMatch === 'number' && Number.isInteger(rawMatch) ? rawMatch : null;
    scoring.push({
      kind,
      start,
      end: Math.max(rawEnd, start),
      position: index + 1,
      signalId: event.signal_id,
      matchIndex,
    });
  });
  const kindRank = (kind: 'ko' | 'assist'): number => (kind === 'ko' ? 1 : 0);
  scoring.sort((a, b) => {
    if (a.start !== b.start) return a.start - b.start;
    if (a.end !== b.end) return a.end - b.end;
    return kindRank(a.kind) - kindRank(b.kind);
  });
  const partitions = new Map<number | null, ScoringEvent[]>();
  for (const event of scoring) {
    const bucket = partitions.get(event.matchIndex);
    if (bucket) bucket.push(event);
    else partitions.set(event.matchIndex, [event]);
  }
  const groups: ScoringEvent[][] = [];
  for (const partition of partitions.values()) {
    let current: ScoringEvent[] = [];
    for (const event of partition) {
      if (current.length > 0) {
        const last = current[current.length - 1]!;
        if (event.start - last.start <= DEFAULT_SCORE_WINDOW_SECONDS) {
          current.push(event);
          continue;
        }
        groups.push(current);
      }
      current = [event];
    }
    groups.push(current);
  }
  const matchKey = (value: number | null): number => (value === null ? -1 : value);
  // 最終順はスコア降順 (同点は start 昇順、さらに同点は match_index 順)。
  // 同じ start のグループの相対順だけ match_index で決める。
  groups.sort(
    (a, b) => matchKey(a[0]!.matchIndex) - matchKey(b[0]!.matchIndex),
  );
  const scored = groups.map((group) => {
    const koCount = group.filter((e) => e.kind === 'ko').length;
    const assistCount = group.length - koCount;
    const scale = 1.5;
    const weighted = (1 / scale) * koCount + (0.35 / scale) * assistCount;
    const saturation = 1.5 / scale;
    const lengthTerm = weighted / (weighted + saturation);
    const span = group[group.length - 1]!.start - group[0]!.start;
    const denominator = Math.max(span + DEFAULT_SCORE_WINDOW_SECONDS, 1e-6);
    const densityTerm = Math.min(1, group.length / denominator / 0.25);
    const value = 0.7 * lengthTerm + (1.0 - 0.7) * densityTerm;
    const score = roundScore3(Math.min(1, Math.max(0, value)));
    const matchIndex = group[0]!.matchIndex;
    const signalIds: string[] = [];
    for (const e of group) {
      if (!signalIds.includes(e.signalId)) signalIds.push(e.signalId);
    }
    return {
      group,
      start: group[0]!.start,
      end: Math.max(...group.map((e) => e.end)),
      score,
      matchIndex,
      signalIds,
    };
  });
  scored.sort((a, b) =>
    b.score !== a.score ? b.score - a.score : a.start - b.start,
  );
  return scored.map((entry, index) => ({
    index: index + 1,
    match_index: entry.matchIndex,
    start: entry.start,
    end: entry.end,
    score: entry.score,
    event_positions: entry.group.map((e) => e.position) as [number, ...number[]],
    signal_ids: entry.signalIds,
  }));
}

/** CLI `sanitize_highlights` (+ 全件不正時の再計算フォールバック) の鏡。
 * 表示・上位 N の上限・スコア順・書き出しが同じハイライト列を使う
 * (ae-eval4 N22 / ae-eval5 differential-03 / differential-05)。
 */
export function sanitizeHighlightsForPlan(
  events: readonly HighlightEvent[],
  highlights: readonly Highlight[],
): Highlight[] {
  const eventCount = events.length;
  const isValidHighlight = (highlight: Highlight): boolean =>
    highlight !== null &&
    Number.isInteger(highlight.index) &&
    highlight.index >= 1 &&
    (highlight.match_index === null ||
      highlight.match_index === undefined ||
      (Number.isInteger(highlight.match_index) &&
        highlight.match_index >= 1)) &&
    Number.isFinite(highlight.start) &&
    highlight.start >= 0 &&
    Number.isFinite(highlight.end) &&
    highlight.end >= highlight.start &&
    Number.isFinite(highlight.score) &&
    highlight.score >= 0 &&
    highlight.score <= 1 &&
    Array.isArray(highlight.event_positions) &&
    highlight.event_positions.length > 0 &&
    highlight.event_positions.every(
      (p) => Number.isInteger(p) && p >= 1 && p <= eventCount,
    ) &&
    new Set(highlight.event_positions).size ===
      highlight.event_positions.length &&
    Array.isArray(highlight.signal_ids) &&
    highlight.signal_ids.every(
      (s) => typeof s === 'string' && s.length > 0,
    );
  const valid = highlights
    .filter(isValidHighlight)
    .map((highlight) => ({
      ...highlight,
      match_index: highlight.match_index ?? null,
      start: round2(highlight.start),
      end: round2(highlight.end),
    }));
  if (valid.length > 0) return valid;
  return recomputeHighlightsFromEvents(events);
}

/**
 * `allaganeye clips --rank` が実際に書き出すクリップを、CLI と同じ規則で求める。
 *
 * 1. ハイライトごと・試合ごとに 1 クリップ。手動範囲 (`clip_start` /
 *    `clip_end`) のイベントが 1 件でもあれば、そのハイライトのクリップを手動範囲
 *    の**包絡** (最初の開始から最後の終了) に置き換える。包絡の外にある同じ
 *    ハイライトのイベントは書かず `excludedEvents` で返す (ae-eval4 N1/N5)。
 * 2. どのハイライトにも属さないイベントは個別クリップ (スコア 0)。
 * 3. `top` があれば分割前に上位 N 本を選び、選んだ N 本の中だけで重なりを分ける
 *    (ae-eval4 N4)。
 * 4. 重なりの分割 (ae-eval6 X1): 同じ試合のクリップを守る区間 (core) の順に
 *    並べ、その順で隣り合う組だけを対象に、双方の守る区間を保てる境界かつ
 *    分割前後で和集合が変わらない (映像が失われない) ときだけ中点で分ける。
 *    他のクリップに丸ごと包含されるクリップは隣接判定から外し、その両隣を
 *    調べる (ae-eval7 clip-plan7-01)。和集合が減る厳密な包含・守る区間の
 *    重なりは分けずに重なったまま残す。0 幅の守る区間が左にある組は境界を
 *    1 センチ秒ずらすか分けない (ADV-04)。
 * 5. クリップをスコア降順 (同点は試合・開始時刻順) に並べ、rank を 1 から振る。
 *
 * 試合区間の外・不正なイベントは CLI と同じく対象外にする。
 */
export function planRankedHighlightClips(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  highlights: readonly Highlight[] | undefined,
  pre: number,
  post: number,
  top: number | null = null,
): HighlightUnitClip[] {
  const spans = new Map<number, { start: number; end: number }>();
  for (const match of matches) {
    if (
      Number.isInteger(match.index) &&
      Number.isFinite(match.start_time) &&
      Number.isFinite(match.end_time) &&
      match.end_time > match.start_time
    ) {
      spans.set(match.index, { start: match.start_time, end: match.end_time });
    }
  }

  interface Record {
    matchIndex: number;
    start: number;
    end: number;
    explicit: boolean;
    /** 元のイベント区間 (手動範囲の外にあるかの判定に使う、ae-eval5 M2/N5)。 */
    eventStart: number;
    eventEnd: number;
  }
  if (events === undefined) return [];
  // ae-eval4 N22 / differential-03: CLI `sanitize_highlights` の鏡。
  // 壊れた highlight (範囲外・重複 position、end<start、不正な score 等) は
  // 丸ごと落とし、表示・番号・書き出しを CLI と一致させる。
  const validHighlights =
    highlights === undefined
      ? []
      : sanitizeHighlightsForPlan(events, highlights);
  const records = new Map<number, Record>();
  events.forEach((event, index) => {
    const position = index + 1;
    if (typeof event.signal_id !== 'string' || event.signal_id.length === 0) return;
    const timestamp = event.timestamp;
    if (!finite(timestamp)) return;
    const rawEnd: unknown = event.end;
    const endValue =
      rawEnd === undefined || rawEnd === null ? timestamp : rawEnd;
    if (!finite(endValue)) return;
    const matchIndex = event.match_index;
    if (
      matchIndex === null ||
      !Number.isInteger(matchIndex) ||
      !spans.has(matchIndex)
    ) {
      return;
    }
    let start = timestamp;
    let end = Math.max(endValue, start);
    const eventStart = timestamp;
    const eventEnd = end;
    let explicit = false;
    const override = overrideWindowFor(event);
    if (override !== null) {
      // ae-eval4 N17: 手動範囲が試合区間と交わらないなら無効 (自動範囲に戻す)。
      const span = spans.get(matchIndex)!;
      if (
        Math.max(0, span.start, override.start) <
        Math.min(span.end, override.end)
      ) {
        start = override.start;
        end = override.end;
        explicit = true;
      }
    }
    records.set(position, {
      matchIndex,
      start,
      end,
      explicit,
      eventStart,
      eventEnd,
    });
  });

  interface Unit {
    matchIndex: number;
    start: number;
    end: number;
    positions: number[];
    explicit: boolean;
    coreStart: number;
    coreEnd: number;
    excludedEvents: { position: number; timestamp: number }[];
  }
  const compareUnits = (a: Unit, b: Unit): number =>
    a.matchIndex !== b.matchIndex
      ? a.matchIndex - b.matchIndex
      : a.start !== b.start
        ? a.start - b.start
        : a.end - b.end;
  const makeUnit = (
    matchIndex: number,
    startS: number,
    endS: number,
    positions: number[],
    explicit: boolean,
  ): Unit | null => {
    const span = spans.get(matchIndex)!;
    const coreStart = round2(Math.max(0, span.start, startS));
    const coreEnd = round2(Math.min(span.end, endS));
    const start = round2(
      explicit
        ? Math.max(0, span.start, startS)
        : Math.max(0, span.start, startS - pre),
    );
    const end = round2(
      explicit ? Math.min(span.end, endS) : Math.min(span.end, endS + post),
    );
    if (end <= start) return null;
    const [clampedCoreStart, clampedCoreEnd] = clampCore(
      coreStart,
      coreEnd,
      start,
      end,
    );
    return {
      matchIndex,
      start,
      end,
      positions: [...positions].sort((a, b) => a - b),
      explicit,
      coreStart: clampedCoreStart,
      coreEnd: clampedCoreEnd,
      excludedEvents: [],
    };
  };

  const units: Unit[] = [];
  const covered = new Set<number>();
  for (const highlight of validHighlights) {
    // ae-eval4 N21 / differential-02: 同じイベントを複数のハイライトが持つ
    // 場合は先に処理したハイライトが取得し、重複行・重複ファイルを出さない。
    const rawPositions: number[] = [];
    for (const position of highlight.event_positions) {
      if (
        Number.isInteger(position) &&
        records.has(position) &&
        !covered.has(position)
      ) {
        rawPositions.push(position);
      }
    }
    const byMatch = new Map<number, number[]>();
    for (const position of rawPositions) {
      const matchIndex = records.get(position)!.matchIndex;
      const bucket = byMatch.get(matchIndex);
      if (bucket) bucket.push(position);
      else byMatch.set(matchIndex, [position]);
    }
    for (const [matchIndex, positions] of byMatch) {
      const explicitPositions = positions.filter(
        (p) => records.get(p)!.explicit,
      );
      const basis = explicitPositions.length > 0 ? explicitPositions : positions;
      const startS = Math.min(...basis.map((p) => records.get(p)!.start));
      const endS = Math.max(...basis.map((p) => records.get(p)!.end));
      const unit = makeUnit(
        matchIndex,
        startS,
        endS,
        positions,
        explicitPositions.length > 0,
      );
      if (unit !== null) {
        if (explicitPositions.length > 0) {
          unit.excludedEvents = positions
            .filter((p) => {
              const record = records.get(p)!;
              return (
                record.eventStart < unit.start || record.eventEnd > unit.end
              );
            })
            .sort((a, b) => a - b)
            .map((position) => ({
              position,
              timestamp: records.get(position)!.eventStart,
            }));
        }
        units.push(unit);
        for (const position of positions) covered.add(position);
      }
    }
  }
  for (const [position, record] of records) {
    if (covered.has(position)) continue;
    const unit = makeUnit(
      record.matchIndex,
      record.start,
      record.end,
      [position],
      record.explicit,
    );
    if (unit !== null) units.push(unit);
  }

  units.sort(compareUnits);

  const bestByPosition = new Map<number, number>();
  for (const highlight of validHighlights) {
    for (const position of highlight.event_positions) {
      bestByPosition.set(
        position,
        Math.max(bestByPosition.get(position) ?? 0, highlight.score),
      );
    }
  }
  const scoreOf = (unit: Unit): number =>
    unit.positions.reduce(
      (best, position) => Math.max(best, bestByPosition.get(position) ?? 0),
      0,
    );

  if (top !== null) {
    // units は既に (match, start, end) 昇順。安定ソートなので、スコア同点は
    // その順 (CLI `rank_clips` の tie-break と同じ) が保たれる。
    const order = units
      .map((unit, index) => ({ unit, index, score: scoreOf(unit) }))
      .sort((a, b) => b.score - a.score)
      .slice(0, Math.max(0, top));
    const chosen = new Set(order.map((entry) => entry.index));
    const kept = units.filter((_, index) => chosen.has(index));
    units.length = 0;
    units.push(...kept);
  }

  // 重なりの分割 (ae-eval6 X1): 守る区間の順で隣り合う組だけを対象に、
  // 双方の守る区間を保てる境界があり、分割前後で和集合が変わらず、両方の
  // クリップが正幅のときだけ中点で分ける。和集合が減る組は重なったまま残す。
  const byMatch = new Map<number, Unit[]>();
  for (const unit of units) {
    const group = byMatch.get(unit.matchIndex);
    if (group) group.push(unit);
    else byMatch.set(unit.matchIndex, [unit]);
  }
  for (const group of byMatch.values()) {
    group.sort(compareProtectedUnits);
    const unitOrder = new Map<Unit, number>();
    group.forEach((unit, index) => unitOrder.set(unit, index));
    let changed = true;
    while (changed) {
      changed = false;
      const contained = containedUnitIndexes(group);
      const active = group.filter((_, index) => !contained.has(index));
      const adjacentPairs: [Unit, Unit][] = [];
      for (let index = 0; index < group.length - 1; index += 1) {
        adjacentPairs.push([group[index], group[index + 1]]);
      }
      const bridgePairs: [Unit, Unit][] = [];
      for (let index = 0; index < active.length - 1; index += 1) {
        bridgePairs.push([active[index], active[index + 1]]);
      }
      const orderedPairs = [...adjacentPairs, ...bridgePairs];
      const seenPairs = new Set<string>();
      for (const [a, b] of orderedPairs) {
        const key = `${unitOrder.get(a)}:${unitOrder.get(b)}`;
        if (seenPairs.has(key)) continue;
        seenPairs.add(key);
        if (a.end <= b.start) continue;
        const boundary = splitOverlapBoundary(
          a.start,
          a.end,
          a.coreStart,
          a.coreEnd,
          b.start,
          b.end,
          b.coreStart,
        );
        if (boundary === null || (a.end === boundary && b.start === boundary)) {
          continue;
        }
        const before = unionCents(group);
        const oldAEnd = a.end;
        const oldBStart = b.start;
        a.end = boundary;
        b.start = boundary;
        if (
          !(a.end > a.start && b.end > b.start) ||
          unionCents(group) !== before
        ) {
          a.end = oldAEnd;
          b.start = oldBStart;
          continue;
        }
        changed = true;
      }
    }
  }
  // CLI は分割後に (match, start, end) で並べ直してからスコア順に並べる。
  units.sort(compareUnits);
  const scored = units.map((unit) => ({ unit, score: scoreOf(unit) }));
  // units は既に (match, start, end) 昇順。安定ソートなのでスコア同点は
  // その順 (CLI `rank_clips` の tie-break と同じ) が保たれる。
  scored.sort((a, b) => b.score - a.score);
  return scored.map((entry, index) => ({
    matchIndex: entry.unit.matchIndex,
    start: entry.unit.start,
    end: entry.unit.end,
    positions: entry.unit.positions,
    explicit: entry.unit.explicit,
    score: entry.score,
    rank: index + 1,
    excludedEvents: entry.unit.excludedEvents,
  }));
}

/**
 * `--rank` 表示での「自動範囲」= そのイベントの手動上書きを消したときの
 * ハイライト単位クリップ (#1229 ae-eval3 M2)。クリップにならなければ null。
 */
export function planHighlightClipBaseline(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  highlights: readonly Highlight[] | undefined,
  pre: number,
  post: number,
  position: number,
  options: {
    /** 手動範囲を外して自動範囲を求める位置 (省略時は position のみ)。
     * 上位 N 表示ではハイライト全体の位置を渡す (ae-eval4 N6)。 */
    clearPositions?: readonly number[];
    /** 上位 N 表示のときは同じ top で計画する。 */
    top?: number | null;
  } = {},
): ClipBaseline | null {
  const clearSet = new Set(options.clearPositions ?? [position]);
  const cleared = (events ?? []).map((event, index) => {
    if (!clearSet.has(index + 1)) return event;
    const next: Record<string, unknown> = { ...event };
    delete next.clip_start;
    delete next.clip_end;
    return next as HighlightEvent;
  });
  const plan = planRankedHighlightClips(
    cleared,
    matches,
    highlights,
    pre,
    post,
    options.top ?? null,
  );
  const unit = plan.find((item) => item.positions.includes(position));
  if (unit === undefined) return null;
  return {
    start: unit.start,
    end: unit.end,
    bundled: unit.positions.length,
  };
}
