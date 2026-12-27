import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { AllaganCorner } from './AllaganCorner';

describe('AllaganCorner', () => {
  it('renders an SVG with default 20x20 size and default gold color', () => {
    const { container } = render(<AllaganCorner />);
    const svg = container.querySelector('svg');
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute('width')).toBe('20');
    expect(svg?.getAttribute('height')).toBe('20');
    expect(container.querySelector('path')?.getAttribute('stroke')).toBe('var(--ae-gold)');
    expect(container.querySelector('circle')?.getAttribute('fill')).toBe('var(--ae-gold)');
  });

  it('applies custom size', () => {
    const { container } = render(<AllaganCorner size={40} />);
    const svg = container.querySelector('svg');
    expect(svg?.getAttribute('width')).toBe('40');
    expect(svg?.getAttribute('height')).toBe('40');
  });

  it('applies custom color to stroke and circle', () => {
    const { container } = render(<AllaganCorner color="#ff0000" />);
    expect(container.querySelector('path')?.getAttribute('stroke')).toBe('#ff0000');
    expect(container.querySelector('circle')?.getAttribute('fill')).toBe('#ff0000');
  });

  it('is hidden from a11y tree by default', () => {
    const { container } = render(<AllaganCorner />);
    const svg = container.querySelector('svg');
    expect(svg?.getAttribute('aria-hidden')).toBe('true');
    expect(svg?.getAttribute('role')).toBeNull();
  });

  it('exposes aria-label when provided', () => {
    const { getByLabelText } = render(<AllaganCorner aria-label="corner decoration" />);
    const svg = getByLabelText('corner decoration');
    expect(svg).toBeInTheDocument();
    expect(svg.getAttribute('role')).toBe('img');
    expect(svg.getAttribute('aria-hidden')).toBeNull();
  });
});
