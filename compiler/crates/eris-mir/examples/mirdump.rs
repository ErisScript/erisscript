//! Canonical MIR dump for the Phase 11 Stage 4 differential
//! harness.
//!
//! Usage: `mirdump <file> <display-name> [full]`
//!
//! Parses `<file>` with the Rust parser; on parse failure prints
//! the same `ERRORS <n>` block the parser's `astdump` example uses.
//! On check failure prints `CHECKERRORS <n>` plus the same
//! canonical error lines (the real pipeline never lowers a program
//! with check errors). Otherwise lowers with `lower_program_raw`
//! (the lowerer proper, before the `async_lower` / `rc_opt`
//! program passes) and prints `MirProgram::dump()` verbatim; with
//! the `full` argument it lowers with `lower_program` instead —
//! the whole pipeline the CLI's `eris build --dump-mir` runs,
//! passes included (Stages 4c/4d's gate). On lowering failure
//! prints `MIRERRORS <n>` plus canonical error lines.
//!
//! The ErisScript port's harness driver
//! (`selfhost/mirdump_main.ers`) prints the identical format; the
//! harness diffs the two byte-for-byte. This is harness tooling
//! only: it adds no behavior to the MIR crate.

use eris_checker::{check_with_output, TypeError};
use eris_lexer::diag;
use eris_mir::MirError;
use eris_parser::ParseError;

/// Canonical escaping: backslash, \n, \r, \t are escaped; other
/// control characters (below U+0020, and U+007F) become `\u{hex}`
/// with lowercase hex and no leading zeros; everything else is
/// emitted raw. (Same rule as the lexer's lexdump example.)
fn esc(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

/// The CLI's localization rule (eris-cli `localized`): catalog
/// message for `lang`, else the stored message; catalog help for
/// `lang`, else the stored help.
fn localized_parts(
    code: &str,
    args: &[(String, String)],
    message: &str,
    help: &Option<String>,
    lang: &str,
) -> (String, Option<String>) {
    let message = diag::message_for(code, args, lang).unwrap_or_else(|| message.to_string());
    let help = diag::help_for(code, args, lang).or_else(|| help.clone());
    (message, help)
}

fn error_line_parts(
    code: &str,
    span: eris_lexer::Span,
    args: &[(String, String)],
    message: &str,
    help: &Option<String>,
    note: &Option<String>,
    display: &str,
    source: &str,
) -> String {
    let arg_parts: Vec<String> =
        args.iter().map(|(k, v)| format!("{}={}", k, esc(v))).collect();
    let (msg_en, help_en) = localized_parts(code, args, message, help, "en");
    let (msg_ja, help_ja) = localized_parts(code, args, message, help, "ja");
    let rich_en = diag::render_rich(
        display,
        source,
        span,
        code,
        &msg_en,
        help_en.as_deref(),
        note.as_deref(),
    );
    let rich_ja = diag::render_rich(
        display,
        source,
        span,
        code,
        &msg_ja,
        help_ja.as_deref(),
        note.as_deref(),
    );
    format!(
        "E {} {} {} {} {} args=[{}] msg={} msgja={} help={} helpja={} note={} rich={} richja={}",
        code,
        span.start,
        span.end,
        span.line,
        span.col,
        arg_parts.join(","),
        esc(message),
        esc(&msg_ja),
        help_en.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        help_ja.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        note.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
        esc(&rich_en),
        esc(&rich_ja),
    )
}

fn parse_error_line(err: &ParseError, display: &str, source: &str) -> String {
    error_line_parts(
        err.code,
        err.span,
        &err.args,
        &err.message,
        &err.help,
        &err.note,
        display,
        source,
    )
}

fn type_error_line(err: &TypeError, display: &str, source: &str) -> String {
    error_line_parts(
        err.code,
        err.span,
        &err.args,
        &err.message,
        &err.help,
        &err.note,
        display,
        source,
    )
}

fn mir_error_line(err: &MirError, display: &str, source: &str) -> String {
    error_line_parts(
        err.code,
        err.span,
        &err.args,
        &err.message,
        &err.help,
        &err.note,
        display,
        source,
    )
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() != 3 && !(argv.len() == 4 && argv[3] == "full") {
        eprintln!("usage: mirdump <file> <display-name> [full]");
        std::process::exit(2);
    }
    let full = argv.len() == 4;
    let source = std::fs::read_to_string(&argv[1]).expect("cannot read input file");
    let display = &argv[2];
    match eris_parser::parse(&source) {
        Ok(program) => {
            let output = check_with_output(&program);
            if !output.errors.is_empty() {
                println!("CHECKERRORS {}", output.errors.len());
                for error in &output.errors {
                    println!("{}", type_error_line(error, display, &source));
                }
                return;
            }
            let lowered = if full {
                eris_mir::lower_program(&program, &output)
            } else {
                eris_mir::lower_program_raw(&program, &output)
            };
            match lowered {
                Ok(mir) => {
                    print!("{}", mir.dump());
                }
                Err(errors) => {
                    println!("MIRERRORS {}", errors.len());
                    for error in &errors {
                        println!("{}", mir_error_line(error, display, &source));
                    }
                }
            }
        }
        Err(errors) => {
            println!("ERRORS {}", errors.len());
            for error in &errors {
                println!("{}", parse_error_line(error, display, &source));
            }
        }
    }
}
