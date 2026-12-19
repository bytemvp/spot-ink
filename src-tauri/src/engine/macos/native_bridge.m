#import "native_bridge.h"

#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <QuartzCore/CAMetalLayer.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <math.h>
#include <objc/runtime.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>
#include <unistd.h>

static void run_on_main_sync(dispatch_block_t block) {
    if ([NSThread isMainThread]) {
        block();
    } else {
        dispatch_sync(dispatch_get_main_queue(), block);
    }
}

static CGFloat primary_screen_pt_height(void) {
    NSScreen *primary = NSScreen.screens.firstObject;
    if (primary) {
        return primary.frame.size.height;
    }
    CGRect bounds = CGDisplayBounds(CGMainDisplayID());
    return bounds.size.height > 0.0 ? bounds.size.height : 1080.0;
}

static NSRect appkit_rect_from_px(int32_t x_px, int32_t y_px, int32_t w_px, int32_t h_px, float dpi_scale) {
    CGFloat scale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
    CGFloat pw = (CGFloat)w_px / scale;
    CGFloat ph = (CGFloat)h_px / scale;
    CGFloat px = (CGFloat)x_px / scale;
    CGFloat qy = (CGFloat)y_px / scale;
    CGFloat primary_h = primary_screen_pt_height();
    CGFloat ay = primary_h - qy - ph;
    return NSMakeRect(px, ay, pw, ph);
}

static uint32_t mods_from_nsevent(NSEventModifierFlags flags) {
    uint32_t m = 0;
    if (flags & NSEventModifierFlagShift) m |= 1u;
    if (flags & NSEventModifierFlagControl) m |= 2u;
    if (flags & NSEventModifierFlagOption) m |= 4u;
    if (flags & NSEventModifierFlagCommand) m |= 8u;
    return m;
}

static uint32_t mods_from_cgflags(CGEventFlags flags) {
    uint32_t m = 0;
    if (flags & kCGEventFlagMaskShift) m |= 1u;
    if (flags & kCGEventFlagMaskControl) m |= 2u;
    if (flags & kCGEventFlagMaskAlternate) m |= 4u;
    if (flags & kCGEventFlagMaskCommand) m |= 8u;
    return m;
}

static void copy_cstr(char *dst, size_t cap, NSString *str) {
    if (!dst || cap == 0) return;
    if (!str) {
        dst[0] = '\0';
        return;
    }
    const char *utf8 = [str UTF8String];
    if (!utf8) {
        dst[0] = '\0';
        return;
    }
    strncpy(dst, utf8, cap - 1);
    dst[cap - 1] = '\0';
}

// ============================================================================
// Permissions
// ============================================================================

uint8_t spotink_mac_check_screen_recording(void) {
    if (@available(macOS 10.15, *)) {
        return CGPreflightScreenCaptureAccess() ? 1 : 0;
    }
    return 1;
}

uint8_t spotink_mac_request_screen_recording(void) {
    if (@available(macOS 10.15, *)) {
        return CGRequestScreenCaptureAccess() ? 1 : 0;
    }
    return 1;
}

uint8_t spotink_mac_check_accessibility(void) {
    return AXIsProcessTrusted() ? 1 : 0;
}

// ============================================================================
// Monitors & Cursor
// ============================================================================

uint32_t spotink_mac_enumerate_monitors(SpotInkMacMonitor *out_list, uint32_t cap) {
    if (!out_list || cap == 0) return 0;

    __block uint32_t written = 0;
    run_on_main_sync(^{
        CGDirectDisplayID displays[16];
        uint32_t count = 0;
        if (CGGetActiveDisplayList(16, displays, &count) != kCGErrorSuccess) {
            return;
        }
        CGDirectDisplayID main_id = CGMainDisplayID();
        NSArray<NSScreen *> *screens = [NSScreen screens];

        uint32_t limit = count < cap ? count : cap;
        for (uint32_t i = 0; i < limit; i++) {
            CGDirectDisplayID did = displays[i];
            CGRect qbounds = CGDisplayBounds(did);
            CGFloat scale = 1.0;
            NSString *screen_name = nil;

            for (NSScreen *scr in screens) {
                NSNumber *num = scr.deviceDescription[@"NSScreenNumber"];
                if (num && num.unsignedIntValue == did) {
                    scale = scr.backingScaleFactor > 0.5 ? scr.backingScaleFactor : 1.0;
                    if (@available(macOS 10.15, *)) {
                        screen_name = scr.localizedName;
                    }
                    break;
                }
            }

            if (!screen_name || screen_name.length == 0) {
                screen_name = [NSString stringWithFormat:@"Display %u", i + 1];
            }

            SpotInkMacMonitor *m = &out_list[written++];
            m->display_id = did;
            m->x = (int32_t)llround(qbounds.origin.x * scale);
            m->y = (int32_t)llround(qbounds.origin.y * scale);
            m->width = (int32_t)llround(qbounds.size.width * scale);
            m->height = (int32_t)llround(qbounds.size.height * scale);
            m->dpi_scale = (float)scale;
            m->is_primary = (did == main_id) ? 1 : 0;
            copy_cstr(m->name, sizeof(m->name), screen_name);
        }
    });
    return written;
}

void spotink_mac_cursor_norm(
    uint32_t display_id,
    float *out_nx,
    float *out_ny
) {
    CGEventRef ev = CGEventCreate(NULL);
    CGPoint pt = ev ? CGEventGetLocation(ev) : CGPointZero;
    if (ev) CFRelease(ev);

    CGRect bounds = CGDisplayBounds(display_id != 0 ? display_id : CGMainDisplayID());
    CGFloat nx = bounds.size.width > 1.0 ? ((pt.x - bounds.origin.x) / (bounds.size.width - 1.0)) : 0.5;
    CGFloat ny = bounds.size.height > 1.0 ? ((pt.y - bounds.origin.y) / (bounds.size.height - 1.0)) : 0.5;

    if (out_nx) *out_nx = (float)fmin(fmax(nx, 0.0), 1.0);
    if (out_ny) *out_ny = (float)fmin(fmax(ny, 0.0), 1.0);
}

@interface SpotInkTooltipPanel : NSPanel
@end

@implementation SpotInkTooltipPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

static SpotInkTooltipPanel *g_tooltip_panel = nil;
static NSView *g_tooltip_bg = nil;
static NSTextField *g_tooltip_label = nil;

static void hide_tooltip_on_main(void) {
    if (g_tooltip_panel) {
        [g_tooltip_panel orderOut:nil];
    }
}

void spotink_mac_hide_toolbar_tooltip(void) {
    run_on_main_sync(^{
        hide_tooltip_on_main();
    });
}

