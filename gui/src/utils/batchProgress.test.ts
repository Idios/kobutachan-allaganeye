import { describe, expect, it } from 'vitest';

import {
  LIBX264_SLOT,
  applyMatchProgressEvent,
  computeBatchProgressMetrics,
  computeOverlayDragRect,
  createInitialMatchStates,
  deriveDefaultOutDir,
  describeMinimapStartDisabledReason,
  formatEncoderBadge,
  selectBestMinimapProposal,
  toggleAllExcludedIndexes,
  toggleExcludedIndex,
  type MatchState,
} from './batchProgress';

describe('deriveDefaultOutDir', () => {
  it('returns empty string for null, empty, or filename without directory', () => {
    expect(deriveDefaultOutDir(null)).toBe('');
    expect(deriveDefaultOutDir('')).toBe('');
    expect(deriveDefaultOutDir('recording.mkv')).toBe('');
    expect(deriveDefaultOutDir('/recording.mkv')).toBe('');
  });

  it('strips extended-length prefix and keeps parent directory', () => {
    expect(deriveDefaultOutDir('\\\\?\\E:\\videos\\rec.mkv')).toBe('E:\\videos');
    expect(deriveDefaultOutDir('/home/user/videos/rec.mp4')).toBe('/home/user/videos');
  });

  it('preserves separator for Windows drive-root files', () => {
    expect(deriveDefaultOutDir('E:\\rec.mkv')).toBe('E:\\');
    expect(deriveDefaultOutDir('c:/rec.mkv')).toBe('c:/');
  });
});

describe('formatEncoderBadge', () => {
  it('returns single display label when one slot is available', () => {
    expect(formatEncoderBadge([LIBX264_SLOT])).toBe('libx264 (CPU)');
    expect(
      formatEncoderBadge([{ slot_index: 0, encoder_kind: 'Nvenc', display_label: 'NVENC (RTX)' }]),
    ).toBe('NVENC (RTX)');
  });

  it('returns prefix xN when multiple slots are available', () => {
    expect(
      formatEncoderBadge([
        { slot_index: 0, encoder_kind: 'Nvenc', display_label: 'NVENC (RTX)' },
        { slot_index: 1, encoder_kind: 'Nvenc', display_label: 'NVENC (RTX)' },
        { slot_index: 2, encoder_kind: 'Nvenc', display_label: 'NVENC (RTX)' },
      ]),
    ).toBe('NVENC ×3');
  });
});

describe('exclusion helpers', () => {
  it('toggleExcludedIndex toggles a single index without mutating input', () => {
    const initial = new Set([2]);
    const added = toggleExcludedIndex(initial, 1);
    expect([...added]).toEqual([2, 1]);
    expect([...initial]).toEqual([2]);

    const removed = toggleExcludedIndex(added, 2);
    expect([...removed]).toEqual([1]);
  });

  it('toggleAllExcludedIndexes skips skip and post_match entries', () => {
    const matches = [
      { index: 1 },
      { index: 2, type_override: 'skip' },
      { index: 3, post_match: true },
      { index: 4 },
    ];
    const deselected = toggleAllExcludedIndexes(new Set([2]), matches, false);
    expect([...deselected].sort()).toEqual([1, 2, 4]);

    const reselected = toggleAllExcludedIndexes(new Set([1, 2, 3, 4]), matches, true);
    expect([...reselected].sort()).toEqual([2, 3]);
  });
});

describe('createInitialMatchStates', () => {
  it('marks skip, post_match, and excluded entries as skipped and others as pending', () => {
    const matches = [
      { index: 1 },
      { index: 2, type_override: 'skip' },
      { index: 3, post_match: true },
      { index: 4 },
    ];
    expect(createInitialMatchStates(matches, new Set([4]))).toEqual({
      1: { status: 'pending', percent: 0 },
      2: { status: 'skipped', percent: 0 },
      3: { status: 'skipped', percent: 0 },
      4: { status: 'skipped', percent: 0 },
    });
  });
});

