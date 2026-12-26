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
//! - string: `len: u64` at 48, UTF-8 bytes at 56.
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
#![allow(improper_ctypes_definitions, improper_ctypes)]

use std::cell::RefCell;
use std::io::Write;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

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

// String payload.
const STR_LEN: usize = 48;
const STR_BYTES: usize = 56;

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

thread_local! {
    static REG_HEAD: RefCell<*mut u8> = const { RefCell::new(std::ptr::null_mut()) };
    static REG_COUNT: RefCell<u64> = const { RefCell::new(0) };
}

unsafe fn registry_insert(obj: *mut u8) {
    REG_HEAD.with(|head| {
        let mut head = head.borrow_mut();
        unsafe { write_ptr(obj, OFF_NEXT, *head) };
        unsafe { write_ptr(obj, OFF_PREV, std::ptr::null_mut()) };
        if !head.is_null() {
            unsafe { write_ptr(*head, OFF_PREV, obj) };
        }
        *head = obj;
    });
    REG_COUNT.with(|c| *c.borrow_mut() += 1);
}

unsafe fn registry_remove(obj: *mut u8) {
    let next = unsafe { read_ptr(obj, OFF_NEXT) };
    let prev = unsafe { read_ptr(obj, OFF_PREV) };
    if !prev.is_null() {
        unsafe { write_ptr(prev, OFF_NEXT, next) };
    } else {
        REG_HEAD.with(|head| *head.borrow_mut() = next);
    }
    if !next.is_null() {
        unsafe { write_ptr(next, OFF_PREV, prev) };
    }
    REG_COUNT.with(|c| *c.borrow_mut() -= 1);
}

/// Number of live (registered) heap objects on this thread. Exposed for
/// tests and diagnostics.
#[no_mangle]
pub extern "C" fn eris_debug_live_objects() -> u64 {
    REG_COUNT.with(|c| *c.borrow())
}

// ---------------------------------------------------------------------
// Allocation, retain, release
// ---------------------------------------------------------------------

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);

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
    // descriptor has not been stored yet as childless).
    let n = ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    if n % 4096 == 4095 {
        unsafe { collect_cycles_inner() };
    }
    p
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
    let rc = rc - 1;
    unsafe { write_u64(obj, OFF_RC, rc) };
    if rc == 0 {
        unsafe { free_object(obj) };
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
            let len = unsafe { read_u64(obj, STR_LEN) } as usize;
            unsafe { std::alloc::dealloc(obj, layout(STR_BYTES + len)) };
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
        _ => {}
    }
}

// ---------------------------------------------------------------------
// Cycle collection
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_collect_cycles() {
    unsafe { collect_cycles_inner() };
}

