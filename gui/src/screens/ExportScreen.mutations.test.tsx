import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock, listenMock, openDialogMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
  openDialogMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: openDialogMock,
}));

import { ExportScreen } from './ExportScreen';
import { useAppStateStore } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';
import type { Metadata, SystemInfo } from '../types/metadata';
import styles from './ExportScreen.module.css';
import pathStyles from '../styles/path-display.module.css';

type ExportSummary = {
  success: number;
  failure: number;
  skipped: number;
  cancelled: boolean;
};

type ProgressPayload = {
  match_index: number;
  percent: number;
  stage: string;
  message?: string;
  fallback_from?: string;
};

type ProgressHandler = (event: { payload: ProgressPayload }) => void;

let progressHandler: ProgressHandler | null = null;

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

function currentMeta(): Metadata {
  return JSON.parse(
    JSON.stringify(useMetadataStore.getState().metadata),
  ) as Metadata;
}

function withMeta(update: (meta: Metadata) => Metadata): void {
  useMetadataStore.setState({ metadata: update(currentMeta()) as never });
}

function withSystemInfo(systemInfo: SystemInfo | undefined): void {
  useMetadataStore.setState({
    metadata: { ...currentMeta(), system_info: systemInfo } as never,
  });
}

function phase(): string | undefined {
  return screen.getByTestId('export-screen').dataset.phase;
}

function startButton(): HTMLElement {
  return screen.getByRole('button', { name: '書き出し開始' });
}

async function clickStart(user: ReturnType<typeof userEvent.setup>) {
  await user.click(startButton());
}

async function waitForHandler(): Promise<ProgressHandler> {
  await waitFor(() => expect(progressHandler).not.toBeNull());
  return progressHandler as ProgressHandler;
}

function emit(payload: ProgressPayload): void {
  act(() => {
    (progressHandler as ProgressHandler)({ payload });
  });
}

function row(index: number): HTMLElement {
  return screen.getByTestId(`export-row-${index}`);
}

