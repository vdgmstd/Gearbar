//! Windows 11 style for the popups: DWM acrylic backdrop, rounded corners and the drawing helpers
//! (rounded hover fills, toggle switches) the flyout and its cascades share.
//!
//! The acrylic shows through pixels the window leaves translucent. Popups paint into a 32-bit
//! DIB with GDI, which leaves the alpha channel at zero, so [`present`] rewrites it before the
//! blit: pixels holding a surface colour of the palette become a mostly opaque layer of that
//! colour and everything else (text, icons) fully opaque. Anti-aliased edges keep a fringe of the
//! surface colour, which is within a few percent of the layered result and so invisible.
//!
//! The blur comes from the window composition accent ACCENT_ENABLE_ACRYLICBLURBEHIND (the
//! acrylic blur Windows 10 and 11 give their own flyouts; undocumented, but long stable and used by
//! many shell tools). The documented DWMWA_SYSTEMBACKDROP_TYPE (Windows 11 22H2) is the fallback:
//! on these caption-less popups it composes the window over the desktop without blurring it.
//! Where neither is available the window keeps the solid Windows 11 colours.
use std::cell::RefCell;
use std::collections::HashSet;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, HDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, SendMessageW, WM_NCACTIVATE};
use windows::core::BOOL;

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
        // The tint lives in our own translucent surfaces (see `present`); keep the accent's own
        // gradient nearly clear (a zero alpha makes some builds skip the blur).
        let mut policy = AccentPolicy { state, flags: 0, gradient: 0x0100_0000, animation: 0 };
        let mut data = CompositionData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size: size_of::<AccentPolicy>(),
        };
        set(window, &mut data).as_bool()
    }
}

thread_local! {
    /// Popups using the accent blur (as opposed to the DWM system backdrop).
    static ACCENT: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());

    /// Popups whose backdrop DWM accepted; only these get the alpha rewrite in [`present`].
    static BACKDROP: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

fn set_attribute<T>(window: HWND, attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: &T) -> bool {
    unsafe { DwmSetWindowAttribute(window, attribute, (value as *const T).cast(), size_of::<T>() as u32).is_ok() }
}

/// Apply the Windows 11 chrome on a popup: rounded corners, the theme's frame and acrylic blur.
pub fn prepare_popup(window: HWND) {
    let key = window.0 as isize;
    // A handle value can be reused by a later window: decide afresh every time.
    BACKDROP.with(|set| set.borrow_mut().remove(&key));
    if ACCENT.with(|set| set.borrow_mut().remove(&key)) {
        set_accent(window, ACCENT_DISABLED);
    }
    let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
    set_attribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, &corner);
    // The acrylic tint and the DWM border follow the window's immersive theme.
    let dark = BOOL::from(!crate::theme::is_light());
    set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark);
    if set_accent(window, ACCENT_ENABLE_ACRYLICBLURBEHIND) {
        set_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE);
        BACKDROP.with(|set| set.borrow_mut().insert(key));
        ACCENT.with(|set| set.borrow_mut().insert(key));
        return;
    }
    let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
    if set_attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop) {
        let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(window, &margins);
        }
        BACKDROP.with(|set| set.borrow_mut().insert(key));
        // DWM draws an inactive window's backdrop as a flat colour. Cascades never take focus
        // (WS_EX_NOACTIVATE), so tell them they are active; this changes no focus. The window
        // procedures keep answering WM_NCACTIVATE that way (see `nc_activate`).
        unsafe {
            let _ = SendMessageW(window, WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0)));
        }
    }
}

/// WM_NCACTIVATE for the popups: with the backdrop on, always report the active state so the
/// acrylic does not fall back to a flat colour when focus is elsewhere.
pub fn nc_activate(window: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let backdrop = BACKDROP.with(|set| set.borrow().contains(&(window.0 as isize)));
    let state = if backdrop { WPARAM(1) } else { wparam };
    unsafe { DefWindowProcW(window, WM_NCACTIVATE, state, lparam) }
}

