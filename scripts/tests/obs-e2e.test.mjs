import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import * as e2e from '../obs-e2e.mjs';

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-obs-e2e-test-'));
  try { return fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

test('parseArgs handles defaults, overrides, --suite, --probe-startup, and rejects invalid args', () => {
  const def = e2e.parseArgs([]);
  assert.equal(def.caseName, 'option3b_hybrid');
  assert.equal(def.suite, false);
  assert.equal(def.probeStartup, false);
  assert.equal(def.encoder, 'auto');
  assert.equal(def.minMatchS, 10);
  assert.equal(def.minBlackoutS, 1.5);
  assert.ok(def.reportDir.endsWith('reports'));

  const custom = e2e.parseArgs([
    '--suite', '--obs-dir', '/tmp/obs', '--plugins-dir', '/tmp/plugins',
    '--work-dir', '/tmp/work', '--encoder', 'x264', '--record-sec', '12',
    '--min-match-s', '5', '--min-blackout-s', '2', '--keep-work',
  ]);
  assert.equal(custom.suite, true);
  assert.equal(custom.encoder, 'x264');
  assert.equal(custom.recordSec, 12);
  assert.equal(custom.minMatchS, 5);
  assert.equal(custom.minBlackoutS, 2);
  assert.equal(custom.keepWork, true);

  assert.equal(e2e.parseArgs(['--probe-startup']).probeStartup, true);
  assert.throws(() => e2e.parseArgs(['--suite', '--probe-startup']), /cannot be combined/);
  assert.throws(() => e2e.parseArgs(['--case', 'no_such_case']), /Unknown --case/);
  assert.throws(() => e2e.parseArgs(['--encoder', 'magic']), /Unsupported --encoder/);
  assert.throws(() => e2e.parseArgs(['--min-match-s', '0']), /positive/);
  assert.throws(() => e2e.parseArgs(['--obs-dir']), /Missing value/);
});

test('normalizeObsEncoder and detectFfmpegEncoder handle all supported encoders', () => {
  assert.equal(e2e.normalizeObsEncoder('auto'), 'nvenc');
  assert.equal(e2e.normalizeObsEncoder('ffmpeg_nvenc'), 'nvenc');
  assert.equal(e2e.normalizeObsEncoder('nvenc'), 'nvenc');
  assert.equal(e2e.normalizeObsEncoder('x264'), 'x264');
  assert.equal(e2e.normalizeObsEncoder('obs_x264'), 'x264');
  assert.throws(() => e2e.normalizeObsEncoder('vaapi'));

  assert.equal(e2e.detectFfmpegEncoder('ffmpeg', () => ({ stdout: ' V....D h264_nvenc \n V....D libopenh264 ' })), 'h264_nvenc');
  assert.equal(e2e.detectFfmpegEncoder('ffmpeg', () => ({ stdout: ' V....D libx264 ' })), 'libx264');
  assert.equal(e2e.detectFfmpegEncoder('ffmpeg', () => ({ stdout: ' V....D libopenh264 ' })), 'libopenh264');
  assert.equal(e2e.detectFfmpegEncoder('ffmpeg', () => ({ stdout: '' })), 'mpeg4');
});

test('writeDisposableObsConfig guards missing obs64.exe and writes OBS 33.0.3 config', () => {
  withTempDir((dir) => {
    const obsDir = path.join(dir, 'obs');
    const recDir = path.join(dir, 'rec');
    const sentinelDir = path.join(obsDir, 'config', 'obs-studio', '.sentinel');
    fs.mkdirSync(sentinelDir, { recursive: true });
    fs.writeFileSync(path.join(sentinelDir, 'run_1'), 'stale', 'utf8');

    assert.throws(() => e2e.writeDisposableObsConfig(obsDir, recDir, 'v.mp4', 'mkv', 'x264', 4455), /obs64\.exe/);
    assert.ok(fs.existsSync(sentinelDir), 'sentinel must not be deleted when obs64.exe check fails');

    fs.mkdirSync(path.join(obsDir, 'bin', '64bit'), { recursive: true });
    fs.writeFileSync(path.join(obsDir, 'bin', '64bit', 'obs64.exe'), 'dummy', 'utf8');
    e2e.writeDisposableObsConfig(obsDir, recDir, 'C:\\vid\\sample.mp4', 'hybrid_mp4', 'auto', 12345);

    assert.ok(!fs.existsSync(sentinelDir), 'stale .sentinel should be removed');
    assert.ok(fs.existsSync(path.join(obsDir, 'portable_mode.txt')));

    const cfgRoot = path.join(obsDir, 'config', 'obs-studio');
    const wsCfg = JSON.parse(fs.readFileSync(path.join(cfgRoot, 'plugin_config', 'obs-websocket', 'config.json'), 'utf8'));
    assert.equal(wsCfg.server_port, 12345);
    assert.equal(wsCfg.server_enabled, true);
    assert.equal(wsCfg.auth_required, false);

    const basicIni = fs.readFileSync(path.join(cfgRoot, 'basic', 'profiles', 'AeE2eProfile', 'basic.ini'), 'utf8');
    assert.match(basicIni, /RecQuality=Small/);
    assert.match(basicIni, /RecEncoder=nvenc/);
    assert.match(basicIni, /StreamEncoder=nvenc/);
    assert.match(basicIni, /RecFormat2=hybrid_mp4/);

    const globalIni = fs.readFileSync(path.join(cfgRoot, 'global.ini'), 'utf8');
    assert.match(globalIni, /FirstRun=true/);
    assert.match(globalIni, /LastVersion=33\.0\.3/);

    const scene = JSON.parse(fs.readFileSync(path.join(cfgRoot, 'basic', 'scenes', 'AeE2eScene.json'), 'utf8'));
    assert.equal(scene.sources[0].settings.local_file, 'C:/vid/sample.mp4');
  });
});

test('retry and idle helpers follow spec 3.5 contracts', async () => {
  let verCalls = 0;
  const wsVer = {
    request: async () => {
      verCalls += 1;
      if (verCalls < 3) throw new Error('GetVersion failed (207): not ready');
      return { obsVersion: '33.0.3' };
    },
  };
  const ver = await e2e.waitForObsReady(wsVer, { maxAttempts: 5, intervalMs: 0, sleep: async () => {} });
  assert.equal(ver.obsVersion, '33.0.3');
  assert.equal(verCalls, 3);

  await assert.rejects(
    () => e2e.waitForObsReady({ request: async () => { throw new Error('boom (500)'); } }, { maxAttempts: 5, sleep: async () => {} }),
    /boom/,
  );

  let active = false;
  let startCalls = 0;
  const wsRec = {
    request: async (type) => {
      if (type === 'GetRecordStatus') return { outputActive: active };
      if (type === 'StartRecord') {
        startCalls += 1;
        if (startCalls < 2) throw new Error('StartRecord failed (500): busy');
        active = true;
        return {};
      }
      throw new Error(`unexpected ${type}`);
    },
  };
  await e2e.startRecordingWithRetry(wsRec, { maxAttempts: 5, intervalMs: 0, sleep: async () => {} });
  assert.equal(startCalls, 2);

  const states = [
    { recording_active: true, jobs: [{ job_id: 1, status: 'completed' }] },
    { recording_active: false, jobs: [{ job_id: 1, status: 'completed' }] },
    { recording_active: false, jobs: [{ job_id: 1, status: 'completed' }, { job_id: 2, status: 'running' }] },
    { recording_active: false, jobs: [{ job_id: 1, status: 'completed' }, { job_id: 2, status: 'completed' }] },
  ];
  let idx = 0;
  const finalState = await e2e.waitForJobsIdle(
    { vendor: async () => states[Math.min(idx++, states.length - 1)] },
    { timeoutMs: 5000, minJobs: 2, sleep: async () => {} },
  );
  assert.equal(finalState.jobs.length, 2);
  assert.equal(finalState.jobs[1].status, 'completed');
});

test('buildObsLaunchArgs includes --multi, --portable, profile/collection, and dialog suppression flags', () => {
  const args = e2e.buildObsLaunchArgs();
  for (const token of [
    '--multi',
    '--portable',
    '--disable-missing-files-check',
    '--disable-shutdown-check',
  ]) {
    assert.ok(args.includes(token), `missing ${token}`);
  }
  const colIdx = args.indexOf('--collection');
  assert.ok(colIdx >= 0 && args[colIdx + 1] === 'AeE2eScene', 'missing --collection AeE2eScene');
  const profIdx = args.indexOf('--profile');
  assert.ok(profIdx >= 0 && args[profIdx + 1] === 'AeE2eProfile', 'missing --profile AeE2eProfile');
});

test('checkPluginLoadedNonLegacy distinguishes clean load, missing load, and legacy warning', () => {
  assert.equal(e2e.checkPluginLoadedNonLegacy('[allaganeye-obs] loaded (plugin_dir=C:/p)'), true);
  assert.equal(e2e.checkPluginLoadedNonLegacy('OBS started normally'), false);
  assert.equal(e2e.checkPluginLoadedNonLegacy('[allaganeye-obs] loaded\nLoading legacy plugin allaganeye-obs'), false);
});

test('evaluateScenario enforces all 7 G12 scenarios and probe_startup using production s.live fields', () => {
  const validValidation = [
    { name: 'a', ok: false, error: 'bad' },
    { name: 'b', ok: false, error: 'bad' },
    { name: 'c', ok: false, error: 'bad' },
    { name: 'd', ok: false, error: 'bad' },
    { name: 'e', ok: false, error: 'bad' },
  ];
  const baseSession = (id, overrides = {}) => ({
    session_id: id,
    obs_frames_dropped: 0,
    live: { frames_received: 60, frames_dropped_channel: 0, matches: [{}, {}] },
    ...overrides,
  });

  assert.equal(e2e.evaluateScenario('probe_startup', {
    pluginLoadedNonLegacy: true, finalState: { recording_active: false }, metrics: { sessions: [] }, vendorValidation: validValidation,
  }).passed, true);
  assert.equal(e2e.evaluateScenario('vendor_validation', {
    pluginLoadedNonLegacy: true, finalState: { recording_active: false }, metrics: { sessions: [] },
    vendorValidation: [{ name: 'a', ok: true, error: '' }],
  }).passed, false);

  assert.equal(e2e.evaluateScenario('option3b_hybrid', {
    pluginLoadedNonLegacy: true,
    finalState: { jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1)], option3_cuts: [] },
    cliParity: { ok: true },
    outputDurationsOk: true,
  }).passed, true);
  assert.equal(e2e.evaluateScenario('option3b_hybrid', {
    pluginLoadedNonLegacy: true,
    finalState: { jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1, { obs_frames_dropped: 1 })], option3_cuts: [] },
  }).passed, false);

  assert.equal(e2e.evaluateScenario('option3_mkv', {
    pluginLoadedNonLegacy: true,
    finalState: { jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1)], option3_cuts: [{ success: true }, { success: true }] },
    cutDurationsOk: true,
  }).passed, true);
  assert.equal(e2e.evaluateScenario('option3_mkv', {
    pluginLoadedNonLegacy: true,
    finalState: { jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1)], option3_cuts: [{ success: true }, { success: false }] },
  }).passed, false);

  assert.equal(e2e.evaluateScenario('option3_hybrid_fallback', {
    pluginLoadedNonLegacy: true,
    finalState: { mode_fallback_notice: 'auto switched', jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1)], option3_cuts: [] },
  }).passed, true);
  assert.equal(e2e.evaluateScenario('option3_hybrid_fallback', {
    pluginLoadedNonLegacy: true,
    finalState: { mode_fallback_notice: null, jobs: [{ job_id: 1, status: 'completed' }] },
    metrics: { sessions: [baseSession(1)], option3_cuts: [] },
  }).passed, false);

  assert.equal(e2e.evaluateScenario('continuous_mkv', {
    pluginLoadedNonLegacy: true,
    duringRec2Snapshots: [{ jobs: [{ job_id: 1, status: 'pending_deferred' }] }],
    finalState: { jobs: [{ job_id: 1, status: 'completed', output_dir: 'a' }, { job_id: 2, status: 'completed', output_dir: 'b' }] },
    metrics: { sessions: [baseSession(1), baseSession(2)] },
  }).passed, true);
  assert.equal(e2e.evaluateScenario('continuous_mkv', {
    pluginLoadedNonLegacy: true,
    duringRec2Snapshots: [{ jobs: [{ job_id: 1, status: 'running' }] }],
    finalState: { jobs: [{ job_id: 1, status: 'completed', output_dir: 'a' }, { job_id: 2, status: 'completed', output_dir: 'b' }] },
    metrics: { sessions: [baseSession(1), baseSession(2)] },
  }).passed, false);

  for (const [name, route] of [['masked_route', 'masked'], ['vtuber_route', 'vtuber']]) {
    assert.equal(e2e.evaluateScenario(name, {
      pluginLoadedNonLegacy: true,
      obsLog: '[allaganeye-obs] loaded',
      finalState: { jobs: [{ job_id: 1, status: 'completed', detect_route: route }] },
      metrics: { sessions: [baseSession(1, { live: { frames_received: 0, frames_dropped_channel: 0, matches: [] } })] },
    }).passed, true);
    assert.equal(e2e.evaluateScenario(name, {
      pluginLoadedNonLegacy: true,
      obsLog: '[allaganeye-obs] attached raw video callback',
      finalState: { jobs: [{ job_id: 1, status: 'completed', detect_route: route }] },
      metrics: { sessions: [baseSession(1, { live: { frames_received: 0, frames_dropped_channel: 0, matches: [] } })] },
    }).passed, false);
  }
});
