/* Portable pure-C11 WebAssembly MVP host parser & interpreter for ErisScript.
 * Zero external dependencies; enables Rust-like `.wasm` module importing and execution
 * on native targets (Linux, macOS, Windows, Android/Termux).
 */
#include "wasm_host.h"

#include <limits.h>
#include <math.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

#if defined(_WIN32) && defined(_MSC_VER)
#define ERIS_WASM_TLS __declspec(thread)
#else
#define ERIS_WASM_TLS _Thread_local
#endif

static ERIS_WASM_TLS char g_wasm_err[256] = "";

static void wasm_set_err(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(g_wasm_err, sizeof(g_wasm_err), fmt, ap);
    va_end(ap);
}

const char *eris_wasm_last_error_c(void) {
    return g_wasm_err;
}

/* ---- Value types ---- */
#define WT_I32   0x7F
#define WT_I64   0x7E
#define WT_F32   0x7D
#define WT_F64   0x7C
#define WT_VOID  0x40

#define WASM_PAGE_BYTES 65536ULL
#define WASM_MAX_PAGES  4096U /* 256 MiB safety cap */
#define WASM_MAX_STACK  4096U
#define WASM_MAX_CTRL   256U
#define WASM_MAX_CALLS  512U

typedef union WasmVal {
    uint32_t u32;
    int32_t  i32;
    uint64_t u64;
    int64_t  i64;
    float    f32;
    double   f64;
} WasmVal;

typedef struct WasmFuncType {
    uint8_t *params;
    uint32_t nparams;
    uint8_t *results;
    uint32_t nresults;
} WasmFuncType;

typedef struct WasmLocalGroup {
    uint32_t count;
    uint8_t  type;
} WasmLocalGroup;

typedef struct WasmFuncBody {
    uint32_t type_idx;
    uint32_t total_locals; /* params + declared locals */
    uint32_t nparams;
    uint8_t *local_types;
    const uint8_t *code;
    size_t code_len;
} WasmFuncBody;

typedef struct WasmGlobal {
    uint8_t type;
    uint8_t mut_flag;
    WasmVal val;
} WasmGlobal;

typedef struct WasmExport {
    char *name;
    uint8_t kind;
    uint32_t index;
} WasmExport;

typedef struct WasmInstance {
    uint8_t *raw;
    size_t raw_len;

    WasmFuncType *types;
    uint32_t ntypes;

    uint32_t *func_type_idxs;
    uint32_t nfuncs;

    WasmFuncBody *bodies;
    uint32_t nbodies;

    WasmGlobal *globals;
    uint32_t nglobals;

    WasmExport *exports;
    uint32_t nexports;

    uint8_t *mem;
    size_t mem_pages;
    size_t mem_max_pages;
    int has_mem_max;

    int has_start;
    uint64_t fuel_remaining;
    int fuel_enabled;
    size_t custom_max_pages;
    uint32_t start_func;
} WasmInstance;

/* ---- Binary reader helpers ---- */
typedef struct Reader {
    const uint8_t *p;
    size_t len;
    size_t pos;
} Reader;

static int rd_u8(Reader *r, uint8_t *out) {
    if (r->pos >= r->len) return 0;
    *out = r->p[r->pos++];
    return 1;
}

static int rd_bytes(Reader *r, size_t n, const uint8_t **out) {
    if (n > r->len - r->pos) return 0;
    *out = r->p + r->pos;
    r->pos += n;
    return 1;
}

static int rd_u32_leb(Reader *r, uint32_t *out) {
    uint32_t result = 0;
    uint32_t shift = 0;
    for (int i = 0; i < 5; i++) {
        uint8_t b = 0;
        if (!rd_u8(r, &b)) return 0;
        result |= (uint32_t)(b & 0x7FU) << shift;
        if ((b & 0x80U) == 0) {
            *out = result;
            return 1;
        }
        shift += 7;
    }
    return 0;
}

static int rd_s32_leb(Reader *r, int32_t *out) {
    int32_t result = 0;
    uint32_t shift = 0;
    uint8_t b = 0;
    for (int i = 0; i < 5; i++) {
        if (!rd_u8(r, &b)) return 0;
        result |= (int32_t)((uint32_t)(b & 0x7FU) << shift);
        shift += 7;
        if ((b & 0x80U) == 0) {
            if (shift < 32 && (b & 0x40U)) {
                result |= (int32_t)(~0U << shift);
            }
            *out = result;
            return 1;
        }
    }
    return 0;
}

static int rd_s64_leb(Reader *r, int64_t *out) {
    int64_t result = 0;
    uint32_t shift = 0;
    uint8_t b = 0;
    for (int i = 0; i < 10; i++) {
        if (!rd_u8(r, &b)) return 0;
        result |= (int64_t)((uint64_t)(b & 0x7FU) << shift);
        shift += 7;
        if ((b & 0x80U) == 0) {
            if (shift < 64 && (b & 0x40U)) {
                result |= (int64_t)(~0ULL << shift);
            }
            *out = result;
            return 1;
        }
    }
    return 0;
}

static int rd_f32_le(Reader *r, float *out) {
    const uint8_t *bp = NULL;
    if (!rd_bytes(r, 4, &bp)) return 0;
    uint32_t u = (uint32_t)bp[0] | ((uint32_t)bp[1] << 8) |
                 ((uint32_t)bp[2] << 16) | ((uint32_t)bp[3] << 24);
    memcpy(out, &u, sizeof(float));
    return 1;
}

static int rd_f64_le(Reader *r, double *out) {
    const uint8_t *bp = NULL;
    if (!rd_bytes(r, 8, &bp)) return 0;
    uint64_t u = 0;
    for (int i = 0; i < 8; i++) u |= (uint64_t)bp[i] << (i * 8);
    memcpy(out, &u, sizeof(double));
    return 1;
}

static int rd_name(Reader *r, char **out) {
    uint32_t n = 0;
    if (!rd_u32_leb(r, &n)) return 0;
    const uint8_t *bp = NULL;
    if (!rd_bytes(r, n, &bp)) return 0;
    char *s = (char *)malloc((size_t)n + 1U);
    if (!s) return 0;
    if (n > 0) memcpy(s, bp, n);
    s[n] = '\0';
    *out = s;
    return 1;
}

static int rd_block_type(Reader *r, int *has_result) {
    if (r->pos >= r->len) return 0;
    uint8_t peek = r->p[r->pos];
    if (peek == WT_VOID) {
        r->pos++;
        *has_result = 0;
        return 1;
    }
    if (peek == WT_I32 || peek == WT_I64 || peek == WT_F32 || peek == WT_F64) {
        r->pos++;
        *has_result = 1;
        return 1;
    }
    int64_t idx = 0;
    if (!rd_s64_leb(r, &idx)) return 0;
    *has_result = (idx >= 0) ? 1 : 0;
    return 1;
}

