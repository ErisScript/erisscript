//! ErisScript LLVM code generation (PLAN.md Phase 4, milestone M1).
//!
//! Like the rest of the Rust compiler, this crate is bootstrap-stage:
//! the end state (PLAN.md Phase 11) is a self-hosted compiler written
//! in ErisScript, with Rust eliminated entirely.
//!
//! STATUS: Covered in this phase (the v0.1 subset):
//! - int (all widths, signed/unsigned, `usize`), float32/64, bool and
//!   char32 literals and variables; `let`/`const` locals, parameters,
//!   assignment and compound assignment, `++`/`--`;
//! - arithmetic with the SPEC's Rust/C semantics (integer division
//!   truncates, `%` keeps the dividend's sign — LLVM `sdiv`/`srem` do
//!   exactly this), comparisons, bitwise/shift operators, `**`;
//! - debug-build arithmetic checks: integer add/sub/mul/negate and `**`
//!   use the LLVM overflow intrinsics, division/remainder check for a
//!   zero divisor (and the signed `MIN / -1` case); a failed check calls
//!   the runtime panic and the program exits non-zero;
//! - short-circuit `&&` / `||` / `&&=` / `||=`, the conditional operator,
//!   `if`/`else`, `while`, `do-while`, classic `for`, `break`/`continue`;
//! - function declarations (including recursion, nested declarations,
//!   default parameter values, string parameters and returns) and calls;
//! - string literals, template literals, string concatenation with `+`
//!   (the non-string primitive operand is converted), string `===`/`!==`
//!   and ordering, and the `.length` member on strings;
//! - `console.log` / `console.error` / `console.warn` for primitive and
//!   string values;
//! - top-level statements run in a generated `main` (exit code 0);
//!   top-level variables are LLVM globals so functions can use them.
//!
//! Deferred — each produces a clear "not supported in Phase 4" codegen
//! error rather than a panic: arrays, objects, tuples, Map/Set, classes,
//! closures and function values, async/await, try/catch and throw,
//! `for-of`/`for-in`, nullable (`T?`) values and `??`/`?.`, `Math.*`,
//! `JSON.*`, member/index access other than string `.length`, and string
//! method calls.
//!
//! Value representation: scalars are plain LLVM values; strings travel as
//! a `(ptr, len)` pair — two parameters where a string is passed, and two
//! hidden out-parameters where a string is returned. Strings produced at
//! runtime are leaked until Phase 5 adds reference counting.

use eris_checker::{CheckOutput, Type};
use eris_lexer::Span;
use eris_parser::{
    AssignmentOperator, BinaryOperator, CallArgument, Expr, ExprKind, ForInit, Function,
    Literal, LogicalOperator, MemberProperty, Program, Stmt, StmtKind, TypeExpr, TypeExprKind,
    UnaryOperator, UpdateOperator, VariableDeclaration,
};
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
    BasicMetadataValueEnum, BasicValueEnum, FunctionValue, IntValue,
    PointerValue,
};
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
    err(span, format!("{what} is not supported in Phase 4 codegen yet"))
}

fn be<T>(result: Result<T, inkwell::builder::BuilderError>, span: Span) -> GResult<T> {
    result.map_err(|e| CodegenError {
        message: format!("LLVM builder error: {e}"),
        span,
    })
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
        current_fn: None,
        ret_ty: Type::Void,
        ret_str_out: None,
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

// ======================================================================
// Values and variables
// ======================================================================

/// A generated value. Strings are a (pointer, length) pair; `None` is the
/// value of a `void` expression.
#[derive(Debug, Clone)]
enum Val<'ctx> {
    Scalar(BasicValueEnum<'ctx>),
    Str { ptr: PointerValue<'ctx>, len: IntValue<'ctx> },
    None,
}

#[derive(Debug, Clone)]
struct TVal<'ctx> {
    ty: Type,
    val: Val<'ctx>,
}

#[derive(Debug, Clone)]
struct VarInfo<'ctx> {
    ty: Type,
    ptr_slot: PointerValue<'ctx>,
    len_slot: Option<PointerValue<'ctx>>,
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
}

struct Gen<'ctx, 'ast> {
    context: &'ctx Context,
    module: &'ast Module<'ctx>,
    builder: &'ast Builder<'ctx>,
    expr_types: &'ast HashMap<usize, Type>,
    var_scopes: Vec<HashMap<String, VarInfo<'ctx>>>,
    fn_scopes: Vec<HashMap<String, FnInfo<'ctx, 'ast>>>,
    globals: HashMap<String, VarInfo<'ctx>>,
    loop_stack: Vec<LoopCtx<'ctx>>,
    current_fn: Option<FunctionValue<'ctx>>,
    ret_ty: Type,
    ret_str_out: Option<(PointerValue<'ctx>, PointerValue<'ctx>)>,
    str_counter: u32,
    fn_counter: u32,
    runtime_fns: HashMap<String, FunctionValue<'ctx>>,
    /// Debug-build arithmetic checks (SPEC: Rust-style checked arithmetic
    /// in debug builds). Phase 4 always builds in debug mode.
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

    /// LLVM type for a scalar (non-string) ErisScript type.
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

