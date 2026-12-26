//! ErisScript lexer (PLAN.md Phase 1).
//!
//! Turns source text into a token stream. Every token carries a byte span and
//! a 1-based line/column so later phases can point errors at the source.
//! `newline_before` records whether a line break preceded the token; the
//! parser's simplified ASI (automatic semicolon insertion) relies on it.
//!
//! Notes:
//! - Regex literals are NOT lexed here: `/` is always an operator token.
//!   Deciding regex-vs-division needs parser context and lands with the
//!   parser phase if literal support is adopted.
//! - Template literals are lexed as TemplateHead / TemplateMiddle /
//!   TemplateTail with `${` emitted as TemplateSubStart; the matching `}`
//!   of a substitution is emitted as TemplateSubEnd (tracked with a stack).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Ident(String),
    // Keywords
    Let,
    Const,
    Var,
    Function,
    Return,
    If,
    Else,
    For,
    While,
    Do,
    Break,
    Continue,
    Class,
    Interface,
    Extends,
    Import,
    Export,
    From,
    Async,
    Await,
    Try,
    Catch,
    Finally,
    Throw,
    New,
    This,
    Super,
    Switch,
    Case,
    Default,
    Type,
    Of,
    In,
    Instanceof,
    Typeof,
    Static,
    True,
    False,
    Null,
    // Literals
    IntLit(String),
    FloatLit(String),
    StringLit(String),
    TemplateHead(String),
    TemplateMiddle(String),
    TemplateTail(String),
    TemplateSubStart, // ${
    TemplateSubEnd,   // } closing a template substitution
    // Punctuators
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Comma,
    Dot,
    Spread,        // ...
    OptionalChain, // ?.
    Question,
    Nullish,       // ??
    NullishAssign, // ??=
    Colon,
    Arrow,         // =>
    Assign,        // =
    EqEq,          // == (tokenized so the parser can reject it with guidance)
    NotEq,         // !=
    StrictEq,      // ===
    StrictNotEq,   // !==
    Lt,
    Gt,
    LtEq,
    GtEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar, // **
    PlusPlus,
    MinusMinus,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    StarStarAssign,
    AndAnd, // &&
    OrOr,   // ||
    Bang,   // !
    Tilde,  // ~
    Amp,    // &
    Pipe,   // |
    Caret,  // ^
    ShiftLeft,   // <<
    ShiftRight,  // >>
    UShiftRight, // >>>
    AmpAssign,
    PipeAssign,
    CaretAssign,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    pub newline_before: bool,
}

pub mod diag;

#[derive(Debug, Clone, PartialEq)]
pub struct LexError {
    pub message: String,
    pub span: Span,
    /// Stable diagnostic code (SPEC §7.5), e.g. "E1001".
    pub code: &'static str,
    /// Named arguments for the catalog template of `code`.
    pub args: Vec<(String, String)>,
    pub help: Option<String>,
    pub note: Option<String>,
}

impl LexError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        LexError {
            message: message.into(),
            span,
            code: "E1000",
            args: Vec::new(),
            help: None,
            note: None,
        }
    }

    pub fn coded(
        code: &'static str,
        args: Vec<(String, String)>,
        span: Span,
    ) -> Self {
        let message = diag::message_for(code, &args, "en")
            .unwrap_or_else(|| code.to_string());
        LexError { message, span, code, args, help: None, note: None }
    }
}

struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    line: u32,
    col: u32,
    tokens: Vec<Token>,
    errors: Vec<LexError>,
    /// Brace depth at each open template substitution; when a `}` returns the
    /// current depth to the recorded value it closes the substitution.
    template_stack: Vec<u32>,
    brace_depth: u32,
}

pub fn tokenize(source: &str) -> (Vec<Token>, Vec<LexError>) {
    let mut lx = Lexer {
        src: source.as_bytes(),
        text: source,
        pos: 0,
        line: 1,
        col: 1,
        tokens: Vec::new(),
        errors: Vec::new(),
        template_stack: Vec::new(),
        brace_depth: 0,
    };
    lx.run();
    (lx.tokens, lx.errors)
}

impl<'a> Lexer<'a> {
    fn span_from(&self, start: usize, line: u32, col: u32) -> Span {
        Span { start, end: self.pos, line, col }
    }

