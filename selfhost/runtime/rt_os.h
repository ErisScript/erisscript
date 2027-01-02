#ifndef ERIS_RT_OS_H
#define ERIS_RT_OS_H

#include <stdint.h>

const char *eris_os_platform_c(void);
const char *eris_os_arch_c(void);
int64_t eris_os_cpus_c(void);
char *eris_os_getenv_c(const char *name);
char *eris_os_getcwd_c(void);
int32_t eris_os_pid_c(void);
void eris_os_exit_c(int64_t code);
int32_t eris_os_fs_exists_c(const char *path);
int32_t eris_os_fs_mkdir_c(const char *path);
int32_t eris_os_fs_mkdir_private_c(const char *path);
int32_t eris_os_fs_remove_c(const char *path);
int32_t eris_os_fs_rmdir_c(const char *path);
int32_t eris_os_fs_rename_c(const char *src, const char *dst);
int64_t eris_os_fs_write_bytes_c(const char *path, const uint8_t *data, int64_t len);
uint8_t *eris_os_fs_read_bytes_c(const char *path, int64_t *out_len);
char *eris_os_fs_readdir_c(const char *path);
int32_t eris_os_fs_stat_c(const char *path, int64_t *out4);
int64_t eris_os_io_write_c(int32_t fd, const uint8_t *data, int64_t len);
char *eris_os_io_read_line_c(void);
char *eris_os_io_read_all_c(void);
int64_t eris_os_io_read_exact_c(uint8_t *buf, int64_t len);
void eris_os_io_binary_mode_c(void);
int64_t eris_os_time_now_ms_c(void);
void eris_os_time_sleep_c(int64_t ms);
char *eris_os_path_canonicalize_c(const char *path);
int32_t eris_os_process_argc_c(void);
const char *eris_os_process_argv_c(int32_t i);
char *eris_os_self_exe_c(void);
char *eris_os_process_spawn_sync_c(
    const char *prog,
    const uint8_t *argv_packed, int64_t argv_len,
    const char *cwd,
    const uint8_t *env_packed, int64_t env_len,
    int32_t inherit_stdio
);
int32_t eris_os_process_last_exit_c(void);
char *eris_os_process_last_stderr_c(void);
int32_t eris_os_random_bytes_c(uint8_t *out, int64_t len);
int32_t eris_crypto_constant_time_equal_c(
    const uint8_t *a, int64_t alen,
    const uint8_t *b, int64_t blen
);
int64_t eris_gc_step(int64_t budget);
int64_t eris_gc_collect(void);
char *eris_os_parallel_preprocess_c(const uint8_t *headers_packed, int64_t headers_len, const char *inc_env);
void *eris_os_dl_open_c(const char *path);
void *eris_os_dl_sym_c(void *handle, const char *symbol);
int32_t eris_os_dl_close_c(void *handle);
char *eris_os_dl_error_c(void);
void eris_os_free_c(void *p);

#endif
