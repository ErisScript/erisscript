//! ErisScript MIR (PLAN.md Phase 7.5): a light control-flow-graph
//! intermediate representation between the checker and LLVM codegen.
//!
//! The pipeline is now: checked AST -> MIR (this crate) -> LLVM
//! (eris-codegen). Codegen consumes MIR only; it never walks the AST.
//!
//! Shape:
//! - A program is a set of declarations (functions, classes,
//!   interfaces, aliases — transcribed into MIR-owned data) plus one
//!   body per function-like construct (functions, methods,
//!   constructors, closures, the synthetic `main`, and small bodies
//!   for parameter defaults and field/static initializers).
//! - A body is a list of basic blocks. Each block holds a sequence of
//!   statements and ends in an explicit terminator (goto / branch /
//!   return / throw / setjmp / unreachable). Control flow that the AST
//!   nests (loops, short-circuit operators, ternary, `??`, `?.`,
//!   switch, try/catch) is explicit block edges here.
//! - Values are MIR locals with static types. Every operand of every
//!   operation is a local; there are no nested expression trees.
//! - Ownership is explicit: producing a heap value yields an owned
//!   reference held by a local, and the points where the old codegen
//!   retained/released values (scope exits, statement temporary
//!   frames, call-argument cleanup, branch-result merges) appear as
//!   explicit `Retain` / `Release` statements in the block stream, so
//!   a later pass (Phase 10) can see and optimise them. A statement
//!   that *consumes* its source (a store, a return, a throw, an
//!   element store) is marked as such by the lowering never emitting
//!   a release for the consumed local.
//! - Exceptions keep the setjmp/longjmp mechanism: a `try` becomes a
//!   `Setjmp` terminator (handler push + setjmp, branching to the
//!   body or the landing pad), `finally` bodies are inlined along
//!   every exit path by the lowering (exactly where the old codegen
//!   generated them), and a throw site emits the scope/temporary
//!   cleanup of the landing try before its `Throw` terminator, so
//!   what a throw must release is visible per path.

use eris_checker::Type;
use eris_lexer::Span;
use eris_parser::{
    AssignmentOperator, BinaryOperator, InterfaceDecl, TypeAlias, TypeExpr, UnaryOperator,
    UpdateOperator,
};
use std::collections::HashMap;
use std::fmt::Write as _;

pub mod async_lower;
pub mod lower;
pub mod rc_opt;
pub mod types;

pub use lower::lower_program;
pub use lower::lower_program_raw;

pub type LocalId = usize;
pub type BlockId = usize;
pub type BodyId = usize;

/// A lowering/codegen-style diagnostic, shaped like
/// `eris_codegen::CodegenError` so the CLI renders it identically.
#[derive(Debug, Clone, PartialEq)]
pub struct MirError {
    pub code: &'static str,
    pub args: Vec<(String, String)>,
    pub help: Option<String>,
    pub note: Option<String>,
    pub message: String,
    pub span: Span,
}

impl MirError {
    pub fn msg(span: Span, message: impl Into<String>) -> Self {
        Self::new(message, span)
    }

    pub fn new(message: impl Into<String>, span: Span) -> Self {
        MirError {
            code: "E4000",
            args: Vec::new(),
            help: None,
            note: None,
            message: message.into(),
            span,
        }
    }

    pub fn unsupported(span: Span, what: &str) -> Self {
        MirError::new(format!("not supported yet: {what}"), span)
    }
}

pub type MResult<T> = Result<T, MirError>;

pub fn err<T>(span: Span, message: impl Into<String>) -> MResult<T> {
    Err(MirError::new(message, span))
}

pub fn unsupported<T>(span: Span, what: &str) -> MResult<T> {
    Err(MirError::unsupported(span, what))
}

// ======================================================================
// Program-level declarations
// ======================================================================

#[derive(Debug, Clone)]
pub struct MirProgram {
    pub span: Span,
    /// All function-like bodies, indexed by `BodyId`.
    pub bodies: Vec<MirBody>,
    /// AST span start of a `Function` node (or of an arrow/function
    /// expression) -> its body.
    pub body_by_span: HashMap<usize, BodyId>,
    /// Function declarations (top-level and nested), indexed by the
    /// `decl` fields used in call ops.
    pub fn_decls: Vec<MirFnDecl>,
    /// AST span start of a function declaration -> index in fn_decls.
    pub fn_decl_by_span: HashMap<usize, usize>,
    pub classes: Vec<MirClass>,
    pub class_by_name: HashMap<String, usize>,
    pub interfaces: Vec<InterfaceDecl>,
    pub aliases: Vec<TypeAlias>,
    /// The synthetic main body (top-level statements).
    pub main: BodyId,
    /// Top-level variables pre-created as globals (identifier
    /// patterns only), in declaration order.
    pub globals: Vec<MirGlobal>,
    /// Phase 8: (class, field) static fields that more than one
    /// task can touch; filled by the shared analysis.
    pub shared_statics: Vec<(String, String)>,
    /// Phase 9: imported C functions by merged declaration name
    /// (the checker's table): the C symbol to call and whether the
    /// function is variadic.
    pub c_functions: HashMap<String, eris_checker::CFnInfo>,
    /// Phase 9: declared value types by name, with their resolved
    /// fields (the checker's table).
    pub value_types: HashMap<String, Vec<(String, Type)>>,
}

#[derive(Debug, Clone)]
pub struct MirGlobal {
    pub name: String,
    pub ty: Type,
    pub span: Span,
    /// Phase 8: the global can be touched by more than one task
    /// (it is referenced from an async body, or from a body an async
    /// body can reach), so its compound updates are guarded and its
    /// heap values are published (marked shared).
    pub shared: bool,
}

