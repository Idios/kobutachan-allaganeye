#!/usr/bin/env node
// doc -> code 参照が silent に壊れていないかを検査する (#912 / #910)。
// Node.js stdlib port of `scripts/check_doc_code_refs.py`.
//
// exit code:
// * 0 -- 全参照が解決した
// * 1 -- 参照が壊れている (doc か code のどちらかを直す)
// * 2 -- 構造エラー (anchor 消失 / 走査対象ゼロ / ファイル欠損 / 閉じ忘れ fence)
//
// 検査する 3 つの契約: C1 (link) / C2 (symbol) / C3 (spawn)。
// この gate が見ていない集合:
// * `の` 形以外の backtick / `docs/superpowers/**` / 記述の意味
// * C2 の同名衝突 / C3 の provenance / `#` 言語文字列内の `#` 以降
// * repo root 自体が MAX_PATH 超の場合の復旧 (exit 2 で loud failure)

import fs from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

export const EXIT_OK = 0;
export const EXIT_DRIFT = 1;
export const EXIT_STRUCTURAL = 2;

export const DOC_GLOB = 'docs/*.md';
export const ARCH_DOC = 'docs/system-architecture.md';
export const RUST_SRC_GLOB = 'gui/src-tauri/src/**/*.rs';
export const RUST_TEST_GLOB = 'gui/src-tauri/tests/**/*.rs';
export const RESOLVER = 'resolve_allaganeye_command';
export const COMMAND_TYPE = 'AllaganeyeCommand';
export const RESOLVER_FAMILY = Object.freeze(new Set([
  'resolve_allaganeye_command', 'resolve_from_env', 'resolve_from_exe_dir',
  'resolve_from_resource_dir', 'resolve_from_workspace_target', 'resolve_path_fallback',
]));

