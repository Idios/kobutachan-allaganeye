#!/usr/bin/env node
// 宣言カタログ (`docs/declaration-catalog.md`) の自己整合を検査する。
// Node.js stdlib port of `scripts/check_declarations.py` (Rust/Node SSoT 版)。
// exit code: 0 = 自己整合 / 1 = 食い違い / 2 = 構造エラー (header 不在・0 行・セル数不一致・引数不正)

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const COLUMNS = Object.freeze(['id', '事実', 'SSoT', '複製 spot', 'mode', 'gate', 'status']);
export const MODES = Object.freeze(new Set(['generated', 'checked', 'runtime-extract', 'prose-only']));
export const ID_RE = /^[a-z0-9]+(-[a-z0-9]+)*$/;
export const STATUS_RE = /^(active|planned:[0-9]+)$/;
export const GATE_RE = /^(none|ci:[^:]+(?::.+)?|script:([^:]+)::([A-Za-z_][A-Za-z0-9_]*))$/;
export const BUILTIN_OPTIONS = Object.freeze(new Set(['--help', '--install-completion', '--show-completion']));
export const KNOWN_ROOTS = Object.freeze(new Set(['allaganeye', 'crates', 'docs', 'functions', 'gui', 'obs-plugin', 'scripts', 'tests', 'schemas', 'plans', '.agents', '.claude', '.github']));
export const PATH_BASES = Object.freeze(['', 'gui/', 'gui/src-tauri/', '.agents/skills/', 'docs/superpowers/', 'docs/']);
export const PATH_REF_EXCLUDED = Object.freeze(new Set(['docs/v030-baseline-audit.md']));
export const LINE_REF_DOC_GLOBS = Object.freeze(['AGENTS.md', 'docs/*.md', '.agents/skills/*/SKILL.md']);
export const LINE_REF_RE = /`([A-Za-z0-9_./-]+\.(?:py|md|sh|ts|tsx|yml|rs|mjs)):\d+/g;
export const PATH_TOKEN_RE = /`([A-Za-z0-9_.\-/]+\.(?:py|md|sh|ts|tsx|json|yml|yaml|toml|css|js|mjs|ps1|rs))`/g;
export const INDICATOR_EVENT_DOCS = Object.freeze([
  ['docs/metadata-spec.md', '### `events` 配列', '### '],
  ['docs/cli-spec.md', '## indicators コマンド', '## '],
  ['docs/output-spec.md', '## indicators コマンド出力', '## '],
  ['docs/tauri-commands.md', 'HighlightEvent', null],
  ['docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md', '## 2. スキーマ', '## 3.'],
]);

const SKIP_DIRS = new Set(['.git', 'node_modules', '.venv', 'target', 'dist', 'build', 'test-data', 'mutants.out', 'mutants.out.old', 'poc-image-ops', '__pycache__']);
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });
const asciiCmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const isFile = (p) => { try { return fs.statSync(p).isFile(); } catch { return false; } };
const exists = (p) => { try { fs.statSync(p); return true; } catch { return false; } };
const readUtf8 = (p) => UTF8_FATAL.decode(fs.readFileSync(p));
const splitLines = (text) => (text === '' ? [] : text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').replace(/\n$/, '').split('\n'));
const escapeRe = (s) => s.replace(/[.+^${}()|[\]\\]/g, '\\$&');

export class StructureError extends Error {
  constructor(message) { super(message); this.name = 'StructureError'; }
}

function globToRegExp(pattern) {
  let re = '^';
  for (let i = 0; i < pattern.length; ) {
    if (pattern.startsWith('/**/', i)) { re += '(?:/|/.+/)'; i += 4; }
    else if (pattern.startsWith('/**', i) && i + 3 === pattern.length) { re += '(?:/.*)?'; i += 3; }
    else if (pattern.startsWith('**', i)) { re += '.*'; i += 2; }
    else if (pattern[i] === '*') { re += '[^/]*'; i += 1; }
    else if (pattern[i] === '?') { re += '[^/]'; i += 1; }
    else { re += escapeRe(pattern[i]); i += 1; }
  }
  return new RegExp(`${re}$`);
}

export function matchGlob(root, pattern) {
  const norm = pattern.replace(/\\/g, '/');
  if (!norm.includes('*') && !norm.includes('?')) {
    const abs = path.join(root, ...norm.split('/'));
    return exists(abs) ? [abs] : [];
  }
  const parts = norm.split('/'), litParts = [];
  for (const seg of parts) { if (seg.includes('*') || seg.includes('?')) break; litParts.push(seg); }
  const start = litParts.length > 0 ? path.join(root, ...litParts) : root;
  if (!exists(start)) return [];
  const re = globToRegExp(norm);
  const maxDepth = parts.slice(litParts.length).some((seg) => seg.includes('**')) ? Infinity : parts.length - litParts.length;
  const found = [];
  const visit = (dir, relBase, depth) => {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const entry of entries) {
      if (SKIP_DIRS.has(entry.name)) continue;
      const full = path.join(dir, entry.name), rel = relBase ? `${relBase}/${entry.name}` : entry.name;
      if (re.test(rel)) found.push([rel, full]);
      if (entry.isDirectory() && depth < maxDepth) visit(full, rel, depth + 1);
    }
  };
  visit(start, litParts.join('/'), 1);
  return found.sort((a, b) => asciiCmp(a[0], b[0])).map(([, full]) => full);
}

export function parseCatalog(catalogPath) {
  if (!isFile(catalogPath)) throw new StructureError(`catalog not found: ${catalogPath}`);
  let text;
  try { text = readUtf8(catalogPath); } catch (err) { throw new StructureError(`catalog unreadable: ${err.message}`); }
  const rows = [];
  let headerSeen = false;
  splitLines(text).forEach((raw, idx) => {
    const line = raw.trim();
    if (!line.startsWith('|')) return;
    const cells = line.replace(/^\|+|\|+$/g, '').split('|').map((c) => c.trim());
    if (!headerSeen) {
      if (cells.length === COLUMNS.length && cells.every((c, i) => c === COLUMNS[i])) headerSeen = true;
      return;
    }
    if (cells.every((c) => /^[-: ]*$/.test(c))) return;
    if (cells.length !== COLUMNS.length) throw new StructureError(`line ${idx + 1}: expected ${COLUMNS.length} cells, got ${cells.length}`);
    rows.push(Object.fromEntries(COLUMNS.map((c, i) => [c, cells[i]])));
  });
  if (!headerSeen) throw new StructureError('table header not found');
  if (rows.length === 0) throw new StructureError('scan produced zero rows (checker is broken)');
  return rows;
}

export function jobBlock(text, job) {
  const lines = splitLines(text), start = lines.findIndex((ln) => new RegExp(`^  ${escapeRe(job)}:\\s*$`).test(ln));
  if (start < 0) return null;
  let end = lines.length;
  for (let j = start + 1; j < lines.length; j += 1) if (/^  [A-Za-z0-9_-]+:\s*$/.test(lines[j])) { end = j; break; }
  return lines.slice(start, end).join('\n');
}

export function jobExists(root, job, step = null) {
  for (const wf of matchGlob(root, '.github/workflows/*.yml')) {
    const block = jobBlock(readUtf8(wf), job);
    if (block === null) continue;
    return step === null || block.includes(step) ? [true, ''] : [false, `step not found in job ${job} (${path.basename(wf)}): ${step}`];
  }
  return [false, `job not found in workflows: ${job}`];
}

export function extractSection(text, title) {
  const lines = splitLines(text), re = new RegExp(`^#{2,4} ${escapeRe(title)}`);
  const start = lines.findIndex((ln) => re.test(ln.trim()));
  if (start < 0) return '';
  const level = lines[start].trim().match(/^#+/)[0].length;
  let end = lines.length;
  for (let i = start + 1; i < lines.length; i += 1) {
    const m = /^(#{2,4}) /.exec(lines[i].trim());
    if (m && m[1].length <= level) { end = i; break; }
  }
  return lines.slice(start, end).join('\n');
}

function parseExitCodesRust(root) {
  const errPath = path.join(root, 'crates', 'allaganeye-core', 'src', 'error.rs');
  if (!isFile(errPath)) return null;
  const text = readUtf8(errPath), fnMatch = /\bfn\s+exit_code\s*\(\s*self\s*\)\s*->\s*u8\s*\{/.exec(text);
  if (!fnMatch) return null;
  let i = fnMatch.index + fnMatch[0].length - 1, depth = 0, end = text.length;
  for (; i < text.length; i += 1) {
    if (text[i] === '{') depth += 1;
    else if (text[i] === '}' && --depth === 0) { end = i + 1; break; }
  }
  const codes = new Set([0]);
  for (const m of text.slice(fnMatch.index + fnMatch[0].length, end).matchAll(/Self::[A-Za-z0-9_]+\s*=>\s*(\d+)/g)) codes.add(Number.parseInt(m[1], 10));
  return codes.size > 1 ? codes : null;
}

export function check_exit_codes(root) {
  const agents = path.join(root, 'AGENTS.md');
  if (!isFile(agents)) return ['exit-codes: AGENTS.md が無い'];
  const documented = new Set([...extractSection(readUtf8(agents), 'Exit Codes').matchAll(/^\|\s*(\d+)\s*\|/gm)].map((m) => Number.parseInt(m[1], 10)));
  if (documented.size === 0) return ['exit-codes: AGENTS.md の Exit Codes 表を読めない (走査 0 行 = 検査不能)'];
  const produced = parseExitCodesRust(root);
  if (!produced) return ['exit-codes: crates/allaganeye-core/src/error.rs の exit_code() を読めない (検査不能)'];
  return [
    ...[...produced].filter((x) => !documented.has(x)).sort((a, b) => a - b).map((c) => `exit-codes: exit ${c} は実装にあるが AGENTS.md §Exit Codes に undocumented`),
    ...[...documented].filter((x) => !produced.has(x)).sort((a, b) => a - b).map((c) => `exit-codes: exit ${c} は AGENTS.md にあるが実装で never produced`),
  ];
}

export function compareCliOptions(codeOpts, docOpts, command = null) {
  const prefix = command ? `cli-options: ${command}` : 'cli-options';
  return [
    ...[...codeOpts].filter((x) => !docOpts.has(x)).sort(asciiCmp).map((o) => `${prefix}: ${o} は実装にあるが docs/cli-spec.md に not documented`),
    ...[...docOpts].filter((x) => !codeOpts.has(x)).sort(asciiCmp).map((o) => `${prefix}: ${o} は docs/cli-spec.md にあるが実装で not implemented`),
  ];
}

export function compareCliOptionsPerCommand(runtime, documented) {
  const rtKeys = Object.keys(runtime), docKeys = Object.keys(documented);
  return [
    ...rtKeys.filter((k) => !(k in documented)).sort(asciiCmp).map((c) => `cli-options: command \`${c}\` が実装にあるが docs/cli-spec.md に無い`),
    ...docKeys.filter((k) => !(k in runtime)).sort(asciiCmp).map((c) => `cli-options: command \`${c}\` が docs/cli-spec.md にあるが実装に無い`),
    ...rtKeys.filter((k) => k in documented).sort(asciiCmp).flatMap((c) => compareCliOptions(runtime[c], documented[c], c)),
  ];
}

function sectionsByHeading(text, re) {
  const out = {};
  let current = '';
  for (const line of splitLines(text)) {
    const m = re.exec(line);
    if (m && m[1]) { current = m[1].trim(); out[current] = []; }
    else if (line.startsWith('## ')) current = '';
    else if (current) out[current].push(line);
  }
  return Object.fromEntries(Object.entries(out).map(([k, v]) => [k, v.join('\n')]));
}

const tableOptions = (section) => new Set(
  splitLines(section).filter((ln) => ln.trimStart().startsWith('|'))
    .flatMap((ln) => [...ln.matchAll(/`(--[a-z0-9][a-z0-9-]*)/g)].map((m) => m[1]))
    .filter((o) => !BUILTIN_OPTIONS.has(o)),
);

function resolveRustBin(root, opts = {}) {
  const env = opts.env ?? process.env, platform = opts.platform ?? process.platform;
  const cands = opts.rustBin
    ? [path.resolve(String(opts.rustBin))]
    : String(env.ALLAGANEYE_RUST_CLI_PATH ?? '').trim()
      ? [path.resolve(String(env.ALLAGANEYE_RUST_CLI_PATH).trim())]
      : ['release', 'debug'].map((p) => path.join(root, 'target', p, platform === 'win32' ? 'allaganeye.exe' : 'allaganeye'));
  return cands.find((c) => isFile(c)) || null;
}

export function check_cli_options(root, opts = {}) {
  const doc = path.join(root, 'docs', 'cli-spec.md');
  if (!isFile(doc)) return ['cli-options: docs/cli-spec.md が無い'];
  const binary = resolveRustBin(root, opts);
  if (!binary) return ['cli-options: Rust CLI バイナリが見つからない (`cargo build -p allaganeye-cli` または `--rust-bin` が必要)'];
  let res;
  try { res = opts.runner ? opts.runner(binary, ['--list-options']) : spawnSync(binary, ['--list-options'], { encoding: 'utf8', timeout: 30_000 }); }
  catch (err) { return [`cli-options: --list-options 実行失敗 (${err.message})`]; }
  if (res.error || res.status !== 0) return [`cli-options: --list-options が失敗した (rc=${res.status}): ${res.error?.message || String(res.stderr ?? '').trim()}`];
  let parsed;
  try { parsed = JSON.parse(String(res.stdout ?? '')); } catch { return ['cli-options: --list-options の出力が JSON ではない']; }
  if (!parsed || typeof parsed !== 'object' || !parsed.commands || typeof parsed.commands !== 'object' || Array.isArray(parsed.commands) || !Array.isArray(parsed.global) || Object.keys(parsed.commands).length === 0) {
    return ['cli-options: --list-options の JSON 構造が不正'];
  }
  const runtime = {};
  for (const [cmd, arr] of Object.entries(parsed.commands)) {
    if (!Array.isArray(arr) || !arr.every((x) => typeof x === 'string')) return [`cli-options: command ${cmd} の option 配列が不正`];
    runtime[cmd] = new Set(arr.filter((x) => x.startsWith('--') && !BUILTIN_OPTIONS.has(x)));
  }
  if (!parsed.global.every((x) => typeof x === 'string')) return ['cli-options: global option 配列が不正'];
  const text = readUtf8(doc);
  const documented = Object.fromEntries(Object.entries(sectionsByHeading(text, /^## (\S+) コマンド$/)).map(([k, v]) => [k, tableOptions(v)]));
  const docGlobal = tableOptions(sectionsByHeading(text, /^## (グローバルオプション)$/)['グローバルオプション'] || '');
  return [...compareCliOptionsPerCommand(runtime, documented), ...compareCliOptions(new Set(parsed.global.filter((x) => x.startsWith('--') && !BUILTIN_OPTIONS.has(x))), docGlobal, '<global>')];
}

export function check_line_refs(root) {
  const problems = [];
  for (const pat of LINE_REF_DOC_GLOBS) {
    for (const filePath of matchGlob(root, pat).filter(isFile)) {
      const rel = path.relative(root, filePath).split(path.sep).join('/');
      splitLines(readUtf8(filePath)).forEach((line, idx) => {
        for (const m of line.matchAll(LINE_REF_RE)) {
          if (!m[1].startsWith('path/to/')) problems.push(`line-refs: ${rel} の ${idx + 1} 行目に line reference \`${m[1]}:<line>\` がある。symbol 参照に置換すること`);
        }
      });
    }
  }
  return problems;
}

