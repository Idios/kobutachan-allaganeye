#!/usr/bin/env node
// Headless GUI E2E smoke test for Allagan Eye (WSL2 / Linux).
//
// Drives the real Tauri binary through tauri-driver + WebKitWebDriver under
// the Xvfb display provided by scripts/wsl-gui-e2e.sh. Uses Node 22 built-in
// fetch, so no npm dependencies are added.
//
// The DropScreen dialog/drag paths are native OS dialogs / webview events.
// This test uses the VITE_E2E_SEAM=1 hooks installed by DropScreen so it can
// exercise the real React + Tauri probe_video (ffprobe) path headlessly.

import { spawn, spawnSync } from 'node:child_process';
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import net from 'node:net';
import path from 'node:path';

const appBin = process.env.AE_E2E_APP_BIN;
const fixture = process.env.AE_E2E_FIXTURE;
const artifactDir = process.env.AE_E2E_ARTIFACT_DIR || '';
const pidFile = process.env.AE_E2E_PID_FILE || '';
const workflowMode = process.env.AE_E2E_WORKFLOW === '1';

function log(message) {
  console.log(`[gui-e2e] ${message}`);
}

function fail(message) {
  console.error(`[gui-e2e] ERROR: ${message}`);
}

/** Error that should abort `waitFor` immediately instead of retrying. */
function fatalError(message) {
  const err = new Error(message);
  err.fatal = true;
  return err;
}

function listMp4Files(dir) {
  if (!existsSync(dir) || !statSync(dir).isDirectory()) return [];
  return readdirSync(dir)
    .filter((name) => name.toLowerCase().endsWith('.mp4'))
    .sort();
}

function verifyVideoFile(
  filePath,
  { label, codec, width, height, maxFps, minDuration = 0, maxDuration = Infinity },
) {
  if (!existsSync(filePath) || !statSync(filePath).isFile()) {
    throw new Error(`${label}: output missing: ${filePath}`);
  }
  const size = statSync(filePath).size;
  if (size <= 0) throw new Error(`${label}: output is empty: ${filePath}`);
  const probe = spawnSync(
    'ffprobe',
    [
      '-v',
      'error',
      '-select_streams',
      'v:0',
      '-show_entries',
      'stream=codec_name,width,height,r_frame_rate,avg_frame_rate:format=duration',
      '-of',
      'json',
      filePath,
    ],
    { encoding: 'utf8' },
  );
  if (probe.status !== 0) {
    throw new Error(
      `${label}: ffprobe failed (${probe.status}): ${probe.stderr || probe.stdout}`,
    );
  }
  let data;
  try {
    data = JSON.parse(probe.stdout);
  } catch {
    throw new Error(`${label}: ffprobe returned non-JSON: ${probe.stdout}`);
  }
  const stream = data.streams && data.streams[0];
  if (!stream) throw new Error(`${label}: no video stream in ${filePath}`);
  if (codec && String(stream.codec_name) !== codec) {
    throw new Error(`${label}: codec ${stream.codec_name} != ${codec}`);
  }
  if (width && Number(stream.width) !== width) {
    throw new Error(`${label}: width ${stream.width} != ${width}`);
  }
  if (height && Number(stream.height) !== height) {
    throw new Error(`${label}: height ${stream.height} != ${height}`);
  }
  const parseRate = (raw) => {
    const [numStr, denStr = '1'] = String(raw ?? '').split('/', 2);
    const num = Number(numStr);
    const den = Number(denStr);
    return Number.isFinite(num) && Number.isFinite(den) && den > 0 ? num / den : Number.NaN;
  };
  const fpsVal = Number.isFinite(parseRate(stream.avg_frame_rate)) && parseRate(stream.avg_frame_rate) > 0
    ? parseRate(stream.avg_frame_rate)
    : parseRate(stream.r_frame_rate);
  if (maxFps && Number.isFinite(fpsVal) && fpsVal > maxFps + 0.5) {
    throw new Error(`${label}: fps ${fpsVal.toFixed(2)} exceeds cap ${maxFps}`);
  }
  const duration = Number(data.format && data.format.duration);
  if (
    !Number.isFinite(duration) ||
    duration < minDuration ||
    duration > maxDuration
  ) {
    throw new Error(
      `${label}: duration ${duration} outside [${minDuration}, ${maxDuration}]`,
    );
  }
  log(
    `${label}: OK ${filePath} (${size} bytes, ${stream.codec_name} ${stream.width}x${stream.height}, ${duration.toFixed(2)}s)`,
  );
  return {
    size,
    duration,
    width: Number(stream.width),
    height: Number(stream.height),
  };
}

function listenEphemeral() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      if (!address || typeof address === 'string') {
        server.close();
        reject(new Error('could not determine free port'));
        return;
      }
      resolve({ server, port: address.port });
    });
  });
}

// Bind both ports before closing either so the OS cannot hand the same port
// out twice (and no other listener can steal one before tauri-driver binds).
async function getDistinctPorts() {
  const first = await listenEphemeral();
  let second;
  try {
    second = await listenEphemeral();
  } catch (err) {
    first.server.close();
    throw err;
  }
  const ports = [first.port, second.port];
  await Promise.all(
    [first, second].map(
      ({ server }) => new Promise((resolve) => server.close(() => resolve())),
    ),
  );
  if (ports[0] === ports[1]) {
    throw new Error(`could not allocate two distinct ports (${ports[0]})`);
  }
  return ports;
}

function waitForExit(child, timeoutMs) {
  if (child.exitCode !== null || child.signalCode !== null) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const onExit = () => {
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      child.off('exit', onExit);
      resolve();
    }, timeoutMs);
    child.once('exit', onExit);
  });
}

