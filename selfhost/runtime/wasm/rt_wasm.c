/* Freestanding browser WebAssembly (wasm32-unknown-unknown) runtime for ErisScript.
 * No WASI, no libc: uses linear memory growth + browser host imports ("env").
 * Object layout matches selfhost/runtime/rt_abi.c (48-byte header).
 */
#include <stddef.h>
#include <stdint.h>

#define WASM_EXPORT(name) __attribute__((export_name(name)))

#ifndef ERIS_WASM_COMPONENT
#define WASM_IMPORT(name) __attribute__((import_module("env"), import_name(name)))

/* ---- Browser host imports ---- */
WASM_IMPORT("eris_wasm_log")    extern void host_log(const uint8_t *ptr, int32_t len);
WASM_IMPORT("eris_wasm_err")    extern void host_err(const uint8_t *ptr, int32_t len);
WASM_IMPORT("eris_wasm_panic")  extern void host_panic(const uint8_t *ptr, int32_t len);
WASM_IMPORT("eris_wasm_now_ms") extern double host_now_ms(void);

WASM_IMPORT("eris_dom_create")   extern int32_t host_dom_create(const uint8_t *tag, int32_t len);
WASM_IMPORT("eris_dom_text")     extern int32_t host_dom_text(const uint8_t *txt, int32_t len);
WASM_IMPORT("eris_dom_set_attr") extern void host_dom_set_attr(int32_t id, const uint8_t *k, int32_t kl, const uint8_t *v, int32_t vl);
WASM_IMPORT("eris_dom_append")   extern void host_dom_append(int32_t parent, int32_t child);
WASM_IMPORT("eris_dom_mount")    extern void host_dom_mount(const uint8_t *sel, int32_t slen, int32_t root);
WASM_IMPORT("eris_dom_clear")    extern void host_dom_clear(int32_t id);
#else
/* ---- Wasm Component / WASI P2 mode: zero "env" imports ---- */
static inline void host_log(const uint8_t *ptr, int32_t len) { (void)ptr; (void)len; }
static inline void host_err(const uint8_t *ptr, int32_t len) { (void)ptr; (void)len; }
static inline void host_panic(const uint8_t *ptr, int32_t len) { (void)ptr; (void)len; __builtin_trap(); }
static inline double host_now_ms(void) { return 0.0; }

static inline int32_t host_dom_create(const uint8_t *tag, int32_t len) { (void)tag; (void)len; return 0; }
static inline int32_t host_dom_text(const uint8_t *txt, int32_t len) { (void)txt; (void)len; return 0; }
static inline void host_dom_set_attr(int32_t id, const uint8_t *k, int32_t kl, const uint8_t *v, int32_t vl) {
    (void)id; (void)k; (void)kl; (void)v; (void)vl;
}
static inline void host_dom_append(int32_t parent, int32_t child) { (void)parent; (void)child; }
static inline void host_dom_mount(const uint8_t *sel, int32_t slen, int32_t root) { (void)sel; (void)slen; (void)root; }
static inline void host_dom_clear(int32_t id) { (void)id; }
#endif

/* ---- Freestanding memory primitives ---- */
void *memcpy(void *dst, const void *src, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    const uint8_t *s = (const uint8_t *)src;
    for (size_t i = 0; i < n; i++) d[i] = s[i];
    return dst;
}

void *memmove(void *dst, const void *src, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    const uint8_t *s = (const uint8_t *)src;
    if (d < s) {
        for (size_t i = 0; i < n; i++) d[i] = s[i];
    } else if (d > s) {
        for (size_t i = n; i > 0; i--) d[i - 1] = s[i - 1];
    }
    return dst;
}

void *memset(void *dst, int c, size_t n) {
    uint8_t *d = (uint8_t *)dst;
    uint8_t v = (uint8_t)c;
    for (size_t i = 0; i < n; i++) d[i] = v;
    return dst;
}

int memcmp(const void *a, const void *b, size_t n) {
    const uint8_t *pa = (const uint8_t *)a;
    const uint8_t *pb = (const uint8_t *)b;
    for (size_t i = 0; i < n; i++) {
        if (pa[i] != pb[i]) return (int)pa[i] - (int)pb[i];
    }
    return 0;
}

size_t strlen(const char *s) {
    size_t n = 0;
    if (!s) return 0;
    while (s[n]) n++;
    return n;
}

/* ---- Linear memory allocator (free-list + bump, 16-byte aligned) ---- */
extern unsigned char __heap_base;

typedef struct BlockHdr {
    size_t size;
    struct BlockHdr *next;
    int32_t is_free;
    int32_t _pad;
} BlockHdr;

#define ALIGN16(x) (((size_t)(x) + 15U) & ~(size_t)15U)
#define HDR_SIZE   ALIGN16(sizeof(BlockHdr))
#define WASM_PAGE  65536U

static size_t g_heap_cur = 0;
static size_t g_heap_end = 0;
static BlockHdr *g_free_list = NULL;

static void heap_init(void) {
    if (g_heap_cur != 0) return;
    g_heap_cur = ALIGN16((uintptr_t)&__heap_base);
    g_heap_end = (size_t)__builtin_wasm_memory_size(0) * WASM_PAGE;
}

static int heap_grow(size_t needed) {
    size_t avail = g_heap_end > g_heap_cur ? (g_heap_end - g_heap_cur) : 0;
    if (avail >= needed) return 1;
    size_t delta = needed - avail;
    size_t pages = (delta + WASM_PAGE - 1U) / WASM_PAGE;
    if (pages == 0) pages = 1;
    int32_t prev = __builtin_wasm_memory_grow(0, pages);
    if (prev < 0) return 0;
    g_heap_end = ((size_t)prev + pages) * WASM_PAGE;
    return 1;
}

void *malloc(size_t size) {
    heap_init();
    if (size == 0) size = 16;
    size = ALIGN16(size);

    /* First-fit search in free list */
    BlockHdr **prev = &g_free_list;
    for (BlockHdr *b = g_free_list; b; prev = &b->next, b = b->next) {
        if (b->is_free && b->size >= size) {
            b->is_free = 0;
            *prev = b->next;
            b->next = NULL;
            return (uint8_t *)b + HDR_SIZE;
        }
    }

    size_t total = HDR_SIZE + size;
    if (!heap_grow(total)) {
        static const uint8_t oom[] = "panic: wasm out of memory";
        host_panic(oom, (int32_t)(sizeof(oom) - 1));
        __builtin_trap();
    }
    BlockHdr *b = (BlockHdr *)(uintptr_t)g_heap_cur;
    g_heap_cur += total;
    b->size = size;
    b->next = NULL;
    b->is_free = 0;
    b->_pad = 0;
    return (uint8_t *)b + HDR_SIZE;
}

void free(void *p) {
    if (!p) return;
    BlockHdr *b = (BlockHdr *)((uint8_t *)p - HDR_SIZE);
    if (b->is_free) return;
    b->is_free = 1;
    b->next = g_free_list;
    g_free_list = b;
}

void *calloc(size_t n, size_t sz) {
    if (n != 0 && sz > SIZE_MAX / n) return NULL;
    size_t total = n * sz;
    void *p = malloc(total);
    if (p) memset(p, 0, total);
    return p;
}

void *realloc(void *p, size_t new_size) {
    if (!p) return malloc(new_size);
    if (new_size == 0) {
        free(p);
        return NULL;
    }
    BlockHdr *b = (BlockHdr *)((uint8_t *)p - HDR_SIZE);
    size_t aligned = ALIGN16(new_size);
    if (aligned <= b->size) return p;
    void *np = malloc(aligned);
    if (!np) return NULL;
    memcpy(np, p, b->size);
    free(p);
    return np;
}

WASM_EXPORT("eris_wasm_alloc")
void *eris_wasm_alloc(int32_t size) {
    return malloc(size > 0 ? (size_t)size : 16U);
}

WASM_EXPORT("eris_wasm_free")
void eris_wasm_free(void *p) {
    free(p);
}

/* ---- Print / panic helpers ---- */
static uint8_t g_stream = 0;

static void write_bytes(const uint8_t *ptr, int32_t len) {
    if (!ptr || len <= 0) return;
    if (g_stream == 1) host_err(ptr, len);
    else host_log(ptr, len);
}

void eris_print_set_stream(uint8_t stream) { g_stream = stream; }
void eris_print_space(void) {
    static const uint8_t sp[1] = {' '};
    write_bytes(sp, 1);
}
void eris_print_newline(void) {
    static const uint8_t nl[1] = {'\n'};
    write_bytes(nl, 1);
}
void eris_print_null(void) {
    static const uint8_t s[] = "null";
    write_bytes(s, 4);
}
void eris_print_bool(uint8_t v) {
    if (v) {
        static const uint8_t t[] = "true";
        write_bytes(t, 4);
    } else {
        static const uint8_t f[] = "false";
        write_bytes(f, 5);
    }
}

static int32_t fmt_u64(uint64_t v, uint8_t *out) {
    uint8_t tmp[32];
    int32_t n = 0;
    if (v == 0) {
        out[0] = '0';
        return 1;
    }
    while (v > 0) {
        tmp[n++] = (uint8_t)('0' + (v % 10U));
        v /= 10U;
    }
    for (int32_t i = 0; i < n; i++) out[i] = tmp[n - 1 - i];
    return n;
}