void spotink_mac_show_toolbar_tooltip(
    void *ns_window_ptr,
    const char *utf8_text,
    double x_pt,
    double y_pt,
    double w_pt,
    double h_pt,
    uint8_t is_dark
) {
    if (!ns_window_ptr || !utf8_text || utf8_text[0] == '\0') {
        spotink_mac_hide_toolbar_tooltip();
        return;
    }
    NSString *text = [NSString stringWithUTF8String:utf8_text];
    if (!text || text.length == 0) {
        spotink_mac_hide_toolbar_tooltip();
        return;
    }
    NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
    run_on_main_sync(^{
        if (!win.visible) {
            hide_tooltip_on_main();
            return;
        }
        if (!g_tooltip_panel) {
            g_tooltip_panel = [[SpotInkTooltipPanel alloc]
                initWithContentRect:NSMakeRect(0, 0, 120, 26)
                          styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                            backing:NSBackingStoreBuffered
                              defer:NO];
            g_tooltip_panel.opaque = NO;
            g_tooltip_panel.backgroundColor = [NSColor clearColor];
            g_tooltip_panel.hasShadow = YES;
            g_tooltip_panel.ignoresMouseEvents = YES;
            g_tooltip_panel.hidesOnDeactivate = NO;
            g_tooltip_panel.sharingType = NSWindowSharingNone;
            g_tooltip_panel.collectionBehavior =
                NSWindowCollectionBehaviorCanJoinAllSpaces |
                NSWindowCollectionBehaviorFullScreenAuxiliary |
                NSWindowCollectionBehaviorStationary;
            [g_tooltip_panel setLevel:(NSStatusWindowLevel + 6)];

            g_tooltip_bg = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 120, 26)];
            g_tooltip_bg.wantsLayer = YES;
            g_tooltip_bg.layer.cornerRadius = 6.0;
            g_tooltip_bg.layer.borderWidth = 1.0;

            g_tooltip_label = [NSTextField labelWithString:@""];
            g_tooltip_label.font = [NSFont systemFontOfSize:11.5 weight:NSFontWeightMedium];
            g_tooltip_label.lineBreakMode = NSLineBreakByTruncatingTail;
            g_tooltip_label.drawsBackground = NO;
            g_tooltip_label.bordered = NO;
            g_tooltip_label.editable = NO;
            g_tooltip_label.selectable = NO;

            [g_tooltip_bg addSubview:g_tooltip_label];
            g_tooltip_panel.contentView = g_tooltip_bg;
        }

        if (is_dark) {
            g_tooltip_bg.layer.backgroundColor = [[NSColor colorWithRed:0.094 green:0.094 blue:0.106 alpha:0.96] CGColor];
            g_tooltip_bg.layer.borderColor = [[NSColor colorWithRed:0.247 green:0.247 blue:0.275 alpha:0.95] CGColor];
            g_tooltip_label.textColor = [NSColor colorWithRed:0.957 green:0.957 blue:0.961 alpha:1.0];
        } else {
            g_tooltip_bg.layer.backgroundColor = [[NSColor colorWithRed:1.0 green:1.0 blue:1.0 alpha:0.98] CGColor];
            g_tooltip_bg.layer.borderColor = [[NSColor colorWithRed:0.82 green:0.84 blue:0.87 alpha:0.95] CGColor];
            g_tooltip_label.textColor = [NSColor colorWithRed:0.094 green:0.094 blue:0.106 alpha:1.0];
        }

        g_tooltip_label.stringValue = text;
        [g_tooltip_label sizeToFit];
        CGFloat textW = fmin(ceil(g_tooltip_label.frame.size.width), 360.0);
        CGFloat textH = ceil(g_tooltip_label.frame.size.height);
        CGFloat padX = 9.0;
        CGFloat padY = 4.0;
        CGFloat panelW = textW + padX * 2.0;
        CGFloat panelH = textH + padY * 2.0;

        g_tooltip_bg.frame = NSMakeRect(0, 0, panelW, panelH);
        g_tooltip_label.frame = NSMakeRect(padX, padY, textW, textH);

        NSRect wf = win.frame;
        CGFloat centerX = wf.origin.x + (CGFloat)x_pt + (CGFloat)w_pt * 0.5;
        CGFloat elemTop = wf.origin.y + wf.size.height - (CGFloat)y_pt;
        CGFloat elemBottom = elemTop - (CGFloat)h_pt;
        NSScreen *scr = win.screen ?: [NSScreen mainScreen];
        NSRect screenFrame = scr ? scr.visibleFrame : NSMakeRect(0, 0, 1920, 1080);

        CGFloat tipY = elemBottom - 6.0 - panelH;
        if (tipY < screenFrame.origin.y + 4.0) {
            tipY = elemTop + 6.0;
        }
        CGFloat tipX = centerX - panelW * 0.5;
        CGFloat minX = screenFrame.origin.x + 6.0;
        CGFloat maxX = NSMaxX(screenFrame) - panelW - 6.0;
        if (tipX < minX) tipX = minX;
        if (tipX > maxX) tipX = maxX;

        [g_tooltip_panel setFrame:NSMakeRect(round(tipX), round(tipY), panelW, panelH) display:YES];
        [g_tooltip_panel orderFrontRegardless];
    });
}

static char kToolbarTrackerKey = 0;

@interface SpotInkToolbarTracker : NSObject
@property (nonatomic, weak) NSWindow *window;
@property (nonatomic, strong) NSTrackingArea *trackingArea;
@property (nonatomic, assign) int32_t cursorKind;
@end

@implementation SpotInkToolbarTracker

- (void)applyDesiredCursor {
    NSCursor *c = [NSCursor arrowCursor];
    if (_cursorKind == 1) {
        c = [NSCursor pointingHandCursor];
    } else if (_cursorKind == 2) {
        c = [NSCursor openHandCursor];
    }
    [c set];
}

- (void)mouseMoved:(NSEvent *)event {
    NSWindow *win = _window;
    if (!win || !win.contentView) return;
    if (!win.isKeyWindow) {
        NSPoint pt = [win.contentView convertPoint:event.locationInWindow fromView:nil];
        NSView *hit = [win.contentView hitTest:pt];
        if (hit) {
            [hit mouseMoved:event];
        }
    }
    [self applyDesiredCursor];
}

- (void)mouseEntered:(NSEvent *)event {
    [self mouseMoved:event];
}

- (void)cursorUpdate:(NSEvent *)event {
    (void)event;
    [self applyDesiredCursor];
}

- (void)mouseExited:(NSEvent *)event {
    (void)event;
    _cursorKind = 0;
    [[NSCursor arrowCursor] set];
    hide_tooltip_on_main();
}

@end

void spotink_mac_configure_toolbar_window(void *ns_window_ptr) {
    if (!ns_window_ptr) return;
    NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
    run_on_main_sync(^{
        win.collectionBehavior =
            NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary |
            NSWindowCollectionBehaviorStationary;
        win.hidesOnDeactivate = NO;
        win.acceptsMouseMovedEvents = YES;
        win.allowsToolTipsWhenApplicationIsInactive = YES;
        [win setLevel:(NSStatusWindowLevel + 4)];

        if (win.contentView && !objc_getAssociatedObject(win, &kToolbarTrackerKey)) {
            SpotInkToolbarTracker *tracker = [SpotInkToolbarTracker new];
            tracker.window = win;
            tracker.cursorKind = 0;
            NSTrackingAreaOptions opts =
                NSTrackingMouseMoved |
                NSTrackingMouseEnteredAndExited |
                NSTrackingCursorUpdate |
                NSTrackingActiveAlways |
                NSTrackingInVisibleRect;
            NSTrackingArea *area = [[NSTrackingArea alloc] initWithRect:NSZeroRect
                                                                options:opts
                                                                  owner:tracker
                                                               userInfo:nil];
            tracker.trackingArea = area;
            [win.contentView addTrackingArea:area];
            objc_setAssociatedObject(win, &kToolbarTrackerKey, tracker, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        }
    });
}

void spotink_mac_set_toolbar_cursor(void *ns_window_ptr, int32_t kind) {
    if (!ns_window_ptr) return;
    NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
    run_on_main_sync(^{
        SpotInkToolbarTracker *tracker = objc_getAssociatedObject(win, &kToolbarTrackerKey);
        if (tracker) {
            tracker.cursorKind = kind;
            [tracker applyDesiredCursor];
        }
    });
}

// ============================================================================
// Overlay Panel + Metal View
// ============================================================================

@interface SpotInkOverlayView : NSView
@property (nonatomic, assign) SpotInkMouseCb mouseCb;
@property (nonatomic, assign) void *cbCtx;
@property (nonatomic, assign) float dpiScale;
@end

@implementation SpotInkOverlayView

- (CALayer *)makeBackingLayer {
    return [CAMetalLayer layer];
}

- (BOOL)wantsUpdateLayer {
    return YES;
}

- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    (void)event;
    return YES;
}