const C_STYLE_SUFFIXES = new Set(['.ts', '.tsx', '.js', '.jsx', '.mjs', '.rs']);
const BLOCK_ONLY_SUFFIXES = new Set(['.css', '.scss']);
const HASH_SUFFIXES = new Set(['.py', '.yml', '.yaml', '.sh', '.bash', '.toml', '.ps1']);
const IDENT_CHAR = /^[A-Za-z0-9_-]$/;
const FN_DECL_RE = /^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)/gm;
const FN_KEYWORD_TAIL_RE = /(?<![A-Za-z0-9_])fn$/;
const RUST_CHAR_LITERAL_RE = /'(?:\\.|[^'\\\n])'/y;
const RUST_RAW_STRING_RE = /r(#*)"/y;
const CFG_TEST_RE = /#\[\s*cfg\s*\(\s*test\s*\)\s*\]/g;
const MOD_HEAD_RE = /\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{/y;
const FENCE_RE = /^[ \t]*(?:>[ \t]*)*(?:```|~~~)/;
const LINK_RE = /\[[^\]]*\]\(([^)\s]+)\)/g;
const SYMBOL_REF_RE = /\[[^\]]+\]\((\.\.?\/[^)\s]+)\)\s*の\s*`([^`]+)`/g;
const SPAWN_CLAIM_RE = /以下\s*(\d+)\s*つに限られること\s*[:：]\s*([^。]*)/;
const BACKTICK_RE = /`([^`]+)`/g;
const SNAKE_IDENT_RE = /^[a-z_][a-z0-9_]*$/;
const SECTION_23_RE = /^###\s+2\.3\b/;
const ANY_HEADING_RE = /^#{1,6}\s/;
const UTF8_FATAL = new TextDecoder('utf-8', { fatal: true });

export class GuardStructureError extends Error {
  constructor(message) { super(message); this.name = 'GuardStructureError'; }
}

export class Violation {
  constructor(check, location, message) {
    this.check = check; this.location = location; this.message = message;
  }
  render() { return `  [${this.check}] ${this.location}: ${this.message}`; }
}

const asciiCmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const toPosixRelative = (repoRoot, filePath) => path.relative(repoRoot, filePath).split(path.sep).join('/');

export function toExtendedPath(filePath, platform = process.platform) {
  const raw = String(filePath);
  if (platform !== 'win32' || raw.startsWith('\\\\?\\') || raw.startsWith('\\\\.\\')) return raw;
  const resolved = path.win32.resolve(raw);
  if (resolved.startsWith('\\\\?\\') || resolved.startsWith('\\\\.\\')) return resolved;
  if (resolved.startsWith('\\\\')) return `\\\\?\\UNC${resolved.slice(1)}`;
  return `\\\\?\\${resolved}`;
}

export const fsOps = {
  exists(p) { try { fs.statSync(toExtendedPath(p)); return true; } catch { return false; } },
  isFile(p) { try { return fs.statSync(toExtendedPath(p)).isFile(); } catch { return false; } },
  read(p) {
    try { return UTF8_FATAL.decode(fs.readFileSync(toExtendedPath(p))); }
    catch (err) { throw new GuardStructureError(`読み込めない: ${p} (${err.message})`); }
  },
};

function nameGlobToRegExp(pattern) {
  let re = '^';
  for (const ch of pattern) {
    if (ch === '*') re += '[^/]*';
    else if (ch === '?') re += '[^/]';
    else re += ch.replace(/[.+^${}()|[\]\\]/g, '\\$&');
  }
  return new RegExp(`${re}$`);
}

export function walkGlob(repoRoot, pattern) {
  const slash = pattern.lastIndexOf('/');
  const head = slash >= 0 ? pattern.slice(0, slash) : '';
  const namePattern = slash >= 0 ? pattern.slice(slash + 1) : pattern;
  const recursive = head.endsWith('/**') || head === '**';
  const base = recursive ? head.slice(0, -2).replace(/\/+$/, '') : head;
  if (base.includes('*') || base.includes('?')) {
    throw new GuardStructureError(`未対応の glob 形: ${pattern} (walkGlob が数えられない)。`);
  }
  const start = base ? path.join(repoRoot, ...base.split('/')) : repoRoot;
  if (!fsOps.exists(start)) return [];
  const nameRe = nameGlobToRegExp(namePattern);
  const found = [];
  const visit = (dir) => {
    let entries;
    try { entries = fs.readdirSync(toExtendedPath(dir), { withFileTypes: true }); }
    catch (err) { throw new GuardStructureError(`走査できない: ${dir} (${err.message})`); }
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) { if (recursive) visit(full); }
      else if (entry.isFile() && nameRe.test(entry.name)) found.push(full);
    }
  };
  visit(start);
  return found.sort((a, b) => asciiCmp(toPosixRelative(repoRoot, a), toPosixRelative(repoRoot, b)));
}

export function stripComments(source, suffix) {
  const out = source.split('');
  const n = source.length;
  const hasLine = C_STYLE_SUFFIXES.has(suffix);
  const hasHash = HASH_SUFFIXES.has(suffix);
  const hasBlock = hasLine || BLOCK_ONLY_SUFFIXES.has(suffix);
  let i = 0;
  while (i < n) {
    const ch = source[i];
    if (hasLine && ch === '/' && source[i + 1] === '/') {
      while (i < n && source[i] !== '\n') out[i++] = ' ';
    } else if (hasHash && ch === '#') {
      while (i < n && source[i] !== '\n') out[i++] = ' ';
    } else if (hasBlock && ch === '/' && source[i + 1] === '*') {
      out[i] = out[i + 1] = ' '; i += 2;
      while (i < n && !(source[i] === '*' && source[i + 1] === '/')) {
        if (source[i] !== '\n') out[i] = ' ';
        i += 1;
      }
      for (let j = i; j < Math.min(i + 2, n); j += 1) out[j] = ' ';
      i = Math.min(i + 2, n);
    } else i += 1;
  }
  return out.join('');
}

export function stripRustCommentsAndStrings(source) {
  const out = source.split('');
  const n = source.length;
  let i = 0;
  while (i < n) {
    const ch = source[i];
    if (ch === '/' && source[i + 1] === '/') {
      while (i < n && source[i] !== '\n') out[i++] = ' ';
    } else if (ch === '/' && source[i + 1] === '*') {
      let depth = 1;
      out[i] = out[i + 1] = ' '; i += 2;
      while (i < n && depth > 0) {
        if (source[i] === '/' && source[i + 1] === '*') { depth += 1; out[i] = out[i + 1] = ' '; i += 2; }
        else if (source[i] === '*' && source[i + 1] === '/') { depth -= 1; out[i] = out[i + 1] = ' '; i += 2; }
        else { if (source[i] !== '\n') out[i] = ' '; i += 1; }
      }
    } else if (ch === "'") {
      RUST_CHAR_LITERAL_RE.lastIndex = i;
      const m = RUST_CHAR_LITERAL_RE.exec(source);
      if (m) { for (let j = i; j < i + m[0].length; j += 1) out[j] = ' '; i += m[0].length; }
      else i += 1;
    } else if (ch === 'r') {
      RUST_RAW_STRING_RE.lastIndex = i;
      const m = RUST_RAW_STRING_RE.exec(source);
      if (m) {
        const terminator = `"${m[1]}`;
        const hit = source.indexOf(terminator, i + m[0].length);
        const end = hit < 0 ? n : hit + terminator.length;
        for (let j = i; j < end; j += 1) if (source[j] !== '\n') out[j] = ' ';
        i = end;
      } else i += 1;
    } else if (ch === '"') {
      out[i++] = ' ';
      while (i < n) {
        if (source[i] === '\\') {
          out[i] = ' ';
          if (i + 1 < n && source[i + 1] !== '\n') out[i + 1] = ' ';
          i += 2; continue;
        }
        const done = source[i] === '"';
        if (source[i] !== '\n') out[i] = ' ';
        i += 1;
        if (done) break;
      }
    } else i += 1;
  }
  return out.join('');
}