function signalGroup(pid, signal) {
  // Mirror the Rust/shell guard: pgid 0/1 or negative would target our own
  // process group or all processes of the user.
  if (!Number.isInteger(pid) || pid <= 1) return;
  try {
    process.kill(-pid, signal);
  } catch (err) {
    if (err && err.code !== 'ESRCH') throw err;
  }
}

// Field 22 of /proc/<pid>/stat (starttime in clock ticks since boot).
// Combined with the PID it identifies one process instance across PID reuse.
function readProcStarttime(pid) {
  if (!Number.isInteger(pid) || pid <= 1) return '';
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, 'utf8');
    const close = stat.lastIndexOf(')');
    if (close < 0) return '';
    const fields = stat.slice(close + 1).trim().split(/\s+/);
    // After the comm field, index 0 is state (field 3); starttime is index 19.
    return fields[19] ?? '';
  } catch {
    return '';
  }
}

function parsePort(raw, name) {
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 1 || value > 65535) {
    throw new Error(`${name} must be a TCP port (1-65535), got: ${raw}`);
  }
  return value;
}

async function terminateDriver() {
  if (!driver || !driver.pid || driver.pid <= 1) return;
  const pid = driver.pid;
  signalGroup(pid, 'SIGTERM');
  await waitForExit(driver, 2000);
  if (driver.exitCode === null && driver.signalCode === null) {
    signalGroup(pid, 'SIGKILL');
    await waitForExit(driver, 1000);
  }
}

function abortFromSignal(code) {
  if (driver && driver.pid) {
    try {
      signalGroup(driver.pid, 'SIGKILL');
    } catch {
      // Best effort during signal shutdown.
    }
  }
  process.exit(code);
}

process.on('SIGINT', () => abortFromSignal(130));
process.on('SIGTERM', () => abortFromSignal(143));

let driver = null;
let driverLog = '';
let spawnError = null;
let sessionId = null;
let driverBase = null;

