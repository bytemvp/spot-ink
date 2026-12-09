use crate::state::MonitorInfo;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput,
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, IDXGISurface, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_INVALID_CALL, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, IsWindowVisible};

unsafe fn create_bgra_gpu_bitmap(
    d3d_device: &ID3D11Device,
    d2d_context: &ID2D1DeviceContext,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID2D1Bitmap1)> {
    let tex_desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut gpu_tex: Option<ID3D11Texture2D> = None;
    d3d_device.CreateTexture2D(&tex_desc, None, Some(&mut gpu_tex))?;
    let gpu_tex = gpu_tex.expect("D3D11Texture2D created");

    let surface: IDXGISurface = gpu_tex.cast()?;
    let bmp_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    let d2d_bitmap = d2d_context.CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props))?;
    Ok((gpu_tex, d2d_bitmap))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DxgiAcquireResult {
    Updated,
    NoChange,
    AccessLost,
    Error,
}

/// Finds the DXGI adapter & output owning `mon` so D3D11 device + OutputDuplication stay on the same GPU.
pub fn find_adapter_and_output_for_monitor(mon: &MonitorInfo) -> Option<(IDXGIAdapter1, IDXGIOutput)> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut adapter_idx = 0;
        let mut coord_fallback: Option<(IDXGIAdapter1, IDXGIOutput)> = None;

        while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
            adapter_idx += 1;
            let mut out_idx = 0;
            while let Ok(output) = adapter.EnumOutputs(out_idx) {
                out_idx += 1;
                if let Ok(desc) = output.GetDesc() {
                    if mon.handle_raw != 0 && (desc.Monitor.0 as isize) == mon.handle_raw {
                        return Some((adapter, output));
                    }
                    let rc = desc.DesktopCoordinates;
                    if coord_fallback.is_none()
                        && rc.left == mon.x
                        && rc.top == mon.y
                        && (rc.right - rc.left) == mon.width
                        && (rc.bottom - rc.top) == mon.height
                    {
                        coord_fallback = Some((adapter.clone(), output));
                    }
                }
            }
        }
        coord_fallback
    }
}

fn find_output_on_adapter(adapter: &IDXGIAdapter, mon: &MonitorInfo) -> Option<IDXGIOutput> {
    unsafe {
        let mut out_idx = 0;
        let mut coord_fallback: Option<IDXGIOutput> = None;
        while let Ok(output) = adapter.EnumOutputs(out_idx) {
            out_idx += 1;
            if let Ok(desc) = output.GetDesc() {
                if mon.handle_raw != 0 && (desc.Monitor.0 as isize) == mon.handle_raw {
                    return Some(output);
                }
                let rc = desc.DesktopCoordinates;
                if coord_fallback.is_none() && rc.left == mon.x && rc.top == mon.y {
                    coord_fallback = Some(output);
                }
            }
        }
        coord_fallback
    }
}

/// Zero-copy GPU desktop capturer powered by `IDXGIOutputDuplication`.
/// Copies acquired desktop frames directly on GPU into a persistent `ID3D11Texture2D`
/// bound once to a Direct2D `ID2D1Bitmap1` (`D2D1_ALPHA_MODE_IGNORE`).
pub struct DxgiDesktopCapturer {
    duplication: IDXGIOutputDuplication,
    gpu_tex: ID3D11Texture2D,
    d2d_bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
    has_frame: bool,
}

