/**
 * #1137 -- 設定項目の help 本文のうち、複数画面で同じ文言を使うもの
 * (docs/ui-interaction-spec.md §1.7)。
 *
 * 画面間で同じ意味の入力には同じ文言を使う。数値 (既定値 / レンジ) は
 * 各画面のコード定数から組み立て、doc に複製しない。
 */

/** 領域 X / Y / W / H の説明 (MinimapScreen と IndicatorsScreen で共有)。 */
export const REGION_XYWH_HELP = [
  '元動画のピクセル座標で、左上が原点 (0, 0) です。W は幅、H は高さを表します。',
  'プレビューには縦横比を保って余白付きで表示しているため、画面上の位置ではなく余白を除いた元動画の座標を指定してください。',
].join(' ');

/** IndicatorsScreen の領域フォーム用 (共通文言 + 戦意値ゲージの補足)。 */
export const INDICATORS_REGION_HELP = `${REGION_XYWH_HELP} 戦意値ゲージのバー本体を囲む X / Y / W / H (px) を入力してください。`;

/** 出力先の説明 (ExportScreen と MinimapScreen で共有)。 */
export const OUTPUT_DIR_HELP = [
  '書き出したファイルを保存するフォルダです。',
  '既定は元動画があるフォルダで、書き出しを実行すると次回のミニマップ切り抜きでも同じフォルダを引き継ぎます。',
  '絶対パスで入力してください。フォルダが無ければ書き出しの開始時に作成します。',
].join(' ');

/** 命名規則の説明 (ExportScreen と MinimapScreen で共有)。 */
export const NAME_PATTERN_HELP = [
  '書き出すファイル名の規則です。',
  '{idx} は連番、{idx:03} は 0 埋め 3 桁、{start} は開始時刻、{type} は KO / ASSIST の種類、{date} は日付に置き換わります。',
  '知らないトークンはそのまま文字として残ります。',
  '同じファイル名に解決される規則や、出力先の外へ出る規則は書き出しを始める前にエラーになります。',
].join(' ');

/** 形式 (codec) の説明 (ExportScreen と ClipsScreen で共有)。 */
export const CODEC_HELP = [
  '無劣化 (copy) は映像を再エンコードしないため速く画質も落ちませんが、キーフレーム単位で切るため指定した秒数より前後することがあります。',
  '再エンコード (h264) は指定した秒数で正確に切れますが、処理は遅くなります。',
].join(' ');
