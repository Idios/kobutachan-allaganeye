import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import * as guard from '../check-doc-code-refs.mjs';

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SCRIPT_PATH = path.join(REPO_ROOT, 'scripts', 'check-doc-code-refs.mjs');

function runScript(args = [], cwd = REPO_ROOT) {
  return spawnSync(process.execPath, [SCRIPT_PATH, ...args], {
    cwd,
    encoding: 'utf8',
  });
}

function makeTempDir(prefix) {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function cleanupDir(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
}

const EVASIONS = [
  ['fn-name-survives-in-format-string', '\nfn unrelated(e: String) -> String {\n    format!("start_export spawn: {}", e)\n}\n'],
  ['declaration-form-inside-string-literal', '\nfn scan(src: &str) -> usize {\n    let start = src.find("async fn start_detect(").unwrap();\n    let rest = &src[start + "async fn start_detect(".len()..];\n    rest.len()\n}\n'],
  ['call-mentioned-in-line-comment', '\nasync fn not_a_spawn_site() {\n    // Must be before resolve_allaganeye_command(&app) / any spawn.\n    let x = 1;\n}\n'],
  ['call-mentioned-in-block-comment', '\nasync fn not_a_spawn_site() {\n    /* let cmd_spec = resolve_allaganeye_command(&app); */\n    let x = 1;\n}\n'],
  ['call-mentioned-in-doc-comment', '\n/// resolve_allaganeye_command(&app) を呼ぶのは spawn site だけ。\nasync fn documented_but_not_a_spawn_site() {\n    let x = 1;\n}\n'],
  ['call-inside-raw-string', '\nfn pattern() -> &\'static str {\n    r#"resolve_allaganeye_command(&app)"#\n}\n'],
  ['test-module-name-contains-command-name', '\n#[cfg(test)]\nmod start_export_wire_tests {\n    fn helper() {\n        let cmd_spec = resolve_allaganeye_command(&app);\n    }\n}\n'],
  ['cfg-test-module-body-excluded', '\n#[cfg(test)]\nmod tests {\n    async fn fake_site() {\n        let cmd_spec = resolve_allaganeye_command(&app);\n    }\n}\n'],
];

for (const [label, source] of EVASIONS) {
  test(`spawn extraction evasion ignored: ${label}`, () => {
    assert.deepEqual(guard.rustCliSpawnSites(source), []);
  });
}

const FALSE_RED = [
  ['plain-call', '\nasync fn start_detect() {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n', 'start_detect'],
  ['call-split-across-lines', '\nasync fn start_export() {\n    let cmd_spec = resolve_allaganeye_command\n        (&app);\n}\n', 'start_export'],
  ['item-level-cfg-test-is-not-a-region', '\n#[cfg(test)]\nfn only_used_in_tests() -> u8 {\n    7\n}\n\nasync fn start_minimap() {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n', 'start_minimap'],
  ['cfg-test-inside-doc-comment-is-not-a-region', '\n/// #[cfg(test)] で test ビルドのみに限定し dead_code 警告を抑止。\n#[cfg(test)]\nfn helper() -> u8 {\n    7\n}\n\nasync fn detect_minimap_regions() {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n', 'detect_minimap_regions'],
  ['async-and-pub-modifiers', '\npub async fn enumerate_h264_encoders() {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n', 'enumerate_h264_encoders'],
];

for (const [label, source, expectedFn] of FALSE_RED) {
  test(`spawn extraction finds real site: ${label}`, () => {
    assert.deepEqual(guard.rustCliSpawnSites(source), [expectedFn]);
  });
}

const LEXER_ATTACKS = [
  ['char-literal-containing-double-quote', `\nfn quote_char() -> char { '"' }\n\nasync fn start_detect(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n`, ['start_detect']],
  ['byte-char-literal-containing-double-quote', `\nfn q() -> u8 { b'"' }\n\nasync fn start_export(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n`, ['start_export']],
  ['byte-string-literal-evasion', `\nfn pattern() -> &'static [u8] { b"resolve_allaganeye_command(" }\n`, []],
  ['raw-string-with-multiple-hashes', 'r##"resolve_allaganeye_command("###', []],
  ['escaped-backslash-at-end-of-string', `\nfn p() -> &'static str { "back\\\\" }\n\nasync fn start_minimap(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n`, ['start_minimap']],
  ['lifetime-and-generics', `\nasync fn detect_minimap_regions<'a>(app: &'a A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n`, ['detect_minimap_regions']],
  ['identifier-ending-in-fn-before-call', '\nasync fn start_detect(app: A) {\n    let my_fn\n        = resolve_allaganeye_command(&app);\n}\n', ['start_detect']],
  ['brace-inside-char-literal-in-cfg-test-mod', `\n#[cfg(test)]\nmod tests {\n    fn brace_char() -> char { '}' }\n    fn fake() { let c = resolve_allaganeye_command(&app); }\n}\n\nasync fn start_export(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n`, ['start_export']],
  ['nested-block-comment', '\n/* outer /* inner */ still comment resolve_allaganeye_command(&app) */\nasync fn start_detect(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n', ['start_detect']],
  ['spawn-inside-impl-block-method', '\nasync fn start_detect(app: A) {\n    let cmd_spec = resolve_allaganeye_command(&app);\n}\n\nimpl Foo {\n    async fn method_spawn(&self, app: A) {\n        let cmd_spec = resolve_allaganeye_command(&app);\n    }\n}\n', ['start_detect', 'method_spawn']],
];

for (const [label, source, expected] of LEXER_ATTACKS) {
  test(`rust lexer survives attack: ${label}`, () => {
    assert.deepEqual(guard.rustCliSpawnSites(source), expected);
  });
}

test('unclosed fence is structural and blockquote fence is recognized', () => {
  assert.throws(() => guard.iterProseLines('line1\n```text\nunclosed\n[x](../ghost.ts)\n'), guard.GuardStructureError);
  assert.deepEqual(
    guard.iterProseLines('> ```\n> [x](../ghost.ts)\n> ```\nafter\n').map(([, ln]) => ln),
    ['after'],
  );
  assert.deepEqual(
    guard.iterProseLines('before\n```text\n[X](../nope/missing.ts) の `ghost`\n```\nafter\n').map(([, ln]) => ln),
    ['before', 'after'],
  );
});

test('two spawns counted twice and resolver declaration ignored', () => {
  assert.deepEqual(
    guard.rustCliSpawnSites('\nasync fn start_export() {\n    let a = resolve_allaganeye_command(&app);\n    let b = resolve_allaganeye_command(&app);\n}\n'),
    ['start_export', 'start_export'],
  );
  assert.deepEqual(
    guard.rustCliSpawnSites('\nfn resolve_allaganeye_command(app: &tauri::AppHandle) -> AllaganeyeCommand {\n    resolve_path_fallback(None)\n}\n'),
    [],
  );
});

test('AllaganeyeCommand signature leak detection and allowlist', () => {
  assert.deepEqual(
    guard.allaganCommandSignatureLeaks('\nfn build_cli_command(spec: &AllaganeyeCommand) -> Command {\n    Command::new(&spec.program)\n}\n', new Set()),
    ['build_cli_command'],
  );
  assert.deepEqual(
    guard.allaganCommandSignatureLeaks('\nimpl CliSpawner {\n    fn build_cli_command(spec: &AllaganeyeCommand) -> Command {\n        Command::new(&spec.program)\n    }\n}\n', new Set()),
    ['build_cli_command'],
  );
  assert.deepEqual(
    guard.allaganCommandSignatureLeaks('\nfn resolve_from_env(v: Option<String>) -> Option<AllaganeyeCommand> { None }\nfn resolve_path_fallback(cwd: Option<PathBuf>) -> AllaganeyeCommand { todo!() }\n', new Set(['resolve_from_env', 'resolve_path_fallback'])),
    [],
  );
});

test('symbolPresent enforces boundaries, leading dot, and dollar template prefix', () => {
  assert.equal(guard.symbolPresent('const a = styles.errorMessage;', 'styles.error'), false);
  assert.equal(guard.symbolPresent('const a = styles.error;', 'styles.error'), true);
  assert.equal(guard.symbolPresent('data-testid={`fallback-notice-${m.index}`}', 'fallback-notice-'), true);
  assert.equal(guard.symbolPresent('data-testid={`old-fallback-notice-${m.index}`}', 'fallback-notice-'), false);
  assert.equal(guard.symbolPresent('data-testid={`fallback-notice-v2-${m.index}`}', 'fallback-notice-'), false);
  assert.equal(guard.symbolPresent('const a = handleApply();', 'handleApply'), true);
  assert.equal(guard.symbolPresent('const a = legacyhandleApply();', 'handleApply'), false);
  assert.equal(guard.symbolPresent('className={styles.recentName}', '.recentName'), true);
  assert.equal(guard.symbolPresent('foo', ''), false);
});

test('stripComments removes comments while keeping strings and line count', () => {
  assert.equal(guard.symbolPresent(guard.stripComments('// 旧実装は handleOldName を呼んでいた\n', '.tsx'), 'handleOldName'), false);
  assert.equal(guard.symbolPresent(guard.stripComments('/* handleOldName */\n', '.tsx'), 'handleOldName'), false);
  assert.equal(guard.symbolPresent(guard.stripComments('const t = "phase-row-detecting";\n', '.tsx'), 'phase-row-detecting'), true);
  const src = 'a\n// c1\n/* c2\n   c3 */\nb\n';
  assert.equal(guard.stripComments(src, '.ts').split('\n').length, src.split('\n').length);
  assert.equal(guard.symbolPresent(guard.stripComments('# version-check job はここ\n', '.yml'), 'version-check'), false);
  assert.equal(guard.symbolPresent(guard.stripComments('  version-check:\n', '.yml'), 'version-check'), true);
});

test('symbolRefs unescapes markdown table pipe and declaredSpawnSites validates anchors', () => {
  assert.deepEqual(
    guard.symbolRefs('| x | ([P.tsx](../gui/P.tsx) の `data-pane="in\\|out"`) |'),
    [['../gui/P.tsx', 'data-pane="in|out"']],
  );
  assert.deepEqual(
    guard.declaredSpawnSites('以下 2 つに限られること: `start_detect` / `start_export`。'),
    [['start_detect', 'start_export'], 2],
  );
  assert.throws(() => guard.declaredSpawnSites('網羅についての説明がない doc\n'), guard.GuardStructureError);
  assert.throws(() => guard.declaredSpawnSites('以下 3 つに限られること: 特になし。\n'), guard.GuardStructureError);
});

const SYNTHETIC_LIB_RS = `
fn resolve_allaganeye_command(app: &tauri::AppHandle) -> AllaganeyeCommand {
    resolve_path_fallback(None)
}
fn resolve_path_fallback(cwd: Option<PathBuf>) -> AllaganeyeCommand { todo!() }
fn detect_command_args(req: &Req) -> Vec<String> { vec![] }
async fn start_detect(app: tauri::AppHandle) {
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
}
async fn start_export(app: tauri::AppHandle) {
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
}
`;

const SYNTHETIC_ARCH_MD = `# Synthetic

### 2.3 GUI -> CLI subprocess 経路

網羅性の根拠は \`gui/src-tauri/src/lib.rs\` で CLI (\`cmd_spec.program\`) を spawn する
箇所が以下 2 つに限られること: \`start_detect\` / \`start_export\`。ffprobe は対象外。

| 画面 | argv | 実装 |
| --- | --- | --- |
| DetectingScreen | \`allaganeye detect\` (\`detect_command_args\`) | x |

参照: [lib.rs](../gui/src-tauri/src/lib.rs) の \`start_detect\`
`;

function makeRepo(root) {
  fs.mkdirSync(path.join(root, 'docs'), { recursive: true });
  fs.mkdirSync(path.join(root, 'gui', 'src-tauri', 'src'), { recursive: true });
  fs.writeFileSync(path.join(root, 'gui', 'src-tauri', 'src', 'lib.rs'), SYNTHETIC_LIB_RS, 'utf8');
  fs.writeFileSync(path.join(root, 'docs', 'system-architecture.md'), SYNTHETIC_ARCH_MD, 'utf8');
}

test('synthetic repo baseline and injected violations', () => {
  const cases = [
    ['baseline', () => {}, 0, null],
    ['missing-link', (r) => fs.appendFileSync(path.join(r, 'docs', 'system-architecture.md'), '\n[ghost](../gui/src-tauri/src/ghost.rs)\n'), 1, 'ghost.rs'],
    ['missing-symbol', (r) => fs.appendFileSync(path.join(r, 'docs', 'system-architecture.md'), '\n参照: [lib.rs](../gui/src-tauri/src/lib.rs) の `no_such_symbol`\n'), 1, 'no_such_symbol'],
    ['sixth-spawn', (r) => fs.appendFileSync(path.join(r, 'gui', 'src-tauri', 'src', 'lib.rs'), '\nasync fn start_undocumented(app: tauri::AppHandle) {\n    let c = resolve_allaganeye_command(&app);\n}\n'), 1, 'start_undocumented'],
    ['spawn-outside-lib', (r) => {
      const dir = path.join(r, 'gui', 'src-tauri', 'src', 'process_util');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'mod.rs'), 'async fn spawn_from_another_module(app: tauri::AppHandle) { let c = resolve_allaganeye_command(&app); }\n');
    }, 1, 'spawn_from_another_module'],
    ['valid-submodule-move', (r) => {
      fs.writeFileSync(path.join(r, 'gui', 'src-tauri', 'src', 'lib.rs'), 'fn resolve_allaganeye_command(app: &tauri::AppHandle) -> AllaganeyeCommand { todo!() }\nasync fn start_detect(app: tauri::AppHandle) { let c = resolve_allaganeye_command(&app); }\n');
      const dir = path.join(r, 'gui', 'src-tauri', 'src', 'cli_runner');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'export.rs'), 'fn detect_command_args() -> Vec<String> { vec![] }\nasync fn start_export(app: tauri::AppHandle) { let c = resolve_allaganeye_command(&app); }\n');
    }, 0, null],
    ['dup-spawn-across-files', (r) => {
      const dir = path.join(r, 'gui', 'src-tauri', 'src', 'cli_runner');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'dup.rs'), 'async fn start_detect(app: tauri::AppHandle) { let c = resolve_allaganeye_command(&app); }\n');
    }, 1, '2 箇所'],
    ['spawn-in-tests-dir', (r) => {
      const dir = path.join(r, 'gui', 'src-tauri', 'tests');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'rogue.rs'), 'async fn rogue_test_spawn(app: tauri::AppHandle) { let c = resolve_allaganeye_command(&app); }\n');
    }, 1, 'tests 配下に CLI spawn がある'],
    ['leak-in-lib', (r) => fs.appendFileSync(path.join(r, 'gui', 'src-tauri', 'src', 'lib.rs'), '\nfn build_cli_command(spec: &AllaganeyeCommand) -> Command { Command::new(&spec.program) }\n'), 1, 'build_cli_command'],
    ['leak-in-submodule', (r) => {
      const dir = path.join(r, 'gui', 'src-tauri', 'src', 'process_util');
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'mod.rs'), 'impl CliSpawner {\n    fn build_cli_command(spec: &AllaganeyeCommand) -> Command {\n        Command::new(&spec.program)\n    }\n}\n');
    }, 1, 'build_cli_command'],
    ['unclosed-fence', (r) => fs.appendFileSync(path.join(r, 'docs', 'system-architecture.md'), '\n```text\nunclosed\n[gone](../gui/src-tauri/src/ghost.rs)\n'), 2, null],
    ['count-prose-mismatch', (r) => {
      const p = path.join(r, 'docs', 'system-architecture.md');
      fs.writeFileSync(p, fs.readFileSync(p, 'utf8').replace('`start_detect` / `start_export`', '`start_detect` / `start_export` / `start_third`'));
    }, 1, null],
    ['removed-anchor', (r) => {
      const p = path.join(r, 'docs', 'system-architecture.md');
      fs.writeFileSync(p, fs.readFileSync(p, 'utf8').replace('以下 2 つに限られること:', 'だいたい以下です:'));
    }, 2, null],
    ['renamed-section-23', (r) => {
      const p = path.join(r, 'docs', 'system-architecture.md');
      fs.writeFileSync(p, fs.readFileSync(p, 'utf8').replace('### 2.3 ', '### 2.4 '));
    }, 2, null],
  ];

  for (const [label, mutate, expectedStatus, needle] of cases) {
    const tmp = makeTempDir('allaganeye-doc-refs-');
    try {
      makeRepo(tmp);
      mutate(tmp);
      const res = runScript(['--repo-root', tmp]);
      assert.equal(res.status, expectedStatus, `${label}: stdout=${res.stdout} stderr=${res.stderr}`);
      if (needle) assert.match(res.stderr, new RegExp(needle), label);
    } finally {
      cleanupDir(tmp);
    }
  }

  const empty = makeTempDir('allaganeye-doc-refs-empty-');
  try {
    fs.mkdirSync(path.join(empty, 'docs'));
    assert.equal(runScript(['--repo-root', empty]).status, 2);
    assert.equal(runScript(['--unknown']).status, 2);
  } finally {
    cleanupDir(empty);
  }
});