/* Skip one instruction starting right after opcode byte; used to find matching else/end. */
static int skip_immediates(Reader *r, uint8_t op) {
    uint32_t u = 0;
    int32_t s32 = 0;
    int64_t s64 = 0;
    float f32 = 0.0f;
    double f64 = 0.0;
    int hr = 0;
    switch (op) {
        case 0x02: case 0x03: case 0x04: /* block, loop, if */
            return rd_block_type(r, &hr);
        case 0x0C: case 0x0D: /* br, br_if */
        case 0x10: /* call */
        case 0x20: case 0x21: case 0x22: /* local.get/set/tee */
        case 0x23: case 0x24: /* global.get/set */
        case 0x3F: case 0x40: /* memory.size/grow */
            return rd_u32_leb(r, &u);
        case 0x0E: { /* br_table */
            uint32_t cnt = 0;
            if (!rd_u32_leb(r, &cnt)) return 0;
            for (uint32_t i = 0; i <= cnt; i++) {
                if (!rd_u32_leb(r, &u)) return 0;
            }
            return 1;
        }
        case 0x11: /* call_indirect */
            return rd_u32_leb(r, &u) && rd_u32_leb(r, &u);
        case 0x28: case 0x29: case 0x2A: case 0x2B:
        case 0x2C: case 0x2D: case 0x2E: case 0x2F:
        case 0x30: case 0x31: case 0x32: case 0x33:
        case 0x34: case 0x35:
        case 0x36: case 0x37: case 0x38: case 0x39:
        case 0x3A: case 0x3B: case 0x3C: case 0x3D: case 0x3E:
            return rd_u32_leb(r, &u) && rd_u32_leb(r, &u);
        case 0x41:
            return rd_s32_leb(r, &s32);
        case 0x42:
            return rd_s64_leb(r, &s64);
        case 0x43:
            return rd_f32_le(r, &f32);
        case 0x44:
            return rd_f64_le(r, &f64);
        default:
            return 1;
    }
}

/* Scan forward from current reader position inside a structured block to find matching else (optional) and end. */
static int find_block_bounds(const uint8_t *code, size_t code_len, size_t start_pc, size_t *else_pc_out, size_t *end_pc_out) {
    Reader r;
    r.p = code;
    r.len = code_len;
    r.pos = start_pc;
    uint32_t depth = 1;
    size_t else_pc = 0;
    while (r.pos < r.len) {
        uint8_t op = 0;
        if (!rd_u8(&r, &op)) return 0;
        if (op == 0x02 || op == 0x03 || op == 0x04) {
            if (!skip_immediates(&r, op)) return 0;
            depth++;
        } else if (op == 0x05) { /* else */
            if (depth == 1 && else_pc == 0) else_pc = r.pos;
        } else if (op == 0x0B) { /* end */
            depth--;
            if (depth == 0) {
                if (else_pc_out) *else_pc_out = else_pc;
                if (end_pc_out) *end_pc_out = r.pos;
                return 1;
            }
        } else {
            if (!skip_immediates(&r, op)) return 0;
        }
    }
    return 0;
}

/* ---- Control frame & execution ---- */
typedef struct CtrlFrame {
    uint8_t kind;     /* 0=func, 1=block, 2=loop, 3=if */
    int has_result;
    size_t sp_base;
    size_t start_pc;  /* for loop target */
    size_t end_pc;    /* pc immediately after matching end */
} CtrlFrame;

static int mem_grow(WasmInstance *inst, uint32_t delta) {
    if (delta == 0) return (int)inst->mem_pages;
    if (inst->mem_pages > WASM_MAX_PAGES || delta > WASM_MAX_PAGES - inst->mem_pages) return -1;
    size_t npages = inst->mem_pages + delta;
    if (inst->has_mem_max && npages > inst->mem_max_pages) return -1;
    if (inst->custom_max_pages > 0 && npages > inst->custom_max_pages) return -1;
    size_t new_bytes = npages * (size_t)WASM_PAGE_BYTES;
    uint8_t *nm = (uint8_t *)realloc(inst->mem, new_bytes);
    if (!nm) return -1;
    memset(nm + inst->mem_pages * (size_t)WASM_PAGE_BYTES, 0, (size_t)delta * (size_t)WASM_PAGE_BYTES);
    inst->mem = nm;
    size_t old_pages = inst->mem_pages;
    inst->mem_pages = npages;
    return (int)old_pages;
}

static int mem_bounds_ok(const WasmInstance *inst, uint64_t addr, size_t size) {
    uint64_t total = (uint64_t)inst->mem_pages * WASM_PAGE_BYTES;
    if (addr > total || size > total - addr) return 0;
    return 1;
}

static int eval_init_expr(WasmInstance *inst, Reader *r, WasmVal *out) {
    WasmVal val;
    val.u64 = 0;
    for (;;) {
        uint8_t op = 0;
        if (!rd_u8(r, &op)) return 0;
        switch (op) {
            case 0x0B: *out = val; return 1;
            case 0x41: {
                int32_t v = 0;
                if (!rd_s32_leb(r, &v)) return 0;
                val.i32 = v;
                break;
            }
            case 0x42: {
                int64_t v = 0;
                if (!rd_s64_leb(r, &v)) return 0;
                val.i64 = v;
                break;
            }
            case 0x43:
                if (!rd_f32_le(r, &val.f32)) return 0;
                break;
            case 0x44:
                if (!rd_f64_le(r, &val.f64)) return 0;
                break;
            case 0x23: {
                uint32_t gidx = 0;
                if (!rd_u32_leb(r, &gidx) || gidx >= inst->nglobals) return 0;
                val = inst->globals[gidx].val;
                break;
            }
            default:
                wasm_set_err("unsupported init expr opcode 0x%02x", op);
                return 0;
        }
    }
}

