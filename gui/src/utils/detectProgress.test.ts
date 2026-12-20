import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  MAX_LOG_LINES,
  NO_EXTRAPOLATED_ETA_PHASES,
  PHASE_WINDOWS,
  buildLogText,
  computeEta,
  computeOverallPercent,
  fmtElapsed,
  formatProbeMeta,
  generateRunId,
  selectEta,
} from './detectProgress';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('computeOverallPercent', () => {
  it('returns 0 for unknown phase', () => {
    expect(computeOverallPercent({ phase: 'nonexistent' })).toBe(0);
  });

  it('returns window start when completed/total are absent or total <= 0', () => {
    expect(computeOverallPercent({ phase: 'scan' })).toBe(PHASE_WINDOWS.scan[0]);
    expect(computeOverallPercent({ phase: 'scan', completed: 10 })).toBe(PHASE_WINDOWS.scan[0]);
    expect(computeOverallPercent({ phase: 'scan', total: 10 })).toBe(PHASE_WINDOWS.scan[0]);
    expect(computeOverallPercent({ phase: 'scan', completed: 5, total: 0 })).toBe(
      PHASE_WINDOWS.scan[0],
    );
    expect(computeOverallPercent({ phase: 'scan', completed: 5, total: -1 })).toBe(
      PHASE_WINDOWS.scan[0],
    );
  });

  it('interpolates and clamps within the phase window', () => {
    expect(computeOverallPercent({ phase: 'refine', completed: 5, total: 10 })).toBe(79);
    expect(computeOverallPercent({ phase: 'refine', completed: -5, total: 10 })).toBe(70);
    expect(computeOverallPercent({ phase: 'refine', completed: 50, total: 10 })).toBe(88);
    expect(computeOverallPercent({ phase: 'done', completed: 1, total: 1 })).toBe(100);
  });
});

describe('buildLogText', () => {
  it('formats all phases including fallbacks and throttling', () => {
    expect(buildLogText({ phase: 'start' })).toEqual({ text: 'detect 開始', kind: 'info' });
    expect(
      buildLogText({
        phase: 'probing',
        duration_s: 12.34,
        codec: 'h264',
        width: 1920,
        height: 1080,
        fps: 59.94,
      }),
    ).toEqual({ text: 'probe: duration=12.3s codec=h264 1920x1080@59.94fps', kind: 'info' });
    expect(buildLogText({ phase: 'probing', duration_s: 10, codec: 'hevc' })).toEqual({
      text: 'probe: duration=10.0s codec=hevc ?x?@0.00fps',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'probing' })).toEqual({ text: 'ffprobe 完了', kind: 'info' });

    expect(buildLogText({ phase: 'cache_hit', boundaries: 4 })).toEqual({
      text: 'キャッシュヒット (4 boundaries)',
      kind: 'warn',
    });
    expect(buildLogText({ phase: 'cache_hit' })).toEqual({
      text: 'キャッシュヒット (? boundaries)',
      kind: 'warn',
    });

    expect(buildLogText({ phase: 'chunk_dispatch', chunks: 8 })).toEqual({
      text: 'チャンク分割: 8 個を並列デコード',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'chunk_dispatch' })).toEqual({
      text: 'チャンク分割: ? 個を並列デコード',
      kind: 'info',
    });

    expect(buildLogText({ phase: 'chunk', completed: 2, total: 4 })).toEqual({
      text: 'チャンク完了 2/4',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'chunk', completed: 2 })).toBeNull();
    expect(buildLogText({ phase: 'chunk', total: 4 })).toBeNull();

    expect(buildLogText({ phase: 'scan', completed: 10, total: 100 })).toEqual({
      text: 'Pass 1 scan: 10/100 (10%)',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'scan', completed: 15, total: 100 })).toBeNull();
    expect(buildLogText({ phase: 'scan', completed: 10, total: 0 })).toBeNull();
    expect(buildLogText({ phase: 'scan', completed: 10 })).toBeNull();
    expect(buildLogText({ phase: 'scan', total: 100 })).toBeNull();

    expect(buildLogText({ phase: 'refine', completed: 3, total: 5 })).toEqual({
      text: 'Pass 2 refine: 3/5',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'refine', completed: 3 })).toEqual({
      text: 'Pass 2 refine 開始',
      kind: 'info',
    });

    expect(buildLogText({ phase: 'scorebar', completed: 1, total: 2 })).toEqual({
      text: 'scorebar 分類: 1/2',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'scorebar', total: 2 })).toEqual({
      text: 'scorebar 分類',
      kind: 'info',
    });

    expect(buildLogText({ phase: 'audio' })).toEqual({ text: 'audio Fanfare scan', kind: 'info' });

    expect(buildLogText({ phase: 'indicators', completed: 20, total: 100, eta_s: 65 })).toEqual({
      text: 'KO / ASSIST 走査: 20/100s (20%) · 残り ~01:05',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'indicators', completed: 20, total: 100 })).toEqual({
      text: 'KO / ASSIST 走査: 20/100s (20%)',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'indicators', completed: 25, total: 100 })).toBeNull();
    expect(buildLogText({ phase: 'indicators', completed: 20, total: 0 })).toBeNull();
    expect(buildLogText({ phase: 'indicators', completed: 20 })).toBeNull();

    expect(buildLogText({ phase: 'writing_metadata' })).toEqual({
      text: 'metadata.json 書き込み中…',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'done', matches: 3 })).toEqual({
      text: '完了: 3 matches',
      kind: 'done',
    });
    expect(buildLogText({ phase: 'done' })).toEqual({ text: '完了: ? matches', kind: 'done' });
    expect(buildLogText({ phase: 'error', message: 'boom' })).toEqual({
      text: 'エラー: boom',
      kind: 'error',
    });
    expect(buildLogText({ phase: 'error' })).toEqual({ text: 'エラー: unknown', kind: 'error' });
    expect(buildLogText({ phase: 'other' })).toBeNull();
  });
});

