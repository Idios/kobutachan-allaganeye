// #1167: MinimapScreen の mutation テストギャップを補完する (順序表 2 = 2/2)。
//
// 範囲は before 計測の part2 (= 作業チャンク C + D)。1/2 の
// `MinimapScreen.mutations.test.tsx` には追記せず、操作系 (ドラッグ選択・
// フレーム寸法・数値入力・シーク・自動検出・フォルダ選択・listener の
// 登録/解除・ヘッダ/設定) をこのファイルで pin する。
//
// - ドラッグは overlay (`video.nextElementSibling`) の mouse イベントで駆動し、
//   rubber band の inline style と X/Y/W/H 入力 (source px) を観測する。
// - 数値入力 / 自動検出のフレーム寸法分岐は <video> の videoWidth/videoHeight を
//   per-instance で stub して既知サイズ経路を通す。
// - フォルダ選択は `@tauri-apps/plugin-dialog` の open を hoist した mock で駆動する。
import { act, fireEvent, render, screen, waitFor, type RenderResult } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { mockInvoke, mockListen, mockOpen } = vi.hoisted(() => ({
  mockInvoke: vi.fn(),
  mockListen: vi.fn(),
  mockOpen: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => mockListen(...args),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: (...args: unknown[]) => mockOpen(...args),
}));

import pathStyles from '../styles/path-display.module.css';
import { useAppStateStore, type AppScreen } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';
import type { Match, Metadata } from '../types/metadata';

import { MinimapScreen } from './MinimapScreen';
import screenLayout from '../styles/screen-layout.module.css';
import styles from './MinimapScreen.module.css';

/** overlay / video の表示ボックス (960x540)。video は 1920x1080 → scale 0.5。 */
const DISPLAY_RECT = {
  left: 10,
  top: 20,
  width: 960,
  height: 540,
  right: 970,
  bottom: 560,
  x: 10,
  y: 20,
  toJSON: () => ({}),
} as DOMRect;

function sampleMetadata(): Metadata {
  useMetadataStore.getState().loadSample();
  const metadata = useMetadataStore.getState().metadata;
  if (!metadata) throw new Error('sample metadata is missing');
  return metadata;
}

function match(overrides: Partial<Match> & Pick<Match, 'index'>): Match {
  const base: Match = {
    index: overrides.index,
    start_time: 0,
    end_time: 900,
    start_display: '00:00',
    end_display: '15:00',
    duration: 900,
    duration_display: '15m00s',
    type: 'fl_match',
    output_file: `output/match_${String(overrides.index).padStart(3, '0')}.mp4`,
  };
  return { ...base, ...overrides };
}

function boot(
  metadata: Metadata,
  options: { filePath?: string | null; videoPath?: string | null } = {},
): void {
  const filePath = options.filePath === undefined ? 'C:/x/metadata.json' : options.filePath;
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.setState({
    metadata,
    filePath,
    loadedMtimeMs: filePath ? 42 : null,
    dirty: false,
  });
  useAppStateStore.getState().navigate('minimap' as AppScreen);
  if (options.videoPath) {
    useAppStateStore.getState().setSelectedVideoPath(options.videoPath);
  }
}

function renderScreen(options: { metadata?: Metadata; filePath?: string | null } = {}): RenderResult {
  boot(options.metadata ?? sampleMetadata(), options);
  return render(<MinimapScreen />);
}

/** metadata 未ロード (filePath も null) の描画。 */
function renderWithoutMetadata(): RenderResult {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useAppStateStore.getState().navigate('minimap' as AppScreen);
  return render(<MinimapScreen />);
}

/** invoke の既定実装 (register_video は解決、それ以外は null)。 */
function installInvoke(overrides: Record<string, () => Promise<unknown>> = {}): void {
  mockInvoke.mockImplementation((cmd: string) => {
    const override = overrides[cmd];
    if (override) return override();
    if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
    return Promise.resolve(null);
  });
}

