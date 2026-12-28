#include "sync_shim.h"
#include <stdlib.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

int64_t eris_rt_rc_inc(void *rc_ptr) {
    volatile LONG64 *p = (volatile LONG64 *)rc_ptr;
    LONG64 cur = *p;
    while (cur != -1) {
        LONG64 prev = InterlockedCompareExchange64(p, cur + 1, cur);
        if (prev == cur) return cur + 1;
        cur = prev;
    }
    return -1;
}

int64_t eris_rt_rc_dec(void *rc_ptr) {
    volatile LONG64 *p = (volatile LONG64 *)rc_ptr;
    LONG64 cur = *p;
    while (cur != -1 && cur > 0) {
        LONG64 prev = InterlockedCompareExchange64(p, cur - 1, cur);
        if (prev == cur) return cur - 1;
        cur = prev;
    }
    return cur;
}

uint64_t eris_rt_flags_or(void *flags_ptr, uint64_t bit) {
    volatile LONG64 *p = (volatile LONG64 *)flags_ptr;
    return (uint64_t)InterlockedOr64(p, (LONG64)bit);
}

void *eris_rt_mutex_new(void) {
    SRWLOCK *m = (SRWLOCK *)malloc(sizeof(SRWLOCK));
    if (!m) return NULL;
    InitializeSRWLock(m);
    return m;
}

void eris_rt_mutex_lock(void *m) {
    if (m) AcquireSRWLockExclusive((SRWLOCK *)m);
}

void eris_rt_mutex_unlock(void *m) {
    if (m) ReleaseSRWLockExclusive((SRWLOCK *)m);
}

void eris_rt_mutex_free(void *m) {
    free(m);
}

static INIT_ONCE g_tls_once = INIT_ONCE_STATIC_INIT;
static DWORD g_tls_index = TLS_OUT_OF_INDEXES;

static BOOL CALLBACK init_tls_cb(PINIT_ONCE once, PVOID param, PVOID *ctx) {
    (void)once; (void)param; (void)ctx;
    g_tls_index = TlsAlloc();
    return g_tls_index != TLS_OUT_OF_INDEXES;
}

void *eris_rt_tls_get(void) {
    InitOnceExecuteOnce(&g_tls_once, init_tls_cb, NULL, NULL);
    if (g_tls_index == TLS_OUT_OF_INDEXES) return NULL;
    return TlsGetValue(g_tls_index);
}

void eris_rt_tls_set(void *val) {
    InitOnceExecuteOnce(&g_tls_once, init_tls_cb, NULL, NULL);
    if (g_tls_index == TLS_OUT_OF_INDEXES) return;
    TlsSetValue(g_tls_index, val);
}

typedef struct WinThreadArg {
    void *(*fn)(void *);
    void *arg;
} WinThreadArg;

static DWORD WINAPI win_thread_trampoline(LPVOID p) {
    WinThreadArg *ta = (WinThreadArg *)p;
    void *(*fn)(void *) = ta->fn;
    void *arg = ta->arg;
    free(ta);
    fn(arg);
    return 0;
}

void *eris_rt_thread_spawn(void *fn, void *arg) {
    WinThreadArg *ta = (WinThreadArg *)malloc(sizeof(WinThreadArg));
    if (!ta) return NULL;
    ta->fn = (void *(*)(void *))fn;
    ta->arg = arg;
    HANDLE h = CreateThread(NULL, 0, win_thread_trampoline, ta, 0, NULL);
    if (!h) {
        free(ta);
        return NULL;
    }
    return (void *)h;
}

int eris_rt_thread_join(void *t) {
    if (!t) return -1;
    HANDLE h = (HANDLE)t;
    DWORD r = WaitForSingleObject(h, INFINITE);
    CloseHandle(h);
    return r == WAIT_OBJECT_0 ? 0 : -1;
}

#else
#include <pthread.h>
#include <stdatomic.h>

int64_t eris_rt_rc_inc(void *rc_ptr) {
    _Atomic int64_t *p = (_Atomic int64_t *)rc_ptr;
    int64_t cur = atomic_load_explicit(p, memory_order_relaxed);
    while (cur != -1) {
        if (atomic_compare_exchange_weak_explicit(
                p, &cur, cur + 1, memory_order_relaxed, memory_order_relaxed)) {
            return cur + 1;
        }
    }
    return -1;
}

int64_t eris_rt_rc_dec(void *rc_ptr) {
    _Atomic int64_t *p = (_Atomic int64_t *)rc_ptr;
    int64_t cur = atomic_load_explicit(p, memory_order_relaxed);
    while (cur != -1 && cur > 0) {
        if (atomic_compare_exchange_weak_explicit(
                p, &cur, cur - 1, memory_order_release, memory_order_relaxed)) {
            if (cur == 1) {
                atomic_thread_fence(memory_order_acquire);
                return 0;
            }
            return cur - 1;
        }
    }
    return cur;
}

uint64_t eris_rt_flags_or(void *flags_ptr, uint64_t bit) {
    _Atomic uint64_t *p = (_Atomic uint64_t *)flags_ptr;
    return atomic_fetch_or_explicit(p, bit, memory_order_acq_rel);
}

void *eris_rt_mutex_new(void) {
    pthread_mutex_t *m = (pthread_mutex_t *)malloc(sizeof(pthread_mutex_t));
    if (!m) return NULL;
    if (pthread_mutex_init(m, NULL) != 0) {
        free(m);
        return NULL;
    }
    return m;
}

void eris_rt_mutex_lock(void *m) {
    if (m) pthread_mutex_lock((pthread_mutex_t *)m);
}

void eris_rt_mutex_unlock(void *m) {
    if (m) pthread_mutex_unlock((pthread_mutex_t *)m);
}

void eris_rt_mutex_free(void *m) {
    if (!m) return;
    pthread_mutex_destroy((pthread_mutex_t *)m);
    free(m);
}

static pthread_once_t g_tls_once = PTHREAD_ONCE_INIT;
static pthread_key_t g_tls_key;

static void init_tls_key(void) {
    pthread_key_create(&g_tls_key, free);
}

void *eris_rt_tls_get(void) {
    pthread_once(&g_tls_once, init_tls_key);
    return pthread_getspecific(g_tls_key);
}

void eris_rt_tls_set(void *val) {
    pthread_once(&g_tls_once, init_tls_key);
    pthread_setspecific(g_tls_key, val);
}

void *eris_rt_thread_spawn(void *fn, void *arg) {
    pthread_t *t = (pthread_t *)malloc(sizeof(pthread_t));
    if (!t) return NULL;
    if (pthread_create(t, NULL, (void *(*)(void *))fn, arg) != 0) {
        free(t);
        return NULL;
    }
    return t;
}

int eris_rt_thread_join(void *t) {
    if (!t) return -1;
    int rc = pthread_join(*(pthread_t *)t, NULL);
    free(t);
    return rc;
}
#endif
