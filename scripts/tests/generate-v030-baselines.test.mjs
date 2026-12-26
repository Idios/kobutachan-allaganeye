import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import * as gen from '../generate-v030-baselines.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const BASELINES_DIR = path.join(REPO_ROOT, 'tests', 'baselines', 'v0.3.0');

function validPayload() {
  return {
    schema_version: '1',
    label: 'obs-20260116',
    source_file: 'obs-20260116.mkv',
    source_size_bytes: 39721920176,
    source_dir_label: '20260116',
    generated_at: '2026-05-18T12:00:00Z',
    splits: [
      { index: 1, output_file: 'match_001.mp4', size_bytes: 12345678, sha256: 'a'.repeat(64) },
      { index: 2, output_file: 'match_002.mp4', size_bytes: 22222222, sha256: 'b'.repeat(64) },
    ],
  };
}

function withTmp(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'allaganeye-gen-base-'));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

test('validateSplitBaseline accepts valid payload and rejects invalid fields', () => {
  gen.validateSplitBaseline(validPayload());
  for (const field of ['schema_version', 'label', 'source_file', 'source_size_bytes', 'source_dir_label', 'generated_at', 'splits']) {
    const p = validPayload(); delete p[field];
    assert.throws(() => gen.validateSplitBaseline(p), new RegExp(field));
  }
  for (const [label, mutate, re] of [
    ['bad-schema', (p) => { p.schema_version = '2'; }, /schema_version/],
    ['bad-label', (p) => { p.label = 'obs-1234567'; }, /label/],
    ['zero-source-size', (p) => { p.source_size_bytes = 0; }, /source_size_bytes/],
    ['float-source-size', (p) => { p.source_size_bytes = 12.5; }, /source_size_bytes/],
    ['empty-splits', (p) => { p.splits = []; }, /splits/],
    ['missing-sha', (p) => { delete p.splits[0].sha256; }, /sha256/],
    ['bad-sha-short', (p) => { p.splits[0].sha256 = 'a'.repeat(63); }, /sha256/],
    ['bad-sha-upper', (p) => { p.splits[0].sha256 = 'A'.repeat(64); }, /sha256/],
    ['bad-output-file', (p) => { p.splits[0].output_file = 'match_1.mp4'; }, /output_file/],
    ['zero-split-size', (p) => { p.splits[0].size_bytes = 0; }, /size_bytes/],
    ['zero-index', (p) => { p.splits[0].index = 0; }, /index/],
    ['float-index', (p) => { p.splits[0].index = 1.5; }, /index/],
    ['gap-index', (p) => { p.splits[1].index = 3; }, /index/],
  ]) {
    const p = validPayload(); mutate(p);
    assert.throws(() => gen.validateSplitBaseline(p), re, label);
  }
});

test('loadAndValidate reads valid JSON and propagates validation error', () => {
  withTmp((dir) => {
    const p = path.join(dir, 'obs-20260116.split.json');
    const payload = validPayload();
    fs.writeFileSync(p, JSON.stringify(payload));
    assert.deepEqual(gen.loadAndValidate(p), payload);
    payload.splits[0].sha256 = 'not-hex';
    fs.writeFileSync(p, JSON.stringify(payload));
    assert.throws(() => gen.loadAndValidate(p), /sha256/);
  });
});

test('all 5 committed v0.3.0 baselines pass schema, count, and portability checks', () => {
  const committed = fs.readdirSync(BASELINES_DIR)
    .filter((n) => /^obs-.*\.split\.json$/.test(n))
    .map((n) => n.slice(0, -'.split.json'.length))
    .sort();
  assert.deepEqual(committed, gen.BASELINES.map((b) => b.label).sort());
  for (const label of committed) {
    const split = gen.loadAndValidate(path.join(BASELINES_DIR, `${label}.split.json`));
    const meta = JSON.parse(fs.readFileSync(path.join(BASELINES_DIR, `${label}.metadata.json`), 'utf8'));
    const eligible = meta.matches.filter((m) => !m.post_match);
    assert.equal(split.splits.length, eligible.length, label);
    assert.ok(meta.source && !meta.source.includes('\\') && !/^[A-Za-z]:/.test(meta.source) && !meta.source.startsWith('/'), label);
    for (const m of meta.matches) {
      if (m.post_match) assert.ok(!('output_file' in m), label);
      else assert.match(m.output_file, /^match_\d{3}\.mp4$/, label);
    }
  }
});

test('generateOne --split-only preserves metadata and writes validated split.json via Rust cliBin', () => {
  withTmp((dir) => {
    const sampleDir = path.join(dir, 'samples'), outDir = path.join(dir, 'out');
    fs.mkdirSync(sampleDir); fs.mkdirSync(outDir);
    const video = path.join(sampleDir, 'obs-20260209.mkv');
    fs.writeFileSync(video, 'source-video-bytes');
    const fakeCli = path.join(dir, 'allaganeye');
    fs.writeFileSync(fakeCli, 'stub');
    const metaText = `${JSON.stringify({ schema_version: '1', source: 'obs-20260209.mkv', matches: [{ index: 1, start_time: 0, end_time: 10, type: 'fl_match', output_file: 'match_001.mp4' }] }, null, 2)}\n`;
    const metaPath = path.join(outDir, 'obs-20260209.metadata.json');
    fs.writeFileSync(metaPath, metaText);

    const calls = [];
    const runner = (cli, args) => {
      const tmpMeta = JSON.parse(fs.readFileSync(args[args.indexOf('--from-metadata') + 1], 'utf8'));
      const tmpOut = args[args.indexOf('-o') + 1];
      fs.writeFileSync(path.join(tmpOut, 'match_001.mp4'), 'remuxed-mp4');
      calls.push({ cli, args, tmpSource: tmpMeta.source });
      return { status: 0 };
    };
    const baseline = { label: 'obs-20260209', source_relpath: 'obs-20260209.mkv', source_dir_label: 'root' };
    gen.generateOne(baseline, sampleDir, outDir, { splitOnly: true, cliBin: fakeCli, runner, stdout: () => {} });

    assert.equal(calls.length, 1);
    assert.equal(calls[0].cli, fakeCli);
    assert.deepEqual(calls[0].args.slice(0, 2), ['split', '--from-metadata']);
    assert.equal(calls[0].tmpSource, fs.realpathSync(video));
    assert.equal(fs.readFileSync(metaPath, 'utf8'), metaText);

    const split = gen.loadAndValidate(path.join(outDir, 'obs-20260209.split.json'));
    assert.equal(split.source_size_bytes, Buffer.byteLength('source-video-bytes'));
    assert.equal(split.splits[0].size_bytes, Buffer.byteLength('remuxed-mp4'));
    assert.equal(split.splits[0].sha256, crypto.createHash('sha256').update('remuxed-mp4').digest('hex'));

    const missingOut = path.join(dir, 'empty-out'); fs.mkdirSync(missingOut);
    assert.throws(() => gen.generateOne(baseline, sampleDir, missingOut, { splitOnly: true, cliBin: fakeCli, runner, stdout: () => {} }), /existing metadata baseline/);
  });
});

test('main rejects missing --cli-bin with exit 2', () => {
  withTmp((dir) => {
    let err = '';
    const rc = gen.main(['--cli-bin', path.join(dir, 'does-not-exist')], { stderr: (s) => { err += s; } });
    assert.equal(rc, 2);
    assert.match(err, /--cli-bin is not a file/);
  });
});