static int32_t fmt_i64(int64_t v, uint8_t *out) {
    if (v < 0) {
        out[0] = '-';
        uint64_t mag = (uint64_t)(-(v + 1)) + 1ULL;
        return 1 + fmt_u64(mag, out + 1);
    }
    return fmt_u64((uint64_t)v, out);
}

static int32_t fmt_f64(double v, uint8_t *out) {
    if (v != v) {
        out[0] = 'N'; out[1] = 'a'; out[2] = 'N';
        return 3;
    }
    int32_t pos = 0;
    if (v < 0.0) {
        out[pos++] = '-';
        v = -v;
    }
    if (v > 1e18) {
        static const uint8_t inf[] = "Infinity";
        memcpy(out + pos, inf, 8);
        return pos + 8;
    }
    uint64_t ip = (uint64_t)v;
    pos += fmt_u64(ip, out + pos);
    double frac = v - (double)ip;
    if (frac > 1e-9) {
        out[pos++] = '.';
        uint8_t fbuf[6];
        for (int i = 0; i < 6; i++) {
            frac *= 10.0;
            int d = (int)frac;
            if (d > 9) d = 9;
            fbuf[i] = (uint8_t)('0' + d);
            frac -= (double)d;
        }
        int flen = 6;
        while (flen > 1 && fbuf[flen - 1] == '0') flen--;
        memcpy(out + pos, fbuf, (size_t)flen);
        pos += flen;
    }
    return pos;
}

void eris_print_i64(int64_t v) {
    uint8_t buf[32];
    write_bytes(buf, fmt_i64(v, buf));
}
void eris_print_u64(uint64_t v) {
    uint8_t buf[32];
    write_bytes(buf, fmt_u64(v, buf));
}
void eris_print_f64(double v) {
    uint8_t buf[64];
    write_bytes(buf, fmt_f64(v, buf));
}
void eris_print_str(const char *ptr, int64_t len) {
    if (ptr && len > 0) write_bytes((const uint8_t *)ptr, (int32_t)len);
}
void eris_print_char(uint32_t cp) {
    uint8_t buf[4];
    int32_t n = 0;
    if (cp < 0x80U) {
        buf[n++] = (uint8_t)cp;
    } else if (cp < 0x800U) {
        buf[n++] = (uint8_t)(0xC0U | (cp >> 6));
        buf[n++] = (uint8_t)(0x80U | (cp & 0x3FU));
    } else if (cp < 0x10000U) {
        buf[n++] = (uint8_t)(0xE0U | (cp >> 12));
        buf[n++] = (uint8_t)(0x80U | ((cp >> 6) & 0x3FU));
        buf[n++] = (uint8_t)(0x80U | (cp & 0x3FU));
    } else {
        buf[n++] = (uint8_t)(0xF0U | (cp >> 18));
        buf[n++] = (uint8_t)(0x80U | ((cp >> 12) & 0x3FU));
        buf[n++] = (uint8_t)(0x80U | ((cp >> 6) & 0x3FU));
        buf[n++] = (uint8_t)(0x80U | (cp & 0x3FU));
    }
    write_bytes(buf, n);
}

void eris_panic_at(const char *msg, int64_t mlen, const char *file, int64_t flen, int32_t line, int32_t col) {
    (void)file; (void)flen; (void)line; (void)col;
    host_panic((const uint8_t *)(msg ? msg : "panic"), msg && mlen > 0 ? (int32_t)mlen : 5);
    __builtin_trap();
}
void eris_panic_overflow_at(const char *file, int64_t flen, int32_t line, int32_t col) {
    eris_panic_at("integer overflow", 16, file, flen, line, col);
}
void eris_panic_div_zero_at(const char *file, int64_t flen, int32_t line, int32_t col) {
    eris_panic_at("division by zero", 16, file, flen, line, col);
}
void eris_panic_overflow(void) { eris_panic_at("integer overflow", 16, "", 0, 0, 0); }
void eris_panic_div_zero(void) { eris_panic_at("division by zero", 16, "", 0, 0, 0); }

void eris_install_crash_handler(void) {}
void eris_set_args(int32_t argc, char **argv) { (void)argc; (void)argv; }
void eris_process_init_args(int32_t argc, char **argv) { (void)argc; (void)argv; }
void eris_atomic_begin(void) {}
void eris_atomic_end(void) {}

double eris_math_min(double a, double b) { return a < b ? a : b; }
double eris_math_max(double a, double b) { return a > b ? a : b; }
double eris_math_sign(double x) { return (x != x) ? x : (x > 0.0 ? 1.0 : (x < 0.0 ? -1.0 : x)); }
double eris_wasm_now(void) { return host_now_ms(); }

/* ---- Object layout & single-threaded RC (matching rt_abi.c 48-byte header) ---- */
#define OFF_RC     0
#define OFF_TAG    8
#define OFF_FLAGS  40

#define TAG_STRING 1
#define TAG_ARRAY  2
#define TAG_ERROR  3
#define TAG_STRUCT 4
#define TAG_IFACE  7
#define TAG_UNION  8
#define TAG_CELL   9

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

#define STRUCT_DESC   48
#define STRUCT_FIELDS 56

#define EK_HEAP_PTR 14
#define EK_STRING   15
#define EK_ARRAY    16
#define EK_ERROR    17
#define EK_HEAP     19
#define EK_NULLABLE 256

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

static int is_heap_ek(uint64_t k) {
    uint64_t base = k & ~(uint64_t)EK_NULLABLE;
    return base == EK_STRING || base == EK_ARRAY || base == EK_ERROR || base == EK_HEAP;
}

static void *rt_alloc_obj(size_t total, int64_t tag) {
    void *p = calloc(1, total);
    if (!p) {
        static const uint8_t oom[] = "panic: wasm out of memory";
        host_panic(oom, (int32_t)(sizeof(oom) - 1));
        __builtin_trap();
    }
    wr_i64(p, OFF_RC, 1);
    wr_i64(p, OFF_TAG, tag);
    return p;
}

void eris_retain(void *obj) {
    if (!obj) return;
    int64_t rc = rd_i64(obj, OFF_RC);
    if (rc > 0) wr_i64(obj, OFF_RC, rc + 1);
}

void eris_mark_shared(void *obj) {
    if (!obj) return;
    int64_t fl = rd_i64(obj, OFF_FLAGS);
    wr_i64(obj, OFF_FLAGS, fl | 2);
}

