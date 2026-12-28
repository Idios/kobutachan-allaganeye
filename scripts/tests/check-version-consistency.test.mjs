import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as changelogStyle from '../check-changelog-style.mjs';
import * as cvc from '../check-version-consistency.mjs';
import * as ern from '../extract-release-notes.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-cvc-'));
  try {
    return fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function writeFile(root, rel, content) {
  const full = path.join(root, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content, 'utf8');
}

function writeSyntheticRepo(root, versions = {}) {
  const v = (k) => (Object.hasOwn(versions, k) ? versions[k] : '0.3.0');
  writeFile(root, 'gui/src-tauri/tauri.conf.json', JSON.stringify({ productName: 'Allagan Eye', version: v('tauri') }));
  writeFile(root, 'Cargo.toml', `[workspace]\nmembers = ["gui/src-tauri", "crates/allaganeye-core", "crates/allaganeye-cli", "crates/allaganeye-obs-core"]\n\n[workspace.package]\nversion = "${v('cargo_toml')}"\nedition = "2021"\n`);
  writeFile(root, 'gui/package.json', JSON.stringify({ name: 'allaganeye-gui', version: v('pkg_json') }));
  writeFile(
    root,
    'gui/package-lock.json',
    JSON.stringify({
      name: 'allaganeye-gui',
      version: v('pkg_lock_root'),
      lockfileVersion: 3,
      packages: { '': { name: 'allaganeye-gui', version: v('pkg_lock_nested') } },
    }),
  );
  writeFile(
    root,
    'Cargo.lock',
    `# generated\nversion = 4\n\n[[package]]\nname = "allaganeye-gui"\nversion = "${v('cargo_lock_gui')}"\n\n[[package]]\nname = "allaganeye-core"\nversion = "${v('cargo_lock_core')}"\n\n[[package]]\nname = "allaganeye-cli"\nversion = "${v('cargo_lock_cli')}"\n\n[[package]]\nname = "allaganeye-obs-core"\nversion = "${v('cargo_lock_obs_core')}"\n\n[[package]]\nname = "serde"\nversion = "1.0.230"\n`,
  );
  writeFile(root, 'obs-plugin/data/manifest.json', JSON.stringify({ id: 'allaganeye-obs', version: v('obs_manifest') }));
  writeFile(root, 'obs-plugin/installer/allaganeye-obs.iss', `\uFEFF#define MyAppName "Allagan Eye OBS Plugin"\n#define MyAppVersion "${v('obs_iss')}" ; comment\n`);
  const mainUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-v${ver}-windows.zip`;
  const obsExeUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v${ver}-windows-installer.exe`;
  const obsZipUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v${ver}-windows.zip`;
  writeFile(
    root,
    'README.md',
    `<a href="${mainUrl(v('readme_main'))}"><img alt="Latest release" src="https://img.shields.io/github/v/release/Idios/kobutachan-allaganeye"/></a>\n`
      + `<a href="${mainUrl(v('readme_main'))}"><b><code>allaganeye-v${v('readme_main')}-windows.zip</code></b></a>\n`
      + `<a href="${obsExeUrl(v('readme_obs_installer'))}"><code>allaganeye-obs-plugin-v${v('readme_obs_installer')}-windows-installer.exe</code></a>\n`
      + `<a href="${obsZipUrl(v('readme_obs_zip'))}"><code>allaganeye-obs-plugin-v${v('readme_obs_zip')}-windows.zip</code></a>\n`,
  );
  writeFile(
    root,
    'docs/quickstart.md',
    `## 1.1\n\n[allaganeye-v${v('quickstart')}-windows.zip](${mainUrl(v('quickstart'))})\n\n`
      + `## 7.\n\n1. [allaganeye-v${v('quickstart')}-windows.zip](${mainUrl(v('quickstart'))})\n`,
  );
  writeFile(
    root,
    'docs/obs-plugin-guide.md',
    `| 通常版 | [allaganeye-obs-plugin-v${v('obs_guide_installer')}-windows-installer.exe](${obsExeUrl(v('obs_guide_installer'))}) |\n`
      + `| Portable | [allaganeye-obs-plugin-v${v('obs_guide_zip')}-windows.zip](${obsZipUrl(v('obs_guide_zip'))}) |\n`,
  );
  writeFile(
    root,
    '_layouts/default.html',
    `<nav><a href="${mainUrl(v('layout'))}">ダウンロード</a></nav>\n`
      + `<footer><a href="${mainUrl(v('layout'))}">Download</a></footer>\n`,
  );
}

