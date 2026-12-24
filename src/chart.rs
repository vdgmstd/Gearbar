//! Detail battery-history window: Day / Week / Month filters and device picker.
use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMNCRENDERINGPOLICY, DWMNCRP_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use gearbar::device::{DeviceKind, DeviceStatus};
use gearbar::i18n::{tr, trf};
use gearbar::icons::{self, Icon};
use gearbar::ui_fonts;
use gearbar::util::wide;

use crate::history::{Point, Range};
use crate::{dpi, history, strip};

const CLASS: PCWSTR = w!("GearBarHistoryChart");
/// Minimum popup size; grows when device names need more room.
const MIN_WIDTH: i32 = 550;
const HEIGHT: i32 = 420;
const TITLE_H: i32 = 40;
const TAB_H: i32 = 32;
const PAD: i32 = 14;

/// Charging green used by the taskbar strip / flyout.
const CHARGING_RGB: [u8; 3] = [111, 224, 140];
const MINT: [u8; 3] = [0x77, 0xDD, 0xAA];
const CORAL: [u8; 3] = [0xFF, 0x6B, 0x6B];
const DROP_ITEM_H: i32 = 32;

#[derive(Clone)]
struct DeviceOption {
    key: String,
    name: String,
    kind: DeviceKind,
    /// The device's icon (the user's pick or its kind's).
    icon: Icon,
    color: [u8; 3],
    /// Live charging from the latest poll (not historical series).
    charging: bool,
    /// Live percent (-1 when unknown).
    percent: i32,
}

#[derive(Clone)]
struct ChartView {
    devices: Vec<DeviceOption>,
    selected: usize,
    range: Range,
}

#[derive(Clone, Copy)]
enum Hit {
    Close,
    Range(Range),
    /// Toggle the device dropdown list.
    DeviceToggle,
    /// Pick a device from the open dropdown.
    DeviceItem(usize),
    /// Padding inside the open menu — swallows clicks so the chart underneath is inert.
    MenuChrome,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static DPI: Cell<i32> = const { Cell::new(96) };
    static VIEW: RefCell<Option<ChartView>> = const { RefCell::new(None) };
    static HITS: Cell<Vec<(RECT, Hit)>> = const { Cell::new(Vec::new()) };
    static CLOSE_RECT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static DROPDOWN_OPEN: Cell<bool> = const { Cell::new(false) };
    static DROP_HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static DRAG_ORIGIN: Cell<POINT> = const { Cell::new(POINT { x: 0, y: 0 }) };
}

fn s(v: i32) -> i32 {
    strip::scaled(v, DPI.get())
}

fn theme() -> crate::theme::Palette {
    crate::theme::get()
}

pub fn is_open() -> bool {
    let hwnd = WINDOW.get();
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() }
}

