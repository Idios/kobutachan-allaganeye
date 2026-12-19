import { act, render, screen, fireEvent, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { axe } from 'jest-axe';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { mockInvoke, mockListen } = vi.hoisted(() => ({
  mockInvoke: vi.fn(),
  mockListen: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({
  invoke: mockInvoke,
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => mockListen(...args),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
}));

import { MinimapScreen } from './MinimapScreen';
import {
  NAME_PATTERN_HELP,
  OUTPUT_DIR_HELP,
  REGION_XYWH_HELP,
} from '../constants/helpText';
import { useAppStateStore, type AppScreen } from '../state/appStateStore';
import { useMetadataStore } from '../state/metadataStore';

function renderMinimap() {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample(); // 9 eligible matches, filePath=null (sample mode)
  useAppStateStore.getState().navigate('minimap' as AppScreen);
  return render(<MinimapScreen />);
}

/** Render with a real (non-sample) filePath so crop button is enabled. */
function renderMinimapWithPath(path = 'C:/x/metadata.json') {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample(); // load sample fixture for match data
  // Override filePath so isSample=false
  useMetadataStore.setState({ filePath: path, loadedMtimeMs: 42, dirty: false });
  useAppStateStore.getState().navigate('minimap' as AppScreen);
  return render(<MinimapScreen />);
}

/** Fill a valid region (all 4 fields) so the execute button can enable. */
function fillValidRegion() {
  fireEvent.change(screen.getByLabelText('region x'), { target: { value: '0' } });
  fireEvent.change(screen.getByLabelText('region y'), { target: { value: '0' } });
  fireEvent.change(screen.getByLabelText('region width'), { target: { value: '300' } });
  fireEvent.change(screen.getByLabelText('region height'), { target: { value: '200' } });
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockListen.mockReset();
  // Default: listen() returns a no-op unlisten fn
  mockListen.mockResolvedValue(() => undefined);
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
});

describe('MinimapScreen', () => {
  it('renders a video pane seeking the first eligible match', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'http://127.0.0.1/v', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimap();
    expect(await screen.findByTestId('minimap-video')).toBeInTheDocument();
  });

  it('shows loading placeholder before register_video resolves', () => {
    // Never resolves during this sync check
    mockInvoke.mockImplementation(() => new Promise(() => {}));
    renderMinimap();
    expect(screen.getByTestId('minimap-screen')).toBeInTheDocument();
    expect(screen.queryByTestId('minimap-video')).toBeNull();
  });

  it('renders a match selector with eligible matches', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'http://127.0.0.1/v', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimap();
    await screen.findByTestId('minimap-video');
    const sel = screen.getByRole('combobox', { name: /frame match/i });
    expect(sel).toBeInTheDocument();
  });

  it('renders back button navigating to complete', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'http://127.0.0.1/v', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimap();
    await screen.findByTestId('minimap-video');
    expect(screen.getByText(/一覧へ/)).toBeInTheDocument();
  });

  it('shows a validation error for width below 16', () => {
    mockInvoke.mockImplementation(() => new Promise(() => {}));
    renderMinimap();
    fireEvent.change(screen.getByLabelText('region width'), { target: { value: '8' } });
    expect(screen.getByText(/16px 以上/)).toBeInTheDocument();
  });

  it('pre-fills region from the highest-confidence proposal', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'detect_minimap_regions')
        return Promise.resolve([
          { matchIndex: 1, region: { x: 10, y: 20, w: 300, h: 400 }, confidence: 0.9, scattered: false },
        ]);
      return Promise.resolve(null);
    });
    // Need a real path for auto-detect
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useMetadataStore.getState().loadSample();
    useMetadataStore.setState({ filePath: '/fake/metadata.json' });
    useAppStateStore.getState().navigate('minimap' as AppScreen);
    render(<MinimapScreen />);
    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(await screen.findByDisplayValue('300')).toBeInTheDocument(); // W input pre-filled
  });

  it('shows a notice when no proposal is produced', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'detect_minimap_regions'
        ? Promise.resolve([{ matchIndex: 1, region: null, confidence: 0, scattered: false }])
        : Promise.resolve(cmd === 'register_video' ? { url: 'u', token: 't' } : null),
    );
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useMetadataStore.getState().loadSample();
    useMetadataStore.setState({ filePath: '/fake/metadata.json' });
    useAppStateStore.getState().navigate('minimap' as AppScreen);
    render(<MinimapScreen />);
    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(await screen.findByText(/自動検出できません/)).toBeInTheDocument();
  });

  // #1200: reject の理由と hint を捨てずに notice へ出す（固定文言に潰さない）。
  it('shows the rejection reason and hint when auto-detect fails (#1200)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'detect_minimap_regions')
        return Promise.reject({
          code: 'io.file_not_found',
          message: '動画が見つかりません',
          hint: '録画を読み込み直してください',
        });
      return Promise.resolve(null);
    });
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useMetadataStore.getState().loadSample();
    useMetadataStore.setState({ filePath: '/fake/metadata.json' });
    useAppStateStore.getState().navigate('minimap' as AppScreen);
    render(<MinimapScreen />);
    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(
      await screen.findByText(
        '自動検出に失敗しました: 動画が見つかりません（参考: 録画を読み込み直してください）',
      ),
    ).toBeInTheDocument();
  });

  // #1200: hint を持たない reject でも理由（message）だけは出す。
  it('shows the rejection message when auto-detect fails without a hint (#1200)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'detect_minimap_regions')
        return Promise.reject(new Error('領域を推定できませんでした'));
      return Promise.resolve(null);
    });
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useMetadataStore.getState().loadSample();
    useMetadataStore.setState({ filePath: '/fake/metadata.json' });
    useAppStateStore.getState().navigate('minimap' as AppScreen);
    render(<MinimapScreen />);
    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(
      await screen.findByText('自動検出に失敗しました: 領域を推定できませんでした'),
    ).toBeInTheDocument();
  });

  // #1224: disabled を aria-disabled で表し、押下時に理由を出す。
  it('explains why 切抜き開始 is disabled on click (#1224)', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'u', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimapWithPath();
    const start = screen.getByRole('button', { name: /切抜き開始/ });
    expect(start).toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(start);
    expect(await screen.findByText('切り抜きを開始できません: 領域を指定してください')).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith('start_minimap', expect.anything());
    // #1229 review 1-5: 理由が解消したら案内も消える。
    fillValidRegion();
    expect(
      screen.queryByText('切り抜きを開始できません: 領域を指定してください'),
    ).toBeNull();
  });

  // #1224: 条件を満たすと aria-disabled が外れる（押下で実行経路に入る）。
  // #1229 review 1-5: 開始時にも前回の案内を消す。
  it('clears the notice when a crop starts (#1229 review 1-5)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'detect_minimap_regions')
        return Promise.reject({ code: 'io.x', message: '自動検出に失敗', hint: 'h' });
      if (cmd === 'start_minimap') return new Promise(() => {});
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: '自動検出を試す' }));
    expect(
      await screen.findByText('自動検出に失敗しました: 自動検出に失敗（参考: h）'),
    ).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(screen.queryByText(/自動検出に失敗しました/)).toBeNull();
  });

  it('clears aria-disabled once a region is specified (#1224)', () => {
    mockInvoke.mockImplementation(() => new Promise(() => {}));
    renderMinimapWithPath();
    fillValidRegion();
    expect(screen.getByRole('button', { name: /切抜き開始/ })).not.toHaveAttribute(
      'aria-disabled',
    );
  });

  // ── Task 11: crop execution, reload, ConflictModal, jest-axe ────────────

  it('runs crop, then reloads metadata on success', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await waitFor(() => expect(reload).toHaveBeenCalled());
  });

  it('reloads even when start_minimap rejects after spawn', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.reject({ code: 'subprocess.parse_failed', message: 'x' });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await waitFor(() => expect(reload).toHaveBeenCalled());
  });

  // #1182: reject の理由を error phase に出す。message は Rust の
  // AppError.message をそのまま使う (ClipsScreen / IndicatorsScreen と同じ形)。
  it('shows the AppError message when start_minimap rejects (#1182)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    const message =
      'python minimap subprocess exited unexpectedly (status: Some(2)) without emitting summary: Error: source video not found: E:/rec.mp4';
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.reject({
          code: 'subprocess.exit_failed',
          message,
          hint: 'run the CLI once to see the traceback',
        });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByText(message)).toBeInTheDocument();
    expect(screen.getByText('切り抜きが失敗しました')).toBeInTheDocument();
    expect(
      screen.getByText(/run the CLI once to see the traceback/),
    ).toBeInTheDocument();
    expect(screen.getByTestId('minimap-screen').dataset.phase).toBe('error');
  });

  // #1193: 手入力の相対パス / ドライブ相対は開始時に拒否する。
  it('[切抜き開始] rejects a non-absolute output dir without invoking start_minimap (#1193)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.change(screen.getByLabelText('output directory'), {
      target: { value: 'out' },
    });
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(
      mockInvoke.mock.calls.filter((c) => c[0] === 'start_minimap'),
    ).toHaveLength(0);
    const alerts = await screen.findAllByRole('alert');
    expect(
      alerts.some((el) => el.textContent?.includes('出力先は絶対パスで指定してください')),
    ).toBe(true);
    expect(alerts.some((el) => el.textContent?.includes('作業フォルダ基準'))).toBe(
      true,
    );
    expect(screen.getByTestId('minimap-screen').dataset.phase).toBe('idle');
  });

  it('[切抜き開始] accepts a POSIX absolute output dir', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.resolve({ success: 1, failure: 0, skipped: 0, cancelled: false });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.change(screen.getByLabelText('output directory'), {
      target: { value: '/tmp/minimap-out' },
    });
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await waitFor(() => {
      const calls = mockInvoke.mock.calls.filter((c) => c[0] === 'start_minimap');
      expect(calls).toHaveLength(1);
      expect(
        (calls[0][1] as { req: { outputDir: string } }).req.outputDir,
      ).toBe('/tmp/minimap-out');
    });
  });

  // #1193 P3: 拒否後に出力先を直したら、理由表示は即座に消える。
  it('clears the reject reason when the output dir is edited (#1193)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    const outDir = screen.getByLabelText('output directory');
    fireEvent.change(outDir, { target: { value: 'out' } });
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(
      await screen.findByText(/出力先は絶対パスで指定してください/),
    ).toBeInTheDocument();
    fireEvent.change(outDir, { target: { value: 'E:\\videos' } });
    await waitFor(() =>
      expect(screen.queryByText(/出力先は絶対パスで指定してください/)).toBeNull(),
    );
  });

  // #1193: 非 validation の切り抜き失敗 (#1182) が残った状態で出力先を非絶対にしても、
  // validation ブロックは出ない (理由の二重表示をしない)。
  it('does not render a duplicate validation block for a non-validation start error (#1193)', async () => {
    const message = 'python minimap subprocess exited unexpectedly';
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.reject({
          code: 'subprocess.exit_failed',
          message,
          hint: 'h',
        });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByText(message)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('output directory'), {
      target: { value: 'E:' },
    });
    expect(screen.getAllByText(message)).toHaveLength(1);
  });

  it.each([
    ['a String reject', 'boom: source video not found'],
    ['an Error reject', new Error('spawn failed')],
  ])('shows the reason for %s (#1182, toErrorState)', async (_label, reject) => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.reject(reject);
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    const expected = reject instanceof Error ? reject.message : reject;
    expect(await screen.findByText(expected)).toBeInTheDocument();
  });

  it('clears the reject reason when 再試行 is pressed (#1182)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    const message = 'reason that must disappear on retry';
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.reject({ code: 'subprocess.exit_failed', message });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await screen.findByText(message);
    fireEvent.click(screen.getByRole('button', { name: '再試行' }));
    expect(screen.queryByText(message)).toBeNull();
    expect(screen.getByTestId('minimap-screen').dataset.phase).toBe('idle');
  });

  it('does not carry a previous reason into a summary-path failure (#1182)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    const message = 'reason from the previous attempt';
    let starts = 0;
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        starts += 1;
        if (starts === 1) {
          return Promise.reject({ code: 'subprocess.exit_failed', message });
        }
        return Promise.resolve({ success: 0, failure: 1, skipped: 0, cancelled: false });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await screen.findByText(message);
    fireEvent.click(screen.getByRole('button', { name: '再試行' }));
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByText('切り抜きが失敗しました')).toBeInTheDocument();
    expect(screen.queryByText(message)).toBeNull();
  });

  it('keeps the fixed text only when the summary reports failures (#1182)', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.resolve({ success: 0, failure: 1, skipped: 0, cancelled: false });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByText('切り抜きが失敗しました')).toBeInTheDocument();
  });

  it('does not show a reject reason for the mtime_conflict path (#1182)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') {
        return Promise.reject({
          code: 'state.mtime_conflict',
          message: 'conflict-detail-should-not-render',
        });
      }
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByTestId('conflict-modal')).toBeInTheDocument();
    expect(screen.queryByText('conflict-detail-should-not-render')).toBeNull();
  });

  it('surfaces ConflictModal on state.mtime_conflict', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.reject({ code: 'state.mtime_conflict', message: 'conflict' });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    expect(await screen.findByTestId('conflict-modal')).toBeInTheDocument();
  });

  // Fix 1 (#893 Task 11): after conflict modal is dismissed (reload/cancel),
  // phase must return to idle so the 切抜き開始 button re-enables.
  it('re-enables 切抜き開始 button after conflict modal is closed (phase recovery)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.reject({ code: 'state.mtime_conflict', message: 'conflict' });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();

    // Trigger conflict
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await screen.findByTestId('conflict-modal');

    // Dismiss modal (close/cancel path)
    fireEvent.click(screen.getByRole('button', { name: /閉じる/ }));

    // Modal gone, button re-enabled (phase=idle)
    await waitFor(() =>
      expect(screen.queryByTestId('conflict-modal')).toBeNull(),
    );
    const startBtn = screen.getByRole('button', { name: /切抜き開始/ });
    expect(startBtn).not.toHaveAttribute('aria-disabled');
  });

  // ── Part C: re-entrancy regression tests (Codex HIGH) ───────────────────

  // Part C-1: crop returns summary.cancelled while phase=running (no CANCEL_CLICKED
  // was dispatched). Before the fix, minimapReducer ignores CANCEL_CONFIRMED from
  // running → phase stays stuck at running → 切抜き開始 button never re-enables.
  it('returns to idle (not stuck running) when start_minimap returns cancelled without CANCEL_CLICKED', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap')
        return Promise.resolve({ success: 0, failure: 0, skipped: 0, cancelled: true });
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();

    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));

    // Phase must return to idle — 切抜き開始 button re-enables (not stuck running)
    await waitFor(() => {
      const btn = screen.getByRole('button', { name: /切抜き開始/ });
      expect(btn).not.toHaveAttribute('aria-disabled');
    });
  });

  // Part C-2: auto-detect button must be disabled while a crop is running.
  // Before the fix, disabled={detecting || isSample} — crop running is not guarded.
  it('disables 自動検出を試す button while crop is running', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    // start_minimap never resolves so phase stays at running
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return new Promise(() => {});
      return Promise.resolve(null);
    });
    renderMinimapWithPath();
    fillValidRegion();

    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));

    // While running, auto-detect button must be disabled
    await waitFor(() => {
      expect(screen.getByRole('button', { name: '自動検出を試す' })).toBeDisabled();
    });
  });

  // #899: `-vf crop` 経路は NVENC encode 失敗で libx264 へ retry する。Rust は
  // stage="fallback" / percent=0 を `minimap-progress` に emit するので、通知が
  // 無いと「進捗が 0% に巻き戻って遅くなっただけ」に見える (ExportScreen #591 と同型)。
  it('shows a per-match fallback notice when a stage=fallback event arrives (#899)', async () => {
    let progressHandler:
      | ((e: {
          payload: {
            match_index: number;
            percent: number;
            stage: string;
            message?: string;
            fallback_from?: string;
          };
        }) => void)
      | null = null;
    mockListen.mockImplementation(async (_name: string, handler: (e: unknown) => void) => {
      progressHandler = handler as NonNullable<typeof progressHandler>;
      return () => undefined;
    });
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'u', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimapWithPath();
    await waitFor(() => expect(progressHandler).not.toBeNull());

    act(() => {
      progressHandler!({
        payload: {
          match_index: 1,
          percent: 0,
          stage: 'fallback',
          message: 'NVENC の初期化に失敗したため libx264 で再試行します',
          fallback_from: 'h264_nvenc -> libx264',
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('minimap-fallback-notice-1').textContent).toContain('libx264');
    });
  });

  // Codex adversarial-review (#899): NVENC の初期化失敗は 1 frame も encode
  // せずに落ちるため、fallback がその match の *最初の* event になるのが
  // むしろ通常ケース。ここで status を running にしないと、行は `○` (pending)
  // のまま「libx264 で再試行中」通知だけが出るという矛盾した表示になる。
  it('marks the row running when fallback is the first event for that match (#899)', async () => {
    let progressHandler:
      | ((e: {
          payload: {
            match_index: number;
            percent: number;
            stage: string;
            message?: string;
            fallback_from?: string;
          };
        }) => void)
      | null = null;
    mockListen.mockImplementation(async (_name: string, handler: (e: unknown) => void) => {
      progressHandler = handler as NonNullable<typeof progressHandler>;
      return () => undefined;
    });
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'u', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimapWithPath();
    await waitFor(() => expect(progressHandler).not.toBeNull());

    // pending の初期表示を確認してから fallback を単発で流す (encoding を先に流さない)
    expect(screen.getByTestId('minimap-row-1').textContent).toContain('○');

    act(() => {
      progressHandler!({
        payload: {
          match_index: 1,
          percent: 0,
          stage: 'fallback',
          message: 'NVENC の初期化に失敗したため libx264 で再試行します',
          fallback_from: 'h264_nvenc -> libx264',
        },
      });
    });

    await waitFor(() => {
      const row = screen.getByTestId('minimap-row-1');
      expect(row.textContent).toContain('●');
      expect(row.textContent).not.toContain('○');
    });
  });

  it('falls back to a generated message when the fallback event carries no message (#899)', async () => {
    let progressHandler:
      | ((e: {
          payload: {
            match_index: number;
            percent: number;
            stage: string;
            message?: string;
            fallback_from?: string;
          };
        }) => void)
      | null = null;
    mockListen.mockImplementation(async (_name: string, handler: (e: unknown) => void) => {
      progressHandler = handler as NonNullable<typeof progressHandler>;
      return () => undefined;
    });
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'u', token: 't' })
        : Promise.resolve(null),
    );
    renderMinimapWithPath();
    await waitFor(() => expect(progressHandler).not.toBeNull());

    act(() => {
      progressHandler!({
        payload: {
          match_index: 2,
          percent: 0,
          stage: 'fallback',
          fallback_from: 'h264_nvenc -> libx264',
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId('minimap-fallback-notice-2').textContent).toContain(
        'h264_nvenc -> libx264',
      );
    });
  });

  // #932: 一覧のファイル名は `namePattern` を展開した実際の出力名でなければ
  // ならない。ExportScreen は formatName() で展開しているが MinimapScreen は
  // mirror 時に取りこぼしており、`match_NNN_minimap.mp4` という CLI が生成
  // しない名前をハードコードしていた。
  describe('#932 一覧の表示ファイル名は namePattern を展開する', () => {
    beforeEach(() => {
      mockInvoke.mockImplementation((cmd: string) =>
        cmd === 'register_video'
          ? Promise.resolve({ url: 'http://127.0.0.1/v', token: 't' })
          : Promise.resolve(null),
      );
    });

    it('expands the default pattern (sub-hour start → MM-SS)', async () => {
      renderMinimap();
      await screen.findByTestId('minimap-video');
      // sample fixture match 2: type=fl_match, start_time=1129.5 → 18-49
      expect(screen.getByTestId('minimap-row-2').textContent).toContain(
        '002_fl_match_18-49_minimap.mp4',
      );
      expect(screen.getByTestId('minimap-row-2').textContent).not.toContain(
        'match_002_minimap.mp4',
      );
    });

    it('expands {start} as H-MM-SS past the 1-hour mark', async () => {
      renderMinimap();
      await screen.findByTestId('minimap-video');
      // sample fixture match 5: type=fl_match, start_time=5021.5 → 1-23-41
      expect(screen.getByTestId('minimap-row-5').textContent).toContain(
        '005_fl_match_1-23-41_minimap.mp4',
      );
    });

    it('follows edits to the 命名規則 input', async () => {
      renderMinimapWithPath();
      await screen.findByTestId('minimap-video');
      fireEvent.change(screen.getByLabelText('name pattern'), {
        target: { value: '{idx}-{type}.mp4' },
      });
      expect(screen.getByTestId('minimap-row-2').textContent).toContain('2-fl_match.mp4');
    });
  });

  // #893 R2: MinimapScreen default outDir uses lastExportOutputDir when set
  describe('#893 R2 MinimapScreen default outDir', () => {
    it('defaults outDir to lastExportOutputDir when set in the store', () => {
      // Set up store manually so we can set lastExportOutputDir AFTER reset
      // and BEFORE render (useState lazy initializer runs at mount time).
      useAppStateStore.getState().reset();
      useMetadataStore.getState().clear();
      useMetadataStore.getState().loadSample();
      useMetadataStore.setState({ filePath: 'C:/x/metadata.json', loadedMtimeMs: 42, dirty: false });
      useAppStateStore.getState().navigate('minimap' as AppScreen);
      // Set lastExportOutputDir AFTER reset so it is available at mount
      useAppStateStore.getState().setLastExportOutputDir('E:/videos/exported');
      render(<MinimapScreen />);
      // The output directory input should show the lastExportOutputDir value
      const input = screen.getByLabelText('output directory') as HTMLInputElement;
      expect(input.value).toBe('E:/videos/exported');
    });

    it('defaults outDir to the video parent dir (same as ExportScreen) when lastExportOutputDir is null', () => {
      // #928: the GUI detect flow always writes metadata.json to
      // "<video dir>/<stem>_allaganeye/", so falling back to the metadata
      // parent put minimap output in the metadata folder rather than next to
      // the match videos. ExportScreen defaults to the *video* parent
      // (deriveDefaultOutDir), so MinimapScreen must use the same basis.
      useAppStateStore.getState().reset();
      useMetadataStore.getState().clear();
      useMetadataStore.getState().loadSample();
      useMetadataStore.setState({
        filePath: 'C:/recordings/clip_allaganeye/metadata.json',
        loadedMtimeMs: 42,
        dirty: false,
      });
      useAppStateStore.getState().setSelectedVideoPath('C:/recordings/clip.mkv');
      useAppStateStore.getState().navigate('minimap' as AppScreen);
      render(<MinimapScreen />);

      const input = screen.getByLabelText('output directory') as HTMLInputElement;
      expect(input.value).toBe('C:/recordings');
      // Neither the old "/minimap" subdir nor the metadata folder.
      expect(input.value).not.toContain('minimap');
      expect(input.value).not.toContain('_allaganeye');
    });

    // #1172: 動画がドライブ直下にあるときも、既定の出力先はドライブ相対の
    // "E:" ではなく、区切り文字付きの絶対パスにする。
    it('defaults outDir to the drive root for a video directly under a drive', () => {
      useAppStateStore.getState().reset();
      useMetadataStore.getState().clear();
      useMetadataStore.getState().loadSample();
      useMetadataStore.setState({
        filePath: 'E:/rec_allaganeye/metadata.json',
        loadedMtimeMs: 42,
        dirty: false,
      });
      useAppStateStore.getState().setSelectedVideoPath('E:/rec.mkv');
      useAppStateStore.getState().navigate('minimap' as AppScreen);
      render(<MinimapScreen />);

      const input = screen.getByLabelText('output directory') as HTMLInputElement;
      expect(input.value).toBe('E:/');
      expect(input.value).not.toBe('E:');
    });

    it('falls back to the metadata source when no video path is selected', () => {
      // Reload-from-disk entry: selectedVideoPath is null, so videoSource
      // resolves via metadata.source -- same precedence as ExportScreen.
      useAppStateStore.getState().reset();
      useMetadataStore.getState().clear();
      useMetadataStore.getState().loadSample();
      useMetadataStore.setState({
        filePath: 'D:/out/meta_allaganeye/metadata.json',
        loadedMtimeMs: 42,
        dirty: false,
      });
      useMetadataStore.setState((s) => ({
        metadata: s.metadata ? { ...s.metadata, source: 'D:/vods/session.mkv' } : s.metadata,
      }));
      useAppStateStore.getState().navigate('minimap' as AppScreen);
      render(<MinimapScreen />);

      const input = screen.getByLabelText('output directory') as HTMLInputElement;
      expect(input.value).toBe('D:/vods');
    });
  });

  it('has no a11y violations (jest-axe)', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'register_video'
        ? Promise.resolve({ url: 'u', token: 't' })
        : Promise.resolve(null),
    );
    const { container } = renderMinimap();
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);

  // Fix 2 (#893 Task 11): jest-axe with conflict modal open (not just initial render).
  it('has no a11y violations with conflict modal open (jest-axe)', async () => {
    const reload = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ reloadFromDisk: reload });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'register_video') return Promise.resolve({ url: 'u', token: 't' });
      if (cmd === 'start_minimap') return Promise.reject({ code: 'state.mtime_conflict', message: 'conflict' });
      return Promise.resolve(null);
    });
    const { container } = renderMinimapWithPath();
    fillValidRegion();

    // Trigger conflict to open the modal
    fireEvent.click(screen.getByRole('button', { name: /切抜き開始/ }));
    await screen.findByTestId('conflict-modal');

    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});

