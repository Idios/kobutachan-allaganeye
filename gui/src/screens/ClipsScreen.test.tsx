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
      async (
        _name: string,
        cb: (event: { payload: unknown }) => void,
      ): Promise<() => void> => {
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
  ClipsScreen,
  DEFAULT_GAP_SECONDS,
  DEFAULT_MARGIN_SECONDS,
  buildHighlightScoreMap,
  collectClipCandidates,
  groupClipCandidates,
  planClipWindows,
  validateMargins,
} from './ClipsScreen';
import { CODEC_HELP } from '../constants/helpText';
import styles from './ClipsScreen.module.css';
import { useAppStateStore } from '../state/appStateStore';
import { useClipsStore, type ClipsResult, type ClipsState } from '../state/clipsStore';
import { useMetadataStore } from '../state/metadataStore';
import type { Highlight, HighlightEvent } from '../types/metadata.generated';

const METADATA_PATH = 'C:/x/metadata.json';

/**
 * 元の `events[]` の並び (未知 signal / 試合外を挟んで position が
 * 描画順に振り直されないことを pin する)。sample metadata の match 1 は
 * 0 - 915.5 秒なので、この 2 件はどちらも試合区間の中に収まる。
 */
const EVENTS: HighlightEvent[] = [
  {
    signal_id: 'ko_indicator',
    timestamp: 493.4,
    end: 494.9,
    score: 0.93,
    evidence: { samples: 15 },
    match_index: 1,
  },
  {
    signal_id: 'unknown_signal',
    timestamp: 500,
    end: 501,
    score: 0.5,
    evidence: {},
    match_index: 1,
  },
  {
    signal_id: 'assist_indicator',
    timestamp: 300.5,
    end: 301,
    score: 0.7,
    evidence: { samples: 4 },
    match_index: null,
  },
  {
    signal_id: 'assist_indicator',
    timestamp: 206.4,
    end: 207.9,
    score: 0.81,
    evidence: { samples: 14 },
    match_index: 1,
  },
];

const CLIPS_RESULT: ClipsResult = {
  success: 1,
  failure: 0,
  skipped: 0,
  cancelled: false,
  output_paths: ['C:/x/clips/clip_001_ko_00-08-13.mp4'],
};

/** `start()` の action を差し替えられるよう、実装を保持しておく。 */
const realStart = useClipsStore.getState().start;

function idleState(): void {
  useClipsStore.setState({
    status: 'idle',
    metadataPath: null,
    progress: null,
    result: null,
    error: null,
    start: realStart,
  });
}

function renderClips(
  patch: Partial<ClipsState> = {},
  overrides: {
    events?: HighlightEvent[];
    /** `true` で `events` キー自体を落とす (未実行 / 旧 writer の metadata)。 */
    noEventsKey?: boolean;
    filePath?: string | null;
    dirty?: boolean;
    /** `indicator_status` / `warnings` など root の追加入力 (#1141)。 */
    metadataPatch?: Record<string, unknown>;
  } = {},
): HTMLElement {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  useMetadataStore.getState().loadSample();
  const base = useMetadataStore.getState().metadata;
  if (base !== null) {
    const next: Record<string, unknown> = { ...base, ...(overrides.metadataPatch ?? {}) };
    if (overrides.noEventsKey) {
      delete next.events;
    } else {
      next.events = overrides.events ?? EVENTS;
    }
    useMetadataStore.setState({ metadata: next as unknown as typeof base });
  }
  useMetadataStore.setState({
    filePath: overrides.filePath === undefined ? METADATA_PATH : overrides.filePath,
    loadedMtimeMs: 42,
    dirty: overrides.dirty ?? false,
  });
  useAppStateStore.getState().navigate('clips');
  useClipsStore.setState({
    ...patch,
    failures: patch.failures ?? [],
    metadataPath:
      'metadataPath' in patch
        ? (patch.metadataPath ?? null)
        : (overrides.filePath === undefined ? METADATA_PATH : overrides.filePath),
  });
  const { container } = render(<ClipsScreen />);
  return container;
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockImplementation((cmd: string) => {
    if (cmd === 'start_clips') return Promise.resolve(CLIPS_RESULT);
    // 実行前の mtime 照合 (一致していればそのまま実行)。
    if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
    return Promise.resolve(undefined);
  });
  mockListen.mockClear();
  progressHandlers.length = 0;
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  idleState();
});

// ── Pure helpers ────────────────────────────────────────────────────────────

describe('collectClipCandidates', () => {
  it('keeps the original 1-based position of metadata.events', () => {
    const candidates = collectClipCandidates(EVENTS);
    expect(candidates.map((c) => c.position)).toEqual([1, 4]);
  });

  it('drops unknown signal_id and match_index === null', () => {
    const candidates = collectClipCandidates(EVENTS);
    expect(candidates.map((c) => c.event.signal_id)).toEqual([
      'ko_indicator',
      'assist_indicator',
    ]);
  });

  it('returns [] when events are missing', () => {
    expect(collectClipCandidates(undefined)).toEqual([]);
    expect(collectClipCandidates([])).toEqual([]);
  });
});

describe('groupClipCandidates', () => {
  it('groups by match_index and sorts each group by timestamp', () => {
    const groups = groupClipCandidates(collectClipCandidates(EVENTS));
    expect(groups).toHaveLength(1);
    expect(groups[0].matchIndex).toBe(1);
    expect(groups[0].candidates.map((c) => c.event.timestamp)).toEqual([206.4, 493.4]);
    // position は描画順で振り直されない (元の events[] の位置のまま)
    expect(groups[0].candidates.map((c) => c.position)).toEqual([4, 1]);
  });

  it('sorts match groups ascending', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], match_index: 5 },
      { ...EVENTS[0], timestamp: 100, end: 101, match_index: 2 },
    ];
    const groups = groupClipCandidates(collectClipCandidates(events));
    expect(groups.map((g) => g.matchIndex)).toEqual([2, 5]);
  });

  it('sorts each group by highlight score when scores are given (#135)', () => {
    const base = EVENTS[0];
    const candidates = [
      { event: { ...base, timestamp: 200, match_index: 1 }, position: 1 },
      { event: { ...base, timestamp: 100, match_index: 1 }, position: 2 },
      { event: { ...base, timestamp: 300, match_index: 1 }, position: 3 },
      { event: { ...base, timestamp: 50, match_index: 1 }, position: 4 },
      { event: { ...base, timestamp: 40, match_index: 1 }, position: 5 },
    ];
    const scores = new Map([
      [1, { score: 0.5, rank: 2 }],
      [2, { score: 0.5, rank: 2 }],
      [3, { score: 0.9, rank: 1 }],
      // position 4 / 5 はスコア無し -> 末尾 (時刻順)
    ]);
    const groups = groupClipCandidates(candidates, scores);
    expect(groups[0].candidates.map((c) => c.position)).toEqual([3, 2, 1, 5, 4]);
  });

  // #1229 review 2-9: 録画全体の 1 位が一覧の下に埋もれない。
  it('orders match groups by their best score, highest first', () => {
    const base = EVENTS[0];
    const candidates = [
      { event: { ...base, timestamp: 200, match_index: 1 }, position: 1 },
      { event: { ...base, timestamp: 900, match_index: 2 }, position: 2 },
    ];
    const scores = new Map([
      [1, { score: 0.2, rank: 2 }],
      [2, { score: 0.9, rank: 1 }],
    ]);
    expect(groupClipCandidates(candidates, scores).map((g) => g.matchIndex)).toEqual([
      2, 1,
    ]);
  });

  it('breaks a best-score tie by match index', () => {
    const base = EVENTS[0];
    const candidates = [
      { event: { ...base, timestamp: 200, match_index: 5 }, position: 1 },
      { event: { ...base, timestamp: 900, match_index: 2 }, position: 2 },
    ];
    const scores = new Map([
      [1, { score: 0.7, rank: 1 }],
      [2, { score: 0.7, rank: 1 }],
    ]);
    expect(groupClipCandidates(candidates, scores).map((g) => g.matchIndex)).toEqual([
      2, 5,
    ]);
  });

  it('uses the best score inside a group, not the lowest', () => {
    const base = EVENTS[0];
    const candidates = [
      { event: { ...base, timestamp: 100, match_index: 1 }, position: 1 },
      { event: { ...base, timestamp: 110, match_index: 1 }, position: 2 },
      { event: { ...base, timestamp: 900, match_index: 2 }, position: 3 },
    ];
    const scores = new Map([
      [1, { score: 0.9, rank: 1 }],
      [2, { score: 0.1, rank: 3 }],
      [3, { score: 0.5, rank: 2 }],
    ]);
    // group 1 best = 0.9 -> first (a min would put it after group 2).
    expect(groupClipCandidates(candidates, scores).map((g) => g.matchIndex)).toEqual([
      1, 2,
    ]);
  });

  it('treats a group without scores as lowest priority', () => {
    const base = EVENTS[0];
    const candidates = [
      { event: { ...base, timestamp: 200, match_index: 1 }, position: 1 },
      { event: { ...base, timestamp: 900, match_index: 2 }, position: 2 },
    ];
    // group 1 has no score (best = -1) and must sort after the scored group even
    // when the score is small.
    const scores = new Map([[2, { score: 0.15, rank: 1 }]]);
    expect(groupClipCandidates(candidates, scores).map((g) => g.matchIndex)).toEqual([
      2, 1,
    ]);
  });
});

describe('buildHighlightScoreMap (#135)', () => {
  const highlights: Highlight[] = [
    {
      index: 1,
      match_index: 1,
      start: 493.4,
      end: 494.9,
      score: 0.9,
      event_positions: [1],
      signal_ids: ['ko_indicator'],
    },
    {
      index: 2,
      match_index: 1,
      start: 206.4,
      end: 207.9,
      score: 0.5,
      event_positions: [4, 4],
      signal_ids: ['assist_indicator'],
    },
  ];

  it('maps event positions to score and rank', () => {
    const map = buildHighlightScoreMap(highlights);
    expect(map.get(1)).toEqual({ score: 0.9, rank: 1 });
    expect(map.get(4)).toEqual({ score: 0.5, rank: 2 });
  });

  it('keeps the higher score when an event appears in several highlights', () => {
    const map = buildHighlightScoreMap([
      ...highlights,
      { ...highlights[0], index: 3, score: 0.99, event_positions: [1] },
    ]);
    expect(map.get(1)).toEqual({ score: 0.99, rank: 3 });
  });

  it('keeps the first rank when an event appears in highlights with equal scores', () => {
    const map = buildHighlightScoreMap([
      { ...highlights[0], index: 1, score: 0.5, event_positions: [1] },
      { ...highlights[0], index: 2, score: 0.5, event_positions: [1] },
    ]);
    expect(map.get(1)).toEqual({ score: 0.5, rank: 1 });
  });

  it('returns an empty map when highlights are absent', () => {
    expect(buildHighlightScoreMap(undefined).size).toBe(0);
  });
});


