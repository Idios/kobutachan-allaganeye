#!/usr/bin/env node
// Audit compare: classify diffs between current baseline and Idios ground truth.
// Node.js stdlib port of `scripts/audit-compare.py`.
// Exit codes: 0 = ok, 2 = missing file / bad args / bad JSON, 3 = validation error.

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });
const FINDING_ORDER = ['silent_miss', 'false_positive', 'boundary_shift', 'agreed'];

export const REQUIRED_GROUND_TRUTH_FIELDS = Object.freeze([
  'source_file', 'source_dir_label', 'tolerance_sec', 'matches', 'source_size_bytes',
]);

export function validateGroundTruthAgainstBaseline(baseline, groundTruth, {
  recordingLabel = null,
  actualSourceSize = null,
  skipSourceSizeCheck = false,
} = {}) {
  const missing = REQUIRED_GROUND_TRUTH_FIELDS.filter((f) => !(f in groundTruth));
  if (missing.length > 0) {
    throw new Error(`ground truth missing required fields: ${JSON.stringify(missing)}. Required: ${JSON.stringify([...REQUIRED_GROUND_TRUTH_FIELDS])}`);
  }
  if (baseline.source !== groundTruth.source_file) {
    throw new Error(`baseline source (${JSON.stringify(baseline.source)}) does not match ground truth source_file (${JSON.stringify(groundTruth.source_file)}); this ground-truth file describes a different recording`);
  }
  if (recordingLabel !== null && groundTruth.source_dir_label !== recordingLabel) {
    throw new Error(`recording label (${JSON.stringify(recordingLabel)}) does not match ground truth source_dir_label (${JSON.stringify(groundTruth.source_dir_label)})`);
  }
  if (!skipSourceSizeCheck) {
    if (actualSourceSize === null) {
      throw new Error('actual_source_size is required for source_size_bytes validation. Set ALLAGANEYE_SAMPLE_VIDEO_DIR + ensure the video resolves on disk, or pass skip_source_size_check=True explicitly.');
    }
    if (groundTruth.source_size_bytes !== actualSourceSize) {
      throw new Error(`video file size (${actualSourceSize}) does not match ground truth source_size_bytes (${groundTruth.source_size_bytes}); the recording may have been replaced or truncated`);
    }
  }
}

export function pairMatchesByOverlap(baselineMatches, groundTruthMatches) {
  const pairs = [];
  const usedBaseline = new Set();
  for (let gI = 0; gI < groundTruthMatches.length; gI += 1) {
    const gStart = Number(groundTruthMatches[gI].start_time);
    const gEnd = Number(groundTruthMatches[gI].end_time);
    let bestB = null;
    let bestOverlap = 0;
    for (let bI = 0; bI < baselineMatches.length; bI += 1) {
      if (usedBaseline.has(bI)) continue;
      const bStart = Number(baselineMatches[bI].start_time);
      const bEnd = Number(baselineMatches[bI].end_time);
      const overlap = Math.max(0, Math.min(gEnd, bEnd) - Math.max(gStart, bStart));
      if (overlap > bestOverlap) { bestOverlap = overlap; bestB = bI; }
    }
    if (bestOverlap > 0 && bestB !== null) { pairs.push([bestB, gI]); usedBaseline.add(bestB); }
    else pairs.push([null, gI]);
  }
  for (let bI = 0; bI < baselineMatches.length; bI += 1) {
    if (!usedBaseline.has(bI)) pairs.push([bI, null]);
  }
  return pairs;
}

export function classifyFindings(baseline, groundTruth) {
  const tolerance = Number(groundTruth.tolerance_sec ?? 5);
  const baselineMatches = baseline.matches ?? [];
  const gtMatches = groundTruth.matches ?? [];
  const findings = [];
  for (const [bI, gI] of pairMatchesByOverlap(baselineMatches, gtMatches)) {
    if (bI !== null && gI !== null) {
      const bM = baselineMatches[bI], gM = gtMatches[gI];
      for (const [kind, key] of [['start', 'start_time'], ['end', 'end_time']]) {
        const bTs = Number(bM[key]), gTs = Number(gM[key]), delta = gTs - bTs;
        findings.push({
          finding_type: Math.abs(delta) <= tolerance ? 'agreed' : 'boundary_shift',
          match_index_gt: gM.index ?? null,
          boundary: kind,
          baseline_ts: bTs,
          ground_truth_ts: gTs,
          delta_sec: delta,
        });
      }
    } else if (bI === null && gI !== null) {
      const gM = gtMatches[gI];
      for (const [kind, key] of [['start', 'start_time'], ['end', 'end_time']]) {
        findings.push({
          finding_type: 'silent_miss',
          match_index_gt: gM.index ?? null,
          boundary: kind,
          baseline_ts: null,
          ground_truth_ts: Number(gM[key]),
          delta_sec: null,
        });
      }
    } else if (bI !== null && gI === null) {
      const bM = baselineMatches[bI];
      for (const [kind, key] of [['start', 'start_time'], ['end', 'end_time']]) {
        findings.push({
          finding_type: 'false_positive',
          match_index_gt: null,
          match_index_baseline: bM.index ?? null,
          boundary: kind,
          baseline_ts: Number(bM[key]),
          ground_truth_ts: null,
          delta_sec: null,
        });
      }
    }
  }
  return findings;
}

