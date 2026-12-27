/**
 * クリップ範囲の計画 (#1156)。
 *
 * `planClipWindows` は CLI (`allaganeye/export/clips.py`) の鏡で、束ねと試合区間
 * クランプを含む。`planClipBaseline` はその「手動上書きを消したときの区間」で、
 * クリップ範囲エディタの [自動範囲に戻す] と差分表示の基準になる。
 */
import { describe, expect, it } from 'vitest';

import {
  compareProtectedUnits,
  containedUnitIndexes,
  eventClipWindow,
  overrideWindowFor,
  planClipBaseline,
  planClipWindows,
  planClipWindowsDetailed,
  planHighlightClipBaseline,
  planRankedHighlightClips,
  recomputeHighlightsFromEvents,
  round2,
  roundScore3,
  sanitizeHighlightsForPlan,
  unionCents,
} from './clipWindow';
import type { Highlight, HighlightEvent } from '../types/metadata.generated';
import normalParityFixture from '../../../tests/fixtures/clip_normal_plan_parity.json';
import parityFixture from '../../../tests/fixtures/clip_plan_parity.json';
import roundingFixture from '../../../tests/fixtures/clip_rounding_parity.json';

const MATCHES = [{ index: 1, start_time: 100, end_time: 400 }];

function event(
  timestamp: number,
  end: number,
  extra: Partial<HighlightEvent> = {},
): HighlightEvent {
  return {
    signal_id: 'ko_indicator',
    timestamp,
    end,
    score: 0.9,
    evidence: { samples: 15 },
    match_index: 1,
    ...extra,
  };
}

function highlight(
  index: number,
  score: number,
  positions: number[],
): Highlight {
  return {
    index,
    match_index: 1,
    start: 0,
    end: 0,
    score,
    event_positions: positions as [number, ...number[]],
    signal_ids: [],
  };
}

describe('containedUnitIndexes (CLI contained clip filter parity)', () => {
  const unit = (start: number, end: number) => ({ start, end });

  it('finds strictly contained clips regardless of input order', () => {
    const group = [unit(10, 20), unit(0, 100), unit(30, 40)];
    expect([...containedUnitIndexes(group)].sort()).toEqual([0, 2]);
  });

  it('treats equal-start and equal-end containment as contained, identical spans as not', () => {
    expect([...containedUnitIndexes([unit(5, 10), unit(5, 20)])]).toEqual([0]);
    expect([...containedUnitIndexes([unit(0, 10), unit(5, 10)])]).toEqual([1]);
    expect([...containedUnitIndexes([unit(0, 10), unit(0, 10)])]).toEqual([]);
  });

  it('keeps the widest end seen when shorter clips follow', () => {
    const group = [unit(0, 100), unit(10, 20), unit(30, 40)];
    expect([...containedUnitIndexes(group)].sort()).toEqual([1, 2]);
    const extending = [unit(0, 10), unit(5, 20), unit(12, 18)];
    expect([...containedUnitIndexes(extending)]).toEqual([2]);
  });

  it('keeps using the widest earlier interval for duplicate inner spans', () => {
    const group = [unit(0, 10), unit(5, 10), unit(5, 10)];
    expect([...containedUnitIndexes(group)].sort()).toEqual([1, 2]);
  });
});

describe('roundScore3 (Python round(..., 3) parity)', () => {
  it('rounds to 3 decimals with ties to even', () => {
    expect(roundScore3(0.1234)).toBe(0.123);
    expect(roundScore3(0.1236)).toBe(0.124);
    expect(roundScore3(0.1225)).toBe(0.122);
    expect(roundScore3(0.1245)).toBe(0.124);
    expect(roundScore3(0.1235)).toBe(0.123);
  });
});

describe('recomputeHighlightsFromEvents (CLI fallback mirror)', () => {
  it('matches Python scoring order, weights and signal ids', () => {
    const events: HighlightEvent[] = [
      event(10, 12, { signal_id: 'assist_indicator' }),
      event(10, 11),
      event(10, 11, { signal_id: 'assist_indicator' }),
      event(10, 11, { match_index: 2 }),
      event(15, 16, { match_index: null }),
      event(10, 11, { signal_id: 'assist_indicator' }),
      event(10, 11, { signal_id: 'unknown_signal' }),
      event(25, 20),
    ];
    const highlights = recomputeHighlightsFromEvents(events);
    expect(
      highlights.map((h) => [
        h.index,
        h.match_index,
        h.start,
        h.end,
        h.score,
        h.event_positions,
        h.signal_ids,
      ]),
    ).toEqual([
      [
        1,
        1,
        10,
        12,
        0.704,
        [3, 6, 2, 1],
        ['assist_indicator', 'ko_indicator'],
      ],
      [2, 2, 10, 11, 0.4, [4], ['ko_indicator']],
      [3, null, 15, 16, 0.4, [5], ['ko_indicator']],
      [4, 1, 25, 25, 0.4, [8], ['ko_indicator']],
    ]);
  });

  it('sorts equal-start groups by null match first, then match index', () => {
    const events: HighlightEvent[] = [
      event(100, 101, { match_index: 2 }),
      event(100, 101, { match_index: 1 }),
      event(100, 101, { match_index: null }),
    ];
    expect(
      recomputeHighlightsFromEvents(events).map((h) => h.match_index),
    ).toEqual([null, 1, 2]);
  });

  it('orders higher-scoring later streaks first', () => {
    const events: HighlightEvent[] = [
      event(100, 101),
      event(200, 201),
      event(205, 206),
    ];
    const highlights = recomputeHighlightsFromEvents(events);
    expect(highlights.map((h) => h.event_positions)).toEqual([[2, 3], [1]]);
  });

  it('orders same-streak events by start, end and kind', () => {
    const byStart: HighlightEvent[] = [event(20, 21), event(10, 21)];
    expect(
      recomputeHighlightsFromEvents(byStart)[0]!.event_positions,
    ).toEqual([2, 1]);
    const byEnd: HighlightEvent[] = [event(10, 30), event(10, 20)];
    expect(recomputeHighlightsFromEvents(byEnd)[0]!.event_positions).toEqual([
      2, 1,
    ]);
    const byKind: HighlightEvent[] = [
      event(10, 11),
      event(10, 11, { signal_id: 'assist_indicator' }),
    ];
    expect(recomputeHighlightsFromEvents(byKind)[0]!.event_positions).toEqual([
      2, 1,
    ]);
  });

  it('skips non-finite events and non-integer match indexes', () => {
    const badTimestamp: HighlightEvent = {
      ...event(10, 11),
      timestamp: Number.NaN,
    };
    const badEnd: HighlightEvent = {
      ...event(10, 11),
      end: Number.POSITIVE_INFINITY,
    };
    const nonIntegerMatch: HighlightEvent = {
      ...event(20, 21),
      match_index: 1.5 as unknown as number,
    };
    const highlights = recomputeHighlightsFromEvents([
      badTimestamp,
      badEnd,
      nonIntegerMatch,
    ]);
    expect(highlights).toHaveLength(1);
    expect(highlights[0]!.event_positions).toEqual([3]);
    expect(highlights[0]!.match_index).toBeNull();
  });
});

