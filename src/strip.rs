use std::ffi::c_void;
use std::slice;

use gearbar::device::DeviceStatus;
use gearbar::ui_fonts;
use gearbar::util::reg_get_dword;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, ULW_ALPHA, UpdateLayeredWindow};

pub const CAPACITY: usize = 5;

/// Windows 11 style widget looks (preference `strip_style`).
pub const STYLE_BATTERY: u8 = 0;
pub const STYLE_PERCENT: u8 = 1;
pub const STYLE_BOTH: u8 = 2;

static STYLE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(STYLE_BATTERY);

pub fn set_style(style: u8) {
    STYLE.store(style.min(STYLE_BOTH), std::sync::atomic::Ordering::Relaxed);
}

fn style() -> u8 {
    STYLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the battery has its level written inside ("Battery and percentage"): the flyout and the
/// hover card draw the same battery as the taskbar.
pub fn battery_shows_level() -> bool {
    style() == STYLE_BOTH
}

/// Live drag feedback: floating chip follows the cursor while others leave a gap.
pub struct DragPaint {
    pub key: String,
    pub cursor_x: i32,
    pub grab_dx: i32,
    pub phase: u32,
}

/// Scale a 96-DPI design length. Prefer [`crate::dpi::effective_for_window`] for `dpi`.
pub fn scaled(value: i32, dpi: i32) -> i32 {
    crate::dpi::scaled(value, dpi)
}

pub fn label(reading: &DeviceStatus) -> String {
    if reading.percent >= 0 { format!("{}%", reading.percent) } else { reading.level_text.clone() }
}

pub fn cell_width(reading: &DeviceStatus, dpi: i32) -> i32 {
    // Windows 11 tray rhythm: device glyph, then the battery and/or the level, a modest gap to the
    // next device.
    let column = match style() {
        STYLE_PERCENT => label_width(reading, dpi),
        _ => level_battery_width(reading, dpi),
    };
    scaled(FLUENT_PAD + DEVICE_GLYPH + FLUENT_GAP + FLUENT_PAD, dpi) + column
}

/// The device icon on the taskbar (96-dpi px): the tray's own 16 px icons, fitted like the font
/// fits them (a wide gamepad lower than a tall mouse, like the system's keyboard icon).
const DEVICE_GLYPH: i32 = 16;

/// Windows 11 style cell: side padding (two of them between neighbours give the tray's 19-20 px
/// between icons), gap between the device glyph and its battery / level,
/// battery glyph size alone and above the level (Segoe Fluent battery, like the tray's), and the
/// distance of each of the two lines from the middle (like the clock's).
pub const FLUENT_PAD: i32 = 8;
const FLUENT_GAP: i32 = 5;

/// Width of the battery (the same in both battery styles, see `gearbar::battery`).
fn level_battery_width(_reading: &DeviceStatus, dpi: i32) -> i32 {
    gearbar::battery::size(dpi).0
}

/// The battery at `(x, middle)`: the battery in the device's ink, the charge in `charge_ink`
/// (the level's colour once low), or the bolt's green while charging; with the level inside in
/// the "Battery and percentage" style.
unsafe fn draw_level_battery(hdc: HDC, reading: &DeviceStatus, x: i32, middle: i32, dpi: i32, charge_ink: COLORREF) {
    let masks = gearbar::battery::masks(reading.percent, reading.charging, style() == STYLE_BOTH, dpi);
    let (width, height) = (masks.width, masks.height);
    let top = middle - height / 2;
    gearbar::icons::draw_coverage(hdc, &masks.frame, width, height, x, top, DEVICE_INK);
    let charge_ink = if reading.charging { BOLT_INK } else { charge_ink };
    gearbar::icons::draw_coverage(hdc, &masks.charge, width, height, x, top, charge_ink);
}

/// Width of the level text in the strip font.
fn label_width(reading: &DeviceStatus, dpi: i32) -> i32 {
    unsafe {
        let screen = GetDC(None);
        let font = ui_fonts::ui_quality(-scaled(12, dpi), FW_NORMAL.0 as i32, ANTIALIASED_QUALITY);
        let previous = SelectObject(screen, font.into());
        let value: Vec<u16> = label(reading).encode_utf16().collect();
        let mut extent = SIZE::default();
        let _ = GetTextExtentPoint32W(screen, &value, &mut extent);
        let _ = SelectObject(screen, previous);
        let _ = DeleteObject(font.into());
        ReleaseDC(None, screen);
        extent.cx
    }
}

/// Row height of one device on a vertical (left/right) taskbar: glyph on top, level below.
pub fn cell_height(dpi: i32) -> i32 {
    scaled(42, dpi)
}

/// Text for a vertical cell: narrow bars cannot fit long `level_text` values, so keep it short.
fn vertical_label(reading: &DeviceStatus) -> String {
    let text = label(reading);
    if text.chars().count() <= 5 { text } else { text.chars().take(4).collect::<String>() + "…" }
}

/// Status tint for charts / history chips (always the light-glyph palette).
pub fn color(reading: &DeviceStatus) -> [u8; 3] {
    color_for(reading, false)
}

/// Strip glyph tint. `dark_glyphs` is true on light taskbars (near-black ink).
pub fn color_for(reading: &DeviceStatus, dark_glyphs: bool) -> [u8; 3] {
    if reading.asleep || !reading.connected {
        if dark_glyphs { [110, 110, 110] } else { [155, 155, 155] }
    } else {
        // Plain taskbar ink, yellow while draining low, red when nearly empty. Near-black on light
        // taskbars so antialiased edges stay readable.
        crate::theme::level_rgb(reading.percent, reading.charging, dark_glyphs).unwrap_or(if dark_glyphs {
            [18, 18, 18]
        } else {
            [255, 255, 255]
        })
    }
}

/// The cell's ink without the level's colour: grey while asleep or off, else the taskbar's ink.
pub fn plain_color_for(reading: &DeviceStatus, dark_glyphs: bool) -> [u8; 3] {
    color_for(&DeviceStatus { percent: 100, charging: false, ..reading.clone() }, dark_glyphs)
}

/// Tint of the battery glyph and level: the Windows accent while charging, otherwise the
/// cell's tint. Painted in the red channel only (see `BATTERY_INK`) so it can differ from the
/// device glyph beside it.
/// Colour of the bolt of a charging battery (the Windows accent); otherwise the cell colour.
pub fn bolt_color_for(reading: &DeviceStatus, dark_glyphs: bool) -> [u8; 3] {
    if reading.connected && !reading.asleep && reading.charging {
        return crate::theme::bolt_rgb(dark_glyphs);
    }
    color_for(reading, dark_glyphs)
}

/// GDI inks of a cell: the device glyph is drawn white, the battery and its level red only, the
/// bolt of a charging battery green only. After drawing, the strongest channel tells which part
/// a pixel belongs to.
const BATTERY_INK: COLORREF = COLORREF(0x0000_00ff);
const DEVICE_INK: COLORREF = COLORREF(0x00ff_ffff);
const BOLT_INK: COLORREF = COLORREF(0x0000_ff00);

/// Premultiplied pixel for a drawn cell pixel: its coverage tinted as device, battery or bolt ink.
fn tinted(pixel: u32, tint: [u8; 3], battery: [u8; 3], bolt: [u8; 3]) -> u32 {
    let (red, green, blue) = (((pixel >> 16) & 255) as u8, ((pixel >> 8) & 255) as u8, (pixel & 255) as u8);
    if green > red && green > blue {
        premultiplied(green, bolt)
    } else if red > blue {
        premultiplied(red, battery)
    } else {
        premultiplied(blue, tint)
    }
}

/// Whether strip icons/text should be dark (for a light taskbar background).
///
/// Prefers a short luminance sample of the taskbar beside the strip; falls back to
/// `SystemUsesLightTheme` (the OS switch tray apps usually follow). No preference is stored —
/// this stays independent of flyout Light mode.
pub fn dark_glyphs_for_taskbar(taskbar: HWND, strip_screen: RECT) -> bool {
    match sample_taskbar_luminance(taskbar, strip_screen) {
        Some(lum) if lum >= 160 => true,
        Some(lum) if lum <= 96 => false,
        _ => system_uses_light_theme(),
    }
}

pub fn system_uses_light_theme() -> bool {
    // Absent → dark system UI (Windows default for taskbar / Start).
    reg_get_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme") == Some(1)
}

fn sample_taskbar_luminance(taskbar: HWND, strip_screen: RECT) -> Option<u32> {
    unsafe {
        let mut bar = RECT::default();
        GetWindowRect(taskbar, &mut bar).ok()?;
        let mid_y = (bar.top + bar.bottom) / 2;
        let pad = ((bar.bottom - bar.top) / 6).max(4);
        // Stay on the taskbar chrome, outside our layered strip (icons nearby can skew color).
        let candidates = [
            POINT { x: strip_screen.left - pad, y: mid_y },
            POINT { x: strip_screen.right + pad, y: mid_y },
            POINT { x: strip_screen.left - pad * 3, y: mid_y },
            POINT { x: strip_screen.right + pad * 3, y: mid_y },
        ];
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mut samples = Vec::with_capacity(candidates.len());
        for point in candidates {
            if point.x < bar.left || point.x >= bar.right {
                continue;
            }
            if point.x >= strip_screen.left && point.x < strip_screen.right {
                continue;
            }
            let color = GetPixel(screen, point.x, point.y);
            if color.0 == u32::MAX {
                continue;
            }
            let r = color.0 & 0xff;
            let g = (color.0 >> 8) & 0xff;
            let b = (color.0 >> 16) & 0xff;
            // Rec. 601 luma, 0..=255.
            samples.push((299 * r + 587 * g + 114 * b) / 1000);
        }
        ReleaseDC(None, screen);
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        Some(samples[samples.len() / 2])
    }
}

pub fn render(
    window: HWND,
    size: SIZE,
    dpi: i32,
    readings: &[DeviceStatus],
    drag: Option<&DragPaint>,
    dark_glyphs: bool,
    vertical: bool,
) -> bool {
    if vertical {
        return render_vertical(window, size, dpi, readings, dark_glyphs);
    }
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data: *mut c_void = std::ptr::null_mut();
        let result = if let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut data, None, 0) {
            let previous = SelectObject(memory, bitmap.into());
            let _ = PatBlt(memory, 0, 0, size.cx, size.cy, BLACKNESS);
            let icon = ui_fonts::icons_quality(-scaled(16, dpi), ANTIALIASED_QUALITY);
            let text = ui_fonts::ui_quality(-scaled(12, dpi), FW_NORMAL.0 as i32, ANTIALIASED_QUALITY);
            let previous_font = SelectObject(memory, icon.into());
            SetBkMode(memory, TRANSPARENT);
            // Coverage is taken from the blue channel after GDI draws; keep white ink and tint via premultiply.
            SetTextColor(memory, COLORREF(0x00ff_ffff));

            let drag_key = drag.map(|d| d.key.as_str());
            let mut boundaries = Vec::new();
            let mut left = 0;
            let mut floating: Option<(&DeviceStatus, i32)> = None;

            for (index, reading) in readings.iter().take(CAPACITY).enumerate() {
                let width = cell_width(reading, dpi);
                if drag_key == Some(reading.key.as_str()) {
                    // Leave a soft gap; the chip is drawn later under the cursor.
                    draw_gap(memory, left, width, size.cy, dpi, dark_glyphs);
                    floating = Some((reading, width));
                    left += width;
                    let gap_tint = if dark_glyphs { [200, 200, 200] } else { [40, 40, 40] };
                    boundaries.push((left as usize, gap_tint, gap_tint, gap_tint));
                    continue;
                }
                let phase = drag.map(|d| d.phase);
                let offset =
                    phase.map_or(0, |phase| if (phase as usize + index).is_multiple_of(2) { scaled(1, dpi) } else { -scaled(1, dpi) });
                draw_device(memory, text, reading, left, offset, size.cy, dpi);
                left += width;
                // With a battery only its charge takes the level's colour, the device and the
                // battery's outline keep the plain ink.
                let tint = if style() == STYLE_PERCENT { color_for(reading, dark_glyphs) } else { plain_color_for(reading, dark_glyphs) };
                boundaries.push((left as usize, tint, color_for(reading, dark_glyphs), bolt_color_for(reading, dark_glyphs)));
            }

            let _ = GdiFlush();
            let pixels = slice::from_raw_parts_mut(data.cast::<u32>(), (size.cx * size.cy) as usize);
            for row in pixels.chunks_exact_mut(size.cx as usize) {
                let mut start = 0;
                for &(end, tint, battery, bolt) in &boundaries {
                    let end = end.min(row.len());
                    for pixel in &mut row[start..end] {
                        *pixel = tinted(*pixel, tint, battery, bolt);
                    }
                    start = end;
                }
                row[start..].fill(0x0100_0000);
                let tail = row.len().saturating_sub(scaled(4, dpi) as usize);
                row[tail..].fill(0);
            }

            if let (Some(drag), Some((reading, width))) = (drag, floating) {
                let lift = scaled(5, dpi);
                let float_x = (drag.cursor_x - drag.grab_dx).clamp(0, (size.cx - width).max(0));
                blit_floating_chip(memory, pixels, size, dpi, reading, float_x, lift, width, icon, text, dark_glyphs);
            }

            let blend =
                BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let origin = POINT::default();
            let drawn = pixels.iter().any(|pixel| pixel >> 24 > 1);
            let shown = drawn
                && UpdateLayeredWindow(
                    window,
                    Some(screen),
                    None,
                    Some(&size),
                    Some(memory),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .is_ok();
            let _ = SelectObject(memory, previous_font);
            let _ = DeleteObject(icon.into());
            let _ = DeleteObject(text.into());
            let _ = SelectObject(memory, previous);
            let _ = DeleteObject(bitmap.into());
            shown
        } else {
            false
        };
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        result
    }
}

