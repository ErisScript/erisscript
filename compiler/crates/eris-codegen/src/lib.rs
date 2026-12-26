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
//! - diagnostics (SPEC §7.5): calls to user functions are wrapped
//!   in `eris_frame_push`/`eris_frame_pop` so runtime exceptions
//!   carry a stack trace; panics and runtime throws pass the source
//!   location to the runtime (`*_at` entry points).
//!   an exception unwinds past without landing are not released).
//!
//! (The Phase 6 additions above supersede this list's original
//! deferrals: objects, tuples, Map/Set, classes, closures and
//! spread are all implemented now.)
//!
//! Note on `Array.slice`: SPEC §3.3 describes a view, but the checker
//! types the result as a plain `Array<T>` (there is no array-view type),
//! so codegen materialises an independent array with retained elements.

use eris_checker::{CheckOutput, Type};
use eris_lexer::Span;
use eris_parser::{
    ArrowBody, ArrayElement, AssignmentOperator, BinaryOperator, CallArgument, CatchClause,
    ClassDecl,
    ClassMember, Expr, ExprKind, ForEachHead, ForEachKind, ForInit, Function, Ident,
    InterfaceDecl, Literal, LogicalOperator, MemberProperty, ObjectKey, ObjectProperty, Pattern,
    PatternElem, PatternProp, Program, Stmt, StmtKind, TypeAlias, TypeExpr, TypeExprKind,
    UnaryOperator, UpdateOperator, VariableDeclaration,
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
    BasicMetadataValueEnum, BasicValueEnum, FloatValue, FunctionValue, IntValue, PointerValue,
};
use inkwell::{AddressSpace, FloatPredicate, IntPredicate, OptimizationLevel};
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

// Heap object field offsets (must match the runtime crate).
const STR_LEN_OFF: u64 = 48;
const STR_BYTES_OFF: u64 = 56;
const ARR_LEN_OFF: u64 = 48;
const ARR_ESIZE_OFF: u64 = 64;
const ARR_EKIND_OFF: u64 = 72;
const ARR_DATA_OFF: u64 = 80;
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

// Element kinds (must match the runtime crate).
const EK_I8: u64 = 1;
const EK_I16: u64 = 2;
const EK_I32: u64 = 3;
const EK_I64: u64 = 4;
const EK_I128: u64 = 5;
const EK_U8: u64 = 6;
const EK_U16: u64 = 7;
const EK_U32: u64 = 8;
const EK_U64: u64 = 9;
const EK_U128: u64 = 10;
const EK_F32: u64 = 11;
const EK_F64: u64 = 12;
const EK_BOOL: u64 = 13;
const EK_CHAR: u64 = 14;
const EK_STRING: u64 = 15;
const EK_ARRAY: u64 = 16;
const EK_ERROR: u64 = 17;
const EK_STRVIEW: u64 = 18;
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
        ("fs", "appendFileSync") => "eris_std_fs_append",
        ("fs", "existsSync") => "eris_std_fs_exists",
        ("fs", "mkdirSync") => "eris_std_fs_mkdir",
        ("fs", "readdirSync") => "eris_std_fs_readdir",
        ("fs", "_statRaw") => "eris_std_fs_stat",
        ("fs", "removeSync") => "eris_std_fs_remove",
        ("fs", "removeDirSync") => "eris_std_fs_rmdir",
        ("fs", "copyFileSync") => "eris_std_fs_copy",
        ("fs", "renameSync") => "eris_std_fs_rename",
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
        // std:time
        ("time", "now") => "eris_std_time_now",
        ("time", "sleep") => "eris_std_time_sleep",
        ("time", "_partsRaw") => "eris_std_time_parts",
        // std:json
        ("json", "_isValid") => "eris_json_is_valid",
        // std:regex
        ("regex", "_test") => "eris_std_regex_test",
        ("regex", "_match") => "eris_std_regex_match",
        ("regex", "_captures") => "eris_std_regex_captures",
        ("regex", "_replace") => "eris_std_regex_replace",
        ("regex", "_split") => "eris_std_regex_split",
        _ => return None,
    };
    Some((symbol, fname.to_string()))
}

/// Compile a checked program to a native object file.
pub fn compile_to_object(
    program: &Program,
    check: &CheckOutput,
    module_name: &str,
    out: &Path,
) -> Result<(), Vec<CodegenError>> {
    let context = Context::create();
    let module = context.create_module(module_name);
    let builder = context.create_builder();
    let mut gen = Gen {
        context: &context,
        module: &module,
        builder: &builder,
        expr_types: &check.expr_types,
        var_scopes: Vec::new(),
        fn_scopes: Vec::new(),
        globals: HashMap::new(),
        loop_stack: Vec::new(),
        try_stack: Vec::new(),
        temps: Vec::new(),
        temp_marks: Vec::new(),
        current_fn: None,
        current_fn_name: "main".to_string(),
        source_name: module_name.to_string(),
        ret_ty: Type::Void,
        ret_out: None,
        str_counter: 0,
        fn_counter: 0,
        runtime_fns: HashMap::new(),
        checked: true,
        generic_calls: &check.generic_calls,
        functions_by_span: HashMap::new(),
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
        boxed_vars: std::collections::HashSet::new(),
        closure_queue: Vec::new(),
        iface_layouts: HashMap::new(),
        class_methods: HashMap::new(),
        ctor_inits: HashMap::new(),
        ctor_sigs: HashMap::new(),
        bodies_done: std::collections::HashSet::new(),
        declaring_phase: false,
    };
    gen.generate(program).map_err(|e| vec![e])?;

    if let Err(message) = module.verify() {
        return Err(vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("LLVM module verification failed: {}", message.to_string()),
            span: program.span,
        }]);
    }

    Target::initialize_native(&InitializationConfig::default()).map_err(|e| {
        vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("LLVM target init failed: {e}"), span: program.span }]
    })?;
    let triple = TargetMachine::get_default_triple();
    let target = Target::from_triple(&triple).map_err(|e| {
        vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("LLVM target lookup failed: {e}"), span: program.span }]
    })?;
    let machine = target
        .create_target_machine(
            &triple,
            "generic",
            "",
            OptimizationLevel::Default,
            RelocMode::PIC,
            CodeModel::Default,
        )
        .ok_or_else(|| {
            vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: "LLVM target machine creation failed".into(), span: program.span }]
        })?;
    machine.write_to_file(&module, FileType::Object, out).map_err(|e| {
        vec![CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: format!("writing object file failed: {e}"), span: program.span }]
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
fn elem_layout(ty: &Type) -> Option<(u64, u64)> {
    Some(match ty {
        Type::Bool => (1, EK_BOOL),
        Type::Int8 => (1, EK_I8),
        Type::Int16 => (2, EK_I16),
        Type::Int32 => (4, EK_I32),
        Type::Int64 => (8, EK_I64),
        Type::Int128 => (16, EK_I128),
        Type::UInt8 => (1, EK_U8),
        Type::UInt16 => (2, EK_U16),
        Type::UInt32 => (4, EK_U32),
        Type::UInt64 | Type::Usize => (8, EK_U64),
        Type::UInt128 => (16, EK_U128),
        Type::Float32 => (4, EK_F32),
        Type::Float64 => (8, EK_F64),
        Type::Char32 => (4, EK_CHAR),
        Type::String => (8, EK_STRING),
        Type::Array(_) => (8, EK_ARRAY),
        Type::Error => (8, EK_ERROR),
        Type::StringView => (16, EK_STRVIEW),
        // Phase 6 heap values are all single pointers in slots.
        Type::StrLit(_) => (8, EK_STRING),
        Type::BoolLit(_) => (1, EK_BOOL),
        Type::Object(_)
        | Type::Tuple(_)
        | Type::Map(..)
        | Type::Set(_)
        | Type::Named(..)
        | Type::Function(..)
        | Type::Union(_) => (8, EK_HEAP),
        Type::Nullable(inner) => {
            let (size, kind) = elem_layout(inner)?;
            (8 + size, kind + EK_NULLABLE)
        }
        _ => return None,
    })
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
struct FnInfo<'ctx, 'ast> {
    llvm: FunctionValue<'ctx>,
    /// Source-level name, used in stack traces (SPEC §7.5).
    name: String,
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<&'ast Expr>>,
    ret: Type,
    /// Index of the rest parameter, if any (its type is `Array<T>` and
    /// call sites collect the trailing arguments into a fresh array).
    rest: Option<usize>,
}

struct LoopCtx<'ctx> {
    break_bb: BasicBlock<'ctx>,
    continue_bb: BasicBlock<'ctx>,
    /// var_scopes length when the loop was entered; `break`/`continue`
    /// release the scopes opened inside the loop (deeper than this).
    var_depth: usize,
    /// Temporary-table length when the loop was entered.
    temp_mark: usize,
    /// Switch statements push a context so `break` finds them;
    /// `continue` skips over them to the enclosing loop.
    is_switch: bool,
}

struct TryCtx<'ast> {
    finally: Option<&'ast [Stmt]>,
    loop_depth: usize,
    var_depth: usize,
    temp_mark: usize,
    /// True once the runtime handler for this try is known to be popped
    /// on the path currently being generated (the landing path).
    handler_gone: bool,
    /// True while this try's finally body is being generated (its exits
    /// must not re-run it).
    in_finally: bool,
    /// True while this try's catch body is being generated (a throw
    /// there propagates *past* this try, unlike a throw in the body,
    /// which lands in this try's own handler).
    in_catch: bool,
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
    expr_types: &'ast HashMap<usize, Type>,
    var_scopes: Vec<Scope<'ctx>>,
    fn_scopes: Vec<HashMap<String, FnInfo<'ctx, 'ast>>>,
    globals: HashMap<String, VarInfo<'ctx>>,
    loop_stack: Vec<LoopCtx<'ctx>>,
    try_stack: Vec<TryCtx<'ast>>,
    temps: Vec<TempEntry<'ctx>>,
    temp_marks: Vec<usize>,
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
    // ---- Phase 6 state ----
    /// Generic call instantiations recorded by the checker, keyed by
    /// call-expression span start.
    generic_calls: &'ast HashMap<usize, (usize, Vec<Type>)>,
    /// Every function declaration in the program by span start (for
    /// generic monomorphisation).
    functions_by_span: HashMap<usize, &'ast Function>,
    class_decls: HashMap<String, &'ast ClassDecl>,
    interface_decls: HashMap<String, &'ast InterfaceDecl>,
    aliases: HashMap<String, &'ast TypeAlias>,
    /// Class name -> class id (1-based; 0 means "not a class").
    class_ids: HashMap<String, u64>,
    /// Class name -> ids of itself and all transitive subclasses.
    class_id_sets: HashMap<String, Vec<u64>>,
    /// Struct layouts by key (object shapes, tuples, classes,
    /// interfaces' data shapes, closures).
    layouts: HashMap<LayoutKey, StructLayout<'ctx, 'ast>>,
    desc_globals: HashMap<LayoutKey, PointerValue<'ctx>>,
    /// Compiled instance methods: (class, type-args key, method name).
    method_fns: HashMap<(String, String, String), MethodInfo<'ctx, 'ast>>,
    /// Compiled constructors (`new` functions): (class, type-args key).
    ctor_fns: HashMap<(String, String), FunctionValue<'ctx>>,
    /// Static method functions: (class, type-args key, method name).
    static_fns: HashMap<(String, String, String), FnInfo<'ctx, 'ast>>,
    /// Static field globals: (class, field name) -> the global's slots.
    static_fields: HashMap<(String, String), VarInfo<'ctx>>,
    /// Generic function instantiations: (definition span, type-args key).
    generic_fns: HashMap<(usize, String), FnInfo<'ctx, 'ast>>,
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
    /// Variable names boxed into cells in the function body currently
    /// being generated (captured by a nested closure).
    boxed_vars: std::collections::HashSet<String>,
    /// Closure bodies waiting to be generated: (function, signature,
    /// captures, llvm function). Generated after the enclosing body so
    /// their generation cannot disturb it.
    closure_queue: Vec<ClosureJob<'ctx, 'ast>>,
    iface_layouts: HashMap<(String, String), IfaceLayout>,
    /// Per class instantiation: method name -> dispatch entry.
    class_methods: HashMap<(String, String), HashMap<String, MethodEntry<'ast>>>,
    ctor_inits: HashMap<(String, String), FunctionValue<'ctx>>,
    ctor_sigs: HashMap<(String, String), CtorSig<'ast>>,
    /// Method/constructor bodies already generated.
    bodies_done: std::collections::HashSet<(String, String, String)>,
    /// True during generate()'s up-front declaration phase: method
    /// bodies are only declared then, never generated.
    declaring_phase: bool,
}

/// The effective constructor signature of a class instantiation (its
/// own constructor, or the inherited one when it declares none).
#[derive(Clone)]
struct CtorSig<'ast> {
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<&'ast Expr>>,
    rest: Option<usize>,
    /// The class's own constructor function, if it declares one.
    function: Option<&'ast Function>,
}

/// Dispatch information for one method of a class instantiation.
#[derive(Clone)]
struct MethodEntry<'ast> {
    /// Slot in the class's method table.
    slot: usize,
    /// The class that declares the implementation.
    declaring: String,
    /// The declaring class's type arguments (in terms of the receiver
    /// instantiation, fully substituted).
    declaring_args: Vec<Type>,
    function: &'ast Function,
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<&'ast Expr>>,
    rest: Option<usize>,
    ret: Type,
}

/// A struct layout: field offsets in the runtime's slot layout.
/// Fields start at STRUCT_FIELDS_OFF for plain structs and at
/// CLASS_FIELDS_OFF for class instances (offset 56 then holds the
/// method-table pointer).
#[derive(Debug, Clone)]
struct StructLayout<'ctx, 'ast> {
    fields: Vec<LayoutField>,
    /// Byte offsets of fields holding a heap pointer (descriptor
    /// children), in field order.
    children: Vec<u64>,
    total_size: u64,
    class_id: u64,
    is_class: bool,
    /// For classes: (declaring class, function) per method slot.
    method_slots: Vec<(String, &'ast Function)>,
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
struct MethodInfo<'ctx, 'ast> {
    info: FnInfo<'ctx, 'ast>,
    /// The class that declares this implementation (for `super`).
    declaring: String,
    /// The declaring class's type arguments in terms of the receiver
    /// class's arguments.
    declaring_args: Vec<Type>,
}

struct ClosureJob<'ctx, 'ast> {
    function: &'ast Function,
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
    fn expr_ty(&self, expr: &Expr) -> Type {
        let raw = self.expr_types.get(&expr.span.start).cloned().unwrap_or(Type::Never);
        self.subst_type(&raw)
    }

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
        resolved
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

    /// Push a call-frame entry (callee name + this call site) onto the
    /// runtime frame stack; pair with `frame_pop` after the call.
    fn frame_push(&mut self, callee: &str, span: Span) -> GResult<()> {
        let name = if callee.is_empty() { "<function>" } else { callee };
        let (nptr, nlen) = self.string_literal_bytes(name);
        let (fptr, flen) = self.string_literal_bytes(&self.source_name.clone());
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let line = self.context.i32_type().const_int(span.line as u64, false);
        let f = self.runtime_fn("eris_frame_push", None, &[pt, i64t, pt, i64t, i32t]);
        be(
            self.builder.build_call(
                f,
                &[nptr.into(), nlen.into(), fptr.into(), flen.into(), line.into()],
                "",
            ),
            span,
        )?;
        Ok(())
    }

    fn frame_pop(&mut self, span: Span) -> GResult<()> {
        let f = self.runtime_fn("eris_frame_pop", None, &[]);
        be(self.builder.build_call(f, &[], ""), span)?;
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
        bytes.extend_from_slice(&(s.len() as u64).to_le_bytes());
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

    fn begin_temp_frame(&mut self) {
        self.temp_marks.push(self.temps.len());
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

    fn end_temp_frame(&mut self, span: Span) -> GResult<()> {
        let mark = self.temp_marks.pop().unwrap_or(0);
        self.release_temps_from(mark, span)
    }

    fn close_temp_frame_noemit(&mut self) {
        let mark = self.temp_marks.pop().unwrap_or(0);
        let mark = mark.min(self.temps.len());
        self.temps.truncate(mark);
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
            _ => return err(span, "internal: unsupported alloca type"),
        };
        Ok(slot)
    }

    fn entry_alloca_bytes(&self, count: u32, name: &str, span: Span) -> GResult<PointerValue<'ctx>> {
        let ty = self.context.i8_type().array_type(count);
        self.entry_alloca(ty.into(), name, span)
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

    fn lookup_var(&self, name: &str) -> Option<VarInfo<'ctx>> {
        for scope in self.var_scopes.iter().rev() {
            if let Some(v) = scope.vars.get(name) {
                return Some(v.clone());
            }
        }
        self.globals.get(name).cloned()
    }

    fn lookup_fn(&self, name: &str) -> Option<FnInfo<'ctx, 'ast>> {
        for scope in self.fn_scopes.iter().rev() {
            if let Some(f) = scope.get(name) {
                return Some(f.clone());
            }
        }
        None
    }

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
                return self.call_release(old_ptr, span);
            }
            let slot = self.cell_slot(cell, &var.ty, span)?;
            self.store_element(&var.ty, slot, &value, true, span)?;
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

    /// Release every variable in scopes at index >= `depth`, innermost
    /// scope first, reverse declaration order within a scope.
    fn release_scopes_from(&mut self, depth: usize, span: Span) -> GResult<()> {
        for i in (depth..self.var_scopes.len()).rev() {
            let order = self.var_scopes[i].order.clone();
            for name in order.iter().rev() {
                let var = self.var_scopes[i].vars[name].clone();
                self.release_var(&var, span)?;
            }
        }
        Ok(())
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
    fn generate(&mut self, program: &'ast Program) -> GResult<()> {
        self.scan_program(program);
        self.fn_scopes.push(HashMap::new());
        self.var_scopes.push(Scope::default());

        // Declare every top-level function up front (the checker allows
        // calls regardless of declaration order). Generic functions are
        // monomorphised on demand at their call sites.
        let mut top_fns: HashMap<String, &'ast Function> = HashMap::new();
        for stmt in &program.body {
            if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                if f.type_params.is_empty() {
                    self.declare_function(f)?;
                }
                if let Some(name) = &f.name {
                    top_fns.insert(name.name.clone(), f);
                }
            }
        }
        // Declare non-generic classes up front (layouts, method and
        // constructor declarations, static fields) so code anywhere in
        // the program can use them; bodies follow at the declaration
        // statements below.
        self.declaring_phase = true;
        let class_names: Vec<String> = self.class_decls.keys().cloned().collect();
        for name in &class_names {
            let decl = self.class_decls[name];
            if decl.type_params.is_empty() {
                self.ensure_class_instance(name, &[], program.span)?;
            }
        }
        self.declaring_phase = false;
        // Pre-create top-level variables as globals so function bodies
        // generated below can reference them; `main` fills in the
        // initializers in statement order. (Destructuring declarations
        // at top level bind main-local variables instead.)
        for stmt in &program.body {
            if let StmtKind::VariableDeclaration(decl) = &stmt.kind {
                for declarator in &decl.declarations {
                    let Pattern::Identifier(ident) = &declarator.pattern else {
                        continue;
                    };
                    let ty = self.declared_var_type(decl, declarator)?;
                    let gname = format!("eris_global_{}", ident.name);
                    let var = self.make_var_slots(&ty, &ident.name, declarator.span, Some(&gname))?;
                    self.globals.insert(ident.name.clone(), var);
                }
            }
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
        let entry = self.context.append_basic_block(main_fn, "entry");
        self.builder.position_at_end(entry);
        self.current_fn = Some(main_fn);
        self.ret_ty = Type::Int32;
        {
            let argc = main_fn.get_nth_param(0).unwrap();
            let argv = main_fn.get_nth_param(1).unwrap();
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let i32b: BasicTypeEnum<'ctx> = i32t.into();
            self.call_runtime(
                "eris_process_init_args",
                None,
                &[i32b, pt],
                &[argc.into(), argv.into()],
                program.span,
            )?;
        }

        // Static field initializers run before all other statements,
        // in class declaration order.
        self.gen_static_initializers(program)?;
        self.boxed_vars = compute_boxed_stmts(&program.body);

        for stmt in &program.body {
            if self.terminated() {
                break;
            }
            match &stmt.kind {
                StmtKind::FunctionDeclaration(f) => {
                    if f.type_params.is_empty() && !f.is_native {
                        self.gen_function_body(f)?;
                    }
                }
                StmtKind::ClassDeclaration(decl) => {
                    if decl.type_params.is_empty() {
                        self.gen_class_bodies(&decl.name.name, &[], stmt.span)?;
                    }
                }
                StmtKind::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        match &declarator.pattern {
                            Pattern::Identifier(ident) => {
                                if let Some(init) = &declarator.init {
                                    self.begin_temp_frame();
                                    let value = self.gen_expr(init)?;
                                    let var = self.globals.get(&ident.name).unwrap().clone();
                                    let r = self.store_var(&var, value, declarator.span);
                                    if !self.terminated() {
                                        self.end_temp_frame(declarator.span)?;
                                    } else {
                                        self.close_temp_frame_noemit();
                                    }
                                    r?;
                                }
                            }
                            _ => {
                                self.begin_temp_frame();
                                let r = self.gen_var_declarator(decl, declarator);
                                if !self.terminated() {
                                    self.end_temp_frame(declarator.span)?;
                                } else {
                                    self.close_temp_frame_noemit();
                                }
                                r?;
                            }
                        }
                    }
                }
                _ => self.gen_stmt(stmt)?,
            }
        }
        self.drain_closures()?;
        if !self.terminated() {
            be(self.builder.build_return(Some(&i32t.const_zero())), program.span)?;
        }
        self.current_fn = None;
        Ok(())
    }

    /// Run the static field initializers of every non-generic class in
    /// declaration order (they are plain stores into the static
    /// globals, evaluated in `main` before everything else).
    fn gen_static_initializers(&mut self, program: &'ast Program) -> GResult<()> {
        for stmt in &program.body {
            let StmtKind::ClassDeclaration(decl) = &stmt.kind else {
                continue;
            };
            if !decl.type_params.is_empty() {
                continue;
            }
            for member in &decl.members {
                let ClassMember::Field { name, init: Some(init), is_static: true, .. } = member
                else {
                    continue;
                };
                let key = (decl.name.name.clone(), name.name.clone());
                let Some(var) = self.static_fields.get(&key).cloned() else {
                    continue;
                };
                self.begin_temp_frame();
                let value = self.gen_expr(init)?;
                let r = self.store_var(&var, value, init.span);
                if !self.terminated() {
                    self.end_temp_frame(init.span)?;
                } else {
                    self.close_temp_frame_noemit();
                }
                r?;
            }
        }
        Ok(())
    }

    /// The declared type of a variable: its annotation if present, else
    /// the (checker-computed) type of its initializer.
    fn declared_var_type(
        &self,
        _decl: &VariableDeclaration,
        declarator: &'ast eris_parser::VariableDeclarator,
    ) -> GResult<Type> {
        if let Some(annotation) = &declarator.ty {
            return Ok(self.resolve_type(annotation));
        }
        if let Some(init) = &declarator.init {
            return Ok(self.expr_ty(init));
        }
        err(declarator.span, "cannot determine the variable's type")
    }

    /// (param names, param types, param defaults, return type)
    /// (param names, param types, param defaults, rest index, return
    /// type). Pattern parameters bind through a synthetic name; the
    /// body prologue destructures them.
    fn fn_signature(
        &mut self,
        f: &'ast Function,
    ) -> GResult<(Vec<String>, Vec<Type>, Vec<Option<&'ast Expr>>, Option<usize>, Type)> {
        if f.is_async {
            return unsupported(f.span, "async functions");
        }
        let mut param_names = Vec::new();
        let mut param_tys = Vec::new();
        let mut param_defaults = Vec::new();
        let mut rest = None;
        for (i, param) in f.params.iter().enumerate() {
            if param.rest {
                rest = Some(i);
            }
            let ty = if let Some(annotation) = &param.ty {
                self.resolve_type(annotation)
            } else if let Some(default) = &param.default {
                self.expr_ty(default)
            } else {
                return err(
                    param.span,
                    "cannot determine the type of this parameter".to_string(),
                );
            };
            self.check_supported_type(&ty, param.span)?;
            param_names.push(match &param.pattern {
                Pattern::Identifier(ident) => ident.name.clone(),
                _ => format!("\u{1}param{i}"),
            });
            param_tys.push(ty);
            param_defaults.push(param.default.as_ref());
        }
        let ret = if let Some(annotation) = &f.return_type {
            self.resolve_type(annotation)
        } else {
            self.infer_return_type(f)?
        };
        self.check_supported_type(&ret, f.span)?;
        Ok((param_names, param_tys, param_defaults, rest, ret))
    }