- (void)emitMouseKind:(int32_t)kind event:(NSEvent *)ev {
    if (!_mouseCb) return;
    NSPoint pt = [self convertPoint:ev.locationInWindow fromView:nil];
    CGFloat scale = _dpiScale > 0.5f ? (CGFloat)_dpiScale : 1.0;
    SpotInkMacMouseEvent out = {0};
    out.kind = kind;
    out.x_px = (float)(pt.x * scale);
    out.y_px = (float)(pt.y * scale);
    out.wheel_delta = (kind == 4) ? (float)ev.scrollingDeltaY : 0.0f;
    out.modifiers = mods_from_nsevent(ev.modifierFlags);
    _mouseCb(_cbCtx, out);
}

- (void)mouseDown:(NSEvent *)event {
    [self emitMouseKind:0 event:event];
}

- (void)mouseMoved:(NSEvent *)event {
    [self emitMouseKind:1 event:event];
}

- (void)mouseDragged:(NSEvent *)event {
    [self emitMouseKind:1 event:event];
}

- (void)mouseUp:(NSEvent *)event {
    [self emitMouseKind:2 event:event];
}

- (void)rightMouseUp:(NSEvent *)event {
    [self emitMouseKind:3 event:event];
}

- (void)scrollWheel:(NSEvent *)event {
    [self emitMouseKind:4 event:event];
}

@end

@interface SpotInkOverlayPanel : NSPanel
@end

@implementation SpotInkOverlayPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface SpotInkOverlayHolder : NSObject
@property (nonatomic, strong) SpotInkOverlayPanel *panel;
@property (nonatomic, strong) SpotInkOverlayView *view;
@property (nonatomic, strong) CAMetalLayer *metalLayer;
@end

@implementation SpotInkOverlayHolder
@end

void *spotink_mac_overlay_create(
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    SpotInkMouseCb cb,
    void *ctx
) {
    __block SpotInkOverlayHolder *holder = nil;
    run_on_main_sync(^{
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        SpotInkOverlayPanel *panel = [[SpotInkOverlayPanel alloc]
            initWithContentRect:rect
                      styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                        backing:NSBackingStoreBuffered
                          defer:NO];
        panel.opaque = NO;
        panel.backgroundColor = [NSColor clearColor];
        panel.hasShadow = NO;
        panel.ignoresMouseEvents = YES;
        panel.acceptsMouseMovedEvents = YES;
        panel.hidesOnDeactivate = NO;
        panel.sharingType = NSWindowSharingNone;
        panel.collectionBehavior =
            NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary |
            NSWindowCollectionBehaviorStationary;
        [panel setLevel:(NSStatusWindowLevel + 2)];

        SpotInkOverlayView *view = [[SpotInkOverlayView alloc] initWithFrame:NSMakeRect(0, 0, rect.size.width, rect.size.height)];
        view.mouseCb = cb;
        view.cbCtx = ctx;
        view.dpiScale = dpi_scale;

        CGFloat scale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
        CAMetalLayer *metalLayer = [CAMetalLayer layer];
        metalLayer.contentsScale = scale;
        metalLayer.drawableSize = CGSizeMake(fmax((CGFloat)w_px, 1.0), fmax((CGFloat)h_px, 1.0));
        metalLayer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        metalLayer.opaque = NO;
        view.layer = metalLayer;
        view.wantsLayer = YES;

        panel.contentView = view;
        [panel orderFrontRegardless];

        holder = [SpotInkOverlayHolder new];
        holder.panel = panel;
        holder.view = view;
        holder.metalLayer = metalLayer;
    });
    return (__bridge_retained void *)holder;
}

void *spotink_mac_overlay_metal_layer(void *handle) {
    if (!handle) return NULL;
    SpotInkOverlayHolder *holder = (__bridge SpotInkOverlayHolder *)handle;
    return (__bridge void *)holder.metalLayer;
}

void spotink_mac_overlay_set_frame(
    void *handle,
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale
) {
    if (!handle) return;
    SpotInkOverlayHolder *holder = (__bridge SpotInkOverlayHolder *)handle;
    run_on_main_sync(^{
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        [holder.panel setFrame:rect display:YES];
        holder.view.dpiScale = dpi_scale;
        holder.view.frame = NSMakeRect(0, 0, rect.size.width, rect.size.height);
        holder.metalLayer.contentsScale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
        holder.metalLayer.drawableSize = CGSizeMake(fmax((CGFloat)w_px, 1.0), fmax((CGFloat)h_px, 1.0));
        [holder.panel orderFrontRegardless];
    });
}

void spotink_mac_overlay_set_click_through(void *handle, uint8_t click_through) {
    if (!handle) return;
    SpotInkOverlayHolder *holder = (__bridge SpotInkOverlayHolder *)handle;
    run_on_main_sync(^{
        BOOL ig = (click_through != 0);
        holder.panel.ignoresMouseEvents = ig;
        if (!ig) {
            [holder.panel orderFrontRegardless];
        }
    });
}

void spotink_mac_overlay_set_exclude_from_capture(void *handle, uint8_t exclude) {
    if (!handle) return;
    SpotInkOverlayHolder *holder = (__bridge SpotInkOverlayHolder *)handle;
    run_on_main_sync(^{
        holder.panel.sharingType = exclude ? NSWindowSharingNone : NSWindowSharingReadOnly;
    });
}

void spotink_mac_overlay_destroy(void *handle) {
    if (!handle) return;
    SpotInkOverlayHolder *holder = (__bridge_transfer SpotInkOverlayHolder *)handle;
    run_on_main_sync(^{
        [holder.panel orderOut:nil];
        [holder.panel close];
        holder.metalLayer = nil;
        holder.panel = nil;
        holder.view = nil;
    });
}

// ============================================================================
// Hollow Region Capture Frame Panel
// ============================================================================

typedef enum {
    RFDragNone = 0,
    RFDragMove,
    RFDragL,
    RFDragR,
    RFDragT,
    RFDragB,
    RFDragTL,
    RFDragTR,
    RFDragBL,
    RFDragBR
} RFDragMode;

@interface SpotInkRegionView : NSView
@property (nonatomic, assign) float dpiScale;
@property (nonatomic, assign) int32_t aspectMode;
@property (nonatomic, assign) int32_t monX;
@property (nonatomic, assign) int32_t monY;
@property (nonatomic, assign) int32_t monW;
@property (nonatomic, assign) int32_t monH;
@property (nonatomic, assign) SpotInkRegionCb regionCb;
@property (nonatomic, assign) void *cbCtx;
@property (nonatomic, assign) RFDragMode dragMode;
@property (nonatomic, assign) NSPoint dragStartScreenPt;
@property (nonatomic, assign) NSRect dragStartFramePt;
@end

@implementation SpotInkRegionView

- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    (void)event;
    return YES;
}