pub fn repaint_if_open() {
    let hwnd = WINDOW.get();
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    // The theme may be another one now.
    crate::fluent::prepare_popup(hwnd);
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Close the history window: it fades out (see `anim`), then goes.
pub fn close() {
    DROPDOWN_OPEN.set(false);
    let hwnd = WINDOW.get();
    if !hwnd.is_invalid() {
        WINDOW.set(HWND(std::ptr::null_mut()));
        crate::anim::fade_out(hwnd, 0, s(crate::anim::WINDOW_SINK), move || unsafe {
            let _ = DestroyWindow(hwnd);
        });
    }
}

/// Close it at once (another one opens in its place).
fn close_now() {
    DROPDOWN_OPEN.set(false);
    let hwnd = WINDOW.get();
    if !hwnd.is_invalid() {
        WINDOW.set(HWND(std::ptr::null_mut()));
        crate::anim::cancel(hwnd);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn dismiss_dropdown(window: HWND) {
    if !DROPDOWN_OPEN.get() {
        return;
    }
    DROPDOWN_OPEN.set(false);
    DROP_HOVER.set(usize::MAX);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

/// Update open-chart chips from the latest readings: display names, live charging/colors,
/// and repaint so the history series stays current while the window stays open.
pub fn refresh_names(devices: &[DeviceStatus]) {
    let hwnd = WINDOW.get();
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let mut layout_changed = false;
    VIEW.with(|view| {
        let mut slot = view.borrow_mut();
        let Some(chart) = slot.as_mut() else { return };
        for option in &mut chart.devices {
            let Some(reading) = devices.iter().find(|reading| reading.key == option.key) else { continue };
            if option.name != reading.name {
                option.name = reading.name.clone();
                layout_changed = true;
            }
            option.kind = reading.kind;
            option.icon = reading.icon();
            let color = strip::color(reading);
            if option.color != color {
                option.color = color;
            }
            let charging = live_charging(reading);
            if option.charging != charging {
                option.charging = charging;
                layout_changed = true;
            }
            if option.percent != reading.percent {
                option.percent = reading.percent;
            }
        }
    });
    unsafe {
        if layout_changed {
            let area = work_area_for(hwnd);
            let devices = VIEW.with(|v| v.borrow().as_ref().map(|c| c.devices.clone()).unwrap_or_default());
            let width = content_width(&area, &devices);
            let height = s(HEIGHT);
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                let cx = (rect.left + rect.right) / 2;
                let cy = (rect.top + rect.bottom) / 2;
                let x = (cx - width / 2).clamp(area.left + 8, (area.right - 8 - width).max(area.left + 8));
                let y = (cy - height / 2).clamp(area.top + 8, (area.bottom - 8 - height).max(area.top + 8));
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE);
                apply_round_corners(hwnd, width, height);
            }
        }
        // Always repaint: history points are recorded on the same poll that calls us.
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn live_charging(reading: &DeviceStatus) -> bool {
    // Match strip tint language: green while charging and awake/connected.
    reading.charging && reading.connected && !reading.asleep
}

fn option_from(reading: &DeviceStatus) -> DeviceOption {
    DeviceOption {
        key: reading.key.clone(),
        name: reading.name.clone(),
        kind: reading.kind,
        icon: reading.icon(),
        color: strip::color(reading),
        charging: live_charging(reading),
        percent: reading.percent,
    }
}

fn apply_round_corners(window: HWND, _width: i32, _height: i32) {
    unsafe {
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const DWM_WINDOW_CORNER_PREFERENCE as *const _,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let policy = DWMNCRP_ENABLED;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_NCRENDERING_POLICY,
            &policy as *const DWMNCRENDERINGPOLICY as *const _,
            size_of::<DWMNCRENDERINGPOLICY>() as u32,
        );
        let _ = SetWindowRgn(window, None, true);
    }
}

/// Opens (or replaces) the history chart centered on the work area.
pub fn open(owner: HWND, selected_key: &str, devices: &[DeviceStatus]) {
    if is_open() {
        close_now();
    }
    let options: Vec<DeviceOption> = devices.iter().map(option_from).collect();
    if options.is_empty() {
        return;
    }

    let selected = options.iter().position(|d| d.key == selected_key).unwrap_or(0);

    unsafe {
        let instance = GetModuleHandleW(None).ok();
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS | CS_DROPSHADOW,
            lpfnWndProc: Some(chart_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            hbrBackground: bg,
            lpszClassName: CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);

        let dpi = {
            let mut point = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut point).is_err() {
                point = POINT { x: 0, y: 0 };
            }
            dpi::effective_at_point(point)
        };
        DPI.set(dpi);
        VIEW.with(|v| *v.borrow_mut() = Some(ChartView { devices: options.clone(), selected, range: Range::Day }));

        let area = work_area_for(owner);
        let height = s(HEIGHT);
        let width = content_width(&area, &options);
        let x = area.left + ((area.right - area.left) - width) / 2;
        let y = area.top + ((area.bottom - area.top) - height) / 2;

        let parent = if owner.is_invalid() { None } else { Some(owner) };
        // Shown on the taskbar as GearBar while it is open (an app window, not a tool window).
        let title = wide("GearBar");
        let Ok(window) = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_TOPMOST,
            CLASS,
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            width,
            height,
            parent,
            None,
            instance.map(|h| h.into()),
            None,
        ) else {
            return;
        };
        WINDOW.set(window);
        crate::app_icon::apply_to_window(window);
        apply_round_corners(window, width, height);
        crate::fluent::prepare_popup(window);
        crate::anim::fade_in(window, 0, s(crate::anim::WINDOW_RISE));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn work_area_for(_owner: HWND) -> RECT {
    unsafe {
        // Extra windows (history) follow the cursor's monitor — not the 0×0 controller / seam.
        let mut point = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point).is_err() {
            point = POINT { x: 0, y: 0 };
        }
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            return info.rcWork;
        }
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut area as *mut RECT).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        area
    }
}

