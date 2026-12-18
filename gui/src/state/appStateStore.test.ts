import { beforeEach, describe, expect, it } from 'vitest';

import { DEFAULT_DETECTION_PARAMS, useAppStateStore } from './appStateStore';

beforeEach(() => {
  useAppStateStore.getState().reset();
});

describe('useAppStateStore.navigate', () => {
  it('switches the current screen', () => {
    useAppStateStore.getState().navigate('complete');
    expect(useAppStateStore.getState().screen).toBe('complete');
  });

  it('keeps selectedMatchIndex and selectedVideoPath intact when navigating', () => {
    useAppStateStore.getState().selectMatch(3);
    useAppStateStore.getState().setSelectedVideoPath('C:/video.mkv');
    useAppStateStore.getState().navigate('preview');
    const state = useAppStateStore.getState();
    expect(state.screen).toBe('preview');
    expect(state.selectedMatchIndex).toBe(3);
    expect(state.selectedVideoPath).toBe('C:/video.mkv');
  });
});

describe('useAppStateStore.selectMatch', () => {
  it('sets and clears the selected match index', () => {
    useAppStateStore.getState().selectMatch(5);
    expect(useAppStateStore.getState().selectedMatchIndex).toBe(5);
    useAppStateStore.getState().selectMatch(null);
    expect(useAppStateStore.getState().selectedMatchIndex).toBeNull();
  });
});

describe('useAppStateStore.openPreviewFor', () => {
  it('sets selectedMatchIndex and moves to preview in one action', () => {
    useAppStateStore.getState().openPreviewFor(7);
    const state = useAppStateStore.getState();
    expect(state.selectedMatchIndex).toBe(7);
    expect(state.screen).toBe('preview');
  });
});

describe('useAppStateStore.setSelectedVideoPath', () => {
  it('records and clears the selected video path', () => {
    useAppStateStore.getState().setSelectedVideoPath('D:/clip.mp4');
    expect(useAppStateStore.getState().selectedVideoPath).toBe('D:/clip.mp4');
    useAppStateStore.getState().setSelectedVideoPath(null);
    expect(useAppStateStore.getState().selectedVideoPath).toBeNull();
  });

  // #545 review (2026-04-25): Tauri が Windows で返す `\\?\` extended-length
  // path prefix を保存前に正規化する。
  it('strips Windows \\\\?\\ extended-length prefix before storing', () => {
    useAppStateStore
      .getState()
      .setSelectedVideoPath('\\\\?\\E:\\videos\\clip.mkv');
    expect(useAppStateStore.getState().selectedVideoPath).toBe(
      'E:\\videos\\clip.mkv',
    );
  });

  it('converts \\\\?\\UNC\\ prefix into the standard \\\\ form', () => {
    useAppStateStore
      .getState()
      .setSelectedVideoPath('\\\\?\\UNC\\server\\share\\clip.mkv');
    expect(useAppStateStore.getState().selectedVideoPath).toBe(
      '\\\\server\\share\\clip.mkv',
    );
  });

  it('passes through paths without the prefix unchanged', () => {
    useAppStateStore.getState().setSelectedVideoPath('E:\\videos\\clip.mkv');
    expect(useAppStateStore.getState().selectedVideoPath).toBe(
      'E:\\videos\\clip.mkv',
    );
    useAppStateStore.getState().setSelectedVideoPath('/home/user/file.mkv');
    expect(useAppStateStore.getState().selectedVideoPath).toBe(
      '/home/user/file.mkv',
    );
  });
});

