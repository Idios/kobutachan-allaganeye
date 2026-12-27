import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';

import type { Match } from '../types/metadata';
import { BrightnessTimeline } from './BrightnessTimeline';

function sampleMatches(): Match[] {
  return [
    {
      index: 1,
      start_time: 0,
      end_time: 100,
      start_display: '0:00',
      end_display: '1:40',
      duration: 100,
      duration_display: '1m40s',
      type: 'fl_match',
      output_file: 'match_001.mp4',
    },
    {
      index: 2,
      start_time: 200,
      end_time: 300,
      start_display: '3:20',
      end_display: '5:00',
      duration: 100,
      duration_display: '1m40s',
      type: 'unknown',
      output_file: 'match_002.mp4',
    },
  ];
}

describe('BrightnessTimeline', () => {
  it('renders a path for brightness samples', () => {
    render(
      <BrightnessTimeline
        samples={[100, 50, 20, 200]}
        duration={400}
        matches={[]}
        selectedIndex={null}
      />,
    );
    const svg = screen.getByTestId('brightness-timeline');
    expect(svg.querySelector('path')).not.toBeNull();
  });

  it('renders one match block per match', () => {
    render(
      <BrightnessTimeline
        samples={[100, 100]}
        duration={400}
        matches={sampleMatches()}
        selectedIndex={null}
      />,
    );
    expect(screen.getByTestId('match-block-1')).toBeInTheDocument();
    expect(screen.getByTestId('match-block-2')).toBeInTheDocument();
  });

  it('calls onSelectMatch when a block is clicked', async () => {
    const onSelect = vi.fn();
    render(
      <BrightnessTimeline
        samples={[100, 100]}
        duration={400}
        matches={sampleMatches()}
        selectedIndex={null}
        onSelectMatch={onSelect}
      />,
    );
    const user = userEvent.setup();
    await user.click(screen.getByTestId('match-block-2'));
    expect(onSelect).toHaveBeenCalledWith(2);
  });

  it('highlights the selected match with stroke', () => {
    render(
      <BrightnessTimeline
        samples={[100, 100]}
        duration={400}
        matches={sampleMatches()}
        selectedIndex={2}
      />,
    );
    const selRect = screen
      .getByTestId('match-block-2')
      .querySelector('rect');
    const otherRect = screen
      .getByTestId('match-block-1')
      .querySelector('rect');
    expect(selRect?.getAttribute('stroke')).toBe('var(--ae-gold-bright)');
    expect(otherRect?.getAttribute('stroke')).toBe('none');
  });

  it('uses custom threshold when provided', () => {
    render(
      <BrightnessTimeline
        samples={[5, 5]}
        duration={100}
        matches={[]}
        selectedIndex={null}
        threshold={10}
      />,
    );
    const label = screen
      .getByTestId('brightness-timeline')
      .querySelector('text');
    expect(label?.textContent).toBe('threshold=10');
  });

  it('makes each match block keyboard-focusable with role/aria-label (#587)', () => {
    render(
      <BrightnessTimeline
        samples={[100, 100]}
        duration={400}
        matches={sampleMatches()}
        selectedIndex={null}
      />,
    );
    const block1 = screen.getByTestId('match-block-1');
    expect(block1.getAttribute('tabindex')).toBe('0');
    expect(block1.getAttribute('role')).toBe('button');
    expect(block1.getAttribute('aria-label')).toContain('match 1');
    expect(block1.getAttribute('aria-label')).toContain('FL');
    const block2 = screen.getByTestId('match-block-2');
    expect(block2.getAttribute('aria-label')).toContain('不明');
  });

  it('Enter / Space on a focused match block calls onSelectMatch (#587)', async () => {
    const onSelect = vi.fn();
    render(
      <BrightnessTimeline
        samples={[100, 100]}
        duration={400}
        matches={sampleMatches()}
        selectedIndex={null}
        onSelectMatch={onSelect}
      />,
    );
    const block1 = screen.getByTestId('match-block-1');
    block1.focus();
    const user = userEvent.setup();
    await user.keyboard('{Enter}');
    expect(onSelect).toHaveBeenCalledWith(1);
    onSelect.mockClear();
    block1.focus();
    await user.keyboard(' ');
    expect(onSelect).toHaveBeenCalledWith(1);
  });

  it('renders exact viewBox, grid, threshold, blackout, match, and tick geometry and reacts to prop changes', async () => {
    const onSelect = vi.fn();
    const matches: Match[] = [
      {
        index: 1,
        start_time: 40,
        end_time: 100,
        start_display: '0:40',
        end_display: '1:40',
        duration: 60,
        duration_display: '1m00s',
        type: 'fl_match',
        output_file: 'match_001.mp4',
      },
      {
        index: 2,
        start_time: 140,
        end_time: 200,
        start_display: '2:20',
        end_display: '3:20',
        duration: 60,
        duration_display: '1m00s',
        type: 'unknown',
        output_file: 'match_002.mp4',
      },
    ];
    const { rerender } = render(
      <BrightnessTimeline
        samples={[100, 0, 0, 100]}
        duration={240}
        matches={matches}
        selectedIndex={1}
        onSelectMatch={onSelect}
        threshold={20}
      />,
    );

    const svg = screen.getByTestId('brightness-timeline');
    expect(svg.getAttribute('viewBox')).toBe('0 0 700 148');

    const lines = Array.from(svg.querySelectorAll('line'));
    // First 4 lines: grid at [50, 100, 150, 200]
    const expectedGridY = [50, 100, 150, 200].map((v) => String(100 - (v / 255) * 100));
    expect(lines.slice(0, 4).map((l) => l.getAttribute('y1'))).toEqual(expectedGridY);
    expect(lines.slice(0, 4).map((l) => l.getAttribute('y2'))).toEqual(expectedGridY);

    // 5th line: threshold line at threshold=20
    const expectedThreshY = 100 - (20 / 255) * 100;
    expect(Number(lines[4].getAttribute('y1'))).toBeCloseTo(expectedThreshY, 8);
    const threshText = svg.querySelector('text')!;
    expect(Number(threshText.getAttribute('y'))).toBeCloseTo(expectedThreshY - 2, 8);

    // Blackout band: samples [100, 0, 0, 100], duration=240 -> start=80, end=240
    const blackoutRect = svg.querySelector(':scope > rect')!;
    const bx = Number(blackoutRect.getAttribute('x'));
    const bw = Number(blackoutRect.getAttribute('width'));
    expect(bx).toBeCloseTo(700 / 3, 4);
    expect(bw).toBeCloseTo((700 * 2) / 3, 4);

    // Brightness line + fill paths
    const paths = svg.querySelectorAll(':scope > path');
    expect(paths).toHaveLength(2);
    const lineD = paths[0].getAttribute('d')!;
    expect(paths[1].getAttribute('d')).toBe(`${lineD} L 700 100 L 0 100 Z`);

    // Match blocks (selected fl_match + unselected unknown)
    const block1 = screen.getByTestId('match-block-1');
    const r1 = block1.querySelector('rect')!;
    const t1 = block1.querySelector('text')!;
    expect(Number(r1.getAttribute('x'))).toBeCloseTo((40 / 240) * 700, 6);
    expect(r1.getAttribute('y')).toBe('106');
    expect(Number(r1.getAttribute('width'))).toBeCloseTo((60 / 240) * 700, 6);
    expect(r1.getAttribute('fill')).toBe('var(--ae-gold)');
    expect(r1.getAttribute('opacity')).toBe('1');
    expect(r1.getAttribute('stroke-width')).toBe('1');
    expect(Number(t1.getAttribute('x'))).toBeCloseTo((40 / 240) * 700 + 2, 6);
    expect(t1.getAttribute('y')).toBe('118');
    expect(t1.textContent).toBe('01');

    const r2 = screen.getByTestId('match-block-2').querySelector('rect')!;
    expect(r2.getAttribute('fill')).toBe('var(--ae-gold-dim)');
    expect(r2.getAttribute('opacity')).toBe('0.55');
    expect(r2.getAttribute('stroke-width')).toBe('0');

    // Keyboard: non-Enter/Space ignored; Enter calls preventDefault
    const keyA = new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true });
    block1.dispatchEvent(keyA);
    expect(keyA.defaultPrevented).toBe(false);
    expect(onSelect).not.toHaveBeenCalled();
    const enter = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
    block1.dispatchEvent(enter);
    expect(enter.defaultPrevented).toBe(true);
    expect(onSelect).toHaveBeenCalledWith(1);

    // 5 time-axis ticks (lines 5..9, texts after threshold + 2 match labels)
    const tickLines = lines.slice(5);
    expect(tickLines).toHaveLength(5);
    const tickPct = [0, 0.25, 0.5, 0.75, 1];
    expect(tickLines.map((l) => Number(l.getAttribute('x1')))).toEqual(tickPct.map((p) => p * 700));
    expect(tickLines.map((l) => Number(l.getAttribute('x2')))).toEqual(tickPct.map((p) => p * 700));
    expect(tickLines.every((l) => l.getAttribute('y1') === '130' && l.getAttribute('y2') === '134')).toBe(true);

    const tickTexts = Array.from(svg.querySelectorAll(':scope > g > text')).slice(2);
    expect(tickTexts.map((t) => Number(t.getAttribute('x')))).toEqual(tickPct.map((p) => p * 700));
    expect(tickTexts.every((t) => t.getAttribute('y') === '144')).toBe(true);
    expect(tickTexts.map((t) => t.getAttribute('text-anchor'))).toEqual([
      'start',
      'middle',
      'middle',
      'middle',
      'end',
    ]);
    expect(tickTexts.map((t) => t.textContent)).toEqual([
      '00:00',
      '01:00',
      '02:00',
      '03:00',
      '04:00',
    ]);

    // Rerender with changed samples / dimensions / duration / threshold (useMemo deps)
    rerender(
      <BrightnessTimeline
        samples={[10, 200, 200, 10]}
        duration={400}
        matches={matches}
        selectedIndex={1}
        viewboxWidth={500}
        viewboxHeight={200}
        threshold={50}
      />,
    );
    expect(svg.querySelector(':scope > path')!.getAttribute('d')).not.toBe(lineD);
    expect(svg.querySelectorAll(':scope > rect')).toHaveLength(2);
    expect(svg.querySelector('text')!.textContent).toBe('threshold=50');
    expect(svg.getAttribute('viewBox')).toBe('0 0 500 248');

    // Empty samples omit brightnessLine and brightnessFill
    rerender(
      <BrightnessTimeline
        samples={[]}
        duration={400}
        matches={matches}
        selectedIndex={null}
      />,
    );
    expect(svg.querySelectorAll(':scope > path')).toHaveLength(0);
  });
});
