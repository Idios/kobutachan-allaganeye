import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import { main, normalizeMetadata } from '../compare-baseline.mjs';

function withTmp(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'allaganeye-cmp-base-'));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function captureMain(args) {
  let out = '', err = '';
  const rc = main(args, { stdout: (s) => { out += s; }, stderr: (s) => { err += s; } });
  return { rc, out, err };
}

test('normalizeMetadata projects to matches and gaps only', () => {
  const raw = {
    source: 'video.mp4',
    source_duration: 7303.0,
    detected_at: '2026-05-18T12:34:56Z',
    detection_params: { sample_interval: 2.0 },
    matches: [{ index: 1, start_time: 0, end_time: 100 }],
    gaps: [{ start_time: 200, end_time: 300 }],
  };
  const norm = normalizeMetadata(raw);
  assert.deepEqual(Object.keys(norm).sort(), ['gaps', 'matches']);
  assert.deepEqual(norm.matches, raw.matches);
  assert.deepEqual(norm.gaps, raw.gaps);
});

test('main returns 0 on identical metadata and different key order', () => {
  withTmp((dir) => {
    const a = path.join(dir, 'a.json'), b = path.join(dir, 'b.json');
    fs.writeFileSync(a, JSON.stringify({ detected_at: '1', matches: [{ start_time: 0, index: 1 }] }));
    fs.writeFileSync(b, JSON.stringify({ detected_at: '2', matches: [{ index: 1, start_time: 0 }] }));
    const res = captureMain([a, b]);
    assert.equal(res.rc, 0);
    assert.match(res.out, /MATCH:/);
  });
});

test('main returns 1 on match diff', () => {
  withTmp((dir) => {
    const a = path.join(dir, 'a.json'), b = path.join(dir, 'b.json');
    fs.writeFileSync(a, JSON.stringify({ matches: [{ index: 1, start_time: 0, end_time: 100 }] }));
    fs.writeFileSync(b, JSON.stringify({ matches: [{ index: 1, start_time: 5, end_time: 100 }] }));
    const res = captureMain([a, b]);
    assert.equal(res.rc, 1);
    assert.match(res.err, /DIFF:/);
  });
});

test('main returns 2 on missing file, invalid JSON, non-object JSON, or bad arg count', () => {
  withTmp((dir) => {
    const good = path.join(dir, 'good.json'), bad = path.join(dir, 'bad.json'), arr = path.join(dir, 'arr.json');
    fs.writeFileSync(good, '{}');
    fs.writeFileSync(bad, '{not json');
    fs.writeFileSync(arr, '[]');
    assert.equal(captureMain([path.join(dir, 'nope.json'), good]).rc, 2);
    assert.equal(captureMain([bad, good]).rc, 2);
    assert.equal(captureMain([arr, good]).rc, 2);
    assert.equal(captureMain([good]).rc, 2);
  });
});

test('main returns 0 when only non-baseline top-level fields differ', () => {
  withTmp((dir) => {
    const a = path.join(dir, 'a.json'), b = path.join(dir, 'b.json');
    fs.writeFileSync(a, JSON.stringify({ source: 'a.mp4', source_duration: 7303, detection_params: { s: 2 }, matches: [{ index: 1, start_time: 0, end_time: 100 }], gaps: [] }));
    fs.writeFileSync(b, JSON.stringify({ source: 'b.mp4', source_duration: 7303.5, system_info: { gpu: 'nv' }, matches: [{ index: 1, start_time: 0, end_time: 100 }], gaps: [] }));
    assert.equal(captureMain([a, b]).rc, 0);
  });
});
