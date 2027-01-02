/* Phase 11 / Stage 10: Self-hosted C ABI runtime core (replacing liberis_runtime.a).
 * Pure C11 + libc + sync_shim (no Rust, no ARC re-entrancy).
 * Batch 1: process args, print/format (consistent stdio buffering), panic, math.
 */
#include <limits.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <time.h>
#endif
#if defined(__SSE2__)
#include <emmintrin.h>
#endif
#include "sync_shim.h"

static int g_argc = 0;
static char **g_argv = NULL;
static FILE *g_stream = NULL;

static FILE *cur_stream(void) {
    return g_stream ? g_stream : stdout;
}

/* ---- Phase 12: Cross-platform crash diagnostics ---- */
static void crash_write_eris_frames(void);
#ifndef _WIN32
static int64_t eris_current_frame_depth(void);
#endif
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

static void crash_write_n(const char *s, int64_t n) {
    if (!s || n <= 0) return;
    HANDLE h = GetStdHandle(STD_ERROR_HANDLE);
    if (!h || h == INVALID_HANDLE_VALUE) return;
    DWORD written = 0;
    WriteFile(h, s, (DWORD)n, &written, NULL);
}

static void crash_write_str(const char *s) {
    HANDLE h = GetStdHandle(STD_ERROR_HANDLE);
    if (!h || h == INVALID_HANDLE_VALUE) return;
    DWORD len = 0;
    while (s[len]) len++;
    DWORD written = 0;
    WriteFile(h, s, len, &written, NULL);
}

static void crash_write_hex(uint64_t v) {
    static const char hex[] = "0123456789abcdef";
    char buf[19];
    buf[0] = '0';
    buf[1] = 'x';
    for (int i = 15; i >= 0; i--) {
        buf[2 + (15 - i)] = hex[(v >> (i * 4)) & 0xF];
    }
    buf[18] = '\0';
    crash_write_str(buf);
}

static void crash_write_dec(unsigned long long v) {
    char buf[24];
    int i = 0;
    if (v == 0) {
        buf[i++] = '0';
    } else {
        while (v > 0) {
            buf[i++] = (char)('0' + (v % 10ULL));
            v /= 10ULL;
        }
    }
    char out[24];
    for (int j = 0; j < i; j++) out[j] = buf[i - 1 - j];
    out[i] = '\0';
    crash_write_str(out);
}

static void eris_print_oom_hint(void) {
    MEMORYSTATUSEX ms;
    ms.dwLength = sizeof(ms);
    if (GlobalMemoryStatusEx(&ms)) {
        unsigned long long total_commit_mb = (unsigned long long)(ms.ullTotalPageFile / (1024ULL * 1024ULL));
        unsigned long long avail_commit_mb = (unsigned long long)(ms.ullAvailPageFile / (1024ULL * 1024ULL));
        unsigned long long used_commit_mb = total_commit_mb >= avail_commit_mb ? (total_commit_mb - avail_commit_mb) : 0ULL;
        unsigned long long avail_phys_mb = (unsigned long long)(ms.ullAvailPhys / (1024ULL * 1024ULL));
        crash_write_str("hint: Windows commit ");
        crash_write_dec(used_commit_mb);
        crash_write_str("/");
        crash_write_dec(total_commit_mb);
        crash_write_str(" MB used (avail ");
        crash_write_dec(avail_commit_mb);
        crash_write_str(" MB, avail RAM ");
        crash_write_dec(avail_phys_mb);
        crash_write_str(" MB) - system commit limit may be exhausted (e.g. concurrent builds or small pagefile)\n");
    }
}

static void eris_oom_abort(const char *site, size_t bytes) {
    if (bytes > 0) {
        fprintf(stderr, "panic: out of memory (%s: bytes=%zu)\n", site, bytes);
    } else {
        fprintf(stderr, "panic: out of memory (%s)\n", site);
    }
    fflush(stderr);
    eris_print_oom_hint();
    exit(1);
}

static const char *win_exc_name(DWORD code) {
    switch (code) {
        case EXCEPTION_ACCESS_VIOLATION: return "ACCESS_VIOLATION";
        case EXCEPTION_STACK_OVERFLOW: return "STACK_OVERFLOW";
        case EXCEPTION_ILLEGAL_INSTRUCTION: return "ILLEGAL_INSTRUCTION";
        case EXCEPTION_INT_DIVIDE_BY_ZERO: return "INT_DIVIDE_BY_ZERO";
        case EXCEPTION_DATATYPE_MISALIGNMENT: return "DATATYPE_MISALIGNMENT";
        case EXCEPTION_ARRAY_BOUNDS_EXCEEDED: return "ARRAY_BOUNDS_EXCEEDED";
        default: return "FATAL_EXCEPTION";
    }
}

static LPTOP_LEVEL_EXCEPTION_FILTER g_prev_unhandled_filter = NULL;

