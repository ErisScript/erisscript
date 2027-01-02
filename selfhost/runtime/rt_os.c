/* Portable OS shim for selfhost/runtime/std_glue.ers (POSIX + Win32). */
#include <errno.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include "rt_os.h"
#include "sync_shim.h"

extern void *eris_str_new(const uint8_t *ptr, int64_t len);
extern void *eris_array_new(int64_t esize, int64_t ekind);
extern void eris_array_push(void *arr, const void *elem_ptr);
extern char *eris_string_to_cstr(const uint8_t *ptr, int64_t len);
extern void eris_free_cstr(char *p);
extern void eris_release(void *obj);
extern int32_t eris_process_argc_raw(void);
extern const char *eris_process_argv_raw(int32_t i);

#define EK_U8     6
#define EK_I64    4
#define EK_STRING 15
#define STR_LEN   48
#define STR_BYTES 64

#if defined(_WIN32) && defined(_MSC_VER)
#define ERIS_TLS __declspec(thread)
#else
#define ERIS_TLS _Thread_local
#endif

static void *rt_grow_buf(void *buf, size_t *cap_io, size_t needed) {
    size_t cap = *cap_io;
    if (needed <= cap) return buf;
    size_t ncap = cap == 0 ? 128 : cap;
    while (ncap < needed) {
        if (ncap > SIZE_MAX / 2) {
            ncap = needed;
            break;
        }
        ncap *= 2;
    }
    void *nb = realloc(buf, ncap);
    if (!nb) {
        free(buf);
        *cap_io = 0;
        return NULL;
    }
    *cap_io = ncap;
    return nb;
}

static void *obj_arr_data(void *arr) {
    void *p = NULL;
    if (arr) memcpy(&p, (const uint8_t *)arr + 80, sizeof(p));
    return p;
}

static int64_t obj_arr_len(void *arr) {
    if (!arr) return 0;
    return *(const int64_t *)((const uint8_t *)arr + 48);
}

static char *obj_to_cstr(void *str_obj) {
    if (!str_obj) return eris_string_to_cstr(NULL, 0);
    int64_t len = *(const int64_t *)((const uint8_t *)str_obj + STR_LEN);
    return eris_string_to_cstr((const uint8_t *)str_obj + STR_BYTES, len);
}

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <direct.h>
#include <io.h>
#include <process.h>
#include <fcntl.h>

static wchar_t *utf8_to_wide(const char *s, int slen) {
    if (!s) return NULL;
    if (slen == 0) {
        wchar_t *w = (wchar_t *)malloc(sizeof(wchar_t));
        if (w) w[0] = L'\0';
        return w;
    }
    int need = MultiByteToWideChar(CP_UTF8, 0, s, slen, NULL, 0);
    if (need <= 0) return NULL;
    wchar_t *w = (wchar_t *)malloc(((size_t)need + 1) * sizeof(wchar_t));
    if (!w) return NULL;
    int got = MultiByteToWideChar(CP_UTF8, 0, s, slen, w, need);
    if (got <= 0) { free(w); return NULL; }
    w[got] = L'\0';
    return w;
}

static wchar_t *obj_to_wide(void *str_obj) {
    if (!str_obj) return utf8_to_wide("", 0);
    int64_t len = *(const int64_t *)((const uint8_t *)str_obj + STR_LEN);
    const char *p = (const char *)str_obj + STR_BYTES;
    return utf8_to_wide(p, (int)len);
}

static char *wide_to_utf8(const wchar_t *w, int wlen, size_t *out_len) {
    if (out_len) *out_len = 0;
    if (!w) return NULL;
    if (wlen == 0) {
        char *s = (char *)malloc(1);
        if (s) s[0] = '\0';
        return s;
    }
    int need = WideCharToMultiByte(CP_UTF8, 0, w, wlen, NULL, 0, NULL, NULL);
    if (need <= 0) return NULL;
    char *s = (char *)malloc((size_t)need + 1);
    if (!s) return NULL;
    int got = WideCharToMultiByte(CP_UTF8, 0, w, wlen, s, need, NULL, NULL);
    if (got <= 0) { free(s); return NULL; }
    s[got] = '\0';
    if (out_len) *out_len = (size_t)got;
    return s;
}

static void *wide_to_obj(const wchar_t *w, int wlen) {
    size_t ulen = 0;
    char *u = wide_to_utf8(w, wlen, &ulen);
    if (!u) return eris_str_new(NULL, 0);
    void *obj = eris_str_new((const uint8_t *)u, (int64_t)ulen);
    free(u);
    return obj;
}

static int win_append_wchar(wchar_t **buf, size_t *len, size_t *cap, wchar_t ch) {
    if (*len + 2 > *cap) {
        size_t ncap = *cap;
        wchar_t *nb = (wchar_t *)rt_grow_buf(*buf, &ncap, (*len + 2) * sizeof(wchar_t));
        if (!nb) { *buf = NULL; *cap = 0; return 0; }
        *buf = nb;
        *cap = ncap / sizeof(wchar_t);
    }
    (*buf)[(*len)++] = ch;
    return 1;
}

/* Windows CRT-compatible command-line argument quoting. */
static int win_append_quoted_arg(wchar_t **buf, size_t *len, size_t *cap, const wchar_t *arg) {
    if (!win_append_wchar(buf, len, cap, L'"')) return 0;
    size_t bs = 0;
    for (const wchar_t *p = arg; p && *p; p++) {
        if (*p == L'\\') {
            bs++;
        } else if (*p == L'"') {
            for (size_t k = 0; k < bs * 2 + 1; k++) {
                if (!win_append_wchar(buf, len, cap, L'\\')) return 0;
            }
            bs = 0;
            if (!win_append_wchar(buf, len, cap, L'"')) return 0;
        } else {
            for (size_t k = 0; k < bs; k++) {
                if (!win_append_wchar(buf, len, cap, L'\\')) return 0;
            }
            bs = 0;
            if (!win_append_wchar(buf, len, cap, *p)) return 0;
        }
    }
    for (size_t k = 0; k < bs * 2; k++) {
        if (!win_append_wchar(buf, len, cap, L'\\')) return 0;
    }
    return win_append_wchar(buf, len, cap, L'"');
}

static int win_env_key_eq(const wchar_t *a, size_t alen, const wchar_t *b, size_t blen) {
    if (alen != blen) return 0;
    return _wcsnicmp(a, b, alen) == 0;
}

/* Build a merged UTF-16 environment block (double-NUL terminated) from current env + env_arr. */
static wchar_t *win_build_env_block(void *env_arr) {
    if (!env_arr) return NULL;
    int64_t elen = obj_arr_len(env_arr);
    if (elen <= 0) return NULL;
    void *const *edata = (void *const *)obj_arr_data(env_arr);

    wchar_t **overrides = (wchar_t **)calloc((size_t)elen, sizeof(wchar_t *));
    if (!overrides) return NULL;
    size_t *ov_klen = (size_t *)calloc((size_t)elen, sizeof(size_t));
    if (!ov_klen) { free(overrides); return NULL; }
    for (int64_t i = 0; i < elen; i++) {
        wchar_t *kv = obj_to_wide(edata[i]);
        overrides[i] = kv;
        if (kv) {
            const wchar_t *eq = wcschr(kv, L'=');
            ov_klen[i] = eq ? (size_t)(eq - kv) : 0;
        }
    }

    size_t cap_bytes = 4096;
    wchar_t *block = (wchar_t *)malloc(cap_bytes);
    size_t cap_w = block ? (cap_bytes / sizeof(wchar_t)) : 0;
    size_t len = 0;
    if (!block) goto fail;

    LPWCH cur = GetEnvironmentStringsW();
    if (cur) {
        const wchar_t *p = cur;
        while (*p) {
            size_t slen = wcslen(p);
            const wchar_t *eq = wcschr(p, L'=');
            size_t klen = eq ? (size_t)(eq - p) : 0;
            int replaced = 0;
            if (klen > 0) {
                for (int64_t i = 0; i < elen; i++) {
                    if (overrides[i] && ov_klen[i] > 0 && win_env_key_eq(p, klen, overrides[i], ov_klen[i])) {
                        replaced = 1;
                        break;
                    }
                }
            }
            if (!replaced) {
                for (size_t j = 0; j < slen + 1; j++) {
                    if (!win_append_wchar(&block, &len, &cap_w, p[j])) {
                        FreeEnvironmentStringsW(cur);
                        goto fail;
                    }
                }
            }
            p += slen + 1;
        }
        FreeEnvironmentStringsW(cur);
    }

    for (int64_t i = 0; i < elen; i++) {
        if (!overrides[i] || ov_klen[i] == 0) continue;
        size_t slen = wcslen(overrides[i]);
        for (size_t j = 0; j < slen + 1; j++) {
            if (!win_append_wchar(&block, &len, &cap_w, overrides[i][j])) goto fail;
        }
    }
    if (!win_append_wchar(&block, &len, &cap_w, L'\0')) goto fail;

    for (int64_t i = 0; i < elen; i++) free(overrides[i]);
    free(overrides);
    free(ov_klen);
    return block;

fail:
    for (int64_t i = 0; i < elen; i++) free(overrides[i]);
    free(overrides);
    free(ov_klen);
    free(block);
    return NULL;
}