beforeEach(() => {
  invokeMock.mockReset();
  listenMock.mockReset();
  openDialogMock.mockReset();
  invokeMock.mockResolvedValue(undefined);
  progressHandler = null;
  listenMock.mockImplementation(
    async (_name: string, handler: ProgressHandler) => {
      progressHandler = handler;
      return () => undefined;
    },
  );
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample();
  useMetadataStore.setState({ filePath: '/tmp/x/metadata.json' });
  useAppStateStore.getState().navigate('export');
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('ExportScreen mutation gaps: phase UI', () => {
  it('renders the idle screen without any run chrome', () => {
    render(<ExportScreen />);
    expect(phase()).toBe('idle');
    expect(screen.queryAllByRole('alert')).toHaveLength(0);
    expect(screen.queryByText('0 / 9 files')).toBeNull();
    expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();
    expect(
      screen.queryByRole('button', { name: '設定変更して再書き出し' }),
    ).toBeNull();
    expect(
      screen.queryByRole('button', { name: '設定変更して再試行' }),
    ).toBeNull();
    expect(
      screen.queryByRole('button', { name: '✓ 完了 — フォルダを開く' }),
    ).toBeNull();
    expect(
      screen.getByRole('button', { name: '◀ プレビュー' }),
    ).not.toHaveAttribute('title');
    expect(screen.getByRole('button', { name: '参照…' })).not.toHaveAttribute(
      'title',
    );
    expect(startButton()).toHaveTextContent('⬦ 書き出し開始');
    expect(startButton()).toBeEnabled();
  });

  it('shows the running chrome and disables navigation', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);

    expect(phase()).toBe('running');
    const startBtn = startButton();
    expect(startBtn).toBeDisabled();
    expect(startBtn).toHaveAttribute('title', '書き出し中です');
    expect(
      within(startBtn.parentElement as HTMLElement).getByText('書き出し中です'),
    ).toBeInTheDocument();
    expect(startBtn).toHaveTextContent('書き出し中…');

    const back = screen.getByRole('button', { name: '◀ プレビュー' });
    expect(back).toBeDisabled();
    expect(back).toHaveAttribute(
      'title',
      '書き出し中はプレビューに戻れません。先に [中断] してください',
    );

    const pick = screen.getByRole('button', { name: '参照…' });
    expect(pick).toBeDisabled();
    expect(pick).toHaveAttribute(
      'title',
      '書き出し中は出力先を変更できません',
    );
    expect(screen.getByLabelText('output directory')).toBeDisabled();

    expect(screen.getByText('分割・書き出し中')).toBeInTheDocument();
    expect(screen.getByText('0 / 9 files')).toBeInTheDocument();
    expect(screen.getByText('0%').style.marginLeft).toBe('12px');
    const runningFill = document.querySelector(`.${styles.progressFill}`);
    expect([...(runningFill as HTMLElement).classList]).toEqual([
      styles.progressFill,
    ]);
    expect(screen.getByRole('button', { name: '中断' })).toBeInTheDocument();
  });

  it('shows the cancelling chrome and returns to idle on cancel confirmation', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({
      start_export: () => start.promise,
      kill_tracked_processes: () => Promise.resolve(0),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await user.click(screen.getByRole('button', { name: '中断' }));

    expect(phase()).toBe('cancelling');
    expect(screen.getAllByText('中断中…')).toHaveLength(2);
    const startBtn = startButton();
    expect(startBtn).toBeDisabled();
    expect(startBtn).toHaveAttribute('title', '中断処理中です');
    expect(
      within(startBtn.parentElement as HTMLElement).getByText(
        '中断処理中です',
      ),
    ).toBeInTheDocument();
    expect(startBtn).toHaveTextContent('中断中…');

    await act(async () => {
      start.resolve({ success: 0, failure: 0, skipped: 0, cancelled: true });
    });
    await waitFor(() => expect(phase()).toBe('idle'));
    expect(screen.queryByText('中断中…')).toBeNull();
    expect(startButton()).toBeEnabled();
    expect(startButton()).toHaveTextContent('⬦ 書き出し開始');
  });

  it('shows the completed chrome with the done progress fill', async () => {
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 9,
          failure: 0,
          skipped: 0,
          cancelled: false,
        }),
    });
    const { container } = render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('completed'));

    expect(screen.getByText('完了')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '書き出し開始' })).toBeNull();
    expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();

    const fill = container.querySelector(`.${styles.progressFill}`);
    expect(fill).not.toBeNull();
    expect([...(fill as HTMLElement).classList]).toEqual([
      styles.progressFill,
      styles.progressFillDone,
    ]);
    expect((fill as HTMLElement).style.width).toBe('0%');
    expect(screen.queryByText('(0 失敗)')).toBeNull();

    const restart = screen.getByRole('button', {
      name: '設定変更して再書き出し',
    });
    expect(restart).toHaveAttribute(
      'title',
      '同じ metadata を別設定 (出力先 / 命名 / コーデック / 試合選択) で再書き出しします。' +
        '既に出力先に同名ファイルがある場合は ffmpeg `-y` で上書きされます。',
    );
  });

  it('shows the all-failed alert and resets to idle on retry', async () => {
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 0,
          failure: 9,
          skipped: 0,
          cancelled: false,
        }),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('error'));

    expect(screen.getByRole('alert')).toHaveTextContent(
      'すべての試合の書き出しが失敗しました',
    );
    expect(screen.queryByRole('button', { name: '書き出し開始' })).toBeNull();
    const retry = screen.getByRole('button', { name: '設定変更して再試行' });
    expect(retry).toHaveAttribute(
      'title',
      '出力先 / 命名 / コーデック / 試合選択 を変更してから ' +
        '再度書き出しを試行します。',
    );

    await user.click(retry);
    expect(phase()).toBe('idle');
    expect(screen.queryAllByRole('alert')).toHaveLength(0);
    expect(startButton()).toBeInTheDocument();
  });

  it('clears per-row state and folder errors when restarting', async () => {
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 2,
          failure: 0,
          skipped: 0,
          cancelled: false,
        }),
      open_folder_in_explorer: () => Promise.reject(new Error('A')),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitForHandler();
    await waitFor(() => expect(phase()).toBe('completed'));
    emit({ match_index: 1, percent: 100, stage: 'done' });
    expect(within(row(1)).getByText('✓')).toBeInTheDocument();

    await user.click(
      screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }),
    );
    expect(await screen.findByText('A')).toBeInTheDocument();

    await user.click(
      screen.getByRole('button', { name: '設定変更して再書き出し' }),
    );
    expect(phase()).toBe('idle');
    expect(within(row(1)).getByText('○')).toBeInTheDocument();
    expect(row(1).querySelector(`.${styles.listProgress}`)).toBeNull();
    expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();
  });

  it('clears the folder error once the folder opens successfully', async () => {
    let failOpen = true;
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 2,
          failure: 0,
          skipped: 0,
          cancelled: false,
        }),
      open_folder_in_explorer: () =>
        failOpen ? Promise.reject(new Error('A')) : Promise.resolve(undefined),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('completed'));

    const openBtn = screen.getByRole('button', {
      name: '✓ 完了 — フォルダを開く',
    });
    await user.click(openBtn);
    expect(await screen.findByText('A')).toBeInTheDocument();
    failOpen = false;
    await user.click(openBtn);
    await waitFor(() => {
      expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();
    });
  });

  it('does not resurrect the folder error after restarting and exporting again', async () => {
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 2,
          failure: 0,
          skipped: 0,
          cancelled: false,
        }),
      open_folder_in_explorer: () => Promise.reject(new Error('A')),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('completed'));
    await user.click(
      screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }),
    );
    expect(await screen.findByText('A')).toBeInTheDocument();

    await user.click(
      screen.getByRole('button', { name: '設定変更して再書き出し' }),
    );
    expect(phase()).toBe('idle');
    expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('completed'));
    expect(screen.queryByText('フォルダを開けませんでした:')).toBeNull();
  });

  it('counts zero files after deselect all and still completes', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await user.click(
      screen.getByRole('button', { name: 'deselect all matches' }),
    );
    expect(screen.getByText('0 試合を書き出す')).toBeInTheDocument();

    await clickStart(user);
    expect(phase()).toBe('running');
    expect(screen.getByText('0 / 0 files')).toBeInTheDocument();
    expect(screen.getByText('0%')).toBeInTheDocument();

    await act(async () => {
      start.resolve({ success: 0, failure: 0, skipped: 9, cancelled: false });
    });
    await waitFor(() => expect(phase()).toBe('completed'));
  });

  it('disables the minimap CTA when metadata has no matches', async () => {
    withMeta((meta) => ({ ...meta, matches: [] }));
    routeInvoke({
      start_export: () =>
        Promise.resolve({
          success: 0,
          failure: 0,
          skipped: 0,
          cancelled: false,
        }),
    });
    render(<ExportScreen />);
    expect(screen.getByText('0 試合を書き出す')).toBeInTheDocument();
    const user = userEvent.setup();
    await clickStart(user);
    await waitFor(() => expect(phase()).toBe('completed'));
    expect(
      screen.getByRole('button', { name: 'ミニマップ切抜きへ' }),
    ).toBeDisabled();
  });
});

