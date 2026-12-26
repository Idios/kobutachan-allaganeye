#!/usr/bin/env node
/**
 * Multi-scope and Phase-split diff detector based on path-to-scope mapping (M7, Refs #1236).
 * Node.js stdlib port of `scripts/check_scope.py`.
 * Exit codes: 0 = clean, 1 = multi-scope / unknown path / threshold exceeded, 2 = structural error.
 */

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const PATH_SCOPE_MAP = Object.freeze([
  [/^allaganeye\//, 'l1-cli'], [/^crates\//, 'l1-cli'], [/^Cargo\.toml$/, 'l1-cli'],
  [/^Cargo\.lock$/, 'l1-cli'], [/^tests\//, 'l1-cli'], [/^schemas\//, 'l1-cli'],
  [/^gui\/src\//, 'l2a-gui'], [/^gui\/src-tauri\//, 'l2a-gui'], [/^gui\/scripts\//, 'l2a-gui'],
  [/^gui\/[^/]+$/, 'l2a-gui'], [/^scripts\//, 'l2b-installer'],
  [/^\.github\/workflows\//, 'l2-ci'], [/^\.github\/scripts\//, 'l2-ci'],
  [/^\.github\/dependabot\.yml$/, 'l2-ci'], [/^\.github\/ISSUE_TEMPLATE\//, 'l2-workflow'],
  [/^\.github\/pull_request_template\.md$/, 'l2-workflow'], [/^\.agents\//, 'l2-workflow'],
  [/^\.vscode\//, 'l2-workflow'], [/^docs\//, 'l2-docs'], [/^image\//, 'l2-docs'],
  [/^assets\//, 'l2-docs'], [/^_includes\//, 'l2-docs'], [/^_layouts\//, 'l2-docs'],
  [/^_config\.yml$/, 'l2-docs'], [/^404\.md$/, 'l2-docs'], [/^AGENTS\.md$/, 'l2-docs'],
  [/^README\.md$/, 'l2-docs'], [/^CHANGELOG\.md$/, 'l2-docs'], [/^LICENSE$/, 'l2-docs'],
  [/^pyproject\.toml$/, 'l1-cli'], [/^constraints\.txt$/, 'l1-cli'], [/^\.rumdl\.toml$/, 'l2-ci'],
  [/^\.gitignore$/, 'l2-workflow'], [/^\.gitattributes$/, 'l2-workflow'],
]);

export const SIZE_EXCLUDED_PATTERNS = Object.freeze([
  /^tests\//, /^gui\/src\/.*\.(?:test|spec)\.[^/]+$/, /^gui\/src\/test-setup\.ts$/,
  /^gui\/src-tauri\/tests\//, /^crates\/[^/]+\/tests\//, /^scripts\/tests\//,
  /^\.github\/scripts\/.*\.test\.[^/]+$/, /^gui\/mutation-baseline\.json$/,
  /^gui\/mutator\.accepted\.json$/, /^image\/screenshot-manifest\.json$/,
  /^allaganeye\/metadata_types\.py$/, /^gui\/src\/types\/metadata\.generated\.ts$/,
  /^gui\/src\/types\/tauri-bindings\.generated\.ts$/, /^Cargo\.lock$/,
  /^docs\/superpowers\//, /^docs\/archive\//, /^docs\/audits\//,
]);

export const MAX_PHASE_FILES = 30;
export const MAX_PHASE_LINES = 1000;

function normalizePath(p) {
  let n = p.replace(/\\/g, '/');
  while (n.startsWith('./')) n = n.slice(2);
  return n;
}

export function classifyPath(p) {
  const norm = normalizePath(p);
  for (const [re, scope] of PATH_SCOPE_MAP) {
    if (re.test(norm)) return scope;
  }
  return null;
}

export function isExcludedFromSizeCount(p) {
  const norm = normalizePath(p);
  return SIZE_EXCLUDED_PATTERNS.some((re) => re.test(norm));
}

export function parseNumstatZ(stdout, { deletedPaths = null } = {}) {
  const deletedNorm = new Set(deletedPaths ? [...deletedPaths].map(normalizePath) : []);
  const tokens = stdout.split('\0');
  const scopePaths = [];
  let effectiveFiles = 0;
  let effectiveAddedLines = 0;
  for (let idx = 0; idx < tokens.length; ) {
    const entry = tokens[idx];
    if (!entry) { idx += 1; continue; }
    const t1 = entry.indexOf('\t');
    const t2 = t1 === -1 ? -1 : entry.indexOf('\t', t1 + 1);
    if (t1 === -1 || t2 === -1) { idx += 1; continue; }
    const addedStr = entry.slice(0, t1);
    const pathPart = entry.slice(t2 + 1);
    const addedLines = /^\d+$/.test(addedStr) ? Number(addedStr) : 0;
    if (pathPart === '') {
      const oldP = tokens[idx + 1] || '';
      const newP = tokens[idx + 2] || '';
      if (oldP) scopePaths.push(oldP);
      if (newP && newP !== oldP) scopePaths.push(newP);
      const target = newP || oldP;
      if (target && !deletedNorm.has(normalizePath(target)) && !isExcludedFromSizeCount(target)) {
        effectiveFiles += 1;
        effectiveAddedLines += addedLines;
      }
      idx += 3;
    } else {
      scopePaths.push(pathPart);
      if (!deletedNorm.has(normalizePath(pathPart)) && !isExcludedFromSizeCount(pathPart)) {
        effectiveFiles += 1;
        effectiveAddedLines += addedLines;
      }
      idx += 1;
    }
  }
  return { scopePaths, effectiveFiles, effectiveAddedLines };
}

function runGitDiff(repoRoot, args) {
  try {
    return { stdout: execFileSync('git', ['-c', 'core.quotepath=false', '-c', 'diff.renames=true', 'diff', '-z', ...args], {
      cwd: repoRoot, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, timeout: 10_000, stdio: ['ignore', 'pipe', 'pipe'],
    }), error: null };
  } catch (err) {
    return { stdout: '', error: (err.stderr ? String(err.stderr).trim() : '') || err.message || 'git diff failed' };
  }
}

export function getDeletedPaths(repoRoot, gitDiffArgs) {
  const res = runGitDiff(repoRoot, ['--name-only', '--diff-filter=D', ...gitDiffArgs]);
  if (res.error) return { deletedPaths: new Set(), error: res.error };
  return { deletedPaths: new Set(res.stdout.split('\0').filter(Boolean)), error: null };
}

export function getStagedStats(repoRoot) {
  const del = getDeletedPaths(repoRoot, ['--staged', '--']);
  if (del.error) return { scopePaths: [], effectiveFiles: 0, effectiveAddedLines: 0, error: `git diff --staged failed: ${del.error}` };
  const diff = runGitDiff(repoRoot, ['--staged', '--numstat']);
  if (diff.error) return { scopePaths: [], effectiveFiles: 0, effectiveAddedLines: 0, error: `git diff --staged failed: ${diff.error}` };
  return { ...parseNumstatZ(diff.stdout, { deletedPaths: del.deletedPaths }), error: null };
}

export const getStagedPaths = (r) => { const { scopePaths, error } = getStagedStats(r); return { paths: scopePaths, error }; };
export const getDiffPaths = (r, b) => { const { scopePaths, error } = getDiffStats(r, b); return { paths: scopePaths, error }; };

export function getDiffStats(repoRoot, base) {
  if (!base || base.startsWith('-')) {
    return { scopePaths: [], effectiveFiles: 0, effectiveAddedLines: 0, error: `invalid --base ref: ${JSON.stringify(base)} (must not be empty or start with '-')` };
  }
  const del = getDeletedPaths(repoRoot, [`${base}...HEAD`, '--']);
  if (del.error) return { scopePaths: [], effectiveFiles: 0, effectiveAddedLines: 0, error: `git diff ${base}...HEAD failed: ${del.error}` };
  const diff = runGitDiff(repoRoot, ['--numstat', `${base}...HEAD`, '--']);
  if (diff.error) return { scopePaths: [], effectiveFiles: 0, effectiveAddedLines: 0, error: `git diff ${base}...HEAD failed: ${diff.error}` };
  return { ...parseNumstatZ(diff.stdout, { deletedPaths: del.deletedPaths }), error: null };
}

export function checkChangeSize(fileCount, lineCount, maxFiles = MAX_PHASE_FILES, maxLines = MAX_PHASE_LINES) {
  const reasons = [];
  if (fileCount > maxFiles) reasons.push(`effective files ${fileCount} > ${maxFiles}`);
  if (lineCount > maxLines) reasons.push(`effective added lines ${lineCount} > ${maxLines}`);
  if (reasons.length === 0) return { flagged: false, reason: '' };
  return {
    flagged: true,
    reason:
      `Phase split threshold exceeded (${reasons.join(', ')}).\n` +
      'PR 作成前に Phase 分割を検討してください (`docs/refactor-pattern.md` / Iron Law 3)。\n' +
      'ユーザー承認済みの大規模変更である場合は `--allow-large` を指定し、PR 本文に承認理由を記録してください。',
  };
}

export function checkScopeCreep(paths, { allowMultiScope = false } = {}) {
  if (paths.length === 0) return { flagged: false, reason: '' };
  const scopes = new Set();
  const unknown = [];
  for (const p of paths) {
    const s = classifyPath(p);
    if (s === null) unknown.push(p);
    else scopes.add(s);
  }
  if (unknown.length > 0) {
    return {
      flagged: true,
      reason:
        `unknown scope path(s) detected: ${JSON.stringify(unknown.slice(0, 5))}.\n` +
        'docs/issue-policy.md §path↔scope 対応表 未登録の path です。意図的なら対応表・scripts/check-scope.mjs の同期更新を検討してください。',
    };
  }
  if (scopes.size >= 2 && !allowMultiScope) {
    const sortedScopes = [...scopes].sort();
    return {
      flagged: true,
      reason:
        `multi-scope change detected (scopes: ${JSON.stringify(sortedScopes)}).\n` +
        `paths (first 5): ${JSON.stringify(paths.slice(0, 5))}.\n` +
        'Iron Law 3 (scope-guard) チェック: 計画文書へ記録済みの直接の波及拡大 (impact-converge 準拠) またはユーザー承認済みの横断変更なら `--allow-multi-scope` を指定し Self-Test Report に理由を記録、無関係なスコープ外混入なら revert または別 issue 分離してください。\n' +
        '参照: docs/issue-policy.md §path↔scope 対応表',
    };
  }
  return { flagged: false, reason: '' };
}

function parseIntOpt(flag, raw) {
  if (!/^-?\d+$/.test(raw)) throw new Error(`${flag} must be an integer, got ${raw}`);
  return Number(raw);
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  const opts = { repoRoot: io.cwd || process.cwd(), base: null, allowMultiScope: false, allowLarge: false, maxFiles: MAX_PHASE_FILES, maxLines: MAX_PHASE_LINES, paths: [] };
  try {
    for (let i = 0; i < argv.length; i += 1) {
      const arg = argv[i];
      if (arg === '--') { opts.paths.push(...argv.slice(i + 1)); break; }
      if (arg === '--allow-multi-scope') opts.allowMultiScope = true;
      else if (arg === '--allow-large') opts.allowLarge = true;
      else if (arg === '--repo-root' || arg === '--base' || arg === '--max-files' || arg === '--max-lines') {
        if (i + 1 >= argv.length) throw new Error(`${arg} requires a value`);
        const val = argv[++i];
        if (arg === '--repo-root') opts.repoRoot = path.resolve(val);
        else if (arg === '--base') opts.base = val;
        else if (arg === '--max-files') opts.maxFiles = parseIntOpt(arg, val);
        else opts.maxLines = parseIntOpt(arg, val);
      } else if (arg.startsWith('-')) throw new Error(`unknown option: ${arg}`);
      else opts.paths.push(arg);
    }
    if (opts.paths.length > 0 && opts.base !== null) throw new Error('--base cannot be combined with explicit positional paths');
    if (opts.maxFiles < 1 || opts.maxLines < 1) throw new Error('--max-files and --max-lines must be >= 1');
  } catch (err) {
    stderr(`ERROR: ${err.message}\n`);
    return 2;
  }

  let paths, effectiveFiles = null, effectiveAddedLines = null;
  if (opts.paths.length > 0) paths = opts.paths;
  else {
    const res = opts.base !== null ? getDiffStats(path.resolve(opts.repoRoot), opts.base) : getStagedStats(path.resolve(opts.repoRoot));
    if (res.error) { stderr(`ERROR: ${res.error}\n`); return 2; }
    paths = res.scopePaths; effectiveFiles = res.effectiveFiles; effectiveAddedLines = res.effectiveAddedLines;
  }
  const errors = [];
  const scopeRes = checkScopeCreep(paths, { allowMultiScope: opts.allowMultiScope });
  if (scopeRes.flagged) errors.push(scopeRes.reason);
  if (effectiveFiles !== null && effectiveAddedLines !== null && !opts.allowLarge) {
    const sizeRes = checkChangeSize(effectiveFiles, effectiveAddedLines, opts.maxFiles, opts.maxLines);
    if (sizeRes.flagged) errors.push(sizeRes.reason);
  }
  if (errors.length > 0) { stderr(`${errors.join('\n')}\n`); return 1; }
  if (paths.length === 0) { stdout('OK: no paths to check\n'); return 0; }
  const scopes = [...new Set(paths.map(classifyPath).filter((s) => s !== null))].sort();
  const suffix = effectiveFiles !== null ? `, effective_files=${effectiveFiles}, effective_added_lines=${effectiveAddedLines}` : `, ${paths.length} path(s)`;
  stdout(scopes.length >= 2 ? `OK: multi-scope allowed (scopes=${JSON.stringify(scopes)}${suffix})\n` : `OK: single scope (${scopes[0] || 'None'}${suffix})\n`);
  return 0;
}

function isMain(metaUrl) {
  if (!process.argv[1]) return false;
  const selfPath = fileURLToPath(metaUrl), argvPath = path.resolve(process.argv[1]);
  try { return fs.realpathSync(selfPath) === fs.realpathSync(argvPath); } catch { return selfPath === argvPath; }
}

if (isMain(import.meta.url)) process.exitCode = main();
