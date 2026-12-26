#!/usr/bin/env node
/**
 * Check README screenshot freshness via normalized source content SHA-256 (#944, #1008).
 * Node.js stdlib port of `scripts/check_screenshot_freshness.py`.
 * Exit codes: 0 = fresh, 1 = drift, 2 = structural error.
 */

import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;
export const MANIFEST_REL = 'image/screenshot-manifest.json';
export const SCREENSHOT_GLOB = '[0-9][0-9]-*.png';

const SCREENSHOT_NAME_RE = /^[0-9]{2}-[a-z0-9-]+\.png$/;
const COVERAGE_ROOTS = ['gui/src'];
const COVERAGE_FILES = ['gui/index.html', 'gui/vite.config.ts'];
const COMMENT_STRIPPED_SUFFIXES = new Set(['.ts', '.tsx', '.css', '.html', '.js', '.mjs']);
const TEMPLATE_TRACKED_SUFFIXES = new Set(['.ts', '.tsx', '.js', '.mjs']);
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export class GuardStructureError extends Error {
  constructor(message) { super(message); this.name = 'GuardStructureError'; }
}

export function loadManifest(repoRoot) {
  const manifestPath = path.join(repoRoot, MANIFEST_REL);
  let stat;
  try { stat = fs.statSync(manifestPath); } catch { throw new GuardStructureError(`${MANIFEST_REL} が無い (${manifestPath})。`); }
  if (!stat.isFile()) throw new GuardStructureError(`${MANIFEST_REL} が無い (${manifestPath})。`);
  let manifest;
  try { manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8')); } catch (err) {
    throw new GuardStructureError(`${MANIFEST_REL} が JSON として壊れている: ${err.message}`);
  }
  if (!manifest || typeof manifest !== 'object' || Array.isArray(manifest)) {
    throw new GuardStructureError(`${MANIFEST_REL} の最上位が object でない。`);
  }
  for (const key of ['screenshots', 'sources', 'source_exclude']) {
    if (!Array.isArray(manifest[key])) throw new GuardStructureError(`${MANIFEST_REL} の \`${key}\` が array でない。`);
  }
  for (const entry of manifest.screenshots) {
    if (!entry || typeof entry !== 'object' || !('file' in entry) || !('screen' in entry)) {
      throw new GuardStructureError(`${MANIFEST_REL} の screenshots に \`file\` / \`screen\` を持たない要素がある: ${JSON.stringify(entry)}`);
    }
    if (typeof entry.file !== 'string' || !SCREENSHOT_NAME_RE.test(entry.file)) {
      throw new GuardStructureError(`${MANIFEST_REL} の screenshots[].file \`${entry.file}\` が image/ 直下の連番 PNG 名 (NN-name.png) になっていない。`);
    }
  }
  return manifest;
}

function validatePattern(pattern) {
  const normalized = pattern.replace(/\\/g, '/');
  const head = normalized.split('/', 1)[0];
  if (normalized.startsWith('/') || head.includes(':')) {
    throw new GuardStructureError(`glob \`${pattern}\` が絶対パスになっている。走査範囲は repo 内に限る。`);
  }
  if (normalized.split('/').includes('..')) {
    throw new GuardStructureError(`glob \`${pattern}\` が \`..\` で repo の外を指している。走査範囲は repo 内に限る。`);
  }
  return normalized;
}

function globToRegExp(pattern) {
  let re = '^';
  for (let i = 0; i < pattern.length; ) {
    if (pattern.startsWith('/**/', i)) { re += '(?:/|/.+/)'; i += 4; }
    else if (i === 0 && pattern.startsWith('**/', i)) { re += '(?:.+/)?'; i += 3; }
    else if (i + 3 === pattern.length && pattern.startsWith('/**', i)) { re += '(?:/.*)?'; i += 3; }
    else if (pattern.startsWith('**', i)) { re += '.*'; i += 2; }
    else if (pattern[i] === '*') { re += '[^/]*'; i += 1; }
    else if (pattern[i] === '?') { re += '[^/]'; i += 1; }
    else if (pattern[i] === '[') {
      const end = pattern.indexOf(']', i + 1);
      if (end === -1) { re += '\\['; i += 1; }
      else { const inner = pattern.slice(i + 1, end); re += `[${inner.startsWith('!') ? `^${inner.slice(1)}` : inner}]`; i = end + 1; }
    } else { re += pattern[i].replace(/[.+^${}()|\\]/g, '\\$&'); i += 1; }
  }
  return new RegExp(`${re}$`);
}