static LONG WINAPI eris_win_crash_handler(EXCEPTION_POINTERS *ep) {
    if (!ep || !ep->ExceptionRecord) return EXCEPTION_CONTINUE_SEARCH;
    DWORD code = ep->ExceptionRecord->ExceptionCode;
    if (code == 0xE06D7363UL) {
        crash_write_str("fatal: unhandled C++ exception (0xE06D7363, likely std::bad_alloc in LLVM/native code)\n");
        eris_print_oom_hint();
        if (g_prev_unhandled_filter) return g_prev_unhandled_filter(ep);
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if (code != EXCEPTION_ACCESS_VIOLATION &&
        code != EXCEPTION_STACK_OVERFLOW &&
        code != EXCEPTION_ILLEGAL_INSTRUCTION &&
        code != EXCEPTION_INT_DIVIDE_BY_ZERO &&
        code != EXCEPTION_DATATYPE_MISALIGNMENT &&
        code != EXCEPTION_ARRAY_BOUNDS_EXCEEDED) {
        if (g_prev_unhandled_filter) return g_prev_unhandled_filter(ep);
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if (code == EXCEPTION_STACK_OVERFLOW) {
        crash_write_str("panic: stack overflow\n");
        crash_write_eris_frames();
        ExitProcess(1);
    }
    crash_write_str("\n[eris crash] ");
    crash_write_str(win_exc_name(code));
    crash_write_str(" (");
    crash_write_hex((uint64_t)code);
    crash_write_str(") at ip=");
    crash_write_hex((uint64_t)(uintptr_t)ep->ExceptionRecord->ExceptionAddress);
    if (code == EXCEPTION_ACCESS_VIOLATION && ep->ExceptionRecord->NumberParameters >= 2) {
        ULONG_PTR op = ep->ExceptionRecord->ExceptionInformation[0];
        ULONG_PTR addr = ep->ExceptionRecord->ExceptionInformation[1];
        crash_write_str(op == 0 ? " [read " : (op == 1 ? " [write " : " [exec "));
        crash_write_hex((uint64_t)addr);
        crash_write_str("]");
    }
    crash_write_str("\n");
    crash_write_eris_frames();
    if (g_prev_unhandled_filter) return g_prev_unhandled_filter(ep);
    return EXCEPTION_CONTINUE_SEARCH;
}

static int g_crash_installed = 0;
void eris_install_crash_handler(void) {
    if (g_crash_installed) return;
    const char *off = getenv("ERIS_NO_CRASH_HANDLER");
    if (off && off[0] == '1') return;
    g_crash_installed = 1;
    ULONG guarantee = 32768;
    SetThreadStackGuarantee(&guarantee);
    g_prev_unhandled_filter = SetUnhandledExceptionFilter(eris_win_crash_handler);
}

#if defined(_MSC_VER) && !defined(__clang__)
#pragma section(".CRT$XCU", read)
__declspec(allocate(".CRT$XCU")) static void (*eris_win_oom_init_ptr)(void) = eris_install_crash_handler;
#else
__attribute__((constructor))
static void eris_win_oom_ctor(void) {
    eris_install_crash_handler();
}
#endif
#else
#include <signal.h>
#include <sys/resource.h>
#include <unistd.h>
#if defined(__GLIBC__) || defined(__APPLE__)
#include <execinfo.h>
#define ERIS_HAVE_BACKTRACE 1
#endif

static void crash_write_n(const char *s, int64_t n) {
    if (!s || n <= 0) return;
    ssize_t r = write(STDERR_FILENO, s, (size_t)n);
    (void)r;
}

static void crash_write_str(const char *s) {
    size_t len = 0;
    while (s[len]) len++;
    if (len > 0) {
        ssize_t r = write(STDERR_FILENO, s, len);
        (void)r;
    }
}

static void crash_write_hex(uint64_t v) {
    static const char hex[] = "0123456789abcdef";
    char buf[19];
    buf[0] = '0';
    buf[1] = 'x';
    for (int i = 15; i >= 0; i--) {
        buf[2 + (15 - i)] = hex[(v >> (i * 4)) & 0xF];
    }
    buf[18] = '\0';
    crash_write_str(buf);
}

static void eris_print_oom_hint(void) {}

static void eris_oom_abort(const char *site, size_t bytes) {
    if (bytes > 0) {
        fprintf(stderr, "panic: out of memory (%s: bytes=%zu)\n", site, bytes);
    } else {
        fprintf(stderr, "panic: out of memory (%s)\n", site);
    }
    fflush(stderr);
    exit(1);
}

static const char *unix_sig_name(int sig) {
    switch (sig) {
        case SIGSEGV: return "SIGSEGV (segmentation fault)";
        case SIGBUS:  return "SIGBUS (bus error / misalignment)";
        case SIGILL:  return "SIGILL (illegal instruction)";
        case SIGFPE:  return "SIGFPE (arithmetic fault)";
        case SIGABRT: return "SIGABRT (abort)";
        default:      return "FATAL SIGNAL";
    }
}

static uintptr_t g_stack_top = 0;
static size_t g_stack_limit = 8 * 1024 * 1024;

static int is_probable_stack_overflow(int sig, siginfo_t *si) {
    if (sig != SIGSEGV) return 0;
    if (si && g_stack_top > 0 && g_stack_limit > 0) {
        uintptr_t addr = (uintptr_t)si->si_addr;
        uintptr_t est_bottom = (g_stack_top > g_stack_limit) ? (g_stack_top - g_stack_limit) : 0;
        uintptr_t margin = 2 * 1024 * 1024;
        uintptr_t lo = (est_bottom > margin) ? (est_bottom - margin) : 0;
        uintptr_t hi = est_bottom + margin;
        if (addr >= lo && addr <= hi) return 1;
    }
    if (eris_current_frame_depth() > 4096) return 1;
    return 0;
}

static void eris_unix_crash_handler(int sig, siginfo_t *si, void *ucontext) {
    (void)ucontext;
    if (is_probable_stack_overflow(sig, si)) {
        crash_write_str("panic: stack overflow\n");
        crash_write_eris_frames();
        _exit(1);
    }
    crash_write_str("\n[eris crash] ");
    crash_write_str(unix_sig_name(sig));
    if (si) {
        crash_write_str(" addr=");
        crash_write_hex((uint64_t)(uintptr_t)si->si_addr);
        if (sig == SIGSEGV) {
            if (si->si_code == SEGV_MAPERR) crash_write_str(" [unmapped address]");
            else if (si->si_code == SEGV_ACCERR) crash_write_str(" [invalid permissions]");
        } else if (sig == SIGBUS) {
            if (si->si_code == BUS_ADRALN) crash_write_str(" [alignment fault]");
        }
    }
    crash_write_str("\n");
    crash_write_eris_frames();
#ifdef ERIS_HAVE_BACKTRACE
    void *frames[32];
    int n = backtrace(frames, 32);
    if (n > 0) {
        crash_write_str("[eris crash] backtrace:\n");
        backtrace_symbols_fd(frames, n, STDERR_FILENO);
    }
#endif
    signal(sig, SIG_DFL);
    raise(sig);
}

static int g_crash_installed = 0;
void eris_install_crash_handler(void) {
    if (g_crash_installed) return;
    const char *off = getenv("ERIS_NO_CRASH_HANDLER");
    if (off && off[0] == '1') return;
    g_crash_installed = 1;
    int anchor = 0;
    if (g_stack_top == 0) g_stack_top = (uintptr_t)&anchor;
    struct rlimit rl;
    if (getrlimit(RLIMIT_STACK, &rl) == 0 && rl.rlim_cur != RLIM_INFINITY && rl.rlim_cur > 0) {
        g_stack_limit = (size_t)rl.rlim_cur;
    }
    size_t alt_sz = 65536;
#ifdef SIGSTKSZ
    if ((size_t)SIGSTKSZ > alt_sz) alt_sz = (size_t)SIGSTKSZ;
#endif
    void *alt_mem = malloc(alt_sz);
    if (alt_mem) {
        stack_t ss;
        ss.ss_sp = alt_mem;
        ss.ss_size = alt_sz;
        ss.ss_flags = 0;
        sigaltstack(&ss, NULL);
    }
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = eris_unix_crash_handler;
    sa.sa_flags = SA_SIGINFO | SA_RESETHAND | SA_ONSTACK;
    sigemptyset(&sa.sa_mask);
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGBUS,  &sa, NULL);
    sigaction(SIGILL,  &sa, NULL);
    sigaction(SIGFPE,  &sa, NULL);
    sigaction(SIGABRT, &sa, NULL);
}
#endif

void eris_process_init_args(int32_t argc, char **argv) {
    g_argc = argc;
    g_argv = argv;
    if (!g_stream) g_stream = stdout;
    eris_install_crash_handler();
}

void *eris_str_new(const uint8_t *ptr, int64_t len);
void *eris_array_new(int64_t esize, int64_t ekind);
void eris_array_push(void *arr, const void *elem_ptr);
void *eris_process_args(void) {
    void *arr = eris_array_new(8, 15 /* EK_STRING */);
    for (int32_t i = 0; i < g_argc; i++) {
        const char *a = (g_argv && g_argv[i]) ? g_argv[i] : "";
        void *s = eris_str_new((const uint8_t *)a, (int64_t)strlen(a));
        eris_array_push(arr, &s);
    }
    return arr;
}

int32_t eris_process_argc_raw(void) {
    return (int32_t)g_argc;
}

const char *eris_process_argv_raw(int32_t i) {
    return (i >= 0 && i < g_argc && g_argv && g_argv[i]) ? g_argv[i] : "";
}

void eris_print_set_stream(uint8_t stream) {
    g_stream = (stream == 1) ? stderr : stdout;
}

void eris_print_space(void) {
    fputc(' ', cur_stream());
}

void eris_print_newline(void) {
    FILE *f = cur_stream();
    fputc('\n', f);
    fflush(f);
}

void eris_print_null(void) {
    fputs("null", cur_stream());
}

void eris_print_bool(uint8_t v) {
    fputs(v ? "true" : "false", cur_stream());
}

void eris_print_i64(int64_t v) {
    fprintf(cur_stream(), "%lld", (long long)v);
}

void eris_print_u64(uint64_t v) {
    fprintf(cur_stream(), "%llu", (unsigned long long)v);
}

void eris_print_f64(double v) {
    FILE *f = cur_stream();
    if (isnan(v)) {
        fputs("NaN", f);
    } else if (isinf(v)) {
        fputs(signbit(v) ? "-Infinity" : "Infinity", f);
    } else if (v == 0.0) {
        fputs(signbit(v) ? "-0" : "0", f);
    } else {
        fprintf(f, "%.15g", v);
    }
}

void eris_print_str(const char *ptr, int64_t len) {
    if (ptr && len > 0) {
        fwrite(ptr, 1, (size_t)len, cur_stream());
    }
}

void eris_panic_at(const char *msg, int64_t mlen, const char *file, int64_t flen, int32_t line, int32_t col) {
    fprintf(stderr, "panic: %.*s at %.*s:%d:%d\n",
            (int)mlen, msg ? msg : "",
            (int)flen, file ? file : "", line, col);
    fflush(stderr);
    exit(1);
}

void eris_panic_overflow_at(const char *file, int64_t flen, int32_t line, int32_t col) {
    eris_panic_at("integer overflow", 16, file, flen, line, col);
}

void eris_panic_div_zero_at(const char *file, int64_t flen, int32_t line, int32_t col) {
    eris_panic_at("division by zero", 16, file, flen, line, col);
}

void eris_panic_overflow(void) {
    fputs("panic: integer overflow\n", stderr);
    fflush(stderr);
    exit(1);
}

void eris_panic_div_zero(void) {
    fputs("panic: division by zero\n", stderr);
    fflush(stderr);
    exit(1);
}

#if defined(_MSC_VER)
#define ERIS_ABI_TLS __declspec(thread)
#else
#define ERIS_ABI_TLS _Thread_local
#endif

static void *g_atomic_mu = NULL;
static ERIS_ABI_TLS int32_t g_atomic_depth = 0;

static void rt_atomic_mu_init(void) {
#ifdef _MSC_VER
    void *cur = InterlockedCompareExchangePointer(&g_atomic_mu, NULL, NULL);
    if (cur) return;
    void *m = eris_rt_mutex_new();
    if (!m) eris_oom_abort("eris_atomic_mu", 0);
    if (InterlockedCompareExchangePointer(&g_atomic_mu, m, NULL) != NULL) {
        eris_rt_mutex_free(m);
    }
#else
    if (__atomic_load_n(&g_atomic_mu, __ATOMIC_ACQUIRE)) return;
    void *m = eris_rt_mutex_new();
    if (!m) eris_oom_abort("eris_atomic_mu", 0);
    void *expected = NULL;
    if (!__atomic_compare_exchange_n(&g_atomic_mu, &expected, m, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
        eris_rt_mutex_free(m);
    }
#endif
}

void eris_atomic_begin(void) {
    if (g_atomic_depth == 0) {
        rt_atomic_mu_init();
        eris_rt_mutex_lock(g_atomic_mu);
    }
    g_atomic_depth++;
}

void eris_atomic_end(void) {
    if (g_atomic_depth <= 0) return;
    g_atomic_depth--;
    if (g_atomic_depth == 0 && g_atomic_mu) {
        eris_rt_mutex_unlock(g_atomic_mu);
    }
}

double eris_pow_f64(double a, double b) { return pow(a, b); }
double eris_math_round(double x) {
    if (isnan(x) || isinf(x) || x == 0.0) return x;
    double r = floor(x + 0.5);
    if (r == 0.0 && x < 0.0) return -0.0;
    return r;
}
double eris_math_min(double a, double b) { return a < b ? a : b; }
double eris_math_max(double a, double b) { return a > b ? a : b; }
double eris_math_sign(double x) { return isnan(x) ? x : (x > 0.0 ? 1.0 : (x < 0.0 ? -1.0 : x)); }

/* Object layout constants (exact 48-byte header ABI matching selfhost/runtime/layout.ers). */
#define OFF_RC           0
#define OFF_TAG          8
#define OFF_GC_ROOT_SLOT 16
#define OFF_GC_TRIAL_RC  24
#define OFF_GC_WORK_SLOT 32
#define OFF_SLAB_OWNER   32
#define OFF_FLAGS        40

#define TAG_STRING  1
#define TAG_ARRAY   2
#define TAG_ERROR   3
#define TAG_STRUCT  4
#define TAG_MAP     5
#define TAG_SET     6
#define TAG_IFACE   7
#define TAG_UNION   8
#define TAG_CELL    9
#define TAG_JSON    10
#define TAG_PROMISE 11
#define TAG_CHANNEL 12
#define TAG_SLAB    13

#define FLAG_SHARED      2ULL
#define FLAG_SLAB_CHILD  4ULL
#define FLAG_LAZY_SPLIT  8ULL
#define FLAG_SSO_SLOT    16ULL
#define FLAG_GC_BUFFERED 32ULL
#define FLAG_GC_PURPLE   64ULL
#define FLAG_GC_GRAY     128ULL
#define FLAG_GC_WHITE    256ULL
#define FLAG_GC_IN_WORK  512ULL

static volatile int32_t g_cc_phase = 0;
static void cc_on_retain(void *obj);

void eris_retain(void *obj) {
    if (!obj) return;
    int64_t flags = 0;
    if (g_cc_phase != 0) {
        memcpy(&flags, (const uint8_t *)obj + OFF_FLAGS, sizeof(flags));
        if ((flags & (int64_t)FLAG_GC_IN_WORK) != 0) {
            cc_on_retain(obj);
        }
    }
    eris_rt_rc_inc(obj);
}

void eris_mark_shared(void *obj) {
    if (!obj) return;
    int64_t rc = 0;
    memcpy(&rc, obj, sizeof(rc));
    if (rc < 0) return;
    eris_rt_flags_or((uint8_t *)obj + OFF_FLAGS, FLAG_SHARED);
}

/* =====================================================================
 * Batch 2: Object layout, RC release, structs, strings, arrays, parse.
 * Exact 48-byte header ABI matching selfhost/runtime/layout.ers.
 * ===================================================================== */
#include <ctype.h>
#include <errno.h>
#include <setjmp.h>
#ifndef _WIN32
#include <pthread.h>
#endif

#define STR_LEN    48
#define STR_CAP    56
#define STR_BYTES  64

#define ARR_LEN    48
#define ARR_CAP    56
#define ARR_ESIZE  64
#define ARR_EKIND  72
#define ARR_DATA   80
#define ARR_SIZE   88

#define ERR_MSG    48
#define ERR_STACK  56
#define ERR_SIZE   64

#define STRUCT_DESC 48
#define STRUCT_FIELDS 56

#define EK_HEAP_PTR 14

static inline int64_t rd_i64(const void *p, size_t off) {
    int64_t v;
    memcpy(&v, (const uint8_t *)p + off, sizeof(v));
    return v;
}
static inline void wr_i64(void *p, size_t off, int64_t v) {
    memcpy((uint8_t *)p + off, &v, sizeof(v));
}
static inline void *rd_ptr(const void *p, size_t off) {
    void *v;
    memcpy(&v, (const uint8_t *)p + off, sizeof(v));
    return v;
}
static inline void wr_ptr(void *p, size_t off, void *v) {
    memcpy((uint8_t *)p + off, &v, sizeof(v));
}

static void *rt_alloc_obj(size_t total, int64_t tag) {
    void *p = calloc(1, total);
    if (!p) {
        eris_oom_abort("rt_alloc_obj", total);
    }
    wr_i64(p, OFF_RC, 1);
    wr_i64(p, OFF_TAG, tag);
    return p;
}

void eris_release(void *obj);
static void rt_release_map_or_set(void *obj);
static void rt_release_json(void *obj);
static void rt_release_promise(void *obj);
static void rt_release_channel(void *obj);
static int rt_is_heap_ek(uint64_t k);

typedef struct ErisSplitView {
    uint8_t *buf;
    uint32_t *offs;
    int64_t buf_len;
    void *owner_str;
    uint8_t sep;
} ErisSplitView;

static void rt_free_split_view(ErisSplitView *v) {
    if (!v) return;
    if (v->owner_str) eris_release(v->owner_str);
    else free(v->buf);
    free(v->offs);
    free(v);
}

void eris_array_materialize(void *arr);
void eris_array_push_repeat_byte(void *arr, int64_t count, uint8_t val);

/* ---- Phase 4: Small String Optimization (SSO) ---- */
#define SSO_MAX_CAP    31
#define SSO_ALLOC_SIZE (STR_BYTES + 32)
#define SSO_POOL_MAX   256

static uint8_t g_empty_str[STR_BYTES + 1];
static uint8_t g_ascii1_str[128][STR_BYTES + 2];

static ERIS_ABI_TLS void *g_sso_free_head = NULL;
static ERIS_ABI_TLS int32_t g_sso_free_count = 0;

/* ---- Phase 4: Incremental Cycle Collector (bounded-step Bacon-Rajan) ---- */
#define CC_IDLE       0
#define CC_MARK_GRAY  1
#define CC_SCAN       2
#define CC_SCAN_BLACK 3
#define CC_CLEAR      4
#define CC_FREE       5

#define CC_MAP_ENTRIES  48
#define CC_MAP_LEN      56
#define CC_MAP_KEY_KIND 88
#define CC_MAP_KEY_SIZE 96
#define CC_MAP_VAL_KIND 104
#define CC_MAP_VAL_SIZE 112
#define CC_MAP_BUCKETS  120
#define CC_EK_NULLABLE  256ULL

static void *g_cc_mu = NULL;
static void **g_cc_roots = NULL;
static int64_t g_cc_roots_len = 0;
static int64_t g_cc_roots_cap = 0;

static void **g_cc_visited = NULL;
static int64_t g_cc_visited_len = 0;
static int64_t g_cc_visited_cap = 0;

static void **g_cc_gray_q = NULL;
static int64_t g_cc_gray_head = 0;
static int64_t g_cc_gray_len = 0;
static int64_t g_cc_gray_cap = 0;

static void **g_cc_black_q = NULL;
static int64_t g_cc_black_head = 0;
static int64_t g_cc_black_len = 0;
static int64_t g_cc_black_cap = 0;

static int64_t g_cc_scan_idx = 0;
static int64_t g_cc_collect_idx = 0;
static int64_t g_cc_last_visited = 0;
static int64_t g_cc_min_threshold = 4096;
static int64_t g_cc_max_threshold = 262144;
static int64_t g_cc_threshold = 4096;
static int64_t g_cc_step_budget = 0;    /* 0 = auto incremental, <0 = legacy full collect, >0 = fixed step budget */
static int64_t g_cc_target_fps = 0;     /* 0 = disabled, >0 = target FPS for automatic & eris_gc_tick_frame pacing */
static int64_t g_cc_max_pause_us = 0;   /* 0 = unlimited, >0 = wall-clock microsecond cap per incremental step */
static int64_t g_cc_last_pause_us = 0;
static int64_t g_cc_last_reclaimed = 0;
static int32_t g_cc_cfg_loaded = 0;
static int32_t g_cc_abort = 0;
static ERIS_ABI_TLS int32_t g_cc_in_step = 0;

static int64_t cc_now_us(void) {
#ifdef _WIN32
    static LARGE_INTEGER freq = { 0 };
    LARGE_INTEGER counter;
    if (freq.QuadPart == 0) {
        if (!QueryPerformanceFrequency(&freq) || freq.QuadPart <= 0) return 0;
    }
    if (!QueryPerformanceCounter(&counter)) return 0;
    return (int64_t)((counter.QuadPart * 1000000LL) / freq.QuadPart);
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (int64_t)ts.tv_sec * 1000000LL + (int64_t)(ts.tv_nsec / 1000L);
#endif
}

static int64_t cc_effective_step_budget(void) {
    if (g_cc_step_budget > 0) return g_cc_step_budget;
    if (g_cc_target_fps >= 120) return 128;
    if (g_cc_target_fps >= 60) return 256;
    if (g_cc_target_fps > 0) return 512;
    return 0;
}

static int64_t cc_effective_pause_cap_us(void) {
    int64_t cap = g_cc_max_pause_us;
    if (g_cc_target_fps > 0) {
        int64_t fps_cap = (1000000LL / g_cc_target_fps) / 10;
        if (fps_cap < 250) fps_cap = 250;
        if (cap <= 0 || fps_cap < cap) cap = fps_cap;
    }
    return cap;
}

static void cc_load_env_config_once(void) {
    if (g_cc_cfg_loaded) return;
    g_cc_cfg_loaded = 1;
    const char *s = getenv("ERIS_GC_MIN_ROOTS");
    if (s && s[0]) {
        int64_t v = (int64_t)strtoll(s, NULL, 10);
        if (v >= 64) g_cc_min_threshold = v;
    }
    s = getenv("ERIS_GC_MAX_ROOTS");
    if (s && s[0]) {
        int64_t v = (int64_t)strtoll(s, NULL, 10);
        if (v >= g_cc_min_threshold) g_cc_max_threshold = v;
    }
    if (g_cc_max_threshold < g_cc_min_threshold) g_cc_max_threshold = g_cc_min_threshold;
    if (g_cc_threshold < g_cc_min_threshold) g_cc_threshold = g_cc_min_threshold;
    if (g_cc_threshold > g_cc_max_threshold) g_cc_threshold = g_cc_max_threshold;
    s = getenv("ERIS_GC_STEP_BUDGET");
    if (s && s[0]) {
        g_cc_step_budget = (int64_t)strtoll(s, NULL, 10);
    }
    s = getenv("ERIS_GC_TARGET_FPS");
    if (s && s[0]) {
        int64_t v = (int64_t)strtoll(s, NULL, 10);
        if (v > 0 && v <= 1000) g_cc_target_fps = v;
    }
    s = getenv("ERIS_GC_MAX_PAUSE_US");
    if (s && s[0]) {
        int64_t v = (int64_t)strtoll(s, NULL, 10);
        if (v >= 0) g_cc_max_pause_us = v;
    }
}

static void rt_once_init_impl(void) {
    memset(g_empty_str, 0, sizeof(g_empty_str));
    wr_i64(g_empty_str, OFF_RC, -1);
    wr_i64(g_empty_str, OFF_TAG, TAG_STRING);
    wr_i64(g_empty_str, STR_LEN, 0);
    wr_i64(g_empty_str, STR_CAP, 0);
    for (int i = 0; i < 128; i++) {
        memset(g_ascii1_str[i], 0, sizeof(g_ascii1_str[i]));
        wr_i64(g_ascii1_str[i], OFF_RC, -1);
        wr_i64(g_ascii1_str[i], OFF_TAG, TAG_STRING);
        wr_i64(g_ascii1_str[i], STR_LEN, 1);
        wr_i64(g_ascii1_str[i], STR_CAP, 1);
        g_ascii1_str[i][STR_BYTES] = (uint8_t)i;
        g_ascii1_str[i][STR_BYTES + 1] = 0;
    }
    g_cc_mu = eris_rt_mutex_new();
}

#ifdef _WIN32
static INIT_ONCE g_rt_once = INIT_ONCE_STATIC_INIT;
static BOOL CALLBACK rt_once_win_cb(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once; (void)param; (void)ctx;
    rt_once_init_impl();
    return TRUE;
}
static inline void rt_ensure_init(void) {
    InitOnceExecuteOnce(&g_rt_once, rt_once_win_cb, NULL, NULL);
}
#else
static pthread_once_t g_rt_once = PTHREAD_ONCE_INIT;
static inline void rt_ensure_init(void) {
    pthread_once(&g_rt_once, rt_once_init_impl);
}
#endif

static int cc_vec_push(void ***arr, int64_t *len, int64_t *cap, void *val) {
    if (*len >= *cap) {
        int64_t ncap = *cap < 64 ? 64 : (*cap * 2);
        void **nb = (void **)realloc(*arr, (size_t)ncap * sizeof(void *));
        if (!nb) return 0;
        *arr = nb;
        *cap = ncap;
    }
    (*arr)[(*len)++] = val;
    return 1;
}

static int rt_obj_is_cycle_candidate(void *obj) {
    if (!obj) return 0;
    int64_t flags = rd_i64(obj, OFF_FLAGS);
    if ((flags & (int64_t)(FLAG_SLAB_CHILD | FLAG_SSO_SLOT)) != 0) return 0;
    int64_t tag = rd_i64(obj, OFF_TAG);
    if (tag == TAG_STRUCT) {
        void *desc = rd_ptr(obj, STRUCT_DESC);
        return desc != NULL && rd_i64(desc, 16) > 0;
    }
    if (tag == TAG_ARRAY) {
        if ((flags & (int64_t)FLAG_LAZY_SPLIT) != 0) return 0;
        uint64_t ek = (uint64_t)rd_i64(obj, ARR_EKIND);
        return ek == EK_HEAP_PTR || rt_is_heap_ek(ek);
    }
    if (tag == TAG_MAP || tag == TAG_SET || tag == TAG_CELL) {
        return 1;
    }
    return 0;
}

typedef void (*CcVisitFn)(void *child, void *ctx);

static void rt_visit_children(void *obj, CcVisitFn cb, void *ctx) {
    int64_t tag = rd_i64(obj, OFF_TAG);
    if (tag == TAG_STRUCT) {
        void *desc = rd_ptr(obj, STRUCT_DESC);
        if (desc) {
            int64_t n = rd_i64(desc, 16);
            for (int64_t i = 0; i < n; i++) {
                int64_t off = rd_i64(desc, 24 + (size_t)i * 8);
                void *c = rd_ptr(obj, (size_t)off);
                if (c) cb(c, ctx);
            }
        }
    } else if (tag == TAG_ARRAY) {
        if ((rd_i64(obj, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) return;
        void *data = rd_ptr(obj, ARR_DATA);
        int64_t len = rd_i64(obj, ARR_LEN);
        uint64_t ek = (uint64_t)rd_i64(obj, ARR_EKIND);
        int64_t esize = rd_i64(obj, ARR_ESIZE);
        if (!data || len <= 0) return;
        if (ek == EK_HEAP_PTR) {
            void **slots = (void **)data;
            for (int64_t i = 0; i < len; i++) {
                if (slots[i]) cb(slots[i], ctx);
            }
        } else if (rt_is_heap_ek(ek)) {
            const uint8_t *bytes = (const uint8_t *)data;
            size_t stride = esize > 0 ? (size_t)esize : ((ek & CC_EK_NULLABLE) ? 16U : 8U);
            if (ek & CC_EK_NULLABLE) {
                for (int64_t i = 0; i < len; i++) {
                    const uint8_t *slot = bytes + (size_t)i * stride;
                    if (slot[0] != 0) {
                        void *c = NULL;
                        memcpy(&c, slot + 8, sizeof(c));
                        if (c) cb(c, ctx);
                    }
                }
            } else {
                for (int64_t i = 0; i < len; i++) {
                    const uint8_t *slot = bytes + (size_t)i * stride;
                    void *c = NULL;
                    memcpy(&c, slot, sizeof(c));
                    if (c) cb(c, ctx);
                }
            }
        }
    } else if (tag == TAG_MAP || tag == TAG_SET) {
        uint8_t *entries = (uint8_t *)rd_ptr(obj, CC_MAP_ENTRIES);
        if (!entries) return;
        int64_t len = rd_i64(obj, CC_MAP_LEN);
        uint64_t kk = (uint64_t)rd_i64(obj, CC_MAP_KEY_KIND);
        uint64_t ks = (uint64_t)rd_i64(obj, CC_MAP_KEY_SIZE);
        uint64_t vk = (uint64_t)rd_i64(obj, CC_MAP_VAL_KIND);
        uint64_t vs = (uint64_t)rd_i64(obj, CC_MAP_VAL_SIZE);
        uint64_t stride = ks + vs;
        int vk_k = rt_is_heap_ek(kk) && ks > 0;
        int vk_v = (tag == TAG_MAP) && rt_is_heap_ek(vk) && vs > 0;
        if (len > 0 && (vk_k || vk_v)) {
            for (int64_t i = 0; i < len; i++) {
                const uint8_t *slot = entries + (size_t)i * stride;
                if (vk_k) {
                    void *c = NULL;
                    if (kk & CC_EK_NULLABLE) {
                        if (slot[0] != 0) memcpy(&c, slot + 8, sizeof(c));
                    } else {
                        memcpy(&c, slot, sizeof(c));
                    }
                    if (c) cb(c, ctx);
                }
                if (vk_v) {
                    const uint8_t *vslot = slot + ks;
                    void *c = NULL;
                    if (vk & CC_EK_NULLABLE) {
                        if (vslot[0] != 0) memcpy(&c, vslot + 8, sizeof(c));
                    } else {
                        memcpy(&c, vslot, sizeof(c));
                    }
                    if (c) cb(c, ctx);
                }
            }
        }
    } else if (tag == TAG_CELL) {
        void *c = rd_ptr(obj, 48);
        if (c) cb(c, ctx);
    }
}

static void cc_on_retain(void *obj) {
    if (g_cc_in_step) return;
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    int64_t flags = rd_i64(obj, OFF_FLAGS);
    if ((flags & (int64_t)FLAG_GC_IN_WORK) != 0) {
        wr_i64(obj, OFF_FLAGS, flags & ~(int64_t)FLAG_GC_WHITE);
        g_cc_abort = 1;
    }
    eris_rt_mutex_unlock(g_cc_mu);
}

static void cc_mark_gray_child(void *c, void *ctx) {
    (void)ctx;
    int64_t rc = rd_i64(c, OFF_RC);
    if (rc <= 0) return;
    if (!rt_obj_is_cycle_candidate(c)) return;
    int64_t cf = rd_i64(c, OFF_FLAGS);
    if ((cf & (int64_t)FLAG_GC_IN_WORK) == 0) {
        int64_t widx = g_cc_visited_len;
        if (!cc_vec_push(&g_cc_visited, &g_cc_visited_len, &g_cc_visited_cap, c)) {
            g_cc_abort = 1;
            return;
        }
        if (!cc_vec_push(&g_cc_gray_q, &g_cc_gray_len, &g_cc_gray_cap, c)) {
            g_cc_visited_len--;
            g_cc_abort = 1;
            return;
        }
        wr_i64(c, OFF_GC_WORK_SLOT, widx + 1);
        wr_i64(c, OFF_GC_TRIAL_RC, rc);
        wr_i64(c, OFF_FLAGS, (cf & ~(int64_t)FLAG_GC_WHITE) | (int64_t)(FLAG_GC_GRAY | FLAG_GC_IN_WORK));
    }
    wr_i64(c, OFF_GC_TRIAL_RC, rd_i64(c, OFF_GC_TRIAL_RC) - 1);
}

static void cc_scan_black_child(void *c, void *ctx) {
    (void)ctx;
    int64_t cf = rd_i64(c, OFF_FLAGS);
    if ((cf & (int64_t)FLAG_GC_IN_WORK) == 0) return;
    wr_i64(c, OFF_GC_TRIAL_RC, rd_i64(c, OFF_GC_TRIAL_RC) + 1);
    if ((cf & (int64_t)FLAG_GC_WHITE) != 0) {
        wr_i64(c, OFF_FLAGS, cf & ~(int64_t)(FLAG_GC_WHITE | FLAG_GC_GRAY));
        cc_vec_push(&g_cc_black_q, &g_cc_black_len, &g_cc_black_cap, c);
    }
}

static void cc_release_slot_if_external(void **slot_ptr) {
    void *c = *slot_ptr;
    if (!c) return;
    int64_t cf = rd_i64(c, OFF_FLAGS);
    *slot_ptr = NULL;
    if ((cf & (int64_t)FLAG_GC_WHITE) == 0) {
        eris_release(c);
    }
}

static void rt_clear_white_children_and_release_external(void *obj) {
    int64_t tag = rd_i64(obj, OFF_TAG);
    if (tag == TAG_STRUCT) {
        void *desc = rd_ptr(obj, STRUCT_DESC);
        if (desc) {
            int64_t n = rd_i64(desc, 16);
            for (int64_t i = 0; i < n; i++) {
                int64_t off = rd_i64(desc, 24 + (size_t)i * 8);
                void *c = rd_ptr(obj, (size_t)off);
                if (c) {
                    wr_ptr(obj, (size_t)off, NULL);
                    if ((rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) {
                        eris_release(c);
                    }
                }
            }
        }
    } else if (tag == TAG_ARRAY) {
        if ((rd_i64(obj, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) return;
        void *data = rd_ptr(obj, ARR_DATA);
        int64_t len = rd_i64(obj, ARR_LEN);
        uint64_t ek = (uint64_t)rd_i64(obj, ARR_EKIND);
        int64_t esize = rd_i64(obj, ARR_ESIZE);
        if (!data || len <= 0) return;
        if (ek == EK_HEAP_PTR) {
            void **slots = (void **)data;
            for (int64_t i = 0; i < len; i++) {
                cc_release_slot_if_external(&slots[i]);
            }
        } else if (rt_is_heap_ek(ek)) {
            uint8_t *bytes = (uint8_t *)data;
            size_t stride = esize > 0 ? (size_t)esize : ((ek & CC_EK_NULLABLE) ? 16U : 8U);
            if (ek & CC_EK_NULLABLE) {
                for (int64_t i = 0; i < len; i++) {
                    uint8_t *slot = bytes + (size_t)i * stride;
                    if (slot[0] != 0) {
                        void *c = NULL;
                        memcpy(&c, slot + 8, sizeof(c));
                        slot[0] = 0;
                        memset(slot + 8, 0, sizeof(c));
                        if (c && (rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) {
                            eris_release(c);
                        }
                    }
                }
            } else {
                for (int64_t i = 0; i < len; i++) {
                    uint8_t *slot = bytes + (size_t)i * stride;
                    void *c = NULL;
                    memcpy(&c, slot, sizeof(c));
                    memset(slot, 0, sizeof(c));
                    if (c && (rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) {
                        eris_release(c);
                    }
                }
            }
        }
    } else if (tag == TAG_MAP || tag == TAG_SET) {
        uint8_t *entries = (uint8_t *)rd_ptr(obj, CC_MAP_ENTRIES);
        if (!entries) return;
        int64_t len = rd_i64(obj, CC_MAP_LEN);
        uint64_t kk = (uint64_t)rd_i64(obj, CC_MAP_KEY_KIND);
        uint64_t ks = (uint64_t)rd_i64(obj, CC_MAP_KEY_SIZE);
        uint64_t vk = (uint64_t)rd_i64(obj, CC_MAP_VAL_KIND);
        uint64_t vs = (uint64_t)rd_i64(obj, CC_MAP_VAL_SIZE);
        uint64_t stride = ks + vs;
        int rel_k = rt_is_heap_ek(kk) && ks > 0;
        int rel_v = (tag == TAG_MAP) && rt_is_heap_ek(vk) && vs > 0;
        if (len > 0 && (rel_k || rel_v)) {
            for (int64_t i = 0; i < len; i++) {
                uint8_t *slot = entries + (size_t)i * stride;
                if (rel_k) {
                    void *c = NULL;
                    if (kk & CC_EK_NULLABLE) {
                        if (slot[0] != 0) {
                            memcpy(&c, slot + 8, sizeof(c));
                            slot[0] = 0;
                            memset(slot + 8, 0, sizeof(c));
                        }
                    } else {
                        memcpy(&c, slot, sizeof(c));
                        memset(slot, 0, sizeof(c));
                    }
                    if (c && (rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) eris_release(c);
                }
                if (rel_v) {
                    uint8_t *vslot = slot + ks;
                    void *c = NULL;
                    if (vk & CC_EK_NULLABLE) {
                        if (vslot[0] != 0) {
                            memcpy(&c, vslot + 8, sizeof(c));
                            vslot[0] = 0;
                            memset(vslot + 8, 0, sizeof(c));
                        }
                    } else {
                        memcpy(&c, vslot, sizeof(c));
                        memset(vslot, 0, sizeof(c));
                    }
                    if (c && (rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) eris_release(c);
                }
            }
        }
    } else if (tag == TAG_CELL) {
        void *c = rd_ptr(obj, 48);
        if (c) {
            wr_ptr(obj, 48, NULL);
            if ((rd_i64(c, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) == 0) {
                eris_release(c);
            }
        }
    }
}

static void cc_reset_work_locked(void) {
    for (int64_t i = 0; i < g_cc_visited_len; i++) {
        void *obj = g_cc_visited[i];
        if (!obj) continue;
        int64_t f = rd_i64(obj, OFF_FLAGS);
        wr_i64(obj, OFF_FLAGS, f & ~(int64_t)(FLAG_GC_GRAY | FLAG_GC_WHITE | FLAG_GC_IN_WORK));
        wr_i64(obj, OFF_GC_WORK_SLOT, 0);
    }
    g_cc_visited_len = 0;
    g_cc_gray_head = 0;
    g_cc_gray_len = 0;
    g_cc_black_head = 0;
    g_cc_black_len = 0;
    g_cc_scan_idx = 0;
    g_cc_collect_idx = 0;
    g_cc_abort = 0;
    g_cc_phase = CC_IDLE;
}

static void cc_unlink_root_locked(void *obj) {
    int64_t slot_p1 = rd_i64(obj, OFF_GC_ROOT_SLOT);
    if (slot_p1 > 0 && slot_p1 <= g_cc_roots_len) {
        int64_t slot = slot_p1 - 1;
        int64_t last = g_cc_roots_len - 1;
        void *moved = g_cc_roots[last];
        g_cc_roots[slot] = moved;
        if (moved && slot != last) {
            wr_i64(moved, OFF_GC_ROOT_SLOT, slot + 1);
        }
        g_cc_roots_len = last;
    }
    wr_i64(obj, OFF_GC_ROOT_SLOT, 0);
    wr_i64(obj, OFF_FLAGS, rd_i64(obj, OFF_FLAGS) & ~(int64_t)(FLAG_GC_BUFFERED | FLAG_GC_PURPLE));
}

int64_t eris_gc_step(int64_t budget) {
    if (budget <= 0) return 0;
    rt_ensure_init();
    if (g_cc_in_step) return 0;
    g_cc_in_step = 1;
    int64_t reclaimed = 0;
    eris_rt_mutex_lock(g_cc_mu);
    if (g_cc_abort) {
        cc_reset_work_locked();
    }
    int64_t rem = budget;
    while (rem > 0) {
        if (g_cc_abort) {
            cc_reset_work_locked();
            break;
        }
        if (g_cc_phase == CC_IDLE) {
            if (g_cc_roots_len <= 0) break;
            while (g_cc_roots_len > 0 && rem > 0) {
                void *root = g_cc_roots[--g_cc_roots_len];
                rem--;
                if (!root) continue;
                int64_t rf = rd_i64(root, OFF_FLAGS);
                wr_i64(root, OFF_GC_ROOT_SLOT, 0);
                wr_i64(root, OFF_FLAGS, rf & ~(int64_t)(FLAG_GC_BUFFERED | FLAG_GC_PURPLE));
                int64_t rrc = rd_i64(root, OFF_RC);
                if (rrc <= 0 || (rf & (int64_t)FLAG_GC_PURPLE) == 0 || !rt_obj_is_cycle_candidate(root)) {
                    continue;
                }
                if ((rf & (int64_t)FLAG_GC_IN_WORK) != 0) continue;
                if (!cc_vec_push(&g_cc_visited, &g_cc_visited_len, &g_cc_visited_cap, root)) { g_cc_abort = 1; break; }
                if (!cc_vec_push(&g_cc_gray_q, &g_cc_gray_len, &g_cc_gray_cap, root)) { g_cc_visited_len--; g_cc_abort = 1; break; }
                wr_i64(root, OFF_GC_WORK_SLOT, g_cc_visited_len);
                wr_i64(root, OFF_GC_TRIAL_RC, rrc);
                wr_i64(root, OFF_FLAGS, (rd_i64(root, OFF_FLAGS) & ~(int64_t)FLAG_GC_WHITE) | (int64_t)(FLAG_GC_GRAY | FLAG_GC_IN_WORK));
            }
            if (g_cc_gray_len > 0) {
                g_cc_phase = CC_MARK_GRAY;
            }
        } else if (g_cc_phase == CC_MARK_GRAY) {
            if (g_cc_gray_head >= g_cc_gray_len) {
                g_cc_gray_head = 0;
                g_cc_gray_len = 0;
                g_cc_scan_idx = 0;
                g_cc_phase = CC_SCAN;
                continue;
            }
            void *obj = g_cc_gray_q[g_cc_gray_head++];
            rem--;
            if (obj) rt_visit_children(obj, cc_mark_gray_child, NULL);
        } else if (g_cc_phase == CC_SCAN) {
            if (g_cc_scan_idx >= g_cc_visited_len) {
                g_cc_black_head = 0;
                g_cc_phase = CC_SCAN_BLACK;
                continue;
            }
            void *obj = g_cc_visited[g_cc_scan_idx++];
            rem--;
            if (!obj) continue;
            int64_t f = rd_i64(obj, OFF_FLAGS);
            if ((f & (int64_t)FLAG_GC_GRAY) != 0) {
                if (rd_i64(obj, OFF_GC_TRIAL_RC) > 0) {
                    wr_i64(obj, OFF_FLAGS, f & ~(int64_t)(FLAG_GC_GRAY | FLAG_GC_WHITE));
                    cc_vec_push(&g_cc_black_q, &g_cc_black_len, &g_cc_black_cap, obj);
                } else {
                    wr_i64(obj, OFF_FLAGS, (f & ~(int64_t)FLAG_GC_GRAY) | (int64_t)FLAG_GC_WHITE);
                }
            }
        } else if (g_cc_phase == CC_SCAN_BLACK) {
            if (g_cc_black_head >= g_cc_black_len) {
                g_cc_black_head = 0;
                g_cc_black_len = 0;
                g_cc_collect_idx = 0;
                g_cc_phase = CC_CLEAR;
                continue;
            }
            void *obj = g_cc_black_q[g_cc_black_head++];
            rem--;
            if (obj) rt_visit_children(obj, cc_scan_black_child, NULL);
        } else if (g_cc_phase == CC_CLEAR) {
            if (g_cc_collect_idx >= g_cc_visited_len) {
                g_cc_collect_idx = 0;
                g_cc_phase = CC_FREE;
                continue;
            }
            void *obj = g_cc_visited[g_cc_collect_idx++];
            rem--;
            if (!obj) continue;
            if ((rd_i64(obj, OFF_FLAGS) & (int64_t)FLAG_GC_WHITE) != 0) {
                rt_clear_white_children_and_release_external(obj);
            }
        } else if (g_cc_phase == CC_FREE) {
            if (g_cc_collect_idx >= g_cc_visited_len) {
                g_cc_last_visited += g_cc_visited_len;
                g_cc_visited_len = 0;
                g_cc_collect_idx = 0;
                g_cc_phase = CC_IDLE;
                continue;
            }
            void *obj = g_cc_visited[g_cc_collect_idx++];
            rem--;
            if (!obj) continue;
            int64_t f = rd_i64(obj, OFF_FLAGS);
            if ((f & (int64_t)FLAG_GC_WHITE) != 0) {
                if ((f & (int64_t)FLAG_GC_BUFFERED) != 0) {
                    cc_unlink_root_locked(obj);
                }
                int64_t tag = rd_i64(obj, OFF_TAG);
                if (tag == TAG_ARRAY) {
                    free(rd_ptr(obj, ARR_DATA));
                } else if (tag == TAG_MAP || tag == TAG_SET) {
                    free(rd_ptr(obj, CC_MAP_ENTRIES));
                    free(rd_ptr(obj, CC_MAP_BUCKETS));
                }
                free(obj);
                reclaimed++;
            } else {
                wr_i64(obj, OFF_FLAGS, f & ~(int64_t)(FLAG_GC_GRAY | FLAG_GC_WHITE | FLAG_GC_IN_WORK));
                wr_i64(obj, OFF_GC_WORK_SLOT, 0);
            }
        } else {
            cc_reset_work_locked();
            break;
        }
    }
    eris_rt_mutex_unlock(g_cc_mu);
    g_cc_in_step = 0;
    return reclaimed;
}

int64_t eris_gc_step_paced(int64_t budget, int64_t max_pause_us) {
    if (budget <= 0) return 0;
    rt_ensure_init();
    int64_t t0 = cc_now_us();
    int64_t total = 0;
    int64_t rem = budget;
    while (rem > 0) {
        int64_t chunk = rem > 64 ? 64 : rem;
        total += eris_gc_step(chunk);
        rem -= chunk;
        eris_rt_mutex_lock(g_cc_mu);
        int64_t idle = (g_cc_phase == CC_IDLE && g_cc_roots_len <= 0) ? 1 : 0;
        eris_rt_mutex_unlock(g_cc_mu);
        if (idle) break;
        if (max_pause_us > 0 && t0 > 0) {
            int64_t elapsed = cc_now_us() - t0;
            if (elapsed >= max_pause_us) break;
        }
    }
    int64_t elapsed_final = t0 > 0 ? (cc_now_us() - t0) : 0;
    if (elapsed_final < 0) elapsed_final = 0;
    eris_rt_mutex_lock(g_cc_mu);
    g_cc_last_pause_us = elapsed_final;
    g_cc_last_reclaimed = total;
    eris_rt_mutex_unlock(g_cc_mu);
    return total;
}

int64_t eris_gc_collect(void) {
    rt_ensure_init();
    int64_t t0 = cc_now_us();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    int32_t paced = (g_cc_step_budget > 0 || g_cc_target_fps > 0 || g_cc_max_pause_us > 0) ? 1 : 0;
    eris_rt_mutex_unlock(g_cc_mu);
    int64_t total = 0;
    g_cc_last_visited = 0;
    while (g_cc_phase != CC_IDLE || g_cc_roots_len > 0) {
        total += eris_gc_step(65536);
        if (g_cc_phase == CC_IDLE && g_cc_roots_len <= 0) break;
    }
    int64_t elapsed_final = t0 > 0 ? (cc_now_us() - t0) : 0;
    if (elapsed_final < 0) elapsed_final = 0;
    eris_rt_mutex_lock(g_cc_mu);
    g_cc_last_pause_us = elapsed_final;
    g_cc_last_reclaimed = total;
    if (total > 0 && total * 4 >= g_cc_last_visited) {
        g_cc_threshold = g_cc_min_threshold;
    } else {
        int64_t grown = paced
            ? (g_cc_threshold + (g_cc_threshold / 4) + 1)
            : (g_cc_threshold * 2);
        int64_t next = (!paced && g_cc_last_visited > grown) ? g_cc_last_visited : grown;
        if (next < g_cc_min_threshold) next = g_cc_min_threshold;
        if (next > g_cc_max_threshold) next = g_cc_max_threshold;
        g_cc_threshold = next;
    }
    eris_rt_mutex_unlock(g_cc_mu);
    return total;
}

static void cc_buffer_root(void *obj) {
    if (g_cc_in_step) return;
    if (!rt_obj_is_cycle_candidate(obj)) return;
    rt_ensure_init();
    int64_t should_step = 0;
    eris_rt_mutex_lock(g_cc_mu);
    int64_t flags = rd_i64(obj, OFF_FLAGS);
    if ((flags & (int64_t)FLAG_GC_BUFFERED) == 0) {
        int64_t slot = g_cc_roots_len;
        if (cc_vec_push(&g_cc_roots, &g_cc_roots_len, &g_cc_roots_cap, obj)) {
            wr_i64(obj, OFF_GC_ROOT_SLOT, slot + 1);
            wr_i64(obj, OFF_FLAGS, flags | (int64_t)(FLAG_GC_BUFFERED | FLAG_GC_PURPLE));
        }
    } else if ((flags & (int64_t)FLAG_GC_PURPLE) == 0) {
        wr_i64(obj, OFF_FLAGS, flags | (int64_t)FLAG_GC_PURPLE);
    }
    cc_load_env_config_once();
    int64_t step_budget = 0;
    int64_t pause_cap_us = 0;
    int64_t roots_now = g_cc_roots_len;
    int64_t eff_budget = cc_effective_step_budget();
    int64_t eff_pause = cc_effective_pause_cap_us();
    int32_t paced_mode = (eff_budget > 0 || g_cc_max_pause_us > 0 || g_cc_target_fps > 0) ? 1 : 0;
    if (roots_now >= g_cc_max_threshold * 2) {
        if (g_cc_max_pause_us > 0 && g_cc_step_budget >= 0) {
            should_step = 1;
            step_budget = eff_budget > 0 ? eff_budget : 512;
            pause_cap_us = eff_pause;
        } else {
            should_step = 2; /* hard cap fallback to full collect */
        }
    } else if (roots_now >= g_cc_threshold) {
        if (paced_mode && g_cc_step_budget >= 0) {
            should_step = 1;
            step_budget = eff_budget > 0 ? eff_budget : 256;
            if (step_budget < 64) step_budget = 64;
            if (step_budget > 2048) step_budget = 2048;
            pause_cap_us = eff_pause;
        } else {
            should_step = 2; /* default safe synchronous collect when pacing disabled */
        }
    } else if (g_cc_phase != CC_IDLE && (roots_now & 63) == 0 && paced_mode && g_cc_step_budget >= 0) {
        should_step = 1;
        step_budget = eff_budget > 0 ? eff_budget : 256;
        if (step_budget < 64) step_budget = 64;
        if (step_budget > 1024) step_budget = 1024;
        pause_cap_us = eff_pause;
    }
    eris_rt_mutex_unlock(g_cc_mu);
    if (should_step == 2) {
        eris_gc_collect();
    } else if (should_step == 1) {
        eris_gc_step_paced(step_budget, pause_cap_us);
    }
}

void eris_cc_buffer_root(void *obj) {
    if (!obj) return;
    int64_t rf = rd_i64(obj, OFF_FLAGS);
    if ((rf & (int64_t)(FLAG_SLAB_CHILD | FLAG_SSO_SLOT)) == 0 && rt_obj_is_cycle_candidate(obj)) {
        cc_buffer_root(obj);
    }
}

void eris_gc_set_threshold(int64_t min_roots, int64_t max_roots) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    if (min_roots < 64) min_roots = 64;
    if (max_roots < min_roots) max_roots = min_roots;
    g_cc_min_threshold = min_roots;
    g_cc_max_threshold = max_roots;
    if (g_cc_threshold < min_roots) g_cc_threshold = min_roots;
    if (g_cc_threshold > max_roots) g_cc_threshold = max_roots;
    eris_rt_mutex_unlock(g_cc_mu);
}

void eris_gc_set_step_budget(int64_t budget) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    g_cc_step_budget = budget;
    eris_rt_mutex_unlock(g_cc_mu);
}

void eris_gc_set_target_fps(int64_t fps) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    g_cc_target_fps = (fps > 0 && fps <= 1000) ? fps : 0;
    eris_rt_mutex_unlock(g_cc_mu);
}

void eris_gc_set_max_pause_us(int64_t max_pause_us) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    g_cc_max_pause_us = max_pause_us > 0 ? max_pause_us : 0;
    eris_rt_mutex_unlock(g_cc_mu);
}

void eris_gc_configure(
    int64_t min_roots,
    int64_t max_roots,
    int64_t step_budget,
    int64_t target_fps,
    int64_t max_pause_us
) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    if (min_roots < 64) min_roots = 64;
    if (max_roots < min_roots) max_roots = min_roots;
    g_cc_min_threshold = min_roots;
    g_cc_max_threshold = max_roots;
    if (g_cc_threshold < min_roots) g_cc_threshold = min_roots;
    if (g_cc_threshold > max_roots) g_cc_threshold = max_roots;
    g_cc_step_budget = step_budget;
    g_cc_target_fps = (target_fps > 0 && target_fps <= 1000) ? target_fps : 0;
    g_cc_max_pause_us = max_pause_us > 0 ? max_pause_us : 0;
    eris_rt_mutex_unlock(g_cc_mu);
}

int64_t eris_gc_tick_frame(int64_t frame_time_us) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    int64_t fps = g_cc_target_fps;
    int64_t pending = (g_cc_phase != CC_IDLE || g_cc_roots_len > 0) ? 1 : 0;
    int64_t roots_now = g_cc_roots_len;
    int64_t base_budget = cc_effective_step_budget();
    if (base_budget <= 0) base_budget = 256;
    int64_t max_thresh = g_cc_max_threshold;
    int64_t pause_cap = cc_effective_pause_cap_us();
    eris_rt_mutex_unlock(g_cc_mu);
    if (!pending) return 0;
    int64_t budget = base_budget;
    if (fps > 0 && frame_time_us > 0) {
        int64_t target_us = 1000000LL / fps;
        if (frame_time_us >= target_us) {
            if (roots_now < max_thresh) return 0; /* skip non-urgent GC on over-budget frame */
            budget = 64;
            if (pause_cap <= 0 || pause_cap > 250) pause_cap = 250;
        } else {
            int64_t slack_pct = ((target_us - frame_time_us) * 100) / target_us;
            budget = (base_budget * (slack_pct + 25)) / 100;
            if (budget < 64) budget = 64;
            if (budget > 2048) budget = 2048;
        }
    }
    return eris_gc_step_paced(budget, pause_cap);
}

int64_t eris_gc_get_max_pause_us(void) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    int64_t v = g_cc_max_pause_us;
    eris_rt_mutex_unlock(g_cc_mu);
    return v;
}

int64_t eris_gc_get_last_pause_us(void) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    int64_t v = g_cc_last_pause_us;
    eris_rt_mutex_unlock(g_cc_mu);
    return v;
}

int64_t eris_gc_get_last_reclaimed(void) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    int64_t v = g_cc_last_reclaimed;
    eris_rt_mutex_unlock(g_cc_mu);
    return v;
}

int64_t eris_gc_get_roots_len(void) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    int64_t n = g_cc_roots_len;
    eris_rt_mutex_unlock(g_cc_mu);
    return n;
}

int64_t eris_gc_get_threshold(void) {
    rt_ensure_init();
    eris_rt_mutex_lock(g_cc_mu);
    cc_load_env_config_once();
    int64_t t = g_cc_threshold;
    eris_rt_mutex_unlock(g_cc_mu);
    return t;
}

void eris_release(void *obj) {
    if (!obj) return;
    int64_t rc = eris_rt_rc_dec(obj);
    if (rc != 0) {
        if (rc > 0 && !g_cc_in_step) {
            int64_t rf = rd_i64(obj, OFF_FLAGS);
            if ((rf & (int64_t)(FLAG_SLAB_CHILD | FLAG_SSO_SLOT)) == 0 && rt_obj_is_cycle_candidate(obj)) {
                cc_buffer_root(obj);
            }
        }
        return;
    }
    int64_t flags = rd_i64(obj, OFF_FLAGS);
    if ((flags & (int64_t)FLAG_SLAB_CHILD) != 0) {
        void *owner = rd_ptr(obj, OFF_SLAB_OWNER);
        eris_release(owner);
        return;
    }
    int64_t tag = rd_i64(obj, OFF_TAG);
    if (tag == TAG_STRING && (flags & (int64_t)FLAG_SSO_SLOT) != 0) {
        if (g_sso_free_count < SSO_POOL_MAX) {
            wr_ptr(obj, 0, g_sso_free_head);
            g_sso_free_head = obj;
            g_sso_free_count++;
            return;
        }
        free(obj);
        return;
    }
    if ((flags & (int64_t)(FLAG_GC_BUFFERED | FLAG_GC_IN_WORK)) != 0) {
        if (!g_cc_in_step) {
            rt_ensure_init();
            eris_rt_mutex_lock(g_cc_mu);
        }
        int64_t f2 = rd_i64(obj, OFF_FLAGS);
        if ((f2 & (int64_t)FLAG_GC_BUFFERED) != 0) {
            cc_unlink_root_locked(obj);
        }
        if ((f2 & (int64_t)FLAG_GC_IN_WORK) != 0) {
            int64_t wp1 = rd_i64(obj, OFF_GC_WORK_SLOT);
            if (wp1 > 0 && wp1 <= g_cc_visited_len && g_cc_visited[wp1 - 1] == obj) {
                g_cc_visited[wp1 - 1] = NULL;
            }
            wr_i64(obj, OFF_GC_WORK_SLOT, 0);
            wr_i64(obj, OFF_FLAGS, rd_i64(obj, OFF_FLAGS) & ~(int64_t)FLAG_GC_IN_WORK);
            if (!g_cc_in_step) {
                g_cc_abort = 1;
            }
        }
        if (!g_cc_in_step) {
            eris_rt_mutex_unlock(g_cc_mu);
        }
    }
    if (tag == TAG_STRUCT) {
        void *desc = rd_ptr(obj, STRUCT_DESC);
        if (desc) {
            int64_t n = rd_i64(desc, 16);
            for (int64_t i = 0; i < n; i++) {
                int64_t off = rd_i64(desc, 24 + (size_t)i * 8);
                eris_release(rd_ptr(obj, (size_t)off));
            }
        }
    } else if (tag == TAG_ARRAY) {
        void *data = rd_ptr(obj, ARR_DATA);
        if ((flags & (int64_t)FLAG_LAZY_SPLIT) != 0) {
            ErisSplitView *v = (ErisSplitView *)data;
            rt_free_split_view(v);
            free(obj);
            return;
        }
        int64_t len = rd_i64(obj, ARR_LEN);
        uint64_t ek = (uint64_t)rd_i64(obj, ARR_EKIND);
        int64_t esize = rd_i64(obj, ARR_ESIZE);
        if (data && len > 0) {
            if (ek == EK_HEAP_PTR) {
                void **slots = (void **)data;
                for (int64_t i = 0; i < len; i++) {
                    eris_release(slots[i]);
                }
            } else if (rt_is_heap_ek(ek)) {
                const uint8_t *bytes = (const uint8_t *)data;
                size_t stride = esize > 0 ? (size_t)esize : ((ek & 256ULL) ? 16U : 8U);
                if (ek & 256ULL) {
                    for (int64_t i = 0; i < len; i++) {
                        const uint8_t *slot = bytes + (size_t)i * stride;
                        if (slot[0] != 0) {
                            void *p = NULL;
                            memcpy(&p, slot + 8, sizeof(p));
                            eris_release(p);
                        }
                    }
                } else {
                    for (int64_t i = 0; i < len; i++) {
                        const uint8_t *slot = bytes + (size_t)i * stride;
                        void *p = NULL;
                        memcpy(&p, slot, sizeof(p));
                        eris_release(p);
                    }
                }
            }
        }
        free(data);
    } else if (tag == TAG_ERROR) {
        eris_release(rd_ptr(obj, ERR_MSG));
        eris_release(rd_ptr(obj, ERR_STACK));
    } else if (tag == TAG_MAP || tag == TAG_SET) {
        rt_release_map_or_set(obj);
    } else if (tag == TAG_IFACE) {
        eris_release(rd_ptr(obj, 48));
    } else if (tag == TAG_UNION) {
        eris_release(rd_ptr(obj, 56));
    } else if (tag == TAG_CELL) {
        eris_release(rd_ptr(obj, 48));
    } else if (tag == TAG_JSON) {
        rt_release_json(obj);
    } else if (tag == TAG_PROMISE) {
        rt_release_promise(obj);
    } else if (tag == TAG_CHANNEL) {
        rt_release_channel(obj);
    }
    free(obj);
}

/* ---- Structs ---- */
void *eris_struct_new(void *desc) {
    int64_t size = desc ? rd_i64(desc, 0) : STRUCT_FIELDS;
    if (size < STRUCT_FIELDS) size = STRUCT_FIELDS;
    void *obj = rt_alloc_obj((size_t)size, TAG_STRUCT);
    wr_ptr(obj, STRUCT_DESC, desc);
    return obj;
}

int64_t eris_struct_class_id(void *obj) {
    if (!obj) return 0;
    void *desc = rd_ptr(obj, STRUCT_DESC);
    return desc ? rd_i64(desc, 8) : 0;
}

/* ---- Strings (with SSO) ---- */
static void *rt_alloc_str(int64_t cap) {
    if (cap < 0) cap = 0;
    if (cap <= SSO_MAX_CAP) {
        void *p = NULL;
        if (g_sso_free_head) {
            p = g_sso_free_head;
            g_sso_free_head = rd_ptr(p, 0);
            g_sso_free_count--;
        } else {
            p = malloc(SSO_ALLOC_SIZE);
            if (!p) {
                eris_oom_abort("rt_alloc_str_sso", SSO_ALLOC_SIZE);
            }
        }
        wr_i64(p, OFF_RC, 1);
        wr_i64(p, OFF_TAG, TAG_STRING);
        wr_i64(p, 16, 0);
        wr_i64(p, 24, 0);
        wr_i64(p, 32, 0);
        wr_i64(p, OFF_FLAGS, (int64_t)FLAG_SSO_SLOT);
        wr_i64(p, STR_CAP, SSO_MAX_CAP);
        return p;
    }
    void *p = malloc(STR_BYTES + (size_t)cap + 1);
    if (!p) {
        eris_oom_abort("rt_alloc_str", STR_BYTES + (size_t)cap + 1);
    }
    wr_i64(p, OFF_RC, 1);
    wr_i64(p, OFF_TAG, TAG_STRING);
    wr_i64(p, 16, 0);
    wr_i64(p, 24, 0);
    wr_i64(p, 32, 0);
    wr_i64(p, OFF_FLAGS, 0);
    wr_i64(p, STR_CAP, cap);
    return p;
}

void *eris_str_new(const uint8_t *ptr, int64_t len) {
    if (len <= 0) {
        rt_ensure_init();
        return g_empty_str;
    }
    if (ptr && len == 1 && ptr[0] < 128) {
        rt_ensure_init();
        return g_ascii1_str[ptr[0]];
    }
    void *obj = rt_alloc_str(len);
    wr_i64(obj, STR_LEN, len);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    if (ptr && len > 0) memcpy(dst, ptr, (size_t)len);
    dst[len] = 0;
    return obj;
}

void *eris_str_concat(const uint8_t *a, int64_t alen, const uint8_t *b, int64_t blen) {
    if (alen < 0) alen = 0;
    if (blen < 0) blen = 0;
    int64_t total = alen + blen;
    if (total <= 0) {
        rt_ensure_init();
        return g_empty_str;
    }
    if (total == 1) {
        uint8_t ch = 255;
        if (alen == 1 && a) ch = a[0];
        else if (blen == 1 && b) ch = b[0];
        if (ch < 128) {
            rt_ensure_init();
            return g_ascii1_str[ch];
        }
    }
    void *obj = rt_alloc_str(total);
    wr_i64(obj, STR_LEN, total);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    if (a && alen > 0) memcpy(dst, a, (size_t)alen);
    if (b && blen > 0) memcpy(dst + alen, b, (size_t)blen);
    dst[total] = 0;
    return obj;
}

void *eris_str_append(void *old_obj, const uint8_t *b, int64_t blen) {
    if (blen < 0) blen = 0;
    if (old_obj && rd_i64(old_obj, OFF_TAG) == TAG_STRING &&
        rd_i64(old_obj, OFF_RC) == 1 && (rd_i64(old_obj, OFF_FLAGS) & (int64_t)(FLAG_SHARED | FLAG_SLAB_CHILD)) == 0) {
        int64_t alen = rd_i64(old_obj, STR_LEN);
        int64_t cap = rd_i64(old_obj, STR_CAP);
        uint8_t *old_bytes = (uint8_t *)old_obj + STR_BYTES;
        int b_aliases = (b && blen > 0 && b >= old_bytes && b < old_bytes + alen);
        if (!b_aliases) {
            if (blen == 0) return old_obj;
            if (blen > INT64_MAX - alen - (int64_t)STR_BYTES - 1) {
                eris_oom_abort("eris_str_append_overflow", 0);
            }
            int64_t total = alen + blen;
            if (total <= cap) {
                if (b) memcpy(old_bytes + alen, b, (size_t)blen);
                old_bytes[total] = 0;
                wr_i64(old_obj, STR_LEN, total);
                return old_obj;
            }
            int64_t new_cap = cap < 64 ? 64 : (cap > INT64_MAX / 2 ? total : cap * 2);
            if (new_cap < total) new_cap = total;
            if (new_cap > INT64_MAX - (int64_t)STR_BYTES - 1) new_cap = total;
            void *grown = realloc(old_obj, STR_BYTES + (size_t)new_cap + 1);
            if (!grown) {
                eris_oom_abort("eris_str_append", STR_BYTES + (size_t)new_cap + 1);
            }
            int64_t gf = rd_i64(grown, OFF_FLAGS);
            if ((gf & (int64_t)FLAG_SSO_SLOT) != 0) {
                wr_i64(grown, OFF_FLAGS, gf & ~(int64_t)FLAG_SSO_SLOT);
            }
            uint8_t *dst = (uint8_t *)grown + STR_BYTES;
            if (b) memcpy(dst + alen, b, (size_t)blen);
            dst[total] = 0;
            wr_i64(grown, STR_LEN, total);
            wr_i64(grown, STR_CAP, new_cap);
            return grown;
        }
    }
    const uint8_t *a = old_obj ? ((const uint8_t *)old_obj + STR_BYTES) : NULL;
    int64_t alen = old_obj ? rd_i64(old_obj, STR_LEN) : 0;
    void *out = eris_str_concat(a, alen, b, blen);
    eris_release(old_obj);
    return out;
}

uint8_t eris_str_eq(const uint8_t *a, int64_t alen, const uint8_t *b, int64_t blen) {
    if (alen != blen) return 0;
    if (alen <= 0) return 1;
    if (a == b) return 1;
    return memcmp(a, b, (size_t)alen) == 0 ? 1 : 0;
}

int32_t eris_str_cmp(const uint8_t *a, int64_t alen, const uint8_t *b, int64_t blen) {
    int64_t m = alen < blen ? alen : blen;
    if (m > 0) {
        int c = memcmp(a, b, (size_t)m);
        if (c != 0) return c < 0 ? -1 : 1;
    }
    return alen < blen ? -1 : (alen > blen ? 1 : 0);
}

void *eris_i64_to_string(int64_t v) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%lld", (long long)v);
    return eris_str_new((const uint8_t *)buf, n);
}

void *eris_u64_to_string(uint64_t v) {
    char buf[32];
    int n = snprintf(buf, sizeof(buf), "%llu", (unsigned long long)v);
    return eris_str_new((const uint8_t *)buf, n);
}

void *eris_f64_to_string(double v) {
    char buf[64];
    int n;
    if (isnan(v)) {
        memcpy(buf, "NaN", 3); n = 3;
    } else if (isinf(v)) {
        const char *s = signbit(v) ? "-Infinity" : "Infinity";
        n = (int)strlen(s); memcpy(buf, s, (size_t)n);
    } else if (v == 0.0) {
        const char *s = signbit(v) ? "-0" : "0";
        n = (int)strlen(s); memcpy(buf, s, (size_t)n);
    } else {
        n = snprintf(buf, sizeof(buf), "%.15g", v);
    }
    return eris_str_new((const uint8_t *)buf, n);
}

static int64_t utf8_char_count(const uint8_t *s, int64_t len) {
    int64_t c = 0;
    for (int64_t i = 0; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) c++;
    }
    return c;
}

