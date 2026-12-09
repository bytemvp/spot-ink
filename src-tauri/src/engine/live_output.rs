use crate::engine::annotation::AnnotationEngine;
use crate::engine::effects::EffectState;
use crate::engine::render::OverlayRenderer;
use crate::state::{MonitorInfo, RegionRect, WM_APP_LIVE_OUTPUT_CLOSED};
use std::time::{Duration, Instant};
use windows::core::{w, Interface, Result};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GetClientRect, GetForegroundWindow, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
    IsHungAppWindow, IsIconic, IsWindowVisible, IsZoomed, PostMessageW, RegisterClassExW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, GWLP_USERDATA,
    GWL_EXSTYLE, GW_HWNDNEXT, GW_HWNDPREV, HWND_BOTTOM, HWND_NOTOPMOST, LR_DEFAULTCOLOR,
    SC_MINIMIZE, SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_CLOSE, WM_CREATE, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_SIZE,
    WM_SYSCOMMAND, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
};

struct OutputWndState {
    notify_hwnd: HWND,
    pending_resize: Option<(u32, u32)>,
    in_size_move: bool,
    minimized_externally: bool,
}

/// Opaque Flip-Model D3D11 output window (`DXGI_SWAP_EFFECT_FLIP_DISCARD`) for OBS Studio and
/// Douyin Live Companion Window Capture. Never sets `WDA_EXCLUDEFROMCAPTURE`, converts minimize
/// requests into `HWND_BOTTOM` placement so DWM / OBS / Douyin capture never freezes, and
/// auto-adapts its client size to the shared source dimensions.
pub struct LiveOutputWindow {
    hwnd: HWND,
    wnd_state: Box<OutputWndState>,
    d2d_context: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    target_bitmap: Option<ID2D1Bitmap1>,
    width: u32,
    height: u32,
    visible: bool,
    last_source_size: Option<(u32, u32)>,
    last_adapt_at: Option<Instant>,
    last_restore_attempt_at: Option<Instant>,
}

