//! Hand-built MIR program dump for the Phase 11 Stage 4a
//! differential harness.
//!
//! Usage: `opdump` (no arguments)
//!
//! Builds one `MirProgram` by hand — exercising every `MirOp`
//! variant, every statement kind and every terminator kind — and
//! prints `MirProgram::dump()`. The ErisScript port's driver
//! (`selfhost/opdump_main.ers`) builds the identical program with
//! the ported data model and prints its dump; the harness diffs
//! the two byte-for-byte. Harness tooling only.

use eris_checker::Type;
use eris_lexer::Span;
use eris_mir::*;
use eris_parser::{AssignmentOperator, BinaryOperator, UnaryOperator, UpdateOperator};
use std::collections::HashMap;

fn sp() -> Span {
    Span { start: 10, end: 200, line: 1, col: 1 }
}

fn assign(dst: LocalId, op: MirOp) -> MirStmt {
    MirStmt { span: sp(), kind: MirStmtKind::Assign { dst, op } }
}

fn op_stmt(op: MirOp) -> MirStmt {
    MirStmt { span: sp(), kind: MirStmtKind::Op(op) }
}

fn stmt(kind: MirStmtKind) -> MirStmt {
    MirStmt { span: sp(), kind }
}

fn block(stmts: Vec<MirStmt>, kind: MirTermKind) -> MirBlock {
    MirBlock { stmts, term: MirTerm { span: sp(), kind } }
}

