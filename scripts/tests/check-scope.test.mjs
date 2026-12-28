import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as scope from '../check-scope.mjs';

const require = createRequire(import.meta.url);
const prChecklist = require('../../.github/scripts/check-pr-checklist.js');

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-scope.mjs');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-scope-'));
  try { return fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function git(repo, ...args) {
  return execFileSync('git', args, { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
}

function initRepo(dir) {
  git(dir, 'init');
  git(dir, 'config', 'user.email', 'test@example.com');
  git(dir, 'config', 'user.name', 'Test');
  fs.mkdirSync(path.join(dir, 'docs'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'docs/a.md'), 'init\n', 'utf8');
  git(dir, 'add', '.');
  git(dir, 'commit', '-m', 'init');
  return dir;
}

function runCli(args, cwd = REPO_ROOT) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], { cwd, encoding: 'utf8' });
}

test('classifyPath covers all scopes and rejects unknown paths', () => {
  const expected = [
    ['allaganeye/cli.py', null],
    ['crates/allaganeye-core/src/lib.rs', 'l1-cli'],
    ['Cargo.toml', 'l1-cli'],
    ['Cargo.lock', 'l1-cli'],
    ['tests/test_a.py', 'l1-cli'],
    ['schemas/metadata.schema.json', 'l1-cli'],
    ['gui/src/App.tsx', 'l2a-gui'],
    ['gui/src-tauri/src/lib.rs', 'l2a-gui'],
    ['gui/scripts/mutation.mjs', 'l2a-gui'],
    ['gui/package.json', 'l2a-gui'],
    ['obs-plugin/data/manifest.json', 'obs-plugin'],
    ['obs-plugin/scripts/Setup-Obs33Deps.ps1', 'obs-plugin'],
    ['obs-plugin/src/plugin-main.cpp', 'obs-plugin'],
    ['scripts/check-scope.mjs', 'l2b-installer'],
    ['.github/workflows/ci.yml', 'l2-ci'],
    ['.github/scripts/check-pr-checklist.js', 'l2-ci'],
    ['.github/dependabot.yml', 'l2-ci'],
    ['.rumdl.toml', 'l2-ci'],
    ['.github/ISSUE_TEMPLATE/bug.md', 'l2-workflow'],
    ['.github/pull_request_template.md', 'l2-workflow'],
    ['.agents/skills/review-pr/SKILL.md', 'l2-workflow'],
    ['.vscode/settings.json', 'l2-workflow'],
    ['.gitignore', 'l2-workflow'],
    ['.gitattributes', 'l2-workflow'],
    ['docs/cli-spec.md', 'l2-docs'],
    ['functions/downloads/[[path]].js', 'l2-docs'],
    ['image/01-drop.png', 'l2-docs'],
    ['AGENTS.md', 'l2-docs'],
    ['README.md', 'l2-docs'],
    ['CHANGELOG.md', 'l2-docs'],
    ['LICENSE', 'l2-docs'],
    ['pyproject.toml', null],
    ['constraints.txt', null],
    ['./docs/cli-spec.md', 'l2-docs'],
    ['docs\\cli-spec.md', 'l2-docs'],
    ['unknown-dir/file.txt', null],
  ];
  for (const [p, s] of expected) assert.equal(scope.classifyPath(p), s, p);
});

test('isExcludedFromSizeCount stays synced with check-pr-checklist.js', () => {
  const samples = [
    'tests/test_x.py',
    'gui/src/App.test.tsx',
    'gui/src/foo.spec.ts',
    'gui/src/test-setup.ts',
    'gui/src-tauri/tests/it.rs',
    'crates/allaganeye-core/tests/gate_g2_areamap.rs',
    'scripts/tests/check-scope.test.mjs',
    '.github/scripts/check-pr-checklist.test.js',
    'gui/mutation-baseline.json',
    'gui/mutator.accepted.json',
    'image/screenshot-manifest.json',
    'allaganeye/metadata_types.py',
    'gui/src/types/metadata.generated.ts',
    'gui/src/types/tauri-bindings.generated.ts',
    'Cargo.lock',
    'docs/superpowers/plans/p.md',
    'docs/archive/a.md',
    'docs/audits/a.md',
    'scripts/check-scope.mjs',
    'crates/allaganeye-core/src/lib.rs',
    'gui/src/App.tsx',
    'docs/cli-spec.md',
  ];
  for (const p of samples) {
    assert.equal(scope.isExcludedFromSizeCount(p), prChecklist.isExcludedFromSizeCount(p), p);
  }
  assert.equal(scope.isExcludedFromSizeCount('allaganeye/metadata_types.py'), false);
  assert.equal(prChecklist.isExcludedFromSizeCount('allaganeye/metadata_types.py'), false);
});

