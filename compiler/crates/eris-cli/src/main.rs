//! `eris` CLI (PLAN.md Phase 4): build / run / check for ErisScript.
//!
//! - `eris check <file.ers>` — lex, parse and type-check only; errors
//!   are rendered richly (SPEC §7.5: code, source line, caret, help)
//!   and the exit code is non-zero. `--lang <code>` / `ERIS_LANG`
//!   selects the diagnostic language (default `en`).
//! - `eris build <file.ers> [-o <out>]` — full pipeline to a native
//!   binary (LLVM object + the runtime staticlib, linked with
//!   LLVM's `ld.lld`; `cc` is only a fallback when lld or the C
//!   runtime startup files are unavailable — Phase 10).
//!
//! Build modes (Phase 10): the default is debug mode — Rust-style
//! checked arithmetic (overflow/shift panics) and no LLVM
//! optimization, for fast compiles. `--release` switches to
//! wrapping arithmetic and `default<O3>` passes. `-O0`..`-O3`
//! override the optimization level of either mode without changing
//! its arithmetic semantics. `--target <triple>` emits an object
//! file for a foreign target instead of linking (linking needs the
//! target platform's SDK libraries).
//! - `eris run <file.ers>` — build into a temporary file, execute it and
//!   forward its exit code.
//!
//! Runtime library lookup (`liberis_runtime.a`), in order:
//! 1. the `ERIS_RUNTIME` environment variable (path to the file),
//! 2. next to the `eris` executable,
//! 3. `<exe dir>/../../../runtime/target/{debug,release}/` — the repo
//!    layout, where the executable lives in `compiler/target/<profile>/`,
//! 4. `runtime/target/{debug,release}/` relative to the working directory.
//! Within 3 and 4 the profile matching the build mode is preferred
//! (`--release` links a release-built runtime: the runtime is part of
//! every generated program, so its profile is part of the program's
//! performance), falling back to whichever profile exists. If a
//! runtime crate directory is found (via 3 or 4) but the library is
//! missing, the CLI builds it once with `cargo build` and retries.

mod pkg;

use eris_lexer::diag;
use eris_lexer::Span;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::{Mutex, OnceLock};

fn usage() {
    eprintln!("eris — ErisScript compiler");
    eprintln!("usage:");
    eprintln!("  eris --version             print the ErisScript version");
    eprintln!("  eris check <file.ers> [--lang <code>]");
    eprintln!("  eris build <file.ers> [-o <output>] [--lang <code>] [--shared]");
    eprintln!("  eris run <file.ers> [--lang <code>]");
    eprintln!("  eris pkg resolve [<dir>]   resolve eris.toml dependencies into the shared store");
    eprintln!("  eris cache status          show the shared build cache (size, entries, cap)");
    eprintln!("  eris cache prune           evict least-recently-used cache entries over the cap");
    eprintln!("diagnostic language: --lang <code> or the ERIS_LANG env var (default: en)");
    eprintln!("build modes (Phase 10): default is debug (checked arithmetic, -O0);");
    eprintln!("  --release = wrapping arithmetic + -O3; -O0..-O3 override the");
    eprintln!("  optimization level only; --debug selects debug mode explicitly");
    eprintln!("  (the last of --release/--debug wins). Linking uses LLVM's ld.lld;");
    eprintln!("  ERIS_LINKER=cc forces the cc fallback, ERIS_LLD points at ld.lld.");
    eprintln!("cross-compile: --target <triple> emits an object file (.obj/.o) for");
    eprintln!("  the target instead of linking (foreign links need the target SDK)");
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
static SOURCES: Mutex<Vec<(String, String, usize)>> = Mutex::new(Vec::new());

fn set_lang(raw: Option<String>) {
    let raw = raw.or_else(|| env::var("ERIS_LANG").ok()).unwrap_or_else(|| "en".to_string());
    let _ = LANG.set(diag::normalize_lang(&raw));
}

fn lang() -> &'static str {
    LANG.get().map(|s| s.as_str()).unwrap_or("en")
}

fn register_source(display: &str, source: &str) {
    let mut sources = SOURCES.lock().unwrap();
    if !sources.iter().any(|(d, _, _)| d == display) {
        sources.push((display.to_string(), source.to_string(), 0));
    }
}

