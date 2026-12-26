//! ErisScript LLVM code generation (PLAN.md Phase 5).
//!
//! Like the rest of the Rust compiler, this crate is bootstrap-stage:
//! the end state (PLAN.md Phase 11) is a self-hosted compiler written
//! in ErisScript, with Rust eliminated entirely.
//!
//! STATUS: Phase 4 covered scalars, arithmetic with debug checks,
//! control flow, functions and borrowed `(ptr, len)` strings. Phase 5
//! adds the runtime foundation (SPEC §7.1 / §7.3):
//! - heap objects with a common header (refcount + type tag): owned
//!   `string`, `T[]` arrays and `Error` are single pointers to runtime
//!   objects; `str` views stay borrowed `(ptr, len)` pairs;
//! - reference counting: producing a heap value yields an owned (+1)
//!   reference, stores/returns/element-stores transfer it, loads retain,
//!   scope exit and temporary cleanup release. Function parameters are
//!   borrowed — a callee retains what it keeps. Release is
//!   deterministic (count reaching zero frees immediately, recursively);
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
//!   an exception unwinds past without landing are not released).
//!
//! Deferred — each produces a clear "not supported" codegen error
//! rather than a panic: objects and tuples (Phase 6), Map/Set values
//! (Phase 6/7), classes, closures and function values, async/await
//! (Phase 8), `Math.*` / `JSON.*` (Phase 7), string index assignment,
//! spread in array literals and calls.
//!
//! Note on `Array.slice`: SPEC §3.3 describes a view, but the checker
//! types the result as a plain `Array<T>` (there is no array-view type),
//! so codegen materialises an independent array with retained elements.

use eris_checker::{CheckOutput, Type};
use eris_lexer::Span;
use eris_parser::{
    ArrayElement, AssignmentOperator, BinaryOperator, CallArgument, CatchClause, Expr, ExprKind,
    ForEachHead, ForEachKind, ForInit, Function, Literal, LogicalOperator, MemberProperty,
    Program, Stmt, StmtKind, TypeExpr, TypeExprKind, UnaryOperator, UpdateOperator,
    VariableDeclaration,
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
use inkwell::values::{BasicMetadataValueEnum, BasicValueEnum, FunctionValue, IntValue, PointerValue};
use inkwell::{AddressSpace, FloatPredicate, IntPredicate, OptimizationLevel};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct CodegenError {
    pub message: String,
    pub span: Span,
}

type GResult<T> = Result<T, CodegenError>;

fn err<T>(span: Span, message: impl Into<String>) -> GResult<T> {
    Err(CodegenError { message: message.into(), span })
}

fn unsupported<T>(span: Span, what: &str) -> GResult<T> {
    err(span, format!("{what} is not supported in codegen yet"))
}

fn be<T>(result: Result<T, inkwell::builder::BuilderError>, span: Span) -> GResult<T> {
    result.map_err(|e| CodegenError {
        message: format!("LLVM builder error: {e}"),
        span,
    })
}

// Heap object field offsets (must match the runtime crate).
const STR_LEN_OFF: u64 = 48;
const STR_BYTES_OFF: u64 = 56;
const ARR_LEN_OFF: u64 = 48;
const ARR_ESIZE_OFF: u64 = 64;
const ARR_EKIND_OFF: u64 = 72;
const ARR_DATA_OFF: u64 = 80;
const ERR_MSG_OFF: u64 = 48;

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
const EK_NULLABLE: u64 = 256;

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
        ret_ty: Type::Void,
        ret_out: None,
        str_counter: 0,
        fn_counter: 0,
        runtime_fns: HashMap::new(),
        checked: true,
    };
    gen.generate(program).map_err(|e| vec![e])?;

    if let Err(message) = module.verify() {
        return Err(vec![CodegenError {
            message: format!("LLVM module verification failed: {}", message.to_string()),
            span: program.span,
        }]);
    }

    Target::initialize_native(&InitializationConfig::default()).map_err(|e| {
        vec![CodegenError { message: format!("LLVM target init failed: {e}"), span: program.span }]
    })?;
    let triple = TargetMachine::get_default_triple();
    let target = Target::from_triple(&triple).map_err(|e| {
        vec![CodegenError { message: format!("LLVM target lookup failed: {e}"), span: program.span }]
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
            vec![CodegenError { message: "LLVM target machine creation failed".into(), span: program.span }]
        })?;
    machine.write_to_file(&module, FileType::Object, out).map_err(|e| {
        vec![CodegenError { message: format!("writing object file failed: {e}"), span: program.span }]
    })?;
    Ok(())
}