function writeChangelog(root, entries, { crlf = false, extra = '' } = {}) {
  const eol = crlf ? '\r\n' : '\n';
  const lines = ['# Changelog', ''];
  for (const [ver, dt] of entries) {
    lines.push(dt === null ? `## [${ver}]` : `## [${ver}] - ${dt}`, '', `- entry for ${ver}`, '');
  }
  if (extra) lines.push(extra);
  const full = path.join(root, 'CHANGELOG.md');
  fs.writeFileSync(full, lines.join(eol) + eol, 'utf8');
}

function runMain(argv, env = {}) {
  let out = '';
  const code = cvc.main(argv, { stdout: (s) => { out += s; }, env });
  return { code, out };
}

test('all locations agree returns 0 and matching tag returns 0', () => {
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeChangelog(dir, [['0.3.0', '2026-08-04'], ['0.2.1', '2026-05-17']]);
    const ok = runMain(['--repo-root', dir]);
    assert.equal(ok.code, 0, ok.out);
    assert.match(ok.out, /OK: 全 18 箇所が 0\.3\.0 で一致しています/);

    const tagOk = runMain(['--repo-root', dir, '--tag', 'v0.3.0']);
    assert.equal(tagOk.code, 0, tagOk.out);
  });
});

test('each location mismatch returns 1 and reports every offending location', () => {
  const keys = [
    'tauri',
    'cargo_toml',
    'pkg_json',
    'pkg_lock_root',
    'pkg_lock_nested',
    'cargo_lock_gui',
    'cargo_lock_core',
    'cargo_lock_cli',
    'cargo_lock_obs_core',
    'obs_manifest',
    'obs_iss',
    'readme_main',
    'readme_obs_installer',
    'readme_obs_zip',
    'quickstart',
    'obs_guide_installer',
    'obs_guide_zip',
    'layout',
  ];
  for (const key of keys) {
    withTempDir((dir) => {
      writeSyntheticRepo(dir, { [key]: '0.9.9' });
      const res = runMain(['--repo-root', dir]);
      assert.equal(res.code, 1, `${key}: ${res.out}`);
      assert.match(res.out, /0\.9\.9/);
      assert.match(res.out, /0\.3\.0/);
    });
  }
});

test('package-lock nested mismatch and Cargo.lock format/dep ignore', () => {
  withTempDir((dir) => {
    writeSyntheticRepo(dir, { pkg_lock_nested: '0.2.0' });
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1);
    assert.match(res.out, /packages\[""\]\.version/);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 0, res.out);
  });
});

test('Cargo.lock missing or duplicate package entry returns 2', () => {
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'Cargo.lock', 'version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.230"\n');
    assert.equal(runMain(['--repo-root', dir]).code, 2);

    writeFile(
      dir,
      'Cargo.lock',
      'version = 4\n\n[[package]]\nname = "allaganeye-gui"\nversion = "0.3.0"\n\n[[package]]\nname = "allaganeye-gui"\nversion = "0.3.0"\n',
    );
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });
});

test('tag mismatch returns 1; missing file / field / unparseable file return 2', () => {
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeChangelog(dir, [['0.3.0', '2026-08-04']]);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.4.0']).code, 1);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    fs.unlinkSync(path.join(dir, 'gui/package.json'));
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'gui/package.json', JSON.stringify({ name: 'allaganeye-gui' }));
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'gui/package.json', '{broken json');
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'Cargo.toml', '[workspace\nversion = "0.3.0"\n');
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });
});

test('parseToml handles inline tables, multiline arrays, comments, and rejects bad syntax', () => {
  const parsed = cvc.parseToml(
    '# comment\n[workspace]\nmembers = [\n  "a",\n  "b", # trailing\n]\n\n[workspace.dependencies]\nserde = { version = "=1.0.230", features = ["derive"] }\nflag = true\ncount = 42\n\n[[package]]\nname = "x"\nversion = \'0.5.0\'\n',
  );
  assert.deepEqual(parsed.workspace.members, ['a', 'b']);
  assert.equal(parsed.workspace.dependencies.serde.version, '=1.0.230');
  assert.deepEqual(parsed.workspace.dependencies.serde.features, ['derive']);
  assert.equal(parsed.workspace.dependencies.flag, true);
  assert.equal(parsed.workspace.dependencies.count, 42);
  assert.equal(parsed.package[0].version, '0.5.0');

  for (const bad of ['[a]\nx = 1\nx = 2\n', '[a]\nx = "unterminated\n', '[a]\nx = [1, 2\n', '[a]\n[a]\n']) {
    assert.throws(() => cvc.parseToml(bad), cvc.VersionProbeError);
  }
});

