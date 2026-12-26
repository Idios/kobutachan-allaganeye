import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCHEMA_PATH = path.join(REPO_ROOT, 'schemas', 'cleanup-output.schema.json');
const GH_STUB_SRC = path.join(REPO_ROOT, 'tests', 'hooks', '_gh_stub.sh');
const CLEANUP_SCHEMA = JSON.parse(fs.readFileSync(SCHEMA_PATH, 'utf8'));

function whichExecutable(cmd, envPath = process.env.PATH ?? '', platform = process.platform) {
  const exts = platform === 'win32'
    ? (process.env.PATHEXT ?? '.EXE;.CMD;.BAT;.COM').split(';').filter(Boolean)
    : [''];
  for (const dir of envPath.split(path.delimiter)) {
    if (!dir) continue;
    for (const ext of exts) {
      const candidate = path.join(dir, platform === 'win32' && !cmd.includes('.') ? `${cmd}${ext}` : cmd);
      try {
        const st = fs.statSync(candidate);
        if (!st.isFile()) continue;
        if (platform !== 'win32') fs.accessSync(candidate, fs.constants.X_OK);
        return candidate;
      } catch {
        continue;
      }
    }
  }
  return null;
}

function defaultRealpath(p) {
  try {
    return typeof fs.realpathSync.native === 'function' ? fs.realpathSync.native(p) : fs.realpathSync(p);
  } catch {
    return path.resolve(p);
  }
}

function resolveBash({
  platform = process.platform,
  which = (cmd) => whichExecutable(cmd, process.env.PATH ?? '', platform),
  isFile = (p) => {
    try {
      return fs.statSync(p).isFile();
    } catch {
      return false;
    }
  },
  realpath = defaultRealpath,
} = {}) {
  if (platform !== 'win32') return which('bash');
  const candidates = [];
  const gitExe = which('git');
  if (gitExe !== null) {
    const resolved = realpath(gitExe);
    const root = path.win32.dirname(path.win32.dirname(resolved));
    candidates.push(
      path.win32.join(root, 'bin', 'bash.exe'),
      path.win32.join(root, 'usr', 'bin', 'bash.exe'),
    );
  }
  candidates.push(
    'C:\\Program Files\\Git\\bin\\bash.exe',
    'C:\\Program Files (x86)\\Git\\bin\\bash.exe',
  );
  for (const cand of candidates) {
    if (isFile(cand)) return cand;
  }
  return null;
}

const BASH_EXE = resolveBash();

function matchesType(value, expectedType) {
  if (expectedType === 'object') return value !== null && typeof value === 'object' && !Array.isArray(value);
  if (expectedType === 'string') return typeof value === 'string';
  if (expectedType === 'boolean') return typeof value === 'boolean';
  if (expectedType === 'integer') return typeof value === 'number' && Number.isInteger(value);
  return false;
}

function validateBranch(evt, branch) {
  if (branch.type && !matchesType(evt, branch.type)) return [`expected type ${branch.type}`];
  const errors = [];
  for (const req of branch.required ?? []) {
    if (!Object.hasOwn(evt, req)) errors.push(`missing required property '${req}'`);
  }
  const props = branch.properties ?? {};
  if (branch.additionalProperties === false) {
    for (const key of Object.keys(evt)) {
      if (!Object.hasOwn(props, key)) errors.push(`unexpected property '${key}'`);
    }
  }
  for (const [key, spec] of Object.entries(props)) {
    if (!Object.hasOwn(evt, key)) continue;
    const val = evt[key];
    if (spec.type && !matchesType(val, spec.type)) errors.push(`${key}: expected ${spec.type}`);
    if (Object.hasOwn(spec, 'const') && val !== spec.const) errors.push(`${key}: expected const ${JSON.stringify(spec.const)}`);
    if (Array.isArray(spec.enum) && !spec.enum.includes(val)) errors.push(`${key}: expected one of ${JSON.stringify(spec.enum)}`);
  }
  return errors;
}

function assertValidNdjson(events) {
  assert.ok(Array.isArray(CLEANUP_SCHEMA.oneOf) && CLEANUP_SCHEMA.oneOf.length > 0);
  for (let i = 0; i < events.length; i += 1) {
    const evt = events[i];
    const matches = CLEANUP_SCHEMA.oneOf.filter((branch) => validateBranch(evt, branch).length === 0);
    assert.equal(matches.length, 1, `Event #${i} failed oneOf schema validation (matched=${matches.length}): ${JSON.stringify(evt)}`);
  }
}

