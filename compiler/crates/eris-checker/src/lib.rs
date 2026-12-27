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
//! Phase 6 adds:
//! - class and interface declarations: fields, methods, constructors,
//!   statics, single inheritance with `super(...)`/`super.method(...)`,
//!   and `this`. Interface conformance is STRUCTURAL: a class or object
//!   shape conforms to an interface when it has every field with an
//!   assignable type and every method with equal parameter types and an
//!   assignable return type; `implements` clauses are verified against
//!   the same rule, and any conforming value may be used where the
//!   interface is expected;
//! - generic functions and classes: type arguments are taken from the
//!   explicit list or inferred by unifying parameter types with
//!   argument types; instantiations are recorded in
//!   `CheckOutput::generic_calls` for codegen's monomorphisation.
//!   Generic methods and generic function *values* are not supported;
//! - discriminated-union narrowing: comparing a member access
//!   (`event.kind`) against a string/bool literal narrows the root
//!   variable in `if` branches and `switch` cases, via the literal
//!   types `StrLit`/`BoolLit` that annotations can declare;
//! - destructuring patterns in declarations, parameters, catch clauses
//!   and loop heads; `switch` statements; type aliases (expanded at
//!   resolve time with substitution);
//! - field definite assignment: a non-nullable field without an
//!   initializer must be assigned on every straight-line path through
//!   the constructor (both branches of an `if`/`else`, the `finally`
//!   of a `try`); nullable fields may be left null. Method return
//!   types are inferred like functions', with unannotated methods
//!   checked before the constructor and annotated methods so calls
//!   between methods work in any declaration order;
//! - statics are accessed through the class name only: using one
//!   through `this` or an instance is an error naming the fix;
//! - a `stringview` is assignable to `string` (codegen materialises
//!   a copy); the read-only `length`/`size` guard applies to the
//!   builtin containers/strings, not to user fields of those names;
//! - spread call arguments make arity dynamic (no static too-few /
//!   too-many errors when a spread is present).
//!
//! Higher-order methods (post-Phase 6):
//! - `Array<T>`: `map`, `filter`, `forEach`, `find` (returns `T?`),
//!   `findIndex`, `some`, `every`, `reduce` and `sort` (with and
//!   without a comparator). Callback parameter types come from the
//!   element type — never `any`; a callback may declare fewer
//!   parameters than the method supplies (value, index, ...), and
//!   extra declared parameters must have defaults. `reduce`'s
//!   accumulator type is inferred from the initial value's type (or
//!   is the element type for the no-initial form), and `map`'s
//!   result element type is the callback's return type. Predicate
//!   callbacks must return exactly `bool`;
//! - `Map<K, V>.forEach` (value, key) and `Set<T>.forEach` (value,
//!   value), following JS; `String.replaceAll`.
//!
//! Deferred:
//! - definite-assignment merging across branches *for variables and
//!   narrowing* (field definite assignment above is implemented),
//!   async/`Promise` return wrapping (Phase 8), a separate array-view
//!   type for `slice` (it returns `Array<T>` here), and narrowing of
//!   member paths such as `this.currentChannel` (bind a local first,
//!   as in SPEC's own examples).

use eris_lexer::Span;
use eris_parser::{
    ArrayElement, ArrowBody, AssignmentOperator, BinaryOperator, CallArgument, CatchClause,
    ClassMember, Expr, ExprKind, ForEachHead, ForEachKind, ForInit, Function, Ident,
    InterfaceMember, Literal, LogicalOperator, MemberProperty, ObjectKey, ObjectProperty, Param,
    Pattern, PatternElem, PatternProp, Program, Stmt, StmtKind, SwitchCase, TypeExpr, TypeExprKind,
    UnaryOperator, VariableDeclaration, VariableKind,
};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct TypeError {
    pub message: String,
    pub span: Span,
    /// Stable diagnostic code (SPEC §7.5), e.g. "E3001".
    pub code: &'static str,
    /// Named arguments for the catalog template of `code`.
    pub args: Vec<(String, String)>,
    pub help: Option<String>,
    pub note: Option<String>,
}

impl TypeError {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        TypeError {
            message: message.into(),
            span,
            code: "E3000",
            args: Vec::new(),
            help: None,
            note: None,
        }
    }

    pub fn coded(code: &'static str, args: Vec<(String, String)>, span: Span) -> Self {
        let message = eris_lexer::diag::message_for(code, &args, "en")
            .unwrap_or_else(|| code.to_string());
        TypeError { message, span, code, args, help: None, note: None }
    }
}

/// One value of a finite discriminant type, for switch exhaustiveness
/// (gap A-4): a string-literal tag, a boolean, or `null`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FiniteCase {
    Str(String),
    Bool(bool),
    Null,
}

impl FiniteCase {
    fn describe(&self) -> String {
        match self {
            FiniteCase::Str(value) => format!("\"{value}\""),
            FiniteCase::Bool(value) => value.to_string(),
            FiniteCase::Null => "null".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckOutput {
    pub errors: Vec<TypeError>,
    /// Static type of every checked expression, keyed by the expression
    /// span's byte-offset start. Later codegen phases consume this instead
    /// of re-deriving expression types.
    pub expr_types: HashMap<usize, Type>,
    /// Generic call instantiations, keyed by the call expression's span
    /// start: (the generic function's declaration span start, the
    /// inferred or explicit type arguments in parameter order). Codegen
    /// monomorphises exactly these instantiations.
    pub generic_calls: HashMap<usize, (usize, Vec<Type>)>,
    /// Phase 9: C functions imported through `c:` headers, keyed by
    /// the declaration's merged name (`c$<header>$<name>`): the C
    /// symbol to call and whether it is variadic. Filled from the
    /// declarations the checker validated; consumed by MIR lowering.
    pub c_functions: HashMap<String, CFnInfo>,
    /// Phase 9: value types (`struct` declarations and imported
    /// C structs), keyed by merged name: their fields in declaration
    /// order with resolved types. Consumed by MIR lowering/codegen
    /// for layout and type resolution.
    pub value_types: HashMap<String, Vec<(String, Type)>>,
}

/// Phase 9: how one imported C function binds at the C ABI boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct CFnInfo {
    /// The symbol the C linker sees (the C function's own name).
    pub symbol: String,
    /// A C variadic (`...`) function: trailing arguments are passed
    /// with C default argument promotions.
    pub variadic: bool,
}

/// Phase 9: C-function facts the CLI learns from libclang that the
/// generated binding source cannot express (currently just
/// variadicity), keyed by merged declaration name. The CLI registers
/// entries while linking `c:` modules, before checking runs.
static C_FN_REGISTRY: std::sync::Mutex<Option<HashMap<String, bool>>> =
    std::sync::Mutex::new(None);

/// Register one imported C function's variadicity under its merged
/// name. Called by the CLI's module linker for `c:` modules.
pub fn register_c_function(merged_name: &str, variadic: bool) {
    let mut registry = C_FN_REGISTRY.lock().unwrap();
    registry
        .get_or_insert_with(HashMap::new)
        .insert(merged_name.to_string(), variadic);
}

fn c_function_variadic(merged_name: &str) -> bool {
    C_FN_REGISTRY
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|registry| registry.get(merged_name).copied())
        .unwrap_or(false)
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
    /// A user/named type: a declared class or interface, or a nominal
    /// placeholder for a name with no visible declaration (for example
    /// `Promise<T>`, whose wrapping is Phase 8's business).
    Named(String, Vec<Type>),
    /// A canonical union of two or more non-null types. Null is never a
    /// member; a nullable union is `Nullable(Union(...))`.
    Union(Vec<Type>),
    /// A string literal type, from a literal in a type annotation
    /// (`kind: "message"`). Assignable to `string`, and to itself only.
    StrLit(String),
    /// Phase 9: a raw C pointer, written `ptr<T>`. Carries no
    /// ownership and no reference counting; only usable inside
    /// `unsafe {}` blocks and C signatures. `ptr<void>` is the
    /// opaque pointer (any `ptr<T>` converts to and from it at the
    /// C boundary).
    Pointer(Box<Type>),
    /// Phase 9: a borrowed NUL-terminated C string (`char*` /
    /// `const char*`), written `cstr`. A raw pointer in disguise:
    /// no ownership, no length; convert to `string` explicitly
    /// through `std:c`.
    CString,
    /// Phase 9: a value type (`struct` declaration or an
    /// imported C struct): the type name plus its fields in
    /// declaration order with resolved types. Stored inline and
    /// copied by value; fields are plain data only (scalars,
    /// pointers, `cstr`, other value types) — never heap-owning.
    ValueStruct(String, Vec<(String, Type)>),
    /// A boolean literal type (`flag: true`).
    BoolLit(bool),
    /// A generic type parameter inside the declaration that introduces
    /// it. Never appears in a checked program's final types; codegen
    /// only sees it substituted away by monomorphisation.
    TypeVar(String),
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

    /// Whether a value of this type owns a heap reference (mirrors
    /// the code generator's classification): strings, arrays, maps,
    /// sets, shapes, classes, interfaces, unions, errors — and a
    /// nullable wrapping one of those.
    fn is_heap_owning(&self) -> bool {
        match self {
            Type::String
            | Type::Array(_)
            | Type::Map(..)
            | Type::Set(_)
            | Type::Tuple(_)
            | Type::Object(_)
            | Type::Named(..)
            | Type::Union(_)
            | Type::Error => true,
            Type::Nullable(inner) => inner.is_heap_owning(),
            _ => false,
        }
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
            Type::StrLit(value) => write!(f, "\"{value}\""),
            Type::BoolLit(value) => write!(f, "{value}"),
            Type::TypeVar(name) => write!(f, "{name}"),
            Type::Pointer(inner) => write!(f, "ptr<{inner}>"),
            Type::CString => write!(f, "cstr"),
            Type::ValueStruct(name, _) => write!(f, "{name}"),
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
    CheckOutput {
        errors: checker.errors,
        expr_types: checker.expr_types,
        generic_calls: checker.generic_calls,
        c_functions: checker.c_functions,
        value_types: checker.value_types_out,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct FnSig {
    params: Vec<ParamInfo>,
    ret: Type,
    /// Generic type parameter names (empty for ordinary functions).
    type_params: Vec<String>,
    /// Phase 8: an async function's `ret` is the *unwrapped* value
    /// type; callers see `Promise<ret>` (see `call_ret`).
    is_async: bool,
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
                type_params: Vec::new(),
                is_async: false,
            }),
            _ => None,
        }
    }

    fn as_type(&self) -> Type {
        Type::Function(
            self.params.iter().map(|param| param.ty.clone()).collect(),
            Box::new(self.call_ret()),
        )
    }

    /// The type a caller receives: async functions wrap their return
    /// value in a `Promise`.
    fn call_ret(&self) -> Type {
        if self.is_async {
            Type::Named("Promise".to_string(), vec![self.ret.clone()])
        } else {
            self.ret.clone()
        }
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
    /// For function declarations: the declaration's span start, so a
    /// generic call can name the definition codegen must instantiate.
    decl_span: Option<usize>,
}

#[derive(Debug, Default)]
struct Scope {
    symbols: HashMap<String, Symbol>,
}

/// One instance field of a class (inherited fields included, parents
/// first — the same order codegen lays out).
#[derive(Debug, Clone, PartialEq)]
struct ClassFieldInfo {
    name: String,
    ty: Type,
    optional: bool,
    has_init: bool,
}

/// A declared interface, with inherited members merged in. Member
/// types are written with the interface's own type parameters as
/// `Type::TypeVar`s; substitute when the interface is instantiated.
#[derive(Debug, Clone)]
struct InterfaceInfo {
    type_params: Vec<String>,
    /// (name, type, optional) — includes inherited fields.
    fields: Vec<(String, Type, bool)>,
    /// Includes inherited methods.
    methods: HashMap<String, FnSig>,
}

/// A declared class, with inherited members merged in (substituted
/// with the `extends` type arguments). Member types use the class's
/// own type parameters as `Type::TypeVar`s.
#[derive(Debug, Clone)]
struct ClassInfo {
    type_params: Vec<String>,
    /// Instance fields, parents first, then own fields in declaration
    /// order.
    fields: Vec<ClassFieldInfo>,
    /// All methods (inherited included): name -> (declaring class,
    /// the declaring class's type arguments in terms of this class,
    /// signature).
    methods: HashMap<String, (String, Vec<Type>, FnSig)>,
    statics: HashMap<String, FnSig>,
    static_fields: Vec<(String, Type)>,
    /// The effective constructor signature: the declared constructor,
    /// or the parent's for a derived class without one, or empty.
    ctor: FnSig,
    has_explicit_ctor: bool,
    /// The resolved `extends` type (`Named(parent, args)`), if any.
    extends: Option<Type>,
    /// Interfaces named in the `implements` clause (resolved).
    implements: Vec<Type>,
}

#[derive(Debug, Clone)]
struct AliasInfo {
    type_params: Vec<String>,
    target: TypeExpr,
}

/// Phase 9: a declared value type (`struct` or imported C
/// struct). Unlike classes there is no inheritance: the field list
/// is exactly the declaration's own fields.
#[derive(Debug, Clone)]
struct ValueInfo {
    /// Instance fields in declaration order: (name, type, has_init).
    fields: Vec<(String, Type, bool)>,
    /// Instance methods by name.
    methods: HashMap<String, FnSig>,
    /// Static methods by name.
    statics: HashMap<String, FnSig>,
    /// Static fields: (name, type).
    static_fields: Vec<(String, Type)>,
}

/// Phase 9: which boundary a `declare function` binds to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NativeKind {
    /// A bundled std module's internal binding (runtime symbol).
    Std,
    /// An imported C function (C ABI, `c:` header import).
    C,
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
    generic_calls: HashMap<usize, (usize, Vec<Type>)>,
    scopes: Vec<Scope>,
    narrowed: HashMap<u32, Type>,
    next_id: u32,
    function_stack: Vec<FunctionCtx>,
    /// Phase 8: whether each enclosing function (innermost last) is
    /// async; `await` binds to the innermost entry, and the module
    /// top level (empty stack) counts as an async context.
    async_stack: Vec<bool>,
    decl_contexts: Vec<DeclContext>,
    loop_depth: usize,
    break_depth: usize,
    quiet: usize,
    // Phase 6 declaration registries.
    class_decls: HashMap<String, eris_parser::ClassDecl>,
    interface_decls: HashMap<String, eris_parser::InterfaceDecl>,
    // Phase 9 declaration registries.
    /// `struct` declarations (and imported C structs, which are
    /// generated as structes), by merged name.
    value_decls: HashMap<String, eris_parser::ClassDecl>,
    /// Built value-type infos (fields/methods/statics), by name.
    value_infos: HashMap<String, ValueInfo>,
    /// Value types whose info is currently being built (recursion
    /// detection: a value type cannot contain itself by value).
    value_building: HashSet<String>,
    /// Depth of enclosing `unsafe {}` blocks; raw-pointer
    /// operations and C calls require depth > 0.
    unsafe_depth: usize,
    /// The kind of each `declare function` by name (std-internal or
    /// imported C), recorded at pre-registration so call sites can
    /// apply the right rules regardless of declaration order.
    fn_native_kinds: HashMap<String, NativeKind>,
    /// Imported C functions validated by this run (see CheckOutput).
    c_functions: HashMap<String, CFnInfo>,
    /// Value types validated by this run (see CheckOutput).
    value_types_out: HashMap<String, Vec<(String, Type)>>,
    classes: HashMap<String, ClassInfo>,
    interfaces: HashMap<String, InterfaceInfo>,
    aliases: HashMap<String, AliasInfo>,
    /// Names whose info is currently being built (inheritance cycles).
    building: HashSet<String>,
    /// Stack of in-scope generic type parameter name sets.
    type_var_scopes: Vec<HashSet<String>>,
    /// Stack of type-variable substitutions (alias expansion).
    subst_stack: Vec<HashMap<String, Type>>,
    /// Aliases currently being expanded (cycle detection).
    alias_expanding: HashSet<String>,
    /// `this` types of enclosing class members, innermost last.
    this_stack: Vec<Type>,
    /// Set by class-member checking just before `check_function` runs:
    /// the `this` type to push for that function's body.
    pending_this: Option<Type>,
    /// (source, target) display pairs whose conformance is already
    /// being decided, so recursive interface types terminate.
    conforming: std::cell::RefCell<HashSet<(String, String)>>,
}

