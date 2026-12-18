"""gui/scripts/mutation.mjs のモード判定・ゲート基準・fail-closed (#1168/#1179/#1203/#1204) の結合テスト.

wrapper が `--plan` と実実行で守る不変条件を pin する:
- squash merge / `git gc` で前回計測 commit が履歴から消えても、tree 一致なら HEAD、
  内容一致祖先 (`merge-base(HEAD, DEFAULT_SINCE)`) があればその祖先で差分モード + ゲートを使う。
- 前進した `origin/develop-*` へ rebase した場合は `mode=full` に落としつつ、
  `merge-base(HEAD, DEFAULT_SINCE)..HEAD`（自ブランチ変更分）を `--fail-on-survived` で
  ゲートしてから full pass を回す (#1204)。
- 台帳 / marker が既に存在するのにゲート基準が全く解決できない場合 (ref 未 fetch /
  `merge-base === HEAD` / 破損台帳) は fail-closed (exit 2) で停止し、
  `MUTATION_ALLOW_UNGATED=1` 明示時と本当の初回のみゲートなし certify を許可する (#1204)。
- `DEFAULT_SINCE` の最新 `origin/develop-*` 動的解決、`configChanged`、marker 欠如/破損、
  tip と merge-base の区別、`base === HEAD` ガードの未 pin 分岐を固定する (#1203)。
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
WRAPPER = REPO_ROOT / "gui" / "scripts" / "mutation.mjs"

# gui/scripts/mutation.mjs の TEXT_FILE / SEMVER_LIKE と同じ正規化定数
TEXT_FILE = re.compile(r"\.(ts|tsx|js|jsx|mjs|cjs|json|css|html|md|txt|yml|yaml|svg)$")
SEMVER_LIKE = re.compile(r"^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")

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


def _digest(path: Path, rel_path: str | None = None) -> str:
    raw = path.read_bytes()
    if TEXT_FILE.search(path.name):
        text = raw.decode("utf-8").replace("\r\n", "\n")
        if rel_path in ("package.json", "package-lock.json"):
            try:
                parsed = json.loads(text)
            except json.JSONDecodeError:
                parsed = None
            if isinstance(parsed, dict):
                if isinstance(parsed.get("version"), str) and SEMVER_LIKE.match(
                    parsed["version"]
                ):
                    parsed["version"] = "<semver>"
                if rel_path == "package-lock.json":
                    pkgs = parsed.get("packages")
                    if (
                        isinstance(pkgs, dict)
                        and isinstance(pkgs.get(""), dict)
                        and isinstance(pkgs[""].get("version"), str)
                        and SEMVER_LIKE.match(pkgs[""]["version"])
                    ):
                        pkgs[""]["version"] = "<semver>"
                raw = json.dumps(
                    parsed, separators=(",", ":"), ensure_ascii=False
                ).encode("utf-8")
            else:
                raw = text.encode("utf-8")
        else:
            raw = text.encode("utf-8")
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
        entries.append({"path": rel, "sha256": _digest(path, rel)})
    # CONFIG_FILES 相当の gui 外 path (`../schemas/...`) を再現する (#1179 round3 finding2)。
    # CONFIG_FILES (`metadata.schema.json`) とは別名にして config.hash を変えない
    # (存在するときだけ追加するので既存テストへの影響はない)。
    extra = gui.parent / "schemas" / "extra.json"
    if extra.is_file():
        entries.append(
            {
                "path": "../schemas/extra.json",
                "sha256": _digest(extra, "../schemas/extra.json"),
            }
        )
    return entries


def _write_state(gui: Path, head: str) -> None:
    """CONFIG_FILES を持たないテスト用の最小台帳と marker を、現在の tree を計測済みとして書く。

    `package.json` 等の `CONFIG_FILES` は `config.hash` に含まれないため、それらを含む
    テストでは本ヘルパーではなく `_init_package_manifests` のように実ラッパーへ台帳を書かせる。
    """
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


def _plan(
    gui: Path,
    repo: Path,
    env: dict[str, str] | None = None,
    args: list[str] | None = None,
) -> str:
    run_env = {**os.environ, **(env or {})}
    result = subprocess.run(
        ["node", str(gui / "scripts" / "mutation.mjs"), *(args or []), "--plan"],
        cwd=repo,
        check=True,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=run_env,
    )
    return result.stderr


def _run_wrapper(
    gui: Path,
    repo: Path,
    env: dict[str, str] | None = None,
    args: list[str] | None = None,
) -> subprocess.CompletedProcess[str]:
    """wrapper を --plan なしで実行し、exit code を観測する（例外にしない）。"""
    run_env = {**os.environ, **(env or {})}
    return subprocess.run(
        ["node", str(gui / "scripts" / "mutation.mjs"), *(args or [])],
        cwd=repo,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=run_env,
    )


def _fake_mutator(gui: Path, *, fail_on_gate: bool = True) -> None:
    """@mizchi/mutator の fake。起動ごとに argv を `.mutator/invocations.log` に残し、
    `--fail-on-survived` 付きなら fail_on_gate に従った exit、なければ exit 0。
    wrapper のゲート success/fail 両経路を mutator なしで検証する。"""
    pkg = gui / "node_modules" / "@mizchi" / "mutator"
    pkg.mkdir(parents=True, exist_ok=True)
    (pkg / "package.json").write_text(
        json.dumps({"name": "@mizchi/mutator", "version": "0.0.0", "main": "index.js"})
        + "\n",
        encoding="utf-8",
    )
    (pkg / "index.js").write_text("module.exports = {};\n", encoding="utf-8")
    gate_exit = 2 if fail_on_gate else 0
    (pkg / "cli.js").write_text(
        "const fs=require('fs');const path=require('path');\n"
        "const argv=process.argv.slice(2);\n"
        "const gate=argv.includes('--fail-on-survived');\n"
        "try{fs.mkdirSync('.mutator',{recursive:true});\n"
        "fs.appendFileSync(path.join('.mutator','invocations.log'),argv.join(' ')+'\\n');\n"
        "fs.writeFileSync(path.join('.mutator','snapshot.json'),"
        "JSON.stringify({rows:[['k',0,0,0,'Survived']]}));}catch(e){}\n"
        f"process.exit(gate?{gate_exit}:0);\n",
        encoding="utf-8",
    )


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


def test_squash_base_found_for_committed_changes(gui: Path) -> None:
    """#1179 案 A: squash 相当で計測 commit が履歴に無くても、内容が一致する祖先
    commit (squash commit) を `--since` の基準にして差分モード + ゲートで回す。

    文書どおり「変更を commit してから計測する」手順が、変更ソースのゲートを
    迂回して full に落ちないことを pin する。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    # squash 相当: 計測内容と同じ tree の orphan commit を develop の先頭にする
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)
    # 変更を commit 済み (文書どおりの手順)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert f"since={squash}" in plan
    assert '"--fail-on-survived"' in plan  # 変更ソースのゲート pass


