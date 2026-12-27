#!/usr/bin/env node
// Pure Node.js 22+ Tier 3 E2E runner for disposable Portable OBS Studio 33.0.3 (G12).
// Uses built-in WebSocket only (zero npm dependencies, zero Python, zero shell: true).

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const SCENARIOS = Object.freeze({
  option3b_hybrid: Object.freeze({ format: 'hybrid_mp4', mode: 'option3b', route: 'standard', codec: 'copy', addChapters: true, continuous: false, recordSec: 66, validationOnly: false }),
  option3_mkv: Object.freeze({ format: 'mkv', mode: 'option3', route: 'standard', codec: 'copy', addChapters: false, continuous: false, recordSec: 66, validationOnly: false }),
  option3_hybrid_fallback: Object.freeze({ format: 'hybrid_mp4', mode: 'option3', route: 'standard', codec: 'copy', addChapters: false, continuous: false, recordSec: 66, validationOnly: false }),
  continuous_mkv: Object.freeze({ format: 'mkv', mode: 'option3b', route: 'standard', codec: 'copy', addChapters: false, continuous: true, recordSec: 66, validationOnly: false }),
  masked_route: Object.freeze({ format: 'mkv', mode: 'option3b', route: 'masked', codec: 'copy', addChapters: false, continuous: false, recordSec: 30, validationOnly: false }),
  vtuber_route: Object.freeze({ format: 'mkv', mode: 'option3b', route: 'vtuber', codec: 'copy', addChapters: false, continuous: false, recordSec: 30, validationOnly: false }),
  vendor_validation: Object.freeze({ format: 'mkv', mode: 'option3b', route: 'standard', codec: 'copy', addChapters: false, continuous: false, recordSec: 0, validationOnly: true }),
});

const PROFILE_NAME = 'AeE2eProfile';
const SCENE_NAME = 'AeE2eScene';
const VALID_ENCODERS = new Set(['auto', 'nvenc', 'ffmpeg_nvenc', 'x264', 'obs_x264']);

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function parseFinitePositive(flag, raw) {
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) {
    throw new Error(`${flag} must be a finite positive number, got ${raw}`);
  }
  return n;
}

function parseNonEmpty(flag, raw) {
  if (typeof raw !== 'string' || !raw.trim()) {
    throw new Error(`${flag} must not be empty`);
  }
  return raw;
}

export function normalizeObsEncoder(encoder) {
  if (!VALID_ENCODERS.has(encoder)) {
    throw new Error(`Unsupported --encoder value: ${encoder} (expected auto|nvenc|x264)`);
  }
  return encoder === 'x264' || encoder === 'obs_x264' ? 'x264' : 'nvenc';
}

export function parseArgs(argv) {
  const defaultWork = path.join(os.tmpdir(), 'allaganeye-obs-e2e');
  const opts = {
    obsDir: path.join(os.tmpdir(), 'allaganeye-obs-deps', 'obs-studio-33.0.3'),
    pluginsDir: path.join(os.tmpdir(), 'allaganeye-obs-dist', 'plugins'),
    workDir: defaultWork,
    reportDir: '',
    video: '',
    caseName: 'option3b_hybrid',
    suite: false,
    probeStartup: false,
    encoder: 'auto',
    ffmpeg: '',
    ffprobe: '',
    minMatchS: 10,
    minBlackoutS: 1.5,
    recordSec: null,
    keepWork: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`Missing value for ${a}`);
      return argv[++i];
    };
    switch (a) {
      case '--obs-dir': opts.obsDir = parseNonEmpty(a, next()); break;
      case '--plugins-dir': opts.pluginsDir = parseNonEmpty(a, next()); break;
      case '--work-dir': opts.workDir = parseNonEmpty(a, next()); break;
      case '--report-dir': opts.reportDir = parseNonEmpty(a, next()); break;
      case '--video': opts.video = parseNonEmpty(a, next()); break;
      case '--case': opts.caseName = parseNonEmpty(a, next()); break;
      case '--suite': opts.suite = true; break;
      case '--probe-startup': opts.probeStartup = true; break;
      case '--encoder': opts.encoder = parseNonEmpty(a, next()); break;
      case '--ffmpeg': opts.ffmpeg = parseNonEmpty(a, next()); break;
      case '--ffprobe': opts.ffprobe = parseNonEmpty(a, next()); break;
      case '--min-match-s': opts.minMatchS = parseFinitePositive(a, next()); break;
      case '--min-blackout-s': opts.minBlackoutS = parseFinitePositive(a, next()); break;
      case '--record-sec': opts.recordSec = parseFinitePositive(a, next()); break;
      case '--keep-work': opts.keepWork = true; break;
      case '--help': case '-h': opts.help = true; break;
      default: throw new Error(`Unknown option: ${a}`);
    }
  }
  if (opts.help) return opts;
  if (opts.suite && opts.probeStartup) {
    throw new Error('--suite and --probe-startup cannot be combined');
  }
  if (!opts.suite && !opts.probeStartup && !Object.hasOwn(SCENARIOS, opts.caseName)) {
    throw new Error(`Unknown --case '${opts.caseName}'. Valid: ${Object.keys(SCENARIOS).join(', ')}`);
  }
  normalizeObsEncoder(opts.encoder);
  if (!opts.reportDir) opts.reportDir = path.join(opts.workDir, 'reports');
  return opts;
}

function findFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = typeof addr === 'object' && addr ? addr.port : 4455;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

export function detectFfmpegEncoder(ffmpegBin, runner = spawnSync) {
  const probe = runner(ffmpegBin, ['-hide_banner', '-encoders'], { encoding: 'utf8' });
  const text = `${probe?.stdout || ''}\n${probe?.stderr || ''}`;
  for (const enc of ['h264_nvenc', 'libx264', 'libopenh264', 'mpeg4']) {
    if (text.includes(` ${enc} `)) return enc;
  }
  return 'mpeg4';
}

function generateSyntheticVideo(ffmpegBin, outPath) {
  const enc = detectFfmpegEncoder(ffmpegBin);
  const filter = [
    'color=c=black:s=1920x1080:r=30:d=2[b0]',
    'color=c=#6b8e23:s=1920x1080:r=30:d=22[m1]',
    'color=c=black:s=1920x1080:r=30:d=3[b1]',
    'color=c=#4682b4:s=1920x1080:r=30:d=22[m2]',
    'color=c=black:s=1920x1080:r=30:d=3[b2]',
    'color=c=#404040:s=1920x1080:r=30:d=10[tail]',
    '[b0][m1][b1][m2][b2][tail]concat=n=6:v=1:a=0[v]',
  ].join(';');
  const res = spawnSync(ffmpegBin, [
    '-y', '-hide_banner', '-loglevel', 'error', '-filter_complex', filter,
    '-map', '[v]', '-c:v', enc, '-pix_fmt', 'yuv420p', '-g', '30', outPath,
  ], { encoding: 'utf8' });
  if (res.status !== 0) {
    throw new Error(`Failed to generate synthetic video using ${enc}: ${res.stderr || res.error?.message || ''}`);
  }
  return { encoder: enc, path: outPath };
}

function cleanSentinelDir(obsDir) {
  const sentinelDir = path.join(obsDir, 'config', 'obs-studio', '.sentinel');
  if (fs.existsSync(sentinelDir)) {
    fs.rmSync(sentinelDir, { recursive: true, force: true });
  }
}

