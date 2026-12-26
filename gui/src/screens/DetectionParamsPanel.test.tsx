import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { axe } from 'jest-axe';
import { beforeEach, describe, expect, it } from 'vitest';

import {
  DEFAULT_DETECTION_PARAMS,
  useAppStateStore,
} from '../state/appStateStore';
import {
  DetectionParamsPanel,
  REFINED_MIN_BLACKOUT_CAP,
} from './DetectionParamsPanel';

beforeEach(() => {
  useAppStateStore.getState().reset();
});

describe('DetectionParamsPanel (#613)', () => {
  it('starts collapsed: body is not rendered', () => {
    render(<DetectionParamsPanel />);
    const toggle = screen.getByTestId('detection-params-toggle');
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByTestId('detection-params-body')).toBeNull();
  });

  it('expands when the header toggle is clicked', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    expect(screen.getByTestId('detection-params-toggle')).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    expect(screen.getByTestId('detection-params-body')).toBeInTheDocument();
  });

  it('collapses again on a second click', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    const toggle = screen.getByTestId('detection-params-toggle');
    await user.click(toggle);
    await user.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByTestId('detection-params-body')).toBeNull();
  });

  it('shows a "(変更あり)" hint while collapsed when params differ from defaults', async () => {
    useAppStateStore.getState().setDetectionParams({ gpu: false });
    render(<DetectionParamsPanel />);
    expect(screen.getByLabelText('変更あり')).toBeInTheDocument();
  });

  it('blackout slider mutates the store and reflects in the value display', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    const slider = screen.getByTestId(
      'detection-params-blackout',
    ) as HTMLInputElement;
    // jsdom does not interpret arrow keys on type=range as value changes,
    // so drive the change handler directly via fireEvent (the canonical
    // pattern for range inputs in @testing-library/react).
    fireEvent.change(slider, { target: { value: '22' } });
    expect(useAppStateStore.getState().detectionParams.blackoutThreshold).toBe(
      22,
    );
    expect(screen.getByText('22')).toBeInTheDocument();
  });

  it('workers numeric input mutates the store', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    const input = screen.getByTestId(
      'detection-params-workers',
    ) as HTMLInputElement;
    await user.clear(input);
    await user.type(input, '8');
    expect(useAppStateStore.getState().detectionParams.workers).toBe(8);
  });

  it.each([
    {
      testid: 'detection-params-gpu-on',
      expected: true as boolean | null,
    },
    {
      testid: 'detection-params-gpu-off',
      expected: false as boolean | null,
    },
    {
      testid: 'detection-params-gpu-auto',
      expected: null as boolean | null,
    },
  ])('GPU tri-state $testid sets gpu=$expected', async ({ testid, expected }) => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    // First flip away from auto so the auto button click is observable.
    if (expected === null) {
      useAppStateStore.getState().setDetectionParams({ gpu: true });
    }
    await user.click(screen.getByTestId(testid));
    expect(useAppStateStore.getState().detectionParams.gpu).toBe(expected);
  });

  it('reset button is disabled while params equal defaults', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    expect(screen.getByTestId('detection-params-reset')).toBeDisabled();
  });

  it('reset button restores defaults when clicked', async () => {
    useAppStateStore.getState().setDetectionParams({
      blackoutThreshold: 30,
      workers: 8,
      gpu: false,
    });
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    const reset = screen.getByTestId('detection-params-reset');
    expect(reset).not.toBeDisabled();
    await user.click(reset);
    expect(useAppStateStore.getState().detectionParams).toEqual(
      DEFAULT_DETECTION_PARAMS,
    );
  });
});

// #1135: 3 項目の意味・効果の help (docs/ui-interaction-spec.md §1.7)。
describe('DetectionParamsPanel field help (#1135)', () => {
  async function openPanel() {
    const user = userEvent.setup();
    render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    return user;
  }

  it('renders a help trigger for each of the three settings', async () => {
    await openPanel();
    expect(
      screen.getByTestId('detection-params-blackout-help-trigger'),
    ).toHaveAccessibleName('検知しきい値の説明');
    expect(
      screen.getByTestId('detection-params-workers-help-trigger'),
    ).toHaveAccessibleName('ワーカー数の説明');
    expect(
      screen.getByTestId('detection-params-gpu-help-trigger'),
    ).toHaveAccessibleName('GPU の説明');
  });

  it('reveals the threshold explanation on hover', async () => {
    const user = await openPanel();
    await user.hover(screen.getByTestId('detection-params-blackout-help-trigger'));
    expect(
      screen.getByTestId('detection-params-blackout-help-popover'),
    ).toHaveTextContent('平均輝度');
  });

  it('reveals every explanation through the keyboard alone', async () => {
    const user = await openPanel();
    // 詳細設定 toggle → blackout help → slider → min blackout help →
    // min blackout input → min match help → min match input → workers help →
    // workers input → gpu help
    await user.tab();
    expect(
      screen.getByTestId('detection-params-blackout-help-popover'),
    ).toHaveTextContent('平均輝度');
    for (let i = 0; i < 6; i += 1) {
      await user.tab();
    }
    expect(
      screen.getByTestId('detection-params-workers-help-popover'),
    ).toHaveTextContent('CPU コア数');
    await user.tab();
    await user.tab();
    expect(
      screen.getByTestId('detection-params-gpu-help-popover'),
    ).toHaveTextContent('コーデック');
  });

  it('has no axe violations with the panel expanded', async () => {
    const user = userEvent.setup();
    const { container } = render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    expect(await axe(container)).toHaveNoViolations();
  });
});