/// Vertical taskbar layout: one row per device, stacked top to bottom, each centred across the
/// bar's width. No drag-reorder here (order is still editable in the flyout).
fn render_vertical(window: HWND, size: SIZE, dpi: i32, readings: &[DeviceStatus], dark_glyphs: bool) -> bool {
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data: *mut c_void = std::ptr::null_mut();
        let result = if let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut data, None, 0) {
            let previous = SelectObject(memory, bitmap.into());
            let _ = PatBlt(memory, 0, 0, size.cx, size.cy, BLACKNESS);
            let icon = ui_fonts::icons_quality(-scaled(16, dpi), ANTIALIASED_QUALITY);
            let text = ui_fonts::ui_quality(-scaled(12, dpi), FW_NORMAL.0 as i32, ANTIALIASED_QUALITY);
            let previous_font = SelectObject(memory, icon.into());
            SetBkMode(memory, TRANSPARENT);
            SetTextColor(memory, COLORREF(0x00ff_ffff));

            let row = cell_height(dpi);
            let mut bands = Vec::new();
            for (index, reading) in readings.iter().take(CAPACITY).enumerate() {
                let top = index as i32 * row;
                draw_device_vertical(memory, text, reading, top, size.cx, dpi);
                bands.push(((top + row) as usize, color_for(reading, dark_glyphs), bolt_color_for(reading, dark_glyphs)));
            }

            let _ = GdiFlush();
            let pixels = slice::from_raw_parts_mut(data.cast::<u32>(), (size.cx * size.cy) as usize);
            let mut band = 0;
            for (y, line) in pixels.chunks_exact_mut(size.cx as usize).enumerate() {
                while band < bands.len() && y >= bands[band].0 {
                    band += 1;
                }
                match bands.get(band) {
                    Some(&(_, tint, bolt)) => {
                        for pixel in line.iter_mut() {
                            *pixel = tinted(*pixel, tint, tint, bolt);
                        }
                    }
                    None => line.fill(0x0100_0000),
                }
            }

            let blend =
                BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let origin = POINT::default();
            let drawn = pixels.iter().any(|pixel| pixel >> 24 > 1);
            let shown = drawn
                && UpdateLayeredWindow(
                    window,
                    Some(screen),
                    None,
                    Some(&size),
                    Some(memory),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .is_ok();
            let _ = SelectObject(memory, previous_font);
            let _ = DeleteObject(icon.into());
            let _ = DeleteObject(text.into());
            let _ = SelectObject(memory, previous);
            let _ = DeleteObject(bitmap.into());
            shown
        } else {
            false
        };
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        result
    }
}