export function check_bulk_threshold(root) {
  const agents = path.join(root, 'AGENTS.md'), doc = path.join(root, 'docs', 'l2-workflow.md');
  if (!isFile(agents)) return ['bulk-threshold: AGENTS.md が無い'];
  const m = /([0-9]+) 件以上の issue 編集/.exec(readUtf8(agents));
  if (!m) return ['bulk-threshold: AGENTS.md Iron Law 2 に「N 件以上の issue 編集」の宣言が無い (検査不能)'];
  if (!isFile(doc)) return ['bulk-threshold: docs/l2-workflow.md が無い'];
  const decls = [...readUtf8(doc).matchAll(/bulk 閾値 \(([0-9]+) 件\)/g)];
  if (decls.length === 0) return ['bulk-threshold: l2-workflow に「bulk 閾値 (N 件)」の宣言が無い (検査不能)'];
  const count = Number.parseInt(m[1], 10);
  return decls.flatMap((d, idx) => Number.parseInt(d[1], 10) !== count ? [`bulk-threshold: l2-workflow の閾値 (${idx + 1} 箇所目) ${d[1]} 件が AGENTS.md の SSoT ${count} 件と不一致`] : []);
}

export function check_required_checks(root) {
  const doc = path.join(root, 'docs', 'release-process.md');
  if (!isFile(doc)) return ['required-checks: docs/release-process.md が無い'];
  const sec = extractSection(readUtf8(doc), 'ブランチ保護と required status checks');
  if (!sec) return ['required-checks: 「ブランチ保護と required status checks」節を読めない (検査不能)'];
  const names = [...sec.matchAll(/^\|\s*`([a-z0-9-]+)`\s*\|/gm)].map((m) => m[1]);
  if (names.length === 0) return ['required-checks: required check の表を読めない (走査 0 行 = 検査不能)'];
  return names.filter((n) => !jobExists(root, n, null)[0]).map((n) => `required-checks: \`${n}\` は release-process.md にあるが workflow job に無い (rename されると required 設定が無効化される)`);
}