    fn check_supported_type(&self, ty: &Type, span: Span) -> GResult<()> {
        match ty {
            t if is_numeric(t) || matches!(t, Type::Bool | Type::BoolLit(_) | Type::Void) || is_stringy(t) => Ok(()),
            Type::Null | Type::Never | Type::Error => Ok(()),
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
                if self.class_decls.contains_key(name) || self.interface_decls.contains_key(name) {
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

    /// Infer a function's return type from its `return` statements, the
    /// same joins the checker performs (numeric promotion, null widening).
    fn infer_return_type(&self, f: &Function) -> GResult<Type> {
        fn collect<'a>(stmts: &'a [Stmt], out: &mut Vec<&'a Expr>) {
            for stmt in stmts {
                match &stmt.kind {
                    StmtKind::Return(Some(expr)) => out.push(expr),
                    StmtKind::Block(body) => collect(body, out),
                    StmtKind::If { consequent, alternate, .. } => {
                        collect(std::slice::from_ref(consequent.as_ref()), out);
                        if let Some(alternate) = alternate {
                            collect(std::slice::from_ref(alternate.as_ref()), out);
                        }
                    }
                    StmtKind::While { body, .. }
                    | StmtKind::DoWhile { body, .. }
                    | StmtKind::For { body, .. }
                    | StmtKind::ForEach { body, .. } => {
                        collect(std::slice::from_ref(body.as_ref()), out)
                    }
                    StmtKind::Try { block, handler, finalizer } => {
                        collect(block, out);
                        if let Some(handler) = handler {
                            collect(&handler.body, out);
                        }
                        if let Some(finalizer) = finalizer {
                            collect(finalizer, out);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut returns = Vec::new();
        collect(&f.body, &mut returns);
        let mut result: Option<Type> = None;
        for expr in returns {
            let ty = self.expr_ty(expr);
            result = Some(match result {
                None => ty,
                Some(prev) => {
                    if prev == ty {
                        ty
                    } else if let Some(joined) = join_types(&prev, &ty) {
                        joined
                    } else {
                        return err(expr.span, "cannot infer one return type for this function");
                    }
                }
            });
        }
        Ok(result.unwrap_or(Type::Void))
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
                _ => unreachable!(),
            },
            _ => self.context.void_type().fn_type(&params, false),
        }
    }

    fn declare_function(&mut self, f: &'ast Function) -> GResult<()> {
        let Some(name) = &f.name else {
            return Ok(()); // anonymous; only reachable as a value (Phase 6)
        };
        let (param_names, param_tys, param_defaults, rest, ret) = self.fn_signature(f)?;
        if f.is_native {
            // A native declaration (std-internal, see std/README.md)
            // binds directly to a runtime entry point: the LLVM
            // function *is* the runtime symbol, and calls go through
            // the ordinary plain-call path (frame push/pop included).
            let Some((symbol, display)) = native_symbol(&name.name) else {
                return err(
                    f.span,
                    format!(
                        "no native implementation is bound to `{}` (internal std binding)",
                        name.name
                    ),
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
            self.fn_scopes
                .last_mut()
                .unwrap()
                .insert(name.name.clone(), info);
            return Ok(());
        }
        let llvm_name = format!("eris_fn_{}_{}", name.name, self.fn_counter);
        self.fn_counter += 1;
        let ty = self.llvm_fn_type(&param_tys, &ret);
        let info = FnInfo {
            llvm: self.module.add_function(&llvm_name, ty, None),
            name: name.name.clone(),
            param_names,
            param_tys,
            param_defaults,
            ret,
            rest,
        };
        self.fn_scopes
            .last_mut()
            .unwrap()
            .insert(name.name.clone(), info);
        Ok(())
    }

    fn gen_function_body(&mut self, f: &'ast Function) -> GResult<()> {
        let Some(name) = &f.name else { return Ok(()) };
        let Some(info) = self.lookup_fn(&name.name) else {
            return err(f.span, format!("internal: function `{}` was not declared", name.name));
        };
        self.gen_body(f, &info, BodyPrefix::None, HashMap::new(), None)?;
        self.drain_closures()
    }

    /// Generate a method body: like a function body, but the first
    /// LLVM parameter is the receiver and `super` resolves against
    /// `class_ctx`.
    fn gen_method_body(
        &mut self,
        f: &'ast Function,
        info: &FnInfo<'ctx, 'ast>,
        this_ty: &Type,
        subst: HashMap<String, Type>,
        class_ctx: (String, Vec<Type>),
    ) -> GResult<()> {
        self.gen_body(f, info, BodyPrefix::This(this_ty.clone()), subst, Some(class_ctx))?;
        self.drain_closures()
    }

    /// Generate a closure body: the first LLVM parameter is the
    /// closure object; the captures arrive as cells inside it.
    fn gen_closure_body(&mut self, job: ClosureJob<'ctx, 'ast>) -> GResult<()> {
        let info = FnInfo {
            llvm: job.llvm,
            name: "<anonymous>".to_string(),
            param_names: job
                .function
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| match &p.pattern {
                    Pattern::Identifier(ident) => ident.name.clone(),
                    _ => format!("\u{1}param{i}"),
                })
                .collect(),
            param_tys: job.param_tys.clone(),
            param_defaults: job.function.params.iter().map(|p| p.default.as_ref()).collect(),
            ret: job.ret.clone(),
            rest: job
                .function
                .params
                .iter()
                .position(|p| p.rest),
        };
        self.gen_body(
            job.function,
            &info,
            BodyPrefix::Env(job.captures.clone()),
            job.subst.clone(),
            job.class_ctx.clone(),
        )
    }

    /// The shared body generator for plain functions, methods and
    /// closures. The builder position and all generation state are
    /// saved and restored around the body.
    fn gen_body(
        &mut self,
        f: &'ast Function,
        info: &FnInfo<'ctx, 'ast>,
        prefix: BodyPrefix,
        subst: HashMap<String, Type>,
        class_ctx: Option<(String, Vec<Type>)>,
    ) -> GResult<()> {
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        let saved_ret = std::mem::replace(&mut self.ret_ty, info.ret.clone());
        let saved_out = self.ret_out.take();
        let saved_vars = std::mem::take(&mut self.var_scopes);
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let saved_trys = std::mem::take(&mut self.try_stack);
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_marks = std::mem::take(&mut self.temp_marks);
        let saved_subst = std::mem::replace(&mut self.type_subst, subst);
        let saved_class = std::mem::replace(&mut self.current_class, class_ctx);
        let bind_this = matches!(prefix, BodyPrefix::This(_));
        let boxed = self.compute_boxed(f, bind_this);
        let saved_boxed = std::mem::replace(&mut self.boxed_vars, boxed);

        let func = info.llvm;
        self.current_fn = Some(func);
        self.current_fn_name = info.name.clone();
        let entry = self.context.append_basic_block(func, "entry");
        self.builder.position_at_end(entry);
        self.var_scopes.push(Scope::default());

        // Bind the prefix (receiver / environment), the out-parameters
        // and the parameters, in LLVM parameter order.
        let raw_params: Vec<BasicValueEnum<'ctx>> = func.get_param_iter().collect();
        let mut idx = 0usize;
        match &prefix {
            BodyPrefix::This(this_ty) => {
                let this_ptr = raw_params[idx].into_pointer_value();
                idx += 1;
                let value = TVal::plain(this_ty.clone(), Val::Heap(this_ptr));
                self.bind_value_var("this", this_ty, value, f.span)?;
            }
            BodyPrefix::Env(captures) => {
                let env = raw_params[idx].into_pointer_value();
                idx += 1;
                for (i, (name, ty)) in captures.iter().enumerate() {
                    let cell = self.load_ptr_at(env, 64 + (i as u64) * 8, f.span)?;
                    let var = VarInfo::boxed(ty.clone(), cell);
                    self.var_scopes.last_mut().unwrap().insert(name.clone(), var);
                }
            }
            BodyPrefix::None => {}
        }
        let ret_leaves = self.leaf_types(&info.ret).unwrap_or_default();
        if ret_leaves.len() > 1 {
            let mut outs = Vec::new();
            for _ in &ret_leaves {
                outs.push(raw_params[idx].into_pointer_value());
                idx += 1;
            }
            self.ret_out = Some(outs);
        }
        for (pname, pty) in info.param_names.iter().zip(info.param_tys.iter()) {
            let leaves = self.leaf_types(pty).unwrap_or_default();
            let value = self.unflatten(pty, &raw_params[idx..idx + leaves.len()]);
            idx += leaves.len();
            let value = TVal::plain(pty.clone(), value);
            self.bind_value_var(pname, pty, value, f.span)?;
        }
        // Destructuring parameters bind in the prologue.
        for (param, pname) in f.params.iter().zip(info.param_names.iter()) {
            if matches!(param.pattern, Pattern::Identifier(_)) {
                continue;
            }
            let var = self.lookup_var(pname).unwrap();
            let loaded = self.load_var(&var, param.span)?;
            self.bind_pattern_value(&param.pattern, loaded, param.span)?;
        }

        self.gen_block(&f.body)?;

        if !self.terminated() {
            // Release the parameter scope (the body scope was released
            // by gen_block).
            let depth = self.var_scopes.len() - 1;
            self.release_scopes_from(depth, f.span)?;
            if info.ret == Type::Void {
                be(self.builder.build_return(None), f.span)?;
            } else {
                // Fell off the end of a value-returning function.
                self.call_panic_msg("function ended without returning a value", f.span)?;
            }
        }
        self.var_scopes.pop();

        // Restore the enclosing state.
        self.var_scopes = saved_vars;
        self.loop_stack = saved_loops;
        self.try_stack = saved_trys;
        self.temps = saved_temps;
        self.temp_marks = saved_marks;
        self.ret_ty = saved_ret;
        self.ret_out = saved_out;
        self.type_subst = saved_subst;
        self.current_class = saved_class;
        self.boxed_vars = saved_boxed;
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name.clone();
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    /// Bind a borrowed parameter/receiver value to a variable: the
    /// value is retained so the variable owns a reference (released at
    /// scope exit), or moved into a fresh capture cell when the
    /// variable is boxed.
    fn bind_value_var(
        &mut self,
        name: &str,
        ty: &Type,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        self.retain_val(&value, span)?;
        if self.boxed_vars.contains(name) {
            let cell = self.new_cell(ty, &value, span)?;
            // The cell took over the retained reference.
            let var = VarInfo::boxed(ty.clone(), cell);
            self.var_scopes.last_mut().unwrap().insert(name.to_string(), var);
            return Ok(());
        }
        let var = self.make_var_slots(ty, name, span, None)?;
        let zero = self.zero_val(ty);
        self.store_raw(&var, &zero, span)?;
        self.store_var(&var, value, span)?;
        self.var_scopes.last_mut().unwrap().insert(name.to_string(), var);
        Ok(())
    }

    /// Generate any queued closure bodies (innermost generation last).
    fn drain_closures(&mut self) -> GResult<()> {
        while let Some(job) = self.closure_queue.pop() {
            self.gen_closure_body(job)?;
        }
        Ok(())
    }

    /// The names declared in `f` that must live in capture cells
    /// because a nested function value captures them.
    fn compute_boxed(&self, f: &Function, bind_this: bool) -> std::collections::HashSet<String> {
        let mut declared = std::collections::HashSet::new();
        for param in &f.params {
            collect_pattern_names(&param.pattern, &mut declared);
        }
        if bind_this {
            declared.insert("this".to_string());
        }
        collect_declared_names(&f.body, &mut declared);
        let mut boxed = std::collections::HashSet::new();
        let mut nested: Vec<NestedFn<'_>> = Vec::new();
        collect_nested_functions_stmts(&f.body, &mut nested);
        for g in nested {
            match g {
                NestedFn::Decl(g) => {
                    for name in free_vars_of(g, true) {
                        if declared.contains(&name) {
                            boxed.insert(name);
                        }
                    }
                }
                NestedFn::Arrow(e) => {
                    // Arrows do not bind `this`: their free variables
                    // (including `this`) are the enclosing ones.
                    let owned = arrow_to_function(e);
                    for name in free_vars_of(&owned, false) {
                        if declared.contains(&name) {
                            boxed.insert(name);
                        }
                    }
                }
            }
        }
        boxed
    }

    /// The captures a closure value for `f` needs from the *current*
    /// scope chain: free variables that resolve to local variables
    /// (globals and function declarations are reached directly).
    fn captures_for(&self, f: &Function) -> Vec<(String, Type)> {
        let mut out: Vec<(String, Type)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for name in free_vars_of(f, false) {
            if !seen.insert(name.clone()) {
                continue;
            }
            // Only variables in the local scope chain are captured;
            // globals are read directly and `this` comes along when a
            // method is being generated.
            let is_local = self
                .var_scopes
                .iter()
                .rev()
                .any(|scope| scope.vars.contains_key(&name));
            if is_local {
                if let Some(var) = self.lookup_var(&name) {
                    out.push((name, var.ty.clone()));
                }
            }
        }
        out
    }
}

/// Boxed-variable analysis for a bare statement list (the main
/// body): variables captured by a nested function or arrow must live
/// in heap cells.
fn compute_boxed_stmts(stmts: &[Stmt]) -> std::collections::HashSet<String> {
    let mut declared = std::collections::HashSet::new();
    collect_declared_names(stmts, &mut declared);
    let mut boxed = std::collections::HashSet::new();
    let mut nested: Vec<NestedFn<'_>> = Vec::new();
    collect_nested_functions_stmts(stmts, &mut nested);
    for g in nested {
        match g {
            NestedFn::Decl(g) => {
                for name in free_vars_of(g, true) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
            NestedFn::Arrow(e) => {
                let owned = arrow_to_function(e);
                for name in free_vars_of(&owned, false) {
                    if declared.contains(&name) {
                        boxed.insert(name);
                    }
                }
            }
        }
    }
    boxed
}

/// How a generated body's first LLVM parameter is used.
enum BodyPrefix {
    None,
    /// The receiver of a method (bound to the variable `this`).
    This(Type),
    /// A closure's environment: (name, type) captures in field order.
    Env(Vec<(String, Type)>),
}

/// All identifier names a pattern binds.
fn collect_pattern_names(pattern: &Pattern, out: &mut std::collections::HashSet<String>) {
    match pattern {
        Pattern::Identifier(ident) => {
            out.insert(ident.name.clone());
        }
        Pattern::Array(elements) => {
            for element in elements {
                match element {
                    PatternElem::Pattern { pattern, .. } => collect_pattern_names(pattern, out),
                    PatternElem::Rest(inner) => collect_pattern_names(inner, out),
                    PatternElem::Hole => {}
                }
            }
        }
        Pattern::Object(properties) => {
            for property in properties {
                match property {
                    PatternProp::Field { pattern, .. } => collect_pattern_names(pattern, out),
                    PatternProp::Rest(ident) => {
                        out.insert(ident.name.clone());
                    }
                }
            }
        }
    }
}

/// Names declared anywhere in a statement list (not descending into
/// nested function bodies or class declarations).
fn collect_declared_names(stmts: &[Stmt], out: &mut std::collections::HashSet<String>) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    collect_pattern_names(&declarator.pattern, out);
                }
            }
            StmtKind::Block(body) => collect_declared_names(body, out),
            StmtKind::If { consequent, alternate, .. } => {
                collect_declared_names(std::slice::from_ref(consequent.as_ref()), out);
                if let Some(alternate) = alternate {
                    collect_declared_names(std::slice::from_ref(alternate.as_ref()), out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. } => {
                collect_declared_names(std::slice::from_ref(body.as_ref()), out)
            }
            StmtKind::ForEach { head, body, .. } => {
                if let ForEachHead::Declaration { pattern, .. } = head {
                    collect_pattern_names(pattern, out);
                }
                collect_declared_names(std::slice::from_ref(body.as_ref()), out);
            }
            StmtKind::For { init, body, .. } => {
                if let Some(init) = init {
                    if let ForInit::VariableDeclaration(decl) = &**init {
                        for declarator in &decl.declarations {
                            collect_pattern_names(&declarator.pattern, out);
                        }
                    }
                }
                collect_declared_names(std::slice::from_ref(body.as_ref()), out);
            }
            StmtKind::Try { block, handler, finalizer } => {
                collect_declared_names(block, out);
                if let Some(handler) = handler {
                    if let Some(pattern) = &handler.param {
                        collect_pattern_names(pattern, out);
                    }
                    collect_declared_names(&handler.body, out);
                }
                if let Some(finalizer) = finalizer {
                    collect_declared_names(finalizer, out);
                }
            }
            StmtKind::Switch { cases, .. } => {
                for case in cases {
                    collect_declared_names(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// A function value nested in a body: a declaration/expression with
/// a `Function` node, or an arrow (which has its own AST shape).
enum NestedFn<'a> {
    Decl(&'a Function),
    Arrow(&'a Expr),
}

/// Build a `Function` node from an arrow expression (an expression
/// body becomes a single `return`).
fn arrow_to_function(expr: &Expr) -> Function {
    let ExprKind::ArrowFunction { params, return_type, body, is_async } = &expr.kind else {
        unreachable!("arrow_to_function on a non-arrow")
    };
    let body = match body {
        ArrowBody::Block(stmts) => stmts.clone(),
        ArrowBody::Expression(e) => vec![Stmt {
            kind: StmtKind::Return(Some((**e).clone())),
            span: e.span,
        }],
    };
    Function {
        name: None,
        type_params: Vec::new(),
        params: params.clone(),
        return_type: return_type.clone(),
        body,
        is_async: *is_async,
        is_native: false,
        span: expr.span,
    }
}

/// Function values nested directly in a statement list (their own
/// bodies are not descended into: their free variables already account
/// for everything deeper).
fn collect_nested_functions_stmts<'a>(stmts: &'a [Stmt], out: &mut Vec<NestedFn<'a>>) {
    for stmt in stmts {
        collect_nested_functions_stmt(stmt, out);
    }
}

fn collect_nested_functions_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<NestedFn<'a>>) {
    match &stmt.kind {
        StmtKind::FunctionDeclaration(f) => out.push(NestedFn::Decl(f)),
        StmtKind::Expression(e) => collect_nested_functions_expr(e, out),
        StmtKind::VariableDeclaration(decl) => {
            for declarator in &decl.declarations {
                if let Some(init) = &declarator.init {
                    collect_nested_functions_expr(init, out);
                }
            }
        }
        StmtKind::Block(body) => collect_nested_functions_stmts(body, out),
        StmtKind::Return(Some(e)) => collect_nested_functions_expr(e, out),
        StmtKind::If { condition, consequent, alternate } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_stmt(consequent, out);
            if let Some(alternate) = alternate {
                collect_nested_functions_stmt(alternate, out);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                match &**init {
                    ForInit::VariableDeclaration(decl) => {
                        for declarator in &decl.declarations {
                            if let Some(init) = &declarator.init {
                                collect_nested_functions_expr(init, out);
                            }
                        }
                    }
                    ForInit::Expression(e) => collect_nested_functions_expr(e, out),
                }
            }
            if let Some(condition) = condition {
                collect_nested_functions_expr(condition, out);
            }
            if let Some(update) = update {
                collect_nested_functions_expr(update, out);
            }
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::ForEach { iterable, body, .. } => {
            collect_nested_functions_expr(iterable, out);
            collect_nested_functions_stmt(body, out);
        }
        StmtKind::Throw(e) => collect_nested_functions_expr(e, out),
        StmtKind::Try { block, handler, finalizer } => {
            collect_nested_functions_stmts(block, out);
            if let Some(handler) = handler {
                collect_nested_functions_stmts(&handler.body, out);
            }
            if let Some(finalizer) = finalizer {
                collect_nested_functions_stmts(finalizer, out);
            }
        }
        StmtKind::Switch { discriminant, cases } => {
            collect_nested_functions_expr(discriminant, out);
            for case in cases {
                if let Some(test) = &case.test {
                    collect_nested_functions_expr(test, out);
                }
                collect_nested_functions_stmts(&case.body, out);
            }
        }
        _ => {}
    }
}

fn collect_nested_functions_expr<'a>(expr: &'a Expr, out: &mut Vec<NestedFn<'a>>) {
    match &expr.kind {
        ExprKind::Function(f) => out.push(NestedFn::Decl(f)),
        ExprKind::ArrowFunction { .. } => out.push(NestedFn::Arrow(expr)),
        ExprKind::Array(elements) => {
            for element in elements {
                match element {
                    ArrayElement::Expression(e) | ArrayElement::Spread(e) => {
                        collect_nested_functions_expr(e, out)
                    }
                }
            }
        }
        ExprKind::Object(properties) => {
            for property in properties {
                match property {
                    ObjectProperty::KeyValue { key, value } => {
                        if let ObjectKey::Computed(key_expr) = key {
                            collect_nested_functions_expr(key_expr, out);
                        }
                        collect_nested_functions_expr(value, out);
                    }
                    ObjectProperty::Spread(e) => collect_nested_functions_expr(e, out),
                    ObjectProperty::Method { function, .. } => out.push(NestedFn::Decl(function)),
                    ObjectProperty::Shorthand(_) => {}
                }
            }
        }
        ExprKind::Template { expressions, .. } => {
            for e in expressions {
                collect_nested_functions_expr(e, out);
            }
        }
        ExprKind::Unary { argument, .. } => collect_nested_functions_expr(argument, out),
        ExprKind::Update { argument, .. } => collect_nested_functions_expr(argument, out),
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            collect_nested_functions_expr(left, out);
            collect_nested_functions_expr(right, out);
        }
        ExprKind::Assignment { target, value, .. } => {
            collect_nested_functions_expr(target, out);
            collect_nested_functions_expr(value, out);
        }
        ExprKind::Conditional { condition, consequent, alternate } => {
            collect_nested_functions_expr(condition, out);
            collect_nested_functions_expr(consequent, out);
            collect_nested_functions_expr(alternate, out);
        }
        ExprKind::Call { callee, arguments, .. } => {
            collect_nested_functions_expr(callee, out);
            for arg in arguments {
                match arg {
                    CallArgument::Expression(e) | CallArgument::Spread(e) => {
                        collect_nested_functions_expr(e, out)
                    }
                }
            }
        }
        ExprKind::Member { object, property, .. } => {
            collect_nested_functions_expr(object, out);
            if let MemberProperty::Computed(e) = property {
                collect_nested_functions_expr(e, out);
            }
        }
        ExprKind::New { callee, arguments, .. } => {
            collect_nested_functions_expr(callee, out);
            if let Some(arguments) = arguments {
                for arg in arguments {
                    match arg {
                        CallArgument::Expression(e) | CallArgument::Spread(e) => {
                            collect_nested_functions_expr(e, out)
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// The free variables of a function value: names it uses that are
/// bound neither inside it nor at top level. When `bind_this` is set
/// the function binds its own `this` (function declarations and
/// expressions); arrows never do, so their `this` stays free and is
/// captured from the enclosing method.
fn free_vars_of(f: &Function, bind_this: bool) -> Vec<String> {
    struct Analyzer {
        scopes: Vec<std::collections::HashSet<String>>,
        free: Vec<String>,
        seen: std::collections::HashSet<String>,
    }
    impl Analyzer {
        fn use_name(&mut self, name: &str) {
            if self.scopes.iter().any(|scope| scope.contains(name)) {
                return;
            }
            if self.seen.insert(name.to_string()) {
                self.free.push(name.to_string());
            }
        }
        fn declare(&mut self, name: &str) {
            self.scopes.last_mut().unwrap().insert(name.to_string());
        }
        fn stmts(&mut self, stmts: &[Stmt]) {
            // Function declarations are usable throughout the block.
            for stmt in stmts {
                if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                    if let Some(name) = &f.name {
                        self.declare(&name.name);
                    }
                }
            }
            for stmt in stmts {
                self.stmt(stmt);
            }
        }
        fn stmt(&mut self, stmt: &Stmt) {
            match &stmt.kind {
                StmtKind::Block(body) => {
                    self.scopes.push(Default::default());
                    self.stmts(body);
                    self.scopes.pop();
                }
                StmtKind::Expression(e) => self.expr(e),
                StmtKind::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        if let Some(init) = &declarator.init {
                            self.expr(init);
                        }
                        let mut names = std::collections::HashSet::new();
                        collect_pattern_names(&declarator.pattern, &mut names);
                        for name in names {
                            self.declare(&name);
                        }
                    }
                }
                StmtKind::FunctionDeclaration(f) => {
                    for name in free_vars_of(f, true) {
                        self.use_name(&name);
                    }
                }
                StmtKind::Return(Some(e)) => self.expr(e),
                StmtKind::If { condition, consequent, alternate } => {
                    self.expr(condition);
                    self.stmt(consequent);
                    if let Some(alternate) = alternate {
                        self.stmt(alternate);
                    }
                }
                StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
                    self.expr(condition);
                    self.stmt(body);
                }
                StmtKind::For { init, condition, update, body } => {
                    self.scopes.push(Default::default());
                    if let Some(init) = init {
                        match &**init {
                            ForInit::VariableDeclaration(decl) => {
                                for declarator in &decl.declarations {
                                    if let Some(init) = &declarator.init {
                                        self.expr(init);
                                    }
                                    let mut names = std::collections::HashSet::new();
                                    collect_pattern_names(&declarator.pattern, &mut names);
                                    for name in names {
                                        self.declare(&name);
                                    }
                                }
                            }
                            ForInit::Expression(e) => self.expr(e),
                        }
                    }
                    if let Some(condition) = condition {
                        self.expr(condition);
                    }
                    self.stmt(body);
                    if let Some(update) = update {
                        self.expr(update);
                    }
                    self.scopes.pop();
                }
                StmtKind::ForEach { head, iterable, body, .. } => {
                    self.expr(iterable);
                    self.scopes.push(Default::default());
                    if let ForEachHead::Declaration { pattern, .. } = head {
                        let mut names = std::collections::HashSet::new();
                        collect_pattern_names(pattern, &mut names);
                        for name in names {
                            self.declare(&name);
                        }
                    }
                    self.stmt(body);
                    self.scopes.pop();
                }
                StmtKind::Throw(e) => self.expr(e),
                StmtKind::Try { block, handler, finalizer } => {
                    self.scopes.push(Default::default());
                    self.stmts(block);
                    self.scopes.pop();
                    if let Some(handler) = handler {
                        self.scopes.push(Default::default());
                        if let Some(pattern) = &handler.param {
                            let mut names = std::collections::HashSet::new();
                            collect_pattern_names(pattern, &mut names);
                            for name in names {
                                self.declare(&name);
                            }
                        }
                        self.stmts(&handler.body);
                        self.scopes.pop();
                    }
                    if let Some(finalizer) = finalizer {
                        self.scopes.push(Default::default());
                        self.stmts(finalizer);
                        self.scopes.pop();
                    }
                }
                StmtKind::Switch { discriminant, cases } => {
                    self.expr(discriminant);
                    self.scopes.push(Default::default());
                    for case in cases {
                        if let Some(test) = &case.test {
                            self.expr(test);
                        }
                        self.stmts(&case.body);
                    }
                    self.scopes.pop();
                }
                _ => {}
            }
        }
        fn expr(&mut self, expr: &Expr) {
            match &expr.kind {
                ExprKind::Identifier(ident) => self.use_name(&ident.name),
                ExprKind::This | ExprKind::Super => self.use_name("this"),
                ExprKind::Function(f) => {
                    for name in free_vars_of(f, true) {
                        self.use_name(&name);
                    }
                }
                ExprKind::ArrowFunction { .. } => {
                    let owned = arrow_to_function(expr);
                    for name in free_vars_of(&owned, false) {
                        self.use_name(&name);
                    }
                }
                ExprKind::Array(elements) => {
                    for element in elements {
                        match element {
                            ArrayElement::Expression(e) | ArrayElement::Spread(e) => {
                                self.expr(e)
                            }
                        }
                    }
                }
                ExprKind::Object(properties) => {
                    for property in properties {
                        match property {
                            ObjectProperty::KeyValue { key, value } => {
                                if let ObjectKey::Computed(key_expr) = key {
                                    self.expr(key_expr);
                                }
                                self.expr(value);
                            }
                            ObjectProperty::Shorthand(ident) => self.use_name(&ident.name),
                            ObjectProperty::Spread(e) => self.expr(e),
                            ObjectProperty::Method { function, .. } => {
                                for name in free_vars_of(function, false) {
                                    self.use_name(&name);
                                }
                            }
                        }
                    }
                }
                ExprKind::Template { expressions, .. } => {
                    for e in expressions {
                        self.expr(e);
                    }
                }
                ExprKind::Unary { argument, .. } => self.expr(argument),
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
                ExprKind::Call { callee, arguments, .. } => {
                    self.expr(callee);
                    for arg in arguments {
                        match arg {
                            CallArgument::Expression(e) | CallArgument::Spread(e) => {
                                self.expr(e)
                            }
                        }
                    }
                }
                ExprKind::Member { object, property, .. } => {
                    self.expr(object);
                    if let MemberProperty::Computed(e) = property {
                        self.expr(e);
                    }
                }
                ExprKind::New { callee, arguments, .. } => {
                    self.expr(callee);
                    if let Some(arguments) = arguments {
                        for arg in arguments {
                            match arg {
                                CallArgument::Expression(e) | CallArgument::Spread(e) => {
                                    self.expr(e)
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut analyzer = Analyzer {
        scopes: vec![Default::default()],
        free: Vec::new(),
        seen: Default::default(),
    };
    for param in &f.params {
        let mut names = std::collections::HashSet::new();
        collect_pattern_names(&param.pattern, &mut names);
        for name in names {
            analyzer.declare(&name);
        }
    }
    if bind_this {
        analyzer.declare("this");
    }
    analyzer.stmts(&f.body);
    analyzer.free
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    fn gen_block(&mut self, stmts: &'ast [Stmt]) -> GResult<()> {
        self.var_scopes.push(Scope::default());
        self.fn_scopes.push(HashMap::new());
        for stmt in stmts {
            if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                self.declare_function(f)?;
            }
        }
        for stmt in stmts {
            if self.terminated() {
                break;
            }
            self.gen_stmt(stmt)?;
        }
        if !self.terminated() {
            let depth = self.var_scopes.len() - 1;
            self.release_scopes_from(depth, stmts.first().map(|s| s.span).unwrap_or(self.current_span()))?;
        }
        self.var_scopes.pop();
        self.fn_scopes.pop();
        Ok(())
    }

    fn current_span(&self) -> Span {
        Span { start: 0, end: 0, line: 0, col: 0 }
    }

    /// Statement generation with a temporary frame: heap temporaries an
    /// expression produces are released when the statement completes
    /// (unless a sink consumed them, or an exit path already did).
    fn gen_stmt(&mut self, stmt: &'ast Stmt) -> GResult<()> {
        self.begin_temp_frame();
        let result = self.gen_stmt_inner(stmt);
        if self.terminated() {
            self.close_temp_frame_noemit();
        } else {
            self.end_temp_frame(stmt.span)?;
        }
        result
    }

    fn gen_stmt_inner(&mut self, stmt: &'ast Stmt) -> GResult<()> {
        match &stmt.kind {
            StmtKind::Empty => Ok(()),
            StmtKind::Block(stmts) => self.gen_block(stmts),
            StmtKind::Expression(expr) => {
                self.gen_expr(expr)?;
                Ok(())
            }
            StmtKind::VariableDeclaration(decl) => self.gen_var_decl(decl),
            StmtKind::FunctionDeclaration(f) => self.gen_function_body(f),
            StmtKind::Return(value) => self.gen_return(value.as_ref(), stmt.span),
            StmtKind::If { condition, consequent, alternate } => {
                let mark = self.temps.len();
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                self.release_temps_from(mark, condition.span)?;
                let then_bb = self.append_block("if.then");
                let else_bb = alternate.as_ref().map(|_| self.append_block("if.else"));
                let end_bb = self.append_block("if.end");
                be(
                    self.builder.build_conditional_branch(cond, then_bb, else_bb.unwrap_or(end_bb)),
                    stmt.span,
                )?;
                self.builder.position_at_end(then_bb);
                self.gen_stmt(consequent)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), stmt.span)?;
                }
                if let (Some(alternate), Some(else_bb)) = (alternate, else_bb) {
                    self.builder.position_at_end(else_bb);
                    self.gen_stmt(alternate)?;
                    if !self.terminated() {
                        be(self.builder.build_unconditional_branch(end_bb), stmt.span)?;
                    }
                }
                self.builder.position_at_end(end_bb);
                Ok(())
            }
            StmtKind::While { condition, body } => {
                let cond_bb = self.append_block("while.cond");
                let body_bb = self.append_block("while.body");
                let end_bb = self.append_block("while.end");
                be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                self.builder.position_at_end(cond_bb);
                let mark = self.temps.len();
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                self.release_temps_from(mark, condition.span)?;
                be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                self.builder.position_at_end(body_bb);
                self.loop_stack.push(LoopCtx {
                    break_bb: end_bb,
                    continue_bb: cond_bb,
                    var_depth: self.var_scopes.len(),
                    temp_mark: self.temp_marks.last().copied().unwrap_or(0),
                    is_switch: false,
                });
                let result = self.gen_stmt(body);
                self.loop_stack.pop();
                result?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                }
                self.builder.position_at_end(end_bb);
                Ok(())
            }
            StmtKind::DoWhile { body, condition } => {
                let body_bb = self.append_block("do.body");
                let cond_bb = self.append_block("do.cond");
                let end_bb = self.append_block("do.end");
                be(self.builder.build_unconditional_branch(body_bb), stmt.span)?;
                self.builder.position_at_end(body_bb);
                self.loop_stack.push(LoopCtx {
                    break_bb: end_bb,
                    continue_bb: cond_bb,
                    var_depth: self.var_scopes.len(),
                    temp_mark: self.temp_marks.last().copied().unwrap_or(0),
                    is_switch: false,
                });
                let result = self.gen_stmt(body);
                self.loop_stack.pop();
                result?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                }
                self.builder.position_at_end(cond_bb);
                let mark = self.temps.len();
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                self.release_temps_from(mark, condition.span)?;
                be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                self.builder.position_at_end(end_bb);
                Ok(())
            }
            StmtKind::For { init, condition, update, body } => {
                self.var_scopes.push(Scope::default());
                self.fn_scopes.push(HashMap::new());
                if let Some(init) = init {
                    match &**init {
                        ForInit::VariableDeclaration(decl) => self.gen_var_decl(decl)?,
                        ForInit::Expression(expr) => {
                            let mark = self.temps.len();
                            self.gen_expr(expr)?;
                            self.release_temps_from(mark, expr.span)?;
                        }
                    }
                }
                let cond_bb = self.append_block("for.cond");
                let body_bb = self.append_block("for.body");
                let update_bb = self.append_block("for.update");
                let end_bb = self.append_block("for.end");
                be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                self.builder.position_at_end(cond_bb);
                match condition {
                    Some(condition) => {
                        let mark = self.temps.len();
                        let cond = self.gen_expr(condition)?;
                        let cond = self.expect_int(&cond, condition.span)?;
                        self.release_temps_from(mark, condition.span)?;
                        be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                    }
                    None => {
                        be(self.builder.build_unconditional_branch(body_bb), stmt.span)?;
                    }
                }
                self.builder.position_at_end(body_bb);
                self.loop_stack.push(LoopCtx {
                    break_bb: end_bb,
                    continue_bb: update_bb,
                    var_depth: self.var_scopes.len(),
                    temp_mark: self.temp_marks.last().copied().unwrap_or(0),
                    is_switch: false,
                });
                let result = self.gen_stmt(body);
                self.loop_stack.pop();
                result?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(update_bb), stmt.span)?;
                }
                self.builder.position_at_end(update_bb);
                if let Some(update) = update {
                    let mark = self.temps.len();
                    self.gen_expr(update)?;
                    self.release_temps_from(mark, update.span)?;
                }
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                }
                self.builder.position_at_end(end_bb);
                if !self.terminated() {
                    let depth = self.var_scopes.len() - 1;
                    self.release_scopes_from(depth, stmt.span)?;
                }
                self.var_scopes.pop();
                self.fn_scopes.pop();
                Ok(())
            }
            StmtKind::ForEach { kind, head, iterable, body } => {
                self.gen_for_each(*kind, head, iterable, body, stmt.span)
            }
            StmtKind::Break(_) => self.gen_break(stmt.span),
            StmtKind::Continue(_) => self.gen_continue(stmt.span),
            StmtKind::ClassDeclaration(decl) => {
                if decl.type_params.is_empty() {
                    self.ensure_class_instance(&decl.name.name, &[], stmt.span)?;
                    self.gen_class_bodies(&decl.name.name, &[], stmt.span)
                } else {
                    unsupported(stmt.span, "nested generic classes")
                }
            }
            StmtKind::InterfaceDeclaration(_) | StmtKind::TypeAliasDeclaration(_) => Ok(()),
            StmtKind::Switch { discriminant, cases } => {
                self.gen_switch(discriminant, cases, stmt.span)
            }
            StmtKind::Throw(value) => self.gen_throw(value, stmt.span),
            StmtKind::Try { block, handler, finalizer } => {
                self.gen_try(block, handler.as_ref(), finalizer.as_deref(), stmt.span)
            }
        }
    }

    // ------------------------------------------------------------------
    // Exits and finally unwinding
    // ------------------------------------------------------------------

    /// Generate the finally blocks of the try statements an exit path
    /// crosses, innermost first, popping their runtime handlers as we
    /// go. `mode` selects which trys are crossed: all of them (return /
    /// throw) or only those entered inside the innermost loop (break /
    /// continue). Returns true if a finally body itself exited (the
    /// current block is terminated and the caller must stop).
    fn unwind_finallys(&mut self, all: bool, span: Span) -> GResult<bool> {
        let mut i = self.try_stack.len();
        while i > 0 {
            i -= 1;
            if self.try_stack[i].in_finally {
                continue;
            }
            if !all && self.try_stack[i].loop_depth != self.loop_stack.len() {
                continue;
            }
            if !self.try_stack[i].handler_gone {
                self.try_stack[i].handler_gone = true;
                self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
            }
            if let Some(finally) = self.try_stack[i].finally {
                self.try_stack[i].in_finally = true;
                let result = self.gen_block(finally);
                // The context may have been disturbed by nested function
                // generation only through save/restore, so index i is
                // still ours.
                if i < self.try_stack.len() {
                    self.try_stack[i].in_finally = false;
                }
                result?;
                if self.terminated() {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// `switch`: the discriminant is evaluated once and compared
    /// against each case test in source order; bodies then fall
    /// through in source order. `break` leaves the switch, `continue`
    /// reaches through to the enclosing loop.
    fn gen_switch(
        &mut self,
        discriminant: &'ast Expr,
        cases: &'ast [eris_parser::SwitchCase],
        span: Span,
    ) -> GResult<()> {
        let disc = self.gen_expr(discriminant)?;
        let disc_ty = disc.ty.clone();
        let slots = self.leaf_slots(&disc_ty, "switch.disc", span)?;
        self.store_result_slots(&slots, &disc_ty, disc, span)?;
        let end_bb = self.append_block("switch.end");
        let body_bbs: Vec<BasicBlock<'ctx>> =
            cases.iter().map(|_| self.append_block("switch.case")).collect();
        let check_bbs: Vec<Option<BasicBlock<'ctx>>> = cases
            .iter()
            .map(|c| c.test.as_ref().map(|_| self.append_block("switch.check")))
            .collect();
        let default_target = cases
            .iter()
            .position(|c| c.test.is_none())
            .map(|i| body_bbs[i])
            .unwrap_or(end_bb);
        let first_check = check_bbs.iter().flatten().next().copied().unwrap_or(default_target);
        be(self.builder.build_unconditional_branch(first_check), span)?;
        // Dispatch checks, in source order.
        let test_indices: Vec<usize> =
            cases.iter().enumerate().filter(|(_, c)| c.test.is_some()).map(|(i, _)| i).collect();
        for (order, &i) in test_indices.iter().enumerate() {
            let check_bb = check_bbs[i].unwrap();
            self.builder.position_at_end(check_bb);
            // Borrowed from the discriminant slots for the
            // comparison only (no retain, no temporary): the slots
            // own the reference for the whole switch.
            let disc_val = {
                let val = self.load_leaves(&disc_ty, &slots, span)?;
                TVal::plain(disc_ty.clone(), val)
            };
            let test = cases[i].test.as_ref().unwrap();
            let test_val = self.gen_expr(test)?;
            let disc_val = self.unwrap_literal_union(disc_val, &test_val.ty.clone(), span)?;
            let test_val = self.unwrap_literal_union(test_val, &disc_val.ty.clone(), span)?;
            let eq = self.values_equal(&disc_val, &test_val, span)?;
            let next = test_indices
                .get(order + 1)
                .map(|&j| check_bbs[j].unwrap())
                .unwrap_or(default_target);
            be(self.builder.build_conditional_branch(eq, body_bbs[i], next), span)?;
        }
        // Bodies, with one shared scope for the whole switch.
        self.var_scopes.push(Scope::default());
        self.fn_scopes.push(HashMap::new());
        let switch_depth = self.var_scopes.len() - 1;
        let continue_target = self
            .loop_stack
            .iter()
            .rev()
            .find(|l| !l.is_switch)
            .map(|l| (l.continue_bb, l.var_depth, l.temp_mark));
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: continue_target.map(|t| t.0).unwrap_or(end_bb),
            var_depth: switch_depth,
            temp_mark: self.temp_marks.last().copied().unwrap_or(0),
            is_switch: true,
        });
        let mut result: GResult<()> = Ok(());
        for (i, case) in cases.iter().enumerate() {
            self.builder.position_at_end(body_bbs[i]);
            for stmt in &case.body {
                if self.terminated() {
                    break;
                }
                if let Err(e) = self.gen_stmt(stmt) {
                    result = Err(e);
                    break;
                }
            }
            if result.is_err() {
                break;
            }
            if !self.terminated() {
                // Fall through to the next case body, or finish.
                match body_bbs.get(i + 1) {
                    Some(next) => {
                        be(self.builder.build_unconditional_branch(*next), span)?;
                    }
                    None => {
                        self.release_scopes_from(switch_depth, span)?;
                        be(self.builder.build_unconditional_branch(end_bb), span)?;
                    }
                }
            }
        }
        self.loop_stack.pop();
        self.var_scopes.pop();
        self.fn_scopes.pop();
        self.builder.position_at_end(end_bb);
        result
    }

    fn gen_return(&mut self, value: Option<&'ast Expr>, span: Span) -> GResult<()> {
        let ret_ty = self.ret_ty.clone();
        // Evaluate and convert the value first; it is consumed so the
        // cleanups below cannot release it.
        let value = match value {
            Some(expr) if ret_ty != Type::Void => {
                let v = self.gen_expr(expr)?;
                let v = self.convert(v, &ret_ty, span)?;
                self.consume_temp(&v);
                Some(v)
            }
            Some(expr) => {
                self.gen_expr(expr)?;
                None
            }
            None => None,
        };
        // Finally blocks of every enclosing try run before locals are
        // released (they may still read them).
        if self.unwind_finallys(true, span)? {
            return Ok(());
        }
        // Release remaining temporaries and all local variables.
        self.release_temps_from(0, span)?;
        self.release_scopes_from(0, span)?;
        // Emit the return. A value-returning function whose `return`
        // has no expression materialises a zero (the checker widened
        // the return type to include null in that case).
        let ret_leaves = self.leaf_types(&ret_ty).unwrap_or_default();
        match ret_leaves.len() {
            0 => {
                be(self.builder.build_return(None), span)?;
            }
            1 => {
                let leaf = match value {
                    Some(v) => Self::flatten(&v.val)[0],
                    None => Self::flatten(&self.zero_val(&ret_ty).val)[0],
                };
                be(self.builder.build_return(Some(&leaf)), span)?;
            }
            _ => {
                let outs = self.ret_out.clone().unwrap();
                match value {
                    Some(v) => self.store_leaves(&outs, &v.val, span)?,
                    None => {
                        let zero = self.zero_val(&ret_ty);
                        self.store_leaves(&outs, &zero.val, span)?;
                    }
                }
                be(self.builder.build_return(None), span)?;
            }
        }
        Ok(())
    }

    fn gen_break(&mut self, span: Span) -> GResult<()> {
        let Some(target) = self.loop_stack.last().map(|l| (l.break_bb, l.var_depth, l.temp_mark)) else {
            return err(span, "`break` outside of a loop");
        };
        if self.unwind_finallys(false, span)? {
            return Ok(());
        }
        self.release_temps_from(target.2, span)?;
        self.release_scopes_from(target.1, span)?;
        be(self.builder.build_unconditional_branch(target.0), span)?;
        Ok(())
    }

    fn gen_continue(&mut self, span: Span) -> GResult<()> {
        let Some(target) = self
            .loop_stack
            .iter()
            .rev()
            .find(|l| !l.is_switch)
            .map(|l| (l.continue_bb, l.var_depth, l.temp_mark))
        else {
            return err(span, "`continue` outside of a loop");
        };
        if self.unwind_finallys(false, span)? {
            return Ok(());
        }
        self.release_temps_from(target.2, span)?;
        self.release_scopes_from(target.1, span)?;
        be(self.builder.build_unconditional_branch(target.0), span)?;
        Ok(())
    }

    fn gen_throw(&mut self, value: &'ast Expr, span: Span) -> GResult<()> {
        let v = self.gen_expr(value)?;
        // Build the exception object (an Error; strings are wrapped).
        let obj = match &v.ty {
            Type::Error => {
                let obj = self.expect_heap(&v, span)?;
                self.consume_temp(&v);
                obj
            }
            t if is_stringy(t) => {
                let (ptr, len) = self.str_bytes(&v, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                self.call_runtime(
                    "eris_error_new",
                    Some(pt),
                    &[pt, i64t],
                    &[ptr.into(), len.into()],
                    span,
                )?
                .unwrap()
                .into_pointer_value()
            }
            other => return err(span, format!("cannot throw a value of type `{other}`")),
        };
        // Deliver the exception to the innermost try *body* we are
        // inside: that try's own runtime handler stays on the stack and
        // `eris_throw` will pop it and longjmp to it. Trys whose catch
        // or finally we are inside are propagated *past*: their handler
        // is popped and their finally runs first (unless we are already
        // inside it). Scopes and temporaries created inside the landing
        // try die here; scopes enclosing it stay alive for its catch.
        let mut i = self.try_stack.len();
        loop {
            if i == 0 {
                break;
            }
            i -= 1;
            let (in_catch, in_finally, handler_gone, finally, var_depth, temp_mark) = {
                let c = &self.try_stack[i];
                (c.in_catch, c.in_finally, c.handler_gone, c.finally, c.var_depth, c.temp_mark)
            };
            if in_catch || in_finally {
                if !handler_gone {
                    self.try_stack[i].handler_gone = true;
                    self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
                }
                if let Some(finally) = finally {
                    if !in_finally {
                        self.try_stack[i].in_finally = true;
                        let result = self.gen_block(finally);
                        if i < self.try_stack.len() {
                            self.try_stack[i].in_finally = false;
                        }
                        result?;
                        if self.terminated() {
                            // The finally itself exited (a return, a
                            // new throw, ...): it replaces this throw.
                            return Ok(());
                        }
                    }
                }
                continue;
            }
            // Landing try: clean up only what was created inside it.
            self.release_scopes_from(var_depth, span)?;
            self.release_temps_from(temp_mark, span)?;
            break;
        }
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let i32t: BasicTypeEnum<'ctx> = self.context.i32_type().into();
        let f = self.runtime_fn("eris_throw_at", None, &[pt, pt, i64t, pt, i64t, i32t]);
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = vec![obj.into()];
        args.extend(self.trace_args(span));
        be(self.builder.build_call(f, &args, ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // try / catch / finally (setjmp-based)
    // ------------------------------------------------------------------

    fn setjmp_fn(&mut self) -> FunctionValue<'ctx> {
        if let Some(f) = self.module.get_function("setjmp") {
            return f;
        }
        let ty = self
            .context
            .i32_type()
            .fn_type(&[self.ptr_type().into()], false);
        let f = self.module.add_function("setjmp", ty, None);
        let kind = Attribute::get_named_enum_kind_id("returns_twice");
        if kind != 0 {
            f.add_attribute(
                AttributeLoc::Function,
                self.context.create_enum_attribute(kind, 0),
            );
        }
        f
    }

    fn gen_try(
        &mut self,
        block: &'ast [Stmt],
        handler: Option<&'ast CatchClause>,
        finalizer: Option<&'ast [Stmt]>,
        span: Span,
    ) -> GResult<()> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        // Handler bookkeeping lives in entry-block slots: the exception
        // slot receives the thrown object from the runtime, and the
        // jmp_buf must outlive the setjmp call.
        let exc_slot = self.entry_alloca(pt, "try.exc", span)?;
        be(self.builder.build_store(exc_slot, self.ptr_type().const_null()), span)?;
        let buf = self.entry_alloca_bytes(256, "try.buf", span)?;
        self.call_runtime(
            "eris_exc_push",
            None,
            &[pt, pt],
            &[buf.into(), exc_slot.into()],
            span,
        )?;
        let setjmp = self.setjmp_fn();
        let call = be(self.builder.build_call(setjmp, &[buf.into()], "setjmp"), span)?;
        let landed = call
            .try_as_basic_value()
            .basic()
            .ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None, message: "setjmp returned no value".into(), span })?
            .into_int_value();
        let is_body = be(
            self.builder.build_int_compare(
                IntPredicate::EQ,
                landed,
                self.context.i32_type().const_zero(),
                "try.body?",
            ),
            span,
        )?;
        let body_bb = self.append_block("try.body");
        let landing_bb = self.append_block("try.landing");
        let after_bb = self.append_block("try.after");
        be(self.builder.build_conditional_branch(is_body, body_bb, landing_bb), span)?;

        self.try_stack.push(TryCtx {
            finally: finalizer,
            loop_depth: self.loop_stack.len(),
            var_depth: self.var_scopes.len(),
            temp_mark: self.temp_marks.last().copied().unwrap_or(0),
            handler_gone: false,
            in_finally: false,
            in_catch: false,
        });

        // ---- try body + normal exit ----
        self.builder.position_at_end(body_bb);
        self.gen_block(block)?;
        if !self.terminated() {
            // Pop our handler, run the finally (with this context marked
            // so its own exits don't re-run it), and fall through.
            let idx = self.try_stack.len() - 1;
            self.try_stack[idx].handler_gone = true;
            self.call_runtime("eris_exc_pop", None, &[], &[], span)?;
            if let Some(finally) = finalizer {
                self.try_stack[idx].in_finally = true;
                let r = self.gen_block(finally);
                if idx < self.try_stack.len() {
                    self.try_stack[idx].in_finally = false;
                }
                r?;
            }
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(after_bb), span)?;
            }
        }

        // ---- landing path: an exception arrived ----
        // The runtime has already popped our handler.
        if let Some(ctx) = self.try_stack.last_mut() {
            ctx.handler_gone = true;
        }
        self.builder.position_at_end(landing_bb);
        if let Some(catch) = handler {
            // Bind the exception object to the catch parameter (and to
            // an internal variable when there is no parameter, so the
            // object is released on every non-throw exit).
            self.var_scopes.push(Scope::default());
            let exc_obj = be(self.builder.build_load(self.ptr_type(), exc_slot, "exc"), span)?
                .into_pointer_value();
            let var = self.make_var_slots(&Type::Error, "exc", span, None)?;
            let value = TVal::plain(Type::Error, Val::Heap(exc_obj));
            self.store_raw(&var, &value, span)?;
            match &catch.param {
                Some(Pattern::Identifier(ident)) => {
                    self.var_scopes
                        .last_mut()
                        .unwrap()
                        .insert(ident.name.clone(), var);
                }
                Some(pattern) => {
                    self.var_scopes
                        .last_mut()
                        .unwrap()
                        .insert("\u{1}exc".to_string(), var.clone());
                    let loaded = self.load_var(&var, span)?;
                    self.bind_pattern_value(pattern, loaded, span)?;
                }
                None => {
                    self.var_scopes
                        .last_mut()
                        .unwrap()
                        .insert("\u{1}exc".to_string(), var);
                }
            }
            let idx = self.try_stack.len() - 1;
            self.try_stack[idx].in_catch = true;
            let catch_result = self.gen_block(&catch.body);
            if idx < self.try_stack.len() {
                self.try_stack[idx].in_catch = false;
            }
            catch_result?;
            let catch_done = !self.terminated();
            if catch_done {
                let depth = self.var_scopes.len() - 1;
                self.release_scopes_from(depth, span)?;
            }
            self.var_scopes.pop();
            if catch_done {
                if let Some(finally) = finalizer {
                    let idx = self.try_stack.len() - 1;
                    self.try_stack[idx].in_finally = true;
                    let r = self.gen_block(finally);
                    if idx < self.try_stack.len() {
                        self.try_stack[idx].in_finally = false;
                    }
                    r?;
                }
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(after_bb), span)?;
                }
            }
        } else {
            // No catch clause: run the finally, then propagate.
            if let Some(finally) = finalizer {
                let idx = self.try_stack.len() - 1;
                self.try_stack[idx].in_finally = true;
                let r = self.gen_block(finally);
                if idx < self.try_stack.len() {
                    self.try_stack[idx].in_finally = false;
                }
                r?;
            }
            if !self.terminated() {
                let exc_obj = be(self.builder.build_load(self.ptr_type(), exc_slot, "exc"), span)?
                    .into_pointer_value();
                let f = self.runtime_fn("eris_throw", None, &[pt]);
                be(self.builder.build_call(f, &[exc_obj.into()], ""), span)?;
                be(self.builder.build_unreachable(), span)?;
            }
        }

        self.try_stack.pop();
        self.builder.position_at_end(after_bb);
        Ok(())
    }

    // ------------------------------------------------------------------
    // for-of / for-in
    // ------------------------------------------------------------------

    fn gen_for_each(
        &mut self,
        kind: ForEachKind,
        head: &'ast ForEachHead,
        iterable: &'ast Expr,
        body: &'ast Stmt,
        span: Span,
    ) -> GResult<()> {
        let iter = self.gen_expr(iterable)?;
        match (kind, &iter.ty) {
            (ForEachKind::Of, Type::Array(elem)) => {
                let elem = (**elem).clone();
                let arr = self.expect_heap(&iter, span)?;
                self.gen_for_each_array(arr, elem, None, head, body, span)
            }
            (ForEachKind::In, Type::Array(_)) => {
                let arr = self.expect_heap(&iter, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                self.gen_for_each_index(len, head, body, span)
            }
            (ForEachKind::Of, t) if is_stringy(t) => {
                let (ptr, len) = self.str_bytes(&iter, span)?;
                self.gen_for_each_string(ptr, len, head, body, span)
            }
            (ForEachKind::In, t) if is_stringy(t) => {
                let (ptr, len) = self.str_bytes(&iter, span)?;
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
                let count = self
                    .call_runtime("eris_str_len_chars", Some(i64t), &[pt, i64t], &[ptr.into(), len.into()], span)?
                    .unwrap()
                    .into_int_value();
                self.gen_for_each_index(count, head, body, span)
            }
            (ForEachKind::Of, Type::Map(key_ty, val_ty)) => {
                let map = self.expect_heap(&iter, span)?;
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                self.gen_for_each_map(map, key_ty, Some(val_ty), false, head, body, span)
            }
            (ForEachKind::In, Type::Map(key_ty, _)) => {
                let map = self.expect_heap(&iter, span)?;
                let key_ty = (**key_ty).clone();
                self.gen_for_each_map(map, key_ty, None, true, head, body, span)
            }
            (ForEachKind::Of, Type::Set(elem_ty))
            | (ForEachKind::In, Type::Set(elem_ty)) => {
                let set = self.expect_heap(&iter, span)?;
                let elem_ty = (**elem_ty).clone();
                self.gen_for_each_map(set, elem_ty, None, false, head, body, span)
            }
            _ => unsupported(span, "`for-of`/`for-in` over this type"),
        }
    }

    /// Bind the loop variable for a for-each loop: either a fresh
    /// variable in a new scope (declaration head) or an existing
    /// variable (expression head). Returns (scope_pushed, target var).
    /// Returns (scope pushed, iteration variable, pattern to bind
    /// from the iteration variable each iteration). Destructuring
    /// heads bind through a hidden variable of the element type.
    fn for_each_target(
        &mut self,
        head: &'ast ForEachHead,
        elem_ty: &Type,
        span: Span,
    ) -> GResult<(bool, VarInfo<'ctx>, Option<&'ast Pattern>)> {
        match head {
            ForEachHead::Declaration { pattern, ty, .. } => {
                let declared = ty
                    .as_ref()
                    .map(|t| self.resolve_type(t))
                    .unwrap_or_else(|| elem_ty.clone());
                self.var_scopes.push(Scope::default());
                match pattern {
                    Pattern::Identifier(name) => {
                        let var = self.declare_var(&name.name, &declared, span)?;
                        self.var_scopes
                            .last_mut()
                            .unwrap()
                            .insert(name.name.clone(), var.clone());
                        Ok((true, var, None))
                    }
                    pattern => {
                        let var = self.declare_var("\u{1}foreach", &declared, span)?;
                        self.var_scopes
                            .last_mut()
                            .unwrap()
                            .insert("\u{1}foreach".to_string(), var.clone());
                        Ok((true, var, Some(pattern)))
                    }
                }
            }
            ForEachHead::Expression(target) => {
                if let ExprKind::Identifier(ident) = &target.kind {
                    if let Some(var) = self.lookup_var(&ident.name) {
                        return Ok((false, var, None));
                    }
                }
                unsupported(span, "this `for-of`/`for-in` loop head")
            }
        }
    }

    /// After storing an iteration value into the loop variable, bind
    /// a destructuring head's pattern from it.
    fn bind_loop_pattern(
        &mut self,
        pattern: Option<&'ast Pattern>,
        var: &VarInfo<'ctx>,
        span: Span,
    ) -> GResult<()> {
        if let Some(pattern) = pattern {
            let value = self.load_var(var, span)?;
            self.bind_pattern_value(pattern, value, span)?;
        }
        Ok(())
    }

    fn finish_for_each_scope(&mut self, pushed: bool, var: &VarInfo<'ctx>, span: Span) -> GResult<()> {
        if pushed {
            if !self.terminated() {
                self.release_var(var, span)?;
            }
            self.var_scopes.pop();
        }
        Ok(())
    }

    fn gen_for_each_array(
        &mut self,
        arr: PointerValue<'ctx>,
        elem_ty: Type,
        _unused: Option<()>,
        head: &'ast ForEachHead,
        body: &'ast Stmt,
        span: Span,
    ) -> GResult<()> {
        let i64t = self.context.i64_type();
        let (pushed, var, pattern) = self.for_each_target(head, &elem_ty, span)?;
        // Iteration state lives in a slot created here (executed once,
        // before the loop) rather than the entry block, so nested loops
        // never share it.
        let idx_slot = self.entry_alloca(i64t.into(), "foreach.idx", span)?;
        be(self.builder.build_store(idx_slot, i64t.const_zero()), span)?;
        let cond_bb = self.append_block("foreach.cond");
        let body_bb = self.append_block("foreach.body");
        let incr_bb = self.append_block("foreach.incr");
        let end_bb = self.append_block("foreach.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let idx = be(self.builder.build_load(i64t, idx_slot, "idx"), span)?.into_int_value();
        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
        let has = be(
            self.builder.build_int_compare(IntPredicate::SLT, idx, len, "foreach.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let elem_ptr = self.array_elem_ptr(arr, idx, &elem_ty, span)?;
        let elem = self.load_element(&elem_ty, elem_ptr, true, span)?;
        self.store_var(&var, elem, span)?;
        self.bind_loop_pattern(pattern, &var, span)?;
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: incr_bb,
            var_depth: self.var_scopes.len(),
            // Temps created so far include the iterable itself,
            // which must live for the whole loop: break/continue
            // release only what the body creates from here on.
            temp_mark: self.temps.len(),
            is_switch: false,
        });
        let result = self.gen_stmt(body);
        self.loop_stack.pop();
        result?;
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(incr_bb), span)?;
        }
        self.builder.position_at_end(incr_bb);
        let idx = be(self.builder.build_load(i64t, idx_slot, "idx"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(idx, i64t.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        self.finish_for_each_scope(pushed, &var, span)
    }

    fn gen_for_each_index(
        &mut self,
        count: IntValue<'ctx>,
        head: &'ast ForEachHead,
        body: &'ast Stmt,
        span: Span,
    ) -> GResult<()> {
        let i64t = self.context.i64_type();
        let (pushed, var, pattern) = self.for_each_target(head, &Type::Int64, span)?;
        let idx_slot = self.entry_alloca(i64t.into(), "forin.idx", span)?;
        be(self.builder.build_store(idx_slot, i64t.const_zero()), span)?;
        let cond_bb = self.append_block("forin.cond");
        let body_bb = self.append_block("forin.body");
        let incr_bb = self.append_block("forin.incr");
        let end_bb = self.append_block("forin.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let idx = be(self.builder.build_load(i64t, idx_slot, "idx"), span)?.into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::SLT, idx, count, "forin.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let value = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
        self.store_var(&var, value, span)?;
        self.bind_loop_pattern(pattern, &var, span)?;
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: incr_bb,
            var_depth: self.var_scopes.len(),
            // Temps created so far include the iterable itself,
            // which must live for the whole loop: break/continue
            // release only what the body creates from here on.
            temp_mark: self.temps.len(),
            is_switch: false,
        });
        let result = self.gen_stmt(body);
        self.loop_stack.pop();
        result?;
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(incr_bb), span)?;
        }
        self.builder.position_at_end(incr_bb);
        let idx = be(self.builder.build_load(i64t, idx_slot, "idx"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(idx, i64t.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        self.finish_for_each_scope(pushed, &var, span)
    }

    fn gen_for_each_string(
        &mut self,
        ptr: PointerValue<'ctx>,
        len: IntValue<'ctx>,
        head: &'ast ForEachHead,
        body: &'ast Stmt,
        span: Span,
    ) -> GResult<()> {
        let i64t = self.context.i64_type();
        let (pushed, var, pattern) = self.for_each_target(head, &Type::Char32, span)?;
        let pos_slot = self.entry_alloca(i64t.into(), "foreach.pos", span)?;
        be(self.builder.build_store(pos_slot, i64t.const_zero()), span)?;
        let cp_slot = self.entry_alloca(self.context.i32_type().into(), "foreach.cp", span)?;
        let next_slot = self.entry_alloca(i64t.into(), "foreach.next", span)?;
        let cond_bb = self.append_block("foreach.cond");
        let body_bb = self.append_block("foreach.body");
        let end_bb = self.append_block("foreach.end");
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(cond_bb);
        let pos = be(self.builder.build_load(i64t, pos_slot, "pos"), span)?.into_int_value();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64bt: BasicTypeEnum<'ctx> = i64t.into();
        let ok = self
            .call_runtime(
                "eris_str_char_iter",
                Some(self.context.i8_type().into()),
                &[pt, i64bt, i64bt, pt, pt],
                &[ptr.into(), len.into(), pos.into(), cp_slot.into(), next_slot.into()],
                span,
            )?
            .unwrap()
            .into_int_value();
        let has = be(
            self.builder.build_int_compare(IntPredicate::NE, ok, self.context.i8_type().const_zero(), "foreach.has"),
            span,
        )?;
        be(self.builder.build_conditional_branch(has, body_bb, end_bb), span)?;
        self.builder.position_at_end(body_bb);
        let cp = be(self.builder.build_load(self.context.i32_type(), cp_slot, "cp"), span)?.into_int_value();
        let value = TVal::plain(Type::Char32, Val::Scalar(cp.into()));
        self.store_var(&var, value, span)?;
        self.bind_loop_pattern(pattern, &var, span)?;
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: cond_bb,
            var_depth: self.var_scopes.len(),
            // Temps created so far include the iterable itself,
            // which must live for the whole loop: break/continue
            // release only what the body creates from here on.
            temp_mark: self.temps.len(),
            is_switch: false,
        });
        let result = self.gen_stmt(body);
        self.loop_stack.pop();
        result?;
        if !self.terminated() {
            let next = be(self.builder.build_load(i64t, next_slot, "next"), span)?.into_int_value();
            be(self.builder.build_store(pos_slot, next), span)?;
            be(self.builder.build_unconditional_branch(cond_bb), span)?;
        }
        self.builder.position_at_end(end_bb);
        self.finish_for_each_scope(pushed, &var, span)
    }

    // ------------------------------------------------------------------
    // Variable declarations
    // ------------------------------------------------------------------

    fn gen_var_decl(&mut self, decl: &'ast VariableDeclaration) -> GResult<()> {
        for declarator in &decl.declarations {
            self.gen_var_declarator(decl, declarator)?;
        }
        Ok(())
    }

    fn gen_var_declarator(
        &mut self,
        decl: &'ast VariableDeclaration,
        declarator: &'ast eris_parser::VariableDeclarator,
    ) -> GResult<()> {
        let ty = self.declared_var_type(decl, declarator)?;
        self.check_supported_type(&ty, declarator.span)?;
        match &declarator.pattern {
            Pattern::Identifier(ident) => {
                let var = self.declare_var(&ident.name, &ty, declarator.span)?;
                if let Some(init) = &declarator.init {
                    let value = self.gen_expr(init)?;
                    self.store_var(&var, value, declarator.span)?;
                }
                self.var_scopes
                    .last_mut()
                    .unwrap()
                    .insert(ident.name.clone(), var);
                Ok(())
            }
            pattern => {
                let value = match &declarator.init {
                    Some(init) => self.gen_expr(init)?,
                    None => self.zero_val(&ty),
                };
                let value = self.convert(value, &ty, declarator.span)?;
                self.bind_pattern_value(pattern, value, declarator.span)
            }
        }
    }

    /// Create a fresh variable (zero-initialised), boxed into a
    /// capture cell when the current function boxes it.
    fn declare_var(
        &mut self,
        name: &str,
        ty: &Type,
        span: Span,
    ) -> GResult<VarInfo<'ctx>> {
        if self.boxed_vars.contains(name) {
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let cell = self
                .call_runtime("eris_cell_new", Some(pt), &[], &[], span)?
                .unwrap()
                .into_pointer_value();
            return Ok(VarInfo::boxed(ty.clone(), cell));
        }
        let var = self.make_var_slots(ty, name, span, None)?;
        let zero = self.zero_val(ty);
        self.store_raw(&var, &zero, span)?;
        Ok(var)
    }

    /// Bind `value` (an owned temporary) to the variables of a
    /// destructuring pattern, declaring them in the current scope.
    fn bind_pattern_value(
        &mut self,
        pattern: &'ast Pattern,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        match pattern {
            Pattern::Identifier(ident) => {
                let var = self.declare_var(&ident.name, &value.ty, span)?;
                self.store_var(&var, value, span)?;
                self.var_scopes
                    .last_mut()
                    .unwrap()
                    .insert(ident.name.clone(), var);
                Ok(())
            }
            Pattern::Array(elements) => {
                let source_ty = value.ty.clone();
                match &source_ty {
                    Type::Array(elem) => {
                        let elem = (**elem).clone();
                        let arr = self.expect_heap(&value, span)?;
                        let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                        for (i, element) in elements.iter().enumerate() {
                            match element {
                                PatternElem::Hole => {}
                                PatternElem::Rest(inner) => {
                                    let rest = self.array_rest(arr, len, i as i64, &elem, span)?;
                                    self.bind_pattern_value(inner, rest, span)?;
                                }
                                PatternElem::Pattern { pattern, default } => {
                                    let idx = self
                                        .context
                                        .i64_type()
                                        .const_int(i as u64, false);
                                    let piece = if matches!(&elem, Type::Nullable(_)) {
                                        // Out-of-range reads null.
                                        let in_range = be(
                                            self.builder.build_int_compare(
                                                IntPredicate::SLT,
                                                idx,
                                                len,
                                                "destr.inrange",
                                            ),
                                            span,
                                        )?;
                                        let slots =
                                            self.leaf_slots(&elem, "destr", span)?;
                                        let some_bb = self.append_block("destr.some");
                                        let none_bb = self.append_block("destr.none");
                                        let end_bb = self.append_block("destr.end");
                                        be(
                                            self.builder
                                                .build_conditional_branch(in_range, some_bb, none_bb),
                                            span,
                                        )?;
                                        self.builder.position_at_end(some_bb);
                                        let elem_ptr =
                                            self.array_elem_ptr(arr, idx, &elem, span)?;
                                        let v = self
                                            .load_element(&elem, elem_ptr, true, span)?;
                                        self.store_leaves(&slots, &v.val, span)?;
                                        be(
                                            self.builder.build_unconditional_branch(end_bb),
                                            span,
                                        )?;
                                        self.builder.position_at_end(none_bb);
                                        let zero = self.zero_val(&elem);
                                        self.store_leaves(&slots, &zero.val, span)?;
                                        be(
                                            self.builder.build_unconditional_branch(end_bb),
                                            span,
                                        )?;
                                        self.builder.position_at_end(end_bb);
                                        self.load_result_slots(&slots, &elem, span)?
                                    } else {
                                        self.array_bounds_check(arr, idx, span)?;
                                        let elem_ptr =
                                            self.array_elem_ptr(arr, idx, &elem, span)?;
                                        let v = self
                                            .load_element(&elem, elem_ptr, true, span)?;
                                        self.reg_temp(v)
                                    };
                                    self.bind_pattern_piece(pattern, piece, default.as_ref(), span)?;
                                }
                            }
                        }
                    }
                    Type::Tuple(items) => {
                        let items = items.clone();
                        let obj = self.expect_heap(&value, span)?;
                        let key = self.layout_key_for(&source_ty, span)?;
                        let layout = self.layouts.get(&key).cloned().unwrap();
                        for (i, element) in elements.iter().enumerate() {
                            match element {
                                PatternElem::Hole => {}
                                PatternElem::Rest(inner) => {
                                    let rest_ty =
                                        Type::Tuple(items[i.min(items.len())..].to_vec());
                                    let rest_key = self.layout_key_for(&rest_ty, span)?;
                                    let rest_layout =
                                        self.layouts.get(&rest_key).cloned().unwrap();
                                    let rest_obj = self.struct_alloc(&rest_key, span)?;
                                    for (j, field) in rest_layout.fields.iter().enumerate() {
                                        let source_field = &layout.fields[i + j];
                                        let piece =
                                            self.load_field(obj, source_field, span)?;
                                        self.store_field(rest_obj, field, piece, span)?;
                                    }
                                    let rest = TVal::plain(rest_ty, Val::Heap(rest_obj));
                                    let rest = self.reg_temp(rest);
                                    self.bind_pattern_value(inner, rest, span)?;
                                }
                                PatternElem::Pattern { pattern, default } => {
                                    let field = &layout.fields[i];
                                    let piece = self.load_field(obj, field, span)?;
                                    self.bind_pattern_piece(pattern, piece, default.as_ref(), span)?;
                                }
                            }
                        }
                    }
                    _ => return err(span, format!("cannot destructure a value of type `{source_ty}`")),
                }
                // The source value's own reference ends here; the
                // pieces hold their own.
                self.consume_temp(&value);
                self.release_val(&value, span)
            }
            Pattern::Object(properties) => {
                let source_ty = value.ty.clone();
                let mut used: std::collections::HashSet<String> = Default::default();
                for property in properties {
                    match property {
                        PatternProp::Field { key, pattern, default, .. } => {
                            used.insert(key.clone());
                            let piece = self.load_named_field(&value, key, span)?;
                            self.bind_pattern_piece(pattern, piece, default.as_ref(), span)?;
                        }
                        PatternProp::Rest(ident) => {
                            let Type::Object(fields) = &source_ty else {
                                return unsupported(
                                    span,
                                    "object rest patterns on class/interface values",
                                );
                            };
                            let rest_fields: Vec<(String, Type)> = fields
                                .iter()
                                .filter(|(name, _)| !used.contains(name))
                                .cloned()
                                .collect();
                            let rest_ty = Type::object(rest_fields);
                            let source_obj = self.expect_heap(&value, span)?;
                            let source_key = self.layout_key_for(&source_ty, span)?;
                            let source_layout =
                                self.layouts.get(&source_key).cloned().unwrap();
                            let rest_key = self.layout_key_for(&rest_ty, span)?;
                            let rest_layout =
                                self.layouts.get(&rest_key).cloned().unwrap();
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
                            let rest = TVal::plain(rest_ty, Val::Heap(rest_obj));
                            let rest = self.reg_temp(rest);
                            let var = self.declare_var(&ident.name, &rest.ty, span)?;
                            self.store_var(&var, rest, span)?;
                            self.var_scopes
                                .last_mut()
                                .unwrap()
                                .insert(ident.name.clone(), var);
                        }
                    }
                }
                self.consume_temp(&value);
                self.release_val(&value, span)
            }
        }
    }

    /// Bind one destructured piece, applying its default when the
    /// piece is absent (a null nullable).
    fn bind_pattern_piece(
        &mut self,
        pattern: &'ast Pattern,
        piece: TVal<'ctx>,
        default: Option<&'ast Expr>,
        span: Span,
    ) -> GResult<()> {
        let Some(default) = default else {
            return self.bind_pattern_value(pattern, piece, span);
        };
        if !matches!(piece.ty, Type::Nullable(_)) {
            return self.bind_pattern_value(pattern, piece, span);
        }
        let inner_ty = unwrap_type(&piece.ty);
        let present = self.nullable_present(&piece, span)?;
        let slots = self.leaf_slots(&inner_ty, "destr.def", span)?;
        let some_bb = self.append_block("destr.def.some");
        let none_bb = self.append_block("destr.def.none");
        let end_bb = self.append_block("destr.def.end");
        be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
        self.builder.position_at_end(some_bb);
        let unwrapped = self.unwrap_nullable(piece.clone(), &inner_ty);
        self.store_leaves(&slots, &unwrapped.val, span)?;
        be(self.builder.build_unconditional_branch(end_bb), span)?;
        self.builder.position_at_end(none_bb);
        let fallback = self.gen_expr(default)?;
        let fallback = self.convert(fallback, &inner_ty, span)?;
        self.store_leaves(&slots, &fallback.val, span)?;
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(end_bb), span)?;
        }
        self.builder.position_at_end(end_bb);
        let value = self.load_result_slots(&slots, &inner_ty, span)?;
        self.bind_pattern_value(pattern, value, span)
    }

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
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "rest.buf", span)?;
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
        self.store_element(elem, buf, &piece, false, span)?;
        self.consume_temp(&piece);
        self.call_runtime("eris_array_push", None, &[pt, pt], &[out.into(), buf.into()], span)?;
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
    fn gen_expr(&mut self, expr: &'ast Expr) -> GResult<TVal<'ctx>> {
        match &expr.kind {
            ExprKind::Literal(lit) => self.gen_literal(lit, expr),
            ExprKind::Identifier(ident) => {
                if let Some(var) = self.lookup_var(&ident.name) {
                    let v = self.load_var(&var, expr.span)?;
                    let v = self.reg_temp(v);
                    let static_ty = self.expr_ty(expr);
                    return self.adjust_static(v, &static_ty, expr.span);
                }
                if let Some(info) = self.lookup_fn(&ident.name) {
                    return self.gen_fn_value(&info, expr.span);
                }
                err(expr.span, format!("unknown identifier `{}`", ident.name))
            }
            ExprKind::This => {
                let Some(var) = self.lookup_var("this") else {
                    return err(expr.span, "`this` is not available here".to_string());
                };
                let v = self.load_var(&var, expr.span)?;
                Ok(self.reg_temp(v))
            }
            ExprKind::Super => err(
                expr.span,
                "`super` is only meaningful as a call or member target".to_string(),
            ),
            ExprKind::Array(elements) => self.gen_array_literal(elements, expr),
            ExprKind::Object(properties) => self.gen_object_literal(properties, expr),
            ExprKind::Function(f) => self.gen_closure_value(f, expr),
            ExprKind::ArrowFunction { .. } => {
                let owned = Box::leak(Box::new(arrow_to_function(expr)));
                self.gen_closure_value(owned, expr)
            }
            ExprKind::Template { parts, expressions } => {
                let mut acc: Option<TVal<'ctx>> = None;
                for (i, part) in parts.iter().enumerate() {
                    let part_val = TVal::plain(
                        Type::String,
                        Val::Heap(self.string_literal(part)),
                    );
                    let part_val = self.reg_temp(part_val);
                    acc = Some(match acc {
                        None => part_val,
                        Some(prev) => self.str_concat(prev, part_val, expr.span)?,
                    });
                    if i < expressions.len() {
                        let value = self.gen_expr(&expressions[i])?;
                        let text = self.to_string_val(value, expr.span)?;
                        acc = Some(self.str_concat(acc.take().unwrap(), text, expr.span)?);
                    }
                }
                match acc {
                    Some(v) => Ok(v),
                    None => {
                        let v = TVal::plain(Type::String, Val::Heap(self.string_literal("")));
                        Ok(self.reg_temp(v))
                    }
                }
            }
            ExprKind::Unary { operator, argument } => self.gen_unary(*operator, argument, expr.span),
            ExprKind::Update { operator, argument, prefix } => {
                self.gen_update(*operator, argument, *prefix, expr.span)
            }
            ExprKind::Binary { operator, left, right } => {
                self.gen_binary(*operator, left, right, expr)
            }
            ExprKind::Logical { operator, left, right } => {
                self.gen_logical(*operator, left, right, expr)
            }
            ExprKind::Assignment { operator, target, value } => {
                self.gen_assignment(*operator, target, value, expr.span)
            }
            ExprKind::Conditional { condition: test, consequent, alternate } => {
                let mark = self.temps.len();
                let cond = self.gen_expr(test)?;
                let cond = self.expect_int(&cond, test.span)?;
                self.release_temps_from(mark, test.span)?;
                let result_ty = self.expr_ty(expr);
                let slots = self.leaf_slots(&result_ty, "cond", expr.span)?;
                let then_bb = self.append_block("cond.then");
                let else_bb = self.append_block("cond.else");
                let end_bb = self.append_block("cond.end");
                be(self.builder.build_conditional_branch(cond, then_bb, else_bb), expr.span)?;
                self.builder.position_at_end(then_bb);
                let mark = self.temps.len();
                let v = self.gen_expr(consequent)?;
                self.store_branch_result(&slots, &result_ty, v, mark, expr.span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
                }
                self.builder.position_at_end(else_bb);
                let mark = self.temps.len();
                let v = self.gen_expr(alternate)?;
                self.store_branch_result(&slots, &result_ty, v, mark, expr.span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
                }
                self.builder.position_at_end(end_bb);
                let v = self.load_result_slots_owned(&slots, &result_ty, expr.span)?;
                Ok(v)
            }
            ExprKind::Call { callee, type_args: _, arguments, optional } => {
                self.gen_call(callee, arguments, *optional, expr)
            }
            ExprKind::Member { object, property, optional } => {
                let v = self.gen_member(object, property, *optional, expr)?;
                let static_ty = self.expr_ty(expr);
                self.adjust_static(v, &static_ty, expr.span)
            }
            ExprKind::New { callee, type_args, arguments } => {
                self.gen_new(callee, type_args, arguments.as_deref(), expr)
            }
        }
    }

    fn gen_literal(&mut self, lit: &Literal, expr: &'ast Expr) -> GResult<TVal<'ctx>> {
        // NOTE: literals generate at their natural type; the consuming
        // construct converts to the context type the checker chose
        // (the span-keyed expr_types map is unreliable for literals,
        // which share their start offset with enclosing expressions).
        match lit {
            Literal::Int(raw) => {
                let value = parse_int_literal(raw);
                Ok(TVal::plain(
                    Type::Int64,
                    Val::Scalar(self.context.i64_type().const_int(value as u64, false).into()),
                ))
            }
            Literal::Float(raw) => {
                let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
                let value: f64 = cleaned.parse().unwrap_or(0.0);
                Ok(TVal::plain(
                    Type::Float64,
                    Val::Scalar(self.context.f64_type().const_float(value).into()),
                ))
            }
            Literal::String(raw) => {
                let v = TVal::plain(Type::String, Val::Heap(self.string_literal(raw)));
                Ok(self.reg_temp(v))
            }
            Literal::Bool(b) => Ok(TVal::plain(
                Type::Bool,
                Val::Scalar(self.context.bool_type().const_int(*b as u64, false).into()),
            )),
            Literal::Null => Ok(TVal::plain(
                Type::Null,
                Val::Scalar(self.context.i64_type().const_zero().into()),
            )),
        }
    }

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
            Type::Char32 => {
                let v = self.expect_scalar(&value, span)?.into_int_value();
                self.call_runtime("eris_char_to_string", Some(pt), &[self.context.i32_type().into()], &[v.into()], span)?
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
                return Ok(acc);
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

    fn gen_unary(&mut self, operator: UnaryOperator, argument: &'ast Expr, span: Span) -> GResult<TVal<'ctx>> {
        match operator {
            UnaryOperator::TypeOf => {
                let v = self.gen_expr(argument)?;
                let name = match &v.ty {
                    t if is_int(t) || matches!(t, Type::Float32 | Type::Float64) => "number",
                    Type::Bool => "boolean",
                    t if is_stringy(t) => "string",
                    Type::Null => "object",
                    Type::Array(_) | Type::Error => "object",
                    Type::Nullable(inner) => {
                        // Runtime-dependent: null -> "object", a present
                        // value -> the inner type's name.
                        let inner_ref: &Type = inner;
                        let inner_name = match inner_ref {
                            t if is_int(t) || matches!(t, Type::Float32 | Type::Float64) => "number",
                            Type::Bool => "boolean",
                            t if is_stringy(t) => "string",
                            _ => "object",
                        };
                        let present = self.nullable_present(&v, span)?;
                        let slots = self.leaf_slots(&Type::String, "typeof", span)?;
                        let some_bb = self.append_block("typeof.some");
                        let none_bb = self.append_block("typeof.none");
                        let end_bb = self.append_block("typeof.end");
                        be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                        self.builder.position_at_end(some_bb);
                        let s = self.string_literal(inner_name);
                        self.store_leaves(&slots, &Val::Heap(s), span)?;
                        be(self.builder.build_unconditional_branch(end_bb), span)?;
                        self.builder.position_at_end(none_bb);
                        let s = self.string_literal("object");
                        self.store_leaves(&slots, &Val::Heap(s), span)?;
                        be(self.builder.build_unconditional_branch(end_bb), span)?;
                        self.builder.position_at_end(end_bb);
                        let obj = be(self.builder.build_load(self.ptr_type(), slots[0], "typeof.out"), span)?
                            .into_pointer_value();
                        self.call_retain(obj, span)?;
                        let out = TVal::plain(Type::String, Val::Heap(obj));
                        return Ok(self.reg_temp(out));
                    }
                    _ => "undefined",
                };
                let out = TVal::plain(Type::String, Val::Heap(self.string_literal(name)));
                Ok(self.reg_temp(out))
            }
            UnaryOperator::Delete => unsupported(span, "`delete`"),
            UnaryOperator::Void => unsupported(span, "`void`"),
            UnaryOperator::Await => unsupported(span, "`await` (Phase 8)"),
            UnaryOperator::Not => {
                let v = self.gen_expr(argument)?;
                let b = self.expect_int(&v, span)?;
                let zero = b.get_type().const_zero();
                let r = be(self.builder.build_int_compare(IntPredicate::EQ, b, zero, "not"), span)?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(r.into())))
            }
            UnaryOperator::BitNot => {
                let v = self.gen_expr(argument)?;
                let x = self.expect_scalar(&v, span)?.into_int_value();
                let r = be(self.builder.build_not(x, "bitnot"), span)?;
                Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
            }
            UnaryOperator::Positive => {
                let v = self.gen_expr(argument)?;
                if !is_numeric(&v.ty) {
                    return err(span, "unary `+` needs a number");
                }
                Ok(v)
            }
            UnaryOperator::Negate => {
                let v = self.gen_expr(argument)?;
                match v.val.clone() {
                    Val::Scalar(BasicValueEnum::IntValue(x)) => {
                        let r = be(self.builder.build_int_neg(x, "neg"), span)?;
                        Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
                    }
                    Val::Scalar(BasicValueEnum::FloatValue(x)) => {
                        let r = be(self.builder.build_float_neg(x, "neg"), span)?;
                        Ok(TVal::plain(v.ty.clone(), Val::Scalar(r.into())))
                    }
                    _ => err(span, "unary `-` needs a number"),
                }
            }
        }
    }

    fn gen_update(
        &mut self,
        operator: UpdateOperator,
        argument: &'ast Expr,
        prefix: bool,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let delta = match operator {
            UpdateOperator::Increment => 1i64,
            UpdateOperator::Decrement => -1i64,
        };
        match &argument.kind {
            ExprKind::Identifier(ident) => {
                let Some(var) = self.lookup_var(&ident.name) else {
                    return err(span, format!("unknown identifier `{}`", ident.name));
                };
                let ty = var.ty.clone();
                let old = self.load_var(&var, span)?;
                let new = self.bumped(&old, delta, span)?;
                self.store_var(&var, new.clone(), span)?;
                Ok(if prefix { new } else { old })
            }
            ExprKind::Member { object, property, optional: false } => {
                if let MemberProperty::Computed(index_expr) = property {
                    let obj = self.gen_expr(object)?;
                    let Type::Array(elem) = obj.ty.clone() else {
                        return unsupported(span, "`++`/`--` on this target");
                    };
                    let arr = self.expect_heap(&obj, span)?;
                    let idx_v = self.gen_expr(index_expr)?;
                    let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                    let idx = self.to_i64(idx, &idx_v.ty, span)?;
                    self.array_bounds_check(arr, idx, span)?;
                    let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                    let old = self.load_element(&elem, elem_ptr, false, span)?;
                    let new = self.bumped(&old, delta, span)?;
                    self.store_element(&elem, elem_ptr, &new, false, span)?;
                    return Ok(if prefix { new } else { old });
                }
                if let MemberProperty::Identifier(name) = property {
                    let obj = self.gen_expr(object)?;
                    if matches!(obj.ty, Type::Object(_) | Type::Tuple(_) | Type::Named(..)) {
                        let old = self.load_named_field(&obj, &name.name, span)?;
                        let new = self.bumped(&old, delta, span)?;
                        self.store_named_field(&obj, &name.name, new.clone(), span)?;
                        return Ok(if prefix { new } else { old });
                    }
                }
                unsupported(span, "`++`/`--` on this target")
            }
            _ => err(span, "`++`/`--` needs an assignable target"),
        }
    }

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

    fn gen_array_literal(
        &mut self,
        elements: &'ast [ArrayElement],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        // A tuple literal when the checker typed the expression as a
        // tuple: a fixed heterogeneous shape struct.
        if let Type::Tuple(field_tys) = self.expr_ty(expr) {
            let mut fields: Vec<(String, TVal<'ctx>)> = Vec::new();
            for (i, element) in elements.iter().enumerate() {
                let ArrayElement::Expression(e) = element else {
                    return unsupported(span, "spread elements in a tuple literal");
                };
                let v = self.gen_expr(e)?;
                let v = self.convert(v, &field_tys[i], span)?;
                fields.push((i.to_string(), v));
            }
            let tuple_ty = Type::Tuple(field_tys);
            return self.build_shape(&tuple_ty, &fields, span);
        }
        // Element type: the checker's type for the whole literal when
        // available, else the type of the first element seen.
        let mut elem_ty: Option<Type> = match self.expr_ty(expr) {
            Type::Array(elem) => Some(*elem),
            _ => None,
        };
        let mut arr: Option<PointerValue<'ctx>> = None;
        for element in elements {
            match element {
                ArrayElement::Expression(e) => {
                    let v = self.gen_expr(e)?;
                    if elem_ty.is_none() {
                        elem_ty = Some(v.ty.clone());
                    }
                    let elem_ty = elem_ty.clone().unwrap();
                    if arr.is_none() {
                        arr = Some(self.new_array(&elem_ty, span)?);
                    }
                    self.array_push_value(arr.unwrap(), &elem_ty, &v, span)?;
                }
                ArrayElement::Spread(source) => {
                    let v = self.gen_expr(source)?;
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
                        // Element-wise copy with conversion.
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
    fn gen_member(
        &mut self,
        object: &'ast Expr,
        property: &'ast MemberProperty,
        optional: bool,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        // Static member access through a class name (the class name
        // is not a value): `Counter.count`, `Counter.bump` as a value.
        if let ExprKind::Identifier(ident) = &object.kind {
            if self.lookup_var(&ident.name).is_none()
                && self.lookup_fn(&ident.name).is_none()
                && self.class_decls.contains_key(&ident.name)
            {
                if let MemberProperty::Identifier(prop) = property {
                    let key = (ident.name.clone(), prop.name.clone());
                    if let Some(var) = self.static_fields.get(&key).cloned() {
                        let v = self.load_var(&var, span)?;
                        return Ok(self.reg_temp(v));
                    }
                    if let Some(info) = self.find_static_fn(&ident.name, &prop.name) {
                        return self.gen_fn_value(&info, span);
                    }
                }
                return unsupported(span, "this static member");
            }
        }
        // `Math.PI` / `Math.E` are plain constants.
        if let ExprKind::Identifier(ident) = &object.kind {
            if ident.name == "Math" && self.lookup_var("Math").is_none() {
                if let MemberProperty::Identifier(prop) = property {
                    let value = match prop.name.as_str() {
                        "PI" => Some(std::f64::consts::PI),
                        "E" => Some(std::f64::consts::E),
                        _ => None,
                    };
                    if let Some(value) = value {
                        let v = self.context.f64_type().const_float(value);
                        return Ok(TVal::plain(Type::Float64, Val::Scalar(v.into())));
                    }
                }
                return unsupported(span, "`Math` members other than calls and the PI/E constants");
            }
        }
        let obj = self.gen_expr(object)?;
        if optional {
            let Type::Nullable(inner) = obj.ty.clone() else {
                // Not actually nullable: plain access.
                return self.gen_member_on(obj, property, expr);
            };
            // The result of an optional chain is the member's type
            // wrapped in Nullable. It is derived from the value the
            // some-branch actually produces (result slots are entry
            // allocas and can be created here): the checker's
            // expr_ty for a member expression is unreliable, since
            // the member shares its span start with enclosing
            // expressions such as the `??` it feeds.
            let present = self.nullable_present(&obj, expr.span)?;
            let some_bb = self.append_block("opt.some");
            let none_bb = self.append_block("opt.none");
            let end_bb = self.append_block("opt.end");
            be(self.builder.build_conditional_branch(present, some_bb, none_bb), expr.span)?;
            self.builder.position_at_end(some_bb);
            let mark = self.temps.len();
            let unwrapped = self.unwrap_nullable(obj, &inner);
            let v = self.gen_member_on(unwrapped, property, expr)?;
            let result_ty = if matches!(v.ty, Type::Nullable(_)) {
                v.ty.clone()
            } else {
                Type::nullable(v.ty.clone())
            };
            let slots = self.leaf_slots(&result_ty, "opt", expr.span)?;
            self.store_branch_result(&slots, &result_ty, v, mark, expr.span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
            }
            self.builder.position_at_end(none_bb);
            let absent = self.zero_val(&result_ty);
            self.store_leaves(&slots, &absent.val, expr.span)?;
            be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
            self.builder.position_at_end(end_bb);
            let v = self.load_result_slots_owned(&slots, &result_ty, expr.span)?;
            return Ok(v);
        }
        self.gen_member_on(obj, property, expr)
    }

    fn gen_member_on(
        &mut self,
        obj: TVal<'ctx>,
        property: &'ast MemberProperty,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        match property {
            MemberProperty::Identifier(name) => match (&obj.ty, name.name.as_str()) {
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
                    if self.shape_has_field(&obj.ty, &name.name, span) {
                        self.load_named_field(&obj, &name.name, span)
                    } else {
                        self.gen_bound_method_value(obj, &name.name, span)
                    }
                }
                (Type::Union(_), _) => {
                    self.gen_union_member(&obj, &name.name, expr)
                }
                (Type::Nullable(_), _) => {
                    let Type::Nullable(inner) = &obj.ty else { unreachable!() };
                    let inner = (**inner).clone();
                    let unwrapped = self.unwrap_nullable(obj, &inner);
                    self.gen_member_on(unwrapped, property, expr)
                }
                _ => unsupported(span, &format!("property `.{}` as a value", name.name)),
            },
            MemberProperty::Computed(index) => {
                if let Type::Nullable(inner) = &obj.ty {
                    let inner = (**inner).clone();
                    let unwrapped = self.unwrap_nullable(obj, &inner);
                    return self.gen_member_on(unwrapped, property, expr);
                }
                if let Type::Tuple(_) = &obj.ty {
                    if let ExprKind::Literal(Literal::Int(raw)) = &index.kind {
                        let name = parse_int_literal(raw).to_string();
                        return self.load_named_field(&obj, &name, span);
                    }
                    return unsupported(span, "tuple indexes must be integer literals");
                }
                let idx = self.gen_expr(index)?;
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

    // ------------------------------------------------------------------
    // Method calls
    // ------------------------------------------------------------------

    /// If `callee` is a method call on a string/array value (or a
    /// builtin-object call like console.log), generate it.
    fn gen_method_call(
        &mut self,
        object: &'ast Expr,
        property: &'ast MemberProperty,
        arguments: &'ast [CallArgument],
        optional: bool,
        expr: &'ast Expr,
    ) -> GResult<Option<TVal<'ctx>>> {
        let span = expr.span;
        let MemberProperty::Identifier(method) = property else {
            return Ok(None);
        };
        let method = method.name.as_str();
        // Builtin objects first (their "receiver" is not a value).
        if let ExprKind::Identifier(ns) = &object.kind {
            match ns.name.as_str() {
                "console" => return Ok(Some(self.gen_console_call(method, arguments, span)?)),
                "Math" => return Ok(Some(self.gen_math_call(method, arguments, span)?)),
                "JSON" => return Ok(Some(self.gen_json_call(method, arguments, expr)?)),
                _ => {}
            }
        }
        // `super.method(...)`: static dispatch to the parent impl.
        if matches!(object.kind, ExprKind::Super) {
            return Ok(Some(self.gen_super_method_call(method, arguments, span)?));
        }
        // Static method call through a class name: `Counter.bump()`.
        if let ExprKind::Identifier(ns) = &object.kind {
            if self.lookup_var(&ns.name).is_none()
                && self.lookup_fn(&ns.name).is_none()
                && self.class_decls.contains_key(&ns.name)
            {
                if let Some(info) = self.find_static_fn(&ns.name, method) {
                    return Ok(Some(self.gen_plain_call(&info, arguments, span)?));
                }
                let key = (ns.name.clone(), method.to_string());
                if let Some(var) = self.static_fields.get(&key).cloned() {
                    let v = self.load_var(&var, span)?;
                    let v = self.reg_temp(v);
                    return Ok(Some(self.gen_closure_call(v, arguments, span)?));
                }
                return err(
                    span,
                    format!("class `{}` has no static method `{method}`", ns.name),
                );
            }
        }
        let obj = self.gen_expr(object)?;
        if optional {
            let Type::Nullable(inner) = obj.ty.clone() else {
                return self.dispatch_method(obj, method, arguments, expr).map(Some);
            };
            // The result type comes from the dispatched value (see
            // gen_member): an optional call yields the method's
            // return type wrapped in Nullable.
            let present = self.nullable_present(&obj, span)?;
            let some_bb = self.append_block("optcall.some");
            let none_bb = self.append_block("optcall.none");
            let end_bb = self.append_block("optcall.end");
            be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
            self.builder.position_at_end(some_bb);
            let mark = self.temps.len();
            let unwrapped = self.unwrap_nullable(obj, &inner);
            let v = self.dispatch_method(unwrapped, method, arguments, expr)?;
            let result_ty = if matches!(v.ty, Type::Nullable(_)) {
                v.ty.clone()
            } else {
                Type::nullable(v.ty.clone())
            };
            let slots = self.leaf_slots(&result_ty, "optcall", span)?;
            self.store_branch_result(&slots, &result_ty, v, mark, span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), span)?;
            }
            self.builder.position_at_end(none_bb);
            let absent = self.zero_val(&result_ty);
            self.store_leaves(&slots, &absent.val, span)?;
            be(self.builder.build_unconditional_branch(end_bb), span)?;
            self.builder.position_at_end(end_bb);
            let v = self.load_result_slots_owned(&slots, &result_ty, span)?;
            return Ok(Some(v));
        }
        self.dispatch_method(obj, method, arguments, expr).map(Some)
    }

    fn gen_args(&mut self, arguments: &'ast [CallArgument]) -> GResult<Vec<TVal<'ctx>>> {
        let mut out = Vec::new();
        for arg in arguments {
            match arg {
                CallArgument::Expression(e) => out.push(self.gen_expr(e)?),
                CallArgument::Spread(_) => return unsupported(arg_span(arg), "spread arguments"),
            }
        }
        Ok(out)
    }

    fn dispatch_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        match &obj.ty {
            t if is_stringy(t) => self.string_method(obj, method, arguments, expr),
            Type::Array(_) => self.array_method(obj, method, arguments, expr),
            Type::Nullable(inner) => {
                // Present-guarded by the checker (narrowing); if the
                // value is absent this is a runtime error.
                let present = self.nullable_present(&obj, span)?;
                self.panic_unless(present, |g| g.call_panic_msg("method call on null", span), span)?;
                let inner = (**inner).clone();
                let unwrapped = self.unwrap_nullable(obj, &inner);
                self.dispatch_method(unwrapped, method, arguments, expr)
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
                    let result = self.dispatch_method(piece, method, arguments, expr)?;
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
                let no_defaults: Vec<Option<&'ast Expr>> = vec![None; m.param_tys.len()];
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

    fn string_method(
        &mut self,
        obj: TVal<'ctx>,
        method: &str,
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let args = self.gen_args(arguments)?;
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
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let Type::Array(elem) = obj.ty.clone() else {
            return err(span, "internal: array method on a non-array");
        };
        let elem = *elem;
        let arr = self.expect_heap(&obj, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        match method {
            "push" => {
                let args = self.gen_args(arguments)?;
                let value = args.into_iter().next().ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                    message: "missing argument for `.push`".into(),
                    span,
                })?;
                let value = self.convert(value, &elem, span)?;
                let buf = self.entry_alloca_bytes(elem_layout(&elem).map(|(sz, _)| sz.max(1) as u32).unwrap_or(8), "push.buf", span)?;
                self.store_element(&elem, buf, &value, false, span)?;
                self.consume_temp(&value);
                self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            "pop" => {
                let (size, _) = elem_layout(&elem).unwrap_or((8, 0));
                let buf = self.entry_alloca_bytes(size.max(1) as u32, "pop.buf", span)?;
                // Zero the buffer so an absent result has defined
                // (zero) inner bits.
                let chunks = (size.max(1) + 7) / 8;
                for c in 0..chunks {
                    let p = self.gep_dyn(buf, self.context.i64_type().const_int((c * 8) as u64, false), span)?;
                    be(self.builder.build_store(p, i64t.const_zero()), span)?;
                }
                let got = self
                    .call_runtime("eris_array_pop", Some(self.context.i8_type().into()), &[pt, pt], &[arr.into(), buf.into()], span)?
                    .unwrap()
                    .into_int_value();
                let present = be(
                    self.builder.build_int_compare(IntPredicate::NE, got, self.context.i8_type().const_zero(), "pop.present"),
                    span,
                )?;
                // Ownership of the popped element transfers to the
                // result (no retain). Canonicalise the nullable shape.
                let inner = self.load_element(&elem, buf, false, span)?;
                let result_ty = Type::Nullable(Box::new(elem.clone()));
                let val = if is_heap_type(&elem) {
                    let p = self.expect_heap(&inner, span)?;
                    let chosen = be(
                        self.builder.build_select(present, p, self.ptr_type().const_null(), "pop.ptr"),
                        span,
                    )?
                    .into_pointer_value();
                    Val::Heap(chosen)
                } else {
                    Val::Nullable { present, inner: Box::new(inner.val) }
                };
                let v = TVal::plain(result_ty, val);
                Ok(self.reg_temp(v))
            }
            "at" => {
                let args = self.gen_args(arguments)?;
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
                // the two paths merge through result slots.
                let result_ty = Type::Nullable(Box::new(elem.clone()));
                let slots = self.leaf_slots(&result_ty, "at", span)?;
                let some_bb = self.append_block("at.some");
                let none_bb = self.append_block("at.none");
                let end_bb = self.append_block("at.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let elem_ptr = self.array_elem_ptr(arr, adjusted, &elem, span)?;
                let inner = self.load_element(&elem, elem_ptr, false, span)?;
                let wrapped = if is_heap_type(&elem) {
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
                let args = self.gen_args(arguments)?;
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
            "indexOf" | "includes" => self.array_search(&obj, &elem, method, arguments, expr),
            "map" | "filter" | "forEach" | "find" | "findIndex" | "some" | "every"
            | "reduce" | "sort" => {
                self.array_callback_method(obj, &elem, method, arguments, expr)
            }
            "join" => self.array_join(&obj, &elem, arguments, expr),
            "toString" => {
                // JS renders arrays comma-joined inside brackets in our
                // print helper; `toString` uses the same shape minus
                // brackets via join(",").
                self.array_join(&obj, &elem, arguments, expr)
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
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let elem = elem.clone();
        let arr = self.expect_heap(&obj, span)?;
        let arg_expr = |i: usize| -> GResult<&'ast Expr> {
            match arguments.get(i) {
                Some(CallArgument::Expression(e)) => Ok(e),
                _ => err(span, format!("missing argument for `.{method}`")),
            }
        };
        let i64ty = self.context.i64_type();
        match method {
            "map" => {
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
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
                let mapped = self.call_callback(cb, cb_expr, &[elem_val, idx_val], span)?;
                self.array_push_value(result, &cb_ret, &mapped, span)?;
                self.index_loop_step(&lp, span)?;
                let v = TVal::plain(Type::Array(Box::new(cb_ret)), Val::Heap(result));
                Ok(self.reg_temp(v))
            }
            "filter" => {
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
                let result = self.new_array(&elem, span)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "filter", None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, true, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let pred = self.call_callback(cb, cb_expr, &[elem_val.clone(), idx_val], span)?;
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
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "forEach", None, span)?;
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, false, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let result = self.call_callback(cb, cb_expr, &[elem_val, idx_val], span)?;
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
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
                let result_ty = Type::Nullable(Box::new(elem.clone()));
                let slots = self.leaf_slots(&result_ty, "find", span)?;
                let none_bb = self.append_block("find.none");
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                let lp = self.begin_index_loop(len, 0, "find", Some(none_bb), span)?;
                let mark = self.temps.len();
                let idx = self.loop_index(&lp, span)?;
                let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                let elem_val = self.load_element(&elem, elem_ptr, true, span)?;
                let idx_val = TVal::plain(Type::Int64, Val::Scalar(idx.into()));
                let pred = self.call_callback(cb, cb_expr, &[elem_val.clone(), idx_val], span)?;
                let hit = self.expect_scalar(&pred, span)?.into_int_value();
                let hit_bb = self.append_block("find.hit");
                let miss_bb = self.append_block("find.miss");
                be(self.builder.build_conditional_branch(hit, hit_bb, miss_bb), span)?;
                self.builder.position_at_end(hit_bb);
                let wrapped = self.wrap_nullable(elem_val.clone(), &result_ty);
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
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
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
                let pred = self.call_callback(cb, cb_expr, &[elem_val, idx_val], span)?;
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
                let cb_expr = arg_expr(0)?;
                let cb = self.gen_expr(cb_expr)?;
                let len = self.load_u64_at(arr, ARR_LEN_OFF, span)?;
                // The accumulator lives in a variable slot so the
                // store/load helpers handle its ownership.
                let (acc_var, start) = if arguments.len() > 1 {
                    let init = self.gen_expr(arg_expr(1)?)?;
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
                let next = self.call_callback(cb, cb_expr, &[acc, elem_val, idx_val], span)?;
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
        comparator: Option<(&TVal<'ctx>, &'ast Expr)>,
        elem: &Type,
        a: &TVal<'ctx>,
        b: &TVal<'ctx>,
        span: Span,
    ) -> GResult<IntValue<'ctx>> {
        let i64ty = self.context.i64_type();
        if let Some((cb, cb_expr)) = comparator {
            let r = self.call_callback(cb.clone(), cb_expr, &[a.clone(), b.clone()], span)?;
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
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let elem = elem.clone();
        let arr = self.expect_heap(&obj, span)?;
        let comparator = if arguments.is_empty() {
            None
        } else {
            let cb_expr = match arguments.first() {
                Some(CallArgument::Expression(e)) => e,
                _ => return err(span, "missing argument for `.sort`".to_string()),
            };
            let cb = self.gen_expr(cb_expr)?;
            Some((cb, cb_expr))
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
        Ok(obj)
    }

    fn array_search(
        &mut self,
        obj: &TVal<'ctx>,
        elem: &Type,
        method: &str,
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let args = self.gen_args(arguments)?;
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

    fn array_join(
        &mut self,
        obj: &TVal<'ctx>,
        elem: &Type,
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let args = self.gen_args(arguments)?;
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
        let acc = be(self.builder.build_load(self.ptr_type(), acc_slot, "acc"), span)?.into_pointer_value();
        let acc_val = TVal::plain(Type::String, Val::Heap(acc));
        let sep_val = TVal::plain(Type::StringView, Val::Str { ptr: sep_ptr, len: sep_len });
        let joined = self.str_concat(acc_val, sep_val, span)?;
        let joined_obj = self.expect_heap(&joined, span)?;
        self.consume_temp(&joined);
        be(self.builder.build_store(acc_slot, joined_obj), span)?;
        self.call_release(acc, span)?;
        be(self.builder.build_unconditional_branch(elem_bb), span)?;
        self.builder.position_at_end(elem_bb);
        let elem_ptr = self.array_elem_ptr(arr, pos, elem, span)?;
        let current = self.load_element(elem, elem_ptr, true, span)?;
        let current_borrow = current.clone();
        let text = self.to_string_val(current, span)?;
        let text_borrow = text.clone();
        let acc = be(self.builder.build_load(self.ptr_type(), acc_slot, "acc"), span)?.into_pointer_value();
        let acc_val = TVal::plain(Type::String, Val::Heap(acc));
        let joined = self.str_concat(acc_val, text, span)?;
        let joined_obj = self.expect_heap(&joined, span)?;
        self.consume_temp(&joined);
        be(self.builder.build_store(acc_slot, joined_obj), span)?;
        self.call_release(acc, span)?;
        // The element's text was only borrowed for the concatenation.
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

    fn gen_new(
        &mut self,
        callee: &'ast Expr,
        type_args: &[TypeExpr],
        arguments: Option<&'ast [CallArgument]>,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let ExprKind::Identifier(name) = &callee.kind else {
            return unsupported(span, "this `new` expression");
        };
        match name.name.as_str() {
            "Error" => {
                let args = match arguments {
                    Some(a) => self.gen_args(a)?,
                    None => Vec::new(),
                };
                let (ptr, len) = match args.into_iter().next() {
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
                    Some(ann) => self.resolve_type(ann),
                    None => match arguments {
                        Some([CallArgument::Expression(first), ..]) => match self.expr_ty(first) {
                            Type::Array(elem) => *elem,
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
                if let Some([CallArgument::Expression(src)]) = arguments {
                    let src_val = self.gen_expr(src)?;
                    if let Type::Array(src_elem) = src_val.ty.clone() {
                        if *src_elem != elem {
                            return err(
                                span,
                                format!(
                                    "internal: `new Array` source element type `{src_elem}` does not match `{elem}`"
                                ),
                            );
                        }
                        {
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
                        }
                    } else {
                        return err(span, "`new Array` expects an array argument".to_string());
                    }
                }
                Ok(v)
            }
            "Map" | "Set" => {
                let result_ty = self.expr_ty(expr);
                let args: &[CallArgument] = arguments.unwrap_or(&[]);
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
                        // element type must be exactly the entry tuple:
                        // striding over the source with a layout its
                        // elements do not have corrupts memory (the
                        // checker enforces this; keep the guard so a
                        // checker hole can never become a segfault).
                        if let [CallArgument::Expression(source)] = args {
                            let source = self.gen_expr(source)?;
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
                        // Optional iterable of values. A set is a map
                        // object, NOT an array: fill it element by
                        // element through `eris_set_add` (the array
                        // fill loop would write array headers over the
                        // map header and corrupt the heap).
                        if let [CallArgument::Expression(source)] = args {
                            let source = self.gen_expr(source)?;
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
                            // `eris_set_add` retains its own reference
                            // to heap elements; the load's reference
                            // ends here, inside the loop — frame-end
                            // cleanup would only run once.
                            self.release_val(&el, span)?;
                            let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
                            be(self.builder.build_store(idx_slot, next), span)?;
                            be(self.builder.build_unconditional_branch(cond_bb), span)?;
                            self.builder.position_at_end(end_bb);
                        }
                        Ok(value)
                    }
                    _ => err(span, format!("cannot infer the type arguments for `new {}`", name.name)),
                }
            }
            _ if self.class_decls.contains_key(&name.name) => {
                // The checker's type for this `new` expression is
                // trusted only when it names this class: an enclosing
                // expression starting at the same offset (a member
                // access on the result) overwrites the entry.
                let result_ty = match self.expr_ty(expr) {
                    Type::Named(n, a) if n == name.name => Type::Named(n, a),
                    _ if !type_args.is_empty() => Type::Named(
                        name.name.clone(),
                        type_args.iter().map(|t| self.resolve_type(t)).collect(),
                    ),
                    _ if self
                        .class_decls
                        .get(&name.name)
                        .map(|d| d.type_params.is_empty())
                        .unwrap_or(false) =>
                    {
                        Type::Named(name.name.clone(), Vec::new())
                    }
                    other => {
                        return err(span, format!("cannot infer the type arguments for `new {}` (checker recorded `{other}`)", name.name));
                    }
                };
                let Type::Named(class_name, class_args) = &result_ty else {
                    unreachable!()
                };
                let (class_name, class_args) = (class_name.clone(), class_args.clone());
                self.ensure_class_instance(&class_name, &class_args, span)?;
                let key = (class_name.clone(), args_key(&class_args));
                let new_fn = self.ctor_fns[&key];
                let sig = self.ctor_sigs.get(&key).cloned().unwrap();
                let empty: &[CallArgument] = &[];
                let call_args = self.gen_call_args(
                    &sig.param_tys,
                    &sig.param_defaults,
                    sig.rest,
                    arguments.unwrap_or(empty),
                    span,
                )?;
                self.frame_push(&format!("new {class_name}"), span)?;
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
            _ => unsupported(span, &format!("`new {}`", name.name)),
        }
    }
}

fn arg_span(arg: &CallArgument) -> Span {
    match arg {
        CallArgument::Expression(e) => e.span,
        CallArgument::Spread(e) => e.span,
    }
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
        left: &'ast Expr,
        right: &'ast Expr,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        // NOTE: the checker's expr_types entries are unreliable for any
        // expression that shares its start offset with an enclosing one,
        // so operand and result types here come from the generated
        // values themselves.
        use BinaryOperator::*;
        match operator {
            InstanceOf => return self.gen_instanceof(left, right, span),
            In => return unsupported(span, "`in`"),
            _ => {}
        }
        let l = self.gen_expr(left)?;
        let r = self.gen_expr(right)?;

        // String concatenation: a string plus any primitive.
        if operator == Add && (is_stringy(&l.ty) || is_stringy(&r.ty)) {
            let ls = self.to_string_val(l, left.span)?;
            let rs = self.to_string_val(r, right.span)?;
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
                let ok = be(self.builder.build_not(too_big, "shamt.ok"), span)?;
                self.panic_unless(ok, |g| g.call_panic_msg("shift amount too large", span), span)?;
                let ri = self.convert(r, &target, span)?;
                let ri = self.expect_int(&ri, span)?;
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
                let zero = self.int_type(&ty).const_zero();
                let is_zero = be(
                    self.builder.build_int_compare(IntPredicate::EQ, ri, zero, "div.zero"),
                    span,
                )?;
                let not_zero = be(self.builder.build_not(is_zero, "div.nz"), span)?;
                self.panic_unless(not_zero, |g| g.call_panic("eris_panic_div_zero", span), span)?;
                if signed {
                    // MIN / -1 overflows (and traps in hardware).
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
                    let ok = be(self.builder.build_not(both, "div.ok"), span)?;
                    self.panic_unless(ok, |g| g.call_panic("eris_panic_overflow", span), span)?;
                }
                if operator == Divide {
                    if signed {
                        be(self.builder.build_int_signed_div(li, ri, "sdiv"), span)?
                    } else {
                        be(self.builder.build_int_unsigned_div(li, ri, "udiv"), span)?
                    }
                } else if signed {
                    be(self.builder.build_int_signed_rem(li, ri, "srem"), span)?
                } else {
                    be(self.builder.build_int_unsigned_rem(li, ri, "urem"), span)?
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

    fn gen_logical(
        &mut self,
        operator: LogicalOperator,
        left: &'ast Expr,
        right: &'ast Expr,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        match operator {
            LogicalOperator::NullishCoalescing => {
                let l = self.gen_expr(left)?;
                let Type::Nullable(inner) = l.ty.clone() else {
                    return err(span, "`??` needs a nullable value on its left");
                };
                let mut result_ty = self.expr_ty(expr);
                if result_ty == Type::Never {
                    result_ty = join_types(&inner, &self.expr_ty(right))
                        .unwrap_or_else(|| (*inner).clone());
                }
                let present = self.nullable_present(&l, span)?;
                let slots = self.leaf_slots(&result_ty, "nullish", span)?;
                let some_bb = self.append_block("nullish.some");
                let none_bb = self.append_block("nullish.none");
                let end_bb = self.append_block("nullish.end");
                be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
                self.builder.position_at_end(some_bb);
                let mark = self.temps.len();
                let unwrapped = self.unwrap_nullable(l, &inner);
                self.store_branch_result(&slots, &result_ty, unwrapped, mark, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(none_bb);
                let mark = self.temps.len();
                let r = self.gen_expr(right)?;
                self.store_branch_result(&slots, &result_ty, r, mark, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                self.load_result_slots_owned(&slots, &result_ty, span)
            }
            LogicalOperator::And | LogicalOperator::Or => {
                let is_and = operator == LogicalOperator::And;
                let slot = self.entry_alloca(self.context.bool_type().into(), "logic", span)?;
                let l = self.gen_expr(left)?;
                let li = self.expect_int(&l, span)?;
                be(self.builder.build_store(slot, li), span)?;
                let rhs_bb = self.append_block("logic.rhs");
                let end_bb = self.append_block("logic.end");
                if is_and {
                    be(self.builder.build_conditional_branch(li, rhs_bb, end_bb), span)?;
                } else {
                    be(self.builder.build_conditional_branch(li, end_bb, rhs_bb), span)?;
                }
                self.builder.position_at_end(rhs_bb);
                // Temps created by the right-hand side live in this
                // block, which does not dominate the merge block —
                // release them here, before branching out (the same
                // discipline the `??` arm uses per branch). Releasing
                // them in the merge block produced LLVM that failed
                // verification ("instruction does not dominate all
                // uses") whenever the RHS built a heap temporary,
                // e.g. `n > 0 && s.charAt(i) === "/"`.
                let mark = self.temps.len();
                let r = self.gen_expr(right)?;
                let ri = self.expect_int(&r, span)?;
                be(self.builder.build_store(slot, ri), span)?;
                if !self.terminated() {
                    self.release_temps_from(mark, span)?;
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                let v = be(self.builder.build_load(self.context.bool_type(), slot, "logic.val"), span)?;
                Ok(TVal::plain(Type::Bool, Val::Scalar(v)))
            }
        }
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
                let ok = be(self.builder.build_not(too_big, "shamt.ok"), span)?;
                self.panic_unless(ok, |g| g.call_panic_msg("shift amount too large", span), span)?;
                let ri2 = self.convert(v, target_ty, span)?;
                let ri2 = self.expect_int(&ri2, span)?;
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

    fn gen_assignment(
        &mut self,
        operator: AssignmentOperator,
        target: &'ast Expr,
        value: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use AssignmentOperator::*;
        match &target.kind {
            ExprKind::Identifier(ident) => {
                let Some(var) = self.lookup_var(&ident.name) else {
                    return err(span, format!("unknown variable `{}`", ident.name));
                };
                match operator {
                    Assign => {
                        let v = self.gen_expr(value)?;
                        self.store_var(&var, v, span)?;
                        let result = self.load_var(&var, span)?;
                        Ok(self.reg_temp(result))
                    }
                    LogicalAndAssign | LogicalOrAssign => {
                        let current = self.load_var(&var, span)?;
                        let cur = self.expect_int(&current, span)?;
                        let eval_bb = self.append_block("lassign.eval");
                        let end_bb = self.append_block("lassign.end");
                        if operator == LogicalAndAssign {
                            be(self.builder.build_conditional_branch(cur, eval_bb, end_bb), span)?;
                        } else {
                            be(self.builder.build_conditional_branch(cur, end_bb, eval_bb), span)?;
                        }
                        self.builder.position_at_end(eval_bb);
                        let v = self.gen_expr(value)?;
                        self.store_var(&var, v, span)?;
                        if !self.terminated() {
                            be(self.builder.build_unconditional_branch(end_bb), span)?;
                        }
                        self.builder.position_at_end(end_bb);
                        let result = self.load_var(&var, span)?;
                        Ok(self.reg_temp(result))
                    }
                    NullishAssign => {
                        let current = self.load_var(&var, span)?;
                        let present = self.nullable_present(&current, span)?;
                        // The variable keeps its own reference; drop
                        // the load's (consuming the temp entry so the
                        // frame end does not release it a second time).
                        self.consume_temp(&current);
                        self.release_val(&current, span)?;
                        let eval_bb = self.append_block("nassign.eval");
                        let end_bb = self.append_block("nassign.end");
                        be(self.builder.build_conditional_branch(present, end_bb, eval_bb), span)?;
                        self.builder.position_at_end(eval_bb);
                        let v = self.gen_expr(value)?;
                        self.store_var(&var, v, span)?;
                        if !self.terminated() {
                            be(self.builder.build_unconditional_branch(end_bb), span)?;
                        }
                        self.builder.position_at_end(end_bb);
                        let result = self.load_var(&var, span)?;
                        Ok(self.reg_temp(result))
                    }
                    AddAssign if is_stringy(&var.ty) => {
                        let cur = self.load_var(&var, span)?;
                        let v = self.gen_expr(value)?;
                        let vs = self.to_string_val(v, value.span)?;
                        let joined = self.str_concat(cur.clone(), vs, span)?;
                        self.store_var(&var, joined, span)?;
                        self.consume_temp(&cur);
                        self.release_val(&cur, span)?;
                        let result = self.load_var(&var, span)?;
                        Ok(self.reg_temp(result))
                    }
                    _ => {
                        let cur = self.load_var(&var, span)?;
                        let v = self.gen_expr(value)?;
                        let result = self.compound_apply(operator, cur.clone(), v, &var.ty.clone(), span)?;
                        self.store_var(&var, result, span)?;
                        self.consume_temp(&cur);
                        self.release_val(&cur, span)?;
                        let result = self.load_var(&var, span)?;
                        Ok(self.reg_temp(result))
                    }
                }
            }
            ExprKind::Member { object, property, optional: false } => {
                self.gen_member_assignment(operator, object, property, value, span)
            }
            _ => unsupported(span, "assignment to this target"),
        }
    }

    fn gen_member_assignment(
        &mut self,
        operator: AssignmentOperator,
        object: &'ast Expr,
        property: &'ast MemberProperty,
        value: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use AssignmentOperator::*;
        match property {
            MemberProperty::Computed(index) => {
                let obj = self.gen_expr(object)?;
                match obj.ty.clone() {
                    Type::Array(elem) => {
                        let arr = self.expect_heap(&obj, span)?;
                        let idx_v = self.gen_expr(index)?;
                        let idx = self.expect_scalar(&idx_v, span)?.into_int_value();
                        let idx = self.to_i64(idx, &idx_v.ty, span)?;
                        self.array_bounds_check(arr, idx, span)?;
                        let elem_ptr = self.array_elem_ptr(arr, idx, &elem, span)?;
                        match operator {
                            Assign => {
                                let v = self.gen_expr(value)?;
                                let v = self.convert(v, &elem, span)?;
                                self.store_element(&elem, elem_ptr, &v, true, span)?;
                                self.consume_temp(&v);
                                let result = self.load_element(&elem, elem_ptr, true, span)?;
                                Ok(self.reg_temp(result))
                            }
                            AddAssign if is_stringy(&elem) => {
                                let old = self.load_element(&elem, elem_ptr, true, span)?;
                                let v = self.gen_expr(value)?;
                                let vs = self.to_string_val(v, value.span)?;
                                let joined = self.str_concat(old.clone(), vs, span)?;
                                self.store_element(&elem, elem_ptr, &joined, true, span)?;
                                self.consume_temp(&joined);
                                self.release_val(&old, span)?;
                                let result = self.load_element(&elem, elem_ptr, true, span)?;
                                Ok(self.reg_temp(result))
                            }
                            _ => {
                                let old = self.load_element(&elem, elem_ptr, true, span)?;
                                let v = self.gen_expr(value)?;
                                let result = self.compound_apply(operator, old.clone(), v, &elem, span)?;
                                self.store_element(&elem, elem_ptr, &result, true, span)?;
                                self.consume_temp(&result);
                                self.release_val(&old, span)?;
                                let result = self.load_element(&elem, elem_ptr, true, span)?;
                                Ok(self.reg_temp(result))
                            }
                        }
                    }
                    t if is_stringy(&t) => unsupported(span, "string index assignment"),
                    _ => unsupported(span, "index assignment on this type"),
                }
            }
            MemberProperty::Identifier(name) if name.name == "message" => {
                let obj = self.gen_expr(object)?;
                if obj.ty != Type::Error {
                    return unsupported(span, "assignment to this property");
                }
                let err_obj = self.expect_heap(&obj, span)?;
                match operator {
                    Assign => {
                        let v = self.gen_expr(value)?;
                        let v = self.convert(v, &Type::String, span)?;
                        let new_msg = self.expect_heap(&v, span)?;
                        let old_msg = self.load_ptr_at(err_obj, ERR_MSG_OFF, span)?;
                        self.store_ptr_at(err_obj, ERR_MSG_OFF, new_msg, span)?;
                        self.consume_temp(&v);
                        self.call_release(old_msg, span)?;
                        // The expression result borrows the stored
                        // reference: give it its own retain so the
                        // frame-end temp release balances out.
                        self.call_retain(new_msg, span)?;
                        let result = TVal::plain(Type::String, Val::Heap(new_msg));
                        Ok(self.reg_temp(result))
                    }
                    _ => unsupported(span, "compound assignment to `.message`"),
                }
            }
            MemberProperty::Identifier(name) => {
                self.gen_named_assignment(operator, object, name, value, span)
            }
        }
    }

    // ------------------------------------------------------------------
    // Calls
    // ------------------------------------------------------------------

    fn gen_call(
        &mut self,
        callee: &'ast Expr,
        arguments: &'ast [CallArgument],
        optional: bool,
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        if let ExprKind::Member { object, property, optional: member_optional } = &callee.kind {
            if let Some(v) = self.gen_method_call(object, property, arguments, optional || *member_optional, expr)? {
                return Ok(v);
            }
            return unsupported(span, "calls through members");
        }
        if matches!(callee.kind, ExprKind::Super) {
            return err(
                span,
                "`super(...)` is only valid as the first statement of a derived                  class constructor"
                    .to_string(),
            );
        }
        // Generic function calls monomorphise on demand.
        if let Some((def_span, type_args)) = self.generic_calls.get(&expr.span.start).cloned() {
            return self.gen_generic_call(def_span, &type_args, arguments, span);
        }
        let ExprKind::Identifier(ident) = &callee.kind else {
            let v = self.gen_expr(callee)?;
            if matches!(v.ty, Type::Function(..)) {
                return self.gen_closure_call(v, arguments, span);
            }
            return unsupported(span, "calls through values");
        };
        if let Some(var) = self.lookup_var(&ident.name) {
            let v = self.load_var(&var, span)?;
            let v = self.reg_temp(v);
            if matches!(v.ty, Type::Function(..)) {
                return self.gen_closure_call(v, arguments, span);
            }
            return err(span, format!("`{}` is not a function", ident.name));
        }
        // Checker builtins with no declared signature (Phase 7).
        if ident.name == "parseInt" || ident.name == "parseFloat" {
            return self.gen_parse_call(&ident.name, arguments, span);
        }
        let Some(info) = self.lookup_fn(&ident.name) else {
            return err(span, format!("unknown function `{}` in codegen", ident.name));
        };
        self.gen_plain_call(&info, arguments, span)
    }

    fn gen_console_call(
        &mut self,
        method: &str,
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let to_stderr = matches!(method, "error" | "warn");
        if !matches!(method, "log" | "error" | "warn") {
            return unsupported(span, &format!("`console.{method}`"));
        }
        let i8t: BasicTypeEnum<'ctx> = self.context.i8_type().into();
        self.call_runtime(
            "eris_print_set_stream",
            None,
            &[i8t],
            &[self.context.i8_type().const_int(to_stderr as u64, false).into()],
            span,
        )?;
        for (i, arg) in arguments.iter().enumerate() {
            let expr = match arg {
                CallArgument::Expression(e) => e,
                CallArgument::Spread(_) => return unsupported(span, "spread call arguments"),
            };
            if i > 0 {
                self.call_runtime("eris_print_space", None, &[], &[], span)?;
            }
            let value = self.gen_expr(expr)?;
            self.print_value(value, span)?;
        }
        self.call_runtime("eris_print_newline", None, &[], &[], span)?;
        Ok(TVal::plain(Type::Void, Val::None))
    }

    /// Convert a numeric value to f64 (for `Math.*` arguments).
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
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
        let mut args: Vec<FloatValue<'ctx>> = Vec::new();
        for arg in arguments {
            let CallArgument::Expression(e) = arg else {
                return unsupported(span, "spread arguments to `Math`");
            };
            let v = self.gen_expr(e)?;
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

    /// The global `parseInt` / `parseFloat` (checker-builtin): JS
    /// prefix parsing, `null` when there is no valid prefix. The
    /// runtime writes through an out slot and reports presence.
    fn gen_parse_call(
        &mut self,
        name: &str,
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        if arguments.len() != 1 {
            return err(span, format!("`{name}` takes exactly one argument"));
        }
        let CallArgument::Expression(arg_expr) = &arguments[0] else {
            return unsupported(span, "spread arguments");
        };
        let text = self.gen_expr(arg_expr)?;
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
        arguments: &'ast [CallArgument],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        match method {
            "parse" => {
                let ExprKind::Call { type_args, .. } = &expr.kind else {
                    return err(span, "internal: `JSON.parse` without a call node");
                };
                if type_args.len() != 1 || arguments.len() != 1 {
                    return err(span, "`JSON.parse<T>` takes one type argument and one string argument");
                }
                let target = self.resolve_type(&type_args[0]);
                self.check_supported_type(&target, span)?;
                let CallArgument::Expression(text_expr) = &arguments[0] else {
                    return unsupported(span, "spread arguments to `JSON.parse`");
                };
                let text = self.gen_expr(text_expr)?;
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
                let CallArgument::Expression(value_expr) = &arguments[0] else {
                    return unsupported(span, "spread arguments to `JSON.stringify`");
                };
                let value = self.gen_expr(value_expr)?;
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
        let entries: Vec<MethodEntry<'ast>> = self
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
            .map(|p| p.name.clone())
            .zip(args.iter().cloned())
            .collect();
        for member in &decl.members {
            match member {
                ClassMember::Method { function, is_static: true } => {
                    let Some(mname) = function.name.as_ref().map(|n| n.name.clone()) else {
                        continue;
                    };
                    let skey = (name.to_string(), key.1.clone(), mname.clone());
                    if self.static_fns.contains_key(&skey) {
                        continue;
                    }
                    let (param_names, param_tys, param_defaults, rest, ret) =
                        self.signature_of(function, &subst, span)?;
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
                ClassMember::Field { name: fname, ty, init, is_static: true, .. } => {
                    let fkey = (name.to_string(), fname.name.clone());
                    if self.static_fields.contains_key(&fkey) {
                        continue;
                    }
                    let field_ty = match ty {
                        Some(annotation) => {
                            resolve_type_expr_as(annotation, &self.aliases, &subst)
                        }
                        None => match init {
                            Some(init) => self.literal_type(init).unwrap_or(Type::Never),
                            None => Type::Never,
                        },
                    };
                    let gname = format!("eris_sf_{}_{}", name, fname.name);
                    let var = self.make_var_slots(&field_ty, &fname.name, span, Some(&gname))?;
                    self.static_fields.insert(fkey, var);
                }
                _ => {}
            }
        }
        // Method table global: the implementation function for each
        // slot of this instantiation.
        let mut table_values: Vec<PointerValue<'ctx>> = Vec::new();
        let methods = self.class_methods.get(&key).cloned().unwrap_or_default();
        for (_, func) in &layout.method_slots {
            let mname = func
                .name
                .as_ref()
                .map(|n| n.name.clone())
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
        entry: &MethodEntry<'ast>,
    ) -> GResult<MethodInfo<'ctx, 'ast>> {
        let mname = entry.function.name.as_ref().map(|n| n.name.clone()).unwrap_or_default();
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
        self.ensure_class_instance(name, args, span)?;
        self.gen_ctor_new(name, args, span)?;
        self.gen_ctor_init(name, args, span)?;
        // Method bodies: every dispatch entry whose implementation
        // belongs to some class in the hierarchy gets generated with
        // its declaring class's substitution.
        let entries: Vec<MethodEntry<'ast>> = self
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
            .map(|p| p.name.clone())
            .zip(args.iter().cloned())
            .collect();
        for member in &decl.members {
            if let ClassMember::Method { function, is_static: true } = member {
                let Some(mname) = function.name.as_ref().map(|n| n.name.clone()) else {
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
                self.gen_body(
                    function,
                    &info,
                    BodyPrefix::None,
                    subst.clone(),
                    Some((name.to_string(), args.to_vec())),
                )?;
            }
        }
        self.drain_closures()
    }

    /// Generate one method implementation body (once).
    fn gen_method_impl(&mut self, entry: &MethodEntry<'ast>, span: Span) -> GResult<()> {
        let mname = entry.function.name.as_ref().map(|n| n.name.clone()).unwrap_or_default();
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
            .map(|p| p.name.clone())
            .zip(entry.declaring_args.iter().cloned())
            .collect();
        let this_ty = Type::Named(entry.declaring.clone(), entry.declaring_args.clone());
        self.gen_method_body(
            entry.function,
            &info.info,
            &this_ty,
            subst,
            (entry.declaring.clone(), entry.declaring_args.clone()),
        )?;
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

    /// The initializer body: parent initialization, then field
    /// initializers in declaration order, then the constructor body
    /// (without its `super(...)` statement).
    fn gen_ctor_init(&mut self, name: &str, args: &[Type], span: Span) -> GResult<()> {
        let key = (name.to_string(), args_key(args));
        let init_fn = self.ctor_inits[&key];
        let decl = self.class_decls[name];
        let ctor_sig = self.ctor_sigs.get(&key).cloned().unwrap();
        let subst: HashMap<String, Type> = decl
            .type_params
            .iter()
            .map(|p| p.name.clone())
            .zip(args.iter().cloned())
            .collect();
        // Save/restore generation state (like gen_body).
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_fn_name = self.current_fn_name.clone();
        let saved_ret = std::mem::replace(&mut self.ret_ty, Type::Void);
        let saved_out = self.ret_out.take();
        let saved_vars = std::mem::take(&mut self.var_scopes);
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let saved_trys = std::mem::take(&mut self.try_stack);
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_marks = std::mem::take(&mut self.temp_marks);
        let saved_subst = std::mem::replace(&mut self.type_subst, subst.clone());
        let saved_class = std::mem::replace(
            &mut self.current_class,
            Some((name.to_string(), args.to_vec())),
        );
        // Boxed analysis over the constructor body and field inits.
        let mut boxed = std::collections::HashSet::new();
        if let Some(ctor) = ctor_sig.function {
            boxed = self.compute_boxed(ctor, true);
        } else {
            boxed.insert("this".to_string());
            boxed.remove("this");
        }
        let saved_boxed = std::mem::replace(&mut self.boxed_vars, boxed);

        self.current_fn = Some(init_fn);
        self.current_fn_name = format!("new {name}");
        let entry = self.context.append_basic_block(init_fn, "entry");
        self.builder.position_at_end(entry);
        self.var_scopes.push(Scope::default());
        let raw_params: Vec<BasicValueEnum<'ctx>> = init_fn.get_param_iter().collect();
        let this_ptr = raw_params[0].into_pointer_value();
        let this_ty = Type::Named(name.to_string(), args.to_vec());
        let this_value = TVal::plain(this_ty.clone(), Val::Heap(this_ptr));
        self.bind_value_var("this", &this_ty, this_value, span)?;
        let mut idx = 1usize;
        for (pname, pty) in ctor_sig.param_names.iter().zip(ctor_sig.param_tys.iter()) {
            let leaves = self.leaf_types(pty).unwrap_or_default();
            let value = self.unflatten(pty, &raw_params[idx..idx + leaves.len()]);
            idx += leaves.len();
            let value = TVal::plain(pty.clone(), value);
            self.bind_value_var(pname, pty, value, span)?;
        }

        let layout_key = LayoutKey::Class(name.to_string(), key.1.clone());
        let layout = self.layouts.get(&layout_key).cloned().unwrap();

        // 1. Parent initialization.
        if let Some(extends) = &decl.extends {
            let parent_ty = resolve_type_expr_as(extends, &self.aliases, &subst);
            if let Type::Named(parent_name, parent_args) = &parent_ty {
                self.ensure_class_instance(parent_name, parent_args, span)?;
                let parent_key = (parent_name.clone(), args_key(parent_args));
                let parent_init = self.ctor_inits[&parent_key];
                let parent_sig = self.ctor_sigs.get(&parent_key).cloned().unwrap();
                let super_args: CallArgs<'ctx> =
                    match self.super_call_args(ctor_sig.function, &parent_sig, &ctor_sig, span)? {
                        Some(call_args) => call_args,
                        None => {
                            // No explicit constructor (or no super
                            // call): forward our parameters when the
                            // signature is the parent's own, else use
                            // the parent's defaults.
                            if ctor_sig.function.is_none() {
                                let mut leaves = Vec::new();
                                let mut releases = Vec::new();
                                for (pname, pty) in
                                    ctor_sig.param_names.iter().zip(ctor_sig.param_tys.iter())
                                {
                                    let var = self.lookup_var(pname).unwrap();
                                    let value = self.load_var(&var, span)?;
                                    let value = self.convert(value, pty, span)?;
                                    if value.temp.is_some() {
                                        self.consume_temp(&value);
                                        releases.push(value.clone());
                                    }
                                    leaves.extend(
                                        Self::flatten(&value.val).into_iter().map(
                                            |v: BasicValueEnum<'ctx>| -> BasicMetadataValueEnum<'ctx> { v.into() },
                                        ),
                                    );
                                }
                                CallArgs { leaves, releases }
                            } else {
                                self.gen_call_args(
                                    &parent_sig.param_tys,
                                    &parent_sig.param_defaults,
                                    parent_sig.rest,
                                    &[],
                                    span,
                                )?
                            }
                        }
                    };
                let mut call_args: Vec<BasicMetadataValueEnum<'ctx>> = vec![this_ptr.into()];
                call_args.extend(super_args.leaves);
                be(self.builder.build_call(parent_init, &call_args, ""), span)?;
                // The parent constructor borrowed the arguments;
                // the loads/defaults above are ours to release (the
                // parameter variables keep their own references).
                self.release_call_args(&super_args.releases, span)?;
            }
        }

        // 2. Field initializers (own fields, declaration order).
        let this_var = self.lookup_var("this").unwrap();
        let this_val = self.load_var(&this_var, span)?;
        let this_obj = self.expect_heap(&this_val, span)?;
        // Only the raw pointer is needed below; the load's own
        // reference ends here. (The initializer's temporaries live
        // in the swapped-in temp table, which is restored — not
        // released — when this function returns, so a reference
        // left registered here would leak once per construction.
        // The object stays alive throughout initialization on the
        // allocation's reference, held by the `new` wrapper.)
        if this_val.temp.is_some() {
            self.consume_temp(&this_val);
            self.release_val(&this_val, span)?;
        }
        for member in &decl.members {
            if let ClassMember::Field { name: fname, init: Some(init), is_static: false, .. } =
                member
            {
                let field = layout
                    .fields
                    .iter()
                    .find(|f| f.name == fname.name)
                    .cloned()
                    .unwrap();
                let mark = self.temps.len();
                let value = self.gen_expr(init)?;
                self.store_field(this_obj, &field, value, span)?;
                self.release_temps_from(mark, span)?;
            }
        }

        // 3. Constructor body (minus the super() statement).
        if let Some(ctor) = ctor_sig.function {
            let body: &[Stmt] = &ctor.body;
            let skip = if body.first().map(|s| is_super_call_stmt(s)).unwrap_or(false) {
                1
            } else {
                0
            };
            self.gen_block(&body[skip..])?;
        }

        if !self.terminated() {
            let depth = self.var_scopes.len() - 1;
            self.release_scopes_from(depth, span)?;
            be(self.builder.build_return(None), span)?;
        }
        self.var_scopes.pop();

        self.var_scopes = saved_vars;
        self.loop_stack = saved_loops;
        self.try_stack = saved_trys;
        self.temps = saved_temps;
        self.temp_marks = saved_marks;
        self.ret_ty = saved_ret;
        self.ret_out = saved_out;
        self.type_subst = saved_subst;
        self.current_class = saved_class;
        self.boxed_vars = saved_boxed;
        self.current_fn = saved_fn;
        self.current_fn_name = saved_fn_name.clone();
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        self.drain_closures()
    }

    /// Evaluate the arguments of a constructor's `super(...)` call
    /// against the parent constructor's signature, if the constructor
    /// has one.
    fn super_call_args(
        &mut self,
        ctor: Option<&'ast Function>,
        parent_sig: &CtorSig<'ast>,
        _own_sig: &CtorSig<'ast>,
        span: Span,
    ) -> GResult<Option<CallArgs<'ctx>>> {
        let Some(ctor) = ctor else { return Ok(None) };
        let Some(first) = ctor.body.first() else { return Ok(None) };
        let StmtKind::Expression(expr) = &first.kind else { return Ok(None) };
        let ExprKind::Call { callee, arguments, .. } = &expr.kind else {
            return Ok(None);
        };
        if !matches!(callee.kind, ExprKind::Super) {
            return Ok(None);
        }
        let call_args = self.gen_call_args(
            &parent_sig.param_tys,
            &parent_sig.param_defaults,
            parent_sig.rest,
            arguments,
            span,
        )?;
        Ok(Some(call_args))
    }

    /// Call a method through the receiver's method table (dynamic
    /// dispatch). `obj` is the receiver value.
    fn gen_vtable_call(
        &mut self,
        method: &str,
        obj: PointerValue<'ctx>,
        slot: usize,
        param_tys: &[Type],
        param_defaults: &[Option<&'ast Expr>],
        rest: Option<usize>,
        ret: &Type,
        arguments: &'ast [CallArgument],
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
        info: &FnInfo<'ctx, 'ast>,
        arguments: &'ast [CallArgument],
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
        param_defaults: &[Option<&'ast Expr>],
        rest: Option<usize>,
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<CallArgs<'ctx>> {
        if arguments.iter().any(|a| matches!(a, CallArgument::Spread(_))) {
            return self.gen_call_args_spread(param_tys, param_defaults, rest, arguments, span);
        }
        let fixed = rest.unwrap_or(param_tys.len());
        let mut values: Vec<Option<TVal<'ctx>>> = Vec::new();
        let mut rest_values: Vec<TVal<'ctx>> = Vec::new();
        let mut spread_source: Option<(PointerValue<'ctx>, Type)> = None;
        for arg in arguments {
            match arg {
                CallArgument::Expression(e) => {
                    let v = self.gen_expr(e)?;
                    if values.len() < fixed && spread_source.is_none() {
                        values.push(Some(v));
                    } else {
                        rest_values.push(v);
                    }
                }
                CallArgument::Spread(e) => {
                    if rest.is_none() && values.len() >= fixed {
                        return unsupported(span, "spread arguments without a rest parameter");
                    }
                    if values.len() < fixed {
                        return unsupported(span, "spread arguments into fixed parameters");
                    }
                    let v = self.gen_expr(e)?;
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
        for i in 0..fixed {
            let value = match values.get(i).and_then(|v| v.as_ref()) {
                Some(v) => v.clone(),
                None => match param_defaults.get(i).copied().flatten() {
                    Some(default) => self.gen_expr(default)?,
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
        param_defaults: &[Option<&'ast Expr>],
        rest: Option<usize>,
        arguments: &'ast [CallArgument],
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
            .position(|a| matches!(a, CallArgument::Spread(_)))
            .unwrap_or(arguments.len());
        let static_count = first_spread.min(fixed);
        let i64ty = self.context.i64_type();
        let mut out: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let mut releases: Vec<TVal<'ctx>> = Vec::new();
        // Static prefix: plain values for the first fixed params.
        for i in 0..static_count {
            let CallArgument::Expression(e) = &arguments[i] else {
                unreachable!()
            };
            let v = self.gen_expr(e)?;
            let v = self.convert(v, &param_tys[i], span)?;
            if v.temp.is_some() {
                self.consume_temp(&v);
                releases.push(v.clone());
            }
            for leaf in Self::flatten(&v.val) {
                out.push(leaf.into());
            }
        }
        // The tail array: every remaining argument, in order.
        let tail = self.new_array(&rest_elem, span)?;
        for arg in &arguments[static_count..] {
            match arg {
                CallArgument::Expression(e) => {
                    let v = self.gen_expr(e)?;
                    self.array_push_value(tail, &rest_elem, &v, span)?;
                }
                CallArgument::Spread(e) => {
                    let v = self.gen_expr(e)?;
                    let Type::Array(elem) = v.ty.clone() else {
                        return err(span, "spread argument must be an array".to_string());
                    };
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
                    let v = self.gen_expr(default)?;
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
        let (size, _) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "push.buf", span)?;
        self.store_element(elem, buf, &converted, false, span)?;
        self.consume_temp(&converted);
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
        Ok(())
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
        let (size, _) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "push.buf", span)?;
        self.store_element(elem, buf, &converted, false, span)?;
        if converted.temp.is_some() && converted.temp != value.temp {
            self.consume_temp(&converted);
            self.release_val(&converted, span)?;
        }
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
        Ok(())
    }

    /// Append all elements of `source` onto `arr` (same element type).
    fn array_extend(
        &mut self,
        arr: PointerValue<'ctx>,
        source: PointerValue<'ctx>,
        elem: &Type,
        span: Span,
    ) -> GResult<()> {
        let (size, _) = elem_layout(elem).unwrap_or((8, EK_HEAP));
        let buf = self.entry_alloca_bytes(size.max(1) as u32, "extend.buf", span)?;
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
        self.store_element(elem, buf, &piece, false, span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        self.call_runtime("eris_array_push", None, &[pt, pt], &[arr.into(), buf.into()], span)?;
        let next = be(self.builder.build_int_add(i, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        Ok(())
    }
}

/// Whether a statement is a `super(...)` call statement.
fn is_super_call_stmt(stmt: &Stmt) -> bool {
    if let StmtKind::Expression(expr) = &stmt.kind {
        if let ExprKind::Call { callee, .. } = &expr.kind {
            return matches!(callee.kind, ExprKind::Super);
        }
    }
    false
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
    /// Collect the program's declarations (classes, interfaces,
    /// aliases, all functions by span) and assign class ids.
    fn scan_program(&mut self, program: &'ast Program) {
        fn walk_stmts<'a>(
            gen: &mut Gen<'_, 'a>,
            stmts: &'a [Stmt],
        ) {
            for stmt in stmts {
                walk_stmt(gen, stmt);
            }
        }
        fn walk_stmt<'a>(gen: &mut Gen<'_, 'a>, stmt: &'a Stmt) {
            match &stmt.kind {
                StmtKind::FunctionDeclaration(f) => {
                    gen.functions_by_span.insert(f.span.start, f);
                    walk_stmts(gen, &f.body);
                }
                StmtKind::ClassDeclaration(decl) => {
                    gen.class_decls.insert(decl.name.name.clone(), decl);
                    for member in &decl.members {
                        if let ClassMember::Method { function, .. } = member {
                            gen.functions_by_span.insert(function.span.start, function);
                            walk_stmts(gen, &function.body);
                        }
                    }
                }
                StmtKind::Block(body) => walk_stmts(gen, body),
                StmtKind::If { consequent, alternate, .. } => {
                    walk_stmt(gen, consequent);
                    if let Some(alternate) = alternate {
                        walk_stmt(gen, alternate);
                    }
                }
                StmtKind::While { body, .. }
                | StmtKind::DoWhile { body, .. }
                | StmtKind::For { body, .. }
                | StmtKind::ForEach { body, .. } => walk_stmt(gen, body),
                StmtKind::Try { block, handler, finalizer } => {
                    walk_stmts(gen, block);
                    if let Some(handler) = handler {
                        walk_stmts(gen, &handler.body);
                    }
                    if let Some(finalizer) = finalizer {
                        walk_stmts(gen, finalizer);
                    }
                }
                StmtKind::Switch { cases, .. } => {
                    for case in cases {
                        walk_stmts(gen, &case.body);
                    }
                }
                _ => {}
            }
        }
        for stmt in &program.body {
            match &stmt.kind {
                StmtKind::InterfaceDeclaration(decl) => {
                    self.interface_decls.insert(decl.name.name.clone(), decl);
                }
                StmtKind::TypeAliasDeclaration(alias) => {
                    self.aliases.insert(alias.name.name.clone(), alias);
                }
                _ => {}
            }
            walk_stmt(self, stmt);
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
                    TypeExprKind::Named { name, .. } => Some(name.clone()),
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

    /// Lay out a list of fields starting at `base`, in order.
    fn compute_layout(
        fields: Vec<(String, Type)>,
        base: u64,
        class_id: u64,
        is_class: bool,
    ) -> StructLayout<'ctx, 'ast> {
        let mut offset = base;
        let mut out: Vec<LayoutField> = Vec::new();
        let mut children = Vec::new();
        for (name, ty) in fields {
            let (size, _) = elem_layout(&ty).unwrap_or((8, EK_HEAP));
            offset = align_up(offset, slot_align(size));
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

    fn object_layout(&mut self, ty: &Type, span: Span) -> GResult<StructLayout<'ctx, 'ast>> {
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
    ) -> GResult<StructLayout<'ctx, 'ast>> {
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
            .map(|p| p.name.clone())
            .zip(args.iter().cloned())
            .collect();
        // Parent first (its fields are a prefix of ours).
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut method_slots: Vec<(String, &'ast Function)> = Vec::new();
        let mut methods: HashMap<String, MethodEntry<'ast>> = HashMap::new();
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
            if let ClassMember::Field { name: fname, ty, init, optional, is_static, .. } = member {
                if *is_static {
                    continue;
                }
                let mut field_ty = match ty {
                    Some(annotation) => resolve_type_expr_as(annotation, &self.aliases, &subst),
                    None => match init {
                        Some(init) => self.literal_type(init).unwrap_or(Type::Never),
                        None => Type::Never,
                    },
                };
                if *optional {
                    field_ty = Type::nullable(field_ty);
                }
                fields.push((fname.name.clone(), field_ty));
            }
        }
        let class_id = self.class_ids.get(name).copied().unwrap_or(0);
        let mut layout = Self::compute_layout(fields, CLASS_FIELDS_OFF, class_id, true);
        // Own methods: override in place or append a slot.
        for member in &decl.members {
            if let ClassMember::Method { function, is_static } = member {
                if *is_static {
                    continue;
                }
                let Some(mname) = function.name.as_ref().map(|n| n.name.clone()) else {
                    continue;
                };
                if mname == "constructor" {
                    continue;
                }
                let entry = self.method_entry(decl, function, args, &subst, span)?;
                if let Some(slot) = method_slots.iter().position(|(n, _)| *n == mname) {
                    method_slots[slot] = (name.to_string(), function);
                    let mut entry = entry;
                    entry.slot = slot;
                    methods.insert(mname, entry);
                } else {
                    let slot = method_slots.len();
                    method_slots.push((name.to_string(), function));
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

    /// The natural type of a literal expression (for unannotated class
    /// fields, whose initialiser the checker requires to be a literal).
    fn literal_type(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Literal(lit) => Some(match lit {
                Literal::Int(_) => Type::Int64,
                Literal::Float(_) => Type::Float64,
                Literal::String(_) => Type::String,
                Literal::Bool(_) => Type::Bool,
                Literal::Null => Type::Null,
            }),
            _ => None,
        }
    }

    /// Build the dispatch entry for a method declared by `decl`.
    fn method_entry(
        &mut self,
        decl: &'ast ClassDecl,
        function: &'ast Function,
        class_args: &[Type],
        subst: &HashMap<String, Type>,
        span: Span,
    ) -> GResult<MethodEntry<'ast>> {
        let (param_names, param_tys, param_defaults, rest, ret) =
            self.signature_of(function, subst, span)?;
        Ok(MethodEntry {
            slot: 0,
            declaring: decl.name.name.clone(),
            declaring_args: class_args.to_vec(),
            function,
            param_names,
            param_tys,
            param_defaults,
            rest,
            ret,
        })
    }

    /// (param names, param types, param defaults, return type) of a
    /// function under a type substitution, mirroring `fn_signature`
    /// for methods and constructors.
    fn signature_of(
        &mut self,
        function: &'ast Function,
        subst: &HashMap<String, Type>,
        _span: Span,
    ) -> GResult<(Vec<String>, Vec<Type>, Vec<Option<&'ast Expr>>, Option<usize>, Type)> {
        let saved = std::mem::replace(&mut self.type_subst, subst.clone());
        let result = (|| {
            let mut param_names = Vec::new();
            let mut param_tys = Vec::new();
            let mut param_defaults = Vec::new();
            let mut rest = None;
            for (i, param) in function.params.iter().enumerate() {
                if param.rest {
                    rest = Some(i);
                }
                let ty = if let Some(annotation) = &param.ty {
                    self.resolve_type(annotation)
                } else if let Some(default) = &param.default {
                    self.expr_ty(default)
                } else {
                    return err(
                        param.span,
                        "cannot determine the type of this parameter".to_string(),
                    );
                };
                param_names.push(match &param.pattern {
                    Pattern::Identifier(ident) => ident.name.clone(),
                    _ => String::new(),
                });
                param_tys.push(ty);
                param_defaults.push(param.default.as_ref());
            }
            let ret = if let Some(annotation) = &function.return_type {
                self.resolve_type(annotation)
            } else {
                self.infer_return_type(function)?
            };
            Ok((param_names, param_tys, param_defaults, rest, ret))
        })();
        self.type_subst = saved;
        result
    }

    /// The effective constructor signature of a class instantiation:
    /// its own constructor, else the parent's (recursively), else the
    /// empty constructor.
    fn compute_ctor_sig(
        &mut self,
        decl: &'ast ClassDecl,
        args: &[Type],
        subst: &HashMap<String, Type>,
        span: Span,
    ) -> GResult<CtorSig<'ast>> {
        for member in &decl.members {
            if let ClassMember::Method { function, is_static: false } = member {
                if function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor") {
                    let (param_names, param_tys, param_defaults, rest, _) =
                        self.signature_of(function, subst, span)?;
                    return Ok(CtorSig {
                        param_names,
                        param_tys,
                        param_defaults,
                        rest,
                        function: Some(function),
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
                        .map(|p| p.name.clone())
                        .zip(parent_args.iter().cloned())
                        .collect();
                    let mut sig =
                        self.compute_ctor_sig(parent_decl, parent_args, &parent_subst, span)?;
                    sig.function = None;
                    return Ok(sig);
                }
            }
        }
        Ok(CtorSig {
            param_names: Vec::new(),
            param_tys: Vec::new(),
            param_defaults: Vec::new(),
            rest: None,
            function: None,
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

    /// A function expression / arrow function as a value: a heap
    /// closure object holding the code pointer and the capture cells
    /// of the enclosing scope (captured variables are shared heap
    /// cells, so mutation is visible on both sides, as in JS).
    fn gen_closure_value(&mut self, f: &'ast Function, expr: &'ast Expr) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        if !f.type_params.is_empty() {
            return unsupported(span, "generic function values");
        }
        if f.is_async {
            return unsupported(span, "async functions");
        }
        let captures = self.captures_for(f);
        let (_names, param_tys, _defaults, _rest, ret) = match self.fn_signature(f) {
            Ok(sig) => sig,
            Err(e) => {
                // A callback whose parameter types come from its
                // context (an array higher-order method, an annotated
                // variable, ...) has no annotations for `fn_signature`
                // to read; the checker recorded the full function
                // type for the expression, so use it.
                match self.expr_ty(expr) {
                    Type::Function(params, ret) => {
                        (Vec::new(), params, Vec::new(), None, (*ret).clone())
                    }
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
        self.closure_queue.push(ClosureJob {
            function: f,
            llvm,
            param_tys: param_tys.clone(),
            ret: ret.clone(),
            captures: captures.clone(),
            subst: self.type_subst.clone(),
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
        for (i, (name, _ty)) in captures.iter().enumerate() {
            let var = self.lookup_var(name).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
                message: format!("internal: captured variable `{name}` is not in scope"),
                span,
            })?;
            let Some(cell) = var.cell else {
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

    /// A plain function (or static method) used as a value: an
    /// environment-free closure object whose code is a wrapper that
    /// ignores the environment and forwards to the function.
    fn gen_fn_value(&mut self, info: &FnInfo<'ctx, 'ast>, span: Span) -> GResult<TVal<'ctx>> {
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
        callback_expr: &'ast Expr,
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
                    let default = match &callback_expr.kind {
                        ExprKind::ArrowFunction { params, .. } => {
                            params.get(i).and_then(|p| p.default.as_ref())
                        }
                        ExprKind::Function(f) => {
                            f.params.get(i).and_then(|p| p.default.as_ref())
                        }
                        _ => None,
                    };
                    match default {
                        Some(d) => self.gen_expr(d)?,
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
        arguments: &'ast [CallArgument],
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
        let no_defaults: Vec<Option<&'ast Expr>> = vec![None; param_tys.len()];
        let call_args = self.gen_call_args(&param_tys, &no_defaults, None, arguments, span)?;
        args.extend(call_args.leaves);
        self.frame_push("<anonymous>", span)?;
        let call = be(self.builder.build_indirect_call(fn_ty, fn_ptr, &args, "ccall"), span)?;
        self.frame_pop(span)?;
        self.release_call_args(&call_args.releases, span)?;
        self.finish_call(call, out_slots, &ret, span)
    }

    /// Call a known plain function value.
    fn gen_plain_call(
        &mut self,
        info: &FnInfo<'ctx, 'ast>,
        arguments: &'ast [CallArgument],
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
        def_span: usize,
        type_args: &[Type],
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let type_args: Vec<Type> =
            type_args.iter().map(|t| self.subst_type(t)).collect();
        let key = (def_span, args_key(&type_args));
        if let Some(info) = self.generic_fns.get(&key).cloned() {
            return self.gen_plain_call(&info, arguments, span);
        }
        let f = *self.functions_by_span.get(&def_span).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "internal: generic function definition not found".to_string(),
            span,
        })?;
        let subst: HashMap<String, Type> = f
            .type_params
            .iter()
            .map(|p| p.name.clone())
            .zip(type_args.iter().cloned())
            .collect();
        let (param_names, param_tys, param_defaults, rest, ret) =
            self.signature_of(f, &subst, span)?;
        self.fn_counter += 1;
        let fname = f.name.as_ref().map(|n| n.name.clone()).unwrap_or_default();
        let llvm = self.module.add_function(
            &format!("eris_g_{fname}_{}", self.fn_counter),
            self.llvm_fn_type(&param_tys, &ret),
            None,
        );
        let info = FnInfo { llvm, name: fname, param_names, param_tys, param_defaults, ret, rest };
        self.generic_fns.insert(key, info.clone());
        let class_ctx = self.current_class.clone();
        self.gen_body(f, &info, BodyPrefix::None, subst, class_ctx)?;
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
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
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

    /// An object literal. The target type (from the checker) decides
    /// the representation: a shape struct for object/interface/union
    /// targets, a hash map for `Map` targets.
    fn gen_object_literal(
        &mut self,
        properties: &'ast [ObjectProperty],
        expr: &'ast Expr,
    ) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        for property in properties {
            if matches!(property, ObjectProperty::Method { .. }) {
                return unsupported(span, "methods in object literals");
            }
            if let ObjectProperty::KeyValue { key: ObjectKey::Computed(_), .. } = property {
                return err(span, "computed keys in object literals are not supported".to_string());
            }
        }
        let target = self.expr_ty(expr);
        match &target {
            Type::Object(_) => {
                let fields = self.collect_literal_fields(properties, span)?;
                self.build_shape(&target, &fields, span)
            }
            Type::Named(name, args) if self.interface_decls.contains_key(name) => {
                let layout = self.iface_layout(name, args, span)?;
                let fields = self.collect_literal_fields(properties, span)?;
                let shape_ty = Type::object(
                    fields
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
                let shape = self.build_shape(&shape_ty, &fields, span)?;
                self.convert(shape, &target, span)
            }
            Type::Map(key_ty, val_ty) => {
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
                for property in properties {
                    let (key_name, value_expr) = match property {
                        ObjectProperty::KeyValue { key, value } => {
                            (object_key_name(key), Some(value))
                        }
                        ObjectProperty::Shorthand(ident) => {
                            (ident.name.clone(), None)
                        }
                        ObjectProperty::Spread(_) => {
                            return unsupported(span, "spread into a `Map` literal");
                        }
                        ObjectProperty::Method { .. } => unreachable!(),
                    };
                    let key_value = TVal::plain(
                        Type::String,
                        Val::Heap(self.string_literal(&key_name)),
                    );
                    let key_buf = self.entry_alloca_bytes(8, "map.key", span)?;
                    self.store_element(&Type::String, key_buf, &key_value, false, span)?;
                    let item = match value_expr {
                        Some(e) => self.gen_expr(e)?,
                        None => self.gen_expr_shorthand(&key_name, span)?,
                    };
                    let item = self.convert(item, &val_ty, span)?;
                    let val_buf =
                        self.entry_alloca_bytes(val_size.max(1) as u32, "map.val", span)?;
                    self.store_element(&val_ty, val_buf, &item, false, span)?;
                    // `eris_map_set` retains the value for the map;
                    // the item's temporary is released at frame end.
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
            Type::Union(members) => {
                let members = members.clone();
                let fields = self.collect_literal_fields(properties, span)?;
                for member in &members {
                    let Type::Object(member_fields) = member else {
                        continue;
                    };
                    if !literal_matches_member(&fields, member_fields) {
                        continue;
                    }
                    let shape = self.build_shape(member, &fields, span)?;
                    return self.convert(shape, &target, span);
                }
                err(span, "no union member matches this object literal".to_string())
            }
            _ => err(span, format!("an object literal cannot have type `{target}`")),
        }
    }

    /// Generate an identifier expression by name (shorthand fields).
    fn gen_expr_shorthand(&mut self, name: &str, span: Span) -> GResult<TVal<'ctx>> {
        let var = self.lookup_var(name).ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: format!("unknown identifier `{name}`"),
            span,
        })?;
        let value = self.load_var(&var, span)?;
        Ok(self.reg_temp(value))
    }

    /// Evaluate an object literal's properties into (name, value)
    /// pairs, applying spreads in order (later properties win).
    fn collect_literal_fields(
        &mut self,
        properties: &'ast [ObjectProperty],
        span: Span,
    ) -> GResult<Vec<(String, TVal<'ctx>)>> {
        let mut fields: Vec<(String, TVal<'ctx>)> = Vec::new();
        let mut set_field = |fields: &mut Vec<(String, TVal<'ctx>)>,
                             name: String,
                             value: TVal<'ctx>| {
            if let Some(existing) = fields.iter_mut().find(|(n, _)| *n == name) {
                existing.1 = value;
            } else {
                fields.push((name, value));
            }
        };
        for property in properties {
            match property {
                ObjectProperty::KeyValue { key, value } => {
                    let value = self.gen_expr(value)?;
                    set_field(&mut fields, object_key_name(key), value);
                }
                ObjectProperty::Shorthand(ident) => {
                    let value = self.gen_expr_shorthand(&ident.name, span)?;
                    set_field(&mut fields, ident.name.clone(), value);
                }
                ObjectProperty::Spread(source) => {
                    let source = self.gen_expr(source)?;
                    let names: Vec<String> = match &source.ty {
                        Type::Object(fields) => {
                            fields.iter().map(|(n, _)| n.clone()).collect()
                        }
                        Type::Named(name, args) => {
                            if self.class_decls.contains_key(name) {
                                self.class_layout(name, args, span)?
                                    .fields
                                    .iter()
                                    .map(|f| f.name.clone())
                                    .collect()
                            } else if self.interface_decls.contains_key(name) {
                                self.iface_layout(name, args, span)?
                                    .fields
                                    .iter()
                                    .map(|(n, _)| n.clone())
                                    .collect()
                            } else {
                                return unsupported(span, "spread of this value");
                            }
                        }
                        _ => return unsupported(span, "spread of this value"),
                    };
                    for name in names {
                        let piece = self.load_named_field(&source, &name, span)?;
                        set_field(&mut fields, name, piece);
                    }
                    self.consume_temp(&source);
                    self.release_val(&source, span)?;
                }
                ObjectProperty::Method { .. } => {
                    return unsupported(span, "methods in object literals");
                }
            }
        }
        Ok(fields)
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
                .map(|p| p.name.clone())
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

/// The name of an object literal key.
fn object_key_name(key: &ObjectKey) -> String {
    match key {
        ObjectKey::Identifier(name, _) | ObjectKey::String(name, _) => name.clone(),
        ObjectKey::Number(raw, _) => raw.clone(),
        ObjectKey::Computed(_) => String::new(),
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
    fn find_static_fn(&self, class: &str, name: &str) -> Option<FnInfo<'ctx, 'ast>> {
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
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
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
            .map(|p| p.name.clone())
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
        let this_var = self.lookup_var("this").ok_or_else(|| CodegenError { code: "E4000", args: Vec::new(), help: None, note: None,
            message: "`this` is not available here".to_string(),
            span,
        })?;
        let this_val = self.load_var(&this_var, span)?;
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

    /// Assignment (plain or compound) to a named member: a static
    /// field through the class name, or a field of a shape/class/
    /// interface value.
    fn gen_named_assignment(
        &mut self,
        operator: AssignmentOperator,
        object: &'ast Expr,
        name: &'ast Ident,
        value: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        use AssignmentOperator::*;
        // Static field through the class name.
        if let ExprKind::Identifier(ns) = &object.kind {
            if self.lookup_var(&ns.name).is_none()
                && self.lookup_fn(&ns.name).is_none()
                && self.class_decls.contains_key(&ns.name)
            {
                let key = (ns.name.clone(), name.name.clone());
                if let Some(var) = self.static_fields.get(&key).cloned() {
                    let field_ty = var.ty.clone();
                    return match operator {
                        Assign => {
                            let v = self.gen_expr(value)?;
                            self.store_var(&var, v, span)?;
                            let result = self.load_var(&var, span)?;
                            Ok(self.reg_temp(result))
                        }
                        _ => {
                            let old = self.load_var(&var, span)?;
                            let v = self.gen_expr(value)?;
                            let result =
                                self.compound_apply(operator, old.clone(), v, &field_ty, span)?;
                            self.store_var(&var, result, span)?;
                            let result = self.load_var(&var, span)?;
                            Ok(self.reg_temp(result))
                        }
                    };
                }
                return unsupported(span, "assignment to this static member");
            }
        }
        let obj = self.gen_expr(object)?;
        match &obj.ty {
            Type::Object(_) | Type::Tuple(_) | Type::Named(..) => {
                let field_ty = self.member_field_ty(&obj, &name.name, span)?;
                match operator {
                    Assign => {
                        let v = self.gen_expr(value)?;
                        self.store_named_field(&obj, &name.name, v, span)?;
                        let result = self.load_named_field(&obj, &name.name, span)?;
                        Ok(self.reg_temp(result))
                    }
                    _ => {
                        let old = self.load_named_field(&obj, &name.name, span)?;
                        let v = self.gen_expr(value)?;
                        let result =
                            self.compound_apply(operator, old.clone(), v, &field_ty, span)?;
                        self.store_named_field(&obj, &name.name, result, span)?;
                        self.release_val(&old, span)?;
                        let result = self.load_named_field(&obj, &name.name, span)?;
                        Ok(self.reg_temp(result))
                    }
                }
            }
            _ => unsupported(span, "assignment to this property"),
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
        let result_ty = Type::Nullable(Box::new(val_ty.clone()));
        let slots = self.leaf_slots(&result_ty, "map.get", span)?;
        let some_bb = self.append_block("map.some");
        let none_bb = self.append_block("map.none");
        let end_bb = self.append_block("map.end");
        be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
        self.builder.position_at_end(some_bb);
        // The runtime's copy into `val_buf` owns a fresh reference for
        // heap values; the load takes it over.
        let piece = self.load_element(val_ty, val_buf, false, span)?;
        let wrapped = self.wrap_nullable(piece, &result_ty);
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
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let ptr = self.expect_heap(&obj, span)?;
        let arg = |me: &Self, i: usize| -> GResult<&'ast Expr> {
            let _ = me;
            match arguments.get(i) {
                Some(CallArgument::Expression(e)) => Ok(e),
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
                let key = self.gen_expr(arg(self, 0)?)?;
                self.map_get(ptr, &key_ty, &val_ty, key, span)
            }
            (Type::Map(key_ty, val_ty), "set") => {
                let (key_ty, val_ty) = ((**key_ty).clone(), (**val_ty).clone());
                let key = self.gen_expr(arg(self, 0)?)?;
                let key_buf = self.map_key_buf(&key_ty, key, span)?;
                let value = self.gen_expr(arg(self, 1)?)?;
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
                let key = self.gen_expr(arg(self, 0)?)?;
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
                let key = self.gen_expr(arg(self, 0)?)?;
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
                let value = self.gen_expr(arg(self, 0)?)?;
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
                let cb_expr = arg(self, 0)?;
                let cb = self.gen_expr(cb_expr)?;
                self.map_for_each(ptr, &key_ty, Some(&val_ty), &cb, cb_expr, span)?;
                Ok(TVal::plain(Type::Void, Val::None))
            }
            (Type::Set(elem_ty), "forEach") => {
                let elem_ty = (**elem_ty).clone();
                let cb_expr = arg(self, 0)?;
                let cb = self.gen_expr(cb_expr)?;
                self.map_for_each(ptr, &elem_ty, None, &cb, cb_expr, span)?;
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
        cb_expr: &'ast Expr,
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
                self.call_callback(cb.clone(), cb_expr, &[val_value, key_value], span)?
            }
            None => {
                self.call_callback(cb.clone(), cb_expr, &[key_value.clone(), key_value], span)?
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

    /// for-of / for-in over a Map or Set: an index loop over the
    /// runtime's insertion-ordered entry buffer. Map entries yield a
    /// `[K, V]` tuple; keys-only mode (Set values, Map keys) yields
    /// the key itself.
    fn gen_for_each_map(
        &mut self,
        map: PointerValue<'ctx>,
        key_ty: Type,
        val_ty: Option<Type>,
        keys_only: bool,
        head: &'ast ForEachHead,
        body: &'ast Stmt,
        span: Span,
    ) -> GResult<()> {
        let item_ty = match (&val_ty, keys_only) {
            (Some(v), false) => Type::Tuple(vec![key_ty.clone(), v.clone()]),
            _ => key_ty.clone(),
        };
        let (pushed, var, pattern) = self.for_each_target(head, &item_ty, span)?;
        let i64ty = self.context.i64_type();
        let idx_slot = self.entry_alloca(i64ty.into(), "foreach.idx", span)?;
        be(self.builder.build_store(idx_slot, i64ty.const_zero()), span)?;
        let (key_size, _) = elem_layout(&key_ty).unwrap_or((8, EK_HEAP));
        let key_buf = self.entry_alloca_bytes(key_size.max(1) as u32, "foreach.key", span)?;
        let val_buf = match &val_ty {
            Some(v) if !keys_only => {
                let (val_size, _) = elem_layout(v).unwrap_or((8, EK_HEAP));
                Some(self.entry_alloca_bytes(val_size.max(1) as u32, "foreach.val", span)?)
            }
            _ => None,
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
        // below take over those references.
        let key_value = self.load_element(&key_ty, key_buf, false, span)?;
        let item = match (&val_ty, keys_only) {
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
        self.store_var(&var, item, span)?;
        self.bind_loop_pattern(pattern, &var, span)?;
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: incr_bb,
            var_depth: self.var_scopes.len(),
            // Temps created so far include the iterable itself,
            // which must live for the whole loop: break/continue
            // release only what the body creates from here on.
            temp_mark: self.temps.len(),
            is_switch: false,
        });
        let result = self.gen_stmt(body);
        self.loop_stack.pop();
        result?;
        if !self.terminated() {
            be(self.builder.build_unconditional_branch(incr_bb), span)?;
        }
        self.builder.position_at_end(incr_bb);
        let idx = be(self.builder.build_load(i64ty, idx_slot, "idx"), span)?.into_int_value();
        let next = be(self.builder.build_int_add(idx, i64ty.const_int(1, false), "next"), span)?;
        be(self.builder.build_store(idx_slot, next), span)?;
        be(self.builder.build_unconditional_branch(cond_bb), span)?;
        self.builder.position_at_end(end_bb);
        self.finish_for_each_scope(pushed, &var, span)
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

    /// `value instanceof Target`: the runtime class id of a struct
    /// value is tested against the target class's id set (itself plus
    /// subclasses), or, for an interface target, against the ids of
    /// every class that declares conformance (plus subclasses).
    fn gen_instanceof(
        &mut self,
        left: &'ast Expr,
        right: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        let ExprKind::Identifier(target) = &right.kind else {
            return err(
                span,
                "the right side of `instanceof` must be a class or interface name".to_string(),
            );
        };
        let target = target.name.clone();
        let mut ids: Vec<u64> = Vec::new();
        if self.class_decls.contains_key(&target) {
            if let Some(set) = self.class_id_sets.get(&target) {
                ids.extend(set.iter().copied());
            }
        } else if self.interface_decls.contains_key(&target) {
            let mut set = std::collections::HashSet::new();
            let names: Vec<String> = self.class_decls.keys().cloned().collect();
            for name in names {
                if self.class_implements(&name, &target) {
                    if let Some(class_ids) = self.class_id_sets.get(&name) {
                        set.extend(class_ids.iter().copied());
                    }
                }
            }
            ids.extend(set.into_iter());
        } else {
            return err(span, format!("`{target}` is not a class or interface"));
        }
        let value = self.gen_expr(left)?;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(source: &str, tag: &str) -> Result<std::path::PathBuf, Vec<CodegenError>> {
        let program = eris_parser::parse(source).expect("parse");
        let output = eris_checker::check_with_output(&program);
        assert!(output.errors.is_empty(), "check errors: {:?}", output.errors);
        let out = std::env::temp_dir()
            .join(format!("eris_codegen_test_{}_{}.o", std::process::id(), tag));
        compile_to_object(&program, &output, "test", &out)?;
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
        let program = eris_parser::parse("async function f(): int { return 1; }\nconst p = f();").expect("parse");
        let output = eris_checker::check_with_output(&program);
        assert!(output.errors.is_empty());
        let out = std::env::temp_dir().join("eris_codegen_test_unsupported.o");
        let result = compile_to_object(&program, &output, "test", &out);
        let errors = result.expect_err("async functions must be rejected");
        assert!(errors[0].message.contains("not supported in codegen yet"), "{}", errors[0].message);
    }
}
