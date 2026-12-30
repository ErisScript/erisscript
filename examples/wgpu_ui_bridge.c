#include "wgpu_ui_bridge.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "webgpu/webgpu.h"
#include "webgpu/wgpu.h"

#define MAX_PRIMS 256
#define MAX_SPANS 256
#define MAX_CHARS 4096

typedef struct {
    float x, y, w, h;
    float r, g, b, a;
    float r2, g2, b2, a2;
    float br, bg, bb, ba;
    float radius, border_w, kind, shadow_blur;
} GpuPrim;

typedef struct {
    float x, y, scale, pad0;
    float r, g, b, a;
    uint32_t char_start, char_len, pad1, pad2;
} GpuTextSpan;

typedef struct {
    float width, height;
    uint32_t prim_count;
    uint32_t span_count;
} GpuGlobals;

static WGPUInstance g_instance = NULL;
static WGPUAdapter g_adapter = NULL;
static WGPUDevice g_device = NULL;
static WGPUQueue g_queue = NULL;
static WGPUShaderModule g_shader = NULL;
static WGPUBindGroupLayout g_bgl = NULL;
static WGPUPipelineLayout g_pl = NULL;
static WGPURenderPipeline g_pipeline = NULL;
static WGPUTexture g_texture = NULL;
static WGPUTextureView g_tex_view = NULL;
static WGPUBuffer g_read_buf = NULL;
static WGPUBuffer g_globals_buf = NULL;
static WGPUBuffer g_prims_buf = NULL;
static WGPUBuffer g_spans_buf = NULL;
static WGPUBuffer g_chars_buf = NULL;
static WGPUBuffer g_font_buf = NULL;
static WGPUBindGroup g_bg = NULL;

static int32_t g_width = 0;
static int32_t g_height = 0;
static uint32_t g_bytes_per_row = 0;
static uint8_t *g_rgba_out = NULL;
static int32_t g_rgba_len = 0;
static char g_adapter_name[256] = "unknown";

static GpuPrim g_prims[MAX_PRIMS];
static uint32_t g_prim_count = 0;
static GpuTextSpan g_spans[MAX_SPANS];
static uint32_t g_span_count = 0;
static uint32_t g_chars[MAX_CHARS];
static uint32_t g_char_count = 0;

