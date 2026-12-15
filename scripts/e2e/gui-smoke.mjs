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

import { spawn } from 'node:child_process';
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import net from 'node:net';
import path from 'node:path';

const appBin = process.env.AE_E2E_APP_BIN;
const fixture = process.env.AE_E2E_FIXTURE;
const artifactDir = process.env.AE_E2E_ARTIFACT_DIR || '';
const pidFile = process.env.AE_E2E_PID_FILE || '';

function log(message) {
  console.log(`[gui-e2e] ${message}`);
}

function fail(message) {
  console.error(`[gui-e2e] ERROR: ${message}`);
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
