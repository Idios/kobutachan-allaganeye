"""Drift guards for WSL GUI E2E docs and CI job table.

The external review found two hand-maintained doc lists that had drifted:
- docs/gui-development.md listed 13 CI jobs while ci.yml defined 17.
- docs/wsl-gui-test.md omitted prerequisites (xvfb, Node.js 22+) that
  scripts/wsl-gui-e2e.sh requires.

These tests compare the docs against the executable sources so adding a job,
option, or prerequisite without updating the docs fails CI.
"""

from __future__ import annotations

import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
CI_YML = REPO_ROOT / ".github" / "workflows" / "ci.yml"
GUI_DEV_DOC = REPO_ROOT / "docs" / "gui-development.md"
WSL_DOC = REPO_ROOT / "docs" / "wsl-gui-test.md"
E2E_SCRIPT = REPO_ROOT / "scripts" / "wsl-gui-e2e.sh"
CLEANUP_SCRIPT = REPO_ROOT / "scripts" / "wsl-gui-cleanup.sh"

# Command in `for cmd in ...` of wsl-gui-e2e.sh -> token that must appear in
# docs/wsl-gui-test.md (apt package / tool name). Any new required command must
# add its doc token here as well as to the prerequisites section.
PREREQUISITE_DOC_TOKENS = {
    "node": "nodejs",
    "npm": "npm",
    "cargo": "rustup",
    "Xvfb": "xvfb",
    "xdpyinfo": "x11-utils",
    "tauri-driver": "tauri-driver",
    "WebKitWebDriver": "webkit2gtk-driver",
    "ffprobe": "ffmpeg",
}


def _ci_jobs() -> set[str]:
    jobs: set[str] = set()
    in_jobs = False
    for line in CI_YML.read_text(encoding="utf-8").splitlines():
        if line == "jobs:":
            in_jobs = True
            continue
        if not in_jobs:
            continue
        if line and not line.startswith(" "):
            break
        match = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if match:
            jobs.add(match.group(1))
    return jobs


def _doc_ci_jobs() -> set[str]:
    text = GUI_DEV_DOC.read_text(encoding="utf-8")
    section = text.split("## CI 構成", 1)[1].split("\n## ", 1)[0]
    return set(re.findall(r"^\|\s*`([^`]+)`\s*\|", section, flags=re.MULTILINE))


def test_gui_development_ci_job_table_matches_ci_yml() -> None:
    jobs = _ci_jobs()
    documented = _doc_ci_jobs()
    assert jobs, "failed to parse jobs from ci.yml"
    assert documented == jobs, (
        "docs/gui-development.md CI job table drifted from ci.yml: "
        f"missing={sorted(jobs - documented)} extra={sorted(documented - jobs)}"
    )
    text = GUI_DEV_DOC.read_text(encoding="utf-8")
    assert f"{len(jobs)} ジョブ" in text, (
        f"docs/gui-development.md should state the current CI job count ({len(jobs)})"
    )


def _option_arms(script: Path) -> set[str]:
    text = script.read_text(encoding="utf-8")
    options: set[str] = set()
    for arm in re.findall(r"^\s{4}([^)\n]*)\)", text, flags=re.MULTILINE):
        options.update(re.findall(r"--[a-z][a-z-]*", arm))
    options.discard("--help")
    return options


def test_wsl_gui_scripts_prerequisites_and_options_documented() -> None:
    doc = WSL_DOC.read_text(encoding="utf-8")
    e2e = E2E_SCRIPT.read_text(encoding="utf-8")

    match = re.search(r"for cmd in ([^;]+); do", e2e)
    assert match, (
        "could not find `for cmd in ...; do` prerequisite list in wsl-gui-e2e.sh"
    )
    commands = match.group(1).split()
    assert commands, "prerequisite command list is empty"
    for cmd in commands:
        token = PREREQUISITE_DOC_TOKENS.get(cmd)
        assert token is not None, (
            f"required command `{cmd}` has no docs token mapping in "
            "tests/scripts/test_wsl_gui_docs_drift.py"
        )
        assert token in doc, (
            f"docs/wsl-gui-test.md does not document prerequisite `{cmd}` "
            f"(expected token `{token}`)"
        )

    for script, label in (
        (E2E_SCRIPT, "wsl-gui-e2e.sh"),
        (CLEANUP_SCRIPT, "wsl-gui-cleanup.sh"),
    ):
        for option in sorted(_option_arms(script)):
            assert option in doc, (
                f"docs/wsl-gui-test.md does not document `{option}` from {label}"
            )

    # Isolation / ownership contract must stay documented alongside the code.
    for token in (
        "AE_E2E_RUN_ID",
        "AE_E2E_WORKFLOW",
        "XDG_RUNTIME_DIR",
        ".dist-e2e-backup.",
        ".dist-e2e-active",
        "marker without backup",
        "refusing --build-cache",
    ):
        assert token in doc, (
            f"docs/wsl-gui-test.md is missing safety-contract token `{token}`"
        )
    assert "starttime" in doc, (
        "docs/wsl-gui-test.md should document PID+starttime identity"
    )


if __name__ == "__main__":
    test_gui_development_ci_job_table_matches_ci_yml()
    test_wsl_gui_scripts_prerequisites_and_options_documented()
    print("OK: WSL GUI docs drift guards passed")
