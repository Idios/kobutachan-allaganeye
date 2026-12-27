import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import * as cd from '../check-declarations.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-declarations.mjs');
const CATALOG_PATH = path.join(REPO_ROOT, 'docs', 'declaration-catalog.md');

const EXPECTED_IDS = new Set([
  'exit-codes', 'cli-options', 'tauri-commands', 'bulk-threshold', 'required-checks',
  'line-refs', 'path-refs', 'metadata-schema', 'indicator-events', 'indicator-status',
  'version-locations', 'error-hints', 'shipped-commands', 'model-routing', 'gui-screens',
  'detection-modules', 'codex-invocation', 'sweep-classes', 'sweep-exclusions',
  'prose-not-restatement', 'zed-hook-fallbacks', 'rust-audit-ignores', 'layer-model',
  'mutation-gate-scope', 'gui-eval', 'pages-site', 'convergence-gate', 'dual-env-workflow',
  'change-convergence-workflow', 'overview-review-launch-condition', 'source-issue-extraction',
  'root-dotfiles-guard', 'win-test-ci-scope', 'fast-track-pr-criteria', 'phase-split-thresholds',
  'review-triage-policy', 'gui-artifact-finalize-once', 'mutation-accept-reason-no-line-refs',
  'cli-gui-parity', 'python-retirement-sweep',
]);

function makeTempDir(prefix) { return fs.mkdtempSync(path.join(os.tmpdir(), prefix)); }
function cleanupDir(dir) { fs.rmSync(dir, { recursive: true, force: true }); }

function findBuiltRustCli() {
  const exe = process.platform === 'win32' ? 'allaganeye.exe' : 'allaganeye';
  for (const profile of ['release', 'debug']) {
    const c = path.join(REPO_ROOT, 'target', profile, exe);
    if (fs.existsSync(c)) return c;
  }
  return null;
}

function rowLine(overrides = {}) {
  const row = {
    id: 'sample', '事実': 'sample fact', SSoT: 'crates/allaganeye-core/src/error.rs',
    '複製 spot': 'docs/cli-spec.md', mode: 'checked', gate: 'ci:repo-guards', status: 'active',
    ...overrides,
  };
  return `| ${cd.COLUMNS.map((c) => row[c].replaceAll('|', '/')).join(' | ')} |`;
}

function writeCatalog(dir, rows, header = true) {
  const lines = header ? [`| ${cd.COLUMNS.join(' | ')} |`, `| ${cd.COLUMNS.map(() => '---').join(' | ')} |`, ...rows] : rows;
  const p = path.join(dir, 'catalog.md');
  fs.writeFileSync(p, `${lines.join('\n')}\n`, 'utf8');
  return p;
}

function checkRows(tmp, rows) {
  return cd.check(REPO_ROOT, cd.parseCatalog(writeCatalog(tmp, rows)), REPO_ROOT);
}

test('real catalog id set is pinned and every row has valid mode/gate/status', () => {
  const rows = cd.parseCatalog(CATALOG_PATH);
  assert.deepEqual(new Set(rows.map((r) => r.id)), EXPECTED_IDS);
  for (const r of rows) {
    assert.ok(cd.MODES.has(r.mode), r.id);
    if (r.mode === 'prose-only') assert.equal(r.gate, 'none', r.id);
    else assert.notEqual(r.gate, 'none', r.id);
    assert.ok(cd.STATUS_RE.test(r.status), r.id);
  }
});

