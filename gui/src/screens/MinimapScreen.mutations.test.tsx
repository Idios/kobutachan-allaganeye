// #1167: MinimapScreen の mutation テストギャップを補完する (順序表 1 = 1/2)。
//
// 範囲は before 計測の part1 (= 作業チャンク A + B)。既存 `MinimapScreen.test.tsx`
// は骨格しか押さえていないため、ここでは**観測できる振る舞い**を直接 pin する:
//   - 実行フェーズの行列 (idle / running / cancelling / completed / error) と表示
//   - 開始ボタンの disabled と title (無効理由) の全分岐
//   - 経過 / 残り時間 (fake timer)
//   - invoke の引数 (start_minimap / open_folder_in_explorer / kill_tracked_processes)
//   - 完了 / 中断 / 再切り抜き / 再試行 の遷移と表示
//   - 試合一覧の行表示 (mark / class / duration / name / post_match) と選択
//   - minimap-progress の反映 (encoding / done / error / fallback / stray)
//
// 2/2 (part2) は `MinimapScreen.interactions.mutations.test.tsx` 側。
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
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

import { useAppStateStore, type AppScreen } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';
import type { Match, Metadata } from '../types/metadata';

import { MinimapScreen } from './MinimapScreen';
import styles from './MinimapScreen.module.css';

type Stage = 'encoding' | 'done' | 'error' | 'fallback';

interface ProgressPayload {
  match_index: number;
  percent: number;
  stage: Stage;
  message?: string;
  hint?: string;
  fallback_from?: string;
}

type ProgressHandler = (event: { payload: ProgressPayload }) => void;

let progressHandler: ProgressHandler | null = null;

const SAMPLE_PATTERN = '{idx:03}_{type}_{start}_minimap.mp4';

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
  options: { filePath?: string | null; dirty?: boolean } = {},
): void {
  const filePath = options.filePath === undefined ? 'C:/x/metadata.json' : options.filePath;
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.setState({
    metadata,
    filePath,
    loadedMtimeMs: filePath ? 42 : null,
    dirty: options.dirty === true,
  });
  useAppStateStore.getState().navigate('minimap' as AppScreen);
}

function renderScreen(options: { metadata?: Metadata; filePath?: string | null } = {}): void {
  boot(options.metadata ?? sampleMetadata(), options);
  render(<MinimapScreen />);
}

/** metadata 未ロード (DropScreen 直後など) の描画。 */
function renderWithoutMetadata(): void {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useAppStateStore.getState().navigate('minimap' as AppScreen);
  render(<MinimapScreen />);
}

/** skip / post_match / edited / 既存 name が混在した一覧用の fixture。 */
function mixedMetadata(): Metadata {
  const base = sampleMetadata();
  return {
    ...base,
    matches: [
      match({ index: 1 }),
      match({ index: 2, type_override: 'skip' }),
      match({ index: 3, post_match: true }),
      match({ index: 4, edited: { start_time: 10, end_time: 210 } }),
      match({ index: 5, duration_display: '9m99s' }),
    ],
  };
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

/** listen を捕まえて、テストから progress event を投げられるようにする。 */
function captureProgress(): void {
  progressHandler = null;
  mockListen.mockImplementation(async (_name: string, handler: unknown) => {
    progressHandler = handler as ProgressHandler;
    return () => undefined;
  });
}

function hasCapturedProgress(): boolean {
  return progressHandler !== null;
}

async function emitProgress(payload: ProgressPayload): Promise<void> {
  await act(async () => {
    progressHandler?.({ payload });
  });
}

function fillRegion(region: { x: number; y: number; w: number; h: number } = { x: 0, y: 0, w: 300, h: 200 }): void {
  fireEvent.change(screen.getByLabelText('region x'), { target: { value: String(region.x) } });
  fireEvent.change(screen.getByLabelText('region y'), { target: { value: String(region.y) } });
  fireEvent.change(screen.getByLabelText('region width'), { target: { value: String(region.w) } });
  fireEvent.change(screen.getByLabelText('region height'), { target: { value: String(region.h) } });
}

function byClass(className: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`.${className}`);
}

function progressBoxText(): string {
  return byClass(styles.progressBox)?.textContent ?? '';
}

function progressFill(): HTMLElement | null {
  return byClass(styles.progressFill);
}

function progressErrorSpan(): HTMLElement | null {
  const box = byClass(styles.progressBox);
  if (!box) return null;
  return (
    Array.from(box.querySelectorAll('span')).find((s) =>
      /^\(\d+ 失敗\)$/.test(s.textContent ?? ''),
    ) ?? null
  );
}

function progressPercentSpan(): HTMLElement | null {
  const box = byClass(styles.progressBox);
  if (!box) return null;
  return (
    Array.from(box.querySelectorAll('span')).find((s) =>
      /^\d+%$/.test(s.textContent ?? ''),
    ) ?? null
  );
}

function screenRoot(): HTMLElement {
  return screen.getByTestId('minimap-screen');
}