export function stripCfgTestModules(source) {
  const out = source.split('');
  CFG_TEST_RE.lastIndex = 0;
  let m;
  while ((m = CFG_TEST_RE.exec(source)) !== null) {
    MOD_HEAD_RE.lastIndex = m.index + m[0].length;
    const head = MOD_HEAD_RE.exec(source);
    if (!head) continue;
    let i = m.index + m[0].length + head[0].length - 1;
    let depth = 0;
    while (i < source.length) {
      if (source[i] === '{') depth += 1;
      else if (source[i] === '}' && --depth === 0) { i += 1; break; }
      i += 1;
    }
    for (let j = m.index; j < Math.min(i, source.length); j += 1) if (source[j] !== '\n') out[j] = ' ';
  }
  return out.join('');
}

export function symbolPresent(haystack, symbol) {
  if (!symbol) return false;
  const leadingRequired = IDENT_CHAR.test(symbol[0]);
  for (let start = 0; ; ) {
    const idx = haystack.indexOf(symbol, start);
    if (idx < 0) return false;
    const end = idx + symbol.length;
    const before = idx > 0 ? haystack[idx - 1] : '';
    const after = end < haystack.length ? haystack[end] : '';
    if (!(leadingRequired && before !== '' && IDENT_CHAR.test(before)) && !(after !== '' && IDENT_CHAR.test(after))) return true;
    start = idx + 1;
  }
}

export function iterProseLines(text) {
  const lines = text === '' ? [] : text.replace(/\r\n/g, '\n').replace(/\r/g, '\n').replace(/\n$/, '').split('\n');
  const out = [];
  let inside = false;
  let openedAt = 0;
  for (let idx = 0; idx < lines.length; idx += 1) {
    const line = lines[idx];
    if (FENCE_RE.test(line)) { inside = !inside; openedAt = inside ? idx + 1 : 0; continue; }
    if (!inside) out.push([idx + 1, line]);
  }
  if (inside) {
    throw new GuardStructureError(`${openedAt} 行目で開いた code fence が閉じられていない。以降が走査対象から丸ごと外れて緑になるため、構造エラーとして落とす。`);
  }
  return out;
}