// #944 §D: 他画面は冒頭に画面名と入力ファイル path を出すが、本画面だけ
// どちらも無く、[⬦ ミニマップ切抜き] を押したユーザーが何をする画面か画面上
// から知る手段が無かった。
describe('#944 MinimapScreen header', () => {
  it('names the screen and states its purpose', () => {
    renderMinimap();
    expect(screen.getByText('ミニマップ切抜き')).toBeInTheDocument();
    expect(screen.getByText('エリアマップの領域を切り出す')).toBeInTheDocument();
  });

  it('shows the input file path like the other screens', () => {
    renderMinimapWithPath();
    const path = screen.getByTestId('minimap-path');
    expect(path).toBeInTheDocument();
    // sample fixture の source が file 名として出ること (path が空でない)
    expect(path.textContent?.trim().length ?? 0).toBeGreaterThan(0);
  });
});

// #964: name-pattern プレビュー sandbox 警告 (CLI pool.py 層 1 の mirror)。
// ロジック自体は utils/namePatternSandbox.test.ts が網羅するため、ここでは
// 「警告が画面に出る / 出ない」の配線を pin する。
describe('MinimapScreen name-pattern preview warnings (#964)', () => {
  it('shows no warning for the valid default pattern', () => {
    renderMinimapWithPath();
    expect(screen.queryByTestId('name-pattern-warning')).toBeNull();
  });

  it('warns when the pattern escapes the output directory', () => {
    renderMinimapWithPath();
    fireEvent.change(screen.getByLabelText('name pattern'), {
      target: { value: '../victim.mp4' },
    });
    const warn = screen.getByTestId('name-pattern-warning');
    expect(warn.textContent).toContain('外に解決されます');
  });

  it('warns when the pattern maps two matches onto one file (no {idx})', () => {
    renderMinimapWithPath();
    fireEvent.change(screen.getByLabelText('name pattern'), {
      target: { value: '{type}.mp4' },
    });
    const warn = screen.getByTestId('name-pattern-warning');
    expect(warn.textContent).toContain('同じファイル');
    expect(warn.textContent).toContain('{idx}');
  });
});

