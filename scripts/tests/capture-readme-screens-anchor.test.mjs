import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT = path.join(REPO_ROOT, 'scripts', 'capture-readme-screens.mjs');
const ANCHOR_RE = /createRequire\(\s*new URL\(\s*['"]([^'"]+)['"]\s*,\s*import\.meta\.url\s*\)\s*\)/;

test('createRequire anchor resolves into gui/', () => {
  const src = fs.readFileSync(SCRIPT, 'utf8');
  const match = ANCHOR_RE.exec(src);
  assert.ok(match, 'createRequire anchor not found in capture-readme-screens.mjs');
  const target = path.resolve(path.dirname(SCRIPT), match[1]);
  assert.ok(fs.existsSync(target) && fs.statSync(target).isFile(), `anchor target does not exist: ${target}`);
  assert.equal(
    path.basename(path.dirname(target)),
    'gui',
    `anchor must resolve into gui/ (got parent ${path.basename(path.dirname(target))})`,
  );
});

test('no bare playwright import or re-export exists', () => {
  const src = fs.readFileSync(SCRIPT, 'utf8');
  const staticImport = /^\s*import\s+[^;]*['"]playwright['"]/m.exec(src);
  const reexport = /^\s*export\s+[^;]*from\s+['"]playwright['"]/m.exec(src);
  const dynamicImport = /\bimport\s*\(\s*['"]playwright['"]/.exec(src);
  assert.equal(staticImport, null, `bare static playwright import re-introduced: ${staticImport}`);
  assert.equal(reexport, null, `playwright re-export re-introduced: ${reexport}`);
  assert.equal(dynamicImport, null, `dynamic playwright import re-introduced: ${dynamicImport}`);
});

test('resolution failure exits 1 with actionable message before writing output', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-capture-anchor-'));
  try {
    const scriptsDir = path.join(tmp, 'scripts');
    fs.mkdirSync(scriptsDir);
    const copied = path.join(scriptsDir, path.basename(SCRIPT));
    fs.copyFileSync(SCRIPT, copied);
    const result = spawnSync(process.execPath, [copied], {
      encoding: 'utf8',
      timeout: 60_000,
    });
    assert.equal(result.status, 1, `${result.stdout}\n${result.stderr}`);
    assert.ok(result.stderr.includes('gui/node_modules'), result.stderr);
    assert.ok(result.stderr.includes('npm install --no-save playwright'), result.stderr);
    assert.equal(fs.existsSync(path.join(tmp, 'image')), false, 'capture must not start writing before playwright resolves');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