fn measure_text(hdc: HDC, font: HFONT, text: &str) -> i32 {
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let wide_text = wide(text);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide_text, &mut size);
        size.cx
    }
}

fn fit_name(hdc: HDC, font: HFONT, name: &str, max_w: i32) -> String {
    if max_w <= 0 {
        return String::new();
    }
    unsafe {
        let _ = SelectObject(hdc, font.into());
        let full = wide(name);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &full, &mut size);
        if size.cx <= max_w {
            return name.to_owned();
        }
        let chars: Vec<char> = name.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let candidate = format!("{}…", chars[..mid].iter().collect::<String>());
            let text = wide(&candidate);
            let mut measured = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &text, &mut measured);
            if measured.cx <= max_w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo == 0 { "…".into() } else { format!("{}…", chars[..lo].iter().collect::<String>()) }
    }
}

/// Outer window width: enough for the selected device dropdown label, capped to work area.
fn content_width(area: &RECT, devices: &[DeviceOption]) -> i32 {
    let min_w = s(MIN_WIDTH);
    let max_w = ((area.right - area.left) - 24).max(min_w);
    unsafe {
        let hdc = GetDC(None);
        let font = ui_fonts::ui_regular(-s(12));
        let mut longest = 0;
        for option in devices {
            longest = longest.max(measure_text(hdc, font, &option.name));
        }
        let _ = DeleteObject(font.into());
        let _ = ReleaseDC(None, hdc);
        (s(PAD) * 2 + s(40) + longest + s(28)).max(min_w).min(max_w)
    }
}

fn colorref(rgb: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16))
}

fn soft_fill(rgb: [u8; 3]) -> [u8; 3] {
    let base = if crate::theme::is_light() { 0xf0u16 } else { 0x1au16 };
    let mix = |c: u8| ((u16::from(c) * 6 + base * 10) / 16) as u8;
    [mix(rgb[0]), mix(rgb[1]), mix(rgb[2])]
}

fn range_label(range: Range) -> String {
    match range {
        Range::Day => tr("Day"),
        Range::Week => tr("Week"),
        Range::Month => tr("Month"),
    }
}

fn current_device(view: &ChartView) -> &DeviceOption {
    view.devices.get(view.selected).unwrap_or(&view.devices[0])
}

