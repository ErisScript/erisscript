//! ErisScript type checker (PLAN.md Phase 3).
//!
//! STATUS: Covered in this phase:
//! - lexical scopes, shadowing, duplicate declarations, use-before-declaration
//!   and use-before-assignment for variables;
//! - canonical two-name types (`number` is exactly `float64`, `int` is
//!   exactly `int64`, and so on) with no `any`/`unknown` fallback: a type that
//!   cannot be determined is an error asking for an annotation;
//! - inference for variables, arrays, object shapes and function returns;
//!   function parameters need an annotation, a default value, or a contextual
//!   function type (for example from an annotated variable);
//! - null safety for `T?`, including narrowing after `x === null` /
//!   `x !== null`, in `&&`/`||` right operands, after an early-exit branch,
//!   and through optional chaining; `?.`, `??` and `??=` reject non-nullable
//!   operands;
//! - boolean-only conditions (no truthy/falsy), `===`/`!==` comparability,
//!   Rust/C-flavoured numeric result types, string concatenation with `+`
//!   when the other operand is a primitive, and the small documented builtin
//!   member tables for strings, arrays, `Map`, `Set`, `Math`, `console` and
//!   typed `JSON.parse<T>`;
//! - const assignment, compound assignment, call arity/argument checking,
//!   assignment-target validation, loop/return placement, and try/catch with
//!   a builtin `Error` type. Throwing a string is accepted and documented as
//!   wrapping that string in an `Error`; throwing any other non-Error value
//!   is an error.
//!
//! Deferred:
//! - class/interface checking and `this` (their syntax arrives in Phase 6);
//!   unresolved capitalised type/constructor names are kept as nominal
//!   `Type::Named` placeholders until declarations exist;
//! - generic function definitions and monomorphisation: generic *calls* are
//!   only resolved for builtins such as `JSON.parse<T>` and collection
//!   constructors in this phase;
//! - discriminated-union narrowing beyond null narrowing, definite-assignment
//!   merging across branches, async/`Promise` return wrapping (Phase 8), and
//!   a separate array-view type for `slice` (it returns `Array<T>` here).

use eris_lexer::Span;
use eris_parser::{
    ArrayElement, ArrowBody, AssignmentOperator, BinaryOperator, CallArgument, CatchClause, Expr,
    ExprKind, ForEachHead, ForEachKind, ForInit, Function, Ident, Literal, LogicalOperator,
    MemberProperty, ObjectKey, ObjectProperty, Param, Program, Stmt, StmtKind, TypeExpr,
    TypeExprKind, UnaryOperator, VariableDeclaration, VariableKind,
};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct TypeError {
    pub message: String,
    pub span: Span,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckOutput {
    pub errors: Vec<TypeError>,
    /// Static type of every checked expression, keyed by the expression
    /// span's byte-offset start. Later codegen phases consume this instead
    /// of re-deriving expression types.
    pub expr_types: HashMap<usize, Type>,
}

/// The checker's canonical type representation.
///
/// Nullability is explicit: `Nullable(T)` is the one and only way a value of
/// type `T` may also be `null`. There is deliberately no `Any` variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int8,
    Int16,
    Int32,
    Int64,
    Int128,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
    UInt128,
    Float32,
    Float64,
    Bool,
    Char32,
    String,
    StringView,
    Usize,
    Null,
    Void,
    /// Bottom/recovery type. It is assignable to and from every type so one
    /// bad expression does not cascade into dozens of errors. It is not a
    /// source-level type and is never inferred for a well-typed program.
    Never,
    /// The builtin error object caught by `catch`; it has a
    /// `message: string` field.
    Error,
    Array(Box<Type>),
    Map(Box<Type>, Box<Type>),
    Set(Box<Type>),
    Tuple(Vec<Type>),
    Function(Vec<Type>, Box<Type>),
    Nullable(Box<Type>),
    /// Structural object shape. Fields are stored sorted by name.
    Object(Vec<(String, Type)>),
    /// A user/named type whose declaration is not known to this phase
    /// (classes/interfaces land in Phase 6), or `Promise<T>`.
    Named(String, Vec<Type>),
    /// A canonical union of two or more non-null types. Null is never a
    /// member; a nullable union is `Nullable(Union(...))`.
    Union(Vec<Type>),
}

impl Type {
    pub fn nullable(inner: Type) -> Type {
        match inner {
            Type::Null => Type::Null,
            Type::Never => Type::Never,
            Type::Nullable(inner) => Type::Nullable(inner),
            other => Type::Nullable(Box::new(other)),
        }
    }

    pub fn union(members: Vec<Type>) -> Type {
        let mut flat: Vec<Type> = Vec::new();
        let mut has_null = false;
        for member in members {
            match member {
                Type::Null => has_null = true,
                Type::Never => {}
                Type::Nullable(inner) => {
                    has_null = true;
                    push_union_member(&mut flat, *inner);
                }
                Type::Union(members) => {
                    for member in members {
                        push_union_member(&mut flat, member);
                    }
                }
                other => push_union_member(&mut flat, other),
            }
        }
        flat.sort_by_key(|ty| ty.to_string());
        flat.dedup();
        let base = match flat.len() {
            0 => {
                if has_null {
                    return Type::Null;
                }
                return Type::Never;
            }
            1 => flat.pop().unwrap(),
            _ => Type::Union(flat),
        };
        if has_null {
            Type::nullable(base)
        } else {
            base
        }
    }

    pub fn object(mut fields: Vec<(String, Type)>) -> Type {
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        fields.dedup_by(|a, b| a.0 == b.0);
        Type::Object(fields)
    }

    fn is_integer(&self) -> bool {
        matches!(
            self,
            Type::Int8
                | Type::Int16
                | Type::Int32
                | Type::Int64
                | Type::Int128
                | Type::UInt8
                | Type::UInt16
                | Type::UInt32
                | Type::UInt64
                | Type::UInt128
                | Type::Usize
        )
    }

    fn is_float(&self) -> bool {
        matches!(self, Type::Float32 | Type::Float64)
    }

    fn is_numeric(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    fn is_stringy(&self) -> bool {
        matches!(self, Type::String | Type::StringView)
    }

    fn is_primitive(&self) -> bool {
        self.is_numeric()
            || matches!(
                self,
                Type::Bool | Type::Char32 | Type::String | Type::StringView
            )
    }

}

fn push_union_member(flat: &mut Vec<Type>, member: Type) {
    match member {
        Type::Union(members) => {
            for member in members {
                push_union_member(flat, member);
            }
        }
        other => flat.push(other),
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Int8 => write!(f, "int8"),
            Type::Int16 => write!(f, "int16"),
            Type::Int32 => write!(f, "int32"),
            Type::Int64 => write!(f, "int64"),
            Type::Int128 => write!(f, "int128"),
            Type::UInt8 => write!(f, "uint8"),
            Type::UInt16 => write!(f, "uint16"),
            Type::UInt32 => write!(f, "uint32"),
            Type::UInt64 => write!(f, "uint64"),
            Type::UInt128 => write!(f, "uint128"),
            Type::Float32 => write!(f, "float32"),
            Type::Float64 => write!(f, "float64"),
            Type::Bool => write!(f, "bool"),
            Type::Char32 => write!(f, "char32"),
            Type::String => write!(f, "string"),
            Type::StringView => write!(f, "stringview"),
            Type::Usize => write!(f, "usize"),
            Type::Null => write!(f, "null"),
            Type::Void => write!(f, "void"),
            Type::Never => write!(f, "never"),
            Type::Error => write!(f, "Error"),
            Type::Array(inner) => write!(f, "Array<{inner}>"),
            Type::Map(key, value) => write!(f, "Map<{key}, {value}>"),
            Type::Set(inner) => write!(f, "Set<{inner}>"),
            Type::Tuple(items) => {
                write!(f, "[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Type::Function(params, ret) => {
                write!(f, "(")?;
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{param}")?;
                }
                write!(f, ") => {ret}")
            }
            Type::Nullable(inner) => write!(f, "{inner}?"),
            Type::Object(fields) => {
                write!(f, "{{ ")?;
                for (index, (name, ty)) in fields.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{name}: {ty}")?;
                }
                write!(f, " }}")
            }
            Type::Named(name, args) => {
                write!(f, "{name}")?;
                if !args.is_empty() {
                    write!(f, "<")?;
                    for (index, arg) in args.iter().enumerate() {
                        if index > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{arg}")?;
                    }
                    write!(f, ">")?;
                }
                Ok(())
            }
            Type::Union(members) => {
                for (index, member) in members.iter().enumerate() {
                    if index > 0 {
                        write!(f, " | ")?;
                    }
                    write!(f, "{member}")?;
                }
                Ok(())
            }
        }
    }
}

/// Convenience API required by the phase plan: just the errors.
pub fn check(program: &Program) -> Vec<TypeError> {
    check_with_output(program).errors
}

/// Full checking pass; also returns the type of every expression.
pub fn check_with_output(program: &Program) -> CheckOutput {
    let mut checker = Checker::new();
    checker.push_scope(); // builtin scope
    checker.install_builtins();
    checker.push_scope(); // module scope (user code may shadow builtins)
    checker.check_statements(&program.body);
    checker.pop_scope();
    checker.pop_scope();
    CheckOutput { errors: checker.errors, expr_types: checker.expr_types }
}

#[derive(Debug, Clone, PartialEq)]
struct FnSig {
    params: Vec<ParamInfo>,
    ret: Type,
}

#[derive(Debug, Clone, PartialEq)]
struct ParamInfo {
    #[allow(dead_code)]
    name: String,
    ty: Type,
    optional: bool,
    rest: bool,
}

impl FnSig {
    fn from_type(ty: &Type) -> Option<FnSig> {
        match ty {
            Type::Function(params, ret) => Some(FnSig {
                params: params
                    .iter()
                    .map(|ty| ParamInfo {
                        name: String::new(),
                        ty: ty.clone(),
                        optional: false,
                        rest: false,
                    })
                    .collect(),
                ret: (**ret).clone(),
            }),
            _ => None,
        }
    }