/* Standard 5x7 ASCII bitmap font (32..126), 7 rows per char, bit 4 is leftmost pixel. */
static const uint8_t FONT_5X7[95][7] = {
    {0x00,0x00,0x00,0x00,0x00,0x00,0x00}, /* ' ' */
    {0x04,0x04,0x04,0x04,0x04,0x00,0x04}, /* '!' */
    {0x0A,0x0A,0x00,0x00,0x00,0x00,0x00}, /* '"' */
    {0x0A,0x0A,0x1F,0x0A,0x1F,0x0A,0x0A}, /* '#' */
    {0x04,0x0F,0x14,0x0E,0x05,0x1E,0x04}, /* '$' */
    {0x18,0x19,0x02,0x04,0x08,0x13,0x03}, /* '%' */
    {0x08,0x14,0x14,0x08,0x15,0x12,0x0D}, /* '&' */
    {0x04,0x04,0x08,0x00,0x00,0x00,0x00}, /* ''' */
    {0x02,0x04,0x08,0x08,0x08,0x04,0x02}, /* '(' */
    {0x08,0x04,0x02,0x02,0x02,0x04,0x08}, /* ')' */
    {0x00,0x04,0x15,0x0E,0x15,0x04,0x00}, /* '*' */
    {0x00,0x04,0x04,0x1F,0x04,0x04,0x00}, /* '+' */
    {0x00,0x00,0x00,0x00,0x04,0x04,0x08}, /* ',' */
    {0x00,0x00,0x00,0x1F,0x00,0x00,0x00}, /* '-' */
    {0x00,0x00,0x00,0x00,0x00,0x0C,0x0C}, /* '.' */
    {0x01,0x01,0x02,0x04,0x08,0x10,0x10}, /* '/' */
    {0x0E,0x11,0x13,0x15,0x19,0x11,0x0E}, /* '0' */
    {0x04,0x0C,0x04,0x04,0x04,0x04,0x0E}, /* '1' */
    {0x0E,0x11,0x01,0x06,0x08,0x10,0x1F}, /* '2' */
    {0x1F,0x02,0x04,0x06,0x01,0x11,0x0E}, /* '3' */
    {0x02,0x06,0x0A,0x12,0x1F,0x02,0x02}, /* '4' */
    {0x1F,0x10,0x1E,0x01,0x01,0x11,0x0E}, /* '5' */
    {0x06,0x08,0x10,0x1E,0x11,0x11,0x0E}, /* '6' */
    {0x1F,0x01,0x02,0x04,0x08,0x08,0x08}, /* '7' */
    {0x0E,0x11,0x11,0x0E,0x11,0x11,0x0E}, /* '8' */
    {0x0E,0x11,0x11,0x0F,0x01,0x02,0x0C}, /* '9' */
    {0x00,0x0C,0x0C,0x00,0x0C,0x0C,0x00}, /* ':' */
    {0x00,0x04,0x04,0x00,0x04,0x04,0x08}, /* ';' */
    {0x02,0x04,0x08,0x10,0x08,0x04,0x02}, /* '<' */
    {0x00,0x00,0x1F,0x00,0x1F,0x00,0x00}, /* '=' */
    {0x08,0x04,0x02,0x01,0x02,0x04,0x08}, /* '>' */
    {0x0E,0x11,0x01,0x02,0x04,0x00,0x04}, /* '?' */
    {0x0E,0x11,0x17,0x15,0x17,0x10,0x0E}, /* '@' */
    {0x0E,0x11,0x11,0x1F,0x11,0x11,0x11}, /* 'A' */
    {0x1E,0x11,0x11,0x1E,0x11,0x11,0x1E}, /* 'B' */
    {0x0E,0x11,0x10,0x10,0x10,0x11,0x0E}, /* 'C' */
    {0x1C,0x12,0x11,0x11,0x11,0x12,0x1C}, /* 'D' */
    {0x1F,0x10,0x10,0x1E,0x10,0x10,0x1F}, /* 'E' */
    {0x1F,0x10,0x10,0x1E,0x10,0x10,0x10}, /* 'F' */
    {0x0E,0x11,0x10,0x17,0x11,0x11,0x0F}, /* 'G' */
    {0x11,0x11,0x11,0x1F,0x11,0x11,0x11}, /* 'H' */
    {0x0E,0x04,0x04,0x04,0x04,0x04,0x0E}, /* 'I' */
    {0x07,0x02,0x02,0x02,0x02,0x12,0x0C}, /* 'J' */
    {0x11,0x12,0x14,0x18,0x14,0x12,0x11}, /* 'K' */
    {0x10,0x10,0x10,0x10,0x10,0x10,0x1F}, /* 'L' */
    {0x11,0x1B,0x15,0x15,0x11,0x11,0x11}, /* 'M' */
    {0x11,0x19,0x15,0x13,0x11,0x11,0x11}, /* 'N' */
    {0x0E,0x11,0x11,0x11,0x11,0x11,0x0E}, /* 'O' */
    {0x1E,0x11,0x11,0x1E,0x10,0x10,0x10}, /* 'P' */
    {0x0E,0x11,0x11,0x11,0x15,0x12,0x0D}, /* 'Q' */
    {0x1E,0x11,0x11,0x1E,0x14,0x12,0x11}, /* 'R' */
    {0x0F,0x10,0x10,0x0E,0x01,0x01,0x1E}, /* 'S' */
    {0x1F,0x04,0x04,0x04,0x04,0x04,0x04}, /* 'T' */
    {0x11,0x11,0x11,0x11,0x11,0x11,0x0E}, /* 'U' */
    {0x11,0x11,0x11,0x11,0x11,0x0A,0x04}, /* 'V' */
    {0x11,0x11,0x11,0x15,0x15,0x1B,0x11}, /* 'W' */
    {0x11,0x11,0x0A,0x04,0x0A,0x11,0x11}, /* 'X' */
    {0x11,0x11,0x0A,0x04,0x04,0x04,0x04}, /* 'Y' */
    {0x1F,0x01,0x02,0x04,0x08,0x10,0x1F}, /* 'Z' */
    {0x0E,0x08,0x08,0x08,0x08,0x08,0x0E}, /* '[' */
    {0x10,0x10,0x08,0x04,0x02,0x01,0x01}, /* '\' */
    {0x0E,0x02,0x02,0x02,0x02,0x02,0x0E}, /* ']' */
    {0x04,0x0A,0x11,0x00,0x00,0x00,0x00}, /* '^' */
    {0x00,0x00,0x00,0x00,0x00,0x00,0x1F}, /* '_' */
    {0x08,0x04,0x02,0x00,0x00,0x00,0x00}, /* '`' */
    {0x00,0x00,0x0E,0x01,0x0F,0x11,0x0F}, /* 'a' */
    {0x10,0x10,0x1E,0x11,0x11,0x11,0x1E}, /* 'b' */
    {0x00,0x00,0x0E,0x11,0x10,0x11,0x0E}, /* 'c' */
    {0x01,0x01,0x0F,0x11,0x11,0x11,0x0F}, /* 'd' */
    {0x00,0x00,0x0E,0x11,0x1F,0x10,0x0E}, /* 'e' */
    {0x06,0x09,0x08,0x1C,0x08,0x08,0x08}, /* 'f' */
    {0x00,0x0F,0x11,0x11,0x0F,0x01,0x0E}, /* 'g' */
    {0x10,0x10,0x16,0x19,0x11,0x11,0x11}, /* 'h' */
    {0x04,0x00,0x0C,0x04,0x04,0x04,0x0E}, /* 'i' */
    {0x02,0x00,0x06,0x02,0x02,0x12,0x0C}, /* 'j' */
    {0x10,0x10,0x12,0x14,0x18,0x14,0x12}, /* 'k' */
    {0x0C,0x04,0x04,0x04,0x04,0x04,0x0E}, /* 'l' */
    {0x00,0x00,0x1A,0x15,0x15,0x11,0x11}, /* 'm' */
    {0x00,0x00,0x16,0x19,0x11,0x11,0x11}, /* 'n' */
    {0x00,0x00,0x0E,0x11,0x11,0x11,0x0E}, /* 'o' */
    {0x00,0x00,0x1E,0x11,0x1E,0x10,0x10}, /* 'p' */
    {0x00,0x00,0x0F,0x11,0x0F,0x01,0x01}, /* 'q' */
    {0x00,0x00,0x16,0x19,0x10,0x10,0x10}, /* 'r' */
    {0x00,0x00,0x0F,0x10,0x0E,0x01,0x1E}, /* 's' */
    {0x08,0x08,0x1C,0x08,0x08,0x09,0x06}, /* 't' */
    {0x00,0x00,0x11,0x11,0x11,0x13,0x0D}, /* 'u' */
    {0x00,0x00,0x11,0x11,0x11,0x0A,0x04}, /* 'v' */
    {0x00,0x00,0x11,0x11,0x15,0x15,0x0A}, /* 'w' */
    {0x00,0x00,0x11,0x0A,0x04,0x0A,0x11}, /* 'x' */
    {0x00,0x00,0x11,0x11,0x0F,0x01,0x0E}, /* 'y' */
    {0x00,0x00,0x1F,0x02,0x04,0x08,0x1F}, /* 'z' */
    {0x02,0x04,0x04,0x08,0x04,0x04,0x02}, /* '{' */
    {0x04,0x04,0x04,0x04,0x04,0x04,0x04}, /* '|' */
    {0x08,0x04,0x04,0x02,0x04,0x04,0x08}, /* '}' */
    {0x00,0x08,0x15,0x02,0x00,0x00,0x00}, /* '~' */
};

