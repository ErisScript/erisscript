//! Phase 10: retain/release elision on the MIR.
//!
//! The lowering makes ownership explicit (`Retain` / `Release`
//! statements, retaining `Copy` loads), which is correct but chatty:
//! a value produced in one branch and merged into a result slot is
//! retained for the slot and then released as a temporary; a
//! variable loaded only to read a field is retained and released
//! around the read. This pass removes such provably redundant
//! pairs. It is deliberately conservative — every rule requires an
//! exact whole-body use profile for the locals involved, and any
//! shape not matching the profile is left untouched:
//!
//! - **Rule A (branch-result transfer).** In one block:
//!   `dst = raw_load src; retain dst; <only retain/release of other
//!   locals>; release src`, where `src`'s only uses in the body are
//!   that load and that release. The retain and the release cancel:
//!   the reference `src` held simply becomes the slot's.
//! - **Rule B (borrow-only copy elision).** A temporary defined by
//!   `t = copy x` (or `t = load_global g`) whose every use is a
//!   borrowing read inside the defining block, followed by its
//!   single `release t` in that block, becomes a raw load with the
//!   release deleted: the source (a slot variable, or — with a
//!   call-free window — a global) holds its reference for the whole
//!   window, so the copy's retain/release pair is unobservable.
//! - **Rule C (copy-to-return transfer).** In one block:
//!   `t = copy x; ...; release x; return t`, where `x`'s only uses
//!   in the body are the copy and that release and `t`'s only use
//!   is the return. The copy becomes a raw load and the release is
//!   deleted: the caller receives the reference `x` held.
//!
//! Soundness notes: a rule fires only when no statement between the
//! paired points can throw, store, or otherwise observe or disturb
//! the reference count of the value involved, and when no other
//! path (exception landing pads included — their releases are
//! ordinary statements in other blocks and count as uses) can
//! release the same reference. When in doubt, the pair stays.

use crate::types::is_heap_owning;
use crate::{
    LocalId, MirBody, MirOp, MirProgram, MirStmtKind, MirTermKind,
};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UseKind {
    /// The op reads the value; ownership stays with the local.
    Borrow,
    /// Ownership transfers to the consumer (store, call argument,
    /// return, throw, ...); the local must not be released after.
    Consume,
    Retain,
    Release,
    /// A write to the local itself (StoreLocal target, UpdateLocal).
    Write,
    /// Anything not classified above: treated as opaque.
    Other,
}

#[derive(Debug, Clone, Copy)]
struct UseSite {
    block: usize,
    /// Statement index, or None for the block terminator.
    stmt: Option<usize>,
    kind: UseKind,
}

fn call_args_uses(args: &[crate::MirCallArg], out: &mut Vec<(LocalId, UseKind)>) {
    for arg in args {
        match arg {
            crate::MirCallArg::Value(id) => out.push((*id, UseKind::Consume)),
            crate::MirCallArg::Spread(id, _) => out.push((*id, UseKind::Borrow)),
        }
    }
}

fn place_uses(root: &crate::MirPlaceRoot, steps: &[crate::MirPlaceStep], out: &mut Vec<(LocalId, UseKind)>) {
    match root {
        crate::MirPlaceRoot::Local(id) => out.push((*id, UseKind::Other)),
        crate::MirPlaceRoot::Deref(id) => out.push((*id, UseKind::Other)),
        crate::MirPlaceRoot::Global(_) | crate::MirPlaceRoot::This => {}
    }
    for step in steps {
        if let crate::MirPlaceStep::Index(id) = step {
            out.push((*id, UseKind::Borrow));
        }
    }
}

