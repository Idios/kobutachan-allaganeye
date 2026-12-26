import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import * as guard from '../check-feature-announcement.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-feature-announcement.mjs');
const EXPECTED_COMMANDS = new Set([
  'clips', 'debug-brightness', 'detect', 'export', 'indicators', 'minimap', 'split',
]);

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function cleanupDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
}

function findBuiltRustCli() {
  const exe = process.platform === 'win32' ? 'allaganeye.exe' : 'allaganeye';
  for (const profile of ['release', 'debug']) {
    const candidate = path.join(REPO_ROOT, 'target', profile, exe);
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}

const EVASIONS = [
  ['bare-english-word-in-prose', '出力先: D&D 時は allaganeye-*\\output\\、GUI 時は画面上で export 先を指定'],
  ['product-name-in-zip-filename', '**Assets** から `allaganeye-*-windows.zip` をクリックしてダウンロードします。'],
  ['product-name-inside-repo-url', '<a href="https://github.com/Idios/kobutachan-allaganeye">export</a>'],
  ['command-name-as-substring-of-longer-word', '検出された区間は exported / detected として metadata に残ります。'],
  ['name-only-in-a-table-cell', '| `export` | 並列書き出し | v0.3.0 |'],
  ['hyphen-glued-to-another-token', '内部識別子は pre-export-hook と呼ばれます。'],
  ['inside-an-html-comment', '<!-- allaganeye export metadata.json -->'],
  ['inside-a-multi-line-html-comment', '<!--\nTODO: 後で書く\nallaganeye export metadata.json\n-->'],
  ['inside-unclosed-html-comment', '<!-- TODO\nallaganeye export metadata.json\nmore text'],
];

for (const [label, text] of EVASIONS) {
  test(`evasion does not count as announcement: ${label}`, () => {
    assert.equal(guard.isAnnounced('export', text), false);
  });
}

const ANNOUNCED = [
  ['bat-launcher-form', 'detect', '    allaganeye.bat detect "C:\\Users\\あなた\\Videos\\動画.mkv"'],
  ['bare-entrypoint-form', 'minimap', 'allaganeye minimap <metadata.json> --region X,Y,W,H'],
  ['hyphenated-command-name', 'debug-brightness', 'allaganeye debug-brightness <video_path>'],
  ['inside-a-fenced-code-block', 'export', '```bash\nallaganeye export metadata.json -o out/\n```'],
  ['inside-an-html-code-element', 'split', '<code>allaganeye.bat split &quot;C:\\video.mkv&quot;</code>'],
];

for (const [label, command, text] of ANNOUNCED) {
  test(`invocation form counts as announcement: ${label}`, () => {
    assert.equal(guard.isAnnounced(command, text), true);
  });
}

test('checkAnnouncements reports missing pairs and fails closed on empty inputs', () => {
  const surfaces = [
    new guard.Surface('README.md', 'allaganeye split video.mkv'),
    new guard.Surface('docs/quickstart.md', 'allaganeye split video.mkv'),
  ];
  assert.deepEqual(
    guard.checkAnnouncements(new Set(['split', 'minimap']), surfaces).map((v) => [v.command, v.surface]),
    [['minimap', 'README.md'], ['minimap', 'docs/quickstart.md']],
  );
  const full = 'allaganeye split x\nallaganeye minimap y\n';
  assert.deepEqual(
    guard.checkAnnouncements(new Set(['split', 'minimap']), [new guard.Surface('a', full)]),
    [],
  );
  assert.throws(() => guard.checkAnnouncements(new Set(), [new guard.Surface('README.md', '')]), guard.GuardStructureError);
  assert.throws(() => guard.checkAnnouncements(new Set(['split']), []), guard.GuardStructureError);
});

test('collectShippedCommandsRust fails closed on missing binary and invalid output', () => {
  const tmp = makeTempDir('allaganeye-feat-rust-');
  try {
    assert.throws(
      () => guard.collectShippedCommandsRust({ repoRoot: tmp, env: {} }),
      guard.GuardStructureError,
    );
    const fakeBin = path.join(tmp, 'allaganeye');
    fs.writeFileSync(fakeBin, '', 'utf8');
    const badResults = [
      { status: 0, stdout: '[]', stderr: '' },
      { status: 0, stdout: 'not-json', stderr: '' },
      { status: 0, stdout: '[1, 2]', stderr: '' },
      { status: 0, stdout: '[""]', stderr: '' },
      { status: 1, stdout: '', stderr: 'boom' },
      { status: null, stdout: '', stderr: '', error: new Error('spawn failed') },
    ];
    for (const bad of badResults) {
      assert.throws(
        () => guard.collectShippedCommandsRust({ repoRoot: tmp, rustBin: fakeBin, runner: () => bad }),
        guard.GuardStructureError,
      );
    }
  } finally {
    cleanupDir(tmp);
  }
});

test('renderPortableReadme fails closed on missing pwsh, missing ps1, rc!=0, and invalid output', () => {
  const tmp = makeTempDir('allaganeye-feat-ps-');
  try {
    assert.throws(
      () => guard.renderPortableReadme(REPO_ROOT, { findPs: () => null }),
      guard.GuardStructureError,
    );
    assert.throws(
      () => guard.renderPortableReadme(tmp, { findPs: () => '/usr/bin/pwsh', runner: () => ({ status: 0, stdout: 'allaganeye split', stderr: '' }) }),
      guard.GuardStructureError,
    );
    fs.mkdirSync(path.join(tmp, 'scripts'), { recursive: true });
    fs.writeFileSync(path.join(tmp, 'scripts', 'build-portable-zip.ps1'), '# stub\n', 'utf8');
    assert.throws(
      () => guard.renderPortableReadme(tmp, { findPs: () => '/usr/bin/pwsh', runner: () => ({ status: 1, stdout: '', stderr: 'fail' }) }),
      guard.GuardStructureError,
    );
    assert.throws(
      () => guard.renderPortableReadme(tmp, { findPs: () => '/usr/bin/pwsh', runner: () => ({ status: 0, stdout: 'no marker here', stderr: '' }) }),
      guard.GuardStructureError,
    );
    const rendered = guard.renderPortableReadme(tmp, {
      findPs: () => '/usr/bin/pwsh',
      runner: () => ({ status: 0, stdout: 'allaganeye split video.mkv\n', stderr: '' }),
    });
    assert.match(rendered, /allaganeye split/);
  } finally {
    cleanupDir(tmp);
  }
});

test('built Rust CLI registry matches expected commands and real docs announce all of them', () => {
  const built = findBuiltRustCli();
  assert.ok(built, 'expected built target/{release,debug}/allaganeye binary');
  const commands = guard.collectShippedCommandsRust({ repoRoot: REPO_ROOT, rustBin: built });
  assert.deepEqual(commands, EXPECTED_COMMANDS);
  assert.equal(commands.has('encoder-slots'), false);

  const surfaces = guard.DOC_SURFACES.map(
    (rel) => new guard.Surface(rel, fs.readFileSync(path.join(REPO_ROOT, ...rel.split('/')), 'utf8')),
  );
  assert.deepEqual(guard.checkAnnouncements(commands, surfaces), []);
});

test('subprocess CLI E2E with shim pwsh verifies exit 0, exit 1, and exit 2', () => {
  const built = findBuiltRustCli();
  assert.ok(built, 'expected built Rust CLI binary');
  const tmp = makeTempDir('allaganeye-feat-e2e-');
  const binDir = path.join(tmp, 'bin');
  const repoDir = path.join(tmp, 'repo');
  try {
    fs.mkdirSync(binDir, { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'docs'), { recursive: true });
    fs.mkdirSync(path.join(repoDir, 'scripts'), { recursive: true });

    const allCmdsText = [...EXPECTED_COMMANDS].sort().map((c) => `allaganeye ${c} arg`).join('\n');
    fs.writeFileSync(path.join(repoDir, 'README.md'), `${allCmdsText}\n`, 'utf8');
    fs.writeFileSync(path.join(repoDir, 'docs', 'quickstart.md'), `${allCmdsText}\n`, 'utf8');
    fs.writeFileSync(path.join(repoDir, 'scripts', 'build-portable-zip.ps1'), '# stub\n', 'utf8');

    const shimPwsh = path.join(binDir, 'pwsh');
    fs.writeFileSync(shimPwsh, `#!/bin/sh\nprintf '%s\\n' ${allCmdsText.split('\n').map((l) => `'${l}'`).join(' ')}\n`, { mode: 0o755 });

    const ok = spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', repoDir, '--rust-bin', built], {
      env: { ...process.env, PATH: binDir },
      encoding: 'utf8',
    });
    assert.equal(ok.status, 0, `stdout=${ok.stdout} stderr=${ok.stderr}`);

    // Remove minimap invocation -> exit 1
    fs.writeFileSync(
      path.join(repoDir, 'README.md'),
      allCmdsText.replace('allaganeye minimap', 'allaganeye MINIMAP-REMOVED'),
      'utf8',
    );
    const drift = spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', repoDir, '--rust-bin', built], {
      env: { ...process.env, PATH: binDir },
      encoding: 'utf8',
    });
    assert.equal(drift.status, 1, `stdout=${drift.stdout} stderr=${drift.stderr}`);
    assert.match(drift.stderr, /minimap/);

    // Missing PowerShell -> exit 2
    const noPs = spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', repoDir, '--rust-bin', built], {
      env: { PATH: '' },
      encoding: 'utf8',
    });
    assert.equal(noPs.status, 2, `stdout=${noPs.stdout} stderr=${noPs.stderr}`);

    // Empty repo missing surfaces -> exit 2
    const emptyRepo = path.join(tmp, 'empty');
    fs.mkdirSync(emptyRepo);
    const missingSurfaces = spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', emptyRepo, '--rust-bin', built], {
      env: { ...process.env, PATH: binDir },
      encoding: 'utf8',
    });
    assert.equal(missingSurfaces.status, 2, `stdout=${missingSurfaces.stdout} stderr=${missingSurfaces.stderr}`);
  } finally {
    cleanupDir(tmp);
  }
});