async function main() {
  if (!appBin || !existsSync(appBin) || !statSync(appBin).isFile()) {
    throw new Error(`AE_E2E_APP_BIN is missing or not a file: ${appBin ?? '(unset)'}`);
  }
  if (!fixture || !existsSync(fixture) || !statSync(fixture).isFile()) {
    throw new Error(`AE_E2E_FIXTURE is missing or not a file: ${fixture ?? '(unset)'}`);
  }
  if (!process.env.DISPLAY) {
    throw new Error('DISPLAY is not set; run this script through scripts/wsl-gui-e2e.sh');
  }
  const expectedResolution = process.env.AE_E2E_EXPECT_RESOLUTION || '';
  if (expectedResolution && !/^\d+×\d+$/.test(expectedResolution)) {
    throw new Error(`AE_E2E_EXPECT_RESOLUTION is not WIDTH×HEIGHT: ${expectedResolution}`);
  }

  let freePorts = null;
  const resolvePort = async (envValue, index) => {
    if (envValue) return parsePort(envValue, index === 0 ? 'AE_E2E_DRIVER_PORT' : 'AE_E2E_NATIVE_PORT');
    if (!freePorts) freePorts = await getDistinctPorts();
    return freePorts[index];
  };
  const port = await resolvePort(process.env.AE_E2E_DRIVER_PORT, 0);
  const nativePort = await resolvePort(process.env.AE_E2E_NATIVE_PORT, 1);
  if (port === nativePort) {
    throw new Error(`driver port and native port must differ (${port})`);
  }
  const driverBin = process.env.AE_E2E_TAURI_DRIVER || 'tauri-driver';
  const nativeDriver =
    process.env.AE_E2E_WEBKIT_WEBDRIVER ||
    (existsSync('/usr/bin/WebKitWebDriver') ? '/usr/bin/WebKitWebDriver' : '');

  const args = ['--port', String(port), '--native-port', String(nativePort)];
  if (nativeDriver) args.push('--native-driver', nativeDriver);

  const env = {
    ...process.env,
    GDK_BACKEND: process.env.GDK_BACKEND || 'x11',
    WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS:
      process.env.WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS || '1',
    WEBKIT_DISABLE_DMABUF_RENDERER:
      process.env.WEBKIT_DISABLE_DMABUF_RENDERER || '1',
    LIBGL_ALWAYS_SOFTWARE: process.env.LIBGL_ALWAYS_SOFTWARE || '1',
  };
  delete env.WAYLAND_DISPLAY;

  driver = spawn(driverBin, args, {
    detached: true,
    env,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  driver.stdout.on('data', (chunk) => {
    driverLog += chunk.toString();
    if (driverLog.length > 20000) driverLog = driverLog.slice(-20000);
  });
  driver.stderr.on('data', (chunk) => {
    driverLog += chunk.toString();
    if (driverLog.length > 20000) driverLog = driverLog.slice(-20000);
  });
  driver.on('error', (err) => {
    spawnError = err;
  });
  if (pidFile && driver.pid) {
    const driverStarttime = readProcStarttime(driver.pid);
    let record = `driver_pgid=${driver.pid}\n`;
    if (driverStarttime) record += `driver_starttime=${driverStarttime}\n`;
    appendFileSync(pidFile, record);
  }

  const base = `http://127.0.0.1:${port}`;
  driverBase = base;

  async function request(method, urlPath, body) {
    let response;
    try {
      response = await fetch(`${base}${urlPath}`, {
        method,
        headers:
          body === undefined ? {} : { 'content-type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(30000),
      });
    } catch (err) {
      throw new Error(`${method} ${urlPath} request failed: ${err.message}`);
    }
    const text = await response.text();
    let json;
    try {
      json = text ? JSON.parse(text) : {};
    } catch {
      throw new Error(`${method} ${urlPath} returned non-JSON: ${text}`);
    }
    if (!response.ok || (json.value && json.value.error)) {
      throw new Error(`${method} ${urlPath} -> ${response.status}: ${text}`);
    }
    return json.value;
  }

  async function waitFor(label, fn, timeoutMs = 20000) {
    const deadline = Date.now() + timeoutMs;
    let lastError = null;
    while (Date.now() < deadline) {
      if (spawnError) throw spawnError;
      if (driver && (driver.exitCode !== null || driver.signalCode !== null)) {
        throw new Error(
          `tauri-driver exited early (code ${driver.exitCode}, signal ${driver.signalCode}): ${driverLog}`,
        );
      }
      try {
        const value = await fn();
        if (value) return value;
      } catch (err) {
        if (err && err.fatal) throw err;
        lastError = err;
      }
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    throw new Error(
      `timeout waiting for ${label}: ${lastError ? lastError.message : 'not satisfied'}`,
    );
  }

  async function exec(script, args = []) {
    return request('POST', `/session/${sessionId}/execute/sync`, {
      script,
      args,
    });
  }

  async function findElement(cssSelector) {
    const value = await request('POST', `/session/${sessionId}/element`, {
      using: 'css selector',
      value: cssSelector,
    });
    const id = value && value['element-6066-11e4-a52e-4f735466cecf'];
    if (!id) {
      throw new Error(
        `element id missing for ${cssSelector}: ${JSON.stringify(value)}`,
      );
    }
    return id;
  }

  async function click(cssSelector) {
    const id = await findElement(cssSelector);
    await request('POST', `/session/${sessionId}/element/${id}/click`, {});
  }

  // #1137: settings help (HelpTip) の hover / Tab focus / Escape を実バイナリで
  // 確かめるための WebDriver W3C actions ヘルパ。
  async function performActions(actions) {
    await request('POST', `/session/${sessionId}/actions`, { actions });
  }

  async function hoverElement(cssSelector) {
    const id = await findElement(cssSelector);
    await performActions([
      {
        type: 'pointer',
        id: 'mouse',
        parameters: { pointerType: 'mouse' },
        actions: [
          {
            type: 'pointerMove',
            duration: 0,
            origin: { 'element-6066-11e4-a52e-4f735466cecf': id },
            x: 0,
            y: 0,
          },
        ],
      },
    ]);
  }

  async function moveMouseAway() {
    await performActions([
      {
        type: 'pointer',
        id: 'mouse',
        parameters: { pointerType: 'mouse' },
        actions: [
          {
            type: 'pointerMove',
            duration: 0,
            origin: 'viewport',
            x: 0,
            y: 0,
          },
        ],
      },
    ]);
  }

  async function pressKey(value) {
    await performActions([
      {
        type: 'key',
        id: 'keyboard',
        actions: [
          { type: 'keyDown', value },
          { type: 'keyUp', value },
        ],
      },
    ]);
  }

  async function screenshot(name) {
    const value = await request('GET', `/session/${sessionId}/screenshot`);
    if (typeof value !== 'string' || value.length < 128) {
      throw new Error(`screenshot ${name} was empty`);
    }
    const bytes = Buffer.from(value, 'base64');
    if (bytes.length < 1000) {
      throw new Error(`screenshot ${name} suspiciously small (${bytes.length} bytes)`);
    }
    if (artifactDir) {
      mkdirSync(artifactDir, { recursive: true });
      const target = path.join(artifactDir, name);
      writeFileSync(target, bytes);
      log(`screenshot: ${target} (${bytes.length} bytes)`);
    }
    return bytes.length;
  }

  const fixtureName = path.basename(fixture);

  async function assertSelectedCard(via) {
    await waitFor(`${via}: selected card`, async () => {
      const text = await exec(
        "return document.querySelector('[data-testid=\"drop-selected-card\"]')?.innerText ?? '';",
      );
      return text.length > 0 ? text : false;
    });
    const cardText = await exec(
      "return document.querySelector('[data-testid=\"drop-selected-card\"]')?.innerText ?? '';",
    );
    if (!cardText.includes(fixtureName)) {
      throw new Error(`${via}: card does not contain ${fixtureName}: ${cardText}`);
    }
    if (expectedResolution) {
      if (!cardText.includes(expectedResolution)) {
        throw new Error(`${via}: probe metadata missing resolution ${expectedResolution}: ${cardText}`);
      }
    } else if (!/\d+×\d+/.test(cardText)) {
      throw new Error(`${via}: probe metadata missing resolution: ${cardText}`);
    }
    const pathText = await exec(
      "return document.querySelector('[data-testid=\"drop-selected-path\"]')?.innerText ?? '';",
    );
    if (!pathText.includes(fixtureName)) {
      throw new Error(`${via}: selected path does not contain ${fixtureName}: ${pathText}`);
    }
  }

  async function setInputValue(cssSelector, value) {
    await exec(
      `const [sel, val] = arguments;
       const el = document.querySelector(sel);
       if (!el) throw new Error('input not found: ' + sel);
       const proto = el instanceof HTMLSelectElement ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
       const desc = Object.getOwnPropertyDescriptor(proto, 'value');
       if (!desc || typeof desc.set !== 'function') throw new Error('no value setter for ' + sel);
       desc.set.call(el, val);
       el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }));
       if (el.value !== val) throw new Error('input did not accept value for ' + sel + ': ' + el.value);
       return el.value;`,
      [cssSelector, value],
    );
  }

  async function blurElement(cssSelector) {
    await exec(
      `const [sel] = arguments;
       const el = document.querySelector(sel);
       if (!el) throw new Error('element not found: ' + sel);
       el.focus();
       el.blur();
       return true;`,
      [cssSelector],
    );
  }

  async function clickByText(text) {
    await exec(
      `const [needle] = arguments;
       const btn = [...document.querySelectorAll('button')].find((b) => (b.textContent || '').includes(needle));
       if (!btn) throw new Error('button not found: ' + needle);
       if (btn.disabled) throw new Error('button disabled: ' + needle);
       btn.click();
       return true;`,
      [text],
    );
  }

  async function readScreenState(testId, extraTestId) {
    const raw = await exec(
      `const [id, extraId] = arguments;
       const el = document.querySelector('[data-testid="' + id + '"]');
       const extra = extraId ? document.querySelector('[data-testid="' + extraId + '"]') : null;
       return JSON.stringify({
         phase: el ? (el.dataset.phase ?? '') : '',
         status: el ? (el.dataset.status ?? '') : '',
         extra: extra ? extra.innerText : '',
         text: el ? el.innerText.slice(0, 1200) : '',
       });`,
      [testId, extraTestId ?? ''],
    );
    return JSON.parse(raw);
  }

  async function runWorkflow() {
    const workflowDir = process.env.AE_E2E_WORKFLOW_DIR || '';
    if (!workflowDir || !existsSync(workflowDir)) {
      throw new Error(
        `AE_E2E_WORKFLOW_DIR is missing or not a directory: ${workflowDir || '(unset)'}`,
      );
    }
    const exportDir = path.join(workflowDir, 'out_export');
    const minimapDir = path.join(workflowDir, 'out_minimap');
    const fixtureStem = path.basename(fixture, path.extname(fixture));
    const metadataDir = path.join(path.dirname(fixture), `${fixtureStem}_allaganeye`);
    const metadataPath = path.join(metadataDir, 'metadata.json');
    if (!existsSync(metadataPath)) {
      throw new Error(`workflow fixture metadata is missing: ${metadataPath}`);
    }
    const resolution = /^(\d+)×(\d+)$/.exec(expectedResolution || '');
    const srcWidth = resolution ? Number(resolution[1]) : null;
    const srcHeight = resolution ? Number(resolution[2]) : null;

    try {
      // 1) Drop -> confirm -> detect (cache hit + indicator reuse).
      await screenshot('01-drop-workflow.png');
      await exec(
        'const [p] = arguments; window.__ALLAGANEYE_E2E_OPEN_DIALOG__ = async () => p;',
        [fixture],
      );
      await click('[data-testid="browse-button"]');
      await assertSelectedCard('workflow dialog seam');

      // #1255 / #1256: 詳細設定の時間 control を実 Tauri バイナリで操作する。
      // 境界値 (0 / 1) と異常値 (負値 / 下限未満 / 空文字) の受理・拒否、
      // reset による既定値復帰、そして非既定値 (0.5 / 60) が detect の
      // detection_params に届くことを確認する。prepare-workflow.mjs は同じ
      // 0.5 / 60 で cache を seed する。
      const minBlackoutSel = '[data-testid="detection-params-min-blackout"]';
      const minMatchSel = '[data-testid="detection-params-min-match"]';
      const readDurationValues = async () =>
        JSON.parse(
          await exec(
            `const [selA, selB] = arguments;
             const a = document.querySelector(selA);
             const b = document.querySelector(selB);
             return JSON.stringify({ a: a ? a.value : null, b: b ? b.value : null });`,
            [minBlackoutSel, minMatchSel],
          ),
        );
      const waitDurationValues = async (label, expectedA, expectedB) => {
        await waitFor(label, async () => {
          const v = await readDurationValues();
          return v.a === expectedA && v.b === expectedB;
        });
      };
      await click('[data-testid="detection-params-toggle"]');
      await setInputValue(minBlackoutSel, '4.5');
      await setInputValue(minMatchSel, '60');
      await waitDurationValues('duration controls accept values', '4.5', '60');
      await click('[data-testid="detection-params-reset"]');
      await waitDurationValues('duration controls reset to defaults', '3', '300');

      // 境界値: min blackout の下限 0 と min match の下限 1 は受理される。
      await setInputValue(minBlackoutSel, '0');
      await setInputValue(minMatchSel, '1');
      await waitDurationValues('duration boundary values accepted', '0', '1');

      // 異常値: 負値 / 下限未満 / 空文字は blur で現在値に戻る。
      await setInputValue(minBlackoutSel, '-1');
      await waitDurationValues('negative min blackout keeps draft', '-1', '1');
      await blurElement(minBlackoutSel);
      await waitDurationValues('negative min blackout reverts', '0', '1');
      await setInputValue(minMatchSel, '0');
      await waitDurationValues('zero min match keeps draft', '0', '0');
      await blurElement(minMatchSel);
      await waitDurationValues('zero min match reverts', '0', '1');
      await setInputValue(minBlackoutSel, '');
      await setInputValue(minMatchSel, '');
      await blurElement(minBlackoutSel);
      await blurElement(minMatchSel);
      await waitDurationValues('empty inputs revert', '0', '1');

      // 非既定値を入れて検知を実行し、metadata の detection_params で
      // CLI まで届いたことを検証する。
      await setInputValue(minBlackoutSel, '0.5');
      await setInputValue(minMatchSel, '60');
      await waitDurationValues('workflow option values accepted', '0.5', '60');
      await screenshot('01b-detection-params.png');
      await click('[data-testid="detection-params-toggle"]');

      await click('[data-testid="drop-confirm-button"]');
      await waitFor(
        'CompleteScreen after detect',
        async () => {
          return exec(
            "return !!document.querySelector('[data-testid=\"complete-screen\"]') && !!document.querySelector('[data-testid=\"match-row-1\"]');",
          );
        },
        120000,
      );
      await screenshot('02-detect-complete.png');

      const metadata = JSON.parse(readFileSync(metadataPath, 'utf8'));
      if (!Array.isArray(metadata.matches) || metadata.matches.length !== 1) {
        throw new Error(
          `expected exactly 1 match in metadata, got ${JSON.stringify(metadata.matches)}`,
        );
      }
      if (!Array.isArray(metadata.events) || metadata.events.length !== 2) {
        throw new Error(
          `expected 2 reused KO events in metadata, got ${JSON.stringify(metadata.events)}`,
        );
      }
      if (!Array.isArray(metadata.highlights) || metadata.highlights.length !== 2) {
        throw new Error(
          `expected 2 highlights in metadata, got ${JSON.stringify(metadata.highlights)}`,
        );
      }
      if (!metadata.indicator_layout) {
        throw new Error('metadata.indicator_layout missing after detect');
      }
      const dp = metadata.detection_params || {};
      if (dp.min_blackout_duration !== 0.5 || dp.min_match_duration !== 60) {
        throw new Error(
          `detection_params did not record GUI duration options: ${JSON.stringify(dp)}`,
        );
      }
      if ('no_audio' in dp) {
        throw new Error(
          `detection_params must omit retired no_audio: ${JSON.stringify(dp)}`,
        );
      }
      const sourceDuration = Number(metadata.source_duration);
      if (!Number.isFinite(sourceDuration) || sourceDuration <= 0) {
        throw new Error(
          `metadata.source_duration is invalid: ${metadata.source_duration}`,
        );
      }
      log(
        `detect: 1 match, ${metadata.events.length} events (indicator_status=${metadata.indicator_status}, duration=${sourceDuration}s)`,
      );

      // 2) Export all matches.
      await clickByText('全試合書き出し');
      await waitFor('ExportScreen idle', async () => {
        return exec(
          "const el = document.querySelector('[data-testid=\"export-screen\"]'); return !!el && el.dataset.phase === 'idle';",
        );
      });
      await setInputValue('input[aria-label="output directory"]', exportDir);
      await click('button[aria-label="書き出し開始"]');
      await waitFor(
        'ExportScreen completed',
        async () => {
          const state = await readScreenState('export-screen');
          if (state.phase === 'completed') return true;
          if (state.phase === 'error') {
            throw fatalError(`export failed: ${state.text}`);
          }
          return false;
        },
        60000,
      );
      await screenshot('03-export-completed.png');
      verifyVideoFile(path.join(exportDir, 'match_001.mp4'), {
        label: 'export match_001.mp4',
        width: srcWidth,
        height: srcHeight,
        minDuration: Math.max(1, sourceDuration * 0.5),
        maxDuration: sourceDuration + 1,
      });

      // 3) Minimap crop.
      await click('button[aria-label="ミニマップ切抜きへ"]');
      await waitFor('MinimapScreen idle', async () => {
        return exec(
          "const el = document.querySelector('[data-testid=\"minimap-screen\"]'); return !!el && el.dataset.phase === 'idle';",
        );
      });
      await setInputValue('input[aria-label="region x"]', '0');
      await setInputValue('input[aria-label="region y"]', '0');
      await setInputValue('input[aria-label="region width"]', '160');
      await setInputValue('input[aria-label="region height"]', '90');
      await setInputValue('input[aria-label="output directory"]', minimapDir);
      await waitFor('minimap start enabled', async () => {
        return exec(
          "const b = document.querySelector('button[aria-label=\"切抜き開始\"]'); return !!b && !b.disabled;",
        );
      });
      await click('button[aria-label="切抜き開始"]');
      await waitFor(
        'MinimapScreen completed',
        async () => {
          const state = await readScreenState('minimap-screen');
          if (state.phase === 'completed') return true;
          if (state.phase === 'error') {
            throw fatalError(`minimap failed: ${state.text}`);
          }
          return false;
        },
        60000,
      );
      await screenshot('04-minimap-completed.png');
      // MinimapScreen reloads metadata in a `finally` after the summary
      // resolves; let that settle before ClipsScreen checks the mtime.
      await new Promise((resolve) => setTimeout(resolve, 1000));
      const minimapFiles = listMp4Files(minimapDir);
      if (minimapFiles.length !== 1) {
        throw new Error(
          `expected 1 minimap mp4 in ${minimapDir}, got ${JSON.stringify(minimapFiles)}`,
        );
      }
      verifyVideoFile(path.join(minimapDir, minimapFiles[0]), {
        label: 'minimap crop',
        width: 160,
        height: 90,
        minDuration: Math.max(1, sourceDuration * 0.5),
        maxDuration: sourceDuration + 1,
      });

      // 4) Clip cut from the KO event.
      await clickByText('一覧へ');
      await waitFor('back to CompleteScreen', async () => {
        return exec(
          "return !!document.querySelector('[data-testid=\"complete-screen\"]') && !!document.querySelector('[data-testid=\"match-row-1\"]');",
        );
      });
      await click('button[aria-label="クリップ切り抜き"]');
      await waitFor('ClipsScreen candidate ready', async () => {
        return exec(
          "const b = document.querySelector('[data-testid=\"clips-cut-1\"]'); return !!b && !b.disabled;",
        );
      });
      await screenshot('05-clips-ready.png');
      // #1137: 設定項目の help が実バイナリで hover / Tab focus の両方で開き、
      // Escape で閉じることを確かめる。
      const hasGapHelp = await exec(
        "return !!document.querySelector('[data-testid=\"clips-gap-help-trigger\"]');",
      );
      if (hasGapHelp) {
        throw new Error('clips-gap-help-trigger should be hidden when highlights exist');
      }
      const preHelpSelector = '[data-testid="clips-pre-help-popover"]';
      const preHelpReadable = async () =>
        exec(
          `const p = document.querySelector('${preHelpSelector}');
           return !!p && p.textContent.includes('既定は 10 秒');`,
        );
      await hoverElement('[data-testid="clips-pre-help-trigger"]');
      await waitFor('help popover on hover', preHelpReadable);
      await screenshot('05b-clips-help-hover.png');
      await moveMouseAway();
      await waitFor('help popover closed after hover ends', async () =>
        exec(`return !document.querySelector('${preHelpSelector}');`),
      );
      let tabbedToHelp = false;
      for (let i = 0; i < 60; i += 1) {
        await pressKey('\uE004');
        const active = await exec(
          "return document.activeElement && document.activeElement.getAttribute('data-testid') || '';",
        );
        if (active === 'clips-pre-help-trigger') {
          tabbedToHelp = true;
          break;
        }
      }
      if (!tabbedToHelp) {
        throw new Error('could not reach clips-pre-help-trigger by Tab');
      }
      await waitFor('help popover on keyboard focus', preHelpReadable);
      await pressKey('\uE00C');
      await waitFor('help popover closed by Escape', async () =>
        exec(`return !document.querySelector('${preHelpSelector}');`),
      );
      await click('[data-testid="clips-cut-1"]');
      await waitFor(
        'ClipsScreen result',
        async () => {
          const state = await readScreenState('clips-screen', 'clips-result');
          if (state.status === 'complete' && state.extra) return true;
          if (state.status === 'error') {
            const err = await readScreenState('clips-screen', 'clips-error');
            throw fatalError(`clips failed: ${err.extra || err.text}`);
          }
          return false;
        },
        60000,
      );
      const clipsState = await readScreenState('clips-screen', 'clips-result');
      if (!/成功 1/.test(clipsState.extra) || !/失敗 0/.test(clipsState.extra)) {
        throw new Error(`unexpected clips result: ${clipsState.extra}`);
      }
      await screenshot('06-clips-completed.png');
      const clipsDir = path.join(metadataDir, 'clips');
      const clipFiles = listMp4Files(clipsDir);
      if (clipFiles.length !== 1) {
        throw new Error(
          `expected 1 clip mp4 in ${clipsDir}, got ${JSON.stringify(clipFiles)}`,
        );
      }
      // ClipsScreen uses the default pre/post margins (10s each); the CLI
      // clamps the clip to the match span. Derive the expected duration from
      // the fixture so `--fixture` can override the synthetic default.
      const event = metadata.events[0];
      const clipStart = Math.max(0, Number(event.timestamp) - 10);
      const clipEnd = Math.min(sourceDuration, Number(event.end) + 10);
      const expectedClipDuration = clipEnd - clipStart;
      verifyVideoFile(path.join(clipsDir, clipFiles[0]), {
        label: 'KO clip',
        width: srcWidth,
        height: srcHeight,
        minDuration: Math.max(0.5, expectedClipDuration - 2),
        maxDuration: expectedClipDuration + 5,
      });

      // 5) Batch top-N cut: one clip per highlight scene (score order).
      // Clear the single-clip output under the run-owned clips dir first so the
      // batch run starts from a clean directory and verifies its own outputs.
      for (const clipFile of clipFiles) {
        rmSync(path.join(clipsDir, clipFile));
      }
      await setInputValue('[data-testid="clips-top"]', '2');
      await waitFor('top-N cut enabled', async () => {
        return exec(
          "const b = document.querySelector('[data-testid=\"clips-cut-top\"]'); return !!b && !b.disabled && b.textContent.includes('2');",
        );
      });
      await screenshot('07-clips-top-ready.png');
      await click('[data-testid="clips-cut-top"]');
      await waitFor(
        'ClipsScreen top-N result',
        async () => {
          const state = await readScreenState('clips-screen', 'clips-result');
          if (
            state.status === 'complete' &&
            /成功 2/.test(state.extra) &&
            /失敗 0/.test(state.extra)
          ) {
            return true;
          }
          if (state.status === 'error') {
            const err = await readScreenState('clips-screen', 'clips-error');
            throw fatalError(`clips top-N failed: ${err.extra || err.text}`);
          }
          return false;
        },
        60000,
      );
      await screenshot('08-clips-top-completed.png');
      const topClipFiles = listMp4Files(clipsDir);
      if (topClipFiles.length !== 2) {
        throw new Error(
          `expected 2 top-N clip mp4s in ${clipsDir}, got ${JSON.stringify(topClipFiles)}`,
        );
      }
      if (
        !topClipFiles[0].startsWith('clip_001_') ||
        !topClipFiles[1].startsWith('clip_002_')
      ) {
        throw new Error(
          `top-N clips are not numbered by score rank: ${JSON.stringify(topClipFiles)}`,
        );
      }
      for (const [i, topClipFile] of topClipFiles.entries()) {
        verifyVideoFile(path.join(clipsDir, topClipFile), {
          label: `top-N clip ${i + 1}`,
          width: srcWidth,
          height: srcHeight,
          minDuration: 1,
          maxDuration: sourceDuration + 1,
        });
      }
      // 6) #1228 Digest + h264 resolution/fps options + overwrite retry.
      const readDigestControls = async () =>
        JSON.parse(
          await exec(
            `const codec = document.querySelector('[data-testid="clips-codec"]');
             const res = document.querySelector('[data-testid="clips-resolution"]');
             const fps = document.querySelector('[data-testid="clips-fps"]');
             return JSON.stringify({
               codec: codec?.value ?? null,
               resValue: res?.value ?? null,
               resDisabled: res?.disabled ?? null,
               fpsValue: fps?.value ?? null,
               fpsDisabled: fps?.disabled ?? null,
               verticalNote: !!document.querySelector('[data-testid="clips-vertical-note"]'),
               copyNote: !!document.querySelector('[data-testid="clips-copy-note"]'),
             });`,
          ),
        );
      const initialControls = await readDigestControls();
      if (
        initialControls.codec !== 'copy' ||
        initialControls.resDisabled !== true ||
        initialControls.resValue !== 'original' ||
        initialControls.fpsDisabled !== true ||
        initialControls.fpsValue !== 'original' ||
        !initialControls.copyNote ||
        initialControls.verticalNote
      ) {
        throw new Error(`unexpected initial video controls: ${JSON.stringify(initialControls)}`);
      }
      await setInputValue('[data-testid="clips-codec"]', 'h264');
      await waitFor('video options enabled on h264', async () => {
        const c = await readDigestControls();
        return c.resDisabled === false && c.fpsDisabled === false && !c.copyNote;
      });
      await setInputValue('[data-testid="clips-resolution"]', '1080x1920');
      await setInputValue('[data-testid="clips-fps"]', '30');
      await waitFor('vertical note shown for 1080x1920', async () => {
        const c = await readDigestControls();
        return c.resValue === '1080x1920' && c.fpsValue === '30' && c.verticalNote;
      });
      // Toggle copy -> disabled + original, then back to h264 -> restored.
      await setInputValue('[data-testid="clips-codec"]', 'copy');
      await waitFor('video options disabled on copy', async () => {
        const c = await readDigestControls();
        return c.resDisabled === true && c.resValue === 'original' && c.fpsDisabled === true && c.fpsValue === 'original' && !c.verticalNote;
      });
      await setInputValue('[data-testid="clips-codec"]', 'h264');
      await waitFor('video options restored on h264', async () => {
        const c = await readDigestControls();
        return c.resValue === '1080x1920' && c.fpsValue === '30' && c.verticalNote;
      });

      // Invalid topText must disable digest button too.
      await setInputValue('[data-testid="clips-top"]', '0');
      await waitFor('digest button disabled on topError', async () =>
        exec(
          "const b = document.querySelector('[data-testid=\"clips-cut-digest\"]'); return !!document.querySelector('[data-testid=\"clips-top-error\"]') && !!b && b.disabled;",
        ),
      );
      await setInputValue('[data-testid="clips-top"]', '2');
      await waitFor('digest button re-enabled for top 2', async () =>
        exec(
          "const b = document.querySelector('[data-testid=\"clips-cut-digest\"]'); return !!b && !b.disabled;",
        ),
      );

      for (const topFile of topClipFiles) {
        rmSync(path.join(clipsDir, topFile));
      }
      await setInputValue('[data-testid="clips-digest-order"]', 'chronological');
      await click('[data-testid="clips-cut-digest"]');
      await waitFor(
        'ClipsScreen digest result',
        async () => {
          const state = await readScreenState('clips-screen', 'clips-result');
          if (
            state.status === 'complete' &&
            /成功 1/.test(state.extra) &&
            /失敗 0/.test(state.extra) &&
            state.extra.includes('digest.mp4')
          ) {
            return true;
          }
          if (state.status === 'error') {
            const err = await readScreenState('clips-screen', 'clips-error');
            throw fatalError(`clips digest failed: ${err.extra || err.text}`);
          }
          return false;
        },
        120000,
      );
      await screenshot('09-clips-digest-completed.png');
      const digestFiles = listMp4Files(clipsDir);
      if (digestFiles.length !== 1 || digestFiles[0] !== 'digest.mp4') {
        throw new Error(`expected only digest.mp4 in ${clipsDir}, got ${JSON.stringify(digestFiles)}`);
      }
      const leftoverPartials = readdirSync(clipsDir).filter((n) =>
        n.startsWith('.allaganeye-part.'),
      );
      if (leftoverPartials.length > 0) {
        throw new Error(`leftover temp files in ${clipsDir}: ${JSON.stringify(leftoverPartials)}`);
      }
      const digestPath = path.join(clipsDir, 'digest.mp4');
      const expectedDigestTotal = metadata.events.reduce((sum, ev) => {
        const s = Math.max(0, Number(ev.timestamp) - 10);
        const e = Math.min(sourceDuration, Number(ev.end) + 10);
        return sum + Math.max(0, e - s);
      }, 0);
      const digestDurationBounds = {
        minDuration: Math.max(2, expectedDigestTotal * 0.75),
        maxDuration: expectedDigestTotal + 10,
      };
      if (Number(metadata.source_fps) <= 30) {
        log(`digest fps note: source_fps=${metadata.source_fps} <= 30, so fps=30 filter is intentionally omitted on this fixture`);
      }
      verifyVideoFile(digestPath, {
        label: 'digest 1080x1920',
        codec: 'h264',
        width: 1080,
        height: 1920,
        maxFps: 30,
        ...digestDurationBounds,
      });

      // Overwrite retry on existing digest.mp4.
      const beforeOverwrite = statSync(digestPath, { bigint: true });
      await click('[data-testid="clips-cut-digest"]');
      await waitFor('overwrite retry button for existing digest', async () =>
        exec("return !!document.querySelector('[data-testid=\"clips-overwrite-retry\"]');"),
      );
      await click('[data-testid="clips-overwrite-retry"]');
      await waitFor(
        'ClipsScreen digest overwrite retry result',
        async () => {
          const state = await readScreenState('clips-screen', 'clips-result');
          if (
            state.status === 'complete' &&
            /成功 1/.test(state.extra) &&
            /失敗 0/.test(state.extra) &&
            state.extra.includes('digest.mp4')
          ) {
            return true;
          }
          if (state.status === 'error') {
            const err = await readScreenState('clips-screen', 'clips-error');
            throw fatalError(`clips digest overwrite failed: ${err.extra || err.text}`);
          }
          return false;
        },
        120000,
      );
      const afterOverwrite = statSync(digestPath, { bigint: true });
      if (
        afterOverwrite.ino === beforeOverwrite.ino &&
        afterOverwrite.mtimeNs === beforeOverwrite.mtimeNs
      ) {
        throw new Error(`digest.mp4 was not replaced by overwrite retry: ${digestPath}`);
      }
      const leftoverAfterOverwrite = readdirSync(clipsDir).filter((n) =>
        n.startsWith('.allaganeye-part.'),
      );
      if (leftoverAfterOverwrite.length > 0) {
        throw new Error(
          `leftover temp files after overwrite retry in ${clipsDir}: ${JSON.stringify(leftoverAfterOverwrite)}`,
        );
      }
      verifyVideoFile(digestPath, {
        label: 'digest 1080x1920 overwrite',
        codec: 'h264',
        width: 1080,
        height: 1920,
        maxFps: 30,
        ...digestDurationBounds,
      });
      const digestState = await readScreenState('clips-screen', 'clips-result');
      log(
        `OK (workflow: detect -> export -> minimap -> clips single + top 2 + digest 1080x1920 + overwrite; ${digestState.extra.replace(/\s+/g, ' ').trim()})`,
      );
    } catch (err) {
      let body = '';
      try {
        body = await exec(
          'return (document.body && document.body.innerText ? document.body.innerText : "").slice(0, 1200);',
        );
      } catch {
        // Best effort diagnostics.
      }
      const message = err && err.message ? err.message : String(err);
      throw new Error(body ? `${message}\n--- page text ---\n${body}` : message);
    }
  }

  await waitFor('tauri-driver /status', async () => {
    const response = await fetch(`${base}/status`, {
      signal: AbortSignal.timeout(2000),
    });
    if (!response.ok) return false;
    const json = await response.json();
    return Boolean(json.value && json.value.ready);
  }, 15000);

  // Do not send `browserName`: tauri-driver maps `tauri:options` into the
  // native WebKitGTK capability; an unknown browserName fails to match.
  const session = await request('POST', '/session', {
    capabilities: {
      alwaysMatch: {
        'tauri:options': { application: appBin },
      },
    },
  });
  sessionId = session.sessionId;
  log(`session: ${sessionId} (${session.capabilities?.browserName ?? 'unknown'})`);

  await waitFor('DropScreen ready', async () => {
    const state = await exec(
      "return [document.readyState, !!document.querySelector('[data-testid=\"drop-screen\"]')].join('|');",
    );
    return state === 'complete|true';
  });
  const pageTitle = await exec('return document.title;');
  if (pageTitle !== 'Allagan Eye') {
    throw new Error(`unexpected title: ${pageTitle}`);
  }
  if (workflowMode) {
    await runWorkflow();
    return;
  }
  await screenshot('01-drop.png');

  // 1) Browse dialog seam -> real probe_video -> selected card.
  await exec(
    'const [p] = arguments; window.__ALLAGANEYE_E2E_OPEN_DIALOG__ = async () => p;',
    [fixture],
  );
  await click('[data-testid="browse-button"]');
  await assertSelectedCard('dialog seam');
  await screenshot('02-selected.png');

  await click('[data-testid="drop-cancel-button"]');
  await waitFor('back to idle after cancel', async () => {
    const phase = await exec(
      "return document.querySelector('[data-testid=\"drop-screen\"]')?.getAttribute('data-phase');",
    );
    return phase === 'idle';
  });

  // 2) Drag-drop seam -> real probe_video -> selected card.
  await waitFor('drag seam installed', async () => {
    const kind = await exec(
      'return typeof window.__ALLAGANEYE_E2E_EMIT_DRAG__;',
    );
    return kind === 'function';
  });
  await exec(
    "const [p] = arguments; window.__ALLAGANEYE_E2E_EMIT_DRAG__({ type: 'drop', paths: [p], position: { x: 0, y: 0 } });",
    [fixture],
  );
  await assertSelectedCard('drag seam');
  await screenshot('03-dnd-selected.png');

  log('OK (drop screen + dialog seam + drag seam + probe_video)');
}

try {
  await main();
} catch (err) {
  fail(err && err.stack ? err.stack : String(err));
  if (driverLog) {
    console.error('[gui-e2e] tauri-driver log tail:');
    console.error(driverLog.slice(-4000));
  }
  process.exitCode = 1;
} finally {
  if (sessionId && driverBase) {
    try {
      await fetch(`${driverBase}/session/${sessionId}`, {
        method: 'DELETE',
        signal: AbortSignal.timeout(5000),
      });
    } catch {
      // Best effort; the driver group is killed below anyway.
    }
  }
  await terminateDriver();
}