unsafe fn draw_device_vertical(hdc: HDC, text: HFONT, reading: &DeviceStatus, top: i32, width: i32, dpi: i32) {
    unsafe {
        let s = |value| scaled(value, dpi);
        // Two lines in the 42 px cell, the block centred: the glyph's ink on the first line, the
        // level's capitals on the second (placed by ink, like the horizontal strip).
        let first = top + s(13);
        let second = top + s(32);
        // The glyph centred on the first line; it never moves (charging turns the level green).
        gearbar::icons::draw(
            hdc,
            reading.icon(),
            (width - s(DEVICE_GLYPH)) / 2,
            first - s(DEVICE_GLYPH) / 2,
            s(DEVICE_GLYPH),
            COLORREF(0x00ff_ffff),
        );
        let _ = SelectObject(hdc, text.into());
        let previous_color = SetTextColor(hdc, if reading.charging { BOLT_INK } else { BATTERY_INK });
        let value: Vec<u16> = vertical_label(reading).encode_utf16().collect();
        let mut extent = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &value, &mut extent);
        let _ = TextOutW(hdc, ((width - extent.cx) / 2).max(0), ui_fonts::cap_centered_y(hdc, second), &value);
        SetTextColor(hdc, previous_color);
    }
}

unsafe fn draw_device(hdc: HDC, text: HFONT, reading: &DeviceStatus, left: i32, offset: i32, height: i32, dpi: i32) {
    unsafe { draw_device_fluent(hdc, text, reading, left, offset, height, dpi) };
}

