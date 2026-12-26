//! `eris` CLI (PLAN.md Phase 4): build / run / check for ErisScript.
//!
//! - `eris check <file.ers>` — lex, parse and type-check only; errors
//!   are rendered richly (SPEC §7.5: code, source line, caret, help)
//!   and the exit code is non-zero. `--lang <code>` / `ERIS_LANG`
//!   selects the diagnostic language (default `en`).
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

use eris_lexer::diag;
use eris_lexer::Span;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::{Mutex, OnceLock};

fn usage() {
    eprintln!("eris — ErisScript compiler");
    eprintln!("usage:");
    eprintln!("  eris check <file.ers> [--lang <code>]");
    eprintln!("  eris build <file.ers> [-o <output>] [--lang <code>] [--shared]");
    eprintln!("  eris run <file.ers> [--lang <code>]");
    eprintln!("diagnostic language: --lang <code> or the ERIS_LANG env var (default: en)");
    eprintln!("C interop (Phase 9): --c-include <dir> adds a header search path");
    eprintln!("  (or ERIS_C_INCLUDE, colon-separated); --link <lib> adds `-l<lib>`");
    eprintln!("  to the final link (e.g. --link SDL2); --shared builds a shared");
    eprintln!("  library whose entry-module `export function`s are callable from C");
}

// ---------------------------------------------------------------------
// Diagnostics (SPEC §7.5)
//
// Errors from every phase carry a stable code + catalog arguments.
// The CLI renders them richly (source line + caret + help) in the
// language selected by --lang / ERIS_LANG (default English; unknown
// languages fall back to English). Because the module linker merges
// files into one program whose spans carry no file identity, the
// source registry below keeps every loaded file's text: a span is
// rendered against a file only when it unambiguously belongs to it
// (offset in bounds and line/col consistent). Otherwise the one-line
// format is used rather than risking a wrong snippet.
// ---------------------------------------------------------------------

static LANG: OnceLock<String> = OnceLock::new();
static SOURCES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn set_lang(raw: Option<String>) {
    let raw = raw.or_else(|| env::var("ERIS_LANG").ok()).unwrap_or_else(|| "en".to_string());
    let _ = LANG.set(diag::normalize_lang(&raw));
}

fn lang() -> &'static str {
    LANG.get().map(|s| s.as_str()).unwrap_or("en")
}

fn register_source(display: &str, source: &str) {
    let mut sources = SOURCES.lock().unwrap();
    if !sources.iter().any(|(d, _)| d == display) {
        sources.push((display.to_string(), source.to_string()));
    }
}

/// A diagnostic as the phases report it (any error struct's fields).
struct DiagView<'a> {
    code: &'static str,
    args: &'a [(String, String)],
    message: &'a str,
    help: Option<&'a str>,
    note: Option<&'a str>,
}

fn localized(view: &DiagView) -> (String, Option<String>) {
    let message = diag::message_for(view.code, view.args, lang())
        .unwrap_or_else(|| view.message.to_string());
    let help = diag::help_for(view.code, view.args, lang())
        .map(|h| h.to_string())
        .or_else(|| view.help.map(|h| h.to_string()));
    (message, help)
}

/// Render with a known file + source (parse errors during loading).
fn report_with_source(display: &str, source: &str, span: Span, view: &DiagView) {
    let (message, help) = localized(view);
    eprint!(
        "{}",
        diag::render_rich(display, source, span, view.code, &message, help.as_deref(), view.note)
    );
}

/// Render with an ambiguous file: pick the registered source the span
/// unambiguously belongs to, else fall back to the one-line format
/// against `hint`.
fn report(hint: &Path, span: Span, view: &DiagView) {
    let (message, help) = localized(view);
    let candidates: Vec<(String, String)> = {
        let sources = SOURCES.lock().unwrap();
        sources
            .iter()
            .filter(|(_, source)| diag::span_matches_source(source, span))
            .cloned()
            .collect()
    };
    if candidates.len() == 1 {
        let (display, source) = &candidates[0];
        eprint!(
            "{}",
            diag::render_rich(display, source, span, view.code, &message, help.as_deref(), view.note)
        );
    } else {
        eprint!(
            "{}",
            diag::render_oneline(&hint.display().to_string(), span, view.code, &message, help.as_deref())
        );
    }
}

/// One-line report for an uncoded message (kept for simple CLI errors).
fn report_message(path: &Path, span: Span, message: &str) {
    report(
        path,
        span,
        &DiagView { code: "E4000", args: &[], message, help: None, note: None },
    );
}

struct Frontend {
    program: eris_parser::Program,
    output: eris_checker::CheckOutput,
    /// The entry module's exports as (exported name, final name)
    /// pairs — used by `eris build --shared` (Phase 9).
    entry_exports: Vec<(String, String)>,
}

/// Parse + module-link + check. On any error, print all of them and
/// return None.
fn frontend(path: &Path) -> Option<Frontend> {
    let (program, entry_exports) = link_modules(path)?;
    let output = eris_checker::check_with_output(&program);
    if !output.errors.is_empty() {
        for error in &output.errors {
            report(path, error.span, &DiagView {
                code: error.code,
                args: &error.args,
                message: &error.message,
                help: error.help.as_deref(),
                note: error.note.as_deref(),
            });
        }
        return None;
    }
    Some(Frontend { program, output, entry_exports })
}

