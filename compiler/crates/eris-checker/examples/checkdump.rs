//! Canonical check-output dump for the Phase 11 Stage 3 differential
//! harness.
//!
//! Usage: `checkdump <file> <display-name>`
//!
//! Parses `<file>` with the Rust parser; on parse failure prints the
//! same `ERRORS <n>` block the parser's `astdump` example uses. On
//! success runs `check_with_output` and prints:
//!
//! ```text
//! CHECK
//! ERRORS <n>
//! E <code> <start> <end> <line> <col> args=[k=v,...] msg=.. msgja=..
//!   help=.. helpja=.. note=.. rich=.. richja=..
//! TYPES <n>
//! Y <span-start> <type-display-escaped>          (sorted by span)
//! GEN <n>
//! G <call-span> <decl-span> <type,type,...>      (sorted by span)
//! CFN <n>
//! C <name> <symbol> <variadic 0/1>               (sorted by name)
//! VTY <n>
//! V <name> <field:type, ...>                     (sorted by name)
//! ```
//!
//! The ErisScript port's harness driver
//! (`selfhost/checkdump_main.ers`) prints the identical format; the
//! harness diffs the two byte-for-byte. This is harness tooling
//! only: it adds no behavior to the checker.

use eris_checker::{check_with_output, CheckOutput, Type, TypeError};
use eris_lexer::diag;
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

fn type_list(types: &[Type]) -> String {
    types.iter().map(|ty| ty.to_string()).collect::<Vec<_>>().join(", ")
}

fn dump_output(output: &CheckOutput, display: &str, source: &str) -> String {
    let mut out = String::new();
    out.push_str("CHECK\n");
    out.push_str(&format!("ERRORS {}\n", output.errors.len()));
    for error in &output.errors {
        out.push_str(&type_error_line(error, display, source));
        out.push('\n');
    }
    out.push_str(&format!("TYPES {}\n", output.expr_types.len()));
    let mut type_entries: Vec<(&usize, &Type)> = output.expr_types.iter().collect();
    type_entries.sort_by_key(|(span, _)| **span);
    for (span, ty) in type_entries {
        out.push_str(&format!("Y {} {}\n", span, esc(&ty.to_string())));
    }
    out.push_str(&format!("GEN {}\n", output.generic_calls.len()));
    let mut gen_entries: Vec<(&usize, &(usize, Vec<Type>))> =
        output.generic_calls.iter().collect();
    gen_entries.sort_by_key(|(span, _)| **span);
    for (span, (decl_span, args)) in gen_entries {
        out.push_str(&format!("G {} {} {}\n", span, decl_span, esc(&type_list(args))));
    }
    out.push_str(&format!("CFN {}\n", output.c_functions.len()));
    let mut cfn_entries: Vec<(&String, &eris_checker::CFnInfo)> =
        output.c_functions.iter().collect();
    cfn_entries.sort_by_key(|(name, _)| name.as_str());
    for (name, info) in cfn_entries {
        out.push_str(&format!(
            "C {} {} {}\n",
            esc(name),
            esc(&info.symbol),
            if info.variadic { 1 } else { 0 }
        ));
    }
    out.push_str(&format!("VTY {}\n", output.value_types.len()));
    let mut vty_entries: Vec<(&String, &Vec<(String, Type)>)> =
        output.value_types.iter().collect();
    vty_entries.sort_by_key(|(name, _)| name.as_str());
    for (name, fields) in vty_entries {
        let field_list = fields
            .iter()
            .map(|(field_name, ty)| format!("{}:{}", field_name, ty))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("V {} {}\n", esc(name), esc(&field_list)));
    }
    out
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() != 3 {
        eprintln!("usage: checkdump <file> <display-name>");
        std::process::exit(2);
    }
    let source = std::fs::read_to_string(&argv[1]).expect("cannot read input file");
    let display = &argv[2];
    match eris_parser::parse(&source) {
        Ok(program) => {
            let output = check_with_output(&program);
            print!("{}", dump_output(&output, display, &source));
        }
        Err(errors) => {
            println!("ERRORS {}", errors.len());
            for error in &errors {
                println!("{}", parse_error_line(error, display, &source));
            }
        }
    }
}