describe('ExportScreen mutation gaps: per-row state', () => {
  function markOf(index: number): HTMLElement {
    const rowEl = row(index);
    const marks = ['○', '●', '✓', '!', '—'];
    for (const mark of marks) {
      const el = within(rowEl).queryByText(mark);
      if (el) return el;
    }
    throw new Error(`no mark found in row ${index}`);
  }

  function barOf(index: number) {
    return row(index).querySelector(`.${styles.listProgress}`);
  }

  function fillOf(index: number) {
    return row(index).querySelector(`.${styles.listProgressFill}`);
  }

  it('shows marks and zero-width bars after starting a run', async () => {
    withMeta((meta) => ({
      ...meta,
      matches: meta.matches.map((m) =>
        m.index === 2 ? { ...m, type_override: 'skip' } : m,
      ),
    }));
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await user.click(screen.getByLabelText('include match 3'));
    await clickStart(user);

    expect(markOf(1)).toHaveTextContent('○');
    expect([...markOf(1).classList]).toEqual([styles.listMark]);
    expect([...row(1).classList]).toEqual([styles.listItem]);
    expect(markOf(2)).toHaveTextContent('—');
    expect(markOf(3)).toHaveTextContent('—');

    for (const index of [1, 2, 3]) {
      expect(barOf(index)).not.toBeNull();
      expect([...(fillOf(index) as HTMLElement).classList]).toEqual([
        styles.listProgressFill,
      ]);
      expect((fillOf(index) as HTMLElement).style.width).toBe('0%');
    }
    expect(screen.getByText('7 試合を書き出す')).toBeInTheDocument();
  });

  it('renders no per-row bars before a run', () => {
    render(<ExportScreen />);
    expect(document.querySelector(`.${styles.listProgress}`)).toBeNull();
  });

  it('reflects encoding, done and error progress events in the rows', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitForHandler();

    emit({ match_index: 1, percent: 50, stage: 'encoding' });
    expect(markOf(1)).toHaveTextContent('●');
    expect((fillOf(1) as HTMLElement).style.width).toBe('50%');
    expect(screen.getByText('6%')).toBeInTheDocument();
    expect(screen.getByText('0 / 9 files')).toBeInTheDocument();

    emit({ match_index: 1, percent: 100, stage: 'done' });
    expect(markOf(1)).toHaveTextContent('✓');
    expect([...markOf(1).classList]).toEqual([
      styles.listMark,
      styles.listMarkDone,
    ]);
    expect([...(fillOf(1) as HTMLElement).classList]).toEqual([
      styles.listProgressFill,
      styles.listProgressFillDone,
    ]);
    expect(screen.getByText('11%')).toBeInTheDocument();
    expect(screen.getByText('1 / 9 files')).toBeInTheDocument();

    emit({
      match_index: 2,
      percent: 40,
      stage: 'error',
      message: 'E'.repeat(130),
    });
    expect(markOf(2)).toHaveTextContent('!');
    expect([...markOf(2).classList]).toEqual([
      styles.listMark,
      styles.listMarkError,
    ]);
    const alert = within(row(2)).getByRole('alert');
    expect(alert.textContent).toBe('E'.repeat(120));
    expect(
      row(2).querySelector(`.${styles.listErrorHint}`),
    ).toBeNull();
    expect(screen.getByText('11%')).toBeInTheDocument();
    expect(screen.getByText('(1 失敗)').style.marginLeft).toBe('8px');
    expect(screen.getByText('(1 失敗)').style.color).toBe('var(--ae-danger)');
  });

  it('keeps the bars only on finished rows while cancelling', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({
      start_export: () => start.promise,
      kill_tracked_processes: () => Promise.resolve(0),
    });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitForHandler();
    emit({ match_index: 1, percent: 100, stage: 'done' });
    emit({ match_index: 2, percent: 40, stage: 'error', message: 'x' });

    await user.click(screen.getByRole('button', { name: '中断' }));
    expect(phase()).toBe('cancelling');
    expect(barOf(1)).not.toBeNull();
    expect(barOf(2)).not.toBeNull();
    expect(barOf(3)).toBeNull();
  });

  it('shows fallback notices with the backend message or a composed template', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitForHandler();

    emit({ match_index: 1, percent: 10, stage: 'encoding' });
    expect(screen.queryByTestId('fallback-notice-1')).toBeNull();

    emit({
      match_index: 1,
      percent: 0,
      stage: 'fallback',
      message: 'NVENC の初期化に失敗したため libx264 で再試行します',
      fallback_from: 'h264_nvenc -> libx264',
    });
    const notice = screen.getByTestId('fallback-notice-1');
    expect(notice.textContent).toBe(
      'NVENC の初期化に失敗したため libx264 で再試行します',
    );
    expect(notice.style.color).toBe('var(--ae-gold-bright)');

    emit({
      match_index: 2,
      percent: 0,
      stage: 'fallback',
      fallback_from: 'h264_nvenc -> libx264',
    });
    expect(screen.getByTestId('fallback-notice-2').textContent).toBe(
      'h264_nvenc -> libx264 失敗、libx264 で再試行',
    );

    emit({ match_index: 3, percent: 0, stage: 'fallback' });
    expect(screen.getByTestId('fallback-notice-3').textContent).toBe(
      'GPU encoder 失敗、libx264 で再試行',
    );
  });

  it('keeps the error mark and message when a later event arrives', async () => {
    const start = deferred<ExportSummary>();
    routeInvoke({ start_export: () => start.promise });
    render(<ExportScreen />);
    const user = userEvent.setup();
    await clickStart(user);
    await waitForHandler();

    emit({ match_index: 1, percent: 0, stage: 'error', message: 'boom' });
    emit({ match_index: 1, percent: 5, stage: 'queued', message: 'other' });
    expect(markOf(1)).toHaveTextContent('!');
    expect(within(row(1)).getByRole('alert').textContent).toBe('boom');
    expect(within(row(1)).queryByText('●')).toBeNull();

    emit({ match_index: 1, percent: 10, stage: 'encoding' });
    expect(markOf(1)).toHaveTextContent('●');
    expect(within(row(1)).queryByRole('alert')).toBeNull();
  });

  it('shows the CLI duration unless the match bounds were edited', () => {
    withMeta((meta) => ({
      ...meta,
      matches: meta.matches.map((m) =>
        m.index === 1 ? { ...m, duration_display: '15m16s' } : m,
      ),
    }));
    const { unmount } = render(<ExportScreen />);
    expect(within(row(1)).getByText('15m16s')).toBeInTheDocument();
    unmount();

    withMeta((meta) => ({
      ...meta,
      matches: meta.matches.map((m) =>
        m.index === 1
          ? { ...m, edited: { start_time: 5, end_time: 605 } }
          : m,
      ),
    }));
    render(<ExportScreen />);
    expect(within(row(1)).getByText('10m00s')).toBeInTheDocument();
  });

  it('shows the sample reason on the per-row checkbox', () => {
    useMetadataStore.setState({ filePath: null });
    render(<ExportScreen />);
    expect(screen.getByLabelText('include match 1')).toHaveAttribute(
      'title',
      'サンプル動画では保存できません',
    );
  });

  it('pins the post-match row mark and class', () => {
    useMetadataStore.setState({
      metadata: {
        ...currentMeta(),
        matches: currentMeta().matches.map((m) =>
          m.index === 2 ? { ...m, post_match: true } : m,
        ),
      } as never,
    });
    render(<ExportScreen />);
    expect([...row(2).classList]).toEqual([
      styles.listItem,
      styles.listItemPostMatch,
    ]);
    expect(within(row(2)).getByText('—')).toBeInTheDocument();
  });
});
