use crate::state::MonitorInfo;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1DeviceContext, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput,
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, IDXGISurface, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_INVALID_CALL, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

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

            let tex_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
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
