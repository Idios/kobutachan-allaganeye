import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { axe } from 'jest-axe';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { mockInvoke, mockListen, progressHandlers } = vi.hoisted(() => {
  const progressHandlers: Array<(event: { payload: unknown }) => void> = [];
  return {
    progressHandlers,
    mockInvoke: vi.fn(),
    mockListen: vi.fn(
      async (_name: string, cb: (event: { payload: unknown }) => void): Promise<() => void> => {
        progressHandlers.push(cb);
        return () => undefined;
      },
    ),
  };
});

vi.mock('@tauri-apps/api/core', () => ({
  invoke: mockInvoke,
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: mockListen,
}));

import {
  EMPTY_REGION_INPUTS,
  fmtEventTime,
  groupEventsByMatch,
  isLayoutResolutionFailure,
  IndicatorsScreen,
  validateRegionInputs,
} from './IndicatorsScreen';
import { useAppStateStore } from '../state/appStateStore';
import {
  INDICATORS_REGION_HELP,
  REGION_XYWH_HELP,
} from '../constants/helpText';
import {
  useIndicatorsStore,
  type IndicatorsEvent,
  type IndicatorsLayout,
  type IndicatorsRequest,
  type IndicatorsResult,
  type IndicatorsState,
} from '../state/indicatorsStore';
import { useMetadataStore } from '../state/metadataStore';
import styles from './IndicatorsScreen.module.css';

const METADATA_PATH = 'C:/x/metadata.json';
const MTIME = 42;

const LAYOUT: IndicatorsLayout = {
  anchor_x: 0.0729,
  anchor_y: 0.0648,
  scale: 1,
  support: 6,
  confidence: 0.92,
  source: 'anchor',
};

const EVENTS: IndicatorsEvent[] = [
  {
    signal_id: 'assist_indicator',
    timestamp: 130.25,
    end: 131,
    score: 0.7,
    evidence: { samples: 3 },
    match_index: 2,
  },
  {
    signal_id: 'ko_indicator',
    timestamp: 12.3,
    end: 13,
    score: 0.88,
    evidence: { samples: 3 },
    match_index: 1,
  },
  {
    signal_id: 'ko_indicator',
    timestamp: 5.05,
    end: 5.6,
    score: 0.91,
    evidence: { samples: 2 },
    match_index: 1,
  },
  {
    signal_id: 'assist_indicator',
    timestamp: 300.5,
    end: 301,
    score: 0.66,
    evidence: { samples: 2 },
    match_index: null,
  },
];

const COMPLETE_RESULT: IndicatorsResult = {
  metadata: METADATA_PATH,
  layout: LAYOUT,
  recalibrated: true,
  events: EVENTS,
  wrote_metadata: true,
};

/** `start()` の action を差し替えられるよう、実装を保持しておく。 */
const realStart = useIndicatorsStore.getState().start;
/** metadata refresh の action も同様に差し替えられるよう保持する (review R1)。 */
const realRefreshFromDisk = useMetadataStore.getState().refreshFromDiskPreservingEdits;

/**
 * store の値を直接初期化する。`reset()` は running 中に throw するため、
 * テスト間は setState で初期化する (テストは直列なので run も残らない)。
 */
function idleState(): void {
  useIndicatorsStore.setState({
    status: 'idle',
    metadataPath: null,
    phase: null,
    processedSeconds: null,
    totalSeconds: null,
    layout: null,
    events: [],
    error: null,
    start: realStart,
  });
}

function emitProgress(payload: unknown): void {
  const handler = progressHandlers[progressHandlers.length - 1];
  if (!handler) throw new Error('no indicators-progress listener registered');
  handler({ payload });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

/**
 * 実ファイル mode (filePath あり) で画面を mount する。
 *
 * store の状態は **render より前** に `patch` で入れる。render 後の store 更新は
 * act の外なので React 19 では同期的に flush されず、直後の assertion が
 * 古い DOM を見てしまう (`act` で包むより、初期状態として与える方が単純)。
 */
function renderIndicators(patch: Partial<IndicatorsState> = {}): void {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample();
  useMetadataStore.setState({
    filePath: METADATA_PATH,
    loadedMtimeMs: MTIME,
    dirty: false,
  });
  useAppStateStore.getState().navigate('indicators');
  useIndicatorsStore.setState(patch);
  render(<IndicatorsScreen />);
}

function completePatch(overrides: Partial<IndicatorsState> = {}): Partial<IndicatorsState> {
  return {
    status: 'complete',
    metadataPath: METADATA_PATH,
    phase: null,
    layout: LAYOUT,
    events: EVENTS,
    error: null,
    ...overrides,
  };
}

beforeEach(() => {
  mockInvoke.mockReset();
  // 既定: start_indicators は complete payload、それ以外 (kill_*) は undefined。
  mockInvoke.mockImplementation((cmd: string) =>
    cmd === 'start_indicators' ? Promise.resolve(COMPLETE_RESULT) : Promise.resolve(undefined),
  );
  mockListen.mockClear();
  progressHandlers.length = 0;
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.setState({
    refreshFromDiskPreservingEdits: realRefreshFromDisk,
  });
  idleState();
});

describe('IndicatorsScreen idle', () => {
  it('explains the run and offers 検出を開始 / 戻る', () => {
    renderIndicators();
    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.getByTestId('indicators-idle')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '検出を開始' })).toBeEnabled();
    expect(screen.getByRole('button', { name: '戻る' })).toBeInTheDocument();
  });

  it('戻る navigates back to complete', async () => {
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '戻る' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
  });

  it('header の ◀ 一覧へ navigates back to complete', async () => {
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '◀ 一覧へ' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
  });

  it('disables 検出を開始 in sample mode with a visible reason', () => {
    useMetadataStore.getState().loadSample(); // filePath === null
    useAppStateStore.getState().navigate('indicators');
    render(<IndicatorsScreen />);
    expect(screen.getByRole('button', { name: '検出を開始' })).toBeDisabled();
    expect(screen.getByText('サンプル動画では検出を実行できません')).toBeInTheDocument();
  });

  it('shows a metadata-missing note when nothing is loaded', () => {
    useAppStateStore.getState().navigate('indicators');
    render(<IndicatorsScreen />);
    expect(screen.getByTestId('indicators-metadata-missing')).toBeInTheDocument();
  });
});