function expandPattern(repoRoot, pattern) {
  const norm = validatePattern(pattern), metaIdx = norm.search(/[*?[]/);
  if (metaIdx === -1) {
    const full = path.join(repoRoot, norm);
    try { return fs.statSync(full).isFile() ? new Set([full]) : new Set(); } catch { return new Set(); }
  }
  const slashIdx = norm.lastIndexOf('/', metaIdx);
  const prefix = slashIdx === -1 ? '' : norm.slice(0, slashIdx);
  const re = globToRegExp(norm), matched = new Set();
  const walk = (dir, relBase) => {
    let entries; try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const entry of entries) {
      if (entry.name === '.git' || entry.name === 'node_modules') continue;
      const full = path.join(dir, entry.name), rel = relBase ? `${relBase}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(full, rel);
      else if (entry.isFile() && re.test(rel)) matched.add(full);
    }
  };
  walk(prefix ? path.join(repoRoot, prefix) : repoRoot, prefix);
  return matched;
}

const toPosixRel = (repoRoot, p) => path.relative(repoRoot, p).split(path.sep).join('/');

export function resolveSources(repoRoot, manifest) {
  const excluded = new Set();
  for (const pattern of manifest.source_exclude) {
    const matched = expandPattern(repoRoot, pattern);
    if (matched.size === 0) throw new GuardStructureError(`source_exclude のパターン \`${pattern}\` が 1 件もマッチしない。`);
    for (const p of matched) excluded.add(p);
  }
  const included = new Set();
  for (const pattern of manifest.sources) {
    const matched = expandPattern(repoRoot, pattern);
    if (matched.size === 0) throw new GuardStructureError(`sources のパターン \`${pattern}\` が 1 件もマッチしない。`);
    for (const p of matched) included.add(p);
  }
  const resolved = [...included].filter((p) => !excluded.has(p)).sort((a, b) => {
    const ra = toPosixRel(repoRoot, a), rb = toPosixRel(repoRoot, b);
    return ra < rb ? -1 : ra > rb ? 1 : 0;
  });
  if (resolved.length === 0) throw new GuardStructureError('sources の解決結果が 0 件。「0 件と 0 件が一致した」で緑を返さない。');
  return resolved;
}

function normalizeNewlines(buf) {
  const out = [];
  for (let i = 0; i < buf.length; i += 1) {
    if (buf[i] === 0x0d) { if (buf[i + 1] === 0x0a) i += 1; out.push(0x0a); } else out.push(buf[i]);
  }
  return Buffer.from(out);
}

function templateOpenAfter(line, inTemplate) {
  let open = inTemplate;
  for (let i = 0; i < line.length; i += 1) { if (line[i] === '\\') i += 1; else if (line[i] === '`') open = !open; }
  return open;
}

export function stripCommentLines(text, suffix) {
  if (!COMMENT_STRIPPED_SUFFIXES.has(suffix)) return text;
  const trackTemplates = TEMPLATE_TRACKED_SUFFIXES.has(suffix), out = [];
  let blockEnd = '', inTemplate = false;
  for (const line of text.split('\n')) {
    if (inTemplate) { out.push(line); inTemplate = templateOpenAfter(line, true); continue; }
    let rest = line;
    for (;;) {
      const stripped = rest.trimStart();
      if (blockEnd) {
        const idx = rest.indexOf(blockEnd);
        if (idx === -1) { rest = ''; break; }
        rest = rest.slice(idx + blockEnd.length); blockEnd = ''; continue;
      }
      if (stripped.startsWith('/*')) {
        const idx = rest.indexOf('*/', rest.indexOf('/*') + 2);
        if (idx === -1) { blockEnd = '*/'; rest = ''; break; }
        rest = rest.slice(idx + 2); continue;
      }
      if (stripped.startsWith('//')) { rest = ''; break; }
      if (suffix === '.html' && stripped.startsWith('<!--')) {
        const idx = rest.indexOf('-->', rest.indexOf('<!--') + 4);
        if (idx === -1) { blockEnd = '-->'; rest = ''; break; }
        rest = rest.slice(idx + 3); continue;
      }
      break;
    }
    if (rest.trim() === '' && line.trim() !== '') continue;
    out.push(rest);
    if (trackTemplates) inTemplate = templateOpenAfter(rest, false);
  }
  return blockEnd ? text : out.join('\n');
}

export function fileDigest(filePath) {
  const norm = normalizeNewlines(fs.readFileSync(filePath));
  const suffix = path.extname(filePath).toLowerCase();
  if (!COMMENT_STRIPPED_SUFFIXES.has(suffix)) return createHash('sha256').update(norm).digest('hex');
  let encoding = 'utf8', text;
  try { text = UTF8_FATAL.decode(norm); } catch { encoding = 'latin1'; text = norm.toString('latin1'); }
  const cleaned = Buffer.from(stripCommentLines(text, suffix), encoding);
  return createHash('sha256').update(cleaned).digest('hex');
}

export function computeDigest(repoRoot, paths) {
  const byRel = paths.map((p) => [toPosixRel(repoRoot, p), p]).sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  const outer = createHash('sha256');
  for (const [rel, p] of byRel) outer.update(`${rel}\0${fileDigest(p)}\n`, 'utf8');
  return outer.digest('hex');
}