test('toExtendedPath handles POSIX no-op and Windows drive/UNC/device/idempotent forms', () => {
  assert.equal(guard.toExtendedPath('docs/a.md', 'linux'), 'docs/a.md');
  assert.ok(guard.toExtendedPath('C:/x/y.md', 'win32').startsWith('\\\\?\\C:\\'));
  const unc = guard.toExtendedPath('//server/share/x.md', 'win32');
  assert.ok(unc.startsWith('\\\\?\\UNC\\server\\share'));
  assert.ok(!unc.startsWith('\\\\?\\\\\\'));
  assert.equal(guard.toExtendedPath('\\\\?\\C:\\x\\y.md', 'win32'), '\\\\?\\C:\\x\\y.md');
  assert.equal(guard.toExtendedPath('\\\\.\\NUL', 'win32'), '\\\\.\\NUL');
});

test('fsOps exists/isFile/read work past 260 chars and stay false for missing files', () => {
  const tmp = makeTempDir('allaganeye-doc-refs-deep-');
  try {
    let deep = tmp;
    for (let i = 0; i < 6; i += 1) deep = path.join(deep, 'd'.repeat(48));
    fs.mkdirSync(deep, { recursive: true });
    const present = path.join(deep, 'b.md');
    const missing = path.join(deep, 'NOPE.md');
    fs.writeFileSync(present, 'deep content\n', 'utf8');
    assert.ok(present.length > 260);
    assert.equal(guard.fsOps.exists(present), true);
    assert.equal(guard.fsOps.isFile(present), true);
    assert.equal(guard.fsOps.read(present), 'deep content\n');
    assert.equal(guard.fsOps.exists(missing), false);
    assert.equal(guard.fsOps.isFile(missing), false);
  } finally {
    cleanupDir(tmp);
  }
});