describe('IndicatorsScreen run (idle → running → complete)', () => {
  it('shows phase + progress while running and the summary when done', async () => {
    const pending = deferred<IndicatorsResult>();
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators' ? pending.promise : Promise.resolve(undefined),
    );
    const user = userEvent.setup();
    renderIndicators();

    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    expect(await screen.findByTestId('indicators-progress')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '中断' })).toBeInTheDocument();

    await act(async () => {
      emitProgress({ phase: 'calibrating' });
    });
    expect(screen.getByText('探索領域を解決中')).toBeInTheDocument();

    await act(async () => {
      emitProgress({ phase: 'scanning', processed_s: 120, total_s: 600, eta_s: 210 });
    });
    expect(screen.getByText('KO / ASSIST を走査中')).toBeInTheDocument();
    expect(screen.getByText('02:00 / 10:00')).toBeInTheDocument();
    // #1140: 残り時間は CLI の eta_s をそのまま出す。
    expect(screen.getByTestId('indicators-eta').textContent).toContain('残り約 03:30');

    await act(async () => {
      pending.resolve(COMPLETE_RESULT);
      await pending.promise;
    });

    const summary = await screen.findByTestId('indicators-summary');
    expect(summary).toHaveTextContent('KO 2');
    expect(summary).toHaveTextContent('ASSIST 2');
    expect(screen.getByTestId('indicators-layout-source')).toHaveTextContent('自動解決 (anchor)');
  });

  it('passes metadataPath and the loaded mtime as the CAS guard', async () => {
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    expect(mockInvoke).toHaveBeenCalledWith('start_indicators', {
      req: { metadataPath: METADATA_PATH, expectedMtime: MTIME },
    });
  });

  // #1106 Phase 2 review R1: CLI は metadata.json を atomic に書き換えるので、
  // 成功後に store を disk へ追従させる (mtime を refresh しないと次の [再検出] が
  // 自分の write を外部変更として exit 6 し、preview の [適用] も偽の競合になる)。
  it('refreshes the metadata store after a successful write-back', async () => {
    const refreshSpy = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ refreshFromDiskPreservingEdits: refreshSpy });
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    await waitFor(() => expect(refreshSpy).toHaveBeenCalledTimes(1));
  });

  it('does not refresh the metadata store when the CLI did not write', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators'
        ? Promise.resolve({ ...COMPLETE_RESULT, wrote_metadata: false })
        : Promise.resolve(undefined),
    );
    const refreshSpy = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ refreshFromDiskPreservingEdits: refreshSpy });
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    await screen.findByTestId('indicators-summary');
    expect(refreshSpy).not.toHaveBeenCalled();
  });

  it('does not refresh a file that was loaded while the run was in flight', async () => {
    const pending = deferred<IndicatorsResult>();
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators' ? pending.promise : Promise.resolve(undefined),
    );
    const refreshSpy = vi.fn().mockResolvedValue(undefined);
    useMetadataStore.setState({ refreshFromDiskPreservingEdits: refreshSpy });
    const user = userEvent.setup();
    renderIndicators();
    await user.click(screen.getByRole('button', { name: '検出を開始' }));

    // 走行中に別の録画を load する (画面は離脱しても promise は生きている)
    await act(async () => {
      useMetadataStore.setState({ filePath: 'C:/other/metadata.json' });
    });
    await act(async () => {
      pending.resolve(COMPLETE_RESULT);
      await pending.promise;
    });

    expect(refreshSpy).not.toHaveBeenCalled();
  });

  it('takes the post-write mtime and indicator_layout from disk (end-to-end)', async () => {
    const user = userEvent.setup();
    renderIndicators();
    // disk の内容は in-memory と同じ metadata に indicator_layout が足された形
    const diskMetadata = {
      ...(useMetadataStore.getState().metadata as unknown as Record<string, unknown>),
      indicator_layout: LAYOUT,
    };
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'start_indicators') return Promise.resolve(COMPLETE_RESULT);
      if (cmd === 'get_metadata_mtime') return Promise.resolve(777);
      if (cmd === 'load_metadata') return Promise.resolve(diskMetadata);
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByRole('button', { name: '検出を開始' }));

    // 次の [再検出] が自分の write を外部変更とみなさないよう mtime が追従する
    await waitFor(() => expect(useMetadataStore.getState().loadedMtimeMs).toBe(777));
    expect(useMetadataStore.getState().metadata?.indicator_layout).toEqual(LAYOUT);
  });

  it('中断 calls cancel() on the store', async () => {
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators' ? new Promise(() => undefined) : Promise.resolve(undefined),
    );
    const cancelSpy = vi.fn();
    const user = userEvent.setup();
    renderIndicators({ cancel: cancelSpy });
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    await user.click(await screen.findByRole('button', { name: '中断' }));
    expect(cancelSpy).toHaveBeenCalled();
  });
});