describe('round2 (Python round(..., 2) parity)', () => {
  it('rounds ties to even like Python', () => {
    expect(round2(100.125)).toBe(100.12);
    expect(round2(100.135)).toBe(100.14);
    expect(round2(100.145)).toBe(100.14);
    expect(round2(100.165)).toBe(100.17);
    expect(round2(2.675)).toBe(2.67);
    expect(round2(0.125)).toBe(0.12);
    expect(round2(0.375)).toBe(0.38);
    expect(round2(0.625)).toBe(0.62);
    expect(round2(0.875)).toBe(0.88);
    expect(round2(0.005)).toBe(0.01);
    expect(round2(0.015)).toBe(0.01);
    expect(round2(0.025)).toBe(0.03);
    expect(round2(-100.125)).toBe(-100.12);
    expect(round2(-2.675)).toBe(-2.67);
  });

  it('handles integers, subnormals, non-finite values and large magnitudes', () => {
    expect(round2(0)).toBe(0);
    expect(round2(100)).toBe(100);
    expect(round2(Number.MIN_VALUE)).toBe(0);
    expect(round2(-Number.MIN_VALUE)).toBe(-0);
    expect(round2(4503599627370496)).toBe(4503599627370496);
    expect(round2(9007199254740992)).toBe(9007199254740992);
    expect(round2(Number.POSITIVE_INFINITY)).toBe(Number.POSITIVE_INFINITY);
    expect(round2(Number.NEGATIVE_INFINITY)).toBe(Number.NEGATIVE_INFINITY);
    expect(Number.isNaN(round2(Number.NaN))).toBe(true);
    expect(Object.is(round2(-0), -0)).toBe(true);
  });
});

describe('clip plan invalid matches and explicit groups', () => {
  it('skips matches with non-finite or non-positive spans', () => {
    const matches = [
      { index: 1, start_time: Number.NEGATIVE_INFINITY, end_time: 400 },
      { index: 2, start_time: 100, end_time: Number.POSITIVE_INFINITY },
      { index: 3, start_time: Number.NaN, end_time: 400 },
      { index: 4, start_time: 400, end_time: 400 },
      { index: 5, start_time: 500, end_time: 400 },
      { index: 6, start_time: 100, end_time: 400 },
    ];
    const events = matches.map((match) =>
      event(200, 201, { match_index: match.index }),
    );
    const plan = planClipWindowsDetailed(events, matches, 10, 10, 5);
    expect([...plan.windows.keys()]).toEqual([6]);
    const ranked = planRankedHighlightClips(events, matches, undefined, 10, 10);
    expect(ranked.map((clip) => clip.positions)).toEqual([[6]]);
  });

  it('uses distinct groups for explicit clips with identical ranges', () => {
    const events = [
      event(300, 301, { clip_start: 290, clip_end: 310 }),
      event(320, 321, { clip_start: 290, clip_end: 310 }),
      event(200, 201),
      event(205, 206),
    ];
    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 0);
    expect(plan.groups.get(1)).toBe(1);
    expect(plan.groups.get(2)).toBe(2);
    expect(plan.groups.get(3)).toBe(3);
    expect(plan.groups.get(4)).toBe(3);
  });
});

describe('planClipWindowsDetailed (#1156)', () => {
  it('reports how many events share a bundled window', () => {
    const events = [event(200, 202), event(205, 207), event(300, 302)];

    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);

    // e1 (200-202) と e2 (205-207) は gap 5 秒以内なので 1 本に束ねる。
    expect(plan.windows.get(1)).toEqual({ start: 190, end: 217 });
    expect(plan.windows.get(2)).toEqual({ start: 190, end: 217 });
    expect(plan.bundled.get(1)).toBe(2);
    expect(plan.bundled.get(2)).toBe(2);

    expect(plan.windows.get(3)).toEqual({ start: 290, end: 312 });
    expect(plan.bundled.get(3)).toBe(1);
  });

  it('treats a user override as a standalone (unbundled) clip', () => {
    const events = [event(200, 202, { clip_start: 191, clip_end: 195 }), event(205, 207)];

    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);

    expect(plan.windows.get(1)).toEqual({ start: 191, end: 195 });
    expect(plan.bundled.get(1)).toBe(1);
    // 残った e2 は束ね相手がいないので自分の前後 10 秒になる。
    expect(plan.windows.get(2)).toEqual({ start: 195, end: 217 });
    expect(plan.bundled.get(2)).toBe(1);
  });

  it('starts a new window when the match index changes', () => {
    const matches = [
      { index: 1, start_time: 100, end_time: 400 },
      { index: 2, start_time: 390, end_time: 1000 },
    ];
    // 時刻は近いが試合が違う -> 束ねない (range だけでは防げないケース)。
    const events = [event(395, 396), event(398, 399, { match_index: 2 })];
    const plan = planClipWindowsDetailed(events, matches, 10, 10, 5);
    expect(plan.windows.get(1)).toEqual({ start: 385, end: 400 });
    expect(plan.windows.get(2)).toEqual({ start: 390, end: 409 });
    expect(plan.bundled.get(2)).toBe(1);
  });

  it('merges at exactly pre + post seconds (#1229 review 1-1)', () => {
    // gap 5 より pre+post (20) が大きい。差がちょうど 20 秒の境界は束ねる。
    const events = [event(200, 202), event(222, 224)];
    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);
    expect(plan.windows.get(1)).toEqual({ start: 190, end: 234 });
    expect(plan.bundled.get(2)).toBe(2);
  });

  it('falls back to automatic range for a manual range outside the match (ae-eval5 N17)', () => {
    const events = [
      event(200, 201, { clip_start: 1000, clip_end: 1100 }),
    ];
    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);
    expect(plan.windows.get(1)).toEqual({ start: 190, end: 211 });
    expect(plan.bundled.get(1)).toBe(1);
  });

  it('treats a manual range touching only the match end as outside (ae-eval5 N17)', () => {
    const events = [event(200, 201, { clip_start: 400, clip_end: 410 })];
    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);
    expect(plan.windows.get(1)).toEqual({ start: 190, end: 211 });
    expect(plan.bundled.get(1)).toBe(1);
  });

  it('exposes the same windows through planClipWindows', () => {
    const events = [event(200, 202), event(205, 207)];

    const windows = planClipWindows(events, MATCHES, 10, 10, 5);
    const plan = planClipWindowsDetailed(events, MATCHES, 10, 10, 5);

    expect(windows.size).toBe(plan.windows.size);
    expect(windows.get(1)).toEqual(plan.windows.get(1));
  });
});

describe('planClipWindowsDetailed CLI normal-plan parity (N20)', () => {
  for (const scenario of normalParityFixture.scenarios) {
    for (const testCase of scenario.cases) {
      it(`matches the CLI normal plan for ${scenario.name}/${testCase.name}`, () => {
        const plan = planClipWindowsDetailed(
          scenario.events as unknown as HighlightEvent[],
          scenario.matches as unknown as {
            index: number;
            start_time: number;
            end_time: number;
          }[],
          testCase.pre,
          testCase.post,
          testCase.gap,
        );
        const actual = [...plan.windows.keys()]
          .sort((a, b) => a - b)
          .map((position) => ({
            position,
            start: plan.windows.get(position)!.start,
            end: plan.windows.get(position)!.end,
            bundled: plan.bundled.get(position),
          }));
        expect(actual).toEqual(testCase.expected);
      });
    }
  }
});