- (RFDragMode)hitModeAtLocalPoint:(NSPoint)pt {
    NSRect b = self.bounds;
    CGFloat rim = 14.0;
    BOOL onL = pt.x <= rim;
    BOOL onR = pt.x >= b.size.width - rim;
    BOOL onT = pt.y <= rim;
    BOOL onB = pt.y >= b.size.height - rim;

    if (onL && onT) return RFDragTL;
    if (onR && onT) return RFDragTR;
    if (onL && onB) return RFDragBL;
    if (onR && onB) return RFDragBR;
    if (onL) return RFDragL;
    if (onR) return RFDragR;
    if (onT) return RFDragT;
    if (onB) return RFDragB;
    return RFDragNone;
}

- (NSView *)hitTest:(NSPoint)point {
    NSPoint local = [self convertPoint:point fromView:self.superview];
    if (!NSPointInRect(local, self.bounds)) return nil;
    return ([self hitModeAtLocalPoint:local] != RFDragNone) ? self : nil;
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    [[NSColor clearColor] setFill];
    NSRectFill(self.bounds);

    NSRect r = NSInsetRect(self.bounds, 1.5, 1.5);
    NSBezierPath *border = [NSBezierPath bezierPathWithRect:r];
    border.lineWidth = 3.0;
    [[NSColor colorWithSRGBRed:0.22 green:0.74 blue:0.97 alpha:0.95] setStroke];
    [border stroke];

    // Subtle corner grab handles
    [[NSColor colorWithSRGBRed:0.22 green:0.74 blue:0.97 alpha:1.0] setFill];
    CGFloat sz = 7.0;
    NSRect corners[4] = {
        NSMakeRect(0, 0, sz, sz),
        NSMakeRect(self.bounds.size.width - sz, 0, sz, sz),
        NSMakeRect(0, self.bounds.size.height - sz, sz, sz),
        NSMakeRect(self.bounds.size.width - sz, self.bounds.size.height - sz, sz, sz)
    };
    for (int i = 0; i < 4; i++) {
        NSRectFill(corners[i]);
    }
}

- (void)mouseDown:(NSEvent *)event {
    NSPoint local = [self convertPoint:event.locationInWindow fromView:nil];
    RFDragMode mode = [self hitModeAtLocalPoint:local];
    if (mode == RFDragNone) return;

    // Holding Option or hitting top border allows smooth whole-frame drag
    if (mode == RFDragT && local.x > 24.0 && local.x < self.bounds.size.width - 24.0) {
        _dragMode = RFDragMove;
    } else {
        _dragMode = mode;
    }
    _dragStartScreenPt = [NSEvent mouseLocation];
    _dragStartFramePt = self.window.frame;
}

- (void)mouseDragged:(NSEvent *)event {
    (void)event;
    if (_dragMode == RFDragNone) return;

    NSPoint cur = [NSEvent mouseLocation];
    CGFloat dx = cur.x - _dragStartScreenPt.x;
    CGFloat dy = cur.y - _dragStartScreenPt.y; // AppKit screen: +y is up
    CGFloat scale = _dpiScale > 0.5f ? (CGFloat)_dpiScale : 1.0;

    NSRect monPt = appkit_rect_from_px(_monX, _monY, _monW, _monH, _dpiScale);
    CGFloat minW = 240.0 / scale;
    CGFloat minH = 180.0 / scale;
    NSRect f = _dragStartFramePt;

    if (_dragMode == RFDragMove) {
        f.origin.x = fmin(fmax(f.origin.x + dx, monPt.origin.x), monPt.origin.x + monPt.size.width - f.size.width);
        f.origin.y = fmin(fmax(f.origin.y + dy, monPt.origin.y), monPt.origin.y + monPt.size.height - f.size.height);
    } else {
        CGFloat left = f.origin.x;
        CGFloat right = f.origin.x + f.size.width;
        CGFloat bottom = f.origin.y;
        CGFloat top = f.origin.y + f.size.height;

        if (_dragMode == RFDragL || _dragMode == RFDragTL || _dragMode == RFDragBL) left += dx;
        if (_dragMode == RFDragR || _dragMode == RFDragTR || _dragMode == RFDragBR) right += dx;
        if (_dragMode == RFDragT || _dragMode == RFDragTL || _dragMode == RFDragTR) top += dy;
        if (_dragMode == RFDragB || _dragMode == RFDragBL || _dragMode == RFDragBR) bottom += dy;

        if (right - left < minW) {
            if (_dragMode == RFDragL || _dragMode == RFDragTL || _dragMode == RFDragBL) left = right - minW;
            else right = left + minW;
        }
        if (top - bottom < minH) {
            if (_dragMode == RFDragB || _dragMode == RFDragBL || _dragMode == RFDragBR) bottom = top - minH;
            else top = bottom + minH;
        }

        CGFloat w = right - left;
        CGFloat h = top - bottom;
        if (_aspectMode == 1 || _aspectMode == 2) {
            CGFloat targetRatio = (_aspectMode == 1) ? (16.0 / 9.0) : (9.0 / 16.0);
            if (_dragMode == RFDragT || _dragMode == RFDragB) {
                w = fmax(minW, h * targetRatio);
                left = _dragStartFramePt.origin.x + (_dragStartFramePt.size.width - w) * 0.5;
            } else {
                h = fmax(minH, w / targetRatio);
                if (_dragMode == RFDragT || _dragMode == RFDragTL || _dragMode == RFDragTR) {
                    top = bottom + h;
                } else {
                    bottom = top - h;
                }
            }
        }

        w = fmin(w, monPt.size.width);
        h = fmin(h, monPt.size.height);
        left = fmin(fmax(left, monPt.origin.x), monPt.origin.x + monPt.size.width - w);
        bottom = fmin(fmax(bottom, monPt.origin.y), monPt.origin.y + monPt.size.height - h);
        f = NSMakeRect(left, bottom, w, h);
    }

    [self.window setFrame:f display:YES];
    if (_regionCb) {
        CGFloat primary_h = primary_screen_pt_height();
        int32_t rx = (int32_t)llround(f.origin.x * scale);
        int32_t ry = (int32_t)llround((primary_h - f.origin.y - f.size.height) * scale);
        int32_t rw = (int32_t)llround(f.size.width * scale);
        int32_t rh = (int32_t)llround(f.size.height * scale);
        _regionCb(_cbCtx, rx, ry, rw, rh);
    }
}

- (void)mouseUp:(NSEvent *)event {
    (void)event;
    _dragMode = RFDragNone;
}

@end

@interface SpotInkRegionHolder : NSObject
@property (nonatomic, strong) SpotInkOverlayPanel *panel;
@property (nonatomic, strong) SpotInkRegionView *view;
@end

