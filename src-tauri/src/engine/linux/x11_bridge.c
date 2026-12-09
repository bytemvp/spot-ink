#define _POSIX_C_SOURCE 200809L

#include "x11_bridge.h"

#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/cursorfont.h>
#include <X11/extensions/XInput2.h>
#include <X11/extensions/XShm.h>
#include <X11/extensions/Xcomposite.h>
#include <X11/extensions/Xrandr.h>
#include <X11/extensions/Xrender.h>
#include <X11/extensions/shape.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ipc.h>
#include <sys/shm.h>
#include <unistd.h>

typedef struct {
    unsigned int keycode;
    unsigned int x11_mask;
} GrabbedKeyRecord;

typedef enum {
    RF_NONE = 0,
    RF_MOVE,
    RF_L,
    RF_R,
    RF_T,
    RF_B,
    RF_TL,
    RF_TR,
    RF_BL,
    RF_BR
} RegionDragKind;

typedef struct {
    Display *dpy;
    int screen;
    Window root;

    Visual *argb_visual;
    int argb_depth;
    Colormap argb_cmap;
    uint8_t has_argb_visual;

    Window overlay_win;
    GC overlay_gc;
    int32_t overlay_x;
    int32_t overlay_y;
    int32_t overlay_w;
    int32_t overlay_h;
    uint8_t overlay_click_through;

    Window region_win;
    GC region_gc;
    int32_t region_x;
    int32_t region_y;
    int32_t region_w;
    int32_t region_h;
    int32_t region_aspect;
    int32_t mon_x;
    int32_t mon_y;
    int32_t mon_w;
    int32_t mon_h;
    RegionDragKind rf_drag;
    int32_t rf_start_root_x;
    int32_t rf_start_root_y;
    int32_t rf_start_x;
    int32_t rf_start_y;
    int32_t rf_start_w;
    int32_t rf_start_h;

    Window live_win;
    GC live_gc;
    uint32_t live_w;
    uint32_t live_h;
    uint8_t live_minimized;

    Atom atom_wm_delete;
    Atom atom_wm_state;
    Atom atom_wm_state_hidden;
    Atom atom_wm_state_max_horz;
    Atom atom_wm_state_max_vert;
    Atom atom_wm_state_fullscreen;
    Atom atom_net_client_list;
    Atom atom_net_wm_name;
    Atom atom_utf8_string;
    Atom atom_net_wm_pid;

    int xi_opcode;
    int has_shm;
    int rr_event_base;
    int has_randr;

    GrabbedKeyRecord grabbed[64];
    size_t grabbed_count;

    uint64_t redirected_win;
} SpotInkX11Ctx;

static volatile int g_x11_error_flag = 0;

static int safe_x11_error_handler(Display *dpy, XErrorEvent *err) {
    (void)dpy;
    (void)err;
    g_x11_error_flag = 1;
    return 0;
}

static void safe_copy(char *dst, size_t cap, const char *src) {
    if (!dst || cap == 0) return;
    snprintf(dst, cap, "%s", src ? src : "");
}

static uint32_t mods_from_x11_state(unsigned int state) {
    uint32_t m = 0;
    if (state & ShiftMask) m |= 1u;
    if (state & ControlMask) m |= 2u;
    if (state & Mod1Mask) m |= 4u;
    if (state & Mod4Mask) m |= 8u;
    return m;
}

static unsigned int x11_mask_from_mods(uint32_t mods) {
    unsigned int m = 0;
    if (mods & 1u) m |= ShiftMask;
    if (mods & 2u) m |= ControlMask;
    if (mods & 4u) m |= Mod1Mask;
    if (mods & 8u) m |= Mod4Mask;
    return m;
}

static int find_argb_visual(Display *dpy, int screen, Visual **out_vis, int *out_depth, Colormap *out_cmap) {
    int count = 0;
    XVisualInfo tmpl;
    memset(&tmpl, 0, sizeof(tmpl));
    tmpl.screen = screen;
    tmpl.depth = 32;
    tmpl.class = TrueColor;

    XVisualInfo *list = XGetVisualInfo(dpy, VisualScreenMask | VisualDepthMask | VisualClassMask, &tmpl, &count);
    for (int i = 0; i < count; i++) {
        XRenderPictFormat *fmt = XRenderFindVisualFormat(dpy, list[i].visual);
        if (fmt && fmt->type == PictTypeDirect && fmt->direct.alphaMask > 0) {
            *out_vis = list[i].visual;
            *out_depth = list[i].depth;
            *out_cmap = XCreateColormap(dpy, RootWindow(dpy, screen), list[i].visual, AllocNone);
            XFree(list);
            return 1;
        }
    }
    if (list) XFree(list);
    *out_vis = DefaultVisual(dpy, screen);
    *out_depth = DefaultDepth(dpy, screen);
    *out_cmap = DefaultColormap(dpy, screen);
    return 0;
}

static float query_xft_dpi_scale(Display *dpy) {
    char *rm = XResourceManagerString(dpy);
    if (!rm) return 1.0f;
    const char *needle = "Xft.dpi:";
    const char *hit = strstr(rm, needle);
    if (!hit) return 1.0f;
    hit += strlen(needle);
    double dpi = strtod(hit, NULL);
    if (dpi >= 72.0 && dpi <= 480.0) {
        return (float)(dpi / 96.0);
    }
    return 1.0f;
}

void *spotink_x11_init(void) {
    XInitThreads();
    Display *dpy = XOpenDisplay(NULL);
    if (!dpy) return NULL;

    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)calloc(1, sizeof(SpotInkX11Ctx));
    if (!ctx) {
        XCloseDisplay(dpy);
        return NULL;
    }

    ctx->dpy = dpy;
    ctx->screen = DefaultScreen(dpy);
    ctx->root = RootWindow(dpy, ctx->screen);
    ctx->has_argb_visual = (uint8_t)find_argb_visual(
        dpy,
        ctx->screen,
        &ctx->argb_visual,
        &ctx->argb_depth,
        &ctx->argb_cmap
    );

    ctx->atom_wm_delete = XInternAtom(dpy, "WM_DELETE_WINDOW", False);
    ctx->atom_wm_state = XInternAtom(dpy, "_NET_WM_STATE", False);
    ctx->atom_wm_state_hidden = XInternAtom(dpy, "_NET_WM_STATE_HIDDEN", False);
    ctx->atom_wm_state_max_horz = XInternAtom(dpy, "_NET_WM_STATE_MAXIMIZED_HORZ", False);
    ctx->atom_wm_state_max_vert = XInternAtom(dpy, "_NET_WM_STATE_MAXIMIZED_VERT", False);
    ctx->atom_wm_state_fullscreen = XInternAtom(dpy, "_NET_WM_STATE_FULLSCREEN", False);
    ctx->atom_net_client_list = XInternAtom(dpy, "_NET_CLIENT_LIST", False);
    ctx->atom_net_wm_name = XInternAtom(dpy, "_NET_WM_NAME", False);
    ctx->atom_utf8_string = XInternAtom(dpy, "UTF8_STRING", False);
    ctx->atom_net_wm_pid = XInternAtom(dpy, "_NET_WM_PID", False);

    ctx->has_shm = XShmQueryExtension(dpy) ? 1 : 0;

    int rr_err = 0;
    if (XRRQueryExtension(dpy, &ctx->rr_event_base, &rr_err)) {
        ctx->has_randr = 1;
        XRRSelectInput(dpy, ctx->root, RRScreenChangeNotifyMask);
    }

    int xi_ev = 0, xi_err = 0;
    if (XQueryExtension(dpy, "XInputExtension", &ctx->xi_opcode, &xi_ev, &xi_err)) {
        int major = 2, minor = 2;
        if (XIQueryVersion(dpy, &major, &minor) == Success) {
            unsigned char mask_bytes[XIMaskLen(XI_LASTEVENT)] = {0};
            XIEventMask em;
            em.deviceid = XIAllMasterDevices;
            em.mask_len = sizeof(mask_bytes);
            em.mask = mask_bytes;
            XISetMask(mask_bytes, XI_RawButtonPress);
            XISelectEvents(dpy, ctx->root, &em, 1);
        } else {
            ctx->xi_opcode = 0;
        }
    }

    XFlush(dpy);
    return ctx;
}

