//! Tintable SVG icon masks (pre-rasterized `*.alpha`) drawn via GDI AlphaBlend.
//!
//! Each `.alpha` is little-endian `u32 width`, `u32 height`, then raw 8-bit coverage
//! (white-on-transparent SVG raster). Call sites pick a COLORREF tint at draw time.
//! In the Windows 11 style the same icons come from the system Segoe Fluent Icons font instead
//! ([`Icon::glyph`]), rasterized once per size into the same kind of coverage mask.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::BLENDFUNCTION;
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreatePen, DIB_RGB_COLORS,
    DT_CENTER, DT_NOCLIP, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, HDC, LineTo, MoveToEx, PS_SOLID,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};

use crate::device::DeviceKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Mouse,
    Keyboard,
    Headset,
    Earbuds,
    Speaker,
    Gamepad,
    Phone,
    Microphone,
    Monitor,
    Battery,
    BatteryLow,
    BatteryFull,
    Battery75,
    Battery50,
    Battery25,
    Bolt,
    Pen,
    Eye,
    EyeOff,
    Close,
    Refresh,
    Plus,
    Settings,
    Check,
    ChevronDown,
    ChevronRight,
    Drag,
    Warning,
    Info,
    History,
    Chart,
    Download,
    PinOn,
    PinOff,
    NotificationOn,
    NotificationOff,
    /// "Don't allow": a circle with a slash.
    Blocked,
    // More device icons for the flyout's icon picker (font glyphs, or drawings in `device_icons`).
    HeadsetMic,
    EarbudsPlug,
    EarbudsCase,
    Xbox,
    PlayStation,
    DualShock,
    Touchpad,
    Numpad,
    Stylus,
    Vr,
    Tablet,
    Laptop,
    Camera,
    Webcam,
    Band,
    Glasses,
    Device,
    Search,
    /// Turn off / disconnect a device.
    Power,
    /// Remove a device.
    Delete,
    /// Every light at once.
    Light,
    /// The lights inside the case: motherboard, fans, strips.
    Board,
}

impl Icon {}

impl Icon {
    /// Segoe Fluent Icons codepoint used for this icon in the Windows 11 style.
    pub fn glyph(self) -> char {
        match self {
            Icon::Mouse => '\u{E962}',
            Icon::Keyboard => '\u{E765}',
            Icon::Headset => '\u{E7F6}',
            Icon::Earbuds => '\u{F4C0}',
            Icon::Speaker => '\u{E7F5}',
            Icon::Gamepad => '\u{E7FC}',
            Icon::Phone => '\u{E8EA}',
            Icon::Microphone => '\u{E720}',
            Icon::Monitor => '\u{E7F4}',
            Icon::Battery | Icon::BatteryFull => '\u{E83F}',
            Icon::Battery75 => '\u{E857}',
            Icon::Battery50 => '\u{E855}',
            Icon::Battery25 => '\u{E852}',
            Icon::BatteryLow => '\u{E851}',
            Icon::Bolt => '\u{E945}',
            Icon::Pen => '\u{E70F}',
            Icon::Eye => '\u{E890}',
            Icon::EyeOff => '\u{ED1A}',
            Icon::Close => '\u{E711}',
            Icon::Refresh => '\u{E72C}',
            Icon::Plus => '\u{E710}',
            Icon::Settings => '\u{E713}',
            Icon::Check => '\u{E73E}',
            Icon::ChevronDown => '\u{E70D}',
            Icon::ChevronRight => '\u{E76C}',
            Icon::Drag => '\u{E76F}',
            Icon::Warning => '\u{E7BA}',
            Icon::Info => '\u{E946}',
            Icon::History => '\u{E81C}',
            Icon::Chart => '\u{E9D2}',
            Icon::Download => '\u{E896}',
            Icon::PinOn => '\u{E841}',
            Icon::PinOff => '\u{E718}',
            Icon::NotificationOn => '\u{EA8F}',
            Icon::NotificationOff => '\u{E7ED}',
            Icon::Blocked => '\u{E733}',
            Icon::Search => '\u{E721}',
            Icon::Power => '\u{E7E8}',
            Icon::Delete => '\u{E74D}',
            Icon::Light => '\u{EA80}',
            Icon::Board => '\u{E950}',
            Icon::HeadsetMic => '\u{E95B}',
            Icon::Touchpad => '\u{EFA5}',
            Icon::Numpad => '\u{E8EF}',
            Icon::Stylus => '\u{EDC6}',
            Icon::Vr => '\u{F119}',
            Icon::Tablet => '\u{E70A}',
            Icon::Laptop => '\u{E7F8}',
            Icon::Camera => '\u{E722}',
            Icon::Webcam => '\u{E960}',
            Icon::Band => '\u{E95E}',
            Icon::Glasses => '\u{EB25}',
            Icon::Device => '\u{F158}',
            // Drawn in `device_icons`; these characters only stand in where a font glyph is required.
            Icon::EarbudsPlug | Icon::EarbudsCase => '\u{F4C0}',
            Icon::Xbox | Icon::PlayStation | Icon::DualShock => '\u{E7FC}',
        }
    }
}