@implementation SpotInkRegionHolder
@end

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
) {
    __block SpotInkRegionHolder *holder = nil;
    run_on_main_sync(^{
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        SpotInkOverlayPanel *panel = [[SpotInkOverlayPanel alloc]
            initWithContentRect:rect
                      styleMask:(NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel)
                        backing:NSBackingStoreBuffered
                          defer:NO];
        panel.opaque = NO;
        panel.backgroundColor = [NSColor clearColor];
        panel.hasShadow = NO;
        panel.hidesOnDeactivate = NO;
        panel.sharingType = NSWindowSharingNone;
        panel.collectionBehavior =
            NSWindowCollectionBehaviorCanJoinAllSpaces |
            NSWindowCollectionBehaviorFullScreenAuxiliary |
            NSWindowCollectionBehaviorStationary;
        [panel setLevel:(NSStatusWindowLevel + 3)];

        SpotInkRegionView *view = [[SpotInkRegionView alloc] initWithFrame:NSMakeRect(0, 0, rect.size.width, rect.size.height)];
        view.dpiScale = dpi_scale;
        view.aspectMode = aspect_mode;
        view.monX = mon_x;
        view.monY = mon_y;
        view.monW = mon_w;
        view.monH = mon_h;
        view.regionCb = cb;
        view.cbCtx = ctx;

        panel.contentView = view;
        [panel orderFrontRegardless];

        holder = [SpotInkRegionHolder new];
        holder.panel = panel;
        holder.view = view;
    });
    return (__bridge_retained void *)holder;
}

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
) {
    if (!handle) return;
    SpotInkRegionHolder *holder = (__bridge SpotInkRegionHolder *)handle;
    run_on_main_sync(^{
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        holder.view.dpiScale = dpi_scale;
        holder.view.aspectMode = aspect_mode;
        holder.view.monX = mon_x;
        holder.view.monY = mon_y;
        holder.view.monW = mon_w;
        holder.view.monH = mon_h;
        [holder.panel setFrame:rect display:YES];
        holder.view.frame = NSMakeRect(0, 0, rect.size.width, rect.size.height);
        [holder.view setNeedsDisplay:YES];
    });
}

void spotink_mac_region_destroy(void *handle) {
    if (!handle) return;
    SpotInkRegionHolder *holder = (__bridge_transfer SpotInkRegionHolder *)handle;
    run_on_main_sync(^{
        [holder.panel orderOut:nil];
        [holder.panel close];
        holder.panel = nil;
        holder.view = nil;
    });
}

// ============================================================================
// Live Output Window
// ============================================================================

@interface SpotInkLiveMetalView : NSView
@end

@implementation SpotInkLiveMetalView
- (CALayer *)makeBackingLayer {
    return [CAMetalLayer layer];
}

- (BOOL)wantsUpdateLayer {
    return YES;
}
@end

@interface SpotInkLiveOutputWindow : NSWindow
@end

@implementation SpotInkLiveOutputWindow
- (void)performMiniaturize:(id)sender {
    (void)sender;
    [self orderBack:nil];
}

- (void)miniaturize:(id)sender {
    (void)sender;
    [self orderBack:nil];
}
@end

@interface SpotInkLiveOutputDelegate : NSObject <NSWindowDelegate>
@property (nonatomic, assign) SpotInkLiveOutputClosedCb closedCb;
@property (nonatomic, assign) void *cbCtx;
@end

@implementation SpotInkLiveOutputDelegate
- (BOOL)windowShouldClose:(NSWindow *)sender {
    (void)sender;
    if (_closedCb) {
        _closedCb(_cbCtx);
    }
    return NO;
}
@end

@interface SpotInkLiveOutputHolder : NSObject
@property (nonatomic, strong) NSWindow *window;
@property (nonatomic, strong) SpotInkLiveMetalView *view;
@property (nonatomic, strong) CAMetalLayer *metalLayer;
@property (nonatomic, strong) SpotInkLiveOutputDelegate *delegate;
@end

@implementation SpotInkLiveOutputHolder
@end

void *spotink_mac_live_output_create(
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale,
    SpotInkLiveOutputClosedCb cb,
    void *ctx
) {
    __block SpotInkLiveOutputHolder *holder = nil;
    run_on_main_sync(^{
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        NSWindowStyleMask style =
            NSWindowStyleMaskTitled |
            NSWindowStyleMaskClosable |
            NSWindowStyleMaskMiniaturizable |
            NSWindowStyleMaskResizable;
        NSWindow *win = [[SpotInkLiveOutputWindow alloc]
            initWithContentRect:rect
                      styleMask:style
                        backing:NSBackingStoreBuffered
                          defer:NO];
        win.title = @"SpotInk 直播共享输出";
        win.releasedWhenClosed = NO;
        win.sharingType = NSWindowSharingReadOnly;
        win.backgroundColor = [NSColor colorWithSRGBRed:0.05 green:0.05 blue:0.07 alpha:1.0];
        win.minSize = NSMakeSize(240, 160);

        SpotInkLiveOutputDelegate *del = [SpotInkLiveOutputDelegate new];
        del.closedCb = cb;
        del.cbCtx = ctx;
        win.delegate = del;

        SpotInkLiveMetalView *view = [[SpotInkLiveMetalView alloc] initWithFrame:NSMakeRect(0, 0, rect.size.width, rect.size.height)];
        CGFloat scale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
        CAMetalLayer *ml = [CAMetalLayer layer];
        ml.contentsScale = scale;
        ml.drawableSize = CGSizeMake(fmax((CGFloat)w_px, 1.0), fmax((CGFloat)h_px, 1.0));
        ml.pixelFormat = MTLPixelFormatBGRA8Unorm;
        ml.opaque = YES;
        view.layer = ml;
        view.wantsLayer = YES;

        win.contentView = view;
        [win orderFrontRegardless];

        holder = [SpotInkLiveOutputHolder new];
        holder.window = win;
        holder.view = view;
        holder.metalLayer = ml;
        holder.delegate = del;
    });
    return (__bridge_retained void *)holder;
}

void *spotink_mac_live_output_metal_layer(void *handle) {
    if (!handle) return NULL;
    SpotInkLiveOutputHolder *holder = (__bridge SpotInkLiveOutputHolder *)handle;
    return (__bridge void *)holder.metalLayer;
}

void spotink_mac_live_output_get_size_px(
    void *handle,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t *out_minimized
) {
    if (!handle) return;
    SpotInkLiveOutputHolder *holder = (__bridge SpotInkLiveOutputHolder *)handle;
    run_on_main_sync(^{
        BOOL mini = holder.window.isMiniaturized;
        if (mini) {
            [holder.window deminiaturize:nil];
            [holder.window orderBack:nil];
            mini = holder.window.isMiniaturized;
        }
        NSRect content = holder.view.bounds;
        CGFloat scale = holder.window.backingScaleFactor > 0.5 ? holder.window.backingScaleFactor : 1.0;
        if (out_minimized) *out_minimized = mini ? 1 : 0;
        if (out_w) *out_w = (uint32_t)llround(fmax(content.size.width * scale, 1.0));
        if (out_h) *out_h = (uint32_t)llround(fmax(content.size.height * scale, 1.0));
    });
}

void spotink_mac_live_output_send_to_bottom(void *handle) {
    if (!handle) return;
    SpotInkLiveOutputHolder *holder = (__bridge SpotInkLiveOutputHolder *)handle;
    run_on_main_sync(^{
        [holder.window orderBack:nil];
    });
}

void spotink_mac_live_output_reset_position(
    void *handle,
    int32_t x_px,
    int32_t y_px,
    int32_t w_px,
    int32_t h_px,
    float dpi_scale
) {
    if (!handle) return;
    SpotInkLiveOutputHolder *holder = (__bridge SpotInkLiveOutputHolder *)handle;
    run_on_main_sync(^{
        if (holder.window.isMiniaturized) {
            [holder.window deminiaturize:nil];
        }
        NSRect rect = appkit_rect_from_px(x_px, y_px, w_px, h_px, dpi_scale);
        [holder.window setFrame:rect display:YES];
        holder.metalLayer.contentsScale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
        [holder.window orderFrontRegardless];
    });
}

