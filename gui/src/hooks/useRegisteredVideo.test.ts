import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import { useRegisteredVideo } from './useRegisteredVideo';

beforeEach(() => {
  invokeMock.mockReset();
});

describe('useRegisteredVideo', () => {
  it('does not register anything without a source', () => {
    const { result } = renderHook(() => useRegisteredVideo(null));

    expect(invokeMock).not.toHaveBeenCalled();
    expect(result.current.videoUrl).toBeNull();
    expect(result.current.videoError).toBeNull();
  });

  it('exposes the HTTP URL returned by register_video', async () => {
    invokeMock.mockResolvedValue({
      url: 'http://127.0.0.1:0/video/token',
      token: 'token',
    });

    const { result } = renderHook(() => useRegisteredVideo('E:/v.mp4'));

    await waitFor(() =>
      expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/token'),
    );
    expect(invokeMock).toHaveBeenCalledWith('register_video', {
      path: 'E:/v.mp4',
    });
    expect(result.current.videoError).toBeNull();
  });

  // #678: Tauri の AppError は struct で返る。`String(e)` だと
  // "[object Object]" になるため、toErrorState を通した message を返す。
  it('normalises an AppError struct into its message (#678)', async () => {
    invokeMock.mockRejectedValue({
      code: 'io.read_failed',
      message: 'video not found',
      hint: 'check the path',
    });

    const { result } = renderHook(() => useRegisteredVideo('E:/missing.mp4'));

    await waitFor(() => expect(result.current.videoError).toBe('video not found'));
    expect(result.current.videoUrl).toBeNull();
  });

  it('falls back to the Error message for plain errors', async () => {
    invokeMock.mockRejectedValue(new Error('boom'));

    const { result } = renderHook(() => useRegisteredVideo('E:/v.mp4'));

    await waitFor(() => expect(result.current.videoError).toBe('boom'));
  });

  it('re-registers when the source changes', async () => {
    invokeMock
      .mockResolvedValueOnce({ url: 'http://127.0.0.1:0/video/one' })
      .mockResolvedValueOnce({ url: 'http://127.0.0.1:0/video/two' });

    const { result, rerender } = renderHook(
      ({ source }: { source: string }) => useRegisteredVideo(source),
      { initialProps: { source: 'E:/one.mp4' } },
    );
    await waitFor(() =>
      expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/one'),
    );

    rerender({ source: 'E:/two.mp4' });
    await waitFor(() =>
      expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/two'),
    );
    expect(invokeMock).toHaveBeenCalledTimes(2);
  });

  it('ignores stale resolve/reject after source changes and clears opposite state on transitions', async () => {
    let resolveA!: (v: { url: string }) => void;
    let rejectA2!: (e: unknown) => void;
    invokeMock
      .mockReturnValueOnce(new Promise((res) => { resolveA = res; }))
      .mockResolvedValueOnce({ url: 'http://127.0.0.1:0/video/b' })
      .mockReturnValueOnce(new Promise((_res, rej) => { rejectA2 = rej; }))
      .mockRejectedValueOnce(new Error('fail-d'))
      .mockResolvedValueOnce({ url: 'http://127.0.0.1:0/video/e' });

    const { result, rerender } = renderHook(
      ({ source }: { source: string }) => useRegisteredVideo(source),
      { initialProps: { source: 'E:/a.mp4' } },
    );

    rerender({ source: 'E:/b.mp4' });
    await waitFor(() =>
      expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/b'),
    );

    await act(async () => {
      resolveA({ url: 'http://127.0.0.1:0/video/stale-a' });
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/b');
    expect(result.current.videoError).toBeNull();

    // stale reject must not overwrite current URL or set videoError
    rerender({ source: 'E:/c.mp4' });
    rerender({ source: 'E:/d.mp4' });
    await waitFor(() => expect(result.current.videoError).toBe('fail-d'));
    expect(result.current.videoUrl).toBeNull();

    await act(async () => {
      rejectA2(new Error('stale-c'));
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(result.current.videoError).toBe('fail-d');

    // error -> success clears videoError
    rerender({ source: 'E:/e.mp4' });
    await waitFor(() =>
      expect(result.current.videoUrl).toBe('http://127.0.0.1:0/video/e'),
    );
    expect(result.current.videoError).toBeNull();
  });
});
