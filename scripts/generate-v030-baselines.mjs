#!/usr/bin/env node
// Generate v0.3.0 OBS baseline files (#779) using the Rust `allaganeye` CLI.
// Node.js stdlib port of `scripts/generate-v030-baselines.py` (no Python CLI fallback).

import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const SCHEMA_VERSION = '1';
export const BASELINES = Object.freeze([
  Object.freeze({ label: 'obs-20260209', source_relpath: 'obs-20260209.mkv', source_dir_label: 'root' }),
  Object.freeze({ label: 'obs-20260127', source_relpath: 'obs-20260127.mkv', source_dir_label: '20260127' }),
  Object.freeze({ label: 'obs-20260116', source_relpath: 'obs-20260116.mkv', source_dir_label: '20260116' }),
  Object.freeze({ label: 'obs-20260118', source_relpath: 'obs-20260118.mkv', source_dir_label: '20260118' }),
  Object.freeze({ label: 'obs-20260119', source_relpath: 'obs-20260119.mkv', source_dir_label: '20260119' }),
]);

const LABEL_RE = /^obs-\d{8}$/;
const OUTPUT_FILE_RE = /^match_\d{3}\.mp4$/;
const SHA256_RE = /^[0-9a-f]{64}$/;
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });
const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const isFile = (p) => { try { return fs.statSync(p).isFile(); } catch { return false; } };
const isDir = (p) => { try { return fs.statSync(p).isDirectory(); } catch { return false; } };
const asciiCmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

export function validateSplitBaseline(data) {
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new Error('split baseline must be a JSON object');
  for (const field of ['schema_version', 'label', 'source_file', 'source_size_bytes', 'source_dir_label', 'generated_at', 'splits']) {
    if (!(field in data)) throw new Error(`missing required field: ${field}`);
  }
  if (data.schema_version !== SCHEMA_VERSION) throw new Error(`unknown schema_version ${JSON.stringify(data.schema_version)}, expected ${JSON.stringify(SCHEMA_VERSION)}`);
  if (typeof data.label !== 'string' || !LABEL_RE.test(data.label)) throw new Error(`label ${JSON.stringify(data.label)} does not match pattern obs-<YYYYMMDD>`);
  if (!Number.isInteger(data.source_size_bytes) || data.source_size_bytes <= 0) throw new Error(`source_size_bytes must be a positive int, got ${JSON.stringify(data.source_size_bytes)}`);
  if (!Array.isArray(data.splits) || data.splits.length === 0) throw new Error(`splits must be a non-empty list, got ${JSON.stringify(data.splits)}`);
  data.splits.forEach((sp, i) => {
    for (const field of ['index', 'output_file', 'size_bytes', 'sha256']) {
      if (!sp || typeof sp !== 'object' || !(field in sp)) throw new Error(`splits[${i}] missing required field: ${field}`);
    }
    if (!Number.isInteger(sp.index) || sp.index <= 0) throw new Error(`splits[${i}].index must be positive int, got ${JSON.stringify(sp.index)}`);
    if (sp.index !== i + 1) throw new Error(`splits[${i}].index must be ${i + 1} (sequential from 1), got ${sp.index}`);
    if (typeof sp.output_file !== 'string' || !OUTPUT_FILE_RE.test(sp.output_file)) throw new Error(`splits[${i}].output_file ${JSON.stringify(sp.output_file)} does not match pattern match_NNN.mp4`);
    if (!Number.isInteger(sp.size_bytes) || sp.size_bytes <= 0) throw new Error(`splits[${i}].size_bytes must be positive int, got ${JSON.stringify(sp.size_bytes)}`);
    if (typeof sp.sha256 !== 'string' || !SHA256_RE.test(sp.sha256)) throw new Error(`splits[${i}].sha256 ${JSON.stringify(sp.sha256)} is not 64 lowercase hex chars`);
  });
}

export function loadAndValidate(filePath) {
  const data = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(filePath)));
  validateSplitBaseline(data);
  return data;
}

export function sha256OfFile(filePath, chunkSize = 1 << 20) {
  const hash = crypto.createHash('sha256');
  const buf = Buffer.allocUnsafe(chunkSize);
  const fd = fs.openSync(filePath, 'r');
  try {
    let bytesRead;
    while ((bytesRead = fs.readSync(fd, buf, 0, chunkSize, null)) > 0) hash.update(buf.subarray(0, bytesRead));
  } finally {
    fs.closeSync(fd);
  }
  return hash.digest('hex');
}

export function resolveCliBin(cliBin = null, { repoRoot = REPO_ROOT, env = process.env, platform = process.platform } = {}) {
  if (cliBin !== null) {
    const resolved = path.resolve(String(cliBin));
    if (!isFile(resolved)) throw new Error(`--cli-bin is not a file: ${cliBin}`);
    return resolved;
  }
  const envPath = String(env.ALLAGANEYE_RUST_CLI_PATH ?? '').trim();
  if (envPath) {
    const resolved = path.resolve(envPath);
    if (!isFile(resolved)) throw new Error(`ALLAGANEYE_RUST_CLI_PATH is not a file: ${envPath}`);
    return resolved;
  }
  const exe = platform === 'win32' ? 'allaganeye.exe' : 'allaganeye';
  for (const profile of ['release', 'debug']) {
    const candidate = path.join(repoRoot, 'target', profile, exe);
    if (isFile(candidate)) return candidate;
  }
  throw new Error('Rust CLI binary not found; build `cargo build -p allaganeye-cli` or pass --cli-bin');
}

