#!/usr/bin/env python3
"""宣言カタログ (`docs/declaration-catalog.md`) の自己整合を検査する。

`docs/coding-conventions.md` §ドキュメント SSoT 規約 が定める「正 1 箇所 +
複製 spot」の台帳が、実 tree と食い違っていないかを検査する。台帳そのものが
腐ると「登録したのに誰も見ていない」= no-op になるため、本 script は
**台帳の各セルが実在するか** と **active と宣言した gate が実装済みか** を見る。

    python scripts/check_declarations.py [--repo-root DIR] [--catalog PATH]

exit code:

* 0 -- 台帳が自己整合
* 1 -- 台帳と実 tree が食い違う (SSoT / mirror / gate の解決失敗)
* 2 -- 構造エラー (header 不在 / 走査 0 行 / セル数不一致)

1 と 2 を分けるのは `scripts/check_version_consistency.py` と同じ理由による。
台帳の行を 1 つ消しても本 script は 0 を返す (行の削除は「未登録クラス」であって
drift ではない) ため、**id 集合は `tests/scripts/test_check_declarations.py` が pin する**。
片方だけでは「台帳の腐り」と「クラスの消失」を区別できない。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections.abc import Callable
from pathlib import Path

COLUMNS = ["id", "事実", "SSoT", "複製 spot", "mode", "gate", "status"]
MODES = {"generated", "checked", "runtime-extract", "prose-only"}
ID_RE = re.compile(r"^[a-z0-9]+(-[a-z0-9]+)*$")
STATUS_RE = re.compile(r"^(active|planned:[0-9]+)$")
GATE_RE = re.compile(
    r"^(none|ci:[^:]+(?::.+)?|script:([^:]+)::([A-Za-z_][A-Za-z0-9_]*))$"
)

# `script:` gate の実体。catalog の gate 名と 1:1 で登録する。
# 名前だけ合っていて実体が無い状態を compile 時に気づけるよう、登録は明示的に行う。
_GATES: dict[str, Callable[[Path], list[str]]] = {}

_BUILTIN_OPTIONS = {"--help", "--install-completion", "--show-completion"}
_LINE_REF_RE = re.compile(r"`([A-Za-z0-9_./-]+\.(?:py|md|sh|ts|tsx|yml|rs)):\d+")
# 記入例 (`path/to/file.py:123`) は実在参照ではないので対象外。
_LINE_REF_PLACEHOLDERS = ("path/to/",)
_LINE_REF_DOC_GLOBS = (
    "AGENTS.md",
    "docs/*.md",
    ".agents/skills/*/SKILL.md",
)
_EXIT_CODES_HEADING = "Exit Codes"
_REQUIRED_CHECKS_HEADING = "ブランチ保護と required status checks"
# パス参照として検査するのは「repo の既知の root で始まる」token のみ。
# `output/...` (実行時生成物) / `src/...` (GUI 内の相対例) は対象外。
# `.claude` は廃止済みだが、living doc へ誤って再混入した path を broken として
# 検出できるよう root 集合に残す (#1236)。
_KNOWN_ROOTS = {
    "allaganeye",
    "docs",
    "gui",
    "scripts",
    "tests",
    "schemas",
    "plans",
    ".agents",
    ".claude",
    ".github",
}
# doc は root 相対 / `allaganeye/` 相対 / `gui/src-tauri/` 相対などの形で書かれる。
_PATH_BASES = (
    "",
    "allaganeye/",
    "gui/",
    "gui/src-tauri/",
    ".agents/skills/",
    "docs/superpowers/",
    "docs/",
)
# 実在しないことが正しい参照 (gitignore される設定ファイル等)。現状は空。
_PATH_ALLOWLIST: tuple[str, ...] = ()
_PATH_TOKEN_RE = re.compile(
    r"`([A-Za-z0-9_.\-/]+\.(?:py|md|sh|ts|tsx|json|yml|yaml|toml|css|js|mjs|ps1|rs))`"
)


class StructureError(Exception):
    """台帳そのものを読めない状態 (drift ではない)。"""


def parse_catalog(path: Path) -> list[dict[str, str]]:
    if not path.is_file():
        raise StructureError(f"catalog not found: {path}")
    rows: list[dict[str, str]] = []
    header_seen = False
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line.startswith("|"):
            continue
        cells = [c.strip() for c in line.strip("|").split("|")]
        if not header_seen:
            if cells == COLUMNS:
                header_seen = True
            continue
        if all(set(c) <= set("-: ") for c in cells):
            continue
        if len(cells) != len(COLUMNS):
            raise StructureError(
                f"line {lineno}: expected {len(COLUMNS)} cells, got {len(cells)}"
            )
        rows.append(dict(zip(COLUMNS, cells, strict=True)))
    if not header_seen:
        raise StructureError("table header not found")
    if not rows:
        raise StructureError("scan produced zero rows (checker is broken)")
    return rows


def _job_block(text: str, job: str) -> str | None:
    """workflow の text から job の block を切り出す (見つからなければ None)。

    job 名は 2 space indent の key で、job 内の key は 4 space 以降にしか
    現れない。step 名の探索を **job 内に限定する**ため、次の job 名
    (または EOF) までを 1 block として返す。
    """
    lines = text.splitlines()
    start = None
    for i, line in enumerate(lines):
        if re.fullmatch(rf"  {re.escape(job)}:\s*", line):
            start = i
            break
    if start is None:
        return None
    end = len(lines)
    for j in range(start + 1, len(lines)):
        if re.fullmatch(r"  [A-Za-z0-9_-]+:\s*", lines[j]):
            end = j
            break
    return "\n".join(lines[start:end])


def _job_exists(root: Path, job: str, step: str | None) -> tuple[bool, str]:
    for wf in sorted((root / ".github" / "workflows").glob("*.yml")):
        block = _job_block(wf.read_text(encoding="utf-8"), job)
        if block is None:
            continue
        if step is None or step in block:
            return True, ""
        return False, f"step not found in job {job} ({wf.name}): {step}"
    return False, f"job not found in workflows: {job}"


def _check_gate(
    gate: str, root: Path, gate_root: Path, row: dict[str, str], where: str
) -> list[str]:
    problems: list[str] = []
    m = GATE_RE.match(gate)
    if not m:
        return [f"{where}: bad gate {gate!r}"]
    if m.group(2):
        script = gate_root / m.group(2)
        if not script.is_file():
            problems.append(f"{where}: gate script missing: {m.group(2)}")
        elif row["status"] == "active":
            gate_fn = _GATES.get(m.group(3))
            if gate_fn is None:
                problems.append(
                    f"{where}: active gate function not implemented: {m.group(3)}"
                )
            else:
                problems.extend(gate_fn(root))
    if gate.startswith("ci:"):
        _, job, *rest = gate.split(":", 2)
        ok, why = _job_exists(root, job, rest[0] if rest else None)
        if not ok:
            problems.append(f"{where}: {why}")
    return problems


def check(root: Path, rows: list[dict[str, str]], gate_root: Path) -> list[str]:
    problems: list[str] = []
    seen: set[str] = set()
    for i, row in enumerate(rows, 2):
        rid = row["id"]
        where = f"row {i} ({rid})"
        if not ID_RE.match(rid):
            problems.append(f"{where}: id is not kebab-case")
        if rid in seen:
            problems.append(f"{where}: duplicate id")
        seen.add(rid)

        if row["mode"] not in MODES:
            problems.append(f"{where}: unknown mode {row['mode']!r}")
        if not STATUS_RE.match(row["status"]):
            problems.append(f"{where}: bad status {row['status']!r}")

        gates = [g.strip() for g in row["gate"].split("+")]
        if row["mode"] == "prose-only":
            if gates != ["none"]:
                problems.append(f"{where}: prose-only must use gate none")
        elif "none" in gates:
            problems.append(f"{where}: non-prose row must declare a gate")
        for gate in gates:
            if gate != "none":
                problems.extend(_check_gate(gate, root, gate_root, row, where))

        ssot = row["SSoT"]
        if not (root / ssot).exists():
            problems.append(f"{where}: SSoT path missing: {ssot}")
        for mirror in [x.strip() for x in row["複製 spot"].split(",") if x.strip()]:
            if mirror == "-":
                continue
            target = mirror.rstrip("/")
            if "*" in target:
                if not list(root.glob(target)):
                    problems.append(f"{where}: mirror glob matches nothing: {mirror}")
            elif not (root / target).exists():
                problems.append(f"{where}: mirror missing: {mirror}")
    return problems


def _section(text: str, title: str) -> str:
    """`## title` / `### title` の節を、**同レベル以上の次の見出し**まで切り出す。

    下位見出し (`###`) は節に含める。`## Exit Codes` の下に `### ...` がある
    ような構造で、表が subsection 側に置かれている場合に必要。
    """
    lines = text.splitlines()
    heading_re = re.compile(rf"^#{{2,4}} {re.escape(title)}")
    start = next(
        (i for i, line in enumerate(lines) if heading_re.match(line.strip())), None
    )
    if start is None:
        return ""
    level = len(lines[start].strip()) - len(lines[start].strip().lstrip("#"))
    end = len(lines)
    for i in range(start + 1, len(lines)):
        stripped = lines[i].strip()
        if not re.match(r"^#{2,4} ", stripped):
            continue
        depth = len(stripped) - len(stripped.lstrip("#"))
        if depth <= level:
            end = i
            break
    return "\n".join(lines[start:end])


def _documented_exit_codes(agents_text: str) -> set[int]:
    section = _section(agents_text, _EXIT_CODES_HEADING)
    return {int(m) for m in re.findall(r"^\|\s*(\d+)\s*\|", section, re.M)}


def _produced_exit_codes(root: Path) -> set[int]:
    """`exit_code = N` (例外クラス) と `typer.Exit(code=N)` (直接終了) を集める。

    正常終了 (0) は明示されないため初期値に含める。
    """
    produced = {0}
    for path in sorted((root / "allaganeye").rglob("*.py")):
        if "__pycache__" in path.as_posix():
            continue
        text = path.read_text(encoding="utf-8")
        produced |= {
            int(m) for m in re.findall(r"exit_code(?::\s*int)?\s*=\s*(\d+)", text)
        }
        produced |= {int(m) for m in re.findall(r"typer\.Exit\(code=(\d+)\)", text)}
    return produced


def check_exit_codes(root: Path) -> list[str]:
    """AGENTS.md の Exit Codes 表と実装が同じ集合を指すことを検査する。

    「実装にしか無い code」は利用者が遭遇しても文書で説明されない code、
    「表にしか無い code」は実装から消えたのに残った行で、どちらも
    表を信じた判断を誤らせる。
    """
    agents = root / "AGENTS.md"
    if not agents.is_file():
        return ["exit-codes: AGENTS.md が無い"]
    documented = _documented_exit_codes(agents.read_text(encoding="utf-8"))
    if not documented:
        return [
            "exit-codes: AGENTS.md の Exit Codes 表を読めない (走査 0 行 = 検査不能)"
        ]
    produced = _produced_exit_codes(root)
    problems: list[str] = []
    for code in sorted(produced - documented):
        problems.append(
            f"exit-codes: exit {code} は実装にあるが AGENTS.md §Exit Codes に"
            " undocumented"
        )
    for code in sorted(documented - produced):
        problems.append(
            f"exit-codes: exit {code} は AGENTS.md にあるが実装で never produced"
        )
    return problems


def _compare_cli_options(
    code_opts: set[str], doc_opts: set[str], command: str | None = None
) -> list[str]:
    prefix = (
        f"cli-options: {command}" if command is not None and command else "cli-options"
    )
    problems: list[str] = []
    for opt in sorted(code_opts - doc_opts):
        problems.append(
            f"{prefix}: {opt} は実装にあるが docs/cli-spec.md に not documented"
        )
    for opt in sorted(doc_opts - code_opts):
        problems.append(
            f"{prefix}: {opt} は docs/cli-spec.md にあるが実装で not implemented"
        )
    return problems


def _compare_cli_options_per_command(
    runtime: dict[str, set[str]], documented: dict[str, set[str]]
) -> list[str]:
    """コマンド単位で比較する。

    全体の和集合だけを見ると、共有 option が片方のコマンドから消えても
    気づけない (例: `detect` から `--gpu` を外しても `split` に残っていれば
    集合は同じ)。Codex adversarial-review [P2]。
    """
    problems: list[str] = []
    for command in sorted(set(runtime) - set(documented)):
        problems.append(
            f"cli-options: command `{command}` が実装にあるが docs/cli-spec.md に無い"
        )
    for command in sorted(set(documented) - set(runtime)):
        problems.append(
            f"cli-options: command `{command}` が docs/cli-spec.md にあるが実装に無い"
        )
    for command in sorted(set(runtime) & set(documented)):
        problems.extend(
            _compare_cli_options(runtime[command], documented[command], command=command)
        )
    return problems


def _section_by_heading(text: str, pattern: str) -> dict[str, str]:
    """`## <name> ...` 見出しごとに節を切り出す (pattern の 1 つ目の group を name にする)。"""
    lines = text.splitlines()
    compiled = re.compile(pattern)
    sections: dict[str, list[str]] = {}
    current = ""
    for line in lines:
        match = compiled.match(line)
        if match and match.group(1):
            current = match.group(1).strip()
            sections[current] = []
            continue
        if line.startswith("## "):
            current = ""
            continue
        if current:
            sections[current].append(line)
    return {name: "\n".join(body) for name, body in sections.items()}


def _table_options(section: str) -> set[str]:
    """表の行だけから `--opt` を拾う (散文の言及で集合を膨らませない)。"""
    found: set[str] = set()
    for line in section.splitlines():
        if not line.lstrip().startswith("|"):
            continue
        found |= set(re.findall(r"`(--[a-z0-9][a-z0-9-]*)", line))
    return found


def check_cli_options(root: Path) -> list[str]:
    """typer runtime registry と `docs/cli-spec.md` を **コマンド単位** で突合する。

    静的な regex 抽出では typer の宣言形（`typer.Option` の位置引数 /
    `Annotated`）を取りこぼすため、実際に登録された click command を読む
    (`scripts/check_feature_announcement.py` と同じ理由)。
    hidden command (`encoder-slots`) と typer 組み込み option は対象外。
    """
    doc = root / "docs" / "cli-spec.md"
    if not doc.is_file():
        return ["cli-options: docs/cli-spec.md が無い"]
    try:
        import typer.main

        sys.path.insert(0, str(root))
        from allaganeye.cli import app
    except Exception as exc:  # pragma: no cover - 環境依存
        return [
            f"cli-options: CLI registry を読めない ({exc!r})。"
            " pip install -e . -c constraints.txt が必要"
        ]

    group = typer.main.get_command(app)

    def _collect(params: list[object]) -> set[str]:
        found: set[str] = set()
        for param in params:
            opts = list(getattr(param, "opts", [])) + list(
                getattr(param, "secondary_opts", [])
            )
            found |= {opt for opt in opts if opt.startswith("--")}
        return found

    runtime: dict[str, set[str]] = {}
    for name, command in getattr(group, "commands", {}).items():
        if getattr(command, "hidden", False):
            continue
        runtime[name] = (
            _collect(list(getattr(command, "params", []))) - _BUILTIN_OPTIONS
        )
    global_opts = _collect(list(getattr(group, "params", []))) - _BUILTIN_OPTIONS

    text = doc.read_text(encoding="utf-8")
    documented = {
        name: _table_options(body) - _BUILTIN_OPTIONS
        for name, body in _section_by_heading(text, r"^## (\S+) コマンド$").items()
    }
    globals_section = _section_by_heading(text, r"^## (グローバルオプション)$")
    documented_global = _table_options(globals_section.get("グローバルオプション", ""))
    documented_global -= _BUILTIN_OPTIONS

    problems = _compare_cli_options_per_command(runtime, documented)
    problems.extend(_compare_cli_options(global_opts, documented_global, "<global>"))
    return problems


def check_line_refs(root: Path) -> list[str]:
    """living doc の行番号参照 (`path:NNN`) を禁止する。

    行番号は必ず腐る（実測: `docs/axum-video-server.md` の 43 件がすべて
    同一 commit 内で 2 行以上ずれていた）。symbol 名で参照すれば、rename は
    `check_doc_code_refs.py` の C2 が見る。履歴記録 (`docs/superpowers/**`
    等) は当時の記録なので対象外。
    """
    problems: list[str] = []
    for pattern in _LINE_REF_DOC_GLOBS:
        for path in sorted(root.glob(pattern)):
            if not path.is_file():
                continue
            rel = path.relative_to(root).as_posix()
            text = path.read_text(encoding="utf-8")
            for lineno, line in enumerate(text.splitlines(), 1):
                for match in _LINE_REF_RE.finditer(line):
                    target = match.group(1)
                    if target.startswith(_LINE_REF_PLACEHOLDERS):
                        continue
                    problems.append(
                        f"line-refs: {rel} の {lineno} 行目に line reference"
                        f" `{target}:<line>` がある。symbol 参照に置換すること"
                    )
    return problems


def check_bulk_threshold(root: Path) -> list[str]:
    """bulk 操作の閾値が SSoT (`AGENTS.md`) と `docs/l2-workflow.md` で一致することを検査する。"""
    agents = root / "AGENTS.md"
    if not agents.is_file():
        return ["bulk-threshold: AGENTS.md が無い"]
    agents_decl = re.search(
        r"([0-9]+) 件以上の issue 編集", agents.read_text(encoding="utf-8")
    )
    if not agents_decl:
        return [
            "bulk-threshold: AGENTS.md Iron Law 2 に「N 件以上の issue 編集」の"
            "宣言が無い (検査不能)"
        ]
    count = int(agents_decl.group(1))
    doc = root / "docs" / "l2-workflow.md"
    if not doc.is_file():
        return ["bulk-threshold: docs/l2-workflow.md が無い"]
    doc_text = doc.read_text(encoding="utf-8")
    # 全文検索は使わない。無関係な「1 件」(サンプル提示の指示等) が混ざると、
    # 閾値が変わっても green になる (Codex adversarial-review [P2])。
    # 複数箇所に宣言がある場合は全出現を検査する (先頭 1 件だけの re.search だと
    # 2 箇所目の drift を取り逃がす)。
    doc_decls = re.findall(r"bulk 閾値 \(([0-9]+) 件\)", doc_text)
    if not doc_decls:
        return [
            "bulk-threshold: l2-workflow に「bulk 閾値 (N 件)」の宣言が無い (検査不能)"
        ]
    problems: list[str] = []
    for idx, raw_val in enumerate(doc_decls, 1):
        if int(raw_val) != count:
            problems.append(
                f"bulk-threshold: l2-workflow の閾値 ({idx} 箇所目) {raw_val} 件が"
                f" AGENTS.md の SSoT {count} 件と不一致"
            )
    return problems


def check_required_checks(root: Path) -> list[str]:
    """required status checks の一覧が実在の workflow job を指すことを検査する。

    ruleset は repo 外設定なので、job 名の rename を検知できるのは本 gate だけ。
    """
    doc = root / "docs" / "release-process.md"
    if not doc.is_file():
        return ["required-checks: docs/release-process.md が無い"]
    section = _section(doc.read_text(encoding="utf-8"), _REQUIRED_CHECKS_HEADING)
    if not section:
        return [
            "required-checks: 「ブランチ保護と required status checks」節を"
            "読めない (検査不能)"
        ]
    names = [
        m.group(1)
        for line in section.splitlines()
        if (m := re.match(r"^\|\s*`([a-z0-9-]+)`\s*\|", line))
    ]
    if not names:
        return ["required-checks: required check の表を読めない (走査 0 行 = 検査不能)"]
    problems: list[str] = []
    for name in names:
        ok, _ = _job_exists(root, name, None)
        if not ok:
            problems.append(
                f"required-checks: `{name}` は release-process.md にあるが"
                " workflow job に無い (rename されると required 設定が無効化される)"
            )
    return problems


def check_path_refs(root: Path) -> list[str]:
    """living doc の backtick path 参照が実在することを検査する。

    対象は **repo の既知の root で始まる token** のみ。`output/...` のような
    実行時生成物や `src/...` のような相対例は対象外。doc は複数の基底
    (`allaganeye/` / `gui/src-tauri/` / `.agents/skills/` 等) で書かれるため、
    `_PATH_BASES` のいずれかで解決すればよい。
    """
    problems: list[str] = []
    for pattern in _LINE_REF_DOC_GLOBS:
        for path in sorted(root.glob(pattern)):
            if not path.is_file():
                continue
            rel = path.relative_to(root).as_posix()
            text = path.read_text(encoding="utf-8")
            for lineno, line in enumerate(text.splitlines(), 1):
                for match in _PATH_TOKEN_RE.finditer(line):
                    token = match.group(1)
                    if "/" not in token or token in _PATH_ALLOWLIST:
                        continue
                    if token.split("/")[0] not in _KNOWN_ROOTS:
                        continue
                    if any((root / base / token).exists() for base in _PATH_BASES):
                        continue
                    problems.append(
                        f"path-refs: {rel} の {lineno} 行目 `{token}` が解決しない"
                    )
    return problems


_INDICATOR_EVENT_SCHEMA = "schemas/metadata.schema.json"
_INDICATOR_EVENT_DEF = "HighlightEvent"
# (doc, block の開始行に含まれる文字列, block の終端行の prefix)。
# 終端が None の doc は「開始文字列を含む行だけ」を block とする (1 行で完結する記述)。
_INDICATOR_EVENT_DOCS: tuple[tuple[str, str, str | None], ...] = (
    ("docs/metadata-spec.md", "### `events` 配列", "### "),
    ("docs/cli-spec.md", "## indicators コマンド", "## "),
    ("docs/output-spec.md", "## indicators コマンド出力", "## "),
    ("docs/tauri-commands.md", _INDICATOR_EVENT_DEF, None),
    (
        "docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md",
        "## 2. スキーマ",
        "## 3.",
    ),
)


def _event_block(text: str, start: str, stop: str | None) -> str:
    """doc からイベント定義の block を切り出す。

    **doc 全体を検索しない**。他の文脈で同じ語 (`source` 等) が使われていると、
    「定義を更新した」ように見えてしまうため (Codex review 2026-11-16)。
    """
    lines = text.splitlines()
    if stop is None:
        return "\n".join(line for line in lines if start in line)
    block: list[str] = []
    started = False
    for line in lines:
        if not started:
            if start in line:
                started = True
                block.append(line)
            continue
        if line.startswith(stop):
            break
        block.append(line)
    return "\n".join(block)


def check_indicator_events(root: Path) -> list[str]:
    """L4 イベントのフィールド集合が全 spot で揃っていることを検査する (#127)。

    SSoT は JSON Schema (`$defs/HighlightEvent`)。散文側は各 doc の
    **イベント定義 block の中で**全フィールド名が現れることを要求する。フィールドを
    足したら全 spot に追記が要る (片方だけ更新されて意味がずれるのを防ぐ)。
    """
    schema_path = root / _INDICATOR_EVENT_SCHEMA
    if not schema_path.is_file():
        return [f"indicator-events: {_INDICATOR_EVENT_SCHEMA} が無い"]
    try:
        schema = json.loads(schema_path.read_text(encoding="utf-8"))
        fields = set(schema["$defs"][_INDICATOR_EVENT_DEF]["properties"])
    except (KeyError, json.JSONDecodeError) as exc:
        return [
            f"indicator-events: schema から {_INDICATOR_EVENT_DEF} を読めない ({exc})"
        ]
    if not fields:
        return ["indicator-events: フィールド集合が空 (検査不能)"]
    problems: list[str] = []
    for rel, start, stop in _INDICATOR_EVENT_DOCS:
        path = root / rel
        if not path.is_file():
            problems.append(f"indicator-events: {rel} が無い")
            continue
        block = _event_block(path.read_text(encoding="utf-8"), start, stop)
        if not block.strip():
            problems.append(
                f"indicator-events: {rel} にイベント定義 block "
                f"({start!r} で始まる節) が無い (検査不能)"
            )
            continue
        missing = sorted(field for field in fields if field not in block)
        if missing:
            problems.append(
                f"indicator-events: {rel} のイベント定義 block に "
                f"{', '.join(missing)} の記載が無い"
            )
    return problems


def check_phase_split_thresholds(root: Path) -> list[str]:
    """Phase 分割閾値 (30 / 1000) と規模除外パターン数が check_scope.py と check-pr-checklist.js で一致することを検査する。"""
    py_path = root / "scripts" / "check_scope.py"
    js_path = root / ".github" / "scripts" / "check-pr-checklist.js"
    if not py_path.is_file():
        return ["phase-split-thresholds: scripts/check_scope.py が無い"]
    if not js_path.is_file():
        return ["phase-split-thresholds: .github/scripts/check-pr-checklist.js が無い"]
    py_text = py_path.read_text(encoding="utf-8")
    js_text = js_path.read_text(encoding="utf-8")

    py_files_m = re.search(r"^MAX_PHASE_FILES\s*=\s*(\d+)", py_text, re.M)
    py_lines_m = re.search(r"^MAX_PHASE_LINES\s*=\s*(\d+)", py_text, re.M)
    js_files_m = re.search(r"^const\s+MAX_PHASE_FILES\s*=\s*(\d+);", js_text, re.M)
    js_lines_m = re.search(r"^const\s+MAX_PHASE_LINES\s*=\s*(\d+);", js_text, re.M)
    if not (py_files_m and py_lines_m and js_files_m and js_lines_m):
        return [
            "phase-split-thresholds: MAX_PHASE_FILES / MAX_PHASE_LINES 定数を抽出できない"
        ]

    problems: list[str] = []
    if py_files_m.group(1) != js_files_m.group(1):
        problems.append(
            f"phase-split-thresholds: MAX_PHASE_FILES が不一致 "
            f"(check_scope.py={py_files_m.group(1)}, check-pr-checklist.js={js_files_m.group(1)})"
        )
    if py_lines_m.group(1) != js_lines_m.group(1):
        problems.append(
            f"phase-split-thresholds: MAX_PHASE_LINES が不一致 "
            f"(check_scope.py={py_lines_m.group(1)}, check-pr-checklist.js={js_lines_m.group(1)})"
        )

    py_excl = re.findall(
        r"re\.compile\(r\"([^\"]+)\"\)",
        _event_block(py_text, "_SIZE_EXCLUDED_PATTERNS", "def _normalize_path"),
    )
    js_excl = [
        m.replace(r"\/", "/")
        for m in re.findall(
            r"^\s*/(\^.+)/,",
            _event_block(
                js_text,
                "const SIZE_EXCLUDED_PATTERNS",
                "function isExcludedFromSizeCount",
            ),
            re.M,
        )
    ]
    if not py_excl or not js_excl or py_excl != js_excl:
        problems.append(
            f"phase-split-thresholds: 規模除外パターン集合が不一致 "
            f"(check_scope.py={py_excl}, check-pr-checklist.js={js_excl})"
        )
    return problems


_GATES.update(
    {
        "check_exit_codes": check_exit_codes,
        "check_cli_options": check_cli_options,
        "check_line_refs": check_line_refs,
        "check_bulk_threshold": check_bulk_threshold,
        "check_required_checks": check_required_checks,
        "check_path_refs": check_path_refs,
        "check_indicator_events": check_indicator_events,
        "check_phase_split_thresholds": check_phase_split_thresholds,
    }
)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo-root", default=".")
    ap.add_argument("--catalog", default="docs/declaration-catalog.md")
    ap.add_argument("--gate-root", default=None)
    args = ap.parse_args()
    root = Path(args.repo_root).resolve()
    gate_root = Path(args.gate_root).resolve() if args.gate_root else root
    try:
        rows = parse_catalog(root / args.catalog)
    except StructureError as exc:
        print(f"structure error: {exc}", file=sys.stderr)
        return 2
    problems = check(root, rows, gate_root)
    active = sum(1 for r in rows if r["status"] == "active")
    if problems:
        for p in problems:
            print(f"::error::{p}")
        return 1
    print(
        f"OK: {len(rows)} declarations ({active} active / {len(rows) - active} planned)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
