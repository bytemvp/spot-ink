use crate::engine::annotation::{
    number_badge_radius_px, AnnotationEngine, AnnotationItem, AnnotationShape, LaserStroke,
    NormPoint, LASER_TRAIL_LIFETIME_SECS,
};
use crate::engine::capture::CapturedFrame;
use crate::engine::dxgi_capture::{
    find_adapter_and_output_for_monitor, DxgiAcquireResult, DxgiDesktopCapturer,
    WgcMonitorCapturer, WgcWindowCapturer,
};
use crate::engine::effects::{lens_transform, EffectState, NormRect};
use crate::state::{ColorRgba, LensShape, MonitorInfo, SpotlightShape, ZoomMode};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::mem::ManuallyDrop;
use windows::core::{w, Interface, Result, HSTRING};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory,
    ID2D1Factory1, ID2D1Geometry, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE,
    D2D1_DASH_STYLE_SOLID, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_OPTIONS,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_LAYER_PARAMETERS1,
    D2D1_LINE_JOIN_ROUND, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

const HIGHLIGHTER_OPACITY: f32 = 0.38;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxgiPollResult {
    Updated,
    NoChange,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportMapping {
    pub dst_x: f32,
    pub dst_y: f32,
    pub dst_w: f32,
    pub dst_h: f32,
    pub scale: f32,
}

/// Computes letterboxed/pillarboxed aspect-fit destination rect for a captured region or window.
pub fn compute_aspect_fit_viewport(src_w: f32, src_h: f32, out_w: f32, out_h: f32) -> ViewportMapping {
    let sw = src_w.max(1.0);
    let sh = src_h.max(1.0);
    let ow = out_w.max(1.0);
    let oh = out_h.max(1.0);
    let scale = (ow / sw).min(oh / sh);
    let dst_w = sw * scale;
    let dst_h = sh * scale;
    ViewportMapping {
        dst_x: (ow - dst_w) * 0.5,
        dst_y: (oh - dst_h) * 0.5,
        dst_w,
        dst_h,
        scale,
    }
}

fn identity_matrix() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 0.0,
        M32: 0.0,
    }
}

fn mul_matrix(local: Matrix3x2, base: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: local.M11 * base.M11 + local.M12 * base.M21,
        M12: local.M11 * base.M12 + local.M12 * base.M22,
        M21: local.M21 * base.M11 + local.M22 * base.M21,
        M22: local.M21 * base.M12 + local.M22 * base.M22,
        M31: local.M31 * base.M11 + local.M32 * base.M21 + base.M31,
        M32: local.M31 * base.M12 + local.M32 * base.M22 + base.M32,
    }
}

enum DesktopCapturer {
    Wgc(WgcMonitorCapturer),
    Dxgi(DxgiDesktopCapturer),
}

impl DesktopCapturer {
    fn bitmap(&self) -> Option<&ID2D1Bitmap1> {
        match self {
            Self::Wgc(c) => c.bitmap(),
            Self::Dxgi(c) => c.bitmap(),
        }
    }

    fn acquire_frame(
        &mut self,
        d3d_context: &ID3D11DeviceContext,
        timeout_ms: u32,
        ignore_dirty_inside: Option<windows::Win32::Foundation::RECT>,
    ) -> DxgiAcquireResult {
        match self {
            Self::Wgc(c) => c.acquire_frame(d3d_context, timeout_ms),
            Self::Dxgi(c) => c.acquire_frame(d3d_context, timeout_ms, ignore_dirty_inside),
        }
    }
}

struct CachedFreehand {
    geometry: ID2D1PathGeometry,
    bbox: (f32, f32, f32, f32),
}

struct FreehandGeometryCache {
    canvas_w_bits: u32,
    canvas_h_bits: u32,
    last_revision: u64,
    entries: HashMap<u64, CachedFreehand>,
}

impl FreehandGeometryCache {
    fn new() -> Self {
        Self {
            canvas_w_bits: 0,
            canvas_h_bits: 0,
            last_revision: u64::MAX,
            entries: HashMap::new(),
        }
    }

    fn sync(&mut self, items: &[AnnotationItem], revision: u64, w: f32, h: f32) {
        let wb = w.to_bits();
        let hb = h.to_bits();
        if self.canvas_w_bits != wb || self.canvas_h_bits != hb {
            self.canvas_w_bits = wb;
            self.canvas_h_bits = hb;
            self.last_revision = revision;
            self.entries.clear();
            return;
        }
        if self.last_revision == revision {
            return;
        }
        self.last_revision = revision;
        if items.is_empty() {
            self.entries.clear();
            return;
        }
        if !self.entries.is_empty() {
            if items.len() <= 32 {
                self.entries
                    .retain(|id, _| items.iter().any(|it| it.id == *id));
            } else {
                let alive: HashSet<u64> = items.iter().map(|it| it.id).collect();
                self.entries.retain(|id, _| alive.contains(id));
            }
        }
    }

    unsafe fn get_or_build(
        &mut self,
        id: u64,
        points: &[NormPoint],
        w: f32,
        h: f32,
        factory: &ID2D1Factory1,
    ) -> Result<(ID2D1PathGeometry, (f32, f32, f32, f32))> {
        if let Some(hit) = self.entries.get(&id) {
            return Ok((hit.geometry.clone(), hit.bbox));
        }
        let geometry = build_smooth_path_with_factory(factory, points, w, h)?;
        let bbox = compute_points_bbox(points, w, h);
        self.entries.insert(
            id,
            CachedFreehand {
                geometry: geometry.clone(),
                bbox,
            },
        );
        Ok((geometry, bbox))
    }
}

/// Unified single-device hardware-accelerated renderer using D3D11 + Direct2D + DirectComposition.
/// Serves OverlayWindow, LiveOutputWindow, and offscreen Screenshot readback from one shared pipeline:
///   0 & 1. Frozen backdrop / Live DXGI / Snapshot / Single-Window + GPU Zoom (f32 sub-pixel)
///   2. Spotlight dimming mask (circle radial feather / rect smooth feather)
///   3. Vector annotations (Direct2D anti-aliased strokes & shapes mapped into Zoom space)
///   1b. Local magnifier lens outer chrome
pub struct OverlayRenderer {
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    d2d_factory: ID2D1Factory1,
    d2d_device: ID2D1Device,
    d2d_context: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    _dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    stroke_style: ID2D1StrokeStyle,
    badge_text_format: IDWriteTextFormat,
    badge_number_format: IDWriteTextFormat,
    solid_brush: ID2D1SolidColorBrush,
    freehand_cache: RefCell<FreehandGeometryCache>,
    target_bitmap: Option<ID2D1Bitmap1>,
    frozen_bitmap: Option<ID2D1Bitmap1>,
    snapshot_bitmap: Option<(u32, u32, ID2D1Bitmap1)>,
    window_bitmap: Option<(u32, u32, ID2D1Bitmap1)>,
    wgc_window_capturer: Option<WgcWindowCapturer>,
    desktop_capturer: Option<DesktopCapturer>,
    width: u32,
    height: u32,
}

