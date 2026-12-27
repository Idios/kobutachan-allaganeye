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
import styles from './DetectionParamsPanel.module.css';

beforeEach(() => {
  useAppStateStore.getState().reset();
});

describe('DetectionParamsPanel (#613)', () => {
  it('starts collapsed: body is not rendered', () => {
    render(<DetectionParamsPanel />);
    const toggle = screen.getByTestId('detection-params-toggle');
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle.firstElementChild?.textContent).toBe('▶');
    expect(screen.queryByLabelText('変更あり')).toBeNull();
    expect(screen.queryByTestId('detection-params-body')).toBeNull();
  });

  it('expands when the header toggle is clicked', async () => {
    render(<DetectionParamsPanel />);
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    const toggle = screen.getByTestId('detection-params-toggle');
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(toggle.firstElementChild?.textContent).toBe('▼');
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
    const user = userEvent.setup();
    await user.click(screen.getByTestId('detection-params-toggle'));
    expect(screen.queryByLabelText('変更あり')).toBeNull();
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
    const hint = input.nextElementSibling as HTMLElement;
    expect(hint.textContent).toBe('(自動)');

    await user.clear(input);
    await user.type(input, '8');
    expect(useAppStateStore.getState().detectionParams.workers).toBe(8);
    expect(hint.textContent).toBe('');

    fireEvent.change(input, { target: { value: '' } });
    expect(useAppStateStore.getState().detectionParams.workers).toBe(0);
    expect(hint.textContent).toBe('(自動)');

    fireEvent.change(input, { target: { value: '4' } });
    expect(useAppStateStore.getState().detectionParams.workers).toBe(4);
    fireEvent.change(input, { target: { value: '-1' } });
    expect(useAppStateStore.getState().detectionParams.workers).toBe(0);
    expect(hint.textContent).toBe('(自動)');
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

    const activeCls = `${styles.triStateButton} ${styles.triStateButtonActive}`;
    const autoBtn = screen.getByTestId('detection-params-gpu-auto');
    const onBtn = screen.getByTestId('detection-params-gpu-on');
    const offBtn = screen.getByTestId('detection-params-gpu-off');
    expect(autoBtn).toHaveAttribute('aria-checked', String(expected === null));
    expect(autoBtn.className).toBe(expected === null ? activeCls : styles.triStateButton);
    expect(onBtn).toHaveAttribute('aria-checked', String(expected === true));
    expect(onBtn.className).toBe(expected === true ? activeCls : styles.triStateButton);
    expect(offBtn).toHaveAttribute('aria-checked', String(expected === false));
    expect(offBtn.className).toBe(expected === false ? activeCls : styles.triStateButton);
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
      screen.getByTestId('detection-params-blackout-help-popover').textContent,
    ).toBe(
      '暗転と判定する明るさの上限です。フレームの平均輝度がこの値以下の区間を暗転とみなし、その前後を試合の切れ目として扱います。 値を上げるほど暗い画面を暗転とみなしやすくなり、切れ目を取りこぼしにくくなる一方、ダウン→リスポーン時のような試合中の短い暗転を切れ目と誤認しやすくなります。 スライダーは実用域の 0-50 を表示しています（CLI は 0-255、既定 15）。',
    );
    await user.hover(screen.getByTestId('detection-params-workers-help-trigger'));
    expect(
      screen.getByTestId('detection-params-workers-help-popover').textContent,
    ).toBe(
      '同時に動かす ffmpeg デコード処理の本数です。 0 は自動（CPU コア数に応じて CLI が決定）を意味します。 値を増やすと速くなりますが CPU とディスク I/O を占有するため、他の作業と同時に使うときや PC が重いときは下げてください。',
    );
    await user.hover(screen.getByTestId('detection-params-gpu-help-trigger'));
    expect(
      screen.getByTestId('detection-params-gpu-help-popover').textContent,
    ).toBe(
      '自動は動画のコーデックから GPU デコードが使えるかを判定して選びます（H.264 / HEVC / AV1 / VP9 は対応 GPU で GPU、それ以外は CPU）。 ON は GPU を強制し、GPU を初期化できなかった場合は CPU に自動で切り替わります。OFF は CPU を固定します。 GPU 検知で結果がおかしいとき、ドライバが不調なとき、GPU を他の作業に空けたいときは OFF にしてください。 複数 GPU の使い分け（ベンダー指定）は GUI からは指定できません（CLI の --gpu-vendor）。',
    );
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
    const activeCls = `${styles.triStateButton} ${styles.triStateButtonActive}`;
    expect(group).toHaveAttribute('role', 'radiogroup');
    expect(group.className).toBe(`${styles.triStateRow} ${styles.pathRow}`);
    expect(within(group).getAllByRole('radio')).toHaveLength(3);
    expect(screen.getByTestId('detection-params-path-standard')).toHaveAttribute(
      'aria-checked',
      'true',
    );
    expect(screen.getByTestId('detection-params-path-standard').className).toBe(activeCls);
    expect(screen.getByTestId('detection-params-path-masked')).toHaveAttribute(
      'aria-checked',
      'false',
    );
    expect(screen.getByTestId('detection-params-path-masked').className).toBe(styles.triStateButton);
    expect(screen.getByTestId('detection-params-path-vtuber')).toHaveAttribute(
      'aria-checked',
      'false',
    );
    expect(screen.getByTestId('detection-params-path-vtuber').className).toBe(styles.triStateButton);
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
    const activeCls = `${styles.triStateButton} ${styles.triStateButtonActive}`;
    await user.click(screen.getByTestId('detection-params-path-vtuber'));
    const group = screen.getByTestId('detection-params-path');
    const checked = within(group)
      .getAllByRole('radio')
      .filter((el) => el.getAttribute('aria-checked') === 'true');
    expect(checked).toHaveLength(1);
    expect(checked[0]).toBe(screen.getByTestId('detection-params-path-vtuber'));
    expect(screen.getByTestId('detection-params-path-vtuber').className).toBe(activeCls);
    expect(screen.getByTestId('detection-params-path-standard').className).toBe(styles.triStateButton);
    expect(screen.getByTestId('detection-params-path-masked').className).toBe(styles.triStateButton);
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
    expect(
      screen.getByTestId('detection-params-path-help-popover').textContent,
    ).toBe(
      '録画の種類に合わせて検知のしかたを選びます。 標準は通常の暗転検知です。暗転が 1 件も見つからなかった録画では、マスク向けの fallback が自動で発動します。 マスク録画は、チャット欄を画像でマスクした録画向けです。マスクのない領域を自動検出して検知します（CLI の --masked を強制）。 配信レイアウトは、ゲーム画面が画面全体でない配信録画向けです。暗転ではなくスコアバーの有無と画面の動きから試合区間を抽出します（CLI の --vtuber）。 マスク録画と配信レイアウトは同時に選べません。',
    );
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
    const activeCls = `${styles.triStateButton} ${styles.triStateButtonActive}`;
    const onBtn = screen.getByTestId('detection-params-indicators-on');
    const offBtn = screen.getByTestId('detection-params-indicators-off');
    expect(onBtn).toHaveAttribute('aria-checked', 'true');
    expect(onBtn.className).toBe(activeCls);
    expect(offBtn).toHaveAttribute('aria-checked', 'false');
    expect(offBtn.className).toBe(styles.triStateButton);
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(true);

    const helpTrigger = screen.getByTestId('detection-params-indicators-help-trigger');
    expect(helpTrigger).toHaveAccessibleName('KO / ASSIST 検出の説明');
    await user.hover(helpTrigger);
    expect(
      screen.getByTestId('detection-params-indicators-help-popover').textContent,
    ).toBe(
      '動画から KO / ASSIST の発生時刻を検出し、分割結果と同じ metadata.json に記録します。 ON にすると、分割直後にクリップ切り抜きへ進めます（OFF の場合は後から「KO / ASSIST」画面で検出を実行できます）。 検出は 0.1 秒刻みの走査なので、2.8 時間の録画で約 4.5 分追加されます（944 秒の録画では約 25 秒）。 検出に失敗しても分割結果は失われません（metadata.json の warnings に記録されます）。',
    );

    await user.click(offBtn);
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(false);
    expect(offBtn).toHaveAttribute('aria-checked', 'true');
    expect(offBtn.className).toBe(activeCls);
    expect(onBtn).toHaveAttribute('aria-checked', 'false');
    expect(onBtn.className).toBe(styles.triStateButton);

    await user.click(onBtn);
    expect(useAppStateStore.getState().detectionParams.indicators).toBe(true);
    expect(onBtn).toHaveAttribute('aria-checked', 'true');
    expect(onBtn.className).toBe(activeCls);
    expect(offBtn).toHaveAttribute('aria-checked', 'false');
    expect(offBtn.className).toBe(styles.triStateButton);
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