describe('IndicatorsScreen complete', () => {
  it('groups rows by match_index with 試合外 last and sorts by timestamp', () => {
    renderIndicators(completePatch());

    const match1 = screen.getByTestId('indicators-group-1');
    expect(match1).toHaveTextContent('MATCH_001');
    const rows1 = within(match1).getAllByRole('button');
    expect(rows1).toHaveLength(2);
    // 5.05 が 12.3 より先 (timestamp 昇順)。表示は hh:mm:ss (#127)。
    expect(rows1[0]).toHaveTextContent('00:00:05 - 00:00:05');
    expect(rows1[1]).toHaveTextContent('00:00:12 - 00:00:13');

    expect(screen.getByTestId('indicators-group-2')).toHaveTextContent('MATCH_002');

    const outside = screen.getByTestId('indicators-group-outside');
    expect(outside).toHaveTextContent('試合外');
    // 試合外の区間はプレビュー遷移先が無いのでボタンにしない
    expect(within(outside).queryAllByRole('button')).toHaveLength(0);
    expect(within(outside).getByTestId('indicators-event-outside-0')).toHaveTextContent('ASSIST');
  });

  it('ignores events whose signal_id the screen does not know (#127 §4-3)', () => {
    renderIndicators(
      completePatch({
        events: [
          ...EVENTS,
          {
            signal_id: 'kill_feed',
            timestamp: 20,
            end: 21,
            score: 0.5,
            evidence: {},
            match_index: 1,
          },
        ],
      }),
    );

    // 既知の 4 件だけが並ぶ (未知信号は行ごと描画しない)。
    const match1 = screen.getByTestId('indicators-group-1');
    expect(within(match1).getAllByRole('button')).toHaveLength(2);
    // 件数も既知分だけを数える。
    expect(screen.getByTestId('indicators-summary')).toHaveTextContent('KO 2');
    expect(screen.getByTestId('indicators-summary')).toHaveTextContent('ASSIST 2');
    expect(screen.queryByText('kill_feed')).not.toBeInTheDocument();
  });

  it('renders KO / ASSIST badges and the score', () => {
    renderIndicators(completePatch());
    const row = screen.getByTestId('indicators-event-1-1');
    expect(row).toHaveTextContent('KO');
    expect(row).toHaveTextContent('0.88');
  });

  it('shows an explicit empty message instead of an empty list', () => {
    renderIndicators(completePatch({ events: [] }));
    expect(screen.getByTestId('indicators-summary')).toHaveTextContent('KO 0');
    expect(screen.getByTestId('indicators-empty')).toHaveTextContent(
      'イベントは見つかりませんでした',
    );
    expect(screen.queryByTestId('indicators-group-1')).toBeNull();
  });

  it('shows the user-specified layout provenance', () => {
    renderIndicators(completePatch({ layout: { ...LAYOUT, source: 'user' } }));
    expect(screen.getByTestId('indicators-layout-source')).toHaveTextContent('手動指定 (--region)');
  });

  it('clicking a row opens that match in preview and queues the seek', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());

    await user.click(screen.getByTestId('indicators-event-1-1'));

    const state = useAppStateStore.getState();
    expect(state.screen).toBe('preview');
    expect(state.selectedMatchIndex).toBe(1);
    expect(state.pendingSeekSeconds).toBe(12.3);
  });

  // #1139: 行クリックは「クリップ範囲の調整」で開く（試合境界ではない）。
  it('opens the clip range mode with the event window (#1139)', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());
    // metadata.events に同じイベントを置くと位置 (1 始まり) が引ける
    const base = useMetadataStore.getState().metadata!;
    useMetadataStore.setState({
      metadata: {
        ...base,
        events: [{ ...EVENTS[1] }, { ...EVENTS[2], clip_start: 0.05, clip_end: 30 }],
      },
    });

    await user.click(screen.getByTestId('indicators-event-1-0'));

    const range = useAppStateStore.getState().clipRange;
    expect(range).toEqual({
      start: 0.05,
      end: 30,
      matchIndex: 1,
      position: 2,
      // #1156: 保存済みの手動区間で開いても「自動範囲」は引ける。
      // #1229 review 1-1: イベント 1 と 2 は margin 込みで重なるので同じ clip。
      baseline: { start: 0, end: 23, bundled: 2 },
    });
  });

  it('falls back to the default margins when no override is stored (#1139)', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());
    const base = useMetadataStore.getState().metadata!;
    useMetadataStore.setState({
      metadata: { ...base, events: [{ ...EVENTS[1] }] },
    });

    await user.click(screen.getByTestId('indicators-event-1-1'));

    const range = useAppStateStore.getState().clipRange;
    // EVENTS[1] は 12.3 - 13.0 秒、既定の前後 10 秒
    expect(range?.start).toBeCloseTo(2.3, 6);
    expect(range?.end).toBeCloseTo(23, 6);
    expect(range?.position).toBe(1);
  });

  it('opens the planned (merged) window even without an override (#1229 R6)', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());
    const base = useMetadataStore.getState().metadata!;
    useMetadataStore.setState({
      metadata: { ...base, events: [{ ...EVENTS[1] }, { ...EVENTS[2] }] },
    });

    // 一覧は時刻順なので 1 行目が 5.05 秒のイベント (EVENTS[2])。
    await user.click(screen.getByTestId('indicators-event-1-0'));

    const range = useAppStateStore.getState().clipRange;
    // 単独前後 (0 - 15.6) ではなく、12.3 秒のイベントと束ねた区間で開く。
    expect(range?.start).toBeCloseTo(0, 6);
    expect(range?.end).toBeCloseTo(23, 6);
    expect(range?.position).toBe(2);
  });

  it('leaves position null when the event is absent from metadata.events', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());
    const base = useMetadataStore.getState().metadata!;
    useMetadataStore.setState({ metadata: { ...base, events: [] } });

    await user.click(screen.getByTestId('indicators-event-1-0'));

    const range = useAppStateStore.getState().clipRange;
    // 書き込み先の位置が無いので position / baseline は null。
    expect(range?.position).toBeNull();
    expect(range?.baseline).toBeNull();
  });

  it('activates a row from the keyboard (Enter) as well', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());

    screen.getByTestId('indicators-event-2-0').focus();
    await user.keyboard('{Enter}');

    const state = useAppStateStore.getState();
    expect(state.screen).toBe('preview');
    expect(state.selectedMatchIndex).toBe(2);
    expect(state.pendingSeekSeconds).toBe(130.25);
  });

  it('offers 再検出 from the complete state (no dead end)', async () => {
    const user = userEvent.setup();
    renderIndicators(completePatch());
    await user.click(screen.getByRole('button', { name: '再検出' }));
    expect(mockInvoke).toHaveBeenCalledWith('start_indicators', {
      req: { metadataPath: METADATA_PATH, expectedMtime: MTIME },
    });
  });
});