fn main() {
    let s1 = Type::ValueStruct(
        "S1".to_string(),
        vec![
            ("a".to_string(), Type::Int8),
            ("b".to_string(), Type::Int64),
        ],
    );
    let locals = vec![
        MirLocal { name: Some("x".to_string()), ty: Type::Int64, kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::String, kind: LocalKind::Slot },
        MirLocal { name: Some("b".to_string()), ty: Type::Bool, kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::Float64, kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::Array(Box::new(Type::Int64)), kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::Error, kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::nullable(Type::Int64), kind: LocalKind::Slot },
        MirLocal { name: Some("cell".to_string()), ty: Type::Int64, kind: LocalKind::Cell },
        MirLocal { name: None, ty: Type::Named("Foo".to_string(), vec![]), kind: LocalKind::Slot },
        MirLocal {
            name: None,
            ty: Type::Tuple(vec![Type::Int64, Type::String]),
            kind: LocalKind::Slot,
        },
        MirLocal { name: None, ty: Type::Pointer(Box::new(Type::Int32)), kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::StringView, kind: LocalKind::Slot },
        MirLocal {
            name: None,
            ty: Type::Map(Box::new(Type::String), Box::new(Type::Int64)),
            kind: LocalKind::Slot,
        },
        MirLocal {
            name: None,
            ty: Type::Function(vec![Type::Int64], Box::new(Type::Bool)),
            kind: LocalKind::Slot,
        },
        MirLocal { name: None, ty: s1, kind: LocalKind::Slot },
        MirLocal { name: None, ty: Type::Int32, kind: LocalKind::Slot },
    ];
    let mut stmts: Vec<MirStmt> = vec![
        assign(1, MirOp::ConstString("hi\n\"x\"\\ é".to_string())),
        assign(0, MirOp::ConstInt("42".to_string())),
        assign(3, MirOp::ConstFloat(2.5)),
        assign(3, MirOp::ConstFloat(-0.0)),
        assign(3, MirOp::ConstFloat(1e300)),
        assign(2, MirOp::ConstBool(true)),
        assign(6, MirOp::ConstNull),
        assign(0, MirOp::Zero),
        assign(0, MirOp::Copy(0)),
        assign(1, MirOp::LoadGlobal("g".to_string())),
        assign(1, MirOp::RawLoadGlobal("g".to_string())),
        assign(0, MirOp::RawLoad(0)),
        assign(3, MirOp::Convert { src: 0, target: Type::Float64 }),
        assign(0, MirOp::AdjustStatic { src: 0, target: Type::Int64 }),
        assign(0, MirOp::Binary { op: BinaryOperator::Add, l: 0, r: 0 }),
        assign(0, MirOp::Unary { op: UnaryOperator::Negate, arg: 0 }),
        assign(1, MirOp::ToString { src: 0 }),
        assign(1, MirOp::StrConcat { l: 1, r: 1 }),
        op_stmt(MirOp::StrAppendLocal { var: 1, r: 1 }),
        op_stmt(MirOp::StrAppendGlobal { name: "g".to_string(), r: 1 }),
        assign(0, MirOp::Bump { src: 0, delta: 1 }),
        assign(0, MirOp::Bump { src: 0, delta: -2 }),
        assign(0, MirOp::Compound {
            op: AssignmentOperator::AddAssign,
            cur: 0,
            value: 0,
            target: Type::Int64,
        }),
        assign(2, MirOp::ValuesEqual { l: 0, r: 0 }),
        assign(0, MirOp::UpdateLocal { local: 0, op: UpdateOperator::Increment, prefix: true }),
        assign(0, MirOp::UpdateProp {
            obj: 8,
            prop: MirProp::Named("f".to_string()),
            op: UpdateOperator::Decrement,
            prefix: false,
        }),
        assign(4, MirOp::ArrayLiteral {
            elems: vec![MirArrayElem::Single(0), MirArrayElem::Spread(4)],
            tuple: None,
        }),
        assign(9, MirOp::ArrayLiteral {
            elems: vec![MirArrayElem::Single(0), MirArrayElem::Single(1)],
            tuple: Some(vec![Type::Int64, Type::String]),
        }),
        assign(8, MirOp::ObjectLiteral {
            target: Type::Named("Foo".to_string(), vec![]),
            fields: vec![("a".to_string(), 0), ("b".to_string(), 1)],
        }),
        assign(12, MirOp::MapLiteral {
            target: Type::Map(Box::new(Type::String), Box::new(Type::Int64)),
            items: vec![("k".to_string(), 0)],
        }),
        assign(0, MirOp::MemberGet { obj: 8, prop: MirProp::Named("f".to_string()), optional: false }),
        assign(0, MirOp::MemberGet { obj: 1, prop: MirProp::Computed(0), optional: true }),
        assign(0, MirOp::CallMember {
            obj: 4,
            prop: MirProp::Named("push".to_string()),
            args: vec![MirCallArg::Value(0)],
            optional: false,
        }),
        op_stmt(MirOp::ConsoleBegin { stderr: true }),
        op_stmt(MirOp::ConsoleSpace),
        op_stmt(MirOp::ConsolePrint { value: 1 }),
        op_stmt(MirOp::ConsoleEnd),
        assign(3, MirOp::MathCall { method: "sqrt".to_string(), args: vec![3] }),
        assign(1, MirOp::StringCall { method: "fromCodePoint".to_string(), args: vec![0] }),
        assign(0, MirOp::JsonCall { method: "parse".to_string(), args: vec![1] }),
        assign(6, MirOp::ParseCall { name: "parseInt".to_string(), args: vec![1] }),
        assign(0, MirOp::AtomicCall { callee: 13 }),
        assign(0, MirOp::CallValue {
            callee: 13,
            args: vec![MirCallArg::Value(0), MirCallArg::Spread(4, sp())],
        }),
        assign(0, MirOp::CallPlain { decl: 3, args: vec![MirCallArg::Value(0)] }),
        assign(0, MirOp::CallGeneric {
            decl_span: 1234,
            type_args: vec![Type::Int64, Type::String],
            args: vec![],
        }),
        assign(0, MirOp::CallNative {
            symbol: "sym".to_string(),
            trace_name: "tr".to_string(),
            args: vec![MirCallArg::Value(0)],
        }),
        assign(0, MirOp::CallStatic {
            class: "Foo".to_string(),
            type_args: vec![Type::Int64],
            name: "bar".to_string(),
            args: vec![],
        }),
        assign(0, MirOp::CallSuperMethod { name: "bar".to_string(), args: vec![] }),
        op_stmt(MirOp::SuperCtor { args: vec![MirCallArg::Value(0)], forward: true }),
        assign(13, MirOp::FnValue { decl_span: 777 }),
        assign(13, MirOp::MakeClosure { body: 2, captures: vec![7, 0] }),
        assign(13, MirOp::BoundMethod { obj: 8, name: "m".to_string() }),
        assign(8, MirOp::New {
            class: "Foo".to_string(),
            type_args: vec![],
            args: vec![MirCallArg::Value(0)],
        }),
        assign(5, MirOp::NewBuiltin {
            kind: "Error".to_string(),
            type_args: vec![],
            args: vec![MirCallArg::Value(1)],
        }),
        assign(0, MirOp::LoadStaticField { class: "Foo".to_string(), field: "sf".to_string() }),
        assign(0, MirOp::LoadNamedField { obj: 8, name: "f".to_string() }),
        assign(2, MirOp::InstanceOf { obj: 8, target: "Foo".to_string() }),
        assign(1, MirOp::AssignErrorMessage { obj: 5, value: 1 }),
        op_stmt(MirOp::StoreNamedField { obj: 8, name: "f".to_string(), value: 0 }),
        assign(0, MirOp::CallC { decl: 5, args: vec![] }),
        assign(10, MirOp::AddrOf {
            root: MirPlaceRoot::Local(14),
            steps: vec![MirPlaceStep::Field("a".to_string())],
            pointee: Type::Int8,
        }),
        assign(0, MirOp::DerefLoad { ptr: 10 }),
        op_stmt(MirOp::DerefStore { ptr: 10, value: 0 }),
        assign(10, MirOp::PtrAdd { ptr: 10, offset: 0, pointee: Type::Int32, subtract: false }),
        assign(10, MirOp::PtrAdd { ptr: 10, offset: 0, pointee: Type::Int32, subtract: true }),
        assign(0, MirOp::PtrFieldGet { ptr: 10, name: "x".to_string() }),
        op_stmt(MirOp::PtrFieldSet { ptr: 10, name: "x".to_string(), value: 0 }),
        op_stmt(MirOp::PlaceStore {
            root: MirPlaceRoot::Local(8),
            steps: vec![MirPlaceStep::Field("f".to_string())],
            value: 0,
        }),
        assign(0, MirOp::PlaceLoad {
            root: MirPlaceRoot::Global("g".to_string()),
            steps: vec![MirPlaceStep::Index(0)],
        }),
        assign(0, MirOp::PlaceCall {
            root: MirPlaceRoot::This,
            steps: vec![],
            name: "m".to_string(),
            args: vec![],
        }),
        assign(0, MirOp::PlaceLoad {
            root: MirPlaceRoot::Deref(10),
            steps: vec![MirPlaceStep::Field("y".to_string()), MirPlaceStep::Index(0)],
        }),
        assign(0, MirOp::LoadElement { arr: 4, index: 0, elem_ty: Type::Int64, retain: true }),
        op_stmt(MirOp::StoreElement {
            arr: 4,
            index: 0,
            value: 0,
            elem_ty: Type::Int64,
            release_old: false,
        }),
        op_stmt(MirOp::BoundsCheck { arr: 4, index: 0 }),
        assign(0, MirOp::ArrayLength { arr: 4 }),
        assign(0, MirOp::MapLength { map: 12 }),
        assign(0, MirOp::StrLenChars { src: 1 }),
        assign(0, MirOp::ForEachMapNext {
            map: 12,
            index: 0,
            key_ty: Type::String,
            val_ty: Some(Type::Int64),
            keys_only: false,
        }),
        assign(0, MirOp::ForEachMapNext {
            map: 12,
            index: 0,
            key_ty: Type::String,
            val_ty: None,
            keys_only: true,
        }),
        assign(0, MirOp::LoadTupleField { obj: 9, index: 1 }),
        assign(4, MirOp::ArrayRest { arr: 4, from: 2, elem_ty: Type::Int64 }),
        assign(8, MirOp::ObjectRest { src: 8, target: Type::Named("Foo".to_string(), vec![]) }),
        assign(9, MirOp::TupleRest { src: 9, from: 1, target: Type::Tuple(vec![Type::String]) }),
        assign(2, MirOp::NullablePresent { src: 6 }),
        assign(0, MirOp::UnwrapNullable { src: 6, inner: Type::Int64 }),
        assign(0, MirOp::UnwrapLiteralUnion { src: 0, target: Type::Int64 }),
        assign(5, MirOp::ErrorNew { src: 1 }),
        assign(5, MirOp::CatchValue),
        assign(0, MirOp::Splice { body: 1 }),
        op_stmt(MirOp::PanicMsg("boom \"x\"".to_string())),
        op_stmt(MirOp::GenFnBody { decl: 2 }),
        op_stmt(MirOp::GenClassBodies { class: "Foo".to_string() }),
        op_stmt(MirOp::DeclareFn { decl: 2 }),
        assign(0, MirOp::Await { promise: 6 }),
        assign(0, MirOp::AwaitResult { promise: 6 }),
        assign(0, MirOp::PromiseCall { method: "all".to_string(), args: vec![4] }),
        stmt(MirStmtKind::StoreLocal { local: 0, src: 0 }),
        stmt(MirStmtKind::StoreGlobal { name: "g".to_string(), src: 1 }),
        stmt(MirStmtKind::StoreStatic {
            class: "Foo".to_string(),
            type_args: vec![Type::Int64],
            field: "sf".to_string(),
            src: 0,
        }),
        stmt(MirStmtKind::Retain(1)),
        stmt(MirStmtKind::Release(1)),
        stmt(MirStmtKind::HandlerPop),
        stmt(MirStmtKind::DeclareLocal(7)),
        stmt(MirStmtKind::StrCharIterNext { src: 1, pos: 0, cp: 0, next: 0, ok: 2 }),
        stmt(MirStmtKind::GuardObj(8)),
        stmt(MirStmtKind::GuardCell(7)),
        stmt(MirStmtKind::GuardGlobal("g".to_string())),
        stmt(MirStmtKind::GuardStatic { class: "Foo".to_string(), field: "sf".to_string() }),
        stmt(MirStmtKind::Unguard),
    ];
    let body = MirBody {
        span: sp(),
        name: "hand".to_string(),
        locals,
        blocks: vec![
            block(std::mem::take(&mut stmts), MirTermKind::Branch { cond: 2, then_b: 1, else_b: 2 }),
            block(vec![], MirTermKind::Setjmp { normal: 2, landing: 3 }),
            block(vec![], MirTermKind::Return(Some(0))),
            block(vec![], MirTermKind::Throw(5)),
            block(vec![], MirTermKind::Rethrow(5)),
            block(vec![], MirTermKind::Goto(0)),
            block(vec![], MirTermKind::Return(None)),
            block(vec![], MirTermKind::Suspend { promise: 6, next: 0, state: 3 }),
            block(vec![], MirTermKind::Dispatch),
            block(vec![], MirTermKind::Unreachable),
        ],
        prefix: BodyPrefix::None,
        this_local: None,
        capture_count: 0,
        param_count: 0,
        result_ty: None,
        decl: None,
        ret_ty: Type::Void,
        is_async: false,
        block_landing: vec![],
        frame_locals: vec![],
        async_states: vec![],
    };
    let program = MirProgram {
        span: sp(),
        bodies: vec![body],
        body_by_span: HashMap::new(),
        fn_decls: vec![],
        fn_decl_by_span: HashMap::new(),
        classes: vec![],
        class_by_name: HashMap::new(),
        interfaces: vec![],
        aliases: vec![],
        main: 0,
        globals: vec![],
        shared_statics: vec![],
        c_functions: HashMap::new(),
        value_types: HashMap::new(),
    };
    print!("{}", program.dump());
}
