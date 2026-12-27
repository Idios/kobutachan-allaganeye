/**
 * PreviewScreen mutation-test gap closure (#1167 order-table row 5).
 *
 * Separate from PreviewScreen.test.tsx: these pin the branches the mutation
 * ledger still reported undetected — the sign / modifier / magnitude table of
 * the keyboard nudge, the two thumbnail effects' args / stale-response / clear
 * paths, the OUT and IN seek-sync effects, the debounced brightness overlay,
 * the action-row disabled reasons, the selection-change resync, and the header
 * / restore surfaces. No product code changes.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock, askMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  askMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
  convertFileSrc: (p: string) => `asset://localhost/${p}`,
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  ask: askMock,
}));

import { PreviewScreen } from './PreviewScreen';
import { sampleMetadata } from '../data/sampleMetadata';
import { useAppStateStore } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';
import pathStyles from '../styles/path-display.module.css';
import styles from './PreviewScreen.module.css';

const DEFAULT_URL = 'http://127.0.0.1:0/video/test-token';
const SAMPLE_SOURCE = 'E:/videos/2026-04-08 21-14-05.mkv';

interface Thumb {
  t_seconds: number;
  file_path: string;
}

interface InvokeArgs {
  matchIndex?: number;
  boundaryTSeconds?: number;
  videoPath?: string;
  tStart?: number;
  tEnd?: number;
  path?: string;
  metadata?: unknown;
}

function thumb(t: number, filePath: string): Thumb {
  return { t_seconds: t, file_path: filePath };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function defaultInvoke(cmd: string): Promise<unknown> {
  switch (cmd) {
    case 'register_video':
      return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
    case 'generate_match_thumbnails':
      return Promise.resolve([]);
    case 'check_backup_exists':
      return Promise.resolve(false);
    case 'extract_brightness_window':
      return Promise.resolve({
        samples: Array.from({ length: 60 }, () => 100),
        t_start: 0,
        t_end: 6,
        fps: 10,
      });
    case 'apply_changes':
      return Promise.resolve(1700);
    case 'save_draft':
    case 'clear_draft':
    case 'restore_from_original':
      return Promise.resolve();
    case 'get_metadata_mtime':
      return Promise.resolve(1700);
    case 'load_metadata':
      return Promise.resolve(sampleMetadata);
    case 'load_draft':
      return Promise.resolve(null);
    default:
      return Promise.reject(new Error(`unmocked: ${cmd}`));
  }
}

function enterEditMode() {
  useMetadataStore.setState({ filePath: '/x/metadata.json' });
}

function enterSmallFixture() {
  useMetadataStore.setState({
    filePath: '/x/metadata.json',
    metadata: {
      ...sampleMetadata,
      matches: [
        {
          index: 1,
          start_time: 100,
          end_time: 105,
          start_display: '01:40',
          end_display: '01:45',
          duration: 5,
          duration_display: '0m05s',
          type: 'fl_match',
          output_file: 'm1.mp4',
        },
      ],
    } as never,
  });
  useAppStateStore.getState().selectMatch(1);
}

function enterFpsFixture(fps: number, start: number, end: number) {
  useMetadataStore.setState({
    filePath: '/x/metadata.json',
    metadata: {
      ...sampleMetadata,
      source_fps: fps,
      matches: [
        {
          index: 1,
          start_time: start,
          end_time: end,
          start_display: '',
          end_display: '',
          duration: end - start,
          duration_display: '',
          type: 'fl_match',
          output_file: 'm1.mp4',
        },
      ],
    } as never,
  });
  useAppStateStore.getState().selectMatch(1);
}

const inTc = () =>
  screen.getByLabelText('IN (start) timecode') as HTMLInputElement;
const outTc = () =>
  screen.getByLabelText('OUT (end) timecode') as HTMLInputElement;
const paneIn = () => screen.getByRole('button', { name: /IN \(start\)/ });
const paneOut = () => screen.getByRole('button', { name: /OUT \(end\)/ });
const findVideo = async (label: string) =>
  (await screen.findByLabelText(label)) as HTMLVideoElement;

async function advance(ms: number) {
  await act(async () => {
    vi.advanceTimersByTime(ms);
  });
}

beforeEach(() => {
  invokeMock.mockReset();
  askMock.mockReset();
  invokeMock.mockImplementation(defaultInvoke);
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample();
  useAppStateStore.getState().selectMatch(4);
  useAppStateStore.getState().navigate('preview');
});

afterEach(() => {
  vi.useRealTimers();
});

describe('IN keyboard nudge table (sign / modifier / magnitude)', () => {
  const cases: Array<{ label: string; init: KeyboardEventInit; expected: string }> = [
    { label: 'ArrowRight +1s', init: { key: 'ArrowRight' }, expected: '0:40:39.45' },
    { label: 'ArrowLeft -1s', init: { key: 'ArrowLeft' }, expected: '0:40:37.45' },
    {
      label: 'Shift+ArrowRight +10s',
      init: { key: 'ArrowRight', shiftKey: true },
      expected: '0:40:48.45',
    },
    {
      label: 'Shift+ArrowLeft -10s',
      init: { key: 'ArrowLeft', shiftKey: true },
      expected: '0:40:28.45',
    },
    {
      label: 'Alt+ArrowRight +1 frame',
      init: { key: 'ArrowRight', altKey: true },
      expected: '0:40:38.46',
    },
    {
      label: 'Alt+ArrowLeft -1 frame',
      init: { key: 'ArrowLeft', altKey: true },
      expected: '0:40:38.44',
    },
  ];

  it.each(cases)('$label', ({ init, expected }) => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.keyDown(window, init);
    expect(inTc().value).toBe(expected);
  });

  it('repeated keyboard presses accumulate', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(inTc().value).toBe('0:40:40.45');
  });

  it('repeated Alt+ArrowRight presses accumulate per frame', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.keyDown(window, { key: 'ArrowRight', altKey: true });
    fireEvent.keyDown(window, { key: 'ArrowRight', altKey: true });
    expect(inTc().value).toBe('0:40:38.47');
  });
});

describe('keyboard guards and defaultPrevented', () => {
  it('prevents the default for handled arrow keys and Space', () => {
    enterEditMode();
    render(<PreviewScreen />);
    expect(fireEvent.keyDown(window, { key: 'ArrowRight' })).toBe(false);
    expect(fireEvent.keyDown(window, { key: ' ' })).toBe(false);
  });

  it('ignores keydown originating from a <select>', () => {
    enterEditMode();
    render(<PreviewScreen />);
    const select = screen.getByLabelText('match type');
    fireEvent.keyDown(select, { key: 'ArrowRight' });
    expect(inTc().value).toBe('0:40:38.45');
  });

  it('ignores keydown originating from a <textarea>', () => {
    enterEditMode();
    render(<PreviewScreen />);
    const textarea = document.createElement('textarea');
    document.body.appendChild(textarea);
    try {
      fireEvent.keyDown(textarea, { key: 'ArrowRight' });
      expect(inTc().value).toBe('0:40:38.45');
    } finally {
      textarea.remove();
    }
  });

  it('does not prevent arrows in sample mode (read-only, leave to browser)', () => {
    render(<PreviewScreen />);
    const before = inTc().value;
    expect(fireEvent.keyDown(window, { key: 'ArrowRight' })).toBe(true);
    expect(inTc().value).toBe(before);
  });

  it('removes the window keydown listener on unmount', () => {
    enterEditMode();
    const { unmount } = render(<PreviewScreen />);
    unmount();
    expect(fireEvent.keyDown(window, { key: 'ArrowRight' })).toBe(true);
  });
});

describe('OUT pane editing', () => {
  it('moves OUT by 1s and leaves IN untouched', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    fireEvent.keyDown(window, { key: 'ArrowRight' });
    expect(outTc().value).toBe('1:23:42.15');
    expect(inTc().value).toBe('0:40:38.45');
  });

  it('Alt+ArrowRight steps OUT by one frame', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    fireEvent.keyDown(window, { key: 'ArrowRight', altKey: true });
    expect(outTc().value).toBe('1:23:41.16');
  });
});

describe('mutual clamp uses the current partner boundary', () => {
  it('commitStart clamps against the nudged OUT value', () => {
    enterSmallFixture();
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    fireEvent.click(screen.getByRole('button', { name: 'nudge -1s' })); // OUT -> 104
    fireEvent.click(paneIn());
    fireEvent.click(screen.getByRole('button', { name: 'nudge +10s' }));
    expect(inTc().value).toBe('0:01:43.59');
  });

  it('commitEnd clamps against the nudged IN value', () => {
    enterSmallFixture();
    render(<PreviewScreen />);
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' })); // IN -> 101
    fireEvent.click(paneOut());
    fireEvent.keyDown(window, { key: 'ArrowLeft', shiftKey: true });
    expect(outTc().value).toBe('0:01:41.01');
  });

  it('commitEnd floors at IN + one frame', () => {
    enterSmallFixture();
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    fireEvent.keyDown(window, { key: 'ArrowLeft', shiftKey: true });
    expect(outTc().value).toBe('0:01:40.01');
  });
});

describe('frame step buttons and candidate-frame click', () => {
  it('+1F steps exactly one frame', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1F' }));
    expect(inTc().value).toBe('0:40:38.46');
  });

  it('−1F steps exactly one frame back', () => {
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.click(screen.getByRole('button', { name: 'nudge −1F' }));
    expect(inTc().value).toBe('0:40:38.44');
  });

  it('clicking a FrameStrip candidate frame snaps IN to that frame time', () => {
    enterEditMode();
    render(<PreviewScreen />);
    const frame = screen.getAllByRole('button', { name: /^frame / })[0];
    const expected = (frame.getAttribute('aria-label') ?? '').replace(/^frame /, '');
    fireEvent.click(frame);
    expect(inTc().value).toBe(expected);
    expect(inTc().value).not.toBe('0:40:38.45');
  });

  it('Space plays the OUT pane when it is active', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    const inVideo = await findVideo('IN (start) video');
    const outVideo = await findVideo('OUT (end) video');
    const inPlay = vi.fn().mockResolvedValue(undefined);
    const outPlay = vi.fn().mockResolvedValue(undefined);
    inVideo.play = inPlay;
    outVideo.play = outPlay;
    Object.defineProperty(inVideo, 'paused', { value: true, configurable: true });
    Object.defineProperty(outVideo, 'paused', { value: true, configurable: true });

    fireEvent.click(paneOut());
    fireEvent.keyDown(window, { key: ' ' });

    expect(outPlay).toHaveBeenCalledTimes(1);
    expect(inPlay).not.toHaveBeenCalled();
  });

  it('sample mode: OUT playback does not move the OUT boundary', async () => {
    render(<PreviewScreen />);
    const outVideo = await findVideo('OUT (end) video');
    const before = outTc().value;
    Object.defineProperty(outVideo, 'paused', { value: false, configurable: true });
    Object.defineProperty(outVideo, 'currentTime', {
      value: 5030,
      configurable: true,
    });
    outVideo.dispatchEvent(new Event('timeupdate'));
    await new Promise((r) => setTimeout(r, 20));
    expect(outTc().value).toBe(before);
    expect(useMetadataStore.getState().dirty).toBe(false);
  });
});

describe('selection resync and debounce', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  it('resyncs the name value and placeholder to the new match', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await act(async () => {});
    expect((screen.getByLabelText('match name') as HTMLInputElement).value).toBe(
      'match_004',
    );
    expect(screen.getByLabelText('match name')).toHaveAttribute(
      'placeholder',
      'match_004',
    );

    await act(async () => {
      useAppStateStore.getState().selectMatch(5);
    });

    const name = screen.getByLabelText('match name') as HTMLInputElement;
    expect(name.value).toBe('match_005');
    expect(name).toHaveAttribute('placeholder', 'match_005');
  });

  it('selection change without edits leaves the store clean', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await act(async () => {});
    await act(async () => {
      useAppStateStore.getState().selectMatch(5);
    });
    await advance(250);

    const state = useMetadataStore.getState();
    expect(state.dirty).toBe(false);
    const next = state.metadata!.matches.find((m) => m.index === 5)!;
    expect(next.edited).toBeUndefined();
    expect(next.name).toBeUndefined();
  });

  it('commits a pending name edit to the original match on selection change', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await act(async () => {});
    const name = screen.getByLabelText('match name') as HTMLInputElement;
    fireEvent.change(name, { target: { value: 'edited' } });

    await act(async () => {
      useAppStateStore.getState().selectMatch(5);
    });

    const state = useMetadataStore.getState();
    expect(state.metadata!.matches.find((m) => m.index === 4)!.name).toBe('edited');
    expect(state.metadata!.matches.find((m) => m.index === 5)!.name).toBeUndefined();
  });

  it('a new name edit after a type-change flush still waits the full debounce', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await act(async () => {});
    const name = screen.getByLabelText('match name') as HTMLInputElement;
    fireEvent.change(name, { target: { value: 'first' } });
    await advance(100);

    const select = screen.getByLabelText('match type') as HTMLSelectElement;
    fireEvent.change(select, { target: { value: 'unknown' } });
    fireEvent.change(name, { target: { value: 'second' } });

    await advance(150); // t=250: the new debounce (due t=300) has not fired
    expect(
      useMetadataStore.getState().metadata!.matches.find((m) => m.index === 4)!.name,
    ).toBe('first');

    await advance(100); // t=350
    expect(
      useMetadataStore.getState().metadata!.matches.find((m) => m.index === 4)!.name,
    ).toBe('second');
  });

  it('apply flushes a pending nudge into the apply_changes payload', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await act(async () => {});
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'apply' }));
    });

    expect(invokeMock).toHaveBeenCalledWith(
      'apply_changes',
      expect.objectContaining({
        path: '/x/metadata.json',
        metadata: expect.objectContaining({
          matches: expect.arrayContaining([
            expect.objectContaining({ index: 4, start_time: 2439.75 }),
          ]),
        }),
      }),
    );
  });

  it('confirming back right after an edit asks with the exact warning options', async () => {
    enterEditMode();
    askMock.mockResolvedValue(false);
    render(<PreviewScreen />);
    await act(async () => {});
    const name = screen.getByLabelText('match name') as HTMLInputElement;
    fireEvent.change(name, { target: { value: 'x' } });
    fireEvent.click(screen.getByRole('button', { name: /一覧へ/ }));
    await act(async () => {});

    expect(askMock).toHaveBeenCalledWith(
      expect.stringContaining('未保存の変更'),
      expect.objectContaining({ title: '未保存の変更', kind: 'warning' }),
    );
  });
});

describe('apply button, dirty badge, header path and CTAs', () => {
  it('shows the idle apply label', () => {
    enterEditMode();
    render(<PreviewScreen />);
    expect(screen.getByRole('button', { name: 'apply' }).textContent).toBe('⬦ 適用');
  });

  it('shows the applying label, reason title and disabled state', () => {
    enterEditMode();
    useMetadataStore.setState({ applying: true });
    render(<PreviewScreen />);
    const apply = screen.getByRole('button', { name: 'apply' });
    expect(apply).toBeDisabled();
    expect(apply.textContent).toBe('適用中…');
    expect(apply).toHaveAttribute('title', '適用中…');
  });

  it('renders the dirty badge only when dirty', () => {
    render(<PreviewScreen />);
    expect(screen.queryByText('● 未保存の変更')).toBeNull();
    act(() => {
      useMetadataStore.setState({ dirty: true });
    });
    expect(screen.getByText('● 未保存の変更')).toBeInTheDocument();
  });

  it('renders the export inline hint inside the export button wrapper in sample mode', () => {
    render(<PreviewScreen />);
    const exportBtn = screen.getByRole('button', { name: /書き出し/ });
    expect(exportBtn).toBeDisabled();
    expect(
      within(exportBtn.parentElement!).getByText('サンプル動画では保存できません'),
    ).toBeInTheDocument();
  });

  it("falls back to '(video)' for a path whose basename is empty", () => {
    useAppStateStore.getState().setSelectedVideoPath('E:/videos/');
    render(<PreviewScreen />);
    expect(screen.getByText('(video)')).toBeInTheDocument();
  });

  it('omits the parentDir element for a bare filename', () => {
    useAppStateStore.getState().setSelectedVideoPath('video.mkv');
    const { container } = render(<PreviewScreen />);
    expect(screen.getByText('video.mkv')).toBeInTheDocument();
    expect(container.querySelector(`.${pathStyles.pathSecondary}`)).toBeNull();
  });

  it('reflects the changed value on the match type select', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    const select = screen.getByLabelText('match type') as HTMLSelectElement;
    await userEvent.setup().selectOptions(select, 'unknown');
    expect(select.value).toBe('unknown');
  });

  it('re-activates IN after activating OUT', () => {
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    expect(paneIn().getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(paneIn());
    expect(paneIn().getAttribute('aria-pressed')).toBe('true');
  });

  it('renders the exact keyboard-hint titles on all six step buttons', () => {
    enterEditMode();
    render(<PreviewScreen />);
    const titles: Record<string, string> = {
      'nudge -10s': '-10s (Shift + ←)',
      'nudge -1s': '-1s (←)',
      'nudge −1F': '−1F (Alt + ←)',
      'nudge +1F': '+1F (Alt + →)',
      'nudge +1s': '+1s (→)',
      'nudge +10s': '+10s (Shift + →)',
    };
    for (const [name, title] of Object.entries(titles)) {
      expect(screen.getByRole('button', { name }).getAttribute('title')).toBe(title);
    }
  });
});

describe('IN / OUT video seek sync', () => {
  it('OUT follows the end boundary on mount and after a nudge', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    const outVideo = await findVideo('OUT (end) video');
    await waitFor(() => expect(outVideo.currentTime).toBeCloseTo(5021.25, 3));

    fireEvent.click(paneOut());
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));
    await waitFor(() => expect(outVideo.currentTime).toBeCloseTo(5022.25, 3));
  });

  it('OUT does not re-seek when it is already at the boundary', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    const outVideo = await findVideo('OUT (end) video');
    await waitFor(() => expect(outVideo.currentTime).toBeCloseTo(5021.25, 3));

    let ct = 0;
    const setSpy = vi.fn((value: number) => {
      ct = value;
    });
    Object.defineProperty(outVideo, 'currentTime', {
      configurable: true,
      get: () => ct,
      set: setSpy,
    });
    ct = 5022.25;
    setSpy.mockClear();

    fireEvent.click(paneOut());
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' })); // endT -> 5022.25 == ct
    expect(setSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' })); // endT -> 5023.25
    expect(setSpy).toHaveBeenCalledWith(5023.25);
  });

  it('OUT skips a seek whose distance is exactly 0.001s (120fps endT = 1/120)', async () => {
    enterFpsFixture(120, 0, 10);
    render(<PreviewScreen />);
    const outVideo = await findVideo('OUT (end) video');
    // Wait for the mount/videoUrl effect to settle before replacing currentTime.
    await waitFor(() => expect(outVideo.currentTime).toBeCloseTo(10, 3));

    let ct = 0;
    const setSpy = vi.fn((value: number) => {
      ct = value;
    });
    Object.defineProperty(outVideo, 'currentTime', {
      configurable: true,
      get: () => ct,
      set: setSpy,
    });
    ct = 0.007333333333333333;
    setSpy.mockClear();

    // Clamp OUT down to startT + 1/fps = 1/120; |ct - endT| is exactly 0.001.
    fireEvent.change(outTc(), { target: { value: '0:00:00.000' } });
    expect(outVideo.currentTime).toBe(0.007333333333333333);
    expect(setSpy).not.toHaveBeenCalled();
  });

  it('IN does not seek when it is already at the start boundary', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    const inVideo = await findVideo('IN (start) video');
    await waitFor(() => expect(inVideo.currentTime).toBeCloseTo(2438.75, 3));

    let ct = 0;
    const setSpy = vi.fn((value: number) => {
      ct = value;
    });
    Object.defineProperty(inVideo, 'currentTime', {
      configurable: true,
      get: () => ct,
      set: setSpy,
    });
    ct = 2439.75;
    setSpy.mockClear();

    fireEvent.keyDown(window, { key: 'ArrowRight' }); // startT -> 2439.75 == ct
    expect(setSpy).not.toHaveBeenCalled();

    fireEvent.keyDown(window, { key: 'ArrowRight' }); // startT -> 2440.75
    expect(setSpy).toHaveBeenCalledWith(2440.75);
  });

  it('IN skips a seek whose distance is exactly 0.001s (startT = 0.001)', async () => {
    enterFpsFixture(60, 0.001, 10);
    render(<PreviewScreen />);
    const inVideo = await findVideo('IN (start) video');
    await new Promise((r) => setTimeout(r, 20));
    expect(inVideo.currentTime).toBe(0);
  });

  it('consumes a queued seek when register_video fails', async () => {
    enterEditMode();
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.reject(new Error('video busted'));
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      return defaultInvoke(cmd);
    });
    useAppStateStore.getState().setPendingSeekSeconds(37.5);
    render(<PreviewScreen />);
    await screen.findAllByRole('alert');
    await waitFor(() =>
      expect(useAppStateStore.getState().pendingSeekSeconds).toBeNull(),
    );
  });
});

describe('thumbnail requests (IN / OUT)', () => {
  it('requests both boundaries with the exact arguments', async () => {
    enterEditMode();
    render(<PreviewScreen />);
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith('generate_match_thumbnails', {
        videoPath: SAMPLE_SOURCE,
        matchIndex: 4,
        boundaryTSeconds: 2438.75,
        windowSeconds: 3,
        count: 12,
      }),
    );
    expect(invokeMock).toHaveBeenCalledWith('generate_match_thumbnails', {
      videoPath: SAMPLE_SOURCE,
      matchIndex: 4,
      boundaryTSeconds: 5021.25,
      windowSeconds: 3,
      count: 12,
    });
  });

  it('does not request thumbnails when register_video fails', async () => {
    enterEditMode();
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.reject(new Error('video busted'));
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      return defaultInvoke(cmd);
    });
    render(<PreviewScreen />);
    await screen.findAllByRole('alert');
    await new Promise((r) => setTimeout(r, 20));
    const thumbCalls = invokeMock.mock.calls.filter(
      (c) => c[0] === 'generate_match_thumbnails',
    );
    expect(thumbCalls).toHaveLength(0);
  });

  it('renders the active pane thumbnail and switches to OUT', async () => {
    enterEditMode();
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.boundaryTSeconds === 2438.75)
          return Promise.resolve([thumb(2438.75, 'C:/cache/in.webp')]);
        if (args.boundaryTSeconds === 5021.25)
          return Promise.resolve([thumb(5021.25, 'C:/cache/out.webp')]);
        return Promise.resolve([]);
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    const imgs = () =>
      Array.from(container.querySelectorAll('[data-testid="frame-strip"] img'));

    await waitFor(() => {
      expect(imgs().length).toBeGreaterThan(0);
      imgs().forEach((i) =>
        expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/in.webp'),
      );
    });

    fireEvent.click(paneOut());
    await waitFor(() => {
      expect(imgs().length).toBeGreaterThan(0);
      imgs().forEach((i) =>
        expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/out.webp'),
      );
    });
  });

  it('clears IN thumbnails when a refetch after a nudge fails', async () => {
    enterEditMode();
    let inCalls = 0;
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.boundaryTSeconds === 2438.75 && inCalls++ === 0) {
          return Promise.resolve([thumb(2438.75, 'C:/cache/in.webp')]);
        }
        return Promise.reject(new Error('thumb fail'));
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    await waitFor(() =>
      expect(
        container.querySelectorAll('[data-testid="frame-strip"] img').length,
      ).toBeGreaterThan(0),
    );

    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));
    await waitFor(
      () =>
        expect(
          container.querySelectorAll('[data-testid="frame-strip"] img').length,
        ).toBe(0),
      { timeout: 2500 },
    );
  });

  it('clears OUT thumbnails when a refetch after an OUT nudge fails', async () => {
    enterEditMode();
    let outCalls = 0;
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.boundaryTSeconds === 5021.25 && outCalls++ === 0) {
          return Promise.resolve([thumb(5021.25, 'C:/cache/out.webp')]);
        }
        return Promise.reject(new Error('thumb fail'));
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    fireEvent.click(paneOut());
    await waitFor(() =>
      expect(
        container.querySelectorAll('[data-testid="frame-strip"] img').length,
      ).toBeGreaterThan(0),
    );

    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));
    await waitFor(
      () =>
        expect(
          container.querySelectorAll('[data-testid="frame-strip"] img').length,
        ).toBe(0),
      { timeout: 2500 },
    );
  });

  it('ignores a stale IN response after the match changes', async () => {
    enterEditMode();
    const d4 = deferred<Thumb[]>();
    const d5 = deferred<Thumb[]>();
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.matchIndex === 4 && args.boundaryTSeconds === 2438.75)
          return d4.promise;
        if (args.matchIndex === 5 && args.boundaryTSeconds === 5021.5)
          return d5.promise;
        return Promise.resolve([]);
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    const imgs = () =>
      Array.from(container.querySelectorAll('[data-testid="frame-strip"] img'));

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 4, boundaryTSeconds: 2438.75 }),
      ),
    );
    act(() => {
      useAppStateStore.getState().selectMatch(5);
    });
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 5 }),
      ),
    );

    await act(async () => {
      d5.resolve([thumb(5021.5, 'C:/cache/m5.webp')]);
    });
    await waitFor(() => {
      expect(imgs().length).toBeGreaterThan(0);
      imgs().forEach((i) =>
        expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/m5.webp'),
      );
    });

    await act(async () => {
      d4.resolve([thumb(2438.75, 'C:/cache/m4.webp')]);
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(imgs().length).toBeGreaterThan(0);
    imgs().forEach((i) =>
      expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/m5.webp'),
    );
  });

  it('ignores a stale IN rejection after the match changes', async () => {
    enterEditMode();
    const d4 = deferred<Thumb[]>();
    const d5 = deferred<Thumb[]>();
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.matchIndex === 4 && args.boundaryTSeconds === 2438.75)
          return d4.promise;
        if (args.matchIndex === 5 && args.boundaryTSeconds === 5021.5)
          return d5.promise;
        return Promise.resolve([]);
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    const imgs = () =>
      Array.from(container.querySelectorAll('[data-testid="frame-strip"] img'));

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 4, boundaryTSeconds: 2438.75 }),
      ),
    );
    act(() => {
      useAppStateStore.getState().selectMatch(5);
    });
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 5 }),
      ),
    );
    await act(async () => {
      d5.resolve([thumb(5021.5, 'C:/cache/m5.webp')]);
    });
    await waitFor(() => expect(imgs().length).toBeGreaterThan(0));

    await act(async () => {
      d4.reject(new Error('stale fail'));
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(imgs().length).toBeGreaterThan(0);
    imgs().forEach((i) =>
      expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/m5.webp'),
    );
  });

  it('ignores a stale OUT response after the match changes', async () => {
    enterEditMode();
    const d4 = deferred<Thumb[]>();
    const d5 = deferred<Thumb[]>();
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.matchIndex === 4 && args.boundaryTSeconds === 5021.25)
          return d4.promise;
        if (args.matchIndex === 5 && args.boundaryTSeconds === 5910)
          return d5.promise;
        return Promise.resolve([]);
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    fireEvent.click(paneOut());
    const imgs = () =>
      Array.from(container.querySelectorAll('[data-testid="frame-strip"] img'));

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 4, boundaryTSeconds: 5021.25 }),
      ),
    );
    act(() => {
      useAppStateStore.getState().selectMatch(5);
    });
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 5, boundaryTSeconds: 5910 }),
      ),
    );
    await act(async () => {
      d5.resolve([thumb(5910, 'C:/cache/out5.webp')]);
    });
    await waitFor(() => {
      expect(imgs().length).toBeGreaterThan(0);
      imgs().forEach((i) =>
        expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/out5.webp'),
      );
    });

    await act(async () => {
      d4.resolve([thumb(5021.25, 'C:/cache/out4.webp')]);
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(imgs().length).toBeGreaterThan(0);
    imgs().forEach((i) =>
      expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/out5.webp'),
    );
  });

  it('ignores a stale OUT rejection after the match changes', async () => {
    enterEditMode();
    const d4 = deferred<Thumb[]>();
    const d5 = deferred<Thumb[]>();
    invokeMock.mockImplementation((cmd: string, args: InvokeArgs = {}) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') {
        if (args.matchIndex === 4 && args.boundaryTSeconds === 5021.25)
          return d4.promise;
        if (args.matchIndex === 5 && args.boundaryTSeconds === 5910)
          return d5.promise;
        return Promise.resolve([]);
      }
      return defaultInvoke(cmd);
    });
    const { container } = render(<PreviewScreen />);
    fireEvent.click(paneOut());
    const imgs = () =>
      Array.from(container.querySelectorAll('[data-testid="frame-strip"] img'));

    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 4, boundaryTSeconds: 5021.25 }),
      ),
    );
    act(() => {
      useAppStateStore.getState().selectMatch(5);
    });
    await waitFor(() =>
      expect(invokeMock).toHaveBeenCalledWith(
        'generate_match_thumbnails',
        expect.objectContaining({ matchIndex: 5, boundaryTSeconds: 5910 }),
      ),
    );
    await act(async () => {
      d5.resolve([thumb(5910, 'C:/cache/out5.webp')]);
    });
    await waitFor(() => expect(imgs().length).toBeGreaterThan(0));

    await act(async () => {
      d4.reject(new Error('stale fail'));
    });
    await new Promise((r) => setTimeout(r, 20));
    expect(imgs().length).toBeGreaterThan(0);
    imgs().forEach((i) =>
      expect(i).toHaveAttribute('src', 'asset://localhost/C:/cache/out5.webp'),
    );
  });
});

describe('brightness overlay', () => {
  it('renders no overlayError element when the overlay loads', async () => {
    vi.useFakeTimers();
    enterEditMode();
    const { container } = render(<PreviewScreen />);
    await advance(200);
    expect(
      screen.getByTestId('frame-strip-brightness-overlay'),
    ).toBeInTheDocument();
    expect(container.querySelector(`.${styles.overlayError}`)).toBeNull();
  });

  it('uses the metadata blackout threshold for the overlay bands', async () => {
    vi.useFakeTimers();
    enterEditMode();
    useMetadataStore.setState({
      metadata: {
        ...useMetadataStore.getState().metadata!,
        detection_params: {
          ...useMetadataStore.getState().metadata!.detection_params,
          blackout_threshold: 40,
        },
      } as never,
    });
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window')
        return Promise.resolve({
          samples: Array.from({ length: 60 }, () => 30),
          t_start: 2435.75,
          t_end: 2441.75,
          fps: 10,
        });
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    render(<PreviewScreen />);
    await advance(200);
    expect(
      screen.getByTestId('frame-strip-brightness-overlay'),
    ).toBeInTheDocument();
    expect(screen.getAllByTestId('blackout-band').length).toBeGreaterThan(0);
  });

  it('clears the old overlay immediately on a nudge and re-centres the next fetch', async () => {
    vi.useFakeTimers();
    enterEditMode();
    render(<PreviewScreen />);
    await advance(200);
    expect(
      screen.getByTestId('frame-strip-brightness-overlay'),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));
    expect(screen.queryByTestId('frame-strip-brightness-overlay')).toBeNull();

    await advance(200);
    expect(invokeMock).toHaveBeenCalledWith(
      'extract_brightness_window',
      expect.objectContaining({ tStart: 2436.75, tEnd: 2442.75 }),
    );
  });

  it('clears a previous brightness diagnostic immediately on a nudge', async () => {
    vi.useFakeTimers();
    enterEditMode();
    let first = true;
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window') {
        if (first) {
          first = false;
          return Promise.reject({
            code: 'subprocess.spawn_failed',
            message: 'ffmpeg spawn failed: ENOENT',
            hint: 'h',
          });
        }
        return new Promise(() => {});
      }
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    render(<PreviewScreen />);
    await advance(200);
    expect(screen.getByText(/ffmpeg spawn failed/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));
    expect(screen.queryByText(/ffmpeg spawn failed/)).toBeNull();
  });

  it('coalesces rapid nudges into a single brightness fetch', async () => {
    vi.useFakeTimers();
    enterEditMode();
    const extract = vi.fn(() =>
      Promise.resolve({ samples: [100], t_start: 0, t_end: 1, fps: 10 }),
    );
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window') return extract();
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    render(<PreviewScreen />);
    await advance(100);
    fireEvent.click(screen.getByRole('button', { name: 'nudge +1s' }));

    await advance(100); // t=200: the mount timer must have been cleared
    expect(extract).toHaveBeenCalledTimes(0);

    await advance(100); // t=300: the coalesced timer fires once
    expect(extract).toHaveBeenCalledTimes(1);
  });

  it('does not fetch brightness after unmount inside the debounce window', async () => {
    vi.useFakeTimers();
    enterEditMode();
    const extract = vi.fn(() =>
      Promise.resolve({ samples: [100], t_start: 0, t_end: 1, fps: 10 }),
    );
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window') return extract();
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    const { unmount } = render(<PreviewScreen />);
    await advance(100);
    unmount();
    await advance(300);
    expect(extract).not.toHaveBeenCalled();
  });

  it('does not fetch brightness when no match is selected', async () => {
    vi.useFakeTimers();
    enterEditMode();
    useAppStateStore.getState().selectMatch(99);
    const extract = vi.fn(() =>
      Promise.resolve({ samples: [100], t_start: 0, t_end: 1, fps: 10 }),
    );
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window') return extract();
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    render(<PreviewScreen />);
    await advance(300);
    expect(screen.getByText('No match selected.')).toBeInTheDocument();
    expect(extract).not.toHaveBeenCalled();
  });

  it('does not fetch brightness when there is no video source', async () => {
    vi.useFakeTimers();
    useMetadataStore.setState({
      filePath: '/x/metadata.json',
      metadata: { ...sampleMetadata, source: undefined } as never,
    });
    useAppStateStore.getState().selectMatch(4);
    const extract = vi.fn(() =>
      Promise.resolve({ samples: [100], t_start: 0, t_end: 1, fps: 10 }),
    );
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'register_video')
        return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
      if (cmd === 'generate_match_thumbnails') return Promise.resolve([]);
      if (cmd === 'check_backup_exists') return Promise.resolve(false);
      if (cmd === 'extract_brightness_window') return extract();
      return Promise.reject(new Error(`unmocked: ${cmd}`));
    });
    render(<PreviewScreen />);
    await advance(300);
    expect(extract).not.toHaveBeenCalled();
  });

  it('fetches the brightness window around the OUT boundary when OUT is active', async () => {
    vi.useFakeTimers();
    enterEditMode();
    render(<PreviewScreen />);
    fireEvent.click(paneOut());
    await advance(200);
    expect(invokeMock).toHaveBeenCalledWith(
      'extract_brightness_window',
      { videoPath: SAMPLE_SOURCE, tStart: 5018.25, tEnd: 5024.25, fps: 10.0 },
    );
  });
});

describe('restore button', () => {
  it('navigates to complete after a successful restore', async () => {
    useMetadataStore.setState({ filePath: '/x/metadata.json', hasBackup: true });
    invokeMock.mockImplementation((cmd: string) => {
      switch (cmd) {
        case 'register_video':
          return Promise.resolve({ url: DEFAULT_URL, token: 'test-token' });
        case 'generate_match_thumbnails':
          return Promise.resolve([]);
        case 'extract_brightness_window':
          return Promise.resolve({ samples: [100], t_start: 0, t_end: 1, fps: 10 });
        case 'check_backup_exists':
          return Promise.resolve(true);
        case 'restore_from_original':
          return Promise.resolve();
        case 'get_metadata_mtime':
          return Promise.resolve(1700);
        case 'load_metadata':
          return Promise.resolve(sampleMetadata);
        case 'load_draft':
          return Promise.resolve(null);
        default:
          return Promise.reject(new Error(`unmocked: ${cmd}`));
      }
    });
    askMock.mockResolvedValue(true);
    render(<PreviewScreen />);

    const restore = await screen.findByRole('button', { name: '元に戻す' });
    await act(async () => {
      fireEvent.click(restore);
    });
    await waitFor(() =>
      expect(useAppStateStore.getState().screen).toBe('complete'),
    );
  });
});

describe('discardEdits await ordering (#1303)', () => {
  it('waits for discardEdits to settle before navigating back to complete', async () => {
    enterEditMode();
    const origDiscard = useMetadataStore.getState().discardEdits;
    const pending = deferred<void>();
    let settled = false;
    const discardMock = vi.fn(() => pending.promise);
    useMetadataStore.setState({ dirty: true, discardEdits: discardMock });
    askMock.mockResolvedValue(true);

    try {
      render(<PreviewScreen />);
      fireEvent.click(screen.getByRole('button', { name: '◀ 一覧へ' }));

      await waitFor(() => expect(discardMock).toHaveBeenCalledTimes(1));
      await act(async () => {
        await Promise.resolve();
      });
      expect(useAppStateStore.getState().screen).toBe('preview');

      settled = true;
      await act(async () => {
        pending.resolve(undefined);
        await pending.promise;
      });
      await waitFor(() =>
        expect(useAppStateStore.getState().screen).toBe('complete'),
      );
    } finally {
      if (!settled) {
        await act(async () => {
          pending.resolve(undefined);
          await pending.promise;
        });
      }
      useMetadataStore.setState({ discardEdits: origDiscard });
    }
  });
});