static int exec_func(WasmInstance *inst, uint32_t func_idx, const WasmVal *args, uint32_t argc,
                     WasmVal *res_out, int *has_res_out, uint32_t call_depth) {
    if (call_depth >= WASM_MAX_CALLS) {
        wasm_set_err("wasm call stack overflow");
        return 0;
    }
    if (func_idx >= inst->nbodies) {
        wasm_set_err("wasm invalid function index %u", func_idx);
        return 0;
    }
    const WasmFuncBody *fb = &inst->bodies[func_idx];
    const WasmFuncType *ft = &inst->types[fb->type_idx];
    if (argc != ft->nparams) {
        wasm_set_err("wasm arg count mismatch: expected %u, got %u", ft->nparams, argc);
        return 0;
    }

    WasmVal *locals = NULL;
    if (fb->total_locals > 0) {
        locals = (WasmVal *)calloc(fb->total_locals, sizeof(WasmVal));
        if (!locals) {
            wasm_set_err("wasm out of memory allocating locals");
            return 0;
        }
        for (uint32_t i = 0; i < argc; i++) locals[i] = args[i];
    }

    WasmVal *stack = (WasmVal *)malloc(WASM_MAX_STACK * sizeof(WasmVal));
    CtrlFrame *ctrl = (CtrlFrame *)malloc(WASM_MAX_CTRL * sizeof(CtrlFrame));
    if (!stack || !ctrl) {
        free(locals); free(stack); free(ctrl);
        wasm_set_err("wasm out of memory allocating stacks");
        return 0;
    }

    size_t sp = 0;
    size_t cp = 0;
    ctrl[cp].kind = 0;
    ctrl[cp].has_result = (ft->nresults > 0) ? 1 : 0;
    ctrl[cp].sp_base = 0;
    ctrl[cp].start_pc = 0;
    ctrl[cp].end_pc = fb->code_len;
    cp++;

    Reader r;
    r.p = fb->code;
    r.len = fb->code_len;
    r.pos = 0;

    int ok = 1;
    while (r.pos < r.len && cp > 0) {
        if (inst->fuel_enabled) {
            if (inst->fuel_remaining == 0) {
                wasm_set_err("wasm fuel exhausted");
                ok = 0;
                goto done;
            }
            inst->fuel_remaining--;
        }
        uint8_t op = r.p[r.pos++];
        switch (op) {
            case 0x00: /* unreachable */
                wasm_set_err("wasm trap: unreachable");
                ok = 0;
                goto done;
            case 0x01: /* nop */
                break;
            case 0x02: /* block */
            case 0x03: /* loop */ {
                int hr = 0;
                if (!rd_block_type(&r, &hr) || cp >= WASM_MAX_CTRL) { ok = 0; goto done; }
                size_t end_pc = 0;
                if (!find_block_bounds(r.p, r.len, r.pos, NULL, &end_pc)) { ok = 0; goto done; }
                ctrl[cp].kind = (op == 0x02) ? 1 : 2;
                ctrl[cp].has_result = hr;
                ctrl[cp].sp_base = sp;
                ctrl[cp].start_pc = r.pos;
                ctrl[cp].end_pc = end_pc;
                cp++;
                break;
            }
            case 0x04: /* if */ {
                int hr = 0;
                if (!rd_block_type(&r, &hr) || sp == 0 || cp >= WASM_MAX_CTRL) { ok = 0; goto done; }
                size_t else_pc = 0, end_pc = 0;
                if (!find_block_bounds(r.p, r.len, r.pos, &else_pc, &end_pc)) { ok = 0; goto done; }
                int32_t cond = stack[--sp].i32;
                ctrl[cp].kind = 3;
                ctrl[cp].has_result = hr;
                ctrl[cp].sp_base = sp;
                ctrl[cp].start_pc = r.pos;
                ctrl[cp].end_pc = end_pc;
                cp++;
                if (!cond) {
                    r.pos = else_pc ? else_pc : end_pc;
                    if (!else_pc) cp--;
                }
                break;
            }
            case 0x05: /* else */ {
                if (cp == 0) { ok = 0; goto done; }
                CtrlFrame f = ctrl[--cp];
                if (f.has_result && sp > f.sp_base) {
                    WasmVal v = stack[sp - 1];
                    sp = f.sp_base;
                    stack[sp++] = v;
                } else {
                    sp = f.sp_base;
                }
                r.pos = f.end_pc;
                break;
            }
            case 0x0B: /* end */ {
                if (cp == 0) { ok = 0; goto done; }
                CtrlFrame f = ctrl[--cp];
                if (f.has_result && sp > f.sp_base) {
                    WasmVal v = stack[sp - 1];
                    sp = f.sp_base;
                    stack[sp++] = v;
                } else {
                    sp = f.sp_base;
                }
                if (cp == 0) goto done;
                break;
            }
            case 0x0C: /* br */
            case 0x0D: /* br_if */ {
                uint32_t label = 0;
                if (!rd_u32_leb(&r, &label)) { ok = 0; goto done; }
                if (op == 0x0D) {
                    if (sp == 0) { ok = 0; goto done; }
                    if (stack[--sp].i32 == 0) break;
                }
                if (label >= cp) { ok = 0; goto done; }
                size_t tgt_idx = cp - 1 - label;
                CtrlFrame tgt = ctrl[tgt_idx];
                WasmVal rv; rv.u64 = 0;
                int push_rv = 0;
                if (tgt.kind == 2) {
                    sp = tgt.sp_base;
                    cp = tgt_idx + 1;
                    r.pos = tgt.start_pc;
                } else {
                    if (tgt.has_result && sp > tgt.sp_base) {
                        rv = stack[sp - 1];
                        push_rv = 1;
                    }
                    sp = tgt.sp_base;
                    if (push_rv) stack[sp++] = rv;
                    cp = tgt_idx;
                    r.pos = tgt.end_pc;
                    if (cp == 0) goto done;
                }
                break;
            }
            case 0x0E: { /* br_table */
                uint32_t cnt = 0;
                if (!rd_u32_leb(&r, &cnt) || sp == 0) { ok = 0; goto done; }
                uint32_t idx = stack[--sp].u32;
                uint32_t chosen = 0;
                uint32_t lbl = 0;
                for (uint32_t i = 0; i <= cnt; i++) {
                    if (!rd_u32_leb(&r, &lbl)) { ok = 0; goto done; }
                    if (i == idx || (idx >= cnt && i == cnt)) chosen = lbl;
                }
                if (chosen >= cp) { ok = 0; goto done; }
                size_t tgt_idx = cp - 1 - chosen;
                CtrlFrame tgt = ctrl[tgt_idx];
                WasmVal rv; rv.u64 = 0;
                int push_rv = 0;
                if (tgt.kind == 2) {
                    sp = tgt.sp_base;
                    cp = tgt_idx + 1;
                    r.pos = tgt.start_pc;
                } else {
                    if (tgt.has_result && sp > tgt.sp_base) {
                        rv = stack[sp - 1];
                        push_rv = 1;
                    }
                    sp = tgt.sp_base;
                    if (push_rv) stack[sp++] = rv;
                    cp = tgt_idx;
                    r.pos = tgt.end_pc;
                    if (cp == 0) goto done;
                }
                break;
            }
            case 0x0F: /* return */
                goto done;
            case 0x10: { /* call */
                uint32_t callee = 0;
                if (!rd_u32_leb(&r, &callee) || callee >= inst->nbodies) { ok = 0; goto done; }
                const WasmFuncType *cft = &inst->types[inst->bodies[callee].type_idx];
                if (sp < cft->nparams) { ok = 0; goto done; }
                sp -= cft->nparams;
                WasmVal cres; cres.u64 = 0;
                int chas = 0;
                if (!exec_func(inst, callee, stack + sp, cft->nparams, &cres, &chas, call_depth + 1)) {
                    ok = 0;
                    goto done;
                }
                if (chas) {
                    if (sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                    stack[sp++] = cres;
                }
                break;
            }
            case 0x1A: /* drop */
                if (sp == 0) { ok = 0; goto done; }
                sp--;
                break;
            case 0x1B: { /* select */
                if (sp < 3) { ok = 0; goto done; }
                int32_t c = stack[--sp].i32;
                WasmVal v2 = stack[--sp];
                WasmVal v1 = stack[--sp];
                stack[sp++] = c ? v1 : v2;
                break;
            }
            case 0x20: { /* local.get */
                uint32_t i = 0;
                if (!rd_u32_leb(&r, &i) || i >= fb->total_locals || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++] = locals[i];
                break;
            }
            case 0x21: { /* local.set */
                uint32_t i = 0;
                if (!rd_u32_leb(&r, &i) || i >= fb->total_locals || sp == 0) { ok = 0; goto done; }
                locals[i] = stack[--sp];
                break;
            }
            case 0x22: { /* local.tee */
                uint32_t i = 0;
                if (!rd_u32_leb(&r, &i) || i >= fb->total_locals || sp == 0) { ok = 0; goto done; }
                locals[i] = stack[sp - 1];
                break;
            }
            case 0x23: { /* global.get */
                uint32_t i = 0;
                if (!rd_u32_leb(&r, &i) || i >= inst->nglobals || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++] = inst->globals[i].val;
                break;
            }
            case 0x24: { /* global.set */
                uint32_t i = 0;
                if (!rd_u32_leb(&r, &i) || i >= inst->nglobals || sp == 0) { ok = 0; goto done; }
                inst->globals[i].val = stack[--sp];
                break;
            }
            /* Memory load/store */
            case 0x28: case 0x29: case 0x2A: case 0x2B:
            case 0x2C: case 0x2D: case 0x2E: case 0x2F:
            case 0x30: case 0x31: case 0x32: case 0x33:
            case 0x34: case 0x35: {
                uint32_t align = 0, off = 0;
                if (!rd_u32_leb(&r, &align) || !rd_u32_leb(&r, &off) || sp == 0) { ok = 0; goto done; }
                (void)align;
                uint64_t addr = (uint64_t)stack[--sp].u32 + (uint64_t)off;
                WasmVal v; v.u64 = 0;
                size_t sz = (op == 0x29 || op == 0x2B) ? 8U :
                            (op == 0x28 || op == 0x2A || op == 0x34 || op == 0x35) ? 4U :
                            (op == 0x2E || op == 0x2F || op == 0x32 || op == 0x33) ? 2U : 1U;
                if (!mem_bounds_ok(inst, addr, sz)) {
                    wasm_set_err("wasm trap: out of bounds memory load");
                    ok = 0;
                    goto done;
                }
                const uint8_t *mp = inst->mem + (size_t)addr;
                if (op == 0x28) { uint32_t t; memcpy(&t, mp, 4); v.u32 = t; }
                else if (op == 0x29) { uint64_t t; memcpy(&t, mp, 8); v.u64 = t; }
                else if (op == 0x2A) { float t; memcpy(&t, mp, 4); v.f32 = t; }
                else if (op == 0x2B) { double t; memcpy(&t, mp, 8); v.f64 = t; }
                else if (op == 0x2C) { int8_t t; memcpy(&t, mp, 1); v.i32 = t; }
                else if (op == 0x2D) { v.u32 = mp[0]; }
                else if (op == 0x2E) { int16_t t; memcpy(&t, mp, 2); v.i32 = t; }
                else if (op == 0x2F) { uint16_t t; memcpy(&t, mp, 2); v.u32 = t; }
                else if (op == 0x30) { int8_t t; memcpy(&t, mp, 1); v.i64 = t; }
                else if (op == 0x31) { v.u64 = mp[0]; }
                else if (op == 0x32) { int16_t t; memcpy(&t, mp, 2); v.i64 = t; }
                else if (op == 0x33) { uint16_t t; memcpy(&t, mp, 2); v.u64 = t; }
                else if (op == 0x34) { int32_t t; memcpy(&t, mp, 4); v.i64 = t; }
                else if (op == 0x35) { uint32_t t; memcpy(&t, mp, 4); v.u64 = t; }
                stack[sp++] = v;
                break;
            }
            case 0x36: case 0x37: case 0x38: case 0x39:
            case 0x3A: case 0x3B: case 0x3C: case 0x3D: case 0x3E: {
                uint32_t align = 0, off = 0;
                if (!rd_u32_leb(&r, &align) || !rd_u32_leb(&r, &off) || sp < 2) { ok = 0; goto done; }
                (void)align;
                WasmVal v = stack[--sp];
                uint64_t addr = (uint64_t)stack[--sp].u32 + (uint64_t)off;
                size_t sz = (op == 0x37 || op == 0x39) ? 8U :
                            (op == 0x36 || op == 0x38 || op == 0x3E) ? 4U :
                            (op == 0x3B || op == 0x3D) ? 2U : 1U;
                if (!mem_bounds_ok(inst, addr, sz)) {
                    wasm_set_err("wasm trap: out of bounds memory store");
                    ok = 0;
                    goto done;
                }
                uint8_t *mp = inst->mem + (size_t)addr;
                if (op == 0x36) memcpy(mp, &v.u32, 4);
                else if (op == 0x37) memcpy(mp, &v.u64, 8);
                else if (op == 0x38) memcpy(mp, &v.f32, 4);
                else if (op == 0x39) memcpy(mp, &v.f64, 8);
                else if (op == 0x3A) mp[0] = (uint8_t)v.u32;
                else if (op == 0x3B) { uint16_t t = (uint16_t)v.u32; memcpy(mp, &t, 2); }
                else if (op == 0x3C) mp[0] = (uint8_t)v.u64;
                else if (op == 0x3D) { uint16_t t = (uint16_t)v.u64; memcpy(mp, &t, 2); }
                else if (op == 0x3E) { uint32_t t = (uint32_t)v.u64; memcpy(mp, &t, 4); }
                break;
            }
            case 0x3F: { /* memory.size */
                uint32_t m = 0;
                if (!rd_u32_leb(&r, &m) || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++].u32 = (uint32_t)inst->mem_pages;
                break;
            }
            case 0x40: { /* memory.grow */
                uint32_t m = 0;
                if (!rd_u32_leb(&r, &m) || sp == 0) { ok = 0; goto done; }
                int32_t prev = (int32_t)mem_grow(inst, stack[sp - 1].u32);
                stack[sp - 1].i32 = prev;
                break;
            }
            /* Constants */
            case 0x41: {
                int32_t v = 0;
                if (!rd_s32_leb(&r, &v) || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++].i32 = v;
                break;
            }
            case 0x42: {
                int64_t v = 0;
                if (!rd_s64_leb(&r, &v) || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++].i64 = v;
                break;
            }
            case 0x43: {
                float v = 0.0f;
                if (!rd_f32_le(&r, &v) || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++].f32 = v;
                break;
            }
            case 0x44: {
                double v = 0.0;
                if (!rd_f64_le(&r, &v) || sp >= WASM_MAX_STACK) { ok = 0; goto done; }
                stack[sp++].f64 = v;
                break;
            }
            /* i32 comparisons */
            case 0x45: stack[sp - 1].i32 = (stack[sp - 1].u32 == 0); break;
            case 0x46: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 == b); break; }
            case 0x47: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 != b); break; }
            case 0x48: { int32_t b = stack[--sp].i32; stack[sp - 1].i32 = (stack[sp - 1].i32 < b); break; }
            case 0x49: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 < b); break; }
            case 0x4A: { int32_t b = stack[--sp].i32; stack[sp - 1].i32 = (stack[sp - 1].i32 > b); break; }
            case 0x4B: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 > b); break; }
            case 0x4C: { int32_t b = stack[--sp].i32; stack[sp - 1].i32 = (stack[sp - 1].i32 <= b); break; }
            case 0x4D: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 <= b); break; }
            case 0x4E: { int32_t b = stack[--sp].i32; stack[sp - 1].i32 = (stack[sp - 1].i32 >= b); break; }
            case 0x4F: { uint32_t b = stack[--sp].u32; stack[sp - 1].i32 = (stack[sp - 1].u32 >= b); break; }
            /* i64 comparisons */
            case 0x50: stack[sp - 1].i32 = (stack[sp - 1].u64 == 0); break;
            case 0x51: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 == b); break; }
            case 0x52: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 != b); break; }
            case 0x53: { int64_t b = stack[--sp].i64; stack[sp - 1].i32 = (stack[sp - 1].i64 < b); break; }
            case 0x54: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 < b); break; }
            case 0x55: { int64_t b = stack[--sp].i64; stack[sp - 1].i32 = (stack[sp - 1].i64 > b); break; }
            case 0x56: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 > b); break; }
            case 0x57: { int64_t b = stack[--sp].i64; stack[sp - 1].i32 = (stack[sp - 1].i64 <= b); break; }
            case 0x58: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 <= b); break; }
            case 0x59: { int64_t b = stack[--sp].i64; stack[sp - 1].i32 = (stack[sp - 1].i64 >= b); break; }
            case 0x5A: { uint64_t b = stack[--sp].u64; stack[sp - 1].i32 = (stack[sp - 1].u64 >= b); break; }
            /* f32/f64 comparisons */
            case 0x5B: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 == b); break; }
            case 0x5C: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 != b); break; }
            case 0x5D: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 < b); break; }
            case 0x5E: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 > b); break; }
            case 0x5F: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 <= b); break; }
            case 0x60: { float b = stack[--sp].f32; stack[sp - 1].i32 = (stack[sp - 1].f32 >= b); break; }
            case 0x61: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 == b); break; }
            case 0x62: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 != b); break; }
            case 0x63: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 < b); break; }
            case 0x64: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 > b); break; }
            case 0x65: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 <= b); break; }
            case 0x66: { double b = stack[--sp].f64; stack[sp - 1].i32 = (stack[sp - 1].f64 >= b); break; }
            /* i32 arithmetic & bitwise */
            case 0x6A: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 += b; break; }
            case 0x6B: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 -= b; break; }
            case 0x6C: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 *= b; break; }
            case 0x6D: { int32_t b = stack[--sp].i32; if (b == 0) { wasm_set_err("wasm trap: div by zero"); ok = 0; goto done; } stack[sp - 1].i32 = (stack[sp - 1].i32 == INT32_MIN && b == -1) ? INT32_MIN : stack[sp - 1].i32 / b; break; }
            case 0x6E: { uint32_t b = stack[--sp].u32; if (b == 0) { wasm_set_err("wasm trap: div by zero"); ok = 0; goto done; } stack[sp - 1].u32 /= b; break; }
            case 0x6F: { int32_t b = stack[--sp].i32; if (b == 0) { wasm_set_err("wasm trap: rem by zero"); ok = 0; goto done; } stack[sp - 1].i32 = (stack[sp - 1].i32 == INT32_MIN && b == -1) ? 0 : stack[sp - 1].i32 % b; break; }
            case 0x70: { uint32_t b = stack[--sp].u32; if (b == 0) { wasm_set_err("wasm trap: rem by zero"); ok = 0; goto done; } stack[sp - 1].u32 %= b; break; }
            case 0x71: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 &= b; break; }
            case 0x72: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 |= b; break; }
            case 0x73: { uint32_t b = stack[--sp].u32; stack[sp - 1].u32 ^= b; break; }
            case 0x74: { uint32_t b = stack[--sp].u32 & 31U; stack[sp - 1].u32 <<= b; break; }
            case 0x75: { uint32_t b = stack[--sp].u32 & 31U; stack[sp - 1].i32 >>= b; break; }
            case 0x76: { uint32_t b = stack[--sp].u32 & 31U; stack[sp - 1].u32 >>= b; break; }
            case 0x77: { uint32_t b = stack[--sp].u32 & 31U; uint32_t a = stack[sp - 1].u32; stack[sp - 1].u32 = b ? ((a << b) | (a >> (32U - b))) : a; break; }
            case 0x78: { uint32_t b = stack[--sp].u32 & 31U; uint32_t a = stack[sp - 1].u32; stack[sp - 1].u32 = b ? ((a >> b) | (a << (32U - b))) : a; break; }
            /* i64 arithmetic & bitwise */
            case 0x7C: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 += b; break; }
            case 0x7D: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 -= b; break; }
            case 0x7E: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 *= b; break; }
            case 0x7F: { int64_t b = stack[--sp].i64; if (b == 0) { wasm_set_err("wasm trap: div by zero"); ok = 0; goto done; } stack[sp - 1].i64 = (stack[sp - 1].i64 == INT64_MIN && b == -1) ? INT64_MIN : stack[sp - 1].i64 / b; break; }
            case 0x80: { uint64_t b = stack[--sp].u64; if (b == 0) { wasm_set_err("wasm trap: div by zero"); ok = 0; goto done; } stack[sp - 1].u64 /= b; break; }
            case 0x81: { int64_t b = stack[--sp].i64; if (b == 0) { wasm_set_err("wasm trap: rem by zero"); ok = 0; goto done; } stack[sp - 1].i64 = (stack[sp - 1].i64 == INT64_MIN && b == -1) ? 0 : stack[sp - 1].i64 % b; break; }
            case 0x82: { uint64_t b = stack[--sp].u64; if (b == 0) { wasm_set_err("wasm trap: rem by zero"); ok = 0; goto done; } stack[sp - 1].u64 %= b; break; }
            case 0x83: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 &= b; break; }
            case 0x84: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 |= b; break; }
            case 0x85: { uint64_t b = stack[--sp].u64; stack[sp - 1].u64 ^= b; break; }
            case 0x86: { uint32_t b = (uint32_t)(stack[--sp].u64 & 63ULL); stack[sp - 1].u64 <<= b; break; }
            case 0x87: { uint32_t b = (uint32_t)(stack[--sp].u64 & 63ULL); stack[sp - 1].i64 >>= b; break; }
            case 0x88: { uint32_t b = (uint32_t)(stack[--sp].u64 & 63ULL); stack[sp - 1].u64 >>= b; break; }
            case 0x89: { uint32_t b = (uint32_t)(stack[--sp].u64 & 63ULL); uint64_t a = stack[sp - 1].u64; stack[sp - 1].u64 = b ? ((a << b) | (a >> (64U - b))) : a; break; }
            case 0x8A: { uint32_t b = (uint32_t)(stack[--sp].u64 & 63ULL); uint64_t a = stack[sp - 1].u64; stack[sp - 1].u64 = b ? ((a >> b) | (a << (64U - b))) : a; break; }
            /* f32 arithmetic */
            case 0x8B: stack[sp - 1].f32 = fabsf(stack[sp - 1].f32); break;
            case 0x8C: stack[sp - 1].f32 = -stack[sp - 1].f32; break;
            case 0x8D: stack[sp - 1].f32 = ceilf(stack[sp - 1].f32); break;
            case 0x8E: stack[sp - 1].f32 = floorf(stack[sp - 1].f32); break;
            case 0x8F: stack[sp - 1].f32 = truncf(stack[sp - 1].f32); break;
            case 0x91: stack[sp - 1].f32 = sqrtf(stack[sp - 1].f32); break;
            case 0x92: { float b = stack[--sp].f32; stack[sp - 1].f32 += b; break; }
            case 0x93: { float b = stack[--sp].f32; stack[sp - 1].f32 -= b; break; }
            case 0x94: { float b = stack[--sp].f32; stack[sp - 1].f32 *= b; break; }
            case 0x95: { float b = stack[--sp].f32; stack[sp - 1].f32 /= b; break; }
            /* f64 arithmetic */
            case 0x99: stack[sp - 1].f64 = fabs(stack[sp - 1].f64); break;
            case 0x9A: stack[sp - 1].f64 = -stack[sp - 1].f64; break;
            case 0x9B: stack[sp - 1].f64 = ceil(stack[sp - 1].f64); break;
            case 0x9C: stack[sp - 1].f64 = floor(stack[sp - 1].f64); break;
            case 0x9D: stack[sp - 1].f64 = trunc(stack[sp - 1].f64); break;
            case 0x9F: stack[sp - 1].f64 = sqrt(stack[sp - 1].f64); break;
            case 0xA0: { double b = stack[--sp].f64; stack[sp - 1].f64 += b; break; }
            case 0xA1: { double b = stack[--sp].f64; stack[sp - 1].f64 -= b; break; }
            case 0xA2: { double b = stack[--sp].f64; stack[sp - 1].f64 *= b; break; }
            case 0xA3: { double b = stack[--sp].f64; stack[sp - 1].f64 /= b; break; }
            /* Conversions */
            case 0xA7: stack[sp - 1].u32 = (uint32_t)stack[sp - 1].u64; break; /* i32.wrap_i64 */
            case 0xAA: stack[sp - 1].i32 = (int32_t)stack[sp - 1].f64; break;  /* i32.trunc_f64_s */
            case 0xAB: stack[sp - 1].u32 = (uint32_t)stack[sp - 1].f64; break; /* i32.trunc_f64_u */
            case 0xAC: stack[sp - 1].i64 = (int64_t)stack[sp - 1].i32; break;  /* i64.extend_i32_s */
            case 0xAD: stack[sp - 1].u64 = (uint64_t)stack[sp - 1].u32; break; /* i64.extend_i32_u */
            case 0xB0: stack[sp - 1].i64 = (int64_t)stack[sp - 1].f64; break;  /* i64.trunc_f64_s */
            case 0xB1: stack[sp - 1].u64 = (uint64_t)stack[sp - 1].f64; break; /* i64.trunc_f64_u */
            case 0xB6: stack[sp - 1].f32 = (float)stack[sp - 1].f64; break;    /* f32.demote_f64 */
            case 0xB7: stack[sp - 1].f64 = (double)stack[sp - 1].i32; break;   /* f64.convert_i32_s */
            case 0xB8: stack[sp - 1].f64 = (double)stack[sp - 1].u32; break;   /* f64.convert_i32_u */
            case 0xB9: stack[sp - 1].f64 = (double)stack[sp - 1].i64; break;   /* f64.convert_i64_s */
            case 0xBA: stack[sp - 1].f64 = (double)stack[sp - 1].u64; break;   /* f64.convert_i64_u */
            case 0xBB: stack[sp - 1].f64 = (double)stack[sp - 1].f32; break;   /* f64.promote_f32 */
            default:
                wasm_set_err("wasm unsupported opcode 0x%02x", op);
                ok = 0;
                goto done;
        }
    }

