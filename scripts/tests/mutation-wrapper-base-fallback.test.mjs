import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const WRAPPER = path.join(REPO_ROOT, 'gui', 'scripts', 'mutation.mjs');
const TEXT_FILE = /\.(ts|tsx|js|jsx|mjs|cjs|json|css|html|md|txt|yml|yaml|svg)$/;
const SEMVER_LIKE = /^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/;
const INPUT_FILES = ['mutator.accepted.json', 'scripts/mutation.mjs'];

function sha256(input) {
  return crypto.createHash('sha256').update(input).digest('hex');
}

function git(repo, ...args) {
  const user = ['-c', 'user.email=test@example.com', '-c', 'user.name=test'];
  return execFileSync('git', [...user, ...args], {
    cwd: repo,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  }).trim();
}

function writeLf(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content.replace(/\r\n/g, '\n'), 'utf8');
}

function digest(filePath, relPath = null) {
  let raw = fs.readFileSync(filePath);
  if (TEXT_FILE.test(path.basename(filePath))) {
    const text = raw.toString('utf8').replace(/\r\n/g, '\n');
    if (relPath === 'package.json' || relPath === 'package-lock.json') {
      let parsed = null;
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = null;
      }
      if (parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed)) {
        if (typeof parsed.version === 'string' && SEMVER_LIKE.test(parsed.version)) {
          parsed.version = '<semver>';
        }
        if (relPath === 'package-lock.json') {
          const rootPkg = parsed.packages?.[''];
          if (rootPkg && typeof rootPkg === 'object' && typeof rootPkg.version === 'string' && SEMVER_LIKE.test(rootPkg.version)) {
            rootPkg.version = '<semver>';
          }
        }
        raw = Buffer.from(JSON.stringify(parsed), 'utf8');
      } else {
        raw = Buffer.from(text, 'utf8');
      }
    } else {
      raw = Buffer.from(text, 'utf8');
    }
  }
  return sha256(raw);
}

function listFilesRecursive(dir) {
  const out = [];
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...listFilesRecursive(full));
    else if (entry.isFile()) out.push(full);
  }
  return out;
}

function collectEntries(gui) {
  const files = listFilesRecursive(path.join(gui, 'src'));
  for (const name of INPUT_FILES) {
    const candidate = path.join(gui, ...name.split('/'));
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
      files.push(candidate);
    }
  }
  const entries = files
    .sort()
    .map((filePath) => {
      const rel = path.relative(gui, filePath).split(path.sep).join('/');
      return { path: rel, sha256: digest(filePath, rel) };
    });
  const extra = path.join(path.dirname(gui), 'schemas', 'extra.json');
  if (fs.existsSync(extra) && fs.statSync(extra).isFile()) {
    entries.push({ path: '../schemas/extra.json', sha256: digest(extra, '../schemas/extra.json') });
  }
  return entries;
}

function writeState(gui, head) {
  const entries = collectEntries(gui);
  const sources = {
    count: entries.filter((e) => e.path.startsWith('src/')).length,
    hash: sha256(Buffer.from(entries.map((e) => e.sha256).join('\n'), 'utf8')),
  };
  const config = { hash: sha256(Buffer.alloc(0)) };
  const baseline = {
    schemaVersion: 2,
    completedAt: '2026-11-28T00:00:00.000Z',
    head,
    mode: 'incremental',
    status: 0,
    sources,
    config,
    entries,
    fullRun: null,
    carriedFrom: null,
  };
  writeLf(path.join(gui, 'mutation-baseline.json'), `${JSON.stringify(baseline, null, 2)}\n`);
  const marker = {
    version: 2,
    completedAt: '2026-11-28T00:00:00.000Z',
    head,
    status: 0,
    totals: { mutants: entries.length },
    sources,
    config,
    entries,
  };
  writeLf(path.join(gui, '.mutator', 'full-run.json'), `${JSON.stringify(marker, null, 2)}\n`);
}