// ---------------------------------------------------------------------
// Module linker (Phase 6)
//
// Modules are linked at the source level: the entry file's relative
// imports are resolved recursively, every non-entry module's
// top-level names are prefixed (`m{i}$name`) so modules cannot
// collide, imported bindings are rewritten to the exporter's final
// names, and the bodies are concatenated dependencies-first into a
// single program for the checker and codegen. Relative
// specifiers (`./`, `../`) resolve to files; `std:<name>`
// specifiers (Phase 7) resolve to the bundled std modules, which
// are prefixed `std$<name>$` instead of a numbered prefix — the
// checker's native-declaration guard and codegen's symbol table
// key on that prefix. Anything else is an error. Circular
// imports are an error. Default exports/imports work through the
// parser's `default` export entry.
//
// Known limitation: the merged AST keeps each file's original spans,
// and the checker's expression-type map is keyed by span start, so
// expressions from different files can share a key. Codegen already
// avoids trusting that map at the sensitive positions (member
// expressions, literals, `new`); the rest is best-effort.
// ---------------------------------------------------------------------

use eris_parser::*;
use std::collections::{HashMap, HashSet};

struct LoadedModule {
    display: PathBuf,
    program: Program,
    /// Top-level names this module declares, in declaration order.
    top_names: Vec<String>,
    /// Import statements paired with the resolved module index.
    deps: Vec<(usize, Import)>,
    /// Prefix for this module's top-level names ("" for the entry).
    prefix: String,
    /// exported name -> final (merged-program) name.
    export_finals: HashMap<String, String>,
    /// `Some(name)` when this module is a bundled std module loaded
    /// from a `std:<name>` specifier (Phase 7); std modules get the
    /// `std$<name>$` prefix instead of a numbered one.
    std_name: Option<String>,
    /// `Some(name)` when this module is a generated C-header
    /// binding loaded from a `c:<header>` specifier (Phase 9);
    /// C modules get the `c$<name>$` prefix.
    c_name: Option<String>,
    /// For C modules: declared function name -> variadic flag,
    /// published to the checker under the final merged names.
    c_variadic: HashMap<String, bool>,
}

struct Loader {
    modules: Vec<LoadedModule>,
    by_canon: HashMap<PathBuf, usize>,
    /// Module indices currently being loaded (cycle detection).
    stack: Vec<usize>,
    /// Module indices in completion order: dependencies first,
    /// the entry module last.
    order: Vec<usize>,
}