void *eris_os_platform(void) { return eris_str_new((const uint8_t *)"win32", 5); }
void *eris_os_arch(void) { return eris_str_new((const uint8_t *)"x64", 3); }

int64_t eris_os_cpus(void) {
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    return si.dwNumberOfProcessors > 0 ? (int64_t)si.dwNumberOfProcessors : 1;
}

void *eris_os_getenv(void *name_obj) {
    wchar_t *k = obj_to_wide(name_obj);
    if (!k) return NULL;
    DWORD n = GetEnvironmentVariableW(k, NULL, 0);
    if (n == 0) { free(k); return NULL; }
    wchar_t *buf = (wchar_t *)malloc((size_t)n * sizeof(wchar_t));
    if (!buf) { free(k); return NULL; }
    DWORD r = GetEnvironmentVariableW(k, buf, n);
    free(k);
    void *res = r > 0 ? wide_to_obj(buf, (int)r) : NULL;
    free(buf);
    return res;
}

void *eris_os_getcwd(void) {
    DWORD n = GetCurrentDirectoryW(0, NULL);
    if (n == 0) return NULL;
    wchar_t *buf = (wchar_t *)malloc((size_t)n * sizeof(wchar_t));
    if (!buf) return NULL;
    DWORD r = GetCurrentDirectoryW(n, buf);
    void *res = r > 0 ? wide_to_obj(buf, (int)r) : NULL;
    free(buf);
    return res;
}

int32_t eris_os_pid(void) { return (int32_t)GetCurrentProcessId(); }
void eris_os_exit(int64_t code) { exit((int)code); }

uint8_t eris_os_fs_exists(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return 0;
    DWORD attr = GetFileAttributesW(p);
    free(p);
    return attr != INVALID_FILE_ATTRIBUTES ? 1 : 0;
}

int32_t eris_os_fs_mkdir(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return -1;
    int32_t rc = _wmkdir(p) == 0 ? 0 : -1;
    free(p);
    return rc;
}

int32_t eris_os_fs_mkdir_private(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return -1;
    int32_t rc = _wmkdir(p) == 0 ? 0 : -1;
    free(p);
    return rc;
}

int32_t eris_os_fs_remove(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return -1;
    int32_t rc = _wunlink(p) == 0 ? 0 : -1;
    free(p);
    return rc;
}

int32_t eris_os_fs_rmdir(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return -1;
    int32_t rc = _wrmdir(p) == 0 ? 0 : -1;
    free(p);
    return rc;
}

int32_t eris_os_fs_rename(void *src_obj, void *dst_obj) {
    wchar_t *s = obj_to_wide(src_obj);
    wchar_t *d = obj_to_wide(dst_obj);
    int32_t rc = (s && d && MoveFileExW(s, d, MOVEFILE_REPLACE_EXISTING)) ? 0 : -1;
    free(s);
    free(d);
    return rc;
}

void *eris_os_path_canonicalize(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return NULL;
    DWORD need = GetFullPathNameW(p, 0, NULL, NULL);
    if (need == 0) { free(p); return NULL; }
    wchar_t *buf = (wchar_t *)malloc((size_t)need * sizeof(wchar_t));
    if (!buf) { free(p); return NULL; }
    DWORD r = GetFullPathNameW(p, need, buf, NULL);
    free(p);
    if (r == 0 || r >= need || GetFileAttributesW(buf) == INVALID_FILE_ATTRIBUTES) {
        free(buf);
        return NULL;
    }
    void *res = wide_to_obj(buf, (int)r);
    free(buf);
    return res;
}

void *eris_os_fs_readdir(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return NULL;
    size_t plen = wcslen(p);
    wchar_t *pat = (wchar_t *)malloc((plen + 4) * sizeof(wchar_t));
    if (!pat) { free(p); return NULL; }
    swprintf(pat, plen + 4, L"%s\\*", p);
    free(p);
    WIN32_FIND_DATAW fd;
    HANDLE h = FindFirstFileW(pat, &fd);
    free(pat);
    if (h == INVALID_HANDLE_VALUE) return NULL;
    void *arr = eris_array_new(8, EK_STRING);
    do {
        if (wcscmp(fd.cFileName, L".") == 0 || wcscmp(fd.cFileName, L"..") == 0) continue;
        void *s = wide_to_obj(fd.cFileName, (int)wcslen(fd.cFileName));
        eris_array_push(arr, &s);
    } while (FindNextFileW(h, &fd));
    FindClose(h);
    return arr;
}

void *eris_os_fs_stat(void *path_obj) {
    wchar_t *p = obj_to_wide(path_obj);
    if (!p) return NULL;
    struct _stat64 st;
    int rc = _wstat64(p, &st);
    free(p);
    if (rc != 0) return NULL;
    void *arr = eris_array_new(8, EK_I64);
    int64_t is_dir = (st.st_mode & _S_IFDIR) ? 1 : 0;
    int64_t is_file = (st.st_mode & _S_IFREG) ? 1 : 0;
    int64_t size = (int64_t)st.st_size;
    int64_t mtime_ms = (int64_t)st.st_mtime * 1000LL;
    eris_array_push(arr, &is_dir);
    eris_array_push(arr, &is_file);
    eris_array_push(arr, &size);
    eris_array_push(arr, &mtime_ms);
    return arr;
}

int64_t eris_os_time_now_ms(void) {
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    ULARGE_INTEGER ui;
    ui.LowPart = ft.dwLowDateTime;
    ui.HighPart = ft.dwHighDateTime;
    return (int64_t)((ui.QuadPart - 116444736000000000ULL) / 10000ULL);
}

void eris_os_time_sleep(int64_t ms) {
    if (ms > 0) Sleep((DWORD)ms);
}

/* Byte-exact stdio (the LSP transport): leave the CRT text mode that
 * would translate LF <-> CRLF on stdin/stdout. */
void eris_os_io_binary_mode_c(void) {
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
}

int64_t eris_os_io_write(int32_t fd, void *str_obj) {
    if (!str_obj) return 0;
    int64_t len = *(const int64_t *)((const uint8_t *)str_obj + STR_LEN);
    const char *p = (const char *)str_obj + STR_BYTES;
    return (int64_t)_write(fd, p, (unsigned int)len);
}

void *eris_os_io_read_line(void) {
    size_t cap = 128, n = 0;
    char *buf = (char *)malloc(cap);
    if (!buf) return NULL;
    int ch;
    while ((ch = fgetc(stdin)) != EOF) {
        if (ch == '\n') break;
        if (ch == '\r') continue;
        if (n + 1 >= cap) {
            char *nb = (char *)rt_grow_buf(buf, &cap, n + 2);
            if (!nb) return NULL;
            buf = nb;
        }
        buf[n++] = (char)ch;
    }
    if (n == 0 && ch == EOF) { free(buf); return NULL; }
    void *s = eris_str_new((const uint8_t *)buf, (int64_t)n);
    free(buf);
    return s;
}