def test_full_mode_gates_when_base_determinable(gui: Path) -> None:
    """#1179 案 B: MUTATION_FULL で全ソースを回す certify run でも、基準が決まれば
    変更ソースのゲート pass (`--since <base> --fail-on-survived`) を足す。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    (gui / "src" / "b.ts").write_text(
        "export const b = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    plan = _plan(gui, repo, env={"MUTATION_FULL": "1"})
    assert "mode=full" in plan
    assert f'"--since","{measured}"' in plan  # ゲート pass の基準
    assert '"--fail-on-survived"' in plan


def test_full_mode_without_base_records_reason(gui: Path) -> None:
    """#1179 案 B: 基準が決まらない certify run はゲートを掛けず、理由を 1 行出す。

    台帳も marker も無い初回相当。台帳を書く側なので certify=true のまま。
    """
    repo = gui.parent
    plan = _plan(gui, repo, env={"MUTATION_FULL": "1"})
    assert "mode=full" in plan
    # ゲートを掛けない理由の 1 行 (--plan の出力に含まれる)
    assert "ゲート" in plan
    assert "基準" in plan
    assert '"--fail-on-survived"' not in plan  # ゲート pass は無い


def test_squash_with_unmeasured_source_addition_falls_back_to_full(gui: Path) -> None:
    """#1179 (Codex P1): squash commit に台帳に無い source (未計測) が含まれていても、
    現在の変更 (a.ts) だけを差分にすると、その追加 source の mutant がゲート外になる。
    追加は「未計測の content」なので full に落とすこと (削除の許容は保つ)。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)  # ledger = {a.ts}
    _git(repo, "checkout", "--orphan", "squashed")
    # squash commit に台帳に無い b.ts を追加 (未計測 source)
    (gui / "src" / "b.ts").write_text(
        "export const b = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "squashed+added")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)
    # a.ts を変更して commit (差分は a.ts だけ)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    plan = _plan(gui, repo)
    assert "mode=full" in plan


def test_full_mode_uses_merge_base_gate_when_ancestor_adds_unmeasured_source(
    gui: Path,
) -> None:
    """#1179 / #1204: squash commit に台帳外の b.ts が追加され、その上で a.ts を変更したとき、
    差分モードへは昇格させず `mode=full` に落とし (b.ts を未計測スキップしない)、
    かつ full pass の前に `merge-base..HEAD` (自ブランチ変更分 a.ts) をゲートする。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)  # ledger = {a.ts}
    _git(repo, "checkout", "--orphan", "squashed")
    (gui / "src" / "b.ts").write_text(
        "export const b = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "squashed+added")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    # default run でも差分モードへ昇格させず full + merge-base ゲートになる
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert f"gate={squash}" in plan
    assert "gateSource=merge-base-fallback" in plan
    assert f'"--since","{squash}","--fail-on-survived"' in plan


def test_full_mode_with_ledger_but_no_base_blocks_fail_closed(gui: Path) -> None:
    """#1204: 台帳はあるが基準が決まらない full run (head が履歴に無く、
    DEFAULT_SINCE の ref も未 fetch) は fail-closed でゲート停止 (gate=blocked / exit 2)
    し、構造化理由 `ref_missing` と解除方法 (`MUTATION_ALLOW_UNGATED=1`) を出す。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    # 内容を変えて内容一致祖先も無効化し、origin ref も無い (DEFAULT_SINCE 解決不可)
    (gui / "src" / "a.ts").write_text(
        "export const a = 9;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    plan = _plan(gui, repo, env={"MUTATION_FULL": "1"})
    assert "mode=full" in plan
    assert "gate=blocked" in plan
    assert "reason=ref_missing" in plan
    assert "MUTATION_ALLOW_UNGATED=1" in plan
    assert '"--fail-on-survived"' not in plan

    # 実実行では mutator を呼ばず exit 2 で止まり、台帳も書き換えない
    _fake_mutator(gui, fail_on_gate=False)
    before = (gui / "mutation-baseline.json").read_bytes()
    result = _run_wrapper(gui, repo, env={"MUTATION_FULL": "1"})
    assert result.returncode == 2
    assert "MUTATION_ALLOW_UNGATED=1" in result.stderr
    assert not (gui / ".mutator" / "invocations.log").exists()
    assert (gui / "mutation-baseline.json").read_bytes() == before


def test_corrupt_ledger_entries_does_not_crash_full_mode(gui: Path) -> None:
    """#1179 round2 finding1 / #1204: entries が配列でない台帳 (head は実在の祖先) でも
    --full が TypeError で落ちない (shape guard)。既測定状態のため fail-closed (gate=blocked)
    になり、破損理由を出す。
    """
    repo = gui.parent
    a = _git(repo, "rev-parse", "HEAD")
    (gui / "mutation-baseline.json").write_text(
        json.dumps(
            {
                "schemaVersion": 2,
                "completedAt": "2026-12-09T00:00:00.000Z",
                "head": a,
                "mode": "incremental",
                "status": 0,
                "entries": {},
            }
        )
        + "\n",
        encoding="utf-8",
    )
    plan = _plan(gui, repo, env={"MUTATION_FULL": "1"})
    assert "mode=full" in plan
    assert "gate=blocked" in plan
    assert "reason=corrupt_ledger" in plan
    assert "ゲート" in plan and "基準" in plan


def test_full_mode_gate_failure_does_not_write_ledger(gui: Path) -> None:
    """#1179 round2 finding2: full モードでゲート pass が survivor (exit 2) で落ちたら、
    full pass を回さず台帳を書かない (安全側の核)。fake mutator で自動 test する。
    """
    repo = gui.parent
    _fake_mutator(gui)
    a = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, a)
    before = (gui / "mutation-baseline.json").read_bytes()
    result = _run_wrapper(gui, repo, env={"MUTATION_FULL": "1"})
    assert result.returncode == 2, result.stderr
    assert (gui / "mutation-baseline.json").read_bytes() == before  # 台帳不変