export function check_path_refs(root) {
  const problems = [];
  for (const pat of LINE_REF_DOC_GLOBS) {
    for (const filePath of matchGlob(root, pat).filter(isFile)) {
      const rel = path.relative(root, filePath).split(path.sep).join('/');
      if (PATH_REF_EXCLUDED.has(rel)) continue;
      splitLines(readUtf8(filePath)).forEach((line, idx) => {
        for (const m of line.matchAll(PATH_TOKEN_RE)) {
          const tok = m[1];
          if (tok.includes('/') && KNOWN_ROOTS.has(tok.split('/')[0]) && !PATH_BASES.some((b) => exists(path.join(root, b, tok)))) {
            problems.push(`path-refs: ${rel} の ${idx + 1} 行目 \`${tok}\` が解決しない`);
          }
        }
      });
    }
  }
  return problems;
}

function eventBlock(text, start, stop) {
  const lines = splitLines(text);
  if (stop === null) return lines.filter((ln) => ln.includes(start)).join('\n');
  const block = [];
  let started = false;
  for (const line of lines) {
    if (!started) { if (line.includes(start)) { started = true; block.push(line); } continue; }
    if (line.startsWith(stop)) break;
    block.push(line);
  }
  return block.join('\n');
}

export function check_indicator_events(root, opts = {}) {
  const schemaPath = path.join(root, 'schemas', 'metadata.schema.json');
  if (!isFile(schemaPath)) return ['indicator-events: schemas/metadata.schema.json が無い'];
  let fields;
  try { fields = Object.keys(JSON.parse(readUtf8(schemaPath)).$defs.HighlightEvent.properties); }
  catch (err) { return [`indicator-events: schema から HighlightEvent を読めない (${err.message})`]; }
  if (fields.length === 0) return ['indicator-events: フィールド集合が空 (検査不能)'];
  const problems = [];
  for (const [rel, start, stop] of opts.eventDocs || INDICATOR_EVENT_DOCS) {
    const filePath = path.join(root, ...rel.split('/'));
    if (!isFile(filePath)) { problems.push(`indicator-events: ${rel} が無い`); continue; }
    const block = eventBlock(readUtf8(filePath), start, stop);
    if (!block.trim()) { problems.push(`indicator-events: ${rel} にイベント定義 block (${JSON.stringify(start)} で始まる節) が無い (検査不能)`); continue; }
    const missing = fields.filter((f) => !block.includes(f)).sort(asciiCmp);
    if (missing.length > 0) problems.push(`indicator-events: ${rel} のイベント定義 block に ${missing.join(', ')} の記載が無い`);
  }
  return problems;
}