impl Loader {
    fn load(&mut self, path: &Path, display: &Path) -> Option<usize> {
        let canon = match std::fs::canonicalize(path) {
            Ok(c) => c,
            Err(e) => {
                let args = vec![("detail".to_string(), e.to_string())];
                let message = diag::message_for("E4104", &args, lang())
                    .unwrap_or_else(|| format!("cannot read file: {e}"));
                eprintln!("{}: error [E4104]: {}", display.display(), message);
                return None;
            }
        };
        if let Some(&idx) = self.by_canon.get(&canon) {
            if self.stack.contains(&idx) {
                let mut chain: Vec<String> = self
                    .stack
                    .iter()
                    .skip_while(|&&i| i != idx)
                    .map(|&i| self.modules[i].display.display().to_string())
                    .collect();
                chain.push(display.display().to_string());
                let args = vec![("chain".to_string(), chain.join(" -> "))];
                let message = diag::message_for("E4102", &args, lang())
                    .unwrap_or_else(|| format!("circular import detected: {}", chain.join(" -> ")));
                eprintln!("error [E4102]: {message}");
                return None;
            }
            return Some(idx);
        }
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                let args = vec![("detail".to_string(), e.to_string())];
                let message = diag::message_for("E4104", &args, lang())
                    .unwrap_or_else(|| format!("cannot read file: {e}"));
                eprintln!("{}: error [E4104]: {}", display.display(), message);
                return None;
            }
        };
        register_source(&display.display().to_string(), &source);
        let program = match eris_parser::parse(&source) {
            Ok(p) => p,
            Err(errors) => {
                for error in &errors {
                    report_with_source(
                        &display.display().to_string(),
                        &source,
                        error.span,
                        &DiagView {
                            code: error.code,
                            args: &error.args,
                            message: &error.message,
                            help: error.help.as_deref(),
                            note: error.note.as_deref(),
                        },
                    );
                }
                return None;
            }
        };
        let idx = self.modules.len();
        self.by_canon.insert(canon, idx);
        let top_names = top_level_names(&program);
        let imports = program.imports.clone();
        self.modules.push(LoadedModule {
            display: display.to_path_buf(),
            program,
            top_names,
            deps: Vec::new(),
            prefix: String::new(),
            export_finals: HashMap::new(),
            std_name: None,
            c_name: None,
            c_variadic: HashMap::new(),
        });
        self.stack.push(idx);
        let mut deps: Vec<(usize, Import)> = Vec::new();
        for import in &imports {
            if let Some(header) = import.source.strip_prefix("c:") {
                // C header import (Phase 9, SPEC §6): the header is
                // parsed with libclang and the generated binding
                // module is linked like any other module, under the
                // `c$<header>$` prefix.
                let Some(file) = find_c_header(header) else {
                    let args = vec![("source".to_string(), import.source.clone())];
                    let message = format!(
                        "cannot find C header `{}` (looked in --c-include paths, \
                         ERIS_C_INCLUDE, /usr/include, /usr/local/include)",
                        import.source
                    );
                    report(display, import.span, &DiagView {
                        code: "E4103",
                        args: &args,
                        message: &message,
                        help: None,
                        note: None,
                    });
                    return None;
                };
                let dep = self.load_c_header(&file)?;
                deps.push((dep, import.clone()));
                continue;
            }
            if let Some(std_mod) = import.source.strip_prefix("std:") {
                // Bundled std module (Phase 7): `std:fs` and friends
                // resolve to `<std dir>/<name>.ers`. The name is a
                // bare identifier, never a path.
                let valid = !std_mod.is_empty()
                    && std_mod
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                let file = if valid { find_std_file(std_mod) } else { None };
                let Some(file) = file else {
                    let args = vec![("source".to_string(), import.source.clone())];
                    let message = format!(
                        "cannot find std module `{}` (looked in the std directory next to the compiler)",
                        import.source
                    );
                    report(display, import.span, &DiagView {
                        code: "E4103",
                        args: &args,
                        message: &message,
                        help: None,
                        note: None,
                    });
                    return None;
                };
                let dep = self.load(&file, &file)?;
                self.modules[dep].std_name = Some(std_mod.to_string());
                deps.push((dep, import.clone()));
                continue;
            }
            if !import.source.starts_with('.') {
                let args = vec![("source".to_string(), import.source.clone())];
                let message = format!(
                    "external modules are not available yet: `{}` (only relative paths and `std:` modules resolve)",
                    import.source
                );
                report(display, import.span, &DiagView {
                    code: "E4103",
                    args: &args,
                    message: &message,
                    help: None,
                    note: None,
                });
                return None;
            }
            let base = display.parent().unwrap_or_else(|| Path::new("."));
            let mut candidate = base.join(&import.source);
            if !candidate.exists() && candidate.extension().is_none() {
                let with_ext = candidate.with_extension("ers");
                if with_ext.exists() {
                    candidate = with_ext;
                }
            }
            if !candidate.exists() {
                let args = vec![
                    ("source".to_string(), import.source.clone()),
                    ("from".to_string(), display.display().to_string()),
                ];
                let message = format!(
                    "cannot find module `{}` imported from `{}`",
                    import.source,
                    display.display()
                );
                report(display, import.span, &DiagView {
                    code: "E4101",
                    args: &args,
                    message: &message,
                    help: None,
                    note: None,
                });
                return None;
            }
            let dep = self.load(&candidate, &candidate)?;
            deps.push((dep, import.clone()));
        }
        self.modules[idx].deps = deps;
        self.stack.pop();
        self.order.push(idx);
        Some(idx)
    }

    /// Load a C header as a generated binding module (Phase 9).
    /// The header is parsed once per canonical path; the generated
    /// ErisScript source goes through the ordinary parser so the
    /// checker, renamer and codegen treat it like any module.
    fn load_c_header(&mut self, file: &Path) -> Option<usize> {
        let canon = std::fs::canonicalize(file).ok()?;
        if let Some(&idx) = self.by_canon.get(&canon) {
            return Some(idx);
        }
        let mut include_dirs = c_include_dirs();
        if let Some(parent) = canon.parent() {
            include_dirs.push(parent.to_path_buf());
        }
        include_dirs.push(PathBuf::from("/usr/include"));
        include_dirs.push(PathBuf::from("/usr/local/include"));
        let module = match eris_cheader::parse_header(&canon, &include_dirs) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("error: {e}");
                return None;
            }
        };
        if env::var_os("ERIS_C_NOTES").is_some() {
            for note in &module.skipped {
                eprintln!("note: c:{}: {note}", file.display());
            }
        }
        register_source(&file.display().to_string(), &module.source);
        let program = match eris_parser::parse(&module.source) {
            Ok(p) => p,
            Err(errors) => {
                for error in &errors {
                    report_with_source(
                        &file.display().to_string(),
                        &module.source,
                        error.span,
                        &DiagView {
                            code: error.code,
                            args: &error.args,
                            message: &error.message,
                            help: error.help.as_deref(),
                            note: error.note.as_deref(),
                        },
                    );
                }
                return None;
            }
        };
        let idx = self.modules.len();
        self.by_canon.insert(canon, idx);
        let top_names = top_level_names(&program);
        let raw_name = file
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "header".to_string());
        let c_name: String = raw_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.modules.push(LoadedModule {
            display: file.to_path_buf(),
            program,
            top_names,
            deps: Vec::new(),
            prefix: String::new(),
            export_finals: HashMap::new(),
            std_name: None,
            c_name: Some(c_name),
            c_variadic: module.variadic,
        });
        self.order.push(idx);
        Some(idx)
    }
}

/// Extra include directories for C headers, from the global
/// `--c-include <dir>` options and the `ERIS_C_INCLUDE`
/// (colon-separated) environment variable.
static C_INCLUDE_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// Extra libraries for the final link, from `--link <name>`
/// options (`-l<name>`), e.g. `--link SDL2` for the SDL demo.
static LINK_LIBS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn c_include_dirs() -> Vec<PathBuf> {
    let mut dirs = C_INCLUDE_DIRS.lock().unwrap().clone();
    if let Ok(env_dirs) = env::var("ERIS_C_INCLUDE") {
        for part in env_dirs.split(':') {
            if !part.is_empty() {
                dirs.push(PathBuf::from(part));
            }
        }
    }
    dirs
}

