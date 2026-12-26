import { z } from 'zod';

export const DetectionParamsSchema = z.object({
  sample_interval: z.number(),
  blackout_threshold: z.number(),
  min_match_duration: z.number(),
  min_blackout_duration: z.number(),
  /**
   * #865 -- retired audio promotion flag. Optional: v0.5.0+ writers omit it;
   * pre-0.5.0 metadata.json files may carry a boolean value (M7 compat).
   */
  no_audio: z.boolean().optional(),
  use_gpu: z.union([z.number(), z.boolean(), z.null()]),
  workers: z.number().nullable(),
  /**
   * #821 -- detection-path provenance. Optional because pre-#821
   * metadata.json doesn't include them; absent means false. `masked` is
   * the request flag; `masked_fallback_used` is the resolved path (the
   * fallback also auto-triggers on zero-blackout recordings).
   */
  vtuber: z.boolean().optional(),
  masked: z.boolean().optional(),
  masked_fallback_used: z.boolean().optional(),
});

export const MatchSchema = z
  .object({
    index: z.number().int().min(1),
    start_time: z.number().min(0),
    end_time: z.number().min(0),
    start_display: z.string(),
    end_display: z.string(),
    duration: z.number().min(0),
    duration_display: z.string(),
    type: z.enum(['fl_match', 'unknown']),
    output_file: z.string().optional(),
    post_match: z.boolean().optional(),
  })
  // #517: passthrough match-level edit fields (`name` / `type_override` /
  // `edited`) so metadata.draft.json round-trips them when reloaded.
  // metadata.json proper still strips these via normalizeForPersistence.
  .passthrough()
  .refine((m) => m.end_time >= m.start_time, {
    message: 'end_time must be >= start_time',
  });

export const GapSchema = z
  .object({
    start_time: z.number().min(0),
    end_time: z.number().min(0),
    start_display: z.string(),
    end_display: z.string(),
    duration: z.number().min(0),
    duration_display: z.string(),
  })
  .refine((g) => g.end_time >= g.start_time, {
    message: 'end_time must be >= start_time',
  });

/**
 * #515 — accepted schema versions.
 *
 * - Omitted field: treated as v1 for backward compat with pre-#515 files.
 * - `"1"`: current schema.
 * - Anything else: rejected with a clear message.
 */
export const SCHEMA_VERSION = '1' as const;

/**
 * #518 -- warning entry scaffolding. Writer currently emits an empty
 * `warnings` array; future detection / scorebar / audio codes will
 * populate it. Readers must not reject unknown codes (future-proof).
 */
export const WarningSchema = z.object({
  code: z.string().min(1),
  message_en: z.string().optional(),
  severity: z.enum(['info', 'warn', 'error']).optional(),
  context: z.record(z.string(), z.unknown()).optional(),
});

/**
 * #591 -- GPU vendor probe snapshot. Optional field on metadata.json
 * (pre-#591 files don't carry it). Frontend uses
 * `gpu_vendors_available` + `vendor_preference` to pick the H.264
 * encoder via `enumerate_h264_encoders`.
 */
export const SystemInfoSchema = z.object({
  gpu_vendors_available: z.array(z.string()),
  gpu_vendor_used: z.string().nullable(),
  vendor_preference: z.array(z.string()),
  /** #761 -- GPU model name strings from get_gpu_info_lines(). Optional for
   * backward compat with pre-#761 metadata.json files that don't carry this
   * field. Empty array on CPU-only hosts or when probing fails. */
  gpu: z.array(z.string()).optional(),
});

/**
 * #569 -- pre-rendered brightness timeline used by the complete screen.
 * Optional because pre-#569 files don't carry it and cache hits skip
 * Pass 1 sampling. CompleteScreen falls back to the in-memory sample
 * curve when the field is absent.
 *
 * - `interval_s`: seconds represented by each `values[i]` (so
 *   `values[i]` is the brightness at `i * interval_s` seconds).
 * - `values`: 0-255 floats, ordered chronologically, length capped to
 *   ~512 by the CLI writer (`build_brightness_samples`).
 */
