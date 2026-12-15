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
 * 3. クランプ後に 0.01 秒未満になるグループはクリップにならない (CLI は
 *    `round(..., 2)` してから 0 幅を判定するため、丸めたら潰れる幅は書かれない)。
 *
 * 丸めは Python の `round(..., 2)` と同じ **偶数丸め** (`round2`)。JS の
 * `toFixed(2)` は tie で切り上がるため、0.005 秒の端で GUI だけが「範囲外」と
 * 判定する差になる (codex review 2026-11-17 / 2026-12-15)。
 */

import type { Highlight, HighlightEvent } from '../types/metadata.generated';

/** CLI `clips` の `--pre` / `--post` 既定値。 */
export const DEFAULT_MARGIN_SECONDS = 10;

/** CLI `clips` の `--gap` 既定値。束ね幅は `max(gap, pre + post)`。 */
export const DEFAULT_GAP_SECONDS = 0;

/** クリップとして成立する最小幅 (秒)。CLI の `round(..., 2)` 後の 0 幅判定に合わせる。 */
export const MIN_WINDOW_SECONDS = 0.01;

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
 * 区間がクリップとして成立するか。
 *
 * - 自動区間 (束ね + pre/post): 幅 0.01 秒以上。CLI は `round(..., 2)` してから
 *   0 幅を判定するので、丸めたら潰れる幅は書かれない。
 * - ユーザー指定区間: CLI の判定 (`round(start,2) < round(end,2)`) に合わせて、
 *   幅が 0.01 秒未満でも丸めた両端が異なれば成立する
 *   (例: 100.004-100.011 は丸めで 100.00-100.01 になり書き出される)。
 *   丸めは half-up 近似 (厳密な half-even の差は 0.005 秒の端のみ)。
 */
function windowSurvives(start: number, end: number, explicit: boolean): boolean {
  if (end - start >= MIN_WINDOW_SECONDS) return true;
  if (!explicit) return false;
  return Math.round(end * 100) > Math.round(start * 100);
}

/**
 * CLI (`allaganeye/export/clips.py`) の `round(value, 2)` と同じ丸め。
 *
 * Python は厳密な二進値に対して十進 2 桁へ **偶数丸め** する。JS の
 * `toFixed(2)` は tie で切り上げになるため、`100.125` が 100.13 に化けて
 * CLI (100.12) とクリップの有無・並びが食い違う (Codex review 2026-12-15)。
 * IEEE 754 の仮数と指数を分解し、整数 (BigInt) で正確に偶数丸めする。
 */
