#!/usr/bin/env node
/**
 * Check version consistency across all version-bearing files (#911, #948, #918).
 * Node.js stdlib checker (canonical script; formerly ported from `scripts/check_version_consistency.py`).
 * Exit codes: 0 = consistent, 1 = mismatch / invalid CHANGELOG / bad bump, 2 = structural error.
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export class VersionProbeError extends Error {
  constructor(message) { super(message); this.name = 'VersionProbeError'; }
}

export const DOWNLOAD_URL_FIELD = 'https://clip.allaganeye.cc/downloads/allaganeye-v<version>-windows.zip';
export const OBS_INSTALLER_DOWNLOAD_URL_FIELD = 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows-installer.exe';
export const OBS_ZIP_DOWNLOAD_URL_FIELD = 'https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v<version>-windows.zip';

export const VERSION_LOCATIONS = Object.freeze([
  { path: 'gui/src-tauri/tauri.conf.json', fmt: 'json', keys: [['version']], consumer: 'Tauri bundle metadata / exe ファイルバージョン' },
  { path: 'Cargo.toml', fmt: 'toml', keys: [['workspace', 'package', 'version']], consumer: '[workspace.package].version -> allaganeye-gui / allaganeye-core / allaganeye-cli / allaganeye-obs-core' },
  { path: 'gui/package.json', fmt: 'json', keys: [['version']], consumer: 'npm package metadata' },
  { path: 'gui/package-lock.json', fmt: 'json', keys: [['version'], ['packages', '', 'version']], consumer: 'npm が package.json から同期' },
  { path: 'Cargo.lock', fmt: 'toml', keys: [['version']], select: ['package', 'name', 'allaganeye-gui'], consumer: 'cargo が workspace Cargo.toml から同期 (allaganeye-gui)' },
  { path: 'Cargo.lock', fmt: 'toml', keys: [['version']], select: ['package', 'name', 'allaganeye-core'], consumer: 'cargo が workspace Cargo.toml から同期 (allaganeye-core)' },
  { path: 'Cargo.lock', fmt: 'toml', keys: [['version']], select: ['package', 'name', 'allaganeye-cli'], consumer: 'cargo が workspace Cargo.toml から同期 (allaganeye-cli)' },
  { path: 'Cargo.lock', fmt: 'toml', keys: [['version']], select: ['package', 'name', 'allaganeye-obs-core'], consumer: 'cargo が workspace Cargo.toml から同期 (allaganeye-obs-core)' },
  { path: 'obs-plugin/data/manifest.json', fmt: 'json', keys: [['version']], consumer: 'OBS Studio 33+ プラグイン manifest' },
  { path: 'obs-plugin/installer/allaganeye-obs.iss', fmt: 'iss', keys: [['MyAppVersion']], consumer: 'OBS プラグイン Inno Setup インストーラ' },
  {
    path: 'README.md',
    fmt: 'download-doc',
    keys: [[DOWNLOAD_URL_FIELD], [OBS_INSTALLER_DOWNLOAD_URL_FIELD], [OBS_ZIP_DOWNLOAD_URL_FIELD]],
    consumer: 'トップページの本体 ZIP・OBS プラグインダウンロードリンク',
  },
  { path: 'docs/quickstart.md', fmt: 'download-doc', keys: [[DOWNLOAD_URL_FIELD]], consumer: 'Quick Start Guide の配布 ZIP ダウンロードリンク' },
  {
    path: 'docs/obs-plugin-guide.md',
    fmt: 'download-doc',
    keys: [[OBS_INSTALLER_DOWNLOAD_URL_FIELD], [OBS_ZIP_DOWNLOAD_URL_FIELD]],
    consumer: 'OBS プラグイン導入ガイドのダウンロードリンク',
  },
  { path: '_layouts/default.html', fmt: 'download-doc', keys: [[DOWNLOAD_URL_FIELD]], consumer: 'サイト共通ヘッダー・フッターの配布 ZIP ダウンロードリンク' },
]);

export const CHANGELOG_PATH = 'CHANGELOG.md';
export const CHANGELOG_TIMEZONE_NAME = 'Asia/Tokyo';
const JST_OFFSET_MS = 9 * 3600 * 1000;
const CHANGELOG_HEADING_RE = /^## \[([^\]]+)\]([^\r\n]*)$/gm;
const HEADING_DATE_RE = /^-\s+(\d{4}-\d{2}-\d{2})$/;
const VERSION_SUFFIX_RE = /^\d+\.\d+\.\d+[-+].+$/;
const VERSION_CORE_RE = /^(\d+)\.(\d+)\.(\d+)([-+].+)?$/;
const FENCE_RE = /^[ \t]{0,3}(`{3,}|~{3,})(.*)$/;
const ISO_OFFSET_RE = /^(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.(\d+))?)?(Z|[+-]\d{2}:?\d{2})$/i;
const ESCAPES = { b: '\b', t: '\t', n: '\n', f: '\f', r: '\r', '"': '"', '\\': '\\' };

const setProp = (obj, key, value) => Object.defineProperty(obj, key, { value, enumerable: true, writable: true, configurable: true });
const isPlainObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);

export function parseToml(text) {
  const src = text.replace(/\r\n/g, '\n');
  let i = 0;
  const len = src.length;
  const root = {};
  let current = root;
  const defined = new WeakSet([root]), closed = new WeakSet(), dotted = new WeakSet(), arrays = new WeakSet();
  const fail = (msg) => { throw new VersionProbeError(`TOML parse error at offset ${i}: ${msg}`); };
  const skipWs = () => { while (i < len && (src[i] === ' ' || src[i] === '\t')) i += 1; };
  const skipComment = () => { if (src[i] === '#') while (i < len && src[i] !== '\n') i += 1; };
  const skipGap = () => {
    while (i < len) {
      if (' \t\n\r'.includes(src[i])) i += 1;
      else if (src[i] === '#') skipComment();
      else break;
    }
  };
  const skipTail = () => {
    skipWs(); skipComment();
    if (i < len && src[i] !== '\n') fail(`unexpected trailing token '${src[i]}'`);
    if (i < len) i += 1;
  };
  const parseHex = (n) => {
    const hex = src.slice(i, i + n);
    if (hex.length !== n || !/^[0-9a-fA-F]+$/.test(hex)) fail('invalid unicode escape');
    i += n;
    const cp = Number.parseInt(hex, 16);
    if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) fail(`invalid code point 0x${hex}`);
    return String.fromCodePoint(cp);
  };
  const parseBasic = (ml) => {
    i += ml ? 3 : 1;
    if (ml && src[i] === '\n') i += 1;
    let out = '';
    while (i < len) {
      if (ml && src.startsWith('"""', i)) {
        let q = 0; while (src[i + q] === '"') q += 1;
        if (q > 5) fail('too many consecutive quotes');
        i += q; return out + '"'.repeat(q - 3);
      }
      const ch = src[i++];
      if (!ml && ch === '"') return out;
      if (!ml && (ch === '\n' || ch === '\r')) fail('unterminated basic string');
      if (ch !== '\\') { out += ch; continue; }
      if (i >= len) fail('unterminated escape');
      const esc = src[i++];
      if (Object.hasOwn(ESCAPES, esc)) out += ESCAPES[esc];
      else if (esc === 'u' || esc === 'U') out += parseHex(esc === 'u' ? 4 : 8);
      else if (ml && ' \t\n'.includes(esc)) {
        let nl = esc === '\n';
        while (i < len && ' \t\n'.includes(src[i])) { if (src[i] === '\n') nl = true; i += 1; }
        if (!nl) fail('invalid line-ending backslash');
      } else fail(`unknown escape '\\${esc}'`);
    }
    fail('unterminated basic string');
  };
  const parseLiteral = (ml) => {
    i += ml ? 3 : 1;
    if (ml && src[i] === '\n') i += 1;
    const start = i;
    while (i < len) {
      if (ml && src.startsWith("'''", i)) {
        let q = 0; while (src[i + q] === "'") q += 1;
        if (q > 5) fail('too many consecutive quotes');
        const out = src.slice(start, i) + "'".repeat(q - 3); i += q; return out;
      }
      if (!ml && src[i] === "'") return src.slice(start, i++);
      if (!ml && (src[i] === '\n' || src[i] === '\r')) fail('unterminated literal string');
      i += 1;
    }
    fail('unterminated literal string');
  };
  const parseKey = () => {
    skipWs();
    if (i >= len) fail('expected key');
    if (src[i] === '"') return parseBasic(false);
    if (src[i] === "'") return parseLiteral(false);
    const start = i;
    while (i < len && /[A-Za-z0-9_-]/.test(src[i])) i += 1;
    if (i === start) fail(`invalid key start '${src[i]}'`);
    return src.slice(start, i);
  };
  const parseKeyPath = () => {
    const keys = [parseKey()];
    while ((skipWs(), src[i] === '.')) { i += 1; keys.push(parseKey()); }
    return keys;
  };
  const assign = (base, keys, value) => {
    let node = base;
    for (let k = 0; k < keys.length - 1; k += 1) {
      const key = keys[k];
      if (!Object.hasOwn(node, key)) {
        const next = {}; dotted.add(next); setProp(node, key, next); node = next;
      } else {
        const ex = node[key];
        if (!isPlainObject(ex) || closed.has(ex) || defined.has(ex)) fail(`cannot assign dotted key through '${key}'`);
        node = ex;
      }
    }
    const leaf = keys[keys.length - 1];
    if (Object.hasOwn(node, leaf)) fail(`duplicate key '${leaf}'`);
    setProp(node, leaf, value);
  };
  const parseValue = () => {
    skipWs();
    if (i >= len) fail('expected value');
    const ch = src[i];
    if (ch === '"') return parseBasic(src.startsWith('"""', i));
    if (ch === "'") return parseLiteral(src.startsWith("'''", i));
    if (ch === '[') {
      i += 1; const arr = [];
      for (;;) {
        skipGap();
        if (i >= len) fail('unterminated array');
        if (src[i] === ']') { i += 1; return arr; }
        arr.push(parseValue()); skipGap();
        if (src[i] === ',') { i += 1; continue; }
        if (src[i] === ']') { i += 1; return arr; }
        fail(`expected ',' or ']' in array, got '${src[i]}'`);
      }
    }
    if (ch === '{') {
      i += 1; const tbl = {}; closed.add(tbl); skipWs();
      if (src[i] === '}') { i += 1; return tbl; }
      for (;;) {
        const keys = parseKeyPath(); skipWs();
        if (src[i] !== '=') fail("expected '=' in inline table");
        i += 1; assign(tbl, keys, parseValue()); skipWs();
        if (src[i] === ',') { i += 1; continue; }
        if (src[i] === '}') { i += 1; return tbl; }
        fail(`expected ',' or '}' in inline table, got '${src[i]}'`);
      }
    }
    const start = i;
    while (i < len && !/[\s,\]}#]/.test(src[i])) i += 1;
    const tok = src.slice(start, i);
    if (!tok) fail(`unexpected token '${ch}'`);
    if (tok === 'true' || tok === 'false') return tok === 'true';
    if (/^[+-]?(?:0x[0-9a-fA-F_]+|0o[0-7_]+|0b[01_]+|\d[\d_]*)$/.test(tok)) {
      const n = Number(tok.replace(/_/g, ''));
      if (Number.isNaN(n)) fail(`invalid integer '${tok}'`);
      return n;
    }
    if (/^[+-]?(?:\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d[\d_]*)?|inf|nan)$/.test(tok)) {
      const c = tok.replace(/_/g, '');
      return c === 'inf' || c === '+inf' ? Infinity : c === '-inf' ? -Infinity : c.endsWith('nan') ? NaN : Number(c);
    }
    if (/^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})?)?$/i.test(tok)) return tok;
    fail(`unsupported value token '${tok}'`);
  };
  const resolveParent = (keys, isArr) => {
    let node = root;
    for (let k = 0; k < keys.length - 1; k += 1) {
      const key = keys[k];
      if (!Object.hasOwn(node, key)) { const next = {}; setProp(node, key, next); node = next; }
      else if (arrays.has(node[key])) node = node[key][node[key].length - 1];
      else if (isPlainObject(node[key]) && !closed.has(node[key])) node = node[key];
      else fail(`cannot traverse into '${key}'`);
    }
    const last = keys[keys.length - 1];
    if (isArr) {
      if (!Object.hasOwn(node, last)) { const list = []; arrays.add(list); setProp(node, last, list); }
      else if (!arrays.has(node[last])) fail(`'${last}' already defined as non-array table`);
      const elem = {}; defined.add(elem); node[last].push(elem); return elem;
    }
    if (!Object.hasOwn(node, last)) { const tbl = {}; defined.add(tbl); setProp(node, last, tbl); return tbl; }
    const ex = node[last];
    if (!isPlainObject(ex) || defined.has(ex) || closed.has(ex) || dotted.has(ex)) {
      fail(`table '${keys.join('.')}' redefined or conflicts with existing value`);
    }
    defined.add(ex); return ex;
  };
  while (i < len) {
    skipGap();
    if (i >= len) break;
    if (src[i] === '[') {
      const isArr = src.startsWith('[[', i); i += isArr ? 2 : 1;
      const keys = parseKeyPath(); skipWs();
      if (isArr ? !src.startsWith(']]', i) : src[i] !== ']') fail(isArr ? "expected ']]'" : "expected ']'");
      i += isArr ? 2 : 1; skipTail(); current = resolveParent(keys, isArr);
    } else {
      const keys = parseKeyPath(); skipWs();
      if (src[i] !== '=') fail("expected '='");
      i += 1; const val = parseValue(); skipTail(); assign(current, keys, val);
    }
  }
  return root;
}

export function parseIssDefines(text) {
  const src = text.replace(/^\uFEFF/, '').replace(/\r\n/g, '\n');
  const defines = {};
  for (const line of src.split('\n')) {
    const m = /^[ \t]*#define[ \t]+([A-Za-z_][A-Za-z0-9_]*)[ \t]+"([^"]*)"[ \t]*(?:;.*)?$/.exec(line);
    if (!m) continue;
    const [, name, value] = m;
    if (Object.hasOwn(defines, name)) {
      throw new VersionProbeError(`ISS duplicate #define '${name}'`);
    }
    setProp(defines, name, value);
  }
  return defines;
}

export function maskFencedBlocks(text) {
  const out = [];
  let fenceChar = null, fenceLength = 0;
  for (const line of text.match(/[^\r\n]*(?:\r\n|\n|\r)?/g)) {
    if (line === '') continue;
    const body = line.replace(/[\r\n]+$/, '');
    const newline = line.slice(body.length);
    const marker = FENCE_RE.exec(body);
    if (fenceChar === null) {
      if (marker !== null) {
        fenceChar = marker[1][0]; fenceLength = marker[1].length;
        out.push(' '.repeat(body.length) + newline); continue;
      }
      out.push(line); continue;
    }
    if (marker !== null && marker[1][0] === fenceChar && marker[1].length >= fenceLength && marker[2].trim() === '') {
      fenceChar = null; fenceLength = 0;
    }
    out.push(' '.repeat(body.length) + newline);
  }
  return out.join('');
}

function isValidCalendarDate(y, m, d) {
  if (m < 1 || m > 12 || d < 1 || d > 31) return false;
  const dt = new Date(Date.UTC(y, m - 1, d));
  return dt.getUTCFullYear() === y && dt.getUTCMonth() === m - 1 && dt.getUTCDate() === d;
}

function formatUtcIsoDate(ms) {
  const dt = new Date(ms);
  return `${String(dt.getUTCFullYear()).padStart(4, '0')}-${String(dt.getUTCMonth() + 1).padStart(2, '0')}-${String(dt.getUTCDate()).padStart(2, '0')}`;
}

export function parseChangelogHeadings(text) {
  return [...maskFencedBlocks(text).matchAll(CHANGELOG_HEADING_RE)].map((match) => {
    const trailing = match[2].trim();
    const dateMatch = HEADING_DATE_RE.exec(trailing);
    return { version: match[1], rawDate: dateMatch ? dateMatch[1] : null, trailing };
  });
}

function releaseOrderKey(version) {
  const match = VERSION_CORE_RE.exec(version);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3]), match[4] ? 0 : 1] : null;
}

const compareKeys = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2] || a[3] - b[3];

export function parseReferenceDate(raw) {
  const m = ISO_OFFSET_RE.exec(raw);
  if (!m) throw new VersionProbeError(`--changelog-date-from には UTC オフセット付きの ISO8601 が必要です (${JSON.stringify(raw)})`);
  const [y, mo, d, h, mi, s] = [m[1], m[2], m[3], m[4], m[5], m[6] || '0'].map(Number);
  if (!isValidCalendarDate(y, mo, d) || h > 23 || mi > 59 || s > 59) {
    throw new VersionProbeError(`--changelog-date-from を ISO8601 として解釈できません (${JSON.stringify(raw)})`);
  }
  const fracMs = m[7] ? Number(`0.${m[7]}`) * 1000 : 0;
  let offsetMin = 0;
  if (m[8].toUpperCase() !== 'Z') {
    const sign = m[8][0] === '-' ? -1 : 1;
    const digits = m[8].slice(1).replace(':', '');
    const oh = Number(digits.slice(0, 2)), om = Number(digits.slice(2, 4));
    if (oh > 23 || om > 59) throw new VersionProbeError(`--changelog-date-from のタイムゾーンオフセットが不正です (${JSON.stringify(raw)})`);
    offsetMin = sign * (oh * 60 + om);
  }
  return formatUtcIsoDate(Date.UTC(y, mo - 1, d, h, mi, s) + fracMs - offsetMin * 60_000 + JST_OFFSET_MS);
}

function checkBumpDirection(expectedVersion, headings) {
  const target = releaseOrderKey(expectedVersion);
  if (target === null) return [];
  if (VERSION_SUFFIX_RE.test(expectedVersion)) {
    return [`${CHANGELOG_PATH}: pre-release / build 識別子付きのバージョン (${expectedVersion}) はバンプ方向検査に未対応です`];
  }
  let highest = null;
  for (const h of headings) {
    if (h.version === expectedVersion) continue;
    const key = releaseOrderKey(h.version);
    if (key !== null && (highest === null || compareKeys(key, highest.key) > 0)) highest = { key, version: h.version };
  }
  return highest !== null && compareKeys(target, highest.key) <= 0
    ? [`${CHANGELOG_PATH}: バンプ方向が不正です — タグ ${expectedVersion} は既存の最新リリース ${highest.version} より新しくありません`]
    : [];
}

export function checkChangelogHeading(repoRoot, expectedVersion, referenceDate) {
  const file = path.join(repoRoot, CHANGELOG_PATH);
  let text;
  try { text = fs.readFileSync(file, 'utf8'); } catch (err) { throw new VersionProbeError(`${file}: 読み込めません (${err.message})`); }
  const headings = parseChangelogHeadings(text);
  const matched = headings.filter((h) => h.version === expectedVersion);
  if (matched.length === 0) {
    return [`${CHANGELOG_PATH}: バージョン ${expectedVersion} の節がありません (検出した見出し: ${headings.map((h) => h.version).join(', ') || '(見出しなし)'})`];
  }
  if (matched.length > 1) return [`${CHANGELOG_PATH}: バージョン ${expectedVersion} の節が ${matched.length} 個あります (1 個であるべき)`];
  const problems = [];
  let validHeadingDate = null;
  const { rawDate, trailing } = matched[0];
  if (rawDate === null) {
    const detail = trailing ? `日付として読めない文字列が続いています (${JSON.stringify(trailing)})` : '日付がありません';
    problems.push(`${CHANGELOG_PATH}: 見出し \`## [${expectedVersion}]\` に${detail} (\`## [${expectedVersion}] - YYYY-MM-DD\` の形で、タグを打つ日を ${CHANGELOG_TIMEZONE_NAME} で書く)`);
  } else {
    const [y, m, d] = rawDate.split('-').map(Number);
    if (!isValidCalendarDate(y, m, d)) problems.push(`${CHANGELOG_PATH}: 見出しの日付 ${JSON.stringify(rawDate)} が暦日として不正です`);
    else validHeadingDate = rawDate;
  }
  if (validHeadingDate !== null && referenceDate !== null && validHeadingDate !== referenceDate) {
    problems.push(`${CHANGELOG_PATH}: 見出し日付 ${validHeadingDate} がタグを打つ日 ${referenceDate} (${CHANGELOG_TIMEZONE_NAME}) と一致しません`);
  }
  problems.push(...checkBumpDirection(expectedVersion, headings));
  return problems;
}

export function fieldLabel(location, keys) {
  const described = keys.reduce((acc, k) => (k === '' ? `${acc}[""]` : acc ? `${acc}.${k}` : k), '');
  if (!location.select) return described;
  const [arrayKey, field, expected] = location.select;
  return `${arrayKey}[${field}=${expected}].${described}`;
}

function loadStructuredFile(filePath, fmt) {
  let raw;
  try { raw = fs.readFileSync(filePath, 'utf8'); } catch (err) { throw new VersionProbeError(`${filePath}: 読み込めません (${err.message})`); }
  try { return fmt === 'toml' ? parseToml(raw) : fmt === 'iss' ? parseIssDefines(raw) : JSON.parse(raw); } catch (err) {
    throw new VersionProbeError(`${filePath}: パースできません (${err.message})`);
  }
}

const escapeRegExp = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const SEMVER_CAPTURE = '(?<version>\\d+\\.\\d+\\.\\d+(?:[-+][0-9A-Za-z.-]+)?)';

function buildDownloadDocPatterns(urlTemplate) {
  const parts = urlTemplate.split('<version>');
  if (parts.length !== 2) {
    throw new VersionProbeError(`invalid download-doc template: ${urlTemplate}`);
  }
  const [prefix, suffix] = parts;
  const fileNameTemplate = urlTemplate.slice(urlTemplate.lastIndexOf('/') + 1);
  const fileParts = fileNameTemplate.split('<version>');
  if (fileParts.length !== 2) {
    throw new VersionProbeError(`invalid download-doc filename template: ${fileNameTemplate}`);
  }
  const [filePrefix, fileSuffix] = fileParts;
  return {
    urlRe: new RegExp(`(?<![A-Za-z0-9_./:?=&%-])${escapeRegExp(prefix)}${SEMVER_CAPTURE}${escapeRegExp(suffix)}(?![A-Za-z0-9_-]|\\.[A-Za-z0-9])`),
    fileRe: new RegExp(`(?<![A-Za-z0-9_.-])${escapeRegExp(filePrefix)}${SEMVER_CAPTURE}${escapeRegExp(fileSuffix)}(?![A-Za-z0-9_-]|\\.(?!sha256(?![A-Za-z0-9_-]|\\.[A-Za-z0-9]))[A-Za-z0-9])`, 'g'),
  };
}

export function collectVersions(repoRoot) {
  const collected = [];
  for (const loc of VERSION_LOCATIONS) {
    if (loc.fmt === 'download-doc') {
      const filePath = path.join(repoRoot, loc.path);
      let text;
      try { text = fs.readFileSync(filePath, 'utf8'); } catch (err) { throw new VersionProbeError(`${filePath}: 読み込めません (${err.message})`); }
      const masked = maskFencedBlocks(text);
      for (const keys of loc.keys) {
        const [urlTemplate] = keys;
        const { urlRe, fileRe } = buildDownloadDocPatterns(urlTemplate);
        if (!urlRe.test(masked)) {
          throw new VersionProbeError(`${loc.path}: ダウンロード URL (${urlTemplate}) が見つかりません`);
        }
        const versions = [...masked.matchAll(fileRe)].map((m) => m.groups.version);
        if (versions.length === 0) {
          throw new VersionProbeError(`${loc.path}: ダウンロードファイル名からバージョンを抽出できません (${urlTemplate})`);
        }
        const label = `${loc.path} (${fieldLabel(loc, keys)})`;
        if (new Set(versions).size === 1) {
          collected.push([label, versions[0]]);
        } else {
          versions.forEach((version, idx) => collected.push([`${label} #${idx + 1}`, version]));
        }
      }
      continue;
    }
    let root = loadStructuredFile(path.join(repoRoot, loc.path), loc.fmt);
    if (loc.select) {
      const [arrayKey, field, expected] = loc.select;
      const entries = isPlainObject(root) && Object.hasOwn(root, arrayKey) ? root[arrayKey] : undefined;
      if (!Array.isArray(entries)) throw new VersionProbeError(`${loc.path}: ${arrayKey} が配列ではありません`);
      const matched = entries.filter((e) => isPlainObject(e) && Object.hasOwn(e, field) && e[field] === expected);
      if (matched.length !== 1) {
        throw new VersionProbeError(`${loc.path}: ${arrayKey} に ${field}=${JSON.stringify(expected)} の要素が ${matched.length} 個あります (1 個であるべき)`);
      }
      root = matched[0];
    }
    for (const keys of loc.keys) {
      const label = `${loc.path} (${fieldLabel(loc, keys)})`;
      let node = root;
      for (const key of keys) {
        if (!isPlainObject(node) || !Object.hasOwn(node, key)) throw new VersionProbeError(`${loc.path}: フィールド ${label} が存在しません`);
        node = node[key];
      }
      if (typeof node !== 'string') throw new VersionProbeError(`${loc.path}: フィールド ${label} が文字列ではありません (${JSON.stringify(node)})`);
      collected.push([label, node]);
    }
  }
  return collected;
}

function parseArgs(argv) {
  const opts = { repoRoot: path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'), tag: null, changelogDateFrom: null, githubOutput: false, listPaths: false };
  for (let idx = 0; idx < argv.length; idx += 1) {
    const arg = argv[idx];
    if (arg === '--github-output') opts.githubOutput = true;
    else if (arg === '--list-paths') opts.listPaths = true;
    else if (arg === '--repo-root' || arg === '--tag' || arg === '--changelog-date-from') {
      if (idx + 1 >= argv.length) throw new VersionProbeError(`option ${arg} requires a value`);
      const val = argv[++idx];
      if (arg === '--repo-root') opts.repoRoot = path.resolve(val);
      else if (arg === '--tag') opts.tag = val;
      else opts.changelogDateFrom = val;
    } else throw new VersionProbeError(`unknown argument: ${arg}`);
  }
  return opts;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const env = io.env || process.env;
  let args;
  try { args = parseArgs(argv); } catch (err) { stdout(`::error::${err.message}\n`); return 2; }
  if (args.listPaths) {
    stdout(`${[...new Set(VERSION_LOCATIONS.map((loc) => loc.path))].join('\n')}\n`);
    return 0;
  }
  if (args.changelogDateFrom !== null && args.tag === null) {
    stdout('::error::--changelog-date-from は --tag と併用してください (単独指定では CHANGELOG 日付検査が発火しません)\n');
    return 2;
  }
  let collected;
  try { collected = collectVersions(args.repoRoot); } catch (err) { stdout(`::error::バージョン検査に失敗しました: ${err.message}\n`); return 2; }
  for (const [label, version] of collected) stdout(`${label}: ${version}\n`);
  const groups = new Map();
  for (const [label, version] of collected) groups.set(version, [...(groups.get(version) || []), label]);
  let failed = false;
  if (groups.size > 1) {
    stdout(`::error::バージョンが ${groups.size} 種類に分裂しています\n`);
    for (const [ver, labels] of [...groups.entries()].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0))) {
      stdout(`::error::version "${ver}" at: ${labels.sort().join(', ')}\n`);
    }
    failed = true;
  }
  for (const [label, version] of collected) {
    if (label.includes('https://clip.allaganeye.cc/downloads/') && VERSION_SUFFIX_RE.test(version)) {
      stdout(`::error::${label}: ダウンロード URL は pre-release / build 識別子付きバージョン (${version}) に未対応です (functions/downloads/[[path]].js が 404 を返す)\n`);
      failed = true;
    }
  }
  let resolved = collected[0][1];
  if (args.tag !== null) {
    const expected = args.tag.startsWith('v') ? args.tag.slice(1) : args.tag;
    const stale = collected.filter(([, v]) => v !== expected).map(([l]) => l).sort();
    if (stale.length > 0) {
      stdout(`::error::tag "${args.tag}" (= ${expected}) と一致しない箇所があります: ${stale.join(', ')}\n`);
      failed = true;
    }
    resolved = expected;
    let referenceDate = null, problems;
    try {
      referenceDate = args.changelogDateFrom !== null ? parseReferenceDate(args.changelogDateFrom) : null;
      problems = checkChangelogHeading(args.repoRoot, expected, referenceDate);
    } catch (err) {
      stdout(`::error::CHANGELOG 検査に失敗しました: ${err.message}\n`);
      return 2;
    }
    if (referenceDate !== null) stdout(`CHANGELOG 見出し日付の基準日: ${referenceDate} (${CHANGELOG_TIMEZONE_NAME}, from ${args.changelogDateFrom})\n`);
    for (const p of problems) stdout(`::error::${p}\n`);
    if (problems.length > 0) failed = true;
  }
  if (failed) return 1;
  stdout(`OK: 全 ${collected.length} 箇所が ${resolved} で一致しています\n`);
  if (args.githubOutput) {
    const target = env.GITHUB_OUTPUT || '';
    if (!target) { stdout('::error::--github-output 指定時は $GITHUB_OUTPUT が必要です\n'); return 2; }
    fs.appendFileSync(target, `version=${resolved}\n`, 'utf8');
  }
  return 0;
}

function isMain(metaUrl) {
  if (!process.argv[1]) return false;
  const selfPath = fileURLToPath(metaUrl), argvPath = path.resolve(process.argv[1]);
  try { return fs.realpathSync(selfPath) === fs.realpathSync(argvPath); } catch { return selfPath === argvPath; }
}

if (isMain(import.meta.url)) process.exitCode = main();
