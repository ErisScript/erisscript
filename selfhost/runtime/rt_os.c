/* Portable OS shim for selfhost/runtime/std_glue.ers (POSIX + Win32). */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

extern void *eris_str_new(const uint8_t *ptr, int64_t len);
extern void *eris_array_new(int64_t esize, int64_t ekind);
extern void eris_array_push(void *arr, const void *elem_ptr);
extern char *eris_string_to_cstr(const uint8_t *ptr, int64_t len);
extern void eris_free_cstr(char *p);
extern int32_t eris_process_argc_raw(void);
extern const char *eris_process_argv_raw(int32_t i);

#define EK_U8     6
#define EK_I64    4
#define EK_STRING 15
#define STR_LEN   48
#define STR_BYTES 64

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

void *eris_os_platform(void) { return eris_str_new((const uint8_t *)"win32", 5); }
void *eris_os_arch(void) { return eris_str_new((const uint8_t *)"x64", 3); }

int64_t eris_os_cpus(void) {
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    return si.dwNumberOfProcessors > 0 ? (int64_t)si.dwNumberOfProcessors : 1;
}

void *eris_os_getenv(void *name_obj) {
    char *k = obj_to_cstr(name_obj);
    DWORD n = GetEnvironmentVariableA(k, NULL, 0);
    if (n == 0) { eris_free_cstr(k); return NULL; }
    char *buf = (char *)malloc(n);
    if (!buf) { eris_free_cstr(k); return NULL; }
    DWORD r = GetEnvironmentVariableA(k, buf, n);
    eris_free_cstr(k);
    void *res = r > 0 ? eris_str_new((const uint8_t *)buf, (int64_t)r) : NULL;
    free(buf);
    return res;
}

void *eris_os_getcwd(void) {
    DWORD n = GetCurrentDirectoryA(0, NULL);
    if (n == 0) return NULL;
    char *buf = (char *)malloc(n);
    if (!buf) return NULL;
    DWORD r = GetCurrentDirectoryA(n, buf);
    void *res = r > 0 ? eris_str_new((const uint8_t *)buf, (int64_t)r) : NULL;
    free(buf);
    return res;
}

int32_t eris_os_pid(void) { return (int32_t)GetCurrentProcessId(); }
void eris_os_exit(int64_t code) { exit((int)code); }

uint8_t eris_os_fs_exists(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    DWORD attr = GetFileAttributesA(p);
    eris_free_cstr(p);
    return attr != INVALID_FILE_ATTRIBUTES ? 1 : 0;
}

int32_t eris_os_fs_mkdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = _mkdir(p) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_remove(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = _unlink(p) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_rmdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    int32_t rc = _rmdir(p) == 0 ? 0 : -1;
    eris_free_cstr(p);
    return rc;
}

int32_t eris_os_fs_rename(void *src_obj, void *dst_obj) {
    char *s = obj_to_cstr(src_obj);
    char *d = obj_to_cstr(dst_obj);
    int32_t rc = MoveFileExA(s, d, MOVEFILE_REPLACE_EXISTING) ? 0 : -1;
    eris_free_cstr(s);
    eris_free_cstr(d);
    return rc;
}

void *eris_os_path_canonicalize(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    char buf[4096];
    DWORD r = GetFullPathNameA(p, sizeof(buf), buf, NULL);
    eris_free_cstr(p);
    if (r == 0 || r >= sizeof(buf)) return NULL;
    if (GetFileAttributesA(buf) == INVALID_FILE_ATTRIBUTES) return NULL;
    return eris_str_new((const uint8_t *)buf, (int64_t)r);
}

void *eris_os_fs_readdir(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    size_t plen = strlen(p);
    char *pat = (char *)malloc(plen + 4);
    snprintf(pat, plen + 4, "%s\\*", p);
    eris_free_cstr(p);
    WIN32_FIND_DATAA fd;
    HANDLE h = FindFirstFileA(pat, &fd);
    free(pat);
    if (h == INVALID_HANDLE_VALUE) return NULL;
    void *arr = eris_array_new(8, EK_STRING);
    do {
        if (strcmp(fd.cFileName, ".") == 0 || strcmp(fd.cFileName, "..") == 0) continue;
        void *s = eris_str_new((const uint8_t *)fd.cFileName, (int64_t)strlen(fd.cFileName));
        eris_array_push(arr, &s);
    } while (FindNextFileA(h, &fd));
    FindClose(h);
    return arr;
}