function runWrapper(gui, repo, { env = {}, args = [] } = {}) {
  return spawnSync(process.execPath, [path.join(gui, 'scripts', 'mutation.mjs'), ...args], {
    cwd: repo,
    env: { ...process.env, ...env },
    encoding: 'utf8',
  });
}

function runPlan(gui, repo, opts = {}) {
  const res = runWrapper(gui, repo, { ...opts, args: [...(opts.args ?? []), '--plan'] });
  assert.equal(res.status, 0, `stdout=${res.stdout}\nstderr=${res.stderr}`);
  return res.stderr;
}

function fakeMutator(gui, { failOnGate = true } = {}) {
  const pkg = path.join(gui, 'node_modules', '@mizchi', 'mutator');
  fs.mkdirSync(pkg, { recursive: true });
  writeLf(
    path.join(pkg, 'package.json'),
    `${JSON.stringify({ name: '@mizchi/mutator', version: '0.0.0', main: 'index.js' })}\n`,
  );
  writeLf(path.join(pkg, 'index.js'), 'module.exports = {};\n');
  const gateExit = failOnGate ? 2 : 0;
  writeLf(
    path.join(pkg, 'cli.js'),
    [
      "const fs=require('fs');const path=require('path');",
      'const argv=process.argv.slice(2);',
      "const gate=argv.includes('--fail-on-survived');",
      "try{fs.mkdirSync('.mutator',{recursive:true});",
      "fs.appendFileSync(path.join('.mutator','invocations.log'),argv.join(' ')+'\\n');",
      "fs.writeFileSync(path.join('.mutator','snapshot.json'),JSON.stringify({rows:[['k',0,0,0,'Survived']]}));}catch(e){}",
      `process.exit(gate?${gateExit}:0);`,
      '',
    ].join('\n'),
  );
}

function withGui(fn) {
  const repo = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-mut-wrap-'));
  try {
    const gui = path.join(repo, 'gui');
    fs.mkdirSync(path.join(gui, 'src'), { recursive: true });
    fs.mkdirSync(path.join(gui, 'scripts'), { recursive: true });
    fs.copyFileSync(WRAPPER, path.join(gui, 'scripts', 'mutation.mjs'));
    writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 1;\n');
    git(repo, 'init', '-b', 'main');
    git(repo, 'add', '-A');
    git(repo, 'commit', '-m', 'A');
    fn(gui, repo);
  } finally {
    fs.rmSync(repo, { recursive: true, force: true });
  }
}

function initPackageManifests(gui, version = '0.3.2') {
  const repo = path.dirname(gui);
  writeLf(
    path.join(gui, 'package.json'),
    `${JSON.stringify({
      name: 'allaganeye-gui',
      version,
      dependencies: { react: '19.0.0' },
      devDependencies: { vitest: '5.1.1' },
    }, null, 2)}\n`,
  );
  writeLf(
    path.join(gui, 'package-lock.json'),
    `${JSON.stringify({
      name: 'allaganeye-gui',
      version,
      lockfileVersion: 3,
      packages: {
        '': {
          name: 'allaganeye-gui',
          version,
          dependencies: { react: '19.0.0' },
          devDependencies: { vitest: '5.1.1' },
        },
      },
    }, null, 2)}\n`,
  );
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'add package manifests');
  fakeMutator(gui, { failOnGate: false });
  const initRes = runWrapper(gui, repo);
  assert.equal(initRes.status, 0, initRes.stderr);
  return git(repo, 'rev-parse', 'HEAD');
}

