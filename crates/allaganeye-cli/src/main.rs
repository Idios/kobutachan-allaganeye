use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        println!("{}", allaganeye_core::version_line());
        return ExitCode::SUCCESS;
    }
    eprintln!(
        "Usage: allaganeye --version\nSubcommands will be migrated in Phase 3 (PR 3-6)."
    );
    ExitCode::from(2)
}
