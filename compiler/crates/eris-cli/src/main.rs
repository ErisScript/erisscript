//! `eris` CLI skeleton (PLAN.md Phase 0).
//! Subcommands exist; their implementations land in later phases.

use std::env;
use std::process::ExitCode;

fn usage() {
    eprintln!("eris — ErisScript compiler");
    eprintln!("usage: eris <build|run|check> <file.ers>");
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() != 2 {
        usage();
        return ExitCode::FAILURE;
    }
    let (cmd, file) = (&args[0], &args[1]);
    match cmd.as_str() {
        "build" | "run" | "check" => {
            eprintln!("eris {cmd}: not implemented yet (Phase 0 skeleton): {file}");
            ExitCode::FAILURE
        }
        _ => {
            usage();
            ExitCode::FAILURE
        }
    }
}