function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
} {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function input(label: string): HTMLInputElement {
  return screen.getByLabelText(label) as HTMLInputElement;
}

function startButton(): HTMLElement {
  return screen.getByRole('button', { name: '切抜き開始' });
}

function fillRegion(region = { x: 0, y: 0, w: 300, h: 200 }): void {
  // x / y は region が null のとき value が既に '0' のため no-op (value tracker)。
  fireEvent.change(input('region x'), { target: { value: String(region.x) } });
  fireEvent.change(input('region y'), { target: { value: String(region.y) } });
  fireEvent.change(input('region width'), { target: { value: String(region.w) } });
  fireEvent.change(input('region height'), { target: { value: String(region.h) } });
}

function byClass(className: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`.${className}`);
}

interface MountedVideo {
  video: HTMLVideoElement;
  overlay: HTMLElement;
}

/**
 * <video> の intrinsic size と表示矩形を stub する (jsdom はどちらも 0)。
 * 返る overlay は `video.nextElementSibling` (role / testid を持たない
 * aria-hidden の div。data-testid を足すのはスコープ外)。
 */
async function mountVideo(size = { width: 1920, height: 1080 }): Promise<MountedVideo> {
  const video = (await screen.findByTestId('minimap-video')) as HTMLVideoElement;
  Object.defineProperty(video, 'videoWidth', { value: size.width, configurable: true });
  Object.defineProperty(video, 'videoHeight', { value: size.height, configurable: true });
  vi.spyOn(video, 'getBoundingClientRect').mockReturnValue(DISPLAY_RECT);
  const overlay = video.nextElementSibling as HTMLElement;
  vi.spyOn(overlay, 'getBoundingClientRect').mockReturnValue(DISPLAY_RECT);
  return { video, overlay };
}

/** overlay 内の rubber band (aria-hidden なので class ではなく子要素で取る)。 */
function band(overlay: HTMLElement): HTMLElement | null {
  return overlay.firstElementChild as HTMLElement | null;
}

/** start_minimap を never-resolve にして running フェーズへ入る。 */
async function enterRunning(): Promise<void> {
  installInvoke({ start_minimap: () => new Promise(() => undefined) });
  renderScreen();
  await screen.findByTestId('minimap-video');
  fillRegion();
  fireEvent.click(startButton());
  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.getByTestId('minimap-screen')).toHaveAttribute('data-phase', 'running');
}

/** running から 中断 を押して cancelling フェーズへ入る。 */
async function enterCancelling(): Promise<void> {
  await enterRunning();
  fireEvent.click(screen.getByRole('button', { name: '中断' }));
  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.getByTestId('minimap-screen')).toHaveAttribute('data-phase', 'cancelling');
}

