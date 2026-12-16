import { describe, expect, it } from 'vitest';

import { useAppStateStore } from './appStateStore';

describe('useAppStateStore initial state', () => {
  it('starts with score order and an empty top-N input before any reset()', () => {
    const state = useAppStateStore.getState();
    expect(state.clipSortMode).toBe('score');
    expect(state.clipTopText).toBe('');
  });
});