test('catalog validation rejects structural and semantic errors', () => {
  const tmp = makeTempDir('allaganeye-decl-');
  try {
    assert.ok(checkRows(tmp, [rowLine({ SSoT: 'allaganeye/does_not_exist.py' })]).some((p) => p.includes('SSoT path missing')));
    assert.ok(checkRows(tmp, [rowLine({ '複製 spot': 'docs/no_such_doc.md' })]).some((p) => p.includes('mirror missing')));
    assert.ok(checkRows(tmp, [rowLine({ gate: 'ci:no-such-job' })]).some((p) => p.includes('job not found')));
    assert.ok(checkRows(tmp, [rowLine({ gate: 'ci:repo-guards:No such step name' })]).some((p) => p.includes('step not found')));
    assert.ok(checkRows(tmp, [rowLine({ gate: 'ci:repo-guards:Verify generated metadata.generated.ts is up to date' })]).some((p) => p.includes('step not found in job repo-guards')));
    assert.deepEqual(checkRows(tmp, [rowLine({ gate: 'ci:gui-frontend:Verify generated metadata.generated.ts is up to date' })]), []);
    assert.ok(checkRows(tmp, [rowLine({ id: 'dup' }), rowLine({ id: 'dup' })]).some((p) => p.includes('duplicate id')));
    assert.ok(checkRows(tmp, [rowLine({ id: 'Not_Kebab' })]).some((p) => p.includes('not kebab-case')));
    assert.ok(checkRows(tmp, [rowLine({ mode: 'prose-only', gate: 'ci:repo-guards' })]).some((p) => p.includes('prose-only must use gate none')));
    assert.ok(checkRows(tmp, [rowLine({ mode: 'checked', gate: 'none' })]).some((p) => p.includes('must declare a gate')));
    assert.ok(checkRows(tmp, [rowLine({ gate: 'script:scripts/check-declarations.mjs::not_implemented_gate', status: 'active' })]).some((p) => p.includes('active gate function not implemented')));
    assert.deepEqual(checkRows(tmp, [rowLine({ gate: 'script:scripts/check-declarations.mjs::not_implemented_gate', status: 'planned:2' })]), []);
    assert.ok(checkRows(tmp, [rowLine({ mode: 'mystery' })]).some((p) => p.includes('unknown mode')));
    assert.ok(checkRows(tmp, [rowLine({ gate: 'ci:repo-guards + ci:no-such-job' })]).some((p) => p.includes('job not found')));

    assert.throws(() => cd.parseCatalog(writeCatalog(tmp, [rowLine()], false)), cd.StructureError);
    assert.throws(() => cd.parseCatalog(writeCatalog(tmp, [])), cd.StructureError);
    assert.throws(() => cd.parseCatalog(writeCatalog(tmp, ['| a | b | c |'])), cd.StructureError);
    assert.throws(() => cd.parseCatalog(path.join(tmp, 'absent.md')), cd.StructureError);
  } finally {
    cleanupDir(tmp);
  }
});

test('check_exit_codes reads Rust error.rs and detects drift and missing file', () => {
  assert.deepEqual(cd.check_exit_codes(REPO_ROOT), []);
  const tmp = makeTempDir('allaganeye-decl-exit-');
  try {
    fs.writeFileSync(path.join(tmp, 'AGENTS.md'), '## Exit Codes\n\n| 0 | ok |\n| 1 | general |\n| 42 | ghost |\n', 'utf8');
    assert.ok(cd.check_exit_codes(tmp).some((p) => p.includes('error.rs')));
    fs.mkdirSync(path.join(tmp, 'crates', 'allaganeye-core', 'src'), { recursive: true });
    fs.writeFileSync(
      path.join(tmp, 'crates', 'allaganeye-core', 'src', 'error.rs'),
      'impl ErrorKind { pub const fn exit_code(self) -> u8 { match self { Self::General => 1, Self::Extra => 99 } } }\n',
      'utf8',
    );
    const problems = cd.check_exit_codes(tmp);
    assert.ok(problems.some((p) => p.includes('99') && p.includes('undocumented')));
    assert.ok(problems.some((p) => p.includes('42') && p.includes('never produced')));
  } finally {
    cleanupDir(tmp);
  }
});