fn paint(window: HWND) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    let device = current_device(&view).clone();
    unsafe {
        let mut client = RECT::default();
        if GetClientRect(window, &mut client).is_err() {
            return;
        }
        let hdc = GetDC(Some(window));
        let memory = CreateCompatibleDC(Some(hdc));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: client.right,
                biHeight: -client.bottom,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = ReleaseDC(Some(window), hdc);
            return;
        };
        let previous = SelectObject(memory, bitmap.into());
        let bg = CreateSolidBrush(COLORREF(theme().bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());

        let title = ui_fonts::ui_semibold(-s(15));
        let body = ui_fonts::ui_regular(-s(13));
        let small = ui_fonts::ui_regular(-s(13));
        SetBkMode(memory, TRANSPARENT);

        let mut hits = Vec::new();
        let title_h = s(TITLE_H);

        let _ = SelectObject(memory, title.into());
        SetTextColor(memory, COLORREF(theme().text));
        let heading = wide(&tr("Battery history"));
        // Level with the close button: both centred in the title bar.
        let _ = TextOutW(memory, s(PAD), ui_fonts::cap_centered_y(memory, title_h / 2), &heading);

        let close_size = s(28);
        let close = RECT {
            left: client.right - close_size - s(6),
            top: (title_h - close_size) / 2,
            right: client.right - s(6),
            bottom: (title_h - close_size) / 2 + close_size,
        };
        CLOSE_RECT.set(close);
        icons::draw(memory, Icon::Close, close.left + s(6), close.top + s(6), s(16), COLORREF(theme().icon));
        hits.push((close, Hit::Close));

        // Mockup-style device dropdown (icon + name + chevron). Click opens a device list.
        let chip_y = title_h + s(8);
        let chip_h = s(34);
        let drop_left = s(PAD);
        let drop_right = client.right - s(PAD);
        let drop = RECT { left: drop_left, top: chip_y, right: drop_right, bottom: chip_y + chip_h };
        let drop_open = DROPDOWN_OPEN.get();
        let drop_brush = CreateSolidBrush(COLORREF(if drop_open { theme().hover } else { theme().button }));
        let drop_pen = CreatePen(PS_SOLID, 1, COLORREF(theme().border));
        let old_brush = SelectObject(memory, drop_brush.into());
        let old_pen = SelectObject(memory, drop_pen.into());
        let _ = RoundRect(memory, drop.left, drop.top, drop.right, drop.bottom, s(10), s(10));
        let _ = SelectObject(memory, old_brush);
        let _ = SelectObject(memory, old_pen);
        let _ = DeleteObject(drop_brush.into());
        let _ = DeleteObject(drop_pen.into());

        let icon_color = if device.charging { colorref(CHARGING_RGB) } else { COLORREF(theme().icon) };
        let drop_mid = (drop.top + drop.bottom) / 2;
        icons::draw_device(memory, device.icon, drop.left + s(12), drop_mid - s(8), s(16), icon_color);
        let name_max = (drop.right - drop.left - s(56)).max(s(40));
        let label = fit_name(memory, small, &device.name, name_max);
        let _ = SelectObject(memory, small.into());
        SetTextColor(memory, COLORREF(theme().text));
        let text = wide(&label);
        let _ = TextOutW(memory, drop.left + s(36), ui_fonts::cap_centered_y(memory, drop_mid), &text);
        icons::draw(memory, Icon::ChevronDown, drop.right - s(24), drop_mid - s(7), s(14), COLORREF(theme().icon_muted));
        hits.push((drop, Hit::DeviceToggle));

        let points = history::points_in_range(&device.key, view.range);
        let last_pct = if device.percent >= 0 { device.percent } else { points.last().map(|p| p.c).unwrap_or(-1) };
        let low_now = (0..=25).contains(&last_pct) && !device.charging;
        let (summary, hero_low) = if points.len() < 2 {
            (tr("Not enough readings yet"), low_now)
        } else {
            let first = points.first().map(|p| p.c).unwrap_or(0);
            let last = points.last().map(|p| p.c).unwrap_or(0);
            let delta = last - first;
            let change = if delta > 0 { format!("+{delta}") } else { delta.to_string() };
            let key = match view.range {
                Range::Day => "{change}% in the last 24 hours",
                Range::Week => "{change}% in the last 7 days",
                Range::Month => "{change}% in the last 30 days",
            };
            (trf(key, &[("change", &change)]), low_now || (0..=25).contains(&last))
        };

        let hero_y = chip_y + chip_h + s(8);
        let hero = ui_fonts::ui_bold(-s(28));
        let _ = SelectObject(memory, hero.into());
        // Light mode: bold near-black (mint washes out on white). Dark keeps mint/charging.
        let hero_color = if hero_low {
            colorref(CORAL)
        } else if crate::theme::is_light() {
            COLORREF(theme().text)
        } else if device.charging {
            colorref(CHARGING_RGB)
        } else {
            colorref(MINT)
        };
        SetTextColor(memory, hero_color);
        let hero_label = if last_pct >= 0 { format!("{last_pct}%") } else { "--".into() };
        let hero_w = wide(&hero_label);
        let mut hero_size = SIZE::default();
        let _ = GetTextExtentPoint32W(memory, &hero_w, &mut hero_size);
        let _ = TextOutW(memory, s(PAD), hero_y, &hero_w);
        // The divider and the summary are centred on the big number's capitals.
        let hero_mid = hero_y + ui_fonts::cap_center_offset(memory);

        // Vertical divider + change summary beside the big %.
        let div_x = s(PAD) + hero_size.cx + s(12);
        let div_pen = CreatePen(PS_SOLID, 1, COLORREF(theme().border));
        let old_div = SelectObject(memory, div_pen.into());
        let _ = MoveToEx(memory, div_x, hero_mid - s(12), None);
        let _ = LineTo(memory, div_x, hero_mid + s(12));
        let _ = SelectObject(memory, old_div);
        let _ = DeleteObject(div_pen.into());

        let _ = SelectObject(memory, body.into());
        SetTextColor(memory, COLORREF(if crate::theme::is_light() { theme().text_secondary } else { theme().text_muted }));
        let summary_w = wide(&summary);
        let _ = TextOutW(memory, div_x + s(12), ui_fonts::cap_centered_y(memory, hero_mid), &summary_w);
        let _ = DeleteObject(hero.into());

        let tab_top = hero_y + s(40);
        let mut tab_x = s(PAD);
        let tab_h = s(TAB_H - 4);
        // Segmented control track (rounded).
        let track = RECT { left: tab_x, top: tab_top, right: tab_x + s(72) * 3 + s(4) * 2, bottom: tab_top + tab_h };
        let track_brush = CreateSolidBrush(COLORREF(theme().edit_bg));
        let track_pen = CreatePen(PS_SOLID, 1, COLORREF(theme().divider));
        let old_b = SelectObject(memory, track_brush.into());
        let old_p = SelectObject(memory, track_pen.into());
        let _ = RoundRect(memory, track.left, track.top, track.right, track.bottom, s(10), s(10));
        let _ = SelectObject(memory, old_b);
        let _ = SelectObject(memory, old_p);
        let _ = DeleteObject(track_brush.into());
        let _ = DeleteObject(track_pen.into());
        for range in [Range::Day, Range::Week, Range::Month] {
            let label = range_label(range);
            let w = s(72);
            let rect = RECT { left: tab_x, top: tab_top, right: tab_x + w, bottom: tab_top + tab_h };
            let active = range == view.range;
            if active {
                let fill = CreateSolidBrush(colorref(MINT));
                let null_pen = GetStockObject(NULL_PEN);
                let prev_b = SelectObject(memory, fill.into());
                let prev_p = SelectObject(memory, null_pen);
                let _ = RoundRect(memory, rect.left + s(2), rect.top + s(2), rect.right - s(2), rect.bottom - s(2), s(8), s(8));
                let _ = SelectObject(memory, prev_b);
                let _ = SelectObject(memory, prev_p);
                let _ = DeleteObject(fill.into());
                SetTextColor(memory, COLORREF(0x00_12_12_12));
            } else {
                SetTextColor(memory, COLORREF(if crate::theme::is_light() { theme().text_secondary } else { theme().text_muted }));
            }
            let _ = SelectObject(memory, body.into());
            let text = wide(&label);
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(memory, &text, &mut size);
            let text_x = rect.left + (w - size.cx).max(0) / 2;
            let text_y = ui_fonts::cap_centered_y(memory, rect.top + tab_h / 2);
            let _ = TextOutW(memory, text_x, text_y, &text);
            hits.push((rect, Hit::Range(range)));
            tab_x += w + s(4);
        }

        // strip::color uses white for healthy devices (dark taskbar glyphs) — invisible on light plots.
        let series_color = if hero_low {
            CORAL
        } else if device.charging {
            CHARGING_RGB
        } else if crate::theme::is_light() {
            [0x1a, 0x1a, 0x1a]
        } else {
            device.color
        };
        let chart =
            RECT { left: s(PAD), top: tab_top + s(TAB_H) + s(6), right: client.right - s(PAD), bottom: client.bottom - s(PAD) - s(18) };
        draw_chart(memory, chart, &points, series_color, &body);

        let _ = SelectObject(memory, body.into());
        SetTextColor(memory, COLORREF(if crate::theme::is_light() { theme().text_secondary } else { theme().text_muted }));
        let legend = wide(&format!(
            "0% — 100%  ·  {}",
            match view.range {
                Range::Day => tr("Last 24 hours"),
                Range::Week => tr("Last 7 days"),
                Range::Month => tr("Last 30 days"),
            }
        ));
        let _ = TextOutW(memory, s(PAD), client.bottom - s(PAD) - s(12), &legend);

        // No perimeter stroke — CS_DROPSHADOW / DWM elevates the chart window.

        // Device list overlay (drawn last so it sits above hero / tabs / chart).
        if drop_open {
            paint_device_menu(memory, &view, &drop, &client, &small, &mut hits);
        }
        HITS.set(hits);

        crate::fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(title.into());
        let _ = DeleteObject(body.into());
        let _ = DeleteObject(small.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

fn paint_device_menu(hdc: HDC, view: &ChartView, drop: &RECT, client: &RECT, font: &HFONT, hits: &mut Vec<(RECT, Hit)>) {
    let count = view.devices.len() as i32;
    if count == 0 {
        return;
    }
    let item_h = s(DROP_ITEM_H);
    let pad_y = s(6);
    let menu_h = pad_y * 2 + item_h * count;
    let gap = s(4);
    // Prefer opening below the selector; flip upward when there isn't enough room.
    let below_top = drop.bottom + gap;
    let above_bottom = drop.top - gap;
    let open_down = below_top + menu_h <= client.bottom - s(PAD) || above_bottom - menu_h < s(TITLE_H);
    let menu = if open_down {
        RECT { left: drop.left, top: below_top, right: drop.right, bottom: (below_top + menu_h).min(client.bottom - s(4)) }
    } else {
        RECT { left: drop.left, top: (above_bottom - menu_h).max(s(TITLE_H)), right: drop.right, bottom: above_bottom }
    };

    unsafe {
        let brush = CreateSolidBrush(COLORREF(theme().button));
        let pen = CreatePen(PS_SOLID, 1, COLORREF(theme().border));
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, pen.into());
        let _ = RoundRect(hdc, menu.left, menu.top, menu.right, menu.bottom, s(10), s(10));
        let _ = SelectObject(hdc, old_brush);
        let _ = SelectObject(hdc, old_pen);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());

        // Chrome first, then rows — hit_at uses rfind so DeviceItem wins over MenuChrome.
        hits.push((menu, Hit::MenuChrome));
        let name_max = (menu.right - menu.left - s(56)).max(s(40));
        for (index, option) in view.devices.iter().enumerate() {
            let top = menu.top + pad_y + index as i32 * item_h;
            let row = RECT { left: menu.left + s(4), top, right: menu.right - s(4), bottom: top + item_h };
            let selected = index == view.selected;
            let hovered = index == DROP_HOVER.get() && !selected;
            // Selected: mint text/icon only (no stroke). Hover: subtle lighter gray.
            if hovered {
                let fill = CreateSolidBrush(COLORREF(theme().hover));
                let null_pen = GetStockObject(NULL_PEN);
                let prev_b = SelectObject(hdc, fill.into());
                let prev_p = SelectObject(hdc, null_pen);
                let _ = RoundRect(hdc, row.left, row.top, row.right, row.bottom, s(8), s(8));
                let _ = SelectObject(hdc, prev_b);
                let _ = SelectObject(hdc, prev_p);
                let _ = DeleteObject(fill.into());
            }
            let icon_color = if option.charging {
                colorref(CHARGING_RGB)
            } else if selected {
                crate::theme::chrome_accent()
            } else {
                COLORREF(theme().icon)
            };
            let row_mid = (row.top + row.bottom) / 2;
            icons::draw_device(hdc, option.icon, row.left + s(10), row_mid - s(8), s(16), icon_color);
            let label = fit_name(hdc, *font, &option.name, name_max);
            let _ = SelectObject(hdc, (*font).into());
            SetTextColor(hdc, if selected { crate::theme::chrome_accent() } else { COLORREF(theme().text) });
            let text = wide(&label);
            let _ = TextOutW(hdc, row.left + s(34), ui_fonts::cap_centered_y(hdc, row_mid), &text);
            hits.push((row, Hit::DeviceItem(index)));
        }
    }
}

