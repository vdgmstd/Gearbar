//! Settings window, laid out like Windows 11 Settings: groups with an icon and a title, each a
//! card of rows (label on the left, a switch / segmented choice / button on the right). Opened
//! from the flyout footer; every change goes to the controller as a flyout [`Action`], which saves
//! it and calls [`refresh_if_open`] with the new state.
use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use gearbar::i18n::tr;
use gearbar::icons::{self, Icon};
use gearbar::ui_fonts;
use gearbar::util::wide;

use crate::flyout::{Action, SettingsState};
use crate::preferences::{DisplayPlacement, KEEP_LAST_CHOICES, LOW_BATTERY_CHOICES};
use crate::{dpi, fluent, strip};

const CLASS: PCWSTR = w!("GearBarSettingsWindow");
/// Logical (96 DPI) layout.
const WIDTH: i32 = 600;
const CAPTION: i32 = 40;
const CLOSE_W: i32 = 46;
const PAGE_TITLE: i32 = 56;
const SIDE: i32 = 20;
const GROUP_TITLE: i32 = 40;
const ROW: i32 = 52;
const CARD_GAP: i32 = 12;
const BOTTOM: i32 = 20;
const INNER: i32 = 16;
const CONTROL_H: i32 = 32;
/// A 16 px icon and the gap after it, before its text (caption, group headings, picks).
const ICON: i32 = 16;
const ICON_GAP: i32 = 12;
/// The app icon in the caption: as big as the list's header icon (and the device icons there).
const BRAND: i32 = 24;

const GLYPH_TASKBAR: char = '\u{E90E}';
const GLYPH_APPEARANCE: char = '\u{E790}';
const GLYPH_NOTIFICATIONS: char = '\u{EA8F}';
const GLYPH_SYSTEM: char = '\u{E770}';
const GLYPH_BLUETOOTH: char = '\u{E702}';
const GLYPH_BACKUP: char = '\u{E777}';
/// A row with a hint: padding above and below, the label's line, then the hint's lines.
const HINT_PAD: i32 = 12;
const LABEL_LINE: i32 = 20;
const HINT_GAP: i32 = 4;
/// Room kept on the right of a hint: for the row's switch, and beside a button.
const HINT_CONTROL: i32 = 80;
const HINT_BUTTON_GAP: i32 = 24;

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static STATE: RefCell<Option<SettingsState>> = const { RefCell::new(None) };
    static DPI: Cell<i32> = const { Cell::new(96) };
    static SCROLL: Cell<i32> = const { Cell::new(0) };
    static HOVER: Cell<usize> = const { Cell::new(usize::MAX) };
    static LANGUAGES_OPEN: Cell<bool> = const { Cell::new(false) };
    /// The language list unfolding or folding: how much of it shows (0-1).
    static LANGUAGES_ANIM: Cell<Option<f32>> = const { Cell::new(None) };
    static HITS: RefCell<Vec<(RECT, Hit)>> = const { RefCell::new(Vec::new()) };
}

fn s(value: i32) -> i32 {
    dpi::scaled(value, DPI.get())
}

#[derive(Clone)]
enum Hit {
    Close,
    Act(Action),
    Languages,
}

/// What sits on the right of a row.
enum Control {
    Toggle(bool, Action),
    /// Options with the action each one sends, the selected index, enabled.
    Choice(Vec<(String, Action)>, usize, bool),
    Button(String, Action, bool),
    /// Current value text; open state.
    Expander(String, bool),
    /// Radio entry inside an expanded list.
    Pick(bool, Action),
}

struct Row {
    label: String,
    control: Control,
    /// A line or two of explanation under the label (the row grows to fit it).
    hint: Option<String>,
}

struct Group {
    glyph: char,
    title: String,
    rows: Vec<Row>,
}