impl LiveOutputWindow {
    pub fn new(
        hinstance: HMODULE,
        notify_hwnd: HWND,
        renderer: &OverlayRenderer,
        monitors: &[MonitorInfo],
        active_mon: &MonitorInfo,
        region: RegionRect,
    ) -> Result<Self> {
        unsafe {
            let class_name = w!("SpotInkLiveOutputClass");
            let icon_large = CreateIconFromResourceEx(
                include_bytes!("../../icons/128x128.png"),
                true,
                0x00030000,
                128,
                128,
                LR_DEFAULTCOLOR,
            )
            .unwrap_or_default();
            let icon_small = CreateIconFromResourceEx(
                include_bytes!("../../icons/32x32.png"),
                true,
                0x00030000,
                32,
                32,
                LR_DEFAULTCOLOR,
            )
            .unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(live_output_wnd_proc),
                hInstance: hinstance.into(),
                hIcon: icon_large,
                hIconSm: icon_small,
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let est_nc = estimate_non_client_frame();
            let (wx, wy, ww, wh) =
                compute_initial_output_rect(monitors, active_mon, region, est_nc.0, est_nc.1);
            let mut wnd_state = Box::new(OutputWndState {
                notify_hwnd,
                pending_resize: None,
                in_size_move: false,
                minimized_externally: false,
            });
            let state_ptr: *mut OutputWndState = &mut *wnd_state;

            let hwnd = CreateWindowExW(
                Default::default(),
                class_name,
                w!("SpotInk 直播共享输出（OBS / 抖音窗口采集）"),
                WS_OVERLAPPEDWINDOW,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                hinstance,
                Some(state_ptr as *const _),
            )?;

            let actual_nc = measure_non_client_frame(hwnd);
            if actual_nc != est_nc {
                let (ax, ay, aw, ah) = compute_initial_output_rect(
                    monitors,
                    active_mon,
                    region,
                    actual_nc.0,
                    actual_nc.1,
                );
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    ax,
                    ay,
                    aw,
                    ah,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }

            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = (client.right - client.left).max(1) as u32;
            let ch = (client.bottom - client.top).max(1) as u32;

            let init_res: Result<Self> = (|| {
                let d2d_device = renderer.d2d_device();
                let d2d_context = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
                d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

                let dxgi_device: IDXGIDevice = renderer.d3d_device().cast()?;
                let dxgi_adapter = dxgi_device.GetAdapter()?;
                let dxgi_factory: IDXGIFactory2 = dxgi_adapter.GetParent()?;

                let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: cw,
                    Height: ch,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    Stereo: false.into(),
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    Flags: 0,
                };
                let swap_chain = dxgi_factory.CreateSwapChainForHwnd(
                    renderer.d3d_device(),
                    hwnd,
                    &swap_desc,
                    None,
                    None,
                )?;

                let mut out = Self {
                    hwnd,
                    wnd_state,
                    d2d_context,
                    swap_chain,
                    target_bitmap: None,
                    width: cw,
                    height: ch,
                    visible: false,
                    last_source_size: Some((region.width.max(1) as u32, region.height.max(1) as u32)),
                    last_adapt_at: None,
                    last_restore_attempt_at: None,
                };
                out.bind_backbuffer()?;
                Ok(out)
            })();

            if init_res.is_err() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
            init_res
        }
    }

    fn bind_backbuffer(&mut self) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swap_chain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bmp = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d_context.SetTarget(&bmp);
            self.target_bitmap = Some(bmp);
            Ok(())
        }
    }

    fn ensure_size(&mut self) -> Result<()> {
        let target = if let Some((w, h)) = self.wnd_state.pending_resize.take() {
            Some((w.max(1), h.max(1)))
        } else {
            unsafe {
                let mut client = RECT::default();
                if GetClientRect(self.hwnd, &mut client).is_ok() {
                    let cw = client.right - client.left;
                    let ch = client.bottom - client.top;
                    if cw > 0 && ch > 0 {
                        Some((cw as u32, ch as u32))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };
        if let Some((w, h)) = target {
            if w != self.width || h != self.height {
                let resize_res = unsafe {
                    self.d2d_context.SetTarget(None);
                    self.target_bitmap = None;
                    self.swap_chain.ResizeBuffers(
                        2,
                        w,
                        h,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )
                };
                if let Err(err) = resize_res {
                    let _ = self.bind_backbuffer();
                    return Err(err);
                }
                self.width = w;
                self.height = h;
                self.bind_backbuffer()?;
            }
        }
        Ok(())
    }

    fn ensure_not_iconic_at_bottom(&mut self) -> bool {
        unsafe {
            if self.wnd_state.minimized_externally || IsIconic(self.hwnd).as_bool() {
                let allow_restore = self
                    .last_restore_attempt_at
                    .map(|t| t.elapsed() >= Duration::from_millis(500))
                    .unwrap_or(true);
                if allow_restore {
                    self.last_restore_attempt_at = Some(Instant::now());
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    self.wnd_state.minimized_externally = false;
                }
            }
            !IsIconic(self.hwnd).as_bool()
        }
    }

    pub fn show(&mut self) {
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            self.visible = true;
        } else {
            let _ = self.ensure_not_iconic_at_bottom();
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    /// Screen-space rectangle of the visible output window (None when hidden or minimized).
    pub fn screen_rect(&self) -> Option<RECT> {
        if !self.visible {
            return None;
        }
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                return None;
            }
            let mut rc = RECT::default();
            GetWindowRect(self.hwnd, &mut rc).ok()?;
            Some(rc)
        }
    }

    /// True when at least one opaque, non-layered top-level window above this output window
    /// completely covers its screen rectangle.
    pub fn is_fully_occluded(&self) -> bool {
        let Some(self_rc) = self.screen_rect() else {
            return false;
        };
        unsafe {
            let mut cur = match GetWindow(self.hwnd, GW_HWNDPREV) {
                Ok(w) => w,
                Err(_) => return false,
            };
            for _ in 0..256 {
                if cur.0.is_null() || cur == self.hwnd {
                    break;
                }
                if IsWindowVisible(cur).as_bool() && !IsIconic(cur).as_bool() {
                    let ex_style = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
                    if (ex_style & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)) == 0 {
                        let mut cloaked = 0i32;
                        let is_cloaked = DwmGetWindowAttribute(
                            cur,
                            DWMWA_CLOAKED,
                            (&mut cloaked as *mut i32).cast(),
                            std::mem::size_of::<i32>() as u32,
                        )
                        .is_ok()
                            && cloaked != 0;
                        if !is_cloaked {
                            let mut rc = RECT::default();
                            let ok = DwmGetWindowAttribute(
                                cur,
                                DWMWA_EXTENDED_FRAME_BOUNDS,
                                (&mut rc as *mut RECT).cast(),
                                std::mem::size_of::<RECT>() as u32,
                            )
                            .is_ok()
                                || GetWindowRect(cur, &mut rc).is_ok();
                            if ok
                                && rc.left <= self_rc.left
                                && rc.top <= self_rc.top
                                && rc.right >= self_rc.right
                                && rc.bottom >= self_rc.bottom
                            {
                                return true;
                            }
                        }
                    }
                }
                cur = match GetWindow(cur, GW_HWNDPREV) {
                    Ok(prev) => prev,
                    Err(_) => break,
                };
            }
            false
        }
    }

    pub fn send_to_bottom(&self) {
        unsafe {
            lower_to_bottom_and_yield_focus(self.hwnd);
        }
    }

    pub fn reset_source_size_tracking(&mut self) {
        self.last_source_size = None;
        self.last_adapt_at = None;
    }

    /// Resizes the output window proportionally when the shared source dimensions change,
    /// clamping inside the current monitor work area and preserving user placement.
    pub fn adapt_to_source_size(
        &mut self,
        src_w: u32,
        src_h: u32,
        monitors: &[MonitorInfo],
        source_mon_id: usize,
    ) {
        let src_w = src_w.max(1);
        let src_h = src_h.max(1);
        if !self.visible
            || self.wnd_state.in_size_move
            || self.last_source_size == Some((src_w, src_h))
            || self
                .last_adapt_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
            || unsafe { IsZoomed(self.hwnd).as_bool() }
        {
            return;
        }
        if !self.ensure_not_iconic_at_bottom() {
            return;
        }

        unsafe {
            let mut wr = RECT::default();
            if GetWindowRect(self.hwnd, &mut wr).is_err() {
                return;
            }
            let (nc_w, nc_h) = measure_non_client_frame(self.hwnd);

            let hmon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let cx = (wr.left + wr.right) / 2;
            let cy = (wr.top + wr.bottom) / 2;
            let rc_work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                mi.rcWork
            } else if let Some(host_mon) = monitors
                .iter()
                .find(|m| cx >= m.x && cx < m.x + m.width && cy >= m.y && cy < m.y + m.height)
                .or_else(|| monitors.first())
            {
                RECT {
                    left: host_mon.x,
                    top: host_mon.y,
                    right: host_mon.x + host_mon.width,
                    bottom: host_mon.y + host_mon.height,
                }
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                }
            };

            let is_separate_monitor = monitors
                .iter()
                .find(|m| cx >= m.x && cx < m.x + m.width && cy >= m.y && cy < m.y + m.height)
                .map(|m| m.id != source_mon_id)
                .unwrap_or(false);

            let work_w = (rc_work.right - rc_work.left).max(320);
            let work_h = (rc_work.bottom - rc_work.top).max(240);
            let (max_cw, max_ch) = if is_separate_monitor {
                (
                    (work_w - nc_w - 40).max(240) as u32,
                    (work_h - nc_h - 40).max(160) as u32,
                )
            } else {
                (
                    ((work_w as f32 * 0.76).round() as i32 - nc_w)
                        .clamp(240, (work_w - nc_w - 24).max(240)) as u32,
                    ((work_h as f32 * 0.76).round() as i32 - nc_h)
                        .clamp(160, (work_h - nc_h - 24).max(160)) as u32,
                )
            };

            let (target_cw, target_ch) =
                compute_adapted_client_size(src_w, src_h, max_cw, max_ch, 240, 160);
            let outer_w = target_cw as i32 + nc_w;
            let outer_h = target_ch as i32 + nc_h;

            let new_x = wr
                .left
                .clamp(rc_work.left, (rc_work.right - outer_w).max(rc_work.left));
            let new_y = wr
                .top
                .clamp(rc_work.top, (rc_work.bottom - outer_h).max(rc_work.top));

            let cur_w = wr.right - wr.left;
            let cur_h = wr.bottom - wr.top;
            if (new_x, new_y, outer_w, outer_h) != (wr.left, wr.top, cur_w, cur_h) {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND::default(),
                    new_x,
                    new_y,
                    outer_w,
                    outer_h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            self.last_adapt_at = Some(Instant::now());
            self.last_source_size = Some((src_w, src_h));
        }
    }

    pub fn reset_position(
        &mut self,
        monitors: &[MonitorInfo],
        active_mon: &MonitorInfo,
        source: RegionRect,
    ) {
        unsafe {
            if self.wnd_state.minimized_externally || IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.wnd_state.minimized_externally = false;
            }
            let (nc_w, nc_h) = measure_non_client_frame(self.hwnd);
            let (wx, wy, ww, wh) =
                compute_initial_output_rect(monitors, active_mon, source, nc_w, nc_h);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_NOTOPMOST,
                wx,
                wy,
                ww,
                wh,
                SWP_NOACTIVATE,
            );
        }
        self.last_source_size = Some((source.width.max(1) as u32, source.height.max(1) as u32));
    }

    pub fn present_frame(
        &mut self,
        renderer: &OverlayRenderer,
        source_rect_local: (f32, f32, f32, f32),
        use_window_bitmap: bool,
        engine: &AnnotationEngine,
        effects: &EffectState,
        mon: &MonitorInfo,
    ) -> Result<()> {
        if !self.visible || !self.ensure_not_iconic_at_bottom() {
            return Ok(());
        }
        self.ensure_size()?;
        let out_w = self.width as f32;
        let out_h = self.height as f32;
        unsafe {
            self.d2d_context.BeginDraw();
            let draw_res = renderer.render_scene_onto_context(
                &self.d2d_context,
                out_w,
                out_h,
                Some(source_rect_local),
                use_window_bitmap,
                true,
                false,
                engine,
                effects,
                mon,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            draw_res?;
            end_res?;
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0));
        }
        Ok(())
    }
}

