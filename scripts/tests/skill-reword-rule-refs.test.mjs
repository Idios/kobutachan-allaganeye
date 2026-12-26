import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const L2_WORKFLOW = path.join(REPO_ROOT, 'docs', 'l2-workflow.md');
const SKILLS = [path.join(REPO_ROOT, '.agents', 'skills', 'review-pr', 'SKILL.md')];

const RULE_MARKER = '削除 / SSoT へのポインタ化';
const FIRING_TOKENS = ['docs/l2-workflow.md', 'reword', '削除'];

function firingPointLines(text) {
  return text.split(/\r?\n/).filter((line) => FIRING_TOKENS.every((token) => line.includes(token)));
}

test('docs/l2-workflow.md holds the reword suppression rule', () => {
  const text = fs.readFileSync(L2_WORKFLOW, 'utf8');
  assert.ok(text.includes(RULE_MARKER), `\`${RULE_MARKER}\` が docs/l2-workflow.md に無い`);
});

for (const skill of SKILLS) {
  const name = path.basename(path.dirname(skill));
  test(`${name} reaches the reword suppression rule`, () => {
    const text = fs.readFileSync(skill, 'utf8');
    const rel = path.relative(REPO_ROOT, skill).split(path.sep).join('/');
    assert.ok(
      firingPointLines(text).length > 0,
      `${rel} に reword 抑制規約への発火点が無い (${FIRING_TOKENS.join(' / ')})`,
    );
  });

  test(`reference removal is detected on ${name}`, () => {
    const text = fs.readFileSync(skill, 'utf8');
    const hits = new Set(firingPointLines(text));
    assert.ok(hits.size > 0, `${name} に発火点が無い`);
    const kept = text.split(/\r?\n/).filter((line) => !hits.has(line));
    assert.deepEqual(firingPointLines(kept.join('\n')), [], `${name} の発火点を除去しても検出できない`);
  });
}

test('negative fixtures are not counted as firing points', () => {
  assert.deepEqual(firingPointLines('reword (A) PR 内修正優先'), []);
  assert.deepEqual(firingPointLines('reword より削除を選ぶ。'), []);
  assert.deepEqual(firingPointLines('[docs/l2-workflow.md](docs/l2-workflow.md) を参照。'), []);
});

test('link removal within the firing line is detected', () => {
  for (const skill of SKILLS) {
    const name = path.basename(path.dirname(skill));
    const hits = firingPointLines(fs.readFileSync(skill, 'utf8'));
    assert.ok(hits.length > 0, `${name} に発火点が無い`);
    const stripped = hits.map((line) => line.replaceAll('docs/l2-workflow.md', '規約'));
    assert.deepEqual(firingPointLines(stripped.join('\n')), [], `${name}: 参照だけ消しても通ってしまう`);
  }
});

test('referenced SSoT file exists', () => {
  assert.ok(fs.statSync(L2_WORKFLOW).isFile(), `${L2_WORKFLOW} が存在しない`);
});
