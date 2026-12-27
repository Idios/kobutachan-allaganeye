import { describe, expect, it } from 'vitest';

import type { Highlight, HighlightEvent } from '../types/metadata.generated';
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
} from './clipsHelpers';

function makeEvent(overrides: Partial<HighlightEvent> = {}): HighlightEvent {
  return {
    signal_id: 'ko_indicator',
    timestamp: 10,
    end: 11,
    score: 0.9,
    evidence: {},
    match_index: 1,
    ...overrides,
  };
}

function makeHighlight(overrides: Partial<Highlight> = {}): Highlight {
  return {
    index: 1,
    match_index: 1,
    start: 10,
    end: 20,
    score: 0.8,
    event_positions: [1],
    signal_ids: ['ko_indicator'],
    reasons: [],
    ...overrides,
  };
}

describe('describeEmptyCandidates', () => {
  it('classifies indicator-failed when events key is absent', () => {
    expect(
      describeEmptyCandidates({
        eventsKeyPresent: false,
        eventCount: 0,
        indicatorStatus: 'failed',
        failureDetail: 'boom',
      }),
    ).toEqual({
      reason: 'indicator-failed',
      message: 'KO / ASSIST の検出に失敗しました（試合の分割は完了しています）。',
      detail: 'boom',
      actionLabel: '⬦ KO / ASSIST を検出',
    });
  });

  it('classifies indicator-skipped when events key is absent', () => {
    expect(
      describeEmptyCandidates({
        eventsKeyPresent: false,
        eventCount: 0,
        indicatorStatus: 'skipped',
        failureDetail: null,
      }),
    ).toEqual({
      reason: 'indicator-skipped',
      message: '詳細設定で KO / ASSIST 検出を OFF のまま検出したため、イベントがありません。',
      detail: 'ここから検出すると metadata.json に結果が書き込まれます。',
      actionLabel: '⬦ KO / ASSIST を検出',
    });
  });

  it('classifies not-scanned when events key is absent and status is null or detected', () => {
    for (const indicatorStatus of [null, 'detected'] as const) {
      expect(
        describeEmptyCandidates({
          eventsKeyPresent: false,
          eventCount: 0,
          indicatorStatus,
          failureDetail: null,
        }),
      ).toEqual({
        reason: 'not-scanned',
        message: 'まだ KO / ASSIST を検出していません。',
        detail:
          'この metadata.json は KO / ASSIST の結果を持っていません（詳細設定で OFF のまま検出した場合もここに出ます）。',
        actionLabel: '⬦ KO / ASSIST を検出',
      });
    }
  });

  it('classifies no-events when events array is present but empty even if status is failed', () => {
    expect(
      describeEmptyCandidates({
        eventsKeyPresent: true,
        eventCount: 0,
        indicatorStatus: 'failed',
        failureDetail: 'ignored',
      }),
    ).toEqual({
      reason: 'no-events',
      message: 'KO / ASSIST は検出されませんでした（0 件）。',
      detail: '戦意値ゲージが映っていない区間だけだった可能性があります。再検出できます。',
      actionLabel: '⬦ KO / ASSIST を再検出',
    });
  });

  it('classifies no-usable-events when events exist but none are usable', () => {
    expect(
      describeEmptyCandidates({
        eventsKeyPresent: true,
        eventCount: 3,
        indicatorStatus: 'detected',
        failureDetail: null,
      }),
    ).toEqual({
      reason: 'no-usable-events',
      message: '切り抜ける KO / ASSIST がありません。',
      detail: '検出されたイベントはすべて試合区間の外か、未対応の種類です。',
      actionLabel: '⬦ KO / ASSIST の一覧を見る',
    });
  });
});

describe('buildHighlightScoreMap', () => {
  it('returns an empty map for undefined highlights', () => {
    expect(buildHighlightScoreMap(undefined).size).toBe(0);
  });

  it('maps event positions and keeps strictly higher score on duplicates', () => {
    const map = buildHighlightScoreMap([
      makeHighlight({ index: 2, score: 0.5, event_positions: [1, 3] }),
      makeHighlight({ index: 1, score: 0.9, event_positions: [1] }),
      makeHighlight({ index: 3, score: 0.9, event_positions: [1] }),
      makeHighlight({ index: 4, score: 0.2, event_positions: [3] }),
    ]);
    expect(map.get(1)).toEqual({ score: 0.9, rank: 1 });
    expect(map.get(3)).toEqual({ score: 0.5, rank: 2 });
  });
});

