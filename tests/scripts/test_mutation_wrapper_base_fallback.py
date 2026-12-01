"""gui/scripts/mutation.mjs の差分基準フォールバック (#1168) の結合テスト.

squash merge で台帳 (`gui/mutation-baseline.json`) の `head` が履歴から消えると、
従来は `coverageOf()` の履歴検証が fail-closed で full run（約 44 分）に落としていた。
現在は「計測内容が現在の tree と一致していれば HEAD を基準に置き換える」ので、
`--plan` の `mode` が `incremental` になることを確認する。計測 commit 自体が手元から
消えている (`git gc`) 場合も同じ。

内容が変わっている場合は従来どおり `full` に落ちる（fail-closed の維持）ことも pin する。
台帳にある file の**削除は許容**する（消えた file に測る mutant はいない）が、**追加は不可**。
"""

from __future__ import annotations

import hashlib
import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
WRAPPER = REPO_ROOT / "gui" / "scripts" / "mutation.mjs"

# gui/scripts/mutation.mjs の TEXT_FILE と同じ allowlist (CRLF -> LF 正規化の対象)
TEXT_FILE = re.compile(r"\.(ts|tsx|js|jsx|mjs|cjs|json|css|html|md|txt|yml|yaml|svg)$")

# 台帳と同じ追跡対象（src 配下の全 file + 入力 file）
INPUT_FILES = ("mutator.accepted.json", "scripts/mutation.mjs")


def _run(args: list[str], cwd: Path) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        args,
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )


def _git(repo: Path, *args: str) -> str:
    user = ["-c", "user.email=test@example.com", "-c", "user.name=test"]
    return _run(["git", *user, *args], repo).stdout.strip()


def _digest(path: Path) -> str:
    raw = path.read_bytes()
    if TEXT_FILE.search(path.name):
        raw = raw.decode("utf-8").replace("\r\n", "\n").encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def _entries(gui: Path) -> list[dict[str, str]]:
    files = [p for p in (gui / "src").rglob("*") if p.is_file()]
    for name in INPUT_FILES:
        candidate = gui / name
        if candidate.is_file():
            files.append(candidate)
    entries = []
    for path in sorted(files):
        rel = path.relative_to(gui).as_posix()
        entries.append({"path": rel, "sha256": _digest(path)})
    return entries


def _write_state(gui: Path, head: str) -> None:
    """台帳と marker を、現在の tree を計測済みとして書く。"""
    entries = _entries(gui)
    sources = {
        "count": sum(1 for e in entries if e["path"].startswith("src/")),
        "hash": hashlib.sha256(
            "\n".join(e["sha256"] for e in entries).encode("utf-8")
        ).hexdigest(),
    }
    config = {
        # CONFIG_FILES (mutator.config.ts 等) を置いていないので空集合のハッシュ
        "hash": hashlib.sha256(b"").hexdigest()
    }
    baseline = {
        "schemaVersion": 2,
        "completedAt": "2026-11-28T00:00:00.000Z",
        "head": head,
        "mode": "incremental",
        "status": 0,
        "sources": sources,
        "config": config,
        "entries": entries,
        "fullRun": None,
        "carriedFrom": None,
    }
    (gui / "mutation-baseline.json").write_text(
        json.dumps(baseline, indent=2) + "\n", encoding="utf-8"
    )
    marker = {
        "version": 2,
        "completedAt": "2026-11-28T00:00:00.000Z",
        "head": head,
        "status": 0,
        "totals": {"mutants": len(entries)},
        "sources": sources,
        "config": config,
        "entries": entries,
    }
    state = gui / ".mutator"
    state.mkdir(exist_ok=True)
    (state / "full-run.json").write_text(
        json.dumps(marker, indent=2) + "\n", encoding="utf-8"
    )


def _plan(gui: Path, repo: Path) -> str:
    result = subprocess.run(
        ["node", str(gui / "scripts" / "mutation.mjs"), "--plan"],
        cwd=repo,
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return result.stderr


@pytest.fixture()
def gui(tmp_path: Path) -> Path:
    """wrapper + src 1 file だけの最小 repo を作り、計測 commit A の後に
    同じ tree を持つ orphan commit B に切り替えた状態を返す。"""
    if shutil.which("node") is None or shutil.which("git") is None:
        pytest.skip("node / git が必要")
    gui_dir = tmp_path / "gui"
    (gui_dir / "src").mkdir(parents=True)
    (gui_dir / "scripts").mkdir()
    shutil.copy(WRAPPER, gui_dir / "scripts" / "mutation.mjs")
    (gui_dir / "src" / "a.ts").write_text(
        "export const a = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(tmp_path, "init", "-b", "main")
    _git(tmp_path, "add", "-A")
    _git(tmp_path, "commit", "-m", "A")
    return gui_dir


def test_identical_tree_certifies_after_history_loss(gui: Path) -> None:
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    # squash merge 相当: 同じ tree だが A を親に持たない commit に切り替える
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    ancestor = subprocess.run(
        ["git", "merge-base", "--is-ancestor", measured, "HEAD"],
        cwd=repo,
        capture_output=True,
    )
    # 終了コード 1 = 「祖先ではない」
    assert ancestor.returncode == 1
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert "since=HEAD" in plan
    assert "squash merge" in plan


def test_changed_tree_still_falls_back_to_full(gui: Path) -> None:
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    # 計測後に内容が変わる (= 未計測の content がある)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "履歴にない" in plan


def test_in_history_base_is_used_as_is(gui: Path) -> None:
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    (gui / "src" / "b.ts").write_text(
        "export const b = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "B")
    plan = _plan(gui, repo)
    # 通常の差分 (計測 commit が履歴にある) は従来どおりその commit を基準にする
    assert "mode=incremental" in plan
    assert f"since={measured}" in plan


def test_missing_commit_object_certifies_when_tree_matches(gui: Path) -> None:
    """計測 commit が手元からも消えた (branch 削除 + `git gc`) 場合も同じ扱い。

    `git merge-base --is-ancestor <unknown> HEAD` は exit 128 (解決不能) になり、
    履歴判定は false ではなく null になる。ここで full に落ちると、squash merge 後に
    branch を消しただけでまた 40 分 run に戻ってしまう (#1168)。
    """
    repo = gui.parent
    unknown = "0" * 40
    _write_state(gui, unknown)
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert "since=HEAD" in plan
    assert "手元に無い" in plan


def test_added_source_still_falls_back_to_full(gui: Path) -> None:
    """台帳にない file が増えたら full（未計測の mutant が増えている）。"""
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    (gui / "src" / "b.ts").write_text(
        "export const b = 1;\n", encoding="utf-8", newline="\n"
    )
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "履歴にない" in plan


def test_single_changed_entry_among_unchanged_forces_full(gui: Path) -> None:
    """一致判定は「全件一致」(every) であり「どれか一致」(some) ではない。

    src の 1 file だけが変わっても、無関係な entry (`scripts/mutation.mjs` 等) が
    一致していることを根拠に差分扱いにしてはならない。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    # src の file だけ変える (wrapper / 入力 file は台帳と一致したまま)
    (gui / "src" / "a.ts").write_text(
        "export const a = 3;\n", encoding="utf-8", newline="\n"
    )
    plan = _plan(gui, repo)
    assert "mode=full" in plan


def test_deleted_source_is_tolerated(gui: Path) -> None:
    """削除は許容する (消えた file には測る mutant がいない)。

    台帳側にあって現在ない entry は一致判定の対象外。ここを「変更」と扱うと、
    デッドコード削除 PR のたびに full run が強制される。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    (gui / "src" / "a.ts").unlink()
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert "since=HEAD" in plan