export const BrightnessSamplesSchema = z.object({
  interval_s: z.number().positive(),
  values: z.array(z.number().min(0).max(255)),
});

/**
 * #810 — capture-region timeline resolved by detection. `coarse` is the
 * region Pass 1 actually measured brightness on (FULL_FRAME on standard
 * OBS runs; the scorebar band ROI on --vtuber runs; the mask-free game
 * rectangle when the masked fallback produced the result). `source` and
 * `fallback_reason` are free strings — readers must accept unknown
 * values (forward compat, same philosophy as warning codes).
 */
export const CaptureRegionSchema = z.object({
  x: z.number().min(0).max(1),
  y: z.number().min(0).max(1),
  w: z.number().min(0).max(1),
  h: z.number().min(0).max(1),
  confidence: z.number().min(0).max(1),
  source: z.string().min(1),
});

export const RegionSegmentSchema = z.object({
  time_range: z.tuple([z.number().min(0), z.number().min(0)]),
  region: CaptureRegionSchema,
});

export const CaptureRegionsSchema = z.object({
  coarse: CaptureRegionSchema,
  segments: z.array(RegionSegmentSchema),
  fallback_reason: z.string().nullable(),
});

/**
 * #481 -- per-match minimap crop region entry. `match_index` references
 * Match.index (1-based). `region` is the normalized crop rectangle recorded
 * when the user ran `allaganeye minimap --region`. Absent in pre-#481
 * metadata.json (field was never written); present only after `minimap
 * --region` write-back.
 */
export const MinimapRegionEntrySchema = z.object({
  match_index: z.number().int().min(1),
  region: CaptureRegionSchema,
});

/**
 * #1106 作業項目 5 -- KO / ASSIST インジケータの探索領域 (`allaganeye indicators`
 * が解決し, metadata.json に write-back する). 座標は capture_regions と同じ
 * 正規化 [0,1]. GUI はまだ consumer を持たず, load -> apply で round-trip する
 * だけなので passthrough せず厳密に定義する.
 */
export const IndicatorLayoutSchema = z.object({
  anchor_x: z.number().min(0).max(1),
  anchor_y: z.number().min(0).max(1),
  scale: z.number().positive(),
  support: z.number().int().min(1),
  confidence: z.number().min(0).max(1),
  source: z.string().min(1),
});

/**
 * #127 -- L4 highlight event (`schemas/metadata.schema.json` の
 * `$defs/HighlightEvent`). 設計の正は
 * `docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md`.
 *
 * **未知フィールドを落とさない** ため passthrough にする（互換ルール §4-1）。
 * `signal_id` は enum にしない（信号追加が schema の破壊的変更にならないよう、
 * 未知値は読み手が無視する）。`timestamp` / `end` は元録画先頭からの絶対秒。
 */
export const HighlightEventSchema = z
  .object({
    signal_id: z.string().min(1),
    timestamp: z.number().min(0),
    end: z.number().min(0),
    score: z.number().min(0).max(1),
    evidence: z.record(z.string(), z.unknown()),
    match_index: z.number().int().min(1).nullable(),
    /**
     * #1139 -- user-specified clip window (absolute seconds). Honoured by
     * `allaganeye clips` only when both are present and `clip_end > clip_start`.
     */
    clip_start: z.number().min(0).optional(),
    clip_end: z.number().min(0).optional(),
  })
  .passthrough();

/**
 * #135 -- L6 scored highlight streak (`schemas/metadata.schema.json` の
 * `$defs/Highlight`). `index` はスコア降順の 1 始まり順位で、`event_positions`
 * は `events[]` の 1 始まり位置。未知フィールドを落とさないため passthrough。
 */
export const HighlightSchema = z
  .object({
    index: z.number().int().min(1),
    match_index: z.number().int().min(1).nullable(),
    start: z.number().min(0),
    end: z.number().min(0),
    score: z.number().min(0).max(1),
    event_positions: z.array(z.number().int().min(1)).min(1),
    signal_ids: z.array(z.string().min(1)),
  })
  .passthrough();