static void overlay_destroy(SpotInkX11Ctx *ctx) {
    if (ctx->overlay_gc) {
        XFreeGC(ctx->dpy, ctx->overlay_gc);
        ctx->overlay_gc = NULL;
    }
    if (ctx->overlay_win) {
        XDestroyWindow(ctx->dpy, ctx->overlay_win);
        ctx->overlay_win = 0;
        XFlush(ctx->dpy);
    }
}

void spotink_x11_shutdown(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    spotink_x11_ungrab_all_hotkeys(ctx);
    if (ctx->redirected_win != 0) {
        XCompositeUnredirectWindow(ctx->dpy, (Window)ctx->redirected_win, CompositeRedirectAutomatic);
        ctx->redirected_win = 0;
    }
    spotink_x11_region_destroy(ctx);
    spotink_x11_live_output_destroy(ctx);
    overlay_destroy(ctx);
    if (ctx->argb_cmap != DefaultColormap(ctx->dpy, ctx->screen)) {
        XFreeColormap(ctx->dpy, ctx->argb_cmap);
    }
    XCloseDisplay(ctx->dpy);
    free(ctx);
}

void *spotink_x11_display_ptr(void *raw) {
    if (!raw) return NULL;
    return ((SpotInkX11Ctx *)raw)->dpy;
}

int32_t spotink_x11_screen(void *raw) {
    if (!raw) return 0;
    return ((SpotInkX11Ctx *)raw)->screen;
}

int32_t spotink_x11_connection_fd(void *raw) {
    if (!raw) return -1;
    return ConnectionNumber(((SpotInkX11Ctx *)raw)->dpy);
}

uint32_t spotink_x11_enumerate_monitors(void *raw, SpotInkX11Monitor *out_list, uint32_t cap) {
    if (!raw || !out_list || cap == 0) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    float scale = query_xft_dpi_scale(ctx->dpy);
    uint32_t written = 0;

    if (ctx->has_randr) {
        int n = 0;
        XRRMonitorInfo *mons = XRRGetMonitors(ctx->dpy, ctx->root, True, &n);
        if (mons && n > 0) {
            for (int i = 0; i < n && written < cap; i++) {
                SpotInkX11Monitor *m = &out_list[written++];
                m->output_id = (uint32_t)mons[i].name;
                m->x = mons[i].x;
                m->y = mons[i].y;
                m->width = mons[i].width > 0 ? mons[i].width : 1920;
                m->height = mons[i].height > 0 ? mons[i].height : 1080;
                m->dpi_scale = scale;
                m->is_primary = mons[i].primary ? 1 : 0;
                char *aname = XGetAtomName(ctx->dpy, mons[i].name);
                if (aname) {
                    safe_copy(m->name, sizeof(m->name), aname);
                    XFree(aname);
                } else {
                    snprintf(m->name, sizeof(m->name), "Display %d", i + 1);
                }
            }
            XRRFreeMonitors(mons);
            return written;
        }
        if (mons) XRRFreeMonitors(mons);
    }

    SpotInkX11Monitor *m = &out_list[0];
    m->output_id = 0;
    m->x = 0;
    m->y = 0;
    m->width = DisplayWidth(ctx->dpy, ctx->screen);
    m->height = DisplayHeight(ctx->dpy, ctx->screen);
    m->dpi_scale = scale;
    m->is_primary = 1;
    safe_copy(m->name, sizeof(m->name), "Primary Display");
    return 1;
}

void spotink_x11_cursor_pos(
    void *raw,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h,
    float *out_nx,
    float *out_ny
) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    Window rr = 0, cr = 0;
    int rx = 0, ry = 0, wx = 0, wy = 0;
    unsigned int mask = 0;
    if (XQueryPointer(ctx->dpy, ctx->root, &rr, &cr, &rx, &ry, &wx, &wy, &mask)) {
        double nx = mon_w > 1 ? ((double)(rx - mon_x) / (double)mon_w) : 0.5;
        double ny = mon_h > 1 ? ((double)(ry - mon_y) / (double)mon_h) : 0.5;
        if (out_nx) *out_nx = (float)fmin(fmax(nx, 0.0), 1.0);
        if (out_ny) *out_ny = (float)fmin(fmax(ny, 0.0), 1.0);
    }
}

static void apply_above_and_skip_taskbar(Display *dpy, Window win) {
    Atom net_state = XInternAtom(dpy, "_NET_WM_STATE", False);
    Atom above = XInternAtom(dpy, "_NET_WM_STATE_ABOVE", False);
    Atom skip_tb = XInternAtom(dpy, "_NET_WM_STATE_SKIP_TASKBAR", False);
    Atom skip_pg = XInternAtom(dpy, "_NET_WM_STATE_SKIP_PAGER", False);
    Atom states[3] = {above, skip_tb, skip_pg};
    XChangeProperty(dpy, win, net_state, XA_ATOM, 32, PropModeReplace, (unsigned char *)states, 3);
}

uint64_t spotink_x11_overlay_create(
    void *raw,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint64_t *out_visual_id
) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;

    XSetWindowAttributes swa;
    memset(&swa, 0, sizeof(swa));
    swa.colormap = ctx->argb_cmap;
    swa.border_pixel = 0;
    swa.background_pixel = 0;
    swa.override_redirect = True;
    swa.event_mask = ButtonPressMask | ButtonReleaseMask | PointerMotionMask | ExposureMask;

    int ww = w > 1 ? w : 1920;
    int hh = h > 1 ? h : 1080;
    Window win = XCreateWindow(
        ctx->dpy,
        ctx->root,
        x,
        y,
        (unsigned int)ww,
        (unsigned int)hh,
        0,
        ctx->argb_depth,
        InputOutput,
        ctx->argb_visual,
        CWColormap | CWBorderPixel | CWBackPixel | CWOverrideRedirect | CWEventMask,
        &swa
    );
    if (!win) return 0;

    XStoreName(ctx->dpy, win, "SpotInk Overlay");
    apply_above_and_skip_taskbar(ctx->dpy, win);

    // Non-activating WM hints
    XWMHints *hints = XAllocWMHints();
    if (hints) {
        hints->flags = InputHint;
        hints->input = False;
        XSetWMHints(ctx->dpy, win, hints);
        XFree(hints);
    }

    ctx->overlay_win = win;
    ctx->overlay_gc = XCreateGC(ctx->dpy, win, 0, NULL);
    ctx->overlay_x = x;
    ctx->overlay_y = y;
    ctx->overlay_w = ww;
    ctx->overlay_h = hh;
    ctx->overlay_click_through = 1;
    spotink_x11_overlay_set_click_through(ctx, 1);
    XMapRaised(ctx->dpy, win);
    XFlush(ctx->dpy);

    if (out_visual_id) {
        *out_visual_id = (uint64_t)XVisualIDFromVisual(ctx->argb_visual);
    }
    return (uint64_t)win;
}

