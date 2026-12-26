#!/usr/bin/env node
/**
 * Detect unexpected tracked root-level dotfiles and scripts (#1111).
 * Node.js stdlib port of `scripts/check_root_dotfiles.py`.
 * Exit codes: 0 = clean, 1 = violation(s), 2 = structural error.
 */

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const ALLOWED_ROOT_DOTFILES = Object.freeze({
  '.gitattributes': 'Git の改行コード・バイナリ属性定義',
  '.gitignore': 'Git の追跡除外パターン定義',
  '.rumdl.toml': 'rumdl の Markdown lint 設定ファイル',
});

export const BANNED_ROOT_SCRIPT_EXTS = Object.freeze(new Set(['.py', '.sh', '.ps1', '.mjs', '.js']));

export class GuardStructureError extends Error {
  constructor(message) {
    super(message);
    this.name = 'GuardStructureError';
  }
}

export function validateAllowlist(allowlist) {
  for (const [name, reason] of Object.entries(allowlist)) {
    if (name.includes('/') || name.includes('\\') || !name.startsWith('.')) {
      throw new GuardStructureError(`invalid allowlist entry ${JSON.stringify(name)}: must be a root-level dotfile`);
    }
    if (typeof reason !== 'string' || !reason.trim()) {
      throw new GuardStructureError(`allowlist entry ${JSON.stringify(name)} must include a non-empty reason`);
    }
  }
}

export function listTrackedFiles(repoRoot) {
  let stat;
  try {
    stat = fs.statSync(repoRoot);
  } catch {
    throw new GuardStructureError(`repo root does not exist: ${repoRoot}`);
  }
  if (!stat.isDirectory()) {
    throw new GuardStructureError(`repo root does not exist: ${repoRoot}`);
  }
  let raw;
  try {
    raw = execFileSync('git', ['ls-files', '-z'], {
      cwd: repoRoot,
      encoding: 'utf8',
      maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch (err) {
    const stderr = err.stderr ? String(err.stderr).trim() : '';
    const detail = stderr || err.message || 'not a git repository';
    throw new GuardStructureError(`git ls-files failed: ${detail}`);
  }
  const tracked = raw.split('\0').filter((entry) => entry.length > 0);
  if (tracked.length === 0) {
    throw new GuardStructureError('git ls-files returned zero tracked files');
  }
  return tracked;
}

export function findViolations(
  trackedFiles,
  { allowlist = ALLOWED_ROOT_DOTFILES, bannedScriptExts = BANNED_ROOT_SCRIPT_EXTS } = {},
) {
  validateAllowlist(allowlist);
  const violations = [];
  const seen = new Set();
  for (const relPath of trackedFiles) {
    if (relPath.includes('/') || relPath.includes('\\') || seen.has(relPath)) continue;
    seen.add(relPath);
    const isUnexpectedDotfile = relPath.startsWith('.') && !Object.hasOwn(allowlist, relPath);
    const suffix = path.extname(relPath).toLowerCase();
    const isBannedScript = bannedScriptExts.has(suffix);
    if (isUnexpectedDotfile && isBannedScript) {
      violations.push({
        path: relPath,
        reason: `unexpected root dotfile (not in ALLOWED_ROOT_DOTFILES) and banned root script extension (${suffix})`,
      });
    } else if (isUnexpectedDotfile) {
      violations.push({
        path: relPath,
        reason: 'unexpected root dotfile (not in ALLOWED_ROOT_DOTFILES)',
      });
    } else if (isBannedScript) {
      violations.push({
        path: relPath,
        reason: `banned root script extension (${suffix}); place permanent scripts under scripts/`,
      });
    }
  }
  return violations.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root') {
      if (i + 1 >= argv.length) {
        stderr('ERROR: --repo-root requires a directory\n');
        return 2;
      }
      repoRoot = path.resolve(argv[++i]);
    } else {
      stderr(`ERROR: unknown argument: ${argv[i]}\n`);
      return 2;
    }
  }
  let tracked;
  let violations;
  try {
    validateAllowlist(ALLOWED_ROOT_DOTFILES);
    tracked = listTrackedFiles(repoRoot);
    violations = findViolations(tracked);
  } catch (err) {
    stderr(`ERROR: ${err.message}\n`);
    return 2;
  }
  if (violations.length > 0) {
    stderr(`FAIL: unexpected root dotfile(s) or script(s) detected (${violations.length} violation(s)):\n`);
    for (const v of violations) stderr(`  - ${v.path}: ${v.reason}\n`);
    stderr(
      'Hint: move scratch scripts to an OS temp directory and remove them from git index (`git rm`), ' +
        'place permanent scripts under `scripts/`, or document a justified root dotfile in ALLOWED_ROOT_DOTFILES.\n',
    );
    return 1;
  }
  const allowedPresent = tracked.filter((p) => !p.includes('/') && Object.hasOwn(ALLOWED_ROOT_DOTFILES, p)).sort();
  stdout(`OK: root dotfiles and scripts check passed (${allowedPresent.length} allowed root dotfile(s), 0 violations)\n`);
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