/// Keep `opaque` (client coordinates) out of the backdrop while a child control lives there: a
/// system EDIT paints with GDI, whose zero alpha would let the acrylic show through its text.
/// `None` extends the backdrop over the whole client area again.
pub fn keep_opaque(window: HWND, opaque: Option<RECT>) {
    if !BACKDROP.with(|set| set.borrow().contains(&(window.0 as isize))) {
        return;
    }
    if ACCENT.with(|set| set.borrow().contains(&(window.0 as isize))) {
        // The accent blur covers the whole window: switch it off while the EDIT is up.
        set_accent(window, if opaque.is_some() { ACCENT_DISABLED } else { ACCENT_ENABLE_ACRYLICBLURBEHIND });
        return;
    }
    let mut client = RECT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(window, &mut client);
    }
    let margins = match opaque {
        Some(rect) => MARGINS {
            cxLeftWidth: rect.left.max(0),
            cxRightWidth: (client.right - rect.right).max(0),
            cyTopHeight: rect.top.max(0),
            cyBottomHeight: (client.bottom - rect.bottom).max(0),
        },
        None => MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 },
    };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(window, &margins);
    }
}

/// WCAG contrast every surface must keep with the secondary text, whatever is behind the window.
const MIN_CONTRAST: f32 = 4.5;

/// How much more of the acrylic shows through than the strict readability bound: about 10 % of
/// full opacity. Secondary text then stays above `LARGE_CONTRAST` even over the worst backdrop,
/// and over an ordinary (blurred, mid-tone) desktop well above `MIN_CONTRAST`.
const TRANSLUCENCY: u32 = 26;

/// WCAG contrast secondary text keeps over the worst backdrop with the extra `TRANSLUCENCY`.
#[cfg(test)]
const LARGE_CONTRAST: f32 = 3.0;

/// How much of each surface colour covers the acrylic: the least that keeps secondary text at
/// `MIN_CONTRAST` (WCAG AA) on every surface even over the worst backdrop (white behind a dark
/// panel, black behind a light one), made `TRANSLUCENCY` lighter. Over an ordinary desktop the
/// blur shows through; over a white page a dark panel stays dark, like the Windows flyouts.
fn surface_alpha() -> u32 {
    thread_local! {
        static CACHE: std::cell::Cell<Option<(bool, u32)>> = const { std::cell::Cell::new(None) };
    }
    let palette = crate::theme::get();
    if let Some((light, alpha)) = CACHE.with(|cache| cache.get())
        && light == palette.light
    {
        return alpha;
    }
    let alpha = translucent_alpha(&palette);
    CACHE.with(|cache| cache.set(Some((palette.light, alpha))));
    alpha
}

fn translucent_alpha(palette: &crate::theme::Palette) -> u32 {
    readable_alpha(palette).saturating_sub(TRANSLUCENCY).max(0x80)
}

fn readable_alpha(palette: &crate::theme::Palette) -> u32 {
    let behind = if palette.light { 0x0000_0000 } else { 0x00FF_FFFF };
    let surfaces = [palette.bg, palette.layer, palette.hover, palette.selected, palette.card, palette.card_hover];
    let text = luminance(palette.text_secondary);
    (0x80..=0xFF)
        .find(|&alpha| surfaces.iter().all(|&surface| contrast(text, luminance(over(surface, behind, alpha))) >= MIN_CONTRAST))
        .unwrap_or(0xFF)
}

/// `top` (0x00BBGGRR) at `alpha` over `bottom`, blended per channel as the compositor does.
fn over(top: u32, bottom: u32, alpha: u32) -> u32 {
    let channel = |c: u32, shift: u32| (c >> shift) & 0xff;
    (0..3)
        .map(|i| i * 8)
        .fold(0, |out, shift| out | (((channel(top, shift) * alpha + channel(bottom, shift) * (255 - alpha)) / 255) << shift))
}