describe('planRankedHighlightClips (CLI plan_highlight_clips + rank_clips の鏡)', () => {
  // 期待値は Python (`tests/test_clips.py` の同じフィクスチャのテスト) が
  // 本番経路 (load_highlights → plan_highlight_clips(top=...) → rank_clips) で
  // 検証する。層間一致の共有フィクスチャ。
  for (const scenario of parityFixture.scenarios) {
    const matches = scenario.matches;
    const events = scenario.events as unknown as HighlightEvent[];
    const highlights = scenario.highlights as unknown as Highlight[];
    for (const testCase of scenario.cases) {
      it(`matches the CLI plan for ${scenario.name}/${testCase.name}`, () => {
        const plan = planRankedHighlightClips(
          events,
          matches,
          highlights,
          testCase.pre,
          testCase.post,
          testCase.top ?? null,
        );
        expect(
          plan.map((clip) => ({
            match_index: clip.matchIndex,
            start: clip.start,
            end: clip.end,
            event_indexes: clip.positions,
            score: clip.score,
            rank: clip.rank,
            excluded_events: clip.excludedEvents,
          })),
        ).toEqual(
          testCase.expected.map((clip) => ({
            match_index: clip.match_index,
            start: clip.start,
            end: clip.end,
            event_indexes: clip.event_indexes,
            score: clip.score,
            rank: clip.rank,
            excluded_events: clip.excluded_events,
          })),
        );
      });
    }
  }

  it('skips invalid events and highlights with only invalid positions', () => {
    const events = [
      event(200, 201),
      { ...event(210, 211), signal_id: '' },
      { ...event(220, 221), timestamp: Number.NaN },
      { ...event(230, 231), end: Number.POSITIVE_INFINITY },
      { ...event(240, 241), match_index: 99 },
      { ...event(250, 251), match_index: null },
      { ...event(260, 261), signal_id: 123 as unknown as string },
    ];
    const highlights = [
      highlight(1, 0.9, [1, 2, 99]),
      highlight(2, 0.8, [2, 3, 99]),
    ];
    const plan = planRankedHighlightClips(events, MATCHES, highlights, 10, 10);
    expect(plan.map((clip) => clip.positions)).toEqual([[1]]);
  });

  it('keeps nested overlapping manual ranges unsplit (ae-eval4 N1)', () => {
    const events = [
      event(200, 201, { clip_start: 120, clip_end: 300 }),
      event(210, 211, { clip_start: 130, clip_end: 280 }),
      event(220, 221, { clip_start: 131, clip_end: 230 }),
    ];
    const highlights = [
      highlight(1, 0.9, [1]),
      highlight(2, 0.8, [2]),
      highlight(3, 0.7, [3]),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      highlights,
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [120, 300],
      [130, 280],
      [131, 230],
    ]);
    for (const clip of plan) expect(clip.start).toBeLessThan(clip.end);
  });

  it('preserves events when overlapping margins split (Codex review)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [event(100, 101), event(140, 141)];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      100,
      0,
    );
    expect(plan.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [0, 101, [1]],
      [101, 141, [2]],
    ]);
  });

  it('keeps the left clip non-zero when overlap start equals its start', () => {
    const matches = [{ index: 1, start_time: 100, end_time: 400 }];
    const events = [event(100, 100), event(100.02, 100.02)];
    const plan = planRankedHighlightClips(events, matches, undefined, 0.03, 0.01);
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [100, 100.01],
      [100.01, 100.03],
    ]);
  });

  it('keeps the right clip non-zero when the boundary would reach its end', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(140, 141, { clip_start: 90, clip_end: 105 }),
      event(105, 105),
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 10, 0);
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [90, 105],
      [95, 105],
    ]);
  });

  it('matches Python round(2) on rounding ties (Codex review)', () => {
    const matches = roundingFixture.matches;
    const events = roundingFixture.events as unknown as HighlightEvent[];
    for (const testCase of roundingFixture.cases) {
      const plan = planRankedHighlightClips(
        events,
        matches,
        undefined,
        testCase.pre,
        testCase.post,
      );
      expect(
        plan.map((clip) => ({
          match_index: clip.matchIndex,
          start: clip.start,
          end: clip.end,
          event_indexes: clip.positions,
          signal_ids: [events[clip.positions[0] - 1]?.signal_id],
          score: clip.score,
          rank: clip.rank,
        })),
      ).toEqual(testCase.expected);
    }
  });

  it('keeps identical centisecond manual ranges separate (ae-eval4 N1)', () => {
    const events = [
      event(200, 201, { clip_start: 100.001, clip_end: 100.009 }),
      event(210, 211, { clip_start: 100.002, clip_end: 100.008 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [1]), highlight(2, 0.8, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [100, 100.01, [1]],
      [100, 100.01, [2]],
    ]);
  });

  it('keeps overlapping centisecond manual ranges unsplit (ae-eval4 N1)', () => {
    const events = [
      event(200, 201, { clip_start: 100.99, clip_end: 101.01 }),
      event(210, 211, { clip_start: 101, clip_end: 101.02 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [1]), highlight(2, 0.8, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [100.99, 101.01],
      [101, 101.02],
    ]);
  });

  it('keeps a contained manual range unsplit (ae-eval4 N1)', () => {
    const events = [
      event(200, 201, { clip_start: 100, clip_end: 100.01 }),
      event(210, 211, { clip_start: 100, clip_end: 100.02 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [1]), highlight(2, 0.8, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [100, 100.01],
      [100, 100.02],
    ]);
  });

  it('keeps a containing clip whole and preserves pre-split union (ae-eval5 M3)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(100, 101),
      event(112, 113, { clip_start: 105, clip_end: 108 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [90, 111, [1]],
      [105, 108, [2]],
    ]);

    // 格子でも「分割前の和集合を失わない」「イベントの守る区間を失わない」を固定する。
    const gridMatches = [{ index: 1, start_time: 0, end_time: 600 }];
    const baseEvents: HighlightEvent[] = [
      event(100, 101),
      event(112, 113, { clip_start: 105, clip_end: 108 }),
      event(95, 110),
      event(120, 129, { clip_start: 116, clip_end: 118 }),
    ];
    const expectedUnion = (pre: number, post: number): number[][] => {
      const intervals = baseEvents
        .map((ev) => {
          if (ev.clip_start !== undefined && ev.clip_end !== undefined) {
            return [
              round2(Math.max(0, ev.clip_start)),
              round2(Math.min(600, ev.clip_end)),
            ];
          }
          return [
            round2(Math.max(0, ev.timestamp - pre)),
            round2(Math.min(600, ev.end + post)),
          ];
        })
        .filter(([start, end]) => end > start)
        .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
      const merged: number[][] = [];
      for (const [start, end] of intervals) {
        const last = merged[merged.length - 1];
        if (last && start <= last[1]) last[1] = Math.max(last[1], end);
        else merged.push([start, end]);
      }
      return merged;
    };
    for (const pre of [0, 3, 10, 30]) {
      for (const post of [0, 3, 10, 30]) {
        const allHighlights = baseEvents.map((_, i) =>
          highlight(i + 1, 0.5, [i + 1]),
        );
        const result = planRankedHighlightClips(
          baseEvents,
          gridMatches,
          allHighlights,
          pre,
          post,
        );
        const intervals = result
          .map((clip) => [clip.start, clip.end])
          .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
        const merged: number[][] = [];
        for (const [start, end] of intervals) {
          const last = merged[merged.length - 1];
          if (last && start <= last[1]) last[1] = Math.max(last[1], end);
          else merged.push([start, end]);
        }
        expect(merged).toEqual(expectedUnion(pre, post));
        for (const ev of baseEvents) {
          const protectedStart = ev.clip_start ?? ev.timestamp;
          const protectedEnd = ev.clip_end ?? ev.end;
          expect(
            result.some(
              (clip) =>
                clip.start <= protectedStart && protectedEnd <= clip.end,
            ),
          ).toBe(true);
        }
      }
    }
  });

  it('splits non-adjacent overlapping clips and re-sorts ties (ae-eval5)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(200, 201),
      event(250, 251, { clip_start: 195, clip_end: 198 }),
      event(215, 216.5),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.8, [2]), highlight(3, 0.7, [3])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [190, 208, [1]],
      [195, 198, [2]],
      [208, 226.5, [3]],
    ]);

    // differential-01: 分割後の start が入れ替わる同点は CLI と同じ順に並べる。
    const tieEvents = [
      event(10, 10),
      event(25, 25),
      event(18, 19, { clip_start: 18, clip_end: 19 }),
    ];
    const tiePlan = planRankedHighlightClips(
      tieEvents,
      matches,
      [highlight(1, 0.5, [1]), highlight(2, 0.5, [2]), highlight(3, 0.5, [3])],
      10,
      20,
      3,
    );
    expect(tiePlan.map((clip) => clip.positions)).toEqual([[1], [3], [2]]);
    // ae-eval6 X1: 守る区間の順で隣り合う組だけを和集合が変わらない範囲で分ける。
    expect(tiePlan.map((clip) => [clip.start, clip.end])).toEqual([
      [0, 18],
      [18, 19],
      [19, 45],
    ]);
  });

  it('reports an explicit event that lies outside its own manual range (ae-eval5 M2/N5)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 1200 }];
    const events = [
      event(842.7, 844.1, { clip_start: 832.7, clip_end: 838.1 }),
      event(834.7, 836.1),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1, 2])],
      10,
      10,
    );
    expect(plan).toHaveLength(1);
    expect([plan[0].start, plan[0].end]).toEqual([832.7, 838.1]);
    expect(plan[0].excludedEvents).toEqual([
      { position: 1, timestamp: 842.7 },
    ]);
  });

  it('keeps the whole envelope when a highlight has two manual ranges (ae-eval5 M2)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 1200 }];
    const events = [
      event(834.7, 836.1, { clip_start: 832.7, clip_end: 838.1 }),
      event(847.2, 848.3, { clip_start: 846, clip_end: 851 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1, 2])],
      10,
      10,
    );
    expect(plan).toHaveLength(1);
    expect([plan[0].start, plan[0].end]).toEqual([832.7, 851]);
    expect(plan[0].excludedEvents).toEqual([]);
  });

  it('accepts a missing match_index as null in the sanitizer mirror (CLI parity)', () => {
    const events = [event(200, 201)];
    const missing = {
      ...highlight(1, 0.5, [1]),
      match_index: undefined,
    } as unknown as Highlight;
    const kept = sanitizeHighlightsForPlan(events, [missing]);
    expect(kept).toHaveLength(1);
    expect(kept[0].match_index).toBeNull();
  });

  it('rejects empty event_positions in the sanitizer mirror (ae-eval5 N22 mutation)', () => {
    const events = [event(200, 201), event(210, 211)];
    const kept = sanitizeHighlightsForPlan(events, [
      highlight(1, 0.5, [1]),
      {
        ...highlight(2, 0.6, [2]),
        event_positions: [] as unknown as [number, ...number[]],
      },
    ]);
    expect(kept.map((entry) => entry.index)).toEqual([1]);
  });

  it('splits equal-start containment at the inner end without losing protected ranges (ae-eval5 M3 boundary)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(110, 111, { clip_start: 90, clip_end: 100 }),
      event(100, 101),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [90, 100],
      [100, 111],
    ]);
  });

  it('splits equal-end containment at the inner start without losing video (ae-eval6 X1)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(110, 111),
      event(160, 161, { clip_start: 150, clip_end: 200 }),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      10,
      89,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [100, 150],
      [150, 200],
    ]);
  });

  it('splits identical clip spans without losing video (ae-eval6 X1)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 30 }];
    const events = [event(5, 6), event(10, 11)];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      10,
      100,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [0, 10],
      [10, 30],
    ]);
  });

  it('repeats overlap splitting after a split makes a clip contained (mutation)', () => {
    // 1 パス目で A/B を分けた結果 B が C に包含され、2 パス目で A/C の橋渡し
    // 分割が必要になる。ループを 1 回で打ち切ると C.start が 212 のまま残り、
    // B [216, 280] と重なる。
    const matches = [{ index: 1, start_time: 0, end_time: 300 }];
    const events = [
      event(190, 200, { clip_start: 180, clip_end: 216 }),
      event(255, 260),
      event(257, 266),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.8, [2]), highlight(3, 0.7, [3])],
      45,
      20,
    );
    expect(plan.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [180, 216, [1]],
      [216, 280, [2]],
      [216, 286, [3]],
    ]);
  });

  it('splits around a contained short manual range (ae-eval7 clip-plan7-01)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(79.2, 86.5),
      event(108.1, 109.6, { clip_start: 108.1, clip_end: 109.6 }),
      event(118.6, 120),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.4, [1]), highlight(2, 0.3, [2]), highlight(3, 0.25, [3])],
      0,
      45,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [79.2, 118.6],
      [108.1, 109.6],
      [118.6, 165],
    ]);
  });

  it('does not split zero-width events at the same timestamp (ae-eval7 ADV-04)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 300 }];
    const events = [event(100, 100), event(100, 100)];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [90, 110],
      [90, 110],
    ]);
  });

  it('leaves no overlaps for ranked clips without manual ranges (ae-eval6 X1)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const timestamps = [120, 124, 135, 148, 155, 220, 260];
    const events = timestamps.map((ts) => event(ts, ts + 1.5));
    for (const pre of [0, 5, 10, 15, 20, 30, 45, 60]) {
      for (const post of [0, 5, 10, 15, 20, 30, 45, 60]) {
        const plan = planRankedHighlightClips(events, matches, undefined, pre, post);
        let overlap = 0;
        for (let i = 0; i < plan.length; i += 1) {
          for (let j = i + 1; j < plan.length; j += 1) {
            overlap += Math.max(
              0,
              Math.min(plan[i].end, plan[j].end) -
                Math.max(plan[i].start, plan[j].start),
            );
          }
        }
        expect(overlap).toBe(0);
        for (const [position, ts] of timestamps.entries()) {
          const owner = plan.find((clip) =>
            clip.positions.includes(position + 1),
          );
          expect(owner).toBeDefined();
          expect(owner!.start).toBeLessThanOrEqual(ts);
          expect(owner!.end).toBeGreaterThanOrEqual(ts + 1.5);
        }
      }
    }
  });

  it('computes the union length in centiseconds and sorts protected units (ae-eval6 X1)', () => {
    expect(
      unionCents([
        { start: 0, end: 10 },
        { start: 5, end: 15 },
        { start: 20, end: 30 },
      ]),
    ).toBe(2500);
    expect(
      unionCents([
        { start: 20, end: 30 },
        { start: 0, end: 10 },
        { start: 5, end: 15 },
      ]),
    ).toBe(2500);
    expect(
      unionCents([
        { start: 5, end: 15 },
        { start: 10, end: 20 },
        { start: 25, end: 35 },
      ]),
    ).toBe(2500);
    expect(
      unionCents([
        { start: 0, end: 10 },
        { start: 10, end: 20 },
      ]),
    ).toBe(2000);
    expect(
      unionCents([
        { start: 0, end: 20 },
        { start: 5, end: 10 },
      ]),
    ).toBe(2000);

    const base = { coreStart: 1, coreEnd: 1, start: 1, end: 1 };
    expect(
      compareProtectedUnits(
        { ...base, coreStart: 0, coreEnd: 5, start: 5, end: 5 },
        { ...base, coreStart: 1, coreEnd: 0, start: 0, end: 0 },
      ),
    ).toBeLessThan(0);
    expect(
      compareProtectedUnits(
        { ...base, coreStart: 0, coreEnd: 1 },
        { ...base, coreStart: 0, coreEnd: 2 },
      ),
    ).toBeLessThan(0);
    expect(
      compareProtectedUnits(
        { ...base, coreStart: 0, coreEnd: 1, start: 1 },
        { ...base, coreStart: 0, coreEnd: 1, start: 2 },
      ),
    ).toBeLessThan(0);
    expect(
      compareProtectedUnits(
        { ...base, coreStart: 0, coreEnd: 1, start: 1, end: 2 },
        { ...base, coreStart: 0, coreEnd: 1, start: 1, end: 3 },
      ),
    ).toBeLessThan(0);
  });

  it('orders clips by match, start and end before ranking (ae-eval5 loop)', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 1000 },
      { index: 2, start_time: 0, end_time: 1000 },
    ];
    const events = [
      { ...event(300, 310), match_index: 2 },
      { ...event(200, 350), match_index: 1 },
      { ...event(100, 105), match_index: 1 },
      { ...event(50, 60), match_index: 2 },
    ];
    const highlights = [1, 2, 3, 4].map((position) =>
      highlight(position, 0.5, [position]),
    );
    const plan = planRankedHighlightClips(
      events,
      matches,
      highlights,
      0,
      0,
    );
    expect(plan.map((clip) => clip.positions)).toEqual([[3], [2], [4], [1]]);
  });

  it('splits two independent overlap pairs in one plan (ae-eval5 loop)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const events = [
      event(100, 101),
      event(115, 116),
      event(300, 301),
      event(315, 316),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      [
        highlight(1, 0.9, [1]),
        highlight(2, 0.8, [2]),
        highlight(3, 0.7, [3]),
        highlight(4, 0.6, [4]),
      ],
      10,
      10,
    );
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [90, 108],
      [108, 126],
      [290, 308],
      [308, 326],
    ]);
  });

  it('selects top N before splitting overlaps (ae-eval4 N4)', () => {
    const events = [event(200, 201.5), event(215, 216.5)];
    const highlights = [highlight(1, 0.9, [1]), highlight(2, 0.5, [2])];
    const all = planRankedHighlightClips(events, MATCHES, highlights, 10, 10);
    expect(all.map((clip) => [clip.start, clip.end])).toEqual([
      [190, 208.25],
      [208.25, 226.5],
    ]);
    const top = planRankedHighlightClips(events, MATCHES, highlights, 10, 10, 1);
    expect(top.map((clip) => [clip.start, clip.end, clip.positions])).toEqual([
      [190, 211.5, [1]],
    ]);
  });

  it('reports events outside a manual range envelope (ae-eval4 N5)', () => {
    const events = [
      event(200, 201, { clip_start: 190, clip_end: 200 }),
      event(201, 202),
      event(206.4, 207),
    ];
    const highlights = [highlight(1, 0.9, [1, 2, 3])];
    const plan = planRankedHighlightClips(events, MATCHES, highlights, 10, 10);
    expect(plan).toHaveLength(1);
    expect([plan[0].start, plan[0].end]).toEqual([190, 200]);
    expect(plan[0].positions).toEqual([1, 2, 3]);
    expect(plan[0].excludedEvents).toEqual([
      { position: 1, timestamp: 200 },
      { position: 2, timestamp: 201 },
      { position: 3, timestamp: 206.4 },
    ]);
  });

  it('ignores a manual range completely outside the match (ae-eval4 N17)', () => {
    const events = [
      event(200, 201, { clip_start: 1000, clip_end: 1100 }),
      event(210, 211),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [1, 2])],
      10,
      10,
    );
    expect(plan).toHaveLength(1);
    expect([plan[0].start, plan[0].end]).toEqual([190, 221]);
  });

  it('does not duplicate an event shared by two highlights (ae-eval4 N21)', () => {
    const events = [event(200, 201), event(300, 301)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [
        highlight(1, 0.9, [1]),
        highlight(2, 0.5, [2]),
        highlight(3, 0.1, [1]),
      ],
      10,
      10,
    );
    expect(plan).toHaveLength(2);
    expect(plan.map((clip) => clip.positions)).toEqual([[1], [2]]);
    expect(plan.map((clip) => clip.rank)).toEqual([1, 2]);
  });

  it('drops highlights rejected by the CLI sanitizer mirror (ae-eval4 N22)', () => {
    const events = [event(200, 201), event(300, 301)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [
        highlight(1, 0.9, [1, 3]),
        highlight(2, 0.5, [2]),
      ],
      10,
      10,
    );
    // 不正なハイライト 1 は落ち、イベント 2 のハイライトと、属さなくなった
    // イベント 1 の個別クリップ (スコア 0) が残る (CLI と同じ)。
    expect(plan).toHaveLength(2);
    expect(plan.map((clip) => clip.positions)).toEqual([[2], [1]]);
    expect(plan.map((clip) => clip.score)).toEqual([0.5, 0]);
  });

  describe('sanitize_highlights mirror (ae-eval4 N22)', () => {
    const threeEvents = [event(200, 201), event(210, 211), event(300, 301)];
    const valid = highlight(1, 0.5, [1]);
    const baseInvalid = (): Highlight => ({
      index: 2,
      match_index: 1,
      start: 0,
      end: 1,
      score: 0.99,
      event_positions: [2, 3],
      signal_ids: ['ko_indicator'],
    });
    const cases: Array<[string, () => unknown]> = [
      ['null entry', () => null],
      ['non-object entry', () => 'not-an-object'],
      ['index 0', () => ({ ...baseInvalid(), index: 0 })],
      ['index non-integer', () => ({ ...baseInvalid(), index: 1.5 })],
      ['match_index 0', () => ({ ...baseInvalid(), match_index: 0 })],
      ['match_index non-integer', () => ({ ...baseInvalid(), match_index: 1.5 })],
      ['start negative', () => ({ ...baseInvalid(), start: -1 })],
      ['start NaN', () => ({ ...baseInvalid(), start: Number.NaN })],
      ['start Infinity', () => ({ ...baseInvalid(), start: Number.POSITIVE_INFINITY })],
      ['end negative', () => ({ ...baseInvalid(), end: -1 })],
      ['end NaN', () => ({ ...baseInvalid(), end: Number.NaN })],
      ['end Infinity', () => ({ ...baseInvalid(), end: Number.POSITIVE_INFINITY })],
      ['end before start', () => ({ ...baseInvalid(), start: 2, end: 1 })],
      ['score negative', () => ({ ...baseInvalid(), score: -0.01 })],
      ['score above 1', () => ({ ...baseInvalid(), score: 1.01 })],
      ['score NaN', () => ({ ...baseInvalid(), score: Number.NaN })],
      ['score Infinity', () => ({ ...baseInvalid(), score: Number.POSITIVE_INFINITY })],
      ['positions not array', () => ({ ...baseInvalid(), event_positions: null })],
      ['positions empty', () => ({ ...baseInvalid(), event_positions: [] })],
      ['position 0', () => ({ ...baseInvalid(), event_positions: [0, 2] })],
      ['position non-integer', () => ({ ...baseInvalid(), event_positions: [1.5, 2] })],
      ['position out of range', () => ({ ...baseInvalid(), event_positions: [2, 4] })],
      ['duplicate positions', () => ({ ...baseInvalid(), event_positions: [2, 2] })],
      ['signal_ids not array', () => ({ ...baseInvalid(), signal_ids: null })],
      ['signal_ids empty string', () => ({ ...baseInvalid(), signal_ids: [''] })],
      ['signal_ids number', () => ({ ...baseInvalid(), signal_ids: [1] })],
      ['signal_ids non-string with length', () => ({ ...baseInvalid(), signal_ids: [['x']] })],
    ];

    it.each(cases)('drops an invalid highlight: %s', (_name, makeInvalid) => {
      const plan = planRankedHighlightClips(
        threeEvents,
        MATCHES,
        [valid, makeInvalid() as Highlight],
        10,
        10,
      );
      // 不正なハイライトが採られると 2,3 が 1 本に束ねられて 2 件になる。
      expect(plan.map((clip) => clip.positions)).toEqual([[1], [2], [3]]);
    });

    it('accepts score 0, score 1 and a null match_index', () => {
      for (const extra of [
        { score: 0 },
        { score: 1 },
        { match_index: null },
      ]) {
        const plan = planRankedHighlightClips(
          threeEvents,
          MATCHES,
          [{ ...baseInvalid(), ...extra, event_positions: [1, 2] }],
          10,
          10,
        );
        // ハイライトの 1,2 が 1 本にまとまり、所属しない 3 が個別クリップになる。
        expect(plan).toHaveLength(2);
        expect(plan[0].positions).toEqual([1, 2]);
      }
    });

    it('keeps score 0 and score 1 alongside a valid highlight (ae-eval5 N22 mutation)', () => {
      for (const score of [0, 1]) {
        const plan = planRankedHighlightClips(
          threeEvents,
          MATCHES,
          [highlight(1, 0.5, [3]), highlight(2, score, [1, 2])],
          10,
          10,
        );
        expect(plan).toHaveLength(2);
        expect(plan.map((clip) => clip.positions).sort()).toEqual([[1, 2], [3]]);
      }
    });
  });

  it('sorts event positions ascending inside a highlight regardless of input order', () => {
    const events = [event(200, 201), event(210, 211), event(300, 301)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [3, 1, 2])],
      10,
      10,
    );
    expect(plan[0].positions).toEqual([1, 2, 3]);
  });

  it('does not report excluded events for a non-explicit highlight', () => {
    const events = [event(200, 201), event(500, 501)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [1, 2])],
      10,
      10,
    );
    expect(plan).toHaveLength(1);
    expect(plan[0].excludedEvents).toEqual([]);
  });

  it('excludes only non-explicit events strictly outside the envelope', () => {
    const events = [
      event(200, 201, { clip_start: 190, clip_end: 200 }),
      event(190, 195),
      event(195, 200),
      event(195, 205),
      event(206.4, 207),
    ];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [5, 4, 1, 3, 2])],
      10,
      10,
    );
    expect(plan).toHaveLength(1);
    expect(plan[0].excludedEvents).toEqual([
      { position: 1, timestamp: 200 },
      { position: 4, timestamp: 195 },
      { position: 5, timestamp: 206.4 },
    ]);
  });

  it('drops clips whose event is outside the match span', () => {
    const events = [event(500, 510), event(400, 400)];
    expect(
      planRankedHighlightClips([events[0]], MATCHES, undefined, 10, 10),
    ).toEqual([]);
    expect(
      planRankedHighlightClips([events[1]], MATCHES, undefined, 0, 0),
    ).toEqual([]);
  });

  it('picks top N ties by match, start, end and input order', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 500 },
      { index: 2, start_time: 0, end_time: 500 },
    ];
    const events = [
      { ...event(200, 210), match_index: 1 },
      { ...event(200, 205), match_index: 1 },
      { ...event(300, 310), match_index: 1 },
      { ...event(50, 60), match_index: 2 },
    ];
    const top = (n: number): number[] =>
      planRankedHighlightClips(events, matches, undefined, 0, 0, n).map(
        (clip) => clip.positions[0],
      );
    expect(top(1)).toEqual([2]); // match 1, start 200, end 205
    expect(top(2)).toEqual([2, 1]); // end 210 vs 205
    expect(top(3)).toEqual([2, 1, 3]); // start 300
    expect(top(4)).toEqual([2, 1, 3, 4]); // match 2
    // 完全に同点なら入力順 (positions 2 と 3 は同じ start/end ではないので
    // input order は同じ値の別ケースで確かめる)。
    const same = [
      { ...event(200, 205), match_index: 1 },
      { ...event(200, 205), match_index: 1 },
    ];
    const plan = planRankedHighlightClips(same, matches, undefined, 0, 0, 1);
    expect(plan[0].positions).toEqual([1]);
  });

  it('keeps the higher score when top N tie-breaks otherwise conflict', () => {
    const events = [event(200, 201), event(300, 301)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.1, [1]), highlight(2, 0.9, [2])],
      10,
      10,
      1,
    );
    expect(plan[0].positions).toEqual([2]);
  });

  it('does not split overlapping clips from different matches', () => {
    const matches = [
      { index: 1, start_time: 100, end_time: 400 },
      { index: 2, start_time: 100, end_time: 400 },
    ];
    const events = [
      { ...event(200, 201), match_index: 1 },
      { ...event(200, 201), match_index: 2 },
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 10, 10);
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([
      [190, 211],
      [190, 211],
    ]);
  });

  it('orders equal-start clips by end (ae-eval5 loop)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 1000 }];
    const events = [event(200, 350), event(200, 210)];
    const highlights = [highlight(1, 0.5, [1]), highlight(2, 0.5, [2])];
    const plan = planRankedHighlightClips(
      events,
      matches,
      highlights,
      0,
      0,
    );
    expect(plan.map((clip) => clip.positions)).toEqual([[2], [1]]);
  });

  it('sorts equal-score clips by match, start and end', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 500 },
      { index: 2, start_time: 0, end_time: 500 },
    ];
    const events = [
      { ...event(300, 310), match_index: 2 },
      { ...event(300, 310), match_index: 1 },
      { ...event(200, 210), match_index: 1 },
      { ...event(200, 205), match_index: 1 },
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 0, 0);
    expect(plan.map((clip) => [clip.matchIndex, clip.start, clip.end])).toEqual([
      [1, 200, 205],
      [1, 200, 210],
      [1, 300, 310],
      [2, 300, 310],
    ]);
  });

  it('recomputes highlights from events when every persisted highlight is rejected (Codex P2)', () => {
    const matches = [{ index: 1, start_time: 0, end_time: 400 }];
    const events = [event(100, 101), event(105, 106)];
    const stale = [
      {
        index: 1,
        match_index: 1,
        start: 100,
        end: 101,
        score: 0.9,
        event_positions: [99],
        signal_ids: ['ko_indicator'],
      } as unknown as Highlight,
    ];
    const plan = planRankedHighlightClips(events, matches, stale, 10, 10);
    expect(plan).toHaveLength(1);
    expect(plan[0].positions).toEqual([1, 2]);
    expect([plan[0].start, plan[0].end]).toEqual([90, 116]);
  });

  it('matches CLI scoring fallback for grouping, weights and tie order (Codex P2)', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 400 },
      { index: 2, start_time: 0, end_time: 400 },
    ];
    const staleHighlight = [
      {
        index: 1,
        match_index: 1,
        start: 0,
        end: 1,
        score: 0.9,
        event_positions: [99],
        signal_ids: ['ko_indicator'],
      } as unknown as Highlight,
    ];
    const events = [
      event(10, 11, { signal_id: 'assist_indicator' }),
      event(12, 13),
      event(25, 26),
      event(15, 16, { match_index: 2 }),
      event(5, 6, { signal_id: 'unknown_signal' }),
    ];
    const plan = planRankedHighlightClips(
      events,
      matches,
      staleHighlight,
      0,
      0,
    );
    expect(
      plan.map((clip) => [
        clip.positions,
        clip.start,
        clip.end,
        clip.score,
      ]),
    ).toEqual([
      [[1, 2], 10, 13, 0.532],
      [[3], 25, 26, 0.4],
      [[4], 15, 16, 0.4],
      [[5], 5, 6, 0],
    ]);
    // 空配列も CLI は events から再計算する。
    const fromEmpty = planRankedHighlightClips(
      [event(100, 101), event(110, 111), event(120, 121)],
      matches,
      [],
      0,
      0,
    );
    expect(fromEmpty.map((clip) => [clip.positions, clip.score])).toEqual([
      [[1, 2, 3], 0.587],
    ]);
    const assists = planRankedHighlightClips(
      [0, 1, 2, 3, 4].map((i) =>
        event(10 + i, 11 + i, { signal_id: 'assist_indicator' }),
      ),
      matches,
      staleHighlight,
      0,
      0,
    );
    expect(assists.map((clip) => [clip.positions, clip.score])).toEqual([
      [[1, 2, 3, 4, 5], 0.677],
    ]);
  });

  it('sorts units across matches before splitting overlaps', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 1000 },
      { index: 2, start_time: 0, end_time: 1000 },
    ];
    const events = [
      event(500, 540, { match_index: 1 }),
      event(510, 530, { match_index: 1 }),
      event(505, 520, { match_index: 2 }),
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 0, 0);
    expect(plan.map((clip) => [clip.matchIndex, clip.start, clip.end])).toEqual([
      [1, 500, 540],
      [1, 510, 530],
      [2, 505, 520],
    ]);
  });

  it('keeps the highest score regardless of highlight order', () => {
    const events = [event(200, 201)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.3, [1]), highlight(2, 0.9, [1])],
      10,
      10,
    );
    expect(plan[0].score).toBe(0.9);
  });

  it('returns an empty plan when events are absent', () => {
    expect(
      planRankedHighlightClips(undefined, MATCHES, undefined, 10, 10),
    ).toEqual([]);
  });

  it('returns individual clips when highlights are absent', () => {
    const events = [event(200, 201), event(300, 301)];
    const plan = planRankedHighlightClips(events, MATCHES, undefined, 10, 10);
    expect(plan.map((clip) => clip.positions)).toEqual([[1], [2]]);
  });

  it('falls back to the automatic range when an explicit clip clamps to zero width', () => {
    const events = [
      event(200, 201, { clip_start: 50, clip_end: 100 }),
    ];
    const plan = planRankedHighlightClips(events, MATCHES, undefined, 10, 10);
    expect(plan.map((clip) => [clip.start, clip.end])).toEqual([[190, 211]]);
  });

  it('sorts event positions ascending inside a highlight', () => {
    const events = [event(200, 201), event(210, 211)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.9, [2, 1])],
      10,
      10,
    );
    expect(plan[0].positions).toEqual([1, 2]);
  });

  it('does not split overlapping clips that belong to different matches', () => {
    const matches = [
      { index: 1, start_time: 100, end_time: 600 },
      { index: 2, start_time: 500, end_time: 900 },
    ];
    const events = [
      event(500, 501, { match_index: 1 }),
      event(505, 506, { match_index: 2 }),
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 10, 10);
    const first = plan.find((clip) => clip.matchIndex === 1)!;
    const second = plan.find((clip) => clip.matchIndex === 2)!;
    expect(first.end).toBe(511);
    expect(second.start).toBe(500);
  });

  it('skips non-finite highlight scores and keeps the highest score for a position', () => {
    const events = [event(200, 201), event(300, 301)];
    const plan = planRankedHighlightClips(
      events,
      MATCHES,
      [highlight(1, 0.3, [1]), highlight(2, 0.9, [1]), highlight(3, Number.NaN, [2])],
      10,
      10,
    );
    expect(plan.find((clip) => clip.positions.includes(1))?.score).toBe(0.9);
    expect(plan.find((clip) => clip.positions.includes(2))?.score).toBe(0);
  });

  it('orders tied clips by match, start, end, then input order', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 1000 },
      { index: 2, start_time: 0, end_time: 1000 },
    ];
    const events = [
      event(100, 101, { match_index: 2 }),
      event(300, 301, { match_index: 1 }),
      event(200, 201, { match_index: 1 }),
      event(200, 201, { match_index: 1 }),
      event(400, 410, { match_index: 1 }),
      event(400, 405, { match_index: 1 }),
    ];
    const plan = planRankedHighlightClips(events, matches, undefined, 0, 0);
    expect(plan.map((clip) => clip.positions)).toEqual([
      [3],
      [4],
      [2],
      [6],
      [5],
      [1],
    ]);
  });

  it('returns null baseline when events are absent', () => {
    expect(
      planHighlightClipBaseline(undefined, MATCHES, undefined, 10, 10, 1),
    ).toBeNull();
  });

  it('returns the automatic window for a manual-range event (baseline)', () => {
    const baseScenario = parityFixture.scenarios.find(
      (scenario) => scenario.name === 'base',
    )!;
    const baseline = planHighlightClipBaseline(
      baseScenario.events as unknown as HighlightEvent[],
      baseScenario.matches,
      baseScenario.highlights as unknown as Highlight[],
      10,
      10,
      4,
    );
    // 隣のハイライト (350-351) と重なり [340, 356] の中点 348 で分かれる。
    expect(baseline).toEqual({ start: 335, end: 348, bundled: 1 });
  });
});