test('C1, C2, and C3 route existence checks through fsOps helpers', () => {
  const tmp = makeTempDir('allaganeye-doc-refs-spy-');
  const origExists = guard.fsOps.exists;
  const origIsFile = guard.fsOps.isFile;
  try {
    makeRepo(tmp);
    const seenExists = [];
    const seenIsFile = [];
    guard.fsOps.exists = (p) => { seenExists.push(String(p)); return origExists(p); };
    guard.fsOps.isFile = (p) => { seenIsFile.push(String(p)); return origIsFile(p); };

    assert.deepEqual(guard.checkLinkTargets(tmp), []);
    assert.ok(seenExists.some((p) => p.includes('lib.rs')));

    seenIsFile.length = 0;
    assert.deepEqual(guard.checkSymbolRefs(tmp), []);
    assert.ok(seenIsFile.some((p) => p.includes('lib.rs')));

    seenIsFile.length = 0;
    assert.deepEqual(guard.checkSpawnCoverage(tmp), []);
    assert.ok(seenIsFile.some((p) => p.includes('system-architecture.md')));
    assert.ok(seenIsFile.filter((p) => p.includes('lib.rs')).length >= 2);
  } finally {
    guard.fsOps.exists = origExists;
    guard.fsOps.isFile = origIsFile;
    cleanupDir(tmp);
  }
});

test('real repo passes and header documents exit codes and blind spots', () => {
  const res = runScript();
  assert.equal(res.status, 0, `stdout=${res.stdout}\nstderr=${res.stderr}`);
  assert.match(res.stdout, /OK: doc -> code/);
  const src = fs.readFileSync(SCRIPT_PATH, 'utf8');
  assert.match(src, /exit code/);
  for (const code of ['0', '1', '2']) assert.ok(src.includes(`* ${code} --`));
  assert.ok(src.includes('見ていない集合'));
});