int64_t eris_os_io_read_exact_c(uint8_t *buf, int64_t len) {
    if (!buf || len <= 0) return 0;
    int64_t got = 0;
    while (got < len) {
        size_t n = fread(buf + got, 1, (size_t)(len - got), stdin);
        if (n == 0) break;
        got += (int64_t)n;
    }
    return got;
}

void *eris_os_io_read_all(void) {
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) return eris_str_new(NULL, 0);
    for (;;) {
        if (n + 2048 > cap) {
            uint8_t *nb = (uint8_t *)rt_grow_buf(buf, &cap, n + 2048);
            if (!nb) return eris_str_new(NULL, 0);
            buf = nb;
        }
        size_t r = fread(buf + n, 1, cap - n, stdin);
        n += r;
        if (r == 0) break;
    }
    void *s = eris_str_new(buf, (int64_t)n);
    free(buf);
    return s;
}

static int win_drain_pipe_avail(HANDLE h, char **buf, size_t *len, size_t *cap) {
    DWORD avail = 0;
    if (!PeekNamedPipe(h, NULL, 0, NULL, &avail, NULL)) {
        return -1; /* Pipe closed / broken */
    }
    if (avail == 0) return 0;
    if (avail > SIZE_MAX - *len - 1) { free(*buf); *buf = NULL; return -1; }
    if (*len + avail + 1 > *cap) {
        char *nb = (char *)rt_grow_buf(*buf, cap, *len + avail + 1);
        if (!nb) { free(*buf); *buf = NULL; return -1; }
        *buf = nb;
    }
    DWORD nr = 0;
    if (!ReadFile(h, *buf + *len, avail, &nr, NULL) || nr == 0) {
        return -1;
    }
    *len += nr;
    return 1;
}

void *eris_os_process_spawn_sync(void *prog_obj, void *argv_arr, void *cwd_obj,
                                 void *env_arr, uint8_t inherit_stdio) {
    wchar_t *prog = obj_to_wide(prog_obj);
    if (!prog) return NULL;
    int64_t alen = obj_arr_len(argv_arr);
    void *const *adata = (void *const *)obj_arr_data(argv_arr);

    size_t cmd_cap_bytes = 512;
    wchar_t *cmd = (wchar_t *)malloc(cmd_cap_bytes);
    size_t cmd_cap_w = cmd ? (cmd_cap_bytes / sizeof(wchar_t)) : 0;
    size_t cmd_len = 0;
    if (!cmd) { free(prog); return NULL; }

    if (!win_append_quoted_arg(&cmd, &cmd_len, &cmd_cap_w, prog)) {
        free(prog); free(cmd); return NULL;
    }
    free(prog);

    for (int64_t i = 0; i < alen; i++) {
        if (!win_append_wchar(&cmd, &cmd_len, &cmd_cap_w, L' ')) { free(cmd); return NULL; }
        wchar_t *a = obj_to_wide(adata ? adata[i] : NULL);
        int ok_q = win_append_quoted_arg(&cmd, &cmd_len, &cmd_cap_w, a ? a : L"");
        free(a);
        if (!ok_q) { free(cmd); return NULL; }
    }
    if (!win_append_wchar(&cmd, &cmd_len, &cmd_cap_w, L'\0')) { free(cmd); return NULL; }

    wchar_t *cwd = (cwd_obj && *(const int64_t *)((const uint8_t *)cwd_obj + STR_LEN) > 0)
                       ? obj_to_wide(cwd_obj) : NULL;
    wchar_t *env_block = win_build_env_block(env_arr);

    SECURITY_ATTRIBUTES sa = { sizeof(sa), NULL, TRUE };
    HANDLE out_r = NULL, out_w = NULL, err_r = NULL, err_w = NULL;
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si)); si.cb = sizeof(si);
    ZeroMemory(&pi, sizeof(pi));
    if (!inherit_stdio) {
        if (!CreatePipe(&out_r, &out_w, &sa, 0) ||
            !CreatePipe(&err_r, &err_w, &sa, 0)) {
            if (out_r) CloseHandle(out_r);
            if (out_w) CloseHandle(out_w);
            if (err_r) CloseHandle(err_r);
            if (err_w) CloseHandle(err_w);
            free(cmd); free(cwd); free(env_block);
            return NULL;
        }
        SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
        SetHandleInformation(err_r, HANDLE_FLAG_INHERIT, 0);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        si.hStdOutput = out_w;
        si.hStdError = err_w;
    }
    DWORD flags = env_block ? CREATE_UNICODE_ENVIRONMENT : 0;
    BOOL ok = CreateProcessW(NULL, cmd, NULL, NULL, TRUE, flags, env_block, cwd, &si, &pi);
    free(cmd);
    free(cwd);
    free(env_block);
    if (!inherit_stdio) {
        if (out_w) CloseHandle(out_w);
        if (err_w) CloseHandle(err_w);
    }
    if (!ok) {
        if (out_r) CloseHandle(out_r);
        if (err_r) CloseHandle(err_r);
        return NULL;
    }

    size_t ocap = 256, on = 0; char *obuf = (char *)malloc(ocap);
    size_t ecap = 256, en = 0; char *ebuf = (char *)malloc(ecap);
    if (!obuf) ocap = 0;
    if (!ebuf) ecap = 0;

    if (!inherit_stdio) {
        int out_open = 1, err_open = 1;
        while (out_open || err_open) {
            int did = 0;
            if (out_open) {
                int r = win_drain_pipe_avail(out_r, &obuf, &on, &ocap);
                if (r < 0) out_open = 0;
                else if (r > 0) did = 1;
            }
            if (err_open) {
                int r = win_drain_pipe_avail(err_r, &ebuf, &en, &ecap);
                if (r < 0) err_open = 0;
                else if (r > 0) did = 1;
            }
            if (!did && (out_open || err_open)) {
                if (WaitForSingleObject(pi.hProcess, 5) == WAIT_OBJECT_0) {
                    /* Drain any remaining buffered output after process exit. */
                    while (out_open && win_drain_pipe_avail(out_r, &obuf, &on, &ocap) > 0) {}
                    while (err_open && win_drain_pipe_avail(err_r, &ebuf, &en, &ecap) > 0) {}
                    out_open = 0;
                    err_open = 0;
                }
            }
        }
        if (out_r) CloseHandle(out_r);
        if (err_r) CloseHandle(err_r);
    }

    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD exit_code = 0;
    GetExitCodeProcess(pi.hProcess, &exit_code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);

    char cbuf[32];
    int cn = snprintf(cbuf, sizeof(cbuf), "%d", (int)exit_code);
    void *arr = eris_array_new(8, EK_STRING);
    void *s0 = eris_str_new((const uint8_t *)cbuf, cn);
    void *s1 = eris_str_new((const uint8_t *)(obuf ? obuf : ""), (int64_t)on);
    void *s2 = eris_str_new((const uint8_t *)(ebuf ? ebuf : ""), (int64_t)en);
    free(obuf); free(ebuf);
    eris_array_push(arr, &s0);
    eris_array_push(arr, &s1);
    eris_array_push(arr, &s2);
    return arr;
}

static FILE *rt_fopen_utf8(const char *path, const char *mode) {
    wchar_t *wp = utf8_to_wide(path, -1);
    wchar_t *wm = utf8_to_wide(mode, -1);
    FILE *f = (wp && wm) ? _wfopen(wp, wm) : NULL;
    free(wp);
    free(wm);
    return f;
}

#else
#include <dirent.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#ifdef __APPLE__
#include <mach-o/dyld.h>
#endif

static FILE *rt_fopen_utf8(const char *path, const char *mode) {
    return fopen(path, mode);
}

