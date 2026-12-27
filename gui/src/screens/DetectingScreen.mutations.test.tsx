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

  it('does not log a milestone for events whose total is not positive', () => {
    // total <= 0 never comes from the CLI, but the guard must stay in place:
    // a negative total would otherwise divide to 100% and log a bogus line.
    expect(buildLogText({ phase: 'scan', completed: -1, total: -1 })).toBeNull();
    expect(
      buildLogText({ phase: 'indicators', completed: -1, total: -1 }),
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

describe('DetectingScreen mutation gaps: live log', () => {
  function logLines(): HTMLElement[] {
    return Array.from(
      screen.getByRole('log').querySelectorAll('[data-kind]'),
    ) as HTMLElement[];
  }

  it('timestamps each line relative to the mount and marks the newest one', async () => {
    const t0 = new Date('2026-12-03T00:00:00Z').getTime();
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(t0);

    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'start' });
    vi.setSystemTime(t0 + 65_000);
    emit({ phase: 'audio' });

    const lines = logLines();
    expect(lines).toHaveLength(2);
    expect(lines[0].textContent).toBe('[00:00] detect 開始');
    expect(lines[1].textContent).toBe('[01:05] audio Fanfare scan');

    const firstTime = lines[0].querySelector(`.${styles.logTime}`);
    expect(firstTime?.textContent).toBe('[00:00]');
    expect(firstTime?.className).toBe(styles.logTime);
    const lastTime = lines[1].querySelector(`.${styles.logTimeActive}`);
    expect(lastTime?.textContent).toBe('[01:05]');
    expect(lastTime?.className).toBe(styles.logTimeActive);
  });

  it('drops the startup placeholder once the first entry arrives', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    expect(screen.getByText(/起動中…/)).toBeInTheDocument();
    emit({ phase: 'start' });
    expect(screen.queryByText(/起動中…/)).toBeNull();
  });

  it('uses the exact kind class for info and done lines', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'start' });
    emit({ phase: 'done', matches: 3 });

    const lines = logLines();
    const infoLine = lines.find((el) => el.getAttribute('data-kind') === 'info');
    const doneLine = lines.find((el) => el.getAttribute('data-kind') === 'done');
    expect(infoLine?.className).toBe(styles.logEntry);
    expect(doneLine?.className).toBe(
      `${styles.logEntry} ${styles.logEntryDone}`,
    );
  });

  it('uses the exact error class for a CLI error folded into cancelled', async () => {
    // The error line is only reachable while the running view stays mounted:
    // a CLI error during cancelling is folded into `cancelled`.
    routeInvoke({
      start_detect: hangingStartDetect,
      kill_tracked_processes: () => new Promise(() => {}),
    });
    render(<DetectingScreen />);
    await waitForHandler();

    act(() => {
      fireEvent.click(screen.getByRole('button', { name: '中断' }));
    });
    emit({ phase: 'error', message: 'cancelled' });

    expect(screen.queryByTestId('detecting-error')).toBeNull();
    const errorLine = logLines().find(
      (el) => el.getAttribute('data-kind') === 'error',
    );
    expect(errorLine?.className).toBe(
      `${styles.logEntry} ${styles.logEntryError}`,
    );
  });

  it('gives every rendered log line a unique key', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      render(<DetectingScreen />);
      await waitForHandler();

      emit({ phase: 'start' });
      emit({ phase: 'probing', duration_s: 600, codec: 'h264' });
      emit({ phase: 'audio' });

      const sameKeyWarnings = errorSpy.mock.calls.filter((args) =>
        args.some(
          (arg) => typeof arg === 'string' && /same key/i.test(arg),
        ),
      );
      expect(sameKeyWarnings).toEqual([]);
      expect(logLines()).toHaveLength(3);
    } finally {
      errorSpy.mockRestore();
    }
  });

  it('keeps only the newest 80 log lines', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    act(() => {
      for (let i = 1; i <= 81; i += 1) {
        (progressHandler as ProgressHandler)({
          payload: { phase: 'chunk', completed: i, total: 100 },
        });
      }
    });

    const lines = logLines();
    expect(lines).toHaveLength(80);
    expect(lines[0].textContent?.endsWith('チャンク完了 2/100')).toBe(true);
    expect(lines[79].textContent?.endsWith('チャンク完了 81/100')).toBe(true);
  });
});

