#!/usr/bin/env python3
"""repo root 直下の想定外ドットファイル・作業用スクリプト混入を検出する (#1111)。

`.github/workflows/ci.yml` の `python` job (`Check root dotfiles and scripts`) から
引数なしで呼ばれる。標準ライブラリのみを使う。

    python scripts/check_root_dotfiles.py [--repo-root DIR]

検査内容 (`git ls-files -z` で取得した追跡対象のうち repo root 直下のファイル):

1. basename が `.` 始まりのファイル:
   `ALLOWED_ROOT_DOTFILES` に含まれないファイルがあれば exit 1。
   `.github/` / `.agents/` 等のサブディレクトリ配下は対象外（root 直下のファイルのみ）。
2. 拡張子が作業用スクリプト系 (`BANNED_ROOT_SCRIPT_EXTS`: `.py`, `.sh`, `.ps1`,
   `.mjs`, `.js`) のファイル:
   repo root 直下に置くことを禁止し exit 1（恒久スクリプトは `scripts/` 配下へ置く）。

allowlist 追加ルール:

- `ALLOWED_ROOT_DOTFILES` は `{ファイル名: 理由}` の辞書として管理する。
- 新しい root ドットファイルを許可するときは、**必ず用途・必要性の理由を値に書く**
  （空文字の理由は構造エラー exit 2 になる）。理由のない追加はレビューで差し戻す。

exit code:

* 0 -- 違反なし
* 1 -- 未許可の root ドットファイルまたは root 直下スクリプトを検出
* 2 -- 構造エラー (`--repo-root` 不正 / 非 git 管理 / tracked 0 件 / allowlist 定義不備)
"""

from __future__ import annotations

import argparse
import io
import subprocess
import sys
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from pathlib import Path

# repo root 直下で追跡を許可するドットファイルと、許可する理由 (正)。
# PR #1239 で `.shellcheckignore` は削除済みのため現行は 3 件のみ。
ALLOWED_ROOT_DOTFILES: dict[str, str] = {
    ".gitattributes": "Git の改行コード・バイナリ属性定義",
    ".gitignore": "Git の追跡除外パターン定義",
    ".markdownlint-cli2.yaml": "markdownlint-cli2 の設定ファイル",
}

# repo root 直下での追跡を禁止するスクリプト拡張子 (小文字正規化)。
BANNED_ROOT_SCRIPT_EXTS: frozenset[str] = frozenset(
    {".py", ".sh", ".ps1", ".mjs", ".js"}
)


class GuardStructureError(Exception):
    """ガードの前提条件や入力構造が壊れている（exit 2）。"""


@dataclass(frozen=True)
class Violation:
    """検出された 1 件の違反。"""

    path: str
    reason: str


def _reconfigure_utf8() -> None:
    """Windows cp932 環境でも安全に診断を出力できるよう UTF-8 へ切り替える。"""
    for stream in (sys.stdout, sys.stderr):
        if isinstance(stream, io.TextIOWrapper):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except (AttributeError, ValueError):
                pass


def validate_allowlist(allowlist: Mapping[str, str]) -> None:
    """allowlist の各エントリが妥当な dotfile 名と非空理由を持つことを検証する。"""
    for name, reason in allowlist.items():
        if "/" in name or "\\" in name or not name.startswith("."):
            raise GuardStructureError(
                f"invalid allowlist entry {name!r}: must be a root-level dotfile"
            )
        if not isinstance(reason, str) or not reason.strip():
            raise GuardStructureError(
                f"allowlist entry {name!r} must include a non-empty reason"
            )


def list_tracked_files(repo_root: Path) -> list[str]:
    """`git ls-files -z` で追跡済み（staged 含む）ファイルの相対パス一覧を返す。"""
    if not repo_root.exists() or not repo_root.is_dir():
        raise GuardStructureError(f"repo root does not exist: {repo_root}")

    try:
        proc = subprocess.run(
            ["git", "ls-files", "-z"],
            cwd=repo_root,
            capture_output=True,
            check=False,
        )
    except OSError as exc:
        raise GuardStructureError(f"failed to invoke git: {exc}") from exc

    if proc.returncode != 0:
        stderr = proc.stderr.decode("utf-8", errors="replace").strip()
        raise GuardStructureError(
            f"git ls-files failed (exit {proc.returncode}): {stderr or 'not a git repository'}"
        )

    decoded = proc.stdout.decode("utf-8", errors="surrogateescape")
    tracked = [entry for entry in decoded.split("\0") if entry]
    if not tracked:
        raise GuardStructureError("git ls-files returned zero tracked files")
    return tracked


def find_violations(
    tracked_files: Iterable[str],
    *,
    allowlist: Mapping[str, str] = ALLOWED_ROOT_DOTFILES,
    banned_script_exts: frozenset[str] = BANNED_ROOT_SCRIPT_EXTS,
) -> list[Violation]:
    """追跡ファイル一覧から repo root 直下の違反を抽出する。"""
    validate_allowlist(allowlist)

    violations: list[Violation] = []
    seen: set[str] = set()
    for rel_path in tracked_files:
        # サブディレクトリ配下 (.github/, .agents/, scripts/ 等) は対象外。
        if "/" in rel_path or "\\" in rel_path or rel_path in seen:
            continue
        seen.add(rel_path)

        is_unexpected_dotfile = rel_path.startswith(".") and rel_path not in allowlist
        suffix = Path(rel_path).suffix.lower()
        is_banned_script = suffix in banned_script_exts

        if is_unexpected_dotfile and is_banned_script:
            violations.append(
                Violation(
                    path=rel_path,
                    reason=(
                        "unexpected root dotfile (not in ALLOWED_ROOT_DOTFILES) "
                        f"and banned root script extension ({suffix})"
                    ),
                )
            )
        elif is_unexpected_dotfile:
            violations.append(
                Violation(
                    path=rel_path,
                    reason="unexpected root dotfile (not in ALLOWED_ROOT_DOTFILES)",
                )
            )
        elif is_banned_script:
            violations.append(
                Violation(
                    path=rel_path,
                    reason=(
                        f"banned root script extension ({suffix}); "
                        "place permanent scripts under scripts/"
                    ),
                )
            )

    return sorted(violations, key=lambda v: v.path)


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Check tracked root-level dotfiles and scripts (#1111)."
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path(__file__).resolve().parents[1],
        help="Target git repository root (default: repository root of this script).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    _reconfigure_utf8()
    args = _parse_args(argv)

    try:
        validate_allowlist(ALLOWED_ROOT_DOTFILES)
        tracked = list_tracked_files(args.repo_root)
        violations = find_violations(tracked)
    except GuardStructureError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 2

    if violations:
        print(
            f"FAIL: unexpected root dotfile(s) or script(s) detected "
            f"({len(violations)} violation(s)):",
            file=sys.stderr,
        )
        for v in violations:
            print(f"  - {v.path}: {v.reason}", file=sys.stderr)
        print(
            "Hint: move scratch scripts to an OS temp directory and remove them "
            "from git index (`git rm`), place permanent scripts under `scripts/`, "
            "or document a justified root dotfile in ALLOWED_ROOT_DOTFILES.",
            file=sys.stderr,
        )
        return 1

    allowed_present = sorted(
        p for p in tracked if "/" not in p and p in ALLOWED_ROOT_DOTFILES
    )
    print(
        f"OK: root dotfiles and scripts check passed "
        f"({len(allowed_present)} allowed root dotfile(s), 0 violations)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