impl DxgiDesktopCapturer {
    pub fn new(
        d3d_device: &ID3D11Device,
        d2d_context: &ID2D1DeviceContext,
        mon: &MonitorInfo,
    ) -> Result<Self> {
        unsafe {
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let output = find_output_on_adapter(&adapter, mon)
                .ok_or_else(|| windows::core::Error::from(DXGI_ERROR_ACCESS_LOST))?;
            let desc = output.GetDesc()?;
            let width = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(1) as u32;
            let height =
                (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(1) as u32;

            let output1: IDXGIOutput1 = output.cast()?;
            let duplication = output1.DuplicateOutput(d3d_device)?;
            let (gpu_tex, d2d_bitmap) = create_bgra_gpu_bitmap(d3d_device, d2d_context, width, height)?;

            Ok(Self {
                duplication,
                gpu_tex,
                d2d_bitmap,
                width,
                height,
                has_frame: false,
            })
        }
    }

    /// True when the frame only changed inside `ignore` (output-local coordinates) and carried
    /// no move rects, i.e. it was most likely caused by our own live output window.
    fn frame_only_dirty_inside(&self, info: &DXGI_OUTDUPL_FRAME_INFO, ignore: RECT) -> bool {
        if info.TotalMetadataBufferSize == 0 {
            return false;
        }
        unsafe {
            let mut move_required = 0u32;
            let _ = self
                .duplication
                .GetFrameMoveRects(0, std::ptr::null_mut(), &mut move_required);
            if move_required != 0 {
                return false;
            }
            let mut required = 0u32;
            let _ = self
                .duplication
                .GetFrameDirtyRects(0, std::ptr::null_mut(), &mut required);
            let count = required as usize / std::mem::size_of::<RECT>();
            if count == 0 {
                return false;
            }
            let mut rects = vec![RECT::default(); count];
            let buf_size = (count * std::mem::size_of::<RECT>()) as u32;
            if self
                .duplication
                .GetFrameDirtyRects(buf_size, rects.as_mut_ptr(), &mut required)
                .is_err()
            {
                return false;
            }
            rects.iter().all(|r| {
                r.left >= ignore.left
                    && r.top >= ignore.top
                    && r.right <= ignore.right
                    && r.bottom <= ignore.bottom
            })
        }
    }

    pub fn acquire_frame(
        &mut self,
        d3d_context: &ID3D11DeviceContext,
        timeout_ms: u32,
        ignore_dirty_inside: Option<RECT>,
    ) -> DxgiAcquireResult {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match self
                .duplication
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
            {
                Ok(()) => {
                    let mut result = DxgiAcquireResult::NoChange;
                    let self_induced = self.has_frame
                        && ignore_dirty_inside
                            .map(|r| self.frame_only_dirty_inside(&info, r))
                            .unwrap_or(false);
                    if !self_induced
                        && (!self.has_frame || info.LastPresentTime != 0 || info.AccumulatedFrames > 0)
                    {
                        if let Some(res) = resource {
                            if let Ok(src_tex) = res.cast::<ID3D11Texture2D>() {
                                let mut src_desc = D3D11_TEXTURE2D_DESC::default();
                                src_tex.GetDesc(&mut src_desc);
                                if src_desc.Width == self.width && src_desc.Height == self.height {
                                    d3d_context.CopyResource(&self.gpu_tex, &src_tex);
                                    self.has_frame = true;
                                    result = DxgiAcquireResult::Updated;
                                } else {
                                    result = DxgiAcquireResult::AccessLost;
                                }
                            } else {
                                result = DxgiAcquireResult::Error;
                            }
                        }
                    }
                    let _ = self.duplication.ReleaseFrame();
                    result
                }
                Err(err) => {
                    let code = err.code();
                    if code == DXGI_ERROR_WAIT_TIMEOUT {
                        DxgiAcquireResult::NoChange
                    } else if code == DXGI_ERROR_ACCESS_LOST || code == DXGI_ERROR_INVALID_CALL {
                        DxgiAcquireResult::AccessLost
                    } else {
                        DxgiAcquireResult::Error
                    }
                }
            }
        }
    }

    pub fn bitmap(&self) -> Option<&ID2D1Bitmap1> {
        if self.has_frame {
            Some(&self.d2d_bitmap)
        } else {
            None
        }
    }
}

/// Zero-copy GPU monitor capturer powered by `Windows.Graphics.Capture` (WGC).
/// Excludes ALL OS cursors at the DWM compositor level (`SetIsCursorCaptureEnabled(false)`)
/// and disables the capture border (`SetIsBorderRequired(false)`), eliminating double cursors
/// on magnified views even when hardware cursor overlay is bypassed.
pub struct WgcMonitorCapturer {
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    gpu_tex: ID3D11Texture2D,
    d2d_bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
    has_frame: bool,
}

impl WgcMonitorCapturer {
    pub fn new(
        d3d_device: &ID3D11Device,
        d2d_context: &ID2D1DeviceContext,
        mon: &MonitorInfo,
    ) -> Result<Self> {
        unsafe {
            let hmonitor = if mon.handle_raw != 0 {
                HMONITOR(mon.handle_raw as *mut _)
            } else {
                MonitorFromPoint(
                    POINT {
                        x: mon.x + mon.width / 2,
                        y: mon.y + mon.height / 2,
                    },
                    MONITOR_DEFAULTTOPRIMARY,
                )
            };

            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(hmonitor)?;

            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let winrt_device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)?.cast()?;

            let size = item.Size()?;
            let width = size.Width.max(1) as u32;
            let height = size.Height.max(1) as u32;

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )?;