void spotink_x11_overlay_set_geometry(void *raw, int32_t x, int32_t y, int32_t w, int32_t h) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->overlay_win) return;
    ctx->overlay_x = x;
    ctx->overlay_y = y;
    ctx->overlay_w = w > 1 ? w : 1;
    ctx->overlay_h = h > 1 ? h : 1;
    XMoveResizeWindow(ctx->dpy, ctx->overlay_win, x, y, (unsigned int)ctx->overlay_w, (unsigned int)ctx->overlay_h);
    spotink_x11_overlay_set_click_through(ctx, ctx->overlay_click_through);
    XFlush(ctx->dpy);
}

void spotink_x11_overlay_set_click_through_with_hole(
    void *raw,
    uint8_t click_through,
    int32_t hole_x,
    int32_t hole_y,
    int32_t hole_w,
    int32_t hole_h
) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->overlay_win) return;
    ctx->overlay_click_through = click_through ? 1 : 0;

    if (click_through) {
        XRectangle empty;
        memset(&empty, 0, sizeof(empty));
        XShapeCombineRectangles(ctx->dpy, ctx->overlay_win, ShapeInput, 0, 0, &empty, 0, ShapeSet, YXBanded);
    } else {
        XRectangle full = {0, 0, (unsigned short)ctx->overlay_w, (unsigned short)ctx->overlay_h};
        XShapeCombineRectangles(ctx->dpy, ctx->overlay_win, ShapeInput, 0, 0, &full, 1, ShapeSet, YXBanded);
        if (hole_w > 0 && hole_h > 0) {
            int32_t lx1 = hole_x - ctx->overlay_x;
            int32_t ly1 = hole_y - ctx->overlay_y;
            int32_t lx2 = lx1 + hole_w;
            int32_t ly2 = ly1 + hole_h;
            if (lx1 < 0) lx1 = 0;
            if (ly1 < 0) ly1 = 0;
            if (lx2 > ctx->overlay_w) lx2 = ctx->overlay_w;
            if (ly2 > ctx->overlay_h) ly2 = ctx->overlay_h;
            if (lx2 > lx1 && ly2 > ly1) {
                XRectangle hole = {
                    (short)lx1,
                    (short)ly1,
                    (unsigned short)(lx2 - lx1),
                    (unsigned short)(ly2 - ly1)
                };
                XShapeCombineRectangles(ctx->dpy, ctx->overlay_win, ShapeInput, 0, 0, &hole, 1, ShapeSubtract, YXBanded);
            }
        }
        Cursor cross = XCreateFontCursor(ctx->dpy, XC_crosshair);
        XDefineCursor(ctx->dpy, ctx->overlay_win, cross);
        XFreeCursor(ctx->dpy, cross);
    }
    XFlush(ctx->dpy);
}

void spotink_x11_overlay_set_click_through(void *raw, uint8_t click_through) {
    spotink_x11_overlay_set_click_through_with_hole(raw, click_through, 0, 0, 0, 0);
}

void spotink_x11_overlay_set_visible(void *raw, uint8_t visible) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->overlay_win) return;
    if (visible) {
        XMapRaised(ctx->dpy, ctx->overlay_win);
    } else {
        XUnmapWindow(ctx->dpy, ctx->overlay_win);
    }
    XSync(ctx->dpy, False);
}

uint8_t spotink_x11_has_compositor(void *raw) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    char atom_name[64];
    snprintf(atom_name, sizeof(atom_name), "_NET_WM_CM_S%d", ctx->screen);
    Atom cm_atom = XInternAtom(ctx->dpy, atom_name, False);
    return XGetSelectionOwner(ctx->dpy, cm_atom) != None ? 1 : 0;
}

static uint8_t present_bgra_to_window(
    Display *dpy,
    Window win,
    GC gc,
    Visual *vis,
    int depth,
    const uint8_t *bgra,
    uint32_t w,
    uint32_t h
) {
    if (!dpy || !win || !gc || !vis || !bgra || w == 0 || h == 0 || w > 16384 || h > 16384) {
        return 0;
    }
    XImage *img = XCreateImage(
        dpy,
        vis,
        (unsigned int)depth,
        ZPixmap,
        0,
        (char *)(uintptr_t)bgra,
        w,
        h,
        32,
        (int)(w * 4u)
    );
    if (!img) return 0;
    if (img->bits_per_pixel != 32) {
        img->data = NULL;
        XDestroyImage(img);
        return 0;
    }
    XPutImage(dpy, win, gc, img, 0, 0, 0, 0, w, h);
    img->data = NULL;
    XDestroyImage(img);
    XFlush(dpy);
    return 1;
}

uint8_t spotink_x11_overlay_present_bgra(void *raw, const uint8_t *bgra, uint32_t w, uint32_t h) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    return present_bgra_to_window(
        ctx->dpy,
        ctx->overlay_win,
        ctx->overlay_gc,
        ctx->argb_visual,
        ctx->argb_depth,
        bgra,
        w,
        h
    );
}

uint8_t spotink_x11_live_output_present_bgra(void *raw, const uint8_t *bgra, uint32_t w, uint32_t h) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    return present_bgra_to_window(
        ctx->dpy,
        ctx->live_win,
        ctx->live_gc,
        DefaultVisual(ctx->dpy, ctx->screen),
        DefaultDepth(ctx->dpy, ctx->screen),
        bgra,
        w,
        h
    );
}

void spotink_x11_raise_self_ui_windows(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    pid_t self_pid = getpid();
    Atom actual_type = None;
    int actual_fmt = 0;
    unsigned long nitems = 0, bytes_after = 0;
    unsigned char *prop = NULL;
    if (XGetWindowProperty(
            ctx->dpy,
            ctx->root,
            ctx->atom_net_client_list,
            0,
            256,
            False,
            XA_WINDOW,
            &actual_type,
            &actual_fmt,
            &nitems,
            &bytes_after,
            &prop) != Success || !prop) {
        return;
    }

    Window *wins = (Window *)prop;
    g_x11_error_flag = 0;
    int (*prev)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);
    for (unsigned long i = 0; i < nitems; i++) {
        Window w = wins[i];
        if (w == ctx->overlay_win || w == ctx->region_win || w == ctx->live_win) continue;
        Atom pt = None;
        int pf = 0;
        unsigned long pn = 0, pa = 0;
        unsigned char *pp = NULL;
        if (XGetWindowProperty(ctx->dpy, w, ctx->atom_net_wm_pid, 0, 1, False, XA_CARDINAL, &pt, &pf, &pn, &pa, &pp) == Success && pp) {
            unsigned long wpid = *((unsigned long *)pp);
            XFree(pp);
            if ((pid_t)wpid == self_pid) {
                Window top = w;
                for (int depth = 0; depth < 16; depth++) {
                    Window root_ret = 0, parent_ret = 0;
                    Window *children = NULL;
                    unsigned int nchild = 0;
                    if (!XQueryTree(ctx->dpy, top, &root_ret, &parent_ret, &children, &nchild)) {
                        break;
                    }
                    if (children) XFree(children);
                    if (parent_ret == 0 || parent_ret == ctx->root) {
                        break;
                    }
                    top = parent_ret;
                }
                XRaiseWindow(ctx->dpy, top);
            }
        }
    }
    XSync(ctx->dpy, False);
    XSetErrorHandler(prev);
    XFree(prop);
}

