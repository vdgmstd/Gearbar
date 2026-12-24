//! Windows 11 style for the popups: the material of the system's own flyouts, rounded corners and
//! the drawing helpers (rounded hover fills, toggle switches) the flyout and its cascades share.
//!
//! The material (`acrylic`) shows through pixels the window leaves translucent. Popups paint into
//! a 32-bit DIB with GDI, which leaves the alpha channel at zero, so [`present`] works it out
//! before the blit: every colour becomes the most translucent layer that gives this colour over the
//! material's usual one (`Palette::base`). A panel's fill turns into the thin white layer Windows
//! itself puts there, text and icons stay practically opaque, and so do anti-aliased edges in
//! between.
//!
//! On Windows 10, which lacks the material, the window composition accent
//! ACCENT_ENABLE_ACRYLICBLURBEHIND (undocumented, but long stable and used by many shell tools)
//! takes its place, with a tint strong enough to come close. With Windows' transparency effects
//! off, windows are drawn in the solid colours Windows uses then.
use std::cell::RefCell;
use std::collections::HashSet;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_WINDOW_CORNER_PREFERENCE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateRectRgn,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, HDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW, WM_NCACTIVATE, WS_EX_LAYERED,
};
use windows::core::BOOL;

use crate::acrylic;

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    gradient: u32,
    animation: u32,
}

#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

type SetWindowCompositionAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;

fn set_accent(window: HWND, state: u32) -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let Ok(user32) = GetModuleHandleW(windows::core::w!("user32.dll")) else { return false };
        let Some(proc) = GetProcAddress(user32, windows::core::s!("SetWindowCompositionAttribute")) else { return false };
        let set: SetWindowCompositionAttribute = std::mem::transmute(proc);
        // The tint decides nearly all of the brightness, as the material of Windows 11 does.
        let gradient = 0xF000_0000 | crate::theme::get().base;
        let mut policy = AccentPolicy { state, flags: 0, gradient, animation: 0 };
        let mut data = CompositionData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size: size_of::<AccentPolicy>(),
        };
        set(window, &mut data).as_bool()
    }
}

thread_local! {
    /// Popups with the material behind them; only these get translucent pixels in [`present`].
    static BACKDROP: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    /// Those of them that use the accent instead.
    static ACCENT: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

fn has_backdrop(window: HWND) -> bool {
    BACKDROP.with(|set| set.borrow().contains(&(window.0 as isize)))
}

fn set_attribute<T>(window: HWND, attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: &T) -> bool {
    unsafe { DwmSetWindowAttribute(window, attribute, (value as *const T).cast(), size_of::<T>() as u32).is_ok() }
}

/// Whether the window's own alpha channel counts, so that what is behind shows through. Asked for
/// with a blur behind an empty region: since Windows 8 nothing is blurred, only the alpha is left.
fn set_glass(window: HWND, on: bool) {
    unsafe {
        let nowhere = CreateRectRgn(0, 0, -1, -1);
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: BOOL::from(on),
            hRgnBlur: nowhere,
            fTransitionOnMaximized: BOOL(0),
        };
        let _ = DwmEnableBlurBehindWindow(window, &blur);
        let _ = DeleteObject(nowhere.into());
    }
}

/// Apply the Windows 11 chrome on a popup: rounded corners, the theme's frame and the material.
pub fn prepare_popup(window: HWND) {
    let key = window.0 as isize;
    let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corner);
    // The DWM border follows the window's immersive theme.
    let dark = BOOL::from(!crate::theme::is_light());
    set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark);
    // A handle value can be reused by a later window: decide afresh every time.
    BACKDROP.with(|set| set.borrow_mut().remove(&key));
    let had_accent = ACCENT.with(|set| set.borrow_mut().remove(&key));
    if !acrylic::wanted() {
        acrylic::detach(window);
        if had_accent {
            set_accent(window, ACCENT_DISABLED);
        }
        set_glass(window, false);
        return;
    }
    if acrylic::attach(window) {
        set_glass(window, true);
    } else if set_accent(window, ACCENT_ENABLE_ACRYLICBLURBEHIND) {
        ACCENT.with(|set| set.borrow_mut().insert(key));
    } else {
        return;
    }
    BACKDROP.with(|set| set.borrow_mut().insert(key));
}