            let session = match frame_pool.CreateCaptureSession(&item) {
                Ok(s) => s,
                Err(err) => {
                    let _ = frame_pool.Close();
                    return Err(err);
                }
            };

            if let Err(err) = session.SetIsCursorCaptureEnabled(false) {
                let _ = session.Close();
                let _ = frame_pool.Close();
                return Err(err);
            }
            if let Err(err) = session.SetIsBorderRequired(false) {
                let _ = session.Close();
                let _ = frame_pool.Close();
                return Err(err);
            }

            let (gpu_tex, d2d_bitmap) = match create_bgra_gpu_bitmap(d3d_device, d2d_context, width, height) {
                Ok(pair) => pair,
                Err(err) => {
                    let _ = session.Close();
                    let _ = frame_pool.Close();
                    return Err(err);
                }
            };

            if let Err(err) = session.StartCapture() {
                let _ = session.Close();
                let _ = frame_pool.Close();
                return Err(err);
            }

            Ok(Self {
                _item: item,
                frame_pool,
                session,
                gpu_tex,
                d2d_bitmap,
                width,
                height,
                has_frame: false,
            })
        }
    }

    pub fn acquire_frame(
        &mut self,
        d3d_context: &ID3D11DeviceContext,
        timeout_ms: u32,
    ) -> DxgiAcquireResult {
        let mut latest = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            if let Some(prev) = latest.replace(frame) {
                let _ = prev.Close();
            }
        }

        if latest.is_none() && !self.has_frame && timeout_ms > 0 {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
                while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
                    if let Some(prev) = latest.replace(frame) {
                        let _ = prev.Close();
                    }
                }
                if latest.is_some() {
                    break;
                }
            }
        }

        let Some(frame) = latest else {
            return DxgiAcquireResult::NoChange;
        };

        if let Ok(content) = frame.ContentSize() {
            if content.Width != self.width as i32 || content.Height != self.height as i32 {
                let _ = frame.Close();
                return DxgiAcquireResult::AccessLost;
            }
        }

        let surface_res = frame
            .Surface()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>())
            .and_then(|access| unsafe { access.GetInterface::<ID3D11Texture2D>() });

        match surface_res {
            Ok(src_tex) => unsafe {
                let mut src_desc = D3D11_TEXTURE2D_DESC::default();
                src_tex.GetDesc(&mut src_desc);
                if src_desc.Width == self.width && src_desc.Height == self.height {
                    d3d_context.CopyResource(&self.gpu_tex, &src_tex);
                    self.has_frame = true;
                    let _ = frame.Close();
                    DxgiAcquireResult::Updated
                } else {
                    let _ = frame.Close();
                    DxgiAcquireResult::AccessLost
                }
            },
            Err(_) => {
                let _ = frame.Close();
                DxgiAcquireResult::Error
            }
        }
    }

    pub fn bitmap(&self) -> Option<&ID2D1Bitmap1> {
        if self.has_frame {
            Some(&self.d2d_bitmap)
        } else {
            None
        }
    }
}

impl Drop for WgcMonitorCapturer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

/// Zero-copy GPU single-window capturer powered by `IGraphicsCaptureItemInterop::CreateForWindow`.
/// Supports dynamic window resizing via `Direct3D11CaptureFramePool::Recreate` without rebuilding
/// the capture session, while disabling the Windows capture border (`SetIsBorderRequired(false)`).
pub struct WgcWindowCapturer {
    hwnd_raw: isize,
    _item: GraphicsCaptureItem,
    winrt_device: IDirect3DDevice,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    gpu_tex: ID3D11Texture2D,
    d2d_bitmap: ID2D1Bitmap1,
    pool_size: SizeInt32,
    width: u32,
    height: u32,
    has_frame: bool,
    created_at: Instant,
}

