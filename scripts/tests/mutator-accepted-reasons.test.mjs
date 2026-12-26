import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const ACCEPTED_PATH = path.join(REPO_ROOT, 'gui', 'mutator.accepted.json');
const LINE_REF_RE = /[\w/.-]+\.(?:tsx?|md|json):\d+|(?<![\w:#])[:：]\d+|\blines?\s+\d+/i;

test('mutator.accepted.json reasons contain no source line number references', () => {
  const entries = JSON.parse(fs.readFileSync(ACCEPTED_PATH, 'utf8'));
  const pairs = Object.entries(entries);
  assert.ok(pairs.length > 0, 'mutator.accepted.json が空');
  const offenders = [];
  for (const [key, entry] of pairs) {
    const reason = entry?.reason ?? '';
    assert.ok(reason, `${key}: reason が空`);
    const match = LINE_REF_RE.exec(reason);
    if (match) {
      offenders.push(`${key}: ${JSON.stringify(match[0])} (${reason})`);
    }
  }
  assert.deepEqual(
    offenders,
    [],
    `reason にソース行番号が含まれている。関数名・条件式・シンボル名で書き直すこと:\n${offenders.join('\n')}`,
  );
});

test('line reference regex catches violations and ignores non-line text', () => {
  assert.ok(LINE_REF_RE.test('Foo.tsx:123'));
  assert.ok(LINE_REF_RE.test(':45-60'));
  assert.ok(LINE_REF_RE.test('line 12'));
  assert.equal(LINE_REF_RE.test('isReady ? a : b'), false);
  assert.equal(LINE_REF_RE.test('#1199'), false);
});