void eris_release(void *obj) {
    if (!obj) return;
    int64_t rc = rd_i64(obj, OFF_RC);
    if (rc <= 0) return;
    rc--;
    wr_i64(obj, OFF_RC, rc);
    if (rc != 0) return;

    int64_t tag = rd_i64(obj, OFF_TAG);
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
        int64_t len = rd_i64(obj, ARR_LEN);
        uint64_t ek = (uint64_t)rd_i64(obj, ARR_EKIND);
        int64_t esize = rd_i64(obj, ARR_ESIZE);
        if (data && len > 0) {
            if (ek == EK_HEAP_PTR) {
                void **slots = (void **)data;
                for (int64_t i = 0; i < len; i++) eris_release(slots[i]);
            } else if (is_heap_ek(ek)) {
                const uint8_t *bytes = (const uint8_t *)data;
                size_t stride = esize > 0 ? (size_t)esize : ((ek & EK_NULLABLE) ? 16U : 8U);
                if (ek & EK_NULLABLE) {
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
    } else if (tag == TAG_IFACE) {
        eris_release(rd_ptr(obj, 48));
    } else if (tag == TAG_UNION) {
        eris_release(rd_ptr(obj, 56));
    } else if (tag == TAG_CELL) {
        eris_release(rd_ptr(obj, 48));
    } else if (tag == 5 /* TAG_MAP */ || tag == 6 /* TAG_SET */) {
        uint8_t *entries = (uint8_t *)rd_ptr(obj, 48);
        if (entries) {
            int64_t len = rd_i64(obj, 56);
            uint64_t kk = (uint64_t)rd_i64(obj, 88);
            uint64_t ks = (uint64_t)rd_i64(obj, 96);
            uint64_t vk = (uint64_t)rd_i64(obj, 104);
            uint64_t vs = (uint64_t)rd_i64(obj, 112);
            uint64_t stride = ks + vs;
            for (int64_t i = 0; i < len; i++) {
                const uint8_t *slot = entries + (size_t)i * stride;
                if (is_heap_ek(kk) && ks > 0) {
                    if (kk & EK_NULLABLE) {
                        if (slot[0] != 0) { void *p = NULL; memcpy(&p, slot + 8, sizeof(p)); eris_release(p); }
                    } else { void *p = NULL; memcpy(&p, slot, sizeof(p)); eris_release(p); }
                }
                if (tag == 5 && is_heap_ek(vk) && vs > 0) {
                    const uint8_t *vs_p = slot + ks;
                    if (vk & EK_NULLABLE) {
                        if (vs_p[0] != 0) { void *p = NULL; memcpy(&p, vs_p + 8, sizeof(p)); eris_release(p); }
                    } else { void *p = NULL; memcpy(&p, vs_p, sizeof(p)); eris_release(p); }
                }
            }
            free(entries);
        }
    }
    free(obj);
}

/* ---- Structs / Cells / Interfaces ---- */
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

void *eris_cell_new(void) {
    return rt_alloc_obj(56, TAG_CELL);
}

void *eris_iface_new(void *data, const void *vtable) {
    void *obj = rt_alloc_obj(64, TAG_IFACE);
    eris_retain(data);
    wr_ptr(obj, 48, data);
    wr_ptr(obj, 56, (void *)(uintptr_t)vtable);
    return obj;
}

void *eris_alloc_bytes(uint64_t size) {
    return calloc(1, size > 0 ? (size_t)size : 1U);
}

/* ---- Strings ---- */
static void *rt_alloc_str(int64_t cap) {
    if (cap < 0) cap = 0;
    void *p = malloc(STR_BYTES + (size_t)cap + 1U);
    if (!p) {
        static const uint8_t oom[] = "panic: wasm out of memory";
        host_panic(oom, (int32_t)(sizeof(oom) - 1));
        __builtin_trap();
    }
    memset(p, 0, STR_BYTES);
    wr_i64(p, OFF_RC, 1);
    wr_i64(p, OFF_TAG, TAG_STRING);
    wr_i64(p, STR_CAP, cap);
    return p;
}

void *eris_str_new(const uint8_t *ptr, int64_t len) {
    if (len < 0) len = 0;
    void *obj = rt_alloc_str(len);
    wr_i64(obj, STR_LEN, len);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    if (ptr && len > 0) memcpy(dst, ptr, (size_t)len);
    dst[len] = 0;
    return obj;
}

void *eris_cstr_to_string(const char *p) {
    if (!p) return eris_str_new(NULL, 0);
    return eris_str_new((const uint8_t *)p, (int64_t)strlen(p));
}

void *eris_str_case(const uint8_t *s, int64_t len, uint8_t upper) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    void *obj = rt_alloc_str(len);
    wr_i64(obj, STR_LEN, len);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    for (int64_t i = 0; i < len; i++) {
        uint8_t c = s[i];
        if (upper) { if (c >= 'a' && c <= 'z') c = (uint8_t)(c - 'a' + 'A'); }
        else { if (c >= 'A' && c <= 'Z') c = (uint8_t)(c - 'A' + 'a'); }
        dst[i] = c;
    }
    dst[len] = 0;
    return obj;
}

void *eris_str_concat(const uint8_t *a, int64_t alen, const uint8_t *b, int64_t blen) {
    if (alen < 0) alen = 0;
    if (blen < 0) blen = 0;
    int64_t total = alen + blen;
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
        rd_i64(old_obj, OFF_RC) == 1 && (rd_i64(old_obj, OFF_FLAGS) & 2) == 0) {
        int64_t alen = rd_i64(old_obj, STR_LEN);
        int64_t cap = rd_i64(old_obj, STR_CAP);
        uint8_t *old_bytes = (uint8_t *)old_obj + STR_BYTES;
        int aliases = (b && blen > 0 && b >= old_bytes && b < old_bytes + alen);
        if (!aliases) {
            if (blen == 0) return old_obj;
            int64_t total = alen + blen;
            if (total <= cap) {
                if (b) memcpy(old_bytes + alen, b, (size_t)blen);
                old_bytes[total] = 0;
                wr_i64(old_obj, STR_LEN, total);
                return old_obj;
            }
            int64_t ncap = cap < 64 ? 64 : cap * 2;
            if (ncap < total) ncap = total;
            void *grown = realloc(old_obj, STR_BYTES + (size_t)ncap + 1U);
            if (!grown) {
                static const uint8_t oom[] = "panic: wasm out of memory";
                host_panic(oom, (int32_t)(sizeof(oom) - 1));
                __builtin_trap();
            }
            uint8_t *dst = (uint8_t *)grown + STR_BYTES;
            if (b) memcpy(dst + alen, b, (size_t)blen);
            dst[total] = 0;
            wr_i64(grown, STR_LEN, total);
            wr_i64(grown, STR_CAP, ncap);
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
    uint8_t buf[32];
    return eris_str_new(buf, fmt_i64(v, buf));
}
void *eris_u64_to_string(uint64_t v) {
    uint8_t buf[32];
    return eris_str_new(buf, fmt_u64(v, buf));
}
void *eris_f64_to_string(double v) {
    uint8_t buf[64];
    return eris_str_new(buf, fmt_f64(v, buf));
}
void *eris_bool_to_string(uint8_t v) {
    return v ? eris_str_new((const uint8_t *)"true", 4)
             : eris_str_new((const uint8_t *)"false", 5);
}

/* ---- Arrays ---- */
void *eris_array_new(int64_t esize, int64_t ekind) {
    void *obj = rt_alloc_obj(ARR_SIZE, TAG_ARRAY);
    wr_i64(obj, ARR_ESIZE, esize > 0 ? esize : 8);
    wr_i64(obj, ARR_EKIND, ekind);
    return obj;
}

void eris_array_push(void *arr, const void *elem_ptr) {
    if (!arr) return;
    int64_t len = rd_i64(arr, ARR_LEN);
    int64_t cap = rd_i64(arr, ARR_CAP);
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (len >= cap) {
        int64_t ncap = cap == 0 ? 8 : cap * 2;
        uint8_t *ndata = (uint8_t *)realloc(data, (size_t)ncap * (size_t)esize);
        if (!ndata) {
            static const uint8_t oom[] = "panic: wasm out of memory";
            host_panic(oom, (int32_t)(sizeof(oom) - 1));
            __builtin_trap();
        }
        data = ndata;
        wr_ptr(arr, ARR_DATA, data);
        wr_i64(arr, ARR_CAP, ncap);
    }
    if (elem_ptr) memcpy(data + (size_t)len * (size_t)esize, elem_ptr, (size_t)esize);
    wr_i64(arr, ARR_LEN, len + 1);
}

uint8_t eris_array_pop(void *arr, void *out) {
    if (!arr) return 0;
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 0) return 0;
    len--;
    wr_i64(arr, ARR_LEN, len);
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (out && data) memcpy(out, data + (size_t)len * (size_t)esize, (size_t)esize);
    return 1;
}

void eris_array_materialize(void *arr) {
    (void)arr;
}

void *eris_str_split(const uint8_t *s, int64_t slen, const uint8_t *sep, int64_t seplen) {
    void *arr = eris_array_new((int64_t)sizeof(void *), EK_STRING);
    if (!s || slen < 0) slen = 0;
    if (!sep || seplen <= 0) {
        void *part = eris_str_new(s, slen);
        eris_array_push(arr, &part);
        return arr;
    }
    int64_t start = 0;
    int64_t i = 0;
    while (i + seplen <= slen) {
        if (memcmp(s + i, sep, (size_t)seplen) == 0) {
            void *part = eris_str_new(s + start, i - start);
            eris_array_push(arr, &part);
            i += seplen;
            start = i;
        } else {
            i++;
        }
    }
    void *tail = eris_str_new(s + start, slen - start);
    eris_array_push(arr, &tail);
    return arr;
}
void *eris_str_split_lazy(const uint8_t *s, int64_t slen, const uint8_t *sep, int64_t seplen) {
    return eris_str_split(s, slen, sep, seplen);
}

void *eris_str_split_lazy_obj(void *s_obj, const uint8_t *sep, int64_t seplen) {
    if (!s_obj) return eris_str_split(NULL, 0, sep, seplen);
    return eris_str_split((const uint8_t *)s_obj + STR_BYTES, rd_i64(s_obj, STR_LEN), sep, seplen);
}

static int wasm_isspace(uint8_t c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\v' || c == '\f';
}

static int64_t wasm_utf8_char_count(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return 0;
    int64_t c = 0;
    for (int64_t i = 0; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) c++;
    }
    return c;
}

static int64_t wasm_utf8_byte_to_char(const uint8_t *s, int64_t bpos) {
    int64_t c = 0;
    for (int64_t i = 0; i < bpos; i++) {
        if ((s[i] & 0xC0) != 0x80) c++;
    }
    return c;
}

static int64_t wasm_utf8_char_to_byte(const uint8_t *s, int64_t len, int64_t target) {
    int64_t c = 0;
    for (int64_t i = 0; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) {
            if (c == target) return i;
            c++;
        }
    }
    return len;
}

void *eris_str_trim_start(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    int64_t a = 0;
    while (a < len && wasm_isspace(s[a])) a++;
    return eris_str_new(s + a, len - a);
}

void *eris_str_trim_end(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    int64_t b = len;
    while (b > 0 && wasm_isspace(s[b - 1])) b--;
    return eris_str_new(s, b);
}

void *eris_str_repeat(const uint8_t *s, int64_t len, int64_t count) {
    if (!s || len <= 0 || count <= 0) return eris_str_new(NULL, 0);
    if (count == 1) return eris_str_new(s, len);
    int64_t total = len * count;
    void *obj = rt_alloc_str(total);
    wr_i64(obj, STR_LEN, total);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    for (int64_t i = 0; i < count; i++) {
        memcpy(dst + (size_t)(i * len), s, (size_t)len);
    }
    dst[total] = 0;
    return obj;
}

