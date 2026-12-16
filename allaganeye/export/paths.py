"""長い Windows パスと表示用パスの共通ヘルパ。

書き出し・既存確認・sandbox 判定・ログのすべてで同じ変換を使う (ae-eval5 M1 /
ae-eval6 X2)。呼び出し側ごとに ``Path`` を直接触ると、書き込みは ``\\\\?\\`` 付きで
成功するのに確認だけ素のパスで失敗する、あるいはジャンクションをたどれない、と
いう食い違いが生まれる。

- :func:`os_path` -- 書き込み・stat・ディレクトリ操作に渡すパス。長い場合だけ
  ``\\\\?\\`` (UNC は ``\\\\?\\UNC\\``) を付ける。既に付いていればそのまま。
- :func:`resolve_for_check` -- 出力先チェック用の解決。``os_path`` と同じ変換の
  パスを ``resolve()`` してから接頭辞を外す。比較する両辺で同じ正規形になる。
- :func:`display_os_error` -- 利用者向けメッセージ用。OSError の repr に頼らず
  ``strerror`` と ``filename`` から組み立て、``\\\\?\\`` 接頭辞を除く。
- :func:`path_error_note` -- 出力フォルダ作成失敗に添える原因メモ (長すぎる /
  使えない文字)。WinError 123 は長さを見てから判定する。
"""

from __future__ import annotations

import os
from pathlib import Path


def _utf16_units(text: str) -> int:
    """Windows のパス長を数える単位 (UTF-16 code unit)。絵文字は 2 と数える。"""
    return len(text.encode("utf-16-le", errors="surrogatepass")) // 2


def os_path(path: Path) -> Path:
    r"""長い Windows パスを `\\?\` 付き絶対パスに変換する (ae-eval4 N7 / 判断点 4 (a))。

    短いパス / POSIX ではそのまま返す (テストの相対パスや通常の表示を変えない)。
    長さの判定は UTF-16 code unit で行う (ae-eval6 runner-02: 絵文字を多用した
    パスで code point 数だけ見ると 240 未満でも 260 単位を超える)。
    """
    if os.name != "nt":
        return path
    text = str(path)
    if text.startswith("\\\\?\\"):
        return path
    absolute = os.path.abspath(text)
    if _utf16_units(absolute) < 240:
        return path
    if absolute.startswith("\\\\"):
        return Path("\\\\?\\UNC\\" + absolute[2:])
    return Path("\\\\?\\" + absolute)


def strip_extended_prefix(path: Path) -> Path:
    r"""`\\?\` / `\\?\UNC\` 接頭辞を外した表示・比較用のパスを返す。"""
    text = str(path)
    if text.startswith("\\\\?\\UNC\\"):
        return Path("\\\\" + text[len("\\\\?\\UNC\\") :])
    if text.startswith("\\\\?\\"):
        return Path(text[len("\\\\?\\") :])
    return path


def resolve_for_check(path: Path) -> Path:
    """出力先チェック用に解決する (ae-eval6 X2 / M1)。

    書き込みと同じ :func:`os_path` 変換を経由してから ``resolve()`` する。素のパスで
    ``resolve()`` すると、260 文字超では Windows が解決に失敗して字句的な絶対パスへ
    フォールバックし、``-o`` の中のジャンクションをたどらない。その結果、
    containment / source 同一性の確認が素通りする。戻り値は接頭辞を外した形にして、
    短いパスから解決した値と比較できるようにする。
    """
    return strip_extended_prefix(os_path(path).resolve())


def display_os_error(exc: BaseException) -> str:
    r"""利用者向けメッセージに埋め込む OS エラー文字列 (`\\?\` を除く)。

    ``str(exc)`` はファイル名を repr で埋め込むため、バックスラッシュが二重に
    なった文字列を置換すると壊れたパス (``'\\\E:\\...'``) が残る
    (ae-eval7 gf7-01 / runner7-02)。``strerror`` と ``filename`` / ``filename2``
    から組み立て直し、パスだけを接頭辞なしの表示形にする。
    """
    if not isinstance(exc, OSError):
        return str(exc)

    def _clean(value: object) -> str | None:
        if isinstance(value, (str, os.PathLike)):
            raw = os.fspath(value)
            if isinstance(raw, bytes):
                raw = os.fsdecode(raw)
            return str(strip_extended_prefix(Path(raw)))
        return None

    head = exc.strerror or str(exc)
    winerror = getattr(exc, "winerror", None)
    if winerror is not None:
        head = f"[WinError {winerror}] {head}"
    elif exc.errno is not None:
        head = f"[Errno {exc.errno}] {head}"
    first = _clean(exc.filename)
    second = _clean(getattr(exc, "filename2", None))
    if first is not None and second is not None:
        return f"{head}: {first} -> {second}"
    if first is not None:
        return f"{head}: {first}"
    return head


def path_error_note(path: Path, exc: BaseException) -> str:
    """出力フォルダ作成 OSError に添える短い原因メモ (ae-eval7 runner7-03 / ADV-02)。

    WinError 206 / errno 36 は長さ超過。WinError 123 (ERROR_INVALID_NAME) は
    構文エラー全般なので、パスが実際に 260 UTF-16 単位以上あるときだけ長さ超過と
    みなし、短いパスなら使えない文字を含む旨にする。呼び出し側 3 コマンド
    (export / clips / minimap) で同じ判定を使う。
    """
    winerror = getattr(exc, "winerror", None)
    errno = getattr(exc, "errno", None)
    if winerror == 206 or errno in (36, 206):
        return " (path is too long; shorten the output directory path)"
    if winerror == 123:
        if os.name == "nt":
            absolute = os.path.abspath(str(path))
            if _utf16_units(absolute) >= 260:
                return " (path is too long; shorten the output directory path)"
        return " (path contains invalid characters for Windows file names)"
    return ""