fn groups(state: &SettingsState) -> Vec<Group> {
    let mut taskbar = vec![
        Row { label: tr("Show on the taskbar"), control: Control::Toggle(state.widget, Action::ToggleWidget), hint: None },
        Row {
            label: tr("Widget style"),
            control: Control::Choice(
                vec![
                    (tr("Battery"), Action::SetStripStyle(strip::STYLE_BATTERY)),
                    (tr("Percent"), Action::SetStripStyle(strip::STYLE_PERCENT)),
                    (tr("Both"), Action::SetStripStyle(strip::STYLE_BOTH)),
                ],
                usize::from(state.strip_style.min(strip::STYLE_BOTH)),
                true,
            ),
            hint: None,
        },
        Row {
            label: tr("Show offline devices on the taskbar"),
            control: Control::Toggle(state.show_offline, Action::ToggleOffline),
            hint: None,
        },
        // Only matters while offline devices are hidden: then this many of the devices online last
        // stay, grey, so the widget never disappears.
        Row {
            label: tr("Devices kept when none is online"),
            control: Control::Choice(
                KEEP_LAST_CHOICES.iter().map(|n| (n.to_string(), Action::SetKeepLast(*n))).collect(),
                KEEP_LAST_CHOICES.iter().position(|n| *n == state.keep_last).unwrap_or(1),
                !state.show_offline,
            ),
            hint: None,
        },
    ];
    for (index, monitor) in state.monitors.iter().enumerate() {
        let mut label = monitor.label.clone();
        if !monitor.connected {
            label.push_str(&format!(" ({})", tr("disconnected")));
        }
        let places = [DisplayPlacement::Left, DisplayPlacement::Right, DisplayPlacement::Off];
        let names = [tr("Left"), tr("Right"), tr("Off")];
        let selected = places.iter().position(|place| *place == monitor.placement).unwrap_or(2);
        let options = places
            .iter()
            .zip(names)
            .map(|(place, name)| (name, Action::SetMonitorPlacement { index: index as u16, place: *place }))
            .collect();
        taskbar.push(Row { label, control: Control::Choice(options, selected, true), hint: None });
    }

    let choices = gearbar::i18n::language_menu_choices();
    let current = choices
        .iter()
        .find(|(code, _)| {
            code.eq_ignore_ascii_case(state.language.trim()) || (code == "auto" && gearbar::i18n::is_auto_choice(&state.language))
        })
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let languages_open = LANGUAGES_OPEN.get();
    let mut appearance = vec![
        Row { label: tr("Light mode"), control: Control::Toggle(state.light, Action::ToggleLight), hint: None },
        Row { label: tr("Language"), control: Control::Expander(current.clone(), languages_open), hint: None },
    ];
    if languages_open || LANGUAGES_ANIM.get().is_some() {
        for (index, (_, name)) in choices.iter().enumerate() {
            let selected = *name == current;
            appearance.push(Row {
                label: name.clone(),
                control: Control::Pick(selected, Action::SetLanguage { index: index as u16 }),
                hint: None,
            });
        }
    }

    let levels = LOW_BATTERY_CHOICES.iter().map(|value| (format!("{value}%"), Action::SetLowBattery(*value))).collect();
    let level = LOW_BATTERY_CHOICES.iter().position(|value| *value == state.low_battery).unwrap_or(2);
    let notifications = vec![Row { label: tr("Low Battery Notification"), control: Control::Choice(levels, level, true), hint: None }];

    let (update_label, update_button) =
        if state.update_ready { (tr("Install update"), tr("Install")) } else { (tr("Check for updates..."), tr("Check")) };
    let sound = vec![Row {
        label: tr("Fix Bluetooth sound quality"),
        control: Control::Toggle(state.bt_sound_fix, Action::ToggleBluetoothSoundFix),
        hint: Some(tr(
            "Turns off the microphone of Bluetooth headphones when they connect, so Windows keeps them in high-quality stereo instead of hands-free mode. Allow the microphone in the device list to keep it for that device.",
        )),
    }];

    let idle = state.backup && !state.busy;
    let backup = vec![
        Row {
            label: tr("Save a copy"),
            control: Control::Button(tr("Save..."), Action::SaveBackup, idle),
            hint: Some(tr("Your devices with their names, icons and lighting, all settings, battery history and your own language files.")),
        },
        Row { label: tr("Restore from a copy"), control: Control::Button(tr("Restore..."), Action::RestoreBackup, idle), hint: None },
        Row { label: tr("Automatic copies"), control: Control::Button(tr("Open folder"), Action::OpenBackups, state.backup), hint: None },
    ];

    let mut system = vec![
        Row { label: tr("Start with Windows"), control: Control::Toggle(state.startup, Action::ToggleStartup), hint: None },
        Row { label: update_label, control: Control::Button(update_button, Action::CheckUpdates, !state.busy), hint: None },
        Row { label: tr("Copy device report"), control: Control::Button(tr("Copy"), Action::CopyDeviceReport, !state.busy), hint: None },
        Row {
            label: format!("GearBar {}", env!("CARGO_PKG_VERSION")),
            control: Control::Button(tr("Exit"), Action::Exit, true),
            hint: None,
        },
    ];
    let mut updates = vec![Row {
        label: tr("Automatically check for updates"),
        control: Control::Toggle(state.update_check, Action::ToggleUpdateCheck),
        hint: None,
    }];
    if state.update_check {
        updates.push(Row {
            label: tr("Install updates silently"),
            control: Control::Toggle(state.update_install, Action::ToggleUpdateInstall),
            hint: None,
        });
    }
    system.splice(1..1, updates);

    vec![
        Group { glyph: GLYPH_TASKBAR, title: tr("Taskbar"), rows: taskbar },
        Group { glyph: GLYPH_APPEARANCE, title: tr("Appearance"), rows: appearance },
        Group { glyph: GLYPH_NOTIFICATIONS, title: tr("Notifications"), rows: notifications },
        Group { glyph: GLYPH_BLUETOOTH, title: tr("Bluetooth"), rows: sound },
        Group { glyph: GLYPH_BACKUP, title: tr("Backup"), rows: backup },
        Group { glyph: GLYPH_SYSTEM, title: tr("System"), rows: system },
    ]
}

