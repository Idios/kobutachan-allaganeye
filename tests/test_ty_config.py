"""Guard test: ruff 0.17.8 / ty 1.5.0 pin と CI 設定の同期検査 (PR 0-4c).

以下をオフラインで固定する:
- `pyproject.toml` の dev extras が `ruff==0.17.8` と `ty==1.5.0` を exact pin し、
  `pyright` を含まないこと
- `[tool.ty.environment].python-version == "3.11"` であること
- `[tool.ty.rules]` で合意済みの opt-in 17 ルール (計 160/164、PR 0-4c / 0-4d1 / 0-4d2) が `"error"` になっていること
- `.github/workflows/ci.yml` の `python` job が `ty check` を呼び、`pyright` を呼ばないこと
"""

from __future__ import annotations

import pathlib
import tomllib

import yaml

_REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
_PYPROJECT = _REPO_ROOT / "pyproject.toml"
_CI_WORKFLOW = _REPO_ROOT / ".github" / "workflows" / "ci.yml"

_EXPECTED_RUFF = "ruff==0.17.8"
_EXPECTED_TY = "ty==1.5.0"
_EXPECTED_OPT_IN_ERROR_RULES = {
    "blanket-ignore-comment",
    "disjoint-cast",
    "division-by-zero",
    "dynamic-function-decorator-return",
    "invalid-legacy-positional-parameter",
    "mismatched-enum-name",
    "mismatched-namedtuple-name",
    "mismatched-sentinel-name",
    "missing-direct-dependency",
    "missing-type-argument",
    "non-exhaustive-match",
    "possibly-missing-attribute",
    "possibly-missing-import",
    "possibly-unresolved-reference",
    "truthiness-test-of-none-union",
    "unsound-yield",
    "unsupported-dynamic-base",
}


_EXCLUDED_CONFLICTING_RULES = {
    "missing-override-decorator",
    "redundant-condition-strict",
    "unsound-assignment",
    "unsound-return",
}


def test_pyproject_pins_ruff_and_ty_without_pyright() -> None:
    data = tomllib.loads(_PYPROJECT.read_text(encoding="utf-8"))
    dev_deps: list[str] = list(data["project"]["optional-dependencies"]["dev"])
    assert _EXPECTED_RUFF in dev_deps, f"dev extras に {_EXPECTED_RUFF} が無い"
    assert _EXPECTED_TY in dev_deps, f"dev extras に {_EXPECTED_TY} が無い"
    assert not any(dep.lower().startswith("pyright") for dep in dev_deps), (
        "dev extras に旧 pyright が残っている"
    )


def test_pyproject_ty_config_enables_required_opt_in_rules() -> None:
    data = tomllib.loads(_PYPROJECT.read_text(encoding="utf-8"))
    assert "pyright" not in data.get("tool", {}), "[tool.pyright] が残っている"
    ty_cfg = data["tool"]["ty"]
    assert ty_cfg["environment"]["python-version"] == "3.11"
    rules: dict[str, str] = ty_cfg["rules"]
    assert set(rules) == _EXPECTED_OPT_IN_ERROR_RULES, (
        "[tool.ty.rules] のキー集合が期待値と一致しない: "
        f"diff={sorted(set(rules) ^ _EXPECTED_OPT_IN_ERROR_RULES)}"
    )
    for rule in sorted(_EXPECTED_OPT_IN_ERROR_RULES):
        assert rules[rule] == "error", (
            f"[tool.ty.rules].{rule} が 'error' になっていない: {rules[rule]!r}"
        )
    assert not (set(rules) & _EXCLUDED_CONFLICTING_RULES)


def test_ci_python_job_runs_ty_check_instead_of_pyright() -> None:
    wf = yaml.safe_load(_CI_WORKFLOW.read_text(encoding="utf-8"))
    steps: list[dict[str, object]] = wf["jobs"]["python"]["steps"]
    run_cmds = [str(step.get("run", "")) for step in steps]
    assert any(cmd.strip() == "ty check" for cmd in run_cmds), (
        "ci.yml の python job に `ty check` step が無い"
    )
    assert not any("pyright" in cmd for cmd in run_cmds), (
        "ci.yml の python job に `pyright` が残っている"
    )
