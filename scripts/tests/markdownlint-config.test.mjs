import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { parseToml } from '../check-version-consistency.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const RUMDL_CONFIG = path.join(REPO_ROOT, '.rumdl.toml');
const LEGACY_CONFIG = path.join(REPO_ROOT, '.markdownlint-cli2.yaml');
const LOCAL_SCRIPT = path.join(REPO_ROOT, 'scripts', 'check-markdownlint.sh');
const WORKFLOW_DIR = path.join(REPO_ROOT, '.github', 'workflows');
const MARKDOWNLINT_WF = path.join(WORKFLOW_DIR, 'markdownlint.yml');

const EXPECTED_RUMDL_VERSION = '0.4.2';
const EXPECTED_LINUX_X64_SHA256 = '7aca5b15811abc34ce1a235d73b0936900a37dd09b639604f874f7d350610a92';

function stripComment(line) {
  let quote = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quote !== null) {
      if (ch === '\\' && quote === '"') i += 1;
      else if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === '#' && (i === 0 || /\s/.test(line[i - 1]))) {
      return line.slice(0, i);
    }
  }
  return line;
}

test('rumdl config exists as valid TOML and legacy config is removed', () => {
  assert.ok(fs.statSync(RUMDL_CONFIG).isFile(), '.rumdl.toml が存在しない');
  assert.equal(fs.existsSync(LEGACY_CONFIG), false, '旧 .markdownlint-cli2.yaml が残っている');
  const parsed = parseToml(fs.readFileSync(RUMDL_CONFIG, 'utf8'));
  assert.ok(Object.hasOwn(parsed, 'global'), '.rumdl.toml に [global] セクションが無い');
});

test('rumdl version and SHA256 match between local script and CI workflow', () => {
  const scriptText = fs.readFileSync(LOCAL_SCRIPT, 'utf8');
  const wfText = fs.readFileSync(MARKDOWNLINT_WF, 'utf8');

  const localVer = /^RUMDL_VERSION="([^"]+)"/m.exec(scriptText);
  const ciVer = /^\s+RUMDL_VERSION:\s*"([^"]+)"/m.exec(wfText);
  assert.ok(localVer !== null, 'scripts/check-markdownlint.sh に RUMDL_VERSION が無い');
  assert.ok(ciVer !== null, 'markdownlint.yml に RUMDL_VERSION が無い');
  assert.equal(localVer[1], EXPECTED_RUMDL_VERSION);
  assert.equal(ciVer[1], EXPECTED_RUMDL_VERSION);

  const localSha = /Linux:x86_64[\s\S]*?expected_sha="([0-9a-f]{64})"/.exec(scriptText);
  const ciSha = /^\s+RUMDL_SHA256:\s*"([0-9a-f]{64})"/m.exec(wfText);
  assert.ok(localSha !== null, 'scripts/check-markdownlint.sh に Linux x86_64 SHA256 が無い');
  assert.ok(ciSha !== null, 'markdownlint.yml に RUMDL_SHA256 が無い');
  assert.equal(localSha[1], EXPECTED_LINUX_X64_SHA256);
  assert.equal(ciSha[1], EXPECTED_LINUX_X64_SHA256);
});

test('markdownlint workflow defines markdownlint job and has no pull_request.paths filter', () => {
  const lines = fs.readFileSync(MARKDOWNLINT_WF, 'utf8').split(/\r?\n/).map(stripComment);
  let inOn = false;
  let inPullRequest = false;
  let hasPaths = false;
  let inJobs = false;
  let hasMarkdownlintJob = false;

  for (const line of lines) {
    if (!line.trim()) continue;
    if (/^on:\s*$/.test(line)) {
      inOn = true;
      inJobs = false;
      inPullRequest = false;
      continue;
    }
    if (/^jobs:\s*$/.test(line)) {
      inJobs = true;
      inOn = false;
      inPullRequest = false;
      continue;
    }
    if (!line.startsWith(' ')) {
      inOn = false;
      inJobs = false;
      inPullRequest = false;
      continue;
    }
    if (inOn) {
      if (/^  pull_request:\s*/.test(line)) {
        inPullRequest = true;
      } else if (/^  [A-Za-z0-9_-]+:/.test(line)) {
        inPullRequest = false;
      } else if (inPullRequest && /^    paths:\s*/.test(line)) {
        hasPaths = true;
      }
    }
    if (inJobs && /^  markdownlint:\s*$/.test(line)) {
      hasMarkdownlintJob = true;
    }
  }

  assert.equal(
    hasPaths,
    false,
    'markdownlint.yml の pull_request に paths filter があると required check が never-reported になる',
  );
  assert.equal(hasMarkdownlintJob, true, 'markdownlint.yml に markdownlint job が無い');
});

test('all workflows use actions/checkout@v7 exclusively', () => {
  const problems = [];
  const files = fs.readdirSync(WORKFLOW_DIR).filter((name) => name.endsWith('.yml')).sort();
  assert.ok(files.length > 0, 'no workflow files found');
  for (const name of files) {
    const wfPath = path.join(WORKFLOW_DIR, name);
    const lines = fs.readFileSync(wfPath, 'utf8').split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 1) {
      for (const match of lines[i].matchAll(/actions\/checkout@(\S+)/g)) {
        const tag = match[1];
        if (tag !== 'v7') {
          problems.push(`${path.relative(REPO_ROOT, wfPath)}:${i + 1}: actions/checkout@${tag}`);
        }
      }
    }
  }
  assert.deepEqual(problems, [], `actions/checkout@v7 以外が残っている:\n${problems.join('\n')}`);
});