/** React 19 は event handler の throw を window の ErrorEvent に流す。 */
function spyWindowErrors(): { spy: ReturnType<typeof vi.fn>; restore: () => void } {
  const spy = vi.fn();
  window.addEventListener('error', spy);
  return { spy, restore: () => window.removeEventListener('error', spy) };
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockListen.mockReset();
  mockOpen.mockReset();
  mockListen.mockResolvedValue(() => undefined);
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  // reloadFromDisk は clear() では戻らない (action) ので毎回差し替える。
  useMetadataStore.setState({ reloadFromDisk: vi.fn().mockResolvedValue(undefined) });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe('MinimapScreen drag-select and frame size (mutation coverage, #1167 2/2 C)', () => {
  it('draws the rubber band while dragging and commits the region on release', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo();

    // preventDefault される (cancelable な mousedown が false を返す)
    expect(fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 })).toBe(false);
    const initial = band(overlay);
    expect(initial).not.toBeNull();
    expect(initial?.style.left).toBe('100px');
    expect(initial?.style.top).toBe('50px');
    expect(initial?.style.width).toBe('0px');
    expect(initial?.style.height).toBe('0px');

    fireEvent.mouseMove(overlay, { clientX: 310, clientY: 270 });
    const dragged = band(overlay);
    expect(dragged?.style.left).toBe('100px');
    expect(dragged?.style.top).toBe('50px');
    expect(dragged?.style.width).toBe('200px');
    expect(dragged?.style.height).toBe('200px');

    fireEvent.mouseUp(overlay, { clientX: 310, clientY: 270 });

    // 表示 960x540 / source 1920x1080 は同じ 16:9 なので letterbox の補正項は 0 (scale 0.5 の等倍アスペクト)
    expect(input('region x')).toHaveValue(200);
    expect(input('region y')).toHaveValue(100);
    expect(input('region width')).toHaveValue(400);
    expect(input('region height')).toHaveValue(400);
    expect(screen.queryByRole('alert')).toBeNull();
    // 確定後は rubber band を消す
    expect(overlay.childElementCount).toBe(0);

    // drag していない mouseMove では band を描き直さない
    fireEvent.mouseMove(overlay, { clientX: 400, clientY: 400 });
    expect(overlay.childElementCount).toBe(0);
  });

  it('ignores a drag before the metadata is loaded and explains why', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo({ width: 0, height: 0 });

    fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 });
    fireEvent.mouseMove(overlay, { clientX: 310, clientY: 270 });
    fireEvent.mouseUp(overlay, { clientX: 310, clientY: 270 });

    // 寸法未取得なので region は更新されず、X / Y / W / H は初期値 0 のまま
    expect(input('region x')).toHaveValue(0);
    expect(input('region y')).toHaveValue(0);
    expect(input('region width')).toHaveValue(0);
    expect(input('region height')).toHaveValue(0);
    // 非有限値の検証エラーではなく、読み込み待ちの案内として出す
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('status')).toHaveTextContent(
      '動画の読み込みが終わってから範囲を指定してください',
    );
    // 確定後は rubber band を消す
    expect(overlay.childElementCount).toBe(0);
    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    // 非有限値を含む region で start_minimap が呼ばれない (invoke の引数を検証)
    fireEvent.click(startButton());
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'start_minimap')).toBe(false);
  });

  it('applies the next drag once the frame size is known and clears the notice', async () => {
    // start_minimap は never-resolve にして、渡された引数だけを見る
    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    renderScreen();
    const { video, overlay } = await mountVideo({ width: 0, height: 0 });

    fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 });
    fireEvent.mouseUp(overlay, { clientX: 310, clientY: 270 });
    expect(screen.getByRole('status')).toHaveTextContent(
      '動画の読み込みが終わってから範囲を指定してください',
    );

    Object.defineProperty(video, 'videoWidth', { value: 1920, configurable: true });
    Object.defineProperty(video, 'videoHeight', { value: 1080, configurable: true });
    fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 });
    fireEvent.mouseMove(overlay, { clientX: 310, clientY: 270 });
    fireEvent.mouseUp(overlay, { clientX: 310, clientY: 270 });

    expect(input('region x')).toHaveValue(200);
    expect(input('region y')).toHaveValue(100);
    expect(input('region width')).toHaveValue(400);
    expect(input('region height')).toHaveValue(400);
    expect(screen.queryByRole('status')).toBeNull();

    // 寸法取得後のドラッグは有限の region として start_minimap に渡る
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    const startCall = mockInvoke.mock.calls.find(([cmd]) => cmd === 'start_minimap');
    expect(startCall?.[1]).toMatchObject({ req: { region: '200,100,400,400' } });
  });

  it('commits the same region for a reverse-direction drag', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo();

    fireEvent.mouseDown(overlay, { clientX: 310, clientY: 270 });
    fireEvent.mouseMove(overlay, { clientX: 110, clientY: 70 });
    const dragged = band(overlay);
    expect(dragged?.style.left).toBe('100px');
    expect(dragged?.style.top).toBe('50px');
    expect(dragged?.style.width).toBe('200px');
    expect(dragged?.style.height).toBe('200px');

    fireEvent.mouseUp(overlay, { clientX: 110, clientY: 70 });
    expect(input('region x')).toHaveValue(200);
    expect(input('region y')).toHaveValue(100);
    expect(input('region width')).toHaveValue(400);
    expect(input('region height')).toHaveValue(400);
  });

  it('validates a click without movement against the known frame size', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo();

    fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 });
    fireEvent.mouseUp(overlay, { clientX: 110, clientY: 70 });

    expect(screen.getByRole('alert')).toHaveTextContent('幅 (W) は 16px 以上にしてください');
  });

  it('commits the selection on mouseleave as it does on mouseup', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo();

    fireEvent.mouseDown(overlay, { clientX: 110, clientY: 70 });
    fireEvent.mouseMove(overlay, { clientX: 310, clientY: 270 });
    fireEvent.mouseLeave(overlay);

    expect(input('region x')).toHaveValue(200);
    expect(input('region width')).toHaveValue(400);
    expect(overlay.childElementCount).toBe(0);
  });

  it('leaves the region untouched and raises no error for pointer events without a drag', async () => {
    installInvoke();
    renderScreen();
    const { overlay } = await mountVideo();
    const { spy, restore } = spyWindowErrors();
    try {
      fireEvent.mouseLeave(overlay);
      fireEvent.mouseMove(overlay, { clientX: 400, clientY: 400 });

      expect(spy).not.toHaveBeenCalled();
      expect(input('region x')).toHaveValue(0);
      expect(input('region width')).toHaveValue(0);
      expect(overlay.childElementCount).toBe(0);
      // 例外が投げられていないので、確定系の alert も出ない
      expect(screen.queryByRole('alert')).toBeNull();
    } finally {
      restore();
    }
  });

  it('validates the numeric inputs against the known frame size', async () => {
    installInvoke();
    renderScreen();
    await mountVideo();

    fireEvent.change(input('region width'), { target: { value: '100' } });
    fireEvent.change(input('region height'), { target: { value: '100' } });

    fireEvent.change(input('region x'), { target: { value: '1900' } });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'X+W (2000) がフレーム幅 (1920) を超えています',
    );

    fireEvent.change(input('region x'), { target: { value: '100' } });
    expect(screen.queryByRole('alert')).toBeNull();

    fireEvent.change(input('region y'), { target: { value: '1000' } });
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Y+H (1100) がフレーム高さ (1080) を超えています',
    );
  });

  it('treats a cleared numeric field as 0', async () => {
    installInvoke();
    renderScreen();
    await mountVideo();
    fillRegion();

    fireEvent.change(input('region x'), { target: { value: '' } });

    expect(input('region x')).toHaveValue(0);
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('seeks the preview to the midpoint of the selected match', async () => {
    installInvoke();
    renderScreen();
    const { video } = await mountVideo();

    await waitFor(() => expect(video.currentTime).toBeCloseTo(457.75, 3));

    fireEvent.change(screen.getByLabelText('frame match'), { target: { value: '2' } });

    await waitFor(() => expect(video.currentTime).toBeCloseTo(1609.4375, 3));
  });

  it('seeks to the midpoint of the edited bounds of the selected match', async () => {
    installInvoke();
    renderScreen({
      metadata: {
        ...sampleMetadata(),
        matches: [
          match({ index: 1 }),
          match({ index: 2, edited: { start_time: 2100, end_time: 2400 } }),
        ],
      },
    });
    const { video } = await mountVideo();

    await waitFor(() => expect(video.currentTime).toBeCloseTo(450, 3));

    fireEvent.change(screen.getByLabelText('frame match'), { target: { value: '2' } });

    await waitFor(() => expect(video.currentTime).toBeCloseTo(2250, 3));
  });
});

