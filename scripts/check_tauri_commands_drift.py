#!/usr/bin/env python3
r"""`docs/tauri-commands.md`・`gui/src-tauri/src/**/*.rs`・`gui/src/types/tauri-bindings.generated.ts` のコマンド名集合を 3 者突合する。

`.github/workflows/ci.yml` の `doc-tauri-commands-drift` job から引数なしで呼ばれる。
標準ライブラリのみを使う (CI job に pip install を持たせないため)。

    python scripts/check_tauri_commands_drift.py [--repo-root DIR]

exit code:

* 0 -- Rust 側・doc 側・TS bindings 側の `#[tauri::command]` 名前集合が一致した
* 1 -- drift (追加・削除・リネーム・重複定義・重複記載・bindings 乖離)
* 2 -- 構造エラー (doc/bindings 不在 / `.rs` 0 件 / コマンド 0 件 / `fn` が続かない孤立属性 / 閉じ忘れ fence / `export const commands` ブロック欠損)
"""

from __future__ import annotations

import argparse
import fnmatch
import os
import re
import sys
from collections import defaultdict
from collections.abc import Iterator
from pathlib import Path

EXIT_OK = 0
EXIT_DRIFT = 1
EXIT_STRUCTURAL = 2

_RUST_SRC_GLOB = "gui/src-tauri/src/**/*.rs"
_DOC_PATH = "docs/tauri-commands.md"
_TS_BINDINGS_PATH = "gui/src/types/tauri-bindings.generated.ts"
_TS_COMMANDS_HEADER = re.compile(r"export\s+const\s+commands\s*=\s*\{")
_TS_INVOKE_TOKEN = re.compile(r"\b__TAURI_INVOKE\b")
_TS_INVOKE_ARG = re.compile(r'\(\s*"([^"]+)"')

_RUST_CHAR_LITERAL = re.compile(r"'(?:\\.|[^'\\\n])'")
_TAURI_COMMAND_ATTR = re.compile(r"#\[\s*tauri\s*::\s*command(?:\s*\([^)]*\))?\s*\]")
_FN_AFTER_ATTRS = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:extern\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\b"
)
_DOC_COMMAND_ROW = re.compile(r"^\|[ \t]*[0-9]+[ \t]*\|[ \t]*`([^`]+)`[ \t]*\|")
_FENCE = re.compile(r"^[ \t]*(?:>[ \t]*)*(?:```|~~~)")


class GuardStructureError(Exception):
    """検査自体が成立しなかった (対象ゼロ / ファイル欠損 / parse 不能)。"""


def _extended(path: Path) -> str:
    """Windows の MAX_PATH (260 文字) を回避する拡張パス形式へ変換する。"""
    if os.name != "nt":
        return str(path)
    resolved = os.path.abspath(str(path))
    if resolved.startswith(("\\\\?\\", "\\\\.\\")):
        return resolved
    if resolved.startswith("\\\\"):
        return "\\\\?\\UNC" + resolved[1:]
    return "\\\\?\\" + resolved


def _is_file(path: Path) -> bool:
    return os.path.isfile(_extended(path))


def _read(path: Path) -> str:
    try:
        with open(_extended(path), encoding="utf-8") as f:
            return f.read()
    except OSError as exc:
        raise GuardStructureError(f"読み込めない: {path} ({exc})") from exc


def _walk_matches(repo_root: Path, pattern: str) -> int:
    head, _, name_pattern = pattern.rpartition("/")
    recursive = head.endswith("/**") or head == "**"
    base = head[: -len("**")].rstrip("/") if recursive else head
    if "*" in base or "?" in base:
        raise GuardStructureError(
            f"未対応の glob 形: {pattern} (_walk_matches が数えられない)。"
        )
    start = repo_root.joinpath(*base.split("/")) if base else repo_root
    count = 0
    for _dirpath, dirnames, filenames in os.walk(_extended(start)):
        count += sum(1 for name in filenames if fnmatch.fnmatch(name, name_pattern))
        if not recursive:
            dirnames.clear()
    return count


def _glob(repo_root: Path, pattern: str) -> list[Path]:
    found = sorted(repo_root.glob(pattern))
    if os.name != "nt":
        return found
    actual = _walk_matches(repo_root, pattern)
    if actual > len(found):
        raise GuardStructureError(
            f"{pattern} の走査が {actual - len(found)} 件取りこぼした "
            f"(glob={len(found)} / 実数={actual})。パスが 260 文字を超えている。"
        )
    return found


