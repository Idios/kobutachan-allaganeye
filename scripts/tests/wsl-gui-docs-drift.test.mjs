import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const CI_YML = path.join(REPO_ROOT, '.github', 'workflows', 'ci.yml');
const GUI_DEV_DOC = path.join(REPO_ROOT, 'docs', 'gui-development.md');
const WSL_DOC = path.join(REPO_ROOT, 'docs', 'wsl-gui-test.md');
const E2E_SCRIPT = path.join(REPO_ROOT, 'scripts', 'wsl-gui-e2e.sh');
const CLEANUP_SCRIPT = path.join(REPO_ROOT, 'scripts', 'wsl-gui-cleanup.sh');

const PREREQUISITE_DOC_TOKENS = {
  node: 'nodejs',
  npm: 'npm',
  cargo: 'rustup',
  Xvfb: 'xvfb',
  xdpyinfo: 'x11-utils',
  'tauri-driver': 'tauri-driver',
  WebKitWebDriver: 'webkit2gtk-driver',
  ffprobe: 'ffmpeg',
};

function parseCiJobs() {
  const jobs = new Set();
  let inJobs = false;
  for (const line of fs.readFileSync(CI_YML, 'utf8').split(/\r?\n/)) {
    if (line === 'jobs:') {
      inJobs = true;
      continue;
    }
    if (!inJobs) continue;
    if (line && !line.startsWith(' ')) break;
    const match = /^  ([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (match) jobs.add(match[1]);
  }
  return jobs;
}

function parseDocCiJobs() {
  const text = fs.readFileSync(GUI_DEV_DOC, 'utf8');
  const afterHeading = text.split('## CI 構成')[1];
  assert.ok(afterHeading !== undefined, 'docs/gui-development.md に ## CI 構成 が無い');
  const section = afterHeading.split('\n## ')[0];
  const jobs = new Set();
  for (const line of section.split(/\r?\n/)) {
    const match = /^\|\s*`([^`]+)`\s*\|/.exec(line);
    if (match) jobs.add(match[1]);
  }
  return jobs;
}

function parseOptionArms(scriptPath) {
  const options = new Set();
  for (const line of fs.readFileSync(scriptPath, 'utf8').split(/\r?\n/)) {
    const arm = /^ {4}([^)\n]*)\)/.exec(line);
    if (!arm) continue;
    for (const match of arm[1].matchAll(/--[a-z][a-z-]*/g)) {
      if (match[0] !== '--help') options.add(match[0]);
    }
  }
  return options;
}

test('docs/gui-development.md CI job table and count match ci.yml', () => {
  const jobs = parseCiJobs();
  const documented = parseDocCiJobs();
  assert.ok(jobs.size > 0, 'failed to parse jobs from ci.yml');
  const missing = [...jobs].filter((j) => !documented.has(j)).sort();
  const extra = [...documented].filter((j) => !jobs.has(j)).sort();
  assert.deepEqual(
    { missing, extra },
    { missing: [], extra: [] },
    `docs/gui-development.md CI job table drifted from ci.yml: missing=${JSON.stringify(missing)} extra=${JSON.stringify(extra)}`,
  );
  const text = fs.readFileSync(GUI_DEV_DOC, 'utf8');
  assert.ok(text.includes(`${jobs.size} ジョブ`), `docs/gui-development.md should state the current CI job count (${jobs.size})`);
});

test('docs/wsl-gui-test.md documents prerequisites, options, and safety contract', () => {
  const doc = fs.readFileSync(WSL_DOC, 'utf8');
  const e2e = fs.readFileSync(E2E_SCRIPT, 'utf8');

  const match = /for cmd in ([^;]+); do/.exec(e2e);
  assert.ok(match, 'could not find `for cmd in ...; do` prerequisite list in wsl-gui-e2e.sh');
  const commands = match[1].trim().split(/\s+/).filter(Boolean);
  assert.ok(commands.length > 0, 'prerequisite command list is empty');
  for (const cmd of commands) {
    const token = PREREQUISITE_DOC_TOKENS[cmd];
    assert.ok(token !== undefined, `required command \`${cmd}\` has no docs token mapping`);
    assert.ok(doc.includes(token), `docs/wsl-gui-test.md does not document prerequisite \`${cmd}\` (expected \`${token}\`)`);
  }

  for (const [scriptPath, label] of [[E2E_SCRIPT, 'wsl-gui-e2e.sh'], [CLEANUP_SCRIPT, 'wsl-gui-cleanup.sh']]) {
    for (const option of [...parseOptionArms(scriptPath)].sort()) {
      assert.ok(doc.includes(option), `docs/wsl-gui-test.md does not document \`${option}\` from ${label}`);
    }
  }

  for (const token of [
    'AE_E2E_RUN_ID',
    'AE_E2E_WORKFLOW',
    'XDG_RUNTIME_DIR',
    '.dist-e2e-backup.',
    '.dist-e2e-active',
    'marker without backup',
    'refusing --build-cache',
    'starttime',
  ]) {
    assert.ok(doc.includes(token), `docs/wsl-gui-test.md is missing safety-contract token \`${token}\``);
  }
});