export function round2(value: number): number {
  if (!Number.isFinite(value)) return value;
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value, false);
  const high = view.getUint32(0, false);
  const low = view.getUint32(4, false);
  const negative = high >>> 31 === 1;
  const exponentBits = (high >>> 20) & 0x7ff;
  // 0 / 非正規数 (|x| < 2^-1022) は 2 桁へ丸めると必ず 0 になるので、
  // 隠しビットを足した近似値でも結果は変わらない。分岐を増やさない。
  const mantissa =
    ((BigInt(high & 0xfffff) << 32n) | BigInt(low)) | (1n << 52n);
  const exponent = exponentBits - 1023 - 52;
  const scaled = mantissa * 100n;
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
  const magnitude = Number(`${rounded}e-2`);
  return negative ? -magnitude : magnitude;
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
  const validLow = Math.max(
    overlapStartC,
    aStartC + 1,
    Math.round(aCoreEnd * 100),
  );
  const validHigh = Math.min(
    overlapEndC,
    bEndC - 1,
    Math.round(bCoreStart * 100),
  );
  if (validLow <= validHigh) {
    return Math.min(Math.max(midC, validLow), validHigh) / 100;
  }
  for (const candidateC of [midC, midC + 1]) {
    if (aStartC < candidateC && candidateC < bEndC) {
      return candidateC / 100;
    }
  }
  return null;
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
    if (matchIndex === null || !spans.has(matchIndex)) return;
    if (!Number.isFinite(event.timestamp) || !Number.isFinite(event.end)) return;
    const item: Item = {
      position: index + 1,
      matchIndex,
      start: event.timestamp,
      end: Math.max(event.end, event.timestamp),
    };
    const override = overrideWindowFor(event);
    if (override !== null) {
      // ユーザー指定区間は束ねない (明示した範囲を隣と合成しない)。
      explicit.push({ ...item, start: override.start, end: override.end });
      return;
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
      const start = Math.max(0, span.start, group.start - pre);
      const end = Math.min(span.end, group.end + post);
      if (end - start >= MIN_WINDOW_SECONDS) {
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
    const start = Math.max(0, span.start, item.start);
    const end = Math.min(span.end, item.end);
    if (windowSurvives(start, end, true)) {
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
}

/**
 * `allaganeye clips --rank` が実際に書き出すクリップを、CLI と同じ規則で求める。
 *
 * 1. ハイライトごと・試合ごとに 1 クリップ。手動範囲 (`clip_start` /
 *    `clip_end`) のイベントが 1 件でもあれば、そのハイライトのクリップを手動範囲
 *    の和集合に置き換え、残りのイベントは含まれる扱い (M1 / 判断点 1 (a))。
 * 2. どのハイライトにも属さないイベントは個別クリップ (スコア 0)。
 * 3. 同じ試合で重なるクリップは、重なり部分の中点で分ける (判断点 3 (b))。
 * 4. クリップをスコア降順 (同点は試合・開始時刻順) に並べ、rank を 1 から振る。
 *
 * 試合区間の外・不正なイベントは CLI と同じく対象外にする。
 */
export function planRankedHighlightClips(
  events: readonly HighlightEvent[] | undefined,
  matches: readonly { index: number; start_time: number; end_time: number }[],
  highlights: readonly Highlight[] | undefined,
  pre: number,
  post: number,
): HighlightUnitClip[] {
  const spans = new Map<number, { start: number; end: number }>();
  for (const match of matches) {
    if (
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
  }
  if (events === undefined) return [];
  const records = new Map<number, Record>();
  events.forEach((event, index) => {
    const position = index + 1;
    if (typeof event.signal_id !== 'string' || event.signal_id.length === 0) return;
    if (!Number.isFinite(event.timestamp) || !Number.isFinite(event.end)) return;
    const matchIndex = event.match_index;
    if (
      matchIndex === null ||
      !Number.isInteger(matchIndex) ||
      !spans.has(matchIndex)
    ) {
      return;
    }
    let start = event.timestamp;
    let end = Math.max(event.end, start);
    let explicit = false;
    const override = overrideWindowFor(event);
    if (override !== null) {
      start = override.start;
      end = override.end;
      explicit = true;
    }
    records.set(position, { matchIndex, start, end, explicit });
  });

  interface Unit {
    matchIndex: number;
    start: number;
    end: number;
    positions: number[];
    explicit: boolean;
    coreStart: number;
    coreEnd: number;
  }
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
    };
  };

  const units: Unit[] = [];
  const covered = new Set<number>();
  for (const highlight of highlights ?? []) {
    const rawPositions: number[] = [];
    for (const position of highlight.event_positions) {
      if (Number.isInteger(position) && records.has(position)) {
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

  units.sort((a, b) =>
    a.matchIndex !== b.matchIndex
      ? a.matchIndex - b.matchIndex
      : a.start !== b.start
        ? a.start - b.start
        : a.end - b.end,
  );

  // 重なりを中点で分ける (判断点 3 (b))。入れ子の手動範囲でも順序が崩れない
  // よう右から左へ処理する (右のペアで縮んだ b.end を左のペアが使う)。
  let index = units.length - 2;
  while (index >= 0) {
    const a = units[index];
    const b = units[index + 1];
    if (a.matchIndex !== b.matchIndex || a.end <= b.start) {
      index -= 1;
      continue;
    }
    const boundary = splitOverlapBoundary(
      a.start,
      a.end,
      a.coreEnd,
      b.start,
      b.end,
      b.coreStart,
    );
    if (boundary === null) {
      // 0.01 秒の重なりが丸めで正幅の 2 本に分けられない。同じ映像を 2 回
      // 書かないよう a にまとめ、右隣との重なりを再確認する。
      // 範囲は a のまま (b は a に含まれる) なので explicit も a のまま。
      a.positions = [...new Set([...a.positions, ...b.positions])].sort(
        (x, y) => x - y,
      );
      a.coreStart = Math.min(a.coreStart, b.coreStart);
      a.coreEnd = Math.max(a.coreEnd, b.coreEnd);
      units.splice(index + 1, 1);
      if (index + 1 >= units.length) index -= 1;
      continue;
    }
    a.end = boundary;
    [a.coreStart, a.coreEnd] = clampCore(
      a.coreStart,
      a.coreEnd,
      a.start,
      a.end,
    );
    b.start = boundary;
    [b.coreStart, b.coreEnd] = clampCore(
      b.coreStart,
      b.coreEnd,
      b.start,
      b.end,
    );
    index -= 1;
  }

  const bestByPosition = new Map<number, number>();
  for (const highlight of highlights ?? []) {
    if (!Number.isFinite(highlight.score)) continue;
    for (const position of highlight.event_positions) {
      const previous = bestByPosition.get(position);
      if (previous === undefined || highlight.score > previous) {
        bestByPosition.set(position, highlight.score);
      }
    }
  }
  const scored = units.map((unit) => ({
    unit,
    score: unit.positions.reduce(
      (best, position) => Math.max(best, bestByPosition.get(position) ?? 0),
      0,
    ),
  }));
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
): ClipBaseline | null {
  const cleared = (events ?? []).map((event, index) => {
    if (index !== position - 1) return event;
    const next: Record<string, unknown> = { ...event };
    delete next.clip_start;
    delete next.clip_end;
    return next as HighlightEvent;
  });
  const plan = planRankedHighlightClips(cleared, matches, highlights, pre, post);
  const unit = plan.find((item) => item.positions.includes(position));
  if (unit === undefined) return null;
  return {
    start: unit.start,
    end: unit.end,
    bundled: unit.positions.length,
  };
}
