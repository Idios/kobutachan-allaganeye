"""Tests for scripts/check_tauri_commands_drift.py (PR 2-1-1 / PR 2-1b)."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "check_tauri_commands_drift.py"

_spec = importlib.util.spec_from_file_location(
    "check_tauri_commands_drift", SCRIPT_PATH
)
assert _spec is not None and _spec.loader is not None
guard = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(guard)


def _run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(SCRIPT_PATH), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )


def _write_doc(root: Path, commands: list[str]) -> None:
    docs = root / "docs"
    docs.mkdir(parents=True, exist_ok=True)
    rows = "\n".join(
        f"| {idx} | `{name}` | - | Result<(), AppError> | pure | - | - |"
        for idx, name in enumerate(commands, start=1)
    )
    (docs / "tauri-commands.md").write_text(
        "# Tauri Commands\n\n"
        "| # | command | params | Result type | 分類 | 想定エラーケース | AppError code |\n"
        "| --- | --- | --- | --- | --- | --- | --- |\n"
        f"{rows}\n",
        encoding="utf-8",
    )


def _write_rs(root: Path, rel: str, content: str) -> None:
    path = root / "gui" / "src-tauri" / "src" / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def _write_bindings(root: Path, commands: list[str]) -> None:
    out = root / "gui" / "src" / "types"
    out.mkdir(parents=True, exist_ok=True)
    entries = "\n".join(
        f'\t{name}: (options?: InvokeOptions) => __TAURI_INVOKE<null>("{name}", undefined, options),'
        for name in commands
    )
    (out / "tauri-bindings.generated.ts").write_text(
        f"// generated\nexport const commands = {{\n{entries}\n}};\n",
        encoding="utf-8",
    )


def test_real_repo_passes() -> None:
    result = _run("--repo-root", str(REPO_ROOT))
    assert result.returncode == guard.EXIT_OK, result.stderr
    assert (
        "30 tauri commands matched across Rust, doc, and TS bindings" in result.stdout
    )


def test_submodules_and_doc_match_passes(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "lib.rs",
        """
mod metadata;
mod cli_runner;
""",
    )
    _write_rs(
        tmp_path,
        "metadata.rs",
        """
#[tauri::command]
pub(crate) async fn load_metadata() {}
""",
    )
    _write_rs(
        tmp_path,
        "cli_runner/detect.rs",
        """
#[tauri::command]
/// doc comment between attribute and fn
#[cfg(debug_assertions)]
#[allow(clippy::too_many_arguments)]
pub async fn start_detect() {}

#[tauri::command(rename_all = "snake_case")]
async fn rename_cmd() {}
""",
    )
    _write_doc(tmp_path, ["load_metadata", "start_detect", "rename_cmd"])
    _write_bindings(tmp_path, ["load_metadata", "start_detect", "rename_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_OK, result.stderr
    assert "3 tauri commands matched across Rust, doc, and TS bindings" in result.stdout


def test_undocumented_command_in_submodule_fails(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "metadata.rs",
        """
#[tauri::command]
async fn load_metadata() {}
#[tauri::command]
async fn secret_cmd() {}
""",
    )
    _write_doc(tmp_path, ["load_metadata"])
    _write_bindings(tmp_path, ["load_metadata", "secret_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "secret_cmd" in result.stderr


def test_ignores_comments_strings_and_cfg_test_mod(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "lib.rs",
        """
// #[tauri::command]
// fn commented_cmd() {}

#[tauri::command]
fn real_cmd() {
    let _s = "#[tauri::command] fn string_cmd() {}";
    let _r = r#"#[tauri::command] fn raw_cmd() {}"#;
}

#[cfg(test)]
mod tests {
    #[tauri::command]
    fn test_only_cmd() {}
}
""",
    )
    _write_doc(tmp_path, ["real_cmd"])
    out = tmp_path / "gui" / "src" / "types"
    out.mkdir(parents=True, exist_ok=True)
    (out / "tauri-bindings.generated.ts").write_text(
        "export const commands = {\n"
        '  // __TAURI_INVOKE<null>("comment_cmd", undefined)\n'
        '  /* __TAURI_INVOKE<null>("block_comment_cmd", undefined) */\n'
        '  real_cmd: () => __TAURI_INVOKE<null>("real_cmd", { a: 1 }),\n'
        "};\n"
        'const other = __TAURI_INVOKE<null>("outside_cmd", undefined);\n',
        encoding="utf-8",
    )
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_OK, result.stderr


def test_extra_doc_command_fails(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "lib.rs",
        """