static const char *UI_WGSL =
"struct Globals {\n"
"  width: f32,\n"
"  height: f32,\n"
"  prim_count: u32,\n"
"  span_count: u32,\n"
"};\n"
"struct Prim {\n"
"  rect: vec4<f32>,\n"
"  fill: vec4<f32>,\n"
"  fill2: vec4<f32>,\n"
"  border: vec4<f32>,\n"
"  params: vec4<f32>,\n"
"};\n"
"struct TextSpan {\n"
"  pos: vec4<f32>,\n"
"  color: vec4<f32>,\n"
"  span_info: vec4<u32>,\n"
"};\n"
"@group(0) @binding(0) var<uniform> globals: Globals;\n"
"@group(0) @binding(1) var<storage, read> prims: array<Prim>;\n"
"@group(0) @binding(2) var<storage, read> spans: array<TextSpan>;\n"
"@group(0) @binding(3) var<storage, read> chars: array<u32>;\n"
"@group(0) @binding(4) var<storage, read> font_rows: array<u32>;\n"
"\n"
"struct VsOut {\n"
"  @builtin(position) pos: vec4<f32>,\n"
"};\n"
"@vertex\n"
"fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {\n"
"  var p = array<vec2<f32>, 3>(\n"
"    vec2<f32>(-1.0, -1.0),\n"
"    vec2<f32>(3.0, -1.0),\n"
"    vec2<f32>(-1.0, 3.0)\n"
"  );\n"
"  var out: VsOut;\n"
"  out.pos = vec4<f32>(p[idx], 0.0, 1.0);\n"
"  return out;\n"
"}\n"
"\n"
"fn sd_round_rect(pt: vec2<f32>, rect: vec4<f32>, r_in: f32) -> f32 {\n"
"  let half_sz = rect.zw * 0.5;\n"
"  let center = rect.xy + half_sz;\n"
"  let r = min(r_in, min(half_sz.x, half_sz.y));\n"
"  let q = abs(pt - center) - (half_sz - vec2<f32>(r, r));\n"
"  return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;\n"
"}\n"
"\n"
"fn blend_over(dst: vec3<f32>, src: vec3<f32>, alpha: f32) -> vec3<f32> {\n"
"  return dst * (1.0 - alpha) + src * alpha;\n"
"}\n"
"\n"
"@fragment\n"
"fn fs_main(@builtin(position) frag_pos: vec4<f32>) -> @location(0) vec4<f32> {\n"
"  let pt = frag_pos.xy;\n"
"  let res = vec2<f32>(globals.width, globals.height);\n"
"  let uv = pt / res;\n"
"  // Subtle dark slate backdrop with pink-red ambient glow matching the ES icon\n"
"  var col = mix(vec3<f32>(0.055, 0.075, 0.125), vec3<f32>(0.032, 0.044, 0.082), uv.y);\n"
"  let glow1 = exp(-distance(uv, vec2<f32>(0.18, 0.22)) * 3.2) * 0.18;\n"
"  let glow2 = exp(-distance(uv, vec2<f32>(0.85, 0.78)) * 3.6) * 0.10;\n"
"  col = col + vec3<f32>(0.957, 0.247, 0.369) * glow1 + vec3<f32>(0.22, 0.56, 0.96) * glow2;\n"
"\n"
"  let pcount = globals.prim_count;\n"
"  for (var i: u32 = 0u; i < pcount; i = i + 1u) {\n"
"    let pr = prims[i];\n"
"    let kind = pr.params.z;\n"
"    let rad = pr.params.x;\n"
"    let bw = pr.params.y;\n"
"    let sh = pr.params.w;\n"
"    // Soft drop shadow\n"
"    if (sh > 0.5) {\n"
"      let ds = sd_round_rect(pt - vec2<f32>(0.0, sh * 0.35), pr.rect, rad);\n"
"      let sa = smoothstep(sh, 0.0, ds) * 0.28;\n"
"      if (sa > 0.001) {\n"
"        col = blend_over(col, vec3<f32>(0.0, 0.0, 0.0), sa);\n"
"      }\n"
"    }\n"
"    let d = sd_round_rect(pt, pr.rect, rad);\n"
"    if (d < 1.5) {\n"
"      var fill_rgb = pr.fill.rgb;\n"
"      if (kind > 0.5 && kind < 1.5) {\n"
"        let t = clamp((pt.x - pr.rect.x) / max(pr.rect.z, 1.0) * 0.65 + (pt.y - pr.rect.y) / max(pr.rect.w, 1.0) * 0.35, 0.0, 1.0);\n"
"        fill_rgb = mix(pr.fill.rgb, pr.fill2.rgb, t);\n"
"      }\n"
"      let fill_a = clamp(0.5 - d, 0.0, 1.0) * pr.fill.a;\n"
"      col = blend_over(col, fill_rgb, fill_a);\n"
"      if (bw > 0.01 && pr.border.a > 0.001) {\n"
"        let bd = abs(d + bw * 0.5) - bw * 0.5;\n"
"        let ba = clamp(0.5 - bd, 0.0, 1.0) * pr.border.a;\n"
"        col = blend_over(col, pr.border.rgb, ba);\n"
"      }\n"
"    }\n"
"  }\n"
"\n"
"  let scount = globals.span_count;\n"
"  for (var s: u32 = 0u; s < scount; s = s + 1u) {\n"
"    let sp = spans[s];\n"
"    let sc = sp.pos.z;\n"
"    let clen = sp.span_info.y;\n"
"    let cw = 6.0 * sc;\n"
"    let ch = 7.0 * sc;\n"
"    let lx = pt.x - sp.pos.x;\n"
"    let ly = pt.y - sp.pos.y;\n"
"    if (lx >= 0.0 && ly >= 0.0 && ly < ch && lx < f32(clen) * cw) {\n"
"      let ci = u32(lx / cw);\n"
"      if (ci < clen) {\n"
"        let px_in = lx - f32(ci) * cw;\n"
"        let gx = u32(px_in / sc);\n"
"        let gy = u32(ly / sc);\n"
"        if (gx < 5u && gy < 7u) {\n"
"          let ascii = chars[sp.span_info.x + ci];\n"
"          if (ascii >= 32u && ascii <= 126u) {\n"
"            let row_bits = font_rows[(ascii - 32u) * 7u + gy];\n"
"            let mask = 1u << (4u - gx);\n"
"            if ((row_bits & mask) != 0u) {\n"
"              col = blend_over(col, sp.color.rgb, sp.color.a);\n"
"            }\n"
"          }\n"
"        }\n"
"      }\n"
"    }\n"
"  }\n"
"  return vec4<f32>(col, 1.0);\n"
"}\n";

