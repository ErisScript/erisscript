#ifndef ERIS_WASM_HOST_H
#define ERIS_WASM_HOST_H

#include <stdint.h>

void *eris_wasm_load_file_c(const char *path);
void *eris_wasm_load_bytes_c(const uint8_t *bytes, int64_t len);
void eris_wasm_free_instance_c(void *inst);
int64_t eris_wasm_call_i64_c(void *inst, const char *name, const int64_t *args, int32_t argc, int32_t *ok_out);
double eris_wasm_call_f64_c(void *inst, const char *name, const double *args, int32_t argc, int32_t *ok_out);
int64_t eris_wasm_mem_size_c(void *inst);
int32_t eris_wasm_mem_read_c(void *inst, int64_t offset, uint8_t *out, int64_t len);
int32_t eris_wasm_mem_write_c(void *inst, int64_t offset, const uint8_t *data, int64_t len);
void eris_wasm_set_fuel_c(void *inst, int64_t fuel);
int64_t eris_wasm_remaining_fuel_c(void *inst);
void eris_wasm_set_max_pages_c(void *inst, int64_t max_pages);
const char *eris_wasm_last_error_c(void);

#endif