// ============================================================================
// Hollow Region Capture Frame
// ============================================================================

static void update_region_shape_and_paint(SpotInkX11Ctx *ctx) {
    if (!ctx->region_win) return;
    int32_t w = ctx->region_w;
    int32_t h = ctx->region_h;
    int16_t rim = 12;

    XRectangle rects[4] = {
        {0, 0, (unsigned short)w, (unsigned short)rim},
        {0, (short)(h - rim), (unsigned short)w, (unsigned short)rim},
        {0, rim, (unsigned short)rim, (unsigned short)(h > rim * 2 ? h - rim * 2 : 1)},
        {(short)(w - rim), rim, (unsigned short)rim, (unsigned short)(h > rim * 2 ? h - rim * 2 : 1)},
    };
    XShapeCombineRectangles(ctx->dpy, ctx->region_win, ShapeInput, 0, 0, rects, 4, ShapeSet, Unsorted);
    XShapeCombineRectangles(ctx->dpy, ctx->region_win, ShapeBounding, 0, 0, rects, 4, ShapeSet, Unsorted);

    if (ctx->region_gc) {
        // Draw crisp cyan border along the 4-px edge of the hollow frame
        unsigned long cyan = 0xF038BDF8uL;
        XSetForeground(ctx->dpy, ctx->region_gc, cyan);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, 0, 0, (unsigned int)w, 3);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, 0, h - 3, (unsigned int)w, 3);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, 0, 0, 3, (unsigned int)h);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, w - 3, 0, 3, (unsigned int)h);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, 0, 0, 8, 8);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, w - 8, 0, 8, 8);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, 0, h - 8, 8, 8);
        XFillRectangle(ctx->dpy, ctx->region_win, ctx->region_gc, w - 8, h - 8, 8, 8);
    }
}

uint64_t spotink_x11_region_create(
    void *raw,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h
) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->region_win) {
        spotink_x11_region_update(ctx, x, y, w, h, aspect_mode, mon_x, mon_y, mon_w, mon_h);
        return (uint64_t)ctx->region_win;
    }

    XSetWindowAttributes swa;
    memset(&swa, 0, sizeof(swa));
    swa.colormap = ctx->argb_cmap;
    swa.border_pixel = 0;
    swa.background_pixel = 0;
    swa.override_redirect = True;
    swa.event_mask = ButtonPressMask | ButtonReleaseMask | PointerMotionMask | ExposureMask;

    Window win = XCreateWindow(
        ctx->dpy,
        ctx->root,
        x,
        y,
        (unsigned int)(w > 240 ? w : 240),
        (unsigned int)(h > 180 ? h : 180),
        0,
        ctx->argb_depth,
        InputOutput,
        ctx->argb_visual,
        CWColormap | CWBorderPixel | CWBackPixel | CWOverrideRedirect | CWEventMask,
        &swa
    );
    if (!win) return 0;

    XStoreName(ctx->dpy, win, "SpotInk Region Frame");
    apply_above_and_skip_taskbar(ctx->dpy, win);

    ctx->region_win = win;
    ctx->region_gc = XCreateGC(ctx->dpy, win, 0, NULL);
    ctx->region_x = x;
    ctx->region_y = y;
    ctx->region_w = w;
    ctx->region_h = h;
    ctx->region_aspect = aspect_mode;
    ctx->mon_x = mon_x;
    ctx->mon_y = mon_y;
    ctx->mon_w = mon_w;
    ctx->mon_h = mon_h;
    update_region_shape_and_paint(ctx);
    XMapRaised(ctx->dpy, win);
    XFlush(ctx->dpy);
    return (uint64_t)win;
}

void spotink_x11_region_update(
    void *raw,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    int32_t aspect_mode,
    int32_t mon_x,
    int32_t mon_y,
    int32_t mon_w,
    int32_t mon_h
) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->region_win) return;
    ctx->region_x = x;
    ctx->region_y = y;
    ctx->region_w = w > 240 ? w : 240;
    ctx->region_h = h > 180 ? h : 180;
    ctx->region_aspect = aspect_mode;
    ctx->mon_x = mon_x;
    ctx->mon_y = mon_y;
    ctx->mon_w = mon_w;
    ctx->mon_h = mon_h;
    XMoveResizeWindow(ctx->dpy, ctx->region_win, ctx->region_x, ctx->region_y, (unsigned int)ctx->region_w, (unsigned int)ctx->region_h);
    update_region_shape_and_paint(ctx);
    XFlush(ctx->dpy);
}

void spotink_x11_region_destroy(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->region_gc) {
        XFreeGC(ctx->dpy, ctx->region_gc);
        ctx->region_gc = NULL;
    }
    if (ctx->region_win) {
        XDestroyWindow(ctx->dpy, ctx->region_win);
        ctx->region_win = 0;
        XFlush(ctx->dpy);
    }
}

// ============================================================================
// Live Output Window
// ============================================================================

uint64_t spotink_x11_live_output_create(
    void *raw,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint64_t *out_visual_id
) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->live_win) {
        if (out_visual_id) {
            *out_visual_id = (uint64_t)XVisualIDFromVisual(DefaultVisual(ctx->dpy, ctx->screen));
        }
        return (uint64_t)ctx->live_win;
    }

    Visual *vis = DefaultVisual(ctx->dpy, ctx->screen);
    int depth = DefaultDepth(ctx->dpy, ctx->screen);
    unsigned long bg = 0x0D0D12uL;

    XSetWindowAttributes swa;
    memset(&swa, 0, sizeof(swa));
    swa.background_pixel = bg;
    swa.border_pixel = 0;
    swa.event_mask = StructureNotifyMask | PropertyChangeMask | ExposureMask;

    uint32_t ww = (uint32_t)(w > 240 ? w : 240);
    uint32_t hh = (uint32_t)(h > 160 ? h : 160);
    Window win = XCreateWindow(
        ctx->dpy,
        ctx->root,
        x,
        y,
        ww,
        hh,
        0,
        depth,
        InputOutput,
        vis,
        CWBackPixel | CWBorderPixel | CWEventMask,
        &swa
    );
    if (!win) return 0;

    XStoreName(ctx->dpy, win, "SpotInk 直播共享输出");
    XSetWMProtocols(ctx->dpy, win, &ctx->atom_wm_delete, 1);

    XSizeHints *sh = XAllocSizeHints();
    if (sh) {
        sh->flags = PMinSize;
        sh->min_width = 240;
        sh->min_height = 160;
        XSetWMNormalHints(ctx->dpy, win, sh);
        XFree(sh);
    }

    XMapWindow(ctx->dpy, win);
    XFlush(ctx->dpy);

    ctx->live_win = win;
    ctx->live_gc = XCreateGC(ctx->dpy, win, 0, NULL);
    ctx->live_w = ww;
    ctx->live_h = hh;
    ctx->live_minimized = 0;

    if (out_visual_id) {
        *out_visual_id = (uint64_t)XVisualIDFromVisual(vis);
    }
    return (uint64_t)win;
}

