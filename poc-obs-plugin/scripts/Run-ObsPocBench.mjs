#!/usr/bin/env node
// Pure Node.js 22 PoC benchmark runner for disposable Portable OBS Studio 33.0.3.
// Zero npm dependencies, zero Python.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

function parseArgs(argv) {
  const opts = {
    obsDir: path.join(os.tmpdir(), 'allaganeye-obs-poc-deps', 'obs-studio-33.0.3'),
    pluginsDir: path.join(os.tmpdir(), 'allaganeye-obs-poc-dist', 'plugins'),
    workDir: path.join(os.tmpdir(), 'allaganeye-obs-poc-run'),
    video: '',
    format: 'hybrid_mp4',
    encoder: 'auto',
    mode: 'option3b',
    route: 'standard',
    codec: 'copy',
    minMatchS: 10,
    minBlackoutS: 1.5,
    recordSec: 66,
    continuous: false,
    reportPath: '',
    keepWork: false,
  };
  for (let i = 2; i < argv.length; i += 1) {
    const a = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`Missing value for ${a}`);
      i += 1;
      return argv[i];
    };
    switch (a) {
      case '--obs-dir': opts.obsDir = next(); break;
      case '--plugins-dir': opts.pluginsDir = next(); break;
      case '--work-dir': opts.workDir = next(); break;
      case '--video': opts.video = next(); break;
      case '--format': opts.format = next(); break;
      case '--encoder': opts.encoder = next(); break;
      case '--mode': opts.mode = next(); break;
      case '--route': opts.route = next(); break;
      case '--codec': opts.codec = next(); break;
      case '--min-match-s': opts.minMatchS = Number(next()); break;
      case '--min-blackout-s': opts.minBlackoutS = Number(next()); break;
      case '--record-sec': opts.recordSec = Number(next()); break;
      case '--continuous': opts.continuous = true; break;
      case '--report': opts.reportPath = next(); break;
      case '--keep-work': opts.keepWork = true; break;
      default:
        throw new Error(`Unknown option: ${a}`);
    }
  }
  return opts;
}

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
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

function detectFfmpegEncoder(ffmpegBin) {
  const probe = spawnSync(ffmpegBin, ['-hide_banner', '-encoders'], { encoding: 'utf8' });
  const text = `${probe.stdout || ''}\n${probe.stderr || ''}`;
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
  const args = [
    '-y',
    '-hide_banner',
    '-loglevel', 'error',
    '-filter_complex', filter,
    '-map', '[v]',
    '-c:v', enc,
    '-pix_fmt', 'yuv420p',
    '-g', '30',
    outPath,
  ];
  const res = spawnSync(ffmpegBin, args, { encoding: 'utf8' });
  if (res.status !== 0) {
    throw new Error(`Failed to generate synthetic video using ${enc}: ${res.stderr}`);
  }
  return { encoder: enc, path: outPath };
}