done:
    if (ok && ft->nresults > 0) {
        if (sp == 0) {
            wasm_set_err("wasm missing return value");
            ok = 0;
        } else {
            if (res_out) *res_out = stack[sp - 1];
            if (has_res_out) *has_res_out = 1;
        }
    } else if (has_res_out) {
        *has_res_out = 0;
    }
    free(locals);
    free(stack);
    free(ctrl);
    return ok;
}

/* ---- Module loader ---- */
void eris_wasm_free_instance_c(void *ptr) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst) return;
    if (inst->types) {
        for (uint32_t i = 0; i < inst->ntypes; i++) {
            free(inst->types[i].params);
            free(inst->types[i].results);
        }
        free(inst->types);
    }
    free(inst->func_type_idxs);
    if (inst->bodies) {
        for (uint32_t i = 0; i < inst->nbodies; i++) free(inst->bodies[i].local_types);
        free(inst->bodies);
    }
    free(inst->globals);
    if (inst->exports) {
        for (uint32_t i = 0; i < inst->nexports; i++) free(inst->exports[i].name);
        free(inst->exports);
    }
    free(inst->mem);
    free(inst->raw);
    free(inst);
}

void *eris_wasm_load_bytes_c(const uint8_t *bytes, int64_t len) {
    g_wasm_err[0] = '\0';
    if (!bytes || len < 8) {
        wasm_set_err("wasm binary too short");
        return NULL;
    }
    if (bytes[0] != 0x00 || bytes[1] != 0x61 || bytes[2] != 0x73 || bytes[3] != 0x6D ||
        bytes[4] != 0x01 || bytes[5] != 0x00 || bytes[6] != 0x00 || bytes[7] != 0x00) {
        wasm_set_err("invalid wasm magic or version");
        return NULL;
    }

    WasmInstance *inst = (WasmInstance *)calloc(1, sizeof(WasmInstance));
    if (!inst) { wasm_set_err("out of memory"); return NULL; }
    inst->raw = (uint8_t *)malloc((size_t)len);
    if (!inst->raw) { free(inst); wasm_set_err("out of memory"); return NULL; }
    memcpy(inst->raw, bytes, (size_t)len);
    inst->raw_len = (size_t)len;

    Reader top;
    top.p = inst->raw;
    top.len = inst->raw_len;
    top.pos = 8;

    while (top.pos < top.len) {
        uint8_t sec_id = 0;
        uint32_t sec_size = 0;
        const uint8_t *sec_data = NULL;
        if (!rd_u8(&top, &sec_id) || !rd_u32_leb(&top, &sec_size) || !rd_bytes(&top, sec_size, &sec_data)) {
            wasm_set_err("truncated wasm section");
            goto fail;
        }
        Reader sr = { sec_data, sec_size, 0 };
        if (sec_id == 1) { /* Type */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            inst->types = (WasmFuncType *)calloc(cnt ? cnt : 1U, sizeof(WasmFuncType));
            if (!inst->types) goto fail;
            inst->ntypes = cnt;
            for (uint32_t i = 0; i < cnt; i++) {
                uint8_t form = 0;
                if (!rd_u8(&sr, &form) || form != 0x60) {
                    wasm_set_err("invalid wasm func type form");
                    goto fail;
                }
                uint32_t np = 0;
                if (!rd_u32_leb(&sr, &np)) goto fail;
                inst->types[i].nparams = np;
                if (np > 0) {
                    inst->types[i].params = (uint8_t *)malloc(np);
                    if (!inst->types[i].params) goto fail;
                    for (uint32_t j = 0; j < np; j++) {
                        if (!rd_u8(&sr, &inst->types[i].params[j])) goto fail;
                    }
                }
                uint32_t nr = 0;
                if (!rd_u32_leb(&sr, &nr)) goto fail;
                inst->types[i].nresults = nr;
                if (nr > 0) {
                    inst->types[i].results = (uint8_t *)malloc(nr);
                    if (!inst->types[i].results) goto fail;
                    for (uint32_t j = 0; j < nr; j++) {
                        if (!rd_u8(&sr, &inst->types[i].results[j])) goto fail;
                    }
                }
            }
        } else if (sec_id == 2) { /* Import — unsupported in MVP standalone interpreter */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            if (cnt > 0) {
                wasm_set_err("wasm imports are not supported by host interpreter yet");
                goto fail;
            }
        } else if (sec_id == 3) { /* Function */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            inst->func_type_idxs = (uint32_t *)calloc(cnt ? cnt : 1U, sizeof(uint32_t));
            if (!inst->func_type_idxs) goto fail;
            inst->nfuncs = cnt;
            for (uint32_t i = 0; i < cnt; i++) {
                if (!rd_u32_leb(&sr, &inst->func_type_idxs[i])) goto fail;
            }
        } else if (sec_id == 5) { /* Memory */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            if (cnt > 0) {
                uint8_t flags = 0;
                uint32_t init_p = 0, max_p = 0;
                if (!rd_u8(&sr, &flags) || !rd_u32_leb(&sr, &init_p)) goto fail;
                if (flags & 1U) {
                    if (!rd_u32_leb(&sr, &max_p)) goto fail;
                    inst->has_mem_max = 1;
                    inst->mem_max_pages = max_p;
                }
                if (init_p > WASM_MAX_PAGES) {
                    wasm_set_err("wasm initial memory exceeds safety cap");
                    goto fail;
                }
                if (init_p > 0) {
                    inst->mem = (uint8_t *)calloc((size_t)init_p, (size_t)WASM_PAGE_BYTES);
                    if (!inst->mem) goto fail;
                    inst->mem_pages = init_p;
                }
            }
        } else if (sec_id == 6) { /* Global */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            inst->globals = (WasmGlobal *)calloc(cnt ? cnt : 1U, sizeof(WasmGlobal));
            if (!inst->globals) goto fail;
            inst->nglobals = cnt;
            for (uint32_t i = 0; i < cnt; i++) {
                if (!rd_u8(&sr, &inst->globals[i].type) || !rd_u8(&sr, &inst->globals[i].mut_flag)) goto fail;
                if (!eval_init_expr(inst, &sr, &inst->globals[i].val)) goto fail;
            }
        } else if (sec_id == 7) { /* Export */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            inst->exports = (WasmExport *)calloc(cnt ? cnt : 1U, sizeof(WasmExport));
            if (!inst->exports) goto fail;
            inst->nexports = cnt;
            for (uint32_t i = 0; i < cnt; i++) {
                if (!rd_name(&sr, &inst->exports[i].name) ||
                    !rd_u8(&sr, &inst->exports[i].kind) ||
                    !rd_u32_leb(&sr, &inst->exports[i].index)) goto fail;
            }
        } else if (sec_id == 8) { /* Start */
            if (!rd_u32_leb(&sr, &inst->start_func)) goto fail;
            inst->has_start = 1;
        } else if (sec_id == 10) { /* Code */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt) || cnt != inst->nfuncs) {
                wasm_set_err("wasm code count mismatch");
                goto fail;
            }
            inst->bodies = (WasmFuncBody *)calloc(cnt ? cnt : 1U, sizeof(WasmFuncBody));
            if (!inst->bodies) goto fail;
            inst->nbodies = cnt;
            for (uint32_t i = 0; i < cnt; i++) {
                uint32_t bsz = 0;
                const uint8_t *bdata = NULL;
                if (!rd_u32_leb(&sr, &bsz) || !rd_bytes(&sr, bsz, &bdata)) goto fail;
                Reader br = { bdata, bsz, 0 };
                uint32_t t_idx = inst->func_type_idxs[i];
                if (t_idx >= inst->ntypes) goto fail;
                uint32_t np = inst->types[t_idx].nparams;
                uint32_t ngrp = 0;
                if (!rd_u32_leb(&br, &ngrp)) goto fail;
                uint32_t extra = 0;
                size_t grp_start = br.pos;
                for (uint32_t g = 0; g < ngrp; g++) {
                    uint32_t gc = 0;
                    uint8_t gt = 0;
                    if (!rd_u32_leb(&br, &gc) || !rd_u8(&br, &gt)) goto fail;
                    if (gc > UINT32_MAX - extra) goto fail;
                    extra += gc;
                }
                size_t code_start = br.pos;
                uint32_t total_l = np + extra;
                inst->bodies[i].type_idx = t_idx;
                inst->bodies[i].nparams = np;
                inst->bodies[i].total_locals = total_l;
                if (total_l > 0) {
                    inst->bodies[i].local_types = (uint8_t *)malloc(total_l);
                    if (!inst->bodies[i].local_types) goto fail;
                    for (uint32_t p = 0; p < np; p++) inst->bodies[i].local_types[p] = inst->types[t_idx].params[p];
                    Reader gr = { bdata, bsz, grp_start };
                    uint32_t off_l = np;
                    for (uint32_t g = 0; g < ngrp; g++) {
                        uint32_t gc = 0; uint8_t gt = 0;
                        (void)rd_u32_leb(&gr, &gc);
                        (void)rd_u8(&gr, &gt);
                        for (uint32_t k = 0; k < gc; k++) inst->bodies[i].local_types[off_l++] = gt;
                    }
                }
                inst->bodies[i].code = bdata + code_start;
                inst->bodies[i].code_len = bsz - code_start;
            }
        } else if (sec_id == 11) { /* Data */
            uint32_t cnt = 0;
            if (!rd_u32_leb(&sr, &cnt)) goto fail;
            for (uint32_t i = 0; i < cnt; i++) {
                uint32_t mode = 0;
                if (!rd_u32_leb(&sr, &mode)) goto fail;
                if (mode != 0) {
                    wasm_set_err("only active memory-0 data segments are supported");
                    goto fail;
                }
                WasmVal offv; offv.u64 = 0;
                if (!eval_init_expr(inst, &sr, &offv)) goto fail;
                uint32_t dlen = 0;
                const uint8_t *dptr = NULL;
                if (!rd_u32_leb(&sr, &dlen) || !rd_bytes(&sr, dlen, &dptr)) goto fail;
                if (!mem_bounds_ok(inst, (uint64_t)offv.u32, dlen)) {
                    wasm_set_err("wasm data segment out of memory bounds");
                    goto fail;
                }
                if (dlen > 0) memcpy(inst->mem + offv.u32, dptr, dlen);
            }
        }
        /* Other sections (custom, table, element, etc.) are skipped gracefully. */
    }

    if (inst->has_start) {
        if (!exec_func(inst, inst->start_func, NULL, 0, NULL, NULL, 0)) goto fail;
    }
    return inst;

