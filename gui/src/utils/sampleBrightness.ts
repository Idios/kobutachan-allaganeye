import { sampleMetadata } from '../data/sampleMetadata';

/**
 * Pre-computed brightness signal to feed BrightnessTimeline. 512 samples
 * spanning the 2:50:28 duration — in-match brightness sine-wobble, blackouts
 * near 0, and brief dips at match boundaries. Mirrors the IIFE at the
 * bottom of docs/design/bundle/project/shared/metadata.js.
 *
 * Deterministic (seeded) so tests / visuals are reproducible. See also
 * docs/design/README.md §データ契約.
 */
export function buildSampleBrightness(): number[] {
  const DUR = sampleMetadata.source_duration;
  const N = 512;
  // A tiny LCG so we don't depend on Math.random for repeatability.
  let seed = 1337;
  const rand = () => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return (seed & 0xffff) / 0x10000;
  };
  const samples: number[] = [];
  for (let i = 0; i < N; i++) {
    const t = (i / (N - 1)) * DUR;
    let b =
      85 +
      Math.sin(t * 0.003) * 15 +
      Math.sin(t * 0.011) * 8 +
      (rand() - 0.5) * 18;
    let inMatch = false;
    for (const m of sampleMetadata.matches) {
      if (t >= m.start_time && t <= m.end_time) {
        inMatch = true;
        break;
      }
    }
    if (!inMatch) b = 6 + rand() * 8;
    for (const m of sampleMetadata.matches) {
      const d1 = Math.abs(t - m.start_time);
      const d2 = Math.abs(t - m.end_time);
      if (d1 < 15 || d2 < 15) b = Math.min(b, 20 + rand() * 30);
    }
    samples.push(Math.max(0, Math.min(255, b)));
  }
  return samples;
}

/** Memoized brightness array so repeated access is O(1). */
let cachedBrightness: number[] | null = null;
export function sampleBrightness(): number[] {
  if (cachedBrightness === null) cachedBrightness = buildSampleBrightness();
  return cachedBrightness;
}