function startButton(): HTMLElement {
  return screen.getByRole('button', { name: '切抜き開始' });
}

function row(index: number): HTMLElement {
  return screen.getByTestId(`minimap-row-${index}`);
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
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockListen.mockReset();
  mockOpen.mockReset();
  mockListen.mockResolvedValue(() => undefined);
  progressHandler = null;
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  // reloadFromDisk は clear() では戻らない (action) ので毎回差し替える。
  useMetadataStore.setState({ reloadFromDisk: vi.fn().mockResolvedValue(undefined) });
});

afterEach(() => {
  vi.useRealTimers();
});

describe('MinimapScreen phase UI (mutation coverage, #1167 1/2 A)', () => {
  it('starts idle: no progress box and the start button explains why it is disabled', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
    expect(byClass(styles.progressBox)).toBeNull();
    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    expect(startButton()).toHaveAttribute('title', '領域を指定してください');
    // inlineHint: 理由は可視テキストでも出る
    expect(screen.getAllByText('領域を指定してください').length).toBeGreaterThanOrEqual(1);
  });

  it('enables the start button without a title once a valid region is set', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    expect(startButton()).not.toHaveAttribute('aria-disabled');
    expect(startButton()).not.toHaveAttribute('title');
  });

  it('disables start in sample mode and explains why', async () => {
    installInvoke();
    renderScreen({ filePath: null });
    await screen.findByTestId('minimap-video');
    fillRegion();

    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    expect(startButton()).toHaveAttribute('title', 'サンプル動画では保存できません');
  });

  it('reports a region error as the disabled reason', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion({ x: 0, y: 0, w: 8, h: 200 });

    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    expect(startButton()).toHaveAttribute(
      'title',
      '領域エラー: 幅 (W) は 16px 以上にしてください',
    );
    expect(screen.getByRole('alert')).toHaveTextContent('幅 (W) は 16px 以上にしてください');
  });

  it('disables start when no match is eligible', async () => {
    installInvoke();
    const metadata = sampleMetadata();
    renderScreen({
      metadata: {
        ...metadata,
        matches: metadata.matches.map((m) => ({ ...m, type_override: 'skip' as const })),
      },
    });
    await screen.findByTestId('minimap-video');
    fillRegion();

    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    expect(startButton()).toHaveAttribute('title', '切り抜き対象が 0 件です');
    expect(screen.getByText(/切り抜き一覧 ⸱ 0 ファイル/)).toBeInTheDocument();
  });

  it('disables start while auto-detect is running, then re-enables it', async () => {
    const detect = deferred<unknown[]>();
    installInvoke({ detect_minimap_regions: () => detect.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(startButton()).toHaveAttribute('title', '自動検出中です');
    expect(screen.getByText('自動検出中…')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '中止' })).toBeInTheDocument();

    await act(async () => {
      detect.resolve([]);
      await Promise.resolve();
    });
    await waitFor(() => expect(startButton()).not.toHaveAttribute('aria-disabled'));
    expect(screen.queryByText('自動検出中…')).toBeNull();
    expect(screen.getByRole('status')).toHaveTextContent('自動検出できませんでした');
  });

  it('sends the exact start_minimap request and completes', async () => {
    captureProgress();
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(startButton());
    expect(mockInvoke).toHaveBeenCalledWith('start_minimap', {
      req: {
        metadataPath: 'C:/x/metadata.json',
        region: '0,0,300,200',
        outputDir: 'E:/videos',
        namePattern: SAMPLE_PATTERN,
        excludedIndexes: [],
        expectedMtimeMs: 42,
        overwrite: false,
      },
    });

    await act(async () => {
      await Promise.resolve();
    });
    // producer は result ごとに done event を出してから summary を返す。
    // summary だけ success:1 にして 0/9 0% を表明すると、実在しない組合せを固定する。
    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });

    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'completed');
    expect(progressBoxText()).toContain('完了');
    expect(progressBoxText()).toContain('1 / 9 files');
    expect(progressBoxText()).toContain('11%');
    // 失敗 0 件では「(0 失敗)」を出さない
    expect(progressBoxText()).not.toContain('失敗');
    // 完了時は fill に Done class が付く
    expect(progressFill()).toHaveClass(styles.progressFillDone);
    expect(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '再切り抜き' })).toBeInTheDocument();
    // 完了後は開始ボタンが消える (completed では描画しない)
    expect(screen.queryByRole('button', { name: '切抜き開始' })).toBeNull();
  });

  it('treats a summary with only failures as an error and offers a retry', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 0, failure: 2, skipped: 0, cancelled: false });
      await Promise.resolve();
    });

    expect(screenRoot()).toHaveAttribute('data-phase', 'error');
    // #1182: 失敗理由の文言は固定しない (部分一致だけ)
    expect(screen.getByRole('alert')).toHaveTextContent('切り抜きが失敗しました');
    expect(screen.getByRole('button', { name: '再試行' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '✓ 完了 — フォルダを開く' })).toBeNull();
  });

  it('shows the failure UI when start_minimap rejects without a conflict', async () => {
    installInvoke({
      start_minimap: () => Promise.reject({ code: 'subprocess.parse_failed', message: 'x' }),
    });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());

    await waitFor(() => expect(screenRoot()).toHaveAttribute('data-phase', 'error'));
    expect(screen.getByRole('alert')).toHaveTextContent('切り抜きが失敗しました');
    expect(screen.queryByTestId('conflict-modal')).toBeNull();
  });

  it('opens the conflict modal on state.mtime_conflict and retries with overwrite', async () => {
    const first = deferred<never>();
    installInvoke({ start_minimap: () => first.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(startButton());
    await act(async () => {
      first.reject({ code: 'state.mtime_conflict', message: 'changed' });
      await Promise.resolve();
    });

    expect(screen.getByTestId('conflict-modal')).toBeInTheDocument();
    // running → idle に戻るので開始ボタンが再度有効
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
    expect(startButton()).not.toHaveAttribute('aria-disabled');

    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    fireEvent.click(screen.getByRole('button', { name: '上書きして再実行' }));

    expect(screen.queryByTestId('conflict-modal')).toBeNull();
    expect(mockInvoke).toHaveBeenCalledWith('start_minimap', {
      req: {
        metadataPath: 'C:/x/metadata.json',
        region: '0,0,300,200',
        outputDir: 'E:/videos',
        namePattern: SAMPLE_PATTERN,
        excludedIndexes: [],
        expectedMtimeMs: undefined,
        overwrite: true,
      },
    });
  });

  it('closes the conflict modal with Escape', async () => {
    const first = deferred<never>();
    installInvoke({ start_minimap: () => first.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      first.reject({ code: 'state.mtime_conflict', message: 'changed' });
      await Promise.resolve();
    });
    expect(screen.getByTestId('conflict-modal')).toBeInTheDocument();

    fireEvent.keyDown(document, { key: 'Escape' });
    expect(screen.queryByTestId('conflict-modal')).toBeNull();
  });

  it('blocks start when there are unsaved edits and tells the user', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    useMetadataStore.setState({ dirty: true });

    fireEvent.click(startButton());

    expect(await screen.findByText(/未保存の変更があります/)).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith('start_minimap', expect.anything());
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
  });

  it('maps encoding / done / error / fallback progress events onto the rows', async () => {
    captureProgress();
    await enterRunning();
    expect(screenRoot()).toHaveAttribute('data-phase', 'running');
    expect(hasCapturedProgress()).toBe(true);
    // running 中のラベルと無効理由
    expect(progressBoxText()).toContain('切り抜き中');
    expect(startButton()).toHaveAttribute('title', '切り抜き中です');
    // まだ Done class は付かない
    expect(progressFill()).not.toHaveClass(styles.progressFillDone);

    await emitProgress({ match_index: 1, percent: 40, stage: 'encoding' });
    expect(progressBoxText()).toContain('0 / 9 files');
    expect(progressBoxText()).toContain('4%');
    expect(progressFill()?.style.width).toBe('4%');
    expect(progressPercentSpan()?.style.marginLeft).toBe('12px');
    expect(row(1).textContent).toContain('●');
    // 行のバーも部分進捗を反映する (未知 stage のテストから percent 表明を移した)
    expect(
      row(1).querySelector<HTMLElement>(`.${styles.listProgressFill}`)?.style.width,
    ).toBe('40%');

    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    expect(progressBoxText()).toContain('1 / 9 files');
    expect(progressBoxText()).toContain('11%');
    expect(row(1).textContent).toContain('✓');
    const doneFill = row(1).querySelector<HTMLElement>(`.${styles.listProgressFill}`);
    expect(doneFill?.style.width).toBe('100%');

    const longError = `${'x'.repeat(200)}`;
    // producer は error を percent 0 で emit するが、ここは意図的に 100 を渡す。
    // running 分岐の percent 加算 (MinimapScreen.tsx:510) を殺すには非ゼロが必要
    // (percent 0 ではどの status でも合計が変わらず、mutant を検知できない)。
    await emitProgress({
      match_index: 2,
      percent: 100,
      stage: 'error',
      message: longError,
      hint: '書き出し先を確認してください',
    });
    expect(progressBoxText()).toContain('(1 失敗)');
    expect(progressErrorSpan()?.style.marginLeft).toBe('8px');
    expect(progressErrorSpan()?.style.color).toBe('var(--ae-danger)');
    // 一覧のエラー本文は 120 文字に切る (hint は別 span で併記する)
    const errorText = row(2).querySelector<HTMLElement>(`.${styles.listError}`);
    expect(errorText?.firstChild?.textContent).toBe(longError.slice(0, 120));
    expect(errorText?.textContent).toContain(' 💡 書き出し先を確認してください');
    expect(screen.getByTestId('minimap-row-error-hint-2')).toHaveTextContent(
      '書き出し先を確認してください',
    );
    // 続く error イベントで hint が空白なら、前回のヒントを残さずに消す。
    await emitProgress({
      match_index: 2,
      percent: 0,
      stage: 'error',
      message: 'second error',
      hint: '   ',
    });
    expect(screen.queryByTestId('minimap-row-error-hint-2')).not.toBeInTheDocument();
    // リトライで encoding に戻ったらエラー表示を隠す。
    await emitProgress({ match_index: 2, percent: 10, stage: 'encoding' });
    expect(row(2).querySelector(`.${styles.listError}`)).toBeNull();

    await emitProgress({ match_index: 3, percent: 0, stage: 'fallback' });
    expect(screen.getByTestId('minimap-fallback-notice-3')).toHaveTextContent(
      'GPU encoder 失敗、libx264 で再試行',
    );
    expect(screen.getByTestId('minimap-fallback-notice-3')).toHaveAttribute(
      'style',
      expect.stringContaining('var(--ae-gold-bright)'),
    );
  });

  it('keeps a done row done when a progress event has an unknown stage', async () => {
    captureProgress();
    await enterRunning();

    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('✓');

    // IPC 境界の stage は Rust 側では String (lib.rs の ExportProgress) なので、
    // 未知の値が届いても既知の 4 段階に一致しない限り行の状態を巻き戻さない。
    // `fallback` 分岐を無条件 true にする変異は done → running に倒れて落ちる。
    // percent はここで表明しない (terminal event 後の上書きは producer が作れない値)。
    await emitProgress({ match_index: 1, percent: 50, stage: 'unknown' as unknown as Stage });

    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('✓');
    expect(row(1).querySelector(`.${styles.listMark}`)).toHaveClass(styles.listMarkDone);
    expect(row(1).querySelector(`.${styles.listProgressFill}`)).toHaveClass(
      styles.listProgressFillDone,
    );
  });

  it('keeps an error message when a progress event has an unknown stage', async () => {
    captureProgress();
    await enterRunning();

    await emitProgress({ match_index: 1, percent: 100, stage: 'error', message: 'boom' });
    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('!');
    expect(row(1).querySelector(`.${styles.listError}`)?.textContent).toBe('boom');

    // 未知 stage は status も error 本文も変えない。`error` 判定を無条件 true に
    // する変異は p.message (undefined) で既存の本文を消してしまい、ここで落ちる。
    await emitProgress({ match_index: 1, percent: 60, stage: 'unknown' as unknown as Stage });

    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('!');
    expect(row(1).querySelector(`.${styles.listError}`)?.textContent).toBe('boom');
  });

  it('drops stray progress events for post_match rows and warns once', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    captureProgress();
    const metadata = sampleMetadata();
    renderScreen({
      metadata: {
        ...metadata,
        matches: metadata.matches.map((m) =>
          m.index === 2 ? { ...m, post_match: true } : m,
        ),
      },
    });
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });

    await emitProgress({ match_index: 2, percent: 100, stage: 'done' });
    await emitProgress({ match_index: 2, percent: 100, stage: 'done' });
    expect(warn).toHaveBeenCalledTimes(1);
    expect(warn).toHaveBeenCalledWith(
      '[minimap] dropped stray minimap-progress event for post_match match',
      2,
    );
    // post_match の行は '—' のまま (done にしない)
    expect(row(2).textContent).toContain('—');
    warn.mockRestore();
  });

  it('shows 0 / 0 files and 0% after deselecting every match on the completed screen', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 9, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'completed');
    expect(progressBoxText()).toContain('9 files');

    fireEvent.click(screen.getByRole('button', { name: 'deselect all matches' }));
    expect(screen.getByText(/切り抜き一覧 ⸱ 0 ファイル/)).toBeInTheDocument();
    expect(progressBoxText()).toContain('0 / 0 files');
    // 分母 0 でも NaN にせず 0% を出す
    expect(progressBoxText()).toContain('0%');
    expect(progressBoxText()).not.toContain('NaN');
  });

  it('ticks elapsed every second and freezes it after completion', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    captureProgress();
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-01-01T00:00:00Z'));
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    // 1 件目が 40% の時点: 進捗 0.4 件分。10 秒で 0.4 件 → 残り 8.6 件は 215 秒
    await emitProgress({ match_index: 1, percent: 40, stage: 'encoding' });
    expect(progressBoxText()).toContain('経過 00:00');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });
    expect(progressBoxText()).toContain('経過 00:10');
    expect(progressBoxText()).toContain('残り 03:35');

    // 完了した瞬間に残りは 8 件 × 10 秒 = 80 秒になる
    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    expect(progressBoxText()).toContain('残り 01:20');

    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });
    expect(progressBoxText()).toContain('経過 00:10');
  });

  it('shows an em dash for the remaining time before any progress arrives', async () => {
    captureProgress();
    await enterRunning();
    expect(progressBoxText()).toContain('経過 00:00');
    expect(progressBoxText()).toContain('残り —');
  });

  it('cancels a running crop and returns to idle when the summary is cancelled', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'running');

    fireEvent.click(screen.getByRole('button', { name: '中断' }));
    expect(screenRoot()).toHaveAttribute('data-phase', 'cancelling');
    expect(mockInvoke).toHaveBeenCalledWith('kill_tracked_processes');
    expect(progressBoxText()).toContain('中断中…');
    // cancelling の無効理由 (running と取り違えないこと)
    expect(startButton()).toHaveAttribute('title', '中断処理中です');

    await act(async () => {
      run.resolve({ success: 0, failure: 0, skipped: 0, cancelled: true });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
    expect(screen.getByTestId('minimap-cancel-note')).toHaveTextContent(
      '.part.mp4',
    );
  });

  it('opens the output folder from the completion button', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 2, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });

    installInvoke();
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    expect(mockInvoke).toHaveBeenCalledWith('open_folder_in_explorer', { path: 'E:/videos' });
  });

  it('shows the open-folder hint and plain Error text (ae-eval6 gui-flows-04)', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });

    installInvoke({
      open_folder_in_explorer: () =>
        Promise.reject({
          code: 'io.path_too_long',
          message: 'パスが長すぎます',
          hint: '短くしてください',
        }),
    });
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    expect(await screen.findByText('パスが長すぎます（短くしてください）')).toBeInTheDocument();

    installInvoke({
      open_folder_in_explorer: () => Promise.reject(new Error('plain boom')),
    });
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    expect(await screen.findByText('Error: plain boom')).toBeInTheDocument();
  });

  it('surfaces the open-folder error and clears it on restart', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });

    installInvoke({
      open_folder_in_explorer: () =>
        Promise.reject({ code: 'state.io', message: 'explorer failed' }),
    });
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    expect(await screen.findByText('explorer failed')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: '再切り抜き' }));
    expect(screen.queryByText('explorer failed')).toBeNull();
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
  });

  it('resets the row marks when retrying after an error', async () => {
    captureProgress();
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    expect(row(1).textContent).toContain('✓');

    await emitProgress({ match_index: 2, percent: 100, stage: 'error', message: 'boom' });

    // producer が result を出した後に summary 無しで落ちる経路 (Rust の
    // subprocess.exit_failed) を再現する。summary success:0 + done event の
    // 組合せは producer が作れないため固定しない。
    await act(async () => {
      run.reject({ code: 'subprocess.exit_failed', message: 'python crashed' });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'error');

    // error フェーズでは done / error 行のバーが残る (running|completed ではない)
    expect(row(1).querySelector(`.${styles.listProgressFill}`)).not.toBeNull();
    expect(row(2).querySelector(`.${styles.listProgressFill}`)).not.toBeNull();

    fireEvent.click(screen.getByRole('button', { name: '再試行' }));
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
    expect(row(1).textContent).toContain('○');
  });

  it('labels the start button per phase', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    expect(startButton()).toHaveTextContent('⬦ 切抜き開始');

    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    expect(startButton()).toHaveTextContent('切り抜き中…');

    fireEvent.click(screen.getByRole('button', { name: '中断' }));
    expect(startButton()).toHaveTextContent('中断中…');

    await act(async () => {
      run.resolve({ success: 0, failure: 0, skipped: 0, cancelled: true });
      await Promise.resolve();
    });
    expect(startButton()).toHaveTextContent('⬦ 切抜き開始');
    expect(screen.getByTestId('minimap-cancel-note')).toBeInTheDocument();
  });

  it('marks skipped / post_match / ad-hoc excluded rows and starts the rest as pending', async () => {
    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    const metadata = sampleMetadata();
    renderScreen({
      metadata: {
        ...metadata,
        matches: metadata.matches.map((m) =>
          m.index === 2
            ? { ...m, type_override: 'skip' as const }
            : m.index === 3
              ? { ...m, post_match: true }
              : m,
        ),
      },
    });
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(screen.getByLabelText('include match 4'));
    expect(screen.getByText(/切り抜き一覧 ⸱ 6 ファイル/)).toBeInTheDocument();

    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    expect(row(1).textContent).toContain('○');
    expect(row(2).textContent).toContain('—');
    expect(row(3).textContent).toContain('—');
    expect(row(4).textContent).toContain('—');
  });

  it('completes when some matches succeed alongside failures', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 1, failure: 1, skipped: 7, cancelled: false });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'completed');
  });

  it('completes when nothing was eligible in the summary', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 0, failure: 0, skipped: 9, cancelled: false });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'completed');
    expect(screen.queryByRole('button', { name: '再試行' })).toBeNull();
  });

  it('keeps the per-row error and the percent while other rows progress', async () => {
    captureProgress();
    await enterRunning();

    await emitProgress({ match_index: 1, percent: 100, stage: 'error', message: 'boom' });
    expect(row(1).querySelector(`.${styles.listError}`)?.textContent).toBe('boom');
    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('!');
    // error の行は進捗合計に寄与しない (percent 100 でも 0%)
    expect(progressBoxText()).toContain('0%');

    // 別 match の done は error 行の表示を変えない (match ごとに独立)。
    // producer は match につき terminal event を 1 回だけ emit するため、
    // 同じ match に error の後で done を送る系列は固定しない。
    await emitProgress({ match_index: 2, percent: 100, stage: 'done' });
    expect(row(1).querySelector(`.${styles.listError}`)?.textContent).toBe('boom');
    expect(row(1).querySelector(`.${styles.listMark}`)?.textContent).toBe('!');
    expect(progressBoxText()).toContain('11%');
    // encoding / done では fallback 通知を出さない
    expect(screen.queryByTestId('minimap-fallback-notice-2')).toBeNull();
  });

  it('clears the open-folder error when the button is pressed again', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });

    installInvoke({
      open_folder_in_explorer: () => Promise.reject({ code: 'state.io', message: 'boom' }),
    });
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    expect(await screen.findByText('boom')).toBeInTheDocument();

    installInvoke();
    fireEvent.click(screen.getByRole('button', { name: '✓ 完了 — フォルダを開く' }));
    await waitFor(() => expect(screen.queryByText('boom')).toBeNull());
  });

  it('resets the row marks when restarting from the completed screen', async () => {
    captureProgress();
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });
    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });
    expect(row(1).textContent).toContain('✓');

    fireEvent.click(screen.getByRole('button', { name: '再切り抜き' }));
    expect(screenRoot()).toHaveAttribute('data-phase', 'idle');
    expect(row(1).textContent).toContain('○');
  });
});

