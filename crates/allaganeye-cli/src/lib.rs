//! Allagan Eye native Rust CLI library (`crates/allaganeye-cli`).

pub mod cli;
pub mod commands;
pub mod error_report;

use std::env;
use std::io;
use std::process::ExitCode;

/// Run the CLI using process `env::args()`, stdout, and stderr.
pub fn run_from_env() -> ExitCode {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    let code = cli::execute_cli(env::args(), &mut stdout, &mut stderr);
    ExitCode::from(code)
}