static int64_t utf8_char_to_byte(const uint8_t *s, int64_t len, int64_t cidx) {
    if (cidx <= 0) return 0;
    int64_t c = 0;
    for (int64_t i = 0; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) {
            if (c == cidx) return i;
            c++;
        }
    }
    return len;
}

static int64_t utf8_byte_to_char(const uint8_t *s, int64_t bidx) {
    int64_t c = 0;
    for (int64_t i = 0; i < bidx; i++) {
        if ((s[i] & 0xC0) != 0x80) c++;
    }
    return c;
}

static int64_t utf8_decode_one(const uint8_t *s, int64_t len, int64_t pos, int64_t *step_out) {
    uint8_t b0 = s[pos];
    if ((b0 & 0x80) == 0) { if (step_out) *step_out = 1; return b0; }
    if ((b0 & 0xE0) == 0xC0 && pos + 1 < len) {
        if (step_out) *step_out = 2;
        return ((int64_t)(b0 & 0x1F) << 6) | (int64_t)(s[pos + 1] & 0x3F);
    }
    if ((b0 & 0xF0) == 0xE0 && pos + 2 < len) {
        if (step_out) *step_out = 3;
        return ((int64_t)(b0 & 0x0F) << 12) | ((int64_t)(s[pos + 1] & 0x3F) << 6) | (int64_t)(s[pos + 2] & 0x3F);
    }
    if ((b0 & 0xF8) == 0xF0 && pos + 3 < len) {
        if (step_out) *step_out = 4;
        return ((int64_t)(b0 & 0x07) << 18) | ((int64_t)(s[pos + 1] & 0x3F) << 12) |
               ((int64_t)(s[pos + 2] & 0x3F) << 6) | (int64_t)(s[pos + 3] & 0x3F);
    }
    if (step_out) *step_out = 1;
    return 0xFFFD;
}

void eris_str_slice(const uint8_t *ptr, int64_t len, int64_t start, uint8_t has_start,
                    int64_t end, uint8_t has_end, const uint8_t **out_p, int64_t *out_l) {
    /* Fast path: non-negative explicit bounds — single forward scan stopping at `end`. */
    if (has_start && has_end && start >= 0 && end >= start) {
        int64_t bs = 0, be = len, c = 0;
        int64_t i = 0;
        for (; i < len && c < start; i++) {
            if ((ptr[i] & 0xC0) != 0x80) c++;
        }
        /* Rewind to start of the char boundary we landed on */
        while (i < len && (ptr[i] & 0xC0) == 0x80) i++;
        bs = i;
        if (c < start) { *out_p = ptr + len; *out_l = 0; return; }
        for (; i < len && c < end; i++) {
            if ((ptr[i] & 0xC0) != 0x80) c++;
        }
        while (i < len && (ptr[i] & 0xC0) == 0x80) i++;
        be = i;
        *out_p = ptr + bs;
        *out_l = be - bs;
        return;
    }
    int64_t clen = utf8_char_count(ptr, len);
    int64_t s = has_start ? start : 0;
    int64_t e = has_end ? end : clen;
    if (s < 0) s = clen + s;
    if (e < 0) e = clen + e;
    if (s < 0) s = 0;
    if (s > clen) s = clen;
    if (e < s) e = s;
    if (e > clen) e = clen;
    int64_t bs = utf8_char_to_byte(ptr, len, s);
    int64_t be = bs + utf8_char_to_byte(ptr + bs, len - bs, e - s);
    *out_p = ptr + bs;
    *out_l = be - bs;
}

int64_t eris_str_index_of(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    if (nlen <= 0) return 0;
    if (nlen > slen) return -1;
    const uint8_t *p = s;
    const uint8_t *end = s + (slen - nlen) + 1;
    uint8_t first = n[0];
    while (p < end) {
        const uint8_t *hit = (const uint8_t *)memchr(p, first, (size_t)(end - p));
        if (!hit) return -1;
        if (nlen == 1 || memcmp(hit + 1, n + 1, (size_t)(nlen - 1)) == 0) {
            return utf8_byte_to_char(s, (int64_t)(hit - s));
        }
        p = hit + 1;
    }
    return -1;
}

uint8_t eris_str_includes(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    return eris_str_index_of(s, slen, n, nlen) >= 0 ? 1 : 0;
}

uint8_t eris_str_starts_with(const uint8_t *s, int64_t slen, const uint8_t *p, int64_t plen) {
    if (plen > slen) return 0;
    return plen <= 0 || memcmp(s, p, (size_t)plen) == 0 ? 1 : 0;
}

uint8_t eris_str_ends_with(const uint8_t *s, int64_t slen, const uint8_t *p, int64_t plen) {
    if (plen > slen) return 0;
    return plen <= 0 || memcmp(s + slen - plen, p, (size_t)plen) == 0 ? 1 : 0;
}

void *eris_str_trim(const uint8_t *s, int64_t len) {
    int64_t a = 0, b = len;
    while (a < b && isspace((unsigned char)s[a])) a++;
    while (b > a && isspace((unsigned char)s[b - 1])) b--;
    return eris_str_new(s + a, b - a);
}

void *eris_str_trim_start(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    int64_t a = 0;
    while (a < len && isspace((unsigned char)s[a])) a++;
    return eris_str_new(s + a, len - a);
}

void *eris_str_trim_end(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    int64_t b = len;
    while (b > 0 && isspace((unsigned char)s[b - 1])) b--;
    return eris_str_new(s, b);
}

void *eris_str_repeat(const uint8_t *s, int64_t len, int64_t count) {
    if (!s || len <= 0 || count <= 0) return eris_str_new(NULL, 0);
    if (count == 1) return eris_str_new(s, len);
    if (len > INT64_MAX / count) {
        fputs("panic: string repeat overflow\n", stderr);
        fflush(stderr);
        exit(1);
    }
    int64_t total = len * count;
    void *obj = rt_alloc_str(total);
    wr_i64(obj, STR_LEN, total);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    if (len == 1) {
        memset(dst, s[0], (size_t)total);
    } else {
        for (int64_t i = 0; i < count; i++) {
            memcpy(dst + i * len, s, (size_t)len);
        }
    }
    dst[total] = 0;
    return obj;
}

void *eris_str_pad(const uint8_t *s, int64_t len, int64_t target_chars,
                   const uint8_t *pad, int64_t padlen, uint8_t at_start) {
    if (!s) { s = (const uint8_t *)""; len = 0; }
    int64_t cur_chars = utf8_char_count(s, len);
    if (target_chars <= cur_chars) return eris_str_new(s, len);
    if (!pad || padlen <= 0) {
        pad = (const uint8_t *)" ";
        padlen = 1;
    }
    int64_t need_chars = target_chars - cur_chars;
    int64_t pad_chars = utf8_char_count(pad, padlen);
    if (pad_chars <= 0) return eris_str_new(s, len);
    int64_t full_reps = need_chars / pad_chars;
    int64_t rem_chars = need_chars % pad_chars;
    int64_t rem_bytes = rem_chars > 0 ? utf8_char_to_byte(pad, padlen, rem_chars) : 0;
    int64_t fill_bytes = full_reps * padlen + rem_bytes;
    int64_t total = len + fill_bytes;
    void *obj = rt_alloc_str(total);
    wr_i64(obj, STR_LEN, total);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    uint8_t *p_out = at_start ? dst : (dst + len);
    if (at_start) {
        if (len > 0) memcpy(dst + fill_bytes, s, (size_t)len);
    } else {
        if (len > 0) memcpy(dst, s, (size_t)len);
    }
    int64_t pos = 0;
    for (int64_t i = 0; i < full_reps; i++) {
        memcpy(p_out + pos, pad, (size_t)padlen);
        pos += padlen;
    }
    if (rem_bytes > 0) {
        memcpy(p_out + pos, pad, (size_t)rem_bytes);
    }
    dst[total] = 0;
    return obj;
}

int64_t eris_str_last_index_of(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    if (!s || slen < 0) return -1;
    if (!n || nlen <= 0) return utf8_char_count(s, slen);
    if (nlen > slen) return -1;
    for (int64_t i = slen - nlen; i >= 0; i--) {
        if (s[i] == n[0] && (nlen == 1 || memcmp(s + i + 1, n + 1, (size_t)(nlen - 1)) == 0)) {
            return utf8_byte_to_char(s, i);
        }
    }
    return -1;
}

void *eris_str_case(const uint8_t *s, int64_t len, uint8_t upper) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    if (len == 1 && s[0] < 128) {
        uint8_t c = upper ? (uint8_t)toupper(s[0]) : (uint8_t)tolower(s[0]);
        return eris_str_new(&c, 1);
    }
    void *obj = rt_alloc_str(len);
    wr_i64(obj, STR_LEN, len);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    for (int64_t i = 0; i < len; i++) {
        dst[i] = upper ? (uint8_t)toupper(s[i]) : (uint8_t)tolower(s[i]);
    }
    dst[len] = 0;
    return obj;
}

void *eris_str_char_at(const uint8_t *s, int64_t len, int64_t idx) {
    if (idx < 0) return eris_str_new(NULL, 0);
    int64_t clen = utf8_char_count(s, len);
    if (idx >= clen) return eris_str_new(NULL, 0);
    int64_t bs = utf8_char_to_byte(s, len, idx);
    int64_t step = 1;
    (void)utf8_decode_one(s, len, bs, &step);
    return eris_str_new(s + bs, step);
}

int64_t eris_str_code_point_at(const uint8_t *s, int64_t len, int64_t idx) {
    if (idx < 0) return -1;
    int64_t clen = utf8_char_count(s, len);
    if (idx >= clen) return -1;
    int64_t bs = utf8_char_to_byte(s, len, idx);
    return utf8_decode_one(s, len, bs, NULL);
}

void eris_throw_error(const uint8_t *msg, int64_t len);
void *eris_str_from_code_point(int64_t cp) {
    if (cp < 0 || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF)) {
        char ebuf[128];
        int en = snprintf(ebuf, sizeof(ebuf),
                          "String.fromCodePoint: %lld is not a valid Unicode code point",
                          (long long)cp);
        eris_throw_error((const uint8_t *)ebuf, en);
    }
    uint8_t buf[4];
    int64_t n = 0;
    if (cp <= 0x7F) {
        buf[0] = (uint8_t)cp; n = 1;
    } else if (cp <= 0x7FF) {
        buf[0] = (uint8_t)(0xC0 | (cp >> 6));
        buf[1] = (uint8_t)(0x80 | (cp & 0x3F)); n = 2;
    } else if (cp <= 0xFFFF) {
        buf[0] = (uint8_t)(0xE0 | (cp >> 12));
        buf[1] = (uint8_t)(0x80 | ((cp >> 6) & 0x3F));
        buf[2] = (uint8_t)(0x80 | (cp & 0x3F)); n = 3;
    } else {
        buf[0] = (uint8_t)(0xF0 | (cp >> 18));
        buf[1] = (uint8_t)(0x80 | ((cp >> 12) & 0x3F));
        buf[2] = (uint8_t)(0x80 | ((cp >> 6) & 0x3F));
        buf[3] = (uint8_t)(0x80 | (cp & 0x3F)); n = 4;
    }
    return eris_str_new(buf, n);
}

/* ---- C string & UTF-8 bridges ---- */
char *eris_string_to_cstr(const uint8_t *ptr, int64_t len) {
    if (len < 0) len = 0;
    char *buf = (char *)malloc((size_t)len + 1);
    if (!buf) return NULL;
    if (ptr && len > 0) memcpy(buf, ptr, (size_t)len);
    buf[len] = '\0';
    return buf;
}

char *eris_std_c_to_cstr(void *str_obj) {
    if (!str_obj) return eris_string_to_cstr(NULL, 0);
    return eris_string_to_cstr((const uint8_t *)str_obj + STR_BYTES, rd_i64(str_obj, STR_LEN));
}

void eris_free_cstr(char *p) {
    free(p);
}

void *eris_cstr_to_string(const char *p) {
    if (!p) return eris_str_new(NULL, 0);
    return eris_str_new((const uint8_t *)p, (int64_t)strlen(p));
}

/* ---- Arrays ---- */
static void *rt_array_new_cap(int64_t cap, int64_t esize, int64_t ekind) {
    if (cap < 0) cap = 0;
    if (esize < 1) esize = 8;
    void *obj = rt_alloc_obj(ARR_SIZE, TAG_ARRAY);
    void *data = cap > 0 ? calloc((size_t)cap, (size_t)esize) : NULL;
    wr_i64(obj, ARR_LEN, 0);
    wr_i64(obj, ARR_CAP, cap);
    wr_i64(obj, ARR_ESIZE, esize);
    wr_i64(obj, ARR_EKIND, ekind);
    wr_ptr(obj, ARR_DATA, data);
    return obj;
}

void *eris_array_new(int64_t esize, int64_t ekind) {
    return rt_array_new_cap(0, esize, ekind);
}