fn op_uses(op: &MirOp, out: &mut Vec<(LocalId, UseKind)>) {
    use UseKind::*;
    match op {
        MirOp::ConstInt(_)
        | MirOp::ConstFloat(_)
        | MirOp::ConstBool(_)
        | MirOp::ConstNull
        | MirOp::ConstString(_)
        | MirOp::Zero
        | MirOp::LoadGlobal(_)
        | MirOp::RawLoadGlobal(_)
        | MirOp::CatchValue
        | MirOp::FnValue { .. }
        | MirOp::LoadStaticField { .. }
        | MirOp::ConsoleBegin { .. }
        | MirOp::ConsoleSpace
        | MirOp::ConsoleEnd
        | MirOp::Splice { .. }
        | MirOp::PanicMsg(_)
        | MirOp::GenFnBody { .. }
        | MirOp::GenClassBodies { .. }
        | MirOp::DeclareFn { .. } => {}
        MirOp::Copy(id) | MirOp::RawLoad(id) => out.push((*id, Borrow)),
        MirOp::Convert { src, .. } | MirOp::AdjustStatic { src, .. } => out.push((*src, Other)),
        MirOp::Binary { l, r, .. }
        | MirOp::StrConcat { l, r }
        | MirOp::ValuesEqual { l, r } => {
            out.push((*l, Borrow));
            out.push((*r, Borrow));
        }
        MirOp::StrAppendLocal { var, r } => {
            // The variable's reference is consumed and replaced by
            // the op: opaque for elision purposes (never a borrow,
            // so no rule may treat a neighbouring copy of the
            // variable as covered by it).
            out.push((*var, Other));
            out.push((*r, Borrow));
        }
        MirOp::StrAppendGlobal { r, .. } => {
            // The global is not a local; the op is also absent from
            // the `op_can_call` whitelist, so Rule B's global window
            // check conservatively rejects any window containing it.
            out.push((*r, Borrow));
        }
        MirOp::Unary { arg, .. } | MirOp::Bump { src: arg, .. } => out.push((*arg, Borrow)),
        MirOp::ToString { src } => out.push((*src, Other)),
        MirOp::Compound { cur, value, .. } => {
            out.push((*cur, Borrow));
            out.push((*value, Borrow));
        }
        MirOp::UpdateLocal { local, .. } => out.push((*local, Write)),
        MirOp::UpdateProp { obj, .. } => out.push((*obj, Other)),
        MirOp::ArrayLiteral { elems, .. } => {
            for elem in elems {
                match elem {
                    crate::MirArrayElem::Single(id) => out.push((*id, Consume)),
                    crate::MirArrayElem::Spread(id) => out.push((*id, Borrow)),
                }
            }
        }
        MirOp::ObjectLiteral { fields, .. } => {
            for (_, id) in fields {
                out.push((*id, Consume));
            }
        }
        MirOp::MapLiteral { items, .. } => {
            // Map literal values are NOT consumed (the runtime
            // retains its own references on insertion).
            for (_, id) in items {
                out.push((*id, Borrow));
            }
        }
        MirOp::MemberGet { obj, .. }
        | MirOp::LoadNamedField { obj, .. }
        | MirOp::InstanceOf { obj, .. }
        | MirOp::LoadTupleField { obj, .. }
        | MirOp::ObjectRest { src: obj, .. }
        | MirOp::TupleRest { src: obj, .. }
        | MirOp::ArrayRest { arr: obj, .. } => out.push((*obj, Borrow)),
        MirOp::CallMember { obj, args, .. } => {
            out.push((*obj, Borrow));
            call_args_uses(args, out);
        }
        MirOp::ConsolePrint { value } => out.push((*value, Consume)),
        MirOp::MathCall { args, .. }
        | MirOp::StringCall { args, .. }
        | MirOp::JsonCall { args, .. }
        | MirOp::ParseCall { args, .. } => {
            for id in args {
                out.push((*id, Consume));
            }
        }
        MirOp::PromiseCall { args, .. } => {
            for id in args {
                out.push((*id, Consume));
            }
        }
        MirOp::CallValue { callee, args } => {
            out.push((*callee, Consume));
            call_args_uses(args, out);
        }
        MirOp::AtomicCall { callee } => out.push((*callee, Consume)),
        MirOp::CallPlain { args, .. }
        | MirOp::CallGeneric { args, .. }
        | MirOp::CallNative { args, .. }
        | MirOp::CallStatic { args, .. }
        | MirOp::CallSuperMethod { args, .. }
        | MirOp::SuperCtor { args, .. }
        | MirOp::New { args, .. }
        | MirOp::NewBuiltin { args, .. }
        | MirOp::CallC { args, .. } => call_args_uses(args, out),
        MirOp::MakeClosure { captures, .. } => {
            for id in captures {
                out.push((*id, Other));
            }
        }
        MirOp::BoundMethod { obj, .. } => out.push((*obj, Borrow)),
        MirOp::AssignErrorMessage { obj, value } => {
            out.push((*obj, Other));
            out.push((*value, Consume));
        }
        MirOp::StoreNamedField { obj, value, .. } => {
            out.push((*obj, Borrow));
            out.push((*value, Consume));
        }
        MirOp::AddrOf { root, steps, .. }
        | MirOp::PlaceLoad { root, steps } => place_uses(root, steps, out),
        MirOp::DerefLoad { ptr } | MirOp::PtrFieldGet { ptr, .. } => out.push((*ptr, Borrow)),
        MirOp::DerefStore { ptr, value } | MirOp::PtrFieldSet { ptr, value, .. } => {
            out.push((*ptr, Borrow));
            out.push((*value, Consume));
        }
        MirOp::PtrAdd { ptr, offset, .. } => {
            out.push((*ptr, Borrow));
            out.push((*offset, Borrow));
        }
        MirOp::PlaceStore { root, steps, value } => {
            place_uses(root, steps, out);
            out.push((*value, Consume));
        }
        MirOp::PlaceCall { root, steps, args, .. } => {
            place_uses(root, steps, out);
            call_args_uses(args, out);
        }
        MirOp::LoadElement { arr, index, .. }
        | MirOp::BoundsCheck { arr, index } => {
            out.push((*arr, Borrow));
            out.push((*index, Borrow));
        }
        MirOp::StoreElement { arr, index, value, .. } => {
            out.push((*arr, Borrow));
            out.push((*index, Borrow));
            out.push((*value, Consume));
        }
        MirOp::ArrayLength { arr } | MirOp::MapLength { map: arr } => out.push((*arr, Borrow)),
        MirOp::StrLenChars { src } => out.push((*src, Borrow)),
        MirOp::ForEachMapNext { map, index, .. } => {
            out.push((*map, Borrow));
            out.push((*index, Borrow));
        }
        MirOp::NullablePresent { src } | MirOp::UnwrapNullable { src, .. } => {
            out.push((*src, Borrow))
        }
        MirOp::UnwrapLiteralUnion { src, .. } => out.push((*src, Other)),
        MirOp::ErrorNew { src } => out.push((*src, Consume)),
        MirOp::Await { promise } | MirOp::AwaitResult { promise } => {
            out.push((*promise, Consume))
        }
    }
}