function symlinkOrCopy(src, dst) {
  try {
    const isDir = fs.statSync(src).isDirectory();
    fs.symlinkSync(src, dst, isDir ? 'dir' : 'file');
  } catch {
    fs.cpSync(src, dst, { recursive: true });
  }
}

function git(repo, args, env = undefined) {
  return execFileSync('git', args, {
    cwd: repo,
    env: env ? { ...process.env, ...env } : undefined,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  }).trim();
}

function toPosixPath(filePath) {
  return filePath.split(path.sep).join('/');
}

function withTmpRepo(fn) {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-hooks-'));
  try {
    const repo = path.join(base, 'repo');
    fs.mkdirSync(repo, { recursive: true });
    git(repo, ['init', '-q', '-b', 'develop-0.2.0']);
    fs.writeFileSync(path.join(repo, 'README.md'), 'test\n', 'utf8');
    git(repo, ['add', '.']);
    git(repo, ['-c', 'user.email=t@t.invalid', '-c', 'user.name=t', 'commit', '-qm', 'init']);
    symlinkOrCopy(path.join(REPO_ROOT, 'scripts'), path.join(repo, 'scripts'));
    fn(repo, base);
  } finally {
    fs.rmSync(base, { recursive: true, force: true });
  }
}

function makeClaudeBranch(repo, slug, { merged, ageSeconds, name = null }) {
  const branch = name ?? `claude/${slug}`;
  git(repo, ['checkout', '-q', '-b', branch]);
  fs.writeFileSync(path.join(repo, `${slug}.txt`), 'x', 'utf8');
  git(repo, ['add', '--', `${slug}.txt`]);
  const forgedTs = Math.floor(Date.now() / 1000) - ageSeconds;
  git(
    repo,
    ['-c', 'user.email=t@t.invalid', '-c', 'user.name=t', 'commit', '-qm', `work ${slug}`],
    {
      GIT_COMMITTER_DATE: `@${forgedTs} +0000`,
      GIT_AUTHOR_DATE: `@${forgedTs} +0000`,
    },
  );
  git(repo, ['checkout', '-q', 'develop-0.2.0']);
  if (merged) {
    git(
      repo,
      ['-c', 'user.email=t@t.invalid', '-c', 'user.name=t', 'merge', '-q', '--no-ff', branch, '-m', `merge ${branch}`],
    );
  }
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.2.0', 'HEAD']);
  return branch;
}

function installGhStub(repo, response, exitCode = 0) {
  const binDir = path.join(repo, 'bin');
  fs.mkdirSync(binDir, { recursive: true });
  const ghTarget = path.join(binDir, 'gh');
  fs.copyFileSync(GH_STUB_SRC, ghTarget);
  fs.chmodSync(ghTarget, 0o755);
  return {
    GH_STUB_RESPONSE: response,
    GH_STUB_EXIT: String(exitCode),
    PATH: `${binDir}${path.delimiter}${process.env.PATH ?? ''}`,
  };
}

function runHook(repo, scriptRel, args = [], extraEnv = {}) {
  const scriptPosix = toPosixPath(path.join(repo, ...scriptRel.split('/')));
  const env = { ...process.env };
  if (Object.hasOwn(extraEnv, 'PATH')) {
    for (const key of Object.keys(env)) {
      if (key.toUpperCase() === 'PATH') delete env[key];
    }
  }
  Object.assign(env, extraEnv);
  const proc = spawnSync(BASH_EXE, [scriptPosix, ...args], {
    cwd: repo,
    env,
    encoding: 'utf8',
    timeout: 30_000,
  });
  const ndjson = [];
  for (const rawLine of (proc.stdout ?? '').split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || !line.startsWith('{')) continue;
    try {
      const parsed = JSON.parse(line);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) ndjson.push(parsed);
    } catch {
      continue;
    }
  }
  return {
    stdout: proc.stdout ?? '',
    stderr: proc.stderr ?? '',
    exitCode: proc.status ?? -1,
    ndjson,
  };
}

function ofEvent(events, evtName) {
  return events.filter((e) => e.event === evtName);
}

function revParse(repo, ref) {
  return git(repo, ['rev-parse', ref]);
}

function dirHasGh(dir) {
  for (const name of ['gh', 'gh.exe', 'gh.cmd', 'gh.bat']) {
    const p = path.join(dir, name);
    try {
      const st = fs.statSync(p);
      if (!st.isFile()) continue;
      if (process.platform !== 'win32') fs.accessSync(p, fs.constants.X_OK);
      return true;
    } catch {
      continue;
    }
  }
  return false;
}

