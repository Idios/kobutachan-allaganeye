#!/usr/bin/env node
// 出荷している CLI サブコマンドが入口 doc (README.md / docs/quickstart.md / 同梱 README.txt) に
// 告知されているかを検査する (#944)。Node.js stdlib port of `scripts/check_feature_announcement.py`.
// SSoT は Rust CLI の `--list-commands` 実行時レジストリのみ (Python 非依存)。
// exit code: 0 = 全告知あり / 1 = 告知漏れ / 2 = 構造エラー (CLI バイナリ不在・空・面欠損・PowerShell 不在)

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;
export const DOC_SURFACES = Object.freeze(['README.md', 'docs/quickstart.md']);
export const README_RENDER_ARGS = Object.freeze({
  Version: '0.0.0', FFmpegVersion: '0.0', FFmpegBuildTag: 'placeholder', FFmpegSourceRef: 'placeholder',
});

const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });
const asciiCmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const isFile = (p) => { try { return fs.statSync(p).isFile(); } catch { return false; } };

export class GuardStructureError extends Error {
  constructor(message) { super(message); this.name = 'GuardStructureError'; }
}
export class Surface {
  constructor(label, text) { this.label = label; this.text = text; }
}
export class Violation {
  constructor(command, surface) { this.command = command; this.surface = surface; }
  render() { return `  - \`${this.command}\` の呼び出し形が ${this.surface} に無い (\`allaganeye ${this.command} ...\` の形で 1 箇所以上書くこと)`; }
}

export function resolveRustCliBinary({ repoRoot, rustBin = null, env = process.env, platform = process.platform }) {
  const candidates = [];
  if (rustBin !== null) candidates.push(path.resolve(String(rustBin)));
  else if (String(env.ALLAGANEYE_RUST_CLI_PATH ?? '').trim()) candidates.push(path.resolve(String(env.ALLAGANEYE_RUST_CLI_PATH).trim()));
  else {
    const exe = platform === 'win32' ? 'allaganeye.exe' : 'allaganeye';
    candidates.push(path.join(repoRoot, 'target', 'release', exe), path.join(repoRoot, 'target', 'debug', exe));
  }
  for (const candidate of candidates) if (isFile(candidate)) return candidate;
  throw new GuardStructureError(`Rust CLI バイナリが見つからない (探索先: ${candidates.join(', ')})。\`cargo build -p allaganeye-cli\` を実行するか \`--rust-bin\` / \`ALLAGANEYE_RUST_CLI_PATH\` を指定すること。`);
}

export function collectShippedCommandsRust({ repoRoot, rustBin = null, env = process.env, platform = process.platform, runner = null }) {
  const binary = resolveRustCliBinary({ repoRoot, rustBin, env, platform });
  let res;
  try {
    res = runner ? runner(binary, ['--list-commands']) : spawnSync(binary, ['--list-commands'], { encoding: 'utf8', timeout: 30_000 });
  } catch (err) {
    throw new GuardStructureError(`Rust CLI \`--list-commands\` の実行に失敗した (${binary}): ${err.message}`);
  }
  if (res.error) throw new GuardStructureError(`Rust CLI \`--list-commands\` の実行に失敗した (${binary}): ${res.error.message}`);
  if (res.status !== 0) throw new GuardStructureError(`Rust CLI \`--list-commands\` が非ゼロ終了した (rc=${res.status}): ${String(res.stderr ?? '').trim()}`);
  let parsed;
  try { parsed = JSON.parse(String(res.stdout ?? '')); }
  catch { throw new GuardStructureError(`Rust CLI \`--list-commands\` の出力が JSON ではない: ${JSON.stringify(res.stdout ?? '')}`); }
  if (!Array.isArray(parsed) || parsed.length === 0 || !parsed.every((item) => typeof item === 'string' && item.trim().length > 0)) {
    throw new GuardStructureError('Rust CLI `--list-commands` から有効なサブコマンド配列を取得できなかった。');
  }
  return new Set(parsed);
}

export const stripInvisible = (text) => text.replace(/<!--[\s\S]*?-->/g, ' ').replace(/<!--[\s\S]*$/, ' ');

export function isAnnounced(command, text) {
  const escaped = command.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return new RegExp(`(?<![A-Za-z0-9_-])allaganeye(?:\\.bat)?[ \\t]+${escaped}(?![A-Za-z0-9_-])`).test(stripInvisible(text));
}

export function checkAnnouncements(commands, surfaces) {
  const commandList = [...commands].sort(asciiCmp);
  if (commandList.length === 0) throw new GuardStructureError('検査対象のサブコマンドが 0 件。「0 件と 0 件が一致した」で緑を返さないため構造エラーとして扱う。');
  if (surfaces.length === 0) throw new GuardStructureError('告知面が 0 件。検査対象ファイルを解決できていない。');
  const violations = [];
  for (const command of commandList) {
    for (const surface of surfaces) if (!isAnnounced(command, surface.text)) violations.push(new Violation(command, surface.label));
  }
  return violations;
}