#[derive(Debug, Clone)]
pub struct MirFnDecl {
    pub span: Span,
    pub name: Option<String>,
    pub type_params: Vec<String>,
    pub params: Vec<MirParam>,
    pub return_type: Option<TypeExpr>,
    pub is_async: bool,
    pub is_native: bool,
    /// The lowered body; `None` for native (`declare function`)
    /// declarations.
    pub body: Option<BodyId>,
    /// True for methods/constructors (the declaration came from a
    /// class member).
    pub is_method: bool,
    pub is_static: bool,
    /// The owning class name for methods/constructors.
    pub class: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MirParam {
    /// The name the parameter value is bound under in the body: the
    /// identifier itself, or a synthetic name for pattern parameters
    /// (the body prologue destructures from it).
    pub bind_name: String,
    pub pattern: eris_parser::Pattern,
    pub ty: Option<TypeExpr>,
    /// A small body evaluating the default value (its result is the
    /// body's returned value), evaluated in the caller's frame.
    pub default: Option<BodyId>,
    pub optional: bool,
    pub rest: bool,
    pub span: Span,
}

/// The bind name for a parameter: its identifier, or a synthetic
/// control-character-prefixed name for pattern parameters (the same
/// spelling the old AST codegen used, so name-based machinery like
/// the boxed-variable analysis sees identical names). Shared by the
/// lowering (which creates the body's parameter locals) and codegen
/// (which binds the LLVM parameters under the same names).
pub fn param_bind_name(index: usize, pattern: &eris_parser::Pattern) -> String {
    match pattern {
        eris_parser::Pattern::Identifier(ident) => ident.name.clone(),
        _ => format!("\u{1}param{index}"),
    }
}

#[derive(Debug, Clone)]
pub struct MirClass {
    pub name: String,
    pub type_params: Vec<String>,
    pub extends: Option<TypeExpr>,
    pub implements: Vec<TypeExpr>,
    pub members: Vec<MirMember>,
    pub span: Span,
    /// Phase 9: this declaration is a value type (`struct` or
    /// an imported C struct): values are stored inline and copied,
    /// with no reference-count header and no identity.
    pub is_value: bool,
    /// The constructor initializer body (parent init, field
    /// initializers, constructor body), built once per class and
    /// generated per instantiation. `None` until lowering fills it.
    pub ctor_init: Option<BodyId>,
}

#[derive(Debug, Clone)]
pub enum MirMember {
    Field {
        name: String,
        ty: Option<TypeExpr>,
        /// A small body evaluating the initializer (result = its
        /// returned value), run with `this` bound (instance fields)
        /// or in `main` (static fields).
        init: Option<BodyId>,
        optional: bool,
        is_static: bool,
        span: Span,
    },
    Method {
        /// Index into `MirProgram::fn_decls`.
        decl: usize,
        is_static: bool,
    },
}

// ======================================================================
// Bodies, blocks, statements
// ======================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    /// A set of entry-block slots, one per flattened leaf.
    Slot,
    /// A heap capture cell shared with closures.
    Cell,
}