def test_full_mode_gate_success_updates_ledger_as_full(gui: Path) -> None:
    """#1179 round3 finding1: gate pass が通ったら full pass を回し、台帳を mode=full で
    更新する（成功側）。fake mutator が 2 回起動され、2 回目に --fail-on-survived
    が無いことを確認する（成功側が未駆動の穴を塞ぐ）。"""
    repo = gui.parent
    _fake_mutator(gui, fail_on_gate=False)
    a = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, a)
    result = _run_wrapper(gui, repo, env={"MUTATION_FULL": "1"})
    assert result.returncode == 0, result.stderr
    baseline = json.loads((gui / "mutation-baseline.json").read_text(encoding="utf-8"))
    assert baseline["mode"] == "full"
    inv = (
        (gui / ".mutator" / "invocations.log").read_text(encoding="utf-8").splitlines()
    )
    assert len(inv) == 2  # gate pass + full pass
    assert "--fail-on-survived" in inv[0]
    assert "--fail-on-survived" not in inv[1]
    assert "--since" not in inv[1]  # 2 pass 目は full (--since 無し) でなければならない


def test_full_mode_with_reporter_does_not_write_ledger(gui: Path) -> None:
    """#1179 round4 finding1: full モード + --reporter は 1 pass・非 certify。
    reporter 経路の回帰はゲート迂回の静かな再発になるため pin する。"""
    repo = gui.parent
    _fake_mutator(gui, fail_on_gate=False)
    a = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, a)
    before = (gui / "mutation-baseline.json").read_bytes()
    result = _run_wrapper(
        gui, repo, env={"MUTATION_FULL": "1"}, args=["--reporter", "agent"]
    )
    assert result.returncode == 0, result.stderr
    assert (gui / "mutation-baseline.json").read_bytes() == before  # 台帳不変
    inv = (
        (gui / ".mutator" / "invocations.log").read_text(encoding="utf-8").splitlines()
    )
    assert len(inv) == 1  # 1 pass
    assert "--fail-on-survived" not in inv[0]