function makeManifestsWithVersion(gui, version) {
  writeLf(
    path.join(gui, 'package.json'),
    `${JSON.stringify({
      name: 'allaganeye-gui',
      version,
      dependencies: { react: '19.0.0' },
      devDependencies: { vitest: '5.1.1' },
    }, null, 2)}\n`,
  );
  writeLf(
    path.join(gui, 'package-lock.json'),
    `${JSON.stringify({
      name: 'allaganeye-gui',
      version,
      lockfileVersion: 3,
      packages: {
        '': {
          name: 'allaganeye-gui',
          version,
          dependencies: { react: '19.0.0' },
          devDependencies: { vitest: '5.1.1' },
        },
      },
    }, null, 2)}\n`,
  );
}

test('identical tree certifies after history loss', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  const ancestor = spawnSync('git', ['merge-base', '--is-ancestor', measured, 'HEAD'], { cwd: repo });
  assert.equal(ancestor.status, 1);
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes('since=HEAD'));
  assert.ok(plan.includes('squash merge'));
}));

test('changed tree still falls back to full', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('履歴にない'));
}));

test('in-history base is used as is', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  writeLf(path.join(gui, 'src', 'b.ts'), 'export const b = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'B');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes(`since=${measured}`));
}));

test('missing commit object certifies when tree matches', () => withGui((gui, repo) => {
  writeState(gui, '0'.repeat(40));
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes('since=HEAD'));
  assert.ok(plan.includes('手元に無い'));
}));

test('added source still falls back to full', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  writeLf(path.join(gui, 'src', 'b.ts'), 'export const b = 1;\n');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('履歴にない'));
}));

test('single changed entry among unchanged forces full', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 3;\n');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
}));

test('squash base found for committed changes', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes(`since=${squash}`));
  assert.ok(plan.includes('"--fail-on-survived"'));
}));

test('full mode gates when base determinable', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  writeLf(path.join(gui, 'src', 'b.ts'), 'export const b = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes(`"--since","${measured}"`));
  assert.ok(plan.includes('"--fail-on-survived"'));
}));

test('full mode without base records reason', () => withGui((gui, repo) => {
  const plan = runPlan(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('ゲート'));
  assert.ok(plan.includes('基準'));
  assert.equal(plan.includes('"--fail-on-survived"'), false);
}));

test('squash with unmeasured source addition falls back to full', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  writeLf(path.join(gui, 'src', 'b.ts'), 'export const b = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'squashed+added');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
}));

test('full mode uses merge-base gate when ancestor adds unmeasured source', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  writeLf(path.join(gui, 'src', 'b.ts'), 'export const b = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'squashed+added');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes(`gate=${squash}`));
  assert.ok(plan.includes('gateSource=merge-base-fallback'));
  assert.ok(plan.includes(`"--since","${squash}","--fail-on-survived"`));
}));

test('full mode with ledger but no base blocks fail-closed', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 9;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('gate=blocked'));
  assert.ok(plan.includes('reason=ref_missing'));
  assert.ok(plan.includes('MUTATION_ALLOW_UNGATED=1'));
  assert.equal(plan.includes('"--fail-on-survived"'), false);

  fakeMutator(gui, { failOnGate: false });
  const before = fs.readFileSync(path.join(gui, 'mutation-baseline.json'));
  const result = runWrapper(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.equal(result.status, 2);
  assert.ok(result.stderr.includes('MUTATION_ALLOW_UNGATED=1'));
  assert.equal(fs.existsSync(path.join(gui, '.mutator', 'invocations.log')), false);
  assert.deepEqual(fs.readFileSync(path.join(gui, 'mutation-baseline.json')), before);
}));

test('corrupt ledger entries does not crash full mode', () => withGui((gui, repo) => {
  const a = git(repo, 'rev-parse', 'HEAD');
  writeLf(
    path.join(gui, 'mutation-baseline.json'),
    `${JSON.stringify({
      schemaVersion: 2,
      completedAt: '2026-12-09T00:00:00.000Z',
      head: a,
      mode: 'incremental',
      status: 0,
      entries: {},
    })}\n`,
  );
  const plan = runPlan(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('gate=blocked'));
  assert.ok(plan.includes('reason=corrupt_ledger'));
  assert.ok(plan.includes('ゲート') && plan.includes('基準'));
}));

