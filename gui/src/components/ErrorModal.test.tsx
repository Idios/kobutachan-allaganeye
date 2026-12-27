import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { axe } from 'jest-axe';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { useErrorStore } from '../state/errorStore';
import { useMetadataStore } from '../state/metadataStore';
import type { Metadata } from '../types/metadata';
import { ErrorModal } from './ErrorModal';
import styles from './ErrorModal.module.css';

const invokeMock = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

describe('ErrorModal', () => {
  let writeTextSpy: ReturnType<typeof vi.fn>;
  let origClipboard: PropertyDescriptor | undefined;

  beforeEach(() => {
    origClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
    useErrorStore.getState().dismissError();
    useErrorStore.getState().setLogDir(null);
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
    writeTextSpy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: writeTextSpy },
      writable: true,
      configurable: true,
    });
  });

  afterEach(() => {
    useErrorStore.getState().dismissError();
    useMetadataStore.getState().clear();
    if (origClipboard) {
      Object.defineProperty(navigator, 'clipboard', origClipboard);
    } else {
      delete (navigator as unknown as { clipboard?: unknown }).clipboard;
    }
    vi.restoreAllMocks();
  });

  it('renders nothing when errorOpen is false', () => {
    const { container } = render(<ErrorModal />);
    expect(container.innerHTML).toBe('');
  });

  it('renders title, message and stack when errorOpen is true', () => {
    useErrorStore.getState().showError({
      errorTitle: 'My Title',
      errorMessage: 'something failed',
      errorStack: 'at line 1\nat line 2',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    expect(screen.getByText('My Title')).toBeTruthy();
    expect(screen.getByText('something failed')).toBeTruthy();
    expect(screen.getByText(/at line 1/)).toBeTruthy();
  });

  it('uses default title when none provided (panic)', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic msg',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    expect(screen.getByText('アプリ内部でエラーが発生しました')).toBeTruthy();
  });

  it('uses default title when none provided (non-panic)', () => {
    useErrorStore.getState().showError({
      errorMessage: 'js error msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    expect(screen.getByText('予期しないエラーが発生しました')).toBeTruthy();
  });

  it('renders Issue で報告する link with correct href', () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    const link = screen.getByText('Issue で報告する') as HTMLAnchorElement;
    expect(link.href).toContain('github.com/Idios/kobutachan-allaganeye/issues/new');
    expect(link.target).toBe('_blank');
    expect(link.rel).toContain('noopener');
  });

  it('shows アプリを終了 button only when isPanic is true', () => {
    useErrorStore.getState().showError({
      errorMessage: 'js error',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: false,
    });
    const { rerender } = render(<ErrorModal />);
    expect(screen.queryByText('アプリを終了')).toBeNull();

    useErrorStore.getState().dismissError();
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    rerender(<ErrorModal />);
    expect(screen.getByText('アプリを終了')).toBeTruthy();
  });

  it('shows 閉じる button only when isRecoverable is true', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    const { rerender } = render(<ErrorModal />);
    expect(screen.queryByText('閉じる')).toBeNull();

    useErrorStore.getState().dismissError();
    useErrorStore.getState().showError({
      errorMessage: 'recoverable',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    rerender(<ErrorModal />);
    expect(screen.getByText('閉じる')).toBeTruthy();
  });

  it('閉じる button calls dismissError', () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByText('閉じる'));
    expect(useErrorStore.getState().errorOpen).toBe(false);
  });

  it('アプリを終了 button calls invoke("force_exit_app")', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByText('アプリを終了'));
    expect(invokeMock).toHaveBeenCalledWith('force_exit_app');
  });

  it('詳細をコピー button writes JSON payload to clipboard', async () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorStack: 'stack-here',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByText('詳細をコピー'));
    expect(writeTextSpy).toHaveBeenCalledOnce();
    const payload = JSON.parse(writeTextSpy.mock.calls[0][0] as string);
    expect(payload.message).toBe('msg');
    expect(payload.stack).toBe('stack-here');
    expect(payload.category).toBe('js-error');
  });

  it('renders log folder row when logDir is set', () => {
    useErrorStore.getState().setLogDir('C:\\install\\logs');
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    expect(screen.getByText(/C:\\install\\logs/)).toBeTruthy();
    expect(screen.getByText('ログフォルダを開く')).toBeTruthy();
  });

  it('does not render log folder row when logDir is null', () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    expect(screen.queryByText('ログフォルダを開く')).toBeNull();
  });

  it('Escape dismisses recoverable error', () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(useErrorStore.getState().errorOpen).toBe(false);
  });

  it('Escape does NOT dismiss panic error', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(useErrorStore.getState().errorOpen).toBe(true);
  });

  it('has role=dialog and aria-modal', () => {
    useErrorStore.getState().showError({
      errorMessage: 'msg',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    const { container } = render(<ErrorModal />);
    const dialog = container.querySelector('[role="dialog"]');
    expect(dialog).toBeTruthy();
    expect(dialog?.getAttribute('aria-modal')).toBe('true');
    expect(dialog?.getAttribute('aria-labelledby')).toBe('ae-error-title');
  });

  it('has no axe violations (recoverable js-error)', async () => {
    useErrorStore.getState().showError({
      errorMessage: 'something failed',
      errorStack: 'at line 1',
      errorCategory: 'js-error',
      isPanic: false,
      isRecoverable: true,
    });
    const { container } = render(<ErrorModal />);
    expect(await axe(container)).toHaveNoViolations();
  });

  it('has no axe violations (panic, non-recoverable)', async () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic msg',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    const { container } = render(<ErrorModal />);
    expect(await axe(container)).toHaveNoViolations();
  });

  it('has no axe violations (tauri-command, with hint)', async () => {
    useErrorStore.getState().showError({
      errorTitle: '処理中に予期しないエラーが発生しました',
      errorMessage: 'Permission denied',
      errorHint: 'ファイル権限を確認してください',
      errorCategory: 'tauri-command',
      isPanic: false,
      isRecoverable: true,
    });
    const { container } = render(<ErrorModal />);
    expect(await axe(container)).toHaveNoViolations();
  });

  it('has no axe violations (integrity, panic with log row)', async () => {
    useErrorStore.getState().setLogDir('C:\\install\\logs');
    useErrorStore.getState().showError({
      errorMessage: '1 missing, 0 size mismatch',
      errorHint: 'Portable ZIP を再展開してください。',
      errorCategory: 'integrity',
      isPanic: true,
      isRecoverable: false,
    });
    const { container } = render(<ErrorModal />);
    expect(await axe(container)).toHaveNoViolations();
  });

  // #696: tauri-command category
  it('renders tauri-command title from errorTitle override (#696)', () => {
    useErrorStore.getState().showError({
      errorTitle: '処理中に予期しないエラーが発生しました',
      errorMessage: 'Permission denied',
      errorHint: 'ファイル権限を確認してください',
      errorCategory: 'tauri-command',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    expect(screen.getByText('処理中に予期しないエラーが発生しました')).toBeTruthy();
    expect(screen.getByText('Permission denied')).toBeTruthy();
    expect(screen.getByText('ファイル権限を確認してください')).toBeTruthy();
  });

  it('uses tauri-command default title when errorTitle omitted (#696 defensive)', () => {
    useErrorStore.getState().showError({
      errorMessage: 'Invalid state',
      errorCategory: 'tauri-command',
      isPanic: false,
      isRecoverable: true,
    });
    render(<ErrorModal />);
    expect(screen.getByText('処理中に予期しないエラーが発生しました')).toBeTruthy();
  });
});

describe('ErrorModal integrity category (#668)', () => {
  beforeEach(() => {
    useErrorStore.getState().dismissError();
    useErrorStore.getState().setLogDir(null);
  });

  it('renders integrity-specific default title when no override given', () => {
    useErrorStore.getState().showError({
      errorMessage: '1 missing, 0 size mismatch',
      errorCategory: 'integrity',
      isPanic: true,
      isRecoverable: false,
    });

    render(<ErrorModal />);

    // Default title for integrity category
    expect(screen.getByText('同梱物の検証に失敗しました')).toBeInTheDocument();
  });

  it('shows the close-app button (isPanic) and hides the dismiss button (isRecoverable=false)', () => {
    useErrorStore.getState().showError({
      errorTitle: '同梱物の検証に失敗しました',
      errorMessage: '1 missing, 0 size mismatch',
      errorHint: 'Portable ZIP を再展開してください。',
      errorCategory: 'integrity',
      isPanic: true,
      isRecoverable: false,
    });

    render(<ErrorModal />);

    expect(screen.getByRole('button', { name: 'アプリを終了' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '閉じる' })).not.toBeInTheDocument();
  });

  it('displays the re-extract hint from errorHint', () => {
    useErrorStore.getState().showError({
      errorMessage: '1 missing',
      errorHint: 'Portable ZIP を再展開してください。',
      errorCategory: 'integrity',
      isPanic: true,
      isRecoverable: false,
    });

    render(<ErrorModal />);

    expect(screen.getByText('Portable ZIP を再展開してください。')).toBeInTheDocument();
  });
});

describe('ErrorModal Issue 本文をコピー button (#669, Plan B clipboard)', () => {
  let writeTextSpy: ReturnType<typeof vi.fn>;
  let origClipboard: PropertyDescriptor | undefined;

  beforeEach(() => {
    origClipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
    useErrorStore.getState().dismissError();
    useErrorStore.getState().setLogDir('C:\\install\\logs');
    useMetadataStore.setState({
      metadata: {
        version: 'v2',
        source: 'sample.mkv',
        matches: [],
        system_info: {
          gpu_vendors_available: ['nvidia'],
          gpu_vendor_used: 'nvidia',
          vendor_preference: ['nvidia', 'amd', 'intel'],
        },
      } as unknown as Metadata,
    });
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'probe_environment_info') {
        return {
          allaganeye_version: '0.2.0',
          os_name: 'Microsoft Windows 11 (Build 22631)',
          cpu_info: 'AMD Ryzen 9 9950X3D (16C/32T)',
          memory_total_gb: 61.6,
          disk_free_gb: 1359.5,
          disk_total_gb: 3726.0,
          disk_drive: 'E:',
        };
      }
      if (cmd === 'read_error_log_tail') {
        return 'last log line A\nlast log line B';
      }
      return undefined;
    });
    writeTextSpy = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: writeTextSpy },
      writable: true,
      configurable: true,
    });
  });

  afterEach(() => {
    useErrorStore.getState().dismissError();
    useMetadataStore.getState().clear();
    if (origClipboard) {
      Object.defineProperty(navigator, 'clipboard', origClipboard);
    } else {
      delete (navigator as unknown as { clipboard?: unknown }).clipboard;
    }
  });

  it('"Issue で報告する" link points to the base bug_report.yml URL (no pre-fill query)', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    const link = screen.getByText('Issue で報告する') as HTMLAnchorElement;
    expect(link.href).toBe(
      'https://github.com/Idios/kobutachan-allaganeye/issues/new?template=bug_report.yml',
    );
    // 旧設計 (pre-fill URL) の query 残骸が無いことも assert
    expect(link.href).not.toContain('actual=');
    expect(link.href).not.toContain('environment=');
  });

  it('renders "Issue 本文をコピー" button', () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    expect(screen.getByRole('button', { name: 'Issue 本文をコピー' })).toBeInTheDocument();
  });

  it('copying the body writes Markdown sections (actual/environment/log) to clipboard', async () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic: x',
      errorStack: 'stack trace here',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));

    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledOnce();
    });
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 実際の動作');
    expect(body).toContain('panic: x');
    expect(body).toContain('stack trace here');
    expect(body).toContain('## 環境情報');
    expect(body).toContain('allaganeye 0.2.0');
    expect(body).toContain('CPU: AMD Ryzen 9 9950X3D');
    expect(body).toContain('GPU: nvidia');
    expect(body).toContain('## ログファイル (末尾抜粋)');
    expect(body).toContain('last log line A');
  });

  it('shows "Issue 本文をコピーしました" ack after a successful copy', async () => {
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));

    await waitFor(() => {
      expect(screen.getByText('Issue 本文をコピーしました')).toBeInTheDocument();
    });
  });

  it('still copies a body when log fetch fails (graceful — log section omitted)', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'probe_environment_info') {
        return {
          allaganeye_version: '0.2.0',
          os_name: 'Windows 11',
          cpu_info: 'CPU',
          memory_total_gb: 16.0,
          disk_free_gb: null,
          disk_total_gb: null,
          disk_drive: null,
        };
      }
      if (cmd === 'read_error_log_tail') {
        throw new Error('I/O failure');
      }
      return undefined;
    });
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));

    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledOnce();
    });
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 環境情報');
    expect(body).toContain('Windows 11');
    expect(body).not.toContain('## ログファイル');
  });

  it('still copies when both probe and log fetch fail (degraded but useful)', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'probe_environment_info') {
        throw new Error('probe failed');
      }
      if (cmd === 'read_error_log_tail') {
        throw new Error('I/O');
      }
      return undefined;
    });
    useErrorStore.getState().showError({
      errorMessage: 'panic',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));

    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledOnce();
    });
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 実際の動作');
    expect(body).toContain('panic');
    // environment は (no environment info) sentinel になる (probe + GPU 双方失敗)
    expect(body).toContain('## 環境情報');
  });

  it('still copies a body when metadata is null (e.g. panic before metadata load, GPU section -> "(unknown)")', async () => {
    // /iterate-review Round 1 #6: ErrorModal panic は metadata load 完了前にも
    // 発火しうるため、metadata=null 状態を component レベルで smoke test する。
    // helper level の同 path test は systemInfo.test.ts の null branch でカバー
    // 済みだが、E2E flow で button click → clipboard write の path が落ちない
    // ことを guard したい (regression 検知)。
    useMetadataStore.setState({ metadata: null });
    useErrorStore.getState().showError({
      errorMessage: 'panic before metadata load',
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    render(<ErrorModal />);
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));

    await waitFor(() => {
      expect(writeTextSpy).toHaveBeenCalledOnce();
    });
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 実際の動作');
    expect(body).toContain('panic before metadata load');
    expect(body).toContain('## 環境情報');
    // metadata=null path: GPU vendor list は formatSystemInfo() で "(unknown)"
    // sentinel になる (systemInfo.ts の null branch)
    expect(body).toContain('GPU: (unknown)');
  });

  it('covers initial state, exact hint paragraph spacing, panic button classes, log folder invoke, and null error/log fallbacks', async () => {
    useErrorStore.getState().showError({
      errorMessage: '',
      errorStack: null,
      errorHint: null,
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
    });
    const { container } = render(<ErrorModal />);
    expect(screen.queryByText('コピー完了')).toBeNull();
    expect(screen.queryByText('Issue 本文をコピーしました')).toBeNull();
    expect(container.querySelector('details')).toBeNull();
    const hintBlock = container.querySelector(`.${styles.hintBlock}`)!;
    expect(hintBlock.querySelectorAll('p')).toHaveLength(1);
    expect(hintBlock.querySelector('p')!.textContent).toBe(
      '問題が継続する場合は Issue 本文をコピー してから Issue で報告する か、バグ報告ガイドを参照してください。',
    );
    const exitBtn = screen.getByRole('button', { name: 'アプリを終了' });
    expect(exitBtn.className).toBe(`${styles.button} ${styles.buttonDanger}`);

    fireEvent.click(screen.getByRole('button', { name: 'ログフォルダを開く' }));
    expect(invokeMock).toHaveBeenCalledWith('open_folder_in_explorer', {
      path: 'C:\\install\\logs',
    });

    // Null log tail + empty errorMessage/errorStack must not emit 'Stack:' or log section
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'probe_environment_info') return null;
      if (cmd === 'read_error_log_tail') return null;
      return undefined;
    });
    fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));
    await waitFor(() => expect(writeTextSpy).toHaveBeenCalledOnce());
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 実際の動作\n\n(なし)');
    expect(body).not.toContain('Stack:');
    expect(body).not.toContain('## ログファイル');
  });

  it('disables Issue 本文をコピー while busy (preventing concurrent clicks) and handles null errorMessage', async () => {
    let resolveProbe!: (v: null) => void;
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === 'probe_environment_info') {
        return new Promise<null>((res) => {
          resolveProbe = res;
        });
      }
      if (cmd === 'read_error_log_tail') return Promise.resolve('');
      return Promise.resolve(undefined);
    });
    useErrorStore.setState({
      errorOpen: true,
      errorTitle: null,
      errorMessage: null,
      errorStack: null,
      errorHint: null,
      errorCategory: 'panic',
      isPanic: true,
      isRecoverable: false,
      logDir: 'C:\\install\\logs',
      timestamp: null,
    });
    render(<ErrorModal />);
    const btn = screen.getByRole('button', { name: 'Issue 本文をコピー' });
    fireEvent.click(btn);
    expect(btn).toBeDisabled();
    fireEvent.click(btn);
    expect(invokeMock.mock.calls.filter((c) => c[0] === 'probe_environment_info')).toHaveLength(1);

    resolveProbe(null);
    await waitFor(() => expect(btn).not.toBeDisabled());
    expect(writeTextSpy).toHaveBeenCalledOnce();
    const body = writeTextSpy.mock.calls[0][0] as string;
    expect(body).toContain('## 実際の動作\n\n(なし)');

    // Second click after completion must be allowed (busy reset in finally)
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'probe_environment_info') return null;
      if (cmd === 'read_error_log_tail') return '';
      return undefined;
    });
    fireEvent.click(btn);
    await waitFor(() => expect(writeTextSpy).toHaveBeenCalledTimes(2));
  });

  it('auto-clears copy acks after 1500ms and clears immediately on clipboard rejection', async () => {
    vi.useFakeTimers();
    try {
      useErrorStore.getState().showError({
        errorMessage: 'msg',
        errorCategory: 'js-error',
        isPanic: false,
        isRecoverable: true,
      });
      render(<ErrorModal />);

      // 詳細をコピー: resolve -> ack shown -> 1500ms clears
      writeTextSpy.mockResolvedValueOnce(undefined);
      fireEvent.click(screen.getByRole('button', { name: '詳細をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByText('コピー完了')).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1499);
      });
      expect(screen.getByText('コピー完了')).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(screen.queryByText('コピー完了')).toBeNull();

      // 詳細をコピー: resolve then reject -> clears immediately before 1500ms
      writeTextSpy.mockResolvedValueOnce(undefined);
      fireEvent.click(screen.getByRole('button', { name: '詳細をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByText('コピー完了')).toBeInTheDocument();
      writeTextSpy.mockRejectedValueOnce(new Error('denied'));
      fireEvent.click(screen.getByRole('button', { name: '詳細をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.queryByText('コピー完了')).toBeNull();

      // Issue 本文をコピー: resolve -> ack shown -> 1500ms clears
      writeTextSpy.mockResolvedValueOnce(undefined);
      fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByText('Issue 本文をコピーしました')).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1499);
      });
      expect(screen.getByText('Issue 本文をコピーしました')).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(screen.queryByText('Issue 本文をコピーしました')).toBeNull();

      // Issue 本文をコピー: resolve then reject -> clears immediately before 1500ms
      writeTextSpy.mockResolvedValueOnce(undefined);
      fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByText('Issue 本文をコピーしました')).toBeInTheDocument();
      writeTextSpy.mockRejectedValueOnce(new Error('denied'));
      fireEvent.click(screen.getByRole('button', { name: 'Issue 本文をコピー' }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.queryByText('Issue 本文をコピーしました')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