#[derive(Debug, Clone)]
pub struct MirLocal {
    pub name: Option<String>,
    pub ty: Type,
    pub kind: LocalKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyPrefix {
    /// Plain function: parameters bind directly.
    None,
    /// Method/constructor: local `this_local` binds the receiver.
    This,
    /// Closure: the leading `capture_count` locals bind from the
    /// closure environment (they are cells owned by the environment).
    Env,
}

#[derive(Debug, Clone)]
pub struct MirBody {
    pub span: Span,
    /// Source-level name (stack traces, dump headings).
    pub name: String,
    pub locals: Vec<MirLocal>,
    pub blocks: Vec<MirBlock>,
    pub prefix: BodyPrefix,
    /// The local bound to `this` (methods/constructors).
    pub this_local: Option<LocalId>,
    /// Number of leading locals bound from the closure environment
    /// (prefix == Env). These are cells; the environment owns them.
    pub capture_count: usize,
    /// Number of locals bound from call arguments, in order, after
    /// the prefix bindings. Pattern parameters appear under their
    /// synthetic bind names; the prologue blocks destructure them.
    pub param_count: usize,
    /// For small synthetic bodies (parameter defaults, field/static
    /// initializers): the type of the value the body returns.
    pub result_ty: Option<Type>,
    /// The function declaration this body belongs to, when it is a
    /// function/method/constructor/closure body.
    pub decl: Option<usize>,
    /// The body's return type (codegen needs it before walking:
    /// multi-leaf returns go through out-parameters). `Void` for
    /// small synthetic bodies, whose value type is `result_ty`.
    pub ret_ty: Type,
    /// Phase 8: this body is an async function/method/closure (or
    /// the async main body). Codegen generates a create + poll pair
    /// instead of a plain function.
    pub is_async: bool,
    /// Phase 8 (async bodies): for each block, the landing block of
    /// the innermost `try` handler active at the block (the block a
    /// throw inside it must reach), or `None`. Recorded by the
    /// lowering; the poll function pushes a segment handler per
    /// block from this table.
    pub block_landing: Vec<Option<BlockId>>,
    /// Phase 8 (async bodies, filled by the async transform): the
    /// locals that live across a suspension point and are stored in
    /// the task frame, in frame-slot order.
    pub frame_locals: Vec<LocalId>,
    /// Phase 8 (async bodies, filled by the async transform):
    /// resume block per state index; state 0 is the body's entry
    /// block. The poll function's dispatcher switches on it.
    pub async_states: Vec<BlockId>,
}

#[derive(Debug, Clone)]
pub struct MirBlock {
    pub stmts: Vec<MirStmt>,
    pub term: MirTerm,
}

#[derive(Debug, Clone)]
pub struct MirStmt {
    pub span: Span,
    pub kind: MirStmtKind,
}

#[derive(Debug, Clone)]
pub enum MirStmtKind {
    /// Evaluate an operation and store its result into `dst`
    /// (plain leaf store; ownership of the produced reference moves
    /// to the local).
    Assign { dst: LocalId, op: MirOp },
    /// A side-effecting operation with no result local.
    Op(MirOp),
    /// `store_var`: convert `src` to the local's type, store it
    /// (consuming the source's reference), release the local's
    /// previous value.
    StoreLocal { local: LocalId, src: LocalId },
    /// Same, for a top-level global.
    StoreGlobal { name: String, src: LocalId },
    /// Same, for a static field.
    StoreStatic { class: String, type_args: Vec<Type>, field: String, src: LocalId },
    /// Retain the reference currently held by the local.
    Retain(LocalId),
    /// Release the reference currently held by the local (for a cell
    /// local: release the cell, which releases its content).
    Release(LocalId),
    /// Pop the innermost runtime exception handler (the normal-path
    /// end of a `try`, or propagation past a try on a throw path).
    HandlerPop,
    /// Execute a variable's declaration point: zero-initialise its
    /// slots, or allocate its capture cell.
    DeclareLocal(LocalId),
    /// One step of a `for-of` string iteration: read the code point
    /// at byte position `pos` of `src`, writing the code point into
    /// `cp`, the next byte position into `next`, and whether a code
    /// point was read into `ok`.
    StrCharIterNext { src: LocalId, pos: LocalId, cp: LocalId, next: LocalId, ok: LocalId },
    /// Phase 8: begin a guarded compound operation on the object in
    /// the local (a no-op unless the object is shared). Pairs with a
    /// following `Unguard`.
    GuardObj(LocalId),
    /// Phase 8: begin a guarded compound operation on a capture cell
    /// (guarded unconditionally: a cell exists precisely because the
    /// variable is shared between closures, and closures may run as
    /// tasks). Pairs with a following `Unguard`.
    GuardCell(LocalId),
    /// Phase 8: begin a guarded compound operation on a shared
    /// global. Pairs with a following `Unguard`.
    GuardGlobal(String),
    /// Phase 8: begin a guarded compound operation on a shared
    /// static field. Pairs with a following `Unguard`.
    GuardStatic { class: String, field: String },
    /// Phase 8: end the innermost compound-operation guard.
    Unguard,
}

#[derive(Debug, Clone)]
pub struct MirTerm {
    pub span: Span,
    pub kind: MirTermKind,
}

#[derive(Debug, Clone)]
pub enum MirTermKind {
    Goto(BlockId),
    Branch { cond: LocalId, then_b: BlockId, else_b: BlockId },
    /// Return the local's value (already converted to the function's
    /// return type by a preceding `Convert` op); all scope/temporary
    /// cleanup for the exit has already been emitted as statements.
    Return(Option<LocalId>),
    /// Throw the local (an `Error` object) via the runtime; never
    /// returns. Cleanup for the landing try has already been emitted.
    Throw(LocalId),
    /// Re-throw the local (an `Error` object) after a `finally` on
    /// the landing path of a catch-less `try` (plain `eris_throw`).
    Rethrow(LocalId),
    /// `try` prologue: push the runtime handler and `setjmp`; jump
    /// to `normal` when setjmp returns 0, to `landing` when an
    /// exception lands here.
    Setjmp { normal: BlockId, landing: BlockId },
    Unreachable,
    /// Phase 8 (async bodies only): suspend the task on `promise`.
    /// When the promise settles, the task resumes at `next` under
    /// dispatcher state `state`.
    Suspend { promise: LocalId, next: BlockId, state: u32 },
    /// Phase 8 (async bodies only): the poll function's entry —
    /// branch to `async_states[state]` for the frame's stored state.
    Dispatch,
}

// ======================================================================
// Operations
// ======================================================================

/// One call argument: a plain value, or a spread array whose
/// elements the call spreads into the argument list.
#[derive(Debug, Clone, PartialEq)]
pub enum MirCallArg {
    Value(LocalId),
    Spread(LocalId, Span),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirProp {
    Named(String),
    Computed(LocalId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirArrayElem {
    Single(LocalId),
    Spread(LocalId),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MirObjProp {
    Field { name: String, value: LocalId },
    Spread(LocalId),
}

/// Phase 9: the root of a *place* — storage that can be addressed,
/// stored through, or passed by pointer to a method. Places exist
/// because value types live inside other storage (a local, a field
/// of a class object, an array element), so a field store or a
/// method call on a nested value cannot go through a detached
/// temporary.
#[derive(Debug, Clone, PartialEq)]
pub enum MirPlaceRoot {
    Local(LocalId),
    Global(String),
    This,
    /// The value a pointer local points at (`(*p).field`): the
    /// place's address is the pointer's value.
    Deref(LocalId),
}

/// Phase 9: one step from a place root towards the addressed value.
#[derive(Debug, Clone, PartialEq)]
pub enum MirPlaceStep {
    /// A named field of a class object or of a value type.
    Field(String),
    /// An array element (index local, already bounds-checked by the
    /// lowering where the source language requires it).
    Index(LocalId),
}

/// One combine step of the old AST codegen, with every operand a
/// local. An op's result type is always the type of its destination
/// local. Unless the op is documented as consuming an operand,
/// operands are borrowed: the lowering emits the releases for
/// operand temporaries itself.
#[derive(Debug, Clone, PartialEq)]
pub enum MirOp {
    ConstInt(String),
    ConstFloat(f64),
    ConstBool(bool),
    ConstNull,
    ConstString(String),
    /// The zero value of the destination local's type.
    Zero,
    /// Load a variable's value as an owned temporary (heap references
    /// are retained). Used for slot and cell locals alike.
    Copy(LocalId),
    /// Like `Copy`, for a top-level global.
    LoadGlobal(String),
    /// Like `RawLoad`, for a top-level global: load without
    /// retaining (Phase 10 RC elision produces this when a global
    /// load's only uses borrow the value inside one block).
    RawLoadGlobal(String),
    /// Load a local's leaves *without* retaining: adopts a reference
    /// that was retained on its behalf (branch-result slots), or a
    /// borrowed read of machinery slots (switch discriminant).
    RawLoad(LocalId),
    Convert { src: LocalId, target: Type },
    /// `adjust_static`: reinterpret a loaded value at the static
    /// type the checker recorded for the expression (union values).
    AdjustStatic { src: LocalId, target: Type },
    Binary { op: BinaryOperator, l: LocalId, r: LocalId },
    Unary { op: UnaryOperator, arg: LocalId },
    /// Convert any supported value to an owned string.
    ToString { src: LocalId },
    StrConcat { l: LocalId, r: LocalId },
    /// Statement-level owning append: `var += r` (or `var = var + r`)
    /// where `var` is a slot local of type `string`. The variable's
    /// own reference is consumed by the append: the runtime grows
    /// the buffer in place when the string is uniquely owned and
    /// not shared, and otherwise concatenates into a fresh object
    /// and releases the old one — either way the variable's slot
    /// ends up holding the result's reference and no separate store
    /// or old-value release follows. `r` is borrowed. Produces no
    /// value; the assignment's result (when needed) is a subsequent
    /// `Copy(var)`, exactly as in the plain-concat lowering.
    StrAppendLocal { var: LocalId, r: LocalId },
    /// The global-variable form of `StrAppendLocal` (`g += x` /
    /// `g = g + x` at the top level): same consumption contract
    /// against the global's slot. The lowering keeps the usual
    /// `GuardGlobal` around it for shared-marked globals, exactly
    /// as the plain-concat lowering does.
    StrAppendGlobal { name: String, r: LocalId },
    /// `value + delta` for `++` / `--` on a scalar value.
    Bump { src: LocalId, delta: i64 },
    /// The compound-assignment core: `cur <binop> value` in the
    /// target type (codegen's `compound_apply`).
    Compound { op: AssignmentOperator, cur: LocalId, value: LocalId, target: Type },
    /// Value equality for `switch` (codegen's `values_equal`).
    ValuesEqual { l: LocalId, r: LocalId },
    UpdateLocal { local: LocalId, op: UpdateOperator, prefix: bool },
    UpdateProp { obj: LocalId, prop: MirProp, op: UpdateOperator, prefix: bool },
    ArrayLiteral { elems: Vec<MirArrayElem>, tuple: Option<Vec<Type>> },
    ObjectLiteral { target: Type, fields: Vec<(String, LocalId)> },
    /// An object literal whose target is a `Map`: items are inserted
    /// in order (no deduplication), values are NOT consumed.
    MapLiteral { target: Type, items: Vec<(String, LocalId)> },
    /// Field/length/method-value access (the old `gen_member_on`
    /// dispatch, on an already-evaluated object).
    MemberGet { obj: LocalId, prop: MirProp, optional: bool },
    /// A method call on an already-evaluated object (the old
    /// member-call dispatch: string/array/Map/Set/class methods,
    /// higher-order array methods, ...).
    CallMember { obj: LocalId, prop: MirProp, args: Vec<MirCallArg>, optional: bool },
    /// `console.<method>` prologue: select the output stream. The
    /// call's arguments are evaluated and printed one at a time
    /// (ConsolePrint ops interleaved with their evaluation), exactly
    /// like the old codegen's loop — side effects of later arguments
    /// print after earlier ones.
    ConsoleBegin { stderr: bool },
    /// The separator space printed BEFORE a console argument after
    /// the first is evaluated (the old loop emitted it before
    /// evaluating that argument).
    ConsoleSpace,
    /// Print one already-evaluated console argument.
    ConsolePrint { value: LocalId },
    /// `console.<method>` epilogue: the trailing newline.
    ConsoleEnd,
    /// `Math.<method>(...)`; result is always `float64`.
    MathCall { method: String, args: Vec<LocalId> },
    /// `String.<method>(...)` (Phase 11, gap A-1); today the only
    /// method is `fromCodePoint`, whose result is a `string`.
    StringCall { method: String, args: Vec<LocalId> },
    /// `JSON.<method>(...)`; the destination local's type carries
    /// the parse target.
    JsonCall { method: String, args: Vec<LocalId> },
    /// The global `parseInt` / `parseFloat`.
    ParseCall { name: String, args: Vec<LocalId> },
    /// The global `atomic(fn)` (SPEC §7.2): call the `() => T`
    /// closure with all guard stripes held.
    AtomicCall { callee: LocalId },
    /// Call a closure/function value.
    CallValue { callee: LocalId, args: Vec<MirCallArg> },
    /// Call a non-generic named function (declaration index).
    CallPlain { decl: usize, args: Vec<MirCallArg> },
    /// Call a generic function (monomorphised at this instantiation).
    CallGeneric { decl_span: usize, type_args: Vec<Type>, args: Vec<MirCallArg> },
    /// Call a native std binding (a runtime symbol).
    CallNative { symbol: String, trace_name: String, args: Vec<MirCallArg> },
    CallStatic { class: String, type_args: Vec<Type>, name: String, args: Vec<MirCallArg> },
    CallSuperMethod { name: String, args: Vec<MirCallArg> },
    /// `super(...)` in a constructor: runs the parent constructor's
    /// init on this object. Side effect only. With `forward`, the
    /// arguments are the constructor's own parameters forwarded
    /// directly (no default filling / rest handling).
    SuperCtor { args: Vec<MirCallArg>, forward: bool },
    /// A plain function used as a value (a wrapper closure).
    FnValue { decl_span: usize },
    /// A closure value capturing the given locals (cells).
    MakeClosure { body: BodyId, captures: Vec<LocalId> },
    /// A bound method value (`obj.method`).
    BoundMethod { obj: LocalId, name: String },
    New { class: String, type_args: Vec<Type>, args: Vec<MirCallArg> },
    /// `new Error(...)` / `new Array(...)` / `new Map(...)` /
    /// `new Set(...)`: the runtime container constructors.
    NewBuiltin { kind: String, type_args: Vec<Type>, args: Vec<MirCallArg> },
    /// Load a static field through its class name.
    LoadStaticField { class: String, field: String },
    /// `obj.name` field load for destructuring (retains).
    LoadNamedField { obj: LocalId, name: String },
    /// `obj instanceof <target>` (class or interface name).
    InstanceOf { obj: LocalId, target: String },
    /// `error.message = value`: swap the message pointer, release
    /// the old message, and produce the new message with its own
    /// reference for the assignment's result.
    AssignErrorMessage { obj: LocalId, value: LocalId },
    /// `obj.name = value` field store (releases the old content;
    /// consumes the value).
    StoreNamedField { obj: LocalId, name: String, value: LocalId },
    /// Phase 9: call an imported C function (declaration index, as
    /// in `CallPlain`). The callee is the C symbol recorded in
    /// `MirProgram::c_functions`; arguments convert under C rules at
    /// code generation.
    CallC { decl: usize, args: Vec<MirCallArg> },
    /// Phase 9: the address of a place (`&place`), as a
    /// `ptr<pointee>` value.
    AddrOf { root: MirPlaceRoot, steps: Vec<MirPlaceStep>, pointee: Type },
    /// Phase 9: load through a raw pointer (`*p` as a value).
    DerefLoad { ptr: LocalId },
    /// Phase 9: store through a raw pointer (`*p = value`).
    DerefStore { ptr: LocalId, value: LocalId },
    /// Phase 9: pointer arithmetic (`p + n` / `p - n`), scaled by
    /// the pointee's size.
    PtrAdd { ptr: LocalId, offset: LocalId, pointee: Type, subtract: bool },
    /// Phase 9: read a field of the value type a pointer points at
    /// (`p.field`, C's `->`).
    PtrFieldGet { ptr: LocalId, name: String },
    /// Phase 9: write a field through a pointer (`p.field = value`).
    PtrFieldSet { ptr: LocalId, name: String, value: LocalId },
    /// Phase 9: store a value into a place (a field or element of a
    /// value type nested inside other storage).
    PlaceStore { root: MirPlaceRoot, steps: Vec<MirPlaceStep>, value: LocalId },
    /// Phase 9: load the value stored at a place.
    PlaceLoad { root: MirPlaceRoot, steps: Vec<MirPlaceStep> },
    /// Phase 9: call a method on the value type stored at a place;
    /// the method receives the place's address as `this`.
    PlaceCall {
        root: MirPlaceRoot,
        steps: Vec<MirPlaceStep>,
        name: String,
        args: Vec<MirCallArg>,
    },
    /// Array element load through an index local.
    LoadElement { arr: LocalId, index: LocalId, elem_ty: Type, retain: bool },
    /// Array element store through an index local.
    StoreElement { arr: LocalId, index: LocalId, value: LocalId, elem_ty: Type, release_old: bool },
    /// Bounds-check an array index (throws when out of range).
    BoundsCheck { arr: LocalId, index: LocalId },
    /// An array's element count.
    ArrayLength { arr: LocalId },
    /// A map/set's entry count.
    MapLength { map: LocalId },
    /// A string's length in characters (`eris_str_len_chars`).
    StrLenChars { src: LocalId },
    /// One entry of a `for-of` / `for-in` map/set iteration: the
    /// entry at `index`, as the item type (a `[key, value]` tuple
    /// for map value iteration, the key / element otherwise). The
    /// runtime retains the entry; the loads take the references
    /// over.
    ForEachMapNext { map: LocalId, index: LocalId, key_ty: Type, val_ty: Option<Type>, keys_only: bool },
    /// A tuple field load by position (retains).
    LoadTupleField { obj: LocalId, index: usize },
    /// The array of elements from index `from` on (rest
    /// destructuring).
    ArrayRest { arr: LocalId, from: i64, elem_ty: Type },
    /// The rest object of an object destructuring: the source's
    /// fields minus the named ones, as a fresh object of `target`.
    ObjectRest { src: LocalId, target: Type },
    /// The rest tuple of a tuple destructuring from field `from`.
    TupleRest { src: LocalId, from: usize, target: Type },
    /// Whether a nullable value is present.
    NullablePresent { src: LocalId },
    /// Unwrap a nullable value to its inner type (the checker has
    /// proven the unwrap safe, or a panic guards it).
    UnwrapNullable { src: LocalId, inner: Type },
    /// Unwrap a literal-union value to a member type.
    UnwrapLiteralUnion { src: LocalId, target: Type },
    /// Wrap a string into an `Error` object (throw of a string).
    ErrorNew { src: LocalId },
    /// The exception object delivered to a catch block (first
    /// statement of the landing block when a catch clause exists).
    CatchValue,
    /// Inline a small synthetic body (parameter default or field /
    /// static initializer) and take its returned value. The body's
    /// locals are spliced into the current function by codegen.
    Splice { body: BodyId },
    /// Panic with a fixed message (`call_panic_msg`); never returns.
    PanicMsg(String),
    /// (main only) Generate the body of a function declaration now,
    /// at its declaration statement, as the old codegen did.
    GenFnBody { decl: usize },
    /// (main only) Generate a class's method/constructor bodies now.
    GenClassBodies { class: String },
    /// Declare a function inside the current block scope (function
    /// declarations are hoisted per block).
    DeclareFn { decl: usize },
    /// Phase 8: `await promise`. In a non-async body this evaluates
    /// synchronously (top-level code of a sync main, plain values);
    /// in an async body the transform pass splits the block here:
    /// everything before stays, this op becomes a `Suspend`
    /// terminator, and the continuation block starts with
    /// `AwaitResult`. The destination local has the awaited value's
    /// type; the promise local has type `Promise<dst>`.
    Await { promise: LocalId },
    /// Phase 8 (async bodies, produced by the transform): read the
    /// settled value out of the promise the preceding `Suspend`
    /// waited on; rethrows the rejection reason.
    AwaitResult { promise: LocalId },
    /// Phase 8: `Promise.all` / `Promise.race` / `Promise.resolve`
    /// over already-evaluated argument locals.
    PromiseCall { method: String, args: Vec<LocalId> },
}

// ======================================================================
// MIR dump
// ======================================================================

fn ty(t: &Type) -> String {
    format!("{t}")
}

fn local_name(body: &MirBody, id: LocalId) -> String {
    match body.locals.get(id).and_then(|l| l.name.as_ref()) {
        Some(n) => format!("{n}%{id}"),
        None => format!("%{id}"),
    }
}

fn fmt_op(body: &MirBody, op: &MirOp) -> String {
    let l = |id: &LocalId| local_name(body, *id);
    match op {
        MirOp::ConstInt(raw) => format!("const {raw}"),
        MirOp::ConstFloat(v) => format!("const {v}"),
        MirOp::ConstBool(b) => format!("const {b}"),
        MirOp::ConstNull => "const null".to_string(),
        MirOp::ConstString(s) => format!("const {s:?}"),
        MirOp::Zero => "zero".to_string(),
        MirOp::Copy(src) => format!("copy {}", l(src)),
        MirOp::LoadGlobal(name) => format!("load_global {name}"),
        MirOp::RawLoadGlobal(name) => format!("raw_load_global {name}"),
        MirOp::RawLoad(src) => format!("raw_load {}", l(src)),
        MirOp::Convert { src, target } => format!("convert {} to {}", l(src), ty(target)),
        MirOp::AdjustStatic { src, target } => {
            format!("adjust_static {} to {}", l(src), ty(target))
        }
        MirOp::Binary { op, l: a, r: b } => format!("binary {op:?} {} {}", l(a), l(b)),
        MirOp::Unary { op, arg } => format!("unary {op:?} {}", l(arg)),
        MirOp::ToString { src } => format!("to_string {}", l(src)),
        MirOp::StrConcat { l: a, r: b } => format!("str_concat {} {}", l(a), l(b)),
        MirOp::StrAppendLocal { var, r } => {
            format!("str_append_local {} <- {}", l(var), l(r))
        }
        MirOp::StrAppendGlobal { name, r } => {
            format!("str_append_global {name} <- {}", l(r))
        }
        MirOp::Bump { src, delta } => format!("bump {} {delta:+}", l(src)),
        MirOp::Compound { op, cur, value, target } => {
            format!("compound {op:?} {} {} in {}", l(cur), l(value), ty(target))
        }
        MirOp::ValuesEqual { l: a, r: b } => format!("values_equal {} {}", l(a), l(b)),
        MirOp::UpdateLocal { local, op, prefix } => {
            format!("update_local {} {op:?} prefix={prefix}", l(local))
        }
        MirOp::UpdateProp { obj, prop, op, prefix } => format!(
            "update_prop {} {} {op:?} prefix={prefix}",
            l(obj),
            fmt_prop(body, prop)
        ),
        MirOp::ArrayLiteral { elems, tuple } => {
            let parts: Vec<String> = elems
                .iter()
                .map(|e| match e {
                    MirArrayElem::Single(id) => l(id),
                    MirArrayElem::Spread(id) => format!("...{}", l(id)),
                })
                .collect();
            match tuple {
                Some(_) => format!("tuple [{}]", parts.join(", ")),
                None => format!("array [{}]", parts.join(", ")),
            }
        }
        MirOp::ObjectLiteral { target, fields } => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(name, value)| format!("{name}: {}", l(value)))
                .collect();
            format!("object<{}> {{{}}}", ty(target), parts.join(", "))
        }
        MirOp::MapLiteral { target, items } => {
            let parts: Vec<String> = items
                .iter()
                .map(|(name, value)| format!("{name}: {}", l(value)))
                .collect();
            format!("map_literal<{}> {{{}}}", ty(target), parts.join(", "))
        }
        MirOp::MemberGet { obj, prop, optional } => {
            format!("member_get {} {}{}", l(obj), fmt_prop(body, prop), if *optional { "?" } else { "" })
        }
        MirOp::CallMember { obj, prop, args, optional } => format!(
            "call_member {} {}({}){}",
            l(obj),
            fmt_prop(body, prop),
            fmt_call_args(body, args),
            if *optional { "?" } else { "" }
        ),
        MirOp::ConsoleBegin { stderr } => {
            format!("console.begin(stderr={stderr})")
        }
        MirOp::ConsoleSpace => "console.space".to_string(),
        MirOp::ConsolePrint { value } => {
            format!("console.print {}", l(value))
        }
        MirOp::ConsoleEnd => "console.end".to_string(),
        MirOp::MathCall { method, args } => format!("math.{method}({})", fmt_args(body, args)),
        MirOp::StringCall { method, args } => format!("string.{method}({})", fmt_args(body, args)),
        MirOp::JsonCall { method, args } => format!("json.{method}({})", fmt_args(body, args)),
        MirOp::ParseCall { name, args } => format!("{name}({})", fmt_args(body, args)),
        MirOp::AtomicCall { callee } => format!("atomic({})", l(callee)),
        MirOp::CallValue { callee, args } => {
            format!("call_value {}({})", l(callee), fmt_call_args(body, args))
        }
        MirOp::CallPlain { decl, args } => {
            format!("call_plain decl#{decl}({})", fmt_call_args(body, args))
        }
        MirOp::CallGeneric { decl_span, type_args, args } => format!(
            "call_generic @{decl_span}<{}>({})",
            type_args.iter().map(ty).collect::<Vec<_>>().join(", "),
            fmt_call_args(body, args)
        ),
        MirOp::CallNative { symbol, args, .. } => {
            format!("call_native {symbol}({})", fmt_call_args(body, args))
        }
        MirOp::CallStatic { class, name, args, .. } => {
            format!("call_static {class}.{name}({})", fmt_call_args(body, args))
        }
        MirOp::CallSuperMethod { name, args } => {
            format!("call_super {name}({})", fmt_call_args(body, args))
        }
        MirOp::SuperCtor { args, forward } => {
            format!("super_ctor({}) forward={forward}", fmt_call_args(body, args))
        }
        MirOp::FnValue { decl_span } => format!("fn_value @{decl_span}"),
        MirOp::MakeClosure { body: b, captures } => format!(
            "make_closure body#{b} captures [{}]",
            captures.iter().map(|c| l(c)).collect::<Vec<_>>().join(", ")
        ),
        MirOp::BoundMethod { obj, name } => format!("bound_method {}.{name}", l(obj)),
        MirOp::New { class, type_args, args } => format!(
            "new {class}<{}>({})",
            type_args.iter().map(ty).collect::<Vec<_>>().join(", "),
            fmt_call_args(body, args)
        ),
        MirOp::NewBuiltin { kind, args, .. } => {
            format!("new_builtin {kind}({})", fmt_call_args(body, args))
        }
        MirOp::LoadStaticField { class, field } => format!("load_static {class}.{field}"),
        MirOp::LoadNamedField { obj, name } => format!("load_field {}.{name}", l(obj)),
        MirOp::InstanceOf { obj, target } => format!("instanceof {} {target}", l(obj)),
        MirOp::AssignErrorMessage { obj, value } => {
            format!("assign_error_message {} = {}", l(obj), l(value))
        }
        MirOp::StoreNamedField { obj, name, value } => {
            format!("store_field {}.{name} = {}", l(obj), l(value))
        }
        MirOp::CallC { decl, args } => {
            format!("call_c decl#{decl}({})", fmt_call_args(body, args))
        }
        MirOp::AddrOf { root, steps, pointee } => {
            format!("addr_of {} : {}", fmt_place(body, root, steps), ty(pointee))
        }
        MirOp::DerefLoad { ptr } => format!("deref_load {}", l(ptr)),
        MirOp::DerefStore { ptr, value } => {
            format!("deref_store {} = {}", l(ptr), l(value))
        }
        MirOp::PtrAdd { ptr, offset, pointee, subtract } => format!(
            "ptr_add {} {} {} : {}",
            l(ptr),
            if *subtract { "-" } else { "+" },
            l(offset),
            ty(pointee)
        ),
        MirOp::PtrFieldGet { ptr, name } => format!("ptr_field {}.{name}", l(ptr)),
        MirOp::PtrFieldSet { ptr, name, value } => {
            format!("ptr_field_set {}.{name} = {}", l(ptr), l(value))
        }
        MirOp::PlaceStore { root, steps, value } => {
            format!("place_store {} = {}", fmt_place(body, root, steps), l(value))
        }
        MirOp::PlaceLoad { root, steps } => {
            format!("place_load {}", fmt_place(body, root, steps))
        }
        MirOp::PlaceCall { root, steps, name, args } => format!(
            "place_call {}.{name}({})",
            fmt_place(body, root, steps),
            fmt_call_args(body, args)
        ),
        MirOp::LoadElement { arr, index, elem_ty, retain } => {
            format!("load_element {}[{}] as {} retain={retain}", l(arr), l(index), ty(elem_ty))
        }
        MirOp::StoreElement { arr, index, value, elem_ty, release_old } => format!(
            "store_element {}[{}] = {} as {} release_old={release_old}",
            l(arr),
            l(index),
            l(value),
            ty(elem_ty)
        ),
        MirOp::BoundsCheck { arr, index } => format!("bounds_check {}[{}]", l(arr), l(index)),
        MirOp::ArrayLength { arr } => format!("array_length {}", l(arr)),
        MirOp::MapLength { map } => format!("map_length {}", l(map)),
        MirOp::StrLenChars { src } => format!("str_len_chars {}", l(src)),
        MirOp::ForEachMapNext { map, index, key_ty, val_ty, keys_only } => format!(
            "for_each_map_next {}[{}] key {} val {:?} keys_only={keys_only}",
            l(map),
            l(index),
            ty(key_ty),
            val_ty.as_ref().map(ty)
        ),
        MirOp::LoadTupleField { obj, index } => format!("load_tuple_field {}.{index}", l(obj)),
        MirOp::ArrayRest { arr, from, elem_ty } => {
            format!("array_rest {} from {from} as {}", l(arr), ty(elem_ty))
        }
        MirOp::ObjectRest { src, target } => {
            format!("object_rest {} as {}", l(src), ty(target))
        }
        MirOp::TupleRest { src, from, target } => {
            format!("tuple_rest {} from {from} as {}", l(src), ty(target))
        }
        MirOp::NullablePresent { src } => format!("nullable_present {}", l(src)),
        MirOp::UnwrapNullable { src, inner } => {
            format!("unwrap_nullable {} as {}", l(src), ty(inner))
        }
        MirOp::UnwrapLiteralUnion { src, target } => {
            format!("unwrap_literal_union {} as {}", l(src), ty(target))
        }
        MirOp::ErrorNew { src } => format!("error_new {}", l(src)),
        MirOp::CatchValue => "catch_value".to_string(),
        MirOp::Splice { body: b } => format!("splice body#{b}"),
        MirOp::PanicMsg(message) => format!("panic {message:?}"),
        MirOp::GenFnBody { decl } => format!("gen_fn_body decl#{decl}"),
        MirOp::GenClassBodies { class } => format!("gen_class_bodies {class}"),
        MirOp::DeclareFn { decl } => format!("declare_fn decl#{decl}"),
        MirOp::Await { promise } => format!("await {}", l(promise)),
        MirOp::AwaitResult { promise } => format!("await_result {}", l(promise)),
        MirOp::PromiseCall { method, args } => {
            format!("promise.{method}({})", fmt_args(body, args))
        }
    }
}

fn fmt_prop(body: &MirBody, prop: &MirProp) -> String {
    match prop {
        MirProp::Named(name) => format!(".{name}"),
        MirProp::Computed(id) => format!("[{}]", local_name(body, *id)),
    }
}

fn fmt_place(body: &MirBody, root: &MirPlaceRoot, steps: &[MirPlaceStep]) -> String {
    let mut out = match root {
        MirPlaceRoot::Local(id) => local_name(body, *id),
        MirPlaceRoot::Global(name) => format!("global {name}"),
        MirPlaceRoot::This => "this".to_string(),
        MirPlaceRoot::Deref(id) => format!("*{}", local_name(body, *id)),
    };
    for step in steps {
        match step {
            MirPlaceStep::Field(name) => out.push_str(&format!(".{name}")),
            MirPlaceStep::Index(id) => {
                out.push_str(&format!("[{}]", local_name(body, *id)))
            }
        }
    }
    out
}

fn fmt_args(body: &MirBody, args: &[LocalId]) -> String {
    args.iter().map(|a| local_name(body, *a)).collect::<Vec<_>>().join(", ")
}

fn fmt_call_args(body: &MirBody, args: &[MirCallArg]) -> String {
    args.iter()
        .map(|a| match a {
            MirCallArg::Value(id) => local_name(body, *id),
            MirCallArg::Spread(id, _) => format!("...{}", local_name(body, *id)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn fmt_term(body: &MirBody, term: &MirTerm) -> String {
    match &term.kind {
        MirTermKind::Goto(b) => format!("goto bb{b}"),
        MirTermKind::Branch { cond, then_b, else_b } => {
            format!("branch {} -> bb{then_b}, bb{else_b}", local_name(body, *cond))
        }
        MirTermKind::Return(v) => match v {
            Some(id) => format!("return {}", local_name(body, *id)),
            None => "return".to_string(),
        },
        MirTermKind::Throw(id) => format!("throw {}", local_name(body, *id)),
        MirTermKind::Rethrow(id) => format!("rethrow {}", local_name(body, *id)),
        MirTermKind::Setjmp { normal, landing } => {
            format!("setjmp -> bb{normal}, landing bb{landing}")
        }
        MirTermKind::Unreachable => "unreachable".to_string(),
        MirTermKind::Suspend { promise, next, state } => {
            format!("suspend {} -> bb{next} (state {state})", local_name(body, *promise))
        }
        MirTermKind::Dispatch => "dispatch".to_string(),
    }
}

impl MirProgram {
    /// A readable per-function block listing: locals, blocks,
    /// statements (including explicit retain/release) and
    /// terminators.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "=== MIR dump ===");
        for (id, body) in self.bodies.iter().enumerate() {
            let _ = writeln!(out, "\nfn {} (body#{id}) @{}..{}", body.name, body.span.start, body.span.end);
            for (lid, local) in body.locals.iter().enumerate() {
                let kind = match local.kind {
                    LocalKind::Slot => "slot",
                    LocalKind::Cell => "cell",
                };
                let _ = writeln!(
                    out,
                    "  local %{lid} {}: {} ({kind})",
                    local.name.as_deref().unwrap_or(""),
                    ty(&local.ty)
                );
            }
            for (bid, block) in body.blocks.iter().enumerate() {
                let _ = writeln!(out, "  bb{bid}:");
                for stmt in &block.stmts {
                    let text = match &stmt.kind {
                        MirStmtKind::Assign { dst, op } => {
                            format!("{} = {}", local_name(body, *dst), fmt_op(body, op))
                        }
                        MirStmtKind::Op(op) => fmt_op(body, op),
                        MirStmtKind::StoreLocal { local, src } => {
                            format!("store_local {} <- {}", local_name(body, *local), local_name(body, *src))
                        }
                        MirStmtKind::StoreGlobal { name, src } => {
                            format!("store_global {name} <- {}", local_name(body, *src))
                        }
                        MirStmtKind::StoreStatic { class, field, src, .. } => {
                            format!("store_static {class}.{field} <- {}", local_name(body, *src))
                        }
                        MirStmtKind::Retain(id) => format!("retain {}", local_name(body, *id)),
                        MirStmtKind::Release(id) => format!("release {}", local_name(body, *id)),
                        MirStmtKind::HandlerPop => "handler_pop".to_string(),
                        MirStmtKind::GuardObj(id) => {
                            format!("guard_obj {}", local_name(body, *id))
                        }
                        MirStmtKind::GuardCell(id) => {
                            format!("guard_cell {}", local_name(body, *id))
                        }
                        MirStmtKind::GuardGlobal(name) => format!("guard_global {name}"),
                        MirStmtKind::GuardStatic { class, field } => {
                            format!("guard_static {class}.{field}")
                        }
                        MirStmtKind::Unguard => "unguard".to_string(),
                        MirStmtKind::DeclareLocal(id) => {
                            format!("declare_local {}", local_name(body, *id))
                        }
                        MirStmtKind::StrCharIterNext { src, pos, cp, next, ok } => format!(
                            "str_char_iter {} at {} -> cp {} next {} ok {}",
                            local_name(body, *src),
                            local_name(body, *pos),
                            local_name(body, *cp),
                            local_name(body, *next),
                            local_name(body, *ok)
                        ),
                    };
                    let _ = writeln!(out, "    {text}");
                }
                let _ = writeln!(out, "    {}", fmt_term(body, &block.term));
            }
        }
        out
    }
}