/// Resolve a `c:` header name (`SDL.h`, `stdio.h`, `sys/stat.h`)
/// to a file: user include dirs first, then the system include
/// dirs, then one level of subdirectories of /usr/include (where
/// e.g. SDL2 lives).
fn find_c_header(name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || name.starts_with('/')
        || name.split('/').any(|part| part == "..")
    {
        return None;
    }
    let mut candidates = c_include_dirs();
    candidates.push(PathBuf::from("/usr/include"));
    candidates.push(PathBuf::from("/usr/local/include"));
    for dir in &candidates {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(entries) = std::fs::read_dir("/usr/include") {
        for entry in entries.flatten() {
            let path = entry.path().join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// All names a program binds at its top level.
fn top_level_names(program: &Program) -> Vec<String> {
    fn pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
        match pattern {
            Pattern::Identifier(ident) => out.push(ident.name.clone()),
            Pattern::Array(elements) => {
                for element in elements {
                    match element {
                        PatternElem::Pattern { pattern, .. } => pattern_names(pattern, out),
                        PatternElem::Rest(inner) => pattern_names(inner, out),
                        PatternElem::Hole => {}
                    }
                }
            }
            Pattern::Object(props) => {
                for prop in props {
                    if let PatternProp::Field { pattern, .. } = prop {
                        pattern_names(pattern, out);
                    }
                    if let PatternProp::Rest(ident) = prop {
                        out.push(ident.name.clone());
                    }
                }
            }
        }
    }
    let mut names = Vec::new();
    for stmt in &program.body {
        match &stmt.kind {
            StmtKind::FunctionDeclaration(f) => {
                if let Some(name) = &f.name {
                    names.push(name.name.clone());
                }
            }
            StmtKind::ClassDeclaration(d) => names.push(d.name.name.clone()),
            StmtKind::InterfaceDeclaration(d) => names.push(d.name.name.clone()),
            StmtKind::TypeAliasDeclaration(d) => names.push(d.name.name.clone()),
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    pattern_names(&declarator.pattern, &mut names);
                }
            }
            _ => {}
        }
    }
    names
}

/// Scope-aware renaming of one module's AST: identifiers that
/// resolve to the module's top-level declarations or its imported
/// bindings are rewritten through `map`; anything shadowed by a
/// local binding (parameter, local variable, nested function, catch
/// parameter, type parameter) is left alone. Class member names,
/// object literal keys and member properties are never renamed.
struct Renamer<'a> {
    map: &'a HashMap<String, String>,
    scopes: Vec<HashSet<String>>,
    type_scopes: Vec<HashSet<String>>,
}

fn rename_module(program: &mut Program, map: &HashMap<String, String>) {
    if map.is_empty() {
        return;
    }
    let mut renamer = Renamer { map, scopes: Vec::new(), type_scopes: Vec::new() };
    for stmt in &mut program.body {
        renamer.stmt(stmt, true);
    }
}