void *eris_os_fs_stat(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    struct _stat64 st;
    int rc = _stat64(p, &st);
    eris_free_cstr(p);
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
        if (n + 1 >= cap) { cap *= 2; buf = (char *)realloc(buf, cap); }
        buf[n++] = (char)ch;
    }
    if (n == 0 && ch == EOF) { free(buf); return NULL; }
    void *s = eris_str_new((const uint8_t *)buf, (int64_t)n);
    free(buf);
    return s;
}

void *eris_os_io_read_all(void) {
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) return eris_str_new(NULL, 0);
    for (;;) {
        if (n + 2048 > cap) { cap *= 2; buf = (uint8_t *)realloc(buf, cap); }
        size_t r = fread(buf + n, 1, cap - n, stdin);
        n += r;
        if (r == 0) break;
    }
    void *s = eris_str_new(buf, (int64_t)n);
    free(buf);
    return s;
}

void *eris_os_process_spawn_sync(void *prog_obj, void *argv_arr, void *cwd_obj,
                                 void *env_arr, uint8_t inherit_stdio) {
    (void)env_arr;
    char *prog = obj_to_cstr(prog_obj);
    int64_t alen = argv_arr ? *(const int64_t *)((const uint8_t *)argv_arr + 48) : 0;
    void **adata = argv_arr ? *(void ***)((const uint8_t *)argv_arr + 80) : NULL;
    /* Build command line for CreateProcessA */
    size_t cap = strlen(prog) + 16;
    for (int64_t i = 0; i < alen; i++) {
        if (adata[i]) cap += (size_t)(*(const int64_t *)((const uint8_t *)adata[i] + STR_LEN)) * 2 + 8;
    }
    char *cmd = (char *)malloc(cap);
    size_t pos = 0;
    cmd[pos++] = '"';
    size_t pl = strlen(prog);
    memcpy(cmd + pos, prog, pl); pos += pl;
    cmd[pos++] = '"';
    for (int64_t i = 0; i < alen; i++) {
        cmd[pos++] = ' ';
        cmd[pos++] = '"';
        if (adata[i]) {
            int64_t sl = *(const int64_t *)((const uint8_t *)adata[i] + STR_LEN);
            const char *sp = (const char *)adata[i] + STR_BYTES;
            for (int64_t j = 0; j < sl; j++) {
                if (sp[j] == '"') cmd[pos++] = '\\';
                cmd[pos++] = sp[j];
            }
        }
        cmd[pos++] = '"';
    }
    cmd[pos] = '\0';
    eris_free_cstr(prog);

    char *cwd = (cwd_obj && *(const int64_t *)((const uint8_t *)cwd_obj + STR_LEN) > 0)
                    ? obj_to_cstr(cwd_obj) : NULL;

    SECURITY_ATTRIBUTES sa = { sizeof(sa), NULL, TRUE };
    HANDLE out_r = NULL, out_w = NULL, err_r = NULL, err_w = NULL;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si)); si.cb = sizeof(si);
    ZeroMemory(&pi, sizeof(pi));
    if (!inherit_stdio) {
        CreatePipe(&out_r, &out_w, &sa, 0);
        SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
        CreatePipe(&err_r, &err_w, &sa, 0);
        SetHandleInformation(err_r, HANDLE_FLAG_INHERIT, 0);
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        si.hStdOutput = out_w;
        si.hStdError = err_w;
    }
    BOOL ok = CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, cwd, &si, &pi);
    free(cmd);
    if (cwd) eris_free_cstr(cwd);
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
    if (!inherit_stdio) {
        DWORD nr = 0;
        for (;;) {
            if (on + 128 > ocap) { ocap *= 2; obuf = (char *)realloc(obuf, ocap); }
            if (!ReadFile(out_r, obuf + on, (DWORD)(ocap - on), &nr, NULL) || nr == 0) break;
            on += nr;
        }
        for (;;) {
            if (en + 128 > ecap) { ecap *= 2; ebuf = (char *)realloc(ebuf, ecap); }
            if (!ReadFile(err_r, ebuf + en, (DWORD)(ecap - en), &nr, NULL) || nr == 0) break;
            en += nr;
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
    void *s1 = eris_str_new((const uint8_t *)obuf, (int64_t)on);
    void *s2 = eris_str_new((const uint8_t *)ebuf, (int64_t)en);
    free(obuf); free(ebuf);
    eris_array_push(arr, &s0);
    eris_array_push(arr, &s1);
    eris_array_push(arr, &s2);
    return arr;
}

#else
#include <dirent.h>
#include <fcntl.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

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
        if (n + 1 >= cap) { cap *= 2; buf = (char *)realloc(buf, cap); }
        buf[n++] = ch;
    }
    if (n == 0 && r <= 0) { free(buf); return NULL; }
    void *s = eris_str_new((const uint8_t *)buf, (int64_t)n);
    free(buf);
    return s;
}