describe('MinimapScreen auto-detect (mutation coverage, #1167 2/2 D)', () => {
  it('sends the exact request and applies the current match proposal', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 200 }, confidence: 0.2, scattered: false },
          { matchIndex: 2, region: { x: 40, y: 50, w: 600, h: 500 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() => expect(input('region x')).toHaveValue(10));
    expect(mockInvoke).toHaveBeenCalledWith('detect_minimap_regions', {
      req: { metadataPath: 'C:/x/metadata.json', excludedIndexes: [] },
    });
    expect(input('region y')).toHaveValue(20);
    expect(input('region width')).toHaveValue(300);
    expect(input('region height')).toHaveValue(200);
  });

  it('ignores a proposal without a region even for the current match', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: null, confidence: 0.9, scattered: false },
          { matchIndex: 2, region: { x: 40, y: 50, w: 600, h: 500 }, confidence: 0.5, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() => expect(input('region x')).toHaveValue(40));
    expect(input('region width')).toHaveValue(600);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('falls back to the highest-confidence proposal when the current match has none', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 2, region: { x: 40, y: 50, w: 600, h: 500 }, confidence: 0.2, scattered: false },
          { matchIndex: 3, region: { x: 60, y: 70, w: 300, h: 200 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() => expect(input('region x')).toHaveValue(60));
    expect(input('region y')).toHaveValue(70);
  });

  it('warns when the chosen region is scattered', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 200 }, confidence: 0.9, scattered: true },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent(
        '警告: 試合中に領域が揺れています。手動で微調整してください。',
      ),
    );
  });

  it('shows no warning when the chosen region is stable', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 200 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    await waitFor(() => expect(input('region x')).toHaveValue(10));

    expect(screen.queryByRole('status')).toBeNull();
  });

  it('reports a failure notice when the detect call rejects', async () => {
    installInvoke({ detect_minimap_regions: () => Promise.reject(new Error('boom')) });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() =>
      expect(screen.getByRole('status')).toHaveTextContent(
        '自動検出に失敗しました: boom',
      ),
    );
  });

  it('validates the applied proposal against the known frame size', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 1900, y: 0, w: 300, h: 200 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));

    await waitFor(() =>
      expect(screen.getByRole('alert')).toHaveTextContent(
        'X+W (2200) がフレーム幅 (1920) を超えています',
      ),
    );
  });

  it('skips validation when the frame width is unknown', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 200 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo({ width: 0, height: 1080 });

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    await waitFor(() => expect(input('region x')).toHaveValue(10));

    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('skips validation when the frame height is unknown', async () => {
    installInvoke({
      detect_minimap_regions: () =>
        Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 200 }, confidence: 0.9, scattered: false },
        ]),
    });
    renderScreen();
    await mountVideo({ width: 1920, height: 0 });

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    await waitFor(() => expect(input('region x')).toHaveValue(10));

    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('shows the pending state and cancels the tracked processes', async () => {
    const detect = deferred<unknown[]>();
    installInvoke({ detect_minimap_regions: () => detect.promise });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(screen.getByText('自動検出中…')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: '中止' }));
    expect(mockInvoke).toHaveBeenCalledWith('kill_tracked_processes');

    await act(async () => {
      detect.resolve([]);
      await Promise.resolve();
    });
    expect(screen.queryByText('自動検出中…')).toBeNull();
  });

  it('clears the previous notice when auto-detect runs again', async () => {
    const first = deferred<unknown[]>();
    const second = deferred<unknown[]>();
    let calls = 0;
    installInvoke({
      detect_minimap_regions: () => (calls++ === 0 ? first.promise : second.promise),
    });
    renderScreen();
    await mountVideo();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    await act(async () => {
      first.resolve([]);
      await Promise.resolve();
    });
    expect(screen.getByRole('status')).toHaveTextContent('自動検出できませんでした');

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('does not call detect without a metadata file path', async () => {
    installInvoke();
    renderWithoutMetadata();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    await act(async () => {
      await Promise.resolve();
    });

    expect(
      mockInvoke.mock.calls.filter((call) => call[0] === 'detect_minimap_regions'),
    ).toHaveLength(0);
  });
});