function writeDisposableObsConfig(obsDir, recDir, videoPath, format, encoder, wsPort) {
  fs.writeFileSync(path.join(obsDir, 'portable_mode.txt'), '', 'utf8');

  const cfgRoot = path.join(obsDir, 'config', 'obs-studio');
  const sentinelDir = path.join(cfgRoot, '.sentinel');
  if (fs.existsSync(sentinelDir)) {
    fs.rmSync(sentinelDir, { recursive: true, force: true });
  }
  const wsDir = path.join(cfgRoot, 'plugin_config', 'obs-websocket');
  const profDir = path.join(cfgRoot, 'basic', 'profiles', 'PocProfile');
  const sceneDir = path.join(cfgRoot, 'basic', 'scenes');
  fs.mkdirSync(wsDir, { recursive: true });
  fs.mkdirSync(profDir, { recursive: true });
  fs.mkdirSync(sceneDir, { recursive: true });
  fs.mkdirSync(recDir, { recursive: true });

  fs.writeFileSync(
    path.join(wsDir, 'config.json'),
    JSON.stringify({
      alerts_enabled: false,
      auth_required: false,
      first_load: false,
      server_enabled: true,
      server_password: '',
      server_port: wsPort,
    }, null, 2),
    'utf8',
  );

  const chosenEncoder = encoder === 'auto' ? 'ffmpeg_nvenc' : encoder;
  const escapedRecDir = recDir.replace(/\\/g, '/');
  fs.writeFileSync(
    path.join(profDir, 'basic.ini'),
    [
      '[General]',
      'Name=PocProfile',
      '[Video]',
      'BaseCX=1920',
      'BaseCY=1080',
      'OutputCX=1920',
      'OutputCY=1080',
      'FPSType=0',
      'FPSCommon=30',
      '[Output]',
      'Mode=Simple',
      '[SimpleOutput]',
      `FilePath=${escapedRecDir}`,
      `RecFormat2=${format}`,
      `RecEncoder=${chosenEncoder}`,
      'RecQuality=Stream',
      'VBitrate=4000',
      'RecSplitFile=false',
    ].join('\n') + '\n',
    'utf8',
  );

  const escapedVideo = videoPath.replace(/\\/g, '/');
  const sceneJson = {
    name: 'PocScene',
    current_scene: 'Scene',
    current_program_scene: 'Scene',
    scene_order: [{ name: 'Scene' }],
    sources: [
      {
        name: 'PocMedia',
        id: 'ffmpeg_source',
        versioned_id: 'ffmpeg_source',
        settings: {
          local_file: escapedVideo,
          looping: true,
          restart_on_activate: true,
          hw_decode: false,
        },
        mixers: 255,
        sync: 0,
        flags: 0,
        volume: 1.0,
        enabled: true,
      },
      {
        name: 'Scene',
        id: 'scene',
        versioned_id: 'scene',
        settings: {
          id_counter: 1,
          items: [
            {
              name: 'PocMedia',
              id: 1,
              visible: true,
              pos: { x: 0.0, y: 0.0 },
              scale: { x: 1.0, y: 1.0 },
              bounds_type: 0,
              rot: 0.0,
            },
          ],
        },
      },
    ],
  };
  fs.writeFileSync(path.join(sceneDir, 'PocScene.json'), JSON.stringify(sceneJson, null, 2), 'utf8');

  fs.writeFileSync(
    path.join(cfgRoot, 'global.ini'),
    [
      '[General]',
      'FirstRun=false',
      'EnableAutoUpdates=false',
      '[Basic]',
      'Profile=PocProfile',
      'ProfileDir=PocProfile',
      'SceneCollection=PocScene',
      'SceneCollectionFile=PocScene',
    ].join('\n') + '\n',
    'utf8',
  );
  fs.writeFileSync(
    path.join(cfgRoot, 'user.ini'),
    [
      '[General]',
      'FirstRun=false',
      'ConfirmOnExit=false',
      '[Basic]',
      'Profile=PocProfile',
      'ProfileDir=PocProfile',
      'SceneCollection=PocScene',
      'SceneCollectionFile=PocScene',
    ].join('\n') + '\n',
    'utf8',
  );
}

class ObsWsClient {
  constructor(url) {
    this.url = url;
    this.ws = null;
    this.seq = 1;
    this.pending = new Map();
  }

  async connect(timeoutMs = 30000) {
    const deadline = Date.now() + timeoutMs;
    let lastErr = null;
    while (Date.now() < deadline) {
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
          try { ws.close(); } catch {}
          reject(err);
        }
      };
      ws.addEventListener('error', (ev) => fail(ev.error || new Error('WebSocket error')));
      ws.addEventListener('close', () => fail(new Error('WebSocket closed before Identified')));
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
          if (entry) {
            this.pending.delete(msg.d.requestId);
            if (msg.d.requestStatus?.result) {
              entry.resolve(msg.d.responseData || {});
            } else {
              entry.reject(new Error(
                `${msg.d.requestType} failed (${msg.d.requestStatus?.code}): ${msg.d.requestStatus?.comment || ''}`,
              ));
            }
          }
        }
      });
    });
  }

  request(requestType, requestData = {}) {
    const requestId = `req-${this.seq++}`;
    return new Promise((resolve, reject) => {
      this.pending.set(requestId, { resolve, reject });
      this.ws.send(JSON.stringify({ op: 6, d: { requestType, requestId, requestData } }));
    });
  }

  vendor(requestType, requestData = {}) {
    return this.request('CallVendorRequest', {
      vendorName: 'allaganeye',
      requestType,
      requestData,
    }).then((res) => res.responseData || {});
  }

  close() {
    try { this.ws?.close(); } catch {}
  }
}

function readLatestObsLog(obsDir) {
  const logDir = path.join(obsDir, 'config', 'obs-studio', 'logs');
  if (!fs.existsSync(logDir)) return '';
  const files = fs.readdirSync(logDir)
    .filter((f) => f.endsWith('.txt'))
    .map((f) => ({ f, mtime: fs.statSync(path.join(logDir, f)).mtimeMs }))
    .sort((a, b) => b.mtime - a.mtime);
  if (files.length === 0) return '';
  return fs.readFileSync(path.join(logDir, files[0].f), 'utf8');
}

async function waitForJobsIdle(ws, timeoutMs = 180000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const state = await ws.vendor('get_state');
    const jobs = Array.isArray(state.jobs) ? state.jobs : [];
    const active = jobs.some((j) => j.status === 'running' || j.status === 'pending_deferred');
    if (jobs.length > 0 && !active) {
      return state;
    }
    await delay(1000);
  }
  return ws.vendor('get_state');
}