test('parseNumstatZ handles normal, binary, rename, deletion, and excluded entries', () => {
  const numstat = [
    '10\t2\tscripts/a.mjs',
    '-\t-\timage/x.png',
    '5\t0\tscripts/tests/a.test.mjs',
    '3\t1\tdeleted.md',
    '7\t0\t',
    'docs/old.md',
    'scripts/new.mjs',
    '',
  ].join('\0');
  const res = scope.parseNumstatZ(numstat, { deletedPaths: new Set(['deleted.md']) });
  assert.deepEqual(res.scopePaths, ['scripts/a.mjs', 'image/x.png', 'scripts/tests/a.test.mjs', 'deleted.md', 'docs/old.md', 'scripts/new.mjs']);
  assert.equal(res.effectiveFiles, 3);
  assert.equal(res.effectiveAddedLines, 17);
});

test('checkChangeSize and checkScopeCreep enforce thresholds and unknown paths', () => {
  assert.equal(scope.checkChangeSize(30, 1000).flagged, false);
  assert.equal(scope.checkChangeSize(31, 0).flagged, true);
  assert.equal(scope.checkChangeSize(1, 1001).flagged, true);
  assert.equal(scope.checkScopeCreep([]).flagged, false);
  assert.equal(scope.checkScopeCreep(['docs/a.md', 'docs/b.md']).flagged, false);
  assert.equal(scope.checkScopeCreep(['docs/a.md', 'scripts/a.mjs']).flagged, true);
  assert.equal(scope.checkScopeCreep(['docs/a.md', 'scripts/a.mjs'], { allowMultiScope: true }).flagged, false);
  assert.equal(scope.checkScopeCreep(['unknown/x.txt'], { allowMultiScope: true }).flagged, true);
});

test('CLI staged, --base, --allow-multi-scope, --allow-large, rename, and invalid args', () => {
  withTempDir((dir) => {
    initRepo(dir);
    git(dir, 'checkout', '-b', 'feat');
    fs.mkdirSync(path.join(dir, 'scripts'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'scripts/x.mjs'), 'a\nb\nc\n', 'utf8');
    fs.writeFileSync(path.join(dir, 'docs/a.md'), 'changed\n', 'utf8');
    git(dir, 'add', '.');

    assert.equal(runCli(['--repo-root', dir]).status, 1);
    assert.equal(runCli(['--repo-root', dir, '--allow-multi-scope']).status, 0);
    assert.equal(runCli(['--repo-root', dir, '--allow-multi-scope', '--max-lines', '2']).status, 1);
    assert.equal(runCli(['--repo-root', dir, '--allow-multi-scope', '--max-lines', '2', '--allow-large']).status, 0);

    git(dir, 'commit', '-m', 'multi');
    assert.equal(runCli(['--repo-root', dir, '--base', 'master']).status === 1 || runCli(['--repo-root', dir, '--base', 'main']).status === 1, true);
    const baseBranch = git(dir, 'branch', '--list').includes('main') ? 'main' : 'master';
    const baseOk = runCli(['--repo-root', dir, '--base', baseBranch, '--allow-multi-scope']);
    assert.equal(baseOk.status, 0, baseOk.stderr);
    assert.match(baseOk.stdout, /effective_files=2, effective_added_lines=4/);

    assert.equal(runCli(['--repo-root', dir, '--base', baseBranch, 'docs/a.md']).status, 2);
    assert.equal(runCli(['--repo-root', dir, '--base', '--bad']).status, 2);
    assert.equal(runCli(['--repo-root', dir, '--max-files', '0']).status, 2);
    assert.equal(runCli(['--repo-root', dir, '--max-lines', 'abc']).status, 2);
  });
});

test('all tracked files in real repository have a known scope', () => {
  const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: REPO_ROOT, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 })
    .split('\0')
    .filter(Boolean);
  const unknown = tracked.filter((p) => scope.classifyPath(p) === null);
  assert.deepEqual(unknown, []);
});
