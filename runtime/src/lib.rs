//! ErisScript runtime library — linked statically into every compiled binary.
//!
//! This Rust crate is **bootstrap-stage scaffolding**, not the final
//! form: the decided end state (SPEC §8.5, PLAN.md Phase 11) is that the
//! compiler, the std library and this runtime are all rewritten in
//! ErisScript and Rust is eliminated entirely. Keep it minimal and
//! faithful to the semantics; do not gold-plate it for permanence.
//!
//! Phase 4 (PLAN.md): the minimal runtime. It provides
//! - `console.log` / `console.error` / `console.warn` output helpers,
//! - string concatenation and primitive-to-string conversion (used by
//!   template literals and string `+`),
//! - string equality / ordering,
//! - panic entry points for the debug-build arithmetic checks the code
//!   generator emits (integer overflow, division by zero).
//!
//! Strings cross the boundary as `(ptr, len)` pairs — a UTF-8 byte buffer
//! that is *not* NUL-terminated. Strings produced here are leaked on
//! purpose: Phase 4 has no memory management yet; Phase 5 adds reference
//! counting and reclaims them.
//!
//! Which stream the print helpers write to is selected with
//! `eris_print_set_stream` (0 = stdout, 1 = stderr); the code generator
//! sets it at the start of every `console.*` call. This is a deliberate
//! v0.1 simplification to keep the print surface small.
#![allow(improper_ctypes_definitions, improper_ctypes)]

use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};

static STREAM: AtomicU8 = AtomicU8::new(0);

/// Smoke-test entry so the staticlib is never empty.
#[no_mangle]
pub extern "C" fn eris_runtime_version() -> u32 {
    1
}

// ---------------------------------------------------------------------
// Output helpers (console.log / console.error / console.warn)
// ---------------------------------------------------------------------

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

/// Format a float the way JS would print it: integral values without a
/// decimal point, `NaN`, `Infinity` / `-Infinity`, and `0` for both
/// zeroes (JS prints `-0` as `0`).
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
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    write_out(bytes);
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

// ---------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------

unsafe fn bytes_of<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

/// Leak a byte buffer and write its `(ptr, len)` through the out-params.
fn leak_bytes(bytes: Vec<u8>, out_ptr: *mut *const u8, out_len: *mut usize) {
    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    let ptr = Box::leak(boxed).as_ptr();
    unsafe {
        *out_ptr = ptr;
        *out_len = len;
    }
}

fn leak_string(s: String, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_bytes(s.into_bytes(), out_ptr, out_len);
}

#[no_mangle]
pub unsafe extern "C" fn eris_str_concat(
    a_ptr: *const u8,
    a_len: usize,
    b_ptr: *const u8,
    b_len: usize,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) {
    let mut out = Vec::with_capacity(a_len + b_len);
    out.extend_from_slice(unsafe { bytes_of(a_ptr, a_len) });
    out.extend_from_slice(unsafe { bytes_of(b_ptr, b_len) });
    leak_bytes(out, out_ptr, out_len);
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

/// Byte-wise lexicographic comparison: -1, 0 or 1.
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

// ---------------------------------------------------------------------
// Primitive -> string conversion (template literals, string `+`)
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_i64_to_string(v: i64, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string(v.to_string(), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_u64_to_string(v: u64, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string(v.to_string(), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_i128_to_string(v: i128, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string(v.to_string(), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_u128_to_string(v: u128, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string(v.to_string(), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_f64_to_string(v: f64, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string(format_f64(v), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_bool_to_string(v: u8, out_ptr: *mut *const u8, out_len: *mut usize) {
    leak_string((if v != 0 { "true" } else { "false" }).to_string(), out_ptr, out_len);
}

#[no_mangle]
pub extern "C" fn eris_char_to_string(v: u32, out_ptr: *mut *const u8, out_len: *mut usize) {
    let c = char::from_u32(v).unwrap_or('\u{FFFD}');
    leak_string(c.to_string(), out_ptr, out_len);
}

// ---------------------------------------------------------------------
// Float power (integer power is generated inline by the code generator
// so its multiplications get the debug overflow checks)
// ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn eris_pow_f64(base: f64, exp: f64) -> f64 {
    base.powf(exp)
}

// ---------------------------------------------------------------------
// Panics (debug-build arithmetic checks call these; they never return)
// ---------------------------------------------------------------------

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