impl OverlayRenderer {
    pub fn new(hwnd: HWND, mon: &MonitorInfo) -> Result<Self> {
        let width = (mon.width.max(1)) as u32;
        let height = (mon.height.max(1)) as u32;
        unsafe {
            let feature_levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut d3d_device: Option<ID3D11Device> = None;
            let mut d3d_context: Option<ID3D11DeviceContext> = None;

            if let Some((adapter, _output)) = find_adapter_and_output_for_monitor(mon) {
                if let Ok(base_adapter) = adapter.cast::<IDXGIAdapter>() {
                    let _ = D3D11CreateDevice(
                        &base_adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut d3d_device),
                        None,
                        Some(&mut d3d_context),
                    );
                }
            }

            if d3d_device.is_none() || d3d_context.is_none() {
                d3d_device = None;
                d3d_context = None;
                let hw_res = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_context),
                );
                if hw_res.is_err() || d3d_device.is_none() || d3d_context.is_none() {
                    d3d_device = None;
                    d3d_context = None;
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&feature_levels),
                        D3D11_SDK_VERSION,
                        Some(&mut d3d_device),
                        None,
                        Some(&mut d3d_context),
                    )?;
                }
            }
            let d3d_device = d3d_device.expect("D3D11 device created");
            let d3d_context = d3d_context.expect("D3D11 immediate context created");
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_context = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let dxgi_adapter = dxgi_device.GetAdapter()?;
            let dxgi_factory: IDXGIFactory2 = dxgi_adapter.GetParent()?;

            let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap_chain =
                dxgi_factory.CreateSwapChainForComposition(&dxgi_device, &swap_desc, None)?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let dcomp_target = dcomp_device.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            dcomp_device.Commit()?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_style = ID2D1Factory::CreateStrokeStyle(&d2d_factory, &stroke_props, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let badge_text_format = dwrite_factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                11.5,
                w!(""),
            )?;
            let _ = badge_text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = badge_text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let badge_number_format = dwrite_factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                16.0,
                w!(""),
            )?;
            let _ = badge_number_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = badge_number_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let solid_brush =
                d2d_context.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;

            let mut renderer = Self {
                d3d_device,
                d3d_context,
                d2d_factory,
                d2d_device,
                d2d_context,
                swap_chain,
                _dcomp_device: dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                stroke_style,
                badge_text_format,
                badge_number_format,
                solid_brush,
                freehand_cache: RefCell::new(FreehandGeometryCache::new()),
                target_bitmap: None,
                frozen_bitmap: None,
                snapshot_bitmap: None,
                window_bitmap: None,
                wgc_window_capturer: None,
                desktop_capturer: None,
                width,
                height,
            };
            renderer.bind_backbuffer()?;
            Ok(renderer)
        }
    }

    pub fn d3d_device(&self) -> &ID3D11Device {
        &self.d3d_device
    }

    pub fn d2d_device(&self) -> &ID2D1Device {
        &self.d2d_device
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if self.width == width && self.height == height && self.target_bitmap.is_some() {
            return Ok(());
        }
        unsafe {
            self.d2d_context.SetTarget(None);
            self.target_bitmap = None;
            self.swap_chain.ResizeBuffers(
                2,
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.width = width;
        self.height = height;
        self.bind_backbuffer()
    }

    unsafe fn create_cpu_bitmap_from_slice(
        &self,
        width: u32,
        height: u32,
        bgra_premul: &[u8],
    ) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        self.d2d_context.CreateBitmap(
            D2D_SIZE_U { width, height },
            Some(bgra_premul.as_ptr() as *const _),
            width * 4,
            &props,
        )
    }

    fn update_cached_bitmap(
        &self,
        slot: &mut Option<(u32, u32, ID2D1Bitmap1)>,
        width: u32,
        height: u32,
        bgra_premul: &[u8],
    ) -> Result<()> {
        unsafe {
            if let Some((bw, bh, bmp)) = slot.as_ref() {
                if *bw == width && *bh == height {
                    let base: &ID2D1Bitmap = bmp.into();
                    base.CopyFromMemory(None, bgra_premul.as_ptr() as *const _, width * 4)?;
                    return Ok(());
                }
            }
            let bmp = self.create_cpu_bitmap_from_slice(width, height, bgra_premul)?;
            *slot = Some((width, height, bmp));
        }
        Ok(())
    }

    pub fn set_frozen_frame(&mut self, frame: Option<&CapturedFrame>) -> Result<()> {
        let Some(frame) = frame else {
            self.frozen_bitmap = None;
            return Ok(());
        };
        unsafe {
            self.frozen_bitmap = Some(self.create_cpu_bitmap_from_slice(
                frame.width,
                frame.height,
                &frame.bgra_premul,
            )?);
        }
        Ok(())
    }

    pub fn set_snapshot_frame(&mut self, frame: Option<&CapturedFrame>) -> Result<()> {
        let Some(frame) = frame else {
            self.snapshot_bitmap = None;
            return Ok(());
        };
        let mut slot = self.snapshot_bitmap.take();
        let res = self.update_cached_bitmap(&mut slot, frame.width, frame.height, &frame.bgra_premul);
        self.snapshot_bitmap = slot;
        res
    }

    pub fn update_window_bitmap(&mut self, width: u32, height: u32, bgra: &[u8]) -> Result<()> {
        let mut slot = self.window_bitmap.take();
        let res = self.update_cached_bitmap(&mut slot, width, height, bgra);
        self.window_bitmap = slot;
        res
    }

    pub fn release_window_bitmap(&mut self) {
        self.window_bitmap = None;
    }

    pub fn ensure_window_capturer(&mut self, hwnd_raw: isize) -> bool {
        if hwnd_raw == 0 {
            self.wgc_window_capturer = None;
            return false;
        }
        if self
            .wgc_window_capturer
            .as_ref()
            .is_some_and(|c| c.hwnd_raw() == hwnd_raw)
        {
            return true;
        }
        self.wgc_window_capturer = None;
        match WgcWindowCapturer::new(&self.d3d_device, &self.d2d_context, hwnd_raw) {
            Ok(cap) => {
                self.wgc_window_capturer = Some(cap);
                true
            }
            Err(_) => false,
        }
    }

    pub fn has_wgc_window_capturer(&self, hwnd_raw: isize) -> bool {
        hwnd_raw != 0
            && self
                .wgc_window_capturer
                .as_ref()
                .is_some_and(|c| c.hwnd_raw() == hwnd_raw)
    }

    pub fn poll_window_frame(&mut self, timeout_ms: u32) -> DxgiPollResult {
        let Some(cap) = self.wgc_window_capturer.as_mut() else {
            return DxgiPollResult::Unavailable;
        };
        match cap.acquire_frame(&self.d3d_device, &self.d3d_context, &self.d2d_context, timeout_ms) {
            DxgiAcquireResult::Updated => DxgiPollResult::Updated,
            DxgiAcquireResult::NoChange => DxgiPollResult::NoChange,
            DxgiAcquireResult::AccessLost | DxgiAcquireResult::Error => {
                self.wgc_window_capturer = None;
                DxgiPollResult::Unavailable
            }
        }
    }

    pub fn release_window_capturer(&mut self) {
        self.wgc_window_capturer = None;
    }

    pub fn has_snapshot_frame(&self) -> bool {
        self.snapshot_bitmap.is_some()
    }

    fn create_desktop_capturer(
        &self,
        mon: &MonitorInfo,
        prefer_cursor_free: bool,
    ) -> Option<DesktopCapturer> {
        if prefer_cursor_free {
            if let Ok(wgc) = WgcMonitorCapturer::new(&self.d3d_device, &self.d2d_context, mon) {
                return Some(DesktopCapturer::Wgc(wgc));
            }
        }
        DxgiDesktopCapturer::new(&self.d3d_device, &self.d2d_context, mon)
            .ok()
            .map(DesktopCapturer::Dxgi)
    }

    pub fn ensure_dxgi_capturer(&mut self, mon: &MonitorInfo, prefer_cursor_free: bool) -> bool {
        if prefer_cursor_free {
            if matches!(self.desktop_capturer, Some(DesktopCapturer::Wgc(_))) {
                return true;
            }
            if let Ok(wgc) = WgcMonitorCapturer::new(&self.d3d_device, &self.d2d_context, mon) {
                self.desktop_capturer = Some(DesktopCapturer::Wgc(wgc));
                return true;
            }
            if matches!(self.desktop_capturer, Some(DesktopCapturer::Dxgi(_))) {
                return true;
            }
        } else if matches!(self.desktop_capturer, Some(DesktopCapturer::Dxgi(_))) {
            return true;
        }

        // Release any active WGC session before creating DXGI fallback/stream
        self.desktop_capturer = None;
        self.desktop_capturer = self.create_desktop_capturer(mon, prefer_cursor_free);
        self.desktop_capturer.is_some()
    }

    pub fn is_using_cursor_free_capture(&self) -> bool {
        matches!(self.desktop_capturer, Some(DesktopCapturer::Wgc(_)))
    }

    pub fn release_dxgi_capturer(&mut self) {
        self.desktop_capturer = None;
    }

    /// Asks the driver to release cached GPU memory (call when idle).
    pub fn trim_gpu_memory(&self) {
        unsafe {
            self.d2d_context.SetTarget(None);
            self.d3d_context.ClearState();
            self.d3d_context.Flush();
            if let Ok(dev3) = self.d3d_device.cast::<windows::Win32::Graphics::Dxgi::IDXGIDevice3>() {
                dev3.Trim();
            }
            if let Some(bmp) = self.target_bitmap.as_ref() {
                self.d2d_context.SetTarget(bmp);
            }
        }
    }

    pub fn has_dxgi_frame(&self) -> bool {
        self.desktop_capturer
            .as_ref()
            .and_then(|c| c.bitmap())
            .is_some()
    }

    pub fn poll_dxgi_frame(
        &mut self,
        mon: &MonitorInfo,
        timeout_ms: u32,
        ignore_dirty_inside: Option<windows::Win32::Foundation::RECT>,
    ) -> DxgiPollResult {
        let Some(cap) = self.desktop_capturer.as_mut() else {
            return DxgiPollResult::Unavailable;
        };
        let was_wgc = matches!(cap, DesktopCapturer::Wgc(_));
        match cap.acquire_frame(&self.d3d_context, timeout_ms, ignore_dirty_inside) {
            DxgiAcquireResult::Updated => DxgiPollResult::Updated,
            DxgiAcquireResult::NoChange => DxgiPollResult::NoChange,
            DxgiAcquireResult::AccessLost => {
                self.desktop_capturer = None;
                match self.create_desktop_capturer(mon, was_wgc) {
                    Some(mut fresh) => {
                        let res = fresh.acquire_frame(&self.d3d_context, 0, None);
                        self.desktop_capturer = Some(fresh);
                        match res {
                            DxgiAcquireResult::Updated => DxgiPollResult::Updated,
                            DxgiAcquireResult::NoChange => DxgiPollResult::NoChange,
                            DxgiAcquireResult::AccessLost | DxgiAcquireResult::Error => {
                                self.desktop_capturer = None;
                                DxgiPollResult::Unavailable
                            }
                        }
                    }
                    None => DxgiPollResult::Unavailable,
                }
            }
            DxgiAcquireResult::Error => {
                self.desktop_capturer = None;
                DxgiPollResult::Unavailable
            }
        }
    }

    fn bind_backbuffer(&mut self) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = self.swap_chain.GetBuffer(0)?;
            let bitmap_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bitmap = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&bitmap_props))?;
            self.d2d_context.SetTarget(&bitmap);
            self.target_bitmap = Some(bitmap);
            Ok(())
        }
    }

    pub fn render(
        &mut self,
        engine: &AnnotationEngine,
        effects: &EffectState,
        mon: &MonitorInfo,
        drawing_mode: bool,
        custom_cursor_px: Option<(f32, f32)>,
    ) -> Result<()> {
        let w = self.width as f32;
        let h = self.height as f32;

        unsafe {
            self.d2d_context.BeginDraw();
            let mut draw_res = self.render_scene_onto_context(
                &self.d2d_context,
                w,
                h,
                None,
                false,
                false,
                drawing_mode,
                engine,
                effects,
                mon,
            );
            if draw_res.is_ok() {
                if let Some((cx, cy)) = custom_cursor_px {
                    draw_res = self.draw_crosshair_cursor(&self.d2d_context, cx, cy, mon.dpi_scale);
                }
            }
            let end_res = self.d2d_context.EndDraw(None, None);
            draw_res?;
            end_res?;
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0));
            Ok(())
        }
    }

    #[inline]
    unsafe fn set_solid_brush(&self, color: D2D1_COLOR_F) -> &ID2D1SolidColorBrush {
        self.solid_brush.SetColor(&color);
        &self.solid_brush
    }

    unsafe fn draw_crosshair_cursor(
        &self,
        ctx: &ID2D1DeviceContext,
        cx: f32,
        cy: f32,
        dpi_scale: f32,
    ) -> Result<()> {
        let dpi = dpi_scale.max(0.5);
        ctx.SetTransform(&identity_matrix());

        let arm = 9.0 * dpi;
        let gap = 2.5 * dpi;
        let outer_w = 3.0 * dpi;
        let inner_w = 1.4 * dpi;

        let segments = [
            (D2D_POINT_2F { x: cx - arm, y: cy }, D2D_POINT_2F { x: cx - gap, y: cy }),
            (D2D_POINT_2F { x: cx + gap, y: cy }, D2D_POINT_2F { x: cx + arm, y: cy }),
            (D2D_POINT_2F { x: cx, y: cy - arm }, D2D_POINT_2F { x: cx, y: cy - gap }),
            (D2D_POINT_2F { x: cx, y: cy + gap }, D2D_POINT_2F { x: cx, y: cy + arm }),
        ];
        let center = D2D_POINT_2F { x: cx, y: cy };

        let dark_brush = self.set_solid_brush(D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.80,
        });
        for (p1, p2) in &segments {
            ctx.DrawLine(*p1, *p2, dark_brush, outer_w, &self.stroke_style);
        }
        ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 1.7 * dpi,
                radiusY: 1.7 * dpi,
            },
            dark_brush,
        );

        let white_brush = self.set_solid_brush(D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.96,
        });
        for (p1, p2) in &segments {
            ctx.DrawLine(*p1, *p2, white_brush, inner_w, &self.stroke_style);
        }
        ctx.FillEllipse(
            &D2D1_ELLIPSE {
                point: center,
                radiusX: 1.0 * dpi,
                radiusY: 1.0 * dpi,
            },
            white_brush,
        );
        Ok(())
    }

    /// Renders an offscreen composite screenshot (`width x height` matching `source_rect_local` or `mon`)
    /// and reads back BGRA pixels into `CapturedFrame`.
    pub fn render_screenshot_frame(
        &mut self,
        source_rect_local: Option<(f32, f32, f32, f32)>,
        use_window_bitmap: bool,
        engine: &AnnotationEngine,
        effects: &EffectState,
        mon: &MonitorInfo,
    ) -> Result<CapturedFrame> {
        let (sx, sy, out_w, out_h) = match source_rect_local {
            Some((x, y, w, h)) => (x, y, w.round().max(1.0) as u32, h.round().max(1.0) as u32),
            None => (0.0, 0.0, mon.width.max(1) as u32, mon.height.max(1) as u32),
        };

        unsafe {
            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut rt_tex: Option<ID3D11Texture2D> = None;
            self.d3d_device
                .CreateTexture2D(&rt_desc, None, Some(&mut rt_tex))?;
            let rt_tex = rt_tex.expect("screenshot RT texture created");

            let surface: IDXGISurface = rt_tex.cast()?;
            let bmp_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let rt_bmp = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props))?;

            self.d2d_context.SetTarget(&rt_bmp);
            self.d2d_context.BeginDraw();
            let draw_res = self.render_scene_onto_context(
                &self.d2d_context,
                out_w as f32,
                out_h as f32,
                Some((sx, sy, out_w as f32, out_h as f32)),
                use_window_bitmap,
                true,
                false,
                engine,
                effects,
                mon,
            );
            let end_res = self.d2d_context.EndDraw(None, None);
            if let Some(prev) = self.target_bitmap.as_ref() {
                self.d2d_context.SetTarget(prev);
            } else {
                self.d2d_context.SetTarget(None);
            }
            draw_res?;
            end_res?;

            let stg_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut stg_tex: Option<ID3D11Texture2D> = None;
            self.d3d_device
                .CreateTexture2D(&stg_desc, None, Some(&mut stg_tex))?;
            let stg_tex = stg_tex.expect("staging texture created");
            self.d3d_context.CopyResource(&stg_tex, &rt_tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.d3d_context
                .Map(&stg_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            let row_bytes = (out_w as usize) * 4;
            let mut bgra = vec![0u8; row_bytes * (out_h as usize)];
            let src_ptr = mapped.pData.cast::<u8>();
            let pitch = mapped.RowPitch as usize;
            for y in 0..out_h as usize {
                let src_row = std::slice::from_raw_parts(src_ptr.add(y * pitch), row_bytes);
                let dst_row = &mut bgra[y * row_bytes..(y + 1) * row_bytes];
                dst_row.copy_from_slice(src_row);
                for px in dst_row.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
            self.d3d_context.Unmap(&stg_tex, 0);

            Ok(CapturedFrame {
                width: out_w,
                height: out_h,
                bgra_premul: bgra,
            })
        }
    }

    /// Unified 4-layer GPU compositor shared by OverlayWindow (`source_rect_local == None`),
    /// LiveOutputWindow (`Some((sx, sy, sw, sh))`), and offscreen Screenshot.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn render_scene_onto_context(
        &self,
        ctx: &ID2D1DeviceContext,
        out_w: f32,
        out_h: f32,
        source_rect_local: Option<(f32, f32, f32, f32)>,
        use_window_bitmap: bool,
        opaque_composite: bool,
        drawing_mode: bool,
        engine: &AnnotationEngine,
        effects: &EffectState,
        mon: &MonitorInfo,
    ) -> Result<()> {
        let mon_w = mon.width.max(1) as f32;
        let mon_h = mon.height.max(1) as f32;

        if opaque_composite {
            ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.05,
                g: 0.05,
                b: 0.07,
                a: 1.0,
            }));
        } else {
            ctx.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }

        let (base_mtx, clip_rect) = if let Some((sx, sy, sw, sh)) = source_rect_local {
            let vp = compute_aspect_fit_viewport(sw, sh, out_w, out_h);
            let mtx = Matrix3x2 {
                M11: vp.scale,
                M12: 0.0,
                M21: 0.0,
                M22: vp.scale,
                M31: vp.dst_x - sx * vp.scale,
                M32: vp.dst_y - sy * vp.scale,
            };
            let clip = D2D_RECT_F {
                left: vp.dst_x,
                top: vp.dst_y,
                right: vp.dst_x + vp.dst_w,
                bottom: vp.dst_y + vp.dst_h,
            };
            ctx.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            (mtx, Some(clip))
        } else {
            (identity_matrix(), None)
        };

        ctx.SetTransform(&base_mtx);

        // Layer 0 & 1: Base image + Zoom
        self.draw_backdrop_and_zoom_layer(
            ctx,
            base_mtx,
            source_rect_local,
            use_window_bitmap,
            opaque_composite,
            effects,
            mon,
            mon_w,
            mon_h,
        )?;

        // Layer 2: Spotlight dimming mask
        if effects.spotlight_enabled || effects.draft_spotlight.is_some() {
            ctx.SetTransform(&base_mtx);
            self.draw_spotlight_layer(ctx, effects, mon, mon_w, mon_h)?;
        }

        // Layer 3: Vector annotations mapped into active Zoom view space
        self.draw_annotations_layer(ctx, base_mtx, engine, effects, mon, mon_w, mon_h)?;

        // Layer 1b: Local magnifier lens outer chrome
        if effects.zoom_mode == ZoomMode::LocalLens {
            ctx.SetTransform(&base_mtx);
            self.draw_lens_chrome(ctx, effects, mon, drawing_mode)?;
        }

        ctx.SetTransform(&identity_matrix());
        if clip_rect.is_some() {
            ctx.PopAxisAlignedClip();
        }
        Ok(())
    }

    unsafe fn draw_all_annotations(
        &self,
        ctx: &ID2D1DeviceContext,
        engine: &AnnotationEngine,
        w: f32,
        h: f32,
        dpi_scale: f32,
    ) -> Result<()> {
        self.freehand_cache
            .borrow_mut()
            .sync(engine.items(), engine.revision(), w, h);
        for item in engine.items() {
            self.draw_item(ctx, item, w, h, dpi_scale, true)?;
        }
        if let Some(draft) = engine.draft() {
            self.draw_item(ctx, draft, w, h, dpi_scale, false)?;
        }
        if !engine.laser_strokes().is_empty() {
            self.draw_laser_strokes(ctx, engine.laser_strokes(), w, h, dpi_scale);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_annotations_layer(
        &self,
        ctx: &ID2D1DeviceContext,
        base_mtx: Matrix3x2,
        engine: &AnnotationEngine,
        effects: &EffectState,
        mon: &MonitorInfo,
        w: f32,
        h: f32,
    ) -> Result<()> {
        if engine.items().is_empty() && engine.draft().is_none() && !engine.has_active_laser() {
            return Ok(());
        }
        let dpi_scale = mon.dpi_scale;

        match effects.zoom_mode {
            ZoomMode::Off => {
                ctx.SetTransform(&base_mtx);
                self.draw_all_annotations(ctx, engine, w, h, dpi_scale)?;
            }
            ZoomMode::LocalLens => {
                let (dest, _src, t) = lens_transform(mon, effects);
                let dst_rect = dest.to_d2d_rect();
                let lens_geo = self.build_lens_geometry(dst_rect, effects.lens_shape, dpi_scale)?;
                let open_alpha = effects.zoom_open_progress.clamp(0.0, 1.0);

                // Pass A: 1.0x annotations strictly OUTSIDE the lens
                let screen_geo = self.d2d_factory.CreateRectangleGeometry(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                })?;
                let outside_geo = self.d2d_factory.CreatePathGeometry()?;
                let sink = outside_geo.Open()?;
                screen_geo.CombineWithGeometry(
                    &lens_geo,
                    D2D1_COMBINE_MODE_EXCLUDE,
                    None,
                    0.25,
                    &sink,
                )?;
                sink.Close()?;

                ctx.SetTransform(&base_mtx);
                let out_layer = ctx.CreateLayer(None)?;
                let out_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: w,
                        bottom: h,
                    },
                    geometricMask: ManuallyDrop::new(Some(outside_geo.into())),
                    opacity: 1.0,
                    maskTransform: Matrix3x2 {
                        M11: 1.0,
                        M22: 1.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                ctx.PushLayer(&out_params, &out_layer);
                self.draw_all_annotations(ctx, engine, w, h, dpi_scale)?;
                ctx.PopLayer();
                let _ = ManuallyDrop::into_inner(out_params.geometricMask);

                // Pass B: Magnified annotations strictly INSIDE the lens
                if open_alpha > 0.01 {
                    let in_layer = ctx.CreateLayer(None)?;
                    let in_params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: dst_rect,
                        geometricMask: ManuallyDrop::new(Some(lens_geo)),
                        opacity: open_alpha,
                        maskTransform: Matrix3x2 {
                            M11: 1.0,
                            M22: 1.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    ctx.PushLayer(&in_params, &in_layer);
                    ctx.SetTransform(&mul_matrix(t.to_d2d_matrix(), base_mtx));
                    self.draw_all_annotations(ctx, engine, w, h, dpi_scale)?;
                    ctx.SetTransform(&base_mtx);
                    ctx.PopLayer();
                    let _ = ManuallyDrop::into_inner(in_params.geometricMask);
                }
            }
        }
        Ok(())
    }

    unsafe fn build_lens_geometry(
        &self,
        dst_rect: D2D_RECT_F,
        shape: LensShape,
        dpi_scale: f32,
    ) -> Result<ID2D1Geometry> {
        match shape {
            LensShape::Circle => {
                let cx = (dst_rect.left + dst_rect.right) * 0.5;
                let cy = (dst_rect.top + dst_rect.bottom) * 0.5;
                let rx = (dst_rect.right - dst_rect.left) * 0.5;
                let ry = (dst_rect.bottom - dst_rect.top) * 0.5;
                Ok(self
                    .d2d_factory
                    .CreateEllipseGeometry(&D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: rx,
                        radiusY: ry,
                    })?
                    .into())
            }
            LensShape::RoundedRect => {
                let r = 12.0 * dpi_scale;
                Ok(self
                    .d2d_factory
                    .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                        rect: dst_rect,
                        radiusX: r,
                        radiusY: r,
                    })?
                    .into())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_backdrop_and_zoom_layer(
        &self,
        ctx: &ID2D1DeviceContext,
        base_mtx: Matrix3x2,
        source_rect_local: Option<(f32, f32, f32, f32)>,
        use_window_bitmap: bool,
        opaque_composite: bool,
        effects: &EffectState,
        mon: &MonitorInfo,
        w: f32,
        h: f32,
    ) -> Result<()> {
        let rt: &ID2D1RenderTarget = ctx.into();

        let (bmp_opt, full_dst): (Option<&ID2D1Bitmap1>, D2D_RECT_F) = if use_window_bitmap {
            let dst = if let Some((sx, sy, sw, sh)) = source_rect_local {
                D2D_RECT_F {
                    left: sx,
                    top: sy,
                    right: sx + sw,
                    bottom: sy + sh,
                }
            } else {
                D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                }
            };
            (
                self.wgc_window_capturer
                    .as_ref()
                    .and_then(|c| c.bitmap())
                    .or_else(|| self.window_bitmap.as_ref().map(|(_, _, b)| b)),
                dst,
            )
        } else {
            let bmp = if effects.freeze_enabled {
                self.frozen_bitmap.as_ref()
            } else {
                self.desktop_capturer
                    .as_ref()
                    .and_then(|c| c.bitmap())
                    .or_else(|| self.snapshot_bitmap.as_ref().map(|(_, _, b)| b))
            };
            let dst = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: w,
                bottom: h,
            };
            (bmp, dst)
        };

        let Some(bmp) = bmp_opt else {
            return Ok(());
        };

        let draw_base = effects.freeze_enabled || opaque_composite;

        match effects.zoom_mode {
            ZoomMode::Off => {
                if draw_base {
                    ctx.SetTransform(&base_mtx);
                    rt.DrawBitmap(
                        bmp,
                        Some(&full_dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
            ZoomMode::LocalLens => {
                if draw_base {
                    ctx.SetTransform(&base_mtx);
                    rt.DrawBitmap(
                        bmp,
                        Some(&full_dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }

                let open_alpha = effects.zoom_open_progress.clamp(0.0, 1.0);
                if open_alpha > 0.01 {
                    let (dest, _src, t) = lens_transform(mon, effects);
                    let dst_rect = dest.to_d2d_rect();
                    let mask_geo =
                        self.build_lens_geometry(dst_rect, effects.lens_shape, mon.dpi_scale)?;

                    ctx.SetTransform(&base_mtx);
                    let layer = ctx.CreateLayer(None)?;
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: dst_rect,
                        geometricMask: ManuallyDrop::new(Some(mask_geo)),
                        opacity: open_alpha,
                        maskTransform: Matrix3x2 {
                            M11: 1.0,
                            M22: 1.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    ctx.PushLayer(&params, &layer);
                    ctx.SetTransform(&mul_matrix(t.to_d2d_matrix(), base_mtx));
                    rt.DrawBitmap(
                        bmp,
                        Some(&full_dst),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                    ctx.SetTransform(&base_mtx);
                    ctx.PopLayer();
                    let _ = ManuallyDrop::into_inner(params.geometricMask);
                }
            }
        }

        Ok(())
    }

    unsafe fn draw_lens_chrome(
        &self,
        ctx: &ID2D1DeviceContext,
        effects: &EffectState,
        mon: &MonitorInfo,
        drawing_mode: bool,
    ) -> Result<()> {
        let open_alpha = effects.zoom_open_progress.clamp(0.0, 1.0);
        if open_alpha <= 0.005 {
            return Ok(());
        }
        let dpi = mon.dpi_scale.max(0.5);
        let (dest, _, _) = lens_transform(mon, effects);
        let left = dest.left;
        let top = dest.top;
        let right = dest.right;
        let bottom = dest.bottom;

        let shadow_color = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.42 * open_alpha,
        };
        let (ar, ag, ab, aa) = if drawing_mode {
            (0.23, 0.51, 0.96, 0.94 * open_alpha)
        } else if !effects.zoom_locked {
            (0.18, 0.83, 0.75, 0.82 * open_alpha)
        } else if effects.lens_hovered {
            (0.22, 0.74, 0.97, 0.96 * open_alpha)
        } else {
            (0.22, 0.74, 0.97, 0.84 * open_alpha)
        };
        let accent_color = D2D1_COLOR_F {
            r: ar,
            g: ag,
            b: ab,
            a: aa,
        };

        let outer_w = 4.5 * dpi;
        let inner_w = if effects.lens_hovered || drawing_mode {
            2.2 * dpi
        } else {
            1.75 * dpi
        };

        match effects.lens_shape {
            LensShape::Circle => {
                let ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: (left + right) * 0.5,
                        y: (top + bottom) * 0.5,
                    },
                    radiusX: ((right - left) * 0.5 - 1.5 * dpi).max(4.0),
                    radiusY: ((bottom - top) * 0.5 - 1.5 * dpi).max(4.0),
                };
                ctx.DrawEllipse(
                    &ellipse,
                    self.set_solid_brush(shadow_color),
                    outer_w,
                    &self.stroke_style,
                );
                ctx.DrawEllipse(
                    &ellipse,
                    self.set_solid_brush(accent_color),
                    inner_w,
                    &self.stroke_style,
                );
            }
            LensShape::RoundedRect => {
                let inset = 1.5 * dpi;
                let r = 12.0 * dpi;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: left + inset,
                        top: top + inset,
                        right: right - inset,
                        bottom: bottom - inset,
                    },
                    radiusX: r,
                    radiusY: r,
                };
                ctx.DrawRoundedRectangle(
                    &rr,
                    self.set_solid_brush(shadow_color),
                    outer_w,
                    &self.stroke_style,
                );
                ctx.DrawRoundedRectangle(
                    &rr,
                    self.set_solid_brush(accent_color),
                    inner_w,
                    &self.stroke_style,
                );
            }
        }

        // Subtle top-center micro-grip pill when hovering or in drawing mode
        if (drawing_mode || effects.lens_hovered) && (right - left) >= 120.0 * dpi {
            let grip_w = (38.0 * dpi).min((right - left) * 0.35);
            let grip_h = 4.0 * dpi;
            let cx = (left + right) * 0.5;
            let gy = top + 7.5 * dpi;
            let grip_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - grip_w * 0.5,
                    top: gy - grip_h * 0.5,
                    right: cx + grip_w * 0.5,
                    bottom: gy + grip_h * 0.5,
                },
                radiusX: grip_h * 0.5,
                radiusY: grip_h * 0.5,
            };
            ctx.FillRoundedRectangle(
                &grip_rr,
                self.set_solid_brush(D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.72 * open_alpha,
                }),
            );
        }

        // Temporary corner magnification badge (shown on open, hover, or zoom adjustment)
        let badge_fade = if effects.lens_hovered && !drawing_mode && !effects.zoom_closing {
            1.0
        } else {
            (effects.zoom_badge_ttl / 0.35).clamp(0.0, 1.0)
        };
        let badge_alpha = badge_fade * open_alpha;
        if badge_alpha > 0.02 && (right - left) >= 90.0 * dpi && (bottom - top) >= 70.0 * dpi {
            let label = if !effects.zoom_locked {
                format!("{:.1}x · 跟随", effects.current_zoom_factor)
            } else {
                format!("{:.1}x", effects.current_zoom_factor)
            };
            let pill_w = if !effects.zoom_locked {
                84.0 * dpi
            } else {
                48.0 * dpi
            };
            let pill_h = 22.0 * dpi;
            let margin = 10.0 * dpi;
            let (px1, py1) = match effects.lens_shape {
                LensShape::RoundedRect => (right - margin - pill_w, bottom - margin - pill_h),
                LensShape::Circle => ((left + right - pill_w) * 0.5, bottom - margin - pill_h),
            };
            let pill_rect = D2D_RECT_F {
                left: px1,
                top: py1,
                right: px1 + pill_w,
                bottom: py1 + pill_h,
            };
            let pill_rr = D2D1_ROUNDED_RECT {
                rect: pill_rect,
                radiusX: 7.0 * dpi,
                radiusY: 7.0 * dpi,
            };
            ctx.FillRoundedRectangle(
                &pill_rr,
                self.set_solid_brush(D2D1_COLOR_F {
                    r: 0.06,
                    g: 0.09,
                    b: 0.14,
                    a: 0.80 * badge_alpha,
                }),
            );
            ctx.DrawRoundedRectangle(
                &pill_rr,
                self.set_solid_brush(D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 0.18 * badge_alpha,
                }),
                1.0 * dpi,
                None,
            );
            let wide: Vec<u16> = HSTRING::from(&label).as_wide().to_vec();
            ctx.DrawText(
                &wide,
                &self.badge_text_format,
                &pill_rect,
                self.set_solid_brush(D2D1_COLOR_F {
                    r: 0.96,
                    g: 0.98,
                    b: 1.0,
                    a: 0.96 * badge_alpha,
                }),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }

        Ok(())
    }

    unsafe fn draw_spotlight_layer(
        &self,
        ctx: &ID2D1DeviceContext,
        effects: &EffectState,
        mon: &MonitorInfo,
        w: f32,
        h: f32,
    ) -> Result<()> {
        let dpi = mon.dpi_scale;
        let dim_alpha = effects.spotlight_opacity.clamp(0.15, 0.95);
        let feather = (effects.spotlight_feather * dpi).clamp(0.0, 140.0);

        let box_rect: Option<NormRect> = if effects.draft_spotlight.is_some() {
            effects.draft_spotlight
        } else if effects.spotlight_locked {
            effects.fixed_spotlight
        } else {
            None
        };

        let (cx, cy, rx, ry) = if let Some(nr) = box_rect {
            let (nx1, ny1, nx2, ny2) = nr.min_max();
            let x1 = nx1 * w;
            let y1 = ny1 * h;
            let x2 = nx2 * w;
            let y2 = ny2 * h;
            (
                (x1 + x2) * 0.5,
                (y1 + y2) * 0.5,
                ((x2 - x1) * 0.5).max(16.0),
                ((y2 - y1) * 0.5).max(16.0),
            )
        } else {
            let cx = effects.cursor_norm.0 * w;
            let cy = effects.cursor_norm.1 * h;
            let base_r = (effects.spotlight_radius * dpi).max(32.0);
            match effects.spotlight_shape {
                SpotlightShape::Circle => (cx, cy, base_r, base_r),
                SpotlightShape::Rect => (cx, cy, base_r * 1.35, base_r * 0.9),
            }
        };

        let selecting = effects.draft_spotlight.is_some();
        let rim_color = if selecting {
            D2D1_COLOR_F {
                r: 0.22,
                g: 0.74,
                b: 0.97,
                a: 0.95,
            }
        } else {
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.22,
            }
        };

        match effects.spotlight_shape {
            SpotlightShape::Circle => {
                let outer_rx = rx + feather;
                let outer_ry = ry + feather;
                let inner_stop = if outer_rx > 1.0 {
                    (rx / outer_rx).clamp(0.0, 0.999)
                } else {
                    0.95
                };
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        },
                    },
                    D2D1_GRADIENT_STOP {
                        position: inner_stop,
                        color: D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        },
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: dim_alpha,
                        },
                    },
                ];
                let rt: &ID2D1RenderTarget = ctx.into();
                let stop_col = rt.CreateGradientStopCollection(
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let grad_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: D2D_POINT_2F { x: cx, y: cy },
                    gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                    radiusX: outer_rx,
                    radiusY: outer_ry,
                };
                let radial_brush =
                    ctx.CreateRadialGradientBrush(&grad_props, None, &stop_col)?;
                ctx.FillRectangle(
                    &D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: w,
                        bottom: h,
                    },
                    &radial_brush,
                );

                let rim_ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: rx,
                    radiusY: ry,
                };
                ctx.DrawEllipse(
                    &rim_ellipse,
                    self.set_solid_brush(rim_color),
                    if selecting { 2.5 * dpi } else { 1.5 * dpi },
                    &self.stroke_style,
                );
            }
            SpotlightShape::Rect => {
                let outer_screen = self.d2d_factory.CreateRectangleGeometry(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: h,
                })?;

                let corner = 12.0 * dpi;
                let hole_rect = D2D_RECT_F {
                    left: cx - rx - feather,
                    top: cy - ry - feather,
                    right: cx + rx + feather,
                    bottom: cy + ry + feather,
                };
                let hole_geo =
                    self.d2d_factory
                        .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                            rect: hole_rect,
                            radiusX: corner + feather * 0.35,
                            radiusY: corner + feather * 0.35,
                        })?;

                let combined = self.d2d_factory.CreatePathGeometry()?;
                let sink = combined.Open()?;
                outer_screen.CombineWithGeometry(
                    &hole_geo,
                    D2D1_COMBINE_MODE_EXCLUDE,
                    None,
                    0.25,
                    &sink,
                )?;
                sink.Close()?;

                ctx.FillGeometry(
                    &combined,
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: dim_alpha,
                    }),
                    None,
                );

                if feather > 2.0 {
                    let steps = 10;
                    let step_w = (feather / steps as f32) + 1.2;
                    for i in 0..steps {
                        let t = (i as f32 + 0.5) / steps as f32;
                        let smooth = t * t * (3.0 - 2.0 * t);
                        let expand = feather * t;
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: cx - rx - expand,
                                top: cy - ry - expand,
                                right: cx + rx + expand,
                                bottom: cy + ry + expand,
                            },
                            radiusX: corner + expand * 0.35,
                            radiusY: corner + expand * 0.35,
                        };
                        ctx.DrawRoundedRectangle(
                            &rr,
                            self.set_solid_brush(D2D1_COLOR_F {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: dim_alpha * smooth,
                            }),
                            step_w,
                            &self.stroke_style,
                        );
                    }
                }

                let inner_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - rx,
                        top: cy - ry,
                        right: cx + rx,
                        bottom: cy + ry,
                    },
                    radiusX: corner,
                    radiusY: corner,
                };
                ctx.DrawRoundedRectangle(
                    &inner_rr,
                    self.set_solid_brush(rim_color),
                    if selecting { 2.5 * dpi } else { 1.5 * dpi },
                    &self.stroke_style,
                );
            }
        }

        Ok(())
    }

    unsafe fn draw_item(
        &self,
        ctx: &ID2D1DeviceContext,
        item: &AnnotationItem,
        w: f32,
        h: f32,
        dpi_scale: f32,
        cache_freehand: bool,
    ) -> Result<()> {
        let stroke = (item.stroke_width * dpi_scale).max(1.0);
        let brush = self.set_solid_brush(to_d2d_color(item.color));

        match &item.shape {
            AnnotationShape::Freehand {
                points,
                is_highlighter,
            } => {
                if points.is_empty() {
                    return Ok(());
                }
                let (geometry, (minx, miny, maxx, maxy)) = if cache_freehand {
                    self.freehand_cache.borrow_mut().get_or_build(
                        item.id,
                        points,
                        w,
                        h,
                        &self.d2d_factory,
                    )?
                } else {
                    let geo = build_smooth_path_with_factory(&self.d2d_factory, points, w, h)?;
                    let bbox = if *is_highlighter {
                        compute_points_bbox(points, w, h)
                    } else {
                        (0.0, 0.0, 0.0, 0.0)
                    };
                    (geo, bbox)
                };

                if *is_highlighter {
                    // Bound the transparency layer to the stroke bbox; a full-monitor layer costs
                    // ~24MB of GPU memory per highlighter stroke per frame on a 3K display.
                    let pad = stroke * 0.5 + 2.0;
                    let layer = ctx.CreateLayer(None)?;
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: D2D_RECT_F {
                            left: (minx - pad).max(0.0),
                            top: (miny - pad).max(0.0),
                            right: (maxx + pad).min(w),
                            bottom: (maxy + pad).min(h),
                        },
                        opacity: HIGHLIGHTER_OPACITY,
                        maskTransform: Matrix3x2 {
                            M11: 1.0,
                            M22: 1.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    ctx.PushLayer(&params, &layer);
                    ctx.DrawGeometry(&geometry, brush, stroke, &self.stroke_style);
                    ctx.PopLayer();
                } else {
                    ctx.DrawGeometry(&geometry, brush, stroke, &self.stroke_style);
                }
            }
            AnnotationShape::Line { start, end } => {
                let (x1, y1) = start.to_px(w, h);
                let (x2, y2) = end.to_px(w, h);
                ctx.DrawLine(
                    D2D_POINT_2F { x: x1, y: y1 },
                    D2D_POINT_2F { x: x2, y: y2 },
                    brush,
                    stroke,
                    &self.stroke_style,
                );
            }
            AnnotationShape::Arrow { start, end } => {
                let p1 = start.to_px(w, h);
                let p2 = end.to_px(w, h);
                self.draw_arrow(ctx, p1, p2, brush, stroke)?;
            }
            AnnotationShape::Rect { start, end } => {
                let (x1, y1) = start.to_px(w, h);
                let (x2, y2) = end.to_px(w, h);
                let rect = D2D_RECT_F {
                    left: x1.min(x2),
                    top: y1.min(y2),
                    right: x1.max(x2),
                    bottom: y1.max(y2),
                };
                ctx.DrawRectangle(&rect, brush, stroke, &self.stroke_style);
            }
            AnnotationShape::Ellipse { start, end } => {
                let (x1, y1) = start.to_px(w, h);
                let (x2, y2) = end.to_px(w, h);
                let ellipse = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: (x1 + x2) * 0.5,
                        y: (y1 + y2) * 0.5,
                    },
                    radiusX: ((x2 - x1) * 0.5).abs(),
                    radiusY: ((y2 - y1) * 0.5).abs(),
                };
                ctx.DrawEllipse(&ellipse, brush, stroke, &self.stroke_style);
            }
            AnnotationShape::NumberBadge { center, number } => {
                let (cx, cy) = center.to_px(w, h);
                let dpi = dpi_scale.max(0.5);
                let r = number_badge_radius_px(item.stroke_width, dpi);

                ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: cx,
                            y: cy + 1.5 * dpi,
                        },
                        radiusX: r + 1.0 * dpi,
                        radiusY: r + 1.0 * dpi,
                    },
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.34,
                    }),
                );

                let disc = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                };
                ctx.FillEllipse(&disc, self.set_solid_brush(to_d2d_color(item.color)));
                ctx.DrawEllipse(
                    &disc,
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.94,
                    }),
                    (2.0 * dpi).max(1.2),
                    &self.stroke_style,
                );

                let mut prev_mtx = Matrix3x2::default();
                ctx.GetTransform(&mut prev_mtx);
                let digit_scale = if *number >= 100 {
                    0.70
                } else if *number >= 10 {
                    0.85
                } else {
                    1.0
                };
                let scale = (r / 15.0) * digit_scale;
                let text_mtx = Matrix3x2 {
                    M11: scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: scale,
                    M31: cx * (1.0 - scale),
                    M32: cy * (1.0 - scale),
                };
                ctx.SetTransform(&mul_matrix(text_mtx, prev_mtx));
                let luma = 0.299 * item.color.r + 0.587 * item.color.g + 0.114 * item.color.b;
                let fg = if luma > 0.68 {
                    D2D1_COLOR_F {
                        r: 0.06,
                        g: 0.09,
                        b: 0.16,
                        a: 1.0,
                    }
                } else {
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 1.0,
                    }
                };
                let label = number.to_string();
                let wide: Vec<u16> = HSTRING::from(&label).as_wide().to_vec();
                ctx.DrawText(
                    &wide,
                    &self.badge_number_format,
                    &D2D_RECT_F {
                        left: cx - 32.0,
                        top: cy - 18.0,
                        right: cx + 32.0,
                        bottom: cy + 18.0,
                    },
                    self.set_solid_brush(fg),
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                ctx.SetTransform(&prev_mtx);
            }
        }
        Ok(())
    }

    unsafe fn draw_laser_strokes(
        &self,
        ctx: &ID2D1DeviceContext,
        strokes: &[LaserStroke],
        w: f32,
        h: f32,
        dpi_scale: f32,
    ) {
        let dpi = dpi_scale.max(0.5);
        for stroke in strokes {
            if stroke.points.is_empty() {
                continue;
            }
            let base_w = stroke.stroke_width * dpi;

            for pair in stroke.points.windows(2) {
                let p1 = pair[0];
                let p2 = pair[1];
                let life = (1.0 - ((p1.age + p2.age) * 0.5 / LASER_TRAIL_LIFETIME_SECS))
                    .clamp(0.0, 1.0);
                if life <= 0.01 {
                    continue;
                }
                let fade = life * life;
                let width_factor = 0.25 + 0.75 * life;
                let (x1, y1) = p1.pt.to_px(w, h);
                let (x2, y2) = p2.pt.to_px(w, h);
                let d1 = D2D_POINT_2F { x: x1, y: y1 };
                let d2 = D2D_POINT_2F { x: x2, y: y2 };

                ctx.DrawLine(
                    d1,
                    d2,
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: stroke.color.r,
                        g: stroke.color.g,
                        b: stroke.color.b,
                        a: 0.26 * fade,
                    }),
                    base_w * 2.5 * width_factor,
                    &self.stroke_style,
                );
                ctx.DrawLine(
                    d1,
                    d2,
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: stroke.color.r,
                        g: stroke.color.g,
                        b: stroke.color.b,
                        a: 0.88 * fade,
                    }),
                    base_w * width_factor,
                    &self.stroke_style,
                );
                ctx.DrawLine(
                    d1,
                    d2,
                    self.set_solid_brush(D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.90 * fade,
                    }),
                    (base_w * 0.38 * width_factor).max(1.2 * dpi),
                    &self.stroke_style,
                );
            }

            if let Some(head) = stroke.points.last() {
                let life = (1.0 - head.age / LASER_TRAIL_LIFETIME_SECS).clamp(0.0, 1.0);
                if life > 0.02 {
                    let (hx, hy) = head.pt.to_px(w, h);
                    let pt = D2D_POINT_2F { x: hx, y: hy };
                    let r = base_w * 0.72 * (0.45 + 0.55 * life);
                    ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt,
                            radiusX: r * 1.9,
                            radiusY: r * 1.9,
                        },
                        self.set_solid_brush(D2D1_COLOR_F {
                            r: stroke.color.r,
                            g: stroke.color.g,
                            b: stroke.color.b,
                            a: 0.30 * life,
                        }),
                    );
                    ctx.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt,
                            radiusX: r,
                            radiusY: r,
                        },
                        self.set_solid_brush(D2D1_COLOR_F {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: 0.95 * life,
                        }),
                    );
                }
            }
        }
    }

    unsafe fn draw_arrow(
        &self,
        ctx: &ID2D1DeviceContext,
        start: (f32, f32),
        end: (f32, f32),
        brush: &ID2D1SolidColorBrush,
        stroke: f32,
    ) -> Result<()> {
        let (x1, y1) = start;
        let (x2, y2) = end;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 2.0 {
            return Ok(());
        }

        let head_len = (stroke * 3.6).clamp(12.0, 36.0).min(len * 0.55);
        let head_half_w = head_len * 0.45;
        let ux = dx / len;
        let uy = dy / len;

        let shaft_end_x = x2 - ux * (head_len * 0.65);
        let shaft_end_y = y2 - uy * (head_len * 0.65);
        ctx.DrawLine(
            D2D_POINT_2F { x: x1, y: y1 },
            D2D_POINT_2F {
                x: shaft_end_x,
                y: shaft_end_y,
            },
            brush,
            stroke,
            &self.stroke_style,
        );

        let base_x = x2 - ux * head_len;
        let base_y = y2 - uy * head_len;
        let px = -uy * head_half_w;
        let py = ux * head_half_w;

        let geometry = self.d2d_factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(D2D_POINT_2F { x: x2, y: y2 }, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(D2D_POINT_2F {
            x: base_x + px,
            y: base_y + py,
        });
        sink.AddLine(D2D_POINT_2F {
            x: base_x - px,
            y: base_y - py,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        ctx.FillGeometry(&geometry, brush, None);
        Ok(())
    }
}

fn compute_points_bbox(points: &[NormPoint], w: f32, h: f32) -> (f32, f32, f32, f32) {
    let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in points {
        let (px, py) = p.to_px(w, h);
        minx = minx.min(px);
        miny = miny.min(py);
        maxx = maxx.max(px);
        maxy = maxy.max(py);
    }
    (minx, miny, maxx, maxy)
}

unsafe fn build_smooth_path_with_factory(
    factory: &ID2D1Factory1,
    points: &[NormPoint],
    w: f32,
    h: f32,
) -> Result<ID2D1PathGeometry> {
    let geometry = factory.CreatePathGeometry()?;
    let sink = geometry.Open()?;
    let (x0, y0) = points[0].to_px(w, h);
    sink.BeginFigure(D2D_POINT_2F { x: x0, y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);

    if points.len() == 2 {
        let (x1, y1) = points[1].to_px(w, h);
        sink.AddLine(D2D_POINT_2F { x: x1, y: y1 });
    } else if points.len() > 2 {
        for i in 1..points.len() - 1 {
            let (cx, cy) = points[i].to_px(w, h);
            let (nx, ny) = points[i + 1].to_px(w, h);
            let mid_x = (cx + nx) * 0.5;
            let mid_y = (cy + ny) * 0.5;
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: cx, y: cy },
                point2: D2D_POINT_2F { x: mid_x, y: mid_y },
            });
        }
        let (lx, ly) = points[points.len() - 1].to_px(w, h);
        sink.AddLine(D2D_POINT_2F { x: lx, y: ly });
    }

    sink.EndFigure(D2D1_FIGURE_END_OPEN);
    sink.Close()?;
    Ok(geometry.into())
}

