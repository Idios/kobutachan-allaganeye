/**
 * Windows の extended-length path prefix (`\\?\`) を取り除く。
 *
 * Tauri の dialog::open() / drag-drop は Windows 上で `\\?\` 付き path を
 * 返すことがあり、そのままだと:
 *
 * - UI 表示で一般的な `E:\videos\...` 表記と一貫性が崩れる
 * - Rust 側 (`Path::is_file()` 等) で path 比較に支障が出るケースがある
 *
 * このため drop screen が `selectedVideoPath` に格納する前に正規化する。
 * `appStateStore.setSelectedVideoPath` が pipeline 上の strip ポイント。
 *
 * - `\\?\C:\foo` → `C:\foo`
 * - `\\?\UNC\server\share` → `\\server\share`
 * - prefix なしの path は素通し
 */
export function stripExtendedPathPrefix(p: string): string {
  if (p.startsWith('\\\\?\\UNC\\')) {
    return '\\\\' + p.slice('\\\\?\\UNC\\'.length);
  }
  if (p.startsWith('\\\\?\\')) {
    return p.slice('\\\\?\\'.length);
  }
  return p;
}

/**
 * 絶対 path を fileName (basename) と parentDir に分解する。
 * Windows `\\?\` 拡張長 prefix は内部で {@link stripExtendedPathPrefix} を通す。
 * 末尾セパレータ / セパレータなし / 空文字列でも例外を投げない (UI 表示用)。
 * 欠けた要素は空文字列で返す (末尾セパレータなら fileName だけが空、空文字列なら両方空)。
 *
 * #676 — 画面横断のファイルパス表示で共通利用。詳細は docs/ui-interaction-spec.md §1.6 参照。
 * #1194 — drive root の parentDir は区切り文字を残す (`C:\` / `C:/`)。
 * 同じ画面の既定出力先が `C:\` なのにヘッダだけ `C:` と表示されるのを防ぐ。
 *
 * 例:
 *  - "E:\\videos\\foo.mkv"  → { fileName: "foo.mkv",  parentDir: "E:\\videos" }
 *  - "E:\\videos\\"         → { fileName: "",         parentDir: "E:\\videos" }
 *  - "C:\\foo.mkv"          → { fileName: "foo.mkv",  parentDir: "C:\\" }
 *  - "/tmp/foo.mp4"         → { fileName: "foo.mp4",  parentDir: "/tmp" }
 *  - "\\\\?\\C:\\foo.mkv"   → { fileName: "foo.mkv",  parentDir: "C:\\" }
 *  - "/foo.mkv"             → { fileName: "foo.mkv",  parentDir: "" }
 *  - "foo.mkv"              → { fileName: "foo.mkv",  parentDir: "" }
 *  - ""                     → { fileName: "",         parentDir: "" }
 */
export function splitPath(absPath: string): { fileName: string; parentDir: string } {
  if (!absPath) return { fileName: '', parentDir: '' };
  const normalized = stripExtendedPathPrefix(absPath);
  const idx = Math.max(
    normalized.lastIndexOf('/'),
    normalized.lastIndexOf('\\'),
  );
  if (idx < 0) return { fileName: normalized, parentDir: '' };
  const parentDir = normalized.slice(0, idx);
  return {
    fileName: normalized.slice(idx + 1),
    parentDir: /^[A-Za-z]:$/.test(parentDir)
      ? parentDir + normalized[idx]
      : parentDir,
  };
}

/**
 * Windows の絶対 path かどうか (`<drive>:\...` または UNC `\\server\share\...`)。
 *
 * #1193: 出力先欄に手入力された `E:` (ドライブ相対) や相対パスは、spawn された
 * CLI のプロセス cwd 基準で解決され、`ffmpeg -y` が意図しない場所を上書きしうる。
 * 開始前にこれを拒否するための純関数。`\\?\` 拡張長 prefix は内部で
 * {@link stripExtendedPathPrefix} を通してから判定する。
 *
 * - true: `E:\videos`, `E:/videos`, `C:\`, `\\server\share\x`
 * - false: `E:` (drive 相対), `\x` (root 相対), `x` / `.\x` / `..\x`, ``
 */
export function isAbsoluteWindowsPath(p: string): boolean {
  const normalized = stripExtendedPathPrefix(p).replace(/\//g, '\\');
  if (!normalized) return false;
  if (normalized.startsWith('\\\\')) {
    const rest = normalized.slice(2);
    const idx = rest.indexOf('\\');
    if (idx <= 0) return false; // server が空、または share 無し
    const server = rest.slice(0, idx);
    const share = rest.slice(idx + 1);
    return server.length > 0 && share.length > 0;
  }
  return /^[a-zA-Z]:\\/.test(normalized);
}

/**
 * 出力先として使える絶対 path かどうか（画面側の事前ガード）。
 *
 * - Windows の絶対 path (`<drive>:\...` / UNC `\\server\share\...`)
 * - POSIX の絶対 path (`/...`)
 *
 * Rust 側 `is_absolute_output_dir` がホスト OS に応じて spawn 直前に
 * 再検証する（Windows では `/x` のような root-relative を拒否する）。
 */
export function isAbsoluteOutputPath(p: string): boolean {
  return p.startsWith('/') || isAbsoluteWindowsPath(p);
}