/// WM_NCACTIVATE for the popups: with the material on, always report the active state so the
/// frame does not fall back to an inactive one when focus is elsewhere.
pub fn nc_activate(window: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let state = if has_backdrop(window) { WPARAM(1) } else { wparam };
    unsafe { DefWindowProcW(window, WM_NCACTIVATE, state, lparam) }
}

/// Gives a system EDIT inside a popup a picture of its own, opaque: it paints with GDI, whose zero
/// alpha would let the material show through its box and text.
pub fn make_child_solid(child: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(child, GWL_EXSTYLE);
        SetWindowLongPtrW(child, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
        let _ = SetLayeredWindowAttributes(child, COLORREF(0), 255, LWA_ALPHA);
    }
}

/// The premultiplied pixel (0xAARRGGBB) that gives `rgb` over `base` with the least alpha.
fn unblend(rgb: u32, base: u32) -> u32 {
    let channels = [16, 8, 0].map(|shift| ((rgb >> shift & 0xff) as i32, (base >> shift & 0xff) as i32));
    // How far each channel is moved from the base, of how far it could be: rounded up, or the
    // layer could not reach the colour.
    let alpha = channels
        .iter()
        .map(|&(c, b)| {
            let (way, room) = if c > b { (c - b, 255 - b) } else { (b - c, b) };
            if way == 0 { 0 } else { (way * 255 + room - 1) / room }
        })
        .max()
        .unwrap_or(255);
    // Never quite clear: a layered window lets clicks through where it is.
    let alpha = alpha.clamp(1, 255);
    channels.iter().fold(alpha as u32, |out, &(c, b)| {
        let part = c - (b * (255 - alpha) + 127) / 255;
        out << 8 | part.clamp(0, alpha) as u32
    })
}

/// Blit a finished 32-bit top-down DIB (`bits`, `width`×`height`, selected into `memory`) to the
/// window, translucent over the material where the window has one.
pub fn present(window: HWND, hdc: HDC, memory: HDC, bits: *mut core::ffi::c_void, width: i32, height: i32) {
    present_around(window, hdc, memory, bits, width, height, None);
}

/// [`present`], with the area `solid` left opaque: around a system EDIT, which is opaque too, so
/// both show the same colour.
pub fn present_around(window: HWND, hdc: HDC, memory: HDC, bits: *mut core::ffi::c_void, width: i32, height: i32, solid: Option<RECT>) {
    let area = solid.filter(|_| !bits.is_null()).unwrap_or_default();
    let (left, right) = (area.left.clamp(0, width), area.right.clamp(0, width));
    let rows = area.top.clamp(0, height)..area.bottom.clamp(0, height);
    let row = |y: i32| unsafe {
        std::slice::from_raw_parts_mut(bits.cast::<u32>().add((y * width + left) as usize), (right - left).max(0) as usize)
    };
    let kept: Vec<Vec<u32>> = rows.clone().map(|y| row(y).to_vec()).collect();
    prepare_alpha(window, bits, width, height);
    for (y, pixels) in rows.zip(kept) {
        for (to, from) in row(y).iter_mut().zip(pixels) {
            *to = from | 0xff00_0000;
        }
    }
    unsafe {
        let _ = BitBlt(hdc, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
    }
}

/// Gives the finished frame its alpha (see `present`): premultiplied layers over the material,
/// opaque without one.
pub fn prepare_alpha(window: HWND, bits: *mut core::ffi::c_void, width: i32, height: i32) {
    if bits.is_null() || width <= 0 || height <= 0 {
        return;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize) };
    if !has_backdrop(window) {
        for pixel in pixels.iter_mut() {
            *pixel |= 0xff00_0000;
        }
        return;
    }
    let base = crate::theme::get().base;
    let mut last = (u32::MAX, 0u32);
    for pixel in pixels.iter_mut() {
        let rgb = *pixel & 0x00ff_ffff;
        if last.0 != rgb {
            last = (rgb, unblend(rgb, base));
        }
        *pixel = last.1;
    }
}

/// Anti-aliased filled rounded rectangle (WinUI list items and buttons use a 4 px radius).
pub fn fill_round(hdc: HDC, rect: RECT, radius: i32, color: u32) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return;
    }
    let mask = round_mask(width, height, radius as f32, None);
    blend_mask(hdc, &mask, rect.left, rect.top, width, height, color);
}