test('check_cli_options matches built Rust CLI and fails closed', () => {
  assert.ok(cd.compareCliOptions(new Set(['--kept', '--undoc']), new Set(['--kept', '--ghost'])).length === 2);
  assert.ok(cd.compareCliOptionsPerCommand(
    { detect: new Set(['--gpu', '--workers']), split: new Set(['--gpu']) },
    { detect: new Set(['--workers']), split: new Set(['--gpu']) },
  ).some((p) => p.includes('detect') && p.includes('--gpu')));
  const cmdDrift = cd.compareCliOptionsPerCommand({ shown: new Set(), extra: new Set() }, { shown: new Set(), ghost: new Set() });
  assert.ok(cmdDrift.some((p) => p.includes('extra')));
  assert.ok(cmdDrift.some((p) => p.includes('ghost')));

  const built = findBuiltRustCli();
  assert.ok(built, 'expected built Rust CLI binary');
  assert.deepEqual(cd.check_cli_options(REPO_ROOT, { rustBin: built }), []);
  const tmp = makeTempDir('allaganeye-decl-cli-');
  try {
    fs.mkdirSync(path.join(tmp, 'docs'), { recursive: true });
    fs.writeFileSync(path.join(tmp, 'docs', 'cli-spec.md'), fs.readFileSync(path.join(REPO_ROOT, 'docs', 'cli-spec.md'), 'utf8'), 'utf8');
    assert.ok(cd.check_cli_options(tmp, { env: {} }).some((p) => p.includes('Rust CLI バイナリが見つからない')));
    assert.ok(cd.check_cli_options(tmp, { rustBin: built, runner: () => ({ status: 0, stdout: 'not-json', stderr: '' }) }).some((p) => p.includes('JSON ではない')));
    assert.ok(cd.check_cli_options(tmp, { rustBin: built, runner: () => ({ status: 0, stdout: '{"commands":{},"global":[]}', stderr: '' }) }).some((p) => p.includes('不正')));
  } finally {
    cleanupDir(tmp);
  }
});

test('real declaration catalog passes full check against repository', () => {
  const built = findBuiltRustCli();
  assert.ok(built, 'expected built Rust CLI binary');
  assert.deepEqual(cd.check(REPO_ROOT, cd.parseCatalog(CATALOG_PATH), REPO_ROOT, { rustBin: built }), []);
});

