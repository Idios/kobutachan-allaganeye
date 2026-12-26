#!/usr/bin/env node
// One-off: normalize V3 baseline metadata.json `source` to relative POSIX path.
// Node.js stdlib port of `scripts/v3-normalize-source-path.py`.

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const DEFAULT_PREFIX = 'test-data/';
export const LABELS = Object.freeze(['obs-20260119', 'obs-20260127', 'obs-20260209']);
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export function resolvedPrefix(env = process.env) {
  const raw = env.ALLAGANEYE_SAMPLE_VIDEO_DIR || '';
  if (!raw) return DEFAULT_PREFIX;
  const norm = raw.replace(/\\/g, '/');
  return norm.endsWith('/') ? norm : `${norm}/`;
}

export function normalize(filePath, prefix, io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  if (!fs.existsSync(filePath)) { stdout(`${filePath}: SKIP (file not present)\n`); return false; }
  const data = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(filePath)));
  const oldSrc = data.source;
  const norm = oldSrc.replace(/\\/g, '/');
  const newSrc = norm.toLowerCase().startsWith(prefix.toLowerCase()) ? norm.slice(prefix.length) : norm;
  if (oldSrc === newSrc) { stdout(`${filePath}: already relative (${newSrc})\n`); return false; }
  data.source = newSrc;
  fs.writeFileSync(filePath, `${JSON.stringify(data, null, 2)}\n`, 'utf8');
  stdout(`${filePath}: source -> ${newSrc}\n`);
  return true;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = '.';
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = argv[++i];
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return 2; }
  }
  const prefix = resolvedPrefix(io.env ?? process.env);
  for (const label of LABELS) {
    normalize(path.join(repoRoot, 'tests', 'baselines', 'v0.3.0', `${label}.metadata.json`), prefix, io);
  }
  return 0;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
