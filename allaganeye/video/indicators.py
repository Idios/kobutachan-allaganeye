"""KO / ASSIST インジケータ検出 (#1106 作業項目 2-3)。

実測の正: `docs/superpowers/specs/2026-11-12-l4-ko-assist-indicator-appearance.md`

設計の要点:

- **絶対座標を使わない**。位置とサイズはプレイヤーの HUD 設定と画面解像度で変わるため、
  常時表示の戦意値ゲージの**バー左キャップ**をアンカーにして動画ごとに解決する
- **アンカーは複数フレームの合意で決める**。1 フレームの照合は曖昧で、背景の偶発一致が
  0.6 前後まで出る (実測)。HUD 要素は位置もスケールも動かないのに対し背景の一致は
  フレームごとに散るので、合意 (同一位置 + 同一スケール) を取ると真のアンカーだけが残る
- **テキストは 3 分岐**。`K.O.!!` -> ko / `ASSISTED!` -> assist / それ以外 -> 無視。
  `BOOSTED!` (ドローン撃破による戦意値上昇) は「それ以外」の実例で、既定で無視される
- **照合はグリフ画素だけの masked NCC**。背景を含む通常の template matching は背景相関に
  支配され、KO / ASSIST / BOOSTED を分離できない (実測: BOOSTED が ASSIST に 0.62 まで
  乗る)。グリフ (テンプレートの明るい画素 + その縁取り) だけの重み付き NCC にすると
  正例 0.65 以上 / 負例 0.48 以下まで分離する
- **スケールはバンド内で探索する**。アンカー由来のスケールはテキストの実スケールと
  最大 15% ずれる (実測: バー比 0.82 に対しテキスト比 0.87) ため、-10% から +20% を
  0.05 刻みで振って最良を採る
- **コントラスト線形変換に不変**。NCC はゲインに依存しないので、フェードイン / アウト中の
  テキストも同じスコアで拾える。一方それゆえ「暗い背景が形だけ似ている」場合も高く出るので、
  グリフ位置が実際に明るいことを要求するゲートを併用する
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from functools import lru_cache
import math
from typing import Any

import numpy as np

from allaganeye.exceptions import InputFileError
from allaganeye.video.refs import load_templates

# ---------------------------------------------------------------------------
# 参照レイアウト (1080p / 4K 表示を FHD 録画) の実測値。
#
# すべて「参照フレームの画素座標」であり、実装の定数ではない。
# 実行時はアンカー位置 + スケール s で写像する。
# ---------------------------------------------------------------------------

# アンカーテンプレート (バー左キャップ) の左上 = (_ANCHOR_X, _ANCHOR_Y)、サイズは npz 側。
_ANCHOR_X = 618.0
_ANCHOR_Y = 614.0

# ゲージバー本体 (実測: x 626-779 / y 618-631、幅 153 px)。
_REF_BAR = (626.0, 618.0, 779.0, 631.0)

# テキスト帯の相対幾何 (note 4-5)。バー幅 w 基準。
_BAND_LEFT_RATIO = 0.5
_BAND_RIGHT_RATIO = 0.15
_BAND_TOP_RATIO = 0.05
_BAND_BOTTOM_RATIO = 0.30

# アンカー探索のスケール。参照解像度 1080p に対し、1080p の別 HUD 設定 (実測 0.80) から
# ネイティブ 4K (2.0) までを覆う。
_DEFAULT_SCALES: tuple[float, ...] = tuple(round(0.50 + 0.05 * i, 2) for i in range(31))

# バンド内のテキストスケール探索。
_DEFAULT_SCALE_FACTORS: tuple[float, ...] = (0.90, 0.95, 1.00, 1.05, 1.10, 1.15, 1.20)
"""診断用の全段 (アンカー由来の `scale` を中心に +-20%)。

