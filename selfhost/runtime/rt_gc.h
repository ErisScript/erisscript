/* selfhost/runtime/rt_gc.h — Public C ABI declarations for paced incremental cycle GC (#123). */
#ifndef ERIS_RT_GC_H
#define ERIS_RT_GC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

void eris_gc_set_threshold(int64_t min_roots, int64_t max_roots);
void eris_gc_set_step_budget(int64_t budget);
void eris_gc_set_target_fps(int64_t fps);
void eris_gc_set_max_pause_us(int64_t max_pause_us);
void eris_gc_configure(
    int64_t min_roots,
    int64_t max_roots,
    int64_t step_budget,
    int64_t target_fps,
    int64_t max_pause_us
);
int64_t eris_gc_step(int64_t budget);
int64_t eris_gc_step_paced(int64_t budget, int64_t max_pause_us);
int64_t eris_gc_tick_frame(int64_t frame_time_us);
int64_t eris_gc_collect(void);
int64_t eris_gc_get_roots_len(void);
int64_t eris_gc_get_threshold(void);
int64_t eris_gc_get_max_pause_us(void);
int64_t eris_gc_get_last_pause_us(void);
int64_t eris_gc_get_last_reclaimed(void);

#ifdef __cplusplus
}
#endif

#endif