static void refresh_live_minimized_state(SpotInkX11Ctx *ctx) {
    if (!ctx->live_win) return;
    Atom actual_type = None;
    int actual_fmt = 0;
    unsigned long nitems = 0, bytes_after = 0;
    unsigned char *prop = NULL;
    uint8_t hidden = 0;
    if (XGetWindowProperty(
            ctx->dpy,
            ctx->live_win,
            ctx->atom_wm_state,
            0,
            16,
            False,
            XA_ATOM,
            &actual_type,
            &actual_fmt,
            &nitems,
            &bytes_after,
            &prop) == Success && prop) {
        Atom *atoms = (Atom *)prop;
        for (unsigned long i = 0; i < nitems; i++) {
            if (atoms[i] == ctx->atom_wm_state_hidden) {
                hidden = 1;
                break;
            }
        }
        XFree(prop);
    }
    ctx->live_minimized = hidden;
}

void spotink_x11_live_output_get_state(
    void *raw,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t *out_minimized
) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (out_w) *out_w = ctx->live_w > 0 ? ctx->live_w : 1;
    if (out_h) *out_h = ctx->live_h > 0 ? ctx->live_h : 1;
    if (out_minimized) *out_minimized = ctx->live_minimized;
}

void spotink_x11_live_output_send_to_bottom(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->live_win) {
        XLowerWindow(ctx->dpy, ctx->live_win);
        XFlush(ctx->dpy);
    }
}

void spotink_x11_live_output_reset_position(void *raw, int32_t x, int32_t y, int32_t w, int32_t h) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->live_win) return;
    ctx->live_minimized = 0;
    ctx->live_w = (uint32_t)(w > 240 ? w : 240);
    ctx->live_h = (uint32_t)(h > 160 ? h : 160);
    XMapRaised(ctx->dpy, ctx->live_win);
    XMoveResizeWindow(ctx->dpy, ctx->live_win, x, y, ctx->live_w, ctx->live_h);
    XFlush(ctx->dpy);
}

static uint8_t is_live_window_maximized_or_fullscreen(SpotInkX11Ctx *ctx) {
    if (!ctx->live_win) return 0;
    Atom actual_type = None;
    int actual_fmt = 0;
    unsigned long nitems = 0, bytes_after = 0;
    unsigned char *prop = NULL;
    uint8_t blocked = 0;
    if (XGetWindowProperty(
            ctx->dpy,
            ctx->live_win,
            ctx->atom_wm_state,
            0,
            16,
            False,
            XA_ATOM,
            &actual_type,
            &actual_fmt,
            &nitems,
            &bytes_after,
            &prop) == Success && prop) {
        Atom *atoms = (Atom *)prop;
        for (unsigned long i = 0; i < nitems; i++) {
            if (atoms[i] == ctx->atom_wm_state_max_horz ||
                atoms[i] == ctx->atom_wm_state_max_vert ||
                atoms[i] == ctx->atom_wm_state_fullscreen) {
                blocked = 1;
                break;
            }
        }
        XFree(prop);
    }
    return blocked;
}

void spotink_x11_live_output_adapt_size(
    void *raw,
    uint32_t w,
    uint32_t h,
    int32_t work_x,
    int32_t work_y,
    int32_t work_w,
    int32_t work_h
) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->live_win || ctx->live_minimized || is_live_window_maximized_or_fullscreen(ctx)) {
        return;
    }
    int32_t max_w = work_w > 240 ? work_w : 240;
    int32_t max_h = work_h > 160 ? work_h : 160;
    uint32_t target_w = w < 240u ? 240u : (w > (uint32_t)max_w ? (uint32_t)max_w : w);
    uint32_t target_h = h < 160u ? 160u : (h > (uint32_t)max_h ? (uint32_t)max_h : h);

    int rx = work_x, ry = work_y;
    Window child = 0;
    XWindowAttributes xwa;
    if (XGetWindowAttributes(ctx->dpy, ctx->live_win, &xwa)) {
        XTranslateCoordinates(ctx->dpy, ctx->live_win, ctx->root, 0, 0, &rx, &ry, &child);
    }
    if (rx + (int32_t)target_w > work_x + max_w) rx = work_x + max_w - (int32_t)target_w;
    if (ry + (int32_t)target_h > work_y + max_h) ry = work_y + max_h - (int32_t)target_h;
    if (rx < work_x) rx = work_x;
    if (ry < work_y) ry = work_y;

    if (target_w != ctx->live_w || target_h != ctx->live_h) {
        ctx->live_w = target_w;
        ctx->live_h = target_h;
        XMoveResizeWindow(ctx->dpy, ctx->live_win, rx, ry, target_w, target_h);
        XFlush(ctx->dpy);
    }
}

void spotink_x11_live_output_ensure_unminimized_at_bottom(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (!ctx->live_win || !ctx->live_minimized) return;

    XEvent ev;
    memset(&ev, 0, sizeof(ev));
    ev.xclient.type = ClientMessage;
    ev.xclient.window = ctx->live_win;
    ev.xclient.message_type = ctx->atom_wm_state;
    ev.xclient.format = 32;
    ev.xclient.data.l[0] = 0; // _NET_WM_STATE_REMOVE
    ev.xclient.data.l[1] = (long)ctx->atom_wm_state_hidden;
    ev.xclient.data.l[2] = 0;
    ev.xclient.data.l[3] = 1;
    XSendEvent(
        ctx->dpy,
        ctx->root,
        False,
        SubstructureRedirectMask | SubstructureNotifyMask,
        &ev
    );
    XMapWindow(ctx->dpy, ctx->live_win);
    XLowerWindow(ctx->dpy, ctx->live_win);
    XFlush(ctx->dpy);
    ctx->live_minimized = 0;
}

void spotink_x11_live_output_destroy(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->live_gc) {
        XFreeGC(ctx->dpy, ctx->live_gc);
        ctx->live_gc = NULL;
    }
    if (ctx->live_win) {
        XDestroyWindow(ctx->dpy, ctx->live_win);
        ctx->live_win = 0;
        XFlush(ctx->dpy);
    }
}

// ============================================================================
// Global Hotkeys (XGrabKey)
// ============================================================================

void spotink_x11_ungrab_all_hotkeys(void *raw) {
    if (!raw) return;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    unsigned int locks[4] = {0, Mod2Mask, LockMask, Mod2Mask | LockMask};
    for (size_t i = 0; i < ctx->grabbed_count; i++) {
        for (int j = 0; j < 4; j++) {
            XUngrabKey(ctx->dpy, (int)ctx->grabbed[i].keycode, ctx->grabbed[i].x11_mask | locks[j], ctx->root);
        }
    }
    ctx->grabbed_count = 0;
    XFlush(ctx->dpy);
}