function withBash(fn) {
  return (t) => {
    if (BASH_EXE === null) {
      t.skip('no usable bash found (Git Bash required on Windows, #875)');
      return;
    }
    fn(t);
  };
}

// ---------- Scaffold & resolver tests ----------

test('tmp_repo has .git dir and cleanup scripts', () => withTmpRepo((repo) => {
  assert.ok(fs.statSync(path.join(repo, '.git')).isDirectory());
  assert.ok(fs.existsSync(path.join(repo, 'scripts', 'cleanup-claude-branches.sh')));
  assert.ok(fs.existsSync(path.join(repo, 'scripts', 'format-cleanup-log.sh')));
}));

test('cleanup schema loads with expected draft and rejects invalid events', () => {
  assert.ok(CLEANUP_SCHEMA.$id.endsWith('cleanup-output.schema.json'));
  assert.equal(CLEANUP_SCHEMA.$schema, 'https://json-schema.org/draft/2020-12/schema');
  assert.throws(() => assertValidNdjson([{ event: 'unknown', script: 'cleanup-claude-branches' }]));
  assert.throws(() => assertValidNdjson([{ event: 'start', script: 'cleanup-claude-branches', apply: false }]));
  assert.throws(() => assertValidNdjson([{ event: 'start', script: 'cleanup-claude-branches', apply: false, repo_root: '/x', extra: 1 }]));
  assert.throws(() => assertValidNdjson([{ event: 'summary', script: 'cleanup-claude-branches', apply: true, total: '0' }]));
});

test('makeClaudeBranch and dry-run cleanup smoke', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scaffold-test', { merged: true, ageSeconds: 86400 * 2 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh');
  assert.equal(result.exitCode, 0, result.stderr);
})));

test('format-cleanup-log smoke formats cleanup NDJSON', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'fmt-smoke', { merged: true, ageSeconds: 86400 * 2 });
  const cleanup = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assert.equal(cleanup.exitCode, 0, cleanup.stderr);
  const fmt = spawnSync(
    BASH_EXE,
    [toPosixPath(path.join(repo, 'scripts', 'format-cleanup-log.sh'))],
    { input: cleanup.stdout, cwd: repo, encoding: 'utf8', timeout: 30_000 },
  );
  assert.equal(fmt.status, 0, fmt.stderr);
  assert.ok(fmt.stdout.includes('[cleanup-claude-branches] deleted claude/fmt-smoke'), fmt.stdout);
  assert.ok(fmt.stdout.includes('[cleanup-claude-branches] summary:'), fmt.stdout);
})));

test('resolved bash is not the WindowsApps WSL launcher', withBash(() => {
  assert.equal(BASH_EXE.toLowerCase().includes('windowsapps'), false, BASH_EXE);
}));

for (const wslShim of [
  'C:\\Users\\u\\AppData\\Local\\Microsoft\\WindowsApps\\bash.exe',
  'C:\\Windows\\System32\\bash.exe',
]) {
  test(`resolver rejects WSL-only environment: ${wslShim}`, () => {
    const resolved = resolveBash({
      platform: 'win32',
      which: (cmd) => (cmd === 'bash' ? wslShim : null),
      isFile: () => false,
    });
    assert.equal(resolved, null);
  });
}

test('resolver derives Git Bash from git.exe root', () => {
  const injected = resolveBash({
    platform: 'win32',
    which: (cmd) => (cmd === 'git' ? 'D:\\Tools\\Git\\cmd\\git.exe' : null),
    isFile: (cand) => cand === 'D:\\Tools\\Git\\bin\\bash.exe',
    realpath: (p) => p,
  });
  assert.equal(injected, 'D:\\Tools\\Git\\bin\\bash.exe');

  if (process.platform === 'win32') {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-git-bash-'));
    try {
      const gitExe = path.join(tmp, 'Git', 'cmd', 'git.exe');
      const derivedBash = path.join(tmp, 'Git', 'bin', 'bash.exe');
      fs.mkdirSync(path.dirname(gitExe), { recursive: true });
      fs.mkdirSync(path.dirname(derivedBash), { recursive: true });
      fs.writeFileSync(gitExe, '', 'utf8');
      fs.writeFileSync(derivedBash, '', 'utf8');
      const resolved = resolveBash({
        platform: 'win32',
        which: (cmd) => (cmd === 'git' ? gitExe : null),
      });
      assert.ok(resolved !== null);
      assert.equal(defaultRealpath(resolved), defaultRealpath(derivedBash));
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  }
});

// ---------- Cleanup scenarios 1-17 ----------

test('scenario 1: merged old inactive branch deleted on --apply', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario1', { merged: true, ageSeconds: 86400 * 2 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === 'claude/scenario1'), result.stdout);
})));