function extractRegexArray(text, marker) {
  const pos = text.indexOf(marker), open = pos < 0 ? -1 : text.indexOf('[', pos);
  if (open < 0) return null;
  const patterns = [];
  for (let i = open + 1; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === ']') return patterns;
    if (ch === '/' && text[i + 1] === '/') { while (i < text.length && text[i] !== '\n') i += 1; continue; }
    if (ch !== '/') continue;
    let body = '', inClass = false;
    for (i += 1; i < text.length; i += 1) {
      const c = text[i];
      if (c === '\\' && i + 1 < text.length) { body += c + text[++i]; continue; }
      if (c === '[') inClass = true;
      else if (c === ']') inClass = false;
      else if (c === '/' && !inClass) break;
      body += c;
    }
    while (i + 1 < text.length && /[a-z]/i.test(text[i + 1])) i += 1;
    patterns.push(body.replaceAll('\\/', '/'));
  }
  return null;
}

export function check_phase_split_thresholds(root) {
  const scopePath = path.join(root, 'scripts', 'check-scope.mjs');
  const jsPath = path.join(root, '.github', 'scripts', 'check-pr-checklist.js');
  if (!isFile(scopePath)) return ['phase-split-thresholds: scripts/check-scope.mjs が無い'];
  if (!isFile(jsPath)) return ['phase-split-thresholds: .github/scripts/check-pr-checklist.js が無い'];
  const sText = readUtf8(scopePath), jText = readUtf8(jsPath);
  const sF = /^(?:export\s+)?const\s+MAX_PHASE_FILES\s*=\s*(\d+);/m.exec(sText);
  const sL = /^(?:export\s+)?const\s+MAX_PHASE_LINES\s*=\s*(\d+);/m.exec(sText);
  const jF = /^(?:export\s+)?const\s+MAX_PHASE_FILES\s*=\s*(\d+);/m.exec(jText);
  const jL = /^(?:export\s+)?const\s+MAX_PHASE_LINES\s*=\s*(\d+);/m.exec(jText);
  if (!sF || !sL || !jF || !jL) return ['phase-split-thresholds: MAX_PHASE_FILES / MAX_PHASE_LINES 定数を抽出できない'];
  const problems = [];
  if (sF[1] !== jF[1]) problems.push(`phase-split-thresholds: MAX_PHASE_FILES が不一致 (check-scope.mjs=${sF[1]}, check-pr-checklist.js=${jF[1]})`);
  if (sL[1] !== jL[1]) problems.push(`phase-split-thresholds: MAX_PHASE_LINES が不一致 (check-scope.mjs=${sL[1]}, check-pr-checklist.js=${jL[1]})`);
  const sEx = extractRegexArray(sText, 'SIZE_EXCLUDED_PATTERNS'), jEx = extractRegexArray(jText, 'SIZE_EXCLUDED_PATTERNS');
  if (!sEx?.length || !jEx?.length || sEx.length !== jEx.length || sEx.some((p, i) => p !== jEx[i])) {
    problems.push(`phase-split-thresholds: 規模除外パターン集合が不一致 (check-scope.mjs=${JSON.stringify(sEx)}, check-pr-checklist.js=${JSON.stringify(jEx)})`);
  }
  return problems;
}

