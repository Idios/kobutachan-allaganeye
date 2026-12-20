use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;

#[test]
fn version_flag_prints_version_line_and_exits_0() {
    let output = cargo_bin_cmd!("allaganeye")
        .arg("--version")
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8(output.stdout).expect("stdout must be UTF-8");
    let expected = format!("{}\n", allaganeye_core::version_line());
    assert_eq!(stdout, expected);
    insta::assert_snapshot!(
        stdout.trim_end(),
        @"allaganeye 0.5.0"
    );
}

#[test]
fn short_version_flag_exits_0() {
    cargo_bin_cmd!("allaganeye")
        .arg("-V")
        .assert()
        .success()
        .stdout(predicate::eq(format!("{}\n", allaganeye_core::version_line())));
}

#[test]
fn unsupported_arg_exits_2_with_usage_hint() {
    cargo_bin_cmd!("allaganeye")
        .arg("--unknown-flag")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Usage: allaganeye --version"));
}