// #1106 Phase 2 review R1: 結果は「どの metadata.json 向けか」でスコープする。
// 録画 A で検出 → complete → B を load → 本画面を開いたとき、A の結果が見えると
// 行を押して B に A の時刻 / match index でシークしてしまう (存在しない試合もあり得る)。
describe('IndicatorsScreen results scoping', () => {
  const OTHER = 'C:/other/metadata.json';

  it('hides results produced for a different metadata file', () => {
    renderIndicators(completePatch({ metadataPath: OTHER }));
    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.queryByTestId('indicators-summary')).toBeNull();
    expect(screen.queryByTestId('indicators-group-1')).toBeNull();
    expect(screen.getByRole('button', { name: '検出を開始' })).toBeEnabled();
  });

  it('hides an error produced for a different metadata file', () => {
    renderIndicators({
      status: 'error',
      metadataPath: OTHER,
      error: {
        message: '探索領域を解決できませんでした',
        hint: null,
        code: 'subprocess.exit_failed',
      },
    });
    expect(screen.queryByTestId('indicators-error')).toBeNull();
    expect(screen.queryByTestId('indicators-region-form')).toBeNull();
  });

  it('shows an other-file notice while a run for a different file is in flight', () => {
    renderIndicators({
      status: 'running',
      metadataPath: OTHER,
      phase: 'scanning',
    });
    expect(screen.getByTestId('indicators-other-file-running')).toBeInTheDocument();
    expect(screen.queryByTestId('indicators-progress')).toBeNull();
    // 止める手段を必ず出す (store は run の重なりを拒否するため)
    expect(screen.getByRole('button', { name: '中断' })).toBeEnabled();
  });

  it('shows progress when the run belongs to the loaded file', () => {
    renderIndicators({
      status: 'running',
      metadataPath: METADATA_PATH,
      phase: 'calibrating',
    });
    expect(screen.getByTestId('indicators-progress')).toBeInTheDocument();
    expect(screen.queryByTestId('indicators-other-file-running')).toBeNull();
  });
});

