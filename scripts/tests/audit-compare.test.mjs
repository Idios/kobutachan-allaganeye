import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import * as audit from '../audit-compare.mjs';

function withTmp(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'allaganeye-audit-cmp-'));
  try { fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function captureMain(args, env = {}) {
  let out = '', err = '';
  const rc = audit.main(args, { stdout: (s) => { out += s; }, stderr: (s) => { err += s; }, env });
  return { rc, out, err };
}

test('classifyFindings handles all 4 finding types, deltas, and unpaired matches', () => {
  assert.deepEqual(
    audit.classifyFindings(
      { matches: [{ index: 1, start_time: 49.125, end_time: 1054.5 }] },
      { matches: [{ index: 1, start_time: 49, end_time: 1055 }], tolerance_sec: 1 },
    ).map((f) => f.finding_type),
    ['agreed', 'agreed'],
  );
  assert.deepEqual(
    audit.classifyFindings({ matches: [] }, { matches: [{ index: 1, start_time: 50, end_time: 1000 }], tolerance_sec: 1 }).map((f) => f.finding_type),
    ['silent_miss', 'silent_miss'],
  );
  assert.deepEqual(
    audit.classifyFindings({ matches: [{ index: 1, start_time: 50, end_time: 1000 }] }, { matches: [], tolerance_sec: 1 }).map((f) => f.finding_type),
    ['false_positive', 'false_positive'],
  );
  const shift = audit.classifyFindings(
    { matches: [{ index: 1, start_time: 50, end_time: 1000 }] },
    { matches: [{ index: 1, start_time: 53, end_time: 1000 }], tolerance_sec: 1 },
  );
  assert.equal(shift[0].finding_type, 'boundary_shift');
  assert.equal(shift[0].delta_sec, 3);
  assert.equal(shift[1].finding_type, 'agreed');

  const extraBase = audit.classifyFindings(
    { matches: [{ index: 1, start_time: 100, end_time: 200 }, { index: 2, start_time: 500, end_time: 600 }] },
    { matches: [{ index: 1, start_time: 100, end_time: 200 }], tolerance_sec: 5 },
  ).map((f) => f.finding_type).sort();
  assert.deepEqual(extraBase, ['agreed', 'agreed', 'false_positive', 'false_positive']);

  const extraGt = audit.classifyFindings(
    { matches: [{ index: 1, start_time: 100, end_time: 200 }] },
    { matches: [{ index: 1, start_time: 100, end_time: 200 }, { index: 2, start_time: 500, end_time: 600 }], tolerance_sec: 5 },
  ).map((f) => f.finding_type).sort();
  assert.deepEqual(extraGt, ['agreed', 'agreed', 'silent_miss', 'silent_miss']);
});

test('formatMarkdown includes header, plus-minus, em-dash, counts, and sorted rows', () => {
  const out = audit.formatMarkdown(
    [
      { finding_type: 'agreed', match_index_gt: 1, boundary: 'start', baseline_ts: 49.125, ground_truth_ts: 49, delta_sec: -0.125 },
      { finding_type: 'boundary_shift', match_index_gt: 3, boundary: 'end', baseline_ts: 3367.125, ground_truth_ts: 3230.5, delta_sec: -136.625 },
      { finding_type: 'silent_miss', match_index_gt: 4, boundary: 'start', baseline_ts: null, ground_truth_ts: 4000, delta_sec: null },
    ],
    {
      label: 'obs-20260116',
      baseline: { source: '20260116/2026-01-16.mkv', matches: [{}, {}, {}] },
      groundTruth: { source_dir_label: 'obs-20260116', tolerance_sec: 1, matches: [{}, {}, {}, {}] },
    },
  );
  assert.ok(out.includes('## obs-20260116'));
  assert.ok(out.includes('Tolerance: \u00b11s'));
  assert.ok(out.includes('Ground truth: 4 matches'));
  assert.ok(out.includes('Current baseline: 3 matches'));
  assert.ok(out.includes('-136.625'));
  assert.ok(out.includes('\u2014'));
  assert.ok(out.indexOf('silent_miss') < out.indexOf('boundary_shift'));
  assert.ok(out.indexOf('boundary_shift') < out.indexOf('agreed'));
});

test('validateGroundTruthAgainstBaseline enforces all schema and identity checks', () => {
  const base = { source: '20260116/x.mkv', matches: [] };
  const gt = { source_file: '20260116/x.mkv', source_dir_label: 'obs-20260116', tolerance_sec: 5, matches: [], source_size_bytes: 12345 };
  audit.validateGroundTruthAgainstBaseline(base, gt, { skipSourceSizeCheck: true });
  audit.validateGroundTruthAgainstBaseline(base, gt, { recordingLabel: 'obs-20260116', actualSourceSize: 12345 });
  assert.throws(() => audit.validateGroundTruthAgainstBaseline(base, { source_file: 'x', matches: [] }), /missing required fields/);
  assert.throws(() => audit.validateGroundTruthAgainstBaseline(base, { ...gt, source_file: 'other.mkv' }, { skipSourceSizeCheck: true }), /does not match/);
  assert.throws(() => audit.validateGroundTruthAgainstBaseline(base, { ...gt, source_dir_label: 'wrong' }, { recordingLabel: 'obs-20260116', skipSourceSizeCheck: true }), /source_dir_label/);
  assert.throws(() => audit.validateGroundTruthAgainstBaseline(base, gt), /actual_source_size is required/);
  assert.throws(() => audit.validateGroundTruthAgainstBaseline(base, gt, { actualSourceSize: 99999 }), /source_size_bytes/);
});

test('main exit codes cover missing file, env unset, missing video, missing source, skip flag, and size match', () => {
  withTmp((dir) => {
    const bDir = path.join(dir, 'baselines'), gDir = path.join(dir, 'gt'), vDir = path.join(dir, 'videos');
    fs.mkdirSync(bDir); fs.mkdirSync(gDir); fs.mkdirSync(vDir);
    const gt = { source_file: 'fake.mkv', source_dir_label: 'obs-fake', tolerance_sec: 5, matches: [], source_size_bytes: 5 };
    fs.writeFileSync(path.join(bDir, 'obs-fake.metadata.json'), JSON.stringify({ source: 'fake.mkv', matches: [] }));
    fs.writeFileSync(path.join(gDir, 'obs-fake.json'), JSON.stringify(gt));

    assert.equal(captureMain(['missing', '--baseline-dir', bDir, '--ground-truth-dir', gDir]).rc, 2);
    assert.equal(captureMain([]).rc, 2);

    const noEnv = captureMain(['obs-fake', '--baseline-dir', bDir, '--ground-truth-dir', gDir], {});
    assert.equal(noEnv.rc, 3);
    assert.match(noEnv.err, /ALLAGANEYE_SAMPLE_VIDEO_DIR is not set/);

    const missingVid = captureMain(['obs-fake', '--baseline-dir', bDir, '--ground-truth-dir', gDir], { ALLAGANEYE_SAMPLE_VIDEO_DIR: vDir });
    assert.equal(missingVid.rc, 3);
    assert.match(missingVid.err, /does not exist/);

    const skip = captureMain(['obs-fake', '--baseline-dir', bDir, '--ground-truth-dir', gDir, '--skip-source-size-check'], {});
    assert.equal(skip.rc, 0);
    assert.match(skip.err, /--skip-source-size-check/);

    fs.writeFileSync(path.join(vDir, 'fake.mkv'), 'hello');
    const matched = captureMain(['obs-fake', '--baseline-dir', bDir, '--ground-truth-dir', gDir], { ALLAGANEYE_SAMPLE_VIDEO_DIR: vDir });
    assert.equal(matched.rc, 0);
    assert.match(matched.out, /## obs-fake/);

    fs.writeFileSync(path.join(bDir, 'obs-fake.metadata.json'), JSON.stringify({ matches: [] }));
    const noSrc = captureMain(['obs-fake', '--baseline-dir', bDir, '--ground-truth-dir', gDir], { ALLAGANEYE_SAMPLE_VIDEO_DIR: vDir });
    assert.equal(noSrc.rc, 3);
    assert.match(noSrc.err, /missing the 'source' field/);
  });
});