fn stmt_uses(kind: &MirStmtKind, out: &mut Vec<(LocalId, UseKind)>) {
    match kind {
        MirStmtKind::Assign { op, .. } => op_uses(op, out),
        MirStmtKind::Op(op) => op_uses(op, out),
        MirStmtKind::StoreLocal { local, src } => {
            out.push((*src, UseKind::Consume));
            out.push((*local, UseKind::Write));
        }
        MirStmtKind::StoreGlobal { src, .. } | MirStmtKind::StoreStatic { src, .. } => {
            out.push((*src, UseKind::Consume));
        }
        MirStmtKind::Retain(id) => out.push((*id, UseKind::Retain)),
        MirStmtKind::Release(id) => out.push((*id, UseKind::Release)),
        MirStmtKind::DeclareLocal(_) | MirStmtKind::HandlerPop | MirStmtKind::Unguard => {}
        MirStmtKind::StrCharIterNext { src, pos, cp, next, ok } => {
            out.push((*src, UseKind::Borrow));
            out.push((*pos, UseKind::Borrow));
            out.push((*cp, UseKind::Write));
            out.push((*next, UseKind::Write));
            out.push((*ok, UseKind::Write));
        }
        MirStmtKind::GuardObj(id) | MirStmtKind::GuardCell(id) => out.push((*id, UseKind::Borrow)),
        MirStmtKind::GuardGlobal(_) | MirStmtKind::GuardStatic { .. } => {}
    }
}

fn term_uses(kind: &MirTermKind, out: &mut Vec<(LocalId, UseKind)>) {
    match kind {
        MirTermKind::Goto(_) | MirTermKind::Unreachable | MirTermKind::Dispatch => {}
        MirTermKind::Branch { cond, .. } => out.push((*cond, UseKind::Borrow)),
        MirTermKind::Return(Some(id)) => out.push((*id, UseKind::Consume)),
        MirTermKind::Return(None) => {}
        MirTermKind::Throw(id) | MirTermKind::Rethrow(id) => out.push((*id, UseKind::Consume)),
        MirTermKind::Setjmp { .. } => {}
        MirTermKind::Suspend { promise, .. } => out.push((*promise, UseKind::Consume)),
    }
}

/// Per-body analysis: definitions and uses of every local.
struct Analysis {
    /// local -> [(block, stmt)] of `Assign` definitions.
    defs: HashMap<LocalId, Vec<(usize, usize)>>,
    /// local -> all use sites.
    uses: HashMap<LocalId, Vec<UseSite>>,
}

