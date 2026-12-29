use std::ptr::null_mut;

use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconMode {
    Active,
    Paused,
    ReadOnly,
}

fn sdf_rounded_rect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let dx = (x - cx).abs() - (hw - r);
    let dy = (y - cy).abs() - (hh - r);
    let out_dist = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let in_dist = dx.max(dy).min(0.0);
    out_dist + in_dist - r
}

fn sdf_circle(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r
}

fn blend_over(dst: &mut [u8; 4], src_r: u8, src_g: u8, src_b: u8, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    let dst_a = dst[3] as f32 / 255.0;
    let out_a = a + dst_a * inv;
    if out_a <= 0.0001 {
        *dst = [0, 0, 0, 0];
        return;
    }
    // BGRA layout
    let blend_ch = |s: u8, d: u8| -> u8 {
        let v = (s as f32 * a + d as f32 * dst_a * inv) / out_a;
        v.round().clamp(0.0, 255.0) as u8
    };
    dst[0] = blend_ch(src_b, dst[0]);
    dst[1] = blend_ch(src_g, dst[1]);
    dst[2] = blend_ch(src_r, dst[2]);
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Render a crisp anti-aliased BGRA icon bitmap (top-down).
pub fn render_icon_bgra(size: usize, mode: IconMode) -> Vec<u8> {
    let mut pixels = vec![0u8; size * size * 4];
    let s = size as f32;

    let (top_rgb, bot_rgb) = match mode {
        IconMode::Active => ((228u8, 42u8, 42u8), (176u8, 22u8, 28u8)), // X-PopUp crimson red
        IconMode::Paused => ((245u8, 158u8, 11u8), (194u8, 105u8, 6u8)), // Amber
        IconMode::ReadOnly => ((100u8, 116u8, 139u8), (71u8, 85u8, 105u8)), // Slate
    };

    for py in 0..size {
        for px in 0..size {
            // Normalized coordinates in [0, 1]
            let u = (px as f32 + 0.5) / s;
            let v = (py as f32 + 0.5) / s;
            let mut col = [0u8; 4];

            // 1. Rounded-square app badge background
            let d_bg = sdf_rounded_rect(u, v, 0.5, 0.5, 0.44, 0.44, 0.19) * s;
            let bg_a = (0.5 - d_bg).clamp(0.0, 1.0);
            if bg_a > 0.0 {
                let t = v.clamp(0.0, 1.0);
                let r = (top_rgb.0 as f32 * (1.0 - t) + bot_rgb.0 as f32 * t) as u8;
                let g = (top_rgb.1 as f32 * (1.0 - t) + bot_rgb.1 as f32 * t) as u8;
                let b = (top_rgb.2 as f32 * (1.0 - t) + bot_rgb.2 as f32 * t) as u8;
                blend_over(&mut col, r, g, b, bg_a);
            }

            // 2. White chat/log bubble inside badge
            let d_bub = sdf_rounded_rect(u, v, 0.48, 0.46, 0.27, 0.21, 0.08) * s;
            let bub_a = (0.5 - d_bub).clamp(0.0, 1.0);
            if bub_a > 0.0 {
                blend_over(&mut col, 255, 255, 255, bub_a);
            }
            // Small speech-bubble tail on bottom-left
            if u >= 0.27 && u <= 0.42 && v >= 0.63 && v <= 0.77 {
                let tail_edge = (v - 0.63) - (0.42 - u) * 0.9;
                if tail_edge <= 0.02 && (u - 0.27) >= (v - 0.63) * 0.15 {
                    let ta = ((0.02 - tail_edge) * s).clamp(0.0, 1.0);
                    blend_over(&mut col, 255, 255, 255, ta);
                }
            }

            // 3. Inside the white bubble: 2 neat log lines (or pause bars)
            let line_rgb = bot_rgb;
            if mode == IconMode::Paused {
                let d_p1 = sdf_rounded_rect(u, v, 0.41, 0.46, 0.045, 0.11, 0.02) * s;
                let d_p2 = sdf_rounded_rect(u, v, 0.55, 0.46, 0.045, 0.11, 0.02) * s;
                let pa = (0.5 - d_p1.min(d_p2)).clamp(0.0, 1.0);
                if pa > 0.0 {
                    blend_over(&mut col, line_rgb.0, line_rgb.1, line_rgb.2, pa);
                }
            } else {
                let d_l1 = sdf_rounded_rect(u, v, 0.48, 0.40, 0.16, 0.032, 0.015) * s;
                let d_l2 = sdf_rounded_rect(u, v, 0.44, 0.52, 0.12, 0.032, 0.015) * s;
                let la = (0.5 - d_l1.min(d_l2)).clamp(0.0, 1.0);
                if la > 0.0 {
                    blend_over(&mut col, line_rgb.0, line_rgb.1, line_rgb.2, la);
                }
            }

            // 4. Bottom-right live recording green dot (Active mode only)
            if mode == IconMode::Active {
                let d_ring = sdf_circle(u, v, 0.77, 0.77, 0.17) * s;
                let ring_a = (0.5 - d_ring).clamp(0.0, 1.0);
                if ring_a > 0.0 {
                    blend_over(&mut col, 255, 255, 255, ring_a);
                }
                let d_dot = sdf_circle(u, v, 0.77, 0.77, 0.12) * s;
                let dot_a = (0.5 - d_dot).clamp(0.0, 1.0);
                if dot_a > 0.0 {
                    blend_over(&mut col, 34, 197, 94, dot_a); // Bright emerald green
                }
            }

            let off = (py * size + px) * 4;
            pixels[off..off + 4].copy_from_slice(&col);
        }
    }

    pixels
}

/// Create a Win32 HICON from rendered BGRA pixels. Caller owns and must DestroyIcon().
pub fn create_hicon(size: i32, mode: IconMode) -> HICON {
    let pixels = render_icon_bgra(size as usize, mode);
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = size;
        bi.bmiHeader.biHeight = -size; // top-down DIB
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm_color = CreateDIBSection(
            null_mut(),
            &bi,
            DIB_RGB_COLORS,
            &mut bits,
            null_mut(),
            0,
        );
        if hbm_color.is_null() || bits.is_null() {
            return null_mut();
        }
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());

        let hbm_mask = CreateBitmap(size, size, 1, 1, null_mut());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii);
        DeleteObject(hbm_color as _);
        DeleteObject(hbm_mask as _);
        hicon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_icon_non_empty() {
        let px = render_icon_bgra(32, IconMode::Active);
        assert_eq!(px.len(), 32 * 32 * 4);
        let opaque_count = px.chunks_exact(4).filter(|c| c[3] > 200).count();
        assert!(opaque_count > 400);
    }
}