typedef struct {
    int done;
    WGPURequestAdapterStatus status;
    WGPUAdapter adapter;
} AdapterReqState;

typedef struct {
    int done;
    WGPURequestDeviceStatus status;
    WGPUDevice device;
} DeviceReqState;

typedef struct {
    int done;
    WGPUMapAsyncStatus status;
} MapReqState;

static void on_adapter(WGPURequestAdapterStatus status, WGPUAdapter adapter, WGPUStringView msg, void *ud1, void *ud2) {
    (void)msg; (void)ud2;
    AdapterReqState *st = (AdapterReqState *)ud1;
    st->status = status;
    st->adapter = adapter;
    st->done = 1;
}

static void on_device(WGPURequestDeviceStatus status, WGPUDevice device, WGPUStringView msg, void *ud1, void *ud2) {
    (void)msg; (void)ud2;
    DeviceReqState *st = (DeviceReqState *)ud1;
    st->status = status;
    st->device = device;
    st->done = 1;
}

static void on_map(WGPUMapAsyncStatus status, WGPUStringView msg, void *ud1, void *ud2) {
    (void)msg; (void)ud2;
    MapReqState *st = (MapReqState *)ud1;
    st->status = status;
    st->done = 1;
}

static WGPUStringView sv(const char *s) {
    WGPUStringView v;
    v.data = s;
    v.length = s ? strlen(s) : 0;
    return v;
}