describe('planClipWindows (CLI plan_clips の鏡)', () => {
  const MATCHES = [
    { index: 1, start_time: 0, end_time: 915.5 },
    { index: 2, start_time: 1129.5, end_time: 2089.375 },
  ];

  /** CLI と同じ 0.01 秒丸め後の値を比較する。 */
  function expectWindow(
    windows: ReturnType<typeof planClipWindows>,
    position: number,
    start: number,
    end: number,
  ): void {
    const window = windows.get(position);
    expect(window).toBeDefined();
    expect(window!.start).toBeCloseTo(start, 6);
    expect(window!.end).toBeCloseTo(end, 6);
  }

  it('expands each isolated event by pre / post', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 300, end: 301 },
      { ...EVENTS[0], timestamp: 400, end: 401 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 290, 311);
    expectWindow(windows, 2, 390, 411);
  });

  // #1229 review 1-1: gap を超えていても、前後マージンを付けた区間が
  // 重なるイベントは同じクリップにまとめる (重複クリップを作らない)。
  it('merges events whose margined windows overlap', () => {
    const windows = planClipWindows(EVENTS, MATCHES, 10, 10);
    expectWindow(windows, 1, 483.4, 511);
    expectWindow(windows, 2, 483.4, 511);
  });

  it('merges neighbours within gap into one window (CLI default 5 s)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 300, end: 301 },
      { ...EVENTS[0], timestamp: 303, end: 304 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 290, 314);
    expectWindow(windows, 2, 290, 314);
  });

  it('does not merge when the margined windows do not overlap', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 300, end: 301 },
      { ...EVENTS[0], timestamp: 340, end: 341 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 290, 311);
    expectWindow(windows, 2, 330, 351);
  });

  // #1139: metadata に保存されたユーザー指定の区間を優先する。
  it('uses a persisted clip_start / clip_end override as-is (#1139)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], clip_start: 470, clip_end: 500 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 470, 500);
  });

  it('does not merge an overridden event with its neighbours (#1139)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 300, end: 301, clip_start: 295, clip_end: 310 },
      { ...EVENTS[0], timestamp: 303, end: 304 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 295, 310); // 上書きは単独
    expectWindow(windows, 2, 293, 314); // 隣は自動 (pre/post 付き)
  });

  it('clamps an override to the match span (#1139)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 1300, end: 1301, match_index: 2, clip_start: 1100, clip_end: 1400 },
    ];
    const windows = planClipWindows(events, MATCHES, 0, 0);
    expectWindow(windows, 1, 1129.5, 1400);
  });

  it('ignores an invalid override (half-specified / reversed) (#1139)', () => {
    const half: HighlightEvent[] = [{ ...EVENTS[0], clip_start: 400 }];
    expectWindow(planClipWindows(half, MATCHES, 10, 10), 1, 483.4, 504.9);

    const reversed: HighlightEvent[] = [
      { ...EVENTS[0], clip_start: 500, clip_end: 490 },
    ];
    expectWindow(planClipWindows(reversed, MATCHES, 10, 10), 1, 483.4, 504.9);
  });

  it('clamps to the match span', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 5, end: 6 },
      { ...EVENTS[0], timestamp: 900, end: 910 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 1, 0, 16);
    expectWindow(windows, 2, 890, 915.5);
  });

  it('drops events outside every match span', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 1200, end: 1201, match_index: 2 },
    ];
    // match 2 は 1129.5 からなので収まる。存在しない match 9 は span が無いので落ちる。
    const windows = planClipWindows(
      [...events, { ...EVENTS[0], timestamp: 50, end: 51, match_index: 9 }],
      MATCHES,
      10,
      10,
    );
    expect(windows.size).toBe(1);
    expectWindow(windows, 1, 1190, 1211);
  });

  it('returns no window when the clamp leaves nothing', () => {
    // match 2 は 1129.5 からだが、イベントは 100 秒台 -> end < start でクリップにならない。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 110, end: 111, match_index: 2 },
    ];
    expect(planClipWindows(events, MATCHES, 10, 10).size).toBe(0);
  });

  // CLI は round(...,2) してから 0 幅を判定する。GUI も同じ round2 を適用する (N20)。
  it('drops windows narrower than 0.01 s (CLI rounding would collapse them)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 1129.621, end: 1129.624, match_index: 2 },
    ];
    expect(planClipWindows(events, MATCHES, 0, 0).size).toBe(0);
  });

  // 明示区間は CLI が端点を丸めてから判定し、丸めた値を返す (codex review 2026-11-17 / N20)。
  it('keeps an explicit window narrower than 0.01 s when rounding keeps it', () => {
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        timestamp: 100.004,
        end: 100.011,
        clip_start: 100.004,
        clip_end: 100.011,
      },
    ];
    const windows = planClipWindows(events, MATCHES, 0, 0);
    expectWindow(windows, 1, 100, 100.01);
  });

  it('writes a raw sub-centisecond auto window when rounding widens it (N20)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 500.004, end: 500.0139 },
    ];
    const windows = planClipWindows(events, MATCHES, 0, 0);
    expectWindow(windows, 1, 500, 500.01);
  });

  it('keeps windows of 0.01 s or wider (CLI writes them)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 1300, end: 1300.02, match_index: 2 },
    ];
    const windows = planClipWindows(events, MATCHES, 0, 0);
    expectWindow(windows, 1, 1300, 1300.02);
  });

  it('counts unknown signal_id events in the merge (CLI does)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 300, end: 301 },
      { ...EVENTS[1], timestamp: 303, end: 304 },
    ];
    const windows = planClipWindows(events, MATCHES, 10, 10);
    expectWindow(windows, 2, 290, 314);
  });
});

describe('validateMargins', () => {
  it('accepts 0 and positive decimal seconds', () => {
    expect(validateMargins('0', '10')).toBeNull();
    expect(validateMargins('2.5', '0.5')).toBeNull();
  });

  it('rejects negative / non-numeric / empty / exponent', () => {
    expect(validateMargins('-1', '10')).toContain('前');
    expect(validateMargins('10', 'abc')).toContain('後');
    expect(validateMargins('', '10')).toContain('前');
    expect(validateMargins('1e3', '10')).toContain('前');
  });
});

// ── Screen ──────────────────────────────────────────────────────────────────

describe('ClipsScreen idle', () => {
  it('lists KO / ASSIST candidates with hh:mm:ss ranges and clip windows', () => {
    renderClips();
    expect(screen.getByTestId('clips-screen')).toHaveAttribute('data-status', 'idle');

    const ko = screen.getByTestId('clips-candidate-1');
    expect(within(ko).getByText('KO')).toBeInTheDocument();
    expect(within(ko).getByText('00:08:13 - 00:08:14')).toBeInTheDocument();

    const assist = screen.getByTestId('clips-candidate-4');
    expect(within(assist).getByText('ASSIST')).toBeInTheDocument();
    // 前後 10 秒 (既定) の範囲が出る
    expect(within(assist).getByText(/範囲 00:03:16 - 00:03:37/)).toBeInTheDocument();
  });

  it('shows the written window (merged neighbours share one range)', () => {
    // 512.1 と 515.5 の ASSIST は前後マージン (10+10) 込みで重なるので 1 本になる。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'assist_indicator', timestamp: 512.1, end: 513.6 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 515.5, end: 517.0 },
    ];
    renderClips({}, { events });
    const first = screen.getByTestId('clips-candidate-1');
    const second = screen.getByTestId('clips-candidate-2');
    // 束ねた区間 (502.1 - 527.0) を両方の行が同じように見せる
    expect(within(first).getByText(/範囲 00:08:22 - 00:08:47/)).toBeInTheDocument();
    expect(within(second).getByText(/範囲 00:08:22 - 00:08:47/)).toBeInTheDocument();
  });

  it('disables 切り抜く on the 2nd row of a shared clip (#1229 R6)', () => {
    // 同じクリップを共有する 2 行目以降で [切り抜く] を押すと、同じファイル名で
    // exit 5 になる。先頭以外は無効にし、理由を出す。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'assist_indicator', timestamp: 512.1, end: 513.6 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 515.5, end: 517.0 },
    ];
    renderClips({}, { events });
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    expect(screen.getByTestId('clips-cut-2')).toBeDisabled();
    expect(screen.getByTestId('clips-shared-2')).toBeInTheDocument();
    // 先頭の行には共有の注記 / title を出さない。
    expect(screen.getByTestId('clips-cut-1')).not.toHaveAttribute('title');
    expect(screen.getByTestId('clips-cut-2')).toHaveAttribute(
      'title',
      '同じクリップの先頭の行で切り抜けます',
    );
  });

  it('renders the manual badge only on rows with clip_start / clip_end', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], clip_start: 490, clip_end: 496 },
      EVENTS[3],
    ];
    renderClips({}, { events });
    expect(screen.getByTestId('clips-manual-1')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-manual-4')).not.toBeInTheDocument();
  });

  it('does not render the manual badge for a manual range outside the match (ae-eval6)', () => {
    // 試合 1 は 0-915.5 秒。範囲が試合外なら planner は自動範囲に戻すのでバッジも出さない。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], clip_start: 2000, clip_end: 2100 },
      EVENTS[3],
    ];
    renderClips({}, { events });
    expect(screen.queryByTestId('clips-manual-1')).not.toBeInTheDocument();
  });

  it('does not treat two explicit clips with the same range as shared', () => {
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        signal_id: 'assist_indicator',
        timestamp: 300,
        end: 301,
        clip_start: 290,
        clip_end: 310,
      },
      {
        ...EVENTS[3],
        signal_id: 'assist_indicator',
        timestamp: 320,
        end: 321,
        clip_start: 290,
        clip_end: 310,
      },
    ];
    renderClips({}, { events });
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-1')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-shared-2')).not.toBeInTheDocument();
  });

  it('keeps a visible row cuttable when a hidden unknown-signal event shares its clip', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[1], signal_id: 'unknown_signal', timestamp: 500, end: 501 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 510, end: 511 },
    ];
    renderClips({}, { events });
    // 未知 signal の position 1 は一覧に出ない。見えている position 2 が代表になる。
    expect(screen.queryByTestId('clips-candidate-1')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-2')).not.toBeInTheDocument();
  });

  it('shows 範囲外 and disables the row when the clip would be empty', () => {
    // match 2 は 1129.5 秒から。イベントを 110 秒台に置くとクランプで 0 幅になる。
    const events: HighlightEvent[] = [{ ...EVENTS[0], timestamp: 110, end: 111, match_index: 2 }];
    renderClips({}, { events });
    const row = screen.getByTestId('clips-candidate-1');
    expect(within(row).getByText('範囲外')).toBeInTheDocument();
    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    expect(screen.getByTestId('clips-preview-1')).toBeDisabled();
    // 範囲外の行は「同じクリップに含まれます」を出さない (代表位置が無い)。
    expect(screen.queryByTestId('clips-shared-1')).toBeNull();
  });

  it('uses the CLI default gap for the displayed window', () => {
    expect(DEFAULT_GAP_SECONDS).toBe(0);
  });

  it('shows the default margins in the inputs', () => {
    renderClips();
    expect(screen.getByLabelText('前 (秒)')).toHaveValue(DEFAULT_MARGIN_SECONDS);
    expect(screen.getByLabelText('後 (秒)')).toHaveValue(DEFAULT_MARGIN_SECONDS);
    expect(screen.getByLabelText('束ね (秒)')).toHaveValue(DEFAULT_GAP_SECONDS);
  });

  it('counts events outside every match and does not list them', () => {
    renderClips();
    expect(screen.getByTestId('clips-outside-note')).toHaveTextContent(
      '1 件は試合区間の外にあるため切り抜けません',
    );
    // 試合外の ASSIST (position 3) は行にならない
    expect(screen.queryByTestId('clips-candidate-3')).not.toBeInTheDocument();
  });

  it('explains an empty candidate list and links to indicators', () => {
    renderClips({}, { events: [] });
    expect(screen.getByTestId('clips-empty')).toHaveAttribute('data-reason', 'no-events');
    // 走査済みで 0 件なので「先に検出してください」ではなく再検出に誘導する。
    expect(screen.getByRole('button', { name: '⬦ KO / ASSIST を再検出' })).toBeInTheDocument();
  });

  it('shows the metadata-missing note when nothing is loaded', () => {
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    render(<ClipsScreen />);
    expect(screen.getByTestId('clips-metadata-missing')).toBeInTheDocument();
  });

  it('戻る navigates back to complete', async () => {
    const user = userEvent.setup();
    renderClips();
    await user.click(screen.getByRole('button', { name: '◀ 一覧へ' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
  });
});

describe('ClipsScreen empty-state reasons (#1141)', () => {
  it('explains a failed indicator scan with the warning detail', () => {
    renderClips(
      {},
      {
        noEventsKey: true,
        metadataPatch: {
          indicator_status: 'failed',
          warnings: [
            {
              code: 'indicators_failed',
              severity: 'warn',
              context: { error: 'calibration failed' },
            },
          ],
        },
      },
    );
    expect(screen.getByTestId('clips-empty')).toHaveAttribute(
      'data-reason',
      'indicator-failed',
    );
    expect(screen.getByTestId('clips-empty-detail')).toHaveTextContent(
      'calibration failed',
    );
    expect(
      screen.getByRole('button', { name: '⬦ KO / ASSIST を検出' }),
    ).toBeInTheDocument();
  });

  it('names the 詳細設定 OFF path when the scan was skipped', () => {
    renderClips(
      {},
      { noEventsKey: true, metadataPatch: { indicator_status: 'skipped' } },
    );
    expect(screen.getByTestId('clips-empty')).toHaveAttribute(
      'data-reason',
      'indicator-skipped',
    );
    expect(screen.getByTestId('clips-empty')).toHaveTextContent('詳細設定');
  });

  it('stays neutral for legacy metadata without indicator_status', () => {
    renderClips({}, { noEventsKey: true });
    expect(screen.getByTestId('clips-empty')).toHaveAttribute(
      'data-reason',
      'not-scanned',
    );
    expect(screen.getByTestId('clips-empty-detail')).toHaveTextContent(
      '詳細設定で OFF のまま検出した場合もここに出ます',
    );
  });

  it('explains that the detected events are outside every match', () => {
    renderClips({}, { events: [{ ...EVENTS[2] }] });
    expect(screen.getByTestId('clips-empty')).toHaveAttribute(
      'data-reason',
      'no-usable-events',
    );
    expect(
      screen.getByRole('button', { name: '⬦ KO / ASSIST の一覧を見る' }),
    ).toBeInTheDocument();
  });

  it('hides the empty-state action in sample mode', () => {
    renderClips({}, { events: [], filePath: null });
    expect(screen.getByTestId('clips-empty')).toHaveAttribute('data-reason', 'no-events');
    expect(
      screen.queryByRole('button', { name: '⬦ KO / ASSIST を再検出' }),
    ).not.toBeInTheDocument();
  });

  // events 優先 (2026-11-22 確定): status は events が無いときの理由付け。
  it.each(['skipped', 'failed'] as const)(
    'lists candidates despite indicator_status=%s (events 優先)',
    (status) => {
      renderClips({}, { metadataPatch: { indicator_status: status } });
      expect(screen.queryByTestId('clips-empty')).not.toBeInTheDocument();
      expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    },
  );
});

describe('ClipsScreen run guards', () => {
  it('disables 切り抜く in sample mode with a reason', () => {
    renderClips({}, { filePath: null }); // sample mode (filePath === null)
    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    expect(screen.getByTestId('clips-run-disabled')).toHaveTextContent(
      'サンプル動画では切り抜きを実行できません',
    );
  });

  it('disables 切り抜く while metadata edits are unapplied', () => {
    renderClips({}, { dirty: true });
    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    expect(screen.getByTestId('clips-run-disabled')).toHaveTextContent(
      '未適用の編集があります',
    );
  });

  it('does not show another file\'s progress and blocks 切り抜く (#1141)', () => {
    renderClips({
      status: 'running',
      metadataPath: 'C:/other/metadata.json',
    });
    // 別ファイルの進捗は見せない (自ファイルの候補一覧は読める)。
    expect(screen.queryByTestId('clips-progress')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-run-disabled')).toHaveTextContent('別の動画');
    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    // 逃げ道 ([中断]) は出す (store が run の重なりを拒否するため)。
    expect(screen.getByTestId('clips-other-file-cancel')).toBeInTheDocument();
  });

  it('shows the progress when the run belongs to this file', () => {
    renderClips({ status: 'running', metadataPath: METADATA_PATH });
    expect(screen.getByTestId('clips-progress')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-other-file-cancel')).not.toBeInTheDocument();
  });

  it('reports invalid margins instead of seeking or invoking the CLI', async () => {
    const user = userEvent.setup();
    renderClips();
    const pre = screen.getByLabelText('前 (秒)');
    await user.clear(pre);
    await user.type(pre, 'abc');
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(screen.getByTestId('clips-margins-error')).toHaveTextContent(
      '前 は 0 以上の秒数',
    );
    expect(mockInvoke).not.toHaveBeenCalled();
    expect(useAppStateStore.getState().screen).toBe('clips');
  });

  // codex review 2026-11-17: CLI は disk の metadata.json を読むので、load 後に
  // 外から `events[]` が書き換えられていたら位置が別のイベントを指す。
  it('refuses to cut when metadata.json changed on disk since load', async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(999); // load 時 (42) と違う
      return Promise.resolve(undefined);
    });
    renderClips();
    await user.click(screen.getByTestId('clips-cut-1'));

    expect(mockInvoke).not.toHaveBeenCalledWith('start_clips', expect.anything());
    expect(screen.getByTestId('clips-stale-note')).toHaveTextContent(
      'metadata.json が外部で更新されていた',
    );
  });

  it('refuses to cut when mtime cannot be verified', async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation((cmd: string) =>
      cmd === 'get_metadata_mtime'
        ? Promise.reject(new Error('nope'))
        : Promise.resolve(undefined),
    );
    renderClips();
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).not.toHaveBeenCalledWith('start_clips', expect.anything());
    expect(screen.getByTestId('clips-stale-note')).toBeInTheDocument();
  });
});

