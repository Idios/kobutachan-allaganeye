import { describe, expect, it } from 'vitest';

import { exportReducer } from './export';

describe('exportReducer', () => {
  it('goes idle -> running on START_CLICKED', () => {
    expect(exportReducer('idle', { type: 'START_CLICKED' })).toBe('running');
  });

  it('goes running -> cancelling on CANCEL_CLICKED', () => {
    expect(exportReducer('running', { type: 'CANCEL_CLICKED' })).toBe(
      'cancelling',
    );
  });

  it('goes running -> completed on PROGRESS_COMPLETE', () => {
    expect(exportReducer('running', { type: 'PROGRESS_COMPLETE' })).toBe(
      'completed',
    );
  });

  it('goes running -> error on EXPORT_ERROR', () => {
    expect(exportReducer('running', { type: 'EXPORT_ERROR' })).toBe('error');
  });

  // #1175: kill_tracked_processes が [中断] を経ずに呼ばれ、start_export が
  // summary.cancelled=true で resolve した場合 (minimap と同じ
  // belt-and-suspenders)。これが無いと running のまま永久スタックする。
  it('goes running -> idle on CANCEL_CONFIRMED (defensive: skip-CANCEL_CLICKED path)', () => {
    expect(exportReducer('running', { type: 'CANCEL_CONFIRMED' })).toBe(
      'idle',
    );
  });

  it('goes cancelling -> idle on CANCEL_CONFIRMED', () => {
    expect(exportReducer('cancelling', { type: 'CANCEL_CONFIRMED' })).toBe(
      'idle',
    );
  });

  it('goes cancelling -> idle on EXPORT_ERROR (treated as cancel-success)', () => {
    expect(exportReducer('cancelling', { type: 'EXPORT_ERROR' })).toBe('idle');
  });

  // #837 (P2-14) -- cancel 要求後に export が中断前に完了する race。出力は
  // 揃っているので completed が正。修正前は PROGRESS_COMPLETE 未処理で
  // cancelling に滞留し「中断中…」永久スタックだった。
  it('goes cancelling -> completed on PROGRESS_COMPLETE (#837)', () => {
    expect(exportReducer('cancelling', { type: 'PROGRESS_COMPLETE' })).toBe(
      'completed',
    );
  });

  it('goes completed -> idle on RESTART', () => {
    expect(exportReducer('completed', { type: 'RESTART' })).toBe('idle');
  });

  it('goes error -> idle on DISMISS_ERROR or RESTART', () => {
    expect(exportReducer('error', { type: 'DISMISS_ERROR' })).toBe('idle');
    expect(exportReducer('error', { type: 'RESTART' })).toBe('idle');
  });

  it('ignores events that do not apply to the current phase', () => {
    expect(exportReducer('idle', { type: 'CANCEL_CLICKED' })).toBe('idle');
    expect(exportReducer('completed', { type: 'CANCEL_CLICKED' })).toBe(
      'completed',
    );
    // #1175: an unrelated event while running must not fall through to the
    // CANCEL_CONFIRMED guard (keeps that guard from matching everything).
    expect(exportReducer('running', { type: 'RESTART' })).toBe('running');
    expect(exportReducer('cancelling', { type: 'START_CLICKED' })).toBe(
      'cancelling',
    );
    expect(exportReducer('error', { type: 'START_CLICKED' })).toBe('error');
  });
});