void eris_array_materialize(void *arr) {
    if (!arr || (rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) == 0) return;
    ErisSplitView *v = (ErisSplitView *)rd_ptr(arr, ARR_DATA);
    int64_t nparts = rd_i64(arr, ARR_LEN);
    if (!v || nparts <= 0) {
        rt_free_split_view(v);
        wr_ptr(arr, ARR_DATA, NULL);
        wr_i64(arr, ARR_CAP, 0);
        wr_i64(arr, OFF_FLAGS, rd_i64(arr, OFF_FLAGS) & ~(int64_t)FLAG_LAZY_SPLIT);
        return;
    }
    void **slots = (void **)malloc((size_t)nparts * sizeof(void *));
    if (!slots) { eris_oom_abort("eris_split_slots", (size_t)nparts * sizeof(void *)); }
    size_t slab_hdr = 48U;
    size_t slab_bytes = slab_hdr;
    for (int64_t i = 0; i < nparts; i++) {
        size_t seglen = (size_t)((v->offs[i + 1] - 1U) - v->offs[i]);
        slab_bytes += (STR_BYTES + seglen + 1U + 7U) & ~(size_t)7U;
    }
    uint8_t *slab = (uint8_t *)malloc(slab_bytes);
    if (!slab) { free(slots); eris_oom_abort("eris_split_slab", slab_bytes); }
    memset(slab, 0, slab_hdr);
    wr_i64(slab, OFF_RC, nparts);
    wr_i64(slab, OFF_TAG, TAG_SLAB);
    wr_i64(slab, OFF_FLAGS, 0);
    uint8_t *cur = slab + slab_hdr;
    for (int64_t i = 0; i < nparts; i++) {
        uint32_t st = v->offs[i];
        size_t seglen = (size_t)((v->offs[i + 1] - 1U) - st);
        wr_i64(cur, OFF_RC, 1);
        wr_i64(cur, OFF_TAG, TAG_STRING);
        wr_ptr(cur, OFF_SLAB_OWNER, slab);
        wr_i64(cur, OFF_FLAGS, (int64_t)FLAG_SLAB_CHILD);
        wr_i64(cur, STR_LEN, (int64_t)seglen);
        wr_i64(cur, STR_CAP, (int64_t)seglen);
        if (seglen > 0) memcpy(cur + STR_BYTES, v->buf + st, seglen);
        cur[STR_BYTES + seglen] = 0;
        slots[i] = cur;
        cur += (STR_BYTES + seglen + 1U + 7U) & ~(size_t)7U;
    }
    rt_free_split_view(v);
    wr_ptr(arr, ARR_DATA, slots);
    wr_i64(arr, ARR_CAP, nparts);
    wr_i64(arr, OFF_FLAGS, rd_i64(arr, OFF_FLAGS) & ~(int64_t)FLAG_LAZY_SPLIT);
}

int64_t eris_array_count_true(void *arr, int64_t start, int64_t end, uint8_t inclusive) {
    if (!arr) return 0;
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    const uint8_t *data = (const uint8_t *)rd_ptr(arr, ARR_DATA);
    int64_t hi = inclusive ? end + 1 : end;
    if (start < 0) start = 0;
    if (hi > len) hi = len;
    if (start >= hi || !data) return 0;
    const uint8_t *p = data + (size_t)start;
    int64_t n = hi - start;
    int64_t cnt = 0;
    int64_t i = 0;
#if defined(__SSE2__)
    {
        const __m128i zero = _mm_setzero_si128();
        const __m128i v_ones = _mm_set1_epi8(1);
        while (i + 64 <= n) {
            int64_t chunks = (n - i) / 64;
            if (chunks > 63) chunks = 63;
            __m128i acc = zero;
            for (int64_t c = 0; c < chunks; c++) {
                __m128i v0 = _mm_loadu_si128((const __m128i *)(p + i));
                __m128i v1 = _mm_loadu_si128((const __m128i *)(p + i + 16));
                __m128i v2 = _mm_loadu_si128((const __m128i *)(p + i + 32));
                __m128i v3 = _mm_loadu_si128((const __m128i *)(p + i + 48));
                __m128i m0 = _mm_andnot_si128(_mm_cmpeq_epi8(v0, zero), v_ones);
                __m128i m1 = _mm_andnot_si128(_mm_cmpeq_epi8(v1, zero), v_ones);
                __m128i m2 = _mm_andnot_si128(_mm_cmpeq_epi8(v2, zero), v_ones);
                __m128i m3 = _mm_andnot_si128(_mm_cmpeq_epi8(v3, zero), v_ones);
                __m128i s01 = _mm_add_epi8(m0, m1);
                __m128i s23 = _mm_add_epi8(m2, m3);
                acc = _mm_add_epi8(acc, _mm_add_epi8(s01, s23));
                i += 64;
            }
            __m128i sad = _mm_sad_epu8(acc, zero);
            int64_t sad_lo = _mm_cvtsi128_si64(sad);
            int64_t sad_hi = _mm_cvtsi128_si64(_mm_srli_si128(sad, 8));
            cnt += sad_lo + sad_hi;
        }
    }
#endif
    const uint64_t lo7 = 0x7f7f7f7f7f7f7f7fULL;
    const uint64_t ones = 0x0101010101010101ULL;
    while (i + 32 <= n) {
        int64_t chunks = (n - i) / 32;
        if (chunks > 63) chunks = 63;
        uint64_t acc = 0;
        for (int64_t c = 0; c < chunks; c++) {
            uint64_t w0, w1, w2, w3;
            memcpy(&w0, p + i, 8);
            memcpy(&w1, p + i + 8, 8);
            memcpy(&w2, p + i + 16, 8);
            memcpy(&w3, p + i + 24, 8);
            uint64_t b0 = ((((w0 & lo7) + lo7) | w0) >> 7) & ones;
            uint64_t b1 = ((((w1 & lo7) + lo7) | w1) >> 7) & ones;
            uint64_t b2 = ((((w2 & lo7) + lo7) | w2) >> 7) & ones;
            uint64_t b3 = ((((w3 & lo7) + lo7) | w3) >> 7) & ones;
            acc += b0 + b1 + b2 + b3;
            i += 32;
        }
        cnt += (int64_t)((acc * ones) >> 56);
    }
    while (i < n) {
        cnt += p[i] != 0 ? 1 : 0;
        i++;
    }
    return cnt;
}

void eris_array_reverse(void *arr) {
    if (!arr) return;
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 1) return;
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (!data || esize <= 0) return;
    uint8_t tmp[64];
    uint8_t *buf = (size_t)esize <= sizeof(tmp) ? tmp : (uint8_t *)malloc((size_t)esize);
    if (!buf) {
        eris_oom_abort("eris_array_reverse", (size_t)esize);
    }
    int64_t lo = 0, hi = len - 1;
    while (lo < hi) {
        uint8_t *a = data + (size_t)lo * (size_t)esize;
        uint8_t *b = data + (size_t)hi * (size_t)esize;
        memcpy(buf, a, (size_t)esize);
        memcpy(a, b, (size_t)esize);
        memcpy(b, buf, (size_t)esize);
        lo++;
        hi--;
    }
    if (buf != tmp) free(buf);
}

void eris_array_push_repeat_byte(void *arr, int64_t count, uint8_t val) {
    if (!arr || count <= 0) return;
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    int64_t cap = rd_i64(arr, ARR_CAP);
    int64_t need = len + count;
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (need > cap) {
        int64_t ncap = need >= 65536 ? need : (cap == 0 ? 8 : (cap >= 4096 ? cap * 4 : cap * 2));
        if (ncap < need) ncap = need;
        uint8_t *ndata = (uint8_t *)realloc(data, (size_t)ncap);
        if (!ndata) { fprintf(stderr, "panic: out of memory (eris_array_push_repeat_byte: ncap=%lld)\n", (long long)ncap); fflush(stderr); eris_print_oom_hint(); exit(1); }
        data = ndata;
        wr_ptr(arr, ARR_DATA, data);
        wr_i64(arr, ARR_CAP, ncap);
    }
    memset(data + len, val, (size_t)count);
    wr_i64(arr, ARR_LEN, need);
}

void eris_array_push(void *arr, const void *elem_ptr) {
    if (!arr) return;
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    int64_t cap = rd_i64(arr, ARR_CAP);
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (len >= cap) {
        int64_t ncap = cap == 0 ? 8 : (cap >= 4096 ? cap * 4 : cap * 2);
        uint8_t *ndata = (uint8_t *)realloc(data, (size_t)ncap * (size_t)esize);
        if (!ndata) { fprintf(stderr, "panic: out of memory (eris_array_push: ncap=%lld esize=%lld bytes=%zu)\n", (long long)ncap, (long long)esize, (size_t)ncap * (size_t)esize); fflush(stderr); eris_print_oom_hint(); exit(1); }
        data = ndata;
        wr_ptr(arr, ARR_DATA, data);
        wr_i64(arr, ARR_CAP, ncap);
    }
    if (elem_ptr) memcpy(data + len * esize, elem_ptr, (size_t)esize);
    wr_i64(arr, ARR_LEN, len + 1);
}

uint8_t eris_array_pop(void *arr, void *out) {
    if (!arr) return 0;
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 0) return 0;
    len--;
    wr_i64(arr, ARR_LEN, len);
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (out) memcpy(out, data + len * esize, (size_t)esize);
    return 1;
}

void *eris_std_encoding_encode(void *str_obj) {
    int64_t len = str_obj ? rd_i64(str_obj, STR_LEN) : 0;
    const uint8_t *src = str_obj ? ((const uint8_t *)str_obj + STR_BYTES) : NULL;
    void *arr = rt_array_new_cap(len, 1, 6 /* EK_U8 */);
    if (len > 0 && src) {
        uint8_t *dst = (uint8_t *)rd_ptr(arr, ARR_DATA);
        memcpy(dst, src, (size_t)len);
        wr_i64(arr, ARR_LEN, len);
    }
    return arr;
}

static int64_t utf8_first_invalid(const uint8_t *s, int64_t len) {
    int64_t i = 0;
    while (i + 8 <= len) {
        uint64_t w;
        memcpy(&w, s + i, 8);
        if ((w & 0x8080808080808080ULL) != 0) break;
        i += 8;
    }
    while (i < len) {
        uint8_t b0 = s[i];
        if (b0 < 0x80) { i++; continue; }
        if (b0 >= 0xC2 && b0 <= 0xDF) {
            if (i + 1 >= len) return i;
            uint8_t b1 = s[i + 1];
            if ((b1 & 0xC0) != 0x80) return i;
            i += 2; continue;
        }
        if (b0 >= 0xE0 && b0 <= 0xEF) {
            if (i + 2 >= len) return i;
            uint8_t b1 = s[i + 1], b2 = s[i + 2];
            if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80) return i;
            if (b0 == 0xE0 && b1 < 0xA0) return i;
            if (b0 == 0xED && b1 >= 0xA0) return i;
            i += 3; continue;
        }
        if (b0 >= 0xF0 && b0 <= 0xF4) {
            if (i + 3 >= len) return i;
            uint8_t b1 = s[i + 1], b2 = s[i + 2], b3 = s[i + 3];
            if ((b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 || (b3 & 0xC0) != 0x80) return i;
            if (b0 == 0xF0 && b1 < 0x90) return i;
            if (b0 == 0xF4 && b1 >= 0x90) return i;
            i += 4; continue;
        }
        return i;
    }
    return -1;
}

void *eris_std_encoding_decode(void *arr_obj) {
    if (!arr_obj) return eris_str_new(NULL, 0);
    int64_t len = rd_i64(arr_obj, ARR_LEN);
    const uint8_t *src = (const uint8_t *)rd_ptr(arr_obj, ARR_DATA);
    int64_t bad = utf8_first_invalid(src, len);
    if (bad >= 0) {
        char ebuf[128];
        int en = snprintf(ebuf, sizeof(ebuf),
                          "TextDecoder.decode: input is not valid UTF-8 (first invalid byte at index %lld)",
                          (long long)bad);
        eris_throw_error((const uint8_t *)ebuf, en);
    }
    return eris_str_new(src, len);
}

/* ---- Errors & TLS setjmp/longjmp handler stack ---- */
typedef struct ExcNode {
    jmp_buf *buf;
    void **slot;
    struct ExcNode *prev;
    int64_t frame_depth;
} ExcNode;

static ExcNode *exc_top_get(void) {
    return (ExcNode *)eris_rt_tls_get();
}
static void exc_top_set(ExcNode *n) {
    eris_rt_tls_set(n);
}

void *eris_error_new(const uint8_t *msg, int64_t len) {
    void *obj = rt_alloc_obj(ERR_SIZE, TAG_ERROR);
    void *mstr = eris_str_new(msg, len);
    wr_ptr(obj, ERR_MSG, mstr);
    wr_ptr(obj, ERR_STACK, eris_str_new(NULL, 0));
    return obj;
}

void *eris_error_new_at(const uint8_t *msg, int64_t len, const uint8_t *stk, int64_t slen) {
    void *obj = rt_alloc_obj(ERR_SIZE, TAG_ERROR);
    wr_ptr(obj, ERR_MSG, eris_str_new(msg, len));
    wr_ptr(obj, ERR_STACK, eris_str_new(stk, slen));
    return obj;
}

/* ---- Call-frame chain for Error.stack ----
 * Codegen pushes a frame at each function entry (name/file are static
 * string literals), records the call-site line on the top frame before
 * each call, and pops the frame at each return. Frames live in a
 * per-thread ring holding the newest ERIS_FRAME_RING frames; the depth
 * counter stays authoritative so a longjmp landing can truncate the
 * chain back to the depth recorded by eris_exc_push. */
#define ERIS_FRAME_RING 128
typedef struct ErisFrame {
    const char *name; int64_t nlen;
    const char *file; int64_t flen;
    int32_t line;
} ErisFrame;
static ERIS_ABI_TLS ErisFrame g_frames[ERIS_FRAME_RING];
static ERIS_ABI_TLS int64_t g_frame_depth = 0;

#ifndef _WIN32
static int64_t eris_current_frame_depth(void) {
    return g_frame_depth;
}
#endif

static void crash_write_int(int64_t v) {
    char buf[32];
    int i = 0;
    uint64_t u;
    if (v < 0) {
        crash_write_n("-", 1);
        u = (uint64_t)(-(v + 1)) + 1;
    } else {
        u = (uint64_t)v;
    }
    if (u == 0) {
        crash_write_n("0", 1);
        return;
    }
    while (u > 0 && i < 31) {
        buf[i++] = (char)('0' + (u % 10));
        u /= 10;
    }
    while (i > 0) {
        i--;
        crash_write_n(&buf[i], 1);
    }
}

static void crash_write_eris_frames(void) {
    int64_t depth = g_frame_depth;
    if (depth <= 0) return;
    int64_t show = depth > 16 ? 16 : depth;
    for (int64_t i = 0; i < show; i++) {
        const ErisFrame *f = &g_frames[(depth - 1 - i) % ERIS_FRAME_RING];
        crash_write_str("  at ");
        crash_write_n(f->name, f->nlen);
        crash_write_str(" (");
        crash_write_n(f->file, f->flen);
        crash_write_str(":");
        crash_write_int((int64_t)f->line);
        crash_write_str(")\n");
    }
    if (depth > show) {
        crash_write_str("  ... (");
        crash_write_int(depth);
        crash_write_str(" total frames)\n");
    }
}

void eris_frame_push(const char *name, int64_t nlen, const char *file, int64_t flen) {
    ErisFrame *f = &g_frames[g_frame_depth % ERIS_FRAME_RING];
    f->name = name; f->nlen = nlen;
    f->file = file; f->flen = flen;
    f->line = 0;
    g_frame_depth++;
}

void eris_frame_pop(void) {
    if (g_frame_depth > 0) g_frame_depth--;
}

void eris_frame_set_line(int32_t line) {
    if (g_frame_depth > 0) {
        g_frames[(g_frame_depth - 1) % ERIS_FRAME_RING].line = line;
    }
}

static void eris_frames_truncate(int64_t depth) {
    if (depth < 0) depth = 0;
    if (depth < g_frame_depth) g_frame_depth = depth;
}

/* Build an Error whose stack is the construction frame (the arguments,
 * with the exact construction line) followed by the caller frames from
 * the chain, innermost first: "at fn (file:line)" joined by newlines. */
void *eris_error_new_stack(const uint8_t *msg, int64_t len,
                           const char *tname, int64_t tnlen,
                           const char *tfile, int64_t tflen, int32_t tline) {
    int64_t depth = g_frame_depth;
    int64_t below = depth > 0 ? depth - 1 : 0;
    if (below > ERIS_FRAME_RING - 1) below = ERIS_FRAME_RING - 1;
    size_t cap = (size_t)tnlen + (size_t)tflen + 24;
    for (int64_t i = 0; i < below; i++) {
        const ErisFrame *f = &g_frames[(depth - 2 - i) % ERIS_FRAME_RING];
        cap += (size_t)f->nlen + (size_t)f->flen + 24;
    }
    char *buf = (char *)malloc(cap + 1);
    if (!buf) { eris_oom_abort("eris_stack_trace", cap + 1); }
    size_t n = 0;
    n += (size_t)snprintf(buf + n, cap + 1 - n, "at %.*s (%.*s:%d)",
                          (int)tnlen, tname ? tname : "",
                          (int)tflen, tfile ? tfile : "", (int)tline);
    for (int64_t i = 0; i < below; i++) {
        const ErisFrame *f = &g_frames[(depth - 2 - i) % ERIS_FRAME_RING];
        n += (size_t)snprintf(buf + n, cap + 1 - n, "\nat %.*s (%.*s:%d)",
                              (int)f->nlen, f->name ? f->name : "",
                              (int)f->flen, f->file ? f->file : "", (int)f->line);
    }
    void *obj = eris_error_new_at(msg, len, (const uint8_t *)buf, (int64_t)n);
    free(buf);
    return obj;
}

void eris_exc_push(void *buf, void **slot) {
    if (!buf) {
        fputs("panic: eris_exc_push received null jmp_buf\n", stderr);
        fflush(stderr);
        exit(1);
    }
#if defined(_WIN32) && (defined(_M_X64) || defined(__x86_64__))
    if (((uintptr_t)buf & 15u) != 0) {
        fprintf(stderr, "panic: unaligned jmp_buf (addr=%p, mod16=%zu) -- Win64 _setjmp requires 16-byte alignment\n",
                buf, (size_t)((uintptr_t)buf & 15u));
        fflush(stderr);
        exit(1);
    }
#endif
    ExcNode *n = (ExcNode *)malloc(sizeof(ExcNode));
    n->buf = (jmp_buf *)buf;
    n->slot = slot;
    n->frame_depth = g_frame_depth;
    n->prev = exc_top_get();
    exc_top_set(n);
}

void eris_exc_pop(void) {
    ExcNode *n = exc_top_get();
    if (!n) return;
    exc_top_set(n->prev);
    free(n);
}

void eris_throw(void *err) {
    ExcNode *n = exc_top_get();
    if (!n) {
        if (err) {
            void *m = rd_ptr(err, ERR_MSG);
            if (m) {
                fprintf(stderr, "uncaught exception: %.*s\n",
                        (int)rd_i64(m, STR_LEN), (const char *)m + STR_BYTES);
            }
            void *stk = rd_ptr(err, ERR_STACK);
            if (stk && rd_i64(stk, STR_LEN) > 0) {
                fprintf(stderr, "%.*s\n",
                        (int)rd_i64(stk, STR_LEN), (const char *)stk + STR_BYTES);
            }
        } else {
            fputs("uncaught exception\n", stderr);
        }
        fflush(stderr);
        exit(1);
    }
    exc_top_set(n->prev);
    eris_frames_truncate(n->frame_depth);
    if (n->slot) *n->slot = err;
    jmp_buf *b = n->buf;
    free(n);
    longjmp(*b, 1);
}

/* ---- Print extensions ---- */
void eris_print_char(uint32_t cp) {
    void *s = eris_str_from_code_point((int64_t)cp);
    eris_print_str((const char *)s + STR_BYTES, rd_i64(s, STR_LEN));
    eris_release(s);
}

/* =====================================================================
 * Batch 3: throw_error, UTF-8 len/iter/split, array join/slice, locks.
 * ===================================================================== */
void eris_throw_error(const uint8_t *msg, int64_t len) {
    eris_throw(eris_error_new(msg, len));
}

int64_t eris_str_len_chars(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return 0;
    int64_t count = 0;
    int64_t i = 0;
    while (i + 32 <= len) {
        uint64_t w0, w1, w2, w3;
        memcpy(&w0, s + i, 8);
        memcpy(&w1, s + i + 8, 8);
        memcpy(&w2, s + i + 16, 8);
        memcpy(&w3, s + i + 24, 8);
        if (((w0 | w1 | w2 | w3) & 0x8080808080808080ULL) == 0) {
            count += 32;
            i += 32;
            continue;
        }
        break;
    }
    while (i + 8 <= len) {
        uint64_t w;
        memcpy(&w, s + i, 8);
        if ((w & 0x8080808080808080ULL) == 0) {
            count += 8;
            i += 8;
            continue;
        }
        for (int k = 0; k < 8; k++) {
            if ((s[i + k] & 0xC0) != 0x80) count++;
        }
        i += 8;
    }
    for (; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) count++;
    }
    return count;
}

uint8_t eris_str_char_iter(const uint8_t *s, int64_t len, int64_t pos,
                           uint32_t *cp_out, int64_t *next_out) {
    if (pos < 0 || pos >= len) return 0;
    uint8_t b0 = s[pos];
    uint32_t cp = b0;
    int64_t step = 1;
    if ((b0 & 0x80) == 0) {
        cp = b0; step = 1;
    } else if ((b0 & 0xE0) == 0xC0 && pos + 1 < len) {
        cp = ((uint32_t)(b0 & 0x1F) << 6) | (uint32_t)(s[pos + 1] & 0x3F);
        step = 2;
    } else if ((b0 & 0xF0) == 0xE0 && pos + 2 < len) {
        cp = ((uint32_t)(b0 & 0x0F) << 12) | ((uint32_t)(s[pos + 1] & 0x3F) << 6) | (uint32_t)(s[pos + 2] & 0x3F);
        step = 3;
    } else if ((b0 & 0xF8) == 0xF0 && pos + 3 < len) {
        cp = ((uint32_t)(b0 & 0x07) << 18) | ((uint32_t)(s[pos + 1] & 0x3F) << 12) |
             ((uint32_t)(s[pos + 2] & 0x3F) << 6) | (uint32_t)(s[pos + 3] & 0x3F);
        step = 4;
    }
    if (cp_out) *cp_out = cp;
    if (next_out) *next_out = pos + step;
    return 1;
}

static void *rt_str_split_impl(const uint8_t *s, int64_t slen, const uint8_t *sep, int64_t seplen, int allow_lazy, void *owner_str) {
    if (seplen == 0) {
        void *arr = rt_array_new_cap(s && slen > 0 ? slen : 0, 8, EK_HEAP_PTR);
        if (!s || slen <= 0) return arr;
        int64_t pos = 0;
        int64_t next = 0;
        while (eris_str_char_iter(s, slen, pos, NULL, &next)) {
            void *item = eris_str_new(s + pos, next - pos);
            eris_array_push(arr, &item);
            pos = next;
        }
        return arr;
    }
    if (seplen < 0 || !s || slen < seplen) {
        void *arr = rt_array_new_cap(1, 8, EK_HEAP_PTR);
        void *item = eris_str_new(s, slen);
        eris_array_push(arr, &item);
        return arr;
    }
    if (seplen == 1) {
        const uint8_t first = sep[0];
        int64_t hits = 0;
        const uint8_t *p = s;
        const uint8_t *end = s + slen;
        while (p < end) {
            const uint8_t *h = (const uint8_t *)memchr(p, first, (size_t)(end - p));
            if (!h) break;
            hits++;
            p = h + 1;
        }
        int64_t nparts = hits + 1;
        if (allow_lazy && hits >= 16 && slen <= 0x7FFFFFFE) {
            void *arr = rt_array_new_cap(0, 8, EK_HEAP_PTR);
            ErisSplitView *v = (ErisSplitView *)malloc(sizeof(ErisSplitView));
            uint8_t *buf = owner_str ? ((uint8_t *)owner_str + STR_BYTES) : (uint8_t *)malloc((size_t)slen);
            uint32_t *offs = (uint32_t *)malloc((size_t)(nparts + 1) * sizeof(uint32_t));
            if (!v || !buf || !offs) {
                if (!owner_str) free(buf);
                free(v); free(offs); free(arr);
                eris_oom_abort("eris_split_view", 0);
            }
            if (owner_str) {
                eris_retain(owner_str);
            } else {
                memcpy(buf, s, (size_t)slen);
            }
            offs[0] = 0U;
            int64_t k = 1;
            const uint8_t *seg = s;
            while (seg < end) {
                const uint8_t *h = (const uint8_t *)memchr(seg, first, (size_t)(end - seg));
                if (!h) break;
                offs[k++] = (uint32_t)((h - s) + 1);
                seg = h + 1;
            }
            offs[nparts] = (uint32_t)(slen + 1);
            v->buf = buf;
            v->offs = offs;
            v->buf_len = slen;
            v->owner_str = owner_str;
            v->sep = first;
            wr_ptr(arr, ARR_DATA, v);
            wr_i64(arr, ARR_LEN, nparts);
            wr_i64(arr, ARR_CAP, 0);
            wr_i64(arr, OFF_FLAGS, rd_i64(arr, OFF_FLAGS) | (int64_t)FLAG_LAZY_SPLIT);
            return arr;
        }
        void *arr = rt_array_new_cap(nparts, 8, EK_HEAP_PTR);
        void **slots = (void **)rd_ptr(arr, ARR_DATA);
        int64_t out_i = 0;
        const uint8_t *seg = s;
        while (seg < end) {
            const uint8_t *h = (const uint8_t *)memchr(seg, first, (size_t)(end - seg));
            if (!h) break;
            slots[out_i++] = eris_str_new(seg, (int64_t)(h - seg));
            seg = h + 1;
        }
        slots[out_i++] = eris_str_new(seg, (int64_t)(end - seg));
        wr_i64(arr, ARR_LEN, out_i);
        return arr;
    }
    void *arr = rt_array_new_cap(4, 8, EK_HEAP_PTR);
    int64_t start = 0;
    const uint8_t first = sep[0];
    int64_t i = 0;
    while (i <= slen - seplen) {
        const uint8_t *hit = (const uint8_t *)memchr(s + i, first, (size_t)(slen - seplen - i + 1));
        if (!hit) break;
        int64_t idx = (int64_t)(hit - s);
        if (memcmp(hit + 1, sep + 1, (size_t)(seplen - 1)) == 0) {
            void *item = eris_str_new(s + start, idx - start);
            eris_array_push(arr, &item);
            i = idx + seplen;
            start = i;
        } else {
            i = idx + 1;
        }
    }
    void *tail = eris_str_new(s + start, slen - start);
    eris_array_push(arr, &tail);
    return arr;
}

void *eris_str_split(const uint8_t *s, int64_t slen, const uint8_t *sep, int64_t seplen) {
    return rt_str_split_impl(s, slen, sep, seplen, 0, NULL);
}

void *eris_str_split_lazy(const uint8_t *s, int64_t slen, const uint8_t *sep, int64_t seplen) {
    return rt_str_split_impl(s, slen, sep, seplen, 1, NULL);
}

void *eris_str_split_lazy_obj(void *s_obj, const uint8_t *sep, int64_t seplen) {
    if (!s_obj) return rt_str_split_impl(NULL, 0, sep, seplen, 0, NULL);
    const uint8_t *s = (const uint8_t *)s_obj + STR_BYTES;
    int64_t slen = rd_i64(s_obj, STR_LEN);
    return rt_str_split_impl(s, slen, sep, seplen, 1, s_obj);
}