describe('ClipsScreen actions', () => {
  it('確認 opens preview with the clip range and a one-shot seek', async () => {
    const user = userEvent.setup();
    renderClips();
    await user.click(screen.getByTestId('clips-preview-1'));

    const app = useAppStateStore.getState();
    expect(app.screen).toBe('preview');
    expect(app.selectedMatchIndex).toBe(1);
    expect(app.clipRange).toEqual({
      start: 483.4,
      end: 511,
      matchIndex: 1,
      position: 1,
      // #1156: 「自動範囲に戻したときの区間」(束ね + クランプ込み)。
      baseline: { start: 483.4, end: 511, bundled: 2 },
    });
    expect(app.pendingSeekSeconds).toBe(483.4);
  });

  it('確認 uses the edited margins', async () => {
    const user = userEvent.setup();
    renderClips();
    const post = screen.getByLabelText('後 (秒)');
    await user.clear(post);
    await user.type(post, '3');
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(useAppStateStore.getState().clipRange).toEqual({
      start: 483.4,
      end: 504,
      matchIndex: 1,
      position: 1,
      // baseline も編集後の前後秒数 (post=3) で引く。
      baseline: { start: 483.4, end: 504, bundled: 2 },
    });
  });

  it('keeps the edited margins across a remount (#1156)', async () => {
    const user = userEvent.setup();
    renderClips();
    const post = screen.getByLabelText('後 (秒)');
    await user.clear(post);
    await user.type(post, '3');

    // preview へ遷移して戻ると ClipsScreen は unmount される (#1156 レビュー指摘 1)。
    cleanup();
    render(<ClipsScreen />);

    expect((screen.getByLabelText('後 (秒)') as HTMLInputElement).value).toBe('3');
    expect(screen.getByTestId('clips-candidate-1').textContent).toContain(
      '20.6 秒',
    );
  });

  it('切り抜く invokes start_clips with the 1-based events[] position', async () => {
    const user = userEvent.setup();
    renderClips();
    await user.click(screen.getByTestId('clips-cut-4'));

    expect(mockInvoke).toHaveBeenCalledWith('start_clips', {
      req: {
        metadataPath: METADATA_PATH,
        pre: 10,
        post: 10,
        gap: 0,
        codec: 'copy',
        eventIndexes: [4],
        overwrite: false,
        // read-time CAS (読み取り前後の mtime 一致を CLI が検証する)
        expectedMtime: 42,
      },
    });
  });

  it('passes the selected codec', async () => {
    const user = userEvent.setup();
    renderClips();
    await user.selectOptions(screen.getByLabelText('形式'), 'h264');
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({ req: expect.objectContaining({ codec: 'h264' }) }),
    );
  });

  // #1131 受け入れ条件: 束ね幅 (--gap) も GUI から変えられる。
  it('uses the edited 束ね value for the display and start_clips', async () => {
    const user = userEvent.setup();
    // 前後マージン (10 + 10) では重ならない 60 秒差の 2 件を使う。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'assist_indicator', timestamp: 500, end: 501.5 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 560, end: 561.5 },
    ];
    renderClips({}, { events });
    // 既定 (gap 5) では束ねられず、1 行目は自分の前後だけになる。
    expect(
      within(screen.getByTestId('clips-candidate-1')).getByText(
        /範囲 00:08:10 - 00:08:31/,
      ),
    ).toBeInTheDocument();

    const gap = screen.getByLabelText('束ね (秒)');
    expect(gap).toHaveValue(DEFAULT_GAP_SECONDS);
    await user.clear(gap);
    await user.type(gap, '100');

    // 束ね幅 100 秒なら 2 件が 1 本にまとまる。
    expect(
      within(screen.getByTestId('clips-candidate-1')).getByText(
        /範囲 00:08:10 - 00:09:31/,
      ),
    ).toBeInTheDocument();

    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({ req: expect.objectContaining({ gap: 100 }) }),
    );
  });

  it('reports an invalid 束ね value instead of invoking the CLI', async () => {
    const user = userEvent.setup();
    renderClips();
    const gap = screen.getByLabelText('束ね (秒)');
    await user.clear(gap);
    await user.type(gap, '-1');

    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    expect(screen.getByTestId('clips-run-disabled')).toHaveTextContent(
      '束ね は 0 以上の秒数',
    );
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(screen.getByTestId('clips-margins-error')).toHaveTextContent(
      '束ね は 0 以上の秒数',
    );
    expect(mockInvoke).not.toHaveBeenCalledWith('start_clips', expect.anything());
  });

  // #1131 受け入れ条件: copy がキーフレームに丸められることを UI で明示する。
  it('explains that copy clips snap to keyframes', async () => {
    const user = userEvent.setup();
    renderClips();
    expect(screen.getByTestId('clips-copy-note')).toHaveTextContent('キーフレーム');

    await user.selectOptions(screen.getByLabelText('形式'), 'h264');
    expect(screen.queryByTestId('clips-copy-note')).not.toBeInTheDocument();
  });

  it('shows the written paths after a successful run', async () => {
    const user = userEvent.setup();
    renderClips();
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(screen.getByTestId('clips-result')).toHaveTextContent('成功 1');
    expect(screen.getByText('C:\\x\\clips\\clip_001_ko_00-08-13.mp4')).toBeInTheDocument();
    // 2-2: 保存先を出し、[フォルダを開く] で explorer を呼ぶ。
    expect(screen.getByTestId('clips-output-dir')).toHaveTextContent('C:\\x\\clips');
    await user.click(screen.getByTestId('clips-open-folder'));
    expect(mockInvoke).toHaveBeenCalledWith('open_folder_in_explorer', {
      path: 'C:\\x\\clips',
    });
  });

  it('shows an error when opening the output folder fails', async () => {
    const user = userEvent.setup();
    renderClips({ status: 'complete', result: CLIPS_RESULT });
    expect(screen.queryByTestId('clips-open-folder-error')).not.toBeInTheDocument();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'open_folder_in_explorer') {
        return Promise.reject({ code: 'io.open_failed', message: 'explorer failed' });
      }
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-open-folder'));
    const alert = await screen.findByTestId('clips-open-folder-error');
    expect(alert).toHaveTextContent('explorer failed');
    expect(alert.textContent).not.toContain('null');
    // hint があるときは括弧内に併記する (ae-eval6 gui-flows-04)
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'open_folder_in_explorer') {
        return Promise.reject({
          code: 'io.path_too_long',
          message: 'パスが長すぎます',
          hint: '短くしてください',
        });
      }
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-open-folder'));
    expect(await screen.findByTestId('clips-open-folder-error')).toHaveTextContent(
      'パスが長すぎます（短くしてください）',
    );
    // 成功したら以前のエラー表示を消す。
    mockInvoke.mockImplementation(() => Promise.resolve(undefined));
    await user.click(screen.getByTestId('clips-open-folder'));
    expect(screen.queryByTestId('clips-open-folder-error')).not.toBeInTheDocument();
  });
});