fail:
    if (g_wasm_err[0] == '\0') wasm_set_err("failed to parse wasm module");
    eris_wasm_free_instance_c(inst);
    return NULL;
}

static FILE *wasm_fopen_utf8(const char *path, const char *mode) {
#ifdef _WIN32
    int pn = MultiByteToWideChar(CP_UTF8, 0, path, -1, NULL, 0);
    int mn = MultiByteToWideChar(CP_UTF8, 0, mode, -1, NULL, 0);
    if (pn <= 0 || mn <= 0) return NULL;
    wchar_t *wp = (wchar_t *)malloc((size_t)pn * sizeof(wchar_t));
    wchar_t *wm = (wchar_t *)malloc((size_t)mn * sizeof(wchar_t));
    if (!wp || !wm) { free(wp); free(wm); return NULL; }
    MultiByteToWideChar(CP_UTF8, 0, path, -1, wp, pn);
    MultiByteToWideChar(CP_UTF8, 0, mode, -1, wm, mn);
    FILE *f = _wfopen(wp, wm);
    free(wp);
    free(wm);
    return f;
#else
    return fopen(path, mode);
#endif
}

void *eris_wasm_load_file_c(const char *path) {
    g_wasm_err[0] = '\0';
    if (!path) { wasm_set_err("null wasm path"); return NULL; }
    FILE *f = wasm_fopen_utf8(path, "rb");
    if (!f) { wasm_set_err("failed to open wasm file: %s", path); return NULL; }
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) { fclose(f); wasm_set_err("out of memory"); return NULL; }
    for (;;) {
        if (n + 2048 > cap) {
            size_t ncap = cap * 2;
            uint8_t *nb = (uint8_t *)realloc(buf, ncap);
            if (!nb) { free(buf); fclose(f); wasm_set_err("out of memory"); return NULL; }
            buf = nb;
            cap = ncap;
        }
        size_t r = fread(buf + n, 1, cap - n, f);
        n += r;
        if (r == 0) break;
    }
    fclose(f);
    void *inst = eris_wasm_load_bytes_c(buf, (int64_t)n);
    free(buf);
    return inst;
}

