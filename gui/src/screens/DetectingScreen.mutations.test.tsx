import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock, listenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import {
  DetectingScreen,
  buildLogText,
  computeEta,
  computeOverallPercent,
} from './DetectingScreen';
import { useAppStateStore } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';
import styles from './DetectingScreen.module.css';
import pathStyles from '../styles/path-display.module.css';

type ProgressPayload = {
  phase: string;
  completed?: number;
  total?: number;
  eta_s?: number;
  metadata_path?: string;
  matches?: number;
  message?: string;
  duration_s?: number;
  width?: number;
  height?: number;
  fps?: number;
  codec?: string;
  chunks?: number;
  boundaries?: number;
  run_id?: string;
};

type ProgressHandler = (event: { payload: ProgressPayload }) => void;

let progressHandler: ProgressHandler | null = null;

const SAMPLE_METADATA = {
  schema_version: '1',
  source: 'C:/videos/test.mkv',
  source_duration: 600.0,
  source_duration_display: '10:00',
  source_fps: 60,
  detected_at: '2026-04-27T00:00:00Z',
  detection_params: {
    sample_interval: 1.0,
    blackout_threshold: 15.0,
    min_match_duration: 300.0,
    min_blackout_duration: 3.0,
    no_audio: false,
    use_gpu: null,
    workers: null,
  },
  matches: [
    {
      index: 1,
      start_time: 0,
      end_time: 600,
      start_display: '00:00',
      end_display: '10:00',
      duration: 600,
      duration_display: '10m00s',
      type: 'fl_match',
      output_file: 'match_001.mp4',
    },
  ],
  gaps: [],
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Route invoke calls by command name; unlisted commands resolve undefined. */
function routeInvoke(
  handlers: Record<string, (args?: unknown) => unknown>,
): void {
  invokeMock.mockImplementation((cmd: string, args?: unknown) => {
    const handler = handlers[cmd];
    if (handler) return handler(args);
    return Promise.resolve(undefined);
  });
}

/** start_detect that never resolves keeps the running view mounted. */
const hangingStartDetect = () =>
  new Promise(() => {
    /* never resolves */
  });

function emit(payload: ProgressPayload): void {
  act(() => {
    (progressHandler as ProgressHandler)({ payload });
  });
}

async function waitForHandler(): Promise<ProgressHandler> {
  await waitFor(() => expect(progressHandler).not.toBeNull());
  return progressHandler as ProgressHandler;
}

function phaseRow(name: string): HTMLElement {
  return screen.getByTestId(`phase-row-${name.toLowerCase()}`);
}

function rowPercent(name: string): string {
  const row = phaseRow(name);
  const time = row.querySelector(`.${styles.phaseTime}`);
  return time?.textContent ?? '(missing phaseTime)';
}

function rowSub(name: string): string | null {
  const row = phaseRow(name);
  const sub = row.querySelector(`.${styles.phaseSub}`);
  return sub?.textContent ?? null;
}

function rowName(name: string): HTMLElement {
  const row = phaseRow(name);
  const node = within(row).getByText(name);
  return node;
}

function rowFill(name: string): HTMLElement {
  const row = phaseRow(name);
  const fill = row.querySelector(`.${styles.barFill}`);
  if (fill === null) throw new Error(`no barFill in ${name} row`);
  return fill as HTMLElement;
}

beforeEach(() => {
  invokeMock.mockReset();
  listenMock.mockReset();
  progressHandler = null;

  listenMock.mockImplementation(
    async (channel: string, handler: ProgressHandler) => {
      if (channel === 'detect-progress') {
        progressHandler = handler;
      }
      return () => {
        progressHandler = null;
      };
    },
  );

  routeInvoke({
    start_detect: hangingStartDetect,
    load_metadata: () => Promise.resolve(SAMPLE_METADATA),
    get_metadata_mtime: () => Promise.resolve(0),
    check_backup_exists: () => Promise.resolve(false),
    load_draft: () => Promise.resolve(null),
  });

  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useAppStateStore.getState().navigate('detecting');
  useAppStateStore.getState().setSelectedVideoPath('C:/videos/test.mkv');
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('DetectingScreen mutation gaps: buildLogText', () => {
  it('renders the exact line for start', () => {
    expect(buildLogText({ phase: 'start' })).toEqual({
      text: 'detect 開始',
      kind: 'info',
    });
  });

  it('renders the exact probe line including every measured field', () => {
    expect(
      buildLogText({
        phase: 'probing',
        duration_s: 600,
        codec: 'h264',
        width: 1920,
        height: 1080,
        fps: 60,
      }),
    ).toEqual({
      text: 'probe: duration=600.0s codec=h264 1920x1080@60.00fps',
      kind: 'info',
    });
  });

  it('uses ? placeholders for a probe payload missing a dimension', () => {
    expect(
      buildLogText({
        phase: 'probing',
        duration_s: 600,
        codec: 'h264',
        height: 1080,
      }),
    ).toEqual({
      text: 'probe: duration=600.0s codec=h264 ?x1080@0.00fps',
      kind: 'info',
    });
    expect(
      buildLogText({
        phase: 'probing',
        duration_s: 600,
        codec: 'h264',
        width: 1920,
      }),
    ).toEqual({
      text: 'probe: duration=600.0s codec=h264 1920x?@0.00fps',
      kind: 'info',
    });
  });

  it('falls back to the bare ffprobe line without a duration and codec pair', () => {
    expect(buildLogText({ phase: 'probing', codec: 'h264' })).toEqual({
      text: 'ffprobe 完了',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'probing', duration_s: 600 })).toEqual({
      text: 'ffprobe 完了',
      kind: 'info',
    });
  });

  it('renders the exact cache_hit line', () => {
    expect(buildLogText({ phase: 'cache_hit', boundaries: 9 })).toEqual({
      text: 'キャッシュヒット (9 boundaries)',
      kind: 'warn',
    });
    expect(buildLogText({ phase: 'cache_hit' })).toEqual({
      text: 'キャッシュヒット (? boundaries)',
      kind: 'warn',
    });
  });

  it('renders the exact chunk_dispatch line', () => {
    expect(buildLogText({ phase: 'chunk_dispatch', chunks: 8 })).toEqual({
      text: 'チャンク分割: 8 個を並列デコード',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'chunk_dispatch' })).toEqual({
      text: 'チャンク分割: ? 個を並列デコード',
      kind: 'info',
    });
  });

  it('logs a chunk line only when both counters are present', () => {
    expect(buildLogText({ phase: 'chunk', completed: 3, total: 16 })).toEqual({
      text: 'チャンク完了 3/16',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'chunk', completed: 3 })).toBeNull();
    expect(buildLogText({ phase: 'chunk', total: 16 })).toBeNull();
    expect(buildLogText({ phase: 'chunk' })).toBeNull();
  });

  it('logs refine progress and falls back to the start line', () => {
    expect(
      buildLogText({ phase: 'refine', completed: 1, total: 4 }),
    ).toEqual({ text: 'Pass 2 refine: 1/4', kind: 'info' });
    expect(buildLogText({ phase: 'refine', completed: 1 })).toEqual({
      text: 'Pass 2 refine 開始',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'refine', total: 4 })).toEqual({
      text: 'Pass 2 refine 開始',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'refine' })).toEqual({
      text: 'Pass 2 refine 開始',
      kind: 'info',
    });
  });

  it('logs scorebar progress and falls back to the bare label', () => {
    expect(
      buildLogText({ phase: 'scorebar', completed: 1, total: 4 }),
    ).toEqual({ text: 'scorebar 分類: 1/4', kind: 'info' });
    expect(buildLogText({ phase: 'scorebar', completed: 1 })).toEqual({
      text: 'scorebar 分類',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'scorebar', total: 4 })).toEqual({
      text: 'scorebar 分類',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'scorebar' })).toEqual({
      text: 'scorebar 分類',
      kind: 'info',
    });
  });

  it('skips scan updates unless they land on a 10% milestone', () => {
    expect(buildLogText({ phase: 'scan', completed: 0, total: 0 })).toBeNull();
    // (1 / 200) * 100 === 0.5 exactly, so the strict "< 0.5" must not log.
    expect(buildLogText({ phase: 'scan', completed: 1, total: 200 })).toBeNull();
    expect(buildLogText({ phase: 'scan', completed: 50, total: 500 })).toEqual({
      text: 'Pass 1 scan: 50/500 (10%)',
      kind: 'info',
    });
  });

  it('skips indicators updates unless they land on a 10% milestone', () => {
    expect(
      buildLogText({ phase: 'indicators', completed: 0, total: 0 }),
    ).toBeNull();
    expect(
      buildLogText({ phase: 'indicators', completed: 1, total: 200 }),
    ).toBeNull();
    expect(
      buildLogText({ phase: 'indicators', completed: 550, total: 1000 }),
    ).toBeNull();
  });

  it('renders the exact indicators line with and without a reported ETA', () => {
    expect(
      buildLogText({ phase: 'indicators', completed: 900, total: 1800 }),
    ).toEqual({
      text: 'KO / ASSIST 走査: 900/1800s (50%)',
      kind: 'info',
    });
    expect(
      buildLogText({
        phase: 'indicators',
        completed: 900,
        total: 1800,
        eta_s: 12,
      }),
    ).toEqual({
      text: 'KO / ASSIST 走査: 900/1800s (50%) · 残り ~00:12',
      kind: 'info',
    });
    expect(
      buildLogText({ phase: 'indicators', completed: 1800, total: 1800 }),
    ).toEqual({
      text: 'KO / ASSIST 走査: 1800/1800s (100%)',
      kind: 'info',
    });
  });

  it('renders the exact audio and writing_metadata lines', () => {
    expect(buildLogText({ phase: 'audio' })).toEqual({
      text: 'audio Fanfare scan',
      kind: 'info',
    });
    expect(buildLogText({ phase: 'writing_metadata' })).toEqual({
      text: 'metadata.json 書き込み中…',
      kind: 'info',
    });
  });

  it('renders the exact done line with ? for a missing match count', () => {
    expect(buildLogText({ phase: 'done', matches: 3 })).toEqual({
      text: '完了: 3 matches',
      kind: 'done',
    });
    expect(buildLogText({ phase: 'done' })).toEqual({
      text: '完了: ? matches',
      kind: 'done',
    });
  });

  it('renders the exact error line with an unknown fallback', () => {
    expect(buildLogText({ phase: 'error', message: 'boom' })).toEqual({
      text: 'エラー: boom',
      kind: 'error',
    });
    expect(buildLogText({ phase: 'error' })).toEqual({
      text: 'エラー: unknown',
      kind: 'error',
    });
  });

  it('ignores phases it does not know', () => {
    expect(buildLogText({ phase: 'nope' })).toBeNull();
  });
});