impl Drop for LiveOutputWindow {
    fn drop(&mut self) {
        unsafe {
            self.d2d_context.SetTarget(None);
            self.target_bitmap = None;
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub(crate) fn compute_adapted_client_size(
    src_w: u32,
    src_h: u32,
    max_cw: u32,
    max_ch: u32,
    min_cw: u32,
    min_ch: u32,
) -> (u32, u32) {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let max_w = max_cw.max(1) as f32;
    let max_h = max_ch.max(1) as f32;
    let min_w = (min_cw.max(1) as f32).min(max_w);
    let min_h = (min_ch.max(1) as f32).min(max_h);

    let down_scale = (max_w / sw).min(max_h / sh).min(1.0);
    let mut cw = sw * down_scale;
    let mut ch = sh * down_scale;

    if cw < min_w || ch < min_h {
        let want_up = (min_w / cw.max(1.0)).max(min_h / ch.max(1.0));
        let max_up = (max_w / cw.max(1.0)).min(max_h / ch.max(1.0)).max(1.0);
        let up = want_up.min(max_up);
        cw *= up;
        ch *= up;
    }

    let out_w = (cw.round() as u32)
        .clamp(min_w as u32, max_w as u32)
        .max(1);
    let out_h = (ch.round() as u32)
        .clamp(min_h as u32, max_h as u32)
        .max(1);
    (out_w, out_h)
}

fn estimate_non_client_frame() -> (i32, i32) {
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
    };
    unsafe {
        if AdjustWindowRectEx(&mut rc, WS_OVERLAPPEDWINDOW, false, Default::default()).is_ok() {
            return (
                (rc.right - rc.left - 800).max(0),
                (rc.bottom - rc.top - 600).max(0),
            );
        }
    }
    (16, 39)
}

fn measure_non_client_frame(hwnd: HWND) -> (i32, i32) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return estimate_non_client_frame();
        }
        let mut wr = RECT::default();
        let mut cr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_ok() && GetClientRect(hwnd, &mut cr).is_ok() {
            let nc_w = ((wr.right - wr.left) - (cr.right - cr.left)).max(0);
            let nc_h = ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0);
            return (nc_w, nc_h);
        }
    }
    estimate_non_client_frame()
}