test('parseIssDefines supports BOM, trailing comment, and rejects duplicates or invalid MyAppVersion', () => {
  const parsed = cvc.parseIssDefines('\uFEFF#define MyAppVersion "0.5.0" ; trailing\r\n#define MyAppName "Test"\r\n');
  assert.equal(parsed.MyAppVersion, '0.5.0');
  assert.equal(parsed.MyAppName, 'Test');
  assert.equal(cvc.parseIssDefines('#define MyAppVersion "1.2.3"\n').MyAppVersion, '1.2.3');
  assert.throws(() => cvc.parseIssDefines('#define MyAppVersion "0.5.0"\n#define MyAppVersion "0.5.1"\n'), cvc.VersionProbeError);

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'obs-plugin/installer/allaganeye-obs.iss', '#define MyAppVersion "0.5.0"\n#define MyAppVersion "0.5.0"\n');
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'obs-plugin/installer/allaganeye-obs.iss', '#define MyAppVersion 0.5.0\n');
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });
});

test('--list-paths emits deduped LF-only paths without reading files; --github-output works', () => {
  withTempDir((dir) => {
    const res = runMain(['--repo-root', dir, '--list-paths']);
    assert.equal(res.code, 0);
    assert.ok(!res.out.includes('\r'));
    const lines = res.out.trimEnd().split('\n');
    assert.deepEqual(lines, [...new Set(cvc.VERSION_LOCATIONS.map((l) => l.path))]);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    assert.equal(runMain(['--repo-root', dir, '--github-output'], {}).code, 2);
    const outFile = path.join(dir, 'github_output.txt');
    const ok = runMain(['--repo-root', dir, '--github-output'], { GITHUB_OUTPUT: outFile });
    assert.equal(ok.code, 0);
    assert.equal(fs.readFileSync(outFile, 'utf8'), 'version=0.3.0\n');
  });
});

test('real repo versions are consistent and docs/versioning.md matches VERSION_LOCATIONS', () => {
  const res = runMain(['--repo-root', REPO_ROOT]);
  assert.equal(res.code, 0, res.out);

  const doc = fs.readFileSync(path.join(REPO_ROOT, 'docs/versioning.md'), 'utf8');
  const documented = parseDocumentedFields(doc);
  const guarded = new Set(
    cvc.VERSION_LOCATIONS.flatMap((loc) => loc.keys.map((keys) => `${loc.path}::${cvc.fieldLabel(loc, keys)}`)),
  );
  assert.deepEqual(documented, guarded);

  for (const [desc, oldStr, newStr] of [
    ['nested field dropped', '`version` と `packages[""].version` の**両方**', '`version`'],
    ['Cargo.lock selector wrong', 'package[name=allaganeye-gui].version', 'package[name=some-other-crate].version'],
    ['key path shallower', '`workspace.package.version`', '`version`'],
  ]) {
    const drifted = doc.replace(oldStr, newStr);
    assert.notEqual(drifted, doc, desc);
    assert.notDeepEqual(parseDocumentedFields(drifted), guarded, desc);
  }
});

function parseDocumentedFields(doc) {
  const section = doc.split('## バージョン管理場所')[1].split('\n## ')[0];
  const fields = new Set();
  for (const line of section.split(/\r?\n/)) {
    if (!line.startsWith('| `')) continue;
    const cells = line.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map((c) => c.trim());
    const pm = /^`([^`]+)`/.exec(cells[0]);
    assert.ok(pm);
    for (const fm of cells[1].matchAll(/`([^`]+)`/g)) {
      fields.add(`${pm[1]}::${fm[1]}`);
    }
  }
  return fields;
}

