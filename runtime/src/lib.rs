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

// Error payload.
const ERR_MSG: usize = 48;
const ERR_OBJ_SIZE: usize = 56;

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
pub const EK_NULLABLE: u64 = 256;

fn kind_is_heap(kind: u64) -> bool {
    matches!(kind & !EK_NULLABLE, EK_STRING | EK_ARRAY | EK_ERROR)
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
    // traversing it is safe).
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
            if release_children {
                unsafe { eris_release(msg) };
            }
            unsafe { std::alloc::dealloc(obj, layout(ERR_OBJ_SIZE)) };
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
    obj
}

struct Handler {
    buf: *mut u8,
    exc_slot: *mut *mut u8,
}

thread_local! {
    static HANDLERS: RefCell<Vec<Handler>> = const { RefCell::new(Vec::new()) };
}

extern "C" {
    fn longjmp(env: *mut u8, val: i32) -> !;
}

#[no_mangle]
pub unsafe extern "C" fn eris_exc_push(buf: *mut u8, exc_slot: *mut *mut u8) {
    HANDLERS.with(|h| h.borrow_mut().push(Handler { buf, exc_slot }));
}

#[no_mangle]
pub extern "C" fn eris_exc_pop() {
    HANDLERS.with(|h| {
        h.borrow_mut().pop();
    });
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

#[no_mangle]
pub unsafe extern "C" fn eris_throw(obj: *mut u8) -> ! {
    let handler = HANDLERS.with(|h| h.borrow_mut().pop());
    match handler {
        Some(handler) => {
            unsafe { *handler.exc_slot = obj };
            unsafe { longjmp(handler.buf, 1) }
        }
        None => {
            let message = unsafe { exception_message(obj) };
            let stderr = std::io::stderr();
            let mut lock = stderr.lock();
            let _ = writeln!(lock, "uncaught exception: {message}");
            let _ = lock.flush();
            std::process::exit(1);
        }
    }
}

/// Create an `Error` from a message and throw it. Used by generated
/// code for runtime failures (index out of bounds, ...).
#[no_mangle]
pub unsafe extern "C" fn eris_throw_error(msg_ptr: *const u8, msg_len: usize) -> ! {
    let obj = unsafe { eris_error_new(msg_ptr, msg_len) };
    unsafe { eris_throw(obj) }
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

#[no_mangle]
pub extern "C" fn eris_panic_overflow() -> ! {
    panic_exit("integer overflow");
}

#[no_mangle]
pub extern "C" fn eris_panic_div_zero() -> ! {
    panic_exit("division by zero");
}

#[no_mangle]
pub unsafe extern "C" fn eris_panic(ptr: *const u8, len: usize) -> ! {
    let bytes = unsafe { bytes_of(ptr, len) };
    let message = String::from_utf8_lossy(bytes).into_owned();
    panic_exit(&message);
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
    fn error_object_releases_message() {
        unsafe {
            let base = live();
            let e = eris_error_new(b"boom".as_ptr(), 4);
            assert_eq!(live(), base + 2); // error + its message string
            eris_release(e);
            assert_eq!(live(), base);
        }
    }
}
