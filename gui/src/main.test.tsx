import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { createRootMock, renderMock, installErrorMock, installShortcutMock, invokeMock } =
  vi.hoisted(() => ({
    renderMock: vi.fn(),
    createRootMock: vi.fn(),
    installErrorMock: vi.fn(),
    installShortcutMock: vi.fn(),
    invokeMock: vi.fn(),
  }));

vi.mock('react-dom/client', () => ({
  createRoot: createRootMock,
}));
vi.mock('@tauri-apps/api/core', () => ({
  invoke: invokeMock,
}));
vi.mock('./lib/globalErrorListener', () => ({
  installGlobalErrorListener: installErrorMock,
}));
vi.mock('./lib/preventBrowserShortcuts', () => ({
  installBrowserShortcutSuppressor: installShortcutMock,
}));
vi.mock('./App', () => ({
  default: () => null,
}));
vi.mock('./components/ErrorBoundary', () => ({
  ErrorBoundary: ({ children }: { children: unknown }) => children,
}));
vi.mock('./components/ErrorModal', () => ({
  ErrorModal: () => null,
}));

describe('main.tsx bootstrap', () => {
  beforeEach(() => {
    vi.resetModules();
    renderMock.mockReset();
    createRootMock.mockReset().mockReturnValue({ render: renderMock });
    installErrorMock.mockReset();
    installShortcutMock.mockReset();
    invokeMock.mockReset();
    document.body.innerHTML = '';
    delete (window as unknown as { __aeInvoke?: unknown }).__aeInvoke;
  });

  afterEach(() => {
    vi.unstubAllEnvs();
    document.body.innerHTML = '';
    delete (window as unknown as { __aeInvoke?: unknown }).__aeInvoke;
  });

  it('throws when #root element is missing', async () => {
    vi.stubEnv('DEV', false);
    vi.stubEnv('PROD', true);
    await expect(import('./main')).rejects.toThrow('root element not found');
  });

  it('installs shortcut suppressor in PROD without exposing __aeInvoke', async () => {
    vi.stubEnv('DEV', false);
    vi.stubEnv('PROD', true);
    const rootEl = document.createElement('div');
    rootEl.id = 'root';
    document.body.appendChild(rootEl);

    await import('./main');
    expect(installShortcutMock).toHaveBeenCalledTimes(1);
    expect(installErrorMock).toHaveBeenCalledTimes(1);
    expect((window as unknown as { __aeInvoke?: unknown }).__aeInvoke).toBeUndefined();
    expect(createRootMock).toHaveBeenCalledWith(rootEl);
    expect(renderMock).toHaveBeenCalledTimes(1);
  });

  it('exposes __aeInvoke in DEV without installing shortcut suppressor', async () => {
    vi.stubEnv('DEV', true);
    vi.stubEnv('PROD', false);
    const rootEl = document.createElement('div');
    rootEl.id = 'root';
    document.body.appendChild(rootEl);

    await import('./main');
    expect(installShortcutMock).not.toHaveBeenCalled();
    expect(installErrorMock).toHaveBeenCalledTimes(1);
    expect((window as unknown as { __aeInvoke?: unknown }).__aeInvoke).toBe(invokeMock);
    expect(createRootMock).toHaveBeenCalledWith(rootEl);
    expect(renderMock).toHaveBeenCalledTimes(1);
  });
});