static int find_export_func(const WasmInstance *inst, const char *name, uint32_t *idx_out) {
    for (uint32_t i = 0; i < inst->nexports; i++) {
        if (inst->exports[i].kind == 0 && strcmp(inst->exports[i].name, name) == 0) {
            *idx_out = inst->exports[i].index;
            return 1;
        }
    }
    return 0;
}

int64_t eris_wasm_call_i64_c(void *ptr, const char *name, const int64_t *args, int32_t argc, int32_t *ok_out) {
    if (ok_out) *ok_out = 0;
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst || !name) { wasm_set_err("invalid wasm instance or export name"); return 0; }
    uint32_t fidx = 0;
    if (!find_export_func(inst, name, &fidx)) {
        wasm_set_err("wasm export not found: %s", name);
        return 0;
    }
    const WasmFuncType *ft = &inst->types[inst->bodies[fidx].type_idx];
    if (argc < 0 || (uint32_t)argc != ft->nparams) {
        wasm_set_err("wasm arg count mismatch for %s", name);
        return 0;
    }
    WasmVal wargs[32];
    if (argc > 32) { wasm_set_err("too many wasm arguments"); return 0; }
    for (int32_t i = 0; i < argc; i++) {
        if (ft->params[i] == WT_I32) wargs[i].i32 = (int32_t)args[i];
        else wargs[i].i64 = args[i];
    }
    WasmVal res; res.u64 = 0;
    int has_res = 0;
    if (!exec_func(inst, fidx, wargs, (uint32_t)argc, &res, &has_res, 0)) return 0;
    if (ok_out) *ok_out = 1;
    if (!has_res) return 0;
    return (ft->results[0] == WT_I32) ? (int64_t)res.i32 : res.i64;
}