/// Anti-aliased rounded rectangle with a 1 px outline.
pub fn outline_round(hdc: HDC, rect: RECT, radius: i32, fill: u32, stroke: u32) {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return;
    }
    blend_mask(hdc, &round_mask(width, height, radius as f32, None), rect.left, rect.top, width, height, fill);
    blend_mask(hdc, &round_mask(width, height, radius as f32, Some(1.0)), rect.left, rect.top, width, height, stroke);
}

thread_local! {
    /// Rounded-rectangle masks by size, radius and stroke: buttons and row plates come in a few
    /// sizes, and a fold animation redraws them every frame.
    static MASKS: RefCell<std::collections::HashMap<(i32, i32, u32, u32), std::rc::Rc<Vec<u8>>>> = Default::default();
}

/// Coverage of a `width`×`height` rounded rectangle per pixel (signed distance, 1 px ramp).
/// With `stroke`, only a band of that width inside the edge. Cached.
fn round_mask(width: i32, height: i32, radius: f32, stroke: Option<f32>) -> std::rc::Rc<Vec<u8>> {
    let key = (width, height, radius.to_bits(), stroke.map_or(u32::MAX, f32::to_bits));
    if let Some(mask) = MASKS.with(|masks| masks.borrow().get(&key).cloned()) {
        return mask;
    }
    let mask = std::rc::Rc::new(compute_round_mask(width, height, radius, stroke));
    MASKS.with(|masks| {
        let mut masks = masks.borrow_mut();
        if masks.len() > 256 {
            masks.clear();
        }
        masks.insert(key, mask.clone());
    });
    mask
}

fn compute_round_mask(width: i32, height: i32, radius: f32, stroke: Option<f32>) -> Vec<u8> {
    let (half_w, half_h) = (width as f32 / 2.0, height as f32 / 2.0);
    let radius = radius.min(half_w).min(half_h).max(0.0);
    let coverage = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    let mut mask = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let px = (x as f32 + 0.5 - half_w).abs() - (half_w - radius);
            let py = (y as f32 + 0.5 - half_h).abs() - (half_h - radius);
            let outside = (px.max(0.0).powi(2) + py.max(0.0).powi(2)).sqrt();
            let distance = outside + px.max(py).min(0.0) - radius;
            let value = match stroke {
                None => coverage(distance),
                Some(band) => coverage(distance) - coverage(distance + band),
            };
            mask.push((value * 255.0 + 0.5) as u8);
        }
    }
    mask
}

fn blend_mask(hdc: HDC, mask: &[u8], x: i32, y: i32, width: i32, height: i32, color: u32) {
    let (red, green, blue) = (color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff);
    if gearbar::icons::blend_into_dib(hdc, mask, x, y, width, height, (red, green, blue)) {
        return;
    }
    unsafe {
        let memory = CreateCompatibleDC(Some(hdc));
        if memory.is_invalid() {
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
        let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(memory);
            return;
        };
        if !bits.is_null() {
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), mask.len());
            for (pixel, &a) in pixels.iter_mut().zip(mask) {
                let a = u32::from(a);
                // Premultiplied BGRA for AlphaBlend (AC_SRC_ALPHA).
                *pixel = (a << 24) | ((red * a / 255) << 16) | ((green * a / 255) << 8) | (blue * a / 255);
            }
            let previous = SelectObject(memory, bitmap.into());
            let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            let _ = AlphaBlend(hdc, x, y, width, height, memory, 0, 0, width, height, blend);
            let _ = SelectObject(memory, previous);
        }
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
    }
}

pub fn rgb(color: [u8; 3]) -> u32 {
    u32::from(color[0]) | (u32::from(color[1]) << 8) | (u32::from(color[2]) << 16)
}

/// A colour made for a window's background, moved by as much as `surface` differs from it (a
/// button on a hovered row: a step lighter, like the row).
pub fn on_surface(color: u32, surface: u32) -> u32 {
    let base = crate::theme::get().bg;
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as i32;
    let mix = |shift: u32| ((ch(color, shift) + ch(surface, shift) - ch(base, shift)).clamp(0, 255) as u32) << shift;
    mix(0) | mix(8) | mix(16)
}

