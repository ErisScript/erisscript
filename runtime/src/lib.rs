//! ErisScript runtime library — linked statically into every compiled binary.
//!
//! This Rust crate is **bootstrap-stage scaffolding**, not the final
//! form: the decided end state (SPEC §8.5, PLAN.md Phase 11) is that the
//! compiler, the std library and this runtime are all rewritten in
//! ErisScript and Rust is eliminated entirely. Keep it minimal and
//! faithful to the semantics; do not gold-plate it for permanence.
//!
//! Phase 5 (PLAN.md): the memory-management and exception foundation.
//!
//! # Heap objects
//!
//! Every heap value (owned `string`, `T[]` array, `Error`) is an object
//! with a common 48-byte header:
//!
//! ```text
//! offset  0: refcount (u64; u64::MAX = immortal, used for literals)
//! offset  8: type tag (1 = string, 2 = array, 3 = error)
//! offset 16: cycle-collector registry: next pointer
//! offset 24: cycle-collector registry: prev pointer
//! offset 32: cycle-collector scratch (external-refcount computation)
//! offset 40: cycle-collector flags (bit 0 = reached from a root)
//! ```
//!
//! Payloads:
//! - string: `len: u64` at 48, `cap: u64` at 56, UTF-8 bytes at 64.
//! - array: `len: u64` at 48, `cap: u64` at 56, `elem_size: u64` at 64,
//!   `elem_kind: u64` at 72, `data: *mut u8` at 80 (separately allocated
//!   element buffer, so growth never moves the array object itself).
//! - error: `message: *mut u8` at 48 (an owned heap string object).
//!
//! `str` views are *not* objects: they travel as a borrowed `(ptr, len)`
//! byte pair and are never retained or released.
//!
//! # Ownership convention (mirrors the code generator)
//!
//! A heap object's refcount counts every owning reference, including
//! stack variables and in-flight temporaries. Producing a value (literal
//! materialisation, concatenation, call result, element load, ...) yields
//! an owned (+1) reference; storing into a variable / array element /
//! return transfers that reference; function parameters are borrowed
//! (the callee retains what it keeps). `eris_release` frees the object
//! the moment the count reaches zero — recursively releasing array
//! elements and an error's message — so release is deterministic.
//!
//! # Cycle collection
//!
//! Reference counting cannot reclaim reference cycles. The runtime keeps
//! a registry of every live heap object; `eris_collect_cycles` computes,
//! for each object, `refcount - (references from other heap objects)`.
//! Objects where that is positive are roots (something outside the heap
//! graph owns them); everything reachable from the roots is live, and
//! the rest is garbage even though its refcount never reached zero. The
//! pass runs automatically every 4096 allocations and can be called
//! directly. Immortal objects (literals) are never registered and are
//! skipped as edge targets. Soundness rests on the convention above:
//! every owning reference is counted at all times, so any object a
//! running program can still reach has a positive external count or is
//! reachable from one that does.
//!
//! # Exceptions
//!
//! `throw` / `try` / `catch` / `finally` are implemented with
//! setjmp/longjmp (PLAN.md Phase 5 allows this for v1; the runtime API
//! is shaped so landing pads can replace it later). Generated code
//! allocates a jmp_buf, registers a handler with `eris_exc_push`, and
//! calls libc `setjmp` directly. `eris_throw` pops the innermost
//! handler, stores the exception object through the handler's slot, and
//! longjmps to it; the generated landing code then runs the catch clause
//! and/or finally block and rethrows to propagate. With no handler,
//! `eris_throw` prints `uncaught exception: <message>` and exits 1.
//! Known v1 limitation of the setjmp design: local variables in frames
//! (or try blocks) that an exception unwinds *past* without landing are
//! not released — their refcounts leak on the exceptional path only.
//!
//! Which stream the print helpers write to is selected with
//! `eris_print_set_stream` (0 = stdout, 1 = stderr); the code generator
//! sets it at the start of every `console.*` call. This is a deliberate
//! v0.1 simplification to keep the print surface small.
//!
//! # Phase 8: tasks, promises, channels, sharing
//!
//! `async` functions run as tasks on a work-stealing-style scheduler
//! (a shared queue plus a condition variable; idle workers block, they
//! never spin). An async function value is executed by two generated
//! functions: a *create* function that packs the arguments into a task
//! frame and enqueues a *poll* function; the poll function is a state
//! machine that runs until it returns, throws, or suspends on an
//! unsettled promise, and is re-enqueued when that promise settles.
//!
//! Sharing follows SPEC §7.2: a heap object becomes *shared* (header
//! flags bit 1) the moment it is published to another task — passed
//! as an async argument/capture, resolved into a promise, sent on a
//! channel, or stored into an already-shared container. Marking is
//! deep (the whole reachable graph) and happens before publication,
//! while the publishing thread still has sole access, which maintains
//! the invariant *everything reachable from a shared object is
//! shared*. Shared objects use atomic refcount operations; compound
//! read-modify-write operations on shared objects/cells/globals run
//! under a striped reentrant lock (`eris_op_lock`), so one source
//! operation is indivisible. Multi-variable consistency is explicitly
//! NOT guaranteed. Objects that never cross a task keep the plain
//! non-atomic fast path everywhere.
//!
//! Known v1 limitations of the Phase 8 machinery: the cycle collector
//! only runs while the program is single-threaded (it is disabled
//! once the scheduler starts, so cycles created purely inside tasks
//! are reclaimed at process exit, not during the run); abandoning a
//! promise (dropping every reference while its task is suspended)
//! abandons the task — the scheduler reports a deadlock at exit if
//! such a task can never run again.
#![allow(improper_ctypes_definitions, improper_ctypes)]

mod unicode_tables;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread::ThreadId;

static STREAM: AtomicU8 = AtomicU8::new(0);

/// Smoke-test entry so the staticlib is never empty.
#[no_mangle]
pub extern "C" fn eris_runtime_version() -> u32 {
    2
}

// =====================================================================
// Heap object layout
// =====================================================================

const HDR_SIZE: usize = 48;
const OFF_RC: usize = 0;
const OFF_TAG: usize = 8;
const OFF_NEXT: usize = 16;
const OFF_PREV: usize = 24;
const OFF_SCRATCH: usize = 32;
const OFF_FLAGS: usize = 40;

const TAG_STRING: u64 = 1;
const TAG_ARRAY: u64 = 2;
const TAG_ERROR: u64 = 3;
// Phase 6 tags.
const TAG_STRUCT: u64 = 4; // object shapes, class instances, tuples, closures
const TAG_MAP: u64 = 5;
const TAG_SET: u64 = 6;
const TAG_IFACE: u64 = 7; // interface box: (data ptr, vtable ptr)
const TAG_UNION: u64 = 8; // discriminated-union box
const TAG_CELL: u64 = 9; // closure capture cell
const TAG_JSON: u64 = 10; // JSON DOM node (Phase 7)
const TAG_PROMISE: u64 = 11; // Promise object (Phase 8)
const TAG_CHANNEL: u64 = 12; // Channel object (Phase 8)

/// Header flags (offset 40). Bit 0 is the cycle collector's
/// reachability mark (rewritten by every collection pass); bit 1 is
/// the Phase 8 *shared* flag: once set, the object may be touched by
/// several tasks and its refcount operations are atomic.
const FLAG_REACHED: u64 = 1;
const FLAG_SHARED: u64 = 2;

// JSON DOM node payload: kind at 48, payload at 56, source byte
// offset at 64. Kinds: 0 null, 1 bool, 2 int, 3 float, 4 string,
// 5 array, 6 object. The payload is a scalar (bool 0/1, i64 bits,
// f64 bits) or an owned child object: a heap string (string kind),
// an Eris array of child nodes (array kind, EK_HEAP elements), or an
// Eris map string -> child node (object kind, EK_HEAP values).
const JSON_KIND: usize = 48;
const JSON_PAYLOAD: usize = 56;
const JSON_POS: usize = 64;
const JSON_OBJ_SIZE: usize = 72;
const JSON_NULL: u64 = 0;
const JSON_BOOL: u64 = 1;
const JSON_INT: u64 = 2;
const JSON_FLOAT: u64 = 3;
const JSON_STRING: u64 = 4;
const JSON_ARRAY: u64 = 5;
const JSON_OBJECT: u64 = 6;

// Struct payload: descriptor pointer at 48, fields from 56. The
// descriptor is a static u64 array in the compiled binary:
// [total_size, class_id, child_count, child_offset...]. Children are
// the byte offsets of fields holding a heap pointer (possibly null).
const STRUCT_DESC: usize = 48;
const STRUCT_FIELDS: usize = 56;

// Interface box payload: data pointer at 48 (owned), vtable pointer
// at 56 (static or heap-allocated, never owned by the box).
const IFACE_DATA: usize = 48;
const IFACE_VTABLE: usize = 56;
const IFACE_OBJ_SIZE: usize = 64;

// Union box payload: member tag index at 48, heap child pointer at
// 56 (the active member's value when it is heap-owning, else null),
// inline member bytes at 64 (32 bytes: the member's flattened slot
// layout, same as an array element slot).
const UNION_TAG: usize = 48;
const UNION_CHILD: usize = 56;
const UNION_INLINE: usize = 64;
const UNION_OBJ_SIZE: usize = 96;

// Capture cell payload: when the captured variable's type is
// heap-owning, its pointer lives at 48 (and is the cell's child);
// otherwise its flattened value bytes live at 56 (32 bytes reserved).
const CELL_CHILD: usize = 48;
const CELL_INLINE: usize = 56;
const CELL_OBJ_SIZE: usize = 96;

// Map/Set payload (both tags share the layout; a set has val_size 0).
const MAP_ENTRIES: usize = 48; // *mut u8: dense entry buffer
const MAP_LEN: usize = 56;
const MAP_CAP: usize = 64; // entry buffer capacity (entries)
const MAP_INDEX: usize = 72; // *mut u8: i64 open-addressing index
const MAP_ICAP: usize = 80; // index capacity (power of two)
const MAP_KEY_KIND: usize = 88;
const MAP_KEY_SIZE: usize = 96;
const MAP_VAL_KIND: usize = 104;
const MAP_VAL_SIZE: usize = 112;
const MAP_OBJ_SIZE: usize = 120;

/// Refcount value marking an object that must never be freed (string
/// literals emitted as static objects by the code generator).
const IMMORTAL: u64 = u64::MAX;

// String payload: byte length at 48, byte capacity at 56, bytes at
// 64. The capacity is the allocation's payload size (`alloc size =
// STR_BYTES + cap`); it exists so a uniquely-owned string can grow
// in place (see `eris_str_append`). It is not observable from the
// language: every reader uses the length only.
const STR_LEN: usize = 48;
const STR_CAP: usize = 56;
const STR_BYTES: usize = 64;

// Array payload.
const ARR_LEN: usize = 48;
const ARR_CAP: usize = 56;
const ARR_ESIZE: usize = 64;
const ARR_EKIND: usize = 72;
const ARR_DATA: usize = 80;
const ARR_OBJ_SIZE: usize = 88;

// Error payload: an owned message string and an owned stack-trace
// string (captured at throw time; empty until then).
const ERR_MSG: usize = 48;
const ERR_STACK: usize = 56;
const ERR_OBJ_SIZE: usize = 64;

// Element kinds stored in arrays (ARR_EKIND). A nullable element adds
// NULLABLE_FLAG to the base kind; its slot is a present byte at offset 0
// followed by the value at offset 8 (slot size = 8 + inner size).
pub const EK_I8: u64 = 1;
pub const EK_I16: u64 = 2;
pub const EK_I32: u64 = 3;
pub const EK_I64: u64 = 4;
pub const EK_I128: u64 = 5;
pub const EK_U8: u64 = 6;
pub const EK_U16: u64 = 7;
pub const EK_U32: u64 = 8;
pub const EK_U64: u64 = 9;
pub const EK_U128: u64 = 10;
pub const EK_F32: u64 = 11;
pub const EK_F64: u64 = 12;
pub const EK_BOOL: u64 = 13;
pub const EK_CHAR: u64 = 14;
pub const EK_STRING: u64 = 15;
pub const EK_ARRAY: u64 = 16;
pub const EK_ERROR: u64 = 17;
pub const EK_STRVIEW: u64 = 18;
/// Any other heap object pointer (struct, map, set, interface box,
/// union box, closure, cell): ownership is uniform because
/// `eris_release` dispatches on the object's tag.
pub const EK_HEAP: u64 = 19;
/// Raw bytes with no ownership (Phase 9): raw pointers, `cstr`, and
/// value types (C structs) stored inline. Never retained, released,
/// or marked shared through — `kind_is_heap` excludes it.
pub const EK_BLOB: u64 = 20;
pub const EK_NULLABLE: u64 = 256;

fn kind_is_heap(kind: u64) -> bool {
    matches!(
        kind & !EK_NULLABLE,
        EK_STRING | EK_ARRAY | EK_ERROR | EK_HEAP
    )
}

/// Retain the heap reference held in a slot of the given element kind,
/// if it has one (mirror of `release_element`).
unsafe fn retain_element(kind: u64, elem: *const u8) {
    if kind & EK_NULLABLE != 0 {
        let present = unsafe { *elem } != 0;
        if present && kind_is_heap(kind) {
            let child = unsafe { read_ptr(elem, 8) };
            unsafe { eris_retain(child) };
        }
    } else if kind_is_heap(kind) {
        let child = unsafe { read_ptr(elem, 0) };
        unsafe { eris_retain(child) };
    }
}

unsafe fn read_u64(p: *const u8, off: usize) -> u64 {
    unsafe { std::ptr::read_unaligned(p.add(off) as *const u64) }
}

unsafe fn write_u64(p: *mut u8, off: usize, v: u64) {
    unsafe { std::ptr::write_unaligned(p.add(off) as *mut u64, v) }
}

unsafe fn read_ptr(p: *const u8, off: usize) -> *mut u8 {
    unsafe { read_u64(p, off) as *mut u8 }
}

unsafe fn write_ptr(p: *mut u8, off: usize, v: *mut u8) {
    unsafe { write_u64(p, off, v as u64) }
}

fn layout(size: usize) -> std::alloc::Layout {
    std::alloc::Layout::from_size_align(size.max(16), 16).unwrap()
}

// ---------------------------------------------------------------------
// Registry of live heap objects (for the cycle collector)
// ---------------------------------------------------------------------

/// The registry is global (Phase 8): with tasks running on several
/// threads, an object allocated on one thread can be freed on
/// another, so the list is guarded by a mutex instead of living in a
/// thread local. The lock is only ever held for the splice itself.
struct Registry {
    head: *mut u8,
    count: u64,
}

unsafe impl Send for Registry {}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry { head: std::ptr::null_mut(), count: 0 });

/// The registry used before the scheduler starts. Until then the
/// program is single-threaded by construction (only the scheduler
/// spawns threads), so this list needs no lock — allocation and
/// release stay at their pre-Phase-8 cost for programs that never
/// go parallel. When the scheduler starts, `sched_ensure` splices
/// this list into `REGISTRY` and every later operation locks.
struct SyncCell<T>(std::cell::UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}
static ST_REGISTRY: SyncCell<Registry> =
    SyncCell(std::cell::UnsafeCell::new(Registry { head: std::ptr::null_mut(), count: 0 }));

fn multithreaded() -> bool {
    MULTITHREADED.load(Ordering::Relaxed)
}

unsafe fn registry_insert_into(reg: &mut Registry, obj: *mut u8) {
    unsafe { write_ptr(obj, OFF_NEXT, reg.head) };
    unsafe { write_ptr(obj, OFF_PREV, std::ptr::null_mut()) };
    if !reg.head.is_null() {
        unsafe { write_ptr(reg.head, OFF_PREV, obj) };
    }
    reg.head = obj;
    reg.count += 1;
}

unsafe fn registry_remove_from(reg: &mut Registry, obj: *mut u8) {
    let next = unsafe { read_ptr(obj, OFF_NEXT) };
    let prev = unsafe { read_ptr(obj, OFF_PREV) };
    if !prev.is_null() {
        unsafe { write_ptr(prev, OFF_NEXT, next) };
    } else {
        reg.head = next;
    }
    if !next.is_null() {
        unsafe { write_ptr(next, OFF_PREV, prev) };
    }
    reg.count -= 1;
}

unsafe fn registry_insert(obj: *mut u8) {
    if multithreaded() {
        let mut reg = REGISTRY.lock().unwrap();
        unsafe { registry_insert_into(&mut reg, obj) };
    } else {
        let reg = unsafe { &mut *ST_REGISTRY.0.get() };
        unsafe { registry_insert_into(reg, obj) };
    }
}

unsafe fn registry_remove(obj: *mut u8) {
    if multithreaded() {
        let mut reg = REGISTRY.lock().unwrap();
        unsafe { registry_remove_from(&mut reg, obj) };
    } else {
        let reg = unsafe { &mut *ST_REGISTRY.0.get() };
        unsafe { registry_remove_from(reg, obj) };
    }
}

/// Move the single-threaded registry into the locked one. Called
/// by `sched_ensure` before the first worker spawns (the program is
/// still single-threaded at that moment).
fn registry_go_multithreaded() {
    let st = unsafe { &mut *ST_REGISTRY.0.get() };
    if st.head.is_null() {
        return;
    }
    let mut reg = REGISTRY.lock().unwrap();
    // Splice: the ST list goes in front of the (empty) MT list.
    let mut tail = st.head;
    loop {
        let next = unsafe { read_ptr(tail, OFF_NEXT) };
        if next.is_null() {
            break;
        }
        tail = next;
    }
    unsafe { write_ptr(tail, OFF_NEXT, reg.head) };
    if !reg.head.is_null() {
        unsafe { write_ptr(reg.head, OFF_PREV, tail) };
    }
    reg.head = st.head;
    reg.count += st.count;
    st.head = std::ptr::null_mut();
    st.count = 0;
}

/// Number of live (registered) heap objects. Exposed for tests and
/// diagnostics.
#[no_mangle]
pub extern "C" fn eris_debug_live_objects() -> u64 {
    if multithreaded() {
        REGISTRY.lock().unwrap().count
    } else {
        unsafe { (*ST_REGISTRY.0.get()).count }
    }
}

// ---------------------------------------------------------------------
// Allocation, retain, release
// ---------------------------------------------------------------------

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static NEXT_CC_AT: AtomicU64 = AtomicU64::new(4096);

unsafe fn alloc_obj(total: usize, tag: u64) -> *mut u8 {
    let size = total.max(HDR_SIZE);
    let p = unsafe { std::alloc::alloc(layout(size)) };
    if p.is_null() {
        std::process::abort();
    }
    unsafe { std::ptr::write_bytes(p, 0, size) };
    unsafe { write_u64(p, OFF_RC, 1) };
    unsafe { write_u64(p, OFF_TAG, tag) };
    unsafe { registry_insert(p) };
    // Periodic cycle collection (the new object is a root: rc = 1 with
    // no heap-internal references yet, and its payload is zeroed, so
    // traversing it is safe — `for_each_child` treats a struct whose
    // descriptor has not been stored yet as childless). Collection
    // only runs while the program is single-threaded: once the task
    // scheduler has started, other threads may be mutating the heap
    // and a trial-deletion pass would not be sound (Phase 8 v1
    // limitation, see the crate docs).
    //
    // The next threshold grows with surviving live objects so
    // amortized GC cost stays O(1) per allocation instead of O(N^2)
    // on large heaps.
    let n = ALLOC_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if n >= NEXT_CC_AT.load(Ordering::Relaxed) && !MULTITHREADED.load(Ordering::Relaxed) {
        let live = unsafe { collect_cycles_inner() };
        NEXT_CC_AT.store(n.saturating_add((live as u64).max(4096)), Ordering::Relaxed);
    }
    p
}

/// Set once the task scheduler starts: the program is multithreaded
/// from then on.
static MULTITHREADED: AtomicBool = AtomicBool::new(false);

/// Whether `obj` has been published to other tasks (header flags
/// bit 1). Read atomically: the flag word is also written by the
/// cycle collector's mark bit in single-threaded runs.
unsafe fn is_shared(obj: *const u8) -> bool {
    if obj.is_null() {
        return false;
    }
    let flags = unsafe { &*AtomicU64::from_ptr(obj.add(OFF_FLAGS) as *mut u64) };
    flags.load(Ordering::Acquire) & FLAG_SHARED != 0
}

/// Atomically set the shared flag; returns true when this call is
/// the one that flipped it.
unsafe fn flip_shared(obj: *mut u8) -> bool {
    let flags = unsafe { &*AtomicU64::from_ptr(obj.add(OFF_FLAGS) as *mut u64) };
    let mut cur = flags.load(Ordering::Relaxed);
    loop {
        if cur & FLAG_SHARED != 0 {
            return false;
        }
        match flags.compare_exchange_weak(cur, cur | FLAG_SHARED, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(next) => cur = next,
        }
    }
}

/// Publish `obj` (and everything reachable from it) to other tasks:
/// mark the whole graph shared so every later refcount operation on
/// it is atomic. Called by generated code at publication points
/// (async arguments and captures, promise results, channel sends)
/// and by the runtime when a value is stored into an already-shared
/// container. Sound because at every publication point the
/// publishing thread is still the only one that can reach the graph
/// (or the graph is already shared, in which case the traversal
/// stops at the already-marked frontier).
#[no_mangle]
pub unsafe extern "C" fn eris_mark_shared(obj: *mut u8) {
    if obj.is_null() {
        return;
    }
    let mut stack: Vec<*mut u8> = vec![obj];
    while let Some(o) = stack.pop() {
        if o.is_null() || unsafe { read_u64(o, OFF_RC) } == IMMORTAL {
            continue;
        }
        if !unsafe { flip_shared(o) } {
            continue; // already shared: its subgraph is marked too
        }
        unsafe {
            for_each_child(o, |child| {
                if !child.is_null() {
                    stack.push(child);
                }
            })
        };
    }
}