void *eris_os_io_read_all(void) {
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    if (!buf) return eris_str_new(NULL, 0);
    for (;;) {
        if (n + 2048 > cap) { cap *= 2; buf = (uint8_t *)realloc(buf, cap); }
        ssize_t r = read(0, buf + n, cap - n);
        if (r <= 0) break;
        n += (size_t)r;
    }
    void *s = eris_str_new(buf, (int64_t)n);
    free(buf);
    return s;
}

static char *read_fd_all(int fd, size_t *out_len) {
    size_t cap = 256, n = 0;
    char *buf = (char *)malloc(cap);
    for (;;) {
        if (n + 128 > cap) { cap *= 2; buf = (char *)realloc(buf, cap); }
        ssize_t r = read(fd, buf + n, cap - n);
        if (r <= 0) break;
        n += (size_t)r;
    }
    *out_len = n;
    return buf;
}

void *eris_os_process_spawn_sync(void *prog_obj, void *argv_arr, void *cwd_obj,
                                 void *env_arr, uint8_t inherit_stdio) {
    int ep[2], op[2], rp[2];
    if (pipe(ep) != 0) return NULL;
    fcntl(ep[1], F_SETFD, FD_CLOEXEC);
    if (!inherit_stdio) {
        if (pipe(op) != 0) { close(ep[0]); close(ep[1]); return NULL; }
        if (pipe(rp) != 0) { close(ep[0]); close(ep[1]); close(op[0]); close(op[1]); return NULL; }
    }
    int64_t alen = argv_arr ? *(const int64_t *)((const uint8_t *)argv_arr + 48) : 0;
    void **adata = argv_arr ? *(void ***)((const uint8_t *)argv_arr + 80) : NULL;
    char **av = (char **)malloc((size_t)(alen + 2) * sizeof(char *));
    av[0] = obj_to_cstr(prog_obj);
    for (int64_t i = 0; i < alen; i++) av[i + 1] = obj_to_cstr(adata[i]);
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
            (void)write(ep[1], &mark, 1);
            _exit(127);
        }
        if (env_arr) {
            int64_t elen = *(const int64_t *)((const uint8_t *)env_arr + 48);
            void **edata = *(void ***)((const uint8_t *)env_arr + 80);
            for (int64_t i = 0; i < elen; i++) {
                char *kv = obj_to_cstr(edata[i]);
                char *eq = strchr(kv, '=');
                if (eq) { *eq = '\0'; setenv(kv, eq + 1, 1); }
                eris_free_cstr(kv);
            }
        }
        execvp(av[0], av);
        char mark = 1;
        (void)write(ep[1], &mark, 1);
        _exit(127);
    }
    close(ep[1]);
    char mark = 0;
    ssize_t mr = read(ep[0], &mark, 1);
    close(ep[0]);
    for (int64_t i = 0; i <= alen; i++) eris_free_cstr(av[i]);
    free(av);
    if (cwd) eris_free_cstr(cwd);
    if (pid < 0 || mr > 0) {
        if (!inherit_stdio) { close(op[0]); close(op[1]); close(rp[0]); close(rp[1]); }
        if (pid > 0) { int st; waitpid(pid, &st, 0); }
        return NULL;
    }
    size_t on = 0, en = 0;
    char *obuf = NULL, *ebuf = NULL;
    if (!inherit_stdio) {
        close(op[1]); close(rp[1]);
        obuf = read_fd_all(op[0], &on);
        ebuf = read_fd_all(rp[0], &en);
        close(op[0]); close(rp[0]);
    }
    int st = 0;
    waitpid(pid, &st, 0);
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

int64_t eris_os_fs_write_bytes(void *path_obj, void *data_arr) {
    char *p = obj_to_cstr(path_obj);
    FILE *f = fopen(p, "wb");
    eris_free_cstr(p);
    if (!f) return -1;
    int64_t len = data_arr ? *(const int64_t *)((const uint8_t *)data_arr + 48) : 0;
    const uint8_t *data = data_arr ? *(const uint8_t *const *)((const uint8_t *)data_arr + 80) : NULL;
    size_t w = (len > 0 && data) ? fwrite(data, 1, (size_t)len, f) : 0;
    fclose(f);
    return (int64_t)w;
}

