//! ErisScript LLVM code generation (PLAN.md Phases 5–6).
//!
//! Like the rest of the Rust compiler, this crate is bootstrap-stage:
//! the end state (PLAN.md Phase 11) is a self-hosted compiler written
//! in ErisScript, with Rust eliminated entirely.
//!
//! STATUS: Phase 6 adds, on top of the Phase 5 foundation below:
//! - typed objects and tuples as heap structs with a static layout
//!   descriptor (the runtime frees/collects through it), object
//!   literals with spread (later properties win), destructuring;
//! - classes: fields (with initializers), methods, constructors,
//!   statics (fields are globals initialised in `main`, methods are
//!   plain functions), single inheritance with `super(...)` /
//!   `super.m(...)`, and dynamic dispatch through a method-table
//!   pointer stored in the object (fields start after it);
//! - interfaces: structural conformance checked by the checker;
//!   interface values are boxes (data pointer + lazily built vtable
//!   of field offsets and method pointers);
//! - closures: captured variables live in heap cells shared by
//!   reference, so mutation is visible on both sides (JS-like);
//!   function values and bound methods are closure objects with
//!   generated wrapper functions;
//! - generics by monomorphization (functions and classes), driven by
//!   the checker's recorded instantiations;
//! - `Map` / `Set` values on the runtime hash engine, with the full
//!   method surface and for-of/for-in iteration; Map literals via an
//!   object literal with a `Map` annotation;
//! - unions as tagged boxes (tag = index into the canonical member
//!   list); discriminated-union member access and method dispatch
//!   branch on the tag; literal unions compare by value;
//! - spread in array literals and call arguments (a spread may cover
//!   fixed parameters of a rest function), rest parameters, switch.
//!
//! Higher-order methods (post-Phase 6): `Array` `map` / `filter` /
//! `forEach` / `find` / `findIndex` / `some` / `every` / `reduce` /
//! `sort` (natural order, or a comparator callback), `Map` / `Set`
//! `forEach`, and `String.replaceAll` (runtime `eris_str_replace_all`).
//! The loops snapshot the source length (JS semantics) and invoke the
//! callback through `call_callback`, which follows the parameter
//! borrow convention: the callee retains its parameters, so a passed
//! temporary is consumed and released once the call returns, while a
//! borrowed value (an array element) is left untouched. Loop index
//! slots are entry-block allocas — an alloca in the loop body would
//! consume stack on every iteration of an enclosing loop.
//!
//! Branch-result discipline: values produced inside a branch are
//! merged through result slots with `store_branch_result` /
//! `load_result_slots_owned` (retain for the slots, release the
//! branch's temporaries inside the branch). Releasing a branch-local
//! temporary at the enclosing statement's frame end would reference
//! it from a block it does not dominate and fail LLVM verification;
//! the ternary, `??`, `?.`, switch and union paths all follow the
//! slot pattern.
//!
//! Deferred — each produces a clear "not supported" codegen error
//! rather than a panic: async/await (Phase 8), methods in object
//! literals (the checker still checks them), generic methods and
//! generic arrow functions, generic functions used as values, string
//! index assignment, member assignment / `++` on union-typed
//! targets, the `in` operator.
//!
//! Phase 5 foundation (SPEC §7.1 / §7.3):
//! - heap objects with a common header (refcount + type tag): owned
//!   `string`, `T[]` arrays and `Error` are single pointers to runtime
//!   objects; `str` views stay borrowed `(ptr, len)` pairs;
//! - reference counting: producing a heap value yields an owned (+1)
//!   reference, stores/returns/element-stores transfer it, loads retain,
//!   scope exit and temporary cleanup release. Function parameters are
//!   borrowed — a callee retains what it keeps. Release is
//!   deterministic (count reaching zero frees immediately, recursively);
//! - call arguments (the caller side of the borrow convention):
//!   `gen_call_args` evaluates each argument into an owned temporary,
//!   consumes it from the temporary table and hands it back in
//!   `CallArgs::releases`; every call site releases those values
//!   immediately after the call returns (`release_call_args`), because
//!   the callee only borrowed them (`bind_value_var` retains a
//!   reference per parameter and releases it at scope exit, so the
//!   pair is self-balanced). The fresh array built for a rest
//!   parameter (or a spread tail) is a caller-owned argument like any
//!   other and is released the same way. On the throw path the
//!   releases are skipped by the longjmp, exactly like the frame's
//!   other locals and temporaries (the v1 limitation noted below).
//!   Sinks that *store* a value (runtime Map/Set insertion, which
//!   retains keys/values for the container) likewise never consume
//!   the caller's temporary — it is released at frame end; only true
//!   transfers (variable/field/element stores, returns, throws)
//!   consume.
//! - arrays: literals, indexing (out-of-bounds throws), index
//!   assignment and `++`/`--`/compound assignment, `.length`, `push`,
//!   `pop`, `at`, `slice`, `indexOf`, `includes`, `join`, `for-of` and
//!   `for-in` (over arrays; `for-of` over strings yields `char32`);
//! - string methods: `charAt`, `at`, `includes`, `startsWith`,
//!   `endsWith`, `indexOf`, `slice` (a view), `split`, `replace`,
//!   `toLowerCase`, `toUpperCase`, `trim`, `toString`, `.length`
//!   (counts code points, as do string indices);
//! - nullable values (`T?`): heap types use a null pointer, other types
//!   a `(present, value)` pair; `??`, `?.` and `??=` are generated, and
//!   conversions wrap/unwrap transparently (the checker has already
//!   proven every unwrap safe);
//! - exceptions: `throw` / `try` / `catch` / `finally` via
//!   setjmp/longjmp with the runtime's handler stack (see the runtime
//!   crate docs for the design and its v1 limitation: locals in frames
//! - diagnostics (SPEC §7.5): calls to user functions push a raw
//!   record onto the module's thread-local frame stack (inline
//!   stores, no runtime call) so runtime exceptions carry a stack
//!   trace; the runtime reads the stack through the emitted
//!   `eris_frame_*` accessors. Panics and runtime throws pass the
//!   source location to the runtime (`*_at` entry points).
//!   an exception unwinds past without landing are not released).
//!
//! (The Phase 6 additions above supersede this list's original
//! deferrals: objects, tuples, Map/Set, classes, closures and
//! spread are all implemented now.)
//!
//! Note on `Array.slice`: SPEC §3.3 describes a view, but the checker
//! types the result as a plain `Array<T>` (there is no array-view type),
//! so codegen materialises an independent array with retained elements.

use eris_checker::Type;
use eris_lexer::Span;
use eris_mir::{
    BodyId, LocalId, LocalKind, MirBody, MirCallArg, MirClass, MirFnDecl, MirGlobal, MirMember,
    MirOp, MirPlaceRoot, MirPlaceStep, MirProgram, MirProp, MirStmtKind, MirTermKind,
};
use eris_parser::{
    AssignmentOperator, BinaryOperator, InterfaceDecl, Literal, LogicalOperator, MemberProperty,
    TypeAlias, TypeExpr, TypeExprKind, UnaryOperator, UpdateOperator,
};
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::basic_block::BasicBlock;
use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::intrinsics::Intrinsic;
use inkwell::module::{Linkage, Module};
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
};
use inkwell::types::{BasicTypeEnum, FunctionType, IntType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValueEnum, FloatValue, FunctionValue, GlobalValue, IntValue,
    PointerValue,
};
use inkwell::{AddressSpace, FloatPredicate, IntPredicate, OptimizationLevel, ThreadLocalMode};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct CodegenError {
    pub message: String,
    pub span: Span,
    /// Stable diagnostic code (SPEC §7.5), e.g. "E4001".
    pub code: &'static str,
    /// Named arguments for the catalog template of `code`.
    pub args: Vec<(String, String)>,
    pub help: Option<String>,
    pub note: Option<String>,
}

impl CodegenError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        CodegenError {
            message: message.into(),
            span,
            code: "E4000",
            args: Vec::new(),
            help: None,
            note: None,
        }
    }

    pub fn coded(code: &'static str, args: Vec<(String, String)>, span: Span) -> Self {
        let message = eris_lexer::diag::message_for(code, &args, "en")
            .unwrap_or_else(|| code.to_string());
        CodegenError { message, span, code, args, help: None, note: None }
    }
}

type GResult<T> = Result<T, CodegenError>;

fn err<T>(span: Span, message: impl Into<String>) -> GResult<T> {
    Err(CodegenError::new(message, span))
}

fn unsupported<T>(span: Span, what: &str) -> GResult<T> {
    Err(CodegenError::coded(
        "E4001",
        vec![("what".to_string(), what.to_string())],
        span,
    ))
}

fn be<T>(result: Result<T, inkwell::builder::BuilderError>, span: Span) -> GResult<T> {
    result.map_err(|e| CodegenError::coded(
        "E4002",
        vec![("detail".to_string(), e.to_string())],
        span,
    ))
}

// Heap object field offsets (must match the runtime crate). The
// string capacity field at offset 56 is runtime-private (only
// `eris_str_append` reads it); the byte payload starts at 64.
const STR_LEN_OFF: u64 = 48;
const STR_BYTES_OFF: u64 = 64;
const ARR_LEN_OFF: u64 = 48;
const ARR_CAP_OFF: u64 = 56;
const ARR_ESIZE_OFF: u64 = 64;
const ARR_EKIND_OFF: u64 = 72;
const ARR_DATA_OFF: u64 = 80;
/// Heap header flags word (must match the runtime crate): bit 1
/// (`FLAG_SHARED` = 2) marks an object published to other tasks.
const HDR_FLAGS_OFF: u64 = 40;
const FLAG_SHARED_BIT: u64 = 2;
const ERR_MSG_OFF: u64 = 48;
const ERR_STACK_OFF: u64 = 56;
// Phase 6 heap layouts (must match the runtime crate).
const STRUCT_DESC_OFF: u64 = 48;
const STRUCT_FIELDS_OFF: u64 = 56;
/// Class instances keep their method-table pointer at this offset;
/// their fields therefore start at offset 64.
const CLASS_VTABLE_OFF: u64 = 56;
const CLASS_FIELDS_OFF: u64 = 64;
const IFACE_DATA_OFF: u64 = 48;
const IFACE_VTABLE_OFF: u64 = 56;
const UNION_TAG_OFF: u64 = 48;
const UNION_CHILD_OFF: u64 = 56;
const UNION_INLINE_OFF: u64 = 64;
const CELL_CHILD_OFF: u64 = 48;
const CELL_INLINE_OFF: u64 = 56;
const MAP_LEN_OFF: u64 = 56;
// Phase 8 task frame layout (must match the runtime crate).
const FRAME_PROMISE_OFF: u64 = 8;
const FRAME_STATE_OFF: u64 = 16;
const FRAME_ENV_OFF: u64 = 24;
const FRAME_LOCALS_OFF: u64 = 40;

// Element kinds (must match the runtime crate). The full table
// lives in `eris_mir::types`; only the kinds named directly by this
// crate's code are kept here.
const EK_STRING: u64 = 15;
const EK_HEAP: u64 = 19;
const EK_NULLABLE: u64 = 256;

// JSON DOM node kinds (must match the runtime crate).
const JSON_KIND_NULL: u64 = 0;
const JSON_KIND_BOOL: u64 = 1;
const JSON_KIND_INT: u64 = 2;
const JSON_KIND_FLOAT: u64 = 3;
const JSON_KIND_STRING: u64 = 4;
const JSON_KIND_ARRAY: u64 = 5;
const JSON_KIND_OBJECT: u64 = 6;

/// The runtime symbol bound to a native declaration, keyed by the
/// declaration's merged name: bundled std modules carry the
/// `std$<module>$` prefix the CLI linker assigns them (see
/// std/README.md). Returns (symbol, display name for stack traces).
/// A std declaration with no entry here is a codegen error — the
/// binding surface is deliberately explicit, never guessed.
fn native_symbol(merged: &str) -> Option<(&'static str, String)> {
    let rest = merged.strip_prefix("std$")?;
    let (module, fname) = rest.split_once('$')?;
    let symbol = match (module, fname) {
        // std:fs
        ("fs", "readFileSync") => "eris_std_fs_read",
        ("fs", "writeFileSync") => "eris_std_fs_write",
        ("fs", "readFileBytes") => "eris_std_fs_read_bytes",
        ("fs", "writeFileBytes") => "eris_std_fs_write_bytes",
        ("fs", "appendFileSync") => "eris_std_fs_append",
        ("fs", "existsSync") => "eris_std_fs_exists",
        ("fs", "mkdirSync") => "eris_std_fs_mkdir",
        ("fs", "readdirSync") => "eris_std_fs_readdir",
        ("fs", "_statRaw") => "eris_std_fs_stat",
        ("fs", "removeSync") => "eris_std_fs_remove",
        ("fs", "removeDirSync") => "eris_std_fs_rmdir",
        ("fs", "copyFileSync") => "eris_std_fs_copy",
        ("fs", "renameSync") => "eris_std_fs_rename",
        // std:path (Phase 11, gap B-3)
        ("path", "canonicalize") => "eris_std_path_canonicalize",
        // std:io
        ("io", "_readLine") => "eris_std_io_read_line",
        ("io", "_readAll") => "eris_std_io_read_all",
        ("io", "_write") => "eris_std_io_write",
        // std:os
        ("os", "platform") => "eris_std_os_platform",
        ("os", "arch") => "eris_std_os_arch",
        ("os", "homeDir") => "eris_std_os_home",
        ("os", "tmpDir") => "eris_std_os_tmp",
        ("os", "cpuCount") => "eris_std_os_cpus",
        // std:process
        ("process", "_args") => "eris_std_process_args",
        ("process", "env") => "eris_std_process_env",
        ("process", "cwd") => "eris_std_process_cwd",
        ("process", "exit") => "eris_std_process_exit",
        ("process", "pid") => "eris_std_process_pid",
        ("process", "_spawnSync") => "eris_std_process_spawn_sync",
        // std:time
        ("time", "now") => "eris_std_time_now",
        ("time", "sleep") => "eris_std_time_sleep",
        ("time", "_partsRaw") => "eris_std_time_parts",
        // std:c (Phase 9)
        ("c", "_toCstrRaw") => "eris_std_c_to_cstr",
        ("c", "_freeCstr") => "eris_free_cstr",
        ("c", "_cstrToString") => "eris_cstr_to_string",
        // std:json
        ("json", "_isValid") => "eris_json_is_valid",
        // std:regex
        ("regex", "_test") => "eris_std_regex_test",
        ("regex", "_match") => "eris_std_regex_match",
        ("regex", "_captures") => "eris_std_regex_captures",
        ("regex", "_replace") => "eris_std_regex_replace",
        ("regex", "_split") => "eris_std_regex_split",
        // std:encoding (Phase 11, gap A-1)
        ("encoding", "_encodeUtf8") => "eris_std_encoding_encode",
        ("encoding", "_decodeUtf8") => "eris_std_encoding_decode",
        _ => return None,
    };
    Some((symbol, fname.to_string()))
}

/// Phase 10: compilation options (build modes).
///
/// - `checked`: Rust-style checked arithmetic (SPEC §5): when true,
///   integer overflow and oversized shifts panic at runtime; when
///   false they wrap (two's complement / masked shift amount).
///   Division by zero panics in BOTH modes, as in Rust.
/// - `opt_level`: 0..=3 — drives both the LLVM pass pipeline
///   (`default<O0>` .. `default<O3>`) and the target machine's
///   optimization level.
/// - `target_triple`: cross-compile target; `None` = the host
///   triple. Object emission only (linking is the caller's concern
///   for foreign triples).
#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub checked: bool,
    pub opt_level: u8,
    pub target_triple: Option<String>,
}

impl Default for CompileOptions {
    /// Debug mode: checked arithmetic, no optimization.
    fn default() -> Self {
        CompileOptions { checked: true, opt_level: 0, target_triple: None }
    }
}

impl CompileOptions {
    /// Release mode: wrapping arithmetic, full optimization.
    pub fn release() -> Self {
        CompileOptions { checked: false, opt_level: 3, target_triple: None }
    }
}

/// The host's default LLVM target triple (e.g.
/// `x86_64-unknown-linux-gnu`).
pub fn host_triple() -> String {
    TargetMachine::get_default_triple()
        .as_str()
        .to_string_lossy()
        .into_owned()
}

/// Compile a MIR program to a native object file. The MIR is the
/// only input: this crate no longer walks the checked AST (Phase
/// 7.5). Ownership points (retain/release) arrive as explicit MIR
/// statements; the value-level emission helpers below work on
/// `TVal`s exactly as before.
pub fn compile_to_object(
    mir: &MirProgram,
    module_name: &str,
    out: &Path,
) -> Result<(), Vec<CodegenError>> {
    compile_impl(mir, module_name, out, Vec::new(), &CompileOptions::default())
}

pub fn compile_to_object_with_options(
    mir: &MirProgram,
    module_name: &str,
    out: &Path,
    options: &CompileOptions,
) -> Result<(), Vec<CodegenError>> {
    compile_impl(mir, module_name, out, Vec::new(), options)
}

/// Phase 9 (export direction): compile a program for a shared
/// library: like `compile_to_object`, plus C-ABI wrapper functions
/// for the exported names — (C symbol, Eris function name) pairs.
pub fn compile_shared_object(
    mir: &MirProgram,
    module_name: &str,
    out: &Path,
    exports: Vec<(String, String)>,
) -> Result<(), Vec<CodegenError>> {
    compile_impl(mir, module_name, out, exports, &CompileOptions::default())
}

pub fn compile_shared_object_with_options(
    mir: &MirProgram,
    module_name: &str,
    out: &Path,
    exports: Vec<(String, String)>,
    options: &CompileOptions,
) -> Result<(), Vec<CodegenError>> {
    compile_impl(mir, module_name, out, exports, options)
}

fn compile_impl(
    mir: &MirProgram,
    module_name: &str,
    out: &Path,
    shared_exports: Vec<(String, String)>,
    options: &CompileOptions,
) -> Result<(), Vec<CodegenError>> {
    let context = Context::create();
    let module = context.create_module(module_name);
    let builder = context.create_builder();
    // Phase 10: resolve the target up front so the module carries
    // the right triple + data layout (also for cross-compilation),
    // and so the pass pipeline below can use the machine.
    let err4000 = |message: String| vec![CodegenError {
        code: "E4000", args: Vec::new(), help: None, note: None, message, span: mir.span,
    }];
    let triple = match &options.target_triple {
        Some(t) => inkwell::targets::TargetTriple::create(t),
        None => TargetMachine::get_default_triple(),
    };
    if options.target_triple.is_some() {
        Target::initialize_all(&InitializationConfig::default());
    } else {
        Target::initialize_native(&InitializationConfig::default())
            .map_err(|e| err4000(format!("LLVM target init failed: {e}")))?;
    }
    let target = Target::from_triple(&triple)
        .map_err(|e| err4000(format!("LLVM target lookup failed: {e}")))?;
    // NOTE: the target machine level stays at Default except for
    // O3. OptimizationLevel::None (FastISel) mis-lowers some IR
    // shapes this codegen emits (observed: async trampoline calls
    // passing a misaligned payload pointer) — the mode difference
    // is carried by the IR pass pipeline below, which is where the
    // optimization actually happens.
    let opt_level = match options.opt_level {
        0..=2 => OptimizationLevel::Default,
        _ => OptimizationLevel::Aggressive,
    };
    let triple_str = triple.as_str().to_string_lossy().into_owned();
    let reloc = if triple_str.contains("windows") || triple_str.contains("darwin") {
        RelocMode::Default
    } else {
        RelocMode::PIC
    };
    let machine = target
        .create_target_machine(&triple, "generic", "", opt_level, reloc, CodeModel::Default)
        .ok_or_else(|| err4000("LLVM target machine creation failed".into()))?;
    module.set_triple(&triple);
    // NOTE: the module's data layout is deliberately NOT set from
    // the machine: codegen computes its heap layouts manually and
    // historically emitted against LLVM's default module layout;
    // switching the layout changes GEP/alloca offsets the manual
    // layout arithmetic does not expect (Phase 10 regression:
    // async channel payload reads went misaligned).
    let mut gen = Gen {
        context: &context,
        module: &module,
        builder: &builder,
        mir,
        globals: HashMap::new(),
        temps: Vec::new(),
        current_fn: None,
        current_fn_name: "main".to_string(),
        source_name: module_name.to_string(),
        ret_ty: Type::Void,
        ret_out: None,
        str_counter: 0,
        fn_counter: 0,
        runtime_fns: HashMap::new(),
        checked: options.checked,
        class_decls: HashMap::new(),
        interface_decls: HashMap::new(),
        aliases: HashMap::new(),
        class_ids: HashMap::new(),
        class_id_sets: HashMap::new(),
        layouts: HashMap::new(),
        desc_globals: HashMap::new(),
        method_fns: HashMap::new(),
        ctor_fns: HashMap::new(),
        static_fns: HashMap::new(),
        static_fields: HashMap::new(),
        generic_fns: HashMap::new(),
        fn_wrappers: HashMap::new(),
        bound_wrappers: HashMap::new(),
        iface_vtables: HashMap::new(),
        type_subst: HashMap::new(),
        current_class: None,
        closure_queue: Vec::new(),
        iface_layouts: HashMap::new(),
        class_methods: HashMap::new(),
        ctor_inits: HashMap::new(),
        ctor_sigs: HashMap::new(),
        bodies_done: std::collections::HashSet::new(),
        declaring_phase: false,
        value_declared: std::collections::HashSet::new(),
        shared_exports,
        fn_infos: HashMap::new(),
        mir_bodies_done: std::collections::HashSet::new(),
        w_locals: Vec::new(),
        w_blocks: Vec::new(),
        w_exc: HashMap::new(),
        w_local_temps: HashMap::new(),
        w_splice_result: None,
        w_splice_cont: None,
        w_this: None,
        w_local_decl: HashMap::new(),
        w_fn_infos: HashMap::new(),
        w_body: 0,
        w_in_splice: false,
        w_main_preamble: false,
        w_poll: None,
        resume_trampoline: None,
        frame_support: None,
    };
    gen.generate().map_err(|e| vec![e])?;

    if let Err(message) = module.verify() {
        return Err(vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("LLVM module verification failed: {}", message.to_string()),
            span: mir.span,
        }]);
    }

    // Phase 10: run the LLVM pass pipeline for the requested
    // optimization level (the new pass manager's `default<O*>`
    // pipelines). O0 keeps code generation as fast as possible;
    // O1..O3 increasingly trade compile time for speed.
    if options.opt_level > 0 {
        let passes = match options.opt_level {
            1 => "default<O1>",
            2 => "default<O2>",
            _ => "default<O3>",
        };
        module
            .run_passes(
                passes,
                &machine,
                inkwell::passes::PassBuilderOptions::create(),
            )
            .map_err(|e| err4000(format!("LLVM pass pipeline failed: {}", e.to_string())))?;
    }
    machine.write_to_file(&module, FileType::Object, out).map_err(|e| {
        vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("writing object file failed: {e}"), span: mir.span }]
    })?;
    Ok(())
}

// ======================================================================
// Type helpers
// ======================================================================

fn is_stringy(ty: &Type) -> bool {
    matches!(ty, Type::String | Type::StringView | Type::StrLit(_))
}

/// Types whose values are pointers to heap objects.
fn is_heap_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::String
            | Type::Error
            | Type::StrLit(_)
            | Type::Object(_)
            | Type::Tuple(_)
            | Type::Map(..)
            | Type::Set(_)
            | Type::Named(..)
            | Type::Function(..)
            | Type::Union(_)
    ) || matches!(ty, Type::Array(_))
}

/// Types that own a heap reference (and so participate in retain /
/// release / temporary tracking). A nullable heap type owns its
/// (possibly null) pointer.
fn is_heap_owning(ty: &Type) -> bool {
    if is_heap_type(ty) {
        return true;
    }
    match ty {
        Type::Nullable(inner) => is_heap_type(inner),
        _ => false,
    }
}

fn is_signed_int(ty: &Type) -> bool {
    matches!(ty, Type::Int8 | Type::Int16 | Type::Int32 | Type::Int64 | Type::Int128)
}

fn is_unsigned_int(ty: &Type) -> bool {
    matches!(
        ty,
        Type::UInt8 | Type::UInt16 | Type::UInt32 | Type::UInt64 | Type::UInt128 | Type::Usize
    )
}

fn is_int(ty: &Type) -> bool {
    is_signed_int(ty) || is_unsigned_int(ty) || matches!(ty, Type::Char32)
}

fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Float32 | Type::Float64)
}

fn is_numeric(ty: &Type) -> bool {
    is_int(ty) || is_float(ty)
}

fn int_width(ty: &Type) -> u32 {
    match ty {
        Type::Int8 | Type::UInt8 => 8,
        Type::Int16 | Type::UInt16 => 16,
        Type::Int32 | Type::UInt32 | Type::Char32 => 32,
        Type::Int64 | Type::UInt64 | Type::Usize => 64,
        Type::Int128 | Type::UInt128 => 128,
        _ => 0,
    }
}

/// Numeric promotion, mirroring the checker's `promote_numeric`.
fn promote_numeric(left: &Type, right: &Type) -> Option<Type> {
    if !is_numeric(left) || !is_numeric(right) || matches!(left, Type::Char32) || matches!(right, Type::Char32) {
        if left == right && is_numeric(left) {
            return Some(left.clone());
        }
        return None;
    }
    if is_float(left) || is_float(right) {
        return Some(match (left, right) {
            (Type::Float64, _) | (_, Type::Float64) => Type::Float64,
            _ => Type::Float32,
        });
    }
    if left == right {
        return Some(left.clone());
    }
    if *left == Type::Usize || *right == Type::Usize {
        let other = if *left == Type::Usize { right } else { left };
        return Some(match other {
            Type::UInt8 | Type::UInt16 | Type::UInt32 | Type::UInt64 | Type::Usize => Type::Usize,
            Type::UInt128 => Type::UInt128,
            _ => Type::Int128,
        });
    }
    let width = |ty: &Type| int_width(ty);
    let signed_width = |w: u32| match w {
        8 => Type::Int8,
        16 => Type::Int16,
        32 => Type::Int32,
        64 => Type::Int64,
        _ => Type::Int128,
    };
    let unsigned_width = |w: u32| match w {
        8 => Type::UInt8,
        16 => Type::UInt16,
        32 => Type::UInt32,
        64 => Type::UInt64,
        _ => Type::UInt128,
    };
    match (is_signed_int(left), is_signed_int(right)) {
        (true, true) => Some(signed_width(width(left).max(width(right)))),
        (false, false) => Some(unsigned_width(width(left).max(width(right)))),
        _ => {
            let (signed_ty, unsigned_ty) =
                if is_signed_int(left) { (left, right) } else { (right, left) };
            if width(signed_ty) > width(unsigned_ty) {
                Some(signed_ty.clone())
            } else {
                Some(signed_width((width(unsigned_ty) * 2).min(128)))
            }
        }
    }
}

/// Join two branch types the way the checker does for conditionals:
/// equal types, numeric promotion, null widening, string/stringview.
fn join_types(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        return Some(left.clone());
    }
    if *left == Type::Never {
        return Some(right.clone());
    }
    if *right == Type::Never {
        return Some(left.clone());
    }
    if *left == Type::Null {
        return Some(Type::nullable(right.clone()));
    }
    if *right == Type::Null {
        return Some(Type::nullable(left.clone()));
    }
    if let (Type::Nullable(a), Type::Nullable(b)) = (left, right) {
        return join_types(a, b).map(Type::nullable);
    }
    if let Type::Nullable(a) = left {
        return join_types(a, right).map(Type::nullable);
    }
    if let Type::Nullable(b) = right {
        return join_types(left, b).map(Type::nullable);
    }
    if let Some(promoted) = promote_numeric(left, right) {
        return Some(promoted);
    }
    if is_stringy(left) && is_stringy(right) {
        return Some(Type::StringView);
    }
    None
}

/// Substitute type variables using `map` (recursively).
fn subst_type_map(ty: &Type, map: &HashMap<String, Type>) -> Type {
    match ty {
        Type::TypeVar(name) => map.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::Array(inner) => Type::Array(Box::new(subst_type_map(inner, map))),
        Type::Map(k, v) => Type::Map(
            Box::new(subst_type_map(k, map)),
            Box::new(subst_type_map(v, map)),
        ),
        Type::Set(inner) => Type::Set(Box::new(subst_type_map(inner, map))),
        Type::Tuple(items) => {
            Type::Tuple(items.iter().map(|t| subst_type_map(t, map)).collect())
        }
        Type::Function(params, ret) => Type::Function(
            params.iter().map(|t| subst_type_map(t, map)).collect(),
            Box::new(subst_type_map(ret, map)),
        ),
        Type::Nullable(inner) => Type::nullable(subst_type_map(inner, map)),
        Type::Object(fields) => Type::object(
            fields
                .iter()
                .map(|(n, t)| (n.clone(), subst_type_map(t, map)))
                .collect(),
        ),
        Type::Named(name, args) => Type::Named(
            name.clone(),
            args.iter().map(|t| subst_type_map(t, map)).collect(),
        ),
        Type::Union(members) => {
            Type::union(members.iter().map(|t| subst_type_map(t, map)).collect())
        }
        other => other.clone(),
    }
}

/// Resolve a type annotation the same way the checker does (canonical
/// two-name types). Unknown names stay nominal, as in the checker.
fn resolve_type_expr(ty: &TypeExpr) -> Type {
    resolve_type_expr_as(ty, &HashMap::new(), &HashMap::new())
}

/// Alias- and substitution-aware type resolution.
fn resolve_type_expr_as(
    ty: &TypeExpr,
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    match &ty.kind {
        TypeExprKind::Named { name, args } => resolve_named_as(name, args, aliases, subst),
        TypeExprKind::Array(inner) => {
            Type::Array(Box::new(resolve_type_expr_as(inner, aliases, subst)))
        }
        TypeExprKind::Nullable(inner) => {
            Type::nullable(resolve_type_expr_as(inner, aliases, subst))
        }
        TypeExprKind::Union(members) => Type::union(
            members
                .iter()
                .map(|m| resolve_type_expr_as(m, aliases, subst))
                .collect(),
        ),
        TypeExprKind::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|m| resolve_type_expr_as(m, aliases, subst))
                .collect(),
        ),
        TypeExprKind::Object(members) => Type::object(
            members
                .iter()
                .map(|m| {
                    let mut t = resolve_type_expr_as(&m.ty, aliases, subst);
                    if m.optional {
                        t = Type::nullable(t);
                    }
                    (m.name.clone(), t)
                })
                .collect(),
        ),
        TypeExprKind::Function { params, return_type } => Type::Function(
            params
                .iter()
                .map(|p| resolve_type_expr_as(&p.ty, aliases, subst))
                .collect(),
            Box::new(resolve_type_expr_as(return_type, aliases, subst)),
        ),
        TypeExprKind::Literal(lit) => match lit {
            Literal::String(s) => Type::StrLit(s.clone()),
            Literal::Bool(b) => Type::BoolLit(*b),
            _ => Type::Never,
        },
    }
}

fn resolve_named_as(
    name: &str,
    args: &[TypeExpr],
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    // A generic type parameter in scope substitutes directly.
    if args.is_empty() {
        if let Some(replacement) = subst.get(name) {
            return replacement.clone();
        }
    }
    // A type alias expands (with its own parameter substitution).
    if let Some(alias) = aliases.get(name) {
        let resolved_args: Vec<Type> =
            args.iter().map(|a| resolve_type_expr_as(a, aliases, subst)).collect();
        let mut inner: HashMap<String, Type> = subst.clone();
        for (param, arg) in alias.type_params.iter().zip(resolved_args.iter()) {
            inner.insert(param.name.clone(), arg.clone());
        }
        return resolve_type_expr_as(&alias.target, aliases, &inner);
    }
    resolve_named(name, args, aliases, subst)
}

fn resolve_named(
    name: &str,
    args: &[TypeExpr],
    aliases: &HashMap<String, &TypeAlias>,
    subst: &HashMap<String, Type>,
) -> Type {
    let scalar = match name {
        "int" | "int64" => Some(Type::Int64),
        "number" | "float" | "float64" => Some(Type::Float64),
        "float32" => Some(Type::Float32),
        "byte" | "uint8" => Some(Type::UInt8),
        "boolean" | "bool" => Some(Type::Bool),
        "char" | "char32" => Some(Type::Char32),
        "str" | "stringview" => Some(Type::StringView),
        "string" => Some(Type::String),
        "int8" => Some(Type::Int8),
        "int16" => Some(Type::Int16),
        "int32" => Some(Type::Int32),
        "int128" => Some(Type::Int128),
        "uint16" => Some(Type::UInt16),
        "uint32" => Some(Type::UInt32),
        "uint64" => Some(Type::UInt64),
        "uint128" => Some(Type::UInt128),
        "usize" => Some(Type::Usize),
        "void" => Some(Type::Void),
        "null" => Some(Type::Null),
        "Error" => Some(Type::Error),
        _ => None,
    };
    if let Some(ty) = scalar {
        return ty;
    }
    let resolved: Vec<Type> =
        args.iter().map(|a| resolve_type_expr_as(a, aliases, subst)).collect();
    match name {
        // Phase 9 raw types.
        "ptr" => Type::Pointer(Box::new(
            resolved.into_iter().next().unwrap_or(Type::Void),
        )),
        "cstr" => Type::CString,
        "Array" => Type::Array(Box::new(resolved.into_iter().next().unwrap_or(Type::Never))),
        "Map" => {
            let mut it = resolved.into_iter();
            Type::Map(
                Box::new(it.next().unwrap_or(Type::Never)),
                Box::new(it.next().unwrap_or(Type::Never)),
            )
        }
        "Set" => Type::Set(Box::new(resolved.into_iter().next().unwrap_or(Type::Never))),
        _ => Type::Named(name.to_string(), resolved),
    }
}

/// (slot size in bytes, runtime element kind) for an array element type.
/// Delegates to the shared implementation in `eris_mir::types` — a
/// local copy here previously drifted from it (it lacked the Phase 9
/// arms, so value-type elements fell back to an 8-byte EK_HEAP slot
/// and struct arrays overlapped their elements).
fn elem_layout(ty: &Type) -> Option<(u64, u64)> {
    eris_mir::types::elem_layout(ty)
}

// ======================================================================
// Values and variables
// ======================================================================

/// A generated value.
/// - `Scalar`: a plain LLVM value (numbers, bool, char).
/// - `Str`: a borrowed string view — a (data pointer, byte length) pair
///   into bytes owned by someone else (a literal, a heap string, ...).
/// - `Heap`: a pointer to a heap object (owned `string`, array, `Error`),
///   or, for a `Nullable` heap type, a possibly-null such pointer.
/// - `Nullable`: a `(present, value)` pair for non-heap inner types.
/// - `None`: the value of a `void` expression.
#[derive(Debug, Clone)]
enum Val<'ctx> {
    Scalar(BasicValueEnum<'ctx>),
    Str { ptr: PointerValue<'ctx>, len: IntValue<'ctx> },
    Heap(PointerValue<'ctx>),
    Nullable { present: IntValue<'ctx>, inner: Box<Val<'ctx>> },
    None,
}

#[derive(Debug, Clone)]
struct TVal<'ctx> {
    ty: Type,
    val: Val<'ctx>,
    /// Index into the generator's temporary table when this value is an
    /// owned heap temporary of the current statement (see the ownership
    /// convention in the runtime docs). Sinks mark it consumed.
    temp: Option<usize>,
}

impl<'ctx> TVal<'ctx> {
    fn plain(ty: Type, val: Val<'ctx>) -> Self {
        TVal { ty, val, temp: None }
    }
}

#[derive(Debug, Clone)]
struct VarInfo<'ctx> {
    ty: Type,
    /// One slot per flattened leaf of the value (see `leaf_types`).
    /// Empty when the variable is boxed in a closure cell.
    slots: Vec<PointerValue<'ctx>>,
    /// When the variable is captured by a closure, its value lives in
    /// this heap cell (shared by reference, JS-style): loads and stores
    /// go through the cell so the variable and every closure capturing
    /// it observe the same value.
    cell: Option<PointerValue<'ctx>>,
}

impl<'ctx> VarInfo<'ctx> {
    fn slotted(ty: Type, slots: Vec<PointerValue<'ctx>>) -> Self {
        VarInfo { ty, slots, cell: None }
    }
    fn boxed(ty: Type, cell: PointerValue<'ctx>) -> Self {
        VarInfo { ty, slots: Vec::new(), cell: Some(cell) }
    }
}

#[derive(Debug, Clone, Default)]
struct Scope<'ctx> {
    vars: HashMap<String, VarInfo<'ctx>>,
    order: Vec<String>,
}

impl<'ctx> Scope<'ctx> {
    fn insert(&mut self, name: String, var: VarInfo<'ctx>) {
        if !self.vars.contains_key(&name) {
            self.order.push(name.clone());
        }
        self.vars.insert(name, var);
    }
}

#[derive(Debug, Clone)]
struct FnInfo<'ctx> {
    llvm: FunctionValue<'ctx>,
    /// Source-level name, used in stack traces (SPEC §7.5).
    name: String,
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<BodyId>>,
    ret: Type,
    /// Index of the rest parameter, if any (its type is `Array<T>` and
    /// call sites collect the trailing arguments into a fresh array).
    rest: Option<usize>,
}

struct TempEntry<'ctx> {
    obj: PointerValue<'ctx>,
    consumed: bool,
}

/// The result of generating a call's arguments: the flattened leaves
/// to pass to the callee, plus the argument values the caller still
/// owns and must release once the call returns (parameters are
/// borrowed — see the ownership convention in the crate docs).
/// Release them with `release_call_args` after the call instruction.
struct CallArgs<'ctx> {
    leaves: Vec<BasicMetadataValueEnum<'ctx>>,
    releases: Vec<TVal<'ctx>>,
}

struct Gen<'ctx, 'ast> {
    context: &'ctx Context,
    module: &'ast Module<'ctx>,
    builder: &'ast Builder<'ctx>,
    /// The MIR program being compiled (Phase 7.5: the only input).
    mir: &'ast MirProgram,
    globals: HashMap<String, VarInfo<'ctx>>,
    temps: Vec<TempEntry<'ctx>>,
    current_fn: Option<FunctionValue<'ctx>>,
    /// Source name of the function being generated (stack traces).
    current_fn_name: String,
    /// Source file name used in panic / trace locations.
    source_name: String,
    ret_ty: Type,
    /// Out-parameter pointers for multi-leaf return values.
    ret_out: Option<Vec<PointerValue<'ctx>>>,
    str_counter: u32,
    fn_counter: u32,
    runtime_fns: HashMap<String, FunctionValue<'ctx>>,
    /// Debug-build arithmetic checks (SPEC: Rust-style checked arithmetic
    /// in debug builds). Phase 4+ always builds in debug mode.
    checked: bool,
    // ---- declaration tables (built from MIR) ----
    class_decls: HashMap<String, &'ast MirClass>,
    interface_decls: HashMap<String, &'ast InterfaceDecl>,
    aliases: HashMap<String, &'ast TypeAlias>,
    /// Class name -> class id (1-based; 0 means "not a class").
    class_ids: HashMap<String, u64>,
    /// Class name -> ids of itself and all transitive subclasses.
    class_id_sets: HashMap<String, Vec<u64>>,
    /// Struct layouts by key (object shapes, tuples, classes,
    /// interfaces' data shapes, closures).
    layouts: HashMap<LayoutKey, StructLayout<'ctx>>,
    desc_globals: HashMap<LayoutKey, PointerValue<'ctx>>,
    /// Compiled instance methods: (class, type-args key, method name).
    method_fns: HashMap<(String, String, String), MethodInfo<'ctx>>,
    /// Compiled constructors (`new` functions): (class, type-args key).
    ctor_fns: HashMap<(String, String), FunctionValue<'ctx>>,
    /// Static method functions: (class, type-args key, method name).
    static_fns: HashMap<(String, String, String), FnInfo<'ctx>>,
    /// Static field globals: (class, field name) -> the global's slots.
    static_fields: HashMap<(String, String), VarInfo<'ctx>>,
    /// Generic function instantiations: (definition span, type-args key).
    generic_fns: HashMap<(usize, String), FnInfo<'ctx>>,
    /// Trampolines wrapping plain functions as closure values.
    fn_wrappers: HashMap<String, FunctionValue<'ctx>>,
    /// Bound-method wrappers: (class, type-args key, method).
    bound_wrappers: HashMap<(String, String, String), FunctionValue<'ctx>>,
    /// Lazily-built interface vtables, keyed by (source, target)
    /// description; a `#builder` suffixed key holds the builder fn.
    iface_vtables: HashMap<(String, String), PointerValue<'ctx>>,
    /// The active generic substitution while a generic function, class
    /// or method instantiation is being generated.
    type_subst: HashMap<String, Type>,
    /// The class whose method/constructor body is being generated
    /// (for `super`), with its type arguments.
    current_class: Option<(String, Vec<Type>)>,
    /// Closure bodies waiting to be generated. Generated after the
    /// enclosing body so their generation cannot disturb it.
    closure_queue: Vec<ClosureJob<'ctx>>,
    iface_layouts: HashMap<(String, String), IfaceLayout>,
    /// Per class instantiation: method name -> dispatch entry.
    class_methods: HashMap<(String, String), HashMap<String, MethodEntry>>,
    ctor_inits: HashMap<(String, String), FunctionValue<'ctx>>,
    ctor_sigs: HashMap<(String, String), CtorSig>,
    /// Method/constructor bodies already generated.
    bodies_done: std::collections::HashSet<(String, String, String)>,
    /// True during generate()'s up-front declaration phase: method
    /// bodies are only declared then, never generated.
    declaring_phase: bool,
    /// Phase 9: value types whose methods/statics are declared.
    value_declared: std::collections::HashSet<String>,
    /// Phase 9: exported names for a shared-library build
    /// (C symbol name -> Eris function name); empty for programs.
    shared_exports: Vec<(String, String)>,
    /// FnInfo of every declared (non-generic) function declaration,
    /// by MIR declaration index.
    fn_infos: HashMap<usize, FnInfo<'ctx>>,
    /// MIR bodies already generated.
    mir_bodies_done: std::collections::HashSet<BodyId>,
    // ---- MIR body walker state (valid while a body is generated) ----
    w_locals: Vec<Option<LocalInfo<'ctx>>>,
    w_blocks: Vec<BasicBlock<'ctx>>,
    /// Landing block id -> exception slot for `catch` values.
    w_exc: HashMap<usize, PointerValue<'ctx>>,
    /// Temp-table entries owned by MIR locals (the local's produced
    /// value), by local id.
    w_local_temps: HashMap<LocalId, usize>,
    /// The value captured by a `return` inside a spliced small body.
    w_splice_result: Option<TVal<'ctx>>,
    w_splice_cont: Option<BasicBlock<'ctx>>,
    /// The current body's `this` local, if it has one.
    w_this: Option<LocalId>,
    /// The MIR body currently being walked.
    w_body: BodyId,
    /// True while a spliced small body is being walked.
    w_in_splice: bool,
    /// Emit the `eris_process_init_args` preamble (main only).
    w_main_preamble: bool,
    /// Function-declaration index of the value a local holds, for
    /// locals produced by a function/closure value operation (used to
    /// find callback parameter defaults).
    w_local_decl: HashMap<LocalId, usize>,
    /// FnInfos (re)declared under the current body's substitution
    /// (functions nested inside generic bodies), shadowing `fn_infos`.
    w_fn_infos: HashMap<usize, FnInfo<'ctx>>,
    /// Phase 8: state for the async poll function currently being
    /// generated (`None` in ordinary bodies).
    w_poll: Option<PollState<'ctx>>,
    /// The program-wide promise-resume trampoline, once emitted.
    resume_trampoline: Option<FunctionValue<'ctx>>,
    /// The call-frame stack support (SPEC §7.5), once emitted:
    /// thread-local record buffer + the runtime accessors.
    frame_support: Option<FrameSupport<'ctx>>,
}

/// SPEC §7.5 frame stack, emitted into the generated module: a
/// thread-local buffer of raw records `{ ptr, i64, ptr, i64, i32 }`
/// (callee name, call-site file, line — pointers to static string
/// data, 40 bytes per record) with `sp`/`cap` counters, plus a grow
/// helper. `frame_push`/`frame_pop` lower to a few inline loads and
/// stores against these globals — no runtime call, no allocation —
/// and the runtime reads the stack back through the emitted
/// `eris_frame_count` / `eris_frame_at` / `eris_frame_truncate`
/// functions when an exception is thrown.
#[derive(Clone, Copy)]
struct FrameSupport<'ctx> {
    buf: GlobalValue<'ctx>,
    sp: GlobalValue<'ctx>,
    cap: GlobalValue<'ctx>,
    grow: FunctionValue<'ctx>,
    rec_ty: inkwell::types::StructType<'ctx>,
}

/// Byte size of one frame record (see `FrameSupport`).
const FRAME_REC_SIZE: u64 = 40;

/// Phase 8: the poll function's runtime state.
#[derive(Clone)]
struct PollState<'ctx> {
    /// The task frame pointer (the poll function's only parameter).
    frame: PointerValue<'ctx>,
    /// i32 alloca: how many segment handlers this invocation has
    /// pushed (0 or 1) on top of the root handler.
    seg_count: PointerValue<'ctx>,
    /// setjmp buffer + exception slot for segment handlers.
    seg_buf: PointerValue<'ctx>,
    seg_slot: PointerValue<'ctx>,
    /// setjmp buffer + exception slot for the root handler.
    root_buf: PointerValue<'ctx>,
    root_slot: PointerValue<'ctx>,
    /// The rejection epilogue block (root handler landing).
    reject_bb: BasicBlock<'ctx>,
}

/// One MIR local's storage in the body being generated.
#[derive(Clone)]
enum LocalInfo<'ctx> {
    /// A slot variable (leaf slots, like a plain `VarInfo`).
    Slot(VarInfo<'ctx>),
    /// A capture-cell variable: the cell pointer lives in a slot,
    /// allocated by the local's `DeclareLocal` statement (or bound
    /// from the environment for captures).
    Cell { ty: Type, ptr_slot: PointerValue<'ctx> },
}

/// The effective constructor signature of a class instantiation (its
/// own constructor, or the inherited one when it declares none).
#[derive(Clone)]
struct CtorSig {
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<BodyId>>,
    rest: Option<usize>,
    /// The MIR declaration index of the class's own constructor
    /// function, if it declares one.
    decl: Option<usize>,
}
/// Dispatch information for one method of a class instantiation.
#[derive(Clone)]
struct MethodEntry {
    /// Slot in the class's method table.
    slot: usize,
    /// The class that declares the implementation.
    declaring: String,
    /// The declaring class's type arguments (in terms of the receiver
    /// instantiation, fully substituted).
    declaring_args: Vec<Type>,
    /// The MIR declaration index of the implementation.
    decl: usize,
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<BodyId>>,
    rest: Option<usize>,
    ret: Type,
}
/// A struct layout: field offsets in the runtime's slot layout.
/// Fields start at STRUCT_FIELDS_OFF for plain structs and at
/// CLASS_FIELDS_OFF for class instances (offset 56 then holds the
/// method-table pointer).
#[derive(Debug, Clone)]
struct StructLayout<'ctx> {
    fields: Vec<LayoutField>,
    /// Byte offsets of fields holding a heap pointer (descriptor
    /// children), in field order.
    children: Vec<u64>,
    total_size: u64,
    class_id: u64,
    is_class: bool,
    /// For classes: (declaring class, function) per method slot.
    method_slots: Vec<(String, usize)>,
    /// Method-table global (classes only), filled at declaration time.
    method_table: Option<PointerValue<'ctx>>,
}

#[derive(Debug, Clone)]
struct LayoutField {
    name: String,
    ty: Type,
    offset: u64,
    /// Whether the runtime's cycle collector / destructor must follow
    /// this field (it holds a heap pointer at `child_offset`).
    child_offset: Option<u64>,
}

/// The byte offset of the heap pointer inside a value slot of `ty`
/// stored at `offset`, if the value owns one.
fn slot_child_offset(ty: &Type, offset: u64) -> Option<u64> {
    if is_heap_type(ty) {
        Some(offset)
    } else if let Type::Nullable(inner) = ty {
        if is_heap_type(inner) {
            Some(offset + 8)
        } else {
            None
        }
    } else {
        None
    }
}

/// An interface's codegen layout: fields and methods in vtable order
/// (inherited members first, recursively).
#[derive(Clone)]
struct IfaceLayout {
    fields: Vec<(String, Type)>,
    methods: Vec<IfaceMethod>,
}

#[derive(Clone)]
struct IfaceMethod {
    name: String,
    param_tys: Vec<Type>,
    ret: Type,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum LayoutKey {
    /// An object shape type (keyed by its rendered form).
    Object(String),
    /// A tuple type (keyed by its rendered form).
    Tuple(String),
    /// A class instantiation (name, type-args key).
    Class(String, String),
    /// The data shape behind an interface value built from an object
    /// literal: the interface plus the literal's rendered field list.
    IfaceShape(String, String),
    Closure(usize),
}

/// HashMap key for a list of type arguments (checker `Type` has no
/// `Hash`, so maps key on the rendered form).
fn args_key(args: &[Type]) -> String {
    args.iter()
        .map(|t| format!("{t}"))
        .collect::<Vec<_>>()
        .join("\u{2}")
}

#[derive(Clone)]
struct MethodInfo<'ctx> {
    info: FnInfo<'ctx>,
    /// The class that declares this implementation (for `super`).
    declaring: String,
    /// The declaring class's type arguments in terms of the receiver
    /// class's arguments.
    declaring_args: Vec<Type>,
}

struct ClosureJob<'ctx> {
    /// The MIR body of the closure.
    body: BodyId,
    /// The MIR declaration registered for the closure.
    decl: usize,
    llvm: FunctionValue<'ctx>,
    param_tys: Vec<Type>,
    ret: Type,
    captures: Vec<(String, Type)>,
    subst: HashMap<String, Type>,
    /// The enclosing method's class context (for `super`), when the
    /// closure captures `this`.
    class_ctx: Option<(String, Vec<Type>)>,
}
/// The blocks and slots of an index loop over an array, used by the
/// higher-order array methods (`map`, `filter`, ...). The length is
/// snapshotted before the loop starts (JS semantics: elements added
/// by a callback are not visited).
struct IndexLoop<'ctx> {
    idx_slot: PointerValue<'ctx>,
    cond_bb: BasicBlock<'ctx>,
    incr_bb: BasicBlock<'ctx>,
    end_bb: BasicBlock<'ctx>,
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {

    /// Apply the active generic substitution to a checker type.
    fn subst_type(&self, ty: &Type) -> Type {
        if self.type_subst.is_empty() {
            return ty.clone();
        }
        subst_type_map(ty, &self.type_subst)
    }

    /// Resolve a type annotation to a checker type, expanding type
    /// aliases and applying the active generic substitution.
    fn resolve_type(&self, ty: &TypeExpr) -> Type {
        let resolved = resolve_type_expr_as(ty, &self.aliases, &self.type_subst);
        // Phase 9: nominal references to value types become the
        // field-carrying form the rest of codegen works with.
        eris_mir::types::fix_value_types(&resolved, &self.mir.value_types)
    }

    fn ptr_type(&self) -> inkwell::types::PointerType<'ctx> {
        self.context.ptr_type(AddressSpace::default())
    }

    fn int_type(&self, ty: &Type) -> IntType<'ctx> {
        match int_width(ty) {
            8 => self.context.i8_type(),
            16 => self.context.i16_type(),
            32 => self.context.i32_type(),
            128 => self.context.i128_type(),
            _ => self.context.i64_type(),
        }
    }

    /// LLVM type for a scalar (non-string, non-heap) ErisScript type.
    fn scalar_type(&self, ty: &Type) -> Option<BasicTypeEnum<'ctx>> {
        Some(match ty {
            Type::Bool | Type::BoolLit(_) => self.context.bool_type().into(),
            t if is_int(t) => self.int_type(t).into(),
            Type::Float32 => self.context.f32_type().into(),
            Type::Float64 => self.context.f64_type().into(),
            Type::Null | Type::Never => self.context.i64_type().into(),
            _ => return None,
        })
    }

    /// The flattened leaf types a value of `ty` occupies in slots,
    /// parameters and out-parameters. `None` for unsupported types.
    fn leaf_types(&self, ty: &Type) -> Option<Vec<BasicTypeEnum<'ctx>>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let boolt: BasicTypeEnum<'ctx> = self.context.bool_type().into();
        Some(match ty {
            Type::Void => Vec::new(),
            Type::Bool => vec![boolt],
            t if is_int(t) => vec![self.int_type(t).into()],
            Type::Float32 => vec![self.context.f32_type().into()],
            Type::Float64 => vec![self.context.f64_type().into()],
            t if is_heap_type(t) => vec![pt],
            // Phase 9: raw pointers and `cstr` are single pointers;
            // a value type is a single LLVM struct value (C layout).
            Type::Pointer(_) | Type::CString => vec![pt],
            Type::ValueStruct(_, fields) => vec![self.value_struct_type(fields)?.into()],
            Type::StringView => vec![pt, i64t],
            Type::Null | Type::Never => vec![i64t],
            Type::Nullable(inner) => match &**inner {
                t if is_heap_type(t) => vec![pt],
                Type::StringView => vec![boolt, pt, i64t],
                t => {
                    let mut leaves = vec![boolt];
                    leaves.extend(self.leaf_types(t)?);
                    leaves
                }
            },
            _ => return None,
        })
    }

    /// Phase 9: the LLVM struct type of a value type's fields, in
    /// declaration order. A non-packed LLVM struct lays its fields
    /// out with C's natural alignment rules on the target, which is
    /// exactly the C layout `eris_mir::types::c_struct_layout`
    /// computes (the header importer verifies the two agree).
    fn value_struct_type(
        &self,
        fields: &[(String, Type)],
    ) -> Option<inkwell::types::StructType<'ctx>> {
        let mut field_types = Vec::with_capacity(fields.len());
        for (_, field_ty) in fields {
            let leaves = self.leaf_types(field_ty)?;
            if leaves.len() != 1 {
                return None;
            }
            field_types.push(leaves[0]);
        }
        Some(self.context.struct_type(&field_types, false))
    }

    fn flatten(val: &Val<'ctx>) -> Vec<BasicValueEnum<'ctx>> {
        match val {
            Val::Scalar(v) => vec![*v],
            Val::Str { ptr, len } => vec![(*ptr).into(), (*len).into()],
            Val::Heap(p) => vec![(*p).into()],
            Val::Nullable { present, inner } => {
                let mut leaves = vec![(*present).into()];
                leaves.extend(Self::flatten(inner));
                leaves
            }
            Val::None => Vec::new(),
        }
    }

    fn unflatten(&self, ty: &Type, leaves: &[BasicValueEnum<'ctx>]) -> Val<'ctx> {
        match ty {
            Type::Void => Val::None,
            Type::StringView => Val::Str {
                ptr: leaves[0].into_pointer_value(),
                len: leaves[1].into_int_value(),
            },
            t if is_heap_type(t) => Val::Heap(leaves[0].into_pointer_value()),
            Type::Nullable(inner) => match &**inner {
                t if is_heap_type(t) => Val::Heap(leaves[0].into_pointer_value()),
                Type::StringView => Val::Nullable {
                    present: leaves[0].into_int_value(),
                    inner: Box::new(Val::Str {
                        ptr: leaves[1].into_pointer_value(),
                        len: leaves[2].into_int_value(),
                    }),
                },
                t => Val::Nullable {
                    present: leaves[0].into_int_value(),
                    inner: Box::new(self.unflatten(t, &leaves[1..])),
                },
            },
            _ => Val::Scalar(leaves[0]),
        }
    }

    fn terminated(&self) -> bool {
        self.builder
            .get_insert_block()
            .map(|bb| bb.get_terminator().is_some())
            .unwrap_or(true)
    }

    fn append_block(&self, name: &str) -> BasicBlock<'ctx> {
        self.context.append_basic_block(self.current_fn.unwrap(), name)
    }

    // ------------------------------------------------------------------
    // Runtime functions
    // ------------------------------------------------------------------

    fn runtime_fn(
        &mut self,
        name: &str,
        ret: Option<BasicTypeEnum<'ctx>>,
        params: &[BasicTypeEnum<'ctx>],
    ) -> FunctionValue<'ctx> {
        if let Some(f) = self.runtime_fns.get(name) {
            return *f;
        }
        if let Some(f) = self.module.get_function(name) {
            self.runtime_fns.insert(name.to_string(), f);
            return f;
        }
        let param_meta: Vec<inkwell::types::BasicMetadataTypeEnum<'ctx>> =
            params.iter().map(|t| (*t).into()).collect();
        let ty: FunctionType<'ctx> = match ret {
            Some(ret) => match ret {
                BasicTypeEnum::IntType(t) => t.fn_type(&param_meta, false),
                BasicTypeEnum::FloatType(t) => t.fn_type(&param_meta, false),
                BasicTypeEnum::PointerType(t) => t.fn_type(&param_meta, false),
                _ => unreachable!("runtime fn return type"),
            },
            None => self.context.void_type().fn_type(&param_meta, false),
        };
        let f = self.module.add_function(name, ty, None);
        self.runtime_fns.insert(name.to_string(), f);
        f
    }

    fn call_runtime(
        &mut self,
        name: &str,
        ret: Option<BasicTypeEnum<'ctx>>,
        params: &[BasicTypeEnum<'ctx>],
        args: &[BasicMetadataValueEnum<'ctx>],
        span: Span,
    ) -> GResult<Option<BasicValueEnum<'ctx>>> {
        let f = self.runtime_fn(name, ret, params);
        let call = be(self.builder.build_call(f, args, ""), span)?;
        Ok(call.try_as_basic_value().basic())
    }

    /// (file ptr, file len, line, col) argument group for the
    /// location-aware runtime entry points (SPEC §7.5).
    fn location_args(
        &mut self,
        span: Span,
    ) -> Vec<BasicMetadataValueEnum<'ctx>> {
        let (ptr, len) = self.string_literal_bytes(&self.source_name.clone());
        let i32t = self.context.i32_type();
        vec![
            ptr.into(),
            len.into(),
            i32t.const_int(span.line as u64, false).into(),
            i32t.const_int(span.col as u64, false).into(),
        ]
    }

    /// (func ptr, func len, file ptr, file len, line) argument group
    /// for the trace-aware throw entry points (SPEC §7.5).
    fn trace_args(&mut self, span: Span) -> Vec<BasicMetadataValueEnum<'ctx>> {
        let (fptr, flen) = self.string_literal_bytes(&self.current_fn_name.clone());
        let (ptr, len) = self.string_literal_bytes(&self.source_name.clone());
        let i32t = self.context.i32_type();
        vec![
            fptr.into(),
            flen.into(),
            ptr.into(),
            len.into(),
            i32t.const_int(span.line as u64, false).into(),
        ]
    }

    fn call_panic(&mut self, name: &str, span: Span) -> GResult<()> {
        // `name` is the plain panic entry ("eris_panic_overflow" /
        // "eris_panic_div_zero"); the `_at` variant takes the source
        // location so the panic message can name it (SPEC §7.5).
        let at_name = format!("{name}_at");
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let f = self.runtime_fn(&at_name, None, &[pt, i64t, i32t, i32t]);
        let args = self.location_args(span);
        be(self.builder.build_call(f, &args, ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    fn call_panic_msg(&mut self, message: &str, span: Span) -> GResult<()> {
        let (ptr, len) = self.string_literal_bytes(message);
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let f = self.runtime_fn("eris_panic_at", None, &[pt, i64t, pt, i64t, i32t, i32t]);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![ptr.into(), len.into()];
        args.extend(self.location_args(span));
        be(self.builder.build_call(f, &args, ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    /// Throw a runtime `Error` with the given message (never returns).
    fn call_throw_error(&mut self, message: &str, span: Span) -> GResult<()> {
        let (ptr, len) = self.string_literal_bytes(message);
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let f = self.runtime_fn(
            "eris_throw_error_at",
            None,
            &[pt, i64t, pt, i64t, pt, i64t, i32t],
        );
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![ptr.into(), len.into()];
        args.extend(self.trace_args(span));
        be(self.builder.build_call(f, &args, ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    /// Emit the frame-stack support into the module on first use:
    /// the thread-local record buffer + counters, the grow helper,
    /// and the three accessors the runtime reads the stack through
    /// (`eris_frame_count` / `eris_frame_at` / `eris_frame_truncate`).
    fn ensure_frame_support(&mut self, span: Span) -> GResult<FrameSupport<'ctx>> {
        if let Some(fs) = self.frame_support {
            return Ok(fs);
        }
        let pt = self.ptr_type();
        let i64t = self.context.i64_type();
        let i32t = self.context.i32_type();
        let rec_ty = self.context.struct_type(
            &[pt.into(), i64t.into(), pt.into(), i64t.into(), i32t.into()],
            false,
        );
        let buf = self.module.add_global(pt, None, "eris.frame.buf");
        buf.set_initializer(&pt.const_null());
        buf.set_linkage(Linkage::Internal);
        buf.set_thread_local_mode(Some(ThreadLocalMode::InitialExecTLSModel));
        let sp = self.module.add_global(i64t, None, "eris.frame.sp");
        sp.set_initializer(&i64t.const_zero());
        sp.set_linkage(Linkage::Internal);
        sp.set_thread_local_mode(Some(ThreadLocalMode::InitialExecTLSModel));
        let cap = self.module.add_global(i64t, None, "eris.frame.cap");
        cap.set_initializer(&i64t.const_zero());
        cap.set_linkage(Linkage::Internal);
        cap.set_thread_local_mode(Some(ThreadLocalMode::InitialExecTLSModel));

        // The buffer is plain malloc'd memory (libc `realloc`).
        let realloc = match self.module.get_function("realloc") {
            Some(f) => f,
            None => self.module.add_function(
                "realloc",
                pt.fn_type(&[pt.into(), i64t.into()], false),
                None,
            ),
        };
        let grow = self.module.add_function(
            "__eris_frame_grow",
            self.context.void_type().fn_type(&[], false),
            Some(Linkage::Internal),
        );
        let count_fn = self.module.add_function("eris_frame_count", i64t.fn_type(&[], false), None);
        let at_fn = self.module.add_function(
            "eris_frame_at",
            self.context.void_type().fn_type(&[i64t.into(), pt.into()], false),
            None,
        );
        let truncate_fn = self.module.add_function(
            "eris_frame_truncate",
            self.context.void_type().fn_type(&[i64t.into()], false),
            None,
        );
        let fs = FrameSupport { buf, sp, cap, grow, rec_ty };
        self.frame_support = Some(fs);

        // Emit the helper bodies without disturbing the body being
        // generated (builder position save/restore, as for the
        // resume trampoline).
        let saved_block = self.builder.get_insert_block();

        // __eris_frame_grow: double the buffer (256 records first).
        let entry = self.context.append_basic_block(grow, "entry");
        self.builder.position_at_end(entry);
        let cur_cap = be(self.builder.build_load(i64t, cap.as_pointer_value(), "cap"), span)?
            .into_int_value();
        let doubled = be(
            self.builder.build_int_mul(cur_cap, i64t.const_int(2, false), "cap2"),
            span,
        )?;
        let is_zero = be(
            self.builder
                .build_int_compare(IntPredicate::EQ, cur_cap, i64t.const_zero(), "capz"),
            span,
        )?;
        let new_cap = be(
            self.builder
                .build_select(is_zero, i64t.const_int(256, false), doubled, "newcap"),
            span,
        )?
        .into_int_value();
        let bytes = be(
            self.builder
                .build_int_mul(new_cap, i64t.const_int(FRAME_REC_SIZE, false), "bytes"),
            span,
        )?;
        let cur_buf = be(self.builder.build_load(pt, buf.as_pointer_value(), "buf"), span)?
            .into_pointer_value();
        let new_buf = be(
            self.builder.build_call(realloc, &[cur_buf.into(), bytes.into()], "newbuf"),
            span,
        )?
        .try_as_basic_value()
        .basic()
        .unwrap()
        .into_pointer_value();
        be(self.builder.build_store(buf.as_pointer_value(), new_buf), span)?;
        be(self.builder.build_store(cap.as_pointer_value(), new_cap), span)?;
        be(self.builder.build_return(None), span)?;

        // eris_frame_count: the current depth.
        let entry = self.context.append_basic_block(count_fn, "entry");
        self.builder.position_at_end(entry);
        let depth = be(self.builder.build_load(i64t, sp.as_pointer_value(), "sp"), span)?;
        be(self.builder.build_return(Some(&depth)), span)?;

        // eris_frame_at(index, out): copy record `index` to `out`.
        let entry = self.context.append_basic_block(at_fn, "entry");
        self.builder.position_at_end(entry);
        let index = at_fn.get_nth_param(0).unwrap().into_int_value();
        let out = at_fn.get_nth_param(1).unwrap().into_pointer_value();
        let base = be(self.builder.build_load(pt, buf.as_pointer_value(), "buf"), span)?
            .into_pointer_value();
        let off = be(
            self.builder
                .build_int_mul(index, i64t.const_int(FRAME_REC_SIZE, false), "off"),
            span,
        )?;
        let rec_ptr = self.gep_dyn(base, off, span)?;
        let rec = be(self.builder.build_load(rec_ty, rec_ptr, "rec"), span)?;
        be(self.builder.build_store(out, rec), span)?;
        be(self.builder.build_return(None), span)?;

        // eris_frame_truncate(depth): drop frames above `depth`
        // (used when a throw unwinds past skipped pops).
        let entry = self.context.append_basic_block(truncate_fn, "entry");
        self.builder.position_at_end(entry);
        let depth = truncate_fn.get_nth_param(0).unwrap().into_int_value();
        let cur = be(self.builder.build_load(i64t, sp.as_pointer_value(), "sp"), span)?
            .into_int_value();
        let less = be(
            self.builder.build_int_compare(IntPredicate::ULT, depth, cur, "less"),
            span,
        )?;
        let next = be(self.builder.build_select(less, depth, cur, "next"), span)?;
        be(self.builder.build_store(sp.as_pointer_value(), next), span)?;
        be(self.builder.build_return(None), span)?;

        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(fs)
    }

    /// Push a call-frame entry (callee name + this call site) onto
    /// the frame stack; pair with `frame_pop` after the call.
    /// Emitted inline against the module's thread-local record
    /// buffer: a capacity check (the grow call is the rare path),
    /// five plain stores, and the depth increment — no runtime
    /// call, no allocation.
    fn frame_push(&mut self, callee: &str, span: Span) -> GResult<()> {
        let fs = self.ensure_frame_support(span)?;
        let name = if callee.is_empty() { "<function>" } else { callee };
        let (nptr, nlen) = self.string_literal_bytes(name);
        let (fptr, flen) = self.string_literal_bytes(&self.source_name.clone());
        let i64t = self.context.i64_type();
        let i32t = self.context.i32_type();
        let sp = be(self.builder.build_load(i64t, fs.sp.as_pointer_value(), "fsp"), span)?
            .into_int_value();
        let cap = be(self.builder.build_load(i64t, fs.cap.as_pointer_value(), "fcap"), span)?
            .into_int_value();
        let full = be(
            self.builder.build_int_compare(IntPredicate::SGE, sp, cap, "ffull"),
            span,
        )?;
        let grow_bb = self.append_block("frame.grow");
        let cont_bb = self.append_block("frame.push");
        be(self.builder.build_conditional_branch(full, grow_bb, cont_bb), span)?;
        self.builder.position_at_end(grow_bb);
        be(self.builder.build_call(fs.grow, &[], ""), span)?;
        be(self.builder.build_unconditional_branch(cont_bb), span)?;
        self.builder.position_at_end(cont_bb);
        let buf = be(
            self.builder.build_load(self.ptr_type(), fs.buf.as_pointer_value(), "fbuf"),
            span,
        )?
        .into_pointer_value();
        let off = be(
            self.builder.build_int_mul(sp, i64t.const_int(FRAME_REC_SIZE, false), "foff"),
            span,
        )?;
        let rec = self.gep_dyn(buf, off, span)?;
        self.store_ptr_at(rec, 0, nptr, span)?;
        let slot = self.gep_bytes(rec, 8, "f.nlen", span)?;
        be(self.builder.build_store(slot, nlen), span)?;
        self.store_ptr_at(rec, 16, fptr, span)?;
        let slot = self.gep_bytes(rec, 24, "f.flen", span)?;
        be(self.builder.build_store(slot, flen), span)?;
        let slot = self.gep_bytes(rec, 32, "f.line", span)?;
        be(self.builder.build_store(slot, i32t.const_int(span.line as u64, false)), span)?;
        let next = be(self.builder.build_int_add(sp, i64t.const_int(1, false), "fnext"), span)?;
        be(self.builder.build_store(fs.sp.as_pointer_value(), next), span)?;
        Ok(())
    }

    fn frame_pop(&mut self, span: Span) -> GResult<()> {
        let fs = self.ensure_frame_support(span)?;
        let i64t = self.context.i64_type();
        let sp = be(self.builder.build_load(i64t, fs.sp.as_pointer_value(), "fsp"), span)?
            .into_int_value();
        let nonzero = be(
            self.builder
                .build_int_compare(IntPredicate::NE, sp, i64t.const_zero(), "fnz"),
            span,
        )?;
        let dec = be(self.builder.build_int_sub(sp, i64t.const_int(1, false), "fdec"), span)?;
        let next = be(self.builder.build_select(nonzero, dec, sp, "fnext"), span)?;
        be(self.builder.build_store(fs.sp.as_pointer_value(), next), span)?;
        Ok(())
    }

    /// Branch to a panic block unless `ok` (an i1) holds.
    fn panic_unless(
        &mut self,
        ok: IntValue<'ctx>,
        panic: impl FnOnce(&mut Self) -> GResult<()>,
        span: Span,
    ) -> GResult<()> {
        let panic_bb = self.append_block("panic");
        let ok_bb = self.append_block("ok");
        be(self.builder.build_conditional_branch(ok, ok_bb, panic_bb), span)?;
        self.builder.position_at_end(panic_bb);
        panic(self)?;
        self.builder.position_at_end(ok_bb);
        Ok(())
    }

    // ------------------------------------------------------------------
    // Pointer arithmetic and heap field access
    // ------------------------------------------------------------------

    fn gep_bytes(
        &self,
        ptr: PointerValue<'ctx>,
        offset: u64,
        name: &str,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let idx = self.context.i64_type().const_int(offset, false);
        // SAFETY: callers only form pointers inside a live heap object
        // or one element past a live buffer, and never dereference an
        // out-of-bounds result.
        be(unsafe { self.builder.build_gep(self.context.i8_type(), ptr, &[idx], name) }, span)
    }

    /// Byte-offset GEP with a runtime-computed offset.
    fn gep_dyn(
        &self,
        ptr: PointerValue<'ctx>,
        offset: IntValue<'ctx>,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        // SAFETY: see gep_bytes.
        be(unsafe { self.builder.build_gep(self.context.i8_type(), ptr, &[offset], "gep") }, span)
    }

    fn load_u64_at(&self, obj: PointerValue<'ctx>, offset: u64, span: Span) -> GResult<IntValue<'ctx>> {
        let field = self.gep_bytes(obj, offset, "field", span)?;
        Ok(be(self.builder.build_load(self.context.i64_type(), field, "load"), span)?.into_int_value())
    }

    fn load_ptr_at(&self, obj: PointerValue<'ctx>, offset: u64, span: Span) -> GResult<PointerValue<'ctx>> {
        let field = self.gep_bytes(obj, offset, "field", span)?;
        Ok(be(self.builder.build_load(self.ptr_type(), field, "load"), span)?.into_pointer_value())
    }

    fn store_ptr_at(&self, obj: PointerValue<'ctx>, offset: u64, value: PointerValue<'ctx>, span: Span) -> GResult<()> {
        let field = self.gep_bytes(obj, offset, "field", span)?;
        be(self.builder.build_store(field, value), span)?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // String literals
    // ------------------------------------------------------------------

    /// A string literal as a static heap object (immortal refcount), so
    /// literals and runtime-produced strings are indistinguishable.
    /// Returns the object pointer.
    fn string_literal(&mut self, s: &str) -> PointerValue<'ctx> {
        let mut bytes: Vec<u8> = Vec::with_capacity(STR_BYTES_OFF as usize + s.len());
        bytes.extend_from_slice(&u64::MAX.to_le_bytes()); // refcount: immortal
        bytes.extend_from_slice(&1u64.to_le_bytes()); // tag: string
        bytes.extend_from_slice(&0u64.to_le_bytes()); // registry next
        bytes.extend_from_slice(&0u64.to_le_bytes()); // registry prev
        bytes.extend_from_slice(&0u64.to_le_bytes()); // collector scratch
        bytes.extend_from_slice(&0u64.to_le_bytes()); // collector flags
        bytes.extend_from_slice(&(s.len() as u64).to_le_bytes()); // len
        bytes.extend_from_slice(&(s.len() as u64).to_le_bytes()); // cap
        debug_assert_eq!(bytes.len(), STR_BYTES_OFF as usize);
        bytes.extend_from_slice(s.as_bytes());
        let init = self.context.const_string(&bytes, false);
        let name = format!(".strobj.{}", self.str_counter);
        self.str_counter += 1;
        let global = self.module.add_global(init.get_type(), None, &name);
        global.set_initializer(&init);
        global.set_linkage(Linkage::Private);
        global.set_alignment(16);
        global.as_pointer_value()
    }

    /// (data pointer, byte length) of a literal, for runtime calls that
    /// take raw bytes (panics, throw messages).
    fn string_literal_bytes(&mut self, s: &str) -> (PointerValue<'ctx>, IntValue<'ctx>) {
        let obj = self.string_literal(s);
        let data = self
            .gep_bytes(obj, STR_BYTES_OFF, "lit.bytes", Span { start: 0, end: 0, line: 0, col: 0 })
            .expect("gep on a literal");
        (data, self.context.i64_type().const_int(s.len() as u64, false))
    }

    /// The (data pointer, byte length) of any string-shaped value.
    fn str_bytes(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<(PointerValue<'ctx>, IntValue<'ctx>)> {
        match &value.val {
            Val::Str { ptr, len } => Ok((*ptr, *len)),
            Val::Heap(obj) => {
                let len = self.load_u64_at(*obj, STR_LEN_OFF, span)?;
                let data = self.gep_bytes(*obj, STR_BYTES_OFF, "str.bytes", span)?;
                Ok((data, len))
            }
            _ => err(span, format!("internal: expected a string value, got `{}`", value.ty)),
        }
    }

    // ------------------------------------------------------------------
    // Ownership: temporaries, retain, release
    // ------------------------------------------------------------------

    /// Register an owned heap value as a temporary of the current
    /// statement frame; it will be released at frame end unless a sink
    /// consumes it first.
    fn register_temp(&mut self, value: &mut TVal<'ctx>) {
        if value.temp.is_some() || !is_heap_owning(&value.ty) {
            return;
        }
        if let Val::Heap(obj) = value.val {
            self.temps.push(TempEntry { obj, consumed: false });
            value.temp = Some(self.temps.len() - 1);
        }
    }

    /// Returning form of `register_temp` for expression code.
    fn reg_temp(&mut self, mut value: TVal<'ctx>) -> TVal<'ctx> {
        self.register_temp(&mut value);
        value
    }

    /// Mark a value's temporary as consumed by a sink (store, return,
    /// element store, throw): the sink owns the reference now.
    fn consume_temp(&mut self, value: &TVal<'ctx>) {
        if let Some(idx) = value.temp {
            if let Some(entry) = self.temps.get_mut(idx) {
                entry.consumed = true;
            }
        }
    }


    /// Release every unconsumed temporary at or above `mark`, and drop
    /// them from the table.
    fn release_temps_from(&mut self, mark: usize, span: Span) -> GResult<()> {
        let mark = mark.min(self.temps.len());
        let pending: Vec<PointerValue<'ctx>> = (mark..self.temps.len())
            .rev()
            .filter(|&i| !self.temps[i].consumed)
            .map(|i| self.temps[i].obj)
            .collect();
        self.temps.truncate(mark);
        for obj in pending {
            self.call_release(obj, span)?;
        }
        Ok(())
    }



    fn call_retain(&mut self, obj: PointerValue<'ctx>, span: Span) -> GResult<()> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_retain", None, &[pt], &[obj.into()], span)?;
        Ok(())
    }

    fn call_release(&mut self, obj: PointerValue<'ctx>, span: Span) -> GResult<()> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_release", None, &[pt], &[obj.into()], span)?;
        Ok(())
    }

    /// Retain the heap reference held by a value, if any.
    fn retain_val(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        if is_heap_owning(&value.ty) {
            if let Val::Heap(obj) = value.val {
                self.call_retain(obj, span)?;
            }
        }
        Ok(())
    }

    /// Release the heap reference held by a value, if any. The value is
    /// borrowed (raw leaves), not a tracked temporary.
    fn release_val(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        if is_heap_owning(&value.ty) {
            if let Val::Heap(obj) = value.val {
                self.call_release(obj, span)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Alloc slots
    // ------------------------------------------------------------------

    fn entry_alloca(&self, ty: BasicTypeEnum<'ctx>, name: &str, span: Span) -> GResult<PointerValue<'ctx>> {
        let func = self.current_fn.unwrap();
        let entry = func.get_first_basic_block().unwrap();
        let b = self.context.create_builder();
        match entry.get_first_instruction() {
            Some(inst) => b.position_before(&inst),
            None => b.position_at_end(entry),
        }
        let slot = match ty {
            BasicTypeEnum::IntType(t) => be(b.build_alloca(t, name), span)?,
            BasicTypeEnum::FloatType(t) => be(b.build_alloca(t, name), span)?,
            BasicTypeEnum::PointerType(t) => be(b.build_alloca(t, name), span)?,
            BasicTypeEnum::ArrayType(t) => be(b.build_alloca(t, name), span)?,
            // Phase 9: a value type's slot is a C-layout struct.
            BasicTypeEnum::StructType(t) => be(b.build_alloca(t, name), span)?,
            _ => return err(span, "internal: unsupported alloca type"),
        };
        Ok(slot)
    }

    fn entry_alloca_bytes(&self, count: u32, name: &str, span: Span) -> GResult<PointerValue<'ctx>> {
        let ty = self.context.i8_type().array_type(count);
        self.entry_alloca(ty.into(), name, span)
    }

    /// Allocate a 256-byte, dynamically 16-byte-aligned jmp_buf (required by Win64 _setjmp movdqa).
    fn entry_alloca_jmp_buf(&self, name: &str, span: Span) -> GResult<PointerValue<'ctx>> {
        let raw = self.entry_alloca_bytes(272, name, span)?;
        let i64t = self.context.i64_type();
        let addr = be(self.builder.build_ptr_to_int(raw, i64t, "jmpbuf.addr"), span)?;
        let bumped = be(self.builder.build_int_add(addr, i64t.const_int(15, false), "jmpbuf.bump"), span)?;
        let masked = be(self.builder.build_and(bumped, i64t.const_int(!15u64, false), "jmpbuf.align"), span)?;
        be(self.builder.build_int_to_ptr(masked, self.ptr_type(), "jmpbuf.ptr"), span)
    }

    /// Slots that receive the leaves of a value of `ty` (used for
    /// multi-leaf returns and branch results).
    fn leaf_slots(&self, ty: &Type, name: &str, span: Span) -> GResult<Vec<PointerValue<'ctx>>> {
        let leaves = self
            .leaf_types(ty)
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("type `{ty}` is not supported in codegen yet"),
                span,
            })?;
        let mut slots = Vec::new();
        for (i, leaf) in leaves.iter().enumerate() {
            slots.push(self.entry_alloca(*leaf, &format!("{name}.{i}"), span)?);
        }
        Ok(slots)
    }

    fn store_leaves(&mut self, slots: &[PointerValue<'ctx>], val: &Val<'ctx>, span: Span) -> GResult<()> {
        for (slot, leaf) in slots.iter().zip(Self::flatten(val)) {
            be(self.builder.build_store(*slot, leaf), span)?;
        }
        Ok(())
    }

    fn load_leaves(&mut self, ty: &Type, slots: &[PointerValue<'ctx>], span: Span) -> GResult<Val<'ctx>> {
        let leaf_tys = self.leaf_types(ty).unwrap_or_default();
        let mut leaves = Vec::new();
        for (slot, leaf_ty) in slots.iter().zip(leaf_tys.iter()) {
            leaves.push(be(self.builder.build_load(*leaf_ty, *slot, "load"), span)?);
        }
        Ok(self.unflatten(ty, &leaves))
    }

    /// Store a branch-produced value into result slots and, after the
    /// merge, load it back as an owned value: the loaded value is
    /// retained afresh and registered as a temporary, while the
    /// branch's own temporary is released at frame end. This keeps
    /// exactly one net reference for the result.
    fn store_result_slots(
        &mut self,
        slots: &[PointerValue<'ctx>],
        result_ty: &Type,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let value = self.convert(value, result_ty, span)?;
        self.store_leaves(slots, &value.val, span)
    }

    fn load_result_slots(
        &mut self,
        slots: &[PointerValue<'ctx>],
        result_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let val = self.load_leaves(result_ty, slots, span)?;
        let mut value = TVal::plain(result_ty.clone(), val);
        if is_heap_owning(result_ty) {
            self.retain_val(&value, span)?;
            self.register_temp(&mut value);
        }
        Ok(value)
    }

    /// Store a branch-produced value into result slots, taking over
    /// ownership for the merged result: the converted value is
    /// retained on behalf of the slots, then every temporary created
    /// since `mark` (the value's own included) is released *inside
    /// this branch*. Branch-local SSA values must never be referenced
    /// from the merge block (a frame-end release would violate
    /// dominance — the pre-existing ternary path has that bug for
    /// heap-producing branches; the union paths use this sound
    /// pattern instead). Pair with `load_result_slots_owned`.
    fn store_branch_result(
        &mut self,
        slots: &[PointerValue<'ctx>],
        result_ty: &Type,
        value: TVal<'ctx>,
        mark: usize,
        span: Span,
    ) -> GResult<()> {
        let value = self.convert(value, result_ty, span)?;
        self.store_leaves(slots, &value.val, span)?;
        self.retain_val(&value, span)?;
        self.release_temps_from(mark, span)
    }

    /// Load slots filled by `store_branch_result`: the reference the
    /// branch retained is adopted as the result's own (no second
    /// retain), and the loaded value is registered as a temporary.
    fn load_result_slots_owned(
        &mut self,
        slots: &[PointerValue<'ctx>],
        result_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let val = self.load_leaves(result_ty, slots, span)?;
        let mut value = TVal::plain(result_ty.clone(), val);
        if is_heap_owning(result_ty) {
            self.register_temp(&mut value);
        }
        Ok(value)
    }

    // ------------------------------------------------------------------
    // Variables
    // ------------------------------------------------------------------



    fn make_var_slots(
        &mut self,
        ty: &Type,
        name: &str,
        span: Span,
        global: Option<&str>,
    ) -> GResult<VarInfo<'ctx>> {
        let leaves = self.leaf_types(ty).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("type `{ty}` is not supported in codegen yet"),
            span,
        })?;
        let mut slots = Vec::new();
        for (i, leaf) in leaves.iter().enumerate() {
            let slot = match global {
                Some(gname) => {
                    let gname = format!("{gname}.{i}");
                    let g = match leaf {
                        BasicTypeEnum::IntType(t) => self.module.add_global(*t, None, &gname),
                        BasicTypeEnum::FloatType(t) => self.module.add_global(*t, None, &gname),
                        BasicTypeEnum::PointerType(t) => self.module.add_global(*t, None, &gname),
                        // Phase 9: a value type global is one
                        // C-layout struct global.
                        BasicTypeEnum::StructType(t) => self.module.add_global(*t, None, &gname),
                        _ => return err(span, "internal: bad global type"),
                    };
                    g.set_initializer(&self.zero_leaf(ty, i)?);
                    g.as_pointer_value()
                }
                None => self.entry_alloca(*leaf, name, span)?,
            };
            slots.push(slot);
        }
        Ok(VarInfo::slotted(ty.clone(), slots))
    }

    fn zero_leaf(&self, ty: &Type, index: usize) -> GResult<BasicValueEnum<'ctx>> {
        let zero = self.zero_val(ty);
        let leaves = Self::flatten(&zero.val);
        leaves
            .get(index)
            .copied()
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: "internal: bad zero value".into(),
                span: Span { start: 0, end: 0, line: 0, col: 0 },
            })
    }

    /// The neutral value of a type (used for uninitialised slots).
    fn zero_val(&self, ty: &Type) -> TVal<'ctx> {
        let null_ptr = self.ptr_type().const_null();
        let zero_len = self.context.i64_type().const_zero();
        let val = match ty {
            Type::Void => Val::None,
            // Phase 9: pointers start null; a value type starts as
            // the all-zero struct (C's zero-initialisation).
            Type::Pointer(_) | Type::CString => Val::Scalar(null_ptr.into()),
            Type::ValueStruct(_, fields) => match self.value_struct_type(fields) {
                Some(struct_ty) => Val::Scalar(struct_ty.const_zero().into()),
                None => Val::Scalar(self.context.i64_type().const_zero().into()),
            },
            t if is_heap_type(t) => Val::Heap(null_ptr),
            Type::StringView => Val::Str { ptr: null_ptr, len: zero_len },
            Type::Nullable(inner) => match &**inner {
                t if is_heap_type(t) => Val::Heap(null_ptr),
                Type::StringView => Val::Nullable {
                    present: self.context.bool_type().const_zero(),
                    inner: Box::new(Val::Str { ptr: null_ptr, len: zero_len }),
                },
                t => Val::Nullable {
                    present: self.context.bool_type().const_zero(),
                    inner: Box::new(self.zero_val(t).val),
                },
            },
            t => match self.scalar_type(t) {
                Some(BasicTypeEnum::IntType(it)) => Val::Scalar(it.const_zero().into()),
                Some(BasicTypeEnum::FloatType(ft)) => Val::Scalar(ft.const_zero().into()),
                _ => Val::Scalar(self.context.i64_type().const_zero().into()),
            },
        };
        TVal::plain(ty.clone(), val)
    }

    /// Store without conversion or ownership bookkeeping (the caller
    /// guarantees the value's ownership is being placed by hand).
    fn store_raw(&mut self, var: &VarInfo<'ctx>, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        self.store_leaves(&var.slots, &value.val, span)
    }

    /// Store a value into a variable, taking ownership of it: the
    /// variable's previous value is released, and the stored value's
    /// temporary (if any) is marked consumed.
    fn store_var(&mut self, var: &VarInfo<'ctx>, value: TVal<'ctx>, span: Span) -> GResult<()> {
        let value = self.convert(value, &var.ty, span)?;
        self.consume_temp(&value);
        if let Some(cell) = var.cell {
            if matches!(&var.ty, Type::Nullable(inner) if is_heap_type(inner)) {
                // A nullable heap value in a cell is just its pointer
                // (null = absent), where the runtime's child tracking
                // looks for it.
                let new_ptr = self.expect_heap(&value, span)?;
                let old_ptr = self.load_ptr_at(cell, CELL_CHILD_OFF, span)?;
                self.store_ptr_at(cell, CELL_CHILD_OFF, new_ptr, span)?;
                self.mark_stored_value(cell, &value, span)?;
                return self.call_release(old_ptr, span);
            }
            let slot = self.cell_slot(cell, &var.ty, span)?;
            self.store_element(&var.ty, slot, &value, true, span)?;
            self.mark_stored_value(cell, &value, span)?;
            return Ok(());
        }
        let old = self.load_leaves(&var.ty, &var.slots, span)?;
        let old = TVal::plain(var.ty.clone(), old);
        self.store_leaves(&var.slots, &value.val, span)?;
        self.release_val(&old, span)
    }

    /// Load a variable's value as an owned temporary (heap references
    /// are retained).
    fn load_var(&mut self, var: &VarInfo<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        if let Some(cell) = var.cell {
            if matches!(&var.ty, Type::Nullable(inner) if is_heap_type(inner)) {
                let ptr = self.load_ptr_at(cell, CELL_CHILD_OFF, span)?;
                self.call_retain(ptr, span)?;
                let value = TVal::plain(var.ty.clone(), Val::Heap(ptr));
                return Ok(self.reg_temp(value));
            }
            let slot = self.cell_slot(cell, &var.ty, span)?;
            let value = self.load_element(&var.ty, slot, true, span)?;
            return Ok(self.reg_temp(value));
        }
        let val = self.load_leaves(&var.ty, &var.slots, span)?;
        let mut value = TVal::plain(var.ty.clone(), val);
        self.retain_val(&value, span)?;
        self.register_temp(&mut value);
        Ok(value)
    }

    /// Release the reference a variable currently holds (scope exit).
    fn release_var(&mut self, var: &VarInfo<'ctx>, span: Span) -> GResult<()> {
        if let Some(cell) = var.cell {
            // Releasing the cell releases its content (the runtime
            // frees the cell's child with it).
            return self.call_release(cell, span);
        }
        let val = self.load_leaves(&var.ty, &var.slots, span)?;
        let value = TVal::plain(var.ty.clone(), val);
        self.release_val(&value, span)
    }

    /// The address of a cell's value slot. Heap-owning values keep
    /// their pointer at CELL_CHILD_OFF (where the runtime's child
    /// tracking looks); everything else uses the inline slot layout at
    /// CELL_INLINE_OFF.
    fn cell_slot(
        &mut self,
        cell: PointerValue<'ctx>,
        ty: &Type,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        if is_heap_owning(ty) {
            self.gep_bytes(cell, CELL_CHILD_OFF, "cell.val", span)
        } else {
            self.gep_bytes(cell, CELL_INLINE_OFF, "cell.val", span)
        }
    }

    /// Allocate a capture cell and move `value` (whose reference the
    /// caller has already retained for the cell) into it.
    fn new_cell(
        &mut self,
        ty: &Type,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let cell = self
            .call_runtime("eris_cell_new", Some(pt), &[], &[], span)?
            .unwrap()
            .into_pointer_value();
        if matches!(ty, Type::Nullable(inner) if is_heap_type(inner)) {
            let ptr = self.expect_heap(value, span)?;
            self.store_ptr_at(cell, CELL_CHILD_OFF, ptr, span)?;
            return Ok(cell);
        }
        let slot = self.cell_slot(cell, ty, span)?;
        self.store_element(ty, slot, value, false, span)?;
        Ok(cell)
    }


    // ------------------------------------------------------------------
    // Conversions
    // ------------------------------------------------------------------

    fn convert(&mut self, value: TVal<'ctx>, target: &Type, span: Span) -> GResult<TVal<'ctx>> {
        let source = value.ty.clone();
        if source == *target {
            return Ok(value);
        }
        if source == Type::Never {
            // A diverging expression (e.g. a call that never returns);
            // materialise a zero of the target type.
            return Ok(self.zero_val(target));
        }
        // Nullable targets.
        if let Type::Nullable(inner_t) = target {
            match &source {
                Type::Null => return Ok(self.zero_val(target)),
                Type::Nullable(inner_s) => {
                    let inner_s = (**inner_s).clone();
                    return self.convert_nullable(value, &inner_s, inner_t, target, span);
                }
                _ => {
                    let inner = self.convert(value, inner_t, span)?;
                    return Ok(self.wrap_nullable(inner, target));
                }
            }
        }
        // Nullable source into a non-nullable target: the checker has
        // proven the value present wherever this is allowed.
        if let Type::Nullable(inner_s) = &source {
            let inner_s = (**inner_s).clone();
            let unwrapped = self.unwrap_nullable(value, &inner_s);
            return self.convert(unwrapped, target, span);
        }
        // Heap structural conversions (Phase 6 shapes).
        if is_heap_type(&source) && is_heap_type(target) {
            match (&source, target) {
                (_, Type::Union(_)) => return self.box_union(value, target, span),
                (Type::Union(_), _) => {
                    let unwrapped = self.unwrap_union(value, target, span)?;
                    return self.convert(unwrapped, target, span);
                }
                (Type::Named(..), Type::Named(..)) => {
                    if self.is_iface_type(target) {
                        return self.box_iface(value, target, span);
                    }
                    if self.is_ancestor(&source, target) {
                        return Ok(TVal {
                            ty: target.clone(),
                            val: value.val,
                            temp: value.temp,
                        });
                    }
                }
                (Type::Object(_), Type::Named(..)) if self.is_iface_type(target) => {
                    return self.box_iface(value, target, span);
                }
                (Type::Object(_), Type::Object(_))
                | (Type::Named(..), Type::Object(_)) => {
                    return self.copy_shape(value, target, span);
                }
                _ => {}
            }
        }
        match (&value.val, &source, target) {
            (Val::Heap(_), s, t) if *s == Type::String && *t == Type::StringView => {
                // Borrow a view of the owned string. (Views borrow: the
                // view is valid while the owner is alive.)
                let (ptr, len) = self.str_bytes(&value, span)?;
                Ok(TVal::plain(target.clone(), Val::Str { ptr, len }))
            }
            (Val::Str { .. }, s, t) if *s == Type::StringView && *t == Type::String => {
                // Materialise an owned copy of the view.
                let (ptr, len) = self.str_bytes(&value, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let obj = self
                    .call_runtime(
                        "eris_str_new",
                        Some(pt),
                        &[pt, i64t],
                        &[ptr.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let mut out = TVal::plain(target.clone(), Val::Heap(obj));
                self.register_temp(&mut out);
                Ok(out)
            }
            (Val::Str { .. }, s, t) if is_stringy(s) && is_stringy(t) => {
                Ok(TVal { ty: target.clone(), val: value.val, temp: value.temp })
            }
            (Val::Heap(_), s, t) if is_stringy(s) && is_stringy(t) => {
                Ok(TVal { ty: target.clone(), val: value.val, temp: value.temp })
            }
            (Val::Scalar(v), s, t) if is_numeric(s) && is_numeric(t) => {
                let v = *v;
                let out = if is_float(s) && is_float(t) {
                    let f = v.into_float_value();
                    if int_width(t) > int_width(s) {
                        be(self.builder.build_float_ext(f, self.context.f64_type(), "fext"), span)?.into()
                    } else {
                        be(self.builder.build_float_trunc(f, self.context.f32_type(), "ftrunc"), span)?.into()
                    }
                } else if is_int(s) && is_float(t) {
                    let i = v.into_int_value();
                    let ft = if *t == Type::Float32 { self.context.f32_type() } else { self.context.f64_type() };
                    if is_signed_int(s) || *s == Type::Char32 {
                        be(self.builder.build_signed_int_to_float(i, ft, "itof"), span)?.into()
                    } else {
                        be(self.builder.build_unsigned_int_to_float(i, ft, "uitof"), span)?.into()
                    }
                } else if is_float(s) && is_int(t) {
                    let f = v.into_float_value();
                    let it = self.int_type(t);
                    if is_signed_int(t) {
                        be(self.builder.build_float_to_signed_int(f, it, "ftoi"), span)?.into()
                    } else {
                        be(self.builder.build_float_to_unsigned_int(f, it, "ftoui"), span)?.into()
                    }
                } else {
                    // int -> int
                    let i = v.into_int_value();
                    let it = self.int_type(t);
                    match int_width(t).cmp(&int_width(s)) {
                        std::cmp::Ordering::Greater => {
                            if is_signed_int(s) || *s == Type::Char32 {
                                be(self.builder.build_int_s_extend(i, it, "sext"), span)?.into()
                            } else {
                                be(self.builder.build_int_z_extend(i, it, "zext"), span)?.into()
                            }
                        }
                        std::cmp::Ordering::Less => {
                            be(self.builder.build_int_truncate(i, it, "trunc"), span)?.into()
                        }
                        std::cmp::Ordering::Equal => v,
                    }
                };
                Ok(TVal::plain(target.clone(), Val::Scalar(out)))
            }
            (Val::Scalar(v), Type::Bool, t) if is_int(t) => {
                let zext = be(
                    self.builder.build_int_z_extend(v.into_int_value(), self.int_type(t), "bool2int"),
                    span,
                )?;
                Ok(TVal::plain(target.clone(), Val::Scalar(zext.into())))
            }
            // Phase 9: pointers and `cstr` are the same machine
            // value; conversions between them (and from `null`) are
            // free re-interpretations.
            (Val::Scalar(v), s, t)
                if (matches!(s, Type::Pointer(_) | Type::CString | Type::Null)
                    && matches!(t, Type::Pointer(_) | Type::CString)) =>
            {
                let out = if *s == Type::Null {
                    self.ptr_type().const_null().into()
                } else {
                    *v
                };
                Ok(TVal::plain(target.clone(), Val::Scalar(out)))
            }
            // Phase 9: a string converted to `cstr` outside a direct
            // C-call argument (where the conversion is scoped to the
            // call) materialises a malloc'd NUL-terminated copy; the
            // holder owns it and frees it with `free` (std:c).
            (val, s, Type::CString) if is_stringy(s) => {
                let borrowed = TVal::plain(s.clone(), val.clone());
                let (ptr, len) = self.str_bytes(&borrowed, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let buf = self
                    .call_runtime(
                        "eris_string_to_cstr",
                        Some(pt),
                        &[pt, i64t],
                        &[ptr.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                Ok(TVal::plain(target.clone(), Val::Scalar(buf.into())))
            }
            _ => err(
                span,
                format!("conversion from `{source}` to `{target}` is not supported in codegen yet"),
            ),
        }
    }

    /// Wrap a value of type `inner` into `Nullable(inner)`.
    fn wrap_nullable(&self, value: TVal<'ctx>, target: &Type) -> TVal<'ctx> {
        match value.val {
            Val::Heap(_) => TVal { ty: target.clone(), val: value.val, temp: value.temp },
            Val::None => TVal::plain(target.clone(), Val::None),
            val => TVal {
                ty: target.clone(),
                val: Val::Nullable {
                    present: self.context.bool_type().const_int(1, false),
                    inner: Box::new(val),
                },
                temp: value.temp,
            },
        }
    }

    /// Unwrap a `Nullable(inner)` value to `inner` (presence is the
    /// checker's guarantee, not re-checked here).
    fn unwrap_nullable(&self, value: TVal<'ctx>, inner: &Type) -> TVal<'ctx> {
        match value.val {
            Val::Heap(_) => TVal { ty: inner.clone(), val: value.val, temp: value.temp },
            Val::Nullable { inner: boxed, .. } => {
                TVal { ty: inner.clone(), val: *boxed, temp: value.temp }
            }
            val => TVal { ty: inner.clone(), val, temp: value.temp },
        }
    }

    /// Convert `Nullable(a)` to `Nullable(b)`.
    fn convert_nullable(
        &mut self,
        value: TVal<'ctx>,
        inner_s: &Type,
        inner_t: &Type,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        if inner_s == inner_t {
            return Ok(TVal { ty: target.clone(), val: value.val, temp: value.temp });
        }
        match (&value.val, inner_s, inner_t) {
            // Nullable heap pointer stays a pointer; only the pointee
            // interpretation changes (string <-> array <-> error cannot
            // occur in a checked program, but string -> stringview and
            // back need real work, handled below).
            (Val::Heap(obj), Type::String, Type::StringView) => {
                let obj = *obj;
                // Branch: null -> absent view; else a view of the string.
                let slots = self.leaf_slots(target, "conv", span)?;
                let then_bb = self.append_block("conv.some");
                let else_bb = self.append_block("conv.none");
                let end_bb = self.append_block("conv.end");
                let present = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        be(self.builder.build_ptr_to_int(obj, self.context.i64_type(), "conv.p"), span)?,
                        self.context.i64_type().const_zero(),
                        "conv.present",
                    ),
                    span,
                )?;
                be(self.builder.build_conditional_branch(present, then_bb, else_bb), span)?;
                self.builder.position_at_end(then_bb);
                let view = {
                    let len = self.load_u64_at(obj, STR_LEN_OFF, span)?;
                    let data = self.gep_bytes(obj, STR_BYTES_OFF, "conv.bytes", span)?;
                    Val::Str { ptr: data, len }
                };
                let wrapped = Val::Nullable {
                    present: self.context.bool_type().const_int(1, false),
                    inner: Box::new(view),
                };
                self.store_leaves(&slots, &wrapped, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(else_bb);
                let absent = self.zero_val(target);
                self.store_leaves(&slots, &absent.val, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                let val = self.load_leaves(target, &slots, span)?;
                Ok(TVal::plain(target.clone(), val))
            }
            (Val::Nullable { present, inner }, _, _) => {
                let present = *present;
                let inner_val = TVal { ty: inner_s.clone(), val: (**inner).clone(), temp: value.temp };
                let converted = self.convert(inner_val, inner_t, span)?;
                Ok(TVal {
                    ty: target.clone(),
                    val: Val::Nullable { present, inner: Box::new(converted.val) },
                    temp: converted.temp,
                })
            }
            _ => err(
                span,
                format!("conversion from `{inner_s}?` to `{inner_t}?` is not supported in codegen yet"),
            ),
        }
    }

    fn expect_scalar(&self, value: &TVal<'ctx>, span: Span) -> GResult<BasicValueEnum<'ctx>> {
        match value.val {
            Val::Scalar(v) => Ok(v),
            _ => err(span, format!("expected a scalar value of type `{}`", value.ty)),
        }
    }

    fn expect_int(&self, value: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        Ok(self.expect_scalar(value, span)?.into_int_value())
    }

    fn expect_heap(&self, value: &TVal<'ctx>, span: Span) -> GResult<PointerValue<'ctx>> {
        match value.val {
            Val::Heap(p) => Ok(p),
            _ => err(span, format!("expected a heap value of type `{}`", value.ty)),
        }
    }

    /// The presence flag of a nullable value as an i1.
    fn nullable_present(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        match &value.val {
            Val::Heap(p) => {
                let as_int = be(self.builder.build_ptr_to_int(*p, self.context.i64_type(), "present.p"), span)?;
                be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        as_int,
                        self.context.i64_type().const_zero(),
                        "present",
                    ),
                    span,
                )
            }
            Val::Nullable { present, .. } => Ok(*present),
            _ => err(span, format!("internal: `{}` is not nullable", value.ty)),
        }
    }
}

// ======================================================================
// Program, functions, statements
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {




    fn check_supported_type(&self, ty: &Type, span: Span) -> GResult<()> {
        match ty {
            t if is_numeric(t) || matches!(t, Type::Bool | Type::BoolLit(_) | Type::Void) || is_stringy(t) => Ok(()),
            Type::Null | Type::Never | Type::Error => Ok(()),
            // Phase 9: raw pointers and value types are plain data.
            Type::Pointer(inner) => self.check_supported_type(inner, span),
            Type::CString => Ok(()),
            Type::ValueStruct(_, fields) => {
                for (_, field_ty) in fields {
                    self.check_supported_type(field_ty, span)?;
                }
                Ok(())
            }
            Type::Array(elem) => self.check_supported_type(elem, span),
            Type::Nullable(inner) => self.check_supported_type(inner, span),
            Type::Object(fields) => {
                for (_, field_ty) in fields {
                    self.check_supported_type(field_ty, span)?;
                }
                Ok(())
            }
            Type::Tuple(items) => {
                for item in items {
                    self.check_supported_type(item, span)?;
                }
                Ok(())
            }
            Type::Map(k, v) => {
                self.check_supported_type(k, span)?;
                self.check_supported_type(v, span)
            }
            Type::Set(elem) => self.check_supported_type(elem, span),
            Type::Function(params, ret) => {
                for param in params {
                    self.check_supported_type(param, span)?;
                }
                self.check_supported_type(ret, span)
            }
            Type::Union(members) => {
                for member in members {
                    self.check_supported_type(member, span)?;
                }
                Ok(())
            }
            Type::Named(name, args) => {
                if name == "Promise" || name == "Channel" {
                    // Phase 8 builtins: a promise/channel is a heap
                    // pointer; the parameter type just needs to be
                    // supported itself.
                    for arg in args {
                        self.check_supported_type(arg, span)?;
                    }
                    Ok(())
                } else if self.class_decls.contains_key(name) || self.interface_decls.contains_key(name) {
                    for arg in args {
                        self.check_supported_type(arg, span)?;
                    }
                    Ok(())
                } else {
                    unsupported(span, &format!("type `{ty}`"))
                }
            }
            other => unsupported(span, &format!("type `{other}`")),
        }
    }


    /// LLVM function type for an ErisScript signature: parameters are
    /// flattened to their leaves; a return value with more than one
    /// leaf travels through hidden out-parameters placed first, a
    /// single-leaf return is returned directly.
    fn llvm_fn_type(&self, param_tys: &[Type], ret: &Type) -> FunctionType<'ctx> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let mut params: Vec<inkwell::types::BasicMetadataTypeEnum<'ctx>> = Vec::new();
        let ret_leaves = self.leaf_types(ret).unwrap_or_default();
        if ret_leaves.len() > 1 {
            for _ in &ret_leaves {
                params.push(pt.into());
            }
        }
        for ty in param_tys {
            for leaf in self.leaf_types(ty).unwrap_or_default() {
                params.push(leaf.into());
            }
        }
        match ret_leaves.len() {
            0 => self.context.void_type().fn_type(&params, false),
            1 => match ret_leaves[0] {
                BasicTypeEnum::IntType(t) => t.fn_type(&params, false),
                BasicTypeEnum::FloatType(t) => t.fn_type(&params, false),
                BasicTypeEnum::PointerType(t) => t.fn_type(&params, false),
                // Phase 9: a value type returns as one struct value.
                BasicTypeEnum::StructType(t) => t.fn_type(&params, false),
                _ => unreachable!(),
            },
            _ => self.context.void_type().fn_type(&params, false),
        }
    }







    /// Phase 9: the LLVM type of an imported C function: plain C
    /// ABI — parameters are the flattened leaves (every C-boundary
    /// type is a single leaf), the return is direct (a struct value
    /// for value types), and variadic functions are marked.
    fn c_fn_type(
        &self,
        param_tys: &[Type],
        ret: &Type,
        variadic: bool,
    ) -> FunctionType<'ctx> {
        let mut params: Vec<inkwell::types::BasicMetadataTypeEnum<'ctx>> = Vec::new();
        for ty in param_tys {
            if let Some(leaves) = self.c_int_pack_leaves(ty) {
                for leaf in leaves {
                    params.push(leaf.into());
                }
            } else {
                for leaf in self.leaf_types(ty).unwrap_or_default() {
                    params.push(leaf.into());
                }
            }
        }
        if let Some(leaves) = self.c_int_pack_leaves(ret) {
            return match leaves.len() {
                1 => match leaves[0] {
                    BasicTypeEnum::IntType(t) => t.fn_type(&params, variadic),
                    _ => unreachable!(),
                },
                _ => {
                    let fields: Vec<BasicTypeEnum<'ctx>> = leaves;
                    let packed = self.context.struct_type(
                        &fields
                            .iter()
                            .map(|f| match f {
                                BasicTypeEnum::IntType(t) => (*t).into(),
                                _ => unreachable!(),
                            })
                            .collect::<Vec<_>>(),
                        false,
                    );
                    packed.fn_type(&params, variadic)
                }
            };
        }
        let ret_leaves = self.leaf_types(ret).unwrap_or_default();
        match ret_leaves.len() {
            1 => match ret_leaves[0] {
                BasicTypeEnum::IntType(t) => t.fn_type(&params, variadic),
                BasicTypeEnum::FloatType(t) => t.fn_type(&params, variadic),
                BasicTypeEnum::PointerType(t) => t.fn_type(&params, variadic),
                BasicTypeEnum::StructType(t) => t.fn_type(&params, variadic),
                _ => self.context.void_type().fn_type(&params, variadic),
            },
            _ => self.context.void_type().fn_type(&params, variadic),
        }
    }

    /// Phase 9: the SysV "eightbyte" coercion for a small
    /// all-integer value struct crossing a C call. C returns (and
    /// passes) a struct like `div_t { int quot; int rem; }` packed
    /// into integer registers, NOT as an LLVM aggregate — clang
    /// performs the same coercion. Returns the integer leaf types
    /// the value is packed into (one per eightbyte), or None when
    /// the type is not such a struct (float-bearing and >16-byte
    /// structs keep the direct aggregate form; see SPEC §6 for
    /// the documented boundary).
    fn c_int_pack_leaves(&self, ty: &Type) -> Option<Vec<BasicTypeEnum<'ctx>>> {
        fn all_int(fields: &[(String, Type)]) -> bool {
            fields.iter().all(|(_, t)| match t {
                Type::ValueStruct(_, inner) => all_int(inner),
                t => {
                    is_int(t)
                        || matches!(t, Type::Bool | Type::Char32 | Type::Pointer(_) | Type::CString)
                }
            })
        }
        let Type::ValueStruct(_, fields) = ty else {
            return None;
        };
        if !all_int(fields) {
            return None;
        }
        let (size, _) = eris_mir::types::c_layout(ty)?;
        if size == 0 || size > 16 {
            return None;
        }
        let leaf = |bits: u64| -> BasicTypeEnum<'ctx> {
            self.context.custom_width_int_type(bits as u32).into()
        };
        if size <= 8 {
            Some(vec![leaf(size * 8)])
        } else {
            Some(vec![leaf(64), leaf((size - 8) * 8)])
        }
    }

    /// Pack a value-struct value into its coerced C-call leaves
    /// (see `c_int_pack_leaves`): store the struct to a scratch
    /// slot and load the integer eightbytes back out.
    fn pack_c_struct(
        &mut self,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<Vec<BasicValueEnum<'ctx>>> {
        let Type::ValueStruct(_, fields) = &value.ty else {
            return err(span, "internal: packing a non-struct as a C struct");
        };
        let leaves = self
            .c_int_pack_leaves(&value.ty)
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: "internal: type has no C integer packing".to_string(), span })?;
        let struct_ty = self
            .value_struct_type(fields)
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: "internal: bad value struct type".to_string(), span })?;
        let slot = self.entry_alloca(struct_ty.into(), "cpack", span)?;
        let agg = self.expect_scalar(value, span)?;
        be(self.builder.build_store(slot, agg), span)?;
        let mut out = Vec::new();
        for (j, leaf) in leaves.iter().enumerate() {
            let addr = if j == 0 {
                slot
            } else {
                self.gep_bytes(slot, 8, "cpack.off", span)?
            };
            out.push(be(self.builder.build_load(*leaf, addr, "cpack.v"), span)?);
        }
        Ok(out)
    }

    /// The inverse of `pack_c_struct`: rebuild a value-struct
    /// value from its coerced C-call leaves.
    fn unpack_c_struct(
        &mut self,
        leaves: &[BasicValueEnum<'ctx>],
        ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::ValueStruct(_, fields) = ty else {
            return err(span, "internal: unpacking a non-struct as a C struct");
        };
        let struct_ty = self
            .value_struct_type(fields)
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: "internal: bad value struct type".to_string(), span })?;
        let slot = self.entry_alloca(struct_ty.into(), "cunpack", span)?;
        for (j, leaf) in leaves.iter().enumerate() {
            let addr = if j == 0 {
                slot
            } else {
                self.gep_bytes(slot, 8, "cunpack.off", span)?
            };
            be(self.builder.build_store(addr, *leaf), span)?;
        }
        let agg = be(
            self.builder.build_load(struct_ty, slot, "cunpack.v"),
            span,
        )?;
        Ok(TVal::plain(ty.clone(), Val::Scalar(agg)))
    }

    /// Generate any queued closure bodies (innermost generation last).
    fn drain_closures(&mut self) -> GResult<()> {
        while let Some(job) = self.closure_queue.pop() {
            let decl = &self.mir.fn_decls[job.decl];
            let (param_names, param_defaults, rest) = {
                let mut names = Vec::new();
                let mut defaults = Vec::new();
                let mut rest = None;
                for (i, p) in decl.params.iter().enumerate() {
                    if p.rest {
                        rest = Some(i);
                    }
                    names.push(match &p.pattern {
                        eris_parser::Pattern::Identifier(ident) => ident.name.clone(),
                        _ => String::new(),
                    });
                    defaults.push(p.default);
                }
                (names, defaults, rest)
            };
            let info = FnInfo {
                llvm: job.llvm,
                name: decl.name.clone().unwrap_or_else(|| "<anonymous>".to_string()),
                param_names,
                param_tys: job.param_tys.clone(),
                param_defaults,
                ret: job.ret.clone(),
                rest,
            };
            if self.mir.bodies[job.body].is_async {
                self.gen_async_body(job.body, &info, job.subst.clone(), job.class_ctx.clone())?;
            } else {
                self.gen_mir_body(job.body, &info, job.subst.clone(), job.class_ctx.clone())?;
            }
        }
        Ok(())
    }


}


/// How a generated body's first LLVM parameter is used.
enum BodyPrefix {
    None,
    /// The receiver of a method (bound to the variable `this`).
    This(Type),
    /// A closure's environment: (name, type) captures in field order.
    Env(Vec<(String, Type)>),
}



/// A function value nested in a body: a declaration/expression with
/// a `Function` node, or an arrow (which has its own AST shape).







impl<'ctx, 'ast> Gen<'ctx, 'ast> {




    // ------------------------------------------------------------------
    // Exits and finally unwinding
    // ------------------------------------------------------------------







    // ------------------------------------------------------------------
    // try / catch / finally (setjmp-based)
    // ------------------------------------------------------------------

    fn setjmp_fn(&mut self) -> FunctionValue<'ctx> {
        let name = if cfg!(target_os = "windows") { "_setjmp" } else { "setjmp" };
        if let Some(f) = self.module.get_function(name) {
            return f;
        }
        let ty = if cfg!(target_os = "windows") {
            self.context
                .i32_type()
                .fn_type(&[self.ptr_type().into(), self.ptr_type().into()], false)
        } else {
            self.context
                .i32_type()
                .fn_type(&[self.ptr_type().into()], false)
        };
        let f = self.module.add_function(name, ty, None);
        let kind = Attribute::get_named_enum_kind_id("returns_twice");
        if kind != 0 {
            f.add_attribute(
                AttributeLoc::Function,
                self.context.create_enum_attribute(kind, 0),
            );
        }
        f
    }

    fn call_setjmp(&mut self, buf: PointerValue<'ctx>, span: Span) -> GResult<inkwell::values::IntValue<'ctx>> {
        let setjmp = self.setjmp_fn();
        let val = if cfg!(target_os = "windows") {
            let null = self.ptr_type().const_null();
            be(self.builder.build_call(setjmp, &[buf.into(), null.into()], "setjmp"), span)?
        } else {
            be(self.builder.build_call(setjmp, &[buf.into()], "setjmp"), span)?
        };
        Ok(val.try_as_basic_value().basic().unwrap().into_int_value())
    }


    // ------------------------------------------------------------------
    // for-of / for-in
    // ------------------------------------------------------------------








    // ------------------------------------------------------------------
    // Variable declarations
    // ------------------------------------------------------------------






    /// Build the array of elements from index `from` on (rest
    /// destructuring).
    fn array_rest(
        &mut self,
        arr: PointerValue<'ctx>,
        len: IntValue<'ctx>,
        from: i64,
        elem: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let (size, kind) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let out = self
            .call_runtime(
                "eris_array_new",
                Some(pt),
                &[i64t, i64t],
                &[
                    i64ty.const_int(size, false).into(),
                    i64ty.const_int(kind, false).into(),
                ],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        let idx_slot = self.entry_alloca(i64ty.into(), "rest.i", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_int(from as u64, true)), span)?;
        let cond_bb = self.append_block("rest.cond");
        let body_bb = self.append_block("rest.body");
        let end_bb = self.append_block("rest.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
        let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, len, "rest.has"), span)?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let elem_ptr = self.array_elem_ptr(arr, i, elem, span)?;
        let piece = self.load_element(elem, elem_ptr, true, span)?;
        self.consume_temp(&piece);
        self.array_push_fast(out, elem, &piece, span)?;
        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        let value = TVal::plain(Type::Array(Box::new(elem.clone())), Val::Heap(out));
        Ok(self.reg_temp(value))
    }

    /// Load a named field from an object-shaped, class or interface
    /// value (used by destructuring and member access).
    fn load_named_field(
        &mut self,
        value: &TVal<'ctx>,
        name: &str,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match &value.ty {
            Type::Object(_) | Type::Tuple(_) => {
                let key = self.layout_key_for(&value.ty, span)?;
                let layout = self.layouts.get(&key).cloned().unwrap();
                let field = layout
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("type `{}` has no field `{name}`", value.ty),
                        span,
                    })?;
                let obj = self.expect_heap(value, span)?;
                self.load_field(obj, field, span)
            }
            Type::Named(class, args) if self.class_decls.contains_key(class) => {
                let layout = self.class_layout(class, args, span)?;
                let field = layout
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("class `{class}` has no field `{name}`"),
                        span,
                    })?;
                let obj = self.expect_heap(value, span)?;
                self.load_field(obj, field, span)
            }
            Type::Named(iface, args) if self.interface_decls.contains_key(iface) => {
                let layout = self.iface_layout(iface, args, span)?;
                let Some(index) = layout.fields.iter().position(|(n, _)| n == name) else {
                    return err(span, format!("interface `{iface}` has no field `{name}`"));
                };
                let field_ty = layout.fields[index].1.clone();
                let obj = self.expect_heap(value, span)?;
                let vtable = self.load_ptr_at(obj, IFACE_VTABLE_OFF, span)?;
                let data = self.load_ptr_at(obj, IFACE_DATA_OFF, span)?;
                let offset = self.load_u64_at(vtable, (index as u64) * 8, span)?;
                let ptr = self.gep_dyn(data, offset, span)?;
                let piece = self.load_element(&field_ty, ptr, true, span)?;
                Ok(self.reg_temp(piece))
            }
            _ => err(span, format!("type `{}` has no field `{name}`", value.ty)),
        }
    }
}

// ======================================================================
// Array element access
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// Address of element `idx` of an array object.
    fn array_elem_ptr(
        &mut self,
        arr: PointerValue<'ctx>,
        idx: IntValue<'ctx>,
        elem_ty: &Type,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let (elem_size, _) = elem_layout(elem_ty).unwrap_or((8, 0));
        let data = self.load_ptr_at(arr, ARR_DATA_OFF, span)?;
        let offset = be(
            self.builder.build_int_mul(idx, self.context.i64_type().const_int(elem_size, false), "elem.off"),
            span,
        )?;
        Ok(self.gep_dyn(data, offset, span)?)
    }

    /// Load an element value from a slot. Heap elements are retained
    /// (the result owns a fresh reference) when `retain` is set;
    /// ownership-transferring loads (pop) pass false.
    fn load_element(
        &mut self,
        elem_ty: &Type,
        elem_ptr: PointerValue<'ctx>,
        retain: bool,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let i64t = self.context.i64_type();
        let val = match elem_ty {
            t if is_heap_type(t) => {
                let p = be(self.builder.build_load(self.ptr_type(), elem_ptr, "elem"), span)?
                    .into_pointer_value();
                if retain {
                    self.call_retain(p, span)?;
                }
                Val::Heap(p)
            }
            Type::Nullable(inner) => {
                let present_b = be(self.builder.build_load(self.context.bool_type(), elem_ptr, "elem.present"), span)?
                    .into_int_value();
                let inner_ptr = self.gep_dyn(elem_ptr, i64t.const_int(8, false), span)?;
                let inner_val = self.load_element(inner, inner_ptr, retain, span)?;
                if is_heap_type(inner) {
                    // Canonical form for a nullable heap type is a
                    // possibly-null pointer.
                    let p = match inner_val.val {
                        Val::Heap(p) => p,
                        _ => return err(span, "internal: bad nullable element load"),
                    };
                    let chosen = be(
                        self.builder.build_select(
                            present_b,
                            p,
                            self.ptr_type().const_null(),
                            "elem.nptr",
                        ),
                        span,
                    )?
                    .into_pointer_value();
                    Val::Heap(chosen)
                } else {
                    Val::Nullable {
                        present: present_b,
                        inner: Box::new(inner_val.val),
                    }
                }
            }
            t if is_stringy(t) && *t == Type::StringView => {
                let p = be(self.builder.build_load(self.ptr_type(), elem_ptr, "elem.ptr"), span)?
                    .into_pointer_value();
                let len_ptr = self.gep_dyn(elem_ptr, i64t.const_int(8, false), span)?;
                let l = be(self.builder.build_load(i64t, len_ptr, "elem.len"), span)?.into_int_value();
                Val::Str { ptr: p, len: l }
            }
            t => {
                let leaf = self.leaf_types(t).unwrap()[0];
                let v = be(self.builder.build_load(leaf, elem_ptr, "elem"), span)?;
                Val::Scalar(v)
            }
        };
        Ok(TVal::plain(elem_ty.clone(), val))
    }

    /// Store a value into an element slot (byte copy through the
    /// runtime layout). When `release_old` is set, the slot's previous
    /// heap content is released first. The stored value is *not*
    /// consumed: the caller decides (push consumes its temporary).
    fn store_element(
        &mut self,
        elem_ty: &Type,
        elem_ptr: PointerValue<'ctx>,
        value: &TVal<'ctx>,
        release_old: bool,
        span: Span,
    ) -> GResult<()> {
        if release_old {
            let old = self.load_element(elem_ty, elem_ptr, false, span)?;
            self.release_val(&old, span)?;
        }
        let i64t = self.context.i64_type();
        match (&value.val, elem_ty) {
            (Val::Heap(p), t) if is_heap_type(t) => {
                be(self.builder.build_store(elem_ptr, *p), span)?;
            }
            (Val::Heap(p), Type::Nullable(inner_ty)) if is_heap_type(inner_ty) => {
                // Canonical nullable-heap value: derive the presence
                // byte from the pointer.
                let p = *p;
                let present = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        be(self.builder.build_ptr_to_int(p, i64t, "store.present.p"), span)?,
                        i64t.const_zero(),
                        "store.present",
                    ),
                    span,
                )?;
                be(self.builder.build_store(elem_ptr, present), span)?;
                let inner_ptr = self.gep_dyn(elem_ptr, i64t.const_int(8, false), span)?;
                be(self.builder.build_store(inner_ptr, p), span)?;
            }
            (Val::Nullable { present, inner }, Type::Nullable(inner_ty)) => {
                be(self.builder.build_store(elem_ptr, *present), span)?;
                let inner_ptr = self.gep_dyn(elem_ptr, i64t.const_int(8, false), span)?;
                let inner_val = TVal::plain((**inner_ty).clone(), (**inner).clone());
                self.store_element(inner_ty, inner_ptr, &inner_val, false, span)?;
            }
            (Val::Str { ptr: p, len: l }, Type::StringView) => {
                be(self.builder.build_store(elem_ptr, *p), span)?;
                let len_ptr = self.gep_dyn(elem_ptr, i64t.const_int(8, false), span)?;
                be(self.builder.build_store(len_ptr, *l), span)?;
            }
            (Val::Scalar(v), _) => {
                be(self.builder.build_store(elem_ptr, *v), span)?;
            }
            _ => {
                return err(span, format!("internal: cannot store `{}` as an array element", value.ty));
            }
        }
        Ok(())
    }

    /// Bounds-check an array index; throws an exception when out of
    /// bounds (the checker types `arr[i]` as non-nullable, so this is a
    /// genuine runtime error, JS-style).
    fn array_bounds_check(
        &mut self,
        arr: PointerValue<'ctx>,
        idx: IntValue<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let neg = be(
            self.builder.build_int_compare(IntPredicate::SLT, idx, self.context.i64_type().const_zero(), "idx.neg"),
            span,
        )?;
        let too_big = be(
            self.builder.build_int_compare(IntPredicate::SGE, idx, len, "idx.big"),
            span,
        )?;
        let oob = be(self.builder.build_or(neg, too_big, "idx.oob"), span)?;
        let ok_bb = self.append_block("idx.ok");
        let bad_bb = self.append_block("idx.bad");
        be(self.builder.build_conditional_branch(oob, bad_bb, ok_bb), span)?;
        self.builder.position_at_end(bad_bb);
        self.call_throw_error("index out of bounds", span)?;
        self.builder.position_at_end(ok_bb);
        Ok(())
    }
}

// ======================================================================
// Expressions
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {


    // ------------------------------------------------------------------
    // String helpers
    // ------------------------------------------------------------------

    /// Convert any supported value to an owned string (for `+`
    /// concatenation, templates and `toString()`).
    fn to_string_val(&mut self, value: TVal<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let result = match &value.ty {
            Type::String => {
                // Already an owned string. If its reference is temp-
                // tracked, hand the value through unchanged: building
                // a fresh TVal and registering it again would track one
                // owned reference twice, and the sink's consume would
                // then leave the original entry consumed-but-unreleased
                // (a leak). Untracked owned values (element loads and
                // the like) are registered here, exactly once.
                if value.temp.is_some() {
                    return Ok(value);
                }
                let obj = self.expect_heap(&value, span)?;
                return Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(obj))));
            }
            Type::StringView => {
                let (ptr, len) = self.str_bytes(&value, span)?;
                let obj = self
                    .call_runtime("eris_str_new", Some(pt), &[pt, i64t], &[ptr.into(), len.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                self.consume_temp(&value);
                obj
            }
            Type::Char32 => {
                // Must precede the integer guard arm below: `is_int`
                // includes Char32, but a char stringifies as the
                // character itself, not its decimal code point.
                let v = self.expect_scalar(&value, span)?.into_int_value();
                self.call_runtime("eris_char_to_string", Some(pt), &[self.context.i32_type().into()], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            t if is_int(t) && int_width(t) <= 64 => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                let v = self.to_i64(v, t, span)?;
                self.call_runtime("eris_i64_to_string", Some(pt), &[i64t], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::Int128 => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                self.call_runtime("eris_i128_to_string", Some(pt), &[self.context.i128_type().into()], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::UInt128 => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                self.call_runtime("eris_u128_to_string", Some(pt), &[self.context.i128_type().into()], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::UInt64 | Type::Usize => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                let v = self.to_i64(v, &Type::UInt64, span)?;
                self.call_runtime("eris_u64_to_string", Some(pt), &[i64t], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::Float32 | Type::Float64 => {
                let v = self.expect_scalar(&value, span)?.into_float_value();
                let v = if value.ty == Type::Float32 {
                    be(self.builder.build_float_ext(v, self.context.f64_type(), "fext"), span)?
                } else {
                    v
                };
                self.call_runtime("eris_f64_to_string", Some(pt), &[self.context.f64_type().into()], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::Bool => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                self.call_runtime("eris_bool_to_string", Some(pt), &[self.context.bool_type().into()], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value()
            }
            Type::Null => self.string_literal("null"),
            Type::Nullable(inner) => {
                // Present values stringify as their inner value; an
                // absent value stringifies as "null".
                let present = self.nullable_present(&value, span)?;
                let slots = self.leaf_slots(&Type::String, "tostr", span)?;
                let some_bb = self.append_block("tostr.some");
                let none_bb = self.append_block("tostr.none");
                let end_bb = self.append_block("tostr.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let mark = self.temps.len();
                let unwrapped = self.unwrap_nullable(value.clone(), inner);
                let text = self.to_string_val(unwrapped, span)?;
                self.store_branch_result(&slots, &Type::String, text, mark, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(none_bb);
                let null_str = self.string_literal("null");
                self.store_leaves(&slots, &Val::Heap(null_str), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                return self.load_result_slots_owned(&slots, &Type::String, span);
            }
            Type::Object(_) | Type::Named(..) => self.string_literal("[object Object]"),
            Type::Map(..) => self.string_literal("[object Map]"),
            Type::Set(_) => self.string_literal("[object Set]"),
            Type::Function(..) => self.string_literal("function"),
            Type::Tuple(fields) => {
                let fields = fields.clone();
                // Every intermediate created below (field loads,
                // per-field texts, earlier accumulator values) is a
                // registered temporary. They must be released *here*,
                // not left for the statement-end cleanup: when this
                // conversion runs inside a loop body (the `join`
                // general loop), the cleanup block sits after the loop
                // and is not dominated by the blocks that defined the
                // intermediates — the module then fails verification
                // with "Instruction does not dominate all uses". The
                // arm is a linear chain of sub-conversions (branchy
                // ones converge to a single exit block and release
                // their branch temps internally), so every definition
                // dominates this arm's final block. The result is
                // retained afresh and re-registered, mirroring
                // `load_result_slots`.
                let mark = self.temps.len();
                let mut acc = TVal::plain(Type::String, Val::Heap(self.string_literal("")));
                for (i, _) in fields.iter().enumerate() {
                    if i > 0 {
                        let comma =
                            TVal::plain(Type::String, Val::Heap(self.string_literal(",")));
                        acc = self.str_concat(acc, comma, span)?;
                    }
                    let piece = self.load_named_field(&value, &i.to_string(), span)?;
                    let text = self.to_string_val(piece, span)?;
                    acc = self.str_concat(acc, text, span)?;
                }
                let obj = self.expect_heap(&acc, span)?;
                self.call_retain(obj, span)?;
                self.release_temps_from(mark, span)?;
                return Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(obj))));
            }
            Type::Union(members) => {
                let members = members.clone();
                let obj = self.expect_heap(&value, span)?;
                let tag = self.load_u64_at(obj, UNION_TAG_OFF, span)?;
                let slots = self.leaf_slots(&Type::String, "tostr.union", span)?;
                let end_bb = self.append_block("tostr.end");
                let bad_bb = self.append_block("tostr.bad");
                let i64ty = self.context.i64_type();
                for (i, member) in members.iter().enumerate() {
                    let is_this = be(
                        self.builder.build_int_compare(
                            IntPredicate::EQ,
                            tag,
                            i64ty.const_int(i as u64, false),
                            "tostr.tag",
                        ),
                        span,
                    )?;
                    let member_bb = self.append_block("tostr.member");
                    let next_bb =
                        if i + 1 == members.len() { bad_bb } else { self.append_block("tostr.next") };
                    be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
                    self.builder.position_at_end(member_bb);
                    let mark = self.temps.len();
                    let slot = self.gep_bytes(obj, UNION_INLINE_OFF, "tostr.slot", span)?;
                    let piece = self.load_element(member, slot, true, span)?;
                    let piece = self.reg_temp(piece);
                    let text = self.to_string_val(piece, span)?;
                    self.store_branch_result(&slots, &Type::String, text, mark, span)?;
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                    self.builder.position_at_end(next_bb);
                }
                self.builder.position_at_end(bad_bb);
                self.call_panic_msg("union tag does not match the expected member", span)?;
                self.builder.position_at_end(end_bb);
                return self.load_result_slots_owned(&slots, &Type::String, span);
            }
            other => return unsupported(span, &format!("string conversion of `{other}`")),
        };
        self.consume_temp(&value);
        Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(result))))
    }

    fn str_concat(&mut self, a: TVal<'ctx>, b: TVal<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        let (ap, al) = self.str_bytes(&a, span)?;
        let (bp, bl) = self.str_bytes(&b, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let obj = self
            .call_runtime(
                "eris_str_concat",
                Some(pt),
                &[pt, i64t, pt, i64t],
                &[ap.into(), al.into(), bp.into(), bl.into()],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        // Concatenation *borrows* both operands (it copies their
        // bytes): their temporaries stay unconsumed and are released
        // at frame end like any other borrowed value.
        Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(obj))))
    }

    /// `var += r` / `var = var + r` on a slot local of type
    /// `string` (the MIR `StrAppendLocal` op): hand the variable's
    /// own reference to `eris_str_append`, which consumes it —
    /// growing the buffer in place when the string is uniquely
    /// owned, or concatenating into a fresh object and releasing
    /// the old one when it is not — and store the resulting object
    /// back into the variable's slot. The store is a plain leaf
    /// store, NOT `store_var`: the slot's previous reference was
    /// consumed by the runtime call, so releasing it here would
    /// double-release.
    fn str_append_local(
        &mut self,
        var_id: LocalId,
        r: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let var = self.local_var(var_id, span)?;
        if var.cell.is_some() {
            // The MIR lowering only emits this op for slot locals:
            // a cell local's content is owned by the cell, and the
            // cell path keeps the plain concat lowering.
            return err(
                span,
                "internal: StrAppendLocal on a cell local".to_string(),
            );
        }
        self.str_append_into(&var, r, span)
    }

    /// The global form of `str_append_local` (top-level `g += x` /
    /// `g = g + x`): same consumption contract against the global's
    /// slot.
    fn str_append_global(
        &mut self,
        name: &str,
        r: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let var = self.globals.get(name).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("internal: unknown global `{name}`"),
            span,
        })?;
        self.str_append_into(&var, r, span)
    }

    /// Shared core of the owning-append ops: load the variable's
    /// current string object, let `eris_str_append` consume the
    /// slot's reference to it, and store the resulting object back
    /// with a plain leaf store (never `store_var` — the old
    /// reference is already gone, see `str_append_local`).
    fn str_append_into(
        &mut self,
        var: &VarInfo<'ctx>,
        r: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let old = self.load_leaves(&var.ty, &var.slots, span)?;
        let old = TVal::plain(var.ty.clone(), old);
        let obj = self.expect_heap(&old, span)?;
        let (bp, bl) = self.str_bytes(r, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let new_obj = self
            .call_runtime(
                "eris_str_append",
                Some(pt),
                &[pt, pt, i64t],
                &[obj.into(), bp.into(), bl.into()],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        self.store_leaves(&var.slots, &Val::Heap(new_obj), span)?;
        Ok(())
    }

    fn str_compare(
        &mut self,
        a: &TVal<'ctx>,
        b: &TVal<'ctx>,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        let (ap, al) = self.str_bytes(a, span)?;
        let (bp, bl) = self.str_bytes(b, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        Ok(self
            .call_runtime(
                "eris_str_cmp",
                Some(self.context.i32_type().into()),
                &[pt, i64t, pt, i64t],
                &[ap.into(), al.into(), bp.into(), bl.into()],
                span,
            )?
            .unwrap()
            .into_int_value())
    }

    fn str_eq(&mut self, a: &TVal<'ctx>, b: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        let (ap, al) = self.str_bytes(a, span)?;
        let (bp, bl) = self.str_bytes(b, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let eq = self
            .call_runtime(
                "eris_str_eq",
                Some(self.context.i8_type().into()),
                &[pt, i64t, pt, i64t],
                &[ap.into(), al.into(), bp.into(), bl.into()],
                span,
            )?
            .unwrap()
            .into_int_value();
        Ok(be(
            self.builder.build_int_compare(
                IntPredicate::NE,
                eq,
                self.context.i8_type().const_zero(),
                "str.eq",
            ),
            span,
        )?)
    }

    fn str_len_chars(&mut self, v: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        let (ptr, len) = self.str_bytes(v, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        Ok(self
            .call_runtime("eris_str_len_chars", Some(i64t), &[pt, i64t], &[ptr.into(), len.into()], span)?
            .unwrap()
            .into_int_value())
    }

    // ------------------------------------------------------------------
    // Unary / update
    // ------------------------------------------------------------------



    /// `value + delta` for ++/-- (delta is +1 or -1).
    fn bumped(&mut self, value: &TVal<'ctx>, delta: i64, span: Span) -> GResult<TVal<'ctx>> {
        match value.val.clone() {
            Val::Scalar(BasicValueEnum::IntValue(x)) => {
                let d = x.get_type().const_int(delta as u64, true);
                let r = be(self.builder.build_int_add(x, d, "bump"), span)?;
                Ok(TVal::plain(value.ty.clone(), Val::Scalar(r.into())))
            }
            Val::Scalar(BasicValueEnum::FloatValue(x)) => {
                let d = x.get_type().const_float(delta as f64);
                let r = be(self.builder.build_float_add(x, d, "bump"), span)?;
                Ok(TVal::plain(value.ty.clone(), Val::Scalar(r.into())))
            }
            _ => err(span, "`++`/`--` needs a number"),
        }
    }

    // ------------------------------------------------------------------
    // Array literals
    // ------------------------------------------------------------------

}

// ======================================================================
// Member access, method calls, `new`
// ======================================================================

/// The static result type of a member access, computed structurally
/// (the checker's span-keyed map can lose entries for nested
/// expressions sharing a left edge).
fn member_result_type(obj_ty: &Type, property: &MemberProperty) -> Option<Type> {
    match property {
        MemberProperty::Identifier(name) => {
            match (obj_ty, name.name.as_str()) {
                (t, "length") if is_stringy(t) => Some(Type::Int64),
                (Type::Array(_), "length") => Some(Type::Int64),
                (Type::Error, "message") => Some(Type::String),
                (Type::Error, "stack") => Some(Type::String),
                _ => None,
            }
        }
        MemberProperty::Computed(_) => match obj_ty {
            Type::Array(elem) => Some((**elem).clone()),
            t if is_stringy(t) => Some(Type::String),
            _ => None,
        },
    }
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {


    // ------------------------------------------------------------------
    // Method calls
    // ------------------------------------------------------------------



    fn dispatch_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
        result_ty: &Type,
    ) -> GResult<TVal<'ctx>> {
        match &obj.ty {
            t if is_stringy(t) => self.string_method(obj, method, arguments, span),
            Type::Array(_) => self.array_method(obj, method, arguments, span, result_ty),
            Type::Nullable(inner) => {
                // Present-guarded by the checker (narrowing); if the
                // value is absent this is a runtime error.
                let present = self.nullable_present(&obj, span)?;
                self.panic_unless(present, |g| g.call_panic_msg("method call on null", span), span)?;
                let inner = (**inner).clone();
                let unwrapped = self.unwrap_nullable(obj, &inner);
                self.dispatch_method(unwrapped, method, arguments, span, result_ty)
            }
            Type::Union(members) => {
                // A method every member provides: dispatch per
                // member behind the tag switch. The result type is
                // the members' shared method return type (computed
                // structurally; expr_types is unreliable here).
                let members = members.clone();
                let mut result_ty: Option<Type> = None;
                for member in &members {
                    match self.type_method_ret(member, method, span)? {
                        Some(ret) => match &result_ty {
                            None => result_ty = Some(ret),
                            Some(prev) if *prev != ret => {
                                return err(span, format!("method `{method}` has different return types across the members of `{}`; narrow the union first", obj.ty));
                            }
                            _ => {}
                        },
                        None => {
                            return err(span, format!("member `{member}` of the union has no method `{method}`"));
                        }
                    }
                }
                let result_ty = result_ty.unwrap_or(Type::Void);
                let obj_ptr = self.expect_heap(&obj, span)?;
                let tag = self.load_u64_at(obj_ptr, UNION_TAG_OFF, span)?;
                let slots = self.leaf_slots(&result_ty, "union.call", span)?;
                let end_bb = self.append_block("union.end");
                let bad_bb = self.append_block("union.bad");
                let i64ty = self.context.i64_type();
                for (i, member) in members.iter().enumerate() {
                    let is_this = be(
                        self.builder.build_int_compare(
                            IntPredicate::EQ,
                            tag,
                            i64ty.const_int(i as u64, false),
                            "union.tag",
                        ),
                        span,
                    )?;
                    let member_bb = self.append_block("union.member");
                    let next_bb = if i + 1 == members.len() {
                        bad_bb
                    } else {
                        self.append_block("union.next")
                    };
                    be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
                    self.builder.position_at_end(member_bb);
                    let mark = self.temps.len();
                    let slot = self.gep_bytes(obj_ptr, UNION_INLINE_OFF, "union.slot", span)?;
                    let piece = self.load_element(member, slot, true, span)?;
                    let piece = self.reg_temp(piece);
                    let result = self.dispatch_method(piece, method, arguments, span, &result_ty)?;
                    self.store_branch_result(&slots, &result_ty, result, mark, span)?;
                    if !self.terminated() {
                        be(self.builder.build_unconditional_branch(end_bb), span)?;
                    }
                    self.builder.position_at_end(next_bb);
                }
                self.builder.position_at_end(bad_bb);
                self.call_panic_msg("union tag does not match the expected member", span)?;
                self.builder.position_at_end(end_bb);
                self.load_result_slots_owned(&slots, &result_ty, span)
            }
            Type::Map(..) | Type::Set(_) => self.map_set_method(obj, method, arguments, span),
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let (name, args) = (name.clone(), args.clone());
                self.ensure_class_instance(&name, &args, span)?;
                let entry = self
                    .class_methods
                    .get(&(name.clone(), args_key(&args)))
                    .and_then(|m| m.get(method))
                    .cloned();
                match entry {
                    Some(entry) => {
                        let ptr = self.expect_heap(&obj, span)?;
                        self.gen_vtable_call(
                            method,
                            ptr,
                            entry.slot,
                            &entry.param_tys,
                            &entry.param_defaults,
                            entry.rest,
                            &entry.ret,
                            arguments,
                            span,
                        )
                    }
                    None => unsupported(span, &format!("method `.{method}` on this class")),
                }
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let (name, args) = (name.clone(), args.clone());
                let layout = self.iface_layout(&name, &args, span)?;
                let Some(index) = layout.methods.iter().position(|m| m.name == method) else {
                    return unsupported(span, &format!("method `.{method}` on this interface"));
                };
                let m = layout.methods[index].clone();
                let obj_ptr = self.expect_heap(&obj, span)?;
                let data = self.load_ptr_at(obj_ptr, IFACE_DATA_OFF, span)?;
                let vtable = self.load_ptr_at(obj_ptr, IFACE_VTABLE_OFF, span)?;
                let fn_ptr = self.load_ptr_at(
                    vtable,
                    ((layout.fields.len() + index) as u64) * 8,
                    span,
                )?;
                let fn_ty = self.llvm_method_type(&m.param_tys, &m.ret);
                let mut call_args: Vec<BasicMetadataValueEnum<'ctx>> = vec![data.into()];
                let out_slots = self.prepare_out_args(&mut call_args, &m.ret, span)?;
                let no_defaults: Vec<Option<BodyId>> = vec![None; m.param_tys.len()];
                let gen_args =
                    self.gen_call_args(&m.param_tys, &no_defaults, None, arguments, span)?;
                call_args.extend(gen_args.leaves);
                let call = be(
                    self.builder.build_indirect_call(fn_ty, fn_ptr, &call_args, "icall"),
                    span,
                )?;
                self.release_call_args(&gen_args.releases, span)?;
                self.finish_call(call, out_slots, &m.ret, span)
            }
            Type::Object(_) => {
                let f = self.load_named_field(&obj, method, span)?;
                self.gen_closure_call(f, arguments, span)
            }
            // Phase 11 (gaps A-1/A-3): the char32 toolkit. Other
            // char32 methods (`toString`) keep falling through to
            // the primitive arm below.
            Type::Char32
                if matches!(method, "codePoint" | "isAlphabetic" | "isAlphanumeric") =>
            {
                self.char_method(obj, method, span)
            }
            _ => {
                // Primitive `toString()` and friends.
                if method == "toString" {
                    let text = self.to_string_val(obj, span)?;
                    return Ok(text);
                }
                unsupported(span, &format!("method `.{method}` on this type"))
            }
        }
    }

    /// The `char32` methods (Phase 11, gaps A-1/A-3): `codePoint`
    /// widens the character to its code point value; the two
    /// classification methods ask the runtime's generated Unicode
    /// tables (identical to Rust's `char::is_alphabetic` /
    /// `char::is_alphanumeric` by construction).
    fn char_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let v = self.expect_scalar(&obj, span)?.into_int_value();
        match method {
            "codePoint" => {
                let wide = be(
                    self.builder.build_int_z_extend(v, self.context.i64_type(), "char.cp"),
                    span,
                )?;
                Ok(TVal::plain(Type::Int64, Val::Scalar(wide.into())))
            }
            "isAlphabetic" | "isAlphanumeric" => {
                let name = if method == "isAlphabetic" {
                    "eris_char_is_alphabetic"
                } else {
                    "eris_char_is_alphanumeric"
                };
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
                let r = self
                    .call_runtime(name, Some(i8t), &[i32t], &[v.into()], span)?
                    .unwrap()
                    .into_int_value();
                let b = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        r,
                        self.context.i8_type().const_zero(),
                        "char.class",
                    ),
                    span,
                )?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(b.into())))
            }
            _ => unsupported(span, &format!("method `.{method}` on `char32`")),
        }
    }

    fn string_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let args = self.mir_args(arguments, span)?;
        let (ptr, len) = self.str_bytes(&obj, span)?;
        let arg_bytes = |me: &mut Self, i: usize| -> GResult<(PointerValue<'ctx>, IntValue<'ctx>)> {
            let a = args.get(i).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("missing argument for `.{method}`"),
                span,
            })?;
            me.str_bytes(a, span)
        };
        let result = match method {
            "charAt" => {
                let idx = self.arg_int(&args, 0, method, span)?;
                let obj = self
                    .call_runtime("eris_str_char_at", Some(pt), &[pt, i64t, i64t], &[ptr.into(), len.into(), idx.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                TVal::plain(Type::String, Val::Heap(obj))
            }
            "at" => {
                let idx = self.arg_int(&args, 0, method, span)?;
                let count = self.str_len_chars(&obj, span)?;
                let neg = be(
                    self.builder.build_int_compare(IntPredicate::SLT, idx, self.context.i64_type().const_zero(), "at.neg"),
                    span,
                )?;
                let adjusted = be(
                    self.builder.build_select(neg, be(self.builder.build_int_add(count, idx, "at.adj"), span)?, idx, "at.idx"),
                    span,
                )?;
                let obj = self
                    .call_runtime("eris_str_at", Some(pt), &[pt, i64t, i64t], &[ptr.into(), len.into(), adjusted.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                let present = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        be(self.builder.build_ptr_to_int(obj, self.context.i64_type(), "at.p"), span)?,
                        self.context.i64_type().const_zero(),
                        "at.present",
                    ),
                    span,
                )?;
                // `eris_str_at` returns null when out of bounds, which
                // is exactly the canonical nullable-string shape.
                let _ = present;
                TVal::plain(
                    Type::Nullable(Box::new(Type::String)),
                    Val::Heap(obj),
                )
            }
            "codePointAt" => {
                let idx = self.arg_int(&args, 0, method, span)?;
                let r = self
                    .call_runtime("eris_str_code_point_at", Some(i64t), &[pt, i64t, i64t], &[ptr.into(), len.into(), idx.into()], span)?
                    .unwrap()
                    .into_int_value();
                // The runtime returns -1 for out of range; a real
                // code point is never negative.
                let present = be(
                    self.builder.build_int_compare(
                        IntPredicate::SGE,
                        r,
                        self.context.i64_type().const_zero(),
                        "cpa.present",
                    ),
                    span,
                )?;
                TVal::plain(
                    Type::Nullable(Box::new(Type::Int64)),
                    Val::Nullable { present, inner: Box::new(Val::Scalar(r.into())) },
                )
            }
            "includes" | "startsWith" | "endsWith" => {
                let (ap, al) = arg_bytes(self, 0)?;
                let name = match method {
                    "includes" => "eris_str_includes",
                    "startsWith" => "eris_str_starts_with",
                    _ => "eris_str_ends_with",
                };
                let r = self
                    .call_runtime(name, Some(self.context.i8_type().into()), &[pt, i64t, pt, i64t], &[ptr.into(), len.into(), ap.into(), al.into()], span)?
                    .unwrap()
                    .into_int_value();
                let b = be(
                    self.builder.build_int_compare(IntPredicate::NE, r, self.context.i8_type().const_zero(), "str.pred"),
                    span,
                )?;
                TVal::plain(Type::Bool, Val::Scalar(b.into()))
            }
            "indexOf" => {
                let (ap, al) = arg_bytes(self, 0)?;
                let r = self
                    .call_runtime("eris_str_index_of", Some(i64t), &[pt, i64t, pt, i64t], &[ptr.into(), len.into(), ap.into(), al.into()], span)?
                    .unwrap()
                    .into_int_value();
                TVal::plain(Type::Int64, Val::Scalar(r.into()))
            }
            "slice" => {
                let (start, has_start) = self.optional_arg_int(&args, 0, span)?;
                let (end, has_end) = self.optional_arg_int(&args, 1, span)?;
                let out_ptr = self.entry_alloca(pt, "slice.ptr", span)?;
                let out_len = self.entry_alloca(i64t.into(), "slice.len", span)?;
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                self.call_runtime(
                    "eris_str_slice",
                    None,
                    &[pt, i64t, i64t, i8t, i64t, i8t, pt, pt],
                    &[
                        ptr.into(),
                        len.into(),
                        start.into(),
                        has_start.into(),
                        end.into(),
                        has_end.into(),
                        out_ptr.into(),
                        out_len.into(),
                    ],
                    span,
                )?;
                let p = be(self.builder.build_load(self.ptr_type(), out_ptr, "slice.p"), span)?.into_pointer_value();
                let l = be(self.builder.build_load(i64t, out_len, "slice.l"), span)?.into_int_value();
                TVal::plain(Type::StringView, Val::Str { ptr: p, len: l })
            }
            "split" => {
                let (ap, al) = arg_bytes(self, 0)?;
                let arr = self
                    .call_runtime("eris_str_split", Some(pt), &[pt, i64t, pt, i64t], &[ptr.into(), len.into(), ap.into(), al.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                TVal::plain(Type::Array(Box::new(Type::String)), Val::Heap(arr))
            }
            "replace" | "replaceAll" => {
                let (fp, fl) = arg_bytes(self, 0)?;
                let (tp, tl) = arg_bytes(self, 1)?;
                let name = if method == "replace" { "eris_str_replace" } else { "eris_str_replace_all" };
                let obj = self
                    .call_runtime(
                        name,
                        Some(pt),
                        &[pt, i64t, pt, i64t, pt, i64t],
                        &[ptr.into(), len.into(), fp.into(), fl.into(), tp.into(), tl.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                TVal::plain(Type::String, Val::Heap(obj))
            }
            "trim" => {
                let obj = self
                    .call_runtime("eris_str_trim", Some(pt), &[pt, i64t], &[ptr.into(), len.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                TVal::plain(Type::String, Val::Heap(obj))
            }
            "toLowerCase" | "toUpperCase" => {
                let mode = self.context.i8_type().const_int(if method == "toLowerCase" { 0 } else { 1 }, false);
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                let obj = self
                    .call_runtime("eris_str_case", Some(pt), &[pt, i64t, i8t], &[ptr.into(), len.into(), mode.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                TVal::plain(Type::String, Val::Heap(obj))
            }
            "toString" => {
                let text = self.to_string_val(obj, span)?;
                return Ok(text);
            }
            _ => return unsupported(span, &format!("string method `.{method}`")),
        };
        Ok(self.reg_temp(result))
    }

    fn arg_int(&mut self, args: &[TVal<'ctx>], i: usize, method: &str, span: Span) -> GResult<IntValue<'ctx>> {
        let a = args.get(i).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("missing argument for `.{method}`"),
            span,
        })?;
        let v = self.expect_scalar(a, span)?.into_int_value();
        self.to_i64(v, &a.ty, span)
    }

    /// Optional integer argument (slice): -1 when absent.
    /// An optional integer argument (slice bounds) as (value, has):
    /// `has` is an i8 flag for the runtime's slice functions, which
    /// apply JS defaulting when the bound is absent.
    fn optional_arg_int(
        &mut self,
        args: &[TVal<'ctx>],
        i: usize,
        span: Span,
    ) -> GResult<(IntValue<'ctx>, IntValue<'ctx>)> {
        let i64t = self.context.i64_type();
        let i8t = self.context.i8_type();
        match args.get(i) {
            None => Ok((i64t.const_zero(), i8t.const_zero())),
            Some(a) if a.ty == Type::Null => Ok((i64t.const_zero(), i8t.const_zero())),
            Some(a) => match &a.ty {
                Type::Nullable(_) => {
                    let present = self.nullable_present(a, span)?;
                    let inner = match &a.val {
                        Val::Nullable { inner, .. } => match **inner {
                            Val::Scalar(BasicValueEnum::IntValue(v)) => v,
                            _ => return err(span, "internal: bad optional argument"),
                        },
                        _ => return err(span, "internal: bad optional argument"),
                    };
                    let inner64 = self.to_i64(inner, &Type::Int64, span)?;
                    let value = be(
                        self.builder.build_select(present, inner64, i64t.const_zero(), "opt.arg"),
                        span,
                    )?
                    .into_int_value();
                    let has = be(self.builder.build_int_z_extend(present, i8t, "opt.has"), span)?;
                    Ok((value, has))
                }
                t => {
                    let v = self.expect_scalar(a, span)?.into_int_value();
                    let v = self.to_i64(v, t, span)?;
                    Ok((v, i8t.const_int(1, false)))
                }
            },
        }
    }

    fn array_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
        result_ty: &Type,
    ) -> GResult<TVal<'ctx>> {
        let Type::Array(elem) = obj.ty.clone() else {
            return err(span, "internal: array method on a non-array");
        };
        let elem = *elem;
        let arr = self.expect_heap(&obj, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        match method {
            "push" => {
                let args = self.mir_args(arguments, span)?;
                let value = args.into_iter().next().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "missing argument for `.push`".into(),
                    span,
                })?;
                let value = self.convert(value, &elem, span)?;
                self.consume_temp(&value);
                self.array_push_fast(arr, &elem, &value, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            "pop" => {
                let (size, _) = elem_layout(&elem).unwrap_or((8, 0));
                // Zero the buffer in 8-byte chunks, so allocate the rounded-up
                // size to avoid smashing adjacent stack slots for sub-8-byte
                // elements such as `bool` (1 byte) or `int32` (4 bytes).
                let chunks = (size.max(1) + 7) / 8;
                let alloc_size = chunks * 8;
                let buf = self.entry_alloca_bytes(alloc_size as u32, "pop.buf", span)?;
                for c in 0..chunks {
                    let p = self.gep_dyn(buf, self.context.i64_type().const_int((c * 8) as u64, false), span)?;
                    be(self.builder.build_store(p, i64t.const_zero()), span)?;
                }
                let got = self.array_pop_fast(arr, size, buf, span)?;
                let present = be(
                    self.builder.build_int_compare(IntPredicate::NE, got, self.context.i8_type().const_zero(), "pop.present"),
                    span,
                )?;
                // Ownership of the popped element transfers to the
                // result (no retain). Canonicalise the nullable shape.
                // The result type collapses (`Type::nullable`): when
                // the element is itself nullable, the result is
                // present only when an element was popped AND the
                // element's own tag says present — wrapping the
                // element's nullable value in a second nullable layer
                // would report a stored null as present and scramble
                // the payload.
                let inner = self.load_element(&elem, buf, false, span)?;
                let result_ty = Type::nullable(elem.clone());
                let val = if is_heap_type(&elem)
                    || matches!(&elem, Type::Nullable(t) if is_heap_type(t))
                {
                    // Heap element (or nullable heap element, which
                    // `load_element` already canonicalised to a
                    // possibly-null pointer): an absent pop is null.
                    let p = self.expect_heap(&inner, span)?;
                    let chosen = be(
                        self.builder.build_select(present, p, self.ptr_type().const_null(), "pop.ptr"),
                        span,
                    )?
                    .into_pointer_value();
                    Val::Heap(chosen)
                } else if matches!(elem, Type::Nullable(_)) {
                    let (elem_present, payload) = match inner.val {
                        Val::Nullable { present: p, inner: i } => (p, i),
                        _ => return err(span, "internal: bad nullable pop load"),
                    };
                    let both = be(
                        self.builder.build_and(present, elem_present, "pop.both"),
                        span,
                    )?;
                    Val::Nullable { present: both, inner: payload }
                } else {
                    Val::Nullable { present, inner: Box::new(inner.val) }
                };
                let v = TVal::plain(result_ty, val);
                Ok(self.reg_temp(v))
            }
            "at" => {
                let args = self.mir_args(arguments, span)?;
                let idx = self.arg_int(&args, 0, method, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let neg = be(
                    self.builder.build_int_compare(IntPredicate::SLT, idx, self.context.i64_type().const_zero(), "at.neg"),
                    span,
                )?;
                let adjusted = be(
                    self.builder.build_select(neg, be(self.builder.build_int_add(len, idx, "at.adj"), span)?, idx, "at.idx"),
                    span,
                )?
                .into_int_value();
                let in_lo = be(
                    self.builder.build_int_compare(IntPredicate::SGE, adjusted, self.context.i64_type().const_zero(), "at.lo"),
                    span,
                )?;
                let in_hi = be(
                    self.builder.build_int_compare(IntPredicate::SLT, adjusted, len, "at.hi"),
                    span,
                )?;
                let present = be(self.builder.build_and(in_lo, in_hi, "at.present"), span)?;
                // The element load happens only on the in-bounds path
                // (an out-of-bounds index must never be dereferenced);
                // the two paths merge through result slots. The
                // result type collapses (`Type::nullable`), as in
                // `pop`: a nullable element is already the result
                // shape and must not be wrapped a second time.
                let result_ty = Type::nullable(elem.clone());
                let slots = self.leaf_slots(&result_ty, "at", span)?;
                let some_bb = self.append_block("at.some");
                let none_bb = self.append_block("at.none");
                let end_bb = self.append_block("at.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let elem_ptr = self.array_elem_ptr(arr, adjusted, &elem, span)?;
                let inner = self.load_element(&elem, elem_ptr, false, span)?;
                let wrapped = if is_heap_type(&elem) || matches!(elem, Type::Nullable(_)) {
                    // A nullable element's loaded value is already in
                    // result shape (tag + payload, or a canonical
                    // possibly-null pointer); wrapping it again would
                    // report a stored null as present.
                    inner.val.clone()
                } else {
                    Val::Nullable {
                        present: self.context.bool_type().const_int(1, false),
                        inner: Box::new(inner.val.clone()),
                    }
                };
                self.store_leaves(&slots, &wrapped, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(none_bb);
                let absent = self.zero_val(&result_ty);
                self.store_leaves(&slots, &absent.val, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                let v = self.load_result_slots(&slots, &result_ty, span)?;
                Ok(v)
            }
            "slice" => {
                let args = self.mir_args(arguments, span)?;
                let (start, has_start) = self.optional_arg_int(&args, 0, span)?;
                let (end, has_end) = self.optional_arg_int(&args, 1, span)?;
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                let out = self
                    .call_runtime(
                        "eris_array_slice",
                        Some(pt),
                        &[pt, i64t, i8t, i64t, i8t],
                        &[arr.into(), start.into(), has_start.into(), end.into(), has_end.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let v = TVal::plain(Type::Array(Box::new(elem)), Val::Heap(out));
                Ok(self.reg_temp(v))
            }
            "indexOf" | "includes" => self.array_search(&obj, &elem, method, arguments, span),
            "map" | "filter" | "forEach" | "find" | "findIndex" | "some" | "every"
            | "reduce" | "sort" => {
                self.array_callback_method(obj, &elem, method, arguments, span)
            }
            "join" => self.array_join(&obj, &elem, arguments, span),
            "toString" => {
                // JS renders arrays comma-joined inside brackets in our
                // print helper; `toString` uses the same shape minus
                // brackets via join(",").
                self.array_join(&obj, &elem, arguments, span)
            }
            _ => unsupported(span, &format!("array method `.{method}`")),
        }
    }

    /// The higher-order array methods: index loops that invoke the
    /// callback value once per element. The callback receives each
    /// element borrowed (callee-side sinks retain what they keep, as
    /// for any call); elements a method itself keeps (filter's
    /// output, find's result, reduce's seed) are loaded with a fresh
    /// reference instead.
    fn array_callback_method(
        &mut self,
        obj: TVal<'ctx>,
        elem: &Type,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let elem = elem.clone();
        let arr = self.expect_heap(&obj, span)?;
        let arg_local = |i: usize| -> GResult<LocalId> {
            match arguments.get(i) {
                Some(MirCallArg::Value(id)) => Ok(*id),
                _ => err(span, format!("missing argument for `.{method}`")),
            }
        };
        let i64ty = self.context.i64_type();
        match method {
            "map" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                let Type::Function(_, cb_ret) = cb.ty.clone() else {
                    return err(span, "internal: `map` callback is not a function".to_string());
                };
                let cb_ret = (*cb_ret).clone();
                let result = self.new_array(&cb_ret, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "map", None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, false, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let mapped = self.call_callback(cb, cb_decl, &[elem_val, idx_val], span)?;
                self.array_push_value(result, &cb_ret, &mapped, span)?;
                self.index_loop_step(&lp, span)?;
                let v = TVal::plain(Type::Array(Box::new(cb_ret)), Val::Heap(result));
                Ok(self.reg_temp(v))
            }
            "filter" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                let result = self.new_array(&elem, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "filter", None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, true, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let pred = self.call_callback(cb, cb_decl, &[elem_val.clone(), idx_val], span)?;
                let keep = self.expect_scalar(&pred, span)?.into_int_value();
                let push_bb = self.append_block("filter.keep");
                let skip_bb = self.append_block("filter.skip");
                be(self.builder.build_conditional_branch(keep, push_bb, skip_bb), span)?;
                self.builder.position_at_end(push_bb);
                // The push takes over the loaded reference.
                self.array_push_value(result, &elem, &elem_val, span)?;
                be(self.builder.build_unconditional_branch(lp.incr_bb), span)?;
                self.builder.position_at_end(skip_bb);
                self.release_val(&elem_val, span)?;
                self.index_loop_step(&lp, span)?;
                let v = TVal::plain(Type::Array(Box::new(elem)), Val::Heap(result));
                Ok(self.reg_temp(v))
            }
            "forEach" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "forEach", None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, false, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let result = self.call_callback(cb, cb_decl, &[elem_val, idx_val], span)?;
                // The return value is discarded: release it now if
                // it is a heap temporary (releasing it at the
                // enclosing frame's end would reference a value
                // defined inside the loop body).
                if result.temp.is_some() {
                    self.release_val(&result, span)?;
                    self.consume_temp(&result);
                }
                self.index_loop_step(&lp, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            "find" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                // Collapses (`Type::nullable`), as in `pop`/`at`: a
                // nullable element is already the result shape.
                let result_ty = Type::nullable(elem.clone());
                let slots = self.leaf_slots(&result_ty, "find", span)?;
                let none_bb = self.append_block("find.none");
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "find", Some(none_bb), span)?;
                let mark = self.temps.len();
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, true, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let pred = self.call_callback(cb, cb_decl, &[elem_val.clone(), idx_val], span)?;
                let hit = self.expect_scalar(&pred, span)?.into_int_value();
                let hit_bb = self.append_block("find.hit");
                let miss_bb = self.append_block("find.miss");
                be(self.builder.build_conditional_branch(hit, hit_bb, miss_bb), span)?;
                self.builder.position_at_end(hit_bb);
                // A nullable element's loaded value is already in
                // result shape; `wrap_nullable` would wrap it a
                // second time and report a stored null as present.
                let wrapped = if matches!(elem, Type::Nullable(_)) {
                    elem_val.clone()
                } else {
                    self.wrap_nullable(elem_val.clone(), &result_ty)
                };
                self.store_branch_result(&slots, &result_ty, wrapped, mark, span)?;
                // The slots retained their own reference; drop the
                // reference this load created.
                self.release_val(&elem_val, span)?;
                be(self.builder.build_unconditional_branch(lp.end_bb), span)?;
                self.builder.position_at_end(miss_bb);
                self.release_val(&elem_val, span)?;
                self.index_loop_step(&lp, span)?;
                self.builder.position_at_end(none_bb);
                let absent = self.zero_val(&result_ty);
                self.store_leaves(&slots, &absent.val, span)?;
                be(self.builder.build_unconditional_branch(lp.end_bb), span)?;
                self.builder.position_at_end(lp.end_bb);
                self.load_result_slots_owned(&slots, &result_ty, span)
            }
            "findIndex" | "some" | "every" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                // `findIndex` records the matching index (-1 when
                // none); `some` starts false and stops at the first
                // match; `every` starts true and stops at the first
                // non-match.
                let (slot_ty, init): (BasicTypeEnum<'ctx>, u64) = match method {
                    "findIndex" => (i64ty.into(), u64::MAX),
                    "some" => (self.context.bool_type().into(), 0),
                    _ => (self.context.bool_type().into(), 1),
                };
                let out_slot = self.entry_alloca(slot_ty.into(), "cb.out", span)?;
                let init_val = match slot_ty {
                    BasicTypeEnum::IntType(t) => t.const_int(init, false),
                    _ => self.context.bool_type().const_int(init, false),
                };
                be(self.builder.build_store(out_slot, init_val), span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, method, None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, false, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let pred = self.call_callback(cb, cb_decl, &[elem_val, idx_val], span)?;
                let pred = self.expect_scalar(&pred, span)?.into_int_value();
                let stop = match method {
                    "every" => be(
                        self.builder.build_not(pred, "every.stop"),
                        span,
                    )?,
                    _ => pred,
                };
                let stop_bb = self.append_block("cb.stop");
                let go_bb = self.append_block("cb.go");
                be(self.builder.build_conditional_branch(stop, stop_bb, go_bb), span)?;
                self.builder.position_at_end(stop_bb);
                let recorded: BasicValueEnum<'ctx> = match method {
                    "findIndex" => idx.into(),
                    "some" => self.context.bool_type().const_int(1, false).into(),
                    _ => self.context.bool_type().const_int(0, false).into(),
                };
                be(self.builder.build_store(out_slot, recorded), span)?;
                be(self.builder.build_unconditional_branch(lp.end_bb), span)?;
                self.builder.position_at_end(go_bb);
                self.index_loop_step(&lp, span)?;
                let found = be(self.builder.build_load(slot_ty, out_slot, "cb.found"), span)?;
                match method {
                    "findIndex" => Ok(TVal::plain(Type::Int64, Val::Scalar(found))),
                    _ => Ok(TVal::plain(Type::Bool, Val::Scalar(found))),
                }
            }
            "reduce" => {
                let cb_local = arg_local(0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                // The accumulator lives in a variable slot so the
                // store/load helpers handle its ownership.
                let (acc_var, start) = if arguments.len() > 1 {
                    let init = self.val_of(arg_local(1)?, span)?;
                    let acc_ty = init.ty.clone();
                    let var = self.make_var_slots(&acc_ty, "reduce.acc", span, None)?;
                    let zero = self.zero_val(&acc_ty);
                    self.store_raw(&var, &zero, span)?;
                    self.store_var(&var, init, span)?;
                    (var, 0)
                } else {
                    // No initial value: element 0 is the seed, and
                    // an empty array is a runtime error (as in JS).
                    let var = self.make_var_slots(&elem, "reduce.acc", span, None)?;
                    let zero = self.zero_val(&elem);
                    self.store_raw(&var, &zero, span)?;
                    let empty = be(
                        self.builder.build_int_compare(
                            IntPredicate::EQ,
                            len,
                            i64ty.const_zero(),
                            "reduce.empty",
                        ),
                        span,
                    )?;
                    let ok_bb = self.append_block("reduce.ok");
                    let bad_bb = self.append_block("reduce.bad");
                    be(self.builder.build_conditional_branch(empty, bad_bb, ok_bb), span)?;
                    self.builder.position_at_end(bad_bb);
                    self.call_throw_error(
                        "reduce of an empty array with no initial value",
                        span,
                    )?;
                    self.builder.position_at_end(ok_bb);
                    let first_ptr = self.array_elem_ptr(arr, i64ty.const_zero(), &elem, span)?;
                    let first = self.load_element(&elem, first_ptr, true, span)?;
                    self.store_var(&var, first, span)?;
                    (var, 1)
                };
                let lp = self.begin_index_loop(len, start, "reduce", None, span)?;
                let acc = self.load_var(&acc_var, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, false, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let next = self.call_callback(cb, cb_decl, &[acc, elem_val, idx_val], span)?;
                self.store_var(&acc_var, next, span)?;
                self.index_loop_step(&lp, span)?;
                let result = self.load_var(&acc_var, span)?;
                self.release_var(&acc_var, span)?;
                Ok(result)
            }
            "sort" => self.array_sort(obj, &elem, arguments, span),
            _ => unsupported(span, &format!("array method `.{method}`")),
        }
    }

    /// Three-way comparison of two elements for `sort`: through the
    /// comparator callback when one is given, otherwise by the
    /// element type's natural order. Returns an i64 whose sign is
    /// the ordering (negative = `a` first, positive = `b` first).
    fn sort_compare(
        &mut self,
        comparator: Option<(&TVal<'ctx>, Option<usize>)>,
        elem: &Type,
        a: &TVal<'ctx>,
        b: &TVal<'ctx>,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        let i64ty = self.context.i64_type();
        if let Some((cb, cb_decl)) = comparator {
            let r = self.call_callback(cb.clone(), cb_decl, &[a.clone(), b.clone()], span)?;
            let v = self.expect_scalar(&r, span)?.into_int_value();
            return self.to_i64(v, &r.ty, span);
        }
        let order = |me: &mut Self, gt: IntValue<'ctx>, lt: IntValue<'ctx>| -> GResult<IntValue<'ctx>> {
            let one = i64ty.const_int(1, false);
            let neg = i64ty.const_int(u64::MAX, true);
            let pos = be(
                me.builder.build_select(gt, one, i64ty.const_zero(), "sort.pos"),
                span,
            )?
            .into_int_value();
            Ok(be(me.builder.build_select(lt, neg, pos, "sort.cmp"), span)?.into_int_value())
        };
        match elem {
            t if is_stringy(t) => {
                let c = self.str_compare(a, b, span)?;
                Ok(be(self.builder.build_int_s_extend(c, i64ty, "sort.cmp"), span)?)
            }
            Type::Float32 | Type::Float64 => {
                let x = self.expect_scalar(a, span)?.into_float_value();
                let y = self.expect_scalar(b, span)?.into_float_value();
                let gt = be(
                    self.builder.build_float_compare(FloatPredicate::OGT, x, y, "sort.gt"),
                    span,
                )?;
                let lt = be(
                    self.builder.build_float_compare(FloatPredicate::OLT, x, y, "sort.lt"),
                    span,
                )?;
                order(self, gt, lt)
            }
            _ => {
                let x = self.expect_scalar(a, span)?.into_int_value();
                let y = self.expect_scalar(b, span)?.into_int_value();
                let x = self.to_i64(x, elem, span)?;
                let y = self.to_i64(y, elem, span)?;
                let gt = be(
                    self.builder.build_int_compare(IntPredicate::SGT, x, y, "sort.gt"),
                    span,
                )?;
                let lt = be(
                    self.builder.build_int_compare(IntPredicate::SLT, x, y, "sort.lt"),
                    span,
                )?;
                order(self, gt, lt)
            }
        }
    }

    /// `sort` / `sort(comparator)`: an in-place insertion sort over
    /// the array's element buffer (the methods above snapshot the
    /// length; here the length cannot change because the comparator
    /// receives borrowed elements and the buffer is only moved
    /// within itself). Returns the array itself, as in JS.
    fn array_sort(
        &mut self,
        obj: TVal<'ctx>,
        elem: &Type,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let elem = elem.clone();
        let arr = self.expect_heap(&obj, span)?;
        // Sort is a compound in-place mutation emitted inline, so
        // unlike push/pop it has no runtime entry point to lock in:
        // take the object's own guard for the whole sort (the same
        // `eris_op_lock` pair MIR's GuardObj emits; it locks only
        // when the array is shared, and a comparator that throws is
        // covered by the exception machinery's guard truncation).
        {
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            self.call_runtime("eris_op_lock", None, &[pt], &[arr.into()], span)?;
        }
        let comparator = if arguments.is_empty() {
            None
        } else {
            let cb_local = match arguments.first() {
                Some(MirCallArg::Value(id)) => *id,
                _ => return err(span, "missing argument for `.sort`".to_string()),
            };
            let cb = self.val_of(cb_local, span)?;
            let cb_decl = self.w_local_decl.get(&cb_local).copied();
            Some((cb, cb_decl))
        };
        let i64ty = self.context.i64_type();
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let i_slot = self.entry_alloca(i64ty.into(), "sort.i", span)?;
        be(self.builder.build_store(i_slot, i64ty.const_int(1, false)), span)?;
        let j_slot = self.entry_alloca(i64ty.into(), "sort.j", span)?;
        let outer_cond = self.append_block("sort.cond");
        let outer_body = self.append_block("sort.body");
        let inner_cond = self.append_block("sort.icond");
        let inner_check = self.append_block("sort.icheck");
        let inner_shift = self.append_block("sort.ishift");
        let release_bb = self.append_block("sort.release");
        let place_bb = self.append_block("sort.place");
        let outer_incr = self.append_block("sort.incr");
        let end_bb = self.append_block("sort.end");
        be(self.builder.build_unconditional_branch(outer_cond), span)?;
        self.builder.position_at_end(outer_cond);
        let i = be(self.builder.build_load(i64ty, i_slot, "i"), span)?.into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::SLT, i, len, "sort.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, outer_body, end_bb), span)?;
        self.builder.position_at_end(outer_body);
        // `key` owns a fresh reference to element i; the shifts and
        // the final placement move element references between slots
        // (releasing the duplicate left behind in each slot).
        let key_ptr = self.array_elem_ptr(arr, i, &elem, span)?;
        let key = self.load_element(&elem, key_ptr, true, span)?;
        let j0 = be(self.builder.build_int_sub(i, i64ty.const_int(1, false), "sort.j0"), span)?;
        be(self.builder.build_store(j_slot, j0), span)?;
        be(self.builder.build_unconditional_branch(inner_cond), span)?;
        self.builder.position_at_end(inner_cond);
        let j = be(self.builder.build_load(i64ty, j_slot, "j"), span)?.into_int_value();
        let j_nonneg = be(
            self.builder.build_int_compare(IntPredicate::SGE, j, i64ty.const_zero(), "sort.jnn"),
            span,
        )?;
        be(self.builder.build_conditional_branch(j_nonneg, inner_check, place_bb), span)?;
        self.builder.position_at_end(inner_check);
        let elem_j_ptr = self.array_elem_ptr(arr, j, &elem, span)?;
        let elem_j = self.load_element(&elem, elem_j_ptr, true, span)?;
        let cmp = self.sort_compare(
            comparator.as_ref().map(|(cb, e)| (cb, *e)),
            &elem,
            &elem_j,
            &key,
            span,
        )?;
        let greater = be(
            self.builder.build_int_compare(IntPredicate::SGT, cmp, i64ty.const_zero(), "sort.gt"),
            span,
        )?;
        be(self.builder.build_conditional_branch(greater, inner_shift, release_bb), span)?;
        self.builder.position_at_end(release_bb);
        self.release_val(&elem_j, span)?;
        be(self.builder.build_unconditional_branch(place_bb), span)?;
        self.builder.position_at_end(inner_shift);
        let dest = be(
            self.builder.build_int_add(j, i64ty.const_int(1, false), "sort.dest"),
            span,
        )?;
        let dest_ptr = self.array_elem_ptr(arr, dest, &elem, span)?;
        self.store_element(&elem, dest_ptr, &elem_j, true, span)?;
        let j_prev = be(self.builder.build_int_sub(j, i64ty.const_int(1, false), "sort.jprev"), span)?;
        be(self.builder.build_store(j_slot, j_prev), span)?;
        be(self.builder.build_unconditional_branch(inner_cond), span)?;
        self.builder.position_at_end(place_bb);
        let j = be(self.builder.build_load(i64ty, j_slot, "j"), span)?.into_int_value();
        let dest = be(
            self.builder.build_int_add(j, i64ty.const_int(1, false), "sort.dest"),
            span,
        )?;
        let dest_ptr = self.array_elem_ptr(arr, dest, &elem, span)?;
        self.store_element(&elem, dest_ptr, &key, true, span)?;
        be(self.builder.build_unconditional_branch(outer_incr), span)?;
        self.builder.position_at_end(outer_incr);
        let i = be(self.builder.build_load(i64ty, i_slot, "i"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "sort.next"), span)?;
        be(self.builder.build_store(i_slot, next), span)?;
        be(self.builder.build_unconditional_branch(outer_cond), span)?;
        self.builder.position_at_end(end_bb);
        self.call_runtime("eris_op_unlock", None, &[], &[], span)?;
        Ok(obj)
    }

    fn array_search(
        &mut self,
        obj: &TVal<'ctx>,
        elem: &Type,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let args = self.mir_args(arguments, span)?;
        let needle = args.into_iter().next().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("missing argument for `.{method}`"),
            span,
        })?;
        let needle = self.convert(needle, elem, span)?;
        let arr = self.expect_heap(obj, span)?;
        let i64t = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64t.into(), "search.idx", span)?;
        be(self.builder.build_store(idx_slot, i64t.const_int(u64::MAX, true)), span)?;
        let pos_slot = self.entry_alloca(i64t.into(), "search.pos", span)?;
        be(self.builder.build_store(pos_slot, i64t.const_zero()), span)?;
        let cond_bb = self.append_block("search.cond");
        let body_bb = self.append_block("search.body");
        let end_bb = self.append_block("search.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let pos = be(self.builder.build_load(i64t, pos_slot, "pos"), span)?.into_int_value();
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let has = be(self.builder.build_int_compare(IntPredicate::SLT, pos, len, "search.has"), span)?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let elem_ptr = self.array_elem_ptr(arr, pos, elem, span)?;
        let current = self.load_element(elem, elem_ptr, false, span)?;
        let eq = self.values_equal(&current, &needle, span)?;
        let hit_bb = self.append_block("search.hit");
        let miss_bb = self.append_block("search.miss");
        be(self.builder.build_conditional_branch(eq, hit_bb, miss_bb), span)?;
        self.builder.position_at_end(hit_bb);
        be(self.builder.build_store(idx_slot, pos), span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(miss_bb);
        // `current` was loaded borrowed (no retain): nothing to release.
        let next = be(self.builder.build_int_add(pos, i64t.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(pos_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        let found = be(self.builder.build_load(i64t, idx_slot, "found"), span)?.into_int_value();
        if method == "includes" {
            let b = be(
                self.builder.build_int_compare(IntPredicate::NE, found, i64t.const_int(u64::MAX, true), "includes"),
                span,
            )?;
            return Ok(TVal::plain(Type::Bool, Val::Scalar(b.into())));
        }
        Ok(TVal::plain(Type::Int64, Val::Scalar(found.into())))
    }

    /// Element equality for `indexOf`/`includes`: strings compare by
    /// content, other heap values by identity, scalars by value.
    fn values_equal(&mut self, a: &TVal<'ctx>, b: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        match &a.ty {
            t if is_stringy(t) => self.str_eq(a, b, span),
            t if is_heap_type(t) => {
                let pa = self.expect_heap(a, span)?;
                let pb = self.expect_heap(b, span)?;
                let i64t = self.context.i64_type();
                let ia = be(self.builder.build_ptr_to_int(pa, i64t, "eq.a"), span)?;
                let ib = be(self.builder.build_ptr_to_int(pb, i64t, "eq.b"), span)?;
                Ok(be(self.builder.build_int_compare(IntPredicate::EQ, ia, ib, "eq"), span)?)
            }
            Type::Nullable(_) => self.nullable_equal(a, b, span),
            _ => {
                let va = self.expect_scalar(a, span)?;
                let vb = self.expect_scalar(b, span)?;
                match (va, vb) {
                    (BasicValueEnum::IntValue(x), BasicValueEnum::IntValue(y)) => {
                        Ok(be(self.builder.build_int_compare(IntPredicate::EQ, x, y, "eq"), span)?)
                    }
                    (BasicValueEnum::FloatValue(x), BasicValueEnum::FloatValue(y)) => {
                        Ok(be(
                            self.builder.build_float_compare(FloatPredicate::OEQ, x, y, "eq"),
                            span,
                        )?)
                    }
                    _ => err(span, "internal: bad equality operands"),
                }
            }
        }
    }

    /// Equality for nullable operands: both absent -> equal; one
    /// absent -> unequal; both present -> the inner values compare.
    /// The inner comparison is emitted only on the both-present path,
    /// so absent values' (meaningless) inner bits are never read.
    fn nullable_equal(&mut self, a: &TVal<'ctx>, b: &TVal<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        let pa = self.nullable_present(a, span)?;
        let pb = self.nullable_present(b, span)?;
        let slot = self.entry_alloca(self.context.bool_type().into(), "neq.out", span)?;
        let both = be(self.builder.build_and(pa, pb, "neq.both"), span)?;
        let both_bb = self.append_block("neq.both");
        let else_bb = self.append_block("neq.else");
        let end_bb = self.append_block("neq.end");
        be(self.builder.build_conditional_branch(both, both_bb, else_bb), span)?;
        self.builder.position_at_end(both_bb);
        let ia = self.unwrap_nullable(a.clone(), &unwrap_type(&a.ty));
        let ib = self.unwrap_nullable(b.clone(), &unwrap_type(&b.ty));
        let inner_eq = self.values_equal(&ia, &ib, span)?;
        be(self.builder.build_store(slot, inner_eq), span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(else_bb);
        let same = be(self.builder.build_int_compare(IntPredicate::EQ, pa, pb, "neq.same"), span)?;
        be(self.builder.build_store(slot, same), span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(end_bb);
        Ok(be(self.builder.build_load(self.context.bool_type(), slot, "neq"), span)?.into_int_value())
    }

    /// Append raw bytes to the accumulator string held in `acc_slot`
    /// (the `array_join` general loop). `eris_str_append` consumes
    /// the slot's reference to the old accumulator — growing its
    /// buffer in place while it is uniquely owned, which it is from
    /// the first (fallback) concatenation on, since the slot holds
    /// the only reference — so no separate release of the old
    /// accumulator is emitted, and the accumulated bytes are copied
    /// an amortised-constant number of times rather than once per
    /// element. The appended bytes are borrowed: the caller's value
    /// keeps its own ownership.
    fn str_append_acc(
        &mut self,
        acc_slot: PointerValue<'ctx>,
        ptr: PointerValue<'ctx>,
        len: IntValue<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let acc = be(self.builder.build_load(self.ptr_type(), acc_slot, "acc"), span)?
            .into_pointer_value();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let out = self
            .call_runtime(
                "eris_str_append",
                Some(pt),
                &[pt, pt, i64t],
                &[acc.into(), ptr.into(), len.into()],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        be(self.builder.build_store(acc_slot, out), span)?;
        Ok(())
    }

    fn array_join(
        &mut self,
        obj: &TVal<'ctx>,
        elem: &Type,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let args = self.mir_args(arguments, span)?;
        let sep: TVal<'ctx> = match args.into_iter().next() {
            Some(a) => match &a.ty {
                Type::Nullable(_) => {
                    // `join()` / `join(undefined-ish)`: default separator.
                    let present = self.nullable_present(&a, span)?;
                    let inner = self.unwrap_nullable(a, &Type::String);
                    let (p, l) = self.str_bytes(&inner, span)?;
                    let comma = TVal::plain(Type::String, Val::Heap(self.string_literal(",")));
                    let (dp, dl) = self.str_bytes(&comma, span)?;
                    let cp = be(self.builder.build_select(present, p, dp, "join.sep.p"), span)?.into_pointer_value();
                    let cl = be(self.builder.build_select(present, l, dl, "join.sep.l"), span)?.into_int_value();
                    TVal::plain(Type::StringView, Val::Str { ptr: cp, len: cl })
                }
                _ => {
                    let a = self.convert(a, &Type::StringView, span)?;
                    a
                }
            },
            None => TVal::plain(
                Type::String,
                Val::Heap(self.string_literal(",")),
            ),
        };
        let (sep_ptr, sep_len) = self.str_bytes(&sep, span)?;
        let arr = self.expect_heap(obj, span)?;
        // Fast path: string arrays (plain or nullable elements) are
        // joined by a dedicated runtime helper that sizes the result
        // once and copies each element exactly once. The general
        // loop below remains for element types that need per-element
        // stringification; it accumulates with the owning append, so
        // it also copies each byte a bounded number of times instead
        // of re-copying the whole accumulator once per element.
        if let Some((_, kind)) = elem_layout(elem) {
            if kind == EK_STRING || kind == EK_STRING + EK_NULLABLE {
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let out = self
                    .call_runtime(
                        "eris_array_join",
                        Some(pt),
                        &[pt, pt, i64t],
                        &[arr.into(), sep_ptr.into(), sep_len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let v = TVal::plain(Type::String, Val::Heap(out));
                return Ok(self.reg_temp(v));
            }
        }
        let i64t = self.context.i64_type();
        // Accumulator and index in slots (loops + calls in between).
        let acc_slot = self.entry_alloca(self.ptr_type().into(), "join.acc", span)?;
        let empty = self.string_literal("");
        be(self.builder.build_store(acc_slot, empty), span)?;
        let pos_slot = self.entry_alloca(i64t.into(), "join.pos", span)?;
        be(self.builder.build_store(pos_slot, i64t.const_zero()), span)?;
        let cond_bb = self.append_block("join.cond");
        let body_bb = self.append_block("join.body");
        let sep_bb = self.append_block("join.sep");
        let elem_bb = self.append_block("join.elem");
        let end_bb = self.append_block("join.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let pos = be(self.builder.build_load(i64t, pos_slot, "pos"), span)?.into_int_value();
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let has = be(self.builder.build_int_compare(IntPredicate::SLT, pos, len, "join.has"), span)?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let first = be(
            self.builder.build_int_compare(IntPredicate::EQ, pos, i64t.const_zero(), "join.first"),
            span,
        )?;
        be(self.builder.build_conditional_branch(first, elem_bb, sep_bb), span)?;
        self.builder.position_at_end(sep_bb);
        self.str_append_acc(acc_slot, sep_ptr, sep_len, span)?;
        be(self.builder.build_unconditional_branch(elem_bb), span)?;
        self.builder.position_at_end(elem_bb);
        let elem_ptr = self.array_elem_ptr(arr, pos, elem, span)?;
        let current = self.load_element(elem, elem_ptr, true, span)?;
        let current_borrow = current.clone();
        let text = self.to_string_val(current, span)?;
        let text_borrow = text.clone();
        let (tp, tl) = self.str_bytes(&text, span)?;
        // Join is the one place where a null element renders as the
        // empty string (JS semantics); the general string conversion
        // used above renders it as the text "null". Borrow the empty
        // string's bytes for an absent element instead — the
        // converted text is released below exactly as before.
        let (tp, tl) = if matches!(elem, Type::Nullable(_)) {
            let present = self.nullable_present(&current_borrow, span)?;
            let empty = TVal::plain(Type::String, Val::Heap(self.string_literal("")));
            let (ep, el) = self.str_bytes(&empty, span)?;
            let p = be(self.builder.build_select(present, tp, ep, "join.null.p"), span)?
                .into_pointer_value();
            let l = be(self.builder.build_select(present, tl, el, "join.null.l"), span)?
                .into_int_value();
            (p, l)
        } else {
            (tp, tl)
        };
        self.str_append_acc(acc_slot, tp, tl, span)?;
        // The element's text was only borrowed for the append.
        // Release it now (per iteration, not at statement end): for a
        // plain string element the text *is* the element's retained
        // reference; for a nullable element the text is a fresh string
        // and the element reference is separate.
        self.consume_temp(&text_borrow);
        self.release_val(&text_borrow, span)?;
        if is_heap_owning(elem) && !matches!(elem, Type::String) {
            self.release_val(&current_borrow, span)?;
        }
        let next = be(self.builder.build_int_add(pos, i64t.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(pos_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        let acc = be(self.builder.build_load(self.ptr_type(), acc_slot, "acc"), span)?.into_pointer_value();
        let v = TVal::plain(Type::String, Val::Heap(acc));
        Ok(self.reg_temp(v))
    }

    // ------------------------------------------------------------------
    // `new`
    // ------------------------------------------------------------------

}


fn unwrap_type(ty: &Type) -> Type {
    match ty {
        Type::Nullable(inner) => (**inner).clone(),
        other => other.clone(),
    }
}

// ======================================================================
// Binary / logical / assignment / calls / printing
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// Widen an integer value to i64 (for runtime calls and indexes).
    fn to_i64(&mut self, v: IntValue<'ctx>, ty: &Type, span: Span) -> GResult<IntValue<'ctx>> {
        let i64t = self.context.i64_type();
        match int_width(ty) {
            64 => Ok(v),
            w if w > 64 => be(self.builder.build_int_truncate(v, i64t, "to.i64"), span),
            _ if is_signed_int(ty) => be(self.builder.build_int_s_extend(v, i64t, "to.i64"), span),
            _ => be(self.builder.build_int_z_extend(v, i64t, "to.i64"), span),
        }
    }

    fn checked_int_op(
        &mut self,
        op: &str,
        lhs: IntValue<'ctx>,
        rhs: IntValue<'ctx>,
        ty: &Type,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        if !self.checked {
            let r = match op {
                "sadd" | "uadd" => be(self.builder.build_int_add(lhs, rhs, "add"), span)?,
                "ssub" | "usub" => be(self.builder.build_int_sub(lhs, rhs, "sub"), span)?,
                "smul" | "umul" => be(self.builder.build_int_mul(lhs, rhs, "mul"), span)?,
                _ => unreachable!(),
            };
            return Ok(r);
        }
        let name = format!("llvm.{op}.with.overflow");
        let intrinsic = Intrinsic::find(&name)
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("intrinsic {name} not found"), span })?;
        let int_ty = self.int_type(ty);
        let decl = intrinsic
            .get_declaration(self.module, &[int_ty.into()])
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("intrinsic {name} declaration failed"), span })?;
        let call = be(self.builder.build_call(decl, &[lhs.into(), rhs.into()], "ovf.call"), span)?;
        let agg = call.try_as_basic_value().basic().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "overflow intrinsic returned no value".into(),
            span,
        })?;
        let result = be(self.builder.build_extract_value(agg.into_struct_value(), 0, "ovf.res"), span)?
            .into_int_value();
        let flag = be(self.builder.build_extract_value(agg.into_struct_value(), 1, "ovf.flag"), span)?
            .into_int_value();
        let ok = be(
            self.builder.build_int_compare(IntPredicate::EQ, flag, self.context.bool_type().const_zero(), "ovf.ok"),
            span,
        )?;
        self.panic_unless(ok, |g| g.call_panic("eris_panic_overflow", span), span)?;
        Ok(result)
    }

    fn gen_binary(
        &mut self,
        operator: BinaryOperator,
        l: TVal<'ctx>,
        r: TVal<'ctx>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        // NOTE: operand and result types here come from the generated
        // values themselves (the MIR locals' types), never from
        // span-keyed checker tables.
        use BinaryOperator::*;

        // String concatenation: a string plus any primitive.
        if operator == Add && (is_stringy(&l.ty) || is_stringy(&r.ty)) {
            let ls = self.to_string_val(l, span)?;
            let rs = self.to_string_val(r, span)?;
            return self.str_concat(ls, rs, span);
        }
        // Literal-union equality: a union of string (or bool)
        // literals compares by the active member's value, so unwrap
        // it to the other operand's plain type first. This must run
        // before the string and heap-identity comparisons below.
        let (l, r) = {
            let lt = l.ty.clone();
            let rt = r.ty.clone();
            (
                self.unwrap_literal_union(l, &rt, span)?,
                self.unwrap_literal_union(r, &lt, span)?,
            )
        };
        // String equality and ordering.
        if is_stringy(&l.ty) && is_stringy(&r.ty) {
            return match operator {
                StrictEqual | StrictNotEqual => {
                    let eq = self.str_eq(&l, &r, span)?;
                    let v = if operator == StrictNotEqual {
                        be(self.builder.build_not(eq, "str.ne"), span)?
                    } else {
                        eq
                    };
                    Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                }
                LessThan | LessThanOrEqual | GreaterThan | GreaterThanOrEqual => {
                    let cmp = self.str_compare(&l, &r, span)?;
                    let pred = match operator {
                        LessThan => IntPredicate::SLT,
                        LessThanOrEqual => IntPredicate::SLE,
                        GreaterThan => IntPredicate::SGT,
                        _ => IntPredicate::SGE,
                    };
                    let v = be(
                        self.builder.build_int_compare(pred, cmp, self.context.i32_type().const_zero(), "str.cmp"),
                        span,
                    )?;
                    Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                }
                _ => unsupported(span, "this operator on strings"),
            };
        }
        // Phase 9: raw pointer comparisons and pointer difference.
        {
            let pointerish = |t: &Type| {
                matches!(t, Type::Pointer(_) | Type::CString | Type::Null)
            };
            if (pointerish(&l.ty) || pointerish(&r.ty))
                && (matches!(l.ty, Type::Pointer(_) | Type::CString)
                    || matches!(r.ty, Type::Pointer(_) | Type::CString))
            {
                let as_ptr = |g: &mut Self, v: &TVal<'ctx>| -> GResult<PointerValue<'ctx>> {
                    if v.ty == Type::Null {
                        Ok(g.ptr_type().const_null())
                    } else {
                        g.expect_scalar(v, span).map(|s| s.into_pointer_value())
                    }
                };
                let lp = as_ptr(self, &l)?;
                let rp = as_ptr(self, &r)?;
                let i64t = self.context.i64_type();
                return match operator {
                    StrictEqual | StrictNotEqual => {
                        let li = be(self.builder.build_ptr_to_int(lp, i64t, "p.l"), span)?;
                        let ri = be(self.builder.build_ptr_to_int(rp, i64t, "p.r"), span)?;
                        let pred = if operator == StrictEqual {
                            IntPredicate::EQ
                        } else {
                            IntPredicate::NE
                        };
                        let v = be(self.builder.build_int_compare(pred, li, ri, "p.cmp"), span)?;
                        Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                    }
                    LessThan | LessThanOrEqual | GreaterThan | GreaterThanOrEqual => {
                        let li = be(self.builder.build_ptr_to_int(lp, i64t, "p.l"), span)?;
                        let ri = be(self.builder.build_ptr_to_int(rp, i64t, "p.r"), span)?;
                        let pred = match operator {
                            LessThan => IntPredicate::ULT,
                            LessThanOrEqual => IntPredicate::ULE,
                            GreaterThan => IntPredicate::UGT,
                            _ => IntPredicate::UGE,
                        };
                        let v = be(self.builder.build_int_compare(pred, li, ri, "p.cmp"), span)?;
                        Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                    }
                    Subtract => {
                        let pointee = match &l.ty {
                            Type::Pointer(inner) => (**inner).clone(),
                            Type::CString => Type::UInt8,
                            _ => match &r.ty {
                                Type::Pointer(inner) => (**inner).clone(),
                                _ => Type::UInt8,
                            },
                        };
                        let (size, _) = elem_layout(&pointee).unwrap_or((1, 0));
                        let li = be(self.builder.build_ptr_to_int(lp, i64t, "p.l"), span)?;
                        let ri = be(self.builder.build_ptr_to_int(rp, i64t, "p.r"), span)?;
                        let diff = be(self.builder.build_int_sub(li, ri, "p.diff"), span)?;
                        let v = if size > 1 {
                            be(
                                self.builder.build_int_signed_div(
                                    diff,
                                    i64t.const_int(size, false),
                                    "p.scaled",
                                ),
                                span,
                            )?
                        } else {
                            diff
                        };
                        Ok(TVal::plain(Type::Int64, Val::Scalar(v.into())))
                    }
                    _ => unsupported(span, "this operator on pointers"),
                };
            }
        }
        // Nullable / null equality.
        let l_nullable = matches!(l.ty, Type::Nullable(_)) || l.ty == Type::Null;
        let r_nullable = matches!(r.ty, Type::Nullable(_)) || r.ty == Type::Null;
        if l_nullable || r_nullable {
            return match operator {
                StrictEqual | StrictNotEqual => {
                    let eq = self.nullable_eq_sides(l, r, span)?;
                    let v = if operator == StrictNotEqual {
                        be(self.builder.build_not(eq, "null.ne"), span)?
                    } else {
                        eq
                    };
                    Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                }
                _ => unsupported(span, "this operator on a nullable value"),
            };
        }
        // Heap identity for arrays and errors.
        if is_heap_type(&l.ty) && is_heap_type(&r.ty) && l.ty == r.ty {
            return match operator {
                StrictEqual | StrictNotEqual => {
                    let lp = self.expect_heap(&l, span)?;
                    let rp = self.expect_heap(&r, span)?;
                    let i64t = self.context.i64_type();
                    let li = be(self.builder.build_ptr_to_int(lp, i64t, "id.l"), span)?;
                    let ri = be(self.builder.build_ptr_to_int(rp, i64t, "id.r"), span)?;
                    let pred = if operator == StrictEqual { IntPredicate::EQ } else { IntPredicate::NE };
                    let v = be(self.builder.build_int_compare(pred, li, ri, "id.cmp"), span)?;
                    Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())))
                }
                _ => unsupported(span, "this operator on heap values"),
            };
        }

        match operator {
            Add | Subtract | Multiply | Divide | Remainder | Exponent => {
                let result_ty = if l.ty == r.ty {
                    l.ty.clone()
                } else {
                    promote_numeric(&l.ty, &r.ty)
                        .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                            message: format!("cannot combine `{}` and `{}` arithmetically", l.ty, r.ty),
                            span,
                        })?
                };
                self.gen_arithmetic(operator, l, r, &result_ty, span)
            }
            BitAnd | BitOr | BitXor => {
                if l.ty == Type::Bool && r.ty == Type::Bool {
                    let li = self.expect_int(&l, span)?;
                    let ri = self.expect_int(&r, span)?;
                    let v = match operator {
                        BitAnd => be(self.builder.build_and(li, ri, "and"), span)?,
                        BitOr => be(self.builder.build_or(li, ri, "or"), span)?,
                        _ => be(self.builder.build_xor(li, ri, "xor"), span)?,
                    };
                    return Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())));
                }
                let result_ty = promote_numeric(&l.ty, &r.ty).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: format!("cannot combine `{}` and `{}` bitwise", l.ty, r.ty),
                    span,
                })?;
                let l = self.convert(l, &result_ty, span)?;
                let r = self.convert(r, &result_ty, span)?;
                let li = self.expect_int(&l, span)?;
                let ri = self.expect_int(&r, span)?;
                let v = match operator {
                    BitAnd => be(self.builder.build_and(li, ri, "bitand"), span)?,
                    BitOr => be(self.builder.build_or(li, ri, "bitor"), span)?,
                    _ => be(self.builder.build_xor(li, ri, "bitxor"), span)?,
                };
                Ok(TVal::plain(result_ty, Val::Scalar(v.into())))
            }
            ShiftLeft | ShiftRight | UnsignedShiftRight => {
                let target = l.ty.clone();
                let li = self.expect_int(&l, span)?;
                let ri_raw = self.expect_int(&r, span)?;
                // Guard the shift amount (LLVM shifts by >= the width are
                // poison; Rust panics in debug builds).
                let width = int_width(&target);
                let amount = if int_width(&r.ty) < 64 {
                    be(self.builder.build_int_z_extend(ri_raw, self.context.i64_type(), "shamt"), span)?
                } else if int_width(&r.ty) > 64 {
                    be(self.builder.build_int_truncate(ri_raw, self.context.i64_type(), "shamt"), span)?
                } else if is_signed_int(&r.ty) {
                    be(self.builder.build_int_s_extend(ri_raw, self.context.i64_type(), "shamt"), span)?
                } else {
                    ri_raw
                };
                let too_big = be(
                    self.builder.build_int_compare(IntPredicate::UGE, amount, self.context.i64_type().const_int(width as u64, false), "shamt.big"),
                    span,
                )?;
                // Checked builds panic on an oversized shift amount;
                // release builds mask it (Rust wrapping_shl/shr).
                if self.checked {
                    let ok = be(self.builder.build_not(too_big, "shamt.ok"), span)?;
                    self.panic_unless(ok, |g| g.call_panic_msg("shift amount too large", span), span)?;
                }
                let ri = self.convert(r, &target, span)?;
                let mut ri = self.expect_int(&ri, span)?;
                if !self.checked {
                    let mask = self.int_type(&target).const_int((width - 1) as u64, false);
                    ri = be(self.builder.build_and(ri, mask, "shamt.mask"), span)?;
                }
                let v = match operator {
                    ShiftLeft => be(self.builder.build_left_shift(li, ri, "shl"), span)?,
                    ShiftRight => be(
                        self.builder.build_right_shift(li, ri, is_signed_int(&target), "shr"),
                        span,
                    )?,
                    _ => be(self.builder.build_right_shift(li, ri, false, "ushr"), span)?,
                };
                Ok(TVal::plain(target, Val::Scalar(v.into())))
            }
            StrictEqual | StrictNotEqual | LessThan | LessThanOrEqual | GreaterThan
            | GreaterThanOrEqual => self.gen_comparison(operator, l, r, span),
            InstanceOf | In => unreachable!(),
        }
    }

    /// `===` where at least one side is nullable or `null`.
    fn nullable_eq_sides(
        &mut self,
        l: TVal<'ctx>,
        r: TVal<'ctx>,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        match (&l.ty, &r.ty) {
            (Type::Null, Type::Null) => {
                Ok(self.context.bool_type().const_int(1, false))
            }
            (Type::Null, Type::Nullable(_)) => {
                let present = self.nullable_present(&r, span)?;
                Ok(be(self.builder.build_not(present, "eq.absent"), span)?)
            }
            (Type::Nullable(_), Type::Null) => {
                let present = self.nullable_present(&l, span)?;
                Ok(be(self.builder.build_not(present, "eq.absent"), span)?)
            }
            (Type::Null, t) | (t, Type::Null) if is_heap_owning(t) => {
                // A non-nullable heap value is never null.
                Ok(self.context.bool_type().const_zero())
            }
            (Type::Nullable(_), Type::Nullable(_)) => self.nullable_equal(&l, &r, span),
            (Type::Nullable(inner), _) => {
                let wrapped = self.wrap_nullable(r, &Type::Nullable(Box::new((**inner).clone())));
                self.nullable_equal(&l, &wrapped, span)
            }
            (_, Type::Nullable(inner)) => {
                let wrapped = self.wrap_nullable(l, &Type::Nullable(Box::new((**inner).clone())));
                self.nullable_equal(&wrapped, &r, span)
            }
            _ => err(span, format!("cannot compare `{}` with `{}`", l.ty, r.ty)),
        }
    }

    fn gen_arithmetic(
        &mut self,
        operator: BinaryOperator,
        l: TVal<'ctx>,
        r: TVal<'ctx>,
        result_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use BinaryOperator::*;
        if is_float(result_ty) {
            let l = self.convert(l, result_ty, span)?;
            let r = self.convert(r, result_ty, span)?;
            let lf = self.expect_scalar(&l, span)?.into_float_value();
            let rf = self.expect_scalar(&r, span)?.into_float_value();
            let v = match operator {
                Add => be(self.builder.build_float_add(lf, rf, "fadd"), span)?.into(),
                Subtract => be(self.builder.build_float_sub(lf, rf, "fsub"), span)?.into(),
                Multiply => be(self.builder.build_float_mul(lf, rf, "fmul"), span)?.into(),
                Divide => be(self.builder.build_float_div(lf, rf, "fdiv"), span)?.into(),
                Remainder => be(self.builder.build_float_rem(lf, rf, "frem"), span)?.into(),
                Exponent => {
                    let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
                    let lf64 = if result_ty == &Type::Float32 {
                        be(self.builder.build_float_ext(lf, self.context.f64_type(), "ext"), span)?
                    } else {
                        lf
                    };
                    let rf64 = if result_ty == &Type::Float32 {
                        be(self.builder.build_float_ext(rf, self.context.f64_type(), "ext"), span)?
                    } else {
                        rf
                    };
                    let p = self
                        .call_runtime("eris_pow_f64", Some(f64t), &[f64t, f64t], &[lf64.into(), rf64.into()], span)?
                        .unwrap()
                        .into_float_value();
                    if result_ty == &Type::Float32 {
                        be(self.builder.build_float_trunc(p, self.context.f32_type(), "trunc"), span)?.into()
                    } else {
                        p.into()
                    }
                }
                _ => unreachable!(),
            };
            return Ok(TVal::plain(result_ty.clone(), Val::Scalar(v)));
        }
        // Integer arithmetic in the promoted result type.
        let ty = result_ty.clone();
        let l = self.convert(l, &ty, span)?;
        let r = self.convert(r, &ty, span)?;
        let li = self.expect_int(&l, span)?;
        let ri = self.expect_int(&r, span)?;
        let signed = is_signed_int(&ty);
        let v = match operator {
            Add => {
                if self.checked {
                    self.checked_int_op(if signed { "sadd" } else { "uadd" }, li, ri, &ty, span)?
                } else {
                    be(self.builder.build_int_add(li, ri, "add"), span)?
                }
            }
            Subtract => {
                if self.checked {
                    self.checked_int_op(if signed { "ssub" } else { "usub" }, li, ri, &ty, span)?
                } else {
                    be(self.builder.build_int_sub(li, ri, "sub"), span)?
                }
            }
            Multiply => {
                if self.checked {
                    self.checked_int_op(if signed { "smul" } else { "umul" }, li, ri, &ty, span)?
                } else {
                    be(self.builder.build_int_mul(li, ri, "mul"), span)?
                }
            }
            Divide | Remainder => {
                // Division by zero panics in BOTH build modes (Rust
                // semantics); only overflow behaviour is mode-linked.
                let zero = self.int_type(&ty).const_zero();
                let is_zero = be(
                    self.builder.build_int_compare(IntPredicate::EQ, ri, zero, "div.zero"),
                    span,
                )?;
                let not_zero = be(self.builder.build_not(is_zero, "div.nz"), span)?;
                self.panic_unless(not_zero, |g| g.call_panic("eris_panic_div_zero", span), span)?;
                // MIN / -1 overflows (and traps in hardware): panic
                // in checked builds; in release builds divide by a
                // substituted 1 and select the wrapped result
                // (MIN for `/`, 0 for `%`).
                let mut divisor = ri;
                let mut ovf: Option<IntValue<'ctx>> = None;
                if signed {
                    let min = self.int_type(&ty).const_int(int_min_bits(&ty), true);
                    let neg_one = self.int_type(&ty).const_all_ones();
                    let is_min = be(
                        self.builder.build_int_compare(IntPredicate::EQ, li, min, "div.min"),
                        span,
                    )?;
                    let is_neg_one = be(
                        self.builder.build_int_compare(IntPredicate::EQ, ri, neg_one, "div.neg1"),
                        span,
                    )?;
                    let both = be(self.builder.build_and(is_min, is_neg_one, "div.ovf"), span)?;
                    if self.checked {
                        let ok = be(self.builder.build_not(both, "div.ok"), span)?;
                        self.panic_unless(ok, |g| g.call_panic("eris_panic_overflow", span), span)?;
                    } else {
                        let one = self.int_type(&ty).const_int(1, false);
                        divisor = be(
                            self.builder.build_select(both, one, ri, "div.safe"),
                            span,
                        )?
                        .into_int_value();
                        ovf = Some(both);
                    }
                }
                let raw = if operator == Divide {
                    if signed {
                        be(self.builder.build_int_signed_div(li, divisor, "sdiv"), span)?
                    } else {
                        be(self.builder.build_int_unsigned_div(li, divisor, "udiv"), span)?
                    }
                } else if signed {
                    be(self.builder.build_int_signed_rem(li, divisor, "srem"), span)?
                } else {
                    be(self.builder.build_int_unsigned_rem(li, divisor, "urem"), span)?
                };
                match ovf {
                    Some(both) => {
                        let wrapped = if operator == Divide {
                            self.int_type(&ty).const_int(int_min_bits(&ty), true)
                        } else {
                            self.int_type(&ty).const_zero()
                        };
                        be(self.builder.build_select(both, wrapped, raw, "div.wrap"), span)?
                            .into_int_value()
                    }
                    None => raw,
                }
            }
            Exponent => self.gen_int_pow(li, ri, &ty, span)?,
            _ => unreachable!(),
        };
        Ok(TVal::plain(ty, Val::Scalar(v.into())))
    }

    /// Integer `**` by squaring, with checked multiplications. A negative
    /// exponent on an integer base panics (Rust's `pow` takes an unsigned
    /// exponent; JS would silently produce a fraction).
    fn gen_int_pow(
        &mut self,
        base: IntValue<'ctx>,
        exp: IntValue<'ctx>,
        ty: &Type,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        let int_ty = self.int_type(ty);
        let cnt0 = if is_signed_int(ty) {
            let neg = be(
                self.builder.build_int_compare(IntPredicate::SLT, exp, int_ty.const_zero(), "pow.neg"),
                span,
            )?;
            let ok = be(self.builder.build_not(neg, "pow.ok"), span)?;
            self.panic_unless(ok, |g| g.call_panic_msg("negative exponent", span), span)?;
            exp
        } else {
            exp
        };
        let acc_slot = self.entry_alloca(int_ty.into(), "pow.acc", span)?;
        let base_slot = self.entry_alloca(int_ty.into(), "pow.base", span)?;
        let cnt_slot = self.entry_alloca(int_ty.into(), "pow.cnt", span)?;
        be(self.builder.build_store(acc_slot, int_ty.const_int(1, false)), span)?;
        be(self.builder.build_store(base_slot, base), span)?;
        be(self.builder.build_store(cnt_slot, cnt0), span)?;

        let loop_bb = self.append_block("pow.loop");
        let body_bb = self.append_block("pow.body");
        let odd_bb = self.append_block("pow.odd");
        let square_bb = self.append_block("pow.square");
        let after_square_bb = self.append_block("pow.after");
        let done_bb = self.append_block("pow.done");
        be(self.builder.build_unconditional_branch(loop_bb), span)?;
        self.builder.position_at_end(loop_bb);
        let cnt = be(self.builder.build_load(int_ty, cnt_slot, "pow.cntv"), span)?.into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::NE, cnt, int_ty.const_zero(), "pow.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, body_bb, done_bb), span)?;
        self.builder.position_at_end(body_bb);
        let bit = be(
            self.builder.build_and(cnt, int_ty.const_int(1, false), "pow.bit"),
            span,
        )?;
        let is_odd = be(
            self.builder.build_int_compare(IntPredicate::NE, bit, int_ty.const_zero(), "pow.isodd"),
            span,
        )?;
        be(self.builder.build_conditional_branch(is_odd, odd_bb, square_bb), span)?;
        self.builder.position_at_end(odd_bb);
        let acc = be(self.builder.build_load(int_ty, acc_slot, "pow.accv"), span)?.into_int_value();
        let bv = be(self.builder.build_load(int_ty, base_slot, "pow.basev"), span)?.into_int_value();
        let new_acc = if self.checked {
            self.checked_int_op(if is_signed_int(ty) { "smul" } else { "umul" }, acc, bv, ty, span)?
        } else {
            be(self.builder.build_int_mul(acc, bv, "pow.mul"), span)?
        };
        be(self.builder.build_store(acc_slot, new_acc), span)?;
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(square_bb), span)?;
        }
        self.builder.position_at_end(square_bb);
        let cnt2 = be(self.builder.build_right_shift(cnt, int_ty.const_int(1, false), false, "pow.half"), span)?;
        be(self.builder.build_store(cnt_slot, cnt2), span)?;
        let more = be(
            self.builder.build_int_compare(IntPredicate::NE, cnt2, int_ty.const_zero(), "pow.more"),
            span,
        )?;
        be(self.builder.build_conditional_branch(more, after_square_bb, loop_bb), span)?;
        self.builder.position_at_end(after_square_bb);
        let bv2 = be(self.builder.build_load(int_ty, base_slot, "pow.basev2"), span)?.into_int_value();
        let new_base = if self.checked {
            self.checked_int_op(if is_signed_int(ty) { "smul" } else { "umul" }, bv2, bv2, ty, span)?
        } else {
            be(self.builder.build_int_mul(bv2, bv2, "pow.sq"), span)?
        };
        be(self.builder.build_store(base_slot, new_base), span)?;
        be(self.builder.build_unconditional_branch(loop_bb), span)?;
        self.builder.position_at_end(done_bb);
        let result = be(self.builder.build_load(int_ty, acc_slot, "pow.res"), span)?.into_int_value();
        Ok(result)
    }

    fn gen_comparison(
        &mut self,
        operator: BinaryOperator,
        l: TVal<'ctx>,
        r: TVal<'ctx>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use BinaryOperator::*;
        if is_numeric(&l.ty) && is_numeric(&r.ty) {
            let common = if l.ty == r.ty {
                l.ty.clone()
            } else {
                promote_numeric(&l.ty, &r.ty).unwrap_or(Type::Float64)
            };
            let l = self.convert(l, &common, span)?;
            let r = self.convert(r, &common, span)?;
            let v = if is_float(&common) {
                let lf = self.expect_scalar(&l, span)?.into_float_value();
                let rf = self.expect_scalar(&r, span)?.into_float_value();
                let pred = match operator {
                    StrictEqual => FloatPredicate::OEQ,
                    StrictNotEqual => FloatPredicate::ONE,
                    LessThan => FloatPredicate::OLT,
                    LessThanOrEqual => FloatPredicate::OLE,
                    GreaterThan => FloatPredicate::OGT,
                    _ => FloatPredicate::OGE,
                };
                be(self.builder.build_float_compare(pred, lf, rf, "fcmp"), span)?
            } else {
                let li = self.expect_int(&l, span)?;
                let ri = self.expect_int(&r, span)?;
                let signed = is_signed_int(&common);
                let pred = match operator {
                    StrictEqual => IntPredicate::EQ,
                    StrictNotEqual => IntPredicate::NE,
                    LessThan => if signed { IntPredicate::SLT } else { IntPredicate::ULT },
                    LessThanOrEqual => if signed { IntPredicate::SLE } else { IntPredicate::ULE },
                    GreaterThan => if signed { IntPredicate::SGT } else { IntPredicate::UGT },
                    _ => if signed { IntPredicate::SGE } else { IntPredicate::UGE },
                };
                be(self.builder.build_int_compare(pred, li, ri, "icmp"), span)?
            };
            return Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())));
        }
        if l.ty == Type::Bool && r.ty == Type::Bool {
            let li = self.expect_int(&l, span)?;
            let ri = self.expect_int(&r, span)?;
            let pred = match operator {
                StrictEqual => IntPredicate::EQ,
                StrictNotEqual => IntPredicate::NE,
                _ => return unsupported(span, "ordering comparisons on booleans"),
            };
            let v = be(self.builder.build_int_compare(pred, li, ri, "bcmp"), span)?;
            return Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())));
        }
        if l.ty == Type::Char32 && r.ty == Type::Char32 {
            let li = self.expect_int(&l, span)?;
            let ri = self.expect_int(&r, span)?;
            let pred = match operator {
                StrictEqual => IntPredicate::EQ,
                StrictNotEqual => IntPredicate::NE,
                LessThan => IntPredicate::ULT,
                LessThanOrEqual => IntPredicate::ULE,
                GreaterThan => IntPredicate::UGT,
                _ => IntPredicate::UGE,
            };
            let v = be(self.builder.build_int_compare(pred, li, ri, "ccmp"), span)?;
            return Ok(TVal::plain(Type::Bool, Val::Scalar(v.into())));
        }
        unsupported(span, &format!("comparison between `{}` and `{}`", l.ty, r.ty))
    }


    // ------------------------------------------------------------------
    // Assignment
    // ------------------------------------------------------------------

    /// The compound-assignment core shared by variable and array-element
    /// targets: `cur <binop> v` in the target's type.
    fn compound_apply(
        &mut self,
        operator: AssignmentOperator,
        cur: TVal<'ctx>,
        v: TVal<'ctx>,
        target_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use AssignmentOperator::*;
        let binop = match operator {
            AddAssign => BinaryOperator::Add,
            SubtractAssign => BinaryOperator::Subtract,
            MultiplyAssign => BinaryOperator::Multiply,
            DivideAssign => BinaryOperator::Divide,
            RemainderAssign => BinaryOperator::Remainder,
            ExponentAssign => BinaryOperator::Exponent,
            BitAndAssign => BinaryOperator::BitAnd,
            BitOrAssign => BinaryOperator::BitOr,
            BitXorAssign => BinaryOperator::BitXor,
            ShiftLeftAssign => BinaryOperator::ShiftLeft,
            ShiftRightAssign => BinaryOperator::ShiftRight,
            UnsignedShiftRightAssign => BinaryOperator::UnsignedShiftRight,
            _ => return err(span, "internal: not a compound assignment"),
        };
        match binop {
            BinaryOperator::BitAnd | BinaryOperator::BitOr | BinaryOperator::BitXor => {
                if cur.ty == Type::Bool && v.ty == Type::Bool {
                    let li = self.expect_int(&cur, span)?;
                    let ri = self.expect_int(&v, span)?;
                    let out = match binop {
                        BinaryOperator::BitAnd => be(self.builder.build_and(li, ri, "and"), span)?,
                        BinaryOperator::BitOr => be(self.builder.build_or(li, ri, "or"), span)?,
                        _ => be(self.builder.build_xor(li, ri, "xor"), span)?,
                    };
                    return Ok(TVal::plain(target_ty.clone(), Val::Scalar(out.into())));
                }
                let l = self.convert(cur, target_ty, span)?;
                let r = self.convert(v, target_ty, span)?;
                let li = self.expect_int(&l, span)?;
                let ri = self.expect_int(&r, span)?;
                let out = match binop {
                    BinaryOperator::BitAnd => be(self.builder.build_and(li, ri, "bitand"), span)?,
                    BinaryOperator::BitOr => be(self.builder.build_or(li, ri, "bitor"), span)?,
                    _ => be(self.builder.build_xor(li, ri, "bitxor"), span)?,
                };
                Ok(TVal::plain(target_ty.clone(), Val::Scalar(out.into())))
            }
            BinaryOperator::ShiftLeft
            | BinaryOperator::ShiftRight
            | BinaryOperator::UnsignedShiftRight => {
                let li = self.expect_int(&cur, span)?;
                let ri = self.expect_int(&v, span)?;
                let amount = if int_width(&v.ty) < 64 {
                    be(self.builder.build_int_z_extend(ri, self.context.i64_type(), "shamt"), span)?
                } else if int_width(&v.ty) > 64 {
                    be(self.builder.build_int_truncate(ri, self.context.i64_type(), "shamt"), span)?
                } else if is_signed_int(&v.ty) {
                    be(self.builder.build_int_s_extend(ri, self.context.i64_type(), "shamt"), span)?
                } else {
                    ri
                };
                let too_big = be(
                    self.builder.build_int_compare(
                        IntPredicate::UGE,
                        amount,
                        self.context.i64_type().const_int(int_width(target_ty) as u64, false),
                        "shamt.big",
                    ),
                    span,
                )?;
                if self.checked {
                    let ok = be(self.builder.build_not(too_big, "shamt.ok"), span)?;
                    self.panic_unless(ok, |g| g.call_panic_msg("shift amount too large", span), span)?;
                }
                let ri2 = self.convert(v, target_ty, span)?;
                let mut ri2 = self.expect_int(&ri2, span)?;
                if !self.checked {
                    let mask = self
                        .int_type(target_ty)
                        .const_int((int_width(target_ty) - 1) as u64, false);
                    ri2 = be(self.builder.build_and(ri2, mask, "shamt.mask"), span)?;
                }
                let out = match binop {
                    BinaryOperator::ShiftLeft => be(self.builder.build_left_shift(li, ri2, "shl"), span)?,
                    BinaryOperator::ShiftRight => be(
                        self.builder.build_right_shift(li, ri2, is_signed_int(target_ty), "shr"),
                        span,
                    )?,
                    _ => be(self.builder.build_right_shift(li, ri2, false, "ushr"), span)?,
                };
                Ok(TVal::plain(target_ty.clone(), Val::Scalar(out.into())))
            }
            _ => self.gen_arithmetic(binop, cur, v, target_ty, span),
        }
    }



    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------


    fn to_f64(&mut self, value: TVal<'ctx>, span: Span) -> GResult<FloatValue<'ctx>> {
        let Val::Scalar(v) = value.val else {
            return err(span, format!("internal: `Math` argument is not numeric: `{}`", value.ty));
        };
        if v.is_float_value() {
            let f = v.into_float_value();
            if value.ty == Type::Float32 {
                return Ok(be(
                    self.builder.build_float_ext(f, self.context.f64_type(), "math.fext"),
                    span,
                )?);
            }
            return Ok(f);
        }
        let i = v.into_int_value();
        if is_signed_int(&value.ty) || value.ty == Type::Char32 {
            Ok(be(
                self.builder.build_signed_int_to_float(i, self.context.f64_type(), "math.itof"),
                span,
            )?)
        } else {
            Ok(be(
                self.builder.build_unsigned_int_to_float(i, self.context.f64_type(), "math.uitof"),
                span,
            )?)
        }
    }

    /// Call a unary f64 LLVM intrinsic (llvm.floor and friends).
    fn intrinsic_f64(
        &mut self,
        name: &str,
        x: FloatValue<'ctx>,
        span: Span,
    ) -> GResult<FloatValue<'ctx>> {
        let intrinsic = Intrinsic::find(name).ok_or_else(|| CodegenError {
            code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("intrinsic {name} not found"), span,
        })?;
        let f64t = self.context.f64_type();
        let decl = intrinsic.get_declaration(self.module, &[f64t.into()]).ok_or_else(|| {
            CodegenError {
                code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("intrinsic {name} declaration failed"), span,
            }
        })?;
        let call = be(self.builder.build_call(decl, &[x.into()], "math.call"), span)?;
        Ok(call
            .try_as_basic_value()
            .basic()
            .ok_or_else(|| CodegenError {
                code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("intrinsic {name} returned no value"), span,
            })?
            .into_float_value())
    }

    /// `Math.*` (Phase 7): everything returns f64, as in JS. The
    /// single-instruction functions use LLVM intrinsics; round/sign/
    /// max/min (whose JS semantics differ from the raw instructions)
    /// and random go through the runtime; the remaining
    /// transcendental functions call libm directly.
    fn gen_math_call(
        &mut self,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
        let mut args: Vec<FloatValue<'ctx>> = Vec::new();
        for arg in arguments {
            let MirCallArg::Value(id) = arg else {
                return unsupported(span, "spread arguments to `Math`");
            };
            let v = self.val_of(*id, span)?;
            args.push(self.to_f64(v, span)?);
        }
        let unary_rt = |g: &mut Self, name: &str, x: FloatValue<'ctx>| -> GResult<FloatValue<'ctx>> {
            Ok(g.call_runtime(name, Some(f64t), &[f64t], &[x.into()], span)?
                .unwrap()
                .into_float_value())
        };
        let result = match method {
            "random" => self
                .call_runtime("eris_math_random", Some(f64t), &[], &[], span)?
                .unwrap()
                .into_float_value(),
            "floor" => self.intrinsic_f64("llvm.floor", args[0], span)?,
            "ceil" => self.intrinsic_f64("llvm.ceil", args[0], span)?,
            "trunc" => self.intrinsic_f64("llvm.trunc", args[0], span)?,
            "abs" => self.intrinsic_f64("llvm.fabs", args[0], span)?,
            "sqrt" => self.intrinsic_f64("llvm.sqrt", args[0], span)?,
            "round" => unary_rt(self, "eris_math_round", args[0])?,
            "sign" => unary_rt(self, "eris_math_sign", args[0])?,
            "pow" => self
                .call_runtime(
                    "eris_pow_f64",
                    Some(f64t),
                    &[f64t, f64t],
                    &[args[0].into(), args[1].into()],
                    span,
                )?
                .unwrap()
                .into_float_value(),
            "max" | "min" => {
                let name = if method == "max" { "eris_math_max" } else { "eris_math_min" };
                let mut acc = args[0];
                for arg in &args[1..] {
                    acc = self
                        .call_runtime(
                            name,
                            Some(f64t),
                            &[f64t, f64t],
                            &[acc.into(), (*arg).into()],
                            span,
                        )?
                        .unwrap()
                        .into_float_value();
                }
                acc
            }
            "exp" | "log" | "log2" | "log10" | "sin" | "cos" | "tan" | "asin"
            | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "cbrt" => {
                unary_rt(self, method, args[0])?
            }
            "atan2" | "hypot" => self
                .call_runtime(
                    method,
                    Some(f64t),
                    &[f64t, f64t],
                    &[args[0].into(), args[1].into()],
                    span,
                )?
                .unwrap()
                .into_float_value(),
            _ => return unsupported(span, &format!("`Math.{method}`")),
        };
        Ok(TVal::plain(Type::Float64, Val::Scalar(result.into())))
    }

    /// The `String` builtin namespace (Phase 11, gap A-1): today
    /// only `fromCodePoint`, which the runtime validates (an
    /// invalid code point throws a catchable `Error` there).
    fn gen_string_call(
        &mut self,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        match method {
            "fromCodePoint" => {
                if arguments.len() != 1 {
                    return err(span, "`String.fromCodePoint` takes exactly one argument");
                }
                let MirCallArg::Value(id) = &arguments[0] else {
                    return unsupported(span, "spread arguments to `String`");
                };
                let v = self.val_of(*id, span)?;
                let raw = self.expect_scalar(&v, span)?.into_int_value();
                let cp = self.to_i64(raw, &v.ty, span)?;
                let obj = self
                    .call_runtime(
                        "eris_str_from_code_point",
                        Some(pt),
                        &[i64t],
                        &[cp.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(obj))))
            }
            _ => unsupported(span, &format!("`String.{method}`")),
        }
    }

    /// The global `parseInt` / `parseFloat` (checker-builtin): JS
    /// prefix parsing, `null` when there is no valid prefix. The
    /// runtime writes through an out slot and reports presence.
    fn gen_parse_call(
        &mut self,
        name: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        if arguments.len() != 1 {
            return err(span, format!("`{name}` takes exactly one argument"));
        }
        let MirCallArg::Value(arg_id) = &arguments[0] else {
            return unsupported(span, "spread arguments");
        };
        let text = self.val_of(*arg_id, span)?;
        let (ptr, len) = self.str_bytes(&text, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        if name == "parseInt" {
            let out = self.entry_alloca(i64t, "parse.out", span)?;
            let present = self
                .call_runtime(
                    "eris_parse_int",
                    Some(i64t),
                    &[pt, i64t, pt],
                    &[ptr.into(), len.into(), out.into()],
                    span,
                )?
                .unwrap()
                .into_int_value();
            let present = be(
                self.builder.build_int_compare(
                    IntPredicate::NE,
                    present,
                    self.context.i64_type().const_zero(),
                    "parse.present",
                ),
                span,
            )?;
            let value = be(self.builder.build_load(self.context.i64_type(), out, "parse.value"), span)?;
            Ok(TVal::plain(
                Type::nullable(Type::Int64),
                Val::Nullable { present, inner: Box::new(Val::Scalar(value)) },
            ))
        } else {
            let f64t = self.context.f64_type();
            let out = self.entry_alloca(f64t.into(), "parse.out", span)?;
            let present = self
                .call_runtime(
                    "eris_parse_float",
                    Some(i64t),
                    &[pt, i64t, pt],
                    &[ptr.into(), len.into(), out.into()],
                    span,
                )?
                .unwrap()
                .into_int_value();
            let present = be(
                self.builder.build_int_compare(
                    IntPredicate::NE,
                    present,
                    self.context.i64_type().const_zero(),
                    "parse.present",
                ),
                span,
            )?;
            let value = be(self.builder.build_load(f64t, out, "parse.value"), span)?;
            Ok(TVal::plain(
                Type::nullable(Type::Float64),
                Val::Nullable { present, inner: Box::new(Val::Scalar(value)) },
            ))
        }
    }

    // ------------------------------------------------------------------
    // JSON (Phase 7): parse into / stringify from the runtime DOM
    // ------------------------------------------------------------------

    fn json_kind(&mut self, node: PointerValue<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        Ok(self
            .call_runtime("eris_json_kind", Some(i64t), &[pt], &[node.into()], span)?
            .unwrap()
            .into_int_value())
    }

    /// Throw the runtime's JSON type-mismatch error for `node`
    /// (never returns at runtime; the block is terminated here).
    fn json_fail(&mut self, node: PointerValue<'ctx>, expected: &str, span: Span) -> GResult<()> {
        let (ptr, len) = self.string_literal_bytes(expected);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f = self.runtime_fn("eris_json_fail", None, &[pt, pt, i64t]);
        be(
            self.builder.build_call(f, &[node.into(), ptr.into(), len.into()], ""),
            span,
        )?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    /// Branch to a fresh block when `cond` holds; otherwise throw
    /// the JSON mismatch error for `node`.
    fn json_unless(
        &mut self,
        cond: IntValue<'ctx>,
        node: PointerValue<'ctx>,
        expected: &str,
        span: Span,
    ) -> GResult<()> {
        let ok_bb = self.append_block("json.ok");
        let fail_bb = self.append_block("json.bad");
        be(self.builder.build_conditional_branch(cond, ok_bb, fail_bb), span)?;
        self.builder.position_at_end(fail_bb);
        self.json_fail(node, expected, span)?;
        self.builder.position_at_end(ok_bb);
        Ok(())
    }

    fn gen_json_call(
        &mut self,
        method: &str,
        arguments: &[MirCallArg],
        target: Option<&Type>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        match method {
            "parse" => {
                let Some(target) = target.cloned() else {
                    return err(span, "`JSON.parse<T>` takes one type argument and one string argument");
                };
                if arguments.len() != 1 {
                    return err(span, "`JSON.parse<T>` takes one type argument and one string argument");
                }
                self.check_supported_type(&target, span)?;
                let MirCallArg::Value(text_id) = &arguments[0] else {
                    return unsupported(span, "spread arguments to `JSON.parse`");
                };
                let text = self.val_of(*text_id, span)?;
                let (ptr, len) = self.str_bytes(&text, span)?;
                let root = self
                    .call_runtime(
                        "eris_json_parse",
                        Some(pt),
                        &[pt, i64t],
                        &[ptr.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let mut result = self.json_from_dom(root, &target, span)?;
                self.call_release(root, span)?;
                if result.temp.is_none() && is_heap_owning(&result.ty) {
                    self.register_temp(&mut result);
                }
                Ok(result)
            }
            "stringify" => {
                if arguments.len() != 1 {
                    return err(span, "`JSON.stringify` takes exactly one argument");
                }
                let MirCallArg::Value(value_id) = &arguments[0] else {
                    return unsupported(span, "spread arguments to `JSON.stringify`");
                };
                let value = self.val_of(*value_id, span)?;
                let root = self.json_to_dom(&value, span)?;
                let s = self
                    .call_runtime("eris_json_stringify", Some(pt), &[pt], &[root.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                self.call_release(root, span)?;
                Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(s))))
            }
            _ => unsupported(span, &format!("`JSON.{method}`")),
        }
    }

    /// Convert a DOM node (borrowed) into a value of type `ty`. DOM
    /// children obtained through the accessors are owned by this
    /// conversion and released once converted; the produced value
    /// follows the usual ownership rules (an owned reference or a
    /// registered temporary).
    fn json_from_dom(
        &mut self,
        node: PointerValue<'ctx>,
        ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        match ty {
            Type::Nullable(inner) => {
                let inner = (**inner).clone();
                let kind = self.json_kind(node, span)?;
                let is_null = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_NULL, false),
                        "json.isnull",
                    ),
                    span,
                )?;
                let slots = self.leaf_slots(ty, "json.null", span)?;
                let some_bb = self.append_block("json.some");
                let none_bb = self.append_block("json.none");
                let end_bb = self.append_block("json.end");
                be(self.builder.build_conditional_branch(is_null, none_bb, some_bb), span)?;
                self.builder.position_at_end(none_bb);
                let absent = self.zero_val(ty);
                self.store_leaves(&slots, &absent.val, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(some_bb);
                let mark = self.temps.len();
                let v = self.json_from_dom(node, &inner, span)?;
                let v = self.convert(v, ty, span)?;
                let plain_heap = v.temp.is_none() && is_heap_owning(&v.ty);
                let v_clone = v.clone();
                self.store_branch_result(&slots, ty, v, mark, span)?;
                if plain_heap {
                    self.release_val(&v_clone, span)?;
                }
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                self.load_result_slots_owned(&slots, ty, span)
            }
            Type::Bool => {
                let kind = self.json_kind(node, span)?;
                let is_bool = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_BOOL, false),
                        "json.isbool",
                    ),
                    span,
                )?;
                self.json_unless(is_bool, node, "bool", span)?;
                let raw = self
                    .call_runtime("eris_json_as_bool", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let value = be(
                    self.builder.build_int_truncate(raw, self.context.bool_type(), "json.bool"),
                    span,
                )?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(value.into())))
            }
            Type::BoolLit(want) => {
                let v = self.json_from_dom(node, &Type::Bool, span)?;
                let Val::Scalar(raw) = v.val else {
                    return err(span, "internal: bad bool from JSON");
                };
                let matches = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        raw.into_int_value(),
                        self.context.bool_type().const_int(*want as u64, false),
                        "json.boollit",
                    ),
                    span,
                )?;
                self.json_unless(matches, node, &want.to_string(), span)?;
                Ok(TVal::plain(ty.clone(), Val::Scalar(raw)))
            }
            Type::Char32 => {
                let kind = self.json_kind(node, span)?;
                let is_str = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_STRING, false),
                        "json.isstr",
                    ),
                    span,
                )?;
                self.json_unless(is_str, node, "a single-character string", span)?;
                let code = self
                    .call_runtime("eris_json_as_char", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let valid = be(
                    self.builder.build_int_compare(
                        IntPredicate::SGE,
                        code,
                        i64ty.const_zero(),
                        "json.charok",
                    ),
                    span,
                )?;
                self.json_unless(valid, node, "a single-character string", span)?;
                let value = be(
                    self.builder.build_int_truncate(code, self.context.i32_type(), "json.char"),
                    span,
                )?;
                Ok(TVal::plain(Type::Char32, Val::Scalar(value.into())))
            }
            t if is_int(t) || *t == Type::Usize => {
                self.json_to_int(node, ty, span)
            }
            t if is_float(t) => {
                let kind = self.json_kind(node, span)?;
                let is_int = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_INT, false),
                        "json.isint",
                    ),
                    span,
                )?;
                let is_float = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_FLOAT, false),
                        "json.isfloat",
                    ),
                    span,
                )?;
                let ok = be(self.builder.build_or(is_int, is_float, "json.num"), span)?;
                self.json_unless(ok, node, &ty.to_string(), span)?;
                let as_int = self
                    .call_runtime("eris_json_as_int", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let from_int = be(
                    self.builder.build_signed_int_to_float(as_int, self.context.f64_type(), "json.itof"),
                    span,
                )?;
                let from_float = self
                    .call_runtime(
                        "eris_json_as_float",
                        Some(self.context.f64_type().into()),
                        &[pt],
                        &[node.into()],
                        span,
                    )?
                    .unwrap()
                    .into_float_value();
                let chosen = be(
                    self.builder.build_select(is_int, from_int, from_float, "json.fsel"),
                    span,
                )?
                .into_float_value();
                let value = if *t == Type::Float32 {
                    be(
                        self.builder.build_float_trunc(chosen, self.context.f32_type(), "json.ftrunc"),
                        span,
                    )?
                    .into()
                } else {
                    chosen.into()
                };
                Ok(TVal::plain(ty.clone(), Val::Scalar(value)))
            }
            Type::String => {
                let kind = self.json_kind(node, span)?;
                let is_str = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_STRING, false),
                        "json.isstr",
                    ),
                    span,
                )?;
                self.json_unless(is_str, node, "string", span)?;
                let s = self
                    .call_runtime("eris_json_as_string", Some(pt), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                Ok(TVal::plain(Type::String, Val::Heap(s)))
            }
            Type::StrLit(want) => {
                let v = self.json_from_dom(node, &Type::String, span)?;
                let (ptr, len) = self.str_bytes(&v, span)?;
                let (wptr, wlen) = self.string_literal_bytes(want);
                let eq = self
                    .call_runtime(
                        "eris_str_eq",
                        Some(i64t),
                        &[pt, i64t, pt, i64t],
                        &[ptr.into(), len.into(), wptr.into(), wlen.into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value();
                let matches = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        eq,
                        i64ty.const_zero(),
                        "json.litmatch",
                    ),
                    span,
                )?;
                self.json_unless(matches, node, &format!("\"{want}\""), span)?;
                Ok(TVal { ty: ty.clone(), val: v.val, temp: v.temp })
            }
            Type::StringView => {
                // A view into a DOM string would dangle once the DOM
                // is released; materialise an owned string instead.
                let v = self.json_from_dom(node, &Type::String, span)?;
                Ok(TVal { ty: Type::StringView, val: v.val, temp: v.temp })
            }
            Type::Array(elem) => {
                let elem = (**elem).clone();
                let kind = self.json_kind(node, span)?;
                let is_arr = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_ARRAY, false),
                        "json.isarr",
                    ),
                    span,
                )?;
                self.json_unless(is_arr, node, "array", span)?;
                let len = self
                    .call_runtime("eris_json_len", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let arr = self.new_array(&elem, span)?;
                let idx_slot = self.entry_alloca(i64t, "json.i", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.arr.cond");
                let body_bb = self.append_block("json.arr.body");
                let end_bb = self.append_block("json.arr.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.arr.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                let child = self
                    .call_runtime(
                        "eris_json_at",
                        Some(pt),
                        &[pt, i64t],
                        &[node.into(), i.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let piece = self.json_from_dom(child, &elem, span)?;
                self.call_release(child, span)?;
                self.array_push_value(arr, &elem, &piece, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(self.reg_temp(TVal::plain(ty.clone(), Val::Heap(arr))))
            }
            Type::Tuple(items) => {
                let items = items.clone();
                let kind = self.json_kind(node, span)?;
                let is_arr = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_ARRAY, false),
                        "json.isarr",
                    ),
                    span,
                )?;
                self.json_unless(is_arr, node, "array", span)?;
                let len = self
                    .call_runtime("eris_json_len", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let len_ok = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        len,
                        i64ty.const_int(items.len() as u64, false),
                        "json.tuplen",
                    ),
                    span,
                )?;
                self.json_unless(len_ok, node, &format!("an array of length {}", items.len()), span)?;
                let mut fields: Vec<(String, TVal<'ctx>)> = Vec::new();
                for (i, item_ty) in items.iter().enumerate() {
                    let child = self
                        .call_runtime(
                            "eris_json_at",
                            Some(pt),
                            &[pt, i64t],
                            &[node.into(), i64ty.const_int(i as u64, false).into()],
                            span,
                        )?
                        .unwrap()
                        .into_pointer_value();
                    let piece = self.json_from_dom(child, item_ty, span)?;
                    self.call_release(child, span)?;
                    fields.push((i.to_string(), piece));
                }
                self.build_shape(ty, &fields, span)
            }
            Type::Object(fields) => {
                let fields = fields.clone();
                let converted = self.json_fields(node, &fields, span)?;
                self.build_shape(ty, &converted, span)
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let layout = self.iface_layout(name, args, span)?;
                let shape_ty = Type::object(layout.fields.clone());
                let converted = self.json_fields(node, &layout.fields, span)?;
                let shape = self.build_shape(&shape_ty, &converted, span)?;
                self.convert(shape, ty, span)
            }
            Type::Named(name, _) if self.class_decls.contains_key(name) => err(
                span,
                format!(
                    "JSON.parse cannot construct class `{name}` instances (their \
                     constructors are not run); parse into an interface or object \
                     type with the same fields instead"
                ),
            ),
            Type::Map(key_ty, val_ty) => {
                if **key_ty != Type::String {
                    return err(
                        span,
                        "JSON.parse into a `Map` needs string keys (JSON object keys are strings)",
                    );
                }
                let val_ty = (**val_ty).clone();
                let kind = self.json_kind(node, span)?;
                let is_obj = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_OBJECT, false),
                        "json.isobj",
                    ),
                    span,
                )?;
                self.json_unless(is_obj, node, "object", span)?;
                let (val_size, val_kind) = elem_layout(&val_ty).unwrap_or((8, EK_HEAP));
                let map = self
                    .call_runtime(
                        "eris_map_new",
                        Some(pt),
                        &[i64t, i64t, i64t, i64t],
                        &[
                            i64ty.const_int(EK_STRING, false).into(),
                            i64ty.const_int(8, false).into(),
                            i64ty.const_int(val_kind, false).into(),
                            i64ty.const_int(val_size, false).into(),
                        ],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let value = self.reg_temp(TVal::plain(ty.clone(), Val::Heap(map)));
                let len = self
                    .call_runtime("eris_json_len", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let idx_slot = self.entry_alloca(i64t, "json.mi", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.map.cond");
                let body_bb = self.append_block("json.map.body");
                let end_bb = self.append_block("json.map.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.map.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                let key = self
                    .call_runtime(
                        "eris_json_key_at",
                        Some(pt),
                        &[pt, i64t],
                        &[node.into(), i.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let child = self
                    .call_runtime(
                        "eris_json_value_at",
                        Some(pt),
                        &[pt, i64t],
                        &[node.into(), i.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let piece = self.json_from_dom(child, &val_ty, span)?;
                self.call_release(child, span)?;
                let key_value = TVal::plain(Type::String, Val::Heap(key));
                let key_buf = self.entry_alloca_bytes(8, "json.map.key", span)?;
                self.store_element(&Type::String, key_buf, &key_value, false, span)?;
                let val_buf =
                    self.entry_alloca_bytes(val_size.max(1) as u32, "json.map.val", span)?;
                self.store_element(&val_ty, val_buf, &piece, false, span)?;
                // `eris_map_set` retains the key and the value for
                // the map; our own references are released here.
                self.call_runtime(
                    "eris_map_set",
                    None,
                    &[pt, pt, pt],
                    &[map.into(), key_buf.into(), val_buf.into()],
                    span,
                )?;
                self.call_release(key, span)?;
                self.consume_temp(&piece);
                self.release_val(&piece, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(value)
            }
            Type::Set(elem) => {
                let elem = (**elem).clone();
                let kind = self.json_kind(node, span)?;
                let is_arr = be(
                    self.builder.build_int_compare(
                        IntPredicate::EQ,
                        kind,
                        i64ty.const_int(JSON_KIND_ARRAY, false),
                        "json.isarr",
                    ),
                    span,
                )?;
                self.json_unless(is_arr, node, "array", span)?;
                let (elem_size, elem_kind) = elem_layout(&elem).unwrap_or((8, EK_HEAP));
                let set = self
                    .call_runtime(
                        "eris_set_new",
                        Some(pt),
                        &[i64t, i64t],
                        &[
                            i64ty.const_int(elem_kind, false).into(),
                            i64ty.const_int(elem_size, false).into(),
                        ],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let value = self.reg_temp(TVal::plain(ty.clone(), Val::Heap(set)));
                let len = self
                    .call_runtime("eris_json_len", Some(i64t), &[pt], &[node.into()], span)?
                    .unwrap()
                    .into_int_value();
                let idx_slot = self.entry_alloca(i64t, "json.si", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.set.cond");
                let body_bb = self.append_block("json.set.body");
                let end_bb = self.append_block("json.set.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.set.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                let child = self
                    .call_runtime(
                        "eris_json_at",
                        Some(pt),
                        &[pt, i64t],
                        &[node.into(), i.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let piece = self.json_from_dom(child, &elem, span)?;
                self.call_release(child, span)?;
                let buf = self.entry_alloca_bytes(elem_size.max(1) as u32, "json.set.buf", span)?;
                self.store_element(&elem, buf, &piece, false, span)?;
                self.call_runtime(
                    "eris_set_add",
                    None,
                    &[pt, pt],
                    &[set.into(), buf.into()],
                    span,
                )?;
                // `eris_set_add` retains its own reference.
                self.consume_temp(&piece);
                self.release_val(&piece, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(value)
            }
            Type::Union(_) => err(
                span,
                "JSON.parse does not support union target types; parse into a concrete member type instead",
            ),
            other => err(
                span,
                format!("JSON.parse does not support the target type `{other}`"),
            ),
        }
    }

    /// The fields of a record/interface target read from an object
    /// node: every field is looked up by name; a missing field is an
    /// error unless its type is nullable.
    fn json_fields(
        &mut self,
        node: PointerValue<'ctx>,
        fields: &[(String, Type)],
        span: Span,
    ) -> GResult<Vec<(String, TVal<'ctx>)>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let kind = self.json_kind(node, span)?;
        let is_obj = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                kind,
                i64ty.const_int(JSON_KIND_OBJECT, false),
                "json.isobj",
            ),
            span,
        )?;
        self.json_unless(is_obj, node, "object", span)?;
        let mut out: Vec<(String, TVal<'ctx>)> = Vec::new();
        for (name, field_ty) in fields {
            let (kptr, klen) = self.string_literal_bytes(name);
            let child = self
                .call_runtime(
                    "eris_json_get",
                    Some(pt),
                    &[pt, pt, i64t],
                    &[node.into(), kptr.into(), klen.into()],
                    span,
                )?
                .unwrap()
                .into_pointer_value();
            let is_null = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    be(self.builder.build_ptr_to_int(child, i64ty, "json.child.p"), span)?,
                    i64ty.const_zero(),
                    "json.child.null",
                ),
                span,
            )?;
            if matches!(field_ty, Type::Nullable(_)) {
                // Branch: absent -> zero of the field type; present
                // -> converted child. Reuse the nullable machinery by
                // synthesising the branch manually.
                let slots = self.leaf_slots(field_ty, "json.field", span)?;
                let some_bb = self.append_block("json.field.some");
                let none_bb = self.append_block("json.field.none");
                let end_bb = self.append_block("json.field.end");
                be(self.builder.build_conditional_branch(is_null, none_bb, some_bb), span)?;
                self.builder.position_at_end(none_bb);
                let absent = self.zero_val(field_ty);
                self.store_leaves(&slots, &absent.val, span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(some_bb);
                let mark = self.temps.len();
                let piece = self.json_from_dom(child, field_ty, span)?;
                self.call_release(child, span)?;
                let plain_heap = piece.temp.is_none() && is_heap_owning(&piece.ty);
                let piece_clone = piece.clone();
                self.store_branch_result(&slots, field_ty, piece, mark, span)?;
                if plain_heap {
                    self.release_val(&piece_clone, span)?;
                }
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                let v = self.load_result_slots_owned(&slots, field_ty, span)?;
                out.push((name.clone(), v));
            } else {
                let present_bb = self.append_block("json.field.present");
                let missing_bb = self.append_block("json.field.missing");
                be(self.builder.build_conditional_branch(is_null, missing_bb, present_bb), span)?;
                self.builder.position_at_end(missing_bb);
                let (fptr, flen) = self.string_literal_bytes(name);
                let f = self.runtime_fn("eris_json_missing", None, &[pt, pt, i64t]);
                be(
                    self.builder.build_call(f, &[node.into(), fptr.into(), flen.into()], ""),
                    span,
                )?;
                be(self.builder.build_unreachable(), span)?;
                self.builder.position_at_end(present_bb);
                let piece = self.json_from_dom(child, field_ty, span)?;
                self.call_release(child, span)?;
                out.push((name.clone(), piece));
            }
        }
        Ok(out)
    }

    /// Integer targets of `JSON.parse`: DOM int nodes convert with a
    /// range check; DOM float nodes must be integral and in range.
    fn json_to_int(
        &mut self,
        node: PointerValue<'ctx>,
        ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let kind = self.json_kind(node, span)?;
        let raw_slot = self.entry_alloca(i64t, "json.int.v", span)?;
        let is_int = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                kind,
                i64ty.const_int(JSON_KIND_INT, false),
                "json.isint",
            ),
            span,
        )?;
        let is_float = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                kind,
                i64ty.const_int(JSON_KIND_FLOAT, false),
                "json.isfloat",
            ),
            span,
        )?;
        let int_bb = self.append_block("json.int.i");
        let not_int_bb = self.append_block("json.int.ni");
        let float_bb = self.append_block("json.int.f");
        let fail_bb = self.append_block("json.int.fail");
        let check_bb = self.append_block("json.int.check");
        be(self.builder.build_conditional_branch(is_int, int_bb, not_int_bb), span)?;
        self.builder.position_at_end(not_int_bb);
        be(self.builder.build_conditional_branch(is_float, float_bb, fail_bb), span)?;
        self.builder.position_at_end(fail_bb);
        self.json_fail(node, &ty.to_string(), span)?;
        self.builder.position_at_end(int_bb);
        let raw = self
            .call_runtime("eris_json_as_int", Some(i64t), &[pt], &[node.into()], span)?
            .unwrap()
            .into_int_value();
        be(self.builder.build_store(raw_slot, raw), span)?;
        be(self.builder.build_unconditional_branch(check_bb), span)?;
        self.builder.position_at_end(float_bb);
        let f = self
            .call_runtime(
                "eris_json_as_float",
                Some(self.context.f64_type().into()),
                &[pt],
                &[node.into()],
                span,
            )?
            .unwrap()
            .into_float_value();
        let trunc = self.intrinsic_f64("llvm.trunc", f, span)?;
        let integral = be(
            self.builder.build_float_compare(FloatPredicate::OEQ, f, trunc, "json.integral"),
            span,
        )?;
        let lo = be(
            self.builder.build_float_compare(
                FloatPredicate::OGE,
                f,
                self.context.f64_type().const_float(-9223372036854775808.0),
                "json.flo",
            ),
            span,
        )?;
        let hi = be(
            self.builder.build_float_compare(
                FloatPredicate::OLT,
                f,
                self.context.f64_type().const_float(9223372036854775808.0),
                "json.fhi",
            ),
            span,
        )?;
        let ok = be(self.builder.build_and(integral, lo, "json.fok1"), span)?;
        let ok = be(self.builder.build_and(ok, hi, "json.fok"), span)?;
        self.json_unless(ok, node, &ty.to_string(), span)?;
        let raw = be(
            self.builder.build_float_to_signed_int(f, i64ty, "json.ftoi"),
            span,
        )?;
        be(self.builder.build_store(raw_slot, raw), span)?;
        be(self.builder.build_unconditional_branch(check_bb), span)?;
        self.builder.position_at_end(check_bb);
        let raw = be(self.builder.build_load(i64ty, raw_slot, "json.raw"), span)?.into_int_value();
        // Range check for the target width.
        let range: Option<(i64, i64)> = if is_signed_int(ty) {
            let w = int_width(ty);
            if w < 64 {
                Some((-(1i64 << (w - 1)), (1i64 << (w - 1)) - 1))
            } else {
                None // int64 and int128 accept every i64
            }
        } else {
            let w = int_width(ty);
            if w < 64 {
                Some((0, (1i64 << w) - 1))
            } else {
                Some((0, i64::MAX)) // uint64 / usize / uint128: non-negative
            }
        };
        if let Some((min, max)) = range {
            let ge = be(
                self.builder.build_int_compare(
                    IntPredicate::SGE,
                    raw,
                    i64ty.const_int(min as u64, true),
                    "json.ge",
                ),
                span,
            )?;
            let le = be(
                self.builder.build_int_compare(
                    IntPredicate::SLE,
                    raw,
                    i64ty.const_int(max as u64, true),
                    "json.le",
                ),
                span,
            )?;
            let ok = be(self.builder.build_and(ge, le, "json.range"), span)?;
            self.json_unless(ok, node, &ty.to_string(), span)?;
        }
        let target_ty = self.int_type(ty);
        let value = match int_width(ty).cmp(&64) {
            std::cmp::Ordering::Less => be(
                self.builder.build_int_truncate(raw, target_ty, "json.trunc"),
                span,
            )?,
            std::cmp::Ordering::Equal => raw,
            std::cmp::Ordering::Greater => {
                if is_signed_int(ty) {
                    be(self.builder.build_int_s_extend(raw, target_ty, "json.sext"), span)?
                } else {
                    be(self.builder.build_int_z_extend(raw, target_ty, "json.zext"), span)?
                }
            }
        };
        Ok(TVal::plain(ty.clone(), Val::Scalar(value.into())))
    }

    /// Convert a typed value (borrowed) into a DOM tree; the
    /// returned node is owned (+1) by the caller. The DOM containers
    /// retain the children built for them, so each child node is
    /// released again right after it is attached.
    fn json_to_dom(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<PointerValue<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let new_node = |g: &mut Self, name: &str| -> GResult<PointerValue<'ctx>> {
            Ok(g.call_runtime(name, Some(pt), &[], &[], span)?.unwrap().into_pointer_value())
        };
        match &value.ty {
            Type::Null => new_node(self, "eris_json_new_null"),
            Type::Bool | Type::BoolLit(_) => {
                let v = self.expect_int(value, span)?;
                let v = be(
                    self.builder.build_int_z_extend(v, i64ty, "json.bool.zext"),
                    span,
                )?;
                Ok(self
                    .call_runtime(
                        "eris_json_new_bool",
                        Some(pt),
                        &[i64t],
                        &[v.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value())
            }
            t if is_signed_int(t) => {
                let v = self.expect_int(value, span)?;
                if int_width(t) == 128 {
                    let f = be(
                        self.builder.build_signed_int_to_float(v, self.context.f64_type(), "json.i128f"),
                        span,
                    )?;
                    return Ok(self
                        .call_runtime(
                            "eris_json_new_float",
                            Some(pt),
                            &[self.context.f64_type().into()],
                            &[f.into()],
                            span,
                        )?
                        .unwrap()
                        .into_pointer_value());
                }
                let v = if int_width(t) < 64 {
                    be(self.builder.build_int_s_extend(v, i64ty, "json.sext"), span)?
                } else {
                    v
                };
                Ok(self
                    .call_runtime("eris_json_new_int", Some(pt), &[i64t], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value())
            }
            t if is_unsigned_int(t) || *t == Type::Usize => {
                let v = self.expect_int(value, span)?;
                if int_width(t) == 128 {
                    let f = be(
                        self.builder.build_unsigned_int_to_float(v, self.context.f64_type(), "json.u128f"),
                        span,
                    )?;
                    return Ok(self
                        .call_runtime(
                            "eris_json_new_float",
                            Some(pt),
                            &[self.context.f64_type().into()],
                            &[f.into()],
                            span,
                        )?
                        .unwrap()
                        .into_pointer_value());
                }
                let v = if int_width(t) < 64 {
                    be(self.builder.build_int_z_extend(v, i64ty, "json.zext"), span)?
                } else {
                    v
                };
                if int_width(t) < 64 {
                    return Ok(self
                        .call_runtime("eris_json_new_int", Some(pt), &[i64t], &[v.into()], span)?
                        .unwrap()
                        .into_pointer_value());
                }
                // uint64 / usize: values above i64::MAX fall back to
                // a float node (precision loss only beyond 2^53,
                // the same cliff JS itself has).
                let slot = self.entry_alloca(pt, "json.u64", span)?;
                let fits = be(
                    self.builder.build_int_compare(
                        IntPredicate::ULE,
                        v,
                        i64ty.const_int(i64::MAX as u64, false),
                        "json.u64fits",
                    ),
                    span,
                )?;
                let int_bb = self.append_block("json.u64.int");
                let float_bb = self.append_block("json.u64.float");
                let end_bb = self.append_block("json.u64.end");
                be(self.builder.build_conditional_branch(fits, int_bb, float_bb), span)?;
                self.builder.position_at_end(int_bb);
                let n = self
                    .call_runtime("eris_json_new_int", Some(pt), &[i64t], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                be(self.builder.build_store(slot, n), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(float_bb);
                let f = be(
                    self.builder.build_unsigned_int_to_float(v, self.context.f64_type(), "json.u64f"),
                    span,
                )?;
                let n = self
                    .call_runtime(
                        "eris_json_new_float",
                        Some(pt),
                        &[self.context.f64_type().into()],
                        &[f.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                be(self.builder.build_store(slot, n), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(be(self.builder.build_load(self.ptr_type(), slot, "json.u64.node"), span)?
                    .into_pointer_value())
            }
            t if is_float(t) => {
                let Val::Scalar(v) = value.val else {
                    return err(span, "internal: bad float for JSON");
                };
                let f = v.into_float_value();
                let f = if *t == Type::Float32 {
                    be(self.builder.build_float_ext(f, self.context.f64_type(), "json.fext"), span)?
                } else {
                    f
                };
                Ok(self
                    .call_runtime(
                        "eris_json_new_float",
                        Some(pt),
                        &[self.context.f64_type().into()],
                        &[f.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value())
            }
            Type::Char32 => {
                let v = self.expect_int(value, span)?;
                let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
                let obj = self
                    .call_runtime("eris_char_to_string", Some(pt), &[i32t], &[v.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                let len = self.load_u64_at(obj, STR_LEN_OFF, span)?;
                let data = self.gep_bytes(obj, STR_BYTES_OFF, "json.char.bytes", span)?;
                let node = self
                    .call_runtime(
                        "eris_json_new_string",
                        Some(pt),
                        &[pt, i64t],
                        &[data.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                self.call_release(obj, span)?;
                Ok(node)
            }
            t if is_stringy(t) || matches!(t, Type::StrLit(_)) => {
                let (ptr, len) = self.str_bytes(value, span)?;
                Ok(self
                    .call_runtime(
                        "eris_json_new_string",
                        Some(pt),
                        &[pt, i64t],
                        &[ptr.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value())
            }
            Type::Error => {
                let obj = self.expect_heap(value, span)?;
                let node = new_node(self, "eris_json_new_object")?;
                let msg = self.load_ptr_at(obj, ERR_MSG_OFF, span)?;
                let len = self.load_u64_at(msg, STR_LEN_OFF, span)?;
                let data = self.gep_bytes(msg, STR_BYTES_OFF, "json.err.bytes", span)?;
                let child = self
                    .call_runtime(
                        "eris_json_new_string",
                        Some(pt),
                        &[pt, i64t],
                        &[data.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let (kptr, klen) = self.string_literal_bytes("message");
                self.call_runtime(
                    "eris_json_set",
                    None,
                    &[pt, pt, i64t, pt],
                    &[node.into(), kptr.into(), klen.into(), child.into()],
                    span,
                )?;
                self.call_release(child, span)?;
                Ok(node)
            }
            Type::Array(elem) => {
                let elem = (**elem).clone();
                let node = new_node(self, "eris_json_new_array")?;
                let arr = self.expect_heap(value, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let idx_slot = self.entry_alloca(i64t, "json.wi", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.warr.cond");
                let body_bb = self.append_block("json.warr.body");
                let end_bb = self.append_block("json.warr.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.warr.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                let ep = self.array_elem_ptr(arr, i, &elem, span)?;
                let piece = self.load_element(&elem, ep, true, span)?;
                let child = self.json_to_dom(&piece, span)?;
                self.release_val(&piece, span)?;
                self.call_runtime(
                    "eris_json_push",
                    None,
                    &[pt, pt],
                    &[node.into(), child.into()],
                    span,
                )?;
                self.call_release(child, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(node)
            }
            Type::Tuple(items) => {
                let items = items.clone();
                let node = new_node(self, "eris_json_new_array")?;
                for (i, item_ty) in items.iter().enumerate() {
                    let piece = self.load_named_field(value, &i.to_string(), span)?;
                    let child = self.json_to_dom(&piece, span)?;
                    self.consume_temp(&piece);
                    self.release_val(&piece, span)?;
                    self.call_runtime(
                        "eris_json_push",
                        None,
                        &[pt, pt],
                        &[node.into(), child.into()],
                        span,
                    )?;
                    self.call_release(child, span)?;
                    let _ = item_ty;
                }
                Ok(node)
            }
            Type::Object(fields) => {
                let fields = fields.clone();
                let node = new_node(self, "eris_json_new_object")?;
                for (name, _) in &fields {
                    let piece = self.load_named_field(value, name, span)?;
                    let child = self.json_to_dom(&piece, span)?;
                    self.consume_temp(&piece);
                    self.release_val(&piece, span)?;
                    let (kptr, klen) = self.string_literal_bytes(name);
                    self.call_runtime(
                        "eris_json_set",
                        None,
                        &[pt, pt, i64t, pt],
                        &[node.into(), kptr.into(), klen.into(), child.into()],
                        span,
                    )?;
                    self.call_release(child, span)?;
                }
                Ok(node)
            }
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let layout = self.class_layout(name, args, span)?;
                let node = new_node(self, "eris_json_new_object")?;
                for field in &layout.fields {
                    let piece = self.load_named_field(value, &field.name, span)?;
                    let child = self.json_to_dom(&piece, span)?;
                    self.consume_temp(&piece);
                    self.release_val(&piece, span)?;
                    let (kptr, klen) = self.string_literal_bytes(&field.name);
                    self.call_runtime(
                        "eris_json_set",
                        None,
                        &[pt, pt, i64t, pt],
                        &[node.into(), kptr.into(), klen.into(), child.into()],
                        span,
                    )?;
                    self.call_release(child, span)?;
                }
                Ok(node)
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let layout = self.iface_layout(name, args, span)?;
                let node = new_node(self, "eris_json_new_object")?;
                for (field_name, _) in &layout.fields {
                    let piece = self.load_named_field(value, field_name, span)?;
                    let child = self.json_to_dom(&piece, span)?;
                    self.consume_temp(&piece);
                    self.release_val(&piece, span)?;
                    let (kptr, klen) = self.string_literal_bytes(field_name);
                    self.call_runtime(
                        "eris_json_set",
                        None,
                        &[pt, pt, i64t, pt],
                        &[node.into(), kptr.into(), klen.into(), child.into()],
                        span,
                    )?;
                    self.call_release(child, span)?;
                }
                Ok(node)
            }
            Type::Map(key_ty, val_ty) => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                let key_as_string = key_ty == Type::String
                    || is_int(&key_ty)
                    || key_ty == Type::Usize
                    || key_ty == Type::Char32
                    || key_ty == Type::Bool;
                if !key_as_string {
                    return err(
                        span,
                        format!("JSON.stringify of a `Map` needs string or integer keys, found `{key_ty}`"),
                    );
                }
                let node = new_node(self, "eris_json_new_object")?;
                let map = self.expect_heap(value, span)?;
                let (key_size, _) = elem_layout(&key_ty).unwrap_or((8, EK_HEAP));
                let (val_size, _) = elem_layout(&val_ty).unwrap_or((8, EK_HEAP));
                let key_buf = self.entry_alloca_bytes(key_size.max(1) as u32, "json.wm.key", span)?;
                let val_buf = self.entry_alloca_bytes(val_size.max(1) as u32, "json.wm.val", span)?;
                let idx_slot = self.entry_alloca(i64t, "json.wmi", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.wm.cond");
                let body_bb = self.append_block("json.wm.body");
                let end_bb = self.append_block("json.wm.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let len = self.load_u64_at(map, MAP_LEN_OFF, span)?;
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.wm.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                self.call_runtime(
                    "eris_map_entry_at",
                    Some(self.context.i8_type().into()),
                    &[pt, i64t, pt, pt],
                    &[map.into(), i.into(), key_buf.into(), val_buf.into()],
                    span,
                )?;
                // entry_at retained both halves; the loads take
                // those references over.
                let key_piece = self.load_element(&key_ty, key_buf, false, span)?;
                let val_piece = self.load_element(&val_ty, val_buf, false, span)?;
                let child = self.json_to_dom(&val_piece, span)?;
                self.release_val(&val_piece, span)?;
                // The key as a string object (owned) + its bytes.
                let (key_obj, key_owned) = if key_ty == Type::String {
                    (self.expect_heap(&key_piece, span)?, false)
                } else {
                    (self.json_map_key_string(&key_piece, span)?, true)
                };
                let klen = self.load_u64_at(key_obj, STR_LEN_OFF, span)?;
                let kdata = self.gep_bytes(key_obj, STR_BYTES_OFF, "json.wm.kbytes", span)?;
                self.call_runtime(
                    "eris_json_set",
                    None,
                    &[pt, pt, i64t, pt],
                    &[node.into(), kdata.into(), klen.into(), child.into()],
                    span,
                )?;
                self.call_release(child, span)?;
                if key_owned {
                    self.call_release(key_obj, span)?;
                }
                self.release_val(&key_piece, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(node)
            }
            Type::Set(elem) => {
                let elem = (**elem).clone();
                let node = new_node(self, "eris_json_new_array")?;
                let set = self.expect_heap(value, span)?;
                let (elem_size, _) = elem_layout(&elem).unwrap_or((8, EK_HEAP));
                let key_buf = self.entry_alloca_bytes(elem_size.max(1) as u32, "json.ws.key", span)?;
                let idx_slot = self.entry_alloca(i64t, "json.wsi", span)?;
                be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                let cond_bb = self.append_block("json.ws.cond");
                let body_bb = self.append_block("json.ws.body");
                let end_bb = self.append_block("json.ws.end");
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(cond_bb);
                let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                let len = self.load_u64_at(set, MAP_LEN_OFF, span)?;
                let has = be(
                    self.builder.build_int_compare(IntPredicate::SLT, i, len, "json.ws.has"),
                    span,
                )?;
                be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                self.builder.position_at_end(body_bb);
                self.call_runtime(
                    "eris_map_entry_at",
                    Some(self.context.i8_type().into()),
                    &[pt, i64t, pt, pt],
                    &[
                        set.into(),
                        i.into(),
                        key_buf.into(),
                        self.ptr_type().const_null().into(),
                    ],
                    span,
                )?;
                let piece = self.load_element(&elem, key_buf, false, span)?;
                let child = self.json_to_dom(&piece, span)?;
                self.release_val(&piece, span)?;
                self.call_runtime(
                    "eris_json_push",
                    None,
                    &[pt, pt],
                    &[node.into(), child.into()],
                    span,
                )?;
                self.call_release(child, span)?;
                let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                be(self.builder.build_store(idx_slot, next), span)?;
                be(self.builder.build_unconditional_branch(cond_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(node)
            }
            Type::Nullable(inner) => {
                let inner = (**inner).clone();
                let slot = self.entry_alloca(pt, "json.wnull", span)?;
                let present = self.nullable_present(value, span)?;
                let some_bb = self.append_block("json.wnull.some");
                let none_bb = self.append_block("json.wnull.none");
                let end_bb = self.append_block("json.wnull.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let unwrapped = self.unwrap_nullable(value.clone(), &inner);
                let child = self.json_to_dom(&unwrapped, span)?;
                be(self.builder.build_store(slot, child), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(none_bb);
                let node = new_node(self, "eris_json_new_null")?;
                be(self.builder.build_store(slot, node), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                Ok(be(self.builder.build_load(self.ptr_type(), slot, "json.wnull.node"), span)?
                    .into_pointer_value())
            }
            Type::Union(members) => {
                let members = members.clone();
                let obj = self.expect_heap(value, span)?;
                let tag = self.load_u64_at(obj, UNION_TAG_OFF, span)?;
                let slot = self.entry_alloca(pt, "json.wunion", span)?;
                let end_bb = self.append_block("json.wunion.end");
                let bad_bb = self.append_block("json.wunion.bad");
                for (i, member) in members.iter().enumerate() {
                    let is_this = be(
                        self.builder.build_int_compare(
                            IntPredicate::EQ,
                            tag,
                            i64ty.const_int(i as u64, false),
                            "json.wunion.tag",
                        ),
                        span,
                    )?;
                    let member_bb = self.append_block("json.wunion.member");
                    let next_bb = if i + 1 == members.len() {
                        bad_bb
                    } else {
                        self.append_block("json.wunion.next")
                    };
                    be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
                    self.builder.position_at_end(member_bb);
                    let piece_ptr = self.gep_bytes(obj, UNION_INLINE_OFF, "json.wunion.slot", span)?;
                    let piece = self.load_element(member, piece_ptr, true, span)?;
                    let child = self.json_to_dom(&piece, span)?;
                    self.release_val(&piece, span)?;
                    be(self.builder.build_store(slot, child), span)?;
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                    self.builder.position_at_end(next_bb);
                }
                self.builder.position_at_end(bad_bb);
                self.call_panic_msg("union tag does not match the expected member", span)?;
                self.builder.position_at_end(end_bb);
                Ok(be(self.builder.build_load(self.ptr_type(), slot, "json.wunion.node"), span)?
                    .into_pointer_value())
            }
            other => err(
                span,
                format!("values of type `{other}` cannot be converted to JSON"),
            ),
        }
    }

    /// Render a Map key as a fresh string object (owned +1): the
    /// JS-style key conversion for non-string map keys in
    /// `JSON.stringify`.
    fn json_map_key_string(&mut self, key: &TVal<'ctx>, span: Span) -> GResult<PointerValue<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let v = self.expect_int(key, span)?;
        let (name, arg_ty): (&str, BasicTypeEnum<'ctx>) = match &key.ty {
            t if is_signed_int(t) => {
                if int_width(t) == 128 {
                    ("eris_i128_to_string", self.context.i128_type().into())
                } else {
                    ("eris_i64_to_string", self.context.i64_type().into())
                }
            }
            t if is_unsigned_int(t) || *t == Type::Usize => {
                if int_width(t) == 128 {
                    ("eris_u128_to_string", self.context.i128_type().into())
                } else {
                    ("eris_u64_to_string", self.context.i64_type().into())
                }
            }
            Type::Char32 => ("eris_char_to_string", self.context.i32_type().into()),
            Type::Bool => ("eris_bool_to_string", self.context.i8_type().into()),
            other => return err(span, format!("internal: bad JSON map key type `{other}`")),
        };
        let v = if int_width(&key.ty) < 64 && arg_ty.is_int_type() {
            let target = arg_ty.into_int_type();
            if is_signed_int(&key.ty) || key.ty == Type::Char32 {
                be(self.builder.build_int_s_extend(v, target, "json.key.sext"), span)?
            } else if is_unsigned_int(&key.ty) || key.ty == Type::Usize {
                be(self.builder.build_int_z_extend(v, target, "json.key.zext"), span)?
            } else {
                v
            }
        } else {
            v
        };
        Ok(self
            .call_runtime(name, Some(pt), &[arg_ty], &[v.into()], span)?
            .unwrap()
            .into_pointer_value())
    }

    fn print_value(&mut self, value: TVal<'ctx>, span: Span) -> GResult<()> {
        self.print_value_nested(value, span, false)
    }

    /// Print a value; `nested` values (inside a printed structure)
    /// quote their strings, as JS does.
    fn print_value_nested(
        &mut self,
        value: TVal<'ctx>,
        span: Span,
        nested: bool,
    ) -> GResult<()> {
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        match &value.ty {
            t if is_stringy(t) => {
                let (ptr, len) = self.str_bytes(&value, span)?;
                if nested {
                    let (qp, ql) = self.string_literal_bytes("\"");
                    self.call_runtime("eris_print_str", None, &[pt, i64t], &[qp.into(), ql.into()], span)?;
                }
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
                if nested {
                    let (qp, ql) = self.string_literal_bytes("\"");
                    self.call_runtime("eris_print_str", None, &[pt, i64t], &[qp.into(), ql.into()], span)?;
                }
            }
            Type::Array(_) => {
                let arr = self.expect_heap(&value, span)?;
                self.call_runtime("eris_print_array", None, &[pt], &[arr.into()], span)?;
            }
            Type::Object(_) | Type::Tuple(_) => {
                self.print_struct(&value, span)?;
            }
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let _ = args;
                self.print_struct(&value, span)?;
            }
            Type::Named(..) => {
                let (ptr, len) = self.string_literal_bytes("[object]");
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
            }
            Type::Function(..) => {
                let (ptr, len) = self.string_literal_bytes("function");
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
            }
            Type::Map(..) | Type::Set(_) => {
                self.print_map(&value, span)?;
            }
            Type::Union(_) => {
                self.print_union(&value, span, nested)?;
            }
            Type::Error => {
                let obj = self.expect_heap(&value, span)?;
                self.call_runtime("eris_print_error", None, &[pt], &[obj.into()], span)?;
            }
            Type::Nullable(inner) => {
                let present = self.nullable_present(&value, span)?;
                let some_bb = self.append_block("print.some");
                let none_bb = self.append_block("print.none");
                let end_bb = self.append_block("print.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let inner = (**inner).clone();
                let unwrapped = self.unwrap_nullable(value, &inner);
                self.print_value_nested(unwrapped, span, nested)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(none_bb);
                self.call_runtime("eris_print_null", None, &[], &[], span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
            }
            t if is_signed_int(t) => {
                let v = self.expect_int(&value, span)?;
                if int_width(t) == 128 {
                    let t128: BasicTypeEnum<'ctx> = self.context.i128_type().into();
                    self.call_runtime("eris_print_i128", None, &[t128], &[v.into()], span)?;
                } else {
                    let v = if int_width(t) == 64 {
                        v
                    } else {
                        be(self.builder.build_int_s_extend(v, self.context.i64_type(), "ext"), span)?
                    };
                    self.call_runtime("eris_print_i64", None, &[i64t], &[v.into()], span)?;
                }
            }
            t if is_unsigned_int(t) => {
                let v = self.expect_int(&value, span)?;
                if int_width(t) == 128 {
                    let t128: BasicTypeEnum<'ctx> = self.context.i128_type().into();
                    self.call_runtime("eris_print_u128", None, &[t128], &[v.into()], span)?;
                } else {
                    let v = if int_width(t) == 64 {
                        v
                    } else {
                        be(self.builder.build_int_z_extend(v, self.context.i64_type(), "ext"), span)?
                    };
                    self.call_runtime("eris_print_u64", None, &[i64t], &[v.into()], span)?;
                }
            }
            t if is_float(t) => {
                let v = self.expect_scalar(&value, span)?.into_float_value();
                let v = if *t == Type::Float32 {
                    be(self.builder.build_float_ext(v, self.context.f64_type(), "fext"), span)?
                } else {
                    v
                };
                self.call_runtime("eris_print_f64", None, &[f64t], &[v.into()], span)?;
            }
            Type::Bool => {
                let v = self.expect_int(&value, span)?;
                let v = be(self.builder.build_int_z_extend(v, self.context.i8_type(), "bool8"), span)?;
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                self.call_runtime("eris_print_bool", None, &[i8t], &[v.into()], span)?;
            }
            Type::Char32 => {
                let v = self.expect_int(&value, span)?;
                let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
                self.call_runtime("eris_print_char", None, &[i32t], &[v.into()], span)?;
            }
            Type::Null => {
                self.call_runtime("eris_print_null", None, &[], &[], span)?;
            }
            Type::Void => {
                let (ptr, len) = self.string_literal_bytes("undefined");
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
            }
            // Phase 9: a value type prints like a JS object.
            Type::ValueStruct(_, fields) => {
                let fields = fields.clone();
                let agg = self.expect_scalar(&value, span)?.into_struct_value();
                let print_text = |me: &mut Self, text: &str| -> GResult<()> {
                    let (p, l) = me.string_literal_bytes(text);
                    me.call_runtime("eris_print_str", None, &[pt, i64t], &[p.into(), l.into()], span)?;
                    Ok(())
                };
                print_text(self, "{ ")?;
                for (i, (name, field_ty)) in fields.iter().enumerate() {
                    if i > 0 {
                        print_text(self, ", ")?;
                    }
                    print_text(self, name)?;
                    print_text(self, ": ")?;
                    let piece = be(
                        self.builder.build_extract_value(agg, i as u32, "vfield"),
                        span,
                    )?;
                    let piece = TVal::plain(field_ty.clone(), Val::Scalar(piece));
                    self.print_value_nested(piece, span, true)?;
                }
                print_text(self, " }")?;
            }
            // Phase 9: a raw pointer prints as its address.
            Type::Pointer(_) | Type::CString => {
                let p = self.expect_scalar(&value, span)?.into_pointer_value();
                let addr = be(self.builder.build_ptr_to_int(p, self.context.i64_type(), "p.addr"), span)?;
                let as_int = TVal::plain(Type::Int64, Val::Scalar(addr.into()));
                self.print_value_nested(as_int, span, nested)?;
            }
            other => return unsupported(span, &format!("printing a value of type `{other}`")),
        }
        Ok(())
    }

    /// Print a shape/class/tuple value as `{ a: 1, b: "x" }` (tuples
    /// as `[1, "x"]`).
    fn print_struct(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let print_text = |me: &mut Self, text: &str| -> GResult<()> {
            let (p, l) = me.string_literal_bytes(text);
            me.call_runtime("eris_print_str", None, &[pt, i64t], &[p.into(), l.into()], span)?;
            Ok(())
        };
        let fields: Vec<(String, bool)> = match &value.ty {
            Type::Object(fields) => {
                fields.iter().map(|(n, _)| (n.clone(), true)).collect()
            }
            Type::Tuple(fields) => {
                fields.iter().enumerate().map(|(i, _)| (i.to_string(), false)).collect()
            }
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let layout = self.class_layout(name, args, span)?;
                layout.fields.iter().map(|f| (f.name.clone(), true)).collect()
            }
            _ => Vec::new(),
        };
        let is_tuple = matches!(value.ty, Type::Tuple(_));
        print_text(self, if is_tuple { "[" } else { "{ " })?;
        for (i, (name, named)) in fields.iter().enumerate() {
            if i > 0 {
                print_text(self, ", ")?;
            }
            if *named {
                print_text(self, name)?;
                print_text(self, ": ")?;
            }
            let piece = self.load_named_field(value, name, span)?;
            self.print_value_nested(piece, span, true)?;
        }
        print_text(self, if is_tuple { "]" } else { " }" })?;
        Ok(())
    }

    /// Print a Map as `Map { "k" => v, ... }` and a Set as
    /// `Set { v, ... }`, in insertion order.
    fn print_map(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let print_text = |me: &mut Self, text: &str| -> GResult<()> {
            let (p, l) = me.string_literal_bytes(text);
            me.call_runtime("eris_print_str", None, &[pt, i64t], &[p.into(), l.into()], span)?;
            Ok(())
        };
        let (key_ty, val_ty) = match &value.ty {
            Type::Map(k, v) => ((**k).clone(), Some((**v).clone())),
            Type::Set(e) => ((**e).clone(), None),
            _ => return Ok(()),
        };
        let map = self.expect_heap(value, span)?;
        print_text(self, if val_ty.is_some() { "Map { " } else { "Set { " })?;
        let len = self.load_u64_at(map, MAP_LEN_OFF, span)?;
        let (key_size, _) = elem_layout(&key_ty).unwrap_or((8, EK_HEAP));
        let key_buf = self.entry_alloca_bytes(key_size.max(1) as u32, "print.key", span)?;
        let val_buf = match &val_ty {
            Some(v) => {
                let (val_size, _) = elem_layout(v).unwrap_or((8, EK_HEAP));
                Some(self.entry_alloca_bytes(val_size.max(1) as u32, "print.val", span)?)
            }
            None => None,
        };
        let i64ty = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64ty.into(), "print.i", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
        let cond_bb = self.append_block("print.cond");
        let body_bb = self.append_block("print.body");
        let end_bb = self.append_block("print.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
        let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, len, "print.has"), span)?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let first = be(self.builder.build_int_compare(IntPredicate::EQ, i, i64ty.const_zero(), "print.first"), span)?;
        let sep_bb = self.append_block("print.sep");
        let item_bb = self.append_block("print.item");
        be(self.builder.build_conditional_branch(first, item_bb, sep_bb), span)?;
        self.builder.position_at_end(sep_bb);
        print_text(self, ", ")?;
        be(self.builder.build_unconditional_branch(item_bb), span)?;
        self.builder.position_at_end(item_bb);
        let val_arg: BasicMetadataValueEnum<'ctx> = match val_buf {
            Some(buf) => buf.into(),
            None => self.ptr_type().const_null().into(),
        };
        self.call_runtime(
            "eris_map_entry_at",
            Some(self.context.i8_type().into()),
            &[pt, i64t, pt, pt],
            &[map.into(), i.into(), key_buf.into(), val_arg],
            span,
        )?;
        let key_piece = self.load_element(&key_ty, key_buf, false, span)?;
        self.print_value_nested(key_piece, span, true)?;
        if let (Some(val_ty), Some(val_buf)) = (&val_ty, val_buf) {
            print_text(self, " => ")?;
            let val_piece = self.load_element(val_ty, val_buf, false, span)?;
            self.print_value_nested(val_piece, span, true)?;
        }
        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        print_text(self, " }")?;
        Ok(())
    }

    /// Print a union value as its current member.
    fn print_union(&mut self, value: &TVal<'ctx>, span: Span, nested: bool) -> GResult<()> {
        let Type::Union(members) = &value.ty else {
            return Ok(());
        };
        let members = members.clone();
        let obj = self.expect_heap(value, span)?;
        let tag = self.load_u64_at(obj, UNION_TAG_OFF, span)?;
        let end_bb = self.append_block("printu.end");
        let bad_bb = self.append_block("printu.bad");
        let i64ty = self.context.i64_type();
        for (i, member) in members.iter().enumerate() {
            let is_this = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    tag,
                    i64ty.const_int(i as u64, false),
                    "printu.tag",
                ),
                span,
            )?;
            let member_bb = self.append_block("printu.member");
            let next_bb = if i + 1 == members.len() { bad_bb } else { self.append_block("printu.next") };
            be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
            self.builder.position_at_end(member_bb);
            let mark = self.temps.len();
            let slot = self.gep_bytes(obj, UNION_INLINE_OFF, "printu.slot", span)?;
            let piece = self.load_element(member, slot, true, span)?;
            let piece = self.reg_temp(piece);
            // A literal member prints exactly as the union value
            // itself would (unquoted at the top level); structural
            // members print as nested values.
            let piece_nested = if matches!(member, Type::StrLit(_) | Type::BoolLit(_)) {
                nested
            } else {
                true
            };
            self.print_value_nested(piece, span, piece_nested)?;
            self.release_temps_from(mark, span)?;
            be(self.builder.build_unconditional_branch(end_bb), span)?;
            self.builder.position_at_end(next_bb);
        }
        self.builder.position_at_end(bad_bb);
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(end_bb);
        Ok(())
    }
}

/// Bit pattern of the most negative value of an integer type.
fn int_min_bits(ty: &Type) -> u64 {
    match int_width(ty) {
        8 => 0x80,
        16 => 0x8000,
        32 => 0x8000_0000,
        _ => 0x8000_0000_0000_0000,
    }
}

/// Parse an integer literal (decimal / 0x / 0b / 0o, `_` separators) into
/// a u128 bit pattern (128-bit literals wrap into the low 128 bits).
fn parse_int_literal(raw: &str) -> u128 {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    let (radix, digits) = if let Some(rest) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        (16, rest)
    } else if let Some(rest) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        (2, rest)
    } else if let Some(rest) = cleaned.strip_prefix("0o").or_else(|| cleaned.strip_prefix("0O")) {
        (8, rest)
    } else {
        (10, cleaned.as_str())
    };
    u128::from_str_radix(digits, radix).unwrap_or(0)
}

// ======================================================================
// Phase 6: class instantiation, method/ctor generation, dispatch
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// The LLVM type of a method: receiver pointer first, then the
    /// out-parameters, then the flattened parameters.
    fn llvm_method_type(&self, param_tys: &[Type], ret: &Type) -> FunctionType<'ctx> {
        let base = self.llvm_fn_type(param_tys, ret);
        let mut params: Vec<inkwell::types::BasicMetadataTypeEnum<'ctx>> =
            vec![self.ptr_type().into()];
        params.extend(base.get_param_types());
        match base.get_return_type() {
            Some(BasicTypeEnum::IntType(t)) => t.fn_type(&params, false),
            Some(BasicTypeEnum::FloatType(t)) => t.fn_type(&params, false),
            Some(BasicTypeEnum::PointerType(t)) => t.fn_type(&params, false),
            // Phase 9: a value type return is a single struct leaf,
            // returned directly.
            Some(BasicTypeEnum::StructType(t)) => t.fn_type(&params, false),
            _ => self.context.void_type().fn_type(&params, false),
        }
    }

    /// The LLVM type of a closure function: environment pointer first,
    /// then out-parameters, then the flattened parameters.
    fn llvm_closure_type(&self, param_tys: &[Type], ret: &Type) -> FunctionType<'ctx> {
        self.llvm_method_type(param_tys, ret)
    }

    /// Declare (once) the constructor, methods and statics of a class
    /// instantiation, and build its method table. Generic classes
    /// also get their bodies generated on demand.
    fn ensure_class_instance(
        &mut self,
        name: &str,
        args: &[Type],
        span: Span,
    ) -> GResult<()> {
        // Phase 9: value types take the light declaration path (no
        // constructor, no method table).
        if self.class_decls.get(name).map(|d| d.is_value).unwrap_or(false) {
            return self.ensure_value_class(name, span);
        }
        let key = (name.to_string(), args_key(args));
        if self.ctor_fns.contains_key(&key) {
            return Ok(());
        }
        let layout = self.class_layout(name, args, span)?;
        let decl = self.class_decls[name];
        let ctor_sig = self.ctor_sigs.get(&key).cloned().unwrap();
        let mangled = format!("{}${}", name, key.1.replace('\u{2}', "_"));
        // Constructor `new` and `init` functions.
        let new_fn = self.module.add_function(
            &format!("eris_new_{mangled}"),
            self.llvm_fn_type(&ctor_sig.param_tys, &Type::Named(name.to_string(), args.to_vec())),
            None,
        );
        let init_fn = self.module.add_function(
            &format!("eris_init_{mangled}"),
            self.llvm_method_type(&ctor_sig.param_tys, &Type::Void),
            None,
        );
        self.ctor_fns.insert(key.clone(), new_fn);
        self.ctor_inits.insert(key.clone(), init_fn);
        // Method declarations for every dispatch entry.
        let entries: Vec<MethodEntry> = self
            .class_methods
            .get(&key)
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        for entry in &entries {
            self.ensure_method_decl(entry)?;
        }
        // Static methods and fields.
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        for member in &decl.members {
            match member {
                MirMember::Method { decl: fdecl, is_static: true } => {
                    let fdecl = *fdecl;
                    let Some(mname) = self.mir.fn_decls[fdecl].name.clone() else {
                        continue;
                    };
                    let skey = (name.to_string(), key.1.clone(), mname.clone());
                    if self.static_fns.contains_key(&skey) {
                        continue;
                    }
                    let (param_names, param_tys, param_defaults, rest, ret) =
                        self.mir_fn_info(fdecl, &subst, span)?;
                    let llvm = self.module.add_function(
                        &format!("eris_s_{mangled}_{mname}"),
                        self.llvm_fn_type(&param_tys, &ret),
                        None,
                    );
                    self.static_fns.insert(
                        skey,
                        FnInfo { llvm, name: mname.clone(), param_names, param_tys, param_defaults, ret, rest },
                    );
                }
                MirMember::Field { name: fname, ty, init, is_static: true, .. } => {
                    let fkey = (name.to_string(), fname.clone());
                    if self.static_fields.contains_key(&fkey) {
                        continue;
                    }
                    let field_ty = match ty {
                        Some(annotation) => {
                            let resolved =
                                resolve_type_expr_as(annotation, &self.aliases, &subst);
                            eris_mir::types::fix_value_types(&resolved, &self.mir.value_types)
                        }
                        None => match init {
                            Some(init) => self.mir.bodies[*init]
                                .result_ty
                                .clone()
                                .map(|t| subst_type_map(&t, &subst))
                                .unwrap_or(Type::Never),
                            None => Type::Never,
                        },
                    };
                    let gname = format!("eris_sf_{}_{}", name, fname);
                    let var = self.make_var_slots(&field_ty, fname, span, Some(&gname))?;
                    self.static_fields.insert(fkey, var);
                }
                _ => {}
            }
        }
        // Method table global: the implementation function for each
        // slot of this instantiation.
        let mut table_values: Vec<PointerValue<'ctx>> = Vec::new();
        let methods = self.class_methods.get(&key).cloned().unwrap_or_default();
        for (_, fdecl) in &layout.method_slots {
            let mname = self.mir.fn_decls[*fdecl]
                .name
                .clone()
                .unwrap_or_default();
            let entry = &methods[&mname];
            let impl_info = self.ensure_method_decl(entry)?;
            table_values.push(impl_info.info.llvm.as_global_value().as_pointer_value());
        }
        if !table_values.is_empty() {
            let init = self.ptr_type().const_array(&table_values);
            let global = self.module.add_global(init.get_type(), None, &format!(".mtable.{mangled}"));
            global.set_initializer(&init);
            global.set_linkage(Linkage::Private);
            global.set_alignment(8);
            let mut layout = layout;
            layout.method_table = Some(global.as_pointer_value());
            self.layouts
                .insert(LayoutKey::Class(name.to_string(), key.1.clone()), layout);
        }
        // Generic classes generate their bodies on first use (there is
        // no declaration statement to hang them on otherwise).
        if !decl.type_params.is_empty() && !self.declaring_phase {
            self.gen_class_bodies(name, args, span)?;
        }
        Ok(())
    }

    /// Declare (once) a method implementation function.
    fn ensure_method_decl(
        &mut self,
        entry: &MethodEntry,
    ) -> GResult<MethodInfo<'ctx>> {
        let mname = self.mir.fn_decls[entry.decl].name.clone().unwrap_or_default();
        let key = (entry.declaring.clone(), args_key(&entry.declaring_args), mname.clone());
        if let Some(info) = self.method_fns.get(&key) {
            return Ok(info.clone());
        }
        let mangled = format!(
            "{}${}_{}",
            entry.declaring,
            key.1.replace('\u{2}', "_"),
            mname
        );
        let llvm = self.module.add_function(
            &format!("eris_m_{mangled}"),
            self.llvm_method_type(&entry.param_tys, &entry.ret),
            None,
        );
        let info = FnInfo {
            llvm,
            name: mname.clone(),
            param_names: entry.param_names.clone(),
            param_tys: entry.param_tys.clone(),
            param_defaults: entry.param_defaults.clone(),
            ret: entry.ret.clone(),
            rest: entry.rest,
        };
        let method_info = MethodInfo {
            info,
            declaring: entry.declaring.clone(),
            declaring_args: entry.declaring_args.clone(),
        };
        self.method_fns.insert(key, method_info.clone());
        Ok(method_info)
    }

    /// Generate the constructor and method bodies of a class
    /// instantiation (once).
    fn gen_class_bodies(&mut self, name: &str, args: &[Type], span: Span) -> GResult<()> {
        let akey = args_key(args);
        let marker = (name.to_string(), akey.clone(), "\u{1}class".to_string());
        if self.bodies_done.contains(&marker) {
            return Ok(());
        }
        self.bodies_done.insert(marker);
        // Phase 9: value types generate only their method and
        // static bodies (no constructor machinery).
        if self.class_decls.get(name).map(|d| d.is_value).unwrap_or(false) {
            self.ensure_value_class(name, span)?;
            let method_names: Vec<String> = {
                let decl = self.class_decls[name];
                decl.members
                    .iter()
                    .filter_map(|member| match member {
                        MirMember::Method { decl: fdecl, is_static: false } => {
                            self.mir.fn_decls[*fdecl].name.clone()
                        }
                        _ => None,
                    })
                    .collect()
            };
            for mname in &method_names {
                if mname == "constructor" {
                    continue;
                }
                let entry = self.value_method_entry(name, mname, span)?;
                self.gen_method_impl(&entry, span)?;
            }
            // Static method bodies.
            let decl = self.class_decls[name];
            for member in &decl.members {
                if let MirMember::Method { decl: fdecl, is_static: true } = member {
                    let fdecl = *fdecl;
                    let Some(mname) = self.mir.fn_decls[fdecl].name.clone() else {
                        continue;
                    };
                    let skey = (name.to_string(), String::new(), mname.clone());
                    let body_key = (name.to_string(), String::new(), format!("s:{mname}"));
                    if self.bodies_done.contains(&body_key) {
                        continue;
                    }
                    self.bodies_done.insert(body_key);
                    let Some(info) = self.static_fns.get(&skey).cloned() else {
                        continue;
                    };
                    let Some(body) = self.mir.fn_decls[fdecl].body else {
                        continue;
                    };
                    self.gen_mir_body(
                        body,
                        &info,
                        HashMap::new(),
                        Some((name.to_string(), Vec::new())),
                    )?;
                }
            }
            return self.drain_closures();
        }
        self.ensure_class_instance(name, args, span)?;
        self.gen_ctor_new(name, args, span)?;
        self.gen_ctor_init(name, args, span)?;
        // Method bodies: every dispatch entry whose implementation
        // belongs to some class in the hierarchy gets generated with
        // its declaring class's substitution.
        let entries: Vec<MethodEntry> = self
            .class_methods
            .get(&(name.to_string(), akey.clone()))
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        for entry in &entries {
            self.gen_method_impl(entry, span)?;
        }
        // Static method bodies declared by this class.
        let decl = self.class_decls[name];
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        for member in &decl.members {
            if let MirMember::Method { decl: fdecl, is_static: true } = member {
                let fdecl = *fdecl;
                let Some(mname) = self.mir.fn_decls[fdecl].name.clone() else {
                    continue;
                };
                let skey = (name.to_string(), akey.clone(), mname.clone());
                let body_key = (name.to_string(), akey.clone(), format!("s:{mname}"));
                if self.bodies_done.contains(&body_key) {
                    continue;
                }
                self.bodies_done.insert(body_key);
                let Some(info) = self.static_fns.get(&skey).cloned() else {
                    continue;
                };
                let Some(body) = self.mir.fn_decls[fdecl].body else {
                    continue;
                };
                self.gen_mir_body(
                    body,
                    &info,
                    subst.clone(),
                    Some((name.to_string(), args.to_vec())),
                )?;
            }
        }
        self.drain_closures()
    }

    /// Generate one method implementation body (once).
    fn gen_method_impl(&mut self, entry: &MethodEntry, span: Span) -> GResult<()> {
        let mname = self.mir.fn_decls[entry.decl].name.clone().unwrap_or_default();
        let body_key = (
            entry.declaring.clone(),
            args_key(&entry.declaring_args),
            format!("m:{mname}"),
        );
        if self.bodies_done.contains(&body_key) {
            return Ok(());
        }
        self.bodies_done.insert(body_key);
        let info = self.ensure_method_decl(entry)?;
        let decl = self.class_decls[&entry.declaring];
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(entry.declaring_args.iter().cloned())
            .collect();
        let body = self.mir.fn_decls[entry.decl].body.ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "internal: method without a body".to_string(),
            span,
        })?;
        let class_ctx = Some((entry.declaring.clone(), entry.declaring_args.clone()));
        if self.mir.bodies[body].is_async {
            self.gen_async_body(body, &info.info, subst, class_ctx)?;
        } else {
            self.gen_mir_body(body, &info.info, subst, class_ctx)?;
        }
        let _ = span;
        Ok(())
    }

    /// The `new` function body: allocate, install the method table,
    /// run the initializer, return the object.
    fn gen_ctor_new(&mut self, name: &str, args: &[Type], span: Span) -> GResult<()> {
        let key = (name.to_string(), args_key(args));
        let new_fn = self.ctor_fns[&key];
        let init_fn = self.ctor_inits[&key];
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        self.current_fn = Some(new_fn);
        self.current_fn_name = format!("new {name}");
        let entry = self.context.append_basic_block(new_fn, "entry");
        self.builder.position_at_end(entry);
        let layout_key = LayoutKey::Class(name.to_string(), key.1.clone());
        let obj = self.struct_alloc(&layout_key, span)?;
        let layout = self.layouts.get(&layout_key).cloned().unwrap();
        if let Some(table) = layout.method_table {
            self.store_ptr_at(obj, CLASS_VTABLE_OFF, table, span)?;
        }
        let raw_params: Vec<BasicMetadataValueEnum<'ctx>> =
            new_fn.get_param_iter().map(|v| v.into()).collect();
        let mut call_args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        call_args.extend(raw_params);
        be(self.builder.build_call(init_fn, &call_args, ""), span)?;
        be(self.builder.build_return(Some(&obj)), span)?;
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name.clone();
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }



    /// Call a method through the receiver's method table (dynamic
    /// dispatch). `obj` is the receiver value.
    fn gen_vtable_call(
        &mut self,
        method: &str,
        obj: PointerValue<'ctx>,
        slot: usize,
        param_tys: &[Type],
        param_defaults: &[Option<BodyId>],
        rest: Option<usize>,
        ret: &Type,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let table = self.load_ptr_at(obj, CLASS_VTABLE_OFF, span)?;
        let fn_ptr = self.load_ptr_at(table, (slot as u64) * 8, span)?;
        let fn_ty = self.llvm_method_type(param_tys, ret);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        let out_slots = self.prepare_out_args(&mut args, ret, span)?;
        let call_args = self.gen_call_args(param_tys, param_defaults, rest, arguments, span)?;
        args.extend(call_args.leaves);
        self.frame_push(method, span)?;
        let call = be(self.builder.build_indirect_call(fn_ty, fn_ptr, &args, "mcall"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, ret, span)
    }

    /// Call a known method implementation directly (super calls and
    /// statically-bound dispatch).
    fn gen_direct_method_call(
        &mut self,
        obj: PointerValue<'ctx>,
        info: &FnInfo<'ctx>,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        let out_slots = self.prepare_out_args(&mut args, &info.ret, span)?;
        let call_args = self.gen_call_args(
            &info.param_tys,
            &info.param_defaults,
            info.rest,
            arguments,
            span,
        )?;
        args.extend(call_args.leaves);
        self.frame_push(&info.name.clone(), span)?;
        let call = be(self.builder.build_call(info.llvm, &args, "mcall"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, &info.ret, span)
    }

    /// Push the out-parameter slots for a multi-leaf return onto
    /// `args`; returns the slots when used.
    fn prepare_out_args(
        &mut self,
        args: &mut Vec<BasicMetadataValueEnum<'ctx>>,
        ret: &Type,
        span: Span,
    ) -> GResult<Option<Vec<PointerValue<'ctx>>>> {
        let ret_leaves = self.leaf_types(ret).unwrap_or_default();
        if ret_leaves.len() > 1 {
            let slots = self.leaf_slots(ret, "ret", span)?;
            for slot in &slots {
                args.push((*slot).into());
            }
            Ok(Some(slots))
        } else {
            Ok(None)
        }
    }

    /// Turn a finished call into a value.
    fn finish_call(
        &mut self,
        call: inkwell::values::CallSiteValue<'ctx>,
        out_slots: Option<Vec<PointerValue<'ctx>>>,
        ret: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match out_slots {
            Some(slots) => self.load_result_slots(&slots, ret, span),
            None => match call.try_as_basic_value().basic() {
                Some(v) => {
                    let val = self.unflatten(ret, &[v]);
                    let value = TVal::plain(ret.clone(), val);
                    Ok(self.reg_temp(value))
                }
                None => Ok(TVal::plain(Type::Void, Val::None)),
            },
        }
    }

    /// Release the argument values a call borrowed, in reverse
    /// order. Call this immediately after the call instruction (and
    /// after `frame_pop`): the callee retained its own references
    /// for whatever it kept, so the caller's are due back.
    fn release_call_args(&mut self, releases: &[TVal<'ctx>], span: Span) -> GResult<()> {
        for value in releases.iter().rev() {
            self.release_val(value, span)?;
        }
        Ok(())
    }

    /// Evaluate call arguments against a signature, filling defaults
    /// and collecting trailing/spread arguments into the rest array.
    /// Returns the flattened argument leaves (without out-parameters
    /// or receivers) plus the values to release after the call.
    fn gen_call_args(
        &mut self,
        param_tys: &[Type],
        param_defaults: &[Option<BodyId>],
        rest: Option<usize>,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<CallArgs<'ctx>> {
        if arguments.iter().any(|a| matches!(a, MirCallArg::Spread(..))) {
            return self.gen_call_args_spread(param_tys, param_defaults, rest, arguments, span);
        }
        let fixed = rest.unwrap_or(param_tys.len());
        let mut values: Vec<Option<TVal<'ctx>>> = Vec::new();
        let mut rest_values: Vec<TVal<'ctx>> = Vec::new();
        let mut spread_source: Option<(PointerValue<'ctx>, Type)> = None;
        for arg in arguments {
            match arg {
                MirCallArg::Value(id) => {
                    let v = self.val_of(*id, span)?;
                    if values.len() < fixed && spread_source.is_none() {
                        values.push(Some(v));
                    } else {
                        rest_values.push(v);
                    }
                }
                MirCallArg::Spread(id, _) => {
                    if rest.is_none() && values.len() >= fixed {
                        return unsupported(span, "spread arguments without a rest parameter");
                    }
                    if values.len() < fixed {
                        return unsupported(span, "spread arguments into fixed parameters");
                    }
                    let v = self.val_of(*id, span)?;
                    let Type::Array(elem) = v.ty.clone() else {
                        return err(span, "spread argument must be an array".to_string());
                    };
                    let arr = self.expect_heap(&v, span)?;
                    spread_source = Some((arr, (*elem).clone()));
                }
            }
        }
        let mut out: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let mut releases: Vec<TVal<'ctx>> = Vec::new();
        let mut converted: Vec<TVal<'ctx>> = Vec::new();
        for i in 0..fixed {
            let value = match values.get(i).and_then(|v| v.as_ref()) {
                Some(v) => v.clone(),
                None => match param_defaults.get(i).copied().flatten() {
                    Some(default) => {
                        let bindings: Vec<Option<TVal<'ctx>>> = (0..i)
                            .map(|j| converted.get(j).cloned())
                            .collect();
                        self.gen_spliced_body(default, &bindings, span)?
                    }
                    None => {
                        return err(span, "missing argument for a parameter".to_string());
                    }
                },
            };
            let value = self.convert(value, &param_tys[i], span)?;
            // The callee borrows the argument: consume the temporary
            // (frame-end cleanup must not release it — the call may
            // sit inside a larger expression) and record it for the
            // post-call release instead.
            if value.temp.is_some() {
                self.consume_temp(&value);
                releases.push(value.clone());
            }
            converted.push(value.clone());
            for leaf in Self::flatten(&value.val) {
                out.push(leaf.into());
            }
        }
        if let Some(rest_index) = rest {
            let rest_ty = &param_tys[rest_index];
            let Type::Array(elem) = rest_ty else {
                return err(span, "internal: rest parameter is not an array".to_string());
            };
            let elem = (**elem).clone();
            let arr = self.new_array(&elem, span)?;
            for v in &rest_values {
                self.array_push_value(arr, &elem, v, span)?;
            }
            if let Some((source, source_elem)) = spread_source {
                if source_elem == elem {
                    self.array_extend(arr, source, &elem, span)?;
                } else {
                    // Element-wise copy with conversion.
                    let len = self.load_u64_at(source, ARR_LEN_OFF, span)?;
                    let i64ty = self.context.i64_type();
                    let idx_slot = self.entry_alloca(i64ty.into(), "spread.i", span)?;
                    be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                    let cond_bb = self.append_block("spread.cond");
                    let body_bb = self.append_block("spread.body");
                    let end_bb = self.append_block("spread.end");
                    be(self.builder.build_unconditional_branch(cond_bb), span)?;
                    self.builder.position_at_end(cond_bb);
                    let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                    let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, len, "spread.has"), span)?;
                    be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                    self.builder.position_at_end(body_bb);
                    let elem_ptr = self.array_elem_ptr(source, i, &source_elem, span)?;
                    let piece = self.load_element(&source_elem, elem_ptr, false, span)?;
                    self.array_push_retained(arr, &elem, &piece, span)?;
                    let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                    be(self.builder.build_store(idx_slot, next), span)?;
                    be(self.builder.build_unconditional_branch(cond_bb), span)?;
                    self.builder.position_at_end(end_bb);
                }
            }
            out.push(arr.into());
            // The rest array is a caller-owned argument value like
            // any other: the callee borrows it, so it is released
            // after the call (freeing it releases the elements the
            // pushes transferred into it).
            releases.push(TVal::plain(rest_ty.clone(), Val::Heap(arr)));
        }
        Ok(CallArgs { leaves: out, releases })
    }

    /// Call arguments with at least one spread. The arguments
    /// before the first spread fill fixed parameters statically;
    /// everything from the first spread on is materialized into one
    /// "tail" array of the rest element type, fixed parameters are
    /// loaded from it by index (a short tail falls back to the
    /// parameter default, or a runtime arity panic), and the rest
    /// parameter receives the tail's remainder.
    fn gen_call_args_spread(
        &mut self,
        param_tys: &[Type],
        param_defaults: &[Option<BodyId>],
        rest: Option<usize>,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<CallArgs<'ctx>> {
        let Some(rest_index) = rest else {
            return unsupported(span, "spread arguments without a rest parameter");
        };
        let fixed = rest_index;
        let rest_ty = &param_tys[rest_index];
        let Type::Array(rest_elem) = rest_ty else {
            return err(span, "internal: rest parameter is not an array".to_string());
        };
        let rest_elem = (**rest_elem).clone();
        let first_spread = arguments
            .iter()
            .position(|a| matches!(a, MirCallArg::Spread(..)))
            .unwrap_or(arguments.len());
        let static_count = first_spread.min(fixed);
        let i64ty = self.context.i64_type();
        let mut out: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let mut releases: Vec<TVal<'ctx>> = Vec::new();
        // Static prefix: plain values for the first fixed params.
        let mut prefix_converted: Vec<TVal<'ctx>> = Vec::new();
        for i in 0..static_count {
            let MirCallArg::Value(id) = &arguments[i] else {
                unreachable!()
            };
            let v = self.val_of(*id, span)?;
            let v = self.convert(v, &param_tys[i], span)?;
            if v.temp.is_some() {
                self.consume_temp(&v);
                releases.push(v.clone());
            }
            prefix_converted.push(v.clone());
            for leaf in Self::flatten(&v.val) {
                out.push(leaf.into());
            }
        }
        // The tail array: every remaining argument, in order.
        let tail = self.new_array(&rest_elem, span)?;
        for arg in &arguments[static_count..] {
            match arg {
                MirCallArg::Value(id) => {
                    let v = self.val_of(*id, span)?;
                    self.array_push_value(tail, &rest_elem, &v, span)?;
                }
                MirCallArg::Spread(id, _) => {
                    let v = self.val_of(*id, span)?;
                    let Type::Array(elem) = v.ty.clone() else {
                        return err(span, "spread argument must be an array".to_string());
                    };
                    // The tail copies the elements out (retaining
                    // them); the source array temporary itself is
                    // released after the call, like any argument.
                    if v.temp.is_some() {
                        self.consume_temp(&v);
                        releases.push(v.clone());
                    }
                    let src = self.expect_heap(&v, span)?;
                    if *elem == rest_elem {
                        self.array_extend(tail, src, &rest_elem, span)?;
                    } else {
                        let len = self.load_u64_at(src, ARR_LEN_OFF, span)?;
                        let j_slot = self.entry_alloca(i64ty.into(), "spread.j", span)?;
                        be(self.builder.build_store(j_slot, i64ty.const_zero()), span)?;
                        let cond_bb = self.append_block("spread.cond");
                        let body_bb = self.append_block("spread.body");
                        let end_bb = self.append_block("spread.end");
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(cond_bb);
                        let j = be(self.builder.build_load(i64ty, j_slot, "j"), span)?
                            .into_int_value();
                        let has = be(
                            self.builder.build_int_compare(IntPredicate::SLT, j, len, "spread.has"),
                            span,
                        )?;
                        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                        self.builder.position_at_end(body_bb);
                        let elem_ptr = self.array_elem_ptr(src, j, &elem, span)?;
                        let piece = self.load_element(&elem, elem_ptr, false, span)?;
                        self.array_push_retained(tail, &rest_elem, &piece, span)?;
                        let next = be(
                            self.builder.build_int_add(j, i64ty.const_int(1, false), "next"),
                            span,
                        )?;
                        be(self.builder.build_store(j_slot, next), span)?;
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(end_bb);
                    }
                }
            }
        }
        let tail_len = self.load_u64_at(tail, ARR_LEN_OFF, span)?;
        // Fixed parameters filled from the tail by index.
        for i in static_count..fixed {
            let param_ty = param_tys[i].clone();
            let offset = (i - static_count) as u64;
            let slots = self.leaf_slots(&param_ty, "spreadarg", span)?;
            let has = be(
                self.builder.build_int_compare(
                    IntPredicate::ULT,
                    i64ty.const_int(offset, false),
                    tail_len,
                    "spreadarg.has",
                ),
                span,
            )?;
            let take_bb = self.append_block("spreadarg.take");
            let miss_bb = self.append_block("spreadarg.miss");
            let end_bb = self.append_block("spreadarg.end");
            be(self.builder.build_conditional_branch(has, take_bb, miss_bb), span)?;
            self.builder.position_at_end(take_bb);
            let mark = self.temps.len();
            let elem_ptr = self.array_elem_ptr(tail, i64ty.const_int(offset, false), &rest_elem, span)?;
            let piece = self.load_element(&rest_elem, elem_ptr, true, span)?;
            let piece = self.reg_temp(piece);
            self.store_branch_result(&slots, &param_ty, piece, mark, span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), span)?;
            }
            self.builder.position_at_end(miss_bb);
            match param_defaults.get(i).copied().flatten() {
                Some(default) => {
                    let mark = self.temps.len();
                    let bindings: Vec<Option<TVal<'ctx>>> = (0..i)
                        .map(|j| prefix_converted.get(j).cloned())
                        .collect();
                    let v = self.gen_spliced_body(default, &bindings, span)?;
                    self.store_branch_result(&slots, &param_ty, v, mark, span)?;
                }
                None => {
                    self.call_panic_msg("not enough arguments in spread call", span)?;
                }
            }
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), span)?;
            }
            self.builder.position_at_end(end_bb);
            let v = self.load_result_slots_owned(&slots, &param_ty, span)?;
            self.consume_temp(&v);
            releases.push(v.clone());
            for leaf in Self::flatten(&v.val) {
                out.push(leaf.into());
            }
        }
        // The rest array: the tail's remainder (or the tail itself
        // when no fixed parameter drew from it).
        let consumed = (fixed - static_count) as u64;
        if consumed == 0 {
            out.push(tail.into());
            releases.push(TVal::plain(
                Type::Array(Box::new(rest_elem.clone())),
                Val::Heap(tail),
            ));
        } else {
            let rest_arr = self.new_array(&rest_elem, span)?;
            let j_slot = self.entry_alloca(i64ty.into(), "spread.j", span)?;
            be(
                self.builder.build_store(j_slot, i64ty.const_int(consumed, false)),
                span,
            )?;
            let cond_bb = self.append_block("spread.cond");
            let body_bb = self.append_block("spread.body");
            let end_bb = self.append_block("spread.end");
            be(self.builder.build_unconditional_branch(cond_bb), span)?;
            self.builder.position_at_end(cond_bb);
            let j = be(self.builder.build_load(i64ty, j_slot, "j"), span)?.into_int_value();
            let has = be(
                self.builder.build_int_compare(IntPredicate::SLT, j, tail_len, "spread.has"),
                span,
            )?;
            be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
            self.builder.position_at_end(body_bb);
            let elem_ptr = self.array_elem_ptr(tail, j, &rest_elem, span)?;
            let piece = self.load_element(&rest_elem, elem_ptr, false, span)?;
            self.array_push_retained(rest_arr, &rest_elem, &piece, span)?;
            let next = be(self.builder.build_int_add(j, i64ty.const_int(1, false), "next"), span)?;
            be(self.builder.build_store(j_slot, next), span)?;
            be(self.builder.build_unconditional_branch(cond_bb), span)?;
            self.builder.position_at_end(end_bb);
            out.push(rest_arr.into());
            releases.push(TVal::plain(
                Type::Array(Box::new(rest_elem.clone())),
                Val::Heap(rest_arr),
            ));
            // The tail was a caller-side scratch array: its elements
            // were copied out with fresh retains (fixed parameters and
            // the rest remainder), so the tail itself is dead now.
            let tail_val = TVal::plain(
                Type::Array(Box::new(rest_elem.clone())),
                Val::Heap(tail),
            );
            self.release_val(&tail_val, span)?;
        }
        Ok(CallArgs { leaves: out, releases })
    }


    /// A fresh empty array object of element type `elem`.
    fn new_array(&mut self, elem: &Type, span: Span) -> GResult<PointerValue<'ctx>> {
        let (size, kind) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        Ok(self
            .call_runtime(
                "eris_array_new",
                Some(pt),
                &[i64t, i64t],
                &[
                    i64ty.const_int(size, false).into(),
                    i64ty.const_int(kind, false).into(),
                ],
                span,
            )?
            .unwrap()
            .into_pointer_value())
    }

    /// Store `value` (already converted to `elem`; its ownership is
    /// fully prepared by the caller — a consumed temporary or a
    /// retained reference) as the new last element of `arr`.
    ///
    /// Fast path, inlined: when the array is not shared and has spare
    /// capacity, the element goes straight into the data buffer and
    /// the length is bumped — no runtime call, no staging copy.
    /// Otherwise the value is staged in a stack buffer and
    /// `eris_array_push` does the whole job (growth, and the locking
    /// / shared-marking a published array needs), exactly as before.
    /// The shared test is the same inlined header-flag load
    /// `mark_stored_value` uses: an array another task can reach was
    /// marked shared at its publication point, so an unmarked array
    /// is exclusively this thread's and needs neither the container
    /// lock nor element marking. No call (hence no allocation and no
    /// exception) can intervene between the flag test and the store.
    fn array_push_fast(
        &mut self,
        arr: PointerValue<'ctx>,
        elem: &Type,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let (size, _) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let i64t = self.context.i64_type();
        let flags = self.load_u64_at(arr, HDR_FLAGS_OFF, span)?;
        let shared_bits = be(
            self.builder.build_and(flags, i64t.const_int(FLAG_SHARED_BIT, false), "push.sharedbits"),
            span,
        )?;
        let shared = be(
            self.builder.build_int_compare(IntPredicate::NE, shared_bits, i64t.const_zero(), "push.shared"),
            span,
        )?;
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let cap = self.load_u64_at(arr, ARR_CAP_OFF, span)?;
        let has_room = be(
            self.builder.build_int_compare(IntPredicate::SLT, len, cap, "push.room"),
            span,
        )?;
        let not_shared = be(self.builder.build_not(shared, "push.notshared"), span)?;
        let fast = be(self.builder.build_and(has_room, not_shared, "push.fast"), span)?;
        let fast_bb = self.append_block("push.fast");
        let slow_bb = self.append_block("push.slow");
        let join_bb = self.append_block("push.join");
        be(self.builder.build_conditional_branch(fast, fast_bb, slow_bb), span)?;
        self.builder.position_at_end(fast_bb);
        let data = self.load_ptr_at(arr, ARR_DATA_OFF, span)?;
        let off = be(
            self.builder.build_int_mul(len, i64t.const_int(size, false), "push.off"),
            span,
        )?;
        let slot = self.gep_dyn(data, off, span)?;
        self.store_element(elem, slot, value, false, span)?;
        let new_len = be(
            self.builder.build_int_add(len, i64t.const_int(1, false), "push.newlen"),
            span,
        )?;
        let len_field = self.gep_bytes(arr, ARR_LEN_OFF, "push.lenfield", span)?;
        be(self.builder.build_store(len_field, new_len), span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(slow_bb);
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "push.buf", span)?;
        self.store_element(elem, buf, value, false, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(join_bb);
        Ok(())
    }

    /// Pop the last element of `arr` into `buf` (already zeroed by
    /// the caller); returns the runtime's got flag (1 = an element
    /// was present, with its bytes in `buf` and ownership passed to
    /// the caller). Fast path, inlined: an unshared, non-empty array
    /// is popped by copying the slot bytes and decrementing the
    /// length; an unshared empty array completes inline with 0 (the
    /// runtime would return 0 without touching `buf`). A shared
    /// array takes the runtime call, with its locking, as before.
    fn array_pop_fast(
        &mut self,
        arr: PointerValue<'ctx>,
        size: u64,
        buf: PointerValue<'ctx>,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        let i64t = self.context.i64_type();
        let i8t = self.context.i8_type();
        let got_slot = self.entry_alloca(i8t.into(), "pop.got", span)?;
        be(self.builder.build_store(got_slot, i8t.const_zero()), span)?;
        let flags = self.load_u64_at(arr, HDR_FLAGS_OFF, span)?;
        let shared_bits = be(
            self.builder.build_and(flags, i64t.const_int(FLAG_SHARED_BIT, false), "pop.sharedbits"),
            span,
        )?;
        let shared = be(
            self.builder.build_int_compare(IntPredicate::NE, shared_bits, i64t.const_zero(), "pop.shared"),
            span,
        )?;
        let slow_bb = self.append_block("pop.slow");
        let test_bb = self.append_block("pop.test");
        let fast_bb = self.append_block("pop.fast");
        let join_bb = self.append_block("pop.join");
        be(self.builder.build_conditional_branch(shared, slow_bb, test_bb), span)?;
        self.builder.position_at_end(test_bb);
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let empty = be(
            self.builder.build_int_compare(IntPredicate::EQ, len, i64t.const_zero(), "pop.empty"),
            span,
        )?;
        be(self.builder.build_conditional_branch(empty, join_bb, fast_bb), span)?;
        self.builder.position_at_end(fast_bb);
        let data = self.load_ptr_at(arr, ARR_DATA_OFF, span)?;
        let last = be(
            self.builder.build_int_sub(len, i64t.const_int(1, false), "pop.last"),
            span,
        )?;
        let off = be(
            self.builder.build_int_mul(last, i64t.const_int(size, false), "pop.off"),
            span,
        )?;
        let src = self.gep_dyn(data, off, span)?;
        be(self.builder.build_memcpy(buf, 1, src, 1, i64t.const_int(size, false)), span)?;
        let len_field = self.gep_bytes(arr, ARR_LEN_OFF, "pop.lenfield", span)?;
        be(self.builder.build_store(len_field, last), span)?;
        be(self.builder.build_store(got_slot, i8t.const_int(1, false)), span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(slow_bb);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let got = self
            .call_runtime("eris_array_pop", Some(i8t.into()), &[pt, pt], &[arr.into(), buf.into()], span)?
            .unwrap()
            .into_int_value();
        be(self.builder.build_store(got_slot, got), span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(join_bb);
        Ok(be(self.builder.build_load(i8t, got_slot, "pop.gotv"), span)?.into_int_value())
    }

    /// Push a value (converted to `elem`) onto an array; the value's
    /// temporary is consumed by the push.
    fn array_push_value(
        &mut self,
        arr: PointerValue<'ctx>,
        elem: &Type,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let converted = self.convert(value.clone(), elem, span)?;
        self.consume_temp(&converted);
        self.array_push_fast(arr, elem, &converted, span)
    }

    /// Push a value onto an array while the source keeps its own
    /// ownership (a borrowed element load, typically): the array
    /// receives a fresh retained reference of the converted value.
    /// A temporary the conversion itself created (e.g. materialising
    /// a `string` from a view, boxing into an interface) is disposed
    /// here — the array's retained reference replaces it. Contrast
    /// `array_push_value`, which takes over the value's reference.
    fn array_push_retained(
        &mut self,
        arr: PointerValue<'ctx>,
        elem: &Type,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let converted = self.convert(value.clone(), elem, span)?;
        self.retain_val(&converted, span)?;
        if converted.temp.is_some() && converted.temp != value.temp {
            self.consume_temp(&converted);
            self.release_val(&converted, span)?;
        }
        self.array_push_fast(arr, elem, &converted, span)
    }

    /// Append all elements of `source` onto `arr` (same element type).
    fn array_extend(
        &mut self,
        arr: PointerValue<'ctx>,
        source: PointerValue<'ctx>,
        elem: &Type,
        span: Span,
    ) -> GResult<()> {
        let len = self.load_u64_at(source, ARR_LEN_OFF, span)?;
        let i64ty = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64ty.into(), "extend.i", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
        let cond_bb = self.append_block("extend.cond");
        let body_bb = self.append_block("extend.body");
        let end_bb = self.append_block("extend.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
        let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, len, "extend.has"), span)?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let elem_ptr = self.array_elem_ptr(source, i, elem, span)?;
        let piece = self.load_element(elem, elem_ptr, true, span)?;
        self.array_push_fast(arr, elem, &piece, span)?;
        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        Ok(())
    }
}


// ======================================================================
// Phase 6: struct layouts, classes, interfaces
// ======================================================================

/// A short, LLVM-name-safe rendering of a type for symbol mangling.
fn mangle_type(ty: &Type) -> String {
    let raw = format!("{ty}");
    raw.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

/// FNV-1a hash, used to derive stable lock-area keys for shared
/// globals and statics (Phase 8).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn align_up(value: u64, align: u64) -> u64 {
    if align <= 1 {
        value
    } else {
        (value + align - 1) / align * align
    }
}

fn slot_align(size: u64) -> u64 {
    match size {
        0 => 1,
        s if s >= 8 => 8,
        s => s,
    }
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {

    /// Lay out a list of fields starting at `base`, in order.
    fn compute_layout(
        fields: Vec<(String, Type)>,
        base: u64,
        class_id: u64,
        is_class: bool,
    ) -> StructLayout<'ctx> {
        let mut offset = base;
        let mut out: Vec<LayoutField> = Vec::new();
        let mut children = Vec::new();
        for (name, ty) in fields {
            let (size, _) = elem_layout(&ty).unwrap_or((8, EK_HEAP));
            // Phase 9: a value-type field keeps its C alignment
            // inside the enclosing object, so a pointer taken to a
            // field inside it stays correctly aligned for C.
            let align = match &ty {
                Type::ValueStruct(..) => eris_mir::types::c_layout(&ty)
                    .map(|(_, align)| align)
                    .unwrap_or_else(|| slot_align(size)),
                _ => slot_align(size),
            };
            offset = align_up(offset, align);
            let child_offset = slot_child_offset(&ty, offset);
            if let Some(child) = child_offset {
                children.push(child);
            }
            out.push(LayoutField { name, ty, offset, child_offset });
            offset += size;
        }
        StructLayout {
            fields: out,
            children,
            total_size: align_up(offset, 8).max(base + 8),
            class_id,
            is_class,
            method_slots: Vec::new(),
            method_table: None,
        }
    }

    /// The layout key for a value type with a struct representation.
    fn layout_key_for(&mut self, ty: &Type, span: Span) -> GResult<LayoutKey> {
        match ty {
            Type::Object(_) => {
                let key = LayoutKey::Object(format!("{ty}"));
                self.object_layout(ty, span)?;
                Ok(key)
            }
            Type::Tuple(_) => {
                let key = LayoutKey::Tuple(format!("{ty}"));
                self.object_layout(ty, span)?;
                Ok(key)
            }
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let key = LayoutKey::Class(name.clone(), args_key(args));
                self.class_layout(name, args, span)?;
                Ok(key)
            }
            _ => err(span, format!("type `{ty}` has no struct layout")),
        }
    }

    fn object_layout(&mut self, ty: &Type, span: Span) -> GResult<StructLayout<'ctx>> {
        let key = match ty {
            Type::Object(_) => LayoutKey::Object(format!("{ty}")),
            Type::Tuple(_) => LayoutKey::Tuple(format!("{ty}")),
            _ => return err(span, format!("type `{ty}` is not an object shape")),
        };
        if let Some(layout) = self.layouts.get(&key) {
            return Ok(layout.clone());
        }
        let fields: Vec<(String, Type)> = match ty {
            Type::Object(fields) => fields.clone(),
            Type::Tuple(items) => items
                .iter()
                .enumerate()
                .map(|(i, t)| (i.to_string(), t.clone()))
                .collect(),
            _ => unreachable!(),
        };
        let layout = Self::compute_layout(fields, STRUCT_FIELDS_OFF, 0, false);
        self.layouts.insert(key, layout.clone());
        Ok(layout)
    }

    /// The (memoised) layout of a class instantiation, computing the
    /// parent's layout and the method dispatch table first.
    fn class_layout(
        &mut self,
        name: &str,
        args: &[Type],
        span: Span,
    ) -> GResult<StructLayout<'ctx>> {
        let key = LayoutKey::Class(name.to_string(), args_key(args));
        if let Some(layout) = self.layouts.get(&key) {
            return Ok(layout.clone());
        }
        let Some(decl) = self.class_decls.get(name).copied() else {
            return err(span, format!("unknown class `{name}`"));
        };
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        // Parent first (its fields are a prefix of ours).
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut method_slots: Vec<(String, usize)> = Vec::new();
        let mut methods: HashMap<String, MethodEntry> = HashMap::new();
        if let Some(extends) = &decl.extends {
            let parent_ty = resolve_type_expr_as(extends, &self.aliases, &subst);
            if let Type::Named(parent_name, parent_args) = &parent_ty {
                let parent_layout = self.class_layout(parent_name, parent_args, span)?;
                fields.extend(
                    parent_layout
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), f.ty.clone())),
                );
                method_slots = parent_layout.method_slots.clone();
                if let Some(parent_methods) = self
                    .class_methods
                    .get(&(parent_name.clone(), args_key(parent_args)))
                {
                    methods = parent_methods.clone();
                }
            }
        }
        // Own fields.
        for member in &decl.members {
            if let MirMember::Field { name: fname, ty, init, optional, is_static, .. } = member {
                if *is_static {
                    continue;
                }
                let mut field_ty = match ty {
                    Some(annotation) => resolve_type_expr_as(annotation, &self.aliases, &subst),
                    None => match init {
                        Some(init) => self.mir.bodies[*init]
                            .result_ty
                            .clone()
                            .map(|t| subst_type_map(&t, &subst))
                            .unwrap_or(Type::Never),
                        None => Type::Never,
                    },
                };
                if *optional {
                    field_ty = Type::nullable(field_ty);
                }
                fields.push((fname.clone(), field_ty));
            }
        }
        // Field types resolved from annotations carry nominal
        // references to value types (`Named("Vec3")`); rewrite them
        // to the resolved `ValueStruct` form every other type in
        // codegen uses, or stores/loads of such fields fail the
        // identity check in `convert` (and lay out with the wrong
        // element size). Parent fields arrive already fixed.
        let fields: Vec<(String, Type)> = fields
            .into_iter()
            .map(|(n, t)| (n, eris_mir::types::fix_value_types(&t, &self.mir.value_types)))
            .collect();
        let class_id = self.class_ids.get(name).copied().unwrap_or(0);
        let mut layout = Self::compute_layout(fields, CLASS_FIELDS_OFF, class_id, true);
        // Own methods: override in place or append a slot.
        for member in &decl.members {
            if let MirMember::Method { decl: fdecl, is_static } = member {
                if *is_static {
                    continue;
                }
                let fdecl = *fdecl;
                let Some(mname) = self.mir.fn_decls[fdecl].name.clone() else {
                    continue;
                };
                if mname == "constructor" {
                    continue;
                }
                let entry = self.method_entry(decl, fdecl, args, &subst, span)?;
                if let Some(existing) = methods.get(&mname) {
                    let slot = existing.slot;
                    method_slots[slot] = (name.to_string(), fdecl);
                    let mut entry = entry;
                    entry.slot = slot;
                    methods.insert(mname, entry);
                } else {
                    let slot = method_slots.len();
                    method_slots.push((name.to_string(), fdecl));
                    let mut entry = entry;
                    entry.slot = slot;
                    methods.insert(mname, entry);
                }
            }
        }
        layout.method_slots = method_slots;
        self.class_methods
            .insert((name.to_string(), args_key(args)), methods);
        // Effective constructor signature.
        let ctor = self.compute_ctor_sig(decl, args, &subst, span)?;
        self.ctor_sigs.insert((name.to_string(), args_key(args)), ctor);
        self.layouts.insert(key, layout.clone());
        Ok(layout)
    }


    /// Build the dispatch entry for a method declared by `decl`.
    fn method_entry(
        &mut self,
        decl: &MirClass,
        decl_idx: usize,
        class_args: &[Type],
        subst: &HashMap<String, Type>,
        span: Span,
    ) -> GResult<MethodEntry> {
        let (param_names, param_tys, param_defaults, rest, mut ret) =
            self.mir_fn_info(decl_idx, subst, span)?;
        if self.mir.fn_decls[decl_idx].is_async {
            ret = Type::Named("Promise".to_string(), vec![ret]);
        }
        Ok(MethodEntry {
            slot: 0,
            declaring: decl.name.clone(),
            declaring_args: class_args.to_vec(),
            decl: decl_idx,
            param_names,
            param_tys,
            param_defaults,
            rest,
            ret,
        })
    }


    /// The effective constructor signature of a class instantiation:
    /// its own constructor, else the parent's (recursively), else the
    /// empty constructor.
    fn compute_ctor_sig(
        &mut self,
        decl: &MirClass,
        args: &[Type],
        subst: &HashMap<String, Type>,
        span: Span,
    ) -> GResult<CtorSig> {
        let _ = args;
        for member in &decl.members {
            if let MirMember::Method { decl: fdecl, is_static: false } = member {
                let fdecl = *fdecl;
                if self.mir.fn_decls[fdecl].name.as_deref() == Some("constructor") {
                    let (param_names, param_tys, param_defaults, rest, _) =
                        self.mir_fn_info(fdecl, subst, span)?;
                    return Ok(CtorSig {
                        param_names,
                        param_tys,
                        param_defaults,
                        rest,
                        decl: Some(fdecl),
                    });
                }
            }
        }
        if let Some(extends) = &decl.extends {
            let parent_ty = resolve_type_expr_as(extends, &self.aliases, subst);
            if let Type::Named(parent_name, parent_args) = &parent_ty {
                let parent_decl = self.class_decls.get(parent_name).copied();
                if let Some(parent_decl) = parent_decl {
                    let parent_subst: HashMap<String, Type> = parent_decl
                        .type_params
                        .iter()
                        .cloned()
                        .zip(parent_args.iter().cloned())
                        .collect();
                    let mut sig =
                        self.compute_ctor_sig(parent_decl, parent_args, &parent_subst, span)?;
                    sig.decl = None;
                    return Ok(sig);
                }
            }
        }
        Ok(CtorSig {
            param_names: Vec::new(),
            param_tys: Vec::new(),
            param_defaults: Vec::new(),
            rest: None,
            decl: None,
        })
    }

    /// The (memoised) interface layout for vtable construction and
    /// dispatch.
    fn iface_layout(
        &mut self,
        name: &str,
        args: &[Type],
        span: Span,
    ) -> GResult<IfaceLayout> {
        let key = (name.to_string(), args_key(args));
        if let Some(layout) = self.iface_layouts.get(&key) {
            return Ok(layout.clone());
        }
        let Some(decl) = self.interface_decls.get(name).copied() else {
            return err(span, format!("unknown interface `{name}`"));
        };
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .map(|p| p.name.clone())
            .zip(args.iter().cloned())
            .collect();
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut methods: Vec<IfaceMethod> = Vec::new();
        for extends in &decl.extends {
            let parent_ty = resolve_type_expr_as(extends, &self.aliases, &subst);
            if let Type::Named(parent_name, parent_args) = &parent_ty {
                let parent = self.iface_layout(parent_name, parent_args, span)?;
                for field in parent.fields {
                    if !fields.iter().any(|(n, _)| *n == field.0) {
                        fields.push(field);
                    }
                }
                for method in parent.methods {
                    if !methods.iter().any(|m| m.name == method.name) {
                        methods.push(method);
                    }
                }
            }
        }
        for member in &decl.members {
            match member {
                eris_parser::InterfaceMember::Field { name: fname, ty, optional, .. } => {
                    let mut field_ty = resolve_type_expr_as(ty, &self.aliases, &subst);
                    if *optional {
                        field_ty = Type::nullable(field_ty);
                    }
                    match fields.iter_mut().find(|(n, _)| n == fname) {
                        Some(slot) => slot.1 = field_ty,
                        None => fields.push((fname.clone(), field_ty)),
                    }
                }
                eris_parser::InterfaceMember::Method { name: mname, params, return_type, .. } => {
                    let param_tys = params
                        .iter()
                        .map(|p| {
                            p.ty.as_ref()
                                .map(|t| resolve_type_expr_as(t, &self.aliases, &subst))
                                .unwrap_or(Type::Never)
                        })
                        .collect();
                    let ret = return_type
                        .as_ref()
                        .map(|t| resolve_type_expr_as(t, &self.aliases, &subst))
                        .unwrap_or(Type::Void);
                    let entry = IfaceMethod { name: mname.name.clone(), param_tys, ret };
                    match methods.iter_mut().find(|m| m.name == entry.name) {
                        Some(slot) => *slot = entry,
                        None => methods.push(entry),
                    }
                }
            }
        }
        // Same value-type fix-up as `class_layout`: annotation-
        // resolved types must reach the resolved `ValueStruct` form.
        let fields: Vec<(String, Type)> = fields
            .into_iter()
            .map(|(n, t)| (n, eris_mir::types::fix_value_types(&t, &self.mir.value_types)))
            .collect();
        let methods: Vec<IfaceMethod> = methods
            .into_iter()
            .map(|m| IfaceMethod {
                name: m.name,
                param_tys: m
                    .param_tys
                    .iter()
                    .map(|t| eris_mir::types::fix_value_types(t, &self.mir.value_types))
                    .collect(),
                ret: eris_mir::types::fix_value_types(&m.ret, &self.mir.value_types),
            })
            .collect();
        let layout = IfaceLayout { fields, methods };
        self.iface_layouts.insert(key, layout.clone());
        Ok(layout)
    }

    /// The static descriptor global for a layout (runtime format:
    /// [total_size, class_id, child_count, child_offset...]).
    fn desc_global(&mut self, key: &LayoutKey) -> PointerValue<'ctx> {
        if let Some(global) = self.desc_globals.get(key) {
            return *global;
        }
        let layout = self.layouts.get(key).cloned().expect("layout before descriptor");
        let i64t = self.context.i64_type();
        let mut values: Vec<inkwell::values::IntValue<'ctx>> = vec![
            i64t.const_int(layout.total_size, false),
            i64t.const_int(layout.class_id, false),
            i64t.const_int(layout.children.len() as u64, false),
        ];
        for child in &layout.children {
            values.push(i64t.const_int(*child, false));
        }
        let init = i64t.const_array(&values);
        self.str_counter += 1;
        let name = format!(".desc.{}", self.str_counter);
        let global = self.module.add_global(init.get_type(), None, &name);
        global.set_initializer(&init);
        global.set_linkage(Linkage::Private);
        global.set_alignment(8);
        let ptr = global.as_pointer_value();
        self.desc_globals.insert(key.clone(), ptr);
        ptr
    }

    /// Allocate a zeroed struct object for a layout.
    fn struct_alloc(&mut self, key: &LayoutKey, span: Span) -> GResult<PointerValue<'ctx>> {
        let desc = self.desc_global(key);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let obj = self
            .call_runtime("eris_struct_new", Some(pt), &[pt], &[desc.into()], span)?
            .unwrap()
            .into_pointer_value();
        Ok(obj)
    }

    /// Load a field of a struct object (the result owns a reference).
    fn load_field(
        &mut self,
        obj: PointerValue<'ctx>,
        field: &LayoutField,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let ptr = self.gep_bytes(obj, field.offset, "field.ptr", span)?;
        let value = self.load_element(&field.ty, ptr, true, span)?;
        Ok(self.reg_temp(value))
    }

    /// Store a value into a struct field, releasing the field's
    /// previous content.
    fn store_field(
        &mut self,
        obj: PointerValue<'ctx>,
        field: &LayoutField,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let value = self.convert(value, &field.ty, span)?;
        let ptr = self.gep_bytes(obj, field.offset, "field.ptr", span)?;
        self.store_element(&field.ty, ptr, &value, true, span)?;
        self.mark_stored_value(obj, &value, span)?;
        self.consume_temp(&value);
        Ok(())
    }
}

// ======================================================================
// Phase 6: values — closures, object literals, unions, interfaces
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// The layout of a closure object with `captures` capture cells:
    /// the function pointer at offset 56, then one cell pointer per
    /// capture. All cell pointers are descriptor children.
    fn closure_layout(&mut self, captures: usize, span: Span) -> GResult<LayoutKey> {
        let key = LayoutKey::Closure(captures);
        if !self.layouts.contains_key(&key) {
            let mut fields = vec![LayoutField {
                name: "\u{1}fn".to_string(),
                ty: Type::Int64,
                offset: STRUCT_FIELDS_OFF,
                child_offset: None,
            }];
            for i in 0..captures {
                fields.push(LayoutField {
                    name: format!("\u{1}cap{i}"),
                    ty: Type::Named("\u{1}cell".to_string(), Vec::new()),
                    offset: 64 + (i as u64) * 8,
                    child_offset: Some(64 + (i as u64) * 8),
                });
            }
            let children = fields.iter().filter_map(|f| f.child_offset).collect();
            self.layouts.insert(
                key.clone(),
                StructLayout {
                    fields,
                    children,
                    total_size: 64 + 8 * captures as u64,
                    class_id: 0,
                    is_class: false,
                    method_slots: Vec::new(),
                    method_table: None,
                },
            );
        }
        let _ = span;
        Ok(key)
    }


    /// A plain function (or static method) used as a value: an
    /// environment-free closure object whose code is a wrapper that
    /// ignores the environment and forwards to the function.
    fn gen_fn_value(&mut self, info: &FnInfo<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        let target = info.llvm;
        let wrapper = match self.fn_wrappers.get(&target.get_name().to_string_lossy().into_owned()) {
            Some(w) => *w,
            None => {
                let fn_ty = self.llvm_closure_type(&info.param_tys, &info.ret);
                self.fn_counter += 1;
                let w = self.module.add_function(
                    &format!("eris_fw_{}", self.fn_counter),
                    fn_ty,
                    None,
                );
                self.fn_wrappers
                    .insert(target.get_name().to_string_lossy().into_owned(), w);
                // Body: forward (outs..., args...) to the target.
                let saved_block = self.builder.get_insert_block();
                let saved_fn = self.current_fn;
                let saved_fn_name = self.current_fn_name.clone();
                self.current_fn = Some(w);
                self.current_fn_name = "<function>".to_string();
                let entry = self.context.append_basic_block(w, "entry");
                self.builder.position_at_end(entry);
                let raw: Vec<BasicValueEnum<'ctx>> = w.get_param_iter().collect();
                let args: Vec<BasicMetadataValueEnum<'ctx>> =
                    raw[1..].iter().map(|v| (*v).into()).collect();
                let call = be(self.builder.build_call(target, &args, ""), span)?;
                match call.try_as_basic_value().basic() {
                    Some(v) => {
                        be(self.builder.build_return(Some(&v)), span)?;
                    }
                    None => {
                        be(self.builder.build_return(None), span)?;
                    }
                }
                self.current_fn = saved_fn;
                self.current_fn_name = saved_fn_name.clone();
        self.current_fn_name = saved_fn_name.clone();
                if let Some(block) = saved_block {
                    self.builder.position_at_end(block);
                }
                w
            }
        };
        let key = self.closure_layout(0, span)?;
        let obj = self.struct_alloc(&key, span)?;
        self.store_ptr_at(
            obj,
            STRUCT_FIELDS_OFF,
            wrapper.as_global_value().as_pointer_value(),
            span,
        )?;
        let value = TVal::plain(
            Type::Function(info.param_tys.clone(), Box::new(info.ret.clone())),
            Val::Heap(obj),
        );
        Ok(self.reg_temp(value))
    }

    /// A method of a class/interface value used as a value: a closure
    /// whose single environment slot is the receiver.
    fn gen_bound_method_value(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let (param_tys, ret, slot_or_index, is_iface) = match &obj.ty {
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                self.ensure_class_instance(name, args, span)?;
                let entry = self
                    .class_methods
                    .get(&(name.clone(), args_key(args)))
                    .and_then(|m| m.get(method))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("class `{name}` has no method `{method}`"),
                        span,
                    })?;
                (entry.param_tys.clone(), entry.ret.clone(), entry.slot, false)
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let layout = self.iface_layout(name, args, span)?;
                let Some(index) = layout.methods.iter().position(|m| m.name == method) else {
                    return err(span, format!("interface `{name}` has no method `{method}`"));
                };
                let m = &layout.methods[index];
                (m.param_tys.clone(), m.ret.clone(), layout.fields.len() + index, true)
            }
            _ => return unsupported(span, "method values on this type"),
        };
        let wkey = (format!("{}", obj.ty), method.to_string(), String::new());
        let wrapper = match self.bound_wrappers.get(&wkey) {
            Some(w) => *w,
            None => {
                let fn_ty = self.llvm_closure_type(&param_tys, &ret);
                self.fn_counter += 1;
                let w = self.module.add_function(
                    &format!("eris_bw_{}", self.fn_counter),
                    fn_ty,
                    None,
                );
                self.bound_wrappers.insert(wkey, w);
                let saved_block = self.builder.get_insert_block();
                let saved_fn = self.current_fn;
                let saved_fn_name = self.current_fn_name.clone();
                self.current_fn = Some(w);
                self.current_fn_name = "<function>".to_string();
                let entry_block = self.context.append_basic_block(w, "entry");
                self.builder.position_at_end(entry_block);
                let raw: Vec<BasicValueEnum<'ctx>> = w.get_param_iter().collect();
                let env = raw[0].into_pointer_value();
                let receiver = self.load_ptr_at(env, 64, span)?;
                let (data, fn_ptr) = if is_iface {
                    let data = self.load_ptr_at(receiver, IFACE_DATA_OFF, span)?;
                    let vtable = self.load_ptr_at(receiver, IFACE_VTABLE_OFF, span)?;
                    let f = self.load_ptr_at(vtable, (slot_or_index as u64) * 8, span)?;
                    (data, f)
                } else {
                    let table = self.load_ptr_at(receiver, CLASS_VTABLE_OFF, span)?;
                    let f = self.load_ptr_at(table, (slot_or_index as u64) * 8, span)?;
                    (receiver, f)
                };
                let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![data.into()];
                args.extend(raw[1..].iter().map(|v: &BasicValueEnum<'ctx>| -> BasicMetadataValueEnum<'ctx> { (*v).into() }));
                let call = be(
                    self.builder.build_indirect_call(fn_ty, fn_ptr, &args, "bound"),
                    span,
                )?;
                match call.try_as_basic_value().basic() {
                    Some(v) => {
                        be(self.builder.build_return(Some(&v)), span)?;
                    }
                    None => {
                        be(self.builder.build_return(None), span)?;
                    }
                }
                self.current_fn = saved_fn;
                self.current_fn_name = saved_fn_name.clone();
        self.current_fn_name = saved_fn_name.clone();
                if let Some(block) = saved_block {
                    self.builder.position_at_end(block);
                }
                w
            }
        };
        let receiver = self.expect_heap(&obj, span)?;
        self.call_retain(receiver, span)?;
        let key = self.closure_layout(1, span)?;
        let closure = self.struct_alloc(&key, span)?;
        self.store_ptr_at(
            closure,
            STRUCT_FIELDS_OFF,
            wrapper.as_global_value().as_pointer_value(),
            span,
        )?;
        self.store_ptr_at(closure, 64, receiver, span)?;
        let value = TVal::plain(Type::Function(param_tys, Box::new(ret)), Val::Heap(closure));
        Ok(self.reg_temp(value))
    }

    /// Call a callback value for a higher-order builtin method with
    /// already-generated argument values. Only the callback's
    /// declared parameters are passed (the method supplies
    /// value/index/...; a callback may declare fewer); extra declared
    /// parameters are filled from the literal callback's defaults
    /// (the checker has verified they all have them).
    fn call_callback(
        &mut self,
        callee: TVal<'ctx>,
        callback_decl: Option<usize>,
        values: &[TVal<'ctx>],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Function(param_tys, ret) = callee.ty.clone() else {
            return err(span, format!("type `{}` is not callable", callee.ty));
        };
        let obj = self.expect_heap(&callee, span)?;
        let fn_ptr = self.load_ptr_at(obj, STRUCT_FIELDS_OFF, span)?;
        let fn_ty = self.llvm_closure_type(&param_tys, &ret);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        let out_slots = self.prepare_out_args(&mut args, &ret, span)?;
        let mut passed: Vec<(TVal<'ctx>, bool)> = Vec::new();
        for (i, pty) in param_tys.iter().enumerate() {
            let value = match values.get(i) {
                Some(v) => v.clone(),
                None => {
                    let default = callback_decl.and_then(|d| {
                        self.mir.fn_decls[d]
                            .params
                            .get(i)
                            .and_then(|p| p.default)
                    });
                    match default {
                        Some(d) => {
                            let bindings: Vec<Option<TVal<'ctx>>> = (0..i)
                                .map(|j| values.get(j).cloned())
                                .collect();
                            self.gen_spliced_body(d, &bindings, span)?
                        }
                        None => {
                            return err(
                                span,
                                "internal: callback called with too few arguments".to_string(),
                            )
                        }
                    }
                }
            };
            let value = self.convert(value, pty, span)?;
            // Parameters are borrowed by the callee: `bind_value_var`
            // retains each one for the callee's own variable and
            // releases it at scope exit. A temporary passed here is
            // therefore consumed (its frame-end release is suppressed)
            // and released explicitly once the call returns; a
            // borrowed value (an array element) needs nothing, since
            // the callee's retain/release pair is self-balanced.
            let had_temp = value.temp.is_some();
            if had_temp {
                self.consume_temp(&value);
            }
            for leaf in Self::flatten(&value.val) {
                args.push(leaf.into());
            }
            passed.push((value, had_temp));
        }
        self.frame_push("<anonymous>", span)?;
        let call = be(self.builder.build_indirect_call(fn_ty, fn_ptr, &args, "cbcall"), span)?;
        self.frame_pop(span)?;
        for (value, had_temp) in passed.iter().rev() {
            if *had_temp {
                self.release_val(value, span)?;
            }
        }
        self.finish_call(call, out_slots, &ret, span)
    }

    /// Start an index loop over an array whose length was
    /// snapshotted into `len`, counting from `start`. On entry the
    /// builder is positioned at the loop body; a false condition
    /// branches to `exit_bb` (or to the loop's end block when
    /// `exit_bb` is `None`).
    fn begin_index_loop(
        &mut self,
        len: IntValue<'ctx>,
        start: u64,
        name: &str,
        exit_bb: Option<BasicBlock<'ctx>>,
        span: Span,
    ) -> GResult<IndexLoop<'ctx>> {
        let i64ty = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64ty.into(), "cb.idx", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_int(start, false)), span)?;
        let len_slot = self.entry_alloca(i64ty.into(), "cb.len", span)?;
        be(self.builder.build_store(len_slot, len), span)?;
        let cond_bb = self.append_block(&format!("{name}.cond"));
        let body_bb = self.append_block(&format!("{name}.body"));
        let incr_bb = self.append_block(&format!("{name}.incr"));
        let end_bb = self.append_block(&format!("{name}.end"));
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let idx = be(self.builder.build_load(i64ty, idx_slot, "idx"), span)?.into_int_value();
        let total = be(self.builder.build_load(i64ty, len_slot, "len"), span)?.into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::SLT, idx, total, "has"),
            span,
        )?;
        be(
            self.builder.build_conditional_branch(has, body_bb, exit_bb.unwrap_or(end_bb)),
            span,
        )?;
        self.builder.position_at_end(body_bb);
        Ok(IndexLoop { idx_slot, cond_bb, incr_bb, end_bb })
    }

    /// Finish one iteration of an index loop: branch to the
    /// increment block, bump the index, loop back to the condition,
    /// and leave the builder positioned at the loop's end block.
    fn index_loop_step(&mut self, lp: &IndexLoop<'ctx>, span: Span) -> GResult<()> {
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(lp.incr_bb), span)?;
        }
        self.builder.position_at_end(lp.incr_bb);
        let i64ty = self.context.i64_type();
        let idx = be(self.builder.build_load(i64ty, lp.idx_slot, "idx"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(idx, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(lp.idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(lp.cond_bb), span)?;
        self.builder.position_at_end(lp.end_bb);
        Ok(())
    }

    /// The current index of an index loop (call inside the body).
    fn loop_index(&mut self, lp: &IndexLoop<'ctx>, span: Span) -> GResult<IntValue<'ctx>> {
        Ok(be(self.builder.build_load(self.context.i64_type(), lp.idx_slot, "idx"), span)?
            .into_int_value())
    }

    /// Call a closure value (convention: environment first, then
    /// out-parameters, then the flattened arguments).
    fn gen_closure_call(
        &mut self,
        callee: TVal<'ctx>,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Function(param_tys, ret) = callee.ty.clone() else {
            return err(span, format!("type `{}` is not callable", callee.ty));
        };
        let obj = self.expect_heap(&callee, span)?;
        let fn_ptr = self.load_ptr_at(obj, STRUCT_FIELDS_OFF, span)?;
        let fn_ty = self.llvm_closure_type(&param_tys, &ret);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        let out_slots = self.prepare_out_args(&mut args, &ret, span)?;
        let no_defaults: Vec<Option<BodyId>> = vec![None; param_tys.len()];
        let call_args = self.gen_call_args(&param_tys, &no_defaults, None, arguments, span)?;
        args.extend(call_args.leaves);
        self.frame_push("<anonymous>", span)?;
        let call = be(self.builder.build_indirect_call(fn_ty, fn_ptr, &args, "ccall"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, &ret, span)
    }

    /// Call a known plain function value.
    // ------------------------------------------------------------------
    // Phase 9: places, C calls, value types
    // ------------------------------------------------------------------

    /// The address of the value a place denotes, and that value's
    /// type. The walk tracks (address of the value, its type): a
    /// field step through a heap object loads the object pointer
    /// first; through a value type it GEPs the struct; an index
    /// step loads the array pointer and bounds-checks.
    fn place_address(
        &mut self,
        root: &MirPlaceRoot,
        steps: &[MirPlaceStep],
        span: Span,
    ) -> GResult<(PointerValue<'ctx>, Type)> {
        let (mut addr, mut ty): (PointerValue<'ctx>, Type) = match root {
            MirPlaceRoot::Local(id) => {
                let var = self.local_var(*id, span)?;
                if var.cell.is_some() {
                    return err(span, "internal: a place cannot be rooted at a captured variable");
                }
                let ty = self.subst_type(&var.ty);
                (var.slots[0], ty)
            }
            MirPlaceRoot::Global(name) => {
                let var = self.globals.get(name).cloned().ok_or_else(|| {
                    CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("internal: unknown global `{name}`"),
                        span,
                    }
                })?;
                let ty = self.subst_type(&var.ty);
                (var.slots[0], ty)
            }
            MirPlaceRoot::This => {
                let id = self.w_this.ok_or_else(|| {
                    CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: a place rooted at `this` outside a method".to_string(),
                        span,
                    }
                })?;
                let var = self.local_var(id, span)?;
                match &var.ty {
                    // A value method's `this` slot holds the
                    // pointer to the value: the place is the pointee.
                    Type::Pointer(inner) => {
                        let inner = (**inner).clone();
                        let p = be(
                            self.builder.build_load(self.ptr_type(), var.slots[0], "this.ptr"),
                            span,
                        )?
                        .into_pointer_value();
                        (p, self.subst_type(&inner))
                    }
                    other => (var.slots[0], self.subst_type(other)),
                }
            }
            MirPlaceRoot::Deref(id) => {
                let v = self.val_of(*id, span)?;
                let p = self.expect_scalar(&v, span)?.into_pointer_value();
                let ty = match &v.ty {
                    Type::Pointer(inner) => (**inner).clone(),
                    Type::CString => Type::UInt8,
                    other => other.clone(),
                };
                (p, self.subst_type(&ty))
            }
        };
        for step in steps {
            match step {
                MirPlaceStep::Field(name) => match &ty {
                    Type::ValueStruct(_, fields) => {
                        let fields = fields.clone();
                        let Some(index) = fields.iter().position(|(n, _)| n == name) else {
                            return err(span, format!("value type `{ty}` has no field `{name}`"));
                        };
                        let struct_ty = self.value_struct_type(&fields).ok_or_else(|| {
                            CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                                message: "internal: no struct type".to_string(),
                                span,
                            }
                        })?;
                        addr = be(
                            self.builder
                                .build_struct_gep(struct_ty, addr, index as u32, "place.field"),
                            span,
                        )?;
                        ty = fields[index].1.clone();
                    }
                    Type::Named(..) | Type::Object(_) | Type::Tuple(_) => {
                        // `addr` addresses the slot holding the
                        // object pointer; the field lives inside the
                        // object.
                        let obj = be(
                            self.builder.build_load(self.ptr_type(), addr, "place.obj"),
                            span,
                        )?
                        .into_pointer_value();
                        let key = self.layout_key_for(&ty, span)?;
                        let layout = self.layouts.get(&key).cloned().ok_or_else(|| {
                            CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                                message: format!("internal: no layout for `{ty}`"),
                                span,
                            }
                        })?;
                        let Some(field) =
                            layout.fields.iter().find(|f| &f.name == name).cloned()
                        else {
                            return err(span, format!("type `{ty}` has no field `{name}`"));
                        };
                        addr = self.gep_bytes(obj, field.offset, "place.field", span)?;
                        ty = field.ty.clone();
                    }
                    _ => {
                        return err(
                            span,
                            format!("a place cannot pass through a field of `{ty}`"),
                        )
                    }
                },
                MirPlaceStep::Index(index) => {
                    let Type::Array(elem) = &ty else {
                        return err(span, format!("a place cannot index into `{ty}`"));
                    };
                    let elem = (**elem).clone();
                    let arr = be(
                        self.builder.build_load(self.ptr_type(), addr, "place.arr"),
                        span,
                    )?
                    .into_pointer_value();
                    let idx = self.val_of(*index, span)?;
                    let idx_ty = idx.ty.clone();
                    let idx = self.expect_scalar(&idx, span)?.into_int_value();
                    let idx = self.to_i64(idx, &idx_ty, span)?;
                    self.array_bounds_check(arr, idx, span)?;
                    addr = self.array_elem_ptr(arr, idx, &elem, span)?;
                    ty = elem;
                }
            }
        }
        Ok((addr, ty))
    }

    /// Phase 9: call a value type's method with the place's address
    /// as `this`. The method is an ordinary function (no dispatch:
    /// value types have no inheritance).
    fn gen_place_call(
        &mut self,
        addr: PointerValue<'ctx>,
        ty: &Type,
        name: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::ValueStruct(class_name, _) = ty else {
            return err(span, format!("internal: a method call on a non-value place `{ty}`"));
        };
        let class_name = class_name.clone();
        self.ensure_value_class(&class_name, span)?;
        let entry = self.value_method_entry(&class_name, name, span)?;
        let info = self.ensure_method_decl(&entry)?.info;
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![addr.into()];
        let out_slots = self.prepare_out_args(&mut args, &info.ret, span)?;
        let call_args = self.gen_call_args(
            &info.param_tys,
            &info.param_defaults,
            info.rest,
            arguments,
            span,
        )?;
        args.extend(call_args.leaves);
        self.frame_push(name, span)?;
        let call = be(self.builder.build_call(info.llvm, &args, "mcall"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, &info.ret, span)
    }

    /// The dispatch entry of one instance method of a value type.
    fn value_method_entry(
        &mut self,
        class_name: &str,
        method: &str,
        span: Span,
    ) -> GResult<MethodEntry> {
        let decl = *self.class_decls.get(class_name).ok_or_else(|| {
            CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("internal: unknown value type `{class_name}`"),
                span,
            }
        })?;
        for member in &decl.members {
            if let MirMember::Method { decl: fdecl, is_static: false } = member {
                if self.mir.fn_decls[*fdecl].name.as_deref() == Some(method) {
                    let empty_subst: HashMap<String, Type> = HashMap::new();
                    let (param_names, param_tys, param_defaults, rest, ret) =
                        self.mir_fn_info(*fdecl, &empty_subst, span)?;
                    return Ok(MethodEntry {
                        slot: 0,
                        declaring: class_name.to_string(),
                        declaring_args: Vec::new(),
                        decl: *fdecl,
                        param_names,
                        param_tys,
                        param_defaults,
                        rest,
                        ret,
                    });
                }
            }
        }
        err(span, format!("value type `{class_name}` has no method `{method}`"))
    }

    /// Phase 9: declare a value type's methods and statics (no
    /// constructor, no method table: values have no identity).
    fn ensure_value_class(&mut self, name: &str, span: Span) -> GResult<()> {
        if self.value_declared.contains(name) {
            return Ok(());
        }
        self.value_declared.insert(name.to_string());
        let decl = *self.class_decls.get(name).ok_or_else(|| {
            CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("internal: unknown value type `{name}`"),
                span,
            }
        })?;
        let mangled = format!("{name}$");
        for member in &decl.members {
            match member {
                MirMember::Method { decl: fdecl, is_static: false } => {
                    let Some(mname) = self.mir.fn_decls[*fdecl].name.clone() else {
                        continue;
                    };
                    if mname == "constructor" {
                        continue;
                    }
                    let entry = self.value_method_entry(name, &mname, span)?;
                    self.ensure_method_decl(&entry)?;
                }
                MirMember::Method { decl: fdecl, is_static: true } => {
                    let fdecl = *fdecl;
                    let Some(mname) = self.mir.fn_decls[fdecl].name.clone() else {
                        continue;
                    };
                    let skey = (name.to_string(), String::new(), mname.clone());
                    if self.static_fns.contains_key(&skey) {
                        continue;
                    }
                    let empty_subst: HashMap<String, Type> = HashMap::new();
                    let (param_names, param_tys, param_defaults, rest, ret) =
                        self.mir_fn_info(fdecl, &empty_subst, span)?;
                    let llvm = self.module.add_function(
                        &format!("eris_s_{mangled}_{mname}"),
                        self.llvm_fn_type(&param_tys, &ret),
                        None,
                    );
                    self.static_fns.insert(
                        skey,
                        FnInfo { llvm, name: mname.clone(), param_names, param_tys, param_defaults, ret, rest },
                    );
                }
                MirMember::Field { name: fname, ty, init, is_static: true, .. } => {
                    let fkey = (name.to_string(), fname.clone());
                    if self.static_fields.contains_key(&fkey) {
                        continue;
                    }
                    let field_ty = match ty {
                        Some(annotation) => self.resolve_type(annotation),
                        None => match init {
                            Some(init) => self.mir.bodies[*init]
                                .result_ty
                                .clone()
                                .unwrap_or(Type::Never),
                            None => Type::Never,
                        },
                    };
                    let gname = format!("eris_sf_{}_{}", name, fname);
                    let var = self.make_var_slots(&field_ty, fname, span, Some(&gname))?;
                    self.static_fields.insert(fkey, var);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Phase 9: call an imported C function. No Eris frame, no
    /// out-parameters, no argument releases — the C ABI throughout,
    /// with C's implicit conversions applied to the arguments.
    /// String arguments materialise a NUL-terminated buffer that is
    /// freed when the call returns (the scoped conversion of
    /// SPEC §6).
    fn gen_c_call(
        &mut self,
        info: &FnInfo<'ctx>,
        decl_name: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let variadic = self
            .mir
            .c_functions
            .get(decl_name)
            .map(|info| info.variadic)
            .unwrap_or(false);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let mut scoped: Vec<PointerValue<'ctx>> = Vec::new();
        for (i, arg) in arguments.iter().enumerate() {
            let MirCallArg::Value(id) = arg else {
                return unsupported(span, "spread arguments to a C function");
            };
            let v = self.val_of(*id, span)?;
            let target = info.param_tys.get(i);
            // A small all-integer struct crosses packed into
            // integer eightbytes (the SysV coercion).
            let pack_ty = match target {
                Some(ty) if self.c_int_pack_leaves(ty).is_some() => Some(ty.clone()),
                None if self.c_int_pack_leaves(&v.ty).is_some() => Some(v.ty.clone()),
                _ => None,
            };
            if pack_ty.is_some() {
                for leaf in self.pack_c_struct(&v, span)? {
                    args.push(leaf.into());
                }
                continue;
            }
            let v = self.c_arg_value(v, target, variadic && target.is_none(), span, &mut scoped)?;
            for leaf in Self::flatten(&v.val) {
                args.push(leaf.into());
            }
        }
        let call = be(self.builder.build_call(info.llvm, &args, "ccall"), span)?;
        for buf in scoped {
            let free_fn = self.runtime_fn(
                "free",
                None,
                &[self.ptr_type().into()],
            );
            be(
                self.builder.build_call(free_fn, &[buf.into()], ""),
                span,
            )?;
        }
        if self.c_int_pack_leaves(&info.ret).is_some() {
            // The result arrives packed; unpack it into the
            // value struct.
            let raw = call
                .try_as_basic_value()
                .basic()
                .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "internal: packed C return has no value".to_string(), span })?;
            let leaves: Vec<BasicValueEnum<'ctx>> = match raw {
                BasicValueEnum::StructValue(s) => {
                    let n = s.get_type().count_fields();
                    (0..n)
                        .map(|j| {
                            be(
                                self.builder.build_extract_value(s, j, "cret"),
                                span,
                            )
                        })
                        .collect::<GResult<Vec<_>>>()?
                }
                other => vec![other],
            };
            return self.unpack_c_struct(&leaves, &info.ret, span);
        }
        self.finish_call(call, None, &info.ret, span)
    }

    /// Convert one argument value for a C call. `target` is the
    /// declared parameter type (`None` in a variadic tail, where C's
    /// default promotions apply instead).
    fn c_arg_value(
        &mut self,
        v: TVal<'ctx>,
        target: Option<&Type>,
        promote: bool,
        span: Span,
        scoped: &mut Vec<PointerValue<'ctx>>,
    ) -> GResult<TVal<'ctx>> {
        // A string argument for a `cstr` parameter (or a variadic
        // tail) becomes a scoped NUL-terminated buffer.
        let wants_cstr = matches!(target, Some(Type::CString)) || (promote && is_stringy(&v.ty));
        if wants_cstr && is_stringy(&v.ty) {
            let (ptr, len) = self.str_bytes(&v, span)?;
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
            let buf = self
                .call_runtime(
                    "eris_string_to_cstr",
                    Some(pt),
                    &[pt, i64t],
                    &[ptr.into(), len.into()],
                    span,
                )?
                .unwrap()
                .into_pointer_value();
            scoped.push(buf);
            return Ok(TVal::plain(Type::CString, Val::Scalar(buf.into())));
        }
        if promote {
            // C default argument promotions: small integers widen
            // to `int`, `float` widens to `double`, bool to `int`.
            return match &v.ty {
                Type::Float32 => self.convert(v, &Type::Float64, span),
                t if is_int(t) && int_width(t) < 32 => {
                    let target = if is_signed_int(t) || *t == Type::Char32 {
                        Type::Int32
                    } else {
                        Type::UInt32
                    };
                    self.convert(v, &target, span)
                }
                Type::Bool => self.convert(v, &Type::Int32, span),
                _ => Ok(v),
            };
        }
        let Some(target) = target else {
            return Ok(v);
        };
        let target = target.clone();
        if v.ty == target {
            return Ok(v);
        }
        // Pointer-flavoured re-interpretations are free.
        if matches!(v.ty, Type::Pointer(_) | Type::CString | Type::Null)
            && matches!(target, Type::Pointer(_) | Type::CString)
        {
            return self.convert(v, &target, span);
        }
        self.convert(v, &target, span)
    }

    fn gen_plain_call(
        &mut self,
        info: &FnInfo<'ctx>,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let out_slots = self.prepare_out_args(&mut args, &info.ret, span)?;
        let call_args = self.gen_call_args(
            &info.param_tys,
            &info.param_defaults,
            info.rest,
            arguments,
            span,
        )?;
        args.extend(call_args.leaves);
        self.frame_push(&info.name.clone(), span)?;
        let call = be(self.builder.build_call(info.llvm, &args, "call"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, &info.ret, span)
    }

    /// Instantiate (once) and call a generic function.
    fn gen_generic_call(
        &mut self,
        decl_idx: usize,
        type_args: &[Type],
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let type_args: Vec<Type> =
            type_args.iter().map(|t| self.subst_type(t)).collect();
        let key = (self.mir.fn_decls[decl_idx].span.start, args_key(&type_args));
        if let Some(info) = self.generic_fns.get(&key).cloned() {
            return self.gen_plain_call(&info, arguments, span);
        }
        let decl = &self.mir.fn_decls[decl_idx];
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(type_args.iter().cloned())
            .collect();
        let (param_names, param_tys, param_defaults, rest, mut ret) =
            self.mir_fn_info(decl_idx, &subst, span)?;
        if decl.is_async {
            ret = Type::Named("Promise".to_string(), vec![ret]);
        }
        self.fn_counter += 1;
        let fname = decl.name.clone().unwrap_or_default();
        let llvm = self.module.add_function(
            &format!("eris_g_{fname}_{}", self.fn_counter),
            self.llvm_fn_type(&param_tys, &ret),
            None,
        );
        let info = FnInfo { llvm, name: fname, param_names, param_tys, param_defaults, ret, rest };
        self.generic_fns.insert(key, info.clone());
        let class_ctx = self.current_class.clone();
        let body = decl.body.ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "internal: generic function definition not found".to_string(),
            span,
        })?;
        if self.mir.bodies[body].is_async {
            self.gen_async_body(body, &info, subst, class_ctx)?;
        } else {
            self.gen_mir_body(body, &info, subst, class_ctx)?;
        }
        self.drain_closures()?;
        self.gen_plain_call(&info, arguments, span)
    }

    /// Read a field from a union value: branch on the tag and load
    /// the field from the active member's shape (members may lay the
    /// field out at different offsets). The result type is computed
    /// structurally from the members — the checker's expr_types is
    /// unreliable for member expressions, whose span start coincides
    /// with the object expression's (and any enclosing expression's).
    /// A member that does not declare the field can only be the
    /// active one when the value was narrowed to another member, so
    /// its branch is unreachable and panics; the checker rejects
    /// un-narrowed access to such fields before codegen runs.
    fn gen_union_member(
        &mut self,
        obj: &TVal<'ctx>,
        name: &str,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Union(members) = &obj.ty else {
            return err(span, "internal: member access on a non-union".to_string());
        };
        let members = members.clone();
        let mut field_tys: Vec<Option<Type>> = Vec::new();
        for member in &members {
            field_tys.push(self.type_field_ty(member, name, span)?);
        }
        let mut distinct: Vec<Type> = Vec::new();
        for t in field_tys.iter().flatten() {
            if !distinct.contains(t) {
                distinct.push(t.clone());
            }
        }
        if distinct.is_empty() {
            return err(span, format!("type `{}` has no field `{name}`", obj.ty));
        }
        // One shared type wins; a spread of literal types becomes the
        // literal union; anything else means the access only type
        // checks under narrowing, where the first type is the result
        // and branches of a different shape are unreachable.
        let result_ty = if distinct.len() == 1 {
            distinct[0].clone()
        } else if distinct
            .iter()
            .all(|t| matches!(t, Type::StrLit(_) | Type::BoolLit(_)))
        {
            Type::union(distinct.clone())
        } else {
            distinct[0].clone()
        };
        let obj_ptr = self.expect_heap(obj, span)?;
        let tag = self.load_u64_at(obj_ptr, UNION_TAG_OFF, span)?;
        let slots = self.leaf_slots(&result_ty, "union.field", span)?;
        let end_bb = self.append_block("union.end");
        let bad_bb = self.append_block("union.bad");
        let i64ty = self.context.i64_type();
        for (i, member) in members.iter().enumerate() {
            let is_this = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    tag,
                    i64ty.const_int(i as u64, false),
                    "union.tag",
                ),
                span,
            )?;
            let member_bb = self.append_block("union.member");
            let next_bb = if i + 1 == members.len() {
                bad_bb
            } else {
                self.append_block("union.next")
            };
            be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
            self.builder.position_at_end(member_bb);
            let usable = match &field_tys[i] {
                Some(t) => {
                    t == &result_ty
                        || matches!(result_ty, Type::Union(_))
                            && matches!(t, Type::StrLit(_) | Type::BoolLit(_))
                }
                None => false,
            };
            if !usable {
                self.call_panic_msg(
                    "field access reached a union member that does not declare it",
                    span,
                )?;
            } else {
                let mark = self.temps.len();
                let slot = self.gep_bytes(obj_ptr, UNION_INLINE_OFF, "union.slot", span)?;
                let piece = self.load_element(member, slot, true, span)?;
                let piece = self.reg_temp(piece);
                let field = self.load_named_field(&piece, name, span)?;
                self.store_branch_result(&slots, &result_ty, field, mark, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
            }
            self.builder.position_at_end(next_bb);
        }
        self.builder.position_at_end(bad_bb);
        self.call_panic_msg("union tag does not match the expected member", span)?;
        self.builder.position_at_end(end_bb);
        self.load_result_slots_owned(&slots, &result_ty, span)
    }




    /// Allocate a shape struct of type `shape_ty` and store the given
    /// field values (missing fields stay zeroed).
    fn build_shape(
        &mut self,
        shape_ty: &Type,
        fields: &[(String, TVal<'ctx>)],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let key = self.layout_key_for(shape_ty, span)?;
        let layout = self.layouts.get(&key).cloned().unwrap();
        let obj = self.struct_alloc(&key, span)?;
        for field in &layout.fields {
            if let Some((_, value)) = fields.iter().find(|(n, _)| *n == field.name) {
                self.store_field(obj, field, value.clone(), span)?;
            }
        }
        let value = TVal::plain(shape_ty.clone(), Val::Heap(obj));
        Ok(self.reg_temp(value))
    }

    /// Whether `ty` is a declared interface type.
    fn is_iface_type(&self, ty: &Type) -> bool {
        matches!(ty, Type::Named(name, _) if self.interface_decls.contains_key(name))
    }

    /// Whether `target` is `source` or one of its ancestors (both
    /// class types).
    fn is_ancestor(&self, source: &Type, target: &Type) -> bool {
        let mut current = source.clone();
        for _ in 0..64 {
            if current == *target {
                return true;
            }
            let Type::Named(name, args) = &current else {
                return false;
            };
            let Some(decl) = self.class_decls.get(name) else {
                return false;
            };
            let Some(extends) = &decl.extends else {
                return false;
            };
            let subst: HashMap<String, Type> = decl
                .type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            current = resolve_type_expr_as(extends, &self.aliases, &subst);
        }
        false
    }

    /// Box a value into a union: allocate the tagged box, store the
    /// member value in the inline slot, and mirror a heap member's
    /// pointer into the child slot the runtime frees/follows.
    fn box_union(
        &mut self,
        value: TVal<'ctx>,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Union(members) = target else {
            return err(span, "internal: boxing into a non-union".to_string());
        };
        let members = members.clone();
        let mut chosen: Option<usize> = None;
        for (i, member) in members.iter().enumerate() {
            if union_member_matches(&value.ty, member, self) {
                chosen = Some(i);
                break;
            }
        }
        let Some(index) = chosen else {
            return err(
                span,
                format!("no member of `{target}` accepts a value of type `{}`", value.ty),
            );
        };
        let member = members[index].clone();
        let value = self.convert(value, &member, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let obj = self
            .call_runtime(
                "eris_union_new",
                Some(pt),
                &[i64t],
                &[i64ty.const_int(index as u64, false).into()],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        let slot = self.gep_bytes(obj, UNION_INLINE_OFF, "union.slot", span)?;
        self.store_element(&member, slot, &value, false, span)?;
        self.consume_temp(&value);
        if let Some(child_rel) = union_child_rel(&member) {
            let child_ptr = self.load_ptr_at(obj, UNION_INLINE_OFF + child_rel, span)?;
            self.store_ptr_at(obj, UNION_CHILD_OFF, child_ptr, span)?;
        }
        let boxed = TVal::plain(target.clone(), Val::Heap(obj));
        Ok(self.reg_temp(boxed))
    }

    /// Unwrap a union value into `target`: branch on the tag, load and
    /// convert the matching member.
    fn unwrap_union(
        &mut self,
        value: TVal<'ctx>,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Union(members) = &value.ty else {
            return err(span, "internal: unwrapping a non-union".to_string());
        };
        let members = members.clone();
        let obj = self.expect_heap(&value, span)?;
        let tag = self.load_u64_at(obj, UNION_TAG_OFF, span)?;
        let slots = self.leaf_slots(target, "union.out", span)?;
        let end_bb = self.append_block("union.end");
        let bad_bb = self.append_block("union.bad");
        let i64ty = self.context.i64_type();
        for (i, member) in members.iter().enumerate() {
            let is_this = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    tag,
                    i64ty.const_int(i as u64, false),
                    "union.tag",
                ),
                span,
            )?;
            let member_bb = self.append_block("union.member");
            let next_bb = if i + 1 == members.len() { bad_bb } else { self.append_block("union.next") };
            be(self.builder.build_conditional_branch(is_this, member_bb, next_bb), span)?;
            self.builder.position_at_end(member_bb);
            let mark = self.temps.len();
            let slot = self.gep_bytes(obj, UNION_INLINE_OFF, "union.slot", span)?;
            let piece = self.load_element(member, slot, true, span)?;
            let piece = self.reg_temp(piece);
            self.store_branch_result(&slots, target, piece, mark, span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), span)?;
            }
            self.builder.position_at_end(next_bb);
        }
        self.builder.position_at_end(bad_bb);
        self.call_panic_msg("union tag does not match the expected member", span)?;
        self.builder.position_at_end(end_bb);
        self.consume_temp(&value);
        self.call_release(obj, span)?;
        self.load_result_slots_owned(&slots, target, span)
    }

    /// Unwrap a union consisting solely of string literals (or bool
    /// literals) to String (resp. Bool) when the value it is compared
    /// against has that plain type, so equality compares contents
    /// rather than box identity.
    fn unwrap_literal_union(
        &mut self,
        v: TVal<'ctx>,
        other: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        if let Type::Union(members) = &v.ty {
            let all_str = members.iter().all(|m| matches!(m, Type::StrLit(_)));
            let all_bool = members.iter().all(|m| matches!(m, Type::BoolLit(_)));
            let other_str = is_stringy(other)
                || matches!(other, Type::Union(ms) if ms.iter().all(|m| matches!(m, Type::StrLit(_))));
            let other_bool = *other == Type::Bool
                || matches!(other, Type::Union(ms) if ms.iter().all(|m| matches!(m, Type::BoolLit(_))));
            if all_str && other_str {
                return self.unwrap_union(v, &Type::String, span);
            }
            if all_bool && other_bool {
                return self.unwrap_union(v, &Type::Bool, span);
            }
        }
        Ok(v)
    }

    /// Reinterpret a union value under its statically narrowed type:
    /// unwraps when the static type is a member (or a nullable member)
    /// of the dynamic union type.
    fn adjust_static(
        &mut self,
        value: TVal<'ctx>,
        static_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Union(members) = &value.ty else {
            return Ok(value);
        };
        if value.ty == *static_ty {
            return Ok(value);
        }
        let members = members.clone();
        match static_ty {
            Type::Nullable(inner) => {
                let inner = (**inner).clone();
                if inner == value.ty {
                    return Ok(self.wrap_nullable(value, static_ty));
                }
                if members.contains(&inner) {
                    let unwrapped = self.unwrap_union(value, &inner, span)?;
                    return Ok(self.wrap_nullable(unwrapped, static_ty));
                }
                Ok(value)
            }
            Type::Union(wanted) => {
                if wanted.iter().all(|m| members.contains(m)) {
                    self.unwrap_union(value, static_ty, span)
                } else {
                    Ok(value)
                }
            }
            member if members.contains(member) => {
                self.unwrap_union(value, static_ty, span)
            }
            _ => Ok(value),
        }
    }

    /// Copy a shape/class/interface value into a fresh struct of the
    /// target object shape, field by field.
    fn copy_shape(
        &mut self,
        value: TVal<'ctx>,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Object(target_fields) = target else {
            return err(span, "internal: shape copy target is not an object".to_string());
        };
        let target_fields = target_fields.clone();
        let key = self.layout_key_for(target, span)?;
        let layout = self.layouts.get(&key).cloned().unwrap();
        let obj = self.struct_alloc(&key, span)?;
        for field in &layout.fields {
            let present = target_fields
                .iter()
                .any(|(n, _)| *n == field.name)
                && self.shape_has_field(&value.ty, &field.name, span);
            if present {
                let piece = self.load_named_field(&value, &field.name, span)?;
                self.store_field(obj, field, piece, span)?;
            }
        }
        let source_ptr = self.expect_heap(&value, span)?;
        self.consume_temp(&value);
        self.call_release(source_ptr, span)?;
        let copied = TVal::plain(target.clone(), Val::Heap(obj));
        Ok(self.reg_temp(copied))
    }

    /// Whether a shape/class/interface type has a field `name`.
    fn shape_has_field(&mut self, ty: &Type, name: &str, span: Span) -> bool {
        match ty {
            Type::Object(fields) => fields.iter().any(|(n, _)| n == name),
            Type::Tuple(fields) => name
                .parse::<usize>()
                .map(|i| i < fields.len())
                .unwrap_or(false),
            Type::Named(class, args) if self.class_decls.contains_key(class) => {
                self.class_layout(class, args, span)
                    .map(|l| l.fields.iter().any(|f| f.name == name))
                    .unwrap_or(false)
            }
            Type::Named(iface, args) if self.interface_decls.contains_key(iface) => {
                self.iface_layout(iface, args, span)
                    .map(|l| l.fields.iter().any(|(n, _)| *n == name))
                    .unwrap_or(false)
            }
            _ => false,
        }
    }

    /// Box a class/object/interface value into an interface box
    /// (tag 7): the data pointer plus a vtable of field offsets and
    /// method pointers for the target interface.
    fn box_iface(
        &mut self,
        value: TVal<'ctx>,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Named(iface, iface_args) = target else {
            return err(span, "internal: boxing into a non-interface".to_string());
        };
        let (iface, iface_args) = (iface.clone(), iface_args.clone());
        let source_ptr = self.expect_heap(&value, span)?;
        let mut release_source = false;
        let (data, vtable) = match &value.ty {
            Type::Named(name, args) if self.class_decls.contains_key(name) => {
                let vtable =
                    self.iface_vtable_for_class(name, args, &iface, &iface_args, span)?;
                release_source = true;
                (source_ptr, vtable)
            }
            Type::Object(_) => {
                let source_ty = value.ty.clone();
                let vtable =
                    self.iface_vtable_for_object(&source_ty, &iface, &iface_args, span)?;
                release_source = true;
                (source_ptr, vtable)
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                // Interface to interface: copy the entries of the
                // source vtable into a fresh table laid out for the
                // target (per-value; not cached, since the source
                // table depends on the dynamic value).
                let src_layout = self.iface_layout(name, args, span)?;
                let dst_layout = self.iface_layout(&iface, &iface_args, span)?;
                let src_vtable = self.load_ptr_at(source_ptr, IFACE_VTABLE_OFF, span)?;
                let src_data = self.load_ptr_at(source_ptr, IFACE_DATA_OFF, span)?;
                let total =
                    (dst_layout.fields.len() + dst_layout.methods.len()) as u64 * 8;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let i64ty = self.context.i64_type();
                let table = self
                    .call_runtime(
                        "eris_alloc_bytes",
                        Some(pt),
                        &[i64t],
                        &[i64ty.const_int(total.max(8), false).into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                for (i, (field_name, _)) in dst_layout.fields.iter().enumerate() {
                    let src_index = src_layout
                        .fields
                        .iter()
                        .position(|(n, _)| n == field_name)
                        .unwrap_or(usize::MAX);
                    let entry = if src_index == usize::MAX {
                        i64ty.const_zero()
                    } else {
                        self.load_u64_at(src_vtable, (src_index as u64) * 8, span)?
                    };
                    let slot = self.gep_bytes(table, (i as u64) * 8, "vt.f", span)?;
                    be(self.builder.build_store(slot, entry), span)?;
                }
                for (k, method) in dst_layout.methods.iter().enumerate() {
                    let src_index = src_layout
                        .methods
                        .iter()
                        .position(|m| m.name == method.name)
                        .unwrap_or(usize::MAX);
                    let at = (dst_layout.fields.len() + k) as u64 * 8;
                    let slot = self.gep_bytes(table, at, "vt.m", span)?;
                    if src_index == usize::MAX {
                        let null = self.ptr_type().const_null();
                        be(self.builder.build_store(slot, null), span)?;
                    } else {
                        let src_at =
                            (src_layout.fields.len() + src_index) as u64 * 8;
                        let entry = self.load_ptr_at(src_vtable, src_at, span)?;
                        be(self.builder.build_store(slot, entry), span)?;
                    }
                }
                // The source box is released below; its data reference
                // is retained by the new box.
                self.consume_temp(&value);
                self.call_release(source_ptr, span)?;
                (src_data, table)
            }
            _ => {
                return err(
                    span,
                    format!("type `{}` cannot be used as `{target}`", value.ty),
                );
            }
        };
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let boxed = self
            .call_runtime(
                "eris_iface_new",
                Some(pt),
                &[pt, pt],
                &[data.into(), vtable.into()],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        if release_source {
            // `eris_iface_new` retained the data; drop the reference
            // the source value owned. (Interface sources released
            // their box inside the match above.)
            self.consume_temp(&value);
            self.call_release(data, span)?;
        }
        let boxed = TVal::plain(target.clone(), Val::Heap(boxed));
        Ok(self.reg_temp(boxed))
    }

    /// The cached vtable converting a class value to an interface.
    fn iface_vtable_for_class(
        &mut self,
        class: &str,
        class_args: &[Type],
        iface: &str,
        iface_args: &[Type],
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        self.ensure_class_instance(class, class_args, span)?;
        let class_layout = self.class_layout(class, class_args, span)?;
        let iface_layout = self.iface_layout(iface, iface_args, span)?;
        let mut entries: Vec<BasicValueEnum<'ctx>> = Vec::new();
        for (field_name, _) in &iface_layout.fields {
            let offset = class_layout
                .fields
                .iter()
                .find(|f| f.name == *field_name)
                .map(|f| f.offset)
                .unwrap_or(0);
            entries.push(self.context.i64_type().const_int(offset, false).into());
        }
        let methods = self
            .class_methods
            .get(&(class.to_string(), args_key(class_args)))
            .cloned()
            .unwrap_or_default();
        for method in &iface_layout.methods {
            let entry = methods.get(&method.name).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("class `{class}` has no method `{}`", method.name),
                span,
            })?;
            let info = self.ensure_method_decl(&entry)?;
            entries.push(info.info.llvm.as_global_value().as_pointer_value().into());
        }
        let cache_key = (
            format!("class:{}:{}", class, args_key(class_args)),
            format!("iface:{}:{}", iface, args_key(iface_args)),
        );
        self.iface_vtable_cached(cache_key, &entries, span)
    }

    /// The cached vtable converting an object-shape value to an
    /// interface (methods dispatch through trampolines that call the
    /// shape's closure fields).
    fn iface_vtable_for_object(
        &mut self,
        source_ty: &Type,
        iface: &str,
        iface_args: &[Type],
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let key = self.layout_key_for(source_ty, span)?;
        let layout = self.layouts.get(&key).cloned().unwrap();
        let iface_layout = self.iface_layout(iface, iface_args, span)?;
        let mut entries: Vec<BasicValueEnum<'ctx>> = Vec::new();
        for (field_name, _) in &iface_layout.fields {
            let offset = layout
                .fields
                .iter()
                .find(|f| f.name == *field_name)
                .map(|f| f.offset)
                .unwrap_or(0);
            entries.push(self.context.i64_type().const_int(offset, false).into());
        }
        for method in &iface_layout.methods {
            let trampoline =
                self.gen_iface_trampoline(source_ty, &method.name, method, span)?;
            entries.push(trampoline.as_global_value().as_pointer_value().into());
        }
        let cache_key = (
            format!("obj:{source_ty}"),
            format!("iface:{}:{}", iface, args_key(iface_args)),
        );
        self.iface_vtable_cached(cache_key, &entries, span)
    }

    /// Get (building on first use) the lazily-initialised vtable
    /// global for a (source, target) pair: a runtime null-check on a
    /// cached slot, filled by a generated builder function.
    fn iface_vtable_cached(
        &mut self,
        cache_key: (String, String),
        entries: &[BasicValueEnum<'ctx>],
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let slot = match self.iface_vtables.get(&cache_key) {
            Some(slot) => *slot,
            None => {
                self.fn_counter += 1;
                let n = self.fn_counter;
                let slot_global = self.module.add_global(
                    self.ptr_type(),
                    None,
                    &format!(".vtslot.{n}"),
                );
                slot_global.set_initializer(&self.ptr_type().const_null());
                slot_global.set_linkage(Linkage::Private);
                let slot = slot_global.as_pointer_value();
                self.iface_vtables.insert(cache_key.clone(), slot);
                // Builder function: allocate the table, store the
                // (constant) entries, cache and return it.
                let pt = self.ptr_type();
                let builder_fn = self.module.add_function(
                    &format!("eris_vtb_{n}"),
                    pt.fn_type(&[], false),
                    None,
                );
                let saved_block = self.builder.get_insert_block();
                let saved_fn = self.current_fn;
                let saved_fn_name = self.current_fn_name.clone();
                self.current_fn = Some(builder_fn);
                self.current_fn_name = "<vtable>".to_string();
                let entry_block = self.context.append_basic_block(builder_fn, "entry");
                self.builder.position_at_end(entry_block);
                let size = (entries.len() as u64 * 8).max(8);
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let i64ty = self.context.i64_type();
                let table = self
                    .call_runtime(
                        "eris_alloc_bytes",
                        Some(pt.into()),
                        &[i64t],
                        &[i64ty.const_int(size, false).into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                for (i, entry) in entries.iter().enumerate() {
                    let at = self.gep_bytes(table, (i as u64) * 8, "vt.e", span)?;
                    be(self.builder.build_store(at, *entry), span)?;
                }
                be(self.builder.build_store(slot, table), span)?;
                be(self.builder.build_return(Some(&table)), span)?;
                self.current_fn = saved_fn;
                self.current_fn_name = saved_fn_name.clone();
        self.current_fn_name = saved_fn_name.clone();
                if let Some(block) = saved_block {
                    self.builder.position_at_end(block);
                }
                // Remember the builder for the use-site check below.
                self.iface_vtables.insert(
                    (cache_key.0.clone(), format!("{}#builder", cache_key.1)),
                    builder_fn.as_global_value().as_pointer_value(),
                );
                slot
            }
        };
        let builder_key = (cache_key.0.clone(), format!("{}#builder", cache_key.1));
        let builder_ptr = self.iface_vtables[&builder_key];
        let current = be(self.builder.build_load(self.ptr_type(), slot, "vt.cur"), span)?
            .into_pointer_value();
        let is_null = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                be(self.builder.build_ptr_to_int(current, self.context.i64_type(), "vt.p"), span)?,
                self.context.i64_type().const_zero(),
                "vt.null",
            ),
            span,
        )?;
        let result_slot = self.entry_alloca(self.ptr_type().into(), "vt.out", span)?;
        be(self.builder.build_store(result_slot, current), span)?;
        let build_bb = self.append_block("vt.build");
        let end_bb = self.append_block("vt.end");
        be(self.builder.build_conditional_branch(is_null, build_bb, end_bb), span)?;
        self.builder.position_at_end(build_bb);
        let built = be(
            self.builder.build_indirect_call(
                self.ptr_type().fn_type(&[], false),
                builder_ptr,
                &[],
                "vtb",
            ),
            span,
        )?
        .try_as_basic_value()
        .basic()
        .unwrap()
        .into_pointer_value();
        be(self.builder.build_store(result_slot, built), span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(end_bb);
        let table = be(self.builder.build_load(self.ptr_type(), result_slot, "vt"), span)?
            .into_pointer_value();
        Ok(table)
    }

    /// A trampoline with the interface method convention
    /// (data, outs..., args...) that forwards to the closure stored
    /// in the shape's field of the same name.
    fn gen_iface_trampoline(
        &mut self,
        source_ty: &Type,
        field_name: &str,
        method: &IfaceMethod,
        span: Span,
    ) -> GResult<FunctionValue<'ctx>> {
        let wkey = (
            format!("{source_ty}"),
            field_name.to_string(),
            format!(
                "{}",
                Type::Function(method.param_tys.clone(), Box::new(method.ret.clone()))
            ),
        );
        if let Some(w) = self.bound_wrappers.get(&wkey) {
            return Ok(*w);
        }
        let fn_ty = self.llvm_method_type(&method.param_tys, &method.ret);
        self.fn_counter += 1;
        let w = self.module.add_function(
            &format!("eris_tr_{}", self.fn_counter),
            fn_ty,
            None,
        );
        self.bound_wrappers.insert(wkey, w);
        let key = self.layout_key_for(source_ty, span)?;
        let layout = self.layouts.get(&key).cloned().unwrap();
        let field = layout
            .fields
            .iter()
            .find(|f| f.name == field_name)
            .cloned()
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("type `{source_ty}` has no field `{field_name}`"),
                span,
            })?;
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        self.current_fn = Some(w);
        self.current_fn_name = "<accessor>".to_string();
        let entry_block = self.context.append_basic_block(w, "entry");
        self.builder.position_at_end(entry_block);
        let raw: Vec<BasicValueEnum<'ctx>> = w.get_param_iter().collect();
        let data = raw[0].into_pointer_value();
        let closure = self.load_ptr_at(data, field.offset, span)?;
        let fn_ptr = self.load_ptr_at(closure, STRUCT_FIELDS_OFF, span)?;
        let closure_ty = self.llvm_closure_type(&method.param_tys, &method.ret);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![closure.into()];
        args.extend(raw[1..].iter().map(|v: &BasicValueEnum<'ctx>| -> BasicMetadataValueEnum<'ctx> { (*v).into() }));
        let call = be(
            self.builder.build_indirect_call(closure_ty, fn_ptr, &args, "tramp"),
            span,
        )?;
        match call.try_as_basic_value().basic() {
            Some(v) => {
                be(self.builder.build_return(Some(&v)), span)?;
            }
            None => {
                be(self.builder.build_return(None), span)?;
            }
        }
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name.clone();
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(w)
    }
}

/// Whether a literal's fields match a union member shape: every
/// literal field exists on the member, and literal-typed member
/// fields carry the same literal value in the literal.
fn literal_matches_member<'ctx>(
    fields: &[(String, TVal<'ctx>)],
    member_fields: &[(String, Type)],
) -> bool {
    for (name, value) in fields {
        let Some((_, member_ty)) = member_fields.iter().find(|(n, _)| n == name) else {
            return false;
        };
        match (member_ty, &value.ty) {
            (Type::StrLit(want), Type::StrLit(got)) if want != got => return false,
            (Type::BoolLit(want), Type::BoolLit(got)) if want != got => return false,
            (Type::StrLit(_), Type::StrLit(_))
            | (Type::BoolLit(_), Type::BoolLit(_)) => {}
            _ => {}
        }
    }
    // Every non-nullable member field must be provided.
    for (name, member_ty) in member_fields {
        if !matches!(member_ty, Type::Nullable(_))
            && !fields.iter().any(|(n, _)| n == name)
        {
            return false;
        }
    }
    true
}

/// Whether a value of type `source` can be stored as union member
/// `member` (the checker's assignability, approximated for codegen's
/// member choice).
fn union_member_matches(source: &Type, member: &Type, gen: &Gen<'_, '_>) -> bool {
    if source == member {
        return true;
    }
    match (source, member) {
        (Type::StrLit(a), Type::StrLit(b)) => a == b,
        (Type::BoolLit(a), Type::BoolLit(b)) => a == b,
        (s, m) if is_stringy(s) && is_stringy(m) => true,
        (s, m) if is_numeric(s) && is_numeric(m) => true,
        (Type::Bool, Type::Bool) => true,
        (Type::Named(..), Type::Named(..)) => {
            gen.is_ancestor(source, member) || gen.is_iface_type(member)
        }
        (Type::Object(_), Type::Named(..)) => gen.is_iface_type(member),
        (Type::Object(a), Type::Object(b)) => {
            b.iter().all(|(n, _)| a.iter().any(|(an, _)| an == n))
        }
        (Type::Null, Type::Nullable(_)) => true,
        (s, Type::Nullable(inner)) => union_member_matches(s, inner, gen),
        _ => false,
    }
}

/// Offset (relative to the union inline slot) of the heap pointer a
/// member value owns, if any.
fn union_child_rel(member: &Type) -> Option<u64> {
    if is_heap_type(member) {
        return Some(0);
    }
    if let Type::Nullable(inner) = member {
        if is_heap_type(inner) {
            return Some(8);
        }
    }
    None
}

// ======================================================================
// Phase 6: member access helpers, Map/Set operations, iteration,
// `instanceof`
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// Find a static method implementation by class and method name
    /// (any instantiation; the non-generic one is preferred).
    fn find_static_fn(&self, class: &str, name: &str) -> Option<FnInfo<'ctx>> {
        let mut fallback = None;
        for ((c, akey, m), info) in &self.static_fns {
            if c == class && m == name {
                if akey.is_empty() {
                    return Some(info.clone());
                }
                fallback = Some(info.clone());
            }
        }
        fallback
    }

    /// `super.method(...)`: statically dispatch to the parent class's
    /// implementation with the current `this`.
    fn gen_super_method_call(
        &mut self,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        // (MIR: `this` is read from the current body's locals.)
        let Some((cname, cargs)) = self.current_class.clone() else {
            return err(span, "`super` is only available inside a class method".to_string());
        };
        let decl = self.class_decls[&cname];
        let Some(extends) = &decl.extends else {
            return err(span, format!("class `{cname}` has no parent class"));
        };
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(cargs.iter().cloned())
            .collect();
        let parent_ty = resolve_type_expr_as(extends, &self.aliases, &subst);
        let Type::Named(pname, pargs) = parent_ty else {
            return err(span, "the parent of a class must be a class".to_string());
        };
        self.ensure_class_instance(&pname, &pargs, span)?;
        let entry = self
            .class_methods
            .get(&(pname.clone(), args_key(&pargs)))
            .and_then(|m| m.get(method))
            .cloned()
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("parent class `{pname}` has no method `{method}`"),
                span,
            })?;
        let info = self.ensure_method_decl(&entry)?;
        let this_local = self.w_this.ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "`this` is not available here".to_string(),
            span,
        })?;
        let this_val = self.val_of(this_local, span)?;
        let this_ptr = self.expect_heap(&this_val, span)?;
        self.gen_direct_method_call(this_ptr, &info.info, arguments, span)
    }

    /// The declared type of a named field of a shape/class/interface
    /// value.
    /// The type of field `name` on `ty`, or None when the type does
    /// not declare it. (Union member access uses this per member: the
    /// checker's expr_types cannot be trusted for member expressions,
    /// which share their span start with the object expression.)
    fn type_field_ty(&mut self, ty: &Type, name: &str, span: Span) -> GResult<Option<Type>> {
        match ty {
            Type::Object(fields) => Ok(fields
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t.clone())),
            Type::Tuple(fields) => Ok(name
                .parse::<usize>()
                .ok()
                .and_then(|i| fields.get(i).cloned())),
            Type::Named(class, args) if self.class_decls.contains_key(class) => {
                let layout = self.class_layout(class, args, span)?;
                Ok(layout
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .map(|f| f.ty.clone()))
            }
            Type::Named(iface, args) if self.interface_decls.contains_key(iface) => {
                let layout = self.iface_layout(iface, args, span)?;
                Ok(layout
                    .fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, t)| t.clone()))
            }
            _ => Ok(None),
        }
    }

    /// The return type of method `name` on `ty`, or None when the
    /// type has no such method.
    fn type_method_ret(&mut self, ty: &Type, name: &str, span: Span) -> GResult<Option<Type>> {
        match ty {
            Type::Object(fields) => Ok(fields.iter().find(|(n, _)| n == name).and_then(
                |(_, t)| match t {
                    Type::Function(_, ret) => Some((**ret).clone()),
                    _ => None,
                },
            )),
            Type::Named(class, args) if self.class_decls.contains_key(class) => {
                self.ensure_class_instance(class, args, span)?;
                Ok(self
                    .class_methods
                    .get(&(class.clone(), args_key(args)))
                    .and_then(|ms| ms.get(name))
                    .map(|entry| entry.ret.clone()))
            }
            Type::Named(iface, args) if self.interface_decls.contains_key(iface) => {
                let layout = self.iface_layout(iface, args, span)?;
                Ok(layout
                    .methods
                    .iter()
                    .find(|m| m.name == name)
                    .map(|m| m.ret.clone()))
            }
            _ => Ok(None),
        }
    }

    fn member_field_ty(
        &mut self,
        value: &TVal<'ctx>,
        name: &str,
        span: Span,
    ) -> GResult<Type> {
        self.type_field_ty(&value.ty, name, span)?
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("type `{}` has no field `{name}`", value.ty),
                span,
            })
    }

    /// Store a value into a named field of a shape/class/interface
    /// value (converting to the field's type, releasing the old
    /// content).
    fn store_named_field(
        &mut self,
        value: &TVal<'ctx>,
        name: &str,
        field_value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        match &value.ty {
            Type::Object(_) | Type::Tuple(_) => {
                let key = self.layout_key_for(&value.ty, span)?;
                let layout = self.layouts.get(&key).cloned().unwrap();
                let field = layout
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("type `{}` has no field `{name}`", value.ty),
                        span,
                    })?;
                let obj = self.expect_heap(value, span)?;
                self.store_field(obj, &field, field_value, span)
            }
            Type::Named(class, args) if self.class_decls.contains_key(class) => {
                let layout = self.class_layout(class, args, span)?;
                let field = layout
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("class `{class}` has no field `{name}`"),
                        span,
                    })?;
                let obj = self.expect_heap(value, span)?;
                self.store_field(obj, &field, field_value, span)
            }
            Type::Named(iface, args) if self.interface_decls.contains_key(iface) => {
                let layout = self.iface_layout(iface, args, span)?;
                let Some(index) = layout.fields.iter().position(|(n, _)| n == name) else {
                    return err(span, format!("interface `{iface}` has no field `{name}`"));
                };
                let field_ty = layout.fields[index].1.clone();
                let obj = self.expect_heap(value, span)?;
                let vtable = self.load_ptr_at(obj, IFACE_VTABLE_OFF, span)?;
                let data = self.load_ptr_at(obj, IFACE_DATA_OFF, span)?;
                let offset = self.load_u64_at(vtable, (index as u64) * 8, span)?;
                let ptr = self.gep_dyn(data, offset, span)?;
                let converted = self.convert(field_value, &field_ty, span)?;
                self.store_element(&field_ty, ptr, &converted, true, span)?;
                self.consume_temp(&converted);
                Ok(())
            }
            _ => err(span, format!("type `{}` has no field `{name}`", value.ty)),
        }
    }


    /// Store a key value into a fresh stack slot for a runtime
    /// Map/Set call. The key's temporary is NOT consumed: the
    /// runtime only reads the key for lookups, and retains its own
    /// reference when inserting — either way the caller's reference
    /// is released at frame end like any other borrowed value.
    fn map_key_buf(
        &mut self,
        key_ty: &Type,
        key: TVal<'ctx>,
        span: Span,
    ) -> GResult<PointerValue<'ctx>> {
        let key = self.convert(key, key_ty, span)?;
        let (size, _) = elem_layout(key_ty).unwrap_or((8, EK_HEAP));
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "map.key", span)?;
        self.store_element(key_ty, buf, &key, false, span)?;
        Ok(buf)
    }

    /// `map.get(key)`: the value wrapped in a nullable, or null.
    fn map_get(
        &mut self,
        map: PointerValue<'ctx>,
        key_ty: &Type,
        val_ty: &Type,
        key: TVal<'ctx>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let key_buf = self.map_key_buf(key_ty, key, span)?;
        let (val_size, _) = elem_layout(val_ty).unwrap_or((8, EK_HEAP));
        let val_buf = self.entry_alloca_bytes(val_size.max(1) as u32, "map.val", span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let found = self
            .call_runtime(
                "eris_map_get",
                Some(self.context.i8_type().into()),
                &[pt, pt, pt],
                &[map.into(), key_buf.into(), val_buf.into()],
                span,
            )?
            .unwrap()
            .into_int_value();
        let present = be(
            self.builder.build_int_compare(
                IntPredicate::NE,
                found,
                self.context.i8_type().const_zero(),
                "map.found",
            ),
            span,
        )?;
        // Collapses (`Type::nullable`), as in array `pop`/`at`: a
        // nullable value type is already the result shape.
        let result_ty = Type::nullable(val_ty.clone());
        let slots = self.leaf_slots(&result_ty, "map.get", span)?;
        let some_bb = self.append_block("map.some");
        let none_bb = self.append_block("map.none");
        let end_bb = self.append_block("map.end");
        be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
        self.builder.position_at_end(some_bb);
        // The runtime's copy into `val_buf` owns a fresh reference for
        // heap values; the load takes it over.
        let piece = self.load_element(val_ty, val_buf, false, span)?;
        // A nullable value type's loaded value is already in result
        // shape; `wrap_nullable` would wrap it a second time and
        // report a stored null as present.
        let wrapped = if matches!(val_ty, Type::Nullable(_)) {
            piece
        } else {
            self.wrap_nullable(piece, &result_ty)
        };
        self.store_leaves(&slots, &wrapped.val, span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(none_bb);
        let absent = self.zero_val(&result_ty);
        self.store_leaves(&slots, &absent.val, span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(end_bb);
        self.load_result_slots(&slots, &result_ty, span)
    }

    /// Method calls on Map/Set values.
    fn map_set_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let ptr = self.expect_heap(&obj, span)?;
        let arg = |me: &Self, i: usize| -> GResult<LocalId> {
            let _ = me;
            match arguments.get(i) {
                Some(MirCallArg::Value(id)) => Ok(*id),
                _ => err(span, format!("missing argument for `.{method}`")),
            }
        };
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let bool_result = |me: &mut Self, raw: IntValue<'ctx>| -> GResult<TVal<'ctx>> {
            let _ = me;
            let b = be(
                me.builder.build_int_compare(
                    IntPredicate::NE,
                    raw,
                    me.context.i8_type().const_zero(),
                    "map.pred",
                ),
                span,
            )?;
            Ok(TVal::plain(Type::Bool, Val::Scalar(b.into())))
        };
        match (&obj.ty, method) {
            (Type::Map(key_ty, val_ty), "get") => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                let key = self.val_of(arg(self, 0)?, span)?;
                self.map_get(ptr, &key_ty, &val_ty, key, span)
            }
            (Type::Map(key_ty, val_ty), "set") => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                let key = self.val_of(arg(self, 0)?, span)?;
                let key_buf = self.map_key_buf(&key_ty, key, span)?;
                let value = self.val_of(arg(self, 1)?, span)?;
                let value = self.convert(value, &val_ty, span)?;
                let (val_size, _) = elem_layout(&val_ty).unwrap_or((8, EK_HEAP));
                let val_buf = self.entry_alloca_bytes(val_size.max(1) as u32, "map.val", span)?;
                self.store_element(&val_ty, val_buf, &value, false, span)?;
                // `eris_map_set` retains the value for the map; the
                // caller's temporary is released at frame end.
                self.call_runtime(
                    "eris_map_set",
                    None,
                    &[pt, pt, pt],
                    &[ptr.into(), key_buf.into(), val_buf.into()],
                    span,
                )?;
                Ok(obj)
            }
            (Type::Map(key_ty, _), "has") | (Type::Set(key_ty), "has") => {
                let key_ty = (**key_ty).clone();
                let key = self.val_of(arg(self, 0)?, span)?;
                let key_buf = self.map_key_buf(&key_ty, key, span)?;
                let raw = self
                    .call_runtime(
                        "eris_map_has",
                        Some(self.context.i8_type().into()),
                        &[pt, pt],
                        &[ptr.into(), key_buf.into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value();
                bool_result(self, raw)
            }
            (Type::Map(key_ty, _), "delete") | (Type::Set(key_ty), "delete") => {
                let key_ty = (**key_ty).clone();
                let key = self.val_of(arg(self, 0)?, span)?;
                let key_buf = self.map_key_buf(&key_ty, key, span)?;
                let raw = self
                    .call_runtime(
                        "eris_map_delete",
                        Some(self.context.i8_type().into()),
                        &[pt, pt],
                        &[ptr.into(), key_buf.into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value();
                bool_result(self, raw)
            }
            (Type::Map(..), "clear") | (Type::Set(_), "clear") => {
                self.call_runtime("eris_map_clear", None, &[pt], &[ptr.into()], span)?;
                Ok(obj)
            }
            (Type::Set(elem_ty), "add") => {
                let elem_ty = (**elem_ty).clone();
                let value = self.val_of(arg(self, 0)?, span)?;
                let key_buf = self.map_key_buf(&elem_ty, value, span)?;
                let raw = self
                    .call_runtime(
                        "eris_set_add",
                        Some(self.context.i8_type().into()),
                        &[pt, pt],
                        &[ptr.into(), key_buf.into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value();
                bool_result(self, raw)
            }
            (Type::Map(key_ty, val_ty), "forEach") => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                let cb_local = arg(self, 0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                self.map_for_each(ptr, &key_ty, Some(&val_ty), &cb, cb_decl, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            (Type::Set(elem_ty), "forEach") => {
                let elem_ty = (**elem_ty).clone();
                let cb_local = arg(self, 0)?;
                let cb = self.val_of(cb_local, span)?;
                let cb_decl = self.w_local_decl.get(&cb_local).copied();
                self.map_for_each(ptr, &elem_ty, None, &cb, cb_decl, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            _ => unsupported(span, &format!("method `.{method}` on this type")),
        }
    }

    /// `Map.forEach` / `Set.forEach`: an index loop over the
    /// runtime's insertion-ordered entries (the same walk as
    /// `for-of`), invoking the callback with (value, key) for maps
    /// and (value, value) for sets, as in JS.
    fn map_for_each(
        &mut self,
        map: PointerValue<'ctx>,
        key_ty: &Type,
        val_ty: Option<&Type>,
        cb: &TVal<'ctx>,
        cb_decl: Option<usize>,
        span: Span,
    ) -> GResult<()> {
        let i64ty = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64ty.into(), "foreach.idx", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
        let (key_size, _) = elem_layout(key_ty).unwrap_or((8, EK_HEAP));
        let key_buf = self.entry_alloca_bytes(key_size.max(1) as u32, "foreach.key", span)?;
        let val_buf = match val_ty {
            Some(v) => {
                let (val_size, _) = elem_layout(v).unwrap_or((8, EK_HEAP));
                Some(self.entry_alloca_bytes(val_size.max(1) as u32, "foreach.val", span)?)
            }
            None => None,
        };
        let cond_bb = self.append_block("foreach.cond");
        let body_bb = self.append_block("foreach.body");
        let incr_bb = self.append_block("foreach.incr");
        let end_bb = self.append_block("foreach.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let idx = be(self.builder.build_load(i64ty, idx_slot, "idx"), span)?.into_int_value();
        let len = self.load_u64_at(map, MAP_LEN_OFF, span)?;
        let has = be(
            self.builder.build_int_compare(IntPredicate::SLT, idx, len, "foreach.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let val_arg: BasicMetadataValueEnum<'ctx> = match val_buf {
            Some(buf) => buf.into(),
            None => self.ptr_type().const_null().into(),
        };
        self.call_runtime(
            "eris_map_entry_at",
            Some(self.context.i8_type().into()),
            &[pt, i64t, pt, pt],
            &[map.into(), idx.into(), key_buf.into(), val_arg],
            span,
        )?;
        // `eris_map_entry_at` retains the key (and value); the loads
        // below take over those references, and the callback receives
        // them borrowed.
        let key_value = self.load_element(key_ty, key_buf, false, span)?;
        let result = match val_ty {
            Some(v) => {
                let val_value = self.load_element(v, val_buf.unwrap(), false, span)?;
                self.call_callback(cb.clone(), cb_decl, &[val_value, key_value], span)?
            }
            None => {
                self.call_callback(cb.clone(), cb_decl, &[key_value.clone(), key_value], span)?
            }
        };
        if result.temp.is_some() {
            self.release_val(&result, span)?;
            self.consume_temp(&result);
        }
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(incr_bb), span)?;
        }
        self.builder.position_at_end(incr_bb);
        let idx = be(self.builder.build_load(i64ty, idx_slot, "idx"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(idx, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        Ok(())
    }


    /// Whether class `class_name` (or an ancestor) declares
    /// `implements <iface>` (by interface name).
    fn class_implements(&self, class_name: &str, iface: &str) -> bool {
        let mut current = Some(class_name.to_string());
        for _ in 0..64 {
            let Some(name) = current.take() else { return false };
            let Some(decl) = self.class_decls.get(&name) else { return false };
            for implemented in &decl.implements {
                if let Type::Named(n, _) =
                    resolve_type_expr_as(implemented, &self.aliases, &HashMap::new())
                {
                    if n == iface {
                        return true;
                    }
                }
            }
            current = match &decl.extends {
                Some(extends) => match resolve_type_expr_as(
                    extends,
                    &self.aliases,
                    &HashMap::new(),
                ) {
                    Type::Named(n, _) => Some(n),
                    _ => None,
                },
                None => None,
            };
        }
        false
    }

}

// ======================================================================
// MIR-driven generation (Phase 7.5). Everything below consumes only
// the MIR program: declaration tables, the body walker, and the
// operation emitters. Ownership points arrive as explicit MIR
// statements; the value-level helpers above (conversions, layouts,
// runtime calls) are shared unchanged.
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// Populate the declaration tables from the MIR program.
    fn scan_program(&mut self) {
        for class in &self.mir.classes {
            self.class_decls.insert(class.name.clone(), class);
        }
        for iface in &self.mir.interfaces {
            self.interface_decls.insert(iface.name.name.clone(), iface);
        }
        for alias in &self.mir.aliases {
            self.aliases.insert(alias.name.name.clone(), alias);
        }
        // Class ids in declaration order, then the subclass sets used
        // by `instanceof`.
        let mut names: Vec<String> = self.class_decls.keys().cloned().collect();
        names.sort();
        for (i, name) in names.iter().enumerate() {
            self.class_ids.insert(name.clone(), (i + 1) as u64);
        }
        let all: Vec<(String, Option<String>)> = self
            .class_decls
            .iter()
            .map(|(name, decl)| {
                let parent = decl.extends.as_ref().and_then(|e| match &e.kind {
                    eris_parser::TypeExprKind::Named { name, .. } => Some(name.clone()),
                    _ => None,
                });
                (name.clone(), parent)
            })
            .collect();
        for (name, _) in &all {
            let mut set = vec![self.class_ids[name]];
            for (other, _) in &all {
                if other == name {
                    continue;
                }
                // Walk other's ancestry looking for `name`.
                let mut current = other.clone();
                let mut seen = std::collections::HashSet::new();
                while seen.insert(current.clone()) {
                    match all.iter().find(|(n, _)| n == &current).and_then(|(_, p)| p.clone()) {
                        Some(parent) => {
                            if parent == *name {
                                set.push(self.class_ids[other]);
                                break;
                            }
                            current = parent;
                        }
                        None => break,
                    }
                }
            }
            self.class_id_sets.insert(name.clone(), set);
        }
    }

    /// (param names, param types, param defaults, rest index, return
    /// type) of a MIR function declaration under a type substitution.
    /// Mirrors the old `signature_of`/`fn_signature`: parameter types
    /// come from annotations, else from the default expression's type
    /// (the default body's recorded result type); the return type
    /// comes from the annotation, else the body's recorded type.
    fn mir_fn_info(
        &mut self,
        decl_idx: usize,
        subst: &HashMap<String, Type>,
        span: Span,
    ) -> GResult<(Vec<String>, Vec<Type>, Vec<Option<BodyId>>, Option<usize>, Type)> {
        let saved = std::mem::replace(&mut self.type_subst, subst.clone());
        let result = (|| {
            let decl = &self.mir.fn_decls[decl_idx];
            let mut param_names = Vec::new();
            let mut param_tys = Vec::new();
            let mut param_defaults = Vec::new();
            let mut rest = None;
            for (i, param) in decl.params.iter().enumerate() {
                if param.rest {
                    rest = Some(i);
                }
                let ty = if let Some(annotation) = &param.ty {
                    self.resolve_type(annotation)
                } else if let Some(default) = param.default {
                    let raw = self
                        .mir
                        .bodies[default]
                        .result_ty
                        .clone()
                        .unwrap_or(Type::Never);
                    subst_type_map(&raw, subst)
                } else {
                    return err(
                        param.span,
                        "cannot determine the type of this parameter".to_string(),
                    );
                };
                param_names.push(match &param.pattern {
                    eris_parser::Pattern::Identifier(ident) => ident.name.clone(),
                    _ => String::new(),
                });
                param_tys.push(ty);
                param_defaults.push(param.default);
            }
            let ret = if let Some(annotation) = &decl.return_type {
                let resolved = self.resolve_type(annotation);
                // An async function may be annotated with the caller-
                // visible `Promise<T>` (TS style) or the plain payload
                // type `T`; either way this is the payload type.
                // Callers re-wrap in `Promise` for async declarations.
                // Mirrors the unwrap in MIR's `fn_signature`.
                if decl.is_async {
                    match resolved {
                        Type::Named(name, mut args)
                            if name == "Promise" && args.len() == 1 =>
                        {
                            args.remove(0)
                        }
                        other => other,
                    }
                } else {
                    resolved
                }
            } else if let Some(body) = decl.body {
                let raw = self.mir.bodies[body].ret_ty.clone();
                subst_type_map(&raw, subst)
            } else {
                Type::Void
            };
            Ok((param_names, param_tys, param_defaults, rest, ret))
        })();
        self.type_subst = saved;
        let _ = span;
        result
    }

    /// Declare a plain function (or bind a native declaration to its
    /// runtime symbol), mirroring the old `declare_function`.
    fn declare_decl(&mut self, decl_idx: usize) -> GResult<()> {
        let decl = &self.mir.fn_decls[decl_idx];
        let Some(name) = decl.name.clone() else {
            return Ok(()); // anonymous; only reachable as a value
        };
        let empty_subst: HashMap<String, Type> = HashMap::new();
        let (param_names, param_tys, param_defaults, rest, mut ret) =
            self.mir_fn_info(decl_idx, &empty_subst, decl.span)?;
        if decl.is_async {
            // The declared LLVM function is the task *create*
            // function; callers receive the task's promise.
            ret = Type::Named("Promise".to_string(), vec![ret]);
        }
        if decl.is_native && name.starts_with("c$") {
            // Phase 9: an imported C function binds directly to its
            // C symbol with a C-ABI signature (no Eris frame, no
            // out-parameters); calls go through `gen_c_call`.
            let Some(cinfo) = self.mir.c_functions.get(&name).cloned() else {
                return err(
                    decl.span,
                    format!("internal: no C binding recorded for `{name}`"),
                );
            };
            let ty = self.c_fn_type(&param_tys, &ret, cinfo.variadic);
            let llvm = match self.module.get_function(&cinfo.symbol) {
                Some(existing) => existing,
                None => self.module.add_function(&cinfo.symbol, ty, None),
            };
            let info = FnInfo {
                llvm,
                name: cinfo.symbol.clone(),
                param_names,
                param_tys,
                param_defaults,
                ret,
                rest,
            };
            self.fn_infos.insert(decl_idx, info);
            return Ok(());
        }
        if decl.is_native {
            // A native declaration (std-internal, see std/README.md)
            // binds directly to a runtime entry point: the LLVM
            // function *is* the runtime symbol, and calls go through
            // the ordinary plain-call path (frame push/pop included).
            let Some((symbol, display)) = native_symbol(&name) else {
                return err(
                    decl.span,
                    format!("no native implementation is bound to `{name}` (internal std binding)"),
                );
            };
            let ty = self.llvm_fn_type(&param_tys, &ret);
            let llvm = match self.module.get_function(symbol) {
                Some(existing) => existing,
                None => self.module.add_function(symbol, ty, None),
            };
            let info = FnInfo {
                llvm,
                name: display.to_string(),
                param_names,
                param_tys,
                param_defaults,
                ret,
                rest,
            };
            self.fn_infos.insert(decl_idx, info);
            return Ok(());
        }
        let llvm_name = format!("eris_fn_{name}_{}", self.fn_counter);
        self.fn_counter += 1;
        let ty = self.llvm_fn_type(&param_tys, &ret);
        let info = FnInfo {
            llvm: self.module.add_function(&llvm_name, ty, None),
            name: name.clone(),
            param_names,
            param_tys,
            param_defaults,
            ret,
            rest,
        };
        self.fn_infos.insert(decl_idx, info);
        Ok(())
    }

    fn generate(&mut self) -> GResult<()> {
        self.scan_program();

        // Emit the frame-stack support unconditionally: the runtime
        // references the accessors from its exception paths, which
        // are linked into every program — including programs whose
        // own code contains no user-function call (and therefore no
        // frame push) at all.
        self.ensure_frame_support(self.mir.span)?;

        // Declare every plain (non-method, non-generic) function up
        // front; bodies are generated when the walk reaches their
        // declaration (GenFnBody), mirroring the old two-level scheme
        // where blocks declared their functions at block entry.
        // Closure bodies (an environment prefix) are excluded: they
        // are generated through the closure queue instead.
        for idx in 0..self.mir.fn_decls.len() {
            let decl = &self.mir.fn_decls[idx];
            if decl.is_method || !decl.type_params.is_empty() {
                continue;
            }
            if let Some(body) = decl.body {
                if matches!(self.mir.bodies[body].prefix, eris_mir::BodyPrefix::Env) {
                    continue;
                }
            }
            self.declare_decl(idx)?;
        }
        // Declare non-generic classes up front (layouts, method and
        // constructor declarations, static fields) so code anywhere
        // in the program can use them; bodies follow at the class's
        // GenClassBodies point in `main`.
        self.declaring_phase = true;
        let class_names: Vec<String> = self.class_decls.keys().cloned().collect();
        for name in &class_names {
            let decl = self.class_decls[name];
            if decl.type_params.is_empty() {
                self.ensure_class_instance(name, &[], self.mir.span)?;
            }
        }
        self.declaring_phase = false;
        // Pre-create top-level variables as globals so function bodies
        // generated below can reference them; `main` fills in the
        // initializers in statement order.
        for global in &self.mir.globals {
            let gname = format!("eris_global_{}", global.name);
            let var = self.make_var_slots(&global.ty, &global.name, global.span, Some(&gname))?;
            self.globals.insert(global.name.clone(), var);
        }

        // The main function. It takes the C (argc, argv) pair so the
        // runtime can offer the arguments to `std:process`.
        let i32t = self.context.i32_type();
        let pt_main: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i32_main: BasicTypeEnum<'ctx> = i32t.into();
        let main_fn = self.module.add_function(
            "main",
            i32t.fn_type(&[i32_main.into(), pt_main.into()], false),
            None,
        );
        let info = FnInfo {
            llvm: main_fn,
            name: "main".to_string(),
            param_names: Vec::new(),
            param_tys: Vec::new(),
            param_defaults: Vec::new(),
            ret: Type::Int32,
            rest: None,
        };
        if self.mir.bodies[self.mir.main].is_async {
            // Phase 8: main itself runs as a task (the transform
            // marks it async whenever the program uses async, so
            // posted tasks are driven to completion). LLVM main
            // creates the main task, drives the scheduler, and maps
            // the outcome onto the process exit: rejection rethrows
            // (uncaught → exit 1), deadlock exits 2.
            let span = self.mir.span;
            self.ensure_resume_trampoline(span)?;
            let create_fn = self.module.add_function(
                "__eris_main_task",
                self.ptr_type().fn_type(&[], false),
                None,
            );
            let create_info = FnInfo {
                llvm: create_fn,
                name: "main".to_string(),
                param_names: Vec::new(),
                param_tys: Vec::new(),
                param_defaults: Vec::new(),
                ret: Type::Named("Promise".to_string(), vec![Type::Void]),
                rest: None,
            };
            self.gen_async_body(self.mir.main, &create_info, HashMap::new(), None)?;
            let saved_block = self.builder.get_insert_block();
            let saved_fn = std::mem::replace(&mut self.current_fn, Some(main_fn));
            let entry = self.context.append_basic_block(main_fn, "entry");
            self.builder.position_at_end(entry);
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let i32b: BasicTypeEnum<'ctx> = i32t.into();
            let argc = main_fn.get_nth_param(0).unwrap();
            let argv = main_fn.get_nth_param(1).unwrap();
            self.call_runtime(
                "eris_process_init_args",
                None,
                &[i32b, pt],
                &[argc.into(), argv.into()],
                span,
            )?;
            let promise = be(
                self.builder.build_call(create_fn, &[], "main.task"),
                span,
            )?
            .try_as_basic_value()
            .basic()
            .unwrap()
            .into_pointer_value();
            // Hold the promise across the drive (finishing the
            // task releases the frame's own reference).
            self.call_retain(promise, span)?;
            let drive = self
                .call_runtime("eris_sched_drive", Some(i32b), &[], &[], span)?
                .unwrap()
                .into_int_value();
            let is_dead = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    drive,
                    i32t.const_int(2, false),
                    "main.dead?",
                ),
                span,
            )?;
            let dead_bb = self.context.append_basic_block(main_fn, "main.deadlock");
            let check_bb = self.context.append_basic_block(main_fn, "main.check");
            be(self.builder.build_conditional_branch(is_dead, dead_bb, check_bb), span)?;
            self.builder.position_at_end(dead_bb);
            be(self.builder.build_return(Some(&i32t.const_int(2, false))), span)?;
            self.builder.position_at_end(check_bb);
            let (status, s0, _) = self.poll_promise(promise, span)?;
            let rej_bb = self.context.append_basic_block(main_fn, "main.rejected");
            let ok_bb = self.context.append_basic_block(main_fn, "main.done");
            be(
                self.builder.build_switch(
                    status,
                    ok_bb,
                    &[(i32t.const_int(2, false), rej_bb)],
                ),
                span,
            )?;
            self.builder.position_at_end(rej_bb);
            let err_ptr = be(
                self.builder.build_int_to_ptr(s0, self.ptr_type(), "main.err"),
                span,
            )?;
            self.call_runtime("eris_throw", None, &[pt], &[err_ptr.into()], span)?;
            be(self.builder.build_unreachable(), span)?;
            self.builder.position_at_end(ok_bb);
            self.call_release(promise, span)?;
            be(self.builder.build_return(Some(&i32t.const_zero())), span)?;
            self.current_fn = saved_fn;
            if let Some(block) = saved_block {
                self.builder.position_at_end(block);
            }
            self.drain_closures()?;
            self.gen_export_wrappers()?;
            return Ok(());
        }
        self.w_main_preamble = true;
        self.gen_mir_body(self.mir.main, &info, HashMap::new(), None)?;
        self.drain_closures()?;
        self.gen_export_wrappers()?;
        Ok(())
    }

    /// Phase 9 (export direction): for each name the CLI marked as
    /// exported, generate a C-ABI wrapper under the plain symbol:
    /// C arguments convert to Eris values (a `const char*` becomes
    /// a `string`), the Eris function runs, and the result converts
    /// back (a `string` result becomes a malloc'd `char*` the C
    /// caller frees with `free`).
    fn gen_export_wrappers(&mut self) -> GResult<()> {
        let exports = self.shared_exports.clone();
        for (symbol, local) in &exports {
            let Some(decl_idx) = self.mir.fn_decls.iter().position(|d| {
                d.name.as_deref() == Some(local.as_str()) && !d.is_method && !d.is_native
            }) else {
                return err(
                    self.mir.span,
                    format!("exported function `{local}` is not a plain function"),
                );
            };
            let Some(info) = self.fn_infos.get(&decl_idx).cloned() else {
                return err(
                    self.mir.span,
                    format!("exported function `{local}` was not declared"),
                );
            };
            self.gen_export_wrapper(symbol, &info)?;
        }
        Ok(())
    }

    fn gen_export_wrapper(&mut self, symbol: &str, info: &FnInfo<'ctx>) -> GResult<()> {
        let span = self.mir.span;
        let exportable = |ty: &Type| {
            is_numeric(ty)
                || matches!(
                    ty,
                    Type::Bool
                        | Type::Char32
                        | Type::Pointer(_)
                        | Type::CString
                        | Type::ValueStruct(..)
                        | Type::String
                        | Type::StringView
                        | Type::Void
                )
        };
        for ty in info.param_tys.iter().chain(std::iter::once(&info.ret)) {
            if !exportable(ty) {
                return err(
                    span,
                    format!(
                        "type `{ty}` cannot cross the C boundary in an exported \
                         function; use scalars, `string`, `ptr<T>`, `cstr`, or \
                         value types"
                    ),
                );
            }
        }
        let c_param_tys: Vec<Type> = info
            .param_tys
            .iter()
            .map(|ty| match ty {
                Type::String | Type::StringView => Type::CString,
                other => other.clone(),
            })
            .collect();
        let c_ret = match &info.ret {
            Type::String | Type::StringView => Type::CString,
            other => other.clone(),
        };
        let fn_ty = self.c_fn_type(&c_param_tys, &c_ret, false);
        let f = self.module.add_function(symbol, fn_ty, None);
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_name = self.current_fn_name.clone();
        self.current_fn = Some(f);
        self.current_fn_name = symbol.to_string();
        let entry = self.context.append_basic_block(f, "entry");
        self.builder.position_at_end(entry);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let raw_params: Vec<BasicValueEnum<'ctx>> = f.get_param_iter().collect();
        let mut call_args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let out_slots = self.prepare_out_args(&mut call_args, &info.ret, span)?;
        let mut raw_idx = 0usize;
        for ty in info.param_tys.iter() {
            // A small all-integer struct arrives packed into
            // integer eightbytes (the SysV coercion).
            if let Some(pack) = self.c_int_pack_leaves(ty) {
                let leaves: Vec<BasicValueEnum<'ctx>> =
                    raw_params[raw_idx..raw_idx + pack.len()].to_vec();
                raw_idx += pack.len();
                let v = self.unpack_c_struct(&leaves, ty, span)?;
                for leaf in Self::flatten(&v.val) {
                    call_args.push(leaf.into());
                }
                continue;
            }
            let raw = raw_params[raw_idx];
            raw_idx += 1;
            let v = match ty {
                Type::String => {
                    let p = raw.into_pointer_value();
                    let len = self
                        .call_runtime("strlen", Some(i64t), &[pt], &[p.into()], span)?
                        .unwrap()
                        .into_int_value();
                    let s = self
                        .call_runtime(
                            "eris_str_new",
                            Some(pt),
                            &[pt, i64t],
                            &[p.into(), len.into()],
                            span,
                        )?
                        .unwrap()
                        .into_pointer_value();
                    TVal::plain(Type::String, Val::Heap(s))
                }
                Type::StringView => {
                    let p = raw.into_pointer_value();
                    let len = self
                        .call_runtime("strlen", Some(i64t), &[pt], &[p.into()], span)?
                        .unwrap()
                        .into_int_value();
                    TVal::plain(Type::StringView, Val::Str { ptr: p, len })
                }
                _ => TVal::plain(ty.clone(), Val::Scalar(raw)),
            };
            for leaf in Self::flatten(&v.val) {
                call_args.push(leaf.into());
            }
        }
        self.frame_push(symbol, span)?;
        let call = be(self.builder.build_call(info.llvm, &call_args, "xcall"), span)?;
        self.frame_pop(span)?;
        let result = self.finish_call(call, out_slots, &info.ret, span)?;
        match &info.ret {
            Type::Void => {
                be(self.builder.build_return(None), span)?;
            }
            Type::String | Type::StringView => {
                let (ptr, len) = self.str_bytes(&result, span)?;
                let buf = self
                    .call_runtime(
                        "eris_string_to_cstr",
                        Some(pt),
                        &[pt, i64t],
                        &[ptr.into(), len.into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                self.release_val(&result, span)?;
                be(self.builder.build_return(Some(&buf)), span)?;
            }
            _ => {
                if self.c_int_pack_leaves(&info.ret).is_some() {
                    // Return the struct packed into its integer
                    // eightbytes.
                    let leaves = self.pack_c_struct(&result, span)?;
                    if leaves.len() == 1 {
                        be(self.builder.build_return(Some(&leaves[0])), span)?;
                    } else {
                        let packed_ty = match leaves[0] {
                            BasicValueEnum::IntValue(a) => {
                                let b = leaves[1].into_int_value();
                                self.context.struct_type(&[a.get_type().into(), b.get_type().into()], false)
                            }
                            _ => unreachable!(),
                        };
                        let mut agg = packed_ty.const_zero();
                        for (j, leaf) in leaves.iter().enumerate() {
                            agg = be(
                                self.builder.build_insert_value(agg, *leaf, j as u32, "xret"),
                                span,
                            )?
                            .into_struct_value();
                        }
                        be(self.builder.build_return(Some(&agg)), span)?;
                    }
                } else {
                    let leaf = Self::flatten(&result.val).into_iter().next().ok_or_else(|| {
                        CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                            message: "internal: exported function has no return value".to_string(),
                            span,
                        }
                    })?;
                    be(self.builder.build_return(Some(&leaf)), span)?;
                }
            }
        }
        self.current_fn = saved_fn;
        self.current_fn_name = saved_name;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// Generate the constructor initializer function of a class
    /// instantiation (once per call site decision of the caller):
    /// the MIR ctor-init body (parent init, field initializers, the
    /// declared constructor body) under the class substitution.
    fn gen_ctor_init(&mut self, name: &str, args: &[Type], span: Span) -> GResult<()> {
        let key = (name.to_string(), args_key(args));
        let init_fn = self.ctor_inits[&key];
        let sig = self.ctor_sigs.get(&key).cloned().unwrap();
        let decl = self.class_decls[name];
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let info = FnInfo {
            llvm: init_fn,
            name: format!("new {name}"),
            param_names: sig.param_names.clone(),
            param_tys: sig.param_tys.clone(),
            param_defaults: sig.param_defaults.clone(),
            ret: Type::Void,
            rest: sig.rest,
        };
        match decl.ctor_init {
            Some(body) => self.gen_mir_body(
                body,
                &info,
                subst,
                Some((name.to_string(), args.to_vec())),
            ),
            None => {
                // No initializer body: an empty function.
                let saved_block = self.builder.get_insert_block();
                let saved_fn = self.current_fn;
                self.current_fn = Some(init_fn);
                let entry = self.context.append_basic_block(init_fn, "entry");
                self.builder.position_at_end(entry);
                be(self.builder.build_return(None), span)?;
                self.current_fn = saved_fn;
                if let Some(block) = saved_block {
                    self.builder.position_at_end(block);
                }
                Ok(())
            }
        }
    }

    // ------------------------------------------------------------------
    // The MIR body walker
    // ------------------------------------------------------------------

    /// The (substituted) type of a MIR local in the current body.
    fn local_ty(&self, id: LocalId) -> Type {
        let raw = &self.mir.bodies[self.w_body].locals[id].ty;
        self.subst_type(raw)
    }

    /// Ensure a local's storage exists, creating it on first use
    /// (entry-block allocas, exactly as the old lazy declarations).
    fn ensure_local(&mut self, id: LocalId, span: Span) -> GResult<()> {
        if self.w_locals[id].is_some() {
            return Ok(());
        }
        let (name, ty, kind) = {
            let local = &self.mir.bodies[self.w_body].locals[id];
            (
                local.name.clone(),
                self.subst_type(&local.ty),
                local.kind,
            )
        };
        let info = match kind {
            LocalKind::Slot => {
                let var = self.make_var_slots(&ty, name.as_deref().unwrap_or("v"), span, None)?;
                LocalInfo::Slot(var)
            }
            LocalKind::Cell => {
                let slot = self.entry_alloca(self.ptr_type().into(), "cell.ptr", span)?;
                LocalInfo::Cell { ty, ptr_slot: slot }
            }
        };
        self.w_locals[id] = Some(info);
        Ok(())
    }

    /// The `VarInfo` view of a local (for the store/load helpers).
    fn local_var(&mut self, id: LocalId, span: Span) -> GResult<VarInfo<'ctx>> {
        self.ensure_local(id, span)?;
        match self.w_locals[id].as_ref().unwrap() {
            LocalInfo::Slot(var) => Ok(var.clone()),
            LocalInfo::Cell { ty, ptr_slot } => {
                let ptr_slot = *ptr_slot;
                let ty = ty.clone();
                let cell = be(
                    self.builder.build_load(self.ptr_type(), ptr_slot, "cell"),
                    span,
                )?
                .into_pointer_value();
                Ok(VarInfo::boxed(ty, cell))
            }
        }
    }

    /// Load a local's value WITHOUT retaining (operand access): the
    /// returned value borrows the local's own temp-table entry, so
    /// the usual consume/release bookkeeping applies to it exactly as
    /// it did to the expression value that produced the local.
    fn val_of(&mut self, id: LocalId, span: Span) -> GResult<TVal<'ctx>> {
        let var = self.local_var(id, span)?;
        let val = if let Some(cell) = var.cell {
            if matches!(&var.ty, Type::Nullable(inner) if is_heap_type(inner)) {
                let ptr = self.load_ptr_at(cell, CELL_CHILD_OFF, span)?;
                TVal::plain(var.ty.clone(), Val::Heap(ptr))
            } else {
                let slot = self.cell_slot(cell, &var.ty, span)?;
                // Load through the element machinery without retain:
                // load_element with retain=false reads the slot's
                // leaves exactly like a variable load.
                self.load_element(&var.ty, slot, false, span)?
            }
        } else {
            let val = self.load_leaves(&var.ty, &var.slots, span)?;
            TVal::plain(var.ty.clone(), val)
        };
        let mut value = val;
        value.temp = self.w_local_temps.get(&id).copied();
        Ok(value)
    }

    /// Load a local's value WITH retain, registered as a fresh
    /// temporary (the `Copy` operation: the old `load_var`).
    fn copy_local(&mut self, id: LocalId, span: Span) -> GResult<TVal<'ctx>> {
        let var = self.local_var(id, span)?;
        self.load_var(&var, span)
    }

    /// Load a local's value with NO retain but registered as a fresh
    /// temporary, adopting a reference produced inside a branch (the
    /// old `load_result_slots_owned`).
    fn raw_load_local(&mut self, id: LocalId, span: Span) -> GResult<TVal<'ctx>> {
        let mut value = self.val_of(id, span)?;
        value.temp = None;
        Ok(self.reg_temp(value))
    }

    /// Materialise call arguments as values (the old `gen_args`):
    /// spread is an error here.
    fn mir_args(&mut self, args: &[MirCallArg], _span: Span) -> GResult<Vec<TVal<'ctx>>> {
        let mut out = Vec::new();
        for arg in args {
            match arg {
                MirCallArg::Value(id) => out.push(self.val_of(*id, _span)?),
                MirCallArg::Spread(_, sp) => return unsupported(*sp, "spread arguments"),
            }
        }
        Ok(out)
    }

    /// Release the statement-local temporaries produced since `mark`
    /// that are not owned by a MIR local (op-internal intermediates:
    /// conversions, wraps and unwraps performed inside one MIR
    /// operation). Locals keep their entries for their explicit MIR
    /// `Release` statements.
    fn release_stmt_temps(&mut self, mark: usize, span: Span) -> GResult<()> {
        if self.terminated() {
            // Nothing may be emitted into a terminated block; the
            // entries die with the body's temp table.
            for entry in self.temps.iter_mut().skip(mark) {
                entry.consumed = true;
            }
            return Ok(());
        }
        let linked: std::collections::HashSet<usize> =
            self.w_local_temps.values().copied().collect();
        let mut i = self.temps.len();
        while i > mark {
            i -= 1;
            if self.temps[i].consumed || linked.contains(&i) {
                continue;
            }
            let obj = self.temps[i].obj;
            self.temps[i].consumed = true;
            self.call_release(obj, span)?;
        }
        Ok(())
    }

    /// Generate a full MIR body as the body of the LLVM function in
    /// `info`, under `subst` / `class_ctx`. Mirrors the old
    /// `gen_body` state discipline.
    fn gen_mir_body(
        &mut self,
        body_id: BodyId,
        info: &FnInfo<'ctx>,
        subst: HashMap<String, Type>,
        class_ctx: Option<(String, Vec<Type>)>,
    ) -> GResult<()> {
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        let saved_ret = std::mem::replace(&mut self.ret_ty, info.ret.clone());
        let saved_out = self.ret_out.take();
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_subst = std::mem::replace(&mut self.type_subst, subst);
        let saved_class = std::mem::replace(&mut self.current_class, class_ctx);
        let saved_locals = std::mem::take(&mut self.w_locals);
        let saved_blocks = std::mem::take(&mut self.w_blocks);
        let saved_exc = std::mem::take(&mut self.w_exc);
        let saved_ltemps = std::mem::take(&mut self.w_local_temps);
        let saved_ldecl = std::mem::take(&mut self.w_local_decl);
        let saved_finfos = std::mem::take(&mut self.w_fn_infos);
        let saved_this = self.w_this.take();
        let saved_body = std::mem::replace(&mut self.w_body, body_id);
        let saved_splice = self.w_in_splice;
        self.w_in_splice = false;
        // A synchronous body never polls: clear any enclosing poll
        // state (bodies generated from inside a poll walk — e.g. a
        // constructor reached by `new` in an async function — are
        // plain functions with their own handler discipline).
        let saved_poll = self.w_poll.take();

        let result = self.gen_mir_body_inner(body_id, info);

        self.w_poll = saved_poll;

        self.w_locals = saved_locals;
        self.w_blocks = saved_blocks;
        self.w_exc = saved_exc;
        self.w_local_temps = saved_ltemps;
        self.w_local_decl = saved_ldecl;
        self.w_fn_infos = saved_finfos;
        self.w_this = saved_this;
        self.w_body = saved_body;
        self.w_in_splice = saved_splice;
        self.temps = saved_temps;
        self.ret_ty = saved_ret;
        self.ret_out = saved_out;
        self.type_subst = saved_subst;
        self.current_class = saved_class;
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        result
    }

    fn gen_mir_body_inner(&mut self, body_id: BodyId, info: &FnInfo<'ctx>) -> GResult<()> {
        let func = info.llvm;
        self.current_fn = Some(func);
        self.current_fn_name = info.name.clone();
        let (n_locals, prefix, this_local, capture_count, param_count, span) = {
            let body = &self.mir.bodies[body_id];
            (
                body.locals.len(),
                body.prefix.clone(),
                body.this_local,
                body.capture_count,
                body.param_count,
                body.span,
            )
        };
        self.w_locals = (0..n_locals).map(|_| None).collect();
        // Create the LLVM blocks up front (MIR block i -> LLVM block i).
        self.w_blocks = (0..self.mir.bodies[body_id].blocks.len())
            .map(|i| {
                if i == 0 {
                    self.context.append_basic_block(func, "entry")
                } else {
                    self.context.append_basic_block(func, "bb")
                }
            })
            .collect();
        self.builder.position_at_end(self.w_blocks[0]);

        // Bind the prefix (receiver / environment), the
        // out-parameters and the parameters, in LLVM parameter order
        // (the old gen_body order).
        let raw_params: Vec<BasicValueEnum<'ctx>> = func.get_param_iter().collect();
        let mut idx = 0usize;
        let prefix_len = match &prefix {
            eris_mir::BodyPrefix::None => 0,
            eris_mir::BodyPrefix::This => {
                let this_id = this_local.unwrap_or(0);
                let this_ty = self.local_ty(this_id);
                let this_ptr = raw_params[idx].into_pointer_value();
                idx += 1;
                let value = TVal::plain(this_ty.clone(), Val::Heap(this_ptr));
                self.bind_local(this_id, &this_ty, value, span)?;
                self.w_this = Some(this_id);
                1
            }
            eris_mir::BodyPrefix::Env => {
                let env = raw_params[idx].into_pointer_value();
                idx += 1;
                for i in 0..capture_count {
                    let ty = self.local_ty(i);
                    let cell = self.load_ptr_at(env, 64 + (i as u64) * 8, span)?;
                    self.ensure_local(i, span)?;
                    if let Some(LocalInfo::Cell { ptr_slot, .. }) = self.w_locals[i] {
                        be(self.builder.build_store(ptr_slot, cell), span)?;
                    }
                }
                0
            }
        };
        let _ = prefix_len;
        let ret_leaves = self.leaf_types(&info.ret).unwrap_or_default();
        if ret_leaves.len() > 1 {
            let mut outs = Vec::new();
            for _ in &ret_leaves {
                outs.push(raw_params[idx].into_pointer_value());
                idx += 1;
            }
            self.ret_out = Some(outs);
        }
        // Parameter locals follow the prefix/captures in order.
        let first_param = match &prefix {
            eris_mir::BodyPrefix::Env => capture_count,
            eris_mir::BodyPrefix::This => 1,
            eris_mir::BodyPrefix::None => 0,
        };
        for p in 0..param_count {
            let local = first_param + p;
            let pty = self.local_ty(local);
            let leaves = self.leaf_types(&pty).unwrap_or_default();
            let value = self.unflatten(&pty, &raw_params[idx..idx + leaves.len()]);
            idx += leaves.len();
            let value = TVal::plain(pty.clone(), value);
            self.bind_local(local, &pty, value, span)?;
        }

        if self.w_main_preamble {
            self.w_main_preamble = false;
            let argc = func.get_nth_param(0).unwrap();
            let argv = func.get_nth_param(1).unwrap();
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let i32b: BasicTypeEnum<'ctx> = self.context.i32_type().into();
            self.call_runtime(
                "eris_process_init_args",
                None,
                &[i32b, pt],
                &[argc.into(), argv.into()],
                span,
            )?;
        }

        self.walk_blocks(body_id)
    }

    // ------------------------------------------------------------------
    // Phase 8: async create/poll generation, payload marshaling
    // ------------------------------------------------------------------

    /// Whether a value of this type travels in a promise payload
    /// directly (two u64 slots), as opposed to boxed in a struct.
    fn payload_direct(&self, ty: &Type) -> bool {
        if matches!(ty, Type::Void) {
            return true;
        }
        if is_heap_type(ty) || matches!(ty, Type::Nullable(inner) if is_heap_type(inner)) {
            return true;
        }
        let Some(leaves) = self.leaf_types(ty) else {
            return false;
        };
        if leaves.len() > 2 {
            return false;
        }
        let bytes: u64 = leaves
            .iter()
            .map(|leaf| match leaf {
                BasicTypeEnum::IntType(t) => (t.get_bit_width() as u64).div_ceil(8),
                BasicTypeEnum::FloatType(t) => {
                    if t == &self.context.f32_type() { 4 } else { 8 }
                }
                BasicTypeEnum::PointerType(_) => 8,
                _ => 8,
            })
            .sum();
        bytes <= 16
    }

    /// The struct layout of a payload box for `ty`: a heap struct
    /// with a single field holding the value in element layout.
    fn payload_box_layout(&mut self, ty: &Type, span: Span) -> GResult<StructLayout<'ctx>> {
        let key = LayoutKey::Object(format!("payload\u{1}{ty}"));
        if let Some(layout) = self.layouts.get(&key) {
            return Ok(layout.clone());
        }
        let layout = Self::compute_layout(
            vec![("\u{1}v".to_string(), ty.clone())],
            STRUCT_FIELDS_OFF,
            0,
            false,
        );
        self.layouts.insert(key.clone(), layout.clone());
        let _ = span;
        Ok(layout)
    }

    /// Allocate a payload box for `ty` and store `value` into it
    /// (the value's references transfer to the box).
    fn payload_box(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<PointerValue<'ctx>> {
        let layout = self.payload_box_layout(&value.ty, span)?;
        let key = LayoutKey::Object(format!("payload\u{1}{}", value.ty));
        let obj = self.struct_alloc(&key, span)?;
        let field = layout.fields[0].clone();
        let ptr = self.gep_bytes(obj, field.offset, "payload.field", span)?;
        self.store_element(&field.ty, ptr, value, false, span)?;
        Ok(obj)
    }

    /// Marshal a value into promise payload slots: (slot0, slot1,
    /// mask) as i64 values plus a constant mask. The value's heap
    /// references transfer to the payload (the caller retains first
    /// when the value is borrowed and must stay alive).
    fn marshal_payload(
        &mut self,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<(inkwell::values::IntValue<'ctx>, inkwell::values::IntValue<'ctx>, u64)> {
        let i64t = self.context.i64_type();
        let zero = i64t.const_zero();
        let ty = value.ty.clone();
        if matches!(ty, Type::Void) {
            return Ok((zero, zero, 0));
        }
        if is_heap_type(&ty) || matches!(&ty, Type::Nullable(inner) if is_heap_type(inner)) {
            let ptr = self.expect_heap(value, span)?;
            let bits = be(self.builder.build_ptr_to_int(ptr, i64t, "payload.ptr"), span)?;
            return Ok((bits, zero, 1));
        }
        if !self.payload_direct(&ty) {
            let obj = self.payload_box(value, span)?;
            let bits = be(self.builder.build_ptr_to_int(obj, i64t, "payload.box"), span)?;
            return Ok((bits, zero, 1));
        }
        // Direct scalar payload: pack the leaves into two i64 slots.
        let leaves = Self::flatten(&value.val);
        let leaf_tys = self.leaf_types(&ty).unwrap_or_default();
        let mut slots = [zero, zero];
        let mut cursor = 0usize;
        for (leaf, leaf_ty) in leaves.iter().zip(leaf_tys.iter()) {
            match leaf_ty {
                BasicTypeEnum::IntType(t) if t.get_bit_width() == 128 => {
                    let v = leaf.into_int_value();
                    let lo = be(self.builder.build_int_truncate(v, i64t, "payload.lo"), span)?;
                    let shifted = be(
                        self.builder.build_right_shift(
                            v,
                            t.const_int(64, false),
                            false,
                            "payload.shr",
                        ),
                        span,
                    )?;
                    let hi = be(self.builder.build_int_truncate(shifted, i64t, "payload.hi"), span)?;
                    slots[cursor] = lo;
                    slots[cursor + 1] = hi;
                    cursor += 2;
                }
                BasicTypeEnum::IntType(t) => {
                    let v = leaf.into_int_value();
                    let bits = if t.get_bit_width() < 64 {
                        be(self.builder.build_int_z_extend(v, i64t, "payload.zext"), span)?
                    } else {
                        v
                    };
                    slots[cursor] = bits;
                    cursor += 1;
                }
                BasicTypeEnum::FloatType(t) => {
                    let v = leaf.into_float_value();
                    let bits = if *t == self.context.f32_type() {
                        let as_int = be(
                            self.builder.build_bit_cast(
                                v,
                                self.context.i32_type(),
                                "payload.f32",
                            ),
                            span,
                        )?
                        .into_int_value();
                        be(self.builder.build_int_z_extend(as_int, i64t, "payload.zext"), span)?
                    } else {
                        be(self.builder.build_bit_cast(v, i64t, "payload.f64"), span)?
                            .into_int_value()
                    };
                    slots[cursor] = bits;
                    cursor += 1;
                }
                BasicTypeEnum::PointerType(_) => {
                    let p = leaf.into_pointer_value();
                    let bits = be(self.builder.build_ptr_to_int(p, i64t, "payload.view"), span)?;
                    slots[cursor] = bits;
                    cursor += 1;
                }
                _ => {
                    return err(span, format!("internal: cannot marshal a `{ty}` payload"));
                }
            }
        }
        Ok((slots[0], slots[1], 0))
    }

    /// Extract a value of type `ty` from promise payload slots. Heap
    /// values are retained (the payload keeps its own references).
    fn unmarshal_payload(
        &mut self,
        ty: &Type,
        s0: inkwell::values::IntValue<'ctx>,
        s1: inkwell::values::IntValue<'ctx>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let i64t = self.context.i64_type();
        if matches!(ty, Type::Void) {
            return Ok(TVal::plain(Type::Void, Val::None));
        }
        if is_heap_type(ty) || matches!(ty, Type::Nullable(inner) if is_heap_type(inner)) {
            let ptr = be(self.builder.build_int_to_ptr(s0, self.ptr_type(), "payload.ptr"), span)?;
            self.call_retain(ptr, span)?;
            return Ok(TVal::plain(ty.clone(), Val::Heap(ptr)));
        }
        if !self.payload_direct(ty) {
            let layout = self.payload_box_layout(ty, span)?;
            let obj = be(self.builder.build_int_to_ptr(s0, self.ptr_type(), "payload.box"), span)?;
            let field = layout.fields[0].clone();
            let ptr = self.gep_bytes(obj, field.offset, "payload.field", span)?;
            let value = self.load_element(ty, ptr, true, span)?;
            self.call_release(obj, span)?;
            return Ok(value);
        }
        let slots = [s0, s1];
        let leaf_tys = self.leaf_types(ty).unwrap_or_default();
        let mut leaves: Vec<BasicValueEnum<'ctx>> = Vec::new();
        let mut cursor = 0usize;
        for leaf_ty in &leaf_tys {
            match leaf_ty {
                BasicTypeEnum::IntType(t) if t.get_bit_width() == 128 => {
                    let lo = slots[cursor];
                    let hi = slots[cursor + 1];
                    cursor += 2;
                    let lo128 = be(self.builder.build_int_z_extend(lo, *t, "payload.lo128"), span)?;
                    let hi128 = be(self.builder.build_int_z_extend(hi, *t, "payload.hi128"), span)?;
                    let shifted = be(
                        self.builder.build_left_shift(hi128, t.const_int(64, false), "payload.shl"),
                        span,
                    )?;
                    let v = be(self.builder.build_or(lo128, shifted, "payload.i128"), span)?;
                    leaves.push(v.into());
                }
                BasicTypeEnum::IntType(t) => {
                    let bits = slots[cursor];
                    cursor += 1;
                    let v = if t.get_bit_width() < 64 {
                        be(self.builder.build_int_truncate(bits, *t, "payload.trunc"), span)?
                    } else {
                        bits
                    };
                    leaves.push(v.into());
                }
                BasicTypeEnum::FloatType(t) => {
                    let bits = slots[cursor];
                    cursor += 1;
                    let v = if *t == self.context.f32_type() {
                        let as32 = be(
                            self.builder.build_int_truncate(bits, self.context.i32_type(), "payload.f32t"),
                            span,
                        )?;
                        be(self.builder.build_bit_cast(as32, *t, "payload.f32"), span)?
                    } else {
                        be(self.builder.build_bit_cast(bits, *t, "payload.f64"), span)?
                    };
                    leaves.push(v);
                }
                BasicTypeEnum::PointerType(_) => {
                    let bits = slots[cursor];
                    cursor += 1;
                    let p = be(self.builder.build_int_to_ptr(bits, self.ptr_type(), "payload.view"), span)?;
                    leaves.push(p.into());
                }
                _ => {
                    return err(span, format!("internal: cannot unmarshal a `{ty}` payload"));
                }
            }
        }
        let _ = i64t;
        let val = self.unflatten(ty, &leaves);
        Ok(TVal::plain(ty.clone(), val))
    }

    /// Poll a promise into (status, slot0, slot1): status 0 pending,
    /// 1 fulfilled, 2 rejected.
    fn poll_promise(
        &mut self,
        promise: PointerValue<'ctx>,
        span: Span,
    ) -> GResult<(
        inkwell::values::IntValue<'ctx>,
        inkwell::values::IntValue<'ctx>,
        inkwell::values::IntValue<'ctx>,
    )> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let out = self.entry_alloca_bytes(24, "poll.out", span)?;
        let status = self
            .call_runtime(
                "eris_promise_poll",
                Some(i32t),
                &[pt, pt],
                &[promise.into(), out.into()],
                span,
            )?
            .unwrap()
            .into_int_value();
        let i64t = self.context.i64_type();
        let s0 = be(self.builder.build_load(i64t, out, "poll.s0"), span)?.into_int_value();
        let s1p = self.gep_bytes(out, 8, "poll.s1p", span)?;
        let s1 = be(self.builder.build_load(i64t, s1p, "poll.s1"), span)?.into_int_value();
        Ok((status, s0, s1))
    }

    /// Await extraction shared by the sync `Await` op and the poll
    /// `AwaitResult` op: branch on the promise's state — fulfilled
    /// extracts the payload, rejected rethrows the error, pending
    /// drives the scheduler once and retries (a still-pending
    /// promise here is an internal error: suspension points poll
    /// before yielding).
    fn gen_await_extract(
        &mut self,
        promise: PointerValue<'ctx>,
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let i32t = self.context.i32_type();
        // Result leaf slots, filled by the fulfilled branches.
        let leaf_tys = self.leaf_types(dst_ty).unwrap_or_default();
        let mut slots: Vec<PointerValue<'ctx>> = Vec::new();
        for (i, leaf_ty) in leaf_tys.iter().enumerate() {
            slots.push(self.entry_alloca(*leaf_ty, &format!("await.slot{i}"), span)?);
        }
        let (status, s0, s1) = self.poll_promise(promise, span)?;
        let ok_bb = self.append_block("await.ok");
        let rej_bb = self.append_block("await.rej");
        let pend_bb = self.append_block("await.pend");
        let join_bb = self.append_block("await.join");
        be(
            self.builder.build_switch(
                status,
                pend_bb,
                &[
                    (i32t.const_int(1, false), ok_bb),
                    (i32t.const_int(2, false), rej_bb),
                ],
            ),
            span,
        )?;
        // Fulfilled: extract into the slots.
        self.builder.position_at_end(ok_bb);
        let value = self.unmarshal_payload(dst_ty, s0, s1, span)?;
        for (slot, leaf) in slots.iter().zip(Self::flatten(&value.val).iter()) {
            be(self.builder.build_store(*slot, *leaf), span)?;
        }
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        // Rejected: rethrow the error (retained for the throw; the
        // payload keeps its own reference).
        self.builder.position_at_end(rej_bb);
        let err_ptr = be(self.builder.build_int_to_ptr(s0, self.ptr_type(), "await.err"), span)?;
        self.call_retain(err_ptr, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_throw", None, &[pt], &[err_ptr.into()], span)?;
        be(self.builder.build_unreachable(), span)?;
        // Pending: drive once, then re-poll.
        self.builder.position_at_end(pend_bb);
        let i32b: BasicTypeEnum<'ctx> = i32t.into();
        self.call_runtime("eris_sched_drive", Some(i32b), &[], &[], span)?;
        let (status2, s0b, s1b) = self.poll_promise(promise, span)?;
        let ok2_bb = self.append_block("await.ok2");
        let rej2_bb = self.append_block("await.rej2");
        let fail_bb = self.append_block("await.fail");
        be(
            self.builder.build_switch(
                status2,
                fail_bb,
                &[
                    (i32t.const_int(1, false), ok2_bb),
                    (i32t.const_int(2, false), rej2_bb),
                ],
            ),
            span,
        )?;
        self.builder.position_at_end(ok2_bb);
        let value = self.unmarshal_payload(dst_ty, s0b, s1b, span)?;
        for (slot, leaf) in slots.iter().zip(Self::flatten(&value.val).iter()) {
            be(self.builder.build_store(*slot, *leaf), span)?;
        }
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(rej2_bb);
        let err_ptr = be(self.builder.build_int_to_ptr(s0b, self.ptr_type(), "await.err"), span)?;
        self.call_retain(err_ptr, span)?;
        self.call_runtime("eris_throw", None, &[pt], &[err_ptr.into()], span)?;
        be(self.builder.build_unreachable(), span)?;
        self.builder.position_at_end(fail_bb);
        self.call_throw_error("awaited promise did not settle", span)?;
        // Join: load the leaves back.
        self.builder.position_at_end(join_bb);
        let mut leaves: Vec<BasicValueEnum<'ctx>> = Vec::new();
        for (slot, leaf_ty) in slots.iter().zip(leaf_tys.iter()) {
            leaves.push(be(self.builder.build_load(*leaf_ty, *slot, "await.v"), span)?);
        }
        let val = self.unflatten(dst_ty, &leaves);
        Ok(self.reg_temp(TVal::plain(dst_ty.clone(), val)))
    }

    /// Deep-mark a value's object graph as task-shared when the
    /// value itself is a heap object (compound heap values are
    /// single pointers, so this covers every heap case).
    fn mark_value_shared(&mut self, value: &TVal<'ctx>, span: Span) -> GResult<()> {
        if is_heap_type(&value.ty)
            || matches!(&value.ty, Type::Nullable(inner) if is_heap_type(inner))
        {
            let ptr = self.expect_heap(value, span)?;
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            self.call_runtime("eris_mark_shared", None, &[pt], &[ptr.into()], span)?;
        }
        Ok(())
    }

    /// Publish a stored value into a (possibly shared) container:
    /// the runtime deep-marks the value iff the container is shared.
    /// The shared-flag test is inlined (heap header flags word at
    /// offset 40, `FLAG_SHARED` = 2 in the runtime) so an unshared
    /// store costs only a load and a branch — no call.
    fn mark_stored_value(
        &mut self,
        container: PointerValue<'ctx>,
        value: &TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        if is_heap_type(&value.ty)
            || matches!(&value.ty, Type::Nullable(inner) if is_heap_type(inner))
        {
            let ptr = self.expect_heap(value, span)?;
            let i64t = self.context.i64_type();
            let flags_ptr = self.gep_bytes(container, 40, "hdr.flags", span)?;
            let flags = be(self.builder.build_load(i64t, flags_ptr, "flags"), span)?
                .into_int_value();
            let shared_bits = be(
                self.builder.build_and(flags, i64t.const_int(2, false), "flags.shared"),
                span,
            )?;
            let is_shared = be(
                self.builder.build_int_compare(
                    IntPredicate::NE,
                    shared_bits,
                    i64t.const_zero(),
                    "is.shared",
                ),
                span,
            )?;
            let mark_bb = self.append_block("store.mark");
            let join_bb = self.append_block("store.join");
            be(self.builder.build_conditional_branch(is_shared, mark_bb, join_bb), span)?;
            self.builder.position_at_end(mark_bb);
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            self.call_runtime(
                "eris_mark_shared_child",
                None,
                &[pt, pt],
                &[container.into(), ptr.into()],
                span,
            )?;
            be(self.builder.build_unconditional_branch(join_bb), span)?;
            self.builder.position_at_end(join_bb);
        }
        Ok(())
    }

    /// The program-wide resume trampoline: re-posts a suspended
    /// task frame when its promise settles, then drops the waiter's
    /// frame reference.
    fn ensure_resume_trampoline(&mut self, span: Span) -> GResult<FunctionValue<'ctx>> {
        if let Some(f) = self.resume_trampoline {
            return Ok(f);
        }
        let pt = self.ptr_type();
        let ty = self.context.void_type().fn_type(&[pt.into()], false);
        let f = self.module.add_function("__eris_resume", ty, None);
        self.resume_trampoline = Some(f);
        let saved_block = self.builder.get_insert_block();
        let saved_fn = std::mem::replace(&mut self.current_fn, Some(f));
        let entry = self.context.append_basic_block(f, "entry");
        self.builder.position_at_end(entry);
        let frame = f.get_nth_param(0).unwrap().into_pointer_value();
        let ptt: BasicTypeEnum<'ctx> = pt.into();
        self.call_runtime("eris_task_post", None, &[ptt], &[frame.into()], span)?;
        self.call_runtime("eris_task_frame_release", None, &[ptt], &[frame.into()], span)?;
        be(self.builder.build_return(None), span)?;
        self.current_fn = saved_fn;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(f)
    }

    /// The frame layout of an async body: (local, byte offset) per
    /// frame local, plus the total frame size. `this` (slot kind)
    /// reads the env slot instead of a locals slot.
    fn frame_layout(&mut self, body_id: BodyId) -> (Vec<(LocalId, u64)>, u64) {
        let body = &self.mir.bodies[body_id];
        let mut out = Vec::new();
        let mut units: u64 = 0;
        for id in &body.frame_locals {
            let local = &body.locals[*id];
            if Some(*id) == body.this_local && local.kind == LocalKind::Slot {
                out.push((*id, FRAME_ENV_OFF));
                continue;
            }
            let offset = FRAME_LOCALS_OFF + 16 * units;
            let n = if local.kind == LocalKind::Cell {
                1
            } else {
                let ty = self.subst_type(&local.ty);
                self.leaf_types(&ty).map(|l| l.len() as u64).unwrap_or(1)
            };
            units += n;
            out.push((*id, offset));
        }
        (out, FRAME_LOCALS_OFF + 16 * units)
    }

    /// Generate the create + poll function pair for an async body.
    /// `info` describes the create function (its LLVM function is
    /// the one callers call; its return type is `Promise<T>`).
    fn gen_async_body(
        &mut self,
        body_id: BodyId,
        info: &FnInfo<'ctx>,
        subst: HashMap<String, Type>,
        class_ctx: Option<(String, Vec<Type>)>,
    ) -> GResult<()> {
        // The poll function: `void (frame)`.
        let pt = self.ptr_type();
        let poll_ty = self.context.void_type().fn_type(&[pt.into()], false);
        self.fn_counter += 1;
        let poll_fn = self.module.add_function(
            &format!("{}_poll_{}", info.name.replace(' ', "_"), self.fn_counter),
            poll_ty,
            None,
        );
        let saved_subst = std::mem::replace(&mut self.type_subst, subst.clone());
        let created = self.gen_create_body(body_id, info, poll_fn);
        self.type_subst = saved_subst;
        created?;
        self.gen_poll_body(body_id, poll_fn, info, subst, class_ctx)
    }

    /// The create function body: allocate the task frame, publish
    /// and store the environment + arguments, post the task, and
    /// return its promise.
    fn gen_create_body(
        &mut self,
        body_id: BodyId,
        info: &FnInfo<'ctx>,
        poll_fn: FunctionValue<'ctx>,
    ) -> GResult<()> {
        let saved_block = self.builder.get_insert_block();
        let saved_fn = std::mem::replace(&mut self.current_fn, Some(info.llvm));
        let saved_name = std::mem::replace(&mut self.current_fn_name, info.name.clone());
        let saved_body = std::mem::replace(&mut self.w_body, body_id);
        let span = self.mir.bodies[body_id].span;
        let result = (|| {
            let func = info.llvm;
            let entry = self.context.append_basic_block(func, "entry");
            self.builder.position_at_end(entry);
            let (layout, frame_size) = self.frame_layout(body_id);
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
            let frame = self
                .call_runtime(
                    "eris_task_frame_new",
                    Some(pt),
                    &[pt, i64t],
                    &[
                        poll_fn.as_global_value().as_pointer_value().into(),
                        self.context.i64_type().const_int(frame_size, false).into(),
                    ],
                    span,
                )?
                .unwrap()
                .into_pointer_value();
            let raw_params: Vec<BasicValueEnum<'ctx>> = func.get_param_iter().collect();
            let mut idx = 0usize;
            let (prefix, capture_count, param_count, this_local) = {
                let body = &self.mir.bodies[body_id];
                (
                    body.prefix.clone(),
                    body.capture_count,
                    body.param_count,
                    body.this_local,
                )
            };
            // Environment: the receiver (methods) or the closure
            // environment. Published and retained for the frame.
            match &prefix {
                eris_mir::BodyPrefix::This | eris_mir::BodyPrefix::Env => {
                    let env = raw_params[idx].into_pointer_value();
                    idx += 1;
                    self.call_runtime("eris_mark_shared", None, &[pt], &[env.into()], span)?;
                    self.call_retain(env, span)?;
                    self.store_ptr_at(frame, FRAME_ENV_OFF, env, span)?;
                    let _ = capture_count;
                    let _ = this_local;
                }
                eris_mir::BodyPrefix::None => {}
            }
            // Parameters: publish + retain each heap leaf, then
            // store the leaves into the frame slots.
            let first_param = match &prefix {
                eris_mir::BodyPrefix::Env => capture_count,
                eris_mir::BodyPrefix::This => 1,
                eris_mir::BodyPrefix::None => 0,
            };
            let offsets: HashMap<LocalId, u64> = layout.iter().copied().collect();
            for p in 0..param_count {
                let local = first_param + p;
                let pty = self.local_ty(local);
                let leaves = self.leaf_types(&pty).unwrap_or_default();
                let value = self.unflatten(&pty, &raw_params[idx..idx + leaves.len()]);
                idx += leaves.len();
                let value = TVal::plain(pty.clone(), value);
                // Publish + retain heap leaves for the frame.
                if is_heap_type(&pty)
                    || matches!(&pty, Type::Nullable(inner) if is_heap_type(inner))
                {
                    let ptr = self.expect_heap(&value, span)?;
                    self.call_runtime("eris_mark_shared", None, &[pt], &[ptr.into()], span)?;
                    self.call_retain(ptr, span)?;
                }
                let base = offsets[&local];
                let flat = Self::flatten(&value.val);
                for (j, leaf) in flat.iter().enumerate() {
                    let slot = self.gep_bytes(frame, base + 16 * j as u64, "frame.param", span)?;
                    be(self.builder.build_store(slot, *leaf), span)?;
                }
            }
            let promise = self
                .call_runtime(
                    "eris_task_frame_promise",
                    Some(pt),
                    &[pt],
                    &[frame.into()],
                    span,
                )?
                .unwrap()
                .into_pointer_value();
            // The caller owns a reference to the promise (the frame
            // keeps its own, released when the task finishes).
            self.call_retain(promise, span)?;
            self.call_runtime("eris_task_post", None, &[pt], &[frame.into()], span)?;
            be(self.builder.build_return(Some(&promise)), span)?;
            Ok(())
        })();
        self.current_fn = saved_fn;
        self.current_fn_name = saved_name;
        self.w_body = saved_body;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        result
    }

    /// Generate a poll function body (the async state machine),
    /// mirroring `gen_mir_body`'s state discipline.
    fn gen_poll_body(
        &mut self,
        body_id: BodyId,
        poll_fn: FunctionValue<'ctx>,
        info: &FnInfo<'ctx>,
        subst: HashMap<String, Type>,
        class_ctx: Option<(String, Vec<Type>)>,
    ) -> GResult<()> {
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        let body_ret = {
            let raw = &self.mir.bodies[body_id].ret_ty;
            subst_type_map(raw, &subst)
        };
        let saved_ret = std::mem::replace(&mut self.ret_ty, body_ret);
        let saved_out = self.ret_out.take();
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_subst = std::mem::replace(&mut self.type_subst, subst);
        let saved_class = std::mem::replace(&mut self.current_class, class_ctx);
        let saved_locals = std::mem::take(&mut self.w_locals);
        let saved_blocks = std::mem::take(&mut self.w_blocks);
        let saved_exc = std::mem::take(&mut self.w_exc);
        let saved_ltemps = std::mem::take(&mut self.w_local_temps);
        let saved_ldecl = std::mem::take(&mut self.w_local_decl);
        let saved_finfos = std::mem::take(&mut self.w_fn_infos);
        let saved_this = self.w_this.take();
        let saved_body = std::mem::replace(&mut self.w_body, body_id);
        let saved_splice = self.w_in_splice;
        self.w_in_splice = false;
        let saved_poll = self.w_poll.take();
        let saved_preamble = self.w_main_preamble;
        self.w_main_preamble = false;

        let poll_info = FnInfo {
            llvm: poll_fn,
            name: info.name.clone(),
            param_names: Vec::new(),
            param_tys: Vec::new(),
            param_defaults: Vec::new(),
            ret: Type::Void,
            rest: None,
        };
        let result = self.gen_poll_body_inner(body_id, &poll_info);

        self.w_poll = saved_poll;
        self.w_locals = saved_locals;
        self.w_blocks = saved_blocks;
        self.w_exc = saved_exc;
        self.w_local_temps = saved_ltemps;
        self.w_local_decl = saved_ldecl;
        self.w_fn_infos = saved_finfos;
        self.w_this = saved_this;
        self.w_body = saved_body;
        self.w_in_splice = saved_splice;
        self.w_main_preamble = saved_preamble;
        self.temps = saved_temps;
        self.ret_ty = saved_ret;
        self.ret_out = saved_out;
        self.type_subst = saved_subst;
        self.current_class = saved_class;
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        result
    }

    fn gen_poll_body_inner(
        &mut self,
        body_id: BodyId,
        info: &FnInfo<'ctx>,
    ) -> GResult<()> {
        let func = info.llvm;
        self.current_fn = Some(func);
        self.current_fn_name = info.name.clone();
        let body = &self.mir.bodies[body_id];
        let span = body.span;
        let n_locals = body.locals.len();
        let prefix = body.prefix.clone();
        let capture_count = body.capture_count;
        let param_count = body.param_count;
        let this_local = body.this_local;
        let async_states = body.async_states.clone();
        self.w_locals = (0..n_locals).map(|_| None).collect();
        // The entry block is the dispatcher; MIR blocks follow.
        let entry = self.context.append_basic_block(func, "entry");
        self.w_blocks = (0..body.blocks.len())
            .map(|_| self.context.append_basic_block(func, "bb"))
            .collect();
        let reject_bb = self.context.append_basic_block(func, "poll.reject");
        let dead_bb = self.context.append_basic_block(func, "poll.dead");
        self.builder.position_at_end(entry);
        let frame = func.get_nth_param(0).unwrap().into_pointer_value();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        // Handler state (entry allocas).
        let i32t = self.context.i32_type();
        let seg_count = self.entry_alloca(i32t.into(), "poll.segcount", span)?;
        be(self.builder.build_store(seg_count, i32t.const_zero()), span)?;
        let seg_buf = self.entry_alloca_jmp_buf("poll.segbuf", span)?;
        let seg_slot = self.entry_alloca(pt, "poll.segslot", span)?;
        be(self.builder.build_store(seg_slot, self.ptr_type().const_null()), span)?;
        let root_buf = self.entry_alloca_jmp_buf("poll.rootbuf", span)?;
        let root_slot = self.entry_alloca(pt, "poll.rootslot", span)?;
        be(self.builder.build_store(root_slot, self.ptr_type().const_null()), span)?;
        self.w_poll = Some(PollState {
            frame,
            seg_count,
            seg_buf,
            seg_slot,
            root_buf,
            root_slot,
            reject_bb,
        });
        // Segment `CatchValue` reads go through the segment slot.
        for (b, landing) in body.block_landing.iter().enumerate() {
            let _ = b;
            if let Some(landing) = landing {
                self.w_exc.insert(*landing, seg_slot);
            }
        }
        // Install the frame locals' storage.
        let (layout, _) = self.frame_layout(body_id);
        for (local, offset) in &layout {
            let local = *local;
            let offset = *offset;
            let ty = self.local_ty(local);
            let kind = self.mir.bodies[body_id].locals[local].kind;
            match kind {
                LocalKind::Cell => {
                    let slot = self.gep_bytes(frame, offset, "frame.cell", span)?;
                    self.w_locals[local] = Some(LocalInfo::Cell { ty, ptr_slot: slot });
                }
                LocalKind::Slot => {
                    let leaves = self.leaf_types(&ty).unwrap_or_default();
                    let mut slots = Vec::new();
                    for j in 0..leaves.len() {
                        slots.push(self.gep_bytes(
                            frame,
                            offset + 16 * j as u64,
                            "frame.slot",
                            span,
                        )?);
                    }
                    self.w_locals[local] = Some(LocalInfo::Slot(VarInfo::slotted(ty, slots)));
                }
            }
        }
        // Root handler + dispatch.
        self.call_runtime(
            "eris_exc_push",
            None,
            &[pt, pt],
            &[root_buf.into(), root_slot.into()],
            span,
        )?;
        let result = self.call_setjmp(root_buf, span)?;
        let is_normal = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                result,
                i32t.const_zero(),
                "poll.normal",
            ),
            span,
        )?;
        let dispatch_bb = self.context.append_basic_block(func, "poll.dispatch");
        be(self.builder.build_conditional_branch(is_normal, dispatch_bb, reject_bb), span)?;
        self.builder.position_at_end(dispatch_bb);
        let state_ptr = self.gep_bytes(frame, FRAME_STATE_OFF, "frame.state", span)?;
        let state = be(self.builder.build_load(i32t, state_ptr, "state"), span)?.into_int_value();
        let mut cases: Vec<(inkwell::values::IntValue<'ctx>, BasicBlock<'ctx>)> = Vec::new();
        for (i, block) in async_states.iter().enumerate() {
            cases.push((i32t.const_int(i as u64, false), self.w_blocks[*block]));
        }
        be(self.builder.build_switch(state, dead_bb, &cases), span)?;
        self.builder.position_at_end(dead_bb);
        be(self.builder.build_unreachable(), span)?;
        // The rejection epilogue.
        self.builder.position_at_end(reject_bb);
        let err = be(self.builder.build_load(self.ptr_type(), root_slot, "poll.err"), span)?
            .into_pointer_value();
        let promise = self.load_ptr_at(frame, FRAME_PROMISE_OFF, span)?;
        self.call_runtime(
            "eris_promise_reject",
            None,
            &[pt, pt],
            &[promise.into(), err.into()],
            span,
        )?;
        if matches!(prefix, eris_mir::BodyPrefix::Env) {
            let env = self.load_ptr_at(frame, FRAME_ENV_OFF, span)?;
            self.call_release(env, span)?;
        }
        self.call_runtime("eris_task_finish", None, &[pt], &[frame.into()], span)?;
        self.call_runtime("eris_task_frame_release", None, &[pt], &[frame.into()], span)?;
        be(self.builder.build_return(None), span)?;

        // ---- state-0 bindings (in the first MIR block) ----
        self.builder.position_at_end(self.w_blocks[0]);
        match &prefix {
            eris_mir::BodyPrefix::Env => {
                let env = self.load_ptr_at(frame, FRAME_ENV_OFF, span)?;
                for i in 0..capture_count {
                    let cell = self.load_ptr_at(env, 64 + (i as u64) * 8, span)?;
                    self.ensure_local(i, span)?;
                    if let Some(LocalInfo::Cell { ptr_slot, .. }) = self.w_locals[i] {
                        be(self.builder.build_store(ptr_slot, cell), span)?;
                    }
                }
            }
            eris_mir::BodyPrefix::This => {
                self.w_this = this_local;
                // A boxed `this` (captured by a closure) gets its
                // cell created once, here, from the env slot.
                if let Some(this_id) = this_local {
                    let kind = self.mir.bodies[body_id].locals[this_id].kind;
                    if kind == LocalKind::Cell {
                        let this_ty = self.local_ty(this_id);
                        let this_ptr = self.load_ptr_at(frame, FRAME_ENV_OFF, span)?;
                        let value = TVal::plain(this_ty.clone(), Val::Heap(this_ptr));
                        let cell = self.new_cell(&this_ty, &value, span)?;
                        if let Some(LocalInfo::Cell { ptr_slot, .. }) = self.w_locals[this_id] {
                            be(self.builder.build_store(ptr_slot, cell), span)?;
                        }
                    }
                }
            }
            eris_mir::BodyPrefix::None => {}
        }
        // Boxed parameters get their cells created once, here: the
        // frame holds the parameter value; the cell takes ownership
        // of it, and the cell pointer replaces it in the frame slot.
        let first_param = match &prefix {
            eris_mir::BodyPrefix::Env => capture_count,
            eris_mir::BodyPrefix::This => 1,
            eris_mir::BodyPrefix::None => 0,
        };
        let offsets: HashMap<LocalId, u64> = layout.iter().copied().collect();
        for p in 0..param_count {
            let local = first_param + p;
            let kind = self.mir.bodies[body_id].locals[local].kind;
            if kind != LocalKind::Cell {
                continue;
            }
            let pty = self.local_ty(local);
            let base = offsets[&local];
            let leaves = self.leaf_types(&pty).unwrap_or_default();
            let mut slots = Vec::new();
            for j in 0..leaves.len() {
                slots.push(self.gep_bytes(frame, base + 16 * j as u64, "frame.param", span)?);
            }
            let var = VarInfo::slotted(pty.clone(), slots);
            let val = self.load_leaves(&pty, &var.slots, span)?;
            let value = TVal::plain(pty.clone(), val);
            let cell = self.new_cell(&pty, &value, span)?;
            let cell_slot = self.gep_bytes(frame, base, "frame.cell", span)?;
            be(self.builder.build_store(cell_slot, cell), span)?;
        }

        self.walk_blocks(body_id)
    }

    /// The per-segment handler prologue emitted at the start of
    /// every MIR block of a poll function: drop the previous
    /// segment's handler, then install this block's (from
    /// `block_landing`) so a throw lands in the right catch block.
    fn poll_segment_prologue(&mut self, block_idx: usize, span: Span) -> GResult<()> {
        let poll = self.w_poll.clone().unwrap();
        let i32t = self.context.i32_type();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let cnt = be(self.builder.build_load(i32t, poll.seg_count, "seg.cnt"), span)?
            .into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::NE, cnt, i32t.const_zero(), "seg.has"),
            span,
        )?;
        let pop_bb = self.append_block("seg.pop");
        let join_bb = self.append_block("seg.join");
        be(self.builder.build_conditional_branch(has, pop_bb, join_bb), span)?;
        self.builder.position_at_end(pop_bb);
        self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
        be(self.builder.build_store(poll.seg_count, i32t.const_zero()), span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(join_bb);
        let landing = self.mir.bodies[self.w_body].block_landing.get(block_idx).copied().flatten();
        if let Some(landing) = landing {
            self.call_runtime(
                "eris_exc_push",
                None,
                &[pt, pt],
                &[poll.seg_buf.into(), poll.seg_slot.into()],
                span,
            )?;
            be(self.builder.build_store(poll.seg_count, i32t.const_int(1, false)), span)?;
            let result = self.call_setjmp(poll.seg_buf, span)?;
            let is_normal = be(
                self.builder.build_int_compare(
                    IntPredicate::EQ,
                    result,
                    i32t.const_zero(),
                    "seg.normal",
                ),
                span,
            )?;
            let cont_bb = self.append_block("seg.cont");
            let land_bb = self.append_block("seg.land");
            be(self.builder.build_conditional_branch(is_normal, cont_bb, land_bb), span)?;
            self.builder.position_at_end(land_bb);
            // The runtime consumed the segment handler on delivery.
            be(self.builder.build_store(poll.seg_count, i32t.const_zero()), span)?;
            let target = self.w_blocks[landing];
            be(self.builder.build_unconditional_branch(target), span)?;
            self.builder.position_at_end(cont_bb);
        }
        Ok(())
    }

    /// Pop this invocation's segment handler (if any) and the root
    /// handler: used by the suspend and resolve exits of a poll
    /// function.
    fn poll_unwind_handlers(&mut self, span: Span) -> GResult<()> {
        let poll = self.w_poll.clone().unwrap();
        let i32t = self.context.i32_type();
        let cnt = be(self.builder.build_load(i32t, poll.seg_count, "seg.cnt"), span)?
            .into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::NE, cnt, i32t.const_zero(), "seg.has"),
            span,
        )?;
        let pop_bb = self.append_block("seg.pop");
        let join_bb = self.append_block("seg.join");
        be(self.builder.build_conditional_branch(has, pop_bb, join_bb), span)?;
        self.builder.position_at_end(pop_bb);
        self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
        be(self.builder.build_unconditional_branch(join_bb), span)?;
        self.builder.position_at_end(join_bb);
        self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
        Ok(())
    }

    /// Bind a borrowed parameter/receiver value to a local: the
    /// value is retained so the local owns a reference (released by
    /// the body's explicit scope-exit releases), or moved into a
    /// fresh capture cell when the local is boxed. Mirrors the old
    /// `bind_value_var`.
    fn bind_local(
        &mut self,
        id: LocalId,
        ty: &Type,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        self.retain_val(&value, span)?;
        self.ensure_local(id, span)?;
        match self.w_locals[id].as_ref().unwrap() {
            LocalInfo::Cell { ptr_slot, .. } => {
                let ptr_slot = *ptr_slot;
                let cell = self.new_cell(ty, &value, span)?;
                be(self.builder.build_store(ptr_slot, cell), span)?;
            }
            LocalInfo::Slot(_) => {
                let var = self.local_var(id, span)?;
                let zero = self.zero_val(ty);
                self.store_raw(&var, &zero, span)?;
                self.store_var(&var, value, span)?;
            }
        }
        Ok(())
    }

    /// Walk every block of the current body in order.
    fn walk_blocks(&mut self, body_id: BodyId) -> GResult<()> {
        let n_blocks = self.mir.bodies[body_id].blocks.len();
        for b in 0..n_blocks {
            if self.w_splice_result.is_some() && self.w_in_splice {
                break;
            }
            self.builder.position_at_end(self.w_blocks[b]);
            if self.w_poll.is_some() && !self.w_in_splice {
                let span = self.mir.bodies[body_id].blocks[b].term.span;
                self.poll_segment_prologue(b, span)?;
            }
            let stmts = self.mir.bodies[body_id].blocks[b].stmts.clone();
            for stmt in &stmts {
                if self.terminated() {
                    break;
                }
                let mark = self.temps.len();
                self.gen_mir_stmt(&stmt.kind, stmt.span, b)?;
                self.release_stmt_temps(mark, stmt.span)?;
            }
            if !self.terminated() {
                let term = self.mir.bodies[body_id].blocks[b].term.clone();
                let mark = self.temps.len();
                self.gen_mir_term(&term.kind, term.span)?;
                self.release_stmt_temps(mark, term.span)?;
            }
        }
        Ok(())
    }

    /// Generate a small body (parameter default, field/static
    /// initializer) inline in the current function, capturing its
    /// returned value. `bindings` gives the values of the body's
    /// parameters by position (JS semantics: defaults see the
    /// parameters bound so far); unbound parameters read as zero.
    /// Bodies with a `this` prefix (field initializers) share the
    /// current body's `this` and parameter locals instead.
    fn gen_spliced_body(
        &mut self,
        body_id: BodyId,
        bindings: &[Option<TVal<'ctx>>],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        // A `this`-prefixed small body (a field initializer) shares
        // the host body's leading locals (`this` and the constructor
        // parameters have the same layout in both).
        let shared: Vec<Option<LocalInfo<'ctx>>> =
            if matches!(self.mir.bodies[body_id].prefix, eris_mir::BodyPrefix::This) {
                let n = 1 + self.mir.bodies[body_id].param_count;
                (0..n).map(|i| self.w_locals.get(i).cloned().unwrap_or(None)).collect()
            } else {
                Vec::new()
            };
        let saved_locals = std::mem::take(&mut self.w_locals);
        let saved_blocks = std::mem::take(&mut self.w_blocks);
        let saved_exc = std::mem::take(&mut self.w_exc);
        let saved_ltemps = std::mem::take(&mut self.w_local_temps);
        let saved_ldecl = std::mem::take(&mut self.w_local_decl);
        let saved_this = self.w_this;
        let saved_body = std::mem::replace(&mut self.w_body, body_id);
        let saved_ret = std::mem::replace(&mut self.ret_ty, self.mir.bodies[body_id].ret_ty.clone());
        let saved_out = self.ret_out.take();
        let saved_splice_flag = self.w_in_splice;
        let saved_splice_result = self.w_splice_result.take();
        let saved_splice_cont = self.w_splice_cont.take();
        self.w_in_splice = true;
        let cont = self.append_block("splice.cont");
        self.w_splice_cont = Some(cont);

        let result = self.gen_spliced_body_inner(body_id, bindings, &shared, span);

        self.w_locals = saved_locals;
        self.w_blocks = saved_blocks;
        self.w_exc = saved_exc;
        self.w_local_temps = saved_ltemps;
        self.w_local_decl = saved_ldecl;
        self.w_this = saved_this;
        self.w_body = saved_body;
        self.ret_ty = saved_ret;
        self.ret_out = saved_out;
        self.w_in_splice = saved_splice_flag;
        self.w_splice_result = saved_splice_result;
        self.w_splice_cont = saved_splice_cont;
        // Host code continues in the continuation block.
        self.builder.position_at_end(cont);
        result
    }

    fn gen_spliced_body_inner(
        &mut self,
        body_id: BodyId,
        bindings: &[Option<TVal<'ctx>>],
        shared: &[Option<LocalInfo<'ctx>>],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let func = self.current_fn.unwrap();
        let (n_locals, prefix, param_count) = {
            let body = &self.mir.bodies[body_id];
            (body.locals.len(), body.prefix.clone(), body.param_count)
        };
        self.w_locals = (0..n_locals).map(|_| None).collect();
        for (i, info) in shared.iter().enumerate() {
            self.w_locals[i] = info.clone();
        }
        self.w_blocks = (0..self.mir.bodies[body_id].blocks.len())
            .map(|_| self.context.append_basic_block(func, "splice"))
            .collect();
        // A spliced body's blocks are reached by branching from the
        // current block.
        let entry = self.w_blocks[0];
        be(self.builder.build_unconditional_branch(entry), span)?;
        self.builder.position_at_end(entry);
        // Bind parameters from the provided values (skipped for the
        // shared leading locals of a `this`-prefixed body).
        let first_param = match &prefix {
            eris_mir::BodyPrefix::This => 1,
            _ => 0,
        };
        for p in 0..param_count {
            let local = first_param + p;
            if local < shared.len() {
                continue;
            }
            if let Some(Some(value)) = bindings.get(p) {
                let value = value.clone();
                self.ensure_local(local, span)?;
                let var = self.local_var(local, span)?;
                if var.cell.is_none() {
                    self.store_leaves(&var.slots, &value.val, span)?;
                }
            }
        }
        self.walk_blocks(body_id)?;
        let result_ty = self.mir.bodies[body_id]
            .result_ty
            .clone()
            .unwrap_or(Type::Void);
        match self.w_splice_result.take() {
            Some(v) => Ok(v),
            None => Ok(self.zero_val(&result_ty)),
        }
    }
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    // ------------------------------------------------------------------
    // MIR statements and terminators
    // ------------------------------------------------------------------

    fn gen_mir_stmt(
        &mut self,
        kind: &MirStmtKind,
        span: Span,
        cur_block: usize,
    ) -> GResult<()> {
        match kind {
            MirStmtKind::Assign { dst, op } => {
                let dst = *dst;
                let dst_ty = self.local_ty(dst);
                let value = self.gen_op(op, &dst_ty, span, cur_block)?;
                // Record which declaration produced a function value
                // (for callback default lookup).
                match op {
                    MirOp::FnValue { decl_span } => {
                        if let Some(idx) = self.mir.fn_decl_by_span.get(decl_span).copied() {
                            self.w_local_decl.insert(dst, idx);
                        }
                    }
                    MirOp::MakeClosure { body, .. } => {
                        if let Some(idx) = self.mir.bodies[*body].decl {
                            self.w_local_decl.insert(dst, idx);
                        }
                    }
                    _ => {}
                }
                self.assign_local(dst, value, span)?;
            }
            MirStmtKind::Op(op) => {
                let _ = self.gen_op(op, &Type::Void, span, cur_block)?;
            }
            MirStmtKind::StoreLocal { local, src } => {
                let var = self.local_var(*local, span)?;
                let value = self.val_of(*src, span)?;
                self.store_var(&var, value, span)?;
            }
            MirStmtKind::StoreGlobal { name, src } => {
                let var = self.globals.get(name).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: format!("internal: unknown global `{name}`"),
                    span,
                })?;
                let value = self.val_of(*src, span)?;
                // Publication: a global the shared analysis proved
                // task-reachable must publish its heap value, exactly
                // as async parameters / environments / promise
                // results are published at their hand-off points.
                // Without this the value's FLAG_SHARED never flips:
                // container operations key their locking off that
                // flag, so pushes/pops on a global array ran
                // unlocked and lost elements under parallel tasks.
                // Mark BEFORE the store so the graph is fully shared
                // by the time another task can load the global.
                let shared = self
                    .mir
                    .globals
                    .iter()
                    .find(|g| &g.name == name)
                    .map(|g| g.shared)
                    .unwrap_or(false);
                if shared {
                    self.mark_value_shared(&value, span)?;
                }
                self.store_var(&var, value, span)?;
            }
            MirStmtKind::StoreStatic { class, type_args, field, src } => {
                let subst: HashMap<String, Type> = {
                    let decl = self.class_decls[class];
                    decl.type_params
                        .iter()
                        .cloned()
                        .zip(type_args.iter().map(|t| self.subst_type(t)))
                        .collect()
                };
                let args: Vec<Type> =
                    type_args.iter().map(|t| self.subst_type(t)).collect();
                let _ = subst;
                self.ensure_class_instance(class, &args, span)?;
                let var = self
                    .static_fields
                    .get(&(class.clone(), field.clone()))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("internal: unknown static field `{class}.{field}`"),
                        span,
                    })?;
                let value = self.val_of(*src, span)?;
                // Publication, as for shared globals above: a static
                // field the shared analysis proved task-reachable
                // publishes its heap value before the store.
                let marked = self
                    .mir
                    .shared_statics
                    .iter()
                    .any(|(c, f)| c == class && f == field);
                if marked {
                    self.mark_value_shared(&value, span)?;
                }
                self.store_var(&var, value, span)?;
            }
            MirStmtKind::Retain(local) => {
                let value = self.val_of(*local, span)?;
                self.retain_val(&value, span)?;
            }
            MirStmtKind::Release(local) => {
                let local = *local;
                let var = self.local_var(local, span)?;
                if var.cell.is_some() {
                    // Releasing a cell local releases the cell (and
                    // through it the content).
                    self.release_var(&var, span)?;
                } else {
                    let mut value = self.val_of(local, span)?;
                    if let Some(idx) = value.temp {
                        // A temp already marked consumed had its
                        // ownership transferred (e.g. `box_union`
                        // consumed the source value into the box):
                        // releasing it again would drop the box's
                        // own reference.
                        if self.temps[idx].consumed {
                            self.w_local_temps.remove(&local);
                            return Ok(());
                        }
                        self.temps[idx].consumed = true;
                        self.w_local_temps.remove(&local);
                        value.temp = None;
                    }
                    self.release_val(&value, span)?;
                }
            }
            MirStmtKind::HandlerPop => {
                // Inside a poll function the segment prologue owns
                // handler pushes/pops (a `Setjmp` terminator became a
                // plain goto), so the explicit pops are no-ops there
                // — except inside splices, which keep real handlers.
                if self.w_poll.is_none() || self.w_in_splice {
                    self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
                }
            }
            MirStmtKind::GuardObj(local) => {
                let value = self.val_of(*local, span)?;
                let ptr = self.expect_heap(&value, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                self.call_runtime("eris_op_lock", None, &[pt], &[ptr.into()], span)?;
            }
            MirStmtKind::GuardCell(local) => {
                let var = self.local_var(*local, span)?;
                if let Some(cell) = var.cell {
                    let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                    self.call_runtime("eris_op_lock", None, &[pt], &[cell.into()], span)?;
                }
            }
            MirStmtKind::GuardGlobal(name) => {
                let shared = self
                    .mir
                    .globals
                    .iter()
                    .find(|g| &g.name == name)
                    .map(|g| g.shared)
                    .unwrap_or(false);
                if shared {
                    let key = self.context.i64_type().const_int(fnv1a(name.as_bytes()), false);
                    let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                    self.call_runtime("eris_area_lock", None, &[i64t], &[key.into()], span)?;
                }
            }
            MirStmtKind::GuardStatic { class, field } => {
                let marked = self
                    .mir
                    .shared_statics
                    .iter()
                    .any(|(c, f)| c == class && f == field);
                if marked {
                    let key = self
                        .context
                        .i64_type()
                        .const_int(fnv1a(format!("{class}.{field}").as_bytes()), false);
                    let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                    self.call_runtime("eris_area_lock", None, &[i64t], &[key.into()], span)?;
                }
            }
            MirStmtKind::Unguard => {
                self.call_runtime("eris_op_unlock", None, &[], &[], span)?;
            }
            MirStmtKind::DeclareLocal(local) => {
                let local = *local;
                self.ensure_local(local, span)?;
                match self.w_locals[local].as_ref().unwrap() {
                    LocalInfo::Slot(_) => {
                        let var = self.local_var(local, span)?;
                        let ty = var.ty.clone();
                        let zero = self.zero_val(&ty);
                        self.store_raw(&var, &zero, span)?;
                    }
                    LocalInfo::Cell { ptr_slot, .. } => {
                        let ptr_slot = *ptr_slot;
                        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                        let cell = self
                            .call_runtime("eris_cell_new", Some(pt), &[], &[], span)?
                            .unwrap()
                            .into_pointer_value();
                        be(self.builder.build_store(ptr_slot, cell), span)?;
                    }
                }
            }
            MirStmtKind::StrCharIterNext { src, pos, cp, next, ok } => {
                let (src, pos, cp, next, ok) = (*src, *pos, *cp, *next, *ok);
                let src_val = self.val_of(src, span)?;
                let (ptr, len) = self.str_bytes(&src_val, span)?;
                let pos_val = self.val_of(pos, span)?;
                let pos_i = self.expect_scalar(&pos_val, span)?.into_int_value();
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                // The runtime's shape: (ptr, len, byte_idx, out_cp,
                // out_next) -> u8, with a u32 code point out-param.
                let cp_slot = self.entry_alloca(self.context.i32_type().into(), "striter.cp", span)?;
                let next_slot = self.entry_alloca(i64t, "striter.next", span)?;
                let ok_v = self
                    .call_runtime(
                        "eris_str_char_iter",
                        Some(self.context.i8_type().into()),
                        &[pt, i64t, i64t, pt, pt],
                        &[ptr.into(), len.into(), pos_i.into(), cp_slot.into(), next_slot.into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value();
                let i64ty = self.context.i64_type();
                let cp_v = be(self.builder.build_load(self.context.i32_type(), cp_slot, "cp"), span)?;
                let next_v = be(self.builder.build_load(i64ty, next_slot, "next"), span)?;
                let cp_var = self.local_var(cp, span)?;
                self.store_leaves(&cp_var.slots, &Val::Scalar(cp_v), span)?;
                let next_var = self.local_var(next, span)?;
                self.store_leaves(&next_var.slots, &Val::Scalar(next_v), span)?;
                let ok_b = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        ok_v,
                        self.context.i8_type().const_zero(),
                        "striter.okb",
                    ),
                    span,
                )?;
                let ok_var = self.local_var(ok, span)?;
                self.store_leaves(&ok_var.slots, &Val::Scalar(ok_b.into()), span)?;
            }
        }
        Ok(())
    }

    /// Store an operation's result into its destination local (a
    /// plain leaf store: destination locals are SSA-like temporaries
    /// or freshly declared variables, never live values to release).
    fn assign_local(&mut self, dst: LocalId, value: TVal<'ctx>, span: Span) -> GResult<()> {
        self.ensure_local(dst, span)?;
        match self.w_locals[dst].as_ref().unwrap() {
            LocalInfo::Slot(_) => {
                let var = self.local_var(dst, span)?;
                self.store_leaves(&var.slots, &value.val, span)?;
            }
            LocalInfo::Cell { .. } => {
                // Not expected for expression results (they are
                // always slot locals), but store through the cell
                // for completeness; the temp is consumed by the
                // store, as with any variable store.
                let var = self.local_var(dst, span)?;
                self.store_var(&var, value, span)?;
                self.w_local_temps.remove(&dst);
                return Ok(());
            }
        }
        match value.temp {
            Some(idx) => {
                self.w_local_temps.insert(dst, idx);
            }
            None => {
                self.w_local_temps.remove(&dst);
            }
        }
        Ok(())
    }

    fn gen_mir_term(&mut self, kind: &MirTermKind, span: Span) -> GResult<()> {
        match kind {
            MirTermKind::Goto(target) => {
                let bb = self.w_blocks[*target];
                be(self.builder.build_unconditional_branch(bb), span)?;
            }
            MirTermKind::Branch { cond, then_b, else_b } => {
                let cond = self.val_of(*cond, span)?;
                let c = self.expect_scalar(&cond, span)?.into_int_value();
                let t = self.w_blocks[*then_b];
                let e = self.w_blocks[*else_b];
                be(self.builder.build_conditional_branch(c, t, e), span)?;
            }
            MirTermKind::Return(value) => {
                let value = match value {
                    Some(id) => Some(self.val_of(*id, span)?),
                    None => None,
                };
                if self.w_in_splice {
                    // A spliced body's return captures its value for
                    // the caller instead of returning from the LLVM
                    // function.
                    if let Some(mut v) = value {
                        if let Some(idx) = v.temp {
                            self.temps[idx].consumed = false;
                        }
                        self.w_splice_result = Some(v);
                    } else {
                        let ty = self.ret_ty.clone();
                        self.w_splice_result = Some(self.zero_val(&ty));
                    }
                    // Branch to the splice continuation: the host
                    // block's remaining code is emitted there.
                    let cont = self.w_splice_cont.expect("splice continuation");
                    be(self.builder.build_unconditional_branch(cont), span)?;
                    self.builder.position_at_end(cont);
                    return Ok(());
                }
                if self.w_poll.is_some() {
                    // Async completion: resolve the task's promise
                    // with the (transferred) result, release the
                    // closure environment, and finish the frame.
                    let poll = self.w_poll.clone().unwrap();
                    let frame = poll.frame;
                    let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                    let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                    let z = self.context.i64_type().const_zero();
                    let promise = self.load_ptr_at(frame, FRAME_PROMISE_OFF, span)?;
                    if let Some(v) = &value {
                        let v = v.clone();
                        self.consume_temp(&v);
                        self.mark_value_shared(&v, span)?;
                        let (s0, s1, mask) = self.marshal_payload(&v, span)?;
                        let mask_v = self.context.i64_type().const_int(mask, false);
                        self.call_runtime(
                            "eris_promise_resolve",
                            None,
                            &[pt, i64t, i64t, i64t],
                            &[promise.into(), s0.into(), s1.into(), mask_v.into()],
                            span,
                        )?;
                    } else {
                        self.call_runtime(
                            "eris_promise_resolve",
                            None,
                            &[pt, i64t, i64t, i64t],
                            &[promise.into(), z.into(), z.into(), z.into()],
                            span,
                        )?;
                    }
                    if matches!(
                        self.mir.bodies[self.w_body].prefix,
                        eris_mir::BodyPrefix::Env
                    ) {
                        let env = self.load_ptr_at(frame, FRAME_ENV_OFF, span)?;
                        self.call_release(env, span)?;
                    }
                    self.poll_unwind_handlers(span)?;
                    self.call_runtime("eris_task_finish", None, &[pt], &[frame.into()], span)?;
                    self.call_runtime(
                        "eris_task_frame_release",
                        None,
                        &[pt],
                        &[frame.into()],
                        span,
                    )?;
                    be(self.builder.build_return(None), span)?;
                    return Ok(());
                }
                let ret_ty = self.ret_ty.clone();
                if ret_ty == Type::Void {
                    if let Some(v) = &value {
                        let v = v.clone();
                        self.consume_temp(&v);
                        self.release_val(&v, span)?;
                    }
                    be(self.builder.build_return(None), span)?;
                    return Ok(());
                }
                if let Some(outs) = self.ret_out.clone() {
                    if let Some(v) = &value {
                        self.consume_temp(v);
                        let leaves = Self::flatten(&v.val);
                        for (slot, leaf) in outs.iter().zip(leaves.iter()) {
                            be(self.builder.build_store(*slot, *leaf), span)?;
                        }
                    }
                    be(self.builder.build_return(None), span)?;
                    return Ok(());
                }
                let leaves = self.leaf_types(&ret_ty).unwrap_or_default();
                match (leaves.len(), value) {
                    (_, Some(v)) => {
                        self.consume_temp(&v);
                        let flat = Self::flatten(&v.val);
                        match flat.len() {
                            0 => {
                                be(self.builder.build_return(None), span)?;
                            }
                            1 => {
                                be(self.builder.build_return(Some(&flat[0])), span)?;
                            }
                            _ => {
                                be(self.builder.build_return(None), span)?;
                            }
                        }
                    }
                    (0, None) => {
                        be(self.builder.build_return(None), span)?;
                    }
                    (1, None) => {
                        let zero = self.zero_val(&ret_ty);
                        let flat = Self::flatten(&zero.val);
                        be(self.builder.build_return(Some(&flat[0])), span)?;
                    }
                    _ => {
                        be(self.builder.build_return(None), span)?;
                    }
                }
            }
            MirTermKind::Throw(value) => {
                let v = self.val_of(*value, span)?;
                self.consume_temp(&v);
                let ptr = self.expect_heap(&v, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
                let f = self.runtime_fn("eris_throw_at", None, &[pt, pt, i64t, pt, i64t, i32t]);
                let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![ptr.into()];
                args.extend(self.trace_args(span));
                be(self.builder.build_call(f, &args, ""), span)?;
                be(self.builder.build_unreachable(), span)?;
            }
            MirTermKind::Rethrow(value) => {
                let v = self.val_of(*value, span)?;
                self.consume_temp(&v);
                let ptr = self.expect_heap(&v, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                self.call_runtime("eris_throw", None, &[pt], &[ptr.into()], span)?;
                be(self.builder.build_unreachable(), span)?;
            }
            MirTermKind::Setjmp { normal, landing } => {
                // Handler push + setjmp; the exception slot is keyed
                // by the landing block for `CatchValue`.
                let func = self.current_fn.unwrap();
                let _ = func;
                let pt = self.ptr_type();
                let slot_ty: BasicTypeEnum<'ctx> = pt.into();
                let exc_slot = self.entry_alloca(slot_ty, "exc.slot", span)?;
                be(
                    self.builder.build_store(exc_slot, pt.const_null()),
                    span,
                )?;
                let buf = self.entry_alloca_jmp_buf("exc.buf", span)?;
                let pt_t: BasicTypeEnum<'ctx> = pt.into();
                self.call_runtime(
                    "eris_exc_push",
                    None,
                    &[pt_t, pt_t],
                    &[buf.into(), exc_slot.into()],
                    span,
                )?;
                let result = self.call_setjmp(buf, span)?;
                let zero = self.context.i32_type().const_zero();
                let is_normal = be(
                    self.builder.build_int_compare(IntPredicate::EQ, result, zero, "try.normal"),
                    span,
                )?;
                self.w_exc.insert(*landing, exc_slot);
                let n = self.w_blocks[*normal];
                let l = self.w_blocks[*landing];
                be(self.builder.build_conditional_branch(is_normal, n, l), span)?;
            }
            MirTermKind::Suspend { promise, next, state } => {
                let Some(poll) = self.w_poll.clone() else {
                    return err(span, "internal: suspend outside a poll body");
                };
                let frame = poll.frame;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let promise_val = self.val_of(*promise, span)?;
                let promise_ptr = self.expect_heap(&promise_val, span)?;
                let (status, _, _) = self.poll_promise(promise_ptr, span)?;
                let i32t = self.context.i32_type();
                let settled = be(
                    self.builder.build_int_compare(
                        IntPredicate::NE,
                        status,
                        i32t.const_zero(),
                        "susp.settled?",
                    ),
                    span,
                )?;
                let settled_bb = self.append_block("susp.settled");
                let pending_bb = self.append_block("susp.pending");
                be(self.builder.build_conditional_branch(settled, settled_bb, pending_bb), span)?;
                self.builder.position_at_end(settled_bb);
                let target = self.w_blocks[*next];
                be(self.builder.build_unconditional_branch(target), span)?;
                self.builder.position_at_end(pending_bb);
                let state_ptr = self.gep_bytes(frame, FRAME_STATE_OFF, "frame.state", span)?;
                be(
                    self.builder
                        .build_store(state_ptr, i32t.const_int(*state as u64, false)),
                    span,
                )?;
                self.call_runtime("eris_task_frame_retain", None, &[pt], &[frame.into()], span)?;
                let trampoline = self.ensure_resume_trampoline(span)?;
                self.call_runtime(
                    "eris_promise_on_settle",
                    None,
                    &[pt, pt, pt],
                    &[
                        promise_ptr.into(),
                        trampoline.as_global_value().as_pointer_value().into(),
                        frame.into(),
                    ],
                    span,
                )?;
                self.poll_unwind_handlers(span)?;
                be(self.builder.build_return(None), span)?;
            }
            MirTermKind::Dispatch => {
                return err(span, "internal: Dispatch terminator reached code generation");
            }
            MirTermKind::Unreachable => {
                be(self.builder.build_unreachable(), span)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // MIR operations
    // ------------------------------------------------------------------

    /// Emit one MIR operation, producing its result value. Operand
    /// locals are read with `val_of` (borrowed, temp-linked), so the
    /// operation bodies below are the old expression emitters with
    /// their operand evaluation replaced by local reads.
    fn gen_op(
        &mut self,
        op: &MirOp,
        dst_ty: &Type,
        span: Span,
        cur_block: usize,
    ) -> GResult<TVal<'ctx>> {
        match op {
            MirOp::ConstInt(raw) => {
                let value = eris_mir::types::parse_int_literal(raw);
                Ok(TVal::plain(
                    Type::Int64,
                    Val::Scalar(self.context.i64_type().const_int(value as u64, false).into()),
                ))
            }
            MirOp::ConstFloat(value) => Ok(TVal::plain(
                Type::Float64,
                Val::Scalar(self.context.f64_type().const_float(*value).into()),
            )),
            MirOp::ConstBool(b) => Ok(TVal::plain(
                Type::Bool,
                Val::Scalar(self.context.bool_type().const_int(*b as u64, false).into()),
            )),
            MirOp::ConstNull => Ok(TVal::plain(
                Type::Null,
                Val::Scalar(self.context.i64_type().const_zero().into()),
            )),
            MirOp::ConstString(raw) => {
                let v = TVal::plain(Type::String, Val::Heap(self.string_literal(raw)));
                Ok(self.reg_temp(v))
            }
            MirOp::Zero => Ok(self.zero_val(dst_ty)),
            MirOp::Copy(id) => self.copy_local(*id, span),
            MirOp::LoadGlobal(name) => {
                let var = self.globals.get(name).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: format!("internal: unknown global `{name}`"),
                    span,
                })?;
                let v = self.load_var(&var, span)?;
                Ok(self.reg_temp(v))
            }
            MirOp::RawLoadGlobal(name) => {
                // Phase 10: like LoadGlobal but WITHOUT the retain
                // (the RC elision pass proved the global's own
                // reference covers every use of the result).
                let var = self.globals.get(name).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: format!("internal: unknown global `{name}`"),
                    span,
                })?;
                let val = self.load_leaves(&var.ty, &var.slots, span)?;
                let v = TVal::plain(var.ty.clone(), val);
                Ok(self.reg_temp(v))
            }
            MirOp::RawLoad(id) => self.raw_load_local(*id, span),
            MirOp::Convert { src, target } => {
                let v = self.val_of(*src, span)?;
                let target = self.subst_type(target);
                self.convert(v, &target, span)
            }
            MirOp::AdjustStatic { src, target } => {
                let v = self.val_of(*src, span)?;
                let target = self.subst_type(target);
                self.adjust_static(v, &target, span)
            }
            MirOp::Binary { op, l, r } => {
                let l = self.val_of(*l, span)?;
                let r = self.val_of(*r, span)?;
                self.gen_binary(*op, l, r, span)
            }
            MirOp::Unary { op, arg } => {
                let v = self.val_of(*arg, span)?;
                self.gen_unary_op(*op, v, span)
            }
            MirOp::ToString { src } => {
                let v = self.val_of(*src, span)?;
                self.to_string_val(v, span)
            }
            MirOp::StrConcat { l, r } => {
                let l = self.val_of(*l, span)?;
                let r = self.val_of(*r, span)?;
                self.str_concat(l, r, span)
            }
            MirOp::StrAppendLocal { var, r } => {
                let r = self.val_of(*r, span)?;
                self.str_append_local(*var, &r, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::StrAppendGlobal { name, r } => {
                let r = self.val_of(*r, span)?;
                self.str_append_global(name, &r, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::Bump { src, delta } => {
                let v = self.val_of(*src, span)?;
                self.bumped(&v, *delta, span)
            }
            MirOp::Compound { op, cur, value, target } => {
                let cur = self.val_of(*cur, span)?;
                let value = self.val_of(*value, span)?;
                let target = self.subst_type(target);
                self.compound_apply(*op, cur, value, &target, span)
            }
            MirOp::ValuesEqual { l, r } => {
                let l = self.val_of(*l, span)?;
                let r = self.val_of(*r, span)?;
                let eq = self.values_equal(&l, &r, span)?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(eq.into())))
            }
            MirOp::UpdateLocal { local, op, prefix } => {
                let delta = match op {
                    UpdateOperator::Increment => 1i64,
                    UpdateOperator::Decrement => -1i64,
                };
                let var = self.local_var(*local, span)?;
                // A boxed (captured) variable may be task-shared:
                // the read-modify-write runs under the cell's op
                // lock (a no-op unless the cell is shared).
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                if let Some(cell) = var.cell {
                    self.call_runtime("eris_op_lock", None, &[pt], &[cell.into()], span)?;
                }
                let old = self.load_var(&var, span)?;
                let new = self.bumped(&old, delta, span)?;
                self.store_var(&var, new.clone(), span)?;
                if var.cell.is_some() {
                    self.call_runtime("eris_op_unlock", None, &[], &[], span)?;
                }
                Ok(if *prefix { new } else { old })
            }
            MirOp::UpdateProp { obj, prop, op, prefix } => {
                let delta = match op {
                    UpdateOperator::Increment => 1i64,
                    UpdateOperator::Decrement => -1i64,
                };
                let obj = self.val_of(*obj, span)?;
                // The object may be task-shared: the whole
                // read-modify-write runs under its op lock (a no-op
                // unless the object is shared).
                let obj_ptr = if is_heap_type(&obj.ty) {
                    let ptr = self.expect_heap(&obj, span)?;
                    let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                    self.call_runtime("eris_op_lock", None, &[pt], &[ptr.into()], span)?;
                    Some(ptr)
                } else {
                    None
                };
                let result = match prop {
                    MirProp::Computed(index) => {
                        let Type::Array(elem) = obj.ty.clone() else {
                            return unsupported(span, "`++`/`--` on this target");
                        };
                        let arr = self.expect_heap(&obj, span)?;
                        let idx_v = self.val_of(*index, span)?;
                        let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                        let idx = self.to_i64(idx, &idx_v.ty, span)?;
                        self.array_bounds_check(arr, idx, span)?;
                        let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                        let old = self.load_element(&elem, elem_ptr, false, span)?;
                        let new = self.bumped(&old, delta, span)?;
                        self.store_element(&elem, elem_ptr, &new, false, span)?;
                        Ok(if *prefix { new } else { old })
                    }
                    MirProp::Named(name) => {
                        if matches!(obj.ty, Type::Object(_) | Type::Tuple(_) | Type::Named(..)) {
                            let old = self.load_named_field(&obj, name, span)?;
                            let new = self.bumped(&old, delta, span)?;
                            self.store_named_field(&obj, name, new.clone(), span)?;
                            Ok(if *prefix { new } else { old })
                        } else {
                            unsupported(span, "`++`/`--` on this target")
                        }
                    }
                };
                if obj_ptr.is_some() {
                    self.call_runtime("eris_op_unlock", None, &[], &[], span)?;
                }
                result
            }
            MirOp::ArrayLiteral { elems, tuple } => {
                self.gen_array_literal(elems, tuple.clone(), &dst_ty, span)
            }
            MirOp::ObjectLiteral { target, fields } => {
                let target = self.subst_type(target);
                self.gen_object_literal(&target, fields, span)
            }
            MirOp::MapLiteral { target, items } => {
                let target = self.subst_type(target);
                self.gen_map_literal(&target, items, span)
            }
            MirOp::MemberGet { obj, prop, optional } => {
                let obj = self.val_of(*obj, span)?;
                self.gen_member_get(obj, prop, *optional, dst_ty, span)
            }
            MirOp::CallMember { obj, prop, args, optional } => {
                let obj = self.val_of(*obj, span)?;
                self.gen_call_member(obj, prop, args, *optional, dst_ty, span)
            }
            MirOp::ConsoleBegin { stderr } => {
                let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
                self.call_runtime(
                    "eris_print_set_stream",
                    None,
                    &[i8t],
                    &[self.context.i8_type().const_int(*stderr as u64, false).into()],
                    span,
                )?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::ConsoleSpace => {
                self.call_runtime("eris_print_space", None, &[], &[], span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::ConsolePrint { value } => {
                let value = self.val_of(*value, span)?;
                self.print_value(value, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::ConsoleEnd => {
                self.call_runtime("eris_print_newline", None, &[], &[], span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::MathCall { method, args } => {
                let args: Vec<MirCallArg> =
                    args.iter().map(|id| MirCallArg::Value(*id)).collect();
                self.gen_math_call(method, &args, span)
            }
            MirOp::StringCall { method, args } => {
                let args: Vec<MirCallArg> =
                    args.iter().map(|id| MirCallArg::Value(*id)).collect();
                self.gen_string_call(method, &args, span)
            }
            MirOp::JsonCall { method, args } => {
                let args: Vec<MirCallArg> =
                    args.iter().map(|id| MirCallArg::Value(*id)).collect();
                let target = if method == "parse" { Some(dst_ty) } else { None };
                self.gen_json_call(method, &args, target, span)
            }
            MirOp::ParseCall { name, args } => {
                let args: Vec<MirCallArg> =
                    args.iter().map(|id| MirCallArg::Value(*id)).collect();
                self.gen_parse_call(name, &args, span)
            }
            MirOp::AtomicCall { callee } => {
                // Hold every guard stripe for the callback's duration
                // (runtime `eris_atomic_begin`/`_end`). If the
                // callback throws, the longjmp skips the `_end` call
                // and the exception machinery's guard truncation
                // releases the stripes while unwinding — the two
                // paths are complementary, never both.
                let callee = self.val_of(*callee, span)?;
                self.call_runtime("eris_atomic_begin", None, &[], &[], span)?;
                let result = self.gen_closure_call(callee, &[], span);
                self.call_runtime("eris_atomic_end", None, &[], &[], span)?;
                result
            }
            MirOp::CallValue { callee, args } => {
                let callee = self.val_of(*callee, span)?;
                self.gen_closure_call(callee, args, span)
            }
            MirOp::CallPlain { decl, args } => {
                let info = self
                    .w_fn_infos
                    .get(decl)
                    .or_else(|| self.fn_infos.get(decl))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: function not declared".to_string(),
                        span,
                    })?;
                self.gen_plain_call(&info, args, span)
            }
            MirOp::CallC { decl, args } => {
                let info = self
                    .w_fn_infos
                    .get(decl)
                    .or_else(|| self.fn_infos.get(decl))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: C function not declared".to_string(),
                        span,
                    })?;
                let decl_name = self.mir.fn_decls[*decl]
                    .name
                    .clone()
                    .unwrap_or_default();
                self.gen_c_call(&info, &decl_name, args, span)
            }
            MirOp::AddrOf { root, steps, pointee } => {
                let (addr, _) = self.place_address(root, steps, span)?;
                let ty = Type::Pointer(Box::new(self.subst_type(pointee)));
                Ok(TVal::plain(ty, Val::Scalar(addr.into())))
            }
            MirOp::DerefLoad { ptr } => {
                let ptr = self.val_of(*ptr, span)?;
                let p = self.expect_scalar(&ptr, span)?.into_pointer_value();
                let v = self.load_element(dst_ty, p, false, span)?;
                Ok(self.reg_temp(v))
            }
            MirOp::DerefStore { ptr, value } => {
                let ptr = self.val_of(*ptr, span)?;
                let p = self.expect_scalar(&ptr, span)?.into_pointer_value();
                let value = self.val_of(*value, span)?;
                let pointee = match &ptr.ty {
                    Type::Pointer(inner) => (**inner).clone(),
                    Type::CString => Type::UInt8,
                    other => other.clone(),
                };
                let pointee = self.subst_type(&pointee);
                let value = self.convert(value, &pointee, span)?;
                self.store_element(&pointee, p, &value, false, span)?;
                self.consume_temp(&value);
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::PtrAdd { ptr, offset, pointee, subtract } => {
                let ptr = self.val_of(*ptr, span)?;
                let p = self.expect_scalar(&ptr, span)?.into_pointer_value();
                let offset = self.val_of(*offset, span)?;
                let offset_ty = offset.ty.clone();
                let off = self.expect_scalar(&offset, span)?.into_int_value();
                let off = self.to_i64(off, &offset_ty, span)?;
                let pointee = self.subst_type(pointee);
                let off = if *subtract {
                    be(self.builder.build_int_neg(off, "ptr.neg"), span)?
                } else {
                    off
                };
                // A GEP over the pointee type scales by its size;
                // anything else falls back to byte arithmetic.
                let out = match self.leaf_types(&pointee) {
                    Some(leaves) if leaves.len() == 1 => be(
                        // SAFETY: pointer arithmetic inside `unsafe {}`
                        // is the caller's responsibility, exactly as in
                        // C; the result is only dereferenced there too.
                        unsafe { self.builder.build_gep(leaves[0], p, &[off], "ptr.add") },
                        span,
                    )?,
                    _ => {
                        let (size, _) = elem_layout(&pointee).unwrap_or((1, 0));
                        let bytes = be(
                            self.builder.build_int_mul(
                                off,
                                self.context.i64_type().const_int(size, false),
                                "ptr.bytes",
                            ),
                            span,
                        )?;
                        self.gep_dyn(p, bytes, span)?
                    }
                };
                Ok(TVal::plain(dst_ty.clone(), Val::Scalar(out.into())))
            }
            MirOp::PtrFieldGet { ptr, name } => {
                let ptr = self.val_of(*ptr, span)?;
                let p = self.expect_scalar(&ptr, span)?.into_pointer_value();
                let pointee = match &ptr.ty {
                    Type::Pointer(inner) => (**inner).clone(),
                    other => other.clone(),
                };
                let pointee = self.subst_type(&pointee);
                let Type::ValueStruct(_, fields) = &pointee else {
                    return err(span, format!("field access through a non-struct pointer `{pointee}`"));
                };
                let fields = fields.clone();
                let Some(index) = fields.iter().position(|(n, _)| n == name) else {
                    return err(span, format!("value type `{pointee}` has no field `{name}`"));
                };
                let field_ty = fields[index].1.clone();
                let struct_ty = self.value_struct_type(&fields).ok_or_else(|| {
                    CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: no struct type".to_string(),
                        span,
                    }
                })?;
                let field_ptr = be(
                    self.builder
                        .build_struct_gep(struct_ty, p, index as u32, "ptr.field"),
                    span,
                )?;
                let v = self.load_element(&field_ty, field_ptr, false, span)?;
                Ok(self.reg_temp(v))
            }
            MirOp::PtrFieldSet { ptr, name, value } => {
                let ptr = self.val_of(*ptr, span)?;
                let p = self.expect_scalar(&ptr, span)?.into_pointer_value();
                let pointee = match &ptr.ty {
                    Type::Pointer(inner) => (**inner).clone(),
                    other => other.clone(),
                };
                let pointee = self.subst_type(&pointee);
                let Type::ValueStruct(_, fields) = &pointee else {
                    return err(span, format!("field access through a non-struct pointer `{pointee}`"));
                };
                let fields = fields.clone();
                let Some(index) = fields.iter().position(|(n, _)| n == name) else {
                    return err(span, format!("value type `{pointee}` has no field `{name}`"));
                };
                let field_ty = fields[index].1.clone();
                let struct_ty = self.value_struct_type(&fields).ok_or_else(|| {
                    CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: no struct type".to_string(),
                        span,
                    }
                })?;
                let field_ptr = be(
                    self.builder
                        .build_struct_gep(struct_ty, p, index as u32, "ptr.field"),
                    span,
                )?;
                let value = self.val_of(*value, span)?;
                let value = self.convert(value, &field_ty, span)?;
                self.store_element(&field_ty, field_ptr, &value, false, span)?;
                self.consume_temp(&value);
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::PlaceLoad { root, steps } => {
                let (addr, ty) = self.place_address(root, steps, span)?;
                let v = self.load_element(&ty, addr, true, span)?;
                Ok(self.reg_temp(v))
            }
            MirOp::PlaceStore { root, steps, value } => {
                let (addr, ty) = self.place_address(root, steps, span)?;
                let value = self.val_of(*value, span)?;
                let value = self.convert(value, &ty, span)?;
                self.store_element(&ty, addr, &value, false, span)?;
                self.consume_temp(&value);
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::PlaceCall { root, steps, name, args } => {
                let (addr, ty) = self.place_address(root, steps, span)?;
                self.gen_place_call(addr, &ty, name, args, span)
            }
            MirOp::CallGeneric { decl_span, type_args, args } => {
                let decl = self.mir.fn_decl_by_span.get(decl_span).copied().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "internal: generic function definition not found".to_string(),
                    span,
                })?;
                let type_args: Vec<Type> =
                    type_args.iter().map(|t| self.subst_type(t)).collect();
                self.gen_generic_call(decl, &type_args, args, span)
            }
            MirOp::CallNative { symbol, trace_name, args } => {
                let info = self
                    .mir
                    .fn_decls
                    .iter()
                    .position(|d| d.is_native && d.name.as_deref() == Some(trace_name.as_str()))
                    .and_then(|idx| self.fn_infos.get(&idx))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("internal: native function `{symbol}` not declared"),
                        span,
                    })?;
                self.gen_plain_call(&info, args, span)
            }
            MirOp::CallStatic { class, type_args, name, args } => {
                let type_args: Vec<Type> =
                    type_args.iter().map(|t| self.subst_type(t)).collect();
                self.ensure_class_instance(class, &type_args, span)?;
                let key = (class.clone(), args_key(&type_args), name.clone());
                if let Some(info) = self.static_fns.get(&key).cloned() {
                    return self.gen_plain_call(&info, args, span);
                }
                // A static field of function type, called through its
                // loaded value.
                let fkey = (class.clone(), name.clone());
                if let Some(var) = self.static_fields.get(&fkey).cloned() {
                    if matches!(var.ty, Type::Function(..)) {
                        let v = self.load_var(&var, span)?;
                        let v = self.reg_temp(v);
                        return self.gen_closure_call(v, args, span);
                    }
                }
                err(span, format!("class `{class}` has no static method `{name}`"))
            }
            MirOp::CallSuperMethod { name, args } => {
                self.gen_super_method_call(name, args, span)
            }
            MirOp::SuperCtor { args, forward } => {
                self.gen_super_ctor(args, *forward, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::FnValue { decl_span } => {
                let decl = self.mir.fn_decl_by_span.get(decl_span).copied().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "internal: function not found".to_string(),
                    span,
                })?;
                let info = self
                    .w_fn_infos
                    .get(&decl)
                    .or_else(|| self.fn_infos.get(&decl))
                    .cloned()
                    .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: "internal: function not declared".to_string(),
                        span,
                    })?;
                self.gen_fn_value(&info, span)
            }
            MirOp::MakeClosure { body, captures } => {
                self.gen_make_closure(*body, captures, dst_ty, span)
            }
            MirOp::BoundMethod { obj, name } => {
                let obj = self.val_of(*obj, span)?;
                self.gen_bound_method_value(obj, name, span)
            }
            MirOp::New { class, type_args, args } => {
                let type_args: Vec<Type> =
                    type_args.iter().map(|t| self.subst_type(t)).collect();
                self.gen_new_class(class, &type_args, args, span)
            }
            MirOp::NewBuiltin { kind, type_args, args } => {
                let type_args: Vec<Type> =
                    type_args.iter().map(|t| self.subst_type(t)).collect();
                self.gen_new_builtin(kind, &type_args, args, dst_ty, span)
            }
            MirOp::LoadStaticField { class, field } => {
                let key = (class.clone(), field.clone());
                let var = self.static_fields.get(&key).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: format!("internal: unknown static field `{class}.{field}`"),
                    span,
                })?;
                let v = self.load_var(&var, span)?;
                Ok(self.reg_temp(v))
            }
            MirOp::LoadNamedField { obj, name } => {
                let obj = self.val_of(*obj, span)?;
                self.load_named_field(&obj, name, span)
            }
            MirOp::StoreNamedField { obj, name, value } => {
                let obj = self.val_of(*obj, span)?;
                let value = self.val_of(*value, span)?;
                self.store_named_field(&obj, name, value, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::InstanceOf { obj, target } => {
                let obj = self.val_of(*obj, span)?;
                self.gen_instanceof_val(&obj, target, span)
            }
            MirOp::AssignErrorMessage { obj, value } => {
                let obj = self.val_of(*obj, span)?;
                let value = self.val_of(*value, span)?;
                let value = self.convert(value, &Type::String, span)?;
                let err_ptr = self.expect_heap(&obj, span)?;
                let old = self.load_ptr_at(err_ptr, ERR_MSG_OFF, span)?;
                let new = self.expect_heap(&value, span)?;
                self.store_ptr_at(err_ptr, ERR_MSG_OFF, new, span)?;
                self.consume_temp(&value);
                self.call_release(old, span)?;
                self.call_retain(new, span)?;
                let v = TVal::plain(Type::String, Val::Heap(new));
                Ok(self.reg_temp(v))
            }
            MirOp::LoadElement { arr, index, elem_ty, retain } => {
                let arr = self.val_of(*arr, span)?;
                let arr_ptr = self.expect_heap(&arr, span)?;
                let idx_v = self.val_of(*index, span)?;
                let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                let idx = self.to_i64(idx, &idx_v.ty, span)?;
                let elem_ty = self.subst_type(elem_ty);
                let elem_ptr = self.array_elem_ptr(arr_ptr, idx, &elem_ty, span)?;
                let v = self.load_element(&elem_ty, elem_ptr, *retain, span)?;
                Ok(if *retain { self.reg_temp(v) } else { v })
            }
            MirOp::StoreElement { arr, index, value, elem_ty, release_old } => {
                let arr = self.val_of(*arr, span)?;
                let arr_ptr = self.expect_heap(&arr, span)?;
                let idx_v = self.val_of(*index, span)?;
                let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                let idx = self.to_i64(idx, &idx_v.ty, span)?;
                let elem_ty = self.subst_type(elem_ty);
                let elem_ptr = self.array_elem_ptr(arr_ptr, idx, &elem_ty, span)?;
                let value = self.val_of(*value, span)?;
                self.store_element(&elem_ty, elem_ptr, &value, *release_old, span)?;
                self.mark_stored_value(arr_ptr, &value, span)?;
                // The element takes over the value's reference, like
                // every other store sink (`store_field`,
                // `array_push_value`, `store_var` all consume): mark
                // the temporary consumed so a later MIR `Release` of
                // the source temporary — emitted when the lowering's
                // nullable/base-class conversion aliased it — does
                // not drop the reference the array now holds.
                self.consume_temp(&value);
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::BoundsCheck { arr, index } => {
                let arr = self.val_of(*arr, span)?;
                let arr_ptr = self.expect_heap(&arr, span)?;
                let idx_v = self.val_of(*index, span)?;
                let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                let idx = self.to_i64(idx, &idx_v.ty, span)?;
                self.array_bounds_check(arr_ptr, idx, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::ArrayLength { arr } => {
                let arr = self.val_of(*arr, span)?;
                let arr_ptr = self.expect_heap(&arr, span)?;
                let n = self.load_u64_at(arr_ptr, ARR_LEN_OFF, span)?;
                Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
            }
            MirOp::MapLength { map } => {
                let map = self.val_of(*map, span)?;
                let map_ptr = self.expect_heap(&map, span)?;
                let n = self.load_u64_at(map_ptr, MAP_LEN_OFF, span)?;
                Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
            }
            MirOp::StrLenChars { src } => {
                let src = self.val_of(*src, span)?;
                let n = self.str_len_chars(&src, span)?;
                Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
            }
            MirOp::ForEachMapNext { map, index, key_ty, val_ty, keys_only } => {
                let map = self.val_of(*map, span)?;
                let map_ptr = self.expect_heap(&map, span)?;
                let idx_v = self.val_of(*index, span)?;
                let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                let key_ty = self.subst_type(key_ty);
                let val_ty = val_ty.as_ref().map(|t| self.subst_type(t));
                self.gen_for_each_map_next(map_ptr, idx, &key_ty, val_ty.as_ref(), *keys_only, span)
            }
            MirOp::LoadTupleField { obj, index } => {
                let obj = self.val_of(*obj, span)?;
                self.load_named_field(&obj, &index.to_string(), span)
            }
            MirOp::ArrayRest { arr, from, elem_ty } => {
                let arr = self.val_of(*arr, span)?;
                let arr_ptr = self.expect_heap(&arr, span)?;
                let len = self.load_u64_at(arr_ptr, ARR_LEN_OFF, span)?;
                let elem_ty = self.subst_type(elem_ty);
                self.array_rest(arr_ptr, len, *from, &elem_ty, span)
            }
            MirOp::ObjectRest { src, target } => {
                let src = self.val_of(*src, span)?;
                let target = self.subst_type(target);
                self.gen_object_rest(&src, &target, span)
            }
            MirOp::TupleRest { src, from, target } => {
                let src = self.val_of(*src, span)?;
                let target = self.subst_type(target);
                self.gen_tuple_rest(&src, *from, &target, span)
            }
            MirOp::NullablePresent { src } => {
                let src = self.val_of(*src, span)?;
                let present = self.nullable_present(&src, span)?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(present.into())))
            }
            MirOp::UnwrapNullable { src, inner } => {
                let src = self.val_of(*src, span)?;
                let inner = self.subst_type(inner);
                Ok(self.unwrap_nullable(src, &inner))
            }
            MirOp::UnwrapLiteralUnion { src, target } => {
                let src = self.val_of(*src, span)?;
                let target = self.subst_type(target);
                self.unwrap_literal_union(src, &target, span)
            }
            MirOp::ErrorNew { src } => {
                let src = self.val_of(*src, span)?;
                let (ptr, len) = self.str_bytes(&src, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let obj = self
                    .call_runtime("eris_error_new", Some(pt), &[pt, i64t], &[ptr.into(), len.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                let v = TVal::plain(Type::Error, Val::Heap(obj));
                Ok(self.reg_temp(v))
            }
            MirOp::CatchValue => {
                let slot = self.w_exc.get(&cur_block).copied().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "internal: catch value outside a landing block".to_string(),
                    span,
                })?;
                let ptr = be(
                    self.builder.build_load(self.ptr_type(), slot, "exc"),
                    span,
                )?
                .into_pointer_value();
                Ok(TVal::plain(Type::Error, Val::Heap(ptr)))
            }
            MirOp::Splice { body } => {
                let bindings: Vec<Option<TVal<'ctx>>> = Vec::new();
                self.gen_spliced_body(*body, &bindings, span)
            }
            MirOp::Await { promise } => {
                let pv = self.val_of(*promise, span)?;
                let ptr = self.expect_heap(&pv, span)?;
                self.gen_await_extract(ptr, dst_ty, span)
            }
            MirOp::AwaitResult { promise } => {
                let pv = self.val_of(*promise, span)?;
                let ptr = self.expect_heap(&pv, span)?;
                self.gen_await_extract(ptr, dst_ty, span)
            }
            MirOp::PromiseCall { method, args } => {
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                match method.as_str() {
                    "resolve" => {
                        let value = self.val_of(args[0], span)?;
                        let promise = self
                            .call_runtime("eris_promise_new", Some(pt), &[], &[], span)?
                            .unwrap()
                            .into_pointer_value();
                        if !matches!(value.ty, Type::Void) {
                            self.consume_temp(&value);
                            self.retain_val(&value, span)?;
                            self.mark_value_shared(&value, span)?;
                            let (s0, s1, mask) = self.marshal_payload(&value, span)?;
                            let mask_v = self.context.i64_type().const_int(mask, false);
                            self.call_runtime(
                                "eris_promise_resolve",
                                None,
                                &[pt, i64t, i64t, i64t],
                                &[promise.into(), s0.into(), s1.into(), mask_v.into()],
                                span,
                            )?;
                        } else {
                            let z = self.context.i64_type().const_zero();
                            self.call_runtime(
                                "eris_promise_resolve",
                                None,
                                &[pt, i64t, i64t, i64t],
                                &[promise.into(), z.into(), z.into(), z.into()],
                                span,
                            )?;
                        }
                        Ok(self.reg_temp(TVal::plain(dst_ty.clone(), Val::Heap(promise))))
                    }
                    "all" | "race" => {
                        let race = method == "race";
                        let arr_val = self.val_of(args[0], span)?;
                        let arr = self.expect_heap(&arr_val, span)?;
                        // The element type T: dst is Promise<Array<T>>
                        // for all, Promise<T> for race.
                        let elem = match dst_ty {
                            Type::Named(name, targs) if name == "Promise" => {
                                match targs.first() {
                                    Some(Type::Array(elem)) if !race => (**elem).clone(),
                                    Some(t) => t.clone(),
                                    None => Type::Void,
                                }
                            }
                            _ => Type::Void,
                        };
                        if !race && !self.payload_direct(&elem) {
                            return unsupported(
                                span,
                                &format!(
                                    "Promise.all over `{elem}` results (payload too large); \
                                     await the promises individually"
                                ),
                            );
                        }
                        let (esize, ekind) = elem_layout(&elem).unwrap_or((8, EK_HEAP));
                        let result = self
                            .call_runtime(
                                "eris_promise_all",
                                Some(pt),
                                &[pt, i64t, i64t, self.context.i8_type().into()],
                                &[
                                    arr.into(),
                                    self.context.i64_type().const_int(esize, false).into(),
                                    self.context.i64_type().const_int(ekind as u64, false).into(),
                                    self.context
                                        .i8_type()
                                        .const_int(u64::from(race), false)
                                        .into(),
                                ],
                                span,
                            )?
                            .unwrap()
                            .into_pointer_value();
                        Ok(self.reg_temp(TVal::plain(dst_ty.clone(), Val::Heap(result))))
                    }
                    _ => unsupported(span, &format!("Promise.{method}")),
                }
            }
            MirOp::PanicMsg(message) => {
                self.call_panic_msg(message, span)?;
                Ok(TVal::plain(Type::Never, Val::None))
            }
            MirOp::GenFnBody { decl } => {
                self.gen_fn_body_op(*decl, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::GenClassBodies { class } => {
                let decl = self.class_decls[class];
                if decl.type_params.is_empty() {
                    self.gen_class_bodies(class, &[], span)?;
                }
                Ok(TVal::plain(Type::Void, Val::None))
            }
            MirOp::DeclareFn { decl } => {
                if !self.fn_infos.contains_key(decl) && !self.w_fn_infos.contains_key(decl) {
                    self.declare_decl(*decl)?;
                }
                Ok(TVal::plain(Type::Void, Val::None))
            }
        }
    }

    // ------------------------------------------------------------------
    // Operation helpers (ports of the old expression emitters)
    // ------------------------------------------------------------------

    fn gen_unary_op(
        &mut self,
        op: UnaryOperator,
        v: TVal<'ctx>,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match op {
            UnaryOperator::TypeOf => {
                // Lowering handles `typeof` (blocks for nullable
                // operands, a constant otherwise); reaching here the
                // operand type is known statically.
                let name = eris_mir::types::type_name_of(&v.ty);
                let out = TVal::plain(Type::String, Val::Heap(self.string_literal(name)));
                Ok(self.reg_temp(out))
            }
            UnaryOperator::Delete => unsupported(span, "`delete`"),
            UnaryOperator::Void => unsupported(span, "`void`"),
            UnaryOperator::Await => unsupported(span, "`await` (Phase 8)"),
            UnaryOperator::Not => {
                let b = self.expect_int(&v, span)?;
                let zero = b.get_type().const_zero();
                let r = be(self.builder.build_int_compare(IntPredicate::EQ, b, zero, "not"), span)?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(r.into())))
            }
            UnaryOperator::BitNot => {
                let x = self.expect_scalar(&v, span)?.into_int_value();
                let r = be(self.builder.build_not(x, "bitnot"), span)?;
                Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
            }
            UnaryOperator::Positive => {
                if !is_numeric(&v.ty) {
                    return err(span, "unary `+` needs a number");
                }
                Ok(v)
            }
            UnaryOperator::Negate => match v.val.clone() {
                Val::Scalar(BasicValueEnum::IntValue(x)) => {
                    let r = be(self.builder.build_int_neg(x, "neg"), span)?;
                    Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
                }
                Val::Scalar(BasicValueEnum::FloatValue(x)) => {
                    let r = be(self.builder.build_float_neg(x, "neg"), span)?;
                    Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
                }
                _ => err(span, "unary `-` needs a number"),
            },
        }
    }

    /// Member access as a value (the old `gen_member_on`).
    fn gen_member_get(
        &mut self,
        obj: TVal<'ctx>,
        prop: &MirProp,
        optional: bool,
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let _ = dst_ty;
        match prop {
            MirProp::Named(name) => match (&obj.ty, name.as_str()) {
                (t, "length") if is_stringy(t) => {
                    let n = self.str_len_chars(&obj, span)?;
                    Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
                }
                (Type::Array(_), "length") => {
                    let arr = self.expect_heap(&obj, span)?;
                    let n = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                    Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
                }
                (Type::Error, "message") => {
                    let err = self.expect_heap(&obj, span)?;
                    let msg = self.load_ptr_at(err, ERR_MSG_OFF, span)?;
                    self.call_retain(msg, span)?;
                    let v = TVal::plain(Type::String, Val::Heap(msg));
                    Ok(self.reg_temp(v))
                }
                (Type::Error, "stack") => {
                    let err = self.expect_heap(&obj, span)?;
                    let stack = self.load_ptr_at(err, ERR_STACK_OFF, span)?;
                    self.call_retain(stack, span)?;
                    let v = TVal::plain(Type::String, Val::Heap(stack));
                    Ok(self.reg_temp(v))
                }
                (Type::Map(..), "size") | (Type::Set(_), "size") => {
                    let map = self.expect_heap(&obj, span)?;
                    let n = self.load_u64_at(map, MAP_LEN_OFF, span)?;
                    Ok(TVal::plain(Type::Int64, Val::Scalar(n.into())))
                }
                (Type::Object(_), _) | (Type::Tuple(_), _) | (Type::Named(..), _) => {
                    if self.shape_has_field(&obj.ty, name, span) {
                        self.load_named_field(&obj, name, span)
                    } else {
                        self.gen_bound_method_value(obj, name, span)
                    }
                }
                // Phase 9: a field of a value type is extracted from
                // the aggregate value.
                (Type::ValueStruct(_, fields), _) => {
                    let Some(index) = fields.iter().position(|(n, _)| n == name) else {
                        return err(
                            span,
                            format!("value type `{}` has no field `{name}`", obj.ty),
                        );
                    };
                    let field_ty = fields[index].1.clone();
                    let agg = self.expect_scalar(&obj, span)?.into_struct_value();
                    let piece = be(
                        self.builder.build_extract_value(agg, index as u32, "vfield"),
                        span,
                    )?;
                    Ok(TVal::plain(field_ty, Val::Scalar(piece)))
                }
                (Type::Union(_), _) => self.gen_union_member(&obj, name, span),
                (Type::Nullable(_), _) => {
                    let Type::Nullable(inner) = &obj.ty else { unreachable!() };
                    let inner = (**inner).clone();
                    let unwrapped = self.unwrap_nullable(obj, &inner);
                    self.gen_member_get(unwrapped, prop, optional, dst_ty, span)
                }
                _ => unsupported(span, &format!("property `.{name}` as a value")),
            },
            MirProp::Computed(index) => {
                if let Type::Nullable(inner) = &obj.ty {
                    let inner = (**inner).clone();
                    let unwrapped = self.unwrap_nullable(obj, &inner);
                    return self.gen_member_get(unwrapped, prop, optional, dst_ty, span);
                }
                if let Type::Tuple(_) = &obj.ty {
                    return unsupported(span, "tuple indexes must be integer literals");
                }
                let idx = self.val_of(*index, span)?;
                let idx_ty = idx.ty.clone();
                let idx = self.expect_scalar(&idx, span)?.into_int_value();
                let idx = self.to_i64(idx, &idx_ty, span)?;
                match &obj.ty {
                    Type::Array(elem) => {
                        let elem = (**elem).clone();
                        let arr = self.expect_heap(&obj, span)?;
                        self.array_bounds_check(arr, idx, span)?;
                        let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                        let v = self.load_element(&elem, elem_ptr, true, span)?;
                        Ok(self.reg_temp(v))
                    }
                    t if is_stringy(t) => {
                        let (ptr, len) = self.str_bytes(&obj, span)?;
                        let count = self.str_len_chars(&obj, span)?;
                        let neg = be(
                            self.builder.build_int_compare(
                                IntPredicate::SLT,
                                idx,
                                self.context.i64_type().const_zero(),
                                "sidx.neg",
                            ),
                            span,
                        )?;
                        let big = be(
                            self.builder.build_int_compare(IntPredicate::SGE, idx, count, "sidx.big"),
                            span,
                        )?;
                        let oob = be(self.builder.build_or(neg, big, "sidx.oob"), span)?;
                        let ok_bb = self.append_block("sidx.ok");
                        let bad_bb = self.append_block("sidx.bad");
                        be(self.builder.build_conditional_branch(oob, bad_bb, ok_bb), span)?;
                        self.builder.position_at_end(bad_bb);
                        self.call_throw_error("string index out of bounds", span)?;
                        self.builder.position_at_end(ok_bb);
                        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                        let ch = self
                            .call_runtime(
                                "eris_str_char_at",
                                Some(pt),
                                &[pt, i64t, i64t],
                                &[ptr.into(), len.into(), idx.into()],
                                span,
                            )?
                            .unwrap()
                            .into_pointer_value();
                        let v = TVal::plain(Type::String, Val::Heap(ch));
                        Ok(self.reg_temp(v))
                    }
                    _ => unsupported(span, "indexing this type"),
                }
            }
        }
    }

    /// A method call through a member (the old `gen_method_call`
    /// dispatch; console/Math/JSON/super/class-name callees are
    /// separate MIR operations by the time we get here).
    fn gen_call_member(
        &mut self,
        obj: TVal<'ctx>,
        prop: &MirProp,
        args: &[MirCallArg],
        optional: bool,
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let name = match prop {
            MirProp::Named(name) => name.clone(),
            MirProp::Computed(_) => return unsupported(span, "calls through members"),
        };
        if optional {
            if let Type::Nullable(inner) = &obj.ty {
                let inner = (**inner).clone();
                let unwrapped = self.unwrap_nullable(obj, &inner);
                return self.gen_call_member(unwrapped, prop, args, false, dst_ty, span);
            }
        }
        if let Type::Named(cname, targs) = &obj.ty {
            if cname == "Channel" {
                let targs = targs.clone();
                return self.gen_channel_call(&obj, &name, &targs, args, dst_ty, span);
            }
        }
        let result = self.dispatch_method(obj, &name, args, span, dst_ty)?;
        // Method arguments are borrowed by the dispatch (the bodies
        // retain what they keep); the caller's argument temporaries
        // are released now — the method-call instance of the call
        // argument ownership convention. Arguments a method body
        // consumed itself (e.g. `push`, whose push takes the value's
        // reference over) are already marked consumed and skipped.
        for arg in args {
            if let MirCallArg::Value(id) = arg {
                if let Some(&idx) = self.w_local_temps.get(id) {
                    if !self.temps[idx].consumed {
                        self.temps[idx].consumed = true;
                        let obj = self.temps[idx].obj;
                        self.call_release(obj, span)?;
                    }
                }
            }
        }
        Ok(result)
    }

    /// `Channel<T>` methods (Phase 8): values travel as `T?`
    /// payloads; receive returns a promise that resolves with the
    /// value, or with null once the channel is closed and drained.
    fn gen_channel_call(
        &mut self,
        obj: &TVal<'ctx>,
        name: &str,
        targs: &[Type],
        args: &[MirCallArg],
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let chan = self.expect_heap(obj, span)?;
        match name {
            "send" => {
                let elem = targs.first().cloned().unwrap_or(Type::Void);
                // Collapses (`Type::nullable`), as in array
                // `pop`/`at`: a `Channel<T?>` payload is already
                // nullable and must not be wrapped a second time.
                let nullable = Type::nullable(elem);
                let MirCallArg::Value(id) = args[0] else {
                    return err(span, "internal: channel send without a value");
                };
                let value = self.val_of(id, span)?;
                self.consume_temp(&value);
                let value = self.convert(value, &nullable, span)?;
                let (s0, s1, mask) = self.marshal_payload(&value, span)?;
                let mask_v = self.context.i64_type().const_int(mask, false);
                self.call_runtime(
                    "eris_channel_send",
                    None,
                    &[pt, i64t, i64t, i64t],
                    &[chan.into(), s0.into(), s1.into(), mask_v.into()],
                    span,
                )?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            "receive" => {
                let promise = self
                    .call_runtime("eris_channel_receive", Some(pt), &[pt], &[chan.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                Ok(self.reg_temp(TVal::plain(dst_ty.clone(), Val::Heap(promise))))
            }
            "close" => {
                self.call_runtime("eris_channel_close", None, &[pt], &[chan.into()], span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            _ => unsupported(span, &format!("Channel method `{name}`")),
        }
    }

    /// The old `gen_array_literal` over MIR element locals.
    fn gen_array_literal(
        &mut self,
        elements: &[eris_mir::MirArrayElem],
        tuple: Option<Vec<Type>>,
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        if let Some(field_tys) = tuple {
            let field_tys: Vec<Type> =
                field_tys.iter().map(|t| self.subst_type(t)).collect();
            let mut fields: Vec<(String, TVal<'ctx>)> = Vec::new();
            for (i, element) in elements.iter().enumerate() {
                let eris_mir::MirArrayElem::Single(id) = element else {
                    return unsupported(span, "spread elements in a tuple literal");
                };
                let v = self.val_of(*id, span)?;
                let v = self.convert(v, &field_tys[i], span)?;
                fields.push((i.to_string(), v));
            }
            let tuple_ty = Type::Tuple(field_tys);
            return self.build_shape(&tuple_ty, &fields, span);
        }
        // Element type: the literal's checked type (carried by the
        // MIR destination local), else the type of the first element
        // seen — the old code's order (checker map, then fallback).
        let mut elem_ty: Option<Type> = match dst_ty {
            Type::Array(elem) => Some((**elem).clone()),
            _ => None,
        };
        let mut arr: Option<PointerValue<'ctx>> = None;
        for element in elements {
            match element {
                eris_mir::MirArrayElem::Single(id) => {
                    let v = self.val_of(*id, span)?;
                    if elem_ty.is_none() {
                        elem_ty = Some(v.ty.clone());
                    }
                    let elem_ty = elem_ty.clone().unwrap();
                    if arr.is_none() {
                        arr = Some(self.new_array(&elem_ty, span)?);
                    }
                    self.array_push_value(arr.unwrap(), &elem_ty, &v, span)?;
                }
                eris_mir::MirArrayElem::Spread(id) => {
                    let v = self.val_of(*id, span)?;
                    let Type::Array(source_elem) = v.ty.clone() else {
                        return err(span, "a spread element must be an array".to_string());
                    };
                    let source_elem = (*source_elem).clone();
                    if elem_ty.is_none() {
                        elem_ty = Some(source_elem.clone());
                    }
                    let elem_ty = elem_ty.clone().unwrap();
                    if arr.is_none() {
                        arr = Some(self.new_array(&elem_ty, span)?);
                    }
                    let arr = arr.unwrap();
                    let src_arr = self.expect_heap(&v, span)?;
                    if source_elem == elem_ty {
                        self.array_extend(arr, src_arr, &elem_ty, span)?;
                    } else {
                        let len = self.load_u64_at(src_arr, ARR_LEN_OFF, span)?;
                        let i64ty = self.context.i64_type();
                        let idx_slot = self.entry_alloca(i64ty.into(), "litspread.i", span)?;
                        be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                        let cond_bb = self.append_block("litspread.cond");
                        let body_bb = self.append_block("litspread.body");
                        let end_bb = self.append_block("litspread.end");
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(cond_bb);
                        let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                        let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, len, "litspread.has"), span)?;
                        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                        self.builder.position_at_end(body_bb);
                        let ep = self.array_elem_ptr(src_arr, i, &source_elem, span)?;
                        let piece = self.load_element(&source_elem, ep, true, span)?;
                        self.array_push_value(arr, &elem_ty, &piece, span)?;
                        self.release_val(&piece, span)?;
                        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                        be(self.builder.build_store(idx_slot, next), span)?;
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(end_bb);
                    }
                }
            }
        }
        let Some(elem_ty) = elem_ty else {
            return err(span, "cannot infer the element type of an empty array literal");
        };
        self.check_supported_type(&Type::Array(Box::new(elem_ty.clone())), span)?;
        let arr = match arr {
            Some(arr) => arr,
            None => self.new_array(&elem_ty, span)?,
        };
        let value = TVal::plain(Type::Array(Box::new(elem_ty)), Val::Heap(arr));
        Ok(self.reg_temp(value))
    }

    /// The old `gen_object_literal` for shape/interface/union targets
    /// over MIR field locals (spread and shorthand were expanded by
    /// the lowering; duplicate keys already resolved, later wins).
    fn gen_object_literal(
        &mut self,
        target: &Type,
        fields: &[(String, LocalId)],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let mut values: Vec<(String, TVal<'ctx>)> = Vec::new();
        for (name, id) in fields {
            values.push((name.clone(), self.val_of(*id, span)?));
        }
        match target {
            // Phase 9: build the aggregate field by field.
            Type::ValueStruct(_, field_tys) => {
                let struct_ty = self.value_struct_type(field_tys).ok_or_else(|| {
                    CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                        message: format!("internal: no struct type for `{target}`"),
                        span,
                    }
                })?;
                let mut agg = struct_ty.get_undef();
                for (name, value) in &values {
                    let Some(index) = field_tys.iter().position(|(n, _)| n == name) else {
                        return err(span, format!("value type `{target}` has no field `{name}`"));
                    };
                    let field_ty = field_tys[index].1.clone();
                    let value = self.convert(value.clone(), &field_ty, span)?;
                    let leaf = Self::flatten(&value.val).into_iter().next().ok_or_else(|| {
                        CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                            message: "internal: empty value field".to_string(),
                            span,
                        }
                    })?;
                    agg = be(
                        self.builder.build_insert_value(agg, leaf, index as u32, "vfield"),
                        span,
                    )?
                    .into_struct_value();
                }
                Ok(TVal::plain(target.clone(), Val::Scalar(agg.into())))
            }
            Type::Object(_) => self.build_shape(target, &values, span),
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let layout = self.iface_layout(name, args, span)?;
                let shape_ty = Type::object(
                    values
                        .iter()
                        .map(|(field_name, _)| {
                            let ty = layout
                                .fields
                                .iter()
                                .find(|(n, _)| n == field_name)
                                .map(|(_, t)| t.clone())
                                .unwrap_or(Type::Never);
                            (field_name.clone(), ty)
                        })
                        .collect(),
                );
                let shape = self.build_shape(&shape_ty, &values, span)?;
                self.convert(shape, target, span)
            }
            Type::Union(members) => {
                let members = members.clone();
                for member in &members {
                    let Type::Object(member_fields) = member else {
                        continue;
                    };
                    if !literal_matches_member(&values, member_fields) {
                        continue;
                    }
                    let shape = self.build_shape(member, &values, span)?;
                    return self.convert(shape, target, span);
                }
                err(span, "no union member matches this object literal".to_string())
            }
            _ => err(span, format!("an object literal cannot have type `{target}`")),
        }
    }

    /// The Map arm of the old `gen_object_literal`.
    fn gen_map_literal(
        &mut self,
        target: &Type,
        items: &[(String, LocalId)],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Map(key_ty, val_ty) = target else {
            return err(span, format!("an object literal cannot have type `{target}`"));
        };
        if **key_ty != Type::String {
            return err(span, "object literal keys must be strings".to_string());
        }
        let val_ty = (**val_ty).clone();
        let (val_size, val_kind) = elem_layout(&val_ty).unwrap_or((8, EK_HEAP));
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i64ty = self.context.i64_type();
        let map = self
            .call_runtime(
                "eris_map_new",
                Some(pt),
                &[i64t, i64t, i64t, i64t],
                &[
                    i64ty.const_int(EK_STRING, false).into(),
                    i64ty.const_int(8, false).into(),
                    i64ty.const_int(val_kind, false).into(),
                    i64ty.const_int(val_size, false).into(),
                ],
                span,
            )?
            .unwrap()
            .into_pointer_value();
        let value = self.reg_temp(TVal::plain(target.clone(), Val::Heap(map)));
        for (key_name, id) in items {
            let key_value = TVal::plain(
                Type::String,
                Val::Heap(self.string_literal(key_name)),
            );
            let key_buf = self.entry_alloca_bytes(8, "map.key", span)?;
            self.store_element(&Type::String, key_buf, &key_value, false, span)?;
            let item = self.val_of(*id, span)?;
            let item = self.convert(item, &val_ty, span)?;
            let val_buf = self.entry_alloca_bytes(val_size.max(1) as u32, "map.val", span)?;
            self.store_element(&val_ty, val_buf, &item, false, span)?;
            // `eris_map_set` retains the value for the map; the
            // item's temporary is released at frame end (here: the
            // enclosing statement's temp cleanup).
            self.call_runtime(
                "eris_map_set",
                None,
                &[pt, pt, pt],
                &[map.into(), key_buf.into(), val_buf.into()],
                span,
            )?;
        }
        Ok(value)
    }

    /// The parent-constructor call inside a ctor-init body (the old
    /// gen_ctor_init's parent step + `super_call_args`).
    fn gen_super_ctor(
        &mut self,
        args: &[MirCallArg],
        forward: bool,
        span: Span,
    ) -> GResult<()> {
        let Some((cname, cargs)) = self.current_class.clone() else {
            return err(span, "`super` is only available inside a class method".to_string());
        };
        let decl = self.class_decls[&cname];
        let Some(extends) = &decl.extends else {
            return err(span, format!("class `{cname}` has no parent class"));
        };
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .cloned()
            .zip(cargs.iter().cloned())
            .collect();
        let parent_ty = resolve_type_expr_as(extends, &self.aliases, &subst);
        let Type::Named(parent_name, parent_args) = parent_ty else {
            return err(span, "the parent of a class must be a class".to_string());
        };
        self.ensure_class_instance(&parent_name, &parent_args, span)?;
        let parent_key = (parent_name.clone(), args_key(&parent_args));
        let parent_init = self.ctor_inits[&parent_key];
        let parent_sig = self.ctor_sigs.get(&parent_key).cloned().unwrap();
        let this_id = self.w_this.ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "`this` is not available here".to_string(),
            span,
        })?;
        let this_val = self.val_of(this_id, span)?;
        let this_ptr = self.expect_heap(&this_val, span)?;
        if forward {
            // Forward our own parameters directly (they arrive as
            // the op's arguments): convert, consume, release after.
            let mut leaves: Vec<BasicMetadataValueEnum<'ctx>> = vec![this_ptr.into()];
            let mut releases: Vec<TVal<'ctx>> = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                let MirCallArg::Value(id) = arg else {
                    return unsupported(span, "spread arguments");
                };
                let v = self.val_of(*id, span)?;
                let pty = parent_sig
                    .param_tys
                    .get(i)
                    .cloned()
                    .unwrap_or_else(|| v.ty.clone());
                let v = self.convert(v, &pty, span)?;
                if v.temp.is_some() {
                    self.consume_temp(&v);
                    releases.push(v.clone());
                }
                leaves.extend(Self::flatten(&v.val).into_iter().map(
                    |v: BasicValueEnum<'ctx>| -> BasicMetadataValueEnum<'ctx> { v.into() },
                ));
            }
            be(self.builder.build_call(parent_init, &leaves, ""), span)?;
            self.release_call_args(&releases, span)?;
            return Ok(());
        }
        let call_args = self.gen_call_args(
            &parent_sig.param_tys,
            &parent_sig.param_defaults,
            parent_sig.rest,
            args,
            span,
        )?;
        let mut leaves: Vec<BasicMetadataValueEnum<'ctx>> = vec![this_ptr.into()];
        leaves.extend(call_args.leaves.iter().copied());
        be(self.builder.build_call(parent_init, &leaves, ""), span)?;
        self.release_call_args(&call_args.releases, span)?;
        Ok(())
    }

    /// A closure value (the old `gen_closure_value`).
    fn gen_make_closure(
        &mut self,
        body: BodyId,
        captures: &[LocalId],
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let decl_idx = self.mir.bodies[body].decl.ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "internal: closure body without a declaration".to_string(),
            span,
        })?;
        let decl = &self.mir.fn_decls[decl_idx];
        if !decl.type_params.is_empty() {
            return unsupported(span, "generic function values");
        }
        let is_async = decl.is_async;
        let subst = self.type_subst.clone();
        let (param_tys, ret) = match self.mir_fn_info(decl_idx, &subst, span) {
            Ok((_, tys, _, _, ret)) => {
                // The closure function is the create function for an
                // async closure: it returns the task's promise.
                let ret = if is_async {
                    Type::Named("Promise".to_string(), vec![ret])
                } else {
                    ret
                };
                (tys, ret)
            }
            Err(e) => {
                // A callback whose parameter types come from its
                // context: the destination local's type is the full
                // function type the checker recorded (already the
                // caller-visible return, a Promise for async).
                match dst_ty {
                    Type::Function(params, ret) => (params.clone(), (**ret).clone()),
                    _ => return Err(e),
                }
            }
        };
        let fn_ty = self.llvm_closure_type(&param_tys, &ret);
        self.fn_counter += 1;
        let llvm = self.module.add_function(
            &format!("eris_cl_{}", self.fn_counter),
            fn_ty,
            None,
        );
        // Capture names/types from the closure body's leading locals.
        let capture_meta: Vec<(String, Type)> = {
            let b = &self.mir.bodies[body];
            (0..b.capture_count)
                .map(|i| {
                    let local = &b.locals[i];
                    (
                        local.name.clone().unwrap_or_default(),
                        subst_type_map(&local.ty, &subst),
                    )
                })
                .collect()
        };
        self.closure_queue.push(ClosureJob {
            body,
            decl: decl_idx,
            llvm,
            param_tys: param_tys.clone(),
            ret: ret.clone(),
            captures: capture_meta.clone(),
            subst,
            class_ctx: self.current_class.clone(),
        });
        let key = self.closure_layout(captures.len(), span)?;
        let obj = self.struct_alloc(&key, span)?;
        self.store_ptr_at(
            obj,
            STRUCT_FIELDS_OFF,
            llvm.as_global_value().as_pointer_value(),
            span,
        )?;
        for (i, capture) in captures.iter().enumerate() {
            let var = self.local_var(*capture, span)?;
            let Some(cell) = var.cell else {
                let name = capture_meta
                    .get(i)
                    .map(|(n, _)| n.clone())
                    .unwrap_or_default();
                return err(
                    span,
                    format!("internal: captured variable `{name}` is not boxed"),
                );
            };
            self.call_retain(cell, span)?;
            self.store_ptr_at(obj, 64 + (i as u64) * 8, cell, span)?;
        }
        let value = TVal::plain(
            Type::Function(param_tys, Box::new(ret)),
            Val::Heap(obj),
        );
        Ok(self.reg_temp(value))
    }

    /// `new SomeClass(...)` (the old gen_new class arm; the MIR op
    /// carries the resolved type arguments).
    fn gen_new_class(
        &mut self,
        class: &str,
        type_args: &[Type],
        args: &[MirCallArg],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let result_ty = Type::Named(class.to_string(), type_args.to_vec());
        self.ensure_class_instance(class, type_args, span)?;
        let key = (class.to_string(), args_key(type_args));
        let new_fn = self.ctor_fns[&key];
        let sig = self.ctor_sigs.get(&key).cloned().unwrap();
        let call_args = self.gen_call_args(
            &sig.param_tys,
            &sig.param_defaults,
            sig.rest,
            args,
            span,
        )?;
        self.frame_push(&format!("new {class}"), span)?;
        let call = be(self.builder.build_call(new_fn, &call_args.leaves, "new"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        let obj = call
            .try_as_basic_value()
            .basic()
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: "internal: constructor returned no value".to_string(),
                span,
            })?
            .into_pointer_value();
        let value = TVal::plain(result_ty, Val::Heap(obj));
        Ok(self.reg_temp(value))
    }

    /// `new Error/Array/Map/Set` (the old gen_new builtin arms).
    fn gen_new_builtin(
        &mut self,
        kind: &str,
        type_args: &[Type],
        args: &[MirCallArg],
        dst_ty: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match kind {
            "Channel" => {
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let obj = self
                    .call_runtime("eris_channel_new", Some(pt), &[], &[], span)?
                    .unwrap()
                    .into_pointer_value();
                Ok(self.reg_temp(TVal::plain(dst_ty.clone(), Val::Heap(obj))))
            }
            "Error" => {
                let values = self.mir_args(args, span)?;
                let (ptr, len) = match values.into_iter().next() {
                    Some(msg) => self.str_bytes(&msg, span)?,
                    None => {
                        let empty = self.string_literal("");
                        self.str_bytes(&TVal::plain(Type::String, Val::Heap(empty)), span)?
                    }
                };
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let obj = self
                    .call_runtime("eris_error_new", Some(pt), &[pt, i64t], &[ptr.into(), len.into()], span)?
                    .unwrap()
                    .into_pointer_value();
                let v = TVal::plain(Type::Error, Val::Heap(obj));
                Ok(self.reg_temp(v))
            }
            "Array" => {
                let elem = match type_args.first() {
                    Some(elem) => elem.clone(),
                    None => match args.first() {
                        Some(MirCallArg::Value(id)) => match &self.local_ty(*id) {
                            Type::Array(elem) => (**elem).clone(),
                            _ => return err(span, "cannot infer the element type for `new Array`"),
                        },
                        _ => return err(span, "cannot infer the element type for `new Array`"),
                    },
                };
                let arr_ty = Type::Array(Box::new(elem.clone()));
                self.check_supported_type(&arr_ty, span)?;
                let (size, kind) = elem_layout(&elem).unwrap_or((8, 0));
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let i64ty = self.context.i64_type();
                let arr = self
                    .call_runtime(
                        "eris_array_new",
                        Some(pt),
                        &[i64t, i64t],
                        &[i64ty.const_int(size, false).into(), i64ty.const_int(kind, false).into()],
                        span,
                    )?
                    .unwrap()
                    .into_pointer_value();
                let v = self.reg_temp(TVal::plain(arr_ty, Val::Heap(arr)));
                // An iterable argument fills the array element by
                // element (checker: at most one, of Array<T> type).
                if let [MirCallArg::Value(src_id)] = args {
                    let src_val = self.val_of(*src_id, span)?;
                    if let Type::Array(src_elem) = src_val.ty.clone() {
                        if *src_elem != elem {
                            return err(
                                span,
                                format!(
                                    "internal: `new Array` source element type `{src_elem}` does not match `{elem}`"
                                ),
                            );
                        }
                        let src_arr = self.expect_heap(&src_val, span)?;
                        let n = self.load_u64_at(src_arr, ARR_LEN_OFF, span)?;
                        let buf = self.entry_alloca_bytes(size.max(1) as u32, "newarr.buf", span)?;
                        let i_slot = self.entry_alloca(i64ty.into(), "newarr.i", span)?;
                        be(self.builder.build_store(i_slot, i64ty.const_zero()), span)?;
                        let cond_bb = self.append_block("newarr.cond");
                        let body_bb = self.append_block("newarr.body");
                        let end_bb = self.append_block("newarr.end");
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(cond_bb);
                        let i = be(self.builder.build_load(i64ty, i_slot, "i"), span)?.into_int_value();
                        let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, n, "newarr.has"), span)?;
                        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                        self.builder.position_at_end(body_bb);
                        let sp = self.array_elem_ptr(src_arr, i, &elem, span)?;
                        let el = self.load_element(&elem, sp, true, span)?;
                        self.store_element(&elem, buf, &el, false, span)?;
                        self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
                        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                        be(self.builder.build_store(i_slot, next), span)?;
                        be(self.builder.build_unconditional_branch(cond_bb), span)?;
                        self.builder.position_at_end(end_bb);
                    } else {
                        return err(span, "`new Array` expects an array argument".to_string());
                    }
                }
                Ok(v)
            }
            "Map" | "Set" => {
                let result_ty = dst_ty.clone();
                match &result_ty {
                    Type::Map(key_ty, val_ty) => {
                        let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                        let (key_size, key_kind) = elem_layout(&key_ty).unwrap_or((8, EK_HEAP));
                        let (val_size, val_kind) = elem_layout(&val_ty).unwrap_or((8, EK_HEAP));
                        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                        let i64ty = self.context.i64_type();
                        let map = self
                            .call_runtime(
                                "eris_map_new",
                                Some(pt),
                                &[i64t, i64t, i64t, i64t],
                                &[
                                    i64ty.const_int(key_kind, false).into(),
                                    i64ty.const_int(key_size, false).into(),
                                    i64ty.const_int(val_kind, false).into(),
                                    i64ty.const_int(val_size, false).into(),
                                ],
                                span,
                            )?
                            .unwrap()
                            .into_pointer_value();
                        let value = self.reg_temp(TVal::plain(result_ty.clone(), Val::Heap(map)));
                        // Optional iterable of [K, V] tuples. The
                        // element type must be exactly the entry
                        // tuple (the checker enforces this; the
                        // guard stays so a checker hole can never
                        // become memory corruption).
                        if let [MirCallArg::Value(source_id)] = args {
                            let source = self.val_of(*source_id, span)?;
                            let Type::Array(source_elem) = source.ty.clone() else {
                                return err(span, "`new Map` expects an array of entries".to_string());
                            };
                            let entry_ty = Type::Tuple(vec![key_ty.clone(), val_ty.clone()]);
                            if *source_elem != entry_ty {
                                return err(
                                    span,
                                    format!(
                                        "internal: `new Map` entries element type `{source_elem}` does not match `{entry_ty}`"
                                    ),
                                );
                            }
                            let src_arr = self.expect_heap(&source, span)?;
                            let n = self.load_u64_at(src_arr, ARR_LEN_OFF, span)?;
                            let idx_slot = self.entry_alloca(i64ty.into(), "newmap.i", span)?;
                            be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                            let cond_bb = self.append_block("newmap.cond");
                            let body_bb = self.append_block("newmap.body");
                            let end_bb = self.append_block("newmap.end");
                            be(self.builder.build_unconditional_branch(cond_bb), span)?;
                            self.builder.position_at_end(cond_bb);
                            let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                            let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, n, "newmap.has"), span)?;
                            be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                            self.builder.position_at_end(body_bb);
                            let elem_ty = entry_ty;
                            let ep = self.array_elem_ptr(src_arr, i, &elem_ty, span)?;
                            let entry = self.load_element(&elem_ty, ep, true, span)?;
                            let key = self.load_named_field(&entry, "0", span)?;
                            let val = self.load_named_field(&entry, "1", span)?;
                            let key_buf = self.map_key_buf(&key_ty, key.clone(), span)?;
                            let val_buf = self.entry_alloca_bytes(val_size.max(1) as u32, "newmap.val", span)?;
                            let val = self.convert(val, &val_ty, span)?;
                            self.store_element(&val_ty, val_buf, &val, false, span)?;
                            self.consume_temp(&val);
                            self.call_runtime("eris_map_set", None, &[pt, pt, pt], &[map.into(), key_buf.into(), val_buf.into()], span)?;
                            // The map retained its own references to
                            // the key and value; the loads' references
                            // (and the entry tuple's) end here, inside
                            // the loop — frame-end cleanup would only
                            // run once for all iterations.
                            self.release_val(&val, span)?;
                            self.consume_temp(&key);
                            self.release_val(&key, span)?;
                            self.release_val(&entry, span)?;
                            let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                            be(self.builder.build_store(idx_slot, next), span)?;
                            be(self.builder.build_unconditional_branch(cond_bb), span)?;
                            self.builder.position_at_end(end_bb);
                        }
                        Ok(value)
                    }
                    Type::Set(elem_ty) => {
                        let elem_ty = (**elem_ty).clone();
                        let (elem_size, elem_kind) = elem_layout(&elem_ty).unwrap_or((8, EK_HEAP));
                        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                        let i64ty = self.context.i64_type();
                        let set = self
                            .call_runtime(
                                "eris_set_new",
                                Some(pt),
                                &[i64t, i64t],
                                &[
                                    i64ty.const_int(elem_kind, false).into(),
                                    i64ty.const_int(elem_size, false).into(),
                                ],
                                span,
                            )?
                            .unwrap()
                            .into_pointer_value();
                        let value = self.reg_temp(TVal::plain(result_ty.clone(), Val::Heap(set)));
                        // Optional iterable of values. A set is a
                        // map object, NOT an array: fill it element
                        // by element through `eris_set_add`.
                        if let [MirCallArg::Value(source_id)] = args {
                            let source = self.val_of(*source_id, span)?;
                            let Type::Array(source_elem) = source.ty.clone() else {
                                return err(span, "`new Set` expects an array of values".to_string());
                            };
                            if *source_elem != elem_ty {
                                return err(
                                    span,
                                    format!(
                                        "internal: `new Set` source element type `{source_elem}` does not match `{elem_ty}`"
                                    ),
                                );
                            }
                            let src_arr = self.expect_heap(&source, span)?;
                            let n = self.load_u64_at(src_arr, ARR_LEN_OFF, span)?;
                            let idx_slot = self.entry_alloca(i64ty.into(), "newset.i", span)?;
                            be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
                            let cond_bb = self.append_block("newset.cond");
                            let body_bb = self.append_block("newset.body");
                            let end_bb = self.append_block("newset.end");
                            be(self.builder.build_unconditional_branch(cond_bb), span)?;
                            self.builder.position_at_end(cond_bb);
                            let i = be(self.builder.build_load(i64ty, idx_slot, "i"), span)?.into_int_value();
                            let has = be(self.builder.build_int_compare(IntPredicate::SLT, i, n, "newset.has"), span)?;
                            be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
                            self.builder.position_at_end(body_bb);
                            let ep = self.array_elem_ptr(src_arr, i, &elem_ty, span)?;
                            let el = self.load_element(&elem_ty, ep, true, span)?;
                            let key_buf = self.map_key_buf(&elem_ty, el.clone(), span)?;
                            self.call_runtime(
                                "eris_set_add",
                                Some(self.context.i8_type().into()),
                                &[pt, pt],
                                &[set.into(), key_buf.into()],
                                span,
                            )?;
                            // `eris_set_add` retains its own
                            // reference to heap elements; the load's
                            // reference ends here, inside the loop.
                            self.release_val(&el, span)?;
                            let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                            be(self.builder.build_store(idx_slot, next), span)?;
                            be(self.builder.build_unconditional_branch(cond_bb), span)?;
                            self.builder.position_at_end(end_bb);
                        }
                        Ok(value)
                    }
                    _ => err(span, format!("cannot infer the type arguments for `new {kind}`")),
                }
            }
            _ => unsupported(span, &format!("`new {kind}`")),
        }
    }

    /// `instanceof` against a class or interface name (the old
    /// gen_instanceof over a materialised value).
    fn gen_instanceof_val(
        &mut self,
        value: &TVal<'ctx>,
        target: &str,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let mut ids: Vec<u64> = Vec::new();
        if self.class_decls.contains_key(target) {
            if let Some(set) = self.class_id_sets.get(target) {
                ids.extend(set.iter().copied());
            }
        } else if self.interface_decls.contains_key(target) {
            let mut set = std::collections::HashSet::new();
            let names: Vec<String> = self.class_decls.keys().cloned().collect();
            for name in names {
                if self.class_implements(&name, target) {
                    if let Some(class_ids) = self.class_id_sets.get(&name) {
                        set.extend(class_ids.iter().copied());
                    }
                }
            }
            ids.extend(set.into_iter());
        } else {
            return err(span, format!("`{target}` is not a class or interface"));
        }
        let bool_ty = self.context.bool_type();
        let id = match &value.val {
            Val::Heap(ptr) => {
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                Some(
                    self.call_runtime(
                        "eris_struct_class_id",
                        Some(i64t),
                        &[pt],
                        &[(*ptr).into()],
                        span,
                    )?
                    .unwrap()
                    .into_int_value(),
                )
            }
            _ => None,
        };
        let result = match id {
            None => bool_ty.const_zero(),
            Some(id) => {
                let i64ty = self.context.i64_type();
                let mut acc: Option<IntValue<'ctx>> = None;
                for wanted in &ids {
                    let eq = be(
                        self.builder.build_int_compare(
                            IntPredicate::EQ,
                            id,
                            i64ty.const_int(*wanted, false),
                            "instanceof",
                        ),
                        span,
                    )?;
                    acc = Some(match acc {
                        None => eq,
                        Some(prev) => be(self.builder.build_or(prev, eq, "instanceof"), span)?,
                    });
                }
                acc.unwrap_or_else(|| bool_ty.const_zero())
            }
        };
        Ok(TVal::plain(Type::Bool, Val::Scalar(result.into())))
    }

    /// One iteration step of a `for-of` over a Map/Set (the old
    /// gen_for_each_map's per-index entry load): returns the entry
    /// (a `[key, value]` tuple, or the key alone).
    fn gen_for_each_map_next(
        &mut self,
        map: PointerValue<'ctx>,
        idx: IntValue<'ctx>,
        key_ty: &Type,
        val_ty: Option<&Type>,
        keys_only: bool,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let (key_size, _) = elem_layout(key_ty).unwrap_or((8, EK_HEAP));
        let key_buf = self.entry_alloca_bytes(key_size.max(1) as u32, "foreach.key", span)?;
        let val_buf = match val_ty {
            Some(v) if !keys_only => {
                let (val_size, _) = elem_layout(v).unwrap_or((8, EK_HEAP));
                Some(self.entry_alloca_bytes(val_size.max(1) as u32, "foreach.val", span)?)
            }
            _ => None,
        };
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let val_arg: BasicMetadataValueEnum<'ctx> = match val_buf {
            Some(buf) => buf.into(),
            None => self.ptr_type().const_null().into(),
        };
        self.call_runtime(
            "eris_map_entry_at",
            Some(self.context.i8_type().into()),
            &[pt, i64t, pt, pt],
            &[map.into(), idx.into(), key_buf.into(), val_arg],
            span,
        )?;
        // `eris_map_entry_at` retains the key (and value); the loads
        // below take over those references.
        let key_value = self.load_element(key_ty, key_buf, false, span)?;
        let item = match (val_ty, keys_only) {
            (Some(val_ty), false) => {
                let val_buf = val_buf.unwrap();
                let val_value = self.load_element(val_ty, val_buf, false, span)?;
                let tuple_ty = Type::Tuple(vec![key_ty.clone(), val_ty.clone()]);
                let key = self.layout_key_for(&tuple_ty, span)?;
                let layout = self.layouts.get(&key).cloned().unwrap();
                let tuple = self.struct_alloc(&key, span)?;
                for (field, piece) in
                    layout.fields.iter().zip([key_value, val_value].into_iter())
                {
                    self.store_field(tuple, field, piece, span)?;
                }
                TVal::plain(tuple_ty, Val::Heap(tuple))
            }
            _ => key_value,
        };
        Ok(item)
    }

    /// The object-rest piece of destructuring (the old
    /// bind_pattern_value arm): a fresh shape with the fields of
    /// `target` copied from the source object.
    fn gen_object_rest(
        &mut self,
        src: &TVal<'ctx>,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let Type::Object(_) = &src.ty else {
            return unsupported(span, "object rest patterns on class/interface values");
        };
        let source_obj = self.expect_heap(src, span)?;
        let source_key = self.layout_key_for(&src.ty, span)?;
        let source_layout = self.layouts.get(&source_key).cloned().unwrap();
        let rest_key = self.layout_key_for(target, span)?;
        let rest_layout = self.layouts.get(&rest_key).cloned().unwrap();
        let rest_obj = self.struct_alloc(&rest_key, span)?;
        for field in &rest_layout.fields {
            let source_field = source_layout
                .fields
                .iter()
                .find(|f| f.name == field.name)
                .unwrap();
            let piece = self.load_field(source_obj, source_field, span)?;
            self.store_field(rest_obj, field, piece, span)?;
        }
        let rest = TVal::plain(target.clone(), Val::Heap(rest_obj));
        Ok(self.reg_temp(rest))
    }

    /// The tuple-rest piece of destructuring.
    fn gen_tuple_rest(
        &mut self,
        src: &TVal<'ctx>,
        from: usize,
        target: &Type,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let obj = self.expect_heap(src, span)?;
        let key = self.layout_key_for(&src.ty, span)?;
        let layout = self.layouts.get(&key).cloned().unwrap();
        let rest_key = self.layout_key_for(target, span)?;
        let rest_layout = self.layouts.get(&rest_key).cloned().unwrap();
        let rest_obj = self.struct_alloc(&rest_key, span)?;
        for (j, field) in rest_layout.fields.iter().enumerate() {
            let source_field = &layout.fields[from + j];
            let piece = self.load_field(obj, source_field, span)?;
            self.store_field(rest_obj, field, piece, span)?;
        }
        let rest = TVal::plain(target.clone(), Val::Heap(rest_obj));
        Ok(self.reg_temp(rest))
    }

    /// Generate a function declaration's body at its declaration
    /// point (the old gen_function_body trigger). Under an active
    /// generic substitution the declaration is re-declared with the
    /// substituted signature, as the old block-entry declaration did.
    fn gen_fn_body_op(&mut self, decl: usize, span: Span) -> GResult<()> {
        let Some(body) = self.mir.fn_decls[decl].body else {
            return Ok(());
        };
        if !self.type_subst.is_empty() {
            let subst = self.type_subst.clone();
            let (param_names, param_tys, param_defaults, rest, mut ret) =
                self.mir_fn_info(decl, &subst, span)?;
            if self.mir.fn_decls[decl].is_async {
                ret = Type::Named("Promise".to_string(), vec![ret]);
            }
            self.fn_counter += 1;
            let fname = self.mir.fn_decls[decl].name.clone().unwrap_or_default();
            let llvm = self.module.add_function(
                &format!("eris_fn_{fname}_{}", self.fn_counter),
                self.llvm_fn_type(&param_tys, &ret),
                None,
            );
            let info = FnInfo { llvm, name: fname, param_names, param_tys, param_defaults, ret, rest };
            self.w_fn_infos.insert(decl, info.clone());
            let class_ctx = self.current_class.clone();
            if self.mir.bodies[body].is_async {
                return self.gen_async_body(body, &info, subst, class_ctx);
            }
            return self.gen_mir_body(body, &info, subst, class_ctx);
        }
        let info = self.fn_infos.get(&decl).cloned().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "internal: function not declared".to_string(),
            span,
        })?;
        let class_ctx = self.current_class.clone();
        if self.mir.bodies[body].is_async {
            return self.gen_async_body(body, &info, HashMap::new(), class_ctx);
        }
        self.gen_mir_body(body, &info, HashMap::new(), class_ctx)
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str, tag: &str) -> Result<std::path::PathBuf, Vec<CodegenError>> {
        let program = eris_parser::parse(source).expect("parse");
        let output = eris_checker::check_with_output(&program);
        assert!(output.errors.is_empty(), "check errors: {:?}", output.errors);
        let mir = eris_mir::lower_program(&program, &output)
            .map_err(|errors| {
                errors
                    .into_iter()
                    .map(|e| CodegenError {
                        message: e.message,
                        span: e.span,
                        code: e.code,
                        args: e.args,
                        help: e.help,
                        note: e.note,
                    })
                    .collect::<Vec<_>>()
            })?;
        let out = std::env::temp_dir()
            .join(format!("eris_codegen_test_{}_{}.o", std::process::id(), tag));
        compile_to_object(&mir, "test", &out)?;
        Ok(out)
    }

    #[test]
    fn fizzbuzz_compiles_to_object() {
        let source = r#"
for (let i = 1; i <= 100; i++) {
  if (i % 15 === 0) {
    console.log("FizzBuzz");
  } else if (i % 3 === 0) {
    console.log("Fizz");
  } else if (i % 5 === 0) {
    console.log("Buzz");
  } else {
    console.log(i);
  }
}
"#;
        let out = compile(source, "fizzbuzz").expect("codegen");
        assert!(out.exists());
        std::fs::remove_file(out).ok();
    }

    #[test]
    fn functions_strings_and_templates_compile() {
        let source = r#"
function greet(name: string): string {
  return `Hello, ${name}!`;
}
const msg = greet("world");
console.log(msg, msg.length, 1 + 2 * 3, 7 / 2, 7 % 3, 2 ** 10);
"#;
        let out = compile(source, "functions").expect("codegen");
        assert!(out.exists());
        std::fs::remove_file(out).ok();
    }

    #[test]
    fn arrays_strings_and_exceptions_compile() {
        let source = r#"
function firstOrThrow(xs: int[]): int {
  const v = xs.at(0);
  if (v === null) {
    throw new Error("empty");
  }
  return v;
}
let total = 0;
try {
  const xs: int[] = [1, 2, 3];
  xs.push(4);
  for (const x of xs) {
    total += x;
  }
  console.log(xs.join(","), total, firstOrThrow(xs));
} catch (e) {
  console.log("caught", e.message);
} finally {
  console.log("done");
}
"#;
        let out = compile(source, "phase5").expect("codegen");
        assert!(out.exists());
        std::fs::remove_file(out).ok();
    }

    #[test]
    fn unsupported_construct_is_a_clean_error() {
        // The `void` operator remains unsupported: the failure must
        // surface as a clean diagnostic from one of the front-end
        // stages, not a panic.
        let program = eris_parser::parse("const x = void 0;").expect("parse");
        let output = eris_checker::check_with_output(&program);
        if output.errors.is_empty() {
            let errors = eris_mir::lower_program(&program, &output)
                .expect_err("`void` must be rejected");
            assert!(errors[0].message.contains("not supported"), "{}", errors[0].message);
        }
    }

    #[test]
    fn async_functions_compile() {
        // Phase 8: async functions, top-level await, Promise.all and
        // channels all lower through the MIR transform to an object.
        let source = r#"
async function work(n: int): int {
  return n * 2;
}
const ch = new Channel<int>();
ch.send(21);
const fromChannel = await ch.receive();
const results = await Promise.all([work(1), work(2)]);
console.log(fromChannel, results[0] + results[1]);
"#;
        let out = compile(source, "phase8").expect("codegen");
        assert!(out.exists());
        std::fs::remove_file(out).ok();
    }
}