/// Segoe Fluent Icons battery for a level, in 10 % steps like the Windows battery flyout.
/// Battery0–9 are E850–E859 and Battery10 is E83F; BatteryCharging0–8 are E85A–E862,
/// BatteryCharging9 E83E and BatteryCharging10 EA93.
pub fn battery_glyph(percent: i32, charging: bool) -> char {
    let step = ((percent.clamp(0, 100) + 5) / 10) as u32;
    let code = match (charging, step) {
        (false, 10) => 0xE83F,
        (false, n) => 0xE850 + n,
        // EA93 is the full charging battery; EA94 / EA95 are the battery saver leaf.
        (true, 10) => 0xEA93,
        (true, 9) => 0xE83E,
        (true, n) => 0xE85A + n,
    };
    char::from_u32(code).unwrap_or('\u{E83F}')
}

impl Icon {
    /// The picture for a device's sound output: the device itself when it is something you wear
    /// to listen (earbuds, a headset); anything else (a speaker, a gamepad, a phone...) plays
    /// through its built-in speaker.
    pub fn sound_output(self) -> Icon {
        match self {
            Icon::Headset | Icon::Earbuds | Icon::EarbudsPlug => self,
            Icon::HeadsetMic => Icon::Headset,
            Icon::EarbudsCase => Icon::Earbuds,
            _ => Icon::Speaker,
        }
    }
}

impl DeviceKind {
    /// SVG silhouette for this device kind (earbuds get their own glyph).
    pub fn icon(self) -> Icon {
        match self {
            DeviceKind::Mouse => Icon::Mouse,
            DeviceKind::Keyboard => Icon::Keyboard,
            DeviceKind::Headset => Icon::Headset,
            DeviceKind::Earbuds => Icon::Earbuds,
            DeviceKind::Speaker => Icon::Speaker,
            DeviceKind::Gamepad => Icon::Gamepad,
            DeviceKind::Phone => Icon::Phone,
            DeviceKind::Microphone => Icon::Microphone,
            DeviceKind::Other => Icon::Monitor,
        }
    }
}

/// Draw a tinted icon into `hdc` at `(x, y)` sized to `size`×`size` CSS pixels.
pub fn draw(hdc: HDC, icon: Icon, x: i32, y: i32, size: i32, color: COLORREF) {
    let Some(shapes) = crate::device_icons::shapes_sized(icon, size) else {
        return draw_glyph(hdc, icon.glyph(), x, y, size, color);
    };
    if size <= 0 {
        return;
    }
    let cached = DRAWINGS.with(|cache| cache.borrow().get(&(icon, size)).cloned());
    let mask = cached.unwrap_or_else(|| {
        let mask = Rc::new(crate::device_icons::rasterize(shapes, size));
        DRAWINGS.with(|cache| cache.borrow_mut().insert((icon, size), mask.clone()));
        mask
    });
    blit_mask(hdc, &mask, size, size, x, y, size, color);
}

