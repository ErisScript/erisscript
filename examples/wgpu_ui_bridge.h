#ifndef ERIS_WGPU_UI_BRIDGE_H
#define ERIS_WGPU_UI_BRIDGE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Initialize headless wgpu-native device, queue, WGSL pipeline, and offscreen texture.
 * Returns 0 on success, non-zero on failure. */
int32_t wgpu_ui_init(int32_t width, int32_t height);

/* Returns the active GPU adapter name (e.g. "llvmpipe (...)"). */
const char *wgpu_ui_adapter_name(void);

/* Print active GPU adapter name to stdout. */
void wgpu_ui_print_adapter(void);

/* Reset draw command buffers for a new frame. */
void wgpu_ui_clear_commands(void);

/* Add an SDF rounded rectangle primitive (colors in 0.0..1.0).
 * kind: 0 = solid, 1 = gradient (fill -> fill2), 2 = circle/dot. */
void wgpu_ui_add_rect(
    double x, double y, double w, double h,
    double r, double g, double b, double a,
    double r2, double g2, double b2, double a2,
    double br, double bg, double bb, double ba,
    double radius, double border_w, double kind, double shadow_blur
);

/* Add a GPU-rendered bitmap text span (drawn in the WGSL fragment shader). */
void wgpu_ui_add_text(
    double x, double y, const char *text,
    double scale, double r, double g, double b, double a
);

/* Submit the real WebGPU render pass, poll device, and read back RGBA8 pixels into an internal buffer.
 * Returns 0 on success. */
int32_t wgpu_ui_render_and_read(void);

/* Read one RGBA byte from the last rendered frame (0..width*height*4-1). */
int32_t wgpu_ui_read_u8(int32_t idx);

/* Release all wgpu-native resources. */
void wgpu_ui_shutdown(void);

#ifdef __cplusplus
}
#endif

#endif