export function writeDisposableObsConfig(obsDir, recDir, videoPath, format, encoder, wsPort, options = {}) {
  if (typeof obsDir !== 'string' || !obsDir.trim()) {
    throw new Error('obsDir must not be empty');
  }
  const obsExe = path.join(obsDir, 'bin', '64bit', 'obs64.exe');
  if (!options.skipExeCheck && !fs.existsSync(obsExe)) {
    throw new Error(`Refusing to write OBS config: missing ${obsExe}`);
  }
  const chosenEncoder = normalizeObsEncoder(encoder);
  fs.mkdirSync(obsDir, { recursive: true });
  fs.writeFileSync(path.join(obsDir, 'portable_mode.txt'), '', 'utf8');
  cleanSentinelDir(obsDir);

  const cfgRoot = path.join(obsDir, 'config', 'obs-studio');
  const wsDir = path.join(cfgRoot, 'plugin_config', 'obs-websocket');
  const profDir = path.join(cfgRoot, 'basic', 'profiles', PROFILE_NAME);
  const sceneDir = path.join(cfgRoot, 'basic', 'scenes');
  fs.mkdirSync(wsDir, { recursive: true });
  fs.mkdirSync(profDir, { recursive: true });
  fs.mkdirSync(sceneDir, { recursive: true });
  fs.mkdirSync(recDir, { recursive: true });

  fs.writeFileSync(path.join(wsDir, 'config.json'), JSON.stringify({
    alerts_enabled: false,
    auth_required: false,
    first_load: false,
    server_enabled: true,
    server_password: '',
    server_port: wsPort,
  }, null, 2), 'utf8');

  const escapedRecDir = recDir.replace(/\\/g, '/');
  fs.writeFileSync(path.join(profDir, 'basic.ini'), [
    '[General]', `Name=${PROFILE_NAME}`,
    '[Video]', 'BaseCX=1920', 'BaseCY=1080', 'OutputCX=1920', 'OutputCY=1080', 'FPSType=0', 'FPSCommon=30',
    '[Output]', 'Mode=Simple',
    '[SimpleOutput]', `FilePath=${escapedRecDir}`, `RecFormat2=${format}`,
    `RecEncoder=${chosenEncoder}`, 'RecQuality=Small', `StreamEncoder=${chosenEncoder}`,
    'VBitrate=4000', 'RecSplitFile=false',
  ].join('\n') + '\n', 'utf8');

  const sources = [];
  const sceneItems = [];
  if (videoPath) {
    sources.push({
      name: 'E2eMedia',
      id: 'ffmpeg_source',
      versioned_id: 'ffmpeg_source',
      settings: { local_file: videoPath.replace(/\\/g, '/'), looping: true, restart_on_activate: true, hw_decode: false },
      mixers: 255, sync: 0, flags: 0, volume: 1.0, enabled: true,
    });
    sceneItems.push({
      name: 'E2eMedia', id: 1, visible: true, pos: { x: 0.0, y: 0.0 }, scale: { x: 1.0, y: 1.0 }, bounds_type: 0, rot: 0.0,
    });
  }
  sources.push({
    name: 'Scene', id: 'scene', versioned_id: 'scene',
    settings: { id_counter: sceneItems.length, items: sceneItems },
  });
  fs.writeFileSync(path.join(sceneDir, `${SCENE_NAME}.json`), JSON.stringify({
    name: SCENE_NAME, current_scene: 'Scene', current_program_scene: 'Scene', scene_order: [{ name: 'Scene' }], sources,
  }, null, 2), 'utf8');

  const commonIni = [
    '[General]', 'FirstRun=true', 'LastVersion=33.0.3', 'EnableAutoUpdates=false', 'ConfirmOnExit=false',
    '[Basic]', `Profile=${PROFILE_NAME}`, `ProfileDir=${PROFILE_NAME}`,
    `SceneCollection=${SCENE_NAME}`, `SceneCollectionFile=${SCENE_NAME}`,
  ].join('\n') + '\n';
  fs.writeFileSync(path.join(cfgRoot, 'global.ini'), commonIni, 'utf8');
  fs.writeFileSync(path.join(cfgRoot, 'user.ini'), commonIni, 'utf8');
}

export class ObsWsClient {
  constructor(url) {
    this.url = url;
    this.ws = null;
    this.seq = 1;
    this.pending = new Map();
  }

  rejectAllPending(err) {
    for (const [, entry] of this.pending) {
      clearTimeout(entry.timer);
      entry.reject(err);
    }
    this.pending.clear();
  }

  async connect(timeoutMs = 40000, isExited = () => false) {
    const deadline = Date.now() + timeoutMs;
    let lastErr = null;
    while (Date.now() < deadline) {
      if (isExited()) {
        throw new Error(`OBS exited before obs-websocket became reachable at ${this.url}`);
      }
      try {
        await this.connectOnce();
        return;
      } catch (err) {
        lastErr = err;
        await delay(500);
      }
    }
    throw new Error(`Timed out connecting to obs-websocket at ${this.url}: ${lastErr}`);
  }

  connectOnce() {
    return new Promise((resolve, reject) => {
      const ws = new WebSocket(this.url);
      let settled = false;
      const fail = (err) => {
        if (!settled) {
          settled = true;
          try { ws.close(); } catch { /* ignore */ }
          reject(err);
        }
      };
      ws.addEventListener('error', (ev) => {
        const err = ev?.error || new Error('WebSocket error');
        fail(err);
        if (this.ws === ws) this.rejectAllPending(err);
      });
      ws.addEventListener('close', () => {
        const err = new Error('WebSocket closed');
        fail(err);
        if (this.ws === ws) {
          this.ws = null;
          this.rejectAllPending(err);
        }
      });
      ws.addEventListener('message', (ev) => {
        const msg = JSON.parse(String(ev.data));
        if (msg.op === 0) {
          ws.send(JSON.stringify({ op: 1, d: { rpcVersion: 1 } }));
        } else if (msg.op === 2) {
          this.ws = ws;
          settled = true;
          resolve();
        } else if (msg.op === 7) {
          const entry = this.pending.get(msg.d.requestId);
          if (!entry) return;
          clearTimeout(entry.timer);
          this.pending.delete(msg.d.requestId);
          if (msg.d.requestStatus?.result) {
            entry.resolve(msg.d.responseData || {});
          } else {
            entry.reject(new Error(`${msg.d.requestType} failed (${msg.d.requestStatus?.code}): ${msg.d.requestStatus?.comment || ''}`));
          }
        }
      });
    });
  }