/// Height of everything under the caption (page title and groups), unscrolled.
fn content_height(state: &SettingsState) -> i32 {
    let rows: i32 = groups(state).iter().map(|group| s(GROUP_TITLE) + card_height(group) + s(CARD_GAP)).sum();
    s(PAGE_TITLE) + rows + s(BOTTOM)
}

fn work_area(point: POINT) -> RECT {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(monitor, &mut info).as_bool() { info.rcWork } else { RECT { left: 0, top: 0, right: 1280, bottom: 720 } }
    }
}

/// A group's card: its rows, the language list only as far as it has unfolded.
fn card_height(group: &Group) -> i32 {
    let picks = group.rows.iter().filter(|row| matches!(row.control, Control::Pick(..))).count() as i32;
    let fixed: i32 = group.rows.iter().filter(|row| !matches!(row.control, Control::Pick(..))).map(row_height).sum();
    let part = LANGUAGES_ANIM.get().unwrap_or(1.0);
    fixed + (picks as f32 * s(ROW) as f32 * part).round() as i32
}

/// A row's height: `ROW`, or taller to fit its hint.
fn row_height(row: &Row) -> i32 {
    match &row.hint {
        Some(hint) => s(HINT_PAD) * 2 + s(LABEL_LINE) + s(HINT_GAP) + hint_size(hint, hint_width(row)).1,
        None => s(ROW),
    }
}

/// Width of a hint's text: the card's inside, less the room of the control on its right.
fn hint_width(row: &Row) -> i32 {
    let control = match &row.control {
        Control::Button(name, ..) => s(INNER) + button_width(name) + s(HINT_BUTTON_GAP),
        _ => s(HINT_CONTROL),
    };
    let window = WINDOW.get();
    let mut client = RECT { right: s(WIDTH), ..Default::default() };
    if is_open() {
        unsafe {
            let _ = GetClientRect(window, &mut client);
        }
    }
    (client.right - s(SIDE) * 2 - s(INNER) - control).max(s(120))
}

fn button_width(name: &str) -> i32 {
    unsafe {
        let memory = CreateCompatibleDC(None);
        let font = ui_fonts::ui_regular(-s(13));
        let previous = SelectObject(memory, font.into());
        let width = text_width(memory, name) + s(40);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(memory);
        width.max(s(96))
    }
}