void *eris_os_platform(void) {
#ifdef __APPLE__
    return eris_str_new((const uint8_t *)"darwin", 6);
#else
    return eris_str_new((const uint8_t *)"linux", 5);
#endif
}
void *eris_os_arch(void) {
#if defined(__aarch64__) || defined(_M_ARM64)
    return eris_str_new((const uint8_t *)"arm64", 5);
#elif defined(__i386__) || defined(_M_IX86)
    return eris_str_new((const uint8_t *)"x86", 3);
#else
    return eris_str_new((const uint8_t *)"x64", 3);
#endif
}

int64_t eris_os_cpus(void) {
    long r = sysconf(_SC_NPROCESSORS_ONLN);
    return r > 0 ? (int64_t)r : 1;
}

void *eris_os_getenv(void *name_obj) {
    char *k = obj_to_cstr(name_obj);
    const char *v = getenv(k);
    eris_free_cstr(k);
    return v ? eris_str_new((const uint8_t *)v, (int64_t)strlen(v)) : NULL;
}

void *eris_os_getcwd(void) {
    char buf[4096];
    if (!getcwd(buf, sizeof(buf))) return NULL;
    return eris_str_new((const uint8_t *)buf, (int64_t)strlen(buf));
}

int32_t eris_os_pid(void) { return (int32_t)getpid(); }
void eris_os_exit(int64_t code) { exit((int)code); }

uint8_t eris_os_fs_exists(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int rc = access(p, F_OK);
    eris_free_cstr(p);
    return rc == 0 ? 1 : 0;
}

int32_t eris_os_fs_mkdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = mkdir(p, 0755) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_mkdir_private(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = mkdir(p, 0700) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_remove(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = unlink(p) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_rmdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = rmdir(p) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_rename(void *src_obj, void *dst_obj) {
    char *s = obj_to_cstr(src_obj);
    char *d = obj_to_cstr(dst_obj);
    int32_t rc = rename(s, d) == 0 ? 0 : -1;
    eris_free_cstr(s);
    eris_free_cstr(d);
    return rc;
}

void *eris_os_path_canonicalize(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    char *rp = realpath(p, NULL);
    eris_free_cstr(p);
    if (!rp) return NULL;
    void *res = eris_str_new((const uint8_t *)rp, (int64_t)strlen(rp));
    free(rp);
    return res;
}

void *eris_os_fs_readdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    DIR *d = opendir(p);
    eris_free_cstr(p);
    if (!d) return NULL;
    void *arr = eris_array_new(8, EK_STRING);
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0) continue;
        void *s = eris_str_new((const uint8_t *)ent->d_name, (int64_t)strlen(ent->d_name));
        eris_array_push(arr, &s);
    }
    closedir(d);
    return arr;
}

void *eris_os_fs_stat(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    struct stat st;
    int rc = stat(p, &st);
    eris_free_cstr(p);
    if (rc != 0) return NULL;
    void *arr = eris_array_new(8, EK_I64);
    int64_t is_dir = S_ISDIR(st.st_mode) ? 1 : 0;
    int64_t is_file = S_ISREG(st.st_mode) ? 1 : 0;
    int64_t size = (int64_t)st.st_size;
#ifdef __APPLE__
    int64_t mtime_ms = (int64_t)st.st_mtimespec.tv_sec * 1000LL + (int64_t)(st.st_mtimespec.tv_nsec / 1000000LL);
#else
    int64_t mtime_ms = (int64_t)st.st_mtim.tv_sec * 1000LL + (int64_t)(st.st_mtim.tv_nsec / 1000000LL);
#endif
    eris_array_push(arr, &is_dir);
    eris_array_push(arr, &is_file);
    eris_array_push(arr, &size);
    eris_array_push(arr, &mtime_ms);
    return arr;
}

int64_t eris_os_time_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (int64_t)ts.tv_sec * 1000LL + (int64_t)(ts.tv_nsec / 1000000LL);
}

void eris_os_time_sleep(int64_t ms) {
    if (ms > 0) usleep((useconds_t)(ms * 1000LL));
}

int64_t eris_os_io_write(int32_t fd, void *str_obj) {
    if (!str_obj) return 0;
    int64_t len = *(const int64_t *)((const uint8_t *)str_obj + STR_LEN);
    const char *p = (const char *)str_obj + STR_BYTES;
    return (int64_t)write(fd, p, (size_t)len);
}

void *eris_os_io_read_line(void) {
    size_t cap = 128, n = 0;
    char *buf = (char *)malloc(cap);
    if (!buf) return NULL;
    char ch;
    ssize_t r;
    while ((r = read(0, &ch, 1)) == 1) {
        if (ch == '\n') break;
        if (ch == '\r') continue;
        if (n + 1 >= cap) {
            char *nb = (char *)rt_grow_buf(buf, &cap, n + 2);
            if (!nb) return NULL;
            buf = nb;
        }
        buf[n++] = ch;
    }
    if (n == 0 && r <= 0) { free(buf); return NULL; }
    void *s = eris_str_new((const uint8_t *)buf, (int64_t)n);
    free(buf);
    return s;
}

/* POSIX stdio has no text/binary distinction. */
void eris_os_io_binary_mode_c(void) {}

int64_t eris_os_io_read_exact_c(uint8_t *buf, int64_t len) {
    if (!buf || len <= 0) return 0;
    int64_t got = 0;
    while (got < len) {
        ssize_t r = read(0, buf + got, (size_t)(len - got));
        if (r < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (r == 0) break;
        got += (int64_t)r;
    }
    return got;
}

void *eris_os_io_read_all(void) {
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) return eris_str_new(NULL, 0);
    for (;;) {
        if (n + 2048 > cap) {
            uint8_t *nb = (uint8_t *)rt_grow_buf(buf, &cap, n + 2048);
            if (!nb) return eris_str_new(NULL, 0);
            buf = nb;
        }
        ssize_t r = read(0, buf + n, cap - n);
        if (r <= 0) break;
        n += (size_t)r;
    }
    void *s = eris_str_new(buf, (int64_t)n);
    free(buf);
    return s;
}

static void read_two_fds(int fd0, int fd1, char **buf0, size_t *len0, char **buf1, size_t *len1) {
    size_t cap0 = 256, cap1 = 256;
    size_t n0 = 0, n1 = 0;
    char *b0 = (char *)malloc(cap0);
    char *b1 = (char *)malloc(cap1);
    if (!b0) cap0 = 0;
    if (!b1) cap1 = 0;

    struct pollfd pfds[2];
    pfds[0].fd = fd0;
    pfds[0].events = POLLIN;
    pfds[0].revents = 0;
    pfds[1].fd = fd1;
    pfds[1].events = POLLIN;
    pfds[1].revents = 0;

    int open_cnt = 2;
    while (open_cnt > 0) {
        int pr = poll(pfds, 2, -1);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        for (int i = 0; i < 2; i++) {
            if (pfds[i].fd < 0) continue;
            if (pfds[i].revents & (POLLIN | POLLHUP | POLLERR | POLLNVAL)) {
                char **bp = (i == 0) ? &b0 : &b1;
                size_t *np = (i == 0) ? &n0 : &n1;
                size_t *cp = (i == 0) ? &cap0 : &cap1;
                if (*cp == 0 || *np + 128 > *cp) {
                    char *nb = (char *)rt_grow_buf(*bp, cp, *np + 4096);
                    if (!nb) {
                        free(*bp);
                        *bp = NULL;
                        pfds[i].fd = -1;
                        open_cnt--;
                        continue;
                    }
                    *bp = nb;
                }
                ssize_t r = read(pfds[i].fd, *bp + *np, *cp - *np);
                if (r > 0) {
                    *np += (size_t)r;
                } else if (r < 0 && errno == EINTR) {
                    continue;
                } else {
                    pfds[i].fd = -1;
                    open_cnt--;
                }
            }
        }
    }
    *buf0 = b0; *len0 = n0;
    *buf1 = b1; *len1 = n1;
}