fn draw_chart(hdc: HDC, area: RECT, points: &[Point], color: [u8; 3], font: &HFONT) {
    unsafe {
        // Same fill as the window — no separate chart box tint.
        let frame = CreateSolidBrush(COLORREF(theme().plot_bg));
        let _ = FillRect(hdc, &area, frame);
        let _ = DeleteObject(frame.into());

        let inset = s(10);
        let left = area.left + inset + s(28);
        let right = area.right - inset;
        let top = area.top + inset;
        let bottom = area.bottom - inset;
        let width = (right - left).max(4);
        let height = (bottom - top).max(4);

        // Light mode needs darker grid/labels; divider/muted are tuned for dark flyouts.
        let grid_rgb = if crate::theme::is_light() { 0x00_b0_b0_b0 } else { theme().divider };
        let axis_rgb = if crate::theme::is_light() { theme().text_secondary } else { theme().text_muted };
        let grid = CreatePen(PS_SOLID, 1, COLORREF(grid_rgb));
        let old_pen = SelectObject(hdc, grid.into());
        let _ = SelectObject(hdc, (*font).into());
        SetTextColor(hdc, COLORREF(axis_rgb));
        for pct in [0, 25, 50, 75, 100] {
            let y = bottom - (pct * (height - 1)) / 100;
            let _ = MoveToEx(hdc, left, y, None);
            let _ = LineTo(hdc, right, y);
            let label = wide(&format!("{pct}"));
            let _ = TextOutW(hdc, area.left + s(4), ui_fonts::cap_centered_y(hdc, y), &label);
        }

        if points.len() < 2 {
            let _ = SelectObject(hdc, old_pen);
            let _ = DeleteObject(grid.into());
            SetTextColor(hdc, COLORREF(theme().icon_muted));
            let empty = wide(&tr("Not enough readings yet"));
            let _ = TextOutW(hdc, left + s(8), ui_fonts::cap_centered_y(hdc, top + height / 2), &empty);
            return;
        }

        let n = points.len() as i32;
        let mut curve = Vec::with_capacity(points.len());
        for (index, point) in points.iter().enumerate() {
            let x = left + (index as i32 * (width - 1)) / (n - 1).max(1);
            let level = point.c.clamp(0, 100);
            let y = bottom - (level * (height - 1)) / 100;
            curve.push(POINT { x, y });
        }
        let first = curve[0];
        let last = *curve.last().unwrap();

        let mut area_pts = curve.clone();
        area_pts.push(POINT { x: last.x, y: bottom });
        area_pts.push(POINT { x: first.x, y: bottom });
        let fill = CreateSolidBrush(colorref(soft_fill(color)));
        let null_pen = GetStockObject(NULL_PEN);
        let old_brush = SelectObject(hdc, fill.into());
        let _ = SelectObject(hdc, null_pen);
        let _ = Polygon(hdc, &area_pts);

        let stroke = CreatePen(PS_SOLID, s(2).max(1), colorref(color));
        let _ = SelectObject(hdc, stroke.into());
        let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = Polyline(hdc, &curve);

        let tip = CreateSolidBrush(colorref(color));
        let _ = SelectObject(hdc, tip.into());
        let r = s(3).max(2);
        let _ = Ellipse(hdc, last.x - r, last.y - r, last.x + r + 1, last.y + r + 1);

        let _ = SelectObject(hdc, old_pen);
        let _ = SelectObject(hdc, old_brush);
        let _ = DeleteObject(grid.into());
        let _ = DeleteObject(fill.into());
        let _ = DeleteObject(stroke.into());
        let _ = DeleteObject(tip.into());
    }
}