describe('MinimapScreen folder picker (mutation coverage, #1167 2/2 D)', () => {
  it('strips the extended path prefix and passes the dialog options', async () => {
    mockOpen.mockResolvedValue('\\\\?\\D:\\out');
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    fireEvent.click(screen.getByRole('button', { name: '参照…' }));

    await waitFor(() => expect(input('output directory')).toHaveValue('D:\\out'));
    expect(mockOpen).toHaveBeenCalledWith({ directory: true, multiple: false });
  });

  it('keeps the current output directory when the dialog is cancelled', async () => {
    mockOpen.mockResolvedValue(null);
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    const rejections: unknown[] = [];
    const onRejection = (reason: unknown): void => {
      rejections.push(reason);
    };
    process.on('unhandledRejection', onRejection);
    try {
      fireEvent.click(screen.getByRole('button', { name: '参照…' }));
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });

      expect(input('output directory')).toHaveValue('E:/videos');
      expect(rejections).toHaveLength(0);
    } finally {
      process.off('unhandledRejection', onRejection);
    }
  });

  it('updates the output directory from typed input', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    fireEvent.change(input('output directory'), { target: { value: 'D:/typed' } });

    expect(input('output directory')).toHaveValue('D:/typed');
  });
});

describe('MinimapScreen progress listener lifecycle (mutation coverage, #1167 2/2 D)', () => {
  it('subscribes to minimap-progress and unlistens only on unmount', async () => {
    const unlisten = vi.fn();
    mockListen.mockResolvedValue(unlisten);
    installInvoke();
    const view = renderScreen();
    await screen.findByTestId('minimap-video');

    expect(mockListen).toHaveBeenCalledWith('minimap-progress', expect.any(Function));
    await act(async () => {
      await Promise.resolve();
    });
    expect(unlisten).not.toHaveBeenCalled();

    view.unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it('unlistens when listen resolves after the screen unmounted', async () => {
    const unlisten = vi.fn();
    const pending = deferred<() => void>();
    mockListen.mockImplementation(() => pending.promise);
    installInvoke();
    const view = renderScreen();
    await act(async () => {
      await Promise.resolve();
    });

    view.unmount();
    await act(async () => {
      pending.resolve(unlisten);
      await Promise.resolve();
    });

    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});

describe('MinimapScreen header and settings (mutation coverage, #1167 2/2 D)', () => {
  it('shows the file name and its parent directory in the header', async () => {
    installInvoke();
    boot(sampleMetadata(), { videoPath: 'C:/recordings/clip.mkv' });
    render(<MinimapScreen />);

    expect(byClass(screenLayout.headerFileName)?.textContent).toBe('clip.mkv');
    expect(byClass(pathStyles.pathSecondary)?.textContent).toBe('C:/recordings');
  });

  it('falls back to (video) when the path has no file name', async () => {
    installInvoke();
    boot(sampleMetadata(), { videoPath: 'C:/recordings/' });
    render(<MinimapScreen />);

    expect(byClass(screenLayout.headerFileName)?.textContent).toBe('(video)');
  });

  it('omits the parent directory line for a bare file name', async () => {
    installInvoke();
    boot(sampleMetadata(), { videoPath: 'clip.mkv' });
    render(<MinimapScreen />);

    expect(byClass(screenLayout.headerFileName)?.textContent).toBe('clip.mkv');
    expect(byClass(pathStyles.pathSecondary)).toBeNull();
  });

  it('navigates back to the complete screen', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    fireEvent.click(screen.getByRole('button', { name: '◀ 一覧へ' }));

    expect(useAppStateStore.getState().screen).toBe('complete');
  });

  it('disables the settings inputs in sample mode and explains why', async () => {
    installInvoke();
    renderScreen({ filePath: null });
    await screen.findByTestId('minimap-video');

    expect(input('output directory')).toBeDisabled();
    expect(input('name pattern')).toBeDisabled();
    expect(
      screen.getAllByText('サンプル動画では保存できません').length,
    ).toBeGreaterThanOrEqual(1);
    // 参照… は sample 固有では無効化しない (自動検出は sample で無効)
    expect(screen.getByRole('button', { name: '参照…' })).not.toBeDisabled();
    expect(screen.getByRole('button', { name: '自動検出を試す' })).toBeDisabled();
  });

  it('enables the settings inputs in non-sample idle without a reason', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    expect(input('output directory')).not.toBeDisabled();
    expect(input('output directory')).not.toHaveAttribute('title');
    expect(input('name pattern')).not.toBeDisabled();
    expect(input('name pattern')).not.toHaveAttribute('title');
    const pick = screen.getByRole('button', { name: '参照…' });
    expect(pick).not.toBeDisabled();
    expect(pick).not.toHaveAttribute('title');
  });

  it('disables the settings inputs and the pick button while running', async () => {
    await enterRunning();

    expect(input('output directory')).toBeDisabled();
    expect(input('name pattern')).toBeDisabled();
    const pick = screen.getByRole('button', { name: '参照…' });
    expect(pick).toBeDisabled();
    expect(pick).toHaveAttribute('title', '切り抜き中は出力先を変更できません');
  });

  it('disables the settings inputs while cancelling and keeps the auto-detect button off', async () => {
    await enterCancelling();

    expect(input('output directory')).toBeDisabled();
    expect(input('name pattern')).toBeDisabled();
    expect(screen.getByRole('button', { name: '参照…' })).toBeDisabled();
    expect(screen.getByRole('button', { name: '自動検出を試す' })).toBeDisabled();
  });

  it('shows the name-pattern variable hint verbatim', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    expect(byClass(styles.nameHint)?.textContent).toBe(
      '変数: {idx} {idx:03} {start} {type} {date}',
    );
  });
});