test('scenario 1b: merged old inactive branch emits would_delete on dry-run', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario1b', { merged: true, ageSeconds: 86400 * 2 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh');
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'would_delete').some((e) => e.name === 'claude/scenario1b'), result.stdout);
})));

test('scenario 2: not merged branch is kept', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario2', { merged: false, ageSeconds: 86400 * 2 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario2' && e.reason === 'not-merged'),
    result.stdout,
  );
})));

test('scenario 3: branch referenced by active worktree is kept', withBash(() => withTmpRepo((repo, base) => {
  const branch = makeClaudeBranch(repo, 'scenario3', { merged: true, ageSeconds: 86400 * 2 });
  const wtDir = path.join(base, 'scenario3-wt');
  git(repo, ['worktree', 'add', '-q', wtDir, branch]);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === branch && e.reason === 'active'),
    result.stdout,
  );
})));

test('scenario 4: branch inside 24h cooldown is kept', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario4', { merged: true, ageSeconds: 600 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario4' && e.reason === 'cooldown'),
    result.stdout,
  );
})));

test('scenario 5: non-claude branch is deleted when safe', withBash(() => withTmpRepo((repo) => {
  const branch = makeClaudeBranch(repo, 'p2a', { merged: true, ageSeconds: 86400 * 2, name: '1067-example-slug' });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === branch), result.stdout);
})));

for (const name of ['123', 'true', '001']) {
  test(`numeric-looking branch name stays JSON string: ${name}`, withBash(() => withTmpRepo((repo) => {
    makeClaudeBranch(repo, 'p2num', { merged: true, ageSeconds: 86400 * 2, name });
    const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
    assertValidNdjson(result.ndjson);
    assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === name), result.stdout);
    assert.ok(result.stdout.includes(`"name":"${name}"`), result.stdout);
  })));
}

for (const protectedName of ['main', 'master', 'develop', 'develop-9.9.9']) {
  test(`protected branch is never listed: ${protectedName}`, withBash(() => withTmpRepo((repo) => {
    makeClaudeBranch(repo, 'p2prot', { merged: true, ageSeconds: 86400 * 2, name: protectedName });
    const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
    assertValidNdjson(result.ndjson);
    assert.equal(result.ndjson.some((e) => e.name === protectedName), false, result.stdout);
    assert.equal(result.ndjson.at(-1).total, 0);
  })));
}

test('summary counts match emitted events', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 's-a', { merged: true, ageSeconds: 86400 * 2 });
  makeClaudeBranch(repo, 's-b', { merged: false, ageSeconds: 86400 * 2 });
  makeClaudeBranch(repo, 's-c', { merged: true, ageSeconds: 600 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  const summaries = ofEvent(result.ndjson, 'summary');
  assert.equal(summaries.length, 1);
  assert.equal(summaries[0].script, 'cleanup-claude-branches');
  assert.equal(summaries[0].apply, true);
  assert.equal(summaries[0].total, 3);
  assert.equal(summaries[0].deleted, 1);
  assert.equal(summaries[0].kept, 2);
  assert.equal(result.ndjson.at(-1).event, 'summary');
})));

test('empty branch list emits zero summary', withBash(() => withTmpRepo((repo) => {
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  const summaries = ofEvent(result.ndjson, 'summary');
  assert.equal(summaries.length, 1);
  assert.equal(summaries[0].total, 0);
})));

test('scenario 6: merged to newer origin/develop-0.3.0 is deleted', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario6', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.3.0', 'HEAD']);
  git(repo, ['update-ref', '-d', 'refs/remotes/origin/develop-0.2.0']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === 'claude/scenario6'), result.stdout);
})));

test('scenario 7: no develop or main remote refs keeps branch', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario7', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', '-d', 'refs/remotes/origin/develop-0.2.0']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario7' && e.reason === 'not-merged'),
    result.stdout,
  );
})));

