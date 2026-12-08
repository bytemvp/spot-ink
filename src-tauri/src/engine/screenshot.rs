use crate::engine::capture::CapturedFrame;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, Result};
use windows::Win32::Foundation::{GlobalFree, HANDLE, SYSTEMTIME};
use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_DIB;

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(lp_system_time: *mut SYSTEMTIME);
}

/// Returns `%USERPROFILE%\Pictures\SpotInk` (falling back to temp dir).
pub fn screenshot_output_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.trim().is_empty() {
            return PathBuf::from(profile).join("Pictures").join("SpotInk");
        }
    }
    std::env::temp_dir().join("SpotInk")
}

/// Builds a bottom-up 32bpp BGRA `CF_DIB` payload (`BITMAPINFOHEADER` + pixel rows) for the Win32 Clipboard.
pub fn build_cf_dib_payload(width: u32, height: u32, top_down_bgra: &[u8]) -> Vec<u8> {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let stride = w * 4;
    let header_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let mut payload = vec![0u8; header_size + stride * h];

    let header = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: width as i32,
        // Positive height indicates standard bottom-up DIB scanlines for CF_DIB compatibility.
        biHeight: height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: (stride * h) as u32,
        ..Default::default()
    };

    unsafe {
        std::ptr::copy_nonoverlapping(
            (&header as *const BITMAPINFOHEADER).cast::<u8>(),
            payload.as_mut_ptr(),
            header_size,
        );
    }

    if top_down_bgra.len() >= stride * h {
        for y in 0..h {
            let src_row = (h - 1 - y) * stride;
            let dst_row = header_size + y * stride;
            payload[dst_row..dst_row + stride]
                .copy_from_slice(&top_down_bgra[src_row..src_row + stride]);
        }
    }
    payload
}

pub fn copy_bgra_to_clipboard(width: u32, height: u32, top_down_bgra: &[u8]) -> bool {
    let payload = build_cf_dib_payload(width, height, top_down_bgra);
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, payload.len()) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr.cast::<u8>(), payload.len());
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(hmem);
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_DIB.0 as u32, HANDLE(hmem.0)).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(hmem);
        }
        ok
    }
}

pub fn save_bgra_as_png(
    path: &Path,
    width: u32,
    height: u32,
    top_down_bgra: &[u8],
) -> Result<()> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        let path_str = path.to_string_lossy().to_string();
        // GENERIC_WRITE = 0x40000000
        stream.InitializeFromFilename(&HSTRING::from(path_str), 0x40000000)?;

        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;

        let mut frame: Option<IWICBitmapFrameEncode> = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.expect("WIC frame created");
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;

        let mut pixel_format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut pixel_format)?;
        frame.WritePixels(height, width * 4, top_down_bgra)?;
        frame.Commit()?;
        encoder.Commit()?;
        Ok(())
    }
}

/// Copies the annotated composite screenshot to Windows Clipboard and saves it as a PNG file.
/// Returns the saved PNG path on success.
pub fn save_and_copy_screenshot(frame: &CapturedFrame) -> Option<String> {
    let _ = copy_bgra_to_clipboard(frame.width, frame.height, &frame.bgra_premul);

    let dir = screenshot_output_dir();
    let _ = std::fs::create_dir_all(&dir);

    let mut st = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    let filename = format!(
        "SpotInk_{:04}{:02}{:02}_{:02}{:02}{:02}_{:03}.png",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    );
    let out_path = dir.join(filename);
    match save_bgra_as_png(&out_path, frame.width, frame.height, &frame.bgra_premul) {
        Ok(()) => Some(out_path.to_string_lossy().to_string()),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_bottom_up_cf_dib_payload_correctly() {
        // 2x2 top-down BGRA: row 0 is blue, row 1 is red
        let top_down = vec![
            255, 0, 0, 255, 255, 0, 0, 255, // row 0 (top)
            0, 0, 255, 255, 0, 0, 255, 255, // row 1 (bottom)
        ];
        let payload = build_cf_dib_payload(2, 2, &top_down);
        let hdr_sz = std::mem::size_of::<BITMAPINFOHEADER>();
        assert_eq!(payload.len(), hdr_sz + 16);
        // Bottom-up DIB stores row 1 first, then row 0
        assert_eq!(&payload[hdr_sz..hdr_sz + 4], &[0, 0, 255, 255]);
        assert_eq!(&payload[hdr_sz + 8..hdr_sz + 12], &[255, 0, 0, 255]);
    }
}
