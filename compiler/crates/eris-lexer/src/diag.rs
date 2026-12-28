//! Diagnostic catalog and rendering (SPEC §7.5).
//!
//! Every compiler error carries a stable, language-independent code
//! (`E1000` lex, `E2000` parse, `E3000` type, `E4000` codegen,
//! `E41xx` module/CLI). Error *sites* record the code plus named
//! arguments; the message text lives here in the catalog as a template
//! with `{name}` placeholders, in English by default and optionally in
//! another language selected with `--lang <code>` / `ERIS_LANG`.
//! Entries without a translation fall back to English. Generic codes
//! (`Ex000`) have no template: the site's own English message is used
//! verbatim in every language.
//!
//! Rendering produces the rich SPEC §7.5 format:
//!
//! ```text
//! main.ers:4:15: error [E3001]: type mismatch: expected `int64`, found `string`
//! const x: int = "hello";
//!                ^^^^^^^
//! help: ...
//! ```

use crate::Span;

/// One catalog entry: message templates per language.
pub struct Entry {
    pub code: &'static str,
    /// English template (the default and the fallback).
    pub en: &'static str,
    /// Japanese template, if translated.
    pub ja: Option<&'static str>,
    pub help_en: Option<&'static str>,
    pub help_ja: Option<&'static str>,
}

const fn e(
    code: &'static str,
    en: &'static str,
    ja: Option<&'static str>,
    help_en: Option<&'static str>,
    help_ja: Option<&'static str>,
) -> Entry {
    Entry { code, en, ja, help_en, help_ja }
}

