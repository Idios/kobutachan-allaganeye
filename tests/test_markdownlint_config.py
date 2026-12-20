"""Guard test: rumdl v0.4.2 設定と actions/checkout@v7 統一の検査 (PR 0-4a).

オフラインで動作させ、以下を機械的に固定する:
- `.rumdl.toml` が存在し TOML として読めること、旧 `.markdownlint-cli2.yaml` が存在しないこと
- `scripts/check-markdownlint.sh` と `.github/workflows/markdownlint.yml` の rumdl 版および
  Linux x86_64 SHA256 が一致していること
- `.github/workflows/markdownlint.yml` が `markdownlint` job を持ち、`pull_request.paths` を持たないこと
  (required status check が never-reported にならないための制約)
- 全 workflow の `actions/checkout@` が `@v7` に統一されていること
"""

from __future__ import annotations

import pathlib
import re
import tomllib

import yaml

_REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
_RUMDL_CONFIG = _REPO_ROOT / ".rumdl.toml"
_LEGACY_CONFIG = _REPO_ROOT / ".markdownlint-cli2.yaml"
_LOCAL_SCRIPT = _REPO_ROOT / "scripts" / "check-markdownlint.sh"
_WORKFLOW_DIR = _REPO_ROOT / ".github" / "workflows"
_MARKDOWNLINT_WF = _WORKFLOW_DIR / "markdownlint.yml"

_EXPECTED_RUMDL_VERSION = "0.4.2"
_EXPECTED_LINUX_X64_SHA256 = (
    "7aca5b15811abc34ce1a235d73b0936900a37dd09b639604f874f7d350610a92"
)


def test_rumdl_config_exists_and_legacy_config_is_removed() -> None:
    assert _RUMDL_CONFIG.is_file(), ".rumdl.toml が存在しない"
    assert not _LEGACY_CONFIG.exists(), "旧 .markdownlint-cli2.yaml が残っている"
    parsed = tomllib.loads(_RUMDL_CONFIG.read_text(encoding="utf-8"))
    assert "global" in parsed, ".rumdl.toml に [global] セクションが無い"


def test_rumdl_version_and_sha256_match_between_local_and_ci() -> None:
    script_text = _LOCAL_SCRIPT.read_text(encoding="utf-8")
    wf_text = _MARKDOWNLINT_WF.read_text(encoding="utf-8")

    local_ver = re.search(r'^RUMDL_VERSION="([^"]+)"', script_text, re.MULTILINE)
    ci_ver = re.search(r'^\s+RUMDL_VERSION:\s*"([^"]+)"', wf_text, re.MULTILINE)
    assert local_ver is not None, (
        "scripts/check-markdownlint.sh に RUMDL_VERSION が無い"
    )
    assert ci_ver is not None, "markdownlint.yml に RUMDL_VERSION が無い"
    assert local_ver.group(1) == _EXPECTED_RUMDL_VERSION
    assert ci_ver.group(1) == _EXPECTED_RUMDL_VERSION

    local_sha = re.search(
        r'Linux:x86_64.*?expected_sha="([0-9a-f]{64})"', script_text, re.DOTALL
    )
    ci_sha = re.search(r'^\s+RUMDL_SHA256:\s*"([0-9a-f]{64})"', wf_text, re.MULTILINE)
    assert local_sha is not None, (
        "scripts/check-markdownlint.sh に Linux x86_64 SHA256 が無い"
    )
    assert ci_sha is not None, "markdownlint.yml に RUMDL_SHA256 が無い"
    assert local_sha.group(1) == _EXPECTED_LINUX_X64_SHA256
    assert ci_sha.group(1) == _EXPECTED_LINUX_X64_SHA256


def test_markdownlint_workflow_has_required_job_and_no_paths_filter() -> None:
    wf = yaml.safe_load(_MARKDOWNLINT_WF.read_text(encoding="utf-8"))
    # PyYAML 1.1 loads bare `on:` as boolean True.
    on_block = wf.get("on", wf.get(True, {}))
    pr_block = on_block.get("pull_request", {})
    assert "paths" not in pr_block, (
        "markdownlint.yml の pull_request に paths filter があると required check が never-reported になる"
    )
    assert "markdownlint" in wf.get("jobs", {}), (
        "markdownlint.yml に markdownlint job が無い"
    )


def test_all_workflows_use_checkout_v7() -> None:
    problems: list[str] = []
    for wf_path in sorted(_WORKFLOW_DIR.glob("*.yml")):
        for lineno, line in enumerate(
            wf_path.read_text(encoding="utf-8").splitlines(), start=1
        ):
            for match in re.finditer(r"actions/checkout@(\S+)", line):
                tag = match.group(1)
                if tag != "v7":
                    problems.append(
                        f"{wf_path.relative_to(_REPO_ROOT)}:{lineno}: actions/checkout@{tag}"
                    )
    assert not problems, "actions/checkout@v7 以外が残っている:\n" + "\n".join(problems)
