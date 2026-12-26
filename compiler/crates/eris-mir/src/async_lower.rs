//! Phase 8 MIR passes: task-sharing analysis and the async
//! state-machine transform.
//!
//! `mark_shared` decides which globals and static fields more than
//! one task can touch: a body is *task-reachable* when it is an
//! async body, or when a task-reachable body can call it (plain /
//! generic / static / super calls, closures created in it, function
//! values, spliced default/initializer bodies). Globals and statics
//! referenced from task-reachable bodies are marked shared; the
//! code generator then emits area guards for their compound updates
//! and the runtime publishes their heap values. Bodies that no task
//! can reach keep the fast path untouched.
//!
//! `transform_program` rewrites every async body into resumable
//! form: blocks are split at each `await` (the prefix ends in a
//! `Suspend` terminator, the continuation starts with
//! `AwaitResult`), `Setjmp` terminators become plain gotos (the
//! poll function installs per-segment handlers from
//! `block_landing`), and a liveness pass selects the locals that
//! live across a suspension — those are stored in the task frame
//! (`frame_locals`), everything else stays a poll-local stack slot.

use std::collections::HashSet;

use eris_checker::Type;

use crate::{
    BlockId, BodyId, LocalId, MirBody, MirCallArg, MirOp, MirProgram, MirStmtKind, MirTerm,
    MirTermKind,
};

// ======================================================================
// Shared analysis
// ======================================================================

fn body_has_await(body: &MirBody) -> bool {
    body.blocks.iter().any(|block| {
        block.stmts.iter().any(|stmt| match &stmt.kind {
            MirStmtKind::Assign { op, .. } | MirStmtKind::Op(op) => {
                matches!(op, MirOp::Await { .. })
            }
            _ => false,
        })
    })
}

/// Mark globals/statics referenced from task-reachable bodies.
pub fn mark_shared(program: &mut MirProgram) {
    // Call edges between bodies.
    let mut edges: Vec<Vec<BodyId>> = vec![Vec::new(); program.bodies.len()];
    let mut global_refs: Vec<HashSet<String>> = vec![HashSet::new(); program.bodies.len()];
    let mut static_refs: Vec<HashSet<(String, String)>> =
        vec![HashSet::new(); program.bodies.len()];
    let decl_body = |program: &MirProgram, decl: usize| -> Option<BodyId> {
        program.fn_decls.get(decl).and_then(|d| d.body)
    };
    for (id, body) in program.bodies.iter().enumerate() {
        let mut scan_op = |op: &MirOp,
                           edges: &mut Vec<BodyId>,
                           global_refs: &mut HashSet<String>,
                           static_refs: &mut HashSet<(String, String)>| {
            match op {
                MirOp::CallPlain { decl, .. } => {
                    if let Some(b) = decl_body(program, *decl) {
                        edges.push(b);
                    }
                }
                MirOp::CallGeneric { decl_span, .. } => {
                    if let Some(decl) = program.fn_decl_by_span.get(decl_span) {
                        if let Some(b) = decl_body(program, *decl) {
                            edges.push(b);
                        }
                    }
                }
                MirOp::CallStatic { class, name, .. } => {
                    if let Some(ci) = program.class_by_name.get(class) {
                        for member in &program.classes[*ci].members {
                            if let crate::MirMember::Method { decl, is_static: true } = member {
                                if program.fn_decls[*decl].name.as_deref() == Some(name.as_str())
                                {
                                    if let Some(b) = decl_body(program, *decl) {
                                        edges.push(b);
                                    }
                                }
                            }
                        }
                    }
                }
                MirOp::MakeClosure { body, .. } | MirOp::Splice { body } => {
                    edges.push(*body);
                }
                MirOp::FnValue { decl_span } => {
                    if let Some(decl) = program.fn_decl_by_span.get(decl_span) {
                        if let Some(b) = decl_body(program, *decl) {
                            edges.push(b);
                        }
                    }
                }
                MirOp::LoadGlobal(name) | MirOp::RawLoadGlobal(name) => {
                    global_refs.insert(name.clone());
                }
                MirOp::LoadStaticField { class, field } => {
                    static_refs.insert((class.clone(), field.clone()));
                }
                _ => {}
            }
        };
        for block in &body.blocks {
            for stmt in &block.stmts {
                match &stmt.kind {
                    MirStmtKind::Assign { op, .. } | MirStmtKind::Op(op) => {
                        scan_op(op, &mut edges[id], &mut global_refs[id], &mut static_refs[id]);
                    }
                    MirStmtKind::StoreGlobal { name, .. } => {
                        global_refs[id].insert(name.clone());
                    }
                    MirStmtKind::StoreStatic { class, field, .. } => {
                        static_refs[id].insert((class.clone(), field.clone()));
                    }
                    MirStmtKind::GuardGlobal(name) => {
                        global_refs[id].insert(name.clone());
                    }
                    MirStmtKind::GuardStatic { class, field } => {
                        static_refs[id].insert((class.clone(), field.clone()));
                    }
                    _ => {}
                }
            }
        }
    }
    // Seeds: async bodies (and an async main).
    let mut reachable: Vec<bool> = vec![false; program.bodies.len()];
    let mut work: Vec<BodyId> = Vec::new();
    for (id, body) in program.bodies.iter().enumerate() {
        if body.is_async || (id == program.main && body_has_await(body)) {
            reachable[id] = true;
            work.push(id);
        }
    }
    while let Some(id) = work.pop() {
        for next in &edges[id] {
            if !reachable[*next] {
                reachable[*next] = true;
                work.push(*next);
            }
        }
    }
    let mut shared_globals: HashSet<String> = HashSet::new();
    let mut shared_statics: HashSet<(String, String)> = HashSet::new();
    for (id, ok) in reachable.iter().enumerate() {
        if *ok {
            shared_globals.extend(global_refs[id].iter().cloned());
            shared_statics.extend(static_refs[id].iter().cloned());
        }
    }
    for global in &mut program.globals {
        if shared_globals.contains(&global.name) {
            global.shared = true;
        }
    }
    program.shared_statics = shared_statics.into_iter().collect();
    prune_dead_guards(program, &shared_globals);
}

