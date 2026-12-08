use crate::config::settings::screenshot_output_dir;
use std::borrow::Cow;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum FramePixelFormat {
    Bgra8,
    Rgba8,
}

#[derive(Debug, Clone)]
pub struct GpuFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub format: FramePixelFormat,
}

impl GpuFrame {
    /// Converts pixel buffer to opaque RGBA8 (swizzling BGRA -> RGBA when needed and setting `alpha = 255`).
    pub fn to_opaque_rgba(&self) -> Vec<u8> {
        let count = (self.width as usize) * (self.height as usize) * 4;
        let mut out = vec![255u8; count];
        let copy_len = self.pixels.len().min(count);
        for (dst, src) in out[..copy_len]
            .chunks_exact_mut(4)
            .zip(self.pixels[..copy_len].chunks_exact(4))
        {
            match self.format {
                FramePixelFormat::Rgba8 => {
                    dst[0] = src[0];
                    dst[1] = src[1];
                    dst[2] = src[2];
                    dst[3] = 255;
                }
                FramePixelFormat::Bgra8 => {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = 255;
                }
            }
        }
        out
    }

    #[allow(dead_code)]
    pub fn to_premul_rgba(&self) -> Vec<u8> {
        let count = (self.width as usize) * (self.height as usize) * 4;
        let mut out = vec![0u8; count];
        let copy_len = self.pixels.len().min(count);
        for (dst, src) in out[..copy_len]
            .chunks_exact_mut(4)
            .zip(self.pixels[..copy_len].chunks_exact(4))
        {
            match self.format {
                FramePixelFormat::Rgba8 => {
                    dst.copy_from_slice(src);
                }
                FramePixelFormat::Bgra8 => {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = src[3];
                }
            }
        }
        out
    }
}

/// Howard Hinnant civil-from-days calendar conversion (UTC timestamp -> YYYY, MM, DD, HH, MM, SS).
fn civil_from_unix_secs(unix_secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let sec_of_day = (unix_secs % 86_400) as u32;
    let hour = sec_of_day / 3600;
    let min = (sec_of_day % 3600) / 60;
    let sec = sec_of_day % 60;

    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32, hour, min, sec)
}

pub fn format_screenshot_filename(unix_secs: u64, millis: u32) -> String {
    let (year, month, day, hour, min, sec) = civil_from_unix_secs(unix_secs);
    format!(
        "SpotInk_{:04}{:02}{:02}_{:02}{:02}{:02}_{:03}.png",
        year,
        month,
        day,
        hour,
        min,
        sec,
        millis % 1000
    )
}

pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() < expected {
        return Err(format!(
            "RGBA buffer too small: got {}, expected {}",
            rgba.len(),
            expected
        ));
    }
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width.max(1), height.max(1));
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG write_header failed: {}", e))?;
        writer
            .write_image_data(&rgba[..expected])
            .map_err(|e| format!("PNG write_image_data failed: {}", e))?;
    }
    Ok(buf)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn copy_rgba_to_clipboard(width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Clipboard init failed: {}", e))?;
    clipboard
        .set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: Cow::Borrowed(rgba),
        })
        .map_err(|e| format!("Clipboard set_image failed: {}", e))?;
    Ok(())
}

/// Copies rendered frame to system clipboard (best-effort) and saves PNG to `~/Pictures/SpotInk`.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub fn save_and_copy_screenshot(frame: &GpuFrame) -> Result<PathBuf, String> {
    let rgba = frame.to_opaque_rgba();
    let _ = copy_rgba_to_clipboard(frame.width, frame.height, &rgba);

    let png_bytes = encode_rgba_to_png(frame.width, frame.height, &rgba)?;
    let dir = screenshot_output_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create_dir_all failed: {}", e))?;

    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let filename = format_screenshot_filename(dur.as_secs(), dur.subsec_millis());
    let path = dir.join(filename);
    let tmp_path = dir.join(format!(
        ".{}.tmp",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("spotink")
    ));

    std::fs::write(&tmp_path, &png_bytes).map_err(|e| format!("write tmp failed: {}", e))?;
    if std::fs::rename(&tmp_path, &path).is_err() {
        std::fs::copy(&tmp_path, &path).map_err(|e| format!("copy tmp failed: {}", e))?;
        let _ = std::fs::remove_file(&tmp_path);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_utc_screenshot_filename_deterministically() {
        // 2024-01-02 03:04:05 UTC = 1704164645
        let name = format_screenshot_filename(1_704_164_645, 78);
        assert_eq!(name, "SpotInk_20240102_030405_078.png");
    }

    #[test]
    fn bgra_swizzle_and_png_round_trip_preserve_pixels() {
        let bgra = vec![
            10, 20, 200, 128, // pixel 0: R=200, G=20, B=10
            40, 210, 30, 0, // pixel 1: R=30, G=210, B=40
        ];
        let frame = GpuFrame {
            width: 2,
            height: 1,
            pixels: bgra,
            format: FramePixelFormat::Bgra8,
        };
        let rgba = frame.to_opaque_rgba();
        assert_eq!(rgba, vec![200, 20, 10, 255, 30, 210, 40, 255]);

        let encoded = encode_rgba_to_png(2, 1, &rgba).expect("encode png");
        let decoder = png::Decoder::new(std::io::Cursor::new(encoded));
        let mut reader = decoder.read_info().expect("read png header");
        let mut out = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).expect("decode frame");
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 1);
        assert_eq!(&out[..8], rgba.as_slice());
    }
}
