import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import * as drift from '../check-tauri-commands-drift.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-tauri-commands-drift.mjs');

function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ae-tcd-'));
  try { return fn(dir); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

function writeFile(root, rel, content) {
  const full = path.join(root, rel);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, content, 'utf8');
}

function writeRepo(root, { rsFiles, doc, ts }) {
  for (const [rel, body] of Object.entries(rsFiles)) writeFile(root, `gui/src-tauri/src/${rel}`, body);
  if (doc !== null) writeFile(root, 'docs/tauri-commands.md', doc);
  if (ts !== null) writeFile(root, 'gui/src/types/tauri-bindings.generated.ts', ts);
}

const docTable = (names) => `# Commands\n\n| # | Command | Description |\n| --- | --- | --- |\n${names.map((n, i) => `| ${i + 1} | \`${n}\` | desc |`).join('\n')}\n`;
const tsBindings = (names) => `export const commands = {\n${names.map((n) => `  async ${n}(): Promise<Result<string, string>> { return await __TAURI_INVOKE<Result<string, string>>("${n}"); },`).join('\n')}\n};\n`;

function runCli(root) {
  return spawnSync(process.execPath, [SCRIPT_PATH, '--repo-root', root], { encoding: 'utf8' });
}

test('real repo passes 3-way check across 30 commands', () => {
  const res = runCli(REPO_ROOT);
  assert.equal(res.status, 0, res.stderr);
  assert.match(res.stdout, /OK: 30 tauri commands matched/);
});

test('submodules, comments, raw strings, char literals, and #[cfg(test)] mod work cleanly', () => {
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: {
        'lib.rs': '#[tauri::command]\npub async fn alpha() {}\n// #[tauri::command] fn fake_line() {}\n/* #[tauri::command] /* nested */ fn fake_block() {} */\nconst S: &str = r#"#[tauri::command] fn fake_raw() {}"#;\nconst C: char = \'"\';\n#[cfg(test)]\nmod tests {\n  #[tauri::command]\n  fn fake_test() {}\n}\n',
        'sub/mod.rs': '#[tauri::command(rename_all = "snake_case")]\n#[allow(dead_code)]\nfn beta() {}\n',
      },
      doc: docTable(['alpha', 'beta']),
      ts: tsBindings(['alpha', 'beta']),
    });
    const res = runCli(dir);
    assert.equal(res.status, 0, res.stderr);
  });
});

test('drift and duplicate detection return exit 1', () => {
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'lib.rs': '#[tauri::command]\nfn alpha() {}\n#[tauri::command]\nfn beta() {}\n' },
      doc: docTable(['alpha']),
      ts: tsBindings(['alpha', 'beta']),
    });
    assert.equal(runCli(dir).status, 1);
  });
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'lib.rs': '#[tauri::command]\nfn alpha() {}\n' },
      doc: docTable(['alpha', 'extra']),
      ts: tsBindings(['alpha']),
    });
    assert.equal(runCli(dir).status, 1);
  });
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'a.rs': '#[tauri::command]\nfn alpha() {}\n', 'b.rs': '#[tauri::command]\nfn alpha() {}\n' },
      doc: docTable(['alpha']),
      ts: tsBindings(['alpha']),
    });
    assert.equal(runCli(dir).status, 1);
  });
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'lib.rs': '#[tauri::command]\nfn alpha() {}\n' },
      doc: docTable(['alpha', 'alpha']),
      ts: tsBindings(['alpha']),
    });
    assert.equal(runCli(dir).status, 1);
  });
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'lib.rs': '#[tauri::command]\nfn alpha() {}\n' },
      doc: docTable(['alpha']),
      ts: tsBindings(['alpha', 'alpha']),
    });
    assert.equal(runCli(dir).status, 1);
  });
  withTempDir((dir) => {
    writeRepo(dir, {
      rsFiles: { 'lib.rs': '#[tauri::command]\nfn alpha() {}\n#[tauri::command]\nfn beta() {}\n' },
      doc: docTable(['alpha', 'beta']),
      ts: tsBindings(['alpha', 'gamma']),
    });
    assert.equal(runCli(dir).status, 1);
  });
});

test('structural errors return exit 2', () => {
  const cases = [
    { rsFiles: { 'lib.rs': '#[tauri::command]\nfn a() {}\n' }, doc: docTable(['a']), ts: null },
    { rsFiles: { 'lib.rs': '#[tauri::command]\nfn a() {}\n' }, doc: docTable(['a']), ts: 'export const commands = {};\n' },
    { rsFiles: { 'lib.rs': '#[tauri::command]\nfn a() {}\n' }, doc: null, ts: tsBindings(['a']) },
    { rsFiles: {}, doc: docTable(['a']), ts: tsBindings(['a']) },
    { rsFiles: { 'lib.rs': 'pub fn plain() {}\n' }, doc: docTable(['a']), ts: tsBindings(['a']) },
    { rsFiles: { 'lib.rs': '#[tauri::command]\nstruct NotAFn;\n' }, doc: docTable(['a']), ts: tsBindings(['a']) },
    { rsFiles: { 'lib.rs': '#[tauri::command]\nfn a() {}\n' }, doc: '```md\n| 1 | `a` | x |\n', ts: tsBindings(['a']) },
  ];
  for (const c of cases) {
    withTempDir((dir) => {
      writeRepo(dir, c);
      assert.equal(runCli(dir).status, 2);
    });
  }
});

test('extractTsBindingCommands handles nested generics and inline arrow return types', () => {
  const ts = `
export const commands = {
  // __TAURI_INVOKE("ignored_comment")
  async complex(): Promise<void> {
    return await __TAURI_INVOKE<Map<string, (x: number) => { a: ">" }>>("complex_cmd");
  },
};
`;
  assert.deepEqual(drift.extractTsBindingCommands(ts), ['complex_cmd']);
});