describe('ClipsScreen running / result / error', () => {
  it('lists per-clip failure reasons after the run (#1229 review 2-3)', () => {
    renderClips({
      status: 'error',
      error: { message: 'boom', hint: null, code: 'subprocess.exit_failed' },
      result: {
        success: 0,
        failure: 1,
        skipped: 0,
        cancelled: false,
        output_paths: [],
      },
      failures: [{ matchIndex: 2, message: 'source video not found' }],
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent(
      'クリップ 2: source video not found',
    );
  });

  it('does not show the output folder when no clips were written', () => {
    renderClips({
      status: 'complete',
      result: { success: 0, failure: 0, skipped: 0, cancelled: false, output_paths: [] },
    });
    expect(screen.getByTestId('clips-result')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-output-dir')).toBeNull();
    expect(screen.queryByTestId('clips-open-folder')).toBeNull();
  });

  it('shows failure reasons after a partial success too (#1229 review 2-3)', () => {
    renderClips({
      status: 'complete',
      result: { success: 1, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
      failures: [{ matchIndex: 4, message: 'encode failed' }],
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent(
      'クリップ 4: encode failed',
    );
  });

  it('hides failure reasons of a different metadata.json (#1229 review 2-3)', () => {
    renderClips({
      status: 'complete',
      result: CLIPS_RESULT,
      failures: [{ matchIndex: 1, message: 'boom' }],
      metadataPath: 'C:/other/metadata.json',
    });
    expect(screen.queryByTestId('clips-failures')).not.toBeInTheDocument();
  });

  it('hides the failure block when there are no failures', () => {
    renderClips({ status: 'complete', result: CLIPS_RESULT });
    expect(screen.queryByTestId('clips-failures')).not.toBeInTheDocument();
  });

  it('hides the failure block while the run is still active', () => {
    renderClips({
      status: 'running',
      failures: [{ matchIndex: 1, message: 'boom' }],
    });
    expect(screen.queryByTestId('clips-failures')).not.toBeInTheDocument();
  });

  it('shows the error hint when the CLI provides one', () => {
    renderClips({
      status: 'error',
      error: {
        message: 'cannot move out.mp4',
        hint: 'Close the file in other applications and retry.',
        code: 'subprocess.exit_failed',
      },
    });
    expect(
      screen.getByText('Close the file in other applications and retry.'),
    ).toBeInTheDocument();
  });

  it('shows progress and cancels via 中断', async () => {
    const user = userEvent.setup();
    renderClips({
      status: 'running',
      progress: { match_index: 2, percent: 42.5, stage: 'encoding' },
    });
    const progress = screen.getByTestId('clips-progress');
    expect(progress).toHaveTextContent('clip 002');
    expect(progress).toHaveTextContent('43%');

    await user.click(screen.getByRole('button', { name: '中断' }));
    expect(mockInvoke).toHaveBeenCalledWith('kill_tracked_processes');
  });

  it('hides the complete result of a different metadata.json', () => {
    renderClips({
      status: 'complete',
      result: CLIPS_RESULT,
      metadataPath: 'C:/other/metadata.json',
    });
    expect(screen.getByTestId('clips-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.queryByTestId('clips-result')).not.toBeInTheDocument();
  });

  it('hides the error of a different metadata.json', () => {
    renderClips({
      status: 'error',
      error: { message: 'boom', hint: null, code: 'subprocess.exit_failed' },
      metadataPath: 'C:/other/metadata.json',
    });
    expect(screen.getByTestId('clips-screen')).toHaveAttribute('data-status', 'idle');
    expect(screen.queryByTestId('clips-error')).not.toBeInTheDocument();
  });

  it('offers an overwrite retry only for an existing-output failure', async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'validation.range_invalid',
          message: '1 clip output(s) already exist (e.g. C:/x/clips/clip_001.mp4)',
          hint: '入力された数値が許容範囲外です。',
        });
      }
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      return Promise.resolve(undefined);
    });
    renderClips();
    await user.click(screen.getByTestId('clips-cut-1'));

    const retry = await screen.findByTestId('clips-overwrite-retry');
    // 再実行は成功させる (上書きフラグだけを検証する)
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'start_clips') return Promise.resolve(CLIPS_RESULT);
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      return Promise.resolve(undefined);
    });
    await user.click(retry);

    expect(mockInvoke).toHaveBeenLastCalledWith(
      'start_clips',
      expect.objectContaining({ req: expect.objectContaining({ overwrite: true }) }),
    );
  });

  it('disables the overwrite retry while metadata has unapplied edits', async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'validation.range_invalid',
          message: '1 clip output(s) already exist',
          hint: null,
        });
      }
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      return Promise.resolve(undefined);
    });
    renderClips();
    await user.click(screen.getByTestId('clips-cut-1'));
    const retry = await screen.findByTestId('clips-overwrite-retry');
    expect(retry).toBeEnabled();

    // 未適用の編集が入ったら上書き再実行も止まる (dirty ガードを迂回させない)。
    await act(async () => {
      useMetadataStore.setState({ dirty: true });
    });
    expect(screen.getByTestId('clips-overwrite-retry')).toBeDisabled();
  });

  it('does not offer the overwrite retry for other failures', () => {
    renderClips({
      status: 'error',
      error: { code: 'subprocess.exit_failed', message: 'no events', hint: null },
    });
    expect(screen.queryByTestId('clips-overwrite-retry')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-error')).toHaveTextContent('no events');
  });

  it('does not treat the OS "already exists" message as our output-conflict error', async () => {
    const user = userEvent.setup();
    renderClips();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'validation.range_invalid',
          message: 'Cannot create a file when that file already exists.',
          hint: null,
        });
      }
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(await screen.findByTestId('clips-error')).toHaveTextContent(
      'already exists.',
    );
    expect(screen.queryByTestId('clips-overwrite-retry')).not.toBeInTheDocument();
  });

  it('offers the overwrite retry for the Rust io.already_exists code', async () => {
    const user = userEvent.setup();
    renderClips();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'io.already_exists',
          message: '既存のクリップがあります。',
          hint: '既存のクリップがあります。',
        });
      }
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(await screen.findByTestId('clips-overwrite-retry')).toBeInTheDocument();
  });

  it('shows a neutral note when the run was cancelled', () => {
    renderClips({
      status: 'error',
      error: { code: 'subprocess.cancelled', message: 'cancelled', hint: null },
    });
    expect(screen.getByTestId('clips-cancelled')).toHaveTextContent(
      '切り抜きを中断しました',
    );
    expect(screen.getByTestId('clips-cancelled')).toHaveTextContent(
      '保存先（C:\\x\\clips）',
    );
    expect(screen.getByTestId('clips-cancelled')).toHaveTextContent(
      '.allaganeye-part.*.part.txt',
    );
  });


  it('clamps the saved manual range to the match interval (N2)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        timestamp: 200,
        end: 201,
        match_index: 1,
        clip_start: 50,
        clip_end: 120,
      },
    ];
    renderClips(
      {},
      {
        events,
        metadataPatch: {
          matches: [{ index: 1, start_time: 100, end_time: 400 }],
        },
      },
    );
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    expect(range?.start).toBe(100);
    expect(range?.end).toBe(120);
  });

  it('uses the last valid duplicate match span for a saved manual range (N20)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        timestamp: 205,
        end: 206,
        clip_start: 200,
        clip_end: 210,
      },
    ];
    renderClips(
      {},
      {
        events,
        metadataPatch: {
          matches: [
            { index: 1, start_time: 100, end_time: 400 },
            { index: 1, start_time: 250, end_time: 250 },
          ],
        },
      },
    );
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    expect(range?.start).toBe(200);
    expect(range?.end).toBe(210);
    expect(range?.planned).toEqual({ start: 200, end: 210 });
  });

  it('opens a saved manual range with CLI rounding (N20)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        timestamp: 200,
        end: 201,
        clip_start: 150.125,
        clip_end: 160.135,
      },
    ];
    renderClips({}, { events });
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    expect(range?.start).toBe(150.12);
    expect(range?.end).toBe(160.13);
  });

  it('falls back to the planned range when a manual range clamps to zero width (N17)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        timestamp: 200,
        end: 201,
        match_index: 1,
        clip_start: 500,
        clip_end: 600,
      },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 200,
        end: 201,
        score: 0.9,
        event_positions: [1],
        signal_ids: ['ko_indicator'],
      },
    ];
    renderClips(
      {},
      {
        events,
        metadataPatch: {
          matches: [{ index: 1, start_time: 100, end_time: 400 }],
          highlights,
        },
      },
    );
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    expect(range?.start).toBe(190);
    expect(range?.end).toBe(211);
  });
});