const fmtDelta = (d) => (d === null ? '\u2014' : `${d < 0 ? '' : '+'}${d.toFixed(3)}`);
const fmtTs = (ts) => (ts === null ? '\u2014' : ts.toFixed(3));

export function formatMarkdown(findings, { label, baseline, groundTruth }) {
  const tolerance = groundTruth.tolerance_sec ?? 5;
  const counts = Object.fromEntries(FINDING_ORDER.map((k) => [k, 0]));
  for (const f of findings) counts[f.finding_type] = (counts[f.finding_type] ?? 0) + 1;
  const lines = [
    `## ${label}`,
    '',
    `- Source: \`${baseline.source ?? '(unknown)'}\``,
    `- Ground truth: ${(groundTruth.matches ?? []).length} matches (Idios manual)`,
    `- Current baseline: ${(baseline.matches ?? []).length} matches`,
    `- Tolerance: \u00b1${tolerance}s`,
    `- Findings: ${counts.silent_miss} silent_miss / ${counts.false_positive} false_positive / ${counts.boundary_shift} boundary_shift / ${counts.agreed} agreed`,
    '',
    '### Findings',
    '',
    '| # | Type | Match | Boundary | Baseline ts | Ground truth ts | Delta | Classification (a/b/c) |',
    '|---|---|---|---|---|---|---|---|',
  ];
  const sorted = [...findings].sort((a, b) => FINDING_ORDER.indexOf(a.finding_type) - FINDING_ORDER.indexOf(b.finding_type));
  sorted.forEach((f, idx) => {
    const matchIdx = f.match_index_gt !== null && f.match_index_gt !== undefined
      ? f.match_index_gt
      : (f.match_index_baseline !== null && f.match_index_baseline !== undefined ? f.match_index_baseline : '\u2014');
    lines.push(`| ${idx + 1} | ${f.finding_type} | ${matchIdx} | ${f.boundary} | ${fmtTs(f.baseline_ts)} | ${fmtTs(f.ground_truth_ts)} | ${fmtDelta(f.delta_sec)} | (TBD by Idios) |`);
  });
  return lines.join('\n');
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  const env = io.env ?? process.env;
  let recordingLabel = null, baselineDir = 'tests/baselines/v0.3.0', gtDir = 'tests/baselines/v0.3.0/ground-truth', skipSourceSizeCheck = false;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--baseline-dir' && i + 1 < argv.length) baselineDir = argv[++i];
    else if (argv[i] === '--ground-truth-dir' && i + 1 < argv.length) gtDir = argv[++i];
    else if (argv[i] === '--skip-source-size-check') skipSourceSizeCheck = true;
    else if (!argv[i].startsWith('-') && recordingLabel === null) recordingLabel = argv[i];
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return 2; }
  }
  if (!recordingLabel) { stderr('ERROR: recording_label is required\n'); return 2; }
  const baselinePath = path.join(baselineDir, `${recordingLabel}.metadata.json`);
  const gtPath = path.join(gtDir, `${recordingLabel}.json`);
  for (const p of [baselinePath, gtPath]) {
    if (!fs.existsSync(p)) { stderr(`ERROR: ${p} not found\n`); return 2; }
  }
  let baseline, groundTruth;
  try {
    baseline = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(baselinePath)));
    groundTruth = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(gtPath)));
  } catch (err) { stderr(`ERROR: ${err.message}\n`); return 2; }
  let actualSourceSize = null;
  const sampleVideoDir = env.ALLAGANEYE_SAMPLE_VIDEO_DIR || '';
  if (!sampleVideoDir) {
    stderr('WARNING: ALLAGANEYE_SAMPLE_VIDEO_DIR is not set; source_size_bytes validation will fail unless --skip-source-size-check is passed.\n');
  } else if (!('source' in baseline)) {
    stderr("WARNING: baseline metadata.json is missing the 'source' field; source_size_bytes validation will fail unless --skip-source-size-check is passed.\n");
  } else {
    const candidate = path.join(sampleVideoDir, baseline.source);
    if (fs.existsSync(candidate)) actualSourceSize = fs.statSync(candidate).size;
    else stderr(`WARNING: ALLAGANEYE_SAMPLE_VIDEO_DIR is set (${JSON.stringify(sampleVideoDir)}) but ${candidate} does not exist; source_size_bytes validation will fail unless --skip-source-size-check is passed.\n`);
  }
  if (skipSourceSizeCheck) stderr('WARNING: --skip-source-size-check is set; source_size_bytes verification skipped. Ground-truth schema validation still runs.\n');
  try {
    validateGroundTruthAgainstBaseline(baseline, groundTruth, { recordingLabel, actualSourceSize, skipSourceSizeCheck });
  } catch (err) { stderr(`ERROR: ${err.message}\n`); return 3; }
  stdout(`${formatMarkdown(classifyFindings(baseline, groundTruth), { label: recordingLabel, baseline, groundTruth })}\n`);
  return 0;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
