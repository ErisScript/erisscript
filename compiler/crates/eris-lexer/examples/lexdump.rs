//! Canonical lexer dump for the Phase 11 Stage 1 differential harness.
//!
//! Usage: `lexdump <file> <display-name>`
//!
//! Tokenizes `<file>` with the Rust lexer and prints a canonical dump:
//! one line per token (`T <kind> <start> <end> <line> <col> <nb>`
//! plus an escaped payload for payload-carrying kinds), then an
//! `ERRORS <n>` line and one line per error with its code, span,
//! args, stored message, localized (en/ja) message and help per the
//! CLI's fallback rules, and the rich rendering in both languages
//! (newlines escaped). The ErisScript port's harness driver
//! (`selfhost/lexdump_main.ers`) prints the identical format; the
//! harness diffs the two byte-for-byte.
//!
//! This is harness tooling only: it adds no behavior to the lexer.

use eris_lexer::diag;
use eris_lexer::{tokenize, LexError, TokenKind};

/// Canonical escaping: backslash, \n, \r, \t are escaped; other
/// control characters (below U+0020, and U+007F) become `\u{hex}`
/// with lowercase hex and no leading zeros; everything else is
/// emitted raw.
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

fn kind_name(kind: &TokenKind) -> &'static str {
    match kind {
        TokenKind::Ident(_) => "Ident",
        TokenKind::Let => "Let",
        TokenKind::Const => "Const",
        TokenKind::Var => "Var",
        TokenKind::Function => "Function",
        TokenKind::Return => "Return",
        TokenKind::If => "If",
        TokenKind::Else => "Else",
        TokenKind::For => "For",
        TokenKind::While => "While",
        TokenKind::Do => "Do",
        TokenKind::Break => "Break",
        TokenKind::Continue => "Continue",
        TokenKind::Class => "Class",
        TokenKind::Interface => "Interface",
        TokenKind::Extends => "Extends",
        TokenKind::Import => "Import",
        TokenKind::Export => "Export",
        TokenKind::From => "From",
        TokenKind::Async => "Async",
        TokenKind::Await => "Await",
        TokenKind::Try => "Try",
        TokenKind::Catch => "Catch",
        TokenKind::Finally => "Finally",
        TokenKind::Throw => "Throw",
        TokenKind::New => "New",
        TokenKind::This => "This",
        TokenKind::Super => "Super",
        TokenKind::Switch => "Switch",
        TokenKind::Case => "Case",
        TokenKind::Default => "Default",
        TokenKind::Type => "Type",
        TokenKind::Of => "Of",
        TokenKind::In => "In",
        TokenKind::Instanceof => "Instanceof",
        TokenKind::Typeof => "Typeof",
        TokenKind::Static => "Static",
        TokenKind::True => "True",
        TokenKind::False => "False",
        TokenKind::Null => "Null",
        TokenKind::IntLit(_) => "IntLit",
        TokenKind::FloatLit(_) => "FloatLit",
        TokenKind::StringLit(_) => "StringLit",
        TokenKind::TemplateHead(_) => "TemplateHead",
        TokenKind::TemplateMiddle(_) => "TemplateMiddle",
        TokenKind::TemplateTail(_) => "TemplateTail",
        TokenKind::TemplateSubStart => "TemplateSubStart",
        TokenKind::TemplateSubEnd => "TemplateSubEnd",
        TokenKind::LParen => "LParen",
        TokenKind::RParen => "RParen",
        TokenKind::LBrace => "LBrace",
        TokenKind::RBrace => "RBrace",
        TokenKind::LBracket => "LBracket",
        TokenKind::RBracket => "RBracket",
        TokenKind::Semicolon => "Semicolon",
        TokenKind::Comma => "Comma",
        TokenKind::Dot => "Dot",
        TokenKind::Spread => "Spread",
        TokenKind::OptionalChain => "OptionalChain",
        TokenKind::Question => "Question",
        TokenKind::Nullish => "Nullish",
        TokenKind::NullishAssign => "NullishAssign",
        TokenKind::Colon => "Colon",
        TokenKind::Arrow => "Arrow",
        TokenKind::Assign => "Assign",
        TokenKind::EqEq => "EqEq",
        TokenKind::NotEq => "NotEq",
        TokenKind::StrictEq => "StrictEq",
        TokenKind::StrictNotEq => "StrictNotEq",
        TokenKind::Lt => "Lt",
        TokenKind::Gt => "Gt",
        TokenKind::LtEq => "LtEq",
        TokenKind::GtEq => "GtEq",
        TokenKind::Plus => "Plus",
        TokenKind::Minus => "Minus",
        TokenKind::Star => "Star",
        TokenKind::Slash => "Slash",
        TokenKind::Percent => "Percent",
        TokenKind::StarStar => "StarStar",
        TokenKind::PlusPlus => "PlusPlus",
        TokenKind::MinusMinus => "MinusMinus",
        TokenKind::PlusAssign => "PlusAssign",
        TokenKind::MinusAssign => "MinusAssign",
        TokenKind::StarAssign => "StarAssign",
        TokenKind::SlashAssign => "SlashAssign",
        TokenKind::PercentAssign => "PercentAssign",
        TokenKind::StarStarAssign => "StarStarAssign",
        TokenKind::AndAnd => "AndAnd",
        TokenKind::OrOr => "OrOr",
        TokenKind::Bang => "Bang",
        TokenKind::Tilde => "Tilde",
        TokenKind::Amp => "Amp",
        TokenKind::Pipe => "Pipe",
        TokenKind::Caret => "Caret",
        TokenKind::ShiftLeft => "ShiftLeft",
        TokenKind::ShiftRight => "ShiftRight",
        TokenKind::UShiftRight => "UShiftRight",
        TokenKind::AmpAssign => "AmpAssign",
        TokenKind::PipeAssign => "PipeAssign",
        TokenKind::CaretAssign => "CaretAssign",
        TokenKind::Eof => "Eof",
    }
}