test('CHANGELOG date, JST midnight, timezone parity, and doc check', () => {
  assert.equal(cvc.CHANGELOG_TIMEZONE_NAME, 'Asia/Tokyo');
  assert.equal(cvc.parseReferenceDate('2026-08-06T15:00:00Z'), '2026-08-07');
  assert.equal(cvc.parseReferenceDate('2026-08-06T23:59:59+09:00'), '2026-08-06');
  assert.equal(cvc.parseReferenceDate('2026-08-06T10:00:00-05:00'), '2026-08-07');

  const fmt = new Intl.DateTimeFormat('en-CA', { timeZone: 'Asia/Tokyo', year: 'numeric', month: '2-digit', day: '2-digit' });
  for (const iso of ['2026-01-01T00:00:00Z', '2026-07-15T14:59:59Z', '2026-07-15T15:00:00Z', '2026-12-31T15:00:00Z']) {
    assert.equal(cvc.parseReferenceDate(iso), fmt.format(new Date(iso)));
  }

  const releaseDoc = fs.readFileSync(path.join(REPO_ROOT, 'docs/release-process.md'), 'utf8');
  assert.ok(releaseDoc.includes('Asia/Tokyo'));

  assert.throws(() => cvc.parseReferenceDate('2026-08-07T00:00:00'), cvc.VersionProbeError);
  assert.throws(() => cvc.parseReferenceDate('2026-02-30T00:00:00Z'), cvc.VersionProbeError);
  assert.throws(() => cvc.parseReferenceDate('not-a-date'), cvc.VersionProbeError);
});

test('CHANGELOG heading validation, bump direction, pre-release, fences, and CRLF', () => {
  const prep = (dir, ver, date, prev = ['0.0.1', '2020-01-01'], extraOpts = {}) => {
    writeSyntheticRepo(dir, Object.fromEntries(
      [
        'tauri', 'cargo_toml', 'pkg_json', 'pkg_lock_root', 'pkg_lock_nested',
        'cargo_lock_gui', 'cargo_lock_core', 'cargo_lock_cli', 'cargo_lock_obs_core',
        'obs_manifest', 'obs_iss',
        'readme_main', 'readme_obs_installer', 'readme_obs_zip',
        'quickstart', 'obs_guide_installer', 'obs_guide_zip', 'layout',
      ].map((k) => [k, ver]),
    ));
    writeChangelog(dir, [[ver, date], prev], extraOpts);
  };

  withTempDir((dir) => {
    prep(dir, '0.3.1', '2026-08-07');
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1', '--changelog-date-from', '2026-08-06T15:00:00Z']).code, 0);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1', '--changelog-date-from', '2026-08-06T14:59:59Z']).code, 1);
    assert.equal(runMain(['--repo-root', dir, '--changelog-date-from', '2026-08-06T15:00:00Z']).code, 2);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1', '--changelog-date-from', '2026-08-07T00:00:00']).code, 2);
  });

  withTempDir((dir) => {
    prep(dir, '0.3.1', '2026-08-07', ['0.4.0', '2026-08-01']);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1']).code, 1);
  });

  withTempDir((dir) => {
    prep(dir, '0.3.1', '2026-08-07', ['0.3.1-rc1', '2026-08-01']);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1']).code, 0);
  });

  withTempDir((dir) => {
    prep(dir, '0.3.1-rc1', '2026-08-07');
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.1-rc1']).code, 1);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeChangelog(dir, [['0.3.0', null]]);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0']).code, 1);

    writeChangelog(dir, [['0.3.0', '2026-02-30']]);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0']).code, 1);

    writeChangelog(dir, [['0.3.0', '2026-08-04'], ['0.3.0', '2026-08-05']]);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0']).code, 1);

    writeChangelog(dir, [['0.3.0', '2026-08-04']], {
      extra: '````\n```\n## [9.9.9] - 2026-01-01\n```\n````\n',
    });
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0']).code, 0);

    writeChangelog(dir, [['0.3.0', '2026-08-04']], { crlf: true });
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0', '--changelog-date-from', '2026-08-04T00:00:00+09:00']).code, 0);
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0', '--changelog-date-from', '2026-08-05T00:00:00+09:00']).code, 1);

    fs.unlinkSync(path.join(dir, 'CHANGELOG.md'));
    assert.equal(runMain(['--repo-root', dir, '--tag', 'v0.3.0']).code, 2);
  });
});

test('3-way maskFencedBlocks implementations stay in sync', () => {
  const samples = [
    'plain\n## [1.0.0] - 2026-01-01\n',
    '```md\n## [9.9.9] - 2026-01-01\n```\n## [0.3.0] - 2026-08-04\n',
    '````\n```\n## [9.9.9] - 2026-01-01\n```\n````\n',
    '~~~\n## [9.9.9] - 2026-01-01\n```\n~~~\n',
    '```\r\n## [9.9.9] - 2026-01-01\r\n```\r\n',
    '```\nunclosed\n## [9.9.9]\n',
    '',
  ];
  for (const s of samples) {
    const a = cvc.maskFencedBlocks(s);
    const b = ern.maskFencedBlocks(s);
    const c = changelogStyle.maskFencedBlocks(s);
    assert.equal(a, b);
    assert.equal(b, c);
    assert.equal(a.length, s.length);
  }
});