function startDetectCalls(): unknown[][] {
  return invokeMock.mock.calls.filter(([cmd]) => cmd === 'start_detect');
}

function lastStartDetectArgs(): { runId?: string; videoPath?: string } {
  const calls = startDetectCalls();
  return (calls[calls.length - 1]?.[1] ?? {}) as { runId?: string };
}

function progressText(): string | null {
  return document.querySelector(`.${styles.progressNum}`)?.textContent ?? null;
}

describe('DetectingScreen mutation gaps: run lifecycle', () => {
  it('passes the crypto UUID as the run id', async () => {
    const originalRandomUUID = crypto.randomUUID;
    Object.defineProperty(crypto, 'randomUUID', {
      configurable: true,
      value: () => '00000000-0000-4000-8000-000000000000',
    });
    try {
      render(<DetectingScreen />);
      await waitFor(() => expect(startDetectCalls()).toHaveLength(1));
      expect(lastStartDetectArgs().runId).toBe(
        '00000000-0000-4000-8000-000000000000',
      );
    } finally {
      Object.defineProperty(crypto, 'randomUUID', {
        configurable: true,
        value: originalRandomUUID,
      });
    }
  });

  it('falls back to a well-formed run id without crypto.randomUUID', async () => {
    const originalRandomUUID = crypto.randomUUID;
    Object.defineProperty(crypto, 'randomUUID', {
      configurable: true,
      value: undefined,
    });
    try {
      render(<DetectingScreen />);
      await waitFor(() => expect(startDetectCalls()).toHaveLength(1));
      expect(lastStartDetectArgs().runId).toMatch(
        /^run-[0-9a-z]+-[0-9a-z]*$/,
      );
    } finally {
      Object.defineProperty(crypto, 'randomUUID', {
        configurable: true,
        value: originalRandomUUID,
      });
    }
  });

  it('gives a retried run a new id and ignores the stale one', async () => {
    render(<DetectingScreen />);
    await waitForHandler();
    await waitFor(() => expect(startDetectCalls()).toHaveLength(1));
    const runId1 = lastStartDetectArgs().runId;

    emit({ phase: 'error', message: 'boom' });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-error')).toBeInTheDocument();
    });
    act(() => {
      fireEvent.click(screen.getByTestId('detecting-error-retry'));
    });
    await waitFor(() => expect(startDetectCalls()).toHaveLength(2));
    const runId2 = lastStartDetectArgs().runId;
    expect(runId2).not.toBe(runId1);

    emit({ phase: 'probing', run_id: runId1, width: 1280, height: 720 });
    expect(screen.getByTestId('detecting-meta').textContent).toBe(
      'phase: start',
    );
  });

  it('tears down the listener that resolves after a teardown', async () => {
    const unlistenSpy = vi.fn();
    let resolveListen!: (fn: () => void) => void;
    const pendingListen = new Promise<() => void>((res) => {
      resolveListen = res;
    });
    listenMock.mockImplementation(async (channel: string) => {
      if (channel === 'detect-progress') progressHandler = null;
      return pendingListen;
    });

    const { unmount } = render(<DetectingScreen />);
    await waitFor(() => expect(listenMock).toHaveBeenCalled());
    unmount();

    await act(async () => {
      resolveListen(unlistenSpy);
      await Promise.resolve();
    });
    expect(unlistenSpy).toHaveBeenCalledTimes(1);
  });

  it('does not load metadata after the run was torn down', async () => {
    const start = deferred<{ metadata_path: string; matches: number }>();
    routeInvoke({ start_detect: () => start.promise });

    const { unmount } = render(<DetectingScreen />);
    await waitFor(() => expect(startDetectCalls()).toHaveLength(1));
    unmount();

    await act(async () => {
      start.resolve({ metadata_path: 'C:/x/metadata.json', matches: 1 });
      await Promise.resolve();
    });

    expect(
      invokeMock.mock.calls.some(([cmd]) => cmd === 'load_metadata'),
    ).toBe(false);
    expect(useMetadataStore.getState().metadata).toBeNull();
  });

  it('shows 100% while the detected metadata is still loading', async () => {
    const load = deferred<unknown>();
    routeInvoke({
      start_detect: () =>
        Promise.resolve({ metadata_path: 'C:/x/metadata.json', matches: 1 }),
      load_metadata: () => load.promise,
    });

    render(<DetectingScreen />);
    await waitFor(() => {
      expect(
        invokeMock.mock.calls.some(([cmd]) => cmd === 'load_metadata'),
      ).toBe(true);
    });
    expect(progressText()).toBe('100%');
  });

  it('loads the metadata path reported by the CLI', async () => {
    routeInvoke({
      start_detect: () =>
        Promise.resolve({
          metadata_path: 'D:/elsewhere/out/metadata.json',
          matches: 1,
        }),
      load_metadata: () => Promise.resolve(SAMPLE_METADATA),
    });

    render(<DetectingScreen />);
    await waitFor(() => {
      expect(useMetadataStore.getState().filePath).toBe(
        'D:/elsewhere/out/metadata.json',
      );
    });
    expect(
      invokeMock.mock.calls.find(([cmd]) => cmd === 'load_metadata')?.[1],
    ).toEqual({ path: 'D:/elsewhere/out/metadata.json' });
  });

  it('ignores a rejection from the previous run after a retry', async () => {
    const first = deferred<never>();
    let startCount = 0;
    routeInvoke({
      start_detect: () => {
        startCount += 1;
        return startCount === 1 ? first.promise : hangingStartDetect();
      },
    });

    render(<DetectingScreen />);
    await waitForHandler();
    await waitFor(() => expect(startCount).toBe(1));

    emit({ phase: 'error', message: 'boom' });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-error')).toBeInTheDocument();
    });
    act(() => {
      fireEvent.click(screen.getByTestId('detecting-error-retry'));
    });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
    });
    await waitFor(() => expect(startCount).toBe(2));

    await act(async () => {
      first.reject(new Error('late failure'));
      await Promise.resolve();
    });

    expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
    expect(screen.queryByTestId('detecting-error')).toBeNull();
  });

  it('ignores a metadata load that resolves after a retry', async () => {
    const load = deferred<unknown>();
    let startCount = 0;
    routeInvoke({
      start_detect: () => {
        startCount += 1;
        return startCount === 1
          ? Promise.resolve({ metadata_path: 'C:/x/metadata.json', matches: 1 })
          : hangingStartDetect();
      },
      load_metadata: () => load.promise,
    });

    render(<DetectingScreen />);
    await waitFor(() => expect(startCount).toBe(1));
    await waitFor(() => {
      expect(
        invokeMock.mock.calls.some(([cmd]) => cmd === 'load_metadata'),
      ).toBe(true);
    });

    emit({ phase: 'error', message: 'boom' });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-error')).toBeInTheDocument();
    });
    act(() => {
      fireEvent.click(screen.getByTestId('detecting-error-retry'));
    });
    await waitFor(() => expect(startCount).toBe(2));

    await act(async () => {
      load.resolve(SAMPLE_METADATA);
      await Promise.resolve();
    });

    expect(useAppStateStore.getState().screen).toBe('detecting');
  });

  it('ignores a progress event delivered by the previous handler', async () => {
    render(<DetectingScreen />);
    await waitForHandler();
    await waitFor(() => expect(startDetectCalls()).toHaveLength(1));
    const staleHandler = progressHandler as ProgressHandler;

    emit({ phase: 'error', message: 'boom' });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-error')).toBeInTheDocument();
    });
    act(() => {
      fireEvent.click(screen.getByTestId('detecting-error-retry'));
    });
    await waitForHandler();
    await waitFor(() => {
      expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
    });

    act(() => {
      staleHandler({ payload: { phase: 'error', message: 'late' } });
    });

    expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
    expect(screen.queryByTestId('detecting-error')).toBeNull();
  });

  it('falls back to unknown error when an error event carries no message', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'error' });

    await waitFor(() => {
      expect(
        screen.getByTestId('detecting-error-message').textContent,
      ).toBe('unknown error');
    });
  });

  it('never moves the overall bar backwards', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'scan', completed: 50, total: 100 });
    expect(progressText()).toBe('37%');

    // A cache_hit event carries no totals, so its window start is 0%.
    emit({ phase: 'cache_hit', boundaries: 3 });
    expect(progressText()).toBe('37%');
  });

  it('observes and disconnects the log viewport', async () => {
    const observe = vi.fn();
    const disconnect = vi.fn();
    const originalRO = globalThis.ResizeObserver;
    class StubObserver {
      observe = observe;
      unobserve = vi.fn();
      disconnect = disconnect;
    }
    globalThis.ResizeObserver =
      StubObserver as unknown as typeof ResizeObserver;

    try {
      const { unmount } = render(<DetectingScreen />);
      await waitForHandler();
      expect(observe).toHaveBeenCalledWith(screen.getByRole('log'));
      unmount();
      expect(disconnect).toHaveBeenCalledTimes(1);
    } finally {
      globalThis.ResizeObserver = originalRO;
    }
  });

  it('does not let Escape leave the screen after a retry', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'error', message: 'boom' });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-error')).toBeInTheDocument();
    });
    // The keydown listener attaches in the same mount effect as the focus.
    await waitFor(() => {
      expect(document.activeElement).toBe(
        screen.getByTestId('detecting-error-back'),
      );
    });

    act(() => {
      fireEvent.click(screen.getByTestId('detecting-error-retry'));
    });
    await waitFor(() => {
      expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
    });

    act(() => {
      fireEvent.keyDown(window, { key: 'Escape' });
    });
    expect(useAppStateStore.getState().screen).toBe('detecting');
  });

  it('never kills processes on a run that completes normally', async () => {
    routeInvoke({
      start_detect: () =>
        Promise.resolve({ metadata_path: 'C:/x/metadata.json', matches: 1 }),
      load_metadata: () => Promise.resolve(SAMPLE_METADATA),
    });

    render(<DetectingScreen />);
    await waitFor(() => {
      expect(useAppStateStore.getState().screen).toBe('complete');
    });

    expect(
      invokeMock.mock.calls.some(([cmd]) => cmd === 'kill_tracked_processes'),
    ).toBe(false);
  });
});

