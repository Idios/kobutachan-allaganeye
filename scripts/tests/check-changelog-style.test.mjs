import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { FORBIDDEN_TERMS } from '../check-changelog-style.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-changelog-style.mjs');

const HEADER = '# Changelog\n\nAll notable changes to this project will be documented in this file.\n\n';
const RELEASED =
  '## [0.3.0] - 2026-08-04\n\n### Added\n\n- **`--vtuber`** (#895): V0 anchor 解決 / V2 粗 segmentation / V3 gap merge。\n  presence quorum と tri-state で判定する。\n\n### Internal\n\n- 内部作業の記録 (#844)。\n';

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-cls-'));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function writeChangelog(dir, unreleased, released = RELEASED) {
  let body = HEADER;
  if (unreleased !== null) body += `## [Unreleased]\n\n${unreleased}\n`;
  body += released;
  const p = path.join(dir, 'CHANGELOG.md');
  fs.writeFileSync(p, body, 'utf8');
  return p;
}

function runCli(changelogPath) {
  return spawnSync(process.execPath, [SCRIPT_PATH, '--changelog', changelogPath], { encoding: 'utf8' });
}

test('clean and empty Unreleased sections pass', () => {
  withTempDir((dir) => {
    assert.equal(runCli(writeChangelog(dir, '### Changed\n\n- 配布 ZIP に同梱する依存の版を固定した (#916)。\n')).status, 0);
    assert.equal(runCli(writeChangelog(dir, '')).status, 0);
  });
});

test('forbidden internal terms and ### Internal in Unreleased return exit 1', () => {
  const samples = [
    ['V0', '- V0 anchor の解決を改善した (#1)。'],
    ['V3', '- V3 の gap merge 裁定を変更した (#1)。'],
    ['quorum', '- quorum 判定のしきい値を変えた (#1)。'],
    ['anchor', '- anchor の再解決を追加した (#1)。'],
    ['presence', '- presence 判定を tri-state 化した (#1)。'],
    ['tri-state', '- 判定を tri-state に変更した (#1)。'],
  ];
  for (const [label, entry] of samples) {
    withTempDir((dir) => {
      const res = runCli(writeChangelog(dir, `### Changed\n\n${entry}\n`));
      assert.equal(res.status, 1, `${label}: ${res.stdout}${res.stderr}`);
      assert.ok((res.stdout + res.stderr).includes(label));
    });
  }
  withTempDir((dir) => {
    const res = runCli(writeChangelog(dir, '### Internal\n\n- CI job を足した (#1)。\n'));
    assert.equal(res.status, 1);
    assert.ok((res.stdout + res.stderr).includes('Internal'));
  });
});

test('scope rules: released section ignored, latest scanned when no Unreleased, only one scanned', () => {
  withTempDir((dir) => {
    assert.equal(runCli(writeChangelog(dir, '### Changed\n\n- 出力先の表示を変えた (#1)。\n')).status, 0);

    const releasedWithViolation = `## [0.3.1] - 2026-08-20\n\n### Changed\n\n- presence 判定を変更した (#1)。\n\n${RELEASED}`;
    assert.equal(runCli(writeChangelog(dir, null, releasedWithViolation)).status, 1);
    assert.equal(runCli(writeChangelog(dir, '### Changed\n\n- 表示を変えた (#1)。\n', releasedWithViolation)).status, 0);
  });
});

test('recommended forms are not false-red, while jargon in link labels still fires', () => {
  const allowed = [
    '- 配信録画の検出を改善した (#895)。詳細は [spec](docs/superpowers/specs/2026-07-11-issue-822-masked-oversplit-anchor-design.md) を参照。\n',
    '- GT データを同梱した (#895)。`tests/baselines/v0.3.0/vtuber-gt/anchor.json` に置く。\n',
    '### Changed\n\n- 使い方が変わった (#1)。\n\n```text\nV3: 4 gaps tested\n```\n',
    '- 検出を改善した (#1)。[設計メモ](https://example.com/anchor-quorum) 参照。\n',
    '- v0.3.1 および V0.3.1 のバージョン表記は対象外 (#1)。\n',
  ];
  for (const entry of allowed) {
    withTempDir((dir) => {
      const res = runCli(writeChangelog(dir, entry));
      assert.equal(res.status, 0, `${entry}: ${res.stdout}${res.stderr}`);
    });
  }
  withTempDir((dir) => {
    const res = runCli(writeChangelog(dir, '- 改善した (#1)。[presence design](https://example.com/x) 参照。\n'));
    assert.equal(res.status, 1);
    assert.ok((res.stdout + res.stderr).includes('presence'));
  });
});

test('structural errors return exit 2 and never fall through to older sections', () => {
  withTempDir((dir) => {
    assert.equal(runCli(path.join(dir, 'does-not-exist.md')).status, 2);

    const malformed = path.join(dir, 'malformed.md');
    fs.writeFileSync(malformed, `${HEADER}## 未リリース\n\n- presence\n\n## [0.2.1] - 2026-05-17\n\n- 何か\n`, 'utf8');
    assert.equal(runCli(malformed).status, 2);

    const wrongOrder = path.join(dir, 'order.md');
    fs.writeFileSync(wrongOrder, `${HEADER}## [0.3.1] - 2026-08-20\n\n- 何か\n\n## [Unreleased]\n\n- presence\n`, 'utf8');
    assert.equal(runCli(wrongOrder).status, 2);

    const noSection = path.join(dir, 'none.md');
    fs.writeFileSync(noSection, `${HEADER}## 変更履歴\n\n- 何か\n`, 'utf8');
    assert.equal(runCli(noSection).status, 2);
  });
});

test('real repo CHANGELOG.md passes and FORBIDDEN_TERMS is non-empty', () => {
  assert.ok(FORBIDDEN_TERMS.length > 0);
  const res = spawnSync(process.execPath, [SCRIPT_PATH], { cwd: REPO_ROOT, encoding: 'utf8' });
  assert.equal(res.status, 0, res.stdout + res.stderr);
});