test('full mode gate failure does not write ledger', () => withGui((gui, repo) => {
  fakeMutator(gui);
  const a = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, a);
  const before = fs.readFileSync(path.join(gui, 'mutation-baseline.json'));
  const result = runWrapper(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.equal(result.status, 2, result.stderr);
  assert.deepEqual(fs.readFileSync(path.join(gui, 'mutation-baseline.json')), before);
}));

test('full mode gate success updates ledger as full', () => withGui((gui, repo) => {
  fakeMutator(gui, { failOnGate: false });
  const a = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, a);
  const result = runWrapper(gui, repo, { env: { MUTATION_FULL: '1' } });
  assert.equal(result.status, 0, result.stderr);
  const baseline = JSON.parse(fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8'));
  assert.equal(baseline.mode, 'full');
  const inv = fs.readFileSync(path.join(gui, '.mutator', 'invocations.log'), 'utf8').replace(/\r?\n$/, '').split(/\r?\n/);
  assert.equal(inv.length, 2);
  assert.ok(inv[0].includes('--fail-on-survived'));
  assert.equal(inv[1].includes('--fail-on-survived'), false);
  assert.equal(inv[1].includes('--since'), false);
}));

test('full mode with reporter does not write ledger', () => withGui((gui, repo) => {
  fakeMutator(gui, { failOnGate: false });
  const a = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, a);
  const before = fs.readFileSync(path.join(gui, 'mutation-baseline.json'));
  const result = runWrapper(gui, repo, { env: { MUTATION_FULL: '1' }, args: ['--reporter', 'agent'] });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(fs.readFileSync(path.join(gui, 'mutation-baseline.json')), before);
  const inv = fs.readFileSync(path.join(gui, '.mutator', 'invocations.log'), 'utf8').replace(/\r?\n$/, '').split(/\r?\n/);
  assert.equal(inv.length, 1);
  assert.equal(inv[0].includes('--fail-on-survived'), false);
}));

test('squash base with parent-relative entry', () => withGui((gui, repo) => {
  writeLf(path.join(repo, 'schemas', 'extra.json'), '{"x":1}\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'schema');
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes(`since=${squash}`));
  assert.ok(plan.includes('"--fail-on-survived"'));
}));

test('deleted source is tolerated', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  fs.unlinkSync(path.join(gui, 'src', 'a.ts'));
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes('since=HEAD'));
}));

const SUBCOMMAND_CASES = [
  ['accept', ['accept', 'src/a.ts:1:1', '--reason', 'probe']],
  ['select-tests', ['select-tests']],
  ['init-skill', ['init-skill']],
  ['help', ['--help']],
  ['version', ['--version']],
];

for (const [id, args] of SUBCOMMAND_CASES) {
  for (const [modeLabel, env] of [['diff', {}], ['full', { MUTATION_FULL: '1' }]]) {
    test(`informational passes through without managed flags: ${id} (${modeLabel})`, () => withGui((gui, repo) => {
      const measured = git(repo, 'rev-parse', 'HEAD');
      writeState(gui, measured);
      const plan = runPlan(gui, repo, { env, args });
      assert.ok(plan.includes('runs=[[]]'));
      assert.ok(plan.includes('certify=false'));
      if (modeLabel === 'diff') assert.ok(plan.includes('mode=incremental'));
    }));
  }
}