void *eris_array_join(void *arr, const uint8_t *sep, int64_t seplen) {
    if (!arr) return eris_str_new(NULL, 0);
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 0) return eris_str_new(NULL, 0);
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) {
        ErisSplitView *v = (ErisSplitView *)rd_ptr(arr, ARR_DATA);
        if (!v) return eris_str_new(NULL, 0);
        if (seplen == 1 && sep && sep[0] == v->sep) {
            if (v->owner_str) {
                eris_retain(v->owner_str);
                return v->owner_str;
            }
            return eris_str_new(v->buf, v->buf_len);
        }
        int64_t s_len = seplen > 0 ? seplen : 0;
        size_t total = (size_t)(v->buf_len - (len - 1)) + (size_t)(len - 1) * (size_t)s_len;
        void *out = eris_str_new(NULL, (int64_t)total);
        uint8_t *dst = (uint8_t *)out + STR_BYTES;
        size_t pos = 0;
        for (int64_t i = 0; i < len; i++) {
            if (i > 0 && s_len > 0) {
                if (s_len == 1) dst[pos++] = sep[0];
                else { memcpy(dst + pos, sep, (size_t)s_len); pos += (size_t)s_len; }
            }
            uint32_t st = v->offs[i];
            size_t sl = (size_t)((v->offs[i + 1] - 1U) - st);
            if (sl > 0) {
                memcpy(dst + pos, v->buf + st, sl);
                pos += sl;
            }
        }
        dst[pos] = 0;
        return out;
    }
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint64_t ekind = (uint64_t)rd_i64(arr, ARR_EKIND);
    int nullable = (ekind & 256ULL) != 0;
    const uint8_t *data = (const uint8_t *)rd_ptr(arr, ARR_DATA);
    if (!nullable && esize == 8) {
        void *const *slots = (void *const *)data;
        size_t total = seplen > 0 ? (size_t)(len - 1) * (size_t)seplen : 0;
        for (int64_t i = 0; i < len; i++) {
            void *s = slots[i];
            if (s) total += (size_t)rd_i64(s, STR_LEN);
        }
        void *out = eris_str_new(NULL, (int64_t)total);
        uint8_t *dst = (uint8_t *)out + STR_BYTES;
        size_t pos = 0;
        if (seplen == 1) {
            const uint8_t sc = sep[0];
            for (int64_t i = 0; i < len; i++) {
                if (i > 0) dst[pos++] = sc;
                void *s = slots[i];
                if (s) {
                    int64_t sl = rd_i64(s, STR_LEN);
                    if (sl > 0) {
                        memcpy(dst + pos, (const uint8_t *)s + STR_BYTES, (size_t)sl);
                        pos += (size_t)sl;
                    }
                }
            }
        } else {
            for (int64_t i = 0; i < len; i++) {
                if (i > 0 && seplen > 0) {
                    memcpy(dst + pos, sep, (size_t)seplen);
                    pos += (size_t)seplen;
                }
                void *s = slots[i];
                if (s) {
                    int64_t sl = rd_i64(s, STR_LEN);
                    if (sl > 0) {
                        memcpy(dst + pos, (const uint8_t *)s + STR_BYTES, (size_t)sl);
                        pos += (size_t)sl;
                    }
                }
            }
        }
        return out;
    }
    size_t total = 0;
    for (int64_t i = 0; i < len; i++) {
        if (i > 0 && seplen > 0) total += (size_t)seplen;
        const uint8_t *slot = data + i * esize;
        void *s = NULL;
        if (nullable) {
            if (slot[0] != 0) s = *(void *const *)(slot + 8);
        } else {
            s = *(void *const *)slot;
        }
        if (s) total += (size_t)rd_i64(s, STR_LEN);
    }
    void *out = eris_str_new(NULL, (int64_t)total);
    uint8_t *dst = (uint8_t *)out + STR_BYTES;
    size_t pos = 0;
    for (int64_t i = 0; i < len; i++) {
        if (i > 0 && seplen > 0) {
            memcpy(dst + pos, sep, (size_t)seplen);
            pos += (size_t)seplen;
        }
        const uint8_t *slot = data + i * esize;
        void *s = NULL;
        if (nullable) {
            if (slot[0] != 0) s = *(void *const *)(slot + 8);
        } else {
            s = *(void *const *)slot;
        }
        if (s) {
            size_t ilen = (size_t)rd_i64(s, STR_LEN);
            if (ilen > 0) {
                memcpy(dst + pos, (const uint8_t *)s + STR_BYTES, ilen);
                pos += ilen;
            }
        }
    }
    dst[pos] = 0;
    return out;
}

void *eris_array_slice(void *arr, int64_t start, uint8_t has_start, int64_t end, uint8_t has_end) {
    if (!arr) return eris_array_new(8, 0);
    if ((rd_i64(arr, OFF_FLAGS) & (int64_t)FLAG_LAZY_SPLIT) != 0) eris_array_materialize(arr);
    int64_t len = rd_i64(arr, ARR_LEN);
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    int64_t ekind = rd_i64(arr, ARR_EKIND);
    int64_t s = has_start ? start : 0;
    int64_t e = has_end ? end : len;
    if (s < 0) s = len + s;
    if (e < 0) e = len + e;
    if (s < 0) s = 0;
    if (s > len) s = len;
    if (e < s) e = s;
    if (e > len) e = len;
    int64_t n = e - s;
    void *out = rt_array_new_cap(n, esize, ekind);
    if (n > 0) {
        const uint8_t *src = (const uint8_t *)rd_ptr(arr, ARR_DATA) + s * esize;
        uint8_t *dst = (uint8_t *)rd_ptr(out, ARR_DATA);
        memcpy(dst, src, (size_t)(n * esize));
        uint64_t ek = (uint64_t)ekind;
        if (ek == EK_HEAP_PTR) {
            void **ptrs = (void **)dst;
            for (int64_t i = 0; i < n; i++) eris_retain(ptrs[i]);
        } else if (rt_is_heap_ek(ek)) {
            size_t stride = esize > 0 ? (size_t)esize : ((ek & CC_EK_NULLABLE) ? 16U : 8U);
            if (ek & CC_EK_NULLABLE) {
                for (int64_t i = 0; i < n; i++) {
                    uint8_t *slot = dst + (size_t)i * stride;
                    if (slot[0] != 0) {
                        void *p = NULL;
                        memcpy(&p, slot + 8, sizeof(p));
                        eris_retain(p);
                    }
                }
            } else {
                for (int64_t i = 0; i < n; i++) {
                    uint8_t *slot = dst + (size_t)i * stride;
                    void *p = NULL;
                    memcpy(&p, slot, sizeof(p));
                    eris_retain(p);
                }
            }
        }
        wr_i64(out, ARR_LEN, n);
    }
    return out;
}

static void *g_op_mutex = NULL;
static void op_lock_init(void) {
    if (!g_op_mutex) g_op_mutex = eris_rt_mutex_new();
}
void eris_op_lock(void *obj) {
    (void)obj;
    op_lock_init();
    eris_rt_mutex_lock(g_op_mutex);
}
void eris_area_lock(int64_t h) {
    (void)h;
    op_lock_init();
    eris_rt_mutex_lock(g_op_mutex);
}
void eris_op_unlock(void) {
    if (g_op_mutex) eris_rt_mutex_unlock(g_op_mutex);
}

/* =====================================================================
 * Batch 4: Scheduler, TaskFrame, Promise, and Channel (single-queue FIFO
 * protected by mutex; exact TaskFrame & Promise ABI).
 * ===================================================================== */
#define TAG_PROMISE  11
#define TAG_CHANNEL  12
#define PROM_PENDING   0
#define PROM_FULFILLED 1
#define PROM_REJECTED  2

#define FRAME_POLL_OFF    0
#define FRAME_PROMISE_OFF 8
#define FRAME_STATE_OFF   16
#define FRAME_SIZE_OFF    32
#define FRAME_LOCALS_OFF  40

typedef void (*TaskCb)(void *);

typedef struct Waiter {
    TaskCb cb;
    void *ctx;
    struct Waiter *next;
} Waiter;

typedef struct PromiseBox {
    void *mu;
    uint32_t state;
    uint64_t payload[2];
    uint64_t mask;
    Waiter *wait_head;
    Waiter *wait_tail;
} PromiseBox;

typedef struct TaskItem {
    TaskCb cb;
    void *ctx;
    struct TaskItem *next;
} TaskItem;

static void *g_sched_mu = NULL;
static TaskItem *g_sched_head = NULL;
static TaskItem *g_sched_tail = NULL;
static int64_t g_sched_active = 0;

static void sched_init(void) {
    if (!g_sched_mu) g_sched_mu = eris_rt_mutex_new();
}

static void sched_post(TaskCb cb, void *ctx) {
    if (!cb) return;
    sched_init();
    TaskItem *it = (TaskItem *)malloc(sizeof(TaskItem));
    if (!it) eris_oom_abort("sched_post", sizeof(TaskItem));
    it->cb = cb;
    it->ctx = ctx;
    it->next = NULL;
    eris_rt_mutex_lock(g_sched_mu);
    if (g_sched_tail) g_sched_tail->next = it;
    else g_sched_head = it;
    g_sched_tail = it;
    eris_rt_mutex_unlock(g_sched_mu);
}

int32_t eris_sched_drive(void) {
    sched_init();
    while (1) {
        eris_rt_mutex_lock(g_sched_mu);
        TaskItem *it = g_sched_head;
        if (it) {
            g_sched_head = it->next;
            if (!g_sched_head) g_sched_tail = NULL;
        }
        eris_rt_mutex_unlock(g_sched_mu);
        if (!it) break;
        TaskCb cb = it->cb;
        void *ctx = it->ctx;
        free(it);
        cb(ctx);
    }
    return 0;
}

static void rt_release_promise(void *obj) {
    PromiseBox *pb = (PromiseBox *)rd_ptr(obj, 48);
    if (!pb) return;
    if ((pb->mask & 1ULL) && pb->payload[0]) eris_release((void *)(uintptr_t)pb->payload[0]);
    if ((pb->mask & 2ULL) && pb->payload[1]) eris_release((void *)(uintptr_t)pb->payload[1]);
    Waiter *w = pb->wait_head;
    while (w) {
        Waiter *nx = w->next;
        free(w);
        w = nx;
    }
    if (pb->mu) eris_rt_mutex_free(pb->mu);
    free(pb);
}

void *eris_promise_new(void) {
    void *obj = rt_alloc_obj(56, TAG_PROMISE);
    PromiseBox *pb = (PromiseBox *)calloc(1, sizeof(PromiseBox));
    if (!pb) eris_oom_abort("eris_promise_new", sizeof(PromiseBox));
    pb->mu = eris_rt_mutex_new();
    if (!pb->mu) eris_oom_abort("eris_promise_new_mu", 0);
    pb->state = PROM_PENDING;
    wr_ptr(obj, 48, pb);
    return obj;
}

static void promise_settle_wake(PromiseBox *pb) {
    Waiter *w = pb->wait_head;
    pb->wait_head = NULL;
    pb->wait_tail = NULL;
    eris_rt_mutex_unlock(pb->mu);
    while (w) {
        Waiter *nx = w->next;
        sched_post(w->cb, w->ctx);
        free(w);
        w = nx;
    }
}

void eris_promise_resolve(void *obj, uint64_t s0, uint64_t s1, uint64_t mask) {
    if (!obj) return;
    PromiseBox *pb = (PromiseBox *)rd_ptr(obj, 48);
    if (!pb) return;
    eris_rt_mutex_lock(pb->mu);
    if (pb->state != PROM_PENDING) {
        eris_rt_mutex_unlock(pb->mu);
        return;
    }
    pb->state = PROM_FULFILLED;
    pb->payload[0] = s0;
    pb->payload[1] = s1;
    pb->mask = mask;
    if ((mask & 1ULL) && s0) eris_retain((void *)(uintptr_t)s0);
    if ((mask & 2ULL) && s1) eris_retain((void *)(uintptr_t)s1);
    promise_settle_wake(pb);
}

void eris_promise_reject(void *obj, void *err) {
    if (!obj) return;
    PromiseBox *pb = (PromiseBox *)rd_ptr(obj, 48);
    if (!pb) return;
    eris_rt_mutex_lock(pb->mu);
    if (pb->state != PROM_PENDING) {
        eris_rt_mutex_unlock(pb->mu);
        return;
    }
    pb->state = PROM_REJECTED;
    pb->payload[0] = (uint64_t)(uintptr_t)err;
    pb->payload[1] = 0;
    pb->mask = 1ULL;
    if (err) eris_retain(err);
    promise_settle_wake(pb);
}

uint32_t eris_promise_poll(void *obj, uint64_t *out) {
    if (!obj) return PROM_PENDING;
    PromiseBox *pb = (PromiseBox *)rd_ptr(obj, 48);
    if (!pb) return PROM_PENDING;
    eris_rt_mutex_lock(pb->mu);
    uint32_t st = pb->state;
    if (out) {
        out[0] = pb->payload[0];
        out[1] = pb->payload[1];
        out[2] = pb->mask;
    }
    if (st == PROM_FULFILLED) {
        if ((pb->mask & 1ULL) && pb->payload[0]) eris_retain((void *)(uintptr_t)pb->payload[0]);
        if ((pb->mask & 2ULL) && pb->payload[1]) eris_retain((void *)(uintptr_t)pb->payload[1]);
    } else if (st == PROM_REJECTED && pb->payload[0]) {
        eris_retain((void *)(uintptr_t)pb->payload[0]);
    }
    eris_rt_mutex_unlock(pb->mu);
    return st;
}

void eris_promise_on_settle(void *obj, TaskCb cb, void *ctx) {
    if (!obj || !cb) return;
    PromiseBox *pb = (PromiseBox *)rd_ptr(obj, 48);
    if (!pb) return;
    int post_now = 0;
    eris_rt_mutex_lock(pb->mu);
    if (pb->state == PROM_PENDING) {
        Waiter *w = (Waiter *)malloc(sizeof(Waiter));
        if (!w) {
            eris_rt_mutex_unlock(pb->mu);
            eris_oom_abort("eris_promise_on_settle", sizeof(Waiter));
        }
        w->cb = cb;
        w->ctx = ctx;
        w->next = NULL;
        if (pb->wait_tail) pb->wait_tail->next = w;
        else pb->wait_head = w;
        pb->wait_tail = w;
    } else {
        post_now = 1;
    }
    eris_rt_mutex_unlock(pb->mu);
    if (post_now) sched_post(cb, ctx);
}

void *eris_task_frame_new(TaskCb poll, uint64_t size) {
    sched_init();
    if (size < FRAME_LOCALS_OFF) size = FRAME_LOCALS_OFF;
    void *frame = calloc(1, (size_t)size);
    if (!frame) { eris_oom_abort("eris_async_frame", (size_t)size); }
    wr_ptr(frame, FRAME_POLL_OFF, (void *)poll);
    wr_ptr(frame, FRAME_PROMISE_OFF, eris_promise_new());
    wr_i64(frame, FRAME_STATE_OFF, (int64_t)(1ULL << 32));
    wr_i64(frame, FRAME_SIZE_OFF, (int64_t)size);
    eris_rt_mutex_lock(g_sched_mu);
    g_sched_active++;
    eris_rt_mutex_unlock(g_sched_mu);
    return frame;
}

void *eris_task_frame_promise(void *frame) {
    void *p = frame ? rd_ptr(frame, FRAME_PROMISE_OFF) : NULL;
    if (p) eris_retain(p);
    return p;
}

static uint64_t rt_u64_load_atomic(const void *p) {
#ifdef _MSC_VER
    return (uint64_t)InterlockedCompareExchange64((volatile LONG64 *)p, 0, 0);
#else
    return __atomic_load_n((const uint64_t *)p, __ATOMIC_ACQUIRE);
#endif
}

static int rt_u64_cas_atomic(void *p, uint64_t *expected, uint64_t desired) {
#ifdef _MSC_VER
    LONG64 old = InterlockedCompareExchange64((volatile LONG64 *)p, (LONG64)desired, (LONG64)*expected);
    if ((uint64_t)old == *expected) return 1;
    *expected = (uint64_t)old;
    return 0;
#else
    return __atomic_compare_exchange_n((uint64_t *)p, expected, desired, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
#endif
}

void eris_task_frame_retain(void *frame) {
    if (!frame) return;
    uint8_t *slot = (uint8_t *)frame + FRAME_STATE_OFF;
    uint64_t v = rt_u64_load_atomic(slot);
    for (;;) {
        uint64_t rc = (v >> 32) + 1;
        uint64_t next = (rc << 32) | (v & 0xFFFFFFFFULL);
        if (rt_u64_cas_atomic(slot, &v, next)) return;
    }
}

void eris_task_frame_release(void *frame) {
    if (!frame) return;
    uint8_t *slot = (uint8_t *)frame + FRAME_STATE_OFF;
    uint64_t v = rt_u64_load_atomic(slot);
    for (;;) {
        uint64_t rc = v >> 32;
        if (rc <= 1) {
            void *p = rd_ptr(frame, FRAME_PROMISE_OFF);
            if (p) eris_release(p);
            void *env = rd_ptr(frame, 24);
            if (env) eris_release(env);
            free(frame);
            return;
        }
        uint64_t next = ((rc - 1) << 32) | (v & 0xFFFFFFFFULL);
        if (rt_u64_cas_atomic(slot, &v, next)) return;
    }
}

void eris_task_finish(void *frame) {
    (void)frame;
    sched_init();
    eris_rt_mutex_lock(g_sched_mu);
    if (g_sched_active > 0) g_sched_active--;
    eris_rt_mutex_unlock(g_sched_mu);
}

void eris_task_post(void *frame) {
    if (!frame) return;
    TaskCb poll = (TaskCb)rd_ptr(frame, FRAME_POLL_OFF);
    eris_task_frame_retain(frame);
    sched_post(poll, frame);
}

/* ---- Channels (unbounded FIFO of {s0, s1, mask}) ---- */
typedef struct ChanMsg {
    uint64_t s0, s1, mask;
    struct ChanMsg *next;
} ChanMsg;

typedef struct ChanBox {
    void *mu;
    int closed;
    ChanMsg *head;
    ChanMsg *tail;
    void *wait_prom;
} ChanBox;

static void rt_release_channel(void *obj) {
    ChanBox *cb = (ChanBox *)rd_ptr(obj, 48);
    if (!cb) return;
    ChanMsg *m = cb->head;
    while (m) {
        ChanMsg *nx = m->next;
        if ((m->mask & 1ULL) && m->s0) eris_release((void *)(uintptr_t)m->s0);
        if ((m->mask & 2ULL) && m->s1) eris_release((void *)(uintptr_t)m->s1);
        free(m);
        m = nx;
    }
    if (cb->wait_prom) eris_release(cb->wait_prom);
    if (cb->mu) eris_rt_mutex_free(cb->mu);
    free(cb);
}

void *eris_channel_new(void) {
    void *obj = rt_alloc_obj(56, TAG_CHANNEL);
    ChanBox *cb = (ChanBox *)calloc(1, sizeof(ChanBox));
    cb->mu = eris_rt_mutex_new();
    wr_ptr(obj, 48, cb);
    return obj;
}

int8_t eris_channel_is_closed(void *ch) {
    if (!ch) return 0;
    ChanBox *cb = (ChanBox *)rd_ptr(ch, 48);
    if (!cb) return 0;
    eris_rt_mutex_lock(cb->mu);
    int c = cb->closed;
    eris_rt_mutex_unlock(cb->mu);
    return (int8_t)c;
}

void eris_channel_send(void *ch, uint64_t s0, uint64_t s1, uint64_t mask) {
    if (!ch) return;
    ChanBox *cb = (ChanBox *)rd_ptr(ch, 48);
    if (!cb) return;
    eris_rt_mutex_lock(cb->mu);
    if (cb->closed) {
        eris_rt_mutex_unlock(cb->mu);
        eris_throw_error((const uint8_t *)"send on closed channel", 22);
    }
    if ((mask & 1ULL) && s0) eris_retain((void *)(uintptr_t)s0);
    if ((mask & 2ULL) && s1) eris_retain((void *)(uintptr_t)s1);
    if (cb->wait_prom) {
        void *wp = cb->wait_prom;
        cb->wait_prom = NULL;
        eris_rt_mutex_unlock(cb->mu);
        eris_promise_resolve(wp, s0, s1, mask);
        eris_release(wp);
        return;
    }
    ChanMsg *m = (ChanMsg *)malloc(sizeof(ChanMsg));
    m->s0 = s0; m->s1 = s1; m->mask = mask; m->next = NULL;
    if (cb->tail) cb->tail->next = m;
    else cb->head = m;
    cb->tail = m;
    eris_rt_mutex_unlock(cb->mu);
}

void *eris_channel_receive(void *ch) {
    void *prom = eris_promise_new();
    if (!ch) return prom;
    ChanBox *cb = (ChanBox *)rd_ptr(ch, 48);
    if (!cb) return prom;
    eris_rt_mutex_lock(cb->mu);
    if (cb->head) {
        ChanMsg *m = cb->head;
        cb->head = m->next;
        if (!cb->head) cb->tail = NULL;
        eris_rt_mutex_unlock(cb->mu);
        eris_promise_resolve(prom, m->s0, m->s1, m->mask);
        free(m);
        return prom;
    }
    if (cb->closed) {
        eris_rt_mutex_unlock(cb->mu);
        eris_promise_resolve(prom, 0, 0, 0);
        return prom;
    }
    eris_retain(prom);
    cb->wait_prom = prom;
    eris_rt_mutex_unlock(cb->mu);
    return prom;
}

void eris_channel_close(void *ch) {
    if (!ch) return;
    ChanBox *cb = (ChanBox *)rd_ptr(ch, 48);
    if (!cb) return;
    eris_rt_mutex_lock(cb->mu);
    cb->closed = 1;
    void *wp = cb->wait_prom;
    cb->wait_prom = NULL;
    eris_rt_mutex_unlock(cb->mu);
    if (wp) {
        eris_promise_resolve(wp, 0, 0, 0);
        eris_release(wp);
    }
}

/* =====================================================================
 * Batch 5: Map / Set (insertion-ordered, full key_size/val_size copy,
 * EK_STRVIEW & scalar/heap/2-leaf safe), parse_int / parse_float, char.
 * ===================================================================== */
#define TAG_MAP       5
#define TAG_SET       6
#define MAP_ENTRIES   48
#define MAP_LEN       56
#define MAP_CAP       64
#define MAP_KEY_KIND  88
#define MAP_KEY_SIZE  96
#define MAP_VAL_KIND  104
#define MAP_VAL_SIZE  112
#define MAP_BUCKETS   120
#define MAP_BCAP      128
#define MAP_TOMBS     136
#define MAP_OBJ_SIZE  144
#define EK_STRING     15
#define EK_ARRAY      16
#define EK_ERROR      17
#define EK_STRVIEW    18
#define EK_HEAP       19
#define EK_NULLABLE   256

static int is_heap_kind(uint64_t k) {
    uint64_t base = k & ~EK_NULLABLE;
    return base == EK_STRING || base == EK_ARRAY || base == EK_ERROR || base == EK_HEAP;
}

static int rt_is_heap_ek(uint64_t k) {
    return is_heap_kind(k);
}

static void slot_retain(uint64_t k, const uint8_t *slot) {
    if (!slot || !is_heap_kind(k)) return;
    if (k & EK_NULLABLE) {
        if (slot[0] != 0) eris_retain(*(void *const *)(slot + 8));
    } else {
        eris_retain(*(void *const *)slot);
    }
}

static void slot_release(uint64_t k, const uint8_t *slot) {
    if (!slot || !is_heap_kind(k)) return;
    if (k & EK_NULLABLE) {
        if (slot[0] != 0) eris_release(*(void *const *)(slot + 8));
    } else {
        eris_release(*(void *const *)slot);
    }
}

static void rt_release_map_or_set(void *obj) {
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    if (!entries) return;
    int64_t len = rd_i64(obj, MAP_LEN);
    int64_t tag = rd_i64(obj, OFF_TAG);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    if (len > 0) {
        int rel_k = is_heap_kind(kk) && ks > 0;
        int rel_v = (tag == TAG_MAP) && is_heap_kind(vk) && vs > 0;
        if (rel_k || rel_v) {
            for (int64_t i = 0; i < len; i++) {
                const uint8_t *slot = entries + (size_t)i * stride;
                if (rel_k) slot_release(kk, slot);
                if (rel_v) slot_release(vk, slot + ks);
            }
        }
    }
    free(entries);
    free(rd_ptr(obj, MAP_BUCKETS));
}

static void key_str_bytes(uint64_t kk, const uint8_t *slot, const uint8_t **p, int64_t *l) {
    if ((kk & ~EK_NULLABLE) == EK_STRING) {
        void *obj = NULL;
        if (kk & EK_NULLABLE) {
            if (slot[0] != 0) obj = *(void *const *)(slot + 8);
        } else {
            obj = *(void *const *)slot;
        }
        if (!obj) { *p = NULL; *l = 0; return; }
        *p = (const uint8_t *)obj + STR_BYTES;
        *l = rd_i64(obj, STR_LEN);
        return;
    }
    *p = *(const uint8_t *const *)slot;
    *l = *(const int64_t *)(slot + 8);
}

static int key_equal(uint64_t kk, uint64_t ks, const uint8_t *a, const uint8_t *b) {
    uint64_t base = kk & ~EK_NULLABLE;
    if (base == EK_STRING || base == EK_STRVIEW) {
        const uint8_t *ap, *bp;
        int64_t al, bl;
        key_str_bytes(kk, a, &ap, &al);
        key_str_bytes(kk, b, &bp, &bl);
        return eris_str_eq(ap, al, bp, bl);
    }
    return memcmp(a, b, (size_t)ks) == 0;
}

static uint64_t rt_hash_mix64(uint64_t x) {
    x += 0x9e3779b97f4a7c15ULL;
    x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ULL;
    x = (x ^ (x >> 27)) * 0x94d049bb133111ebULL;
    return x ^ (x >> 31);
}

static uint64_t rt_hash_bytes(const uint8_t *p, size_t n) {
    uint64_t h = 14695981039346656037ULL;
    for (size_t i = 0; i < n; i++) {
        h ^= (uint64_t)p[i];
        h *= 1099511628211ULL;
    }
    return rt_hash_mix64(h);
}

static uint64_t key_hash(uint64_t kk, uint64_t ks, const uint8_t *k) {
    if (!k) return 0;
    uint64_t base = kk & ~EK_NULLABLE;
    if (base == EK_STRING || base == EK_STRVIEW) {
        const uint8_t *p = NULL;
        int64_t l = 0;
        key_str_bytes(kk, k, &p, &l);
        return rt_hash_bytes(p, l > 0 ? (size_t)l : 0);
    }
    if (ks == 8) {
        uint64_t v = 0;
        memcpy(&v, k, 8);
        return rt_hash_mix64(v);
    }
    if (ks == 4) {
        uint32_t v = 0;
        memcpy(&v, k, 4);
        return rt_hash_mix64((uint64_t)v);
    }
    if (ks == 1) {
        return rt_hash_mix64((uint64_t)k[0]);
    }
    return rt_hash_bytes(k, (size_t)ks);
}

static void map_rebuild_buckets(void *obj, int64_t new_bcap) {
    int64_t bcap = new_bcap < 16 ? 16 : new_bcap;
    int64_t *nb = (int64_t *)calloc((size_t)bcap, sizeof(int64_t));
    if (!nb) { eris_oom_abort("eris_map_buckets", (size_t)bcap * sizeof(int64_t)); }
    uint64_t mask = (uint64_t)(bcap - 1);
    int64_t len = rd_i64(obj, MAP_LEN);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    const uint8_t *entries = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    for (int64_t i = 0; i < len; i++) {
        uint64_t h = key_hash(kk, ks, entries + (size_t)i * stride);
        uint64_t pos = h & mask;
        while (nb[pos] != 0) {
            pos = (pos + 1) & mask;
        }
        nb[pos] = i + 1;
    }
    free(rd_ptr(obj, MAP_BUCKETS));
    wr_ptr(obj, MAP_BUCKETS, nb);
    wr_i64(obj, MAP_BCAP, bcap);
    wr_i64(obj, MAP_TOMBS, 0);
}

/* Returns entry index (>= 0) if found, or -1 if absent.
 * If out_bucket is non-null, writes the target bucket index (for insert/delete). */
static int64_t map_find_slot(const void *obj, const uint8_t *key, int64_t *out_bucket) {
    int64_t bcap = rd_i64(obj, MAP_BCAP);
    int64_t *buckets = (int64_t *)rd_ptr(obj, MAP_BUCKETS);
    if (!buckets || bcap <= 0) {
        if (out_bucket) *out_bucket = -1;
        return -1;
    }
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    const uint8_t *entries = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    uint64_t mask = (uint64_t)(bcap - 1);
    uint64_t pos = key_hash(kk, ks, key) & mask;
    int64_t first_tomb = -1;
    for (;;) {
        int64_t slot = buckets[pos];
        if (slot == 0) {
            if (out_bucket) *out_bucket = (first_tomb >= 0) ? first_tomb : (int64_t)pos;
            return -1;
        }
        if (slot == -1) {
            if (first_tomb < 0) first_tomb = (int64_t)pos;
        } else {
            int64_t idx = slot - 1;
            if (key_equal(kk, ks, entries + (size_t)idx * stride, key)) {
                if (out_bucket) *out_bucket = (int64_t)pos;
                return idx;
            }
        }
        pos = (pos + 1) & mask;
    }
}

static int64_t map_find(const void *obj, const uint8_t *key) {
    return map_find_slot(obj, key, NULL);
}

static void *map_new_tag(int64_t tag, uint64_t kk, uint64_t ks, uint64_t vk, uint64_t vs) {
    void *obj = rt_alloc_obj(MAP_OBJ_SIZE, tag);
    wr_i64(obj, MAP_KEY_KIND, (int64_t)kk);
    wr_i64(obj, MAP_KEY_SIZE, (int64_t)ks);
    wr_i64(obj, MAP_VAL_KIND, (int64_t)vk);
    wr_i64(obj, MAP_VAL_SIZE, (int64_t)vs);
    return obj;
}

void *eris_map_new(uint64_t kk, uint64_t ks, uint64_t vk, uint64_t vs) {
    return map_new_tag(TAG_MAP, kk, ks, vk, vs);
}

void *eris_set_new(uint64_t kk, uint64_t ks) {
    return map_new_tag(TAG_SET, kk, ks, 0, 0);
}

static uint8_t map_put(void *obj, const uint8_t *key, const uint8_t *val) {
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    int64_t bpos = -1;
    int64_t idx = map_find_slot(obj, key, &bpos);
    if (idx >= 0) {
        if (vs > 0 && val) {
            uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
            uint8_t *dst = entries + (size_t)idx * stride + ks;
            slot_retain(vk, val);
            slot_release(vk, dst);
            memcpy(dst, val, (size_t)vs);
        }
        return 0;
    }
    int64_t len = rd_i64(obj, MAP_LEN);
    int64_t cap = rd_i64(obj, MAP_CAP);
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    if (len >= cap) {
        int64_t ncap = cap == 0 ? 16 : cap * 2;
        uint8_t *ne = (uint8_t *)realloc(entries, (size_t)ncap * stride);
        if (!ne) { eris_oom_abort("eris_map_grow", (size_t)ncap * stride); }
        entries = ne;
        wr_ptr(obj, MAP_ENTRIES, entries);
        wr_i64(obj, MAP_CAP, ncap);
    }
    uint8_t *dst = entries + (size_t)len * stride;
    if (ks > 0 && key) {
        memcpy(dst, key, (size_t)ks);
        slot_retain(kk, key);
    }
    if (vs > 0 && val) {
        memcpy(dst + ks, val, (size_t)vs);
        slot_retain(vk, val);
    }
    wr_i64(obj, MAP_LEN, len + 1);

    int64_t bcap = rd_i64(obj, MAP_BCAP);
    int64_t tombs = rd_i64(obj, MAP_TOMBS);
    if (bcap <= 0 || (len + 1 + tombs) * 10 >= bcap * 7) {
        int64_t nbcap = bcap <= 0 ? 32 : ((len * 2 < bcap) ? bcap : bcap * 2);
        map_rebuild_buckets(obj, nbcap);
    } else {
        int64_t *buckets = (int64_t *)rd_ptr(obj, MAP_BUCKETS);
        if (bpos < 0) {
            uint64_t mask = (uint64_t)(bcap - 1);
            uint64_t pos = key_hash(kk, ks, key) & mask;
            while (buckets[pos] > 0) pos = (pos + 1) & mask;
            bpos = (int64_t)pos;
        }
        if (buckets[bpos] == -1) {
            wr_i64(obj, MAP_TOMBS, tombs > 0 ? tombs - 1 : 0);
        }
        buckets[bpos] = len + 1;
    }
    return 1;
}

void eris_map_set(void *obj, const uint8_t *key, const uint8_t *val) {
    if (!obj) return;
    map_put(obj, key, val);
}

uint8_t eris_set_add(void *obj, const uint8_t *key) {
    if (!obj) return 0;
    return map_put(obj, key, key);
}

uint8_t eris_map_has(const void *obj, const uint8_t *key) {
    if (!obj) return 0;
    return map_find(obj, key) >= 0 ? 1 : 0;
}

uint8_t eris_map_get(const void *obj, const uint8_t *key, uint8_t *out) {
    if (!obj) return 0;
    int64_t idx = map_find(obj, key);
    if (idx < 0) return 0;
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    const uint8_t *src = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES) + (size_t)idx * stride + ks;
    if (out && vs > 0) {
        memcpy(out, src, (size_t)vs);
        slot_retain(vk, src);
    }
    return 1;
}