void *eris_os_process_spawn_sync(void *prog_obj, void *argv_arr, void *cwd_obj,
                                 void *env_arr, uint8_t inherit_stdio) {
    int ep[2], op[2], rp[2];
    if (pipe(ep) != 0) return NULL;
    fcntl(ep[0], F_SETFD, FD_CLOEXEC);
    fcntl(ep[1], F_SETFD, FD_CLOEXEC);
    if (!inherit_stdio) {
        if (pipe(op) != 0) { close(ep[0]); close(ep[1]); return NULL; }
        if (pipe(rp) != 0) { close(ep[0]); close(ep[1]); close(op[0]); close(op[1]); return NULL; }
        fcntl(op[0], F_SETFD, FD_CLOEXEC);
        fcntl(op[1], F_SETFD, FD_CLOEXEC);
        fcntl(rp[0], F_SETFD, FD_CLOEXEC);
        fcntl(rp[1], F_SETFD, FD_CLOEXEC);
    }
    int64_t alen = obj_arr_len(argv_arr);
    void *const *adata = (void *const *)obj_arr_data(argv_arr);
    char **av = (char **)malloc((size_t)(alen + 2) * sizeof(char *));
    if (!av) {
        close(ep[0]); close(ep[1]);
        if (!inherit_stdio) { close(op[0]); close(op[1]); close(rp[0]); close(rp[1]); }
        return NULL;
    }
    av[0] = obj_to_cstr(prog_obj);
    for (int64_t i = 0; i < alen; i++) av[i + 1] = obj_to_cstr(adata ? adata[i] : NULL);
    av[alen + 1] = NULL;
    char *cwd = (cwd_obj && *(const int64_t *)((const uint8_t *)cwd_obj + STR_LEN) > 0)
                    ? obj_to_cstr(cwd_obj) : NULL;

    pid_t pid = fork();
    if (pid == 0) {
        close(ep[0]);
        if (!inherit_stdio) {
            dup2(op[1], 1); dup2(rp[1], 2);
            close(op[0]); close(op[1]); close(rp[0]); close(rp[1]);
        }
        if (cwd && chdir(cwd) != 0) {
            char mark = 1;
            ssize_t wr = write(ep[1], &mark, 1);
            (void)wr;
            _exit(127);
        }
        if (env_arr) {
            int64_t elen = obj_arr_len(env_arr);
            void *const *edata = (void *const *)obj_arr_data(env_arr);
            for (int64_t i = 0; i < elen; i++) {
                char *kv = obj_to_cstr(edata ? edata[i] : NULL);
                if (!kv) continue;
                char *eq = strchr(kv, '=');
                if (eq) { *eq = '\0'; setenv(kv, eq + 1, 1); }
                eris_free_cstr(kv);
            }
        }
        execvp(av[0], av);
        char mark = 1;
        ssize_t wr = write(ep[1], &mark, 1);
        (void)wr;
        _exit(127);
    }
    close(ep[1]);
    char mark = 0;
    ssize_t mr;
    do { mr = read(ep[0], &mark, 1); } while (mr < 0 && errno == EINTR);
    close(ep[0]);
    for (int64_t i = 0; i <= alen; i++) eris_free_cstr(av[i]);
    free(av);
    if (cwd) eris_free_cstr(cwd);
    if (pid < 0 || mr > 0) {
        if (!inherit_stdio) { close(op[0]); close(op[1]); close(rp[0]); close(rp[1]); }
        if (pid > 0) { int st; while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {} }
        return NULL;
    }
    size_t on = 0, en = 0;
    char *obuf = NULL, *ebuf = NULL;
    if (!inherit_stdio) {
        close(op[1]); close(rp[1]);
        read_two_fds(op[0], rp[0], &obuf, &on, &ebuf, &en);
        close(op[0]); close(rp[0]);
    }
    int st = 0;
    while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    int code = WIFEXITED(st) ? WEXITSTATUS(st) : -1;
    char cbuf[32];
    int cn = snprintf(cbuf, sizeof(cbuf), "%d", code);
    void *arr = eris_array_new(8, EK_STRING);
    void *s0 = eris_str_new((const uint8_t *)cbuf, cn);
    void *s1 = eris_str_new((const uint8_t *)(obuf ? obuf : ""), (int64_t)on);
    void *s2 = eris_str_new((const uint8_t *)(ebuf ? ebuf : ""), (int64_t)en);
    free(obuf); free(ebuf);
    eris_array_push(arr, &s0);
    eris_array_push(arr, &s1);
    eris_array_push(arr, &s2);
    return arr;
}
#endif

int32_t eris_crypto_constant_time_equal_c(const uint8_t *a, int64_t alen,
                                          const uint8_t *b, int64_t blen) {
    if (alen < 0 || blen < 0) return 0;
    if ((!a && alen > 0) || (!b && blen > 0)) return 0;
    int64_t n = alen > blen ? alen : blen;
    volatile uint8_t diff = alen == blen ? 0 : 1;
    for (int64_t i = 0; i < n; i++) {
        uint8_t av = i < alen ? a[i] : 0;
        uint8_t bv = i < blen ? b[i] : 0;
        diff = (uint8_t)(diff | (uint8_t)(av ^ bv));
    }
    return diff == 0 ? 1 : 0;
}

int64_t eris_os_fs_write_bytes(void *path_obj, void *data_arr) {
    char *p = obj_to_cstr(path_obj);
    FILE *f = rt_fopen_utf8(p, "wb");
    eris_free_cstr(p);
    if (!f) return -1;
    int64_t len = obj_arr_len(data_arr);
    const uint8_t *data = (const uint8_t *)obj_arr_data(data_arr);
    size_t w = (len > 0 && data) ? fwrite(data, 1, (size_t)len, f) : 0;
    fclose(f);
    return (int64_t)w;
}

void *eris_os_fs_read_bytes(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    FILE *f = rt_fopen_utf8(p, "rb");
    eris_free_cstr(p);
    if (!f) return NULL;
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) { fclose(f); return NULL; }
    for (;;) {
        if (n + 2048 > cap) {
            uint8_t *nb = (uint8_t *)rt_grow_buf(buf, &cap, n + 2048);
            if (!nb) { fclose(f); return NULL; }
            buf = nb;
        }
        size_t r = fread(buf + n, 1, cap - n, f);
        n += r;
        if (r == 0) break;
    }
    fclose(f);
    void *arr = eris_array_new(1, EK_U8);
    for (size_t i = 0; i < n; i++) eris_array_push(arr, &buf[i]);
    free(buf);
    return arr;
}

/* ---- Plain-C ABI wrappers for c:runtime/rt_os.h (zero Rust whitelist needed) ---- */
static char *dup_obj_cstr(void *s) {
    if (!s) return NULL;
    int64_t len = *(const int64_t *)((const uint8_t *)s + STR_LEN);
    char *buf = (char *)malloc((size_t)len + 1);
    if (!buf) return NULL;
    if (len > 0) memcpy(buf, (const uint8_t *)s + STR_BYTES, (size_t)len);
    buf[len] = '\0';
    return buf;
}

static char *dup_and_release_obj_cstr(void *s) {
    if (!s) return NULL;
    char *out = dup_obj_cstr(s);
    eris_release(s);
    return out;
}

