import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as sweep from '../check-agent-migration-sweep.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-agent-migration-sweep.mjs');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-ams-'));
  try { return fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function makeRepo(dir, files = {}) {
  fs.writeFileSync(path.join(dir, 'AGENTS.md'), '# Agents\n', 'utf8');
  for (const [rel, content] of Object.entries(files)) {
    const full = path.join(dir, rel);
    fs.mkdirSync(path.dirname(full), { recursive: true });
    if (Buffer.isBuffer(content)) fs.writeFileSync(full, content);
    else fs.writeFileSync(full, content, 'utf8');
  }
  return dir;
}

function runCli(repoRoot) {
  return spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', repoRoot], { encoding: 'utf8' });
}

test('slash skills match actual .agents/skills dirs and regex distinguishes slash vs path', () => {
  assert.ok(sweep.SLASH_SKILLS.length > 0);
  const dirs = fs.readdirSync(path.join(REPO_ROOT, '.agents', 'skills'), { withFileTypes: true })
    .filter((d) => d.isDirectory())
    .map((d) => d.name)
    .sort();
  assert.deepEqual([...sweep.SLASH_SKILLS].sort(), dirs);

  for (const skill of sweep.SLASH_SKILLS) {
    assert.ok(sweep.SLASH_RE.test(`run /${skill} now`), skill);
  }
  for (const safe of ['.agents/skills/review-pr/SKILL.md', 'refs/heads/release/v0.5.0', 'foo-release/bar', 'https://example.com/release']) {
    assert.equal(sweep.SLASH_RE.test(safe), false, safe);
  }
});

test('all 8 CLAUDE_AGENT_BRANCHES detect samples and removal breaks detection', () => {
  const samples = {
    subject: 'Claude は次を確認する',
    ownership: 'Claude の判断に任せる',
    'code-fallback': 'Claude Code fallback を使う',
    'fallback-particle': 'Claude fallback で対応する',
    'fallback-slash': 'Codex / Claude fallback / abort',
    'equals-plus': 'エージェント = Claude + 人間',
    'code-session': 'Claude Code セッションで動く',
    'code-plan': 'Claude Code の plan モード',
  };
  assert.deepEqual(sweep.CLAUDE_AGENT_BRANCHES.map(([n]) => n).sort(), Object.keys(samples).sort());
  for (const [name, pattern] of sweep.CLAUDE_AGENT_BRANCHES) {
    const sample = samples[name];
    assert.ok(new RegExp(pattern).test(sample), `branch ${name}`);
    assert.ok(sweep.CLAUDE_AGENT_RE.test(sample), `combined ${name}`);
    const without = new RegExp(sweep.CLAUDE_AGENT_BRANCHES.filter(([n]) => n !== name).map(([, p]) => `(?:${p})`).join('|'));
    assert.equal(without.test(sample), false, `removing ${name} must miss ${sample}`);
  }
  for (const kept of ['Claude Code', 'Claude Design', 'Claude のレビュー', 'Claude のセッション', 'Claude の permission']) {
    assert.equal(sweep.CLAUDE_AGENT_RE.test(kept), false, kept);
  }
});

test('literal, codex-old, and plugin-old groups detect terms and skip attribution URLs', () => {
  assert.ok(sweep.LITERAL_TERMS.length > 0);
  assert.ok(sweep.CODEX_OLD_TERMS.length > 0);
  assert.ok(sweep.PLUGIN_OLD_TERMS.length > 0);
  assert.deepEqual(Object.keys(sweep.LITERAL_TERM_GROUPS).sort(), ['codex-old', 'literal', 'plugin-old']);

  withTempDir((dir) => {
    makeRepo(dir, {
      'docs/a.md': [
        '.claude/skills/foo',
        'CLAUDE.md',
        'codex-companion.mjs',
        'CLAUDE_PLUGIN_ROOT',
        'superpowers:brainstorming',
        'requesting-code-review',
        'GPT-5.4',
        'see https://github.com/obra/superpowers/tree/main/skills/subagent-driven-development/SKILL.md',
        'see https://example.comを参照してsuperpowers:testを使う',
        'superpowers 方式を参照',
      ].join('\n'),
    });
    const violations = sweep.checkSweep(dir);
    for (const expected of ['.claude/skills', 'CLAUDE.md', 'codex-companion.mjs', 'CLAUDE_PLUGIN_ROOT', 'superpowers:', 'requesting-code-review', 'GPT-5.4']) {
      assert.ok(violations.some((v) => v.includes(expected)), `missing ${expected}`);
    }
    assert.ok(!violations.some((v) => v.includes('subagent-driven-development')));
    assert.ok(!violations.some((v) => v.includes('superpowers 方式')));
  });
});

test('exclusions skip historical/gui/non-doc files while scanning .md and .sh', () => {
  withTempDir((dir) => {
    makeRepo(dir, {
      'CHANGELOG.md': 'CLAUDE.md\n',
      '.agents/skills/review-pr/eval/scenario.md': '/review-pr\n',
      'docs/superpowers/plans/old.md': 'CLAUDE.md\n',
      'docs/archive/old.md': 'CLAUDE.md\n',
      'docs/audits/old.md': 'CLAUDE.md\n',
      'gui/README.md': 'CLAUDE.md\n',
      'scripts/code.mjs': '// CLAUDE.md\n',
    });
    assert.equal(runCli(dir).status, 0);

    fs.writeFileSync(path.join(dir, 'scripts/bad.sh'), '# /review-pr\n', 'utf8');
    const res = runCli(dir);
    assert.equal(res.status, 1);
    assert.ok(res.stderr.includes('scripts/bad.sh'));
  });
});

test('fail-closed on invalid UTF-8 (exit 1) and missing AGENTS.md (exit 2)', () => {
  withTempDir((dir) => {
    makeRepo(dir, { 'docs/broken.md': Buffer.from([0x80, 0x81, 0xff]) });
    const res = runCli(dir);
    assert.equal(res.status, 1);
    assert.ok(res.stderr.includes('検査不能'));
  });
  withTempDir((dir) => {
    const res = runCli(dir);
    assert.equal(res.status, 2);
  });
});

test('real repository passes agent migration sweep', () => {
  const res = runCli(REPO_ROOT);
  assert.equal(res.status, 0, res.stderr);
});
