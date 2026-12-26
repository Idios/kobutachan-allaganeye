#!/usr/bin/env node
// Prepare the synthetic fixture for the headless GUI workflow E2E.
// Node.js stdlib port of `scripts/e2e/prepare_workflow.py` (Rust CLI cache v5 parity).

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

// Synced with crates/allaganeye-core/src/config.rs (DETECTION_CACHE_VERSION = 5)
// and crates/allaganeye-core/src/pipeline/cache.rs (MASKED_ALGO_VERSION / VTUBER_ALGO_VERSION).
export const CACHE_VERSION = 5;
export const MASKED_ALGO_VERSION = 3;
export const VTUBER_ALGO_VERSION = 7;
export const DEFAULT_SAMPLE_INTERVAL = 1.0;
export const DEFAULT_BLACKOUT_THRESHOLD = 15.0;
export const DEFAULT_DURATION = 60.0;
export const DEFAULT_WIDTH = 320;
export const DEFAULT_HEIGHT = 180;
export const DEFAULT_FPS = 10;
export const WORKFLOW_MIN_BLACKOUT_DURATION = 0.5;
export const WORKFLOW_MIN_MATCH_DURATION = 60.0;
export const INDICATOR_LAYOUT = Object.freeze({
  anchor_x: 0.321875,
  anchor_y: 0.5685185185185185,
  confidence: 0.9263204832871756,
  scale: 1,
  source: 'anchor',
  support: 6,
});

const round3 = (v) => Math.round(v * 1000) / 1000;

export function autoSampleInterval(duration, sampleInterval = DEFAULT_SAMPLE_INTERVAL) {
  if (sampleInterval !== DEFAULT_SAMPLE_INTERVAL) return sampleInterval;
  if (duration >= 14400.0) return 3.0;
  if (duration >= 7200.0) return 2.0;
  return sampleInterval;
}

export function koEvents(duration) {
  const timestamps = duration >= 8.0
    ? [duration / 4.0, (duration * 3.0) / 4.0]
    : [Math.max(1.0, duration / 2.0)];
  return timestamps.map((ts) => ({
    signal_id: 'ko_indicator',
    timestamp: round3(ts),
    end: round3(Math.min(duration, ts + 1.0)),
    score: 0.95,
    evidence: { samples: 12 },
    match_index: 1,
  }));
}

export function generateVideo(videoPath, duration, runner = null) {
  fs.mkdirSync(path.dirname(videoPath), { recursive: true });
  const args = [
    '-y', '-hide_banner', '-loglevel', 'error', '-f', 'lavfi',
    '-i', `testsrc2=size=${DEFAULT_WIDTH}x${DEFAULT_HEIGHT}:rate=${DEFAULT_FPS}:duration=${duration}`,
    '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p',
    '-g', String(DEFAULT_FPS), '-movflags', '+faststart', videoPath,
  ];
  const res = runner ? runner('ffmpeg', args) : spawnSync('ffmpeg', args, { stdio: 'inherit' });
  if (res.error) throw new Error(`failed to generate workflow video with ffmpeg: ${res.error.message}`);
  if (res.status !== 0) throw new Error(`failed to generate workflow video with ffmpeg (exit ${res.status})`);
}

export function probeVideo(videoPath, runner = null) {
  const args = [
    '-v', 'error', '-select_streams', 'v:0',
    '-show_entries', 'stream=width,height,r_frame_rate,codec_name:format=duration',
    '-of', 'json', videoPath,
  ];
  const res = runner
    ? runner('ffprobe', args)
    : spawnSync('ffprobe', args, { encoding: 'utf8' });
  if (res.error) throw new Error(`failed to probe workflow video: ${res.error.message}`);
  if (res.status !== 0) throw new Error(`failed to probe workflow video (exit ${res.status}): ${String(res.stderr ?? '').trim()}`);
  const data = JSON.parse(String(res.stdout ?? ''));
  const stream = data.streams[0];
  const [fpsNum, fpsDen = '1'] = String(stream.r_frame_rate).split('/', 2);
  return {
    duration: Number(data.format.duration),
    width: Number.parseInt(stream.width, 10),
    height: Number.parseInt(stream.height, 10),
    fps: Number(fpsNum) / Number(fpsDen || '1'),
    codec: String(stream.codec_name),
  };
}

export function prepare(videoPath, {
  generate = false,
  duration = DEFAULT_DURATION,
  runner = null,
  stdout = (s) => process.stdout.write(s),
} = {}) {
  const resolved = path.resolve(videoPath);
  if (!fs.existsSync(resolved) || !fs.statSync(resolved).isFile()) {
    if (!generate) throw new Error(`video not found: ${resolved}`);
    generateVideo(resolved, duration, runner);
  }
  const video = fs.realpathSync(resolved);
  const probe = probeVideo(video, runner);
  const outputDir = path.join(path.dirname(video), `${path.parse(video).name}_allaganeye`);
  fs.mkdirSync(outputDir, { recursive: true });

  // Use bigint stat for nanosecond precision matching Rust SystemTime::as_secs_f64()
  // so source_mtime stays well within cache.rs's 1e-6 s comparison tolerance.
  const st = fs.statSync(video, { bigint: true });
  const sourceMtime = Number(st.mtimeNs / 1_000_000_000n) + Number(st.mtimeNs % 1_000_000_000n) / 1e9;
  const cache = {
    cache_version: CACHE_VERSION,
    source: video,
    source_size: Number(st.size),
    source_mtime: sourceMtime,
    probe,
    params: {
      sample_interval: autoSampleInterval(probe.duration, DEFAULT_SAMPLE_INTERVAL),
      blackout_threshold: DEFAULT_BLACKOUT_THRESHOLD,
      min_match_duration: WORKFLOW_MIN_MATCH_DURATION,
      min_blackout_duration: WORKFLOW_MIN_BLACKOUT_DURATION,
      vtuber: false,
      masked: false,
      keep_trailing: false,
      masked_algo: MASKED_ALGO_VERSION,
      vtuber_algo: VTUBER_ALGO_VERSION,
    },
    masked_fallback_used: false,
    boundaries: [{ start: 0.0, end: probe.duration, type: 'unknown' }],
  };
  fs.writeFileSync(path.join(outputDir, '.detection_cache.json'), `${JSON.stringify(cache, null, 2)}\n`, 'utf8');

  const metadata = {
    schema_version: '1',
    source: video,
    indicator_layout: INDICATOR_LAYOUT,
    indicator_status: 'detected',
    events: koEvents(probe.duration),
  };
  fs.writeFileSync(path.join(outputDir, 'metadata.json'), `${JSON.stringify(metadata, null, 2)}\n`, 'utf8');
  stdout(`[prepare-workflow] video=${video} duration=${probe.duration.toFixed(1)}s output_dir=${outputDir}\n`);
  return outputDir;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let video = null, generate = false, duration = DEFAULT_DURATION;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--video' && i + 1 < argv.length) video = argv[++i];
    else if (argv[i] === '--generate') generate = true;
    else if (argv[i] === '--duration' && i + 1 < argv.length) duration = Number(argv[++i]);
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return 2; }
  }
  if (!video) { stderr('ERROR: --video is required\n'); return 2; }
  if (!Number.isFinite(duration) || duration <= 0) { stderr('ERROR: --duration must be positive\n'); return 2; }
  try {
    prepare(video, { generate, duration, runner: io.runner ?? null, stdout });
  } catch (err) {
    stderr(`ERROR: ${err.message}\n`);
    return 1;
  }
  return 0;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