unsafe fn collect_cycles_inner() {
    // Snapshot the registry.
    let mut objs: Vec<*mut u8> = Vec::new();
    let mut cur = REG_HEAD.with(|h| *h.borrow());
    while !cur.is_null() {
        objs.push(cur);
        cur = unsafe { read_ptr(cur, OFF_NEXT) };
    }
    if objs.is_empty() {
        return;
    }
    // External count = refcount - references from other heap objects.
    for &o in &objs {
        unsafe { write_u64(o, OFF_SCRATCH, read_u64(o, OFF_RC)) };
        unsafe { write_u64(o, OFF_FLAGS, 0) };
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
            unsafe { write_u64(o, OFF_FLAGS, 1) };
            stack.push(o);
        }
    }
    while let Some(o) = stack.pop() {
        unsafe {
            for_each_child(o, |child| {
                if !child.is_null()
                    && read_u64(child, OFF_RC) != IMMORTAL
                    && read_u64(child, OFF_FLAGS) == 0
                {
                    write_u64(child, OFF_FLAGS, 1);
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
        .filter(|&o| unsafe { read_u64(o, OFF_FLAGS) } == 0)
        .collect();
    if garbage.is_empty() {
        return;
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
    let n = s.chars().count() as i64;
    let norm = |idx: i64, default: i64| -> i64 {
        if idx < 0 {
            (n + idx).max(0)
        } else {
            idx.min(n)
        }
    };
    let from = norm(start.unwrap_or(0), 0);
    let to = norm(end.unwrap_or(n), n);
    if to <= from {
        return (0, 0);
    }
    let byte_from = s.char_indices().nth(from as usize).map(|(b, _)| b).unwrap_or(s.len());
    let byte_to = s.char_indices().nth(to as usize).map(|(b, _)| b).unwrap_or(s.len());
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
            unsafe { array_push_ptr(arr, part) };
        }
    } else {
        for part in s.split(sep) {
            let obj = unsafe { string_from_str(part) };
            unsafe { array_push_ptr(arr, obj) };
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
    let new_data = unsafe { std::alloc::alloc(new_layout) };
    if new_data.is_null() {
        std::process::abort();
    }
    let old_data = unsafe { read_ptr(arr, ARR_DATA) };
    let len = unsafe { read_u64(arr, ARR_LEN) } as usize;
    if !old_data.is_null() && len > 0 {
        unsafe { std::ptr::copy_nonoverlapping(old_data, new_data, len * esize) };
    }
    if !old_data.is_null() && cap > 0 {
        let old_layout = std::alloc::Layout::from_size_align(esize * cap, 8).unwrap();
        unsafe { std::alloc::dealloc(old_data, old_layout) };
    }
    unsafe { write_ptr(arr, ARR_DATA, new_data) };
    unsafe { write_u64(arr, ARR_CAP, new_cap as u64) };
}

/// Append the `elem_size` bytes at `src` to the array. Ownership of a
/// heap element transfers to the array (the caller must not retain it
/// separately for the array, nor release it).
#[no_mangle]
pub unsafe extern "C" fn eris_array_push(arr: *mut u8, src: *const u8) {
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

/// Push an already-allocated heap object pointer as an element
/// (runtime-internal helper for `split`).
unsafe fn array_push_ptr(arr: *mut u8, obj: *mut u8) {
    let src: *const u8 = &obj as *const *mut u8 as *const u8;
    unsafe { eris_array_push(arr, src) };
}

/// Remove the last element, copying its bytes to `out`. Returns 1 if an
/// element was present. Ownership of a heap element transfers to the
/// caller.
#[no_mangle]
pub unsafe extern "C" fn eris_array_pop(arr: *mut u8, out: *mut u8) -> u8 {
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
        unsafe { eris_array_push(out, elem) };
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
// Generated code calls `eris_frame_push` immediately before calling a
// user function (recording the *callee* name and the call-site
// file/line) and `eris_frame_pop` right after it returns. That is two
// extra runtime calls per function call — the price of accurate
// traces; no work happens on the non-call path. When a callee throws,
// the longjmp skips the pops, so each exception handler records the
// frame depth at `eris_exc_push` time and a throw truncates the stack
// back to the catching handler's depth after capturing the trace.
// ---------------------------------------------------------------------

struct Frame {
    func: String,
    file: String,
    line: u32,
}

thread_local! {
    static FRAMES: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub unsafe extern "C" fn eris_frame_push(
    func_ptr: *const u8,
    func_len: usize,
    file_ptr: *const u8,
    file_len: usize,
    line: u32,
) {
    let func = unsafe { str_of(func_ptr, func_len) }.to_string();
    let file = unsafe { str_of(file_ptr, file_len) }.to_string();
    FRAMES.with(|f| f.borrow_mut().push(Frame { func, file, line }));
}

#[no_mangle]
pub extern "C" fn eris_frame_pop() {
    FRAMES.with(|f| {
        f.borrow_mut().pop();
    });
}

fn frame_depth() -> usize {
    FRAMES.with(|f| f.borrow().len())
}

fn truncate_frames(depth: usize) {
    FRAMES.with(|f| f.borrow_mut().truncate(depth));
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
    FRAMES.with(|f| {
        let frames = f.borrow();
        for i in (0..frames.len()).rev() {
            let frame = &frames[i];
            let caller = if i == 0 { "main" } else { frames[i - 1].func.as_str() };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("at {caller} ({}:{})", frame.file, frame.line));
        }
    });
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
    HANDLERS.with(|h| h.borrow_mut().push(Handler { buf, exc_slot, frame_depth }));
}

#[no_mangle]
pub extern "C" fn eris_exc_pop() {
    let handler = HANDLERS.with(|h| h.borrow_mut().pop());
    if let Some(handler) = handler {
        // Defensive: keep the frame stack balanced even if a pop was
        // skipped by an inner longjmp that this handler did not catch.
        truncate_frames(handler.frame_depth);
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
    unsafe { map_put(obj, key, value) };
}

#[no_mangle]
pub unsafe extern "C" fn eris_set_add(obj: *mut u8, key: *const u8) -> u8 {
    unsafe { map_put(obj, key, key) as u8 }
}

#[no_mangle]
pub unsafe extern "C" fn eris_map_has(obj: *const u8, key: *const u8) -> u8 {
    (unsafe { map_find(obj, key) } >= 0) as u8
}

/// Copy the value for `key` into `out` (value_size bytes). A heap value
/// is retained, so the caller owns the copied reference. Returns 1 if
/// present.
#[no_mangle]
pub unsafe extern "C" fn eris_map_get(obj: *const u8, key: *const u8, out: *mut u8) -> u8 {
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
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn live() -> u64 {
        eris_debug_live_objects()
    }

    #[test]
    fn string_rc_lifecycle() {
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
        unsafe {
            // main calls `outer` at main.ers:3; `outer` calls `inner`
            // at lib.ers:7; `inner` throws at lib.ers:12.
            eris_frame_push(b"outer".as_ptr(), 5, b"main.ers".as_ptr(), 8, 3);
            eris_frame_push(b"inner".as_ptr(), 5, b"lib.ers".as_ptr(), 7, 7);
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
            eris_frame_pop();
            eris_frame_pop();
        }
    }
}