uint8_t eris_map_delete(void *obj, const uint8_t *key) {
    if (!obj) return 0;
    int64_t bpos = -1;
    int64_t idx = map_find_slot(obj, key, &bpos);
    if (idx < 0) return 0;
    int64_t len = rd_i64(obj, MAP_LEN);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    uint8_t *slot = entries + (size_t)idx * stride;
    slot_release(kk, slot);
    slot_release(vk, slot + ks);
    if (idx < len - 1) {
        memmove(slot, slot + stride, (size_t)(len - 1 - idx) * stride);
        wr_i64(obj, MAP_LEN, len - 1);
        int64_t bcap = rd_i64(obj, MAP_BCAP);
        if (bcap > 0) map_rebuild_buckets(obj, bcap);
    } else {
        wr_i64(obj, MAP_LEN, len - 1);
        int64_t *buckets = (int64_t *)rd_ptr(obj, MAP_BUCKETS);
        if (buckets && bpos >= 0) {
            if (len - 1 == 0) {
                int64_t bcap = rd_i64(obj, MAP_BCAP);
                memset(buckets, 0, (size_t)bcap * sizeof(int64_t));
                wr_i64(obj, MAP_TOMBS, 0);
            } else {
                buckets[bpos] = -1;
                wr_i64(obj, MAP_TOMBS, rd_i64(obj, MAP_TOMBS) + 1);
            }
        }
    }
    return 1;
}

void eris_map_clear(void *obj) {
    if (!obj) return;
    int64_t len = rd_i64(obj, MAP_LEN);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    for (int64_t i = 0; i < len; i++) {
        uint8_t *slot = entries + (size_t)i * stride;
        slot_release(kk, slot);
        slot_release(vk, slot + ks);
    }
    wr_i64(obj, MAP_LEN, 0);
    int64_t *buckets = (int64_t *)rd_ptr(obj, MAP_BUCKETS);
    int64_t bcap = rd_i64(obj, MAP_BCAP);
    if (buckets && bcap > 0) {
        memset(buckets, 0, (size_t)bcap * sizeof(int64_t));
    }
    wr_i64(obj, MAP_TOMBS, 0);
}

uint8_t eris_map_entry_at(const void *obj, int64_t idx, uint8_t *kout, uint8_t *vout) {
    if (!obj) return 0;
    int64_t len = rd_i64(obj, MAP_LEN);
    if (idx < 0 || idx >= len) return 0;
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    const uint8_t *slot = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES) + (size_t)idx * stride;
    if (kout && ks > 0) {
        memcpy(kout, slot, (size_t)ks);
        slot_retain(kk, slot);
    }
    if (vout && vs > 0) {
        memcpy(vout, slot + ks, (size_t)vs);
        slot_retain(vk, slot + ks);
    }
    return 1;
}

/* ---- parse_int / parse_float ---- */
int64_t eris_parse_int(const uint8_t *ptr, int64_t len, int64_t *out) {
    if (!ptr || len <= 0) return 0;
    int64_t i = 0;
    while (i < len && isspace((unsigned char)ptr[i])) i++;
    if (i >= len) return 0;
    int neg = 0;
    if (ptr[i] == '-') { neg = 1; i++; }
    else if (ptr[i] == '+') { i++; }
    if (i >= len) return 0;
    int base = 10;
    if (ptr[i] == '0' && i + 1 < len && (ptr[i + 1] == 'x' || ptr[i + 1] == 'X')) {
        base = 16;
        i += 2;
        if (i >= len) return 0;
    }
    int64_t start = i;
    int64_t acc = 0;
    while (i < len) {
        unsigned char c = ptr[i];
        int d = -1;
        if (c >= '0' && c <= '9') d = c - '0';
        else if (base == 16 && c >= 'a' && c <= 'f') d = 10 + (c - 'a');
        else if (base == 16 && c >= 'A' && c <= 'F') d = 10 + (c - 'A');
        if (d < 0 || d >= base) break;
        acc = acc * base + d;
        i++;
    }
    if (i == start) return 0;
    if (neg) acc = -acc;
    if (out) *out = acc;
    return 1;
}

int64_t eris_parse_float(const uint8_t *ptr, int64_t len, double *out) {
    if (!ptr || len <= 0) return 0;
    char buf[256];
    int64_t a = 0;
    while (a < len && isspace((unsigned char)ptr[a])) a++;
    int64_t n = len - a;
    if (n <= 0) return 0;
    if (n >= (int64_t)sizeof(buf)) n = (int64_t)sizeof(buf) - 1;
    memcpy(buf, ptr + a, (size_t)n);
    buf[n] = '\0';
    errno = 0;
    char *end = NULL;
    double v = strtod(buf, &end);
    if (end == buf || isnan(v)) return 0;
    if (out) *out = v;
    return 1;
}

static int cp_in_ranges(uint32_t cp, const uint32_t r[][2], size_t n) {
    size_t lo = 0, hi = n;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        if (cp < r[mid][0]) hi = mid;
        else if (cp > r[mid][1]) lo = mid + 1;
        else return 1;
    }
    return 0;
}

