//! What the program's own windows (settings, lighting) share: the frame with its caption, moving and
//! resizing by it, painting through a bitmap, and small text helpers.
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use gearbar::ui_fonts;
use gearbar::{icons, util::wide};

use crate::{dpi, fluent};

/// Logical (96 DPI) sizes.
pub const CAPTION: i32 = 40;
/// Margin left and right of a page.
pub const SIDE: i32 = 20;
/// The gap after an icon, before its text.
pub const ICON_GAP: i32 = 12;
const CLOSE_W: i32 = 46;
/// The app icon in the caption: as big as the list's header icon (and the device icons there).
const BRAND: i32 = 24;
/// Thickness of the resizing border around the window.
const RESIZE_BORDER: i32 = 6;

pub fn work_area(point: POINT) -> RECT {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() { info.rcWork } else { RECT { left: 0, top: 0, right: 1280, bottom: 720 } }
    }
}

/// Creates a window of `class` in the middle of `area` and shows it, `title` before the program's
/// name; `ready` runs before it shows.
pub fn open(class: PCWSTR, proc: WNDPROC, title: &str, (width, height): (i32, i32), area: RECT, ready: impl FnOnce(HWND), dpi: i32) {
    unsafe {
        let instance = GetModuleHandleW(None).ok();
        let brand = crate::app_icon::load();
        let info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: proc,
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            lpszClassName: class,
            ..Default::default()
        };
        let _ = RegisterClassExW(&info);
        let x = area.left + (area.right - area.left - width) / 2;
        let y = area.top + (area.bottom - area.top - height) / 2;
        let title = wide(&window_title(title));
        let Ok(window) = CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
            x,
            y,
            width,
            height,
            None,
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        ready(window);
        crate::app_icon::apply_to_window(window);
        fluent::prepare_popup(window);
        // Windows 11 windows open with a short fade and a slight rise.
        crate::anim::fade_in(window, 0, dpi::scaled(crate::anim::WINDOW_RISE, dpi));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
    }
}

pub fn window_title(title: &str) -> String {
    format!("{title} — GearBar")
}

/// Brings an open window back to the front.
pub fn show_again(window: HWND) {
    unsafe {
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = SetForegroundWindow(window);
    }
}

/// Fades a window out with a slight drop, then destroys it.
pub fn close(window: HWND, dpi: i32) {
    if !window.is_invalid() && unsafe { IsWindow(Some(window)) }.as_bool() {
        crate::anim::fade_out(window, 0, dpi::scaled(crate::anim::WINDOW_SINK, dpi), move || unsafe {
            let _ = DestroyWindow(window);
        });
    }
}

/// WM_NCHITTEST: resize by the edges, drag by the caption bar except over the close button. None:
/// inside the page.
pub fn hit_test(window: HWND, lparam: LPARAM, dpi: i32) -> Option<LRESULT> {
    let mut point = client_point(lparam);
    let mut client = RECT::default();
    unsafe {
        let _ = ScreenToClient(window, &mut point);
        let _ = GetClientRect(window, &mut client);
    }
    let border = dpi::scaled(RESIZE_BORDER, dpi);
    let (left, right) = (point.x < border, point.x >= client.right - border);
    let (top, bottom) = (point.y < border, point.y >= client.bottom - border);
    let area = match (left, right, top, bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ if point.y >= 0 && point.y < dpi::scaled(CAPTION, dpi) && point.x < client.right - dpi::scaled(CLOSE_W, dpi) => HTCAPTION,
        _ => return None,
    };
    Some(LRESULT(area as isize))
}

/// Where the close button is.
pub fn close_button(client: RECT, dpi: i32) -> RECT {
    RECT { left: client.right - dpi::scaled(CLOSE_W, dpi), top: 0, right: client.right, bottom: dpi::scaled(CAPTION, dpi) }
}

/// The caption bar, over the scrolled content: icon, name, close button.
pub fn draw_caption(hdc: HDC, client: RECT, close_hovered: bool, dpi: i32) {
    let s = |value: i32| dpi::scaled(value, dpi);
    let palette = crate::theme::get();
    fill(hdc, RECT { left: 0, top: 0, right: client.right, bottom: s(CAPTION) }, palette.bg);
    // The caption keeps the page's left margin and icon-to-text gap.
    crate::app_icon::draw(hdc, s(SIDE), (s(CAPTION) - s(BRAND)) / 2, s(BRAND));
    let font = ui_fonts::ui_regular(-s(12));
    unsafe {
        let previous = SelectObject(hdc, font.into());
        SetTextColor(hdc, COLORREF(palette.text_secondary));
        text_out(hdc, s(SIDE) + s(BRAND) + s(ICON_GAP), ui_fonts::cap_centered_y(hdc, s(CAPTION) / 2), "GearBar");
        let _ = SelectObject(hdc, previous);
        let _ = DeleteObject(font.into());
    }
    let button = close_button(client, dpi);
    if close_hovered {
        fill(hdc, button, fluent::rgb([0xC4, 0x2B, 0x1C]));
    }
    let glyph = s(10);
    let color = if close_hovered { 0x00FF_FFFF } else { palette.icon };
    icons::draw_glyph(hdc, '\u{E8BB}', (button.left + button.right - glyph) / 2, (s(CAPTION) - glyph) / 2, glyph, COLORREF(color));
}