impl Checker {
    fn new() -> Checker {
        Checker {
            errors: Vec::new(),
            expr_types: HashMap::new(),
            generic_calls: HashMap::new(),
            scopes: Vec::new(),
            narrowed: HashMap::new(),
            next_id: 1,
            function_stack: Vec::new(),
            async_stack: Vec::new(),
            decl_contexts: Vec::new(),
            loop_depth: 0,
            break_depth: 0,
            quiet: 0,
            class_decls: HashMap::new(),
            interface_decls: HashMap::new(),
            value_decls: HashMap::new(),
            value_infos: HashMap::new(),
            value_building: HashSet::new(),
            unsafe_depth: 0,
            fn_native_kinds: HashMap::new(),
            c_functions: HashMap::new(),
            value_types_out: HashMap::new(),
            classes: HashMap::new(),
            interfaces: HashMap::new(),
            aliases: HashMap::new(),
            building: HashSet::new(),
            type_var_scopes: Vec::new(),
            subst_stack: Vec::new(),
            alias_expanding: HashSet::new(),
            this_stack: Vec::new(),
            pending_this: None,
            conforming: std::cell::RefCell::new(HashSet::new()),
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        if self.quiet == 0 {
            self.errors.push(TypeError::new(message, span));
        }
    }

    /// Push an error whose text comes from the diagnostic catalog
    /// (SPEC §7.5): `code` + named `args` render the English message
    /// here and any other language at report time.
    fn error_coded(&mut self, span: Span, code: &'static str, args: Vec<(String, String)>) {
        if self.quiet == 0 {
            self.errors.push(TypeError::coded(code, args, span));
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
        let symbol =
            Symbol { id: self.new_id(), ty, kind, assigned, fn_sig: None, decl_span: None };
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
        self.insert_builtin("String", Type::Named("::string".to_string(), Vec::new()));
        self.insert_builtin("JSON", Type::Named("::json".to_string(), Vec::new()));
        self.insert_builtin("Promise", Type::Named("::promise".to_string(), Vec::new()));
        self.insert_builtin(
            "atomic",
            Type::Function(
                vec![Type::Function(
                    Vec::new(),
                    Box::new(Type::TypeVar("T".to_string())),
                )],
                Box::new(Type::TypeVar("T".to_string())),
            ),
        );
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
            TypeExprKind::Literal(literal) => match literal {
                Literal::String(value) => Type::StrLit(value.clone()),
                Literal::Bool(value) => Type::BoolLit(*value),
                Literal::Int(raw) => {
                    let _ = raw;
                    self.error(
                        ty.span,
                        "numeric literal types are not supported; use a numeric type",
                    );
                    Type::Never
                }
                Literal::Float(_) | Literal::Null => {
                    self.error(ty.span, "this literal cannot be used as a type");
                    Type::Never
                }
            },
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
            "Promise" => {
                let args = self.resolve_args(name, args, 1, span);
                Type::Named(
                    "Promise".to_string(),
                    vec![args.into_iter().next().unwrap_or(Type::Never)],
                )
            }
            "Channel" if !self.class_decls.contains_key("Channel")
                && !self.interface_decls.contains_key("Channel") =>
            {
                let args = self.resolve_args(name, args, 1, span);
                Type::Named(
                    "Channel".to_string(),
                    vec![args.into_iter().next().unwrap_or(Type::Never)],
                )
            }
            "Error" => {
                if !args.is_empty() {
                    self.error(span, "`Error` does not take type arguments");
                }
                Type::Error
            }
            // Phase 9: raw C pointer type. The pointee may be any
            // type (`ptr<void>` is the opaque pointer); the value is
            // only usable inside `unsafe {}` and C signatures.
            "ptr" => {
                let args = self.resolve_args(name, args, 1, span);
                Type::Pointer(Box::new(args.into_iter().next().unwrap_or(Type::Never)))
            }
            // Phase 9: borrowed NUL-terminated C string type.
            "cstr" => {
                if !args.is_empty() {
                    self.error(span, "`cstr` does not take type arguments");
                }
                Type::CString
            }
            _ => {
                // A type variable currently being substituted (alias
                // expansion) resolves to the substituted type.
                if let Some(mapped) = self
                    .subst_stack
                    .iter()
                    .rev()
                    .find_map(|map| map.get(name).cloned())
                {
                    if !args.is_empty() {
                        self.error(span, format!("type parameter `{name}` takes no type arguments"));
                    }
                    return mapped;
                }
                // An in-scope generic type parameter.
                if args.is_empty() && self.is_type_var(name) {
                    return Type::TypeVar(name.to_string());
                }
                // A type alias expands to its target with substitution.
                if let Some(alias) = self.aliases.get(name).cloned() {
                    let resolved_args: Vec<Type> =
                        args.iter().map(|arg| self.resolve_type(arg)).collect();
                    if resolved_args.len() != alias.type_params.len() {
                        self.error(
                            span,
                            format!(
                                "type alias `{name}` expects {} type argument(s), found {}",
                                alias.type_params.len(),
                                resolved_args.len()
                            ),
                        );
                        return Type::Never;
                    }
                    if !self.alias_expanding.insert(name.to_string()) {
                        self.error(span, format!("circular type alias `{name}`"));
                        return Type::Never;
                    }
                    let map = Self::type_arg_map(&alias.type_params, &resolved_args);
                    self.subst_stack.push(map);
                    let expanded = self.resolve_type(&alias.target);
                    self.subst_stack.pop();
                    self.alias_expanding.remove(name);
                    return expanded;
                }
                // A declared value type (Phase 9): nominal, no type
                // arguments; the type carries its resolved fields.
                if self.value_decls.contains_key(name) {
                    if !args.is_empty() {
                        self.error(
                            span,
                            format!("value type `{name}` does not take type arguments"),
                        );
                    }
                    if let Some(ty) = self.value_type(name) {
                        return ty;
                    }
                }
                // A declared class or interface: a nominal type whose
                // type arguments are checked against the declaration.
                if self.class_decls.contains_key(name) || self.interface_decls.contains_key(name) {
                    let expected = if self.building.contains(name) {
                        // The declaration is currently being built —
                        // a self-referential use (a field of the
                        // class's own type, a mutually recursive pair,
                        // ...). Read the arity from the declaration
                        // instead of forcing the build.
                        self.class_decls
                            .get(name)
                            .map(|decl| decl.type_params.len())
                            .or_else(|| {
                                self.interface_decls.get(name).map(|decl| decl.type_params.len())
                            })
                            .unwrap_or(0)
                    } else if let Some(info) = self.class_info(name) {
                        info.type_params.len()
                    } else if let Some(info) = self.interface_info(name) {
                        info.type_params.len()
                    } else {
                        0
                    };
                    if args.len() != expected {
                        self.error(
                            span,
                            format!(
                                "`{name}` expects {expected} type argument(s), found {}",
                                args.len()
                            ),
                        );
                    }
                    let args: Vec<Type> =
                        args.iter().map(|arg| self.resolve_type(arg)).collect();
                    return Type::Named(name.to_string(), args);
                }
                // An undeclared name stays a nominal placeholder (for
                // example `Promise<T>`); it is compared by name and
                // arguments and cannot be constructed or inspected.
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
    // Phase 6: declarations, substitution, conformance
    // ------------------------------------------------------------------

    fn push_type_vars(&mut self, names: &[String]) {
        self.type_var_scopes.push(names.iter().cloned().collect());
    }

    fn pop_type_vars(&mut self) {
        self.type_var_scopes.pop();
    }

    fn is_type_var(&self, name: &str) -> bool {
        self.type_var_scopes.iter().rev().any(|scope| scope.contains(name))
    }

    /// Substitute type variables throughout a type.
    fn subst_type(ty: &Type, map: &HashMap<String, Type>) -> Type {
        match ty {
            Type::TypeVar(name) => map.get(name).cloned().unwrap_or_else(|| ty.clone()),
            Type::Array(inner) => Type::Array(Box::new(Self::subst_type(inner, map))),
            Type::Map(key, value) => Type::Map(
                Box::new(Self::subst_type(key, map)),
                Box::new(Self::subst_type(value, map)),
            ),
            Type::Set(inner) => Type::Set(Box::new(Self::subst_type(inner, map))),
            Type::Tuple(items) => {
                Type::Tuple(items.iter().map(|item| Self::subst_type(item, map)).collect())
            }
            Type::Function(params, ret) => Type::Function(
                params.iter().map(|param| Self::subst_type(param, map)).collect(),
                Box::new(Self::subst_type(ret, map)),
            ),
            Type::Nullable(inner) => Type::nullable(Self::subst_type(inner, map)),
            Type::Object(fields) => Type::object(
                fields
                    .iter()
                    .map(|(name, ty)| (name.clone(), Self::subst_type(ty, map)))
                    .collect(),
            ),
            Type::Named(name, args) => Type::Named(
                name.clone(),
                args.iter().map(|arg| Self::subst_type(arg, map)).collect(),
            ),
            Type::Union(members) => {
                Type::union(members.iter().map(|m| Self::subst_type(m, map)).collect())
            }
            Type::Pointer(inner) => Type::Pointer(Box::new(Self::subst_type(inner, map))),
            Type::ValueStruct(name, fields) => Type::ValueStruct(
                name.clone(),
                fields
                    .iter()
                    .map(|(field_name, ty)| (field_name.clone(), Self::subst_type(ty, map)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn subst_sig(sig: &FnSig, map: &HashMap<String, Type>) -> FnSig {
        FnSig {
            params: sig
                .params
                .iter()
                .map(|param| ParamInfo {
                    name: param.name.clone(),
                    ty: Self::subst_type(&param.ty, map),
                    optional: param.optional,
                    rest: param.rest,
                })
                .collect(),
            ret: Self::subst_type(&sig.ret, map),
            type_params: sig.type_params.clone(),
            is_async: sig.is_async,
        }
    }

    fn type_arg_map(params: &[String], args: &[Type]) -> HashMap<String, Type> {
        params.iter().cloned().zip(args.iter().cloned()).collect()
    }

    /// Collect the type declarations of a block so their names resolve
    /// regardless of declaration order within the block.
    fn register_declarations(&mut self, statements: &[Stmt]) {
        for stmt in statements {
            match &stmt.kind {
                StmtKind::ClassDeclaration(class) => {
                    let name = class.name.name.clone();
                    if self.class_decls.contains_key(&name)
                        || self.interface_decls.contains_key(&name)
                        || self.value_decls.contains_key(&name)
                    {
                        self.error(
                            class.name.span,
                            format!("duplicate type declaration of `{name}`"),
                        );
                        continue;
                    }
                    if class.is_value {
                        self.value_decls.insert(name, class.clone());
                    } else {
                        self.class_decls.insert(name, class.clone());
                    }
                }
                StmtKind::InterfaceDeclaration(interface) => {
                    let name = interface.name.name.clone();
                    if self.class_decls.contains_key(&name)
                        || self.interface_decls.contains_key(&name)
                        || self.value_decls.contains_key(&name)
                    {
                        self.error(
                            interface.name.span,
                            format!("duplicate type declaration of `{name}`"),
                        );
                        continue;
                    }
                    self.interface_decls.insert(name, interface.clone());
                }
                StmtKind::TypeAliasDeclaration(alias) => {
                    let name = alias.name.name.clone();
                    if self.aliases.contains_key(&name) {
                        self.error(
                            alias.name.span,
                            format!("duplicate type alias `{name}`"),
                        );
                        continue;
                    }
                    self.aliases.insert(
                        name,
                        AliasInfo {
                            type_params: alias
                                .type_params
                                .iter()
                                .map(|ident| ident.name.clone())
                                .collect(),
                            target: alias.target.clone(),
                        },
                    );
                }
                _ => {}
            }
        }
    }

    fn class_info(&mut self, name: &str) -> Option<ClassInfo> {
        if let Some(info) = self.classes.get(name) {
            return Some(info.clone());
        }
        let decl = self.class_decls.get(name)?.clone();
        if !self.building.insert(name.to_string()) {
            self.error(decl.name.span, format!("circular class inheritance involving `{name}`"));
            return None;
        }
        let info = self.build_class(&decl);
        self.building.remove(name);
        self.classes.insert(name.to_string(), info.clone());
        Some(info)
    }

    fn interface_info(&mut self, name: &str) -> Option<InterfaceInfo> {
        if let Some(info) = self.interfaces.get(name) {
            return Some(info.clone());
        }
        let decl = self.interface_decls.get(name)?.clone();
        if !self.building.insert(name.to_string()) {
            self.error(
                decl.name.span,
                format!("circular interface inheritance involving `{name}`"),
            );
            return None;
        }
        let info = self.build_interface(&decl);
        self.building.remove(name);
        self.interfaces.insert(name.to_string(), info.clone());
        Some(info)
    }

    /// Phase 9: the info of a value type (`struct` or imported
    /// C struct). Building resolves the field types; a value type
    /// that (transitively) contains itself by value is an error —
    /// its size would be infinite, exactly as in C.
    fn value_info(&mut self, name: &str) -> Option<ValueInfo> {
        if let Some(info) = self.value_infos.get(name) {
            return Some(info.clone());
        }
        let decl = self.value_decls.get(name)?.clone();
        if !self.value_building.insert(name.to_string()) {
            self.error(
                decl.name.span,
                format!(
                    "value type `{name}` contains itself by value, so its size \
                     would be infinite; store a `ptr<{name}>` instead"
                ),
            );
            let info = ValueInfo {
                fields: Vec::new(),
                methods: HashMap::new(),
                statics: HashMap::new(),
                static_fields: Vec::new(),
            };
            self.value_infos.insert(name.to_string(), info.clone());
            return Some(info);
        }
        let info = self.build_value(&decl);
        self.value_building.remove(name);
        self.value_types_out.insert(
            name.to_string(),
            info.fields
                .iter()
                .map(|(field_name, ty, _)| (field_name.clone(), ty.clone()))
                .collect(),
        );
        self.value_infos.insert(name.to_string(), info.clone());
        Some(info)
    }

    /// Whether a type may appear as a field of a value type: plain
    /// data only. Anything reference-counted would need copy/release
    /// logic on every by-value copy, which is exactly what value
    /// types exist to avoid; C structs agree (their fields are plain
    /// data or pointers).
    fn value_field_type_ok(&mut self, ty: &Type) -> bool {
        match ty {
            t if t.is_numeric() => true,
            Type::Bool | Type::BoolLit(_) | Type::Char32 => true,
            Type::Pointer(_) | Type::CString => true,
            Type::ValueStruct(name, _) => {
                let name = name.clone();
                self.value_info(&name).is_some()
            }
            Type::Never => true,
            _ => false,
        }
    }

    fn build_value(&mut self, decl: &eris_parser::ClassDecl) -> ValueInfo {
        let name = decl.name.name.clone();
        if decl.extends.is_some() {
            self.error(
                decl.name.span,
                format!(
                    "value type `{name}` cannot extend anything; value types \
                     have no inheritance (compose fields instead)"
                ),
            );
        }
        if !decl.implements.is_empty() {
            self.error(
                decl.name.span,
                format!("value type `{name}` cannot implement interfaces in this version"),
            );
        }
        if !decl.type_params.is_empty() {
            self.error(
                decl.name.span,
                format!(
                    "value type `{name}` cannot have type parameters in this \
                     version; declare one value type per element type"
                ),
            );
        }
        let mut fields: Vec<(String, Type, bool)> = Vec::new();
        let mut methods: HashMap<String, FnSig> = HashMap::new();
        let mut statics: HashMap<String, FnSig> = HashMap::new();
        let mut static_fields: Vec<(String, Type)> = Vec::new();
        // Pass 1: fields. The `value_building` guard is active
        // here, so a field that (transitively) contains this type
        // by value is the genuine infinite-size error.
        for member in &decl.members {
            match member {
                ClassMember::Field { name: field_name, ty, init, optional, is_static, span } => {
                    let field_ty = match ty {
                        Some(annotation) => self.resolve_type(annotation),
                        None => match init {
                            Some(init) => match &init.kind {
                                ExprKind::Literal(literal) => self.literal_type(literal),
                                _ => {
                                    self.error(
                                        *span,
                                        format!(
                                            "field `{}` of value type `{name}` needs a \
                                             type annotation",
                                            field_name.name
                                        ),
                                    );
                                    Type::Never
                                }
                            },
                            None => {
                                self.error(
                                    *span,
                                    format!(
                                        "field `{}` of value type `{name}` needs a \
                                         type annotation",
                                        field_name.name
                                    ),
                                );
                                Type::Never
                            }
                        },
                    };
                    if *optional {
                        self.error(
                            *span,
                            format!(
                                "field `{}` of value type `{name}` cannot be optional; \
                                 wrap the whole value in `T?` instead",
                                field_name.name
                            ),
                        );
                    }
                    if !self.value_field_type_ok(&field_ty) {
                        self.error(
                            *span,
                            format!(
                                "field `{}` of value type `{name}` has type \
                                 `{field_ty}`, which is reference-counted or \
                                 managed; value type fields must be plain data \
                                 (numbers, bool, char32, ptr<T>, cstr, or other \
                                 value types)",
                                field_name.name
                            ),
                        );
                    }
                    if fields.iter().any(|(n, _, _)| n == &field_name.name)
                        || static_fields.iter().any(|(n, _)| n == &field_name.name)
                    {
                        self.error(
                            *span,
                            format!("duplicate field `{}` in value type `{name}`", field_name.name),
                        );
                    }
                    if *is_static {
                        static_fields.push((field_name.name.clone(), field_ty));
                    } else {
                        fields.push((field_name.name.clone(), field_ty, init.is_some()));
                    }
                }
                ClassMember::Method { .. } => {}
            }
        }
        // Publish the field layout before resolving method
        // signatures: a method may take or return this very type
        // (`add(o: Vec3): Vec3`), which is fine — only by-value
        // FIELDS are containment.
        self.value_types_out.insert(
            name.clone(),
            fields
                .iter()
                .map(|(field_name, ty, _)| (field_name.clone(), ty.clone()))
                .collect(),
        );
        self.value_infos.insert(
            name.clone(),
            ValueInfo {
                fields: fields.clone(),
                methods: HashMap::new(),
                statics: HashMap::new(),
                static_fields: static_fields.clone(),
            },
        );
        // Pass 2: method signatures.
        for member in &decl.members {
            match member {
                ClassMember::Field { .. } => {}
                ClassMember::Method { function, is_static } => {
                    let method_name = function
                        .name
                        .as_ref()
                        .map(|n| n.name.clone())
                        .unwrap_or_default();
                    if method_name == "constructor" {
                        self.error(
                            function.span,
                            format!(
                                "value type `{name}` cannot declare a constructor; \
                                 build values with an object literal or a static \
                                 factory method"
                            ),
                        );
                        continue;
                    }
                    if function.is_async {
                        self.error(
                            function.span,
                            format!(
                                "method `{method_name}` of value type `{name}` cannot \
                                 be async in this version"
                            ),
                        );
                    }
                    let sig = self.method_sig(function);
                    if *is_static {
                        statics.insert(method_name, sig);
                    } else {
                        methods.insert(method_name, sig);
                    }
                }
            }
        }
        ValueInfo { fields, methods, statics, static_fields }
    }

    /// The `Type` of a value type by name (fields resolved).
    fn value_type(&mut self, name: &str) -> Option<Type> {
        let info = self.value_info(name)?;
        Some(Type::ValueStruct(
            name.to_string(),
            info.fields
                .iter()
                .map(|(field_name, ty, _)| (field_name.clone(), ty.clone()))
                .collect(),
        ))
    }

    /// A signature from a method/constructor AST: parameter and return
    /// types come from annotations (a literal default also fixes a
    /// parameter's type). Missing information becomes `Never`/`Void`
    /// here; `check_class_decl` reports the problems properly.
    fn method_sig(&mut self, function: &Function) -> FnSig {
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
                name: pattern_name(&param.pattern),
                ty,
                optional: param.optional || param.default.is_some(),
                rest: param.rest,
            });
        }
        let ret = match &function.return_type {
            Some(annotation) => self.resolve_type(annotation),
            None => Type::Void,
        };
        FnSig {
            params,
            ret,
            type_params: function.type_params.iter().map(|i| i.name.clone()).collect(),
            is_async: function.is_async,
        }
    }

    fn build_class(&mut self, decl: &eris_parser::ClassDecl) -> ClassInfo {
        let own_name = decl.name.name.clone();
        let type_params: Vec<String> =
            decl.type_params.iter().map(|ident| ident.name.clone()).collect();
        self.push_type_vars(&type_params);

        let mut fields: Vec<ClassFieldInfo> = Vec::new();
        let mut methods: HashMap<String, (String, Vec<Type>, FnSig)> = HashMap::new();
        let mut statics: HashMap<String, FnSig> = HashMap::new();
        let mut static_fields: Vec<(String, Type)> = Vec::new();
        let mut parent_ctor: Option<FnSig> = None;
        let mut extends_ty: Option<Type> = None;

        if let Some(extends_expr) = &decl.extends {
            let resolved = self.resolve_type(extends_expr);
            match &resolved {
                Type::Named(parent_name, parent_args) => {
                    let parent_name = parent_name.clone();
                    let parent_args = parent_args.clone();
                    if let Some(parent) = self.class_info(&parent_name) {
                        let map = Self::type_arg_map(&parent.type_params, &parent_args);
                        for field in &parent.fields {
                            fields.push(ClassFieldInfo {
                                name: field.name.clone(),
                                ty: Self::subst_type(&field.ty, &map),
                                optional: field.optional,
                                has_init: field.has_init,
                            });
                        }
                        for (method_name, (declaring, declaring_args, sig)) in &parent.methods {
                            methods.insert(
                                method_name.clone(),
                                (
                                    declaring.clone(),
                                    declaring_args
                                        .iter()
                                        .map(|arg| Self::subst_type(arg, &map))
                                        .collect(),
                                    Self::subst_sig(sig, &map),
                                ),
                            );
                        }
                        for (method_name, sig) in &parent.statics {
                            statics.insert(method_name.clone(), Self::subst_sig(sig, &map));
                        }
                        for (field_name, field_ty) in &parent.static_fields {
                            static_fields
                                .push((field_name.clone(), Self::subst_type(field_ty, &map)));
                        }
                        parent_ctor = Some(Self::subst_sig(&parent.ctor, &map));
                        extends_ty = Some(resolved.clone());
                    } else {
                        self.error(
                            extends_expr.span,
                            format!("`{parent_name}` is not a declared class"),
                        );
                    }
                }
                Type::Never => {}
                other => {
                    self.error(
                        extends_expr.span,
                        format!("a class can only extend another class, found `{other}`"),
                    );
                }
            }
        }

        let mut ctor: Option<FnSig> = None;
        for member in &decl.members {
            match member {
                ClassMember::Field { name, ty, init, optional, is_static, .. } => {
                    let field_ty = match ty {
                        Some(annotation) => self.resolve_type(annotation),
                        None => match init {
                            Some(init) => match &init.kind {
                                ExprKind::Literal(literal) => self.literal_type(literal),
                                _ => Type::Never,
                            },
                            None => Type::Never,
                        },
                    };
                    let field_ty = if *optional {
                        Type::nullable(field_ty)
                    } else {
                        field_ty
                    };
                    if *is_static {
                        static_fields.push((name.name.clone(), field_ty));
                    } else {
                        fields.push(ClassFieldInfo {
                            name: name.name.clone(),
                            ty: field_ty,
                            optional: *optional,
                            has_init: init.is_some(),
                        });
                    }
                }
                ClassMember::Method { function, is_static } => {
                    let sig = self.method_sig(function);
                    let method_name = function
                        .name
                        .as_ref()
                        .map(|ident| ident.name.clone())
                        .unwrap_or_default();
                    if method_name == "constructor" {
                        if *is_static {
                            self.error(function.span, "a constructor cannot be `static`");
                        }
                        ctor = Some(sig);
                    } else if *is_static {
                        statics.insert(method_name, sig);
                    } else {
                        methods.insert(
                            method_name,
                            (
                                own_name.clone(),
                                type_params
                                    .iter()
                                    .map(|name| Type::TypeVar(name.clone()))
                                    .collect(),
                                sig,
                            ),
                        );
                    }
                }
            }
        }

        let implements: Vec<Type> = decl
            .implements
            .iter()
            .map(|ty| self.resolve_type(ty))
            .collect();
        self.pop_type_vars();

        let has_explicit_ctor = ctor.is_some();
        let ctor = ctor.or(parent_ctor).unwrap_or(FnSig {
            params: Vec::new(),
            ret: Type::Void,
            type_params: Vec::new(),
            is_async: false,
        });
        ClassInfo {
            type_params,
            fields,
            methods,
            statics,
            static_fields,
            ctor,
            has_explicit_ctor,
            extends: extends_ty,
            implements,
        }
    }

    fn build_interface(&mut self, decl: &eris_parser::InterfaceDecl) -> InterfaceInfo {
        let type_params: Vec<String> =
            decl.type_params.iter().map(|ident| ident.name.clone()).collect();
        self.push_type_vars(&type_params);
        let mut fields: Vec<(String, Type, bool)> = Vec::new();
        let mut methods: HashMap<String, FnSig> = HashMap::new();
        for extends_expr in &decl.extends {
            let resolved = self.resolve_type(extends_expr);
            if let Type::Named(parent_name, parent_args) = &resolved {
                let parent_name = parent_name.clone();
                let parent_args = parent_args.clone();
                if let Some(parent) = self.interface_info(&parent_name) {
                    let map = Self::type_arg_map(&parent.type_params, &parent_args);
                    for (name, ty, optional) in &parent.fields {
                        fields.push((name.clone(), Self::subst_type(ty, &map), *optional));
                    }
                    for (name, sig) in &parent.methods {
                        methods.insert(name.clone(), Self::subst_sig(sig, &map));
                    }
                } else {
                    self.error(
                        extends_expr.span,
                        format!("`{parent_name}` is not a declared interface"),
                    );
                }
            } else if resolved != Type::Never {
                self.error(
                    extends_expr.span,
                    format!("an interface can only extend interfaces, found `{resolved}`"),
                );
            }
        }
        for member in &decl.members {
            match member {
                InterfaceMember::Field { name, ty, optional, .. } => {
                    let mut field_ty = self.resolve_type(ty);
                    if *optional {
                        field_ty = Type::nullable(field_ty);
                    }
                    fields.push((name.clone(), field_ty, *optional));
                }
                InterfaceMember::Method { name, params, return_type, .. } => {
                    let mut infos = Vec::new();
                    for param in params {
                        let mut ty = match &param.ty {
                            Some(annotation) => self.resolve_type(annotation),
                            None => Type::Never,
                        };
                        if param.optional {
                            ty = Type::nullable(ty);
                        }
                        infos.push(ParamInfo {
                            name: pattern_name(&param.pattern),
                            ty,
                            optional: param.optional || param.default.is_some(),
                            rest: param.rest,
                        });
                    }
                    let ret = match return_type {
                        Some(annotation) => self.resolve_type(annotation),
                        None => Type::Void,
                    };
                    methods.insert(
                        name.name.clone(),
                        FnSig { params: infos, ret, type_params: Vec::new(), is_async: false },
                    );
                }
            }
        }
        self.pop_type_vars();
        InterfaceInfo { type_params, fields, methods }
    }

    /// The fields of a value type as (name, type) pairs, if it has a
    /// fixed shape: object literals, class instances, interfaces, and
    /// the builtin `Error`.
    fn shape_fields(&mut self, ty: &Type) -> Option<Vec<(String, Type)>> {
        match ty {
            Type::Object(fields) => Some(fields.clone()),
            Type::Error => Some(vec![
                ("message".to_string(), Type::String),
                ("stack".to_string(), Type::String),
            ]),
            Type::Named(name, args) => {
                if let Some(info) = self.class_info(name) {
                    let map = Self::type_arg_map(&info.type_params, args);
                    return Some(
                        info.fields
                            .iter()
                            .map(|field| {
                                (field.name.clone(), Self::subst_type(&field.ty, &map))
                            })
                            .collect(),
                    );
                }
                if let Some(info) = self.interface_info(name) {
                    let map = Self::type_arg_map(&info.type_params, args);
                    return Some(
                        info.fields
                            .iter()
                            .map(|(name, ty, _)| (name.clone(), Self::subst_type(ty, &map)))
                            .collect(),
                    );
                }
                None
            }
            _ => None,
        }
    }

    /// The method signature of a value type (class or interface),
    /// substituted with the type's arguments.
    fn named_method(&mut self, ty: &Type, name: &str) -> Option<FnSig> {
        if let Type::Named(type_name, args) = ty {
            if let Some(info) = self.class_info(type_name) {
                if let Some((_, _, sig)) = info.methods.get(name) {
                    let map = Self::type_arg_map(&info.type_params, args);
                    return Some(Self::subst_sig(sig, &map));
                }
                return None;
            }
            if let Some(info) = self.interface_info(type_name) {
                if let Some(sig) = info.methods.get(name) {
                    let map = Self::type_arg_map(&info.type_params, args);
                    return Some(Self::subst_sig(sig, &map));
                }
            }
        }
        None
    }

    /// Quiet member lookup used for unions and conformance: the type of
    /// field or method `name` on `ty`, without reporting errors.
    fn try_member_type(&mut self, ty: &Type, name: &str) -> Option<Type> {
        if let Some(fields) = self.shape_fields(ty) {
            if let Some((_, field_ty)) = fields.iter().find(|(n, _)| n == name) {
                return Some(field_ty.clone());
            }
        }
        if let Some(sig) = self.named_method(ty, name) {
            return Some(sig.as_type());
        }
        if let Type::Object(fields) = ty {
            if let Some((_, field_ty)) = fields.iter().find(|(n, _)| n == name) {
                if let Type::Function(_, _) = field_ty {
                    return Some(field_ty.clone());
                }
            }
        }
        None
    }

    /// Structural conformance of a value type to an interface type:
    /// every interface field is present with an assignable type, and
    /// every interface method is present with equal parameter types and
    /// an assignable return type. `implements` clauses are checked
    /// against this, and any value may be used where an interface is
    /// expected when it conforms (structural typing).
    fn conforms(&mut self, source: &Type, target: &Type) -> bool {
        let Type::Named(iface_name, iface_args) = target else {
            return false;
        };
        let Some(info) = self.interface_info(iface_name) else {
            return false;
        };
        let key = (source.to_string(), target.to_string());
        if !self.conforming.borrow_mut().insert(key.clone()) {
            return true; // already being decided: assume conformance
        }
        let map = Self::type_arg_map(&info.type_params, iface_args);
        let mut ok = true;
        for (field_name, field_ty, optional) in &info.fields {
            let wanted = Self::subst_type(field_ty, &map);
            match self.try_member_type(source, field_name) {
                Some(actual) => {
                    if !self.is_assignable(&actual, &wanted) {
                        ok = false;
                        break;
                    }
                }
                None => {
                    if !*optional {
                        ok = false;
                        break;
                    }
                }
            }
        }
        if ok {
            for (method_name, sig) in &info.methods {
                let wanted = Self::subst_sig(sig, &map);
                match self.named_method(source, method_name) {
                    Some(actual) => {
                        let params_match = actual.params.len() == wanted.params.len()
                            && actual
                                .params
                                .iter()
                                .zip(wanted.params.iter())
                                .all(|(a, b)| a.ty == b.ty);
                        if !params_match || !self.is_assignable(&actual.ret, &wanted.ret) {
                            ok = false;
                            break;
                        }
                    }
                    None => {
                        // An object shape may provide the method as a
                        // function-typed field.
                        match self.try_member_type(source, method_name) {
                            Some(Type::Function(params, ret)) => {
                                let params_match = params.len() == wanted.params.len()
                                    && params
                                        .iter()
                                        .zip(wanted.params.iter())
                                        .all(|(a, b)| a == &b.ty);
                                if !params_match || !self.is_assignable(&ret, &wanted.ret) {
                                    ok = false;
                                    break;
                                }
                            }
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                }
            }
        }
        self.conforming.borrow_mut().remove(&key);
        ok
    }

    /// The type of class `source` viewed as its ancestor `target`
    /// (walking the `extends` chain with substitution), if it is one.
    fn class_view_as(&mut self, source: &Type, target_name: &str) -> Option<Type> {
        let Type::Named(source_name, source_args) = source else {
            return None;
        };
        let mut current = Type::Named(source_name.clone(), source_args.clone());
        for _ in 0..64 {
            let Type::Named(current_name, current_args) = &current else {
                return None;
            };
            if *current_name == *target_name {
                return Some(current.clone());
            }
            let info = self.class_info(current_name)?;
            let map = Self::type_arg_map(&info.type_params, current_args);
            match &info.extends {
                Some(extends) => {
                    current = Self::subst_type(extends, &map);
                }
                None => return None,
            }
        }
        None
    }

    /// Unify a generic parameter pattern with an actual argument type,
    /// binding type variables. Returns false on a structural mismatch.
    fn unify(&mut self, pattern: &Type, actual: &Type, subst: &mut HashMap<String, Type>) -> bool {
        match pattern {
            Type::TypeVar(name) => match subst.get(name) {
                Some(existing) => {
                    existing == actual
                        || self.is_assignable(actual, existing)
                        || self.is_assignable(existing, actual)
                }
                None => {
                    subst.insert(name.clone(), actual.clone());
                    true
                }
            },
            Type::Array(inner) => match actual {
                Type::Array(actual_inner) => self.unify(inner, actual_inner, subst),
                _ => false,
            },
            Type::Map(key, value) => match actual {
                Type::Map(actual_key, actual_value) => {
                    self.unify(key, actual_key, subst)
                        && self.unify(value, actual_value, subst)
                }
                _ => false,
            },
            Type::Set(inner) => match actual {
                Type::Set(actual_inner) => self.unify(inner, actual_inner, subst),
                _ => false,
            },
            Type::Tuple(items) => match actual {
                Type::Tuple(actual_items) if items.len() == actual_items.len() => items
                    .iter()
                    .zip(actual_items.iter())
                    .all(|(item, actual)| self.unify(item, actual, subst)),
                _ => false,
            },
            Type::Nullable(inner) => match actual {
                Type::Nullable(actual_inner) => self.unify(inner, actual_inner, subst),
                Type::Null => true,
                other => self.unify(inner, other, subst),
            },
            Type::Function(params, ret) => match actual {
                Type::Function(actual_params, actual_ret)
                    if params.len() == actual_params.len() =>
                {
                    params
                        .iter()
                        .zip(actual_params.iter())
                        .all(|(param, actual)| self.unify(param, actual, subst))
                        && self.unify(ret, actual_ret, subst)
                }
                _ => false,
            },
            Type::Named(name, args) => match actual {
                Type::Named(actual_name, actual_args)
                    if name == actual_name && args.len() == actual_args.len() =>
                {
                    args.iter()
                        .zip(actual_args.iter())
                        .all(|(arg, actual)| self.unify(arg, actual, subst))
                }
                _ => false,
            },
            Type::Object(fields) => match actual {
                Type::Object(actual_fields) => fields.iter().all(|(name, ty)| {
                    actual_fields
                        .iter()
                        .find(|(n, _)| n == name)
                        .map(|(_, actual_ty)| self.unify(ty, actual_ty, subst))
                        .unwrap_or(false)
                }),
                _ => false,
            },
            other => other == actual || self.is_assignable(actual, other),
        }
    }

    // ------------------------------------------------------------------
    // Type relations
    // ------------------------------------------------------------------

    fn is_assignable(&mut self, source: &Type, target: &Type) -> bool {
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
                let mut result = false;
                for member in members.clone() {
                    if self.is_assignable(source, &member) {
                        result = true;
                        break;
                    }
                }
                result
            }
            (Type::Union(members), _) => {
                let mut result = true;
                for member in members.clone() {
                    if !self.is_assignable(&member, target) {
                        result = false;
                        break;
                    }
                }
                result
            }
            (Type::String, Type::StringView) => true,
            // A view may be copied into an owned string (codegen
            // materialises the copy), as with `s.slice(..)` results.
            (Type::StringView, Type::String) => true,
            // Phase 9: raw pointers. `null` is a valid pointer;
            // `ptr<void>` converts to and from every pointer type
            // (the C `void*` rule — conversions only take effect
            // inside `unsafe {}`, which is where pointers are used).
            (Type::Null, Type::Pointer(_)) | (Type::Null, Type::CString) => true,
            (Type::Pointer(a), Type::Pointer(b)) => {
                a == b || **a == Type::Void || **b == Type::Void
            }
            // A `cstr` is a `char*`: interchangeable with pointers
            // to bytes and with `ptr<void>`.
            (Type::CString, Type::Pointer(inner)) => {
                matches!(&**inner, Type::UInt8 | Type::Int8 | Type::Void)
            }
            (Type::Pointer(inner), Type::CString) => {
                matches!(&**inner, Type::UInt8 | Type::Int8 | Type::Void)
            }
            // A string converts to a `cstr` by materialising a
            // NUL-terminated copy at the boundary (SPEC §6). The
            // unsafe gate for this conversion lives in
            // `require_assignable` / the C-call checker, since it is
            // a property of the context, not of the types.
            (Type::String, Type::CString)
            | (Type::StringView, Type::CString)
            | (Type::StrLit(_), Type::CString) => true,
            (Type::StrLit(_), Type::String) | (Type::StrLit(_), Type::StringView) => true,
            (Type::BoolLit(_), Type::Bool) => true,
            (Type::Object(source_fields), Type::Object(target_fields)) => {
                let source_fields = source_fields.clone();
                let target_fields = target_fields.clone();
                target_fields.iter().all(|(name, target_ty)| {
                    source_fields
                        .iter()
                        .find(|(source_name, _)| source_name == name)
                        .map(|(_, source_ty)| {
                            let source_ty = source_ty.clone();
                            self.is_assignable(&source_ty, target_ty)
                        })
                        .unwrap_or(false)
                })
            }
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
            (Type::Named(..), Type::Named(..)) => {
                let source = source.clone();
                let target = target.clone();
                let (Type::Named(source_name, _), Type::Named(target_name, _)) =
                    (&source, &target)
                else {
                    unreachable!()
                };
                if source_name == target_name {
                    // Same nominal type with different arguments:
                    // type arguments are invariant.
                    return false;
                }
                // A class value is assignable to an ancestor class
                // (with the ancestor's arguments as seen from it).
                if self.class_decls.contains_key(source_name)
                    && self.class_decls.contains_key(target_name)
                {
                    if let Some(viewed) = self.class_view_as(&source, target_name) {
                        return viewed == target;
                    }
                }
                // Anything with the right shape is assignable to an
                // interface (structural conformance).
                if self.interface_decls.contains_key(target_name) {
                    return self.conforms(&source, &target);
                }
                false
            }
            (Type::Object(..), Type::Named(..)) => {
                let source = source.clone();
                let target = target.clone();
                let Type::Named(target_name, _) = &target else { unreachable!() };
                if self.interface_decls.contains_key(target_name) {
                    return self.conforms(&source, &target);
                }
                false
            }
            (Type::Named(..), Type::Object(target_fields)) => {
                let source = source.clone();
                let target_fields = target_fields.clone();
                match self.shape_fields(&source) {
                    Some(source_fields) => target_fields.iter().all(|(name, target_ty)| {
                        source_fields
                            .iter()
                            .find(|(source_name, _)| source_name == name)
                            .map(|(_, source_ty)| {
                                let source_ty = source_ty.clone();
                                self.is_assignable(&source_ty, target_ty)
                            })
                            .unwrap_or(false)
                    }),
                    None => false,
                }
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
    fn join_types(&mut self, left: &Type, right: &Type) -> Type {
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
    fn join_array_element(&mut self, left: &Type, right: &Type) -> Option<Type> {
        let joined = self.join_types(left, right);
        match joined {
            Type::Union(_) => None,
            other => Some(other),
        }
    }

    fn comparable(&mut self, left: &Type, right: &Type) -> bool {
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
                let members = members.clone();
                let other = other.clone();
                members.iter().any(|member| self.comparable(member, &other))
            }
            (Type::StrLit(_), Type::StrLit(_)) => true,
            // Phase 9: pointers (and `cstr`) compare against each
            // other and against `null`, as in C.
            (Type::Pointer(_), Type::Pointer(_))
            | (Type::Pointer(_), Type::CString)
            | (Type::CString, Type::Pointer(_))
            | (Type::CString, Type::CString)
            | (Type::Null, Type::Pointer(_))
            | (Type::Pointer(_), Type::Null)
            | (Type::Null, Type::CString)
            | (Type::CString, Type::Null) => true,
            (Type::StrLit(_), Type::String)
            | (Type::String, Type::StrLit(_))
            | (Type::StrLit(_), Type::StringView)
            | (Type::StringView, Type::StrLit(_)) => true,
            (Type::BoolLit(_), Type::Bool) | (Type::Bool, Type::BoolLit(_)) => true,
            (Type::Named(..), Type::Named(..)) => {
                let left = left.clone();
                let right = right.clone();
                let (Type::Named(left_name, _), Type::Named(right_name, _)) = (&left, &right)
                else {
                    return false;
                };
                if left_name == right_name {
                    return true;
                }
                // Related when one is an ancestor of the other, or
                // when one conforms to the other as an interface.
                if self.class_view_as(&left, right_name).is_some()
                    || self.class_view_as(&right, left_name).is_some()
                {
                    return true;
                }
                (self.interface_decls.contains_key(right_name) && self.conforms(&left, &right))
                    || (self.interface_decls.contains_key(left_name)
                        && self.conforms(&right, &left))
            }
            _ => false,
        }
    }

    fn require_assignable(&mut self, source: &Type, target: &Type, span: Span, context: &str) {
        // Phase 9: materialising a `cstr` from a string creates a
        // raw pointer; like every raw-pointer operation it belongs
        // inside `unsafe {}`.
        if *target == Type::CString
            && matches!(source, Type::String | Type::StringView | Type::StrLit(_))
            && self.unsafe_depth == 0
        {
            self.error(
                span,
                "converting a string to `cstr` creates a raw pointer and is only \
                 allowed inside `unsafe {}`; inside safe code, keep the value a \
                 `string` and convert at the C call, or use `std:c`",
            );
            return;
        }
        if !self.is_assignable(source, target) {
            let context =
                if context.is_empty() { String::new() } else { format!("{context}: ") };
            self.error_coded(
                span,
                "E3001",
                vec![
                    ("context".to_string(), context),
                    ("expected".to_string(), target.to_string()),
                    ("found".to_string(), source.to_string()),
                ],
            );
        }
    }

    fn require_bool(&mut self, ty: &Type, span: Span, context: &str) {
        if *ty != Type::Bool && *ty != Type::Never {
            self.error_coded(
                span,
                "E3003",
                vec![
                    ("context".to_string(), context.to_string()),
                    ("found".to_string(), ty.to_string()),
                ],
            );
        }
    }
}

// ======================================================================
// Statements and functions
// ======================================================================

impl Checker {
    fn check_statements(&mut self, statements: &[Stmt]) {
        // Type declarations of this block are registered first so class,
        // interface and alias names resolve in any order.
        self.register_declarations(statements);
        // Pre-register function declarations of this block so calls do not
        // depend on declaration order (variables stay strictly sequential:
        // no hoisting for `let`/`const`).
        let mut context = DeclContext::default();
        for stmt in statements {
            if let StmtKind::FunctionDeclaration(function) = &stmt.kind {
                if let Some(name) = &function.name {
                    // Phase 9: remember which boundary each native
                    // declaration binds to, so call sites apply the
                    // right rules in any declaration order.
                    if function.is_native {
                        if name.name.starts_with("c$") {
                            self.fn_native_kinds.insert(name.name.clone(), NativeKind::C);
                        } else if name.name.starts_with("std$") {
                            self.fn_native_kinds.insert(name.name.clone(), NativeKind::Std);
                        }
                    }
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
                                stored.decl_span = Some(function.span.start);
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
        let type_params: Vec<String> =
            function.type_params.iter().map(|ident| ident.name.clone()).collect();
        if !type_params.is_empty() {
            self.push_type_vars(&type_params);
        }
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
                name: pattern_name(&param.pattern),
                ty,
                optional: param.optional || param.default.is_some(),
                rest: param.rest,
            });
        }
        let ret = match &function.return_type {
            Some(annotation) => self.resolve_type(annotation),
            None => Type::Void,
        };
        if !type_params.is_empty() {
            self.pop_type_vars();
        }
        self.quiet -= 1;
        FnSig { params, ret, type_params, is_async: function.is_async }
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
                self.break_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.break_depth -= 1;
                self.narrowed = snapshot;
            }
            StmtKind::DoWhile { body, condition } => {
                self.loop_depth += 1;
                self.break_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.break_depth -= 1;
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
                self.break_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.break_depth -= 1;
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
                    ForEachHead::Declaration { pattern, ty, .. } => {
                        let declared = match ty {
                            Some(annotation) => {
                                let annotation = self.resolve_type(annotation);
                                if item_ty != Type::Never {
                                    self.require_assignable(
                                        &item_ty,
                                        &annotation,
                                        iterable.span,
                                        "for loop variable",
                                    );
                                }
                                annotation
                            }
                            None => item_ty.clone(),
                        };
                        self.bind_pattern(
                            pattern,
                            &declared,
                            SymbolKind::Variable { mutable: true },
                            true,
                            iterable.span,
                        );
                    }
                    ForEachHead::Expression(expr) => {
                        self.lvalue_type(expr, LvaluePurpose::Assign);
                    }
                }
                self.loop_depth += 1;
                self.break_depth += 1;
                self.check_statement(body);
                self.loop_depth -= 1;
                self.break_depth -= 1;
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
                let depth = if what == "break" { self.break_depth } else { self.loop_depth };
                if depth == 0 {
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
            StmtKind::ClassDeclaration(class) => {
                if class.is_value {
                    self.check_value_class_decl(class);
                } else {
                    self.check_class_decl(class);
                }
            }
            StmtKind::Unsafe(statements) => {
                self.unsafe_depth += 1;
                self.check_block(statements);
                self.unsafe_depth -= 1;
            }
            StmtKind::InterfaceDeclaration(interface) => {
                // Building the info resolves and validates member types.
                self.interface_info(&interface.name.name);
                let mut seen: HashSet<String> = HashSet::new();
                for member in &interface.members {
                    let member_name = match member {
                        InterfaceMember::Field { name, .. } => name.clone(),
                        InterfaceMember::Method { name, .. } => name.name.clone(),
                    };
                    if !seen.insert(member_name.clone()) {
                        self.error(
                            stmt.span,
                            format!(
                                "duplicate member `{member_name}` in interface `{}`",
                                interface.name.name
                            ),
                        );
                    }
                }
            }
            StmtKind::TypeAliasDeclaration(alias) => {
                // Resolve the target once so malformed aliases are
                // reported at the declaration.
                let type_params: Vec<String> =
                    alias.type_params.iter().map(|ident| ident.name.clone()).collect();
                if !type_params.is_empty() {
                    self.push_type_vars(&type_params);
                }
                self.resolve_type(&alias.target);
                if !type_params.is_empty() {
                    self.pop_type_vars();
                }
            }
            StmtKind::Switch { discriminant, cases } => {
                let discriminant_ty = self.check_expr(discriminant);
                self.push_scope();
                let snapshot = self.narrowed.clone();
                self.break_depth += 1;
                // Tag literals of the non-default cases, for narrowing
                // the `default` case by elimination.
                let tag_tests: Vec<Literal> = cases
                    .iter()
                    .filter_map(|case| match &case.test {
                        Some(test) => match &test.kind {
                            ExprKind::Literal(literal) => Some(literal.clone()),
                            _ => None,
                        },
                        None => None,
                    })
                    .collect();
                for case in cases {
                    self.narrowed = snapshot.clone();
                    if case.test.is_none() {
                        if let ExprKind::Member { object, property, .. } = &discriminant.kind {
                            if let (ExprKind::Identifier(root), MemberProperty::Identifier(field)) =
                                (&object.kind, property)
                            {
                                for literal in &tag_tests {
                                    self.narrow_tag(root, &field.name, literal, false);
                                }
                            }
                        }
                    }
                    if let Some(test) = &case.test {
                        let test_ty = self.check_expr(test);
                        if discriminant_ty != Type::Never
                            && test_ty != Type::Never
                            && !self.comparable(&discriminant_ty, &test_ty)
                        {
                            self.error(
                                test.span,
                                format!(
                                    "case value of type `{test_ty}` can never equal the \
                                     switch discriminant of type `{discriminant_ty}`"
                                ),
                            );
                        }
                        // Tag narrowing: `switch (event.kind)` narrows
                        // `event` inside each case.
                        if let (ExprKind::Member { object, property, .. }, ExprKind::Literal(literal)) =
                            (&discriminant.kind, &test.kind)
                        {
                            if let (ExprKind::Identifier(root), MemberProperty::Identifier(field)) =
                                (&object.kind, property)
                            {
                                self.narrow_tag(root, &field.name, literal, true);
                            }
                        }
                    }
                    self.check_statements(&case.body);
                }
                self.check_switch_exhaustive(discriminant.span, &discriminant_ty, cases);
                self.break_depth -= 1;
                self.narrowed = snapshot;
                self.pop_scope();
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
            self.bind_pattern(
                param,
                &Type::Error,
                SymbolKind::Variable { mutable: true },
                true,
                handler.span,
            );
        }
        self.check_statements(&handler.body);
        self.pop_scope();
    }

    /// Bind every identifier of a destructuring pattern to the
    /// corresponding part of `ty`, reporting shape mismatches. Used for
    /// variable declarations, parameters, catch parameters and loop
    /// heads. `kind` is the symbol kind for the bound names.
    fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        ty: &Type,
        kind: SymbolKind,
        assigned: bool,
        span: Span,
    ) {
        match pattern {
            Pattern::Identifier(ident) => {
                if self.lookup_current(&ident.name).is_some() {
                    let message = if kind == SymbolKind::Parameter {
                        format!("duplicate parameter `{}`", ident.name)
                    } else {
                        format!("duplicate declaration of `{}`", ident.name)
                    };
                    self.error(ident.span, message);
                    return;
                }
                self.insert_symbol(&ident.name, ty.clone(), kind, assigned);
            }
            Pattern::Array(elements) => {
                let elem_ty: Option<Type> = match ty {
                    Type::Array(inner) => Some((**inner).clone()),
                    Type::Never => None,
                    _ => None,
                };
                let tuple_items: Option<Vec<Type>> = match ty {
                    Type::Tuple(items) => Some(items.clone()),
                    _ => None,
                };
                if elem_ty.is_none() && tuple_items.is_none() && *ty != Type::Never {
                    self.error(
                        span,
                        format!("cannot destructure `{ty}` with an array pattern"),
                    );
                }
                let mut index = 0usize;
                for element in elements {
                    match element {
                        PatternElem::Hole => {
                            index += 1;
                        }
                        PatternElem::Rest(inner) => {
                            let rest_ty = match (&elem_ty, &tuple_items) {
                                (Some(elem), _) => Type::Array(Box::new(elem.clone())),
                                (None, Some(items)) => {
                                    Type::Tuple(items.iter().skip(index).cloned().collect())
                                }
                                _ => Type::Never,
                            };
                            self.bind_pattern(inner, &rest_ty, kind, assigned, span);
                        }
                        PatternElem::Pattern { pattern: inner, default } => {
                            let mut item_ty = match (&elem_ty, &tuple_items) {
                                (Some(elem), _) => elem.clone(),
                                (None, Some(items)) => {
                                    items.get(index).cloned().unwrap_or_else(|| {
                                        if default.is_none() {
                                            self.error(
                                                span,
                                                format!(
                                                    "tuple has no element at position {index} \
                                                     to destructure"
                                                ),
                                            );
                                        }
                                        Type::Never
                                    })
                                }
                                _ => Type::Never,
                            };
                            if let Some(default) = default {
                                if let Type::Nullable(inner) = &item_ty {
                                    let inner = (**inner).clone();
                                    let actual = self.check_expr_expected(default, &inner);
                                    self.require_assignable(
                                        &actual,
                                        &inner,
                                        default.span,
                                        "destructuring default",
                                    );
                                    item_ty = inner;
                                } else {
                                    let actual = self.check_expr_expected(default, &item_ty);
                                    self.require_assignable(
                                        &actual,
                                        &item_ty,
                                        default.span,
                                        "destructuring default",
                                    );
                                }
                            }
                            self.bind_pattern(inner, &item_ty, kind, assigned, span);
                            index += 1;
                        }
                    }
                }
            }
            Pattern::Object(properties) => {
                let fields: Option<Vec<(String, Type)>> = match ty {
                    Type::Never => None,
                    _ => self.shape_fields(ty),
                };
                if fields.is_none() && *ty != Type::Never {
                    self.error(
                        span,
                        format!("cannot destructure `{ty}` with an object pattern"),
                    );
                }
                let fields = fields.unwrap_or_default();
                let mut taken: HashSet<String> = HashSet::new();
                for property in properties {
                    match property {
                        PatternProp::Rest(ident) => {
                            let remaining: Vec<(String, Type)> = fields
                                .iter()
                                .filter(|(name, _)| !taken.contains(name))
                                .cloned()
                                .collect();
                            self.bind_pattern(
                                &Pattern::Identifier(ident.clone()),
                                &Type::object(remaining),
                                kind,
                                assigned,
                                span,
                            );
                        }
                        PatternProp::Field { key, key_span, pattern: inner, default } => {
                            taken.insert(key.clone());
                            let mut field_ty = match fields.iter().find(|(n, _)| n == key) {
                                Some((_, field_ty)) => field_ty.clone(),
                                None => {
                                    if default.is_none() {
                                        self.error(
                                            *key_span,
                                            format!("type `{ty}` has no field `{key}`"),
                                        );
                                    }
                                    Type::Never
                                }
                            };
                            if let Some(default) = default {
                                if let Type::Nullable(inner_ty) = &field_ty {
                                    let inner_ty = (**inner_ty).clone();
                                    let actual =
                                        self.check_expr_expected(default, &inner_ty);
                                    self.require_assignable(
                                        &actual,
                                        &inner_ty,
                                        default.span,
                                        "destructuring default",
                                    );
                                    field_ty = inner_ty;
                                } else if field_ty != Type::Never {
                                    let actual =
                                        self.check_expr_expected(default, &field_ty);
                                    self.require_assignable(
                                        &actual,
                                        &field_ty,
                                        default.span,
                                        "destructuring default",
                                    );
                                } else {
                                    self.check_expr(default);
                                }
                            }
                            self.bind_pattern(inner, &field_ty, kind, assigned, span);
                        }
                    }
                }
            }
        }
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
    fn unify_return(&mut self, left: &Type, right: &Type) -> Option<Type> {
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
            let label = pattern_first_name(&declarator.pattern);
            let name_span = match &declarator.pattern {
                Pattern::Identifier(ident) => ident.span,
                _ => declarator.span,
            };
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
                            &format!("initializer for `{label}`"),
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
                                    "cannot infer a type for `{label}` from a `void` value; \
                                     add a type annotation"
                                ),
                            );
                            Type::Never
                        }
                        Type::Null => {
                            self.error(
                                declarator.span,
                                format!(
                                    "cannot infer a type for `{label}` from `null` alone; \
                                     annotate it, for example `{label}: SomeType?`"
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
                            format!("`const {label}` requires an initializer"),
                        );
                    }
                    annotation.clone()
                }
                (None, None) => {
                    self.error(
                        declarator.span,
                        format!(
                            "`{label}` has neither an initializer nor a type annotation, so its \
                             type cannot be determined; ErisScript has no `any` fallback — \
                             add one of them"
                        ),
                    );
                    Type::Never
                }
            };
            self.bind_pattern(
                &declarator.pattern,
                &declared,
                SymbolKind::Variable { mutable: declaration.kind == VariableKind::Let },
                assigned,
                name_span,
            );
        }
    }

    /// Check a class declaration: field initializers, method and
    /// constructor bodies, `super(...)` discipline, and the
    /// `implements` conformance of the class against its interfaces.
    /// Phase 9: check a `struct` declaration: field
    /// initializers (no `this` — a value has no identity while it is
    /// being built), static initializers, and method bodies with
    /// `this` bound to the value type. Info (fields and signatures)
    /// was built by `value_info`, which also reported declaration
    /// shape errors (inheritance, generics, managed fields).
    fn check_value_class_decl(&mut self, class: &eris_parser::ClassDecl) {
        let class_name = class.name.name.clone();
        let Some(info) = self.value_info(&class_name) else {
            return;
        };
        let this_ty = Type::ValueStruct(
            class_name.clone(),
            info.fields
                .iter()
                .map(|(field_name, ty, _)| (field_name.clone(), ty.clone()))
                .collect(),
        );

        // Field initializers (instance and static).
        for member in &class.members {
            if let ClassMember::Field { name, init, is_static, .. } = member {
                if let Some(init) = init {
                    let field_ty = if *is_static {
                        info.static_fields
                            .iter()
                            .find(|(n, _)| n == &name.name)
                            .map(|(_, ty)| ty.clone())
                    } else {
                        info.fields
                            .iter()
                            .find(|(n, _, _)| n == &name.name)
                            .map(|(_, ty, _)| ty.clone())
                    };
                    match field_ty {
                        Some(field_ty) => {
                            let actual = self.check_expr_expected(init, &field_ty);
                            self.require_assignable(
                                &actual,
                                &field_ty,
                                init.span,
                                &format!("initializer for field `{}`", name.name),
                            );
                        }
                        None => {
                            self.check_expr(init);
                        }
                    }
                }
            }
        }

        // Method bodies: unannotated first (inference), then
        // annotated — the same order as classes, minus constructors
        // (value types have none; `build_value` reported them).
        let mut methods: Vec<(&Function, bool)> = Vec::new();
        for member in &class.members {
            if let ClassMember::Method { function, is_static } = member {
                if function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor") {
                    continue;
                }
                methods.push((function, *is_static));
            }
        }
        for pass in 0..2 {
            for (function, is_static) in &methods {
                let unannotated = function.return_type.is_none();
                if (pass == 0) != unannotated {
                    continue;
                }
                let function = *function;
                let is_static = *is_static;
                if is_static {
                    self.check_function(function, None, false);
                } else {
                    self.pending_this = Some(this_ty.clone());
                    let final_ty = self.check_function(function, None, false);
                    self.pending_this = None;
                    if let Type::Function(_, ret) = final_ty {
                        let ret = (*ret).clone();
                        if let Some(mut stored) = self.value_infos.get(&class_name).cloned() {
                            let method_name =
                                function.name.as_ref().unwrap().name.clone();
                            if let Some(sig) = stored.methods.get_mut(&method_name) {
                                sig.ret = ret;
                            }
                            self.value_infos.insert(class_name.clone(), stored);
                        }
                    }
                }
            }
        }
    }

    fn check_class_decl(&mut self, class: &eris_parser::ClassDecl) {
        let class_name = class.name.name.clone();
        let Some(info) = self.class_info(&class_name) else {
            return;
        };
        let type_params: Vec<String> =
            class.type_params.iter().map(|ident| ident.name.clone()).collect();
        let this_ty = Type::Named(
            class_name.clone(),
            type_params.iter().map(|name| Type::TypeVar(name.clone())).collect(),
        );
        if !type_params.is_empty() {
            self.push_type_vars(&type_params);
        }

        // Field initializers first.
        let mut ctor_function: Option<&Function> = None;
        for member in &class.members {
            match member {
                ClassMember::Field { name, ty, init, is_static, span, .. } => {
                    if ty.is_none() {
                        if let Some(init) = init {
                            if !matches!(init.kind, ExprKind::Literal(_)) {
                                self.error(
                                    *span,
                                    format!(
                                        "field `{}` needs a type annotation; its type cannot \
                                         be inferred from a non-literal initializer",
                                        name.name
                                    ),
                                );
                            }
                        } else {
                            self.error(
                                *span,
                                format!(
                                    "field `{}` needs a type annotation; ErisScript has no \
                                     `any` fallback",
                                    name.name
                                ),
                            );
                        }
                    }
                    if let Some(init) = init {
                        let field_ty = if *is_static {
                            info.static_fields
                                .iter()
                                .find(|(n, _)| n == &name.name)
                                .map(|(_, ty)| ty.clone())
                        } else {
                            info.fields
                                .iter()
                                .find(|field| field.name == name.name)
                                .map(|field| field.ty.clone())
                        };
                        if !*is_static {
                            self.this_stack.push(this_ty.clone());
                        }
                        match field_ty {
                            Some(field_ty) => {
                                let actual = self.check_expr_expected(init, &field_ty);
                                self.require_assignable(
                                    &actual,
                                    &field_ty,
                                    init.span,
                                    &format!("initializer for field `{}`", name.name),
                                );
                            }
                            None => {
                                self.check_expr(init);
                            }
                        }
                        if !*is_static {
                            self.this_stack.pop();
                        }
                    }
                }
                ClassMember::Method { .. } => {}
            }
        }

        // Method bodies, in an order that makes return-type inference
        // useful inside the class: methods without a return
        // annotation are checked first (their inferred types are
        // recorded in the class info as they complete), then the
        // constructor, then the annotated methods. (This mirrors the
        // inference rule for plain functions — a body is inferred
        // when it is checked — while letting the common pattern of an
        // annotated method calling an unannotated helper work in any
        // declaration order.)
        let mut methods: Vec<(&Function, bool)> = Vec::new();
        for member in &class.members {
            if let ClassMember::Method { function, is_static } = member {
                if function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor") {
                    ctor_function = Some(function);
                } else {
                    methods.push((function, *is_static));
                }
            }
        }
        for pass in 0..3 {
            if pass == 1 {
                // The constructor runs between the unannotated and
                // annotated method passes.
                if let Some(ctor) = ctor_function {
                    self.pending_this = Some(this_ty.clone());
                    self.check_function(ctor, None, false);
                    self.pending_this = None;
                }
                continue;
            }
            for (function, is_static) in &methods {
                let unannotated = function.return_type.is_none();
                if (pass == 0) != unannotated {
                    continue;
                }
                let function = *function;
                let is_static = *is_static;
                if is_static {
                    self.check_function(function, None, false);
                } else {
                    self.pending_this = Some(this_ty.clone());
                    let final_ty = self.check_function(function, None, false);
                    self.pending_this = None;
                    // Record the final (possibly inferred) return
                    // type in the class info for later callers. The
                    // checked function type is caller-visible, so an
                    // async method's return arrives wrapped in
                    // `Promise<T>`; the stored signature keeps the
                    // unwrapped `T` (`call_ret` wraps at call sites).
                    if let Type::Function(_, ret) = final_ty {
                        let ret = if function.is_async {
                            match &*ret {
                                Type::Named(n, a) if n == "Promise" && a.len() == 1 => {
                                    a[0].clone()
                                }
                                other => other.clone(),
                            }
                        } else {
                            (*ret).clone()
                        };
                        if let Some(mut stored) = self.classes.get(&class_name).cloned() {
                            let method_name = function.name.as_ref().unwrap().name.clone();
                            if let Some((_, _, sig)) = stored.methods.get_mut(&method_name) {
                                sig.ret = ret;
                            }
                            self.classes.insert(class_name.clone(), stored);
                        }
                    }
                }
            }
        }

        // `super(...)` discipline for derived constructors.
        if let Some(ctor) = ctor_function {
            if info.extends.is_some() {
                self.check_super_call(ctor, &info);
            }
        }

        // Definite assignment: a non-nullable field without an
        // initializer must be assigned by the constructor.
        self.check_field_assignment(class, &info, ctor_function);

        // `implements` conformance (structural).
        for implemented in &info.implements {
            if let Type::Named(iface_name, _) = implemented {
                if self.interface_decls.contains_key(iface_name)
                    && !self.conforms(&this_ty, implemented)
                {
                    self.error(
                        class.name.span,
                        format!(
                            "class `{class_name}` does not conform to interface \
                             `{implemented}` (a field or method is missing or has the \
                             wrong type)"
                        ),
                    );
                }
            }
        }
        if !type_params.is_empty() {
            self.pop_type_vars();
        }
    }

    /// Definite assignment of fields: an instance field declared in
    /// this class with no initializer and a non-nullable type must be
    /// assigned on every path through the class's own constructor.
    /// Fields with initializers, nullable (`T?` or `field?: T`)
    /// fields, and inherited fields (the parent constructor's
    /// responsibility) are exempt.
    fn check_field_assignment(
        &mut self,
        class: &eris_parser::ClassDecl,
        info: &ClassInfo,
        ctor: Option<&Function>,
    ) {
        let mut required: Vec<(String, Type, Span)> = Vec::new();
        for member in &class.members {
            let ClassMember::Field { name, is_static, span, .. } = member else {
                continue;
            };
            if *is_static {
                continue;
            }
            let Some(field) = info.fields.iter().rev().find(|f| f.name == name.name) else {
                continue;
            };
            if field.has_init || field.optional {
                continue;
            }
            if matches!(field.ty, Type::Nullable(_) | Type::Never) {
                continue;
            }
            required.push((name.name.clone(), field.ty.clone(), *span));
        }
        if required.is_empty() {
            return;
        }
        match ctor {
            Some(ctor) => {
                let names: std::collections::HashSet<&str> =
                    required.iter().map(|(n, _, _)| n.as_str()).collect();
                let mut assigned: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                definite_assignments(&ctor.body, &names, &mut assigned);
                for (name, ty, _) in &required {
                    if !assigned.contains(name) {
                        self.error(
                            ctor.span,
                            format!(
                                "field `{name}` is not definitely assigned in the \
                                 constructor; assign `this.{name}` in the constructor, \
                                 give the field an initializer, or make it nullable \
                                 (`{ty}?`)"
                            ),
                        );
                    }
                }
            }
            None => {
                for (name, ty, span) in &required {
                    self.error(
                        *span,
                        format!(
                            "field `{name}` has no initializer and the class has no \
                             constructor that assigns it; give it an initializer, \
                             assign `this.{name}` in a constructor, or make it \
                             nullable (`{ty}?`)"
                        ),
                    );
                }
            }
        }
    }

    fn check_super_call(&mut self, ctor: &Function, info: &ClassInfo) {
        // Find the first top-level statement that calls `super(...)`
        // and make sure no `this` is used before it.
        let mut super_index: Option<usize> = None;
        for (index, stmt) in ctor.body.iter().enumerate() {
            if let StmtKind::Expression(expr) = &stmt.kind {
                if let ExprKind::Call { callee, .. } = &expr.kind {
                    if matches!(callee.kind, ExprKind::Super) {
                        super_index = Some(index);
                        break;
                    }
                }
            }
            if stmt_uses_this(stmt) {
                break;
            }
        }
        match super_index {
            Some(index) => {
                for stmt in &ctor.body[..index] {
                    if stmt_uses_this(stmt) {
                        self.error(
                            stmt.span,
                            "`this` cannot be used before `super(...)` in a derived constructor",
                        );
                        break;
                    }
                }
            }
            None => {
                let parent_required = info
                    .ctor
                    .params
                    .iter()
                    .filter(|param| !param.optional && !param.rest)
                    .count();
                let _ = parent_required;
                // The effective ctor in `info` is this class's own when
                // explicit; the parent's requirement is re-derived from
                // the extends chain: if the parent declares required
                // constructor parameters, a super call is mandatory.
                if let Some(Type::Named(parent_name, parent_args)) = &info.extends {
                    if let Some(parent) = self.class_info(parent_name) {
                        let map = Self::type_arg_map(&parent.type_params, parent_args);
                        let parent_ctor = Self::subst_sig(&parent.ctor, &map);
                        let required = parent_ctor
                            .params
                            .iter()
                            .filter(|param| !param.optional && !param.rest)
                            .count();
                        if required > 0 {
                            self.error(
                                ctor.span,
                                "a derived class constructor must call `super(...)` \
                                 (the parent constructor has required parameters)",
                            );
                        }
                    }
                }
            }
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
        if function.is_native {
            self.check_native_declaration(function);
            return;
        }
        self.check_function(function, None, true);
    }

    /// A type a native (`declare function`) signature may use: the
    /// generated calling convention flattens values to leaves, and a
    /// runtime entry point can only consume/return single-leaf types
    /// (scalars, heap pointers, nullable heap pointers) plus `void`
    /// as a return. Multi-leaf types (tuples, `str` views, nullable
    /// scalars), function types and unions are excluded.
    fn native_type_ok(&self, ty: &Type) -> bool {
        match ty {
            t if t.is_numeric() => true,
            Type::Bool | Type::Char32 | Type::String | Type::Error => true,
            // Phase 9: raw boundary types are single pointers.
            Type::Pointer(_) | Type::CString => true,
            // Phase 9: a value type crosses as one C struct value.
            Type::ValueStruct(..) => true,
            Type::Array(inner) => self.native_type_ok(inner),
            Type::Map(key, value) => self.native_type_ok(key) && self.native_type_ok(value),
            Type::Set(inner) => self.native_type_ok(inner),
            Type::Object(fields) => fields.iter().all(|(_, t)| self.native_type_ok(t)),
            Type::Named(name, args) => {
                (self.class_decls.contains_key(name)
                    || self.interface_decls.contains_key(name))
                    && args.iter().all(|t| self.native_type_ok(t))
            }
            Type::Nullable(inner) => inner.is_heap_owning() && self.native_type_ok(inner),
            _ => false,
        }
    }

    /// Validate a native declaration (the internal std binding
    /// mechanism, std/README.md): it must live in a bundled std
    /// module (its merged name carries the `std$` prefix the CLI
    /// linker assigns), be fully annotated, non-generic, and use
    /// only native-safe types. The body is empty by construction;
    /// the pre-registered signature (built from the annotations) is
    /// the function's type.
    fn check_native_declaration(&mut self, function: &Function) {
        let name = function.name.as_ref().unwrap();
        // Phase 9: declarations in a `c:` header module (merged
        // names carry the `c$` prefix) are imported C functions,
        // validated against the C boundary rules instead.
        if name.name.starts_with("c$") {
            self.check_c_declaration(function);
            return;
        }
        if !name.name.starts_with("std$") {
            self.error(
                function.span,
                "`declare function` is reserved for the standard library's \
                 internal native bindings and cannot be used in user code",
            );
            return;
        }
        if !function.type_params.is_empty() {
            self.error(
                function.span,
                "native declarations cannot be generic; write a typed wrapper instead",
            );
        }
        if function.return_type.is_none() {
            self.error(
                function.span,
                "a native declaration must annotate its return type",
            );
        } else {
            let ret = self.resolve_type(function.return_type.as_ref().unwrap());
            if ret != Type::Void && !self.native_type_ok(&ret) {
                self.error(
                    function.span,
                    format!("type `{ret}` cannot cross the native binding boundary"),
                );
            }
        }
        for param in &function.params {
            if param.rest {
                self.error(param.span, "native declarations cannot take rest parameters");
            }
            if param.default.is_some() {
                self.error(param.span, "native declarations cannot have default values");
            }
            match &param.ty {
                None => {
                    self.error(param.span, "a native declaration must annotate every parameter");
                }
                Some(annotation) => {
                    let mut ty = self.resolve_type(annotation);
                    if param.optional {
                        ty = Type::nullable(ty);
                    }
                    if !self.native_type_ok(&ty) {
                        self.error(
                            param.span,
                            format!("type `{ty}` cannot cross the native binding boundary"),
                        );
                    }
                }
            }
        }
    }

    /// Phase 9: whether a type may cross the C ABI boundary in an
    /// imported function's signature: C scalars, raw pointers,
    /// `cstr`, value types (C structs), and `void`.
    fn c_type_ok(&self, ty: &Type) -> bool {
        match ty {
            t if t.is_numeric() => true,
            Type::Bool | Type::Char32 => true,
            Type::Pointer(_) | Type::CString => true,
            Type::ValueStruct(..) => true,
            Type::Never => true,
            _ => false,
        }
    }

    /// Phase 9: validate an imported C function declaration (from a
    /// `c:` header module) and record how it binds. C declarations
    /// use only C-boundary types; the recorded symbol is the C name
    /// (the merged name's suffix), and variadicity comes from the
    /// CLI's libclang registry (the generated source cannot spell
    /// it).
    fn check_c_declaration(&mut self, function: &Function) {
        let name = function.name.as_ref().unwrap();
        let merged = name.name.clone();
        if !function.type_params.is_empty() {
            self.error(function.span, "C function declarations cannot be generic");
        }
        if function.return_type.is_none() {
            self.error(function.span, "a C function declaration must annotate its return type");
        } else {
            let ret = self.resolve_type(function.return_type.as_ref().unwrap());
            if ret != Type::Void && !self.c_type_ok(&ret) {
                self.error(
                    function.span,
                    format!("type `{ret}` cannot cross the C boundary"),
                );
            }
        }
        for param in &function.params {
            if param.rest {
                self.error(param.span, "C function declarations cannot take rest parameters");
            }
            if param.default.is_some() {
                self.error(param.span, "C function declarations cannot have default values");
            }
            match &param.ty {
                None => {
                    self.error(param.span, "a C function declaration must annotate every parameter");
                }
                Some(annotation) => {
                    let ty = self.resolve_type(annotation);
                    if !self.c_type_ok(&ty) {
                        self.error(
                            param.span,
                            format!("type `{ty}` cannot cross the C boundary"),
                        );
                    }
                }
            }
        }
        let symbol = merged
            .rsplit('$')
            .next()
            .unwrap_or(&merged)
            .to_string();
        let variadic = c_function_variadic(&merged);
        self.c_functions.insert(merged, CFnInfo { symbol, variadic });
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
        self.check_function_ctx(
            function,
            expected_params.as_deref(),
            expected_ret,
            is_declaration,
        )
    }

    /// `check_function` with the contextual parameter types and
    /// return type supplied separately (see `check_arrow_ctx`).
    fn check_function_ctx(
        &mut self,
        function: &Function,
        expected_params: Option<&[Type]>,
        expected_ret: Option<Type>,
        is_declaration: bool,
    ) -> Type {
        let type_params: Vec<String> =
            function.type_params.iter().map(|ident| ident.name.clone()).collect();
        if !type_params.is_empty() {
            self.push_type_vars(&type_params);
        }
        let annotated_ret =
            function.return_type.as_ref().map(|ty| self.resolve_type(ty));
        let expected_ret = annotated_ret.or(expected_ret);
        // For an async function the contextual return type is the
        // Promise a caller receives; the body returns the unwrapped
        // value, so unwrap a Promise<...> expectation.
        let expected_ret = match (function.is_async, expected_ret) {
            (true, Some(Type::Named(name, mut args))) if name == "Promise" && args.len() == 1 => {
                Some(args.remove(0))
            }
            (_, other) => other,
        };
        if function.is_async
            && function.name.as_ref().map(|n| n.name.as_str()) == Some("constructor")
        {
            self.error(function.span, "constructors cannot be `async`");
        }

        self.push_scope();
        let sig = self.process_params(&function.params, expected_params);
        let provisional = FnSig {
            params: sig.params.clone(),
            ret: expected_ret.clone().unwrap_or(Type::Void),
            type_params: type_params.clone(),
            is_async: function.is_async,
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
                            decl_span: Some(function.span.start),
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
                symbol.decl_span = Some(function.span.start);
            }
        }

        // A class member's `this` (installed by check_class_decl) is in
        // scope for the whole body; arrows inside capture it lexically.
        let this_pushed = match self.pending_this.take() {
            Some(this_ty) => {
                self.this_stack.push(this_ty);
                true
            }
            None => false,
        };
        self.function_stack.push(FunctionCtx {
            expected: expected_ret.clone(),
            inferred: None,
            saw_value: false,
            saw_bare: false,
        });
        self.async_stack.push(function.is_async);
        self.check_statements(&function.body);
        self.async_stack.pop();
        let ctx = self.function_stack.pop().unwrap();
        if this_pushed {
            self.this_stack.pop();
        }
        self.pop_scope();
        if !type_params.is_empty() {
            self.pop_type_vars();
        }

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
        let final_sig = FnSig {
            params: sig.params.clone(),
            ret: final_ret,
            type_params: type_params.clone(),
            is_async: function.is_async,
        };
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
        is_async: bool,
    ) -> Type {
        let (expected_params, mut expected_ret) = match expected {
            Some(Type::Function(params, ret)) => (Some(params.clone()), Some((**ret).clone())),
            Some(Type::Nullable(inner)) => match &**inner {
                Type::Function(params, ret) => {
                    (Some(params.clone()), Some((**ret).clone()))
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        // An async arrow's contextual return type is the Promise the
        // caller receives; the body returns the unwrapped value.
        if is_async {
            if let Some(Type::Named(name, args)) = &expected_ret {
                if name == "Promise" && args.len() == 1 {
                    expected_ret = Some(args[0].clone());
                }
            }
        }
        self.check_arrow_ctx(
            params,
            return_type,
            body,
            expected_params.as_deref(),
            expected_ret,
            span,
            is_async,
        )
    }

    /// `check_arrow` with the contextual parameter types and return
    /// type supplied separately. Higher-order builtin methods (for
    /// example `Array.map`) know the parameter types they pass but
    /// deliberately leave the return type to inference.
    fn check_arrow_ctx(
        &mut self,
        params: &[Param],
        return_type: Option<&TypeExpr>,
        body: &ArrowBody,
        expected_params: Option<&[Type]>,
        expected_ret: Option<Type>,
        span: Span,
        is_async: bool,
    ) -> Type {
        let annotated_ret = return_type.map(|ty| self.resolve_type(ty));
        let expected_ret = annotated_ret.or(expected_ret);

        self.push_scope();
        let sig = self.process_params(params, expected_params);
        self.function_stack.push(FunctionCtx {
            expected: expected_ret.clone(),
            inferred: None,
            saw_value: false,
            saw_bare: false,
        });
        self.async_stack.push(is_async);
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
        self.async_stack.pop();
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
        FnSig { params: sig.params, ret: final_ret, type_params: Vec::new(), is_async }.as_type()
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
            let label = pattern_first_name(&param.pattern);
            let annotation = param.ty.as_ref().map(|ty| self.resolve_type(ty));
            let default_ty = match (&annotation, &param.default) {
                (Some(annotation), Some(default)) => {
                    let actual = self.check_expr_expected(default, annotation);
                    self.require_assignable(
                        &actual,
                        annotation,
                        default.span,
                        &format!("default value for parameter `{label}`"),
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
                            "parameter `{label}` has no type annotation and no default value, so \
                             its type cannot be inferred; ErisScript has no `any` fallback — \
                             annotate it, for example `{label}: int`"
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
                    format!("rest parameter `{label}` must have an array type, found `{ty}`"),
                );
            }
            self.bind_pattern(
                &param.pattern,
                &ty,
                SymbolKind::Parameter,
                true,
                param.span,
            );
            infos.push(ParamInfo {
                name: pattern_name(&param.pattern),
                ty,
                optional: param.optional || param.default.is_some(),
                rest: param.rest,
            });
        }
        FnSig { params: infos, ret: Type::Void, type_params: Vec::new(), is_async: false }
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
                    // `event.kind === "message"` narrows a discriminated
                    // union by its literal tag field.
                    let tag_parts = match (&left.kind, &right.kind) {
                        (
                            ExprKind::Member { object, property, .. },
                            ExprKind::Literal(literal),
                        ) => match (&object.kind, property) {
                            (
                                ExprKind::Identifier(root),
                                MemberProperty::Identifier(field),
                            ) => Some((root.clone(), field.name.clone(), literal.clone())),
                            _ => None,
                        },
                        (
                            ExprKind::Literal(literal),
                            ExprKind::Member { object, property, .. },
                        ) => match (&object.kind, property) {
                            (
                                ExprKind::Identifier(root),
                                MemberProperty::Identifier(field),
                            ) => Some((root.clone(), field.name.clone(), literal.clone())),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some((root, field, literal)) = tag_parts {
                        self.narrow_tag(&root, &field, &literal, null_case);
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

    /// Narrow the variable `root` by comparing its field `field`
    /// against a literal tag: with `equal`, keep the union members
    /// whose field is that literal; without, drop them. Members whose
    /// field is not a literal type prove nothing: they are dropped
    /// when `equal` and kept when not.
    /// The complete set of values a type can take, when that set is
    /// finite and enumerable: `bool`, string/bool literal types, and
    /// unions of them — which includes the tag type of a discriminated
    /// union (`event.kind` has type `"join" | "message"`) — plus `null`
    /// for a nullable such type. `None` for every other type.
    fn finite_case_set(ty: &Type) -> Option<Vec<FiniteCase>> {
        fn collect(ty: &Type, out: &mut Vec<FiniteCase>) -> bool {
            fn push(out: &mut Vec<FiniteCase>, case: FiniteCase) {
                if !out.contains(&case) {
                    out.push(case);
                }
            }
            match ty {
                Type::Bool => {
                    push(out, FiniteCase::Bool(false));
                    push(out, FiniteCase::Bool(true));
                    true
                }
                Type::StrLit(value) => {
                    push(out, FiniteCase::Str(value.clone()));
                    true
                }
                Type::BoolLit(value) => {
                    push(out, FiniteCase::Bool(*value));
                    true
                }
                Type::Union(members) => members.iter().all(|member| collect(member, out)),
                Type::Nullable(inner) => {
                    collect(inner, out) && {
                        push(out, FiniteCase::Null);
                        true
                    }
                }
                _ => false,
            }
        }
        let mut out = Vec::new();
        if collect(ty, &mut out) && !out.is_empty() {
            Some(out)
        } else {
            None
        }
    }

    /// Gap A-4: a switch over a finite discriminant type (see
    /// `finite_case_set`) must cover every value, or have a `default`.
    /// Without this check, a forgotten union member falls through
    /// silently at runtime — the failure Rust's exhaustive `match`
    /// rules out in the sources the self-hosted port translates.
    /// Switches over non-finite types (strings, ints, class instances,
    /// the port's int kind tags) are not checked; the throwing-default
    /// discipline remains the guard there.
    fn check_switch_exhaustive(
        &mut self,
        span: Span,
        discriminant_ty: &Type,
        cases: &[SwitchCase],
    ) {
        if cases.iter().any(|case| case.test.is_none()) {
            return;
        }
        let Some(required) = Self::finite_case_set(discriminant_ty) else {
            return;
        };
        let mut covered: Vec<FiniteCase> = Vec::new();
        for case in cases {
            let value = case.test.as_ref().and_then(|test| match &test.kind {
                ExprKind::Literal(Literal::String(value)) => {
                    Some(FiniteCase::Str(value.clone()))
                }
                ExprKind::Literal(Literal::Bool(value)) => Some(FiniteCase::Bool(*value)),
                ExprKind::Literal(Literal::Null) => Some(FiniteCase::Null),
                _ => None,
            });
            if let Some(value) = value {
                if !covered.contains(&value) {
                    covered.push(value);
                }
            }
        }
        let missing: Vec<String> = required
            .iter()
            .filter(|value| !covered.contains(value))
            .map(|value| value.describe())
            .collect();
        if !missing.is_empty() {
            self.error_coded(
                span,
                "E3018",
                vec![("missing".to_string(), missing.join(", "))],
            );
        }
    }

    fn narrow_tag(&mut self, root: &Ident, field: &str, literal: &Literal, equal: bool) {
        let Some(symbol) = self.lookup(&root.name).cloned() else {
            return;
        };
        let current = self
            .narrowed
            .get(&symbol.id)
            .cloned()
            .unwrap_or_else(|| symbol.ty.clone());
        let members: Vec<Type> = match &current {
            Type::Union(members) => members.clone(),
            Type::Nullable(inner) => match &**inner {
                Type::Union(members) => members.clone(),
                other => vec![other.clone()],
            },
            other => vec![other.clone()],
        };
        let mut kept: Vec<Type> = Vec::new();
        let mut any_literal_field = false;
        for member in &members {
            let field_ty = self.try_member_type(member, field);
            let verdict = match (&field_ty, literal) {
                (Some(Type::StrLit(value)), Literal::String(wanted)) => {
                    any_literal_field = true;
                    Some(value == wanted)
                }
                (Some(Type::BoolLit(value)), Literal::Bool(wanted)) => {
                    any_literal_field = true;
                    Some(value == wanted)
                }
                _ => None,
            };
            let keep = match verdict {
                Some(matches) => matches == equal,
                None => !equal,
            };
            if keep {
                kept.push(member.clone());
            }
        }
        if !any_literal_field {
            return;
        }
        // The tag comparison itself proves the value is not null in
        // the branch where it holds; the narrowed type drops `null`.
        let narrowed = Type::union(kept);
        self.narrowed.insert(symbol.id, narrowed);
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
            StmtKind::Block(statements) | StmtKind::Unsafe(statements) => {
                statements.iter().any(|s| self.statement_exits(s))
            }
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

/// Shallow scan: does this statement mention `this` anywhere?
fn stmt_uses_this(stmt: &Stmt) -> bool {
    fn expr_uses_this(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::This => true,
            ExprKind::Array(elements) => elements.iter().any(|element| match element {
                eris_parser::ArrayElement::Expression(inner)
                | eris_parser::ArrayElement::Spread(inner) => expr_uses_this(inner),
            }),
            ExprKind::Object(properties) => properties.iter().any(|property| match property {
                ObjectProperty::KeyValue { value, .. } => expr_uses_this(value),
                ObjectProperty::Spread(inner) => expr_uses_this(inner),
                _ => false,
            }),
            ExprKind::Unary { argument, .. } => expr_uses_this(argument),
            ExprKind::Update { argument, .. } => expr_uses_this(argument),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Logical { left, right, .. } => {
                expr_uses_this(left) || expr_uses_this(right)
            }
            ExprKind::Assignment { target, value, .. } => {
                expr_uses_this(target) || expr_uses_this(value)
            }
            ExprKind::Conditional { condition, consequent, alternate } => {
                expr_uses_this(condition)
                    || expr_uses_this(consequent)
                    || expr_uses_this(alternate)
            }
            ExprKind::Call { callee, arguments, .. } => {
                expr_uses_this(callee)
                    || arguments.iter().any(|argument| match argument {
                        CallArgument::Expression(inner) | CallArgument::Spread(inner) => {
                            expr_uses_this(inner)
                        }
                    })
            }
            ExprKind::Member { object, property, .. } => {
                expr_uses_this(object)
                    || match property {
                        MemberProperty::Computed(index) => expr_uses_this(index),
                        MemberProperty::Identifier(_) => false,
                    }
            }
            ExprKind::New { callee, arguments, .. } => {
                expr_uses_this(callee)
                    || arguments
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .any(|argument| match argument {
                            CallArgument::Expression(inner)
                            | CallArgument::Spread(inner) => expr_uses_this(inner),
                        })
            }
            ExprKind::Template { expressions, .. } => {
                expressions.iter().any(expr_uses_this)
            }
            _ => false,
        }
    }
    match &stmt.kind {
        StmtKind::Expression(expr) => expr_uses_this(expr),
        StmtKind::Return(Some(expr)) => expr_uses_this(expr),
        StmtKind::Throw(expr) => expr_uses_this(expr),
        StmtKind::VariableDeclaration(declaration) => declaration
            .declarations
            .iter()
            .any(|declarator| declarator.init.as_ref().map(expr_uses_this).unwrap_or(false)),
        StmtKind::Block(statements) | StmtKind::Unsafe(statements) => {
            statements.iter().any(stmt_uses_this)
        }
        StmtKind::If { condition, consequent, alternate } => {
            expr_uses_this(condition)
                || stmt_uses_this(consequent)
                || alternate.as_ref().map(|alt| stmt_uses_this(alt)).unwrap_or(false)
        }
        _ => false,
    }
}

/// Collect the fields a statement sequence definitely assigns
/// through `this.<field> = ...`, following straight-line flow:
/// blocks sequence; an `if`/`else` contributes the intersection of
/// its branches (an `if` without `else` contributes nothing new);
/// a `try` contributes only its `finally`; loops and `switch`
/// contribute nothing (their bodies may not run, or may be entered
/// at any case). Assignments performed by methods the constructor
/// calls are not tracked (the same rule TypeScript applies).
fn definite_assignments(
    statements: &[Stmt],
    required: &std::collections::HashSet<&str>,
    assigned: &mut std::collections::HashSet<String>,
) {
    for stmt in statements {
        match &stmt.kind {
            StmtKind::Expression(expr) => scan_assignments(expr, required, assigned),
            StmtKind::Block(body) | StmtKind::Unsafe(body) => {
                definite_assignments(body, required, assigned)
            }
            StmtKind::VariableDeclaration(decl) => {
                for declarator in &decl.declarations {
                    if let Some(init) = &declarator.init {
                        scan_assignments(init, required, assigned);
                    }
                }
            }
            StmtKind::If { condition, consequent, alternate } => {
                scan_assignments(condition, required, assigned);
                if let Some(alternate) = alternate {
                    let mut then_set = assigned.clone();
                    definite_assignments(
                        std::slice::from_ref(consequent.as_ref()),
                        required,
                        &mut then_set,
                    );
                    let mut else_set = assigned.clone();
                    definite_assignments(
                        std::slice::from_ref(alternate.as_ref()),
                        required,
                        &mut else_set,
                    );
                    *assigned = then_set.intersection(&else_set).cloned().collect();
                }
            }
            StmtKind::Try { finalizer, .. } => {
                if let Some(finalizer) = finalizer {
                    definite_assignments(finalizer, required, assigned);
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    scan_assignments(value, required, assigned);
                }
            }
            StmtKind::Throw(value) => scan_assignments(value, required, assigned),
            _ => {}
        }
    }
}

/// Record the `this.<field>` assignments an expression definitely
/// performs when evaluated. Assignments in straight-line positions
/// (including call arguments and nested assignment values) count;
/// conditional branches, logical right-hand sides and nested
/// function bodies do not (they may never run).
fn scan_assignments(
    expr: &Expr,
    required: &std::collections::HashSet<&str>,
    assigned: &mut std::collections::HashSet<String>,
) {
    match &expr.kind {
        ExprKind::Assignment { target, value, .. } => {
            scan_assignments(value, required, assigned);
            if let ExprKind::Member { object, property, .. } = &target.kind {
                if let MemberProperty::Identifier(field) = property {
                    if matches!(object.kind, ExprKind::This)
                        && required.contains(field.name.as_str())
                    {
                        assigned.insert(field.name.clone());
                    }
                }
                scan_assignments(object, required, assigned);
                if let MemberProperty::Computed(index) = property {
                    scan_assignments(index, required, assigned);
                }
            }
        }
        ExprKind::Update { argument, .. } => {
            if let ExprKind::Member { object, property, .. } = &argument.kind {
                if let MemberProperty::Identifier(field) = property {
                    if matches!(object.kind, ExprKind::This)
                        && required.contains(field.name.as_str())
                    {
                        assigned.insert(field.name.clone());
                    }
                }
            }
        }
        ExprKind::Call { callee, arguments, .. } => {
            scan_assignments(callee, required, assigned);
            for arg in arguments {
                match arg {
                    CallArgument::Expression(e) | CallArgument::Spread(e) => {
                        scan_assignments(e, required, assigned)
                    }
                }
            }
        }
        ExprKind::Member { object, property, .. } => {
            scan_assignments(object, required, assigned);
            if let MemberProperty::Computed(index) = property {
                scan_assignments(index, required, assigned);
            }
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            scan_assignments(left, required, assigned);
            if matches!(expr.kind, ExprKind::Binary { .. }) {
                scan_assignments(right, required, assigned);
            }
        }
        ExprKind::Unary { argument, .. } => scan_assignments(argument, required, assigned),
        ExprKind::Conditional { condition, .. } => {
            scan_assignments(condition, required, assigned)
        }
        ExprKind::Array(elements) => {
            for element in elements {
                match element {
                    eris_parser::ArrayElement::Expression(e)
                    | eris_parser::ArrayElement::Spread(e) => {
                        scan_assignments(e, required, assigned)
                    }
                }
            }
        }
        ExprKind::Object(properties) => {
            for property in properties {
                match property {
                    eris_parser::ObjectProperty::KeyValue { value, .. } => {
                        scan_assignments(value, required, assigned)
                    }
                    eris_parser::ObjectProperty::Spread(e) => {
                        scan_assignments(e, required, assigned)
                    }
                    _ => {}
                }
            }
        }
        ExprKind::New { arguments: Some(arguments), .. } => {
            for arg in arguments {
                match arg {
                    CallArgument::Expression(e) | CallArgument::Spread(e) => {
                        scan_assignments(e, required, assigned)
                    }
                }
            }
        }
        ExprKind::Template { expressions, .. } => {
            for e in expressions {
                scan_assignments(e, required, assigned);
            }
        }
        _ => {}
    }
}

fn block_definitely_returns(statements: &[Stmt]) -> bool {
    fn stmt_returns(stmt: &Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Return(_) | StmtKind::Throw(_) => true,
            StmtKind::Block(statements) | StmtKind::Unsafe(statements) => {
                block_definitely_returns(statements)
            }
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
            StmtKind::Switch { cases, .. } => {
                // Definite when there is a `default` and every entry
                // point reaches a return (allowing fallthrough through
                // cases that do not break).
                if !cases.iter().any(|case| case.test.is_none()) {
                    return false;
                }
                let mut suffix_returns = false;
                for case in cases.iter().rev() {
                    let returns = block_definitely_returns(&case.body);
                    let breaks = case
                        .body
                        .iter()
                        .any(|stmt| matches!(stmt.kind, StmtKind::Break(_)));
                    suffix_returns = returns || (!breaks && suffix_returns);
                    if !suffix_returns {
                        return false;
                    }
                }
                suffix_returns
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
                        Literal::String(value) => {
                            if let Type::StrLit(wanted) = expected {
                                if wanted == value {
                                    return Type::StrLit(value.clone());
                                }
                            }
                        }
                        Literal::Bool(value) => {
                            if let Type::BoolLit(wanted) = expected {
                                if wanted == value {
                                    return Type::BoolLit(*value);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                self.literal_type(literal)
            }
            ExprKind::Identifier(ident) => self.check_identifier(ident),
            ExprKind::This => match self.this_stack.last() {
                Some(ty) => ty.clone(),
                None => {
                    self.error(
                        expr.span,
                        "`this` is only available inside a class method, constructor, \
                         or field initializer",
                    );
                    Type::Never
                }
            },
            ExprKind::Super => {
                self.error(
                    expr.span,
                    "`super` is only valid as `super(...)` or `super.method(...)` \
                     inside a derived class",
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
            ExprKind::ArrowFunction { params, return_type, body, is_async } => {
                self.check_arrow(params, return_type.as_ref(), body, expected, expr.span, *is_async)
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
                // A negated integer literal adapts to the numeric
                // type its context demands, exactly like the bare
                // literal does (`const x: int32 = -1`).
                if *operator == UnaryOperator::Negate {
                    if let (Some(expected), ExprKind::Literal(Literal::Int(_))) =
                        (expected, &argument.kind)
                    {
                        if expected.is_numeric() {
                            self.check_expr_expected(argument, expected);
                            return expected.clone();
                        }
                    }
                }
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
                let right_ty = if *operator == BinaryOperator::InstanceOf {
                    // The right side of `instanceof` names a class or
                    // interface; it is not a value expression.
                    match &right.kind {
                        ExprKind::Identifier(ident)
                            if self.class_decls.contains_key(&ident.name)
                                || self.interface_decls.contains_key(&ident.name) =>
                        {
                            let named = Type::Named(ident.name.clone(), Vec::new());
                            self.expr_types.insert(right.span.start, named.clone());
                            named
                        }
                        _ => self.check_expr(right),
                    }
                } else {
                    self.check_expr(right)
                };
                // Phase 9: pointer arithmetic is intercepted before
                // the numeric rules.
                if let Some(result) =
                    self.pointer_binary(*operator, &left_ty, &right_ty, expr.span)
                {
                    return result;
                }
                self.binary_result(*operator, &left_ty, &right_ty, expr.span)
            }
            ExprKind::AddressOf(inner) => self.check_address_of(inner, expr.span),
            ExprKind::Deref(inner) => {
                if self.unsafe_depth == 0 {
                    self.error(
                        expr.span,
                        "dereferencing a raw pointer (`*p`) is only allowed inside \
                         `unsafe {}`",
                    );
                }
                let inner_ty = self.check_expr(inner);
                match inner_ty {
                    Type::Pointer(pointee) => *pointee,
                    Type::CString => Type::UInt8,
                    Type::Never => Type::Never,
                    other => {
                        self.error(
                            expr.span,
                            format!("cannot dereference a value of type `{other}`; \
                                     only `ptr<T>` and `cstr` can be dereferenced"),
                        );
                        Type::Never
                    }
                }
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
            self.error_coded(ident.span, "E3012", Vec::new());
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
                self.error_coded(ident.span, "E3002", vec![("name".to_string(), ident.name.clone())]);
                Type::Never
            }
        }
    }

    /// Phase 9: `&place` — the address of a variable, a field of a
    /// value type, an array element, or a dereferenced pointer.
    /// Only inside `unsafe {}`; the pointee must be plain data
    /// (taking the address of a reference-counted value would expose
    /// the managed representation, so it is rejected outright).
    fn check_address_of(&mut self, inner: &Expr, span: Span) -> Type {
        if self.unsafe_depth == 0 {
            self.error(
                span,
                "taking the address of a value (`&x`) is only allowed inside \
                 `unsafe {}`",
            );
        }
        // The operand must be a place, not a computed value.
        fn is_place(expr: &Expr) -> bool {
            match &expr.kind {
                ExprKind::Identifier(_)
                | ExprKind::This
                | ExprKind::Deref(_) => true,
                ExprKind::Member { object, .. } => is_place(object),
                _ => false,
            }
        }
        if !is_place(inner) {
            self.error(
                span,
                "`&` needs a place (a variable, a field, an element, or `*p`), \
                 not a computed value",
            );
            self.check_expr(inner);
            return Type::Never;
        }
        let pointee = self.check_expr(inner);
        if pointee.is_heap_owning() {
            self.error(
                span,
                format!(
                    "cannot take the address of a `{pointee}`: it is \
                     reference-counted, so its storage is managed; copy the \
                     plain data you need into a value type first"
                ),
            );
            return Type::Never;
        }
        // The pointee must have a single C storage slot: a scalar, a
        // pointer, a `cstr`, or a value type. (Multi-part values
        // like `str` views have no single address to hand to C.)
        if !self.value_field_type_ok(&pointee)
            && !matches!(pointee, Type::Pointer(_) | Type::CString | Type::Never)
        {
            self.error(
                span,
                format!(
                    "cannot take the address of a `{pointee}`: only plain data \
                     (numbers, bool, char32, pointers, `cstr`, value types) has \
                     a single C address"
                ),
            );
            return Type::Never;
        }
        Type::Pointer(Box::new(pointee))
    }

    /// Phase 9: pointer arithmetic for the Binary arm. Returns
    /// `Some` when either operand is a raw pointer type.
    fn pointer_binary(
        &mut self,
        operator: BinaryOperator,
        left: &Type,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        let pointerish = |ty: &Type| matches!(ty, Type::Pointer(_) | Type::CString);
        if !pointerish(left) && !pointerish(right) {
            return None;
        }
        match operator {
            BinaryOperator::Add | BinaryOperator::Subtract => {
                if self.unsafe_depth == 0 {
                    self.error(
                        span,
                        "pointer arithmetic is only allowed inside `unsafe {}`",
                    );
                }
                let as_pointer = |ty: &Type| -> Type {
                    match ty {
                        Type::CString => Type::Pointer(Box::new(Type::UInt8)),
                        other => other.clone(),
                    }
                };
                match (left, right) {
                    (Type::Pointer(_), r) if r.is_integer() => {
                        Some(as_pointer(left))
                    }
                    (l, Type::Pointer(_)) if l.is_integer() && operator == BinaryOperator::Add => {
                        Some(as_pointer(right))
                    }
                    (Type::CString, r) if r.is_integer() => Some(as_pointer(left)),
                    (l, Type::CString) if l.is_integer() && operator == BinaryOperator::Add => {
                        Some(as_pointer(right))
                    }
                    (Type::Pointer(_), Type::Pointer(_))
                        if operator == BinaryOperator::Subtract =>
                    {
                        Some(Type::Int64)
                    }
                    _ => {
                        self.error(
                            span,
                            format!(
                                "invalid pointer arithmetic: `{left} {} {right}`",
                                if operator == BinaryOperator::Add { "+" } else { "-" }
                            ),
                        );
                        Some(Type::Never)
                    }
                }
            }
            _ => None,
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
            UnaryOperator::Await => {
                match self.async_stack.last() {
                    Some(false) => {
                        self.error(
                            span,
                            "`await` is only allowed inside an `async` function \
                             or at the top level of a module",
                        );
                    }
                    _ => {}
                }
                match arg {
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
                }
            }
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
                        self.error_coded(
                            span,
                            "E3008",
                            vec![("found".to_string(), other.to_string())],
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
        // Phase 9: an object literal against a value type builds the
        // value. Every field without an initializer must be given;
        // unknown fields are an error (the shape is fixed, as in C).
        if let Some(Type::ValueStruct(name, fields)) = expected {
            let (name, fields) = (name.clone(), fields.clone());
            let info = self.value_info(&name);
            let mut seen: HashSet<String> = HashSet::new();
            for property in properties {
                match property {
                    ObjectProperty::KeyValue { key, value } => {
                        let Some(key_name) = self.object_key_name(key) else {
                            self.error(key_span(key), "value field names must be plain names");
                            continue;
                        };
                        if !seen.insert(key_name.clone()) {
                            self.error(
                                key_span(key),
                                format!("duplicate field `{key_name}` in the literal"),
                            );
                        }
                        match fields.iter().find(|(n, _)| *n == key_name) {
                            Some((_, field_ty)) => {
                                let field_ty = field_ty.clone();
                                let actual = self.check_expr_expected(value, &field_ty);
                                self.require_assignable(
                                    &actual,
                                    &field_ty,
                                    value.span,
                                    &format!("field `{key_name}` of `{name}`"),
                                );
                            }
                            None => {
                                self.error(
                                    key_span(key),
                                    format!("value type `{name}` has no field `{key_name}`"),
                                );
                                self.check_expr(value);
                            }
                        }
                    }
                    ObjectProperty::Shorthand(ident) => {
                        if !seen.insert(ident.name.clone()) {
                            self.error(
                                ident.span,
                                format!("duplicate field `{}` in the literal", ident.name),
                            );
                        }
                        match fields.iter().find(|(n, _)| *n == ident.name) {
                            Some((_, field_ty)) => {
                                let field_ty = field_ty.clone();
                                let actual = self.check_identifier(ident);
                                self.require_assignable(
                                    &actual,
                                    &field_ty,
                                    ident.span,
                                    &format!("field `{}` of `{name}`", ident.name),
                                );
                            }
                            None => {
                                self.error(
                                    ident.span,
                                    format!("value type `{name}` has no field `{}`", ident.name),
                                );
                            }
                        }
                    }
                    _ => {
                        self.error(
                            span,
                            "spread and methods are not allowed in a value literal",
                        );
                    }
                }
            }
            if let Some(info) = &info {
                for (field_name, _, has_init) in &info.fields {
                    if !seen.contains(field_name) && !has_init {
                        self.error(
                            span,
                            format!(
                                "the literal is missing field `{field_name}` of \
                                 `{name}`, which has no initializer"
                            ),
                        );
                    }
                }
            }
            return Type::ValueStruct(name, fields);
        }

        let mut expected_named: Option<Type> = None;
        let expected_fields: Option<Vec<(String, Type)>> = match expected {
            Some(Type::Object(fields)) => Some(fields.clone()),
            Some(named @ Type::Named(name, args)) => {
                if self.interface_decls.contains_key(name) {
                    match self.interface_info(name) {
                        Some(info) => {
                            let map = Self::type_arg_map(&info.type_params, args);
                            expected_named = Some(named.clone());
                            Some(
                                info.fields
                                    .iter()
                                    .map(|(field_name, field_ty, optional)| {
                                        let mut ty = Self::subst_type(field_ty, &map);
                                        if *optional {
                                            ty = Type::nullable(ty);
                                        }
                                        (field_name.clone(), ty)
                                    })
                                    .collect(),
                            )
                        }
                        None => None,
                    }
                } else if self.class_decls.contains_key(name) {
                    self.error(
                        span,
                        format!(
                            "class `{name}` values are created with `new`, not with an \
                             object literal"
                        ),
                    );
                    None
                } else {
                    None
                }
            }
            Some(Type::Union(members)) => {
                // Discriminated-union construction: pick the member
                // whose literal-typed fields match the literal values
                // written here, and check against that member's shape.
                let members = members.clone();
                let mut chosen: Option<Vec<(String, Type)>> = None;
                for member in &members {
                    let Type::Object(fields) = member else {
                        continue;
                    };
                    let mut consistent = true;
                    for property in properties {
                        let ObjectProperty::KeyValue { key, value } = property else {
                            continue;
                        };
                        let Some(key_name) = self.object_key_name(key) else {
                            continue;
                        };
                        let Some((_, field_ty)) =
                            fields.iter().find(|(n, _)| *n == key_name)
                        else {
                            consistent = false;
                            break;
                        };
                        let matches = match (&value.kind, field_ty) {
                            (
                                ExprKind::Literal(Literal::String(written)),
                                Type::StrLit(wanted),
                            ) => written == wanted,
                            (
                                ExprKind::Literal(Literal::Bool(written)),
                                Type::BoolLit(wanted),
                            ) => written == wanted,
                            _ => true,
                        };
                        if !matches {
                            consistent = false;
                            break;
                        }
                    }
                    if consistent {
                        chosen = Some(fields.clone());
                        break;
                    }
                }
                chosen
            }
            _ => None,
        };
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        // Fields whose current entry came from a spread: a later
        // explicit property overrides them (JS semantics), while two
        // explicit properties with the same name are an error.
        let mut spread_names: HashSet<String> = HashSet::new();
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
                    if !seen.insert(name.clone()) && !spread_names.remove(&name) {
                        self.error(key_span(key), format!("duplicate object field `{name}`"));
                        self.check_expr(value);
                        continue;
                    }
                    fields.retain(|(n, _)| *n != name);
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
                    if !seen.insert(ident.name.clone()) && !spread_names.remove(&ident.name) {
                        self.error(ident.span, format!("duplicate object field `{}`", ident.name));
                        continue;
                    }
                    fields.retain(|(n, _)| *n != ident.name);
                    let ty = self.check_identifier(ident);
                    fields.push((ident.name.clone(), ty));
                }
                ObjectProperty::Spread(expr) => {
                    let spread_ty = self.check_expr(expr);
                    match spread_ty {
                        Type::Object(spread_fields) => {
                            for (name, ty) in spread_fields {
                                // Later wins: a spread replaces any
                                // earlier field of the same name.
                                seen.insert(name.clone());
                                spread_names.insert(name.clone());
                                fields.retain(|(n, _)| *n != name);
                                fields.push((name, ty));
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
                    if !seen.insert(name.clone()) && !spread_names.remove(&name) {
                        self.error(key_span(key), format!("duplicate object field `{name}`"));
                        continue;
                    }
                    fields.retain(|(n, _)| *n != name);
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
            return expected_named.unwrap_or(Type::Object(expected_fields.clone()));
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
                        self.error_coded(
                            span,
                            "E3009",
                            vec![("found".to_string(), other.to_string())],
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

    /// Whether the receiver of a member access declares a field
    /// with this name — used to scope the read-only `length`/`size`
    /// guard to the builtin containers and strings (a user field
    /// with one of those names is assignable). Only simple
    /// receivers (`this`, a variable) are resolved; anything else
    /// conservatively counts as not declaring the field.
    fn receiver_declares_field(&mut self, object: &Expr, name: &str) -> bool {
        let ty = match &object.kind {
            ExprKind::This => self.this_stack.last().cloned(),
            ExprKind::Identifier(ident) => self.lookup(&ident.name).map(|s| s.ty.clone()),
            _ => None,
        };
        let Some(ty) = ty else { return false };
        match &ty {
            Type::Object(fields) => fields.iter().any(|(n, _)| n == name),
            Type::Named(type_name, _) => {
                let type_name = type_name.clone();
                if let Some(info) = self.class_info(&type_name) {
                    info.fields.iter().any(|f| f.name == name)
                } else if let Some(info) = self.interface_info(&type_name) {
                    info.fields.iter().any(|(n, _, _)| n == name)
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn lvalue_type(&mut self, expr: &Expr, purpose: LvaluePurpose) -> Option<Type> {
        match &expr.kind {
            // Phase 9: `*p = value` — writing through a raw pointer,
            // inside `unsafe {}` only.
            ExprKind::Deref(inner) => {
                if self.unsafe_depth == 0 {
                    self.error(
                        expr.span,
                        "writing through a raw pointer (`*p = ...`) is only \
                         allowed inside `unsafe {}`",
                    );
                }
                let inner_ty = self.check_expr(inner);
                self.expr_types.insert(expr.span.start, inner_ty.clone());
                match inner_ty {
                    Type::Pointer(pointee) => Some(*pointee),
                    Type::CString => Some(Type::UInt8),
                    Type::Never => Some(Type::Never),
                    other => {
                        self.error(
                            expr.span,
                            format!("cannot assign through a value of type `{other}`"),
                        );
                        None
                    }
                }
            }
            ExprKind::Identifier(ident) => {
                let symbol = match self.lookup(&ident.name).cloned() {
                    Some(symbol) => symbol,
                    None => {
                        if ident.name == "undefined" {
                            self.error_coded(ident.span, "E3012", Vec::new());
                        } else {
                            self.error_coded(
                                ident.span,
                                "E3002",
                                vec![("name".to_string(), ident.name.clone())],
                            );
                        }
                        return None;
                    }
                };
                match symbol.kind {
                    SymbolKind::Variable { mutable: false } => {
                        self.error_coded(
                            ident.span,
                            "E3010",
                            vec![("name".to_string(), ident.name.clone())],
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
            ExprKind::Member { optional, property, object } => {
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
                    // `stack` on the builtin `Error` is captured by the
                    // runtime at throw time and is read-only.
                    if name.name == "stack"
                        && matches!(
                            self.expr_types.get(&object.span.start),
                            Some(Type::Error)
                        )
                    {
                        self.error_coded(expr.span, "E3017", Vec::new());
                        return None;
                    }
                    // `length` / `size` are read-only on the builtin
                    // containers and strings — but a user type may
                    // declare a field with one of those names, and
                    // that field is assignable.
                    if (name.name == "length" || name.name == "size")
                        && !self.receiver_declares_field(object, &name.name)
                    {
                        self.error_coded(
                            expr.span,
                            "E3011",
                            vec![("name".to_string(), name.name.clone())],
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
            self.error_coded(
                span,
                "E3006",
                vec![("found".to_string(), ty.to_string())],
            );
            return ((**inner).clone(), false);
        }
        if optional {
            self.error_coded(
                span,
                "E3007",
                vec![("found".to_string(), ty.to_string())],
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
        // Static member access through a class name: `Counter.count`,
        // `Stack.create` — the class name is not a value, so it is
        // resolved here instead of by `check_expr`.
        if let ExprKind::Identifier(ident) = &object.kind {
            if self.lookup(&ident.name).is_none()
                && (self.class_decls.contains_key(&ident.name)
                    || self.value_decls.contains_key(&ident.name))
            {
                let class_name = ident.name.clone();
                self.expr_types
                    .insert(object.span.start, Type::Named(class_name.clone(), Vec::new()));
                return match property {
                    MemberProperty::Identifier(member) => {
                        self.static_member_type(&class_name, &member.name, span)
                    }
                    MemberProperty::Computed(index) => {
                        self.check_expr(index);
                        self.error(span, "static members are accessed by name");
                        Type::Never
                    }
                };
            }
        }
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

    /// The type of a static field or method of a class.
    fn static_member_type(&mut self, class_name: &str, member: &str, span: Span) -> Type {
        // Phase 9: statics of a value type.
        if self.value_decls.contains_key(class_name) {
            let Some(info) = self.value_info(class_name) else {
                return Type::Never;
            };
            if let Some((_, field_ty)) = info.static_fields.iter().find(|(n, _)| n == member) {
                return field_ty.clone();
            }
            if let Some(sig) = info.statics.get(member) {
                return sig.as_type();
            }
            self.error(
                span,
                format!("value type `{class_name}` has no static member `{member}`"),
            );
            return Type::Never;
        }
        let Some(info) = self.class_info(class_name) else {
            return Type::Never;
        };
        if let Some((_, field_ty)) = info.static_fields.iter().find(|(n, _)| n == member) {
            return field_ty.clone();
        }
        if let Some(sig) = info.statics.get(member) {
            return sig.as_type();
        }
        self.error(span, format!("class `{class_name}` has no static member `{member}`"));
        Type::Never
    }

    fn member_field_type(&mut self, ty: &Type, name: &str, span: Span) -> Type {
        if *ty == Type::Never {
            return Type::Never;
        }
        if let Some(sig) = self.method_signature(ty, name) {
            return sig.as_type();
        }
        match ty {
            Type::Named(type_name, args) => {
                let type_name = type_name.clone();
                let args = args.clone();
                if self.class_decls.contains_key(&type_name)
                    || self.interface_decls.contains_key(&type_name)
                {
                    if let Some(member_ty) = self.try_member_type(ty, name) {
                        return member_ty;
                    }
                    // A static member reached through an instance
                    // (including `this.`): name the fix instead of a
                    // bare "no member" error.
                    if self.class_decls.contains_key(&type_name) {
                        if let Some(info) = self.class_info(&type_name) {
                            if info.statics.contains_key(name)
                                || info.static_fields.iter().any(|(n, _)| n == name)
                            {
                                self.error(
                                    span,
                                    format!(
                                        "`{name}` is a static member of class \
                                         `{type_name}`; access it through the class \
                                         name as `{type_name}.{name}`, not through \
                                         `this` or an instance"
                                    ),
                                );
                                return Type::Never;
                            }
                        }
                    }
                    return self.unknown_member(ty, name, span);
                }
                match type_name.as_str() {
                    "::console" => match name {
                        "log" | "error" | "warn" => {
                            Type::Function(Vec::new(), Box::new(Type::Void))
                        }
                        _ => self.unknown_member(ty, name, span),
                    },
                    "::math" => match name {
                        "PI" | "E" => Type::Float64,
                        _ => match math_signature(name) {
                            Some(_) => math_member_type(name),
                            None => self.unknown_member(ty, name, span),
                        },
                    },
                    "::json" => match name {
                        "parse" => Type::Function(vec![Type::String], Box::new(Type::Never)),
                        "stringify" => {
                            Type::Function(vec![Type::String], Box::new(Type::String))
                        }
                        _ => self.unknown_member(ty, name, span),
                    },
                    _ => self.unknown_member(ty, name, span),
                }
            }
            Type::Union(members) => {
                // A member may be read from a union without narrowing
                // only when every member has it: with the same type,
                // or with literal types (the tag field), whose union
                // is the result.
                let members = members.clone();
                let mut found: Vec<Type> = Vec::new();
                for member in &members {
                    match self.try_member_type(member, name) {
                        Some(member_ty) => found.push(member_ty),
                        None => {
                            self.error(
                                span,
                                format!(
                                    "member `{name}` is not present on every member of \
                                     `{ty}`; narrow the union first (for example with a \
                                     tag check)"
                                ),
                            );
                            return Type::Never;
                        }
                    }
                }
                let first = found[0].clone();
                if found.iter().all(|ty| *ty == first) {
                    return first;
                }
                if found
                    .iter()
                    .all(|ty| matches!(ty, Type::StrLit(_) | Type::BoolLit(_)))
                {
                    return Type::union(found);
                }
                self.error(
                    span,
                    format!(
                        "member `{name}` has different types across the members of `{ty}`; \
                         narrow the union first"
                    ),
                );
                Type::Never
            }
            Type::StrLit(_) => {
                if name == "length" {
                    Type::Int64
                } else {
                    self.unknown_member(ty, name, span)
                }
            }
            Type::TypeVar(name) => {
                self.error(
                    span,
                    format!(
                        "cannot access member `{name}` of the generic type parameter \
                         `{name}`; constrain it or use a concrete type"
                    ),
                );
                Type::Never
            }
            Type::Object(fields) => match fields.iter().find(|(n, _)| n == name) {
                Some((_, field_ty)) => field_ty.clone(),
                None => {
                    self.error_coded(span, "E3015", vec![
                        ("ty".to_string(), ty.to_string()),
                        ("name".to_string(), name.to_string()),
                    ]);
                    Type::Never
                }
            },
            Type::Error => {
                if name == "message" || name == "stack" {
                    Type::String
                } else {
                    self.error(span, format!("`Error` has no field `{name}`"));
                    Type::Never
                }
            }
            // Phase 9: fields of a value type (methods were resolved
            // by `method_signature` above).
            Type::ValueStruct(type_name, fields) => {
                match fields.iter().find(|(n, _)| n == name) {
                    Some((_, field_ty)) => field_ty.clone(),
                    None => {
                        // A static member reached through an instance.
                        if let Some(info) = self.value_infos.get(type_name) {
                            if info.statics.contains_key(name)
                                || info.static_fields.iter().any(|(n, _)| n == name)
                            {
                                self.error(
                                    span,
                                    format!(
                                        "`{name}` is a static member of value type \
                                         `{type_name}`; access it through the type \
                                         name as `{type_name}.{name}`"
                                    ),
                                );
                                return Type::Never;
                            }
                        }
                        self.unknown_member(ty, name, span)
                    }
                }
            }
            // Phase 9: field access through a pointer to a value
            // type — the C `->` — inside `unsafe {}` only.
            Type::Pointer(inner) => {
                if self.unsafe_depth == 0 {
                    self.error(
                        span,
                        "accessing a field through a raw pointer is only allowed \
                         inside `unsafe {}`",
                    );
                }
                match &**inner {
                    Type::ValueStruct(_, fields) => {
                        match fields.iter().find(|(n, _)| n == name) {
                            Some((_, field_ty)) => field_ty.clone(),
                            None => self.unknown_member(ty, name, span),
                        }
                    }
                    _ => {
                        self.error(
                            span,
                            format!("cannot access field `{name}` through `{ty}`"),
                        );
                        Type::Never
                    }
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
            _ => self.unknown_member(ty, name, span),
        }
    }

    fn unknown_member(&mut self, ty: &Type, name: &str, span: Span) -> Type {
        self.error_coded(span, "E3016", vec![
            ("ty".to_string(), ty.to_string()),
            ("name".to_string(), name.to_string()),
        ]);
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
            // Phase 9: indexing a raw pointer (`p[i]`) or a `cstr`
            // (byte access) — `unsafe {}` only, no bounds checks,
            // exactly as in C.
            Type::Pointer(inner) => {
                if self.unsafe_depth == 0 {
                    self.error(
                        span,
                        "indexing a raw pointer is only allowed inside `unsafe {}`",
                    );
                }
                if !index_ty.is_integer() && *index_ty != Type::Never {
                    self.error(
                        span,
                        format!("pointer index must be an integer, found `{index_ty}`"),
                    );
                }
                (**inner).clone()
            }
            Type::CString => {
                if self.unsafe_depth == 0 {
                    self.error(
                        span,
                        "indexing a `cstr` is only allowed inside `unsafe {}`",
                    );
                }
                if !index_ty.is_integer() && *index_ty != Type::Never {
                    self.error(
                        span,
                        format!("`cstr` index must be an integer, found `{index_ty}`"),
                    );
                }
                Type::UInt8
            }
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
            Type::Named(..) => match &index.kind {
                ExprKind::Literal(Literal::String(key)) => {
                    let key = key.clone();
                    self.member_field_type(ty, &key, span)
                }
                _ => {
                    self.error(
                        span,
                        "a class or interface value can only be indexed with a literal key",
                    );
                    Type::Never
                }
            },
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
            type_params: Vec::new(),
            is_async: false,
        };
        let req = |ty: Type| (ty, false, false);
        let opt = |ty: Type| (ty, true, false);
        match ty {
            // Phase 9: methods declared on a value type (info is
            // built when the type is resolved, so it is present).
            Type::ValueStruct(type_name, _) => self
                .value_infos
                .get(type_name)
                .and_then(|info| info.methods.get(name))
                .cloned(),
            // Phase 8: channels. `receive` returns a promise for the
            // next value (`T?` — null once closed and drained).
            Type::Named(named, args) if named == "Channel" && args.len() == 1 => {
                let elem = args[0].clone();
                match name {
                    "send" => Some(sig(vec![req(elem)], Type::Void)),
                    "receive" => Some(sig(
                        Vec::new(),
                        Type::Named(
                            "Promise".to_string(),
                            vec![Type::nullable(elem)],
                        ),
                    )),
                    "close" => Some(sig(Vec::new(), Type::Void)),
                    _ => None,
                }
            }
            Type::String | Type::StringView | Type::StrLit(_) => match name {
                "charAt" => Some(sig(vec![req(Type::Int64)], Type::String)),
                "at" => Some(sig(
                    vec![req(Type::Int64)],
                    Type::nullable(Type::String),
                )),
                // Phase 11 (gap A-1): JS `codePointAt`, in the
                // code-point index units every string operation in
                // this language uses; null when out of range.
                "codePointAt" => Some(sig(
                    vec![req(Type::Int64)],
                    Type::nullable(Type::Int64),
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
                "replace" | "replaceAll" => Some(sig(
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
            // Phase 11 (gaps A-1/A-3): the char32 toolkit. The
            // language has no casts, so `codePoint` is the typed
            // bridge from a character to its code point value (the
            // reverse bridge is `String.fromCodePoint`); the two
            // classification methods mirror Rust's
            // `char::is_alphabetic` / `char::is_alphanumeric`, which
            // the ported lexer must match exactly.
            Type::Char32 => match name {
                "codePoint" => Some(sig(Vec::new(), Type::Int64)),
                "isAlphabetic" | "isAlphanumeric" => Some(sig(Vec::new(), Type::Bool)),
                "toString" => Some(sig(Vec::new(), Type::String)),
                _ => None,
            },
            ty if ty.is_primitive() => match name {
                "toString" => Some(sig(Vec::new(), Type::String)),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Element types `Array.sort()` can order without a comparator:
/// numbers, booleans, characters and strings (the same types the
/// `<`/`>` operators accept).
fn is_comparable_type(ty: &Type) -> bool {
    ty.is_numeric()
        || matches!(
            ty,
            Type::Bool
                | Type::BoolLit(_)
                | Type::Char32
                | Type::String
                | Type::StringView
                | Type::StrLit(_)
        )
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

/// The identifier a pattern binds directly, or an empty string for a
/// destructuring pattern (used for signature parameter names).
fn pattern_name(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Identifier(ident) => ident.name.clone(),
        _ => String::new(),
    }
}

/// The first identifier a pattern binds (for error messages).
fn pattern_first_name(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Identifier(ident) => ident.name.clone(),
        Pattern::Array(elements) => elements
            .iter()
            .find_map(|element| match element {
                PatternElem::Pattern { pattern, .. } => Some(pattern_first_name(pattern)),
                PatternElem::Rest(inner) => Some(pattern_first_name(inner)),
                PatternElem::Hole => None,
            })
            .unwrap_or_else(|| "value".to_string()),
        Pattern::Object(properties) => properties
            .iter()
            .find_map(|property| match property {
                PatternProp::Field { pattern, .. } => Some(pattern_first_name(pattern)),
                PatternProp::Rest(ident) => Some(ident.name.clone()),
            })
            .unwrap_or_else(|| "value".to_string()),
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
        "floor" | "ceil" | "round" | "abs" | "sqrt" | "trunc" | "sign" | "exp"
        | "log" | "log2" | "log10" | "sin" | "cos" | "tan" | "asin" | "acos"
        | "atan" | "sinh" | "cosh" | "tanh" | "cbrt" => Some((1, Some(1))),
        "pow" | "atan2" | "hypot" => Some((2, Some(2))),
        "random" => Some((0, Some(0))),
        "max" | "min" => Some((1, None)),
        "PI" | "E" => None,
        _ => None,
    }
}

fn math_member_type(name: &str) -> Type {
    match name {
        "random" => Type::Function(Vec::new(), Box::new(Type::Float64)),
        "pow" | "max" | "min" | "atan2" | "hypot" => Type::Function(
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
    /// Check a callback argument of a higher-order builtin method.
    /// `provided` lists the types of the arguments the method passes
    /// to the callback, in order. The callback may declare fewer
    /// parameters than the method passes (the rest are simply not
    /// bound, as in JS); it may declare more only when the extra
    /// parameters are arrow/function-literal parameters with default
    /// values (codegen fills those). Each declared parameter must
    /// accept the value passed at its position. Returns the callback's
    /// declared parameter types and its (inferred or annotated) return
    /// type, or `None` when an error was already reported.
    fn check_callback_arg(
        &mut self,
        expr: &Expr,
        provided: &[Type],
        method: &str,
    ) -> Option<(Vec<Type>, Type)> {
        let (param_tys, ret) = match &expr.kind {
            ExprKind::ArrowFunction { params, return_type, body, is_async } => {
                let ty = self.check_arrow_ctx(
                    params,
                    return_type.as_ref(),
                    body,
                    Some(provided),
                    None,
                    expr.span,
                    *is_async,
                );
                self.expr_types.insert(expr.span.start, ty.clone());
                let Type::Function(params, ret) = ty else { return None };
                (params, (*ret).clone())
            }
            ExprKind::Function(function) => {
                let ty = self.check_function_ctx(function, Some(provided), None, false);
                self.expr_types.insert(expr.span.start, ty.clone());
                let Type::Function(params, ret) = ty else { return None };
                (params, (*ret).clone())
            }
            _ => {
                let ty = self.check_expr(expr);
                match FnSig::from_type(&ty) {
                    Some(sig) => (
                        sig.params.iter().map(|param| param.ty.clone()).collect(),
                        sig.ret,
                    ),
                    None => {
                        if ty != Type::Never {
                            self.error(
                                expr.span,
                                format!(
                                    "`.{method}` expects a callback function, found `{ty}`"
                                ),
                            );
                        }
                        return None;
                    }
                }
            }
        };
        if param_tys.len() > provided.len() {
            let extras_have_defaults = match &expr.kind {
                ExprKind::ArrowFunction { params, .. } => params[provided.len()..]
                    .iter()
                    .all(|param| param.default.is_some()),
                ExprKind::Function(function) => function.params[provided.len()..]
                    .iter()
                    .all(|param| param.default.is_some()),
                _ => false,
            };
            if !extras_have_defaults {
                self.error(
                    expr.span,
                    format!(
                        "this callback declares {} parameter(s), but `.{method}` passes \
                         only {}; remove the extra parameter(s) or give them default values",
                        param_tys.len(),
                        provided.len()
                    ),
                );
                return None;
            }
        }
        for (index, declared) in param_tys.iter().enumerate().take(provided.len()) {
            if !self.arg_assignable(&provided[index], declared) {
                self.error_coded(
                    expr.span,
                    "E3001",
                    vec![
                        ("context".to_string(), "callback parameter: ".to_string()),
                        ("expected".to_string(), declared.to_string()),
                        ("found".to_string(), provided[index].to_string()),
                    ],
                );
            }
        }
        Some((param_tys, ret))
    }

    /// The plain (non-spread) argument expressions of a call to a
    /// higher-order builtin method, with arity checked against the
    /// allowed counts. Returns `None` when an error was reported.
    fn builtin_call_args<'a>(
        &mut self,
        arguments: &'a [CallArgument],
        method: &str,
        counts: &[usize],
        span: Span,
    ) -> Option<Vec<&'a Expr>> {
        let min = *counts.iter().min().unwrap_or(&0);
        let max = *counts.iter().max().unwrap_or(&0);
        if arguments.len() < min {
            self.error_coded(
                span,
                "E3004",
                vec![
                    ("expected".to_string(), min.to_string()),
                    ("found".to_string(), arguments.len().to_string()),
                ],
            );
            return None;
        }
        if arguments.len() > max {
            self.error_coded(
                span,
                "E3005",
                vec![
                    ("expected".to_string(), max.to_string()),
                    ("found".to_string(), arguments.len().to_string()),
                ],
            );
            return None;
        }
        let mut exprs = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expr) => exprs.push(expr),
                CallArgument::Spread(expr) => {
                    self.check_expr(expr);
                    self.error(
                        expr.span,
                        format!("spread is not allowed as an argument to `.{method}`"),
                    );
                    return None;
                }
            }
        }
        Some(exprs)
    }

    /// Higher-order builtin methods whose signatures depend on the
    /// callback's own type (`Array.map` and friends, `Map`/`Set`
    /// `forEach`). These cannot be expressed as a fixed `FnSig` in
    /// the builtin method table, so they are checked here. Returns
    /// the call's result type, or `None` when `name` is not one of
    /// these methods for this receiver.
    fn check_higher_order_method(
        &mut self,
        receiver: &Type,
        name: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Option<Type> {
        let is_higher_order = match receiver {
            Type::Array(_) => matches!(
                name,
                "map" | "filter" | "forEach" | "find" | "findIndex" | "some" | "every"
                    | "reduce" | "sort"
            ),
            Type::Map(..) | Type::Set(_) => name == "forEach",
            _ => false,
        };
        if !is_higher_order {
            return None;
        }
        // The method exists; a `None` from the inner check means an
        // error was already reported, so the call's type is `Never`
        // (and the regular method table must not report the method
        // as missing as well).
        Some(
            self.check_higher_order_method_inner(receiver, name, arguments, span)
                .unwrap_or(Type::Never),
        )
    }

    fn check_higher_order_method_inner(
        &mut self,
        receiver: &Type,
        name: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Option<Type> {
        match receiver {
            Type::Array(elem) => {
                let elem = (**elem).clone();
                let by_value_index = [elem.clone(), Type::Int64];
                match name {
                    "map" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        let (_, ret) = self.check_callback_arg(args[0], &by_value_index, name)?;
                        if ret == Type::Void {
                            self.error(
                                args[0].span,
                                "the `map` callback must return a value; \
                                 use `forEach` to run a callback for its side effects",
                            );
                            return Some(Type::Never);
                        }
                        Some(Type::Array(Box::new(ret)))
                    }
                    "filter" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        let (_, ret) = self.check_callback_arg(args[0], &by_value_index, name)?;
                        self.require_bool(&ret, args[0].span, "`filter` callback return value");
                        Some(Type::Array(Box::new(elem)))
                    }
                    "forEach" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        self.check_callback_arg(args[0], &by_value_index, name)?;
                        Some(Type::Void)
                    }
                    "find" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        let (_, ret) = self.check_callback_arg(args[0], &by_value_index, name)?;
                        self.require_bool(&ret, args[0].span, "`find` callback return value");
                        Some(Type::nullable(elem))
                    }
                    "findIndex" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        let (_, ret) = self.check_callback_arg(args[0], &by_value_index, name)?;
                        self.require_bool(&ret, args[0].span, "`findIndex` callback return value");
                        Some(Type::Int64)
                    }
                    "some" | "every" => {
                        let args = self.builtin_call_args(arguments, name, &[1], span)?;
                        let (_, ret) = self.check_callback_arg(args[0], &by_value_index, name)?;
                        self.require_bool(&ret, args[0].span, &format!("`{name}` callback return value"));
                        Some(Type::Bool)
                    }
                    "reduce" => {
                        let args = self.builtin_call_args(arguments, name, &[1, 2], span)?;
                        if args.len() == 2 {
                            // The accumulator type U is the type of
                            // the initial value; the callback is then
                            // checked against (acc: U, value: T,
                            // index: int) => U.
                            let acc_ty = self.check_expr(args[1]);
                            let provided = [acc_ty.clone(), elem, Type::Int64];
                            let (_, ret) =
                                self.check_callback_arg(args[0], &provided, name)?;
                            self.require_assignable(
                                &ret,
                                &acc_ty,
                                args[0].span,
                                "`reduce` callback return value",
                            );
                            Some(acc_ty)
                        } else {
                            // No initial value: the first element is
                            // the accumulator, so U = T.
                            let provided = [elem.clone(), elem.clone(), Type::Int64];
                            let (_, ret) =
                                self.check_callback_arg(args[0], &provided, name)?;
                            self.require_assignable(
                                &ret,
                                &elem,
                                args[0].span,
                                "`reduce` callback return value",
                            );
                            Some(elem)
                        }
                    }
                    "sort" => {
                        let args = self.builtin_call_args(arguments, name, &[0, 1], span)?;
                        if args.is_empty() {
                            if !is_comparable_type(&elem) {
                                self.error(
                                    span,
                                    format!(
                                        "`.sort` without a comparator needs comparable \
                                         elements, found `{elem}`; pass a comparator \
                                         `(a, b) => ...` returning an integer"
                                    ),
                                );
                            }
                        } else {
                            let provided = [elem.clone(), elem.clone()];
                            let (_, ret) =
                                self.check_callback_arg(args[0], &provided, name)?;
                            if !ret.is_integer() && ret != Type::Never {
                                self.error_coded(
                                    args[0].span,
                                    "E3001",
                                    vec![
                                        (
                                            "context".to_string(),
                                            "`sort` comparator return value: ".to_string(),
                                        ),
                                        ("expected".to_string(), Type::Int64.to_string()),
                                        ("found".to_string(), ret.to_string()),
                                    ],
                                );
                            }
                        }
                        Some(Type::Array(Box::new(elem)))
                    }
                    _ => None,
                }
            }
            Type::Map(key, value) if name == "forEach" => {
                let provided = [(**value).clone(), (**key).clone()];
                let args = self.builtin_call_args(arguments, name, &[1], span)?;
                self.check_callback_arg(args[0], &provided, name)?;
                Some(Type::Void)
            }
            Type::Set(elem) if name == "forEach" => {
                // As in JS, the second argument repeats the value.
                let provided = [(**elem).clone(), (**elem).clone()];
                let args = self.builtin_call_args(arguments, name, &[1], span)?;
                self.check_callback_arg(args[0], &provided, name)?;
                Some(Type::Void)
            }
            _ => None,
        }
    }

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
                if object_ident.name == "String" && self.is_builtin_named("String", "::string") {
                    return self.check_string_call(&name.name, arguments, span);
                }
                if object_ident.name == "JSON" && self.is_builtin_named("JSON", "::json") {
                    return self.check_json_call(&name.name, type_args, arguments, span);
                }
                if object_ident.name == "Promise" && self.is_builtin_named("Promise", "::promise") {
                    return self.check_promise_call(&name.name, arguments, span);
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
        // `atomic(fn)` (SPEC §7.2): run `fn` with every shared-
        // variable operation mutually exclusive with other `atomic`
        // regions and with single shared operations. The callback
        // must be a synchronous `() => T`; the call's type is `T`.
        if let ExprKind::Identifier(ident) = &callee.kind {
            if ident.name == "atomic"
                && matches!(self.lookup("atomic"), Some(symbol) if symbol.kind == SymbolKind::Builtin)
            {
                self.check_expr(callee);
                if arguments.len() != 1 {
                    self.error(span, "`atomic` takes exactly one callback argument");
                    for argument in arguments {
                        if let CallArgument::Expression(expr) | CallArgument::Spread(expr) =
                            argument
                        {
                            self.check_expr(expr);
                        }
                    }
                    return Type::Never;
                }
                let CallArgument::Expression(arg_expr) = &arguments[0] else {
                    self.check_expr(match &arguments[0] {
                        CallArgument::Spread(expr) => expr,
                        _ => unreachable!(),
                    });
                    self.error(span, "`atomic` does not take a spread argument");
                    return Type::Never;
                };
                if let ExprKind::ArrowFunction { is_async: true, .. } = &arg_expr.kind {
                    self.error(
                        arg_expr.span,
                        "`atomic` callback must be synchronous: an `async` callback \
                         returns before its body runs, so the region would not \
                         cover it",
                    );
                }
                let arg_ty = self.check_expr(arg_expr);
                return match arg_ty {
                    Type::Function(params, ret) if params.is_empty() => *ret,
                    Type::Never => Type::Never,
                    other => {
                        self.error(
                            arg_expr.span,
                            format!("`atomic` expects a `() => T` callback, found `{other}`"),
                        );
                        Type::Never
                    }
                };
            }
        }
        // `super(...)` and `super.method(...)` inside a derived class.
        if matches!(callee.kind, ExprKind::Super) {
            return self.check_super_ctor_call(arguments, span);
        }
        if let ExprKind::Member { object, property: MemberProperty::Identifier(name), .. } =
            &callee.kind
        {
            if matches!(object.kind, ExprKind::Super) {
                return self.check_super_method_call(&name.name, arguments, span);
            }
        }

        // A declared function is validated against its full signature,
        // which (unlike `Type::Function`) knows optional/default/rest
        // parameters. Generic functions go through instantiation.
        if let ExprKind::Identifier(ident) = &callee.kind {
            if let Some(symbol) = self.lookup(&ident.name).cloned() {
                if let Some(sig) = symbol.fn_sig.clone() {
                    self.check_expr(callee);
                    if !sig.type_params.is_empty() {
                        return self.check_generic_call(
                            &sig,
                            symbol.decl_span,
                            type_args,
                            arguments,
                            span,
                        );
                    }
                    if !type_args.is_empty() {
                        self.error(
                            span,
                            format!("`{}` is not a generic function", ident.name),
                        );
                        for arg in type_args {
                            self.resolve_type(arg);
                        }
                    }
                    if optional {
                        self.error_coded(
                            span,
                            "E3013",
                            vec![("found".to_string(), sig.as_type().to_string())],
                        );
                    }
                    // Phase 9: calls to imported C functions follow
                    // the C boundary rules, not the ordinary ones.
                    if self.fn_native_kinds.get(&ident.name) == Some(&NativeKind::C) {
                        return self.check_c_call(&ident.name, &sig, arguments, span);
                    }
                    self.validate_arguments(&sig, arguments, span);
                    return sig.call_ret();
                }
            }
        }
        if !type_args.is_empty() {
            self.error(
                span,
                "generic call type arguments are only supported for generic \
                 functions and builtins such as `JSON.parse<T>`",
            );
            for arg in type_args {
                self.resolve_type(arg);
            }
        }

        // Static method call through a class name.
        if let ExprKind::Member { object, property: MemberProperty::Identifier(name), .. } =
            &callee.kind
        {
            if let ExprKind::Identifier(object_ident) = &object.kind {
                if self.lookup(&object_ident.name).is_none()
                    && (self.class_decls.contains_key(&object_ident.name)
                        || self.value_decls.contains_key(&object_ident.name))
                {
                    let class_name = object_ident.name.clone();
                    self.expr_types.insert(
                        object.span.start,
                        Type::Named(class_name.clone(), Vec::new()),
                    );
                    // Phase 9: statics of a value type resolve the
                    // same way.
                    if self.value_decls.contains_key(&class_name) {
                        let info = self.value_info(&class_name);
                        match info.and_then(|info| info.statics.get(&name.name).cloned()) {
                            Some(sig) => {
                                self.expr_types.insert(callee.span.start, sig.as_type());
                                self.validate_arguments(&sig, arguments, span);
                                return sig.call_ret();
                            }
                            None => {
                                self.error(
                                    callee.span,
                                    format!(
                                        "value type `{class_name}` has no static method `{}`",
                                        name.name
                                    ),
                                );
                                for argument in arguments {
                                    self.check_argument_plain(argument);
                                }
                                return Type::Never;
                            }
                        }
                    }
                    let info = self.class_info(&class_name);
                    match info.and_then(|info| info.statics.get(&name.name).cloned()) {
                        Some(sig) => {
                            self.expr_types.insert(callee.span.start, sig.as_type());
                            self.validate_arguments(&sig, arguments, span);
                            return sig.call_ret();
                        }
                        None => {
                            self.error(
                                callee.span,
                                format!(
                                    "class `{class_name}` has no static method `{}`",
                                    name.name
                                ),
                            );
                            for argument in arguments {
                                self.check_argument_plain(argument);
                            }
                            return Type::Never;
                        }
                    }
                }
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
            if let Some(result) =
                self.check_higher_order_method(&effective, &name.name, arguments, callee.span)
            {
                return if wrap { Type::nullable(result) } else { result };
            }
            if let Some(sig) = self.method_signature(&effective, &name.name) {
                self.expr_types.insert(callee.span.start, sig.as_type());
                self.validate_arguments(&sig, arguments, span);
                return if wrap { Type::nullable(sig.call_ret()) } else { sig.call_ret() };
            }
            if let Some(sig) = self.named_method(&effective, &name.name) {
                self.expr_types.insert(callee.span.start, sig.as_type());
                self.validate_arguments(&sig, arguments, span);
                return if wrap { Type::nullable(sig.call_ret()) } else { sig.call_ret() };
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
                    self.error_coded(
                        span,
                        "E3014",
                        vec![("found".to_string(), callee_ty.to_string())],
                    );
                    ((**inner).clone(), false)
                }
            }
            _ => {
                if optional && callee_ty != Type::Never {
                    self.error_coded(
                        span,
                        "E3013",
                        vec![("found".to_string(), callee_ty.to_string())],
                    );
                }
                (callee_ty.clone(), false)
            }
        };
        self.call_function_type(&effective, arguments, optional, callee, span, wrap)
    }

    /// The parent class type of the class whose member is being
    /// checked (from the top of the `this` stack), if it has one.
    fn current_parent(&mut self) -> Option<(String, Type)> {
        let this_ty = self.this_stack.last()?.clone();
        let Type::Named(class_name, _) = &this_ty else {
            return None;
        };
        let class_name = class_name.clone();
        let info = self.class_info(&class_name)?;
        let map = Self::type_arg_map(
            &info.type_params,
            &match &this_ty {
                Type::Named(_, args) => args.clone(),
                _ => Vec::new(),
            },
        );
        info.extends
            .as_ref()
            .map(|extends| (class_name, Self::subst_type(extends, &map)))
    }

    fn check_super_ctor_call(&mut self, arguments: &[CallArgument], span: Span) -> Type {
        match self.current_parent() {
            Some((_, parent_ty)) => {
                let Type::Named(parent_name, parent_args) = &parent_ty else {
                    unreachable!()
                };
                let parent_name = parent_name.clone();
                let parent_args = parent_args.clone();
                match self.class_info(&parent_name) {
                    Some(info) => {
                        let map = Self::type_arg_map(&info.type_params, &parent_args);
                        let sig = Self::subst_sig(&info.ctor, &map);
                        self.validate_arguments(&sig, arguments, span);
                    }
                    None => {
                        for argument in arguments {
                            self.check_argument_plain(argument);
                        }
                    }
                }
            }
            None => {
                self.error(
                    span,
                    "`super(...)` is only valid in the constructor of a derived class",
                );
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
            }
        }
        Type::Void
    }

    fn check_super_method_call(
        &mut self,
        name: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        match self.current_parent() {
            Some((_, parent_ty)) => {
                match self.named_method(&parent_ty, name) {
                    Some(sig) => {
                        self.validate_arguments(&sig, arguments, span);
                        sig.call_ret()
                    }
                    None => {
                        self.error(
                            span,
                            format!("the parent class has no method `{name}`"),
                        );
                        for argument in arguments {
                            self.check_argument_plain(argument);
                        }
                        Type::Never
                    }
                }
            }
            None => {
                self.error(span, "`super` is only valid inside a derived class");
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                Type::Never
            }
        }
    }

    /// A call to a generic function: type arguments come from the
    /// explicit list or are inferred by unifying parameter types with
    /// argument types. The instantiation is recorded for codegen's
    /// monomorphisation.
    fn check_generic_call(
        &mut self,
        sig: &FnSig,
        decl_span: Option<usize>,
        type_args: &[TypeExpr],
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        let mut subst: HashMap<String, Type> = HashMap::new();
        if !type_args.is_empty() {
            if type_args.len() != sig.type_params.len() {
                self.error(
                    span,
                    format!(
                        "expected {} type argument(s), found {}",
                        sig.type_params.len(),
                        type_args.len()
                    ),
                );
            }
            for (param, arg) in sig.type_params.iter().zip(type_args.iter()) {
                let resolved = self.resolve_type(arg);
                subst.insert(param.clone(), resolved);
            }
        }
        // Check the arguments once, keeping their types for inference
        // and validation.
        let mut arg_tys: Vec<Option<Type>> = Vec::new();
        for argument in arguments {
            match argument {
                CallArgument::Expression(expr) => {
                    arg_tys.push(Some(self.check_expr(expr)));
                }
                CallArgument::Spread(expr) => {
                    let spread_ty = self.check_expr(expr);
                    arg_tys.push(match spread_ty {
                        Type::Array(inner) => Some(*inner),
                        _ => None,
                    });
                }
            }
        }
        if subst.len() < sig.type_params.len() {
            let rest_index = sig.params.iter().position(|param| param.rest);
            for (index, arg_ty) in arg_tys.iter().enumerate() {
                let Some(arg_ty) = arg_ty else { continue };
                let pattern = match rest_index {
                    Some(rest) if index >= rest => match &sig.params[rest].ty {
                        Type::Array(inner) => (**inner).clone(),
                        other => other.clone(),
                    },
                    _ => match sig.params.get(index) {
                        Some(param) => param.ty.clone(),
                        None => continue,
                    },
                };
                self.unify(&pattern, arg_ty, &mut subst);
            }
        }
        let mut complete = true;
        for param in &sig.type_params {
            if !subst.contains_key(param) {
                self.error(
                    span,
                    format!(
                        "cannot infer the type argument `{param}`; write it explicitly, \
                         for example `f<{param}>(...)` with a concrete type"
                    ),
                );
                complete = false;
            }
        }
        if !complete {
            return Type::Never;
        }
        let ordered: Vec<Type> = sig
            .type_params
            .iter()
            .map(|param| subst[param].clone())
            .collect();
        let concrete = Self::subst_sig(sig, &Self::type_arg_map(&sig.type_params, &ordered));
        // Validate arity and argument types against the substituted
        // signature (the arguments were already checked above).
        let rest_index = concrete.params.iter().position(|param| param.rest);
        let required = concrete
            .params
            .iter()
            .take_while(|param| !param.optional && !param.rest)
            .count();
        let plain_count = arguments
            .iter()
            .filter(|arg| matches!(arg, CallArgument::Expression(_)))
            .count();
        // A spread argument supplies a runtime number of arguments,
        // so static arity checks do not apply.
        let has_spread = arguments
            .iter()
            .any(|arg| matches!(arg, CallArgument::Spread(_)));
        if !has_spread && plain_count < required {
            self.error_coded(
                span,
                "E3004",
                vec![
                    ("expected".to_string(), required.to_string()),
                    ("found".to_string(), plain_count.to_string()),
                ],
            );
        }
        if !has_spread && rest_index.is_none() && plain_count > concrete.params.len() {
            self.error_coded(
                span,
                "E3005",
                vec![
                    ("expected".to_string(), concrete.params.len().to_string()),
                    ("found".to_string(), plain_count.to_string()),
                ],
            );
        }
        for (index, (argument, arg_ty)) in arguments.iter().zip(arg_tys.iter()).enumerate() {
            let expected = match rest_index {
                Some(rest) if index >= rest => match &concrete.params[rest].ty {
                    Type::Array(inner) => Some((**inner).clone()),
                    other => Some(other.clone()),
                },
                _ => concrete.params.get(index).map(|param| param.ty.clone()),
            };
            if let (CallArgument::Expression(expr), Some(actual), Some(expected)) =
                (argument, arg_ty, &expected)
            {
                if *actual != Type::Never && !self.arg_assignable(actual, expected) {
                    self.error(
                        expr.span,
                        format!("argument: expected `{expected}`, found `{actual}`"),
                    );
                }
            }
        }
        if let Some(decl_span) = decl_span {
            self.generic_calls.insert(span.start, (decl_span, ordered));
        }
        concrete.call_ret()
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
    fn arg_assignable(&mut self, actual: &Type, expected: &Type) -> bool {
        self.is_assignable(actual, expected)
            || (*expected == Type::String && *actual == Type::StringView)
    }

    /// Phase 9: check a call to an imported C function. C calls
    /// live inside `unsafe {}` and follow C's own argument rules
    /// (SPEC §6: inside the boundary zone, the boundary is C):
    /// integer/float arguments convert between numeric types the
    /// way C converts them, strings materialise as `cstr`, and
    /// pointers convert freely. Variadic functions (per the
    /// libclang registry) accept extra arguments of promotable
    /// types.
    fn check_c_call(
        &mut self,
        merged_name: &str,
        sig: &FnSig,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        if self.unsafe_depth == 0 {
            self.error(
                span,
                "calling a C function is only allowed inside `unsafe {}`; \
                 the call crosses into unchecked C code (SPEC §6)",
            );
        }
        let variadic = self
            .c_functions
            .get(merged_name)
            .map(|info| info.variadic)
            .unwrap_or(false);
        let fixed = sig.params.len();
        if arguments.len() < fixed {
            self.error_coded(span, "E3004", vec![
                ("expected".to_string(), fixed.to_string()),
                ("found".to_string(), arguments.len().to_string()),
            ]);
        }
        if arguments.len() > fixed && !variadic {
            self.error_coded(span, "E3005", vec![
                ("expected".to_string(), fixed.to_string()),
                ("found".to_string(), arguments.len().to_string()),
            ]);
        }
        for (index, argument) in arguments.iter().enumerate() {
            let expr = match argument {
                CallArgument::Expression(expr) => expr,
                CallArgument::Spread(expr) => {
                    self.check_expr(expr);
                    self.error(expr.span, "spread arguments cannot cross into C");
                    continue;
                }
            };
            if index < fixed {
                let param = &sig.params[index];
                let actual = self.check_expr_expected(expr, &param.ty);
                if !self.c_arg_assignable(&actual, &param.ty) {
                    self.error_coded(expr.span, "E3001", vec![
                        ("context".to_string(), "argument: ".to_string()),
                        ("expected".to_string(), param.ty.to_string()),
                        ("found".to_string(), actual.to_string()),
                    ]);
                }
            } else {
                // Variadic tail: C default promotions apply at code
                // generation; the value must be of a promotable kind.
                let actual = self.check_expr(expr);
                let promotable = actual.is_numeric()
                    || actual == Type::Bool
                    || matches!(
                        actual,
                        Type::Pointer(_)
                            | Type::CString
                            | Type::String
                            | Type::StringView
                            | Type::StrLit(_)
                            | Type::ValueStruct(..)
                            | Type::Null
                            | Type::Never
                    );
                if !promotable {
                    self.error(
                        expr.span,
                        format!(
                            "a variadic C argument must be a number, bool, string, \
                             pointer, or value type, found `{actual}`"
                        ),
                    );
                }
            }
        }
        sig.call_ret()
    }

    /// Whether a value may be passed for a C parameter of the given
    /// type, under C's implicit conversion rules.
    fn c_arg_assignable(&mut self, source: &Type, target: &Type) -> bool {
        if self.is_assignable(source, target) {
            return true;
        }
        match (source, target) {
            // C converts between arithmetic types implicitly.
            (s, t) if s.is_numeric() && t.is_numeric() => true,
            (Type::Bool, t) if t.is_numeric() => true,
            // Pointers convert freely at the boundary (the caller is
            // inside `unsafe {}` and vouches for the pointee).
            (Type::Pointer(_), Type::Pointer(_)) => true,
            (Type::Pointer(_), Type::CString) | (Type::CString, Type::Pointer(_)) => true,
            _ => false,
        }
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
        // A spread argument supplies a runtime number of arguments,
        // so static arity checks do not apply.
        let has_spread = arguments
            .iter()
            .any(|arg| matches!(arg, CallArgument::Spread(_)));
        if !has_spread && plain_count < required {
            self.error_coded(
                span,
                "E3004",
                vec![
                    ("expected".to_string(), required.to_string()),
                    ("found".to_string(), plain_count.to_string()),
                ],
            );
        }
        if !has_spread && rest_index.is_none() && plain_count > sig.params.len() {
            self.error_coded(
                span,
                "E3005",
                vec![
                    ("expected".to_string(), sig.params.len().to_string()),
                    ("found".to_string(), plain_count.to_string()),
                ],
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

    /// The `String` builtin namespace (Phase 11, gap A-1): today it
    /// carries only `fromCodePoint`, the JS-shaped way to build a
    /// string from a Unicode code point. An invalid code point is a
    /// runtime `Error` (the JS RangeError), not a compile error.
    fn check_string_call(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        if method != "fromCodePoint" {
            self.error(span, format!("`String` has no function `{method}`"));
            for argument in arguments {
                self.check_argument_plain(argument);
            }
            return Type::Never;
        }
        if arguments.len() != 1 {
            self.error(
                span,
                "`String.fromCodePoint` called with the wrong number of arguments",
            );
        }
        for argument in arguments {
            match argument {
                CallArgument::Expression(expr) => {
                    let ty = self.check_expr(expr);
                    // Like every index/length parameter in the
                    // string API, the code point is an `int`; a
                    // `char32` is accepted too (it is a code point).
                    if !matches!(ty, Type::Int64 | Type::Char32 | Type::Never) {
                        self.error(
                            expr.span,
                            format!(
                                "`String.fromCodePoint` expects an integer code point, found `{ty}`"
                            ),
                        );
                    }
                }
                CallArgument::Spread(expr) => {
                    self.check_expr(expr);
                    self.error(expr.span, "spread is not allowed here");
                }
            }
        }
        Type::String
    }

    /// Phase 8: `Promise.all` / `Promise.race` / `Promise.resolve`.
    /// Elements of the input array may be promises or plain values
    /// (plain values count as already resolved).
    fn check_promise_call(
        &mut self,
        method: &str,
        arguments: &[CallArgument],
        span: Span,
    ) -> Type {
        let promise_of = |inner: Type| Type::Named("Promise".to_string(), vec![inner]);
        let single_arg = |this: &mut Self| -> Option<Type> {
            if arguments.len() != 1 {
                this.error(
                    span,
                    format!("`Promise.{method}` takes exactly one argument"),
                );
            }
            match arguments.first() {
                Some(CallArgument::Expression(expr)) => Some(this.check_expr(expr)),
                Some(CallArgument::Spread(expr)) => {
                    this.check_expr(expr);
                    this.error(expr.span, "spread is not allowed here");
                    None
                }
                None => None,
            }
        };
        match method {
            "all" | "race" => {
                let Some(arg_ty) = single_arg(self) else {
                    return Type::Never;
                };
                let elem = match &arg_ty {
                    Type::Array(elem) => (**elem).clone(),
                    Type::Never => return Type::Never,
                    other => {
                        self.error(
                            span,
                            format!(
                                "`Promise.{method}` expects an array of promises, found `{other}`"
                            ),
                        );
                        return Type::Never;
                    }
                };
                let value = match &elem {
                    Type::Named(name, args) if name == "Promise" && args.len() == 1 => {
                        args[0].clone()
                    }
                    Type::Never => return Type::Never,
                    other => {
                        self.error(
                            span,
                            format!(
                                "`Promise.{method}` expects an array of promises, found \
                                 an array of `{other}` (wrap values with `Promise.resolve`)"
                            ),
                        );
                        return Type::Never;
                    }
                };
                if method == "all" {
                    promise_of(Type::Array(Box::new(value)))
                } else {
                    promise_of(value)
                }
            }
            "resolve" => {
                let Some(arg_ty) = single_arg(self) else {
                    return Type::Never;
                };
                match &arg_ty {
                    Type::Named(name, _) if name == "Promise" => arg_ty.clone(),
                    Type::Never => Type::Never,
                    other => promise_of(other.clone()),
                }
            }
            _ => {
                self.error(span, format!("`Promise` has no method `{method}`"));
                for argument in arguments {
                    self.check_argument_plain(argument);
                }
                Type::Never
            }
        }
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
            // Phase 9: value types are built with object literals,
            // not `new` (they have no constructor and no identity).
            if self.value_decls.contains_key(&ident.name)
                && self.lookup(&ident.name).is_none()
            {
                self.error(
                    span,
                    format!(
                        "`{}` is a value type; build it with an object literal \
                         (`const v: {} = {{ ... }}`), not with `new`",
                        ident.name, ident.name
                    ),
                );
                for argument in args {
                    self.check_argument_plain(argument);
                }
                return self.value_type(&ident.name).unwrap_or(Type::Never);
            }
            match ident.name.as_str() {
                "Channel" if !self.class_decls.contains_key("Channel")
                    && !self.interface_decls.contains_key("Channel") =>
                {
                    let resolved: Vec<Type> =
                        type_args.iter().map(|arg| self.resolve_type(arg)).collect();
                    if resolved.len() != 1 {
                        self.error(
                            span,
                            "`new Channel` requires one type argument, for example \
                             `new Channel<int>()`",
                        );
                    }
                    if !args.is_empty() {
                        self.error(span, "`new Channel<T>()` takes no arguments");
                        for argument in args {
                            self.check_argument_plain(argument);
                        }
                    }
                    let elem = resolved.into_iter().next().unwrap_or(Type::Never);
                    let ty = Type::Named("Channel".to_string(), vec![elem]);
                    self.expr_types.insert(callee.span.start, ty.clone());
                    return ty;
                }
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
                            // The iterable argument must actually hold
                            // the constructed type's elements: entry
                            // tuples for Map, elements for Set/Array.
                            // Checking it against the expected type also
                            // gives array literals their tuple context
                            // (`new Map<string, int>([["a", 1]])`) —
                            // without this, codegen strides over the
                            // source with a layout the value does not
                            // have, which corrupts memory at runtime.
                            let iterable_ty = match &ty {
                                Type::Map(key, value) => {
                                    Type::Array(Box::new(Type::Tuple(vec![
                                        (**key).clone(),
                                        (**value).clone(),
                                    ])))
                                }
                                Type::Set(elem) => {
                                    Type::Array(Box::new((**elem).clone()))
                                }
                                Type::Array(elem) => {
                                    Type::Array(Box::new((**elem).clone()))
                                }
                                _ => unreachable!(),
                            };
                            for argument in args {
                                match argument {
                                    CallArgument::Expression(expr) if args.len() == 1 => {
                                        let actual =
                                            self.check_expr_expected(expr, &iterable_ty);
                                        self.require_assignable(
                                            &actual,
                                            &iterable_ty,
                                            expr.span,
                                            &format!("`new {}` argument", ident.name),
                                        );
                                    }
                                    CallArgument::Expression(_) => {
                                        self.check_argument_plain(argument);
                                    }
                                    CallArgument::Spread(expr) => {
                                        self.check_expr(expr);
                                        self.error(
                                            expr.span,
                                            format!(
                                                "`new {}` does not take a spread argument",
                                                ident.name
                                            ),
                                        );
                                    }
                                }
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
            // Construction of a declared class: validate the arguments
            // against the (substituted) constructor signature. Type
            // arguments come from the explicit list or are inferred
            // from the constructor arguments.
            if self.class_decls.contains_key(&ident.name) {
                let class_name = ident.name.clone();
                let Some(info) = self.class_info(&class_name) else {
                    return Type::Never;
                };
                let mut subst: HashMap<String, Type> = HashMap::new();
                if !type_args.is_empty() {
                    if type_args.len() != info.type_params.len() {
                        self.error(
                            span,
                            format!(
                                "`{class_name}` expects {} type argument(s), found {}",
                                info.type_params.len(),
                                type_args.len()
                            ),
                        );
                    }
                    for (param, arg) in info.type_params.iter().zip(type_args.iter()) {
                        let resolved = self.resolve_type(arg);
                        subst.insert(param.clone(), resolved);
                    }
                }
                let ctor = Self::subst_sig(&info.ctor, &subst);
                if subst.len() < info.type_params.len() {
                    // Infer the remaining arguments from the arguments
                    // themselves: check them plainly, unify, then
                    // validate against the final signature.
                    let mut arg_tys: Vec<Type> = Vec::new();
                    for argument in args {
                        match argument {
                            CallArgument::Expression(expr) => {
                                arg_tys.push(self.check_expr(expr));
                            }
                            CallArgument::Spread(expr) => {
                                self.check_expr(expr);
                                arg_tys.push(Type::Never);
                            }
                        }
                    }
                    for (index, arg_ty) in arg_tys.iter().enumerate() {
                        if let Some(param) = info.ctor.params.get(index) {
                            self.unify(&param.ty, arg_ty, &mut subst);
                        }
                    }
                    for param in &info.type_params {
                        if !subst.contains_key(param) {
                            self.error(
                                span,
                                format!(
                                    "cannot infer the type argument `{param}` of \
                                     `{class_name}`; write it explicitly, for example \
                                     `new {class_name}<...>(...)`"
                                ),
                            );
                            subst.insert(param.clone(), Type::Never);
                        }
                    }
                    let ordered: Vec<Type> = info
                        .type_params
                        .iter()
                        .map(|param| subst[param].clone())
                        .collect();
                    let concrete = Self::subst_sig(
                        &info.ctor,
                        &Self::type_arg_map(&info.type_params, &ordered),
                    );
                    for (index, (argument, arg_ty)) in
                        args.iter().zip(arg_tys.iter()).enumerate()
                    {
                        if let (CallArgument::Expression(expr), Some(param)) =
                            (argument, concrete.params.get(index))
                        {
                            if *arg_ty != Type::Never
                                && !self.arg_assignable(arg_ty, &param.ty)
                            {
                                self.error(
                                    expr.span,
                                    format!(
                                        "argument: expected `{}`, found `{arg_ty}`",
                                        param.ty
                                    ),
                                );
                            }
                        }
                    }
                    let ty = Type::Named(class_name.clone(), ordered);
                    self.expr_types.insert(callee.span.start, ty.clone());
                    return ty;
                }
                let ordered: Vec<Type> = info
                    .type_params
                    .iter()
                    .map(|param| subst[param].clone())
                    .collect();
                let ty = Type::Named(class_name.clone(), ordered);
                self.expr_types.insert(callee.span.start, ty.clone());
                self.validate_arguments(&ctor, args, span);
                return ty;
            }
            if self.interface_decls.contains_key(&ident.name) {
                self.error(
                    span,
                    format!(
                        "`{}` is an interface; it cannot be constructed with `new`",
                        ident.name
                    ),
                );
                for argument in args {
                    self.check_argument_plain(argument);
                }
                return Type::Never;
            }
            // A capitalised unknown name is kept as a nominal type.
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
                format!("`{callee_ty}` cannot be constructed with `new`"),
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
    // ---------------- Phase 6 ----------------

    #[test]
    fn classes_and_interfaces_check() {
        assert_ok(
            r#"
            interface Shape { area(): float64; name: string }
            class Circle implements Shape {
              radius: float64 = 0;
              name: string = "circle";
              constructor(r: float64) { this.radius = r; }
              area(): float64 { return 3.25 * this.radius * this.radius; }
            }
            const c = new Circle(2.0);
            const s: Shape = c;
            const a: float64 = s.area();
            const n: string = c.name;
            "#,
        );
        // Structural conformance without an implements clause.
        assert_ok(
            r#"
            interface Named { name: string }
            const value: Named = { name: "x" };
            class Thing { name: string = "t"; }
            const thing: Named = new Thing();
            "#,
        );
        assert_err(
            r#"
            interface Shape { area(): float64 }
            class Blob implements Shape { size: int = 0; }
            "#,
            "does not conform",
        );
        assert_err(
            "class A { x: int = 0; } const a = new A(1);",
            "too many arguments",
        );
    }

    #[test]
    fn inheritance_and_super_check() {
        assert_ok(
            r#"
            class Animal {
              name: string = "";
              constructor(n: string) { this.name = n; }
              speak(): string { return "..."; }
            }
            class Dog extends Animal {
              constructor(n: string) { super(n); }
              speak(): string { return "woof " + super.speak(); }
            }
            const d: Animal = new Dog("rex");
            const text: string = d.speak();
            "#,
        );
        assert_err(
            r#"
            class Animal { constructor(n: string) {} }
            class Dog extends Animal { constructor() {} }
            "#,
            "must call `super(...)`",
        );
    }

    #[test]
    fn generic_functions_and_classes_check() {
        assert_ok(
            r#"
            function identity<T>(value: T): T { return value; }
            const n: int = identity(41);
            const s: string = identity<string>("x");
            class Stack<T> {
              items: T[] = [];
              push(v: T): void { this.items.push(v); }
              pop(): T? { return this.items.pop(); }
            }
            const stack = new Stack<int>();
            stack.push(1);
            const top = stack.pop();
            if (top !== null) { const v: int = top; }
            "#,
        );
        assert_err(
            "function identity<T>(value: T): T { return value; } const n: string = identity(41);",
            "expected `string`, found `int64`",
        );
        assert_err(
            "class Stack<T> { items: T[] = []; } const s = new Stack();",
            "cannot infer the type argument",
        );
    }

    #[test]
    fn discriminated_union_narrowing_checks() {
        assert_ok(
            r#"
            type Event =
              | { kind: "message", text: string }
              | { kind: "join", user: string };
            function describe(event: Event): string {
              if (event.kind === "message") {
                return event.text;
              }
              return event.user;
            }
            function viaSwitch(event: Event): string {
              switch (event.kind) {
                case "message": return event.text;
                default: return event.user;
              }
            }
            const e: Event = { kind: "join", user: "sofia" };
            "#,
        );
        assert_err(
            r#"
            type Event =
              | { kind: "message", text: string }
              | { kind: "join", user: string };
            function bad(event: Event): string { return event.text; }
            "#,
            "not present on every member",
        );
    }

    #[test]
    fn switch_exhaustiveness_checks() {
        // Exhaustive without a default: fine, for tag unions, bool,
        // literal unions, and nullable literal unions (with `null`).
        assert_ok(
            r#"
            type Event =
              | { kind: "message", text: string }
              | { kind: "join", user: string };
            function viaSwitch(event: Event): string {
              switch (event.kind) {
                case "message": return event.text;
                case "join": return event.user;
              }
              return "";
            }
            function boolSwitch(b: bool): int {
              switch (b) {
                case true: return 1;
                case false: return 0;
              }
              return -1;
            }
            type Color = "red" | "green" | "blue";
            function colorCode(c: Color): int {
              switch (c) {
                case "red": return 1;
                case "green": return 2;
                case "blue": return 3;
              }
              return 0;
            }
            function maybeCode(c: Color?): int {
              switch (c) {
                case "red": return 1;
                case "green": return 2;
                case "blue": return 3;
                case null: return 0;
              }
              return -1;
            }
            // Non-finite discriminants are not checked.
            function wordSwitch(word: string): int {
              switch (word) {
                case "apple": return 1;
              }
              return 0;
            }
            "#,
        );
        // A partial switch with a default is fine.
        assert_ok(
            r#"
            type Event =
              | { kind: "message", text: string }
              | { kind: "join", user: string };
            function viaSwitch(event: Event): string {
              switch (event.kind) {
                case "message": return event.text;
                default: return event.user;
              }
            }
            "#,
        );
        assert_err(
            r#"
            type Event =
              | { kind: "message", text: string }
              | { kind: "join", user: string };
            function bad(event: Event): string {
              switch (event.kind) {
                case "message": return event.text;
              }
              return "";
            }
            "#,
            "non-exhaustive switch: missing \"join\"",
        );
        assert_err(
            "function bad(b: bool): int { switch (b) { case true: return 1; } return 0; }",
            "non-exhaustive switch: missing false",
        );
        assert_err(
            r#"type Color = "red" | "green" | "blue";
            function bad(c: Color?): int {
              switch (c) {
                case "red": return 1;
                case "green": return 2;
                case "blue": return 3;
              }
              return 0;
            }"#,
            "non-exhaustive switch: missing null",
        );
    }

    #[test]
    fn destructuring_and_rest_check() {
        assert_ok(
            r#"
            const pair: [string, int] = ["a", 1];
            const [label, count] = pair;
            const n: int = count;
            const user = { name: "sofia", score: 10 };
            const { name, score: points } = user;
            const p: int = points;
            function sum(first: int, ...rest: int[]): int {
              let total = first;
              for (const v of rest) { total += v; }
              return total;
            }
            const total: int = sum(1, 2, 3);
            function head([first]: int[]): int { return first; }
            "#,
        );
        assert_err(
            "const [a, b] = 42;",
            "cannot destructure",
        );
    }

    #[test]
    fn statics_and_this_rules() {
        assert_ok(
            r#"
            class Counter {
              static count: int = 0;
              static bump(): int { Counter.count += 1; return Counter.count; }
              value: int = 0;
              inc(): void { this.value += 1; }
            }
            const c: int = Counter.bump();
            "#,
        );
        assert_err("const x = this;", "`this` is only available");
        assert_err(
            "class A { static bad(): int { return this.x; } x: int = 0; }",
            "`this` is only available",
        );
    }

    #[test]
    fn static_members_through_this_are_an_error() {
        // The user's pinned class shape: statics are reached through
        // the class name, never through `this` or an instance.
        assert_ok(
            r#"
            class Xx {
              static aaa: int = 5;
              bbb: string;
              ccc: int = 6;
              constructor() {
                this.bbb = "hello";
                console.log(this.plus());
              }
              plus(): int {
                return Xx.aaa + this.ccc;
              }
            }
            const x = new Xx();
            "#,
        );
        assert_err(
            "class A { static n: int = 1; m(): int { return this.n; } }",
            "is a static member of class `A`; access it through the class name as `A.n`",
        );
        assert_err(
            "class A { static n: int = 1; m(): void { this.n = 2; } }",
            "is a static member of class `A`",
        );
        assert_err(
            "class A { static n: int = 1; } const a = new A(); const v: int = a.n;",
            "is a static member of class `A`",
        );
        // Static fields are writable through the class name.
        assert_ok(
            "class A { static n: int = 1; } A.n = 2; const v: int = A.n;",
        );
    }

    #[test]
    fn field_definite_assignment() {
        // Assigned in the constructor: fine.
        assert_ok("class A { x: string; constructor() { this.x = \"a\"; } }");
        // Never assigned: an error naming the remedies.
        assert_err(
            "class A { x: string; constructor() {} }",
            "field `x` is not definitely assigned in the constructor",
        );
        // No constructor at all: also an error.
        assert_err(
            "class A { x: string; }",
            "field `x` has no initializer and the class has no constructor",
        );
        // Nullable and optional fields may stay unassigned (null).
        assert_ok("class A { x: string?; constructor() {} }");
        assert_ok("class A { x?: string; constructor() {} }");
        assert_ok("class A { x: string?; }");
        // An initializer counts as assignment.
        assert_ok("class A { x: int = 0; }");
        // Assignment in both branches of an if/else counts...
        assert_ok(
            r#"
            class A {
              x: string;
              constructor(flag: bool) {
                if (flag) { this.x = "a"; } else { this.x = "b"; }
              }
            }
            "#,
        );
        // ...assignment in only one branch does not.
        assert_err(
            r#"
            class A {
              x: string;
              constructor(flag: bool) {
                if (flag) { this.x = "a"; }
              }
            }
            "#,
            "not definitely assigned",
        );
        // Assignment inside a loop body does not count (it may not run).
        assert_err(
            r#"
            class A {
              x: string;
              constructor() {
                for (let i = 0; i < 1; i++) { this.x = "a"; }
              }
            }
            "#,
            "not definitely assigned",
        );
        // Inherited fields are the parent constructor's business.
        assert_ok(
            r#"
            class P { x: string; constructor() { this.x = "p"; } }
            class C extends P { y: int = 1; constructor() { super(); } }
            "#,
        );
    }

    #[test]
    fn method_return_types_infer_like_functions() {
        // An unannotated method's return type is inferred, and other
        // methods may call it regardless of declaration order.
        assert_ok(
            r#"
            class Calc {
              a(): int { return this.b() + 1; }
              b() { return 41; }
            }
            const c = new Calc();
            const v: int = c.b();
            "#,
        );
    }

    #[test]
    fn stringview_assigns_to_string() {
        // A view may be copied into an owned string (e.g. a slice
        // result stored in a string variable or field).
        assert_ok(
            r#"
            let s = "abcdef";
            s = s.slice(1, 3);
            const t: string = "hello".slice(0, 2);
            class Holder { text: string = ""; set(v: string): void { this.text = v; } }
            const h = new Holder();
            h.set("xyz".slice(0, 1));
            "#,
        );
    }

    #[test]
    fn user_size_field_is_assignable_but_builtin_length_is_not() {
        assert_ok(
            r#"
            class Style { size: int; constructor(size: int) { this.size = size; } }
            const st = new Style(3);
            st.size = 9;
            "#,
        );
        assert_err("const a = [1, 2]; a.length = 5;", "read-only");
        assert_err(
            "const m = new Map<string, int>(); m.size = 5;",
            "read-only",
        );
    }

    #[test]
    fn spread_call_arity_is_dynamic() {
        // A spread supplies a runtime number of arguments, so the
        // static too-few/too-many checks do not fire.
        assert_ok(
            r#"
            function sum(first: int, ...rest: int[]): int { return first; }
            const v = sum(...[5, 6]);
            const w = sum(1, ...[2, 3]);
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

    // ---------------- higher-order array methods ----------------

    #[test]
    fn map_callback_types_come_from_the_element_type() {
        // SPEC §3.3's example line, verbatim.
        assert_ok("const nums = [1, 2, 3]; const doubled = nums.map(x => x * 2);");
        // One- and two-parameter callbacks both type-check.
        assert_ok("const nums = [1, 2, 3]; const a = nums.map(x => x * 2); const b = nums.map((x, i) => x + i);");
        // The callback's return type becomes the result element type.
        assert_ok("const words = [\"a\", \"bb\"]; const lens: int[] = words.map(w => w.length);");
        assert_err(
            "const nums = [1, 2, 3]; const ss: string[] = nums.map(x => x * 2);",
            "expected `Array<string>`, found `Array<int64>`",
        );
        // Annotated callback parameters must match the element type.
        assert_err(
            "const nums = [1, 2, 3]; nums.map((x: string) => x);",
            "callback parameter: expected `string`, found `int64`",
        );
        // The argument must be a function.
        assert_err(
            "const nums = [1, 2, 3]; nums.map(42);",
            "`.map` expects a callback function, found `int64`",
        );
        // A callback declaring more parameters than the method
        // supplies (without defaults) is an error.
        assert_err(
            "const nums = [1, 2, 3]; nums.map((x, i, extra) => x);",
            "this callback declares 3 parameter(s), but `.map` passes only 2",
        );
        assert_ok("const nums = [1, 2, 3]; const r = nums.map((x, i, extra = 5) => x + extra);");
        // A void callback is a mistake for map (forEach exists).
        assert_err(
            "const nums = [1, 2, 3]; nums.map(x => { console.log(x); });",
            "the `map` callback must return a value; use `forEach`",
        );
    }

    #[test]
    fn predicate_callbacks_must_return_bool() {
        assert_ok("const nums = [1, 2, 3]; const big = nums.filter(x => x > 1);");
        assert_err(
            "const nums = [1, 2, 3]; nums.filter(x => x);",
            "`filter` callback return value must be `bool`, found `int64`",
        );
        assert_err(
            "const nums = [1, 2, 3]; nums.some(x => x);",
            "`some` callback return value must be `bool`, found `int64`",
        );
        assert_ok("const nums = [1, 2, 3]; const f = nums.find(x => x > 1); const v: int = f ?? -1;");
        // find's result is nullable.
        assert_err(
            "const nums = [1, 2, 3]; const v: int = nums.find(x => x > 1);",
            "expected `int64`, found `int64?`",
        );
        assert_ok("const nums = [1, 2, 3]; const i: int = nums.findIndex(x => x > 1);");
    }

    #[test]
    fn reduce_infers_the_accumulator_from_the_initial_value() {
        assert_ok("const nums = [1, 2, 3]; const sum: int = nums.reduce((acc, x) => acc + x, 0);");
        // A different accumulator type than the element type.
        assert_ok("const nums = [1, 2, 3]; const s: string = nums.reduce((acc, x) => acc + x.toString(), \"\");");
        // Without an initial value the accumulator is the element type.
        assert_ok("const nums = [1, 2, 3]; const sum: int = nums.reduce((acc, x) => acc + x);");
        assert_err(
            "const nums = [1, 2, 3]; const s = nums.reduce((acc, x) => \"s\", 0);",
            "`reduce` callback return value: expected `int64`, found `string`",
        );
        assert_err(
            "const nums = [1, 2, 3]; const s: string = nums.reduce((acc, x) => acc + x, 0);",
            "initializer for `s`: expected `string`, found `int64`",
        );
        assert_err(
            "const nums = [1, 2, 3]; nums.reduce((acc: string, x) => acc, 0);",
            "callback parameter: expected `string`, found `int64`",
        );
    }

    #[test]
    fn sort_and_for_each_typing() {
        assert_ok("const nums = [3, 1, 2]; const s = nums.sort();");
        assert_ok("const words = [\"b\", \"a\"]; const s = words.sort();");
        assert_ok("const nums = [3, 1, 2]; const s = nums.sort((a, b) => b - a);");
        assert_err(
            "const nums = [3, 1, 2]; nums.sort((a, b) => \"x\");",
            "`sort` comparator return value: expected `int64`, found `string`",
        );
        assert_ok("const nums = [1, 2, 3]; nums.forEach(x => { console.log(x); });");
        // forEach returns void; its result cannot be used.
        assert_err(
            "const nums = [1, 2, 3]; const v: int = nums.forEach(x => { console.log(x); });",
            "expected `int64`, found `void`",
        );
        // Chained calls keep flowing types.
        assert_ok("const nums = [1, 2, 3]; const r: int[] = nums.map(x => x * 2).filter(x => x > 2);");
    }

    #[test]
    fn constructor_iterable_arguments_are_checked() {
        // Inline entry literals get their tuple context from the
        // constructed Map type.
        assert_ok("const m = new Map<string, int>([[\"a\", 1], [\"b\", 2]]);");
        assert_ok("const es: [string, int][] = [[\"a\", 1]]; const m = new Map<string, int>(es);");
        assert_ok("const s = new Set<string>([\"a\", \"b\"]);");
        assert_ok("const a = new Array<int>([1, 2, 3]);");
        // An array of arrays is not an array of entry tuples: codegen
        // would stride over it with the tuple layout and corrupt
        // memory, so the checker must reject it.
        assert_err(
            "const es: int[][] = [[1, 2]]; const m = new Map<int, int>(es);",
            "`new Map` argument: expected `Array<[int64, int64]>`, found `Array<Array<int64>>`",
        );
        assert_err(
            "const m = new Map<string, int>([[\"a\", \"x\"]]);",
            "expected `int64`, found `string`",
        );
        assert_err(
            "const s = new Set<int>([\"a\"]);",
            "expected `int64`, found `string`",
        );
        assert_err(
            "const a = new Array<string>([1, 2]);",
            "expected `string`, found `int64`",
        );
        assert_err(
            "const xs = [1, 2]; const s = new Set<string>(xs);",
            "`new Set` argument: expected `Array<string>`, found `Array<int64>`",
        );
        assert_err(
            "const s = new Set<int>(...[1, 2]);",
            "`new Set` does not take a spread argument",
        );
    }

    #[test]
    fn map_set_for_each_and_replace_all_typing() {
        assert_ok("const m = new Map<string, int>(); m.forEach((v, k) => console.log(k, v));");
        assert_ok("const s = new Set<string>(); s.forEach(v => console.log(v));");
        assert_err(
            "const m = new Map<string, int>(); m.forEach((v: string, k) => console.log(v));",
            "callback parameter: expected `string`, found `int64`",
        );
        assert_ok("const s: string = \"a-a\".replaceAll(\"a\", \"o\");");
        assert_err(
            "const s = \"a-a\".replaceAll(1, \"o\");",
            "expected `string`, found `int64`",
        );
    }
}