thread_local! {
    /// Line-drawn device icons, by icon and size.
    static DRAWINGS: RefCell<HashMap<(Icon, i32), Rc<Vec<u8>>>> = RefCell::new(HashMap::new());
    static GLYPHS: RefCell<HashMap<(char, i32), Rc<Vec<u8>>>> = RefCell::new(HashMap::new());
}

/// How much wider than tall a device icon may grow: every device icon is as tall as its box, a
/// wide one (a gamepad, a keyboard) a little wider than the box so its details keep their room.
const DEVICE_WIDE: f32 = 1.25;

/// Draw a device's icon in a `size` box at (x, y): its ink as tall as the box (or as wide as
/// `DEVICE_WIDE` boxes, if that comes first), centred on the box, so every device icon has the
/// same height and the same line weight next to the others.
pub fn draw_device(hdc: HDC, icon: Icon, x: i32, y: i32, size: i32, color: COLORREF) {
    if size <= 0 {
        return;
    }
    let cached = DEVICE_MASKS.with(|cache| cache.borrow().get(&(icon, size)).cloned());
    let masks = cached.unwrap_or_else(|| {
        let mask = Rc::new(device_mask(icon, size));
        DEVICE_MASKS.with(|cache| cache.borrow_mut().insert((icon, size), mask.clone()));
        mask
    });
    let (mask, w, h) = &*masks;
    draw_coverage(hdc, mask, *w, *h, x + (size - w) / 2, y + (size - h) / 2, color);
}

/// The size of a device icon's ink in a `size` box (`draw_device`): wide icons may be wider.
pub fn device_size(icon: Icon, size: i32) -> (i32, i32) {
    if size <= 0 {
        return (0, 0);
    }
    let cached = DEVICE_MASKS.with(|cache| cache.borrow().get(&(icon, size)).cloned());
    let masks = cached.unwrap_or_else(|| {
        let mask = Rc::new(device_mask(icon, size));
        DEVICE_MASKS.with(|cache| cache.borrow_mut().insert((icon, size), mask.clone()));
        mask
    });
    (masks.1, masks.2)
}

thread_local! {
    /// Device icons fitted to their box (`draw_device`), by icon and box size.
    static DEVICE_MASKS: RefCell<HashMap<(Icon, i32), Rc<(Vec<u8>, i32, i32)>>> = RefCell::new(HashMap::new());
}