void spotink_mac_live_output_adapt_size(
    void *handle,
    int32_t content_w_px,
    int32_t content_h_px,
    float dpi_scale
) {
    if (!handle || content_w_px <= 0 || content_h_px <= 0) return;
    SpotInkLiveOutputHolder *holder = (__bridge SpotInkLiveOutputHolder *)handle;
    run_on_main_sync(^{
        NSWindow *win = holder.window;
        if (!win) return;
        if (win.inLiveResize || win.isZoomed || (win.styleMask & NSWindowStyleMaskFullScreen) != 0) {
            return;
        }
        CGFloat scale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : (win.backingScaleFactor > 0.5 ? win.backingScaleFactor : 1.0);
        CGFloat cw = fmax((CGFloat)content_w_px / scale, 240.0);
        CGFloat ch = fmax((CGFloat)content_h_px / scale, 160.0);

        NSRect curFrame = win.frame;
        NSRect targetFrame = [win frameRectForContentRect:NSMakeRect(0.0, 0.0, cw, ch)];
        CGFloat topEdge = NSMaxY(curFrame);
        NSRect nextFrame = NSMakeRect(
            curFrame.origin.x,
            topEdge - targetFrame.size.height,
            targetFrame.size.width,
            targetFrame.size.height
        );

        NSScreen *scr = win.screen ?: NSScreen.mainScreen ?: NSScreen.screens.firstObject;
        if (scr) {
            NSRect vis = scr.visibleFrame;
            if (nextFrame.size.width > vis.size.width) nextFrame.size.width = vis.size.width;
            if (nextFrame.size.height > vis.size.height) nextFrame.size.height = vis.size.height;
            if (nextFrame.origin.x + nextFrame.size.width > NSMaxX(vis)) {
                nextFrame.origin.x = NSMaxX(vis) - nextFrame.size.width;
            }
            if (nextFrame.origin.x < vis.origin.x) {
                nextFrame.origin.x = vis.origin.x;
            }
            if (nextFrame.origin.y < vis.origin.y) {
                nextFrame.origin.y = vis.origin.y;
            }
            if (nextFrame.origin.y + nextFrame.size.height > NSMaxY(vis)) {
                nextFrame.origin.y = NSMaxY(vis) - nextFrame.size.height;
            }
        }

        if (fabs(nextFrame.origin.x - curFrame.origin.x) >= 1.0 ||
            fabs(nextFrame.origin.y - curFrame.origin.y) >= 1.0 ||
            fabs(nextFrame.size.width - curFrame.size.width) >= 1.0 ||
            fabs(nextFrame.size.height - curFrame.size.height) >= 1.0) {
            [win setFrame:nextFrame display:YES animate:NO];
        }
        holder.metalLayer.contentsScale = scale;
    });
}

void spotink_mac_live_output_destroy(void *handle) {
    if (!handle) return;
    SpotInkLiveOutputHolder *holder = (__bridge_transfer SpotInkLiveOutputHolder *)handle;
    run_on_main_sync(^{
        holder.window.delegate = nil;
        [holder.window orderOut:nil];
        [holder.window close];
        holder.metalLayer = nil;
        holder.window = nil;
        holder.view = nil;
        holder.delegate = nil;
    });
}

// ============================================================================
// Window Enumeration & ScreenCaptureKit 60fps Capture
// ============================================================================

static SCShareableContent *fetch_shareable_content_sync(void) API_AVAILABLE(macos(12.3)) {
    __block SCShareableContent *result = nil;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES
                                               onScreenWindowsOnly:YES
                                                 completionHandler:^(SCShareableContent *content, NSError *error) {
        (void)error;
        result = content;
        dispatch_semaphore_signal(sem);
    }];
    dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.5 * NSEC_PER_SEC)));
    return result;
}

uint32_t spotink_mac_enumerate_windows(SpotInkMacWindowInfo *out_list, uint32_t cap) {
    if (!out_list || cap == 0) return 0;
    pid_t self_pid = [NSProcessInfo processInfo].processIdentifier;
    __block uint32_t written = 0;

    if (@available(macOS 12.3, *)) {
        if (CGPreflightScreenCaptureAccess()) {
            SCShareableContent *content = fetch_shareable_content_sync();
            if (content) {
                for (SCWindow *w in content.windows) {
                    if (written >= cap) break;
                    if (!w.isOnScreen) continue;
                    if (w.owningApplication && w.owningApplication.processID == self_pid) continue;
                    if (w.frame.size.width < 80 || w.frame.size.height < 60) continue;
                    NSString *title = w.title ?: @"";
                    if (title.length == 0 || [title hasPrefix:@"SpotInk"]) continue;
                    NSString *proc = w.owningApplication.applicationName ?: @"macOS App";
                    SpotInkMacWindowInfo *dst = &out_list[written++];
                    dst->window_id = w.windowID;
                    dst->width = (int32_t)llround(w.frame.size.width);
                    dst->height = (int32_t)llround(w.frame.size.height);
                    copy_cstr(dst->title, sizeof(dst->title), title);
                    copy_cstr(dst->process_name, sizeof(dst->process_name), proc);
                }
                return written;
            }
        }
    }

    CFArrayRef arr = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID
    );
    if (!arr) return 0;
    CFIndex total = CFArrayGetCount(arr);
    for (CFIndex i = 0; i < total && written < cap; i++) {
        NSDictionary *dict = (__bridge NSDictionary *)CFArrayGetValueAtIndex(arr, i);
        NSNumber *pidNum = dict[(id)kCGWindowOwnerPID];
        if (pidNum && pidNum.intValue == self_pid) continue;
        NSString *title = dict[(id)kCGWindowName];
        if (!title || title.length == 0 || [title hasPrefix:@"SpotInk"]) continue;
        NSDictionary *bdict = dict[(id)kCGWindowBounds];
        CGRect r = CGRectZero;
        if (!bdict || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bdict, &r)) continue;
        if (r.size.width < 80 || r.size.height < 60) continue;

        NSNumber *wid = dict[(id)kCGWindowNumber];
        NSString *proc = dict[(id)kCGWindowOwnerName] ?: @"macOS App";
        SpotInkMacWindowInfo *dst = &out_list[written++];
        dst->window_id = wid ? wid.unsignedIntValue : 0;
        dst->width = (int32_t)llround(r.size.width);
        dst->height = (int32_t)llround(r.size.height);
        copy_cstr(dst->title, sizeof(dst->title), title);
        copy_cstr(dst->process_name, sizeof(dst->process_name), proc);
    }
    CFRelease(arr);
    return written;
}

uint8_t spotink_mac_get_window_bounds_px(
    uint32_t window_id,
    float dpi_scale,
    int32_t *out_x,
    int32_t *out_y,
    int32_t *out_w,
    int32_t *out_h
) {
    if (window_id == 0) return 0;
    CFArrayRef arr = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, (CGWindowID)window_id);
    if (!arr) return 0;
    uint8_t found = 0;
    if (CFArrayGetCount(arr) > 0) {
        NSDictionary *dict = (__bridge NSDictionary *)CFArrayGetValueAtIndex(arr, 0);
        NSDictionary *bdict = dict[(id)kCGWindowBounds];
        CGRect r = CGRectZero;
        if (bdict && CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bdict, &r)) {
            CGFloat scale = dpi_scale > 0.5f ? (CGFloat)dpi_scale : 1.0;
            if (out_x) *out_x = (int32_t)llround(r.origin.x * scale);
            if (out_y) *out_y = (int32_t)llround(r.origin.y * scale);
            if (out_w) *out_w = (int32_t)llround(r.size.width * scale);
            if (out_h) *out_h = (int32_t)llround(r.size.height * scale);
            found = 1;
        }
    }
    CFRelease(arr);
    return found;
}

