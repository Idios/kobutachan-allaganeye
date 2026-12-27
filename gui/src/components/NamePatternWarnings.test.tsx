import { render } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { NamePatternWarnings } from './NamePatternWarnings';

describe('NamePatternWarnings', () => {
  it('renders distinct issue warnings with unique keys (no React duplicate key error)', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      const { getByTestId, getByText, container, rerender } = render(
        <NamePatternWarnings
          issues={[
            { kind: 'escape', sampleName: '../a.mp4', message: 'escape msg' },
            { kind: 'collision', sampleName: 'b.mp4', message: 'collision msg' },
          ]}
        />,
      );
      expect(getByTestId('name-pattern-warning')).toBeInTheDocument();
      const escapeEl = getByText('escape msg');
      const collisionEl = getByText('collision msg');
      expect(escapeEl.getAttribute('data-issue-kind')).toBe('escape');
      expect(collisionEl.getAttribute('data-issue-kind')).toBe('collision');
      expect(errorSpy).not.toHaveBeenCalled();

      rerender(<NamePatternWarnings issues={[]} />);
      expect(container.firstChild).toBeNull();
    } finally {
      errorSpy.mockRestore();
    }
  });
});