uint8_t spotink_x11_grab_hotkey(void *raw, uint32_t keysym, uint32_t modifiers) {
    if (!raw || keysym == 0) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    KeyCode kc = XKeysymToKeycode(ctx->dpy, (KeySym)keysym);
    if (kc == 0) return 0;

    unsigned int xmask = x11_mask_from_mods(modifiers);
    unsigned int locks[4] = {0, Mod2Mask, LockMask, Mod2Mask | LockMask};

    XSync(ctx->dpy, False);
    g_x11_error_flag = 0;
    int (*prev_handler)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);

    for (int j = 0; j < 4; j++) {
        XGrabKey(ctx->dpy, (int)kc, xmask | locks[j], ctx->root, False, GrabModeAsync, GrabModeAsync);
    }
    XSync(ctx->dpy, False);
    XSetErrorHandler(prev_handler);

    if (g_x11_error_flag) {
        for (int j = 0; j < 4; j++) {
            XUngrabKey(ctx->dpy, (int)kc, xmask | locks[j], ctx->root);
        }
        XSync(ctx->dpy, False);
        return 0;
    }

    if (ctx->grabbed_count < 64) {
        ctx->grabbed[ctx->grabbed_count].keycode = (unsigned int)kc;
        ctx->grabbed[ctx->grabbed_count].x11_mask = xmask;
        ctx->grabbed_count++;
    }
    return 1;
}

// ============================================================================
// Window List & Capture
// ============================================================================

static void read_window_title(Display *dpy, Window w, Atom utf8_name, Atom utf8_type, char *buf, size_t cap) {
    buf[0] = '\0';
    Atom actual_type = None;
    int actual_fmt = 0;
    unsigned long nitems = 0, bytes_after = 0;
    unsigned char *prop = NULL;
    if (XGetWindowProperty(dpy, w, utf8_name, 0, 128, False, utf8_type, &actual_type, &actual_fmt, &nitems, &bytes_after, &prop) == Success && prop) {
        safe_copy(buf, cap, (const char *)prop);
        XFree(prop);
        return;
    }
    char *wm_name = NULL;
    if (XFetchName(dpy, w, &wm_name) && wm_name) {
        safe_copy(buf, cap, wm_name);
        XFree(wm_name);
    }
}

uint32_t spotink_x11_enumerate_windows(void *raw, SpotInkX11WindowInfo *out_list, uint32_t cap) {
    if (!raw || !out_list || cap == 0) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    pid_t self_pid = getpid();

    Atom actual_type = None;
    int actual_fmt = 0;
    unsigned long nitems = 0, bytes_after = 0;
    unsigned char *prop = NULL;
    if (XGetWindowProperty(
            ctx->dpy,
            ctx->root,
            ctx->atom_net_client_list,
            0,
            256,
            False,
            XA_WINDOW,
            &actual_type,
            &actual_fmt,
            &nitems,
            &bytes_after,
            &prop) != Success || !prop) {
        return 0;
    }

    Window *wins = (Window *)prop;
    uint32_t written = 0;
    g_x11_error_flag = 0;
    int (*prev)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);

    for (unsigned long i = 0; i < nitems && written < cap; i++) {
        Window w = wins[i];
        if (w == ctx->overlay_win || w == ctx->region_win || w == ctx->live_win) continue;

        Atom pt = None;
        int pf = 0;
        unsigned long pn = 0, pa = 0;
        unsigned char *pp = NULL;
        if (XGetWindowProperty(ctx->dpy, w, ctx->atom_net_wm_pid, 0, 1, False, XA_CARDINAL, &pt, &pf, &pn, &pa, &pp) == Success && pp) {
            unsigned long wpid = *((unsigned long *)pp);
            XFree(pp);
            if ((pid_t)wpid == self_pid) continue;
        }

        XWindowAttributes attr;
        if (!XGetWindowAttributes(ctx->dpy, w, &attr) || attr.map_state != IsViewable) continue;
        if (attr.width < 80 || attr.height < 60) continue;

        char title[256];
        read_window_title(ctx->dpy, w, ctx->atom_net_wm_name, ctx->atom_utf8_string, title, sizeof(title));
        if (title[0] == '\0' || strncmp(title, "SpotInk", 7) == 0) continue;

        char proc_name[128] = "X11 App";
        XClassHint ch;
        memset(&ch, 0, sizeof(ch));
        if (XGetClassHint(ctx->dpy, w, &ch)) {
            if (ch.res_class && ch.res_class[0]) {
                safe_copy(proc_name, sizeof(proc_name), ch.res_class);
            } else if (ch.res_name && ch.res_name[0]) {
                safe_copy(proc_name, sizeof(proc_name), ch.res_name);
            }
            if (ch.res_name) XFree(ch.res_name);
            if (ch.res_class) XFree(ch.res_class);
        }

        SpotInkX11WindowInfo *dst = &out_list[written++];
        dst->window_id = (uint64_t)w;
        dst->width = attr.width;
        dst->height = attr.height;
        safe_copy(dst->title, sizeof(dst->title), title);
        safe_copy(dst->process_name, sizeof(dst->process_name), proc_name);
    }

    XSync(ctx->dpy, False);
    XSetErrorHandler(prev);
    XFree(prop);
    return written;
}

uint8_t spotink_x11_get_window_bounds(
    void *raw,
    uint64_t win_id,
    int32_t *out_x,
    int32_t *out_y,
    int32_t *out_w,
    int32_t *out_h
) {
    if (!raw || win_id == 0) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    g_x11_error_flag = 0;
    int (*prev)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);

    XWindowAttributes attr;
    Window child = 0;
    int rx = 0, ry = 0;
    Status st = XGetWindowAttributes(ctx->dpy, (Window)win_id, &attr);
    if (st) {
        XTranslateCoordinates(ctx->dpy, (Window)win_id, ctx->root, 0, 0, &rx, &ry, &child);
    }
    XSync(ctx->dpy, False);
    XSetErrorHandler(prev);
    if (!st || g_x11_error_flag) return 0;

    if (out_x) *out_x = rx;
    if (out_y) *out_y = ry;
    if (out_w) *out_w = attr.width;
    if (out_h) *out_h = attr.height;
    return 1;
}