/// The hint wrapped to `width`: (width, height).
fn hint_size(hint: &str, width: i32) -> (i32, i32) {
    unsafe {
        let memory = CreateCompatibleDC(None);
        let font = ui_fonts::ui_regular(-s(12));
        let previous = SelectObject(memory, font.into());
        let mut text = wide(hint);
        text.pop();
        let mut rect = RECT { right: width, ..Default::default() };
        DrawTextW(memory, &mut text, &mut rect, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(memory);
        (rect.right, rect.bottom)
    }
}

/// The language list's fold animation's id among `anim`'s (not the window's handle, so it
/// never cuts the window's own fade short).
const LANGUAGES_ANIM_ID: HWND = HWND(0xF01F as *mut core::ffi::c_void);

/// Unfolds or folds the language list like every expander (`anim`): the card grows or shrinks
/// inside the window, whose content scrolls.
fn toggle_languages(window: HWND) {
    let from = LANGUAGES_ANIM.get().unwrap_or(if LANGUAGES_OPEN.get() { 1.0 } else { 0.0 });
    let open = !LANGUAGES_OPEN.get();
    crate::anim::cancel(LANGUAGES_ANIM_ID);
    LANGUAGES_OPEN.set(open);
    LANGUAGES_ANIM.set(Some(from));
    // The window keeps its size: the list unfolds inside it and the content scrolls.
    let fit = move || {
        if is_open() {
            let window = WINDOW.get();
            SCROLL.set(SCROLL.get().min(max_scroll(window)));
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
    };
    crate::anim::run_keyed(
        LANGUAGES_ANIM_ID,
        if open { crate::anim::OPEN_MS } else { crate::anim::CLOSE_MS },
        move |t| {
            let part = if open { from + (1.0 - from) * crate::anim::decelerate(t) } else { from * (1.0 - crate::anim::accelerate(t)) };
            LANGUAGES_ANIM.set(Some(part));
            fit();
        },
        move || {
            LANGUAGES_ANIM.set(None);
            fit();
        },
    );
    let _ = window;
}

/// Thickness of the resizing border around the window (96-dpi px).
const RESIZE_BORDER: i32 = 6;
/// The smallest the window can be resized to (96-dpi px).
const MIN_W: i32 = 420;
const MIN_H: i32 = 320;

/// Window height for the content, capped to the work area (the rest scrolls).
fn window_height(state: &SettingsState, area: RECT) -> i32 {
    (s(CAPTION) + content_height(state)).min(area.bottom - area.top - s(48))
}

fn max_scroll(window: HWND) -> i32 {
    let Some(state) = STATE.with(|st| st.borrow().clone()) else { return 0 };
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut client);
    }
    (s(CAPTION) + content_height(&state) - client.bottom).max(0)
}

pub fn is_open() -> bool {
    let window = WINDOW.get();
    !window.is_invalid() && unsafe { IsWindow(Some(window)).as_bool() }
}

/// The open window, for a dialog over it.
pub fn window() -> Option<HWND> {
    is_open().then(|| WINDOW.get())
}

/// Runs a dialog that Windows does not tie to this window: meanwhile the window takes no clicks.
pub fn under_dialog<T>(dialog: impl FnOnce() -> T) -> T {
    let Some(window) = window() else { return dialog() };
    unsafe {
        let _ = EnableWindow(window, false);
        let result = dialog();
        let _ = EnableWindow(window, true);
        result
    }
}

pub fn open(state: SettingsState) {
    if is_open() {
        refresh_if_open(state);
        unsafe {
            let window = WINDOW.get();
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
        return;
    }
    unsafe {
        let instance = GetModuleHandleW(None).ok();
        let brand = crate::app_icon::load();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.map(|h| h.into()).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: brand,
            hIconSm: brand,
            lpszClassName: CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        DPI.set(dpi::effective_at_point(cursor));
        SCROLL.set(0);
        HOVER.set(usize::MAX);
        LANGUAGES_OPEN.set(false);
        let area = work_area(cursor);
        let width = s(WIDTH).min(area.right - area.left - s(24));
        let height = window_height(&state, area);
        STATE.with(|st| *st.borrow_mut() = Some(state));
        let x = area.left + (area.right - area.left - width) / 2;
        let y = area.top + (area.bottom - area.top - height) / 2;
        let title = wide(&format!("{} — GearBar", tr("Settings")));
        let Ok(window) = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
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
        WINDOW.set(window);
        crate::app_icon::apply_to_window(window);
        apply_chrome(window);
        // Windows 11 windows open with a short fade and a slight rise.
        crate::anim::fade_in(window, 0, s(crate::anim::WINDOW_RISE));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
    }
}

fn apply_chrome(window: HWND) {
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    unsafe {
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const core::ffi::c_void,
            size_of_val(&corner) as u32,
        );
    }
    fluent::prepare_popup(window);
}

pub fn refresh_if_open(state: SettingsState) {
    if !is_open() {
        return;
    }
    // The window keeps its size (the user's, once resized); the content scrolls inside it.
    let window = WINDOW.get();
    STATE.with(|st| *st.borrow_mut() = Some(state));
    SCROLL.set(SCROLL.get().min(max_scroll(window)));
    // The theme may be another one now.
    fluent::prepare_popup(window);
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn close() {
    let window = WINDOW.get();
    // Not from under a dialog.
    if !window.is_invalid() && !unsafe { IsWindowEnabled(window) }.as_bool() {
        return;
    }
    WINDOW.set(HWND(std::ptr::null_mut()));
    if !window.is_invalid() && unsafe { IsWindow(Some(window)) }.as_bool() {
        // Fade out with a slight drop, then go.
        crate::anim::fade_out(window, 0, s(crate::anim::WINDOW_SINK), move || unsafe {
            let _ = DestroyWindow(window);
        });
    }
}

fn rgb(color: [u8; 3]) -> u32 {
    fluent::rgb(color)
}

fn text_width(hdc: HDC, text: &str) -> i32 {
    let wide_text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    unsafe {
        let _ = GetTextExtentPoint32W(hdc, &wide_text, &mut size);
    }
    size.cx
}

fn text_out(hdc: HDC, x: i32, y: i32, text: &str) {
    let wide_text: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let _ = TextOutW(hdc, x, y, &wide_text);
    }
}

