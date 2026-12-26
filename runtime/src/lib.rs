//! ErisScript runtime library — linked statically into every compiled binary.
//! Phase 0 placeholder; the real contents land in PLAN.md Phase 4/5
//! (console output, strings, arrays, reference counting, exceptions).

/// Smoke-test entry so the staticlib is never empty.
#[no_mangle]
pub extern "C" fn eris_runtime_version() -> u32 {
    1
}