test('accept via wrapper passes through and keeps ledger and marker', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  fakeMutator(gui);
  const ledgerBefore = fs.readFileSync(path.join(gui, 'mutation-baseline.json'));
  const markerBefore = fs.readFileSync(path.join(gui, '.mutator', 'full-run.json'));
  const result = runWrapper(gui, repo, { args: ['accept', 'src/a.ts:1:1', '--reason', 'probe'] });
  assert.equal(result.status, 0, result.stderr);
  const lines = fs.readFileSync(path.join(gui, '.mutator', 'invocations.log'), 'utf8').split(/\r?\n/).filter(Boolean);
  assert.equal(lines.length, 1);
  assert.ok(lines[0].startsWith('accept '));
  assert.equal(lines[0].includes('--since'), false);
  assert.equal(lines[0].includes('--fail-on-survived'), false);
  assert.deepEqual(fs.readFileSync(path.join(gui, 'mutation-baseline.json')), ledgerBefore);
  assert.deepEqual(fs.readFileSync(path.join(gui, '.mutator', 'full-run.json')), markerBefore);
}));

test('rebase onto advanced develop gates branch changes before full', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'advanced-develop');
  writeLf(path.join(gui, 'src', 'other.ts'), 'export const other = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'develop advanced');
  const developTip = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', developTip);

  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 42;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'branch edit after rebase');

  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes(`gate=${developTip}`));
  assert.ok(plan.includes('gateSource=merge-base-fallback'));
  assert.ok(plan.includes(`"--since","${developTip}","--fail-on-survived"`));

  fakeMutator(gui, { failOnGate: true });
  const before = fs.readFileSync(path.join(gui, 'mutation-baseline.json'));
  const failed = runWrapper(gui, repo);
  assert.equal(failed.status, 2);
  assert.deepEqual(fs.readFileSync(path.join(gui, 'mutation-baseline.json')), before);
  const invFail = fs.readFileSync(path.join(gui, '.mutator', 'invocations.log'), 'utf8').replace(/\r?\n$/, '').split(/\r?\n/);
  assert.equal(invFail.length, 1);
  assert.ok(invFail[0].includes('--fail-on-survived'));

  fs.unlinkSync(path.join(gui, '.mutator', 'invocations.log'));
  fakeMutator(gui, { failOnGate: false });
  const passed = runWrapper(gui, repo);
  assert.equal(passed.status, 0, passed.stderr);
  const baseline = JSON.parse(fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8'));
  assert.equal(baseline.mode, 'full');
  assert.equal(baseline.gate.applied, true);
  assert.equal(baseline.gate.base, developTip);
  assert.equal(baseline.gate.source, 'merge-base-fallback');
  assert.ok(typeof baseline.gate.notice === 'string' && baseline.gate.notice.length > 0);
  assert.equal(baseline.gate.skippedReason, null);
}));

test('allow ungated override permits certify and records gate metadata', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 99;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'change');

  const env = { MUTATION_FULL: '1', MUTATION_ALLOW_UNGATED: '1' };
  const plan = runPlan(gui, repo, { env });
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('gate=none'));
  assert.ok(plan.includes('certify=true'));
  assert.ok(plan.includes('reason=ref_missing'));

  fakeMutator(gui, { failOnGate: false });
  const res = runWrapper(gui, repo, { env });
  assert.equal(res.status, 0, res.stderr);
  const baseline = JSON.parse(fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8'));
  assert.equal(baseline.gate.applied, false);
  assert.equal(baseline.gate.base, null);
  assert.notEqual(baseline.gate.skippedReason, null);

  const status = runWrapper(gui, repo, { args: ['--status'] });
  assert.equal(status.status, 0);
  assert.ok(status.stderr.includes('FRESH'));
  assert.ok(status.stderr.includes('ゲートなし'));
}));