describe('applyMatchProgressEvent', () => {
  it('handles encoding, done, error, and fallback stages with prior preservation', () => {
    const s1 = applyMatchProgressEvent({}, { match_index: 1, percent: 25, stage: 'encoding' });
    expect(s1[1]).toEqual({
      status: 'running',
      percent: 25,
      error: undefined,
      fallbackNotice: undefined,
    });

    const s2 = applyMatchProgressEvent(s1, {
      match_index: 1,
      percent: 0,
      stage: 'fallback',
      fallback_from: 'h264_nvenc -> libx264',
    });
    expect(s2[1]).toEqual({
      status: 'running',
      percent: 0,
      error: undefined,
      fallbackNotice: 'h264_nvenc -> libx264 失敗、libx264 で再試行',
    });

    const s3 = applyMatchProgressEvent(s2, {
      match_index: 1,
      percent: 0,
      stage: 'fallback',
      message: 'custom fallback',
    });
    expect(s3[1].fallbackNotice).toBe('custom fallback');

    const s4 = applyMatchProgressEvent(s3, {
      match_index: 1,
      percent: 0,
      stage: 'fallback',
    });
    expect(s4[1].fallbackNotice).toBe('GPU encoder 失敗、libx264 で再試行');

    const s5 = applyMatchProgressEvent(s4, {
      match_index: 1,
      percent: 50,
      stage: 'error',
      message: 'ffmpeg failed',
      hint: '再生中のアプリを閉じてください',
    });
    expect(s5[1]).toEqual({
      status: 'error',
      percent: 50,
      error: 'ffmpeg failed',
      errorHint: '再生中のアプリを閉じてください',
      fallbackNotice: 'GPU encoder 失敗、libx264 で再試行',
    });

    const s6 = applyMatchProgressEvent(s5, { match_index: 1, percent: 100, stage: 'done' });
    expect(s6[1]).toEqual({
      status: 'done',
      percent: 100,
      error: 'ffmpeg failed',
      errorHint: '再生中のアプリを閉じてください',
      fallbackNotice: 'GPU encoder 失敗、libx264 で再試行',
    });

    const blankHint = applyMatchProgressEvent(s5, {
      match_index: 1,
      percent: 0,
      stage: 'error',
      message: 'retry failed',
      hint: '   ',
    });
    expect(blankHint[1].errorHint).toBeUndefined();
  });

  it('keeps prior status for unknown stage and initializes missing prior as pending', () => {
    const unknown = applyMatchProgressEvent(
      { 1: { status: 'running', percent: 40, error: 'prev' } },
      { match_index: 1, percent: 45, stage: 'unknown' as 'encoding' },
    );
    expect(unknown[1]).toEqual({
      status: 'running',
      percent: 45,
      error: 'prev',
      errorHint: undefined,
      fallbackNotice: undefined,
    });

    const fresh = applyMatchProgressEvent(
      {},
      { match_index: 2, percent: 5, stage: 'unknown' as 'encoding' },
    );
    expect(fresh[2]).toEqual({
      status: 'pending',
      percent: 5,
      error: undefined,
      errorHint: undefined,
      fallbackNotice: undefined,
    });
  });
});

describe('computeBatchProgressMetrics', () => {
  it('computes counted matches, percentages, elapsedSec, and remainingSec', () => {
    const matches = [
      { index: 1 },
      { index: 2 },
      { index: 3 },
      { index: 4 },
      { index: 5, type_override: 'skip' },
      { index: 6, post_match: true },
      { index: 7 },
    ];
    const matchStates: Record<number, MatchState> = {
      1: { status: 'done', percent: 100 },
      2: { status: 'running', percent: 50 },
      3: { status: 'error', percent: 30 },
    };
    const res = computeBatchProgressMetrics({
      matches,
      excludedIndexes: new Set([7]),
      matchStates,
      startMs: 1000,
      nowMs: 16000,
      running: true,
    });
    expect(res.countedMatches.map((m) => m.index)).toEqual([1, 2, 3, 4]);
    expect(res.doneCount).toBe(1);
    expect(res.errorCount).toBe(1);
    expect(res.overallPercent).toBe(38);
    expect(res.elapsedSec).toBe(15);
    expect(res.remainingSec).toBeCloseTo(25);
  });

  it('handles empty matches, null startMs, zero progress, negative clock delta, and non-running state', () => {
    const empty = computeBatchProgressMetrics({
      matches: [],
      excludedIndexes: new Set(),
      matchStates: {},
      startMs: null,
      nowMs: 5000,
      running: true,
    });
    expect(empty).toEqual({
      countedMatches: [],
      doneCount: 0,
      errorCount: 0,
      overallPercent: 0,
      elapsedSec: null,
      remainingSec: null,
    });

    const zeroProg = computeBatchProgressMetrics({
      matches: [{ index: 1 }],
      excludedIndexes: new Set(),
      matchStates: { 1: { status: 'pending', percent: 0 } },
      startMs: 10000,
      nowMs: 5000,
      running: true,
    });
    expect(zeroProg.elapsedSec).toBe(0);
    expect(zeroProg.remainingSec).toBeNull();

    const stopped = computeBatchProgressMetrics({
      matches: [{ index: 1 }],
      excludedIndexes: new Set(),
      matchStates: { 1: { status: 'done', percent: 100 } },
      startMs: 1000,
      nowMs: 4000,
      running: false,
    });
    expect(stopped.remainingSec).toBeNull();
  });
});

