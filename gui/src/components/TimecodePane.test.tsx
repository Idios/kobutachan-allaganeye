import { fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { describe, expect, it, vi } from 'vitest';

import { parseTimecode, TimecodePane } from './TimecodePane';
import styles from './TimecodePane.module.css';

describe('parseTimecode', () => {
  it('trims whitespace, parses optional fractions, multi-digit hours, and negatives, and rejects affix junk', () => {
    expect(parseTimecode(' 0:01:02.30 ', 60)).toBeCloseTo(62.5, 8);
    expect(parseTimecode('12:00:00', 60)).toBe(43200);
    expect(parseTimecode('0:01:02', 60)).toBe(62);
    expect(parseTimecode('-0:01:00', 60)).toBe(-60);
    expect(parseTimecode('x0:01:02', 60)).toBeNull();
    expect(parseTimecode('0:01:02x', 60)).toBeNull();
  });
});

describe('TimecodePane', () => {
  it('applies exact pane classes, default disabled props, video controls=false, and paused-gated timeupdate', () => {
    const onActivate = vi.fn();
    const onTChange = vi.fn();
    const ref = createRef<HTMLVideoElement>();

    const { rerender } = render(
      <TimecodePane
        label="IN boundary"
        active={true}
        t={10}
        onActivate={onActivate}
        onTChange={onTChange}
        videoUrl="http://127.0.0.1/v.mp4"
        videoError={null}
        videoRef={ref}
        fps={60}
      />,
    );

    const paneBtn = screen.getByRole('button');
    expect(paneBtn.className).toBe(`${styles.pane} ${styles.paneActive}`);

    const input = screen.getByLabelText('IN boundary timecode') as HTMLInputElement;
    expect(input).not.toBeDisabled();

    const video = screen.getByLabelText('IN boundary video') as HTMLVideoElement;
    expect(video.controls).toBe(false);

    Object.defineProperty(video, 'currentTime', { value: 42.5, configurable: true });
    Object.defineProperty(video, 'paused', { value: true, configurable: true });
    fireEvent.timeUpdate(video);
    expect(onTChange).not.toHaveBeenCalled();

    Object.defineProperty(video, 'paused', { value: false, configurable: true });
    fireEvent.timeUpdate(video);
    expect(onTChange).toHaveBeenCalledWith(42.5);

    rerender(
      <TimecodePane
        label="OUT boundary"
        active={false}
        t={20}
        onActivate={onActivate}
        onTChange={onTChange}
        videoUrl={null}
        videoError={null}
        videoRef={ref}
        fps={60}
        disabled={true}
      />,
    );
    expect(screen.getByRole('button').className).toBe(styles.pane);
    const outInput = screen.getByLabelText('OUT boundary timecode');
    expect(outInput).toBeDisabled();
    expect(outInput.hasAttribute('title')).toBe(false);
  });
});