int32_t wgpu_ui_init(int32_t width, int32_t height) {
    if (width <= 0 || height <= 0) return -1;
    g_width = width;
    g_height = height;
    g_bytes_per_row = (uint32_t)(((width * 4) + 255) & ~255);

    g_instance = wgpuCreateInstance(NULL);
    if (!g_instance) return -2;

    AdapterReqState ast;
    memset(&ast, 0, sizeof(ast));
    WGPURequestAdapterOptions aopts;
    memset(&aopts, 0, sizeof(aopts));
    WGPURequestAdapterCallbackInfo acb;
    memset(&acb, 0, sizeof(acb));
    acb.mode = WGPUCallbackMode_AllowSpontaneous;
    acb.callback = on_adapter;
    acb.userdata1 = &ast;
    wgpuInstanceRequestAdapter(g_instance, &aopts, acb);
    if (!ast.done || ast.status != WGPURequestAdapterStatus_Success || !ast.adapter) return -3;
    g_adapter = ast.adapter;

    WGPUAdapterInfo info;
    memset(&info, 0, sizeof(info));
    if (wgpuAdapterGetInfo(g_adapter, &info) == WGPUStatus_Success) {
        size_t n = info.device.length;
        if (n >= sizeof(g_adapter_name)) n = sizeof(g_adapter_name) - 1;
        if (info.device.data && n > 0) {
            memcpy(g_adapter_name, info.device.data, n);
            g_adapter_name[n] = '\0';
        }
        wgpuAdapterInfoFreeMembers(info);
    }

    DeviceReqState dst;
    memset(&dst, 0, sizeof(dst));
    WGPUDeviceDescriptor ddesc;
    memset(&ddesc, 0, sizeof(ddesc));
    WGPURequestDeviceCallbackInfo dcb;
    memset(&dcb, 0, sizeof(dcb));
    dcb.mode = WGPUCallbackMode_AllowSpontaneous;
    dcb.callback = on_device;
    dcb.userdata1 = &dst;
    wgpuAdapterRequestDevice(g_adapter, &ddesc, dcb);
    if (!dst.done || dst.status != WGPURequestDeviceStatus_Success || !dst.device) return -4;
    g_device = dst.device;
    g_queue = wgpuDeviceGetQueue(g_device);
    if (!g_queue) return -5;

    /* Create shader module from WGSL */
    WGPUShaderSourceWGSL wgsl;
    memset(&wgsl, 0, sizeof(wgsl));
    wgsl.chain.sType = WGPUSType_ShaderSourceWGSL;
    wgsl.code = sv(UI_WGSL);
    WGPUShaderModuleDescriptor smd;
    memset(&smd, 0, sizeof(smd));
    smd.nextInChain = &wgsl.chain;
    smd.label = sv("eris_ui_wgsl");
    g_shader = wgpuDeviceCreateShaderModule(g_device, &smd);
    if (!g_shader) return -6;

    /* Buffers */
    WGPUBufferDescriptor bdesc;
    memset(&bdesc, 0, sizeof(bdesc));
    bdesc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    bdesc.size = sizeof(GpuGlobals);
    g_globals_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);

    bdesc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    bdesc.size = sizeof(g_prims);
    g_prims_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);

    bdesc.size = sizeof(g_spans);
    g_spans_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);

    bdesc.size = sizeof(g_chars);
    g_chars_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);

    uint32_t font_u32[95 * 7];
    for (int i = 0; i < 95; i++) {
        for (int r = 0; r < 7; r++) {
            font_u32[i * 7 + r] = (uint32_t)FONT_5X7[i][r];
        }
    }
    bdesc.size = sizeof(font_u32);
    g_font_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);
    wgpuQueueWriteBuffer(g_queue, g_font_buf, 0, font_u32, sizeof(font_u32));

    bdesc.usage = WGPUBufferUsage_CopyDst | WGPUBufferUsage_MapRead;
    bdesc.size = (uint64_t)g_bytes_per_row * (uint64_t)g_height;
    g_read_buf = wgpuDeviceCreateBuffer(g_device, &bdesc);

    /* Bind group layout & bind group */
    WGPUBindGroupLayoutEntry bgle[5];
    memset(bgle, 0, sizeof(bgle));
    for (uint32_t i = 0; i < 5; i++) {
        bgle[i].binding = i;
        bgle[i].visibility = WGPUShaderStage_Fragment;
        bgle[i].buffer.type = (i == 0) ? WGPUBufferBindingType_Uniform : WGPUBufferBindingType_ReadOnlyStorage;
    }
    WGPUBindGroupLayoutDescriptor bgld;
    memset(&bgld, 0, sizeof(bgld));
    bgld.entryCount = 5;
    bgld.entries = bgle;
    g_bgl = wgpuDeviceCreateBindGroupLayout(g_device, &bgld);

    WGPUBindGroupEntry bge[5];
    memset(bge, 0, sizeof(bge));
    WGPUBuffer bufs[5] = { g_globals_buf, g_prims_buf, g_spans_buf, g_chars_buf, g_font_buf };
    uint64_t sizes[5] = { sizeof(GpuGlobals), sizeof(g_prims), sizeof(g_spans), sizeof(g_chars), sizeof(font_u32) };
    for (uint32_t i = 0; i < 5; i++) {
        bge[i].binding = i;
        bge[i].buffer = bufs[i];
        bge[i].offset = 0;
        bge[i].size = sizes[i];
    }
    WGPUBindGroupDescriptor bgd;
    memset(&bgd, 0, sizeof(bgd));
    bgd.layout = g_bgl;
    bgd.entryCount = 5;
    bgd.entries = bge;
    g_bg = wgpuDeviceCreateBindGroup(g_device, &bgd);

    WGPUPipelineLayoutDescriptor pld;
    memset(&pld, 0, sizeof(pld));
    pld.bindGroupLayoutCount = 1;
    pld.bindGroupLayouts = &g_bgl;
    g_pl = wgpuDeviceCreatePipelineLayout(g_device, &pld);

    WGPUColorTargetState cts;
    memset(&cts, 0, sizeof(cts));
    cts.format = WGPUTextureFormat_RGBA8Unorm;
    cts.writeMask = WGPUColorWriteMask_All;

    WGPUFragmentState fs;
    memset(&fs, 0, sizeof(fs));
    fs.module = g_shader;
    fs.entryPoint = sv("fs_main");
    fs.targetCount = 1;
    fs.targets = &cts;

    WGPURenderPipelineDescriptor rpd;
    memset(&rpd, 0, sizeof(rpd));
    rpd.layout = g_pl;
    rpd.vertex.module = g_shader;
    rpd.vertex.entryPoint = sv("vs_main");
    rpd.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    rpd.multisample.count = 1;
    rpd.multisample.mask = 0xFFFFFFFFu;
    rpd.fragment = &fs;
    g_pipeline = wgpuDeviceCreateRenderPipeline(g_device, &rpd);
    if (!g_pipeline) return -7;

    WGPUTextureDescriptor td;
    memset(&td, 0, sizeof(td));
    td.usage = WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc;
    td.dimension = WGPUTextureDimension_2D;
    td.size.width = (uint32_t)g_width;
    td.size.height = (uint32_t)g_height;
    td.size.depthOrArrayLayers = 1;
    td.format = WGPUTextureFormat_RGBA8Unorm;
    td.mipLevelCount = 1;
    td.sampleCount = 1;
    g_texture = wgpuDeviceCreateTexture(g_device, &td);
    if (!g_texture) return -8;

    WGPUTextureViewDescriptor tvd;
    memset(&tvd, 0, sizeof(tvd));
    tvd.format = WGPUTextureFormat_RGBA8Unorm;
    tvd.dimension = WGPUTextureViewDimension_2D;
    tvd.baseMipLevel = 0;
    tvd.mipLevelCount = 1;
    tvd.baseArrayLayer = 0;
    tvd.arrayLayerCount = 1;
    g_tex_view = wgpuTextureCreateView(g_texture, &tvd);
    if (!g_tex_view) return -9;

    wgpu_ui_clear_commands();
    return 0;
}