describe('selectBestMinimapProposal', () => {
  const region = { x: 1, y: 2, w: 3, h: 4 };

  it('prefers the current match with a non-null region over higher-confidence others', () => {
    const best = selectBestMinimapProposal(
      [
        { matchIndex: 1, region, confidence: 0.4, scattered: false },
        { matchIndex: 2, region, confidence: 0.9, scattered: false },
      ],
      1,
    );
    expect(best?.matchIndex).toBe(1);
  });

  it('falls back to highest confidence proposal with region, or null if none', () => {
    const best = selectBestMinimapProposal(
      [
        { matchIndex: 1, region: null, confidence: 1.0, scattered: false },
        { matchIndex: 2, region, confidence: 0.3, scattered: false },
        { matchIndex: 3, region, confidence: 0.8, scattered: true },
      ],
      1,
    );
    expect(best?.matchIndex).toBe(3);

    expect(
      selectBestMinimapProposal(
        [{ matchIndex: 1, region: null, confidence: 0.5, scattered: false }],
        1,
      ),
    ).toBeNull();
    expect(selectBestMinimapProposal([], 1)).toBeNull();
  });
});

describe('describeMinimapStartDisabledReason', () => {
  const base = {
    isSample: false,
    sampleReason: 'sample disabled',
    detecting: false,
    region: { x: 0, y: 0, w: 100, h: 100 },
    regionError: null as string | null,
    countedCount: 1,
    running: false,
    cancelling: false,
  };

  it('follows the exact priority order and returns empty string when ready', () => {
    expect(describeMinimapStartDisabledReason(base)).toBe('');
    expect(describeMinimapStartDisabledReason({ ...base, isSample: true })).toBe('sample disabled');
    expect(describeMinimapStartDisabledReason({ ...base, detecting: true })).toBe('自動検出中です');
    expect(describeMinimapStartDisabledReason({ ...base, region: null })).toBe(
      '領域を指定してください',
    );
    expect(describeMinimapStartDisabledReason({ ...base, regionError: 'bad' })).toBe(
      '領域エラー: bad',
    );
    expect(describeMinimapStartDisabledReason({ ...base, countedCount: 0 })).toBe(
      '切り抜き対象が 0 件です',
    );
    expect(describeMinimapStartDisabledReason({ ...base, running: true })).toBe('切り抜き中です');
    expect(describeMinimapStartDisabledReason({ ...base, cancelling: true })).toBe(
      '中断処理中です',
    );
  });
});

describe('computeOverlayDragRect', () => {
  it('normalizes drag coordinates across all 4 drag directions', () => {
    const origin = { left: 10, top: 20 };
    expect(computeOverlayDragRect({ x: 30, y: 50 }, { x: 80, y: 120 }, origin)).toEqual({
      left: 20,
      top: 30,
      width: 50,
      height: 70,
    });
    expect(computeOverlayDragRect({ x: 80, y: 120 }, { x: 30, y: 50 }, origin)).toEqual({
      left: 20,
      top: 30,
      width: 50,
      height: 70,
    });
    expect(computeOverlayDragRect({ x: 80, y: 50 }, { x: 30, y: 120 }, origin)).toEqual({
      left: 20,
      top: 30,
      width: 50,
      height: 70,
    });
    expect(computeOverlayDragRect({ x: 30, y: 120 }, { x: 80, y: 50 }, origin)).toEqual({
      left: 20,
      top: 30,
      width: 50,
      height: 70,
    });
  });
});
