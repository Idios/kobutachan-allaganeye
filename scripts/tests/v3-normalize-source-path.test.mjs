import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import { DEFAULT_PREFIX, main, normalize, resolvedPrefix } from '../v3-normalize-source-path.mjs';

function withTmp(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'allaganeye-v3-norm-'));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

test('resolvedPrefix handles default, backslashes, and trailing slash', () => {
  assert.equal(resolvedPrefix({}), DEFAULT_PREFIX);
  assert.equal(resolvedPrefix({ ALLAGANEYE_SAMPLE_VIDEO_DIR: 'E:\\videos\\sample' }), 'E:/videos/sample/');
  assert.equal(resolvedPrefix({ ALLAGANEYE_SAMPLE_VIDEO_DIR: 'E:/videos/sample/' }), 'E:/videos/sample/');
});

test('normalize skips absent, keeps relative, strips prefix case-insensitively, and converts slashes', () => {
  withTmp((dir) => {
    let out = '';
    const io = { stdout: (s) => { out += s; } };
    assert.equal(normalize(path.join(dir, 'absent.json'), 'E:/Videos/', io), false);
    assert.match(out, /SKIP/);

    const relFile = path.join(dir, 'rel.json');
    fs.writeFileSync(relFile, JSON.stringify({ source: 'obs-20260119.mkv' }));
    assert.equal(normalize(relFile, 'E:/Videos/', io), false);
    assert.match(out, /already relative/);

    const absFile = path.join(dir, 'abs.json');
    fs.writeFileSync(absFile, JSON.stringify({ source: 'e:\\videos\\obs-20260119.mkv', extra: 1 }));
    assert.equal(normalize(absFile, 'E:/Videos/', io), true);
    const updated = JSON.parse(fs.readFileSync(absFile, 'utf8'));
    assert.equal(updated.source, 'obs-20260119.mkv');
    assert.equal(updated.extra, 1);
  });
});

test('main normalizes baseline files under --repo-root and rejects unknown args', () => {
  withTmp((dir) => {
    const baseDir = path.join(dir, 'tests', 'baselines', 'v0.3.0');
    fs.mkdirSync(baseDir, { recursive: true });
    const p = path.join(baseDir, 'obs-20260209.metadata.json');
    fs.writeFileSync(p, JSON.stringify({ source: 'test-data\\obs-20260209.mkv' }));
    assert.equal(main(['--repo-root', dir], { stdout: () => {}, env: {} }), 0);
    assert.equal(JSON.parse(fs.readFileSync(p, 'utf8')).source, 'obs-20260209.mkv');
    assert.equal(main(['--unknown'], { stderr: () => {} }), 2);
  });
});