    fn error_coded(
        &mut self,
        code: &'static str,
        args: Vec<(String, String)>,
        start: usize,
        line: u32,
        col: u32,
    ) {
        let span = self.span_from(start, line, col);
        self.errors.push(LexError::coded(code, args, span));
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<u8> {
        self.src.get(self.pos + n).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(b)
    }

    fn bump_str(&mut self, s: &str) {
        for _ in s.bytes() {
            self.bump();
        }
    }

    fn emit(&mut self, kind: TokenKind, start: usize, line: u32, col: u32, newline_before: bool) {
        let span = self.span_from(start, line, col);
        self.tokens.push(Token { kind, span, newline_before });
    }

    fn run(&mut self) {
        let mut newline_before = false;
        loop {
            // Skip whitespace and comments, tracking newlines.
            loop {
                match self.peek() {
                    Some(b' ') | Some(b'\t') | Some(b'\r') => {
                        self.bump();
                    }
                    Some(b'\n') => {
                        self.bump();
                        newline_before = true;
                    }
                    Some(b'/') if self.peek_at(1) == Some(b'/') => {
                        while let Some(b) = self.peek() {
                            if b == b'\n' {
                                break;
                            }
                            self.bump();
                        }
                    }
                    Some(b'/') if self.peek_at(1) == Some(b'*') => {
                        let (s, l, c) = (self.pos, self.line, self.col);
                        self.bump();
                        self.bump();
                        let mut closed = false;
                        while let Some(b) = self.peek() {
                            if b == b'\n' {
                                newline_before = true;
                            }
                            if b == b'*' && self.peek_at(1) == Some(b'/') {
                                self.bump();
                                self.bump();
                                closed = true;
                                break;
                            }
                            self.bump();
                        }
                        if !closed {
                            self.error_coded("E1003", Vec::new(), s, l, c);
                        }
                    }
                    _ => break,
                }
            }
            let Some(b) = self.peek() else {
                let (s, l, c) = (self.pos, self.line, self.col);
                self.emit(TokenKind::Eof, s, l, c, newline_before);
                return;
            };
            let (start, line, col) = (self.pos, self.line, self.col);
            let nb = newline_before;
            newline_before = false;
            match b {
                b'0'..=b'9' => self.lex_number(start, line, col, nb),
                b'\'' | b'"' => self.lex_string(start, line, col, nb),
                b'`' => self.lex_template(start, line, col, nb, true),
                _ if is_ident_start(self.current_char()) => {
                    self.lex_ident_or_keyword(start, line, col, nb)
                }
                _ => self.lex_punct(start, line, col, nb),
            }
        }
    }

    fn current_char(&self) -> char {
        // The byte cursor can sit inside a multi-byte char: the
        // unknown-escape fallback in `lex_escape` consumes a single
        // byte of the escaped char (keeping that byte as a char, as
        // JS does), which leaves `pos` mid-char. Slicing there
        // panics ("byte index is not a char boundary"), so decode
        // the char that CONTAINS the cursor; the caller's bump loop
        // then re-consumes the char's remaining bytes. At a char
        // boundary — every other call site — this is exactly the
        // next char.
        let mut start = self.pos;
        while start > 0 && !self.text.is_char_boundary(start) {
            start -= 1;
        }
        self.text[start..].chars().next().unwrap_or('\0')
    }

    fn lex_number(&mut self, start: usize, line: u32, col: u32, nb: bool) {
        let mut is_float = false;
        if self.peek() == Some(b'0')
            && matches!(self.peek_at(1), Some(b'x') | Some(b'X') | Some(b'b') | Some(b'B') | Some(b'o') | Some(b'O'))
        {
            self.bump();
            self.bump();
            while let Some(b) = self.peek() {
                if b.is_ascii_alphanumeric() || b == b'_' {
                    self.bump();
                } else {
                    break;
                }
            }
            let raw = self.text[start..self.pos].to_string();
            self.emit(TokenKind::IntLit(raw), start, line, col, nb);
            return;
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.bump();
            } else {
                break;
            }
        }
        // Fraction: '.' must be followed by a digit (else it's member access).
        if self.peek() == Some(b'.')
            && self.peek_at(1).map(|b| b.is_ascii_digit()).unwrap_or(false)
        {
            is_float = true;
            self.bump();
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.bump();
                } else {
                    break;
                }
            }
        }
        // Exponent
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            let save = (self.pos, self.line, self.col);
            self.bump();
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.bump();
            }
            if self.peek().map(|b| b.is_ascii_digit()).unwrap_or(false) {
                is_float = true;
                while let Some(b) = self.peek() {
                    if b.is_ascii_digit() || b == b'_' {
                        self.bump();
                    } else {
                        break;
                    }
                }
            } else {
                self.pos = save.0;
                self.line = save.1;
                self.col = save.2;
            }
        }
        let raw = self.text[start..self.pos].to_string();
        let kind = if is_float { TokenKind::FloatLit(raw) } else { TokenKind::IntLit(raw) };
        self.emit(kind, start, line, col, nb);
    }

    fn lex_string(&mut self, start: usize, line: u32, col: u32, nb: bool) {
        let quote = self.bump().unwrap();
        let mut out = String::new();
        loop {
            match self.peek() {
                None => {
                    self.error_coded("E1001", Vec::new(), start, line, col);
                    break;
                }
                Some(b'\n') => {
                    self.error_coded("E1001", Vec::new(), start, line, col);
                    break;
                }
                Some(b) if b == quote => {
                    self.bump();
                    break;
                }
                Some(b'\\') => {
                    self.bump();
                    self.lex_escape(&mut out, start, line, col);
                }
                Some(_) => {
                    let ch = self.current_char();
                    out.push(ch);
                    for _ in 0..ch.len_utf8() {
                        self.bump();
                    }
                }
            }
        }
        self.emit(TokenKind::StringLit(out), start, line, col, nb);
    }

    fn lex_escape(&mut self, out: &mut String, start: usize, line: u32, col: u32) {
        match self.bump() {
            Some(b'n') => out.push('\n'),
            Some(b't') => out.push('\t'),
            Some(b'r') => out.push('\r'),
            Some(b'0') => out.push('\0'),
            Some(b'\\') => out.push('\\'),
            Some(b'\'') => out.push('\''),
            Some(b'"') => out.push('"'),
            Some(b'`') => out.push('`'),
            Some(b'\n') => {} // line continuation
            Some(b'x') => {
                let hex: String = (0..2).filter_map(|_| self.bump().map(|b| b as char)).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => self.error_coded("E1004", Vec::new(), start, line, col),
                }
            }
            Some(b'u') => {
                if self.peek() == Some(b'{') {
                    self.bump();
                    let mut hex = String::new();
                    while let Some(b) = self.peek() {
                        if b == b'}' {
                            break;
                        }
                        hex.push(b as char);
                        self.bump();
                    }
                    self.bump(); // }
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        None => self.error_coded("E1006", Vec::new(), start, line, col),
                    }
                } else {
                    let hex: String =
                        (0..4).filter_map(|_| self.bump().map(|b| b as char)).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        None => self.error_coded("E1005", Vec::new(), start, line, col),
                    }
                }
            }
            Some(other) => {
                // Unknown escape: keep the character, as JS does for most.
                out.push(other as char);
            }
            None => self.error_coded("E1007", Vec::new(), start, line, col),
        }
    }

    /// Lexes one chunk of a template literal. With `first = true` the opening
    /// backtick is at the cursor; otherwise we resume after a substitution's
    /// closing `}`.
    fn lex_template(&mut self, start: usize, line: u32, col: u32, nb: bool, first: bool) {
        if first {
            self.bump(); // opening backtick
        }
        let mut out = String::new();
        loop {
            match self.peek() {
                None => {
                    self.error_coded("E1002", Vec::new(), start, line, col);
                    self.emit(TokenKind::TemplateTail(out), start, line, col, nb);
                    return;
                }
                Some(b'`') => {
                    self.bump();
                    self.emit(TokenKind::TemplateTail(out), start, line, col, nb);
                    return;
                }
                Some(b'$') if self.peek_at(1) == Some(b'{') => {
                    self.bump();
                    self.bump();
                    let kind = if first {
                        TokenKind::TemplateHead(out)
                    } else {
                        TokenKind::TemplateMiddle(out)
                    };
                    self.emit(kind, start, line, col, nb);
                    let (s, l, c) = (self.pos, self.line, self.col);
                    self.emit(TokenKind::TemplateSubStart, s, l, c, false);
                    self.template_stack.push(self.brace_depth);
                    return;
                }
                Some(b'\\') => {
                    self.bump();
                    self.lex_escape(&mut out, start, line, col);
                }
                Some(_) => {
                    let ch = self.current_char();
                    out.push(ch);
                    for _ in 0..ch.len_utf8() {
                        self.bump();
                    }
                }
            }
        }
    }

    fn lex_ident_or_keyword(&mut self, start: usize, line: u32, col: u32, nb: bool) {
        while let Some(ch) = self.text[self.pos..].chars().next() {
            if is_ident_continue(ch) {
                for _ in 0..ch.len_utf8() {
                    self.bump();
                }
            } else {
                break;
            }
        }
        let word = &self.text[start..self.pos];
        let kind = match word {
            "let" => TokenKind::Let,
            "const" => TokenKind::Const,
            "var" => TokenKind::Var,
            "function" => TokenKind::Function,
            "return" => TokenKind::Return,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "for" => TokenKind::For,
            "while" => TokenKind::While,
            "do" => TokenKind::Do,
            "break" => TokenKind::Break,
            "continue" => TokenKind::Continue,
            "class" => TokenKind::Class,
            "interface" => TokenKind::Interface,
            "extends" => TokenKind::Extends,
            "import" => TokenKind::Import,
            "export" => TokenKind::Export,
            "from" => TokenKind::From,
            "async" => TokenKind::Async,
            "await" => TokenKind::Await,
            "try" => TokenKind::Try,
            "catch" => TokenKind::Catch,
            "finally" => TokenKind::Finally,
            "throw" => TokenKind::Throw,
            "new" => TokenKind::New,
            "this" => TokenKind::This,
            "super" => TokenKind::Super,
            "switch" => TokenKind::Switch,
            "case" => TokenKind::Case,
            "default" => TokenKind::Default,
            "type" => TokenKind::Type,
            "of" => TokenKind::Of,
            "in" => TokenKind::In,
            "instanceof" => TokenKind::Instanceof,
            "typeof" => TokenKind::Typeof,
            "static" => TokenKind::Static,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "null" => TokenKind::Null,
            _ => TokenKind::Ident(word.to_string()),
        };
        self.emit(kind, start, line, col, nb);
    }

    fn lex_punct(&mut self, start: usize, line: u32, col: u32, nb: bool) {
        let rest = &self.text[self.pos..];
        // `}` closing a template substitution resumes template lexing.
        if rest.starts_with('}')
            && !self.template_stack.is_empty()
            && self.brace_depth == *self.template_stack.last().unwrap()
        {
            self.template_stack.pop();
            self.bump(); // }
            self.emit(TokenKind::TemplateSubEnd, start, line, col, nb);
            let (s, l, c) = (self.pos, self.line, self.col);
            self.lex_template(s, l, c, false, false);
            return;
        }
        let ops: &[(&str, TokenKind)] = &[
            ("...", TokenKind::Spread),
            ("===", TokenKind::StrictEq),
            ("!==", TokenKind::StrictNotEq),
            (">>>", TokenKind::UShiftRight),
            ("**=", TokenKind::StarStarAssign),
            ("??=", TokenKind::NullishAssign),
            ("<<", TokenKind::ShiftLeft),
            (">>", TokenKind::ShiftRight),
            ("**", TokenKind::StarStar),
            ("??", TokenKind::Nullish),
            ("?.", TokenKind::OptionalChain),
            ("=>", TokenKind::Arrow),
            ("==", TokenKind::EqEq),
            ("!=", TokenKind::NotEq),
            ("<=", TokenKind::LtEq),
            (">=", TokenKind::GtEq),
            ("++", TokenKind::PlusPlus),
            ("--", TokenKind::MinusMinus),
            ("+=", TokenKind::PlusAssign),
            ("-=", TokenKind::MinusAssign),
            ("*=", TokenKind::StarAssign),
            ("/=", TokenKind::SlashAssign),
            ("%=", TokenKind::PercentAssign),
            ("&&", TokenKind::AndAnd),
            ("||", TokenKind::OrOr),
            ("&=", TokenKind::AmpAssign),
            ("|=", TokenKind::PipeAssign),
            ("^=", TokenKind::CaretAssign),
            ("(", TokenKind::LParen),
            (")", TokenKind::RParen),
            ("{", TokenKind::LBrace),
            ("}", TokenKind::RBrace),
            ("[", TokenKind::LBracket),
            ("]", TokenKind::RBracket),
            (";", TokenKind::Semicolon),
            (",", TokenKind::Comma),
            (".", TokenKind::Dot),
            ("?", TokenKind::Question),
            (":", TokenKind::Colon),
            ("=", TokenKind::Assign),
            ("<", TokenKind::Lt),
            (">", TokenKind::Gt),
            ("+", TokenKind::Plus),
            ("-", TokenKind::Minus),
            ("*", TokenKind::Star),
            ("/", TokenKind::Slash),
            ("%", TokenKind::Percent),
            ("!", TokenKind::Bang),
            ("~", TokenKind::Tilde),
            ("&", TokenKind::Amp),
            ("|", TokenKind::Pipe),
            ("^", TokenKind::Caret),
        ];
        for (text, kind) in ops {
            if rest.starts_with(text) {
                if *text == "{" {
                    self.brace_depth += 1;
                } else if *text == "}" {
                    self.brace_depth = self.brace_depth.saturating_sub(1);
                }
                self.bump_str(text);
                self.emit(kind.clone(), start, line, col, nb);
                return;
            }
        }
        let ch = self.current_char();
        self.error_coded("E1008", vec![("char".to_string(), ch.to_string())], start, line, col);
        for _ in 0..ch.len_utf8() {
            self.bump();
        }
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        let (tokens, errors) = tokenize(src);
        assert!(errors.is_empty(), "lex errors in {src:?}: {errors:?}");
        tokens.into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn keywords_and_idents() {
        assert_eq!(
            kinds("let count = 0"),
            vec![
                TokenKind::Let,
                TokenKind::Ident("count".into()),
                TokenKind::Assign,
                TokenKind::IntLit("0".into()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn operators_longest_match() {
        assert_eq!(
            kinds("a === b ??= c?.d ...e => f"),
            vec![
                TokenKind::Ident("a".into()),
                TokenKind::StrictEq,
                TokenKind::Ident("b".into()),
                TokenKind::NullishAssign,
                TokenKind::Ident("c".into()),
                TokenKind::OptionalChain,
                TokenKind::Ident("d".into()),
                TokenKind::Spread,
                TokenKind::Ident("e".into()),
                TokenKind::Arrow,
                TokenKind::Ident("f".into()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            kinds("42 3.14 1_000_000 0xFF 0b101 1e3 2.5e-2"),
            vec![
                TokenKind::IntLit("42".into()),
                TokenKind::FloatLit("3.14".into()),
                TokenKind::IntLit("1_000_000".into()),
                TokenKind::IntLit("0xFF".into()),
                TokenKind::IntLit("0b101".into()),
                TokenKind::FloatLit("1e3".into()),
                TokenKind::FloatLit("2.5e-2".into()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn strings_and_escapes() {
        assert_eq!(
            kinds(r#"'a\nb' "xA""#),
            vec![
                TokenKind::StringLit("a\nb".into()),
                TokenKind::StringLit("xA".into()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn template_with_substitution() {
        assert_eq!(
            kinds("`hi ${name} !`"),
            vec![
                TokenKind::TemplateHead("hi ".into()),
                TokenKind::TemplateSubStart,
                TokenKind::Ident("name".into()),
                TokenKind::TemplateSubEnd,
                TokenKind::TemplateTail(" !".into()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn comments_and_newlines() {
        let (tokens, errors) = tokenize("let a = 1 // hi\n/* x\ny */ a");
        assert!(errors.is_empty());
        assert_eq!(tokens[0].kind, TokenKind::Let);
        let last_ident = tokens
            .iter()
            .filter(|t| matches!(t.kind, TokenKind::Ident(_)))
            .last()
            .unwrap();
        assert!(last_ident.newline_before);
    }

    #[test]
    fn unterminated_string_is_error() {
        let (_, errors) = tokenize("'abc");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("unterminated"));
    }

    #[test]
    fn positions_are_tracked() {
        let (tokens, _) = tokenize("let\n  x");
        let x = &tokens[1];
        assert_eq!((x.span.line, x.span.col), (2, 3));
    }

    #[test]
    fn example_discord_code_tokenizes() {
        // EXAMPLE-DISCORD.md is an internal document kept local only (not in
        // the public repo), so this test skips itself on a fresh clone.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../EXAMPLE-DISCORD.md");
        let Ok(md) = std::fs::read_to_string(path) else {
            eprintln!("skipped: EXAMPLE-DISCORD.md not present (internal doc)");
            return;
        };
        let mut blocks = 0;
        let mut in_block = false;
        let mut current = String::new();
        for line in md.lines() {
            if line.starts_with("```") {
                if in_block {
                    let (_, errors) = tokenize(&current);
                    assert!(
                        errors.is_empty(),
                        "lex errors in example block: {errors:?}\n---\n{current}"
                    );
                    blocks += 1;
                    current.clear();
                }
                in_block = !in_block;
                continue;
            }
            if in_block {
                current.push_str(line);
                current.push('\n');
            }
        }
        assert!(blocks >= 1, "expected at least one code block");
    }
}