describe('collectClipCandidates', () => {
  it('returns empty array when events is undefined', () => {
    expect(collectClipCandidates(undefined)).toEqual([]);
  });

  it('filters unknown signal_id and null match_index while preserving 1-based position', () => {
    const validKo = makeEvent({ signal_id: 'ko_indicator', match_index: 1, timestamp: 12 });
    const unknown = makeEvent({ signal_id: 'unknown_sig', match_index: 1 });
    const outside = makeEvent({ signal_id: 'assist_indicator', match_index: null });
    const validAssist = makeEvent({ signal_id: 'assist_indicator', match_index: 2, timestamp: 50 });

    const result = collectClipCandidates([validKo, unknown, outside, validAssist]);
    expect(result).toEqual([
      { event: validKo, position: 1 },
      { event: validAssist, position: 4 },
    ]);
  });
});

describe('groupClipCandidates', () => {
  it('groups by match_index ascending and sorts by timestamp without scores', () => {
    const c1: ClipCandidate = { event: makeEvent({ match_index: 2, timestamp: 30 }), position: 1 };
    const c2: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 50 }), position: 2 };
    const c3: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 10 }), position: 3 };
    const cNull: ClipCandidate = {
      event: makeEvent({ match_index: null, timestamp: 1 }),
      position: 4,
    };

    const groups = groupClipCandidates([c1, c2, c3, cNull]);
    expect(groups.map((g) => g.matchIndex)).toEqual([1, 2]);
    expect(groups[0].candidates.map((c) => c.position)).toEqual([3, 2]);
    expect(groups[1].candidates.map((c) => c.position)).toEqual([1]);
  });

  it('orders groups and items by score descending, breaking ties by matchIndex, rank, and timestamp', () => {
    const c1: ClipCandidate = { event: makeEvent({ match_index: 3, timestamp: 40 }), position: 1 };
    const c2: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 20 }), position: 2 };
    const c3: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 10 }), position: 3 };
    const c4: ClipCandidate = { event: makeEvent({ match_index: 2, timestamp: 15 }), position: 4 };
    const c5: ClipCandidate = { event: makeEvent({ match_index: 4, timestamp: 5 }), position: 5 };
    const scores = new Map([
      [1, { score: 0.7, rank: 2 }],
      [2, { score: 0.7, rank: 3 }],
      [3, { score: 0.7, rank: 4 }],
      [4, { score: 0.9, rank: 1 }],
    ]);

    const groups = groupClipCandidates([c1, c2, c3, c4, c5], scores);
    expect(groups.map((g) => g.matchIndex)).toEqual([2, 1, 3, 4]);
    expect(groups[1].candidates.map((c) => c.position)).toEqual([2, 3]);
  });

  it('sorts within a group by higher score before earlier timestamp', () => {
    const earlierLow: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 5 }),
      position: 1,
    };
    const laterHigh: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 50 }),
      position: 2,
    };
    const unranked: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 1 }),
      position: 3,
    };
    const scores = new Map([
      [1, { score: 0.3, rank: 2 }],
      [2, { score: 0.8, rank: 1 }],
    ]);

    const groups = groupClipCandidates([earlierLow, laterHigh, unranked], scores);
    expect(groups[0].candidates.map((c) => c.position)).toEqual([2, 1, 3]);
  });

  it('uses -1 fallback for unscored candidates when comparing against score 0', () => {
    const scoredZero: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 30 }),
      position: 1,
    };
    const unscored: ClipCandidate = {
      event: makeEvent({ match_index: 2, timestamp: 10 }),
      position: 2,
    };
    const scores = new Map([[1, { score: 0, rank: 1 }]]);

    const groups = groupClipCandidates([unscored, scoredZero], scores);
    expect(groups.map((g) => g.matchIndex)).toEqual([1, 2]);
  });

  it('sorts within a group by higher score even when the higher score has a larger rank number', () => {
    const lowScoreLowRank: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 5 }),
      position: 1,
    };
    const highScoreHighRank: ClipCandidate = {
      event: makeEvent({ match_index: 1, timestamp: 50 }),
      position: 2,
    };
    const scores = new Map([
      [1, { score: 0.3, rank: 1 }],
      [2, { score: 0.8, rank: 2 }],
    ]);

    const groups = groupClipCandidates([lowScoreLowRank, highScoreHighRank], scores);
    expect(groups[0].candidates.map((c) => c.position)).toEqual([2, 1]);
  });
});

