import { describe, expect, it } from 'vitest';

import {
  CODEC_HELP,
  INDICATORS_REGION_HELP,
  NAME_PATTERN_HELP,
  OUTPUT_DIR_HELP,
  REGION_XYWH_HELP,
} from './helpText';

/**
 * #1137 -- 画面間で共有する help 文言の pin (docs/ui-interaction-spec.md §1.7)。
 * 文の区切りや各文の欠落を mutation が作れないよう、全文を literal で固定する。
 */
describe('shared help text constants (#1137)', () => {
  const REGION_TEXT =
    '元動画のピクセル座標で、左上が原点 (0, 0) です。W は幅、H は高さを表します。 ' +
    'プレビューには縦横比を保って余白付きで表示しているため、画面上の位置ではなく余白を除いた元動画の座標を指定してください。';

  it('pins REGION_XYWH_HELP', () => {
    expect(REGION_XYWH_HELP).toBe(REGION_TEXT);
  });

  it('appends the gauge hint to the shared region text for IndicatorsScreen', () => {
    expect(INDICATORS_REGION_HELP).toBe(
      `${REGION_TEXT} 戦意値ゲージのバー本体を囲む X / Y / W / H (px) を入力してください。`,
    );
  });

  it('pins OUTPUT_DIR_HELP', () => {
    expect(OUTPUT_DIR_HELP).toBe(
      '書き出したファイルを保存するフォルダです。 ' +
        '既定は元動画があるフォルダで、書き出しを実行すると次回のミニマップ切り抜きでも同じフォルダを引き継ぎます。 ' +
        '絶対パスで入力してください。フォルダが無ければ書き出しの開始時に作成します。',
    );
  });

  it('pins NAME_PATTERN_HELP', () => {
    expect(NAME_PATTERN_HELP).toBe(
      '書き出すファイル名の規則です。 ' +
        '{idx} は連番、{idx:03} は 0 埋め 3 桁、{start} は開始時刻、{type} は KO / ASSIST の種類、{date} は日付に置き換わります。 ' +
        '知らないトークンはそのまま文字として残ります。 ' +
        '同じファイル名に解決される規則や、出力先の外へ出る規則は書き出しを始める前にエラーになります。',
    );
  });

  it('pins CODEC_HELP', () => {
    expect(CODEC_HELP).toBe(
      '無劣化 (copy) は映像を再エンコードしないため速く画質も落ちませんが、キーフレーム単位で切るため指定した秒数より前後することがあります。 ' +
        '再エンコード (h264) は指定した秒数で正確に切れますが、処理は遅くなります。',
    );
  });
});