test('scenario 8: latest origin/develop-* selected among multiple', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario8', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.2.0', 'HEAD^1']);
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.3.0', 'HEAD']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === 'claude/scenario8'), result.stdout);
})));

test('scenario 9: merged only to stale older develop is kept', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario9', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.3.0', 'HEAD^1']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario9' && e.reason === 'not-merged'),
    result.stdout,
  );
})));

test('scenario 10: merged to origin/main but not latest develop is deleted', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario10', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', 'refs/remotes/origin/main', 'HEAD']);
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.2.0', 'HEAD^1']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === 'claude/scenario10'), result.stdout);
})));

test('scenario 11: version sort selects develop-0.10.0 over develop-0.9.0', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario11', { merged: true, ageSeconds: 86400 * 2 });
  git(repo, ['update-ref', '-d', 'refs/remotes/origin/develop-0.2.0']);
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.9.0', 'HEAD^1']);
  git(repo, ['update-ref', 'refs/remotes/origin/develop-0.10.0', 'HEAD']);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply']);
  assertValidNdjson(result.ndjson);
  assert.ok(ofEvent(result.ndjson, 'deleted').some((e) => e.name === 'claude/scenario11'), result.stdout);
})));

test('scenario 12: squash-merged branch via gh OID match is deleted', withBash(() => withTmpRepo((repo) => {
  const branch = makeClaudeBranch(repo, 'scenario12', { merged: false, ageSeconds: 86400 * 2 });
  const env = installGhStub(repo, revParse(repo, branch));
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], env);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'deleted').some((e) => e.name === branch && e.merged_via === 'gh'),
    result.stdout,
  );
  const start = ofEvent(result.ndjson, 'start');
  assert.ok(start.length > 0 && start[0].gh_merged_lookup === 'ok', result.stdout);
})));

test('scenario 13: empty gh response does not over-delete', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario13', { merged: false, ageSeconds: 86400 * 2 });
  const env = installGhStub(repo, '');
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], env);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario13' && e.reason === 'not-merged'),
    result.stdout,
  );
})));

test('scenario 14: gh failure falls back to ancestor and reports error status', withBash(() => withTmpRepo((repo) => {
  const branch = makeClaudeBranch(repo, 'scenario14', { merged: false, ageSeconds: 86400 * 2 });
  const env = installGhStub(repo, revParse(repo, branch), 1);
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], env);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario14' && e.reason === 'not-merged'),
    result.stdout,
  );
  const start = ofEvent(result.ndjson, 'start');
  assert.ok(start.length > 0 && start[0].gh_merged_lookup === 'error', result.stdout);
})));

test('scenario 15: gh merged branch still respects cooldown', withBash(() => withTmpRepo((repo) => {
  const branch = makeClaudeBranch(repo, 'scenario15', { merged: false, ageSeconds: 600 });
  const env = installGhStub(repo, revParse(repo, branch));
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], env);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario15' && e.reason === 'cooldown'),
    result.stdout,
  );
})));

test('scenario 16: gh OID mismatch for recreated branch is kept', withBash(() => withTmpRepo((repo) => {
  makeClaudeBranch(repo, 'scenario16', { merged: false, ageSeconds: 86400 * 2 });
  const env = installGhStub(repo, revParse(repo, 'develop-0.2.0'));
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], env);
  assertValidNdjson(result.ndjson);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario16' && e.reason === 'not-merged'),
    result.stdout,
  );
})));

test('scenario 17: gh absent reports unavailable and falls back', withBash((t) => withTmpRepo((repo) => {
  const reduced = (process.env.PATH ?? '')
    .split(path.delimiter)
    .filter((d) => d && !dirHasGh(d))
    .join(path.delimiter);
  if (whichExecutable('git', reduced) === null || whichExecutable('timeout', reduced) === null) {
    t.skip('gh を git/timeout と分離できない PATH レイアウトのため skip');
    return;
  }
  makeClaudeBranch(repo, 'scenario17', { merged: false, ageSeconds: 86400 * 2 });
  const result = runHook(repo, 'scripts/cleanup-claude-branches.sh', ['--apply'], { PATH: reduced });
  assertValidNdjson(result.ndjson);
  const start = ofEvent(result.ndjson, 'start');
  assert.ok(start.length > 0 && start[0].gh_merged_lookup === 'unavailable', result.stdout);
  assert.ok(
    ofEvent(result.ndjson, 'kept').some((e) => e.name === 'claude/scenario17' && e.reason === 'not-merged'),
    result.stdout,
  );
})));