def strip_rust_comments_and_strings(source: str) -> str:
    """Rust のコメントと文字列リテラルを空白へ潰す (改行・長さ保存)。"""
    out = list(source)
    n = len(source)
    i = 0
    while i < n:
        ch = source[i]
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            while i < n and source[i] != "\n":
                out[i] = " "
                i += 1
        elif ch == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            out[i] = out[i + 1] = " "
            i += 2
            while i < n and depth:
                if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                    depth += 1
                    out[i] = out[i + 1] = " "
                    i += 2
                elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    depth -= 1
                    out[i] = out[i + 1] = " "
                    i += 2
                else:
                    if source[i] != "\n":
                        out[i] = " "
                    i += 1
        elif ch == "'" and (m := _RUST_CHAR_LITERAL.match(source, i)):
            for j in range(i, m.end()):
                out[j] = " "
            i = m.end()
        elif ch == "r" and (m := re.match(r'r(#*)"', source[i:])):
            hashes = m.group(1)
            terminator = '"' + hashes
            end = source.find(terminator, i + len(m.group(0)))
            end = n if end < 0 else end + len(terminator)
            for j in range(i, end):
                if source[j] != "\n":
                    out[j] = " "
            i = end
        elif ch == '"':
            out[i] = " "
            i += 1
            while i < n:
                if source[i] == "\\":
                    out[i] = " "
                    if i + 1 < n and source[i + 1] != "\n":
                        out[i + 1] = " "
                    i += 2
                    continue
                if source[i] == '"':
                    out[i] = " "
                    i += 1
                    break
                if source[i] != "\n":
                    out[i] = " "
                i += 1
        else:
            i += 1
    return "".join(out)