void *eris_str_pad(const uint8_t *s, int64_t len, int64_t target_chars,
                   const uint8_t *pad, int64_t padlen, uint8_t at_start) {
    if (!s) { s = (const uint8_t *)""; len = 0; }
    int64_t cur_chars = wasm_utf8_char_count(s, len);
    if (target_chars <= cur_chars) return eris_str_new(s, len);
    if (!pad || padlen <= 0) {
        pad = (const uint8_t *)" ";
        padlen = 1;
    }
    int64_t need_chars = target_chars - cur_chars;
    int64_t pad_chars = wasm_utf8_char_count(pad, padlen);
    if (pad_chars <= 0) return eris_str_new(s, len);
    int64_t full_reps = need_chars / pad_chars;
    int64_t rem_chars = need_chars % pad_chars;
    int64_t rem_bytes = rem_chars > 0 ? wasm_utf8_char_to_byte(pad, padlen, rem_chars) : 0;
    int64_t fill_bytes = full_reps * padlen + rem_bytes;
    int64_t total = len + fill_bytes;
    void *obj = rt_alloc_str(total);
    wr_i64(obj, STR_LEN, total);
    uint8_t *dst = (uint8_t *)obj + STR_BYTES;
    uint8_t *p_out = at_start ? dst : (dst + len);
    if (at_start) {
        if (len > 0) memcpy(dst + (size_t)fill_bytes, s, (size_t)len);
    } else {
        if (len > 0) memcpy(dst, s, (size_t)len);
    }
    int64_t pos = 0;
    for (int64_t i = 0; i < full_reps; i++) {
        memcpy(p_out + (size_t)pos, pad, (size_t)padlen);
        pos += padlen;
    }
    if (rem_bytes > 0) {
        memcpy(p_out + (size_t)pos, pad, (size_t)rem_bytes);
    }
    dst[total] = 0;
    return obj;
}

int64_t eris_str_last_index_of(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    if (!s || slen < 0) return -1;
    if (!n || nlen <= 0) return wasm_utf8_char_count(s, slen);
    if (nlen > slen) return -1;
    for (int64_t i = slen - nlen; i >= 0; i--) {
        if (s[i] == n[0] && (nlen == 1 || memcmp(s + i + 1, n + 1, (size_t)(nlen - 1)) == 0)) {
            return wasm_utf8_byte_to_char(s, i);
        }
    }
    return -1;
}

int64_t eris_array_count_true(void *arr, int64_t start, int64_t end, uint8_t inclusive) {
    if (!arr) return 0;
    int64_t len = rd_i64(arr, ARR_LEN);
    const uint8_t *data = (const uint8_t *)rd_ptr(arr, ARR_DATA);
    int64_t hi = inclusive ? end + 1 : end;
    if (start < 0) start = 0;
    if (hi > len) hi = len;
    if (start >= hi || !data) return 0;
    int64_t cnt = 0;
    for (int64_t i = start; i < hi; i++) {
        cnt += data[i] != 0 ? 1 : 0;
    }
    return cnt;
}

void eris_array_reverse(void *arr) {
    if (!arr) return;
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 1) return;
    int64_t esize = rd_i64(arr, ARR_ESIZE);
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (!data || esize <= 0) return;
    uint8_t tmp[64];
    uint8_t *buf = (size_t)esize <= sizeof(tmp) ? tmp : (uint8_t *)malloc((size_t)esize);
    if (!buf) return;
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
    int64_t len = rd_i64(arr, ARR_LEN);
    int64_t cap = rd_i64(arr, ARR_CAP);
    int64_t need = len + count;
    uint8_t *data = (uint8_t *)rd_ptr(arr, ARR_DATA);
    if (need > cap) {
        int64_t ncap = need >= 65536 ? need : (cap == 0 ? 8 : cap * 2);
        if (ncap < need) ncap = need;
        uint8_t *ndata = (uint8_t *)realloc(data, (size_t)ncap);
        if (!ndata) {
            static const uint8_t oom[] = "panic: wasm out of memory";
            host_panic(oom, (int32_t)(sizeof(oom) - 1));
            __builtin_trap();
        }
        data = ndata;
        wr_ptr(arr, ARR_DATA, data);
        wr_i64(arr, ARR_CAP, ncap);
    }
    memset(data + (size_t)len, val, (size_t)count);
    wr_i64(arr, ARR_LEN, need);
}

/* ---- Maps / Sets (matching rt_abi.c 120-byte header) ---- */
#define TAG_MAP       5
#define TAG_SET       6
#define MAP_ENTRIES   48
#define MAP_LEN       56
#define MAP_CAP       64
#define MAP_KEY_KIND  88
#define MAP_KEY_SIZE  96
#define MAP_VAL_KIND  104
#define MAP_VAL_SIZE  112
#define MAP_OBJ_SIZE  120
#define EK_STRVIEW    18

static void wasm_slot_retain(uint64_t k, const uint8_t *slot) {
    if (!slot || !is_heap_ek(k)) return;
    if (k & EK_NULLABLE) {
        if (slot[0] != 0) {
            void *p = NULL;
            memcpy(&p, slot + 8, sizeof(p));
            eris_retain(p);
        }
    } else {
        void *p = NULL;
        memcpy(&p, slot, sizeof(p));
        eris_retain(p);
    }
}

static void wasm_slot_release(uint64_t k, const uint8_t *slot) {
    if (!slot || !is_heap_ek(k)) return;
    if (k & EK_NULLABLE) {
        if (slot[0] != 0) {
            void *p = NULL;
            memcpy(&p, slot + 8, sizeof(p));
            eris_release(p);
        }
    } else {
        void *p = NULL;
        memcpy(&p, slot, sizeof(p));
        eris_release(p);
    }
}

static void wasm_key_str_bytes(uint64_t kk, const uint8_t *slot, const uint8_t **p, int64_t *l) {
    if ((kk & ~(uint64_t)EK_NULLABLE) == EK_STRING) {
        void *obj = NULL;
        if (kk & EK_NULLABLE) {
            if (slot[0] != 0) memcpy(&obj, slot + 8, sizeof(obj));
        } else {
            memcpy(&obj, slot, sizeof(obj));
        }
        if (!obj) { *p = NULL; *l = 0; return; }
        *p = (const uint8_t *)obj + STR_BYTES;
        *l = rd_i64(obj, STR_LEN);
        return;
    }
    const uint8_t *sp = NULL;
    int64_t sl = 0;
    memcpy(&sp, slot, sizeof(sp));
    memcpy(&sl, slot + 8, sizeof(sl));
    *p = sp;
    *l = sl;
}

static int wasm_key_eq(uint64_t kk, uint64_t ks, const uint8_t *a, const uint8_t *b) {
    uint64_t base = kk & ~(uint64_t)EK_NULLABLE;
    if (base == EK_STRING || base == EK_STRVIEW) {
        const uint8_t *ap = NULL, *bp = NULL;
        int64_t al = 0, bl = 0;
        wasm_key_str_bytes(kk, a, &ap, &al);
        wasm_key_str_bytes(kk, b, &bp, &bl);
        return eris_str_eq(ap, al, bp, bl);
    }
    return memcmp(a, b, (size_t)ks) == 0;
}

static int64_t wasm_map_find(const void *obj, const uint8_t *key) {
    int64_t len = rd_i64(obj, MAP_LEN);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    const uint8_t *entries = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    for (int64_t i = 0; i < len; i++) {
        if (wasm_key_eq(kk, ks, entries + (size_t)i * stride, key)) return i;
    }
    return -1;
}

static void *wasm_map_new_tag(int64_t tag, uint64_t kk, uint64_t ks, uint64_t vk, uint64_t vs) {
    void *obj = rt_alloc_obj(MAP_OBJ_SIZE, tag);
    wr_i64(obj, MAP_KEY_KIND, (int64_t)kk);
    wr_i64(obj, MAP_KEY_SIZE, (int64_t)ks);
    wr_i64(obj, MAP_VAL_KIND, (int64_t)vk);
    wr_i64(obj, MAP_VAL_SIZE, (int64_t)vs);
    return obj;
}

void *eris_map_new(uint64_t kk, uint64_t ks, uint64_t vk, uint64_t vs) {
    return wasm_map_new_tag(TAG_MAP, kk, ks, vk, vs);
}

void *eris_set_new(uint64_t kk, uint64_t ks) {
    return wasm_map_new_tag(TAG_SET, kk, ks, 0, 0);
}