describe('useAppStateStore.reset', () => {
  it('returns the store to the initial drop screen state', () => {
    useAppStateStore.setState({
      screen: 'export',
      selectedMatchIndex: 4,
      selectedVideoPath: '/tmp/foo.mkv',
    });
    useAppStateStore.getState().reset();
    const state = useAppStateStore.getState();
    expect(state.screen).toBe('drop');
    expect(state.selectedMatchIndex).toBeNull();
    expect(state.selectedVideoPath).toBeNull();
  });

  // #613: detect parameters tuned on the drop screen reset back to defaults.
  it('resets detectionParams back to defaults', () => {
    useAppStateStore
      .getState()
      .setDetectionParams({ blackoutThreshold: 30, gpu: false });
    useAppStateStore.getState().reset();
    expect(useAppStateStore.getState().detectionParams).toEqual(
      DEFAULT_DETECTION_PARAMS,
    );
  });
});

// #893 R2
describe('useAppStateStore.lastExportOutputDir', () => {
  it('starts as null', () => {
    expect(useAppStateStore.getState().lastExportOutputDir).toBeNull();
  });

  it('setLastExportOutputDir stores a dir string', () => {
    useAppStateStore.getState().setLastExportOutputDir('E:/exports');
    expect(useAppStateStore.getState().lastExportOutputDir).toBe('E:/exports');
  });

  it('setLastExportOutputDir accepts null to clear', () => {
    useAppStateStore.getState().setLastExportOutputDir('E:/exports');
    useAppStateStore.getState().setLastExportOutputDir(null);
    expect(useAppStateStore.getState().lastExportOutputDir).toBeNull();
  });

  it('reset() clears lastExportOutputDir', () => {
    useAppStateStore.getState().setLastExportOutputDir('E:/exports');
    useAppStateStore.getState().reset();
    expect(useAppStateStore.getState().lastExportOutputDir).toBeNull();
  });
});

// #613
describe('useAppStateStore.clipRange (#1131 Phase B2)', () => {
  it('starts as null', () => {
    expect(useAppStateStore.getState().clipRange).toBeNull();
  });

  it('setClipRange stores the absolute seconds window', () => {
    useAppStateStore
      .getState()
      .setClipRange({ start: 483.4, end: 504.9, matchIndex: 3, position: 7 });
    expect(useAppStateStore.getState().clipRange).toEqual({
      start: 483.4,
      end: 504.9,
      matchIndex: 3,
      position: 7,
    });
  });

  it('setClipRange accepts null to clear', () => {
    useAppStateStore.getState().setClipRange({ start: 1, end: 2, matchIndex: 1, position: null });
    useAppStateStore.getState().setClipRange(null);
    expect(useAppStateStore.getState().clipRange).toBeNull();
  });

  it('reset() clears clipRange', () => {
    useAppStateStore.getState().setClipRange({ start: 1, end: 2, matchIndex: 1, position: null });
    useAppStateStore.getState().reset();
    expect(useAppStateStore.getState().clipRange).toBeNull();
  });

  it('openPreviewFor clears a stale clipRange (#1229 review 1-3)', () => {
    useAppStateStore
      .getState()
      .setClipRange({ start: 1, end: 2, matchIndex: 1, position: null });
    useAppStateStore.getState().openPreviewFor(1);
    expect(useAppStateStore.getState().clipRange).toBeNull();
    expect(useAppStateStore.getState().screen).toBe('preview');
    expect(useAppStateStore.getState().selectedMatchIndex).toBe(1);
  });

  it('navigate("clips") is a valid screen', () => {
    useAppStateStore.getState().navigate('clips');
    expect(useAppStateStore.getState().screen).toBe('clips');
  });
});

describe('useAppStateStore.clipSortMode / clipTopText', () => {
  it('defaults to score order and an empty top-N input and persists updates', () => {
    expect(useAppStateStore.getState().clipSortMode).toBe('score');
    expect(useAppStateStore.getState().clipTopText).toBe('');
    useAppStateStore.getState().setClipSortMode('time');
    useAppStateStore.getState().setClipTopText('3');
    expect(useAppStateStore.getState().clipSortMode).toBe('time');
    expect(useAppStateStore.getState().clipTopText).toBe('3');
    useAppStateStore.getState().reset();
    expect(useAppStateStore.getState().clipSortMode).toBe('score');
    expect(useAppStateStore.getState().clipTopText).toBe('');
  });
});