static const uint32_t k_alpha_ranges[][2] = {
    {0x41,0x5A}, {0x61,0x7A}, {0xAA,0xAA}, {0xB5,0xB5}, {0xBA,0xBA}, {0xC0,0xD6},
    {0xD8,0xF6}, {0xF8,0x2C1}, {0x2C6,0x2D1}, {0x2E0,0x2E4}, {0x2EC,0x2EC}, {0x2EE,0x2EE},
    {0x370,0x374}, {0x376,0x377}, {0x37A,0x37D}, {0x37F,0x37F}, {0x386,0x386}, {0x388,0x38A},
    {0x38C,0x38C}, {0x38E,0x3A1}, {0x3A3,0x3F5}, {0x3F7,0x481}, {0x48A,0x52F}, {0x531,0x556},
    {0x559,0x559}, {0x560,0x588}, {0x5D0,0x5EA}, {0x5EF,0x5F2}, {0x620,0x64A}, {0x66E,0x66F},
    {0x671,0x6D3}, {0x6D5,0x6D5}, {0x6E5,0x6E6}, {0x6EE,0x6EF}, {0x6FA,0x6FC}, {0x6FF,0x6FF},
    {0x710,0x710}, {0x712,0x72F}, {0x74D,0x7A5}, {0x7B1,0x7B1}, {0x7CA,0x7EA}, {0x7F4,0x7F5},
    {0x7FA,0x7FA}, {0x800,0x815}, {0x81A,0x81A}, {0x824,0x824}, {0x828,0x828}, {0x840,0x858},
    {0x860,0x86A}, {0x870,0x887}, {0x889,0x88E}, {0x8A0,0x8C9}, {0x904,0x939}, {0x93D,0x93D},
    {0x950,0x950}, {0x958,0x961}, {0x971,0x980}, {0x985,0x98C}, {0x98F,0x990}, {0x993,0x9A8},
    {0x9AA,0x9B0}, {0x9B2,0x9B2}, {0x9B6,0x9B9}, {0x9BD,0x9BD}, {0x9CE,0x9CE}, {0x9DC,0x9DD},
    {0x9DF,0x9E1}, {0x9F0,0x9F1}, {0x9FC,0x9FC}, {0xA05,0xA0A}, {0xA0F,0xA10}, {0xA13,0xA28},
    {0xA2A,0xA30}, {0xA32,0xA33}, {0xA35,0xA36}, {0xA38,0xA39}, {0xA59,0xA5C}, {0xA5E,0xA5E},
    {0xA72,0xA74}, {0xA85,0xA8D}, {0xA8F,0xA91}, {0xA93,0xAA8}, {0xAAA,0xAB0}, {0xAB2,0xAB3},
    {0xAB5,0xAB9}, {0xABD,0xABD}, {0xAD0,0xAD0}, {0xAE0,0xAE1}, {0xAF9,0xAF9}, {0xB05,0xB0C},
    {0xB0F,0xB10}, {0xB13,0xB28}, {0xB2A,0xB30}, {0xB32,0xB33}, {0xB35,0xB39}, {0xB3D,0xB3D},
    {0xB5C,0xB5D}, {0xB5F,0xB61}, {0xB71,0xB71}, {0xB83,0xB83}, {0xB85,0xB8A}, {0xB8E,0xB90},
    {0xB92,0xB95}, {0xB99,0xB9A}, {0xB9C,0xB9C}, {0xB9E,0xB9F}, {0xBA3,0xBA4}, {0xBA8,0xBAA},
    {0xBAE,0xBB9}, {0xBD0,0xBD0}, {0xC05,0xC0C}, {0xC0E,0xC10}, {0xC12,0xC28}, {0xC2A,0xC39},
    {0xC3D,0xC3D}, {0xC58,0xC5A}, {0xC5D,0xC5D}, {0xC60,0xC61}, {0xC80,0xC80}, {0xC85,0xC8C},
    {0xC8E,0xC90}, {0xC92,0xCA8}, {0xCAA,0xCB3}, {0xCB5,0xCB9}, {0xCBD,0xCBD}, {0xCDD,0xCDE},
    {0xCE0,0xCE1}, {0xCF1,0xCF2}, {0xD04,0xD0C}, {0xD0E,0xD10}, {0xD12,0xD3A}, {0xD3D,0xD3D},
    {0xD4E,0xD4E}, {0xD54,0xD56}, {0xD5F,0xD61}, {0xD7A,0xD7F}, {0xD85,0xD96}, {0xD9A,0xDB1},
    {0xDB3,0xDBB}, {0xDBD,0xDBD}, {0xDC0,0xDC6}, {0xE01,0xE30}, {0xE32,0xE33}, {0xE40,0xE46},
    {0xE81,0xE82}, {0xE84,0xE84}, {0xE86,0xE8A}, {0xE8C,0xEA3}, {0xEA5,0xEA5}, {0xEA7,0xEB0},
    {0xEB2,0xEB3}, {0xEBD,0xEBD}, {0xEC0,0xEC4}, {0xEC6,0xEC6}, {0xEDC,0xEDF}, {0xF00,0xF00},
    {0xF40,0xF47}, {0xF49,0xF6C}, {0xF88,0xF8C}, {0x1000,0x102A}, {0x103F,0x103F}, {0x1050,0x1055},
    {0x105A,0x105D}, {0x1061,0x1061}, {0x1065,0x1066}, {0x106E,0x1070}, {0x1075,0x1081}, {0x108E,0x108E},
    {0x10A0,0x10C5}, {0x10C7,0x10C7}, {0x10CD,0x10CD}, {0x10D0,0x10FA}, {0x10FC,0x1248}, {0x124A,0x124D},
    {0x1250,0x1256}, {0x1258,0x1258}, {0x125A,0x125D}, {0x1260,0x1288}, {0x128A,0x128D}, {0x1290,0x12B0},
    {0x12B2,0x12B5}, {0x12B8,0x12BE}, {0x12C0,0x12C0}, {0x12C2,0x12C5}, {0x12C8,0x12D6}, {0x12D8,0x1310},
    {0x1312,0x1315}, {0x1318,0x135A}, {0x1380,0x138F}, {0x13A0,0x13F5}, {0x13F8,0x13FD}, {0x1401,0x166C},
    {0x166F,0x167F}, {0x1681,0x169A}, {0x16A0,0x16EA}, {0x16EE,0x16F8}, {0x1700,0x1711}, {0x171F,0x1731},
    {0x1740,0x1751}, {0x1760,0x176C}, {0x176E,0x1770}, {0x1780,0x17B3}, {0x17D7,0x17D7}, {0x17DC,0x17DC},
    {0x1820,0x1878}, {0x1880,0x1884}, {0x1887,0x18A8}, {0x18AA,0x18AA}, {0x18B0,0x18F5}, {0x1900,0x191E},
    {0x1950,0x196D}, {0x1970,0x1974}, {0x1980,0x19AB}, {0x19B0,0x19C9}, {0x1A00,0x1A16}, {0x1A20,0x1A54},
    {0x1AA7,0x1AA7}, {0x1B05,0x1B33}, {0x1B45,0x1B4C}, {0x1B83,0x1BA0}, {0x1BAE,0x1BAF}, {0x1BBA,0x1BE5},
    {0x1C00,0x1C23}, {0x1C4D,0x1C4F}, {0x1C5A,0x1C7D}, {0x1C80,0x1C88}, {0x1C90,0x1CBA}, {0x1CBD,0x1CBF},
    {0x1CE9,0x1CEC}, {0x1CEE,0x1CF3}, {0x1CF5,0x1CF6}, {0x1CFA,0x1CFA}, {0x1D00,0x1DBF}, {0x1E00,0x1F15},
    {0x1F18,0x1F1D}, {0x1F20,0x1F45}, {0x1F48,0x1F4D}, {0x1F50,0x1F57}, {0x1F59,0x1F59}, {0x1F5B,0x1F5B},
    {0x1F5D,0x1F5D}, {0x1F5F,0x1F7D}, {0x1F80,0x1FB4}, {0x1FB6,0x1FBC}, {0x1FBE,0x1FBE}, {0x1FC2,0x1FC4},
    {0x1FC6,0x1FCC}, {0x1FD0,0x1FD3}, {0x1FD6,0x1FDB}, {0x1FE0,0x1FEC}, {0x1FF2,0x1FF4}, {0x1FF6,0x1FFC},
    {0x2071,0x2071}, {0x207F,0x207F}, {0x2090,0x209C}, {0x2102,0x2102}, {0x2107,0x2107}, {0x210A,0x2113},
    {0x2115,0x2115}, {0x2119,0x211D}, {0x2124,0x2124}, {0x2126,0x2126}, {0x2128,0x2128}, {0x212A,0x212D},
    {0x212F,0x2139}, {0x213C,0x213F}, {0x2145,0x2149}, {0x214E,0x214E}, {0x2160,0x2188}, {0x2C00,0x2CE4},
    {0x2CEB,0x2CEE}, {0x2CF2,0x2CF3}, {0x2D00,0x2D25}, {0x2D27,0x2D27}, {0x2D2D,0x2D2D}, {0x2D30,0x2D67},
    {0x2D6F,0x2D6F}, {0x2D80,0x2D96}, {0x2DA0,0x2DA6}, {0x2DA8,0x2DAE}, {0x2DB0,0x2DB6}, {0x2DB8,0x2DBE},
    {0x2DC0,0x2DC6}, {0x2DC8,0x2DCE}, {0x2DD0,0x2DD6}, {0x2DD8,0x2DDE}, {0x2E2F,0x2E2F}, {0x3005,0x3007},
    {0x3021,0x3029}, {0x3031,0x3035}, {0x3038,0x303C}, {0x3041,0x3096}, {0x309D,0x309F}, {0x30A1,0x30FA},
    {0x30FC,0x30FF}, {0x3105,0x312F}, {0x3131,0x318E}, {0x31A0,0x31BF}, {0x31F0,0x31FF}, {0x3400,0x4DBF},
    {0x4E00,0xA48C}, {0xA4D0,0xA4FD}, {0xA500,0xA60C}, {0xA610,0xA61F}, {0xA62A,0xA62B}, {0xA640,0xA66E},
    {0xA67F,0xA69D}, {0xA6A0,0xA6EF}, {0xA717,0xA71F}, {0xA722,0xA788}, {0xA78B,0xA7CA}, {0xA7D0,0xA7D1},
    {0xA7D3,0xA7D3}, {0xA7D5,0xA7D9}, {0xA7F2,0xA801}, {0xA803,0xA805}, {0xA807,0xA80A}, {0xA80C,0xA822},
    {0xA840,0xA873}, {0xA882,0xA8B3}, {0xA8F2,0xA8F7}, {0xA8FB,0xA8FB}, {0xA8FD,0xA8FE}, {0xA90A,0xA925},
    {0xA930,0xA946}, {0xA960,0xA97C}, {0xA984,0xA9B2}, {0xA9CF,0xA9CF}, {0xA9E0,0xA9E4}, {0xA9E6,0xA9EF},
    {0xA9FA,0xA9FE}, {0xAA00,0xAA28}, {0xAA40,0xAA42}, {0xAA44,0xAA4B}, {0xAA60,0xAA76}, {0xAA7A,0xAA7A},
    {0xAA7E,0xAAAF}, {0xAAB1,0xAAB1}, {0xAAB5,0xAAB6}, {0xAAB9,0xAABD}, {0xAAC0,0xAAC0}, {0xAAC2,0xAAC2},
    {0xAADB,0xAADD}, {0xAAE0,0xAAEA}, {0xAAF2,0xAAF4}, {0xAB01,0xAB06}, {0xAB09,0xAB0E}, {0xAB11,0xAB16},
    {0xAB20,0xAB26}, {0xAB28,0xAB2E}, {0xAB30,0xAB5A}, {0xAB5C,0xAB69}, {0xAB70,0xABE2}, {0xAC00,0xD7A3},
    {0xD7B0,0xD7C6}, {0xD7CB,0xD7FB}, {0xF900,0xFA6D}, {0xFA70,0xFAD9}, {0xFB00,0xFB06}, {0xFB13,0xFB17},
    {0xFB1D,0xFB1D}, {0xFB1F,0xFB28}, {0xFB2A,0xFB36}, {0xFB38,0xFB3C}, {0xFB3E,0xFB3E}, {0xFB40,0xFB41},
    {0xFB43,0xFB44}, {0xFB46,0xFBB1}, {0xFBD3,0xFD3D}, {0xFD50,0xFD8F}, {0xFD92,0xFDC7}, {0xFDF0,0xFDFB},
    {0xFE70,0xFE74}, {0xFE76,0xFEFC}, {0xFF21,0xFF3A}, {0xFF41,0xFF5A}, {0xFF66,0xFFBE}, {0xFFC2,0xFFC7},
    {0xFFCA,0xFFCF}, {0xFFD2,0xFFD7}, {0xFFDA,0xFFDC}, {0x10000,0x1000B}, {0x1000D,0x10026}, {0x10028,0x1003A},
    {0x1003C,0x1003D}, {0x1003F,0x1004D}, {0x10050,0x1005D}, {0x10080,0x100FA}, {0x10140,0x10174}, {0x10280,0x1029C},
    {0x102A0,0x102D0}, {0x10300,0x1031F}, {0x1032D,0x1034A}, {0x10350,0x10375}, {0x10380,0x1039D}, {0x103A0,0x103C3},
    {0x103C8,0x103CF}, {0x103D1,0x103D5}, {0x10400,0x1049D}, {0x104B0,0x104D3}, {0x104D8,0x104FB}, {0x10500,0x10527},
    {0x10530,0x10563}, {0x10570,0x1057A}, {0x1057C,0x1058A}, {0x1058C,0x10592}, {0x10594,0x10595}, {0x10597,0x105A1},
    {0x105A3,0x105B1}, {0x105B3,0x105B9}, {0x105BB,0x105BC}, {0x10600,0x10736}, {0x10740,0x10755}, {0x10760,0x10767},
    {0x10780,0x10785}, {0x10787,0x107B0}, {0x107B2,0x107BA}, {0x10800,0x10805}, {0x10808,0x10808}, {0x1080A,0x10835},
    {0x10837,0x10838}, {0x1083C,0x1083C}, {0x1083F,0x10855}, {0x10860,0x10876}, {0x10880,0x1089E}, {0x108E0,0x108F2},
    {0x108F4,0x108F5}, {0x10900,0x10915}, {0x10920,0x10939}, {0x10980,0x109B7}, {0x109BE,0x109BF}, {0x10A00,0x10A00},
    {0x10A10,0x10A13}, {0x10A15,0x10A17}, {0x10A19,0x10A35}, {0x10A60,0x10A7C}, {0x10A80,0x10A9C}, {0x10AC0,0x10AC7},
    {0x10AC9,0x10AE4}, {0x10B00,0x10B35}, {0x10B40,0x10B55}, {0x10B60,0x10B72}, {0x10B80,0x10B91}, {0x10C00,0x10C48},
    {0x10C80,0x10CB2}, {0x10CC0,0x10CF2}, {0x10D00,0x10D23}, {0x10E80,0x10EA9}, {0x10EB0,0x10EB1}, {0x10F00,0x10F1C},
    {0x10F27,0x10F27}, {0x10F30,0x10F45}, {0x10F70,0x10F81}, {0x10FB0,0x10FC4}, {0x10FE0,0x10FF6}, {0x11003,0x11037},
    {0x11071,0x11072}, {0x11075,0x11075}, {0x11083,0x110AF}, {0x110D0,0x110E8}, {0x11103,0x11126}, {0x11144,0x11144},
    {0x11147,0x11147}, {0x11150,0x11172}, {0x11176,0x11176}, {0x11183,0x111B2}, {0x111C1,0x111C4}, {0x111DA,0x111DA},
    {0x111DC,0x111DC}, {0x11200,0x11211}, {0x11213,0x1122B}, {0x11280,0x11286}, {0x11288,0x11288}, {0x1128A,0x1128D},
    {0x1128F,0x1129D}, {0x1129F,0x112A8}, {0x112B0,0x112DE}, {0x11305,0x1130C}, {0x1130F,0x11310}, {0x11313,0x11328},
    {0x1132A,0x11330}, {0x11332,0x11333}, {0x11335,0x11339}, {0x1133D,0x1133D}, {0x11350,0x11350}, {0x1135D,0x11361},
    {0x11400,0x11434}, {0x11447,0x1144A}, {0x1145F,0x11461}, {0x11480,0x114AF}, {0x114C4,0x114C5}, {0x114C7,0x114C7},
    {0x11580,0x115AE}, {0x115D8,0x115DB}, {0x11600,0x1162F}, {0x11644,0x11644}, {0x11680,0x116AA}, {0x116B8,0x116B8},
    {0x11700,0x1171A}, {0x11740,0x11746}, {0x11800,0x1182B}, {0x118A0,0x118DF}, {0x118FF,0x11906}, {0x11909,0x11909},
    {0x1190C,0x11913}, {0x11915,0x11916}, {0x11918,0x1192F}, {0x1193F,0x1193F}, {0x11941,0x11941}, {0x119A0,0x119A7},
    {0x119AA,0x119D0}, {0x119E1,0x119E1}, {0x119E3,0x119E3}, {0x11A00,0x11A00}, {0x11A0B,0x11A32}, {0x11A3A,0x11A3A},
    {0x11A50,0x11A50}, {0x11A5C,0x11A89}, {0x11A9D,0x11A9D}, {0x11AB0,0x11AF8}, {0x11C00,0x11C08}, {0x11C0A,0x11C2E},
    {0x11C40,0x11C40}, {0x11C72,0x11C8F}, {0x11D00,0x11D06}, {0x11D08,0x11D09}, {0x11D0B,0x11D30}, {0x11D46,0x11D46},
    {0x11D60,0x11D65}, {0x11D67,0x11D68}, {0x11D6A,0x11D89}, {0x11D98,0x11D98}, {0x11EE0,0x11EF2}, {0x11FB0,0x11FB0},
    {0x12000,0x12399}, {0x12400,0x1246E}, {0x12480,0x12543}, {0x12F90,0x12FF0}, {0x13000,0x1342E}, {0x14400,0x14646},
    {0x16800,0x16A38}, {0x16A40,0x16A5E}, {0x16A70,0x16ABE}, {0x16AD0,0x16AED}, {0x16B00,0x16B2F}, {0x16B40,0x16B43},
    {0x16B63,0x16B77}, {0x16B7D,0x16B8F}, {0x16E40,0x16E7F}, {0x16F00,0x16F4A}, {0x16F50,0x16F50}, {0x16F93,0x16F9F},
    {0x16FE0,0x16FE1}, {0x16FE3,0x16FE3}, {0x17000,0x187F7}, {0x18800,0x18CD5}, {0x18D00,0x18D08}, {0x1AFF0,0x1AFF3},
    {0x1AFF5,0x1AFFB}, {0x1AFFD,0x1AFFE}, {0x1B000,0x1B122}, {0x1B150,0x1B152}, {0x1B164,0x1B167}, {0x1B170,0x1B2FB},
    {0x1BC00,0x1BC6A}, {0x1BC70,0x1BC7C}, {0x1BC80,0x1BC88}, {0x1BC90,0x1BC99}, {0x1D400,0x1D454}, {0x1D456,0x1D49C},
    {0x1D49E,0x1D49F}, {0x1D4A2,0x1D4A2}, {0x1D4A5,0x1D4A6}, {0x1D4A9,0x1D4AC}, {0x1D4AE,0x1D4B9}, {0x1D4BB,0x1D4BB},
    {0x1D4BD,0x1D4C3}, {0x1D4C5,0x1D505}, {0x1D507,0x1D50A}, {0x1D50D,0x1D514}, {0x1D516,0x1D51C}, {0x1D51E,0x1D539},
    {0x1D53B,0x1D53E}, {0x1D540,0x1D544}, {0x1D546,0x1D546}, {0x1D54A,0x1D550}, {0x1D552,0x1D6A5}, {0x1D6A8,0x1D6C0},
    {0x1D6C2,0x1D6DA}, {0x1D6DC,0x1D6FA}, {0x1D6FC,0x1D714}, {0x1D716,0x1D734}, {0x1D736,0x1D74E}, {0x1D750,0x1D76E},
    {0x1D770,0x1D788}, {0x1D78A,0x1D7A8}, {0x1D7AA,0x1D7C2}, {0x1D7C4,0x1D7CB}, {0x1DF00,0x1DF1E}, {0x1E100,0x1E12C},
    {0x1E137,0x1E13D}, {0x1E14E,0x1E14E}, {0x1E290,0x1E2AD}, {0x1E2C0,0x1E2EB}, {0x1E7E0,0x1E7E6}, {0x1E7E8,0x1E7EB},
    {0x1E7ED,0x1E7EE}, {0x1E7F0,0x1E7FE}, {0x1E800,0x1E8C4}, {0x1E900,0x1E943}, {0x1E94B,0x1E94B}, {0x1EE00,0x1EE03},
    {0x1EE05,0x1EE1F}, {0x1EE21,0x1EE22}, {0x1EE24,0x1EE24}, {0x1EE27,0x1EE27}, {0x1EE29,0x1EE32}, {0x1EE34,0x1EE37},
    {0x1EE39,0x1EE39}, {0x1EE3B,0x1EE3B}, {0x1EE42,0x1EE42}, {0x1EE47,0x1EE47}, {0x1EE49,0x1EE49}, {0x1EE4B,0x1EE4B},
    {0x1EE4D,0x1EE4F}, {0x1EE51,0x1EE52}, {0x1EE54,0x1EE54}, {0x1EE57,0x1EE57}, {0x1EE59,0x1EE59}, {0x1EE5B,0x1EE5B},
    {0x1EE5D,0x1EE5D}, {0x1EE5F,0x1EE5F}, {0x1EE61,0x1EE62}, {0x1EE64,0x1EE64}, {0x1EE67,0x1EE6A}, {0x1EE6C,0x1EE72},
    {0x1EE74,0x1EE77}, {0x1EE79,0x1EE7C}, {0x1EE7E,0x1EE7E}, {0x1EE80,0x1EE89}, {0x1EE8B,0x1EE9B}, {0x1EEA1,0x1EEA3},
    {0x1EEA5,0x1EEA9}, {0x1EEAB,0x1EEBB}, {0x20000,0x2A6DF}, {0x2A700,0x2B738}, {0x2B740,0x2B81D}, {0x2B820,0x2CEA1},
    {0x2CEB0,0x2EBE0}, {0x2F800,0x2FA1D}, {0x30000,0x3134A},
};
static const size_t k_alpha_ranges_len = 651;
static const uint32_t k_alnum_ranges[][2] = {
    {0x30,0x39}, {0x41,0x5A}, {0x61,0x7A}, {0xAA,0xAA}, {0xB2,0xB3}, {0xB5,0xB5},
    {0xB9,0xBA}, {0xBC,0xBE}, {0xC0,0xD6}, {0xD8,0xF6}, {0xF8,0x2C1}, {0x2C6,0x2D1},
    {0x2E0,0x2E4}, {0x2EC,0x2EC}, {0x2EE,0x2EE}, {0x370,0x374}, {0x376,0x377}, {0x37A,0x37D},
    {0x37F,0x37F}, {0x386,0x386}, {0x388,0x38A}, {0x38C,0x38C}, {0x38E,0x3A1}, {0x3A3,0x3F5},
    {0x3F7,0x481}, {0x48A,0x52F}, {0x531,0x556}, {0x559,0x559}, {0x560,0x588}, {0x5D0,0x5EA},
    {0x5EF,0x5F2}, {0x620,0x64A}, {0x660,0x669}, {0x66E,0x66F}, {0x671,0x6D3}, {0x6D5,0x6D5},
    {0x6E5,0x6E6}, {0x6EE,0x6FC}, {0x6FF,0x6FF}, {0x710,0x710}, {0x712,0x72F}, {0x74D,0x7A5},
    {0x7B1,0x7B1}, {0x7C0,0x7EA}, {0x7F4,0x7F5}, {0x7FA,0x7FA}, {0x800,0x815}, {0x81A,0x81A},
    {0x824,0x824}, {0x828,0x828}, {0x840,0x858}, {0x860,0x86A}, {0x870,0x887}, {0x889,0x88E},
    {0x8A0,0x8C9}, {0x904,0x939}, {0x93D,0x93D}, {0x950,0x950}, {0x958,0x961}, {0x966,0x96F},
    {0x971,0x980}, {0x985,0x98C}, {0x98F,0x990}, {0x993,0x9A8}, {0x9AA,0x9B0}, {0x9B2,0x9B2},
    {0x9B6,0x9B9}, {0x9BD,0x9BD}, {0x9CE,0x9CE}, {0x9DC,0x9DD}, {0x9DF,0x9E1}, {0x9E6,0x9F1},
    {0x9F4,0x9F9}, {0x9FC,0x9FC}, {0xA05,0xA0A}, {0xA0F,0xA10}, {0xA13,0xA28}, {0xA2A,0xA30},
    {0xA32,0xA33}, {0xA35,0xA36}, {0xA38,0xA39}, {0xA59,0xA5C}, {0xA5E,0xA5E}, {0xA66,0xA6F},
    {0xA72,0xA74}, {0xA85,0xA8D}, {0xA8F,0xA91}, {0xA93,0xAA8}, {0xAAA,0xAB0}, {0xAB2,0xAB3},
    {0xAB5,0xAB9}, {0xABD,0xABD}, {0xAD0,0xAD0}, {0xAE0,0xAE1}, {0xAE6,0xAEF}, {0xAF9,0xAF9},
    {0xB05,0xB0C}, {0xB0F,0xB10}, {0xB13,0xB28}, {0xB2A,0xB30}, {0xB32,0xB33}, {0xB35,0xB39},
    {0xB3D,0xB3D}, {0xB5C,0xB5D}, {0xB5F,0xB61}, {0xB66,0xB6F}, {0xB71,0xB77}, {0xB83,0xB83},
    {0xB85,0xB8A}, {0xB8E,0xB90}, {0xB92,0xB95}, {0xB99,0xB9A}, {0xB9C,0xB9C}, {0xB9E,0xB9F},
    {0xBA3,0xBA4}, {0xBA8,0xBAA}, {0xBAE,0xBB9}, {0xBD0,0xBD0}, {0xBE6,0xBF2}, {0xC05,0xC0C},
    {0xC0E,0xC10}, {0xC12,0xC28}, {0xC2A,0xC39}, {0xC3D,0xC3D}, {0xC58,0xC5A}, {0xC5D,0xC5D},
    {0xC60,0xC61}, {0xC66,0xC6F}, {0xC78,0xC7E}, {0xC80,0xC80}, {0xC85,0xC8C}, {0xC8E,0xC90},
    {0xC92,0xCA8}, {0xCAA,0xCB3}, {0xCB5,0xCB9}, {0xCBD,0xCBD}, {0xCDD,0xCDE}, {0xCE0,0xCE1},
    {0xCE6,0xCEF}, {0xCF1,0xCF2}, {0xD04,0xD0C}, {0xD0E,0xD10}, {0xD12,0xD3A}, {0xD3D,0xD3D},
    {0xD4E,0xD4E}, {0xD54,0xD56}, {0xD58,0xD61}, {0xD66,0xD78}, {0xD7A,0xD7F}, {0xD85,0xD96},
    {0xD9A,0xDB1}, {0xDB3,0xDBB}, {0xDBD,0xDBD}, {0xDC0,0xDC6}, {0xDE6,0xDEF}, {0xE01,0xE30},
    {0xE32,0xE33}, {0xE40,0xE46}, {0xE50,0xE59}, {0xE81,0xE82}, {0xE84,0xE84}, {0xE86,0xE8A},
    {0xE8C,0xEA3}, {0xEA5,0xEA5}, {0xEA7,0xEB0}, {0xEB2,0xEB3}, {0xEBD,0xEBD}, {0xEC0,0xEC4},
    {0xEC6,0xEC6}, {0xED0,0xED9}, {0xEDC,0xEDF}, {0xF00,0xF00}, {0xF20,0xF33}, {0xF40,0xF47},
    {0xF49,0xF6C}, {0xF88,0xF8C}, {0x1000,0x102A}, {0x103F,0x1049}, {0x1050,0x1055}, {0x105A,0x105D},
    {0x1061,0x1061}, {0x1065,0x1066}, {0x106E,0x1070}, {0x1075,0x1081}, {0x108E,0x108E}, {0x1090,0x1099},
    {0x10A0,0x10C5}, {0x10C7,0x10C7}, {0x10CD,0x10CD}, {0x10D0,0x10FA}, {0x10FC,0x1248}, {0x124A,0x124D},
    {0x1250,0x1256}, {0x1258,0x1258}, {0x125A,0x125D}, {0x1260,0x1288}, {0x128A,0x128D}, {0x1290,0x12B0},
    {0x12B2,0x12B5}, {0x12B8,0x12BE}, {0x12C0,0x12C0}, {0x12C2,0x12C5}, {0x12C8,0x12D6}, {0x12D8,0x1310},
    {0x1312,0x1315}, {0x1318,0x135A}, {0x1369,0x137C}, {0x1380,0x138F}, {0x13A0,0x13F5}, {0x13F8,0x13FD},
    {0x1401,0x166C}, {0x166F,0x167F}, {0x1681,0x169A}, {0x16A0,0x16EA}, {0x16EE,0x16F8}, {0x1700,0x1711},
    {0x171F,0x1731}, {0x1740,0x1751}, {0x1760,0x176C}, {0x176E,0x1770}, {0x1780,0x17B3}, {0x17D7,0x17D7},
    {0x17DC,0x17DC}, {0x17E0,0x17E9}, {0x17F0,0x17F9}, {0x1810,0x1819}, {0x1820,0x1878}, {0x1880,0x1884},
    {0x1887,0x18A8}, {0x18AA,0x18AA}, {0x18B0,0x18F5}, {0x1900,0x191E}, {0x1946,0x196D}, {0x1970,0x1974},
    {0x1980,0x19AB}, {0x19B0,0x19C9}, {0x19D0,0x19DA}, {0x1A00,0x1A16}, {0x1A20,0x1A54}, {0x1A80,0x1A89},
    {0x1A90,0x1A99}, {0x1AA7,0x1AA7}, {0x1B05,0x1B33}, {0x1B45,0x1B4C}, {0x1B50,0x1B59}, {0x1B83,0x1BA0},
    {0x1BAE,0x1BE5}, {0x1C00,0x1C23}, {0x1C40,0x1C49}, {0x1C4D,0x1C7D}, {0x1C80,0x1C88}, {0x1C90,0x1CBA},
    {0x1CBD,0x1CBF}, {0x1CE9,0x1CEC}, {0x1CEE,0x1CF3}, {0x1CF5,0x1CF6}, {0x1CFA,0x1CFA}, {0x1D00,0x1DBF},
    {0x1E00,0x1F15}, {0x1F18,0x1F1D}, {0x1F20,0x1F45}, {0x1F48,0x1F4D}, {0x1F50,0x1F57}, {0x1F59,0x1F59},
    {0x1F5B,0x1F5B}, {0x1F5D,0x1F5D}, {0x1F5F,0x1F7D}, {0x1F80,0x1FB4}, {0x1FB6,0x1FBC}, {0x1FBE,0x1FBE},
    {0x1FC2,0x1FC4}, {0x1FC6,0x1FCC}, {0x1FD0,0x1FD3}, {0x1FD6,0x1FDB}, {0x1FE0,0x1FEC}, {0x1FF2,0x1FF4},
    {0x1FF6,0x1FFC}, {0x2070,0x2071}, {0x2074,0x2079}, {0x207F,0x2089}, {0x2090,0x209C}, {0x2102,0x2102},
    {0x2107,0x2107}, {0x210A,0x2113}, {0x2115,0x2115}, {0x2119,0x211D}, {0x2124,0x2124}, {0x2126,0x2126},
    {0x2128,0x2128}, {0x212A,0x212D}, {0x212F,0x2139}, {0x213C,0x213F}, {0x2145,0x2149}, {0x214E,0x214E},
    {0x2150,0x2189}, {0x2460,0x249B}, {0x24EA,0x24FF}, {0x2776,0x2793}, {0x2C00,0x2CE4}, {0x2CEB,0x2CEE},
    {0x2CF2,0x2CF3}, {0x2CFD,0x2CFD}, {0x2D00,0x2D25}, {0x2D27,0x2D27}, {0x2D2D,0x2D2D}, {0x2D30,0x2D67},
    {0x2D6F,0x2D6F}, {0x2D80,0x2D96}, {0x2DA0,0x2DA6}, {0x2DA8,0x2DAE}, {0x2DB0,0x2DB6}, {0x2DB8,0x2DBE},
    {0x2DC0,0x2DC6}, {0x2DC8,0x2DCE}, {0x2DD0,0x2DD6}, {0x2DD8,0x2DDE}, {0x2E2F,0x2E2F}, {0x3005,0x3007},
    {0x3021,0x3029}, {0x3031,0x3035}, {0x3038,0x303C}, {0x3041,0x3096}, {0x309D,0x309F}, {0x30A1,0x30FA},
    {0x30FC,0x30FF}, {0x3105,0x312F}, {0x3131,0x318E}, {0x3192,0x3195}, {0x31A0,0x31BF}, {0x31F0,0x31FF},
    {0x3220,0x3229}, {0x3248,0x324F}, {0x3251,0x325F}, {0x3280,0x3289}, {0x32B1,0x32BF}, {0x3400,0x4DBF},
    {0x4E00,0xA48C}, {0xA4D0,0xA4FD}, {0xA500,0xA60C}, {0xA610,0xA62B}, {0xA640,0xA66E}, {0xA67F,0xA69D},
    {0xA6A0,0xA6EF}, {0xA717,0xA71F}, {0xA722,0xA788}, {0xA78B,0xA7CA}, {0xA7D0,0xA7D1}, {0xA7D3,0xA7D3},
    {0xA7D5,0xA7D9}, {0xA7F2,0xA801}, {0xA803,0xA805}, {0xA807,0xA80A}, {0xA80C,0xA822}, {0xA830,0xA835},
    {0xA840,0xA873}, {0xA882,0xA8B3}, {0xA8D0,0xA8D9}, {0xA8F2,0xA8F7}, {0xA8FB,0xA8FB}, {0xA8FD,0xA8FE},
    {0xA900,0xA925}, {0xA930,0xA946}, {0xA960,0xA97C}, {0xA984,0xA9B2}, {0xA9CF,0xA9D9}, {0xA9E0,0xA9E4},
    {0xA9E6,0xA9FE}, {0xAA00,0xAA28}, {0xAA40,0xAA42}, {0xAA44,0xAA4B}, {0xAA50,0xAA59}, {0xAA60,0xAA76},
    {0xAA7A,0xAA7A}, {0xAA7E,0xAAAF}, {0xAAB1,0xAAB1}, {0xAAB5,0xAAB6}, {0xAAB9,0xAABD}, {0xAAC0,0xAAC0},
    {0xAAC2,0xAAC2}, {0xAADB,0xAADD}, {0xAAE0,0xAAEA}, {0xAAF2,0xAAF4}, {0xAB01,0xAB06}, {0xAB09,0xAB0E},
    {0xAB11,0xAB16}, {0xAB20,0xAB26}, {0xAB28,0xAB2E}, {0xAB30,0xAB5A}, {0xAB5C,0xAB69}, {0xAB70,0xABE2},
    {0xABF0,0xABF9}, {0xAC00,0xD7A3}, {0xD7B0,0xD7C6}, {0xD7CB,0xD7FB}, {0xF900,0xFA6D}, {0xFA70,0xFAD9},
    {0xFB00,0xFB06}, {0xFB13,0xFB17}, {0xFB1D,0xFB1D}, {0xFB1F,0xFB28}, {0xFB2A,0xFB36}, {0xFB38,0xFB3C},
    {0xFB3E,0xFB3E}, {0xFB40,0xFB41}, {0xFB43,0xFB44}, {0xFB46,0xFBB1}, {0xFBD3,0xFD3D}, {0xFD50,0xFD8F},
    {0xFD92,0xFDC7}, {0xFDF0,0xFDFB}, {0xFE70,0xFE74}, {0xFE76,0xFEFC}, {0xFF10,0xFF19}, {0xFF21,0xFF3A},
    {0xFF41,0xFF5A}, {0xFF66,0xFFBE}, {0xFFC2,0xFFC7}, {0xFFCA,0xFFCF}, {0xFFD2,0xFFD7}, {0xFFDA,0xFFDC},
    {0x10000,0x1000B}, {0x1000D,0x10026}, {0x10028,0x1003A}, {0x1003C,0x1003D}, {0x1003F,0x1004D}, {0x10050,0x1005D},
    {0x10080,0x100FA}, {0x10107,0x10133}, {0x10140,0x10178}, {0x1018A,0x1018B}, {0x10280,0x1029C}, {0x102A0,0x102D0},
    {0x102E1,0x102FB}, {0x10300,0x10323}, {0x1032D,0x1034A}, {0x10350,0x10375}, {0x10380,0x1039D}, {0x103A0,0x103C3},
    {0x103C8,0x103CF}, {0x103D1,0x103D5}, {0x10400,0x1049D}, {0x104A0,0x104A9}, {0x104B0,0x104D3}, {0x104D8,0x104FB},
    {0x10500,0x10527}, {0x10530,0x10563}, {0x10570,0x1057A}, {0x1057C,0x1058A}, {0x1058C,0x10592}, {0x10594,0x10595},
    {0x10597,0x105A1}, {0x105A3,0x105B1}, {0x105B3,0x105B9}, {0x105BB,0x105BC}, {0x10600,0x10736}, {0x10740,0x10755},
    {0x10760,0x10767}, {0x10780,0x10785}, {0x10787,0x107B0}, {0x107B2,0x107BA}, {0x10800,0x10805}, {0x10808,0x10808},
    {0x1080A,0x10835}, {0x10837,0x10838}, {0x1083C,0x1083C}, {0x1083F,0x10855}, {0x10858,0x10876}, {0x10879,0x1089E},
    {0x108A7,0x108AF}, {0x108E0,0x108F2}, {0x108F4,0x108F5}, {0x108FB,0x1091B}, {0x10920,0x10939}, {0x10980,0x109B7},
    {0x109BC,0x109CF}, {0x109D2,0x10A00}, {0x10A10,0x10A13}, {0x10A15,0x10A17}, {0x10A19,0x10A35}, {0x10A40,0x10A48},
    {0x10A60,0x10A7E}, {0x10A80,0x10A9F}, {0x10AC0,0x10AC7}, {0x10AC9,0x10AE4}, {0x10AEB,0x10AEF}, {0x10B00,0x10B35},
    {0x10B40,0x10B55}, {0x10B58,0x10B72}, {0x10B78,0x10B91}, {0x10BA9,0x10BAF}, {0x10C00,0x10C48}, {0x10C80,0x10CB2},
    {0x10CC0,0x10CF2}, {0x10CFA,0x10D23}, {0x10D30,0x10D39}, {0x10E60,0x10E7E}, {0x10E80,0x10EA9}, {0x10EB0,0x10EB1},
    {0x10F00,0x10F27}, {0x10F30,0x10F45}, {0x10F51,0x10F54}, {0x10F70,0x10F81}, {0x10FB0,0x10FCB}, {0x10FE0,0x10FF6},
    {0x11003,0x11037}, {0x11052,0x1106F}, {0x11071,0x11072}, {0x11075,0x11075}, {0x11083,0x110AF}, {0x110D0,0x110E8},
    {0x110F0,0x110F9}, {0x11103,0x11126}, {0x11136,0x1113F}, {0x11144,0x11144}, {0x11147,0x11147}, {0x11150,0x11172},
    {0x11176,0x11176}, {0x11183,0x111B2}, {0x111C1,0x111C4}, {0x111D0,0x111DA}, {0x111DC,0x111DC}, {0x111E1,0x111F4},
    {0x11200,0x11211}, {0x11213,0x1122B}, {0x11280,0x11286}, {0x11288,0x11288}, {0x1128A,0x1128D}, {0x1128F,0x1129D},
    {0x1129F,0x112A8}, {0x112B0,0x112DE}, {0x112F0,0x112F9}, {0x11305,0x1130C}, {0x1130F,0x11310}, {0x11313,0x11328},
    {0x1132A,0x11330}, {0x11332,0x11333}, {0x11335,0x11339}, {0x1133D,0x1133D}, {0x11350,0x11350}, {0x1135D,0x11361},
    {0x11400,0x11434}, {0x11447,0x1144A}, {0x11450,0x11459}, {0x1145F,0x11461}, {0x11480,0x114AF}, {0x114C4,0x114C5},
    {0x114C7,0x114C7}, {0x114D0,0x114D9}, {0x11580,0x115AE}, {0x115D8,0x115DB}, {0x11600,0x1162F}, {0x11644,0x11644},
    {0x11650,0x11659}, {0x11680,0x116AA}, {0x116B8,0x116B8}, {0x116C0,0x116C9}, {0x11700,0x1171A}, {0x11730,0x1173B},
    {0x11740,0x11746}, {0x11800,0x1182B}, {0x118A0,0x118F2}, {0x118FF,0x11906}, {0x11909,0x11909}, {0x1190C,0x11913},
    {0x11915,0x11916}, {0x11918,0x1192F}, {0x1193F,0x1193F}, {0x11941,0x11941}, {0x11950,0x11959}, {0x119A0,0x119A7},
    {0x119AA,0x119D0}, {0x119E1,0x119E1}, {0x119E3,0x119E3}, {0x11A00,0x11A00}, {0x11A0B,0x11A32}, {0x11A3A,0x11A3A},
    {0x11A50,0x11A50}, {0x11A5C,0x11A89}, {0x11A9D,0x11A9D}, {0x11AB0,0x11AF8}, {0x11C00,0x11C08}, {0x11C0A,0x11C2E},
    {0x11C40,0x11C40}, {0x11C50,0x11C6C}, {0x11C72,0x11C8F}, {0x11D00,0x11D06}, {0x11D08,0x11D09}, {0x11D0B,0x11D30},
    {0x11D46,0x11D46}, {0x11D50,0x11D59}, {0x11D60,0x11D65}, {0x11D67,0x11D68}, {0x11D6A,0x11D89}, {0x11D98,0x11D98},
    {0x11DA0,0x11DA9}, {0x11EE0,0x11EF2}, {0x11FB0,0x11FB0}, {0x11FC0,0x11FD4}, {0x12000,0x12399}, {0x12400,0x1246E},
    {0x12480,0x12543}, {0x12F90,0x12FF0}, {0x13000,0x1342E}, {0x14400,0x14646}, {0x16800,0x16A38}, {0x16A40,0x16A5E},
    {0x16A60,0x16A69}, {0x16A70,0x16ABE}, {0x16AC0,0x16AC9}, {0x16AD0,0x16AED}, {0x16B00,0x16B2F}, {0x16B40,0x16B43},
    {0x16B50,0x16B59}, {0x16B5B,0x16B61}, {0x16B63,0x16B77}, {0x16B7D,0x16B8F}, {0x16E40,0x16E96}, {0x16F00,0x16F4A},
    {0x16F50,0x16F50}, {0x16F93,0x16F9F}, {0x16FE0,0x16FE1}, {0x16FE3,0x16FE3}, {0x17000,0x187F7}, {0x18800,0x18CD5},
    {0x18D00,0x18D08}, {0x1AFF0,0x1AFF3}, {0x1AFF5,0x1AFFB}, {0x1AFFD,0x1AFFE}, {0x1B000,0x1B122}, {0x1B150,0x1B152},
    {0x1B164,0x1B167}, {0x1B170,0x1B2FB}, {0x1BC00,0x1BC6A}, {0x1BC70,0x1BC7C}, {0x1BC80,0x1BC88}, {0x1BC90,0x1BC99},
    {0x1D2E0,0x1D2F3}, {0x1D360,0x1D378}, {0x1D400,0x1D454}, {0x1D456,0x1D49C}, {0x1D49E,0x1D49F}, {0x1D4A2,0x1D4A2},
    {0x1D4A5,0x1D4A6}, {0x1D4A9,0x1D4AC}, {0x1D4AE,0x1D4B9}, {0x1D4BB,0x1D4BB}, {0x1D4BD,0x1D4C3}, {0x1D4C5,0x1D505},
    {0x1D507,0x1D50A}, {0x1D50D,0x1D514}, {0x1D516,0x1D51C}, {0x1D51E,0x1D539}, {0x1D53B,0x1D53E}, {0x1D540,0x1D544},
    {0x1D546,0x1D546}, {0x1D54A,0x1D550}, {0x1D552,0x1D6A5}, {0x1D6A8,0x1D6C0}, {0x1D6C2,0x1D6DA}, {0x1D6DC,0x1D6FA},
    {0x1D6FC,0x1D714}, {0x1D716,0x1D734}, {0x1D736,0x1D74E}, {0x1D750,0x1D76E}, {0x1D770,0x1D788}, {0x1D78A,0x1D7A8},
    {0x1D7AA,0x1D7C2}, {0x1D7C4,0x1D7CB}, {0x1D7CE,0x1D7FF}, {0x1DF00,0x1DF1E}, {0x1E100,0x1E12C}, {0x1E137,0x1E13D},
    {0x1E140,0x1E149}, {0x1E14E,0x1E14E}, {0x1E290,0x1E2AD}, {0x1E2C0,0x1E2EB}, {0x1E2F0,0x1E2F9}, {0x1E7E0,0x1E7E6},
    {0x1E7E8,0x1E7EB}, {0x1E7ED,0x1E7EE}, {0x1E7F0,0x1E7FE}, {0x1E800,0x1E8C4}, {0x1E8C7,0x1E8CF}, {0x1E900,0x1E943},
    {0x1E94B,0x1E94B}, {0x1E950,0x1E959}, {0x1EC71,0x1ECAB}, {0x1ECAD,0x1ECAF}, {0x1ECB1,0x1ECB4}, {0x1ED01,0x1ED2D},
    {0x1ED2F,0x1ED3D}, {0x1EE00,0x1EE03}, {0x1EE05,0x1EE1F}, {0x1EE21,0x1EE22}, {0x1EE24,0x1EE24}, {0x1EE27,0x1EE27},
    {0x1EE29,0x1EE32}, {0x1EE34,0x1EE37}, {0x1EE39,0x1EE39}, {0x1EE3B,0x1EE3B}, {0x1EE42,0x1EE42}, {0x1EE47,0x1EE47},
    {0x1EE49,0x1EE49}, {0x1EE4B,0x1EE4B}, {0x1EE4D,0x1EE4F}, {0x1EE51,0x1EE52}, {0x1EE54,0x1EE54}, {0x1EE57,0x1EE57},
    {0x1EE59,0x1EE59}, {0x1EE5B,0x1EE5B}, {0x1EE5D,0x1EE5D}, {0x1EE5F,0x1EE5F}, {0x1EE61,0x1EE62}, {0x1EE64,0x1EE64},
    {0x1EE67,0x1EE6A}, {0x1EE6C,0x1EE72}, {0x1EE74,0x1EE77}, {0x1EE79,0x1EE7C}, {0x1EE7E,0x1EE7E}, {0x1EE80,0x1EE89},
    {0x1EE8B,0x1EE9B}, {0x1EEA1,0x1EEA3}, {0x1EEA5,0x1EEA9}, {0x1EEAB,0x1EEBB}, {0x1F100,0x1F10C}, {0x1FBF0,0x1FBF9},
    {0x20000,0x2A6DF}, {0x2A700,0x2B738}, {0x2B740,0x2B81D}, {0x2B820,0x2CEA1}, {0x2CEB0,0x2EBE0}, {0x2F800,0x2FA1D},
    {0x30000,0x3134A},
};
static const size_t k_alnum_ranges_len = 733;

uint8_t eris_char_is_alphabetic(uint32_t cp) {
    if (cp < 128) return isalpha((int)cp) ? 1 : 0;
    if (cp == 2305) return 1; /* U+0901 Other_Alphabetic */
    return cp_in_ranges(cp, k_alpha_ranges, k_alpha_ranges_len) ? 1 : 0;
}
uint8_t eris_char_is_alphanumeric(uint32_t cp) {
    if (cp < 128) return isalnum((int)cp) ? 1 : 0;
    if (cp == 2305) return 1;
    return cp_in_ranges(cp, k_alnum_ranges, k_alnum_ranges_len) ? 1 : 0;
}
void *eris_char_to_string(uint32_t cp) {
    return eris_str_from_code_point((int64_t)cp);
}

/* =====================================================================
 * Batch 6: math_random, str_at/replace/replace_all, promise_all,
 * and full JSON DOM + parser + stringify.
 * ===================================================================== */
double eris_math_random(void) {
    static int seeded = 0;
    if (!seeded) {
        seeded = 1;
        srand((unsigned int)123456789u);
    }
    return (double)rand() / ((double)RAND_MAX + 1.0);
}

void *eris_str_at(const uint8_t *s, int64_t len, int64_t idx) {
    int64_t n = utf8_char_count(s, len);
    if (idx < 0) idx = n + idx;
    if (idx < 0 || idx >= n) return NULL;
    return eris_str_char_at(s, len, idx);
}

static void *str_replace_impl(const uint8_t *s, int64_t slen,
                              const uint8_t *from, int64_t flen,
                              const uint8_t *to, int64_t tlen, int all) {
    if (flen <= 0) {
        if (!all) {
            size_t tot = (size_t)(tlen > 0 ? tlen : 0) + (size_t)(slen > 0 ? slen : 0);
            uint8_t *b = (uint8_t *)malloc(tot + 1);
            if (tlen > 0) memcpy(b, to, (size_t)tlen);
            if (slen > 0) memcpy(b + tlen, s, (size_t)slen);
            void *res = eris_str_new(b, (int64_t)tot);
            free(b);
            return res;
        }
        size_t cap = (size_t)slen + (size_t)(slen + 2) * (size_t)(tlen > 0 ? tlen : 1) + 16;
        uint8_t *b = (uint8_t *)malloc(cap);
        size_t out_len = 0;
        if (tlen > 0) { memcpy(b + out_len, to, (size_t)tlen); out_len += (size_t)tlen; }
        int64_t pos = 0;
        while (pos < slen) {
            int64_t step = 1;
            (void)utf8_decode_one(s, slen, pos, &step);
            if (out_len + (size_t)step + (size_t)(tlen > 0 ? tlen : 0) + 1 > cap) {
                cap = (out_len + (size_t)step + (size_t)(tlen > 0 ? tlen : 0) + 1) * 2;
                b = (uint8_t *)realloc(b, cap);
            }
            memcpy(b + out_len, s + pos, (size_t)step);
            out_len += (size_t)step;
            pos += step;
            if (tlen > 0) { memcpy(b + out_len, to, (size_t)tlen); out_len += (size_t)tlen; }
        }
        void *res = eris_str_new(b, (int64_t)out_len);
        free(b);
        return res;
    }
    size_t cap = (size_t)slen + 16;
    size_t out_len = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    int64_t i = 0;
    int replaced = 0;
    while (i < slen) {
        if ((!replaced || all) && i <= slen - flen &&
            memcmp(s + i, from, (size_t)flen) == 0) {
            if (out_len + (size_t)tlen + 1 > cap) {
                cap = (out_len + (size_t)tlen + 1) * 2;
                buf = (uint8_t *)realloc(buf, cap);
            }
            if (tlen > 0) memcpy(buf + out_len, to, (size_t)tlen);
            out_len += (size_t)tlen;
            i += flen;
            replaced = 1;
        } else {
            if (out_len + 2 > cap) {
                cap *= 2;
                buf = (uint8_t *)realloc(buf, cap);
            }
            buf[out_len++] = s[i++];
        }
    }
    void *res = eris_str_new(buf, (int64_t)out_len);
    free(buf);
    return res;
}