describe('planClipBaseline (#1156)', () => {
  it('ignores a stored override and returns the automatic window', () => {
    const events = [event(200, 202, { clip_start: 191, clip_end: 195 }), event(205, 207)];

    expect(planClipBaseline(events, MATCHES, 10, 10, 5, 1)).toEqual({
      start: 190,
      end: 217,
      bundled: 2,
    });
  });

  it('clamps to the match span', () => {
    const events = [event(105, 106)];

    // 105 - 10 = 95 は試合開始 (100) より前 → 100 に clamp する。
    expect(planClipBaseline(events, MATCHES, 10, 10, 5, 1)).toEqual({
      start: 100,
      end: 116,
      bundled: 1,
    });
  });

  it('returns null when the window collapses to zero width', () => {
    const events = [event(300, 300)];

    expect(planClipBaseline(events, MATCHES, 0, 0, 5, 1)).toBeNull();
  });

  it('returns null when the event is outside any match', () => {
    const events = [event(200, 202, { match_index: null })];

    expect(planClipBaseline(events, MATCHES, 10, 10, 5, 1)).toBeNull();
  });
});

describe('planRankedHighlightClips randomized invariants (differential-11)', () => {
  it('preserves union, positive width, own protected core, and no-manual disjointness over 400 cases', () => {
    let seed = 0x1230_2026;
    const rand = () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed / 0x1_0000_0000;
    };
    const matches = [{ index: 1, start_time: 0, end_time: 600 }];
    const cents = (v: number) => Math.round(v * 100);
    const mergedUnion = (spans: readonly { start: number; end: number }[]) => {
      const sorted = spans
        .map((s) => [cents(s.start), cents(s.end)] as const)
        .sort((a, b) => a[0] - b[0] || a[1] - b[1]);
      const merged: [number, number][] = [];
      for (const [s, e] of sorted) {
        const last = merged.at(-1);
        if (!last || s > last[1]) merged.push([s, e]);
        else if (e > last[1]) last[1] = e;
      }
      return merged;
    };

    for (let trial = 0; trial < 400; trial += 1) {
      const withManual = trial % 2 === 0;
      const pre = Math.floor(rand() * 31);
      const post = Math.floor(rand() * 31);
      const count = 2 + Math.floor(rand() * 6);
      const events: HighlightEvent[] = [];
      const highlights: Highlight[] = [];
      const rawSpans: { start: number; end: number }[] = [];
      const cores: { start: number; end: number }[] = [];
      let t = 20 + Math.floor(rand() * 30);

      for (let i = 0; i < count; i += 1) {
        const gap = withManual ? Math.floor(rand() * 35) : 5 + Math.floor(rand() * 35);
        t += gap;
        const ts = round2(t);
        const dur = !withManual && i % 4 === 0 ? 0 : round2(0.5 + rand() * 3);
        const end = round2(ts + dur);
        let coreStart = ts;
        let coreEnd = end;
        let extra: Partial<HighlightEvent> = {};
        if (withManual && rand() < 0.5) {
          const ms = round2(Math.max(0, ts - rand() * 15));
          const me = round2(Math.min(600, Math.max(ms + 0.05, end + rand() * 20)));
          coreStart = ms;
          coreEnd = me;
          extra = { clip_start: ms, clip_end: me };
          rawSpans.push({ start: ms, end: me });
        } else {
          rawSpans.push({ start: round2(Math.max(0, ts - pre)), end: round2(Math.min(600, end + post)) });
        }
        cores.push({ start: coreStart, end: coreEnd });
        events.push(event(ts, end, extra));
        highlights.push(highlight(i + 1, trial % 5 === 0 ? 0.5 : roundScore3(rand()), [i + 1]));
      }

      const plan = planRankedHighlightClips(events, matches, highlights, pre, post);
      expect(plan.length).toBe(count);
      expect(mergedUnion(plan)).toEqual(mergedUnion(rawSpans));
      for (const clip of plan) {
        expect(clip.end).toBeGreaterThan(clip.start);
        const ownCore = cores[clip.positions[0] - 1];
        expect(clip.start).toBeLessThanOrEqual(ownCore.start + 1e-9);
        expect(clip.end).toBeGreaterThanOrEqual(ownCore.end - 1e-9);
      }
      if (!withManual && events.every((e) => e.end > e.timestamp)) {
        const byStart = [...plan].sort((a, b) => a.start - b.start || a.end - b.end);
        for (let i = 0; i < byStart.length - 1; i += 1) {
          expect(byStart[i].end, `trial=${trial}`).toBeLessThanOrEqual(byStart[i + 1].start + 1e-9);
        }
      }
    }
  });
});

