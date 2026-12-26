#!/usr/bin/env node
/**
 * Check CHANGELOG entry style rules (#952): forbidden internal terms (V1) and
 * banned `### Internal` heading (V2) on `## [Unreleased]` (or newest release section).
 * Node.js stdlib port of `scripts/check_changelog_style.py`.
 * Exit codes: 0 = pass, 1 = violation, 2 = structural error.
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const FORBIDDEN_TERMS = Object.freeze([
  ['V0-V4 (アルゴリズム段階名)', /\bV[0-4]\b(?!\.)/g],
  ['quorum', /\bquorum\b/gi],
  ['anchor', /\banchors?\b/gi],
  ['presence', /\bpresence\b/gi],
  ['tri-state', /\btri-state\b/gi],
]);

const ANY_H2_RE = /^## .*$/gm;
const UNRELEASED_RE = /^## \[Unreleased\]$/;
const VERSION_RE = /^## \[\d+\.\d+\.\d+\] - \d{4}-\d{2}-\d{2}.*$/;
const NEXT_SECTION_RE = /^## /m;
const INTERNAL_HEADING_RE = /^### Internal[ \t]*$/gm;
const FENCE_RE = /^[ \t]{0,3}(`{3,}|~{3,})(.*)$/;
const LINK_DEST_RE = /\]\(([^)]*)\)/g;
const BARE_URL_RE = /https?:\/\/\S+/g;
const INLINE_CODE_RE = /`([^`\n]+)`/g;
const PATHISH_SUFFIXES = [
  '.md', '.py', '.ts', '.tsx', '.rs', '.json', '.yml',
  '.yaml', '.ps1', '.mjs', '.js', '.sh', '.txt', '.toml',
];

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

function blankSpan(text, start, end) {
  const chunk = text.slice(start, end);
  let replaced = '';
  for (const ch of chunk) replaced += ch === '\n' ? '\n' : ' ';
  return text.slice(0, start) + replaced + text.slice(end);
}

function isPathish(inner) {
  const stripped = inner.trim();
  if (stripped.includes('/') || stripped.includes('\\')) return true;
  return PATHISH_SUFFIXES.some((suffix) => stripped.endsWith(suffix));
}

export function maskNonProse(text) {
  let masked = maskFencedBlocks(text);
  for (const match of masked.matchAll(LINK_DEST_RE)) {
    const start = match.index + 2;
    masked = blankSpan(masked, start, start + match[1].length);
  }
  for (const match of masked.matchAll(BARE_URL_RE)) {
    masked = blankSpan(masked, match.index, match.index + match[0].length);
  }
  for (const match of masked.matchAll(INLINE_CODE_RE)) {
    if (isPathish(match[1])) {
      const start = match.index + 1;
      masked = blankSpan(masked, start, start + match[1].length);
    }
  }
  return masked;
}

export function findScannableSection(text) {
  const normalized = text.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const scannable = maskFencedBlocks(normalized);
  const headings = [...scannable.matchAll(ANY_H2_RE)];
  if (headings.length === 0) {
    return {
      section: null,
      reason: "走査対象セクションが 0 件: '## ' 見出しが 1 つも無い。CHANGELOG の構造が壊れている",
    };
  }
  const head = headings[0];
  const heading = head[0].trim();
  const unreleasedAt = headings.findIndex((m) => UNRELEASED_RE.test(m[0].trim()));
  if (unreleasedAt > 0) {
    return {
      section: null,
      reason:
        `'## [Unreleased]' が先頭の '## ' 見出しではない (先頭は ${JSON.stringify(heading)})。` +
        'Keep a Changelog の慣行どおり Unreleased は常に先頭に置くこと',
    };
  }
  let label;
  if (UNRELEASED_RE.test(heading)) label = '## [Unreleased]';
  else if (VERSION_RE.test(heading)) label = heading;
  else {
    return {
      section: null,
      reason:
        `最新セクションの見出しが認識できない書式: ${JSON.stringify(heading)} -- ` +
        "'## [Unreleased]' か '## [x.y.z] - YYYY-MM-DD' のいずれかである必要がある",
    };
  }
  const bodyStart = head.index + head[0].length;
  const tailMatch = NEXT_SECTION_RE.exec(scannable.slice(bodyStart));
  const end = tailMatch ? bodyStart + tailMatch.index : normalized.length;
  return { section: [label, bodyStart, end], reason: null };
}

function lineOf(text, offset) {
  let count = 1;
  for (let i = 0; i < offset; i += 1) {
    if (text[i] === '\n') count += 1;
  }
  return count;
}

export function scan(text) {
  const normalized = text.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const { section, reason } = findScannableSection(normalized);
  if (section === null) return { violations: [], structuralError: reason };
  const [label, start, end] = section;
  const prose = maskNonProse(normalized).slice(start, end);
  const raw = maskFencedBlocks(normalized).slice(start, end);
  const violations = [];
  for (const [termLabel, pattern] of FORBIDDEN_TERMS) {
    for (const match of prose.matchAll(pattern)) {
      const line = lineOf(normalized, start + match.index);
      violations.push(
        `CHANGELOG.md:${line}: ${label} に内部用語 '${match[0]}' (${termLabel}) がある -- 利用者向けの語に置き換え、詳細は spec へのリンクで送る`,
      );
    }
  }
  for (const match of raw.matchAll(INTERNAL_HEADING_RE)) {
    const line = lineOf(normalized, start + match.index);
    violations.push(
      `CHANGELOG.md:${line}: ${label} に '### Internal' 節がある -- 新規バージョンでは使わない (Release 本文へ丸ごと出る)。内部変更の記録は PR / issue 側に残す`,
    );
  }
  return { violations, structuralError: null };
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  const cwd = io.cwd || process.cwd();
  let changelogPath = path.resolve(cwd, 'CHANGELOG.md');
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--changelog') {
      if (i + 1 >= argv.length) {
        stderr('ERROR: --changelog requires a path\n');
        return 2;
      }
      changelogPath = path.resolve(cwd, argv[++i]);
    } else {
      stderr(`ERROR: unknown argument: ${argv[i]}\n`);
      return 2;
    }
  }
  let stat;
  try {
    stat = fs.statSync(changelogPath);
  } catch {
    stderr(`ERROR: CHANGELOG が見つからない: ${changelogPath}\n`);
    return 2;
  }
  if (!stat.isFile()) {
    stderr(`ERROR: CHANGELOG が見つからない: ${changelogPath}\n`);
    return 2;
  }
  const text = fs.readFileSync(changelogPath, 'utf8');
  const { violations, structuralError } = scan(text);
  if (structuralError !== null) {
    stderr(`ERROR: ${structuralError}\n`);
    return 2;
  }
  if (violations.length > 0) {
    stderr('CHANGELOG entry が記述規約に違反している:\n');
    for (const line of violations) stderr(`  ${line}\n`);
    stderr('\n規約: docs/release-process.md §CHANGELOG entry の記述規約\n');
    return 1;
  }
  const { section } = findScannableSection(text);
  stdout(`OK: ${section[0]} は CHANGELOG entry の記述規約を満たす\n`);
  return 0;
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