test('truly initial run without state certifies and records initial gate meta', () => withGui((gui, repo) => {
  fakeMutator(gui, { failOnGate: false });
  const res = runWrapper(gui, repo);
  assert.equal(res.status, 0, res.stderr);
  const baseline = JSON.parse(fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8'));
  assert.equal(baseline.mode, 'full');
  assert.equal(baseline.gate.applied, false);
  assert.equal(baseline.gate.base, null);
  assert.ok(baseline.gate.skippedReason.includes('初回'));
}));

test('config changed forces full mode', () => withGui((gui, repo) => {
  const cfg = path.join(gui, 'mutator.config.ts');
  writeLf(cfg, 'export default { v: 1 };\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'add config');
  fakeMutator(gui, { failOnGate: false });
  const initRes = runWrapper(gui, repo);
  assert.equal(initRes.status, 0, initRes.stderr);
  const measured = git(repo, 'rev-parse', 'HEAD');

  writeLf(cfg, 'export default { v: 2 };\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'edit config');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('設定'));
  assert.ok(plan.includes(`gate=${measured}`));
  assert.ok(plan.includes('"--fail-on-survived"'));
}));

test('missing marker forces full mode in default run', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  fs.unlinkSync(path.join(gui, '.mutator', 'full-run.json'));
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes(`gate=${measured}`));
}));

test('corrupt marker forces full mode in default run', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  writeLf(path.join(gui, '.mutator', 'full-run.json'), '{broken json');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('壊れている'));
}));

test('default since tip ahead of merge-base uses merge-base', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  const squash = git(repo, 'rev-parse', 'HEAD');

  git(repo, 'checkout', '-b', 'develop-tip');
  writeLf(path.join(gui, 'src', 'other.ts'), 'export const other = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'develop moved ahead');
  const tip = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', tip);

  git(repo, 'checkout', '-b', 'feature', squash);
  writeState(gui, measured);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', 'gui/src/a.ts');
  git(repo, 'commit', '-m', 'feature change');

  assert.notEqual(squash, tip);
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes(`since=${squash}`));
  assert.equal(plan.includes(tip), false);
}));

test('base equals head guard blocks before first commit', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);
  git(repo, 'checkout', '--orphan', 'squashed');
  git(repo, 'commit', '-m', 'squashed');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 7;\n');
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('gate=blocked'));
  assert.ok(plan.includes('reason=base_equals_head'));
}));

test('dynamic default since picks latest develop and supports override', () => withGui((gui, repo) => {
  const measured = git(repo, 'rev-parse', 'HEAD');
  writeState(gui, measured);

  git(repo, 'checkout', '--orphan', 'old-dev');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 999;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'old dev');
  const oldDev = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', oldDev);

  git(repo, 'checkout', '--orphan', 'new-dev');
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 1;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'new dev 0.5.0');
  const newDev = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.5.0', newDev);

  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', '-A');
  git(repo, 'commit', '-m', 'feature on 0.5.0');

  const planAuto = runPlan(gui, repo);
  assert.ok(planAuto.includes('mode=incremental'));
  assert.ok(planAuto.includes(`since=${newDev}`));

  const planOverride = runPlan(gui, repo, { env: { MUTATION_BASE_REF: 'origin/develop-0.4.0' } });
  assert.ok(planOverride.includes('mode=full'));
  assert.ok(planOverride.includes('gate=blocked'));
  assert.ok(planOverride.includes('reason=no_common_ancestor'));
  assert.ok(planOverride.includes('origin/develop-0.4.0'));
}));

test('package version semver bump preserves FRESH and incremental', () => withGui((gui, repo) => {
  initPackageManifests(gui, '0.3.2');
  makeManifestsWithVersion(gui, '0.4.0');
  git(repo, 'add', 'gui/package.json', 'gui/package-lock.json');
  git(repo, 'commit', '-m', 'bump version to 0.4.0');

  const status = runWrapper(gui, repo, { args: ['--status'] });
  assert.equal(status.status, 0, status.stderr);
  assert.ok(status.stderr.includes('FRESH'));
  assert.ok(runPlan(gui, repo).includes('mode=incremental'));
}));