  request(requestType, requestData = {}, timeoutMs = 30000) {
    if (!this.ws) return Promise.reject(new Error(`WebSocket not connected for ${requestType}`));
    const requestId = `req-${this.seq++}`;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(requestId);
        reject(new Error(`${requestType} timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      this.pending.set(requestId, { resolve, reject, timer });
      this.ws.send(JSON.stringify({ op: 6, d: { requestType, requestId, requestData } }));
    });
  }

  vendor(requestType, requestData = {}) {
    return this.request('CallVendorRequest', {
      vendorName: 'allaganeye', requestType, requestData,
    }).then((res) => res.responseData || {});
  }

  close() {
    this.rejectAllPending(new Error('WebSocket closed by client'));
    const ws = this.ws;
    this.ws = null;
    try { ws?.close(); } catch { /* ignore */ }
  }
}

export async function waitForObsReady(ws, { maxAttempts = 60, intervalMs = 500, sleep = delay } = {}) {
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    try {
      return await ws.request('GetVersion');
    } catch (err) {
      if (String(err).includes('(207)') && attempt < maxAttempts - 1) {
        await sleep(intervalMs);
        continue;
      }
      throw err;
    }
  }
  throw new Error('OBS did not become ready');
}

export async function startRecordingWithRetry(ws, { maxAttempts = 50, intervalMs = 200, sleep = delay } = {}) {
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    try {
      const rs = await ws.request('GetRecordStatus');
      if (rs?.outputActive) return;
      await ws.request('StartRecord');
      await sleep(intervalMs);
      if ((await ws.request('GetRecordStatus'))?.outputActive) return;
    } catch (err) {
      if (!String(err).includes('(500)') || attempt >= maxAttempts - 1) throw err;
      await sleep(intervalMs);
    }
  }
  throw new Error('StartRecord did not activate output within retry budget');
}

export async function waitForJobsIdle(ws, { timeoutMs = 180000, minJobs = 1, intervalMs = 1000, sleep = delay } = {}) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const state = await ws.vendor('get_state');
    const jobs = Array.isArray(state.jobs) ? state.jobs : [];
    const active = jobs.some((j) => j.status === 'running' || j.status === 'pending_deferred');
    if (!state.recording_active && jobs.length >= minJobs && !active) {
      return state;
    }
    await sleep(intervalMs);
  }
  return ws.vendor('get_state');
}

export function checkPluginLoadedNonLegacy(obsLog) {
  return (
    obsLog.includes('[allaganeye-obs] loaded') &&
    !/legacy.*allaganeye-obs|allaganeye-obs.*legacy/i.test(obsLog)
  );
}

function readLatestObsLog(obsDir) {
  const logDir = path.join(obsDir, 'config', 'obs-studio', 'logs');
  if (!fs.existsSync(logDir)) return '';
  const files = fs.readdirSync(logDir)
    .filter((f) => f.endsWith('.txt'))
    .map((f) => ({ f, mtime: fs.statSync(path.join(logDir, f)).mtimeMs }))
    .sort((a, b) => b.mtime - a.mtime);
  return files.length === 0 ? '' : fs.readFileSync(path.join(logDir, files[0].f), 'utf8');
}

export function probeDurationSec(ffprobeBin, mediaPath, runner = spawnSync) {
  const res = runner(ffprobeBin, [
    '-v', 'error', '-show_entries', 'format=duration', '-of', 'default=noprint_wrappers=1:nokey=1', mediaPath,
  ], { encoding: 'utf8' });
  if (res?.status !== 0) return null;
  const val = Number.parseFloat(String(res.stdout || '').trim());
  return Number.isFinite(val) && val > 0 ? val : null;
}

export function verifyCliParity(cliExe, videoPath, obsOutputDir, opts, runner = spawnSync) {
  if (!fs.existsSync(cliExe)) return { ok: null, reason: `CLI binary not found: ${cliExe}` };
  const obsMetaPath = path.join(obsOutputDir, 'metadata.json');
  if (!fs.existsSync(obsMetaPath)) return { ok: false, reason: `missing OBS metadata: ${obsMetaPath}` };
  const parityDir = path.join(path.dirname(obsOutputDir), `${path.basename(obsOutputDir)}_cli_parity`);
  const res = runner(cliExe, [
    'detect', videoPath, '-o', parityDir, '--no-indicators', '--no-cache',
    '--min-match-duration', String(opts.minMatchS),
    '--min-blackout-duration', String(opts.minBlackoutS),
  ], { encoding: 'utf8' });
  if (res?.status !== 0) {
    return { ok: false, reason: `CLI detect failed (${res?.status}): ${res?.stderr || ''}` };
  }
  const cliMetaPath = path.join(parityDir, 'metadata.json');
  const obsMatches = JSON.parse(fs.readFileSync(obsMetaPath, 'utf8')).matches || [];
  const cliMatches = JSON.parse(fs.readFileSync(cliMetaPath, 'utf8')).matches || [];
  if (obsMatches.length !== cliMatches.length) {
    return { ok: false, reason: `match count mismatch: obs=${obsMatches.length} cli=${cliMatches.length}` };
  }
  for (let i = 0; i < obsMatches.length; i += 1) {
    const ds = Math.abs(obsMatches[i].start_time - cliMatches[i].start_time);
    const de = Math.abs(obsMatches[i].end_time - cliMatches[i].end_time);
    if (ds > 1.5 || de > 1.5) {
      return { ok: false, reason: `match[${i}] boundary delta exceeded 1.5s: start=${ds.toFixed(2)}s end=${de.toFixed(2)}s` };
    }
  }
  return { ok: true, obsCount: obsMatches.length, cliCount: cliMatches.length };
}

export async function runVendorValidationChecks(ws, workDir) {
  const txtPath = path.join(workDir, 'invalid_input.txt');
  fs.writeFileSync(txtPath, 'not a video\n', 'utf8');
  const cases = [
    ['set_config_traversal', () => ws.vendor('set_config', { output_dir: '..\\escape' })],
    ['set_config_reserved_name', () => ws.vendor('set_config', { output_dir: 'CON' })],
    ['set_config_unknown_key', () => ws.vendor('set_config', { bogus_key: 1 })],
    ['set_config_clips_top_range', () => ws.vendor('set_config', { clips_top: 999 })],
    ['process_file_bad_ext', () => ws.vendor('process_file', { path: txtPath })],
  ];
  const results = [];
  for (const [name, fn] of cases) {
    const resp = await fn();
    results.push({ name, ok: resp?.ok, error: resp?.error || '' });
  }
  return results;
}

export function evaluateScenario(caseName, ctx) {
  const checks = [];
  const failures = [];
  const expect = (cond, msg) => {
    checks.push({ msg, ok: Boolean(cond) });
    if (!cond) failures.push(msg);
  };
  const state = ctx.finalState || {};
  const metrics = ctx.metrics || {};
  const sessions = Array.isArray(metrics.sessions) ? metrics.sessions : [];
  const jobs = Array.isArray(state.jobs) ? state.jobs : [];
  const cuts = Array.isArray(metrics.option3_cuts) ? metrics.option3_cuts : [];
  const obsLog = String(ctx.obsLog || '');

  expect(ctx.pluginLoadedNonLegacy === true, 'plugin loaded as non-legacy OBS 33 module');

  if (caseName === 'probe_startup' || caseName === 'vendor_validation') {
    expect(typeof state.recording_active === 'boolean', 'get_state returned valid state object');
    expect(Array.isArray(metrics.sessions), 'get_metrics returned valid metrics object');
    const vr = Array.isArray(ctx.vendorValidation) ? ctx.vendorValidation : [];
    expect(vr.length === 5, `vendor validation ran 5 cases (got ${vr.length})`);
    for (const r of vr) {
      expect(r.ok === false && typeof r.error === 'string' && r.error.length > 0, `vendor rejected ${r.name}`);
    }
    return { passed: failures.length === 0, checks, failures };
  }

  expect(sessions.length >= 1, `at least 1 session recorded (got ${sessions.length})`);
  for (const s of sessions) {
    expect(s.obs_frames_dropped === 0, `session #${s.session_id} obs_frames_dropped == 0 (got ${s.obs_frames_dropped})`);
  }

  if (caseName === 'option3b_hybrid') {
    const s0 = sessions[0] || {};
    expect(s0.live?.frames_dropped_channel === 0, 'frames_dropped_channel == 0');
    expect((s0.live?.matches?.length || 0) >= 2, `live.matches.length >= 2 (got ${s0.live?.matches?.length || 0})`);
    expect(jobs[0]?.status === 'completed', `jobs[0].status == completed (got ${jobs[0]?.status})`);
    expect(cuts.length === 0, `option3_cuts.length == 0 (got ${cuts.length})`);
    expect(ctx.cliParity?.ok !== false, `CLI parity ok (${ctx.cliParity?.reason || 'ok'})`);
    expect(ctx.outputDurationsOk !== false, 'output MP4 durations valid');
  } else if (caseName === 'option3_mkv') {
    const s0 = sessions[0] || {};
    expect(s0.live?.frames_dropped_channel === 0, 'frames_dropped_channel == 0');
    expect(cuts.length >= 2, `option3_cuts.length >= 2 (got ${cuts.length})`);
    expect(cuts.every((c) => c.success === true), 'all option3_cuts succeeded');
    expect(ctx.cutDurationsOk !== false, 'option3 cut durations >= 18s');
  } else if (caseName === 'option3_hybrid_fallback') {
    const s0 = sessions[0] || {};
    expect(s0.live?.frames_dropped_channel === 0, 'frames_dropped_channel == 0');
    expect(typeof state.mode_fallback_notice === 'string' && state.mode_fallback_notice.length > 0, 'mode_fallback_notice is non-empty string');
    expect(cuts.length === 0, `option3_cuts.length == 0 on hybrid_mp4 fallback (got ${cuts.length})`);
    expect(jobs[0]?.status === 'completed', `jobs[0].status == completed (got ${jobs[0]?.status})`);
  } else if (caseName === 'continuous_mkv') {
    expect(sessions.length >= 2, `continuous_mkv sessions >= 2 (got ${sessions.length})`);
    const snaps = Array.isArray(ctx.duringRec2Snapshots) ? ctx.duringRec2Snapshots : [];
    const sawDeferred = snaps.some((st) => Array.isArray(st.jobs) && st.jobs.some((j) => j.job_id === 1 && j.status === 'pending_deferred'));
    expect(sawDeferred, 'Job #1 stayed pending_deferred during Recording #2');
    expect(jobs.length >= 2, `jobs.length >= 2 (got ${jobs.length})`);
    expect(jobs.length >= 2 && jobs[0]?.status === 'completed' && jobs[1]?.status === 'completed', 'both continuous jobs completed');
    expect(Boolean(jobs[0]?.output_dir) && Boolean(jobs[1]?.output_dir) && jobs[0].output_dir !== jobs[1].output_dir, 'continuous jobs used distinct output_dir');
  } else if (caseName === 'masked_route' || caseName === 'vtuber_route') {
    const expectedRoute = caseName === 'masked_route' ? 'masked' : 'vtuber';
    const s0 = sessions[0] || {};
    expect(s0.live?.frames_received === 0, `live.frames_received == 0 for ${expectedRoute} (got ${s0.live?.frames_received})`);
    expect(!obsLog.includes('attached raw video callback'), `no raw video callback attached for ${expectedRoute}`);
    expect(jobs[0]?.status === 'completed', `jobs[0].status == completed (got ${jobs[0]?.status})`);
    expect(jobs[0]?.detect_route === expectedRoute, `jobs[0].detect_route == ${expectedRoute} (got ${jobs[0]?.detect_route})`);
  } else {
    expect(false, `unknown scenario: ${caseName}`);
  }
  return { passed: failures.length === 0, checks, failures };
}

function resolveBin(pluginsDir, stem) {
  const exe = process.platform === 'win32' ? `${stem}.exe` : stem;
  const bundled = path.join(pluginsDir, 'allaganeye-obs', stem === 'allaganeye' ? exe : path.join('ffmpeg', exe));
  return fs.existsSync(bundled) ? bundled : exe;
}

export function buildObsLaunchArgs() {
  return [
    '--multi', '--portable', '--collection', SCENE_NAME, '--profile', PROFILE_NAME,
    '--disable-missing-files-check', '--disable-shutdown-check',
  ];
}

async function runSingleCase(caseName, spec, opts, videoPath, synthInfo) {
  const obsExe = path.join(opts.obsDir, 'bin', '64bit', 'obs64.exe');
  if (!fs.existsSync(obsExe)) throw new Error(`obs64.exe not found at ${obsExe}`);
  const caseWork = path.join(opts.workDir, caseName);
  const recDir = path.join(caseWork, 'recordings');
  const ffmpegBin = opts.ffmpeg || resolveBin(opts.pluginsDir, 'ffmpeg');
  const ffprobeBin = opts.ffprobe || resolveBin(opts.pluginsDir, 'ffprobe');
  const cliExe = path.join(opts.pluginsDir, 'allaganeye-obs', process.platform === 'win32' ? 'allaganeye.exe' : 'allaganeye');
  const wsPort = await findFreePort();
  writeDisposableObsConfig(opts.obsDir, recDir, spec.validationOnly ? '' : videoPath, spec.format, opts.encoder, wsPort);

  const env = { ...process.env, OBS_PLUGINS_PATH: opts.pluginsDir };
  const obsArgs = buildObsLaunchArgs();
  console.log(`[obs-e2e] ${caseName}: launching OBS (port=${wsPort}, format=${spec.format}, mode=${spec.mode}, route=${spec.route})`);
  let exited = false;
  let exitInfo = null;
  const obsProc = spawn(obsExe, obsArgs, { cwd: path.join(opts.obsDir, 'bin', '64bit'), env, stdio: 'ignore' });
  obsProc.once('exit', (code, signal) => { exited = true; exitInfo = { code, signal }; });

  const ws = new ObsWsClient(`ws://127.0.0.1:${wsPort}`);
  try {
    await ws.connect(40000, () => exited);
    const version = await waitForObsReady(ws);
    let finalState;
    let metrics;
    let vendorValidation = null;
    let duringRec2Snapshots = [];
    let recordings = [];
    let cliParity = null;
    let outputDurationsOk = true;
    let cutDurationsOk = true;

    if (spec.validationOnly) {
      vendorValidation = await runVendorValidationChecks(ws, caseWork);
      finalState = await ws.vendor('get_state');
      metrics = await ws.vendor('get_metrics');
    } else {
      const cfgResp = await ws.vendor('set_config', {
        auto_process: true, mode: spec.mode, detect_route: spec.route, codec: spec.codec,
        min_match_duration_s: opts.minMatchS, min_blackout_duration_s: opts.minBlackoutS,
        add_chapters: spec.addChapters,
      });
      if (cfgResp?.ok !== true) throw new Error(`set_config rejected: ${JSON.stringify(cfgResp)}`);
      const recSec = opts.recordSec ?? spec.recordSec;
      await startRecordingWithRetry(ws);
      await delay(recSec * 1000);
      const stop1 = await ws.request('StopRecord');
      recordings.push(stop1.outputPath || null);
      if (spec.continuous) {
        await delay(500);
        await startRecordingWithRetry(ws);
        for (let i = 0; i < 15; i += 1) {
          await delay(1000);
          duringRec2Snapshots.push(await ws.vendor('get_state'));
        }
        const stop2 = await ws.request('StopRecord');
        recordings.push(stop2.outputPath || null);
      }
      finalState = await waitForJobsIdle(ws, { timeoutMs: 240000, minJobs: spec.continuous ? 2 : 1 });
      metrics = await ws.vendor('get_metrics');
      recordings = recordings.filter(Boolean);
      if (caseName === 'option3b_hybrid' && finalState?.jobs?.[0]?.output_dir && recordings[0]) {
        const outDir = finalState.jobs[0].output_dir;
        cliParity = verifyCliParity(cliExe, recordings[0], outDir, opts);
        if (fs.existsSync(outDir)) {
          const mp4s = fs.readdirSync(outDir).filter((f) => f.endsWith('.mp4'));
          outputDurationsOk = mp4s.length > 0 && mp4s.every((f) => (probeDurationSec(ffprobeBin, path.join(outDir, f)) ?? 0) > 0);
        } else {
          outputDurationsOk = false;
        }
      }
      if (caseName === 'option3_mkv') {
        const cuts = Array.isArray(metrics?.option3_cuts) ? metrics.option3_cuts : [];
        cutDurationsOk = cuts.length >= 2 && cuts.every((c) => (probeDurationSec(ffprobeBin, c.output_path) ?? 0) >= 18);
      }
    }

    const obsLog = readLatestObsLog(opts.obsDir);
    const pluginLoadedNonLegacy = checkPluginLoadedNonLegacy(obsLog);
    const evaluation = evaluateScenario(caseName, {
      pluginLoadedNonLegacy, finalState, metrics, obsLog, vendorValidation,
      duringRec2Snapshots, cliParity, outputDurationsOk, cutDurationsOk,
    });
    const report = {
      caseName, timestamp: new Date().toISOString(), obsVersion: version.obsVersion,
      platform: version.platformDescription || process.platform,
      config: { ...spec, encoder: opts.encoder, ffmpegBin, synthetic: synthInfo },
      pluginLoadedNonLegacy, recordings, cliParity, outputDurationsOk, cutDurationsOk,
      vendorValidation, duringRec2Count: duringRec2Snapshots.length, finalState, metrics, evaluation,
      obsLogExcerpt: obsLog.split(/\r?\n/).filter((l) => /allaganeye-obs/i.test(l)),
    };
    fs.mkdirSync(opts.reportDir, { recursive: true });
    const reportPath = path.join(opts.reportDir, `${caseName}.json`);
    fs.writeFileSync(reportPath, JSON.stringify(report, null, 2), 'utf8');
    console.log(`[obs-e2e] ${caseName}: ${evaluation.passed ? 'PASS' : 'FAIL'} (${reportPath})`);
    if (!evaluation.passed) {
      for (const f of evaluation.failures) console.error(`  FAIL: ${f}`);
      const tail = obsLog.split(/\r?\n/).slice(-40).join('\n');
      if (tail) console.error(`--- OBS log tail (${caseName}) ---\n${tail}`);
    }
    return evaluation.passed;
  } catch (err) {
    const obsLog = readLatestObsLog(opts.obsDir);
    console.error(`[obs-e2e] ${caseName}: ERROR: ${err.message} (exitInfo=${JSON.stringify(exitInfo)})`);
    const tail = obsLog.split(/\r?\n/).slice(-60).join('\n');
    if (tail) console.error(`--- OBS log tail (${caseName}) ---\n${tail}`);
    return false;
  } finally {
    try { await ws.vendor('cancel_all'); } catch { /* ignore */ }
    ws.close();
    try { obsProc.kill(); } catch { /* ignore */ }
    cleanSentinelDir(opts.obsDir);
  }
}

export async function main(argv = process.argv.slice(2)) {
  const opts = parseArgs(argv);
  if (opts.help) {
    console.log('Usage: node scripts/obs-e2e.mjs [--suite | --probe-startup | --case <name>] [--obs-dir DIR] [--plugins-dir DIR] [--work-dir DIR] [--report-dir DIR] [--video FILE] [--encoder auto|nvenc|x264] [--ffmpeg BIN] [--ffprobe BIN] [--min-match-s N] [--min-blackout-s N] [--record-sec N] [--keep-work]');
    console.log(`Cases: ${Object.keys(SCENARIOS).join(', ')}`);
    return 0;
  }
  const targets = opts.probeStartup
    ? [['probe_startup', SCENARIOS.vendor_validation]]
    : opts.suite
      ? Object.entries(SCENARIOS)
      : [[opts.caseName, SCENARIOS[opts.caseName]]];
  fs.mkdirSync(opts.workDir, { recursive: true });
  let videoPath = opts.video;
  let synthInfo = null;
  if (!opts.probeStartup && !videoPath && targets.some(([, spec]) => !spec.validationOnly)) {
    const ffmpegBin = opts.ffmpeg || resolveBin(opts.pluginsDir, 'ffmpeg');
    videoPath = path.join(opts.workDir, 'synthetic_ff14.mp4');
    synthInfo = generateSyntheticVideo(ffmpegBin, videoPath);
    console.log(`[obs-e2e] Generated synthetic video (${synthInfo.encoder}): ${videoPath}`);
  }
  let allPassed = true;
  for (const [name, spec] of targets) {
    const ok = await runSingleCase(name, spec, opts, videoPath, synthInfo);
    if (!ok) allPassed = false;
  }
  return allPassed ? 0 : 1;
}

function isMain(metaUrl) {
  if (!process.argv[1]) return false;
  const selfPath = fileURLToPath(metaUrl);
  const argvPath = path.resolve(process.argv[1]);
  try { return fs.realpathSync(selfPath) === fs.realpathSync(argvPath); } catch { return selfPath === argvPath; }
}

if (isMain(import.meta.url)) {
  main().then((code) => { process.exitCode = code; }).catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
