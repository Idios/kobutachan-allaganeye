import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { ExtractError, extract, main, maskFencedBlocks } from '../extract-release-notes.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const PREAMBLE = '# Changelog\n\nAll notable changes to this project.\n\n';

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-ern-'));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function writeChangelog(dir, body) {
  const p = path.join(dir, 'CHANGELOG.md');
  fs.writeFileSync(p, PREAMBLE + body, 'utf8');
  return p;
}

test('extracts dated section and stops before next heading', () => {
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [0.3.1] - 2026-08-07\n\n### Fixed\n\n- 直した\n\n## [0.3.0] - 2026-08-04\n\n### Added\n\n- 足した\n');
    const notes = extract('0.3.1', src);
    assert.ok(notes.startsWith('## [0.3.1] - 2026-08-07'));
    assert.ok(notes.includes('- 直した'));
    assert.ok(!notes.includes('0.3.0'));
    assert.ok(!notes.includes('- 足した'));
  });
});

test('last section extends to end of file', () => {
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [0.3.1] - 2026-08-07\n\n- 新しい\n\n## [0.1.1] - 2026-04-20\n\n- 最古\n');
    const notes = extract('0.1.1', src);
    assert.ok(notes.startsWith('## [0.1.1] - 2026-04-20'));
    assert.ok(notes.includes('- 最古'));
  });
});

test('section without date throws ExtractError mentioning date', () => {
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [0.3.1]\n\n### Fixed\n\n- 直した\n');
    assert.throws(() => extract('0.3.1', src), (err) => {
      assert.ok(err instanceof ExtractError);
      assert.ok(err.message.toLowerCase().includes('date'));
      return true;
    });
  });
});

test('malformed dates, missing version, Unreleased, and regex metachars fail', () => {
  for (const heading of [
    '## [0.3.1] - 2026-8-7',
    '## [0.3.1] - 2026/08/07',
    '## [0.3.1] 2026-08-07',
    '## [0.3.1] - TBD',
  ]) {
    withTempDir((dir) => {
      const src = writeChangelog(dir, `${heading}\n\n- 何か\n`);
      assert.throws(() => extract('0.3.1', src), ExtractError);
    });
  }
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [0.3.0] - 2026-08-04\n\n- 何か\n');
    assert.throws(() => extract('0.3.1', src), /0\.3\.1/);
  });
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [Unreleased]\n\n- 開発中\n');
    assert.throws(() => extract('Unreleased', src), ExtractError);
  });
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [0.3.1] - 2026-08-07\n\n- 出す変更\n');
    assert.throws(() => extract('0!3!1', src), ExtractError);
  });
});

test('Unreleased above target is excluded', () => {
  withTempDir((dir) => {
    const src = writeChangelog(dir, '## [Unreleased]\n\n- まだ\n\n## [0.3.1] - 2026-08-07\n\n- 出す変更\n');
    const notes = extract('0.3.1', src);
    assert.ok(notes.startsWith('## [0.3.1] - 2026-08-07'));
    assert.ok(!notes.includes('まだ'));
  });
});

test('main rejects wrong argv with exit 2 and writes notes file on exit 0', () => {
  let err = '';
  assert.equal(main([], { stderr: (s) => { err += s; } }), 2);
  assert.equal(main(['0.3.1'], { stderr: (s) => { err += s; } }), 2);
  assert.match(err, /Usage:/);

  withTempDir((dir) => {
    writeChangelog(dir, '## [0.3.1] - 2026-08-07\n\n- 出す変更\n');
    const code = main(['0.3.1', 'release-notes.md'], { cwd: dir, stderr: () => {} });
    assert.equal(code, 0);
    const written = fs.readFileSync(path.join(dir, 'release-notes.md'), 'utf8');
    assert.ok(written.startsWith('## [0.3.1] - 2026-08-07'));
    assert.ok(written.endsWith('\n'));
  });
});

test('fenced headings do not truncate notes or impersonate missing sections', () => {
  const b3 = '```';
  const b4 = '````';
  const t3 = '~~~';
  withTempDir((dir) => {
    const src = writeChangelog(
      dir,
      `## [0.3.1] - 2026-08-07\n\n${b4}\n${b3}\n## [9.9.9] - 2026-01-01\n${b3}\n${b4}\n\n- 後ろの変更点\n\n## [0.3.0] - 2026-08-04\n\n- 前リリース\n`,
    );
    const notes = extract('0.3.1', src);
    assert.ok(notes.includes('後ろの変更点'));
    assert.ok(notes.includes('## [9.9.9] - 2026-01-01'));
    assert.ok(!notes.includes('前リリース'));
  });
  withTempDir((dir) => {
    const src = writeChangelog(dir, `## [0.3.1] - 2026-08-07\n\n${t3}\n## [9.9.9] - 2026-01-01\n${t3}\n`);
    assert.throws(() => extract('9.9.9', src), ExtractError);
  });
  const masked = maskFencedBlocks(`${b3}\n## [9.9.9] - 2026-01-01\n${t3}\n`);
  assert.ok(!masked.includes('9.9.9'));
});

test('maskFencedBlocks preserves exact string length across edge cases', () => {
  const cases = [
    'a\nb\n',
    'a\r\nb\r\n',
    'a\nb',
    'a   \n```x   \n## [9.9.9] - 2026-01-01  \n```  \n',
    '\t```\n## [9.9.9] - 2026-01-01\n```\n',
    '   ```\n## [9.9.9] - 2026-01-01\n   ```\n',
    '```\n## [9.9.9] - 2026-01-01\n~~~\n',
    '```md\n## [9.9.9] - 2026-01-01\n```\n',
    '```\n## [9.9.9] - 2026-01-01\n',
    '`````\n## [9.9.9] - 2026-01-01\n`````\n',
    '```\r\n## [9.9.9] - 2026-01-01\r\n```\r\n',
    '',
  ];
  for (const text of cases) {
    assert.equal(maskFencedBlocks(text).length, text.length);
  }
});

test('CRLF CHANGELOG extracts, terminates, and rejects missing date', () => {
  withTempDir((dir) => {
    const p = path.join(dir, 'CHANGELOG.md');
    fs.writeFileSync(p, '# Changelog\r\n\r\n## [0.3.1] - 2026-08-07\r\n\r\n- 出す変更\r\n\r\n## [0.3.0] - 2026-08-04\r\n\r\n- 前リリース\r\n', 'utf8');
    const notes = extract('0.3.1', p);
    assert.ok(notes.startsWith('## [0.3.1] - 2026-08-07'));
    assert.ok(notes.includes('出す変更'));
    assert.ok(!notes.includes('前リリース'));

    fs.writeFileSync(p, '# Changelog\r\n\r\n## [0.3.1]\r\n\r\n- x\r\n', 'utf8');
    assert.throws(() => extract('0.3.1', p), ExtractError);
  });
});

test('real CHANGELOG released sections are all extractable', () => {
  const changelog = path.join(REPO_ROOT, 'CHANGELOG.md');
  for (const version of ['0.4.1', '0.4.0', '0.3.0', '0.2.1', '0.2.0', '0.1.1']) {
    const notes = extract(version, changelog);
    assert.ok(notes.startsWith(`## [${version}] - `));
    assert.ok(notes.split('\n').length > 1, `${version} should have body`);
  }
});