const char *eris_os_platform_c(void) {
#ifdef _WIN32
    return "win32";
#elif defined(__APPLE__)
    return "darwin";
#else
    return "linux";
#endif
}
const char *eris_os_arch_c(void) {
#if defined(__aarch64__) || defined(_M_ARM64)
    return "arm64";
#elif defined(__i386__) || defined(_M_IX86)
    return "x86";
#else
    return "x64";
#endif
}
int64_t eris_os_cpus_c(void) { return eris_os_cpus(); }
char *eris_os_getenv_c(const char *name) {
    if (!name) return NULL;
    void *n = eris_str_new((const uint8_t *)name, (int64_t)strlen(name));
    void *v = eris_os_getenv(n);
    eris_release(n);
    return dup_and_release_obj_cstr(v);
}
char *eris_os_getcwd_c(void) { return dup_and_release_obj_cstr(eris_os_getcwd()); }
int32_t eris_os_pid_c(void) { return eris_os_pid(); }
void eris_os_exit_c(int64_t code) { eris_os_exit(code); }
int32_t eris_os_fs_exists_c(const char *path) {
    if (!path) return 0;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    int32_t rc = (int32_t)eris_os_fs_exists(p);
    eris_release(p);
    return rc;
}
int32_t eris_os_fs_mkdir_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    int32_t rc = eris_os_fs_mkdir(p);
    eris_release(p);
    return rc;
}
int32_t eris_os_fs_mkdir_private_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    int32_t rc = eris_os_fs_mkdir_private(p);
    eris_release(p);
    return rc;
}
int32_t eris_os_fs_remove_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    int32_t rc = eris_os_fs_remove(p);
    eris_release(p);
    return rc;
}
int32_t eris_os_fs_rmdir_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    int32_t rc = eris_os_fs_rmdir(p);
    eris_release(p);
    return rc;
}
int32_t eris_os_fs_rename_c(const char *src, const char *dst) {
    if (!src || !dst) return -1;
    void *s = eris_str_new((const uint8_t *)src, (int64_t)strlen(src));
    void *d = eris_str_new((const uint8_t *)dst, (int64_t)strlen(dst));
    int32_t rc = eris_os_fs_rename(s, d);
    eris_release(s);
    eris_release(d);
    return rc;
}
int64_t eris_os_fs_write_bytes_c(const char *path, const uint8_t *data, int64_t len) {
    if (!path) return -1;
    FILE *f = rt_fopen_utf8(path, "wb");
    if (!f) return -1;
    size_t w = (len > 0 && data) ? fwrite(data, 1, (size_t)len, f) : 0;
    fclose(f);
    return (int64_t)w;
}
uint8_t *eris_os_fs_read_bytes_c(const char *path, int64_t *out_len) {
    if (out_len) *out_len = 0;
    if (!path) return NULL;
    FILE *f = rt_fopen_utf8(path, "rb");
    if (!f) return NULL;
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) { fclose(f); return NULL; }
    for (;;) {
        if (n + 2048 > cap) {
            uint8_t *nb = (uint8_t *)rt_grow_buf(buf, &cap, n + 2048);
            if (!nb) { fclose(f); return NULL; }
            buf = nb;
        }
        size_t r = fread(buf + n, 1, cap - n, f);
        n += r;
        if (r == 0) break;
    }
    fclose(f);
    if (out_len) *out_len = (int64_t)n;
    return buf;
}
char *eris_os_fs_readdir_c(const char *path) {
    if (!path) return NULL;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    void *arr = eris_os_fs_readdir(p);
    eris_release(p);
    if (!arr) return NULL;
    int64_t alen = obj_arr_len(arr);
    void *const *adata = (void *const *)obj_arr_data(arr);
    size_t cap = 128, n = 0;
    char *buf = (char *)malloc(cap);
    if (!buf) { eris_release(arr); return NULL; }
    for (int64_t i = 0; i < alen; i++) {
        if (!adata || !adata[i]) continue;
        int64_t sl = *(const int64_t *)((const uint8_t *)adata[i] + STR_LEN);
        const char *sp = (const char *)adata[i] + STR_BYTES;
        if (n + (size_t)sl + 2 > cap) {
            char *nb = (char *)rt_grow_buf(buf, &cap, n + (size_t)sl + 2);
            if (!nb) { eris_release(arr); return NULL; }
            buf = nb;
        }
        if (sl > 0) memcpy(buf + n, sp, (size_t)sl);
        n += (size_t)sl;
        buf[n++] = '\n';
    }
    buf[n] = '\0';
    eris_release(arr);
    return buf;
}
int32_t eris_os_fs_stat_c(const char *path, int64_t *out4) {
    if (!path || !out4) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    void *arr = eris_os_fs_stat(p);
    eris_release(p);
    if (!arr) return -1;
    const int64_t *d = (const int64_t *)obj_arr_data(arr);
    if (d) {
        for (int i = 0; i < 4; i++) out4[i] = d[i];
    }
    eris_release(arr);
    return d ? 0 : -1;
}
int64_t eris_os_io_write_c(int32_t fd, const uint8_t *data, int64_t len) {
    if (!data || len <= 0) return 0;
    void *s = eris_str_new(data, len);
    int64_t rc = eris_os_io_write(fd, s);
    eris_release(s);
    return rc;
}
char *eris_os_io_read_line_c(void) { return dup_and_release_obj_cstr(eris_os_io_read_line()); }
char *eris_os_io_read_all_c(void) { return dup_and_release_obj_cstr(eris_os_io_read_all()); }
int64_t eris_os_time_now_ms_c(void) { return eris_os_time_now_ms(); }
void eris_os_time_sleep_c(int64_t ms) { eris_os_time_sleep(ms); }
char *eris_os_path_canonicalize_c(const char *path) {
    if (!path) return NULL;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    void *res = eris_os_path_canonicalize(p);
    eris_release(p);
    return dup_and_release_obj_cstr(res);
}
static void *unpack_nul_strings(const uint8_t *buf, int64_t len) {
    void *arr = eris_array_new(8, EK_STRING);
    if (!buf || len <= 0) return arr;
    int64_t start = 0;
    for (int64_t i = 0; i < len; i++) {
        if (buf[i] == 0) {
            void *s = eris_str_new(buf + start, i - start);
            eris_array_push(arr, &s);
            start = i + 1;
        }
    }
    if (start < len) {
        void *s = eris_str_new(buf + start, len - start);
        eris_array_push(arr, &s);
    }
    return arr;
}

int32_t eris_os_process_argc_c(void) {
    return eris_process_argc_raw();
}

const char *eris_os_process_argv_c(int32_t i) {
    return eris_process_argv_raw(i);
}

static char *rt_dup_cstr(const char *s) {
    if (!s) return NULL;
    size_t len = strlen(s);
    char *out = (char *)malloc(len + 1);
    if (!out) return NULL;
    memcpy(out, s, len + 1);
    return out;
}

char *eris_os_self_exe_c(void) {
#ifdef _WIN32
    DWORD cap = 1024;
    for (int attempt = 0; attempt < 6; attempt++) {
        wchar_t *wbuf = (wchar_t *)malloc((size_t)cap * sizeof(wchar_t));
        if (!wbuf) return NULL;
        DWORD n = GetModuleFileNameW(NULL, wbuf, cap);
        if (n == 0) {
            free(wbuf);
            return NULL;
        }
        if (n < cap - 1) {
            char *utf8 = wide_to_utf8(wbuf, (int)n, NULL);
            free(wbuf);
            return utf8;
        }
        free(wbuf);
        cap *= 2;
    }
    return NULL;
#elif defined(__APPLE__)
    uint32_t sz = 1024;
    char *buf = (char *)malloc((size_t)sz);
    if (!buf) return NULL;
    if (_NSGetExecutablePath(buf, &sz) != 0) {
        free(buf);
        buf = (char *)malloc((size_t)sz + 1);
        if (!buf) return NULL;
        if (_NSGetExecutablePath(buf, &sz) != 0) {
            free(buf);
            return NULL;
        }
    }
    char *res = realpath(buf, NULL);
    if (res) {
        free(buf);
        return res;
    }
    return buf;
#elif defined(__linux__)
    char *res = realpath("/proc/self/exe", NULL);
    if (res) return res;
    size_t cap = 1024;
    for (int attempt = 0; attempt < 6; attempt++) {
        char *buf = (char *)malloc(cap);
        if (!buf) return NULL;
        ssize_t n = readlink("/proc/self/exe", buf, cap - 1);
        if (n < 0) {
            free(buf);
            break;
        }
        if ((size_t)n < cap - 1) {
            buf[n] = '\0';
            return buf;
        }
        free(buf);
        cap *= 2;
    }
    const char *a0 = eris_process_argv_raw(0);
    return (a0 && a0[0]) ? rt_dup_cstr(a0) : NULL;
#else
    const char *a0 = eris_process_argv_raw(0);
    return (a0 && a0[0]) ? rt_dup_cstr(a0) : NULL;
#endif
}