impl WgcWindowCapturer {
    pub fn new(
        d3d_device: &ID3D11Device,
        d2d_context: &ID2D1DeviceContext,
        hwnd_raw: isize,
    ) -> Result<Self> {
        if hwnd_raw == 0 {
            return Err(windows::core::Error::from(DXGI_ERROR_INVALID_CALL));
        }
        let hwnd = HWND(hwnd_raw as *mut _);
        unsafe {
            if !IsWindow(hwnd).as_bool() {
                return Err(windows::core::Error::from(DXGI_ERROR_INVALID_CALL));
            }

            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(hwnd)?;

            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let winrt_device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)?.cast()?;

            let raw_size = item.Size()?;
            let width = raw_size.Width.max(1) as u32;
            let height = raw_size.Height.max(1) as u32;
            let pool_size = SizeInt32 {
                Width: width as i32,
                Height: height as i32,
            };

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                pool_size,
            )?;

            let session = match frame_pool.CreateCaptureSession(&item) {
                Ok(s) => s,
                Err(err) => {
                    let _ = frame_pool.Close();
                    return Err(err);
                }
            };

            if let Err(err) = session.SetIsBorderRequired(false) {
                let _ = session.Close();
                let _ = frame_pool.Close();
                return Err(err);
            }
            let _ = session.SetIsCursorCaptureEnabled(true);

            let (gpu_tex, d2d_bitmap) =
                match create_bgra_gpu_bitmap(d3d_device, d2d_context, width, height) {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = session.Close();
                        let _ = frame_pool.Close();
                        return Err(err);
                    }
                };

            if let Err(err) = session.StartCapture() {
                let _ = session.Close();
                let _ = frame_pool.Close();
                return Err(err);
            }

            Ok(Self {
                hwnd_raw,
                _item: item,
                winrt_device,
                frame_pool,
                session,
                gpu_tex,
                d2d_bitmap,
                pool_size,
                width,
                height,
                has_frame: false,
                created_at: Instant::now(),
            })
        }
    }

    pub fn hwnd_raw(&self) -> isize {
        self.hwnd_raw
    }

    pub fn bitmap(&self) -> Option<&ID2D1Bitmap1> {
        if self.has_frame {
            Some(&self.d2d_bitmap)
        } else {
            None
        }
    }

    pub fn acquire_frame(
        &mut self,
        d3d_device: &ID3D11Device,
        d3d_context: &ID3D11DeviceContext,
        d2d_context: &ID2D1DeviceContext,
        timeout_ms: u32,
    ) -> DxgiAcquireResult {
        let hwnd = HWND(self.hwnd_raw as *mut _);
        unsafe {
            if !IsWindow(hwnd).as_bool() {
                return DxgiAcquireResult::AccessLost;
            }
        }

        let mut latest = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            if let Some(prev) = latest.replace(frame) {
                let _ = prev.Close();
            }
        }

        if latest.is_none() && !self.has_frame && timeout_ms > 0 {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
                while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
                    if let Some(prev) = latest.replace(frame) {
                        let _ = prev.Close();
                    }
                }
                if latest.is_some() {
                    break;
                }
            }
        }

        let Some(frame) = latest else {
            if !self.has_frame
                && self.created_at.elapsed() > Duration::from_millis(1500)
                && unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
            {
                return DxgiAcquireResult::Error;
            }
            return DxgiAcquireResult::NoChange;
        };

        let content = frame.ContentSize().unwrap_or(self.pool_size);
        let surface_res = frame
            .Surface()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>())
            .and_then(|access| unsafe { access.GetInterface::<ID3D11Texture2D>() });

        match surface_res {
            Ok(src_tex) => unsafe {
                let mut src_desc = D3D11_TEXTURE2D_DESC::default();
                src_tex.GetDesc(&mut src_desc);

                let cw = (content.Width.max(1) as u32).min(src_desc.Width).max(1);
                let ch = (content.Height.max(1) as u32).min(src_desc.Height).max(1);

                if cw != self.width || ch != self.height {
                    match create_bgra_gpu_bitmap(d3d_device, d2d_context, cw, ch) {
                        Ok((new_tex, new_bmp)) => {
                            self.gpu_tex = new_tex;
                            self.d2d_bitmap = new_bmp;
                            self.width = cw;
                            self.height = ch;
                        }
                        Err(_) => {
                            let _ = frame.Close();
                            return DxgiAcquireResult::Error;
                        }
                    }
                }

                if cw == src_desc.Width && ch == src_desc.Height {
                    d3d_context.CopyResource(&self.gpu_tex, &src_tex);
                } else {
                    let src_box = D3D11_BOX {
                        left: 0,
                        top: 0,
                        front: 0,
                        right: cw,
                        bottom: ch,
                        back: 1,
                    };
                    d3d_context.CopySubresourceRegion(
                        &self.gpu_tex,
                        0,
                        0,
                        0,
                        0,
                        &src_tex,
                        0,
                        Some(&src_box),
                    );
                }
                self.has_frame = true;
                let _ = frame.Close();

                if content.Width > 0
                    && content.Height > 0
                    && (content.Width != self.pool_size.Width
                        || content.Height != self.pool_size.Height)
                    && self
                        .frame_pool
                        .Recreate(
                            &self.winrt_device,
                            DirectXPixelFormat::B8G8R8A8UIntNormalized,
                            2,
                            content,
                        )
                        .is_ok()
                {
                    self.pool_size = content;
                }

                DxgiAcquireResult::Updated
            },
            Err(_) => {
                let _ = frame.Close();
                DxgiAcquireResult::Error
            }
        }
    }
}