fn to_d2d_color(c: ColorRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fit_viewport_centers_9x16_inside_16x9_output() {
        let vp = compute_aspect_fit_viewport(540.0, 960.0, 1280.0, 720.0);
        assert!((vp.dst_h - 720.0).abs() < 1e-3);
        assert!((vp.dst_w - 405.0).abs() < 1e-3);
        assert!((vp.dst_x - 437.5).abs() < 1e-3);
        assert!((vp.dst_y - 0.0).abs() < 1e-3);
    }

    #[test]
    fn freehand_geometry_cache_reuses_entries_and_evicts_on_revision_or_resize() {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
            .expect("d2d factory");
            let mut cache = FreehandGeometryCache::new();
            let pts1 = vec![
                NormPoint::new(0.1, 0.1),
                NormPoint::new(0.2, 0.2),
                NormPoint::new(0.3, 0.25),
            ];
            let pts2 = vec![NormPoint::new(0.4, 0.4), NormPoint::new(0.5, 0.5)];
            let item1 = AnnotationItem {
                id: 1,
                shape: AnnotationShape::Freehand {
                    points: pts1.clone(),
                    is_highlighter: false,
                },
                color: ColorRgba::default(),
                stroke_width: 4.0,
            };
            let item2 = AnnotationItem {
                id: 2,
                shape: AnnotationShape::Freehand {
                    points: pts2.clone(),
                    is_highlighter: true,
                },
                color: ColorRgba::default(),
                stroke_width: 12.0,
            };
            let items = vec![item1.clone(), item2];

            cache.sync(&items, 1, 1920.0, 1080.0);
            let (g1_a, bbox1) = cache
                .get_or_build(1, &pts1, 1920.0, 1080.0, &factory)
                .expect("build item 1");
            assert!((bbox1.0 - 192.0).abs() < 1e-2);
            assert!((bbox1.2 - 576.0).abs() < 1e-2);
            let _ = cache
                .get_or_build(2, &pts2, 1920.0, 1080.0, &factory)
                .expect("build item 2");
            assert_eq!(cache.entries.len(), 2);

            // Cache hit returns the exact same COM geometry instance without rebuilding.
            cache.sync(&items, 1, 1920.0, 1080.0);
            let (g1_b, _) = cache
                .get_or_build(1, &pts1, 1920.0, 1080.0, &factory)
                .expect("reuse item 1");
            assert_eq!(g1_a.as_raw(), g1_b.as_raw());

            // Erasing item 2 increments revision and prunes stale entries while keeping item 1.
            let remaining = vec![item1];
            cache.sync(&remaining, 2, 1920.0, 1080.0);
            assert_eq!(cache.entries.len(), 1);
            assert!(cache.entries.contains_key(&1));
            assert!(!cache.entries.contains_key(&2));

            // Canvas resize invalidates cached pixel-space geometries.
            cache.sync(&remaining, 2, 2560.0, 1440.0);
            assert!(cache.entries.is_empty());
        }
    }
}