/**
 * #465 review: default frame rate when ``source_fps`` is missing. Pre-#465
 * legacy metadata.json files don't include the field, so we keep a
 * conservative 60fps assumption (the most common OBS recording cadence).
 * GUI consumers should always read this constant rather than hardcoding 60
 * so a future change of default propagates cleanly.
 */
export const DEFAULT_FPS = 60;

export const MetadataSchema = z
  .object({
    schema_version: z.literal(SCHEMA_VERSION).optional(),
    source: z.string().min(1),
    source_duration: z.number().positive(),
    source_duration_display: z.string(),
    /**
     * #465 review: source recording frame rate (e.g. 60, 119.88, 240).
     * Optional for backward compat with legacy metadata.json that omitted
     * the field. Readers default to ``DEFAULT_FPS`` when absent.
     */
    source_fps: z.number().positive().optional(),
    detected_at: z.string().min(1),
    /**
     * #586 -- 検知パイプライン開始直前のタイムスタンプ。pre-#586 metadata.json
     * は持たないので optional。新規書き込みは ``detected_at`` と同値。
     */
    detection_started_at: z.string().min(1).optional(),
    /**
     * #586 -- metadata.json 書き込み直前のタイムスタンプ。GUI CompleteScreen
     * は ``detection_completed_at - detection_started_at`` で「所要」を計算する。
     * pre-#586 metadata.json には存在しないので optional (legacy では「-」表示)。
     */
    detection_completed_at: z.string().min(1).optional(),
    detection_params: DetectionParamsSchema,
    matches: z.array(MatchSchema),
    gaps: z.array(GapSchema),
    warnings: z.array(WarningSchema).optional(),
    /**
     * #591 -- GPU vendor probe snapshot. Optional because pre-#591
     * metadata.json doesn't include it. ExportScreen falls back to
     * libx264 when missing.
     */
    system_info: SystemInfoSchema.optional(),
    /**
     * #569 -- pre-rendered brightness timeline. Optional because
     * pre-#569 files and detect cache hits don't write it. The
     * complete screen falls back to a sample curve when missing.
     */
    brightness_samples: BrightnessSamplesSchema.optional(),
    /**
     * #810 -- capture-region timeline. Optional because pre-#810
     * metadata.json (and cache hits from pre-#810 vtuber/masked caches)
     * don't carry it. GUI has no consumer yet; the field round-trips
     * through load -> apply unchanged.
     */
    capture_regions: CaptureRegionsSchema.optional(),
    /**
     * #481 -- per-match minimap crop region array. Optional because
     * pre-#481 metadata.json (and any run without `minimap --region`)
     * won't carry it. Field absent = minimap crop never ran. GUI has no
     * consumer yet; the field round-trips through load -> apply unchanged.
     */
    minimap_regions: z.array(MinimapRegionEntrySchema).optional(),
    /**
     * #1106 作業項目 5 -- `allaganeye indicators` が解決した探索領域。
     * pre-#1106 metadata.json と, indicators 未実行の run は持たないので optional。
     * GUI はまだ consumer を持たない (round-trip のみ)。
     */
    indicator_layout: IndicatorLayoutSchema.optional(),
    /**
     * #1141 -- KO / ASSIST ステージの結果。値の意味は
     * `docs/metadata-spec.md` §`indicator_status` が正 (schema と同期)。
     * キー欠落 = このフィールドより前の writer が作った metadata で、
     * 「未実行」と「詳細設定 OFF のまま検出」を区別できない。
     */
    indicator_status: z.enum(['detected', 'skipped', 'failed']).optional(),
    /**
     * #127 -- L4 highlight events. `allaganeye indicators --write` が全件置換で
     * 書く。未検出の recording は持たないので optional。`[適用]` は root を
     * spread で保持するため round-trip する。
     */
    events: z.array(HighlightEventSchema).optional(),
    /**
     * #135 -- L6 scored highlight streaks. `allaganeye detect` / `split` /
     * `indicators` が `events[]` と同じ write で書く。未実行・pre-0.4.0
     * metadata は持たないので optional。`index` はスコア降順の順位。
     */
    highlights: z.array(HighlightSchema).optional(),
  })
  .passthrough();