void *eris_str_replace(const uint8_t *s, int64_t slen,
                       const uint8_t *from, int64_t flen,
                       const uint8_t *to, int64_t tlen) {
    return str_replace_impl(s, slen, from, flen, to, tlen, 0);
}

void *eris_str_replace_all(const uint8_t *s, int64_t slen,
                           const uint8_t *from, int64_t flen,
                           const uint8_t *to, int64_t tlen) {
    return str_replace_impl(s, slen, from, flen, to, tlen, 1);
}

/* ---- Promise.all / Promise.race ---- */
typedef struct AllState {
    void *mu;
    void *out_prom;
    void *results;
    int64_t total;
    int64_t done;
    int settled;
    int race;
    uint64_t esize;
    uint64_t ekind;
} AllState;

typedef struct AllElemCtx {
    AllState *st;
    void *prom;
    int64_t idx;
} AllElemCtx;

static void all_elem_cb(void *raw_ctx) {
    AllElemCtx *c = (AllElemCtx *)raw_ctx;
    AllState *st = c->st;
    uint64_t out[3] = {0, 0, 0};
    uint32_t pst = eris_promise_poll(c->prom, out);
    eris_rt_mutex_lock(st->mu);
    if (st->settled) {
        eris_rt_mutex_unlock(st->mu);
        free(c);
        return;
    }
    if (pst == PROM_REJECTED) {
        st->settled = 1;
        void *op = st->out_prom;
        eris_rt_mutex_unlock(st->mu);
        eris_promise_reject(op, (void *)(uintptr_t)out[0]);
        free(c);
        return;
    }
    if (pst == PROM_FULFILLED) {
        if (st->race) {
            st->settled = 1;
            void *op = st->out_prom;
            eris_rt_mutex_unlock(st->mu);
            eris_promise_resolve(op, out[0], out[1], out[2]);
            free(c);
            return;
        }
        uint8_t *data = (uint8_t *)rd_ptr(st->results, ARR_DATA);
        uint8_t *slot = data + (size_t)c->idx * st->esize;
        if (st->esize >= 8) memcpy(slot, &out[0], 8);
        else memcpy(slot, &out[0], (size_t)st->esize);
        if (st->esize >= 16) memcpy(slot + 8, &out[1], 8);
        st->done++;
        if (st->done == st->total) {
            st->settled = 1;
            void *op = st->out_prom;
            void *res = st->results;
            eris_rt_mutex_unlock(st->mu);
            eris_promise_resolve(op, (uint64_t)(uintptr_t)res, 0, 1ULL);
            free(c);
            return;
        }
    }
    eris_rt_mutex_unlock(st->mu);
    free(c);
}

void *eris_promise_all(void *arr, uint64_t esize, uint64_t ekind, uint8_t race) {
    void *out_prom = eris_promise_new();
    int64_t len = arr ? rd_i64(arr, ARR_LEN) : 0;
    if (len == 0 && !race) {
        void *empty = rt_array_new_cap(0, (int64_t)esize, (int64_t)ekind);
        eris_promise_resolve(out_prom, (uint64_t)(uintptr_t)empty, 0, 1ULL);
        return out_prom;
    }
    AllState *st = (AllState *)calloc(1, sizeof(AllState));
    st->mu = eris_rt_mutex_new();
    st->out_prom = out_prom;
    st->total = len;
    st->race = race ? 1 : 0;
    st->esize = esize;
    st->ekind = ekind;
    if (!race) {
        st->results = rt_array_new_cap(len, (int64_t)esize, (int64_t)ekind);
        wr_i64(st->results, ARR_LEN, len);
    }
    void **proms = (void **)rd_ptr(arr, ARR_DATA);
    for (int64_t i = 0; i < len; i++) {
        AllElemCtx *c = (AllElemCtx *)malloc(sizeof(AllElemCtx));
        c->st = st;
        c->prom = proms[i];
        c->idx = i;
        eris_promise_on_settle(proms[i], all_elem_cb, c);
    }
    return out_prom;
}

/* ---- JSON DOM + Parser + Serializer ---- */
#define TAG_JSON     10
#define JSON_KIND    48
#define JSON_PAYLOAD 56
#define JSON_POS     64
#define JSON_OBJ_SZ  72
#define JSON_NULL    0
#define JSON_BOOL    1
#define JSON_INT     2
#define JSON_FLOAT   3
#define JSON_STRING  4
#define JSON_ARRAY   5
#define JSON_OBJECT  6

typedef struct JsonEntry {
    void *key; /* string obj */
    void *val; /* json obj */
} JsonEntry;

typedef struct JsonList {
    size_t len, cap;
    void *items; /* void** for array, JsonEntry* for object */
} JsonList;

static void rt_release_json(void *obj) {
    int64_t k = rd_i64(obj, JSON_KIND);
    if (k == JSON_STRING) {
        eris_release(rd_ptr(obj, JSON_PAYLOAD));
    } else if (k == JSON_ARRAY) {
        JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
        if (l) {
            void **items = (void **)l->items;
            for (size_t i = 0; i < l->len; i++) {
                eris_release(items[i]);
            }
            free(l->items);
            free(l);
        }
    } else if (k == JSON_OBJECT) {
        JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
        if (l) {
            JsonEntry *es = (JsonEntry *)l->items;
            for (size_t i = 0; i < l->len; i++) {
                eris_release(es[i].key);
                eris_release(es[i].val);
            }
            free(l->items);
            free(l);
        }
    }
}

void *eris_json_new_null(void) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_NULL);
    return o;
}
void *eris_json_new_bool(int64_t v) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_BOOL);
    wr_i64(o, JSON_PAYLOAD, v ? 1 : 0);
    return o;
}
void *eris_json_new_int(int64_t v) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_INT);
    wr_i64(o, JSON_PAYLOAD, v);
    return o;
}
void *eris_json_new_float(double v) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_FLOAT);
    uint64_t bits; memcpy(&bits, &v, 8);
    wr_i64(o, JSON_PAYLOAD, (int64_t)bits);
    return o;
}
void *eris_json_new_string(const uint8_t *p, int64_t len) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_STRING);
    wr_ptr(o, JSON_PAYLOAD, eris_str_new(p, len));
    return o;
}
void *eris_json_new_array(void) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_ARRAY);
    wr_ptr(o, JSON_PAYLOAD, calloc(1, sizeof(JsonList)));
    return o;
}
void *eris_json_new_object(void) {
    void *o = rt_alloc_obj(JSON_OBJ_SZ, TAG_JSON);
    wr_i64(o, JSON_KIND, JSON_OBJECT);
    wr_ptr(o, JSON_PAYLOAD, calloc(1, sizeof(JsonList)));
    return o;
}

int64_t eris_json_kind(void *node) {
    return node ? rd_i64(node, JSON_KIND) : JSON_NULL;
}
int64_t eris_json_as_bool(void *node) {
    return (node && rd_i64(node, JSON_KIND) == JSON_BOOL) ? rd_i64(node, JSON_PAYLOAD) : 0;
}
int64_t eris_json_as_int(void *node) {
    if (!node) return 0;
    int64_t k = rd_i64(node, JSON_KIND);
    if (k == JSON_INT) return rd_i64(node, JSON_PAYLOAD);
    if (k == JSON_FLOAT) {
        uint64_t bits = (uint64_t)rd_i64(node, JSON_PAYLOAD);
        double d; memcpy(&d, &bits, 8);
        return (int64_t)d;
    }
    return 0;
}
double eris_json_as_float(void *node) {
    if (!node) return 0.0;
    int64_t k = rd_i64(node, JSON_KIND);
    if (k == JSON_FLOAT) {
        uint64_t bits = (uint64_t)rd_i64(node, JSON_PAYLOAD);
        double d; memcpy(&d, &bits, 8);
        return d;
    }
    if (k == JSON_INT) return (double)rd_i64(node, JSON_PAYLOAD);
    return 0.0;
}
void *eris_json_as_string(void *node) {
    if (!node || rd_i64(node, JSON_KIND) != JSON_STRING) return eris_str_new(NULL, 0);
    void *s = rd_ptr(node, JSON_PAYLOAD);
    if (s) eris_retain(s);
    return s;
}
int64_t eris_json_as_char(void *node) {
    if (!node || rd_i64(node, JSON_KIND) != JSON_STRING) return 0;
    void *s = rd_ptr(node, JSON_PAYLOAD);
    if (!s) return 0;
    int64_t sl = rd_i64(s, STR_LEN);
    if (sl <= 0) return 0;
    return utf8_decode_one((const uint8_t *)s + STR_BYTES, sl, 0, NULL);
}
int64_t eris_json_len(void *node) {
    if (!node) return 0;
    int64_t k = rd_i64(node, JSON_KIND);
    if (k != JSON_ARRAY && k != JSON_OBJECT) return 0;
    JsonList *l = (JsonList *)rd_ptr(node, JSON_PAYLOAD);
    return l ? (int64_t)l->len : 0;
}
void eris_json_push(void *arr, void *val) {
    if (!arr || rd_i64(arr, JSON_KIND) != JSON_ARRAY) return;
    JsonList *l = (JsonList *)rd_ptr(arr, JSON_PAYLOAD);
    if (l->len >= l->cap) {
        l->cap = l->cap == 0 ? 8 : l->cap * 2;
        l->items = realloc(l->items, l->cap * sizeof(void *));
    }
    if (val) eris_retain(val);
    ((void **)l->items)[l->len++] = val;
}
void *eris_json_at(void *arr, int64_t idx) {
    if (!arr || rd_i64(arr, JSON_KIND) != JSON_ARRAY) return NULL;
    JsonList *l = (JsonList *)rd_ptr(arr, JSON_PAYLOAD);
    if (!l || idx < 0 || (size_t)idx >= l->len) return NULL;
    void *v = ((void **)l->items)[idx];
    if (v) eris_retain(v);
    return v;
}
void eris_json_set(void *obj, const uint8_t *kp, int64_t kl, void *val) {
    if (!obj || rd_i64(obj, JSON_KIND) != JSON_OBJECT) return;
    JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
    JsonEntry *es = (JsonEntry *)l->items;
    for (size_t i = 0; i < l->len; i++) {
        if (eris_str_eq((const uint8_t *)es[i].key + STR_BYTES, rd_i64(es[i].key, STR_LEN), kp, kl)) {
            if (val) eris_retain(val);
            if (es[i].val) eris_release(es[i].val);
            es[i].val = val;
            return;
        }
    }
    if (l->len >= l->cap) {
        l->cap = l->cap == 0 ? 8 : l->cap * 2;
        l->items = realloc(l->items, l->cap * sizeof(JsonEntry));
        es = (JsonEntry *)l->items;
    }
    es[l->len].key = eris_str_new(kp, kl);
    if (val) eris_retain(val);
    es[l->len].val = val;
    l->len++;
}
void *eris_json_get(void *obj, const uint8_t *kp, int64_t kl) {
    if (!obj || rd_i64(obj, JSON_KIND) != JSON_OBJECT) return NULL;
    JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
    if (!l) return NULL;
    JsonEntry *es = (JsonEntry *)l->items;
    for (size_t i = 0; i < l->len; i++) {
        if (eris_str_eq((const uint8_t *)es[i].key + STR_BYTES, rd_i64(es[i].key, STR_LEN), kp, kl)) {
            if (es[i].val) eris_retain(es[i].val);
            return es[i].val;
        }
    }
    return NULL;
}
void *eris_json_key_at(void *obj, int64_t idx) {
    if (!obj || rd_i64(obj, JSON_KIND) != JSON_OBJECT) return eris_str_new(NULL, 0);
    JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
    if (!l || idx < 0 || (size_t)idx >= l->len) return eris_str_new(NULL, 0);
    void *k = ((JsonEntry *)l->items)[idx].key;
    if (k) eris_retain(k);
    return k;
}
void *eris_json_value_at(void *obj, int64_t idx) {
    if (!obj || rd_i64(obj, JSON_KIND) != JSON_OBJECT) return NULL;
    JsonList *l = (JsonList *)rd_ptr(obj, JSON_PAYLOAD);
    if (!l || idx < 0 || (size_t)idx >= l->len) return NULL;
    void *v = ((JsonEntry *)l->items)[idx].val;
    if (v) eris_retain(v);
    return v;
}
static const char *json_kind_name(int64_t k) {
    switch (k) {
        case JSON_NULL: return "null";
        case JSON_BOOL: return "boolean";
        case JSON_INT:
        case JSON_FLOAT: return "number";
        case JSON_STRING: return "string";
        case JSON_ARRAY: return "array";
        case JSON_OBJECT: return "object";
        default: return "unknown";
    }
}
static void json_set_pos(void *node, uint32_t line, uint32_t col) {
    if (!node) return;
    uint64_t packed = ((uint64_t)line << 32) | (uint64_t)col;
    wr_i64(node, JSON_POS, (int64_t)packed);
}
static void json_get_pos(void *node, uint32_t *line, uint32_t *col) {
    if (!node) { *line = 1; *col = 1; return; }
    uint64_t packed = (uint64_t)rd_i64(node, JSON_POS);
    uint32_t l = (uint32_t)(packed >> 32);
    uint32_t c = (uint32_t)(packed & 0xFFFFFFFFu);
    *line = l ? l : 1;
    *col = c ? c : 1;
}
void eris_json_fail(void *node, const uint8_t *msg, int64_t mlen) {
    uint32_t l, c;
    json_get_pos(node, &l, &c);
    int64_t k = node ? rd_i64(node, JSON_KIND) : JSON_NULL;
    char buf[256];
    int n = snprintf(buf, sizeof(buf),
                     "JSON type mismatch at line %u, column %u: expected %.*s, found %s",
                     l, c, (int)mlen, msg ? (const char *)msg : "", json_kind_name(k));
    eris_throw_error((const uint8_t *)buf, n);
}
void eris_json_missing(void *node, const uint8_t *kp, int64_t kl) {
    uint32_t l, c;
    json_get_pos(node, &l, &c);
    char buf[256];
    int n = snprintf(buf, sizeof(buf),
                     "JSON object at line %u, column %u is missing required field '%.*s'",
                     l, c, (int)kl, kp ? (const char *)kp : "");
    eris_throw_error((const uint8_t *)buf, n);
}

typedef struct JParser {
    const uint8_t *s;
    int64_t len, pos;
    uint32_t line, col;
} JParser;

static void jp_adv(JParser *p) {
    if (p->pos < p->len) {
        if (p->s[p->pos] == '\n') { p->line++; p->col = 1; }
        else { p->col++; }
        p->pos++;
    }
}
static void jp_ws(JParser *p) {
    while (p->pos < p->len) {
        uint8_t b = p->s[p->pos];
        if (b == ' ' || b == '\t' || b == '\n' || b == '\r') jp_adv(p);
        else break;
    }
}
static void jp_throw(JParser *p, const char *msg) {
    char buf[256];
    int n = snprintf(buf, sizeof(buf), "JSON parse error at line %u, column %u: %s",
                     p->line ? p->line : 1, p->col ? p->col : 1, msg);
    eris_throw_error((const uint8_t *)buf, n);
}
static void *jp_val(JParser *p);
static void *jp_str_raw(JParser *p, uint8_t **out_p, int64_t *out_l) {
    if (p->pos >= p->len || p->s[p->pos] != '"') {
        eris_throw_error((const uint8_t *)"expected '\"'", 12);
    }
    p->pos++;
    size_t cap = 32, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    while (p->pos < p->len) {
        uint8_t b = p->s[p->pos++];
        if (b == '"') {
            if (out_p) *out_p = buf;
            if (out_l) *out_l = (int64_t)n;
            return buf;
        }
        if (b == '\\' && p->pos < p->len) {
            uint8_t e = p->s[p->pos++];
            switch (e) {
                case '"': b = '"'; break;
                case '\\': b = '\\'; break;
                case '/': b = '/'; break;
                case 'b': b = '\b'; break;
                case 'f': b = '\f'; break;
                case 'n': b = '\n'; break;
                case 'r': b = '\r'; break;
                case 't': b = '\t'; break;
                case 'u': {
                    if (p->pos + 4 <= p->len) {
                        char hex[5]; memcpy(hex, p->s + p->pos, 4); hex[4] = 0;
                        p->pos += 4;
                        unsigned long cp = strtoul(hex, NULL, 16);
                        void *u = eris_str_from_code_point((int64_t)cp);
                        int64_t ul = rd_i64(u, STR_LEN);
                        if (n + (size_t)ul + 1 > cap) { cap = (n + (size_t)ul + 1) * 2; buf = (uint8_t *)realloc(buf, cap); }
                        memcpy(buf + n, (const uint8_t *)u + STR_BYTES, (size_t)ul);
                        n += (size_t)ul;
                        eris_release(u);
                        continue;
                    }
                    break;
                }
                default: b = e; break;
            }
        }
        if (n + 2 > cap) { cap *= 2; buf = (uint8_t *)realloc(buf, cap); }
        buf[n++] = b;
    }
    free(buf);
    eris_throw_error((const uint8_t *)"unterminated JSON string", 24);
    return NULL;
}

static void *jp_val(JParser *p) {
    jp_ws(p);
    if (p->pos >= p->len) jp_throw(p, "unexpected end of input");
    uint32_t vl = p->line ? p->line : 1, vc = p->col ? p->col : 1;
    uint8_t b = p->s[p->pos];
    if (b == '"') {
        uint8_t *sp = NULL; int64_t sl = 0;
        int64_t p0 = p->pos;
        jp_str_raw(p, &sp, &sl);
        p->col += (uint32_t)(p->pos - p0);
        void *node = eris_json_new_string(sp, sl);
        json_set_pos(node, vl, vc);
        free(sp);
        return node;
    }
    if (b == '[') {
        jp_adv(p);
        void *arr = eris_json_new_array();
        json_set_pos(arr, vl, vc);
        jp_ws(p);
        if (p->pos < p->len && p->s[p->pos] == ']') { jp_adv(p); return arr; }
        while (1) {
            void *item = jp_val(p);
            eris_json_push(arr, item);
            eris_release(item);
            jp_ws(p);
            if (p->pos < p->len && p->s[p->pos] == ']') { jp_adv(p); return arr; }
            if (p->pos >= p->len || p->s[p->pos] != ',') jp_throw(p, "expected ',' or ']'");
            jp_adv(p);
        }
    }
    if (b == '{') {
        jp_adv(p);
        void *obj = eris_json_new_object(); json_set_pos(obj, vl, vc);
        jp_ws(p);
        if (p->pos < p->len && p->s[p->pos] == '}') { jp_adv(p); return obj; }
        while (1) {
            jp_ws(p);
            uint8_t *kp = NULL; int64_t kl = 0;
            { int64_t kp0 = p->pos; jp_str_raw(p, &kp, &kl); p->col += (uint32_t)(p->pos - kp0); }
            jp_ws(p);
            if (p->pos >= p->len || p->s[p->pos] != ':') { free(kp); jp_throw(p, "expected ':'"); }
            jp_adv(p);
            void *val = jp_val(p);
            eris_json_set(obj, kp, kl, val);
            free(kp);
            eris_release(val);
            jp_ws(p);
            if (p->pos < p->len && p->s[p->pos] == '}') { jp_adv(p); return obj; }
            if (p->pos >= p->len || p->s[p->pos] != ',') jp_throw(p, "expected ',' or '}'");
            jp_adv(p);
        }
    }
    if (b == 't' && p->pos + 4 <= p->len && memcmp(p->s + p->pos, "true", 4) == 0) {
        p->pos += 4; p->col += 4; { void *n = eris_json_new_bool(1); json_set_pos(n, vl, vc); return n; }
    }
    if (b == 'f' && p->pos + 5 <= p->len && memcmp(p->s + p->pos, "false", 5) == 0) {
        p->pos += 5; p->col += 5; { void *n = eris_json_new_bool(0); json_set_pos(n, vl, vc); return n; }
    }
    if (b == 'n' && p->pos + 4 <= p->len && memcmp(p->s + p->pos, "null", 4) == 0) {
        p->pos += 4; p->col += 4; { void *n = eris_json_new_null(); json_set_pos(n, vl, vc); return n; }
    }
    if (b == '-' || (b >= '0' && b <= '9')) {
        int64_t start = p->pos;
        int is_float = 0;
        if (p->s[p->pos] == '-') p->pos++;
        while (p->pos < p->len && p->s[p->pos] >= '0' && p->s[p->pos] <= '9') p->pos++;
        if (p->pos < p->len && p->s[p->pos] == '.') {
            is_float = 1; p->pos++;
            while (p->pos < p->len && p->s[p->pos] >= '0' && p->s[p->pos] <= '9') p->pos++;
        }
        if (p->pos < p->len && (p->s[p->pos] == 'e' || p->s[p->pos] == 'E')) {
            is_float = 1; p->pos++;
            if (p->pos < p->len && (p->s[p->pos] == '+' || p->s[p->pos] == '-')) p->pos++;
            while (p->pos < p->len && p->s[p->pos] >= '0' && p->s[p->pos] <= '9') p->pos++;
        }
        int64_t nlen = p->pos - start; p->col += (uint32_t)nlen;
        char buf[128];
        if (nlen >= (int64_t)sizeof(buf)) eris_throw_error((const uint8_t *)"JSON number too long", 20);
        memcpy(buf, p->s + start, (size_t)nlen); buf[nlen] = 0;
        if (is_float) { void *n = eris_json_new_float(strtod(buf, NULL)); json_set_pos(n, vl, vc); return n; }
        { void *n = eris_json_new_int((int64_t)strtoll(buf, NULL, 10)); json_set_pos(n, vl, vc); return n; }
    }
    eris_throw_error((const uint8_t *)"invalid JSON token", 18);
    return NULL;
}

void *eris_json_parse(const uint8_t *ptr, int64_t len) {
    JParser p = { ptr, len, 0, 1, 1 };
    void *root = jp_val(&p);
    jp_ws(&p);
    if (p.pos != p.len) eris_throw_error((const uint8_t *)"trailing JSON input", 19);
    return root;
}

typedef struct JBuf { uint8_t *d; size_t len, cap; } JBuf;
static void jb_add(JBuf *b, const uint8_t *s, size_t n) {
    if (b->len + n + 1 > b->cap) {
        b->cap = (b->len + n + 1) * 2 + 64;
        b->d = (uint8_t *)realloc(b->d, b->cap);
    }
    if (n > 0) memcpy(b->d + b->len, s, n);
    b->len += n;
}
static void jb_str(JBuf *b, const uint8_t *s, int64_t len) {
    jb_add(b, (const uint8_t *)"\"", 1);
    for (int64_t i = 0; i < len; i++) {
        uint8_t c = s[i];
        if (c == '"') jb_add(b, (const uint8_t *)"\\\"", 2);
        else if (c == '\\') jb_add(b, (const uint8_t *)"\\\\", 2);
        else if (c == '\n') jb_add(b, (const uint8_t *)"\\n", 2);
        else if (c == '\r') jb_add(b, (const uint8_t *)"\\r", 2);
        else if (c == '\t') jb_add(b, (const uint8_t *)"\\t", 2);
        else jb_add(b, &c, 1);
    }
    jb_add(b, (const uint8_t *)"\"", 1);
}
static void jb_node(JBuf *b, void *node) {
    if (!node) { jb_add(b, (const uint8_t *)"null", 4); return; }
    int64_t k = rd_i64(node, JSON_KIND);
    if (k == JSON_NULL) jb_add(b, (const uint8_t *)"null", 4);
    else if (k == JSON_BOOL) {
        if (rd_i64(node, JSON_PAYLOAD)) jb_add(b, (const uint8_t *)"true", 4);
        else jb_add(b, (const uint8_t *)"false", 5);
    } else if (k == JSON_INT) {
        char tmp[32]; int n = snprintf(tmp, sizeof(tmp), "%lld", (long long)rd_i64(node, JSON_PAYLOAD));
        jb_add(b, (const uint8_t *)tmp, (size_t)n);
    } else if (k == JSON_FLOAT) {
        uint64_t bits = (uint64_t)rd_i64(node, JSON_PAYLOAD);
        double d; memcpy(&d, &bits, 8);
        char tmp[64]; int n = snprintf(tmp, sizeof(tmp), "%.15g", d);
        jb_add(b, (const uint8_t *)tmp, (size_t)n);
    } else if (k == JSON_STRING) {
        void *s = rd_ptr(node, JSON_PAYLOAD);
        jb_str(b, s ? (const uint8_t *)s + STR_BYTES : (const uint8_t *)"", s ? rd_i64(s, STR_LEN) : 0);
    } else if (k == JSON_ARRAY) {
        JsonList *l = (JsonList *)rd_ptr(node, JSON_PAYLOAD);
        jb_add(b, (const uint8_t *)"[", 1);
        for (size_t i = 0; i < l->len; i++) {
            if (i > 0) jb_add(b, (const uint8_t *)",", 1);
            jb_node(b, ((void **)l->items)[i]);
        }
        jb_add(b, (const uint8_t *)"]", 1);
    } else if (k == JSON_OBJECT) {
        JsonList *l = (JsonList *)rd_ptr(node, JSON_PAYLOAD);
        JsonEntry *es = (JsonEntry *)l->items;
        jb_add(b, (const uint8_t *)"{", 1);
        for (size_t i = 0; i < l->len; i++) {
            if (i > 0) jb_add(b, (const uint8_t *)",", 1);
            jb_str(b, (const uint8_t *)es[i].key + STR_BYTES, rd_i64(es[i].key, STR_LEN));
            jb_add(b, (const uint8_t *)":", 1);
            jb_node(b, es[i].val);
        }
        jb_add(b, (const uint8_t *)"}", 1);
    }
}
void *eris_json_stringify(void *node) {
    JBuf b = { NULL, 0, 0 };
    jb_node(&b, node);
    void *res = eris_str_new(b.d, (int64_t)b.len);
    free(b.d);
    return res;
}

/* =====================================================================
 * Batch 8: Stage0 / Windows CLI missing symbols (7 functions).
 * ===================================================================== */
#define TAG_IFACE_ABI    7
#define TAG_CELL_ABI     9
#define IFACE_DATA_OFF   48
#define IFACE_VTABLE_OFF 56
#define IFACE_OBJ_SIZE   64
#define CELL_OBJ_SIZE    96

void eris_mark_shared_child(void *container, void *value) {
    if (!container || !value) return;
    if ((rd_i64(container, 40) & 2LL) != 0) {
        eris_mark_shared(value);
    }
}

void *eris_bool_to_string(uint8_t v) {
    return v ? eris_str_new((const uint8_t *)"true", 4)
             : eris_str_new((const uint8_t *)"false", 5);
}

void *eris_cell_new(void) {
    return rt_alloc_obj(CELL_OBJ_SIZE, TAG_CELL_ABI);
}

void *eris_iface_new(void *data, const void *vtable) {
    void *obj = rt_alloc_obj(IFACE_OBJ_SIZE, TAG_IFACE_ABI);
    eris_retain(data);
    wr_ptr(obj, IFACE_DATA_OFF, data);
    wr_ptr(obj, IFACE_VTABLE_OFF, (void *)(uintptr_t)vtable);
    return obj;
}

void *eris_alloc_bytes(uint64_t size) {
    void *p = calloc(1, size > 0 ? (size_t)size : 1);
    if (!p) { eris_oom_abort("eris_alloc_bytes", size > 0 ? (size_t)size : 1); }
    return p;
}

void eris_throw_at(void *obj, const uint8_t *func_ptr, size_t func_len,
                   const uint8_t *file_ptr, size_t file_len, uint32_t line) {
    (void)func_ptr; (void)func_len; (void)file_ptr; (void)file_len; (void)line;
    eris_throw(obj);
}

void eris_throw_error_at(const uint8_t *msg_ptr, size_t msg_len,
                         const uint8_t *func_ptr, size_t func_len,
                         const uint8_t *file_ptr, size_t file_len, uint32_t line) {
    (void)func_ptr; (void)func_len; (void)file_ptr; (void)file_len; (void)line;
    eris_throw_error(msg_ptr, (int64_t)msg_len);
}