/// Remove `GuardGlobal`/`GuardStatic` statements (and their paired
/// `Unguard`) for globals/statics that turned out not shared: the
/// guard itself is a no-op in code generation, but the bare
/// `Unguard` would still emit a runtime call on every execution.
/// Guard pairs nest in statement order within a body (a pair may
/// span blocks for short-circuit assignments), so a stack scan
/// pairs each `Unguard` with the most recent unclosed guard.
fn prune_dead_guards(program: &mut MirProgram, shared_globals: &HashSet<String>) {
    for body in &mut program.bodies {
        let mut remove: HashSet<(usize, usize)> = HashSet::new();
        let mut stack: Vec<bool> = Vec::new(); // per open guard: dead?
        for (bi, block) in body.blocks.iter().enumerate() {
            for (si, stmt) in block.stmts.iter().enumerate() {
                match &stmt.kind {
                    MirStmtKind::GuardGlobal(name) => {
                        let dead = !shared_globals.contains(name);
                        stack.push(dead);
                        if dead {
                            remove.insert((bi, si));
                        }
                    }
                    MirStmtKind::GuardStatic { class, field } => {
                        let dead = !program
                            .shared_statics
                            .contains(&(class.clone(), field.clone()));
                        stack.push(dead);
                        if dead {
                            remove.insert((bi, si));
                        }
                    }
                    MirStmtKind::GuardObj { .. } | MirStmtKind::GuardCell { .. } => {
                        stack.push(false);
                    }
                    MirStmtKind::Unguard => {
                        if let Some(dead) = stack.pop() {
                            if dead {
                                remove.insert((bi, si));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if !remove.is_empty() {
            for (bi, block) in body.blocks.iter_mut().enumerate() {
                let mut si = 0usize;
                block.stmts.retain(|_| {
                    let keep = !remove.contains(&(bi, si));
                    si += 1;
                    keep
                });
            }
        }
    }
}

// ======================================================================
// Async transform
// ======================================================================

pub fn transform_program(program: &mut MirProgram) -> Result<(), crate::MirError> {
    // The main body is async when it awaits at the top level.
    if body_has_await(&program.bodies[program.main]) {
        program.bodies[program.main].is_async = true;
    }
    // When the program uses async anywhere, main also runs through
    // the transform (as a task) even if it never awaits: code
    // generation drives the scheduler from main, and a plain
    // synchronous main would return before posted tasks settle.
    if program.bodies.iter().any(|b| b.is_async) {
        program.bodies[program.main].is_async = true;
    }
    for id in 0..program.bodies.len() {
        if program.bodies[id].is_async {
            check_no_spliced_await(program, id)?;
            let span = program.bodies[id].span;
            let body = std::mem::replace(
                &mut program.bodies[id],
                MirBody {
                    span,
                    name: String::new(),
                    locals: Vec::new(),
                    blocks: Vec::new(),
                    prefix: crate::BodyPrefix::None,
                    this_local: None,
                    capture_count: 0,
                    param_count: 0,
                    result_ty: None,
                    decl: None,
                    ret_ty: Type::Void,
                    is_async: false,
                    block_landing: Vec::new(),
                    frame_locals: Vec::new(),
                    async_states: Vec::new(),
                },
            );
            program.bodies[id] = transform_body(body);
        }
    }
    Ok(())
}

/// An `await` inside a spliced body (parameter default, field
/// initializer) cannot suspend the enclosing task — the splice is
/// inlined by codegen without block structure of its own — so it is
/// rejected in async bodies with a clear message.
fn check_no_spliced_await(program: &MirProgram, body_id: BodyId) -> Result<(), crate::MirError> {
    let body = &program.bodies[body_id];
    for block in &body.blocks {
        for stmt in &block.stmts {
            let op = match &stmt.kind {
                MirStmtKind::Assign { op, .. } | MirStmtKind::Op(op) => op,
                _ => continue,
            };
            if let MirOp::Splice { body: spliced } = op {
                if body_has_await(&program.bodies[*spliced]) {
                    return Err(crate::MirError::new(
                        "`await` in a parameter default or field initializer is not \
                         supported inside an async function yet",
                        stmt.span,
                    ));
                }
            }
        }
    }
    Ok(())
}

fn transform_body(mut body: MirBody) -> MirBody {
    // ---- pass 1: split blocks at awaits ----------------------------
    // Terminators still reference *old* block ids in this pass
    // (except `Suspend::next`, which names the new continuation);
    // pass 2 remaps them once every old block's entry fragment is
    // known (landings and branches can point forward).
    let mut new_blocks: Vec<crate::MirBlock> = Vec::new();
    let mut fragment_of: Vec<BlockId> = Vec::new(); // new block -> old block
    let mut entry_of: Vec<BlockId> = Vec::with_capacity(body.blocks.len());
    let mut states: Vec<BlockId> = Vec::new();
    states.push(0); // placeholder for the entry block
    let old_landing = std::mem::take(&mut body.block_landing);
    for (old_id, block) in std::mem::take(&mut body.blocks).into_iter().enumerate() {
        let mut cur_stmts: Vec<crate::MirStmt> = Vec::new();
        let mut cur_id = new_blocks.len();
        entry_of.push(cur_id);
        new_blocks.push(crate::MirBlock {
            stmts: Vec::new(),
            term: MirTerm { span: block.term.span, kind: MirTermKind::Unreachable },
        });
        fragment_of.push(old_id);
        for stmt in block.stmts {
            let is_await = matches!(
                &stmt.kind,
                MirStmtKind::Assign { op: MirOp::Await { .. }, .. }
            );
            if is_await {
                let (dst, promise) = match &stmt.kind {
                    MirStmtKind::Assign { dst, op: MirOp::Await { promise } } => (*dst, *promise),
                    _ => unreachable!(),
                };
                let state = states.len() as u32;
                // The continuation is the next block pushed.
                let next_id = new_blocks.len();
                // Finish the current fragment with the suspension.
                new_blocks[cur_id].stmts = std::mem::take(&mut cur_stmts);
                new_blocks[cur_id].term = MirTerm {
                    span: stmt.span,
                    kind: MirTermKind::Suspend { promise, next: next_id, state },
                };
                states.push(next_id);
                // The continuation starts with the await's result.
                cur_id = next_id;
                new_blocks.push(crate::MirBlock {
                    stmts: Vec::new(),
                    term: MirTerm { span: block.term.span, kind: MirTermKind::Unreachable },
                });
                fragment_of.push(old_id);
                cur_stmts.push(crate::MirStmt {
                    span: stmt.span,
                    kind: MirStmtKind::Assign {
                        dst,
                        op: MirOp::AwaitResult { promise },
                    },
                });
            } else {
                cur_stmts.push(stmt);
            }
        }
        new_blocks[cur_id].stmts = cur_stmts;
        new_blocks[cur_id].term = block.term;
    }
    // ---- pass 2: remap terminators and landings --------------------
    for block in &mut new_blocks {
        let kind = std::mem::replace(&mut block.term.kind, MirTermKind::Unreachable);
        block.term.kind = remap_term(kind, &entry_of);
    }
    let new_landing: Vec<Option<BlockId>> = fragment_of
        .iter()
        .map(|old| {
            old_landing
                .get(*old)
                .copied()
                .flatten()
                .map(|target| entry_of[target])
        })
        .collect();
    states[0] = entry_of[0];
    body.blocks = new_blocks;
    body.block_landing = new_landing;
    body.async_states = states;

    // ---- liveness: frame locals ------------------------------------
    body.frame_locals = compute_frame_locals(&body);
    body
}

fn remap_term(kind: MirTermKind, entry_of: &[BlockId]) -> MirTermKind {
    match kind {
        MirTermKind::Goto(b) => MirTermKind::Goto(entry_of[b]),
        MirTermKind::Branch { cond, then_b, else_b } => MirTermKind::Branch {
            cond,
            then_b: entry_of[then_b],
            else_b: entry_of[else_b],
        },
        MirTermKind::Setjmp { normal, .. } => MirTermKind::Goto(entry_of[normal]),
        other => other,
    }
}

/// Collect every local an op reads.
fn op_uses(op: &MirOp, out: &mut Vec<LocalId>) {
    fn args_uses(args: &[MirCallArg], out: &mut Vec<LocalId>) {
        for arg in args {
            match arg {
                MirCallArg::Value(id) | MirCallArg::Spread(id, _) => out.push(*id),
            }
        }
    }
    match op {
        MirOp::ConstInt(_)
        | MirOp::ConstFloat(_)
        | MirOp::ConstBool(_)
        | MirOp::ConstNull
        | MirOp::ConstString(_)
        | MirOp::Zero
        | MirOp::LoadGlobal(_)
        | MirOp::RawLoadGlobal(_)
        | MirOp::LoadStaticField { .. }
        | MirOp::ConsoleBegin { .. }
        | MirOp::ConsoleSpace
        | MirOp::ConsoleEnd
        | MirOp::CatchValue
        | MirOp::PanicMsg(_)
        | MirOp::GenFnBody { .. }
        | MirOp::GenClassBodies { .. }
        | MirOp::DeclareFn { .. }
        | MirOp::FnValue { .. } => {}
        MirOp::Copy(id)
        | MirOp::RawLoad(id)
        | MirOp::ToString { src: id }
        | MirOp::NullablePresent { src: id }
        | MirOp::ErrorNew { src: id }
        | MirOp::ConsolePrint { value: id }
        | MirOp::ArrayLength { arr: id }
        | MirOp::MapLength { map: id }
        | MirOp::StrLenChars { src: id }
        | MirOp::Await { promise: id }
        | MirOp::AwaitResult { promise: id } => out.push(*id),
        MirOp::Convert { src, .. }
        | MirOp::AdjustStatic { src, .. }
        | MirOp::UnwrapNullable { src, .. }
        | MirOp::UnwrapLiteralUnion { src, .. } => out.push(*src),
        MirOp::Binary { l, r, .. }
        | MirOp::StrConcat { l, r }
        | MirOp::ValuesEqual { l, r } => {
            out.push(*l);
            out.push(*r);
        }
        MirOp::StrAppendLocal { var, r } => {
            out.push(*var);
            out.push(*r);
        }
        MirOp::StrAppendGlobal { r, .. } => out.push(*r),
        MirOp::Unary { arg, .. } | MirOp::Bump { src: arg, .. } => out.push(*arg),
        MirOp::Compound { cur, value, .. } => {
            out.push(*cur);
            out.push(*value);
        }
        MirOp::UpdateLocal { local, .. } => out.push(*local),
        MirOp::UpdateProp { obj, prop, .. } => {
            out.push(*obj);
            if let crate::MirProp::Computed(id) = prop {
                out.push(*id);
            }
        }
        MirOp::ArrayLiteral { elems, .. } => {
            for elem in elems {
                match elem {
                    crate::MirArrayElem::Single(id) | crate::MirArrayElem::Spread(id) => {
                        out.push(*id)
                    }
                }
            }
        }
        MirOp::ObjectLiteral { fields, .. } => {
            for (_, value) in fields {
                out.push(*value);
            }
        }
        MirOp::MapLiteral { items, .. } => {
            for (_, value) in items {
                out.push(*value);
            }
        }
        MirOp::MemberGet { obj, prop, .. } => {
            out.push(*obj);
            if let crate::MirProp::Computed(id) = prop {
                out.push(*id);
            }
        }
        MirOp::CallMember { obj, prop, args, .. } => {
            out.push(*obj);
            if let crate::MirProp::Computed(id) = prop {
                out.push(*id);
            }
            args_uses(args, out);
        }
        MirOp::MathCall { args, .. }
        | MirOp::StringCall { args, .. }
        | MirOp::JsonCall { args, .. }
        | MirOp::ParseCall { args, .. } => {
            out.extend(args.iter().copied());
        }
        MirOp::PromiseCall { args, .. } => out.extend(args.iter().copied()),
        MirOp::CallValue { callee, args } => {
            out.push(*callee);
            args_uses(args, out);
        }
        MirOp::AtomicCall { callee } => out.push(*callee),
        MirOp::CallPlain { args, .. }
        | MirOp::CallGeneric { args, .. }
        | MirOp::CallNative { args, .. }
        | MirOp::CallStatic { args, .. }
        | MirOp::CallSuperMethod { args, .. }
        | MirOp::SuperCtor { args, .. }
        | MirOp::New { args, .. }
        | MirOp::NewBuiltin { args, .. } => args_uses(args, out),
        MirOp::MakeClosure { captures, .. } => out.extend(captures.iter().copied()),
        MirOp::BoundMethod { obj, .. } => out.push(*obj),
        MirOp::LoadNamedField { obj, .. } | MirOp::InstanceOf { obj, .. } => out.push(*obj),
        MirOp::AssignErrorMessage { obj, value } | MirOp::StoreNamedField { obj, value, .. } => {
            out.push(*obj);
            out.push(*value);
        }
        MirOp::LoadElement { arr, index, .. } | MirOp::BoundsCheck { arr, index } => {
            out.push(*arr);
            out.push(*index);
        }
        MirOp::StoreElement { arr, index, value, .. } => {
            out.push(*arr);
            out.push(*index);
            out.push(*value);
        }
        MirOp::ForEachMapNext { map, index, .. } => {
            out.push(*map);
            out.push(*index);
        }
        MirOp::LoadTupleField { obj, .. }
        | MirOp::ArrayRest { arr: obj, .. }
        | MirOp::ObjectRest { src: obj, .. }
        | MirOp::TupleRest { src: obj, .. } => out.push(*obj),
        MirOp::Splice { .. } => {}
        // Phase 9 ops.
        MirOp::CallC { args, .. } => args_uses(args, out),
        MirOp::AddrOf { root, steps, .. } => place_uses(root, steps, out),
        MirOp::DerefLoad { ptr } => out.push(*ptr),
        MirOp::DerefStore { ptr, value } => {
            out.push(*ptr);
            out.push(*value);
        }
        MirOp::PtrAdd { ptr, offset, .. } => {
            out.push(*ptr);
            out.push(*offset);
        }
        MirOp::PtrFieldGet { ptr, .. } => out.push(*ptr),
        MirOp::PtrFieldSet { ptr, value, .. } => {
            out.push(*ptr);
            out.push(*value);
        }
        MirOp::PlaceStore { root, steps, value } => {
            place_uses(root, steps, out);
            out.push(*value);
        }
        MirOp::PlaceLoad { root, steps } => place_uses(root, steps, out),
        MirOp::PlaceCall { root, steps, args, .. } => {
            place_uses(root, steps, out);
            args_uses(args, out);
        }
    }
}

fn place_uses(root: &crate::MirPlaceRoot, steps: &[crate::MirPlaceStep], out: &mut Vec<LocalId>) {
    if let crate::MirPlaceRoot::Local(id) | crate::MirPlaceRoot::Deref(id) = root {
        out.push(*id);
    }
    for step in steps {
        if let crate::MirPlaceStep::Index(id) = step {
            out.push(*id);
        }
    }
}

fn stmt_uses_defs(kind: &MirStmtKind, uses: &mut Vec<LocalId>, defs: &mut Vec<LocalId>) {
    match kind {
        MirStmtKind::Assign { dst, op } => {
            op_uses(op, uses);
            defs.push(*dst);
        }
        MirStmtKind::Op(op) => op_uses(op, uses),
        MirStmtKind::StoreLocal { local, src } => {
            uses.push(*src);
            uses.push(*local);
            defs.push(*local);
        }
        MirStmtKind::StoreGlobal { src, .. } | MirStmtKind::StoreStatic { src, .. } => {
            uses.push(*src);
        }
        MirStmtKind::Retain(id) | MirStmtKind::Release(id) => uses.push(*id),
        MirStmtKind::HandlerPop | MirStmtKind::Unguard => {}
        MirStmtKind::DeclareLocal(id) => defs.push(*id),
        MirStmtKind::StrCharIterNext { src, pos, cp, next, ok } => {
            uses.push(*src);
            uses.push(*pos);
            defs.push(*cp);
            defs.push(*next);
            defs.push(*ok);
        }
        MirStmtKind::GuardObj(id) | MirStmtKind::GuardCell(id) => uses.push(*id),
        MirStmtKind::GuardGlobal(_) | MirStmtKind::GuardStatic { .. } => {}
    }
}

fn term_uses(kind: &MirTermKind, uses: &mut Vec<LocalId>) {
    match kind {
        MirTermKind::Branch { cond, .. } => uses.push(*cond),
        MirTermKind::Return(Some(id)) | MirTermKind::Throw(id) | MirTermKind::Rethrow(id) => {
            uses.push(*id)
        }
        MirTermKind::Suspend { promise, .. } => uses.push(*promise),
        _ => {}
    }
}

fn successors(kind: &MirTermKind) -> Vec<BlockId> {
    match kind {
        MirTermKind::Goto(b) => vec![*b],
        MirTermKind::Branch { then_b, else_b, .. } => vec![*then_b, *else_b],
        MirTermKind::Setjmp { normal, landing } => vec![*normal, *landing],
        MirTermKind::Suspend { next, .. } => vec![*next],
        _ => Vec::new(),
    }
}

/// Locals live across any suspension, plus the parameter locals
/// (whose values exist only in the frame).
fn compute_frame_locals(body: &MirBody) -> Vec<LocalId> {
    let n_blocks = body.blocks.len();
    let mut live_in: Vec<HashSet<LocalId>> = vec![HashSet::new(); n_blocks];
    let mut live_out: Vec<HashSet<LocalId>> = vec![HashSet::new(); n_blocks];
    loop {
        let mut changed = false;
        for b in (0..n_blocks).rev() {
            let block = &body.blocks[b];
            let mut out_set: HashSet<LocalId> = HashSet::new();
            for succ in successors(&block.term.kind) {
                out_set.extend(live_in[succ].iter().copied());
            }
            let mut in_set = out_set.clone();
            let mut uses = Vec::new();
            term_uses(&block.term.kind, &mut uses);
            in_set.extend(uses);
            for stmt in block.stmts.iter().rev() {
                let (mut u, mut d) = (Vec::new(), Vec::new());
                stmt_uses_defs(&stmt.kind, &mut u, &mut d);
                for def in &d {
                    in_set.remove(def);
                }
                in_set.extend(u);
            }
            if in_set != live_in[b] || out_set != live_out[b] {
                live_in[b] = in_set;
                live_out[b] = out_set;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut frame: HashSet<LocalId> = HashSet::new();
    for (b, block) in body.blocks.iter().enumerate() {
        if let MirTermKind::Suspend { promise, next, .. } = &block.term.kind {
            frame.extend(live_in[*next].iter().copied());
            frame.insert(*promise);
            let _ = b;
        }
    }
    // Parameters live only in the frame.
    let start = match body.prefix {
        crate::BodyPrefix::This => 1,
        crate::BodyPrefix::Env => body.capture_count,
        crate::BodyPrefix::None => 0,
    };
    for id in start..start + body.param_count {
        frame.insert(id);
    }
    // The receiver is read from the frame's env slot on every entry,
    // so it must be frame-resident too.
    if let Some(this) = body.this_local {
        frame.insert(this);
    }
    // Capture locals are re-derived from the environment object on
    // every poll entry (their cells belong to the environment), so
    // they never need frame storage.
    if matches!(body.prefix, crate::BodyPrefix::Env) {
        for id in 0..body.capture_count {
            frame.remove(&id);
        }
    }
    let mut out: Vec<LocalId> = frame.into_iter().collect();
    out.sort_unstable();
    out
}