export function checkScreenshotDeclarations(repoRoot, manifest) {
  const declared = new Set(manifest.screenshots.map((e) => e.file));
  const imgDir = path.join(repoRoot, 'image');
  const onDisk = new Set();
  const re = globToRegExp(SCREENSHOT_GLOB);
  if (fs.existsSync(imgDir) && fs.statSync(imgDir).isDirectory()) {
    for (const name of fs.readdirSync(imgDir)) {
      if (re.test(name) && fs.statSync(path.join(imgDir, name)).isFile()) onDisk.add(name);
    }
  }
  const missing = [...declared].filter((f) => !onDisk.has(f)).sort();
  const undeclared = [...onDisk].filter((f) => !declared.has(f)).sort();
  if (missing.length > 0) throw new GuardStructureError(`manifest が宣言するスクショが image/ に無い: ${missing.join(', ')}`);
  if (undeclared.length > 0) throw new GuardStructureError(`image/ にあるスクショが manifest に宣言されていない: ${undeclared.join(', ')}`);
}

export function checkScreenshotHashes(repoRoot, manifest) {
  const problems = [];
  for (const entry of manifest.screenshots) {
    const actual = createHash('sha256').update(fs.readFileSync(path.join(repoRoot, 'image', entry.file))).digest('hex');
    const recorded = entry.sha256;
    if (!recorded) problems.push(`  - ${entry.file}: manifest に sha256 が無い`);
    else if (recorded !== actual) problems.push(`  - ${entry.file}: 記録 ${recorded.slice(0, 12)}... / 実体 ${actual.slice(0, 12)}...`);
  }
  return problems;
}

export function checkCoverage(repoRoot, manifest, resolved) {
  const universe = new Set();
  for (const rel of COVERAGE_FILES) {
    const p = path.join(repoRoot, rel);
    try { if (fs.statSync(p).isFile()) universe.add(p); } catch { /* absent */ }
  }
  for (const rel of COVERAGE_ROOTS) {
    const root = path.join(repoRoot, rel);
    const walk = (dir) => {
      let entries;
      try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
      for (const entry of entries) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) walk(full);
        else if (entry.isFile()) universe.add(full);
      }
    };
    walk(root);
  }
  const excluded = new Set();
  for (const pattern of manifest.source_exclude) for (const p of expandPattern(repoRoot, pattern)) excluded.add(p);
  const resolvedSet = new Set(resolved);
  const uncovered = [...universe].filter((p) => !resolvedSet.has(p) && !excluded.has(p)).map((p) => toPosixRel(repoRoot, p)).sort();
  if (uncovered.length > 0) {
    const more = uncovered.length <= 10 ? '' : ` ... 他 ${uncovered.length - 10} 件`;
    throw new GuardStructureError(`sources / source_exclude のどちらにも拾われないファイルがある: ${uncovered.slice(0, 10).join(', ')}${more}`);
  }
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s)), stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'), update = false;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--update') update = true;
    else if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = path.resolve(argv[++i]);
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  let manifest, resolved, actual;
  try {
    manifest = loadManifest(repoRoot); checkScreenshotDeclarations(repoRoot, manifest);
    resolved = resolveSources(repoRoot, manifest); checkCoverage(repoRoot, manifest, resolved);
    actual = computeDigest(repoRoot, resolved);
  } catch (err) { stderr(`ERROR: 検査自体が壊れている: ${err.message}\n`); return EXIT_STRUCTURAL; }
  if (update) {
    manifest.sources_sha256 = actual;
    for (const entry of manifest.screenshots) {
      entry.sha256 = createHash('sha256').update(fs.readFileSync(path.join(repoRoot, 'image', entry.file))).digest('hex');
    }
    const target = path.join(repoRoot, MANIFEST_REL), tmp = `${target}.tmp`;
    fs.writeFileSync(tmp, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8'); fs.renameSync(tmp, target);
    stdout(`OK: sources_sha256 (${actual.slice(0, 12)}...、${resolved.length} files) と PNG ${manifest.screenshots.length} 枚の sha256 を更新した\n`);
    return EXIT_OK;
  }
  const hashProblems = checkScreenshotHashes(repoRoot, manifest);
  if (hashProblems.length > 0) {
    stderr(`ERROR: commit 済みのスクショが manifest 記録時から変わっている。\n\n${hashProblems.join('\n')}\n\n意図した差し替えなら撮り直したうえで \`node scripts/check-screenshot-freshness.mjs --update\` を実行すること。\n`);
    return EXIT_DRIFT;
  }
  if (manifest.sources_sha256 !== actual) {
    stderr(`ERROR: GUI source が変わったのに README のスクショが撮り直されていない。\n\n  manifest の sources_sha256: ${manifest.sources_sha256}\n  現在の source から再計算    : ${actual}\n\n撮り直し手順は scripts/capture-readme-screens.mjs の docstring が正。\n`);
    return EXIT_DRIFT;
  }
  stdout(`OK: スクショ ${manifest.screenshots.length} 枚は現行の GUI source (${resolved.length} files) から撮られている\n`);
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