/// Draw `text` centred on (`cx`, `cy`) with the selected font.
fn text_centered(hdc: HDC, cx: i32, cy: i32, text: &str) {
    let width = text_width(hdc, text);
    text_out(hdc, cx - width / 2, ui_fonts::cap_centered_y(hdc, cy), text);
}

fn paint(window: HWND) {
    let Some(state) = STATE.with(|st| st.borrow().clone()) else { return };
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
            let _ = DeleteDC(memory);
            let _ = ReleaseDC(Some(window), hdc);
            return;
        };
        let previous = SelectObject(memory, bitmap.into());
        let hits = render(memory, client, &state);
        HITS.with(|slot| *slot.borrow_mut() = hits);
        fluent::present(window, hdc, memory, bits, client.right, client.bottom);
        let _ = SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = ReleaseDC(Some(window), hdc);
    }
}

/// Draws the window into `memory` (a DC holding a `client`-sized bitmap); returns the hit areas.
fn render(memory: HDC, client: RECT, state: &SettingsState) -> Vec<(RECT, Hit)> {
    let palette = crate::theme::get();
    let accent = rgb(crate::theme::chrome_accent_rgb());
    let on_accent = COLORREF(rgb(crate::theme::on_accent_rgb()));
    unsafe {
        let bg = CreateSolidBrush(COLORREF(palette.bg));
        let _ = FillRect(memory, &client, bg);
        let _ = DeleteObject(bg.into());
        SetBkMode(memory, TRANSPARENT);

        let caption_font = ui_fonts::ui_regular(-s(12));
        let page_font = ui_fonts::ui_semibold(-s(26));
        let group_font = ui_fonts::ui_semibold(-s(14));
        let body = ui_fonts::ui_regular(-s(14));
        let small = ui_fonts::ui_regular(-s(13));
        let hover = HOVER.get();
        let mut hits: Vec<(RECT, Hit)> = Vec::new();

        // Scrolled content first; the caption is painted over it afterwards.
        let scroll = SCROLL.get();
        let left = s(SIDE);
        let right = client.right - s(SIDE);
        let mut y = s(CAPTION) - scroll;
        let _ = SelectObject(memory, page_font.into());
        SetTextColor(memory, COLORREF(palette.text));
        text_out(memory, left, ui_fonts::cap_centered_y(memory, y + s(PAGE_TITLE) / 2), &tr("Settings"));
        y += s(PAGE_TITLE);

        for group in groups(state) {
            // Group heading: icon + title.
            let title_mid = y + s(GROUP_TITLE) / 2 + s(4);
            icons::draw_glyph(memory, group.glyph, left, title_mid - s(ICON) / 2, s(ICON), COLORREF(palette.icon));
            let _ = SelectObject(memory, group_font.into());
            SetTextColor(memory, COLORREF(palette.text));
            text_out(memory, left + s(ICON) + s(ICON_GAP), ui_fonts::cap_centered_y(memory, title_mid), &group.title);
            y += s(GROUP_TITLE);

            let card = RECT { left, top: y, right, bottom: y + card_height(&group) };
            fluent::outline_round(memory, card, s(6), palette.card, palette.border);
            // While the language list folds or unfolds, rows show only inside the card.
            let saved = SaveDC(memory);
            let _ = IntersectClipRect(memory, card.left, card.top, card.right, card.bottom);
            let mut next_top = y;
            for (index, row) in group.rows.iter().enumerate() {
                let top = next_top;
                let height = row_height(row);
                next_top += height;
                if top >= card.bottom {
                    break;
                }
                let mid = top + height / 2;
                let row_rect = RECT { left: card.left + 1, top, right: card.right - 1, bottom: top + height };
                if index > 0 {
                    let divider = RECT { left: card.left + 1, top, right: card.right - 1, bottom: top + 1 };
                    let brush = CreateSolidBrush(COLORREF(palette.divider));
                    let _ = FillRect(memory, &divider, brush);
                    let _ = DeleteObject(brush.into());
                }
                let indent = if matches!(row.control, Control::Pick(..)) { s(INNER) + s(ICON) + s(ICON_GAP) } else { s(INNER) };
                let control_right = card.right - s(INNER);
                // Whole-row hit for rows that act as one target.
                let row_hit = match &row.control {
                    Control::Expander(..) => Some(Hit::Languages),
                    Control::Pick(_, action) => Some(Hit::Act(action.clone())),
                    Control::Toggle(_, action) => Some(Hit::Act(action.clone())),
                    _ => None,
                };
                let row_hovered = row_hit.is_some() && hover == hits.len();
                if row_hovered && !matches!(row.control, Control::Toggle(..)) {
                    let inset = RECT {
                        left: row_rect.left + s(4),
                        top: row_rect.top + s(4),
                        right: row_rect.right - s(4),
                        bottom: row_rect.bottom - s(4),
                    };
                    fluent::fill_round(memory, inset, s(4), palette.card_hover);
                }
                let label_enabled = !matches!(row.control, Control::Choice(_, _, false));
                let _ = SelectObject(memory, body.into());
                SetTextColor(memory, COLORREF(if label_enabled { palette.text } else { palette.text_muted }));
                if let Some(hint) = &row.hint {
                    let label_mid = top + s(HINT_PAD) + s(LABEL_LINE) / 2;
                    text_out(memory, card.left + indent, ui_fonts::cap_centered_y(memory, label_mid), &row.label);
                    let hint_font = ui_fonts::ui_regular(-s(12));
                    let _ = SelectObject(memory, hint_font.into());
                    SetTextColor(memory, COLORREF(palette.text_secondary));
                    let mut text = wide(hint);
                    text.pop();
                    let hint_top = top + s(HINT_PAD) + s(LABEL_LINE) + s(HINT_GAP);
                    let mut rect = RECT {
                        left: card.left + indent,
                        top: hint_top,
                        right: card.left + indent + hint_width(row),
                        bottom: row_rect.bottom,
                    };
                    DrawTextW(memory, &mut text, &mut rect, DT_WORDBREAK | DT_NOPREFIX);
                    let _ = SelectObject(memory, body.into());
                    let _ = DeleteObject(hint_font.into());
                } else {
                    text_out(memory, card.left + indent, ui_fonts::cap_centered_y(memory, mid), &row.label);
                }
                match &row.control {
                    Control::Toggle(on, _) => {
                        fluent::draw_toggle(memory, control_right, mid, *on, row_hovered, s);
                    }
                    Control::Choice(options, selected, enabled) => {
                        let _ = SelectObject(memory, small.into());
                        let widths: Vec<i32> = options.iter().map(|(name, _)| text_width(memory, name) + s(24)).collect();
                        let total: i32 = widths.iter().sum();
                        let track = RECT {
                            left: control_right - total,
                            top: mid - s(CONTROL_H) / 2,
                            right: control_right,
                            bottom: mid + s(CONTROL_H) / 2,
                        };
                        fluent::outline_round(memory, track, s(4), palette.edit_bg, palette.border);
                        let mut x = track.left;
                        for (option, ((name, action), width)) in options.iter().zip(&widths).enumerate() {
                            let cell = RECT { left: x + s(2), top: track.top + s(2), right: x + width - s(2), bottom: track.bottom - s(2) };
                            let is_selected = option == *selected;
                            let hit_index = hits.len();
                            if is_selected {
                                fluent::fill_round(memory, cell, s(3), if *enabled { accent } else { palette.hover });
                            } else if *enabled && hover == hit_index {
                                fluent::fill_round(memory, cell, s(3), palette.hover);
                            }
                            SetTextColor(
                                memory,
                                if !*enabled {
                                    COLORREF(palette.text_muted)
                                } else if is_selected {
                                    on_accent
                                } else {
                                    COLORREF(palette.text)
                                },
                            );
                            text_centered(memory, (cell.left + cell.right) / 2, mid, name);
                            if *enabled {
                                hits.push((cell, Hit::Act(action.clone())));
                            } else {
                                hits.push((RECT::default(), Hit::Close));
                            }
                            x += width;
                        }
                    }
                    Control::Button(name, action, enabled) => {
                        let _ = SelectObject(memory, small.into());
                        let button = RECT {
                            left: control_right - button_width(name),
                            top: mid - s(CONTROL_H) / 2,
                            right: control_right,
                            bottom: mid + s(CONTROL_H) / 2,
                        };
                        let hit_index = hits.len();
                        let fill = if *enabled && hover == hit_index { palette.card_hover } else { palette.button };
                        fluent::outline_round(memory, button, s(4), fill, palette.border);
                        SetTextColor(memory, COLORREF(if *enabled { palette.text } else { palette.text_muted }));
                        text_centered(memory, (button.left + button.right) / 2, mid, name);
                        hits.push((if *enabled { button } else { RECT::default() }, Hit::Act(action.clone())));
                    }
                    Control::Expander(value, open) => {
                        let glyph = s(12);
                        let chevron = if *open { '\u{E70E}' } else { '\u{E70D}' };
                        icons::draw_glyph(memory, chevron, control_right - glyph, mid - glyph / 2, glyph, COLORREF(palette.text_secondary));
                        let _ = SelectObject(memory, small.into());
                        SetTextColor(memory, COLORREF(palette.text_secondary));
                        let width = text_width(memory, value);
                        text_out(memory, control_right - glyph - s(12) - width, ui_fonts::cap_centered_y(memory, mid), value);
                    }
                    Control::Pick(selected, _) => {
                        if *selected {
                            let glyph = s(ICON);
                            icons::draw_glyph(memory, Icon::Check.glyph(), card.left + s(INNER), mid - glyph / 2, glyph, COLORREF(accent));
                        }
                    }
                }
                if let Some(hit) = row_hit {
                    hits.push((row_rect, hit));
                }
            }
            let _ = RestoreDC(memory, saved);
            y = card.bottom + s(CARD_GAP);
        }

        // Overlay scroll indicator (Windows 11 style) while the content does not fit.
        let total = s(CAPTION) + content_height(state);
        if total > client.bottom {
            let track_top = s(CAPTION) + s(4);
            let track = (client.bottom - s(4) - track_top).max(1);
            let thumb = (track * (client.bottom - s(CAPTION)) / (total - s(CAPTION))).max(s(24)).min(track);
            let range = (total - client.bottom).max(1);
            let top = track_top + (track - thumb) * scroll.min(range) / range;
            let bar = RECT { left: client.right - s(6), top, right: client.right - s(3), bottom: top + thumb };
            fluent::fill_round(memory, bar, s(2), palette.text_muted);
        }

        // Caption bar on top of the scrolled content.
        let caption = RECT { left: 0, top: 0, right: client.right, bottom: s(CAPTION) };
        let caption_brush = CreateSolidBrush(COLORREF(palette.bg));
        let _ = FillRect(memory, &caption, caption_brush);
        let _ = DeleteObject(caption_brush.into());
        // The caption keeps the page's left margin and icon-to-text gap.
        crate::app_icon::draw(memory, s(SIDE), (s(CAPTION) - s(BRAND)) / 2, s(BRAND));
        let _ = SelectObject(memory, caption_font.into());
        SetTextColor(memory, COLORREF(palette.text_secondary));
        text_out(memory, s(SIDE) + s(BRAND) + s(ICON_GAP), ui_fonts::cap_centered_y(memory, s(CAPTION) / 2), "GearBar");
        let close_rect = RECT { left: client.right - s(CLOSE_W), top: 0, right: client.right, bottom: s(CAPTION) };
        let close_index = hits.len();
        let close_hover = hover == close_index;
        if close_hover {
            let brush = CreateSolidBrush(COLORREF(rgb([0xC4, 0x2B, 0x1C])));
            let _ = FillRect(memory, &close_rect, brush);
            let _ = DeleteObject(brush.into());
        }
        let glyph = s(10);
        icons::draw_glyph(
            memory,
            '\u{E8BB}',
            (close_rect.left + close_rect.right - glyph) / 2,
            (s(CAPTION) - glyph) / 2,
            glyph,
            if close_hover { COLORREF(0x00ff_ffff) } else { COLORREF(palette.icon) },
        );
        hits.push((close_rect, Hit::Close));
        // Content hits under the caption are not clickable.
        for (rect, _) in hits.iter_mut().take(close_index) {
            if rect.top < s(CAPTION) {
                rect.top = s(CAPTION).min(rect.bottom);
            }
        }
        for font in [caption_font, page_font, group_font, body, small] {
            let _ = DeleteObject(font.into());
        }
        hits
    }
}

