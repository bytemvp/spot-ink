#ifndef SPOTINK_MAC_NATIVE_BRIDGE_H
#define SPOTINK_MAC_NATIVE_BRIDGE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    uint32_t display_id;
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
    float dpi_scale;
    uint8_t is_primary;
    char name[128];
} SpotInkMacMonitor;

typedef struct {
    uint32_t window_id;
    int32_t width;
    int32_t height;
    char title[256];
    char process_name[128];
} SpotInkMacWindowInfo;

typedef struct {
    int32_t kind;        // 0=LDown, 1=Move, 2=LUp, 3=RUp, 4=Wheel
    float x_px;
    float y_px;
    float wheel_delta;
    uint32_t modifiers;  // bit0=Shift, bit1=Ctrl, bit2=Option, bit3=Cmd
} SpotInkMacMouseEvent;

typedef struct {
    uint16_t keycode;
    uint32_t modifiers;  // bit0=Shift, bit1=Ctrl, bit2=Option, bit3=Cmd
} SpotInkMacHotkeySpec;

typedef void (*SpotInkMouseCb)(void *ctx, SpotInkMacMouseEvent ev);
typedef void (*SpotInkRegionCb)(void *ctx, int32_t x, int32_t y, int32_t w, int32_t h);
typedef void (*SpotInkLiveOutputClosedCb)(void *ctx);
typedef void (*SpotInkFrameCb)(
    void *ctx,
    uint32_t width,
    uint32_t height,
    const uint8_t *bgra,
    uint32_t stride,
    uint8_t is_window
);
typedef uint8_t (*SpotInkHotkeyCb)(void *ctx, uint16_t keycode, uint32_t modifiers);
typedef uint8_t (*SpotInkWheelHookCb)(void *ctx, int32_t delta_steps, uint32_t modifiers);
typedef void (*SpotInkCarbonHotkeyCb)(void *ctx, uint32_t index);
typedef void (*SpotInkPermCb)(void *ctx);

// Permissions
uint8_t spotink_mac_check_screen_recording(void);
uint8_t spotink_mac_request_screen_recording(void);
uint8_t spotink_mac_check_accessibility(void);

// Monitors & cursor
uint32_t spotink_mac_enumerate_monitors(SpotInkMacMonitor *out_list, uint32_t cap);
void spotink_mac_cursor_norm(
    uint32_t display_id,
    float *out_nx,
    float *out_ny
);

// Toolbar configuration, hover cursor & floating tooltip
void spotink_mac_configure_toolbar_window(void *ns_window_ptr);
void spotink_mac_set_toolbar_cursor(void *ns_window_ptr, int32_t kind);
void spotink_mac_show_toolbar_tooltip(
    void *ns_window_ptr,
    const char *utf8_text,
    double x_pt,
    double y_pt,
    double w_pt,
    double h_pt,
    uint8_t is_dark
);
void spotink_mac_hide_toolbar_tooltip(void);

// Overlay panel
void *spotink_mac_overlay_create(
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    SpotInkMouseCb cb,
    void *ctx
);
void *spotink_mac_overlay_metal_layer(void *handle);
void spotink_mac_overlay_set_frame(
    void *handle,
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale
);
void spotink_mac_overlay_set_click_through(void *handle, uint8_t click_through);
void spotink_mac_overlay_set_exclude_from_capture(void *handle, uint8_t exclude);
void spotink_mac_overlay_destroy(void *handle);

// Region frame panel
void *spotink_mac_region_create(
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h,
    SpotInkRegionCb cb,
    void *ctx
);
void spotink_mac_region_update(
    void *handle,
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h
);
void spotink_mac_region_destroy(void *handle);

// Live output window
void *spotink_mac_live_output_create(
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    SpotInkLiveOutputClosedCb cb,
    void *ctx
);
void *spotink_mac_live_output_metal_layer(void *handle);
void spotink_mac_live_output_get_size_px(
    void *handle,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t *out_minimized
);
void spotink_mac_live_output_send_to_bottom(void *handle);
void spotink_mac_live_output_reset_position(
    void *handle,
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale
);
void spotink_mac_live_output_adapt_size(
    void *handle,
    int32_t content_w_px,
    int32_t content_h_px,
    float dpi_scale
);
void spotink_mac_live_output_destroy(void *handle);

// Window enumeration & ScreenCaptureKit streaming
uint32_t spotink_mac_enumerate_windows(SpotInkMacWindowInfo *out_list, uint32_t cap);
uint8_t spotink_mac_get_window_bounds_px(
    uint32_t window_id,
    float dpi_scale,
    int32_t *out_x,
    int32_t *out_y,
    int32_t *out_w,
    int32_t *out_h
);
void *spotink_mac_capture_start_display(
    uint32_t display_id,
    uint32_t width_px,
    uint32_t height_px,
    SpotInkFrameCb cb,
    void *ctx
);
void *spotink_mac_capture_start_window(
    uint32_t window_id,
    SpotInkFrameCb cb,
    void *ctx
);
void spotink_mac_capture_stop(void *handle);

// CGEventTap & Carbon global hotkeys + mouse wheel hook
void spotink_mac_register_carbon_hotkeys(
    const SpotInkMacHotkeySpec *specs,
    uint32_t count,
    uint8_t *out_registered,
    SpotInkCarbonHotkeyCb cb,
    void *ctx
);
void spotink_mac_unregister_carbon_hotkeys(void);
void *spotink_mac_event_tap_start(
    SpotInkHotkeyCb hk_cb,
    SpotInkWheelHookCb wheel_cb,
    SpotInkPermCb perm_cb,
    void *ctx
);
void spotink_mac_event_tap_stop(void *handle);

#ifdef __cplusplus
}
#endif

#endif // SPOTINK_MAC_NATIVE_BRIDGE_H