#[tauri::command]
fn real_cmd() {}
""",
    )
    _write_doc(tmp_path, ["real_cmd", "ghost_cmd"])
    _write_bindings(tmp_path, ["real_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "ghost_cmd" in result.stderr


def test_duplicate_rust_command_fails(tmp_path: Path) -> None:
    _write_rs(tmp_path, "a.rs", "#[tauri::command]\nfn dup_cmd() {}\n")
    _write_rs(tmp_path, "b.rs", "#[tauri::command]\nfn dup_cmd() {}\n")
    _write_doc(tmp_path, ["dup_cmd"])
    _write_bindings(tmp_path, ["dup_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "dup_cmd" in result.stderr


def test_duplicate_doc_command_fails(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn dup_cmd() {}\n")
    _write_doc(tmp_path, ["dup_cmd", "dup_cmd"])
    _write_bindings(tmp_path, ["dup_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "dup_cmd" in result.stderr


def test_missing_and_extra_bindings_command_fails(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "lib.rs",
        "#[tauri::command]\nfn real_cmd() {}\n#[tauri::command]\nfn missing_ts() {}\n",
    )
    _write_doc(tmp_path, ["real_cmd", "missing_ts"])
    _write_bindings(tmp_path, ["real_cmd", "extra_ts"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "missing_ts" in result.stderr
    assert "extra_ts" in result.stderr


def test_duplicate_bindings_command_fails(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn dup_cmd() {}\n")
    _write_doc(tmp_path, ["dup_cmd"])
    _write_bindings(tmp_path, ["dup_cmd", "dup_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_DRIFT, result.stdout + result.stderr
    assert "dup_cmd" in result.stderr


def test_missing_bindings_is_structural(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn real_cmd() {}\n")
    _write_doc(tmp_path, ["real_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_zero_bindings_commands_is_structural(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn real_cmd() {}\n")
    _write_doc(tmp_path, ["real_cmd"])
    _write_bindings(tmp_path, [])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_missing_doc_is_structural(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn real_cmd() {}\n")
    _write_bindings(tmp_path, ["real_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_no_rs_files_is_structural(tmp_path: Path) -> None:
    _write_doc(tmp_path, ["real_cmd"])
    _write_bindings(tmp_path, ["real_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_zero_commands_is_structural(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "fn helper() {}\n")
    _write_doc(tmp_path, ["real_cmd"])
    _write_bindings(tmp_path, ["real_cmd"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_orphan_tauri_command_attr_is_structural(tmp_path: Path) -> None:
    _write_rs(
        tmp_path,
        "lib.rs",
        """
#[tauri::command]
struct NotAFunction;
""",
    )
    _write_doc(tmp_path, ["NotAFunction"])
    _write_bindings(tmp_path, ["NotAFunction"])
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_unclosed_code_fence_in_doc_is_structural(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn real_cmd() {}\n")
    _write_bindings(tmp_path, ["real_cmd"])
    docs = tmp_path / "docs"
    docs.mkdir(parents=True, exist_ok=True)
    (docs / "tauri-commands.md").write_text(
        "# Tauri Commands\n| 1 | `real_cmd` | - |\n```text\nunclosed\n",
        encoding="utf-8",
    )
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_STRUCTURAL, result.stdout + result.stderr


def test_nested_generic_and_inline_object_return_type_matches(tmp_path: Path) -> None:
    _write_rs(tmp_path, "lib.rs", "#[tauri::command]\nfn generic_cmd() {}\n")
    _write_doc(tmp_path, ["generic_cmd"])
    out = tmp_path / "gui" / "src" / "types"
    out.mkdir(parents=True, exist_ok=True)
    (out / "tauri-bindings.generated.ts").write_text(
        "export const commands = {\n"
        '  generic_cmd: () => __TAURI_INVOKE<Record<string, { a: number; b: string; cb: (x: ">" | number) => void }>>("generic_cmd", undefined),\n'
        "};\n",
        encoding="utf-8",
    )
    result = _run("--repo-root", str(tmp_path))
    assert result.returncode == guard.EXIT_OK, result.stderr
    assert "1 tauri commands matched across Rust, doc, and TS bindings" in result.stdout