/// Windows 11's scroll indicator, for a page `total` high in a window of which the caption is no
/// part of it.
pub fn draw_scrollbar(hdc: HDC, client: RECT, total: i32, scroll: i32, dpi: i32) {
    let s = |value: i32| dpi::scaled(value, dpi);
    if total <= client.bottom {
        return;
    }
    let track_top = s(CAPTION) + s(4);
    let track = (client.bottom - s(4) - track_top).max(1);
    let thumb = (track * (client.bottom - s(CAPTION)) / (total - s(CAPTION))).max(s(24)).min(track);
    let range = (total - client.bottom).max(1);
    let top = track_top + (track - thumb) * scroll.min(range) / range;
    let bar = RECT { left: client.right - s(6), top, right: client.right - s(3), bottom: top + thumb };
    fluent::fill_round(hdc, bar, s(2), crate::theme::get().text_muted);
}

/// A rounded area that shows its colours as they are, with nothing behind shining through.
#[derive(Clone, Copy)]
pub struct Solid {
    pub rect: RECT,
    pub radius: i32,
}

impl Solid {
    /// Its part in line `y` of a bitmap, a pixel inside its smooth edge.
    fn span(&self, y: i32) -> (i32, i32) {
        let radius = f64::from(self.radius);
        let from_edge = f64::from((y - self.rect.top).min(self.rect.bottom - 1 - y)) + 0.5;
        let cut = if from_edge < radius { radius - (radius * radius - (radius - from_edge).powi(2)).sqrt() } else { 0.0 };
        let cut = cut.ceil() as i32 + 1;
        (self.rect.left + cut, self.rect.right - cut)
    }
}

/// Draws the `area` of a window through a bitmap of that size, in which `draw` starts at 0, 0. It
/// returns what is solid; the lines above `below` never are.
pub fn paint(window: HWND, hdc: HDC, area: RECT, below: i32, draw: impl FnOnce(HDC, RECT) -> Vec<Solid>) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return;
    }
    unsafe {
        let memory = CreateCompatibleDC(Some(hdc));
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
        if let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let previous = SelectObject(memory, bitmap.into());
            let solid = draw(memory, RECT { left: 0, top: 0, right: width, bottom: height });
            let _ = GdiFlush();
            // Set aside while the rest becomes translucent.
            let mut kept: Vec<(usize, Vec<u32>)> = Vec::new();
            for area in &solid {
                for y in (area.rect.top + 1).max(below)..(area.rect.bottom - 1).min(height) {
                    let (from, to) = area.span(y);
                    let (from, to) = (from.clamp(0, width), to.clamp(0, width));
                    if from < to {
                        let start = (y * width + from) as usize;
                        let line = std::slice::from_raw_parts(bits.cast::<u32>().add(start), (to - from) as usize);
                        kept.push((start, line.to_vec()));
                    }
                }
            }
            fluent::prepare_alpha(window, bits, width, height);
            for (start, line) in kept {
                let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>().add(start), line.len());
                for (pixel, color) in pixels.iter_mut().zip(line) {
                    *pixel = color | 0xFF00_0000;
                }
            }
            let _ = BitBlt(hdc, area.left, area.top, width, height, Some(memory), 0, 0, SRCCOPY);
            let _ = SelectObject(memory, previous);
            let _ = DeleteObject(bitmap.into());
        }
        let _ = DeleteDC(memory);
    }
}

/// WM_PAINT for a whole window.
pub fn paint_window(window: HWND, below: i32, draw: impl FnOnce(HDC, RECT) -> Vec<Solid>) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let _ = BeginPaint(window, &mut ps);
        let mut client = RECT::default();
        if GetClientRect(window, &mut client).is_ok() {
            let hdc = GetDC(Some(window));
            paint(window, hdc, client, below, draw);
            let _ = ReleaseDC(Some(window), hdc);
        }
        let _ = EndPaint(window, &ps);
    }
}

pub fn redraw(window: HWND) {
    // A null window would repaint the whole desktop (tests have none).
    if !window.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
}

pub fn fill(hdc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(color));
        let _ = FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

pub fn text_width(hdc: HDC, text: &str) -> i32 {
    let wide_text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    unsafe {
        let _ = GetTextExtentPoint32W(hdc, &wide_text, &mut size);
    }
    size.cx
}

pub fn text_out(hdc: HDC, x: i32, y: i32, text: &str) {
    let wide_text: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = TextOutW(hdc, x, y, &wide_text);
    }
}

/// Draw `text` centred on (`cx`, `cy`) with the selected font.
pub fn text_centered(hdc: HDC, cx: i32, cy: i32, text: &str) {
    let width = text_width(hdc, text);
    text_out(hdc, cx - width / 2, ui_fonts::cap_centered_y(hdc, cy), text);
}

pub fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 }
}

pub fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}