const isoUtcNow = () => new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');

function runCli(cli, args, runner) {
  const res = runner ? runner(cli, args) : spawnSync(cli, args, { stdio: 'inherit' });
  if (res?.error) throw res.error;
  if (res && res.status !== 0) throw new Error(`CLI failed (rc=${res.status}): ${cli} ${args.join(' ')}`);
}

export function generateOne(baseline, sampleDir, outDir, {
  splitOnly = false,
  cliBin = null,
  runner = null,
  stdout = (s) => process.stdout.write(s),
  repoRoot = REPO_ROOT,
  env = process.env,
  platform = process.platform,
} = {}) {
  const label = baseline.label;
  const source = path.join(sampleDir, baseline.source_relpath);
  if (!isFile(source)) throw new Error(`source video not found: ${source}`);
  const sourceSize = fs.statSync(source).size;
  const cli = resolveCliBin(cliBin, { repoRoot, env, platform });
  stdout(`[${label}] source = ${path.basename(source)} (${(sourceSize / 1e9).toFixed(2)} GB)\n`);
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), `v030-baseline-${label}-`));
  try {
    const metadataSrc = path.join(tmpDir, 'metadata.json');
    const metadataDst = path.join(outDir, `${label}.metadata.json`);
    let metadataPayload;
    if (splitOnly) {
      if (!isFile(metadataDst)) throw new Error(`[${label}] existing metadata baseline not found: ${metadataDst}`);
      metadataPayload = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(metadataDst)));
      const tmpMeta = { ...metadataPayload, source: fs.realpathSync(source) };
      fs.writeFileSync(metadataSrc, `${JSON.stringify(tmpMeta, null, 2)}\n`, 'utf8');
      stdout(`[${label}] --split-only: reusing ${path.basename(metadataDst)}\n`);
    } else {
      stdout(`[${label}] running allaganeye detect ...\n`);
      runCli(cli, ['detect', '--gpu', '--no-cache', '-o', tmpDir, source], runner);
      if (!isFile(metadataSrc)) throw new Error(`[${label}] detect did not produce metadata.json in ${tmpDir}`);
      metadataPayload = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(metadataSrc)));
    }
    stdout(`[${label}] running allaganeye split --from-metadata ...\n`);
    runCli(cli, ['split', '--from-metadata', metadataSrc, '-o', tmpDir], runner);
    if (!splitOnly) {
      metadataPayload.source = baseline.source_relpath;
      fs.writeFileSync(metadataDst, `${JSON.stringify(metadataPayload, null, 2)}\n`, 'utf8');
      stdout(`[${label}] wrote ${path.basename(metadataDst)} (source normalised)\n`);
    }
    const mp4Files = fs.readdirSync(tmpDir).filter((n) => /^match_.*\.mp4$/.test(n)).sort(asciiCmp);
    if (mp4Files.length === 0) throw new Error(`[${label}] no match_*.mp4 found in ${tmpDir}`);
    const splits = mp4Files.map((name, idx) => {
      const full = path.join(tmpDir, name);
      const size = fs.statSync(full).size;
      const sha = sha256OfFile(full);
      stdout(`[${label}]   split ${idx + 1}: ${name} = ${(size / 1e6).toFixed(1)} MB sha=${sha.slice(0, 16)}...\n`);
      return { index: idx + 1, output_file: name, size_bytes: size, sha256: sha };
    });
    const payload = {
      schema_version: SCHEMA_VERSION, label, source_file: baseline.source_relpath,
      source_size_bytes: sourceSize, source_dir_label: baseline.source_dir_label,
      generated_at: isoUtcNow(), splits,
    };
    validateSplitBaseline(payload);
    const splitDst = path.join(outDir, `${label}.split.json`);
    fs.writeFileSync(splitDst, `${JSON.stringify(payload, null, 2)}\n`, 'utf8');
    stdout(`[${label}] wrote ${path.basename(splitDst)}\n`);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  const env = io.env ?? process.env;
  let label = null, splitOnly = false, cliBin = null;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--label' && i + 1 < argv.length) label = argv[++i];
    else if (argv[i] === '--split-only') splitOnly = true;
    else if (argv[i] === '--cli-bin' && i + 1 < argv.length) cliBin = argv[++i];
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return 2; }
  }
  let resolvedCli;
  try { resolvedCli = resolveCliBin(cliBin, { repoRoot: REPO_ROOT, env, platform: io.platform ?? process.platform }); }
  catch (err) { stderr(`ERROR: ${err.message}\n`); return 2; }
  const sampleDir = env.ALLAGANEYE_SAMPLE_VIDEO_DIR || path.join(REPO_ROOT, 'test-data');
  if (!isDir(sampleDir)) { stderr(`ERROR: ${sampleDir} is not a directory\n`); return 2; }
  const outDir = path.join(REPO_ROOT, 'tests', 'baselines', 'v0.3.0');
  fs.mkdirSync(outDir, { recursive: true });
  const targets = label ? BASELINES.filter((b) => b.label === label) : BASELINES;
  if (targets.length === 0) { stderr(`ERROR: unknown label ${JSON.stringify(label)}\n`); return 2; }
  for (const baseline of targets) generateOne(baseline, sampleDir, outDir, { splitOnly, cliBin: resolvedCli, stdout, env });
  return 0;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