describe('ClipsScreen L6 scores (#135)', () => {
  const HIGHLIGHTS: Highlight[] = [
    {
      index: 1,
      match_index: 1,
      start: 493.4,
      end: 494.9,
      score: 0.9,
      event_positions: [1],
      signal_ids: ['ko_indicator'],
    },
    {
      index: 2,
      match_index: 1,
      start: 206.4,
      end: 207.9,
      score: 0.5,
      event_positions: [4],
      signal_ids: ['assist_indicator'],
    },
  ];

  it('shows score badges and defaults to score order', () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const score = screen.getByTestId('clips-score-1');
    expect(score).toHaveTextContent('score 0.900');
    expect(score).toHaveTextContent('#1');
    expect(score).toHaveAttribute(
      'title',
      'ハイライトスコア 0.900 / 書き出し順 (ファイル番号) 1',
    );
    expect(screen.getByTestId('clips-score-4')).toHaveTextContent('score 0.500');
    // highlights ありでは 束ね (秒) を表示せず、ハイライト単位に統一する (#1230 A1)。
    expect(screen.queryByLabelText('束ね (秒)')).not.toBeInTheDocument();
    // 既定値 (上位 N 空) ではエラーも「スコア無し」注記も出さない。
    expect(screen.queryByTestId('clips-top-error')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-no-scores')).not.toBeInTheDocument();

    const rows = screen.getAllByTestId(/clips-candidate-/);
    expect(rows.map((row) => row.getAttribute('data-testid'))).toEqual([
      'clips-candidate-1',
      'clips-candidate-4',
      'clips-candidate-2',
    ]);
  });

  it('filters to the top N highlights, ignoring surrounding spaces', async () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, ' 1 ');

    expect(screen.queryByTestId('clips-top-error')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-candidate-4')).not.toBeInTheDocument();
  });

  it('shows one row per clip in the top N view (#1229 R5 / D-C(a))', async () => {
    // 1 つのハイライトが 2 イベントを含む = 1 クリップ。上位 N 表示では 1 行。
    const events: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'ko_indicator', timestamp: 200, end: 201, match_index: 1 },
      { ...EVENTS[0], signal_id: 'ko_indicator', timestamp: 205, end: 206, match_index: 1 },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 200,
        end: 206,
        score: 0.9,
        event_positions: [1, 2],
        signal_ids: ['ko_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, '1');

    expect(
      screen.getAllByTestId(/clips-candidate-/).map((row) => row.getAttribute('data-testid')),
    ).toEqual(['clips-candidate-1']);
  });

  it('treats whitespace-only top N as no filter', async () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, '   ');

    expect(screen.queryByTestId('clips-top-error')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-4')).toBeInTheDocument();
  });

  it('switches to time order and back to score order', async () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const sort = screen.getByTestId('clips-sort');

    await userEvent.selectOptions(sort, 'time');
    expect(
      screen
        .getAllByTestId(/clips-candidate-/)
        .map((row) => row.getAttribute('data-testid')),
    ).toEqual(['clips-candidate-4', 'clips-candidate-1', 'clips-candidate-2']);

    await userEvent.selectOptions(sort, 'score');
    expect(
      screen
        .getAllByTestId(/clips-candidate-/)
        .map((row) => row.getAttribute('data-testid')),
    ).toEqual(['clips-candidate-1', 'clips-candidate-4', 'clips-candidate-2']);
  });

  it('cuts the top N scenes in one run (#1229 review 1-2)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.type(screen.getByTestId('clips-top'), '2');
    const button = screen.getByTestId('clips-cut-top');
    expect(button).toHaveTextContent('⬦ 上位 2 件を切り抜く');
    expect(screen.getByTestId('clips-cut-top-reason')).toHaveTextContent(
      '1 ハイライト = 1 クリップ',
    );
    await user.click(button);
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ rank: true, top: 2, overwrite: false }),
      }),
    );
  });

  it('does not cut the top N when metadata changed on disk (#1229 review 1-2)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(99);
      return Promise.resolve(undefined);
    });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.click(screen.getByTestId('clips-cut-top'));
    expect(await screen.findByText(/外部で更新されていた/)).toBeInTheDocument();
    expect(mockInvoke).not.toHaveBeenCalledWith('start_clips', expect.anything());

    // 次の run では前回の案内を消す。
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') return Promise.resolve(CLIPS_RESULT);
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-cut-top'));
    expect(screen.queryByText(/外部で更新されていた/)).toBeNull();
  });

  it('reports when metadata cannot be reloaded before cutting (#1229)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    useMetadataStore.setState({
      refreshFromDiskPreservingEdits: vi.fn().mockRejectedValue(new Error('disk')),
    });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(99);
      return Promise.resolve(undefined);
    });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.click(screen.getByTestId('clips-cut-top'));
    expect(await screen.findByText(/読み直せませんでした/)).toBeInTheDocument();
  });

  it('retries a bulk cut with overwrite (#1229 review 1-2)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips')
        return Promise.reject({
          code: 'validation.range_invalid',
          message: '2 clip output(s) already exist (e.g. C:/out/clips/clip_001.mp4)',
        });
      return Promise.resolve(undefined);
    });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.click(screen.getByTestId('clips-cut-top'));
    await user.click(await screen.findByTestId('clips-overwrite-retry'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ rank: true, top: 2, overwrite: true }),
      }),
    );
  });

  it('keeps the bulk-cut button disabled until N is valid (#1229 review 1-2)', () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    expect(screen.getByTestId('clips-cut-top')).toBeDisabled();
    expect(screen.getByTestId('clips-cut-top')).toHaveTextContent(
      '⬦ 上位 N 件を切り抜く (N を入力)',
    );
    expect(screen.getByTestId('clips-cut-top-reason')).toHaveTextContent(
      '上位 N 件を入力すると',
    );
  });

  it('recomputes scores when highlights change after render', () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    expect(screen.getByTestId('clips-score-1')).toHaveTextContent('score 0.900');

    act(() => {
      const current = useMetadataStore.getState().metadata;
      if (current === null) throw new Error('metadata missing');
      useMetadataStore.setState({
        metadata: { ...current, highlights: [{ ...HIGHLIGHTS[0], score: 0.1 }] },
      });
    });

    expect(screen.getByTestId('clips-score-1')).toHaveTextContent('score 0.100');
  });

  it('shows a note and hides the sort controls when highlights are absent', () => {
    renderClips();
    expect(screen.getByTestId('clips-no-scores')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-sort')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-top')).not.toBeInTheDocument();
  });

  it('treats an empty highlights array as no scores', () => {
    renderClips({}, { metadataPatch: { highlights: [] } });
    expect(screen.getByTestId('clips-no-scores')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-sort')).not.toBeInTheDocument();
  });

  it('does not show the no-scores note when there are no candidates', () => {
    renderClips({}, { events: [], metadataPatch: { highlights: undefined } });
    expect(screen.getByTestId('clips-empty')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-no-scores')).not.toBeInTheDocument();
  });

  it('rejects a non-positive top N without filtering', async () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, '0');

    expect(screen.getByTestId('clips-top-error')).toHaveTextContent('1 以上');
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-4')).toBeInTheDocument();
  });

  it('rejects a non-numeric top N', async () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, 'abc');

    expect(screen.getByTestId('clips-top-error')).toHaveTextContent('1 以上');
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-4')).toBeInTheDocument();
  });

  it('rejects exponent / hex / too-large top N (no upper bound bypass)', async () => {
    for (const raw of ['1e1', '0x3', '99999999999', '3']) {
      renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
      const top = screen.getByTestId('clips-top');
      await userEvent.clear(top);
      await userEvent.type(top, raw);
      expect(screen.getByTestId('clips-top-error')).toHaveTextContent('1 以上');
      expect(screen.getByTestId('clips-top-error')).toHaveTextContent('2 以下');
      expect(screen.getByTestId('clips-cut-top')).toBeDisabled();
        cleanup();
      }
    });

    it('accepts top N up to the highlight count and rejects non-decimal numbers', async () => {
      const events = Array.from({ length: 12 }, (_, index) => ({
        ...EVENTS[0],
        timestamp: 200 + index * 20,
        end: 201 + index * 20,
      }));
      const twelve = Array.from({ length: 12 }, (_, index) => ({
        index: index + 1,
        match_index: 1,
        start: 200 + index * 20,
        end: 201 + index * 20,
        score: 0.5,
        event_positions: [index + 1] as [number, ...number[]],
        signal_ids: ['ko_indicator'],
      }));
      renderClips({}, { events, metadataPatch: { highlights: twelve } });
      const top = screen.getByTestId('clips-top');
      await userEvent.clear(top);
      await userEvent.type(top, '12');
      expect(screen.queryByTestId('clips-top-error')).not.toBeInTheDocument();
      for (const raw of ['0x1', '1e0']) {
        await userEvent.clear(top);
        await userEvent.type(top, raw);
        expect(screen.getByTestId('clips-top-error')).toHaveTextContent('1 以上');
      }
    });

  it('disables cut buttons while a run is active', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.type(screen.getByTestId('clips-top'), '2');
    expect(screen.getByTestId('clips-cut-top')).toBeEnabled();
    act(() => {
      useClipsStore.setState({ status: 'running', metadataPath: METADATA_PATH });
    });
    expect(screen.getByTestId('clips-cut-1')).toBeDisabled();
    expect(screen.getByTestId('clips-cut-top')).toBeDisabled();
  });

  it('keeps every top N row cuttable even when the all-view plan shares a clip (M3)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 205, end: 206 },
      { ...EVENTS[0], timestamp: 210, end: 211 },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 205,
        end: 211,
        score: 0.9,
        event_positions: [2, 3],
        signal_ids: ['ko_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    const top = screen.getByTestId('clips-top');
    await user.clear(top);
    await user.type(top, '1');
    // 通常表示では pos2 は pos1 と同じクリップだが、上位 N 表示は 1 行 = 1 クリップ。
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-2')).not.toBeInTheDocument();
  });

  it('keeps every top N row cuttable even when two highlights bundle in the all-view plan', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 205, end: 206 },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 200,
        end: 201,
        score: 0.9,
        event_positions: [1],
        signal_ids: ['ko_indicator'],
      },
      {
        index: 2,
        match_index: 1,
        start: 205,
        end: 206,
        score: 0.5,
        event_positions: [2],
        signal_ids: ['ko_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    // highlights ありでは上位 N が空でも 1 ハイライト = 1 クリップに統一される (#1230 A1 / N18)。
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-2')).not.toBeInTheDocument();
    await user.type(screen.getByTestId('clips-top'), '2');
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-2')).not.toBeInTheDocument();
  });

  it('cuts a highlight-unit clip even when top N is blank (#1230 A1 / N18)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ rank: true, eventIndexes: [1] }),
      }),
    );
    const req = mockInvoke.mock.calls.find((call) => call[0] === 'start_clips')?.[1]
      ?.req as Record<string, unknown>;
    expect(req.top).toBeUndefined();
  });

  it('orders equal-score highlight rows by file rank (#1230 differential-02)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 100, end: 101 },
      { ...EVENTS[0], timestamp: 200, end: 201 },
    ];
    const tied: Highlight[] = [
      { index: 1, match_index: 1, start: 100, end: 101, score: 0.5, event_positions: [1], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 200, end: 201, score: 0.5, event_positions: [2], signal_ids: ['ko_indicator'] },
    ];
    renderClips({}, { events, metadataPatch: { highlights: tied } });
    const rows = screen.getAllByTestId(/clips-candidate-/);
    expect(rows.map((row) => row.getAttribute('data-testid'))).toEqual([
      'clips-candidate-1',
      'clips-candidate-2',
    ]);
    expect(screen.getByTestId('clips-score-1')).toHaveTextContent('#1');
    expect(screen.getByTestId('clips-score-2')).toHaveTextContent('#2');
  });

  it('shows row label and hint in failure list and notes outside manual ranges (#1230 AC-3 / N17)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201, clip_start: 950, clip_end: 960 },
    ];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 201, score: 0.9, event_positions: [1], signal_ids: ['ko_indicator'] },
    ];
    renderClips(
      {
        status: 'complete',
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 1, message: '出力ファイルが使用中です', hint: 'アプリを閉じてください' }],
      },
      { events, metadataPatch: { highlights } },
    );
    expect(screen.getByTestId('clips-manual-outside-1')).toHaveTextContent('自動範囲');
    expect(screen.getByTestId('clips-failures-block')).toHaveAttribute('role', 'alert');
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #1（KO 00:03:20）: 出力ファイルが使用中です');
    expect(screen.getByTestId('clips-failure-hint-1-0')).toHaveTextContent('アプリを閉じてください');
  });

  it('snapshots failure labels at run start so changing top or margins does not relabel failures', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 300, end: 301 },
    ];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 201, score: 0.9, event_positions: [1], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 300, end: 301, score: 0.5, event_positions: [2], signal_ids: ['ko_indicator'] },
    ];
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.resolve({
          success: 0,
          failure: 1,
          skipped: 0,
          cancelled: false,
          output_paths: [],
        });
      }
      return Promise.resolve(undefined);
    });
    renderClips({}, { events, metadataPatch: { highlights } });
    await user.click(screen.getByTestId('clips-cut-2'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('start_clips', expect.anything()));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 2, message: 'failed write' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #2（KO 00:05:00）: failed write');
    // 失敗後に top=1 に絞っても、実行時点のラベル（#2）が維持される。
    await user.type(screen.getByTestId('clips-top'), '1');
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #2（KO 00:05:00）: failed write');
  });

  it('snapshots single-clip label when highlights are absent', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 300, end: 301 },
    ];
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.resolve({
          success: 0,
          failure: 1,
          skipped: 0,
          cancelled: false,
          output_paths: [],
        });
      }
      return Promise.resolve(undefined);
    });
    renderClips({}, { events, metadataPatch: { highlights: undefined } });
    await user.click(screen.getByTestId('clips-cut-2'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('start_clips', expect.anything()));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 2, message: 'boom' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #2（KO 00:05:00）: boom');
  });

  it('suppresses manual-outside note when the row range collapses to null', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 1000, end: 1000, clip_start: 950, clip_end: 960 },
    ];
    renderClips({}, { events, metadataPatch: { highlights: undefined } });
    expect(screen.getByTestId('clips-candidate-1')).toHaveTextContent('範囲外');
    expect(screen.queryByTestId('clips-manual-outside-1')).not.toBeInTheDocument();
  });

  it('updates clipMargins.pre even when hidden gapText holds an invalid value with highlights', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: undefined } });
    const gapInput = screen.getByLabelText('束ね (秒)');
    await user.clear(gapInput);
    await user.type(gapInput, '-1');
    act(() => {
      const current = useMetadataStore.getState().metadata!;
      useMetadataStore.setState({
        metadata: { ...current, highlights: HIGHLIGHTS },
      });
    });
    const preInput = screen.getByLabelText('前 (秒)');
    await user.clear(preInput);
    await user.type(preInput, '5');
    expect(useAppStateStore.getState().clipMargins.pre).toBe(5);
  });

  it('keeps clipMargins reference unchanged when inputs already match on mount', () => {
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    const afterFirst = useAppStateStore.getState().clipMargins;
    cleanup();
    render(<ClipsScreen />);
    expect(useAppStateStore.getState().clipMargins).toBe(afterFirst);
  });

  it('snapshots highlight failure labels for top-N cut runs', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 300, end: 301 },
    ];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 201, score: 0.9, event_positions: [1], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 300, end: 301, score: 0.5, event_positions: [2], signal_ids: ['ko_indicator'] },
    ];
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.resolve({
          success: 1,
          failure: 1,
          skipped: 0,
          cancelled: false,
          output_paths: [],
        });
      }
      return Promise.resolve(undefined);
    });
    renderClips({}, { events, metadataPatch: { highlights } });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.click(screen.getByTestId('clips-cut-top'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('start_clips', expect.anything()));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 1, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 2, message: 'top failed' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #2（KO 00:05:00）: top failed');
    await user.clear(screen.getByTestId('clips-top'));
    await user.type(screen.getByTestId('clips-top'), '1');
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #2（KO 00:05:00）: top failed');
  });

  it('uses highlightView rank map rather than raw highlightScores on equal-score tie', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 100, end: 101 },
    ];
    const tied: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 201, score: 0.5, event_positions: [1], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 100, end: 101, score: 0.5, event_positions: [2], signal_ids: ['ko_indicator'] },
    ];
    renderClips({}, { events, metadataPatch: { highlights: tied } });
    // highlightView sorts equal-score units by start ascending (pos 2 @ 100 is #1).
    expect(
      screen.getAllByTestId(/clips-candidate-/).map((el) => el.getAttribute('data-testid')),
    ).toEqual(['clips-candidate-2', 'clips-candidate-1']);
    expect(screen.getByTestId('clips-score-2')).toHaveTextContent('#1');
    expect(screen.getByTestId('clips-score-1')).toHaveTextContent('#2');
  });

  it('keeps clipMargins unchanged on invalid pre/gap and preserves gap with highlights', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: undefined } });
    const gapInput = screen.getByLabelText('束ね (秒)');
    const preInput = screen.getByLabelText('前 (秒)');
    await user.clear(gapInput);
    await user.type(gapInput, '7');
    expect(useAppStateStore.getState().clipMargins.gap).toBe(7);

    // Invalid pre leaves clipMargins untouched.
    await user.clear(preInput);
    await user.type(preInput, '-2');
    expect(useAppStateStore.getState().clipMargins.pre).toBe(10);

    // Valid pre with invalid gap leaves clipMargins untouched when highlights absent.
    await user.clear(preInput);
    await user.type(preInput, '5');
    expect(useAppStateStore.getState().clipMargins.pre).toBe(5);
    await user.clear(gapInput);
    await user.type(gapInput, '-1');
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(screen.getByTestId('clips-margins-error')).toBeInTheDocument();
    // Editing gap clears marginsError directly (before touching pre).
    await user.clear(gapInput);
    await user.type(gapInput, '8');
    expect(screen.queryByTestId('clips-margins-error')).not.toBeInTheDocument();

    await user.clear(gapInput);
    await user.type(gapInput, '-1');
    await user.clear(preInput);
    await user.type(preInput, '6');
    expect(useAppStateStore.getState().clipMargins.pre).toBe(5);

    // With highlights and invalid hidden gap, pre updates while gap keeps prior valid value,
    // and both cut and preview stay usable.
    await user.clear(gapInput);
    await user.type(gapInput, '-1');
    act(() => {
      const current = useMetadataStore.getState().metadata!;
      useMetadataStore.setState({ metadata: { ...current, highlights: HIGHLIGHTS } });
    });
    await user.clear(preInput);
    await user.type(preInput, '4');
    expect(useAppStateStore.getState().clipMargins.pre).toBe(4);
    expect(useAppStateStore.getState().clipMargins.gap).toBe(8);
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(useAppStateStore.getState().screen).toBe('preview');
  });

  it('snapshots single-clip numbering with bundled events, multi-match order, and identical starts', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      // Match 2 sits earlier on the timeline (0-400) than Match 1 (500-900) so matchIndex vs start differ.
      { ...EVENTS[0], match_index: 2, timestamp: 100, end: 101 },
      // Match 1: two events bundled into one clip [540, 561]
      { ...EVENTS[0], match_index: 1, timestamp: 550, end: 551 },
      { ...EVENTS[0], match_index: 1, timestamp: 552, end: 553 },
      // Match 1: clip [600, 800] (earlier start, later end), [650, 700] (later start, earlier end), and [600, 750] (same start 600, earlier end)
      { ...EVENTS[0], match_index: 1, timestamp: 655, end: 656, clip_start: 600, clip_end: 800 },
      { ...EVENTS[0], match_index: 1, timestamp: 655, end: 656, clip_start: 650, clip_end: 700 },
      { ...EVENTS[0], match_index: 1, timestamp: 655, end: 656, clip_start: 600, clip_end: 750 },
    ];
    const customMatches = [
      {
        index: 1,
        start_time: 500,
        end_time: 900,
        start_display: '08:20',
        end_display: '15:00',
        duration: 400,
        duration_display: '6m40s',
        type: 'fl_match' as const,
        output_file: 'output/match_001.mp4',
      },
      {
        index: 2,
        start_time: 0,
        end_time: 400,
        start_display: '00:00',
        end_display: '06:40',
        duration: 400,
        duration_display: '6m40s',
        type: 'fl_match' as const,
        output_file: 'output/match_002.mp4',
      },
    ];
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.resolve({ success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] });
      }
      return Promise.resolve(undefined);
    });
    renderClips({}, { events, metadataPatch: { highlights: undefined, matches: customMatches } });
    // Order: match1 [540,561] (#1, pos 2+3), [600,750] (#2, pos 6), [600,800] (#3, pos 4), [650,700] (#4, pos 5), match2 [90,111] (#5, pos 1).
    await user.click(screen.getByTestId('clips-cut-4'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('start_clips', expect.anything()));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 3, message: 'err3' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #3（KO 00:10:55）: err3');

    await user.click(screen.getByTestId('clips-cut-1'));
    await waitFor(() =>
      expect(mockInvoke).toHaveBeenCalledWith(
        'start_clips',
        expect.objectContaining({
          req: expect.objectContaining({ eventIndexes: [1] }),
        }),
      ),
    );
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 5, message: 'err5' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ #5（KO 00:01:40）: err5');
  });

  it('passes top limit into failure label snapshot for single highlight cut', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 300, end: 301 },
    ];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 201, score: 0.9, event_positions: [1], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 300, end: 301, score: 0.5, event_positions: [2], signal_ids: ['ko_indicator'] },
    ];
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.resolve({ success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] });
      }
      return Promise.resolve(undefined);
    });
    renderClips({}, { events, metadataPatch: { highlights } });
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-cut-1'));
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('start_clips', expect.anything()));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        metadataPath: METADATA_PATH,
        result: { success: 0, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [{ matchIndex: 2, message: 'outside top' }],
      });
    });
    expect(screen.getByTestId('clips-failures')).toHaveTextContent('クリップ 2: outside top');
  });

  it('shows highlight-empty message when top is blank and highlights produce zero rows', () => {
    const events: HighlightEvent[] = [{ ...EVENTS[0], timestamp: 1000, end: 1000 }];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 1000, end: 1000, score: 0.9, event_positions: [1], signal_ids: ['ko_indicator'] },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    expect(screen.getByTestId('clips-top-empty')).toHaveTextContent('切り抜けるハイライトがありません。');
  });

  it('marks manual and manual-outside when only one event in a highlight has them', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201 },
      { ...EVENTS[0], timestamp: 205, end: 206, clip_start: 195, clip_end: 215 },
      { ...EVENTS[0], timestamp: 400, end: 401 },
      { ...EVENTS[0], timestamp: 405, end: 406, clip_start: 950, clip_end: 960 },
    ];
    const highlights: Highlight[] = [
      { index: 1, match_index: 1, start: 200, end: 206, score: 0.9, event_positions: [1, 2], signal_ids: ['ko_indicator'] },
      { index: 2, match_index: 1, start: 400, end: 406, score: 0.5, event_positions: [3, 4], signal_ids: ['ko_indicator'] },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    expect(screen.getByTestId('clips-manual-1')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-manual-outside-1')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-manual-3')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-manual-outside-3')).toBeInTheDocument();
  });

  it('converts all forward slashes in cancelled clip output path', () => {
    renderClips(
      {
        status: 'error',
        error: { code: 'subprocess.cancelled', message: 'cancelled', hint: null },
      },
      { filePath: 'C:/a/b/metadata.json' },
    );
    expect(screen.getByTestId('clips-cancelled')).toHaveTextContent('C:\\a\\b\\clips');
  });

  it('shows manual-outside note even when highlights are absent (N17)', () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], timestamp: 200, end: 201, clip_start: 950, clip_end: 960 },
    ];
    renderClips({}, { events, metadataPatch: { highlights: undefined } });
    expect(screen.getByTestId('clips-manual-outside-1')).toHaveTextContent('自動範囲');
  });

  it('recomputes shared-clip representatives when events change', () => {
    const shared: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'assist_indicator', timestamp: 512.1, end: 513.6 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 515.5, end: 517.0 },
    ];
    renderClips({}, { events: shared });
    expect(screen.getByTestId('clips-cut-2')).toBeDisabled();
    act(() => {
      const current = useMetadataStore.getState().metadata;
      if (current === null) throw new Error('metadata missing');
      useMetadataStore.setState({
        metadata: {
          ...current,
          events: [
            shared[0],
            { ...shared[1], timestamp: 800, end: 801 },
          ],
        },
      });
    });
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
  });

  it('retries the overwrite with the rejected request snapshot (N is not re-read)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'io.already_exists',
          message: '2 clip output(s) already exist (e.g. C:/out/clips/clip_001.mp4)',
        });
      }
      return Promise.resolve(undefined);
    });
    const top = screen.getByTestId('clips-top');
    await user.type(top, '2');
    await user.click(screen.getByTestId('clips-cut-top'));
    // 拒否後に N を 1 に変えても、再実行は拒否された N=2 のまま。
    await user.clear(top);
    await user.type(top, '1');
    mockInvoke.mockClear();
    await user.click(await screen.findByTestId('clips-overwrite-retry'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ rank: true, top: 2, overwrite: true }),
      }),
    );
  });

  it('shows a clip for an unknown-signal highlight in the top N view (CLI parity)', async () => {
    const onlyUnknown: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 800,
        end: 801,
        score: 0.9,
        event_positions: [2],
        signal_ids: ['unknown_signal'],
      },
    ];
    // 未知 signal のイベントを、他のイベントと束ならない位置に置く。
    const events: HighlightEvent[] = [
      EVENTS[0],
      { ...EVENTS[1], timestamp: 800, end: 801 },
      EVENTS[3],
    ];
    renderClips({}, { events, metadataPatch: { highlights: onlyUnknown } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, '1');

    // CLI の --rank --top 1 は未知 signal のイベントも切り抜く。
    expect(screen.getByTestId('clips-candidate-2')).toBeInTheDocument();
    expect(screen.getByTestId('clips-cut-2')).toBeEnabled();
  });

  it('shows the highlight-unit window and rank and keeps every top N row cuttable (M2/M3)', async () => {
    const events: HighlightEvent[] = [
      { ...EVENTS[0], signal_id: 'ko_indicator', timestamp: 200, end: 201 },
      { ...EVENTS[0], signal_id: 'ko_indicator', timestamp: 205, end: 206 },
      { ...EVENTS[3], signal_id: 'assist_indicator', timestamp: 500, end: 501 },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 200,
        end: 206,
        score: 0.9,
        event_positions: [1, 2],
        signal_ids: ['ko_indicator'],
      },
      {
        index: 2,
        match_index: 1,
        start: 500,
        end: 501,
        score: 0.5,
        event_positions: [3],
        signal_ids: ['assist_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    const top = screen.getByTestId('clips-top');
    await userEvent.clear(top);
    await userEvent.type(top, '2');

    // 1 ハイライト = 1 クリップ (200-10 .. 206+10)。共有扱いの行は無い。
    expect(screen.getByTestId('clips-score-1')).toHaveAttribute(
      'title',
      'ハイライトスコア 0.900 / 書き出し順 (ファイル番号) 1',
    );
    expect(screen.getByTestId('clips-score-1')).toHaveTextContent('#1');
    expect(screen.getByTestId('clips-cut-1')).toBeEnabled();
    expect(screen.getByTestId('clips-cut-3')).toBeEnabled();
    expect(screen.queryByTestId('clips-shared-1')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-shared-3')).not.toBeInTheDocument();
  });

  it('ignores a stored top N when the metadata has no highlights (Codex review)', async () => {
    const user = userEvent.setup();
    useAppStateStore.setState({ clipTopText: '2' });
    renderClips({}, { metadataPatch: { highlights: undefined } });
    expect(screen.queryByTestId('clips-top')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-cut-top')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-top-error')).not.toBeInTheDocument();
    expect(screen.queryByTestId('clips-top-empty')).not.toBeInTheDocument();
    expect(screen.getByTestId('clips-no-scores')).toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.getByTestId('clips-candidate-4')).toBeInTheDocument();
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ eventIndexes: [1] }),
      }),
    );
    const req = mockInvoke.mock.calls.find((call) => call[0] === 'start_clips')?.[1]
      ?.req as Record<string, unknown>;
    expect(req.rank).toBeUndefined();
  });

  it('preserves top N and sort mode across a preview round trip', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.selectOptions(screen.getByTestId('clips-sort'), 'time');
    await user.click(screen.getByTestId('clips-preview-1'));

    // preview へ遷移して戻る = コンポーネントが unmount → remount される。
    cleanup();
    render(<ClipsScreen />);
    expect(screen.getByTestId('clips-top')).toHaveValue('2');
    expect(screen.getByTestId('clips-sort')).toHaveValue('time');
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({ rank: true, eventIndexes: [1] }),
      }),
    );
  });

  it('uses the highlight-unit baseline when previewing a top N row', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    // ae-eval4 N4: 上位 1 本を選んだ後で分割するので、選ばれない未知 signal
    // (500-501) のクリップに削られず、ハイライト単位の自動区間がそのまま残る。
    expect(range?.baseline).toEqual({ start: 483.4, end: 504.9, bundled: 1 });
  });

  it('opens the saved manual range with the highlight scope and edits its owning event (N2/N6)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      EVENTS[0],
      { ...EVENTS[3], clip_start: 200, clip_end: 210 },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 200,
        end: 210,
        score: 0.9,
        event_positions: [1, 2],
        signal_ids: ['ko_indicator', 'assist_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    // 行の代表は先頭イベント (1) だが、手動範囲を持つ 2 番目が保存先になる。
    expect(range?.position).toBe(2);
    expect(range?.start).toBe(200);
    expect(range?.end).toBe(210);
    expect(range?.scope).toBe('highlight');
    expect(range?.planned).toBeDefined();
  });

  it('opens a top N row at the envelope even with two manual ranges (ae-eval5 M2)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      {
        ...EVENTS[0],
        signal_id: 'assist_indicator',
        timestamp: 834.7,
        end: 836.1,
        match_index: 1,
        clip_start: 832.7,
        clip_end: 838.1,
      },
      {
        ...EVENTS[3],
        signal_id: 'ko_indicator',
        timestamp: 847.2,
        end: 848.3,
        match_index: 1,
        clip_start: 846,
        clip_end: 851,
      },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 834.7,
        end: 848.3,
        score: 0.9,
        event_positions: [1, 2],
        signal_ids: ['assist_indicator', 'ko_indicator'],
      },
    ];
    renderClips(
      {},
      {
        events,
        metadataPatch: {
          matches: [{ index: 1, start_time: 0, end_time: 1200 }],
          highlights,
        },
      },
    );
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-preview-1'));
    const range = useAppStateStore.getState().clipRange;
    expect(range?.start).toBeCloseTo(832.7, 2);
    expect(range?.end).toBeCloseTo(851, 2);
    expect(range?.scope).toBe('highlight');
    expect(range?.scopePositions).toEqual([1, 2]);
    expect(range?.planned).toEqual({ start: 832.7, end: 851 });
  });

  it('notes events excluded by a manual range envelope (N5)', async () => {
    const user = userEvent.setup();
    const events: HighlightEvent[] = [
      { ...EVENTS[0], clip_start: 480, clip_end: 495 },
      EVENTS[3],
      {
        ...EVENTS[0],
        signal_id: 'assist_indicator',
        timestamp: 500,
        end: 501,
      },
    ];
    const highlights: Highlight[] = [
      {
        index: 1,
        match_index: 1,
        start: 480,
        end: 495,
        score: 0.9,
        event_positions: [1, 2, 3],
        signal_ids: ['ko_indicator', 'assist_indicator'],
      },
    ];
    renderClips({}, { events, metadataPatch: { highlights } });
    await user.type(screen.getByTestId('clips-top'), '1');
    const note = screen.getByTestId('clips-excluded-1');
    expect(note).toHaveTextContent('2 件');
    expect(note).toHaveTextContent('00:03:26, 00:08:20');
  });

  it('shows clips-top-empty when no event falls in a valid match span (N28)', async () => {
    const user = userEvent.setup();
    renderClips(
      {},
      {
        metadataPatch: {
          matches: [{ index: 1, start_time: 0, end_time: 0 }],
          highlights: HIGHLIGHTS,
        },
      },
    );
    await user.type(screen.getByTestId('clips-top'), '1');
    expect(screen.getByTestId('clips-top-empty')).toHaveTextContent(
      '上位 1 件に切り抜けるイベントがありません',
    );
  });

  it('cuts the highlight-unit clip from a top N row (M2/M3)', async () => {
    const user = userEvent.setup();
    renderClips({}, { metadataPatch: { highlights: HIGHLIGHTS } });
    await user.type(screen.getByTestId('clips-top'), '2');
    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({
          rank: true,
          top: 2,
          eventIndexes: [1],
          overwrite: false,
        }),
      }),
    );
    // 上書き再実行も同じ (rank + eventIndex) 要求を繰り返す。
    mockInvoke.mockClear();
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips')
        return Promise.reject({
          code: 'io.already_exists',
          message: '1 clip output(s) already exist (e.g. C:/out/clips/clip_001.mp4)',
        });
      return Promise.resolve(undefined);
    });
    await user.click(screen.getByTestId('clips-cut-1'));
    await user.click(await screen.findByTestId('clips-overwrite-retry'));
    expect(mockInvoke).toHaveBeenLastCalledWith(
      'start_clips',
      expect.objectContaining({
        req: expect.objectContaining({
          rank: true,
          eventIndexes: [1],
          overwrite: true,
        }),
      }),
    );
  });
});

