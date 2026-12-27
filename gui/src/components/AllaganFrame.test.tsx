import { render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { AllaganFrame } from './AllaganFrame';
import styles from './AllaganFrame.module.css';

describe('AllaganFrame', () => {
  it('renders children', () => {
    const { getByText } = render(
      <AllaganFrame>
        <span>inner content</span>
      </AllaganFrame>,
    );
    expect(getByText('inner content')).toBeInTheDocument();
  });

  it('renders 4 corner SVG ornaments by default', () => {
    const { container } = render(
      <AllaganFrame>
        <div />
      </AllaganFrame>,
    );
    expect(container.querySelectorAll('svg').length).toBe(4);
  });

  it('omits corners when corners=false', () => {
    const { container } = render(
      <AllaganFrame corners={false}>
        <div />
      </AllaganFrame>,
    );
    expect(container.querySelectorAll('svg').length).toBe(0);
  });

  it('applies custom style to the wrapper', () => {
    const { container } = render(
      <AllaganFrame style={{ padding: 8 }}>
        <div />
      </AllaganFrame>,
    );
    const wrapper = container.firstElementChild as HTMLElement;
    expect(wrapper.style.padding).toBe('8px');
    expect(wrapper.className).toBe(styles.frame);
  });

  it('merges custom className and positions/rotates all 4 corners', () => {
    const { container } = render(
      <AllaganFrame className="extra">
        <div />
      </AllaganFrame>,
    );
    const wrapper = container.firstElementChild as HTMLElement;
    expect(wrapper.className).toBe(`${styles.frame} extra`);
    const svgs = Array.from(container.querySelectorAll('svg')) as SVGElement[];
    expect(svgs).toHaveLength(4);
    expect(svgs[0].style.position).toBe('absolute');
    expect(svgs[0].style.top).toBe('0px');
    expect(svgs[0].style.left).toBe('0px');
    expect(svgs[0].style.transform).toBe('');

    expect(svgs[1].style.position).toBe('absolute');
    expect(svgs[1].style.top).toBe('0px');
    expect(svgs[1].style.right).toBe('0px');
    expect(svgs[1].style.transform).toBe('rotate(90deg)');

    expect(svgs[2].style.position).toBe('absolute');
    expect(svgs[2].style.bottom).toBe('0px');
    expect(svgs[2].style.left).toBe('0px');
    expect(svgs[2].style.transform).toBe('rotate(-90deg)');

    expect(svgs[3].style.position).toBe('absolute');
    expect(svgs[3].style.bottom).toBe('0px');
    expect(svgs[3].style.right).toBe('0px');
    expect(svgs[3].style.transform).toBe('rotate(180deg)');
  });
});