describe('DetectingScreen mutation gaps: phase rows', () => {
  it('starts every row pending at 0% with an empty bar', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    for (const name of ['Detecting', 'Refining', 'Indicators']) {
      expect(rowPercent(name)).toBe('0%');
      expect(rowName(name).className).toBe(
        `${styles.phaseName} ${styles.phaseNamePending}`,
      );
      expect(rowFill(name).className).toBe(styles.barFill);
      expect(rowFill(name).style.width).toBe('0%');
    }
    // Indicators has not started scanning yet.
    expect(rowSub('Indicators')).toBe('wait');
  });

  it('marks Detecting running and shows its own progress during the scan', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'scan', completed: 50, total: 100 });

    // pct1 = 36.5 * 100 / 70 = 52.14 -> 52%
    expect(rowPercent('Detecting')).toBe('52%');
    expect(rowName('Detecting').className).toBe(
      `${styles.phaseName} ${styles.phaseNameRunning}`,
    );
    expect(rowName('Refining').className).toBe(
      `${styles.phaseName} ${styles.phaseNamePending}`,
    );
  });

  it('marks Detecting and Refining done at scorebar completion', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'scorebar', completed: 35, total: 35 });

    for (const name of ['Detecting', 'Refining']) {
      expect(rowPercent(name)).toBe('100%');
      expect(rowName(name).className).toBe(
        `${styles.phaseName} ${styles.phaseNameDone}`,
      );
      expect(rowFill(name).className).toBe(
        `${styles.barFill} ${styles.barFillDone}`,
      );
      expect(rowFill(name).style.width).toBe('100%');
    }
  });

  it('keeps the Indicators row at 0% for a zero-total scan', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'indicators', completed: 0, total: 0 });

    expect(rowPercent('Indicators')).toBe('0%');
    expect(rowSub('Indicators')).toBe('scan');
  });

  it('drives the Indicators row from its own ratio while scanning', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'indicators', completed: 900, total: 1800 });

    expect(rowPercent('Indicators')).toBe('50%');
    expect(rowSub('Indicators')).toBe('scan');
  });

  it('keeps the Indicators row on its own ratio when phases arrive out of order', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    // A zero-total indicators event leaves the scan at 0 (the row must not
    // claim a completed scan). Asserts here must not pin the overall-progress
    // fallback (see #1174); the phase label stays indeterminate for it.
    emit({ phase: 'writing_metadata' });
    emit({ phase: 'indicators', completed: 0, total: 0 });
    expect(rowPercent('Indicators')).toBe('0%');

    emit({ phase: 'indicators', completed: 900, total: 1800 });
    expect(rowPercent('Indicators')).toBe('50%');

    // A later non-indicator phase must not move the KO / ASSIST row.
    emit({ phase: 'audio' });
    expect(rowPercent('Indicators')).toBe('50%');
  });
});

describe('DetectingScreen mutation gaps: computeOverallPercent', () => {
  it('maps a zero total to the window start', () => {
    expect(
      computeOverallPercent({ phase: 'scan', completed: 0, total: 0 }),
    ).toBe(3);
    expect(
      computeOverallPercent({ phase: 'scan', completed: 5, total: 0 }),
    ).toBe(3);
  });
});

describe('DetectingScreen mutation gaps: computeEta', () => {
  it('returns null when nothing has elapsed yet', () => {
    expect(computeEta(50, 0)).toBeNull();
  });
});