static uint8_t capture_drawable_to_bgra(
    SpotInkX11Ctx *ctx,
    Drawable drawable,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint8_t *out_bgra,
    uint32_t cap_bytes,
    uint8_t use_shm
) {
    if (w <= 0 || h <= 0 || !out_bgra) return 0;
    uint32_t needed = (uint32_t)w * (uint32_t)h * 4u;
    if (cap_bytes < needed) return 0;

    g_x11_error_flag = 0;
    int (*prev)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);

    if (use_shm && ctx->has_shm) {
        XShmSegmentInfo shminfo;
        memset(&shminfo, 0, sizeof(shminfo));
        XImage *img = XShmCreateImage(
            ctx->dpy,
            DefaultVisual(ctx->dpy, ctx->screen),
            (unsigned int)DefaultDepth(ctx->dpy, ctx->screen),
            ZPixmap,
            NULL,
            &shminfo,
            (unsigned int)w,
            (unsigned int)h
        );
        if (img) {
            shminfo.shmid = shmget(IPC_PRIVATE, (size_t)img->bytes_per_line * (size_t)img->height, IPC_CREAT | 0600);
            if (shminfo.shmid >= 0) {
                shminfo.shmaddr = img->data = (char *)shmat(shminfo.shmid, NULL, 0);
                shminfo.readOnly = False;
                if (shminfo.shmaddr != (char *)-1 && XShmAttach(ctx->dpy, &shminfo)) {
                    XSync(ctx->dpy, False);
                    if (!g_x11_error_flag && XShmGetImage(ctx->dpy, drawable, img, x, y, AllPlanes)) {
                        for (int32_t row = 0; row < h; row++) {
                            const uint8_t *src = (const uint8_t *)img->data + (size_t)row * (size_t)img->bytes_per_line;
                            uint8_t *dst = out_bgra + (size_t)row * (size_t)w * 4u;
                            memcpy(dst, src, (size_t)w * 4u);
                            for (int32_t col = 0; col < w; col++) {
                                dst[col * 4 + 3] = 255;
                            }
                        }
                        XShmDetach(ctx->dpy, &shminfo);
                        shmdt(shminfo.shmaddr);
                        shmctl(shminfo.shmid, IPC_RMID, NULL);
                        XDestroyImage(img);
                        XSetErrorHandler(prev);
                        return 1;
                    }
                    XShmDetach(ctx->dpy, &shminfo);
                }
                if (shminfo.shmaddr && shminfo.shmaddr != (char *)-1) shmdt(shminfo.shmaddr);
                shmctl(shminfo.shmid, IPC_RMID, NULL);
            }
            img->data = NULL;
            XDestroyImage(img);
        }
    }

    g_x11_error_flag = 0;
    XImage *img = XGetImage(ctx->dpy, drawable, x, y, (unsigned int)w, (unsigned int)h, AllPlanes, ZPixmap);
    XSync(ctx->dpy, False);
    XSetErrorHandler(prev);
    if (!img || g_x11_error_flag) {
        if (img) XDestroyImage(img);
        return 0;
    }

    if (img->bits_per_pixel == 32) {
        for (int32_t row = 0; row < h; row++) {
            const uint8_t *src = (const uint8_t *)img->data + (size_t)row * (size_t)img->bytes_per_line;
            uint8_t *dst = out_bgra + (size_t)row * (size_t)w * 4u;
            memcpy(dst, src, (size_t)w * 4u);
            for (int32_t col = 0; col < w; col++) {
                dst[col * 4 + 3] = 255;
            }
        }
    } else {
        for (int32_t row = 0; row < h; row++) {
            uint8_t *dst = out_bgra + (size_t)row * (size_t)w * 4u;
            for (int32_t col = 0; col < w; col++) {
                unsigned long px = XGetPixel(img, col, row);
                dst[col * 4 + 0] = (uint8_t)(px & 0xFF);
                dst[col * 4 + 1] = (uint8_t)((px >> 8) & 0xFF);
                dst[col * 4 + 2] = (uint8_t)((px >> 16) & 0xFF);
                dst[col * 4 + 3] = 255;
            }
        }
    }

    XDestroyImage(img);
    return 1;
}

uint8_t spotink_x11_capture_region(
    void *raw,
    int32_t x,
    int32_t y,
    int32_t w,
    int32_t h,
    uint8_t *out_bgra,
    uint32_t cap_bytes
) {
    if (!raw) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    return capture_drawable_to_bgra(ctx, ctx->root, x, y, w, h, out_bgra, cap_bytes, 1);
}

uint8_t spotink_x11_capture_window(
    void *raw,
    uint64_t win_id,
    uint8_t *out_bgra,
    uint32_t cap_bytes,
    uint32_t *out_w,
    uint32_t *out_h
) {
    if (!raw || win_id == 0) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    if (ctx->redirected_win != win_id) {
        if (ctx->redirected_win != 0) {
            XCompositeUnredirectWindow(ctx->dpy, (Window)ctx->redirected_win, CompositeRedirectAutomatic);
        }
        g_x11_error_flag = 0;
        int (*prev)(Display *, XErrorEvent *) = XSetErrorHandler(safe_x11_error_handler);
        XCompositeRedirectWindow(ctx->dpy, (Window)win_id, CompositeRedirectAutomatic);
        XSync(ctx->dpy, False);
        XSetErrorHandler(prev);
        ctx->redirected_win = g_x11_error_flag ? 0 : win_id;
    }

    XWindowAttributes attr;
    if (!XGetWindowAttributes(ctx->dpy, (Window)win_id, &attr) || attr.width <= 0 || attr.height <= 0) {
        return 0;
    }
    if (out_w) *out_w = (uint32_t)attr.width;
    if (out_h) *out_h = (uint32_t)attr.height;
    return capture_drawable_to_bgra(ctx, (Drawable)win_id, 0, 0, attr.width, attr.height, out_bgra, cap_bytes, 0);
}

// ============================================================================
// Region Drag/Resize & Event Polling
// ============================================================================

static RegionDragKind region_hit_mode(SpotInkX11Ctx *ctx, int32_t lx, int32_t ly) {
    int32_t rim = 14;
    int onL = lx <= rim;
    int onR = lx >= ctx->region_w - rim;
    int onT = ly <= rim;
    int onB = ly >= ctx->region_h - rim;
    if (onL && onT) return RF_TL;
    if (onR && onT) return RF_TR;
    if (onL && onB) return RF_BL;
    if (onR && onB) return RF_BR;
    if (onT && lx > 24 && lx < ctx->region_w - 24) return RF_MOVE;
    if (onL) return RF_L;
    if (onR) return RF_R;
    if (onT) return RF_T;
    if (onB) return RF_B;
    return RF_NONE;
}

static void handle_region_drag(SpotInkX11Ctx *ctx, int32_t root_x, int32_t root_y) {
    int32_t dx = root_x - ctx->rf_start_root_x;
    int32_t dy = root_y - ctx->rf_start_root_y;
    int32_t min_w = 240;
    int32_t min_h = 180;
    int32_t x = ctx->rf_start_x;
    int32_t y = ctx->rf_start_y;
    int32_t w = ctx->rf_start_w;
    int32_t h = ctx->rf_start_h;

    if (ctx->rf_drag == RF_MOVE) {
        x += dx;
        y += dy;
        if (x < ctx->mon_x) x = ctx->mon_x;
        if (y < ctx->mon_y) y = ctx->mon_y;
        if (x + w > ctx->mon_x + ctx->mon_w) x = ctx->mon_x + ctx->mon_w - w;
        if (y + h > ctx->mon_y + ctx->mon_h) y = ctx->mon_y + ctx->mon_h - h;
    } else {
        int32_t l = x, r = x + w, t = y, b = y + h;
        if (ctx->rf_drag == RF_L || ctx->rf_drag == RF_TL || ctx->rf_drag == RF_BL) l += dx;
        if (ctx->rf_drag == RF_R || ctx->rf_drag == RF_TR || ctx->rf_drag == RF_BR) r += dx;
        if (ctx->rf_drag == RF_T || ctx->rf_drag == RF_TL || ctx->rf_drag == RF_TR) t += dy;
        if (ctx->rf_drag == RF_B || ctx->rf_drag == RF_BL || ctx->rf_drag == RF_BR) b += dy;

        if (r - l < min_w) {
            if (ctx->rf_drag == RF_L || ctx->rf_drag == RF_TL || ctx->rf_drag == RF_BL) l = r - min_w;
            else r = l + min_w;
        }
        if (b - t < min_h) {
            if (ctx->rf_drag == RF_T || ctx->rf_drag == RF_TL || ctx->rf_drag == RF_TR) t = b - min_h;
            else b = t + min_h;
        }

        w = r - l;
        h = b - t;
        if (ctx->region_aspect == 1 || ctx->region_aspect == 2) {
            double ratio = (ctx->region_aspect == 1) ? (16.0 / 9.0) : (9.0 / 16.0);
            if (ctx->rf_drag == RF_T || ctx->rf_drag == RF_B) {
                w = (int32_t)llround(fmax((double)min_w, (double)h * ratio));
                l = ctx->rf_start_x + (ctx->rf_start_w - w) / 2;
            } else {
                h = (int32_t)llround(fmax((double)min_h, (double)w / ratio));
                if (ctx->rf_drag == RF_T || ctx->rf_drag == RF_TL || ctx->rf_drag == RF_TR) {
                    t = b - h;
                }
            }
        }
        if (w > ctx->mon_w) w = ctx->mon_w;
        if (h > ctx->mon_h) h = ctx->mon_h;
        x = l;
        y = t;
        if (x < ctx->mon_x) x = ctx->mon_x;
        if (y < ctx->mon_y) y = ctx->mon_y;
        if (x + w > ctx->mon_x + ctx->mon_w) x = ctx->mon_x + ctx->mon_w - w;
        if (y + h > ctx->mon_y + ctx->mon_h) y = ctx->mon_y + ctx->mon_h - h;
    }

    ctx->region_x = x;
    ctx->region_y = y;
    ctx->region_w = w;
    ctx->region_h = h;
    XMoveResizeWindow(ctx->dpy, ctx->region_win, x, y, (unsigned int)w, (unsigned int)h);
    update_region_shape_and_paint(ctx);
}

