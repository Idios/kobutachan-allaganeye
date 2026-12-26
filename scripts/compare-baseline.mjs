#!/usr/bin/env node
// Compare detection result JSON files on spec §8.2 surface (`matches` + `gaps`).
// Node.js stdlib port of `scripts/compare-baseline.py`.
// Exit codes: 0 = bit-exact match, 1 = difference detected, 2 = load/arg error.

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';

const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export function normalizeMetadata(raw) {
  return {
    matches: raw.matches ?? [],
    gaps: raw.gaps ?? [],
  };
}

function readJsonObject(filePath) {
  const parsed = JSON.parse(UTF8_FATAL.decode(fs.readFileSync(filePath)));
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new Error(`expected JSON object in ${filePath}`);
  }
  return parsed;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  if (argv.length !== 2) {
    stderr('ERROR: expected 2 arguments: <baseline.json> <current.json>\n');
    return 2;
  }
  let baseline;
  let current;
  try {
    baseline = readJsonObject(path.resolve(argv[0]));
    current = readJsonObject(path.resolve(argv[1]));
  } catch (err) {
    stderr(`ERROR: ${err.message}\n`);
    return 2;
  }
  if (isDeepStrictEqual(normalizeMetadata(baseline), normalizeMetadata(current))) {
    stdout('MATCH: baseline and current are bit-exact on spec §8.2 surface (matches + gaps).\n');
    return 0;
  }
  stderr('DIFF: baseline and current differ.\n');
  return 1;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