/// The ink of a coverage mask (`size` square) cut out: (mask, width, height).
fn crop_ink(mask: &[u8], size: i32) -> (Vec<u8>, i32, i32) {
    let (mut left, mut top, mut right, mut bottom) = (size, size, -1, -1);
    for y in 0..size {
        for x in 0..size {
            if mask[(y * size + x) as usize] > 0 {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    if right < 0 {
        return (Vec::new(), 0, 0);
    }
    let (w, h) = (right - left + 1, bottom - top + 1);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in top..=bottom {
        out.extend_from_slice(&mask[(y * size + left) as usize..=(y * size + right) as usize]);
    }
    (out, w, h)
}

/// A device icon's ink fitted to a `size` box (see `draw_device`).
pub fn device_mask(icon: Icon, size: i32) -> (Vec<u8>, i32, i32) {
    let max_w = (size as f32 * DEVICE_WIDE).floor() as i32;
    // The scale that makes the ink as tall as the box, or as wide as allowed.
    let fit = |w: i32, h: i32| if w <= 0 || h <= 0 { 1.0 } else { (size as f32 / h as f32).min(max_w as f32 / w as f32) };
    match crate::device_icons::shapes_sized(icon, size) {
        Some(shapes) => {
            let stroke = size as f32 / 16.0;
            let (_, w, h) = crop_ink(&crate::device_icons::rasterize_stroke(shapes, size, stroke), size);
            let mut big = (size as f32 * fit(w, h)).round() as i32;
            loop {
                let (mask, w, h) = crop_ink(&crate::device_icons::rasterize_stroke(shapes, big, stroke), big);
                if (h <= size && w <= max_w) || big <= size {
                    // Edges pulled toward whole pixels, as crisp as the hinted font's.
                    let mask = mask.iter().map(|&c| sharpen(c)).collect();
                    return (mask, w, h);
                }
                big -= 1;
            }
        }
        None => {
            let glyph = icon.glyph();
            let Some(probe) = rasterize_glyph(glyph, size) else { return (Vec::new(), 0, 0) };
            let (_, w, h) = crop_ink(&probe, size);
            // The font hinted at the larger size keeps its one-pixel lines.
            let mut em = (size as f32 * fit(w, h)).round() as i32;
            loop {
                let Some(mask) = rasterize_glyph(glyph, em) else { return (Vec::new(), 0, 0) };
                let (mask, w, h) = crop_ink(&mask, em);
                if (h <= size && w <= max_w) || em <= size {
                    return (mask, w, h);
                }
                em -= 1;
            }
        }
    }
}

/// Coverage pushed toward full or none (smoothstep over the middle of the ramp).
fn sharpen(coverage: u8) -> u8 {
    let t = ((coverage as f32 / 255.0 - 0.2) / 0.6).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
}

/// Draw one icon-font glyph (Segoe Fluent Icons / MDL2) tinted, centred in a `size` square.
pub fn draw_glyph(hdc: HDC, glyph: char, x: i32, y: i32, size: i32, color: COLORREF) {
    if size <= 0 {
        return;
    }
    let cached = GLYPHS.with(|cache| cache.borrow().get(&(glyph, size)).cloned());
    let mask = match cached {
        Some(mask) => mask,
        None => {
            let Some(mask) = rasterize_glyph(glyph, size) else { return };
            let mask = Rc::new(mask);
            GLYPHS.with(|cache| cache.borrow_mut().insert((glyph, size), mask.clone()));
            mask
        }
    };
    blit_mask(hdc, &mask, size, size, x, y, size, color);
}

/// The icon font's coverage for `glyph` (tests use it to list the font).
pub fn glyph_mask(glyph: char, size: i32) -> Option<Vec<u8>> {
    rasterize_glyph(glyph, size)
}

/// White-on-black grayscale render of the glyph, its ink centred in a `size` square (icon fonts
/// sit their drawings lower in the line box than DT_VCENTER assumes). Coverage is the brightest
/// channel.
fn rasterize_glyph(glyph: char, size: i32) -> Option<Vec<u8>> {
    // Render on a 2× canvas so nothing clips, then cut the ink's bounding box out centred.
    let canvas = size * 2;
    let coverage = render_text_coverage(&glyph.to_string(), crate::ui_fonts::icons_quality(-size, ANTIALIASED_QUALITY), canvas, canvas)?;
    let (mut left, mut top, mut right, mut bottom) = (canvas, canvas, -1, -1);
    for y in 0..canvas {
        for x in 0..canvas {
            if coverage[(y * canvas + x) as usize] > 0 {
                left = left.min(x);
                right = right.max(x);
                top = top.min(y);
                bottom = bottom.max(y);
            }
        }
    }
    let mut mask = vec![0u8; (size * size) as usize];
    if right < 0 {
        return Some(mask);
    }
    let (ink_w, ink_h) = (right - left + 1, bottom - top + 1);
    let (dx, dy) = ((size - ink_w) / 2 - left, (size - ink_h) / 2 - top);
    for y in top..=bottom {
        for x in left..=right {
            let (tx, ty) = (x + dx, y + dy);
            if (0..size).contains(&tx) && (0..size).contains(&ty) {
                mask[(ty * size + tx) as usize] = coverage[(y * canvas + x) as usize];
            }
        }
    }
    Some(mask)
}

/// Grayscale coverage of `text` drawn white at (0, 0) with `font` (deleted afterwards) on a
/// `width`×`height` canvas — centred, since glyph sizes vary.
pub fn render_text_coverage(text: &str, font: windows::Win32::Graphics::Gdi::HFONT, width: i32, height: i32) -> Option<Vec<u8>> {
    unsafe {
        let mem = CreateCompatibleDC(None);
        if mem.is_invalid() {
            let _ = DeleteObject(font.into());
            return None;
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
            let _ = DeleteObject(font.into());
            return None;
        };
        let mut coverage = None;
        if !bits.is_null() {
            let previous = SelectObject(mem, bitmap.into());
            let old_font = SelectObject(mem, font.into());
            SetBkMode(mem, TRANSPARENT);
            SetTextColor(mem, COLORREF(0x00FF_FFFF));
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut rect = RECT { left: 0, top: 0, right: width, bottom: height };
            let _ = DrawTextW(mem, &mut wide, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX);
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize);
            coverage = Some(pixels.iter().map(|p| ((p >> 16) & 0xff).max((p >> 8) & 0xff).max(p & 0xff) as u8).collect());
            let _ = SelectObject(mem, old_font);
            let _ = SelectObject(mem, previous);
        }
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
        coverage
    }
}

/// Tint an 8-bit coverage mask (`width`×`height`) and alpha-blend it into a `size` square.
fn blit_mask(hdc: HDC, alpha: &[u8], width: i32, height: i32, x: i32, y: i32, size: i32, color: COLORREF) {
    draw_coverage_scaled(hdc, alpha, width, height, x, y, size, size, color);
}

/// Tint an 8-bit coverage mask (`width`×`height`, row by row) and alpha-blend it at `(x, y)`.
pub fn draw_coverage(hdc: HDC, alpha: &[u8], width: i32, height: i32, x: i32, y: i32, color: COLORREF) {
    draw_coverage_scaled(hdc, alpha, width, height, x, y, width, height, color);
}

fn draw_coverage_scaled(hdc: HDC, alpha: &[u8], width: i32, height: i32, x: i32, y: i32, dest_w: i32, dest_h: i32, color: COLORREF) {
    let expected = (width as usize).saturating_mul(height as usize);
    if alpha.len() < expected {
        return;
    }

    let cr = color.0;
    let red = (cr & 0xff) as u8;
    let green = ((cr >> 8) & 0xff) as u8;
    let blue = ((cr >> 16) & 0xff) as u8;
    if dest_w == width
        && dest_h == height
        && blend_into_dib(hdc, &alpha[..expected], x, y, width, height, (red.into(), green.into(), blue.into()))
    {
        return;
    }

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

        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), expected);
        for (i, &a) in alpha.iter().take(expected).enumerate() {
            if a == 0 {
                pixels[i] = 0;
                continue;
            }
            // Premultiplied BGRA for AlphaBlend (AC_SRC_OVER + AC_SRC_ALPHA).
            let r = (u16::from(red) * u16::from(a) / 255) as u32;
            let g = (u16::from(green) * u16::from(a) / 255) as u32;
            let b = (u16::from(blue) * u16::from(a) / 255) as u32;
            pixels[i] = (u32::from(a) << 24) | (r << 16) | (g << 8) | b;
        }

        let previous = SelectObject(mem, bitmap.into());
        let blend = BLENDFUNCTION {
            BlendOp: 0, // AC_SRC_OVER
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1, // AC_SRC_ALPHA
        };
        let _ = AlphaBlend(hdc, x, y, dest_w, dest_h, mem, 0, 0, width, height, blend);
        let _ = SelectObject(mem, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
    }
}

