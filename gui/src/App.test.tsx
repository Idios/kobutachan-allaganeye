import { act, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue(undefined),
  convertFileSrc: (p: string) => `asset://localhost/${p}`,
}));

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
}));

// #523: ConfirmExitModal calls listen() on mount; stub it so the App
// test tree can render under jsdom.
vi.mock('@tauri-apps/api/event', () => ({
  listen: () => Promise.resolve(() => undefined),
}));

// #568: DropScreen subscribes to webview onDragDropEvent on mount; stub
// it so the App test tree can render under jsdom.
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: vi.fn().mockResolvedValue(() => undefined),
  }),
}));

import App from './App';
import { useAppStateStore } from './state/appStateStore';
import { useMetadataStore } from './state/metadataStore';
import { useRecentStore } from './state/recentStore';

beforeEach(() => {
  useAppStateStore.getState().reset();
  useMetadataStore.getState().clear();
  // #571: drop screen hydrates the recent list on mount; reset between
  // tests so state doesn't leak across the App routing suite.
  useRecentStore.getState().reset();
});

describe('App routing', () => {
  it('renders the drop screen by default on launch', () => {
    render(<App />);
    expect(screen.getByTestId('drop-screen')).toBeInTheDocument();
  });

  it('renders the detecting screen when navigate("detecting")', () => {
    useAppStateStore.getState().setSelectedVideoPath('/x/video.mkv');
    useAppStateStore.getState().navigate('detecting');
    render(<App />);
    expect(screen.getByTestId('detecting-screen')).toBeInTheDocument();
  });

  it('renders the complete screen when store has sample metadata', () => {
    useMetadataStore.getState().loadSample();
    useAppStateStore.getState().navigate('complete');
    render(<App />);
    expect(screen.getByTestId('complete-screen')).toBeInTheDocument();
  });

  it('renders the preview screen', () => {
    useMetadataStore.getState().loadSample();
    useAppStateStore.getState().openPreviewFor(4);
    render(<App />);
    expect(screen.getByTestId('preview-screen')).toBeInTheDocument();
  });

  it('renders the export screen', () => {
    useMetadataStore.getState().loadSample();
    useAppStateStore.getState().navigate('export');
    render(<App />);
    expect(screen.getByTestId('export-screen')).toBeInTheDocument();
  });

  it('renders the indicators screen', () => {
    useMetadataStore.getState().loadSample();
    useAppStateStore.getState().navigate('indicators');
    render(<App />);
    expect(screen.getByTestId('indicators-screen')).toBeInTheDocument();
  });

  it('does not render an in-app title bar (Windows native chrome is used instead)', () => {
    render(<App />);
    expect(screen.queryByTestId('window-chrome')).toBeNull();
  });

  it('does not render a side rail (SideRail removed in #677)', () => {
    render(<App />);
    expect(
      screen.queryByRole('navigation', { name: 'Allagan Eye navigation' }),
    ).toBeNull();
  });

  it('renders only the active screen and remounts PreviewScreen when selectedMatchIndex changes', () => {
    const { rerender } = render(<App />);
    expect(screen.getByTestId('drop-screen')).toBeInTheDocument();
    expect(screen.queryByTestId('complete-screen')).toBeNull();
    expect(screen.queryByTestId('preview-screen')).toBeNull();
    expect(screen.queryByTestId('export-screen')).toBeNull();

    act(() => {
      useMetadataStore.getState().loadSample();
      useAppStateStore.getState().navigate('complete');
    });
    rerender(<App />);
    expect(screen.getByTestId('complete-screen')).toBeInTheDocument();
    expect(screen.queryByTestId('drop-screen')).toBeNull();
    expect(screen.queryByTestId('preview-screen')).toBeNull();
    expect(screen.queryByTestId('export-screen')).toBeNull();

    act(() => {
      useAppStateStore.getState().openPreviewFor(1);
    });
    rerender(<App />);
    const preview1 = screen.getByTestId('preview-screen');

    act(() => {
      useAppStateStore.getState().openPreviewFor(2);
    });
    rerender(<App />);
    const preview2 = screen.getByTestId('preview-screen');
    expect(preview2).not.toBe(preview1);
  });
});