fn hit_at(point: POINT) -> Option<(usize, Hit)> {
    HITS.with(|hits| {
        hits.borrow()
            .iter()
            .enumerate()
            .find(|(_, (rect, _))| point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom)
            .map(|(index, (_, hit))| (index, hit.clone()))
    })
}

fn client_point(lparam: LPARAM) -> POINT {
    POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(window, &mut ps);
                paint(window);
                let _ = EndPaint(window, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE => fluent::nc_activate(window, wparam, lparam),
            WM_NCHITTEST => {
                // Resize by the edges, drag by the caption bar except over the close button.
                let mut point = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
                let _ = ScreenToClient(window, &mut point);
                let mut client = RECT::default();
                let _ = GetClientRect(window, &mut client);
                let border = s(RESIZE_BORDER);
                let (left, right) = (point.x < border, point.x >= client.right - border);
                let (top, bottom) = (point.y < border, point.y >= client.bottom - border);
                let edge = match (left, right, top, bottom) {
                    (true, _, true, _) => Some(HTTOPLEFT),
                    (_, true, true, _) => Some(HTTOPRIGHT),
                    (true, _, _, true) => Some(HTBOTTOMLEFT),
                    (_, true, _, true) => Some(HTBOTTOMRIGHT),
                    (true, ..) => Some(HTLEFT),
                    (_, true, ..) => Some(HTRIGHT),
                    (_, _, true, _) => Some(HTTOP),
                    (_, _, _, true) => Some(HTBOTTOM),
                    _ => None,
                };
                if let Some(edge) = edge {
                    LRESULT(edge as isize)
                } else if point.y >= 0 && point.y < s(CAPTION) && point.x < client.right - s(CLOSE_W) {
                    LRESULT(HTCAPTION as isize)
                } else {
                    DefWindowProcW(window, message, wparam, lparam)
                }
            }
            WM_MOUSEMOVE => {
                let mut track =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut track);
                let next = hit_at(client_point(lparam)).map(|(index, _)| index).unwrap_or(usize::MAX);
                if next != HOVER.get() {
                    HOVER.set(next);
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if HOVER.get() != usize::MAX {
                    HOVER.set(usize::MAX);
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                match hit_at(client_point(lparam)).map(|(_, hit)| hit) {
                    Some(Hit::Close) => close(),
                    Some(Hit::Languages) => toggle_languages(window),
                    Some(Hit::Act(action)) => {
                        let exit = matches!(action, Action::Exit);
                        crate::taskbar::send_action(action);
                        if exit {
                            close();
                        }
                    }
                    None => {}
                }
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: s(MIN_W), y: s(MIN_H) };
                LRESULT(0)
            }
            WM_SIZE => {
                SCROLL.set(SCROLL.get().min(max_scroll(window)));
                let _ = InvalidateRect(Some(window), None, false);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xffff) as i16 as i32;
                let next = (SCROLL.get() - delta * s(ROW) / 120).clamp(0, max_scroll(window));
                if next != SCROLL.get() {
                    SCROLL.set(next);
                    let _ = InvalidateRect(Some(window), None, false);
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                // A key still held from closing a dialog (bit 30: it was down before) is not meant.
                if lparam.0 & (1 << 30) == 0 {
                    close();
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                // Alt+F4 and the system menu: the same fade as the close button.
                if WINDOW.get() == window {
                    close();
                } else {
                    let _ = DestroyWindow(window);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                // A window still fading out must not forget a newer one.
                if WINDOW.get() == window {
                    WINDOW.set(HWND(std::ptr::null_mut()));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout::MonitorChoice;
    use crate::render_test::render_to;

    /// Renders the whole page (dark and light, 150 %); see `render_test` to look at it.
    #[test]
    fn settings_page_renders() {
        DPI.set(144);
        let state = SettingsState {
            widget: true,
            startup: true,
            light: false,
            show_offline: false,
            strip_style: 0,
            low_battery: 15,
            keep_last: 1,
            language: "auto".into(),
            monitors: vec![MonitorChoice {
                id: "1".into(),
                label: "Display 1".into(),
                placement: DisplayPlacement::Right,
                connected: true,
            }],
            cascade_open_right: false,
            update_ready: false,
            busy: false,
            custom_icons: Default::default(),
            offline_open: false,
            lights_open: true,
            expanded: Default::default(),
            bt_sound_fix: true,
            update_check: true,
            update_install: true,
            backup: true,
        };
        let height = s(CAPTION) + content_height(&state);
        for light in [false, true] {
            crate::theme::set_light(light);
            HOVER.set(if light { 2 } else { usize::MAX });
            render_to(&format!("settings-window-{}", if light { "light" } else { "dark" }), s(WIDTH), height, |memory, client| {
                assert!(!render(memory, client, &state).is_empty());
            });
        }
        crate::theme::set_light(false);
        HOVER.set(usize::MAX);
    }
}