double eris_wasm_call_f64_c(void *ptr, const char *name, const double *args, int32_t argc, int32_t *ok_out) {
    if (ok_out) *ok_out = 0;
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst || !name) { wasm_set_err("invalid wasm instance or export name"); return 0.0; }
    uint32_t fidx = 0;
    if (!find_export_func(inst, name, &fidx)) {
        wasm_set_err("wasm export not found: %s", name);
        return 0.0;
    }
    const WasmFuncType *ft = &inst->types[inst->bodies[fidx].type_idx];
    if (argc < 0 || (uint32_t)argc != ft->nparams) {
        wasm_set_err("wasm arg count mismatch for %s", name);
        return 0.0;
    }
    WasmVal wargs[32];
    if (argc > 32) { wasm_set_err("too many wasm arguments"); return 0.0; }
    for (int32_t i = 0; i < argc; i++) {
        if (ft->params[i] == WT_F32) wargs[i].f32 = (float)args[i];
        else if (ft->params[i] == WT_I32) wargs[i].i32 = (int32_t)args[i];
        else if (ft->params[i] == WT_I64) wargs[i].i64 = (int64_t)args[i];
        else wargs[i].f64 = args[i];
    }
    WasmVal res; res.u64 = 0;
    int has_res = 0;
    if (!exec_func(inst, fidx, wargs, (uint32_t)argc, &res, &has_res, 0)) return 0.0;
    if (ok_out) *ok_out = 1;
    if (!has_res) return 0.0;
    if (ft->results[0] == WT_F32) return (double)res.f32;
    if (ft->results[0] == WT_I32) return (double)res.i32;
    if (ft->results[0] == WT_I64) return (double)res.i64;
    return res.f64;
}