@interface SpotInkStreamOutput : NSObject <SCStreamOutput>
@property (nonatomic, assign) SpotInkFrameCb frameCb;
@property (nonatomic, assign) void *cbCtx;
@property (nonatomic, assign) uint8_t isWindow;
@property (nonatomic, strong) SCStream *stream;
@property (nonatomic, strong) dispatch_queue_t sampleQueue;
@end

@implementation SpotInkStreamOutput

- (void)stream:(SCStream *)stream
didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
        ofType:(SCStreamOutputType)type API_AVAILABLE(macos(12.3)) {
    (void)stream;
    if (type != SCStreamOutputTypeScreen || !_frameCb) return;
    CVImageBufferRef imageBuffer = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (!imageBuffer) return;

    if (CVPixelBufferLockBaseAddress(imageBuffer, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        return;
    }
    uint32_t width = (uint32_t)CVPixelBufferGetWidth(imageBuffer);
    uint32_t height = (uint32_t)CVPixelBufferGetHeight(imageBuffer);
    uint32_t stride = (uint32_t)CVPixelBufferGetBytesPerRow(imageBuffer);
    const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(imageBuffer);
    if (base && width > 0 && height > 0) {
        _frameCb(_cbCtx, width, height, base, stride, _isWindow);
    }
    CVPixelBufferUnlockBaseAddress(imageBuffer, kCVPixelBufferLock_ReadOnly);
}

@end

void *spotink_mac_capture_start_display(
    uint32_t display_id,
    uint32_t width_px,
    uint32_t height_px,
    SpotInkFrameCb cb,
    void *ctx
) {
    if (@available(macOS 12.3, *)) {
        if (!CGPreflightScreenCaptureAccess()) return NULL;
        SCShareableContent *content = fetch_shareable_content_sync();
        if (!content) return NULL;

        SCDisplay *targetDisplay = nil;
        for (SCDisplay *d in content.displays) {
            if (d.displayID == display_id || (display_id == 0 && targetDisplay == nil)) {
                targetDisplay = d;
                if (d.displayID == display_id) break;
            }
        }
        if (!targetDisplay) targetDisplay = content.displays.firstObject;
        if (!targetDisplay) return NULL;

        pid_t self_pid = [NSProcessInfo processInfo].processIdentifier;
        NSMutableArray<SCRunningApplication *> *excluded = [NSMutableArray array];
        for (SCRunningApplication *app in content.applications) {
            if (app.processID == self_pid) {
                [excluded addObject:app];
            }
        }

        SCContentFilter *filter = [[SCContentFilter alloc]
            initWithDisplay:targetDisplay
            excludingApplications:excluded
            exceptingWindows:@[]];

        SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
        cfg.width = width_px > 0 ? width_px : (size_t)targetDisplay.width;
        cfg.height = height_px > 0 ? height_px : (size_t)targetDisplay.height;
        cfg.pixelFormat = kCVPixelFormatType_32BGRA;
        cfg.minimumFrameInterval = CMTimeMake(1, 60);
        cfg.showsCursor = YES;
        cfg.queueDepth = 3;

        SpotInkStreamOutput *out = [SpotInkStreamOutput new];
        out.frameCb = cb;
        out.cbCtx = ctx;
        out.isWindow = 0;
        out.sampleQueue = dispatch_queue_create("com.bytemvp.spotink.scdisplay", DISPATCH_QUEUE_SERIAL);

        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:nil];
        NSError *err = nil;
        [stream addStreamOutput:out type:SCStreamOutputTypeScreen sampleHandlerQueue:out.sampleQueue error:&err];
        if (err) return NULL;

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block BOOL started = NO;
        [stream startCaptureWithCompletionHandler:^(NSError *startErr) {
            started = (startErr == nil);
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.5 * NSEC_PER_SEC)));
        if (!started) return NULL;

        out.stream = stream;
        return (__bridge_retained void *)out;
    }
    return NULL;
}

void *spotink_mac_capture_start_window(
    uint32_t window_id,
    SpotInkFrameCb cb,
    void *ctx
) {
    if (@available(macOS 12.3, *)) {
        if (window_id == 0 || !CGPreflightScreenCaptureAccess()) return NULL;
        SCShareableContent *content = fetch_shareable_content_sync();
        if (!content) return NULL;

        SCWindow *targetWin = nil;
        for (SCWindow *w in content.windows) {
            if (w.windowID == window_id) {
                targetWin = w;
                break;
            }
        }
        if (!targetWin) return NULL;

        SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:targetWin];
        SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
        cfg.width = (size_t)fmax(targetWin.frame.size.width * 2.0, 320.0);
        cfg.height = (size_t)fmax(targetWin.frame.size.height * 2.0, 200.0);
        cfg.pixelFormat = kCVPixelFormatType_32BGRA;
        cfg.minimumFrameInterval = CMTimeMake(1, 30);
        cfg.showsCursor = NO;
        cfg.queueDepth = 3;

        SpotInkStreamOutput *out = [SpotInkStreamOutput new];
        out.frameCb = cb;
        out.cbCtx = ctx;
        out.isWindow = 1;
        out.sampleQueue = dispatch_queue_create("com.bytemvp.spotink.scwindow", DISPATCH_QUEUE_SERIAL);

        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:nil];
        NSError *err = nil;
        [stream addStreamOutput:out type:SCStreamOutputTypeScreen sampleHandlerQueue:out.sampleQueue error:&err];
        if (err) return NULL;

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block BOOL started = NO;
        [stream startCaptureWithCompletionHandler:^(NSError *startErr) {
            started = (startErr == nil);
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.5 * NSEC_PER_SEC)));
        if (!started) return NULL;

        out.stream = stream;
        return (__bridge_retained void *)out;
    }
    return NULL;
}

void spotink_mac_capture_stop(void *handle) {
    if (!handle) return;
    if (@available(macOS 12.3, *)) {
        SpotInkStreamOutput *out = (__bridge_transfer SpotInkStreamOutput *)handle;
        out.frameCb = NULL;
        SCStream *stream = out.stream;
        out.stream = nil;
        if (stream) {
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            [stream stopCaptureWithCompletionHandler:^(NSError *err) {
                (void)err;
                dispatch_semaphore_signal(sem);
            }];
            dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(0.8 * NSEC_PER_SEC)));
        }
    }
}

// ============================================================================
// Carbon Global Hotkeys + CGEventTap Mouse Wheel & Drawing Hook
// ============================================================================

#define SPOTINK_CARBON_SIG ((OSType)0x53504E4Bu)
#define SPOTINK_MAX_CARBON_HOTKEYS 64

static EventHandlerRef g_carbon_handler = NULL;
static EventHotKeyRef g_carbon_refs[SPOTINK_MAX_CARBON_HOTKEYS];
static uint32_t g_carbon_ref_count = 0;
static SpotInkCarbonHotkeyCb g_carbon_cb = NULL;
static void *g_carbon_ctx = NULL;

static OSStatus carbon_hotkey_handler(
    EventHandlerCallRef nextHandler,
    EventRef theEvent,
    void *userData
) {
    (void)nextHandler;
    (void)userData;
    if (!g_carbon_cb) return eventNotHandledErr;
    EventHotKeyID hkID = { 0, 0 };
    OSStatus err = GetEventParameter(
        theEvent,
        kEventParamDirectObject,
        typeEventHotKeyID,
        NULL,
        sizeof(hkID),
        NULL,
        &hkID
    );
    if (err != noErr || hkID.signature != SPOTINK_CARBON_SIG) {
        return eventNotHandledErr;
    }
    g_carbon_cb(g_carbon_ctx, hkID.id);
    return noErr;
}