fn analyze(body: &MirBody) -> Analysis {
    let mut defs: HashMap<LocalId, Vec<(usize, usize)>> = HashMap::new();
    let mut uses: HashMap<LocalId, Vec<UseSite>> = HashMap::new();
    let mut buf: Vec<(LocalId, UseKind)> = Vec::new();
    for (bi, block) in body.blocks.iter().enumerate() {
        for (si, stmt) in block.stmts.iter().enumerate() {
            if let MirStmtKind::Assign { dst, .. } = &stmt.kind {
                defs.entry(*dst).or_default().push((bi, si));
            }
            buf.clear();
            stmt_uses(&stmt.kind, &mut buf);
            for (id, kind) in buf.drain(..) {
                uses.entry(id).or_default().push(UseSite { block: bi, stmt: Some(si), kind });
            }
        }
        buf.clear();
        term_uses(&block.term.kind, &mut buf);
        for (id, kind) in buf.drain(..) {
            uses.entry(id).or_default().push(UseSite { block: bi, stmt: None, kind });
        }
    }
    Analysis { defs, uses }
}

/// A local is an elision candidate source/temp when it is an
/// anonymous slot local of a heap-owning type.
fn is_temp(body: &MirBody, id: LocalId) -> bool {
    body.locals.get(id).is_some_and(|l| {
        l.name.is_none() && l.kind == crate::LocalKind::Slot && is_heap_owning(&l.ty)
    })
}

fn is_named_slot(body: &MirBody, id: LocalId) -> bool {
    body.locals.get(id).is_some_and(|l| {
        l.name.is_some() && l.kind == crate::LocalKind::Slot && is_heap_owning(&l.ty)
    })
}

/// Does the op contain a call (or anything that can run arbitrary
/// code / store to a global)?
fn op_can_call(op: &MirOp) -> bool {
    !matches!(
        op,
        MirOp::ConstInt(_)
            | MirOp::ConstFloat(_)
            | MirOp::ConstBool(_)
            | MirOp::ConstNull
            | MirOp::ConstString(_)
            | MirOp::Zero
            | MirOp::Copy(_)
            | MirOp::LoadGlobal(_)
            | MirOp::RawLoadGlobal(_)
            | MirOp::RawLoad(_)
            | MirOp::Convert { .. }
            | MirOp::AdjustStatic { .. }
            | MirOp::Binary { .. }
            | MirOp::Unary { .. }
            | MirOp::Bump { .. }
            | MirOp::Compound { .. }
            | MirOp::ValuesEqual { .. }
            | MirOp::MemberGet { .. }
            | MirOp::LoadNamedField { .. }
            | MirOp::InstanceOf { .. }
            | MirOp::LoadTupleField { .. }
            | MirOp::LoadElement { .. }
            | MirOp::BoundsCheck { .. }
            | MirOp::ArrayLength { .. }
            | MirOp::MapLength { .. }
            | MirOp::StrLenChars { .. }
            | MirOp::NullablePresent { .. }
            | MirOp::UnwrapNullable { .. }
            | MirOp::ArrayRest { .. }
            | MirOp::ObjectRest { .. }
            | MirOp::TupleRest { .. }
            | MirOp::LoadStaticField { .. }
            | MirOp::FnValue { .. }
            | MirOp::CatchValue
            | MirOp::ConsoleBegin { .. }
            | MirOp::ConsoleSpace
            | MirOp::ConsoleEnd
    )
}

