import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as sf from '../check-screenshot-freshness.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-screenshot-freshness.mjs');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-sf-'));
  try { return fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function writeFile(root, rel, content) {
  const full = path.join(root, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content);
  return full;
}

function makeFixtureRepo(root, { exclude = ['gui/src/**/*.test.ts'] } = {}) {
  writeFile(root, 'gui/index.html', '<html><body>app</body></html>\n');
  writeFile(root, 'gui/vite.config.ts', 'export default {};\n');
  writeFile(root, 'gui/src/App.tsx', 'export const App = () => 1;\n');
  writeFile(root, 'gui/src/App.test.ts', 'test("ok", () => {});\n');
  const png = Buffer.from('fake-png-bytes');
  writeFile(root, 'image/01-drop.png', png);
  const resolved = sf.resolveSources(root, {
    sources: ['gui/index.html', 'gui/vite.config.ts', 'gui/src/**/*.ts', 'gui/src/**/*.tsx'],
    source_exclude: exclude,
  });
  const manifest = {
    screenshots: [{ file: '01-drop.png', screen: 'drop', sha256: createHash('sha256').update(png).digest('hex') }],
    sources: ['gui/index.html', 'gui/vite.config.ts', 'gui/src/**/*.ts', 'gui/src/**/*.tsx'],
    source_exclude: exclude,
    sources_sha256: sf.computeDigest(root, resolved),
  };
  writeFile(root, 'image/screenshot-manifest.json', JSON.stringify(manifest, null, 2));
  return manifest;
}

function runCli(args) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], { encoding: 'utf8' });
}

test('digest stability, change detection, CRLF invariance, and case-sensitive POSIX order', () => {
  withTempDir((dir) => {
    const a = writeFile(dir, 'gui/src/a.ts', 'export const a = 1;\n');
    const b = writeFile(dir, 'gui/src/B.ts', 'export const b = 2;\n');
    const d1 = sf.computeDigest(dir, [a, b]);
    assert.equal(d1, sf.computeDigest(dir, [b, a]));
    fs.writeFileSync(a, 'export const a = 1;\r\n');
    assert.equal(d1, sf.computeDigest(dir, [a, b]));
    fs.writeFileSync(a, 'export const a = 2;\n');
    assert.notEqual(d1, sf.computeDigest(dir, [a, b]));

    const expected = createHash('sha256')
      .update(`gui/src/B.ts\0${sf.fileDigest(b)}\ngui/src/a.ts\0${sf.fileDigest(a)}\n`)
      .digest('hex');
    assert.equal(sf.computeDigest(dir, [a, b]), expected);
  });
});

test('comment stripping rules preserve code, inline strings, template literals, and unclosed blocks', () => {
  assert.equal(sf.stripCommentLines('// a\nconst x = 1;', '.ts'), sf.stripCommentLines('// b\nconst x = 1;', '.ts'));
  assert.equal(sf.stripCommentLines('/* a */\nconst x = 1;', '.ts'), sf.stripCommentLines('/* b */\nconst x = 1;', '.ts'));
  assert.notEqual(sf.stripCommentLines('/* theme */ .a { color: red; }', '.css'), sf.stripCommentLines('/* theme */ .a { color: blue; }', '.css'));
  assert.notEqual(sf.stripCommentLines('const g = "**/*.css";', '.ts'), sf.stripCommentLines('const g = "**/*.ts";', '.ts'));
  assert.notEqual(sf.stripCommentLines('const s = `\n// one\n`;', '.ts'), sf.stripCommentLines('const s = `\n// two\n`;', '.ts'));
  assert.notEqual(sf.stripCommentLines('const s = "a // 1";', '.ts'), sf.stripCommentLines('const s = "a // 2";', '.ts'));
  assert.equal(sf.stripCommentLines('/* unclosed\nconst x = 1;', '.ts'), '/* unclosed\nconst x = 1;');
  assert.equal(sf.stripCommentLines('<!-- c1 -->\n<div>x</div>', '.html'), sf.stripCommentLines('<!-- c2 -->\n<div>x</div>', '.html'));
  assert.notEqual(sf.stripCommentLines('<!-- c --><div>1</div>', '.html'), sf.stripCommentLines('<!-- c --><div>2</div>', '.html'));
});

test('fresh manifest passes, source/PNG drift fail (exit 1), and --update recovers', () => {
  withTempDir((dir) => {
    makeFixtureRepo(dir);
    assert.equal(runCli(['--repo-root', dir]).status, 0);

    // Excluded test change keeps exit 0.
    writeFile(dir, 'gui/src/App.test.ts', 'test("updated", () => {});\n');
    assert.equal(runCli(['--repo-root', dir]).status, 0);

    // Rendering change turns guard red (exit 1).
    writeFile(dir, 'gui/src/App.tsx', 'export const App = () => 2;\n');
    const drift = runCli(['--repo-root', dir]);
    assert.equal(drift.status, 1);
    assert.ok(drift.stderr.includes('capture-readme-screens.mjs'));

    assert.equal(runCli(['--repo-root', dir, '--update']).status, 0);
    assert.equal(runCli(['--repo-root', dir]).status, 0);

    // Editing committed PNG without --update fails (exit 1).
    writeFile(dir, 'image/01-drop.png', Buffer.from('tampered'));
    assert.equal(runCli(['--repo-root', dir]).status, 1);
  });
});

test('structural errors return exit 2', () => {
  withTempDir((dir) => assert.equal(runCli(['--repo-root', dir]).status, 2));

  withTempDir((dir) => {
    writeFile(dir, 'image/screenshot-manifest.json', '{bad');
    assert.equal(runCli(['--repo-root', dir]).status, 2);
  });

  const mutations = [
    (m) => { m.sources = ['gui/src/**/*.nonexistent']; },
    (m) => { m.sources = ['../outside/*.ts']; },
    (m) => { m.sources = ['/abs/*.ts']; },
    (m) => { m.screenshots[0].file = '../escape.png'; },
    (m) => { m.source_exclude.push('gui/src/**/*.stale'); },
  ];
  for (const mutate of mutations) {
    withTempDir((dir) => {
      const m = makeFixtureRepo(dir);
      mutate(m);
      writeFile(dir, 'image/screenshot-manifest.json', JSON.stringify(m));
      assert.equal(runCli(['--repo-root', dir]).status, 2);
    });
  }

  withTempDir((dir) => {
    makeFixtureRepo(dir);
    fs.unlinkSync(path.join(dir, 'image/01-drop.png'));
    assert.equal(runCli(['--repo-root', dir]).status, 2);
  });

  withTempDir((dir) => {
    makeFixtureRepo(dir);
    writeFile(dir, 'image/02-extra.png', Buffer.from('x'));
    assert.equal(runCli(['--repo-root', dir]).status, 2);
  });

  withTempDir((dir) => {
    makeFixtureRepo(dir);
    writeFile(dir, 'gui/src/untracked.xyz', 'abc');
    assert.equal(runCli(['--repo-root', dir]).status, 2);
  });
});

test('real repository passes screenshot freshness with exact manifest hash parity', () => {
  const res = runCli(['--repo-root', REPO_ROOT]);
  assert.equal(res.status, 0, res.stderr);
  const manifest = sf.loadManifest(REPO_ROOT);
  assert.ok(manifest.screenshots.every((e) => typeof e.sha256 === 'string' && e.sha256.length === 64));
});