/// WCAG relative luminance of a 0x00BBGGRR colour.
fn luminance(color: u32) -> f32 {
    let linear = |shift: u32| {
        let c = ((color >> shift) & 0xff) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(0) + 0.7152 * linear(8) + 0.0722 * linear(16)
}

fn contrast(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Premultiplied pixel for `rgb`: surface colours get the surface alpha, colours far from every
/// surface (text, icons, strokes) are opaque, and anti-aliased blends in between ramp smoothly, so
/// edges never turn into a dotted mix of see-through and solid pixels.
fn layered(rgb: u32, surfaces: &[u32], base: u32) -> u32 {
    let channel = |c: u32, shift: u32| ((c >> shift) & 0xff) as i32;
    let distance = surfaces
        .iter()
        .map(|surface| (0..3).map(|i| (channel(rgb, i * 8) - channel(*surface, i * 8)).abs()).max().unwrap_or(0))
        .min()
        .unwrap_or(255) as u32;
    const RAMP: u32 = 28;
    let alpha = base + (255 - base) * distance.min(RAMP) / RAMP;
    let scale = |shift: u32| (((rgb >> shift) & 0xff) * alpha / 255) << shift;
    (alpha << 24) | scale(16) | scale(8) | scale(0)
}

/// Blit a finished 32-bit top-down DIB (`bits`, `width`×`height`, selected into `memory`) to the
/// window. With an active backdrop every surface colour of the palette (background, command bar,
/// hover and selection fills) becomes the same translucent layer over the acrylic, so no fill
/// looks like an opaque patch; text and icons stay opaque.
pub fn present(window: HWND, hdc: HDC, memory: HDC, bits: *mut core::ffi::c_void, width: i32, height: i32) {
    prepare_alpha(window, bits, width, height);
    unsafe {
        let _ = BitBlt(hdc, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
    }
}

/// Gives the finished frame its alpha (see `present`): premultiplied, translucent surfaces over a
/// backdrop, opaque without one.
pub fn prepare_alpha(window: HWND, bits: *mut core::ffi::c_void, width: i32, height: i32) {
    let backdrop = BACKDROP.with(|set| set.borrow().contains(&(window.0 as isize)));
    if !backdrop && !bits.is_null() && width > 0 && height > 0 {
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize) };
        for pixel in pixels.iter_mut() {
            *pixel |= 0xff00_0000;
        }
    }
    if backdrop && !bits.is_null() && width > 0 && height > 0 {
        let palette = crate::theme::get();
        // DIB pixels are 0xAARRGGBB; COLORREF is 0x00BBGGRR.
        let to_dib = |c: u32| ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff);
        let surfaces = [palette.bg, palette.layer, palette.hover, palette.selected, palette.card, palette.card_hover].map(to_dib);
        let base = surface_alpha();
        let pixels = unsafe { std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize) };
        let mut last = (u32::MAX, 0u32);
        for pixel in pixels.iter_mut() {
            let rgb = *pixel & 0x00ff_ffff;
            if last.0 != rgb {
                last = (rgb, layered(rgb, &surfaces, base));
            }
            *pixel = last.1;
        }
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

    /// Secondary text stays readable on every surface over the worst backdrop, and the panels
    /// keep some transparency.
    #[test]
    fn surfaces_stay_readable_over_any_backdrop() {
        for light in [false, true] {
            crate::theme::set_light(light);
            let palette = crate::theme::get();
            let alpha = readable_alpha(&palette);
            assert!(alpha < 0xF8, "still translucent (light: {light}, alpha {alpha:#x})");
            let behind = if light { 0 } else { 0x00FF_FFFF };
            let worst = luminance(over(palette.bg, behind, alpha));
            assert!(contrast(luminance(palette.text_secondary), worst) >= MIN_CONTRAST);
            let alpha = translucent_alpha(&palette);
            assert!(alpha <= 0xD0, "about 10 % lighter than the strict bound (light: {light}, alpha {alpha:#x})");
            for surface in [palette.bg, palette.layer, palette.hover, palette.selected, palette.card, palette.card_hover] {
                let worst = luminance(over(surface, behind, alpha));
                assert!(contrast(luminance(palette.text_secondary), worst) >= LARGE_CONTRAST);
            }
            println!("light {light}: surface alpha {alpha:#x}");
        }
        crate::theme::set_light(false);
    }
}
