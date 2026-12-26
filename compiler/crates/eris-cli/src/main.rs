//! `eris` CLI (PLAN.md Phase 4): build / run / check for ErisScript.
//!
//! - `eris check <file.ers>` — lex, parse and type-check only; errors are
//!   printed as `file:line:col: message` and the exit code is non-zero.
//! - `eris build <file.ers> [-o <out>]` — full pipeline to a native
//!   binary (LLVM object + the runtime staticlib, linked with `cc`).
//! - `eris run <file.ers>` — build into a temporary file, execute it and
//!   forward its exit code.
//!
//! Runtime library lookup (`liberis_runtime.a`), in order:
//! 1. the `ERIS_RUNTIME` environment variable (path to the file),
//! 2. next to the `eris` executable,
//! 3. `<exe dir>/../../../runtime/target/{debug,release}/` — the repo
//!    layout, where the executable lives in `compiler/target/<profile>/`,
//! 4. `runtime/target/{debug,release}/` relative to the working directory.
//! If a runtime crate directory is found (via 3 or 4) but the library is
//! missing, the CLI builds it once with `cargo build` and retries.

use eris_lexer::Span;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn usage() {
    eprintln!("eris — ErisScript compiler");
    eprintln!("usage:");
    eprintln!("  eris check <file.ers>");
    eprintln!("  eris build <file.ers> [-o <output>]");
    eprintln!("  eris run <file.ers>");
}

fn report(path: &Path, span: Span, message: &str) {
    eprintln!("{}:{}:{}: error: {}", path.display(), span.line, span.col, message);
}

struct Frontend {
    program: eris_parser::Program,
    output: eris_checker::CheckOutput,
}

/// Lex + parse + check. On any error, print all of them and return None.
fn frontend(path: &Path) -> Option<Frontend> {
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(e) => {
            eprintln!("{}: error: cannot read file: {e}", path.display());
            return None;
        }
    };
    let program = match eris_parser::parse(&source) {
        Ok(program) => program,
        Err(errors) => {
            for error in &errors {
                report(path, error.span, &error.message);
            }
            return None;
        }
    };
    let output = eris_checker::check_with_output(&program);
    if !output.errors.is_empty() {
        for error in &output.errors {
            report(path, error.span, &error.message);
        }
        return None;
    }
    Some(Frontend { program, output })
}

fn find_runtime() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_path) = env::var("ERIS_RUNTIME") {
        candidates.push(PathBuf::from(env_path));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("liberis_runtime.a"));
            for profile in ["debug", "release"] {
                candidates.push(
                    dir.join("../../../runtime/target")
                        .join(profile)
                        .join("liberis_runtime.a"),
                );
            }
        }
    }
    for profile in ["debug", "release"] {
        candidates.push(
            PathBuf::from("runtime/target").join(profile).join("liberis_runtime.a"),
        );
    }
    for candidate in &candidates {
        if candidate.exists() {
            return Some(candidate.clone());
        }
    }
    // Auto-build: find a runtime crate directory near the candidates and
    // build it once, then look again.
    let mut crate_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            crate_dirs.push(dir.join("../../../runtime"));
        }
    }
    crate_dirs.push(PathBuf::from("runtime"));
    for dir in crate_dirs {
        if dir.join("Cargo.toml").exists() {
            eprintln!("eris: building the runtime library in {} ...", dir.display());
            let mut cargo = Command::new("cargo");
            cargo.arg("build").current_dir(&dir);
            // `cargo` may live in ~/.cargo/bin without being on PATH.
            if let Ok(home) = env::var("HOME") {
                let path = env::var("PATH").unwrap_or_default();
                cargo.env("PATH", format!("{home}/.cargo/bin:{path}"));
            }
            match cargo.status() {
                Ok(status) if status.success() => {}
                _ => continue,
            }
            for profile in ["debug", "release"] {
                let lib = dir.join("target").join(profile).join("liberis_runtime.a");
                if lib.exists() {
                    return Some(lib);
                }
            }
        }
    }
    None
}

/// Compile to a native binary at `out`. Returns true on success.
fn build_to(path: &Path, out: &Path) -> bool {
    let Some(front) = frontend(path) else { return false };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "eris_out".to_string());
    let obj = env::temp_dir().join(format!("eris-{}-{stem}.o", std::process::id()));
    let module_name = stem.clone();
    if let Err(errors) =
        eris_codegen::compile_to_object(&front.program, &front.output, &module_name, &obj)
    {
        for error in &errors {
            report(path, error.span, &error.message);
        }
        return false;
    }
    let Some(runtime) = find_runtime() else {
        eprintln!(
            "error: liberis_runtime.a not found; build it with `cargo build` in the \
             runtime/ directory or set ERIS_RUNTIME to its path"
        );
        let _ = std::fs::remove_file(&obj);
        return false;
    };
    let status = Command::new("cc")
        .arg(&obj)
        .arg(&runtime)
        .arg("-o")
        .arg(out)
        .arg("-lpthread")
        .arg("-ldl")
        .arg("-lm")
        .status();
    let _ = std::fs::remove_file(&obj);
    match status {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("error: linking failed (cc exited with {status})");
            false
        }
        Err(e) => {
            eprintln!("error: cannot run `cc`: {e}");
            false
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 {
        usage();
        return ExitCode::FAILURE;
    }
    let cmd = args[0].as_str();
    let file = PathBuf::from(&args[1]);
    match cmd {
        "check" => {
            if frontend(&file).is_some() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "build" => {
            let out = if args.len() >= 4 && args[2] == "-o" {
                PathBuf::from(&args[3])
            } else if args.len() == 2 {
                file.with_extension("")
            } else {
                usage();
                return ExitCode::FAILURE;
            };
            if build_to(&file, &out) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "run" => {
            let bin = env::temp_dir().join(format!("eris-run-{}", std::process::id()));
            if !build_to(&file, &bin) {
                return ExitCode::FAILURE;
            }
            let status = Command::new(&bin).status();
            let _ = std::fs::remove_file(&bin);
            match status {
                Ok(status) => match status.code() {
                    Some(code) => {
                        if (0..=255).contains(&code) {
                            ExitCode::from(code as u8)
                        } else {
                            ExitCode::FAILURE
                        }
                    }
                    None => ExitCode::FAILURE,
                },
                Err(e) => {
                    eprintln!("error: cannot execute {}: {e}", bin.display());
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            usage();
            ExitCode::FAILURE
        }
    }
}