fn kind_payload(kind: &TokenKind) -> Option<&str> {
    match kind {
        TokenKind::Ident(s)
        | TokenKind::IntLit(s)
        | TokenKind::FloatLit(s)
        | TokenKind::StringLit(s)
        | TokenKind::TemplateHead(s)
        | TokenKind::TemplateMiddle(s)
        | TokenKind::TemplateTail(s) => Some(s),
        _ => None,
    }
}

/// The CLI's localization rule (eris-cli `localized`): catalog
/// message for `lang`, else the stored message; catalog help for
/// `lang`, else the stored help.
fn localized(err: &LexError, lang: &str) -> (String, Option<String>) {
    let message = diag::message_for(err.code, &err.args, lang)
        .unwrap_or_else(|| err.message.clone());
    let help = diag::help_for(err.code, &err.args, lang)
        .map(|h| h.to_string())
        .or_else(|| err.help.clone());
    (message, help)
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() != 3 {
        eprintln!("usage: lexdump <file> <display-name>");
        std::process::exit(2);
    }
    let source = std::fs::read_to_string(&argv[1]).expect("cannot read input file");
    let display = &argv[2];
    let (tokens, errors) = tokenize(&source);
    let mut out = String::new();
    for t in &tokens {
        out.push_str(&format!(
            "T {} {} {} {} {} {}",
            kind_name(&t.kind),
            t.span.start,
            t.span.end,
            t.span.line,
            t.span.col,
            if t.newline_before { 1 } else { 0 },
        ));
        if let Some(payload) = kind_payload(&t.kind) {
            out.push(' ');
            out.push_str(&esc(payload));
        }
        out.push('\n');
    }
    out.push_str(&format!("ERRORS {}\n", errors.len()));
    for e in &errors {
        let args: Vec<String> = e
            .args
            .iter()
            .map(|(k, v)| format!("{}={}", k, esc(v)))
            .collect();
        let (msg_en, help_en) = localized(e, "en");
        let (msg_ja, help_ja) = localized(e, "ja");
        let rich_en = diag::render_rich(
            display,
            &source,
            e.span,
            e.code,
            &msg_en,
            help_en.as_deref(),
            e.note.as_deref(),
        );
        let rich_ja = diag::render_rich(
            display,
            &source,
            e.span,
            e.code,
            &msg_ja,
            help_ja.as_deref(),
            e.note.as_deref(),
        );
        out.push_str(&format!(
            "E {} {} {} {} {} args=[{}] msg={} msgja={} help={} helpja={} rich={} richja={}\n",
            e.code,
            e.span.start,
            e.span.end,
            e.span.line,
            e.span.col,
            args.join(","),
            esc(&e.message),
            esc(&msg_ja),
            help_en.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
            help_ja.as_deref().map(esc).unwrap_or_else(|| "-".to_string()),
            esc(&rich_en),
            esc(&rich_ja),
        ));
    }
    print!("{out}");
}