export const GATES = Object.freeze({
  check_exit_codes, check_cli_options, check_line_refs, check_bulk_threshold,
  check_required_checks, check_path_refs, check_indicator_events, check_phase_split_thresholds,
});

function checkGate(gate, root, gateRoot, row, where, opts) {
  const m = GATE_RE.exec(gate);
  if (!m) return [`${where}: bad gate ${JSON.stringify(gate)}`];
  const problems = [];
  if (m[2]) {
    if (!isFile(path.join(gateRoot, ...m[2].split('/')))) problems.push(`${where}: gate script missing: ${m[2]}`);
    else if (row.status === 'active') {
      const fn = Object.hasOwn(GATES, m[3]) ? GATES[m[3]] : null;
      if (!fn) problems.push(`${where}: active gate function not implemented: ${m[3]}`);
      else problems.push(...fn(root, opts));
    }
  }
  if (gate.startsWith('ci:')) {
    const rest = gate.slice(3), colon = rest.indexOf(':');
    const [ok, why] = jobExists(root, colon < 0 ? rest : rest.slice(0, colon), colon < 0 ? null : rest.slice(colon + 1));
    if (!ok) problems.push(`${where}: ${why}`);
  }
  return problems;
}

export function check(root, rows, gateRoot, opts = {}) {
  const problems = [], seen = new Set();
  rows.forEach((row, idx) => {
    const rid = row.id, where = `row ${idx + 2} (${rid})`;
    if (!ID_RE.test(rid)) problems.push(`${where}: id is not kebab-case`);
    if (seen.has(rid)) problems.push(`${where}: duplicate id`);
    seen.add(rid);
    if (!MODES.has(row.mode)) problems.push(`${where}: unknown mode ${JSON.stringify(row.mode)}`);
    if (!STATUS_RE.test(row.status)) problems.push(`${where}: bad status ${JSON.stringify(row.status)}`);
    const gates = row.gate.split('+').map((g) => g.trim());
    if (row.mode === 'prose-only') { if (gates.length !== 1 || gates[0] !== 'none') problems.push(`${where}: prose-only must use gate none`); }
    else if (gates.includes('none')) problems.push(`${where}: non-prose row must declare a gate`);
    for (const g of gates) if (g !== 'none') problems.push(...checkGate(g, root, gateRoot, row, where, opts));
    if (!exists(path.join(root, ...row.SSoT.split('/')))) problems.push(`${where}: SSoT path missing: ${row.SSoT}`);
    for (const mirror of row['複製 spot'].split(',').map((s) => s.trim()).filter(Boolean)) {
      if (mirror === '-') continue;
      const target = mirror.replace(/\/+$/, '');
      if (target.includes('*')) { if (matchGlob(root, target).length === 0) problems.push(`${where}: mirror glob matches nothing: ${mirror}`); }
      else if (!exists(path.join(root, ...target.split('/')))) problems.push(`${where}: mirror missing: ${mirror}`);
    }
  });
  return problems;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s)), stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = '.', catalog = 'docs/declaration-catalog.md', gateRoot = null, rustBin = null;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = argv[++i];
    else if (argv[i] === '--catalog' && i + 1 < argv.length) catalog = argv[++i];
    else if (argv[i] === '--gate-root' && i + 1 < argv.length) gateRoot = argv[++i];
    else if (argv[i] === '--rust-bin' && i + 1 < argv.length) rustBin = argv[++i];
    else { stderr(`structure error: invalid argument: ${argv[i]}\n`); return 2; }
  }
  const root = path.resolve(repoRoot), gRoot = gateRoot ? path.resolve(gateRoot) : root;
  const catPath = path.isAbsolute(catalog) ? catalog : path.join(root, catalog);
  let rows;
  try { rows = parseCatalog(catPath); }
  catch (err) {
    if (err instanceof StructureError) { stderr(`structure error: ${err.message}\n`); return 2; }
    throw err;
  }
  const problems = check(root, rows, gRoot, { rustBin, env: io.env ?? process.env, platform: io.platform ?? process.platform });
  if (problems.length > 0) { for (const p of problems) stdout(`::error::${p}\n`); return 1; }
  const active = rows.filter((r) => r.status === 'active').length;
  stdout(`OK: ${rows.length} declarations (${active} active / ${rows.length - active} planned)\n`);
  return 0;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
