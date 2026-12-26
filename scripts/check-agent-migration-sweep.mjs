#!/usr/bin/env node
/**
 * Check Claude Code -> model-agnostic agent migration sweep completeness (#1041/#1042/#1234/#1236).
 * Node.js stdlib port of `scripts/check_agent_migration_sweep.py`.
 * Exit codes: 0 = clean, 1 = old term or unreadable living doc (fail-closed), 2 = structural error.
 */

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;

export const SLASH_SKILLS = Object.freeze([
  'review-pr', 'release', 'scope-guard', 'close-issue', 'create-task',
  'enforce-acceptance-criteria', 'mutator', 'mutation-test-loop', 'gui-eval', 'impact-converge',
]);
export const SLASH_RE = new RegExp(`(?<![a-z0-9._-])/(` + SLASH_SKILLS.join('|') + `)(?![a-z0-9._-])`);

export const LITERAL_TERMS = Object.freeze([
  '.claude/skills', '.claude/hooks', '.claude/agents', '.claude/settings',
  '.claude/worktrees', '.claude/state', 'CLAUDE.md', 'Fable 俯瞰レビュー', 'allaganeye-fable-consult',
]);
export const CODEX_OLD_TERMS = Object.freeze(['codex-companion.mjs', 'CLAUDE_PLUGIN_ROOT', '.claude/plugins']);
export const PLUGIN_OLD_TERMS = Object.freeze([
  'superpowers:', 'subagent-driven-development', 'requesting-code-review', 'GPT-5.4',
]);

const URL_CHARS = "A-Za-z0-9\\-._~:/?#\\[\\]@!$&'()*+,;=%";
export const URL_RE = new RegExp(
  `(?:https?://|www\\.)[${URL_CHARS}]+|(?=[${URL_CHARS}]*[.#])[${URL_CHARS}]*/[${URL_CHARS}]+`,
  'g',
);

export const LITERAL_TERM_GROUPS = Object.freeze({
  literal: [LITERAL_TERMS, '旧表記残存', false],
  'codex-old': [CODEX_OLD_TERMS, 'Codex 呼び出し契約の旧表記残存', false],
  'plugin-old': [PLUGIN_OLD_TERMS, 'Claude Code plugin 旧表記残存', true],
});

export const CLAUDE_AGENT_BRANCHES = Object.freeze([
  ['subject', 'Claude\\s*(?:は|が|内|main|思考体)'],
  ['ownership', 'Claude\\s*の(?!\\s*(?:レビュー|再レビュー|usage|復旧|不可|Code|Design|permission|セッション|auto-memory|スラッシュコマンド))'],
  ['code-fallback', 'Claude\\s+Code\\s+fallback'],
  ['fallback-particle', 'Claude\\s+fallback\\s+(?:で|は)'],
  ['fallback-slash', '/\\s*Claude\\s+fallback'],
  ['equals-plus', '=\\s*Claude\\s*\\+'],
  ['code-session', 'Claude\\s+Code\\s+セッションで動く'],
  ['code-plan', 'Claude\\s+Code\\s+の\\s*plan'],
]);
export const CLAUDE_AGENT_RE = new RegExp(CLAUDE_AGENT_BRANCHES.map(([, p]) => `(?:${p})`).join('|'));

export const SCAN_EXTS = Object.freeze(new Set(['.md', '.sh']));
export const SKIP_DIRS = Object.freeze(new Set([
  '.git', 'node_modules', '.venv', '.pytest_cache', '.ruff_cache', '__pycache__',
  'build', 'build-cache', 'dist', 'target', 'output', '.mypy_cache',
]));
export const EXCLUDED_GLOBS = Object.freeze([
  'CHANGELOG.md', '.agents/skills/**/eval/**', 'docs/superpowers/**',
  'docs/archive/**', 'docs/audits/**', 'gui/**',
]);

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
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export function isExcluded(relPosix) {
  return EXCLUDED_RES.some((re) => re.test(relPosix));
}

function collectLivingDocs(repoRoot) {
  const results = [];
  const walk = (dir, relBase) => {
    let entries;
    try { entries = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const entry of entries) {
      if (SKIP_DIRS.has(entry.name)) continue;
      const full = path.join(dir, entry.name);
      const rel = relBase ? `${relBase}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(full, rel);
      else if (entry.isFile() && SCAN_EXTS.has(path.extname(entry.name).toLowerCase()) && !isExcluded(rel)) {
        results.push([full, rel]);
      }
    }
  };
  walk(repoRoot, '');
  return results.sort((a, b) => (a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0));
}

export function checkSweep(repoRoot) {
  const violations = [];
  for (const [fullPath, rel] of collectLivingDocs(repoRoot)) {
    let text;
    try {
      text = UTF8_FATAL.decode(fs.readFileSync(fullPath));
    } catch (err) {
      violations.push(`${rel}: 検査不能 (utf-8 decode / 読取失敗: ${err.message})。sweep gate は fail-closed のため違反として扱う`);
      continue;
    }
    const lines = text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').split('\n');
    for (let idx = 0; idx < lines.length; idx += 1) {
      const line = lines[idx];
      const lineno = idx + 1;
      const trimmed = line.trim();
      const withoutUrls = line.replace(URL_RE, '');
      if (SLASH_RE.test(line)) violations.push(`${rel}:${lineno}: slash command 残存: ${trimmed}`);
      if (CLAUDE_AGENT_RE.test(line)) violations.push(`${rel}:${lineno}: 主エージェント=Claude の旧表記残存: ${trimmed}`);
      for (const [terms, label, stripUrls] of Object.values(LITERAL_TERM_GROUPS)) {
        const haystack = stripUrls ? withoutUrls : line;
        for (const term of terms) {
          if (haystack.includes(term)) violations.push(`${rel}:${lineno}: ${label} (${term}): ${trimmed}`);
        }
      }
    }
  }
  return violations;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s)), stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = path.resolve(argv[++i]);
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  if (!fs.existsSync(path.join(repoRoot, 'AGENTS.md'))) {
    stderr(`ERROR: 検査自体が壊れている: AGENTS.md が見つからない (repo root が誤っている?: ${repoRoot})\n`);
    return EXIT_STRUCTURAL;
  }
  const violations = checkSweep(repoRoot);
  if (violations.length > 0) {
    stderr('ERROR: agent migration sweep が未完了 (旧用語残存 または 検査不能 (fail-closed))。\n\n');
    for (const v of violations) stderr(`${v}\n`);
    stderr('\nslash command は skill 名へ、`.claude/skills` は `.agents/skills` へ、`CLAUDE.md` は `AGENTS.md` へ置換すること (#1234 / #1236)。\n');
    return EXIT_DRIFT;
  }
  stdout('OK: agent migration sweep は完了 (旧用語の living doc 残存なし)\n');
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
