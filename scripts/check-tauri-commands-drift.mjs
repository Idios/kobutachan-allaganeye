#!/usr/bin/env node
/**
 * 3-way Tauri command drift checker: Rust (`gui/src-tauri/src/`), doc (`docs/tauri-commands.md`),
 * and TS bindings (`gui/src/types/tauri-bindings.generated.ts`).
 * Node.js stdlib port of `scripts/check_tauri_commands_drift.py`.
 * Exit codes: 0 = match, 1 = drift / duplicates, 2 = structural error.
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;

const RUST_SRC_DIR = 'gui/src-tauri/src';
const DOC_PATH = 'docs/tauri-commands.md';
const TS_BINDINGS_PATH = 'gui/src/types/tauri-bindings.generated.ts';

const RUST_CHAR_RE = /'(?:\\.|[^'\\\n])'/y;
const RUST_RAW_STR_RE = /r(#*)"/y;
const TAURI_COMMAND_ATTR_RE = /#\[\s*tauri\s*::\s*command(?:\s*\([^)]*\))?\s*\]/g;
const CFG_TEST_RE = /#\[\s*cfg\s*\(\s*test\s*\)\s*\]/g;
const CFG_TEST_MOD_RE = /\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{/y;
const FN_AFTER_ATTRS_RE = /(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\b/y;
const DOC_COMMAND_ROW_RE = /^\|[ \t]*[0-9]+[ \t]*\|[ \t]*`([^`]+)`[ \t]*\|/;
const FENCE_RE = /^[ \t]*(?:>[ \t]*)*(?:```|~~~)/;
const TS_COMMANDS_HEADER_RE = /export\s+const\s+commands\s*=\s*\{/;
const TS_INVOKE_TOKEN_RE = /\b__TAURI_INVOKE\b/g;
const TS_INVOKE_ARG_RE = /\(\s*"([^"]+)"/y;

export class GuardStructureError extends Error {
  constructor(message) { super(message); this.name = 'GuardStructureError'; }
}

function toExtendedPath(p) {
  if (process.platform !== 'win32') return p;
  const resolved = path.resolve(p);
  if (resolved.startsWith('\\\\?\\') || resolved.startsWith('\\\\.\\')) return resolved;
  return resolved.startsWith('\\\\') ? `\\\\?\\UNC${resolved.slice(1)}` : `\\\\?\\${resolved}`;
}

const isFile = (p) => { try { return fs.statSync(toExtendedPath(p)).isFile(); } catch { return false; } };
const readText = (p) => { try { return fs.readFileSync(toExtendedPath(p), 'utf8'); } catch (e) { throw new GuardStructureError(`読み込めない: ${p} (${e.message})`); } };
const sortAscii = (arr) => [...arr].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));

function collectRsFiles(rootDir) {
  const results = [];
  const walk = (dir) => {
    let entries; try { entries = fs.readdirSync(toExtendedPath(dir), { withFileTypes: true }); } catch { return; }
    for (const e of entries) {
      const full = path.join(dir, e.name);
      if (e.isDirectory()) walk(full);
      else if (e.isFile() && e.name.endsWith('.rs')) results.push(full);
    }
  };
  walk(rootDir);
  return results.sort();
}

export function stripRustCommentsAndStrings(source) {
  const out = [...source], n = source.length;
  const blank = (idx) => { if (source[idx] !== '\n') out[idx] = ' '; };
  for (let i = 0; i < n; ) {
    const ch = source[i];
    if (ch === '/' && source[i + 1] === '/') {
      while (i < n && source[i] !== '\n') { out[i] = ' '; i += 1; }
    } else if (ch === '/' && source[i + 1] === '*') {
      let depth = 1; out[i] = ' '; out[i + 1] = ' '; i += 2;
      while (i < n && depth > 0) {
        if (source[i] === '/' && source[i + 1] === '*') { depth += 1; out[i] = ' '; out[i + 1] = ' '; i += 2; }
        else if (source[i] === '*' && source[i + 1] === '/') { depth -= 1; out[i] = ' '; out[i + 1] = ' '; i += 2; }
        else { blank(i); i += 1; }
      }
    } else if (ch === "'") {
      RUST_CHAR_RE.lastIndex = i; const m = RUST_CHAR_RE.exec(source);
      if (m) { for (let j = i; j < m.index + m[0].length; j += 1) out[j] = ' '; i += m[0].length; } else i += 1;
    } else if (ch === 'r') {
      RUST_RAW_STR_RE.lastIndex = i; const m = RUST_RAW_STR_RE.exec(source);
      if (m) {
        const term = `"${m[1]}`, found = source.indexOf(term, i + m[0].length);
        const end = found === -1 ? n : found + term.length;
        for (let j = i; j < end; j += 1) blank(j);
        i = end;
      } else i += 1;
    } else if (ch === '"') {
      out[i++] = ' ';
      while (i < n) {
        if (source[i] === '\\') { out[i] = ' '; if (i + 1 < n) blank(i + 1); i += 2; continue; }
        if (source[i] === '"') { out[i++] = ' '; break; }
        blank(i); i += 1;
      }
    } else i += 1;
  }
  return out.join('');
}

export function stripCfgTestModules(source) {
  const out = [...source];
  for (const m of source.matchAll(CFG_TEST_RE)) {
    CFG_TEST_MOD_RE.lastIndex = m.index + m[0].length;
    const head = CFG_TEST_MOD_RE.exec(source);
    if (!head) continue;
    let i = head.index + head[0].length - 1, depth = 0;
    while (i < source.length) {
      if (source[i] === '{') depth += 1;
      else if (source[i] === '}') { depth -= 1; if (depth === 0) { i += 1; break; } }
      i += 1;
    }
    for (let j = m.index; j < Math.min(i, source.length); j += 1) if (source[j] !== '\n') out[j] = ' ';
  }
  return out.join('');
}

function skipAttribute(source, start) {
  let bracket = 1, paren = 0;
  for (let i = start + 2; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === '(') paren += 1;
    else if (ch === ')' && paren > 0) paren -= 1;
    else if (ch === '[') bracket += 1;
    else if (ch === ']') { bracket -= 1; if (bracket === 0) return i + 1; }
  }
  throw new GuardStructureError(`属性 \`#[...\` が閉じられていない (offset=${start})。`);
}

export function extractTauriCommands(source, relativePath) {
  const cleaned = stripCfgTestModules(stripRustCommentsAndStrings(source)), commands = [];
  for (const m of cleaned.matchAll(TAURI_COMMAND_ATTR_RE)) {
    let pos = m.index + m[0].length;
    while (pos < cleaned.length) {
      while (pos < cleaned.length && /\s/.test(cleaned[pos])) pos += 1;
      if (cleaned.startsWith('#[', pos)) { pos = skipAttribute(cleaned, pos); continue; }
      break;
    }
    FN_AFTER_ATTRS_RE.lastIndex = pos;
    const fnMatch = FN_AFTER_ATTRS_RE.exec(cleaned);
    if (!fnMatch) {
      const lineno = cleaned.slice(0, m.index).split('\n').length;
      throw new GuardStructureError(`${relativePath}:${lineno}: \`#[tauri::command]\` の直後に \`fn\` 宣言が見つからない。`);
    }
    commands.push(fnMatch[1]);
  }
  return commands;
}

export function extractDocCommands(docText) {
  const lines = docText.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n'), names = [];
  let inside = false, openedAt = 0;
  for (let i = 0; i < lines.length; i += 1) {
    if (FENCE_RE.test(lines[i])) { inside = !inside; openedAt = inside ? i + 1 : 0; continue; }
    if (inside) continue;
    const m = DOC_COMMAND_ROW_RE.exec(lines[i]);
    if (m && m[1].trim()) names.push(m[1].trim());
  }
  if (inside) throw new GuardStructureError(`${DOC_PATH}:${openedAt}: 開いた code fence が閉じられていない。`);
  return names;
}

function skipJsString(source, start) {
  const quote = source[start];
  for (let i = start + 1; i < source.length; ) {
    if (source[i] === '\\') i += 2;
    else if (source[i] === quote) return i + 1;
    else i += 1;
  }
  return source.length;
}

export function stripTsCommentsAndNonInvokeStrings(source) {
  const out = [...source];
  for (let i = 0; i < source.length; ) {
    const ch = source[i];
    if (ch === '/' && source[i + 1] === '/') { while (i < source.length && source[i] !== '\n') { out[i] = ' '; i += 1; } }
    else if (ch === '/' && source[i + 1] === '*') {
      out[i] = ' '; out[i + 1] = ' '; i += 2;
      while (i < source.length) {
        if (source[i] === '*' && source[i + 1] === '/') { out[i] = ' '; out[i + 1] = ' '; i += 2; break; }
        if (source[i] !== '\n') out[i] = ' ';
        i += 1;
      }
    } else if (ch === '"' || ch === "'" || ch === '`') i = skipJsString(source, i);
    else i += 1;
  }
  return out.join('');
}

function skipTsGenericArgs(source, start) {
  let depth = 1;
  for (let i = start + 1; i < source.length; ) {
    const ch = source[i];
    if (ch === '"' || ch === "'" || ch === '`') { i = skipJsString(source, i); continue; }
    if (ch === '=' && source[i + 1] === '>') { i += 2; continue; }
    if (ch === '<') depth += 1;
    else if (ch === '>') { depth -= 1; if (depth === 0) return i + 1; }
    i += 1;
  }
  throw new GuardStructureError(`${TS_BINDINGS_PATH} の \`__TAURI_INVOKE<...>\` が閉じられていない (offset=${start})。`);
}

export function extractTsBindingCommands(tsText) {
  const cleaned = stripTsCommentsAndNonInvokeStrings(tsText);
  const header = TS_COMMANDS_HEADER_RE.exec(cleaned);
  if (!header) throw new GuardStructureError(`${TS_BINDINGS_PATH} に \`export const commands = {\` ブロックが見つからない。`);
  let end = null, depth = 0;
  for (let i = header.index + header[0].length - 1; i < cleaned.length; ) {
    const ch = cleaned[i];
    if (ch === '"' || ch === "'" || ch === '`') { i = skipJsString(cleaned, i); continue; }
    if (ch === '{') depth += 1;
    else if (ch === '}') { depth -= 1; if (depth === 0) { end = i + 1; break; } }
    i += 1;
  }
  if (end === null) throw new GuardStructureError(`${TS_BINDINGS_PATH} の \`export const commands = { ... }\` が閉じられていない。`);
  const body = cleaned.slice(header.index + header[0].length, end - 1), commands = [];
  for (const m of body.matchAll(TS_INVOKE_TOKEN_RE)) {
    let pos = m.index + m[0].length;
    while (pos < body.length && /\s/.test(body[pos])) pos += 1;
    if (body[pos] === '<') { pos = skipTsGenericArgs(body, pos); while (pos < body.length && /\s/.test(body[pos])) pos += 1; }
    TS_INVOKE_ARG_RE.lastIndex = pos;
    const arg = TS_INVOKE_ARG_RE.exec(body);
    if (arg && arg[1].trim()) commands.push(arg[1].trim());
  }
  return commands;
}

export function checkDrift(repoRoot) {
  const docPath = path.join(repoRoot, DOC_PATH);
  if (!isFile(docPath)) throw new GuardStructureError(`${DOC_PATH} が存在しない。`);
  const docCommands = extractDocCommands(readText(docPath));
  if (docCommands.length === 0) throw new GuardStructureError(`${DOC_PATH} の表からコマンド名を 1 件も取り出せなかった。`);
  const tsPath = path.join(repoRoot, TS_BINDINGS_PATH);
  if (!isFile(tsPath)) throw new GuardStructureError(`${TS_BINDINGS_PATH} が存在しない。`);
  const tsCommands = extractTsBindingCommands(readText(tsPath));
  if (tsCommands.length === 0) throw new GuardStructureError(`${TS_BINDINGS_PATH} からコマンド名を 1 件も取り出せなかった。`);
  const rustPaths = collectRsFiles(path.join(repoRoot, RUST_SRC_DIR));
  if (rustPaths.length === 0) throw new GuardStructureError(`Rust ソースが 1 件も見つからない (${RUST_SRC_DIR})。`);
  const rustLocs = new Map();
  for (const rsPath of rustPaths) {
    const rel = path.relative(repoRoot, rsPath).split(path.sep).join('/');
    for (const name of extractTauriCommands(readText(rsPath), rel)) {
      rustLocs.set(name, [...(rustLocs.get(name) || []), rel]);
    }
  }
  if (rustLocs.size === 0) throw new GuardStructureError(`${RUST_SRC_DIR} から \`#[tauri::command]\` が 1 件も見つからない。`);
  const problems = [];
  for (const name of sortAscii(rustLocs.keys())) if (rustLocs.get(name).length > 1) problems.push(`Rust 側でコマンド \`${name}\` が重複定義されている: ${JSON.stringify(rustLocs.get(name))}`);
  const countMap = (list) => list.reduce((m, k) => m.set(k, (m.get(k) || 0) + 1), new Map());
  const docCounts = countMap(docCommands), tsCounts = countMap(tsCommands);
  for (const name of sortAscii(docCounts.keys())) if (docCounts.get(name) > 1) problems.push(`${DOC_PATH} でコマンド \`${name}\` が ${docCounts.get(name)} 回記載されている`);
  for (const name of sortAscii(tsCounts.keys())) if (tsCounts.get(name) > 1) problems.push(`${TS_BINDINGS_PATH} でコマンド \`${name}\` が ${tsCounts.get(name)} 回定義されている`);
  const diff = (a, b) => sortAscii([...a].filter((x) => !b.has(x)));
  const rSet = new Set(rustLocs.keys()), dSet = new Set(docCounts.keys()), tSet = new Set(tsCounts.keys());
  for (const [list, label] of [
    [diff(rSet, dSet), `Rust 側にのみ存在 (${DOC_PATH} に未記載)`],
    [diff(dSet, rSet), `${DOC_PATH} にのみ存在 (Rust 側に未定義)`],
    [diff(rSet, tSet), `Rust 側にのみ存在 (${TS_BINDINGS_PATH} に未生成)`],
    [diff(tSet, rSet), `${TS_BINDINGS_PATH} にのみ存在 (Rust 側に未定義)`],
  ]) if (list.length > 0) problems.push(`${label}: ${JSON.stringify(list)}`);
  return { exitCode: problems.length > 0 ? EXIT_DRIFT : EXIT_OK, problems, count: rSet.size };
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s)), stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = path.resolve(argv[++i]);
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  let res; try { res = checkDrift(repoRoot); } catch (err) { stderr(`ERROR: 検査自体が壊れている: ${err.message}\n`); return EXIT_STRUCTURAL; }
  if (res.exitCode === EXIT_DRIFT) {
    stderr(`::error::Tauri command drift detected (3-way check). Sync ${RUST_SRC_DIR}, ${DOC_PATH}, and ${TS_BINDINGS_PATH}.\n`);
    for (const p of res.problems) stderr(`  - ${p}\n`);
    return EXIT_DRIFT;
  }
  stdout(`OK: ${res.count} tauri commands matched across Rust, doc, and TS bindings (name-level 3-way match)\n`);
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