test('line-refs, bulk-threshold, required-checks, path-refs, indicator-events, and phase-split-thresholds gates', () => {
  assert.deepEqual(cd.check_line_refs(REPO_ROOT), []);
  assert.deepEqual(cd.check_bulk_threshold(REPO_ROOT), []);
  assert.deepEqual(cd.check_required_checks(REPO_ROOT), []);
  assert.deepEqual(cd.check_path_refs(REPO_ROOT), []);
  assert.deepEqual(cd.check_indicator_events(REPO_ROOT), []);
  assert.deepEqual(cd.check_phase_split_thresholds(REPO_ROOT), []);

  const tmp = makeTempDir('allaganeye-decl-gates-');
  try {
    fs.mkdirSync(path.join(tmp, 'docs', 'superpowers'), { recursive: true });
    fs.mkdirSync(path.join(tmp, '.github', 'workflows'), { recursive: true });
    fs.mkdirSync(path.join(tmp, '.github', 'scripts'), { recursive: true });
    fs.mkdirSync(path.join(tmp, 'scripts'), { recursive: true });
    fs.mkdirSync(path.join(tmp, 'schemas'), { recursive: true });

    fs.writeFileSync(path.join(tmp, 'docs', 'sample.md'), 'see `a.rs:12` and `b.mjs:5` and `path/to/file.py:123`\n');
    fs.writeFileSync(path.join(tmp, 'docs', 'superpowers', 'old.md'), '`allaganeye/cli.py:12`\n');
    const lineProbs = cd.check_line_refs(tmp);
    assert.equal(lineProbs.length, 2);

    fs.writeFileSync(path.join(tmp, 'docs', 'v030-baseline-audit.md'), '`scripts/audit-compare.py`\n');
    fs.writeFileSync(path.join(tmp, 'AGENTS.md'), '- 3 件以上の issue 編集\n`docs/no_such_doc.md` `crates/no_such.rs` `obs-plugin/no_such.json` `output/x.json`\n');
    fs.writeFileSync(path.join(tmp, 'docs', 'l2-workflow.md'), 'bulk 閾値 (3 件)\nbulk 閾値 (5 件)\n');
    assert.ok(cd.check_bulk_threshold(tmp).some((p) => p.includes('5 件') && p.includes('3 件')));
    const pathProbs = cd.check_path_refs(tmp);
    assert.ok(pathProbs.some((p) => p.includes('docs/no_such_doc.md')));
    assert.ok(pathProbs.some((p) => p.includes('crates/no_such.rs')));
    assert.ok(pathProbs.some((p) => p.includes('obs-plugin/no_such.json')));
    assert.ok(!pathProbs.some((p) => p.includes('output/x.json')));
    assert.ok(!pathProbs.some((p) => p.includes('v030-baseline-audit.md')));

    fs.writeFileSync(path.join(tmp, 'docs', 'release-process.md'), '## ブランチ保護と required status checks (#947)\n| `repo-guards` | a | b |\n| `ghost-job` | a | b |\n');
    fs.writeFileSync(path.join(tmp, '.github', 'workflows', 'ci.yml'), 'jobs:\n  repo-guards:\n    runs-on: ubuntu\n');
    assert.ok(cd.check_required_checks(tmp).some((p) => p.includes('ghost-job')));

    fs.writeFileSync(path.join(tmp, 'schemas', 'metadata.schema.json'), JSON.stringify({ $defs: { HighlightEvent: { properties: { signal_id: {}, source: {} } } } }));
    fs.writeFileSync(path.join(tmp, 'doc.md'), '# doc\n\n## events\n| `signal_id` |\n\n## other\n`source`\n');
    const evProbs = cd.check_indicator_events(tmp, { eventDocs: [['doc.md', '## events', '## ']] });
    assert.ok(evProbs.some((p) => p.includes('source')) && !evProbs.some((p) => p.includes('signal_id')));
    fs.writeFileSync(path.join(tmp, 'doc.md'), '# doc\n\n## events\n| `signal_id` | `source` |\n\n## other\n');
    assert.deepEqual(cd.check_indicator_events(tmp, { eventDocs: [['doc.md', '## events', '## ']] }), []);
    fs.writeFileSync(path.join(tmp, 'doc.md'), '# doc\n`signal_id` `source`\n');
    assert.ok(cd.check_indicator_events(tmp, { eventDocs: [['doc.md', '## events', '## ']] }).some((p) => p.includes('block')));

    const scopeSrc = fs.readFileSync(path.join(REPO_ROOT, 'scripts', 'check-scope.mjs'), 'utf8');
    const jsSrc = fs.readFileSync(path.join(REPO_ROOT, '.github', 'scripts', 'check-pr-checklist.js'), 'utf8');
    fs.writeFileSync(path.join(tmp, 'scripts', 'check-scope.mjs'), scopeSrc);
    fs.writeFileSync(path.join(tmp, '.github', 'scripts', 'check-pr-checklist.js'), jsSrc.replace('const MAX_PHASE_LINES = 1000;', 'const MAX_PHASE_LINES = 800;'));
    assert.ok(cd.check_phase_split_thresholds(tmp).some((p) => p.includes('MAX_PHASE_LINES')));
    fs.writeFileSync(path.join(tmp, '.github', 'scripts', 'check-pr-checklist.js'), jsSrc.replace('/^tests\\//,', '/^other_tests\\//,'));
    assert.ok(cd.check_phase_split_thresholds(tmp).some((p) => p.includes('規模除外パターン集合が不一致')));
  } finally {
    cleanupDir(tmp);
  }
});

test('main CLI exits 0 on valid catalog, 1 on drift, and 2 on structure or arg error', () => {
  const tmp = makeTempDir('allaganeye-decl-main-');
  try {
    const okCat = writeCatalog(tmp, [rowLine()]);
    const driftCat = writeCatalog(path.join(tmp, 'd') && (fs.mkdirSync(path.join(tmp, 'd')), path.join(tmp, 'd')), [rowLine({ SSoT: 'nope.rs' })]);
    const badCat = writeCatalog(path.join(tmp, 'b') && (fs.mkdirSync(path.join(tmp, 'b')), path.join(tmp, 'b')), [], false);
    assert.equal(spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', REPO_ROOT, '--catalog', okCat, '--gate-root', REPO_ROOT], { encoding: 'utf8' }).status, 0);
    assert.equal(spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', REPO_ROOT, '--catalog', driftCat, '--gate-root', REPO_ROOT], { encoding: 'utf8' }).status, 1);
    assert.equal(spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', REPO_ROOT, '--catalog', badCat, '--gate-root', REPO_ROOT], { encoding: 'utf8' }).status, 2);
    assert.equal(spawnSync(process.execPath, [SCRIPT_PATH, '--bogus'], { encoding: 'utf8' }).status, 2);
  } finally {
    cleanupDir(tmp);
  }
});