def strip_cfg_test_modules(source: str) -> str:
    """`#[cfg(test)] mod X { ... }` の本体を空白へ潰す (item 単位は残す)。"""
    out = list(source)
    for m in re.finditer(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]", source):
        tail = source[m.end() :]
        head = re.match(
            r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{",
            tail,
        )
        if head is None:
            continue
        start = m.end() + head.end() - 1
        depth = 0
        i = start
        while i < len(source):
            if source[i] == "{":
                depth += 1
            elif source[i] == "}":
                depth -= 1
                if depth == 0:
                    i += 1
                    break
            i += 1
        for j in range(m.start(), min(i, len(source))):
            if source[j] != "\n":
                out[j] = " "
    return "".join(out)


def _skip_attribute(source: str, start: int) -> int:
    """`source[start:]` が `#[` で始まるとき、対応する `]` の直後位置を返す。"""
    n = len(source)
    i = start + 2
    bracket_depth = 1
    paren_depth = 0
    while i < n:
        ch = source[i]
        if ch == "(":
            paren_depth += 1
        elif ch == ")" and paren_depth > 0:
            paren_depth -= 1
        elif ch == "[":
            bracket_depth += 1
        elif ch == "]":
            bracket_depth -= 1
            if bracket_depth == 0:
                return i + 1
        i += 1
    raise GuardStructureError(f"属性 `#[...` が閉じられていない (offset={start})。")


def extract_tauri_commands(source: str, relative_path: str) -> list[str]:
    """comment/string と `#[cfg(test)] mod` 除去後の Rust ソースからコマンド名を抽出する。"""
    cleaned = strip_cfg_test_modules(strip_rust_comments_and_strings(source))
    commands: list[str] = []
    n = len(cleaned)
    for m in _TAURI_COMMAND_ATTR.finditer(cleaned):
        pos = m.end()
        while pos < n:
            while pos < n and cleaned[pos].isspace():
                pos += 1
            if pos + 1 < n and cleaned[pos : pos + 2] == "#[":
                pos = _skip_attribute(cleaned, pos)
                continue
            break
        fn_match = _FN_AFTER_ATTRS.match(cleaned, pos)
        if fn_match is None:
            lineno = cleaned.count("\n", 0, m.start()) + 1
            raise GuardStructureError(
                f"{relative_path}:{lineno}: `#[tauri::command]` の直後に `fn` 宣言が見つからない。"
            )
        commands.append(fn_match.group(1))
    return commands


def _iter_prose_lines(text: str, doc_label: str) -> Iterator[tuple[int, str]]:
    inside = False
    opened_at = 0
    for lineno, line in enumerate(text.splitlines(), start=1):
        if _FENCE.match(line):
            inside = not inside
            opened_at = lineno if inside else 0
            continue
        if inside:
            continue
        yield lineno, line
    if inside:
        raise GuardStructureError(
            f"{doc_label}:{opened_at}: 開いた code fence が閉じられていない。"
        )


def extract_doc_commands(doc_text: str) -> list[str]:
    """`docs/tauri-commands.md` のコマンド一覧表からコマンド名を出現順に返す。"""
    names: list[str] = []
    for _lineno, line in _iter_prose_lines(doc_text, _DOC_PATH):
        m = _DOC_COMMAND_ROW.match(line)
        if m is not None:
            name = m.group(1).strip()
            if name:
                names.append(name)
    return names


def strip_ts_comments_and_non_invoke_strings(source: str) -> str:
    """TS のコメント (`//`, `/* */`) を空白へ潰す (改行・長さ保存、文字列リテラルは保持)。"""
    out = list(source)
    n = len(source)
    i = 0
    while i < n:
        ch = source[i]
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            while i < n and source[i] != "\n":
                out[i] = " "
                i += 1
        elif ch == "/" and i + 1 < n and source[i + 1] == "*":
            out[i] = out[i + 1] = " "
            i += 2
            while i < n:
                if source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    out[i] = out[i + 1] = " "
                    i += 2
                    break
                if source[i] != "\n":
                    out[i] = " "
                i += 1
        elif ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                if source[i] == "\\":
                    i += 2
                    continue
                if source[i] == quote:
                    i += 1
                    break
                i += 1
        else:
            i += 1
    return "".join(out)


def _skip_ts_generic_args(source: str, start: int) -> int:
    """`source[start]` が `<` のとき、対応する `>` の直後位置を返す (`=>` と文字列を無視)。"""
    n = len(source)
    i = start + 1
    depth = 1
    while i < n:
        ch = source[i]
        if ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                if source[i] == "\\":
                    i += 2
                    continue
                if source[i] == quote:
                    i += 1
                    break
                i += 1
            continue
        if ch == "=" and i + 1 < n and source[i + 1] == ">":
            i += 2
            continue
        if ch == "<":
            depth += 1
        elif ch == ">":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise GuardStructureError(
        f"{_TS_BINDINGS_PATH} の `__TAURI_INVOKE<...>` が閉じられていない (offset={start})。"
    )


def extract_ts_binding_commands(ts_text: str) -> list[str]:
    """`tauri-bindings.generated.ts` の `export const commands = { ... }` からコマンド名を抽出する。"""
    cleaned = strip_ts_comments_and_non_invoke_strings(ts_text)
    header = _TS_COMMANDS_HEADER.search(cleaned)
    if header is None:
        raise GuardStructureError(
            f"{_TS_BINDINGS_PATH} に `export const commands = {{` ブロックが見つからない。"
        )
    start = header.end() - 1
    depth = 0
    end: int | None = None
    i = start
    n = len(cleaned)
    while i < n:
        ch = cleaned[i]
        if ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                if cleaned[i] == "\\":
                    i += 2
                    continue
                if cleaned[i] == quote:
                    i += 1
                    break
                i += 1
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                end = i + 1
                break
        i += 1
    if end is None:
        raise GuardStructureError(
            f"{_TS_BINDINGS_PATH} の `export const commands = {{ ... }}` が閉じられていない。"
        )
    body = cleaned[header.end() : end - 1]
    body_len = len(body)
    commands: list[str] = []
    for m in _TS_INVOKE_TOKEN.finditer(body):
        pos = m.end()
        while pos < body_len and body[pos].isspace():
            pos += 1
        if pos < body_len and body[pos] == "<":
            pos = _skip_ts_generic_args(body, pos)
            while pos < body_len and body[pos].isspace():
                pos += 1
        arg_match = _TS_INVOKE_ARG.match(body, pos)
        if arg_match is not None:
            name = arg_match.group(1).strip()
            if name:
                commands.append(name)
    return commands


def check_drift(repo_root: Path) -> tuple[int, list[str], int]:
    """突合結果 `(exit_code, messages, command_count)` を返す。"""
    doc_path = repo_root / _DOC_PATH
    if not _is_file(doc_path):
        raise GuardStructureError(f"{_DOC_PATH} が存在しない。")
    doc_commands = extract_doc_commands(_read(doc_path))
    if not doc_commands:
        raise GuardStructureError(
            f"{_DOC_PATH} の表からコマンド名を 1 件も取り出せなかった。"
        )

    ts_path = repo_root / _TS_BINDINGS_PATH
    if not _is_file(ts_path):
        raise GuardStructureError(f"{_TS_BINDINGS_PATH} が存在しない。")
    ts_commands = extract_ts_binding_commands(_read(ts_path))
    if not ts_commands:
        raise GuardStructureError(
            f"{_TS_BINDINGS_PATH} からコマンド名を 1 件も取り出せなかった。"
        )

    rust_paths = [p for p in _glob(repo_root, _RUST_SRC_GLOB) if _is_file(p)]
    if not rust_paths:
        raise GuardStructureError(
            f"Rust ソースが 1 件も見つからない ({_RUST_SRC_GLOB})。"
        )

    rust_locations: dict[str, list[str]] = defaultdict(list)
    for rs_path in rust_paths:
        rel = rs_path.relative_to(repo_root).as_posix()
        for name in extract_tauri_commands(_read(rs_path), rel):
            rust_locations[name].append(rel)
    if not rust_locations:
        raise GuardStructureError(
            f"{_RUST_SRC_GLOB} から `#[tauri::command]` が 1 件も見つからない。"
        )

    problems: list[str] = []
    for name, paths in sorted(rust_locations.items()):
        if len(paths) > 1:
            problems.append(f"Rust 側でコマンド `{name}` が重複定義されている: {paths}")

    doc_counts: dict[str, int] = defaultdict(int)
    for name in doc_commands:
        doc_counts[name] += 1
    for name, count in sorted(doc_counts.items()):
        if count > 1:
            problems.append(
                f"{_DOC_PATH} でコマンド `{name}` が {count} 回記載されている"
            )

    ts_counts: dict[str, int] = defaultdict(int)
    for name in ts_commands:
        ts_counts[name] += 1
    for name, count in sorted(ts_counts.items()):
        if count > 1:
            problems.append(
                f"{_TS_BINDINGS_PATH} でコマンド `{name}` が {count} 回定義されている"
            )

    rust_set = set(rust_locations)
    doc_set = set(doc_counts)
    ts_set = set(ts_counts)
    only_in_rust_vs_doc = sorted(rust_set - doc_set)
    only_in_doc_vs_rust = sorted(doc_set - rust_set)
    only_in_rust_vs_ts = sorted(rust_set - ts_set)
    only_in_ts_vs_rust = sorted(ts_set - rust_set)
    if only_in_rust_vs_doc:
        problems.append(
            f"Rust 側にのみ存在 ({_DOC_PATH} に未記載): {only_in_rust_vs_doc}"
        )
    if only_in_doc_vs_rust:
        problems.append(
            f"{_DOC_PATH} にのみ存在 (Rust 側に未定義): {only_in_doc_vs_rust}"
        )
    if only_in_rust_vs_ts:
        problems.append(
            f"Rust 側にのみ存在 ({_TS_BINDINGS_PATH} に未生成): {only_in_rust_vs_ts}"
        )
    if only_in_ts_vs_rust:
        problems.append(
            f"{_TS_BINDINGS_PATH} にのみ存在 (Rust 側に未定義): {only_in_ts_vs_rust}"
        )

    if problems:
        return EXIT_DRIFT, problems, len(rust_set)
    return EXIT_OK, [], len(rust_set)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__.splitlines()[0] if __doc__ else ""
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path(__file__).resolve().parents[1],
        help="検査対象の repo ルート (既定: 本 script の 1 つ上)",
    )
    args = parser.parse_args(argv)
    repo_root: Path = args.repo_root.resolve()

    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            reconfigure(encoding="utf-8")

    try:
        exit_code, problems, count = check_drift(repo_root)
    except GuardStructureError as exc:
        print(f"ERROR: 検査自体が壊れている: {exc}", file=sys.stderr)
        return EXIT_STRUCTURAL

    if exit_code == EXIT_DRIFT:
        print(
            "::error::Tauri command drift detected (3-way check). "
            f"Sync {_RUST_SRC_GLOB}, {_DOC_PATH}, and {_TS_BINDINGS_PATH} (issue #619 / PR 2-1b).",
            file=sys.stderr,
        )
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return EXIT_DRIFT

    print(
        f"OK: {count} tauri commands matched across Rust, doc, and TS bindings (name-level 3-way match)"
    )
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