/// `a` moved `t` of the way to `b` (0x00BBGGRR colours).
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, shift: u32| ((c >> shift) & 0xFF) as f32;
    let mix = |shift: u32| ((ch(a, shift) + (ch(b, shift) - ch(a, shift)) * t).round() as u32) << shift;
    mix(0) | mix(8) | mix(16)
}

/// WinUI ToggleSwitch (40×20 at 100 %): accent pill with a knob on the right when on, outlined
/// pill with a smaller knob on the left when off. `scale` maps logical pixels to device pixels.
pub fn draw_toggle(hdc: HDC, right: i32, center_y: i32, on: bool, hovered: bool, scale: impl Fn(i32) -> i32) {
    let palette = crate::theme::get();
    let width = scale(40);
    let height = scale(20);
    let track = RECT { left: right - width, top: center_y - height / 2, right, bottom: center_y - height / 2 + height };
    let radius = height / 2;
    if on {
        let accent = crate::theme::chrome_accent_rgb();
        fill_round(hdc, track, radius, rgb(accent));
        let knob = scale(if hovered { 14 } else { 12 });
        let cx = track.right - scale(10);
        let knob_rect =
            RECT { left: cx - knob / 2, top: center_y - knob / 2, right: cx - knob / 2 + knob, bottom: center_y - knob / 2 + knob };
        fill_round(hdc, knob_rect, knob / 2, rgb(crate::theme::on_accent_rgb()));
    } else {
        let fill = if hovered { palette.hover } else { palette.edit_bg };
        outline_round(hdc, track, radius, fill, palette.text_secondary);
        let knob = scale(if hovered { 14 } else { 12 });
        let cx = track.left + scale(10);
        let knob_rect =
            RECT { left: cx - knob / 2, top: center_y - knob / 2, right: cx - knob / 2 + knob, bottom: center_y - knob / 2 + knob };
        fill_round(hdc, knob_rect, knob / 2, palette.text_secondary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of a grey level.
    fn luminance(level: u32) -> f32 {
        let c = level as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn over(pixel: u32, behind: u32) -> u32 {
        (pixel & 0xff) + (behind * (255 - (pixel >> 24)) + 127) / 255
    }

    /// Every colour comes out right over the material's usual brightness, and the panel's fill is
    /// the thin layer quick settings have.
    #[test]
    fn colours_survive_the_translucency() {
        for light in [false, true] {
            crate::theme::set_light(light);
            let palette = crate::theme::get();
            for c in 0..=255 {
                let pixel = unblend(c * 0x01_0101, palette.base);
                assert!(over(pixel, palette.base & 0xff).abs_diff(c) <= 1, "light {light}: {c:#x} -> {pixel:#010x}");
                assert!(pixel & 0xff <= pixel >> 24, "premultiplied");
            }
            assert_eq!(unblend(palette.layer, palette.base) >> 24, 1, "the command bar is the bare material");
            let fill = unblend(palette.bg, palette.base) >> 24;
            assert!(if light { (0x38..=0x48).contains(&fill) } else { (0x08..=0x0A).contains(&fill) }, "{fill:#x}");
            // Text covers what is behind it.
            assert!(unblend(palette.text, palette.base) >> 24 >= 0xE0);
        }
        crate::theme::set_light(false);
        // One strong channel is enough to be opaque.
        assert_eq!(unblend(0x0000_00FF, 0x0020_2020), 0xFF00_00FF);
    }

    /// Secondary text stays readable on every surface over the darkest and brightest the material
    /// gets (measured: 32 to 43 in the dark theme, 217 to 242 in the light one).
    #[test]
    fn surfaces_stay_readable_over_any_backdrop() {
        for (light, extremes) in [(false, [32, 43]), (true, [217, 242])] {
            crate::theme::set_light(light);
            let palette = crate::theme::get();
            for surface in [palette.bg, palette.layer, palette.hover, palette.selected, palette.card, palette.card_hover] {
                for behind in extremes {
                    let shown = over(unblend(surface, palette.base), behind);
                    assert!(contrast(palette.text_secondary & 0xff, shown) >= 4.5, "light {light}: {surface:#x} over {behind}");
                }
            }
        }
        crate::theme::set_light(false);
    }
}