describe('margin and gap validation/parsing', () => {
  it('accepts integers, decimals, and surrounding whitespace', () => {
    expect(validateMargins(' 0 ', '12.5')).toBeNull();
    expect(validateGap(' 3.25 ')).toBeNull();
  });

  it('rejects negative, scientific, empty, and non-numeric values with field label', () => {
    expect(validateMargins('-1', '10')).toBe('前 は 0 以上の秒数で入力してください (例: 10)');
    expect(validateMargins('10', '1e2')).toBe('後 は 0 以上の秒数で入力してください (例: 10)');
    expect(validateMargins('', '10')).toBe('前 は 0 以上の秒数で入力してください (例: 10)');
    expect(validateGap('abc')).toBe('束ね は 0 以上の秒数で入力してください (例: 5)');
    expect(validateGap('-0.1')).toBe('束ね は 0 以上の秒数で入力してください (例: 5)');
  });

  it('parses valid values and falls back to 0 for invalid input', () => {
    expect(parseGapSafe(' 5.5 ')).toBe(5.5);
    expect(parseGapSafe('-')).toBe(0);
    expect(parseGapSafe('')).toBe(0);
    expect(parseMarginsSafe(' 4 ', '7.25')).toEqual({ pre: 4, post: 7.25 });
    expect(parseMarginsSafe('x', '-2')).toEqual({ pre: 0, post: 0 });
  });
});

describe('isAlreadyExistsError', () => {
  it('returns false for null, undefined, and unrelated errors', () => {
    expect(isAlreadyExistsError(null)).toBe(false);
    expect(isAlreadyExistsError(undefined)).toBe(false);
    expect(isAlreadyExistsError({ code: 'io.write_failed', message: 'already exists.' })).toBe(
      false,
    );
    expect(isAlreadyExistsError({ code: null })).toBe(false);
  });

  it('returns true for io.already_exists code or CLI marker message', () => {
    expect(isAlreadyExistsError({ code: 'io.already_exists' })).toBe(true);
    expect(
      isAlreadyExistsError({
        code: 'validation.range_invalid',
        message: 'prefix: clip output(s) already exist (2)',
      }),
    ).toBe(true);
  });
});

describe('parseTopCount', () => {
  it('accepts integers from 1 through maxTop with surrounding spaces', () => {
    expect(parseTopCount({ topText: ' 1 ', maxTop: 3, hasHighlights: true })).toEqual({
      topCount: 1,
      topError: null,
    });
    expect(parseTopCount({ topText: '3', maxTop: 3, hasHighlights: true })).toEqual({
      topCount: 3,
      topError: null,
    });
  });

  it('returns null without error when blank or when highlights are absent', () => {
    expect(parseTopCount({ topText: '  ', maxTop: 3, hasHighlights: true })).toEqual({
      topCount: null,
      topError: null,
    });
    expect(parseTopCount({ topText: '2', maxTop: 0, hasHighlights: false })).toEqual({
      topCount: null,
      topError: null,
    });
  });

  it('returns an error message for 0, above maxTop, decimal, hex, or scientific notation', () => {
    for (const bad of ['0', '4', '1.5', '0x1', '1e1', 'abc']) {
      expect(parseTopCount({ topText: bad, maxTop: 3, hasHighlights: true })).toEqual({
        topCount: null,
        topError: '上位 N 件は 1 以上 3 以下の整数で指定してください',
      });
    }
  });
});

describe('computeRepresentativeMap', () => {
  it('picks the first rendered candidate per plan group and skips candidates without windows', () => {
    const c1: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 10 }), position: 5 };
    const c2: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 12 }), position: 2 };
    const c3: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 20 }), position: 3 };
    const c4: ClipCandidate = { event: makeEvent({ match_index: 2, timestamp: 30 }), position: 4 };
    const groups = [
      { matchIndex: 1, candidates: [c1, c2, c3] },
      { matchIndex: 2, candidates: [c4] },
    ];
    const windows = new Map<number, { start: number; end: number }>([
      [5, { start: 0, end: 20 }],
      [2, { start: 0, end: 20 }],
      [4, { start: 20, end: 40 }],
    ]);
    const planGroups = new Map<number, number>([
      [5, 99],
      [2, 99],
    ]);

    const rep = computeRepresentativeMap(groups, windows, planGroups);
    expect(rep.get(5)).toBe(5);
    expect(rep.get(2)).toBe(5);
    expect(rep.has(3)).toBe(false);
    expect(rep.get(4)).toBe(4);
  });
});