static void unregister_carbon_hotkeys_on_main(void) {
    for (uint32_t i = 0; i < g_carbon_ref_count; i++) {
        if (g_carbon_refs[i]) {
            UnregisterEventHotKey(g_carbon_refs[i]);
            g_carbon_refs[i] = NULL;
        }
    }
    g_carbon_ref_count = 0;
}

void spotink_mac_register_carbon_hotkeys(
    const SpotInkMacHotkeySpec *specs,
    uint32_t count,
    uint8_t *out_registered,
    SpotInkCarbonHotkeyCb cb,
    void *ctx
) {
    run_on_main_sync(^{
        unregister_carbon_hotkeys_on_main();
        g_carbon_cb = cb;
        g_carbon_ctx = ctx;

        if (!specs || count == 0 || !cb) {
            return;
        }

        if (!g_carbon_handler) {
            EventTypeSpec eventType = { kEventClassKeyboard, kEventHotKeyPressed };
            InstallApplicationEventHandler(
                NewEventHandlerUPP(carbon_hotkey_handler),
                1,
                &eventType,
                NULL,
                &g_carbon_handler
            );
        }

        uint32_t limit = count < SPOTINK_MAX_CARBON_HOTKEYS ? count : SPOTINK_MAX_CARBON_HOTKEYS;
        for (uint32_t i = 0; i < count; i++) {
            if (out_registered) out_registered[i] = 0;
        }
        for (uint32_t i = 0; i < limit; i++) {
            uint32_t m = specs[i].modifiers;
            UInt32 cmods = 0;
            if (m & 1u) cmods |= shiftKey;
            if (m & 2u) cmods |= controlKey;
            if (m & 4u) cmods |= optionKey;
            if (m & 8u) cmods |= cmdKey;

            EventHotKeyID hkID = { SPOTINK_CARBON_SIG, i };
            EventHotKeyRef hkRef = NULL;
            OSStatus err = RegisterEventHotKey(
                (UInt32)specs[i].keycode,
                cmods,
                hkID,
                GetApplicationEventTarget(),
                0,
                &hkRef
            );
            if (err == noErr && hkRef != NULL) {
                g_carbon_refs[g_carbon_ref_count++] = hkRef;
                if (out_registered) out_registered[i] = 1;
            }
        }
    });
}

void spotink_mac_unregister_carbon_hotkeys(void) {
    run_on_main_sync(^{
        unregister_carbon_hotkeys_on_main();
        g_carbon_cb = NULL;
        g_carbon_ctx = NULL;
    });
}

typedef struct {
    SpotInkHotkeyCb hk_cb;
    SpotInkWheelHookCb wheel_cb;
    SpotInkPermCb perm_cb;
    void *ctx;
    CFMachPortRef tap;
    CFRunLoopRef run_loop;
    pthread_mutex_t lock;
    atomic_int stop_requested;
    pthread_t thread;
} SpotInkEventTapState;

static CGEventRef event_tap_callback(
    CGEventTapProxy proxy,
    CGEventType type,
    CGEventRef event,
    void *refcon
) {
    (void)proxy;
    SpotInkEventTapState *st = (SpotInkEventTapState *)refcon;
    if (!st) return event;

    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (st->tap) {
            CGEventTapEnable(st->tap, true);
        }
        return event;
    }

    uint32_t mods = mods_from_cgflags(CGEventGetFlags(event));
    if (type == kCGEventKeyDown && st->hk_cb) {
        uint16_t keycode = (uint16_t)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
        int64_t is_repeat = CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat);
        if (is_repeat == 0 && st->hk_cb(st->ctx, keycode, mods)) {
            return NULL;
        }
    } else if (type == kCGEventScrollWheel && st->wheel_cb) {
        int32_t delta = (int32_t)CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis1);
        if (delta == 0) {
            double pt_delta = CGEventGetDoubleValueField(event, kCGScrollWheelEventPointDeltaAxis1);
            if (pt_delta > 1.0) delta = 1;
            else if (pt_delta < -1.0) delta = -1;
        }
        if (delta != 0 && st->wheel_cb(st->ctx, delta, mods)) {
            return NULL;
        }
    }

    return event;
}

static void *event_tap_thread_main(void *arg) {
    SpotInkEventTapState *st = (SpotInkEventTapState *)arg;
    CGEventMask mask = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventScrollWheel);

    while (!atomic_load(&st->stop_requested)) {
        if (!AXIsProcessTrusted()) {
            for (int i = 0; i < 6 && !atomic_load(&st->stop_requested); i++) {
                usleep(50000);
            }
            continue;
        }

        CFMachPortRef tap = CGEventTapCreate(
            kCGSessionEventTap,
            kCGHeadInsertEventTap,
            kCGEventTapOptionDefault,
            mask,
            event_tap_callback,
            st
        );
        if (!tap) {
            for (int i = 0; i < 8 && !atomic_load(&st->stop_requested); i++) {
                usleep(50000);
            }
            continue;
        }

        CFRunLoopSourceRef src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0);
        if (!src) {
            CFRelease(tap);
            for (int i = 0; i < 8 && !atomic_load(&st->stop_requested); i++) {
                usleep(50000);
            }
            continue;
        }

        CFRunLoopRef rl = CFRunLoopGetCurrent();
        pthread_mutex_lock(&st->lock);
        st->tap = tap;
        st->run_loop = rl;
        int stopped = atomic_load(&st->stop_requested);
        pthread_mutex_unlock(&st->lock);

        if (!stopped) {
            CFRunLoopAddSource(rl, src, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            if (st->perm_cb) {
                st->perm_cb(st->ctx);
            }
            CFRunLoopRun();
            CFRunLoopRemoveSource(rl, src, kCFRunLoopCommonModes);
        }

        pthread_mutex_lock(&st->lock);
        st->run_loop = NULL;
        st->tap = NULL;
        pthread_mutex_unlock(&st->lock);

        CFRelease(src);
        CFRelease(tap);
    }
    return NULL;
}

void *spotink_mac_event_tap_start(
    SpotInkHotkeyCb hk_cb,
    SpotInkWheelHookCb wheel_cb,
    SpotInkPermCb perm_cb,
    void *ctx
) {
    SpotInkEventTapState *st = (SpotInkEventTapState *)calloc(1, sizeof(SpotInkEventTapState));
    if (!st) return NULL;
    st->hk_cb = hk_cb;
    st->wheel_cb = wheel_cb;
    st->perm_cb = perm_cb;
    st->ctx = ctx;
    pthread_mutex_init(&st->lock, NULL);
    atomic_init(&st->stop_requested, 0);
    if (pthread_create(&st->thread, NULL, event_tap_thread_main, st) != 0) {
        pthread_mutex_destroy(&st->lock);
        free(st);
        return NULL;
    }
    return st;
}

void spotink_mac_event_tap_stop(void *handle) {
    if (!handle) return;
    SpotInkEventTapState *st = (SpotInkEventTapState *)handle;
    atomic_store(&st->stop_requested, 1);
    pthread_mutex_lock(&st->lock);
    CFRunLoopRef rl = st->run_loop;
    pthread_mutex_unlock(&st->lock);
    if (rl) {
        CFRunLoopStop(rl);
    }
    pthread_join(st->thread, NULL);
    pthread_mutex_destroy(&st->lock);
    free(st);
}
