import { fireEvent, render, screen } from '@testing-library/react';
import { axe } from 'jest-axe';
import { describe, expect, it, vi } from 'vitest';

import { ScreenHeader } from './ScreenHeader';
import layout from '../styles/screen-layout.module.css';

describe('ScreenHeader', () => {
  it('renders the back label and calls onBack on click', () => {
    const onBack = vi.fn();
    render(<ScreenHeader backLabel="◀ 一覧へ" onBack={onBack} caption="キャプション" />);
    const back = screen.getByRole('button', { name: '◀ 一覧へ' });
    expect(back).toBeEnabled();
    expect(back.hasAttribute('title')).toBe(false);
    fireEvent.click(back);
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it('disables the back button and surfaces the reason as its tooltip', () => {
    render(
      <ScreenHeader
        backLabel="◀ プレビュー"
        onBack={() => {}}
        backDisabled
        backDisabledReason="書き出し中はプレビューに戻れません"
        caption="エクスポート"
      />,
    );
    const back = screen.getByRole('button', { name: '◀ プレビュー' });
    expect(back).toBeDisabled();
    expect(back.getAttribute('title')).toBe('書き出し中はプレビューに戻れません');
  });

  it('omits the tooltip when the reason is missing even if disabled', () => {
    render(<ScreenHeader backLabel="◀" onBack={() => {}} backDisabled caption="c" />);
    const back = screen.getByRole('button', { name: '◀' });
    expect(back).toBeDisabled();
    expect(back.hasAttribute('title')).toBe(false);
  });

  it('renders the split input path with the test id and full-path title', () => {
    render(
      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => {}}
        videoPath="C:/recordings/clip.mkv"
        pathTestId="preview-path"
        caption="キャプション"
      />,
    );
    const path = screen.getByTestId('preview-path');
    expect(path.getAttribute('title')).toBe('C:/recordings/clip.mkv');
    expect(path.textContent).toContain('clip.mkv');
    expect(path.textContent).toContain('C:/recordings');
  });

  it('falls back to (video) when the path has no file name', () => {
    render(
      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => {}}
        videoPath="/"
        pathTestId="some-path"
        caption="c"
      />,
    );
    expect(screen.getByTestId('some-path').textContent).toContain('(video)');
  });

  it('does not render a path block without videoPath', () => {
    render(
      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => {}}
        pathTestId="never"
        caption="c"
      />,
    );
    expect(screen.queryByTestId('never')).toBeNull();
  });

  it('renders caption, title, purpose (with test id), children and trailing', () => {
    render(
      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => {}}
        caption="CLIPS"
        title="KO / ASSIST の前後を切り抜く"
        purpose="説明文"
        purposeTestId="clip-purpose"
        trailing={<span data-testid="trailing-slot">tail</span>}
      >
        <span data-testid="child-slot">child</span>
      </ScreenHeader>,
    );
    expect(screen.getByText('CLIPS')).toBeInTheDocument();
    expect(screen.getByText('KO / ASSIST の前後を切り抜く')).toBeInTheDocument();
    expect(screen.getByTestId('clip-purpose').textContent).toBe('説明文');
    expect(screen.getByTestId('child-slot')).toBeInTheDocument();
    expect(screen.getByTestId('trailing-slot')).toBeInTheDocument();
  });

  it('omits title / purpose when they are not supplied', () => {
    const { container } = render(
      <ScreenHeader backLabel="◀ 一覧へ" onBack={() => {}} caption="c" />,
    );
    expect(container.querySelector(`.${layout.title}`)).toBeNull();
    expect(container.querySelector(`.${layout.purpose}`)).toBeNull();
  });

  it('omits the caption when it is not supplied', () => {
    const { container } = render(
      <ScreenHeader backLabel="◀ 一覧へ" onBack={() => {}} />,
    );
    expect(container.querySelector(`.${layout.caption}`)).toBeNull();
    expect(container.querySelector(`.${layout.headerInfo}`)).not.toBeNull();
  });

  it('has no axe violations', async () => {
    const { container } = render(
      <ScreenHeader
        backLabel="◀ 一覧へ"
        onBack={() => {}}
        videoPath="C:/recordings/clip.mkv"
        pathTestId="axe-path"
        caption="キャプション"
        title="タイトル"
        purpose="目的"
      />,
    );
    expect(await axe(container)).toHaveNoViolations();
  });
});
