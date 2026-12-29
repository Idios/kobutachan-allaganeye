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

test('obs-plugin/CMakeLists.txt derives version from manifest.json and targets C++20 production core', () => {
  const cmake = readUtf8('obs-plugin/CMakeLists.txt');
  assert.match(cmake, /string\(JSON\s+AE_OBS_VERSION\s+GET\s+"\$\{AE_MANIFEST_JSON\}"\s+version\)/);
  assert.match(cmake, /project\(allaganeye-obs\s+VERSION\s+"\$\{AE_OBS_NUMERIC_VERSION\}"\s+LANGUAGES\s+CXX\)/);
  assert.match(cmake, /set\(CMAKE_CXX_STANDARD\s+20\)/);
  assert.match(cmake, /\.\.\/crates\/allaganeye-obs-core\/include/);
  assert.match(cmake, /Qt6::Widgets/);
  assert.match(cmake, /obs\.lib/);
  assert.match(cmake, /obs-frontend-api\.lib/);
  assert.match(cmake, /\$\{RUST_CORE_LIB\}/);
  assert.match(cmake, /\/utf-8\s+\/W4/);
  assert.match(cmake, /\bsynchronization\b/);
  assert.doesNotMatch(cmake, /\bpoc\b/i);
});

test('obs-plugin/src matches all ae_obs_* C-ABI declarations and drops PoC/Option 2 artifacts', () => {
  const header = readUtf8('crates/allaganeye-obs-core/include/allaganeye_obs.h');
  const declared = new Set([...header.matchAll(/\b(ae_obs_[a-z0-9_]+)\s*\(/g)].map((m) => m[1]));
  assert.equal(declared.size, 15);

  const mainCpp = readUtf8('obs-plugin/src/plugin-main.cpp');
  const dockHpp = readUtf8('obs-plugin/src/dock-widget.hpp');
  const dockCpp = readUtf8('obs-plugin/src/dock-widget.cpp');
  const combined = [mainCpp, dockHpp, dockCpp].join('\n');

  const used = new Set([...combined.matchAll(/\b(ae_obs_[a-z0-9_]+)\s*\(/g)].map((m) => m[1]));
  for (const sym of used) {
    assert.ok(declared.has(sym), `undeclared symbol used in obs-plugin/src: ${sym}`);
  }
  for (const sym of declared) {
    assert.ok(used.has(sym), `declared C-ABI symbol unused in obs-plugin/src: ${sym}`);
  }

  for (const banned of [
    'ae_poc',
    'AePocHandle',
    'allaganeye_obs_poc',
    'get_poc_metrics',
    'option2',
    'g_last_callback_us',
    'PR 4-1 PoC',
  ]) {
    assert.ok(!combined.includes(banned), `forbidden PoC residue found: ${banned}`);
  }

  for (const token of [
    'std::clamp<long long>',
    'VIDEO_FORMAT_Y800',
    'VIDEO_RANGE_FULL',
    'VIDEO_FORMAT_RGBA',
    'ae_obs_push_scorebar_rgba',
    'ae_obs_record_callback_us',
    'QPointer<AllaganEyeDock>',
  ]) {
    assert.ok(mainCpp.includes(token), `missing in plugin-main.cpp: ${token}`);
  }

  for (const vendorReq of ['get_state', 'set_config', 'process_file', 'cancel_all', 'get_metrics']) {
    assert.match(mainCpp, new RegExp(`obs_websocket_vendor_register_request\\(g_vendor, "${vendorReq}"`));
    assert.match(mainCpp, new RegExp(`obs_websocket_vendor_unregister_request\\(g_vendor, "${vendorReq}"`));
  }

  for (const token of [
    'integrity_error',
    'sizeMismatch',
    'logPath',
    'manifestError',
    'mode_fallback_notice',
    'add_chapters',
    'setRange(1, 50)',
  ]) {
    assert.ok(dockCpp.includes(token), `missing in dock-widget.cpp: ${token}`);
  }
  assert.match(dockCpp, /takeCoreString\(ae_obs_set_config_json\(/);
  assert.match(dockCpp, /takeCoreString\(ae_obs_process_file_json\(/);
});
