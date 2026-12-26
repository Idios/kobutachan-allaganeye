#!/usr/bin/env node
// 完全 Python 不使用化 (v0.5.0 / PR 3-8f) の残存ゼロ検査ガード。
// exit code: 0 = 残存ゼロ (`--mode report` は常に 0) / 1 = 残存または読取不能 / 2 = 構造エラー

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;

const RETIRED_TRACKED_EXACT = new Set([
  'pyproject.toml', 'constraints.txt', 'requirements.txt', 'requirements-dev.txt',
  'setup.py', 'setup.cfg', 'mypy.ini', 'pyrightconfig.json', 'ruff.toml', '.ruff.toml',
  'scripts/installer/allaganeye.spec', 'scripts/installer/requirements-pyinstaller.txt',
]);
const RETIRED_TRACKED_RES = Object.freeze([/\.pyi?$/i, /^allaganeye\//, /(?:^|\/)(?:fanfare|war_room)\.npz$/]);
const CI_WORKFLOW_RE = /^\.github\/workflows\/.+\.ya?ml$/i;
const CI_FORBIDDEN = Object.freeze([
  ['actions/setup-python', /actions\/setup-python/], ['astral-sh/setup-uv', /astral-sh\/setup-uv/],
  ['pip-audit', /\bpip-audit\b/], ['pip install', /\bpip\s+install\b/],
  ['pytest', /\bpytest\b/], ['ruff', /\bruff\b/], ['ty check', /\bty\s+check\b/],
  ['python', /(?<![A-Za-z0-9_.-])(?:python(?:3(?:\.\d+)?)?(?:\.[eE][xX][eE])?|[Pp][Yy][Tt][Hh][Oo][Nn](?:3(?:\.\d+)?)?\.[eE][xX][eE])(?=[ \t]|$)/],
]);
const DEPENDABOT_PIP_RE = /package-ecosystem\s*:\s*["']?pip["']?(?:\s|$)/;
const LIVING_DOC_EXTS = new Set(['.md', '.sh']);
export const EXCLUDED_GLOBS = Object.freeze([
  'CHANGELOG.md', '.agents/skills/**/eval/**', 'docs/superpowers/**',
  'docs/archive/**', 'docs/audits/**', 'docs/knowledge/process-incident-notes.md',
  'docs/design/feasibility.md', 'docs/v030-baseline-audit.md',
]);
const LIVING_DOC_LITERALS = Object.freeze([
  'allaganeye.spec', 'requirements-pyinstaller.txt', 'pyproject.toml', 'constraints.txt',
  'allaganeye/audio/', 'fanfare.npz', 'war_room.npz', 'actions/setup-python',
  'astral-sh/setup-uv', '--no-audio', 'python scripts/', 'python3 scripts/',
]);
const LIVING_DOC_REGEXES = Object.freeze([
  ['PyInstaller', /\bPyInstaller\b/i],
  ['pytest', /\bpytest\b/],
  ['pip-audit', /\bpip-audit\b/],
  ['ruff check', /\bruff\s+check\b/],
  ['ruff format', /\bruff\s+format\b/],
  ['ty check', /\bty\s+check\b/],
  ['pip install', /\bpip3?\s+install\b/],
]);
const URL_CHARS = "A-Za-z0-9\\-._~:/?#\\[\\]@!$&'()*+,;=%";
const URL_RE = new RegExp(`(?:https?://|www\\.)[${URL_CHARS}]+`, 'g');
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export class GuardStructureError extends Error {
  constructor(message) { super(message); this.name = 'GuardStructureError'; }
}

function globToRegExp(pattern) {
  let re = '^';
  for (let i = 0; i < pattern.length; ) {
    if (pattern.startsWith('/**/', i)) { re += '(?:/|/.+/)'; i += 4; }
    else if (pattern.startsWith('/**', i) && i + 3 === pattern.length) { re += '(?:/.*)?'; i += 3; }
    else if (pattern.startsWith('**', i)) { re += '.*'; i += 2; }
    else if (pattern[i] === '*') { re += '[^/]*'; i += 1; }
    else if (pattern[i] === '?') { re += '[^/]'; i += 1; }
    else { re += pattern[i].replace(/[.+^${}()|[\]\\]/g, '\\$&'); i += 1; }
  }
  return new RegExp(`${re}$`);
}

const EXCLUDED_RES = EXCLUDED_GLOBS.map(globToRegExp);
export const isExcluded = (relPosix) => EXCLUDED_RES.some((re) => re.test(relPosix));

export function listTrackedFiles(repoRoot) {
  const res = spawnSync('git', ['ls-files', '-z'], { cwd: repoRoot, maxBuffer: 64 * 1024 * 1024 });
  if (res.error) throw new GuardStructureError(`git ls-files の実行に失敗した: ${res.error.message}`);
  if (res.status !== 0) {
    throw new GuardStructureError(`git ls-files が非ゼロ終了した (rc=${res.status}): ${Buffer.isBuffer(res.stderr) ? res.stderr.toString('utf8').trim() : ''}`);
  }
  let text;
  try { text = UTF8_FATAL.decode(res.stdout); }
  catch (err) { throw new GuardStructureError(`git ls-files 出力を UTF-8 で読めない: ${err.message}`); }
  const files = text.split('\0').filter(Boolean);
  if (files.length === 0) throw new GuardStructureError('git 追跡ファイルが 0 件。走査が壊れている。');
  return files;
}

function readUtf8Strict(repoRoot, rel, violations, category) {
  try { return UTF8_FATAL.decode(fs.readFileSync(path.join(repoRoot, ...rel.split('/')))); }
  catch (err) {
    violations.push({ category, location: rel, message: `検査不能 (utf-8 decode / 読取失敗: ${err.message})` });
    return null;
  }
}

export function checkRetirementSweep(repoRoot) {
  const violations = [];
  for (const rel of listTrackedFiles(repoRoot)) {
    if (RETIRED_TRACKED_EXACT.has(rel) || RETIRED_TRACKED_RES.some((re) => re.test(rel))) {
      violations.push({ category: 'tracked-python', location: rel, message: `廃止対象の追跡ファイルが残存している: ${rel}` });
    }
    if (CI_WORKFLOW_RE.test(rel)) {
      const text = readUtf8Strict(repoRoot, rel, violations, 'ci-workflow');
      if (text === null) continue;
      text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n').forEach((line, i) => {
        if (/^\s*#/.test(line)) return;
        const active = line.replace(/(?<=\s)#.*$/, '');
        for (const [label, re] of CI_FORBIDDEN) {
          if (re.test(active)) violations.push({ category: 'ci-workflow', location: `${rel}:${i + 1}`, message: `CI workflow に Python 依存記述 (${label}): ${active.trim()}` });
        }
      });
    } else if (rel === '.github/dependabot.yml') {
      const text = readUtf8Strict(repoRoot, rel, violations, 'dependabot');
      if (text === null) continue;
      text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n').forEach((line, i) => {
        if (/^\s*#/.test(line)) return;
        const active = line.replace(/(?<=\s)#.*$/, '');
        if (DEPENDABOT_PIP_RE.test(active)) violations.push({ category: 'dependabot', location: `${rel}:${i + 1}`, message: `dependabot に pip ecosystem が残存している: ${active.trim()}` });
      });
    } else if (LIVING_DOC_EXTS.has(path.extname(rel).toLowerCase()) && !isExcluded(rel)) {
      const text = readUtf8Strict(repoRoot, rel, violations, 'living-doc');
      if (text === null) continue;
      text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n').forEach((line, i) => {
        const withoutUrls = line.replace(URL_RE, '');
        for (const term of LIVING_DOC_LITERALS) {
          if (withoutUrls.includes(term)) violations.push({ category: 'living-doc', location: `${rel}:${i + 1}`, message: `廃止済み Python 参照 (${term}): ${line.trim()}` });
        }
        for (const [label, re] of LIVING_DOC_REGEXES) {
          if (re.test(withoutUrls)) violations.push({ category: 'living-doc', location: `${rel}:${i + 1}`, message: `廃止済み Python 参照 (${label}): ${line.trim()}` });
        }
      });
    }
  }
  return violations;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  let mode = 'strict';
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) {
      const value = argv[++i];
      if (!value || value.startsWith('--')) { stderr('ERROR: invalid --repo-root value\n'); return EXIT_STRUCTURAL; }
      repoRoot = path.resolve(value);
    } else if (argv[i] === '--mode' && i + 1 < argv.length) {
      mode = argv[++i];
    } else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  if (mode !== 'strict' && mode !== 'report') {
    stderr(`ERROR: invalid --mode value: ${mode} (expected strict|report)\n`);
    return EXIT_STRUCTURAL;
  }
  if (!fs.existsSync(path.join(repoRoot, 'AGENTS.md'))) {
    stderr(`ERROR: 検査自体が壊れている: AGENTS.md が見つからない (repo root が誤っている?: ${repoRoot})\n`);
    return EXIT_STRUCTURAL;
  }
  let violations;
  try { violations = checkRetirementSweep(repoRoot); }
  catch (err) {
    if (err instanceof GuardStructureError) { stderr(`ERROR: 検査自体が壊れている: ${err.message}\n`); return EXIT_STRUCTURAL; }
    throw err;
  }
  const counts = { 'tracked-python': 0, 'ci-workflow': 0, dependabot: 0, 'living-doc': 0 };
  for (const v of violations) counts[v.category] += 1;
  if (mode === 'report') {
    stdout(`REPORT: python-retirement-sweep total=${violations.length} tracked-python=${counts['tracked-python']} ci-workflow=${counts['ci-workflow']} dependabot=${counts.dependabot} living-doc=${counts['living-doc']}\n`);
    return EXIT_OK;
  }
  if (violations.length > 0) {
    stderr(`ERROR: Python 撤去 sweep で ${violations.length} 件の残存を検出した (tracked-python=${counts['tracked-python']}, ci-workflow=${counts['ci-workflow']}, dependabot=${counts.dependabot}, living-doc=${counts['living-doc']})。\n\n`);
    for (const v of violations) stderr(`  [${v.category}] ${v.location}: ${v.message}\n`);
    return EXIT_DRIFT;
  }
  stdout('OK: Python 撤去 sweep 完了 (残存ゼロ)\n');
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