/// Run the enabled rules over one body; returns the number of
/// retain/release statements (or retaining loads) eliminated.
fn optimize_body_with(body: &mut MirBody, rules: (bool, bool, bool)) -> usize {
    let mut eliminated = 0usize;
    // Statement removals/replacements are collected per block and
    // applied after each rule's scan (indices stay valid per rule).
    //
    // ---- Rule A: branch-result transfer --------------------------
    if rules.0 {
        let analysis = analyze(body);
        let mut removals: Vec<(usize, usize)> = Vec::new(); // (block, stmt)
        for (bi, block) in body.blocks.iter().enumerate() {
            let mut i = 0usize;
            while i < block.stmts.len() {
                let MirStmtKind::Assign { dst, op: MirOp::RawLoad(src) } = &block.stmts[i].kind
                else {
                    i += 1;
                    continue;
                };
                let (dst, src) = (*dst, *src);
                if src == dst || !is_heap_owning(&body.locals[dst].ty) {
                    i += 1;
                    continue;
                }
                // Find Retain(dst) after i, then Release(src) after
                // that, with only Retain/Release statements between.
                let mut retain_at: Option<usize> = None;
                let mut release_at: Option<usize> = None;
                let mut j = i + 1;
                while j < block.stmts.len() {
                    match &block.stmts[j].kind {
                        MirStmtKind::Retain(id) if *id == dst && retain_at.is_none() => {
                            retain_at = Some(j);
                        }
                        MirStmtKind::Release(id) if *id == src && retain_at.is_some() => {
                            release_at = Some(j);
                            break;
                        }
                        MirStmtKind::Retain(_) | MirStmtKind::Release(_) => {}
                        _ => break,
                    }
                    j += 1;
                }
                let (Some(r), Some(rel)) = (retain_at, release_at) else {
                    i += 1;
                    continue;
                };
                // src's whole-body uses: exactly the RawLoad at i
                // and the Release at rel.
                let src_uses = analysis.uses.get(&src).cloned().unwrap_or_default();
                let ok = src_uses.len() == 2
                    && src_uses.iter().any(|u| {
                        u.block == bi && u.stmt == Some(i) && u.kind == UseKind::Borrow
                    })
                    && src_uses.iter().any(|u| {
                        u.block == bi && u.stmt == Some(rel) && u.kind == UseKind::Release
                    });
                if ok {
                    removals.push((bi, r));
                    removals.push((bi, rel));
                    eliminated += 2;
                }
                i += 1;
            }
        }
        apply_removals(body, &removals);
    }
    // ---- Rule B: borrow-only copy elision ------------------------
    if rules.1 {
        let analysis = analyze(body);
        let mut removals: Vec<(usize, usize)> = Vec::new();
        let mut replacements: Vec<(usize, usize, MirOp)> = Vec::new();
        for (bi, block) in body.blocks.iter().enumerate() {
            for (si, stmt) in block.stmts.iter().enumerate() {
                let MirStmtKind::Assign { dst, op } = &stmt.kind else { continue };
                let t = *dst;
                if !is_temp(body, t) {
                    continue;
                }
                // The definition must be the local's only one.
                if analysis.defs.get(&t).map(|d| d.len()) != Some(1) {
                    continue;
                }
                enum Src {
                    Local(LocalId),
                    Global(String),
                }
                let src = match op {
                    MirOp::Copy(x) if is_named_slot(body, *x) => Src::Local(*x),
                    MirOp::LoadGlobal(name) => Src::Global(name.clone()),
                    _ => continue,
                };
                // All uses of t: borrows inside (def, release) in
                // this block, plus exactly one Release in this
                // block after them.
                let uses = analysis.uses.get(&t).cloned().unwrap_or_default();
                let mut release_at: Option<usize> = None;
                let mut ok = !uses.is_empty();
                for u in &uses {
                    match u.kind {
                        UseKind::Release if u.block == bi && u.stmt.is_some() => {
                            if release_at.is_some() {
                                ok = false;
                                break;
                            }
                            release_at = Some(u.stmt.unwrap());
                        }
                        UseKind::Borrow if u.block == bi && u.stmt.is_some() => {
                            let at = u.stmt.unwrap();
                            if at <= si {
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
                let Some(rel) = release_at else { continue };
                if !ok || uses.iter().any(|u| {
                    u.kind == UseKind::Borrow && u.stmt.is_some_and(|at| at >= rel)
                }) {
                    continue;
                }
                // Window safety: between the def and the release,
                // the source must be undisturbed.
                let window_ok = match &src {
                    Src::Local(x) => {
                        // No statement in the window references x.
                        let x_uses = analysis.uses.get(x).cloned().unwrap_or_default();
                        !x_uses.iter().any(|u| {
                            u.block == bi
                                && u.stmt.is_some_and(|at| at > si && at < rel)
                        })
                    }
                    Src::Global(name) => {
                        // No calls and no store to the same global
                        // inside the window.
                        block.stmts[si + 1..rel].iter().all(|s| match &s.kind {
                            MirStmtKind::Assign { op, .. } | MirStmtKind::Op(op) => {
                                !op_can_call(op)
                            }
                            MirStmtKind::StoreGlobal { name: n, .. } => n != name,
                            MirStmtKind::StoreLocal { .. }
                            | MirStmtKind::StoreStatic { .. } => true,
                            _ => true,
                        })
                    }
                };
                if !window_ok {
                    continue;
                }
                let new_op = match &src {
                    Src::Local(x) => MirOp::RawLoad(*x),
                    Src::Global(name) => MirOp::RawLoadGlobal(name.clone()),
                };
                replacements.push((bi, si, new_op));
                removals.push((bi, rel));
                eliminated += 2;
            }
        }
        for (bi, si, new_op) in replacements {
            if let MirStmtKind::Assign { op, .. } = &mut body.blocks[bi].stmts[si].kind {
                *op = new_op;
            }
        }
        apply_removals(body, &removals);
    }
    // ---- Rule C: copy-to-return transfer -------------------------
    if rules.2 {
        let analysis = analyze(body);
        let mut removals: Vec<(usize, usize)> = Vec::new();
        let mut replacements: Vec<(usize, usize, MirOp)> = Vec::new();
        for (bi, block) in body.blocks.iter().enumerate() {
            let MirTermKind::Return(Some(ret)) = &block.term.kind else { continue };
            let ret = *ret;
            if !is_temp(body, ret) {
                continue;
            }
            if analysis.defs.get(&ret).map(|d| d.len()) != Some(1) {
                continue;
            }
            // ret's only use is the return itself.
            let ret_uses = analysis.uses.get(&ret).cloned().unwrap_or_default();
            if !(ret_uses.len() == 1
                && ret_uses[0].block == bi
                && ret_uses[0].stmt.is_none()
                && ret_uses[0].kind == UseKind::Consume)
            {
                continue;
            }
            // Find ret's definition in this block: t = copy x.
            let mut found: Option<(usize, LocalId, usize)> = None; // (def stmt, x, release stmt)
            for (si, stmt) in block.stmts.iter().enumerate() {
                let MirStmtKind::Assign { dst, op: MirOp::Copy(x) } = &stmt.kind else {
                    continue;
                };
                if *dst != ret {
                    continue;
                }
                let x = *x;
                if !is_named_slot(body, x) {
                    continue;
                }
                // x's uses: exactly the copy and one Release(x)
                // later in this block.
                let x_uses = analysis.uses.get(&x).cloned().unwrap_or_default();
                let rel = x_uses.iter().find_map(|u| {
                    if u.kind == UseKind::Release && u.block == bi {
                        u.stmt
                    } else {
                        None
                    }
                });
                let ok = x_uses.len() == 2
                    && x_uses.iter().any(|u| {
                        u.block == bi && u.stmt == Some(si) && u.kind == UseKind::Borrow
                    })
                    && rel.is_some_and(|r| r > si);
                if ok {
                    found = Some((si, x, rel.unwrap()));
                }
            }
            if let Some((si, x, rel)) = found {
                replacements.push((bi, si, MirOp::RawLoad(x)));
                removals.push((bi, rel));
                eliminated += 2;
            }
        }
        for (bi, si, new_op) in replacements {
            if let MirStmtKind::Assign { op, .. } = &mut body.blocks[bi].stmts[si].kind {
                *op = new_op;
            }
        }
        apply_removals(body, &removals);
    }
    eliminated
}

fn apply_removals(body: &mut MirBody, removals: &[(usize, usize)]) {
    if removals.is_empty() {
        return;
    }
    let mut by_block: HashMap<usize, Vec<usize>> = HashMap::new();
    for (bi, si) in removals {
        by_block.entry(*bi).or_default().push(*si);
    }
    for (bi, mut idxs) in by_block {
        idxs.sort_unstable_by(|a, b| b.cmp(a));
        idxs.dedup();
        for si in idxs {
            body.blocks[bi].stmts.remove(si);
        }
    }
}

/// Run the elision pass over every body in the program.
pub fn optimize_program(program: &mut MirProgram) {
    // Debug/ablation switch: ERIS_RC_OPT=off|A|B|C|AB|AC|BC
    // restricts which rules run (default: all). Used to bisect
    // mis-elisions; the language suite runs with all rules on.
    let enabled = |rule: char| -> bool {
        match std::env::var("ERIS_RC_OPT") {
            Ok(v) if v == "off" => false,
            Ok(v) => v.contains(rule),
            Err(_) => true,
        }
    };
    let flags = (enabled('A'), enabled('B'), enabled('C'));
    for body in &mut program.bodies {
        if !body.blocks.is_empty() {
            optimize_body_with(body, flags);
        }
    }
}