    fn as_type(&self) -> Type {
        Type::Function(
            self.params.iter().map(|param| param.ty.clone()).collect(),
            Box::new(self.ret.clone()),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SymbolKind {
    Variable { mutable: bool },
    Parameter,
    Function,
    Builtin,
}

#[derive(Debug, Clone)]
struct Symbol {
    id: u32,
    ty: Type,
    kind: SymbolKind,
    assigned: bool,
    /// Full signature for declared functions. `Type::Function` alone cannot
    /// express optional/default/rest parameters, so calls to a declared
    /// function are validated against this when it is present.
    fn_sig: Option<FnSig>,
}

#[derive(Debug, Default)]
struct Scope {
    symbols: HashMap<String, Symbol>,
}

#[derive(Debug, Default)]
struct DeclContext {
    preregistered: HashSet<String>,
    duplicates: HashSet<String>,
}

#[derive(Debug)]
struct FunctionCtx {
    expected: Option<Type>,
    inferred: Option<Type>,
    saw_value: bool,
    saw_bare: bool,
}

struct Checker {
    errors: Vec<TypeError>,
    expr_types: HashMap<usize, Type>,
    scopes: Vec<Scope>,
    narrowed: HashMap<u32, Type>,
    next_id: u32,
    function_stack: Vec<FunctionCtx>,
    decl_contexts: Vec<DeclContext>,
    loop_depth: usize,
    quiet: usize,
}

impl Checker {
    fn new() -> Checker {
        Checker {
            errors: Vec::new(),
            expr_types: HashMap::new(),
            scopes: Vec::new(),
            narrowed: HashMap::new(),
            next_id: 1,
            function_stack: Vec::new(),
            decl_contexts: Vec::new(),
            loop_depth: 0,
            quiet: 0,
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        if self.quiet == 0 {
            self.errors.push(TypeError { message: message.into(), span });
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn insert_symbol(
        &mut self,
        name: &str,
        ty: Type,
        kind: SymbolKind,
        assigned: bool,
    ) -> Symbol {
        let symbol = Symbol { id: self.new_id(), ty, kind, assigned, fn_sig: None };
        if let Some(scope) = self.scopes.last_mut() {
            scope.symbols.insert(name.to_string(), symbol.clone());
        }
        symbol
    }

    fn insert_builtin(&mut self, name: &str, ty: Type) {
        self.insert_symbol(name, ty, SymbolKind::Builtin, true);
    }

    fn install_builtins(&mut self) {
        self.insert_builtin("console", Type::Named("::console".to_string(), Vec::new()));
        self.insert_builtin("Math", Type::Named("::math".to_string(), Vec::new()));
        self.insert_builtin("JSON", Type::Named("::json".to_string(), Vec::new()));
        self.insert_builtin(
            "parseInt",
            Type::Function(
                vec![Type::String],
                Box::new(Type::nullable(Type::Int64)),
            ),
        );
        self.insert_builtin(
            "parseFloat",
            Type::Function(
                vec![Type::String],
                Box::new(Type::nullable(Type::Float64)),
            ),
        );
        self.insert_builtin(
            "Error",
            Type::Function(vec![Type::String], Box::new(Type::Error)),
        );
    }

    fn lookup(&self, name: &str) -> Option<&Symbol> {
        self.scopes.iter().rev().find_map(|scope| scope.symbols.get(name))
    }

    fn lookup_current(&self, name: &str) -> Option<&Symbol> {
        self.scopes.last().and_then(|scope| scope.symbols.get(name))
    }

    fn lookup_mut(&mut self, name: &str) -> Option<&mut Symbol> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.symbols.get_mut(name))
    }

    fn is_builtin_named(&self, name: &str, marker: &str) -> bool {
        match self.lookup(name) {
            Some(symbol) => {
                symbol.kind == SymbolKind::Builtin
                    && matches!(&symbol.ty, Type::Named(found, _) if found == marker)
            }
            None => false,
        }
    }

    fn update_function_symbol(&mut self, name: &str, sig: &FnSig) {
        // Update the nearest binding, used to give a preregistered function
        // declaration its final signature (possibly inferred return type).
        for scope in self.scopes.iter_mut().rev() {
            if let Some(symbol) = scope.symbols.get_mut(name) {
                symbol.ty = sig.as_type();
                symbol.fn_sig = Some(sig.clone());
                return;
            }
        }
    }

    fn mark_assigned(&mut self, name: &str) {
        if let Some(symbol) = self.lookup_mut(name) {
            symbol.assigned = true;
        }
    }

    // ------------------------------------------------------------------
    // Type annotations
    // ------------------------------------------------------------------

    fn resolve_type(&mut self, ty: &TypeExpr) -> Type {
        match &ty.kind {
            TypeExprKind::Named { name, args } => self.resolve_named(name, args, ty.span),
            TypeExprKind::Array(inner) => {
                let inner = self.resolve_type(inner);
                Type::Array(Box::new(inner))
            }
            TypeExprKind::Nullable(inner) => {
                let inner = self.resolve_type(inner);
                Type::nullable(inner)
            }
            TypeExprKind::Union(members) => {
                let members: Vec<Type> =
                    members.iter().map(|member| self.resolve_type(member)).collect();
                Type::union(members)
            }
            TypeExprKind::Tuple(items) => {
                Type::Tuple(items.iter().map(|item| self.resolve_type(item)).collect())
            }
            TypeExprKind::Object(members) => {
                let mut fields: Vec<(String, Type)> = Vec::new();
                for member in members {
                    if fields.iter().any(|(name, _)| *name == member.name) {
                        self.error(
                            member.span,
                            format!("duplicate field `{}` in object type", member.name),
                        );
                        continue;
                    }
                    let mut field_ty = self.resolve_type(&member.ty);
                    if member.optional {
                        field_ty = Type::nullable(field_ty);
                    }
                    fields.push((member.name.clone(), field_ty));
                }
                Type::object(fields)
            }
            TypeExprKind::Function { params, return_type } => {
                let params: Vec<Type> =
                    params.iter().map(|param| self.resolve_type(&param.ty)).collect();
                let ret = self.resolve_type(return_type);
                Type::Function(params, Box::new(ret))
            }
        }
    }

    fn resolve_named(&mut self, name: &str, args: &[TypeExpr], span: Span) -> Type {
        let canonical = match name {
            "int" => Some(Type::Int64),
            "number" | "float" => Some(Type::Float64),
            "byte" => Some(Type::UInt8),
            "boolean" => Some(Type::Bool),
            "char" => Some(Type::Char32),
            "str" => Some(Type::StringView),
            "int8" => Some(Type::Int8),
            "int16" => Some(Type::Int16),
            "int32" => Some(Type::Int32),
            "int64" => Some(Type::Int64),
            "int128" => Some(Type::Int128),
            "uint8" => Some(Type::UInt8),
            "uint16" => Some(Type::UInt16),
            "uint32" => Some(Type::UInt32),
            "uint64" => Some(Type::UInt64),
            "uint128" => Some(Type::UInt128),
            "float32" => Some(Type::Float32),
            "float64" => Some(Type::Float64),
            "bool" => Some(Type::Bool),
            "char32" => Some(Type::Char32),
            "string" => Some(Type::String),
            "stringview" => Some(Type::StringView),
            "usize" => Some(Type::Usize),
            "void" => Some(Type::Void),
            "null" => Some(Type::Null),
            _ => None,
        };
        if let Some(ty) = canonical {
            if !args.is_empty() {
                self.error(span, format!("type `{name}` does not take type arguments"));
            }
            return ty;
        }
        match name {
            "any" | "unknown" => {
                self.error(
                    span,
                    format!(
                        "`{name}` does not exist in ErisScript; every value has a concrete \
                         type — write the actual type instead"
                    ),
                );
                Type::Never
            }
            "Array" => {
                let args = self.resolve_args(name, args, 1, span);
                Type::Array(Box::new(args.into_iter().next().unwrap_or(Type::Never)))
            }
            "Map" => {
                let mut args = self.resolve_args(name, args, 2, span).into_iter();
                let key = args.next().unwrap_or(Type::Never);
                let value = args.next().unwrap_or(Type::Never);
                Type::Map(Box::new(key), Box::new(value))
            }
            "Set" => {
                let args = self.resolve_args(name, args, 1, span);
                Type::Set(Box::new(args.into_iter().next().unwrap_or(Type::Never)))
            }
            "Error" => {
                if !args.is_empty() {
                    self.error(span, "`Error` does not take type arguments");
                }
                Type::Error
            }
            _ => {
                // User-defined nominal type. Declarations (interface/class)
                // arrive in Phase 6, so the name is kept as a nominal
                // placeholder and compared by name and arguments.
                let args: Vec<Type> =
                    args.iter().map(|arg| self.resolve_type(arg)).collect();
                Type::Named(name.to_string(), args)
            }
        }
    }

    fn resolve_args(
        &mut self,
        name: &str,
        args: &[TypeExpr],
        expected: usize,
        span: Span,
    ) -> Vec<Type> {
        if args.len() != expected {
            self.error(
                span,
                format!("`{name}` expects {expected} type argument(s), found {}", args.len()),
            );
        }
        args.iter().map(|arg| self.resolve_type(arg)).collect()
    }

    // ------------------------------------------------------------------
    // Type relations
    // ------------------------------------------------------------------

    fn is_assignable(&self, source: &Type, target: &Type) -> bool {
        if source == &Type::Never || source == target {
            return true;
        }
        match (source, target) {
            (_, Type::Nullable(inner)) => {
                if source == &Type::Null {
                    return true;
                }
                if let Type::Nullable(source_inner) = source {
                    return self.is_assignable(source_inner, inner)
                        || self.is_assignable(source_inner, target);
                }
                self.is_assignable(source, inner)
            }
            (Type::Nullable(_), _) => false,
            (_, Type::Union(members)) => {
                members.iter().any(|member| self.is_assignable(source, member))
            }
            (Type::Union(members), _) => {
                members.iter().all(|member| self.is_assignable(member, target))
            }
            (Type::String, Type::StringView) => true,
            (Type::Object(source_fields), Type::Object(target_fields)) => target_fields
                .iter()
                .all(|(name, target_ty)| {
                    source_fields
                        .iter()
                        .find(|(source_name, _)| source_name == name)
                        .map(|(_, source_ty)| self.is_assignable(source_ty, target_ty))
                        .unwrap_or(false)
                }),
            (Type::Tuple(source_items), Type::Tuple(target_items)) => {
                source_items.len() == target_items.len()
                    && source_items
                        .iter()
                        .zip(target_items.iter())
                        .all(|(source, target)| self.is_assignable(source, target))
            }
            (Type::Function(source_params, source_ret), Type::Function(target_params, target_ret)) => {
                source_params == target_params && self.is_assignable(source_ret, target_ret)
            }
            _ => false,
        }
    }

    fn promote_numeric(&self, left: &Type, right: &Type) -> Option<Type> {
        if !left.is_numeric() || !right.is_numeric() {
            return None;
        }
        if left.is_float() || right.is_float() {
            return Some(match (left, right) {
                (Type::Float64, _) | (_, Type::Float64) => Type::Float64,
                (Type::Float32, _) | (_, Type::Float32) => Type::Float32,
                _ => Type::Float64,
            });
        }
        if left == right {
            return Some(left.clone());
        }
        if left == &Type::Usize || right == &Type::Usize {
            let other = if left == &Type::Usize { right } else { left };
            return Some(match other {
                Type::UInt8 | Type::UInt16 | Type::UInt32 | Type::UInt64 | Type::Usize => {
                    Type::Usize
                }
                Type::UInt128 => Type::UInt128,
                _ => Type::Int128,
            });
        }
        let signed = |ty: &Type| {
            matches!(ty, Type::Int8 | Type::Int16 | Type::Int32 | Type::Int64 | Type::Int128)
        };
        let width = |ty: &Type| -> u32 {
            match ty {
                Type::Int8 | Type::UInt8 => 8,
                Type::Int16 | Type::UInt16 => 16,
                Type::Int32 | Type::UInt32 => 32,
                Type::Int64 | Type::UInt64 | Type::Usize => 64,
                Type::Int128 | Type::UInt128 => 128,
                _ => 0,
            }
        };
        let signed_width = |width: u32| match width {
            8 => Type::Int8,
            16 => Type::Int16,
            32 => Type::Int32,
            64 => Type::Int64,
            _ => Type::Int128,
        };
        let unsigned_width = |width: u32| match width {
            8 => Type::UInt8,
            16 => Type::UInt16,
            32 => Type::UInt32,
            64 => Type::UInt64,
            _ => Type::UInt128,
        };
        match (signed(left), signed(right)) {
            (true, true) => Some(signed_width(width(left).max(width(right)))),
            (false, false) => Some(unsigned_width(width(left).max(width(right)))),
            (true, false) | (false, true) => {
                let (signed_ty, unsigned_ty) =
                    if signed(left) { (left, right) } else { (right, left) };
                if width(signed_ty) > width(unsigned_ty) {
                    Some(signed_ty.clone())
                } else {
                    // Need one more bit for the sign: u64 + i64 -> i128.
                    Some(signed_width((width(unsigned_ty) * 2).min(128)))
                }
            }
        }
    }

    /// Least upper bound used for conditional expressions and inferred
    /// return types: equal types, numeric promotion, null widening, or a
    /// canonical union.
    fn join_types(&self, left: &Type, right: &Type) -> Type {
        if left == right {
            return left.clone();
        }
        if *left == Type::Never {
            return right.clone();
        }
        if *right == Type::Never {
            return left.clone();
        }
        if *left == Type::Null {
            return Type::nullable(right.clone());
        }
        if *right == Type::Null {
            return Type::nullable(left.clone());
        }
        if let Type::Nullable(inner) = left {
            let joined = self.join_types(inner, right);
            return Type::nullable(joined);
        }
        if let Type::Nullable(inner) = right {
            let joined = self.join_types(left, inner);
            return Type::nullable(joined);
        }
        if let Some(promoted) = self.promote_numeric(left, right) {
            return promoted;
        }
        if self.is_assignable(left, right) {
            return right.clone();
        }
        if self.is_assignable(right, left) {
            return left.clone();
        }
        Type::union(vec![left.clone(), right.clone()])
    }

    /// Stricter join for array literal elements: numeric promotion and null
    /// widening are fine, unrelated types are not (that is what tuples and
    /// explicit unions are for).
    fn join_array_element(&self, left: &Type, right: &Type) -> Option<Type> {
        let joined = self.join_types(left, right);
        match joined {
            Type::Union(_) => None,
            other => Some(other),
        }
    }

    fn comparable(&self, left: &Type, right: &Type) -> bool {
        if left == &Type::Never || right == &Type::Never || left == right {
            return true;
        }
        if left.is_numeric() && right.is_numeric() {
            return true;
        }
        if left.is_stringy() && right.is_stringy() {
            return true;
        }
        match (left, right) {
            (Type::Null, Type::Nullable(_)) | (Type::Nullable(_), Type::Null) => true,
            (Type::Nullable(inner), other) | (other, Type::Nullable(inner)) => {
                self.comparable(inner, other)
            }
            (Type::Union(members), other) | (other, Type::Union(members)) => {
                members.iter().any(|member| self.comparable(member, other))
            }
            _ => false,
        }
    }

    fn require_assignable(&mut self, source: &Type, target: &Type, span: Span, context: &str) {
        if !self.is_assignable(source, target) {
            self.error(
                span,
                format!("{context}: expected `{target}`, found `{source}`"),
            );
        }
    }

    fn require_bool(&mut self, ty: &Type, span: Span, context: &str) {
        if *ty != Type::Bool && *ty != Type::Never {
            self.error(
                span,
                format!(
                    "{context} must be `bool`, found `{ty}`; ErisScript has no truthy/falsy values"
                ),
            );
        }
    }
}

// ======================================================================
// Statements and functions
// ======================================================================

impl Checker {
    fn check_statements(&mut self, statements: &[Stmt]) {
        // Pre-register function declarations of this block so calls do not
        // depend on declaration order (variables stay strictly sequential:
        // no hoisting for `let`/`const`).
        let mut context = DeclContext::default();
        for stmt in statements {
            if let StmtKind::FunctionDeclaration(function) = &stmt.kind {
                if let Some(name) = &function.name {
                    if context.preregistered.contains(&name.name)
                        || self.lookup_current(&name.name).is_some()
                    {
                        if context.duplicates.insert(name.name.clone()) {
                            self.error(
                                name.span,
                                format!("duplicate declaration of `{}`", name.name),
                            );
                        }
                        continue;
                    }
                    let sig = self.quiet_signature(function);
                    let symbol = self.insert_symbol(
                        &name.name,
                        sig.as_type(),
                        SymbolKind::Function,
                        true,
                    );
                    if let Some(scope) = self.scopes.last_mut() {
                        if let Some(stored) = scope.symbols.get_mut(&name.name) {
                            if stored.id == symbol.id {
                                stored.fn_sig = Some(sig);
                            }
                        }
                    }
                    context.preregistered.insert(name.name.clone());
                }
            }
        }
        self.decl_contexts.push(context);
        for stmt in statements {
            self.check_statement(stmt);
        }
        self.decl_contexts.pop();
    }

    fn check_block(&mut self, statements: &[Stmt]) {
        self.push_scope();
        self.check_statements(statements);
        self.pop_scope();
    }

    /// Signature built from annotations (and literal defaults) only, used
    /// for pre-registration. Errors are suppressed; the full pass over the
    /// declaration reports them properly.
    fn quiet_signature(&mut self, function: &Function) -> FnSig {
        self.quiet += 1;
        let mut params = Vec::new();
        for param in &function.params {
            let mut ty = if let Some(annotation) = &param.ty {
                self.resolve_type(annotation)
            } else if let Some(default) = &param.default {
                match &default.kind {
                    ExprKind::Literal(literal) => self.literal_type(literal),
                    _ => Type::Never,
                }
            } else {
                Type::Never
            };
            if param.optional {
                ty = Type::nullable(ty);
            }
            params.push(ParamInfo {
                name: param.name.name.clone(),
                ty,
                optional: param.optional || param.default.is_some(),
                rest: param.rest,
            });
        }
        let ret = match &function.return_type {
            Some(annotation) => self.resolve_type(annotation),
            None => Type::Void,
        };
        self.quiet -= 1;
        FnSig { params, ret }
    }

    fn literal_type(&self, literal: &Literal) -> Type {
        match literal {
            Literal::Int(_) => Type::Int64,
            Literal::Float(_) => Type::Float64,
            Literal::String(_) => Type::String,
            Literal::Bool(_) => Type::Bool,
            Literal::Null => Type::Null,
        }
    }

    fn check_statement(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Empty => {}
            StmtKind::Block(statements) => self.check_block(statements),
            StmtKind::Expression(expr) => {
                self.check_expr(expr);
            }
            StmtKind::VariableDeclaration(declaration) => {
                self.check_variable_declaration(declaration);
            }
            StmtKind::FunctionDeclaration(function) => {
                self.check_function_declaration(function);
            }
            StmtKind::Return(value) => self.check_return(value.as_ref(), stmt.span),
            StmtKind::If { condition, consequent, alternate } => {
                let snapshot = self.narrowed.clone();
                let condition_ty = self.check_expr(condition);
                self.require_bool(&condition_ty, condition.span, "if condition");
                let after_condition = self.narrowed.clone();

                self.narrowed = after_condition.clone();
                self.apply_narrowing(condition, true);
                self.check_statement(consequent);
                let consequent_exits = self.statement_exits(consequent);

                let mut alternate_exits = false;
                if let Some(alternate) = alternate {
                    self.narrowed = after_condition.clone();
                    self.apply_narrowing(condition, false);
                    self.check_statement(alternate);
                    alternate_exits = self.statement_exits(alternate);
                }

                self.narrowed = after_condition;
                match (consequent_exits, alternate_exits, alternate) {
                    (true, false, None) => self.apply_narrowing(condition, false),
                    (false, true, Some(_)) => self.apply_narrowing(condition, true),
                    _ => {}
                }
                let _ = snapshot;
            }
            StmtKind::While { condition, body } => {
                let condition_ty = self.check_expr(condition);
                self.require_bool(&condition_ty, condition.span, "while condition");
                let snapshot = self.narrowed.clone();
                self.apply_narrowing(condition, true);
                self.loop_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.narrowed = snapshot;
            }
            StmtKind::DoWhile { body, condition } => {
                self.loop_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                let condition_ty = self.check_expr(condition);
                self.require_bool(&condition_ty, condition.span, "do-while condition");
            }
            StmtKind::For { init, condition, update, body } => {
                self.push_scope();
                if let Some(init) = init {
                    match &**init {
                        ForInit::VariableDeclaration(declaration) => {
                            self.check_variable_declaration(declaration)
                        }
                        ForInit::Expression(expr) => {
                            self.check_expr(expr);
                        }
                    }
                }
                if let Some(condition) = condition {
                    let ty = self.check_expr(condition);
                    self.require_bool(&ty, condition.span, "for condition");
                }
                let snapshot = self.narrowed.clone();
                if let Some(condition) = condition {
                    self.apply_narrowing(condition, true);
                }
                self.loop_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.narrowed = snapshot;
                if let Some(update) = update {
                    self.check_expr(update);
                }
                self.pop_scope();
            }
            StmtKind::ForEach { kind, head, iterable, body } => {
                let iterable_ty = self.check_expr(iterable);
                let item_ty = self.iteration_item(&iterable_ty, *kind, iterable.span);
                self.push_scope();
                match head {
                    ForEachHead::Declaration { name, ty, .. } => {
                        let declared = match ty {
                            Some(annotation) => {
                                let annotation = self.resolve_type(annotation);
                                if item_ty != Type::Never {
                                    self.require_assignable(
                                        &item_ty,
                                        &annotation,
                                        name.span,
                                        "for loop variable",
                                    );
                                }
                                annotation
                            }
                            None => item_ty.clone(),
                        };
                        if self.lookup_current(&name.name).is_some() {
                            self.error(
                                name.span,
                                format!("duplicate declaration of `{}`", name.name),
                            );
                        } else {
                            self.insert_symbol(
                                &name.name,
                                declared,
                                SymbolKind::Variable { mutable: true },
                                true,
                            );
                        }
                    }
                    ForEachHead::Expression(expr) => {
                        self.lvalue_type(expr, LvaluePurpose::Assign);
                    }
                }
                self.loop_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.pop_scope();
            }
            StmtKind::Break(label) | StmtKind::Continue(label) => {
                let what = if matches!(stmt.kind, StmtKind::Break(_)) {
                    "break"
                } else {
                    "continue"
                };
                if label.is_some() {
                    self.error(stmt.span, "labels are not supported yet");
                }
                if self.loop_depth == 0 {
                    self.error(stmt.span, format!("`{what}` used outside of a loop"));
                }
            }
            StmtKind::Throw(value) => {
                let ty = self.check_expr(value);
                // A thrown string is wrapped in an `Error` by the runtime;
                // anything else must already be an `Error`.
                if ty != Type::Error && ty != Type::String && ty != Type::Never {
                    self.error(
                        value.span,
                        format!(
                            "`throw` requires an `Error` value (a string is wrapped \
                             automatically), found `{ty}`"
                        ),
                    );
                }
            }
            StmtKind::Try { block, handler, finalizer } => {
                self.check_block(block);
                if let Some(handler) = handler {
                    self.check_catch(handler);
                }
                if let Some(finalizer) = finalizer {
                    self.check_block(finalizer);
                }
            }
        }
    }

    fn iteration_item(&mut self, iterable: &Type, kind: ForEachKind, span: Span) -> Type {
        match kind {
            ForEachKind::Of => match iterable {
                Type::Array(inner) => (**inner).clone(),
                Type::String | Type::StringView => Type::Char32,
                Type::Map(key, value) => {
                    Type::Tuple(vec![(**key).clone(), (**value).clone()])
                }
                Type::Set(inner) => (**inner).clone(),
                Type::Tuple(items) => Type::union(items.clone()),
                Type::Never => Type::Never,
                other => {
                    self.error(span, format!("`{other}` is not iterable with `for...of`"));
                    Type::Never
                }
            },
            ForEachKind::In => match iterable {
                Type::Object(_) => Type::String,
                Type::Map(key, _) => (**key).clone(),
                Type::Array(_) | Type::String | Type::StringView => Type::Int64,
                Type::Never => Type::Never,
                other => {
                    self.error(span, format!("`for...in` cannot iterate `{other}`"));
                    Type::Never
                }
            },
        }
    }

    fn check_catch(&mut self, handler: &CatchClause) {
        self.push_scope();
        if let Some(param) = &handler.param {
            self.insert_symbol(
                &param.name,
                Type::Error,
                SymbolKind::Variable { mutable: true },
                true,
            );
        }
        self.check_statements(&handler.body);
        self.pop_scope();
    }

    fn check_return(&mut self, value: Option<&Expr>, span: Span) {
        if self.function_stack.is_empty() {
            self.error(span, "`return` used outside of a function");
            if let Some(value) = value {
                self.check_expr(value);
            }
            return;
        }
        let expected = self.function_stack.last().unwrap().expected.clone();
        match value {
            None => {
                if let Some(ctx) = self.function_stack.last_mut() {
                    ctx.saw_bare = true;
                }
                if let Some(expected) = &expected {
                    if *expected != Type::Void {
                        self.error(
                            span,
                            format!("this function must return a value of type `{expected}`"),
                        );
                    }
                }
            }
            Some(value) => {
                let actual = match &expected {
                    Some(expected) => self.check_expr_expected(value, expected),
                    None => self.check_expr(value),
                };
                if let Some(ctx) = self.function_stack.last_mut() {
                    ctx.saw_value = true;
                }
                match &expected {
                    Some(expected) => {
                        if *expected == Type::Void {
                            self.error(
                                value.span,
                                "this function is declared `void` and cannot return a value",
                            );
                        } else {
                            self.require_assignable(
                                &actual,
                                expected,
                                value.span,
                                "return value",
                            );
                        }
                    }
                    None => {
                        let current =
                            self.function_stack.last().unwrap().inferred.clone();
                        match current {
                            None => {
                                if let Some(ctx) = self.function_stack.last_mut() {
                                    ctx.inferred = Some(actual);
                                }
                            }
                            Some(existing) => {
                                match self.unify_return(&existing, &actual) {
                                    Some(joined) => {
                                        if let Some(ctx) = self.function_stack.last_mut() {
                                            ctx.inferred = Some(joined);
                                        }
                                    }
                                    None => {
                                        self.error(
                                            value.span,
                                            format!(
                                                "return statements must agree on one type; \
                                                 earlier returns give `{existing}`, this one \
                                                 gives `{actual}` — add a return type annotation \
                                                 to make the intended type explicit"
                                            ),
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether two return types can be the two branches of one inferred
    /// return type: identical, numerically promoted, or null-widened.
    fn unify_return(&self, left: &Type, right: &Type) -> Option<Type> {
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
        if let Some(promoted) = self.promote_numeric(left, right) {
            return Some(promoted);
        }
        if self.is_assignable(left, right) {
            return Some(right.clone());
        }
        if self.is_assignable(right, left) {
            return Some(left.clone());
        }
        None
    }

    fn check_variable_declaration(&mut self, declaration: &VariableDeclaration) {
        for declarator in &declaration.declarations {
            let name = &declarator.name;
            let annotation =
                declarator.ty.as_ref().map(|ty| self.resolve_type(ty));
            let mut assigned = false;
            let declared = match (&annotation, &declarator.init) {
                (Some(annotation), Some(init)) => {
                    let actual = self.check_expr_expected(init, annotation);
                    if actual != Type::Never {
                        self.require_assignable(
                            &actual,
                            annotation,
                            init.span,
                            &format!("initializer for `{}`", name.name),
                        );
                    }
                    assigned = true;
                    annotation.clone()
                }
                (None, Some(init)) => {
                    let actual = self.check_expr(init);
                    assigned = true;
                    match actual {
                        Type::Void => {
                            self.error(
                                declarator.span,
                                format!(
                                    "cannot infer a type for `{}` from a `void` value; \
                                     add a type annotation",
                                    name.name
                                ),
                            );
                            Type::Never
                        }
                        Type::Null => {
                            self.error(
                                declarator.span,
                                format!(
                                    "cannot infer a type for `{}` from `null` alone; \
                                     annotate it, for example `{}: SomeType?`",
                                    name.name, name.name
                                ),
                            );
                            Type::Never
                        }
                        other => other,
                    }
                }
                (Some(annotation), None) => {
                    if declaration.kind == VariableKind::Const {
                        self.error(
                            declarator.span,
                            format!("`const {}` requires an initializer", name.name),
                        );
                    }
                    annotation.clone()
                }
                (None, None) => {
                    self.error(
                        declarator.span,
                        format!(
                            "`{}` has neither an initializer nor a type annotation, so its \
                             type cannot be determined; ErisScript has no `any` fallback — \
                             add one of them",
                            name.name
                        ),
                    );
                    Type::Never
                }
            };
            if self.lookup_current(&name.name).is_some() {
                self.error(
                    name.span,
                    format!("duplicate declaration of `{}`", name.name),
                );
                continue;
            }
            self.insert_symbol(
                &name.name,
                declared,
                SymbolKind::Variable { mutable: declaration.kind == VariableKind::Let },
                assigned,
            );
        }
    }

    fn check_function_declaration(&mut self, function: &Function) {
        let Some(name) = &function.name else {
            self.error(function.span, "function declaration requires a name");
            return;
        };
        let in_current_context = self
            .decl_contexts
            .last()
            .map(|context| {
                context.preregistered.contains(&name.name)
                    || context.duplicates.contains(&name.name)
            })
            .unwrap_or(false);
        if let Some(context) = self.decl_contexts.last() {
            if context.duplicates.contains(&name.name) {
                return; // already reported during pre-registration
            }
        }
        if !in_current_context && self.lookup_current(&name.name).is_some() {
            self.error(
                name.span,
                format!("duplicate declaration of `{}`", name.name),
            );
            return;
        }
        self.check_function(function, None, true);
    }

    /// Checks a function declaration or function expression and returns its
    /// type. `expected` is a contextual function type (from an annotation),
    /// used to fill in unannotated parameters and the return type.
    fn check_function(
        &mut self,
        function: &Function,
        expected: Option<&Type>,
        is_declaration: bool,
    ) -> Type {
        let (expected_params, expected_ret) = match expected {
            Some(Type::Function(params, ret)) => (Some(params.clone()), Some((**ret).clone())),
            Some(Type::Nullable(inner)) => match &**inner {
                Type::Function(params, ret) => {
                    (Some(params.clone()), Some((**ret).clone()))
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        let annotated_ret =
            function.return_type.as_ref().map(|ty| self.resolve_type(ty));
        let expected_ret = annotated_ret.or(expected_ret);

        self.push_scope();
        let sig = self.process_params(&function.params, expected_params.as_deref());
        let provisional = FnSig {
            params: sig.params.clone(),
            ret: expected_ret.clone().unwrap_or(Type::Void),
        };
        if is_declaration {
            if let Some(name) = &function.name {
                // The enclosing scope is now second from the top.
                let depth = self.scopes.len();
                if depth >= 2 {
                    let id = self.new_id();
                    self.scopes[depth - 2].symbols.insert(
                        name.name.clone(),
                        Symbol {
                            id,
                            ty: provisional.as_type(),
                            kind: SymbolKind::Function,
                            assigned: true,
                            fn_sig: Some(provisional.clone()),
                        },
                    );
                }
            }
        } else if let Some(name) = &function.name {
            // A named function expression sees its own name inside its body.
            self.insert_symbol(
                &name.name,
                provisional.as_type(),
                SymbolKind::Function,
                true,
            );
            if let Some(symbol) = self.lookup_mut(&name.name) {
                symbol.fn_sig = Some(provisional.clone());
            }
        }

        self.function_stack.push(FunctionCtx {
            expected: expected_ret.clone(),
            inferred: None,
            saw_value: false,
            saw_bare: false,
        });
        self.check_statements(&function.body);
        let ctx = self.function_stack.pop().unwrap();
        self.pop_scope();

        let final_ret = match &expected_ret {
            Some(ret) => {
                if *ret != Type::Void && !block_definitely_returns(&function.body) {
                    self.error(
                        function.span,
                        format!(
                            "function may finish without returning a value of type `{ret}`"
                        ),
                    );
                }
                ret.clone()
            }
            None => inferred_return(&ctx, block_definitely_returns(&function.body)),
        };
        let final_sig = FnSig { params: sig.params.clone(), ret: final_ret };
        let final_type = final_sig.as_type();
        if is_declaration {
            if let Some(name) = &function.name {
                self.update_function_symbol(&name.name, &final_sig);
            }
        }
        final_type
    }

    fn check_arrow(
        &mut self,
        params: &[Param],
        return_type: Option<&TypeExpr>,
        body: &ArrowBody,
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        let (expected_params, expected_ret) = match expected {
            Some(Type::Function(params, ret)) => (Some(params.clone()), Some((**ret).clone())),
            Some(Type::Nullable(inner)) => match &**inner {
                Type::Function(params, ret) => {
                    (Some(params.clone()), Some((**ret).clone()))
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        let annotated_ret = return_type.map(|ty| self.resolve_type(ty));
        let expected_ret = annotated_ret.or(expected_ret);

        self.push_scope();
        let sig = self.process_params(params, expected_params.as_deref());
        self.function_stack.push(FunctionCtx {
            expected: expected_ret.clone(),
            inferred: None,
            saw_value: false,
            saw_bare: false,
        });
        let (body_returns, body_span) = match body {
            ArrowBody::Expression(expr) => {
                let actual = match &expected_ret {
                    Some(ret) => self.check_expr_expected(expr, ret),
                    None => self.check_expr(expr),
                };
                if let Some(ctx) = self.function_stack.last_mut() {
                    ctx.saw_value = true;
                    if ctx.expected.is_none() {
                        ctx.inferred = Some(actual);
                    }
                }
                if let Some(ret) = &expected_ret {
                    if *ret == Type::Void {
                        self.error(expr.span, "an arrow function returning `void` cannot return a value");
                    }
                }
                (true, expr.span)
            }
            ArrowBody::Block(statements) => {
                self.check_statements(statements);
                (block_definitely_returns(statements), span)
            }
        };
        let ctx = self.function_stack.pop().unwrap();
        self.pop_scope();

        let final_ret = match &expected_ret {
            Some(ret) => {
                if *ret != Type::Void && !body_returns {
                    self.error(
                        body_span,
                        format!("arrow function may finish without returning `{ret}`"),
                    );
                }
                ret.clone()
            }
            None => inferred_return(&ctx, body_returns),
        };
        FnSig { params: sig.params, ret: final_ret }.as_type()
    }

    /// Processes parameters inside a freshly pushed function scope: resolves
    /// each parameter's type from its annotation, its default value, or the
    /// contextual function type — and errors when none of them determines it.
    fn process_params(
        &mut self,
        params: &[Param],
        expected_params: Option<&[Type]>,
    ) -> FnSig {
        let mut infos: Vec<ParamInfo> = Vec::new();
        for (index, param) in params.iter().enumerate() {
            let annotation = param.ty.as_ref().map(|ty| self.resolve_type(ty));
            let default_ty = match (&annotation, &param.default) {
                (Some(annotation), Some(default)) => {
                    let actual = self.check_expr_expected(default, annotation);
                    self.require_assignable(
                        &actual,
                        annotation,
                        default.span,
                        &format!("default value for parameter `{}`", param.name.name),
                    );
                    Some(actual)
                }
                (None, Some(default)) => Some(self.check_expr(default)),
                _ => None,
            };
            let contextual = expected_params.and_then(|params| params.get(index)).cloned();
            let mut ty = match (annotation, default_ty, contextual) {
                (Some(annotation), _, _) => annotation,
                (None, Some(default_ty), _) if default_ty != Type::Never => default_ty,
                (None, _, Some(contextual)) => contextual,
                _ => {
                    self.error(
                        param.span,
                        format!(
                            "parameter `{}` has no type annotation and no default value, so \
                             its type cannot be inferred; ErisScript has no `any` fallback — \
                             annotate it, for example `{}: int`",
                            param.name.name, param.name.name
                        ),
                    );
                    Type::Never
                }
            };
            if param.optional {
                ty = Type::nullable(ty);
            }
            if param.rest && !matches!(ty, Type::Array(_)) && ty != Type::Never {
                self.error(
                    param.span,
                    format!(
                        "rest parameter `{}` must have an array type, found `{ty}`",
                        param.name.name
                    ),
                );
            }
            if self.lookup_current(&param.name.name).is_some() {
                self.error(
                    param.name.span,
                    format!("duplicate parameter `{}`", param.name.name),
                );
                continue;
            }
            self.insert_symbol(
                &param.name.name,
                ty.clone(),
                SymbolKind::Parameter,
                true,
            );
            infos.push(ParamInfo {
                name: param.name.name.clone(),
                ty,
                optional: param.optional || param.default.is_some(),
                rest: param.rest,
            });
        }
        FnSig { params: infos, ret: Type::Void }
    }

    // ------------------------------------------------------------------
    // Narrowing
    // ------------------------------------------------------------------

    fn apply_narrowing(&mut self, condition: &Expr, truth: bool) {
        match &condition.kind {
            ExprKind::Binary { operator, left, right } => {
                let is_equal = match operator {
                    BinaryOperator::StrictEqual => Some(true),
                    BinaryOperator::StrictNotEqual => Some(false),
                    _ => None,
                };
                if let Some(equal_means_null) = is_equal {
                    // `x === null` with truth=true means x is null; with
                    // truth=false it means x is not null, and vice versa.
                    let null_case = equal_means_null == truth;
                    if let (ExprKind::Identifier(ident), ExprKind::Literal(Literal::Null)) =
                        (&left.kind, &right.kind)
                    {
                        self.narrow_one(ident, null_case);
                    } else if let (ExprKind::Literal(Literal::Null), ExprKind::Identifier(ident)) =
                        (&left.kind, &right.kind)
                    {
                        self.narrow_one(ident, null_case);
                    }
                }
            }
            ExprKind::Logical { operator, left, right } => match operator {
                LogicalOperator::And if truth => {
                    self.apply_narrowing(left, true);
                    self.apply_narrowing(right, true);
                }
                LogicalOperator::Or if !truth => {
                    self.apply_narrowing(left, false);
                    self.apply_narrowing(right, false);
                }
                _ => {}
            },
            ExprKind::Unary { operator: UnaryOperator::Not, argument } => {
                self.apply_narrowing(argument, !truth);
            }
            _ => {}
        }
    }

    fn narrow_one(&mut self, ident: &Ident, to_null: bool) {
        let Some(symbol) = self.lookup(&ident.name) else {
            return;
        };
        let (id, declared) = (symbol.id, symbol.ty.clone());
        if to_null {
            let can_be_null = matches!(
                declared,
                Type::Nullable(_) | Type::Null | Type::Union(_)
            );
            if can_be_null {
                self.narrowed.insert(id, Type::Null);
            } else {
                self.narrowed.insert(id, Type::Never);
            }
        } else {
            let non_null = match &declared {
                Type::Nullable(inner) => (**inner).clone(),
                Type::Null => Type::Never,
                Type::Union(members) => {
                    let members: Vec<Type> =
                        members.iter().filter(|m| **m != Type::Null).cloned().collect();
                    Type::union(members)
                }
                other => other.clone(),
            };
            self.narrowed.insert(id, non_null);
        }
    }

    fn statement_exits(&self, stmt: &Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Return(_)
            | StmtKind::Throw(_)
            | StmtKind::Break(_)
            | StmtKind::Continue(_) => true,
            StmtKind::Block(statements) => statements.iter().any(|s| self.statement_exits(s)),
            StmtKind::If { consequent, alternate, .. } => {
                self.statement_exits(consequent)
                    && alternate
                        .as_ref()
                        .map(|alt| self.statement_exits(alt))
                        .unwrap_or(false)
            }
            StmtKind::Try { block, handler, .. } => {
                block.iter().any(|s| self.statement_exits(s))
                    && handler
                        .as_ref()
                        .map(|h| h.body.iter().any(|s| self.statement_exits(s)))
                        .unwrap_or(true)
            }
            _ => false,
        }
    }
}

fn block_definitely_returns(statements: &[Stmt]) -> bool {
    fn stmt_returns(stmt: &Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Return(_) | StmtKind::Throw(_) => true,
            StmtKind::Block(statements) => block_definitely_returns(statements),
            StmtKind::If { consequent, alternate, .. } => {
                stmt_returns(consequent)
                    && alternate.as_ref().map(|alt| stmt_returns(alt)).unwrap_or(false)
            }
            StmtKind::Try { block, handler, .. } => {
                block_definitely_returns(block)
                    && handler
                        .as_ref()
                        .map(|h| block_definitely_returns(&h.body))
                        .unwrap_or(true)
            }
            _ => false,
        }
    }
    statements.iter().any(stmt_returns)
}

fn inferred_return(ctx: &FunctionCtx, definitely_returns: bool) -> Type {
    if !ctx.saw_value {
        return Type::Void;
    }
    let inferred = ctx.inferred.clone().unwrap_or(Type::Void);
    if inferred == Type::Void {
        return Type::Void;
    }
    // Falling off the end (or a bare `return`) yields null in the absence
    // of `undefined`, so an inferred value type widens to nullable unless
    // every path returns a value.
    if ctx.saw_bare || !definitely_returns {
        Type::nullable(inferred)
    } else {
        inferred
    }
}

// ======================================================================
// Expressions
// ======================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LvaluePurpose {
    Assign,
    Update,
}

impl Checker {
    fn check_expr(&mut self, expr: &Expr) -> Type {
        self.type_expr(expr, None)
    }

    fn check_expr_expected(&mut self, expr: &Expr, expected: &Type) -> Type {
        self.type_expr(expr, Some(expected))
    }

    fn type_expr(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let ty = self.type_expr_inner(expr, expected);
        self.expr_types.insert(expr.span.start, ty.clone());
        ty
    }

    fn type_expr_inner(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        match &expr.kind {
            ExprKind::Literal(literal) => {
                // A numeric literal adapts to the numeric type its context
                // demands (annotation, parameter, element, ...), the same
                // way Rust infers literal types: `let x: int32 = 5` is not
                // an int64/int32 mismatch.
                if let Some(expected) = expected {
                    match literal {
                        Literal::Int(_) if expected.is_numeric() => {
                            return expected.clone();
                        }
                        Literal::Float(_) if expected.is_float() => {
                            return expected.clone();
                        }
                        Literal::String(_) if *expected == Type::StringView => {
                            return Type::StringView;
                        }
                        _ => {}
                    }
                }
                self.literal_type(literal)
            }
            ExprKind::Identifier(ident) => self.check_identifier(ident),
            ExprKind::This => {
                self.error(
                    expr.span,
                    "`this` is only available inside class methods (classes arrive in Phase 6)",
                );
                Type::Never
            }
            ExprKind::Array(elements) => self.check_array(elements, expected, expr.span),
            ExprKind::Object(properties) => {
                self.check_object(properties, expected, expr.span)
            }
            ExprKind::Function(function) => {
                self.check_function(function, expected, false)
            }
            ExprKind::ArrowFunction { params, return_type, body, .. } => {
                self.check_arrow(params, return_type.as_ref(), body, expected, expr.span)
            }
            ExprKind::Template { expressions, .. } => {
                for part in expressions {
                    let ty = self.check_expr(part);
                    if ty == Type::Void {
                        self.error(
                            part.span,
                            "a `void` value cannot be interpolated into a template string",
                        );
                    }
                }
                Type::String
            }
            ExprKind::Unary { operator, argument } => {
                let arg = self.check_expr(argument);
                self.unary_result(*operator, &arg, expr.span)
            }
            ExprKind::Update { argument, .. } => {
                match self.lvalue_type(argument, LvaluePurpose::Update) {
                    Some(ty) => {
                        if !ty.is_numeric() && ty != Type::Never {
                            self.error(
                                expr.span,
                                format!("`++`/`--` require a numeric operand, found `{ty}`"),
                            );
                        }
                        ty
                    }
                    None => Type::Never,
                }
            }
            ExprKind::Binary { operator, left, right } => {
                let left_ty = self.check_expr(left);
                let right_ty = self.check_expr(right);
                self.binary_result(*operator, &left_ty, &right_ty, expr.span)
            }
            ExprKind::Logical { operator, left, right } => {
                self.check_logical(*operator, left, right, expected, expr.span)
            }
            ExprKind::Assignment { operator, target, value } => {
                self.check_assignment(*operator, target, value, expr.span)
            }
            ExprKind::Conditional { condition, consequent, alternate } => {
                let condition_ty = self.check_expr(condition);
                self.require_bool(&condition_ty, condition.span, "conditional condition");
                let snapshot = self.narrowed.clone();
                self.apply_narrowing(condition, true);
                let then_ty = match expected {
                    Some(expected) => self.check_expr_expected(consequent, expected),
                    None => self.check_expr(consequent),
                };
                self.narrowed = snapshot.clone();
                self.apply_narrowing(condition, false);
                let else_ty = match expected {
                    Some(expected) => self.check_expr_expected(alternate, expected),
                    None => self.check_expr(alternate),
                };
                self.narrowed = snapshot;
                if let Some(expected) = expected {
                    if self.is_assignable(&then_ty, expected)
                        && self.is_assignable(&else_ty, expected)
                    {
                        return expected.clone();
                    }
                }
                self.join_types(&then_ty, &else_ty)
            }
            ExprKind::Call { callee, type_args, arguments, optional } => {
                self.check_call(callee, type_args, arguments, *optional, expr.span)
            }
            ExprKind::Member { object, property, optional } => {
                self.check_member(object, property, *optional, expr.span)
            }
            ExprKind::New { callee, type_args, arguments } => {
                self.check_new(callee, type_args, arguments.as_deref(), expr.span)
            }
        }
    }

    fn check_identifier(&mut self, ident: &Ident) -> Type {
        if ident.name == "undefined" {
            self.error(
                ident.span,
                "`undefined` does not exist in ErisScript; use `null` (and a `T?` type) instead",
            );
            return Type::Never;
        }
        match self.lookup(&ident.name).cloned() {
            Some(symbol) => {
                if !symbol.assigned {
                    self.error(
                        ident.span,
                        format!("`{}` is used before it is assigned a value", ident.name),
                    );
                }
                self.narrowed
                    .get(&symbol.id)
                    .cloned()
                    .unwrap_or(symbol.ty)
            }
            None => {
                self.error(ident.span, format!("unknown name `{}`", ident.name));
                Type::Never
            }
        }
    }

    fn unary_result(&mut self, operator: UnaryOperator, arg: &Type, span: Span) -> Type {
        match operator {
            UnaryOperator::Negate | UnaryOperator::Positive => {
                if arg.is_numeric() || *arg == Type::Never {
                    arg.clone()
                } else {
                    self.error(span, format!("unary +/- require a number, found `{arg}`"));
                    Type::Never
                }
            }
            UnaryOperator::Not => {
                self.require_bool(arg, span, "operand of `!`");
                Type::Bool
            }
            UnaryOperator::BitNot => {
                if arg.is_integer() || *arg == Type::Never {
                    arg.clone()
                } else {
                    self.error(span, format!("`~` requires an integer, found `{arg}`"));
                    Type::Never
                }
            }
            UnaryOperator::TypeOf => Type::String,
            UnaryOperator::Void => Type::Void,
            UnaryOperator::Delete => {
                self.error(
                    span,
                    "`delete` is not supported: object shapes are fixed by their type \
                     (use a `Map` for removable keys)",
                );
                Type::Bool
            }
            UnaryOperator::Await => match arg {
                Type::Named(name, args) if name == "Promise" && args.len() == 1 => {
                    args[0].clone()
                }
                Type::Nullable(inner) => match &**inner {
                    Type::Named(name, args) if name == "Promise" && args.len() == 1 => {
                        Type::nullable(args[0].clone())
                    }
                    _ => arg.clone(),
                },
                _ => arg.clone(),
            },
        }
    }

    fn binary_result(
        &mut self,
        operator: BinaryOperator,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Type {
        use BinaryOperator::*;
        if *left == Type::Never || *right == Type::Never {
            return match operator {
                StrictEqual
                | StrictNotEqual
                | LessThan
                | LessThanOrEqual
                | GreaterThan
                | GreaterThanOrEqual
                | InstanceOf
                | In => Type::Bool,
                _ => Type::Never,
            };
        }
        match operator {
            Add => {
                // JS-like concatenation: a string plus any primitive value.
                if (left.is_stringy() && right.is_primitive())
                    || (right.is_stringy() && left.is_primitive())
                {
                    return Type::String;
                }
                self.numeric_result(operator, left, right, span)
            }
            Subtract | Multiply | Divide | Remainder | Exponent => {
                self.numeric_result(operator, left, right, span)
            }
            BitAnd | BitOr | BitXor => {
                if left.is_integer() && right.is_integer() {
                    self.promote_numeric(left, right).unwrap_or(Type::Never)
                } else if *left == Type::Bool && *right == Type::Bool {
                    Type::Bool
                } else {
                    self.error(
                        span,
                        format!("bitwise operators require integers, found `{left}` and `{right}`"),
                    );
                    Type::Never
                }
            }
            ShiftLeft | ShiftRight | UnsignedShiftRight => {
                if left.is_integer() && right.is_integer() {
                    left.clone()
                } else {
                    self.error(
                        span,
                        format!("shift operators require integers, found `{left}` and `{right}`"),
                    );
                    Type::Never
                }
            }
            StrictEqual | StrictNotEqual => {
                if !self.comparable(left, right) {
                    self.error(
                        span,
                        format!(
                            "values of type `{left}` and `{right}` can never be equal; \
                             comparison is not allowed"
                        ),
                    );
                }
                Type::Bool
            }
            LessThan | LessThanOrEqual | GreaterThan | GreaterThanOrEqual => {
                if (left.is_numeric() && right.is_numeric())
                    || (left.is_stringy() && right.is_stringy())
                    || (*left == Type::Char32 && *right == Type::Char32)
                {
                    Type::Bool
                } else {
                    self.error(
                        span,
                        format!("cannot order values of type `{left}` and `{right}`"),
                    );
                    Type::Never
                }
            }
            InstanceOf => Type::Bool,
            In => {
                let ok = match right {
                    Type::Object(_) => left.is_stringy(),
                    Type::Map(key, _) => self.is_assignable(left, key),
                    Type::Array(_) => left.is_integer(),
                    _ => false,
                };
                if !ok {
                    self.error(
                        span,
                        format!("`in` cannot test `{left}` against `{right}`"),
                    );
                }
                Type::Bool
            }
        }
    }

    fn numeric_result(
        &mut self,
        operator: BinaryOperator,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Type {
        if left.is_numeric() && right.is_numeric() {
            // Rust/C numeric semantics: int op int stays int (so `/` on
            // integers truncates and `%` keeps the dividend's sign — those
            // are codegen concerns; the result *type* is what matters here),
            // and mixing an int with a float promotes to the float type.
            self.promote_numeric(left, right).unwrap_or(Type::Never)
        } else {
            self.error(
                span,
                format!(
                    "operator `{}` cannot be applied to `{left}` and `{right}`; \
                     conversions are explicit in ErisScript",
                    binary_operator_text(operator)
                ),
            );
            Type::Never
        }
    }

    fn check_logical(
        &mut self,
        operator: LogicalOperator,
        left: &Expr,
        right: &Expr,
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        match operator {
            LogicalOperator::And | LogicalOperator::Or => {
                let left_ty = self.check_expr(left);
                self.require_bool(&left_ty, left.span, "operand of `&&`/`||`");
                let snapshot = self.narrowed.clone();
                self.apply_narrowing(left, operator == LogicalOperator::And);
                let right_ty = self.check_expr(right);
                self.narrowed = snapshot;
                self.require_bool(&right_ty, right.span, "operand of `&&`/`||`");
                Type::Bool
            }
            LogicalOperator::NullishCoalescing => {
                let left_ty = self.check_expr(left);
                match &left_ty {
                    Type::Never => self.check_expr(right),
                    Type::Nullable(inner) => {
                        let inner = (**inner).clone();
                        let right_ty = match expected {
                            Some(expected) => self.check_expr_expected(right, expected),
                            None => self.check_expr(right),
                        };
                        if right_ty == Type::Never {
                            return Type::nullable(inner);
                        }
                        self.join_types(&inner, &right_ty)
                    }
                    other => {
                        self.error(
                            span,
                            format!(
                                "`??` requires a nullable (`T?`) left operand, found `{other}`; \
                                 the value can never be null, so the fallback is dead code"
                            ),
                        );
                        self.check_expr(right);
                        left_ty.clone()
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Arrays and objects
    // ------------------------------------------------------------------

    fn check_array(
        &mut self,
        elements: &[ArrayElement],
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        let expected = expected.map(|ty| match ty {
            Type::Nullable(inner) => &**inner,
            other => other,
        });
        if let Some(Type::Tuple(items)) = expected {
            let items = items.clone();
            if elements.len() != items.len()
                || elements.iter().any(|e| matches!(e, ArrayElement::Spread(_)))
            {
                self.error(
                    span,
                    format!(
                        "tuple type expects {} element(s), found {}",
                        items.len(),
                        elements.len()
                    ),
                );
            }
            for (index, element) in elements.iter().enumerate() {
                if let ArrayElement::Expression(expr) = element {
                    if let Some(item_ty) = items.get(index) {
                        let actual = self.check_expr_expected(expr, item_ty);
                        self.require_assignable(&actual, item_ty, expr.span, "tuple element");
                    } else {
                        self.check_expr(expr);
                    }
                }
            }
            return Type::Tuple(items);
        }
        let expected_elem = match expected {
            Some(Type::Array(inner)) => Some((**inner).clone()),
            _ => None,
        };
        let mut inferred: Option<Type> = None;
        for element in elements {
            let element_ty = match element {
                ArrayElement::Expression(expr) => match &expected_elem {
                    Some(elem) => {
                        let actual = self.check_expr_expected(expr, elem);
                        self.require_assignable(&actual, elem, expr.span, "array element");
                        actual
                    }
                    None => self.check_expr(expr),
                },
                ArrayElement::Spread(expr) => {
                    let spread_ty = self.check_expr(expr);
                    match spread_ty {
                        Type::Array(inner) => (*inner).clone(),
                        Type::Never => Type::Never,
                        other => {
                            self.error(
                                expr.span,
                                format!("only an array can be spread into an array, found `{other}`"),
                            );
                            Type::Never
                        }
                    }
                }
            };
            if element_ty == Type::Never {
                continue;
            }
            inferred = Some(match inferred {
                None => element_ty,
                Some(previous) => match self.join_array_element(&previous, &element_ty) {
                    Some(joined) => joined,
                    None => {
                        self.error(
                            span,
                            format!(
                                "array elements must all have one type; found `{previous}` and \
                                 `{element_ty}` — use a tuple type like \
                                 `[{previous}, {element_ty}]` or an explicit element type"
                            ),
                        );
                        previous
                    }
                },
            });
        }
        if let Some(elem) = expected_elem {
            return Type::Array(Box::new(elem));
        }
        match inferred {
            Some(elem) => Type::Array(Box::new(elem)),
            None => {
                if elements.is_empty() {
                    self.error(
                        span,
                        "cannot infer the element type of an empty array literal; \
                         add a type annotation, for example `const xs: int[] = []`",
                    );
                }
                Type::Array(Box::new(Type::Never))
            }
        }
    }

    fn object_key_name(&mut self, key: &ObjectKey) -> Option<String> {
        match key {
            ObjectKey::Identifier(name, _) => Some(name.clone()),
            ObjectKey::String(value, _) => Some(value.clone()),
            ObjectKey::Number(raw, _) => Some(raw.clone()),
            ObjectKey::Computed(expr) => match &expr.kind {
                ExprKind::Literal(Literal::String(value)) => Some(value.clone()),
                _ => None,
            },
        }
    }

    fn check_object(
        &mut self,
        properties: &[ObjectProperty],
        expected: Option<&Type>,
        span: Span,
    ) -> Type {
        let expected = expected.map(|ty| match ty {
            Type::Nullable(inner) => &**inner,
            other => other,
        });
        if let Some(Type::Map(key_ty, value_ty)) = expected {
            let (key_ty, value_ty) = ((**key_ty).clone(), (**value_ty).clone());
            if key_ty != Type::String && key_ty != Type::StringView {
                self.error(
                    span,
                    "an object literal can only become a `Map` with string keys; \
                     build other maps with `set`",
                );
            }
            for property in properties {
                match property {
                    ObjectProperty::KeyValue { key, value } => {
                        if self.object_key_name(key).is_none() {
                            self.error(key_span(key), "map literal keys must be literal strings");
                        }
                        let actual = self.check_expr_expected(value, &value_ty);
                        self.require_assignable(&actual, &value_ty, value.span, "map value");
                    }
                    ObjectProperty::Shorthand(ident) => {
                        let actual = self.check_identifier(ident);
                        self.require_assignable(&actual, &value_ty, ident.span, "map value");
                    }
                    _ => {
                        self.error(span, "spread and methods are not allowed in a map literal");
                    }
                }
            }
            return Type::Map(Box::new(key_ty), Box::new(value_ty));
        }

        let expected_fields: Option<Vec<(String, Type)>> = match expected {
            Some(Type::Object(fields)) => Some(fields.clone()),
            _ => None,
        };
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for property in properties {
            match property {
                ObjectProperty::KeyValue { key, value } => {
                    let Some(name) = self.object_key_name(key) else {
                        self.check_expr(value);
                        self.error(
                            key_span(key),
                            "computed keys do not fit a fixed object shape; use a `Map` \
                             for runtime keys",
                        );
                        continue;
                    };
                    if !seen.insert(name.clone()) {
                        self.error(key_span(key), format!("duplicate object field `{name}`"));
                        self.check_expr(value);
                        continue;
                    }
                    let field_ty = match expected_fields
                        .as_ref()
                        .and_then(|fields| fields.iter().find(|(n, _)| *n == name))
                    {
                        Some((_, field_ty)) => {
                            let field_ty = field_ty.clone();
                            let actual = self.check_expr_expected(value, &field_ty);
                            self.require_assignable(
                                &actual,
                                &field_ty,
                                value.span,
                                &format!("field `{name}`"),
                            );
                            field_ty
                        }
                        None => self.check_expr(value),
                    };
                    fields.push((name, field_ty));
                }
                ObjectProperty::Shorthand(ident) => {
                    if !seen.insert(ident.name.clone()) {
                        self.error(ident.span, format!("duplicate object field `{}`", ident.name));
                        continue;
                    }
                    let ty = self.check_identifier(ident);
                    fields.push((ident.name.clone(), ty));
                }
                ObjectProperty::Spread(expr) => {
                    let spread_ty = self.check_expr(expr);
                    match spread_ty {
                        Type::Object(spread_fields) => {
                            for (name, ty) in spread_fields {
                                match fields.iter_mut().find(|(n, _)| *n == name) {
                                    Some((_, existing)) => {
                                        if *existing != ty {
                                            self.error(
                                                expr.span,
                                                format!(
                                                    "spread field `{name}` has type `{ty}`, \
                                                     conflicting with `{existing}`"
                                                ),
                                            );
                                        }
                                    }
                                    None => {
                                        seen.insert(name.clone());
                                        fields.push((name, ty));
                                    }
                                }
                            }
                        }
                        Type::Never => {}
                        other => {
                            self.error(
                                expr.span,
                                format!("only an object can be spread into an object, found `{other}`"),
                            );
                        }
                    }
                }
                ObjectProperty::Method { key, function } => {
                    let Some(name) = self.object_key_name(key) else {
                        self.error(key_span(key), "method keys must be literal names");
                        continue;
                    };
                    if !seen.insert(name.clone()) {
                        self.error(key_span(key), format!("duplicate object field `{name}`"));
                        continue;
                    }
                    let field_expected = expected_fields
                        .as_ref()
                        .and_then(|fields| fields.iter().find(|(n, _)| *n == name))
                        .map(|(_, ty)| ty.clone());
                    let ty =
                        self.check_function(function, field_expected.as_ref(), false);
                    fields.push((name, ty));
                }
            }
        }

        if let Some(expected_fields) = &expected_fields {
            for (name, _) in &fields {
                if !expected_fields.iter().any(|(n, _)| n == name) {
                    self.error(
                        span,
                        format!("object literal has field `{name}`, which is not part of the expected type"),
                    );
                }
            }
            for (name, field_ty) in expected_fields {
                let present = fields.iter().any(|(n, _)| n == name);
                if !present && !matches!(field_ty, Type::Nullable(_)) {
                    self.error(span, format!("object literal is missing field `{name}`"));
                }
            }
            return Type::Object(expected_fields.clone());
        }
        if fields.is_empty() && properties.is_empty() {
            self.error(
                span,
                "cannot infer the shape of an empty object literal; add a type annotation",
            );
            return Type::Object(Vec::new());
        }
        if let Some(Type::Named(_, _)) = expected {
            // Nominal user types are validated once declarations exist
            // (Phase 6); the literal's own fields were still checked above.
            return expected.unwrap().clone();
        }
        Type::object(fields)
    }

    // ------------------------------------------------------------------
    // Assignment
    // ------------------------------------------------------------------

    fn check_assignment(
        &mut self,
        operator: AssignmentOperator,
        target: &Expr,
        value: &Expr,
        span: Span,
    ) -> Type {
        use AssignmentOperator::*;
        match operator {
            Assign => {
                let Some(target_ty) = self.lvalue_type(target, LvaluePurpose::Assign) else {
                    self.check_expr(value);
                    return Type::Never;
                };
                let actual = self.check_expr_expected(value, &target_ty);
                if actual != Type::Never {
                    self.require_assignable(&actual, &target_ty, value.span, "assignment");
                }
                self.after_assignment(target, &actual);
                target_ty
            }
            NullishAssign => {
                let Some(target_ty) = self.lvalue_type(target, LvaluePurpose::Assign) else {
                    self.check_expr(value);
                    return Type::Never;
                };
                let inner = match &target_ty {
                    Type::Nullable(inner) => (**inner).clone(),
                    Type::Never => Type::Never,
                    other => {
                        self.error(
                            span,
                            format!(
                                "`??=` requires a nullable (`T?`) target, found `{other}`; \
                                 the value can never be null"
                            ),
                        );
                        other.clone()
                    }
                };
                let actual = self.check_expr_expected(value, &inner);
                if actual != Type::Never
                    && !self.is_assignable(&actual, &inner)
                    && !self.is_assignable(&actual, &target_ty)
                {
                    self.error(
                        value.span,
                        format!("assignment: expected `{inner}`, found `{actual}`"),
                    );
                }
                if let ExprKind::Identifier(ident) = &target.kind {
                    self.mark_assigned(&ident.name);
                    if let Some(symbol) = self.lookup(&ident.name).cloned() {
                        self.narrowed.insert(symbol.id, inner.clone());
                    }
                }
                target_ty
            }
            LogicalAndAssign | LogicalOrAssign => {
                let Some(target_ty) = self.lvalue_type(target, LvaluePurpose::Update) else {
                    self.check_expr(value);
                    return Type::Never;
                };
                let actual = self.check_expr(value);
                self.require_bool(&target_ty, target.span, "target of `&&=`/`||=`");
                self.require_bool(&actual, value.span, "value of `&&=`/`||=`");
                Type::Bool
            }
            compound => {
                let Some(target_ty) = self.lvalue_type(target, LvaluePurpose::Update) else {
                    self.check_expr(value);
                    return Type::Never;
                };
                let value_ty = self.check_expr(value);
                let binary = compound_binary(compound);
                let result = self.binary_result(binary, &target_ty, &value_ty, span);
                if result != Type::Never {
                    self.require_assignable(&result, &target_ty, span, "compound assignment");
                }
                target_ty
            }
        }
    }

    fn after_assignment(&mut self, target: &Expr, value_ty: &Type) {
        if let ExprKind::Identifier(ident) = &target.kind {
            self.mark_assigned(&ident.name);
            if let Some(symbol) = self.lookup(&ident.name).cloned() {
                if *value_ty == Type::Null {
                    self.narrowed.insert(symbol.id, Type::Null);
                } else if self.is_assignable(value_ty, &symbol.ty)
                    && !matches!(value_ty, Type::Nullable(_))
                {
                    self.narrowed.insert(symbol.id, value_ty.clone());
                } else {
                    self.narrowed.remove(&symbol.id);
                }
            }
        }
    }

    fn lvalue_type(&mut self, expr: &Expr, purpose: LvaluePurpose) -> Option<Type> {
        match &expr.kind {
            ExprKind::Identifier(ident) => {
                let symbol = match self.lookup(&ident.name).cloned() {
                    Some(symbol) => symbol,
                    None => {
                        if ident.name == "undefined" {
                            self.error(ident.span, "`undefined` does not exist in ErisScript");
                        } else {
                            self.error(
                                ident.span,
                                format!("unknown name `{}`", ident.name),
                            );
                        }
                        return None;
                    }
                };
                match symbol.kind {
                    SymbolKind::Variable { mutable: false } => {
                        self.error(
                            ident.span,
                            format!("cannot assign to `const {}`", ident.name),
                        );
                        return None;
                    }
                    SymbolKind::Builtin => {
                        self.error(
                            ident.span,
                            format!("cannot assign to the builtin `{}`", ident.name),
                        );
                        return None;
                    }
                    _ => {}
                }
                if purpose == LvaluePurpose::Update && !symbol.assigned {
                    self.error(
                        ident.span,
                        format!("`{}` is used before it is assigned a value", ident.name),
                    );
                    return None;
                }
                self.expr_types.insert(expr.span.start, symbol.ty.clone());
                Some(symbol.ty)
            }
            ExprKind::Member { optional, property, .. } => {
                if *optional {
                    self.error(
                        expr.span,
                        "cannot assign through an optional chain (`?.`)",
                    );
                    self.check_expr(expr);
                    return None;
                }
                let ty = self.check_expr(expr);
                if let MemberProperty::Identifier(name) = property {
                    if name.name == "length" || name.name == "size" {
                        self.error(
                            expr.span,
                            format!("`{}` is read-only and cannot be assigned", name.name),
                        );
                        return None;
                    }
                }
                if matches!(ty, Type::Function(_, _)) {
                    self.error(expr.span, "cannot assign to a method");
                    return None;
                }
                if ty == Type::Never {
                    return None;
                }
                Some(ty)
            }
            _ => {
                self.check_expr(expr);
                self.error(
                    expr.span,
                    "invalid assignment target; assign to a variable, a field, or an index",
                );
                None
            }
        }
    }

    // ------------------------------------------------------------------
    // Member access
    // ------------------------------------------------------------------

    /// Applies optional-chain semantics: returns the effective (unwrapped)
    /// type and whether the result must be re-wrapped in `Nullable`.
    fn unwrap_chain(
        &mut self,
        ty: &Type,
        optional: bool,
        node: &Expr,
        span: Span,
    ) -> (Type, bool) {
        if *ty == Type::Never {
            return (Type::Never, false);
        }
        if let Type::Nullable(inner) = ty {
            if optional || expr_has_optional_chain(node) {
                return ((**inner).clone(), true);
            }
            self.error(
                span,
                format!(
                    "this value has type `{ty}` and may be null; use `?.` or narrow it \
                     with a null check first"
                ),
            );
            return ((**inner).clone(), false);
        }
        if optional {
            self.error(
                span,
                format!(
                    "optional chaining (`?.`) requires a nullable (`T?`) value, found `{ty}`; \
                     the value can never be null"
                ),
            );
        }
        (ty.clone(), false)
    }

    fn check_member(
        &mut self,
        object: &Expr,
        property: &MemberProperty,
        optional: bool,
        span: Span,
    ) -> Type {
        let object_ty = self.check_expr(object);
        let (effective, wrap) = self.unwrap_chain(&object_ty, optional, object, span);
        let result = match property {
            MemberProperty::Identifier(ident) => {
                self.member_field_type(&effective, &ident.name, span)
            }
            MemberProperty::Computed(index) => {
                let index_ty = self.check_expr(index);
                self.computed_member_type(&effective, index, &index_ty, span)
            }
        };
        if wrap {
            Type::nullable(result)
        } else {
            result
        }
    }

    fn member_field_type(&mut self, ty: &Type, name: &str, span: Span) -> Type {
        if *ty == Type::Never {
            return Type::Never;
        }
        if let Some(sig) = self.method_signature(ty, name) {
            return sig.as_type();
        }
        match ty {
            Type::Object(fields) => match fields.iter().find(|(n, _)| n == name) {
                Some((_, field_ty)) => field_ty.clone(),
                None => {
                    self.error(span, format!("type `{ty}` has no field `{name}`"));
                    Type::Never
                }
            },
            Type::Error => {
                if name == "message" {
                    Type::String
                } else {
                    self.error(span, format!("`Error` has no field `{name}`"));
                    Type::Never
                }
            }
            Type::String | Type::StringView => {
                if name == "length" {
                    Type::Int64
                } else {
                    self.unknown_member(ty, name, span)
                }
            }
            Type::Array(_) => {
                if name == "length" {
                    Type::Int64
                } else {
                    self.unknown_member(ty, name, span)
                }
            }
            Type::Map(_, _) | Type::Set(_) => {
                if name == "size" {
                    Type::Int64
                } else {
                    self.unknown_member(ty, name, span)
                }
            }
            Type::Tuple(_) => {
                if name == "length" {
                    Type::Int64
                } else {
                    self.unknown_member(ty, name, span)
                }
            }
            Type::Named(marker, _) if marker == "::console" => match name {
                "log" | "error" | "warn" => {
                    Type::Function(Vec::new(), Box::new(Type::Void))
                }
                _ => self.unknown_member(ty, name, span),
            },
            Type::Named(marker, _) if marker == "::math" => {
                match math_signature(name) {
                    Some(_) => math_member_type(name),
                    None => self.unknown_member(ty, name, span),
                }
            }
            Type::Named(marker, _) if marker == "::json" => match name {
                "parse" => Type::Function(vec![Type::String], Box::new(Type::Never)),
                "stringify" => {
                    Type::Function(vec![Type::String], Box::new(Type::String))
                }
                _ => self.unknown_member(ty, name, span),
            },
            _ => self.unknown_member(ty, name, span),
        }
    }

    fn unknown_member(&mut self, ty: &Type, name: &str, span: Span) -> Type {
        self.error(span, format!("type `{ty}` has no member `{name}`"));
        Type::Never
    }

    fn computed_member_type(
        &mut self,
        ty: &Type,
        index: &Expr,
        index_ty: &Type,
        span: Span,
    ) -> Type {
        match ty {
            Type::Never => Type::Never,
            Type::Array(inner) => {
                if !index_ty.is_integer() && *index_ty != Type::Never {
                    self.error(
                        span,
                        format!("array index must be an integer, found `{index_ty}`"),
                    );
                }
                (**inner).clone()
            }
            Type::Tuple(items) => match &index.kind {
                ExprKind::Literal(Literal::Int(raw)) => {
                    match raw.replace('_', "").parse::<usize>() {
                        Ok(position) if position < items.len() => items[position].clone(),
                        _ => {
                            self.error(
                                span,
                                format!("tuple index {raw} is out of range for `{ty}`"),
                            );
                            Type::Never
                        }
                    }
                }
                _ => {
                    if items.is_empty() {
                        Type::Never
                    } else {
                        Type::union(items.clone())
                    }
                }
            },
            Type::String | Type::StringView => {
                if !index_ty.is_integer() && *index_ty != Type::Never {
                    self.error(
                        span,
                        format!("string index must be an integer, found `{index_ty}`"),
                    );
                }
                Type::String
            }
            Type::Object(fields) => match &index.kind {
                ExprKind::Literal(Literal::String(key)) => {
                    match fields.iter().find(|(n, _)| n == key) {
                        Some((_, field_ty)) => field_ty.clone(),
                        None => {
                            self.error(
                                span,
                                format!("type `{ty}` has no field `{key}`"),
                            );
                            Type::Never
                        }
                    }
                }
                _ => {
                    self.error(
                        span,
                        "a fixed object shape can only be indexed with a literal key; \
                         use a `Map` for runtime keys",
                    );
                    Type::Never
                }
            },
            Type::Map(_, _) => {
                self.error(span, "a `Map` is read with `.get(key)`, not with an index");
                Type::Never
            }
            _ => {
                self.error(span, format!("type `{ty}` cannot be indexed"));
                Type::Never
            }
        }
    }

    /// The documented builtin method table. Returning `None` means the name
    /// is not a method of this type (it may still be a field).
    fn method_signature(&self, ty: &Type, name: &str) -> Option<FnSig> {
        let sig = |params: Vec<(Type, bool, bool)>, ret: Type| FnSig {
            params: params
                .into_iter()
                .map(|(ty, optional, rest)| ParamInfo {
                    name: String::new(),
                    ty,
                    optional,
                    rest,
                })
                .collect(),
            ret,
        };
        let req = |ty: Type| (ty, false, false);
        let opt = |ty: Type| (ty, true, false);
        match ty {
            Type::String | Type::StringView => match name {
                "charAt" => Some(sig(vec![req(Type::Int64)], Type::String)),
                "at" => Some(sig(
                    vec![req(Type::Int64)],
                    Type::nullable(Type::String),
                )),
                "includes" | "startsWith" | "endsWith" => {
                    Some(sig(vec![req(Type::String)], Type::Bool))
                }
                "indexOf" => Some(sig(vec![req(Type::String)], Type::Int64)),
                "slice" => Some(sig(
                    vec![opt(Type::Int64), opt(Type::Int64)],
                    Type::StringView,
                )),
                "split" => Some(sig(
                    vec![req(Type::String)],
                    Type::Array(Box::new(Type::String)),
                )),
                "replace" => Some(sig(
                    vec![req(Type::String), req(Type::String)],
                    Type::String,
                )),
                "toLowerCase" | "toUpperCase" | "trim" => {
                    Some(sig(Vec::new(), Type::String))
                }
                "toString" => Some(sig(Vec::new(), Type::String)),
                _ => None,
            },
            Type::Array(inner) => {
                let elem = (**inner).clone();
                match name {
                    "push" => Some(sig(vec![req(elem)], Type::Void)),
                    "pop" => Some(sig(Vec::new(), Type::nullable(elem))),
                    "at" => Some(sig(
                        vec![req(Type::Int64)],
                        Type::nullable(elem),
                    )),
                    "slice" => Some(sig(
                        vec![opt(Type::Int64), opt(Type::Int64)],
                        Type::Array(Box::new(elem)),
                    )),
                    "indexOf" => Some(sig(vec![req(elem)], Type::Int64)),
                    "includes" => Some(sig(vec![req(elem)], Type::Bool)),
                    "join" => Some(sig(vec![opt(Type::String)], Type::String)),
                    _ => None,
                }
            }
            Type::Map(key, value) => {
                let (key, value) = ((**key).clone(), (**value).clone());
                match name {
                    "get" => Some(sig(vec![req(key)], Type::nullable(value))),
                    "set" => Some(sig(
                        vec![req(key.clone()), req(value.clone())],
                        Type::Map(Box::new(key), Box::new(value)),
                    )),
                    "has" => Some(sig(vec![req(key)], Type::Bool)),
                    "delete" => Some(sig(vec![req(key)], Type::Bool)),
                    "clear" => Some(sig(Vec::new(), Type::Void)),
                    _ => None,
                }
            }
            Type::Set(inner) => {
                let elem = (**inner).clone();
                match name {
                    "add" => Some(sig(
                        vec![req(elem.clone())],
                        Type::Set(Box::new(elem)),
                    )),
                    "has" => Some(sig(vec![req(elem)], Type::Bool)),
                    "delete" => Some(sig(vec![req(elem)], Type::Bool)),
                    "clear" => Some(sig(Vec::new(), Type::Void)),
                    _ => None,
                }
            }
            ty if ty.is_primitive() => match name {
                "toString" => Some(sig(Vec::new(), Type::String)),
                _ => None,
            },
            _ => None,
        }
    }
}

fn binary_operator_text(operator: BinaryOperator) -> &'static str {
    use BinaryOperator::*;
    match operator {
        Add => "+",
        Subtract => "-",
        Multiply => "*",
        Divide => "/",
        Remainder => "%",
        Exponent => "**",
        StrictEqual => "===",
        StrictNotEqual => "!==",
        LessThan => "<",
        LessThanOrEqual => "<=",
        GreaterThan => ">",
        GreaterThanOrEqual => ">=",
        BitAnd => "&",
        BitOr => "|",
        BitXor => "^",
        ShiftLeft => "<<",
        ShiftRight => ">>",
        UnsignedShiftRight => ">>>",
        InstanceOf => "instanceof",
        In => "in",
    }
}

fn compound_binary(operator: AssignmentOperator) -> BinaryOperator {
    use AssignmentOperator::*;
    match operator {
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
        // Handled before this helper is reached.
        Assign | LogicalAndAssign | LogicalOrAssign | NullishAssign => BinaryOperator::Add,
    }
}

fn key_span(key: &ObjectKey) -> Span {
    match key {
        ObjectKey::Identifier(_, span)
        | ObjectKey::String(_, span)
        | ObjectKey::Number(_, span) => *span,
        ObjectKey::Computed(expr) => expr.span,
    }
}

fn expr_has_optional_chain(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Member { object, optional, .. } => {
            *optional || expr_has_optional_chain(object)
        }
        ExprKind::Call { callee, optional, .. } => {
            *optional || expr_has_optional_chain(callee)
        }
        _ => false,
    }
}

/// `Math` method arities: (min args, max args). All arguments are numeric
/// and every method returns `float64`.
fn math_signature(name: &str) -> Option<(usize, Option<usize>)> {
    match name {
        "floor" | "ceil" | "round" | "abs" | "sqrt" | "trunc" | "sign" => {
            Some((1, Some(1)))
        }
        "pow" => Some((2, Some(2))),
        "random" => Some((0, Some(0))),
        "max" | "min" => Some((1, None)),
        "PI" | "E" => None,
        _ => None,
    }
}

fn math_member_type(name: &str) -> Type {
    match name {
        "random" => Type::Function(Vec::new(), Box::new(Type::Float64)),
        "pow" | "max" | "min" => Type::Function(
            vec![Type::Float64, Type::Float64],
            Box::new(Type::Float64),
        ),
        _ => Type::Function(vec![Type::Float64], Box::new(Type::Float64)),
    }
}

// ======================================================================
// Calls and construction
// ======================================================================

impl Checker {
    fn check_call(
        &mut self,
        callee: &Expr,
        type_args: &[TypeExpr],
        arguments: &[CallArgument],
        optional: bool,
        span: Span,
    ) -> Type {
        // Builtin receivers: console / Math / JSON.
        if let ExprKind::Member { object, property: MemberProperty::Identifier(name), .. } =
            &callee.kind
        {
            if let ExprKind::Identifier(object_ident) = &object.kind {
                if object_ident.name == "console" && self.is_builtin_named("console", "::console") {
                    return self.check_console_call(&name.name, arguments, span);
                }
                if object_ident.name == "Math" && self.is_builtin_named("Math", "::math") {
                    return self.check_math_call(&name.name, arguments, span);
                }
                if object_ident.name == "JSON" && self.is_builtin_named("JSON", "::json") {
                    return self.check_json_call(&name.name, type_args, arguments, span);
                }
            }
        }
        // `Error("message")` builds the builtin Error value.
        if let ExprKind::Identifier(ident) = &callee.kind {
            if ident.name == "Error"
                && matches!(self.lookup("Error"), Some(symbol) if symbol.kind == SymbolKind::Builtin)
            {
                self.check_expr(callee);
                if arguments.len() > 1 {
                    self.error(span, "`Error` takes at most one message argument");
                }
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expr) => {
                            let ty = self.check_expr(expr);
                            if ty != Type::String
                                && ty != Type::StringView
                                && ty != Type::Never
                            {
                                self.error(
                                    expr.span,
                                    format!("`Error` message must be a string, found `{ty}`"),
                                );
                            }
                        }
                        CallArgument::Spread(expr) => {
                            self.check_expr(expr);
                            self.error(expr.span, "spread is not allowed here");
                        }
                    }
                }
                return Type::Error;
            }
        }
        if !type_args.is_empty() {
            self.error(
                span,
                "generic call type arguments are only resolved for builtins such as \
                 `JSON.parse<T>` in this phase; generic functions arrive in Phase 6",
            );
            for arg in type_args {
                self.resolve_type(arg);
            }
        }

        // A declared function is validated against its full signature,
        // which (unlike `Type::Function`) knows optional/default/rest
        // parameters.
        if let ExprKind::Identifier(ident) = &callee.kind {
            if let Some(sig) = self
                .lookup(&ident.name)
                .and_then(|symbol| symbol.fn_sig.clone())
            {
                self.check_expr(callee);
                if optional {
                    self.error(
                        span,
                        format!(
                            "optional call (`?.()`) requires a nullable function, \
                             found `{}`",
                            sig.as_type()
                        ),
                    );
                }
                self.validate_arguments(&sig, arguments, span);
                return sig.ret.clone();
            }
        }

        // Direct method call: use the receiver-specific signature so that
        // generic containers (Array/Map/Set) check their arguments exactly.
        if let ExprKind::Member { object, property: MemberProperty::Identifier(name), optional: member_optional } =
            &callee.kind
        {
            let object_ty = self.check_expr(object);
            let (effective, wrap) =
                self.unwrap_chain(&object_ty, *member_optional, object, callee.span);
            if effective == Type::Never {
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                return Type::Never;
            }
            if let Some(sig) = self.method_signature(&effective, &name.name) {
                self.expr_types.insert(callee.span.start, sig.as_type());
                self.validate_arguments(&sig, arguments, span);
                return if wrap { Type::nullable(sig.ret.clone()) } else { sig.ret.clone() };
            }
            let member_ty = self.member_field_type(&effective, &name.name, callee.span);
            self.expr_types.insert(callee.span.start, member_ty.clone());
            return self.call_function_type(&member_ty, arguments, optional, callee, span, wrap);
        }

        let callee_ty = self.check_expr(callee);
        let (effective, wrap) = match &callee_ty {
            Type::Nullable(inner) => {
                if optional || expr_has_optional_chain(callee) {
                    ((**inner).clone(), true)
                } else {
                    self.error(
                        span,
                        format!(
                            "this function has type `{callee_ty}` and may be null; \
                             use `?.()` or narrow it first"
                        ),
                    );
                    ((**inner).clone(), false)
                }
            }
            _ => {
                if optional && callee_ty != Type::Never {
                    self.error(
                        span,
                        format!(
                            "optional call (`?.()`) requires a nullable function, found `{callee_ty}`"
                        ),
                    );
                }
                (callee_ty.clone(), false)
            }
        };
        self.call_function_type(&effective, arguments, optional, callee, span, wrap)
    }

    fn call_function_type(
        &mut self,
        callee_ty: &Type,
        arguments: &[CallArgument],
        _optional: bool,
        callee: &Expr,
        span: Span,
        wrap: bool,
    ) -> Type {
        match FnSig::from_type(callee_ty) {
            Some(sig) => {
                self.validate_arguments(&sig, arguments, span);
                if wrap {
                    Type::nullable(sig.ret.clone())
                } else {
                    sig.ret.clone()
                }
            }
            None => {
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                if *callee_ty != Type::Never {
                    self.error(
                        callee.span,
                        format!("type `{callee_ty}` is not callable"),
                    );
                }
                Type::Never
            }
        }
    }

    fn check_argument_plain(&mut self, argument: &CallArgument) {
        match argument {
            CallArgument::Expression(expr) | CallArgument::Spread(expr) => {
                self.check_expr(expr);
            }
        }
    }

    /// Argument assignability for calls: like `is_assignable`, plus a
    /// read-only string view may be passed where an owned string is read.
    fn arg_assignable(&self, actual: &Type, expected: &Type) -> bool {
        self.is_assignable(actual, expected)
            || (*expected == Type::String && *actual == Type::StringView)
    }

    fn validate_arguments(
        &mut self,
        sig: &FnSig,
        arguments: &[CallArgument],
        span: Span,
    ) {
        let rest_index = sig.params.iter().position(|param| param.rest);
        let required = sig
            .params
            .iter()
            .take_while(|param| !param.optional && !param.rest)
            .count();
        let plain_count = arguments
            .iter()
            .filter(|arg| matches!(arg, CallArgument::Expression(_)))
            .count();
        if plain_count < required {
            self.error(
                span,
                format!(
                    "too few arguments: expected at least {required}, found {plain_count}"
                ),
            );
        }
        if rest_index.is_none() && plain_count > sig.params.len() {
            self.error(
                span,
                format!(
                    "too many arguments: expected at most {}, found {plain_count}",
                    sig.params.len()
                ),
            );
        }
        for (index, argument) in arguments.iter().enumerate() {
            let expected = match rest_index {
                Some(rest) if index >= rest => match &sig.params[rest].ty {
                    Type::Array(inner) => Some((**inner).clone()),
                    other => Some(other.clone()),
                },
                _ => sig.params.get(index).map(|param| param.ty.clone()),
            };
            match argument {
                CallArgument::Expression(expr) => match &expected {
                    Some(expected) => {
                        let actual = self.check_expr_expected(expr, expected);
                        if actual != Type::Never && !self.arg_assignable(&actual, expected) {
                            self.error(
                                expr.span,
                                format!("argument: expected `{expected}`, found `{actual}`"),
                            );
                        }
                    }
                    None => {
                        self.check_expr(expr);
                    }
                },
                CallArgument::Spread(expr) => {
                    let spread_ty = self.check_expr(expr);
                    match (rest_index, &expected) {
                        (Some(_), Some(elem)) => {
                            let wanted = Type::Array(Box::new(elem.clone()));
                            if spread_ty != Type::Never
                                && !self.is_assignable(&spread_ty, &wanted)
                            {
                                self.error(
                                    expr.span,
                                    format!(
                                        "spread argument: expected `{wanted}`, found `{spread_ty}`"
                                    ),
                                );
                            }
                        }
                        _ => {
                            self.error(
                                expr.span,
                                "spread call arguments are only supported for rest \
                                 parameters in this phase",
                            );
                        }
                    }
                }
            }
        }
    }

    fn check_console_call(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        if !matches!(method, "log" | "error" | "warn") {
            self.error(span, format!("`console` has no method `{method}`"));
        }
        // `console.log` is a variadic print builtin: it accepts any number
        // of already-typed values. That is a builtin signature, not an
        // `any` type — every argument is still fully checked on its own.
        for argument in arguments {
            self.check_argument_plain(argument);
        }
        Type::Void
    }

    fn check_math_call(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        let Some((min, max)) = math_signature(method) else {
            self.error(span, format!("`Math` has no function `{method}`"));
            for argument in arguments {
                self.check_argument_plain(argument);
            }
            return Type::Never;
        };
        if arguments.len() < min || max.map(|max| arguments.len() > max).unwrap_or(false) {
            self.error(
                span,
                format!("`Math.{method}` called with the wrong number of arguments"),
            );
        }
        for argument in arguments {
            match argument {
                CallArgument::Expression(expr) => {
                    let ty = self.check_expr(expr);
                    if !ty.is_numeric() && ty != Type::Never {
                        self.error(
                            expr.span,
                            format!("`Math.{method}` expects numbers, found `{ty}`"),
                        );
                    }
                }
                CallArgument::Spread(expr) => {
                    self.check_expr(expr);
                    self.error(expr.span, "spread is not allowed here");
                }
            }
        }
        Type::Float64
    }

    fn check_json_call(
        &mut self,
        method: &str,
        type_args: &[TypeExpr],
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        match method {
            "parse" => {
                // No untyped intake: the result type must be named, and the
                // JSON is validated against it at runtime (Phase 7).
                let result = match type_args {
                    [only] => self.resolve_type(only),
                    _ => {
                        self.error(
                            span,
                            "`JSON.parse` requires an explicit result type, for example \
                             `JSON.parse<User>(text)`; ErisScript has no untyped intake",
                        );
                        Type::Never
                    }
                };
                if arguments.len() != 1 {
                    self.error(span, "`JSON.parse` takes exactly one argument");
                }
                for argument in arguments {
                    match argument {
                        CallArgument::Expression(expr) => {
                            let ty = self.check_expr(expr);
                            if !ty.is_stringy() && ty != Type::Never {
                                self.error(
                                    expr.span,
                                    format!("`JSON.parse` expects a string, found `{ty}`"),
                                );
                            }
                        }
                        CallArgument::Spread(expr) => {
                            self.check_expr(expr);
                        }
                    }
                }
                result
            }
            "stringify" => {
                if !type_args.is_empty() {
                    self.error(span, "`JSON.stringify` does not take type arguments");
                }
                if arguments.len() != 1 {
                    self.error(span, "`JSON.stringify` takes exactly one argument");
                }
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                Type::String
            }
            _ => {
                self.error(span, format!("`JSON` has no function `{method}`"));
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                Type::Never
            }
        }
    }

    fn check_new(
        &mut self,
        callee: &Expr,
        type_args: &[TypeExpr],
        arguments: Option<&[CallArgument]>,
        span: Span,
    ) -> Type {
        let args: &[CallArgument] = arguments.unwrap_or(&[]);
        if let ExprKind::Identifier(ident) = &callee.kind {
            match ident.name.as_str() {
                "Map" | "Set" | "Array" => {
                    let resolved: Vec<Type> =
                        type_args.iter().map(|arg| self.resolve_type(arg)).collect();
                    let constructed = match ident.name.as_str() {
                        "Map" if resolved.len() == 2 => Some(Type::Map(
                            Box::new(resolved[0].clone()),
                            Box::new(resolved[1].clone()),
                        )),
                        "Set" if resolved.len() == 1 => {
                            Some(Type::Set(Box::new(resolved[0].clone())))
                        }
                        "Array" if resolved.len() == 1 => {
                            Some(Type::Array(Box::new(resolved[0].clone())))
                        }
                        _ => None,
                    };
                    match constructed {
                        Some(ty) => {
                            self.expr_types.insert(callee.span.start, ty.clone());
                            if args.len() > 1 {
                                self.error(
                                    span,
                                    format!(
                                        "`new {}` takes at most one iterable argument",
                                        ident.name
                                    ),
                                );
                            }
                            for argument in args {
                                self.check_argument_plain(argument);
                            }
                            return ty;
                        }
                        None => {
                            self.error(
                                span,
                                format!("`new {}` called with the wrong type arguments", ident.name),
                            );
                            return Type::Never;
                        }
                    }
                }
                "Error" => {
                    self.check_expr(callee);
                    if args.len() > 1 {
                        self.error(span, "`new Error` takes at most one message argument");
                    }
                    for argument in args {
                        self.check_argument_plain(argument);
                    }
                    return Type::Error;
                }
                _ => {}
            }
            // A capitalised unknown name is a user class whose declaration
            // arrives in Phase 6; keep it as a nominal type for now.
            if self.lookup(&ident.name).is_none()
                && ident.name.chars().next().map(|c| c.is_uppercase()).unwrap_or(false)
            {
                let resolved: Vec<Type> =
                    type_args.iter().map(|arg| self.resolve_type(arg)).collect();
                let ty = Type::Named(ident.name.clone(), resolved);
                self.expr_types.insert(callee.span.start, ty.clone());
                for argument in args {
                    self.check_argument_plain(argument);
                }
                return ty;
            }
        }
        let callee_ty = self.check_expr(callee);
        for argument in args {
            self.check_argument_plain(argument);
        }
        if callee_ty != Type::Never {
            self.error(
                span,
                format!(
                    "`{callee_ty}` cannot be constructed with `new` yet; class \
                     constructors arrive in Phase 6"
                ),
            );
        }
        Type::Never
    }
}

// ======================================================================
// Tests
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(source: &str) -> Vec<TypeError> {
        let program = eris_parser::parse(source)
            .unwrap_or_else(|e| panic!("parse failed for {source:?}: {e:?}"));
        check(&program)
    }

    fn assert_ok(source: &str) {
        let errs = errors(source);
        assert!(
            errs.is_empty(),
            "expected no errors for {source:?}, got: {}",
            errs.iter().map(|e| e.message.clone()).collect::<Vec<_>>().join(" | ")
        );
    }

    fn assert_err(source: &str, needle: &str) {
        let errs = errors(source);
        assert!(
            errs.iter().any(|e| e.message.contains(needle)),
            "expected an error containing {needle:?} for {source:?}, got: {}",
            errs.iter().map(|e| e.message.clone()).collect::<Vec<_>>().join(" | ")
        );
    }

    // ---------------- valid programs ----------------

    #[test]
    fn typed_fizzbuzz() {
        assert_ok(
            r#"
            function label(n: int): string {
              if (n % 15 === 0) { return "FizzBuzz"; }
              if (n % 3 === 0) { return "Fizz"; }
              if (n % 5 === 0) { return "Buzz"; }
              return n.toString();
            }
            for (let i: int = 1; i <= 15; i++) {
              console.log(label(i));
            }
            "#,
        );
    }

    #[test]
    fn two_name_types_are_the_same_type() {
        assert_ok(
            r#"
            let a: number = 1.5;
            let b: float64 = a;
            let hp: int = 100;
            let hp2: int64 = hp;
            function heal(amount: int64): int { return amount; }
            const healed: int = heal(hp);
            let f: float = 2.5;
            let f2: number = f;
            let byte1: byte = 255;
            let byte2: uint8 = byte1;
            let small: int32 = 5;
            let text: str = "view";
            let text2: stringview = text;
            "#,
        );
    }

    #[test]
    fn numeric_semantics_types() {
        // int / int stays int (Rust/C), int mixed with float promotes.
        assert_ok(
            r#"
            const q: int = 7 / 2;
            const r: int = 7 % 2;
            const f: float64 = 7.0 / 2;
            const m: float64 = 7 / 2.0;
            const e: int = 2 ** 10;
            const bits: int = (1 << 4) | 3;
            "#,
        );
    }

    #[test]
    fn inference_arrays_and_objects() {
        assert_ok(
            r#"
            const nums = [1, 2, 3];
            const first: int = nums[0];
            const user = { name: "Sofia", score: 100 };
            user.score += 10;
            const score: int = user.score;
            const mixed = [1, 2.5];
            const firstF: float64 = mixed[0];
            const names: string[] = ["a", "b"];
            names.push("c");
            const popped = names.pop();
            if (popped !== null) { const s: string = popped; }
            const at = names.at(0);
            const len: int = names.length;
            "#,
        );
    }

    #[test]
    fn narrowing_with_not_null() {
        assert_ok(
            r#"
            function size(s: string?): int {
              if (s !== null) { return s.length; }
              return 0;
            }
            "#,
        );
    }

    #[test]
    fn narrowing_after_early_return() {
        assert_ok(
            r#"
            function size(s: string?): int {
              if (s === null) { return 0; }
              return s.length;
            }
            function assign(x: int?): int {
              x = 5;
              return x;
            }
            "#,
        );
    }

    #[test]
    fn narrowing_through_logical_operators() {
        assert_ok(
            r#"
            function f(s: string?, flag: bool): int {
              if (s !== null && flag) { return s.length; }
              if (s === null || flag) { return 0; }
              return s.length;
            }
            "#,
        );
    }

    #[test]
    fn nullable_operators_used_correctly() {
        assert_ok(
            r#"
            function f(s: string?): int {
              const len = s?.length;
              if (len !== null) { return len; }
              return s?.length ?? 0;
            }
            function g(port: int?): int {
              let p = port;
              p ??= 3000;
              return p;
            }
            let x: int? = null;
            x ??= 42;
            const y: int? = x;
            "#,
        );
    }

    #[test]
    fn optional_call_on_nullable_function() {
        assert_ok(
            r#"
            function run(f: (() => int)?): int? { return f?.(); }
            function run2(f: (() => int)?): int {
              if (f !== null) { return f(); }
              return 0;
            }
            "#,
        );
    }

    #[test]
    fn defaults_and_optional_params() {
        assert_ok(
            r#"
            function greet(name: string = "world", punct?: string): string {
              return "hi " + name;
            }
            const a = greet();
            const b = greet("Sofia");
            const c = greet("Sofia", "!");
            function def(x = 41): int { return x + 1; }
            const d: int = def();
            "#,
        );
    }

    #[test]
    fn rest_parameters() {
        assert_ok(
            r#"
            function sum(first: int, ...rest: int[]): int {
              let total = first;
              for (const v of rest) { total += v; }
              return total;
            }
            const s: int = sum(1, 2, 3);
            "#,
        );
    }

    #[test]
    fn contextual_param_types_from_annotation() {
        assert_ok(
            r#"
            const add: (a: int, b: int) => int = (a, b) => a + b;
            const total: int = add(1, 2);
            "#,
        );
    }

    #[test]
    fn return_type_inference() {
        assert_ok(
            r#"
            function add(a: int, b: int) { return a + b; }
            const total: int = add(1, 2);
            function maybe(flag: bool) {
              if (flag) { return 1; }
              return null;
            }
            const v = maybe(true);
            if (v !== null) { const n: int = v; }
            "#,
        );
    }

    #[test]
    fn map_and_set_methods() {
        assert_ok(
            r#"
            const scores = new Map<string, int>();
            scores.set("Sofia", 100);
            const found = scores.get("Sofia");
            if (found !== null) { const v: int = found; }
            const has: bool = scores.has("Sofia");
            const count: int = scores.size;
            const tags = new Set<string>();
            tags.add("a");
            const t: bool = tags.has("a");
            const literal: Map<string, int> = { "a": 1 };
            const lv = literal.get("a");
            "#,
        );
    }

    #[test]
    fn builtins_math_parse_and_json() {
        assert_ok(
            r#"
            const x = Math.floor(1.5);
            const y: number = x;
            const r: number = Math.random();
            const big: number = Math.max(1, 2.5, 3);
            const n = parseInt("42");
            if (n !== null) { const m: int = n; }
            const f = parseFloat("1.5");
            if (f !== null) { const g: float64 = f; }
            const user = JSON.parse<{ name: string, score: int }>("{}");
            const nm: string = user.name;
            const text: string = JSON.stringify(user);
            console.log("anything", 1, true, user);
            "#,
        );
    }

    #[test]
    fn try_catch_and_throw() {
        assert_ok(
            r#"
            function mayFail(flag: bool): void {
              if (flag) { throw new Error("boom"); }
            }
            try {
              mayFail(true);
            } catch (e) {
              console.log(e.message);
            } finally {
              console.log("done");
            }
            throw "a plain string is wrapped in an Error";
            "#,
        );
    }

    #[test]
    fn loops_for_of_and_for_in() {
        assert_ok(
            r#"
            const xs = [1, 2, 3];
            let total = 0;
            for (const v of xs) { total += v; }
            for (const k in { a: 1 }) { console.log(k); }
            let i = 0;
            while (i < 3) { i++; }
            do { i--; } while (i > 0);
            const checkTotal: int = total;
            "#,
        );
    }

    #[test]
    fn shadowing_in_nested_scopes() {
        assert_ok(
            r#"
            const x = 1;
            { const x = "inner"; console.log(x); }
            const y: int = x;
            function outer(): int {
              const z = 5;
              { const z = 6; console.log(z); }
              return z;
            }
            "#,
        );
    }

    #[test]
    fn strings_templates_and_methods() {
        assert_ok(
            r#"
            const name = "Sofia";
            const msg = `hello ${name}: ${name.length}`;
            const upper: string = name.toUpperCase();
            const parts = name.split("f");
            const first: string = parts[0];
            const has: bool = name.includes("fi");
            const view: str = name.slice(0, 2);
            const cat: string = "n=" + 42;
            "#,
        );
    }

    #[test]
    fn conditional_and_logical_expressions() {
        assert_ok(
            r#"
            function sign(n: int): string { return n > 0 ? "pos" : "non-pos"; }
            const b: bool = true && false || true;
            const t = true ? 1 : 2.5;
            const tf: float64 = t;
            "#,
        );
    }

    #[test]
    fn annotated_empty_containers_and_object_annotation() {
        assert_ok(
            r#"
            const xs: int[] = [];
            xs.push(1);
            const point: { x: int, y: int } = { x: 1, y: 2 };
            const sum: int = point.x + point.y;
            "#,
        );
    }

    #[test]
    fn expr_types_are_recorded() {
        let source = "const x = 1 + 2;";
        let program = eris_parser::parse(source).unwrap();
        let output = check_with_output(&program);
        assert!(output.errors.is_empty(), "{:?}", output.errors);
        // `1 + 2` starts at byte offset 10.
        assert_eq!(output.expr_types.get(&10), Some(&Type::Int64));
    }

    // ---------------- rule violations ----------------

    #[test]
    fn any_and_unknown_are_rejected() {
        assert_err("let x: any = 1;", "`any` does not exist in ErisScript");
        assert_err("let x: unknown = 1;", "`unknown` does not exist in ErisScript");
    }

    #[test]
    fn unannotated_parameter_is_an_inference_error() {
        assert_err(
            "function f(x) { return 1; }",
            "no `any` fallback",
        );
        assert_err(
            "const f = (x) => x + 1;",
            "no `any` fallback",
        );
    }

    #[test]
    fn empty_literals_need_annotations() {
        assert_err("const xs = [];", "empty array literal");
        assert_err("const o = {};", "empty object literal");
        assert_err(
            "let x;",
            "neither an initializer nor a type annotation",
        );
        assert_err("let x = null;", "from `null` alone");
    }

    #[test]
    fn null_does_not_fit_non_nullable() {
        assert_err("let x: int = null;", "expected `int64`, found `null`");
        assert_err(
            "function f(): int { return null; }",
            "return value",
        );
    }

    #[test]
    fn nullable_member_access_requires_narrowing() {
        assert_err(
            "function f(s: string?): int { return s.length; }",
            "may be null",
        );
    }

    #[test]
    fn optional_operators_reject_non_nullable() {
        assert_err(
            "const s = \"abc\"; const n = s?.length;",
            "optional chaining (`?.`) requires a nullable",
        );
        assert_err(
            "const s = \"abc\"; const t = s ?? \"x\";",
            "`??` requires a nullable",
        );
        assert_err(
            "let s = \"abc\"; s ??= \"x\";",
            "`??=` requires a nullable",
        );
        assert_err(
            "function g(): int { return 1; } const v = g?.();",
            "optional call",
        );
    }

    #[test]
    fn conditions_must_be_bool() {
        assert_err("if (1) { }", "must be `bool`");
        assert_err("const x = \"s\"; if (x) { }", "must be `bool`");
        assert_err("while (\"x\") { }", "must be `bool`");
        assert_err("const b = 1 && true;", "must be `bool`");
        assert_err("const b = !1;", "must be `bool`");
    }

    #[test]
    fn const_cannot_be_reassigned() {
        assert_err("const x = 1; x = 2;", "cannot assign to `const x`");
        assert_err("const x = 1; x += 2;", "cannot assign to `const x`");
        assert_err("const x = 1; x++;", "cannot assign to `const x`");
    }

    #[test]
    fn type_mismatches_are_errors() {
        assert_err("let x: int = \"hello\";", "expected `int64`, found `string`");
        assert_err(
            "function f(): int { return \"x\"; }",
            "return value: expected `int64`, found `string`",
        );
        assert_err(
            "const user = { name: \"a\", score: 1 }; user.score = \"x\";",
            "expected `int64`, found `string`",
        );
        assert_err(
            "let n = 1; n += \"a\";",
            "compound assignment",
        );
    }

    #[test]
    fn unknown_names_are_errors() {
        assert_err("const y = missing + 1;", "unknown name `missing`");
        assert_err("doSomething(1);", "unknown name `doSomething`");
        assert_err(
            "const user = { name: \"a\" }; const v = user.age;",
            "has no field `age`",
        );
    }

    #[test]
    fn call_arity_and_argument_types() {
        let def = "function add(a: int, b: int): int { return a + b; } ";
        assert_err(&format!("{def} const t = add(\"x\", 2);"), "argument: expected `int64`, found `string`");
        assert_err(&format!("{def} const t = add(1);"), "too few arguments");
        assert_err(&format!("{def} const t = add(1, 2, 3);"), "too many arguments");
        assert_err(
            "const xs = [1, 2]; xs.push(\"a\");",
            "argument: expected `int64`, found `string`",
        );
        assert_err(
            "const n = Math.floor(\"x\");",
            "`Math.floor` expects numbers",
        );
    }

    #[test]
    fn mixed_array_literal_is_an_error() {
        assert_err("const xs = [1, \"a\"];", "must all have one type");
        assert_err("const xs = [true, 1];", "must all have one type");
    }

    #[test]
    fn map_get_result_is_nullable() {
        assert_err(
            "const m = new Map<string, int>(); const v: int = m.get(\"a\");",
            "found `int64?`",
        );
    }

    #[test]
    fn control_flow_placement_rules() {
        assert_err("return 1;", "outside of a function");
        assert_err("break;", "outside of a loop");
        assert_err("continue;", "outside of a loop");
        assert_err(
            "function f(): int { const x = 1; }",
            "may finish without returning",
        );
        assert_err(
            "function f(flag: bool) { if (flag) { return 1; } return \"x\"; }",
            "return statements must agree",
        );
    }

    #[test]
    fn declarations_rules() {
        assert_err("let x = 1; let x = 2;", "duplicate declaration of `x`");
        assert_err(
            "function f(a: int, a: int): int { return a; }",
            "duplicate parameter `a`",
        );
        assert_err("const y = x; const x = 1;", "unknown name `x`");
        assert_err(
            "let x: int; const y = x;",
            "used before it is assigned",
        );
        assert_err("const x: int;", "`const x` requires an initializer");
    }

    #[test]
    fn throw_requires_error_or_string() {
        assert_err("throw 42;", "`throw` requires an `Error`");
        assert_err(
            "try { throw new Error(\"x\"); } catch (e) { const n: int = e.message; }",
            "expected `int64`, found `string`",
        );
    }

    #[test]
    fn assignment_target_rules() {
        assert_err("let s = \"a\"; s++;", "`++`/`--` require a numeric operand");
        assert_err(
            "function f(): int { return 1; } f() = 2;",
            "invalid assignment target",
        );
        assert_err("const xs = [1]; xs.length = 3;", "read-only");
        assert_err(
            "const xs = [1]; xs.push = 3;",
            "cannot assign to a method",
        );
    }

    #[test]
    fn comparisons_must_be_comparable() {
        assert_err("const b = 1 === \"a\";", "can never be equal");
        assert_err("const b = \"a\" < 1;", "cannot order");
    }

    #[test]
    fn json_parse_requires_a_result_type() {
        assert_err(
            "const v = JSON.parse(\"{}\");",
            "requires an explicit result type",
        );
    }

    #[test]
    fn undefined_does_not_exist() {
        assert_err("const v = undefined;", "`undefined` does not exist");
    }

    #[test]
    fn object_shape_is_fixed() {
        assert_err(
            "const p: { x: int } = { x: 1, y: 2 };",
            "not part of the expected type",
        );
        assert_err(
            "const p: { x: int, y: int } = { x: 1 };",
            "missing field `y`",
        );
        assert_err(
            "const o = { a: 1, a: 2 };",
            "duplicate object field `a`",
        );
    }
}