def test_squash_base_with_parent_relative_entry(gui: Path) -> None:
    """#1179 round3 finding2: 台帳 entries に `../schemas/...` のような root 外 path が
    あっても squash 祖先の内容一致が成立する（repoTrackedPath の `..` 畳み込み）。
    実台帳はこの entry を持つため、この分岐が壊れると squash 後のゲートが
    "ゲートなし full" に silent 降格する。"""
    repo = gui.parent
    (repo / "schemas").mkdir()
    (repo / "schemas" / "extra.json").write_text('{"x":1}\n', encoding="utf-8")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "schema")
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)  # entries に ../schemas/extra.json を含む
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert f"since={squash}" in plan
    assert '"--fail-on-survived"' in plan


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


# #1178: informational (subcommand / help / version) の pass-through

_SUBCOMMAND_CASES = [
    pytest.param(["accept", "src/a.ts:1:1", "--reason", "probe"], id="accept"),
    pytest.param(["select-tests"], id="select-tests"),
    pytest.param(["init-skill"], id="init-skill"),
    pytest.param(["--help"], id="help"),
    pytest.param(["--version"], id="version"),
]


@pytest.mark.parametrize("args", _SUBCOMMAND_CASES)
@pytest.mark.parametrize("env", [None, {"MUTATION_FULL": "1"}], ids=["diff", "full"])
def test_informational_passes_through_without_managed_flags(
    gui: Path, args: list[str], env: dict[str, str] | None
) -> None:
    """#1178: accept / select-tests / init-skill / --help / --version は
    managed flag (`--since <base> --fail-on-survived`) を付けず `runs=[[]]` で 1 回渡す。

    wrapper は subcommand を argv の先頭に置く必要がある (上流 0.4.x は
    `process.argv[2]` でしか subcommand を判定しない)。差分モードで managed flag を
    前置すると subcommand が届かず exit 1 になっていた。full / 差分の両モードで
    同じ `runs=[[]]` になることを pin する。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    # 差分モードを選ばせる (marker と台帳に計測済みの tree を書く)
    _write_state(gui, measured)
    plan = _plan(gui, repo, env=env, args=args)
    assert "runs=[[]]" in plan
    # informational は certify しない (ゲートを通らない run で台帳を書く迂回を塞ぐ)
    assert "certify=false" in plan
    if env is None:
        # 差分モードが実際に選ばれていること (--plan の pin が空洞化しないように)
        assert "mode=incremental" in plan


def test_accept_via_wrapper_passes_through_and_keeps_ledger_marker(gui: Path) -> None:
    """#1178 (受け入れ条件 1): 差分モードでも wrapper 経由の accept は mutator に
    `accept` を先頭で渡し (managed flag を前置しない)、台帳と marker を書かない。

    `--plan` 出力の substring だけでなく、実際の spawn の argv と書込の有無を pin する。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _fake_mutator(gui)
    ledger_before = (gui / "mutation-baseline.json").read_bytes()
    marker_before = (gui / ".mutator" / "full-run.json").read_bytes()
    result = _run_wrapper(
        gui, repo, args=["accept", "src/a.ts:1:1", "--reason", "probe"]
    )
    assert result.returncode == 0, result.stderr
    log = (gui / ".mutator" / "invocations.log").read_text(encoding="utf-8")
    lines = [line for line in log.splitlines() if line]
    assert len(lines) == 1  # informational は 1 回だけ渡す
    assert lines[0].startswith("accept ")
    assert "--since" not in lines[0]
    assert "--fail-on-survived" not in lines[0]
    assert (gui / "mutation-baseline.json").read_bytes() == ledger_before
    assert (gui / ".mutator" / "full-run.json").read_bytes() == marker_before