describe('IndicatorsScreen error', () => {
  const genericError = {
    message: 'python indicators subprocess exited unexpectedly (status: 1)',
    hint: 'CLI のログを確認してください',
    code: 'subprocess.exit_failed',
  };
  const layoutError = {
    message: 'インジケータの探索領域を解決できませんでした (2 フレームの合意が取れず)。',
    hint: null,
    code: 'subprocess.exit_failed',
  };

  it('shows the CLI message and hint', () => {
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: genericError,
    });
    const box = screen.getByTestId('indicators-error');
    expect(box).toHaveTextContent('検出に失敗しました');
    expect(box).toHaveTextContent('status: 1');
    expect(box).toHaveTextContent('CLI のログを確認してください');
    // レイアウト解決失敗ではないので領域フォームは出ない
    expect(screen.queryByTestId('indicators-region-form')).toBeNull();
  });

  it('offers the region fallback form on a layout-resolution failure', () => {
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
    });
    const form = screen.getByTestId('indicators-region-form');
    expect(form).toHaveTextContent('戦意値ゲージのバー本体を囲む');
    expect(within(form).getByLabelText('region x')).toBeInTheDocument();
    expect(within(form).getByLabelText('region y')).toBeInTheDocument();
    expect(within(form).getByLabelText('region width')).toBeInTheDocument();
    expect(within(form).getByLabelText('region height')).toBeInTheDocument();
  });

  it('validates the region client-side before calling start', async () => {
    const startMock = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
      start: startMock,
    });

    await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));

    expect(startMock).not.toHaveBeenCalled();
    expect(screen.getByTestId('indicators-region-error')).toHaveTextContent(
      'X は 0 以上の整数 (px) で入力してください',
    );
  });

  it('rejects a region that is too small for the CLI', async () => {
    const startMock = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
      start: startMock,
    });

    await user.type(screen.getByLabelText('region x'), '10');
    await user.type(screen.getByLabelText('region y'), '10');
    await user.type(screen.getByLabelText('region width'), '10');
    await user.type(screen.getByLabelText('region height'), '10');
    await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));

    expect(startMock).not.toHaveBeenCalled();
    expect(screen.getByTestId('indicators-region-error')).toHaveTextContent(
      '幅 (W) は 20px 以上にしてください',
    );
  });

  it('re-runs with --region when the form is valid', async () => {
    const startMock = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
      start: startMock,
    });

    await user.type(screen.getByLabelText('region x'), '640');
    await user.type(screen.getByLabelText('region y'), '980');
    await user.type(screen.getByLabelText('region width'), '320');
    await user.type(screen.getByLabelText('region height'), '40');
    await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));

    expect(startMock).toHaveBeenCalledWith({
      metadataPath: METADATA_PATH,
      expectedMtime: MTIME,
      region: [640, 980, 320, 40],
    } satisfies IndicatorsRequest);
  });

  it('keeps the form usable after a failed region retry', async () => {
    const startMock = vi.fn().mockRejectedValue(layoutError);
    const user = userEvent.setup();
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
      start: startMock,
    });

    await user.type(screen.getByLabelText('region x'), '640');
    await user.type(screen.getByLabelText('region y'), '980');
    await user.type(screen.getByLabelText('region width'), '320');
    await user.type(screen.getByLabelText('region height'), '40');
    await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));
    expect(startMock).toHaveBeenCalledTimes(1);

    // 2 回目も領域フォームが出ている (regionAttempted で保持)
    expect(screen.getByTestId('indicators-region-form')).toBeInTheDocument();
  });

  it('treats a user cancel as a neutral notice, not a failure', () => {
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: { message: 'cancelled', hint: null, code: 'subprocess.cancelled' },
    });
    expect(screen.getByTestId('indicators-cancelled')).toHaveTextContent('検出を中断しました。');
    expect(screen.queryByTestId('indicators-error')).toBeNull();
    expect(screen.queryByTestId('indicators-region-form')).toBeNull();
    expect(screen.getByRole('button', { name: '検出を開始' })).toBeEnabled();
  });
});