describe('formatProbeMeta', () => {
  it('joins populated probe fields with middle dots', () => {
    expect(
      formatProbeMeta({
        width: 1920,
        height: 1080,
        fps: 60,
        codec: 'h264',
        duration_s: 65,
      }),
    ).toBe('1920x1080 · 60.00fps · h264 · 01:05');
    expect(formatProbeMeta({ width: 1920 })).toBe('');
    expect(formatProbeMeta({ height: 1080 })).toBe('');
    expect(formatProbeMeta({})).toBe('');
  });
});

describe('fmtElapsed and constants', () => {
  it('pads minutes and seconds to 2 digits and exports MAX_LOG_LINES', () => {
    expect(fmtElapsed(0)).toBe('00:00');
    expect(fmtElapsed(65.9)).toBe('01:05');
    expect(MAX_LOG_LINES).toBe(80);
    expect(NO_EXTRAPOLATED_ETA_PHASES.has('indicators')).toBe(true);
  });
});

describe('computeEta and selectEta', () => {
  it('computes linear remaining ETA and returns null when non-positive', () => {
    expect(computeEta(0, 10)).toBeNull();
    expect(computeEta(-5, 10)).toBeNull();
    expect(computeEta(100, 10)).toBeNull();
    expect(computeEta(25, 10)).toBeCloseTo(30);
  });

  it('selects reported ETA, then suppresses no-extrapolated phases, then extrapolates', () => {
    expect(
      selectEta({
        phaseLabel: 'indicators',
        reported: { phase: 'indicators', seconds: 12 },
        progress: 98,
        elapsed: 100,
      }),
    ).toBe(12);
    expect(
      selectEta({
        phaseLabel: 'indicators',
        reported: { phase: 'scan', seconds: 12 },
        progress: 98,
        elapsed: 100,
      }),
    ).toBeNull();
    expect(
      selectEta({
        phaseLabel: 'indicators',
        reported: null,
        progress: 98,
        elapsed: 100,
      }),
    ).toBeNull();
    expect(
      selectEta({
        phaseLabel: 'scan',
        reported: { phase: 'refine', seconds: 9 },
        progress: 50,
        elapsed: 20,
      }),
    ).toBeCloseTo(20);
  });
});

describe('generateRunId', () => {
  it('uses crypto.randomUUID when available', () => {
    vi.stubGlobal('crypto', { randomUUID: () => 'fixed-uuid-1234' });
    expect(generateRunId()).toBe('fixed-uuid-1234');
  });

  it('falls back when crypto is absent, lacks randomUUID, or throws', () => {
    vi.stubGlobal('crypto', undefined);
    expect(generateRunId()).toMatch(/^run-[a-z0-9]+-[a-z0-9]+$/);

    vi.stubGlobal('crypto', {});
    expect(generateRunId()).toMatch(/^run-[a-z0-9]+-[a-z0-9]+$/);

    vi.stubGlobal('crypto', {
      randomUUID: () => {
        throw new Error('denied');
      },
    });
    expect(generateRunId()).toMatch(/^run-[a-z0-9]+-[a-z0-9]+$/);
  });
});