# #1204: rebase 時のゲートフォールバック & fail-closed / MUTATION_ALLOW_UNGATED=1


def test_rebase_onto_advanced_develop_gates_branch_changes_before_full(
    gui: Path,
) -> None:
    """#1204: 計測済みブランチを前進した origin/develop-* へ rebase してソースを変えた場合、
    mode=full に落ちつつ merge-base(HEAD, DEFAULT_SINCE)..HEAD をゲートしてから full pass を回す。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)

    # develop が他 PR で前進し、その先端へ rebase した状態を作る
    _git(repo, "checkout", "--orphan", "advanced-develop")
    (gui / "src" / "other.ts").write_text(
        "export const other = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "develop advanced")
    develop_tip = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", develop_tip)

    # rebase 後、自ブランチで a.ts を変更して commit
    (gui / "src" / "a.ts").write_text(
        "export const a = 42;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "branch edit after rebase")

    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert f"gate={develop_tip}" in plan
    assert "gateSource=merge-base-fallback" in plan
    assert f'"--since","{develop_tip}","--fail-on-survived"' in plan

    # ゲート pass が survivor で落ちたら full pass を回さず台帳も書かない
    _fake_mutator(gui, fail_on_gate=True)
    before = (gui / "mutation-baseline.json").read_bytes()
    failed = _run_wrapper(gui, repo)
    assert failed.returncode == 2
    assert (gui / "mutation-baseline.json").read_bytes() == before
    inv_fail = (
        (gui / ".mutator" / "invocations.log").read_text(encoding="utf-8").splitlines()
    )
    assert len(inv_fail) == 1
    assert "--fail-on-survived" in inv_fail[0]

    # ゲート pass が通れば full pass を回し、台帳の gate メタに記録する
    (gui / ".mutator" / "invocations.log").unlink()
    _fake_mutator(gui, fail_on_gate=False)
    passed = _run_wrapper(gui, repo)
    assert passed.returncode == 0, passed.stderr
    baseline = json.loads((gui / "mutation-baseline.json").read_text(encoding="utf-8"))
    assert baseline["mode"] == "full"
    assert baseline["gate"]["applied"] is True
    assert baseline["gate"]["base"] == develop_tip
    assert baseline["gate"]["source"] == "merge-base-fallback"
    assert isinstance(baseline["gate"]["notice"], str) and baseline["gate"]["notice"]
    assert baseline["gate"]["skippedReason"] is None


def test_allow_ungated_override_permits_certify_and_records_gate_metadata(
    gui: Path,
) -> None:
    """#1204: 既測定状態で基準が解決不能でも MUTATION_ALLOW_UNGATED=1 なら明示解除で
    certify を許可し、台帳 gate メタと --status にゲートなし記録を残す。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    (gui / "src" / "a.ts").write_text(
        "export const a = 99;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "change")

    env = {"MUTATION_FULL": "1", "MUTATION_ALLOW_UNGATED": "1"}
    plan = _plan(gui, repo, env=env)
    assert "mode=full" in plan
    assert "gate=none" in plan
    assert "certify=true" in plan
    assert "reason=ref_missing" in plan

    _fake_mutator(gui, fail_on_gate=False)
    res = _run_wrapper(gui, repo, env=env)
    assert res.returncode == 0, res.stderr
    baseline = json.loads((gui / "mutation-baseline.json").read_text(encoding="utf-8"))
    assert baseline["gate"]["applied"] is False
    assert baseline["gate"]["base"] is None
    assert baseline["gate"]["skippedReason"] is not None

    status = _run_wrapper(gui, repo, args=["--status"])
    assert status.returncode == 0
    assert "FRESH" in status.stderr
    assert "ゲートなし" in status.stderr


def test_truly_initial_run_without_state_certifies_and_records_initial_gate_meta(
    gui: Path,
) -> None:
    """#1204: 台帳も marker も無い本当の初回は MUTATION_ALLOW_UNGATED 無しで certify できる。"""
    repo = gui.parent
    _fake_mutator(gui, fail_on_gate=False)
    res = _run_wrapper(gui, repo)
    assert res.returncode == 0, res.stderr
    baseline = json.loads((gui / "mutation-baseline.json").read_text(encoding="utf-8"))
    assert baseline["mode"] == "full"
    assert baseline["gate"]["applied"] is False
    assert baseline["gate"]["base"] is None
    assert "初回" in baseline["gate"]["skippedReason"]


# #1203 項目 1 / 2 / 3: 未 pin 4 分岐 + 理由構造化 + DEFAULT_SINCE 動的解決


def test_config_changed_forces_full_mode(gui: Path) -> None:
    """#1203 項目 1: CONFIG_FILES (mutator.config.ts) が変わったら mode=full になる。"""
    repo = gui.parent
    cfg = gui / "mutator.config.ts"
    cfg.write_text("export default { v: 1 };\n", encoding="utf-8", newline="\n")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "add config")
    # まず wrapper 実実行で config.hash 付きの正規台帳・marker を書く
    _fake_mutator(gui, fail_on_gate=False)
    init_res = _run_wrapper(gui, repo)
    assert init_res.returncode == 0, init_res.stderr
    measured = _git(repo, "rev-parse", "HEAD")

    # config を 1 行変更して commit -> configChanged で full、ただし履歴ありなのでゲート付き
    cfg.write_text("export default { v: 2 };\n", encoding="utf-8", newline="\n")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "edit config")
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "設定" in plan
    assert f"gate={measured}" in plan
    assert '"--fail-on-survived"' in plan


