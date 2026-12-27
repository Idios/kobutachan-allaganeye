import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { AllaganSigil } from './AllaganSigil';
import styles from './AllaganSigil.module.css';

describe('AllaganSigil', () => {
  it('renders three SVG layers with default size and rotating classes', () => {
    const { container } = render(<AllaganSigil />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.style.width).toBe('120px');
    expect(root.style.height).toBe('120px');
    const svgs = container.querySelectorAll('svg');
    expect(svgs).toHaveLength(3);
    expect(svgs[0].getAttribute('class')).toBe(`${styles.layer} ${styles.rotateCw24s}`);
    expect(svgs[1].getAttribute('class')).toBe(`${styles.layer} ${styles.rotateCcw16s}`);
    expect(svgs[2].getAttribute('class')).toBe(`${styles.layer} ${styles.rotateCw10s}`);

    const svg0Paths = svgs[0].querySelectorAll('path');
    const svg1Paths = svgs[1].querySelectorAll('path');
    expect(svg0Paths).toHaveLength(36);
    expect(svg1Paths).toHaveLength(6);
    expect(svgs[2].querySelectorAll('path')).toHaveLength(0);

    expect(svg0Paths[0].getAttribute('d')).toBe(
      'M115 60 A55 55 0 0 1 114.0790199160175 70.02295390206811',
    );
    expect(svg0Paths[1].getAttribute('d')).toBe(
      'M113.12592044589876 74.23504748063864 A55 55 0 0 1 109.64219063924233 83.67811032445623',
    );
    expect(svg0Paths[25].getAttribute('d')).toBe(
      'M98.97114317029974 82.5 A45 45 0 0 1 88.31941759724269 94.97156826556369',
    );
    expect(svg1Paths[1].getAttribute('d')).toBe(
      'M77.5 90.31088913245534 A35 35 0 0 1 52.723090821378435 94.2351660256832',
    );
  });

  it('respects the size prop', () => {
    const { container } = render(<AllaganSigil size={60} />);
    const svgs = container.querySelectorAll('svg');
    svgs.forEach((svg) => {
      expect(svg.getAttribute('width')).toBe('60');
      expect(svg.getAttribute('height')).toBe('60');
    });
  });

  it('exposes img role with label for a11y', () => {
    const { getByLabelText } = render(<AllaganSigil />);
    expect(getByLabelText('Allagan observation sigil')).toBeInTheDocument();
  });

  it('removes rotation classes when rotating=false', () => {
    const { container } = render(<AllaganSigil rotating={false} />);
    const svgs = container.querySelectorAll('svg');
    svgs.forEach((svg) => {
      expect(svg.getAttribute('class')).toBe(styles.layer);
    });
  });
});