async function main() {
  const opts = parseArgs(process.argv);
  const obsExe = path.join(opts.obsDir, 'bin', '64bit', 'obs64.exe');
  if (!fs.existsSync(obsExe)) {
    throw new Error(`obs64.exe not found at ${obsExe}`);
  }
  const bundledFfmpeg = path.join(opts.pluginsDir, 'allaganeye-obs', 'ffmpeg', process.platform === 'win32' ? 'ffmpeg.exe' : 'ffmpeg');
  const ffmpegBin = fs.existsSync(bundledFfmpeg) ? bundledFfmpeg : 'ffmpeg';

  fs.mkdirSync(opts.workDir, { recursive: true });
  const recDir = path.join(opts.workDir, 'recordings');
  let videoPath = opts.video;
  let synthInfo = null;
  if (!videoPath) {
    videoPath = path.join(opts.workDir, 'synthetic_ff14.mp4');
    synthInfo = generateSyntheticVideo(ffmpegBin, videoPath);
    console.log(`Generated synthetic video (${synthInfo.encoder}): ${videoPath}`);
  }

  const wsPort = await findFreePort();
  writeDisposableObsConfig(opts.obsDir, recDir, videoPath, opts.format, opts.encoder, wsPort);

  const env = { ...process.env, OBS_PLUGINS_PATH: opts.pluginsDir };
  const obsArgs = [
    '--portable',
    '--collection', 'PocScene',
    '--profile', 'PocProfile',
    '--disable-missing-files-check',
  ];
  console.log(`Launching OBS 33.0.3 (port=${wsPort}, format=${opts.format}, mode=${opts.mode}, route=${opts.route})`);
  const obsProc = spawn(obsExe, obsArgs, {
    cwd: path.join(opts.obsDir, 'bin', '64bit'),
    env,
    stdio: 'ignore',
  });

  const ws = new ObsWsClient(`ws://127.0.0.1:${wsPort}`);
  try {
    await ws.connect(40000);
    const version = await ws.request('GetVersion');
    await ws.vendor('set_config', {
      auto_process: true,
      mode: opts.mode,
      detect_route: opts.route,
      codec: opts.codec,
      min_match_duration_s: opts.minMatchS,
      min_blackout_duration_s: opts.minBlackoutS,
      add_chapters: opts.format === 'hybrid_mp4',
    });

    // Recording #1
    await ws.request('StartRecord');
    await delay(opts.recordSec * 1000);
    const stop1 = await ws.request('StopRecord');
    console.log('Recording #1 stopped:', stop1.outputPath || '(unknown)');

    // Optional continuous Recording #2 immediately after stop #1
    let stop2 = null;
    if (opts.continuous) {
      await delay(500);
      await ws.request('StartRecord');
      await delay(15000);
      const duringRec2 = await ws.vendor('get_state');
      console.log('During Recording #2, job statuses:', (duringRec2.jobs || []).map((j) => `${j.job_id}:${j.status}`));
      stop2 = await ws.request('StopRecord');
      console.log('Recording #2 stopped:', stop2.outputPath || '(unknown)');
    }

    const finalState = await waitForJobsIdle(ws);
    const metrics = await ws.vendor('get_poc_metrics');
    const obsLog = readLatestObsLog(opts.obsDir);
    const loadedNonLegacy =
      obsLog.includes('[allaganeye-obs] loaded') &&
      !/legacy.*allaganeye-obs|allaganeye-obs.*legacy/i.test(obsLog);
    const matchedLogLines = obsLog
      .split(/\r?\n/)
      .filter((l) => /allaganeye-obs/i.test(l));

    const report = {
      timestamp: new Date().toISOString(),
      obsVersion: version.obsVersion,
      platform: version.platformDescription || process.platform,
      config: {
        format: opts.format,
        encoder: opts.encoder,
        mode: opts.mode,
        route: opts.route,
        codec: opts.codec,
        recordSec: opts.recordSec,
        continuous: opts.continuous,
        synthetic: synthInfo,
      },
      pluginLoadedNonLegacy: loadedNonLegacy,
      obsLogExcerpt: matchedLogLines,
      recordings: [stop1.outputPath || null, stop2?.outputPath || null].filter(Boolean),
      finalState,
      metrics,
    };

    const reportOut = opts.reportPath || path.join(opts.workDir, `report_${opts.format}_${opts.mode}.json`);
    fs.mkdirSync(path.dirname(reportOut), { recursive: true });
    fs.writeFileSync(reportOut, JSON.stringify(report, null, 2), 'utf8');
    console.log(`Report saved: ${reportOut}`);
    console.log(`Plugin loaded (non-legacy): ${loadedNonLegacy}`);
    if (Array.isArray(metrics.sessions)) {
      for (const s of metrics.sessions) {
        console.log(
          `Session #${s.session_id}: dropped=${s.obs_frames_dropped}/${s.obs_total_frames}, ` +
          `live_matches=${s.live_snapshot?.matches?.length ?? 0}, ` +
          `ch_drop=${s.live_snapshot?.frames_dropped_channel ?? 0}`,
        );
      }
    }
  } finally {
    ws.close();
    try { obsProc.kill(); } catch {}
    if (!opts.keepWork) {
      // Leave recording outputs if user wants to inspect them; only delete nothing surprising here.
    }
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