test('package dependencies change forces full mode', () => withGui((gui, repo) => {
  const measured = initPackageManifests(gui, '0.3.2');
  writeLf(
    path.join(gui, 'package.json'),
    `${JSON.stringify({
      name: 'allaganeye-gui',
      version: '0.3.2',
      dependencies: { react: '19.1.0' },
      devDependencies: { vitest: '5.1.1' },
      overrides: { minimatch: '11.0.10' },
    }, null, 2)}\n`,
  );
  git(repo, 'add', 'gui/package.json');
  git(repo, 'commit', '-m', 'update dependency');

  const status = runWrapper(gui, repo, { args: ['--status'] });
  assert.equal(status.status, 1);
  assert.ok(status.stderr.includes('STALE'));
  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=full'));
  assert.ok(plan.includes('設定'));
  assert.ok(plan.includes(`gate=${measured}`));
}));

const INVALID_PACKAGE_PAYLOADS = [
  ['empty-version', `${JSON.stringify({ name: 'allaganeye-gui', version: '', dependencies: { react: '19.0.0' }, devDependencies: { vitest: '5.1.1' } }, null, 2)}\n`],
  ['missing-version', `${JSON.stringify({ name: 'allaganeye-gui', dependencies: { react: '19.0.0' }, devDependencies: { vitest: '5.1.1' } }, null, 2)}\n`],
  ['invalid-json', '{"name": "allaganeye-gui", "version": \n'],
];

for (const [id, payload] of INVALID_PACKAGE_PAYLOADS) {
  test(`package non-semver or invalid JSON forces full mode: ${id}`, () => withGui((gui, repo) => {
    initPackageManifests(gui, '0.3.2');
    writeLf(path.join(gui, 'package.json'), payload);
    git(repo, 'add', 'gui/package.json');
    git(repo, 'commit', '-m', 'break package version');

    const status = runWrapper(gui, repo, { args: ['--status'] });
    assert.equal(status.status, 1);
    assert.ok(status.stderr.includes('STALE'));
    const plan = runPlan(gui, repo);
    assert.ok(plan.includes('mode=full'));
    assert.ok(plan.includes('設定'));
  }));
}

test('package version semver bump works in commitContentMatches', () => withGui((gui, repo) => {
  initPackageManifests(gui, '0.3.2');
  const savedBaseline = fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8');
  const savedMarker = fs.readFileSync(path.join(gui, '.mutator', 'full-run.json'), 'utf8');

  git(repo, 'checkout', '--orphan', 'squashed-040');
  makeManifestsWithVersion(gui, '0.4.0');
  git(repo, 'add', 'gui/src/a.ts', 'gui/scripts/mutation.mjs', 'gui/package.json', 'gui/package-lock.json');
  git(repo, 'commit', '-m', 'squashed with 0.4.0');
  const squash = git(repo, 'rev-parse', 'HEAD');
  git(repo, 'update-ref', 'refs/remotes/origin/develop-0.4.0', squash);

  writeLf(path.join(gui, 'mutation-baseline.json'), savedBaseline);
  writeLf(path.join(gui, '.mutator', 'full-run.json'), savedMarker);
  writeLf(path.join(gui, 'src', 'a.ts'), 'export const a = 2;\n');
  git(repo, 'add', 'gui/src/a.ts');
  git(repo, 'commit', '-m', 'feature change');

  const plan = runPlan(gui, repo);
  assert.ok(plan.includes('mode=incremental'));
  assert.ok(plan.includes(`since=${squash}`));
}));

test('package manifest digest matches wrapper baseline', () => withGui((gui) => {
  initPackageManifests(gui, '0.3.2');
  const baseline = JSON.parse(fs.readFileSync(path.join(gui, 'mutation-baseline.json'), 'utf8'));
  const byPath = new Map(baseline.entries.map((entry) => [entry.path, entry.sha256]));
  assert.equal(byPath.get('package.json'), digest(path.join(gui, 'package.json'), 'package.json'));
  assert.equal(byPath.get('package-lock.json'), digest(path.join(gui, 'package-lock.json'), 'package-lock.json'));
}));