impl Drop for WgcWindowCapturer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::monitor::enumerate_monitors;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Factory1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_OPTIONS,
        D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    #[test]
    fn wgc_monitor_capturer_creates_borderless_cursor_free_session() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let monitors = enumerate_monitors();
            let Some(mon) = monitors.first() else {
                CoUninitialize();
                return;
            };

            let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut d3d_dev: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
            let Ok(()) = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_dev),
                None,
                Some(&mut d3d_ctx),
            ) else {
                CoUninitialize();
                return;
            };
            let d3d_dev = d3d_dev.unwrap();
            let d3d_ctx = d3d_ctx.unwrap();
            let dxgi_dev: IDXGIDevice = d3d_dev.cast().unwrap();
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
            .unwrap();
            let d2d_dev = d2d_factory.CreateDevice(&dxgi_dev).unwrap();
            let d2d_ctx = d2d_dev
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .unwrap();

            match WgcMonitorCapturer::new(&d3d_dev, &d2d_ctx, mon) {
                Ok(mut cap) => {
                    let res = cap.acquire_frame(&d3d_ctx, 300);
                    assert!(
                        !matches!(res, DxgiAcquireResult::Error),
                        "WGC monitor session should not fail during frame acquisition"
                    );
                    if matches!(res, DxgiAcquireResult::Updated) {
                        assert!(
                            cap.bitmap().is_some(),
                            "Updated WGC acquisition must populate a D2D bitmap"
                        );
                    } else if std::env::var_os("CI").is_none()
                        && std::env::var_os("GITHUB_ACTIONS").is_none()
                    {
                        assert!(
                            cap.bitmap().is_some(),
                            "WGC session started cleanly and should deliver an initial frame"
                        );
                    } else {
                        eprintln!(
                            "WgcMonitorCapturer produced no initial frame on headless CI host: {:?}",
                            res
                        );
                    }
                }
                Err(err) => {
                    // Older Windows 10 builds without IsBorderRequired fall back to DxgiDesktopCapturer.
                    eprintln!("WgcMonitorCapturer skipped/fallback on this host: {:?}", err);
                }
            }
            CoUninitialize();
        }
    }

    #[test]
    fn wgc_window_capturer_handles_invalid_hwnd_and_live_window_gracefully() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut d3d_dev: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
            let Ok(()) = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_dev),
                None,
                Some(&mut d3d_ctx),
            ) else {
                CoUninitialize();
                return;
            };
            let d3d_dev = d3d_dev.unwrap();
            let d3d_ctx = d3d_ctx.unwrap();
            let dxgi_dev: IDXGIDevice = d3d_dev.cast().unwrap();
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
            .unwrap();
            let d2d_dev = d2d_factory.CreateDevice(&dxgi_dev).unwrap();
            let d2d_ctx = d2d_dev
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .unwrap();

            assert!(WgcWindowCapturer::new(&d3d_dev, &d2d_ctx, 0).is_err());

            if let Some(win) = crate::engine::window_capture::enumerate_bindable_windows().first() {
                if let Ok(mut cap) = WgcWindowCapturer::new(&d3d_dev, &d2d_ctx, win.hwnd_raw) {
                    assert_eq!(cap.hwnd_raw(), win.hwnd_raw);
                    let res = cap.acquire_frame(&d3d_dev, &d3d_ctx, &d2d_ctx, 150);
                    assert!(!matches!(res, DxgiAcquireResult::Error));
                }
            }
            CoUninitialize();
        }
    }
}