def test_missing_marker_forces_full_mode_in_default_run(gui: Path) -> None:
    """#1203 項目 1: 台帳があっても marker (.mutator/full-run.json) が無ければ default 実行は full。"""
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    (gui / ".mutator" / "full-run.json").unlink()
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert f"gate={measured}" in plan


def test_corrupt_marker_forces_full_mode_in_default_run(gui: Path) -> None:
    """#1203 項目 1: marker が壊れている / 旧形式なら default 実行は full になる。"""
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    (gui / ".mutator" / "full-run.json").write_text("{broken json", encoding="utf-8")
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "壊れている" in plan


def test_default_since_tip_ahead_of_merge_base_uses_merge_base(gui: Path) -> None:
    """#1203 項目 1: DEFAULT_SINCE の tip が分岐点より先行していても、
    tip ではなく merge-base(HEAD, DEFAULT_SINCE) (squash commit) を基準に採用する。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)

    # squash commit (台帳内容と一致)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    squash = _git(repo, "rev-parse", "HEAD")

    # develop 側が squash の先に 1 commit 前進する (別ブランチで tip を進める)
    _git(repo, "checkout", "-b", "develop-tip")
    (gui / "src" / "other.ts").write_text(
        "export const other = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "develop moved ahead")
    tip = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", tip)

    # 作業ブランチは squash から分岐して a.ts を編集
    _git(repo, "checkout", "-b", "feature", squash)
    _write_state(gui, measured)
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "gui/src/a.ts")
    _git(repo, "commit", "-m", "feature change")

    assert squash != tip
    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert f"since={squash}" in plan
    assert tip not in plan


def test_base_equals_head_guard_blocks_before_first_commit(gui: Path) -> None:
    """#1203 項目 1 / 2: merge-base(HEAD, DEFAULT_SINCE) === HEAD のとき
    HEAD 自身を祖先基準として誤採用せず、reason=base_equals_head で full + fail-closed になる。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)
    _git(repo, "checkout", "--orphan", "squashed")
    _git(repo, "commit", "-m", "squashed")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)
    # 最初の commit 前に未コミット編集のみ -> HEAD == squash (merge-base == HEAD)
    (gui / "src" / "a.ts").write_text(
        "export const a = 7;\n", encoding="utf-8", newline="\n"
    )
    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "gate=blocked" in plan
    assert "reason=base_equals_head" in plan


