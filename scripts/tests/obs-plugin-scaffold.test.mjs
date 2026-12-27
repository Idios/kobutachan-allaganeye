import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

function readUtf8(relPath) {
  return UTF8_FATAL.decode(fs.readFileSync(path.join(REPO_ROOT, ...relPath.split('/'))));
}

test('obs-plugin/data/manifest.json has valid production metadata', () => {
  const manifest = JSON.parse(readUtf8('obs-plugin/data/manifest.json'));
  assert.equal(manifest.id, 'allaganeye-obs');
  assert.equal(manifest.name, 'allaganeye-obs');
  assert.equal(manifest.display_name, 'Allagan Eye');
  assert.equal(manifest.os_arch, 'windows-x64');
  assert.match(manifest.version, /^\d+\.\d+\.\d+$/);
  assert.ok(!manifest.version.includes('-poc'));
  assert.equal(typeof manifest.description, 'string');
  assert.ok(manifest.description.trim().length > 0);
  assert.ok(!/\bpoc\b/i.test(manifest.description));
  for (const key of ['repository', 'website', 'support']) {
    assert.equal(typeof manifest.urls?.[key], 'string', key);
    assert.match(manifest.urls[key], /^https:\/\//, key);
  }
});

test('obs-plugin/third_party/obs-websocket-api.h is vendored with API v3 and GPLv2+ header', () => {
  const header = readUtf8('obs-plugin/third_party/obs-websocket-api.h');
  assert.match(header, /#define\s+OBS_WEBSOCKET_API_VERSION\s+3\b/);
  assert.match(header, /GNU General Public License/);
  assert.match(header, /version 2 of the License/);
});

test('obs-plugin/scripts/Setup-Obs33Deps.ps1 pins immutable deps and avoids shell path interpolation', () => {
  const script = readUtf8('obs-plugin/scripts/Setup-Obs33Deps.ps1');
  assert.match(script, /must be immutable \(versioned tag \/ SHA pinned\)/);

  const urls = script.match(/https:\/\/[^\s'"]+/g) || [];
  assert.equal(urls.length, 3);
  for (const url of urls) {
    assert.doesNotMatch(url, /\/(?:master|main|latest|HEAD)\//, url);
  }

  for (const sha of [
    '18A68C325ADBDA6F6082D5281021A8D1E35A6432842800618E8690B71925C107',
    '784879E4CE0C5CC69A34BB6AE0ED7F0A7C5FAD59950BA04C3B43614F1DF41A0C',
    '78CD7A138464BB6EDCDD3B85FCD63A5A7C69E369629963F3BC395BAB74FB3F47',
  ]) {
    assert.ok(script.includes(sha), sha);
  }

  assert.match(script, /\$partFile\s*=\s*"\$OutFile\.part"/);
  assert.match(script, /Move-Item\s+-Force\s+-LiteralPath\s+\$partFile\s+-Destination\s+\$OutFile/);
  assert.match(script, /obs-studio-33\.0\.3-sources/);
  assert.match(script, /frontend\\api\\obs-frontend-api\.h/);
  assert.ok(!script.includes('allaganeye-obs-poc-deps'));
  assert.ok(!script.includes('OBS 33.0.3 PoC'));

  const cmdLines = script.split(/\r?\n/).filter((line) => /\bcmd\.exe\b/i.test(line));
  assert.equal(cmdLines.length, 1);
  assert.ok(!cmdLines[0].includes('$DllPath'));
  assert.ok(!cmdLines[0].includes('$defPath'));
  assert.ok(!cmdLines[0].includes('$DepsRoot'));
});