impl Renamer<'_> {
    fn renamed(&self, name: &str) -> Option<String> {
        if self.scopes.iter().any(|s| s.contains(name)) {
            None
        } else {
            self.map.get(name).cloned()
        }
    }

    fn renamed_type(&self, name: &str) -> Option<String> {
        if self.type_scopes.iter().any(|s| s.contains(name)) {
            None
        } else {
            self.map.get(name).cloned()
        }
    }

    fn bind_top_pattern(&mut self, pattern: &mut Pattern) {
        match pattern {
            Pattern::Identifier(ident) => {
                if let Some(new) = self.map.get(&ident.name).cloned() {
                    ident.name = new;
                }
            }
            Pattern::Array(elements) => {
                for element in elements {
                    match element {
                        PatternElem::Pattern { pattern, default } => {
                            self.bind_top_pattern(pattern);
                            if let Some(d) = default {
                                self.expr(d);
                            }
                        }
                        PatternElem::Rest(inner) => self.bind_top_pattern(inner),
                        PatternElem::Hole => {}
                    }
                }
            }
            Pattern::Object(props) => {
                for prop in props {
                    match prop {
                        PatternProp::Field { pattern, default, .. } => {
                            self.bind_top_pattern(pattern);
                            if let Some(d) = default {
                                self.expr(d);
                            }
                        }
                        PatternProp::Rest(ident) => {
                            if let Some(new) = self.map.get(&ident.name).cloned() {
                                ident.name = new;
                            }
                        }
                    }
                }
            }
        }
    }

    fn pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
        match pattern {
            Pattern::Identifier(ident) => out.push(ident.name.clone()),
            Pattern::Array(elements) => {
                for element in elements {
                    match element {
                        PatternElem::Pattern { pattern, .. } => Self::pattern_names(pattern, out),
                        PatternElem::Rest(inner) => Self::pattern_names(inner, out),
                        PatternElem::Hole => {}
                    }
                }
            }
            Pattern::Object(props) => {
                for prop in props {
                    match prop {
                        PatternProp::Field { pattern, .. } => Self::pattern_names(pattern, out),
                        PatternProp::Rest(ident) => out.push(ident.name.clone()),
                    }
                }
            }
        }
    }

    /// Walk a pattern's default-value expressions (bindings in the
    /// pattern itself are the caller's business).
    fn pattern_defaults(&mut self, pattern: &mut Pattern) {
        match pattern {
            Pattern::Identifier(_) => {}
            Pattern::Array(elements) => {
                for element in elements {
                    match element {
                        PatternElem::Pattern { pattern, default } => {
                            if let Some(d) = default {
                                self.expr(d);
                            }
                            self.pattern_defaults(pattern);
                        }
                        PatternElem::Rest(inner) => self.pattern_defaults(inner),
                        PatternElem::Hole => {}
                    }
                }
            }
            Pattern::Object(props) => {
                for prop in props {
                    if let PatternProp::Field { pattern, default, .. } = prop {
                        if let Some(d) = default {
                            self.expr(d);
                        }
                        self.pattern_defaults(pattern);
                    }
                }
            }
        }
    }

    fn ty(&mut self, ty: &mut TypeExpr) {
        match &mut ty.kind {
            TypeExprKind::Named { name, args } => {
                if let Some(new) = self.renamed_type(name) {
                    *name = new;
                }
                for arg in args {
                    self.ty(arg);
                }
            }
            TypeExprKind::Literal(_) => {}
            TypeExprKind::Array(inner) => self.ty(inner),
            TypeExprKind::Nullable(inner) => self.ty(inner),
            TypeExprKind::Union(members) => {
                for m in members {
                    self.ty(m);
                }
            }
            TypeExprKind::Tuple(members) => {
                for m in members {
                    self.ty(m);
                }
            }
            TypeExprKind::Object(members) => {
                for m in members {
                    self.ty(&mut m.ty);
                }
            }
            TypeExprKind::Function { params, return_type } => {
                for p in params {
                    self.ty(&mut p.ty);
                }
                self.ty(return_type);
            }
        }
    }

    /// Walk a function (declaration, expression, method or arrow
    /// body): parameters open a scope, type parameters open a type
    /// scope. The function's own name is the caller's business.
    fn function(&mut self, f: &mut Function) {
        self.type_scopes.push(f.type_params.iter().map(|t| t.name.clone()).collect());
        self.scopes.push(HashSet::new());
        for param in &mut f.params {
            let mut names = Vec::new();
            Self::pattern_names(&param.pattern, &mut names);
            if let Some(scope) = self.scopes.last_mut() {
                scope.extend(names);
            }
        }
        for param in &mut f.params {
            if let Some(t) = &mut param.ty {
                self.ty(t);
            }
            self.pattern_defaults(&mut param.pattern);
            if let Some(d) = &mut param.default {
                self.expr(d);
            }
        }
        if let Some(ret) = &mut f.return_type {
            self.ty(ret);
        }
        for stmt in &mut f.body {
            self.stmt(stmt, false);
        }
        self.scopes.pop();
        self.type_scopes.pop();
    }

    fn stmt(&mut self, stmt: &mut Stmt, top: bool) {
        match &mut stmt.kind {
            StmtKind::Empty => {}
            StmtKind::Block(stmts) => {
                self.scopes.push(HashSet::new());
                // Function declarations hoist within their block.
                for s in stmts.iter() {
                    if let StmtKind::FunctionDeclaration(f) = &s.kind {
                        if let Some(name) = &f.name {
                            if let Some(scope) = self.scopes.last_mut() {
                                scope.insert(name.name.clone());
                            }
                        }
                    }
                }
                for s in stmts {
                    self.stmt(s, false);
                }
                self.scopes.pop();
            }
            StmtKind::Expression(e) => self.expr(e),
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &mut decl.declarations {
                    if let Some(init) = &mut declarator.init {
                        self.expr(init);
                    }
                    if let Some(t) = &mut declarator.ty {
                        self.ty(t);
                    }
                    if top {
                        self.bind_top_pattern(&mut declarator.pattern);
                    } else {
                        self.pattern_defaults(&mut declarator.pattern);
                        let mut names = Vec::new();
                        Self::pattern_names(&declarator.pattern, &mut names);
                        if let Some(scope) = self.scopes.last_mut() {
                            scope.extend(names);
                        }
                    }
                }
            }
            StmtKind::FunctionDeclaration(f) => {
                if top {
                    if let Some(name) = &mut f.name {
                        if let Some(new) = self.map.get(&name.name).cloned() {
                            name.name = new;
                        }
                    }
                }
                self.function(f);
            }
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e);
                }
            }
            StmtKind::If { condition, consequent, alternate } => {
                self.expr(condition);
                self.stmt(consequent, false);
                if let Some(alt) = alternate {
                    self.stmt(alt, false);
                }
            }
            StmtKind::While { condition, body } => {
                self.expr(condition);
                self.stmt(body, false);
            }
            StmtKind::DoWhile { body, condition } => {
                self.stmt(body, false);
                self.expr(condition);
            }
            StmtKind::For { init, condition, update, body } => {
                self.scopes.push(HashSet::new());
                if let Some(init) = init {
                    match &mut **init {
                        ForInit::VariableDeclaration(decl) => {
                            for declarator in &mut decl.declarations {
                                if let Some(e) = &mut declarator.init {
                                    self.expr(e);
                                }
                                if let Some(t) = &mut declarator.ty {
                                    self.ty(t);
                                }
                                self.pattern_defaults(&mut declarator.pattern);
                                let mut names = Vec::new();
                                Self::pattern_names(&declarator.pattern, &mut names);
                                if let Some(scope) = self.scopes.last_mut() {
                                    scope.extend(names);
                                }
                            }
                        }
                        ForInit::Expression(e) => self.expr(e),
                    }
                }
                if let Some(c) = condition {
                    self.expr(c);
                }
                if let Some(u) = update {
                    self.expr(u);
                }
                self.stmt(body, false);
                self.scopes.pop();
            }
            StmtKind::ForEach { head, iterable, body, .. } => {
                self.expr(iterable);
                self.scopes.push(HashSet::new());
                match head {
                    ForEachHead::Declaration { pattern, ty, .. } => {
                        if let Some(t) = ty {
                            self.ty(t);
                        }
                        self.pattern_defaults(pattern);
                        let mut names = Vec::new();
                        Self::pattern_names(pattern, &mut names);
                        if let Some(scope) = self.scopes.last_mut() {
                            scope.extend(names);
                        }
                    }
                    ForEachHead::Expression(e) => self.expr(e),
                }
                self.stmt(body, false);
                self.scopes.pop();
            }
            StmtKind::Break(_) | StmtKind::Continue(_) => {}
            StmtKind::Throw(e) => self.expr(e),
            StmtKind::Try { block, handler, finalizer } => {
                self.scopes.push(HashSet::new());
                for s in block {
                    self.stmt(s, false);
                }
                self.scopes.pop();
                if let Some(handler) = handler {
                    self.scopes.push(HashSet::new());
                    if let Some(pattern) = &mut handler.param {
                        let mut names = Vec::new();
                        Self::pattern_names(pattern, &mut names);
                        if let Some(scope) = self.scopes.last_mut() {
                            scope.extend(names);
                        }
                        self.pattern_defaults(pattern);
                    }
                    for s in &mut handler.body {
                        self.stmt(s, false);
                    }
                    self.scopes.pop();
                }
                if let Some(finalizer) = finalizer {
                    self.scopes.push(HashSet::new());
                    for s in finalizer {
                        self.stmt(s, false);
                    }
                    self.scopes.pop();
                }
            }
            StmtKind::Unsafe(stmts) => {
                self.scopes.push(HashSet::new());
                for s in stmts {
                    self.stmt(s, false);
                }
                self.scopes.pop();
            }
            StmtKind::ClassDeclaration(decl) => {
                if top {
                    if let Some(new) = self.map.get(&decl.name.name).cloned() {
                        decl.name.name = new;
                    }
                } else if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(decl.name.name.clone());
                }
                self.type_scopes
                    .push(decl.type_params.iter().map(|t| t.name.clone()).collect());
                if let Some(parent) = &mut decl.extends {
                    self.ty(parent);
                }
                for iface in &mut decl.implements {
                    self.ty(iface);
                }
                for member in &mut decl.members {
                    match member {
                        ClassMember::Field { init, ty, .. } => {
                            if let Some(t) = ty {
                                self.ty(t);
                            }
                            if let Some(init) = init {
                                self.expr(init);
                            }
                        }
                        ClassMember::Method { function, .. } => self.function(function),
                    }
                }
                self.type_scopes.pop();
            }
            StmtKind::InterfaceDeclaration(decl) => {
                if top {
                    if let Some(new) = self.map.get(&decl.name.name).cloned() {
                        decl.name.name = new;
                    }
                }
                self.type_scopes
                    .push(decl.type_params.iter().map(|t| t.name.clone()).collect());
                for parent in &mut decl.extends {
                    self.ty(parent);
                }
                for member in &mut decl.members {
                    match member {
                        InterfaceMember::Field { ty, .. } => self.ty(ty),
                        InterfaceMember::Method { params, return_type, .. } => {
                            for param in params {
                                if let Some(t) = &mut param.ty {
                                    self.ty(t);
                                }
                            }
                            if let Some(ret) = return_type {
                                self.ty(ret);
                            }
                        }
                    }
                }
                self.type_scopes.pop();
            }
            StmtKind::TypeAliasDeclaration(decl) => {
                if top {
                    if let Some(new) = self.map.get(&decl.name.name).cloned() {
                        decl.name.name = new;
                    }
                }
                self.type_scopes
                    .push(decl.type_params.iter().map(|t| t.name.clone()).collect());
                self.ty(&mut decl.target);
                self.type_scopes.pop();
            }
            StmtKind::Switch { discriminant, cases } => {
                self.expr(discriminant);
                self.scopes.push(HashSet::new());
                for case in cases {
                    if let Some(test) = &mut case.test {
                        self.expr(test);
                    }
                    for s in &mut case.body {
                        self.stmt(s, false);
                    }
                }
                self.scopes.pop();
            }
        }
    }

    fn expr(&mut self, expr: &mut Expr) {
        match &mut expr.kind {
            ExprKind::Literal(_) | ExprKind::This | ExprKind::Super => {}
            ExprKind::Identifier(ident) => {
                if let Some(new) = self.renamed(&ident.name) {
                    ident.name = new;
                }
            }
            ExprKind::Array(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(e) => self.expr(e),
                        ArrayElement::Spread(e) => self.expr(e),
                    }
                }
            }
            ExprKind::Object(properties) => {
                for property in properties {
                    match property {
                        ObjectProperty::KeyValue { key, value } => {
                            if let ObjectKey::Computed(e) = key {
                                self.expr(e);
                            }
                            self.expr(value);
                        }
                        ObjectProperty::Shorthand(ident) => {
                            if let Some(new) = self.renamed(&ident.name) {
                                // The key keeps the original name; only
                                // the value reference is renamed.
                                let span = ident.span;
                                let value = Expr {
                                    kind: ExprKind::Identifier(Ident { name: new, span }),
                                    span,
                                };
                                *property = ObjectProperty::KeyValue {
                                    key: ObjectKey::Identifier(ident.name.clone(), span),
                                    value,
                                };
                            }
                        }
                        ObjectProperty::Spread(e) => self.expr(e),
                        ObjectProperty::Method { function, .. } => self.function(function),
                    }
                }
            }
            ExprKind::Function(f) => {
                if let Some(name) = &f.name {
                    self.scopes.push(HashSet::from([name.name.clone()]));
                    self.function(f);
                    self.scopes.pop();
                } else {
                    self.function(f);
                }
            }
            ExprKind::ArrowFunction { params, return_type, body, .. } => {
                self.scopes.push(HashSet::new());
                for param in params.iter() {
                    let mut names = Vec::new();
                    Self::pattern_names(&param.pattern, &mut names);
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.extend(names);
                    }
                }
                for param in params {
                    if let Some(t) = &mut param.ty {
                        self.ty(t);
                    }
                    self.pattern_defaults(&mut param.pattern);
                    if let Some(d) = &mut param.default {
                        self.expr(d);
                    }
                }
                if let Some(ret) = return_type {
                    self.ty(ret);
                }
                match body {
                    ArrowBody::Expression(e) => self.expr(e),
                    ArrowBody::Block(stmts) => {
                        for s in stmts {
                            self.stmt(s, false);
                        }
                    }
                }
                self.scopes.pop();
            }
            ExprKind::Template { expressions, .. } => {
                for e in expressions {
                    self.expr(e);
                }
            }
            ExprKind::Unary { argument, .. } => self.expr(argument),
            ExprKind::AddressOf(argument) | ExprKind::Deref(argument) => self.expr(argument),
            ExprKind::Update { argument, .. } => self.expr(argument),
            ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Assignment { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            ExprKind::Conditional { condition, consequent, alternate } => {
                self.expr(condition);
                self.expr(consequent);
                self.expr(alternate);
            }
            ExprKind::Call { callee, type_args, arguments, .. } => {
                self.expr(callee);
                for t in type_args {
                    self.ty(t);
                }
                for arg in arguments {
                    match arg {
                        CallArgument::Expression(e) => self.expr(e),
                        CallArgument::Spread(e) => self.expr(e),
                    }
                }
            }
            ExprKind::Member { object, property, .. } => {
                self.expr(object);
                if let MemberProperty::Computed(e) = property {
                    self.expr(e);
                }
            }
            ExprKind::New { callee, type_args, arguments } => {
                self.expr(callee);
                for t in type_args {
                    self.ty(t);
                }
                if let Some(arguments) = arguments {
                    for arg in arguments {
                        match arg {
                            CallArgument::Expression(e) => self.expr(e),
                            CallArgument::Spread(e) => self.expr(e),
                        }
                    }
                }
            }
        }
    }
}