def test_dynamic_default_since_picks_latest_develop_and_supports_override(
    gui: Path,
) -> None:
    """#1203 項目 3: origin/develop-* が複数あるときは semver 最新を自動選択し、
    MUTATION_BASE_REF で明示上書きできる。
    """
    repo = gui.parent
    measured = _git(repo, "rev-parse", "HEAD")
    _write_state(gui, measured)

    # 旧 develop-0.4.0 (不一致内容)
    _git(repo, "checkout", "--orphan", "old-dev")
    (gui / "src" / "a.ts").write_text(
        "export const a = 999;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "old dev")
    old_dev = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", old_dev)

    # 新 develop-0.5.0 (台帳内容と一致する squash commit)
    _git(repo, "checkout", "--orphan", "new-dev")
    (gui / "src" / "a.ts").write_text(
        "export const a = 1;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "new dev 0.5.0")
    new_dev = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.5.0", new_dev)

    # develop-0.5.0 から分岐して変更を commit
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "feature on 0.5.0")

    # 自動解決は origin/develop-0.5.0 を見つけて incremental になる
    plan_auto = _plan(gui, repo)
    assert "mode=incremental" in plan_auto
    assert f"since={new_dev}" in plan_auto

    # MUTATION_BASE_REF=origin/develop-0.4.0 で上書きすると old-dev は存在するが共通祖先不在 -> no_common_ancestor
    plan_override = _plan(gui, repo, env={"MUTATION_BASE_REF": "origin/develop-0.4.0"})
    assert "mode=full" in plan_override
    assert "gate=blocked" in plan_override
    assert "reason=no_common_ancestor" in plan_override
    assert "origin/develop-0.4.0" in plan_override


def _init_package_manifests(gui: Path, *, version: str = "0.3.2") -> str:
    """package.json / package-lock.json を配置して wrapper で初期認証し、計測 commit を返す。"""
    repo = gui.parent
    (gui / "package.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": version,
                "dependencies": {"react": "19.0.0"},
                "devDependencies": {"vitest": "5.1.1"},
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    (gui / "package-lock.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": version,
                "lockfileVersion": 3,
                "packages": {
                    "": {
                        "name": "allaganeye-gui",
                        "version": version,
                        "dependencies": {"react": "19.0.0"},
                        "devDependencies": {"vitest": "5.1.1"},
                    }
                },
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    _git(repo, "add", "-A")
    _git(repo, "commit", "-m", "add package manifests")
    _fake_mutator(gui, fail_on_gate=False)
    init_res = _run_wrapper(gui, repo)
    assert init_res.returncode == 0, init_res.stderr
    return _git(repo, "rev-parse", "HEAD")


def test_package_version_semver_bump_preserves_fresh_and_incremental(gui: Path) -> None:
    """package.json / package-lock.json の SemVer version 更新だけでは FRESH と incremental を維持する。"""
    repo = gui.parent
    _init_package_manifests(gui, version="0.3.2")

    (gui / "package.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "0.4.0",
                "dependencies": {"react": "19.0.0"},
                "devDependencies": {"vitest": "5.1.1"},
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    (gui / "package-lock.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "0.4.0",
                "lockfileVersion": 3,
                "packages": {
                    "": {
                        "name": "allaganeye-gui",
                        "version": "0.4.0",
                        "dependencies": {"react": "19.0.0"},
                        "devDependencies": {"vitest": "5.1.1"},
                    }
                },
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    _git(repo, "add", "gui/package.json", "gui/package-lock.json")
    _git(repo, "commit", "-m", "bump version to 0.4.0")

    status = _run_wrapper(gui, repo, args=["--status"])
    assert status.returncode == 0, status.stderr
    assert "FRESH" in status.stderr

    plan = _plan(gui, repo)
    assert "mode=incremental" in plan


def test_package_dependencies_change_forces_full_mode(gui: Path) -> None:
    """package.json の dependencies / overrides 等が変わったら STALE かつ mode=full になる。"""
    repo = gui.parent
    measured = _init_package_manifests(gui, version="0.3.2")

    (gui / "package.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "0.3.2",
                "dependencies": {"react": "19.1.0"},
                "devDependencies": {"vitest": "5.1.1"},
                "overrides": {"minimatch": "11.0.10"},
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    _git(repo, "add", "gui/package.json")
    _git(repo, "commit", "-m", "update dependency")

    status = _run_wrapper(gui, repo, args=["--status"])
    assert status.returncode == 1
    assert "STALE" in status.stderr

    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "設定" in plan
    assert f"gate={measured}" in plan


@pytest.mark.parametrize(
    "payload",
    [
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "",
                "dependencies": {"react": "19.0.0"},
                "devDependencies": {"vitest": "5.1.1"},
            },
            indent=2,
        )
        + "\n",
        json.dumps(
            {
                "name": "allaganeye-gui",
                "dependencies": {"react": "19.0.0"},
                "devDependencies": {"vitest": "5.1.1"},
            },
            indent=2,
        )
        + "\n",
        '{"name": "allaganeye-gui", "version": \n',
    ],
    ids=["empty-version", "missing-version", "invalid-json"],
)
def test_package_non_semver_or_invalid_json_forces_full_mode(
    gui: Path, payload: str
) -> None:
    """空文字・キー削除・不正 JSON のときは正規化せず STALE かつ mode=full に倒す。"""
    repo = gui.parent
    _init_package_manifests(gui, version="0.3.2")

    (gui / "package.json").write_text(payload, encoding="utf-8", newline="\n")
    _git(repo, "add", "gui/package.json")
    _git(repo, "commit", "-m", "break package version")

    status = _run_wrapper(gui, repo, args=["--status"])
    assert status.returncode == 1
    assert "STALE" in status.stderr

    plan = _plan(gui, repo)
    assert "mode=full" in plan
    assert "設定" in plan


def test_package_version_semver_bump_works_in_commit_content_matches(
    gui: Path,
) -> None:
    """squash merge 後の commitContentMatches() でも SemVer version 変更が一致して incremental を維持する。"""
    repo = gui.parent
    _init_package_manifests(gui, version="0.3.2")
    saved_baseline = (gui / "mutation-baseline.json").read_text(encoding="utf-8")
    saved_marker = (gui / ".mutator" / "full-run.json").read_text(encoding="utf-8")

    # squash merge 相当の別履歴で version だけが 0.4.0 に変わった commit を作る
    _git(repo, "checkout", "--orphan", "squashed-040")
    (gui / "package.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "0.4.0",
                "dependencies": {"react": "19.0.0"},
                "devDependencies": {"vitest": "5.1.1"},
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    (gui / "package-lock.json").write_text(
        json.dumps(
            {
                "name": "allaganeye-gui",
                "version": "0.4.0",
                "lockfileVersion": 3,
                "packages": {
                    "": {
                        "name": "allaganeye-gui",
                        "version": "0.4.0",
                        "dependencies": {"react": "19.0.0"},
                        "devDependencies": {"vitest": "5.1.1"},
                    }
                },
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    _git(
        repo,
        "add",
        "gui/src/a.ts",
        "gui/scripts/mutation.mjs",
        "gui/package.json",
        "gui/package-lock.json",
    )
    _git(repo, "commit", "-m", "squashed with 0.4.0")
    squash = _git(repo, "rev-parse", "HEAD")
    _git(repo, "update-ref", "refs/remotes/origin/develop-0.4.0", squash)

    # 台帳と marker は 0.3.2 計測時の内容を保持したまま、src/a.ts に変更を commit する
    (gui / "mutation-baseline.json").write_text(saved_baseline, encoding="utf-8")
    (gui / ".mutator").mkdir(exist_ok=True)
    (gui / ".mutator" / "full-run.json").write_text(saved_marker, encoding="utf-8")
    (gui / "src" / "a.ts").write_text(
        "export const a = 2;\n", encoding="utf-8", newline="\n"
    )
    _git(repo, "add", "gui/src/a.ts")
    _git(repo, "commit", "-m", "feature change")

    plan = _plan(gui, repo)
    assert "mode=incremental" in plan
    assert f"since={squash}" in plan


def test_package_manifest_digest_matches_wrapper_baseline(gui: Path) -> None:
    """テスト補助 _digest() が package.json / package-lock.json についてラッパーの計算結果と一致する。"""
    _init_package_manifests(gui, version="0.3.2")
    baseline = json.loads((gui / "mutation-baseline.json").read_text(encoding="utf-8"))
    by_path = {entry["path"]: entry["sha256"] for entry in baseline["entries"]}
    assert by_path["package.json"] == _digest(gui / "package.json", "package.json")
    assert by_path["package-lock.json"] == _digest(
        gui / "package-lock.json", "package-lock.json"
    )
