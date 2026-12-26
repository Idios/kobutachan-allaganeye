import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  ALLOWED_ROOT_DOTFILES,
  BANNED_ROOT_SCRIPT_EXTS,
  GuardStructureError,
  findViolations,
  listTrackedFiles,
  validateAllowlist,
} from '../check-root-dotfiles.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-root-dotfiles.mjs');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-rd-'));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function git(repo, ...args) {
  return execFileSync('git', args, { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
}

function initCleanRepo(dir) {
  const repo = path.join(dir, 'repo');
  fs.mkdirSync(path.join(repo, 'scripts'), { recursive: true });
  fs.mkdirSync(path.join(repo, '.github', 'workflows'), { recursive: true });
  git(repo, 'init');
  git(repo, 'config', 'user.email', 'test@example.com');
  git(repo, 'config', 'user.name', 'Test User');
  fs.writeFileSync(path.join(repo, '.gitattributes'), '* text=auto\n', 'utf8');
  fs.writeFileSync(path.join(repo, '.gitignore'), '/.fix*.py\n/.tmp*\n', 'utf8');
  fs.writeFileSync(path.join(repo, '.rumdl.toml'), '[global]\n', 'utf8');
  fs.writeFileSync(path.join(repo, 'README.md'), '# Sample\n', 'utf8');
  fs.writeFileSync(path.join(repo, 'scripts', 'tool.mjs'), 'console.log("ok");\n', 'utf8');
  fs.writeFileSync(path.join(repo, '.github', 'workflows', 'ci.yml'), 'name: CI\n', 'utf8');
  git(repo, 'add', '.gitattributes', '.gitignore', '.rumdl.toml', 'README.md', 'scripts/tool.mjs', '.github/workflows/ci.yml');
  git(repo, 'commit', '-m', 'initial commit');
  return repo;
}

function runChecker(repo) {
  return spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', repo], { encoding: 'utf8' });
}

test('allowlist has expected three files with non-empty reasons', () => {
  assert.deepEqual(new Set(Object.keys(ALLOWED_ROOT_DOTFILES)), new Set(['.gitattributes', '.gitignore', '.rumdl.toml']));
  assert.ok(!Object.hasOwn(ALLOWED_ROOT_DOTFILES, '.shellcheckignore'));
  for (const reason of Object.values(ALLOWED_ROOT_DOTFILES)) {
    assert.ok(typeof reason === 'string' && reason.trim().length > 0);
  }
  for (const ext of ['.py', '.sh', '.ps1', '.mjs', '.js']) {
    assert.ok(BANNED_ROOT_SCRIPT_EXTS.has(ext));
  }
  assert.throws(() => validateAllowlist({ '.gitignore': '   ' }), GuardStructureError);
});

test('findViolations negative, positive, and deduplication cases', () => {
  for (const files of [
    ['.gitattributes', '.gitignore', '.rumdl.toml'],
    ['README.md', 'AGENTS.md', 'Cargo.toml', '_config.yml', 'LICENSE'],
    ['.github/workflows/ci.yml', 'scripts/check-root-dotfiles.mjs', 'gui/scripts/mutation.mjs', '.github/scripts/check-pr-checklist.js'],
  ]) {
    assert.deepEqual(findViolations(files), []);
  }
  for (const bad of [
    '.fix2_issues.py', '.tmp_probe.py', '.shellcheckignore', '.markdownlint-cli2.yaml',
    '.env', '.secret', 'tmp_fix.py', 'scratch.sh', 'helper.ps1', 'quick.mjs', 'run.js',
    'TMP_FIX.PY', 'SCRATCH.SH',
  ]) {
    const violations = findViolations(['.gitattributes', '.gitignore', '.rumdl.toml', bad]);
    assert.equal(violations.length, 1, bad);
    assert.equal(violations[0].path, bad);
  }
  const dedup = findViolations(['.tmp_probe.py', '.tmp_probe.py']);
  assert.equal(dedup.length, 1);
  assert.equal(dedup[0].path, '.tmp_probe.py');
});

test('CLI red proofs on real git repo: dotfile, .shellcheckignore revival, root script, subdirs', () => {
  withTempDir((dir) => {
    const repo = initCleanRepo(dir);
    assert.equal(runChecker(repo).status, 0);

    fs.writeFileSync(path.join(repo, '.tmp_probe.py'), 'print("scratch")\n', 'utf8');
    git(repo, 'add', '-f', '.tmp_probe.py');
    let res = runChecker(repo);
    assert.equal(res.status, 1);
    assert.ok(res.stderr.includes('.tmp_probe.py'));
    git(repo, 'rm', '-f', '.tmp_probe.py');
    assert.equal(runChecker(repo).status, 0);

    fs.writeFileSync(path.join(repo, '.shellcheckignore'), '# legacy\n', 'utf8');
    git(repo, 'add', '.shellcheckignore');
    res = runChecker(repo);
    assert.equal(res.status, 1);
    assert.ok(res.stderr.includes('.shellcheckignore'));
    git(repo, 'rm', '-f', '.shellcheckignore');
    assert.equal(runChecker(repo).status, 0);

    fs.writeFileSync(path.join(repo, 'tmp_probe.py'), 'print("oops")\n', 'utf8');
    fs.writeFileSync(path.join(repo, 'scratch.sh'), '#!/bin/sh\n', 'utf8');
    git(repo, 'add', 'tmp_probe.py', 'scratch.sh');
    res = runChecker(repo);
    assert.equal(res.status, 1);
    assert.ok(res.stderr.includes('tmp_probe.py') && res.stderr.includes('scratch.sh'));
    git(repo, 'rm', '-f', 'tmp_probe.py', 'scratch.sh');
    assert.equal(runChecker(repo).status, 0);

    fs.mkdirSync(path.join(repo, '.custom'));
    fs.writeFileSync(path.join(repo, '.custom', 'helper.py'), 'x = 1\n', 'utf8');
    git(repo, 'add', '.custom/helper.py');
    assert.equal(runChecker(repo).status, 0);
  });
});

test('CLI returns exit 2 for missing, non-git, and empty git directories', () => {
  withTempDir((dir) => {
    const missing = runChecker(path.join(dir, 'does-not-exist'));
    assert.equal(missing.status, 2);
    assert.ok(missing.stderr.includes('ERROR:'));

    const plain = path.join(dir, 'plain');
    fs.mkdirSync(plain);
    const nonGit = runChecker(plain);
    assert.equal(nonGit.status, 2);
    assert.ok(nonGit.stderr.includes('ERROR:'));

    const empty = path.join(dir, 'empty');
    fs.mkdirSync(empty);
    git(empty, 'init');
    const emptyRes = runChecker(empty);
    assert.equal(emptyRes.status, 2);
    assert.ok(emptyRes.stderr.includes('ERROR:'));
  });
});

test('real repo passes, matches allowlist, and .gitignore does not block tracked root files', () => {
  const res = runChecker(REPO_ROOT);
  assert.equal(res.status, 0, res.stderr);
  const tracked = listTrackedFiles(REPO_ROOT);
  const actualDotfiles = new Set(tracked.filter((p) => !p.includes('/') && p.startsWith('.')));
  assert.deepEqual(actualDotfiles, new Set(Object.keys(ALLOWED_ROOT_DOTFILES)));

  for (const scratch of ['.fix5_prbody.py', '.tmp_probe.py']) {
    const ig = spawnSync('git', ['check-ignore', '--quiet', '--no-index', scratch], { cwd: REPO_ROOT });
    assert.equal(ig.status, 0, `.gitignore should ignore ${scratch}`);
  }
  const trackedRoot = tracked.filter((p) => !p.includes('/'));
  assert.ok(trackedRoot.length > 0);
  for (const name of trackedRoot) {
    const ig = spawnSync('git', ['check-ignore', '--quiet', '--no-index', name], { cwd: REPO_ROOT });
    assert.equal(ig.status, 1, `.gitignore must not match tracked root file ${name}`);
  }
});