static ERIS_TLS int32_t g_last_spawn_exit = -1;
static ERIS_TLS char *g_last_spawn_stderr = NULL;

char *eris_os_process_spawn_sync_c(
    const char *prog,
    const uint8_t *argv_packed, int64_t argv_len,
    const char *cwd,
    const uint8_t *env_packed, int64_t env_len,
    int32_t inherit_stdio
) {
    g_last_spawn_exit = -1;
    if (g_last_spawn_stderr) { free(g_last_spawn_stderr); g_last_spawn_stderr = NULL; }
    if (!prog) return NULL;
    void *prog_obj = eris_str_new((const uint8_t *)prog, (int64_t)strlen(prog));
    void *argv_arr = unpack_nul_strings(argv_packed, argv_len);
    void *cwd_obj = (cwd && cwd[0]) ? eris_str_new((const uint8_t *)cwd, (int64_t)strlen(cwd)) : NULL;
    void *env_arr = (env_packed && env_len > 0) ? unpack_nul_strings(env_packed, env_len) : NULL;
    void *res = eris_os_process_spawn_sync(prog_obj, argv_arr, cwd_obj, env_arr, inherit_stdio ? 1 : 0);
    eris_release(prog_obj);
    eris_release(argv_arr);
    eris_release(cwd_obj);
    eris_release(env_arr);
    if (!res) return NULL;
    int64_t rlen = obj_arr_len(res);
    void *const *rdata = (void *const *)obj_arr_data(res);
    if (rlen < 3 || !rdata) {
        eris_release(res);
        return NULL;
    }
    char *code_s = dup_obj_cstr(rdata[0]);
    if (code_s) { g_last_spawn_exit = (int32_t)atoi(code_s); free(code_s); }
    char *out_s = dup_obj_cstr(rdata[1]);
    g_last_spawn_stderr = dup_obj_cstr(rdata[2]);
    eris_release(res);
    return out_s;
}

int32_t eris_os_process_last_exit_c(void) {
    return g_last_spawn_exit;
}