describe('useAppStateStore.detectionParams', () => {
  it('starts at the default values', () => {
    expect(useAppStateStore.getState().detectionParams).toEqual(
      DEFAULT_DETECTION_PARAMS,
    );
  });

  it('setDetectionParams patches a single field without touching others', () => {
    useAppStateStore.getState().setDetectionParams({ blackoutThreshold: 22 });
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.blackoutThreshold).toBe(22);
    expect(dp.workers).toBe(DEFAULT_DETECTION_PARAMS.workers);
    expect(dp.gpu).toBe(DEFAULT_DETECTION_PARAMS.gpu);
  });

  it('setDetectionParams supports multiple fields in one call', () => {
    useAppStateStore
      .getState()
      .setDetectionParams({ workers: 8, gpu: true });
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.workers).toBe(8);
    expect(dp.gpu).toBe(true);
  });

  it('resetDetectionParams restores defaults without touching the rest of state', () => {
    useAppStateStore.getState().setSelectedVideoPath('C:/video.mkv');
    useAppStateStore
      .getState()
      .setDetectionParams({ blackoutThreshold: 30, gpu: false });
    useAppStateStore.getState().resetDetectionParams();
    const state = useAppStateStore.getState();
    expect(state.detectionParams).toEqual(DEFAULT_DETECTION_PARAMS);
    // selectedVideoPath must NOT be cleared by resetDetectionParams.
    expect(state.selectedVideoPath).toBe('C:/video.mkv');
  });

  it('defaults the duration controls to the CLI defaults (#1255 / #1256)', () => {
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.minBlackoutDuration).toBe(3.0);
    expect(dp.minMatchDuration).toBe(300.0);
  });

  it('setDetectionParams updates the duration controls independently (#1255 / #1256)', () => {
    useAppStateStore.getState().setDetectionParams({ minBlackoutDuration: 5 });
    expect(useAppStateStore.getState().detectionParams.minBlackoutDuration).toBe(5);
    expect(useAppStateStore.getState().detectionParams.minMatchDuration).toBe(300);
    useAppStateStore.getState().setDetectionParams({ minMatchDuration: 60 });
    expect(useAppStateStore.getState().detectionParams.minMatchDuration).toBe(60);
    expect(useAppStateStore.getState().detectionParams.minBlackoutDuration).toBe(5);
  });

  it('resetDetectionParams restores the duration controls (#1255 / #1256)', () => {
    useAppStateStore.getState().setDetectionParams({
      minBlackoutDuration: 0.5,
      minMatchDuration: 60,
    });
    useAppStateStore.getState().resetDetectionParams();
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.minBlackoutDuration).toBe(3.0);
    expect(dp.minMatchDuration).toBe(300.0);
  });

  // #1136 -- 検知経路 (--masked / --vtuber) は排他なので 3 値 1 本。
  it('defaults detectionPath to standard (#1136)', () => {
    expect(useAppStateStore.getState().detectionParams.detectionPath).toBe(
      'standard',
    );
  });

  it('setDetectionParams switches detectionPath without touching the rest (#1136)', () => {
    useAppStateStore.getState().setDetectionParams({ detectionPath: 'masked' });
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.detectionPath).toBe('masked');
    expect(dp.blackoutThreshold).toBe(
      DEFAULT_DETECTION_PARAMS.blackoutThreshold,
    );
    expect(dp.gpu).toBe(DEFAULT_DETECTION_PARAMS.gpu);
  });

  it('resetDetectionParams clears detectionPath back to standard (#1136)', () => {
    useAppStateStore.getState().setDetectionParams({ detectionPath: 'vtuber' });
    useAppStateStore.getState().resetDetectionParams();
    expect(useAppStateStore.getState().detectionParams.detectionPath).toBe(
      'standard',
    );
  });
});