// ======================================================================
// Type helpers
// ======================================================================

fn is_stringy(ty: &Type) -> bool {
    matches!(ty, Type::String | Type::StringView)
}

/// Types whose values are pointers to heap objects.
fn is_heap_type(ty: &Type) -> bool {
    matches!(ty, Type::String | Type::Error) || matches!(ty, Type::Array(_))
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

/// Resolve a type annotation the same way the checker does (canonical
/// two-name types). Unknown names stay nominal, as in the checker.
fn resolve_type_expr(ty: &TypeExpr) -> Type {
    match &ty.kind {
        TypeExprKind::Named { name, args } => resolve_named(name, args),
        TypeExprKind::Array(inner) => Type::Array(Box::new(resolve_type_expr(inner))),
        TypeExprKind::Nullable(inner) => Type::nullable(resolve_type_expr(inner)),
        TypeExprKind::Union(members) => {
            Type::union(members.iter().map(resolve_type_expr).collect())
        }
        TypeExprKind::Tuple(items) => {
            Type::Tuple(items.iter().map(resolve_type_expr).collect())
        }
        TypeExprKind::Object(members) => Type::object(
            members
                .iter()
                .map(|m| {
                    let mut t = resolve_type_expr(&m.ty);
                    if m.optional {
                        t = Type::nullable(t);
                    }
                    (m.name.clone(), t)
                })
                .collect(),
        ),
        TypeExprKind::Function { params, return_type } => Type::Function(
            params.iter().map(|p| resolve_type_expr(&p.ty)).collect(),
            Box::new(resolve_type_expr(return_type)),
        ),
    }
}

fn resolve_named(name: &str, args: &[TypeExpr]) -> Type {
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
    let resolved: Vec<Type> = args.iter().map(resolve_type_expr).collect();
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
    slots: Vec<PointerValue<'ctx>>,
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
    param_names: Vec<String>,
    param_tys: Vec<Type>,
    param_defaults: Vec<Option<&'ast Expr>>,
    ret: Type,
}

struct LoopCtx<'ctx> {
    break_bb: BasicBlock<'ctx>,
    continue_bb: BasicBlock<'ctx>,
    /// var_scopes length when the loop was entered; `break`/`continue`
    /// release the scopes opened inside the loop (deeper than this).
    var_depth: usize,
    /// Temporary-table length when the loop was entered.
    temp_mark: usize,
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
    ret_ty: Type,
    /// Out-parameter pointers for multi-leaf return values.
    ret_out: Option<Vec<PointerValue<'ctx>>>,
    str_counter: u32,
    fn_counter: u32,
    runtime_fns: HashMap<String, FunctionValue<'ctx>>,
    /// Debug-build arithmetic checks (SPEC: Rust-style checked arithmetic
    /// in debug builds). Phase 4+ always builds in debug mode.
    checked: bool,
}

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    fn expr_ty(&self, expr: &Expr) -> Type {
        self.expr_types.get(&expr.span.start).cloned().unwrap_or(Type::Never)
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
            Type::Bool => self.context.bool_type().into(),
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

    fn call_panic(&mut self, name: &str, span: Span) -> GResult<()> {
        let f = self.runtime_fn(name, None, &[]);
        be(self.builder.build_call(f, &[], ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    fn call_panic_msg(&mut self, message: &str, span: Span) -> GResult<()> {
        let (ptr, len) = self.string_literal_bytes(message);
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f = self.runtime_fn("eris_panic", None, &[pt, i64t]);
        be(self.builder.build_call(f, &[ptr.into(), len.into()], ""), span)?;
        be(self.builder.build_unreachable(), span)?;
        Ok(())
    }

    /// Throw a runtime `Error` with the given message (never returns).
    fn call_throw_error(&mut self, message: &str, span: Span) -> GResult<()> {
        let (ptr, len) = self.string_literal_bytes(message);
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f = self.runtime_fn("eris_throw_error", None, &[pt, i64t]);
        be(self.builder.build_call(f, &[ptr.into(), len.into()], ""), span)?;
        be(self.builder.build_unreachable(), span)?;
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
            .ok_or_else(|| CodegenError {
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
        let leaves = self.leaf_types(ty).ok_or_else(|| CodegenError {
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
        Ok(VarInfo { ty: ty.clone(), slots })
    }

    fn zero_leaf(&self, ty: &Type, index: usize) -> GResult<BasicValueEnum<'ctx>> {
        let zero = self.zero_val(ty);
        let leaves = Self::flatten(&zero.val);
        leaves
            .get(index)
            .copied()
            .ok_or_else(|| CodegenError {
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
        let old = self.load_leaves(&var.ty, &var.slots, span)?;
        let old = TVal::plain(var.ty.clone(), old);
        self.store_leaves(&var.slots, &value.val, span)?;
        self.release_val(&old, span)
    }

    /// Load a variable's value as an owned temporary (heap references
    /// are retained).
    fn load_var(&mut self, var: &VarInfo<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        let val = self.load_leaves(&var.ty, &var.slots, span)?;
        let mut value = TVal::plain(var.ty.clone(), val);
        self.retain_val(&value, span)?;
        self.register_temp(&mut value);
        Ok(value)
    }

    /// Release the reference a variable currently holds (scope exit).
    fn release_var(&mut self, var: &VarInfo<'ctx>, span: Span) -> GResult<()> {
        let val = self.load_leaves(&var.ty, &var.slots, span)?;
        let value = TVal::plain(var.ty.clone(), val);
        self.release_val(&value, span)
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
        self.fn_scopes.push(HashMap::new());
        self.var_scopes.push(Scope::default());

        // Declare every top-level function up front (the checker allows
        // calls regardless of declaration order).
        let mut top_fns: HashMap<String, &'ast Function> = HashMap::new();
        for stmt in &program.body {
            if let StmtKind::FunctionDeclaration(f) = &stmt.kind {
                self.declare_function(f)?;
                if let Some(name) = &f.name {
                    top_fns.insert(name.name.clone(), f);
                }
            }
        }
        // Pre-create top-level variables as globals so function bodies
        // generated below can reference them; `main` fills in the
        // initializers in statement order.
        for stmt in &program.body {
            if let StmtKind::VariableDeclaration(decl) = &stmt.kind {
                for declarator in &decl.declarations {
                    let ty = self.declared_var_type(decl, declarator)?;
                    let gname = format!("eris_global_{}", declarator.name.name);
                    let var = self.make_var_slots(&ty, &declarator.name.name, declarator.span, Some(&gname))?;
                    self.globals.insert(declarator.name.name.clone(), var);
                }
            }
        }

        // The main function.
        let i32t = self.context.i32_type();
        let main_fn = self.module.add_function("main", i32t.fn_type(&[], false), None);
        let entry = self.context.append_basic_block(main_fn, "entry");
        self.builder.position_at_end(entry);
        self.current_fn = Some(main_fn);
        self.ret_ty = Type::Int32;

        for stmt in &program.body {
            if self.terminated() {
                break;
            }
            match &stmt.kind {
                StmtKind::FunctionDeclaration(f) => {
                    self.gen_function_body(f)?;
                }
                StmtKind::VariableDeclaration(decl) => {
                    for declarator in &decl.declarations {
                        if let Some(init) = &declarator.init {
                            self.begin_temp_frame();
                            let value = self.gen_expr(init)?;
                            let var = self.globals.get(&declarator.name.name).unwrap().clone();
                            let r = self.store_var(&var, value, declarator.span);
                            if !self.terminated() {
                                self.end_temp_frame(declarator.span)?;
                            } else {
                                self.close_temp_frame_noemit();
                            }
                            r?;
                        }
                    }
                }
                _ => self.gen_stmt(stmt)?,
            }
        }
        if !self.terminated() {
            be(self.builder.build_return(Some(&i32t.const_zero())), program.span)?;
        }
        self.current_fn = None;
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
            return Ok(resolve_type_expr(annotation));
        }
        if let Some(init) = &declarator.init {
            return Ok(self.expr_ty(init));
        }
        err(declarator.span, "cannot determine the variable's type")
    }

    /// (param names, param types, param defaults, return type)
    fn fn_signature(
        &mut self,
        f: &'ast Function,
    ) -> GResult<(Vec<String>, Vec<Type>, Vec<Option<&'ast Expr>>, Type)> {
        if f.is_async {
            return unsupported(f.span, "async functions");
        }
        let mut param_names = Vec::new();
        let mut param_tys = Vec::new();
        let mut param_defaults = Vec::new();
        for param in &f.params {
            if param.rest {
                return unsupported(param.span, "rest parameters");
            }
            let ty = if let Some(annotation) = &param.ty {
                resolve_type_expr(annotation)
            } else if let Some(default) = &param.default {
                self.expr_ty(default)
            } else {
                return err(
                    param.span,
                    format!("cannot determine the type of parameter `{}`", param.name.name),
                );
            };
            self.check_supported_type(&ty, param.span)?;
            param_names.push(param.name.name.clone());
            param_tys.push(ty);
            param_defaults.push(param.default.as_ref());
        }
        let ret = if let Some(annotation) = &f.return_type {
            resolve_type_expr(annotation)
        } else {
            self.infer_return_type(f)?
        };
        self.check_supported_type(&ret, f.span)?;
        Ok((param_names, param_tys, param_defaults, ret))
    }

    fn check_supported_type(&self, ty: &Type, span: Span) -> GResult<()> {
        match ty {
            t if is_numeric(t) || matches!(t, Type::Bool | Type::Void) || is_stringy(t) => Ok(()),
            Type::Null | Type::Never | Type::Error => Ok(()),
            Type::Array(elem) => self.check_supported_type(elem, span),
            Type::Nullable(inner) => self.check_supported_type(inner, span),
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
        let (param_names, param_tys, param_defaults, ret) = self.fn_signature(f)?;
        let llvm_name = format!("eris_fn_{}_{}", name.name, self.fn_counter);
        self.fn_counter += 1;
        let ty = self.llvm_fn_type(&param_tys, &ret);
        let info = FnInfo {
            llvm: self.module.add_function(&llvm_name, ty, None),
            param_names,
            param_tys,
            param_defaults,
            ret,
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
        // Save the enclosing generation state; the body is generated with
        // fresh variable scopes (no closure capture yet) but with the
        // function-scope chain of its declaration point.
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_ret = std::mem::replace(&mut self.ret_ty, info.ret.clone());
        let saved_out = self.ret_out.take();
        let saved_vars = std::mem::take(&mut self.var_scopes);
        let saved_loops = std::mem::take(&mut self.loop_stack);
        let saved_trys = std::mem::take(&mut self.try_stack);
        let saved_temps = std::mem::take(&mut self.temps);
        let saved_marks = std::mem::take(&mut self.temp_marks);

        let func = info.llvm;
        self.current_fn = Some(func);
        let entry = self.context.append_basic_block(func, "entry");
        self.builder.position_at_end(entry);
        self.var_scopes.push(Scope::default());

        // Bind parameters. Parameters are borrowed: retain each heap
        // value so the parameter variable owns a reference, which its
        // scope exit will release.
        let raw_params: Vec<BasicValueEnum<'ctx>> = func.get_param_iter().collect();
        let mut idx = 0usize;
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
            self.retain_val(&value, f.span)?;
            let var = self.make_var_slots(pty, pname, f.span, None)?;
            let zero = self.zero_val(pty);
            self.store_raw(&var, &zero, f.span)?;
            self.store_var(&var, value, f.span)?;
            self.var_scopes.last_mut().unwrap().insert(pname.clone(), var);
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
        self.current_fn = saved_fn;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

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
        let Some(target) = self.loop_stack.last().map(|l| (l.continue_bb, l.var_depth, l.temp_mark)) else {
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
        let f = self.runtime_fn("eris_throw", None, &[pt]);
        be(self.builder.build_call(f, &[obj.into()], ""), span)?;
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
            .ok_or_else(|| CodegenError { message: "setjmp returned no value".into(), span })?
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
            let bind_name = catch
                .param
                .as_ref()
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "\u{1}exc".to_string());
            self.var_scopes.last_mut().unwrap().insert(bind_name, var);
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
            _ => unsupported(span, "`for-of`/`for-in` over this type"),
        }
    }

    /// Bind the loop variable for a for-each loop: either a fresh
    /// variable in a new scope (declaration head) or an existing
    /// variable (expression head). Returns (scope_pushed, target var).
    fn for_each_target(
        &mut self,
        head: &'ast ForEachHead,
        elem_ty: &Type,
        span: Span,
    ) -> GResult<(bool, VarInfo<'ctx>)> {
        match head {
            ForEachHead::Declaration { name, ty, .. } => {
                let declared = ty
                    .as_ref()
                    .map(resolve_type_expr)
                    .unwrap_or_else(|| elem_ty.clone());
                self.var_scopes.push(Scope::default());
                let var = self.make_var_slots(&declared, &name.name, span, None)?;
                let zero = self.zero_val(&declared);
                self.store_raw(&var, &zero, span)?;
                self.var_scopes
                    .last_mut()
                    .unwrap()
                    .insert(name.name.clone(), var.clone());
                Ok((true, var))
            }
            ForEachHead::Expression(target) => {
                if let ExprKind::Identifier(ident) = &target.kind {
                    if let Some(var) = self.lookup_var(&ident.name) {
                        return Ok((false, var));
                    }
                }
                unsupported(span, "this `for-of`/`for-in` loop head")
            }
        }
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
        let (pushed, var) = self.for_each_target(head, &elem_ty, span)?;
        // Iteration state lives in a slot created here (executed once,
        // before the loop) rather than the entry block, so nested loops
        // never share it.
        let idx_slot = be(self.builder.build_alloca(i64t, "foreach.idx"), span)?;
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
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: incr_bb,
            var_depth: self.var_scopes.len(),
            temp_mark: self.temp_marks.last().copied().unwrap_or(0),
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
        let (pushed, var) = self.for_each_target(head, &Type::Int64, span)?;
        let idx_slot = be(self.builder.build_alloca(i64t, "forin.idx"), span)?;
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
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: incr_bb,
            var_depth: self.var_scopes.len(),
            temp_mark: self.temp_marks.last().copied().unwrap_or(0),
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
        let (pushed, var) = self.for_each_target(head, &Type::Char32, span)?;
        let pos_slot = be(self.builder.build_alloca(i64t, "foreach.pos"), span)?;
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
        self.loop_stack.push(LoopCtx {
            break_bb: end_bb,
            continue_bb: cond_bb,
            var_depth: self.var_scopes.len(),
            temp_mark: self.temp_marks.last().copied().unwrap_or(0),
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
            let ty = self.declared_var_type(decl, declarator)?;
            self.check_supported_type(&ty, declarator.span)?;
            let var = self.make_var_slots(&ty, &declarator.name.name, declarator.span, None)?;
            // Start from a defined (zero) value; the initializer, when
            // present, overwrites it below.
            let zero = self.zero_val(&ty);
            self.store_raw(&var, &zero, declarator.span)?;
            if let Some(init) = &declarator.init {
                let value = self.gen_expr(init)?;
                self.store_var(&var, value, declarator.span)?;
            }
            self.var_scopes
                .last_mut()
                .unwrap()
                .insert(declarator.name.name.clone(), var);
        }
        Ok(())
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
                    return Ok(self.reg_temp(v));
                }
                if self.lookup_fn(&ident.name).is_some() {
                    return unsupported(expr.span, "function values");
                }
                err(expr.span, format!("unknown identifier `{}`", ident.name))
            }
            ExprKind::This => unsupported(expr.span, "`this`"),
            ExprKind::Array(elements) => self.gen_array_literal(elements, expr),
            ExprKind::Object(_) => unsupported(expr.span, "object literals"),
            ExprKind::Function(_) | ExprKind::ArrowFunction { .. } => {
                unsupported(expr.span, "function expressions / closures")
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
                let v = self.gen_expr(consequent)?;
                self.store_result_slots(&slots, &result_ty, v, expr.span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
                }
                self.builder.position_at_end(else_bb);
                let v = self.gen_expr(alternate)?;
                self.store_result_slots(&slots, &result_ty, v, expr.span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
                }
                self.builder.position_at_end(end_bb);
                let v = self.load_result_slots(&slots, &result_ty, expr.span)?;
                Ok(v)
            }
            ExprKind::Call { callee, type_args: _, arguments, optional } => {
                self.gen_call(callee, arguments, *optional, expr)
            }
            ExprKind::Member { object, property, optional } => {
                self.gen_member(object, property, *optional, expr)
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
                let unwrapped = self.unwrap_nullable(value.clone(), inner);
                let text = self.to_string_val(unwrapped, span)?;
                let obj = self.expect_heap(&text, span)?;
                // Stored into the result slot borrowed: the merge
                // below retains afresh, and `text`'s own temporary is
                // released at frame end.
                self.store_leaves(&slots, &Val::Heap(obj), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(none_bb);
                let null_str = self.string_literal("null");
                self.store_leaves(&slots, &Val::Heap(null_str), span)?;
                be(self.builder.build_unconditional_branch(end_bb), span)?;
                self.builder.position_at_end(end_bb);
                let obj = be(self.builder.build_load(self.ptr_type(), slots[0], "tostr.out"), span)?
                    .into_pointer_value();
                self.call_retain(obj, span)?;
                return Ok(self.reg_temp(TVal::plain(Type::String, Val::Heap(obj))));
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
        // Element type: the checker's type for the whole literal when
        // available, else the join of the element types.
        let elem_ty = match self.expr_ty(expr) {
            Type::Array(elem) => Some(*elem),
            _ => None,
        };
        let mut values: Vec<TVal<'ctx>> = Vec::new();
        let mut elem_ty = elem_ty;
        for element in elements {
            match element {
                ArrayElement::Expression(e) => {
                    let v = self.gen_expr(e)?;
                    match &elem_ty {
                        None => elem_ty = Some(v.ty.clone()),
                        Some(want) => {
                            let v = self.convert(v, want, e.span)?;
                            values.push(v);
                            continue;
                        }
                    }
                    values.push(v);
                }
                ArrayElement::Spread(_) => return unsupported(expr.span, "spread elements"),
            }
        }
        let Some(elem_ty) = elem_ty else {
            return err(expr.span, "cannot infer the element type of an empty array literal");
        };
        self.check_supported_type(&Type::Array(Box::new(elem_ty.clone())), expr.span)?;
        let (_, kind) = elem_layout(&elem_ty).unwrap_or((8, 0));
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let arr = self
            .call_runtime(
                "eris_array_new",
                Some(pt),
                &[i64t, i64t],
                &[
                    self.context.i64_type().const_int(elem_layout(&elem_ty).map(|(sz, _)| sz).unwrap_or(8), false).into(),
                    self.context.i64_type().const_int(kind, false).into(),
                ],
                expr.span,
            )?
            .unwrap()
            .into_pointer_value();
        let arr_val = self.reg_temp(TVal::plain(Type::Array(Box::new(elem_ty.clone())), Val::Heap(arr)));
        let buf = self.entry_alloca_bytes(elem_layout(&elem_ty).map(|(sz, _)| sz.max(1) as u32).unwrap_or(8), "push.buf", expr.span)?;
        for v in values {
            let v = self.convert(v, &elem_ty, expr.span)?;
            self.store_element(&elem_ty, buf, &v, false, expr.span)?;
            self.consume_temp(&v);
            self.call_runtime(
                "eris_array_push",
                None,
                &[pt, pt],
                &[arr.into(), buf.into()],
                expr.span,
            )?;
        }
        Ok(arr_val)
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
        let obj = self.gen_expr(object)?;
        if optional {
            let Type::Nullable(inner) = obj.ty.clone() else {
                // Not actually nullable: plain access.
                return self.gen_member_on(obj, property, expr);
            };
            let result_ty = match property {
                // `.length` / `.message` have unambiguous shapes.
                MemberProperty::Identifier(_) => member_result_type(&inner, property)
                    .unwrap_or_else(|| self.expr_ty(expr)),
                // Computed access keeps the checker's (nullable) type.
                MemberProperty::Computed(_) => self.expr_ty(expr),
            };
            let present = self.nullable_present(&obj, expr.span)?;
            let slots = self.leaf_slots(&result_ty, "opt", expr.span)?;
            let some_bb = self.append_block("opt.some");
            let none_bb = self.append_block("opt.none");
            let end_bb = self.append_block("opt.end");
            be(self.builder.build_conditional_branch(present, some_bb, none_bb), expr.span)?;
            self.builder.position_at_end(some_bb);
            let unwrapped = self.unwrap_nullable(obj, &inner);
            let v = self.gen_member_on(unwrapped, property, expr)?;
            self.store_result_slots(&slots, &result_ty, v, expr.span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
            }
            self.builder.position_at_end(none_bb);
            let absent = self.zero_val(&result_ty);
            self.store_leaves(&slots, &absent.val, expr.span)?;
            be(self.builder.build_unconditional_branch(end_bb), expr.span)?;
            self.builder.position_at_end(end_bb);
            let v = self.load_result_slots(&slots, &result_ty, expr.span)?;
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
                _ => unsupported(span, &format!("property `.{}` as a value", name.name)),
            },
            MemberProperty::Computed(index) => {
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
                "Math" | "JSON" => {
                    return unsupported(span, &format!("`.{method}` (arrives with the std library, Phase 7)"));
                }
                _ => {}
            }
        }
        let obj = self.gen_expr(object)?;
        if optional {
            let Type::Nullable(inner) = obj.ty.clone() else {
                return self.dispatch_method(obj, method, arguments, expr).map(Some);
            };
            let result_ty = self.expr_ty(expr);
            let present = self.nullable_present(&obj, span)?;
            let slots = self.leaf_slots(&result_ty, "optcall", span)?;
            let some_bb = self.append_block("optcall.some");
            let none_bb = self.append_block("optcall.none");
            let end_bb = self.append_block("optcall.end");
            be(self.builder.build_conditional_branch(present, some_bb, none_bb), span)?;
            self.builder.position_at_end(some_bb);
            let unwrapped = self.unwrap_nullable(obj, &inner);
            let v = self.dispatch_method(unwrapped, method, arguments, expr)?;
            self.store_result_slots(&slots, &result_ty, v, span)?;
            if !self.terminated() {
                be(self.builder.build_unconditional_branch(end_bb), span)?;
            }
            self.builder.position_at_end(none_bb);
            let absent = self.zero_val(&result_ty);
            self.store_leaves(&slots, &absent.val, span)?;
            be(self.builder.build_unconditional_branch(end_bb), span)?;
            self.builder.position_at_end(end_bb);
            let v = self.load_result_slots(&slots, &result_ty, span)?;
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
            let a = args.get(i).ok_or_else(|| CodegenError {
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
            "replace" => {
                let (fp, fl) = arg_bytes(self, 0)?;
                let (tp, tl) = arg_bytes(self, 1)?;
                let obj = self
                    .call_runtime(
                        "eris_str_replace",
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
        let a = args.get(i).ok_or_else(|| CodegenError {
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
                let value = args.into_iter().next().ok_or_else(|| CodegenError {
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
        let needle = args.into_iter().next().ok_or_else(|| CodegenError {
            message: format!("missing argument for `.{method}`"),
            span,
        })?;
        let needle = self.convert(needle, elem, span)?;
        let arr = self.expect_heap(obj, span)?;
        let i64t = self.context.i64_type();
        let idx_slot = be(self.builder.build_alloca(i64t, "search.idx"), span)?;
        be(self.builder.build_store(idx_slot, i64t.const_int(u64::MAX, true)), span)?;
        let pos_slot = be(self.builder.build_alloca(i64t, "search.pos"), span)?;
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
        let slot = be(self.builder.build_alloca(self.context.bool_type(), "neq.out"), span)?;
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
        let acc_slot = be(self.builder.build_alloca(self.ptr_type(), "join.acc"), span)?;
        let empty = self.string_literal("");
        be(self.builder.build_store(acc_slot, empty), span)?;
        let pos_slot = be(self.builder.build_alloca(i64t, "join.pos"), span)?;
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
                    Some(ann) => resolve_type_expr(ann),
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
                        if *src_elem == elem {
                            let src_arr = self.expect_heap(&src_val, span)?;
                            let n = self.load_u64_at(src_arr, ARR_LEN_OFF, span)?;
                            let buf = self.entry_alloca_bytes(size.max(1) as u32, "newarr.buf", span)?;
                            let i_slot = be(self.builder.build_alloca(i64ty, "newarr.i"), span)?;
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
                    }
                }
                Ok(v)
            }
            "Map" | "Set" => unsupported(span, &format!("`new {}` (Phase 6)", name.name)),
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
            .ok_or_else(|| CodegenError { message: format!("intrinsic {name} not found"), span })?;
        let int_ty = self.int_type(ty);
        let decl = intrinsic
            .get_declaration(self.module, &[int_ty.into()])
            .ok_or_else(|| CodegenError { message: format!("intrinsic {name} declaration failed"), span })?;
        let call = be(self.builder.build_call(decl, &[lhs.into(), rhs.into()], "ovf.call"), span)?;
        let agg = call.try_as_basic_value().basic().ok_or_else(|| CodegenError {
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
            InstanceOf | In => return unsupported(span, "`instanceof`/`in`"),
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
                        .ok_or_else(|| CodegenError {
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
                let result_ty = promote_numeric(&l.ty, &r.ty).ok_or_else(|| CodegenError {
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
                let unwrapped = self.unwrap_nullable(l, &inner);
                self.store_result_slots(&slots, &result_ty, unwrapped, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(none_bb);
                let r = self.gen_expr(right)?;
                self.store_result_slots(&slots, &result_ty, r, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                self.load_result_slots(&slots, &result_ty, span)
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
                let r = self.gen_expr(right)?;
                let ri = self.expect_int(&r, span)?;
                be(self.builder.build_store(slot, ri), span)?;
                if !self.terminated() {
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
            _ => unsupported(span, "assignment to this property"),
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
        let ExprKind::Identifier(ident) = &callee.kind else {
            return unsupported(span, "calls through values (closures arrive in Phase 6)");
        };
        let Some(info) = self.lookup_fn(&ident.name) else {
            return err(span, format!("unknown function `{}` in codegen", ident.name));
        };
        // Evaluate arguments into flattened leaves, filling trailing
        // defaults; multi-leaf returns travel through out-parameters
        // placed first.
        let ret_leaves = self.leaf_types(&info.ret).unwrap_or_default();
        let mut args: Vec<inkwell::values::BasicMetadataValueEnum<'ctx>> = Vec::new();
        let out_slots = if ret_leaves.len() > 1 {
            let slots = self.leaf_slots(&info.ret, "ret", span)?;
            for slot in &slots {
                args.push((*slot).into());
            }
            Some(slots)
        } else {
            None
        };
        for (i, pty) in info.param_tys.iter().enumerate() {
            let value = match arguments.get(i) {
                Some(CallArgument::Expression(e)) => self.gen_expr(e)?,
                Some(CallArgument::Spread(_)) => {
                    return unsupported(span, "spread call arguments")
                }
                None => match info.param_defaults.get(i).copied().flatten() {
                    Some(default) => self.gen_expr(default)?,
                    None => {
                        return err(span, format!("missing argument for parameter `{}`", info.param_names[i]))
                    }
                },
            };
            let value = self.convert(value, pty, span)?;
            for leaf in Self::flatten(&value.val) {
                args.push(leaf.into());
            }
        }
        let call = be(self.builder.build_call(info.llvm, &args, "call"), span)?;
        match out_slots {
            Some(slots) => self.load_result_slots(&slots, &info.ret, span),
            None => match call.try_as_basic_value().basic() {
                Some(v) => {
                    let val = self.unflatten(&info.ret, &[v]);
                    let value = TVal::plain(info.ret.clone(), val);
                    Ok(self.reg_temp(value))
                }
                None => Ok(TVal::plain(Type::Void, Val::None)),
            },
        }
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

    fn print_value(&mut self, value: TVal<'ctx>, span: Span) -> GResult<()> {
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        match &value.ty {
            t if is_stringy(t) => {
                let (ptr, len) = self.str_bytes(&value, span)?;
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
            }
            Type::Array(_) => {
                let arr = self.expect_heap(&value, span)?;
                self.call_runtime("eris_print_array", None, &[pt], &[arr.into()], span)?;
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
                self.print_value(unwrapped, span)?;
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
        let program = eris_parser::parse("const o = { a: 1 };\nconsole.log(o);").expect("parse");
        let output = eris_checker::check_with_output(&program);
        assert!(output.errors.is_empty());
        let out = std::env::temp_dir().join("eris_codegen_test_unsupported.o");
        let result = compile_to_object(&program, &output, "test", &out);
        let errors = result.expect_err("object literals must be rejected");
        assert!(errors[0].message.contains("not supported in codegen yet"), "{}", errors[0].message);
    }
}