char *eris_os_process_last_stderr_c(void) {
    char *p = g_last_spawn_stderr;
    g_last_spawn_stderr = NULL;
    return p;
}
#ifdef _WIN32
#include <bcrypt.h>
#if defined(_MSC_VER) || defined(__clang__)
#pragma comment(lib, "bcrypt.lib")
#endif
int32_t eris_os_random_bytes_c(uint8_t *out, int64_t len) {
    if (len < 0) return -1;
    if (len == 0) return 0;
    if (!out) return -1;
    int64_t off = 0;
    while (off < len) {
        int64_t rem = len - off;
        ULONG chunk = rem > 0x7FFFFFFFLL ? 0x7FFFFFFFU : (ULONG)rem;
        if (BCryptGenRandom(NULL, out + off, chunk, BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0) {
            return -1;
        }
        off += (int64_t)chunk;
    }
    return 0;
}
#else
#include <fcntl.h>
#include <unistd.h>
int32_t eris_os_random_bytes_c(uint8_t *out, int64_t len) {
    if (len < 0) return -1;
    if (len == 0) return 0;
    if (!out) return -1;
    int fd = open("/dev/urandom", O_RDONLY);
    if (fd < 0) return -1;
    int64_t off = 0;
    while (off < len) {
        ssize_t n = read(fd, out + off, (size_t)(len - off));
        if (n < 0) {
            if (errno == EINTR) continue;
            close(fd);
            return -1;
        }
        if (n == 0) {
            close(fd);
            return -1;
        }
        off += (int64_t)n;
    }
    close(fd);
    return 0;
}
#endif
/* ---- Phase 4: Parallel C header preprocessing ---- */
typedef struct PreprocCtx {
    void *mu;
    int64_t next_idx;
    int64_t count;
    char **headers;
    const char *inc_env;
    char *tmp_dir;
    int32_t pid_val;
    int64_t ts_val;
    char **out_bufs;
    size_t *out_lens;
    int *out_ok;
} PreprocCtx;

static int pp_append_nul(uint8_t **buf, size_t *len, size_t *cap, const char *s) {
    size_t sl = strlen(s) + 1;
    if (*len + sl > *cap) {
        size_t ncap = *cap < 256 ? 256 : *cap;
        while (ncap < *len + sl) ncap *= 2;
        uint8_t *nb = (uint8_t *)realloc(*buf, ncap);
        if (!nb) return 0;
        *buf = nb;
        *cap = ncap;
    }
    memcpy(*buf + *len, s, sl);
    *len += sl;
    return 1;
}

static char *pp_pick_tmpdir(void) {
    const char *t = getenv("TMPDIR");
    if (!t || !t[0]) t = getenv("TEMP");
    if (!t || !t[0]) t = getenv("TMP");
    if (!t || !t[0]) {
#ifdef _WIN32
        t = ".";
#else
        t = "/tmp";
#endif
    }
    size_t n = strlen(t);
    char *out = (char *)malloc(n + 1);
    if (!out) return NULL;
    memcpy(out, t, n + 1);
    return out;
}

static void *pp_worker(void *arg) {
    PreprocCtx *ctx = (PreprocCtx *)arg;
#ifdef _WIN32
    const char *cc = "clang";
    const char sep = ';';
    const char dir_sep = '\\';
#else
    const char *cc = "cc";
    const char sep = ':';
    const char dir_sep = '/';
#endif
    for (;;) {
        eris_rt_mutex_lock(ctx->mu);
        int64_t idx = ctx->next_idx;
        if (idx >= ctx->count) {
            eris_rt_mutex_unlock(ctx->mu);
            break;
        }
        ctx->next_idx = idx + 1;
        eris_rt_mutex_unlock(ctx->mu);

        const char *hdr = ctx->headers[idx];
        char tmp_path[1024];
        snprintf(tmp_path, sizeof(tmp_path), "%s%ceris_pp_%d_%lld_%lld.c",
                 ctx->tmp_dir, dir_sep, (int)ctx->pid_val,
                 (long long)ctx->ts_val, (long long)idx);
        FILE *fp = fopen(tmp_path, "wb");
        if (!fp) {
            const char *msg = "failed to create temp header file";
            size_t ml = strlen(msg);
            char *eb = (char *)malloc(ml + 1);
            if (eb) { memcpy(eb, msg, ml + 1); }
            ctx->out_bufs[idx] = eb;
            ctx->out_lens[idx] = ml;
            ctx->out_ok[idx] = 0;
            continue;
        }
        fprintf(fp, "#include <%s>\n", hdr);
        fclose(fp);

        uint8_t *argv_buf = NULL;
        size_t argv_len = 0, argv_cap = 0;
        int ok_build = pp_append_nul(&argv_buf, &argv_len, &argv_cap, "-E") &&
                       pp_append_nul(&argv_buf, &argv_len, &argv_cap, "-P") &&
                       pp_append_nul(&argv_buf, &argv_len, &argv_cap, "-x") &&
                       pp_append_nul(&argv_buf, &argv_len, &argv_cap, "c");
        if (ok_build && ctx->inc_env && ctx->inc_env[0]) {
            const char *p = ctx->inc_env;
            while (*p && ok_build) {
                const char *q = strchr(p, sep);
                size_t dlen = q ? (size_t)(q - p) : strlen(p);
                if (dlen > 0) {
                    char *dir = (char *)malloc(dlen + 1);
                    if (!dir) { ok_build = 0; break; }
                    memcpy(dir, p, dlen);
                    dir[dlen] = '\0';
                    ok_build = pp_append_nul(&argv_buf, &argv_len, &argv_cap, "-I") &&
                               pp_append_nul(&argv_buf, &argv_len, &argv_cap, dir);
                    free(dir);
                }
                if (!q) break;
                p = q + 1;
            }
        }
        if (ok_build) {
            ok_build = pp_append_nul(&argv_buf, &argv_len, &argv_cap, tmp_path);
        }
        if (!ok_build) {
            free(argv_buf);
            remove(tmp_path);
            ctx->out_bufs[idx] = NULL;
            ctx->out_lens[idx] = 0;
            ctx->out_ok[idx] = 0;
            continue;
        }
        char *stdout_s = eris_os_process_spawn_sync_c(
            cc, argv_buf, (int64_t)argv_len, NULL, NULL, 0, 0
        );
        int32_t rc = eris_os_process_last_exit_c();
        char *stderr_s = eris_os_process_last_stderr_c();
        free(argv_buf);
        remove(tmp_path);
        if (rc == 0 && stdout_s) {
            ctx->out_bufs[idx] = stdout_s;
            ctx->out_lens[idx] = strlen(stdout_s);
            ctx->out_ok[idx] = 1;
            free(stderr_s);
        } else {
            free(stdout_s);
            ctx->out_bufs[idx] = stderr_s;
            ctx->out_lens[idx] = stderr_s ? strlen(stderr_s) : 0;
            ctx->out_ok[idx] = 0;
        }
    }
    return NULL;
}

char *eris_os_parallel_preprocess_c(const uint8_t *headers_packed, int64_t headers_len, const char *inc_env) {
    if (!headers_packed || headers_len <= 0) return NULL;
    int64_t count = 0;
    int64_t start = 0;
    for (int64_t i = 0; i < headers_len; i++) {
        if (headers_packed[i] == 0) {
            if (i > start) count++;
            start = i + 1;
        }
    }
    if (start < headers_len) count++;
    if (count <= 0) return NULL;

    char **headers = (char **)calloc((size_t)count, sizeof(char *));
    char **out_bufs = (char **)calloc((size_t)count, sizeof(char *));
    size_t *out_lens = (size_t *)calloc((size_t)count, sizeof(size_t));
    int *out_ok = (int *)calloc((size_t)count, sizeof(int));
    char *tmp_dir = pp_pick_tmpdir();
    if (!headers || !out_bufs || !out_lens || !out_ok || !tmp_dir) {
        free(headers); free(out_bufs); free(out_lens); free(out_ok); free(tmp_dir);
        return NULL;
    }

    int64_t hi = 0;
    start = 0;
    for (int64_t i = 0; i <= headers_len; i++) {
        if (i == headers_len || headers_packed[i] == 0) {
            if (i > start && hi < count) {
                size_t hl = (size_t)(i - start);
                headers[hi] = (char *)malloc(hl + 1);
                if (headers[hi]) {
                    memcpy(headers[hi], headers_packed + start, hl);
                    headers[hi][hl] = '\0';
                }
                hi++;
            }
            start = i + 1;
        }
    }

    PreprocCtx ctx;
    memset(&ctx, 0, sizeof(ctx));
    ctx.mu = eris_rt_mutex_new();
    ctx.next_idx = 0;
    ctx.count = hi;
    ctx.headers = headers;
    ctx.inc_env = inc_env;
    ctx.tmp_dir = tmp_dir;
    ctx.pid_val = eris_os_pid_c();
    ctx.ts_val = eris_os_time_now_ms_c();
    ctx.out_bufs = out_bufs;
    ctx.out_lens = out_lens;
    ctx.out_ok = out_ok;

    int64_t ncpu = eris_os_cpus_c();
    if (ncpu < 1) ncpu = 1;
    if (ncpu > 8) ncpu = 8;
    int64_t nthreads = hi < ncpu ? hi : ncpu;

    if (nthreads <= 1) {
        pp_worker(&ctx);
    } else {
        void *threads[8];
        int spawned = 0;
        for (int64_t t = 0; t < nthreads; t++) {
            threads[t] = eris_rt_thread_spawn((void *)(uintptr_t)pp_worker, &ctx);
            if (threads[t]) spawned++;
        }
        if (spawned == 0) {
            pp_worker(&ctx);
        } else {
            for (int64_t t = 0; t < nthreads; t++) {
                if (threads[t]) eris_rt_thread_join(threads[t]);
            }
        }
    }

    size_t total = 1;
    for (int64_t i = 0; i < hi; i++) {
        total += 64 + out_lens[i];
    }
    char *packed = (char *)malloc(total);
    if (packed) {
        size_t pos = 0;
        for (int64_t i = 0; i < hi; i++) {
            int hdr_n = snprintf(packed + pos, total - pos, "%s\n%llu\n",
                                 out_ok[i] ? "OK" : "ERR",
                                 (unsigned long long)out_lens[i]);
            if (hdr_n > 0) pos += (size_t)hdr_n;
            if (out_lens[i] > 0 && out_bufs[i]) {
                memcpy(packed + pos, out_bufs[i], out_lens[i]);
                pos += out_lens[i];
            }
        }
        packed[pos] = '\0';
    }

    eris_rt_mutex_free(ctx.mu);
    for (int64_t i = 0; i < hi; i++) {
        free(headers[i]);
        free(out_bufs[i]);
    }
    free(headers);
    free(out_bufs);
    free(out_lens);
    free(out_ok);
    free(tmp_dir);
    return packed;
}

/* ---- Dynamic library loading (std:ffi, Issue #31) ---- */
#ifdef _WIN32
static DWORD g_last_dl_err = 0;

void *eris_os_dl_open_c(const char *path) {
    if (!path || !path[0]) {
        g_last_dl_err = 0;
        return (void *)GetModuleHandleW(NULL);
    }
    int wn = MultiByteToWideChar(CP_UTF8, 0, path, -1, NULL, 0);
    if (wn <= 0) {
        g_last_dl_err = GetLastError();
        return NULL;
    }
    wchar_t *wp = (wchar_t *)malloc((size_t)wn * sizeof(wchar_t));
    if (!wp) {
        g_last_dl_err = ERROR_OUTOFMEMORY;
        return NULL;
    }
    MultiByteToWideChar(CP_UTF8, 0, path, -1, wp, wn);
    HMODULE h = LoadLibraryW(wp);
    g_last_dl_err = h ? 0 : GetLastError();
    free(wp);
    return (void *)h;
}

void *eris_os_dl_sym_c(void *handle, const char *symbol) {
    if (!handle || !symbol) {
        g_last_dl_err = ERROR_INVALID_PARAMETER;
        return NULL;
    }
    FARPROC fn = GetProcAddress((HMODULE)handle, symbol);
    g_last_dl_err = fn ? 0 : GetLastError();
    return (void *)(uintptr_t)fn;
}

int32_t eris_os_dl_close_c(void *handle) {
    if (!handle) return -1;
    BOOL ok = FreeLibrary((HMODULE)handle);
    g_last_dl_err = ok ? 0 : GetLastError();
    return ok ? 0 : -1;
}

char *eris_os_dl_error_c(void) {
    if (g_last_dl_err == 0) return NULL;
    char buf[64];
    snprintf(buf, sizeof(buf), "LoadLibrary/GetProcAddress error %lu", (unsigned long)g_last_dl_err);
    size_t len = strlen(buf);
    char *out = (char *)malloc(len + 1);
    if (!out) return NULL;
    memcpy(out, buf, len + 1);
    return out;
}
#else
#include <dlfcn.h>

void *eris_os_dl_open_c(const char *path) {
    return dlopen((!path || !path[0]) ? NULL : path, RTLD_LAZY);
}

void *eris_os_dl_sym_c(void *handle, const char *symbol) {
    if (!handle || !symbol) return NULL;
    return dlsym(handle, symbol);
}

int32_t eris_os_dl_close_c(void *handle) {
    if (!handle) return -1;
    return dlclose(handle) == 0 ? 0 : -1;
}

char *eris_os_dl_error_c(void) {
    const char *e = dlerror();
    if (!e) return NULL;
    size_t len = strlen(e);
    char *out = (char *)malloc(len + 1);
    if (!out) return NULL;
    memcpy(out, e, len + 1);
    return out;
}
#endif

void eris_os_free_c(void *p) { free(p); }