// #1136: 検知経路 (`--masked` / `--vtuber`) の radio 3 択。
// 相互排他を型で表すため store は 3 値 1 本 (`detectionPath`)。
describe('DetectionParamsPanel detection path (#1136)', () => {
  async function openPanel() {
    const user = userEvent.setup();
    render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    return user;
  }

  it('renders a radiogroup with the three paths and standard checked by default', async () => {
    await openPanel();
    const group = screen.getByTestId('detection-params-path');
    expect(group).toHaveAttribute('role', 'radiogroup');
    expect(within(group).getAllByRole('radio')).toHaveLength(3);
    expect(screen.getByTestId('detection-params-path-standard')).toHaveAttribute(
      'aria-checked',
      'true',
    );
    expect(screen.getByTestId('detection-params-path-masked')).toHaveAttribute(
      'aria-checked',
      'false',
    );
    expect(screen.getByTestId('detection-params-path-vtuber')).toHaveAttribute(
      'aria-checked',
      'false',
    );
  });

  it.each([
    { testid: 'detection-params-path-masked', expected: 'masked' as const },
    { testid: 'detection-params-path-vtuber', expected: 'vtuber' as const },
    { testid: 'detection-params-path-standard', expected: 'standard' as const },
  ])('$testid sets detectionPath=$expected', async ({ testid, expected }) => {
    const user = await openPanel();
    // 最初に別の値を入れておき、standard を押したときに戻ることが観測できるようにする。
    useAppStateStore.getState().setDetectionParams({ detectionPath: 'masked' });
    await user.click(screen.getByTestId(testid));
    expect(useAppStateStore.getState().detectionParams.detectionPath).toBe(
      expected,
    );
  });

  it('keeps exactly one path checked after selecting another', async () => {
    const user = await openPanel();
    await user.click(screen.getByTestId('detection-params-path-vtuber'));
    const group = screen.getByTestId('detection-params-path');
    const checked = within(group)
      .getAllByRole('radio')
      .filter((el) => el.getAttribute('aria-checked') === 'true');
    expect(checked).toHaveLength(1);
    expect(checked[0]).toBe(screen.getByTestId('detection-params-path-vtuber'));
  });

  it('does not touch the other detection fields when switching path', async () => {
    const user = await openPanel();
    useAppStateStore.getState().setDetectionParams({
      blackoutThreshold: 22,
      workers: 8,
      gpu: true,
    });
    await user.click(screen.getByTestId('detection-params-path-masked'));
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.blackoutThreshold).toBe(22);
    expect(dp.workers).toBe(8);
    expect(dp.gpu).toBe(true);
  });

  it('shows the "(変更あり)" hint while collapsed when only the path differs', () => {
    useAppStateStore.getState().setDetectionParams({ detectionPath: 'vtuber' });
    render(<DetectionParamsPanel />);
    expect(screen.getByLabelText('変更あり')).toBeInTheDocument();
  });

  it('exposes a help trigger labelled 検知経路の説明 that explains the three choices', async () => {
    const user = await openPanel();
    const trigger = screen.getByTestId('detection-params-path-help-trigger');
    expect(trigger).toHaveAccessibleName('検知経路の説明');
    await user.hover(trigger);
    const popover = screen.getByTestId('detection-params-path-help-popover');
    expect(popover).toHaveTextContent('マスクのない領域');
    expect(popover).toHaveTextContent('スコアバー');
    expect(popover).toHaveTextContent('同時に選べません');
  });

  it('reveals the path explanation through the keyboard alone', async () => {
    const user = await openPanel();
    // toggle → blackout help → slider → min blackout help → min blackout input
    // → min match help → min match input → workers help → numeric → gpu help
    // → gpu auto → gpu on → gpu off → path help
    for (let i = 0; i < 13; i += 1) {
      await user.tab();
    }
    expect(
      screen.getByTestId('detection-params-path-help-popover'),
    ).toHaveTextContent('配信レイアウト');
  });

  it('has no axe violations with the path radio group', async () => {
    const user = userEvent.setup();
    const { container } = render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    await user.click(screen.getByTestId('detection-params-path-vtuber'));
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe('DetectionParamsPanel indicators (#1141)', () => {
  async function openPanel() {
    const user = userEvent.setup();
    render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    return user;
  }

  it('defaults to ON and writes the flag through the store', async () => {
    const user = await openPanel();
    expect(
      screen.getByTestId('detection-params-indicators-on'),
    ).toHaveAttribute('aria-checked', 'true');
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(true);

    await user.click(screen.getByTestId('detection-params-indicators-off'));
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(false);
    expect(
      screen.getByTestId('detection-params-indicators-off'),
    ).toHaveAttribute('aria-checked', 'true');
  });

  it('leaves the other detection fields untouched', async () => {
    const user = await openPanel();
    useAppStateStore.getState().setDetectionParams({
      blackoutThreshold: 22,
      workers: 8,
      gpu: true,
      detectionPath: 'masked',
    });
    await user.click(screen.getByTestId('detection-params-indicators-off'));
    const dp = useAppStateStore.getState().detectionParams;
    expect(dp.blackoutThreshold).toBe(22);
    expect(dp.workers).toBe(8);
    expect(dp.gpu).toBe(true);
    expect(dp.detectionPath).toBe('masked');
    expect(dp.indicators).toBe(false);
  });

  it('counts as a modification for the reset button', async () => {
    const user = await openPanel();
    const reset = screen.getByTestId('detection-params-reset');
    expect(reset).toBeDisabled();
    await user.click(screen.getByTestId('detection-params-indicators-off'));
    expect(reset).toBeEnabled();
    await user.click(reset);
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(true);
  });

  it('has no axe violations with the indicators toggle on', async () => {
    const user = userEvent.setup();
    const { container } = render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    await user.click(screen.getByTestId('detection-params-indicators-off'));
    expect(await axe(container)).toHaveNoViolations();
  });
});

describe('DetectionParamsPanel duration controls (#1255 / #1256)', () => {
  async function openPanel() {
    const user = userEvent.setup();
    render(<DetectionParamsPanel />);
    await user.click(screen.getByTestId('detection-params-toggle'));
    return user;
  }

  it('renders both duration inputs with CLI defaults and bounds', async () => {
    await openPanel();
    const minBlackout = screen.getByTestId(
      'detection-params-min-blackout',
    ) as HTMLInputElement;
    const minMatch = screen.getByTestId(
      'detection-params-min-match',
    ) as HTMLInputElement;
    expect(minBlackout.value).toBe('3');
    expect(minBlackout).toHaveAttribute('min', '0');
    expect(minBlackout).toHaveAttribute('step', '0.5');
    expect(minMatch.value).toBe('300');
    expect(minMatch).toHaveAttribute('min', '1');
    expect(minMatch).toHaveAttribute('step', '1');
  });

  it('exposes a help trigger for each duration control', async () => {
    const user = await openPanel();
    const minBlackoutTrigger = screen.getByTestId(
      'detection-params-min-blackout-help-trigger',
    );
    expect(minBlackoutTrigger).toHaveAccessibleName('最小暗転時間の説明');
    await user.hover(minBlackoutTrigger);
    expect(
      screen.getByTestId('detection-params-min-blackout-help-popover'),
    ).toHaveTextContent('1.5 秒が上限');
    const minMatchTrigger = screen.getByTestId(
      'detection-params-min-match-help-trigger',
    );
    expect(minMatchTrigger).toHaveAccessibleName('最小試合時間の説明');
    await user.hover(minMatchTrigger);
    expect(
      screen.getByTestId('detection-params-min-match-help-popover'),
    ).toHaveTextContent('途中参加');
  });

  it('pins the exact help text for both duration controls', async () => {
    const user = await openPanel();
    await user.hover(
      screen.getByTestId('detection-params-min-blackout-help-trigger'),
    );
    expect(
      screen.getByTestId('detection-params-min-blackout-help-popover').textContent,
    ).toBe(
      '暗転を試合の切れ目とみなす最短秒数です（既定 3 秒。ただし精密計測後の判定では 1.5 秒が上限）。 1.5 秒より大きい値を指定しても判定は変わりません。 1.5 秒未満を指定すると、より短い暗転も試合の切れ目として扱われます。 設定できるのは 0 以上で、0.5 秒刻みを目安に指定します。',
    );
    await user.hover(
      screen.getByTestId('detection-params-min-match-help-trigger'),
    );
    expect(
      screen.getByTestId('detection-params-min-match-help-popover').textContent,
    ).toBe(
      'この秒数より短い試合区間は出力しません（既定 300 秒）。 途中参加や途中退出で短かった試合のファイルが出力されないときに、値を下げてください。 設定できるのは 1 秒以上です（1 秒未満は指定できません。CLI は 0 より大きい値が必要です）。',
    );
  });

  it('keeps REFINED_MIN_BLACKOUT_CAP in sync with detector_alg.rs', () => {
    const detectorAlgPath = join(
      resolve(process.cwd(), '..'),
      'crates',
      'allaganeye-core',
      'src',
      'video',
      'detector_alg.rs',
    );
    const source = readFileSync(detectorAlgPath, 'utf8');
    const match = /^pub const REFINED_MIN_BLACKOUT: f64 = ([0-9.]+);$/m.exec(
      source,
    );
    expect(match).not.toBeNull();
    expect(Number(match?.[1])).toBe(REFINED_MIN_BLACKOUT_CAP);
  });

  it('exposes the default values in the reset button accessible name', async () => {
    await openPanel();
    expect(
      screen.getByTestId('detection-params-reset'),
    ).toHaveAccessibleName(
      'reset to defaults (blackout 15, min blackout 3, min match 300, workers auto, gpu auto)',
    );
  });

  it('accepts min blackout duration at the lower bound 0', async () => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-blackout');
    await user.clear(input);
    await user.type(input, '0');
    expect(
      useAppStateStore.getState().detectionParams.minBlackoutDuration,
    ).toBe(0);
    expect(input).toHaveValue(0);
  });

  it.each([0.5, 10.0])('min blackout input %s updates the store', async (value) => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-blackout');
    await user.clear(input);
    await user.type(input, String(value));
    expect(
      useAppStateStore.getState().detectionParams.minBlackoutDuration,
    ).toBe(value);
  });

  it.each([60.0, 1.0])('min match input %s updates the store', async (value) => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-match');
    await user.clear(input);
    await user.type(input, String(value));
    expect(useAppStateStore.getState().detectionParams.minMatchDuration).toBe(
      value,
    );
  });

  it('restores the display when an emptied min blackout input loses focus', async () => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-blackout');
    await user.clear(input);
    await user.tab();
    expect(input).toHaveValue(3);
    expect(
      useAppStateStore.getState().detectionParams.minBlackoutDuration,
    ).toBe(3);
  });

  it('restores the display when an emptied min match input loses focus', async () => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-match');
    await user.clear(input);
    await user.tab();
    expect(input).toHaveValue(300);
    expect(useAppStateStore.getState().detectionParams.minMatchDuration).toBe(
      300,
    );
  });

  it('keeps the typed text at the lower bound 0 on blur for min blackout', async () => {
    await openPanel();
    const input = screen.getByTestId(
      'detection-params-min-blackout',
    ) as HTMLInputElement;
    fireEvent.change(input, { target: { value: '0.0' } });
    fireEvent.blur(input);
    expect(input.value).toBe('0.0');
  });

  it('keeps the typed text at the lower bound 1 on blur for min match', async () => {
    await openPanel();
    const input = screen.getByTestId(
      'detection-params-min-match',
    ) as HTMLInputElement;
    fireEvent.change(input, { target: { value: '1.0' } });
    fireEvent.blur(input);
    expect(input.value).toBe('1.0');
  });

  it('rejects negative min blackout duration and restores the display on blur', async () => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-blackout');
    await user.clear(input);
    await user.type(input, '-1');
    expect(
      useAppStateStore.getState().detectionParams.minBlackoutDuration,
    ).toBe(3);
    await user.tab();
    expect(input).toHaveValue(3);
  });

  it('rejects min match duration 0 (CLI requires > 0) and restores the display on blur', async () => {
    const user = await openPanel();
    const input = screen.getByTestId('detection-params-min-match');
    await user.clear(input);
    await user.type(input, '0');
    expect(useAppStateStore.getState().detectionParams.minMatchDuration).toBe(
      300,
    );
    await user.tab();
    expect(input).toHaveValue(300);
  });

  it('reset restores both duration inputs', async () => {
    const user = await openPanel();
    await user.clear(screen.getByTestId('detection-params-min-blackout'));
    await user.type(screen.getByTestId('detection-params-min-blackout'), '5');
    await user.clear(screen.getByTestId('detection-params-min-match'));
    await user.type(screen.getByTestId('detection-params-min-match'), '60');
    await user.click(screen.getByTestId('detection-params-reset'));
    expect(screen.getByTestId('detection-params-min-blackout')).toHaveValue(3);
    expect(screen.getByTestId('detection-params-min-match')).toHaveValue(300);
  });
});