static uint8_t wasm_map_put(void *obj, const uint8_t *key, const uint8_t *val) {
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    int64_t idx = wasm_map_find(obj, key);
    if (idx >= 0) {
        if (vs > 0 && val) {
            uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
            uint8_t *dst = entries + (size_t)idx * stride + ks;
            wasm_slot_retain(vk, val);
            wasm_slot_release(vk, dst);
            memcpy(dst, val, (size_t)vs);
        }
        return 0;
    }
    int64_t len = rd_i64(obj, MAP_LEN);
    int64_t cap = rd_i64(obj, MAP_CAP);
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    if (len >= cap) {
        int64_t ncap = cap == 0 ? 8 : cap * 2;
        uint8_t *ne = (uint8_t *)realloc(entries, (size_t)ncap * stride);
        if (!ne) {
            static const uint8_t oom[] = "panic: wasm out of memory";
            host_panic(oom, (int32_t)(sizeof(oom) - 1));
            __builtin_trap();
        }
        entries = ne;
        wr_ptr(obj, MAP_ENTRIES, entries);
        wr_i64(obj, MAP_CAP, ncap);
    }
    uint8_t *dst = entries + (size_t)len * stride;
    if (ks > 0 && key) { memcpy(dst, key, (size_t)ks); wasm_slot_retain(kk, key); }
    if (vs > 0 && val) { memcpy(dst + ks, val, (size_t)vs); wasm_slot_retain(vk, val); }
    wr_i64(obj, MAP_LEN, len + 1);
    return 1;
}

void eris_map_set(void *obj, const uint8_t *key, const uint8_t *val) {
    if (obj) (void)wasm_map_put(obj, key, val);
}

uint8_t eris_set_add(void *obj, const uint8_t *key) {
    return obj ? wasm_map_put(obj, key, key) : 0;
}

uint8_t eris_map_get(void *obj, const uint8_t *key, uint8_t *out) {
    if (!obj) return 0;
    int64_t idx = wasm_map_find(obj, key);
    if (idx < 0) return 0;
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    const uint8_t *src = (const uint8_t *)rd_ptr(obj, MAP_ENTRIES) + (size_t)idx * (ks + vs) + ks;
    if (out && vs > 0) {
        memcpy(out, src, (size_t)vs);
        wasm_slot_retain(vk, out);
    }
    return 1;
}

uint8_t eris_map_has(void *obj, const uint8_t *key) {
    return (obj && wasm_map_find(obj, key) >= 0) ? 1 : 0;
}

int64_t eris_map_len(void *obj) {
    return obj ? rd_i64(obj, MAP_LEN) : 0;
}

/* ---- Browser DOM bridge wrappers (for std:dom) ---- */
int32_t eris_wasm_dom_create(const char *tag, int64_t len) {
    return host_dom_create((const uint8_t *)(tag ? tag : ""), (int32_t)len);
}
int32_t eris_wasm_dom_text(const char *txt, int64_t len) {
    return host_dom_text((const uint8_t *)(txt ? txt : ""), (int32_t)len);
}
void eris_wasm_dom_set_attr(int32_t id, const char *k, int64_t kl, const char *v, int64_t vl) {
    host_dom_set_attr(id, (const uint8_t *)(k ? k : ""), (int32_t)kl,
                      (const uint8_t *)(v ? v : ""), (int32_t)vl);
}
void eris_wasm_dom_append(int32_t parent, int32_t child) {
    host_dom_append(parent, child);
}
void eris_wasm_dom_mount(const char *sel, int64_t slen, int32_t root) {
    host_dom_mount((const uint8_t *)(sel ? sel : ""), (int32_t)slen, root);
}
void eris_wasm_dom_clear(int32_t id) {
    host_dom_clear(id);
}

/* ---- WebAssembly Component Model Canonical ABI support ---- */
#ifndef EK_U8
#define EK_U8 6
#endif

WASM_EXPORT("cabi_realloc")
void *cabi_realloc(void *orig_ptr, size_t orig_size, size_t align, size_t new_size) {
    if (new_size == 0) {
        return (void *)(uintptr_t)(align > 0 ? align : 1U);
    }
    if (orig_ptr == NULL || orig_size == 0) {
        return malloc(new_size);
    }
    void *np = malloc(new_size);
    if (!np) {
        __builtin_trap();
    }
    size_t copy_n = orig_size < new_size ? orig_size : new_size;
    memcpy(np, orig_ptr, copy_n);
    free(orig_ptr);
    return np;
}

static uint8_t g_cabi_ret_area[1024] __attribute__((aligned(16)));

int32_t eris_cabi_ret_area(void) {
    return (int32_t)(uintptr_t)g_cabi_ret_area;
}

int32_t eris_cabi_alloc(int32_t size, int32_t align) {
    if (size <= 0) {
        return align > 0 ? align : 1;
    }
    return (int32_t)(uintptr_t)cabi_realloc(NULL, 0, align > 0 ? (size_t)align : 1U, (size_t)size);
}

void eris_cabi_free(int32_t ptr) {
    if (ptr > 16) {
        free((void *)(uintptr_t)ptr);
    }
}

int32_t eris_cabi_load_u8(int32_t addr) {
    uint8_t v = 0;
    memcpy(&v, (const void *)(uintptr_t)addr, 1);
    return (int32_t)v;
}

int32_t eris_cabi_load_u16(int32_t addr) {
    uint16_t v = 0;
    memcpy(&v, (const void *)(uintptr_t)addr, 2);
    return (int32_t)v;
}

int32_t eris_cabi_load_i32(int32_t addr) {
    int32_t v = 0;
    memcpy(&v, (const void *)(uintptr_t)addr, 4);
    return v;
}

int64_t eris_cabi_load_i64(int32_t addr) {
    int64_t v = 0;
    memcpy(&v, (const void *)(uintptr_t)addr, 8);
    return v;
}

float eris_cabi_load_f32(int32_t addr) {
    float v = 0.0f;
    memcpy(&v, (const void *)(uintptr_t)addr, 4);
    return v;
}

double eris_cabi_load_f64(int32_t addr) {
    double v = 0.0;
    memcpy(&v, (const void *)(uintptr_t)addr, 8);
    return v;
}

void eris_cabi_store_u8(int32_t addr, int32_t v) {
    uint8_t b = (uint8_t)v;
    memcpy((void *)(uintptr_t)addr, &b, 1);
}

void eris_cabi_store_u16(int32_t addr, int32_t v) {
    uint16_t b = (uint16_t)v;
    memcpy((void *)(uintptr_t)addr, &b, 2);
}

void eris_cabi_store_i32(int32_t addr, int32_t v) {
    memcpy((void *)(uintptr_t)addr, &v, 4);
}

void eris_cabi_store_i64(int32_t addr, int64_t v) {
    memcpy((void *)(uintptr_t)addr, &v, 8);
}

void eris_cabi_store_f32(int32_t addr, float v) {
    memcpy((void *)(uintptr_t)addr, &v, 4);
}

void eris_cabi_store_f64(int32_t addr, double v) {
    memcpy((void *)(uintptr_t)addr, &v, 8);
}

void *eris_cabi_str_read(int32_t ptr, int32_t len) {
    if (ptr == 0 || len <= 0) {
        return eris_str_new(NULL, 0);
    }
    return eris_str_new((const uint8_t *)(uintptr_t)ptr, (int64_t)len);
}

int32_t eris_cabi_str_len(const void *s) {
    if (!s) return 0;
    int64_t l = rd_i64(s, STR_LEN);
    return l > 0 ? (int32_t)l : 0;
}

int32_t eris_cabi_str_copy(const void *s) {
    if (!s) return 1;
    int64_t len = rd_i64(s, STR_LEN);
    if (len <= 0) return 1;
    void *buf = malloc((size_t)len);
    if (!buf) __builtin_trap();
    memcpy(buf, (const uint8_t *)s + STR_BYTES, (size_t)len);
    return (int32_t)(uintptr_t)buf;
}

void eris_cabi_str_write(const void *s, int32_t ptr_addr, int32_t len_addr) {
    int32_t len = eris_cabi_str_len(s);
    int32_t ptr = eris_cabi_str_copy(s);
    eris_cabi_store_i32(ptr_addr, ptr);
    eris_cabi_store_i32(len_addr, len);
}

void *eris_cabi_bytes_read(int32_t ptr, int32_t len) {
    void *arr = rt_alloc_obj(ARR_SIZE, TAG_ARRAY);
    wr_i64(arr, ARR_ESIZE, 1);
    wr_i64(arr, ARR_EKIND, EK_U8);
    if (ptr != 0 && len > 0) {
        uint8_t *buf = (uint8_t *)malloc((size_t)len);
        if (!buf) __builtin_trap();
        memcpy(buf, (const void *)(uintptr_t)ptr, (size_t)len);
        wr_ptr(arr, ARR_DATA, buf);
        wr_i64(arr, ARR_LEN, (int64_t)len);
        wr_i64(arr, ARR_CAP, (int64_t)len);
    }
    return arr;
}

int32_t eris_cabi_bytes_len(const void *arr) {
    if (!arr) return 0;
    int64_t l = rd_i64(arr, ARR_LEN);
    return l > 0 ? (int32_t)l : 0;
}

int32_t eris_cabi_bytes_copy(const void *arr) {
    if (!arr) return 1;
    int64_t len = rd_i64(arr, ARR_LEN);
    if (len <= 0) return 1;
    const void *data = rd_ptr(arr, ARR_DATA);
    if (!data) return 1;
    void *buf = malloc((size_t)len);
    if (!buf) __builtin_trap();
    memcpy(buf, data, (size_t)len);
    return (int32_t)(uintptr_t)buf;
}

/* =====================================================================
 * Extended freestanding runtime for browser WebAssembly apps (eris-wgpu,
 * eriten, eris-phaser, wgpui-kit, std:fs/time/process/encoding/c).
 * Zero additional "env" imports — safe for ERIS_WASM_COMPONENT mode.
 * ===================================================================== */