test('release workflows preserve taggerdate, explicit refspec, and job separation', () => {
  const effective = (name) =>
    fs
      .readFileSync(path.join(REPO_ROOT, '.github/workflows', name), 'utf8')
      .split(/\r?\n/)
      .filter((l) => l.trim() && !l.trimStart().startsWith('#'))
      .join('\n');

  const build = effective('release-build.yml');
  assert.ok(build.includes('--changelog-date-from'));
  assert.ok(build.includes('taggerdate'));
  assert.ok(!build.includes('head_commit'));
  assert.ok(build.includes('refs/tags/${TAG}:refs/tags/${TAG}'));
  assert.ok(!build.includes('fetch-tags: true'));
  assert.ok(build.includes('  build-obs-plugin-windows:'));
  assert.ok(build.includes('allaganeye-obs-plugin-windows-v${{ needs.version-check.outputs.version }}'));
  assert.ok(build.includes('allaganeye-obs-plugin-installer-v${{ needs.version-check.outputs.version }}'));

  const releaseRaw = fs.readFileSync(path.join(REPO_ROOT, '.github/workflows', 'release.yml'), 'utf8');
  assert.ok(releaseRaw.includes('Cargo.lock'));
  assert.ok(releaseRaw.includes('scripts/build-obs-plugin.ps1'));
  assert.ok(releaseRaw.includes('obs-plugin/**'));
  assert.ok(!releaseRaw.includes('constraints.txt'));
  assert.ok(!releaseRaw.includes('pyproject.toml'));
  const prFacing = effective('release.yml');
  assert.ok(!prFacing.includes('  release:'));
  assert.ok(!prFacing.includes('\ntags:'));
  assert.ok(prFacing.includes('uses: ./.github/workflows/release-build.yml'));

  const publish = effective('release-publish.yml');
  assert.ok(publish.includes('tags:'));
  assert.ok(publish.includes('  release:'));
  assert.ok(publish.includes('needs: [build]'));
  assert.ok(publish.includes('uses: ./.github/workflows/release-build.yml'));
  assert.ok(publish.includes('allaganeye-obs-plugin-v*-windows.zip'));
  assert.ok(publish.includes('allaganeye-obs-plugin-v*-windows-installer.exe'));
});