/// Windows 11 cell: device glyph centred on the strip, then by `style()` the Segoe Fluent battery
/// (with a bolt while charging), the level text, or the battery above the level in two lines like
/// the clock. Everything is drawn white; the caller tints the coverage per cell.
unsafe fn draw_device_fluent(hdc: HDC, text: HFONT, reading: &DeviceStatus, left: i32, offset: i32, height: i32, dpi: i32) {
    unsafe {
        let s = |value| scaled(value, dpi);
        let middle = height / 2 + offset;
        let white = COLORREF(0x00ff_ffff);
        let glyph_x = left + s(FLUENT_PAD);
        gearbar::icons::draw(hdc, reading.icon(), glyph_x, middle - s(DEVICE_GLYPH) / 2, s(DEVICE_GLYPH), white);
        let column_x = glyph_x + s(DEVICE_GLYPH) + s(FLUENT_GAP);
        let value: Vec<u16> = label(reading).encode_utf16().collect();
        let _ = SelectObject(hdc, text.into());
        let mut extent = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &value, &mut extent);
        // The battery and the level are the battery part; a charging battery's bolt has its own ink.
        let ink = BATTERY_INK;
        let previous_color = SetTextColor(hdc, ink);
        match style() {
            STYLE_PERCENT => {
                let _ = TextOutW(hdc, column_x, ui_fonts::cap_centered_y(hdc, middle), &value);
            }
            _ => {
                draw_level_battery(hdc, reading, column_x, middle, dpi, ink);
            }
        }
        SetTextColor(hdc, previous_color);
    }
}