pub const CATALOG: &[Entry] = &[
    // ---- Lexer (E1xxx) ---------------------------------------------
    e("E1001", "unterminated string literal", Some("文字列リテラルが閉じられていません"),
      Some("add the closing quote"), Some("閉じクォートを追加してください")),
    e("E1002", "unterminated template literal", Some("テンプレートリテラルが閉じられていません"),
      Some("add the closing backtick"), Some("閉じバッククォートを追加してください")),
    e("E1003", "unterminated block comment", Some("ブロックコメントが閉じられていません"),
      Some("add the closing `*/`"), Some("閉じ `*/` を追加してください")),
    e("E1004", "invalid \\x escape", Some("不正な \\x エスケープです"), None, None),
    e("E1005", "invalid \\u escape", Some("不正な \\u エスケープです"), None, None),
    e("E1006", "invalid \\u{...} escape", Some("不正な \\u{...} エスケープです"), None, None),
    e("E1007", "unterminated escape sequence", Some("エスケープシーケンスが閉じられていません"), None, None),
    e("E1008", "unexpected character `{char}`", Some("予期しない文字 `{char}` です"), None, None),
    // ---- Parser (E2xxx) --------------------------------------------
    e("E2001", "`==` is not supported in ErisScript; use `===` for equality",
      Some("`==` は ErisScript にはありません。`===` を使ってください"),
      Some("replace `==` with `===`"), Some("`==` を `===` に置き換えてください")),
    e("E2002", "`!=` is not supported in ErisScript; use `!==` for inequality",
      Some("`!=` は ErisScript にはありません。`!==` を使ってください"),
      Some("replace `!=` with `!==`"), Some("`!=` を `!==` に置き換えてください")),
    e("E2003", "`var` is not supported in ErisScript; use `let` or `const`",
      Some("`var` は ErisScript にはありません。`let` か `const` を使ってください"),
      Some("replace `var` with `let` (or `const` if it never changes)"),
      Some("`var` を `let`（変わらないなら `const`）に置き換えてください")),
    e("E2004", "expected an identifier", Some("識別子が必要です"), None, None),
    e("E2005", "expected `;` or a newline between statements",
      Some("文の間には `;` か改行が必要です"),
      Some("insert `;` between the statements"), Some("文の間に `;` を入れてください")),
    e("E2006", "expected an expression", Some("式が必要です"), None, None),
    e("E2007", "expected a value", Some("値が必要です"), None, None),
    // ---- Checker (E3xxx) -------------------------------------------
    e("E3001", "{context}expected `{expected}`, found `{found}`",
      Some("{context}期待した型は `{expected}`、実際の型は `{found}` です"), None, None),
    e("E3002", "unknown name `{name}`", Some("名前 `{name}` は定義されていません"),
      Some("declare `{name}` before use, or check the spelling"),
      Some("使う前に `{name}` を宣言するか、綴りを確認してください")),
    e("E3003", "{context} must be `bool`, found `{found}`; ErisScript has no truthy/falsy values",
      Some("{context}は `bool` でなければならず、実際の型は `{found}` です。ErisScript に truthy/falsy の値は存在しません"),
      Some("compare explicitly, e.g. `x !== 0`, `x !== null`, or `x.length > 0`"),
      Some("`x !== 0`、`x !== null`、`x.length > 0` のように明示的に比較してください")),
    e("E3004", "too few arguments: expected at least {expected}, found {found}",
      Some("引数が不足しています: 少なくとも {expected} 個必要ですが、{found} 個でした"), None, None),
    e("E3005", "too many arguments: expected at most {expected}, found {found}",
      Some("引数が多すぎます: 最大で {expected} 個までですが、{found} 個でした"), None, None),
    e("E3006", "this value has type `{found}` and may be null; use `?.` or narrow it with a null check first",
      Some("この値は型 `{found}` で、null の可能性があります。`?.` を使うか、先に null でないことを確認してください"),
      Some("guard it first, e.g. `if (x !== null) { ... }`, or use `x?.member`"),
      Some("先に `if (x !== null) { ... }` で確認するか、`x?.member` を使ってください")),
    e("E3007", "optional chaining (`?.`) requires a nullable (`T?`) value, found `{found}`; the value can never be null",
      Some("オプショナルチェーン（`?.`）には nullable（`T?`）な値が必要ですが、実際の型は `{found}` です"),
      Some("use `.` instead: this value cannot be null"),
      Some("この値は null にならないので、`.` を使ってください")),
    e("E3008", "`??` requires a nullable (`T?`) left operand, found `{found}`; the value can never be null, so the fallback is dead code",
      Some("`??` の左辺には nullable（`T?`）な値が必要ですが、実際の型は `{found}` です"), None, None),
    e("E3009", "`??=` requires a nullable (`T?`) target, found `{found}`; the value can never be null",
      Some("`??=` の対象には nullable（`T?`）な値が必要ですが、実際の型は `{found}` です"), None, None),
    e("E3010", "cannot assign to `const {name}`", Some("`const {name}` には代入できません"),
      Some("declare it with `let` if it needs to change"),
      Some("変更する必要があるなら `let` で宣言してください")),
    e("E3011", "`{name}` is read-only and cannot be assigned",
      Some("`{name}` は読み取り専用で、代入できません"), None, None),
    e("E3012", "`undefined` does not exist in ErisScript; use `null` (and a `T?` type) instead",
      Some("`undefined` は ErisScript には存在しません。`null`（と `T?` 型）を使ってください"), None, None),
    e("E3013", "optional call (`?.()`) requires a nullable function, found `{found}`",
      Some("オプショナル呼び出し（`?.()`）には nullable な関数が必要ですが、実際の型は `{found}` です"), None, None),
    e("E3014", "this function has type `{found}` and may be null; use `?.()` or narrow it first",
      Some("この関数は型 `{found}` で、null の可能性があります。呼び出す前に null でないことを確認してください"), None, None),
    e("E3015", "type `{ty}` has no field `{name}`", Some("型 `{ty}` にフィールド `{name}` はありません"), None, None),
    e("E3016", "type `{ty}` has no member `{name}`", Some("型 `{ty}` にメンバー `{name}` はありません"), None, None),
    e("E3017", "field `stack` of `Error` is read-only", Some("`Error` のフィールド `stack` は読み取り専用です"), None, None),
    e("E3018", "non-exhaustive switch: missing {missing}",
      Some("網羅されていない switch です: {missing} が不足しています"),
      Some("add the missing cases or a `default` case"),
      Some("不足している case か、`default` case を追加してください")),
    // ---- Codegen (E4xxx) -------------------------------------------
    e("E4001", "{what} is not supported in codegen yet",
      Some("{what} はコード生成ではまだサポートされていません"), None, None),
    e("E4002", "LLVM builder error: {detail}", Some("LLVM ビルダーのエラーです: {detail}"), None, None),
    // ---- Modules / CLI (E41xx) --------------------------------------
    e("E4101", "cannot find module `{source}` imported from `{from}`",
      Some("モジュール `{source}` が見つかりません（`{from}` から import されています）"),
      Some("check the path, or add the `.ers` extension"),
      Some("パスを確認するか、`.ers` 拡張子を付けてください")),
    e("E4102", "circular import detected: {chain}", Some("循環 import が検出されました: {chain}"), None, None),
    e("E4103", "external modules are not available yet (Phase 7): `{source}`",
      Some("外部モジュールはまだ使えません（Phase 7）: `{source}`"), None, None),
    e("E4104", "cannot read file: {detail}", Some("ファイルが読めません: {detail}"), None, None),
];

pub fn entry(code: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|en| en.code == code)
}

