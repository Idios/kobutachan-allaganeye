import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const AGENTS = path.join(REPO_ROOT, 'AGENTS.md');
const L2_WORKFLOW = path.join(REPO_ROOT, 'docs', 'l2-workflow.md');
const WSL_DOC = path.join(REPO_ROOT, 'docs', 'wsl-gui-test.md');
const SKILL = path.join(REPO_ROOT, '.agents', 'skills', 'gui-eval', 'SKILL.md');

const RULE_MARKER = 'GUI 評価は WSL headless GUI E2E';
const FIRING_TOKENS = ['scripts/wsl-gui-e2e.sh', '--workflow', 'docs/wsl-gui-test.md'];
const NON_EXECUTION_MARKERS = ['GUI E2E: 未実施', '### 実機検証 (machine-unverifiable)'];

function firingPointLines(text) {
  return text.split(/\r?\n/).filter((line) => FIRING_TOKENS.every((token) => line.includes(token)));
}

test('AGENTS.md holds the GUI eval rule and firing point', () => {
  const text = fs.readFileSync(AGENTS, 'utf8');
  assert.ok(text.includes(RULE_MARKER), `\`${RULE_MARKER}\` が AGENTS.md に無い`);
  assert.ok(firingPointLines(text).length > 0, `AGENTS.md に GUI E2E の発火点が無い (${FIRING_TOKENS.join(' / ')})`);
});

test('docs/l2-workflow.md trigger table points to wsl-gui-e2e.sh', () => {
  const text = fs.readFileSync(L2_WORKFLOW, 'utf8');
  assert.ok(firingPointLines(text).length > 0, 'docs/l2-workflow.md に GUI E2E の発火点が無い');
  const rowLines = text
    .split(/\r?\n/)
    .filter((line) => line.startsWith('| `gui/') && line.includes('scripts/wsl-gui-e2e.sh'));
  assert.ok(rowLines.length >= 2, 'docs/l2-workflow.md の trigger 表が scripts/wsl-gui-e2e.sh を 2 行以上指していない');
});

test('gui-eval skill reaches the mechanism and records non-execution obligations', () => {
  assert.ok(fs.statSync(SKILL).isFile(), `${SKILL} が存在しない`);
  const text = fs.readFileSync(SKILL, 'utf8');
  assert.ok(firingPointLines(text).length > 0, '.agents/skills/gui-eval/SKILL.md に発火点が無い');
  for (const marker of NON_EXECUTION_MARKERS) {
    assert.ok(text.includes(marker), `gui-eval skill に未実施時の記録義務 \`${marker}\` が無い`);
  }
});

test('docs/wsl-gui-test.md points to gui-eval and Iron Law 6', () => {
  const text = fs.readFileSync(WSL_DOC, 'utf8');
  assert.ok(text.includes('gui-eval'), 'docs/wsl-gui-test.md が skill gui-eval を参照していない');
  assert.ok(text.includes('Iron Law 6'), 'docs/wsl-gui-test.md が Iron Law 6 を参照していない');
});

test('negative fixtures are not counted as firing points', () => {
  assert.deepEqual(firingPointLines('scripts/wsl-gui-e2e.sh'), []);
  assert.deepEqual(firingPointLines('--workflow と docs/wsl-gui-test.md'), []);
  assert.deepEqual(firingPointLines('scripts/wsl-gui-e2e.sh --workflow'), []);
  assert.deepEqual(firingPointLines('GUI 評価は WSL headless GUI E2E を使う。'), []);
});

for (const [label, filePath] of [['AGENTS', AGENTS], ['l2-workflow', L2_WORKFLOW], ['skill', SKILL]]) {
  test(`reference removal is detected on ${label}`, () => {
    const text = fs.readFileSync(filePath, 'utf8');
    const hits = new Set(firingPointLines(text));
    assert.ok(hits.size > 0, `${filePath} に発火点が無い`);
    const kept = text.split(/\r?\n/).filter((line) => !hits.has(line));
    assert.deepEqual(firingPointLines(kept.join('\n')), [], `${filePath} の発火点を除去しても検出できない`);
  });

  test(`link removal within firing line is detected on ${label}`, () => {
    const text = fs.readFileSync(filePath, 'utf8');
    const hits = firingPointLines(text);
    assert.ok(hits.length > 0, `${filePath} に発火点が無い`);
    const stripped = hits.map((line) => line.replaceAll('docs/wsl-gui-test.md', '手順書'));
    assert.deepEqual(firingPointLines(stripped.join('\n')), [], `${filePath}: 参照だけ消しても通ってしまう`);
  });
}

test('all referenced paths exist', () => {
  for (const target of [AGENTS, L2_WORKFLOW, WSL_DOC, SKILL, path.join(REPO_ROOT, 'scripts', 'wsl-gui-e2e.sh')]) {
    assert.ok(fs.statSync(target).isFile(), `missing file: ${target}`);
  }
});