const char *wgpu_ui_adapter_name(void) {
    return g_adapter_name;
}

void wgpu_ui_print_adapter(void) {
    printf("wgpu_adapter: %s\n", g_adapter_name);
    fflush(stdout);
}

void wgpu_ui_clear_commands(void) {
    g_prim_count = 0;
    g_span_count = 0;
    g_char_count = 0;
}

void wgpu_ui_add_rect(
    double x, double y, double w, double h,
    double r, double g, double b, double a,
    double r2, double g2, double b2, double a2,
    double br, double bg, double bb, double ba,
    double radius, double border_w, double kind, double shadow_blur
) {
    if (g_prim_count >= MAX_PRIMS) return;
    GpuPrim *p = &g_prims[g_prim_count++];
    p->x = (float)x; p->y = (float)y; p->w = (float)w; p->h = (float)h;
    p->r = (float)r; p->g = (float)g; p->b = (float)b; p->a = (float)a;
    p->r2 = (float)r2; p->g2 = (float)g2; p->b2 = (float)b2; p->a2 = (float)a2;
    p->br = (float)br; p->bg = (float)bg; p->bb = (float)bb; p->ba = (float)ba;
    p->radius = (float)radius; p->border_w = (float)border_w;
    p->kind = (float)kind; p->shadow_blur = (float)shadow_blur;
}