describe('ClipsScreen a11y', () => {
  it('has no axe violations with the candidate list', async () => {
    const container = renderClips();
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);

  it('has no axe violations with an error banner', async () => {
    const container = renderClips({
      status: 'error',
      error: {
        code: 'validation.range_invalid',
        message: '1 clip output(s) already exist',
        hint: '入力された数値が許容範囲外です。',
      },
    });
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});

// #1137 -- 設定項目の help (docs/ui-interaction-spec.md §1.7)。
describe('ClipsScreen field help (#1137)', () => {
  const HELP_HIGHLIGHTS: Highlight[] = [
    {
      index: 1,
      match_index: 1,
      start: 400,
      end: 500,
      score: 0.9,
      event_positions: [1],
      signal_ids: ['ko_indicator'],
    },
  ];

  function renderWithHelp(): HTMLElement {
    return renderClips({}, { metadataPatch: { highlights: HELP_HIGHLIGHTS } });
  }

  const TRIGGERS: Array<[string, string]> = [
    ['clips-pre-help', '前 (秒)の説明'],
    ['clips-post-help', '後 (秒)の説明'],
    ['clips-codec-help', '形式の説明'],
    ['clips-resolution-help', '解像度の説明'],
    ['clips-fps-help', 'fps 上限の説明'],
    ['clips-sort-help', '並び順の説明'],
    ['clips-top-help', '上位 N 件の説明'],
    ['clips-digest-order-help', 'ダイジェスト並び順の説明'],
  ];

  it('renders a help trigger for each visible setting (gap shown only without highlights)', () => {
    renderWithHelp();
    for (const [testId, name] of TRIGGERS) {
      expect(screen.getByTestId(`${testId}-trigger`)).toHaveAccessibleName(name);
    }
    expect(screen.queryByTestId('clips-gap-help-trigger')).not.toBeInTheDocument();
    cleanup();
    renderClips({}, { metadataPatch: { highlights: undefined } });
    expect(screen.getByTestId('clips-gap-help-trigger')).toHaveAccessibleName('束ね (秒)の説明');
    expect(screen.queryByTestId('clips-digest-order-help-trigger')).not.toBeInTheDocument();
  });

  it('reveals each explanation on hover', async () => {
    const user = userEvent.setup();
    renderWithHelp();
    await user.hover(screen.getByTestId('clips-pre-help-trigger'));
    expect(screen.getByTestId('clips-pre-help-popover')).toHaveTextContent(
      '既定は 10 秒',
    );
    expect(screen.getByTestId('clips-pre-help-popover')).toHaveTextContent(
      '0 にするとイベント時刻から始めます',
    );

    await user.hover(screen.getByTestId('clips-post-help-trigger'));
    expect(screen.getByTestId('clips-post-help-popover')).toHaveTextContent(
      '0 にするとイベント時刻で終わります',
    );

    await user.hover(screen.getByTestId('clips-codec-help-trigger'));
    expect(screen.getByTestId('clips-codec-help-popover')).toHaveTextContent(
      CODEC_HELP,
    );

    await user.hover(screen.getByTestId('clips-sort-help-trigger'));
    expect(screen.getByTestId('clips-sort-help-popover')).toHaveTextContent(
      'スコア順は見せ場の評価が高い順',
    );

    await user.hover(screen.getByTestId('clips-top-help-trigger'));
    expect(screen.getByTestId('clips-top-help-popover')).toHaveTextContent(
      '1 ハイライト = 1 クリップ',
    );

    await user.hover(screen.getByTestId('clips-resolution-help-trigger'));
    expect(screen.getByTestId('clips-resolution-help-popover')).toHaveTextContent(
      '縦長 9:16 は 1080×1920 固定',
    );

    await user.hover(screen.getByTestId('clips-fps-help-trigger'));
    expect(screen.getByTestId('clips-fps-help-popover')).toHaveTextContent(
      'フレームレート上限',
    );

    await user.hover(screen.getByTestId('clips-digest-order-help-trigger'));
    expect(screen.getByTestId('clips-digest-order-help-popover')).toHaveTextContent(
      '既定の発生順は元録画の時刻順',
    );

    cleanup();
    renderClips({}, { metadataPatch: { highlights: undefined } });
    await user.hover(screen.getByTestId('clips-gap-help-trigger'));
    const gapHelp = screen.getByTestId('clips-gap-help-popover');
    expect(gapHelp).toHaveTextContent('max(束ね, 前 + 後)');
    expect(gapHelp).toHaveTextContent('上位 N 件の表示（--rank）では使いません');
  });

  it('opens on keyboard focus and closes on Escape', async () => {
    const user = userEvent.setup();
    renderWithHelp();
    const trigger = screen.getByTestId('clips-pre-help-trigger');
    act(() => {
      trigger.focus();
    });
    expect(screen.getByTestId('clips-pre-help-popover')).toHaveTextContent(
      'イベント時刻より前',
    );
    await user.keyboard('{Escape}');
    expect(screen.queryByTestId('clips-pre-help-popover')).toBeNull();
  });

  it('replaces the native title on 束ね (秒) with HelpTip when highlights are absent', () => {
    renderClips({}, { metadataPatch: { highlights: undefined } });
    expect(screen.getByLabelText('束ね (秒)')).not.toHaveAttribute('title');
  });

  it('pins the exact wording of the margin and gap help', async () => {
    const user = userEvent.setup();
    renderWithHelp();
    await user.hover(screen.getByTestId('clips-pre-help-trigger'));
    expect(screen.getByTestId('clips-pre-help-popover').textContent).toBe(
      'イベント時刻より前をどこまで含めるか（秒）です。既定は 10 秒です。 ' +
        '値を増やすと KO / ASSIST の直前の動きも入りますが、クリップは長くなります。0 にするとイベント時刻から始めます。',
    );
    await user.hover(screen.getByTestId('clips-post-help-trigger'));
    expect(screen.getByTestId('clips-post-help-popover').textContent).toBe(
      'イベント時刻より後をどこまで含めるか（秒）です。既定は 10 秒です。 ' +
        '値を増やすと KO / ASSIST の直後の動きも入りますが、クリップは長くなります。0 にするとイベント時刻で終わります。',
    );
    cleanup();
    renderClips({}, { metadataPatch: { highlights: undefined } });
    await user.hover(screen.getByTestId('clips-gap-help-trigger'));
    expect(screen.getByTestId('clips-gap-help-popover').textContent).toBe(
      'この秒数以内に近いイベントを 1 本のクリップにまとめます。 ' +
        'まとめる幅は max(束ね, 前 + 後) 秒です。既定は 0 で、前後のマージン込みで重なるイベントだけをまとめます。 ' +
        '上位 N 件の表示（--rank）では使いません。',
    );
  });

  it('has no axe violations with a help popover open', async () => {
    const container = renderWithHelp();
    act(() => {
      screen.getByTestId('clips-pre-help-trigger').focus();
    });
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});

describe('ClipsScreen digest and video options (#1228)', () => {
  const DIGEST_HIGHLIGHTS: Highlight[] = [
    {
      index: 1,
      match_index: 1,
      start: 490,
      end: 500,
      score: 0.9,
      event_positions: [1],
      signal_ids: ['ko_indicator'],
    },
    {
      index: 2,
      match_index: 1,
      start: 560,
      end: 570,
      score: 0.7,
      event_positions: [4],
      signal_ids: ['assist_indicator'],
    },
  ];

  function renderWithDigestHighlights(
    storePatch: Parameters<typeof renderClips>[0] = {},
    opts: Parameters<typeof renderClips>[1] = {},
  ): HTMLElement {
    return renderClips(storePatch, {
      ...opts,
      metadataPatch: { highlights: DIGEST_HIGHLIGHTS, ...opts.metadataPatch },
    });
  }

  it('disables resolution and fps on copy, preserves values across toggles, and omits them on copy or original', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();

    const codecSelect = screen.getByTestId('clips-codec');
    const resSelect = screen.getByTestId('clips-resolution');
    const fpsSelect = screen.getByTestId('clips-fps');

    expect(resSelect).toBeDisabled();
    expect(resSelect).toHaveValue('original');
    expect(fpsSelect).toBeDisabled();
    expect(fpsSelect).toHaveValue('original');
    expect(screen.getByTestId('clips-copy-note')).toHaveTextContent('結合境界');
    expect(screen.queryByTestId('clips-vertical-note')).not.toBeInTheDocument();

    await user.selectOptions(codecSelect, 'h264');
    expect(resSelect).toBeEnabled();
    expect(fpsSelect).toBeEnabled();
    expect(screen.queryByTestId('clips-copy-note')).not.toBeInTheDocument();

    await user.selectOptions(resSelect, '1080x1920');
    await user.selectOptions(fpsSelect, '30');
    expect(screen.getByTestId('clips-vertical-note')).toHaveTextContent('上下にぼかし背景');

    await user.selectOptions(codecSelect, 'copy');
    expect(resSelect).toBeDisabled();
    expect(resSelect).toHaveValue('original');
    expect(fpsSelect).toBeDisabled();
    expect(fpsSelect).toHaveValue('original');
    expect(screen.queryByTestId('clips-vertical-note')).not.toBeInTheDocument();

    await user.click(screen.getByTestId('clips-cut-1'));
    const copyCutReq = mockInvoke.mock.calls.at(-1)?.[1]?.req;
    expect(copyCutReq).not.toHaveProperty('resolution');
    expect(copyCutReq).not.toHaveProperty('fps');

    await user.selectOptions(codecSelect, 'h264');
    expect(resSelect).toHaveValue('1080x1920');
    expect(fpsSelect).toHaveValue('30');
    expect(screen.getByTestId('clips-vertical-note')).toBeInTheDocument();

    await user.click(screen.getByTestId('clips-cut-1'));
    expect(mockInvoke).toHaveBeenLastCalledWith('start_clips', {
      req: expect.objectContaining({
        codec: 'h264',
        resolution: '1080x1920',
        fps: '30',
        eventIndexes: [1],
      }),
    });

    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-cut-top'));
    expect(mockInvoke).toHaveBeenLastCalledWith('start_clips', {
      req: expect.objectContaining({
        codec: 'h264',
        resolution: '1080x1920',
        fps: '30',
        rank: true,
        top: 1,
      }),
    });

    await user.selectOptions(resSelect, 'original');
    await user.selectOptions(fpsSelect, 'original');
    expect(screen.queryByTestId('clips-vertical-note')).not.toBeInTheDocument();
    await user.click(screen.getByTestId('clips-cut-digest'));
    const lastReq = mockInvoke.mock.calls.at(-1)?.[1]?.req;
    expect(lastReq).not.toHaveProperty('resolution');
    expect(lastReq).not.toHaveProperty('fps');
  });

  it('sends rank: true with highlights even without top or score order, and sends options on digest', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();

    expect(screen.getByTestId('clips-digest-order')).toHaveValue('chronological');
    expect(screen.getByTestId('clips-keep-clips')).not.toBeChecked();

    await user.click(screen.getByTestId('clips-cut-digest'));
    expect(mockInvoke).toHaveBeenLastCalledWith('start_clips', {
      req: {
        metadataPath: METADATA_PATH,
        pre: 10,
        post: 10,
        gap: 0,
        codec: 'copy',
        rank: true,
        digest: true,
        digestOrder: 'chronological',
        overwrite: false,
        expectedMtime: 42,
      },
    });

    await user.selectOptions(screen.getByTestId('clips-digest-order'), 'score');
    expect(screen.getByTestId('clips-digest-order')).toHaveValue('score');
    await user.selectOptions(screen.getByTestId('clips-digest-order'), 'chronological');
    expect(screen.getByTestId('clips-digest-order')).toHaveValue('chronological');
    await user.selectOptions(screen.getByTestId('clips-digest-order'), 'score');
    await user.type(screen.getByTestId('clips-top'), '1');
    await user.click(screen.getByTestId('clips-keep-clips'));
    await user.selectOptions(screen.getByTestId('clips-codec'), 'h264');
    await user.selectOptions(screen.getByTestId('clips-resolution'), '720p');
    await user.selectOptions(screen.getByTestId('clips-fps'), '60');

    await user.click(screen.getByTestId('clips-cut-digest'));
    expect(mockInvoke).toHaveBeenLastCalledWith('start_clips', {
      req: {
        metadataPath: METADATA_PATH,
        pre: 10,
        post: 10,
        gap: 0,
        codec: 'h264',
        resolution: '720p',
        fps: '60',
        rank: true,
        top: 1,
        digest: true,
        digestOrder: 'score',
        keepClips: true,
        overwrite: false,
        expectedMtime: 42,
      },
    });
  });

  it('hides digest order without highlights, forces chronological without rank/top, and renders digest failure without labels', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();
    await user.selectOptions(screen.getByTestId('clips-digest-order'), 'score');

    // Keep the same mounted component so local digestOrder stays 'score'.
    act(() => {
      useMetadataStore.setState((s) => ({
        metadata: s.metadata ? { ...s.metadata, highlights: undefined } : null,
      }));
    });
    expect(screen.getByTestId('clips-digest-row')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-digest-order')).not.toBeInTheDocument();

    // Even if score was selected earlier while highlights existed, hidden digestOrder reverts.
    await user.click(screen.getByTestId('clips-cut-digest'));
    const lastReq = mockInvoke.mock.calls.at(-1)?.[1]?.req;
    expect(lastReq).toEqual({
      metadataPath: METADATA_PATH,
      pre: 10,
      post: 10,
      gap: 0,
      codec: 'copy',
      digest: true,
      digestOrder: 'chronological',
      overwrite: false,
      expectedMtime: 42,
    });
    expect(lastReq).not.toHaveProperty('rank');
    expect(lastReq).not.toHaveProperty('top');

    act(() => {
      useClipsStore.setState({
        status: 'complete',
        result: { success: 0, failure: 2, skipped: 0, cancelled: false, output_paths: [] },
        failures: [
          { matchIndex: 1, message: 'stage1 fail', hint: null },
          { matchIndex: 0, message: 'concat fail', hint: null },
        ],
      });
    });
    const list = screen.getByTestId('clips-failures');
    expect(list).toHaveTextContent('クリップ 1: stage1 fail');
    expect(list).toHaveTextContent('ダイジェスト: concat fail');
  });

  it('disables digest button on topError and when visibleCandidates is empty', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();

    await user.type(screen.getByTestId('clips-top'), '0');
    expect(screen.getByTestId('clips-top-error')).toBeInTheDocument();
    expect(screen.getByTestId('clips-cut-digest')).toBeDisabled();

    cleanup();
    renderClips(
      {},
      {
        events: [{ ...EVENTS[0], timestamp: 1000, end: 1000 }],
        metadataPatch: {
          highlights: [
            {
              index: 1,
              match_index: 1,
              start: 1000,
              end: 1000,
              score: 0.9,
              event_positions: [1],
              signal_ids: ['ko_indicator'],
            },
          ],
        },
      },
    );
    expect(screen.getByTestId('clips-top-empty')).toBeInTheDocument();
    expect(screen.getByTestId('clips-cut-digest')).toBeDisabled();

    cleanup();
    renderClips({}, { events: [] });
    expect(screen.queryByTestId('clips-digest-row')).not.toBeInTheDocument();

    cleanup();
    renderWithDigestHighlights();
    act(() => {
      useMetadataStore.setState({ dirty: true });
    });
    expect(screen.getByTestId('clips-cut-digest')).toBeDisabled();

    cleanup();
    renderWithDigestHighlights({ status: 'running' });
    expect(screen.getByTestId('clips-cut-digest')).toBeDisabled();
  });

  it('shows ダイジェスト結合中 and digest target for concat progress and match_index 0', () => {
    renderWithDigestHighlights({
      status: 'running',
      progress: { match_index: 0, percent: 42, stage: 'concat' },
    });
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('ダイジェスト結合中');
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('digest ・ 42% ・ concat');

    cleanup();
    renderWithDigestHighlights({
      status: 'running',
      progress: { match_index: 2, percent: 15, stage: 'concat' },
    });
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('ダイジェスト結合中');
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('digest ・ 15% ・ concat');

    cleanup();
    renderWithDigestHighlights({
      status: 'running',
      progress: { match_index: 0, percent: 80, stage: 'encoding' },
    });
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('ダイジェスト結合中');
    expect(screen.getByTestId('clips-progress')).toHaveTextContent('digest ・ 80% ・ encoding');
  });

  it('snapshots ranked failure labels when cutDigest runs with highlights', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();
    await user.click(screen.getByTestId('clips-cut-digest'));
    act(() => {
      useClipsStore.setState({
        status: 'complete',
        result: { success: 1, failure: 1, skipped: 0, cancelled: false, output_paths: [] },
        failures: [
          { matchIndex: 1, message: 'enc fail', hint: null },
          { matchIndex: 0, message: 'concat fail', hint: 'check disk' },
        ],
      });
    });
    const list = screen.getByTestId('clips-failures');
    expect(list).toHaveTextContent('クリップ #1（KO 00:08:13）: enc fail');
    expect(list).toHaveTextContent('ダイジェスト: concat fail');
    expect(screen.getByTestId('clips-failure-hint-0-1')).toHaveTextContent('check disk');
  });

  it('resends full digest options on overwrite retry', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();

    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'io.already_exists',
          message: '1 clip output(s) already exist',
          hint: '上書きしてください',
        });
      }
      return Promise.resolve(undefined);
    });

    await user.selectOptions(screen.getByTestId('clips-codec'), 'h264');
    await user.selectOptions(screen.getByTestId('clips-resolution'), '1080x1920');
    await user.selectOptions(screen.getByTestId('clips-fps'), '30');
    await user.selectOptions(screen.getByTestId('clips-digest-order'), 'score');
    await user.click(screen.getByTestId('clips-keep-clips'));
    await user.type(screen.getByTestId('clips-top'), '2');

    await user.click(screen.getByTestId('clips-cut-digest'));
    const retryBtn = await screen.findByTestId('clips-overwrite-retry');
    // Mutate form controls after rejection to ensure retry replays the rejected snapshot.
    await user.selectOptions(screen.getByTestId('clips-codec'), 'copy');
    await user.click(retryBtn);

    expect(mockInvoke).toHaveBeenLastCalledWith('start_clips', {
      req: {
        metadataPath: METADATA_PATH,
        pre: 10,
        post: 10,
        gap: 0,
        codec: 'h264',
        resolution: '1080x1920',
        fps: '30',
        rank: true,
        top: 2,
        digest: true,
        digestOrder: 'score',
        keepClips: true,
        overwrite: true,
        expectedMtime: 42,
      },
    });
  });

  it('omits resolution and fps on copy-mode digest overwrite retry', async () => {
    const user = userEvent.setup();
    renderWithDigestHighlights();

    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(42);
      if (cmd === 'start_clips') {
        return Promise.reject({
          code: 'io.already_exists',
          message: '1 clip output(s) already exist',
          hint: '上書きしてください',
        });
      }
      return Promise.resolve(undefined);
    });

    await user.click(screen.getByTestId('clips-cut-digest'));
    const retryBtn = await screen.findByTestId('clips-overwrite-retry');
    await user.click(retryBtn);

    const retryReq = mockInvoke.mock.calls.at(-1)?.[1]?.req;
    expect(retryReq).toMatchObject({ codec: 'copy', digest: true, overwrite: true });
    expect(retryReq).not.toHaveProperty('resolution');
    expect(retryReq).not.toHaveProperty('fps');
  });

  it('has no axe violations with h264 vertical options and digest row visible', async () => {
    const user = userEvent.setup();
    const container = renderWithDigestHighlights();
    await user.selectOptions(screen.getByTestId('clips-codec'), 'h264');
    await user.selectOptions(screen.getByTestId('clips-resolution'), '1080x1920');
    expect(await axe(container)).toHaveNoViolations();
  }, 15000);
});

