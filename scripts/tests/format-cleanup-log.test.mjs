import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'format-cleanup-log.sh');

const SAMPLE_NDJSON = [
  '{"script":"cleanup-claude-branches","event":"start","apply":true}',
  '{"script":"cleanup-claude-branches","event":"start","apply":false}',
  '{"script":"cleanup-claude-branches","event":"deleted","name":"feat-old"}',
  '{"script":"cleanup-claude-branches","event":"kept","name":"feat-wip","reason":"not-merged"}',
  '{"script":"cleanup-claude-branches","event":"noop"}',
  '{"script":"cleanup-claude-branches","event":"error","message":"boom"}',
  '',
  'not-json',
  '{"script":"cleanup-claude-branches","event":"summary","deleted":2,"kept":1,"total":3}',
  '{"script":"cleanup-claude-branches","event":"summary","removed":4,"kept":0,"total":4}',
].join('\n') + '\n';

const EXPECTED_OUTPUT = [
  '[cleanup-claude-branches] start (apply=true)',
  '[cleanup-claude-branches] start (apply=false)',
  '[cleanup-claude-branches] deleted feat-old',
  '[cleanup-claude-branches] kept feat-wip (reason: not-merged)',
  '[cleanup-claude-branches] noop',
  '[cleanup-claude-branches] error: boom',
  '[cleanup-claude-branches] summary: 2 deleted / 1 kept / 3 total',
  '[cleanup-claude-branches] summary: 4 removed / 0 kept / 4 total',
].join('\n') + '\n';

function withTmp(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'allaganeye-fmt-log-'));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

test('format-cleanup-log.sh works via node fallback, jq (when present), and cat passthrough', () => {
  withTmp((dir) => {
    const inputFile = path.join(dir, 'cleanup.ndjson');
    fs.writeFileSync(inputFile, SAMPLE_NDJSON, 'utf8');

    // Force node-only fallback (no jq, no python3)
    const nodeOnlyBin = path.join(dir, 'node-only');
    fs.mkdirSync(nodeOnlyBin);
    fs.symlinkSync(process.execPath, path.join(nodeOnlyBin, 'node'));
    for (const mode of ['stdin', 'file']) {
      const res = spawnSync(
        '/bin/bash',
        mode === 'stdin' ? [SCRIPT_PATH] : [SCRIPT_PATH, inputFile],
        {
          input: mode === 'stdin' ? SAMPLE_NDJSON : undefined,
          env: { PATH: nodeOnlyBin },
          encoding: 'utf8',
        },
      );
      assert.equal(res.status, 0, `${mode} node: stderr=${res.stderr}`);
      assert.equal(res.stdout, EXPECTED_OUTPUT, `${mode} node`);
    }

    // Force cat-only passthrough (no jq, no node)
    const catOnlyBin = path.join(dir, 'cat-only');
    fs.mkdirSync(catOnlyBin);
    const catBin = fs.existsSync('/bin/cat') ? '/bin/cat' : '/usr/bin/cat';
    fs.symlinkSync(catBin, path.join(catOnlyBin, 'cat'));
    const passRes = spawnSync('/bin/bash', [SCRIPT_PATH, inputFile], {
      env: { PATH: catOnlyBin },
      encoding: 'utf8',
    });
    assert.equal(passRes.status, 0);
    assert.equal(passRes.stdout, SAMPLE_NDJSON);

    // Also verify jq path when jq is available
    const jqCheck = spawnSync('jq', ['--version'], { encoding: 'utf8' });
    if (jqCheck.status === 0) {
      const jqRes = spawnSync('/bin/bash', [SCRIPT_PATH, inputFile], { encoding: 'utf8' });
      assert.equal(jqRes.status, 0, jqRes.stderr);
      assert.equal(jqRes.stdout, EXPECTED_OUTPUT);
    }
  });
});
