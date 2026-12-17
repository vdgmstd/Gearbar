//! Soft transparent drop shadows (alpha-blended, feathered — never opaque slabs).
//!
//! Paint path: build a 32-bpp premultiplied DIB of expanding rounded rects with
//! decreasing alpha, then [`AlphaBlend`] onto the destination. Outer passes are
//! nearly transparent; there is no solid filled card behind the content.

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, HDC, SelectObject,
};

/// Logical feather (~Photoshop soft shadow). Callers pass DPI-scaled pixels.
pub const FEATHER_LOGICAL: i32 = 50;

/// Draw a soft centered shadow under `card` (destination coords).
/// `feather` is the blur/feather radius in pixels; `offset_y` biases the glow slightly down.
pub fn draw(hdc: HDC, card: RECT, corner: i32, feather: i32, offset_y: i32) {
    let feather = feather.max(8);
    let pad = feather + offset_y.max(0) + 2;
    let dest_left = card.left - pad;
    let dest_top = card.top - pad;
    let width = (card.right - card.left) + pad * 2;
    let height = (card.bottom - card.top) + pad * 2;
    if width <= 0 || height <= 0 {
        return;
    }

    // Shadow rectangle relative to the temp DIB, with optional downward bias.
    let local = RECT {
        left: pad,
        top: pad + offset_y.max(0),
        right: pad + (card.right - card.left),
        bottom: pad + (card.bottom - card.top) + offset_y.max(0),
    };

    unsafe {
        let mem = CreateCompatibleDC(Some(hdc));
        if mem.is_invalid() {
            return;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            return;
        };
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem);
            return;
        }

        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize);
        pixels.fill(0);

        // Multi-pass expanding rounded rects: outer = very soft, inner = slightly stronger.
        // Step by 2px for speed; quadratic falloff reads like a ~50px feather.
        let passes = (feather / 2).max(6);
        for i in 0..passes {
            let expand = feather - i * 2;
            if expand <= 0 {
                continue;
            }
            // Outer expand → tiny alpha; near the card → higher (still translucent).
            let t = 1.0 - (expand as f32 / feather as f32);
            let alpha = ((18.0 + 42.0 * t * t) as i32).clamp(2, 56) as u8;
            let r = RECT { left: local.left - expand, top: local.top - expand, right: local.right + expand, bottom: local.bottom + expand };
            let radius = (corner + expand / 2).max(2);
            stamp_round_rect(pixels, width, height, r, radius, alpha);
        }

        let previous = SelectObject(mem, bitmap.into());
        let blend = BLENDFUNCTION {
            BlendOp: 0, // AC_SRC_OVER
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1, // AC_SRC_ALPHA
        };
        let _ = AlphaBlend(hdc, dest_left, dest_top, width, height, mem, 0, 0, width, height, blend);
        let _ = SelectObject(mem, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
    }
}

fn stamp_round_rect(pixels: &mut [u32], stride: i32, height: i32, rc: RECT, radius: i32, alpha: u8) {
    let left = rc.left.max(0);
    let top = rc.top.max(0);
    let right = rc.right.min(stride);
    let bottom = rc.bottom.min(height);
    if left >= right || top >= bottom {
        return;
    }
    let radius = radius.min((right - left) / 2).min((bottom - top) / 2).max(0);
    let r2 = (radius as i64) * (radius as i64);

    for y in top..bottom {
        for x in left..right {
            if !inside_round_rect(x, y, left, top, right, bottom, radius, r2) {
                continue;
            }
            let i = (y * stride + x) as usize;
            // Max-combine so overlapping passes keep the stronger coverage (no double-dark slab).
            let existing = (pixels[i] >> 24) as u8;
            if alpha > existing {
                let a = u32::from(alpha);
                // Premultiplied black.
                pixels[i] = a << 24;
            }
        }
    }
}

fn inside_round_rect(x: i32, y: i32, left: i32, top: i32, right: i32, bottom: i32, radius: i32, r2: i64) -> bool {
    if radius <= 0 {
        return true;
    }
    let cx = if x < left + radius {
        left + radius
    } else if x >= right - radius {
        right - radius - 1
    } else {
        return true;
    };
    let cy = if y < top + radius {
        top + radius
    } else if y >= bottom - radius {
        bottom - radius - 1
    } else {
        return true;
    };
    // Only test when in a corner cell.
    let in_corner_x = x < left + radius || x >= right - radius;
    let in_corner_y = y < top + radius || y >= bottom - radius;
    if !(in_corner_x && in_corner_y) {
        return true;
    }
    let dx = (x - cx) as i64;
    let dy = (y - cy) as i64;
    dx * dx + dy * dy <= r2
}

/// Convenience: COLORREF helper unused by shadow but kept for call-site symmetry.
#[allow(dead_code)]
pub fn black() -> COLORREF {
    COLORREF(0)
}