export function linkTargets(line) {
  const found = [];
  LINK_RE.lastIndex = 0;
  let m;
  while ((m = LINK_RE.exec(line)) !== null) {
    if (/^(?:https?:\/\/|mailto:|#)/.test(m[1])) continue;
    const base = m[1].split('#', 1)[0];
    if (base) found.push(base);
  }
  return found;
}

export function symbolRefs(line) {
  const found = [];
  SYMBOL_REF_RE.lastIndex = 0;
  let m;
  while ((m = SYMBOL_REF_RE.exec(line)) !== null) found.push([m[1], m[2].replaceAll('\\|', '|')]);
  return found;
}

function fnDeclarations(source) {
  const decls = [];
  FN_DECL_RE.lastIndex = 0;
  let m;
  while ((m = FN_DECL_RE.exec(source)) !== null) decls.push([m.index, m[1]]);
  return decls;
}

export const rustFnNames = (cleanedSource) => new Set(fnDeclarations(cleanedSource).map(([, name]) => name));

export function rustCliSpawnSites(source) {
  const cleaned = stripCfgTestModules(stripRustCommentsAndStrings(source));
  const declarations = fnDeclarations(cleaned);
  const callRe = new RegExp(`\\b${RESOLVER}\\s*\\(`, 'g');
  const sites = [];
  let m;
  while ((m = callRe.exec(cleaned)) !== null) {
    if (FN_KEYWORD_TAIL_RE.test(cleaned.slice(0, m.index).trimEnd())) continue;
    let enclosing = '<top-level>';
    for (const [offset, name] of declarations) {
      if (offset < m.index) enclosing = name;
      else break;
    }
    if (enclosing !== RESOLVER) sites.push(enclosing);
  }
  return sites;
}

export function allaganCommandSignatureLeaks(source, allowed = RESOLVER_FAMILY) {
  const cleaned = stripCfgTestModules(stripRustCommentsAndStrings(source));
  const leaks = [];
  FN_DECL_RE.lastIndex = 0;
  let m;
  while ((m = FN_DECL_RE.exec(cleaned)) !== null) {
    const start = m.index + m[0].length;
    const body = cleaned.indexOf('{', start);
    if (cleaned.slice(start, body >= 0 ? body : cleaned.length).includes(COMMAND_TYPE) && !allowed.has(m[1])) leaks.push(m[1]);
  }
  return leaks;
}

export function declaredSpawnSites(docText) {
  const m = SPAWN_CLAIM_RE.exec(docText);
  if (!m) throw new GuardStructureError(`${ARCH_DOC} の網羅宣言 anchor (「以下 N つに限られること: ...」) が見つからない。`);
  const names = [];
  BACKTICK_RE.lastIndex = 0;
  let bt;
  while ((bt = BACKTICK_RE.exec(m[2])) !== null) if (SNAKE_IDENT_RE.test(bt[1])) names.push(bt[1]);
  if (names.length === 0) throw new GuardStructureError(`${ARCH_DOC} の網羅宣言から関数名を 1 つも取り出せなかった。`);
  return [names, Number.parseInt(m[1], 10)];
}

export function declaredArgvBuilders(docText) {
  const lines = iterProseLines(docText);
  const start = lines.findIndex(([, ln]) => SECTION_23_RE.test(ln));
  if (start < 0) throw new GuardStructureError(`${ARCH_DOC} に「### 2.3」節が見つからない。`);
  const names = [];
  for (let i = start + 1; i < lines.length; i += 1) {
    const line = lines[i][1];
    if (ANY_HEADING_RE.test(line)) break;
    if (!line.trimStart().startsWith('|')) continue;
    BACKTICK_RE.lastIndex = 0;
    let bt;
    while ((bt = BACKTICK_RE.exec(line)) !== null) if (SNAKE_IDENT_RE.test(bt[1]) && !names.includes(bt[1])) names.push(bt[1]);
  }
  if (names.length === 0) throw new GuardStructureError(`${ARCH_DOC} §2.3 の表から argv 構築関数名を 1 つも取り出せなかった。`);
  return names;
}

function getDocs(repoRoot) {
  const docs = walkGlob(repoRoot, DOC_GLOB).filter((p) => fsOps.isFile(p));
  if (docs.length === 0) throw new GuardStructureError(`走査対象の doc が 0 件 (${DOC_GLOB})。走査が壊れている。`);
  return docs;
}

export function checkLinkTargets(repoRoot) {
  const violations = [];
  let checked = 0;
  for (const doc of getDocs(repoRoot)) {
    const relDoc = toPosixRelative(repoRoot, doc);
    for (const [lineno, line] of iterProseLines(fsOps.read(doc))) {
      for (const target of linkTargets(line)) {
        checked += 1;
        if (!fsOps.exists(path.join(path.dirname(doc), target))) {
          violations.push(new Violation('link', `${relDoc}:${lineno}`, `リンク先が存在しない: ${target}`));
        }
      }
    }
  }
  if (checked === 0) throw new GuardStructureError('相対リンクが 1 件も見つからない。走査が壊れている。');
  return violations;
}

export function checkSymbolRefs(repoRoot) {
  const violations = [];
  let checked = 0;
  const cache = new Map();
  for (const doc of getDocs(repoRoot)) {
    const relDoc = toPosixRelative(repoRoot, doc);
    for (const [lineno, line] of iterProseLines(fsOps.read(doc))) {
      for (const [target, symbol] of symbolRefs(line)) {
        checked += 1;
        const location = `${relDoc}:${lineno}`;
        const targetPath = path.join(path.dirname(doc), target.split('#', 1)[0]);
        if (!fsOps.isFile(targetPath)) { violations.push(new Violation('symbol', location, `参照先が存在しない: ${target}`)); continue; }
        const key = path.resolve(targetPath);
        if (!cache.has(key)) cache.set(key, stripComments(fsOps.read(targetPath), path.extname(targetPath).toLowerCase()));
        if (!symbolPresent(cache.get(key), symbol)) {
          violations.push(new Violation('symbol', location, `\`${symbol}\` が ${target} に見つからない (コメント内のみ / リネーム済み / 別ファイル所属の可能性)`));
        }
      }
    }
  }
  if (checked === 0) throw new GuardStructureError('`[File](path) の `symbol`` 形の参照が 1 件も見つからない。走査が壊れている。');
  return violations;
}

export function checkSpawnCoverage(repoRoot) {
  const docPath = path.join(repoRoot, ...ARCH_DOC.split('/'));
  if (!fsOps.isFile(docPath)) throw new GuardStructureError(`${ARCH_DOC} が存在しない。`);
  const docText = fsOps.read(docPath);
  const [declared, declaredCount] = declaredSpawnSites(docText);
  const libPath = path.join(repoRoot, 'gui', 'src-tauri', 'src', 'lib.rs');
  if (!fsOps.isFile(libPath)) throw new GuardStructureError(`${libPath} が存在しない。`);

  const violations = [];
  if (declared.length !== declaredCount) {
    violations.push(new Violation('spawn', ARCH_DOC, `「以下 ${declaredCount} つ」と書かれているが列挙は ${declared.length} 件`));
  }
  const srcPaths = walkGlob(repoRoot, RUST_SRC_GLOB).filter((p) => fsOps.isFile(p));
  if (srcPaths.length === 0) throw new GuardStructureError(`Rust ソースが 1 件も見つからない (${RUST_SRC_GLOB})。走査が壊れている。`);
  const testPaths = walkGlob(repoRoot, RUST_TEST_GLOB).filter((p) => fsOps.isFile(p));
  const actual = [];
  const spawnFiles = new Map();
  const knownFns = new Set();

  const checkLeaks = (rsSource, relative) => {
    const leaks = allaganCommandSignatureLeaks(rsSource);
    if (leaks.length > 0) {
      violations.push(new Violation('spawn', relative, `${COMMAND_TYPE} が resolver 以外の signature に露出している: ${JSON.stringify([...leaks].sort(asciiCmp))}。spawn の choke point が壊れており、この guard は網羅を保証できない`));
    }
  };
  for (const rsPath of srcPaths) {
    const rsSource = fsOps.read(rsPath);
    const relative = toPosixRelative(repoRoot, rsPath);
    for (const name of rustCliSpawnSites(rsSource)) {
      actual.push(name);
      if (!spawnFiles.has(name)) spawnFiles.set(name, []);
      spawnFiles.get(name).push(relative);
    }
    for (const fnName of rustFnNames(stripCfgTestModules(stripRustCommentsAndStrings(rsSource)))) knownFns.add(fnName);
    checkLeaks(rsSource, relative);
  }
  for (const rsPath of testPaths) {
    const rsSource = fsOps.read(rsPath);
    const relative = toPosixRelative(repoRoot, rsPath);
    const outside = rustCliSpawnSites(rsSource);
    if (outside.length > 0) violations.push(new Violation('spawn', relative, `tests 配下に CLI spawn がある: ${JSON.stringify([...new Set(outside)].sort(asciiCmp))}`));
    checkLeaks(rsSource, relative);
  }
  const sortedActual = [...actual].sort(asciiCmp);
  const sortedDeclared = [...declared].sort(asciiCmp);
  if (sortedActual.length !== sortedDeclared.length || sortedActual.some((v, i) => v !== sortedDeclared[i])) {
    violations.push(new Violation('spawn', ARCH_DOC, `§2.3 の宣言 ${JSON.stringify(sortedDeclared)} と ${RUST_SRC_GLOB} の実測 ${JSON.stringify(sortedActual)} が不一致`));
  }
  for (const name of [...spawnFiles.keys()].sort(asciiCmp)) {
    const files = spawnFiles.get(name);
    if (files.length > 1) {
      violations.push(new Violation('spawn', [...new Set(files)].sort(asciiCmp).join(', '), `${name} に CLI spawn が ${files.length} 箇所ある (${JSON.stringify(files)}) (§2.3 の argv 表は 1 fn = 1 行を前提にしている)`));
    }
  }
  for (const name of declaredArgvBuilders(docText)) {
    if (!knownFns.has(name)) violations.push(new Violation('spawn', ARCH_DOC, `§2.3 の表が指す \`${name}\` が ${RUST_SRC_GLOB} の fn として存在しない`));
  }
  return violations;
}

export function main(argv = process.argv.slice(2), io = {}) {
  const stdout = io.stdout || ((s) => process.stdout.write(s));
  const stderr = io.stderr || ((s) => process.stderr.write(s));
  let repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--repo-root' && i + 1 < argv.length) repoRoot = path.resolve(argv[++i]);
    else { stderr(`ERROR: invalid argument: ${argv[i]}\n`); return EXIT_STRUCTURAL; }
  }
  let violations;
  try {
    violations = [...checkLinkTargets(repoRoot), ...checkSymbolRefs(repoRoot), ...checkSpawnCoverage(repoRoot)];
  } catch (err) {
    if (err instanceof GuardStructureError) { stderr(`ERROR: 検査自体が壊れている: ${err.message}\n`); return EXIT_STRUCTURAL; }
    throw err;
  }
  if (violations.length > 0) {
    stderr('ERROR: doc -> code 参照が壊れている。\n\n');
    for (const v of violations) stderr(`${v.render()}\n`);
    stderr('\ndoc 側の記述か code 側の名前のどちらかを直すこと。\n契約の詳細は scripts/check-doc-code-refs.mjs の冒頭コメントを参照。\n');
    return EXIT_DRIFT;
  }
  stdout('OK: doc -> code 参照はすべて解決した (link / symbol / spawn)\n');
  return EXIT_OK;
}

if (process.argv[1] && (() => {
  const s = fileURLToPath(import.meta.url), a = path.resolve(process.argv[1]);
  try { return fs.realpathSync(s) === fs.realpathSync(a); } catch { return s === a; }
})()) process.exitCode = main();