describe('IndicatorsScreen a11y', () => {
  it('has no axe violations in the complete state', async () => {
    renderIndicators(completePatch());
    const container = screen.getByTestId('indicators-screen');
    expect(await axe(container)).toHaveNoViolations();
  });

  it('has no axe violations in the region fallback form', async () => {
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: {
        message: 'インジケータの探索領域を解決できませんでした。',
        hint: null,
        code: 'subprocess.exit_failed',
      },
    });
    const container = screen.getByTestId('indicators-screen');
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe('IndicatorsScreen helpers', () => {
  it('formats event timestamps as hh:mm:ss (#127)', () => {
    expect(fmtEventTime(0)).toBe('00:00:00');
    expect(fmtEventTime(5.05)).toBe('00:00:05');
    expect(fmtEventTime(65.24)).toBe('00:01:05');
    expect(fmtEventTime(3725.9)).toBe('01:02:05');
    expect(fmtEventTime(Number.NaN)).toBe('00:00:00');
    expect(fmtEventTime(-1)).toBe('00:00:00');
  });

  it('groups events by match with 試合外 last', () => {
    const groups = groupEventsByMatch(EVENTS);
    expect(groups.map((g) => g.matchIndex)).toEqual([1, 2, null]);
    expect(groups[0].events.map((e) => e.timestamp)).toEqual([5.05, 12.3]);
  });

  it('recognises only the CLI layout-resolution message as a layout failure', () => {
    expect(
      isLayoutResolutionFailure({
        message: '探索領域を解決できませんでした: band out of frame',
        hint: null,
        code: 'subprocess.exit_failed',
      }),
    ).toBe(true);
    expect(
      isLayoutResolutionFailure({
        message: '探索領域を解決できませんでした',
        hint: null,
        code: 'validation.range_invalid',
      }),
    ).toBe(false);
    expect(
      isLayoutResolutionFailure({
        message: 'python indicators subprocess exited unexpectedly',
        hint: null,
        code: 'subprocess.exit_failed',
      }),
    ).toBe(false);
    expect(isLayoutResolutionFailure(null)).toBe(false);
  });

  it('validates region inputs (integers + CLI minimum size)', () => {
    expect(validateRegionInputs(EMPTY_REGION_INPUTS)).toBe(
      'X は 0 以上の整数 (px) で入力してください',
    );
    expect(validateRegionInputs({ x: '1.5', y: '0', w: '320', h: '40' })).toBe(
      'X は 0 以上の整数 (px) で入力してください',
    );
    expect(validateRegionInputs({ x: '0', y: '0', w: '19', h: '40' })).toBe(
      '幅 (W) は 20px 以上にしてください',
    );
    expect(validateRegionInputs({ x: '0', y: '0', w: '320', h: '1' })).toBe(
      '高さ (H) は 2px 以上にしてください',
    );
    expect(validateRegionInputs({ x: '640', y: '980', w: '320', h: '40' })).toBeNull();
  });
});

describe('IndicatorsScreen persisted results (#1141)', () => {
  /**
   * `detect --indicators` は metadata.json に `events[]` を直接書く。
   * 本画面の store はここから run したときしか埋まらないので、store が idle でも
   * metadata に結果があれば「検出を開始」ではなく結果を表示する。
   */
  function renderWithMetadata(
    patch: Record<string, unknown>,
    storePatch: Partial<IndicatorsState> = {},
  ): void {
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useMetadataStore.getState().loadSample();
    const base = useMetadataStore.getState().metadata!;
    useMetadataStore.setState({
      metadata: { ...base, ...patch } as typeof base,
      filePath: METADATA_PATH,
      loadedMtimeMs: MTIME,
      dirty: false,
    });
    useAppStateStore.getState().navigate('indicators');
    useIndicatorsStore.setState({ status: 'idle', metadataPath: null, ...storePatch });
    render(<IndicatorsScreen />);
  }

  it('shows the events that detect already wrote', async () => {
    const user = userEvent.setup();
    renderWithMetadata({ events: EVENTS, indicator_layout: LAYOUT });

    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'complete');
    expect(screen.queryByRole('button', { name: '検出を開始' })).not.toBeInTheDocument();
    const summary = screen.getByTestId('indicators-summary');
    expect(summary).toHaveTextContent('KO 2');
    expect(summary).toHaveTextContent('ASSIST 2');
    expect(screen.getByTestId('indicators-layout-source')).toHaveTextContent('自動解決 (anchor)');
    expect(screen.getByTestId('indicators-group-1')).toBeInTheDocument();
    expect(screen.getByTestId('indicators-group-outside')).toBeInTheDocument();
    const toClips = screen.getByRole('button', { name: 'クリップを切り抜く' });
    await user.click(toClips);
    expect(useAppStateStore.getState().screen).toBe('clips');
  });

  it('treats an empty events array as a finished scan (0 件)', () => {
    renderWithMetadata({ events: [], indicator_layout: LAYOUT });

    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'complete');
    expect(screen.getByTestId('indicators-empty')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '検出を開始' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'クリップを切り抜く' })).not.toBeInTheDocument();
  });

  it('stays idle when metadata has no events key at all', () => {
    renderWithMetadata({});

    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.getByTestId('indicators-idle')).toBeInTheDocument();
  });

  it('explains that the scan was skipped in 詳細設定 (#1141)', () => {
    renderWithMetadata({ indicator_status: 'skipped' });

    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.getByTestId('indicators-skipped-note')).toHaveTextContent('詳細設定');
  });

  it('shows the previous failure reason from warnings[] (#1141)', () => {
    renderWithMetadata({
      indicator_status: 'failed',
      warnings: [
        {
          code: 'indicators_failed',
          severity: 'warn',
          context: { error: 'calibration failed' },
        },
      ],
    });

    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.getByTestId('indicators-previous-failure')).toHaveTextContent(
      'calibration failed',
    );
  });

  it('does not show the stage notes for legacy metadata (#1141)', () => {
    renderWithMetadata({});

    expect(screen.queryByTestId('indicators-skipped-note')).not.toBeInTheDocument();
    expect(screen.queryByTestId('indicators-previous-failure')).not.toBeInTheDocument();
  });

  // events 優先 (2026-11-22 確定): status は events が無いときの理由付け。
  it.each(['skipped', 'failed'] as const)(
    'shows the persisted events despite indicator_status=%s',
    (status) => {
      renderWithMetadata({
        events: EVENTS,
        indicator_layout: LAYOUT,
        indicator_status: status,
      });

      expect(screen.getByTestId('indicators-screen')).toHaveAttribute(
        'data-status',
        'complete',
      );
      expect(screen.queryByTestId('indicators-skipped-note')).not.toBeInTheDocument();
      expect(screen.queryByTestId('indicators-previous-failure')).not.toBeInTheDocument();
      expect(screen.getByTestId('indicators-summary')).toHaveTextContent('KO 2');
    },
  );

  it('prefers the store result for this file over the persisted one', () => {
    renderWithMetadata({ events: [], indicator_layout: LAYOUT }, completePatch());

    const summary = screen.getByTestId('indicators-summary');
    expect(summary).toHaveTextContent('KO 2');
    expect(screen.queryByTestId('indicators-empty')).not.toBeInTheDocument();
  });
});