void *eris_os_fs_read_bytes(void *path_obj) {
    char *p = obj_to_cstr(path_obj);
    FILE *f = fopen(p, "rb");
    eris_free_cstr(p);
    if (!f) return NULL;
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    for (;;) {
        if (n + 2048 > cap) { cap *= 2; buf = (uint8_t *)realloc(buf, cap); }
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
    return dup_obj_cstr(v);
}
char *eris_os_getcwd_c(void) { return dup_obj_cstr(eris_os_getcwd()); }
int32_t eris_os_pid_c(void) { return eris_os_pid(); }
void eris_os_exit_c(int64_t code) { eris_os_exit(code); }
int32_t eris_os_fs_exists_c(const char *path) {
    if (!path) return 0;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    return (int32_t)eris_os_fs_exists(p);
}
int32_t eris_os_fs_mkdir_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    return eris_os_fs_mkdir(p);
}
int32_t eris_os_fs_remove_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    return eris_os_fs_remove(p);
}
int32_t eris_os_fs_rmdir_c(const char *path) {
    if (!path) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    return eris_os_fs_rmdir(p);
}
int32_t eris_os_fs_rename_c(const char *src, const char *dst) {
    if (!src || !dst) return -1;
    void *s = eris_str_new((const uint8_t *)src, (int64_t)strlen(src));
    void *d = eris_str_new((const uint8_t *)dst, (int64_t)strlen(dst));
    return eris_os_fs_rename(s, d);
}
int64_t eris_os_fs_write_bytes_c(const char *path, const uint8_t *data, int64_t len) {
    if (!path) return -1;
    FILE *f = fopen(path, "wb");
    if (!f) return -1;
    size_t w = (len > 0 && data) ? fwrite(data, 1, (size_t)len, f) : 0;
    fclose(f);
    return (int64_t)w;
}
uint8_t *eris_os_fs_read_bytes_c(const char *path, int64_t *out_len) {
    if (out_len) *out_len = 0;
    if (!path) return NULL;
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    size_t cap = 4096, n = 0;
    uint8_t *buf = (uint8_t *)malloc(cap);
    for (;;) {
        if (n + 2048 > cap) { cap *= 2; buf = (uint8_t *)realloc(buf, cap); }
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
    if (!arr) return NULL;
    int64_t alen = *(const int64_t *)((const uint8_t *)arr + 48);
    void **adata = *(void ***)((const uint8_t *)arr + 80);
    size_t cap = 128, n = 0;
    char *buf = (char *)malloc(cap);
    for (int64_t i = 0; i < alen; i++) {
        if (!adata[i]) continue;
        int64_t sl = *(const int64_t *)((const uint8_t *)adata[i] + STR_LEN);
        const char *sp = (const char *)adata[i] + STR_BYTES;
        if (n + (size_t)sl + 2 > cap) { cap = (n + (size_t)sl + 2) * 2; buf = (char *)realloc(buf, cap); }
        if (sl > 0) memcpy(buf + n, sp, (size_t)sl);
        n += (size_t)sl;
        buf[n++] = '\n';
    }
    buf[n] = '\0';
    return buf;
}
int32_t eris_os_fs_stat_c(const char *path, int64_t *out4) {
    if (!path || !out4) return -1;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    void *arr = eris_os_fs_stat(p);
    if (!arr) return -1;
    const int64_t *d = *(const int64_t *const *)((const uint8_t *)arr + 80);
    for (int i = 0; i < 4; i++) out4[i] = d[i];
    return 0;
}
int64_t eris_os_io_write_c(int32_t fd, const uint8_t *data, int64_t len) {
    if (!data || len <= 0) return 0;
    void *s = eris_str_new(data, len);
    return eris_os_io_write(fd, s);
}
char *eris_os_io_read_line_c(void) { return dup_obj_cstr(eris_os_io_read_line()); }
char *eris_os_io_read_all_c(void) { return dup_obj_cstr(eris_os_io_read_all()); }
int64_t eris_os_time_now_ms_c(void) { return eris_os_time_now_ms(); }
void eris_os_time_sleep_c(int64_t ms) { eris_os_time_sleep(ms); }
char *eris_os_path_canonicalize_c(const char *path) {
    if (!path) return NULL;
    void *p = eris_str_new((const uint8_t *)path, (int64_t)strlen(path));
    return dup_obj_cstr(eris_os_path_canonicalize(p));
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

static int32_t g_last_spawn_exit = -1;
static char *g_last_spawn_stderr = NULL;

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
    if (!res) return NULL;
    int64_t rlen = *(const int64_t *)((const uint8_t *)res + 48);
    void **rdata = *(void ***)((const uint8_t *)res + 80);
    if (rlen < 3 || !rdata) return NULL;
    char *code_s = dup_obj_cstr(rdata[0]);
    if (code_s) { g_last_spawn_exit = (int32_t)atoi(code_s); free(code_s); }
    char *out_s = dup_obj_cstr(rdata[1]);
    g_last_spawn_stderr = dup_obj_cstr(rdata[2]);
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
void eris_os_free_c(void *p) { free(p); }