unsafe fn draw_gap(hdc: HDC, left: i32, width: i32, height: i32, dpi: i32, dark_glyphs: bool) {
    unsafe {
        // Dim pill so the empty slot is visible while dragging.
        let pad = scaled(4, dpi);
        let top = scaled(6, dpi);
        let fill = if dark_glyphs { 0x00_d0_d0_d0 } else { 0x00_28_28_28 };
        let brush = CreateSolidBrush(COLORREF(fill));
        let previous = SelectObject(hdc, brush.into());
        let pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        let _ = RoundRect(hdc, left + pad, top, left + width - pad, height - top, scaled(8, dpi), scaled(8, dpi));
        let _ = SelectObject(hdc, pen);
        let _ = SelectObject(hdc, previous);
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn blit_floating_chip(
    hdc: HDC,
    pixels: &mut [u32],
    size: SIZE,
    dpi: i32,
    reading: &DeviceStatus,
    float_x: i32,
    lift: i32,
    width: i32,
    _icon: HFONT,
    text: HFONT,
    dark_glyphs: bool,
) {
    unsafe {
        let chip_h = size.cy;
        let chip_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -chip_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let chip_dc = CreateCompatibleDC(Some(hdc));
        let mut chip_data: *mut c_void = std::ptr::null_mut();
        let Ok(chip_bmp) = CreateDIBSection(Some(chip_dc), &chip_info, DIB_RGB_COLORS, &mut chip_data, None, 0) else {
            let _ = DeleteDC(chip_dc);
            return;
        };
        let prev = SelectObject(chip_dc, chip_bmp.into());
        let _ = PatBlt(chip_dc, 0, 0, width, chip_h, BLACKNESS);
        SetBkMode(chip_dc, TRANSPARENT);
        SetTextColor(chip_dc, COLORREF(0x00ff_ffff));
        // Lift the glyph inside the chip so it reads as “picked up”.
        draw_device(chip_dc, text, reading, 0, -lift / 2, chip_h, dpi);
        let _ = GdiFlush();

        let tint = color_for(reading, dark_glyphs);
        let bolt = bolt_color_for(reading, dark_glyphs);
        let chip_pixels = slice::from_raw_parts_mut(chip_data.cast::<u32>(), (width * chip_h) as usize);
        for pixel in chip_pixels.iter_mut() {
            let (red, green, blue) = (((*pixel >> 16) & 255) as u8, ((*pixel >> 8) & 255) as u8, (*pixel & 255) as u8);
            let (coverage, color) = if green > red && green > blue {
                (green, bolt)
            } else if red > blue {
                (red, tint)
            } else {
                (blue, tint)
            };
            // Slightly stronger alpha so the floating chip stands out.
            let boosted = coverage.saturating_add(coverage / 3);
            *pixel = premultiplied(boosted, color);
        }
        // Soft shadow under the chip: darken destination pixels below the float.
        let shadow_y = (lift / 2).max(1);
        for y in 0..chip_h {
            let dest_y = y + shadow_y;
            if dest_y < 0 || dest_y >= size.cy {
                continue;
            }
            for x in 0..width {
                let dest_x = float_x + x;
                if dest_x < 0 || dest_x >= size.cx {
                    continue;
                }
                let src = chip_pixels[(y * width + x) as usize];
                if src >> 24 <= 1 {
                    continue;
                }
                let di = (dest_y * size.cx + dest_x) as usize;
                if di < pixels.len() {
                    let dest = pixels[di];
                    let da = dest >> 24;
                    pixels[di] = ((da * 5 / 8) << 24)
                        | (((dest >> 16) & 255) * 5 / 8) << 16
                        | (((dest >> 8) & 255) * 5 / 8) << 8
                        | ((dest & 255) * 5 / 8);
                }
            }
        }
        // Overwrite with the floating chip (lifted up).
        for y in 0..chip_h {
            let dest_y = y - lift / 2;
            if dest_y < 0 || dest_y >= size.cy {
                continue;
            }
            for x in 0..width {
                let dest_x = float_x + x;
                if dest_x < 0 || dest_x >= size.cx {
                    continue;
                }
                let src = chip_pixels[(y * width + x) as usize];
                if src >> 24 <= 1 {
                    continue;
                }
                let di = (dest_y * size.cx + dest_x) as usize;
                if di < pixels.len() {
                    pixels[di] = src;
                }
            }
        }

        let _ = SelectObject(chip_dc, prev);
        let _ = DeleteObject(chip_bmp.into());
        let _ = DeleteDC(chip_dc);
    }
}

fn premultiplied(alpha: u8, [red, green, blue]: [u8; 3]) -> u32 {
    let a = u32::from(alpha);
    let scale = |channel: u8| u32::from(channel) * a / 255;
    // Windows ignores mouse input over fully transparent pixels in a layered window.
    (a.max(1) << 24) | (scale(red) << 16) | (scale(green) << 8) | scale(blue)
}

#[cfg(test)]
mod tests {
    #[test]
    fn battery_ink_gets_its_own_tint() {
        let (device, battery) = ([255, 255, 255], [0x6C, 0xCB, 0x5F]); // any tint
        // White ink (device glyph) keeps the cell tint; red-only ink (battery) takes the battery tint.
        let bolt = [0x00, 0x78, 0xD4];
        assert_eq!(tinted(0x00ff_ffff, device, battery, bolt), 0xffff_ffff);
        assert_eq!(tinted(0x00ff_0000, device, battery, bolt), 0xff6c_cb5f);
        assert_eq!(tinted(0x0080_0000, device, battery, bolt) >> 24, 0x80);
        assert_eq!(tinted(0, device, battery, bolt) >> 24, 1);
        // Green-only ink is the bolt of a charging battery.
        assert_eq!(tinted(0x0000_ff00, device, battery, bolt), 0xff00_78d4);
    }

    use super::*;

    #[test]
    fn low_levels_turn_yellow_then_red_and_charging_keeps_the_cell_ink() {
        let mut reading = DeviceStatus { percent: 25, connected: true, ..Default::default() };
        // Device glyph tint: yellow when low, red when nearly empty (dark taskbar shades).
        assert_eq!(color_for(&reading, false), [0xFC, 0xD1, 0x00]);
        reading.percent = 10;
        assert_eq!(color_for(&reading, false), [0xFF, 0x63, 0x63]);
        // Charging: the device glyph and the battery keep the plain ink; only the bolt takes the accent.
        reading.charging = true;
        assert_eq!(color_for(&reading, false), [255, 255, 255]);
        assert_eq!(bolt_color_for(&reading, false), crate::theme::accent_rgb_on(false));
        assert_eq!(premultiplied(0, color_for(&reading, false)), 0x0100_0000);
    }

    #[test]
    fn dark_glyphs_use_near_black_and_asleep_devices_are_grey() {
        let reading = DeviceStatus { percent: 82, connected: true, ..Default::default() };
        assert_eq!(color_for(&reading, false), [255, 255, 255]);
        assert_eq!(color_for(&reading, true), [18, 18, 18]);
        let asleep = DeviceStatus { percent: 82, connected: true, asleep: true, charging: true, ..Default::default() };
        assert_eq!(color_for(&asleep, false), [155, 155, 155]);
        assert_eq!(bolt_color_for(&asleep, true), [110, 110, 110]);
    }
}

#[cfg(test)]
mod level_battery_tests {
    use super::*;

    /// "Battery and percentage" cells (raw inks: battery red, bolt green, device white) for a few
    /// levels, at 100 % and 150 %; see `render_test`.
    #[test]
    fn level_battery_renders() {
        for (style, name) in [(STYLE_BOTH, "strip-level"), (STYLE_BATTERY, "strip-battery")] {
            set_style(style);
            for dpi in [96, 144] {
                let readings: Vec<DeviceStatus> = [
                    (5, false),
                    (30, false),
                    (38, false),
                    (45, false),
                    (50, true),
                    (57, false),
                    (64, true),
                    (72, false),
                    (88, false),
                    (100, true),
                    (-1, false),
                ]
                .into_iter()
                .map(|(percent, charging)| DeviceStatus {
                    name: "Mouse".into(),
                    kind: gearbar::device::DeviceKind::Mouse,
                    percent,
                    charging,
                    ..Default::default()
                })
                .collect();
                let widths: Vec<i32> = readings.iter().map(|r| cell_width(r, dpi)).collect();
                let height = scaled(48, dpi);
                crate::render_test::render_to(&format!("{name}-{dpi}"), widths.iter().sum(), height, |memory, client| unsafe {
                    let _ = FillRect(memory, &client, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    SetBkMode(memory, TRANSPARENT);
                    let text = ui_fonts::ui_quality(-scaled(12, dpi), FW_NORMAL.0 as i32, ANTIALIASED_QUALITY);
                    let mut left = 0;
                    for (reading, width) in readings.iter().zip(&widths) {
                        draw_device_fluent(memory, text, reading, left, 0, height, dpi);
                        left += width;
                    }
                    let _ = DeleteObject(text.into());
                });
            }
        }
        set_style(STYLE_BATTERY);
    }
}