// #1137 -- 領域フォームの help (docs/ui-interaction-spec.md §1.7)。
describe('IndicatorsScreen region help (#1137)', () => {
  const layoutError = {
    message: 'インジケータの探索領域を解決できませんでした (2 フレームの合意が取れず)。',
    hint: null,
    code: 'subprocess.exit_failed',
  };

  function renderRegionForm(): void {
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
    });
  }

  it('uses the shared region wording plus the gauge hint', async () => {
    const user = userEvent.setup();
    renderRegionForm();
    const trigger = screen.getByTestId('indicators-region-help-trigger');
    expect(trigger).toHaveAccessibleName('探索領域 X / Y / W / H の説明');
    await user.hover(trigger);
    const popover = screen.getByTestId('indicators-region-help-popover');
    expect(popover).toHaveTextContent(REGION_XYWH_HELP);
    expect(popover).toHaveTextContent('戦意値ゲージのバー本体を囲む');
    expect(popover.textContent).toBe(INDICATORS_REGION_HELP);
  });

  it('opens on keyboard focus and closes on Escape', async () => {
    const user = userEvent.setup();
    renderRegionForm();
    const trigger = screen.getByTestId('indicators-region-help-trigger');
    act(() => {
      trigger.focus();
    });
    expect(
      screen.getByTestId('indicators-region-help-popover'),
    ).toHaveTextContent('左上が原点');
    await user.keyboard('{Escape}');
    expect(screen.queryByTestId('indicators-region-help-popover')).toBeNull();
  });

  it('has no axe violations with the help popover open', async () => {
    renderRegionForm();
    act(() => {
      screen.getByTestId('indicators-region-help-trigger').focus();
    });
    const container = screen.getByTestId('indicators-screen');
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});