describe('groupClipCandidates tie-breaking and failure labels (#1230)', () => {
  it('breaks equal-score ties by rank ascending before timestamp (differential-02)', () => {
    const a: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 100 }), position: 1 };
    const b: ClipCandidate = { event: makeEvent({ match_index: 1, timestamp: 50 }), position: 2 };
    const scores = new Map([
      [1, { score: 0.5, rank: 1 }],
      [2, { score: 0.5, rank: 2 }],
    ]);
    const grouped = groupClipCandidates([b, a], scores);
    expect(grouped[0].candidates.map((c) => c.position)).toEqual([1, 2]);
  });

  it('formats failure lines with highlight or single-clip row labels and falls back cleanly', () => {
    const hlLabels = buildClipFailureLabels({
      highlightRows: [{ rank: 2, label: 'KO 00:08:13' }],
    });
    expect(formatClipFailureLine(2, '使用中です', hlLabels)).toBe('クリップ #2（KO 00:08:13）: 使用中です');
    expect(formatClipFailureLine(9, '不明', hlLabels)).toBe('クリップ 9: 不明');

    const singleLabels = buildClipFailureLabels({
      highlightRows: [],
      singleClip: { clipNumber: 3, label: 'ASSIST 00:03:26' },
    });
    expect(formatClipFailureLine(3, '失敗', singleLabels)).toBe('クリップ #3（ASSIST 00:03:26）: 失敗');
  });

  it('formats match_index 0 as ダイジェスト even when labels contain entry 0 (#1228)', () => {
    const labels = new Map([[0, 'SHOULD_NOT_BE_USED']]);
    expect(formatClipFailureLine(0, 'ロックされています', labels)).toBe('ダイジェスト: ロックされています');
    expect(formatClipFailureLine(0, '結合失敗', new Map())).toBe('ダイジェスト: 結合失敗');
  });
});

describe('digest and video option helpers (#1228)', () => {
  it('describes progress header for null, concat, match_index 0, and regular clips', () => {
    expect(describeClipProgress(null)).toEqual({ label: '切り抜き中', target: 'clip —' });
    expect(describeClipProgress({ match_index: 0, stage: 'encoding' })).toEqual({
      label: 'ダイジェスト結合中',
      target: 'digest',
    });
    expect(describeClipProgress({ match_index: 2, stage: 'concat' })).toEqual({
      label: 'ダイジェスト結合中',
      target: 'digest',
    });
    expect(describeClipProgress({ match_index: 3, stage: 'encoding' })).toEqual({
      label: '切り抜き中',
      target: 'clip 003',
    });
  });

  it('omits resolution and fps on copy or original values', () => {
    expect(effectiveVideoOptions('copy', '1080x1920', '30')).toEqual({});
    expect(effectiveVideoOptions('h264', 'original', 'original')).toEqual({});
    expect(effectiveVideoOptions('h264', '1080p', 'original')).toEqual({ resolution: '1080p' });
    expect(effectiveVideoOptions('h264', 'original', '60')).toEqual({ fps: '60' });
    expect(effectiveVideoOptions('h264', '720p', '30')).toEqual({ resolution: '720p', fps: '30' });
  });

  it('parses resolution and fps cap values with original fallback', () => {
    expect(parseClipResolution('1080p')).toBe('1080p');
    expect(parseClipResolution('720p')).toBe('720p');
    expect(parseClipResolution('1080x1920')).toBe('1080x1920');
    expect(parseClipResolution('original')).toBe('original');
    expect(parseClipResolution('4k')).toBe('original');

    expect(parseClipFpsCap('60')).toBe('60');
    expect(parseClipFpsCap('30')).toBe('30');
    expect(parseClipFpsCap('original')).toBe('original');
    expect(parseClipFpsCap('120')).toBe('original');
  });
});