fn hit_at(point: POINT) -> Option<Hit> {
    let hits = HITS.take();
    // Last match wins so the dropdown overlay beats tabs/chart underneath.
    let hit = hits
        .iter()
        .rfind(|(rect, _)| point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom)
        .map(|(_, hit)| *hit);
    HITS.set(hits);
    hit
}

fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: (lparam.0 >> 16) as i16 as i32 }
}

unsafe extern "system" fn chart_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let point = client_point(lparam);
                if hit_at(point).is_none() && point.y < s(TITLE_H) {
                    DRAGGING.set(true);
                    let mut screen = point;
                    let _ = ClientToScreen(window, &mut screen);
                    DRAG_ORIGIN.set(screen);
                    let _ = SetCapture(window);
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE if DRAGGING.get() => {
                let mut screen = client_point(lparam);
                let _ = ClientToScreen(window, &mut screen);
                let origin = DRAG_ORIGIN.get();
                let mut rect = RECT::default();
                let _ = GetWindowRect(window, &mut rect);
                let dx = screen.x - origin.x;
                let dy = screen.y - origin.y;
                DRAG_ORIGIN.set(screen);
                let _ = SetWindowPos(window, None, rect.left + dx, rect.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_MOUSEMOVE if DROPDOWN_OPEN.get() && !DRAGGING.get() => {
                let point = client_point(lparam);
                let next = match hit_at(point) {
                    Some(Hit::DeviceItem(index)) => index,
                    _ => usize::MAX,
                };
                if DROP_HOVER.replace(next) != next {
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if DRAGGING.get() {
                    DRAGGING.set(false);
                    let _ = ReleaseCapture();
                    return LRESULT(0);
                }
                let point = client_point(lparam);
                match hit_at(point) {
                    Some(Hit::Close) => close(),
                    Some(Hit::Range(range)) => {
                        DROPDOWN_OPEN.set(false);
                        VIEW.with(|v| {
                            if let Some(view) = v.borrow_mut().as_mut() {
                                view.range = range;
                            }
                        });
                        let _ = InvalidateRect(Some(window), None, false);
                    }
                    Some(Hit::DeviceToggle) => {
                        DROPDOWN_OPEN.set(!DROPDOWN_OPEN.get());
                        let _ = InvalidateRect(Some(window), None, false);
                    }
                    Some(Hit::DeviceItem(index)) => {
                        VIEW.with(|v| {
                            if let Some(view) = v.borrow_mut().as_mut()
                                && index < view.devices.len()
                            {
                                view.selected = index;
                            }
                        });
                        DROPDOWN_OPEN.set(false);
                        let _ = InvalidateRect(Some(window), None, false);
                    }
                    Some(Hit::MenuChrome) => {}
                    None => dismiss_dropdown(window),
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                if DROPDOWN_OPEN.get() {
                    dismiss_dropdown(window);
                } else {
                    close();
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                close();
                LRESULT(0)
            }
            WM_DESTROY => {
                // A window fading out after `close` must not clear a newer one's state.
                if WINDOW.get() == window || WINDOW.get().is_invalid() {
                    WINDOW.set(HWND(std::ptr::null_mut()));
                    VIEW.with(|v| *v.borrow_mut() = None);
                }
                HITS.set(Vec::new());
                DROPDOWN_OPEN.set(false);
                DROP_HOVER.set(usize::MAX);
                DRAGGING.set(false);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE => crate::fluent::nc_activate(window, wparam, lparam),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}