`match_text` の既定はこちら。走査の既定は :data:`_SCAN_SCALE_FACTORS`。
"""

_SCAN_SCALE_FACTORS: tuple[float, ...] = (0.95, 1.00, 1.05)
"""走査 (分類) で使うスケール倍率 (#1147)。**ここが SSoT**。

GT 3 本 (1080p の 2 本 + scale 0.8 の他 HUD) を実測したところ、実際に
`_MIN_SCORE` を通過した倍率は **1.00 と 1.05 だけ**で、+-10% 以上は一度も
勝たなかった。アンカー由来の `scale` は +-5% 以内に収まる前提でよい。

7 段 (1 フレーム 14 回の NCC) から 3 段 (6 回) に減らすと、`obs-20260116_1.mp4`
(944 秒) の走査が 57.5 秒 -> 28.0 秒になる。イベント列は 3 本とも全件一致。
"""

# 判定する種類。順序は判定の同点崩しには使わない (スコア / 閾値の比で決める)。
_TEXT_KINDS: tuple[str, ...] = ("ko", "assist")

# 判定閾値。実測分布の間隙に置いてある (生値は docstring の表を参照)。
#   ko     : 正例 0.65-1.00 / 負例 <= 0.48
#   assist : 正例 0.78-1.00 / 負例 <= 0.47 (BOOSTED は 0.47 で棄却)
_MIN_SCORE = {"ko": 0.55, "assist": 0.68}

# グリフ画素の明度ゲート。NCC はゲイン不変なので、暗い背景が形だけ似た場合を弾く。
_BRIGHT_CORE = 150
_MIN_BRIGHT_FRACTION = 0.45

# 「この位置は採用しない」を表す NCC マップ上の番兵値。NCC の下限 (-1) より下にする。
_GATED_OUT = -2.0

# アンカー照合のハイパス (局所平均を引いて背景輝度の支配を弱める)。
_HIGH_PASS_KERNEL = 11

# アンカー候補の山登り: 1 フレームあたりの候補数と、候補間の最小間隔 (px)。
_PEAKS_PER_FRAME = 10
_PEAK_NMS_PX = 16

# テキストバンドの最小寸法。これ未満は「レイアウトとフレームの不整合」として扱う
# (正しいレイアウトのバンドは 200x43 程度)。
_MIN_BAND_PX = 16

# 合意判定の許容幅。
_CONSENSUS_DX = 10.0
_CONSENSUS_DY = 6.0
_CONSENSUS_DS = 0.08
_MIN_SUPPORT = 2

# 合意の受理下限 (平均スコア)。真のアンカーは 0.78-0.95、静止しているだけの別 UI は
# 0.63 だったので 0.70 を境にする。ここを外すと、アンカーが写っていない動画で
# 静止オーバーレイをアンカーと誤認し、「解決できたように見えて実は全滅」する。
_MIN_CONFIDENCE = 0.70


def _import_cv2() -> Any:
    """cv2 を遅延 import する (未インストール環境で module import を壊さない)。"""
    try:
        import cv2  # type: ignore[import-untyped]
    except ImportError as exc:  # pragma: no cover - 環境依存
        raise ImportError(
            "KO / ASSIST 検出には opencv が必要です。`pip install opencv-python-headless` "
            "を実行してください。"
        ) from exc
    return cv2


@dataclass(frozen=True)
class Rect:
    """px 座標の矩形 (連続値。切り出し時に round する)。"""

    x0: float
    y0: float
    x1: float
    y1: float

    @property
    def width(self) -> float:
        return self.x1 - self.x0

    @property
    def height(self) -> float:
        return self.y1 - self.y0


@dataclass(frozen=True)
class IndicatorLayout:
    """動画ごとに解決したジオメトリ (アンカー位置 + スケール)。"""

    scale: float
    x: float
    y: float
    support: int = 1
    confidence: float = 0.0
    source: str = "anchor"  # "anchor" | "user"

    def text_band(self) -> Rect:
        """インジケータテキストの探索帯域 (バー幅 w 基準の相対幾何)。"""
        bar_x0 = self.x + (_REF_BAR[0] - _ANCHOR_X) * self.scale
        bar_x1 = self.x + (_REF_BAR[2] - _ANCHOR_X) * self.scale
        bar_y1 = self.y + (_REF_BAR[3] - _ANCHOR_Y) * self.scale
        w = bar_x1 - bar_x0
        return Rect(
            bar_x0 - _BAND_LEFT_RATIO * w,
            bar_y1 - _BAND_TOP_RATIO * w,
            bar_x1 + _BAND_RIGHT_RATIO * w,
            bar_y1 + _BAND_BOTTOM_RATIO * w,
        )


# ユーザー指定 region の許容範囲。GUI のドラッグ選択は数 px ずれるので、
# アスペクト比は緩めに見る（ゲージ全体を囲んだ等の gross な誤りだけを弾く）。
_REGION_MIN_WIDTH_PX = 20.0
_REGION_MIN_HEIGHT_PX = 2.0
_REGION_ASPECT_TOLERANCE = 4.0


def layout_from_bar_region(
    x: float, y: float, width: float, height: float
) -> IndicatorLayout:
    """ユーザー指定の「ゲージバー本体の矩形」から layout を逆算する。

    アンカー探索は常時表示のバーを手掛かりにするが、HUD が想定外だと失敗する。
    そのときユーザーがバーを囲んだ矩形を渡せば、**バー幅から scale、左上から
    アンカー位置が一意に決まる**（`_REF_BAR` と `_ANCHOR_*` の相対関係を使う）。

    テキストは間欠表示なので、指定対象は**常時見えるバー**にする（テキスト帯を
    直接指定させる設計にすると、KO/ASSIST が出る瞬間を待つ必要がある）。

    妥当でない値は `ValueError`。呼び出し側（CLI）が exit code に変換する。
    """
    values = (x, y, width, height)
    if any(not math.isfinite(value) for value in values):
        raise ValueError(f"region must be finite numbers, got {values}")
    if x < 0 or y < 0:
        raise ValueError(f"region origin must be >= 0, got x={x}, y={y}")
    if width < _REGION_MIN_WIDTH_PX or height < _REGION_MIN_HEIGHT_PX:
        raise ValueError(
            f"region is too small ({width}x{height}); expected at least "
            f"{_REGION_MIN_WIDTH_PX:.0f}x{_REGION_MIN_HEIGHT_PX:.0f} px"
        )
    reference_width = _REF_BAR[2] - _REF_BAR[0]
    reference_height = _REF_BAR[3] - _REF_BAR[1]
    scale = width / reference_width
    expected_height = reference_height * scale
    if not (
        expected_height / _REGION_ASPECT_TOLERANCE
        <= height
        <= expected_height * _REGION_ASPECT_TOLERANCE
    ):
        raise ValueError(
            f"region aspect ratio looks wrong ({width}x{height}); enclose the gauge "
            f"bar only (reference {reference_width:.0f}x{reference_height:.0f} px)"
        )
    anchor_x = x - (_REF_BAR[0] - _ANCHOR_X) * scale
    anchor_y = y - (_REF_BAR[1] - _ANCHOR_Y) * scale
    if anchor_x < 0 or anchor_y < 0:
        # 逆算したアンカーがフレーム外だと metadata に負の正規化座標を書いてしまい、
        # 次の実行で layout_from_payload が exit 2 で拒否する（キャッシュ汚染）。
        # 実際にはバーの外枠がアンカーテンプレートより上/左にはあり得ない。
        raise ValueError(
            "region origin is too close to the frame edge "
            f"({x}, {y}); the gauge bar cannot be that near the top-left corner"
        )
    return IndicatorLayout(
        scale=scale,
        x=anchor_x,
        y=anchor_y,
        source="user",
    )


@dataclass(frozen=True)
class IndicatorHit:
    """1 フレームで検出したインジケータ。"""

    kind: str  # "ko" | "assist"
    score: float
    band: Rect


@dataclass(frozen=True)
class IndicatorEvent:
    """連続する検出をまとめた 1 表示区間。"""

    kind: str
    start: float
    end: float
    score: float
    samples: int


@dataclass(frozen=True)
class TextMatch:
    """1 テンプレートの最良一致。"""

    kind: str
    score: float
    scale_factor: float
    bright_fraction: float


@dataclass
class _OpenEvent:
    """グルーピング中の可変状態。"""

    kind: str
    start: float
    end: float
    score: float
    samples: int


# ---------------------------------------------------------------------------
# 画像演算
# ---------------------------------------------------------------------------


def _high_pass(gray: np.ndarray, kernel: int = _HIGH_PASS_KERNEL) -> np.ndarray:
    """局所平均を引く (背景の明暗に照合が引っ張られるのを弱める)。"""
    cv2 = _import_cv2()
    blurred = cv2.blur(gray.astype(np.float32), (kernel, kernel))
    return cv2.addWeighted(gray.astype(np.float32), 1.0, blurred, -1.0, 128.0)


def _resize(img: np.ndarray, width: int, height: int) -> np.ndarray:
    cv2 = _import_cv2()
    return cv2.resize(
        img, (max(8, width), max(8, height)), interpolation=cv2.INTER_AREA
    )


@lru_cache(maxsize=1)
def _glyph_mask_shapes() -> tuple[tuple[int, int], ...]:
    templates = load_templates()
    return tuple(templates[key].shape for key in ("ko", "assist"))


def _glyph_core(tpl: np.ndarray) -> np.ndarray:
    """明るい画素 (グリフのコア)。壊れたテンプレートでは全域を使う。"""
    core = (tpl >= _BRIGHT_CORE).astype(np.uint8)
    if int(core.sum()) < 20:
        core = np.ones_like(core)
    return core


def _glyph_mask(tpl: np.ndarray) -> np.ndarray:
    """グリフ画素 + 3x3 膨張 (縁取りを含める)。NCC の重みに使う。"""
    cv2 = _import_cv2()
    return cv2.dilate(_glyph_core(tpl), np.ones((3, 3), np.uint8))


def _ncc_map_from(
    p: np.ndarray, p2: np.ndarray, tpl: np.ndarray, mask: np.ndarray
) -> np.ndarray:
    """マスク画素だけの正規化相互相関マップ (各位置の左上が添字)。

    `p` / `p2` は倍率ごとに 1 回だけ作ってテンプレート間で共有する (#1149)。

    OpenCV の masked matching は TM_CCORR / TM_SQDIFF 専用で平均を引かないため、
    「マスク内平均を引いた NCC」を filter2D + TM_CCORR で直接組む。
    マップを返すのは、明度ゲートを**位置の選択前**に掛けるため (最大値だけを返すと、
    暗い高スコア位置が本物の明るい位置を隱す)。

    高速化の検討済み案 (再提案を防ぐため):

    - **integral image**: グリフマスクが矩形でないため使えない (積分画像は箱型
      カーネル専用)。マスク付きの和は filter2D のまま。
    - **mask 付き ``TM_CCORR_NORMED``**: 窓全体の分散で正規化するので、
      「マスク内平均を引いた NCC」と意味が変わる。別の判定器になるので採用しない。
    """
    cv2 = _import_cv2()
    t = tpl.astype(np.float32)
    m = mask.astype(np.float32)
    m_sum = float(m.sum())
    height, width = t.shape[:2]
    res_h = p.shape[0] - height + 1
    res_w = p.shape[1] - width + 1
    if m_sum < 1.0 or res_h < 1 or res_w < 1:
        return np.full((0, 0), _GATED_OUT, np.float32)
    t_sum = float((m * t).sum())
    var_t = float((m * t * t).sum()) - t_sum * t_sum / m_sum
    if var_t <= 1e-6:
        return np.full((res_h, res_w), _GATED_OUT, np.float32)
    sum_p = cv2.filter2D(p, -1, m, anchor=(0, 0), borderType=cv2.BORDER_REFLECT)[
        :res_h, :res_w
    ]
    sum_p2 = cv2.filter2D(p2, -1, m, anchor=(0, 0), borderType=cv2.BORDER_REFLECT)[
        :res_h, :res_w
    ]
    corr = cv2.matchTemplate(p, m * t, cv2.TM_CCORR)
    var_p = sum_p2 - sum_p * sum_p / m_sum
    denom = np.sqrt(np.clip(var_p, 0.0, None) * var_t)
    return np.where(
        denom > 1e-6,
        (corr - sum_p * t_sum / m_sum) / np.maximum(denom, 1e-6),
        _GATED_OUT,
    ).astype(np.float32)


def _bright_map_from(bright: np.ndarray, core: np.ndarray) -> np.ndarray:
    """各位置での「グリフ画素が実際に明るい割合」マップ (0..1)。

    `bright` は `patch >= _BRIGHT_CORE` の bool 配列。倍率ごとに 1 回だけ
    作ってテンプレート間で共有する (#1149)。
    """
    cv2 = _import_cv2()
    height, width = core.shape[:2]
    res_h = bright.shape[0] - height + 1
    res_w = bright.shape[1] - width + 1
    total = float(core.sum())
    if total < 1.0 or res_h < 1 or res_w < 1:
        return np.zeros((0, 0), np.float32)
    sums = cv2.filter2D(
        bright.astype(np.float32),
        -1,
        core.astype(np.float32),
        anchor=(0, 0),
        borderType=cv2.BORDER_REFLECT,
    )[:res_h, :res_w]
    return (sums / total).astype(np.float32)


@lru_cache(maxsize=1)
def _prefilter_threshold() -> float:
    """同梱テンプレートでの明度プリフィルタしきい値 (画素数)。診断 / 記録用。

    実際の判定は :func:`match_text` が **照合に使うテンプレート** から毎回導出する
    (カスタムテンプレートでも同じ保証を保つため、codex review 2026-11-18 P2)。
    """
    templates = load_templates()
    return _prefilter_threshold_for(templates)


def _prefilter_threshold_for(templates: dict[str, np.ndarray]) -> float:
    """与えられたテンプレート集合でのしきい値。**ここが SSoT**。

    テンプレートごとの `bright_fraction >= _MIN_BRIGHT_FRACTION` は「位置を切り出した
    窓の中でグリフ core 画素のうち何割が明るいか」を見ている。窓はバンドの部分集合
    なので、**バンド全体の明るい画素がこのしきい値未満ならどの位置でも合格しない**。
    判定を変えないことが数学的に保証されるのはこの 1 行のおかげ (#1149)。
    """
    smallest = min(int(_glyph_core(templates[kind]).sum()) for kind in _TEXT_KINDS)
    return _MIN_BRIGHT_FRACTION * smallest


# ---------------------------------------------------------------------------
# 分類 (ko / assist / それ以外)
# ---------------------------------------------------------------------------


def match_text(
    patch: np.ndarray,
    templates: dict[str, np.ndarray] | None = None,
    *,
    scale: float = 1.0,
    scale_factors: Sequence[float] = _DEFAULT_SCALE_FACTORS,
    prefilter: bool = True,
) -> dict[str, TextMatch]:
    """バンドパッチを全テンプレートで照合し、種類ごとの最良一致を返す。

    `patch` はバンドを切り出した生画像。`scale` はアンカー由来のスケールで、
    パッチを参照サイズへ正規化するのに使う (テンプレートは参照サイズのまま)。

    位置とスケールの選択は**明度ゲートを通った候補の中**で行う。NCC はコントラスト
    不変なので、減光したコピーや暗い背景のほうが高スコアになりうる。ゲート通過後に
    選ぶと本物を取り逃すため、通過候補が一つも無い場合だけ全体最良に落とす
    (その場合は `bright_fraction` が基準未満になるので判定側で棄却される)。

    ``prefilter=False`` は**診断用**: 明度プリフィルタ (#1149) を切って、スキップ
    されたフレームでも NCC の実スコアを見たいときだけ使う (判定は変わらない)。
    """
    tpls = templates if templates is not None else load_templates()
    unset = {
        kind: TextMatch(
            kind=kind, score=_GATED_OUT, scale_factor=1.0, bright_fraction=0.0
        )
        for kind in _TEXT_KINDS
    }
    qualified: dict[str, TextMatch] = dict(unset)
    overall: dict[str, TextMatch] = dict(unset)
    # core / mask は倍率に依存しないので 1 回だけ作る (#1149)。
    cores = {kind: _glyph_core(tpls[kind]) for kind in _TEXT_KINDS}
    masks = {kind: _glyph_mask(tpls[kind]) for kind in _TEXT_KINDS}
    # しきい値は **実際に照合するテンプレート** から導出する (カスタムテンプレートでも
    # 「判定を変えない」保証を保つ)。
    skip_below = _prefilter_threshold_for(tpls) if prefilter else -1.0
    for factor in scale_factors:
        effective = scale * factor
        normalised = _resize(
            patch,
            round(patch.shape[1] / effective),
            round(patch.shape[0] / effective),
        )
        # 倍率ごとに 1 回で足りる変換はここで hoist する (#1149)。
        p = normalised.astype(np.float32)
        p2 = p * p
        bright = normalised >= _BRIGHT_CORE
        if float(bright.sum()) < skip_below:
            # どの位置でも bright_fraction が基準未満 = この倍率では合格しえない。
            continue
        for kind in _TEXT_KINDS:
            ncc = _ncc_map_from(p, p2, tpls[kind], masks[kind])
            if ncc.size == 0:
                continue
            bright_map = _bright_map_from(bright, cores[kind])
            gated = np.where(bright_map >= _MIN_BRIGHT_FRACTION, ncc, _GATED_OUT)
            overall[kind] = _better(overall[kind], ncc, factor, bright_map)
            qualified[kind] = _better(qualified[kind], gated, factor, bright_map)
    return {
        kind: (qualified[kind] if qualified[kind].score > _GATED_OUT else overall[kind])
        for kind in _TEXT_KINDS
    }


def _better(
    current: TextMatch,
    score_map: np.ndarray,
    scale_factor: float,
    bright_map: np.ndarray,
) -> TextMatch:
    """マップの最大値が現状より良ければ `TextMatch` を置き換える。"""
    index = np.unravel_index(int(np.argmax(score_map)), score_map.shape)
    score = float(score_map[index])
    if score <= current.score:
        return current
    return TextMatch(
        kind=current.kind,
        score=score,
        scale_factor=scale_factor,
        bright_fraction=float(bright_map[index]),
    )


def classify_text(
    patch: np.ndarray,
    templates: dict[str, np.ndarray] | None = None,
    *,
    scale: float = 1.0,
    scale_factors: Sequence[float] = _SCAN_SCALE_FACTORS,
) -> tuple[str, float]:
    """バンドパッチを `ko` / `assist` / `other` に分類する。

    `other` は「既知テンプレートに合格しない表示」で、`BOOSTED!` などが該当する。
    合格しなかった場合も第 2 要素には最良スコアを入れる (調査用)。

    ``scale_factors`` の既定は走査用の +-5% 3 段 (#1147)。アンカー由来の
    ``scale`` の誤差を吸収するにはこれで十分であることを GT で確認してある
    (経緯は :data:`_SCAN_SCALE_FACTORS`)。スケール許容幅そのものを検証したい
    ときは ``match_text`` / ここに ``_DEFAULT_SCALE_FACTORS`` を明示的に渡す。
    """
    matches = match_text(patch, templates, scale=scale, scale_factors=scale_factors)
    passed = [
        (match.score / _MIN_SCORE[match.kind], match)
        for match in matches.values()
        if match.score >= _MIN_SCORE[match.kind]
        and match.bright_fraction >= _MIN_BRIGHT_FRACTION
    ]
    if not passed:
        return "other", max(match.score for match in matches.values())
    passed.sort(key=lambda item: item[0], reverse=True)
    return passed[0][1].kind, passed[0][1].score


def band_crop_rect(
    layout: IndicatorLayout, *, frame_width: int, frame_height: int
) -> tuple[int, int, int, int]:
    """テキストバンドの整数矩形 ``(x, y, w, h)`` を返す (#1140)。

    ffmpeg の ``crop`` 座標と Python 側の切り出し窓を **同じ関数** から得る
    ための入口。ここがずれると「crop 済みフレーム」と「フルフレーム」で別の
    画素を見て、並列走査だけ結果が変わる。

    バンドがフレームに収まらない / 小さすぎる場合は ``ValueError``
    (黙って ``None`` を返すと検出 0 件と区別できない。 ``detect_indicator``)。
    """
    band = layout.text_band()
    if band.x0 < 0 or band.y0 < 0 or band.x1 > frame_width or band.y1 > frame_height:
        raise ValueError(
            "テキストバンドがフレームに収まっていません "
            f"(band={band}, frame={frame_width}x{frame_height})。"
            "レイアウトの解決結果とフレームの解像度が食い違っています。"
        )
    x0 = max(0, round(band.x0))
    y0 = max(0, round(band.y0))
    x1 = min(frame_width, round(band.x1))
    y1 = min(frame_height, round(band.y1))
    if (x1 - x0) < _MIN_BAND_PX or (y1 - y0) < _MIN_BAND_PX:
        raise ValueError(
            f"テキストバンドが小さすぎます (band={band}, "
            f"frame={frame_width}x{frame_height})。"
        )
    return x0, y0, x1 - x0, y1 - y0


def detect_indicator_patch(
    patch_gray: np.ndarray,
    layout: IndicatorLayout,
    templates: dict[str, np.ndarray] | None = None,
    *,
    scale_factors: Sequence[float] = _SCAN_SCALE_FACTORS,
) -> IndicatorHit | None:
    """**バンドだけを切り出した** フレームから検出する (#1140)。

    ffmpeg 側で ``crop`` したフレームをそのまま渡す経路で使う。切り出し範囲は
    :func:`band_crop_rect` と同一なので、フルフレーム経路 (:func:`detect_indicator`)
    と同じ画素を見る。``scale_factors`` は :func:`classify_text` に渡る。
    """
    kind, score = classify_text(
        patch_gray, templates, scale=layout.scale, scale_factors=scale_factors
    )
    if kind == "other":
        return None
    return IndicatorHit(kind=kind, score=score, band=layout.text_band())


def detect_indicator(
    frame_gray: np.ndarray,
    layout: IndicatorLayout,
    templates: dict[str, np.ndarray] | None = None,
) -> IndicatorHit | None:
    """1 フレームからインジケータを検出する。`other` は `None` を返す。

    バンドがフレームに収まらない場合は `ValueError`。ここで `None` を返すと、
    キャリブレーションの誤りが「インジケータが 1 回も出なかった」と区別できず、
    黙ってイベント 0 件になる。
    """
    height, width = frame_gray.shape[:2]
    x, y, w, h = band_crop_rect(layout, frame_width=width, frame_height=height)
    return detect_indicator_patch(frame_gray[y : y + h, x : x + w], layout, templates)


# ---------------------------------------------------------------------------
# キャリブレーション (複数フレームの合意)
# ---------------------------------------------------------------------------


def _peak_candidates(
    frame: np.ndarray,
    tpl: np.ndarray,
    scales: Sequence[float],
    *,
    peaks: int = _PEAKS_PER_FRAME,
    nms: int = _PEAK_NMS_PX,
) -> list[tuple[float, float, int, int]]:
    """多スケール照合の上位候補 (score, scale, x, y) を重複除去して返す。"""
    cv2 = _import_cv2()
    frame_h, frame_w = frame.shape[:2]
    found: list[tuple[float, float, int, int]] = []
    for scale in scales:
        width = max(6, round(tpl.shape[1] * scale))
        height = max(6, round(tpl.shape[0] * scale))
        if width >= frame_w or height >= frame_h:
            continue
        scaled = cv2.resize(tpl, (width, height), interpolation=cv2.INTER_AREA)
        result = cv2.matchTemplate(frame, scaled, cv2.TM_CCOEFF_NORMED)
        work = result.copy()
        for _ in range(peaks):
            _, score, _, loc = cv2.minMaxLoc(work)
            if score <= -1.0:
                break
            found.append((float(score), float(scale), int(loc[0]), int(loc[1])))
            work[
                max(0, loc[1] - nms) : loc[1] + nms,
                max(0, loc[0] - nms) : loc[0] + nms,
            ] = -2.0
    found.sort(key=lambda item: -item[0])
    kept: list[tuple[float, float, int, int]] = []
    for cand in found:
        if all(
            abs(cand[2] - other[2]) > nms
            or abs(cand[3] - other[3]) > nms
            or abs(cand[1] - other[1]) > 0.12
            for other in kept
        ):
            kept.append(cand)
        if len(kept) >= peaks:
            break
    return kept


def calibrate_layout(
    frames: Sequence[np.ndarray | None],
    templates: dict[str, np.ndarray] | None = None,
    *,
    scales: Sequence[float] = _DEFAULT_SCALES,
    min_support: int = _MIN_SUPPORT,
    min_confidence: float = _MIN_CONFIDENCE,
) -> IndicatorLayout | None:
    """複数フレームの合意からスケールとアンカー位置を解決する。

    1 フレームでも当たればよいのではなく、**同じ位置と同じスケールで複数フレームが
    一致すること**を要求する。合意の中では**平均スコアが最大のもの**を採る
    (配信オーバーレイのような「静止しているがアンカーではない」要素は、多くの
    フレームで一致するがスコアが低い。実測 0.63 対 真のアンカー 0.78-0.95)。
    さらに `min_confidence` 未満の合意は棄却する。

    戻り値が `None` のときは「アンカーを解決できなかった」であり、検出ゼロとは
    区別して呼び出し側が警告すること。
    """
    tpls = templates if templates is not None else load_templates()
    anchor = _high_pass(tpls["anchor"])

    buckets: dict[tuple[int, int, int], dict[int, tuple[float, float, int, int]]] = {}
    for index, frame in enumerate(frames):
        if frame is None:
            continue
        filtered = _high_pass(frame)
        for score, scale, x, y in _peak_candidates(filtered, anchor, scales):
            key = (
                round(x / _CONSENSUS_DX),
                round(y / _CONSENSUS_DY),
                round(scale / _CONSENSUS_DS),
            )
            per_frame = buckets.setdefault(key, {})
            current = per_frame.get(index)
            if current is None or score > current[0]:
                per_frame[index] = (score, scale, x, y)

    best: IndicatorLayout | None = None
    best_rank: tuple[float, int] | None = None
    for per_frame in buckets.values():
        support = len(per_frame)
        if support < min_support:
            continue
        values = list(per_frame.values())
        mean_score = float(np.mean([value[0] for value in values]))
        rank = (mean_score, support)
        if best_rank is not None and rank <= best_rank:
            continue
        best_rank = rank
        best = IndicatorLayout(
            scale=float(np.mean([value[1] for value in values])),
            x=float(np.median([value[2] for value in values])),
            y=float(np.median([value[3] for value in values])),
            support=support,
            confidence=mean_score,
        )
    if best is not None and best.confidence < min_confidence:
        return None
    return best


def resolve_layout(
    frames: Sequence[np.ndarray | None],
    templates: dict[str, np.ndarray] | None = None,
    *,
    scales: Sequence[float] = _DEFAULT_SCALES,
    min_support: int = _MIN_SUPPORT,
    min_confidence: float = _MIN_CONFIDENCE,
) -> IndicatorLayout | None:
    """同梱テンプレートでキャリブレーションする (アンカー解決の入口)。"""
    return calibrate_layout(
        frames,
        templates,
        scales=scales,
        min_support=min_support,
        min_confidence=min_confidence,
    )


# ---------------------------------------------------------------------------
# metadata への永続化 (#1106 作業項目 5)
# ---------------------------------------------------------------------------


def layout_to_payload(
    layout: IndicatorLayout, *, frame_width: int, frame_height: int
) -> dict[str, Any]:
    """`IndicatorLayout` を metadata.json に書ける形にする。

    アンカー位置は **正規化座標** (`capture_regions` と同じ規約) で保存する。
    `scale` は参照レイアウト (1080p) に対する倍率なので、正規化位置と組み合わせれば
    解像度が変わっても同じ UI 配置を指す。
    """
    if frame_width <= 0 or frame_height <= 0:
        raise ValueError(
            f"frame size must be positive, got {frame_width}x{frame_height}"
        )
    return {
        "anchor_x": layout.x / frame_width,
        "anchor_y": layout.y / frame_height,
        "scale": layout.scale,
        "support": layout.support,
        "confidence": layout.confidence,
        "source": layout.source,
    }


KIND_TO_SIGNAL_ID: dict[str, str] = {
    "ko": "ko_indicator",
    "assist": "assist_indicator",
}
"""内部種別 (`TextMatch.kind`) と L4 の `signal_id` の対応 (#127)。

設計の正: `docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md`。
"""


def event_to_payload(
    event: IndicatorEvent, *, match_index: int | None
) -> dict[str, Any]:
    """`IndicatorEvent` を metadata.json / `-o` に書ける形にする (#127)。

    形の正は `schemas/metadata.schema.json` の `$defs/HighlightEvent`。
    - `signal_id` は内部種別を L4 の語彙へ写す (`ko` -> `ko_indicator`)
    - `timestamp` / `end` は**元録画先頭からの絶対秒** (0.01 秒丸め)。
      試合相対は読み手が `matches[i].start_time` との差で導出する
    - `match_index` は試合区間を持つ呼び出し側が渡す (`null` = 試合外)
    """
    return {
        "signal_id": KIND_TO_SIGNAL_ID[event.kind],
        "timestamp": round(event.start, 2),
        "end": round(event.end, 2),
        "score": round(event.score, 3),
        "evidence": {"samples": event.samples},
        "match_index": match_index,
    }


def layout_from_payload(
    payload: Mapping[str, Any] | None, *, frame_width: int, frame_height: int
) -> IndicatorLayout:
    """metadata.json の `indicator_layout` を `IndicatorLayout` に戻す。

    不正な値は黙って補正せず :class:`InputFileError` にする。キャリブレーションを
    省略する判断材料なので、壊れた値を「それらしく」使うと検出が静かにずれる。
    """
    if not isinstance(payload, Mapping):
        raise InputFileError(
            "indicator_layout は JSON オブジェクトである必要があります "
            f"(実際: {type(payload).__name__})"
        )
    if frame_width <= 0 or frame_height <= 0:
        raise ValueError(
            f"frame size must be positive, got {frame_width}x{frame_height}"
        )
    anchor_x = _payload_number(payload, "anchor_x", minimum=0.0, maximum=1.0)
    anchor_y = _payload_number(payload, "anchor_y", minimum=0.0, maximum=1.0)
    scale = _payload_number(payload, "scale", minimum=0.0, exclusive_minimum=True)
    confidence = _payload_number(payload, "confidence", minimum=0.0, maximum=1.0)
    support = _payload_int(payload, "support", minimum=1)
    source = payload.get("source")
    if not isinstance(source, str) or not source:
        raise InputFileError("indicator_layout.source は空でない文字列が必要です")
    return IndicatorLayout(
        scale=scale,
        x=anchor_x * frame_width,
        y=anchor_y * frame_height,
        support=support,
        confidence=confidence,
        source=source,
    )


def _payload_number(
    payload: Mapping[str, Any],
    key: str,
    *,
    minimum: float,
    maximum: float | None = None,
    exclusive_minimum: bool = False,
) -> float:
    value = payload.get(key)
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise InputFileError(
            f"indicator_layout.{key} は数値が必要です (実際: {type(value).__name__})"
        )
    try:
        number = float(value)
    except OverflowError:
        # JSON の整数は桁数無制限。float に収まらない値はここで止める
        # (素通りすると `OverflowError` が `AllaganEyeError` の catch をすり抜ける)。
        raise InputFileError(
            f"indicator_layout.{key} が大きすぎて数値に変換できません "
            f"(桁数 {len(str(value))})"
        ) from None
    # NaN / infinity は範囲比較をすり抜ける (NaN は全ての比較が False、inf は上限なしなら pass)。
    # JSON の `NaN` / `Infinity` / `1e309` は Python の json が読めてしまうので、
    # 範囲チェックより先に有限性を見る。
    if not math.isfinite(number):
        raise InputFileError(
            f"indicator_layout.{key} に有限でない値が入っています: {number}"
        )
    too_small = number <= minimum if exclusive_minimum else number < minimum
    if too_small or (maximum is not None and number > maximum):
        bound = (
            f"({minimum}, {maximum}]"
            if exclusive_minimum
            else f"[{minimum}, {maximum}]"
        )
        raise InputFileError(
            f"indicator_layout.{key} が範囲外です: {number} (期待 {bound})"
        )
    return number


def _payload_int(payload: Mapping[str, Any], key: str, *, minimum: int) -> int:
    value = payload.get(key)
    if isinstance(value, bool) or not isinstance(value, int):
        raise InputFileError(
            f"indicator_layout.{key} は整数が必要です (実際: {type(value).__name__})"
        )
    if value < minimum:
        raise InputFileError(
            f"indicator_layout.{key} が範囲外です: {value} (期待 >= {minimum})"
        )
    return value


def validate_layout_for_frame(
    layout: IndicatorLayout, *, frame_width: int, frame_height: int
) -> None:
    """探索領域がフレーム内に収まり、十分な大きさか走査前に確かめる。

    `detect_indicator` は条件を満たさないと `ValueError` を投げる。走査ループの
    途中でそれが起きると CLI の exit code 体系に乗らない traceback になるので、
    フレームを 1 枚も読む前にここで落とす (metadata.json に残った古い / 手で書き換えた
    `indicator_layout` が典型)。
    """
    if frame_width <= 0 or frame_height <= 0:
        raise ValueError(
            f"frame size must be positive, got {frame_width}x{frame_height}"
        )
    band = layout.text_band()
    if band.x0 < 0 or band.y0 < 0 or band.x1 > frame_width or band.y1 > frame_height:
        raise InputFileError(
            "indicator_layout から導出した探索領域がフレームに収まっていません "
            f"(band=({band.x0:.1f}, {band.y0:.1f}, {band.x1:.1f}, {band.y1:.1f}), "
            f"frame={frame_width}x{frame_height})。"
            "--recalibrate で再解決するか、metadata.json の値を確認してください。"
        )
    # 最小寸法は `detect_indicator` と同じ「端点を別々に丸めてから引く」で見る。
    # 幅を丸めて比べると 1 px ずれ、走査の最初のフレームで ValueError になる
    # (例: 高さ 15.53 は round で 16 だが、端点差は 15)。
    width = round(band.x1) - round(band.x0)
    height = round(band.y1) - round(band.y0)
    if width < _MIN_BAND_PX or height < _MIN_BAND_PX:
        raise InputFileError(
            "indicator_layout から導出した探索領域が小さすぎます "
            f"(band=({band.x0:.1f}, {band.y0:.1f}, {band.x1:.1f}, {band.y1:.1f}) "
            f"= {width}x{height} px)。"
            "scale が小さすぎる可能性があります。"
        )


# ---------------------------------------------------------------------------
# 検出ループ
# ---------------------------------------------------------------------------


def group_detections(
    detections: Iterable[tuple[float, str | None, float]],
    *,
    max_gap: float = 0.25,
    min_samples: int = 2,
) -> list[IndicatorEvent]:
    """時刻順の検出列をイベントにまとめる。

    `detections` は `(時刻, 種類 or None, スコア)`。`min_samples` 未満の短い塊は
    単発ノイズとして捨てる。
    """
    events: list[IndicatorEvent] = []
    current: _OpenEvent | None = None

    def flush() -> None:
        nonlocal current
        if current is not None and current.samples >= min_samples:
            events.append(
                IndicatorEvent(
                    kind=current.kind,
                    start=current.start,
                    end=current.end,
                    score=current.score,
                    samples=current.samples,
                )
            )
        current = None

    for timestamp, kind, score in detections:
        if (
            current is not None
            and kind is not None
            and kind == current.kind
            and timestamp - current.end <= max_gap
        ):
            current.end = timestamp
            current.score = max(current.score, score)
            current.samples += 1
            continue
        flush()
        if kind is not None:
            current = _OpenEvent(
                kind=kind, start=timestamp, end=timestamp, score=score, samples=1
            )
    flush()
    return events


def scan_indicators(
    frames: Iterable[tuple[float, np.ndarray]],
    layout: IndicatorLayout,
    templates: dict[str, np.ndarray] | None = None,
    *,
    max_gap: float = 0.25,
    min_samples: int = 2,
) -> list[IndicatorEvent]:
    """`(時刻, フレーム)` の列を走査してインジケータの表示区間を返す。

    連続 KO の更新は 0.15-0.35 秒間隔で来るため、呼び出し側は 0.1 秒以下で
    フレームを供給すること (note 4-9)。
    """
    tpls = templates if templates is not None else load_templates()

    def generator() -> Iterable[tuple[float, str | None, float]]:
        for timestamp, frame in frames:
            hit = detect_indicator(frame, layout, tpls)
            yield timestamp, (hit.kind if hit else None), (hit.score if hit else 0.0)

    return group_detections(generator(), max_gap=max_gap, min_samples=min_samples)


__all__ = [
    "KIND_TO_SIGNAL_ID",
    "IndicatorEvent",
    "IndicatorHit",
    "IndicatorLayout",
    "Rect",
    "TextMatch",
    "band_crop_rect",
    "calibrate_layout",
    "classify_text",
    "detect_indicator",
    "detect_indicator_patch",
    "event_to_payload",
    "group_detections",
    "layout_from_bar_region",
    "layout_from_payload",
    "layout_to_payload",
    "match_text",
    "resolve_layout",
    "scan_indicators",
    "validate_layout_for_frame",
]