uint8_t spotink_x11_poll_event(void *raw, SpotInkX11Event *out_ev) {
    if (!raw || !out_ev) return 0;
    SpotInkX11Ctx *ctx = (SpotInkX11Ctx *)raw;
    memset(out_ev, 0, sizeof(*out_ev));

    while (XPending(ctx->dpy) > 0) {
        XEvent xev;
        XNextEvent(ctx->dpy, &xev);

        if (ctx->has_randr && xev.type == ctx->rr_event_base + RRScreenChangeNotify) {
            XRRUpdateConfiguration(&xev);
            out_ev->kind = 10;
            return 1;
        }

        if (ctx->xi_opcode != 0 && xev.type == GenericEvent && xev.xcookie.extension == ctx->xi_opcode) {
            if (XGetEventData(ctx->dpy, &xev.xcookie)) {
                if (xev.xcookie.evtype == XI_RawButtonPress) {
                    XIRawEvent *raw_ev = (XIRawEvent *)xev.xcookie.data;
                    if (raw_ev->detail == 4 || raw_ev->detail == 5) {
                        Window rr = 0, cr = 0;
                        int rx = 0, ry = 0, wx = 0, wy = 0;
                        unsigned int mask = 0;
                        XQueryPointer(ctx->dpy, ctx->root, &rr, &cr, &rx, &ry, &wx, &wy, &mask);
                        out_ev->kind = 7;
                        out_ev->delta = (raw_ev->detail == 4) ? 1 : -1;
                        out_ev->modifiers = mods_from_x11_state(mask);
                        XFreeEventData(ctx->dpy, &xev.xcookie);
                        return 1;
                    }
                }
                XFreeEventData(ctx->dpy, &xev.xcookie);
            }
            continue;
        }

        switch (xev.type) {
            case KeyPress: {
                KeySym ks = XLookupKeysym(&xev.xkey, 0);
                out_ev->kind = 6;
                out_ev->keysym = (uint32_t)ks;
                out_ev->modifiers = mods_from_x11_state(xev.xkey.state);
                return 1;
            }
            case ButtonPress: {
                if (xev.xbutton.window == ctx->region_win && xev.xbutton.button == Button1) {
                    ctx->rf_drag = region_hit_mode(ctx, xev.xbutton.x, xev.xbutton.y);
                    ctx->rf_start_root_x = xev.xbutton.x_root;
                    ctx->rf_start_root_y = xev.xbutton.y_root;
                    ctx->rf_start_x = ctx->region_x;
                    ctx->rf_start_y = ctx->region_y;
                    ctx->rf_start_w = ctx->region_w;
                    ctx->rf_start_h = ctx->region_h;
                    continue;
                }
                if (xev.xbutton.window == ctx->overlay_win) {
                    if (xev.xbutton.button == Button1) {
                        out_ev->kind = 1;
                        out_ev->x = xev.xbutton.x;
                        out_ev->y = xev.xbutton.y;
                        out_ev->modifiers = mods_from_x11_state(xev.xbutton.state);
                        return 1;
                    } else if (xev.xbutton.button == Button4 || xev.xbutton.button == Button5) {
                        out_ev->kind = 5;
                        out_ev->delta = (xev.xbutton.button == Button4) ? 1 : -1;
                        out_ev->modifiers = mods_from_x11_state(xev.xbutton.state);
                        return 1;
                    }
                }
                break;
            }
            case MotionNotify: {
                if (xev.xmotion.window == ctx->region_win && ctx->rf_drag != RF_NONE) {
                    handle_region_drag(ctx, xev.xmotion.x_root, xev.xmotion.y_root);
                    out_ev->kind = 8;
                    out_ev->x = ctx->region_x;
                    out_ev->y = ctx->region_y;
                    out_ev->w = ctx->region_w;
                    out_ev->h = ctx->region_h;
                    return 1;
                }
                if (xev.xmotion.window == ctx->overlay_win) {
                    out_ev->kind = 2;
                    out_ev->x = xev.xmotion.x;
                    out_ev->y = xev.xmotion.y;
                    out_ev->modifiers = mods_from_x11_state(xev.xmotion.state);
                    return 1;
                }
                break;
            }
            case ButtonRelease: {
                if (xev.xbutton.window == ctx->region_win) {
                    ctx->rf_drag = RF_NONE;
                    continue;
                }
                if (xev.xbutton.window == ctx->overlay_win) {
                    if (xev.xbutton.button == Button1) {
                        out_ev->kind = 3;
                        out_ev->x = xev.xbutton.x;
                        out_ev->y = xev.xbutton.y;
                        out_ev->modifiers = mods_from_x11_state(xev.xbutton.state);
                        return 1;
                    } else if (xev.xbutton.button == Button3) {
                        out_ev->kind = 4;
                        out_ev->x = xev.xbutton.x;
                        out_ev->y = xev.xbutton.y;
                        out_ev->modifiers = mods_from_x11_state(xev.xbutton.state);
                        return 1;
                    }
                }
                break;
            }
            case Expose: {
                if (xev.xexpose.window == ctx->region_win && xev.xexpose.count == 0) {
                    update_region_shape_and_paint(ctx);
                }
                break;
            }
            case ConfigureNotify: {
                if (xev.xconfigure.window == ctx->live_win) {
                    if (xev.xconfigure.width > 0 && xev.xconfigure.height > 0) {
                        ctx->live_w = (uint32_t)xev.xconfigure.width;
                        ctx->live_h = (uint32_t)xev.xconfigure.height;
                    }
                }
                break;
            }
            case PropertyNotify: {
                if (xev.xproperty.window == ctx->live_win && xev.xproperty.atom == ctx->atom_wm_state) {
                    refresh_live_minimized_state(ctx);
                }
                break;
            }
            case ClientMessage: {
                if (xev.xclient.window == ctx->live_win &&
                    (Atom)xev.xclient.data.l[0] == ctx->atom_wm_delete) {
                    out_ev->kind = 9;
                    return 1;
                }
                break;
            }
            default:
                break;
        }
    }
    return 0;
}