describe('overrideWindowFor / eventClipWindow / planClipWindowsDetailed ordering (PR 5-3a)', () => {
  it('validates overrideWindowFor equal/inverted bounds and eventClipWindow clamping', () => {
    expect(overrideWindowFor({ clip_start: 10, clip_end: 10 })).toBeNull();
    expect(overrideWindowFor({ clip_start: 12, clip_end: 10 })).toBeNull();
    expect(eventClipWindow(event(5, 10), 10, 5)).toEqual({ start: 0, end: 15 });
  });

  it('orders plan windows and groups by matchIndex, start time, then end time', () => {
    const matches = [
      { index: 1, start_time: 0, end_time: 500 },
      { index: 2, start_time: 0, end_time: 500 },
    ];
    const events = [
      event(100, 102, { match_index: 2 }),
      event(300, 302, { match_index: 1 }),
    ];
    const byMatch = planClipWindowsDetailed(events, matches, 10, 10, 0);
    expect([...byMatch.windows.keys()]).toEqual([2, 1]);

    const byStart = planClipWindowsDetailed(
      [event(160, 161), event(150, 170)],
      matches,
      10,
      10,
      0,
    );
    expect(byStart.groups.get(1)).toBe(2);
    expect(byStart.groups.get(2)).toBe(2);

    const byEnd = planClipWindowsDetailed(
      [event(100, 110), event(100, 105)],
      matches,
      10,
      10,
      0,
    );
    expect(byEnd.groups.get(1)).toBe(2);
    expect(byEnd.groups.get(2)).toBe(2);
  });
});
