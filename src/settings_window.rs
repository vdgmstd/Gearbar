//! Settings window, laid out like Windows 11 Settings: groups with an icon and a title, each a
//! card of rows (label on the left, a switch / segmented choice / button on the right). Opened
//! from the flyout footer; every change goes to the controller as a flyout [`Action`], which saves
//! it and calls [`refresh_if_open`] with the new state.
use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use gearbar::i18n::tr;
use gearbar::icons::{self, Icon};
use gearbar::ui_fonts;
use gearbar::util::wide;

use crate::flyout::{Action, SettingsState};
use crate::frame::{self, CAPTION, ICON_GAP, SIDE, client_point, text_centered, text_out, text_width};
use crate::preferences::{DisplayPlacement, KEEP_LAST_CHOICES, LOW_BATTERY_CHOICES};
use crate::{dpi, fluent, strip};

const CLASS: PCWSTR = w!("GearBarSettingsWindow");
/// Logical (96 DPI) layout.
const WIDTH: i32 = 600;
const PAGE_TITLE: i32 = 56;
const GROUP_TITLE: i32 = 40;
const ROW: i32 = 52;
const CARD_GAP: i32 = 12;
const BOTTOM: i32 = 20;
const INNER: i32 = 16;
const CONTROL_H: i32 = 32;
/// An icon before a text (group headings, picks).
const ICON: i32 = 16;

const GLYPH_TASKBAR: char = '\u{E90E}';
const GLYPH_APPEARANCE: char = '\u{E790}';
const GLYPH_NOTIFICATIONS: char = '\u{EA8F}';
const GLYPH_SYSTEM: char = '\u{E770}';
const GLYPH_BLUETOOTH: char = '\u{E702}';
/// The light bulb of the flyout's "Lighting" section.
const GLYPH_LIGHTING: char = '\u{EA80}';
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

    let lighting = vec![Row {
        label: tr("Control the lighting"),
        control: Control::Toggle(state.lighting, Action::ToggleLightingControl),
        hint: Some(tr("Off: GearBar leaves the lights of your devices alone and hides them from the device list. Your looks are kept.")),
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
    system.insert(
        1,
        Row {
            label: tr("Automatically check for updates"),
            control: Control::Toggle(state.update_check, Action::ToggleUpdateCheck),
            hint: Some(tr("A new version is announced; it is installed when you agree.")),
        },
    );

    vec![
        Group { glyph: GLYPH_TASKBAR, title: tr("Taskbar"), rows: taskbar },
        Group { glyph: GLYPH_APPEARANCE, title: tr("Appearance"), rows: appearance },
        Group { glyph: GLYPH_NOTIFICATIONS, title: tr("Notifications"), rows: notifications },
        Group { glyph: GLYPH_BLUETOOTH, title: tr("Bluetooth"), rows: sound },
        Group { glyph: GLYPH_LIGHTING, title: tr("Lighting"), rows: lighting },
        Group { glyph: GLYPH_BACKUP, title: tr("Backup"), rows: backup },
        Group { glyph: GLYPH_SYSTEM, title: tr("System"), rows: system },
    ]
}

/// Height of everything under the caption (page title and groups), unscrolled.
fn content_height(state: &SettingsState) -> i32 {
    let rows: i32 = groups(state).iter().map(|group| s(GROUP_TITLE) + card_height(group) + s(CARD_GAP)).sum();
    s(PAGE_TITLE) + rows + s(BOTTOM)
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
        frame::show_again(WINDOW.get());
        return;
    }
    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }
    DPI.set(dpi::effective_at_point(cursor));
    SCROLL.set(0);
    HOVER.set(usize::MAX);
    LANGUAGES_OPEN.set(false);
    let area = frame::work_area(cursor);
    let size = (s(WIDTH).min(area.right - area.left - s(24)), window_height(&state, area));
    STATE.with(|st| *st.borrow_mut() = Some(state));
    frame::open(CLASS, Some(window_proc), &tr("Settings"), size, area, |window| WINDOW.set(window), DPI.get());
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
    frame::close(window, DPI.get());
}

fn rgb(color: [u8; 3]) -> u32 {
    fluent::rgb(color)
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
        frame::draw_scrollbar(memory, client, s(CAPTION) + content_height(state), scroll, DPI.get());

        // Caption bar on top of the scrolled content.
        let close_index = hits.len();
        frame::draw_caption(memory, client, hover == close_index, DPI.get());
        hits.push((frame::close_button(client, DPI.get()), Hit::Close));
        // Content hits under the caption are not clickable.
        for (rect, _) in hits.iter_mut().take(close_index) {
            if rect.top < s(CAPTION) {
                rect.top = s(CAPTION).min(rect.bottom);
            }
        }
        for font in [page_font, group_font, body, small] {
            let _ = DeleteObject(font.into());
        }
        hits
    }
}

fn hit_at(point: POINT) -> Option<(usize, Hit)> {
    HITS.with(|hits| {
        hits.borrow().iter().enumerate().find(|(_, (rect, _))| frame::contains(*rect, point)).map(|(index, (_, hit))| (index, hit.clone()))
    })
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                if let Some(state) = STATE.with(|st| st.borrow().clone()) {
                    frame::paint_window(window, 0, |memory, client| {
                        let hits = render(memory, client, &state);
                        HITS.with(|slot| *slot.borrow_mut() = hits);
                        Vec::new()
                    });
                } else {
                    let _ = ValidateRect(Some(window), None);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE => fluent::nc_activate(window, wparam, lparam),
            WM_NCHITTEST => frame::hit_test(window, lparam, DPI.get()).unwrap_or_else(|| DefWindowProcW(window, message, wparam, lparam)),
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
            lighting: true,
            update_check: true,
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