describe('IndicatorsScreen mutation coverage (#1303)', () => {
  it('places match_index=null last even when it appears first in the input', () => {
    const groups = groupEventsByMatch([EVENTS[3], EVENTS[0], EVENTS[1]]);
    expect(groups.map((g) => g.matchIndex)).toEqual([1, 2, null]);
  });

  it('pins EMPTY_REGION_INPUTS and validates Y/W/H labels, trimming, and minimum bounds', () => {
    expect(EMPTY_REGION_INPUTS).toEqual({ x: '', y: '', w: '', h: '' });
    expect(validateRegionInputs({ x: '0', y: '-1', w: '20', h: '2' })).toBe(
      'Y は 0 以上の整数 (px) で入力してください',
    );
    expect(validateRegionInputs({ x: '0', y: '0', w: 'x', h: '2' })).toBe(
      'W は 0 以上の整数 (px) で入力してください',
    );
    expect(validateRegionInputs({ x: '0', y: '0', w: '20', h: '' })).toBe(
      'H は 0 以上の整数 (px) で入力してください',
    );
    expect(
      validateRegionInputs({ x: ' 10 ', y: ' 20 ', w: ' 20 ', h: ' 2 ' }),
    ).toBeNull();
  });

  it('shows 不明 for null layout and 準備中 for null phase', () => {
    renderIndicators(completePatch({ layout: null }));
    expect(screen.getByTestId('indicators-layout-source')).toHaveTextContent(
      '探索領域: 不明',
    );
    cleanup();

    renderIndicators({ status: 'running', metadataPath: METADATA_PATH, phase: null });
    expect(
      screen.getByTestId('indicators-progress').querySelector(`.${styles.progressLabel}`)
        ?.textContent,
    ).toBe('準備中');
  });

  it('uses metadata.source fallback and prefers selectedVideoPath for the header path', () => {
    renderIndicators();
    expect(screen.getByTestId('indicators-path').textContent).toContain(
      '2026-04-08 21-14-05.mkv',
    );
    cleanup();

    renderIndicators();
    act(() => {
      useAppStateStore.getState().setSelectedVideoPath('D:/override/rec.mkv');
    });
    expect(screen.getByTestId('indicators-path').textContent).toContain('rec.mkv');
  });

  it('ignores null runMetadataPath in sample mode and hides progress when idle', () => {
    useMetadataStore.getState().loadSample();
    useAppStateStore.getState().navigate('indicators');
    useIndicatorsStore.setState({
      status: 'complete',
      metadataPath: null,
      events: EVENTS,
    });
    render(<IndicatorsScreen />);
    expect(screen.getByTestId('indicators-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.queryByTestId('indicators-progress')).toBeNull();
  });

  it('updates groups reactively and counts KO and ASSIST separately', () => {
    renderIndicators(completePatch({ events: [] }));
    expect(screen.queryByTestId('indicators-group-1')).toBeNull();

    act(() => {
      useIndicatorsStore.setState({ events: [EVENTS[1]] });
    });
    expect(screen.getByTestId('indicators-group-1')).toBeInTheDocument();
    const summary = screen.getByTestId('indicators-summary');
    expect(summary).toHaveTextContent('KO 1');
    expect(summary).toHaveTextContent('ASSIST 0');
  });

  it('formats progressText and clamps progress bar width across edge cases', () => {
    const cases: Array<{
      processedSeconds: number | null;
      totalSeconds: number | null;
      text: string;
      width: string;
    }> = [
      { processedSeconds: null, totalSeconds: null, text: '—', width: '0%' },
      { processedSeconds: 12, totalSeconds: null, text: '00:12 / —', width: '0%' },
      { processedSeconds: 120, totalSeconds: 600, text: '02:00 / 10:00', width: '20%' },
      { processedSeconds: 10, totalSeconds: 0, text: '00:10 / 00:00', width: '0%' },
      { processedSeconds: -10, totalSeconds: 600, text: '00:00 / 10:00', width: '0%' },
      { processedSeconds: 700, totalSeconds: 600, text: '11:40 / 10:00', width: '100%' },
    ];
    for (const c of cases) {
      renderIndicators({
        status: 'running',
        metadataPath: METADATA_PATH,
        phase: 'scanning',
        processedSeconds: c.processedSeconds,
        totalSeconds: c.totalSeconds,
      });
      const progress = screen.getByTestId('indicators-progress');
      expect(progress.querySelector(`.${styles.progressTime}`)?.textContent).toBe(c.text);
      expect(
        (progress.querySelector(`.${styles.progressFill}`) as HTMLElement).style.width,
      ).toBe(c.width);
      cleanup();
    }
  });

  it('manages regionError, regionAttempted across region/plain retries, and omits null mtime/region', async () => {
    const user = userEvent.setup();
    const layoutError = {
      message: '探索領域を解決できませんでした',
      hint: null,
      code: 'subprocess.exit_failed',
    };
    const genericError = {
      message: 'boom',
      hint: null,
      code: 'subprocess.exit_failed',
    };
    const startMock = vi.fn().mockImplementation(() => {
      useIndicatorsStore.setState({
        status: 'error',
        metadataPath: METADATA_PATH,
        error: genericError,
      });
      return Promise.reject(genericError);
    });
    renderIndicators({
      status: 'error',
      metadataPath: METADATA_PATH,
      error: layoutError,
      start: startMock,
    });

    try {
      expect(screen.queryByTestId('indicators-region-error')).toBeNull();
      await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));
      expect(screen.getByTestId('indicators-region-error')).toBeInTheDocument();
      await user.type(screen.getByLabelText('region x'), '1');
      expect(screen.queryByTestId('indicators-region-error')).toBeNull();

      await user.clear(screen.getByLabelText('region x'));
      await user.type(screen.getByLabelText('region x'), '640');
      await user.type(screen.getByLabelText('region y'), '980');
      await user.type(screen.getByLabelText('region width'), '320');
      await user.type(screen.getByLabelText('region height'), '40');
      await user.click(screen.getByRole('button', { name: 'この領域で再実行' }));
      expect(screen.getByTestId('indicators-region-form')).toBeInTheDocument();

      await user.click(screen.getByRole('button', { name: '再試行' }));
      expect(screen.queryByTestId('indicators-region-form')).toBeNull();
    } finally {
      idleState();
    }

    cleanup();
    mockInvoke.mockClear();
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators'
        ? Promise.resolve({ ...COMPLETE_RESULT, wrote_metadata: false })
        : Promise.resolve(undefined),
    );
    renderIndicators();
    useMetadataStore.setState({ loadedMtimeMs: null });
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    await screen.findByTestId('indicators-summary');
    const call = mockInvoke.mock.calls.find((c) => c[0] === 'start_indicators');
    expect(call).toBeDefined();
    const req = (call![1] as { req: Record<string, unknown> }).req;
    expect(req).not.toHaveProperty('expectedMtime');
    expect(req).not.toHaveProperty('region');
  });

  it('wires metadata-missing back button, failed-without-detail note, keys/classes/aria-label, and cancelled/error actions', async () => {
    const user = userEvent.setup();

    useAppStateStore.getState().navigate('indicators');
    render(<IndicatorsScreen />);
    await user.click(screen.getByRole('button', { name: '◀ 一覧へ' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
    cleanup();

    renderIndicators();
    const base = useMetadataStore.getState().metadata!;
    act(() => {
      useMetadataStore.setState({
        metadata: { ...base, indicator_status: 'failed', warnings: [] },
      });
    });
    expect(screen.getByTestId('indicators-previous-failure').textContent).toBe(
      '前回の KO / ASSIST 検出は失敗しました。もう一度実行できます。',
    );
    cleanup();

    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      renderIndicators(completePatch());
      const row = screen.getByTestId('indicators-event-1-0');
      expect([...row.classList]).toEqual([styles.eventRow, styles.eventRowButton]);
      expect(row).toHaveAttribute(
        'aria-label',
        'KO 00:00:05 - 00:00:05 のクリップ範囲をプレビューで調整',
      );
      expect(errorSpy).not.toHaveBeenCalled();
    } finally {
      errorSpy.mockRestore();
    }
    cleanup();

    const cancelPatch: Partial<IndicatorsState> = {
      status: 'error',
      metadataPath: METADATA_PATH,
      error: { message: 'cancelled', hint: null, code: 'subprocess.cancelled' },
    };
    mockInvoke.mockClear();
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'start_indicators'
        ? Promise.resolve({ ...COMPLETE_RESULT, wrote_metadata: false })
        : Promise.resolve(undefined),
    );
    renderIndicators(cancelPatch);
    await user.click(screen.getByRole('button', { name: '検出を開始' }));
    await screen.findByTestId('indicators-summary');
    expect(mockInvoke).toHaveBeenCalledWith('start_indicators', expect.anything());
    cleanup();

    renderIndicators(cancelPatch);
    await user.click(screen.getByRole('button', { name: '戻る' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
    cleanup();

    const errPatch: Partial<IndicatorsState> = {
      status: 'error',
      metadataPath: METADATA_PATH,
      error: { message: 'boom', hint: null, code: 'subprocess.exit_failed' },
    };
    mockInvoke.mockClear();
    renderIndicators(errPatch);
    await user.click(screen.getByRole('button', { name: '再試行' }));
    await screen.findByTestId('indicators-summary');
    expect(mockInvoke).toHaveBeenCalledWith('start_indicators', expect.anything());
    cleanup();

    renderIndicators(errPatch);
    await user.click(screen.getByRole('button', { name: '戻る' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
  });
});