export function findPowershell({ env = process.env, platform = process.platform } = {}) {
  const pathEnv = String(env.PATH ?? env.Path ?? '');
  if (!pathEnv) return null;
  const dirs = pathEnv.split(platform === 'win32' ? ';' : ':').filter(Boolean);
  const exts = platform === 'win32' ? String(env.PATHEXT ?? '.COM;.EXE;.BAT;.CMD').split(';').filter(Boolean) : [''];
  for (const name of ['pwsh', 'powershell']) {
    for (const dir of dirs) {
      for (const ext of exts) {
        const candidate = path.join(dir, `${name}${ext}`);
        if (!isFile(candidate)) continue;
        if (platform !== 'win32') { try { fs.accessSync(candidate, fs.constants.X_OK); } catch { continue; } }
        return candidate;
      }
    }
  }
  return null;
}

export function renderPortableReadme(repoRoot, { includeGui = true, env = process.env, platform = process.platform, findPs = null, runner = null } = {}) {
  const powershell = (findPs || findPowershell)({ env, platform });
  if (!powershell) throw new GuardStructureError('pwsh / powershell が見つからないため同梱 README.txt を描画できない。黙って skip すると告知面が 1 つ検査対象から消えるので構造エラーにする。');
  const scriptPath = path.join(repoRoot, 'scripts', 'build-portable-zip.ps1');
  if (!isFile(scriptPath)) throw new GuardStructureError(`${scriptPath} が無い。`);
  const psArgs = Object.entries(README_RENDER_ARGS).map(([k, v]) => `-${k} '${v}'`).join(' ') + (includeGui ? ' -IncludeGui' : '');
  const script = `$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8; . '${scriptPath.replaceAll("'", "''")}'; Write-Output (Format-ReadmeContent ${psArgs})`;
  const argv = ['-NoProfile', '-NonInteractive', '-Command', script];
  let res;
  try { res = runner ? runner(powershell, argv) : spawnSync(powershell, argv, { encoding: 'utf8', timeout: 180_000 }); }
  catch (err) { throw new GuardStructureError(`PowerShell の起動に失敗した: ${err.message}`); }
  if (res.error) throw new GuardStructureError(`PowerShell の起動に失敗した: ${res.error.message}`);
  if (res.status !== 0) throw new GuardStructureError(`Format-ReadmeContent の描画が非ゼロ終了した (rc=${res.status}):\n${String(res.stderr ?? '').trim()}`);
  const rendered = String(res.stdout ?? '');
  if (!rendered.includes('allaganeye')) throw new GuardStructureError('Format-ReadmeContent の出力が README.txt に見えない (関数名の変更・戻り値の形の変更を疑うこと)。');
  return rendered;
}

export function collectSurfaces(repoRoot, deps = {}) {
  const stdout = deps.stdout || ((s) => process.stdout.write(s));
  const surfaces = [];
  for (const rel of DOC_SURFACES) {
    const filePath = path.join(repoRoot, ...rel.split('/'));
    if (!isFile(filePath)) throw new GuardStructureError(`告知面 ${rel} が見つからない (${filePath})。`);
    let text;
    try { text = UTF8_FATAL.decode(fs.readFileSync(filePath)); }
    catch (err) { throw new GuardStructureError(`告知面 ${rel} を UTF-8 で読めない (${err.message})。`); }
    surfaces.push(new Surface(rel, text));
  }
  const ps = (deps.findPs || findPowershell)({ env: deps.env ?? process.env, platform: deps.platform ?? process.platform });
  stdout(`README.txt を描画する PowerShell: ${ps ?? 'None'}\n`);
  for (const includeGui of [true, false]) {
    surfaces.push(new Surface(`同梱 README.txt (${includeGui ? 'GUI 同梱' : 'CLI のみ'})`, renderPortableReadme(repoRoot, { ...deps, includeGui })));
  }
  return surfaces;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  let rustBin = null;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = path.resolve(argv[++i]);
    else if (argv[i] === '--rust-bin' && i + 1 < argv.length) rustBin = argv[++i];
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  const env = io.env ?? process.env, platform = io.platform ?? process.platform;
  let commands, surfaces, violations;
  try {
    commands = collectShippedCommandsRust({ repoRoot, rustBin, env, platform });
    surfaces = collectSurfaces(repoRoot, { stdout, env, platform });
    violations = checkAnnouncements(commands, surfaces);
  } catch (err) {
    if (err instanceof GuardStructureError) { stderr(`ERROR: 検査自体が壊れている: ${err.message}\n`); return EXIT_STRUCTURAL; }
    throw err;
  }
  if (violations.length > 0) {
    stderr('ERROR: 出荷している CLI サブコマンドが入口 doc に告知されていない。\n\n');
    for (const v of violations) stderr(`${v.render()}\n`);
    stderr('\n入口 doc に呼び出し形を書くこと。\n契約の詳細は scripts/check-feature-announcement.mjs の冒頭コメントを参照。\n');
    return EXIT_DRIFT;
  }
  stdout(`OK: ${commands.size} 個の CLI サブコマンドが ${surfaces.length} 面すべてに告知されている (${[...commands].sort(asciiCmp).join(', ')})\n`);
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
