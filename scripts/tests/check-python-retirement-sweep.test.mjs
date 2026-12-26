import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import * as guard from '../check-python-retirement-sweep.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-python-retirement-sweep.mjs');

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function cleanupDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
}

function git(cwd, args) {
  const res = spawnSync('git', args, { cwd, encoding: 'utf8' });
  assert.equal(res.status, 0, `git ${args.join(' ')} failed: ${res.stderr}`);
}

function writeAndTrack(root, rel, content) {
  const full = path.join(root, ...rel.split('/'));
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content);
  git(root, ['add', rel]);
}

function makeCleanGitRepo(root) {
  git(root, ['init']);
  writeAndTrack(root, 'AGENTS.md', '# Agents\nRust CLI と Node.js スクリプトを使う。\n');
  writeAndTrack(root, 'docs/guide.md', '# Guide\n`allaganeye detect` と `detection_params.no_audio` を説明する。\n');
  writeAndTrack(
    root,
    '.github/workflows/ci.yml',
    'name: CI\njobs:\n  guards:\n    steps:\n      # pip install を持たない\n      - uses: actions/setup-node@v4\n      - run: node scripts/check-doc-code-refs.mjs\n',
  );
  writeAndTrack(
    root,
    '.github/dependabot.yml',
    'version: 2\nupdates:\n  - package-ecosystem: "npm"\n    directory: "/gui"\n',
  );
}

function runScript(args = []) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], { encoding: 'utf8' });
}

test('clean synthetic git repo passes strict mode and ignores untracked .py', () => {
  const tmp = makeTempDir('allaganeye-py-retire-clean-');
  try {
    makeCleanGitRepo(tmp);
    fs.writeFileSync(path.join(tmp, 'untracked.py'), 'print("ignored")\n', 'utf8');
    const res = runScript(['--repo-root', tmp]);
    assert.equal(res.status, 0, `stdout=${res.stdout} stderr=${res.stderr}`);
    assert.match(res.stdout, /OK: Python 撤去 sweep 完了/);
  } finally {
    cleanupDir(tmp);
  }
});

test('red-proof injections fail strict mode (exit 1) for every category', () => {
  const cases = [
    ['tracked-py', 'scripts/legacy.py', 'print(1)\n', 'tracked-python'],
    ['tracked-pyproject', 'pyproject.toml', '[project]\nname = "x"\n', 'tracked-python'],
    ['tracked-spec', 'scripts/installer/allaganeye.spec', '# spec\n', 'tracked-python'],
    ['tracked-audio-npz', 'allaganeye/audio/fanfare.npz', 'bin', 'tracked-python'],
    ['ci-setup-python', '.github/workflows/extra.yml', 'steps:\n  - uses: actions/setup-python@v7\n', 'ci-workflow'],
    ['ci-pytest', '.github/workflows/extra.yml', 'steps:\n  - run: pytest\n', 'ci-workflow'],
    ['ci-python-cmd', '.github/workflows/extra.yml', 'steps:\n  - run: python scripts/foo.py\n', 'ci-workflow'],
    ['ci-python-versioned', '.github/workflows/extra.yml', 'steps:\n  - run: python3.11 foo.py\n', 'ci-workflow'],
    ['ci-python-exe', '.github/workflows/extra.yml', 'steps:\n  - run: python.exe foo.py\n', 'ci-workflow'],
    ['ci-python-exe-upper', '.github/workflows/extra.yml', 'steps:\n  - run: PYTHON.EXE -m venv\n', 'ci-workflow'],
    ['dependabot-pip', '.github/dependabot.yml', 'version: 2\nupdates:\n  - package-ecosystem: "pip"\n    directory: "/"\n', 'dependabot'],
    ['doc-gui-readme', 'gui/README.md', 'Run pytest here.\n', 'living-doc'],
    ['doc-pyinstaller', 'docs/guide.md', 'Build with PyInstaller.\n', 'living-doc'],
    ['doc-pytest', 'docs/guide.md', 'Run pytest here.\n', 'living-doc'],
    ['doc-ty-check', 'docs/guide.md', 'Run ty check .\n', 'living-doc'],
    ['doc-ty-check-tab', 'docs/guide.md', 'Run ty\tcheck .\n', 'living-doc'],
    ['doc-ruff-check', 'docs/guide.md', 'Run ruff  check .\n', 'living-doc'],
    ['doc-ruff-format', 'docs/guide.md', 'Run ruff format --check .\n', 'living-doc'],
    ['doc-pip-install', 'docs/guide.md', 'Run pip install -e .\n', 'living-doc'],
    ['doc-pip3-install', 'docs/guide.md', 'Run pip3 install foo\n', 'living-doc'],
    ['doc-pip-audit', 'docs/guide.md', 'Run pip-audit now.\n', 'living-doc'],
    ['doc-no-audio', 'docs/guide.md', 'Pass --no-audio flag.\n', 'living-doc'],
    ['doc-pyproject', 'docs/guide.md', 'Edit pyproject.toml directly.\n', 'living-doc'],
    ['doc-python-scripts', 'docs/guide.md', 'Run python scripts/check_scope.py\n', 'living-doc'],
    ['doc-audio-path', 'docs/guide.md', 'See allaganeye/audio/fanfare.npz\n', 'living-doc'],
    ['doc-invalid-utf8', 'docs/corrupt.md', Buffer.from([0x80, 0xff]), 'living-doc'],
  ];

  for (const [label, rel, content, expectedCategory] of cases) {
    const tmp = makeTempDir('allaganeye-py-retire-red-');
    try {
      makeCleanGitRepo(tmp);
      writeAndTrack(tmp, rel, content);
      const res = runScript(['--repo-root', tmp]);
      assert.equal(res.status, 1, `${label}: stdout=${res.stdout} stderr=${res.stderr}`);
      assert.ok(res.stderr.includes(`[${expectedCategory}]`), `${label}: stderr=${res.stderr}`);
    } finally {
      cleanupDir(tmp);
    }
  }
});