/// Load the entry file and its relative imports, rename and merge
/// them into one program (dependencies first, entry last).
fn link_modules(entry: &Path) -> Option<(Program, Vec<(String, String)>)> {
    let mut loader = Loader {
        modules: Vec::new(),
        by_canon: HashMap::new(),
        stack: Vec::new(),
        order: Vec::new(),
    };
    let entry_idx = loader.load(entry, entry)?;
    // Prefixes: every module but the entry, numbered in load order;
    // std modules instead carry the `std$<name>$` prefix that the
    // checker/codegen native-declaration mechanism keys on.
    let mut counter = 0usize;
    for &idx in &loader.order {
        if idx != entry_idx {
            if let Some(name) = &loader.modules[idx].std_name {
                loader.modules[idx].prefix = format!("std${name}$");
            } else if let Some(name) = &loader.modules[idx].c_name {
                loader.modules[idx].prefix = format!("c${name}$");
            } else {
                loader.modules[idx].prefix = format!("m{counter}$");
                counter += 1;
            }
        }
    }
    // Rename maps and export finals, dependencies first (the order
    // list guarantees an exporter is processed before its importers).
    let order = loader.order.clone();
    for &idx in &order {
        let is_entry = idx == entry_idx;
        let prefix = loader.modules[idx].prefix.clone();
        let mut map: HashMap<String, String> = HashMap::new();
        if !is_entry {
            for name in &loader.modules[idx].top_names {
                map.insert(name.clone(), format!("{prefix}{name}"));
            }
        }
        for (dep, import) in &loader.modules[idx].deps {
            let dep = *dep;
            for (imported, local) in &import.names {
                match loader.modules[dep].export_finals.get(imported) {
                    Some(final_name) => {
                        map.insert(local.clone(), final_name.clone());
                    }
                    None => {
                        let message = format!(
                            "`{}` does not export `{}`",
                            loader.modules[dep].display.display(),
                            imported
                        );
                        report_message(
                            &loader.modules[idx].display.clone(),
                            import.span,
                            &message,
                        );
                        return None;
                    }
                }
            }
        }
        let mut finals: HashMap<String, String> = HashMap::new();
        for (exported, local) in &loader.modules[idx].program.exports {
            let final_name = if let Some(mapped) = map.get(local) {
                mapped.clone()
            } else if loader.modules[idx].top_names.contains(local) {
                if is_entry {
                    local.clone()
                } else {
                    format!("{prefix}{local}")
                }
            } else {
                let message =
                    format!("`{local}` is exported but is not declared in this module");
                report_message(
                    &loader.modules[idx].display.clone(),
                    loader.modules[idx].program.span,
                    &message,
                );
                return None;
            };
            finals.insert(exported.clone(), final_name);
        }
        loader.modules[idx].export_finals = finals;
        rename_module(&mut loader.modules[idx].program, &map);
    }
    // Phase 9: publish the variadic flags of C declarations under
    // their final merged names, so the checker's C-call path can
    // enforce/allow the variadic tail.
    for module in &loader.modules {
        if module.c_name.is_some() {
            for (exported, final_name) in &module.export_finals {
                if let Some(&variadic) = module.c_variadic.get(exported) {
                    eris_checker::register_c_function(final_name, variadic);
                }
            }
        }
    }
    let entry_exports: Vec<(String, String)> = loader.modules[entry_idx]
        .export_finals
        .iter()
        .map(|(exported, final_name)| (exported.clone(), final_name.clone()))
        .collect();
    let mut body: Vec<Stmt> = Vec::new();
    for &idx in &order {
        body.append(&mut loader.modules[idx].program.body);
    }
    Some((
        Program {
            body,
            span: loader.modules[entry_idx].program.span,
            imports: Vec::new(),
            exports: Vec::new(),
        },
        entry_exports,
    ))
}