describe('MinimapScreen per-match list (mutation coverage, #1167 1/2 B)', () => {
  it('lists only eligible matches in the frame selector', async () => {
    installInvoke();
    renderScreen({ metadata: mixedMetadata() });
    await screen.findByTestId('minimap-video');

    const select = screen.getByRole('combobox', { name: 'frame match' });
    expect(
      Array.from(select.querySelectorAll('option')).map((option) => option.textContent),
    ).toEqual(['match 001', 'match 004', 'match 005']);
    // 一覧の行自体は全件 (skip / post_match も表示する)
    expect(screen.getByText(/切り抜き一覧 ⸱ 3 ファイル/)).toBeInTheDocument();
    expect(screen.getByTestId('minimap-row-5')).toBeInTheDocument();
  });

  it('renders no matches before metadata is loaded', async () => {
    installInvoke();
    renderWithoutMetadata();
    await screen.findByText('loading video…');

    const select = screen.getByRole('combobox', { name: 'frame match' });
    expect(select.querySelectorAll('option')).toHaveLength(0);
    fillRegion();
    expect(startButton()).toHaveAttribute('aria-disabled', 'true');
    expect(startButton()).toHaveAttribute('title', '切り抜き対象が 0 件です');
  });

  it('recomputes the eligible list when metadata arrives after mount', async () => {
    installInvoke();
    renderWithoutMetadata();
    expect(
      screen.getByRole('combobox', { name: 'frame match' }).querySelectorAll('option'),
    ).toHaveLength(0);

    await act(async () => {
      useMetadataStore.getState().loadSample();
      useMetadataStore.setState({ filePath: 'C:/x/metadata.json', loadedMtimeMs: 42 });
    });
    expect(
      screen.getByRole('combobox', { name: 'frame match' }).querySelectorAll('option'),
    ).toHaveLength(9);
  });

  it('toggles a single row in and out of the crop set', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    const checkbox = screen.getByLabelText('include match 4') as HTMLInputElement;
    expect(checkbox.checked).toBe(true);
    expect(checkbox).toBeEnabled();
    expect(checkbox).toHaveAttribute('title', '切り抜き対象から除外/復帰');

    fireEvent.click(checkbox);
    expect(checkbox.checked).toBe(false);
    expect(screen.getByText(/切り抜き一覧 ⸱ 8 ファイル/)).toBeInTheDocument();

    fireEvent.click(checkbox);
    expect(checkbox.checked).toBe(true);
    expect(screen.getByText(/切り抜き一覧 ⸱ 9 ファイル/)).toBeInTheDocument();
  });

  it('clears the 0-target notice when selection changes', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(screen.getByRole('button', { name: 'deselect all matches' }));
    fireEvent.click(startButton());
    expect(
      await screen.findByText('切り抜きを開始できません: 切り抜き対象が 0 件です'),
    ).toBeInTheDocument();

    // 行のチェックで 1 件戻すと案内が消える。
    fireEvent.click(screen.getByLabelText('include match 1'));
    expect(screen.queryByText(/切り抜きを開始できません/)).toBeNull();

    // 全解除して再び案内を出し、全選択で消えることも見る。
    fireEvent.click(screen.getByRole('button', { name: 'deselect all matches' }));
    fireEvent.click(startButton());
    expect(
      await screen.findByText('切り抜きを開始できません: 切り抜き対象が 0 件です'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'select all matches' }));
    expect(screen.queryByText(/切り抜きを開始できません/)).toBeNull();
  });

  it('clears the cancel note when a new crop starts', async () => {
    let calls = 0;
    const first = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({
      start_minimap: () => {
        calls += 1;
        return calls === 1 ? first.promise : new Promise(() => undefined);
      },
    });
    renderScreen();
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      first.resolve({ success: 0, failure: 0, skipped: 0, cancelled: true });
      await Promise.resolve();
    });
    expect(screen.getByTestId('minimap-cancel-note')).toBeInTheDocument();
    fireEvent.click(startButton());
    expect(screen.queryByTestId('minimap-cancel-note')).toBeNull();
  });

  it('selects and deselects every eligible row with the bulk buttons', async () => {
    installInvoke();
    renderScreen();
    await screen.findByTestId('minimap-video');

    fireEvent.click(screen.getByRole('button', { name: 'deselect all matches' }));
    expect(screen.getByText(/切り抜き一覧 ⸱ 0 ファイル/)).toBeInTheDocument();
    expect((screen.getByLabelText('include match 1') as HTMLInputElement).checked).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: 'select all matches' }));
    expect(screen.getByText(/切り抜き一覧 ⸱ 9 ファイル/)).toBeInTheDocument();
    expect((screen.getByLabelText('include match 1') as HTMLInputElement).checked).toBe(true);
  });

  it('keeps skip and post_match rows out of the excluded list sent to the CLI', async () => {
    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    renderScreen({ metadata: mixedMetadata() });
    await screen.findByTestId('minimap-video');
    fillRegion();

    fireEvent.click(screen.getByRole('button', { name: 'deselect all matches' }));
    expect(screen.getByText(/切り抜き一覧 ⸱ 0 ファイル/)).toBeInTheDocument();
    // 1 件だけ戻して開始できるようにする
    fireEvent.click(screen.getByLabelText('include match 1'));
    expect(screen.getByText(/切り抜き一覧 ⸱ 1 ファイル/)).toBeInTheDocument();

    fireEvent.click(startButton());
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_minimap',
      expect.objectContaining({
        req: expect.objectContaining({ excludedIndexes: [4, 5] }),
      }),
    );
  });

  it('renders marks, classes and badges per row kind', async () => {
    installInvoke();
    renderScreen({ metadata: mixedMetadata() });
    await screen.findByTestId('minimap-video');

    const mark = (index: number) =>
      row(index).querySelector<HTMLElement>(`.${styles.listMark}`);

    // pending
    expect(mark(1)?.textContent).toBe('○');
    // className の部分一致は token の融合 (例: `${styles.listItem}` の直後に
    // 文字列を連結) を見逃すため、class 単位の完全一致で pin する。
    expect(row(1)).toHaveClass(styles.listItem);
    expect(row(1)).not.toHaveClass(styles.listItemPostMatch);
    expect(row(1).hasAttribute('data-post-match')).toBe(false);
    expect(row(1).textContent).not.toContain('試合後');
    expect(row(1).querySelector(`.${styles.listError}`)).toBeNull();
    expect(row(1).querySelector(`.${styles.listProgress}`)).toBeNull();

    // skip (preview で type_override='skip')。開始前の mark は既定の pending (○)
    expect(mark(2)?.textContent).toBe('○');
    const skipBox = screen.getByLabelText('include match 2') as HTMLInputElement;
    expect(skipBox.checked).toBe(false);
    expect(skipBox).toBeDisabled();
    expect(skipBox).toHaveAttribute('title', 'preview で skip に設定されています');

    // post_match は開始前から '—'
    expect(mark(3)?.textContent).toBe('—');
    expect(row(3)).toHaveClass(styles.listItemPostMatch);
    expect(row(3)).toHaveAttribute('data-post-match', 'true');
    expect(row(3).textContent).toContain('試合後');
    const postBox = screen.getByLabelText('include match 3') as HTMLInputElement;
    expect(postBox.checked).toBe(false);
    expect(postBox).toBeDisabled();
    expect(postBox).toHaveAttribute('title', '試合後の映像のため切り抜き対象外です');
  });

  it('shows the dash marks for skip and post_match rows once a crop starts', async () => {
    installInvoke({ start_minimap: () => new Promise(() => undefined) });
    renderScreen({ metadata: mixedMetadata() });
    await screen.findByTestId('minimap-video');
    fillRegion();
    fireEvent.click(startButton());
    await act(async () => {
      await Promise.resolve();
    });

    const mark = (index: number) =>
      row(index).querySelector<HTMLElement>(`.${styles.listMark}`);
    expect(mark(1)?.textContent).toBe('○');
    expect(mark(2)?.textContent).toBe('—');
    expect(mark(3)?.textContent).toBe('—');
  });

  it('shows the recomputed duration for edited rows and the CLI value otherwise', async () => {
    installInvoke();
    renderScreen({ metadata: mixedMetadata() });
    await screen.findByTestId('minimap-video');

    const duration = (index: number) =>
      row(index).querySelector<HTMLElement>(`.${styles.listDur}`)?.textContent;
    expect(duration(4)).toBe('3m20s');
    expect(duration(5)).toBe('9m99s');

    const name = (index: number) =>
      row(index).querySelector<HTMLElement>(`.${styles.listName}`)?.textContent;
    expect(name(1)).toBe('001_fl_match_00-00_minimap.mp4');
    // {start} は edited.start を使う
    expect(name(4)).toBe('004_fl_match_00-10_minimap.mp4');
  });

  it('updates marks, classes and bars as statuses change', async () => {
    captureProgress();
    await enterRunning();

    // running 中の pending 行にもバーは出る (幅 0%、Done class なし)
    const pendingFill = row(3).querySelector<HTMLElement>(`.${styles.listProgressFill}`);
    expect(pendingFill?.style.width).toBe('0%');
    expect(pendingFill).not.toHaveClass(styles.listProgressFillDone);

    await emitProgress({ match_index: 1, percent: 100, stage: 'done' });
    const doneMark = row(1).querySelector<HTMLElement>(`.${styles.listMark}`);
    expect(doneMark?.textContent).toBe('✓');
    expect(doneMark).toHaveClass(styles.listMarkDone);
    const doneRowFill = row(1).querySelector<HTMLElement>(`.${styles.listProgressFill}`);
    expect(doneRowFill).toHaveClass(styles.listProgressFillDone);

    await emitProgress({ match_index: 2, percent: 100, stage: 'error', message: 'boom' });
    const errorMark = row(2).querySelector<HTMLElement>(`.${styles.listMark}`);
    expect(errorMark?.textContent).toBe('!');
    expect(errorMark).toHaveClass(styles.listMarkError);
    expect(row(2).querySelector(`.${styles.listProgressFill}`)).not.toBeNull();
    // 正常行の mark には class が付かない
    const pendingMark = row(3).querySelector<HTMLElement>(`.${styles.listMark}`);
    expect(pendingMark?.textContent).toBe('○');
    expect([...(pendingMark?.classList ?? [])]).toEqual([styles.listMark]);
    expect(pendingMark).not.toHaveClass(styles.listMarkDone);
    expect(pendingMark).not.toHaveClass(styles.listMarkError);
  });

  it('disables every checkbox while a crop is running', async () => {
    captureProgress();
    await enterRunning();

    expect(screen.getByLabelText('include match 1')).toBeDisabled();
    expect(screen.getByLabelText('select all matches')).toBeDisabled();
  });

  it('disables the bulk buttons while running and explains why', async () => {
    captureProgress();
    await enterRunning();

    const selectAll = screen.getByRole('button', { name: 'select all matches' });
    const deselectAll = screen.getByRole('button', { name: 'deselect all matches' });
    expect(selectAll).toBeDisabled();
    expect(deselectAll).toBeDisabled();
    expect(selectAll).toHaveAttribute('title', '切り抜き中は変更できません');
    expect(deselectAll).toHaveAttribute('title', '切り抜き中は変更できません');
  });

  it('disables the bulk buttons in sample mode', async () => {
    installInvoke();
    renderScreen({ filePath: null });
    await screen.findByTestId('minimap-video');

    const selectAll = screen.getByRole('button', { name: 'select all matches' });
    expect(selectAll).toBeDisabled();
    expect(selectAll).toHaveAttribute('title', 'サンプル動画では保存できません');
    // 行の checkbox も sample 理由で無効
    const checkbox = screen.getByLabelText('include match 1') as HTMLInputElement;
    expect(checkbox).toBeDisabled();
    expect(checkbox).toHaveAttribute('title', 'サンプル動画では保存できません');
  });

  it('disables the bulk buttons when nothing is eligible, without a title', async () => {
    installInvoke();
    const base = sampleMetadata();
    renderScreen({
      metadata: {
        ...base,
        matches: base.matches.map((m) => ({ ...m, type_override: 'skip' as const })),
      },
    });
    await screen.findByTestId('minimap-video');

    const selectAll = screen.getByRole('button', { name: 'select all matches' });
    expect(selectAll).toBeDisabled();
    expect(selectAll).not.toHaveAttribute('title');
  });

  it('renders a row added by the post-run reload with a 0% bar', async () => {
    const run = deferred<{ success: number; failure: number; skipped: number; cancelled: boolean }>();
    installInvoke({ start_minimap: () => run.promise });
    const base = sampleMetadata();
    renderScreen({ metadata: base });
    await screen.findByTestId('minimap-video');
    fillRegion();

    const extra = match({ index: 10 });
    useMetadataStore.setState({
      reloadFromDisk: vi.fn().mockImplementation(async () => {
        useMetadataStore.setState({ metadata: { ...base, matches: [...base.matches, extra] } });
      }),
    });

    fireEvent.click(startButton());
    await act(async () => {
      run.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      await Promise.resolve();
    });
    expect(screenRoot()).toHaveAttribute('data-phase', 'completed');

    // reload で増えた行は matchStates にない → 既定 state (0%) でバーが出る
    const newRowFill = row(10).querySelector<HTMLElement>(`.${styles.listProgressFill}`);
    expect(newRowFill?.style.width).toBe('0%');
    expect(newRowFill).not.toHaveClass(styles.listProgressFillDone);
  });
});