test('excluded paths, URLs, and comments do not false-positive', () => {
  const tmp = makeTempDir('allaganeye-py-retire-excl-');
  try {
    makeCleanGitRepo(tmp);
    writeAndTrack(tmp, 'CHANGELOG.md', 'Old PyInstaller and pytest notes.\n');
    writeAndTrack(tmp, 'docs/superpowers/plans/old.md', 'pyproject.toml and --no-audio.\n');
    writeAndTrack(tmp, 'docs/knowledge/process-incident-notes.md', 'setup-python incident.\n');
    writeAndTrack(tmp, 'docs/design/feasibility.md', 'Historical PyInstaller and pip install record.\n');
    writeAndTrack(tmp, 'docs/v030-baseline-audit.md', 'Historical python scripts/audit-prepare.py record.\n');
    writeAndTrack(tmp, 'docs/integrity.md', 'Portable ZIP integrity check and dirty checkout must pass.\n');
    writeAndTrack(tmp, 'docs/links.md', 'See https://example.com/pyproject.toml/pytest\n');
    writeAndTrack(
      tmp,
      '.github/workflows/comments.yml',
      'name: Commented\njobs:\n  a:\n    steps:\n      # actions/setup-python pytest python3\n      - run: echo ok # ruff check\n',
    );
    const res = runScript(['--repo-root', tmp]);
    assert.equal(res.status, 0, `stdout=${res.stdout} stderr=${res.stderr}`);
  } finally {
    cleanupDir(tmp);
  }
});

test('real repository passes strict Python retirement sweep with zero violations', () => {
  const res = runScript(['--repo-root', REPO_ROOT]);
  assert.equal(res.status, 0, `stdout=${res.stdout} stderr=${res.stderr}`);
  assert.match(res.stdout, /OK: Python 撤去 sweep 完了/);
});

test('report mode exits 0 with counts and structural errors exit 2', () => {
  const realReport = runScript(['--repo-root', REPO_ROOT, '--mode', 'report']);
  assert.equal(realReport.status, 0, `stdout=${realReport.stdout} stderr=${realReport.stderr}`);
  assert.match(realReport.stdout, /REPORT: python-retirement-sweep total=\d+ tracked-python=\d+ ci-workflow=\d+ dependabot=\d+ living-doc=\d+/);

  const noAgents = makeTempDir('allaganeye-py-retire-noagents-');
  try {
    assert.equal(runScript(['--repo-root', noAgents]).status, 2);
  } finally {
    cleanupDir(noAgents);
  }

  const nonGit = makeTempDir('allaganeye-py-retire-nongit-');
  try {
    fs.writeFileSync(path.join(nonGit, 'AGENTS.md'), '# Agents\n', 'utf8');
    assert.equal(runScript(['--repo-root', nonGit]).status, 2);
  } finally {
    cleanupDir(nonGit);
  }

  assert.equal(runScript(['--repo-root', '']).status, 2);
  assert.equal(runScript(['--repo-root', '--mode', 'report']).status, 2);
  assert.equal(runScript(['--mode', 'bogus']).status, 2);
  assert.equal(runScript(['--unknown']).status, 2);
});