    fn zero_scalar(&self, ty: &Type) -> GResult<BasicValueEnum<'ctx>> {
        match ty {
            Type::Bool => Ok(self.context.bool_type().const_zero().into()),
            t if is_int(t) => Ok(self.int_type(t).const_zero().into()),
            Type::Float32 => Ok(self.context.f32_type().const_zero().into()),
            Type::Float64 => Ok(self.context.f64_type().const_zero().into()),
            Type::Null | Type::Never => Ok(self.context.i64_type().const_zero().into()),
            _ => err(Span { start: 0, end: 0, line: 0, col: 0 }, format!("type `{ty}` has no scalar representation")),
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
        let (ptr, len) = self.string_literal(message);
        let pt = self.ptr_type().into();
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f = self.runtime_fn("eris_panic", None, &[pt, i64t]);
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
    // String literals and slots
    // ------------------------------------------------------------------

    fn string_literal(&mut self, s: &str) -> (PointerValue<'ctx>, IntValue<'ctx>) {
        let bytes = s.as_bytes();
        let init = self.context.const_string(bytes, true);
        let array_ty = init.get_type();
        let name = format!(".str.{}", self.str_counter);
        self.str_counter += 1;
        let global = self.module.add_global(array_ty, None, &name);
        global.set_initializer(&init);
        global.set_constant(true);
        global.set_linkage(Linkage::Private);
        (global.as_pointer_value(), self.context.i64_type().const_int(bytes.len() as u64, false))
    }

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
            _ => return err(span, "internal: unsupported alloca type"),
        };
        Ok(slot)
    }

    fn str_out_slots(&self, span: Span) -> GResult<(PointerValue<'ctx>, PointerValue<'ctx>)> {
        let ptr_slot = self.entry_alloca(self.ptr_type().into(), "str.ptr", span)?;
        let len_slot = self.entry_alloca(self.context.i64_type().into(), "str.len", span)?;
        Ok((ptr_slot, len_slot))
    }

    // ------------------------------------------------------------------
    // Variables
    // ------------------------------------------------------------------

    fn lookup_var(&self, name: &str) -> Option<VarInfo<'ctx>> {
        for scope in self.var_scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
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
        if is_stringy(ty) {
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let lt: BasicTypeEnum<'ctx> = self.context.i64_type().into();
            let (ptr_slot, len_slot) = match global {
                Some(gname) => {
                    let gp = self.module.add_global(self.ptr_type(), None, &format!("{gname}.ptr"));
                    gp.set_initializer(&self.ptr_type().const_null());
                    let gl = self.module.add_global(self.context.i64_type(), None, &format!("{gname}.len"));
                    gl.set_initializer(&self.context.i64_type().const_zero());
                    (gp.as_pointer_value(), gl.as_pointer_value())
                }
                None => (self.entry_alloca(pt, name, span)?, self.entry_alloca(lt, name, span)?),
            };
            Ok(VarInfo { ty: ty.clone(), ptr_slot, len_slot: Some(len_slot) })
        } else {
            let scalar = self
                .scalar_type(ty)
                .ok_or_else(|| CodegenError {
                    message: format!("type `{ty}` is not supported in Phase 4 codegen yet"),
                    span,
                })?;
            let slot = match global {
                Some(gname) => {
                    let g = match scalar {
                        BasicTypeEnum::IntType(t) => self.module.add_global(t, None, gname),
                        BasicTypeEnum::FloatType(t) => self.module.add_global(t, None, gname),
                        BasicTypeEnum::PointerType(t) => self.module.add_global(t, None, gname),
                        _ => return err(span, "internal: bad global type"),
                    };
                    g.set_initializer(&self.zero_scalar(ty)?);
                    g.as_pointer_value()
                }
                None => self.entry_alloca(scalar, name, span)?,
            };
            Ok(VarInfo { ty: ty.clone(), ptr_slot: slot, len_slot: None })
        }
    }

    fn store_var(&mut self, var: &VarInfo<'ctx>, value: TVal<'ctx>, span: Span) -> GResult<()> {
        let value = self.convert(value, &var.ty, span)?;
        match value.val {
            Val::Str { ptr, len } => {
                be(self.builder.build_store(var.ptr_slot, ptr), span)?;
                be(self.builder.build_store(var.len_slot.unwrap(), len), span)?;
            }
            Val::Scalar(v) => {
                be(self.builder.build_store(var.ptr_slot, v), span)?;
            }
            Val::None => {}
        }
        Ok(())
    }

    fn load_var(&mut self, var: &VarInfo<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        if is_stringy(&var.ty) {
            let ptr = be(
                self.builder.build_load(self.ptr_type(), var.ptr_slot, "str.ptr"),
                span,
            )?
            .into_pointer_value();
            let len = be(
                self.builder.build_load(self.context.i64_type(), var.len_slot.unwrap(), "str.len"),
                span,
            )?
            .into_int_value();
            Ok(TVal { ty: var.ty.clone(), val: Val::Str { ptr, len } })
        } else {
            let ty = self.scalar_type(&var.ty).unwrap();
            let v = be(self.builder.build_load(ty, var.ptr_slot, "load"), span)?;
            Ok(TVal { ty: var.ty.clone(), val: Val::Scalar(v) })
        }
    }

    // ------------------------------------------------------------------
    // Conversions
    // ------------------------------------------------------------------

    fn convert(&mut self, value: TVal<'ctx>, target: &Type, span: Span) -> GResult<TVal<'ctx>> {
        let source = value.ty.clone();
        if source == *target || source == Type::Never {
            if source == Type::Never {
                // A diverging expression (e.g. a call that never returns);
                // materialise a zero of the target type.
                if is_stringy(target) {
                    let (ptr, _len) = self.string_literal("");
                    let _ = ptr;
                    return Ok(TVal {
                        ty: target.clone(),
                        val: Val::Str { ptr: self.ptr_type().const_null(), len: self.context.i64_type().const_zero() },
                    });
                }
                if *target == Type::Void {
                    return Ok(TVal { ty: target.clone(), val: Val::None });
                }
                return Ok(TVal { ty: target.clone(), val: Val::Scalar(self.zero_scalar(target)?) });
            }
            return Ok(value);
        }
        match (&value.val, &source, target) {
            (Val::Str { .. }, s, t) if is_stringy(s) && is_stringy(t) => {
                Ok(TVal { ty: target.clone(), val: value.val })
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
                Ok(TVal { ty: target.clone(), val: Val::Scalar(out) })
            }
            (Val::Scalar(v), Type::Bool, t) if is_int(t) => {
                let zext = be(
                    self.builder.build_int_z_extend(v.into_int_value(), self.int_type(t), "bool2int"),
                    span,
                )?;
                Ok(TVal { ty: target.clone(), val: Val::Scalar(zext.into()) })
            }
            _ => err(
                span,
                format!("conversion from `{source}` to `{target}` is not supported in Phase 4 codegen yet"),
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
}

// ======================================================================
// Program, functions, statements
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    fn generate(&mut self, program: &'ast Program) -> GResult<()> {
        self.fn_scopes.push(HashMap::new());
        self.var_scopes.push(HashMap::new());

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
                            let value = self.gen_expr(init)?;
                            let var = self.globals.get(&declarator.name.name).unwrap().clone();
                            self.store_var(&var, value, declarator.span)?;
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
            Type::Null | Type::Never => Ok(()),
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
                    } else if prev == Type::Null {
                        Type::nullable(ty)
                    } else if ty == Type::Null {
                        Type::nullable(prev)
                    } else if let Some(promoted) = promote_numeric(&prev, &ty) {
                        promoted
                    } else if is_stringy(&prev) && is_stringy(&ty) {
                        Type::StringView
                    } else {
                        return err(expr.span, "cannot infer one return type for this function");
                    }
                }
            });
        }
        Ok(result.unwrap_or(Type::Void))
    }

    fn llvm_fn_type(&self, param_tys: &[Type], ret: &Type) -> FunctionType<'ctx> {
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let lt: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let mut params: Vec<inkwell::types::BasicMetadataTypeEnum<'ctx>> = Vec::new();
        if is_stringy(ret) {
            params.push(pt.into());
            params.push(pt.into());
        }
        for ty in param_tys {
            if is_stringy(ty) {
                params.push(pt.into());
                params.push(lt.into());
            } else {
                params.push(self.scalar_type(ty).unwrap().into());
            }
        }
        if is_stringy(ret) || *ret == Type::Void {
            self.context.void_type().fn_type(&params, false)
        } else {
            match self.scalar_type(ret).unwrap() {
                BasicTypeEnum::IntType(t) => t.fn_type(&params, false),
                BasicTypeEnum::FloatType(t) => t.fn_type(&params, false),
                BasicTypeEnum::PointerType(t) => t.fn_type(&params, false),
                _ => unreachable!(),
            }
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
        // fresh variable scopes (no closure capture in Phase 4) but with
        // the function-scope chain of its declaration point.
        let saved_block = self.builder.get_insert_block();
        let saved_fn = self.current_fn;
        let saved_ret = std::mem::replace(&mut self.ret_ty, info.ret.clone());
        let saved_out = self.ret_str_out.take();
        let saved_vars = std::mem::take(&mut self.var_scopes);
        let saved_loops = std::mem::take(&mut self.loop_stack);

        let func = info.llvm;
        self.current_fn = Some(func);
        let entry = self.context.append_basic_block(func, "entry");
        self.builder.position_at_end(entry);
        self.var_scopes.push(HashMap::new());

        // Bind parameters.
        let raw_params: Vec<BasicValueEnum<'ctx>> = func.get_param_iter().collect();
        let mut idx = 0usize;
        if is_stringy(&info.ret) {
            let out_ptr = raw_params[idx].into_pointer_value();
            idx += 1;
            let out_len = raw_params[idx].into_pointer_value();
            idx += 1;
            self.ret_str_out = Some((out_ptr, out_len));
        }
        for (pname, pty) in info.param_names.iter().zip(info.param_tys.iter()) {
            let var = self.make_var_slots(pty, pname, f.span, None)?;
            let value = if is_stringy(pty) {
                let ptr = raw_params[idx].into_pointer_value();
                idx += 1;
                let len = raw_params[idx].into_int_value();
                idx += 1;
                TVal { ty: pty.clone(), val: Val::Str { ptr, len } }
            } else {
                let v = raw_params[idx];
                idx += 1;
                TVal { ty: pty.clone(), val: Val::Scalar(v) }
            };
            self.store_var(&var, value, f.span)?;
            self.var_scopes.last_mut().unwrap().insert(pname.clone(), var);
        }

        self.gen_block(&f.body)?;

        if !self.terminated() {
            if info.ret == Type::Void || is_stringy(&info.ret) {
                if info.ret != Type::Void {
                    // Fell off the end of a value-returning function.
                    self.call_panic_msg("function ended without returning a value", f.span)?;
                } else {
                    be(self.builder.build_return(None), f.span)?;
                }
            } else {
                self.call_panic_msg("function ended without returning a value", f.span)?;
            }
        }

        // Restore the enclosing state.
        self.var_scopes = saved_vars;
        self.loop_stack = saved_loops;
        self.ret_ty = saved_ret;
        self.ret_str_out = saved_out;
        self.current_fn = saved_fn;
        if let Some(block) = saved_block {
            self.builder.position_at_end(block);
        }
        Ok(())
    }

    fn gen_block(&mut self, stmts: &'ast [Stmt]) -> GResult<()> {
        self.var_scopes.push(HashMap::new());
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
        self.var_scopes.pop();
        self.fn_scopes.pop();
        Ok(())
    }

    fn gen_stmt(&mut self, stmt: &'ast Stmt) -> GResult<()> {
        match &stmt.kind {
            StmtKind::Empty => Ok(()),
            StmtKind::Block(stmts) => self.gen_block(stmts),
            StmtKind::Expression(expr) => {
                self.gen_expr(expr)?;
                Ok(())
            }
            StmtKind::VariableDeclaration(decl) => self.gen_var_decl(decl, false),
            StmtKind::FunctionDeclaration(f) => self.gen_function_body(f),
            StmtKind::Return(value) => self.gen_return(value.as_ref(), stmt.span),
            StmtKind::If { condition, consequent, alternate } => {
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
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
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                self.builder.position_at_end(body_bb);
                self.loop_stack.push(LoopCtx { break_bb: end_bb, continue_bb: cond_bb });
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
                self.loop_stack.push(LoopCtx { break_bb: end_bb, continue_bb: cond_bb });
                let result = self.gen_stmt(body);
                self.loop_stack.pop();
                result?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                }
                self.builder.position_at_end(cond_bb);
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                self.builder.position_at_end(end_bb);
                Ok(())
            }
            StmtKind::For { init, condition, update, body } => {
                self.var_scopes.push(HashMap::new());
                self.fn_scopes.push(HashMap::new());
                if let Some(init) = init {
                    match &**init {
                        ForInit::VariableDeclaration(decl) => self.gen_var_decl(decl, false)?,
                        ForInit::Expression(expr) => {
                            self.gen_expr(expr)?;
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
                        let cond = self.gen_expr(condition)?;
                        let cond = self.expect_int(&cond, condition.span)?;
                        be(self.builder.build_conditional_branch(cond, body_bb, end_bb), stmt.span)?;
                    }
                    None => {
                        be(self.builder.build_unconditional_branch(body_bb), stmt.span)?;
                    }
                }
                self.builder.position_at_end(body_bb);
                self.loop_stack.push(LoopCtx { break_bb: end_bb, continue_bb: update_bb });
                let result = self.gen_stmt(body);
                self.loop_stack.pop();
                result?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(update_bb), stmt.span)?;
                }
                self.builder.position_at_end(update_bb);
                if let Some(update) = update {
                    self.gen_expr(update)?;
                }
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(cond_bb), stmt.span)?;
                }
                self.builder.position_at_end(end_bb);
                self.var_scopes.pop();
                self.fn_scopes.pop();
                Ok(())
            }
            StmtKind::ForEach { .. } => unsupported(stmt.span, "`for-of`/`for-in` loops"),
            StmtKind::Break(_) => {
                let target = self
                    .loop_stack
                    .last()
                    .ok_or_else(|| CodegenError { message: "`break` outside of a loop".into(), span: stmt.span })?
                    .break_bb;
                be(self.builder.build_unconditional_branch(target), stmt.span)?;
                Ok(())
            }
            StmtKind::Continue(_) => {
                let target = self
                    .loop_stack
                    .last()
                    .ok_or_else(|| CodegenError { message: "`continue` outside of a loop".into(), span: stmt.span })?
                    .continue_bb;
                be(self.builder.build_unconditional_branch(target), stmt.span)?;
                Ok(())
            }
            StmtKind::Throw(_) => unsupported(stmt.span, "`throw` (exceptions land in Phase 5)"),
            StmtKind::Try { .. } => unsupported(stmt.span, "`try`/`catch` (exceptions land in Phase 5)"),
        }
    }

    fn gen_var_decl(&mut self, decl: &'ast VariableDeclaration, _global: bool) -> GResult<()> {
        for declarator in &decl.declarations {
            let ty = self.declared_var_type(decl, declarator)?;
            self.check_supported_type(&ty, declarator.span)?;
            let var = self.make_var_slots(&ty, &declarator.name.name, declarator.span, None)?;
            // Start from a defined (zero) value; the initializer, when
            // present, overwrites it below.
            let zero = if is_stringy(&ty) {
                TVal {
                    ty: ty.clone(),
                    val: Val::Str {
                        ptr: self.ptr_type().const_null(),
                        len: self.context.i64_type().const_zero(),
                    },
                }
            } else {
                TVal { ty: ty.clone(), val: Val::Scalar(self.zero_scalar(&ty)?) }
            };
            self.store_var(&var, zero, declarator.span)?;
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

    fn gen_return(&mut self, value: Option<&'ast Expr>, span: Span) -> GResult<()> {
        let ret_ty = self.ret_ty.clone();
        if is_stringy(&ret_ty) {
            let (out_ptr, out_len) = self.ret_str_out.unwrap();
            match value {
                Some(expr) => {
                    let v = self.gen_expr(expr)?;
                    let v = self.convert(v, &ret_ty, span)?;
                    match v.val {
                        Val::Str { ptr, len } => {
                            be(self.builder.build_store(out_ptr, ptr), span)?;
                            be(self.builder.build_store(out_len, len), span)?;
                        }
                        _ => return err(span, "internal: string return without a string value"),
                    }
                }
                None => {
                    let (ptr, len) = self.string_literal("");
                    be(self.builder.build_store(out_ptr, ptr), span)?;
                    be(self.builder.build_store(out_len, len), span)?;
                }
            }
            be(self.builder.build_return(None), span)?;
            return Ok(());
        }
        match (value, &ret_ty) {
            (None, _) | (_, Type::Void) => {
                be(self.builder.build_return(None), span)?;
            }
            (Some(expr), ty) => {
                let v = self.gen_expr(expr)?;
                let v = self.convert(v, ty, span)?;
                let scalar = self.expect_scalar(&v, span)?;
                be(self.builder.build_return(Some(&scalar)), span)?;
            }
        }
        Ok(())
    }
}

// ======================================================================
// Expressions
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    fn gen_expr(&mut self, expr: &'ast Expr) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Literal(literal) => self.gen_literal(literal, expr),
            ExprKind::Identifier(ident) => {
                if let Some(var) = self.lookup_var(&ident.name) {
                    self.load_var(&var, span)
                } else if self.lookup_fn(&ident.name).is_some() {
                    unsupported(span, "function values (closures land in Phase 6)")
                } else {
                    err(span, format!("unknown name `{}` in codegen", ident.name))
                }
            }
            ExprKind::Template { parts, expressions } => {
                let mut acc = {
                    let (ptr, len) = self.string_literal(&parts[0]);
                    TVal { ty: Type::String, val: Val::Str { ptr, len } }
                };
                for (i, sub) in expressions.iter().enumerate() {
                    let value = self.gen_expr(sub)?;
                    let s = self.to_string_val(value, sub.span)?;
                    acc = self.str_concat(acc, s, span)?;
                    let (ptr, len) = self.string_literal(&parts[i + 1]);
                    let part = TVal { ty: Type::String, val: Val::Str { ptr, len } };
                    acc = self.str_concat(acc, part, span)?;
                }
                Ok(acc)
            }
            ExprKind::Unary { operator, argument } => self.gen_unary(*operator, argument, span),
            ExprKind::Update { operator, argument, prefix } => {
                self.gen_update(*operator, argument, *prefix, span)
            }
            ExprKind::Binary { operator, left, right } => {
                self.gen_binary(*operator, left, right, expr)
            }
            ExprKind::Logical { operator, left, right } => {
                self.gen_logical(*operator, left, right, span)
            }
            ExprKind::Assignment { operator, target, value } => {
                self.gen_assignment(*operator, target, value, span)
            }
            ExprKind::Conditional { condition, consequent, alternate } => {
                // The conditional's own expr_types entry can be
                // overwritten by an enclosing expression sharing its
                // start offset, so join the branch types directly (the
                // branch roots' entries are reliable).
                let result_ty = join_types(&self.expr_ty(consequent), &self.expr_ty(alternate))
                    .unwrap_or_else(|| self.expr_ty(expr));
                let cond = self.gen_expr(condition)?;
                let cond = self.expect_int(&cond, condition.span)?;
                // Result slots (a string result needs a pair).
                let (scalar_slot, str_slots) = if is_stringy(&result_ty) {
                    (None, Some(self.str_out_slots(span)?))
                } else if result_ty == Type::Void {
                    (None, None)
                } else {
                    let ty = self.scalar_type(&result_ty).ok_or_else(|| CodegenError {
                        message: format!("type `{result_ty}` is not supported in Phase 4 codegen yet"),
                        span,
                    })?;
                    (Some(self.entry_alloca(ty, "cond", span)?), None)
                };
                let then_bb = self.append_block("cond.then");
                let else_bb = self.append_block("cond.else");
                let end_bb = self.append_block("cond.end");
                be(self.builder.build_conditional_branch(cond, then_bb, else_bb), span)?;
                self.builder.position_at_end(then_bb);
                let v = self.gen_expr(consequent)?;
                self.store_result_slot(&result_ty, scalar_slot, &str_slots, v, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(else_bb);
                let v = self.gen_expr(alternate)?;
                self.store_result_slot(&result_ty, scalar_slot, &str_slots, v, span)?;
                if !self.terminated() {
                    be(self.builder.build_unconditional_branch(end_bb), span)?;
                }
                self.builder.position_at_end(end_bb);
                match (scalar_slot, str_slots) {
                    (Some(slot), _) => {
                        let ty = self.scalar_type(&result_ty).unwrap();
                        let v = be(self.builder.build_load(ty, slot, "cond.val"), span)?;
                        Ok(TVal { ty: result_ty, val: Val::Scalar(v) })
                    }
                    (None, Some((ps, ls))) => {
                        let ptr = be(self.builder.build_load(self.ptr_type(), ps, "cond.ptr"), span)?
                            .into_pointer_value();
                        let len = be(self.builder.build_load(self.context.i64_type(), ls, "cond.len"), span)?
                            .into_int_value();
                        Ok(TVal { ty: result_ty, val: Val::Str { ptr, len } })
                    }
                    (None, None) => Ok(TVal { ty: result_ty, val: Val::None }),
                }
            }
            ExprKind::Call { callee, arguments, optional, .. } => {
                if *optional {
                    return unsupported(span, "optional calls (`?.()`)");
                }
                self.gen_call(callee, arguments, span)
            }
            ExprKind::Member { object, property, optional } => {
                if *optional {
                    return unsupported(span, "optional chaining (`?.`)");
                }
                // The object's own type comes from the generated value:
                // expr_types entries for a member's object are overwritten
                // by the member expression itself (same start offset).
                let obj = self.gen_expr(object)?;
                if is_stringy(&obj.ty) {
                    if let MemberProperty::Identifier(name) = property {
                        if name.name == "length" {
                            return match obj.val {
                                Val::Str { len, .. } => Ok(TVal {
                                    ty: Type::Int64,
                                    val: Val::Scalar(len.into()),
                                }),
                                _ => err(span, "internal: string value without a length"),
                            };
                        }
                    }
                }
                unsupported(span, "member access other than string `.length`")
            }
            ExprKind::Array(_) => unsupported(span, "arrays"),
            ExprKind::Object(_) => unsupported(span, "object literals"),
            ExprKind::Function(_) | ExprKind::ArrowFunction { .. } => {
                unsupported(span, "function values (closures land in Phase 6)")
            }
            ExprKind::New { .. } => unsupported(span, "`new` expressions"),
            ExprKind::This => unsupported(span, "`this` (classes land in Phase 6)"),
        }
    }

    fn store_result_slot(
        &mut self,
        ty: &Type,
        scalar_slot: Option<PointerValue<'ctx>>,
        str_slots: &Option<(PointerValue<'ctx>, PointerValue<'ctx>)>,
        value: TVal<'ctx>,
        span: Span,
    ) -> GResult<()> {
        let value = self.convert(value, ty, span)?;
        match value.val {
            Val::Str { ptr, len } => {
                let (ps, ls) = str_slots.unwrap();
                be(self.builder.build_store(ps, ptr), span)?;
                be(self.builder.build_store(ls, len), span)?;
            }
            Val::Scalar(v) => {
                if let Some(slot) = scalar_slot {
                    be(self.builder.build_store(slot, v), span)?;
                }
            }
            Val::None => {}
        }
        Ok(())
    }

    fn gen_literal(&mut self, literal: &Literal, expr: &Expr) -> GResult<TVal<'ctx>> {
        let span = expr.span;
        let _ = span;
        // NOTE: the checker's expr_types map is keyed by span start, and a
        // literal shares its start offset with any enclosing expression
        // that begins with it (`3` in `3 < 5`), whose type overwrites the
        // literal's entry. So literals always generate at their *natural*
        // type here; the consuming construct (variable store, return,
        // argument passing, binary operation) converts to the context
        // type the checker adapted the literal to.
        let ty = match literal {
            Literal::Int(_) => Type::Int64,
            Literal::Float(_) => Type::Float64,
            Literal::String(_) => Type::String,
            Literal::Bool(_) => Type::Bool,
            Literal::Null => Type::Null,
        };
        match literal {
            Literal::Int(raw) => {
                if is_float(&ty) {
                    let value = parse_int_literal_as_f64(raw);
                    let v = if ty == Type::Float32 {
                        self.context.f32_type().const_float(value).into()
                    } else {
                        self.context.f64_type().const_float(value).into()
                    };
                    return Ok(TVal { ty, val: Val::Scalar(v) });
                }
                let value = parse_int_literal(raw);
                let it = self.int_type(&ty);
                let v = if int_width(&ty) == 128 {
                    it.const_int_arbitrary_precision(&[value as u64, (value >> 64) as u64])
                } else {
                    it.const_int(value as u64, false)
                };
                Ok(TVal { ty, val: Val::Scalar(v.into()) })
            }
            Literal::Float(raw) => {
                let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
                let value: f64 = cleaned.parse().unwrap_or(0.0);
                let v = if ty == Type::Float32 {
                    self.context.f32_type().const_float(value).into()
                } else {
                    self.context.f64_type().const_float(value).into()
                };
                Ok(TVal { ty, val: Val::Scalar(v) })
            }
            Literal::String(s) => {
                let (ptr, len) = self.string_literal(s);
                let ty = if is_stringy(&ty) { ty } else { Type::String };
                Ok(TVal { ty, val: Val::Str { ptr, len } })
            }
            Literal::Bool(b) => Ok(TVal {
                ty: Type::Bool,
                val: Val::Scalar(self.context.bool_type().const_int(*b as u64, false).into()),
            }),
            Literal::Null => Ok(TVal {
                ty: Type::Null,
                val: Val::Scalar(self.context.i64_type().const_zero().into()),
            }),
        }
    }

    // ------------------------------------------------------------------
    // Strings
    // ------------------------------------------------------------------

    fn str_concat(&mut self, a: TVal<'ctx>, b: TVal<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        let (a_ptr, a_len) = match a.val { Val::Str { ptr, len } => (ptr, len), _ => return err(span, "internal: concat of non-string") };
        let (b_ptr, b_len) = match b.val { Val::Str { ptr, len } => (ptr, len), _ => return err(span, "internal: concat of non-string") };
        let (out_ptr, out_len) = self.str_out_slots(span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let lt: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        self.call_runtime(
            "eris_str_concat",
            None,
            &[pt, lt, pt, lt, pt, pt],
            &[a_ptr.into(), a_len.into(), b_ptr.into(), b_len.into(), out_ptr.into(), out_len.into()],
            span,
        )?;
        let ptr = be(self.builder.build_load(self.ptr_type(), out_ptr, "concat.ptr"), span)?.into_pointer_value();
        let len = be(self.builder.build_load(self.context.i64_type(), out_len, "concat.len"), span)?.into_int_value();
        Ok(TVal { ty: Type::String, val: Val::Str { ptr, len } })
    }

    /// Convert a primitive value to its string form (the conversion JS
    /// performs for template substitutions and string `+`).
    fn to_string_val(&mut self, value: TVal<'ctx>, span: Span) -> GResult<TVal<'ctx>> {
        if is_stringy(&value.ty) {
            return Ok(TVal { ty: Type::String, val: value.val });
        }
        let (fn_name, arg): (&str, BasicMetadataValueEnum<'ctx>) = match &value.ty {
            t if is_signed_int(t) || *t == Type::Char32 => {
                let v = self.expect_int(&value, span)?;
                let name = if *t == Type::Char32 {
                    "eris_char_to_string"
                } else if int_width(t) == 128 {
                    "eris_i128_to_string"
                } else {
                    "eris_i64_to_string"
                };
                let arg = if int_width(t) == 128 || *t == Type::Char32 {
                    v.into()
                } else {
                    be(self.builder.build_int_s_extend(v, self.context.i64_type(), "ext"), span)?.into()
                };
                (name, arg)
            }
            t if is_unsigned_int(t) => {
                let v = self.expect_int(&value, span)?;
                let name = if int_width(t) == 128 { "eris_u128_to_string" } else { "eris_u64_to_string" };
                let arg = if int_width(t) == 128 {
                    v.into()
                } else {
                    be(self.builder.build_int_z_extend(v, self.context.i64_type(), "ext"), span)?.into()
                };
                (name, arg)
            }
            t if is_float(t) => {
                let v = self.expect_scalar(&value, span)?.into_float_value();
                let arg = if *t == Type::Float32 {
                    be(self.builder.build_float_ext(v, self.context.f64_type(), "fext"), span)?.into()
                } else {
                    v.into()
                };
                ("eris_f64_to_string", arg)
            }
            Type::Bool => {
                let v = self.expect_int(&value, span)?;
                let arg = be(
                    self.builder.build_int_z_extend(v, self.context.i8_type(), "bool8"),
                    span,
                )?
                .into();
                ("eris_bool_to_string", arg)
            }
            Type::Null => {
                let (ptr, len) = self.string_literal("null");
                return Ok(TVal { ty: Type::String, val: Val::Str { ptr, len } });
            }
            other => return unsupported(span, &format!("string conversion of type `{other}`")),
        };
        let (out_ptr, out_len) = self.str_out_slots(span)?;
        let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
        let arg_ty: BasicTypeEnum<'ctx> = match arg {
            BasicMetadataValueEnum::IntValue(v) => v.get_type().into(),
            BasicMetadataValueEnum::FloatValue(v) => v.get_type().into(),
            _ => unreachable!(),
        };
        self.call_runtime(fn_name, None, &[arg_ty, pt, pt], &[arg, out_ptr.into(), out_len.into()], span)?;
        let ptr = be(self.builder.build_load(self.ptr_type(), out_ptr, "tos.ptr"), span)?.into_pointer_value();
        let len = be(self.builder.build_load(self.context.i64_type(), out_len, "tos.len"), span)?.into_int_value();
        Ok(TVal { ty: Type::String, val: Val::Str { ptr, len } })
    }

    // ------------------------------------------------------------------
    // Unary / update
    // ------------------------------------------------------------------

    fn gen_unary(
        &mut self,
        operator: UnaryOperator,
        argument: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match operator {
            UnaryOperator::Await => unsupported(span, "`await` (async lands in Phase 8)"),
            UnaryOperator::Delete => unsupported(span, "`delete`"),
            UnaryOperator::Void => {
                self.gen_expr(argument)?;
                Ok(TVal { ty: Type::Void, val: Val::None })
            }
            UnaryOperator::TypeOf => {
                let ty = self.expr_ty(argument);
                let name = match &ty {
                    t if is_numeric(t) => "number",
                    Type::Bool => "boolean",
                    t if is_stringy(t) => "string",
                    Type::Null => "object",
                    Type::Void => "undefined",
                    Type::Function(..) => "function",
                    _ => "object",
                };
                let (ptr, len) = self.string_literal(name);
                Ok(TVal { ty: Type::String, val: Val::Str { ptr, len } })
            }
            UnaryOperator::Not => {
                let v = self.gen_expr(argument)?;
                let i = self.expect_int(&v, span)?;
                let r = be(self.builder.build_not(i, "not"), span)?;
                Ok(TVal { ty: Type::Bool, val: Val::Scalar(r.into()) })
            }
            UnaryOperator::BitNot => {
                let v = self.gen_expr(argument)?;
                let i = self.expect_int(&v, span)?;
                let r = be(self.builder.build_not(i, "bitnot"), span)?;
                Ok(TVal { ty: v.ty, val: Val::Scalar(r.into()) })
            }
            UnaryOperator::Positive => self.gen_expr(argument),
            UnaryOperator::Negate => {
                let v = self.gen_expr(argument)?;
                if is_float(&v.ty) {
                    let f = self.expect_scalar(&v, span)?.into_float_value();
                    let r = if v.ty == Type::Float32 {
                        be(self.builder.build_float_neg(f, "fneg"), span)?.into()
                    } else {
                        be(self.builder.build_float_neg(f, "fneg"), span)?.into()
                    };
                    return Ok(TVal { ty: v.ty, val: Val::Scalar(r) });
                }
                let i = self.expect_int(&v, span)?;
                let ty = v.ty.clone();
                let r = if is_signed_int(&ty) && self.checked {
                    let zero = self.int_type(&ty).const_zero();
                    self.checked_int_op("ssub", zero, i, &ty, span)?
                } else {
                    be(self.builder.build_int_neg(i, "neg"), span)?
                };
                Ok(TVal { ty, val: Val::Scalar(r.into()) })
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
        let ExprKind::Identifier(ident) = &argument.kind else {
            return unsupported(span, "`++`/`--` on a non-variable target");
        };
        let Some(var) = self.lookup_var(&ident.name) else {
            return err(span, format!("unknown variable `{}`", ident.name));
        };
        let old = self.load_var(&var, span)?;
        let ty = old.ty.clone();
        let new = if is_float(&ty) {
            let f = self.expect_scalar(&old, span)?.into_float_value();
            let one = if ty == Type::Float32 {
                self.context.f32_type().const_float(1.0)
            } else {
                self.context.f64_type().const_float(1.0)
            };
            let r = match operator {
                UpdateOperator::Increment => be(self.builder.build_float_add(f, one, "inc"), span)?,
                UpdateOperator::Decrement => be(self.builder.build_float_sub(f, one, "dec"), span)?,
            };
            TVal { ty: ty.clone(), val: Val::Scalar(r.into()) }
        } else {
            let i = self.expect_int(&old, span)?;
            let one = self.int_type(&ty).const_int(1, false);
            let r = match (operator, is_signed_int(&ty)) {
                (UpdateOperator::Increment, true) => self.checked_int_op("sadd", i, one, &ty, span)?,
                (UpdateOperator::Decrement, true) => self.checked_int_op("ssub", i, one, &ty, span)?,
                (UpdateOperator::Increment, false) if self.checked => {
                    self.checked_int_op("uadd", i, one, &ty, span)?
                }
                (UpdateOperator::Decrement, false) if self.checked => {
                    self.checked_int_op("usub", i, one, &ty, span)?
                }
                (UpdateOperator::Increment, _) => be(self.builder.build_int_add(i, one, "inc"), span)?,
                (UpdateOperator::Decrement, _) => be(self.builder.build_int_sub(i, one, "dec"), span)?,
            };
            TVal { ty: ty.clone(), val: Val::Scalar(r.into()) }
        };
        self.store_var(&var, new.clone(), span)?;
        Ok(if prefix { new } else { old })
    }
}

// ======================================================================
// Binary / logical / assignment / calls
// ======================================================================

impl<'ctx, 'ast> Gen<'ctx, 'ast> {
    /// Integer add/sub/mul with the LLVM overflow intrinsics; on overflow
    /// the runtime panic runs (debug-build checked arithmetic, SPEC §0).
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
        // expression that shares its start offset with an enclosing one
        // (see gen_literal), so operand and result types here come from
        // the generated values themselves — the checker derived its
        // types from the same operand types in binary contexts.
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
            let (lp, ll) = match l.val { Val::Str { ptr, len } => (ptr, len), _ => return err(span, "internal: expected string") };
            let (rp, rl) = match r.val { Val::Str { ptr, len } => (ptr, len), _ => return err(span, "internal: expected string") };
            let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
            let lt: BasicTypeEnum<'ctx> = self.context.i64_type().into();
            return match operator {
                StrictEqual | StrictNotEqual => {
                    let eq = self
                        .call_runtime("eris_str_eq", Some(self.context.i8_type().into()), &[pt, lt, pt, lt], &[lp.into(), ll.into(), rp.into(), rl.into()], span)?
                        .unwrap()
                        .into_int_value();
                    let is_eq = be(
                        self.builder.build_int_compare(IntPredicate::NE, eq, self.context.i8_type().const_zero(), "str.eq"),
                        span,
                    )?;
                    let v = if operator == StrictNotEqual {
                        be(self.builder.build_not(is_eq, "str.ne"), span)?
                    } else {
                        is_eq
                    };
                    Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) })
                }
                LessThan | LessThanOrEqual | GreaterThan | GreaterThanOrEqual => {
                    let cmp = self
                        .call_runtime("eris_str_cmp", Some(self.context.i32_type().into()), &[pt, lt, pt, lt], &[lp.into(), ll.into(), rp.into(), rl.into()], span)?
                        .unwrap()
                        .into_int_value();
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
                    Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) })
                }
                _ => unsupported(span, "this operator on strings"),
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
                    return Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) });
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
                Ok(TVal { ty: result_ty, val: Val::Scalar(v.into()) })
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
                Ok(TVal { ty: target, val: Val::Scalar(v.into()) })
            }
            StrictEqual | StrictNotEqual | LessThan | LessThanOrEqual | GreaterThan
            | GreaterThanOrEqual => self.gen_comparison(operator, l, r, span),
            InstanceOf | In => unreachable!(),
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
            return Ok(TVal { ty: result_ty.clone(), val: Val::Scalar(v) });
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
        Ok(TVal { ty, val: Val::Scalar(v.into()) })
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
        let exp_ty = ty.clone();
        let cnt0 = if is_signed_int(&exp_ty) {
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
        // after_square_bb actually performs the squaring (named for flow).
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
        // null === null
        if l.ty == Type::Null && r.ty == Type::Null {
            let v = self.context.bool_type().const_int((operator == StrictEqual) as u64, false);
            return Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) });
        }
        if matches!(l.ty, Type::Nullable(_)) || matches!(r.ty, Type::Nullable(_)) {
            return unsupported(span, "nullable (`T?`) comparisons");
        }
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
            return Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) });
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
            return Ok(TVal { ty: Type::Bool, val: Val::Scalar(v.into()) });
        }
        unsupported(span, &format!("comparison between `{}` and `{}`", l.ty, r.ty))
    }

    fn gen_logical(
        &mut self,
        operator: LogicalOperator,
        left: &'ast Expr,
        right: &'ast Expr,
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        match operator {
            LogicalOperator::NullishCoalescing => {
                unsupported(span, "the `??` operator (nullable values land in a later phase)")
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
                Ok(TVal { ty: Type::Bool, val: Val::Scalar(v) })
            }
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
        let ExprKind::Identifier(ident) = &target.kind else {
            return unsupported(span, "assignment to a non-variable target");
        };
        let Some(var) = self.lookup_var(&ident.name) else {
            return err(span, format!("unknown variable `{}`", ident.name));
        };
        match operator {
            Assign => {
                let v = self.gen_expr(value)?;
                self.store_var(&var, v, span)?;
                self.load_var(&var, span)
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
                self.load_var(&var, span)
            }
            NullishAssign => unsupported(span, "`??=` (nullable values land in a later phase)"),
            AddAssign if is_stringy(&var.ty) => {
                let cur = self.load_var(&var, span)?;
                let v = self.gen_expr(value)?;
                let vs = self.to_string_val(v, value.span)?;
                let joined = self.str_concat(cur, vs, span)?;
                self.store_var(&var, joined, span)?;
                self.load_var(&var, span)
            }
            _ => {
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
                    _ => unreachable!(),
                };
                let cur = self.load_var(&var, span)?;
                let v = self.gen_expr(value)?;
                let result = match binop {
                    BinaryOperator::BitAnd | BinaryOperator::BitOr | BinaryOperator::BitXor => {
                        let target_ty = var.ty.clone();
                        let l = self.convert(cur, &target_ty, span)?;
                        let r = self.convert(v, &target_ty, span)?;
                        let li = self.expect_int(&l, span)?;
                        let ri = self.expect_int(&r, span)?;
                        let out = match binop {
                            BinaryOperator::BitAnd => be(self.builder.build_and(li, ri, "and"), span)?,
                            BinaryOperator::BitOr => be(self.builder.build_or(li, ri, "or"), span)?,
                            _ => be(self.builder.build_xor(li, ri, "xor"), span)?,
                        };
                        TVal { ty: target_ty, val: Val::Scalar(out.into()) }
                    }
                    BinaryOperator::ShiftLeft
                    | BinaryOperator::ShiftRight
                    | BinaryOperator::UnsignedShiftRight => {
                        // Reuse the binary path by faking a result type.
                        let fake = Expr {
                            kind: ExprKind::Literal(Literal::Null),
                            span,
                        };
                        let _ = fake;
                        let target_ty = var.ty.clone();
                        let ri = self.expect_int(&v, span)?;
                        let li = self.expect_int(&cur, span)?;
                        let amount_ok = {
                            let amount = if int_width(&v.ty) < 64 {
                                be(self.builder.build_int_z_extend(ri, self.context.i64_type(), "shamt"), span)?
                            } else if int_width(&v.ty) > 64 {
                                be(self.builder.build_int_truncate(ri, self.context.i64_type(), "shamt"), span)?
                            } else {
                                ri
                            };
                            let too_big = be(
                                self.builder.build_int_compare(
                                    IntPredicate::UGE,
                                    amount,
                                    self.context.i64_type().const_int(int_width(&target_ty) as u64, false),
                                    "shamt.big",
                                ),
                                span,
                            )?;
                            be(self.builder.build_not(too_big, "shamt.ok"), span)?
                        };
                        self.panic_unless(amount_ok, |g| g.call_panic_msg("shift amount too large", span), span)?;
                        let ri2 = self.convert(v, &target_ty, span)?;
                        let ri2 = self.expect_int(&ri2, span)?;
                        let out = match binop {
                            BinaryOperator::ShiftLeft => {
                                be(self.builder.build_left_shift(li, ri2, "shl"), span)?
                            }
                            BinaryOperator::ShiftRight => be(
                                self.builder.build_right_shift(li, ri2, is_signed_int(&target_ty), "shr"),
                                span,
                            )?,
                            _ => be(self.builder.build_right_shift(li, ri2, false, "ushr"), span)?,
                        };
                        TVal { ty: target_ty, val: Val::Scalar(out.into()) }
                    }
                    _ => {
                        let result_ty = var.ty.clone();
                        self.gen_arithmetic(binop, cur, v, &result_ty, span)?
                    }
                };
                self.store_var(&var, result, span)?;
                self.load_var(&var, span)
            }
        }
    }

    fn gen_call(
        &mut self,
        callee: &'ast Expr,
        arguments: &'ast [CallArgument],
        span: Span,
    ) -> GResult<TVal<'ctx>> {
        // console.log / console.error / console.warn
        if let ExprKind::Member { object, property: MemberProperty::Identifier(method), .. } =
            &callee.kind
        {
            if let ExprKind::Identifier(obj_ident) = &object.kind {
                // The checker does not record a type for the builtin
                // receiver identifier, so detect the builtins by name —
                // unless user code shadowed the name with its own binding.
                let shadowed = self.lookup_var(&obj_ident.name).is_some()
                    || self.lookup_fn(&obj_ident.name).is_some();
                if !shadowed {
                    match obj_ident.name.as_str() {
                        "console" => {
                            return self.gen_console_call(&method.name, arguments, span)
                        }
                        "Math" => return unsupported(span, "`Math.*` calls (Phase 7)"),
                        "JSON" => return unsupported(span, "`JSON.*` calls (Phase 7)"),
                        _ => {}
                    }
                }
            }
        }
        let ExprKind::Identifier(ident) = &callee.kind else {
            return unsupported(span, "calls through values or members (Phase 6)");
        };
        let Some(info) = self.lookup_fn(&ident.name) else {
            return err(span, format!("unknown function `{}` in codegen", ident.name));
        };
        // Evaluate arguments, filling trailing defaults.
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let ret_str = is_stringy(&info.ret);
        let out_slots = if ret_str {
            let slots = self.str_out_slots(span)?;
            args.push(slots.0.into());
            args.push(slots.1.into());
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
            match value.val {
                Val::Str { ptr, len } => {
                    args.push(ptr.into());
                    args.push(len.into());
                }
                Val::Scalar(v) => args.push(v.into()),
                Val::None => {}
            }
        }
        let call = be(self.builder.build_call(info.llvm, &args, "call"), span)?;
        if let Some((out_ptr, out_len)) = out_slots {
            let ptr = be(self.builder.build_load(self.ptr_type(), out_ptr, "ret.ptr"), span)?.into_pointer_value();
            let len = be(self.builder.build_load(self.context.i64_type(), out_len, "ret.len"), span)?.into_int_value();
            return Ok(TVal { ty: info.ret.clone(), val: Val::Str { ptr, len } });
        }
        match call.try_as_basic_value().basic() {
            Some(v) => Ok(TVal { ty: info.ret.clone(), val: Val::Scalar(v) }),
            None => Ok(TVal { ty: Type::Void, val: Val::None }),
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
        Ok(TVal { ty: Type::Void, val: Val::None })
    }

    fn print_value(&mut self, value: TVal<'ctx>, span: Span) -> GResult<()> {
        let i64t: BasicTypeEnum<'ctx> = self.context.i64_type().into();
        let f64t: BasicTypeEnum<'ctx> = self.context.f64_type().into();
        match &value.ty {
            t if is_stringy(t) => match value.val {
                Val::Str { ptr, len } => {
                    let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                    self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
                }
                _ => return err(span, "internal: string without parts"),
            },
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
                let (ptr, len) = self.string_literal("undefined");
                let pt: BasicTypeEnum<'ctx> = self.ptr_type().into();
                self.call_runtime("eris_print_str", None, &[pt, i64t], &[ptr.into(), len.into()], span)?;
            }
            other => return unsupported(span, &format!("printing a value of type `{other}`")),
        }
        Ok(())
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
    if let Some(promoted) = promote_numeric(left, right) {
        return Some(promoted);
    }
    if is_stringy(left) && is_stringy(right) {
        return Some(Type::StringView);
    }
    None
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

fn parse_int_literal_as_f64(raw: &str) -> f64 {
    let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
    if cleaned.starts_with("0x") || cleaned.starts_with("0X") || cleaned.starts_with("0b")
        || cleaned.starts_with("0B") || cleaned.starts_with("0o") || cleaned.starts_with("0O")
    {
        return parse_int_literal(raw) as f64;
    }
    cleaned.parse().unwrap_or(0.0)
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
    fn unsupported_construct_is_a_clean_error() {
        let program = eris_parser::parse("const xs = [1, 2, 3];").expect("parse");
        let output = eris_checker::check_with_output(&program);
        assert!(output.errors.is_empty());
        let out = std::env::temp_dir().join("eris_codegen_test_unsupported.o");
        let result = compile_to_object(&program, &output, "test", &out);
        let errors = result.expect_err("arrays must be rejected");
        assert!(errors[0].message.contains("not supported in Phase 4"), "{}", errors[0].message);
    }
}
