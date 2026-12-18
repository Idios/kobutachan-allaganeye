import type { ReactNode } from 'react';

import pathStyles from '../styles/path-display.module.css';
import layout from '../styles/screen-layout.module.css';
import { splitPath } from '../utils/path';
import { DisabledTooltip } from './DisabledTooltip';

/**
 * #1145 -- shared header skeleton for the 6 non-drop screens.
 *
 * Renders the back button (with an optional disabled reason surfaced through
 * DisabledTooltip, per docs/ui-interaction-spec.md §1.2), the split input
 * path (#676), the screen caption / title and the purpose line. Per-screen
 * extras go into `children` (inside the header info column) or `trailing`
 * (after the column, inside the header row).
 */
export interface ScreenHeaderProps {
  /** Back button label, e.g. `"◀ 一覧へ"`. */
  backLabel: string;
  onBack: () => void;
  /** Disables the back button and shows `backDisabledReason` as its tooltip. */
  backDisabled?: boolean;
  backDisabledReason?: string;
  /** Full path of the input video; when set, the split path is rendered. */
  videoPath?: string | null;
  /** `data-testid` of the path block (e.g. `"preview-path"`). */
  pathTestId?: string;
  caption?: ReactNode;
  title?: ReactNode;
  purpose?: ReactNode;
  purposeTestId?: string;
  /** Rendered inside the header info column, below caption / title / purpose. */
  children?: ReactNode;
  /** Rendered after the header info column, inside the header row. */
  trailing?: ReactNode;
}

export function ScreenHeader({
  backLabel,
  onBack,
  backDisabled = false,
  backDisabledReason,
  videoPath,
  pathTestId,
  caption,
  title,
  purpose,
  purposeTestId,
  children,
  trailing,
}: ScreenHeaderProps) {
  const path = videoPath ? splitPath(videoPath) : null;
  return (
    <div className={layout.header}>
      <DisabledTooltip disabled={backDisabled} reason={backDisabledReason ?? ''}>
        {(p) => (
          <button
            type="button"
            className={layout.backButton}
            onClick={onBack}
            disabled={backDisabled}
            {...p}
          >
            {backLabel}
          </button>
        )}
      </DisabledTooltip>
      <div className={layout.headerInfo}>
        {path && videoPath && (
          <div
            className={pathStyles.pathDisplay}
            title={videoPath}
            data-testid={pathTestId}
          >
            <div className={layout.headerFileName}>
              {path.fileName || '(video)'}
            </div>
            {path.parentDir && (
              <div className={pathStyles.pathSecondary}>{path.parentDir}</div>
            )}
          </div>
        )}
        {caption != null && <div className={layout.caption}>{caption}</div>}
        {title != null && <div className={layout.title}>{title}</div>}
        {purpose != null && (
          <div className={layout.purpose} data-testid={purposeTestId}>
            {purpose}
          </div>
        )}
        {children}
      </div>
      {trailing}
    </div>
  );
}