#define ERR_SIZE_WASM 64

/* ---- Error & Exception primitives ---- */
void *eris_error_new(const uint8_t *msg, int64_t len) {
    void *obj = rt_alloc_obj(ERR_SIZE_WASM, TAG_ERROR);
    wr_ptr(obj, ERR_MSG, eris_str_new(msg, len));
    wr_ptr(obj, ERR_STACK, eris_str_new(NULL, 0));
    return obj;
}

void *eris_error_new_at(const uint8_t *msg, int64_t len, const uint8_t *stk, int64_t slen) {
    void *obj = rt_alloc_obj(ERR_SIZE_WASM, TAG_ERROR);
    wr_ptr(obj, ERR_MSG, eris_str_new(msg, len));
    wr_ptr(obj, ERR_STACK, eris_str_new(stk, slen));
    return obj;
}

/* Frame chain: the wasm runtime keeps no call-frame chain (see the
 * eris_error_new_stack fallback below), so the frame instrumentation
 * codegen emits for every function is accepted and discarded here,
 * matching the eris_exc_push/pop stubs. */
void eris_frame_push(const char *name, int64_t nlen, const char *file, int64_t flen) {
    (void)name; (void)nlen; (void)file; (void)flen;
}
void eris_frame_pop(void) {}
void eris_frame_set_line(int32_t line) { (void)line; }

/* Wasm fallback: no frame chain yet, keep the single construction frame. */
void *eris_error_new_stack(const uint8_t *msg, int64_t len,
                           const char *tname, int64_t tnlen,
                           const char *tfile, int64_t tflen, int32_t tline) {
    char buf[1024];
    size_t n = 0;
    char num[16];
    int nn = 0;
    int64_t v = tline;
    if (v == 0) { num[nn++] = '0'; }
    else {
        char rev[16]; int rn = 0;
        while (v > 0) { rev[rn++] = (char)('0' + (v % 10)); v /= 10; }
        while (rn > 0) { num[nn++] = rev[--rn]; }
    }
    num[nn] = '\0';
    {
        size_t need = 3 + (size_t)tnlen + 2 + (size_t)tflen + 1 + (size_t)nn + 1;
        if (need > sizeof(buf)) { tnlen = 0; tflen = 0; }
    }
    memcpy(buf + n, "at ", 3); n += 3;
    if (tnlen > 0) { memcpy(buf + n, tname, (size_t)tnlen); n += (size_t)tnlen; }
    memcpy(buf + n, " (", 2); n += 2;
    if (tflen > 0) { memcpy(buf + n, tfile, (size_t)tflen); n += (size_t)tflen; }
    buf[n++] = ':';
    memcpy(buf + n, num, (size_t)nn); n += (size_t)nn;
    buf[n++] = ')';
    return eris_error_new_at(msg, len, (const uint8_t *)buf, (int64_t)n);
}

void eris_throw(void *err) {
    if (err) {
        void *m = rd_ptr(err, ERR_MSG);
        if (m) {
            host_panic((const uint8_t *)m + STR_BYTES, (int32_t)rd_i64(m, STR_LEN));
            __builtin_trap();
        }
    }
    static const uint8_t msg[] = "uncaught exception";
    host_panic(msg, (int32_t)(sizeof(msg) - 1));
    __builtin_trap();
}

void eris_throw_error(const uint8_t *msg, int64_t len) {
    eris_throw(eris_error_new(msg, len));
}

void eris_exc_push(void *buf, void **slot) { (void)buf; (void)slot; }
void eris_exc_pop(void) {}
int32_t setjmp(void *buf) { (void)buf; return 0; }

/* ---- Single-threaded lock & CC no-ops ---- */
void eris_op_lock(void *obj) { (void)obj; }
void eris_op_unlock(void) {}
void eris_cc_buffer_root(void *obj) { (void)obj; }

/* ---- UTF-8 & String helpers ---- */
static int64_t wasm_utf8_decode_one(const uint8_t *s, int64_t len, int64_t pos, int64_t *step_out) {
    if (!s || pos < 0 || pos >= len) {
        if (step_out) *step_out = 0;
        return -1;
    }
    uint8_t b0 = s[pos];
    if (b0 < 0x80) {
        if (step_out) *step_out = 1;
        return (int64_t)b0;
    }
    if ((b0 & 0xE0) == 0xC0 && pos + 1 < len) {
        if (step_out) *step_out = 2;
        return ((int64_t)(b0 & 0x1F) << 6) | (int64_t)(s[pos + 1] & 0x3F);
    }
    if ((b0 & 0xF0) == 0xE0 && pos + 2 < len) {
        if (step_out) *step_out = 3;
        return ((int64_t)(b0 & 0x0F) << 12) | ((int64_t)(s[pos + 1] & 0x3F) << 6) |
               (int64_t)(s[pos + 2] & 0x3F);
    }
    if ((b0 & 0xF8) == 0xF0 && pos + 3 < len) {
        if (step_out) *step_out = 4;
        return ((int64_t)(b0 & 0x07) << 18) | ((int64_t)(s[pos + 1] & 0x3F) << 12) |
               ((int64_t)(s[pos + 2] & 0x3F) << 6) | (int64_t)(s[pos + 3] & 0x3F);
    }
    if (step_out) *step_out = 1;
    return 0xFFFD;
}

int64_t eris_str_len_chars(const uint8_t *s, int64_t len) {
    return wasm_utf8_char_count(s, len);
}

