#!/usr/bin/env node
/**
 * Extract a single version's section from CHANGELOG.md for GitHub Release notes (#948).
 * Node.js stdlib port of `scripts/extract_release_notes.py`.
 * Usage: node scripts/extract-release-notes.mjs <version> <output_path>
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const HEADING_DATE = '\\d{4}-\\d{2}-\\d{2}';
const FENCE_RE = /^[ \t]{0,3}(`{3,}|~{3,})(.*)$/;

export class ExtractError extends Error {
  constructor(message) {
    super(message);
    this.name = 'ExtractError';
  }
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function maskFencedBlocks(text) {
  const out = [];
  let fenceChar = null;
  let fenceLength = 0;
  for (const line of text.match(/[^\r\n]*(?:\r\n|\n|\r)?/g)) {
    if (line === '') continue;
    const body = line.replace(/[\r\n]+$/, '');
    const newline = line.slice(body.length);
    const marker = FENCE_RE.exec(body);
    if (fenceChar === null) {
      if (marker !== null) {
        fenceChar = marker[1][0];
        fenceLength = marker[1].length;
        out.push(' '.repeat(body.length) + newline);
        continue;
      }
      out.push(line);
      continue;
    }
    if (
      marker !== null &&
      marker[1][0] === fenceChar &&
      marker[1].length >= fenceLength &&
      marker[2].trim() === ''
    ) {
      fenceChar = null;
      fenceLength = 0;
    }
    out.push(' '.repeat(body.length) + newline);
  }
  return out.join('');
}

export function extract(version, sourcePath) {
  const raw = fs.readFileSync(sourcePath, 'utf8');
  const text = raw.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const scannable = maskFencedBlocks(text);
  const escaped = escapeRegExp(version);
  const headingRe = new RegExp(`^## \\[${escaped}\\] - ${HEADING_DATE}[^\\n]*`, 'm');
  const match = headingRe.exec(scannable);
  if (match === null) {
    const bareRe = new RegExp(`^## \\[${escaped}\\]`, 'm');
    if (bareRe.test(scannable)) {
      throw new ExtractError(
        `CHANGELOG section for version ${version} has no release date: ` +
          `expected '## [${version}] - YYYY-MM-DD' where the date is the day ` +
          'the tag is cut (Asia/Tokyo). See docs/release-process.md §タグ運用.',
      );
    }
    throw new ExtractError(`No CHANGELOG section for version ${version}`);
  }
  const nextHeading = scannable.indexOf('\n## [', match.index + match[0].length);
  const end = nextHeading === -1 ? text.length : nextHeading;
  return text.slice(match.index, end).trim();
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  const cwd = io.cwd || process.cwd();
  if (argv.length !== 2) {
    stderr('Usage: extract-release-notes.mjs <version> <output_path>\n');
    return 2;
  }
  const [version, outputArg] = argv;
  const source = path.resolve(cwd, 'CHANGELOG.md');
  const output = path.resolve(cwd, outputArg);
  try {
    const notes = extract(version, source);
    fs.writeFileSync(output, `${notes}\n`, 'utf8');
    return 0;
  } catch (err) {
    stderr(`${err.message}\n`);
    return 1;
  }
}

function isMain(metaUrl) {
  if (!process.argv[1]) return false;
  const selfPath = fileURLToPath(metaUrl);
  const argvPath = path.resolve(process.argv[1]);
  try {
    return fs.realpathSync(selfPath) === fs.realpathSync(argvPath);
  } catch {
    return selfPath === argvPath;
  }
}

if (isMain(import.meta.url)) {
  process.exitCode = main();
}