fn compute_initial_output_rect(
    monitors: &[MonitorInfo],
    active_mon: &MonitorInfo,
    source: RegionRect,
    nc_w: i32,
    nc_h: i32,
) -> (i32, i32, i32, i32) {
    let src_w = source.width.max(1) as u32;
    let src_h = source.height.max(1) as u32;

    // Prefer placing on a secondary monitor when available to prevent single-screen overlap
    if let Some(sec) = monitors.iter().find(|m| m.id != active_mon.id) {
        let max_cw = (sec.width - nc_w - 60).max(240) as u32;
        let max_ch = (sec.height - nc_h - 80).max(160) as u32;
        let (cw, ch) = compute_adapted_client_size(src_w, src_h, max_cw, max_ch, 240, 160);
        let w = cw as i32 + nc_w;
        let h = ch as i32 + nc_h;
        let x = sec.x + ((sec.width - w) / 2).max(20);
        let y = sec.y + ((sec.height - h) / 2).max(20);
        return (x, y, w, h);
    }

    // Single-screen fallback: place in bottom-right corner outside main center area
    let max_cw = ((active_mon.width as f32 * 0.76).round() as i32 - nc_w)
        .clamp(240, (active_mon.width - nc_w - 40).max(240)) as u32;
    let max_ch = ((active_mon.height as f32 * 0.76).round() as i32 - nc_h)
        .clamp(160, (active_mon.height - nc_h - 80).max(160)) as u32;
    let (cw, ch) = compute_adapted_client_size(src_w, src_h, max_cw, max_ch, 240, 160);
    let w = cw as i32 + nc_w;
    let h = ch as i32 + nc_h;
    let x = (active_mon.x + active_mon.width - w - 36).clamp(
        active_mon.x + 12,
        (active_mon.x + active_mon.width - w).max(active_mon.x + 12),
    );
    let y = (active_mon.y + active_mon.height - h - 64).clamp(
        active_mon.y + 12,
        (active_mon.y + active_mon.height - h).max(active_mon.y + 12),
    );
    (x, y, w, h)
}