void eris_str_slice(const uint8_t *ptr, int64_t len, int64_t start, uint8_t has_start,
                    int64_t end, uint8_t has_end, const uint8_t **out_p, int64_t *out_l) {
    if (!ptr || len <= 0) {
        *out_p = ptr;
        *out_l = 0;
        return;
    }
    if (has_start && has_end && start >= 0 && end >= start) {
        int64_t bs = 0, be = len, c = 0, i = 0;
        for (; i < len && c < start; i++) {
            if ((ptr[i] & 0xC0) != 0x80) c++;
        }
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
    int64_t clen = wasm_utf8_char_count(ptr, len);
    int64_t s = has_start ? start : 0;
    int64_t e = has_end ? end : clen;
    if (s < 0) s = clen + s;
    if (e < 0) e = clen + e;
    if (s < 0) s = 0;
    if (s > clen) s = clen;
    if (e < s) e = s;
    if (e > clen) e = clen;
    int64_t bs = wasm_utf8_char_to_byte(ptr, len, s);
    int64_t be = bs + wasm_utf8_char_to_byte(ptr + bs, len - bs, e - s);
    *out_p = ptr + bs;
    *out_l = be - bs;
}

int64_t eris_str_index_of(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    if (nlen <= 0) return 0;
    if (!s || !n || nlen > slen) return -1;
    int64_t limit = slen - nlen;
    uint8_t first = n[0];
    for (int64_t i = 0; i <= limit; i++) {
        if (s[i] == first && (nlen == 1 || memcmp(s + i + 1, n + 1, (size_t)(nlen - 1)) == 0)) {
            return wasm_utf8_byte_to_char(s, i);
        }
    }
    return -1;
}

uint8_t eris_str_includes(const uint8_t *s, int64_t slen, const uint8_t *n, int64_t nlen) {
    return eris_str_index_of(s, slen, n, nlen) >= 0 ? 1 : 0;
}

uint8_t eris_str_starts_with(const uint8_t *s, int64_t slen, const uint8_t *p, int64_t plen) {
    if (plen > slen) return 0;
    return plen <= 0 || (s && p && memcmp(s, p, (size_t)plen) == 0) ? 1 : 0;
}

uint8_t eris_str_ends_with(const uint8_t *s, int64_t slen, const uint8_t *p, int64_t plen) {
    if (plen > slen) return 0;
    return plen <= 0 || (s && p && memcmp(s + slen - plen, p, (size_t)plen) == 0) ? 1 : 0;
}

void *eris_str_trim(const uint8_t *s, int64_t len) {
    if (!s || len <= 0) return eris_str_new(NULL, 0);
    int64_t a = 0, b = len;
    while (a < b && wasm_isspace(s[a])) a++;
    while (b > a && wasm_isspace(s[b - 1])) b--;
    return eris_str_new(s + a, b - a);
}

void *eris_str_char_at(const uint8_t *s, int64_t len, int64_t idx) {
    if (!s || idx < 0) return eris_str_new(NULL, 0);
    int64_t clen = wasm_utf8_char_count(s, len);
    if (idx >= clen) return eris_str_new(NULL, 0);
    int64_t bs = wasm_utf8_char_to_byte(s, len, idx);
    int64_t step = 1;
    (void)wasm_utf8_decode_one(s, len, bs, &step);
    return eris_str_new(s + bs, step);
}

int64_t eris_str_code_point_at(const uint8_t *s, int64_t len, int64_t idx) {
    if (!s || idx < 0) return -1;
    int64_t clen = wasm_utf8_char_count(s, len);
    if (idx >= clen) return -1;
    int64_t bs = wasm_utf8_char_to_byte(s, len, idx);
    return wasm_utf8_decode_one(s, len, bs, NULL);
}

void *eris_str_from_code_point(int64_t cp) {
    if (cp < 0 || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF)) {
        static const uint8_t err[] = "String.fromCodePoint: invalid Unicode code point";
        eris_throw_error(err, (int64_t)(sizeof(err) - 1));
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

char *eris_string_to_cstr(const uint8_t *ptr, int64_t len) {
    if (len < 0) len = 0;
    char *buf = (char *)malloc((size_t)len + 1U);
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

/* ---- std:encoding UTF-8 bridge ---- */
void *eris_std_encoding_encode(void *str_obj) {
    int64_t len = str_obj ? rd_i64(str_obj, STR_LEN) : 0;
    const uint8_t *src = str_obj ? ((const uint8_t *)str_obj + STR_BYTES) : NULL;
    void *arr = eris_array_new(1, EK_U8);
    if (len > 0 && src) {
        uint8_t *buf = (uint8_t *)malloc((size_t)len);
        if (!buf) {
            static const uint8_t oom[] = "panic: wasm out of memory";
            host_panic(oom, (int32_t)(sizeof(oom) - 1));
            __builtin_trap();
        }
        memcpy(buf, src, (size_t)len);
        wr_ptr(arr, ARR_DATA, buf);
        wr_i64(arr, ARR_LEN, len);
        wr_i64(arr, ARR_CAP, len);
    }
    return arr;
}

void *eris_std_encoding_decode(void *arr_obj) {
    if (!arr_obj) return eris_str_new(NULL, 0);
    int64_t len = rd_i64(arr_obj, ARR_LEN);
    const uint8_t *src = (const uint8_t *)rd_ptr(arr_obj, ARR_DATA);
    return eris_str_new(src, len);
}

/* ---- Map delete ---- */
uint8_t eris_map_delete(void *obj, const uint8_t *key) {
    if (!obj) return 0;
    int64_t idx = wasm_map_find(obj, key);
    if (idx < 0) return 0;
    int64_t len = rd_i64(obj, MAP_LEN);
    uint64_t kk = (uint64_t)rd_i64(obj, MAP_KEY_KIND);
    uint64_t ks = (uint64_t)rd_i64(obj, MAP_KEY_SIZE);
    uint64_t vk = (uint64_t)rd_i64(obj, MAP_VAL_KIND);
    uint64_t vs = (uint64_t)rd_i64(obj, MAP_VAL_SIZE);
    uint64_t stride = ks + vs;
    uint8_t *entries = (uint8_t *)rd_ptr(obj, MAP_ENTRIES);
    uint8_t *slot = entries + (size_t)idx * stride;
    if (ks > 0) wasm_slot_release(kk, slot);
    if (vs > 0) wasm_slot_release(vk, slot + ks);
    if (idx + 1 < len) {
        memmove(slot, slot + stride, (size_t)(len - idx - 1) * stride);
    }
    wr_i64(obj, MAP_LEN, len - 1);
    return 1;
}

/* ---- Compiler builtin: 128-bit multiply (__multi3) ---- */
void __multi3(uint64_t *out, uint64_t a_lo, uint64_t a_hi, uint64_t b_lo, uint64_t b_hi) {
    uint64_t a0 = a_lo & 0xFFFFFFFFULL;
    uint64_t a1 = a_lo >> 32;
    uint64_t b0 = b_lo & 0xFFFFFFFFULL;
    uint64_t b1 = b_lo >> 32;
    uint64_t p00 = a0 * b0;
    uint64_t p01 = a0 * b1;
    uint64_t p10 = a1 * b0;
    uint64_t p11 = a1 * b1;
    uint64_t mid = (p00 >> 32) + (p01 & 0xFFFFFFFFULL) + (p10 & 0xFFFFFFFFULL);
    uint64_t lo = (p00 & 0xFFFFFFFFULL) | (mid << 32);
    uint64_t hi = p11 + (p01 >> 32) + (p10 >> 32) + (mid >> 32) + a_lo * b_hi + a_hi * b_lo;
    out[0] = lo;
    out[1] = hi;
}

/* ---- Pure-C freestanding math library ---- */
static const double WASM_PI      = 3.14159265358979323846;
static const double WASM_HALF_PI = 1.57079632679489661923;
static const double WASM_TWO_PI  = 6.28318530717958647692;
static const double WASM_LN2     = 0.69314718055994530942;
static const double WASM_NAN     = 0.0 / 0.0;
static const double WASM_INF     = 1.0 / 0.0;

double fabs(double x)  { return __builtin_fabs(x); }
double sqrt(double x)  { return __builtin_sqrt(x); }
double floor(double x) { return __builtin_floor(x); }
double ceil(double x)  { return __builtin_ceil(x); }
double trunc(double x) { return __builtin_trunc(x); }

double fmod(double a, double b) {
    if (b == 0.0 || a != a || b != b) return WASM_NAN;
    return a - __builtin_trunc(a / b) * b;
}

static double wasm_sin_reduced(double x) {
    double x2 = x * x;
    double term = x;
    double sum = x;
    for (int i = 1; i <= 11; i++) {
        term *= -x2 / (double)((2 * i) * (2 * i + 1));
        sum += term;
    }
    return sum;
}

static double wasm_cos_reduced(double x) {
    double x2 = x * x;
    double term = 1.0;
    double sum = 1.0;
    for (int i = 1; i <= 11; i++) {
        term *= -x2 / (double)((2 * i - 1) * (2 * i));
        sum += term;
    }
    return sum;
}

double sin(double x) {
    if (x != x || x == WASM_INF || x == -WASM_INF) return WASM_NAN;
    double k = __builtin_floor(x / WASM_TWO_PI + 0.5);
    double r = x - k * WASM_TWO_PI;
    if (r > WASM_HALF_PI) {
        r = WASM_PI - r;
    } else if (r < -WASM_HALF_PI) {
        r = -WASM_PI - r;
    }
    return wasm_sin_reduced(r);
}

double cos(double x) {
    if (x != x || x == WASM_INF || x == -WASM_INF) return WASM_NAN;
    double k = __builtin_floor(x / WASM_TWO_PI + 0.5);
    double r = x - k * WASM_TWO_PI;
    double sgn = 1.0;
    if (r > WASM_HALF_PI) {
        r = WASM_PI - r;
        sgn = -1.0;
    } else if (r < -WASM_HALF_PI) {
        r = -WASM_PI - r;
        sgn = -1.0;
    }
    return sgn * wasm_cos_reduced(r);
}

double tan(double x) {
    double c = cos(x);
    if (c == 0.0) return WASM_NAN;
    return sin(x) / c;
}

double atan(double x) {
    if (x != x) return WASM_NAN;
    int neg = 0;
    if (x < 0.0) { neg = 1; x = -x; }
    int recip = 0;
    if (x > 1.0) { recip = 1; x = 1.0 / x; }
    /* Reduce further to |x| <= tan(pi/12) for rapid convergence */
    int shifted = 0;
    if (x > 0.2679491924311227) {
        const double sq3 = 1.7320508075688772;
        x = (sq3 * x - 1.0) / (sq3 + x);
        shifted = 1;
    }
    double x2 = x * x;
    double term = x;
    double sum = x;
    for (int i = 1; i <= 16; i++) {
        term *= -x2;
        sum += term / (double)(2 * i + 1);
    }
    if (shifted) sum += WASM_PI / 6.0;
    if (recip) sum = WASM_HALF_PI - sum;
    return neg ? -sum : sum;
}

double atan2(double y, double x) {
    if (x != x || y != y) return WASM_NAN;
    if (x > 0.0) return atan(y / x);
    if (x < 0.0) return (y >= 0.0) ? (atan(y / x) + WASM_PI) : (atan(y / x) - WASM_PI);
    if (y > 0.0) return WASM_HALF_PI;
    if (y < 0.0) return -WASM_HALF_PI;
    return 0.0;
}

double exp(double x) {
    if (x != x) return WASM_NAN;
    if (x > 709.0) return WASM_INF;
    if (x < -745.0) return 0.0;
    double k_f = __builtin_floor(x / WASM_LN2 + 0.5);
    int k = (int)k_f;
    double r = x - k_f * WASM_LN2;
    double term = 1.0;
    double sum = 1.0;
    for (int i = 1; i <= 20; i++) {
        term *= r / (double)i;
        sum += term;
    }
    double scale = 1.0;
    if (k > 0) {
        double base = 2.0;
        int e = k;
        while (e > 0) {
            if (e & 1) scale *= base;
            base *= base;
            e >>= 1;
        }
    } else if (k < 0) {
        double base = 0.5;
        int e = -k;
        while (e > 0) {
            if (e & 1) scale *= base;
            base *= base;
            e >>= 1;
        }
    }
    return sum * scale;
}

double log(double x) {
    if (x != x || x < 0.0) return WASM_NAN;
    if (x == 0.0) return -WASM_INF;
    if (x == WASM_INF) return WASM_INF;
    int e = 0;
    while (x >= 2.0) { x *= 0.5; e++; }
    while (x < 0.5)  { x *= 2.0; e--; }
    /* Now 0.5 <= x < 2.0; use atanh series: ln(x) = 2 * sum t^(2k+1)/(2k+1) */
    double t = (x - 1.0) / (x + 1.0);
    double t2 = t * t;
    double term = t;
    double sum = t;
    for (int i = 1; i <= 18; i++) {
        term *= t2;
        sum += term / (double)(2 * i + 1);
    }
    return 2.0 * sum + (double)e * WASM_LN2;
}

double pow(double base, double ex) {
    if (ex == 0.0) return 1.0;
    if (base != base || ex != ex) return WASM_NAN;
    if (base == 1.0) return 1.0;
    if (base == 0.0) return ex > 0.0 ? 0.0 : WASM_INF;
    double ex_trunc = __builtin_trunc(ex);
    int is_int = (ex == ex_trunc);
    if (is_int && __builtin_fabs(ex) <= 64.0) {
        int n = (int)ex_trunc;
        int neg = 0;
        if (n < 0) { neg = 1; n = -n; }
        double r = 1.0;
        double b = base;
        while (n > 0) {
            if (n & 1) r *= b;
            b *= b;
            n >>= 1;
        }
        return neg ? (1.0 / r) : r;
    }
    if (base < 0.0) {
        if (!is_int) return WASM_NAN;
        double odd = (fmod(__builtin_fabs(ex_trunc), 2.0) != 0.0) ? -1.0 : 1.0;
        return odd * exp(ex * log(-base));
    }
    return exp(ex * log(base));
}

double eris_pow_f64(double a, double b) { return pow(a, b); }

/* ---- In-memory Virtual File System (VFS) ---- */
#define WASM_VFS_MAX_FILES 128

typedef struct {
    int in_use;
    char *path;
    uint8_t *data;
    size_t len;
} WasmVfsEntry;

static WasmVfsEntry g_vfs[WASM_VFS_MAX_FILES];

static int wasm_vfs_find_cstr(const char *path) {
    if (!path) return -1;
    size_t pl = strlen(path);
    for (int i = 0; i < WASM_VFS_MAX_FILES; i++) {
        if (g_vfs[i].in_use && g_vfs[i].path &&
            strlen(g_vfs[i].path) == pl &&
            memcmp(g_vfs[i].path, path, pl) == 0) {
            return i;
        }
    }
    return -1;
}

static int wasm_vfs_put(const char *path, size_t path_len, const uint8_t *data, size_t data_len) {
    if (!path || path_len == 0) return -1;
    char *kbuf = (char *)malloc(path_len + 1U);
    if (!kbuf) return -1;
    memcpy(kbuf, path, path_len);
    kbuf[path_len] = '\0';
    int idx = wasm_vfs_find_cstr(kbuf);
    if (idx >= 0) {
        free(kbuf);
        free(g_vfs[idx].data);
        g_vfs[idx].data = NULL;
        g_vfs[idx].len = 0;
    } else {
        for (int i = 0; i < WASM_VFS_MAX_FILES; i++) {
            if (!g_vfs[i].in_use) { idx = i; break; }
        }
        if (idx < 0) { free(kbuf); return -1; }
        g_vfs[idx].in_use = 1;
        g_vfs[idx].path = kbuf;
    }
    if (data_len > 0) {
        uint8_t *dbuf = (uint8_t *)malloc(data_len);
        if (!dbuf) return -1;
        if (data) memcpy(dbuf, data, data_len);
        else memset(dbuf, 0, data_len);
        g_vfs[idx].data = dbuf;
        g_vfs[idx].len = data_len;
    }
    return 0;
}

WASM_EXPORT("eris_vfs_write")
int32_t eris_vfs_write(const char *path, int32_t path_len, const uint8_t *data, int32_t data_len) {
    if (!path || path_len <= 0 || data_len < 0) return -1;
    return wasm_vfs_put(path, (size_t)path_len, data, (size_t)data_len);
}

WASM_EXPORT("eris_vfs_read_len")
int32_t eris_vfs_read_len(const char *path, int32_t path_len) {
    if (!path || path_len <= 0) return -1;
    char *kbuf = (char *)malloc((size_t)path_len + 1U);
    if (!kbuf) return -1;
    memcpy(kbuf, path, (size_t)path_len);
    kbuf[path_len] = '\0';
    int idx = wasm_vfs_find_cstr(kbuf);
    free(kbuf);
    return idx >= 0 ? (int32_t)g_vfs[idx].len : -1;
}

WASM_EXPORT("eris_vfs_read_ptr")
int32_t eris_vfs_read_ptr(const char *path, int32_t path_len) {
    if (!path || path_len <= 0) return 0;
    char *kbuf = (char *)malloc((size_t)path_len + 1U);
    if (!kbuf) return 0;
    memcpy(kbuf, path, (size_t)path_len);
    kbuf[path_len] = '\0';
    int idx = wasm_vfs_find_cstr(kbuf);
    free(kbuf);
    return (idx >= 0 && g_vfs[idx].data) ? (int32_t)(uintptr_t)g_vfs[idx].data : 0;
}

WASM_EXPORT("eris_vfs_clear")
void eris_vfs_clear(void) {
    for (int i = 0; i < WASM_VFS_MAX_FILES; i++) {
        if (g_vfs[i].in_use) {
            free(g_vfs[i].path);
            free(g_vfs[i].data);
            g_vfs[i].in_use = 0;
            g_vfs[i].path = NULL;
            g_vfs[i].data = NULL;
            g_vfs[i].len = 0;
        }
    }
}

/* ---- OS / Time / Process / FS stubs backed by VFS ---- */
void eris_os_free_c(void *p) { free(p); }
int64_t eris_os_time_now_ms_c(void) { return (int64_t)host_now_ms(); }
void eris_os_time_sleep_c(int64_t ms) { (void)ms; }
const char *eris_os_platform_c(void) { return "web"; }
const char *eris_os_arch_c(void) { return "wasm32"; }
int32_t eris_os_cpus_c(void) { return 1; }
char *eris_os_getenv_c(const char *name) { (void)name; return NULL; }
char *eris_os_getcwd_c(void) { return eris_string_to_cstr((const uint8_t *)"/", 1); }
int32_t eris_os_pid_c(void) { return 1; }

void eris_os_exit_c(int32_t code) {
    if (code != 0) {
        static const uint8_t msg[] = "process exited with non-zero status";
        host_panic(msg, (int32_t)(sizeof(msg) - 1));
        __builtin_trap();
    }
}

int32_t eris_os_process_argc_c(void) { return 0; }
const char *eris_os_process_argv_c(int32_t idx) { (void)idx; return NULL; }

int32_t eris_os_fs_exists_c(const char *path) {
    return wasm_vfs_find_cstr(path) >= 0 ? 1 : 0;
}

int32_t eris_os_fs_mkdir_c(const char *path) {
    (void)path;
    return 0;
}

int32_t eris_os_fs_mkdir_private_c(const char *path) {
    (void)path;
    return 0;
}

int32_t eris_os_fs_remove_c(const char *path) {
    int idx = wasm_vfs_find_cstr(path);
    if (idx < 0) return -1;
    free(g_vfs[idx].path);
    free(g_vfs[idx].data);
    g_vfs[idx].in_use = 0;
    g_vfs[idx].path = NULL;
    g_vfs[idx].data = NULL;
    g_vfs[idx].len = 0;
    return 0;
}

int32_t eris_os_fs_rmdir_c(const char *path) { (void)path; return -1; }
int32_t eris_os_fs_rename_c(const char *src, const char *dst) { (void)src; (void)dst; return -1; }
char *eris_os_fs_readdir_c(const char *path) { (void)path; return NULL; }
int32_t eris_os_fs_stat_c(const char *path, int64_t *out_size, int64_t *out_mtime, int32_t *out_kind) {
    int idx = wasm_vfs_find_cstr(path);
    if (idx < 0) return -1;
    if (out_size) *out_size = (int64_t)g_vfs[idx].len;
    if (out_mtime) *out_mtime = 0;
    if (out_kind) *out_kind = 1;
    return 0;
}

int64_t eris_os_fs_write_bytes_c(const char *path, const uint8_t *data, int64_t len) {
    if (!path || len < 0) return -1;
    if (wasm_vfs_put(path, strlen(path), data, (size_t)len) != 0) return -1;
    return len;
}

uint8_t *eris_os_fs_read_bytes_c(const char *path, int64_t *out_len) {
    int idx = wasm_vfs_find_cstr(path);
    if (idx < 0) return NULL;
    size_t n = g_vfs[idx].len;
    uint8_t *copy = (uint8_t *)malloc(n > 0 ? n : 1U);
    if (!copy) return NULL;
    if (n > 0 && g_vfs[idx].data) memcpy(copy, g_vfs[idx].data, n);
    if (out_len) *out_len = (int64_t)n;
    return copy;
}

char *eris_os_path_canonicalize_c(const char *path) {
    if (!path) return NULL;
    return eris_string_to_cstr((const uint8_t *)path, (int64_t)strlen(path));
}

int64_t eris_os_io_write_c(int32_t fd, const uint8_t *buf, int64_t len) {
    if (!buf || len <= 0) return 0;
    if (fd == 2) host_err(buf, (int32_t)len);
    else host_log(buf, (int32_t)len);
    return len;
}

void eris_os_io_binary_mode_c(void) {}


