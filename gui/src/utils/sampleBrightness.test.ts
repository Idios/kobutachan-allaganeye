import { describe, expect, it } from 'vitest';

import { buildSampleBrightness, sampleBrightness } from './sampleBrightness';

describe('sampleBrightness', () => {
  it('generates a deterministic 512-sample brightness curve spanning in-match, gap, and boundary dips', () => {
    const first = buildSampleBrightness();
    const second = buildSampleBrightness();

    expect(first).toHaveLength(512);
    expect(second).toEqual(first);
    expect(second).not.toBe(first);

    expect(Math.min(...first)).toBe(6.65625);
    expect(Math.max(...first)).toBeCloseTo(114.2327068117428, 10);
    expect(first.reduce((acc, v) => acc + v, 0)).toBeCloseTo(40907.87809861636, 8);

    // Representative points: start boundary dip, mid-match, end boundary dip, gap, match 2 start dip, final sample
    expect(first[0]).toBe(35.5712890625);
    expect(first[1]).toBeCloseTo(78.85847040209, 10);
    expect(first[45]).toBe(27.1484375);
    expect(first[47]).toBe(13.78125);
    expect(first[57]).toBe(22.578125);
    expect(first[511]).toBe(24.21875);
  });

  it('memoizes the brightness array across calls', () => {
    const a = sampleBrightness();
    const b = sampleBrightness();

    expect(a).toBe(b);
    expect(a).toEqual(buildSampleBrightness());
  });
});
