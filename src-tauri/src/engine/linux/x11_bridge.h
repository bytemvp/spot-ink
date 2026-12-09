#ifndef SPOTINK_X11_BRIDGE_H
#define SPOTINK_X11_BRIDGE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    uint32_t output_id;
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
    float dpi_scale;
    uint8_t is_primary;
    char name[128];
} SpotInkX11Monitor;

typedef struct {
    uint64_t window_id;
    int32_t width;
    int32_t height;
    char title[256];
    char process_name[128];
} SpotInkX11WindowInfo;

typedef struct {
    int32_t kind;        // 0=None, 1=MouseDown(L), 2=MouseMove, 3=MouseUp(L), 4=RightUp, 5=Wheel, 6=Hotkey, 7=RawWheel, 8=RegionChanged, 9=LiveOutputClosed, 10=MonitorChanged
    int32_t x;
    int32_t y;
    int32_t w;
    int32_t h;
    int32_t delta;
    uint32_t keysym;
    uint32_t modifiers;  // bit0=Shift, bit1=Ctrl, bit2=Alt, bit3=Super
} SpotInkX11Event;

void *spotink_x11_init(void);
void spotink_x11_shutdown(void *ctx);
void *spotink_x11_display_ptr(void *ctx);
int32_t spotink_x11_screen(void *ctx);
int32_t spotink_x11_connection_fd(void *ctx);

uint32_t spotink_x11_enumerate_monitors(void *ctx, SpotInkX11Monitor *out_list, uint32_t cap);
void spotink_x11_cursor_pos(
    void *ctx,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h,
    float *out_nx,
    float *out_ny
);

uint64_t spotink_x11_overlay_create(
    void *ctx,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint64_t *out_visual_id
);
void spotink_x11_overlay_set_geometry(void *ctx, int32_t x, int32_t y, int32_t w, int32_t h);
void spotink_x11_overlay_set_click_through(void *ctx, uint8_t click_through);
void spotink_x11_overlay_set_click_through_with_hole(
    void *ctx,
    uint8_t click_through,
    int32_t hole_x,
    int32_t hole_y,
    int32_t hole_w,
    int32_t hole_h
);
void spotink_x11_overlay_set_visible(void *ctx, uint8_t visible);
uint8_t spotink_x11_has_compositor(void *ctx);
uint8_t spotink_x11_overlay_present_bgra(void *ctx, const uint8_t *bgra, uint32_t w, uint32_t h);
uint8_t spotink_x11_live_output_present_bgra(void *ctx, const uint8_t *bgra, uint32_t w, uint32_t h);
void spotink_x11_raise_self_ui_windows(void *ctx);

uint64_t spotink_x11_region_create(
    void *ctx,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h
);
void spotink_x11_region_update(
    void *ctx,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h
);
void spotink_x11_region_destroy(void *ctx);

uint64_t spotink_x11_live_output_create(
    void *ctx,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint64_t *out_visual_id
);
void spotink_x11_live_output_get_state(
    void *ctx,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t *out_minimized
);
void spotink_x11_live_output_send_to_bottom(void *ctx);
void spotink_x11_live_output_reset_position(void *ctx, int32_t x, int32_t y, int32_t w, int32_t h);
void spotink_x11_live_output_adapt_size(
    void *ctx,
    uint32_t w,
    uint32_t h,
    int32_t work_x,
    int32_t work_y,
    int32_t work_w,
    int32_t work_h
);
void spotink_x11_live_output_ensure_unminimized_at_bottom(void *ctx);
void spotink_x11_live_output_destroy(void *ctx);

void spotink_x11_ungrab_all_hotkeys(void *ctx);
uint8_t spotink_x11_grab_hotkey(void *ctx, uint32_t keysym, uint32_t modifiers);

uint32_t spotink_x11_enumerate_windows(void *ctx, SpotInkX11WindowInfo *out_list, uint32_t cap);
uint8_t spotink_x11_get_window_bounds(
    void *ctx,
    uint64_t win_id,
    int32_t *out_x,
    int32_t *out_y,
    int32_t *out_w,
    int32_t *out_h
);
uint8_t spotink_x11_capture_region(
    void *ctx,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint8_t *out_bgra,
    uint32_t cap_bytes
);
uint8_t spotink_x11_capture_window(
    void *ctx,
    uint64_t win_id,
    uint8_t *out_bgra,
    uint32_t cap_bytes,
    uint32_t *out_w,
    uint32_t *out_h
);

uint8_t spotink_x11_poll_event(void *ctx, SpotInkX11Event *out_ev);

#ifdef __cplusplus
}
#endif

#endif // SPOTINK_X11_BRIDGE_H