/// Substitute `{name}` placeholders from `args`. Returns None when the
/// code has no catalog entry or an argument is missing (the caller then
/// falls back to the site's stored English message).
fn substitute(template: &str, args: &[(String, String)]) -> Option<String> {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let name_len =
            after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count();
        let is_placeholder = name_len > 0 && after[name_len..].starts_with('}');
        if !is_placeholder {
            // A literal brace (e.g. `{ ... }` inside a help text):
            // copy it verbatim and continue after it.
            out.push_str(&rest[..=open]);
            rest = &rest[open + 1..];
            continue;
        }
        out.push_str(&rest[..open]);
        let name = &after[..name_len];
        let value = args.iter().find(|(k, _)| k == name)?;
        out.push_str(&value.1);
        rest = &after[name_len + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The message for `code` in language `lang`, rendered from the catalog
/// template and `args`. Falls back to the English template when `lang`
/// has no translation. None when the code/args cannot render.
pub fn message_for(code: &str, args: &[(String, String)], lang: &str) -> Option<String> {
    let en = entry(code)?;
    let template = if lang == "ja" { en.ja.unwrap_or(en.en) } else { en.en };
    substitute(template, args)
}

/// The `help:` text for `code` in language `lang`, if the catalog has
/// one (with argument substitution applied).
pub fn help_for(code: &str, args: &[(String, String)], lang: &str) -> Option<String> {
    let en = entry(code)?;
    let template = if lang == "ja" { en.help_ja.or(en.help_en) } else { en.help_en }?;
    substitute(template, args)
}

/// Normalise a `--lang` / `ERIS_LANG` value. Unknown codes fall back to
/// English silently (the caller renders with "en").
pub fn normalize_lang(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ja" | "ja-jp" | "japanese" => "ja".to_string(),
        _ => "en".to_string(),
    }
}

/// Render one diagnostic in the rich SPEC §7.5 format. `source` is the
/// full text of the file `span` belongs to.
pub fn render_rich(
    file: &str,
    source: &str,
    span: Span,
    code: &str,
    message: &str,
    help: Option<&str>,
    note: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{file}:{}:{}: error [{code}]: {message}\n",
        span.line, span.col
    ));
    // The source line containing span.start.
    let line_text = source
        .lines()
        .nth(span.line.saturating_sub(1) as usize)
        .unwrap_or("");
    out.push_str(line_text);
    out.push('\n');
    // Caret row: (col-1) spaces, then carets covering the span within
    // this line (at least one caret).
    let start_col = span.col.saturating_sub(1) as usize;
    let line_byte_start = source
        .lines()
        .take(span.line.saturating_sub(1) as usize)
        .map(|l| l.len() + 1)
        .sum::<usize>();
    let span_chars = span.end.saturating_sub(span.start).max(1);
    let line_chars = line_text.chars().count();
    let caret_len = span_chars.min(line_chars.saturating_sub(start_col).max(1));
    out.push_str(&" ".repeat(start_col));
    out.push_str(&"^".repeat(caret_len.max(1)));
    let _ = line_byte_start;
    out.push('\n');
    if let Some(help) = help {
        out.push_str(&format!("help: {help}\n"));
    }
    if let Some(note) = note {
        out.push_str(&format!("note: {note}\n"));
    }
    out
}

/// The one-line fallback format (no reliable source snippet):
/// `file:line:col: error [CODE]: message` plus an optional help line.
pub fn render_oneline(
    file: &str,
    span: Span,
    code: &str,
    message: &str,
    help: Option<&str>,
) -> String {
    let mut out = format!(
        "{file}:{}:{}: error [{code}]: {message}\n",
        span.line, span.col
    );
    if let Some(help) = help {
        out.push_str(&format!("help: {help}\n"));
    }
    out
}

/// Does `span` plausibly belong to `source`? Checks that the span is in
/// bounds and that the line/column computed from the source at
/// span.start matches the span's recorded line/column. Used by the CLI
/// to pick the right file out of a merged multi-module program; a
/// mismatch means the snippet would be wrong, so callers fall back to
/// the one-line format.
pub fn span_matches_source(source: &str, span: Span) -> bool {
    if span.start > source.len()
        || span.end > source.len()
        || !source.is_char_boundary(span.start)
        || !source.is_char_boundary(span.end)
    {
        return false;
    }
    let before = &source[..span.start];
    let line = before.matches('\n').count() as u32 + 1;
    if line != span.line {
        return false;
    }
    let col = before
        .rsplit('\n')
        .next()
        .map(|tail| tail.chars().count() as u32 + 1)
        .unwrap_or(1);
    // The lexer counts columns in bytes for non-ASCII text; accept the
    // recorded column when it equals either the char or byte count.
    let byte_col = before
        .rsplit('\n')
        .next()
        .map(|tail| tail.len() as u32 + 1)
        .unwrap_or(1);
    col == span.col || byte_col == span.col
}