/// Locate a bundled std module file (`<name>.ers`, Phase 7). The
/// std directory is found the same robust way as the runtime
/// library: an environment override, next to the executable, the
/// repository layout relative to the executable, then the working
/// directory.
fn find_std_file(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(env_dir) = env::var("ERIS_STD_DIR") {
        dirs.push(PathBuf::from(env_dir));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("std"));
            dirs.push(dir.join("../../../std"));
        }
    }
    dirs.push(PathBuf::from("std"));
    for dir in dirs {
        let file = dir.join(format!("{name}.ers"));
        if file.exists() {
            return Some(file);
        }
    }
    None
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
/// Lower a checked program to MIR, reporting lowering errors in
/// the same diagnostic form as codegen errors. Returns None (after
/// reporting) when lowering fails.
fn lower(path: &Path, front: &Frontend) -> Option<eris_mir::MirProgram> {
    match eris_mir::lower_program(&front.program, &front.output) {
        Ok(mir) => Some(mir),
        Err(errors) => {
            for error in &errors {
                report(path, error.span, &DiagView {
                    code: error.code,
                    args: &error.args,
                    message: &error.message,
                    help: error.help.as_deref(),
                    note: error.note.as_deref(),
                });
            }
            None
        }
    }
}

fn build_to(path: &Path, out: &Path, shared: bool) -> bool {
    let Some(front) = frontend(path) else { return false };
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "eris_out".to_string());
    let obj = env::temp_dir().join(format!("eris-{}-{stem}.o", std::process::id()));
    let module_name = path.display().to_string();
    let Some(mir) = lower(path, &front) else { return false };
    // Phase 9: in --shared mode, the entry module's exported plain
    // functions get C-ABI wrappers under their exported names.
    let compiled = if shared {
        let exports: Vec<(String, String)> = front
            .entry_exports
            .iter()
            .filter(|(_, final_name)| {
                mir.fn_decls.iter().any(|d| {
                    d.name.as_deref() == Some(final_name.as_str())
                        && !d.is_method
                        && !d.is_native
                })
            })
            .cloned()
            .collect();
        eris_codegen::compile_shared_object(&mir, &module_name, &obj, exports)
    } else {
        eris_codegen::compile_to_object(&mir, &module_name, &obj)
    };
    if let Err(errors) = compiled {
        for error in &errors {
            report(path, error.span, &DiagView {
                code: error.code,
                args: &error.args,
                message: &error.message,
                help: error.help.as_deref(),
                note: error.note.as_deref(),
            });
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
    let mut link = Command::new("cc");
    if shared {
        link.arg("-shared");
    }
    link.arg(&obj).arg(&runtime).arg("-o").arg(out);
    for lib in LINK_LIBS.lock().unwrap().iter() {
        link.arg(format!("-l{lib}"));
    }
    let status = link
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
    // Extract the global `--lang <code>` / `--lang=<code>` option
    // wherever it appears; the rest keeps the positional layout.
    let mut lang_arg: Option<String> = None;
    let mut dump_mir = false;
    let mut shared = false;
    let mut args: Vec<String> = Vec::new();
    let mut raw = env::args().skip(1).peekable();
    while let Some(arg) = raw.next() {
        if arg == "--lang" {
            lang_arg = raw.next();
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            lang_arg = Some(value.to_string());
        } else if arg == "--dump-mir" {
            dump_mir = true;
        } else if arg == "--shared" {
            shared = true;
        } else if arg == "--c-include" {
            if let Some(dir) = raw.next() {
                C_INCLUDE_DIRS.lock().unwrap().push(PathBuf::from(dir));
            }
        } else if let Some(value) = arg.strip_prefix("--c-include=") {
            C_INCLUDE_DIRS
                .lock()
                .unwrap()
                .push(PathBuf::from(value.to_string()));
        } else if arg == "--link" {
            if let Some(lib) = raw.next() {
                LINK_LIBS.lock().unwrap().push(lib);
            }
        } else if let Some(value) = arg.strip_prefix("--link=") {
            LINK_LIBS.lock().unwrap().push(value.to_string());
        } else {
            args.push(arg);
        }
    }
    set_lang(lang_arg);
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
            if dump_mir {
                // Print the MIR listing instead of building.
                let Some(front) = frontend(&file) else {
                    return ExitCode::FAILURE;
                };
                let Some(mir) = lower(&file, &front) else {
                    return ExitCode::FAILURE;
                };
                print!("{}", mir.dump());
                return ExitCode::SUCCESS;
            }
            let out = if args.len() >= 4 && args[2] == "-o" {
                PathBuf::from(&args[3])
            } else if args.len() == 2 {
                file.with_extension("")
            } else {
                usage();
                return ExitCode::FAILURE;
            };
            if build_to(&file, &out, shared) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "run" => {
            let bin = env::temp_dir().join(format!("eris-run-{}", std::process::id()));
            if !build_to(&file, &bin, false) {
                return ExitCode::FAILURE;
            }
            // Arguments after the program file reach the program
            // (std:process `args`), like `node run file.js a b`.
            let status = Command::new(&bin).args(&args[2..]).status();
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