describe('ClipsScreen mutation coverage (#1303)', () => {
  it('uses metadata.source fallback and prefers selectedVideoPath for header path', () => {
    renderClips({}, { events: EVENTS });
    expect(screen.getByTestId('clips-path').textContent).toContain('2026-04-08 21-14-05.mkv');
    cleanup();

    renderClips({}, { events: EVENTS });
    act(() => {
      useAppStateStore.getState().setSelectedVideoPath('D:/override/rec.mkv');
    });
    expect(screen.getByTestId('clips-path').textContent).toContain('rec.mkv');
  });

  it('updates candidates and outsideCount reactively, excludes unknown outside signals, and hides idle notices', () => {
    renderClips(
      { status: 'idle', metadataPath: 'C:/other/metadata.json' },
      { noEventsKey: true, metadataPatch: { indicator_status: 'failed', warnings: [] } },
    );
    expect(screen.getByTestId('clips-empty')).toBeInTheDocument();
    expect(screen.queryByTestId('clips-empty-detail')).toBeNull();
    expect(screen.queryByTestId('clips-outside-note')).toBeNull();
    expect(screen.queryByTestId('clips-stale-note')).toBeNull();
    expect(screen.queryByTestId('clips-other-file-cancel')).toBeNull();

    const base = useMetadataStore.getState().metadata!;
    act(() => {
      useMetadataStore.setState({
        metadata: {
          ...base,
          events: [
            EVENTS[0],
            { ...EVENTS[1], match_index: null },
            EVENTS[2],
          ],
        },
      });
    });
    expect(screen.getByTestId('clips-candidate-1')).toBeInTheDocument();
    expect(screen.getByTestId('clips-outside-note').textContent).toBe(
      '1 件は試合区間の外にあるため切り抜けません。',
    );
  });

  it('ignores null runMetadataPath in sample mode and navigates from fallback buttons', async () => {
    const user = userEvent.setup();
    renderClips(
      { status: 'complete', metadataPath: null, result: CLIPS_RESULT },
      { filePath: null, events: EVENTS },
    );
    expect(screen.queryByTestId('clips-result')).toBeNull();
    cleanup();

    // metadata === null fallback button -> complete
    useAppStateStore.getState().reset();
    useMetadataStore.getState().clear();
    useAppStateStore.getState().navigate('clips');
    render(<ClipsScreen />);
    await user.click(screen.getByRole('button', { name: '◀ 一覧へ' }));
    expect(useAppStateStore.getState().screen).toBe('complete');
    cleanup();

    // empty candidates action button -> indicators
    renderClips({}, { events: [] });
    await user.click(screen.getByRole('button', { name: '⬦ KO / ASSIST を再検出' }));
    expect(useAppStateStore.getState().screen).toBe('indicators');
  });

  it('blocks execution when both diskMtime and knownMtime are null', async () => {
    const user = userEvent.setup();
    const origRefresh = useMetadataStore.getState().refreshFromDiskPreservingEdits;
    const refreshMock = vi.fn().mockResolvedValue(undefined);
    renderClips({}, { events: EVENTS });
    useMetadataStore.setState({
      loadedMtimeMs: null,
      refreshFromDiskPreservingEdits: refreshMock,
    });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_metadata_mtime') return Promise.resolve(null);
      return Promise.resolve(undefined);
    });
    try {
      await user.click(screen.getByTestId('clips-cut-1'));
      await screen.findByTestId('clips-stale-note');
      expect(refreshMock).toHaveBeenCalledTimes(1);
      expect(mockInvoke.mock.calls.some((c) => c[0] === 'start_clips')).toBe(false);
    } finally {
      useMetadataStore.setState({ refreshFromDiskPreservingEdits: origRefresh });
    }
  });

  it('clears marginsError when editing pre or post inputs', async () => {
    const user = userEvent.setup();
    renderClips({}, { events: EVENTS });
    const preInput = screen.getByLabelText('前 (秒)');
    const postInput = screen.getByLabelText('後 (秒)');

    await user.clear(preInput);
    await user.type(preInput, '-1');
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(screen.getByTestId('clips-margins-error')).toBeInTheDocument();
    await user.clear(preInput);
    await user.type(preInput, '5');
    expect(screen.queryByTestId('clips-margins-error')).toBeNull();

    await user.clear(postInput);
    await user.type(postInput, '-1');
    await user.click(screen.getByTestId('clips-preview-1'));
    expect(screen.getByTestId('clips-margins-error')).toBeInTheDocument();
    await user.clear(postInput);
    await user.type(postInput, '5');
    expect(screen.queryByTestId('clips-margins-error')).toBeNull();
  });

  it('renders null/active/empty-message progress states, empty output_paths, and error without hint', () => {
    renderClips(
      { status: 'running', progress: null },
      { events: EVENTS },
    );
    const prog1 = screen.getByTestId('clips-progress');
    expect(prog1.querySelector(`.${styles.progressTime}`)?.textContent).toBe('clip —');
    expect((prog1.querySelector(`.${styles.progressFill}`) as HTMLElement).style.width).toBe('0%');
    expect(prog1.querySelector(`.${styles.progressMessage}`)).toBeNull();
    cleanup();

    renderClips(
      {
        status: 'running',
        progress: { match_index: 1, percent: 50, stage: 'cutting', message: 'enc 1/2' },
      },
      { events: EVENTS },
    );
    const prog2 = screen.getByTestId('clips-progress');
    expect((prog2.querySelector(`.${styles.progressFill}`) as HTMLElement).style.width).toBe('50%');
    expect(prog2.querySelector(`.${styles.progressMessage}`)?.textContent).toBe('enc 1/2');
    cleanup();

    renderClips(
      {
        status: 'running',
        progress: { match_index: 1, percent: 50, stage: 'cutting', message: '' },
      },
      { events: EVENTS },
    );
    expect(screen.getByTestId('clips-progress').querySelector(`.${styles.progressMessage}`)).toBeNull();
    cleanup();

    renderClips(
      { status: 'complete', result: { ...CLIPS_RESULT, output_paths: [] } },
      { events: EVENTS },
    );
    expect(screen.getByTestId('clips-result').querySelector('ul')).toBeNull();
    cleanup();

    renderClips(
      { status: 'error', error: { message: 'boom', hint: null, code: null } },
      { events: EVENTS },
    );
    const alert = screen.getByRole('alert');
    expect(alert.querySelectorAll('span')).toHaveLength(1);
    expect(alert.textContent).toBe('boom');
  });

  it('renders group testid, MATCH_001 heading, unique keys, and button aria-labels', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      renderClips({}, { events: EVENTS });
      expect(screen.getByTestId('clips-group-1')).toHaveTextContent('MATCH_001');
      expect(screen.getByTestId('clips-preview-1')).toHaveAttribute(
        'aria-label',
        'KO 00:08:13 の範囲をプレビューで確認',
      );
      expect(screen.getByTestId('clips-cut-1')).toHaveAttribute(
        'aria-label',
        'KO 00:08:13 を切り抜く',
      );
      expect(errorSpy).not.toHaveBeenCalled();
    } finally {
      errorSpy.mockRestore();
    }
  });

  it('clears highlight score badges when metadata.highlights becomes empty while mounted', () => {
    renderClips(
      {},
      {
        events: EVENTS,
        metadataPatch: {
          highlights: [
            {
              index: 1,
              match_index: 1,
              start: 493.4,
              end: 494.9,
              score: 0.9,
              event_positions: [1],
              signal_ids: ['ko_indicator'],
            },
          ],
        },
      },
    );
    expect(screen.getByTestId('clips-score-1')).toBeInTheDocument();

    const base = useMetadataStore.getState().metadata!;
    act(() => {
      useMetadataStore.setState({
        metadata: {
          ...base,
          highlights: [],
        },
      });
    });
    expect(screen.queryByTestId('clips-score-1')).toBeNull();
  });
});
