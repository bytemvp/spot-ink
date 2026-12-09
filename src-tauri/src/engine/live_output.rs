use crate::engine::annotation::AnnotationEngine;
use crate::engine::effects::EffectState;
use crate::engine::render::OverlayRenderer;
use crate::state::{MonitorInfo, RegionRect, WM_APP_LIVE_OUTPUT_CLOSED};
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
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
    GetWindowLongPtrW, GetWindowRect, IsIconic, PostMessageW, RegisterClassExW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, CREATESTRUCTW, GWLP_USERDATA, HWND_BOTTOM, HWND_NOTOPMOST,
    LR_DEFAULTCOLOR, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE,
    SW_SHOWNOACTIVATE, WM_CLOSE, WM_CREATE, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

struct OutputWndState {
    notify_hwnd: HWND,
    pending_resize: Option<(u32, u32)>,
}

/// Opaque Flip-Model D3D11 output window (`DXGI_SWAP_EFFECT_FLIP_DISCARD`) for OBS Studio and
/// Douyin Live Companion Window Capture. Never sets `WDA_EXCLUDEFROMCAPTURE`, allows normal
/// Windows minimize (skipping swapchain presents while iconic), and supports manual send-to-bottom.
pub struct LiveOutputWindow {
    hwnd: HWND,
    wnd_state: Box<OutputWndState>,
    d2d_context: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    target_bitmap: Option<ID2D1Bitmap1>,
    width: u32,
    height: u32,
    visible: bool,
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

            let (wx, wy, ww, wh) = compute_initial_output_rect(monitors, active_mon, region);
            let mut wnd_state = Box::new(OutputWndState {
                notify_hwnd,
                pending_resize: None,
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

            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = (client.right - client.left).max(1) as u32;
            let ch = (client.bottom - client.top).max(1) as u32;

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
            let swap_chain =
                dxgi_factory.CreateSwapChainForHwnd(renderer.d3d_device(), hwnd, &swap_desc, None, None)?;

            let mut out = Self {
                hwnd,
                wnd_state,
                d2d_context,
                swap_chain,
                target_bitmap: None,
                width: cw,
                height: ch,
                visible: false,
            };
            out.bind_backbuffer()?;
            Ok(out)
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
        if let Some((w, h)) = self.wnd_state.pending_resize.take() {
            let w = w.max(1);
            let h = h.max(1);
            if w != self.width || h != self.height {
                unsafe {
                    self.d2d_context.SetTarget(None);
                    self.target_bitmap = None;
                    self.swap_chain.ResizeBuffers(
                        2,
                        w,
                        h,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_SWAP_CHAIN_FLAG(0),
                    )?;
                }
                self.width = w;
                self.height = h;
                self.bind_backbuffer()?;
            }
        }
        Ok(())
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
        } else if unsafe { IsIconic(self.hwnd).as_bool() } {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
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

    pub fn send_to_bottom(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn reset_position(&self, monitors: &[MonitorInfo], active_mon: &MonitorInfo, region: RegionRect) {
        let (wx, wy, ww, wh) = compute_initial_output_rect(monitors, active_mon, region);
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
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
        if unsafe { IsIconic(self.hwnd).as_bool() } {
            return Ok(());
        }
        self.ensure_size()?;
        let out_w = self.width as f32;
        let out_h = self.height as f32;
        unsafe {
            self.d2d_context.BeginDraw();
            renderer.render_scene_onto_context(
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
            )?;
            self.d2d_context.EndDraw(None, None)?;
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
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn compute_initial_output_rect(
    monitors: &[MonitorInfo],
    active_mon: &MonitorInfo,
    region: RegionRect,
) -> (i32, i32, i32, i32) {
    let ar = (region.width.max(1) as f32 / region.height.max(1) as f32).clamp(0.4, 2.5);
    let target_w = if ar < 0.8 { 480 } else { 900 };
    let target_h = ((target_w as f32 / ar).round() as i32 + 40).clamp(360, 920);

    // Prefer placing on a secondary monitor when available to prevent single-screen overlap
    if let Some(sec) = monitors.iter().find(|m| m.id != active_mon.id) {
        let w = target_w.min(sec.width - 60).max(320);
        let h = target_h.min(sec.height - 60).max(320);
        let x = sec.x + ((sec.width - w) / 2).max(20);
        let y = sec.y + ((sec.height - h) / 2).max(20);
        return (x, y, w, h);
    }

    // Single-screen fallback: place in bottom-right corner outside main center area
    let w = (target_w.min(active_mon.width / 2)).max(380);
    let h = (target_h.min(active_mon.height / 2)).max(320);
    let x = active_mon.x + active_mon.width - w - 36;
    let y = active_mon.y + active_mon.height - h - 64;
    (x, y, w, h)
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
        WM_SIZE => {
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