fn set_source_offset(display: &str, offset: usize) {
    let mut sources = SOURCES.lock().unwrap();
    if let Some((_, _, base)) = sources.iter_mut().find(|(d, _, _)| d == display) {
        *base = offset;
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
/// unambiguously belongs to (translating back from any merged-module
/// base offset), else fall back to the one-line format against `hint`.
fn report(hint: &Path, span: Span, view: &DiagView) {
    let (message, help) = localized(view);
    let candidates: Vec<(String, String, Span)> = {
        let sources = SOURCES.lock().unwrap();
        sources
            .iter()
            .filter_map(|(display, source, base)| {
                if span.start >= *base && span.end >= *base {
                    let local_span = Span {
                        start: span.start - *base,
                        end: span.end - *base,
                        line: span.line,
                        col: span.col,
                    };
                    if diag::span_matches_source(source, local_span) {
                        return Some((display.clone(), source.clone(), local_span));
                    }
                }
                None
            })
            .collect()
    };
    if candidates.len() == 1 {
        let (display, source, local_span) = &candidates[0];
        eprint!(
            "{}",
            diag::render_rich(
                display,
                source,
                *local_span,
                view.code,
                &message,
                help.as_deref(),
                view.note
            )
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
    source_len: usize,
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
            source_len: source.len(),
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
                // Package import (Phase 10, SPEC §9): a bare
                // specifier names a dependency of the enclosing
                // eris.toml project, resolved into the shared store
                // by `pkg::prepare_for_build` before linking.
                if let Some(file) = pkg::resolve_bare(&import.source) {
                    let dep = self.load(&file, &file)?;
                    deps.push((dep, import.clone()));
                    continue;
                }
                let args = vec![("source".to_string(), import.source.clone())];
                let message = format!(
                    "cannot resolve package `{}`: it is not a dependency of this project \
                     (declare it in eris.toml, or use a relative path or a `std:` module)",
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
            source_len: module.source.len(),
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
/// Extra library search directories for the final link, from
/// `--link-dir <dir>` / `-L <dir>` options.
static LINK_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Phase 10 build configuration, from `--release` / `--debug` /
/// `-O<n>` / `--target` / `--linker` options.
#[derive(Debug, Clone, Default)]
struct BuildCfg {
    /// True after `--release` (the last of --release/--debug wins).
    release: bool,
    /// Explicit `-O<n>` level; overrides the mode's default level
    /// but never its arithmetic semantics.
    opt_level: Option<u8>,
    /// `--target <triple>` for cross-compilation (object emission).
    target: Option<String>,
    /// `--linker <lld|cc>`; default: lld with cc fallback.
    linker: Option<String>,
}

static BUILD_CFG: Mutex<BuildCfg> = Mutex::new(BuildCfg {
    release: false,
    opt_level: None,
    target: None,
    linker: None,
});

impl BuildCfg {
    fn compile_options(&self) -> eris_codegen::CompileOptions {
        eris_codegen::CompileOptions {
            checked: !self.release,
            opt_level: self.opt_level.unwrap_or(if self.release { 3 } else { 0 }),
            target_triple: self.target.clone(),
        }
    }
}

fn c_include_dirs() -> Vec<PathBuf> {
    let mut dirs = C_INCLUDE_DIRS.lock().unwrap().clone();
    if let Some(env_dirs) = env::var_os("ERIS_C_INCLUDE") {
        for part in env::split_paths(&env_dirs) {
            if !part.as_os_str().is_empty() {
                dirs.push(part);
            }
        }
    }
    // Self-contained bundle layout: <exe_dir>/../include (and <exe_dir>/include)
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for inc in [dir.join("..").join("include"), dir.join("include")] {
                if inc.is_dir() {
                    dirs.push(inc);
                }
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

fn rebase_span(span: &mut Span, offset: usize) {
    span.start += offset;
    span.end += offset;
}

fn rebase_ident(ident: &mut Ident, offset: usize) {
    rebase_span(&mut ident.span, offset);
}

fn rebase_pattern(pattern: &mut Pattern, offset: usize) {
    match pattern {
        Pattern::Identifier(ident) => rebase_ident(ident, offset),
        Pattern::Array(elements) => {
            for elem in elements {
                match elem {
                    PatternElem::Pattern { pattern, default } => {
                        rebase_pattern(pattern, offset);
                        if let Some(d) = default {
                            rebase_expr(d, offset);
                        }
                    }
                    PatternElem::Rest(inner) => rebase_pattern(inner, offset),
                    PatternElem::Hole => {}
                }
            }
        }
        Pattern::Object(props) => {
            for prop in props {
                match prop {
                    PatternProp::Field { key_span, pattern, default, .. } => {
                        rebase_span(key_span, offset);
                        rebase_pattern(pattern, offset);
                        if let Some(d) = default {
                            rebase_expr(d, offset);
                        }
                    }
                    PatternProp::Rest(ident) => rebase_ident(ident, offset),
                }
            }
        }
    }
}

fn rebase_type_expr(ty: &mut TypeExpr, offset: usize) {
    rebase_span(&mut ty.span, offset);
    match &mut ty.kind {
        TypeExprKind::Named { args, .. } => {
            for arg in args {
                rebase_type_expr(arg, offset);
            }
        }
        TypeExprKind::Literal(_) => {}
        TypeExprKind::Array(inner) | TypeExprKind::Nullable(inner) => {
            rebase_type_expr(inner, offset);
        }
        TypeExprKind::Union(members) | TypeExprKind::Tuple(members) => {
            for m in members {
                rebase_type_expr(m, offset);
            }
        }
        TypeExprKind::Object(members) => {
            for m in members {
                rebase_span(&mut m.span, offset);
                rebase_type_expr(&mut m.ty, offset);
            }
        }
        TypeExprKind::Function { params, return_type } => {
            for p in params {
                if let Some(name) = &mut p.name {
                    rebase_ident(name, offset);
                }
                rebase_type_expr(&mut p.ty, offset);
            }
            rebase_type_expr(return_type, offset);
        }
    }
}

fn rebase_param(param: &mut Param, offset: usize) {
    rebase_span(&mut param.span, offset);
    rebase_pattern(&mut param.pattern, offset);
    if let Some(t) = &mut param.ty {
        rebase_type_expr(t, offset);
    }
    if let Some(d) = &mut param.default {
        rebase_expr(d, offset);
    }
}

fn rebase_function(f: &mut Function, offset: usize) {
    rebase_span(&mut f.span, offset);
    if let Some(name) = &mut f.name {
        rebase_ident(name, offset);
    }
    for tp in &mut f.type_params {
        rebase_ident(tp, offset);
    }
    for param in &mut f.params {
        rebase_param(param, offset);
    }
    if let Some(ret) = &mut f.return_type {
        rebase_type_expr(ret, offset);
    }
    for stmt in &mut f.body {
        rebase_stmt(stmt, offset);
    }
}

fn rebase_var_decl(decl: &mut VariableDeclaration, offset: usize) {
    rebase_span(&mut decl.span, offset);
    for d in &mut decl.declarations {
        rebase_span(&mut d.span, offset);
        rebase_pattern(&mut d.pattern, offset);
        if let Some(t) = &mut d.ty {
            rebase_type_expr(t, offset);
        }
        if let Some(init) = &mut d.init {
            rebase_expr(init, offset);
        }
    }
}

fn rebase_object_key(key: &mut ObjectKey, offset: usize) {
    match key {
        ObjectKey::Identifier(_, s)
        | ObjectKey::String(_, s)
        | ObjectKey::Number(_, s) => rebase_span(s, offset),
        ObjectKey::Computed(e) => rebase_expr(e, offset),
    }
}

fn rebase_call_arg(arg: &mut CallArgument, offset: usize) {
    match arg {
        CallArgument::Expression(e) | CallArgument::Spread(e) => rebase_expr(e, offset),
    }
}

fn rebase_stmt(stmt: &mut Stmt, offset: usize) {
    rebase_span(&mut stmt.span, offset);
    match &mut stmt.kind {
        StmtKind::Empty => {}
        StmtKind::Block(stmts) | StmtKind::Unsafe(stmts) => {
            for s in stmts {
                rebase_stmt(s, offset);
            }
        }
        StmtKind::Expression(e) | StmtKind::Throw(e) => rebase_expr(e, offset),
        StmtKind::VariableDeclaration(decl) => rebase_var_decl(decl, offset),
        StmtKind::FunctionDeclaration(f) => rebase_function(f, offset),
        StmtKind::Return(e) => {
            if let Some(e) = e {
                rebase_expr(e, offset);
            }
        }
        StmtKind::If { condition, consequent, alternate } => {
            rebase_expr(condition, offset);
            rebase_stmt(consequent, offset);
            if let Some(alt) = alternate {
                rebase_stmt(alt, offset);
            }
        }
        StmtKind::While { condition, body } => {
            rebase_expr(condition, offset);
            rebase_stmt(body, offset);
        }
        StmtKind::DoWhile { body, condition } => {
            rebase_stmt(body, offset);
            rebase_expr(condition, offset);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                match &mut **init {
                    ForInit::VariableDeclaration(decl) => rebase_var_decl(decl, offset),
                    ForInit::Expression(e) => rebase_expr(e, offset),
                }
            }
            if let Some(c) = condition {
                rebase_expr(c, offset);
            }
            if let Some(u) = update {
                rebase_expr(u, offset);
            }
            rebase_stmt(body, offset);
        }
        StmtKind::ForEach { head, iterable, body, .. } => {
            match head {
                ForEachHead::Declaration { pattern, ty, .. } => {
                    rebase_pattern(pattern, offset);
                    if let Some(t) = ty {
                        rebase_type_expr(t, offset);
                    }
                }
                ForEachHead::Expression(e) => rebase_expr(e, offset),
            }
            rebase_expr(iterable, offset);
            rebase_stmt(body, offset);
        }
        StmtKind::Break(label) | StmtKind::Continue(label) => {
            if let Some(ident) = label {
                rebase_ident(ident, offset);
            }
        }
        StmtKind::Try { block, handler, finalizer } => {
            for s in block {
                rebase_stmt(s, offset);
            }
            if let Some(h) = handler {
                rebase_span(&mut h.span, offset);
                if let Some(p) = &mut h.param {
                    rebase_pattern(p, offset);
                }
                for s in &mut h.body {
                    rebase_stmt(s, offset);
                }
            }
            if let Some(fin) = finalizer {
                for s in fin {
                    rebase_stmt(s, offset);
                }
            }
        }
        StmtKind::ClassDeclaration(decl) => {
            rebase_span(&mut decl.span, offset);
            rebase_ident(&mut decl.name, offset);
            for tp in &mut decl.type_params {
                rebase_ident(tp, offset);
            }
            if let Some(ext) = &mut decl.extends {
                rebase_type_expr(ext, offset);
            }
            for imp in &mut decl.implements {
                rebase_type_expr(imp, offset);
            }
            for member in &mut decl.members {
                match member {
                    ClassMember::Field { name, ty, init, span, .. } => {
                        rebase_span(span, offset);
                        rebase_ident(name, offset);
                        if let Some(t) = ty {
                            rebase_type_expr(t, offset);
                        }
                        if let Some(i) = init {
                            rebase_expr(i, offset);
                        }
                    }
                    ClassMember::Method { function, .. } => rebase_function(function, offset),
                }
            }
        }
        StmtKind::InterfaceDeclaration(decl) => {
            rebase_span(&mut decl.span, offset);
            rebase_ident(&mut decl.name, offset);
            for tp in &mut decl.type_params {
                rebase_ident(tp, offset);
            }
            for ext in &mut decl.extends {
                rebase_type_expr(ext, offset);
            }
            for member in &mut decl.members {
                match member {
                    InterfaceMember::Field { ty, span, .. } => {
                        rebase_span(span, offset);
                        rebase_type_expr(ty, offset);
                    }
                    InterfaceMember::Method { name, params, return_type, span } => {
                        rebase_span(span, offset);
                        rebase_ident(name, offset);
                        for p in params {
                            rebase_param(p, offset);
                        }
                        if let Some(r) = return_type {
                            rebase_type_expr(r, offset);
                        }
                    }
                }
            }
        }
        StmtKind::TypeAliasDeclaration(decl) => {
            rebase_span(&mut decl.span, offset);
            rebase_ident(&mut decl.name, offset);
            for tp in &mut decl.type_params {
                rebase_ident(tp, offset);
            }
            rebase_type_expr(&mut decl.target, offset);
        }
        StmtKind::Switch { discriminant, cases } => {
            rebase_expr(discriminant, offset);
            for case in cases {
                rebase_span(&mut case.span, offset);
                if let Some(t) = &mut case.test {
                    rebase_expr(t, offset);
                }
                for s in &mut case.body {
                    rebase_stmt(s, offset);
                }
            }
        }
    }
}

fn rebase_expr(expr: &mut Expr, offset: usize) {
    rebase_span(&mut expr.span, offset);
    match &mut expr.kind {
        ExprKind::Literal(_) | ExprKind::This | ExprKind::Super => {}
        ExprKind::Identifier(ident) => rebase_ident(ident, offset),
        ExprKind::Array(elements) => {
            for elem in elements {
                match elem {
                    ArrayElement::Expression(e) | ArrayElement::Spread(e) => {
                        rebase_expr(e, offset);
                    }
                }
            }
        }
        ExprKind::Object(properties) => {
            for prop in properties {
                match prop {
                    ObjectProperty::KeyValue { key, value } => {
                        rebase_object_key(key, offset);
                        rebase_expr(value, offset);
                    }
                    ObjectProperty::Shorthand(ident) => rebase_ident(ident, offset),
                    ObjectProperty::Spread(e) => rebase_expr(e, offset),
                    ObjectProperty::Method { key, function } => {
                        rebase_object_key(key, offset);
                        rebase_function(function, offset);
                    }
                }
            }
        }
        ExprKind::Function(f) => rebase_function(f, offset),
        ExprKind::ArrowFunction { params, return_type, body, .. } => {
            for p in params {
                rebase_param(p, offset);
            }
            if let Some(r) = return_type {
                rebase_type_expr(r, offset);
            }
            match body {
                ArrowBody::Expression(e) => rebase_expr(e, offset),
                ArrowBody::Block(stmts) => {
                    for s in stmts {
                        rebase_stmt(s, offset);
                    }
                }
            }
        }
        ExprKind::Template { expressions, .. } => {
            for e in expressions {
                rebase_expr(e, offset);
            }
        }
        ExprKind::Unary { argument, .. }
        | ExprKind::AddressOf(argument)
        | ExprKind::Deref(argument)
        | ExprKind::Update { argument, .. } => rebase_expr(argument, offset),
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            rebase_expr(left, offset);
            rebase_expr(right, offset);
        }
        ExprKind::Assignment { target, value, .. } => {
            rebase_expr(target, offset);
            rebase_expr(value, offset);
        }
        ExprKind::Conditional { condition, consequent, alternate } => {
            rebase_expr(condition, offset);
            rebase_expr(consequent, offset);
            rebase_expr(alternate, offset);
        }
        ExprKind::Call { callee, type_args, arguments, .. } => {
            rebase_expr(callee, offset);
            for t in type_args {
                rebase_type_expr(t, offset);
            }
            for a in arguments {
                rebase_call_arg(a, offset);
            }
        }
        ExprKind::Member { object, property, .. } => {
            rebase_expr(object, offset);
            match property {
                MemberProperty::Identifier(ident) => rebase_ident(ident, offset),
                MemberProperty::Computed(e) => rebase_expr(e, offset),
            }
        }
        ExprKind::New { callee, type_args, arguments } => {
            rebase_expr(callee, offset);
            for t in type_args {
                rebase_type_expr(t, offset);
            }
            if let Some(args) = arguments {
                for a in args {
                    rebase_call_arg(a, offset);
                }
            }
        }
    }
}

fn rebase_program_spans(program: &mut Program, offset: usize) {
    if offset == 0 {
        return;
    }
    rebase_span(&mut program.span, offset);
    for import in &mut program.imports {
        rebase_span(&mut import.span, offset);
    }
    for stmt in &mut program.body {
        rebase_stmt(stmt, offset);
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
    // Rebase each module's byte spans into disjoint ranges so the
    // checker's `expr_types` map (keyed by span.start) cannot collide
    // across merged modules.
    let mut next_offset: usize = 0;
    for &idx in &order {
        let base = next_offset;
        if base > 0 {
            rebase_program_spans(&mut loader.modules[idx].program, base);
            set_source_offset(&loader.modules[idx].display.display().to_string(), base);
        }
        next_offset += loader.modules[idx].source_len + 16;
    }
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

fn runtime_lib_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["eris_runtime.lib", "liberis_runtime.a"]
    }
    #[cfg(not(windows))]
    {
        &["liberis_runtime.a"]
    }
}

fn find_runtime() -> Option<PathBuf> {
    // The runtime is linked into every generated program, so its own
    // optimization profile is part of the program's performance: a
    // `--release` build must not silently link a debug-built runtime
    // (measured: the exception frame bookkeeping alone cost ~4x more
    // per call from the debug build). Prefer the profile matching
    // the build mode; fall back to whichever profile exists.
    let release = BUILD_CFG.lock().unwrap().release;
    let profiles: [&str; 2] = if release { ["release", "debug"] } else { ["debug", "release"] };
    let lib_names = runtime_lib_names();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_path) = env::var("ERIS_RUNTIME") {
        candidates.push(PathBuf::from(env_path));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Self-contained bundle layout: <exe_dir>/../lib/liberis_rt_self.a (or eris_rt_self.lib)
            for self_name in ["liberis_rt_self.a", "eris_rt_self.lib"] {
                candidates.push(dir.join("..").join("lib").join(self_name));
                candidates.push(dir.join("lib").join(self_name));
                candidates.push(dir.join(self_name));
            }
            for lib_name in lib_names {
                candidates.push(dir.join(lib_name));
            }
            for profile in profiles {
                for lib_name in lib_names {
                    candidates.push(
                        dir.join("../../../runtime/target")
                            .join(profile)
                            .join(lib_name),
                    );
                }
            }
        }
    }
    for profile in profiles {
        for lib_name in lib_names {
            candidates.push(
                PathBuf::from("runtime/target").join(profile).join(lib_name),
            );
        }
    }
    for candidate in &candidates {
        if candidate.exists() {
            return Some(candidate.clone());
        }
    }
    // Auto-build: find a runtime crate directory near the candidates and
    // build it once (in the build mode's profile), then look again.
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
            if release {
                cargo.arg("--release");
            }
            // `cargo` may live in ~/.cargo/bin without being on PATH.
            #[cfg(not(windows))]
            if let Ok(home) = env::var("HOME") {
                let path = env::var("PATH").unwrap_or_default();
                cargo.env("PATH", format!("{home}/.cargo/bin:{path}"));
            }
            #[cfg(windows)]
            if let Ok(profile_dir) = env::var("USERPROFILE") {
                let path = env::var("PATH").unwrap_or_default();
                cargo.env("PATH", format!("{profile_dir}\\.cargo\\bin;{path}"));
            }
            match cargo.status() {
                Ok(status) if status.success() => {}
                _ => continue,
            }
            for profile in profiles {
                for lib_name in lib_names {
                    let lib = dir.join("target").join(profile).join(lib_name);
                    if lib.exists() {
                        return Some(lib);
                    }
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

// ---------------------------------------------------------------------
// Linking (Phase 10): LLVM's lld is the primary linker — `eris
// build` needs only eris + LLVM on the machine, no gcc/cc. The C
// runtime startup files (Scrt1.o/crti.o/crtn.o) and libc come from
// the system library directories (they are data files shipped with
// the C library, not the C compiler). `cc` remains as a documented
// fallback for machines where lld or the startup files are missing
// (ERIS_LINKER=cc forces it; ERIS_LINKER=lld forbids the fallback).
// ---------------------------------------------------------------------

/// Directories searched for C runtime startup files and libraries.
#[cfg(not(windows))]
const SYS_LIB_DIRS: &[&str] = &[
    "/usr/lib/x86_64-linux-gnu",
    "/lib/x86_64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/usr/lib64",
    "/usr/lib",
    "/lib",
];

#[cfg(not(windows))]
fn find_sys_file(name: &str) -> Option<PathBuf> {
    SYS_LIB_DIRS.iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

/// The gcc-private library directory (e.g.
/// `/usr/lib/gcc/x86_64-linux-gnu/13`) holding `libgcc_s.so`,
/// used only when the versioned runtime library is absent.
#[cfg(not(windows))]
fn find_gcc_lib_dir() -> Option<PathBuf> {
    for base in ["/usr/lib/gcc/x86_64-linux-gnu", "/usr/lib/gcc/aarch64-linux-gnu"] {
        let Ok(entries) = std::fs::read_dir(base) else { continue };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("libgcc_s.so").exists())
            .collect();
        versions.sort();
        if let Some(v) = versions.pop() {
            return Some(v);
        }
    }
    None
}

#[cfg(not(windows))]
fn find_ld_lld() -> Option<PathBuf> {
    if let Ok(p) = env::var("ERIS_LLD") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    // Self-contained bundle layout: prefer ld.lld next to the compiler binary.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("ld.lld"), dir.join("lld")] {
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
    }
    for cand in ["/usr/lib/llvm-18/bin/ld.lld", "/usr/local/bin/ld.lld"] {
        let p = PathBuf::from(cand);
        if p.exists() {
            return Some(p);
        }
    }
    // PATH lookup (a bare name is returned as-is; the spawn decides).
    for name in ["ld.lld", "ld.lld-18", "lld"] {
        if Command::new(name).arg("--version").output().is_ok_and(|o| o.status.success()) {
            return Some(PathBuf::from(name));
        }
    }
    None
}

#[cfg(not(windows))]
fn dynamic_linker_path() -> Option<PathBuf> {
    let triple = eris_codegen::host_triple();
    let names: &[&str] = if triple.contains("aarch64") {
        &["ld-linux-aarch64.so.1"]
    } else if triple.contains("musl") {
        &["ld-musl-x86_64.so.1"]
    } else {
        &["ld-linux-x86-64.so.2"]
    };
    for name in names {
        for dir in ["/lib64", "/lib", "/usr/lib64", "/lib/x86_64-linux-gnu", "/lib/aarch64-linux-gnu"] {
            let p = Path::new(dir).join(name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Link with ld.lld directly. Returns Err(reason) when a required
/// piece is missing so the caller can fall back to cc.
///
/// Size policy (Phase 10.5): `--gc-sections` always — the runtime
/// staticlib is one archive of per-function sections, and only the
/// sections a program actually reaches should survive the link
/// (without this, every program carried the whole runtime, including
/// e.g. the regex engine, plus whatever of std the pulled objects
/// touched). Release builds also get `--strip-all`: the runtime
/// archive's objects carry DWARF from the precompiled
/// std/compiler_builtins, which accounted for roughly half of a
/// release hello-world's file size. ErisScript stack traces do not
/// use ELF symbols (frame records carry name/file/line strings), so
/// stripping costs nothing user-visible; `.dynsym` is kept, so
/// `--shared` exports survive. Debug builds keep symbols and DWARF
/// so the binaries stay debuggable.
#[cfg(not(windows))]
fn link_with_lld(obj: &Path, runtime: &Path, out: &Path, shared: bool, release: bool) -> Result<(), String> {
    let lld = find_ld_lld().ok_or("ld.lld not found")?;
    let mut cmd = Command::new(&lld);
    cmd.arg("--gc-sections");
    if release {
        cmd.arg("--strip-all");
    }
    if shared {
        cmd.arg("-shared");
    } else {
        // PIE executable from the Scrt1 startup (our objects and the
        // runtime are position-independent); fall back to the plain
        // crt1 non-PIE form when Scrt1 is unavailable.
        let pie = find_sys_file("Scrt1.o");
        let crt1 = match (&pie, find_sys_file("crt1.o")) {
            (Some(p), _) => {
                cmd.arg("-pie");
                Some(p.clone())
            }
            (None, Some(p)) => Some(p),
            (None, None) => None,
        }
        .ok_or("crt1.o/Scrt1.o not found (C runtime startup files)")?;
        let crti = find_sys_file("crti.o").ok_or("crti.o not found")?;
        let crtn = find_sys_file("crtn.o").ok_or("crtn.o not found")?;
        let dyn_linker = dynamic_linker_path().ok_or("dynamic linker (ld-linux) not found")?;
        cmd.arg("--dynamic-linker").arg(&dyn_linker);
        cmd.arg(&crt1).arg(&crti);
        cmd.arg(obj).arg(runtime).arg(&crtn);
    }
    if shared {
        cmd.arg(obj).arg(runtime);
    }
    cmd.arg("-o").arg(out);
    for dir in LINK_DIRS.lock().unwrap().iter() {
        cmd.arg(format!("-L{}", dir.display()));
    }
    for dir in SYS_LIB_DIRS {
        cmd.arg(format!("-L{dir}"));
    }
    for lib in LINK_LIBS.lock().unwrap().iter() {
        if lib.contains('/') || lib.ends_with(".a") || lib.ends_with(".so") {
            cmd.arg(lib);
        } else {
            cmd.arg(format!("-l{lib}"));
        }
    }
    cmd.arg("-lpthread").arg("-ldl").arg("-lm").arg("-lc");
    // The Rust-built runtime references the _Unwind_* personality
    // routines; `cc` supplies them implicitly from libgcc_s. With
    // lld, pass the versioned runtime library (found in the system
    // lib dir) as a direct input — its SONAME is what gets
    // recorded. Fall back to the gcc-private dir's linker script.
    if let Some(gcc_s) = find_sys_file("libgcc_s.so.1") {
        cmd.arg(gcc_s);
    } else if let Some(dir) = find_gcc_lib_dir() {
        cmd.arg(format!("-L{}", dir.display())).arg("-lgcc_s");
    }
    match cmd.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("ld.lld exited with {status}")),
        Err(e) => Err(format!("cannot run ld.lld: {e}")),
    }
}

#[cfg(not(windows))]
fn link_with_cc(obj: &Path, runtime: &Path, out: &Path, shared: bool, release: bool) -> Result<(), String> {
    let mut link = Command::new("cc");
    if shared {
        link.arg("-shared");
    }
    // Same size policy as the lld path (see link_with_lld).
    link.arg("-Wl,--gc-sections");
    if release {
        link.arg("-s");
    }
    link.arg(obj).arg(runtime).arg("-o").arg(out);
    for dir in LINK_DIRS.lock().unwrap().iter() {
        link.arg(format!("-L{}", dir.display()));
    }
    for lib in LINK_LIBS.lock().unwrap().iter() {
        if lib.contains('/') || lib.ends_with(".a") || lib.ends_with(".so") {
            link.arg(lib);
        } else {
            link.arg(format!("-l{lib}"));
        }
    }
    match link.arg("-lpthread").arg("-ldl").arg("-lm").status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("cc exited with {status}")),
        Err(e) => Err(format!("cannot run `cc`: {e}")),
    }
}

#[cfg(windows)]
fn sorted_subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut subs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subs.sort();
    subs
}

#[cfg(windows)]
fn find_msvc_tool_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let vs_roots = [
        r"C:\Program Files\Microsoft Visual Studio",
        r"C:\Program Files (x86)\Microsoft Visual Studio",
    ];
    for root in vs_roots {
        for year in sorted_subdirs(Path::new(root)).into_iter().rev() {
            for edition in sorted_subdirs(&year) {
                let msvc_base = edition.join("VC").join("Tools").join("MSVC");
                if let Some(latest) = sorted_subdirs(&msvc_base).pop() {
                    out.push(latest);
                }
            }
        }
    }
    out
}

#[cfg(windows)]
fn find_windows_lib_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(lib_env) = env::var_os("LIB") {
        for p in env::split_paths(&lib_env) {
            if !p.as_os_str().is_empty() && p.is_dir() {
                dirs.push(p);
            }
        }
    }
    if !dirs.is_empty() {
        return dirs;
    }
    for msvc in find_msvc_tool_dirs() {
        let lib_x64 = msvc.join("lib").join("x64");
        if lib_x64.is_dir() {
            dirs.push(lib_x64);
            break;
        }
    }
    let kits_base = Path::new(r"C:\Program Files (x86)\Windows Kits\10\Lib");
    if let Some(latest_kit) = sorted_subdirs(kits_base).pop() {
        let ucrt = latest_kit.join("ucrt").join("x64");
        let um = latest_kit.join("um").join("x64");
        if ucrt.is_dir() {
            dirs.push(ucrt);
        }
        if um.is_dir() {
            dirs.push(um);
        }
    }
    dirs
}

#[cfg(windows)]
fn find_lld_link() -> Option<PathBuf> {
    if let Ok(p) = env::var("ERIS_LLD") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    // Self-contained bundle layout: prefer lld-link.exe next to eris.exe.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["lld-link.exe", "ld.lld.exe", "lld.exe"] {
                let cand = dir.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    for env_key in ["LLVM_SYS_181_PREFIX", "LLVM_SYS_180_PREFIX", "LIBCLANG_PATH"] {
        if let Ok(base) = env::var(env_key) {
            let b = PathBuf::from(base);
            for rel in ["bin/lld-link.exe", "Library/bin/lld-link.exe", "lld-link.exe", "../bin/lld-link.exe"] {
                let cand = b.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    for name in ["lld-link", "lld-link.exe"] {
        if Command::new(name).arg("--version").output().is_ok_and(|o| o.status.success()) {
            return Some(PathBuf::from(name));
        }
    }
    None
}

#[cfg(windows)]
fn find_msvc_link() -> Option<PathBuf> {
    for msvc in find_msvc_tool_dirs() {
        let cand = msvc.join("bin").join("Hostx64").join("x64").join("link.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

#[cfg(windows)]
fn find_cc_windows() -> Option<PathBuf> {
    if let Ok(p) = env::var("ERIS_CC") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    // Self-contained bundle layout: prefer clang.exe next to eris.exe.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join("clang.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for env_key in ["LLVM_SYS_181_PREFIX", "LLVM_SYS_180_PREFIX", "LIBCLANG_PATH"] {
        if let Ok(base) = env::var(env_key) {
            let b = PathBuf::from(base);
            for rel in ["bin/clang.exe", "Library/bin/clang.exe", "clang.exe", "../bin/clang.exe"] {
                let cand = b.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    for name in ["clang", "gcc", "cc"] {
        if Command::new(name).arg("--version").output().is_ok_and(|o| o.status.success()) {
            return Some(PathBuf::from(name));
        }
    }
    None
}

#[cfg(windows)]
fn link_with_msvc_linker(
    linker: &Path,
    obj: &Path,
    runtime: &Path,
    out: &Path,
    shared: bool,
    release: bool,
) -> Result<(), String> {
    let mut cmd = Command::new(linker);
    cmd.arg("/NOLOGO");
    if shared {
        cmd.arg("/DLL");
    } else {
        cmd.arg("/SUBSYSTEM:CONSOLE");
    }
    cmd.arg("/OPT:REF");
    if release {
        cmd.arg("/OPT:ICF");
    }
    cmd.arg("/NODEFAULTLIB:libcmt");
    cmd.arg(format!("/OUT:{}", out.display()));
    for dir in LINK_DIRS.lock().unwrap().iter() {
        cmd.arg(format!("/LIBPATH:{}", dir.display()));
    }
    for dir in find_windows_lib_dirs() {
        cmd.arg(format!("/LIBPATH:{}", dir.display()));
    }
    cmd.arg(obj).arg(runtime);
    for lib in LINK_LIBS.lock().unwrap().iter() {
        let lower = lib.to_ascii_lowercase();
        if lib.contains('\\') || lib.contains('/') || lower.ends_with(".lib") || lower.ends_with(".obj") {
            cmd.arg(lib);
        } else {
            cmd.arg(format!("{lib}.lib"));
        }
    }
    for sys_lib in [
        "msvcrt.lib",
        "ucrt.lib",
        "vcruntime.lib",
        "legacy_stdio_definitions.lib",
        "kernel32.lib",
        "advapi32.lib",
        "bcrypt.lib",
        "ntdll.lib",
        "userenv.lib",
        "ws2_32.lib",
        "dbghelp.lib",
        "shell32.lib",
        "ole32.lib",
        "user32.lib",
    ] {
        cmd.arg(sys_lib);
    }
    match cmd.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{} exited with {status}", linker.display())),
        Err(e) => Err(format!("cannot run {}: {e}", linker.display())),
    }
}

#[cfg(windows)]
fn link_with_lld(obj: &Path, runtime: &Path, out: &Path, shared: bool, release: bool) -> Result<(), String> {
    let lld = find_lld_link().ok_or("lld-link not found")?;
    link_with_msvc_linker(&lld, obj, runtime, out, shared, release)
}

#[cfg(windows)]
fn link_with_cc(obj: &Path, runtime: &Path, out: &Path, shared: bool, _release: bool) -> Result<(), String> {
    let cc = find_cc_windows().ok_or("clang/cc not found")?;
    let mut link = Command::new(&cc);
    if shared {
        link.arg("-shared");
    }
    link.arg(obj).arg(runtime).arg("-o").arg(out);
    for dir in LINK_DIRS.lock().unwrap().iter() {
        link.arg(format!("-L{}", dir.display()));
    }
    for lib in LINK_LIBS.lock().unwrap().iter() {
        let lower = lib.to_ascii_lowercase();
        if lib.contains('\\') || lib.contains('/') || lower.ends_with(".lib") || lower.ends_with(".a") {
            link.arg(lib);
        } else {
            link.arg(format!("-l{lib}"));
        }
    }
    for sys_lib in [
        "-lkernel32",
        "-ladvapi32",
        "-lbcrypt",
        "-lntdll",
        "-luserenv",
        "-lws2_32",
        "-ldbghelp",
        "-lshell32",
        "-lole32",
        "-luser32",
    ] {
        link.arg(sys_lib);
    }
    match link.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{} exited with {status}", cc.display())),
        Err(e) => Err(format!("cannot run {}: {e}", cc.display())),
    }
}

/// Link the compiled object + runtime into `out`, preferring lld.
fn link_binary(obj: &Path, runtime: &Path, out: &Path, shared: bool, linker: Option<&str>) -> bool {
    let forced = linker.map(|s| s.to_string()).or_else(|| env::var("ERIS_LINKER").ok());
    let release = BUILD_CFG.lock().unwrap().release;
    match forced.as_deref() {
        Some("cc") | Some("clang") => match link_with_cc(obj, runtime, out, shared, release) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("error: linking failed ({e})");
                false
            }
        },
        Some("lld") => match link_with_lld(obj, runtime, out, shared, release) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("error: linking failed ({e})");
                false
            }
        },
        #[cfg(windows)]
        Some("link") | Some("msvc") => match find_msvc_link() {
            Some(exe) => match link_with_msvc_linker(&exe, obj, runtime, out, shared, release) {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("error: linking failed ({e})");
                    false
                }
            },
            None => {
                eprintln!("error: linking failed (MSVC link.exe not found)");
                false
            }
        },
        _ => match link_with_lld(obj, runtime, out, shared, release) {
            Ok(()) => true,
            Err(e) => {
                #[cfg(windows)]
                {
                    if let Some(exe) = find_msvc_link() {
                        eprintln!("eris: lld-link unavailable ({e}); falling back to MSVC link.exe");
                        if let Ok(()) = link_with_msvc_linker(&exe, obj, runtime, out, shared, release) {
                            return true;
                        }
                    }
                }
                eprintln!("eris: lld link unavailable ({e}); falling back to cc");
                match link_with_cc(obj, runtime, out, shared, release) {
                    Ok(()) => true,
                    Err(e2) => {
                        eprintln!("error: linking failed ({e2})");
                        false
                    }
                }
            }
        },
    }
}

fn build_to(path: &Path, out: &Path, shared: bool) -> bool {
    let cfg = BUILD_CFG.lock().unwrap().clone();
    let options = cfg.compile_options();
    // Phase 10 build cache: inside a project, a content-keyed hit
    // skips the whole compile+link (the same program is built once
    // and reused across projects). Foreign-target object emission
    // is not cached.
    let mode_tag = format!(
        "checked={} opt={} shared={}",
        options.checked, options.opt_level, shared
    );
    let cache_key = if cfg.target.is_none() {
        pkg::current_cache_key(path, &mode_tag)
    } else {
        None
    };
    if let Some(key) = &cache_key {
        if pkg::cache_fetch(key, out) {
            return true;
        }
    }
    let Some(front) = frontend(path) else { return false };
    let module_name = path.display().to_string();
    let Some(mir) = lower(path, &front) else { return false };
    let report_errors = |errors: &Vec<eris_codegen::CodegenError>| {
        for error in errors {
            report(path, error.span, &DiagView {
                code: error.code,
                args: &error.args,
                message: &error.message,
                help: error.help.as_deref(),
                note: error.note.as_deref(),
            });
        }
    };
    // Phase 10: a foreign --target stops at object emission —
    // linking for another platform needs that platform's SDK
    // libraries, which eris does not bundle.
    if let Some(triple) = &cfg.target {
        if *triple != eris_codegen::host_triple() {
            return match eris_codegen::compile_to_object_with_options(&mir, &module_name, out, &options) {
                Ok(()) => {
                    eprintln!(
                        "eris: wrote object for target {triple} to {} \
                         (not linked: cross-linking needs the target platform's SDK)",
                        out.display()
                    );
                    true
                }
                Err(errors) => {
                    report_errors(&errors);
                    false
                }
            };
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "eris_out".to_string());
    let obj_ext = if cfg!(windows) { "obj" } else { "o" };
    let obj = env::temp_dir().join(format!("eris-{}-{stem}.{obj_ext}", std::process::id()));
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
        eris_codegen::compile_shared_object_with_options(&mir, &module_name, &obj, exports, &options)
    } else {
        eris_codegen::compile_to_object_with_options(&mir, &module_name, &obj, &options)
    };
    if let Err(errors) = compiled {
        report_errors(&errors);
        return false;
    }
    let Some(runtime) = find_runtime() else {
        let expected = runtime_lib_names()[0];
        eprintln!(
            "error: {expected} not found; build it with `cargo build` in the \
             runtime/ directory or set ERIS_RUNTIME to its path"
        );
        let _ = std::fs::remove_file(&obj);
        return false;
    };
    let ok = link_binary(&obj, &runtime, out, shared, cfg.linker.as_deref());
    let _ = std::fs::remove_file(&obj);
    if ok {
        if let Some(key) = &cache_key {
            pkg::cache_store(key, out);
        }
    }
    ok
}

fn main() -> ExitCode {
    // Extract the global `--lang <code>` / `--lang=<code>` option
    // wherever it appears; the rest keeps the positional layout.
    let mut lang_arg: Option<String> = None;
    let mut dump_mir = false;
    let mut shared = false;
    let mut version_flag = false;
    let mut args: Vec<String> = Vec::new();
    let mut raw = env::args().skip(1).peekable();
    while let Some(arg) = raw.next() {
        if arg == "--lang" {
            lang_arg = raw.next();
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            lang_arg = Some(value.to_string());
        } else if arg == "--version" {
            version_flag = true;
        } else if arg == "--dump-mir" {
            dump_mir = true;
        } else if arg == "--shared" {
            shared = true;
        } else if arg == "--release" {
            BUILD_CFG.lock().unwrap().release = true;
        } else if arg == "--debug" {
            BUILD_CFG.lock().unwrap().release = false;
        } else if let Some(level) = arg.strip_prefix("-O") {
            let level = if level.is_empty() {
                raw.next().unwrap_or_default()
            } else {
                level.to_string()
            };
            if let Ok(n) = level.parse::<u8>() {
                if n <= 3 {
                    BUILD_CFG.lock().unwrap().opt_level = Some(n);
                }
            }
        } else if arg == "--target" {
            BUILD_CFG.lock().unwrap().target = raw.next();
        } else if let Some(value) = arg.strip_prefix("--target=") {
            BUILD_CFG.lock().unwrap().target = Some(value.to_string());
        } else if arg == "--linker" {
            BUILD_CFG.lock().unwrap().linker = raw.next();
        } else if let Some(value) = arg.strip_prefix("--linker=") {
            BUILD_CFG.lock().unwrap().linker = Some(value.to_string());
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
        } else if arg == "--link-dir" || arg == "-L" {
            if let Some(dir) = raw.next() {
                LINK_DIRS.lock().unwrap().push(PathBuf::from(dir));
            }
        } else if let Some(value) = arg.strip_prefix("--link-dir=") {
            LINK_DIRS.lock().unwrap().push(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("-L") {
            if !value.is_empty() {
                LINK_DIRS.lock().unwrap().push(PathBuf::from(value));
            }
        } else {
            args.push(arg);
        }
    }
    set_lang(lang_arg);
    if version_flag {
        println!("eris {}", pkg::ERIS_VERSION);
        return ExitCode::SUCCESS;
    }
    if args.is_empty() {
        usage();
        return ExitCode::FAILURE;
    }
    let cmd = args[0].as_str();
    // Phase 10 package tooling subcommands (no source file).
    match cmd {
        "pkg" => return pkg::cmd_pkg(&args[1..]),
        "cache" => return pkg::cmd_cache(&args[1..]),
        _ => {}
    }
    // `eris build` with no file builds the eris.toml project's
    // entry point (resolving its dependencies first).
    let file = if args.len() >= 2 {
        PathBuf::from(&args[1])
    } else if cmd == "build" {
        match pkg::project_entry(Path::new(".")) {
            Some(entry) => entry,
            None => {
                usage();
                return ExitCode::FAILURE;
            }
        }
    } else {
        usage();
        return ExitCode::FAILURE;
    };
    // Resolve the enclosing project's dependencies (if any) so the
    // module linker can resolve bare package specifiers.
    pkg::prepare_for_build(&file);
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
            let default_ext = if cfg!(windows) {
                if shared { "dll" } else { "exe" }
            } else {
                ""
            };
            let out = if args.len() >= 4 && args[2] == "-o" {
                PathBuf::from(&args[3])
            } else if args.len() == 1 {
                // Bare `eris build` in a project directory: output
                // is <project root>/<package name>.
                pkg::project_output(Path::new("."))
                    .unwrap_or_else(|| file.with_extension(default_ext))
            } else if args.len() == 2 {
                file.with_extension(default_ext)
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
            if BUILD_CFG.lock().unwrap().target.is_some() {
                eprintln!("error: --target cannot be used with `eris run` (the binary would not run on this machine)");
                return ExitCode::FAILURE;
            }
            let bin_name = if cfg!(windows) {
                format!("eris-run-{}.exe", std::process::id())
            } else {
                format!("eris-run-{}", std::process::id())
            };
            let bin = env::temp_dir().join(bin_name);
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
