#ifndef ERIS_SYNC_SHIM_H
#define ERIS_SYNC_SHIM_H
#include <stdint.h>

/* Atomic RC operations (strict Release-Acquire on drop to zero). */
int64_t eris_rt_rc_inc(void *rc_ptr);
int64_t eris_rt_rc_dec(void *rc_ptr);
uint64_t eris_rt_flags_or(void *flags_ptr, uint64_t bit);

/* Opaque pthread mutex (OS-exact size/alignment). */
void *eris_rt_mutex_new(void);
void eris_rt_mutex_lock(void *m);
void eris_rt_mutex_unlock(void *m);
void eris_rt_mutex_free(void *m);

/* Per-thread TLS slot for exception handler state. */
void *eris_rt_tls_get(void);
void eris_rt_tls_set(void *val);

/* Opaque pthread spawn/join. */
void *eris_rt_thread_spawn(void *fn, void *arg);
int eris_rt_thread_join(void *t);
#endif