test('download-doc checks detect partial mismatches, missing URLs, bad suffixes, and missing files', () => {
  const mainUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-v${ver}-windows.zip`;
  const obsExeUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v${ver}-windows-installer.exe`;
  const obsZipUrl = (ver) => `https://clip.allaganeye.cc/downloads/allaganeye-obs-plugin-v${ver}-windows.zip`;

  // README URL vs label mismatch
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'README.md',
      `<a href="${mainUrl('0.3.0')}"><b><code>allaganeye-v0.2.9-windows.zip</code></b></a>\n`
        + `<a href="${obsExeUrl('0.3.0')}">exe</a>\n`
        + `<a href="${obsZipUrl('0.3.0')}">zip</a>\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
    assert.match(res.out, /README\.md/);
  });

  // README badge URL mismatch
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'README.md',
      `<a href="${mainUrl('0.2.9')}"><img alt="Latest release" src="https://img.shields.io/github/v/release/Idios/kobutachan-allaganeye"/></a>\n`
        + `<a href="${mainUrl('0.3.0')}"><b><code>allaganeye-v0.3.0-windows.zip</code></b></a>\n`
        + `<a href="${obsExeUrl('0.3.0')}">exe</a>\n`
        + `<a href="${obsZipUrl('0.3.0')}">zip</a>\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
    assert.match(res.out, /README\.md/);
  });

  // docs/quickstart.md partial URL mismatch
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/quickstart.md',
      `## 1.1\n\n[allaganeye-v0.3.0-windows.zip](${mainUrl('0.3.0')})\n\n`
        + `## 7.\n\n1. [allaganeye-v0.2.9-windows.zip](${mainUrl('0.2.9')})\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
    assert.match(res.out, /docs\/quickstart\.md/);
  });

  // docs/obs-plugin-guide.md partial URL/label mismatch & missing OBS installer URL
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/obs-plugin-guide.md',
      `| 通常版 | [allaganeye-obs-plugin-v0.2.9-windows-installer.exe](${obsExeUrl('0.3.0')}) |\n`
        + `| Portable | [allaganeye-obs-plugin-v0.3.0-windows.zip](${obsZipUrl('0.3.0')}) |\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
    assert.match(res.out, /docs\/obs-plugin-guide\.md/);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'docs/obs-plugin-guide.md', `[zip](${obsZipUrl('0.3.0')})\n`);
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // _layouts/default.html header vs footer mismatch & missing URL
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      '_layouts/default.html',
      `<nav><a href="${mainUrl('0.3.0')}">ダウンロード</a></nav>\n`
        + `<footer><a href="${mainUrl('0.2.9')}">Download</a></footer>\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
    assert.match(res.out, /_layouts\/default\.html/);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, '_layouts/default.html', '<nav><a href="/">home</a></nav>\n');
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // bad suffixes (.zipx / .exex) return exit 2
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'README.md',
      `<a href="${mainUrl('0.3.0')}x">dl</a>\n<a href="${obsExeUrl('0.3.0')}">exe</a>\n<a href="${obsZipUrl('0.3.0')}">zip</a>\n`,
    );
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/obs-plugin-guide.md',
      `<a href="${obsExeUrl('0.3.0')}x">exe</a>\n<a href="${obsZipUrl('0.3.0')}">zip</a>\n`,
    );
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // missing docs/quickstart.md returns exit 2
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    fs.unlinkSync(path.join(dir, 'docs/quickstart.md'));
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // dotted extensions (.sig / .bak / .sha256) cannot satisfy urlRe, while sentence-ending '.' passes
  for (const suffix of ['.sig', '.bak', '.sha256']) {
    withTempDir((dir) => {
      writeSyntheticRepo(dir);
      writeFile(
        dir,
        'README.md',
        `<a href="${mainUrl('0.3.0')}${suffix}">dl</a>\n`
          + `<a href="${obsExeUrl('0.3.0')}">exe</a>\n`
          + `<a href="${obsZipUrl('0.3.0')}">zip</a>\n`,
      );
      assert.equal(runMain(['--repo-root', dir]).code, 2, `suffix ${suffix}`);
    });
  }

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/quickstart.md',
      `Download ${mainUrl('0.3.0')}.\n`
        + `Ignored: foo-allaganeye-v0.2.9-windows.zip ${mainUrl('0.2.9')}.sig ${mainUrl('0.2.9')}.bak ${mainUrl('0.2.9')}.sha256x ${mainUrl('0.2.9')}.sha256.bak\n`,
    );
    const ok = runMain(['--repo-root', dir]);
    assert.equal(ok.code, 0, ok.out);
  });

  // stale .sha256 checksum link is still caught by fileRe
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/quickstart.md',
      `${mainUrl('0.3.0')}\n${mainUrl('0.2.9')}.sha256\n`,
    );
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /0\.2\.9/);
  });

  // leading URL boundary rejects prefixed or redirect-wrapped URLs
  for (const badPrefix of ['x', 'https://example.com/?next=']) {
    withTempDir((dir) => {
      writeSyntheticRepo(dir);
      writeFile(dir, 'docs/quickstart.md', `${badPrefix}${mainUrl('0.3.0')}\n`);
      assert.equal(runMain(['--repo-root', dir]).code, 2, badPrefix);
    });
  }

  // fenced code blocks are masked (stale ignored; URL only in fence -> exit 2)
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(
      dir,
      'docs/quickstart.md',
      `${mainUrl('0.3.0')}\n\`\`\`text\n${mainUrl('0.2.9')}\n\`\`\`\n`,
    );
    const ok = runMain(['--repo-root', dir]);
    assert.equal(ok.code, 0, ok.out);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'docs/quickstart.md', `\`\`\`text\n${mainUrl('0.3.0')}\n\`\`\`\n`);
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // missing README.md and missing OBS zip URL return exit 2
  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    fs.unlinkSync(path.join(dir, 'README.md'));
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  withTempDir((dir) => {
    writeSyntheticRepo(dir);
    writeFile(dir, 'docs/obs-plugin-guide.md', `[exe](${obsExeUrl('0.3.0')})\n`);
    assert.equal(runMain(['--repo-root', dir]).code, 2);
  });

  // pre-release version in download-doc fails with exit 1 even without --tag
  withTempDir((dir) => {
    writeSyntheticRepo(dir, { quickstart: '0.5.0-rc.1' });
    const res = runMain(['--repo-root', dir]);
    assert.equal(res.code, 1, res.out);
    assert.match(res.out, /pre-release/);
  });
});