int64_t eris_wasm_mem_size_c(void *ptr) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst) return 0;
    return (int64_t)((uint64_t)inst->mem_pages * WASM_PAGE_BYTES);
}

int32_t eris_wasm_mem_read_c(void *ptr, int64_t offset, uint8_t *out, int64_t len) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst || !out || offset < 0 || len < 0) return -1;
    if (!mem_bounds_ok(inst, (uint64_t)offset, (size_t)len)) return -1;
    if (len > 0) memcpy(out, inst->mem + (size_t)offset, (size_t)len);
    return 0;
}

int32_t eris_wasm_mem_write_c(void *ptr, int64_t offset, const uint8_t *data, int64_t len) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst || !data || offset < 0 || len < 0) return -1;
    if (!mem_bounds_ok(inst, (uint64_t)offset, (size_t)len)) return -1;
    if (len > 0) memcpy(inst->mem + (size_t)offset, data, (size_t)len);
    return 0;
}

void eris_wasm_set_fuel_c(void *ptr, int64_t fuel) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst) return;
    if (fuel < 0) {
        inst->fuel_enabled = 0;
        inst->fuel_remaining = 0;
    } else {
        inst->fuel_enabled = 1;
        inst->fuel_remaining = (uint64_t)fuel;
    }
}

int64_t eris_wasm_remaining_fuel_c(void *ptr) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst || !inst->fuel_enabled) return -1;
    if (inst->fuel_remaining > (uint64_t)INT64_MAX) return INT64_MAX;
    return (int64_t)inst->fuel_remaining;
}

void eris_wasm_set_max_pages_c(void *ptr, int64_t max_pages) {
    WasmInstance *inst = (WasmInstance *)ptr;
    if (!inst) return;
    if (max_pages <= 0) {
        inst->custom_max_pages = 0;
    } else if ((uint64_t)max_pages > WASM_MAX_PAGES) {
        inst->custom_max_pages = WASM_MAX_PAGES;
    } else {
        inst->custom_max_pages = (size_t)max_pages;
    }
}