void wgpu_ui_add_text(
    double x, double y, const char *text,
    double scale, double r, double g, double b, double a
) {
    if (!text || g_span_count >= MAX_SPANS) return;
    size_t n = strlen(text);
    if (n == 0) return;
    if (g_char_count + n > MAX_CHARS) return;
    GpuTextSpan *sp = &g_spans[g_span_count++];
    sp->x = (float)x; sp->y = (float)y; sp->scale = (float)scale; sp->pad0 = 0.0f;
    sp->r = (float)r; sp->g = (float)g; sp->b = (float)b; sp->a = (float)a;
    sp->char_start = g_char_count;
    sp->char_len = (uint32_t)n;
    sp->pad1 = 0; sp->pad2 = 0;
    for (size_t i = 0; i < n; i++) {
        g_chars[g_char_count++] = (uint32_t)(unsigned char)text[i];
    }
}

int32_t wgpu_ui_render_and_read(void) {
    if (!g_device) return -1;
    int32_t need = g_width * g_height * 4;
    if (!g_rgba_out || g_rgba_len < need) {
        free(g_rgba_out);
        g_rgba_out = (uint8_t *)malloc((size_t)need);
        if (!g_rgba_out) {
            g_rgba_len = 0;
            return -4;
        }
        g_rgba_len = need;
    }

    GpuGlobals gl;
    gl.width = (float)g_width;
    gl.height = (float)g_height;
    gl.prim_count = g_prim_count;
    gl.span_count = g_span_count;
    wgpuQueueWriteBuffer(g_queue, g_globals_buf, 0, &gl, sizeof(gl));
    if (g_prim_count > 0) {
        wgpuQueueWriteBuffer(g_queue, g_prims_buf, 0, g_prims, g_prim_count * sizeof(GpuPrim));
    }
    if (g_span_count > 0) {
        wgpuQueueWriteBuffer(g_queue, g_spans_buf, 0, g_spans, g_span_count * sizeof(GpuTextSpan));
    }
    if (g_char_count > 0) {
        wgpuQueueWriteBuffer(g_queue, g_chars_buf, 0, g_chars, g_char_count * sizeof(uint32_t));
    }

    WGPUCommandEncoder enc = wgpuDeviceCreateCommandEncoder(g_device, NULL);
    WGPURenderPassColorAttachment ca;
    memset(&ca, 0, sizeof(ca));
    ca.view = g_tex_view;
    ca.loadOp = WGPULoadOp_Clear;
    ca.storeOp = WGPUStoreOp_Store;
    ca.depthSlice = WGPU_DEPTH_SLICE_UNDEFINED;
    ca.clearValue.r = 0.05;
    ca.clearValue.g = 0.07;
    ca.clearValue.b = 0.12;
    ca.clearValue.a = 1.0;

    WGPURenderPassDescriptor rpd;
    memset(&rpd, 0, sizeof(rpd));
    rpd.colorAttachmentCount = 1;
    rpd.colorAttachments = &ca;

    WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(enc, &rpd);
    wgpuRenderPassEncoderSetPipeline(pass, g_pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, g_bg, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);

    WGPUTexelCopyTextureInfo src_tex;
    memset(&src_tex, 0, sizeof(src_tex));
    src_tex.texture = g_texture;
    src_tex.aspect = WGPUTextureAspect_All;

    WGPUTexelCopyBufferInfo dst_buf;
    memset(&dst_buf, 0, sizeof(dst_buf));
    dst_buf.buffer = g_read_buf;
    dst_buf.layout.offset = 0;
    dst_buf.layout.bytesPerRow = g_bytes_per_row;
    dst_buf.layout.rowsPerImage = (uint32_t)g_height;

    WGPUExtent3D ext;
    ext.width = (uint32_t)g_width;
    ext.height = (uint32_t)g_height;
    ext.depthOrArrayLayers = 1;
    wgpuCommandEncoderCopyTextureToBuffer(enc, &src_tex, &dst_buf, &ext);

    WGPUCommandBuffer cmd = wgpuCommandEncoderFinish(enc, NULL);
    wgpuCommandEncoderRelease(enc);
    wgpuQueueSubmit(g_queue, 1, &cmd);
    wgpuCommandBufferRelease(cmd);

    MapReqState mst;
    memset(&mst, 0, sizeof(mst));
    WGPUBufferMapCallbackInfo mcb;
    memset(&mcb, 0, sizeof(mcb));
    mcb.mode = WGPUCallbackMode_AllowSpontaneous;
    mcb.callback = on_map;
    mcb.userdata1 = &mst;
    wgpuBufferMapAsync(g_read_buf, WGPUMapMode_Read, 0, (uint64_t)g_bytes_per_row * (uint64_t)g_height, mcb);
    wgpuDevicePoll(g_device, 1, NULL);
    if (!mst.done || mst.status != WGPUMapAsyncStatus_Success) return -2;

    const uint8_t *mapped = (const uint8_t *)wgpuBufferGetConstMappedRange(
        g_read_buf, 0, (uint64_t)g_bytes_per_row * (uint64_t)g_height
    );
    if (!mapped) {
        wgpuBufferUnmap(g_read_buf);
        return -3;
    }
    for (int32_t y = 0; y < g_height; y++) {
        memcpy(g_rgba_out + (size_t)y * (size_t)(g_width * 4),
               mapped + (size_t)y * (size_t)g_bytes_per_row,
               (size_t)(g_width * 4));
    }
    wgpuBufferUnmap(g_read_buf);
    return 0;
}