/// `eris_mark_shared(value)` when `container` is shared; a no-op
/// otherwise. Generated code calls this on stores into fields,
/// elements and cells so the *reachable-from-shared is shared*
/// invariant survives mutation of shared containers.
#[no_mangle]
pub unsafe extern "C" fn eris_mark_shared_child(container: *mut u8, value: *mut u8) {
    if !value.is_null() && unsafe { is_shared(container) } {
        unsafe { eris_mark_shared(value) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_retain(obj: *mut u8) {
    if obj.is_null() {
        return;
    }
    let rc = unsafe { read_u64(obj, OFF_RC) };
    if rc == IMMORTAL {
        return;
    }
    // The shared check only matters once other threads exist: a
    // single-threaded program takes the exact pre-Phase-8 path.
    if multithreaded() && unsafe { is_shared(obj) } {
        let word = unsafe { &*AtomicU64::from_ptr(obj.add(OFF_RC) as *mut u64) };
        word.fetch_add(1, Ordering::AcqRel);
        return;
    }
    unsafe { write_u64(obj, OFF_RC, rc + 1) };
}

#[no_mangle]
pub unsafe extern "C" fn eris_release(obj: *mut u8) {
    if obj.is_null() {
        return;
    }
    let rc = unsafe { read_u64(obj, OFF_RC) };
    if rc == IMMORTAL {
        return;
    }
    if multithreaded() && unsafe { is_shared(obj) } {
        let word = unsafe { &*AtomicU64::from_ptr(obj.add(OFF_RC) as *mut u64) };
        let prev = word.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            unsafe { free_object(obj) };
        }
        return;
    }
    let rc = rc - 1;
    unsafe { write_u64(obj, OFF_RC, rc) };
    if rc == 0 {
        unsafe { free_object(obj) };
    }
}

/// ------------------------------------------------------------------
/// Compound-operation guards (SPEC §7.2)
///
/// A compound read-modify-write on a *shared* variable or object
/// (`counter++`, `list.push(x)`, a field assignment) must execute
/// indivisibly. Generated code wraps such operations in
/// `eris_op_lock` / `eris_op_unlock` pairs (MIR `Guard*` ops); the
/// runtime keeps 128 striped reentrant mutexes and a per-thread
/// guard stack. Locking an object that is not shared records a
/// no-op stack entry, so unshared code pays one flag load. Guards
/// nest (an operation's value expression may itself contain a
/// guarded operation) and are reentrant per thread. The exception
/// machinery records the guard depth at every `eris_exc_push` and
/// truncates back to it when a throw unwinds past an `Unguard`, so
/// a throw inside a guarded region can never leak a held lock.
/// ------------------------------------------------------------------

struct ReentrantMutex {
    inner: Mutex<(Option<ThreadId>, usize, usize)>,
    cond: Condvar,
}

impl ReentrantMutex {
    const fn new() -> Self {
        // (owner, hold count, waiter count)
        ReentrantMutex { inner: Mutex::new((None, 0, 0)), cond: Condvar::new() }
    }

    fn lock(&self) {
        let me = std::thread::current().id();
        let mut state = self.inner.lock().unwrap();
        loop {
            match state.0 {
                None => {
                    state.0 = Some(me);
                    state.1 = 1;
                    return;
                }
                Some(owner) if owner == me => {
                    state.1 += 1;
                    return;
                }
                _ => {
                    state.2 += 1;
                    state = self.cond.wait(state).unwrap();
                    state.2 -= 1;
                }
            }
        }
    }

    /// True when the calling thread currently holds this mutex.
    fn held_by_me(&self) -> bool {
        let me = std::thread::current().id();
        self.inner.lock().unwrap().0 == Some(me)
    }

    fn unlock(&self) {
        let mut state = self.inner.lock().unwrap();
        state.1 -= 1;
        if state.1 == 0 {
            state.0 = None;
            // Only wake when someone is actually waiting: an
            // unconditional `notify_all` issues a futex syscall on
            // every unlock, which made uncontended guard traffic
            // (an `atomic` region touches all 128 stripes) cost a
            // syscall per stripe.
            if state.2 > 0 {
                self.cond.notify_all();
            }
        }
    }
}

const GUARD_STRIPES: usize = 128;

static GUARDS: [ReentrantMutex; GUARD_STRIPES] =
    [const { ReentrantMutex::new() }; GUARD_STRIPES];

/// One open guard on the per-thread guard stack.
#[derive(Clone, Copy)]
struct GuardEntry {
    stripe: usize,
    /// This entry actually locked `stripe` (vs a reentrant no-op).
    locked: bool,
    /// This entry participates in the `atomic` read-side count (see
    /// `ATOMIC_RW` below).
    read: bool,
    /// This entry opens an `atomic` region; popping it closes the
    /// region.
    atomic: bool,
}

impl GuardEntry {
    fn noop() -> Self {
        GuardEntry { stripe: 0, locked: false, read: false, atomic: false }
    }
}

/// The `atomic(fn)` exclusion lock (SPEC §7.2). A shared (guarded)
/// operation outside any `atomic` region holds the READ side for
/// the operation's duration; an `atomic` region holds the WRITE
/// side. That makes a region mutually exclusive with other regions
/// and with every single shared operation, while shared operations
/// still run concurrently with each other. The guards themselves
/// live in the thread-locals below, counted through the guard
/// stack so exception unwinding (guard truncation) releases them
/// exactly like stripe locks.
static ATOMIC_RW: std::sync::RwLock<()> = std::sync::RwLock::new(());

thread_local! {
    /// Open guards, innermost last.
    static GUARD_STACK: RefCell<Vec<GuardEntry>> = const { RefCell::new(Vec::new()) };
    /// Depth of nested `atomic` regions on this thread.
    static ATOMIC_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The `ATOMIC_RW` write guard of this thread's outermost
    /// fast-path `atomic` region, when one is open.
    static ATOMIC_WRITE: RefCell<Option<std::sync::RwLockWriteGuard<'static, ()>>> =
        const { RefCell::new(None) };
    /// Open shared guards on this thread that participate in the
    /// read side; the read guard is dropped when this reaches 0.
    static ATOMIC_READ_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ATOMIC_READ: RefCell<Option<std::sync::RwLockReadGuard<'static, ()>>> =
        const { RefCell::new(None) };
}

fn guard_stripe_for(ptr: *const u8) -> usize {
    ((ptr as usize) >> 4) % GUARD_STRIPES
}

fn guard_lock(stripe: usize, shared: bool) {
    let mut entry = GuardEntry::noop();
    entry.stripe = stripe;
    if shared {
        if ATOMIC_DEPTH.with(|d| d.get()) == 0 {
            // Outside an `atomic` region: take part in the read
            // side so a region on another thread excludes this
            // operation. (Inside a region, the region's write side
            // already covers the operation.)
            entry.read = true;
            let first = ATOMIC_READ_COUNT.with(|c| {
                let n = c.get();
                c.set(n + 1);
                n == 0
            });
            if first {
                let guard = ATOMIC_RW.read().unwrap_or_else(|e| e.into_inner());
                ATOMIC_READ.with(|r| *r.borrow_mut() = Some(guard));
            }
        }
        if !GUARDS[stripe].held_by_me() {
            GUARDS[stripe].lock();
            entry.locked = true;
        }
        // Reentrant (nested guard on an object in the same stripe):
        // the outer guard's acquisition already covers this region,
        // so `locked` stays false.
    }
    GUARD_STACK.with(|s| s.borrow_mut().push(entry));
}

/// Pop the innermost guard, releasing everything it held, and
/// return it (callers that delimit regions inspect the entry).
fn pop_guard() -> Option<GuardEntry> {
    let entry = GUARD_STACK.with(|s| s.borrow_mut().pop());
    if let Some(entry) = entry {
        if entry.locked {
            GUARDS[entry.stripe].unlock();
        }
        if entry.read {
            let last = ATOMIC_READ_COUNT.with(|c| {
                let n = c.get() - 1;
                c.set(n);
                n == 0
            });
            if last {
                ATOMIC_READ.with(|r| *r.borrow_mut() = None);
            }
        }
        if entry.atomic {
            let depth = ATOMIC_DEPTH.with(|d| {
                let n = d.get() - 1;
                d.set(n);
                n
            });
            if depth == 0 {
                ATOMIC_WRITE.with(|w| *w.borrow_mut() = None);
            }
        }
    }
    entry
}

fn guard_unlock_top() {
    pop_guard();
}

fn guard_depth() -> usize {
    GUARD_STACK.with(|s| s.borrow().len())
}

fn truncate_guards(depth: usize) {
    while guard_depth() > depth {
        guard_unlock_top();
    }
}

/// Begin a compound operation on `obj` (a heap object or a capture
/// cell). Locks the object's stripe when the object is shared;
/// records a no-op entry otherwise. Pairs with `eris_op_unlock`.
#[no_mangle]
pub unsafe extern "C" fn eris_op_lock(obj: *mut u8) {
    if obj.is_null() {
        GUARD_STACK.with(|s| s.borrow_mut().push(GuardEntry::noop()));
        return;
    }
    let shared = unsafe { is_shared(obj) };
    guard_lock(guard_stripe_for(obj), shared);
}

/// Begin a compound operation on a named area (a top-level global
/// or a static field, identified by a codegen-assigned key). Areas
/// are only emitted for variables the compiler proved can be shared,
/// so they always lock. Pairs with `eris_op_unlock`.
#[no_mangle]
pub extern "C" fn eris_area_lock(key: u64) {
    guard_lock((key as usize) % GUARD_STRIPES, true);
}

/// End the innermost compound-operation guard.
#[no_mangle]
pub extern "C" fn eris_op_unlock() {
    guard_unlock_top();
}

/// Begin an `atomic(fn)` region (SPEC §7.2). The region must be
/// mutually exclusive with other `atomic` regions and with every
/// single guarded shared operation.
///
/// Fast path (the normal case — the region is entered with no
/// shared operation in flight on this thread): hold the WRITE side
/// of `ATOMIC_RW`; shared operations hold its read side (see
/// `guard_lock`), so one lock acquisition excludes them all.
/// Nested regions just deepen `ATOMIC_DEPTH` — never a
/// self-deadlock.
///
/// Fallback (the region is entered from inside shared operations
/// on this thread, which already hold the read side — the write
/// side would wait on the caller itself): hold EVERY guard stripe
/// for the region's duration instead; exclusion comes from the
/// stripes themselves, exactly as between ordinary nested guards.
///
/// Either way a marker entry goes on the guard stack, and
/// `eris_atomic_end` pops up to and including it. If the callback
/// throws, the exception machinery's guard truncation (recorded at
/// `eris_exc_push`) pops the marker and releases the region as the
/// throw unwinds past it, so `eris_atomic_end` must not — and does
/// not — run on that path.
#[no_mangle]
pub extern "C" fn eris_atomic_begin() {
    let mut marker = GuardEntry::noop();
    marker.atomic = true;
    if ATOMIC_DEPTH.with(|d| d.get()) > 0 {
        ATOMIC_DEPTH.with(|d| d.set(d.get() + 1));
        GUARD_STACK.with(|s| s.borrow_mut().push(marker));
        return;
    }
    if ATOMIC_READ_COUNT.with(|c| c.get()) > 0 {
        ATOMIC_DEPTH.with(|d| d.set(1));
        GUARD_STACK.with(|s| s.borrow_mut().push(marker));
        for stripe in 0..GUARD_STRIPES {
            guard_lock(stripe, true);
        }
        return;
    }
    let guard = ATOMIC_RW.write().unwrap_or_else(|e| e.into_inner());
    ATOMIC_WRITE.with(|w| *w.borrow_mut() = Some(guard));
    ATOMIC_DEPTH.with(|d| d.set(1));
    GUARD_STACK.with(|s| s.borrow_mut().push(marker));
}

/// End an `atomic(fn)` region: pop the region's entries, up to and
/// including its marker (the callback's own guards are balanced
/// inside the region, so they are already gone).
#[no_mangle]
pub extern "C" fn eris_atomic_end() {
    loop {
        match pop_guard() {
            Some(entry) if entry.atomic => break,
            Some(_) => {}
            None => break,
        }
    }
}

/// Lock `obj`'s stripe when it is shared (internal use by the
/// container operations below); always records a guard-stack entry
/// so the pairing unlock is uniform.
unsafe fn container_lock(obj: *mut u8) {
    let shared = unsafe { is_shared(obj) };
    guard_lock(guard_stripe_for(obj), shared);
}

/// Mark the heap child referenced by an element buffer (the layout
/// `release_element` uses) shared. Called with the container's lock
/// held when a value is stored into a shared container.
unsafe fn mark_element_shared(kind: u64, elem: *const u8) {
    if kind & EK_NULLABLE != 0 {
        if unsafe { *elem } != 0 && kind_is_heap(kind) {
            unsafe { eris_mark_shared(read_ptr(elem, 8)) };
        }
    } else if kind_is_heap(kind) {
        unsafe { eris_mark_shared(read_ptr(elem, 0)) };
    }
}

/// Release one array element's heap reference, if it has one.
unsafe fn release_element(kind: u64, elem: *const u8) {
    if kind & EK_NULLABLE != 0 {
        let present = unsafe { *elem } != 0;
        if present && kind_is_heap(kind) {
            let child = unsafe { read_ptr(elem, 8) };
            unsafe { eris_release(child) };
        }
    } else if kind_is_heap(kind) {
        let child = unsafe { read_ptr(elem, 0) };
        unsafe { eris_release(child) };
    }
}

/// Free an object whose refcount reached zero: release everything it
/// owns, then deallocate.
unsafe fn free_object(obj: *mut u8) {
    unsafe { registry_remove(obj) };
    unsafe { free_payload_and_object(obj, true) };
}

/// Free an object's payload and storage. With `release_children`, array
/// elements and the error message are released first (normal refcount
/// path); without it they are not (cycle-collector path, which has
/// already subtracted the edges).
unsafe fn free_payload_and_object(obj: *mut u8, release_children: bool) {
    match unsafe { read_u64(obj, OFF_TAG) } {
        TAG_STRING => {
            let cap = unsafe { read_u64(obj, STR_CAP) } as usize;
            unsafe { std::alloc::dealloc(obj, layout(STR_BYTES + cap)) };
        }
        TAG_ARRAY => {
            let len = unsafe { read_u64(obj, ARR_LEN) } as usize;
            let cap = unsafe { read_u64(obj, ARR_CAP) } as usize;
            let esize = unsafe { read_u64(obj, ARR_ESIZE) } as usize;
            let ekind = unsafe { read_u64(obj, ARR_EKIND) };
            let data = unsafe { read_ptr(obj, ARR_DATA) };
            if release_children {
                for i in 0..len {
                    let elem = unsafe { data.add(i * esize) };
                    unsafe { release_element(ekind, elem) };
                }
            }
            if !data.is_null() && cap > 0 {
                let buf_layout =
                    std::alloc::Layout::from_size_align(esize * cap, 8).unwrap();
                unsafe { std::alloc::dealloc(data, buf_layout) };
            }
            unsafe { std::alloc::dealloc(obj, layout(ARR_OBJ_SIZE)) };
        }
        TAG_ERROR => {
            let msg = unsafe { read_ptr(obj, ERR_MSG) };
            let stack = unsafe { read_ptr(obj, ERR_STACK) };
            if release_children {
                unsafe { eris_release(msg) };
                unsafe { eris_release(stack) };
            }
            unsafe { std::alloc::dealloc(obj, layout(ERR_OBJ_SIZE)) };
        }
        TAG_STRUCT => {
            let desc = unsafe { read_ptr(obj, STRUCT_DESC) };
            let total = unsafe { read_u64(desc, 0) } as usize;
            if release_children {
                let count = unsafe { read_u64(desc, 16) } as usize;
                for i in 0..count {
                    let off = unsafe { read_u64(desc, 24 + i * 8) } as usize;
                    let child = unsafe { read_ptr(obj, off) };
                    if !child.is_null() {
                        unsafe { eris_release(child) };
                    }
                }
            }
            unsafe { std::alloc::dealloc(obj, layout(total)) };
        }
        TAG_MAP | TAG_SET => {
            unsafe { map_free_storage(obj, release_children) };
        }
        TAG_IFACE => {
            let data = unsafe { read_ptr(obj, IFACE_DATA) };
            if release_children && !data.is_null() {
                unsafe { eris_release(data) };
            }
            unsafe { std::alloc::dealloc(obj, layout(IFACE_OBJ_SIZE)) };
        }
        TAG_UNION => {
            let child = unsafe { read_ptr(obj, UNION_CHILD) };
            if release_children && !child.is_null() {
                unsafe { eris_release(child) };
            }
            unsafe { std::alloc::dealloc(obj, layout(UNION_OBJ_SIZE)) };
        }
        TAG_CELL => {
            let child = unsafe { read_ptr(obj, CELL_CHILD) };
            if release_children && !child.is_null() {
                unsafe { eris_release(child) };
            }
            unsafe { std::alloc::dealloc(obj, layout(CELL_OBJ_SIZE)) };
        }
        TAG_JSON => {
            if release_children {
                let kind = unsafe { read_u64(obj, JSON_KIND) };
                if matches!(kind, JSON_STRING | JSON_ARRAY | JSON_OBJECT) {
                    let child = unsafe { read_ptr(obj, JSON_PAYLOAD) };
                    if !child.is_null() {
                        unsafe { eris_release(child) };
                    }
                }
            }
            unsafe { std::alloc::dealloc(obj, layout(JSON_OBJ_SIZE)) };
        }
        TAG_PROMISE => {
            unsafe { promise_free(obj, release_children) };
        }
        TAG_CHANNEL => {
            unsafe { channel_free(obj, release_children) };
        }
        _ => {}
    }
}

/// Call `f` on every heap object directly referenced by `obj`.
unsafe fn for_each_child(obj: *mut u8, mut f: impl FnMut(*mut u8)) {
    match unsafe { read_u64(obj, OFF_TAG) } {
        TAG_ARRAY => {
            let len = unsafe { read_u64(obj, ARR_LEN) } as usize;
            let esize = unsafe { read_u64(obj, ARR_ESIZE) } as usize;
            let ekind = unsafe { read_u64(obj, ARR_EKIND) };
            let data = unsafe { read_ptr(obj, ARR_DATA) };
            if data.is_null() {
                return;
            }
            for i in 0..len {
                let elem = unsafe { data.add(i * esize) };
                if ekind & EK_NULLABLE != 0 {
                    if unsafe { *elem } != 0 && kind_is_heap(ekind) {
                        f(unsafe { read_ptr(elem, 8) });
                    }
                } else if kind_is_heap(ekind) {
                    f(unsafe { read_ptr(elem, 0) });
                }
            }
        }
        TAG_ERROR => {
            let msg = unsafe { read_ptr(obj, ERR_MSG) };
            if !msg.is_null() {
                f(msg);
            }
            let stack = unsafe { read_ptr(obj, ERR_STACK) };
            if !stack.is_null() {
                f(stack);
            }
        }
        TAG_STRUCT => {
            let desc = unsafe { read_ptr(obj, STRUCT_DESC) };
            // The periodic collector can run inside `alloc_obj`,
            // before `eris_struct_new` has stored the descriptor:
            // such an object is still zeroed and has no children.
            if desc.is_null() {
                return;
            }
            let count = unsafe { read_u64(desc, 16) } as usize;
            for i in 0..count {
                let off = unsafe { read_u64(desc, 24 + i * 8) } as usize;
                let child = unsafe { read_ptr(obj, off) };
                if !child.is_null() {
                    f(child);
                }
            }
        }
        TAG_MAP | TAG_SET => {
            unsafe { map_for_each_child(obj, &mut f) };
        }
        TAG_IFACE => {
            let data = unsafe { read_ptr(obj, IFACE_DATA) };
            if !data.is_null() {
                f(data);
            }
        }
        TAG_UNION => {
            let child = unsafe { read_ptr(obj, UNION_CHILD) };
            if !child.is_null() {
                f(child);
            }
        }
        TAG_CELL => {
            let child = unsafe { read_ptr(obj, CELL_CHILD) };
            if !child.is_null() {
                f(child);
            }
        }
        TAG_JSON => {
            let kind = unsafe { read_u64(obj, JSON_KIND) };
            if matches!(kind, JSON_STRING | JSON_ARRAY | JSON_OBJECT) {
                let child = unsafe { read_ptr(obj, JSON_PAYLOAD) };
                if !child.is_null() {
                    f(child);
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------
// Cycle collection
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_collect_cycles() {
    let _ = unsafe { collect_cycles_inner() };
}

unsafe fn collect_cycles_inner() -> usize {
    // Snapshot the registry.
    let mut objs: Vec<*mut u8> = Vec::new();
    {
        let mut collect_from = |head: *mut u8| {
            let mut cur = head;
            while !cur.is_null() {
                objs.push(cur);
                cur = unsafe { read_ptr(cur, OFF_NEXT) };
            }
        };
        if multithreaded() {
            let reg = REGISTRY.lock().unwrap();
            collect_from(reg.head);
        } else {
            collect_from(unsafe { (*ST_REGISTRY.0.get()).head });
        }
    }
    if objs.is_empty() {
        return 0;
    }
    // External count = refcount - references from other heap objects.
    // The flags word's bit 0 is this pass's mark; bit 1 (shared) is
    // preserved throughout.
    for &o in &objs {
        unsafe { write_u64(o, OFF_SCRATCH, read_u64(o, OFF_RC)) };
        unsafe { write_u64(o, OFF_FLAGS, read_u64(o, OFF_FLAGS) & FLAG_SHARED) };
    }
    for &o in &objs {
        unsafe {
            for_each_child(o, |child| {
                if !child.is_null() && read_u64(child, OFF_RC) != IMMORTAL {
                    let s = read_u64(child, OFF_SCRATCH);
                    write_u64(child, OFF_SCRATCH, s.wrapping_sub(1));
                }
            })
        };
    }
    // Mark everything reachable from a root (external count > 0).
    let mut stack: Vec<*mut u8> = Vec::new();
    for &o in &objs {
        if unsafe { read_u64(o, OFF_SCRATCH) } > 0 {
            unsafe { write_u64(o, OFF_FLAGS, read_u64(o, OFF_FLAGS) | FLAG_REACHED) };
            stack.push(o);
        }
    }
    while let Some(o) = stack.pop() {
        unsafe {
            for_each_child(o, |child| {
                if !child.is_null()
                    && read_u64(child, OFF_RC) != IMMORTAL
                    && read_u64(child, OFF_FLAGS) & FLAG_REACHED == 0
                {
                    write_u64(child, OFF_FLAGS, read_u64(child, OFF_FLAGS) | FLAG_REACHED);
                    stack.push(child);
                }
            })
        };
    }
    // The unmarked are garbage. Subtract their outgoing edges from the
    // survivors' refcounts, then free them without releasing children.
    let garbage: Vec<*mut u8> = objs
        .iter()
        .copied()
        .filter(|&o| unsafe { read_u64(o, OFF_FLAGS) & FLAG_REACHED == 0 })
        .collect();
    if garbage.is_empty() {
        return objs.len();
    }
    for &g in &garbage {
        unsafe {
            for_each_child(g, |child| {
                if !child.is_null() && read_u64(child, OFF_RC) != IMMORTAL {
                    let rc = read_u64(child, OFF_RC);
                    write_u64(child, OFF_RC, rc.wrapping_sub(1));
                }
            })
        };
    }
    for &g in &garbage {
        unsafe { registry_remove(g) };
        unsafe { free_payload_and_object(g, false) };
    }
    objs.len() - garbage.len()
}

// =====================================================================
// Strings
// =====================================================================

unsafe fn bytes_of<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

unsafe fn str_of<'a>(ptr: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(unsafe { bytes_of(ptr, len) }).unwrap_or("")
}

/// Allocate a heap string object holding a copy of `bytes`.
unsafe fn string_from_bytes(bytes: &[u8]) -> *mut u8 {
    let obj = unsafe { alloc_obj(STR_BYTES + bytes.len(), TAG_STRING) };
    unsafe { write_u64(obj, STR_LEN, bytes.len() as u64) };
    unsafe { write_u64(obj, STR_CAP, bytes.len() as u64) };
    if !bytes.is_empty() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), obj.add(STR_BYTES), bytes.len())
        };
    }
    obj
}

unsafe fn string_from_str(s: &str) -> *mut u8 {
    unsafe { string_from_bytes(s.as_bytes()) }
}

/// Byte pointer + length of a heap string object's contents.
unsafe fn string_bytes(obj: *const u8) -> (*const u8, usize) {
    let len = unsafe { read_u64(obj, STR_LEN) } as usize;
    (unsafe { obj.add(STR_BYTES) }, len)
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_new(ptr: *const u8, len: usize) -> *mut u8 {
    unsafe { string_from_bytes(bytes_of(ptr, len)) }
}

// Phase 9 (C boundary): the libc allocator entry points, declared
// directly (the runtime crate takes no libc dependency).
extern "C" {
    fn malloc(size: usize) -> *mut u8;
    fn free(ptr: *mut u8);
    fn strlen(ptr: *const u8) -> usize;
}

/// Phase 9 (C boundary): copy `len` bytes into a fresh `malloc`'d,
/// NUL-terminated buffer and return it. The buffer is a plain C
/// allocation — it is NOT a runtime heap object and is never
/// retained, released, or cycle-collected; the owner frees it with
/// `free` (the codegen's scoped C-call conversion frees it right
/// after the call; a stored `cstr` is freed by the holder, see
/// SPEC §6 and `std:c`).
#[no_mangle]
pub unsafe extern "C" fn eris_string_to_cstr(ptr: *const u8, len: usize) -> *mut u8 {
    let buf = unsafe { malloc(len + 1) };
    if buf.is_null() {
        return buf;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(ptr, buf, len);
        *buf.add(len) = 0;
    }
    buf
}

/// Phase 9 (C boundary): free a buffer made by
/// `eris_string_to_cstr` (a plain `free`).
#[no_mangle]
pub unsafe extern "C" fn eris_free_cstr(ptr: *mut u8) {
    unsafe { free(ptr) }
}

/// Phase 9: the `std:c` native form of `eris_string_to_cstr`,
/// taking a heap string object instead of a byte pointer + length.
#[no_mangle]
pub unsafe extern "C" fn eris_std_c_to_cstr(obj: *const u8) -> *mut u8 {
    let (ptr, len) = unsafe { string_bytes(obj) };
    unsafe { eris_string_to_cstr(ptr, len) }
}

/// Phase 9 (C boundary): build a heap string from a NUL-terminated
/// C string (the bytes up to the first NUL). The result is an
/// ordinary reference-counted string.
#[no_mangle]
pub unsafe extern "C" fn eris_cstr_to_string(ptr: *const u8) -> *mut u8 {
    if ptr.is_null() {
        return unsafe { string_from_bytes(&[]) };
    }
    let len = unsafe { strlen(ptr) };
    unsafe { string_from_bytes(bytes_of(ptr, len)) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_concat(
    a_ptr: *const u8,
    a_len: usize,
    b_ptr: *const u8,
    b_len: usize,
) -> *mut u8 {
    let mut out = Vec::with_capacity(a_len + b_len);
    out.extend_from_slice(unsafe { bytes_of(a_ptr, a_len) });
    out.extend_from_slice(unsafe { bytes_of(b_ptr, b_len) });
    unsafe { string_from_bytes(&out) }
}

/// Grow a heap string object's allocation so its capacity is at
/// least `need` bytes, preserving header and contents. The object
/// is unregistered before the realloc and re-registered after: the
/// registry's intrusive links live inside the object and its
/// neighbours point at the old address, so a move must not leave
/// the list pointing at freed storage. Returns the (possibly
/// moved) object. Capacity growth is amortised: at least double
/// the previous capacity.
unsafe fn string_grow(obj: *mut u8, need: usize) -> *mut u8 {
    let old_cap = unsafe { read_u64(obj, STR_CAP) } as usize;
    let new_cap = old_cap.saturating_mul(2).max(need).max(16);
    unsafe { registry_remove(obj) };
    let new_obj = unsafe {
        std::alloc::realloc(obj, layout(STR_BYTES + old_cap), STR_BYTES + new_cap)
    };
    if new_obj.is_null() {
        std::process::abort();
    }
    unsafe { write_u64(new_obj, STR_CAP, new_cap as u64) };
    unsafe { registry_insert(new_obj) };
    new_obj
}

/// Append `b`'s bytes to the heap string `a`, **consuming** the
/// caller's owned reference to `a` (the owning-concat fast path;
/// code generation emits this for `s += x` and `s = s + x` on a
/// slot local — see the MIR `StrAppendLocal` op).
///
/// When `a` is uniquely owned (refcount exactly 1: the consumed
/// reference is the only owning reference in the program — every
/// container, cell, closure and map retains what it holds), is not
/// shared with other tasks, and is a plain string object, its
/// buffer grows in place and the same object is returned with the
/// appended length. No other reference exists, so no observer can
/// see the change: strings stay immutable from the language's point
/// of view. (A `str` view into `a` holds no reference, but a view's
/// validity already ends when its owner's value is released — which
/// the plain-concat path does at this very store — so growing does
/// not weaken that contract.)
///
/// In every other case (aliased, shared, immortal) this behaves
/// exactly like `eris_str_concat` into a fresh object, after which
/// the consumed reference to `a` is released.
///
/// `b` may point into `a`'s own live bytes (defence in depth: with
/// refcount 1 the caller cannot actually present such a view, since
/// materialising one from `a` requires a value that would hold a
/// reference); the offset is recorded before any realloc and the
/// copy has memmove semantics.
#[no_mangle]
pub unsafe extern "C" fn eris_str_append(
    a: *mut u8,
    b_ptr: *const u8,
    b_len: usize,
) -> *mut u8 {
    if a.is_null() {
        return unsafe { eris_str_concat(a, 0, b_ptr, b_len) };
    }
    let rc = unsafe { read_u64(a, OFF_RC) };
    let tag = unsafe { read_u64(a, OFF_TAG) };
    if rc == 1 && tag == TAG_STRING && !unsafe { is_shared(a) } {
        let old_len = unsafe { read_u64(a, STR_LEN) } as usize;
        let cap = unsafe { read_u64(a, STR_CAP) } as usize;
        let new_len = old_len + b_len;
        let b_off = if b_len > 0 && !b_ptr.is_null() {
            let base = unsafe { a.add(STR_BYTES) } as usize;
            let p = b_ptr as usize;
            if p >= base && p + b_len <= base + old_len {
                Some(p - base)
            } else {
                None
            }
        } else {
            None
        };
        let obj = if new_len <= cap {
            a
        } else {
            unsafe { string_grow(a, new_len) }
        };
        if b_len > 0 {
            let dst = unsafe { obj.add(STR_BYTES + old_len) };
            match b_off {
                Some(off) => unsafe {
                    std::ptr::copy(obj.add(STR_BYTES + off), dst, b_len)
                },
                None => unsafe { std::ptr::copy_nonoverlapping(b_ptr, dst, b_len) },
            }
        }
        unsafe { write_u64(obj, STR_LEN, new_len as u64) };
        return obj;
    }
    let (a_ptr, a_len) = unsafe { string_bytes(a) };
    let out = unsafe { eris_str_concat(a_ptr, a_len, b_ptr, b_len) };
    unsafe { eris_release(a) };
    out
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_eq(
    a_ptr: *const u8,
    a_len: usize,
    b_ptr: *const u8,
    b_len: usize,
) -> u8 {
    let a = unsafe { bytes_of(a_ptr, a_len) };
    let b = unsafe { bytes_of(b_ptr, b_len) };
    (a == b) as u8
}

/// Byte-wise lexicographic comparison: -1, 0 or 1. (For valid UTF-8 this
/// orders the same way as code-point order.)
#[no_mangle]
pub unsafe extern "C" fn eris_str_cmp(
    a_ptr: *const u8,
    a_len: usize,
    b_ptr: *const u8,
    b_len: usize,
) -> i32 {
    let a = unsafe { bytes_of(a_ptr, a_len) };
    let b = unsafe { bytes_of(b_ptr, b_len) };
    match a.cmp(b) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Number of Unicode code points (ErisScript strings count characters,
/// not bytes and not UTF-16 units).
#[no_mangle]
pub unsafe extern "C" fn eris_str_len_chars(ptr: *const u8, len: usize) -> i64 {
    unsafe { str_of(ptr, len) }.chars().count() as i64
}

/// Convert a possibly-negative, possibly-overflowing code-point index
/// pair to a byte range, following JS `slice` semantics.
fn slice_range(s: &str, start: Option<i64>, end: Option<i64>) -> (usize, usize) {
    if s.is_ascii() {
        let n = s.len() as i64;
        let from = match start.unwrap_or(0) {
            idx if idx < 0 => (n + idx).max(0),
            idx => idx.min(n),
        };
        let to = match end.unwrap_or(n) {
            idx if idx < 0 => (n + idx).max(0),
            idx => idx.min(n),
        };
        if to <= from {
            return (0, 0);
        }
        return (from as usize, to as usize);
    }
    let start_neg = matches!(start, Some(i) if i < 0);
    let end_neg = matches!(end, Some(i) if i < 0);
    if !start_neg && !end_neg {
        let from = start.unwrap_or(0) as usize;
        let to = end.map(|i| i as usize);
        if let Some(t) = to {
            if t <= from {
                return (0, 0);
            }
        }
        let mut byte_from = s.len();
        let mut byte_to = s.len();
        for (ci, (b, _)) in s.char_indices().enumerate() {
            if ci == from {
                byte_from = b;
            }
            if let Some(t) = to {
                if ci == t {
                    byte_to = b;
                    break;
                }
            }
        }
        if byte_to <= byte_from {
            return (0, 0);
        }
        return (byte_from, byte_to);
    }
    let n = s.chars().count() as i64;
    let norm = |idx: i64| -> i64 {
        if idx < 0 {
            (n + idx).max(0)
        } else {
            idx.min(n)
        }
    };
    let from = norm(start.unwrap_or(0)) as usize;
    let to = norm(end.unwrap_or(n)) as usize;
    if to <= from {
        return (0, 0);
    }
    let mut byte_from = s.len();
    let mut byte_to = s.len();
    for (ci, (b, _)) in s.char_indices().enumerate() {
        if ci == from {
            byte_from = b;
        }
        if ci == to {
            byte_to = b;
            break;
        }
    }
    (byte_from, byte_to)
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_slice(
    ptr: *const u8,
    len: usize,
    start: i64,
    has_start: u8,
    end: i64,
    has_end: u8,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) {
    let s = unsafe { str_of(ptr, len) };
    let (from, to) = slice_range(
        s,
        if has_start != 0 { Some(start) } else { None },
        if has_end != 0 { Some(end) } else { None },
    );
    let sub = &s.as_bytes()[from..to];
    unsafe {
        *out_ptr = if sub.is_empty() { ptr } else { sub.as_ptr() };
        *out_len = sub.len();
    }
}

/// The code point at code-point index `idx` (JS `charAt` semantics:
/// out of range yields the empty string), as a new heap string.
#[no_mangle]
pub unsafe extern "C" fn eris_str_char_at(ptr: *const u8, len: usize, idx: i64) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    if idx < 0 {
        return unsafe { string_from_bytes(b"") };
    }
    match s.chars().nth(idx as usize) {
        Some(c) => {
            let mut buf = [0u8; 4];
            unsafe { string_from_str(c.encode_utf8(&mut buf)) }
        }
        None => unsafe { string_from_bytes(b"") },
    }
}

/// JS `.at()`: negative counts from the end; out of range is null
/// (returned as a null pointer for the code generator to wrap in `T?`).
#[no_mangle]
pub unsafe extern "C" fn eris_str_at(ptr: *const u8, len: usize, idx: i64) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    let n = s.chars().count() as i64;
    let idx = if idx < 0 { n + idx } else { idx };
    if idx < 0 || idx >= n {
        return std::ptr::null_mut();
    }
    unsafe { eris_str_char_at(ptr, len, idx) }
}

/// JS `codePointAt` (Phase 11, gap A-1): the Unicode code point at
/// code-point index `idx` — the same index units `charAt` uses, not
/// JS's UTF-16 code units. Returns -1 when the index is out of range
/// (including negative); codegen wraps that as `null` in the `int?`
/// result (a real code point is never negative).
#[no_mangle]
pub unsafe extern "C" fn eris_str_code_point_at(ptr: *const u8, len: usize, idx: i64) -> i64 {
    let s = unsafe { str_of(ptr, len) };
    if idx < 0 {
        return -1;
    }
    match s.chars().nth(idx as usize) {
        Some(c) => c as i64,
        None => -1,
    }
}

/// JS `String.fromCodePoint` (Phase 11, gap A-1): a new heap string
/// holding the single character with code point `cp`. An invalid
/// code point (negative, above U+10FFFF, or a UTF-16 surrogate —
/// ErisScript strings are always valid UTF-8, so a lone surrogate
/// cannot be represented) throws a catchable `Error`, mirroring the
/// JS RangeError.
#[no_mangle]
pub unsafe extern "C" fn eris_str_from_code_point(cp: i64) -> *mut u8 {
    let c = u32::try_from(cp).ok().and_then(char::from_u32);
    match c {
        Some(c) => {
            let mut buf = [0u8; 4];
            unsafe { string_from_str(c.encode_utf8(&mut buf)) }
        }
        None => unsafe {
            throw_message(&format!(
                "String.fromCodePoint: {cp} is not a valid Unicode code point"
            ))
        },
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_index_of(
    ptr: *const u8,
    len: usize,
    needle_ptr: *const u8,
    needle_len: usize,
) -> i64 {
    let s = unsafe { str_of(ptr, len) };
    let needle = unsafe { str_of(needle_ptr, needle_len) };
    match s.find(needle) {
        Some(byte_pos) => s[..byte_pos].chars().count() as i64,
        None => -1,
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_includes(
    ptr: *const u8,
    len: usize,
    needle_ptr: *const u8,
    needle_len: usize,
) -> u8 {
    let s = unsafe { str_of(ptr, len) };
    let needle = unsafe { str_of(needle_ptr, needle_len) };
    s.contains(needle) as u8
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_starts_with(
    ptr: *const u8,
    len: usize,
    needle_ptr: *const u8,
    needle_len: usize,
) -> u8 {
    let s = unsafe { str_of(ptr, len) };
    let needle = unsafe { str_of(needle_ptr, needle_len) };
    s.starts_with(needle) as u8
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_ends_with(
    ptr: *const u8,
    len: usize,
    needle_ptr: *const u8,
    needle_len: usize,
) -> u8 {
    let s = unsafe { str_of(ptr, len) };
    let needle = unsafe { str_of(needle_ptr, needle_len) };
    s.ends_with(needle) as u8
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_split(
    ptr: *const u8,
    len: usize,
    sep_ptr: *const u8,
    sep_len: usize,
) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    let sep = unsafe { str_of(sep_ptr, sep_len) };
    let arr = unsafe { eris_array_new(8, EK_STRING) };
    if sep.is_empty() {
        // JS splits into characters for an empty separator.
        let mut buf = [0u8; 4];
        for c in s.chars() {
            let part = unsafe { string_from_str(c.encode_utf8(&mut buf)) };
            unsafe { array_push_ptr_fresh(arr, part) };
        }
    } else {
        for part in s.split(sep) {
            let obj = unsafe { string_from_str(part) };
            unsafe { array_push_ptr_fresh(arr, obj) };
        }
    }
    arr
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_replace(
    ptr: *const u8,
    len: usize,
    search_ptr: *const u8,
    search_len: usize,
    repl_ptr: *const u8,
    repl_len: usize,
) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    let search = unsafe { str_of(search_ptr, search_len) };
    let repl = unsafe { str_of(repl_ptr, repl_len) };
    // JS replaces only the first occurrence for a string pattern.
    let out = s.replacen(search, repl, 1);
    unsafe { string_from_str(&out) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_replace_all(
    ptr: *const u8,
    len: usize,
    search_ptr: *const u8,
    search_len: usize,
    repl_ptr: *const u8,
    repl_len: usize,
) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    let search = unsafe { str_of(search_ptr, search_len) };
    let repl = unsafe { str_of(repl_ptr, repl_len) };
    // JS `replaceAll` with a string pattern replaces every
    // occurrence; an empty search string inserts the replacement
    // around every character (Rust's `str::replace` does the same).
    let out = s.replace(search, repl);
    unsafe { string_from_str(&out) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_trim(ptr: *const u8, len: usize) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    unsafe { string_from_str(s.trim()) }
}

/// mode 0 = lower case, 1 = upper case.
#[no_mangle]
pub unsafe extern "C" fn eris_str_case(ptr: *const u8, len: usize, mode: u8) -> *mut u8 {
    let s = unsafe { str_of(ptr, len) };
    let out = if mode == 0 { s.to_lowercase() } else { s.to_uppercase() };
    unsafe { string_from_str(&out) }
}

/// One step of `for (const c of string)`: reads the code point at byte
/// offset `byte_idx`. Returns 1 and writes the code point and the next
/// byte offset, or 0 at the end of the string.
#[no_mangle]
pub unsafe extern "C" fn eris_str_char_iter(
    ptr: *const u8,
    len: usize,
    byte_idx: u64,
    out_cp: *mut u32,
    out_next: *mut u64,
) -> u8 {
    let s = unsafe { str_of(ptr, len) };
    let bytes = s.as_bytes();
    if (byte_idx as usize) >= bytes.len() {
        return 0;
    }
    match s[byte_idx as usize..].chars().next() {
        Some(c) => {
            unsafe {
                *out_cp = c as u32;
                *out_next = byte_idx + c.len_utf8() as u64;
            }
            1
        }
        None => 0,
    }
}

// ---------------------------------------------------------------------
// Primitive -> string conversion (template literals, string `+`)
// ---------------------------------------------------------------------

fn format_f64(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    format!("{v}")
}

#[no_mangle]
pub extern "C" fn eris_i64_to_string(v: i64) -> *mut u8 {
    unsafe { string_from_str(&v.to_string()) }
}

#[no_mangle]
pub extern "C" fn eris_u64_to_string(v: u64) -> *mut u8 {
    unsafe { string_from_str(&v.to_string()) }
}

#[no_mangle]
pub extern "C" fn eris_i128_to_string(v: i128) -> *mut u8 {
    unsafe { string_from_str(&v.to_string()) }
}

#[no_mangle]
pub extern "C" fn eris_u128_to_string(v: u128) -> *mut u8 {
    unsafe { string_from_str(&v.to_string()) }
}

#[no_mangle]
pub extern "C" fn eris_f64_to_string(v: f64) -> *mut u8 {
    unsafe { string_from_str(&format_f64(v)) }
}

#[no_mangle]
pub extern "C" fn eris_bool_to_string(v: u8) -> *mut u8 {
    unsafe { string_from_str(if v != 0 { "true" } else { "false" }) }
}

#[no_mangle]
pub extern "C" fn eris_char_to_string(v: u32) -> *mut u8 {
    let c = char::from_u32(v).unwrap_or('\u{FFFD}');
    unsafe { string_from_str(&c.to_string()) }
}

/// Membership in a generated Unicode range table (sorted, disjoint,
/// inclusive ranges — see `unicode_tables.rs`, Phase 11 gap A-3).
fn in_ranges(table: &[(u32, u32)], cp: u32) -> bool {
    table
        .binary_search_by(|&(start, end)| {
            if cp < start {
                std::cmp::Ordering::Greater
            } else if cp > end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// Rust `char::is_alphabetic` (Phase 11, gap A-3), answered from
/// the generated range table so the verdict is identical to the
/// Rust predicate code point for code point. A value that is not a
/// Unicode scalar value (a surrogate or above U+10FFFF) classifies
/// as false — Rust's predicate is only defined on `char`, and no
/// range covers those values.
#[no_mangle]
pub extern "C" fn eris_char_is_alphabetic(cp: u32) -> u8 {
    in_ranges(unicode_tables::ALPHABETIC_RANGES, cp) as u8
}

/// Rust `char::is_alphanumeric` (Phase 11, gap A-3); same table
/// discipline as `eris_char_is_alphabetic`.
#[no_mangle]
pub extern "C" fn eris_char_is_alphanumeric(cp: u32) -> u8 {
    in_ranges(unicode_tables::ALPHANUMERIC_RANGES, cp) as u8
}

// =====================================================================
// Arrays
// =====================================================================

#[no_mangle]
pub unsafe extern "C" fn eris_array_new(elem_size: u64, elem_kind: u64) -> *mut u8 {
    let obj = unsafe { alloc_obj(ARR_OBJ_SIZE, TAG_ARRAY) };
    unsafe { write_u64(obj, ARR_ESIZE, elem_size) };
    unsafe { write_u64(obj, ARR_EKIND, elem_kind) };
    obj
}

unsafe fn array_grow(arr: *mut u8) {
    let cap = unsafe { read_u64(arr, ARR_CAP) } as usize;
    let esize = unsafe { read_u64(arr, ARR_ESIZE) } as usize;
    let new_cap = if cap == 0 { 4 } else { cap * 2 };
    let new_layout = std::alloc::Layout::from_size_align(esize * new_cap, 8).unwrap();
    let old_data = unsafe { read_ptr(arr, ARR_DATA) };
    // `realloc` extends the buffer in place when the allocator can,
    // instead of the alloc + copy + dealloc this used to do on every
    // growth; the contents and the header bookkeeping are the same
    // either way (the data pointer is re-read from the header by
    // every user after a push that may have grown the array).
    let new_data = if old_data.is_null() {
        unsafe { std::alloc::alloc(new_layout) }
    } else {
        let old_layout = std::alloc::Layout::from_size_align(esize * cap, 8).unwrap();
        unsafe { std::alloc::realloc(old_data, old_layout, esize * new_cap) }
    };
    if new_data.is_null() {
        std::process::abort();
    }
    unsafe { write_ptr(arr, ARR_DATA, new_data) };
    unsafe { write_u64(arr, ARR_CAP, new_cap as u64) };
}

/// Append the `elem_size` bytes at `src` to the array. Ownership of a
/// heap element transfers to the array (the caller must not retain it
/// separately for the array, nor release it).
#[no_mangle]
pub unsafe extern "C" fn eris_array_push(arr: *mut u8, src: *const u8) {
    // One shared-flag read drives both the container lock and the
    // element marking (this used to load the flag twice, once inside
    // `container_lock` and once here).
    let shared = unsafe { is_shared(arr) };
    unsafe { guard_lock(guard_stripe_for(arr), shared) };
    if shared {
        let ekind = unsafe { read_u64(arr, ARR_EKIND) };
        unsafe { mark_element_shared(ekind, src) };
    }
    unsafe { array_push_body(arr, src) };
    guard_unlock_top();
}

/// The append itself: grow on demand, copy the element bytes, bump
/// the length. Callers provide whatever locking / shared-marking
/// their array needs (or provably does not need).
unsafe fn array_push_body(arr: *mut u8, src: *const u8) {
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    let cap = unsafe { read_u64(arr, ARR_CAP) } as usize;
    if len == cap {
        unsafe { array_grow(arr) };
    }
    let esize = unsafe { read_u64(arr, ARR_ESIZE) } as usize;
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    unsafe { std::ptr::copy_nonoverlapping(src, data.add(len * esize), esize) };
    unsafe { write_u64(arr, ARR_LEN, (len + 1) as u64) };
}

/// Append to an array that is provably unpublished — created by the
/// caller and not yet reachable from any shared container or another
/// task — so the container lock and the shared-marking check of
/// `eris_array_push` are no-ops for it and are skipped. Runtime
/// builders that fill a fresh array before handing it out (split,
/// slice output, the JSON builders, `Promise.all` pre-sizing) use
/// this; the stored bytes and ownership transfer are identical.
unsafe fn array_push_fresh(arr: *mut u8, src: *const u8) {
    unsafe { array_push_body(arr, src) };
}

/// Push an already-allocated heap object pointer as an element
/// (runtime-internal helper for `split`).
unsafe fn array_push_ptr(arr: *mut u8, obj: *mut u8) {
    let src: *const u8 = &obj as *const *mut u8 as *const u8;
    unsafe { eris_array_push(arr, src) };
}

/// `array_push_ptr` for a provably unpublished array (see
/// `array_push_fresh`).
unsafe fn array_push_ptr_fresh(arr: *mut u8, obj: *mut u8) {
    let src: *const u8 = &obj as *const *mut u8 as *const u8;
    unsafe { array_push_fresh(arr, src) };
}

/// Remove the last element, copying its bytes to `out`. Returns 1 if an
/// element was present. Ownership of a heap element transfers to the
/// caller.
#[no_mangle]
pub unsafe extern "C" fn eris_array_pop(arr: *mut u8, out: *mut u8) -> u8 {
    unsafe { container_lock(arr) };
    let result = eris_array_pop_inner(arr, out);
    guard_unlock_top();
    result
}

unsafe fn eris_array_pop_inner(arr: *mut u8, out: *mut u8) -> u8 {
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    if len == 0 {
        return 0;
    }
    let esize = unsafe { read_u64(arr, ARR_ESIZE) } as usize;
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    unsafe { std::ptr::copy_nonoverlapping(data.add((len - 1) * esize), out, esize) };
    unsafe { write_u64(arr, ARR_LEN, (len - 1) as u64) };
    1
}

/// JS `slice` index normalisation for arrays (element indices).
fn arr_slice_range(len: i64, start: Option<i64>, end: Option<i64>) -> (usize, usize) {
    let norm = |idx: i64, default: i64| -> i64 {
        if idx < 0 {
            (len + idx).max(0)
        } else {
            idx.min(len)
        }
    };
    let from = norm(start.unwrap_or(0), 0);
    let to = norm(end.unwrap_or(len), len);
    if to <= from {
        (0, 0)
    } else {
        (from as usize, to as usize)
    }
}

/// `Array.prototype.join` for string arrays (element kind EK_STRING,
/// optionally under EK_NULLABLE): the joined string is built in two
/// passes over the elements — total length first, a single
/// allocation, then each element and separator copied exactly once.
/// Code generation routes only those two element kinds here; every
/// other element type goes through the general element loop in
/// codegen (which stringifies per element). The previous general
/// shape for strings — re-concatenating the whole accumulator once
/// per element — copied O(elements × result) bytes.
///
/// Element rendering: a present string contributes its bytes; an
/// absent (null) element contributes the empty string — JavaScript
/// `join` semantics, deliberately unlike the general string
/// conversion (code generation's `to_string_val`), which renders a
/// null value as the text `null`. The array is only read, never
/// mutated; the container lock is taken like the other whole-array
/// operations so a shared array cannot change under the read.
#[no_mangle]
pub unsafe extern "C" fn eris_array_join(
    arr: *mut u8,
    sep_ptr: *const u8,
    sep_len: usize,
) -> *mut u8 {
    unsafe { container_lock(arr) };
    let out = unsafe { eris_array_join_inner(arr, sep_ptr, sep_len) };
    guard_unlock_top();
    out
}

unsafe fn eris_array_join_inner(
    arr: *mut u8,
    sep_ptr: *const u8,
    sep_len: usize,
) -> *mut u8 {
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    let esize = unsafe { read_u64(arr, ARR_ESIZE) } as usize;
    let ekind = unsafe { read_u64(arr, ARR_EKIND) };
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    let nullable = ekind & EK_NULLABLE != 0;
    debug_assert_eq!(ekind & !EK_NULLABLE, EK_STRING);
    // (byte pointer, byte length) of element `i`'s rendering. For a
    // nullable array the slot is the 16-byte (present byte, pointer)
    // pair the element layout defines; an absent element renders as
    // the empty string (JS join semantics).
    let elem_bytes = |i: usize| -> (*const u8, usize) {
        let slot = unsafe { data.add(i * esize) };
        if nullable {
            if unsafe { *slot } == 0 {
                return (b"".as_ptr(), 0);
            }
            let obj = unsafe { read_ptr(slot, 8) };
            return unsafe { string_bytes(obj) };
        }
        let obj = unsafe { read_ptr(slot, 0) };
        unsafe { string_bytes(obj) }
    };
    let mut total: usize = 0;
    for i in 0..len {
        if i > 0 {
            total += sep_len;
        }
        total += elem_bytes(i).1;
    }
    let obj = unsafe { alloc_obj(STR_BYTES + total, TAG_STRING) };
    unsafe { write_u64(obj, STR_LEN, total as u64) };
    unsafe { write_u64(obj, STR_CAP, total as u64) };
    let mut dst = unsafe { obj.add(STR_BYTES) };
    for i in 0..len {
        if i > 0 && sep_len > 0 {
            unsafe { std::ptr::copy_nonoverlapping(sep_ptr, dst, sep_len) };
            dst = unsafe { dst.add(sep_len) };
        }
        let (p, l) = elem_bytes(i);
        if l > 0 {
            unsafe { std::ptr::copy_nonoverlapping(p, dst, l) };
            dst = unsafe { dst.add(l) };
        }
    }
    obj
}

/// A new array holding copies of the elements in `[start, end)`; heap
/// elements are retained for the new array.
#[no_mangle]
pub unsafe extern "C" fn eris_array_slice(
    arr: *mut u8,
    start: i64,
    has_start: u8,
    end: i64,
    has_end: u8,
) -> *mut u8 {
    unsafe { container_lock(arr) };
    let out = eris_array_slice_inner(arr, start, has_start, end, has_end);
    guard_unlock_top();
    out
}

unsafe fn eris_array_slice_inner(
    arr: *mut u8,
    start: i64,
    has_start: u8,
    end: i64,
    has_end: u8,
) -> *mut u8 {
    let len = unsafe { read_u64(arr, ARR_LEN) } as i64;
    let esize = unsafe { read_u64(arr, ARR_ESIZE) };
    let ekind = unsafe { read_u64(arr, ARR_EKIND) };
    let (from, to) = arr_slice_range(
        len,
        if has_start != 0 { Some(start) } else { None },
        if has_end != 0 { Some(end) } else { None },
    );
    let out = unsafe { eris_array_new(esize, ekind) };
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    let esize = esize as usize;
    for i in from..to {
        let elem = unsafe { data.add(i * esize) };
        // Retain heap elements for their new owner before copying.
        if ekind & EK_NULLABLE != 0 {
            if unsafe { *elem } != 0 && kind_is_heap(ekind) {
                let child = unsafe { read_ptr(elem, 8) };
                unsafe { eris_retain(child) };
            }
        } else if kind_is_heap(ekind) {
            let child = unsafe { read_ptr(elem, 0) };
            unsafe { eris_retain(child) };
        }
        unsafe { array_push_fresh(out, elem) };
    }
    out
}

// =====================================================================
// Errors and exceptions
// =====================================================================

#[no_mangle]
pub unsafe extern "C" fn eris_error_new(msg_ptr: *const u8, msg_len: usize) -> *mut u8 {
    let obj = unsafe { alloc_obj(ERR_OBJ_SIZE, TAG_ERROR) };
    let msg = unsafe { string_from_bytes(bytes_of(msg_ptr, msg_len)) };
    unsafe { write_ptr(obj, ERR_MSG, msg) };
    let stack = unsafe { string_from_bytes(b"") };
    unsafe { write_ptr(obj, ERR_STACK, stack) };
    obj
}

// ---------------------------------------------------------------------
// Call-frame stack (SPEC §7.5 stack traces)
//
// The frame stack lives in the *generated* module, not here: codegen
// keeps a per-thread buffer of raw records (callee name ptr/len,
// call-site file ptr/len, line — all pointing at static string data)
// and emits the push/pop around each call as a handful of inline
// stores. There is no runtime call and no allocation on the call
// path (the previous design — a runtime `Vec<Frame>` of owned
// Strings behind two calls per call site — cost ~270 ns per call
// with a debug-built runtime, ~64 ns with a release one).
//
// The runtime reads the stack back through three small accessors
// the generated module emits alongside the buffer:
//   `eris_frame_count() -> usize`
//   `eris_frame_at(index, out: *mut FrameRec)`
//   `eris_frame_truncate(depth)`
// When a callee throws, the longjmp skips the pops, so each
// exception handler records the frame depth at `eris_exc_push` time
// and a throw truncates the stack back to the catching handler's
// depth after capturing the trace.
// ---------------------------------------------------------------------

/// One frame-stack record, layout-identical to the struct codegen
/// stores into its thread-local frame buffer:
/// `{ ptr, i64, ptr, i64, i32, i32 }` (40 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct FrameRec {
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    _pad: u32,
}

impl FrameRec {
    fn func(&self) -> &str {
        unsafe { str_of(self.func_ptr, self.func_len) }
    }
    fn file(&self) -> &str {
        unsafe { str_of(self.file_ptr, self.file_len) }
    }
}

#[cfg(not(test))]
extern "C" {
    fn eris_frame_count() -> usize;
    fn eris_frame_at(index: usize, out: *mut FrameRec);
    fn eris_frame_truncate(depth: usize);
}

fn frame_depth() -> usize {
    unsafe { eris_frame_count() }
}

fn truncate_frames(depth: usize) {
    unsafe { eris_frame_truncate(depth) }
}

fn frame_at(index: usize) -> FrameRec {
    let mut rec = FrameRec {
        func_ptr: std::ptr::null(),
        func_len: 0,
        file_ptr: std::ptr::null(),
        file_len: 0,
        line: 0,
        _pad: 0,
    };
    unsafe { eris_frame_at(index, &mut rec) };
    rec
}

// The runtime's own test binary has no generated module, so under
// `cfg(test)` the three accessors are backed by a plain thread-local
// Vec instead, and tests push/pop records through the helpers below.
#[cfg(test)]
thread_local! {
    static TEST_FRAMES: std::cell::RefCell<Vec<FrameRec>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
#[no_mangle]
extern "C" fn eris_frame_count() -> usize {
    TEST_FRAMES.with(|f| f.borrow().len())
}

#[cfg(test)]
#[no_mangle]
extern "C" fn eris_frame_at(index: usize, out: *mut FrameRec) {
    TEST_FRAMES.with(|f| {
        let frames = f.borrow();
        unsafe { *out = frames[index] };
    });
}

#[cfg(test)]
#[no_mangle]
extern "C" fn eris_frame_truncate(depth: usize) {
    TEST_FRAMES.with(|f| f.borrow_mut().truncate(depth));
}

#[cfg(test)]
unsafe fn test_frame_push(
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
) {
    TEST_FRAMES.with(|f| {
        f.borrow_mut().push(FrameRec { func_ptr, func_len, file_ptr, file_len, line, _pad: 0 })
    });
}

#[cfg(test)]
fn test_frame_pop() {
    TEST_FRAMES.with(|f| {
        f.borrow_mut().pop();
    });
}

/// Build the JS-flavoured trace for a throw in function `func` at
/// `file`:`line`, using the current frame stack. Frame entries hold
/// (callee, caller's file, call line), so walking them from the top
/// yields each caller with the location of its call into the next
/// function; the outermost caller is the generated entry point, named
/// `main`.
fn capture_trace(func: &str, file: &str, line: u32) -> String {
    let mut out = String::new();
    if line != 0 {
        out.push_str(&format!("at {func} ({file}:{line})"));
    }
    let depth = frame_depth();
    for i in (0..depth).rev() {
        let frame = frame_at(i);
        let caller_rec;
        let caller: &str = if i == 0 {
            "main"
        } else {
            caller_rec = frame_at(i - 1);
            caller_rec.func()
        };
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("at {caller} ({}:{})", frame.file(), frame.line));
    }
    out
}

/// Capture the current trace into an Error object's `stack` field
/// and return it (for uncaught reporting of any exception kind).
unsafe fn attach_trace(obj: *mut u8, func: &str, file: &str, line: u32) -> String {
    let trace = capture_trace(func, file, line);
    if !obj.is_null() && unsafe { read_u64(obj, OFF_TAG) } == TAG_ERROR {
        let stack_obj = unsafe { string_from_bytes(trace.as_bytes()) };
        let old = unsafe { read_ptr(obj, ERR_STACK) };
        unsafe { write_ptr(obj, ERR_STACK, stack_obj) };
        unsafe { eris_release(old) };
    }
    trace
}

/// Exposed for generated code that builds an Error before throwing it
/// through a generic path, and for runtime tests.
#[no_mangle]
pub unsafe extern "C" fn eris_error_attach_stack(
    obj: *mut u8,
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
) {
    let func = unsafe { str_of(func_ptr, func_len) }.to_string();
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    unsafe { attach_trace(obj, &func, &file, line) };
}

struct Handler {
    buf: *mut u8,
    exc_slot: *mut *mut u8,
    frame_depth: usize,
    guard_depth: usize,
}

thread_local! {
    static HANDLERS: RefCell<Vec<Handler>> = const { RefCell::new(Vec::new()) };
}

extern "C" {
    fn longjmp(env: *mut u8, val: i32) -> !;
}

#[no_mangle]
pub unsafe extern "C" fn eris_exc_push(buf: *mut u8, exc_slot: *mut *mut u8) {
    let frame_depth = frame_depth();
    let guard_depth = guard_depth();
    HANDLERS.with(|h| {
        h.borrow_mut().push(Handler { buf, exc_slot, frame_depth, guard_depth })
    });
}

#[no_mangle]
pub extern "C" fn eris_exc_pop() {
    let handler = HANDLERS.with(|h| h.borrow_mut().pop());
    if let Some(handler) = handler {
        // Defensive: keep the frame stack balanced even if a pop was
        // skipped by an inner longjmp that this handler did not catch.
        truncate_frames(handler.frame_depth);
        truncate_guards(handler.guard_depth);
    }
}

/// The message bytes of an exception object (an Error object, or —
/// defensively — a heap string used as one).
unsafe fn exception_message(obj: *const u8) -> String {
    if obj.is_null() {
        return "null".to_string();
    }
    match unsafe { read_u64(obj, OFF_TAG) } {
        TAG_ERROR => {
            let msg = unsafe { read_ptr(obj, ERR_MSG) };
            if msg.is_null() {
                String::new()
            } else {
                let (p, l) = unsafe { string_bytes(msg) };
                unsafe { str_of(p, l) }.to_string()
            }
        }
        TAG_STRING => {
            let (p, l) = unsafe { string_bytes(obj) };
            unsafe { str_of(p, l) }.to_string()
        }
        _ => "Error".to_string(),
    }
}

/// Deliver `obj` to the innermost handler (restoring that handler's
/// frame depth) or report it as uncaught with `trace`.
unsafe fn deliver_throw(obj: *mut u8, trace: &str) -> ! {
    let handler = HANDLERS.with(|h| h.borrow_mut().pop());
    match handler {
        Some(handler) => {
            truncate_frames(handler.frame_depth);
            // A throw may unwind past compound-operation guards whose
            // `Unguard` never runs: release them back to the depth
            // the catching handler recorded.
            truncate_guards(handler.guard_depth);
            unsafe { *handler.exc_slot = obj };
            unsafe { longjmp(handler.buf, 1) }
        }
        None => {
            let message = unsafe { exception_message(obj) };
            let stderr = std::io::stderr();
            let mut lock = stderr.lock();
            let _ = writeln!(lock, "uncaught exception: {message}");
            if !trace.is_empty() {
                let _ = writeln!(lock, "{trace}");
            }
            let _ = lock.flush();
            std::process::exit(1);
        }
    }
}

/// Capture a fresh trace for `obj`, then deliver it.
unsafe fn throw_with_trace(obj: *mut u8, func: &str, file: &str, line: u32) -> ! {
    let trace = unsafe { attach_trace(obj, func, file, line) };
    unsafe { deliver_throw(obj, &trace) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_throw(obj: *mut u8) -> ! {
    // No new site information (e.g. a finally-only rethrow): keep the
    // trace captured when the exception was first thrown.
    let trace = if !obj.is_null() && unsafe { read_u64(obj, OFF_TAG) } == TAG_ERROR {
        let stack = unsafe { read_ptr(obj, ERR_STACK) };
        if stack.is_null() {
            String::new()
        } else {
            let (p, l) = unsafe { string_bytes(stack) };
            unsafe { str_of(p, l) }.to_string()
        }
    } else {
        String::new()
    };
    unsafe { deliver_throw(obj, &trace) }
}

/// Throw with the throw site's function name and source location
/// (SPEC §7.5): the trace's first line points at the `throw` itself.
#[no_mangle]
pub unsafe extern "C" fn eris_throw_at(
    obj: *mut u8,
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
) -> ! {
    let func = unsafe { str_of(func_ptr, func_len) }.to_string();
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    unsafe { throw_with_trace(obj, &func, &file, line) }
}

/// Create an `Error` from a message and throw it. Used by generated
/// code for runtime failures (index out of bounds, ...).
#[no_mangle]
pub unsafe extern "C" fn eris_throw_error(msg_ptr: *const u8, msg_len: usize) -> ! {
    let obj = unsafe { eris_error_new(msg_ptr, msg_len) };
    unsafe { eris_throw(obj) }
}

/// `eris_throw_error` with the failure site's function and location.
#[no_mangle]
pub unsafe extern "C" fn eris_throw_error_at(
    msg_ptr: *const u8,
    msg_len: usize,
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
) -> ! {
    let obj = unsafe { eris_error_new(msg_ptr, msg_len) };
    let func = unsafe { str_of(func_ptr, func_len) }.to_string();
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    unsafe { throw_with_trace(obj, &func, &file, line) }
}

// =====================================================================
// Output helpers (console.log / console.error / console.warn)
// =====================================================================

#[no_mangle]
pub extern "C" fn eris_print_set_stream(to_stderr: u8) {
    STREAM.store(to_stderr, Ordering::Relaxed);
}

fn write_out(bytes: &[u8]) {
    if STREAM.load(Ordering::Relaxed) == 0 {
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        let _ = lock.write_all(bytes);
    } else {
        let stderr = std::io::stderr();
        let mut lock = stderr.lock();
        let _ = lock.write_all(bytes);
    }
}

fn write_str(s: &str) {
    write_out(s.as_bytes());
}

#[no_mangle]
pub extern "C" fn eris_print_i64(v: i64) {
    write_str(&v.to_string());
}

#[no_mangle]
pub extern "C" fn eris_print_u64(v: u64) {
    write_str(&v.to_string());
}

#[no_mangle]
pub extern "C" fn eris_print_i128(v: i128) {
    write_str(&v.to_string());
}

#[no_mangle]
pub extern "C" fn eris_print_u128(v: u128) {
    write_str(&v.to_string());
}

#[no_mangle]
pub extern "C" fn eris_print_f64(v: f64) {
    write_str(&format_f64(v));
}

#[no_mangle]
pub extern "C" fn eris_print_bool(v: u8) {
    write_str(if v != 0 { "true" } else { "false" });
}

#[no_mangle]
pub extern "C" fn eris_print_char(v: u32) {
    match char::from_u32(v) {
        Some(c) => {
            let mut buf = [0u8; 4];
            write_str(c.encode_utf8(&mut buf));
        }
        None => write_str("\u{FFFD}"),
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_print_str(ptr: *const u8, len: usize) {
    if len == 0 {
        return;
    }
    write_out(unsafe { bytes_of(ptr, len) });
}

#[no_mangle]
pub extern "C" fn eris_print_null() {
    write_str("null");
}

#[no_mangle]
pub extern "C" fn eris_print_space() {
    write_out(b" ");
}

#[no_mangle]
pub extern "C" fn eris_print_newline() {
    write_out(b"\n");
    if STREAM.load(Ordering::Relaxed) == 0 {
        let _ = std::io::stdout().flush();
    } else {
        let _ = std::io::stderr().flush();
    }
}

/// Print an Error object the way a JS console would introduce it.
#[no_mangle]
pub unsafe extern "C" fn eris_print_error(obj: *const u8) {
    let message = unsafe { exception_message(obj) };
    write_str("Error: ");
    write_str(&message);
}

/// Print an array (recursively) in the `[ a, b, c ]` shape.
#[no_mangle]
pub unsafe extern "C" fn eris_print_array(arr: *const u8) {
    let mut out = String::new();
    unsafe { format_array(arr, &mut out) };
    write_str(&out);
}

unsafe fn format_array(arr: *const u8, out: &mut String) {
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    let esize = unsafe { read_u64(arr, ARR_ESIZE) } as usize;
    let ekind = unsafe { read_u64(arr, ARR_EKIND) };
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    if len == 0 {
        out.push_str("[]");
        return;
    }
    out.push_str("[ ");
    for i in 0..len {
        if i > 0 {
            out.push_str(", ");
        }
        let elem = unsafe { data.add(i * esize) };
        unsafe { format_element(ekind, elem, out) };
    }
    out.push_str(" ]");
}

unsafe fn format_element(kind: u64, elem: *const u8, out: &mut String) {
    if kind & EK_NULLABLE != 0 {
        if unsafe { *elem } == 0 {
            out.push_str("null");
        } else {
            unsafe { format_element(kind & !EK_NULLABLE, elem.add(8), out) };
        }
        return;
    }
    unsafe fn read<T: Copy>(p: *const u8) -> T {
        unsafe { std::ptr::read_unaligned(p as *const T) }
    }
    match kind {
        EK_I8 => out.push_str(&unsafe { read::<i8>(elem) }.to_string()),
        EK_I16 => out.push_str(&unsafe { read::<i16>(elem) }.to_string()),
        EK_I32 => out.push_str(&unsafe { read::<i32>(elem) }.to_string()),
        EK_I64 => out.push_str(&unsafe { read::<i64>(elem) }.to_string()),
        EK_I128 => out.push_str(&unsafe { read::<i128>(elem) }.to_string()),
        EK_U8 => out.push_str(&unsafe { read::<u8>(elem) }.to_string()),
        EK_U16 => out.push_str(&unsafe { read::<u16>(elem) }.to_string()),
        EK_U32 => out.push_str(&unsafe { read::<u32>(elem) }.to_string()),
        EK_U64 => out.push_str(&unsafe { read::<u64>(elem) }.to_string()),
        EK_U128 => out.push_str(&unsafe { read::<u128>(elem) }.to_string()),
        EK_F32 => out.push_str(&format_f64(unsafe { read::<f32>(elem) } as f64)),
        EK_F64 => out.push_str(&format_f64(unsafe { read::<f64>(elem) })),
        EK_BOOL => out.push_str(if unsafe { read::<u8>(elem) } != 0 { "true" } else { "false" }),
        EK_CHAR => {
            let cp = unsafe { read::<u32>(elem) };
            match char::from_u32(cp) {
                Some(c) => out.push(c),
                None => out.push('\u{FFFD}'),
            }
        }
        EK_STRING => {
            let obj = unsafe { read_ptr(elem, 0) };
            if obj.is_null() {
                out.push_str("null");
            } else {
                let (p, l) = unsafe { string_bytes(obj) };
                out.push_str(unsafe { str_of(p, l) });
            }
        }
        EK_ARRAY => {
            let obj = unsafe { read_ptr(elem, 0) };
            if obj.is_null() {
                out.push_str("null");
            } else {
                unsafe { format_array(obj, out) };
            }
        }
        EK_ERROR => {
            let obj = unsafe { read_ptr(elem, 0) };
            out.push_str("Error: ");
            out.push_str(&unsafe { exception_message(obj) });
        }
        EK_STRVIEW => {
            let p = unsafe { read_ptr(elem, 0) };
            let l = unsafe { read_u64(elem, 8) } as usize;
            out.push_str(unsafe { str_of(p, l) });
        }
        _ => out.push_str("?"),
    }
}

// =====================================================================
// Float power and panics
// =====================================================================

#[no_mangle]
pub extern "C" fn eris_pow_f64(base: f64, exp: f64) -> f64 {
    base.powf(exp)
}

fn panic_exit(message: &str) -> ! {
    let stderr = std::io::stderr();
    let mut lock = stderr.lock();
    let _ = writeln!(lock, "panic: {message}");
    let _ = lock.flush();
    std::process::exit(1);
}

/// Panic with a source location (SPEC §7.5):
/// `panic: <message> at <file>:<line>:<col>`.
fn panic_exit_at(message: &str, file: &str, line: u32, col: u32) -> ! {
    if file.is_empty() {
        panic_exit(message);
    }
    let stderr = std::io::stderr();
    let mut lock = stderr.lock();
    let _ = writeln!(lock, "panic: {message} at {file}:{line}:{col}");
    let _ = lock.flush();
    std::process::exit(1);
}

#[no_mangle]
pub extern "C" fn eris_panic_overflow() -> ! {
    panic_exit("integer overflow");
}

#[no_mangle]
pub unsafe extern "C" fn eris_panic_overflow_at(
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> ! {
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    panic_exit_at("integer overflow", &file, line, col);
}

#[no_mangle]
pub extern "C" fn eris_panic_div_zero() -> ! {
    panic_exit("division by zero");
}

#[no_mangle]
pub unsafe extern "C" fn eris_panic_div_zero_at(
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> ! {
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    panic_exit_at("division by zero", &file, line, col);
}

#[no_mangle]
pub unsafe extern "C" fn eris_panic(ptr: *const u8, len: usize) -> ! {
    let bytes = unsafe { bytes_of(ptr, len) };
    let message = String::from_utf8_lossy(bytes).into_owned();
    panic_exit(&message);
}

#[no_mangle]
pub unsafe extern "C" fn eris_panic_at(
    ptr: *const u8,
    len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
    col: u32,
) -> ! {
    let bytes = unsafe { bytes_of(ptr, len) };
    let message = String::from_utf8_lossy(bytes).into_owned();
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    panic_exit_at(&message, &file, line, col);
}

// =====================================================================
// Structs, cells, interface boxes, union boxes (Phase 6)
// =====================================================================

/// Allocate a struct object (object shape, class instance, tuple or
/// closure) whose layout is described by the static descriptor at
/// `desc`: `[total_size, class_id, child_count, child_offset...]`.
/// The object is zero-initialised; the caller stores the fields.
#[no_mangle]
pub unsafe extern "C" fn eris_struct_new(desc: *const u64) -> *mut u8 {
    let total = unsafe { read_u64(desc as *const u8, 0) } as usize;
    let obj = unsafe { alloc_obj(total.max(STRUCT_FIELDS), TAG_STRUCT) };
    unsafe { write_ptr(obj, STRUCT_DESC, desc as *mut u8) };
    obj
}

/// The class id stored in a struct object's descriptor (0 for plain
/// objects/tuples/closures). Used by `instanceof`.
#[no_mangle]
pub unsafe extern "C" fn eris_struct_class_id(obj: *const u8) -> u64 {
    if obj.is_null() {
        return 0;
    }
    match unsafe { read_u64(obj, OFF_TAG) } {
        TAG_STRUCT => {
            let desc = unsafe { read_ptr(obj, STRUCT_DESC) };
            unsafe { read_u64(desc, 8) }
        }
        TAG_IFACE => {
            let data = unsafe { read_ptr(obj, IFACE_DATA) };
            if data.is_null() {
                0
            } else {
                unsafe { eris_struct_class_id(data) }
            }
        }
        _ => 0,
    }
}

/// Allocate a capture cell for a closure-captured variable.
#[no_mangle]
pub unsafe extern "C" fn eris_cell_new() -> *mut u8 {
    unsafe { alloc_obj(CELL_OBJ_SIZE, TAG_CELL) }
}

/// Allocate an interface box owning a reference to `data` (retained
/// here) plus the static/dynamic vtable pointer `vtable`.
#[no_mangle]
pub unsafe extern "C" fn eris_iface_new(data: *mut u8, vtable: *const u8) -> *mut u8 {
    let obj = unsafe { alloc_obj(IFACE_OBJ_SIZE, TAG_IFACE) };
    unsafe { eris_retain(data) };
    unsafe { write_ptr(obj, IFACE_DATA, data) };
    unsafe { write_ptr(obj, IFACE_VTABLE, vtable as *mut u8) };
    obj
}

/// Allocate a discriminated-union box for member `tag` (an index into
/// the canonical member list of the union type).
#[no_mangle]
pub unsafe extern "C" fn eris_union_new(tag: u64) -> *mut u8 {
    let obj = unsafe { alloc_obj(UNION_OBJ_SIZE, TAG_UNION) };
    unsafe { write_u64(obj, UNION_TAG, tag) };
    obj
}

/// Plain heap allocation that is never freed (used for the dynamic
/// vtables of interface-to-interface coercions; bounded and tiny).
#[no_mangle]
pub unsafe extern "C" fn eris_alloc_bytes(size: u64) -> *mut u8 {
    let p = unsafe { std::alloc::alloc(layout(size as usize)) };
    if p.is_null() {
        std::process::abort();
    }
    unsafe { std::ptr::write_bytes(p, 0, size as usize) };
    p
}

// =====================================================================
// Maps and sets (Phase 6)
// =====================================================================
//
// One storage engine serves both tags: a set is a map with value size
// zero. Entries live in a dense buffer in insertion order (deletions
// leave dead entries, skipped by iteration); an open-addressing index
// of entry positions gives lookup. Keys compare by content for string
// keys (EK_STRING, possibly under EK_NULLABLE) and by raw slot bytes
// otherwise, so other heap keys use identity. Heap keys and values are
// retained on insertion and released on overwrite/delete/clear/free.

const ENTRY_HASH: usize = 0;
const ENTRY_ALIVE: usize = 8;
const ENTRY_KEY: usize = 16;

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

fn map_entry_stride(obj: *const u8) -> usize {
    let key_size = unsafe { read_u64(obj, MAP_KEY_SIZE) } as usize;
    let val_size = unsafe { read_u64(obj, MAP_VAL_SIZE) } as usize;
    ENTRY_KEY + align8(key_size) + align8(val_size)
}

fn map_value_offset(obj: *const u8) -> usize {
    let key_size = unsafe { read_u64(obj, MAP_KEY_SIZE) } as usize;
    ENTRY_KEY + align8(key_size)
}

unsafe fn map_entry_ptr(obj: *const u8, index: usize) -> *mut u8 {
    let entries = unsafe { read_ptr(obj, MAP_ENTRIES) };
    unsafe { entries.add(index * map_entry_stride(obj)) }
}

/// The byte range that identifies a key slot for hashing: the string
/// contents for string keys, the raw slot bytes otherwise.
unsafe fn map_key_bytes<'a>(obj: *const u8, slot: *const u8) -> &'a [u8] {
    let kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let size = unsafe { read_u64(obj, MAP_KEY_SIZE) } as usize;
    if kind & !EK_NULLABLE == EK_STRING {
        let ptr = if kind & EK_NULLABLE != 0 {
            if unsafe { *slot } == 0 {
                return &[];
            }
            unsafe { read_ptr(slot, 8) }
        } else {
            unsafe { read_ptr(slot, 0) }
        };
        if ptr.is_null() {
            return &[];
        }
        let (p, l) = unsafe { string_bytes(ptr) };
        return unsafe { bytes_of(p, l) };
    }
    unsafe { bytes_of(slot, size) }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    if hash == 0 {
        hash = 1;
    }
    hash
}

unsafe fn map_key_hash(obj: *const u8, slot: *const u8) -> u64 {
    fnv1a(unsafe { map_key_bytes(obj, slot) })
}

unsafe fn map_keys_equal(obj: *const u8, a: *const u8, b: *const u8) -> bool {
    unsafe { map_key_bytes(obj, a) == map_key_bytes(obj, b) }
}

unsafe fn map_index_get(obj: *const u8, index: *const i64, icap: usize, hash: u64) -> i64 {
    if icap == 0 {
        return -1;
    }
    let mask = (icap - 1) as u64;
    let mut slot = (hash & mask) as usize;
    loop {
        let entry = unsafe { *index.add(slot) };
        if entry < 0 {
            return -1;
        }
        let entry_ptr = unsafe { map_entry_ptr(obj, entry as usize) };
        if unsafe { read_u64(entry_ptr, ENTRY_HASH) } == hash {
            return entry;
        }
        slot = (slot + 1) & mask as usize;
    }
}

unsafe fn map_reindex(obj: *mut u8) {
    let len = unsafe { read_u64(obj, MAP_LEN) } as usize;
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    let mut icap = 16usize;
    while icap < (len + 1) * 2 {
        icap *= 2;
    }
    let old = unsafe { read_ptr(obj, MAP_INDEX) };
    let old_icap = unsafe { read_u64(obj, MAP_ICAP) } as usize;
    if !old.is_null() && old_icap > 0 {
        let old_layout =
            std::alloc::Layout::from_size_align(old_icap * 8, 8).unwrap();
        unsafe { std::alloc::dealloc(old, old_layout) };
    }
    let layout = std::alloc::Layout::from_size_align(icap * 8, 8).unwrap();
    let index = unsafe { std::alloc::alloc(layout) } as *mut i64;
    if index.is_null() {
        std::process::abort();
    }
    for i in 0..icap {
        unsafe { *index.add(i) = -1 };
    }
    unsafe { write_ptr(obj, MAP_INDEX, index as *mut u8) };
    unsafe { write_u64(obj, MAP_ICAP, icap as u64) };
    let mask = (icap - 1) as u64;
    for i in 0..cap {
        let entry_ptr = unsafe { map_entry_ptr(obj, i) };
        if unsafe { *entry_ptr.add(ENTRY_ALIVE) } == 0 {
            continue;
        }
        let hash = unsafe { read_u64(entry_ptr, ENTRY_HASH) };
        let mut slot = (hash & mask) as usize;
        while unsafe { *index.add(slot) } >= 0 {
            slot = (slot + 1) & mask as usize;
        }
        unsafe { *index.add(slot) = i as i64 };
    }
}

/// Find the entry position for `key` (a slot of key_size bytes), or -1.
unsafe fn map_find(obj: *const u8, key: *const u8) -> i64 {
    let icap = unsafe { read_u64(obj, MAP_ICAP) } as usize;
    if icap == 0 {
        return -1;
    }
    let index = unsafe { read_ptr(obj, MAP_INDEX) } as *const i64;
    let hash = unsafe { map_key_hash(obj, key) };
    let mask = (icap - 1) as u64;
    let mut slot = (hash & mask) as usize;
    loop {
        let entry = unsafe { *index.add(slot) };
        if entry < 0 {
            return -1;
        }
        let entry_ptr = unsafe { map_entry_ptr(obj, entry as usize) };
        if unsafe { read_u64(entry_ptr, ENTRY_HASH) } == hash
            && unsafe { map_keys_equal(obj, entry_ptr.add(ENTRY_KEY), key) }
        {
            return entry;
        }
        slot = (slot + 1) & mask as usize;
    }
}

unsafe fn map_grow_entries(obj: *mut u8) {
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    let stride = map_entry_stride(obj);
    let new_cap = if cap == 0 { 8 } else { cap * 2 };
    let new_layout = std::alloc::Layout::from_size_align(stride * new_cap, 8).unwrap();
    let new_buf = unsafe { std::alloc::alloc(new_layout) };
    if new_buf.is_null() {
        std::process::abort();
    }
    unsafe { std::ptr::write_bytes(new_buf, 0, stride * new_cap) };
    let old = unsafe { read_ptr(obj, MAP_ENTRIES) };
    if !old.is_null() && cap > 0 {
        unsafe { std::ptr::copy_nonoverlapping(old, new_buf, stride * cap) };
        let old_layout = std::alloc::Layout::from_size_align(stride * cap, 8).unwrap();
        unsafe { std::alloc::dealloc(old, old_layout) };
    }
    unsafe { write_ptr(obj, MAP_ENTRIES, new_buf) };
    unsafe { write_u64(obj, MAP_CAP, new_cap as u64) };
}

unsafe fn map_new(tag: u64, key_kind: u64, key_size: u64, val_kind: u64, val_size: u64) -> *mut u8 {
    let obj = unsafe { alloc_obj(MAP_OBJ_SIZE, tag) };
    unsafe { write_u64(obj, MAP_KEY_KIND, key_kind) };
    unsafe { write_u64(obj, MAP_KEY_SIZE, key_size) };
    unsafe { write_u64(obj, MAP_VAL_KIND, val_kind) };
    unsafe { write_u64(obj, MAP_VAL_SIZE, val_size) };
    obj
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_new(
    key_kind: u64,
    key_size: u64,
    val_kind: u64,
    val_size: u64,
) -> *mut u8 {
    unsafe { map_new(TAG_MAP, key_kind, key_size, val_kind, val_size) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_set_new(key_kind: u64, key_size: u64) -> *mut u8 {
    unsafe { map_new(TAG_SET, key_kind, key_size, 0, 0) }
}

/// Insert or overwrite. Key and value bytes are copied from the given
/// slots; heap keys/values are retained for the container.
unsafe fn map_put(obj: *mut u8, key: *const u8, value: *const u8) -> bool {
    let key_kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let key_size = unsafe { read_u64(obj, MAP_KEY_SIZE) } as usize;
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    let val_size = unsafe { read_u64(obj, MAP_VAL_SIZE) } as usize;
    // The caller holds the container lock. Storing into a shared map
    // publishes the key/value graphs (see `eris_mark_shared`).
    if unsafe { is_shared(obj) } {
        unsafe { mark_element_shared(key_kind, key) };
        if val_size > 0 {
            unsafe { mark_element_shared(val_kind, value) };
        }
    }
    let existing = unsafe { map_find(obj, key) };
    if existing >= 0 {
        let entry_ptr = unsafe { map_entry_ptr(obj, existing as usize) };
        let val_ptr = unsafe { entry_ptr.add(map_value_offset(obj)) };
        if val_size > 0 {
            unsafe { release_element(val_kind, val_ptr) };
            unsafe { std::ptr::copy_nonoverlapping(value, val_ptr, val_size) };
            unsafe { retain_element(val_kind, val_ptr) };
        }
        return false;
    }
    // Append a new entry at the end of the dense buffer (its position
    // may exceed the live length: deletions leave dead entries).
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    // Entries are stored at positions 0..cap_used; track the used count
    // in the entries themselves by scanning for the first never-used
    // slot: positions beyond the high-water mark have hash 0.
    let mut pos = 0usize;
    let mut reused = false;
    // Prefer reusing a dead slot would break insertion order, so always
    // append at the high-water mark instead.
    let _ = &mut reused;
    while pos < cap {
        let entry_ptr = unsafe { map_entry_ptr(obj, pos) };
        if unsafe { read_u64(entry_ptr, ENTRY_HASH) } == 0 {
            break;
        }
        pos += 1;
    }
    if pos >= cap {
        unsafe { map_grow_entries(obj) };
    }
    let entry_ptr = unsafe { map_entry_ptr(obj, pos) };
    let hash = unsafe { map_key_hash(obj, key) };
    unsafe { write_u64(entry_ptr, ENTRY_HASH, hash) };
    unsafe { *entry_ptr.add(ENTRY_ALIVE) = 1 };
    let key_ptr = unsafe { entry_ptr.add(ENTRY_KEY) };
    unsafe { std::ptr::copy_nonoverlapping(key, key_ptr, key_size) };
    unsafe { retain_element(key_kind, key_ptr) };
    if val_size > 0 {
        let val_ptr = unsafe { entry_ptr.add(map_value_offset(obj)) };
        unsafe { std::ptr::copy_nonoverlapping(value, val_ptr, val_size) };
        unsafe { retain_element(val_kind, val_ptr) };
    }
    let len = unsafe { read_u64(obj, MAP_LEN) };
    unsafe { write_u64(obj, MAP_LEN, len + 1) };
    unsafe { map_reindex(obj) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_set(obj: *mut u8, key: *const u8, value: *const u8) {
    unsafe { container_lock(obj) };
    unsafe { map_put(obj, key, value) };
    guard_unlock_top();
}

#[no_mangle]
pub unsafe extern "C" fn eris_set_add(obj: *mut u8, key: *const u8) -> u8 {
    unsafe { container_lock(obj) };
    let added = unsafe { map_put(obj, key, key) as u8 };
    guard_unlock_top();
    added
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_has(obj: *const u8, key: *const u8) -> u8 {
    unsafe { container_lock(obj as *mut u8) };
    let found = (unsafe { map_find(obj, key) } >= 0) as u8;
    guard_unlock_top();
    found
}

/// Copy the value for `key` into `out` (value_size bytes). A heap value
/// is retained, so the caller owns the copied reference. Returns 1 if
/// present.
#[no_mangle]
pub unsafe extern "C" fn eris_map_get(obj: *const u8, key: *const u8, out: *mut u8) -> u8 {
    unsafe { container_lock(obj as *mut u8) };
    let result = eris_map_get_inner(obj, key, out);
    guard_unlock_top();
    result
}

unsafe fn eris_map_get_inner(obj: *const u8, key: *const u8, out: *mut u8) -> u8 {
    let found = unsafe { map_find(obj, key) };
    if found < 0 {
        return 0;
    }
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    let val_size = unsafe { read_u64(obj, MAP_VAL_SIZE) } as usize;
    let entry_ptr = unsafe { map_entry_ptr(obj, found as usize) };
    let val_ptr = unsafe { entry_ptr.add(map_value_offset(obj)) };
    if val_size > 0 {
        unsafe { std::ptr::copy_nonoverlapping(val_ptr, out, val_size) };
        unsafe { retain_element(val_kind, out) };
    }
    1
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_delete(obj: *mut u8, key: *const u8) -> u8 {
    unsafe { container_lock(obj) };
    let result = eris_map_delete_inner(obj, key);
    guard_unlock_top();
    result
}

unsafe fn eris_map_delete_inner(obj: *mut u8, key: *const u8) -> u8 {
    let found = unsafe { map_find(obj, key) };
    if found < 0 {
        return 0;
    }
    let key_kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    let entry_ptr = unsafe { map_entry_ptr(obj, found as usize) };
    unsafe { release_element(key_kind, entry_ptr.add(ENTRY_KEY)) };
    unsafe { release_element(val_kind, entry_ptr.add(map_value_offset(obj))) };
    unsafe { *entry_ptr.add(ENTRY_ALIVE) = 0 };
    let len = unsafe { read_u64(obj, MAP_LEN) };
    unsafe { write_u64(obj, MAP_LEN, len - 1) };
    unsafe { map_reindex(obj) };
    1
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_clear(obj: *mut u8) {
    unsafe { container_lock(obj) };
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    let key_kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    for i in 0..cap {
        let entry_ptr = unsafe { map_entry_ptr(obj, i) };
        if unsafe { *entry_ptr.add(ENTRY_ALIVE) } == 0 {
            continue;
        }
        unsafe { release_element(key_kind, entry_ptr.add(ENTRY_KEY)) };
        unsafe { release_element(val_kind, entry_ptr.add(map_value_offset(obj))) };
        unsafe { *entry_ptr.add(ENTRY_ALIVE) = 0 };
        unsafe { write_u64(entry_ptr, ENTRY_HASH, 0) };
    }
    unsafe { write_u64(obj, MAP_LEN, 0) };
    unsafe { map_reindex(obj) };
    guard_unlock_top();
}

/// Copy the key (and value, for maps) of the `n`-th live entry in
/// insertion order into the out slots, retaining heap keys/values.
/// Returns 1 while `n` is in range.
#[no_mangle]
pub unsafe extern "C" fn eris_map_entry_at(
    obj: *const u8,
    n: u64,
    key_out: *mut u8,
    val_out: *mut u8,
) -> u8 {
    unsafe { container_lock(obj as *mut u8) };
    let result = eris_map_entry_at_inner(obj, n, key_out, val_out);
    guard_unlock_top();
    result
}

unsafe fn eris_map_entry_at_inner(
    obj: *const u8,
    n: u64,
    key_out: *mut u8,
    val_out: *mut u8,
) -> u8 {
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    let key_kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let key_size = unsafe { read_u64(obj, MAP_KEY_SIZE) } as usize;
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    let val_size = unsafe { read_u64(obj, MAP_VAL_SIZE) } as usize;
    let mut seen = 0u64;
    for i in 0..cap {
        let entry_ptr = unsafe { map_entry_ptr(obj, i) };
        if unsafe { *entry_ptr.add(ENTRY_ALIVE) } == 0 {
            continue;
        }
        if seen == n {
            unsafe { std::ptr::copy_nonoverlapping(entry_ptr.add(ENTRY_KEY), key_out, key_size) };
            unsafe { retain_element(key_kind, key_out) };
            if val_size > 0 && !val_out.is_null() {
                let val_ptr = unsafe { entry_ptr.add(map_value_offset(obj)) };
                unsafe { std::ptr::copy_nonoverlapping(val_ptr, val_out, val_size) };
                unsafe { retain_element(val_kind, val_out) };
            }
            return 1;
        }
        seen += 1;
    }
    0
}

unsafe fn map_for_each_child(obj: *mut u8, f: &mut impl FnMut(*mut u8)) {
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    let key_kind = unsafe { read_u64(obj, MAP_KEY_KIND) };
    let val_kind = unsafe { read_u64(obj, MAP_VAL_KIND) };
    for i in 0..cap {
        let entry_ptr = unsafe { map_entry_ptr(obj, i) };
        if unsafe { *entry_ptr.add(ENTRY_ALIVE) } == 0 {
            continue;
        }
        for (kind, slot) in [
            (key_kind, unsafe { entry_ptr.add(ENTRY_KEY) }),
            (val_kind, unsafe { entry_ptr.add(map_value_offset(obj)) }),
        ] {
            if kind & EK_NULLABLE != 0 {
                if unsafe { *slot } != 0 && kind_is_heap(kind) {
                    let child = unsafe { read_ptr(slot, 8) };
                    if !child.is_null() {
                        f(child);
                    }
                }
            } else if kind_is_heap(kind) {
                let child = unsafe { read_ptr(slot, 0) };
                if !child.is_null() {
                    f(child);
                }
            }
        }
    }
}

unsafe fn map_free_storage(obj: *mut u8, release_children: bool) {
    if release_children {
        unsafe { eris_map_clear(obj) };
    }
    let entries = unsafe { read_ptr(obj, MAP_ENTRIES) };
    let cap = unsafe { read_u64(obj, MAP_CAP) } as usize;
    if !entries.is_null() && cap > 0 {
        let stride = map_entry_stride(obj);
        let entries_layout =
            std::alloc::Layout::from_size_align(stride * cap, 8).unwrap();
        unsafe { std::alloc::dealloc(entries, entries_layout) };
    }
    let index = unsafe { read_ptr(obj, MAP_INDEX) };
    let icap = unsafe { read_u64(obj, MAP_ICAP) } as usize;
    if !index.is_null() && icap > 0 {
        let index_layout = std::alloc::Layout::from_size_align(icap * 8, 8).unwrap();
        unsafe { std::alloc::dealloc(index, index_layout) };
    }
    unsafe { std::alloc::dealloc(obj, layout(MAP_OBJ_SIZE)) };
}

// =====================================================================
// Phase 7: std primitives, parse helpers, Math helpers, JSON DOM
//
// These functions back the `std:` modules and the completed global
// surface (see std/README.md). They are reached through
// compiler-recognised native declarations inside the std sources —
// they are not a user-facing FFI. Ownership follows the runtime
// convention: heap arguments are borrowed (the callee leaves the
// caller's reference alone; a callee that keeps a value retains it),
// returned heap objects are owned (+1) by the caller. Failures throw
// a catchable `Error` with a useful message; no Rust panic crosses
// into generated code.
// =====================================================================

/// The text of a heap string object argument (borrowed).
unsafe fn arg_str(obj: *const u8) -> String {
    let (p, l) = unsafe { string_bytes(obj) };
    unsafe { str_of(p, l) }.to_string()
}

/// Throw a catchable `Error` with `message`. Never returns.
unsafe fn throw_message(message: &str) -> ! {
    let obj = unsafe { eris_error_new(message.as_ptr(), message.len()) };
    unsafe { eris_throw(obj) }
}

unsafe fn throw_io(context: &str, path: &str, e: &std::io::Error) -> ! {
    unsafe { throw_message(&format!("{context} '{path}': {e}")) }
}

/// A new Eris array of strings built from `items` (owned +1).
unsafe fn string_array(items: &[String]) -> *mut u8 {
    let arr = unsafe { eris_array_new(8, EK_STRING) };
    for item in items {
        let obj = unsafe { string_from_str(item) };
        unsafe { array_push_ptr_fresh(arr, obj) };
    }
    arr
}

/// A new Eris array of i64 built from `items` (owned +1).
unsafe fn i64_array(items: &[i64]) -> *mut u8 {
    let arr = unsafe { eris_array_new(8, EK_I64) };
    for item in items {
        unsafe { array_push_fresh(arr, (item as *const i64) as *const u8) };
    }
    arr
}

// ---------------------------------------------------------------------
// std:fs
// ---------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_read(path: *const u8) -> *mut u8 {
    let path = unsafe { arg_str(path) };
    match std::fs::read(&path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => unsafe { string_from_str(&text) },
            Err(_) => unsafe {
                throw_message(&format!(
                    "failed to read file '{path}': file is not valid UTF-8"
                ))
            },
        },
        Err(e) => unsafe { throw_io("failed to read file", &path, &e) },
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_write(path: *const u8, data: *const u8) {
    let path = unsafe { arg_str(path) };
    let (p, l) = unsafe { string_bytes(data) };
    let bytes = unsafe { bytes_of(p, l) };
    if let Err(e) = std::fs::write(&path, bytes) {
        unsafe { throw_io("failed to write file", &path, &e) }
    }
}

/// Read raw bytes of `path` as a `uint8[]` (Phase 11, gap B-2).
#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_read_bytes(path: *const u8) -> *mut u8 {
    let path = unsafe { arg_str(path) };
    match std::fs::read(&path) {
        Ok(bytes) => {
            let arr = unsafe { eris_array_new(1, EK_U8) };
            for byte in &bytes {
                unsafe { array_push_fresh(arr, byte) };
            }
            arr
        }
        Err(e) => unsafe { throw_io("failed to read file", &path, &e) },
    }
}

/// Write a `uint8[]` as raw bytes to `path` (Phase 11, gap B-2).
#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_write_bytes(path: *const u8, bytes: *const u8) {
    let path = unsafe { arg_str(path) };
    let len = unsafe { read_u64(bytes, ARR_LEN) } as usize;
    let data = unsafe { read_ptr(bytes, ARR_DATA) };
    let raw: &[u8] = if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data, len) }
    };
    if let Err(e) = std::fs::write(&path, raw) {
        unsafe { throw_io("failed to write file", &path, &e) }
    }
}

/// Canonicalize `path` (resolve symlinks, `.`, `..`, make absolute),
/// returning null when it does not exist or cannot be resolved (gap B-3).
#[no_mangle]
pub unsafe extern "C" fn eris_std_path_canonicalize(path: *const u8) -> *mut u8 {
    let path = unsafe { arg_str(path) };
    match std::fs::canonicalize(&path) {
        Ok(canon) => unsafe { string_from_str(&canon.to_string_lossy()) },
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_append(path: *const u8, data: *const u8) {
    let path = unsafe { arg_str(path) };
    let (p, l) = unsafe { string_bytes(data) };
    let bytes = unsafe { bytes_of(p, l) };
    let result = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, bytes));
    if let Err(e) = result {
        unsafe { throw_io("failed to append to file", &path, &e) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_exists(path: *const u8) -> i64 {
    let path = unsafe { arg_str(path) };
    if std::path::Path::new(&path).exists() {
        1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_mkdir(path: *const u8) {
    let path = unsafe { arg_str(path) };
    if let Err(e) = std::fs::create_dir_all(&path) {
        unsafe { throw_io("failed to create directory", &path, &e) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_readdir(path: *const u8) -> *mut u8 {
    let path = unsafe { arg_str(path) };
    match std::fs::read_dir(&path) {
        Ok(entries) => {
            let mut names: Vec<String> = Vec::new();
            for entry in entries {
                match entry {
                    Ok(entry) => names.push(entry.file_name().to_string_lossy().into_owned()),
                    Err(e) => unsafe { throw_io("failed to read directory", &path, &e) },
                }
            }
            names.sort();
            unsafe { string_array(&names) }
        }
        Err(e) => unsafe { throw_io("failed to read directory", &path, &e) },
    }
}

/// `[size, mtimeMs, kind]` with kind 1 = file, 2 = directory,
/// 3 = other. The std:fs wrapper turns this into a `FileStat` record.
#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_stat(path: *const u8) -> *mut u8 {
    let path = unsafe { arg_str(path) };
    match std::fs::metadata(&path) {
        Ok(meta) => {
            let kind: i64 = if meta.is_file() {
                1
            } else if meta.is_dir() {
                2
            } else {
                3
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
                .unwrap_or(0);
            let size = meta.len().min(i64::MAX as u64) as i64;
            unsafe { i64_array(&[size, mtime_ms, kind]) }
        }
        Err(e) => unsafe { throw_io("failed to stat", &path, &e) },
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_remove(path: *const u8) {
    let path = unsafe { arg_str(path) };
    if let Err(e) = std::fs::remove_file(&path) {
        unsafe { throw_io("failed to remove file", &path, &e) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_rmdir(path: *const u8) {
    let path = unsafe { arg_str(path) };
    if let Err(e) = std::fs::remove_dir_all(&path) {
        unsafe { throw_io("failed to remove directory", &path, &e) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_copy(from: *const u8, to: *const u8) {
    let from = unsafe { arg_str(from) };
    let to = unsafe { arg_str(to) };
    if let Err(e) = std::fs::copy(&from, &to) {
        unsafe { throw_message(&format!("failed to copy file '{from}' to '{to}': {e}")) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_fs_rename(from: *const u8, to: *const u8) {
    let from = unsafe { arg_str(from) };
    let to = unsafe { arg_str(to) };
    if let Err(e) = std::fs::rename(&from, &to) {
        unsafe { throw_message(&format!("failed to rename '{from}' to '{to}': {e}")) }
    }
}

// ---------------------------------------------------------------------
// std:io
// ---------------------------------------------------------------------

/// One line from stdin (without the trailing newline), or null at
/// end of input.
#[no_mangle]
pub unsafe extern "C" fn eris_std_io_read_line() -> *mut u8 {
    let stdin = std::io::stdin();
    let mut line = String::new();
    match stdin.read_line(&mut line) {
        Ok(0) => std::ptr::null_mut(),
        Ok(_) => {
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            unsafe { string_from_str(&line) }
        }
        Err(e) => unsafe { throw_message(&format!("failed to read from stdin: {e}")) },
    }
}

/// All of stdin as one string.
#[no_mangle]
pub unsafe extern "C" fn eris_std_io_read_all() -> *mut u8 {
    use std::io::Read;
    let mut text = String::new();
    match std::io::stdin().read_to_string(&mut text) {
        Ok(_) => unsafe { string_from_str(&text) },
        Err(e) => unsafe { throw_message(&format!("failed to read from stdin: {e}")) },
    }
}

/// Write raw text (no added newline) to stdout (`which` = 0) or
/// stderr (`which` = 1).
#[no_mangle]
pub unsafe extern "C" fn eris_std_io_write(which: i64, text: *const u8) {
    let (p, l) = unsafe { string_bytes(text) };
    let bytes = unsafe { bytes_of(p, l) };
    if which == 1 {
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        let _ = lock.write_all(bytes);
        let _ = lock.flush();
    } else {
        let stderr = std::io::stderr();
        let mut lock = stderr.lock();
        let _ = lock.write_all(bytes);
        let _ = lock.flush();
    }
}

// ---------------------------------------------------------------------
// std:os
// ---------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn eris_std_os_platform() -> *mut u8 {
    let name = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    unsafe { string_from_str(name) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_os_arch() -> *mut u8 {
    let name = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    unsafe { string_from_str(name) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_os_home() -> *mut u8 {
    match std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        Some(value) => unsafe { string_from_str(&value.to_string_lossy()) },
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_os_tmp() -> *mut u8 {
    unsafe { string_from_str(&std::env::temp_dir().to_string_lossy()) }
}

#[no_mangle]
pub extern "C" fn eris_std_os_cpus() -> i64 {
    std::thread::available_parallelism().map(|n| n.get() as i64).unwrap_or(1)
}

// ---------------------------------------------------------------------
// std:process
// ---------------------------------------------------------------------

static PROCESS_ARGS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Called once by the generated `main` before any user code runs:
/// captures the program's command-line arguments (excluding argv[0]).
#[no_mangle]
pub extern "C" fn eris_process_init_args(argc: i32, argv: *const *const u8) {
    let mut args: Vec<String> = Vec::new();
    if !argv.is_null() {
        for i in 1..argc.max(0) as isize {
            let p = unsafe { *argv.offset(i) };
            if !p.is_null() {
                let text = unsafe { std::ffi::CStr::from_ptr(p as *const std::ffi::c_char) };
                args.push(text.to_string_lossy().into_owned());
            }
        }
    }
    let _ = PROCESS_ARGS.set(args);
}

/// The program's arguments (excluding the executable path), as a
/// fresh `string[]` on every call.
#[no_mangle]
pub unsafe extern "C" fn eris_std_process_args() -> *mut u8 {
    let empty: &[String] = &[];
    let args = PROCESS_ARGS.get().map(|v| v.as_slice()).unwrap_or(empty);
    unsafe { string_array(args) }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_process_env(name: *const u8) -> *mut u8 {
    let name = unsafe { arg_str(name) };
    match std::env::var_os(&name) {
        Some(value) => unsafe { string_from_str(&value.to_string_lossy()) },
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_process_cwd() -> *mut u8 {
    match std::env::current_dir() {
        Ok(dir) => unsafe { string_from_str(&dir.to_string_lossy()) },
        Err(e) => unsafe { throw_message(&format!("failed to get the working directory: {e}")) },
    }
}

#[no_mangle]
pub extern "C" fn eris_std_process_exit(code: i64) -> ! {
    std::process::exit(code as i32)
}

#[no_mangle]
pub extern "C" fn eris_std_process_pid() -> i64 {
    std::process::id() as i64
}

unsafe fn read_string_array(arr: *const u8) -> Vec<String> {
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    let data = unsafe { read_ptr(arr, ARR_DATA) } as *const *const u8;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let elem = unsafe { *data.add(i) };
        out.push(unsafe { arg_str(elem) });
    }
    out
}

/// Spawn a child process synchronously (Phase 11, gap B-1).
/// Returns `[status, stdout, stderr]`; throws on spawn failure.
#[no_mangle]
pub unsafe extern "C" fn eris_std_process_spawn_sync(
    program: *const u8,
    argv: *const u8,
    cwd: *const u8,
    env_pairs: *const u8,
    inherit_stdio: u8,
) -> *mut u8 {
    let program = unsafe { arg_str(program) };
    let args = unsafe { read_string_array(argv) };
    let cwd = unsafe { arg_str(cwd) };
    let envs = unsafe { read_string_array(env_pairs) };

    let mut cmd = std::process::Command::new(&program);
    cmd.args(&args);
    if !cwd.is_empty() {
        cmd.current_dir(&cwd);
    }
    for pair in &envs {
        if let Some((k, v)) = pair.split_once('=') {
            cmd.env(k, v);
        }
    }
    if inherit_stdio != 0 {
        match cmd.status() {
            Ok(status) => {
                let code = status.code().unwrap_or(-1);
                unsafe { string_array(&[code.to_string(), String::new(), String::new()]) }
            }
            Err(e) => unsafe {
                throw_message(&format!("failed to spawn process '{program}': {e}"))
            },
        }
    } else {
        match cmd.output() {
            Ok(output) => {
                let code = output.status.code().unwrap_or(-1);
                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                unsafe { string_array(&[code.to_string(), stdout, stderr]) }
            }
            Err(e) => unsafe {
                throw_message(&format!("failed to spawn process '{program}': {e}"))
            },
        }
    }
}

// ---------------------------------------------------------------------
// std:time
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_std_time_now() -> i64 {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    ms.min(i64::MAX as u128) as i64
}

#[no_mangle]
pub extern "C" fn eris_std_time_sleep(ms: i64) {
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
}

/// Civil date from a day count (Howard Hinnant's algorithm):
/// (year, month 1-12, day 1-31).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `[year, month, day, hour, minute, second, millis, weekday]` in
/// UTC for a Unix-milliseconds instant (weekday: 0 = Sunday).
#[no_mangle]
pub unsafe extern "C" fn eris_std_time_parts(ms: i64) -> *mut u8 {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3_600_000;
    let minute = (rem % 3_600_000) / 60_000;
    let second = (rem % 60_000) / 1000;
    let millis = rem % 1000;
    let weekday = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    unsafe {
        i64_array(&[year, month, day, hour, minute, second, millis, weekday])
    }
}

// ---------------------------------------------------------------------
// parseInt / parseFloat (JS semantics: longest valid prefix)
// ---------------------------------------------------------------------

fn parse_int_js(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let (sign, rest) = match t.strip_prefix('-') {
        Some(r) => (-1i128, r),
        None => (1i128, t.strip_prefix('+').unwrap_or(t)),
    };
    let (digits, radix) = match rest
        .strip_prefix("0x")
        .or_else(|| rest.strip_prefix("0X"))
    {
        Some(hex) => (hex, 16u32),
        None => (rest, 10u32),
    };
    let mut value: i128 = 0;
    let mut any = false;
    for ch in digits.chars() {
        match ch.to_digit(radix) {
            Some(d) => {
                value = value
                    .saturating_mul(radix as i128)
                    .saturating_add(d as i128);
                any = true;
            }
            None => break,
        }
    }
    if !any {
        return None;
    }
    Some((sign * value).clamp(i64::MIN as i128, i64::MAX as i128) as i64)
}

fn parse_float_js(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    if t[i..].starts_with("Infinity") {
        return Some(if t.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let mut digits = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits = true;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
    }
    if !digits {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let mut exp_digits = false;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
            exp_digits = true;
        }
        if exp_digits {
            i = j;
        }
    }
    t[..i].parse::<f64>().ok()
}

/// JS `parseInt`: writes the value to `out` and returns 1, or returns
/// 0 when the text has no valid integer prefix.
#[no_mangle]
pub unsafe extern "C" fn eris_parse_int(ptr: *const u8, len: usize, out: *mut i64) -> i64 {
    match parse_int_js(unsafe { str_of(ptr, len) }) {
        Some(value) => {
            unsafe { *out = value };
            1
        }
        None => 0,
    }
}

/// JS `parseFloat`: same contract as `eris_parse_int`.
#[no_mangle]
pub unsafe extern "C" fn eris_parse_float(ptr: *const u8, len: usize, out: *mut f64) -> i64 {
    match parse_float_js(unsafe { str_of(ptr, len) }) {
        Some(value) => {
            unsafe { *out = value };
            1
        }
        None => 0,
    }
}

// ---------------------------------------------------------------------
// Math helpers (the parts of JS `Math` that are not single LLVM
// instructions; codegen calls these for round/sign/max/min/random)
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_math_round(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    let r = (x + 0.5).floor();
    if r == 0.0 && x < 0.0 {
        -0.0
    } else {
        r
    }
}

#[no_mangle]
pub extern "C" fn eris_math_sign(x: f64) -> f64 {
    if x.is_nan() {
        x
    } else if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x // preserves -0
    }
}

#[no_mangle]
pub extern "C" fn eris_math_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == b {
        // JS: Math.max(-0, +0) is +0.
        if a == 0.0 && a.is_sign_negative() && !b.is_sign_negative() {
            return b;
        }
        return a;
    }
    if a > b {
        a
    } else {
        b
    }
}

#[no_mangle]
pub extern "C" fn eris_math_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a == b {
        // JS: Math.min(+0, -0) is -0.
        if a == 0.0 && !a.is_sign_negative() && b.is_sign_negative() {
            return b;
        }
        return a;
    }
    if a < b {
        a
    } else {
        b
    }
}

static RNG_STATE: AtomicU64 = AtomicU64::new(0);

/// JS `Math.random`: a uniform double in [0, 1). xorshift64* seeded
/// once from the clock and the process id — fine for a bootstrap
/// runtime (not cryptographic; std:crypto will own real randomness).
#[no_mangle]
pub extern "C" fn eris_math_random() -> f64 {
    let mut current = RNG_STATE.load(Ordering::Relaxed);
    loop {
        let mut x = if current == 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E37_79B9_7F4A_7C15);
            nanos ^ ((std::process::id() as u64) << 32) ^ 0x2545_F491_4F6C_DD1D
        } else {
            current
        };
        if x == 0 {
            x = 0x9E37_79B9_7F4A_7C15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        match RNG_STATE.compare_exchange_weak(
            current,
            x,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => {
                let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
                return ((v >> 11) as f64) / ((1u64 << 53) as f64);
            }
            Err(actual) => current = actual,
        }
    }
}

// ---------------------------------------------------------------------
// JSON DOM (backs the global `JSON.parse<T>` / `JSON.stringify`)
//
// `eris_json_parse` parses text into a DOM of TAG_JSON nodes (owned
// +1). Generated code walks the DOM with the accessors below and
// converts it into the statically known target type, then releases
// the root. Type mismatches throw through `eris_json_fail`, which
// reports the value's line/column in the original source (kept in a
// thread-local by the parse entry point). `JSON.stringify` is the
// mirror image: generated code builds a DOM with the `eris_json_new_*`
// / `eris_json_push` / `eris_json_set` constructors (containers retain
// their children, like Map/Set insertion) and `eris_json_stringify`
// renders it.
// ---------------------------------------------------------------------

thread_local! {
    static JSON_SOURCE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn json_node(kind: u64, payload: u64, pos: u64) -> *mut u8 {
    let obj = unsafe { alloc_obj(JSON_OBJ_SIZE, TAG_JSON) };
    unsafe { write_u64(obj, JSON_KIND, kind) };
    unsafe { write_u64(obj, JSON_PAYLOAD, payload) };
    unsafe { write_u64(obj, JSON_POS, pos) };
    obj
}

fn json_kind_name(kind: u64) -> &'static str {
    match kind {
        JSON_NULL => "null",
        JSON_BOOL => "boolean",
        JSON_INT | JSON_FLOAT => "number",
        JSON_STRING => "string",
        JSON_ARRAY => "array",
        JSON_OBJECT => "object",
        _ => "value",
    }
}

/// 1-based (line, column) of byte offset `pos` in `source`.
fn json_line_col(source: &[u8], pos: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut col = 1usize;
    for &b in source.iter().take(pos.min(source.len())) {
        if b == b'\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn json_parse_fail(source: &[u8], pos: usize, detail: &str) -> ! {
    let (line, col) = json_line_col(source, pos);
    unsafe { throw_message(&format!("JSON parse error at line {line}, column {col}: {detail}")) }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    /// When false, validate only: no DOM is allocated (a sentinel is
    /// threaded through instead) — used by `eris_json_is_valid`.
    build: bool,
}

impl<'a> JsonParser<'a> {
    fn fail(&self, detail: &str) -> ! {
        json_parse_fail(self.bytes, self.pos, detail)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> *mut u8 {
        self.skip_ws();
        let start = self.pos;
        match self.peek() {
            Some(b'{') => self.object(start),
            Some(b'[') => self.array(start),
            Some(b'"') => {
                let text = self.string();
                if self.build {
                    let obj = unsafe { string_from_str(&text) };
                    json_node(JSON_STRING, obj as u64, start as u64)
                } else {
                    1 as *mut u8
                }
            }
            Some(b't') => {
                self.keyword("true");
                json_node(JSON_BOOL, 1, start as u64)
            }
            Some(b'f') => {
                self.keyword("false");
                json_node(JSON_BOOL, 0, start as u64)
            }
            Some(b'n') => {
                self.keyword("null");
                json_node(JSON_NULL, 0, start as u64)
            }
            Some(b'-' | b'0'..=b'9') => self.number(start),
            Some(_) => self.fail("unexpected character"),
            None => self.fail("unexpected end of input"),
        }
    }

    fn keyword(&mut self, word: &str) {
        if self.bytes[self.pos..].starts_with(word.as_bytes()) {
            self.pos += word.len();
        } else {
            self.fail("invalid literal");
        }
    }

    fn number(&mut self, start: usize) -> *mut u8 {
        // Scan the JSON number grammar, then convert.
        let bytes = self.bytes;
        let mut i = self.pos;
        if bytes.get(i) == Some(&b'-') {
            i += 1;
        }
        match bytes.get(i) {
            Some(b'0') => i += 1,
            Some(b'1'..=b'9') => {
                while matches!(bytes.get(i), Some(b'0'..=b'9')) {
                    i += 1;
                }
            }
            _ => self.fail("invalid number"),
        }
        let mut is_float = false;
        if bytes.get(i) == Some(&b'.') {
            is_float = true;
            i += 1;
            if !matches!(bytes.get(i), Some(b'0'..=b'9')) {
                self.fail("invalid number: digit expected after '.'");
            }
            while matches!(bytes.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            is_float = true;
            i += 1;
            if matches!(bytes.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if !matches!(bytes.get(i), Some(b'0'..=b'9')) {
                self.fail("invalid number: digit expected in exponent");
            }
            while matches!(bytes.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        let text = unsafe { str_of(bytes.as_ptr().add(start), i - start) };
        self.pos = i;
        if !self.build {
            return 1 as *mut u8;
        }
        if !is_float {
            if let Ok(v) = text.parse::<i64>() {
                return json_node(JSON_INT, v as u64, start as u64);
            }
        }
        match text.parse::<f64>() {
            Ok(v) => json_node(JSON_FLOAT, v.to_bits(), start as u64),
            Err(_) => self.fail("invalid number"),
        }
    }

    /// Parse a string literal (the cursor is on the opening quote);
    /// returns the decoded text.
    fn string(&mut self) -> String {
        self.pos += 1; // opening quote
        let mut out = String::new();
        loop {
            match self.peek() {
                None => self.fail("unterminated string"),
                Some(b'"') => {
                    self.pos += 1;
                    return out;
                }
                Some(b'\\') => {
                    self.pos += 1;
                    self.escape(&mut out);
                }
                Some(b) if b < 0x20 => self.fail("unescaped control character in string"),
                Some(_) => {
                    // Copy one UTF-8 encoded character verbatim.
                    let s = unsafe { str_of(self.bytes.as_ptr().add(self.pos), self.bytes.len() - self.pos) };
                    let ch = s.chars().next().unwrap();
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) {
        match self.peek() {
            Some(b'"') => out.push('"'),
            Some(b'\\') => out.push('\\'),
            Some(b'/') => out.push('/'),
            Some(b'b') => out.push('\u{8}'),
            Some(b'f') => out.push('\u{c}'),
            Some(b'n') => out.push('\n'),
            Some(b'r') => out.push('\r'),
            Some(b't') => out.push('\t'),
            Some(b'u') => {
                self.pos += 1;
                let hi = self.hex4();
                if (0xD800..0xDC00).contains(&hi) {
                    // High surrogate: a low surrogate must follow.
                    if self.peek() == Some(b'\\') && self.bytes.get(self.pos + 1) == Some(&b'u') {
                        self.pos += 2;
                        let lo = self.hex4();
                        if !(0xDC00..0xE000).contains(&lo) {
                            self.fail("invalid low surrogate in \\u escape");
                        }
                        let c = 0x1_0000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                        match char::from_u32(c) {
                            Some(ch) => out.push(ch),
                            None => self.fail("invalid unicode escape"),
                        }
                    } else {
                        self.fail("unpaired surrogate in \\u escape");
                    }
                    return;
                }
                if (0xDC00..0xE000).contains(&hi) {
                    self.fail("unpaired surrogate in \\u escape");
                }
                match char::from_u32(hi) {
                    Some(ch) => out.push(ch),
                    None => self.fail("invalid unicode escape"),
                }
                return;
            }
            _ => self.fail("invalid escape sequence"),
        }
        self.pos += 1;
    }

    fn hex4(&mut self) -> u32 {
        let mut value: u32 = 0;
        for _ in 0..4 {
            let digit = match self.peek() {
                Some(b @ b'0'..=b'9') => (b - b'0') as u32,
                Some(b @ b'a'..=b'f') => (b - b'a' + 10) as u32,
                Some(b @ b'A'..=b'F') => (b - b'A' + 10) as u32,
                _ => self.fail("invalid \\u escape"),
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        value
    }

    fn array(&mut self, start: usize) -> *mut u8 {
        self.pos += 1; // '['
        let node = if self.build {
            let arr = unsafe { eris_array_new(8, EK_HEAP) };
            json_node(JSON_ARRAY, arr as u64, start as u64)
        } else {
            1 as *mut u8
        };
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return node;
        }
        loop {
            let child = self.value();
            if self.build {
                let arr = unsafe { read_ptr(node, JSON_PAYLOAD) };
                unsafe { array_push_ptr_fresh(arr, child) };
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return node;
                }
                _ => self.fail("expected ',' or ']' in array"),
            }
        }
    }

    fn object(&mut self, start: usize) -> *mut u8 {
        self.pos += 1; // '{'
        let node = if self.build {
            let map = unsafe { eris_map_new(EK_STRING, 8, EK_HEAP, 8) };
            json_node(JSON_OBJECT, map as u64, start as u64)
        } else {
            1 as *mut u8
        };
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return node;
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                self.fail("expected a string key in object");
            }
            let key = self.string();
            self.skip_ws();
            if self.peek() != Some(b':') {
                self.fail("expected ':' in object");
            }
            self.pos += 1;
            let child = self.value();
            if self.build {
                let map = unsafe { read_ptr(node, JSON_PAYLOAD) };
                let key_obj = unsafe { string_from_str(&key) };
                // `eris_map_set` retains its own references to the
                // key and the value; ours are released after the call.
                unsafe {
                    eris_map_set(
                        map,
                        (&key_obj as *const *mut u8) as *const u8,
                        (&child as *const *mut u8) as *const u8,
                    )
                };
                unsafe { eris_release(key_obj) };
                unsafe { eris_release(child) };
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return node;
                }
                _ => self.fail("expected ',' or '}' in object"),
            }
        }
    }
}

/// Parse JSON text into a DOM root (owned +1). Syntax errors throw
/// a catchable `Error` naming the line and column.
#[no_mangle]
pub unsafe extern "C" fn eris_json_parse(ptr: *const u8, len: usize) -> *mut u8 {
    let source = unsafe { bytes_of(ptr, len) }.to_vec();
    JSON_SOURCE.with(|s| *s.borrow_mut() = source.clone());
    let mut parser = JsonParser { bytes: &source, pos: 0, build: true };
    let root = parser.value();
    parser.skip_ws();
    if parser.pos != source.len() {
        json_parse_fail(&source, parser.pos, "unexpected trailing characters");
    }
    root
}

/// Whether the text is syntactically valid JSON. Uses a separate
/// non-throwing walk (the DOM parser reports errors by throwing,
/// which is a longjmp and cannot be caught in-process).
#[no_mangle]
pub unsafe extern "C" fn eris_json_is_valid(text: *const u8) -> i64 {
    // Native-declaration calling convention: a heap string object,
    // not raw bytes (unlike `eris_json_parse`, which codegen calls
    // with an explicit (ptr, len) pair).
    let (ptr, len) = unsafe { string_bytes(text) };
    json_validate(unsafe { bytes_of(ptr, len) })
}

/// A non-throwing structural validation walk (mirrors the parser's
/// grammar closely enough for a validity answer).
fn json_validate(bytes: &[u8]) -> i64 {
    fn ws(b: &[u8], mut i: usize) -> usize {
        while matches!(b.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            i += 1;
        }
        i
    }
    fn string(b: &[u8], mut i: usize) -> Option<usize> {
        i += 1;
        loop {
            match b.get(i) {
                None => return None,
                Some(b'"') => return Some(i + 1),
                Some(b'\\') => {
                    i += 1;
                    match b.get(i) {
                        Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => i += 1,
                        Some(b'u') => {
                            for k in 1..=4 {
                                match b.get(i + k) {
                                    Some(c) if c.is_ascii_hexdigit() => {}
                                    _ => return None,
                                }
                            }
                            i += 5;
                        }
                        _ => return None,
                    }
                }
                Some(c) if *c < 0x20 => return None,
                Some(_) => i += 1,
            }
        }
    }
    fn number(b: &[u8], mut i: usize) -> Option<usize> {
        if b.get(i) == Some(&b'-') {
            i += 1;
        }
        match b.get(i) {
            Some(b'0') => i += 1,
            Some(b'1'..=b'9') => {
                while matches!(b.get(i), Some(b'0'..=b'9')) {
                    i += 1;
                }
            }
            _ => return None,
        }
        if b.get(i) == Some(&b'.') {
            i += 1;
            if !matches!(b.get(i), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(b.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        if matches!(b.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(b.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if !matches!(b.get(i), Some(b'0'..=b'9')) {
                return None;
            }
            while matches!(b.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        Some(i)
    }
    fn value(b: &[u8], i: usize, depth: usize) -> Option<usize> {
        if depth > 512 {
            return None;
        }
        let i = ws(b, i);
        match b.get(i) {
            Some(b'{') => {
                let mut i = ws(b, i + 1);
                if b.get(i) == Some(&b'}') {
                    return Some(i + 1);
                }
                loop {
                    i = ws(b, i);
                    if b.get(i) != Some(&b'"') {
                        return None;
                    }
                    i = string(b, i)?;
                    i = ws(b, i);
                    if b.get(i) != Some(&b':') {
                        return None;
                    }
                    i = value(b, i + 1, depth + 1)?;
                    i = ws(b, i);
                    match b.get(i) {
                        Some(b',') => i += 1,
                        Some(b'}') => return Some(i + 1),
                        _ => return None,
                    }
                }
            }
            Some(b'[') => {
                let mut i = ws(b, i + 1);
                if b.get(i) == Some(&b']') {
                    return Some(i + 1);
                }
                loop {
                    i = value(b, i, depth + 1)?;
                    i = ws(b, i);
                    match b.get(i) {
                        Some(b',') => i += 1,
                        Some(b']') => return Some(i + 1),
                        _ => return None,
                    }
                }
            }
            Some(b'"') => string(b, i),
            Some(b't') => {
                if b[i..].starts_with(b"true") {
                    Some(i + 4)
                } else {
                    None
                }
            }
            Some(b'f') => {
                if b[i..].starts_with(b"false") {
                    Some(i + 5)
                } else {
                    None
                }
            }
            Some(b'n') => {
                if b[i..].starts_with(b"null") {
                    Some(i + 4)
                } else {
                    None
                }
            }
            Some(b'-' | b'0'..=b'9') => number(b, i),
            _ => None,
        }
    }
    match value(bytes, 0, 0) {
        Some(end) if ws(bytes, end) == bytes.len() => 1,
        _ => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_kind(node: *const u8) -> i64 {
    unsafe { read_u64(node, JSON_KIND) as i64 }
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_as_bool(node: *const u8) -> i64 {
    unsafe { read_u64(node, JSON_PAYLOAD) as i64 }
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_as_int(node: *const u8) -> i64 {
    unsafe { read_u64(node, JSON_PAYLOAD) as i64 }
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_as_float(node: *const u8) -> f64 {
    let kind = unsafe { read_u64(node, JSON_KIND) };
    let payload = unsafe { read_u64(node, JSON_PAYLOAD) };
    if kind == JSON_INT {
        payload as i64 as f64
    } else {
        f64::from_bits(payload)
    }
}

/// The code point of a string node holding exactly one character,
/// or -1 when it does not.
#[no_mangle]
pub unsafe extern "C" fn eris_json_as_char(node: *const u8) -> i64 {
    let s = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let (p, l) = unsafe { string_bytes(s) };
    let text = unsafe { str_of(p, l) };
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => ch as i64,
        _ => -1,
    }
}

/// The node's string value (retained +1 for the caller).
#[no_mangle]
pub unsafe extern "C" fn eris_json_as_string(node: *const u8) -> *mut u8 {
    let s = unsafe { read_ptr(node, JSON_PAYLOAD) };
    unsafe { eris_retain(s) };
    s
}

/// Element count of an array node, entry count of an object node.
#[no_mangle]
pub unsafe extern "C" fn eris_json_len(node: *const u8) -> i64 {
    let kind = unsafe { read_u64(node, JSON_KIND) };
    let payload = unsafe { read_ptr(node, JSON_PAYLOAD) };
    match kind {
        JSON_ARRAY => unsafe { read_u64(payload, ARR_LEN) as i64 },
        JSON_OBJECT => unsafe { read_u64(payload, MAP_LEN) as i64 },
        _ => 0,
    }
}

/// The child node at `index` in an array node (retained +1).
#[no_mangle]
pub unsafe extern "C" fn eris_json_at(node: *const u8, index: i64) -> *mut u8 {
    let arr = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    let child = unsafe { read_ptr(data, (index as usize) * 8) };
    unsafe { eris_retain(child) };
    child
}

/// The child node stored under `key` in an object node (retained
/// +1), or null when the key is absent.
#[no_mangle]
pub unsafe extern "C" fn eris_json_get(node: *const u8, key_ptr: *const u8, key_len: usize) -> *mut u8 {
    let map = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let key_obj = unsafe { string_from_bytes(bytes_of(key_ptr, key_len)) };
    let slot = (&key_obj as *const *mut u8) as *const u8;
    let found = unsafe { map_find(map, slot) };
    let result = if found < 0 {
        std::ptr::null_mut()
    } else {
        let entry = unsafe { map_entry_ptr(map, found as usize) };
        let child = unsafe { read_ptr(entry, map_value_offset(map)) };
        unsafe { eris_retain(child) };
        child
    };
    unsafe { eris_release(key_obj) };
    result
}

/// The key of entry `index` in an object node (retained +1), in
/// insertion order.
#[no_mangle]
pub unsafe extern "C" fn eris_json_key_at(node: *const u8, index: i64) -> *mut u8 {
    let map = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let mut key_out: u64 = 0;
    let found = unsafe {
        eris_map_entry_at(map, index as u64, (&mut key_out as *mut u64) as *mut u8, std::ptr::null_mut())
    };
    if found == 0 {
        return std::ptr::null_mut();
    }
    key_out as *mut u8 // entry_at already retained it for us
}

/// The value of entry `index` in an object node (retained +1), in
/// insertion order.
#[no_mangle]
pub unsafe extern "C" fn eris_json_value_at(node: *const u8, index: i64) -> *mut u8 {
    let map = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let mut key_out: u64 = 0;
    let mut val_out: u64 = 0;
    let found = unsafe {
        eris_map_entry_at(
            map,
            index as u64,
            (&mut key_out as *mut u64) as *mut u8,
            (&mut val_out as *mut u64) as *mut u8,
        )
    };
    if found == 0 {
        return std::ptr::null_mut();
    }
    // The key half of the entry was retained for us too; only the
    // value is wanted here.
    unsafe { eris_release(key_out as *mut u8) };
    val_out as *mut u8
}

/// Throw a type-mismatch `Error` for `node`, locating it in the
/// source the current DOM was parsed from. Never returns.
#[no_mangle]
pub unsafe extern "C" fn eris_json_fail(node: *const u8, expected_ptr: *const u8, expected_len: usize) -> ! {
    let expected = unsafe { str_of(expected_ptr, expected_len) };
    let kind = unsafe { read_u64(node, JSON_KIND) };
    let pos = unsafe { read_u64(node, JSON_POS) } as usize;
    let (line, col) = JSON_SOURCE.with(|s| json_line_col(&s.borrow(), pos));
    unsafe {
        throw_message(&format!(
            "JSON type mismatch at line {line}, column {col}: expected {expected}, found {}",
            json_kind_name(kind)
        ))
    }
}

/// Throw for a required object field that is absent. Never returns.
#[no_mangle]
pub unsafe extern "C" fn eris_json_missing(node: *const u8, field_ptr: *const u8, field_len: usize) -> ! {
    let field = unsafe { str_of(field_ptr, field_len) };
    let pos = unsafe { read_u64(node, JSON_POS) } as usize;
    let (line, col) = JSON_SOURCE.with(|s| json_line_col(&s.borrow(), pos));
    unsafe {
        throw_message(&format!(
            "JSON object at line {line}, column {col} is missing required field '{field}'"
        ))
    }
}

// -- DOM construction (for JSON.stringify) ---------------------------

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_null() -> *mut u8 {
    json_node(JSON_NULL, 0, 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_bool(value: i64) -> *mut u8 {
    json_node(JSON_BOOL, if value != 0 { 1 } else { 0 }, 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_int(value: i64) -> *mut u8 {
    json_node(JSON_INT, value as u64, 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_float(value: f64) -> *mut u8 {
    json_node(JSON_FLOAT, value.to_bits(), 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_string(ptr: *const u8, len: usize) -> *mut u8 {
    let obj = unsafe { string_from_bytes(bytes_of(ptr, len)) };
    json_node(JSON_STRING, obj as u64, 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_array() -> *mut u8 {
    let arr = unsafe { eris_array_new(8, EK_HEAP) };
    json_node(JSON_ARRAY, arr as u64, 0)
}

#[no_mangle]
pub unsafe extern "C" fn eris_json_new_object() -> *mut u8 {
    let map = unsafe { eris_map_new(EK_STRING, 8, EK_HEAP, 8) };
    json_node(JSON_OBJECT, map as u64, 0)
}

/// Append `child` to an array node; the array retains the child
/// (the caller keeps and releases its own reference).
#[no_mangle]
pub unsafe extern "C" fn eris_json_push(node: *mut u8, child: *mut u8) {
    let arr = unsafe { read_ptr(node, JSON_PAYLOAD) };
    unsafe { eris_retain(child) };
    unsafe { array_push_ptr_fresh(arr, child) };
}

/// Store `child` under a key in an object node; the object retains
/// the child (the caller keeps and releases its own reference).
#[no_mangle]
pub unsafe extern "C" fn eris_json_set(node: *mut u8, key_ptr: *const u8, key_len: usize, child: *mut u8) {
    let map = unsafe { read_ptr(node, JSON_PAYLOAD) };
    let key_obj = unsafe { string_from_bytes(bytes_of(key_ptr, key_len)) };
    unsafe {
        eris_map_set(
            map,
            (&key_obj as *const *mut u8) as *const u8,
            (&child as *const *mut u8) as *const u8,
        )
    };
    unsafe { eris_release(key_obj) };
}

fn json_write(node: *const u8, out: &mut String) {
    let kind = unsafe { read_u64(node, JSON_KIND) };
    let payload = unsafe { read_u64(node, JSON_PAYLOAD) };
    match kind {
        JSON_NULL => out.push_str("null"),
        JSON_BOOL => out.push_str(if payload != 0 { "true" } else { "false" }),
        JSON_INT => out.push_str(&(payload as i64).to_string()),
        JSON_FLOAT => {
            let v = f64::from_bits(payload);
            if v.is_finite() {
                out.push_str(&format_f64(v));
            } else {
                out.push_str("null"); // JS stringifies NaN/Infinity as null
            }
        }
        JSON_STRING => {
            let (p, l) = unsafe { string_bytes(payload as *const u8) };
            let text = unsafe { str_of(p, l) };
            json_write_escaped(text, out);
        }
        JSON_ARRAY => {
            let arr = payload as *const u8;
            let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
            let data = unsafe { read_ptr(arr, ARR_DATA) };
            out.push('[');
            for i in 0..len {
                if i > 0 {
                    out.push(',');
                }
                let child = unsafe { read_ptr(data, i * 8) };
                json_write(child, out);
            }
            out.push(']');
        }
        JSON_OBJECT => {
            let map = payload as *const u8;
            let len = unsafe { read_u64(map, MAP_LEN) } as usize;
            out.push('{');
            for i in 0..len {
                if i > 0 {
                    out.push(',');
                }
                let mut key_out: u64 = 0;
                let mut val_out: u64 = 0;
                let found = unsafe {
                    eris_map_entry_at(
                        map as *mut u8,
                        i as u64,
                        (&mut key_out as *mut u64) as *mut u8,
                        (&mut val_out as *mut u64) as *mut u8,
                    )
                };
                if found == 0 {
                    break;
                }
                let (p, l) = unsafe { string_bytes(key_out as *const u8) };
                let key = unsafe { str_of(p, l) };
                json_write_escaped(key, out);
                out.push(':');
                json_write(val_out as *const u8, out);
                unsafe { eris_release(key_out as *mut u8) };
                unsafe { eris_release(val_out as *mut u8) };
            }
            out.push('}');
        }
        _ => out.push_str("null"),
    }
}

fn json_write_escaped(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Render a DOM tree as JSON text (owned +1 string).
#[no_mangle]
pub unsafe extern "C" fn eris_json_stringify(node: *const u8) -> *mut u8 {
    let mut out = String::new();
    json_write(node, &mut out);
    unsafe { string_from_str(&out) }
}

// ---------------------------------------------------------------------
// std:regex (backed by the `regex` crate; JS-flavoured surface)
// ---------------------------------------------------------------------

fn compile_regex(pattern: &str) -> regex::Regex {
    match regex::Regex::new(pattern) {
        Ok(re) => re,
        Err(e) => unsafe {
            throw_message(&format!("invalid regular expression '{pattern}': {e}"))
        },
    }
}

#[no_mangle]
pub unsafe extern "C" fn eris_std_regex_test(pattern: *const u8, text: *const u8) -> i64 {
    let pattern = unsafe { arg_str(pattern) };
    let text = unsafe { arg_str(text) };
    let re = compile_regex(&pattern);
    if re.is_match(&text) {
        1
    } else {
        0
    }
}

/// The first match's text (owned +1), or null when there is no match.
#[no_mangle]
pub unsafe extern "C" fn eris_std_regex_match(pattern: *const u8, text: *const u8) -> *mut u8 {
    let pattern = unsafe { arg_str(pattern) };
    let text = unsafe { arg_str(text) };
    let re = compile_regex(&pattern);
    match re.find(&text) {
        Some(m) => unsafe { string_from_str(m.as_str()) },
        None => std::ptr::null_mut(),
    }
}

/// Capture groups of the first match as `(string?)[]`: element 0 is
/// the whole match, then one element per group (null for a group
/// that did not participate). An empty array when there is no match
/// at all (the std declaration types the result as a plain array).
#[no_mangle]
pub unsafe extern "C" fn eris_std_regex_captures(pattern: *const u8, text: *const u8) -> *mut u8 {
    let pattern = unsafe { arg_str(pattern) };
    let text = unsafe { arg_str(text) };
    let re = compile_regex(&pattern);
    match re.captures(&text) {
        None => unsafe { eris_array_new(16, EK_STRING + EK_NULLABLE) },
        Some(caps) => {
            let arr = unsafe { eris_array_new(16, EK_STRING + EK_NULLABLE) };
            for i in 0..caps.len() {
                let mut slot = [0u8; 16];
                if let Some(m) = caps.get(i) {
                    let obj = unsafe { string_from_str(m.as_str()) };
                    slot[0] = 1;
                    slot[8..16].copy_from_slice(&(obj as u64).to_le_bytes());
                }
                unsafe { array_push_fresh(arr, slot.as_ptr()) };
            }
            arr
        }
    }
}

/// Replace every match (JS `replaceAll` with a regex): `$1`, `$name`
/// and `$$` in the replacement expand as in JS.
#[no_mangle]
pub unsafe extern "C" fn eris_std_regex_replace(
    pattern: *const u8,
    text: *const u8,
    replacement: *const u8,
) -> *mut u8 {
    let pattern = unsafe { arg_str(pattern) };
    let text = unsafe { arg_str(text) };
    let replacement = unsafe { arg_str(replacement) };
    let re = compile_regex(&pattern);
    let out = re.replace_all(&text, replacement.as_str());
    unsafe { string_from_str(&out) }
}

/// Split on every match of the pattern.
#[no_mangle]
pub unsafe extern "C" fn eris_std_regex_split(pattern: *const u8, text: *const u8) -> *mut u8 {
    let pattern = unsafe { arg_str(pattern) };
    let text = unsafe { arg_str(text) };
    let re = compile_regex(&pattern);
    let parts: Vec<String> = re.split(&text).map(|s| s.to_string()).collect();
    unsafe { string_array(&parts) }
}

// ---------------------------------------------------------------------
// std:encoding (Phase 11, gap A-1): UTF-8 byte codec behind the
// JS-shaped TextEncoder / TextDecoder classes.
// ---------------------------------------------------------------------

/// The UTF-8 bytes of a string, as a new `uint8[]` (owned +1).
#[no_mangle]
pub unsafe extern "C" fn eris_std_encoding_encode(text: *const u8) -> *mut u8 {
    let (ptr, len) = unsafe { string_bytes(text) };
    let bytes = unsafe { bytes_of(ptr, len) };
    let arr = unsafe { eris_array_new(1, EK_U8) };
    for byte in bytes {
        unsafe { array_push_fresh(arr, byte) };
    }
    arr
}

/// A new string decoded from a `uint8[]` (Phase 11, gap A-1). The
/// input is validated as UTF-8: invalid input throws a catchable
/// `Error` naming the first invalid byte index (the JS
/// `TextDecoder` `{ fatal: true }` behavior; this decoder is always
/// fatal — see std/encoding.ers).
#[no_mangle]
pub unsafe extern "C" fn eris_std_encoding_decode(bytes: *const u8) -> *mut u8 {
    let len = unsafe { read_u64(bytes, ARR_LEN) } as usize;
    let data = unsafe { read_ptr(bytes, ARR_DATA) };
    let raw: &[u8] = if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(data, len) }
    };
    match std::str::from_utf8(raw) {
        Ok(text) => unsafe { string_from_str(text) },
        Err(e) => unsafe {
            throw_message(&format!(
                "TextDecoder.decode: input is not valid UTF-8 (first invalid byte at index {})",
                e.valid_up_to()
            ))
        },
    }
}

// =====================================================================
// Phase 8: scheduler, task frames, promises, channels
// =====================================================================
//
// A *task* is one invocation of an async function (or the module
// top level). Generated code provides two functions per async body:
// a create function (packs arguments into a frame, posts it) and a
// poll function `fn(frame)` — the state machine. The frame layout
// (offsets shared with the code generator):
//
//   0: poll function pointer
//   8: the task's promise object
//  16: state (u32) — which block the dispatcher resumes at
//  20: frame refcount (u32, atomic; shares the u64 at offset 16)
//  24: environment pointer (closure object / `this` / null)
//  32: total frame size in bytes (u64)
//  40: frame locals, 16 bytes per value leaf
//
// The scheduler is a shared queue plus a condition variable. Worker
// threads (one per available core) and the main thread (inside
// `eris_sched_drive`) pop and run tasks; idle threads block on the
// condition variable — nothing busy-spins. A task is *live* from
// frame creation until its poll function completes it
// (`eris_task_finish`); `eris_sched_drive` returns when the queue is
// empty, nothing is running, and no task is live. If tasks remain
// live but nothing can run, they are suspended on promises/channels
// that will never settle: drive reports a deadlock and returns 2.

/// A scheduler callback: a poll function, the resume trampoline, or
/// a promise-combinator step.
type TaskCb = unsafe extern "C" fn(*mut u8);

const FRAME_POLL: usize = 0;
const FRAME_PROMISE: usize = 8;
const FRAME_STATE: usize = 16;
const FRAME_ENV: usize = 24;
const FRAME_SIZE_OFF: usize = 32;
pub const FRAME_LOCALS: usize = 40;

struct SchedState {
    queue: VecDeque<(TaskCb, *mut u8)>,
    running: usize,
    live: usize,
    started: bool,
}

// The queue holds raw task contexts by design (the scheduler moves
// frames between threads under the state mutex).
unsafe impl Send for SchedState {}

static SCHED: OnceLock<(Mutex<SchedState>, Condvar)> = OnceLock::new();



fn sched() -> &'static (Mutex<SchedState>, Condvar) {
    SCHED.get_or_init(|| {
        (
            Mutex::new(SchedState {
                queue: VecDeque::new(),
                running: 0,
                live: 0,
                started: false,
            }),
            Condvar::new(),
        )
    })
}

/// Start the worker threads on first use. From here on the program
/// is multithreaded (the cycle collector's periodic pass stops).
fn sched_ensure() {
    let (mu, _) = sched();
    let mut state = mu.lock().unwrap();
    if state.started {
        return;
    }
    state.started = true;
    MULTITHREADED.store(true, Ordering::Relaxed);
    registry_go_multithreaded();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    for _ in 0..workers {
        std::thread::spawn(worker_loop);
    }
}

fn worker_loop() {
    let (mu, cond) = sched();
    loop {
        let (cb, ctx) = {
            let mut state = mu.lock().unwrap();
            loop {
                if let Some(task) = state.queue.pop_front() {
                    state.running += 1;
                    break task;
                }
                state = cond.wait(state).unwrap();
            }
        };
        unsafe { cb(ctx) };
        let mut state = mu.lock().unwrap();
        state.running -= 1;
        drop(state);
        cond.notify_all();
    }
}

/// Enqueue a callback. Used for task posting and for promise
/// continuations (a settled promise posts its waiters here).
#[no_mangle]
pub extern "C" fn eris_sched_post(cb: TaskCb, ctx: *mut u8) {
    sched_ensure();
    let (mu, cond) = sched();
    {
        let mut state = mu.lock().unwrap();
        state.queue.push_back((cb, ctx));
    }
    cond.notify_all();
}

/// Drive the scheduler from the main thread until every task has
/// completed. Returns 0 on success, 2 when the remaining live tasks
/// can never run again (deadlock).
#[no_mangle]
pub extern "C" fn eris_sched_drive() -> i32 {
    sched_ensure();
    let (mu, cond) = sched();
    let mut state = mu.lock().unwrap();
    loop {
        if let Some((cb, ctx)) = state.queue.pop_front() {
            state.running += 1;
            drop(state);
            unsafe { cb(ctx) };
            state = mu.lock().unwrap();
            state.running -= 1;
            cond.notify_all();
            continue;
        }
        if state.running == 0 {
            if state.live == 0 {
                return 0;
            }
            eprintln!(
                "eris: deadlock: {} task(s) suspended on promises/channels that will never settle",
                state.live
            );
            return 2;
        }
        state = cond.wait(state).unwrap();
    }
}

// ---------------------------------------------------------------------
// Task frames
// ---------------------------------------------------------------------

/// Allocate a zeroed task frame of `size` bytes for poll function
/// `poll`, create its promise, and count the task live. The frame
/// owns one reference to the promise; the caller (the generated
/// create function) retains the promise again for its return value.
#[no_mangle]
pub unsafe extern "C" fn eris_task_frame_new(poll: TaskCb, size: u64) -> *mut u8 {
    sched_ensure();
    let size = (size as usize).max(FRAME_LOCALS);
    let frame = unsafe { std::alloc::alloc(layout(size)) };
    if frame.is_null() {
        std::process::abort();
    }
    unsafe { std::ptr::write_bytes(frame, 0, size) };
    unsafe { write_ptr(frame, FRAME_POLL, poll as *mut u8) };
    let promise = unsafe { eris_promise_new() };
    unsafe { write_ptr(frame, FRAME_PROMISE, promise) };
    // The u64 at offset 16 packs state (low half) and the frame
    // refcount (high half): state 0, refcount 1.
    unsafe { write_u64(frame, FRAME_STATE, 1 << 32) };
    unsafe { write_u64(frame, FRAME_SIZE_OFF, size as u64) };
    let (mu, _) = sched();
    mu.lock().unwrap().live += 1;
    frame
}

/// The promise belonging to a task frame (borrowed).
#[no_mangle]
pub unsafe extern "C" fn eris_task_frame_promise(frame: *mut u8) -> *mut u8 {
    unsafe { read_ptr(frame, FRAME_PROMISE) }
}

unsafe fn frame_retain(frame: *mut u8) {
    let word = unsafe { &*AtomicU64::from_ptr(frame.add(FRAME_STATE) as *mut u64) };
    // The refcount shares its u64 with the state field; only the
    // high half (the refcount) is touched.
    word.fetch_add(1 << 32, Ordering::AcqRel);
}

unsafe fn frame_release(frame: *mut u8) {
    let word = unsafe { &*AtomicU64::from_ptr(frame.add(FRAME_STATE) as *mut u64) };
    let prev = word.fetch_sub(1 << 32, Ordering::AcqRel);
    if prev >> 32 == 1 {
        // The task has completed (its poll epilogue released the
        // frame's contents) or was abandoned: free the raw storage.
        let size = unsafe { read_u64(frame, FRAME_SIZE_OFF) } as usize;
        unsafe { std::alloc::dealloc(frame, layout(size.max(FRAME_LOCALS))) };
    }
}

/// Post a task frame for (re-)execution: the queue takes a frame
/// reference, released after the poll invocation returns.
#[no_mangle]
pub unsafe extern "C" fn eris_task_post(frame: *mut u8) {
    unsafe { frame_retain(frame) };
    eris_sched_post(task_trampoline, frame);
}

/// Take a frame reference (used for the promise-waiter registration
/// at a suspension point: the waiter holds the frame alive until
/// the promise settles and the resume trampoline runs).
#[no_mangle]
pub unsafe extern "C" fn eris_task_frame_retain(frame: *mut u8) {
    unsafe { frame_retain(frame) };
}

/// Drop a frame reference; the frame storage is freed when the
/// last reference goes away.
#[no_mangle]
pub unsafe extern "C" fn eris_task_frame_release(frame: *mut u8) {
    unsafe { frame_release(frame) };
}

unsafe extern "C" fn task_trampoline(frame: *mut u8) {
    let poll = unsafe { read_ptr(frame, FRAME_POLL) };
    let poll: TaskCb = unsafe { std::mem::transmute(poll) };
    unsafe { poll(frame) };
    unsafe { frame_release(frame) };
}

/// Mark a task complete (called by the poll epilogue after the
/// promise was resolved/rejected): release the frame's promise
/// reference and un-count the task.
#[no_mangle]
pub unsafe extern "C" fn eris_task_finish(frame: *mut u8) {
    let promise = unsafe { read_ptr(frame, FRAME_PROMISE) };
    unsafe { eris_release(promise) };
    let (mu, cond) = sched();
    {
        let mut state = mu.lock().unwrap();
        state.live -= 1;
    }
    cond.notify_all();
}

// ---------------------------------------------------------------------
// Promises
// ---------------------------------------------------------------------
//
// A promise is a heap object (tag 11) whose payload lives in a
// Rust-side box: state (pending/fulfilled/rejected), two u64 value
// slots, and a release mask (bit i set = slot i holds a heap
// reference the promise owns). The code generator marshals values
// to/from the slots by the static type: scalars are stored as their
// bits, heap values as pointers, wider shapes are boxed by the
// generator into a struct object whose pointer occupies slot 0.

const PROMISE_INNER: usize = 48;
const PROMISE_OBJ_SIZE: usize = 56;

const PROMISE_PENDING: u8 = 0;
const PROMISE_FULFILLED: u8 = 1;
const PROMISE_REJECTED: u8 = 2;

struct PromiseInner {
    state: u8,
    payload: [u64; 2],
    mask: u64,
    waiters: Vec<(TaskCb, *mut u8)>,
}

struct PromiseBox {
    mu: Mutex<PromiseInner>,
}

unsafe fn promise_box(obj: *mut u8) -> *mut PromiseBox {
    unsafe { read_ptr(obj, PROMISE_INNER) as *mut PromiseBox }
}

/// Create a pending promise (one owned reference).
#[no_mangle]
pub unsafe extern "C" fn eris_promise_new() -> *mut u8 {
    let obj = unsafe { alloc_obj(PROMISE_OBJ_SIZE, TAG_PROMISE) };
    let inner = Box::new(PromiseBox {
        mu: Mutex::new(PromiseInner {
            state: PROMISE_PENDING,
            payload: [0, 0],
            mask: 0,
            waiters: Vec::new(),
        }),
    });
    unsafe { write_ptr(obj, PROMISE_INNER, Box::into_raw(inner) as *mut u8) };
    // Promises routinely cross threads from birth (a task's promise
    // is read by its awaiter): mark shared immediately.
    unsafe { eris_mark_shared(obj) };
    obj
}

/// Settle a promise. On fulfillment/rejection the payload references
/// transfer to the promise. Settling twice is ignored (the incoming
/// payload references are released defensively).
unsafe fn promise_settle(obj: *mut u8, state: u8, s0: u64, s1: u64, mask: u64) {
    let waiters = {
        let boxed = unsafe { &*promise_box(obj) };
        let mut inner = boxed.mu.lock().unwrap();
        if inner.state != PROMISE_PENDING {
            drop(inner);
            unsafe { release_payload_slots([s0, s1], mask) };
            return;
        }
        inner.state = state;
        inner.payload = [s0, s1];
        inner.mask = mask;
        std::mem::take(&mut inner.waiters)
    };
    for (cb, ctx) in waiters {
        eris_sched_post(cb, ctx);
    }
}

unsafe fn release_payload_slots(payload: [u64; 2], mask: u64) {
    for i in 0..2 {
        if mask >> i & 1 != 0 {
            let ptr = payload[i] as *mut u8;
            if !ptr.is_null() {
                unsafe { eris_release(ptr) };
            }
        }
    }
}

/// Resolve a promise with a value (payload slots + release mask,
/// marshaled by the code generator).
#[no_mangle]
pub unsafe extern "C" fn eris_promise_resolve(obj: *mut u8, s0: u64, s1: u64, mask: u64) {
    unsafe { promise_settle(obj, PROMISE_FULFILLED, s0, s1, mask) };
}

/// Reject a promise with an Error object (ownership transfers).
#[no_mangle]
pub unsafe extern "C" fn eris_promise_reject(obj: *mut u8, err: *mut u8) {
    unsafe { promise_settle(obj, PROMISE_REJECTED, err as u64, 0, 1) };
}

/// Read a promise's state (0 pending, 1 fulfilled, 2 rejected) and
/// copy its payload to `out` (three u64s: slot 0, slot 1, release
/// mask). The payload references stay owned by the promise; the
/// caller retains what it keeps.
#[no_mangle]
pub unsafe extern "C" fn eris_promise_poll(obj: *mut u8, out: *mut u64) -> u32 {
    let boxed = unsafe { &*promise_box(obj) };
    let inner = boxed.mu.lock().unwrap();
    unsafe {
        *out = inner.payload[0];
        *out.add(1) = inner.payload[1];
        *out.add(2) = inner.mask;
    }
    inner.state as u32
}

/// Register `cb(ctx)` to run (on the scheduler) when the promise
/// settles; posts immediately when it already has. For task frames
/// the caller passes the resume trampoline and retains the frame
/// reference the queue will release after the run.
#[no_mangle]
pub unsafe extern "C" fn eris_promise_on_settle(obj: *mut u8, cb: TaskCb, ctx: *mut u8) {
    let post_now = {
        let boxed = unsafe { &*promise_box(obj) };
        let mut inner = boxed.mu.lock().unwrap();
        if inner.state == PROMISE_PENDING {
            inner.waiters.push((cb, ctx));
            false
        } else {
            true
        }
    };
    if post_now {
        eris_sched_post(cb, ctx);
    }
}

unsafe fn promise_free(obj: *mut u8, release_children: bool) {
    let boxed = unsafe { Box::from_raw(promise_box(obj)) };
    let inner = boxed.mu.lock().unwrap();
    if release_children && inner.state != PROMISE_PENDING {
        unsafe { release_payload_slots(inner.payload, inner.mask) };
    }
    // Any waiters still registered are abandoned with the promise:
    // their contexts (task frames / combinator states) leak by
    // design (see the crate docs); the Vec itself is dropped.
    drop(inner);
    drop(boxed);
    unsafe { std::alloc::dealloc(obj, layout(PROMISE_OBJ_SIZE)) };
}

// ---------------------------------------------------------------------
// Promise combinators (Promise.all / Promise.race)
// ---------------------------------------------------------------------

struct AllState {
    mu: Mutex<AllData>,
    rc: AtomicUsize,
}

struct AllData {
    remaining: usize,
    done: bool,
    results: *mut u8,
    out: *mut u8,
    race: bool,
}

struct AllWaiter {
    state: *mut AllState,
    promise: *mut u8,
    index: usize,
}

/// `Promise.all` (race = 0) / `Promise.race` (race = 1) over an
/// array of promises. For `all`, the result is an array of the
/// inputs' payloads in order (elements described by esize/ekind);
/// for `race`, the result is the first settled input's payload.
#[no_mangle]
pub unsafe extern "C" fn eris_promise_all(
    arr: *mut u8,
    esize: u64,
    ekind: u64,
    race: u8,
) -> *mut u8 {
    let out = unsafe { eris_promise_new() };
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    let results = unsafe { eris_array_new(esize, ekind) };
    if len == 0 {
        unsafe { eris_promise_resolve(out, results as u64, 0, 1) };
        return out;
    }
    // Pre-size the results array so steps can store by index.
    let zeros = vec![0u8; esize as usize];
    for _ in 0..len {
        unsafe { array_push_fresh(results, zeros.as_ptr()) };
    }
    if race != 0 {
        // JS reaction ordering: an input that is already settled
        // when the race attaches settles the race ahead of every
        // still-pending input — its reaction is queued first.
        // Subscribing first would break that: the settled input's
        // callback and a concurrently completing task's callback
        // are both posted to the scheduler, and either can run
        // first on another worker, so `race([Promise.resolve(x),
        // task])` was observably non-deterministic (rare while
        // calls were slow, frequent once they got cheap). Poll in
        // argument order and take the first settled input
        // synchronously, with the same payload handling `all_step`
        // uses.
        let data = unsafe { read_ptr(arr, ARR_DATA) };
        for i in 0..len {
            let promise = unsafe { read_ptr(data, i * 8) };
            let mut slots = [0u64; 3];
            let status = unsafe { eris_promise_poll(promise, slots.as_mut_ptr()) };
            if status != PROMISE_PENDING as u32 {
                if status == PROMISE_REJECTED as u32 {
                    let err = slots[0] as *mut u8;
                    unsafe { eris_retain(err) };
                    unsafe { eris_promise_reject(out, err) };
                } else {
                    for j in 0..2 {
                        if slots[2] >> j & 1 != 0 {
                            let ptr = slots[j] as *mut u8;
                            if !ptr.is_null() {
                                unsafe { eris_retain(ptr) };
                            }
                        }
                    }
                    unsafe { eris_promise_resolve(out, slots[0], slots[1], slots[2]) };
                }
                unsafe { eris_release(results) };
                return out;
            }
        }
    }
    unsafe { eris_retain(out) };
    let state = Box::into_raw(Box::new(AllState {
        mu: Mutex::new(AllData {
            remaining: len,
            done: false,
            results,
            out,
            race: race != 0,
        }),
        rc: AtomicUsize::new(len),
    }));
    let data = unsafe { read_ptr(arr, ARR_DATA) };
    for i in 0..len {
        let promise = unsafe { read_ptr(data, i * 8) };
        let waiter = Box::into_raw(Box::new(AllWaiter { state, promise, index: i }));
        unsafe { eris_promise_on_settle(promise, all_step, waiter as *mut u8) };
    }
    out
}

unsafe extern "C" fn all_step(ctx: *mut u8) {
    let waiter = unsafe { Box::from_raw(ctx as *mut AllWaiter) };
    let state = unsafe { &*waiter.state };
    let mut slots = [0u64; 3];
    let status = unsafe { eris_promise_poll(waiter.promise, slots.as_mut_ptr()) };
    {
        let mut data = state.mu.lock().unwrap();
        if !data.done {
            if data.race {
                data.done = true;
                if status == PROMISE_REJECTED as u32 {
                    let err = slots[0] as *mut u8;
                    unsafe { eris_retain(err) };
                    unsafe { eris_promise_reject(data.out, err) };
                } else {
                    // The winner's payload is forwarded verbatim
                    // (slots + mask, boxed or not — the race
                    // promise's type is the inputs' type).
                    for i in 0..2 {
                        if slots[2] >> i & 1 != 0 {
                            let ptr = slots[i] as *mut u8;
                            if !ptr.is_null() {
                                unsafe { eris_retain(ptr) };
                            }
                        }
                    }
                    unsafe { eris_promise_resolve(data.out, slots[0], slots[1], slots[2]) };
                }
            } else if status == PROMISE_REJECTED as u32 {
                data.done = true;
                let err = slots[0] as *mut u8;
                unsafe { eris_retain(err) };
                unsafe { eris_promise_reject(data.out, err) };
            } else {
                // Store the payload into results[index], converting
                // from the payload layout (slots) to the array
                // element layout. The code generator only routes
                // direct (unboxed, <= 2 slot) payloads here.
                let results = data.results;
                let esize = unsafe { read_u64(results, ARR_ESIZE) } as usize;
                let ekind = unsafe { read_u64(results, ARR_EKIND) };
                let buf = unsafe { read_ptr(results, ARR_DATA) };
                let elem = unsafe { buf.add(waiter.index * esize) };
                if ekind & EK_NULLABLE != 0 {
                    if kind_is_heap(ekind) {
                        // Nullable heap payload: one slot, the
                        // pointer (null = absent).
                        let ptr = slots[0] as *mut u8;
                        unsafe { *elem = (!ptr.is_null()) as u8 };
                        if !ptr.is_null() {
                            unsafe { eris_retain(ptr) };
                            unsafe { write_ptr(elem, 8, ptr) };
                        }
                    } else {
                        // Nullable scalar payload: flag slot, then
                        // the value slot.
                        unsafe { *elem = slots[0] as u8 };
                        if slots[0] != 0 {
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    slots.as_ptr().add(1) as *const u8,
                                    elem.add(8),
                                    (esize - 8).min(8),
                                )
                            };
                        }
                    }
                } else if kind_is_heap(ekind) {
                    let ptr = slots[0] as *mut u8;
                    unsafe { eris_retain(ptr) };
                    unsafe { write_ptr(elem, 0, ptr) };
                } else {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            slots.as_ptr() as *const u8,
                            elem,
                            esize.min(16),
                        )
                    };
                }
                data.remaining -= 1;
                if data.remaining == 0 {
                    data.done = true;
                    let results = data.results;
                    data.results = std::ptr::null_mut();
                    unsafe { eris_promise_resolve(data.out, results as u64, 0, 1) };
                }
            }
        }
    }
    if state.rc.fetch_sub(1, Ordering::AcqRel) == 1 {
        let state = unsafe { Box::from_raw(waiter.state) };
        let data = state.mu.lock().unwrap();
        if !data.results.is_null() {
            unsafe { eris_release(data.results) };
        }
        unsafe { eris_release(data.out) };
        drop(data);
        drop(state);
    }
}

// ---------------------------------------------------------------------
// Channels (std:channel)
// ---------------------------------------------------------------------
//
// A channel is a heap object (tag 12) with a Rust-side box: a value
// queue, a queue of waiting receiver promises, and a closed flag.
// Values travel as promise-style payloads (two slots + release
// mask), already wrapped by the sender's code generator into the
// `T?` shape `receive()` promises: a present value or — once the
// channel is closed and drained — all-zero slots (null).

const CHAN_INNER: usize = 48;
const CHAN_OBJ_SIZE: usize = 56;

struct ChanInner {
    queue: VecDeque<([u64; 2], u64)>,
    waiters: VecDeque<*mut u8>,
    closed: bool,
}

struct ChanBox {
    mu: Mutex<ChanInner>,
}

unsafe fn chan_box(obj: *mut u8) -> *mut ChanBox {
    unsafe { read_ptr(obj, CHAN_INNER) as *mut ChanBox }
}

/// Create a channel (one owned reference). Element values cross as
/// opaque payloads, so no element layout is needed here.
#[no_mangle]
pub unsafe extern "C" fn eris_channel_new() -> *mut u8 {
    let obj = unsafe { alloc_obj(CHAN_OBJ_SIZE, TAG_CHANNEL) };
    let inner = Box::new(ChanBox {
        mu: Mutex::new(ChanInner {
            queue: VecDeque::new(),
            waiters: VecDeque::new(),
            closed: false,
        }),
    });
    unsafe { write_ptr(obj, CHAN_INNER, Box::into_raw(inner) as *mut u8) };
    obj
}

/// Send a value (payload slots + mask; ownership of the payload
/// references transfers to the channel/receiver). The value's graph
/// is published (marked shared) first. Sending on a closed channel
/// throws a catchable Error.
#[no_mangle]
pub unsafe extern "C" fn eris_channel_send(obj: *mut u8, s0: u64, s1: u64, mask: u64) {
    for i in 0..2 {
        if mask >> i & 1 != 0 {
            let ptr = [s0, s1][i] as *mut u8;
            if !ptr.is_null() {
                unsafe { eris_mark_shared(ptr) };
            }
        }
    }
    let receiver = {
        let boxed = unsafe { &*chan_box(obj) };
        let mut inner = boxed.mu.lock().unwrap();
        if inner.closed {
            drop(inner);
            unsafe { release_payload_slots([s0, s1], mask) };
            unsafe { eris_throw_error(b"send on closed channel".as_ptr(), 22) };
        }
        match inner.waiters.pop_front() {
            Some(promise) => Some(promise),
            None => {
                inner.queue.push_back(([s0, s1], mask));
                None
            }
        }
    };
    if let Some(promise) = receiver {
        unsafe { eris_promise_resolve(promise, s0, s1, mask) };
        // The channel held a reference for the waiting promise.
        unsafe { eris_release(promise) };
    }
}

/// Receive: returns a promise for the next value (`T?`). Resolves
/// immediately when a value is queued, with null when the channel is
/// closed and drained, and otherwise when a sender arrives.
#[no_mangle]
pub unsafe extern "C" fn eris_channel_receive(obj: *mut u8) -> *mut u8 {
    let promise = unsafe { eris_promise_new() };
    let boxed = unsafe { &*chan_box(obj) };
    let mut inner = boxed.mu.lock().unwrap();
    if let Some((payload, mask)) = inner.queue.pop_front() {
        drop(inner);
        unsafe { eris_promise_resolve(promise, payload[0], payload[1], mask) };
    } else if inner.closed {
        drop(inner);
        unsafe { eris_promise_resolve(promise, 0, 0, 0) };
    } else {
        // The channel keeps the promise alive until a send/close.
        unsafe { eris_retain(promise) };
        inner.waiters.push_back(promise);
    }
    promise
}

/// Close the channel: queued values still drain to receivers;
/// waiting receivers resolve with null, as do all later receives.
#[no_mangle]
pub unsafe extern "C" fn eris_channel_close(obj: *mut u8) {
    let waiting: Vec<*mut u8> = {
        let boxed = unsafe { &*chan_box(obj) };
        let mut inner = boxed.mu.lock().unwrap();
        if inner.closed {
            return;
        }
        inner.closed = true;
        inner.waiters.drain(..).collect()
    };
    for promise in waiting {
        unsafe { eris_promise_resolve(promise, 0, 0, 0) };
        unsafe { eris_release(promise) };
    }
}

unsafe fn channel_free(obj: *mut u8, release_children: bool) {
    let boxed = unsafe { Box::from_raw(chan_box(obj)) };
    let mut inner = boxed.mu.lock().unwrap();
    let mut waiting: Vec<*mut u8> = Vec::new();
    if release_children {
        for (payload, mask) in inner.queue.drain(..) {
            unsafe { release_payload_slots(payload, mask) };
        }
        // Settle any waiting receivers with null so their tasks can
        // finish (or report the deadlock) instead of hanging on a
        // dead channel.
        waiting = inner.waiters.drain(..).collect();
    }
    drop(inner);
    for promise in waiting {
        unsafe { eris_promise_resolve(promise, 0, 0, 0) };
        unsafe { eris_release(promise) };
    }
    drop(boxed);
    unsafe { std::alloc::dealloc(obj, layout(CHAN_OBJ_SIZE)) };
}

// =====================================================================
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn live() -> u64 {
        eris_debug_live_objects()
    }

    // The object registry is process-global (Phase 8), so tests
    // that count live objects or trigger collection must not run
    // concurrently.
    static SERIAL: Mutex<()> = Mutex::new(());
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn string_rc_lifecycle() {
        let _serial = serial();
        unsafe {
            let base = live();
            let s = eris_str_new(b"hello".as_ptr(), 5);
            assert_eq!(live(), base + 1);
            eris_retain(s);
            eris_release(s);
            assert_eq!(live(), base + 1);
            eris_release(s);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn array_of_strings_frees_elements() {
        let _serial = serial();
        unsafe {
            let base = live();
            let arr = eris_array_new(8, EK_STRING);
            for word in ["a", "bb", "ccc"] {
                let s = eris_str_new(word.as_ptr(), word.len());
                array_push_ptr(arr, s);
            }
            assert_eq!(live(), base + 4);
            eris_release(arr);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn cycle_is_collected() {
        let _serial = serial();
        unsafe {
            let base = live();
            // Two arrays referencing each other: a -> b, b -> a.
            let a = eris_array_new(8, EK_ARRAY);
            let b = eris_array_new(8, EK_ARRAY);
            eris_retain(b);
            array_push_ptr(a, b); // a owns a reference to b
            eris_retain(a);
            array_push_ptr(b, a); // b owns a reference to a
            // Drop the external (variable) references.
            eris_release(a);
            eris_release(b);
            // Refcounts are stuck at 1 each: only the collector can free.
            assert_eq!(live(), base + 2);
            eris_collect_cycles();
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn rooted_cycle_survives_collection() {
        let _serial = serial();
        unsafe {
            let base = live();
            let a = eris_array_new(8, EK_ARRAY);
            let b = eris_array_new(8, EK_ARRAY);
            eris_retain(b);
            array_push_ptr(a, b);
            eris_retain(a);
            array_push_ptr(b, a);
            eris_release(b); // b now owned only by a (and a's element)
            // `a` is still rooted by its external reference.
            eris_collect_cycles();
            assert_eq!(live(), base + 2);
            eris_release(a); // now the cycle is unrooted
            eris_collect_cycles();
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn struct_releases_children_via_descriptor() {
        let _serial = serial();
        unsafe {
            let base = live();
            // Descriptor: total 72, class 0, one child at offset 56.
            let desc: [u64; 4] = [72, 0, 1, 56];
            let obj = eris_struct_new(desc.as_ptr());
            let s = eris_str_new(b"hi".as_ptr(), 2);
            write_ptr(obj, 56, s); // the struct owns the string now
            assert_eq!(live(), base + 2);
            eris_release(obj);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn periodic_collection_during_struct_allocation() {
        let _serial = serial();
        // Regression: the periodic collector runs inside `alloc_obj`,
        // before `eris_struct_new` stores the descriptor, and used to
        // dereference the null descriptor of the just-allocated
        // struct. Churn enough structs to cross the 4096-allocation
        // collection boundary repeatedly, then keep a large live set
        // across further collections.
        unsafe {
            let base = live();
            let desc: [u64; 3] = [72, 0, 0];
            for _ in 0..20_000 {
                let obj = eris_struct_new(desc.as_ptr());
                eris_release(obj);
            }
            assert_eq!(live(), base);
            let mut keep = Vec::new();
            for _ in 0..5_000 {
                keep.push(eris_struct_new(desc.as_ptr()));
            }
            for _ in 0..5_000 {
                let obj = eris_struct_new(desc.as_ptr());
                eris_release(obj);
            }
            assert_eq!(live(), base + 5_000);
            for obj in keep {
                eris_release(obj);
            }
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn map_string_keys_lifecycle() {
        let _serial = serial();
        unsafe {
            let base = live();
            let map = eris_map_new(EK_STRING, 8, EK_I64, 8);
            let key = eris_str_new(b"one".as_ptr(), 3);
            let key_slot: *const u8 = &key as *const *mut u8 as *const u8;
            let value: i64 = 42;
            eris_map_set(map, key_slot, &value as *const i64 as *const u8);
            // The map retained its own reference to the key.
            eris_release(key);
            assert_eq!(live(), base + 2); // map + key string
            let mut out: i64 = 0;
            let key2 = eris_str_new(b"one".as_ptr(), 3);
            let key2_slot: *const u8 = &key2 as *const *mut u8 as *const u8;
            assert_eq!(eris_map_get(map, key2_slot, &mut out as *mut i64 as *mut u8), 1);
            assert_eq!(out, 42);
            assert_eq!(eris_map_has(map, key2_slot), 1);
            assert_eq!(eris_map_delete(map, key2_slot), 1);
            assert_eq!(eris_map_has(map, key2_slot), 0);
            eris_release(key2);
            eris_release(map);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn map_iteration_is_insertion_ordered() {
        let _serial = serial();
        unsafe {
            let map = eris_map_new(EK_I64, 8, EK_STRING, 8);
            for (k, v) in [(3i64, "c"), (1, "a"), (2, "b")] {
                let s = eris_str_new(v.as_ptr(), v.len());
                eris_map_set(
                    map,
                    &k as *const i64 as *const u8,
                    &s as *const *mut u8 as *const u8,
                );
                // map_put retained the value; drop our reference.
                eris_release(s);
            }
            let mut keys = Vec::new();
            let mut i = 0u64;
            loop {
                let mut k: i64 = 0;
                let mut v: *mut u8 = std::ptr::null_mut();
                if eris_map_entry_at(
                    map,
                    i,
                    &mut k as *mut i64 as *mut u8,
                    &mut v as *mut *mut u8 as *mut u8,
                ) == 0
                {
                    break;
                }
                keys.push(k);
                eris_release(v); // entry_at retained the value for us
                i += 1;
            }
            assert_eq!(keys, vec![3, 1, 2]);
            eris_release(map);
        }
    }

    #[test]
    fn class_cycle_through_structs_is_collected() {
        let _serial = serial();
        unsafe {
            let base = live();
            // Two structs referencing each other through offset 56.
            let desc: [u64; 4] = [64, 7, 1, 56];
            let a = eris_struct_new(desc.as_ptr());
            let b = eris_struct_new(desc.as_ptr());
            eris_retain(b);
            write_ptr(a, 56, b);
            eris_retain(a);
            write_ptr(b, 56, a);
            eris_release(a);
            eris_release(b);
            assert_eq!(live(), base + 2);
            eris_collect_cycles();
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn error_object_releases_message() {
        let _serial = serial();
        unsafe {
            let base = live();
            let e = eris_error_new(b"boom".as_ptr(), 4);
            assert_eq!(live(), base + 3); // error + message + (empty) stack strings
            eris_release(e);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn error_stack_trace_is_captured() {
        let _serial = serial();
        unsafe {
            // main calls `outer` at main.ers:3; `outer` calls `inner`
            // at lib.ers:7; `inner` throws at lib.ers:12.
            test_frame_push(b"outer".as_ptr(), 5, b"main.ers".as_ptr(), 8, 3);
            test_frame_push(b"inner".as_ptr(), 5, b"lib.ers".as_ptr(), 7, 7);
            let e = eris_error_new(b"boom".as_ptr(), 4);
            eris_error_attach_stack(e, b"inner".as_ptr(), 5, b"lib.ers".as_ptr(), 7, 12);
            let stack = read_ptr(e, ERR_STACK);
            let (p, l) = string_bytes(stack);
            let text = str_of(p, l);
            assert_eq!(
                text,
                "at inner (lib.ers:12)\nat outer (lib.ers:7)\nat main (main.ers:3)"
            );
            eris_release(e);
            test_frame_pop();
            test_frame_pop();
        }
    }

    // -----------------------------------------------------------------
    // Phase 8 tests
    // -----------------------------------------------------------------

    #[test]
    fn promise_resolve_and_poll() {
        let _serial = serial();
        unsafe {
            let base = live();
            let p = eris_promise_new();
            let mut out = [0u64; 3];
            assert_eq!(eris_promise_poll(p, out.as_mut_ptr()), 0);
            eris_promise_resolve(p, 42, 0, 0);
            assert_eq!(eris_promise_poll(p, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 42);
            // A second settle is ignored.
            eris_promise_resolve(p, 7, 0, 0);
            assert_eq!(eris_promise_poll(p, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 42);
            eris_release(p);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn promise_rejection_carries_the_error() {
        let _serial = serial();
        unsafe {
            let base = live();
            let p = eris_promise_new();
            let e = eris_error_new(b"nope".as_ptr(), 4);
            eris_promise_reject(p, e);
            let mut out = [0u64; 3];
            assert_eq!(eris_promise_poll(p, out.as_mut_ptr()), 2);
            assert_eq!(out[0], e as u64);
            assert_eq!(out[2], 1);
            eris_release(p); // releases the error through the payload
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn channel_send_receive_close() {
        let _serial = serial();
        unsafe {
            let base = live();
            let ch = eris_channel_new();
            // Queued send resolves the next receive immediately.
            eris_channel_send(ch, 11, 0, 0);
            let p1 = eris_channel_receive(ch);
            let mut out = [0u64; 3];
            assert_eq!(eris_promise_poll(p1, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 11);
            eris_release(p1);
            // A pending receive resolves on send.
            let p2 = eris_channel_receive(ch);
            assert_eq!(eris_promise_poll(p2, out.as_mut_ptr()), 0);
            eris_channel_send(ch, 22, 0, 0);
            assert_eq!(eris_promise_poll(p2, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 22);
            eris_release(p2);
            // Close: a pending receive resolves with null slots.
            let p3 = eris_channel_receive(ch);
            eris_channel_close(ch);
            assert_eq!(eris_promise_poll(p3, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 0);
            eris_release(p3);
            // Later receives resolve with null too.
            let p4 = eris_channel_receive(ch);
            assert_eq!(eris_promise_poll(p4, out.as_mut_ptr()), 1);
            eris_release(p4);
            eris_release(ch);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn shared_object_refcount_is_atomic() {
        let _serial = serial();
        unsafe {
            let base = live();
            let s = eris_str_new(b"shared".as_ptr(), 6);
            assert!(!is_shared(s));
            eris_mark_shared(s);
            assert!(is_shared(s));
            // Hammer the refcount from many threads; with plain
            // increments the count would drift and the object would
            // be freed early or leak.
            let mut handles = Vec::new();
            for _ in 0..8 {
                let addr = s as usize;
                handles.push(std::thread::spawn(move || {
                    let p = addr as *mut u8;
                    for _ in 0..20_000 {
                        eris_retain(p);
                        eris_release(p);
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            assert_eq!(read_u64(s, OFF_RC), 1);
            eris_release(s);
            assert_eq!(live(), base);
        }
    }

    static mut GUARDED_PLAIN: i64 = 0;

    #[test]
    fn op_lock_serializes_compound_updates() {
        let _serial = serial();
        unsafe {
            let key = eris_str_new(b"lock-key".as_ptr(), 8);
            eris_mark_shared(key);
            std::ptr::write_volatile(std::ptr::addr_of_mut!(GUARDED_PLAIN), 0);
            let mut handles = Vec::new();
            for _ in 0..4 {
                let addr = key as usize;
                handles.push(std::thread::spawn(move || {
                    let p = addr as *mut u8;
                    for _ in 0..25_000 {
                        eris_op_lock(p);
                        // A deliberately non-atomic read-modify-write
                        // on plain memory: only the guard makes the
                        // total exact.
                        let v = std::ptr::read_volatile(std::ptr::addr_of!(GUARDED_PLAIN));
                        std::ptr::write_volatile(
                            std::ptr::addr_of_mut!(GUARDED_PLAIN),
                            v + 1,
                        );
                        eris_op_unlock();
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            assert_eq!(std::ptr::read_volatile(std::ptr::addr_of!(GUARDED_PLAIN)), 100_000);
            eris_release(key);
        }
    }

    unsafe extern "C" fn test_poll_resolve(frame: *mut u8) {
        let promise = eris_task_frame_promise(frame);
        eris_promise_resolve(promise, 42, 0, 0);
        eris_task_finish(frame);
    }

    static POSTED_COUNT: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    unsafe extern "C" fn test_count_cb(_ctx: *mut u8) {
        POSTED_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn test_poll_never(frame: *mut u8) {
        // Simulates a task that suspends forever: it neither
        // resolves nor finishes, so the live count never drops.
        let _ = frame;
    }

    unsafe fn str_contents(obj: *const u8) -> Vec<u8> {
        let (p, l) = unsafe { string_bytes(obj) };
        unsafe { bytes_of(p, l) }.to_vec()
    }

    #[test]
    fn str_append_grows_uniquely_owned_in_place() {
        let _serial = serial();
        unsafe {
            let base = live();
            let mut s = eris_str_new(b"abcdefghij".as_ptr(), 10);
            assert_eq!(live(), base + 1);
            // First append must grow (cap == len == 10): the object
            // may move, but no new object is registered and the
            // refcount stays 1.
            s = eris_str_append(s, b"klmno".as_ptr(), 5);
            assert_eq!(live(), base + 1);
            assert_eq!(str_contents(s), b"abcdefghijklmno".to_vec());
            assert_eq!(read_u64(s, OFF_RC), 1);
            // Capacity is now at least 20, so this append fits: the
            // object must NOT move.
            let before = s;
            s = eris_str_append(s, b"pq".as_ptr(), 2);
            assert_eq!(s, before);
            assert_eq!(str_contents(s), b"abcdefghijklmnopq".to_vec());
            // Repeated growth keeps the content exact and the
            // registry count flat.
            for _ in 0..50 {
                s = eris_str_append(s, b"0123456789".as_ptr(), 10);
            }
            assert_eq!(live(), base + 1);
            let contents = str_contents(s);
            assert_eq!(contents.len(), 17 + 500);
            assert_eq!(&contents[..17], b"abcdefghijklmnopq");
            assert_eq!(&contents[17..27], b"0123456789");
            eris_release(s);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn str_append_aliased_falls_back_and_releases_consumed_ref() {
        let _serial = serial();
        unsafe {
            let base = live();
            let s = eris_str_new(b"abcd".as_ptr(), 4);
            eris_retain(s); // a second owning reference (an alias)
            let out = eris_str_append(s, b"ef".as_ptr(), 2);
            // Fresh object; the original is untouched and now held
            // only by the alias (the consumed reference was
            // released by the append).
            assert_ne!(out, s);
            assert_eq!(str_contents(out), b"abcdef".to_vec());
            assert_eq!(str_contents(s), b"abcd".to_vec());
            assert_eq!(read_u64(s, OFF_RC), 1);
            assert_eq!(live(), base + 2);
            eris_release(out);
            eris_release(s);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn str_append_shared_falls_back() {
        let _serial = serial();
        unsafe {
            let base = live();
            let s = eris_str_new(b"one".as_ptr(), 3);
            eris_mark_shared(s);
            let out = eris_str_append(s, b"two".as_ptr(), 3);
            // The shared object is never mutated in place: the
            // append produced a fresh object and released the
            // consumed reference, freeing the shared original.
            assert_ne!(out, s);
            assert_eq!(str_contents(out), b"onetwo".to_vec());
            assert_eq!(live(), base + 1);
            eris_release(out);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn str_append_growth_keeps_registry_intact() {
        let _serial = serial();
        unsafe {
            let base = live();
            let a = eris_str_new(b"aaa".as_ptr(), 3);
            let mut mid = eris_str_new(b"m".as_ptr(), 1);
            let z = eris_str_new(b"zzz".as_ptr(), 3);
            assert_eq!(live(), base + 3);
            // Grow the middle object repeatedly (it moves through
            // the registry); neighbours must stay reachable and a
            // collection pass must see exactly three live strings.
            for _ in 0..20 {
                mid = eris_str_append(mid, b"0123456789".as_ptr(), 10);
            }
            assert_eq!(live(), base + 3);
            assert_eq!(str_contents(a), b"aaa".to_vec());
            assert_eq!(str_contents(z), b"zzz".to_vec());
            assert_eq!(str_contents(mid).len(), 1 + 200);
            eris_collect_cycles();
            assert_eq!(live(), base + 3);
            eris_release(a);
            eris_release(mid);
            eris_release(z);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn array_join_string_elements() {
        let _serial = serial();
        unsafe {
            let base = live();
            let arr = eris_array_new(8, EK_STRING);
            for part in ["a", "bb", "ccc"] {
                array_push_ptr_fresh(arr, string_from_str(part));
            }
            let out = eris_array_join(arr, b"-".as_ptr(), 1);
            assert_eq!(str_contents(out), b"a-bb-ccc".to_vec());
            eris_release(out);
            let out = eris_array_join(arr, b",".as_ptr(), 1);
            assert_eq!(str_contents(out), b"a,bb,ccc".to_vec());
            eris_release(out);
            let out = eris_array_join(arr, std::ptr::null(), 0);
            assert_eq!(str_contents(out), b"abbccc".to_vec());
            eris_release(out);
            // The source array is only read: length and elements
            // are untouched, and repeated joins agree.
            assert_eq!(read_u64(arr, ARR_LEN), 3);
            let again = eris_array_join(arr, b"-".as_ptr(), 1);
            assert_eq!(str_contents(again), b"a-bb-ccc".to_vec());
            eris_release(again);
            eris_release(arr);
            assert_eq!(live(), base);
            // An empty array joins to the empty string.
            let empty = eris_array_new(8, EK_STRING);
            let out = eris_array_join(empty, b"-".as_ptr(), 1);
            assert_eq!(str_contents(out), Vec::<u8>::new());
            eris_release(out);
            eris_release(empty);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn array_join_nullable_elements_render_empty() {
        let _serial = serial();
        unsafe {
            let base = live();
            let arr = eris_array_new(16, EK_STRING + EK_NULLABLE);
            // Slots are the element layout's (present byte, pointer)
            // pairs; pushing transfers the string reference to the
            // array.
            let mut slot = [0u8; 16];
            let set_slot = |slot: &mut [u8; 16], present: u8, obj: *mut u8| {
                slot[0] = present;
                std::ptr::write_unaligned(
                    slot.as_mut_ptr().add(8) as *mut *mut u8,
                    obj,
                );
            };
            set_slot(&mut slot, 1, string_from_str("x"));
            eris_array_push(arr, slot.as_ptr());
            set_slot(&mut slot, 0, std::ptr::null_mut());
            eris_array_push(arr, slot.as_ptr());
            set_slot(&mut slot, 1, string_from_str("z"));
            eris_array_push(arr, slot.as_ptr());
            let out = eris_array_join(arr, b"-".as_ptr(), 1);
            assert_eq!(str_contents(out), b"x--z".to_vec());
            eris_release(out);
            eris_release(arr);
            assert_eq!(live(), base);
        }
    }

    // Kept last among the scheduler tests: it starts the worker
    // pool (which disables periodic cycle collection process-wide)
    // and its final deadlock check leaves a permanently-live task.
    #[test]
    fn scheduler_runs_tasks_and_detects_deadlock() {
        let _serial = serial();
        unsafe {
            // Posted callbacks run under drive.
            POSTED_COUNT.store(0, Ordering::SeqCst);
            for _ in 0..16 {
                eris_sched_post(test_count_cb, std::ptr::null_mut());
            }
            assert_eq!(eris_sched_drive(), 0);
            assert_eq!(POSTED_COUNT.load(Ordering::SeqCst), 16);

            // A task frame runs its poll function and resolves its
            // promise with the expected value.
            let frame = eris_task_frame_new(test_poll_resolve, FRAME_LOCALS as u64);
            let promise = eris_task_frame_promise(frame);
            eris_retain(promise);
            eris_task_post(frame);
            frame_release(frame); // the creation reference
            assert_eq!(eris_sched_drive(), 0);
            let mut out = [0u64; 3];
            assert_eq!(eris_promise_poll(promise, out.as_mut_ptr()), 1);
            assert_eq!(out[0], 42);
            eris_release(promise);

            // A task that never finishes: drive reports deadlock (2)
            // instead of hanging.
            let stuck = eris_task_frame_new(test_poll_never, FRAME_LOCALS as u64);
            eris_task_post(stuck);
            frame_release(stuck);
            assert_eq!(eris_sched_drive(), 2);
        }
    }

    #[test]
    fn code_point_at_and_from_code_point() {
        let _serial = serial();
        unsafe {
            let base = live();
            // "aé😀" — ASCII, 2-byte, 4-byte (astral) characters.
            let s = string_from_str("a\u{e9}\u{1F600}");
            let (ptr, len) = string_bytes(s);
            assert_eq!(eris_str_code_point_at(ptr, len, 0), 0x61);
            assert_eq!(eris_str_code_point_at(ptr, len, 1), 0xE9);
            assert_eq!(eris_str_code_point_at(ptr, len, 2), 0x1F600);
            assert_eq!(eris_str_code_point_at(ptr, len, 3), -1);
            assert_eq!(eris_str_code_point_at(ptr, len, -1), -1);
            eris_release(s);

            let built = eris_str_from_code_point(0x1F600);
            let (bptr, blen) = string_bytes(built);
            assert_eq!(bytes_of(bptr, blen), "\u{1F600}".as_bytes());
            eris_release(built);
            assert_eq!(live(), base);
        }
    }

    #[test]
    fn char_classification_matches_rust_char() {
        // Spot-check the generated tables against the live Rust
        // predicates across range edges and representative planes;
        // the exhaustive check is scripts/verify_unicode.sh.
        let probes: &[u32] = &[
            0x00, 0x30, 0x39, 0x41, 0x5A, 0x61, 0x7A, 0xAA, 0xB5, 0xBA, 0xC0, 0xFF, 0x101, 0x300,
            0x370, 0x3B1, 0x5D0, 0x627, 0x901, 0x9041, 0x3042, 0x4E2D, 0xAC00, 0xD7FF, 0xE000,
            0xFF21, 0x10400, 0x1D165, 0x10FFFF,
        ];
        for &cp in probes {
            let c = char::from_u32(cp).expect("probe is a scalar value");
            assert_eq!(
                eris_char_is_alphabetic(cp) != 0,
                c.is_alphabetic(),
                "is_alphabetic U+{cp:04X}"
            );
            assert_eq!(
                eris_char_is_alphanumeric(cp) != 0,
                c.is_alphanumeric(),
                "is_alphanumeric U+{cp:04X}"
            );
        }
        // Non-scalar values classify as false.
        assert_eq!(eris_char_is_alphabetic(0xD800), 0);
        assert_eq!(eris_char_is_alphanumeric(0x110000), 0);
    }

    #[test]
    fn encoding_encode_decode_round_trip() {
        let _serial = serial();
        unsafe {
            let base = live();
            let s = string_from_str("a\u{e9}\u{1F600}z");
            let arr = eris_std_encoding_encode(s);
            assert_eq!(read_u64(arr, ARR_LEN), 8); // 1 + 2 + 4 + 1 bytes
            let data = read_ptr(arr, ARR_DATA);
            let bytes = std::slice::from_raw_parts(data, 8);
            assert_eq!(bytes, "a\u{e9}\u{1F600}z".as_bytes());
            let back = eris_std_encoding_decode(arr);
            let (ptr, len) = string_bytes(back);
            assert_eq!(bytes_of(ptr, len), "a\u{e9}\u{1F600}z".as_bytes());
            eris_release(back);
            eris_release(arr);
            eris_release(s);
            assert_eq!(live(), base);
        }
    }
}