/// Blends `mask` in `color` straight into the 32-bit DIB selected in `hdc` (the paint buffers
/// are such DIBs), as AlphaBlend would, inside the DC's clip rectangle. False when `hdc` is not
/// like that (another bitmap, a clip that is not a rectangle, a moved origin): the caller blends
/// through GDI then.
pub fn blend_into_dib(hdc: HDC, mask: &[u8], x: i32, y: i32, width: i32, height: i32, (red, green, blue): (u32, u32, u32)) -> bool {
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{
            DIBSECTION, GdiFlush, GetClipBox, GetCurrentObject, GetObjectW, GetViewportOrgEx, GetWindowOrgEx, OBJ_BITMAP, SIMPLEREGION,
        };
        let mut dib = DIBSECTION::default();
        let object = GetCurrentObject(hdc, OBJ_BITMAP);
        if object.is_invalid()
            || GetObjectW(object, size_of::<DIBSECTION>() as i32, Some((&mut dib as *mut DIBSECTION).cast()))
                != size_of::<DIBSECTION>() as i32
        {
            return false;
        }
        let bm = dib.dsBm;
        if bm.bmBits.is_null() || bm.bmBitsPixel != 32 {
            return false;
        }
        let (mut viewport, mut origin) = (POINT::default(), POINT::default());
        let _ = GetViewportOrgEx(hdc, &mut viewport);
        let _ = GetWindowOrgEx(hdc, &mut origin);
        if viewport != POINT::default() || origin != POINT::default() {
            return false;
        }
        let mut clip = RECT::default();
        if GetClipBox(hdc, &mut clip) != SIMPLEREGION {
            return false;
        }
        let left = x.max(clip.left).max(0);
        let top = y.max(clip.top).max(0);
        let right = (x + width).min(clip.right).min(bm.bmWidth);
        let bottom = (y + height).min(clip.bottom).min(bm.bmHeight);
        if left >= right || top >= bottom {
            return true;
        }
        // Earlier GDI drawing may still be queued.
        let _ = GdiFlush();
        // Every DIB here is made top-down (a negative height); GetObject reports the height
        // without its sign, so the rows are taken as top-down.
        let stride = bm.bmWidthBytes as usize / 4;
        let pixels = std::slice::from_raw_parts_mut(bm.bmBits.cast::<u32>(), stride * bm.bmHeight as usize);
        for row in top..bottom {
            let line = row as usize * stride;
            let mask_line = ((row - y) * width) as usize;
            for column in left..right {
                let a = u32::from(mask[mask_line + (column - x) as usize]);
                if a == 0 {
                    continue;
                }
                let pixel = &mut pixels[line + column as usize];
                let d = *pixel;
                let mix = |c: u32, shift: u32| (c * a + ((d >> shift) & 0xff) * (255 - a) + 127) / 255;
                let alpha = a + ((d >> 24) & 0xff) * (255 - a) / 255;
                *pixel = (alpha << 24) | (mix(red, 16) << 16) | (mix(green, 8) << 8) | mix(blue, 0);
            }
        }
        true
    }
}

/// A diagonal slash over an icon, with a gap in the background colour around it (Fluent "off").
pub fn strike(hdc: HDC, x: i32, y: i32, size: i32, color: COLORREF, background: u32) {
    unsafe {
        let line = (size / 12).max(1);
        for (width, rgb) in [(line + 2 * (size / 16).max(1), COLORREF(background)), (line, color)] {
            let pen = CreatePen(PS_SOLID, width, rgb);
            let old = SelectObject(hdc, pen.into());
            let _ = MoveToEx(hdc, x + size / 8, y + size / 8, None);
            let _ = LineTo(hdc, x + size - size / 8, y + size - size / 8);
            let _ = SelectObject(hdc, old);
            let _ = DeleteObject(pen.into());
        }
    }
}
