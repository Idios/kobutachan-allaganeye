import {
  DEFAULT_DETECTION_PARAMS,
  type DetectionParams,
} from '../state/appStateStore';

/**
 * #613: Convert the DropScreen-tuned `DetectionParams` to the args object
 * passed to the Rust `start_detect` Tauri command (#569).
 *
 * Rust side `DetectParams` fields are all `Option<T>` and any `None` simply
 * leaves the corresponding `--flag` off the CLI argv. We adopt the same
 * convention here:
 *
 * - `workers: 0` (the "auto" sentinel in our UI) maps to `null` so Rust
 *   omits `--workers`; any positive int passes through.
 * - `gpu: null` (the "auto" tri-state in our UI) maps to `null` for the
 *   same reason; `true` -> `--gpu`, `false` -> `--no-gpu`.
 * - `blackoutThreshold` is always sent — the user always sees a concrete
 *   value on the slider, and the CLI default (15.0) is harmless when
 *   echoed back.
 * - `detectionPath` (#1136) is **omitted entirely** for `'standard'`, so the
 *   "標準" path keeps the pre-#1136 argv byte-for-byte. `'masked'` sends
 *   `masked: true`, `'vtuber'` sends `vtuber: true`; the two are mutually
 *   exclusive by construction (single enum, not two booleans), which the
 *   CLI enforces with exit 5 and `start_detect` re-checks before spawning.
 *
 * NOTE: `noAudio` is intentionally not in `DetectionParams`. The audio
 * promotion module and `--no-audio` CLI flag were retired in v0.5.0 (#865).
 * Re-add the flag here and to the panel UI only if audio promotion is
 * reintroduced.
 */
export function toStartDetectParams(p: DetectionParams): Record<string, unknown> {
  const args: Record<string, unknown> = {
    blackoutThreshold: p.blackoutThreshold,
    workers: p.workers > 0 ? p.workers : null,
    gpu: p.gpu,
  };
  if (p.detectionPath === 'masked') {
    args.masked = true;
  } else if (p.detectionPath === 'vtuber') {
    args.vtuber = true;
  }
  // #1255 / #1256: 既定値のままなら argv に載せない（CLI 既定に任せる）。
  if (p.minBlackoutDuration !== DEFAULT_DETECTION_PARAMS.minBlackoutDuration) {
    args.minBlackoutDuration = p.minBlackoutDuration;
  }
  if (p.minMatchDuration !== DEFAULT_DETECTION_PARAMS.minMatchDuration) {
    args.minMatchDuration = p.minMatchDuration;
  }
  // #1141: 既定は ON (CLI 側も ON) なので、OFF を選んだときは Rust が
  // `--no-indicators` を載せるために **boolean を常に送る**。
  args.indicators = p.indicators;
  return args;
}

/**
 * Returns true when the supplied params differ from {@link DEFAULT_DETECTION_PARAMS}.
 * Used by the panel's [リセット] button to enable/disable itself.
 */
export function isDetectionParamsModified(p: DetectionParams): boolean {
  return (
    p.blackoutThreshold !== DEFAULT_DETECTION_PARAMS.blackoutThreshold ||
    p.workers !== DEFAULT_DETECTION_PARAMS.workers ||
    p.gpu !== DEFAULT_DETECTION_PARAMS.gpu ||
    p.minBlackoutDuration !== DEFAULT_DETECTION_PARAMS.minBlackoutDuration ||
    p.minMatchDuration !== DEFAULT_DETECTION_PARAMS.minMatchDuration ||
    p.detectionPath !== DEFAULT_DETECTION_PARAMS.detectionPath ||
    p.indicators !== DEFAULT_DETECTION_PARAMS.indicators
  );
}