int32_t wgpu_ui_read_u8(int32_t idx) {
    if (!g_rgba_out || idx < 0 || idx >= g_rgba_len) return 0;
    return (int32_t)g_rgba_out[idx];
}

void wgpu_ui_shutdown(void) {
    free(g_rgba_out);
    g_rgba_out = NULL;
    g_rgba_len = 0;
    if (g_tex_view) { wgpuTextureViewRelease(g_tex_view); g_tex_view = NULL; }
    if (g_texture) { wgpuTextureRelease(g_texture); g_texture = NULL; }
    if (g_pipeline) { wgpuRenderPipelineRelease(g_pipeline); g_pipeline = NULL; }
    if (g_pl) { wgpuPipelineLayoutRelease(g_pl); g_pl = NULL; }
    if (g_bg) { wgpuBindGroupRelease(g_bg); g_bg = NULL; }
    if (g_bgl) { wgpuBindGroupLayoutRelease(g_bgl); g_bgl = NULL; }
    if (g_read_buf) { wgpuBufferRelease(g_read_buf); g_read_buf = NULL; }
    if (g_font_buf) { wgpuBufferRelease(g_font_buf); g_font_buf = NULL; }
    if (g_chars_buf) { wgpuBufferRelease(g_chars_buf); g_chars_buf = NULL; }
    if (g_spans_buf) { wgpuBufferRelease(g_spans_buf); g_spans_buf = NULL; }
    if (g_prims_buf) { wgpuBufferRelease(g_prims_buf); g_prims_buf = NULL; }
    if (g_globals_buf) { wgpuBufferRelease(g_globals_buf); g_globals_buf = NULL; }
    if (g_shader) { wgpuShaderModuleRelease(g_shader); g_shader = NULL; }
    if (g_queue) { wgpuQueueRelease(g_queue); g_queue = NULL; }
    if (g_device) { wgpuDeviceRelease(g_device); g_device = NULL; }
    if (g_adapter) { wgpuAdapterRelease(g_adapter); g_adapter = NULL; }
    if (g_instance) { wgpuInstanceRelease(g_instance); g_instance = NULL; }
}