unsafe fn find_top_activatable_window(exclude: HWND) -> Option<HWND> {
    let mut cur = GetTopWindow(None).ok()?;
    for _ in 0..256 {
        if cur.0.is_null() {
            break;
        }
        if cur != exclude
            && IsWindowVisible(cur).as_bool()
            && !IsIconic(cur).as_bool()
            && !IsHungAppWindow(cur).as_bool()
        {
            let ex_style = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
            let no_activate = (ex_style & WS_EX_NOACTIVATE.0) != 0;
            let pure_tool =
                (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0;
            if !no_activate && !pure_tool {
                let mut cloaked = 0i32;
                let is_cloaked = DwmGetWindowAttribute(
                    cur,
                    DWMWA_CLOAKED,
                    (&mut cloaked as *mut i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                )
                .is_ok()
                    && cloaked != 0;
                if !is_cloaked {
                    let mut rc = RECT::default();
                    if GetWindowRect(cur, &mut rc).is_ok()
                        && rc.right > rc.left
                        && rc.bottom > rc.top
                    {
                        return Some(cur);
                    }
                }
            }
        }
        cur = match GetWindow(cur, GW_HWNDNEXT) {
            Ok(next) => next,
            Err(_) => break,
        };
    }
    None
}

unsafe fn lower_to_bottom_and_yield_focus(hwnd: HWND) {
    let was_foreground = GetForegroundWindow() == hwnd;
    let _ = SetWindowPos(
        hwnd,
        HWND_BOTTOM,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
    );
    if was_foreground {
        if let Some(next) = find_top_activatable_window(hwnd) {
            let _ = SetForegroundWindow(next);
        }
    }
}

unsafe extern "system" fn live_output_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        if !cs.lpCreateParams.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OutputWndState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_SYSCOMMAND => {
            if (wparam.0 & 0xFFF0) == SC_MINIMIZE as usize {
                // Prevent DWM frame freeze when OBS / Douyin captures this window.
                lower_to_bottom_and_yield_focus(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ENTERSIZEMOVE => {
            state.in_size_move = true;
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            state.in_size_move = false;
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 == SIZE_MINIMIZED as usize {
                state.minimized_externally = true;
                return LRESULT(0);
            }
            state.minimized_externally = false;
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if w > 0 && h > 0 {
                state.pending_resize = Some((w, h));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            if !state.notify_hwnd.0.is_null() {
                let _ = PostMessageW(state.notify_hwnd, WM_APP_LIVE_OUTPUT_CLOSED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_monitor(id: usize, x: i32, y: i32, width: i32, height: i32) -> MonitorInfo {
        MonitorInfo {
            id,
            handle_raw: id as isize,
            name: format!("Monitor {id}"),
            x,
            y,
            width,
            height,
            dpi_scale: 1.0,
            is_primary: id == 0,
        }
    }

    #[test]
    fn adapted_client_size_keeps_native_size_within_bounds() {
        assert_eq!(
            compute_adapted_client_size(960, 540, 1400, 800, 240, 160),
            (960, 540)
        );
    }

    #[test]
    fn adapted_client_size_scales_down_proportionally() {
        let (w16, h16) = compute_adapted_client_size(1920, 1080, 1280, 720, 240, 160);
        assert_eq!((w16, h16), (1280, 720));

        let (w9, h9) = compute_adapted_client_size(720, 1280, 1400, 800, 240, 160);
        assert_eq!((w9, h9), (450, 800));
    }

    #[test]
    fn adapted_client_size_upsizes_tiny_sources_and_clamps_extremes() {
        let (wu, hu) = compute_adapted_client_size(120, 80, 1200, 800, 240, 160);
        assert_eq!((wu, hu), (240, 160));

        let (we, he) = compute_adapted_client_size(4000, 100, 1000, 600, 240, 160);
        assert!(we <= 1000 && we >= 240);
        assert!(he <= 600 && he >= 160);

        let (ws, hs) = compute_adapted_client_size(1920, 1080, 200, 120, 240, 160);
        assert!(ws <= 200 && ws >= 1);
        assert!(hs <= 120 && hs >= 1);
    }

    #[test]
    fn initial_output_rect_prefers_secondary_and_preserves_portrait_ratio() {
        let primary = make_monitor(0, 0, 0, 1920, 1080);
        let secondary = make_monitor(1, 1920, 0, 2560, 1440);
        let portrait = RegionRect {
            x: 100,
            y: 50,
            width: 720,
            height: 1280,
        };

        let (sx, _sy, sw, sh) =
            compute_initial_output_rect(&[primary.clone(), secondary], &primary, portrait, 16, 39);
        assert!(sx >= 1920);
        assert_eq!((sw - 16, sh - 39), (720, 1280));

        let (px, py, pw, ph) =
            compute_initial_output_rect(&[primary.clone()], &primary, portrait, 16, 39);
        let cw = (pw - 16) as f32;
        let ch = (ph - 39) as f32;
        assert!(px >= primary.x && py >= primary.y);
        assert!(px + pw <= primary.x + primary.width);
        assert!(py + ph <= primary.y + primary.height);
        assert!((cw / ch - 720.0 / 1280.0).abs() < 0.02);
    }
}