describe('DetectingScreen mutation gaps: header', () => {
  it('renders the exact probe meta line', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({
      phase: 'probing',
      width: 1920,
      height: 1080,
      fps: 60,
      codec: 'h264',
      duration_s: 7215.371,
    });

    expect(screen.getByTestId('detecting-meta').textContent).toBe(
      '1920x1080 · 60.00fps · h264 · 2:00:15',
    );
  });

  it('omits the resolution unless both dimensions are known', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    emit({ phase: 'probing', width: 1920, codec: 'h264' });
    expect(screen.getByTestId('detecting-meta').textContent).toBe('h264');

    emit({ phase: 'probing', height: 1080, codec: 'h264' });
    expect(screen.getByTestId('detecting-meta').textContent).toBe('h264');
  });

  it('shows the parent directory as its own path line while running', async () => {
    render(<DetectingScreen />);
    await waitForHandler();

    const container = screen.getByTestId('detecting-path');
    expect(within(container).getByText('C:/videos')).toHaveClass(
      pathStyles.pathSecondary,
    );
  });

  it('renders the (video) placeholder without a parent directory in sample mode', async () => {
    useAppStateStore.getState().reset();
    useAppStateStore.getState().navigate('detecting');

    render(<DetectingScreen />);

    const container = screen.getByTestId('detecting-path');
    expect(container).toHaveTextContent('(video)');
    expect(container).toHaveAttribute('title', '');
    expect(container.querySelector(`.${pathStyles.pathSecondary}`)).toBeNull();
  });

  it('shows the parent directory as its own path line in the error view', async () => {
    routeInvoke({
      start_detect: () => Promise.reject(new Error('spawn allaganeye failed')),
    });

    render(<DetectingScreen />);
    const container = await screen.findByTestId('detecting-error-path');
    expect(within(container).getByText('C:/videos')).toHaveClass(
      pathStyles.pathSecondary,
    );
  });

  it('rotates the sigil only while running', async () => {
    routeInvoke({
      start_detect: hangingStartDetect,
      kill_tracked_processes: () => new Promise(() => {}),
    });
    render(<DetectingScreen />);
    await waitForHandler();

    const sigilClass = () =>
      screen
        .getByTestId('detecting-screen')
        .querySelector('svg')
        ?.getAttribute('class') ?? '';
    expect(sigilClass()).toMatch(/rotate/i);

    act(() => {
      fireEvent.click(screen.getByRole('button', { name: '中断' }));
    });
    expect(sigilClass()).not.toMatch(/rotate/i);
  });
});