// #1137 -- 設定項目の help (docs/ui-interaction-spec.md §1.7)。
describe('MinimapScreen field help (#1137)', () => {
  const TRIGGERS: Array<[string, string]> = [
    ['minimap-region-help', '領域 X / Y / W / H の説明'],
    ['minimap-match-help', 'プレビューする試合の説明'],
    ['minimap-outdir-help', '出力先の説明'],
    ['minimap-name-pattern-help', '命名規則の説明'],
  ];

  it('renders a help trigger for each setting group', () => {
    renderMinimap();
    for (const [testId, name] of TRIGGERS) {
      expect(screen.getByTestId(`${testId}-trigger`)).toHaveAccessibleName(name);
    }
  });

  it('uses the shared region / output-dir / name-pattern wording', async () => {
    const user = userEvent.setup();
    renderMinimap();
    await user.hover(screen.getByTestId('minimap-region-help-trigger'));
    expect(screen.getByTestId('minimap-region-help-popover')).toHaveTextContent(
      REGION_XYWH_HELP,
    );
    await user.hover(screen.getByTestId('minimap-outdir-help-trigger'));
    expect(screen.getByTestId('minimap-outdir-help-popover')).toHaveTextContent(
      OUTPUT_DIR_HELP,
    );
    await user.hover(screen.getByTestId('minimap-name-pattern-help-trigger'));
    expect(
      screen.getByTestId('minimap-name-pattern-help-popover'),
    ).toHaveTextContent(NAME_PATTERN_HELP);
  });

  it('explains what the preview match selector does', async () => {
    const user = userEvent.setup();
    renderMinimap();
    await user.hover(screen.getByTestId('minimap-match-help-trigger'));
    const popover = screen.getByTestId('minimap-match-help-popover');
    expect(popover).toHaveTextContent('プレビューに表示する試合');
    expect(popover).toHaveTextContent(
      '切り抜く試合は下の一覧のチェックボックスで選びます',
    );
  });

  it('opens on keyboard focus and closes on Escape', async () => {
    const user = userEvent.setup();
    renderMinimap();
    const trigger = screen.getByTestId('minimap-region-help-trigger');
    act(() => {
      trigger.focus();
    });
    expect(screen.getByTestId('minimap-region-help-popover')).toHaveTextContent(
      '左上が原点',
    );
    await user.keyboard('{Escape}');
    expect(screen.queryByTestId('minimap-region-help-popover')).toBeNull();
  });

  it('has no axe violations with a help popover open', async () => {
    const { container } = renderMinimapWithPath();
    act(() => {
      screen.getByTestId('minimap-region-help-trigger').focus();
    });
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});