describe('DetectingScreen mutation gaps: timers and cancelling', () => {
  function useClockTimers(): void {
    // Keep setTimeout real so RTL waitFor keeps polling; fake only the clock.
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] });
  }

  function elapsedText(): string {
    return screen.getByTestId('detect-timing').textContent ?? '';
  }

  it('ticks the elapsed clock once per second', async () => {
    useClockTimers();
    render(<DetectingScreen />);
    await waitForHandler();

    expect(elapsedText()).toContain('経過 00:00');
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(elapsedText()).toContain('経過 00:01');
    act(() => {
      vi.advanceTimersByTime(64_000);
    });
    expect(elapsedText()).toContain('経過 01:05');
  });

  it('freezes the elapsed clock while cancelling', async () => {
    useClockTimers();
    routeInvoke({
      start_detect: hangingStartDetect,
      kill_tracked_processes: () => new Promise(() => {}),
    });
    render(<DetectingScreen />);
    await waitForHandler();

    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(elapsedText()).toContain('経過 00:01');

    act(() => {
      fireEvent.click(screen.getByRole('button', { name: '中断' }));
    });
    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(elapsedText()).toContain('経過 00:01');
  });

  it('disables the cancel button with a reason once cancelling', async () => {
    routeInvoke({
      start_detect: hangingStartDetect,
      kill_tracked_processes: () => new Promise(() => {}),
    });
    render(<DetectingScreen />);
    await waitForHandler();

    const cancelButton = screen.getByRole('button', { name: '中断' });
    expect(cancelButton).not.toBeDisabled();
    expect(cancelButton.hasAttribute('title')).toBe(false);

    act(() => {
      fireEvent.click(cancelButton);
    });

    expect(cancelButton).toBeDisabled();
    expect(cancelButton.getAttribute('title')).toBe('検知実行中のみ中断できます');
  });

  it('waits for kill_tracked_processes to settle before navigating to drop (#1303)', async () => {
    const killDeferred = deferred<void>();
    routeInvoke({
      start_detect: hangingStartDetect,
      kill_tracked_processes: () => killDeferred.promise,
    });
    render(<DetectingScreen />);
    await waitForHandler();

    try {
      act(() => {
        fireEvent.click(screen.getByRole('button', { name: '中断' }));
      });
      await act(async () => {
        await Promise.resolve();
      });
      expect(invokeMock).toHaveBeenCalledWith('kill_tracked_processes');
      expect(useAppStateStore.getState().screen).toBe('detecting');
    } finally {
      await act(async () => {
        killDeferred.resolve(undefined);
        await killDeferred.promise;
      });
    }
    await waitFor(() =>
      expect(useAppStateStore.getState().screen).toBe('drop'),
    );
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
